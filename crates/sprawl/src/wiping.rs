//! Overwrite and delete (F9), and wiping a drive's free space: the words and the waiting.
//!
//! The engine for a file or a folder is `sprawl_advisor::overwrite`; free space is Windows' own
//! `cipher /w:`, run through the clean-up's tool runner. This module only works out what the
//! question must say for the items or drive picked, refuses what must never be offered, and runs
//! the work on its own thread. Nothing here ever claims the data is unrecoverable: the words say
//! "overwritten once" and "harder to recover".

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use sprawl_core::ROOT;

use crate::bindings::Microsoft::UI::Xaml::Controls::Primitives::Selector;
use crate::commands::{DelMsg, DeleteVerb};
use crate::state::{find, text, State, View};
use crate::wiping_logic::{leftover_news, overwrite_question, says_before_closing, shrink_left_words, take_shrink_leftovers, take_wipe_leftovers, whole_drive_refusal, wipe_question, wipe_words};
use sprawl_advisor::overwrite;

impl State {
    // ------------------------------------------------------- overwrite and delete

    /// The tree's or File View's "Overwrite and delete...": checked, then asked. Several rows
    /// picked (Ctrl or Shift) go together, as a Delete's do.
    pub(crate) fn overwrite_ask(&mut self) {
        if !matches!(self.view, View::Tree | View::Files) {
            text(&self.root, "FootLeft", "Overwrite and delete works in Tree View and File View (on rows of this scan).");
            return;
        }
        // File View: what Delete takes there (the files listed and picked, or the map's tile
        // the menu was opened on); a pick the list no longer shows refuses, as Delete does
        let nodes = if self.view == View::Files {
            if self.scan_picks_hidden() {
                text(&self.root, "FootLeft", "Some of what is picked is not a file in this list, so nothing was overwritten. Pick the files again.");
                return;
            }
            self.scan_targets_top()
        } else {
            // Tree View: what Delete takes there (the selected node, a map tile among them, when
            // nothing is marked; otherwise the picked rows)
            self.tree_targets_top()
        };
        let Some(t) = self.tree.clone() else { return };
        if nodes.is_empty() {
            text(&self.root, "FootLeft", "Pick the file or folder to overwrite and delete first.");
            return;
        }
        let mut picked: Vec<(usize, PathBuf)> = Vec::new();
        for &n in &nodes {
            let path = t.path_of(n);
            if let Some(why) = self.overwrite_refusal(n, &path) {
                self.tell("Not overwritten", &why);
                return;
            }
            picked.push((n, path));
        }
        let total: u64 = nodes.iter().map(|&n| t.nodes[n].size).sum();
        let body = overwrite_question(&t, &picked, total, &|v| self.size(v));
        let gen = self.tree_gen;
        self.ask("Overwrite and delete?", &body, "Overwrite and delete", true, move |s| s.overwrite_start(picked, gen));
    }

    /// Why `n` may not be overwritten and deleted from here, if it may not. The delete's own
    /// checks, plus what a whole drive means for an overwrite.
    fn overwrite_refusal(&self, n: usize, path: &Path) -> Option<String> {
        if let Some(why) = self.delete_refusal(n, path) {
            return Some(why);
        }
        whole_drive_refusal(path)
    }

    /// "Yes": checked once more, then overwritten and deleted on its own thread.
    fn overwrite_start(&mut self, picked: Vec<(usize, PathBuf)>, gen: u64) {
        for (n, path) in &picked {
            if !self.still_same(gen, *n, path) {
                self.tell("Not overwritten", &format!("The scan changed while the question was open, so nothing was overwritten.\n\n{}", path.display()));
                return;
            }
            if let Some(why) = self.overwrite_refusal(*n, path) {
                self.tell("Not overwritten", &why);
                return;
            }
        }
        let total = self.tree.as_ref().map_or(0, |t| picked.iter().map(|(n, _)| t.nodes[*n].size).sum());
        self.manual_overwrite(picked.into_iter().map(|(_, p)| p).collect(), total);
    }

