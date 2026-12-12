//! File > Wipe Free Space on the Selected Drive. The shared crates check the volume, run
//! cipher and handle cleanup. The window holds the approval and Stop handle.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

use sprawl_advisor::overwrite::{self, WipePlan, WipeReview, Wiped};
use sprawl_shell::{drives::{self, Drive}, wiping_logic::{self, WipeLeftovers}};

use crate::{deleting::Modal, Next};

pub const BUTTON: &str = "Wipe free space";
pub const CLOSE_BUTTON: &str = "Close Sprawl";
pub const BUSY: &str = "The wipe waits until scanning, Check again and other file operations finish. Screenshot runs cannot wipe.";
pub const CLOSE_QUESTION: (&str, &str, &str) = (
    "Close Sprawl?",
    "Windows' cipher is still wiping the drive's free space.\n\nSprawl stops it, then closes. The rest of the free space is not overwritten. A cipher stopped part way can leave its temporary files on the drive (a folder named EFSTMPWP at its top), taking up the free space it had got through. If it does, Sprawl says so before it closes.",
    "Stop and close",
);

pub struct Refusal {
    pub title: &'static str,
    pub text: String,
}

impl Refusal {
    pub fn new(text: String) -> Self {
        Self { title: "Not wiped", text }
    }
}

type Worker = Box<dyn FnOnce(&AtomicBool) -> Wiped + Send>;

/// The letter is only a label. The worker uses the volume captured before the user is asked.
pub struct Approval {
    pub letter: String,
    pub question: String,
    pub recheck: Box<dyn FnOnce() -> Result<Worker, Refusal>>,
}

impl Approval {
    pub fn title(&self) -> String {
        format!("Wipe free space on {}?", self.letter)
    }

    fn review(root: &Path) -> Result<Self, Refusal> {
        let data = overwrite::wipe_data_dir().map_err(Refusal::new)?;
        let review = overwrite::review_wipe(root).map_err(Refusal::new)?;
        let plan = checked_plan(&review, &data)?;
        let letter = review.label.to_string_lossy().trim_end_matches('\\').to_string();
        let question = wiping_logic::wipe_question(&letter, &review, &plan);
        let recheck = Box::new(move || {
            checked_plan(&review, &data)?;
            let worker: Worker = Box::new(move |stop| overwrite::wipe_free_space(&review, &data, stop));
            Ok(worker)
        });
        Ok(Self { letter, question, recheck })
    }
}

fn checked_plan(review: &WipeReview, data: &Path) -> Result<WipePlan, Refusal> {
    let plan = overwrite::wipe_plan(review, data).map_err(Refusal::new)?;
    if let Some(text) = plan.refusal() {
        return Err(Refusal { title: "Free space wipe not started", text });
    }
    Ok(plan)
}

fn drive_root(row_or_scan: Option<&Path>, picked: Option<String>, drives: impl FnOnce() -> Vec<Drive>) -> Result<PathBuf, Refusal> {
    let root = match row_or_scan {
        Some(path) => overwrite::drive_root(path).ok_or_else(|| Refusal::new(format!("{} isn't on a local drive. Pick a local drive to wipe.", path.display())))?,
        None => PathBuf::from(picked.ok_or_else(|| Refusal::new("Pick a drive to scan first, or scan a folder on the drive to wipe.".into()))?),
    };
    let drives = drives();
    let Some(drive) = drives.iter().find(|d| d.root.eq_ignore_ascii_case(&root.to_string_lossy())) else {
        return Err(Refusal::new(format!("{} isn't a drive Sprawl can see.", root.display())));
    };
    if drive.kind != 3 {
        return Err(Refusal::new(format!("{} isn't a fixed local drive. A network, removable or CD drive can't have its free space wiped from here.", root.display())));
    }
    Ok(root)
}

impl Next {
    pub(crate) fn wipe_command(&mut self) {
        self.wipe_command_with(drives::drives, Approval::review);
    }

