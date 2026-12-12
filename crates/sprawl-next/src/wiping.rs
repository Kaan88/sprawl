//! File > Wipe Free Space on the Selected Drive. The shared crates check the volume, run
//! cipher and handle cleanup. The window holds the approval and Stop handle.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Weak};

use sprawl_advisor::overwrite::{self, WipePlan, WipeReview, Wiped};
use sprawl_shell::{drives::{self, Drive}, wiping_logic::{self, WipeLeftovers}};

use crate::{deleting::Modal, row_action::RowPath, Next};

pub const BUTTON: &str = "Wipe free space";
pub const CLOSE_BUTTON: &str = "Close Sprawl";
pub const BUSY: &str = "The wipe waits until scanning, Check again and other file operations finish. Screenshot runs cannot wipe.";
pub const RESTART_BUSY: &str = "Wait for the free-space wipe to finish before restarting Sprawl as administrator.";
pub const EXPORT_BUSY: &str = "Wait for the free-space wipe to finish before exporting CSV.";
const WAIT_FOR_EXPORT: &str = "Wait for the current CSV export to finish before wiping free space.";
pub const READING_TIMES: &str = "The wipe waits until Search finishes reading file times.";
const TOLD: &str = "wipeLeftTold";
pub const CLOSE_QUESTION: (&str, &str, &str) = (
    "Close Sprawl?",
    "Windows' cipher is still wiping the drive's free space.\n\nSprawl stops it, then closes. The rest of the free space is not overwritten. A cipher stopped part way can leave its temporary files on the drive (a folder named EFSTMPWP at its top), taking up the free space it had got through. If it does, Sprawl says so before it closes.",
    "Stop and close",
);

pub struct Refusal {
    pub title: &'static str,
    pub text: String,
}

pub enum RecoveryAck {
    Scratch(String),
    Shrink(Option<sprawl_advisor::remedies::ShrinkRecovery>),
}

impl Refusal {
    pub fn new(text: String) -> Self {
        Self { title: "Not wiped", text }
    }
}

type Worker = Box<dyn FnOnce(&AtomicBool, Arc<CleanupWake>) -> Wiped + Send>;

/// The letter is only a label. The worker uses the volume captured before the user is asked.
pub struct Approval {
    pub letter: String,
    pub question: String,
    pub recheck: Box<dyn FnOnce() -> Result<Worker, Refusal>>,
}

struct WipeRow {
    row: RowPath,
    branch: Option<u64>,
}

impl Approval {
    pub fn title(&self) -> String {
        format!("Wipe free space on {}?", self.letter)
    }

    fn review(root: &Path, row: Option<&WipeRow>) -> Result<Self, Refusal> {
        let data = overwrite::wipe_data_dir().map_err(Refusal::new)?;
        let review = bind_row(row, drives::wipe_volume_stamp, || {
            let review = overwrite::review_wipe(root).map_err(Refusal::new)?;
            let guid = review.volume_path().to_path_buf();
            Ok((review, guid))
        })?;
        let plan = checked_plan(&review, &data)?;
        let letter = review.label.to_string_lossy().trim_end_matches('\\').to_string();
        let question = wiping_logic::wipe_question(&letter, &review, &plan);
        let recheck = Box::new(move || {
            checked_plan(&review, &data)?;
            let worker: Worker = Box::new(move |stop, pin| {
                let mount_cleanup = pin.mount_cleanup.clone();
                overwrite::wipe_free_space_with_pin(&review, &data, stop, pin, mount_cleanup)
            });
            Ok(worker)
        });
        Ok(Self { letter, question, recheck })
    }
}