    /// The worker and its card, with the same checks as a Delete from the tree: the Keep list is
    /// read again per item, a path skipped in Settings is left, and each item is checked again
    /// after it is opened. `total` is what the scan said the items hold, for the card's bar;
    /// progress counts the same measure (each item's own bytes) as it goes.
    fn manual_overwrite(&mut self, paths: Vec<PathBuf>, total: u64) {
        use sprawl_advisor::clean::Spare;
        if self.advisor.deleting.is_some() {
            return;
        }
        let confirmed = self.advisor.memory.kept_paths();
        let skipped_at_confirmation = sprawl_advisor::exclusions::configured();
        let since = self.active_began();
        let seen = self.active_tree().map(sprawl_advisor::clean::seen_in);
        let stop = Arc::new(AtomicBool::new(false));
        self.advisor.delete_stop = Some(stop.clone());
        let at = std::time::Instant::now();
        self.own_deletes.extend(paths.iter().map(|p| (p.to_string_lossy().trim_end_matches(std::path::MAIN_SEPARATOR).to_lowercase(), at)));
        self.marked.clear();
        let (tx, rx) = std::sync::mpsc::channel();
        self.advisor.deleting = Some(rx);
        self.advisor.delete_total = (total, DeleteVerb::Overwrite, paths.len());
        crate::state::text(&self.root, "FootLeft", "Overwriting and deleting...");
        self.delete_card(Some(0));
        std::thread::spawn(move || {
            let (mut results, mut notes, mut damaged) = (Vec::new(), Vec::new(), Vec::new());
            let mut before = 0u64;
            let mut kept_seen = confirmed;
            for path in paths {
                if stop.load(Ordering::Relaxed) {
                    notes.push(format!("{}: not overwritten, the run was stopped", path.display()));
                    continue;
                }
                let skipped = sprawl_advisor::exclusions::configured();
                if sprawl_advisor::exclusions::intersects(&path, &skipped) {
                    notes.push(format!("{}: not overwritten, it contains or is inside a folder now skipped in Settings > Scanning", path.display()));
                    continue;
                }
                // a Keep added after the question must still count: an unreadable list stops it
                if let Err(e) = sprawl_advisor::memory::refresh_keeps(&mut kept_seen) {
                    notes.push(format!("{}: not overwritten, {e}", path.display()));
                    continue;
                }
                let mut keep = kept_seen.clone();
                keep.extend(skipped);
                keep.extend(skipped_at_confirmation.iter().cloned());
                let spare = Spare { since: Some(since), keep, seen: seen.clone(), warned: None, take_new: false, take_root_replaced: None, asked: None, plan_roots: None };
                let outcome = overwrite::run(&path, &spare, &stop, &mut |n| {
                    let _ = tx.send(DelMsg::Progress(before + n));
                });
                before += outcome.bytes;
                damaged.extend(outcome.damaged);
                notes.extend(outcome.problems);
                if let Some(keep) = &outcome.first_kept_path {
                    notes.push(crate::commands::spared_path_note(keep, &kept_seen));
                }
                if outcome.more_problems > 0 {
                    notes.push(format!("and {} more were left alone", outcome.more_problems));
                }
                if outcome.kept_new + outcome.kept_chosen + outcome.kept_protected > 0 {
                    notes.push(format!(
                        "{}: kept {} new, {} chosen and {} protected items",
                        path.display(),
                        outcome.kept_new,
                        outcome.kept_chosen,
                        outcome.kept_protected
                    ));
                }
                let _ = tx.send(DelMsg::Progress(before));
                if let Some(now) = crate::shellmenu::read_now(&path) {
                    results.push((path, now));
                } else {
                    notes.push(format!("{} could not be read again; scan again to refresh it", path.display()));
                }
            }
            let _ = tx.send(DelMsg::Done(results, notes, damaged));
        });
    }

    // ------------------------------------------------------------- free space

