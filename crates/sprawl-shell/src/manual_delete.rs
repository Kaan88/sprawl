//! Delete and Shift+Delete of rows of the scan on screen (Tree View, File View, their map menus,
//! Search's rows of the scan, the Advisor's direct Delete): the one copy both front ends call.
//!
//! **This is code that deletes.** It holds 1.0.16's manual Delete as `crates/sprawl/src/commands.rs`
//! had it (with PR 27's hardening): which rows a Delete takes ([`tree_pick`]), what refuses one
//! ([`node_refusal`], [`path_refusal_with`]), the question's words and warnings ([`question_one`],
//! [`question_many`], [`surprise_warning`], [`named_warning_left`]), what a yes takes and what a
//! re-check after a long-open question does with it ([`take_of`], [`after_check`],
//! [`keeps_after`]), and the worker that deletes ([`run`]). The front ends keep only their glue:
//! the check's thread, the card, the drawn question and its press, the result's words on screen.
//!
//! The worker goes through the shared engine only: [`sprawl_advisor::clean::run_ctx`] on each
//! item (handle-based, every file checked just before it changes), with the Keep list read again
//! before each item ([`Effects::refresh_keeps`]), folders skipped in Settings read again
//! ([`Effects::exclusions`]), and the Recycle Bin from [`Effects::bin_for`] (never the shell's
//! recycle). Tests give their own [`Effects`]: none reads the real bin.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sprawl_core::{Tree, ROOT};

use crate::format::plural;

/// Why no Delete may start now: another job, a read-only run, a clean-up or other file operation.
pub const BUSY: &str = "Deletion waits until scanning, Check again and other file operations finish; screenshot runs cannot delete.";
/// One Delete at a time: a hand-picked one may be checking before its question.
pub const CHECKING: &str = "Sprawl is still checking what is in the last Delete you picked. Wait for its question, or press Esc to cancel it.";
/// A dc:/da: search holds each match's folder open while it reads its time.
pub const READING_TIMES: &str = "Deletion waits until Search has read the times its dc: or da: word asks for, as it holds those folders open meanwhile.";

/// The card while the check runs (its Stop cancels the check).
pub const CHECK_TITLE: &str = "Checking what is in there now...";
pub const CHECK_SUB: &str = "Nothing is deleted yet. Stop or Esc cancels.";
/// The card's last line while a Delete runs.
pub const CARD_NOTE: &str = "You can keep using Sprawl meanwhile. Stop ends it after the item it is on.";
/// The card's last line while the check runs (its Stop cancels: [`CHECK_SUB`] says so).
pub const CHECK_NOTE: &str = "You can keep using Sprawl meanwhile.";
/// The card's title once Stop was pressed during a Delete.
pub const STOPPING: &str = "Stopping after the item it is on...";

/// A yes this long after the check began checks again first ([`after_check`]).
pub const RECHECK_AFTER: std::time::Duration = std::time::Duration::from_secs(60);

/// The words when the scan changed under a Delete, at each point it is found.
pub const SCAN_CHANGED_CHECKING: &str = "The scan changed while Sprawl was checking, so nothing was deleted.";
pub const SCAN_CHANGED_ONE: &str = "The scan changed while the question was open, so nothing was deleted.";
pub const CHECK_LOST: &str = "Couldn't check what is in there now, so nothing was deleted.";
pub const STOPPED_UNEXPECTEDLY: &str = "The delete stopped unexpectedly. Scan again to see what is there now.";
/// The Advisor's direct Delete of a finding whose row is no longer its path in the scan.
pub const ADVISOR_STALE: &str = "The scan changed since this suggestion was made. Check again first.";

/// What a check that couldn't look says (the check's own words in `why`).
pub fn check_refused(why: &str) -> String {
    format!("Sprawl couldn't check what is in there now, so nothing was deleted.\n\n{why}.")
}

/// What a Delete from the tree does, for the card's words.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum DeleteVerb {
    #[default]
    Recycle,
    Forever,
    /// Overwrite each file once, then delete it (F9).
    Overwrite,
}

impl DeleteVerb {
    /// "Moving to the Recycle Bin", "Deleting", "Overwriting and deleting".
    pub fn doing(self) -> &'static str {
        match self {
            DeleteVerb::Recycle => "Moving to the Recycle Bin",
            DeleteVerb::Forever => "Deleting",
            DeleteVerb::Overwrite => "Overwriting and deleting",
        }
    }

    /// The close question's words while it runs: what runs, and what stays as it is.
    pub fn close_words(self) -> (&'static str, &'static str) {
        match self {
            DeleteVerb::Overwrite => ("An Overwrite and delete is still running.", "What is already overwritten and deleted stays so; the rest is left as it was."),
            DeleteVerb::Forever => ("A Delete is still running.", "What is already gone stays gone; the rest is left as it was."),
            DeleteVerb::Recycle => ("A Delete is still running.", "What has already gone to the Recycle Bin stays there; the rest is left as it was."),
        }
    }
}

/// The close question while a Delete runs (1.0.16's `ask_close`): its title, words and button.
pub fn close_question(verb: DeleteVerb) -> (&'static str, String, &'static str) {
    let (what, stays) = verb.close_words();
    ("Close Sprawl?", format!("{what}\n\nSprawl stops it after the item it is on, then closes. {stays}"), "Stop and close")
}

/// The footer while it runs, before any progress.
pub fn foot_start(permanent: bool) -> &'static str {
    if permanent { "Deleting..." } else { "Moving to the Recycle Bin..." }
}

/// The footer as it goes: "Deleting... 3.1 GB so far".
pub fn foot_progress(verb: DeleteVerb, so_far: &str) -> String {
    format!("{}... {so_far} so far", verb.doing())
}

/// The running card's title: "Deleting 3 items...".
pub fn card_title(verb: DeleteVerb, count: usize) -> String {
    format!("{} {}...", verb.doing(), plural(count as u64, "item"))
}

/// The running card's line under the bar, and the bar's share (0 to 1). `size` writes bytes.
pub fn card_sub(done: u64, total: u64, size: &dyn Fn(u64) -> String) -> (String, f64) {
    if total > 0 {
        let d = done.min(total);
        (format!("{} of {} ({}%)", size(d), size(total), d as u128 * 100 / total as u128), d as f64 / total as f64)
    } else {
        (format!("{} so far", size(done)), 0.0)
    }
}

/// The footer at the end: what went that was new since the scan.
pub fn foot_done(took_new: u64) -> String {
    if took_new > 0 { format!("Done. {} also went: created or changed after the scan.", items(took_new)) } else { String::new() }
}

/// The message at the end, if any: (title, body). `damaged`: files that took some of an
/// overwrite (said first, never cut); `notes`: what was left; `late`: [`late_text`].
pub fn end_message(damaged: Vec<String>, notes: Vec<String>, late: &str) -> Option<(&'static str, String)> {
    if !damaged.is_empty() {
        let mut body = damaged.join("\n");
        if !notes.is_empty() {
            body.push_str("\n\nLeft as they were:\n");
            body.push_str(&notes_text(notes));
        }
        Some(("Some files were damaged", body))
    } else if !notes.is_empty() {
        let body = if late.is_empty() { notes_text(notes) } else { format!("{}\n\n{late}", notes_text(notes)) };
        Some(("Some items were left alone", body))
    } else if !late.is_empty() {
        Some(("Deleted, with items that appeared meanwhile", late.to_string()))
    } else {
        None
    }
}

/// A Stop is part of the outcome, so it stays visible even when the ordinary notes are capped.
pub fn overwrite_end_message(damaged: Vec<String>, notes: Vec<String>, stopped: Option<&Path>) -> Option<(&'static str, String)> {
    let report = end_message(damaged, notes, "");
    match (report, stopped) {
        (Some((title, text)), Some(path)) => Some((title, format!("{text}\n\n{}: the run was stopped before this item finished", path.display()))),
        (None, Some(path)) => Some(("Some items were left alone", format!("{}: the run was stopped before this item finished", path.display()))),
        (report, None) => report,
    }
}

/// Which rows a Delete in Tree View takes (1.0.16's `delete`): several marked rows, or one marked
/// with the keyboard elsewhere, are [`TreePick::Many`] (the marks and the keyboard's row when it is
/// one of them, top-most); else the keyboard's row alone, never the root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreePick {
    Nothing,
    One(usize),
    Many,
}

pub fn tree_pick(marked: &std::collections::BTreeSet<usize>, selected: Option<usize>) -> TreePick {
    if marked.len() > 1 || (marked.len() == 1 && selected.is_some_and(|s| !marked.contains(&s))) {
        return TreePick::Many;
    }
    match selected.filter(|&n| n != ROOT) {
        Some(n) => TreePick::One(n),
        None => TreePick::Nothing,
    }
}

/// What File View and Search say when nothing (or something stale) is picked: (none, stale).
pub fn pick_words(files: bool) -> (&'static str, &'static str) {
    if files {
        ("Pick the files to delete first (Ctrl+click or Shift+click for several).", "Some of what is picked is not a file in this list, so nothing was deleted. Pick the files to delete again.")
    } else {
        ("Pick the results to delete first (Ctrl+click or Shift+click for several).", "The results changed since they were picked, so nothing was deleted. Pick the ones to delete again.")
    }
}

/// The Advisor offers its direct "Delete..." (to the Recycle Bin, after the same checks and
/// question as Delete in the tree) for finding `f` (1.0.16's `advisor.rs` `direct_delete`): not
/// when its remedy runs (`runnable`: it has a command and can be ticked), nor for an interrupted
/// copy or the Recycle Bin itself, an uninstall, a command, or a remedy that works in place.
pub fn direct_delete(f: &sprawl_advisor::Finding, runnable: bool) -> bool {
    use sprawl_advisor::Remedy;
    !runnable
        && !matches!(&f.source, sprawl_advisor::Source::Rule(id) if id == sprawl_advisor::dupes::INTERRUPTED || id == sprawl_advisor::clean::RECYCLE_BIN_RULE)
        && !matches!(f.remedy, Remedy::Uninstall | Remedy::Command)
        && !f.action.as_ref().is_some_and(sprawl_advisor::remedies::in_place)
}

/// [`direct_delete`] for finding `f` of a report (`counted`: the report counted it): its remedy
/// is runnable when it has a command and can be ticked.
pub fn advisor_offers(f: &sprawl_advisor::Finding, counted: bool) -> bool {
    let runnable = f.command.is_some() && crate::cleanup_logic::untickable(f, counted).is_none();
    direct_delete(f, runnable)
}

/// The Advisor's row for a finding at `path` is node `n` of `t` no longer (the scan changed since
/// the suggestion was made): its direct Delete refuses ([`ADVISOR_STALE`]).
pub fn advisor_stale(t: &Tree, n: usize, path: &Path) -> bool {
    use crate::cleanup_logic::key;
    n >= t.nodes.len() || key(&t.path_of(n)).trim_end_matches('\\') != key(path).trim_end_matches('\\')
}

/// Why node `n` of `t` (at `path`) may not be deleted from the scan on screen, past the busy
/// refusals (1.0.16's `delete_refusal_with`): a view loaded from CSV, one of several scanned
/// folders itself, a folder while a filter is on (`filtered`), a path refused
/// ([`path_refusal_with`]), a folder holding a protected place (or, with `named_ok`, a protected
/// name in AppData), or an item that changed kind or is gone since the scan.
pub fn node_refusal(t: &Tree, n: usize, path: &Path, named_ok: bool, filtered: bool) -> Option<String> {
    let Some(node) = t.nodes.get(n) else { return Some("It's no longer there. Scan again to refresh.".into()) };
    if t.method == sprawl_core::ScanMethod::Csv {
        return Some("This view was loaded from a CSV file, so it may not match the disk. Scan the folder to delete from it.".into());
    }
    if t.nodes[ROOT].name == sprawl_core::MULTIPLE && node.parent == Some(ROOT) {
        return Some("That is one of the scanned folders itself.".into());
    }
    if filtered && node.is_dir {
        return Some("A filter is on, so this folder holds more than you can see. Clear the filter to delete a whole folder.".into());
    }
    if let Some(why) = path_refusal_with(path, named_ok) {
        return Some(why);
    }
    let never = sprawl_advisor::safety::Never::default_list();
    let inside = never.hits_inside(t, n).into_iter().map(|(k, p)| (t.path_of(k).display().to_string(), p));
    if let Some((at, p)) = inside.into_iter().find(|(at, _)| !named_ok || never.in_app_data(at)) {
        let app = if named_ok { ", and in AppData, where an app may be using it" } else { "" };
        return Some(format!("This folder holds\n{at}\n\nwhich is protected ({p}{app}). Delete the things around it one by one instead."));
    }
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() == node.is_dir => None,
        // a junction or folder link: deleting it removes the link, not what it points to
        Ok(m) if m.file_type().is_symlink() && node.is_reparse_point() => None,
        Ok(_) => Some("It changed since the scan (a file became a folder or the other way round). Scan again first.".into()),
        Err(_) => Some("It's no longer there. Scan again to refresh.".into()),
    }
}