    fn wipe_command_with(&mut self, drives: impl FnOnce() -> Vec<Drive>, review: impl FnOnce(&Path) -> Result<Approval, Refusal>) {
        if self.page.deleting.modal() {
            return;
        }
        let scene = self.delete_scene();
        if let Some(why) = self.page.deleting.wipe_busy(&scene) {
            self.page.deleting.notice("Not wiped", &why);
            return;
        }
        let selected = self.wipe_selected_path();
        let result = drive_root(selected.as_deref(), self.page.header.picked_root(), drives).and_then(|root| review(&root));
        match result {
            Ok(approval) => self.page.deleting.modals.push_back(Modal::ConfirmWipe { approval, ui: crate::deleting::SheetUi::new() }),
            Err(why) => self.page.deleting.notice(why.title, &why.text),
        }
    }

    fn wipe_selected_path(&self) -> Option<PathBuf> {
        let p = &self.page;
        let selected = if p.on_search() && p.live() {
            p.cursor.and_then(|i| p.hits.rows.get(i)).and_then(|&row| p.search_node(row))
                .and_then(|n| p.shown_tree().map(|tree| tree.path_of(n)))
        } else {
            p.slots.get(p.tab).and_then(|s| s.primary_path())
        };
        selected.or_else(|| {
            let tree = p.tree.as_ref()?;
            (tree.nodes.get(sprawl_core::ROOT)?.name != sprawl_core::MULTIPLE).then(|| tree.path_of(sprawl_core::ROOT))
        })
    }

    pub(crate) fn wipe_recovered(&mut self, found: WipeLeftovers) {
        const TOLD: &str = "wipeLeftTold";
        let told = self.page.settings.get(TOLD).unwrap_or("");
        let (news, remember) = wiping_logic::leftover_news(&found.scratch, told);
        if remember != told {
            self.keep(TOLD, remember);
        }
        if !news.is_empty() {
            self.page.deleting.notice("A free-space wipe left its temporary files", &overwrite::leftover_scratch_words(&news));
        }
        if !found.shrink.is_empty() {
            self.page.deleting.notice("A virtual disk may still be attached", &wiping_logic::shrink_left_words(&found.shrink));
        }
    }
}

/// Sweep owned mounts before the window can start another wipe. Inspect scratch and shrink
/// on a worker because inspecting fixed drives may wake sleeping disks.
pub(crate) fn start_recovery(
    profile: bool,
    sweep: impl FnOnce(),
    inspect: impl FnOnce() -> WipeLeftovers + Send + 'static,
    deliver: impl FnOnce(WipeLeftovers) + Send + 'static,
) -> Option<std::thread::JoinHandle<()>> {
    if !profile {
        return None;
    }
    sweep();
    Some(std::thread::spawn(move || deliver(inspect())))
}

pub(crate) fn inspect_leftovers() -> WipeLeftovers {
    wiping_logic::inspect_wipe_leftovers(|| drives::fixed_drives().into_iter().map(PathBuf::from).collect())
}

pub struct Run {
    pub letter: String,
    pub stop: Arc<AtomicBool>,
    pub close_after: bool,
    pub result: mpsc::Receiver<Wiped>,
}

impl Run {
    pub fn start(approval: Approval, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Self, Refusal> {
        let run = (approval.recheck)()?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (tx, result) = mpsc::channel();
        std::thread::Builder::new().name("free-space wipe".into()).spawn(move || {
            if let Ok(wiped) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&flag))) {
                let _ = tx.send(wiped);
            }
            drop(tx);
            wake();
        }).map_err(|e| Refusal::new(format!("Sprawl couldn't start the wipe worker ({e}). Nothing was wiped.")))?;
        Ok(Self { letter: approval.letter, stop, close_after: false, result })
    }

    pub fn title(&self) -> String {
        if self.stop.load(Ordering::Relaxed) {
            "Stopping cipher...".into()
        } else {
            format!("Free space wipe for the volume reviewed as {}...", self.letter)
        }
    }
}

#[cfg(test)]
mod tests;
