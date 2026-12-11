//! The Cleaners tab's logic that needs no window: wording, limits, the window-width rule for
//! its columns, the status line, the day choices and the presences of the cleaners. Moved from
//! `crates/sprawl/src/cleaners.rs` unchanged; nothing here ticks or deletes.

use std::collections::HashSet;

use sprawl_advisor::cleaners::{CleanerDef, Presence, GROUPS};
use sprawl_advisor::{Finding, Source};

/// How many applications the Advisor's Cleaners group lists.
pub const GROUP_APPS: usize = 5;

/// One ticked item, previewed.
pub struct PrevItem {
    pub title: String,
    pub key: String,
    /// None: a program's own command decides what goes.
    pub got: Option<sprawl_advisor::clean::Preview>,
    /// The count kept for the review's figures, with what it was counted in
    /// ([`crate::cleanup_logic::CountJob`]).
    pub counted: Option<crate::cleanup_logic::Counted>,
}

pub enum PreviewRun {
    Counting(std::sync::mpsc::Receiver<Vec<PrevItem>>),
    /// The items, and the ticks they were counted for.
    Done(Vec<PrevItem>, Vec<String>),
}

/// How many of the biggest files a preview lists.
pub const PREVIEW_FILES: usize = 25;

/// Why the Cleaners tab's own read gave nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OwnFailed {
    /// None of the cleaners' folders is here (or all are excluded): nothing to read, not a failure.
    NoFolders,
    /// The read failed or was stopped.
    Unreadable,
}

/// The folders left out of an own read, each with why Windows wouldn't open it: no guess that
/// administrator rights would help.
/// Below this window width the Cleaners tab folds the AI's column (the list, the details and
/// the AI need about 1,150 view pixels side by side).
const CL_AI_ROOM: f64 = 1180.0;

pub fn cl_narrow(win_w: f64) -> bool {
    win_w > 0.0 && win_w < CL_AI_ROOM
}

/// The Cleaners tab's right-hand columns: (the details, the AI). Wide: both, the AI as the
/// user keeps it. Narrow: one of them, the AI only while opened there (`ai_narrow`).
pub fn cl_columns(narrow: bool, kept_open: bool, ai_narrow: bool) -> (bool, bool) {
    if narrow { (!ai_narrow, ai_narrow) } else { (true, kept_open) }
}

/// The Cleaners tab's status: one line of counts, and the Details sheet's rows with the
/// folders and reasons in full (proposal 4).
pub fn status_parts(when: &str, roots: usize, scanning: bool, unread: &[(std::path::PathBuf, String)], out: &[std::path::PathBuf], drive: &str) -> (String, Vec<(&'static str, String)>) {
    let mut line = vec![format!("Checked {when}"), format!("{} read", crate::format::plural(roots as u64, "folder"))];
    // the cleaners look at this account's and Windows' folders, wherever the scan is
    let mut rows = vec![("Read", format!("The {} the cleaners look at (this account's and Windows' own, whatever drive is scanned), read for this tab {when}.", crate::format::plural(roots as u64, "folder")))];
    if scanning {
        line.push("a scan is running: this list stays until it ends".into());
    }
    if !unread.is_empty() {
        line.push(format!("{} couldn't be opened", unread.len()));
        rows.push(("Not opened", unread.iter().map(|(p, why)| format!("{} ({why})", p.display())).collect::<Vec<_>>().join("\n")));
    }
    if !out.is_empty() {
        line.push(format!("{} large {} left out (scan {drive} for them)", out.len(), if out.len() == 1 { "one" } else { "ones" }));
        let names: Vec<String> = out.iter().map(|p| p.display().to_string()).collect();
        rows.push(("Left out", format!("Large, so this quick read leaves them out: {}. Scan {drive} to see what they hold.", names.join(" and "))));
    }
    (line.join(" \u{00B7} "), rows)
}

/// Folders no cleaner knows are listed from this size.
pub const UNCLAIMED_MIN: u64 = 100 << 20;
/// At most this many of them.
pub const UNCLAIMED_MAX: usize = 6;

/// The "keep the last N days" choices offered for a part whose definition keeps `def`.
pub fn day_choices(def: u32) -> Vec<u32> {
    let mut v: Vec<u32> = [def, 1, 3, 7, 30, 90].into_iter().filter(|&d| d >= def).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Where in the group order a group goes.
pub fn group_of(g: &str) -> &'static str {
    GROUPS.iter().copied().find(|x| *x == g).unwrap_or("Other")
}

/// The Privacy group's wording, held to `privacy::PROMISE_WORDS` by a test.
pub const PV_HEAD: &str = "Privacy";
pub const PV_SUB: &str = "Cookies, history and what forms remember in this account's browsers, by profile, and the short lists Explorer keeps in this account's own registry. They free almost no space: each is ticked on its own, and nothing here is ticked for you.";
pub const PV_NONE: &str = "Nothing in this account's browsers or Explorer registry lists was found in what was read.";
pub const PV_HELD: &str = "held back by Sprawl's checks";

/// The system drive, "C:".
pub fn sys_drive() -> String {
    std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into())
}