    /// File > Wipe Free Space: checked, then asked about the drive on show.
    pub(crate) fn wipe_free_ask(&mut self) {
        if let Some(why) = self.delete_busy_refusal() {
            self.tell("Not wiped", &format!("{why}\n\nThe wipe waits until scanning, Check again and other file operations finish; screenshot runs cannot wipe."));
            return;
        }
        let root = match self.wipe_drive_root() {
            Ok(root) => root,
            Err(why) => {
                self.tell("Not wiped", &why);
                return;
            }
        };
        let drives = crate::win32::drives();
        let Some(drive) = drives.iter().find(|d| d.root.eq_ignore_ascii_case(&root.to_string_lossy())) else {
            self.tell("Not wiped", &format!("{} isn't a drive Sprawl can see.", root.display()));
            return;
        };
        if drive.kind != 3 {
            self.tell("Not wiped", &format!("{} isn't a fixed local drive: a network, removable or CD drive can't have its free space wiped from here.", root.display()));
            return;
        }
        let marker_dir = match overwrite::wipe_data_dir() {
            Ok(dir) => dir,
            Err(why) => {
                self.tell("Not wiped", &why);
                return;
            }
        };
        let review = match overwrite::review_wipe(&root) {
            Ok(review) => review,
            Err(why) => {
                self.tell("Not wiped", &why);
                return;
            }
        };
        let plan = match overwrite::wipe_plan(&review, &marker_dir) {
            Ok(plan) => plan,
            Err(why) => {
                self.tell("Not wiped", &why);
                return;
            }
        };
        if let Some(why) = plan.refusal() {
            self.tell("Free space wipe not started", &why);
            return;
        }
        let letter = root.to_string_lossy();
        let letter = letter.trim_end_matches('\\');
        let body = wipe_question(letter, &review, &plan);
        self.ask(&format!("Wipe free space on {letter}?"), &body, "Wipe free space", true, move |s| s.wipe_free_start(review, marker_dir));
    }

    /// The drive the File menu's wipe acts on: the row on show or the scan root's drive, else the
    /// one picked in the drive box. A folder on a network or device path is refused rather than
    /// quietly replaced by some other drive.
    fn wipe_drive_root(&self) -> Result<PathBuf, String> {
        if let Some(p) = self.selected_path() {
            return overwrite::drive_root(&p).ok_or_else(|| format!("{} isn't on a local drive. Pick a local drive to wipe.", p.display()));
        }
        if let Some(t) = &self.tree {
            if t.nodes.get(ROOT).is_some_and(|n| n.name != sprawl_core::MULTIPLE) {
                let p = t.path_of(ROOT);
                return overwrite::drive_root(&p).ok_or_else(|| format!("{} isn't on a local drive. Pick a local drive to wipe.", p.display()));
            }
        }
        let idx = find::<Selector>(&self.root, "DriveBox").and_then(|c| c.SelectedIndex()).unwrap_or(0).max(0) as usize;
        crate::win32::drives().get(idx).map(|d| PathBuf::from(&d.root)).ok_or_else(|| "Pick a drive to scan first, or scan a folder on the drive to wipe.".to_string())
    }

