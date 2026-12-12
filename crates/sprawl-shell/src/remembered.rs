//! What the Advisor remembers, as both front ends change it: Keep it, Not now and I still use
//! this on a finding (1.0.16's `advisor_decide`), Undo of such a decision, Forget learning, the
//! game-library preference, preferences and folder labels (`advisor_indexed`, `memory_cards`),
//! and Settings' Keep list, whose Add and Remove act at once (`prefs_button`'s `PfB_keepAdd` and
//! `PfB_unkeep`). The words are 1.0.16's.
//!
//! Only the memory and the report on show are changed here. Saving is the caller's: a Keep is
//! saved at once ([`sprawl_advisor::memory::Memory::save_merged`]) before anything else may act
//! on it, so a clean-up or a Delete that reads the Keep list from disk before its next item
//! already finds it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sprawl_advisor::memory::{self, Memory, Verdict};
use sprawl_advisor::{Finding, Remedy};
use sprawl_core::Tree;

use crate::advisor_report::Report;
use crate::cleanup_logic::Cleanup;

/// What "Keep it" says when it is pointed at (1.0.16's tool tips): a tip only hides that
/// suggestion; anything else is never suggested or cleaned again, nor anything inside it.
pub fn keep_tip(f: &Finding) -> &'static str {
    if matches!(f.remedy, Remedy::Info | Remedy::Move) {
        "Never show this suggestion again, and never clean it (what is inside may still be suggested)"
    } else {
        "Never suggest or clean this, or anything inside it"
    }
}
pub const LATER_TIP: &str = "Hide it for 30 days";
pub const STILL_USE_TIP: &str = "Keep this path and learn to rank this kind later; changes no safety rule";
pub const LIBRARY_TIP: &str = "Stop recommending items under this library's common folder. They remain available under Not recommended again. Forget learning restores recommendations.";

/// "Keep it", "Not now" (and "I still use this", which is a Keep) on finding `f`: remembered in
/// `memory`, its kind skipped once more in what Sprawl learns. A Keep is of the checked long
/// name of the item (it must exist and be local); a Keep of a tip (Info, Move) hides only that
/// suggestion, the path itself still protected. Err: what to say, nothing changed.
pub fn decide(memory: &mut Memory, f: &Finding, verdict: Verdict) -> Result<(), String> {
    let path = if verdict == Verdict::Keep {
        memory::keep_path(&f.path).map_err(|e| format!("Couldn't add this to the Keep list: {e}"))?
    } else {
        f.path.clone()
    };
    memory.learning.skip(f);
    if verdict == Verdict::Keep && matches!(f.remedy, Remedy::Info | Remedy::Move) {
        memory.keep_exact(&path, &f.title);
    } else {
        memory.decide(&path, &f.title, verdict);
    }
    Ok(())
}

/// The map's risk code of every node of `tree` inside a finding (the report's `lens`).
pub fn lens_of(tree: &Tree, findings: &[Finding], nodes: &[Option<usize>]) -> Vec<u8> {
    let mut lens = vec![0u8; tree.nodes.len()];
    for (f, n) in findings.iter().zip(nodes) {
        let Some(n) = *n else { continue };
        let code = crate::advisor_logic::lens_code(f);
        let mut stack = vec![n];
        while let Some(k) = stack.pop() {
            if k >= lens.len() {
                continue;
            }
            lens[k] = lens[k].max(code);
            stack.extend_from_slice(&tree.nodes[k].children);
        }
    }
    lens
}