/// A Delete's question, made before its check runs: what it asks about (`paths`), its title and
/// button, the name-protected warning ([`named_warning_left`]) and the rest of its words, whether
/// its button is the warning colour, the items the warning names (for the worker) and those it
/// doesn't (kept by the Delete: [`Take::unnamed`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Question {
    pub paths: Vec<PathBuf>,
    pub title: &'static str,
    pub yes: &'static str,
    pub warning: String,
    pub text: String,
    pub danger: bool,
    pub warned: Warned,
    pub unnamed: Vec<PathBuf>,
}

impl Question {
    /// The question's words as shown: what the check found at the top (`found`; None for the
    /// Advisor's, which is asked at once), the warning, the rest; and whether the button is the
    /// warning colour.
    pub fn shown(&self, found: Option<&sprawl_advisor::clean::Surprises>) -> (String, bool) {
        let extra = found.map(surprise_warning).unwrap_or_default();
        let danger = self.danger || !extra.is_empty();
        (format!("{extra}{}{}", self.warning, self.text), danger)
    }
}

/// The title and button of a Delete's question.
pub fn title_yes(permanent: bool) -> (&'static str, &'static str) {
    if permanent { ("Delete permanently?", "Delete for good") } else { ("Move to the Recycle Bin?", "Move to the Recycle Bin") }
}

/// The question for deleting node `n` of `t` alone (1.0.16's `delete_single`). `size` writes bytes.
pub fn question_one(t: &Tree, n: usize, permanent: bool, picked: Picked, size: &dyn Fn(u64) -> String) -> Question {
    let path = t.path_of(n);
    let (warning, warned, unnamed) = if picked == Picked::ByHand { named_warning_left(t, &[n], &sprawl_advisor::safety::Never::default_list()) } else { (String::new(), None, Vec::new()) };
    let node = &t.nodes[n];
    let what = match (node.is_dir, permanent) {
        (true, true) => format!("Delete this folder permanently? It can't be brought back.\n\n{} in {}, {}", plural(node.files, "file"), plural(node.folders, "folder"), size(node.size)),
        (true, false) => format!("Move this folder to the Recycle Bin?\n\n{} in {}, {}", plural(node.files, "file"), plural(node.folders, "folder"), size(node.size)),
        (false, true) => format!("Delete this file permanently? It can't be brought back.\n\n{}", size(node.size)),
        (false, false) => format!("Move this file to the Recycle Bin?\n\n{}", size(node.size)),
    };
    let (title, yes) = title_yes(permanent);
    let left = left_alone(picked, warned.is_some());
    let text = format!("{what}\n\n{}\n\n{left}", path.display());
    let danger = permanent || warned.is_some();
    Question { paths: vec![path], title, yes, warning, text, danger, warned, unnamed }
}

/// The question for deleting `nodes` of `t` (1.0.16's `delete_nodes`): the first twelve listed.
/// One item can come here too (Tree View's marks of a folder and what is in it are the folder
/// alone): it is asked about as one.
pub fn question_many(t: &Tree, nodes: &[usize], permanent: bool, picked: Picked, size: &dyn Fn(u64) -> String) -> Question {
    let total: u64 = nodes.iter().map(|&n| t.nodes[n].size).sum();
    let list: String = nodes.iter().take(12).map(|&n| format!("{}\n", t.path_of(n).display())).collect();
    let more = if nodes.len() > 12 { format!("...and {} more\n", crate::format::thousands((nodes.len() - 12) as u64)) } else { String::new() };
    let what = match (nodes.len(), permanent) {
        (1, true) => format!("Delete this item permanently? It can't be brought back.\n\n{}", size(total)),
        (1, false) => format!("Move this item to the Recycle Bin?\n\n{}", size(total)),
        (n, true) => format!("Delete these {} items permanently? They can't be brought back.\n\n{}", crate::format::thousands(n as u64), size(total)),
        (n, false) => format!("Move these {} items to the Recycle Bin?\n\n{}", crate::format::thousands(n as u64), size(total)),
    };
    let (title, yes) = title_yes(permanent);
    let (warning, warned, unnamed) = if picked == Picked::ByHand { named_warning_left(t, nodes, &sprawl_advisor::safety::Never::default_list()) } else { (String::new(), None, Vec::new()) };
    let text = format!("{what}\n\n{list}{more}\n{}", left_alone(picked, warned.is_some()));
    let danger = permanent || warned.is_some();
    Question { paths: nodes.iter().map(|&n| t.path_of(n)).collect(), title, yes, warning, text, danger, warned, unnamed }
}

/// The check before a hand-picked Delete's question (1.0.16's `start_check` thread): the Keep
/// list as the worker reads it (another window's entries, each resolved), then what is in the
/// picked items now that the Delete would otherwise leave alone. `watch`: what an earlier
/// question couldn't read, which this check notes if it reads.
pub fn check(paths: &[PathBuf], mut spare: sprawl_advisor::clean::Spare, stop: &AtomicBool, watch: &[PathBuf], fx: &dyn Effects) -> Result<sprawl_advisor::clean::Surprises, String> {
    fx.refresh_keeps(&mut spare.keep).and_then(|()| sprawl_advisor::clean::surprises_watching(paths, &spare, 5, stop, watch))
}

/// What the check goes by: anything newer than `since` or not as the scan `seen` it is new; the
/// Keep list as it is now (`keep`); the items the warning names (`warned`).
pub fn check_spare(since: std::time::SystemTime, keep: Vec<PathBuf>, seen: Option<sprawl_advisor::clean::Seen>, warned: Warned) -> sprawl_advisor::clean::Spare {
    sprawl_advisor::clean::Spare { since: Some(since), keep, seen, warned, take_new: false, take_root_replaced: None, asked: None, plan_roots: None }
}

/// What the worker asks of Windows and the profile: [`Live`] in the app, a test's own in tests.
pub trait Effects: Send + Sync {
    /// The folders skipped in Settings > Scanning, as they are now.
    fn exclusions(&self) -> Vec<PathBuf> {
        sprawl_advisor::exclusions::configured()
    }
    /// The overwrite worker needs a checked read of the complete exclusion settings.
    fn overwrite_exclusions(&self) -> Result<Vec<PathBuf>, String> {
        Ok(self.exclusions())
    }
    /// The Keep list as saved now ([`sprawl_advisor::memory::refresh_keeps`]).
    fn refresh_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String> {
        sprawl_advisor::memory::refresh_keeps(keep)
    }
    /// The Recycle Bin for `path`'s volume, or why there is none.
    fn bin_for(&self, path: &Path) -> Result<sprawl_advisor::recycle::Bin, String> {
        sprawl_advisor::recycle::bin_for(path)
    }
    /// `path` read again after its Delete ([`read_now`]).
    fn read_now(&self, path: &Path) -> Option<Option<Tree>> {
        read_now(path)
    }
}

/// The app's [`Effects`].
pub struct Live;

impl Effects for Live {
    fn overwrite_exclusions(&self) -> Result<Vec<PathBuf>, String> {
        sprawl_advisor::exclusions::for_overwrite()
    }
}

/// `p` as it is now: a fresh scan of it, `Some(None)` when it is gone, None when it couldn't
/// be read.
pub fn read_now(p: &Path) -> Option<Option<Tree>> {
    match sprawl_core::local::scope(p) {
        Ok(_pinned) => crate::cleanup_logic::rescan(p).ok().map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}

/// What a Delete's worker did: each path as it is now (not for [`DeleteBasis::more`]), what was
/// left and why, the paths it went through (for [`DeleteBasis::more`]), and the items new since
/// the scan that went, with those of them its question didn't list.
#[derive(Default)]
pub struct Finished {
    pub results: Vec<(PathBuf, Option<Tree>)>,
    pub notes: Vec<String>,
    pub touched: Vec<PathBuf>,
    /// Exact changed names from the checked Delete. A partial removal may leave its root.
    pub removed: Vec<PathBuf>,
    pub took_new: u64,
    pub late: Late,
}

/// The Delete itself (1.0.16's `manual_delete_with` worker), on the worker's thread: each of
/// `paths` in turn through [`sprawl_advisor::clean::run_ctx`], unless Stop was pressed, it is in
/// (or holds) a folder skipped in Settings now, the Keep list can't be read, or `basis.precheck`
/// refuses it. `confirmed` and `skipped_at_confirmation`: the Keep list and the skipped folders
/// when the user said yes, which keep counting whatever later reads say. `progress` is told the
/// bytes so far, at most every 200 ms.
#[allow(clippy::too_many_arguments)]
pub fn run(paths: Vec<PathBuf>, permanent: bool, basis: DeleteBasis, confirmed: Vec<PathBuf>, skipped_at_confirmation: Vec<PathBuf>, stop: &AtomicBool, fx: &dyn Effects, progress: &mut dyn FnMut(u64)) -> Finished {
    run_with_opened_check(paths, permanent, basis, confirmed, skipped_at_confirmation, stop, fx, None, progress)
}

/// Run the manual Delete with an additional check on the handle the engine will act on.
#[allow(clippy::too_many_arguments)]
pub fn run_with_opened_check(paths: Vec<PathBuf>, permanent: bool, basis: DeleteBasis, confirmed: Vec<PathBuf>, skipped_at_confirmation: Vec<PathBuf>, stop: &AtomicBool, fx: &dyn Effects, mut opened: Option<&mut sprawl_advisor::clean::OpenedCheck<'_>>, progress: &mut dyn FnMut(u64)) -> Finished {
    use sprawl_advisor::clean::{self, Action, Spare};
    let DeleteBasis { since, seen, total: _, precheck, more, warned, take } = basis;
    // what the question listed by name goes too
    let warned = if take.warn_more.is_empty() { warned } else { Some(clean::warned_set(warned.iter().flat_map(|w| w.iter().cloned()).chain(take.warn_more.iter().cloned()))) };
    let mut f = Finished::default();
    let (mut before, mut last) = (0u64, std::time::Instant::now());
    // every Keep seen during this Delete keeps counting, even if a later read of the
    // list no longer has it
    let mut kept_seen = confirmed;
    let (mut unasked, mut unasked_paths, mut untracked) = (0u64, Vec::new(), false);
    let mut ctx = clean::RunCtx::hand_picked();
    // what the question listed, to tell apart what appears after it
    let asked = take.asked.as_ref().filter(|_| take.new).map(|a| std::sync::Arc::new(clean::Asked::new(a.iter().cloned(), take.kept.clone())));
    for path in paths {
        if stop.load(Ordering::Relaxed) {
            f.notes.push(format!("{}: not deleted, the Delete was stopped", path.display()));
            continue;
        }
        let skipped = fx.exclusions();
        if sprawl_advisor::exclusions::intersects(&path, &skipped) {
            f.notes.push(format!("{}: not deleted, it contains or is inside a folder now skipped in Settings > Scanning", path.display()));
            continue;
        }
        // a Keep added after the confirmation must still count: when the list can't be
        // read now, nothing more is deleted (an empty list would mean "nothing kept")
        if let Err(e) = fx.refresh_keeps(&mut kept_seen) {
            f.notes.push(format!("{}: not deleted, {e}", path.display()));
            continue;
        }
        // Keeps the user was shown and went past go; one added since still keeps
        let mut keep = keeps_after(&kept_seen, &take);
        keep.extend(skipped);
        keep.extend(skipped_at_confirmation.iter().cloned());
        // the last look at this very item, immediately before it goes (Search rows
        // from other drives: still there, same kind, no link, not protected, a file
        // still the size and date the result showed)
        if let Some(why) = precheck.as_ref().and_then(|check| check(&path)) {
            f.notes.push(format!("{}: not deleted, {why}", path.display()));
            continue;
        }
        if stop.load(Ordering::Relaxed) {
            f.notes.push(format!("{}: not deleted, the Delete was stopped", path.display()));
            continue;
        }
        let take_root_replaced = replaced_root(&take, &path);
        let spare = Spare { since: Some(since), keep, seen: seen.clone(), warned: warned.clone(), take_new: take.new, take_root_replaced, asked: asked.clone(), plan_roots: None };
        let mut bin = (!permanent).then(|| fx.bin_for(&path));
        let mut item_progress = |n| {
            if last.elapsed().as_millis() >= 200 {
                last = std::time::Instant::now();
                progress(before + n);
            }
        };
        let outcome = if let Some(check) = opened.as_deref_mut() {
            clean::remove_ctx_checked(&path, &spare, bin.as_mut(), stop, &mut ctx, check, &mut item_progress)
        } else {
            clean::run_ctx(&path, &Action::Remove, &spare, bin.as_mut(), stop, &mut ctx, &mut item_progress)
        };
        before += outcome.freed + outcome.recycled;
        f.notes.extend(outcome.problems.iter().cloned());
        if let Some(keep) = &outcome.first_kept_path {
            if take.unseen.contains(keep) {
                f.notes.push(format!("{} couldn't be read when Sprawl checked before asking, so it was left as it is.", keep.display()));
            } else {
                f.notes.push(spared_path_note(keep, &kept_seen));
            }
        }
        f.took_new += outcome.took_new;
        unasked += outcome.unasked;
        untracked |= outcome.untracked;
        unasked_paths.extend(outcome.unasked_paths.iter().cloned());
        if let Some(why) = left_note(&outcome) {
            f.notes.push(format!("{}: {why}", path.display()));
        }
        if more && outcome.stopped {
            f.notes.push(format!("{}: the Delete stopped while working on this item", path.display()));
        }
        if more {
            // not in the scan on screen: nothing to read back into it
            if opened.is_none() || !outcome.removed.is_empty() {
                f.touched.push(path);
                f.removed.extend(outcome.removed);
            }
        } else if let Some(now) = fx.read_now(&path) {
            f.results.push((path, now));
        } else {
            f.notes.push(format!("{} could not be read again; scan again to refresh it", path.display()));
        }
    }
    unasked_paths.truncate(10);
    f.late = Late { count: unasked, paths: unasked_paths, untracked };
    f
}

/// What a Delete leaves alone because of when and what the scan (or fresh check) saw, and what
/// it runs just before each item. See [`run`].
pub struct DeleteBasis {
    /// Anything created or changed after this stays.
    pub since: std::time::SystemTime,
    /// What the scan saw at a path (None: nothing is known).
    pub seen: Option<sprawl_advisor::clean::Seen>,
    /// What the items hold, for the card's bar.
    pub total: u64,
    /// Run in the worker immediately before each item: `Some(why)` leaves that item alone.
    pub precheck: Option<Precheck>,
    /// Rows from other drives or saved scans: the paths are reported with `DelMsg::Touched`
    /// instead of being read back into the scan on screen.
    pub more: bool,
    /// A Delete picked by hand from the scan, confirmed past a warning: the items the warning
    /// named go too ([`sprawl_advisor::clean::Spare::warned`]). None for the Advisor and for
    /// Search's rows from other drives and saved scans.
    pub warned: Warned,
    /// A Delete picked by hand and confirmed past [`surprise_warning`]: what goes too.
    pub take: Take,
}

/// [`DeleteBasis::precheck`]: run on each path just before it goes; `Some(why)` leaves it.
pub type Precheck = std::sync::Arc<dyn Fn(&std::path::Path) -> Option<String> + Send + Sync>;

/// What a hand-picked Delete takes that a Delete otherwise leaves alone, once the user said yes
/// knowing it: anything new or changed since the scan inside the picked items (`new`, see
/// [`sprawl_advisor::clean::Spare::take_new`]), the kept items listed (`kept`) and the Keep
/// entries the check found covering or inside them (`waived`: those entries, and no Keep added
/// since), the picked items that aren't the ones scanned (`replaced`), and the
/// name-protected items the check found besides those the warning named (`warn_more`).
/// `asked`: every new item the check counted, to tell later which went without being in the
/// question (None: too many to keep). `unseen`: what the check couldn't open or list whole,
/// which the Delete leaves as it is ([`keeps_after`]). `keeps_unshown`: the Keep entries past
/// those the question listed, which the Delete keeps whatever the Keep list says by then
/// ([`keeps_after`]). Nothing for every other Delete.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Take {
    pub new: bool,
    pub kept: Vec<PathBuf>,
    pub waived: Vec<PathBuf>,
    pub replaced: Vec<sprawl_advisor::clean::Replaced>,
    pub warn_more: Vec<PathBuf>,
    pub asked: Option<Vec<PathBuf>>,
    pub unseen: Vec<PathBuf>,
    pub keeps_unshown: Vec<PathBuf>,
    /// The name-protected items the warning didn't name ([`named_warning_left`]): kept by the
    /// Delete ([`keeps_after`]), whatever else would grant them.
    pub unnamed: Vec<PathBuf>,
    /// The changed name-protected items the question said stay ([`Surprises::named_more`]):
    /// kept by the Delete ([`keeps_after`]), above any grant made at the scan or before.
    ///
    /// [`Surprises::named_more`]: sprawl_advisor::clean::Surprises::named_more
    pub named_more: Vec<PathBuf>,
}