    /// "Yes": checked once more, then Windows' cipher on its own thread.
    fn wipe_free_start(&mut self, review: overwrite::WipeReview, marker_dir: PathBuf) {
        if self.advisor.wiping.is_some() {
            return;
        }
        // the world may have moved while the question was open
        if let Some(why) = self.delete_busy_refusal() {
            self.tell("Not wiped", &format!("{why}\n\nNothing was wiped."));
            return;
        }
        let plan = match overwrite::wipe_plan(&review, &marker_dir) {
            Ok(plan) => plan,
            Err(why) => {
                self.tell("Not wiped", &why);
                return;
            }
        };
        if let Some(why) = plan.refusal() {
            self.tell("Free space wipe not started", &why);
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.advisor.delete_stop = Some(stop.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        self.advisor.wiping = Some((rx, stop.clone()));
        let letter = review.label.to_string_lossy().trim_end_matches('\\').to_string();
        crate::state::text(&self.root, "FootLeft", &format!("Free space wipe for the volume reviewed as {letter}..."));
        self.wipe_card(true);
        crate::state::text(&self.root, "DeleteTitle", &format!("Free space wipe for the volume reviewed as {letter}..."));
        std::thread::spawn(move || {
            let w = overwrite::wipe_free_space(&review, &marker_dir, &stop);
            let _ = tx.send(w);
        });
    }

    /// Each frame: a free-space wipe that has finished; and, once after start, cipher's
    /// folder found left on a drive.
    pub(crate) fn wipe_free_poll(&mut self) {
        self.wipe_left_poll();
        let Some((rx, _)) = &self.advisor.wiping else { return };
        match rx.try_recv() {
            Ok(w) => {
                self.advisor.wiping = None;
                self.advisor.delete_stop = None;
                self.wipe_card(false);
                crate::state::text(&self.root, "FootLeft", "");
                let (title, body) = wipe_words(&w);
                if std::mem::take(&mut self.advisor.close_after_wipe) {
                    // "Stop and close": closed at once when the wipe left nothing to say. What
                    // it did leave (cipher's folder filling the drive, a mount still attached)
                    // is said first, and Sprawl closes on the answer.
                    if !says_before_closing(&w) {
                        return self.exit_now();
                    }
                    return self.ask(title, &format!("{body}\n\nSprawl was asked to close and closes now."), "Close Sprawl", false, |s| s.exit_now());
                }
                self.tell(title, &body);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.advisor.wiping = None;
                self.advisor.delete_stop = None;
                self.wipe_card(false);
                if self.advisor.close_after_wipe {
                    return self.exit_now();
                }
                self.tell("Free space wipe ended unexpectedly", "The wipe stopped without an answer. Scan the drive to see what is there now (nothing the drive holds was deleted by it).");
            }
        }
    }

    /// Once, some frames after start: cipher's folder left at the top of a fixed drive (see
    /// [`look_for_wipe_leftovers`]) is said, each folder once for as long as it stays.
    fn wipe_left_poll(&mut self) {
        let Some(found) = take_wipe_leftovers() else { return };
        let told = self.settings.get("wipeLeftTold").unwrap_or("").to_string();
        let (news, remember) = leftover_news(&found, &told);
        if remember != told {
            self.settings.set("wipeLeftTold", remember);
            self.persist_settings();
        }
        if !news.is_empty() {
            self.tell("A free-space wipe left its temporary files", &overwrite::leftover_scratch_words(&news));
        }
        let disks = take_shrink_leftovers();
        if !disks.is_empty() {
            self.tell("A virtual disk may still be attached", &shrink_left_words(&disks));
        }
    }

    /// The card over the window while cipher runs. It doesn't block anything; Stop ends it.
    fn wipe_card(&self, show: bool) {
        use crate::bindings::Microsoft::UI::Xaml::FrameworkElement;
        let Ok(card) = crate::state::find::<crate::bindings::Microsoft::UI::Xaml::UIElement>(&self.root, "DeleteCard") else { return };
        if !show {
            let _ = card.SetVisibility(crate::bindings::Microsoft::UI::Xaml::Visibility::Collapsed);
            return;
        }
        crate::state::text(&self.root, "DeleteTitle", "Wiping free space...");
        crate::state::text(&self.root, "DeleteSub", "Sprawl checks the reviewed volume before running Windows' cipher. The wipe can take hours.");
        if let Ok(bar) = crate::state::find::<FrameworkElement>(&self.root, "DeleteBar") {
            let _ = bar.SetWidth(0.0);
        }
        let _ = card.SetVisibility(crate::bindings::Microsoft::UI::Xaml::Visibility::Visible);
    }
}

/// At start, off the window's thread: is cipher's `EFSTMPWP` at the top of a fixed drive? See
/// [`crate::wiping_logic::look_for_wipe_leftovers`].
pub(crate) fn look_for_wipe_leftovers() {
    crate::wiping_logic::look_for_wipe_leftovers(|| crate::win32::fixed_drives().into_iter().map(PathBuf::from).collect());
}