/// Finding `i` decided on: taken out of report `r` (made from `tree`) and listed among those
/// hidden by the user's choices; the map's lens is made without it. Its tick goes, and so does
/// every tick on what the decision hides (inside a Keep of a whole folder): 1.0.16 left them in
/// the ticks, where a later report that listed the same path again (after an Undo) would find
/// it ticked without the user having ticked it again. Who chose the ticks left is as it was (a
/// Keep on one of Sprawl's safe ticks leaves the rest Sprawl's, which a new report doesn't carry
/// over). The finding's index and everything after it move: a caller's open finding goes.
pub fn drop_decided(r: &mut Report, i: usize, tree: &Tree, cleanup: &mut Cleanup, verdict: Verdict) -> Option<Finding> {
    if i >= r.findings.len() {
        return None;
    }
    let f = r.findings.remove(i);
    r.nodes.remove(i);
    r.counted.remove(i);
    let k = crate::cleanup_logic::key(&f.path);
    let whole = verdict == Verdict::Keep && !matches!(f.remedy, Remedy::Info | Remedy::Move);
    let gone: Vec<String> = cleanup.ticked().iter().filter(|t| **t == k || whole && t.strip_prefix(k.as_str()).is_some_and(|rest| rest.starts_with('\\'))).cloned().collect();
    if !gone.is_empty() {
        cleanup.drop_ticks(gone);
    }
    cleanup.findings_changed(&r.findings, &mut r.counted);
    r.kept.push((f.clone(), verdict));
    r.lens = Arc::new(lens_of(tree, &r.findings, &r.nodes));
    Some(f)
}

/// Undo of a decision on `path` (a Keep or a Not now): the hiding decision goes, and the rules
/// count as changed, so the finding is found again from scratch by the next check (on leaving
/// Remembered) and comes back where it belongs. Nothing is ticked by it.
pub fn undo(memory: &mut Memory, path: &Path) {
    memory.undo_hiding(path);
    memory.rules_changed();
}
pub const UNDONE: &str = "It comes back in Findings when you leave Remembered.";
/// Undo on one row of the hidden findings (the port's Remembered), which acts once: the
/// decision made on the row's own path goes (its Keep, by the checked long name, or its Not
/// now), and only when it has none, the Keep on a folder above it that hid it (the row's reason,
/// as 1.0.16's Undo takes it). So a Keep made since on a folder above a row that has its own
/// decision is never what its Undo takes. The rules count as changed, as [`undo`]. False:
/// nothing hides it now, and nothing changed. The caller drops the row.
pub fn undo_row(memory: &mut Memory, path: &Path) -> bool {
    let same = |a: &Path, b: &Path| a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase();
    let own: Vec<PathBuf> = [Some(path.to_path_buf()), memory::keep_path(path).ok()]
        .into_iter()
        .flatten()
        .filter(|p| memory.decisions.iter().any(|d| same(&d.path, p)))
        .collect();
    if !own.is_empty() {
        for p in &own {
            memory.undo(p);
        }
    } else if memory.hides(path).is_some() {
        memory.undo_hiding(path);
    } else {
        return false;
    }
    memory.rules_changed();
    true
}


/// Forget learning (asked first, 1.0.16's words): cleanup and skip counts, fast-refill notes and
/// game-library preferences go; decisions, labels and approved rules stay.
pub const FORGET_LEARNING: (&str, &str, &str) = (
    "Forget learned preferences?",
    "This resets cleanup/skip statistics, fast-refill notes and game-library preferences. Keep and Not now decisions, folder labels and approved rules stay.",
    "Forget learning",
);
pub fn forget_learning(memory: &mut Memory) {
    memory.learning = Default::default();
}

/// Remembered's "Learned on this PC" card, when anything was learned.
pub fn learned(memory: &Memory) -> Option<String> {
    let l = &memory.learning;
    if l.rules.is_empty() && l.cleaned.is_empty() && l.managed_libraries.is_empty() {
        return None;
    }
    Some(format!(
        "{}, {}, {}. This changes recommendations, never safety grades or permissions. Keep and Not now decisions are separate.",
        counted(l.rules.len(), "rule history", "rule histories"),
        counted(l.cleaned.len(), "cleanup measurement", "cleanup measurements"),
        counted(l.managed_libraries.len(), "game-library preference", "game-library preferences")
    ))
}

/// `n` things, in the singular at 1 ("1 folder label", "2 folder labels").
pub fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}
pub const LEARNED_TITLE: &str = "Learned on this PC";

/// The fold over the findings hidden by the user's choices.
pub fn hidden_line(n: usize, shown: bool) -> String {
    format!("{n} hidden by your choices ({})", if shown { "hide" } else { "show" })
}

/// What a hidden finding's row says of why.
pub fn verdict_word(v: Verdict) -> &'static str {
    match v {
        Verdict::Keep => "kept",
        Verdict::Later => "not now",
        Verdict::Done => "done",
    }
}