/// What a yes to the question built from `found` takes: exactly what that question shows (the
/// Keep entries it lists, every one, are what it waives; what it names as readable now is
/// all it releases, the rest of what an earlier question promised staying in `unseen`). The one
/// place a [`Take`] that takes anything is made.
pub fn take_of(found: &sprawl_advisor::clean::Surprises) -> Take {
    Take { new: true, kept: found.kept_all.clone(), waived: found.keeps.clone(), replaced: found.replaced.clone(), warn_more: found.warn_more.clone(), asked: found.all_new.clone(), unseen: found.unseen.clone(), keeps_unshown: found.keeps_unshown.clone(), unnamed: Vec::new(), named_more: found.named_more.clone() }
}

/// What follows a hand-picked Delete's check.
pub enum AfterCheck {
    /// It couldn't look (see [`sprawl_advisor::clean::surprises`]): nothing is deleted, and
    /// the user is told why.
    Refused(String),
    /// The question, with what it found.
    Ask(sprawl_advisor::clean::Surprises),
    /// A re-check found nothing the question didn't say: the yes stands, taking this.
    Go(Take),
}

/// What follows the check that found `found`; `prior` is what the question already said, for
/// a re-check after a yes. A refusal stops the Delete, first check or re-check alike: a yes
/// takes new items the question didn't list, so it is never built from a check that didn't look.
pub fn after_check(found: Result<sprawl_advisor::clean::Surprises, String>, prior: Option<sprawl_advisor::clean::Surprises>) -> AfterCheck {
    let mut found = match found {
        Ok(f) => f,
        Err(why) => return AfterCheck::Refused(why),
    };
    let Some(prior) = prior else { return AfterCheck::Ask(found) };
    // what the question said it would leave (`prior.unseen`) stays left until a question that
    // names it as readable is answered yes. Readable means this check opened or listed that
    // very path (`found.readable`), never that it didn't come up: one it didn't reach (inside a
    // folder kept or unreadable now) stays promised. A re-check that reads some asks again,
    // naming them (`readable_now`, up to RELEASES_SHOWN; the rest stay promised, and the
    // question says so); a re-check that sees what the question saw doesn't ask again.
    use sprawl_advisor::clean::RELEASES_SHOWN;
    // every promise is carried by its exact path: one found unseen again under another spelling
    // doesn't stand in for it; read is a grant: the very path, exactly as the question had it,
    // or it stays promised
    let now: std::collections::HashSet<&std::path::Path> = found.unseen.iter().map(PathBuf::as_path).collect();
    let read: std::collections::HashSet<&std::path::Path> = found.readable.iter().map(PathBuf::as_path).collect();
    let (mut named, mut more, mut still) = (Vec::new(), 0u64, Vec::new());
    for p in &prior.unseen {
        if now.contains(p.as_path()) {
            continue;
        }
        let read_now = read.contains(p.as_path());
        if read_now && named.len() < RELEASES_SHOWN {
            named.push(p.clone());
        } else {
            more += u64::from(read_now);
            still.push(p.clone());
        }
    }
    found.unseen.extend(still);
    (found.readable_now, found.readable_more) = (named, more);
    // the Keep entries an earlier question promised not to go past stay promised, whatever the
    // list says now (another window may have taken one off it), until a question that names
    // one is answered yes
    let carried: Vec<PathBuf> = prior.keeps_unshown.iter().filter(|k| !found.keeps_unshown.contains(k) && !found.keeps.contains(k)).cloned().collect();
    found.keeps_unshown.extend(carried);
    found.keeps_more = found.keeps_unshown.len() as u64;
    // so do the changed name-protected items an earlier question said stay, unless this one
    // names them
    let carried: Vec<PathBuf> = prior.named_more.iter().filter(|p| !found.named_more.contains(p) && !found.named.contains(p)).cloned().collect();
    found.named_count += carried.len() as u64;
    found.named_more.extend(carried);
    // asked again only when there is more than the question said; the yes stands then, and
    // takes what that question showed
    if found.readable_now.is_empty() && !found_more(&prior, &found) {
        AfterCheck::Go(take_of(&prior))
    } else {
        AfterCheck::Ask(found)
    }
}

/// A later check found something the earlier question didn't say. When either found too many
/// items to compare by path, it counts as more: the question is asked again.
///
/// Paths are compared exactly: `a` found after the question named `A` is something the
/// question didn't say (another item, in a case-sensitive folder), so it asks again.
pub fn found_more(before: &sprawl_advisor::clean::Surprises, now: &sprawl_advisor::clean::Surprises) -> bool {
    let (Some(a), Some(b)) = (&before.all_new, &now.all_new) else { return true };
    fn set(v: &[PathBuf]) -> std::collections::HashSet<&std::path::Path> {
        v.iter().map(PathBuf::as_path).collect()
    }
    let more = |was: &std::collections::HashSet<&std::path::Path>, is: &[PathBuf]| is.iter().any(|p| !was.contains(p.as_path()));
    more(&set(a), b)
        || more(&set(&before.kept_all), &now.kept_all)
        || more(&set(&before.keeps), &now.keeps)
        || now.keeps_more > before.keeps_more
        || now.replaced.iter().any(|r| !before.replaced.contains(r))
        || more(&set(&before.warn_more), &now.warn_more)
        || more(&set(&before.unseen), &now.unseen)
}

/// The item the question said is at `path` instead of the one scanned, which a yes takes there
/// (its id and volume, which the walker matches too): only for the very path the question
/// named, exactly. Another spelling (`a` for `A`) isn't it, even a hard link to the same file.
pub fn replaced_root(take: &Take, path: &std::path::Path) -> Option<(u64, Option<u64>)> {
    take.replaced.iter().find(|r| r.path == path).map(|r| (r.id, r.volume))
}

/// The Keep list for a Delete that took `take`: the entries the question went past
/// (`take.waived`, the check's own entries, matched exactly as the question showed them: an
/// entry that differs even in case keeps, as a case-sensitive folder would need) are dropped;
/// every other keeps, one added after the question too, even where it covers an
/// item the question listed. What the check couldn't see keeps too: a yes takes new items, and
/// the question couldn't list any in there. So do the Keep entries past those the question
/// listed (`take.keeps_unshown`), even if another window has taken one off the list since.
pub fn keeps_after(kept: &[PathBuf], take: &Take) -> Vec<PathBuf> {
    // a grant: exact, never folded
    let waived: std::collections::HashSet<&std::path::Path> = take.waived.iter().map(PathBuf::as_path).collect();
    let mut out: Vec<PathBuf> = kept.iter().filter(|k| !waived.contains(k.as_path())).cloned().collect();
    out.extend(take.unseen.iter().cloned());
    out.extend(take.keeps_unshown.iter().cloned());
    out.extend(take.unnamed.iter().cloned());
    out.extend(take.named_more.iter().cloned());
    out
}

/// New items a hand-picked Delete took that its question didn't list: how many, the first ten,
/// and whether some couldn't be told apart (the check found too many to remember).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Late {
    pub count: u64,
    pub paths: Vec<PathBuf>,
    pub untracked: bool,
}

/// What the end of a Delete says about [`Late`] items; empty when there are none.
pub fn late_text(l: &Late) -> String {
    let mut out = String::new();
    if l.count > 0 {
        out.push_str("These appeared after Sprawl checked, so the question didn't list them. They were deleted too:\n");
        out.push_str(&few_of(&l.paths, l.count, 10));
    }
    if l.untracked {
        if !out.is_empty() { out.push('\n'); }
        out.push_str("More items appeared than Sprawl could track, so it can't say which of those deleted were in the question.\n");
    }
    out
}

/// How a Delete of the scan's nodes came about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Picked {
    /// The user picked it by hand in Tree, File View or Search (the scan's own rows): what is
    /// protected only by its name, outside AppData, is warned about rather than refused.
    ByHand,
    /// Anything else (the Advisor's suggestion): everything on the never-list is refused.
    Strict,
}

/// See [`DeleteBasis::warned`].
pub type Warned = Option<std::sync::Arc<Vec<PathBuf>>>;

