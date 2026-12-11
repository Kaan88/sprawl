//! Search box, selection and display rules shared by the front ends.

use std::sync::Arc;

use sprawl_core::search::{Kind, Query};

use crate::search_query::{history_load, history_save, History};
use crate::search_reads::Reads;

/// The map colour code of a match (see `advisor::lens_colour`).
pub const LENS_MATCH: u8 = 20;

/// The map colours for a set of matches.
pub fn search_lens(tree: Option<&sprawl_core::Tree>, results: &[usize]) -> Option<Arc<Vec<u8>>> {
    match tree {
        Some(t) if !results.is_empty() => {
            let mut v = vec![0u8; t.nodes.len()];
            for &n in results {
                v[n] = LENS_MATCH;
            }
            Some(Arc::new(v))
        }
        _ => None,
    }
}

pub const OTHER_TREE_NOTE: &str = "Only a result of the scan on screen is in the tree.";
pub const OTHER_TREEMAP_NOTE: &str = "Only a result of the scan on screen is on the treemap.";

/// The row menu's items that need the scan on screen: (item, its tip on the scan's row, its tip
/// on a row from another drive or a saved scan).
pub const SCAN_ONLY: &[(&str, &str, &str)] = &[
    ("cInTree", "Show it in the tree", OTHER_TREE_NOTE),
    ("cMapHere", "Show where it sits on the treemap", OTHER_TREEMAP_NOTE),
    ("cExpandAll", "Expand everything inside it", "Only a result of the scan on screen can be expanded."),
    ("cCopyInfo", "Copy the rows on screen as text", "Copy Name and Size copies the scan on screen's rows."),
];

/// The row menu's "Overwrite and delete": Tree View and File View only, off in Search.
pub const OVERWRITE_ONLY: &str = "Overwrite and delete works in Tree View and File View.";

/// The most results the row menu opens at once: Explorer starts a program for each result and a
/// window for each folder holding picked files or picked itself.
pub const MAX_OPEN: usize = 10;
/// Above this many picks, Show in Explorer refuses before building paths or reading the disk.
pub const MAX_EXPLORE_PICKS: usize = 5000;

/// How many picked results Ctrl+C (copy as files) and Copy Path put on the clipboard at once.
/// Each path is built and the clipboard's block made on the window's thread: Ctrl+A on a scan
/// of millions would freeze it for seconds and take gigabytes (Fable final-4).
pub const MAX_COPY: usize = 100_000;

/// Whether Ctrl+C or Copy Path may go ahead for `n` picked results.
pub fn can_copy(n: usize) -> bool {
    n <= MAX_COPY
}

/// Whether Open (or Show in Explorer) may go ahead for `n` results or windows at once.
pub fn can_open(n: usize) -> bool {
    n <= MAX_OPEN
}

/// Whether the row menu's `item` can act on a Search result: `scan` is true for a row of the scan
/// on screen, and the items that need the scan are off for the rows that come from elsewhere.
pub fn item_applies(item: &str, scan: bool) -> bool {
    if item == "cOverwrite" {
        return false;
    }
    scan || !SCAN_ONLY.iter().any(|&(name, _, _)| name == item)
}

/// A names index built for tree generation `built` has arrived, the tree being at `now`, with a
/// search waiting on it (`pending`) or not: whether to keep it, and whether to search again.
/// One for an older tree is dropped, but a waiting search is run again all the same, which
/// builds the index for the tree on screen: left waiting, nothing else would start it, and the
/// tab would stay on "Getting the names ready..." with no results (Fable final-1).
pub fn index_built(built: u64, now: u64, pending: bool) -> (bool, bool) {
    (built == now, pending)
}

/// How long typing pauses before the search runs: short enough to feel immediate, long enough
/// that a word typed quickly doesn't start (and cancel) a search per letter.
pub const TYPING_PAUSE_MS: u128 = 50;

/// More matches than this are sorted again on a worker (a header click), not on the UI thread.
pub const SORT_HERE: usize = 20_000;

/// The settings words for `COLS`, in order (`searchColsHidden` lists the hidden ones).
pub const COL_KEYS: [&str; 5] = ["name", "size", "alloc", "modified", "folder"];