/// What the AI proposed (rules and cleaners to approve), which waits for the AI's return.
pub fn proposals_line(n: usize) -> String {
    let (what, wait) = if n == 1 { ("proposal", "waits") } else { ("proposals", "wait") };
    format!("{n} {what} from the AI {wait} here. {}", crate::later::AI)
}

/// The fold over the preferences and folder labels.
pub fn remembers_line(memory: &Memory, shown: bool) -> String {
    format!(
        "What the advisor remembers: {}, {} ({})",
        counted(memory.prefs.len(), "preference", "preferences"),
        counted(memory.labels.len(), "folder label", "folder labels"),
        if shown { "hide" } else { "show" }
    )
}
pub const PREF_PLACEHOLDER: &str = "A preference, like: I still play my Steam games";
/// A preference's or label's row: its words, and who gave it.
pub fn pref_row(p: &memory::Pref) -> String {
    format!("{}{}", p.text, if p.from == memory::From::Model { " (from the AI)" } else { "" })
}
pub fn label_row(l: &memory::Label) -> String {
    format!("{}: {}{}", l.pattern, l.label, if l.from == memory::From::Model { " (from the AI)" } else { "" })
}

/// Remember (a preference typed by the user). Err: what to say.
pub fn add_pref(memory: &mut Memory, text: &str) -> Result<(), String> {
    memory.add_pref(text, memory::From::You).map_err(|e| format!("Not added: {e}."))
}

/// Forget preference `i`. True when there was one.
pub fn forget_pref(memory: &mut Memory, i: usize) -> bool {
    if i >= memory.prefs.len() {
        return false;
    }
    memory.prefs.remove(i);
    true
}

/// Forget label `i`: a label on one folder kept it off the unexplained list, so it is looked for
/// again (the rules count as changed, as after an Undo). True when there was one.
pub fn forget_label(memory: &mut Memory, i: usize) -> bool {
    if i >= memory.labels.len() {
        return false;
    }
    let gone = memory.labels.remove(i);
    if !gone.pattern.contains(['*', '?']) {
        memory.rules_changed();
    }
    true
}

/// The fold over what learning keeps out of automatic choices, under the findings.
pub fn quiet_line(n: usize, shown: bool) -> String {
    format!("Not recommended again: {n} ({})", if shown { "hide" } else { "show" })
}
pub const QUIET_NOTE: &str = "Refilled quickly or covered by a game-library preference. Automatic choices leave these out; Cleaners still works directly. Forget learning in Remembered restores recommendations.";
/// The most rows that fold shows.
pub const QUIET_SHOWN: usize = 100;

/// Settings' Keep list, "Add": the typed path (quotes and spaces around it dropped) kept, by its
/// checked long name, titled by its name. Ok: the path kept; Err: what to say, nothing changed.
pub fn keep_typed(memory: &mut Memory, typed: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(typed.trim().trim_matches('"'));
    match memory::keep_path(&path) {
        Ok(path) => {
            let title = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
            memory.decide(&path, &title, Verdict::Keep);
            Ok(path)
        }
        Err(e) => Err(format!("Use the full path of an existing local file or folder. Sprawl couldn't check it ({e}).")),
    }
}
pub fn keep_added(path: &Path) -> String {
    format!("Added {} to the Keep list.", path.display())
}
pub const KEEP_ADD_UNSAVED: &str = "Couldn't save the Keep list. Nothing was added.";
pub const KEEP_REMOVE_UNSAVED: &str = "Couldn't save the Keep list. Nothing was removed.";
pub const KEEP_EMPTY: &str = "Nothing yet. Keep on a finding adds it here.";
/// (1.0.16 says "A folder or file to keep, like D:\\Photos"; the port's row has less room.)
pub const KEEP_PLACEHOLDER: &str = "A folder or file, like D:\\Photos";
pub const KEEP_AT_ONCE: &str = "Add and Remove take effect at once, without Save.";

/// Settings' Keep list, "Remove" of `path` (as the row showed it): its Keep goes.
pub fn unkeep(memory: &mut Memory, path: &Path) {
    memory.undo(path);
}

