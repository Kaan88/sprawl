//! The Advisor's state and rules that use no WinUI: which part is on show, how the list is
//! sorted and filtered, the map's risk codes, what counts toward the totals, wording and limits.
//! Moved from the WinUI crate's `advisor.rs`; the bodies are unchanged.

use std::path::PathBuf;

use sprawl_advisor::memory;
use sprawl_advisor::{Finding, Remedy, Risk};

/// The model run for the current report.
#[derive(Default)]
pub enum Ai {
    #[default]
    Idle,
    Running(String),
    Done {
        summary: String,
        model: String,
        found: usize,
        rejected: Vec<(Finding, String)>,
        with_tools: bool,
        turns: usize,
        /// "12.3k tokens, about $0.04"
        usage: String,
        stopped: bool,
        /// A result kept from an earlier scan, checked again against this one.
        from: Option<std::time::SystemTime>,
    },
    Failed(String),
}

/// The part of the Advisor tab on show.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Findings,
    Cleaners,
    Growth,
    Memory,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Sort {
    #[default]
    Recommended,
    Size,
    Risk,
    Owner,
}

/// Which findings the list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Only {
    #[default]
    All,
    /// With something to run (a delete or a command).
    Runnable,
    /// Orange: the user's own files.
    Decide,
    /// The folders Sprawl compressed (F1).
    Compressed,
}

/// The in-use check of an opened finding.
#[derive(Clone)]
pub enum InUse {
    Checking,
    /// `None`: Windows couldn't say.
    Done(Option<sprawl_advisor::inuse::Checked>),
}

fn risk_code(r: Risk) -> u8 {
    match r {
        Risk::Green => 1,
        Risk::Amber => 2,
        Risk::Orange => 3,
        Risk::Red => 4,
    }
}

/// A finding's colour code on the map: tips (compress, move) remove nothing, so they don't light up.
pub fn lens_code(f: &Finding) -> u8 {
    if matches!(f.remedy, Remedy::Info | Remedy::Move) {
        0
    } else {
        risk_code(f.risk)
    }
}

pub fn risk_hex(r: Risk) -> &'static str {
    match r {
        Risk::Green => "#FF4CC38A",
        Risk::Amber => "#FFF5B342",
        Risk::Orange => "#FFFF7A45",
        Risk::Red => "#FFE5484D",
    }
}

/// For each finding of `all`: it counts, not being below another that would remove it too
/// ([`inside_another`]). The one way a report's `counted` is made, whenever its findings change.
pub fn counted_of(all: &[Finding]) -> Vec<bool> {
    all.iter().map(|f| !inside_another(all, f)).collect()
}

/// Every path `f`'s action needs: its own; for a link run, the kept copy and every copy; for a
/// privacy set, every file; for an edit, the database.
pub fn paths_of(f: &Finding) -> Vec<std::path::PathBuf> {
    let mut out = vec![f.path.clone()];
    match &f.action {
        Some(sprawl_advisor::clean::Action::Link { keep, copies }) => out.extend(std::iter::once(keep.clone()).chain(copies.iter().cloned())),
        Some(sprawl_advisor::clean::Action::Set { files, .. }) => out.extend(files.iter().cloned()),
        Some(sprawl_advisor::clean::Action::Edit { file, .. }) => out.push(file.clone()),
        _ => {}
    }
    out
}

/// `f` is covered by a ticked item: another finding of `all` whose path `ticked` holds, with
/// something to run, holds a path `f`'s action needs ([`paths_of`]; a link run's kept copy
/// too). Running both would take the same files twice, or take what `f` needs from under it:
/// `f` doesn't run. An item nobody ticked covers nothing.
pub fn covered_by_ticked(all: &[Finding], f: &Finding, ticked: &std::collections::HashSet<String>) -> bool {
    let own = f.path.to_string_lossy().to_lowercase();
    let paths = paths_of(f);
    all.iter()
        .filter(|g| matches!(g.remedy, Remedy::Delete | Remedy::Command) && g.command.is_some())
        .filter(|g| {
            let k = g.path.to_string_lossy().to_lowercase();
            k != own && ticked.contains(&k)
        })
        .any(|g| paths.iter().any(|p| sprawl_advisor::finding::within(p, &g.path)))
}