/// The hidden columns' bits for a `searchColsHidden` value; Name can't be hidden and unknown
/// words are ignored.
pub fn hidden_from(s: &str) -> u8 {
    s.split(',').filter_map(|w| COL_KEYS.iter().position(|k| *k == w.trim())).filter(|&i| i > 0).fold(0, |m, i| m | (1 << i))
}

/// The `searchColsHidden` value for the hidden columns' bits.
pub fn hidden_to(mask: u8) -> String {
    COL_KEYS.iter().enumerate().filter(|&(i, _)| i > 0 && mask & (1 << i) != 0).map(|(_, k)| *k).collect::<Vec<_>>().join(",")
}

/// The sort to keep when the columns in `hidden` are hidden: a sort by a column that isn't shown
/// has no title to carry its arrow, so the list goes back to Name, A to Z.
pub fn sort_for_hidden(sort: (usize, bool), hidden: u8) -> (usize, bool) {
    if sort.0 > 0 && sort.0 < COL_KEYS.len() && hidden & (1 << sort.0) != 0 { (0, false) } else { sort }
}

/// The word "Use as filter" would put in the filter box, or what the Search line says instead.
/// Refused when any part of the search would be left out: the filter would then show more than
/// the search did, under the search's own words.
pub fn filter_word(query: &str) -> Result<String, String> {
    let q = Query::parse(query);
    let words: Vec<&str> = query.split_whitespace().collect();
    // a group is not one pattern: its `<` and `>` would become letters of a filter meant
    // something else, and half of it would be sent
    if words.is_empty() || Query::has_group(query) {
        return Err("Only names and patterns can become a filter (not sizes, groups, ! or folder:).".into());
    }
    // sizes, dates, "not" and every name:value part (folder:, ext:, case:, regex:, dupe: ...)
    // (each alternative of a|b or a;b too: `*.log|!*.old` would mean something else as a filter)
    let left: Vec<&str> = words.iter().copied().filter(|w| w.split(['|', ';']).any(|alt| alt.starts_with(['>', '<', '!'])) || w.contains(':')).collect();
    if !left.is_empty() || q.kind == Kind::Folders {
        let named = if left.is_empty() { "folder:".to_string() } else { left.join(" ") };
        return Err(format!("A filter can't hold {named}: names and patterns only."));
    }
    // a quoted name is a search's exact phrase; the filter box would take the quotes as letters
    if words.iter().any(|w| w.contains('"')) {
        return Err("A filter can't hold quotes: use the name or a pattern without them.".into());
    }
    // a search's space means "and", which a filter can't say
    if words.len() > 1 {
        return Err("A filter takes one pattern (or a|b); it can't say \"this and that\".".into());
    }
    Ok(words[0].to_string())
}

pub type Tap = ((usize, usize), std::time::Instant, bool);

/// Whether a tap on `row` at `now` is the second of a double-click, and the tap to remember.
pub fn second_tap(last: Option<Tap>, row: (usize, usize), now: std::time::Instant, window: std::time::Duration, gesture: bool) -> (bool, Tap) {
    let recent = last.filter(|(r, t, _)| *r == row && now.duration_since(*t) <= window);
    let taken = recent.is_some_and(|(_, _, taken)| taken);
    let double = if gesture { !taken } else { recent.is_some() && !taken };
    (double, (row, now, double || (gesture && taken)))
}

/// The folder ranks to sort `rows` matches by `key`: the ones given, or (by folder, for many
/// matches) built now and put in `built` to keep. Few matches don't need them.
pub fn folder_ranks_if(tree: &sprawl_core::Tree, by_folder: bool, rows: usize, given: Option<Arc<Vec<u32>>>, built: &mut Option<Arc<Vec<u32>>>) -> Option<Arc<Vec<u32>>> {
    if !by_folder || given.is_some() || rows <= SORT_HERE {
        return given;
    }
    let r = Arc::new(sprawl_core::search::folder_ranks(tree));
    *built = Some(r.clone());
    Some(r)
}

#[derive(Default)]
pub struct Changes((u64, std::collections::HashSet<usize>));