/// What a card says about the items left alone: the first twelve, and how many more there were.
pub fn notes_text(notes: Vec<String>) -> String {
    let shown: Vec<String> = notes.iter().take(12).cloned().collect();
    let more = notes.len().saturating_sub(shown.len());
    let mut text = shown.join("\n");
    if more > 0 {
        text.push_str(&format!("\n...and {more} more"));
    }
    text
}

/// "1 item", "3 items".
pub fn items(n: u64) -> String {
    if n == 1 { "1 item".into() } else { format!("{n} items") }
}

/// The question's last line: what the Delete still leaves alone.
pub fn left_alone(picked: Picked, warned: bool) -> &'static str {
    match (picked, warned) {
        (Picked::ByHand, _) => "Files another program has open, and protected places such as Windows' own folders, are left alone; every file is checked just before it changes.",
        (Picked::Strict, true) => "New and kept items are left alone; every file is checked just before it changes.",
        (Picked::Strict, false) => "New, kept and protected items are left alone; every file is checked just before it changes.",
    }
}

/// Up to five paths, then how many more.
fn few(paths: &[PathBuf], count: u64) -> String {
    few_of(paths, count, 5)
}

/// Up to `at_most` paths, then how many more of `count`.
fn few_of(paths: &[PathBuf], count: u64, at_most: usize) -> String {
    let mut s: String = paths.iter().take(at_most).map(|p| format!("{}\n", p.display())).collect();
    let shown = paths.len().min(at_most) as u64;
    if count > shown {
        s.push_str(&format!("...and {} more\n", count - shown));
    }
    s
}

/// The top of a hand-picked Delete's question when it would otherwise skip something: what is
/// new or changed since the scan, and what is on the Keep list, said plainly with the paths.
/// Empty when there is neither.
pub fn surprise_warning(s: &sprawl_advisor::clean::Surprises) -> String {
    let mut out = String::new();
    for r in &s.replaced {
        out.push_str(&format!("This is not the folder that was scanned: another disk or folder is at {} now. Sizes shown are from the scan, not what is there. Everything in it will be deleted. Scan again first if you're not sure.\n\n", r.path.display()));
    }
    if s.new_count > 0 {
        let (were, they) = if s.new_count == 1 { ("was", "It'll") } else { ("were", "They'll") };
        out.push_str(&format!("{} in here {were} created or changed after the scan, so not in what you see (a build or an app is probably still writing here). {they} be deleted too:\n{}\n", items(s.new_count), few(&s.new, s.new_count)));
    }
    if s.kept_count > 0 && s.keeps_unshown.is_empty() {
        let (is, they) = if s.kept_count == 1 { ("is", "It'll") } else { ("are", "They'll") };
        out.push_str(&format!("{} in here {is} on your Keep list, which Sprawl normally leaves alone. {they} be deleted too:\n{}\n", items(s.kept_count), few(&s.kept, s.kept_count)));
    } else if s.kept_count > 0 {
        // Keep entries past those listed aren't gone past: what they cover (or hold) stays, so
        // only the rest is said to go
        let covered = |k: &PathBuf| s.keeps_unshown.iter().any(|u| sprawl_advisor::clean::path_within(k, u) || sprawl_advisor::clean::path_within(u, k));
        let going: Vec<PathBuf> = s.kept_all.iter().filter(|k| !covered(k)).cloned().collect();
        let n = going.len() as u64;
        if n > 0 {
            let (is, they) = if n == 1 { ("is", "It'll") } else { ("are", "They'll") };
            out.push_str(&format!("{} in here {is} on your Keep list, which Sprawl normally leaves alone. {they} be deleted too:\n{}\n", items(n), few(&going, n)));
        }
        let stay = s.kept_count.saturating_sub(n);
        if stay > 0 {
            let (stays, them) = if stay == 1 { ("stays", "it") } else { ("stay", "them") };
            out.push_str(&format!("{} on your Keep list in here {stays}, whole or in part: Keep entries this question doesn't list cover {them}.\n\n", items(stay)));
        }
    }
    // every Keep entry a yes goes past, by name: a yes waives these and no others
    if !s.keeps.is_empty() {
        let (one, these) = if s.keeps.len() == 1 { ("This entry", "it") } else { ("These entries", "them") };
        out.push_str(&format!("{one} of your Keep list would be gone past for this Delete (the list itself keeps {these}):\n{}", few_of(&s.keeps, s.keeps.len() as u64, s.keeps.len())));
        if s.keeps_more > 0 {
            out.push_str(&format!("{} more {} of your Keep list in here aren't gone past: what they keep stays.\n", s.keeps_more, if s.keeps_more == 1 { "entry" } else { "entries" }));
        }
        out.push('\n');
    }
    if !s.unseen.is_empty() {
        let n = s.unseen.len() as u64;
        let (they, it) = if n == 1 { ("it", "It") } else { ("them", "They") };
        out.push_str(&format!("{} in here couldn't be read, so Sprawl can't say what is in {they}. {it} will be left as {}:\n{}\n", items(n), if n == 1 { "it is" } else { "they are" }, few(&s.unseen, n)));
    }
    if !s.readable_now.is_empty() {
        let n = s.readable_now.len() as u64;
        let (they, them, it) = if n == 1 { ("it was", "it", "It'll") } else { ("they were", "them", "They'll") };
        out.push_str(&format!("{} in here couldn't be read when Sprawl asked before, so {they} to be left. Sprawl can read {them} now. {it} be deleted too:\n{}", items(n), few_of(&s.readable_now, n, s.readable_now.len())));
        if s.readable_more > 0 {
            out.push_str(&format!("{} more that couldn't be read before can be now, but aren't named here, so they're still left as they are.\n", items(s.readable_more)));
        }
        out.push('\n');
    }
    if s.named_count > 0 {
        // only those named go; the rest stay protected, and the question says so
        let n = s.named.len() as u64;
        let (were, they) = if n == 1 { ("was", "It'll") } else { ("were", "They'll") };
        out.push_str(&format!("{} in here {were} changed after the scan, and {} protected by name (a password vault, saved passwords, mail, a disk image and the like). {they} be deleted too:\n{}", items(n), if n == 1 { "is" } else { "are" }, few_of(&s.named, n, s.named.len())));
        let more = s.named_count.saturating_sub(n);
        if more > 0 {
            out.push_str(&format!("{} more like these {}: Sprawl leaves {} alone.\n", items(more), if more == 1 { "stays" } else { "stay" }, if more == 1 { "it" } else { "them" }));
        }
        out.push('\n');
    }
    out
}

/// Why a Delete left part of an item, in plain words; None when nothing was left that way
/// (problems such as a file in use come with their own reasons).
pub fn left_note(o: &sprawl_advisor::clean::Outcome) -> Option<String> {
    let mut parts = Vec::new();
    if o.kept_new > 0 {
        parts.push(format!("{} created or changed after the scan (scan again to see them)", items(o.kept_new)));
    }
    if o.kept_chosen > 0 {
        parts.push(format!("{} on your Keep list or in a folder skipped in Settings", items(o.kept_chosen)));
    }
    if o.kept_protected > 0 {
        parts.push(format!("{} Sprawl protects (passwords, mail, disk images and the like)", items(o.kept_protected)));
    }
    (!parts.is_empty()).then(|| format!("left alone: {}", parts.join("; ")))
}

/// The delete and overwrite workers put Keeps and scan exclusions in the same Spare.
pub fn spared_path_note(path: &std::path::Path, kept: &[PathBuf]) -> String {
    if kept.iter().any(|k| k == path) {
        format!("{}.", sprawl_advisor::memory::keep_reason(path))
    } else {
        format!("{} is skipped in Settings > Scanning > Folders to skip.", path.display())
    }
}

/// Why `path` may not be deleted whatever it is: inside a folder skipped in Settings >
/// Scanning, written in a way Sprawl won't touch, or on the never-list (or above an entry of
/// it). The one list every Delete goes by: the scan's rows, and the Search tab's other-drive
/// rows at the question and again in the worker just before each item.
pub fn path_refusal(path: &std::path::Path) -> Option<String> {
    path_refusal_with(path, false)
}

/// [`path_refusal`]; with `named_ok` (a Delete picked by hand from the scan, which warns instead)
/// an entry that only names an item found anywhere ([`sprawl_advisor::safety::found_by_name`])
/// doesn't refuse, unless the path is in AppData ([`sprawl_advisor::safety::Never::place_hit`]).
pub fn path_refusal_with(path: &std::path::Path, named_ok: bool) -> Option<String> {
    path_refusal_by(path, sprawl_advisor::exclusions::configured, |s| {
        let never = sprawl_advisor::safety::Never::default_list();
        if !never.complete() { return Err(()); }
        Ok(if named_ok { never.place_hit(s) } else { never.hit(s) }.map(str::to_owned))
    })
}

pub fn path_refusal_by(
    path: &std::path::Path,
    exclusions: impl FnOnce() -> Vec<std::path::PathBuf>,
    protected: impl FnOnce(&str) -> Result<Option<String>, ()>,
) -> Option<String> {
    if sprawl_advisor::exclusions::intersects(path, &exclusions()) {
        return Some("This path contains or is inside a folder excluded in Settings > Scanning.".into());
    }
    let s = path.display().to_string();
    let bad_seg = s.split('\\').skip(1).any(|g| g == "." || g == ".." || g.ends_with('.') || g.ends_with(' '));
    if !path.is_absolute() || s.contains(['*', '?']) || bad_seg {
        return Some(format!("Sprawl won't delete a path written like this:\n{s}"));
    }
    match protected(&s) {
        Err(()) => Some("Sprawl couldn't work out where Windows keeps its own folders, so it won't delete anything.".into()),
        Ok(Some(p)) => Some(format!("{s}\n\nis protected (it matches {p}). Deleting it could break Windows, an app or your profile.")),
        Ok(None) => None,
    }
}
/// How many name-protected items a Delete's warning names one by one ([`named_warning`]).
pub const NAMED_SHOWN: usize = 20;

/// The warning put at the top of a hand-picked Delete's question when what goes is, or holds,
/// items on the never-list only by their name: up to [`NAMED_SHOWN`] (path and entry), then how
/// many more stay; and exactly the items it names, for the worker ([`DeleteBasis::warned`]).
/// Every item it doesn't name stays protected: so one that holds an unnamed one, or lies inside
/// one, isn't named either (it would take it, or never be reached). Empty and None when there
/// are none.
pub fn named_warning(t: &sprawl_core::Tree, nodes: &[usize], never: &sprawl_advisor::safety::Never) -> (String, Warned) {
    let (w, warned, _) = named_warning_left(t, nodes, never);
    (w, warned)
}