/// `f` is below another finding in `all` that would remove it too (one with something to run;
/// an information finding above it doesn't count).
pub fn inside_another(all: &[Finding], f: &Finding) -> bool {
    let p = f.path.to_string_lossy().to_lowercase();
    let segs: Vec<&str> = p.split('\\').filter(|s| !s.is_empty()).collect();
    all.iter().filter(|o| matches!(o.remedy, Remedy::Delete | Remedy::Command) && o.command.is_some()).any(|o| {
        let q = o.path.to_string_lossy().to_lowercase();
        let k: Vec<&str> = q.split('\\').filter(|s| !s.is_empty()).collect();
        k.len() < segs.len() && segs[..k.len()] == k[..]
    })
}

/// "2 hours ago"
pub fn ago(t: std::time::SystemTime) -> String {
    let s = t.elapsed().map(|d| d.as_secs()).unwrap_or(0);
    match s {
        0..=89 => "just now".into(),
        90..=5399 => format!("{} minutes ago", (s + 30) / 60),
        5400..=129_599 => format!("{} hours ago", (s + 1800) / 3600),
        _ => format!("{} days ago", (s + 43_200) / 86_400),
    }
}

/// Where the last AI result for a scanned folder is kept.
pub fn run_file(root: &std::path::Path) -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("Sprawl").join("advisor").join("runs").join(format!("{}.json", sprawl_advisor::history::key(root))))
}

/// What the goal box shows when empty, and what an empty box means.
pub const GOAL_EXAMPLE: &str = "20";

/// Questions offered before the first one.
pub const EXAMPLES: [&str; 4] = ["What is the biggest thing here?", "Show me videos over 1 GB", "What did I download and forget?", "What can I safely clean up?"];

/// How many ready questions the AI box shows at most (AdvEx0.., AdvClAi0..).
pub const CHIPS: usize = 6;

pub const CL_EXAMPLES: [&str; 3] = ["Suggest what to clean", "Which of these come back by themselves?", "Is anything here risky to clean?"];

/// Take `path` off the unexplained list in place: its row goes without the whole report being
/// worked out again (its label keeps it off the next one too).
pub fn drop_unexplained(list: &mut Vec<(PathBuf, u64)>, path: &std::path::Path) {
    list.retain(|(p, _)| p != path);
}

/// Take the folders a label now names off the unexplained list in place (the AI's labels, added
/// while the list is on show).
pub fn drop_named(list: &mut Vec<(PathBuf, u64)>, named: &memory::Named) {
    list.retain(|(p, _)| !named.names(p));
}

#[cfg(test)]
mod unex_tests {
    use super::*;

    #[test]
    fn hiding_a_row_takes_only_that_folder_off_the_list() {
        let mut list: Vec<(PathBuf, u64)> = vec![(PathBuf::from(r"C:\A\cache"), 10), (PathBuf::from(r"C:\B\cache"), 20)];
        drop_unexplained(&mut list, std::path::Path::new(r"C:\A\cache"));
        assert_eq!(list, vec![(PathBuf::from(r"C:\B\cache"), 20)]);
        drop_unexplained(&mut list, std::path::Path::new(r"C:\C\none"));
        assert_eq!(list.len(), 1, "a path that isn't listed changes nothing");
    }

    #[test]
    fn a_label_takes_its_folder_off_the_list_on_show() {
        let mut list: Vec<(PathBuf, u64)> = vec![(PathBuf::from(r"C:\A\cache"), 10), (PathBuf::from(r"C:\B\X\cache"), 20)];
        let mut m = memory::Memory::default();
        m.add_label(r"C:\A\cache", "Checked by the AI: not identified", memory::From::Model).unwrap();
        m.add_label(r"C:\B\X\**", "wildcard", memory::From::Model).unwrap();
        drop_named(&mut list, &memory::Named::new(&m.labels));
        assert_eq!(list, vec![(PathBuf::from(r"C:\B\X\cache"), 20)], "a wildcard label names no folder");
    }
}

/// `f`'s answer, or None when it panicked (the panic hook has already noted it).
pub fn caught<T>(f: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok()
}

#[cfg(test)]
mod caught_tests {
    #[test]
    fn a_panic_in_the_analysis_is_an_answer() {
        assert_eq!(super::caught(|| 7), Some(7));
        let r: Option<u8> = super::caught(|| panic!("a rule went wrong"));
        assert_eq!(r, None);
    }
}

/// What the Advisor says when its memory couldn't be read.
pub fn memory_unreadable(e: &str) -> String {
    format!("What the Advisor remembers (your Keep list, preferences and labels) couldn't be read: {e}. Sprawl won't write over it, and clean-ups wait until it reads. Fix or rename %APPDATA%\\Sprawl\\advisor\\memory.toml, then restart Sprawl.")
}