impl Changes {
    /// The watcher saw a change at node `n` (the nearest part of the tree that still exists).
    pub fn changed(&mut self, gen: u64, n: usize) {
        if self.0.0 != gen {
            self.0 = (gen, Default::default());
        }
        if self.0.1.len() < 100_000 {
            self.0.1.insert(n);
        }
    }

    /// Node `n`, or the folder it is in, changed since the scan.
    pub fn is_changed(&self, gen: u64, n: usize, parent: Option<usize>) -> bool {
        self.0.0 == gen && (self.0.1.contains(&n) || parent.is_some_and(|p| self.0.1.contains(&p)))
    }
}

/// The keyboard's row counts as picked when nothing else is picked, or when it is one of the
/// picks: Ctrl+click on a picked row takes it out, and it stays the keyboard's row without
/// being picked any more.
pub fn picked_selected(marked: &std::collections::BTreeSet<usize>, selected: Option<usize>) -> Option<usize> {
    selected.filter(|s| marked.is_empty() || marked.contains(s))
}

/// The scan's rows that are picked (`marked` and `selected`), in the order shown. A row from
/// another drive or a saved scan is never one of them, whatever its number.
pub fn picked_in_order(rows: &[(usize, usize)], marked: &std::collections::BTreeSet<usize>, selected: Option<usize>) -> Vec<usize> {
    let selected = picked_selected(marked, selected);
    let mut seen = std::collections::BTreeSet::new();
    rows.iter().filter(|r| r.1 == 0 && (marked.contains(&r.0) || selected == Some(r.0)) && seen.insert(r.0)).map(|r| r.0).collect()
}

/// Each of `paths` as Show in Explorer takes it: itself when `exists`, else its nearest folder that
/// does (each folder once). Also how many were mapped to a folder, and how many have none.
pub fn nearest_existing(paths: &[std::path::PathBuf], exists: impl Fn(&std::path::Path) -> bool) -> (Vec<std::path::PathBuf>, usize, usize) {
    let (mut out, mut seen, mut gone, mut nowhere) = (Vec::new(), std::collections::HashSet::new(), 0, 0);
    for p in paths {
        match nearest_existing_path(p, &exists) {
            Some(a) => {
                gone += usize::from(a != p);
                if seen.insert(a.to_path_buf()) {
                    out.push(a.to_path_buf());
                }
            }
            None => nowhere += 1,
        }
    }
    (out, gone, nowhere)
}

/// The path itself, or its nearest existing ancestor.
pub fn nearest_existing_path(path: &std::path::Path, mut exists: impl FnMut(&std::path::Path) -> bool) -> Option<&std::path::Path> {
    path.ancestors().find(|candidate| exists(candidate))
}

/// What Show in Explorer says when some of the `total` results were gone.
pub fn gone_note(total: usize, gone: usize, nowhere: usize) -> String {
    match (total, gone, nowhere) {
        (1, 1, _) => "That is gone now; its nearest folder is open.".into(),
        (1, _, _) => "That path is gone.".into(),
        (_, g, 0) => opened(g),
        (_, 0, n) => none_open(n),
        (_, g, n) => format!("{} {}", opened(g), none_open(n)),
    }
}

/// [`gone_note`]'s part for the `g` gone whose nearest folder was opened.
fn opened(g: usize) -> String {
    if g == 1 { "1 is gone now; its nearest folder is open.".into() } else { format!("{g} are gone now; their nearest folders are open.") }
}

/// [`gone_note`]'s part for the `n` gone with no folder left to open.
fn none_open(n: usize) -> String {
    format!("{} {} gone.", crate::format::plural(n as u64, "path"), if n == 1 { "is" } else { "are" })
}

/// What Search's menu and Delete act on in the scan: [`picked_in_order`], then the map's `tile`
/// when it is the selected node and not a row already.
pub fn scan_targets(rows: &[(usize, usize)], marked: &std::collections::BTreeSet<usize>, selected: Option<usize>, tile: Option<usize>) -> Vec<usize> {
    let mut v = picked_in_order(rows, marked, selected);
    if let Some(t) = tile.filter(|&t| selected == Some(t) && !v.contains(&t)) {
        v.push(t);
    }
    v
}