fn bind_row<T>(row: Option<&WipeRow>, mut probe: impl FnMut(&Path, u64, Option<&Path>) -> Option<drives::VolumeStamp>, capture: impl FnOnce() -> Result<(T, PathBuf), Refusal>) -> Result<T, Refusal> {
    let mut verify = |guid| {
        if let Some(row) = row {
            let serial = row.branch.ok_or_else(|| Refusal::new(crate::row_action::ROW_VOLUME_UNRECORDED.into()))?;
            row.row.verify(|path| probe(path, serial, guid)).map_err(Refusal::new)?;
        }
        Ok(())
    };
    verify(None)?;
    let (review, guid) = capture()?;
    verify(Some(&guid))?;
    Ok(review)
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

    fn wipe_command_with(&mut self, drives: impl FnOnce() -> Vec<Drive>, review: impl FnOnce(&Path, Option<&WipeRow>) -> Result<Approval, Refusal>) {
        if self.page.deleting.modal() {
            return;
        }
        let scene = self.wipe_scene();
        if let Some(why) = self.page.deleting.wipe_busy(&scene) {
            self.page.deleting.notice("Not wiped", &why);
            return;
        }
        let result = self.wipe_selected_row().and_then(|row| {
            let root = drive_root(row.as_ref().map(|row| row.row.named_path()), self.page.header.picked_root(), drives)?;
            review(&root, row.as_ref())
        });
        match result {
            Ok(approval) => self.page.deleting.modals.push_back(Modal::ConfirmWipe { approval, ui: crate::deleting::SheetUi::new() }),
            Err(why) => self.page.deleting.notice(why.title, &why.text),
        }
    }

    pub(crate) fn wipe_scene(&mut self) -> crate::deleting::Scene {
        let mut scene = self.delete_scene();
        if scene.busy.is_none() && self.export_running() {
            scene.busy = Some(WAIT_FOR_EXPORT.into());
        }
        scene
    }

    fn wipe_selected_row(&self) -> Result<Option<WipeRow>, Refusal> {
        let p = &self.page;
        let selected = if p.on_search() {
            if !p.picks.is_empty() || p.cursor.is_some() {
                let rows = p.target_rows();
                if !p.live() || (!p.picks.is_empty() && rows.len() != p.picks.len()) {
                    return Err(Refusal::new("Search results changed. Select the result again before wiping.".into()));
                }
                if rows.len() > 1 {
                    return Err(Refusal::new("Choose one Search result to identify the drive to wipe.".into()));
                }
                let node = rows.first().and_then(|&row| p.search_node(row));
                let path = node.and_then(|n| p.shown_tree().map(|tree| tree.path_of(n)))
                    .ok_or_else(|| Refusal::new("Select a result from the current scan, or scan the drive you want to wipe.".into()))?;
                Some(path)
            } else { None }
        } else {
            p.slots.get(p.tab).and_then(|s| s.primary_path())
        };
        Ok(selected.or_else(|| {
            let tree = p.tree.as_ref()?;
            (tree.nodes.get(sprawl_core::ROOT)?.name != sprawl_core::MULTIPLE).then(|| tree.path_of(sprawl_core::ROOT))
        }).map(|path| {
            let branch = p.tree.as_ref().and_then(|tree| tree.volume_of(&path));
            WipeRow { row: self.view_row_path(path), branch }
        }))
    }

    pub(crate) fn wipe_recovered(&mut self, found: WipeLeftovers) {
        let told = self.page.settings.get(TOLD).unwrap_or("");
        let (news, still_told, reviewed) = wiping_logic::scratch_news(&found.scratch, told);
        if still_told != told {
            self.keep(TOLD, still_told);
        }
        if !news.is_empty() {
            self.page.deleting.modals.push_back(Modal::Recovery { title: "A free-space wipe left its temporary files", text: overwrite::leftover_scratch_words(&news), ack: RecoveryAck::Scratch(reviewed), ui: crate::deleting::SheetUi::new() });
        }
        if !found.shrink.is_empty() {
            self.page.deleting.modals.push_back(Modal::Recovery { title: "A virtual disk may still be attached", text: wiping_logic::shrink_left_words(&found.shrink), ack: RecoveryAck::Shrink(found.shrink_record), ui: crate::deleting::SheetUi::new() });
        }
        if !found.mounts.is_empty() {
            self.page.deleting.notice("A private wipe mount still needs attention", &found.mounts.join("\n\n"));
        }
    }

    pub(crate) fn acknowledge_wipe_recovery(&mut self, ack: RecoveryAck) {
        match ack {
            RecoveryAck::Scratch(told) => self.keep(TOLD, told),
            RecoveryAck::Shrink(Some(record)) => {
                if let Err(error) = record.acknowledge() {
                    self.page.deleting.notice("The shrink notice could not be cleared", &format!("Sprawl couldn't retire its interrupted shrink record ({error}). The notice may appear again at startup."));
                }
            }
            RecoveryAck::Shrink(None) => {}
        }
    }
}

/// Sweep owned mounts before the window can start another wipe. Inspect scratch and shrink
/// on a worker because inspecting fixed drives may wake sleeping disks.
pub(crate) fn start_recovery(
    profile: bool,
    sweep: impl FnOnce() -> Vec<String>,
    inspect: impl FnOnce() -> WipeLeftovers + Send + 'static,
    deliver: impl FnOnce(WipeLeftovers) + Send + 'static,
) -> Option<std::thread::JoinHandle<()>> {
    if !profile {
        return None;
    }
    let mounts = sweep();
    Some(std::thread::spawn(move || {
        let mut found = inspect();
        found.mounts = mounts;
        deliver(found);
    }))
}

pub(crate) fn inspect_leftovers() -> WipeLeftovers {
    wiping_logic::inspect_wipe_leftovers(|| drives::fixed_drives().into_iter().map(PathBuf::from).collect())
}

pub struct Run {
    pub letter: String,
    pub stop: Arc<AtomicBool>,
    pub close_after: bool,
    pub result: mpsc::Receiver<Wiped>,
    pub cleanup: Weak<CleanupWake>,
    pub pending: Option<Result<Wiped, mpsc::TryRecvError>>,
    pub mount_cleanup: overwrite::MountCleanup,
}

pub struct CleanupWake {
    wake: Arc<dyn Fn() + Send + Sync>,
    mount_cleanup: overwrite::MountCleanup,
}

impl Drop for CleanupWake {
    fn drop(&mut self) { (self.wake)(); }
}

impl Run {
    pub fn start(approval: Approval, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Self, Refusal> {
        let run = (approval.recheck)()?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (tx, result) = mpsc::channel();
        let mount_cleanup = overwrite::MountCleanup::default();
        let pin = Arc::new(CleanupWake { wake: wake.clone(), mount_cleanup: mount_cleanup.clone() });
        let cleanup = Arc::downgrade(&pin);
        std::thread::Builder::new().name("free-space wipe".into()).spawn(move || {
            if let Ok(wiped) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&flag, pin.clone()))) {
                let _ = tx.send(wiped);
            }
            drop(tx);
            drop(pin);
            wake();
        }).map_err(|e| Refusal::new(format!("Sprawl couldn't start the wipe worker ({e}). Nothing was wiped.")))?;
        Ok(Self { letter: approval.letter, stop, close_after: false, result, cleanup, pending: None, mount_cleanup })
    }

    pub fn title(&self) -> String {
        if self.pending.is_some() {
            "Waiting for Windows to confirm cipher stopped...".into()
        } else if self.stop.load(Ordering::Relaxed) {
            "Stopping cipher...".into()
        } else {
            format!("Free space wipe for the volume reviewed as {}...", self.letter)
        }
    }
}

#[cfg(test)]
mod tests;
