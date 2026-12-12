//! What the Advisor remembers, as the page changes it (1.0.16's `advisor_decide`,
//! `advisor_indexed`, `AdvForgetLearning`, `AdvManageLibrary`, `AdvPrefAdd`, `recheck_if_owed`
//! and `owed_before_cleaning`). The decisions themselves are `sprawl_shell::remembered`'s.
//!
//! A Keep (Keep it, I still use this) and a Not now are saved at once, on this thread, before
//! the finding leaves the list ([`CleanersPage::save_keep_edit`]): a clean-up or a Delete reads
//! the Keep list from disk before each item, so it finds the Keep the moment the press is done.
//! An Undo, Forget learning, the game-library preference and the preferences and labels are
//! saved as every other change of the memory is (on a worker): what they change can only
//! widen, so it waits for the next check, which an Undo owes (no review is opened before it).

use sprawl_advisor::memory::Verdict;
use sprawl_shell::cleanup_logic::key;
use sprawl_shell::remembered as rem;

use super::{AdvisorPage, Entry, Pick, Row, WHY_SEALED_WRITES};
use crate::clean_flow::OWED;

impl AdvisorPage {
    pub(super) fn copy_mcp_setup(&mut self, clipboard: impl FnOnce(&str) -> bool) {
        let said = match crate::mcp_setup::copy(clipboard) {
            Ok(()) => "Copied. Run it once in a terminal, then ask Claude Code about your disk while Sprawl is open.",
            Err(why) => why,
        };
        self.note = Some(said.into());
    }

    /// A change of the memory is refused in a run that writes nothing of the user's (a test's,
    /// a timed run's); a picture's keeps it on screen only. True when refused (said).
    fn memory_writes_refused(&mut self) -> bool {
        if self.sealed() && !self.picture {
            self.note = Some(WHY_SEALED_WRITES.into());
            return true;
        }
        false
    }

    /// Keep it, I still use this (both a Keep) or Not now on the picked finding: remembered and
    /// saved at once, then the finding leaves the list (and its ticks with it) and is listed
    /// under Remembered as hidden by a choice. A Keep that can't be saved changes nothing.
    pub(super) fn decide_picked(&mut self, verdict: Verdict) {
        if self.memory_writes_refused() {
            return;
        }
        let Some(Pick::Finding(k)) = self.sel.clone() else { return };
        let Some(i) = self.finding_at(&k) else { return };
        let (Some(tree), Some(f)) = (self.analysed.clone(), self.report.as_ref().and_then(|r| r.findings.get(i)).cloned()) else { return };
        let cl = self.cl.clone();
        let mut cl = cl.borrow_mut();
        if !cl.memory_ready() {
            self.note = Some(format!("Couldn't save what the advisor remembers: {}", cl.memory_error().unwrap_or("it couldn't be read")));
            return;
        }
        let before = cl.memory.clone();
        if let Err(e) = rem::decide(&mut cl.memory, &f, verdict) {
            self.note = Some(e);
            return;
        }
        if !cl.save_keep_edit(before) {
            self.note = Some(format!("Couldn't save what the advisor remembers: {}", cl.save_error().unwrap_or("unknown error")));
            return;
        }
        {
            let cl = &mut *cl;
            let Some(r) = self.report.as_mut() else { return };
            rem::drop_decided(r, i, &tree, &mut cl.cleanup, verdict);
            // the rows moved under the pointer: the rest of a double-click acts on nothing
            cl.flow.rows_moved = true;
        }
        drop(cl);
        self.report_revision = self.report_revision.wrapping_add(1);
        *self.plans.borrow_mut() = None;
        self.sel = None;
        self.rebuild_list();
    }

    /// Manage this Steam library myself (1.0.16's `AdvManageLibrary`): the library under the
    /// picked finding is remembered, and the findings are made again (its items go to Not
    /// recommended again).
    pub(super) fn manage_library(&mut self) {
        if self.memory_writes_refused() {
            return;
        }
        let Some((path, None)) = self.sel_finding().map(|(f, why)| (f.path.clone(), why)) else { return };
        let changed = {
            let mut cl = self.cl.borrow_mut();
            let changed = cl.memory_ready() && cl.memory.learning.manage_library(&path);
            if changed {
                cl.save_memory_now();
            }
            changed
        };
        if changed {
            self.recheck();
        }
    }

    /// Undo of a decision (Remembered's hidden findings), by the hidden finding's key: the row's
    /// own decision goes ([`rem::undo_row`]) and the rules count as changed, so the finding comes
    /// back from scratch in the check that runs on leaving Remembered; nothing is ticked by it.
    /// It acts once: the row leaves the list, and the rest of its double-click acts on nothing
    /// (the rows moved), so a second press can't take another decision that hides it now (a
    /// Keep on a folder above it) or the next row's.
    pub(super) fn undo_kept(&mut self, k: &str) {
        if self.memory_writes_refused() {
            return;
        }
        let Some((at, path)) = self.report.as_ref().and_then(|r| r.kept.iter().position(|(f, _)| key(&f.path) == k).map(|i| (i, r.kept[i].0.path.clone()))) else { return };
        let mut cl = self.cl.borrow_mut();
        if !cl.memory_ready() {
            return;
        }
        // nothing hides it now (another window undid it, or a folder compressed already): the
        // row stays as it is
        if !rem::undo_row(&mut cl.memory, &path) {
            return;
        }
        cl.save_memory_now();
        cl.flow.rows_moved = true;
        drop(cl);
        if let Some(r) = self.report.as_mut() {
            r.kept.remove(at);
        }
        self.note = Some(rem::UNDONE.into());
    }