/// A picked node (in `marked`) that is not among `targets`. A stale `selected` that is not a
/// target is simply not deleted, so it does not count. Linear in the picks.
pub fn picks_hidden(targets: &[usize], marked: &std::collections::BTreeSet<usize>) -> bool {
    let set: std::collections::HashSet<usize> = targets.iter().copied().collect();
    marked.iter().any(|n| !set.contains(n))
}

/// Drop picked scan nodes that are no longer shown.
pub fn prune_marked(rows: &[(usize, usize)], marked: &mut std::collections::BTreeSet<usize>) {
    let shown: std::collections::HashSet<usize> = rows.iter().filter(|r| r.1 == 0).map(|r| r.0).collect();
    marked.retain(|n| shown.contains(n));
}

/// The hint line when nothing is wrong.
const TIP: &str = "Enter goes to the results: Enter there opens, Ctrl+Enter shows it in the tree, Esc comes back here.   ? lists everything the box understands.";

/// The Filter chip's words, from the Filter box (`typed`): what it holds is applied, or is a
/// moment from being applied; a cleared box means the filtered view is about to go.
pub fn filter_chip(typed: &str) -> Option<String> {
    let f = typed.trim();
    (!f.is_empty()).then(|| format!("Filter: {f}   \u{2715}"))
}

#[test]
fn the_filter_chip_follows_the_filter_box() {
    assert_eq!(filter_chip("*.log").as_deref(), Some("Filter: *.log   \u{2715}"));
    assert_eq!(filter_chip(""), None, "cleared: the view is about to go");
    assert_eq!(filter_chip("  "), None);
}

/// The Search hint and whether it describes a query error.
pub fn search_hint(reads: &Reads) -> (String, bool) {
    let q = Query::parse(&reads.plain);
    let mut errors: Vec<String> = q.errors().to_vec();
    if let Some(e) = &reads.error {
        errors.push(e.clone());
    }
    // dupe: is a name match, and Delete sits beside the list it makes (Astra R07)
    let names_only = Query::words(&reads.plain).iter().any(|w| w.key == sprawl_core::query::WordKey::Dupe && !w.not);
    let hint = if errors.is_empty() && names_only {
        "Same name: the names match (any case); contents are not compared, so these may not be copies.".to_string()
    } else if errors.is_empty() {
        TIP.to_string()
    } else {
        let n = errors.len();
        format!("{} {}: {}", if n == 1 { "This word" } else { "These words" }, "can't be understood, so nothing is searched", errors.join("   ·   "))
    };
    (hint, !errors.is_empty())
}

/// Keep a history of searches (on unless switched off).
pub fn search_keeps_history(settings: &crate::settings::Settings) -> bool {
    settings.bool("searchHistory") != Some(false)
}

/// A search was used: record it among the recent ones, if enabled and understood.
pub fn search_note(keep_on: bool, reads: &Reads, query: &str, history: &mut Option<History>) -> bool {
    if !keep_on || !Query::parse(&reads.plain).errors().is_empty() || reads.error.is_some() {
        return false;
    }
    let h = history.get_or_insert_with(history_load);
    if h.note(query) {
        history_save(h);
        return true;
    }
    false
}

/// Clear recent searches while keeping pinned ones.
pub fn clear_recent_searches(history: &mut Option<History>) -> bool {
    if crate::settings::read_only() { return false; }
    let h = history.get_or_insert_with(history_load);
    h.recent.clear();
    history_save(h);
    true
}

/// The saved and recent searches to show, with the current pin and menu shape.
pub fn saved_searches(h: &History, query: &str, keep_on: bool) -> (History, String, bool, String) {
    let mut h = h.clone();
    if !keep_on { h.recent.clear(); }
    let q = query.trim().to_string();
    let pinned = h.is_pinned(&q);
    let shape = format!("{}|{}|{}|{keep_on}", h.to_text(), q.is_empty(), pinned);
    (h, q, pinned, shape)
}

#[cfg(test)]
mod filter_tests {
    use super::filter_word;

