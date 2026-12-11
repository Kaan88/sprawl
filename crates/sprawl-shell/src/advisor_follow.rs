//! What the Advisor's list does besides listing, with no window in it: Show and Sort, the
//! alternative plans for a free-space goal, the growth lens, a part's lens, and what a later
//! search adds to the report (duplicate files, growth). Moved from the WinUI crate's
//! `advisor.rs` and `cleaners.rs`, so the port and 1.0.16 call the same code. Everything here
//! reads (the tree, the report, the memory); nothing writes a file.

use std::path::Path;

use sprawl_advisor::finding::Source;
use sprawl_advisor::memory::Memory;
use sprawl_advisor::{Finding, Risk};
use sprawl_core::Tree;

use crate::advisor_logic::{Only, Sort};
use crate::advisor_report::Report;
use crate::cleanup_logic::{held_in_app, key, untickable};

impl Only {
    /// Whether the list under this "Show" choice has finding `f` (`counted`: not inside another
    /// finding). "Compressed" shows Remembered's folders, never a finding.
    pub fn allows(self, f: &Finding, counted: bool) -> bool {
        match self {
            Only::All => true,
            Only::Runnable => untickable(f, counted).is_none(),
            Only::Decide => f.risk == Risk::Orange,
            Only::Compressed => false,
        }
    }
}

/// How two findings of a group are ordered under `sort` (1.0.16's list, which sorts each group
/// by it): Size, biggest win first; Recommended, what the user kept putting off last, then by
/// risk, the surer first, then size; Risk likewise without the learning; Owner by the
/// application's name, those with none last.
pub fn compare(sort: Sort, learning: &sprawl_advisor::learning::Learning, a: &Finding, b: &Finding) -> std::cmp::Ordering {
    let gain = |f: &Finding| std::cmp::Reverse(f.expected_gain());
    let sure = |f: &Finding| std::cmp::Reverse((f.confidence * 100.0) as i32);
    let owner = |f: &Finding| f.owner.clone().unwrap_or_else(|| "~".into()).to_lowercase();
    match sort {
        Sort::Size => gain(a).cmp(&gain(b)),
        Sort::Recommended => (learning.priority(a), a.risk, sure(a), gain(a)).cmp(&(learning.priority(b), b.risk, sure(b), gain(b))),
        Sort::Risk => (a.risk, sure(a), gain(a)).cmp(&(b.risk, sure(b), gain(b))),
        Sort::Owner => (owner(a), gain(a)).cmp(&(owner(b), gain(b))),
    }
}

/// The alternative plans that would free `need` bytes, lowest cost first (1.0.16's
/// `goal_plans`). `review` is what a finding frees as the review would count it (measured where
/// it was), `destinations` the other fixed drives a game could move to from the scan's drive.
/// The same gates as a tick apply: a finding held in an open application, not ticked here, or
/// left out as quiet is not offered. These are alternatives: their totals are not added up.
pub fn goal_plans(r: &Report, root: &Path, memory: &Memory, home: Option<&Path>, review: &dyn Fn(&Finding) -> u64, figure: &dyn Fn(&[usize]) -> (u64, bool), need: u64, destinations: &dyn Fn(char) -> Vec<(char, u64, u64)>) -> Vec<sprawl_advisor::goal::OptionPlan> {
    let text = root.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let volume = text.chars().next().filter(|c| c.is_ascii_alphabetic() && text.get(1..2) == Some(":"));
    let mut findings = r.findings.clone();
    for f in &mut findings {
        if f.gain.is_none() {
            f.bytes = review(f);
        }
    }
    let kept = memory.kept_paths();
    let games: Vec<_> = r
        .games
        .iter()
        .filter(|g| {
            !sprawl_advisor::finding::other_account(&g.path, home)
                && !memory.learning.managed_libraries.iter().any(|lib| sprawl_advisor::finding::within(&g.path, lib))
                && memory.hides(&g.path).is_none()
                && !kept.iter().any(|k| sprawl_advisor::finding::within(k, &g.path) || sprawl_advisor::finding::within(&g.path, k))
        })
        .cloned()
        .collect();
    // the same gates as a tick in the list, before an option is suggested
    let counted: Vec<bool> = findings
        .iter()
        .enumerate()
        .map(|(i, f)| r.counted.get(i).copied().unwrap_or(false) && !r.quiet.contains(&key(&f.path)) && untickable(f, true).is_none() && held_in_app(f).is_none())
        .collect();
    let drives = volume.map(destinations).unwrap_or_default();
    sprawl_advisor::goal::options(&findings, &counted, figure, &games, &drives, volume, need)
}