/// The cleaners and where each one's application is, for a report (off the UI thread).
pub fn presences(tree: &sprawl_core::Tree, catalogue: &[CleanerDef], findings: &[Finding]) -> Vec<Presence> {
    presences_in(tree, catalogue, findings, sprawl_advisor::cleaners::presence)
}

pub(crate) fn presences_in(tree: &sprawl_core::Tree, catalogue: &[CleanerDef], findings: &[Finding], presence: impl Fn(&sprawl_core::Tree, &CleanerDef, bool) -> Presence) -> Vec<Presence> {
    let found: HashSet<&str> = findings.iter().filter_map(|f| if let Source::Rule(id) = &f.source { Some(id.as_str()) } else { None }).collect();
    catalogue.iter().map(|d| presence(tree, d, d.parts.iter().any(|p| found.contains(p.rule.as_str())))).collect()
}

/// The question the Unknown applications card's button asks: every folder in one go.
pub fn unclaimed_question(list: &[(std::path::PathBuf, u64)]) -> String {
    let folders: Vec<String> = list.iter().map(|(p, b)| format!("- {} ({})", p.display(), crate::format::size(*b))).collect();
    let one = list.len() == 1;
    format!(
        "Look inside {}:\n{}\nFor each: which program is it, and which of its folders come back by themselves (caches, logs, crash dumps)? Where some do, propose a cleaner for them with propose_cleaner, one per program; leave out anything that is the user's own data, settings or sign-ins. Then sum up in a line per folder what you found and what you proposed.",
        if one { "this folder" } else { "these folders" },
        folders.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_apps_are_asked_about_in_one_go() {
        let list = vec![(std::path::PathBuf::from(r"C:\Users\x\AppData\Local\Android"), 16u64 << 30), (std::path::PathBuf::from(r"C:\Users\x\AppData\Local\RHI"), 2u64 << 30)];
        let q = super::unclaimed_question(&list);
        assert!(q.starts_with("Look inside these folders:"), "{q}");
        assert!(q.contains(r"\Local\Android (") && q.contains(r"\Local\RHI ("), "{q}");
        assert!(q.contains("one per program"));
        assert!(super::unclaimed_question(&list[..1]).starts_with("Look inside this folder:"));
    }
    #[test]
    fn an_unopened_folder_says_why_without_guessing() {
        let unread = [(std::path::PathBuf::from(r"C:\Windows\Temp"), "Access is denied. (os error 5)".to_string()), (std::path::PathBuf::from(r"C:\Windows\LiveKernelReports"), "Access is denied. (os error 5)".to_string())];
        let out = [std::path::PathBuf::from(r"C:\Windows.old"), std::path::PathBuf::from(r"C:\Windows\WinSxS")];
        let (line, rows) = status_parts("just now", 9, false, &unread, &out, "C:");
        // one line of counts (proposal 4): no paths, no OS error text
        assert_eq!(line, "Checked just now \u{00B7} 9 folders read \u{00B7} 2 couldn't be opened \u{00B7} 2 large ones left out (scan C: for them)");
        // the paths and reasons in full, in Details
        let not_opened = &rows.iter().find(|r| r.0 == "Not opened").unwrap().1;
        assert_eq!(not_opened, "C:\\Windows\\Temp (Access is denied. (os error 5))\nC:\\Windows\\LiveKernelReports (Access is denied. (os error 5))");
        assert!(rows.iter().any(|r| r.0 == "Left out" && r.1.contains(r"C:\Windows.old and C:\Windows\WinSxS")));
        assert!(!line.contains("administrator") && rows.iter().all(|r| !r.1.contains("administrator")));
        // nothing left out: just the count
        let (line, rows) = status_parts("2 minutes ago", 5, true, &[], &[], "C:");
        assert_eq!(line, "Checked 2 minutes ago \u{00B7} 5 folders read \u{00B7} a scan is running: this list stays until it ends");
        assert_eq!(rows.len(), 1);
    }

    /// Astra R09: below the room for three columns the AI's column is folded.
    #[test]
    fn the_ai_column_folds_in_a_narrow_window() {
        assert!(cl_narrow(1000.0) && cl_narrow(1150.0));
        assert!(!cl_narrow(1280.0) && !cl_narrow(0.0), "0: not measured yet");
        assert_eq!(cl_columns(false, true, false), (true, true));
        assert_eq!(cl_columns(true, true, false), (true, false), "narrow: folded, whatever is kept");
    }

}