    #[test]
    fn a_group_is_not_a_filter() {
        // the group's halves must not be cut into a pattern
        assert!(filter_word("<report 2024>|draft").is_err());
        assert!(filter_word("<a <b c> d>|e").is_err());
        // a pattern on its own still goes
        assert_eq!(filter_word("*.iso").unwrap(), "*.iso");
        assert_eq!(filter_word("*.log|*.tmp").unwrap(), "*.log|*.tmp");
        // a bare size is still a size, not a group
        assert!(filter_word(">1gb").is_err());
        assert!(filter_word("<10mb").is_err());
        assert!(filter_word("report 2024").is_err());
        assert!(filter_word("folder:cache").is_err());
        assert!(filter_word("").is_err());
    }

    /// Astra R01a: nothing of the search is dropped on the way to the filter. Before, `*.iso
    /// size:>1gb !archive` became `*.iso`.
    #[test]
    fn nothing_is_left_out_on_the_way() {
        for q in ["*.iso size:>1gb !archive", "*.iso >1gb", "*.log !old", "ext:iso", "*.iso ext:iso", "case:Setup", "regex:^a", "dupe:", "*.tmp dupe:", "folder:cache *.log"] {
            let e = filter_word(q).unwrap_err();
            assert!(e.contains("A filter can't hold") || e.contains("Only names"), "{q}: {e}");
        }
        // the refusal names what can't go
        assert!(filter_word("*.iso size:>1gb !archive").unwrap_err().contains("size:>1gb !archive"));
        // quotes are a search's own
        assert!(filter_word("\"setup\"").unwrap_err().contains("quotes"));
        assert!(filter_word("\"setup.exe\"|*.msi").is_err());
        // review: an alternative that is a "not" or a size is refused too
        for q in ["*.log|!*.old", "*.log;!*.old", "*.iso|>1gb", "a|<10mb"] {
            assert!(filter_word(q).is_err(), "{q}");
        }
        assert!(filter_word("*.log|!*.old").unwrap_err().contains("*.log|!*.old"));
        // what goes, goes whole
        assert_eq!(filter_word("setup*").unwrap(), "setup*");
        assert_eq!(filter_word("  *.iso  ").unwrap(), "*.iso");
    }
}

#[cfg(test)]
mod col_tests {
    use super::{hidden_from, hidden_to, sort_for_hidden};

    /// Hiding the column the list is sorted by moves the sort to Name; any other hidden column
    /// leaves it.
    #[test]
    fn a_sort_never_stays_on_a_hidden_column() {
        assert_eq!(sort_for_hidden((1, true), 0b00010), (0, false), "Size hidden");
        assert_eq!(sort_for_hidden((4, false), 0b10000), (0, false), "Folder hidden");
        assert_eq!(sort_for_hidden((1, true), 0b10100), (1, true), "another column hidden");
        assert_eq!(sort_for_hidden((0, true), 0b11110), (0, true), "Name is never hidden");
        assert_eq!(sort_for_hidden((9, true), 0b11111), (9, true), "no such column: untouched");
    }

    #[test]
    fn the_hidden_columns_are_remembered_as_words() {
        assert_eq!(hidden_from(""), 0);
        assert_eq!(hidden_from("alloc,folder"), 0b10100);
        assert_eq!(hidden_to(0b10100), "alloc,folder");
        // Name can't be hidden, unknown words and spaces don't matter
        assert_eq!(hidden_from("name, size ,nonsense"), 0b10);
        assert_eq!(hidden_to(0b00001), "");
        for mask in 0..32u8 {
            assert_eq!(hidden_from(&hidden_to(mask)), mask & !1, "{mask:05b}");
        }
    }
}

#[cfg(test)]
mod tap_tests {
    use super::second_tap;
    use std::time::{Duration, Instant};

    #[test]
    fn two_taps_on_a_row_are_one_double_click() {
        let w = Duration::from_millis(500);
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        // WinUI lost the gesture: two plain taps
        let (d, last) = second_tap(None, (3, 0), t0, w, false);
        assert!(!d);
        let (d, last) = second_tap(Some(last), (3, 0), ms(200), w, false);
        assert!(d);
        // a third tap starts over, not a second double-click
        let (d, _) = second_tap(Some(last), (3, 0), ms(300), w, false);
        assert!(!d);
        // WinUI's own double-tap after one tap: once
        let (_, last) = second_tap(None, (3, 0), t0, w, false);
        let (d, last) = second_tap(Some(last), (3, 0), ms(200), w, true);
        assert!(d);
        let (d, _) = second_tap(Some(last), (3, 0), ms(210), w, true);
        assert!(!d, "the same double-click is not taken twice");
        // another row, or too slow: not a double-click
        let (_, last) = second_tap(None, (3, 0), t0, w, false);
        assert!(!second_tap(Some(last), (4, 0), ms(100), w, false).0);
        assert!(!second_tap(Some(last), (3, 0), ms(900), w, false).0);
    }
}