/// [`named_warning`], and the name-protected items it didn't name: what the Delete keeps
/// whatever else would grant them ([`Take::unnamed`]).
pub fn named_warning_left(t: &sprawl_core::Tree, nodes: &[usize], never: &sprawl_advisor::safety::Never) -> (String, Warned, Vec<PathBuf>) {
    let mut hits: Vec<(String, String)> = Vec::new();
    for &n in nodes {
        let path = t.path_of(n).display().to_string();
        if let Some(p) = never.all_hits(&path).into_iter().find(|h| sprawl_advisor::safety::found_by_name(h)) {
            hits.push((path, p.to_string()));
        }
        hits.extend(never.hits_inside(t, n).into_iter().map(|(k, p)| (t.path_of(k).display().to_string(), p.to_string())));
    }
    if hits.is_empty() {
        return (String::new(), None, Vec::new());
    }
    hits.sort();
    hits.dedup();
    // the first ones are named; one that holds an item not named, or lies inside one, isn't
    // named either, until none does: what the worker may take is exactly what is named
    let mut shown: Vec<(String, String)> = hits.iter().take(NAMED_SHOWN).cloned().collect();
    let mut left: Vec<PathBuf> = hits.iter().skip(NAMED_SHOWN).map(|(at, _)| PathBuf::from(at)).collect();
    loop {
        let (keep, out): (Vec<_>, Vec<_>) = shown.into_iter().partition(|(at, _)| {
            let at = std::path::Path::new(at);
            !left.iter().any(|o| sprawl_advisor::clean::within_ascii(o, at) || sprawl_advisor::clean::within_ascii(at, o))
        });
        shown = keep;
        if out.is_empty() {
            break;
        }
        left.extend(out.into_iter().map(|(at, _)| PathBuf::from(at)));
    }
    let warned = sprawl_advisor::clean::warned_set(shown.iter().map(|(at, _)| PathBuf::from(at)));
    let list: String = shown.iter().map(|(at, p)| format!("{at}  ({p})\n")).collect();
    let more = match left.len() {
        0 => String::new(),
        1 => "...and 1 more like these, which stays: Sprawl leaves it, and what is in it, alone\n".to_string(),
        n => format!("...and {n} more like these, which stay: Sprawl leaves them, and what is in them, alone\n"),
    };
    (format!("Careful: this looks like saved passwords, cookies, site storage, chat data, a password vault, mail, a wallet or a disk image:\n{list}{more}\nGo ahead only if you don't need it (a test or leftover browser profile, say). Sprawl would normally leave these alone.\n\n"), Some(warned), left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overwrite_report_keeps_the_stop_even_when_notes_are_capped() {
        let notes = (0..20).map(|n| format!("fixture note {n}")).collect();
        let (title, body) = overwrite_end_message(vec!["damaged fixture".into()], notes, Some(Path::new("last folder"))).unwrap();
        assert_eq!(title, "Some files were damaged");
        assert!(body.starts_with("damaged fixture"));
        assert!(!body.contains("fixture note 19"));
        assert!(body.ends_with("last folder: the run was stopped before this item finished"));
    }

    /// A hand-picked Delete on a leftover test browser profile outside AppData (here in the
    /// repository's target folder): warned about (up to twenty items, then how many more stay),
    /// not refused. Overwrite and Search's Delete still refuse; a place on the never-list, and what
    /// is protected by name in AppData, is refused by every Delete.
    #[test]
    fn a_test_profile_is_warned_about_not_refused() {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        let base = repo.join("target").join(format!("sprawl-delete-warn-{}", std::process::id()));
        let never = sprawl_advisor::safety::Never::default_list();
        if never.in_app_data(&base.to_string_lossy()) {
            eprintln!("skipped: the checkout is inside AppData, and this test needs a folder outside it");
            return;
        }
        let _ = std::fs::remove_dir_all(&base);
        let prof = base.join("target").join("work-mux").join("resume-mse-chrome");
        std::fs::create_dir_all(prof.join("Default").join("Network")).unwrap();
        std::fs::write(prof.join("Default").join("Login Data"), b"x").unwrap();
        std::fs::write(prof.join("Default").join("Network").join("Cookies"), b"x").unwrap();
        for i in 0..6 {
            std::fs::write(prof.join(format!("disk{i}.vhdx")), b"x").unwrap();
        }
        let tb = base.join("Thunderbird").join("Profiles");
        std::fs::create_dir_all(&tb).unwrap();
        std::fs::write(tb.join("old.vhdx"), b"x").unwrap();
        std::fs::write(base.join("notes.txt"), b"x").unwrap();
        let tree = sprawl_core::scan(&base, |_| {}).unwrap();
        let n = sprawl_advisor::find_path(&tree, &prof).unwrap();
        // what Overwrite and every clean-up go by still finds it
        assert!(never.hit_inside(&tree, n).is_some());
        // the folder itself is no place on the never-list
        assert!(path_refusal_with(&prof, true).is_none());
        let (w, warned) = named_warning(&tree, &[n], &never);
        assert!(w.starts_with("Careful:") && w.contains("cookies, site storage, chat data"), "{w}");
        assert!(w.contains("Cookies") && w.contains("Login Data") && w.contains("disk5.vhdx") && !w.contains("...and"), "{w}");
        // all eight are named, and each is in the set the worker goes by
        let warned = warned.unwrap();
        assert_eq!(warned.len(), 8);
        let spare = sprawl_advisor::clean::Spare { warned: Some(warned), ..Default::default() };
        assert!(spare.was_warned(&prof.join("disk5.vhdx")) && !spare.was_warned(&prof.join("a-new.vhdx")));
        // one named item picked on its own: refused by the strict check, warned about by the tree's
        let disk = prof.join("disk0.vhdx");
        assert!(path_refusal(&disk).is_some() && path_refusal_with(&disk, true).is_none());
        let d = sprawl_advisor::find_path(&tree, &disk).unwrap();
        assert!(named_warning(&tree, &[d], &never).0.contains(r"?:\**\*.vhdx"));
        // a named folder holding more named items: it and what is inside are listed and counted
        let t = sprawl_advisor::find_path(&tree, &tb).unwrap();
        let (w, warned) = named_warning(&tree, &[t], &never);
        assert!(w.contains(r"?:\**\Thunderbird\Profiles") && w.contains("old.vhdx"), "{w}");
        assert_eq!(warned.unwrap().len(), 2);
        // nothing named: no warning
        let notes = sprawl_advisor::find_path(&tree, &base.join("notes.txt")).unwrap();
        assert_eq!(named_warning(&tree, &[notes], &never), (String::new(), None));
        // a place, or a name in AppData, is refused either way
        for p in [r"C:\Windows\System32", r"C:\Users\sam\AppData\Local\Google\Chrome\User Data\Default\Login Data", r"C:\Users\sam\AppData\Roaming\Telegram Desktop\tdata", r"C:\Users\sam\AppData\Roaming\SomeApp\Network\Cookies", r"C:\Users\sam\AppData\Local\Steam\htmlcache\Default\Login Data"] {
            let p = std::path::Path::new(p);
            assert!(path_refusal(p).is_some() && path_refusal_with(p, true).is_some(), "{}", p.display());
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 10 #5: the worker takes only the name-protected items the warning
    /// names. Past twenty, the rest stay protected and the question says so; a named folder
    /// that holds one not named isn't named either (it would take it), nor what is inside it.
    #[test]
    fn the_worker_takes_only_the_named_items_the_warning_names() {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        let base = repo.join("target").join(format!("sprawl-delete-named-{}", std::process::id()));
        let never = sprawl_advisor::safety::Never::default_list();
        if never.in_app_data(&base.to_string_lossy()) {
            eprintln!("skipped: the checkout is inside AppData, and this test needs a folder outside it");
            return;
        }
        let _ = std::fs::remove_dir_all(&base);
        let many = base.join("many");
        std::fs::create_dir_all(&many).unwrap();
        let disks: Vec<PathBuf> = (0..NAMED_SHOWN + 5).map(|i| many.join(format!("disk{i:02}.vhdx"))).collect();
        for d in &disks {
            std::fs::write(d, b"x").unwrap();
        }
        let tb = base.join("Thunderbird").join("Profiles");
        std::fs::create_dir_all(&tb).unwrap();
        for i in 0..NAMED_SHOWN {
            std::fs::write(tb.join(format!("a{i:02}.vhdx")), b"x").unwrap();
        }
        let tree = sprawl_core::scan(&base, |_| {}).unwrap();
        let n = sprawl_advisor::find_path(&tree, &many).unwrap();
        let (w, warned) = named_warning(&tree, &[n], &never);
        let warned = warned.unwrap();
        assert_eq!(warned.as_slice(), &disks[..NAMED_SHOWN], "exactly the ones named");
        assert!(w.contains("disk19.vhdx") && !w.contains("disk20.vhdx") && w.contains("...and 5 more like these, which stay"), "{w}");
        // the Delete, as its worker goes by the warning: the named ones go, the rest stay
        let spare = sprawl_advisor::clean::Spare { warned: Some(warned), ..Default::default() };
        let o = sprawl_advisor::clean::run(&many, &sprawl_advisor::clean::Action::Remove, &spare, &std::sync::atomic::AtomicBool::new(false), &mut |_| {});
        assert!(disks[..NAMED_SHOWN].iter().all(|d| !d.exists()), "{:?}", o.problems);
        assert!(disks[NAMED_SHOWN..].iter().all(|d| d.exists()), "the ones not named stay");
        // a named folder holding 20 named items: 21 in all, so the folder holds one not named;
        // neither it nor what is inside it is named, and all of it stays
        let t = sprawl_advisor::find_path(&tree, &tb).unwrap();
        let (w, warned) = named_warning(&tree, &[t], &never);
        assert!(warned.unwrap().is_empty() && w.contains("...and 21 more like these, which stay"), "{w}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 12 #2: the live overflow ("N more like these stay") is kept by the
    /// Delete, and carried across a re-ask until a question names it.
    #[test]
    fn the_live_overflow_is_kept_and_carried() {
        use sprawl_advisor::clean::Surprises;
        let six = PathBuf::from(r"D:\x\v5.kdbx");
        let named: Vec<PathBuf> = (0..5).map(|i| PathBuf::from(format!(r"D:\x\v{i}.kdbx"))).collect();
        let q = Surprises { all_new: Some(named.iter().chain([&six]).cloned().collect()), named: named.clone(), named_count: 6, named_more: vec![six.clone()], ..Default::default() };
        assert!(keeps_after(&[], &take_of(&q)).contains(&six));
        // a re-check that no longer finds it changed, and something new: still kept
        let r = Surprises { all_new: Some(named.iter().cloned().chain([PathBuf::from(r"D:\x\new")]).collect()), named: named.clone(), named_count: 5, ..Default::default() };
        match after_check(Ok(r), Some(q)) {
            AfterCheck::Ask(a) => assert!(a.named_more.contains(&six) && keeps_after(&[], &take_of(&a)).contains(&six), "{a:?}"),
            _ => panic!("something new: asked again"),
        }
    }

    /// Astra on PR 27, round 12 #1: picked items the warning didn't name are carried as
    /// explicit keeps. 25 files inside `Thunderbird\Profiles\work`: 20 named, the other five
    /// kept by the Delete whatever the Keep list says.
    #[test]
    fn picked_items_the_warning_did_not_name_are_kept() {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        let base = repo.join("target").join(format!("sprawl-delete-unnamed-{}", std::process::id()));
        let never = sprawl_advisor::safety::Never::default_list();
        if never.in_app_data(&base.to_string_lossy()) {
            eprintln!("skipped: the checkout is inside AppData, and this test needs a folder outside it");
            return;
        }
        let _ = std::fs::remove_dir_all(&base);
        let work = base.join("Portable").join("Thunderbird").join("Profiles").join("work");
        std::fs::create_dir_all(&work).unwrap();
        let files: Vec<PathBuf> = (0..25).map(|i| work.join(format!("note{i:02}.txt"))).collect();
        for f in &files {
            std::fs::write(f, b"x").unwrap();
        }
        let tree = sprawl_core::scan(&base, |_| {}).unwrap();
        let nodes: Vec<usize> = files.iter().map(|f| sprawl_advisor::find_path(&tree, f).unwrap()).collect();
        let (w, warned, unnamed) = named_warning_left(&tree, &nodes, &never);
        assert_eq!(warned.unwrap().as_slice(), &files[..NAMED_SHOWN]);
        assert_eq!(unnamed, files[NAMED_SHOWN..], "{w}");
        let take = Take { unnamed, ..Default::default() };
        let keep = keeps_after(&[], &take);
        assert!(files[NAMED_SHOWN..].iter().all(|f| keep.contains(f)), "kept by the Delete");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The question lists what is new and what is kept, up to five each, then how many more.
    #[test]
    fn the_question_lists_new_and_kept_items() {
        let new: Vec<PathBuf> = (0..5).map(|i| PathBuf::from(format!(r"C:\w\target\n{i}"))).collect();
        let s = sprawl_advisor::clean::Surprises { new: new.clone(), new_count: 8, kept: vec![PathBuf::from(r"C:\w\target\k")], kept_count: 1, keeps: vec![PathBuf::from(r"C:\w\target\k")], ..Default::default() };
        let w = surprise_warning(&s);
        assert!(w.starts_with("8 items in here were created or changed after the scan"), "{w}");
        assert!(w.contains("They'll be deleted too:\n") && w.contains(r"C:\w\target\n4") && w.contains("...and 3 more"), "{w}");
        assert!(w.contains("1 item in here is on your Keep list") && w.contains(r"C:\w\target\k"), "{w}");
        assert_eq!(surprise_warning(&Default::default()), "");
        assert!(!left_alone(Picked::ByHand, false).contains("New"));
        assert!(left_alone(Picked::Strict, false).starts_with("New, kept"));
        let o = sprawl_advisor::clean::Outcome { kept_protected: 2, ..Default::default() };
        assert_eq!(left_note(&o).unwrap(), "left alone: 2 items Sprawl protects (passwords, mail, disk images and the like)");
        assert_eq!(left_note(&Default::default()), None);
    }

    /// A picked item that isn't the one scanned, and changed name-protected items, are said
    /// apart, at the very top for the first.
    #[test]
    fn the_question_says_when_the_item_is_not_the_scanned_one() {
        let s = sprawl_advisor::clean::Surprises { replaced: vec![sprawl_advisor::clean::Replaced { path: PathBuf::from(r"D:\x"), id: 1, volume: None }], named: vec![PathBuf::from(r"D:\x\a.kdbx")], named_count: 1, new_count: 2, new: vec![PathBuf::from(r"D:\x\n")], ..Default::default() };
        let w = surprise_warning(&s);
        assert!(w.starts_with(r"This is not the folder that was scanned: another disk or folder is at D:\x now."), "{w}");
        assert!(w.contains("1 item in here was changed after the scan, and is protected by name") && w.contains(r"D:\x\a.kdbx"), "{w}");
        assert!(w.contains("2 items in here were created or changed after the scan"), "{w}");
        // round 11 #2: more changed than the question names: only those named are said to go
        let more = sprawl_advisor::clean::Surprises { named: vec![PathBuf::from(r"D:\x\a.kdbx")], named_count: 3, ..Default::default() };
        let w = surprise_warning(&more);
        assert!(w.contains("1 item in here was changed after the scan") && w.contains("2 items more like these stay: Sprawl leaves them alone."), "{w}");
    }

    /// The worker's Keep list: the entries the check found for the kept items the question
    /// listed go, exactly as listed; others keep, one that differs only in case too.
    #[test]
    fn the_keeps_shown_are_dropped_and_no_others() {
        let waived = vec![PathBuf::from(r"C:\Build\Target\Keep"), PathBuf::from(r"C:\Build"), PathBuf::from(r"C:\Build\Target\Keep\deep")];
        let take = Take { kept: vec![PathBuf::from(r"C:\Build\Target\Keep")], waived, ..Default::default() };
        let kept = [PathBuf::from(r"c:\build\target\keep"), PathBuf::from(r"C:\Build"), PathBuf::from(r"C:\Build\Target\Keep\deep"), PathBuf::from(r"C:\Build\Target\Keeper"), PathBuf::from(r"D:\Other")];
        assert_eq!(keeps_after(&kept, &take), [PathBuf::from(r"c:\build\target\keep"), PathBuf::from(r"C:\Build\Target\Keeper"), PathBuf::from(r"D:\Other")]);
        assert_eq!(keeps_after(&kept, &Take::default()), kept);
        // ASCII folding only: a look-alike (a Kelvin sign for the K) is another name
        let kelvin = Take { kept: vec![PathBuf::from("C:\\\u{212A}eep")], waived: vec![PathBuf::from("C:\\\u{212A}eep")], ..Default::default() };
        assert_eq!(keeps_after(&[PathBuf::from(r"C:\keep")], &kelvin), [PathBuf::from(r"C:\keep")]);
        // what went without being in the question is said, and so is not being able to tell
        let late = Late { count: 12, paths: (0..10).map(|i| PathBuf::from(format!(r"C:\t\{i}"))).collect(), untracked: true };
        let t = late_text(&late);
        assert!(t.contains(r"C:\t\9") && t.contains("...and 2 more") && t.contains("More items appeared than Sprawl could track"), "{t}");
        assert_eq!(late_text(&Late::default()), "");
        // too many to compare by path: asked again
        assert!(found_more(&sprawl_advisor::clean::Surprises::default(), &sprawl_advisor::clean::Surprises::default()));
        let before = sprawl_advisor::clean::Surprises { all_new: Some(vec![PathBuf::from(r"C:\t\a")]), ..Default::default() };
        assert!(!found_more(&before, &before.clone()));
        assert!(found_more(&before, &sprawl_advisor::clean::Surprises { all_new: Some(vec![PathBuf::from(r"C:\t\b")]), ..Default::default() }));
    }

    /// Only a yes to the checked question takes anything: one place builds such a Take.
    #[test]
    fn a_take_that_takes_is_built_in_one_place() {
        let code = include_str!("manual_delete.rs");
        let code = &code[..code.find("#[cfg(test)]").unwrap()];
        assert_eq!(code.matches("Take { new: true").count(), 1);
        assert_eq!(code.matches("take_of(").count(), 2, "defined, and used on a quiet re-check (each front end's yes is its other use)");
    }

    /// Astra and Fable on PR 27, rounds 7 #1 and 8 #7: what a question said it would leave
    /// stays left through a quiet re-check. A re-check that can read it now asks again, once:
    /// the new question says it goes now, and a yes to it takes it; a re-check after that
    /// question that sees what it saw doesn't ask again.
    #[test]
    fn a_promise_to_leave_something_stands_through_a_re_check() {
        use sprawl_advisor::clean::Surprises;
        let dark = PathBuf::from(r"C:\t\dark");
        let asked = Surprises { all_new: Some(vec![]), unseen: vec![dark.clone()], ..Default::default() };
        // the re-check after a minute reads it (opens it itself)
        let readable = Surprises { all_new: Some(vec![]), readable: vec![dark.clone()], ..Default::default() };
        let again = match after_check(Ok(readable.clone()), Some(asked.clone())) {
            AfterCheck::Ask(again) => again,
            _ => panic!("a re-check that would release it must ask again"),
        };
        assert_eq!(again.readable_now, std::slice::from_ref(&dark), "the new question says it can be read now");
        assert!(surprise_warning(&again).contains("Sprawl can read it now. It'll be deleted too"), "{}", surprise_warning(&again));
        // a yes to that question, after another minute: the re-check sees what it saw
        match after_check(Ok(readable.clone()), Some(again.clone())) {
            AfterCheck::Go(t) => assert!(t.unseen.is_empty(), "the question that showed it readable was answered yes"),
            _ => panic!("nothing changed since the question: it isn't asked again"),
        }
        // unreadable again by then: asked again, and left
        match after_check(Ok(asked.clone()), Some(again)) {
            AfterCheck::Ask(a) => assert_eq!(a.unseen, std::slice::from_ref(&dark)),
            _ => panic!("a change: asked again"),
        }
        // still unreadable: the yes stands, and keeps it
        match after_check(Ok(asked.clone()), Some(asked)) {
            AfterCheck::Go(t) => assert!(t.unseen.contains(&dark) && keeps_after(&[], &t).contains(&dark)),
            _ => panic!("nothing more: the yes stands"),
        }
    }

    /// Astra on PR 27, round 8 #1: only the Keep entries the question saw are waived. It listed
    /// `P\one` as kept (by its own entry); after the yes another window keeps `P`: that entry
    /// keeps, `P\two` included, though it covers `P\one`. A re-check that finds the new entry
    /// asks again.
    #[test]
    fn a_keep_added_after_the_question_keeps() {
        use sprawl_advisor::clean::Surprises;
        let (p, one) = (PathBuf::from(r"C:\t\P"), PathBuf::from(r"C:\t\P\one"));
        let found = Surprises { all_new: Some(vec![]), kept: vec![one.clone()], kept_count: 1, keeps: vec![one.clone()], kept_all: vec![one.clone()], ..Default::default() };
        let take = take_of(&found);
        assert_eq!(keeps_after(&[one.clone(), p.clone()], &take), std::slice::from_ref(&p), "the entry seen goes, the one added since keeps");
        let spare = sprawl_advisor::clean::Spare { keep: keeps_after(&[one.clone(), p.clone()], &take), ..Default::default() };
        assert!(spare.keeps(&p.join("two")) && spare.keeps(&one), "P\\two stays, and so does P\\one under the new Keep");
        let again = Surprises { keeps: vec![one, p], ..found.clone() };
        assert!(found_more(&found, &again), "a re-check that finds the new entry asks again");
    }

    /// Astra on PR 27, round 9 #1 and #2: a yes takes exactly what its question showed. The
    /// Keep entries it lists are all it waives (a nested one found by a re-check is asked about,
    /// and a yes to the earlier question doesn't waive it); what it names as readable is all it
    /// releases (past the names, the rest stay and the question says so); and a path the
    /// re-check didn't open or list itself (inside a folder kept since) isn't readable.
    #[test]
    fn a_yes_takes_exactly_what_its_question_showed() {
        use sprawl_advisor::clean::{Surprises, RELEASES_SHOWN};
        let (one, deep) = (PathBuf::from(r"C:\t\P\one"), PathBuf::from(r"C:\t\P\one\deep"));
        let q = Surprises { all_new: Some(vec![]), kept: vec![one.clone()], kept_count: 1, keeps: vec![one.clone()], kept_all: vec![one.clone()], ..Default::default() };
        let w = surprise_warning(&q);
        assert!(w.contains("This entry of your Keep list would be gone past") && w.contains(r"C:\t\P\one"), "{w}");
        // another window keeps P\one\deep before the re-check: asked again, naming it
        let r = Surprises { keeps: vec![one.clone(), deep.clone()], ..q.clone() };
        match after_check(Ok(r), Some(q.clone())) {
            AfterCheck::Ask(a) => assert!(surprise_warning(&a).contains(r"C:\t\P\one\deep")),
            _ => panic!("a new entry: asked again"),
        }
        assert_eq!(keeps_after(&[one.clone(), deep.clone()], &take_of(&q)), std::slice::from_ref(&deep), "the yes to the first question waives only what it listed");
        // a quiet re-check: the yes takes what the question showed, not what the re-check found
        // (here less: another window took the entry on P\two off the list meanwhile)
        let two = PathBuf::from(r"C:\t\P\two");
        let shown = Surprises { kept: vec![one.clone(), two.clone()], kept_count: 2, keeps: vec![one.clone(), two.clone()], kept_all: vec![one.clone(), two.clone()], ..q.clone() };
        match after_check(Ok(q.clone()), Some(shown)) {
            AfterCheck::Go(t) => assert_eq!((t.waived, t.kept), (vec![one.clone(), two.clone()], vec![one.clone(), two])),
            _ => panic!("nothing more: the yes stands"),
        }
        // six more than the question can name could be read now: the rest stay, said so
        let dark: Vec<PathBuf> = (0..RELEASES_SHOWN + 6).map(|i| PathBuf::from(format!(r"C:\t\d{i}"))).collect();
        let asked = Surprises { all_new: Some(vec![]), unseen: dark.clone(), ..Default::default() };
        let again = match after_check(Ok(Surprises { all_new: Some(vec![]), readable: dark.clone(), ..Default::default() }), Some(asked.clone())) {
            AfterCheck::Ask(a) => a,
            _ => panic!("readable now: asked again"),
        };
        assert_eq!(again.readable_now, dark[..RELEASES_SHOWN]);
        assert_eq!((again.readable_more, again.unseen.clone()), (6, dark[RELEASES_SHOWN..].to_vec()), "the rest stay promised");
        let w = surprise_warning(&again);
        assert!(dark[..RELEASES_SHOWN].iter().all(|d| w.contains(&format!("{}\n", d.display()))) && w.contains("6 items more that couldn't be read before"), "every one released is named: {w}");
        let t = take_of(&again);
        assert!(dark[RELEASES_SHOWN..].iter().all(|d| keeps_after(&[], &t).contains(d)) && !t.unseen.contains(&dark[0]), "a yes releases the named ones only");
        // P kept since: the re-check never reached P\private, so it isn't readable, and stays
        let private = PathBuf::from(r"C:\t\P\private");
        let asked = Surprises { all_new: Some(vec![]), unseen: vec![private.clone()], ..Default::default() };
        let p = PathBuf::from(r"C:\t\P");
        let kept_since = Surprises { all_new: Some(vec![]), kept: vec![p.clone()], kept_count: 1, keeps: vec![p.clone()], kept_all: vec![p], ..Default::default() };
        match after_check(Ok(kept_since), Some(asked.clone())) {
            AfterCheck::Ask(a) => {
                assert!(a.readable_now.is_empty() && a.unseen.contains(&private), "still promised: {a:?}");
                assert!(!surprise_warning(&a).contains("can read"), "not named as readable");
            }
            _ => panic!("a new Keep entry: asked again"),
        }
        // not reached, nothing else changed: the yes stands and still leaves it
        match after_check(Ok(Surprises { all_new: Some(vec![]), ..Default::default() }), Some(asked)) {
            AfterCheck::Go(t) => assert!(t.unseen.contains(&private)),
            _ => panic!("nothing seen, nothing released: the yes stands"),
        }
    }

    /// Astra on PR 27, round 11 #6: the last folded comparisons are exact. A changed `a` after
    /// the question named `A` asks again; and the item the question said replaced `A` is taken
    /// at `A` only, never at `a` (a hard link there to the same file has its id and volume).
    #[test]
    fn a_question_about_a_is_not_about_lower_a() {
        use sprawl_advisor::clean::{Replaced, Surprises};
        let (upper, lower) = (PathBuf::from(r"C:\t\A"), PathBuf::from(r"C:\t\a"));
        let asked = Surprises { all_new: Some(vec![upper.clone()]), new_count: 1, new: vec![upper.clone()], ..Default::default() };
        let now = Surprises { all_new: Some(vec![lower.clone()]), new_count: 1, new: vec![lower.clone()], ..Default::default() };
        assert!(found_more(&asked, &now), "another spelling is something the question didn't say");
        assert!(matches!(after_check(Ok(now), Some(asked)), AfterCheck::Ask(_)));
        let take = Take { replaced: vec![Replaced { path: upper.clone(), id: 7, volume: Some(1) }], ..Default::default() };
        assert_eq!(replaced_root(&take, &upper), Some((7, Some(1))));
        assert_eq!(replaced_root(&take, &lower), None, "not the path the question named");
    }

    /// Astra on PR 27, round 11 #3: a new question keeps every earlier promise, by exact path,
    /// until a yes to a question that names it. 21 Keep entries (the 21st not gone past), the
    /// 21st taken off the list in another window, and an unrelated change asks again: what it
    /// kept still stays. And `A`, promised, through three questions where `a` turns up.
    #[test]
    fn a_new_question_keeps_every_earlier_promise() {
        use sprawl_advisor::clean::{Surprises, KEEPS_SHOWN};
        let kept: Vec<PathBuf> = (0..=KEEPS_SHOWN).map(|i| PathBuf::from(format!(r"C:\t\k{i:02}"))).collect();
        let first = Surprises { all_new: Some(vec![]), kept_count: kept.len() as u64, kept_all: kept.clone(), keeps: kept[..KEEPS_SHOWN].to_vec(), keeps_more: 1, keeps_unshown: kept[KEEPS_SHOWN..].to_vec(), ..Default::default() };
        // the re-check: the 21st entry is gone from the list, and something new turned up
        let last = &kept[KEEPS_SHOWN];
        let found = Surprises { all_new: Some(vec![PathBuf::from(r"C:\t\new")]), new_count: 1, kept_count: KEEPS_SHOWN as u64, kept_all: kept[..KEEPS_SHOWN].to_vec(), keeps: kept[..KEEPS_SHOWN].to_vec(), ..Default::default() };
        let again = match after_check(Ok(found), Some(first)) {
            AfterCheck::Ask(a) => a,
            _ => panic!("something new: asked again"),
        };
        let spare = sprawl_advisor::clean::Spare { keep: keeps_after(&kept[..KEEPS_SHOWN], &take_of(&again)), ..Default::default() };
        assert!(spare.keeps(&last.join("a.txt")), "still promised: {:?}", again.keeps_unshown);
        // `A` promised; a re-check finds `a` unseen instead (and something new); another reads `a`
        let (upper, lower) = (PathBuf::from(r"C:\t\A"), PathBuf::from(r"C:\t\a"));
        let q1 = Surprises { all_new: Some(vec![]), unseen: vec![upper.clone()], ..Default::default() };
        let q2 = match after_check(Ok(Surprises { all_new: Some(vec![PathBuf::from(r"C:\t\n1")]), unseen: vec![lower.clone()], ..Default::default() }), Some(q1)) {
            AfterCheck::Ask(a) => a,
            _ => panic!("asked again"),
        };
        assert!(q2.unseen.contains(&upper), "carried as itself: {:?}", q2.unseen);
        let q3 = match after_check(Ok(Surprises { all_new: Some(vec![PathBuf::from(r"C:\t\n1"), PathBuf::from(r"C:\t\n2")]), readable: vec![lower.clone()], ..Default::default() }), Some(q2)) {
            AfterCheck::Ask(a) => a,
            _ => panic!("asked again"),
        };
        assert!(q3.unseen.contains(&upper) && q3.readable_now.iter().all(|r| r != &upper), "still promised: {q3:?}");
        assert!(keeps_after(&[], &take_of(&q3)).contains(&upper));
    }

    /// Astra on PR 27, round 10 #6: what grants permission matches exactly as the question
    /// showed it. A Keep on `A` waived, a Keep on `a` (another item in a case-sensitive folder,
    /// or added since) holds; a watched `A` the re-check didn't open, while it opened `a`,
    /// stays promised. What protects stays folded: a Keep on `a` still keeps `A`.
    #[test]
    fn a_grant_matches_exactly_as_shown() {
        use sprawl_advisor::clean::Surprises;
        let (upper, lower) = (PathBuf::from(r"C:\t\A"), PathBuf::from(r"C:\t\a"));
        let take = Take { kept: vec![upper.clone()], waived: vec![upper.clone()], ..Default::default() };
        let keep = keeps_after(&[upper.clone(), lower.clone()], &take);
        assert_eq!(keep, std::slice::from_ref(&lower), "the waived entry goes; the other spelling holds");
        let spare = sprawl_advisor::clean::Spare { keep, ..Default::default() };
        assert!(spare.keeps(&lower) && spare.keeps(&upper), "and protects as the Keep list always did");
        // the question promised to leave `A`; the re-check opened `a`, not `A`
        let asked = Surprises { all_new: Some(vec![]), unseen: vec![upper.clone()], ..Default::default() };
        let found = Surprises { all_new: Some(vec![]), readable: vec![lower.clone()], ..Default::default() };
        match after_check(Ok(found), Some(asked)) {
            AfterCheck::Go(t) => assert!(t.unseen.contains(&upper) && keeps_after(&[], &t).contains(&upper), "still promised: {t:?}"),
            AfterCheck::Ask(a) => panic!("nothing released, nothing new: no question ({:?})", a.readable_now),
            AfterCheck::Refused(w) => panic!("{w}"),
        }
    }

    /// Astra and Fable on PR 27, round 9 (round 10 #4): Keep entries past the twenty the
    /// question lists aren't gone past. They are carried by path into the yes, so what they
    /// cover stays even if another window takes every entry off the list before the worker
    /// starts; and the question says only the kept items that go will be deleted.
    #[test]
    fn keep_entries_past_those_shown_keep_what_they_cover() {
        use sprawl_advisor::clean::{Surprises, KEEPS_SHOWN};
        let kept: Vec<PathBuf> = (0..KEEPS_SHOWN + 5).map(|i| PathBuf::from(format!(r"C:\t\k{i:02}"))).collect();
        let found = Surprises { all_new: Some(vec![]), kept: kept[..5].to_vec(), kept_count: kept.len() as u64, kept_all: kept.clone(), keeps: kept[..KEEPS_SHOWN].to_vec(), keeps_more: 5, keeps_unshown: kept[KEEPS_SHOWN..].to_vec(), ..Default::default() };
        let take = take_of(&found);
        // every entry taken off the list by another window before the worker starts
        let spare = sprawl_advisor::clean::Spare { keep: keeps_after(&[], &take), ..Default::default() };
        assert!(kept[KEEPS_SHOWN..].iter().all(|k| spare.keeps(&k.join("a.txt"))), "what the entries past those shown cover stays");
        assert!(kept[..KEEPS_SHOWN].iter().all(|k| !spare.keeps(k)), "those the question listed are gone past");
        let w = surprise_warning(&found);
        assert!(w.contains("20 items in here are on your Keep list, which Sprawl normally leaves alone. They'll be deleted too:"), "{w}");
        assert!(!w.contains("25 items") && w.contains("5 items on your Keep list in here stay, whole or in part"), "only what goes is said to go: {w}");
        // twenty or fewer entries: every kept item goes, as before
        let all = Surprises { keeps_more: 0, keeps_unshown: vec![], ..found };
        assert!(surprise_warning(&all).contains("25 items in here are on your Keep list"));
    }

    /// Astra on PR 27, round 6 #1: what the check couldn't see goes into the yes, which keeps
    /// it (and all in it) as the Keep list would; a re-check that can't see more asks again.
    #[test]
    fn what_the_check_could_not_see_is_kept() {
        use sprawl_advisor::clean::Surprises;
        let dark = PathBuf::from(r"C:\t\dark");
        let found = Surprises { all_new: Some(vec![]), unseen: vec![dark.clone()], ..Default::default() };
        let take = take_of(&found);
        assert_eq!(take.unseen, std::slice::from_ref(&dark));
        assert!(keeps_after(&[PathBuf::from(r"D:\k")], &take).contains(&dark));
        let before = Surprises { all_new: Some(vec![]), ..Default::default() };
        assert!(found_more(&before, &found), "more it couldn't see: asked again");
        assert!(!found_more(&found, &found.clone()));
        assert!(surprise_warning(&found).contains("couldn't be read"), "the question says so");
    }

    /// Astra on PR 27, round 5 #1: a check that couldn't look stops the Delete, the first one
    /// and the re-check after a long-open question alike; one that looked goes on as before.
    #[test]
    fn a_refused_check_stops_the_delete() {
        use sprawl_advisor::clean::Surprises;
        let listed = Surprises { all_new: Some(vec![PathBuf::from(r"C:	")]), new_count: 1, ..Default::default() };
        let refused = || Err::<Surprises, String>("Windows wouldn't show cloud files as they are on this thread (error -1)".into());
        assert!(matches!(after_check(refused(), None), AfterCheck::Refused(w) if w.contains("cloud files")));
        assert!(matches!(after_check(refused(), Some(listed.clone())), AfterCheck::Refused(_)), "the re-check too");
        assert!(matches!(after_check(Ok(listed.clone()), None), AfterCheck::Ask(_)));
        assert!(matches!(after_check(Ok(listed.clone()), Some(listed.clone())), AfterCheck::Go(t) if t.new && t.asked == listed.all_new));
        let more = Surprises { all_new: Some(vec![PathBuf::from(r"C:	")]), ..Default::default() };
        assert!(matches!(after_check(Ok(more), Some(listed)), AfterCheck::Ask(_)));
    }


    // ------------------------------------------------------------------ the shared worker

    /// A fresh folder for a test under the temp folder, by its long path (a scan says every
    /// folder the long way).
    fn temp(tag: &str) -> (PathBuf, crate::TestCleanup) {
        let mut base = std::env::temp_dir().join(format!("sprawl-md-{tag}-{}", std::process::id()));
        let cleanup = crate::TestCleanup::isolate(&mut base);
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        (sprawl_core::canonical_root(&base), cleanup)
    }

    /// The test's [`Effects`]: its own skipped folders, Keep list on disk, and Recycle Bin (a
    /// folder of the test's own, or none), so nothing reads the user's.
    #[derive(Default)]
    struct Fake {
        skipped: std::sync::Mutex<Vec<PathBuf>>,
        keeps: std::sync::Mutex<Vec<PathBuf>>,
        keeps_fail: bool,
        bin: Option<PathBuf>,
    }

    impl Effects for Fake {
        fn exclusions(&self) -> Vec<PathBuf> {
            self.skipped.lock().unwrap().clone()
        }
        fn refresh_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String> {
            if self.keeps_fail {
                return Err("the Keep list couldn't be read".into());
            }
            keep.extend(self.keeps.lock().unwrap().iter().cloned());
            Ok(())
        }
        fn bin_for(&self, _path: &Path) -> Result<sprawl_advisor::recycle::Bin, String> {
            match &self.bin {
                Some(dir) => sprawl_advisor::recycle::Bin::new(dir.clone(), "C:".into(), 1 << 30),
                None => Err("the test has no Recycle Bin".into()),
            }
        }
    }

    /// `base` with `names` (files of 10 bytes) scanned: the tree, and a basis that knows it (as
    /// a Delete of the scan's rows has: when it began, what it saw).
    fn scanned(base: &Path, names: &[&str]) -> (std::sync::Arc<Tree>, DeleteBasis) {
        for n in names {
            let p = base.join(n);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, [7u8; 10]).unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
        let since = std::time::SystemTime::now();
        let tree = std::sync::Arc::new(sprawl_core::scan(base, |_| {}).unwrap());
        let basis = DeleteBasis { since, seen: Some(sprawl_advisor::clean::seen_in(tree.clone())), total: 0, precheck: None, more: false, warned: None, take: Take::default() };
        (tree, basis)
    }

    fn go(paths: &[PathBuf], permanent: bool, basis: DeleteBasis, fx: &Fake, stop: bool) -> Finished {
        run(paths.to_vec(), permanent, basis, Vec::new(), Vec::new(), &AtomicBool::new(stop), fx, &mut |_| {})
    }

    /// A Delete for good takes what was picked, and only that, and reads it back as gone.
    #[test]
    fn the_worker_deletes_what_was_picked_and_reads_it_back() {
        let (base, _cleanup) = temp("plain");
        let (_t, basis) = scanned(&base, &["a\\one.bin", "b\\two.bin"]);
        let f = go(&[base.join("a")], true, basis, &Fake::default(), false);
        assert!(!base.join("a").exists() && base.join("b").join("two.bin").exists(), "{:?}", f.notes);
        assert!(f.notes.is_empty(), "{:?}", f.notes);
        assert!(matches!(f.results.as_slice(), [(p, None)] if p == &base.join("a")), "read back as gone");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Stop pressed: every item not yet started is left, and said so.
    #[test]
    fn a_stopped_delete_takes_nothing_more() {
        let (base, _cleanup) = temp("stop");
        let (_t, basis) = scanned(&base, &["a.bin", "b.bin"]);
        let f = go(&[base.join("a.bin"), base.join("b.bin")], true, basis, &Fake::default(), true);
        assert!(base.join("a.bin").exists() && base.join("b.bin").exists());
        assert_eq!(f.notes.iter().filter(|n| n.ends_with("not deleted, the Delete was stopped")).count(), 2, "{:?}", f.notes);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A folder skipped in Settings by the time an item's turn comes: left, whatever the yes said.
    #[test]
    fn a_folder_skipped_since_the_yes_is_left() {
        let (base, _cleanup) = temp("skip");
        let (_t, basis) = scanned(&base, &["a\\x.bin"]);
        let fx = Fake { skipped: std::sync::Mutex::new(vec![base.join("a")]), ..Default::default() };
        let f = go(&[base.join("a")], true, basis, &fx, false);
        assert!(base.join("a").join("x.bin").exists());
        assert!(f.notes[0].contains("now skipped in Settings > Scanning"), "{:?}", f.notes);
        // skipped when the user said yes, and no longer by the item's turn: still left
        let (_t, basis) = scanned(&base, &[]);
        let f = run(vec![base.join("a")], true, basis, Vec::new(), vec![base.join("a").join("x.bin")], &AtomicBool::new(false), &Fake::default(), &mut |_| {});
        assert!(base.join("a").join("x.bin").exists(), "{:?}", f.notes);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A Keep added after the yes (here or in another window) keeps; a Keep list that can't be
    /// read deletes nothing more (an empty list would mean "nothing kept").
    #[test]
    fn a_keep_after_the_yes_keeps_and_an_unreadable_list_stops() {
        let (base, _cleanup) = temp("keep");
        let (_t, basis) = scanned(&base, &["a\\kept.bin", "a\\other.bin"]);
        let fx = Fake { keeps: std::sync::Mutex::new(vec![base.join("a").join("kept.bin")]), ..Default::default() };
        let f = go(&[base.join("a")], true, basis, &fx, false);
        assert!(base.join("a").join("kept.bin").exists() && !base.join("a").join("other.bin").exists(), "{:?}", f.notes);
        let (_t, basis) = scanned(&base, &["b.bin"]);
        let f = go(&[base.join("b.bin")], true, basis, &Fake { keeps_fail: true, ..Default::default() }, false);
        assert!(base.join("b.bin").exists());
        assert!(f.notes[0].contains("not deleted, the Keep list couldn't be read"), "{:?}", f.notes);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// What the scan didn't see (a file made after it) stays, unless the question listed it and
    /// the user said yes to that question (`Take::new`).
    #[test]
    fn what_appeared_after_the_scan_stays_unless_the_yes_took_it() {
        let (base, _cleanup) = temp("new");
        let (_t, basis) = scanned(&base, &["a\\old.bin"]);
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(base.join("a").join("new.bin"), [1u8; 4]).unwrap();
        let f = go(&[base.join("a")], true, basis, &Fake::default(), false);
        assert!(base.join("a").join("new.bin").exists() && !base.join("a").join("old.bin").exists(), "{:?}", f.notes);
        assert!(f.notes.iter().any(|n| n.contains("created or changed after the scan")), "{:?}", f.notes);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The precheck run just before each item refuses it: left, with its words.
    #[test]
    fn the_precheck_refuses_an_item_just_before_it_goes() {
        let (base, _cleanup) = temp("pre");
        let (_t, mut basis) = scanned(&base, &["a.bin"]);
        basis.precheck = Some(std::sync::Arc::new(|_: &Path| Some("it changed".to_string())));
        let f = go(&[base.join("a.bin")], true, basis, &Fake::default(), false);
        assert!(base.join("a.bin").exists());
        assert!(f.notes[0].ends_with("not deleted, it changed"), "{:?}", f.notes);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// To the Recycle Bin: the item goes into the bin the effects give (here the test's own
    /// folder, never the user's), and with no bin it is left as it is, never deleted instead.
    #[test]
    fn to_the_recycle_bin_it_moves_and_with_no_bin_it_stays() {
        let (base, _cleanup) = temp("bin");
        let bin = base.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let (_t, basis) = scanned(&base, &["a\\x.bin"]);
        let f = go(&[base.join("a")], false, basis, &Fake { bin: Some(bin.clone()), ..Default::default() }, false);
        assert!(!base.join("a").exists(), "{:?}", f.notes);
        let names: Vec<String> = std::fs::read_dir(&bin).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(names.iter().any(|n| n.starts_with("$R")) && names.iter().any(|n| n.starts_with("$I")), "in the test's bin: {names:?}");
        let (_t, basis) = scanned(&base, &["c\\y.bin"]);
        let f = go(&[base.join("c")], false, basis, &Fake::default(), false);
        assert!(base.join("c").join("y.bin").exists(), "no bin: left as it is");
        assert!(f.notes.iter().any(|n| n.contains("the test has no Recycle Bin")), "{:?}", f.notes);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Search's rows from other places: their paths come back to see which are gone, never read
    /// into the scan on screen.
    #[test]
    fn rows_from_other_places_are_touched_not_read_back() {
        let (base, _cleanup) = temp("more");
        let (_t, mut basis) = scanned(&base, &["a.bin"]);
        basis.more = true;
        let f = go(&[base.join("a.bin")], true, basis, &Fake::default(), false);
        assert!(f.results.is_empty() && f.touched == [base.join("a.bin")]);
        let _ = std::fs::remove_dir_all(&base);
    }

    // ------------------------------------------------------------------ the policy

    /// 1.0.16's Tree View: several marked (or one, with the keyboard elsewhere) is several;
    /// else the keyboard's row, never the root.
    #[test]
    fn tree_view_picks_one_or_several_as_before() {
        use std::collections::BTreeSet;
        assert_eq!(tree_pick(&BTreeSet::from([3, 4]), Some(3)), TreePick::Many);
        assert_eq!(tree_pick(&BTreeSet::from([3]), Some(5)), TreePick::Many);
        assert_eq!(tree_pick(&BTreeSet::from([3]), Some(3)), TreePick::One(3));
        assert_eq!(tree_pick(&BTreeSet::new(), Some(5)), TreePick::One(5));
        assert_eq!(tree_pick(&BTreeSet::new(), Some(ROOT)), TreePick::Nothing);
        assert_eq!(tree_pick(&BTreeSet::new(), None), TreePick::Nothing);
    }

    /// Each refusal of a row of the scan: a CSV view, a folder while a filter is on, an item
    /// that changed kind or is gone, one of several scanned folders, a protected path.
    #[test]
    fn each_refusal_of_a_scan_row_holds() {
        let (base, _cleanup) = temp("refuse");
        let (t, _) = scanned(&base, &["d\\x.bin", "f.bin"]);
        let d = sprawl_advisor::find_path(&t, &base.join("d")).unwrap();
        let f = sprawl_advisor::find_path(&t, &base.join("f.bin")).unwrap();
        assert_eq!(node_refusal(&t, d, &base.join("d"), true, false), None);
        assert!(node_refusal(&t, d, &base.join("d"), true, true).unwrap().contains("A filter is on"));
        assert_eq!(node_refusal(&t, f, &base.join("f.bin"), true, true), None, "a file may go under a filter");
        let mut csv = (*t).clone();
        csv.method = sprawl_core::ScanMethod::Csv;
        assert!(node_refusal(&csv, f, &base.join("f.bin"), true, false).unwrap().contains("loaded from a CSV file"));
        let mut multi = (*t).clone();
        multi.nodes[ROOT].name = sprawl_core::MULTIPLE.into();
        assert!(node_refusal(&multi, d, &base.join("d"), true, false).unwrap().contains("one of the scanned folders"));
        // the file became a folder
        std::fs::remove_file(base.join("f.bin")).unwrap();
        std::fs::create_dir(base.join("f.bin")).unwrap();
        assert!(node_refusal(&t, f, &base.join("f.bin"), true, false).unwrap().contains("It changed since the scan"));
        std::fs::remove_dir(base.join("f.bin")).unwrap();
        assert!(node_refusal(&t, f, &base.join("f.bin"), true, false).unwrap().contains("no longer there"));
        assert!(node_refusal(&t, usize::MAX, &base.join("f.bin"), true, false).is_some());
        assert!(path_refusal_with(Path::new(r"C:\Windows\System32"), true).is_some());
        assert!(path_refusal_with(Path::new(r"relative\path"), true).unwrap().contains("won't delete a path written like this"));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The question's words, as 1.0.16 says them: one item and several, to the bin and for
    /// good, the left-alone line by who picked it, and the check's findings on top.
    #[test]
    fn the_questions_say_what_1_0_16_says() {
        let (base, _cleanup) = temp("words");
        let (t, _) = scanned(&base, &["d\\x.bin", "f.bin"]);
        let d = sprawl_advisor::find_path(&t, &base.join("d")).unwrap();
        let f = sprawl_advisor::find_path(&t, &base.join("f.bin")).unwrap();
        let size = |b: u64| format!("{b} B");
        let q = question_one(&t, d, false, Picked::ByHand, &size);
        assert_eq!((q.title, q.yes, q.danger), ("Move to the Recycle Bin?", "Move to the Recycle Bin", false));
        assert!(q.text.starts_with("Move this folder to the Recycle Bin?\n\n1 file in 0 folders, 10 B\n\n"), "{}", q.text);
        assert!(q.text.ends_with(left_alone(Picked::ByHand, false)));
        let q = question_one(&t, f, true, Picked::Strict, &size);
        assert_eq!((q.title, q.yes, q.danger), ("Delete permanently?", "Delete for good", true));
        assert!(q.text.starts_with("Delete this file permanently? It can't be brought back.\n\n10 B"));
        assert!(q.text.ends_with(left_alone(Picked::Strict, false)));
        let q = question_many(&t, &[d, f], false, Picked::ByHand, &size);
        assert!(q.text.starts_with("Move these 2 items to the Recycle Bin?\n\n20 B\n\n"), "{}", q.text);
        let q2 = question_many(&t, &[d, f], true, Picked::ByHand, &size);
        assert!(q2.text.starts_with("Delete these 2 items permanently? They can't be brought back.\n\n20 B\n\n"), "{}", q2.text);
        // one item that came through the list (a folder marked with what is in it) is one
        let one = question_many(&t, &[d], false, Picked::ByHand, &size);
        assert!(one.text.starts_with("Move this item to the Recycle Bin?\n\n10 B\n\n"), "{}", one.text);
        let one = question_many(&t, &[f], true, Picked::ByHand, &size);
        assert!(one.text.starts_with("Delete this item permanently? It can't be brought back.\n\n10 B\n\n"), "{}", one.text);
        assert_eq!((one.title, one.yes, one.danger), ("Delete permanently?", "Delete for good", true));
        assert_eq!(one.paths, [base.join("f.bin")]);
        // a long list's count has its thousands marked
        let many: Vec<usize> = std::iter::repeat_n(f, 1500).collect();
        assert!(question_many(&t, &many, true, Picked::Strict, &size).text.starts_with("Delete these 1,500 items permanently?"));
        assert_eq!(q.paths, [base.join("d"), base.join("f.bin")]);
        let found = sprawl_advisor::clean::Surprises { new: vec![base.join("d").join("n")], new_count: 1, ..Default::default() };
        let (text, danger) = q.shown(Some(&found));
        assert!(text.starts_with("1 item in here was created or changed after the scan") && danger, "{text}");
        assert_eq!(q.shown(None), (q.text.clone(), false));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The end of a Delete: what is said, in 1.0.16's order.
    #[test]
    fn the_end_says_what_was_left_and_what_appeared() {
        assert_eq!(end_message(vec![], vec![], ""), None);
        assert_eq!(end_message(vec![], vec!["a".into()], "").unwrap(), ("Some items were left alone", "a".to_string()));
        assert_eq!(end_message(vec![], vec!["a".into()], "late").unwrap().1, "a\n\nlate");
        assert_eq!(end_message(vec![], vec![], "late").unwrap().0, "Deleted, with items that appeared meanwhile");
        assert_eq!(end_message(vec!["d".into()], vec!["a".into()], "").unwrap(), ("Some files were damaged", "d\n\nLeft as they were:\na".to_string()));
        assert_eq!(foot_done(0), "");
        assert_eq!(foot_done(2), "Done. 2 items also went: created or changed after the scan.");
        let size = |b: u64| format!("{b} B");
        assert_eq!(card_sub(50, 200, &size), ("50 B of 200 B (25%)".to_string(), 0.25));
        assert_eq!(card_sub(5, 0, &size).0, "5 B so far");
        assert_eq!(card_title(DeleteVerb::Forever, 1), "Deleting 1 item...");
        assert!(close_question(DeleteVerb::Recycle).1.contains("What has already gone to the Recycle Bin stays there"));
    }
}
