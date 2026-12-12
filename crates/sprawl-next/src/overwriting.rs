//! The strict overwrite worker. The shared engine checks each opened file and folder and
//! performs the overwrite and delete. Here we retain the confirmation's Keeps and exclusions,
//! recheck the selected row's volume, and hand the affected branches to the window's rereads.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sprawl_advisor::{clean::Spare, overwrite};
use sprawl_core::Tree;
use sprawl_shell::manual_delete::{self as md, Effects};

use crate::row_action::RowPath;

pub(crate) const TITLE: &str = "Overwrite and delete?";
pub(crate) const YES: &str = "Overwrite and delete";
pub(crate) const REFUSED: &str = "Not overwritten";

pub(crate) struct Ask {
    pub tree: std::sync::Arc<Tree>,
    pub scan: u64,
    pub rows: Vec<(usize, RowPath)>,
}

pub(crate) trait Io: Send + Sync {
    fn verify(&self, row: &RowPath) -> Result<(), String>;
    fn overwrite(&self, path: &Path, spare: &Spare, stop: &AtomicBool, progress: &mut dyn FnMut(u64)) -> overwrite::Outcome;
}

pub(crate) struct Live;

impl Io for Live {
    fn verify(&self, row: &RowPath) -> Result<(), String> {
        row.verify(sprawl_shell::drives::volume_stamp)
    }

    fn overwrite(&self, path: &Path, spare: &Spare, stop: &AtomicBool, progress: &mut dyn FnMut(u64)) -> overwrite::Outcome {
        overwrite::run(path, spare, stop, progress)
    }
}

#[derive(Clone)]
pub(crate) struct Work {
    pub row: RowPath,
    /// Read the parent where possible, so a damaged file left under its random name is found.
    pub reread: Option<(RowPath, bool)>,
}

#[derive(Default)]
pub(crate) struct Change {
    pub scan: u64,
    pub targets: Vec<RowPath>,
    pub areas: Vec<PathBuf>,
    pub uncertain: bool,
}

impl Change {
    fn include(&mut self, work: Work, damaged: bool) {
        let path = work.row.named_path();
        let area = path.parent().unwrap_or(path);
        if !self.areas.iter().any(|p| p == area) {
            self.areas.push(area.to_path_buf());
        }
        match work.reread {
            Some((branch, bounded)) => {
                if !self.targets.contains(&branch) {
                    self.targets.push(branch);
                }
                self.uncertain |= damaged && bounded;
            }
            None => self.uncertain = true,
        }
    }

    /// If the worker lost its result, every confirmed path could have changed.
    pub fn interrupted(scan: u64, work: Vec<Work>) -> Self {
        let mut change = Self { scan, uncertain: true, ..Self::default() };
        for target in work {
            change.include(target, true);
        }
        change
    }
}

#[derive(Default)]
pub(crate) struct Finished {
    pub change: Change,
    pub notes: Vec<String>,
    pub damaged: Vec<String>,
}

pub(crate) fn run(work: Vec<Work>, mut spare: Spare, skipped_at_confirmation: Vec<PathBuf>, stop: &AtomicBool, fx: &dyn Effects, io: &dyn Io, progress: &mut dyn FnMut(u64)) -> Finished {
    let mut finished = Finished::default();
    let mut before = 0;
    let mut kept = spare.keep.clone();
    for target in work {
        let path = target.row.named_path();
        let result = (|| -> Result<overwrite::Outcome, String> {
            if stop.load(Ordering::Relaxed) {
                return Err("the run was stopped".into());
            }
            let skipped = fx.exclusions();
            if sprawl_advisor::exclusions::intersects(path, &skipped) {
                return Err("it contains or is inside a folder now skipped in Settings > Scanning".into());
            }
            fx.refresh_keeps(&mut kept)?;
            spare.keep = kept.iter().chain(&skipped).chain(&skipped_at_confirmation).cloned().collect();
            io.verify(&target.row)?;
            Ok(io.overwrite(path, &spare, stop, &mut |n| progress(before + n)))
        })();
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(why) => {
                finished.notes.push(format!("{}: not overwritten, {why}", path.display()));
                continue;
            }
        };
        before += outcome.bytes;
        finished.notes.extend(outcome.problems);
        if let Some(keep) = &outcome.first_kept_path {
            finished.notes.push(md::spared_path_note(keep, &kept));
        }
        if outcome.more_problems > 0 {
            finished.notes.push(format!("and {} more were left alone", sprawl_shell::format::thousands(outcome.more_problems)));
        }
        if outcome.kept_new + outcome.kept_chosen + outcome.kept_protected > 0 {
            finished.notes.push(format!(
                "{}: kept {} new, {} chosen and {} protected items",
                path.display(), outcome.kept_new, outcome.kept_chosen, outcome.kept_protected,
            ));
        }
        progress(before);
        finished.change.include(target, !outcome.damaged.is_empty());
        finished.damaged.extend(outcome.damaged);
    }
    finished
}