#[cfg(test)]
mod picked_tests {
    use super::{picked_in_order, picks_hidden, scan_targets};

    #[test]
    fn ctrl_click_out_of_the_picks_leaves_the_row_out() {
        let rows = [(1, 0), (2, 0), (3, 0)];
        let m = |v: &[usize]| v.iter().copied().collect::<std::collections::BTreeSet<_>>();
        // A, B, C picked; Ctrl+click C took it out of `marked` but it is still `selected`
        assert_eq!(picked_in_order(&rows, &m(&[1, 2]), Some(3)), [1, 2]);
        assert_eq!(scan_targets(&rows, &m(&[1, 2]), Some(3), None), [1, 2]);
        // a plain click's row is the pick while nothing else is
        assert_eq!(picked_in_order(&rows, &m(&[]), Some(3)), [3]);
    }

    #[test]
    fn file_view_picks_are_only_the_files_listed() {
        // File View's rows are files; a folder left selected in Tree View (node 7) is not one
        let rows = [(1, 0), (2, 0)];
        let m = |v: &[usize]| v.iter().copied().collect::<std::collections::BTreeSet<_>>();
        // Ctrl+click on two files: the folder is not folded in
        assert_eq!(scan_targets(&rows, &m(&[1, 2]), Some(7), None), [1, 2]);
        assert!(scan_targets(&rows, &m(&[]), Some(7), None).is_empty());
        assert!(!picks_hidden(&[1, 2], &m(&[1, 2])));
        assert!(picks_hidden(&[1, 2], &m(&[1, 2, 7])), "a pick that is not a row refuses");
    }

    #[test]
    fn a_gone_result_shows_its_nearest_folder_and_says_so() {
        use super::{gone_note, nearest_existing};
        use std::path::{Path, PathBuf};
        let there = |p: &Path| p == Path::new(r"D:\a") || p == Path::new(r"D:\a\x.txt") || p == Path::new(r"D:\");
        let ps: Vec<PathBuf> = [r"D:\a\x.txt", r"D:\a\old\y.txt", r"D:\a\old\z.txt", r"Q:\no\w.txt"].iter().map(PathBuf::from).collect();
        let (out, gone, nowhere) = nearest_existing(&ps, there);
        assert_eq!(out, [PathBuf::from(r"D:\a\x.txt"), PathBuf::from(r"D:\a")]);
        assert_eq!((gone, nowhere), (2, 1));
        assert_eq!(gone_note(1, 1, 0), "That is gone now; its nearest folder is open.");
        assert_eq!(gone_note(1, 0, 1), "That path is gone.");
        assert!(gone_note(4, 2, 1).contains("2 are gone"));
        // one of several is said in the singular
        assert_eq!(gone_note(2, 1, 0), "1 is gone now; its nearest folder is open.");
        assert_eq!(gone_note(2, 0, 1), "1 path is gone.");
        assert_eq!(gone_note(2, 1, 1), "1 is gone now; its nearest folder is open. 1 path is gone.");
        assert_eq!(gone_note(5, 2, 3), "2 are gone now; their nearest folders are open. 3 paths are gone.");
    }

    #[test]
    fn delete_and_the_menu_share_one_set_of_targets() {
        let rows = [(9, 0), (5, 1), (5, 0), (2, 0)];
        let m = |v: &[usize]| v.iter().copied().collect::<std::collections::BTreeSet<_>>();
        // a node that is not a row (a parent folder after a rescan, a folder picked in Tree View)
        let t = scan_targets(&rows, &m(&[]), Some(77), None);
        assert!(t.is_empty());
        // ... nor does a stale selected node hide or join real picks (Ctrl+click after ROOT)
        let t = scan_targets(&rows, &m(&[9, 2]), Some(0), None);
        assert_eq!(t, [9, 2]);
        assert!(!picks_hidden(&t, &m(&[9, 2])), "a stale selected is not a target and not refused");
        assert!(picks_hidden(&t, &m(&[9, 2, 0])), "a non-row in marked still refuses");
        // a row picked earlier that the new list does not show
        let t = scan_targets(&rows, &m(&[2, 40]), Some(2), None);
        assert_eq!(t, [2]);
        assert!(picks_hidden(&t, &m(&[2, 40])));
        // everything picked is listed: nothing hidden
        let t = scan_targets(&rows, &m(&[9, 2]), Some(2), None);
        assert!(!picks_hidden(&t, &m(&[9, 2])));
        // the map's tile is a target while it is the selected node, and only then
        assert_eq!(scan_targets(&rows, &m(&[]), Some(77), Some(77)), [77]);
        assert!(!picks_hidden(&[77], &m(&[])));
        assert!(scan_targets(&rows, &m(&[]), Some(5), Some(77)).len() == 1, "the tile is stale once something else is selected");
        assert_eq!(scan_targets(&rows, &m(&[]), Some(5), Some(5)), [5]);
    }

    #[test]
    fn only_the_scans_rows_in_the_order_shown() {
        // node 5 of the scan and item 5 of another drive (place 0) are different things
        let rows = [(9, 0), (5, 1), (5, 0), (2, 0), (7, 2)];
        let marked = [2, 5, 7, 9].into_iter().collect();
        assert_eq!(picked_in_order(&rows, &marked, Some(9)), [9, 5, 2]);
        assert_eq!(picked_in_order(&rows, &Default::default(), Some(7)), Vec::<usize>::new(), "7 is only another drive's row");
        assert_eq!(picked_in_order(&rows, &Default::default(), None), Vec::<usize>::new());
    }
}

#[cfg(test)]
mod menu_tests {
    use super::{can_copy, can_open, index_built, item_applies, MAX_COPY, MAX_OPEN, SCAN_ONLY};