    /// Forget learning, asked first (1.0.16's words); the findings are made again.
    pub(super) fn forget_learning(&mut self) {
        if self.memory_writes_refused() {
            return;
        }
        let (title, text, button) = rem::FORGET_LEARNING;
        if !(self.question)(self.owner, title, text, button) {
            return;
        }
        {
            let mut cl = self.cl.borrow_mut();
            if !cl.memory_ready() {
                return;
            }
            rem::forget_learning(&mut cl.memory);
            cl.save_memory_now();
        }
        self.recheck();
    }

    /// Remember: the preference typed in the box.
    pub(super) fn add_pref(&mut self) {
        if self.memory_writes_refused() {
            return;
        }
        let text = self.pref.text().to_string();
        let mut cl = self.cl.borrow_mut();
        if !cl.memory_ready() {
            return;
        }
        match rem::add_pref(&mut cl.memory, &text) {
            Ok(()) => {
                cl.save_memory_now();
                drop(cl);
                self.pref.field_mut().set_text("");
            }
            Err(e) => {
                drop(cl);
                self.note = Some(e);
            }
        }
    }

    /// Forget preference `i`, while it is still the one with these words.
    pub(super) fn forget_pref(&mut self, i: usize, text: &str) {
        if self.memory_writes_refused() {
            return;
        }
        let mut cl = self.cl.borrow_mut();
        if cl.memory.prefs.get(i).is_some_and(|p| p.text == text) && rem::forget_pref(&mut cl.memory, i) {
            cl.save_memory_now();
            cl.flow.rows_moved = true;
        }
    }

    /// Forget label `i`, while it is still the one on this pattern.
    pub(super) fn forget_label(&mut self, i: usize, pattern: &str) {
        if self.memory_writes_refused() {
            return;
        }
        let mut cl = self.cl.borrow_mut();
        if cl.memory.labels.get(i).is_some_and(|l| l.pattern == pattern) && rem::forget_label(&mut cl.memory, i) {
            cl.save_memory_now();
            cl.flow.rows_moved = true;
        }
    }

    /// The findings made again (Check again), unless a scan or a check runs.
    fn recheck(&mut self) {
        if !self.analysing() && !self.scanning && !self.picture {
            self.start_analysis();
        }
    }

    /// Away from Remembered with the rules changed there (an Undo, a label forgotten): the
    /// check they owe starts, once for each change of the rules (1.0.16's `recheck_if_owed`).
    /// True when it started.
    pub fn recheck_if_owed(&mut self) -> bool {
        if self.entry == Entry::Remembered || self.picture || self.blocked.is_some() || self.whole.is_none() {
            return false;
        }
        let (owed, gen) = {
            let cl = self.cl.borrow();
            (cl.memory.check_owed() || self.checked_rules_gen.is_some_and(|read| read < cl.memory.rules_gen), cl.memory.rules_gen)
        };
        if !owed || self.owed_tried == Some(gen) || self.analysing() || self.scanning {
            return false;
        }
        self.owed_tried = Some(gen);
        self.start_analysis();
        true
    }

    /// The rules changed since this list was made: no review opens; the check they owe starts
    /// (unless one runs) and the page says so (1.0.16's `owed_before_cleaning`). True when held.
    pub(super) fn owed_before_cleaning(&mut self) -> bool {
        let (owed, gen) = {
            let cl = self.cl.borrow();
            (cl.memory.check_owed() || self.checked_rules_gen.is_some_and(|read| read < cl.memory.rules_gen), cl.memory.rules_gen)
        };
        if !owed {
            return false;
        }
        if !self.analysing() && !self.scanning && !self.picture && self.whole.is_some() {
            self.owed_tried = Some(gen);
            if self.entry == Entry::Remembered {
                self.entry = Entry::All;
            }
            self.start_analysis();
        }
        self.note = Some(OWED.into());
        true
    }

    /// The finding hidden by a choice whose row Undo is on, by its place in the report's list.
    pub fn kept_rows(&self) -> Vec<(String, String, Verdict)> {
        self.report.as_ref().map_or_else(Vec::new, |r| r.kept.iter().map(|(f, v)| (key(&f.path), format!("{} ({}, {})", f.title, crate::listing::size(f.bytes), rem::verdict_word(*v)), *v)).collect())
    }

    /// The quiet rows as the list shows them.
    pub fn quiet_shown(&self) -> Vec<(Row, super::Group)> {
        self.cached.quiet.iter().map(|&(i, g)| (Row::Finding(i), g)).collect()
    }
}