/// What Remove says once the list is saved: removed, or, when the saved list (merged with
/// another window's) still keeps it, that another window changed it.
pub fn unkept(saved: &Memory, path: &Path) -> String {
    let k = crate::cleanup_logic::key(path);
    if saved.kept_paths().iter().any(|p| crate::cleanup_logic::key(p) == k) {
        "Another window changed this Keep. Review the updated list before removing it.".into()
    } else {
        format!("{} removed from the Keep list.", path.display())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprawl_advisor::{Risk, Source};

    fn finding(path: &Path, remedy: Remedy) -> Finding {
        Finding {
            path: path.to_path_buf(),
            owner: None,
            bytes: 3 << 20,
            risk: Risk::Green,
            remedy,
            command: None,
            title: "Old cache".into(),
            evidence: vec![],
            confidence: 1.0,
            source: Source::Rule("test.cache".into()),
            allow_protected: false,
            trusted: true,
            builtin: true,
            on_path: true,
            action: None,
            admin: false,
            carved: Vec::new(),
            gain: None,
            forced_from: None,
        }
    }

    /// A folder of the test's own, by its long path, as a scan names it: temp_dir() can be an
    /// 8.3 short name (a CI runner's is `C:\Users\RUNNER~1\AppData\Local\Temp`), which a Keep
    /// (resolved the long way) never matches.
    fn temp(tag: &str) -> (PathBuf, crate::TestCleanup) {
        let mut d = std::env::temp_dir().join(format!("sprawl-remembered-{tag}-{}", std::process::id()));
        let cleanup = crate::TestCleanup::isolate(&mut d);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("cache").join("inner")).unwrap();
        (sprawl_core::canonical_root(&d), cleanup)
    }

    /// Keep it keeps the checked long name and all inside it; the kind is skipped once more.
    #[test]
    fn keep_keeps_the_checked_path_and_learns_a_skip() {
        let (d, _cleanup) = temp("keep");
        let f = finding(&d.join("cache"), Remedy::Delete);
        let mut m = Memory::fresh();
        decide(&mut m, &f, Verdict::Keep).unwrap();
        let kept = m.kept_paths();
        assert_eq!(kept.len(), 1);
        assert_eq!(crate::cleanup_logic::key(&kept[0]), crate::cleanup_logic::key(&memory::keep_path(&d.join("cache")).unwrap()));
        assert!(m.hides(&d.join("cache").join("inner")).is_some(), "anything inside it too");
        assert_eq!(m.learning.rules.get("test.cache").map(|c| c.skipped), Some(1));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A Keep of a path that isn't there, or isn't a plain local path, keeps nothing and says why.
    #[test]
    fn a_keep_of_a_missing_path_changes_nothing() {
        let (d, _cleanup) = temp("missing");
        let f = finding(&d.join("gone"), Remedy::Delete);
        let mut m = Memory::fresh();
        let e = decide(&mut m, &f, Verdict::Keep).unwrap_err();
        assert!(e.starts_with("Couldn't add this to the Keep list: "), "{e}");
        assert!(m.decisions.is_empty() && m.learning.rules.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A Keep of a tip hides that suggestion alone (exact), still protecting the path; Not now
    /// hides it for 30 days and is no Keep.
    #[test]
    fn a_tips_keep_is_exact_and_not_now_is_no_keep() {
        let (d, _cleanup) = temp("tip");
        let mut m = Memory::fresh();
        decide(&mut m, &finding(&d.join("cache"), Remedy::Move), Verdict::Keep).unwrap();
        assert!(m.decisions[0].exact && m.kept_paths().len() == 1);
        let mut m = Memory::fresh();
        decide(&mut m, &finding(&d.join("cache"), Remedy::Delete), Verdict::Later).unwrap();
        assert!(m.kept_paths().is_empty() && m.hides(&d.join("cache")).is_some());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Undo takes the hiding decision away and owes a check; it ticks nothing.
    #[test]
    fn undo_owes_a_check() {
        let (d, _cleanup) = temp("undo");
        let mut m = Memory::fresh();
        decide(&mut m, &finding(&d.join("cache"), Remedy::Delete), Verdict::Keep).unwrap();
        let k = m.kept_paths()[0].clone();
        assert!(!m.check_owed());
        undo(&mut m, &k);
        assert!(m.kept_paths().is_empty() && m.check_owed());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Settings' Add keeps the typed path (quoted or not); a bad one keeps nothing.
    #[test]
    fn settings_add_keeps_the_typed_path_and_remove_says_what_happened() {
        let (d, _cleanup) = temp("typed");
        let mut m = Memory::fresh();
        let p = keep_typed(&mut m, &format!("  \"{}\" ", d.join("cache").display())).unwrap();
        assert_eq!(m.kept_paths(), vec![p.clone()]);
        assert_eq!(m.decisions[0].title, "cache");
        assert!(keep_typed(&mut m, "relative\\path").unwrap_err().starts_with("Use the full path of an existing local file or folder."));
        assert_eq!(m.kept_paths().len(), 1);
        let mut after = m.clone();
        unkeep(&mut after, &p);
        assert!(after.kept_paths().is_empty());
        assert_eq!(unkept(&after, &p), format!("{} removed from the Keep list.", p.display()));
        assert!(unkept(&m, &p).starts_with("Another window changed this Keep."));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Forgetting a label on one folder owes a check; a wildcard one doesn't.
    #[test]
    fn forgetting_a_folder_label_owes_a_check() {
        let mut m = Memory::fresh();
        m.add_label("C:\\Data\\Old", "old work", memory::From::You).unwrap();
        m.add_label("C:\\Users\\*\\Saved Games\\*.bak", "backups", memory::From::You).unwrap();
        let wild = m.labels.iter().position(|l| l.pattern.contains('*')).unwrap();
        assert!(forget_label(&mut m, wild) && !m.check_owed());
        assert!(forget_label(&mut m, 0) && m.check_owed() && m.labels.is_empty());
        assert!(!forget_label(&mut m, 0));
    }

    fn report(findings: Vec<Finding>) -> Report {
        let n = findings.len();
        Report {
            facts: Arc::new(sprawl_advisor::facts::Facts::default()),
            tree: 1,
            nodes: vec![None; n],
            counted: vec![true; n],
            held: Vec::new(),
            kept: Vec::new(),
            hidden: None,
            growth: None,
            owners: Vec::new(),
            apps: Vec::new(),
            uninstall: Vec::new(),
            handoff: Vec::new(),
            games: Vec::new(),
            unexplained: Vec::new(),
            quiet: Default::default(),
            refill_observations: Vec::new(),
            lens: Arc::new(Vec::new()),
            refused: Vec::new(),
            catalogue: Vec::new(),
            presence: Vec::new(),
            list_min: Default::default(),
            privacy_on: false,
            privacy_rows: Vec::new(),
            privacy: Vec::new(),
            privacy_held: Vec::new(),
            registry_counts: Default::default(),
            findings,
        }
    }

    /// A decided finding leaves the report for its kept list, with its tick and, for a Keep of
    /// a whole folder, every tick inside it (none lingers to come back ticked after an Undo);
    /// what is beside it keeps its tick, and a tip's Keep or a Not now takes only its own.
    #[test]
    fn a_decided_finding_leaves_with_the_ticks_it_hides() {
        let tree = Tree { root_path: PathBuf::from(r"C:\x"), nodes: vec![sprawl_core::Node { is_dir: true, ..Default::default() }], errors: 0, method: sprawl_core::ScanMethod::Walk, volumes: Vec::new() };
        let (a, inner, beside) = (Path::new(r"C:\x\a"), Path::new(r"C:\x\a\b"), Path::new(r"C:\x\ab"));
        let mut r = report(vec![finding(a, Remedy::Delete), finding(inner, Remedy::Delete), finding(beside, Remedy::Delete)]);
        let mut c = Cleanup::default();
        let keys: Vec<String> = [a, inner, beside].iter().map(|p| crate::cleanup_logic::key(p)).collect();
        c.tick_more(keys.clone());
        drop_decided(&mut r, 0, &tree, &mut c, Verdict::Keep).unwrap();
        assert_eq!(r.findings.len(), 2);
        assert!(matches!(r.kept.as_slice(), [(f, Verdict::Keep)] if f.path == a));
        let left: std::collections::HashSet<String> = c.ticked().clone();
        assert_eq!(left, [keys[2].clone()].into_iter().collect(), "the tick inside the Keep goes; the one beside it stays");
        // Not now, and a tip's Keep, hide only that path: only its tick goes
        let mut r = report(vec![finding(a, Remedy::Delete), finding(inner, Remedy::Delete)]);
        let mut c = Cleanup::default();
        c.tick_more(keys[..2].to_vec());
        drop_decided(&mut r, 0, &tree, &mut c, Verdict::Later).unwrap();
        assert_eq!(c.ticked().iter().cloned().collect::<Vec<_>>(), vec![keys[1].clone()]);
        let mut r = report(vec![finding(a, Remedy::Move), finding(inner, Remedy::Delete)]);
        let mut c = Cleanup::default();
        c.tick_more(keys[..2].to_vec());
        drop_decided(&mut r, 0, &tree, &mut c, Verdict::Keep).unwrap();
        assert_eq!(c.ticked().iter().cloned().collect::<Vec<_>>(), vec![keys[1].clone()]);
    }

    /// A decision on one of Sprawl's own ticks (Tick the safe ones) takes that tick and leaves
    /// the rest Sprawl's: a new report doesn't carry them over as the user's (1.0.16 starts it
    /// with none). The AI's marks stay the AI's.
    #[test]
    fn a_decision_on_sprawls_ticks_leaves_the_rest_sprawls() {
        let tree = Tree { root_path: PathBuf::from(r"C:\x"), nodes: vec![sprawl_core::Node { is_dir: true, ..Default::default() }], errors: 0, method: sprawl_core::ScanMethod::Walk, volumes: Vec::new() };
        let (a, b) = (Path::new(r"C:\x\a"), Path::new(r"C:\x\b"));
        let keys: Vec<String> = [a, b].iter().map(|p| crate::cleanup_logic::key(p)).collect();
        for verdict in [Verdict::Keep, Verdict::Later] {
            let mut r = report(vec![finding(a, Remedy::Delete), finding(b, Remedy::Delete)]);
            let mut c = Cleanup::default();
            c.select_safe(keys.iter().cloned().collect());
            assert!(c.auto());
            drop_decided(&mut r, 0, &tree, &mut c, verdict).unwrap();
            assert!(c.auto(), "the tick left is still Sprawl's ({verdict:?})");
            assert_eq!(c.ticked().iter().cloned().collect::<Vec<_>>(), vec![keys[1].clone()]);
        }
        // the AI's: its mark goes with its tick, the other's stays
        let mut r = report(vec![finding(a, Remedy::Delete), finding(b, Remedy::Delete)]);
        let mut c = Cleanup::default();
        c.tick_from_ai(keys.clone());
        drop_decided(&mut r, 0, &tree, &mut c, Verdict::Later).unwrap();
        assert_eq!(c.ai_ticked().iter().cloned().collect::<Vec<_>>(), vec![keys[1].clone()]);
    }

    /// The counts say one thing in the singular.
    #[test]
    fn one_of_a_kind_is_said_in_the_singular() {
        let mut m = Memory::fresh();
        m.learning.managed_libraries.push(PathBuf::from(r"D:\SteamLibrary\steamapps\common"));
        let said = learned(&m).unwrap();
        assert!(said.starts_with("0 rule histories, 0 cleanup measurements, 1 game-library preference."), "{said}");
        add_pref(&mut m, "I still play my Steam games").unwrap();
        assert_eq!(remembers_line(&m, false), "What the advisor remembers: 1 preference, 0 folder labels (show)");
        m.add_label(r"C:\Data\Old", "old work", memory::From::You).unwrap();
        m.add_label(r"C:\Data\Older", "older work", memory::From::You).unwrap();
        assert_eq!(remembers_line(&m, true), "What the advisor remembers: 1 preference, 2 folder labels (hide)");
        assert_eq!(proposals_line(1), format!("1 proposal from the AI waits here. {}", crate::later::AI));
        assert_eq!(proposals_line(3), format!("3 proposals from the AI wait here. {}", crate::later::AI));
    }

    /// Remember a preference; Forget it; too short says so.
    #[test]
    fn preferences_are_added_and_forgotten() {
        let mut m = Memory::fresh();
        assert_eq!(add_pref(&mut m, "no"), Err("Not added: too short.".into()));
        add_pref(&mut m, "I still play my Steam games").unwrap();
        assert_eq!(pref_row(&m.prefs[0]), "I still play my Steam games");
        assert!(forget_pref(&mut m, 0) && m.prefs.is_empty() && !forget_pref(&mut m, 0));
    }
}