/// The drives a game could move to from `volume`: the other fixed drives, each counted once.
pub fn fixed_destinations(volume: char) -> Vec<(char, u64, u64)> {
    sprawl_advisor::goal::destinations(volume, &sprawl_advisor::hidden::fixed_drives())
}

/// The keys of the findings an option ticks (1.0.16's "Tick this option for review"): those
/// that can be ticked now, by their path's key.
pub fn option_ticks(r: &Report, option: &sprawl_advisor::goal::OptionPlan) -> std::collections::HashSet<String> {
    option
        .findings
        .iter()
        .filter_map(|&i| {
            let f = r.findings.get(i)?;
            (untickable(f, r.counted.get(i).copied().unwrap_or(false)).is_none() && held_in_app(f).is_none()).then(|| key(&f.path))
        })
        .collect()
}

/// The growth lens: a code per node, 10 to 14 by how much its folder grew, deeper folders over
/// the folders around them (1.0.16's `build_growth_lens`). A node the tree doesn't have is left
/// out.
pub fn growth_lens(t: &Tree, g: &sprawl_advisor::growth::Growth) -> Vec<u8> {
    let mut grew: Vec<(usize, usize, i64)> = g
        .grew
        .iter()
        .filter(|w| w.delta > 0 && w.node < t.nodes.len())
        .map(|w| {
            let mut depth = 0;
            let mut k = w.node;
            while let Some(p) = t.nodes[k].parent {
                depth += 1;
                k = p;
            }
            (depth, w.node, w.delta)
        })
        .collect();
    let max = grew.iter().map(|w| w.2).max().unwrap_or(1).max(1) as f64;
    grew.sort();
    let mut lens = vec![0u8; t.nodes.len()];
    for (_, n, delta) in grew {
        let share = delta as f64 / max;
        let code = 10 + [0.05, 0.15, 0.35, 0.65].iter().filter(|&&s| share > s).count() as u8;
        let mut stack = vec![n];
        while let Some(k) = stack.pop() {
            lens[k] = code;
            stack.extend_from_slice(&t.nodes[k].children);
        }
    }
    lens
}

/// The map lens for a Cleaners part: its nodes and everything under them lit. A node number
/// that isn't in `t` is left out, never indexed (1.0.16's `part_lens`).
pub fn part_lens(t: &Tree, nodes: Vec<usize>) -> Vec<u8> {
    let mut v = vec![0u8; t.nodes.len()];
    let mut stack = nodes;
    while let Some(k) = stack.pop() {
        if k >= v.len() {
            continue;
        }
        v[k] = crate::search_logic::LENS_MATCH;
        stack.extend_from_slice(&t.nodes[k].children);
    }
    v
}

/// What a finished duplicate search says (1.0.16's words): the interrupted-link notice rides
/// along in the same list and is not a set of copies.
pub fn dupes_note(d: &sprawl_advisor::dupes::Dupes, size: impl Fn(u64) -> String) -> String {
    let n = d.findings.iter().filter(|f| f.source != Source::Rule(sprawl_advisor::dupes::INTERRUPTED.into())).count();
    match (n, d.partial) {
        (0, false) => "No duplicate files of 50 MB or more.".to_string(),
        (0, true) => "Stopped before finding duplicates.".to_string(),
        (_, p) => format!("{} of duplicates: {} in copies beyond one of each{}.", crate::format::plural(n as u64, "set"), size(d.wasted), if p { " (stopped early: there may be more)" } else { "" }),
    }
}

/// What the Advisor says while a duplicate search starts.
pub const DUPES_STARTING: &str = "Looking for files of the same size...";

