//! The strict overwrite worker. The shared engine checks each opened file and folder and
//! performs the overwrite and delete. Here we retain the confirmation's Keeps and exclusions,
//! recheck the selected row's volume, and hand the affected branches to the window's rereads.

use std::{collections::HashSet, path::{Path, PathBuf}};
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
    fn overwrite(&self, path: &Path, spare: &Spare, stop: &AtomicBool, check: &mut overwrite::Recheck<'_>, progress: &mut dyn FnMut(u64)) -> overwrite::Outcome;
}

pub(crate) struct Live;

impl Io for Live {
    fn verify(&self, row: &RowPath) -> Result<(), String> {
        row.verify(sprawl_shell::drives::volume_stamp)
    }

    fn overwrite(&self, path: &Path, spare: &Spare, stop: &AtomicBool, check: &mut overwrite::Recheck<'_>, progress: &mut dyn FnMut(u64)) -> overwrite::Outcome {
        overwrite::run(path, spare, stop, check, progress)
    }
}

#[derive(Clone)]
pub(crate) struct Work {
    pub row: RowPath,
    /// Read the parent where possible, so a damaged file left under its random name is found.
    pub reread: (RowPath, bool),
}

#[derive(Default)]
pub(crate) struct Change {
    pub scan: u64,
    pub targets: Vec<RowPath>,
    pub areas: Vec<PathBuf>,
    pub uncertain: bool,
}

#[derive(Default)]
struct Changes {
    change: Change,
    targets: HashSet<RowPath>,
    areas: HashSet<PathBuf>,
}

impl Changes {
    fn include(&mut self, work: Work, damaged: bool) {
        let path = work.row.named_path();
        let area = path.parent().unwrap_or(path);
        if !self.areas.contains(area) {
            self.areas.insert(area.to_path_buf());
            self.change.areas.push(area.to_path_buf());
        }
        let (branch, bounded) = work.reread;
        if self.targets.insert(branch.clone()) {
            self.change.targets.push(branch);
        }
        self.change.uncertain |= damaged && bounded;
    }
}

impl Change {
    /// If the worker lost its result, every confirmed path could have changed.
    pub fn interrupted(scan: u64, work: Vec<Work>) -> Self {
        let mut changes = Changes::default();
        for target in work {
            changes.include(target, true);
        }
        changes.change.scan = scan;
        changes.change.uncertain = true;
        changes.change
    }
}

#[derive(Default)]
pub(crate) struct Finished {
    pub change: Change,
    pub notes: Vec<String>,
    pub damaged: Vec<String>,
    pub stopped: Option<PathBuf>,
}

pub(crate) fn run(work: Vec<Work>, spare: Spare, skipped_at_confirmation: Vec<PathBuf>, stop: &AtomicBool, fx: &dyn Effects, io: &dyn Io, progress: &mut dyn FnMut(u64)) -> Finished {
    let mut finished = Finished::default();
    let mut changes = Changes::default();
    let mut before = 0;
    let mut protections = overwrite::Protections::new(spare.keep.clone(), skipped_at_confirmation);
    for target in work {
        let path = target.row.named_path();
        let result = (|| -> Result<overwrite::Outcome, String> {
            if stop.load(Ordering::Relaxed) {
                finished.stopped.get_or_insert_with(|| path.to_path_buf());
                return Err("the run was stopped".into());
            }
            io.verify(&target.row)?;
            let mut check = |item: &Path| protections.check_with(item, || fx.overwrite_exclusions(), |keep| fx.refresh_keeps(keep));
            Ok(io.overwrite(path, &spare, stop, &mut check, &mut |n| progress(before + n)))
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
            finished.notes.push(md::spared_path_note(keep, &protections.kept));
        }
        if outcome.stopped {
            finished.stopped.get_or_insert_with(|| path.to_path_buf());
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
        changes.include(target, !outcome.damaged.is_empty());
        finished.damaged.extend(outcome.damaged);
    }
    finished.change = changes.change;
    finished
}