    /// final-1: a names index for an older tree is dropped, but a search waiting on it is run
    /// again (which builds one for the tree on screen) instead of waiting for ever.
    #[test]
    fn a_stale_index_still_reruns_the_waiting_search() {
        assert_eq!(index_built(5, 5, true), (true, true));
        assert_eq!(index_built(5, 5, false), (true, false));
        assert_eq!(index_built(4, 6, true), (false, true), "the waiting search starts a build for the tree on screen");
        assert_eq!(index_built(4, 6, false), (false, false));
    }

    /// final-4: Ctrl+C and Copy Path go up to their limit, counted before any path is built.
    #[test]
    fn copying_goes_up_to_the_limit_and_no_further() {
        assert!(can_copy(0) && can_copy(1) && can_copy(MAX_COPY));
        assert!(!can_copy(MAX_COPY + 1));
        assert!(!can_copy(3_400_000));
    }

    /// Open starts a program or an Explorer window for each result, so only up to the limit at
    /// once; one more is refused.
    #[test]
    fn open_goes_up_to_the_limit_and_no_further() {
        assert!(can_open(0) && can_open(1) && can_open(MAX_OPEN));
        assert!(!can_open(MAX_OPEN + 1));
        assert!(!can_open(MAX_OPEN * 2));
    }

    /// The items that go by path stay on for a row from another drive or a saved scan; the ones
    /// that need the scan on screen are off there, and every one of them says why.
    #[test]
    fn what_the_row_menu_can_do_with_another_drives_row() {
        for &(name, on, off) in SCAN_ONLY {
            assert!(item_applies(name, true), "{name}");
            assert!(!item_applies(name, false), "{name}");
            assert!(!on.is_empty() && !off.is_empty(), "{name}");
        }
        for name in ["cOpen", "cExplore", "cCmd", "cCopyPath", "cDelete", "cDeleteForever", "cShell", "cScan"] {
            assert!(item_applies(name, true), "{name}");
            assert!(item_applies(name, false), "{name}");
        }
        assert!(!item_applies("cOverwrite", true) && !item_applies("cOverwrite", false), "Search offers no overwrite");
    }
}