/// Add findings found later (duplicates) after the others, so indexes stay (1.0.16's
/// `append_findings`): the duplicates of an earlier search go, and the files the scan only
/// guessed at (it has read them now); the user's decisions count for the new ones too.
pub fn append_findings(r: &mut Report, t: &Tree, memory: &Memory, list: Vec<Finding>) {
    let keep: Vec<bool> = r
        .findings
        .iter()
        .map(|f| f.source != Source::Rule("remedy.duplicates".into()) && f.source != Source::Rule(sprawl_advisor::dupes::LIKELY.into()) && f.source != Source::Rule(sprawl_advisor::dupes::INTERRUPTED.into()))
        .collect();
    let mut k = keep.iter();
    r.findings.retain(|_| *k.next().unwrap_or(&true));
    let mut k = keep.iter();
    r.nodes.retain(|_| *k.next().unwrap_or(&true));
    let mut k = keep.iter();
    r.counted.retain(|_| *k.next().unwrap_or(&true));
    let (list, hidden) = memory.filter(list);
    r.kept.extend(hidden);
    for f in list {
        r.nodes.push(sprawl_advisor::find_path(t, &f.path));
        r.counted.push(true);
        r.findings.push(f);
    }
}

/// Folders that grew by a gigabyte or more since about a week ago, from History's snapshots: a
/// line in the finding at the same place, or a finding of their own (information). Once per
/// report (1.0.16's `merge_growth`).
pub fn merge_growth(r: &mut Report, t: &Tree, memory: &Memory, now: std::time::SystemTime) {
    let Some(g) = r.growth.as_ref() else { return };
    let id = Source::Rule(sprawl_advisor::growth::ID.into());
    if r.findings.iter().any(|f| f.source == id || f.evidence.iter().any(|e| e.starts_with("Grew by "))) {
        return;
    }
    let (list, hidden) = memory.filter(sprawl_advisor::growth::findings(g, t, now));
    r.kept.extend(hidden);
    let low = |p: &Path| p.to_string_lossy().to_lowercase();
    for gf in list {
        if let Some(f) = r.findings.iter_mut().find(|f| low(&f.path) == low(&gf.path)) {
            let at = f.evidence.len().min(1);
            f.evidence.insert(at, gf.evidence[0].clone());
            continue;
        }
        r.nodes.push(sprawl_advisor::find_path(t, &gf.path));
        r.counted.push(true);
        r.findings.push(gf);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::sync::Arc;

    use sprawl_advisor::clean::Action;
    use sprawl_advisor::finding::Source;
    use sprawl_advisor::{Finding, Remedy, Risk};
    use sprawl_core::{Node, ScanMethod, Tree};

    use super::*;

    fn finding(name: &str, risk: Risk, bytes: u64) -> Finding {
        let mut f = Finding {
            path: PathBuf::from(format!(r"C:\sprawl-follow-test-nowhere\Users\Ada\{name}")),
            owner: None,
            bytes,
            risk,
            remedy: Remedy::Delete,
            command: None,
            title: name.to_string(),
            evidence: vec![],
            confidence: 1.0,
            source: Source::Rule(format!("test.{name}")),
            allow_protected: false,
            trusted: true,
            builtin: true,
            on_path: true,
            action: None,
            admin: false,
            carved: Vec::new(),
            gain: None,
            forced_from: None,
        };
        f.set_action(Action::Clear { days: 0 }, false);
        f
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
            quiet: HashSet::new(),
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

    /// A tree: the root, folder `a` under it with a folder `b` and a file in it, and folder `c`.
    fn tree() -> Tree {
        let node = |name: &str, is_dir: bool, parent: Option<usize>, children: Vec<usize>| Node { name: name.into(), is_dir, parent, children, ..Default::default() };
        Tree {
            root_path: PathBuf::from(r"C:\sprawl-follow-test-nowhere"),
            nodes: vec![node("root", true, None, vec![1, 4]), node("a", true, Some(0), vec![2]), node("b", true, Some(1), vec![3]), node("f", false, Some(2), vec![]), node("c", true, Some(0), vec![])],
            errors: 0,
            method: ScanMethod::Walk,
            volumes: Vec::new(),
        }
    }

    #[test]
    fn show_leaves_out_what_it_does_not_have() {
        let green = finding("green", Risk::Green, 10);
        let orange = finding("orange", Risk::Orange, 10);
        assert!(Only::All.allows(&green, true) && Only::All.allows(&orange, true));
        assert!(!Only::Decide.allows(&green, true) && Only::Decide.allows(&orange, true), "My own files: the orange ones");
        assert!(Only::Runnable.allows(&green, true));
        assert!(!Only::Runnable.allows(&green, false), "a finding inside another one is not counted, so not offered to clean now");
        assert!(!Only::Compressed.allows(&green, true), "Compressed shows folders, never a finding");
    }

    #[test]
    fn sort_orders_by_size_risk_or_owner() {
        let learning = sprawl_advisor::learning::Learning::default();
        let mut small_green = finding("small", Risk::Green, 10);
        let mut big_amber = finding("big", Risk::Amber, 1000);
        small_green.owner = Some("Zed".into());
        big_amber.owner = Some("alpha".into());
        let none = finding("none", Risk::Green, 500);
        let mut all = vec![small_green.clone(), big_amber.clone(), none.clone()];
        let order = |sort: Sort, all: &mut Vec<Finding>| {
            all.sort_by(|a, b| compare(sort, &learning, a, b));
            all.iter().map(|f| f.title.clone()).collect::<Vec<_>>()
        };
        assert_eq!(order(Sort::Size, &mut all), ["big", "none", "small"], "the biggest win first");
        assert_eq!(order(Sort::Risk, &mut all), ["none", "small", "big"], "green before amber, then the bigger win");
        assert_eq!(order(Sort::Owner, &mut all), ["big", "small", "none"], "by the application's name, no owner last, the case ignored");
        assert_eq!(order(Sort::Recommended, &mut all), ["none", "small", "big"]);
    }

    #[test]
    fn the_growth_lens_codes_by_how_much_grew_and_stays_in_the_tree() {
        let t = tree();
        let g = sprawl_advisor::growth::Growth {
            grew: vec![
                sprawl_advisor::growth::Grower { node: 1, delta: 100, moved: 0, why: vec![] },
                sprawl_advisor::growth::Grower { node: 2, delta: 10, moved: 0, why: vec![] },
                sprawl_advisor::growth::Grower { node: 4, delta: -5, moved: 0, why: vec![] },
                sprawl_advisor::growth::Grower { node: 99, delta: 50, moved: 0, why: vec![] },
            ],
            ..Default::default()
        };
        let lens = growth_lens(&t, &g);
        assert_eq!(lens.len(), t.nodes.len());
        // the deeper folder is laid over the one around it: 10% of the most is the second step
        assert_eq!((lens[1], lens[2], lens[3]), (14, 11, 11), "a folder's own code covers everything under it, deeper folders over it");
        assert_eq!((lens[0], lens[4]), (0, 0), "what shrank and the root are not lit; a node the tree hasn't is left out");
    }

    #[test]
    fn a_parts_lens_lights_its_nodes_and_everything_under_and_never_indexes_past_the_tree() {
        let t = tree();
        let lens = part_lens(&t, vec![1, 633_807]);
        assert_eq!(lens, vec![0, crate::search_logic::LENS_MATCH, crate::search_logic::LENS_MATCH, crate::search_logic::LENS_MATCH, 0]);
    }

    #[test]
    fn a_later_search_replaces_the_duplicates_of_an_earlier_one_and_keeps_the_other_findings_in_place() {
        let t = tree();
        let mem = Memory::fresh();
        let mut old_dupes = finding("old copies", Risk::Amber, 5);
        old_dupes.source = Source::Rule("remedy.duplicates".into());
        let mut r = report(vec![finding("keep", Risk::Green, 1), old_dupes, finding("keep too", Risk::Green, 2)]);
        let mut new_dupes = finding("new copies", Risk::Amber, 7);
        new_dupes.source = Source::Rule("remedy.duplicates".into());
        append_findings(&mut r, &t, &mem, vec![new_dupes]);
        let titles: Vec<&str> = r.findings.iter().map(|f| f.title.as_str()).collect();
        assert_eq!(titles, ["keep", "keep too", "new copies"], "the earlier search's copies go; the others stay where they were");
        assert_eq!((r.nodes.len(), r.counted.len()), (3, 3), "what is kept for each finding goes with it");
    }

    #[test]
    fn growth_joins_the_report_once_as_a_line_in_the_finding_there_or_a_finding_of_its_own() {
        let now = std::time::SystemTime::now();
        let mut t = tree();
        t.nodes[1].size = 3 << 30;
        t.nodes[4].size = 2 << 30;
        let mem = Memory::fresh();
        // a finding already at node 4's place gets a line; node 1 has none, so a finding of its own
        let mut at_c = finding("c", Risk::Green, 1);
        at_c.path = t.path_of(4);
        let mut r = report(vec![at_c]);
        let grower = |node, delta| sprawl_advisor::growth::Grower { node, delta, moved: 0, why: vec![] };
        r.growth = Some(sprawl_advisor::growth::Growth { since: Some(now - std::time::Duration::from_secs(7 * 86_400)), grew: vec![grower(1, 2 << 30), grower(4, 2 << 30)], ..Default::default() });
        merge_growth(&mut r, &t, &mem, now);
        assert_eq!(r.findings.len(), 2, "one finding of its own, one line in the finding at the same place");
        assert!(r.findings[0].evidence.first().is_some_and(|e| e.starts_with("Grew by ")), "{:?}", r.findings[0].evidence);
        assert_eq!((r.nodes.len(), r.counted.len()), (2, 2));
        merge_growth(&mut r, &t, &mem, now);
        assert_eq!(r.findings.len(), 2, "a second merge adds nothing");
        assert_eq!(r.findings[0].evidence.iter().filter(|e| e.starts_with("Grew by ")).count(), 1);
    }

    #[test]
    fn goal_plans_offer_only_what_a_tick_would_take_and_name_alternatives() {
        let mut quiet = finding("quiet", Risk::Green, 900);
        quiet.title = "quiet".into();
        let a = finding("a", Risk::Green, 600 << 20);
        let b = finding("b", Risk::Amber, 700 << 20);
        let mut r = report(vec![a.clone(), b.clone(), quiet.clone()]);
        r.quiet.insert(key(&quiet.path));
        let mem = Memory::fresh();
        let plans = goal_plans(&r, std::path::Path::new(r"C:\sprawl-follow-test-nowhere"), &mem, None, &|f| f.bytes, &|p| (p.iter().map(|&i| r.findings[i].bytes).sum(), false), 1 << 30, &|_| Vec::new());
        assert!(!plans.is_empty());
        for p in &plans {
            assert!(!p.findings.contains(&2), "{:?}: a finding left out as quiet is never offered", p.kind);
        }
        let green = plans.iter().find(|p| p.kind == sprawl_advisor::goal::Kind::Green).unwrap();
        assert_eq!(green.findings, vec![0], "the green option takes the green finding only");
        // the option's ticks are the findings a tick would take
        let keys = option_ticks(&r, green);
        assert_eq!(keys, [key(&a.path)].into_iter().collect::<HashSet<_>>());
        // a finding of another drive than the scan's is not part of its plan
        let mut other = finding("d", Risk::Green, 900 << 20);
        other.path = PathBuf::from(r"D:\elsewhere\d");
        let r2 = report(vec![other]);
        let plans = goal_plans(&r2, std::path::Path::new(r"C:\"), &mem, None, &|f| f.bytes, &|p| (p.iter().map(|&i| r2.findings[i].bytes).sum(), false), 1 << 30, &|_| Vec::new());
        assert!(plans.iter().all(|p| p.findings.is_empty()), "the scan's drive only");
    }

    #[test]
    fn the_duplicate_note_counts_copies_not_the_interrupted_link_notice() {
        let size = |b: u64| format!("{b} B");
        let none = sprawl_advisor::dupes::Dupes { findings: vec![], wasted: 0, partial: false };
        assert_eq!(dupes_note(&none, size), "No duplicate files of 50 MB or more.");
        let stopped = sprawl_advisor::dupes::Dupes { findings: vec![], wasted: 0, partial: true };
        assert_eq!(dupes_note(&stopped, size), "Stopped before finding duplicates.");
        let mut notice = finding("notice", Risk::Amber, 1);
        notice.source = Source::Rule(sprawl_advisor::dupes::INTERRUPTED.into());
        let only_notice = sprawl_advisor::dupes::Dupes { findings: vec![notice.clone()], wasted: 0, partial: false };
        assert_eq!(dupes_note(&only_notice, size), "No duplicate files of 50 MB or more.", "the notice is not a set of copies");
        let mut set = finding("set", Risk::Amber, 1);
        set.source = Source::Rule("remedy.duplicates".into());
        let found = sprawl_advisor::dupes::Dupes { findings: vec![notice, set], wasted: 99, partial: true };
        assert_eq!(dupes_note(&found, size), "1 set of duplicates: 99 B in copies beyond one of each (stopped early: there may be more).");
    }
}
