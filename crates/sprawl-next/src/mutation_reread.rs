//! Bounded rereads after a command changes paths displayed by Sprawl.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use sprawl_core::{Tree, ROOT};
use sprawl_shell::{drives, manual_delete, search_places, shellmenu};

use crate::{find::Place, row_action::RowPath, Msg, Next};
use mdshared_ui::host::Cx;

pub(crate) const TIMER: &str = "mutation-rereads";
const FIRST: Duration = Duration::from_millis(1500);
const AGAIN: Duration = Duration::from_secs(8);
const POLL: Duration = Duration::from_millis(150);

const READING: &str = "Reading the changed part of the scan again...";
const WAIT: &str = "Sprawl is reading the changed part of the scan. Try again when it finishes.";
const STALE_SCAN: &str = "Scan results may be out of date. Scan again before changing files from these results.";
const STALE_SEARCH: &str = "Some Search results may be out of date. Refresh the drive's results or scan the folder before changing files.";

#[derive(Default)]
pub(crate) struct Rereads {
    queued: Vec<Work>,
    running: Option<(Work, Receiver<Vec<Read>>)>,
    stale_scan: bool,
    pub(crate) updating_filter: bool,
    changed_areas: BTreeMap<String, Instant>,
}

struct Work {
    scan: u64,
    targets: Vec<RowPath>,
    due: Instant,
    again: bool,
}

struct Round {
    scan: u64,
    results: Vec<(PathBuf, Read)>,
    last: bool,
}

enum Read {
    Present(Tree),
    Gone,
    Unknown,
}

impl Rereads {
    fn busy(&self) -> bool {
        self.running.is_some() || !self.queued.is_empty()
    }

    fn enqueue(&mut self, now: Instant, scan: u64, targets: Vec<RowPath>) {
        if !targets.is_empty() {
            self.queued.push(Work { scan, targets, due: now + FIRST, again: true });
        }
    }

    /// A replacement scan supersedes the rereads. If that scan fails, the old view is stale.
    pub(crate) fn supersede(&mut self) {
        self.stale_scan |= self.busy();
        self.queued.clear();
        self.running = None;
    }

    pub(crate) fn scan_replaced(&mut self, roots: &[String], began: Instant) {
        self.supersede();
        self.updating_filter = false;
        self.stale_scan = roots.iter().any(|root| self.overlaps_change(root, Some(began)));
    }

    fn mark_changed(&mut self, paths: &[PathBuf], when: Instant) {
        for path in paths {
            let time = self.changed_areas.entry(search_places::norm(path)).or_insert(when);
            *time = (*time).max(when);
        }
    }

    fn overlaps_change(&self, root: &str, read_since: Option<Instant>) -> bool {
        self.changed_areas.iter().any(|(area, when)| {
            read_since.is_none_or(|started| started <= *when)
                && (search_places::within(area, root) || search_places::within(root, area))
        })
    }

    fn stale_place(&self, place: &Place) -> bool {
        let read_since = place.read_since.filter(|_| place.saved.is_none() && place.errors == 0);
        !place.scan && self.overlaps_change(&search_places::norm(&place.root), read_since)
    }

    pub(crate) fn refusal<'a>(&self, on_scan: bool, places: impl IntoIterator<Item = &'a Place>) -> Option<&'static str> {
        if on_scan && (self.busy() || self.updating_filter) {
            Some(WAIT)
        } else if on_scan && self.stale_scan {
            Some(STALE_SCAN)
        } else if places.into_iter().any(|place| self.stale_place(place)) {
            Some(STALE_SEARCH)
        } else {
            None
        }
    }

    pub(crate) fn note<'a>(&self, places: impl IntoIterator<Item = &'a Place>) -> Option<&'static str> {
        if self.busy() || self.updating_filter { Some(READING) } else { self.refusal(true, places) }
    }

    fn next_wake(&self, now: Instant) -> Option<Instant> {
        if self.running.is_some() { Some(now + POLL) } else { self.queued.iter().map(|work| work.due).min() }
    }

    fn start_due(&mut self, now: Instant) {
        if self.running.is_some() {
            return;
        }
        let Some((idx, _)) = self.queued.iter().enumerate().min_by_key(|(_, work)| work.due).filter(|(_, work)| work.due <= now) else { return };
        let work = self.queued.remove(idx);
        let (tx, rx) = mpsc::channel();
        let targets = work.targets.clone();
        // One round at a time, so a slower observation cannot undo a later one.
        let _ = std::thread::Builder::new().spawn(move || {
            let reads = targets.iter().map(|row| read_verified(row, drives::volume_stamp, read_now)).collect();
            let _ = tx.send(reads);
        });
        self.running = Some((work, rx));
    }

    fn take_ready(&mut self, now: Instant) -> Option<Round> {
        let (_, rx) = self.running.as_ref()?;
        let answer = match rx.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => None,
            Ok(reads) => Some(reads),
        };
        let (mut work, _) = self.running.take().unwrap();
        let paths = work.targets.iter().map(|row| row.named_path().to_path_buf());
        let results = match answer {
            Some(reads) => paths.zip(reads).collect(),
            None => paths.map(|path| (path, Read::Unknown)).collect(),
        };
        let round = Round { scan: work.scan, results, last: !work.again };
        if work.again {
            work.again = false;
            work.due = now + AGAIN;
            self.queued.push(work);
        }
        Some(round)
    }
}

fn read_verified(row: &RowPath, mut stamp: impl FnMut(&Path) -> Option<drives::VolumeStamp>, read: impl FnOnce(&Path) -> Read) -> Read {
    if row.verify(&mut stamp).is_err() {
        return Read::Unknown;
    }
    let result = read(row.named_path());
    if row.verify(stamp).is_err() { Read::Unknown } else { result }
}

fn read_now(path: &Path) -> Read {
    match manual_delete::read_now(path) {
        Some(Some(tree)) if tree.errors == 0 => Read::Present(tree),
        Some(None) => Read::Gone,
        _ => Read::Unknown,
    }
}

/// The row's containing branch, bounded by its own live scan root (including combined scans).
/// A bounded read at the root cannot discover a sibling created by a shell extension.
fn shell_target(tree: &Tree, path: &Path) -> Option<(PathBuf, bool)> {
    let mut node = sprawl_advisor::find_path(tree, path)?;
    if tree.path_of(node) != path {
        return None;
    }
    let mut root = ROOT;
    if tree.root_path == Path::new(sprawl_core::MULTIPLE) {
        while let Some(parent) = tree.nodes[node].parent {
            if parent == ROOT {
                root = node;
                break;
            }
            node = parent;
        }
    }
    let target = shellmenu::rescan_target(path, &tree.path_of(root));
    let bounded = target == path;
    Some((target, bounded))
}

impl Next {
    pub(super) fn reread_after_shell_verb(&mut self, cx: &mut Cx<'_, Msg>, row: &RowPath, on_scan: bool, verb: &str) {
        let path = row.named_path();
        let area = path.parent().filter(|p| p.is_absolute()).unwrap_or(path);
        let mut targets = Vec::new();
        let mut uncertain = false;
        if on_scan {
            match self.page.tree.as_ref().and_then(|tree| shell_target(tree, path)) {
                Some((target, bounded)) => {
                    targets.push(row.at(&target));
                    uncertain = bounded || ["", "cut", "move"].iter().any(|name| verb.eq_ignore_ascii_case(name));
                }
                None => uncertain = true,
            }
        }
        self.reread_after_mutation(cx, targets, &[area.to_path_buf()], uncertain);
    }

    /// Queue branch patches for this scan, and mark overlapping older Search indexes stale.
    /// Pass an empty target list for results from elsewhere. Use checked row origins for
    /// every branch, and set `uncertain` when the scan's coverage cannot show the outcome.
    pub(crate) fn reread_after_mutation(&mut self, cx: &mut Cx<'_, Msg>, targets: Vec<RowPath>, areas: &[PathBuf], uncertain: bool) {
        // A native shell menu can have kept this event open for some time.
        self.record_mutation(Instant::now(), targets, areas, uncertain);
        self.watch_mutation_rereads(cx);
    }

    fn record_mutation(&mut self, now: Instant, targets: Vec<RowPath>, areas: &[PathBuf], uncertain: bool) {
        let uncovered = targets.is_empty() && search_places::current_roots(self.page.tree.as_deref()).iter().any(|root| {
            areas.iter().map(|area| search_places::norm(area)).any(|area| search_places::within(&area, root) || search_places::within(root, &area))
        });
        self.page.rereads.stale_scan |= uncertain || uncovered;
        self.page.rereads.mark_changed(areas, now);
        self.page.rereads.enqueue(now, self.page.scan_id, targets);
        self.page.touch();
    }

    fn watch_mutation_rereads(&self, cx: &mut Cx<'_, Msg>) {
        if let Some(due) = self.page.rereads.next_wake(cx.now()) {
            cx.timer_at(TIMER, due);
        }
    }

    pub(super) fn poll_mutation_rereads(&mut self, cx: &mut Cx<'_, Msg>) {
        if self.page.rereads.busy() && self.file_op_refusal(crate::advisor_page::WHY_MENU_BUSY).is_some() {
            self.page.rereads.supersede();
            self.clear_mutation_wait_note();
            self.page.touch();
            return;
        }
        let now = cx.now();
        if let Some(round) = self.page.rereads.take_ready(now) {
            self.apply_mutation_round(round);
        }
        self.page.rereads.start_due(now);
        self.clear_mutation_wait_note();
        self.watch_mutation_rereads(cx);
    }

    pub(super) fn clear_mutation_wait_note(&mut self) {
        if self.page.said.as_deref() == Some(WAIT) && self.page.rereads.refusal(true, []) != Some(WAIT) {
            self.page.said = None;
        }
    }

    fn apply_mutation_round(&mut self, round: Round) {
        if round.scan != self.page.scan_id {
            return;
        }
        let Some(tree) = self.page.tree.as_ref() else { return };
        let mut patches = Vec::new();
        for (path, result) in round.results {
            let existing = sprawl_advisor::find_path(tree, &path);
            if existing.is_some_and(|n| tree.path_of(n) != path) {
                self.page.rereads.stale_scan |= round.last;
                continue;
            }
            match (existing, result) {
                (Some(_), Read::Present(sub)) => patches.push((path, Some(sub))),
                (Some(n), Read::Gone) if n != ROOT => patches.push((path, None)),
                (None, Read::Gone) => {} // An earlier round may already have removed it.
                _ => self.page.rereads.stale_scan |= round.last,
            }
        }
        if !patches.is_empty() {
            self.apply_rescans(&patches);
            self.page.rereads.updating_filter = self.page.filtering.is_some();
        }
        self.page.touch();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{find, header::Scanned, listing::tests::tree_of, Poster};
    use std::sync::Arc;

    fn next_round(rereads: &mut Rereads, now: Instant) -> Round {
        rereads.start_due(now);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(round) = rereads.take_ready(now) {
                return round;
            }
            assert!(Instant::now() < deadline, "reread timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn both_rounds_refresh_the_scan_totals_and_search_after_a_rename_and_delayed_delete() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-menu-reread").unwrap();
        let folder = dir.path().join("folder");
        let old = folder.join("old.bin");
        let new = folder.join("new.bin");
        let keep = dir.path().join("keep");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&old, b"old").unwrap();
        std::fs::write(&keep, b"keep").unwrap();
        let (mut n, jobs) = crate::tests::dispatching();
        n.saves = false;
        let (post, messages) = mpsc::channel();
        n.post = Some(Poster::Test(post));
        let tree = Arc::new(sprawl_core::scan_std(dir.path(), |_| {}).unwrap());
        n.page.header.scanned = Some(Scanned::of(&tree, dir.path().to_path_buf(), 0.0));
        n.page.places.push(Arc::new(find::of_scan(tree.clone())));
        n.page.tree = Some(tree);
        n.set_launch_query(Some("ext:bin"));
        n.search();
        assert!(crate::tests::answer(&mut n, &jobs));
        assert!(n.page.actionable());

        let (target, bounded) = shell_target(n.page.tree.as_ref().unwrap(), &old).unwrap();
        assert_eq!((target.as_path(), bounded), (folder.as_path(), false));
        std::fs::rename(&old, &new).unwrap();
        std::fs::write(&new, b"renamed").unwrap();
        let tick = Instant::now();
        n.record_mutation(tick, vec![RowPath::new(target, drives::volume_stamp(&old))], &[folder], false);
        n.page.rereads.start_due(tick + FIRST - Duration::from_millis(1));
        assert!(n.page.rereads.running.is_none());
        assert_eq!(n.page.rereads.refusal(true, []), Some(WAIT));

        for (time, last, name, bytes) in [(tick + FIRST, false, Some(&new), 11), (tick + FIRST + AGAIN, true, None, 4)] {
            let round = next_round(&mut n.page.rereads, time);
            assert_eq!(round.last, last);
            n.apply_mutation_round(round);
            let tree = n.page.tree.as_ref().unwrap();
            assert!(sprawl_advisor::find_path(tree, &old).is_none());
            assert_eq!(sprawl_advisor::find_path(tree, &new).is_some(), name.is_some());
            assert_eq!(n.page.header.scanned.as_ref().unwrap().bytes, bytes);
            assert!(!n.page.actionable(), "old Search answer invalidated during reindexing");
            let Msg::ScanPlace(seq, place) = messages.recv_timeout(Duration::from_secs(10)).unwrap() else { panic!("scan index") };
            n.take_scan_place(false, seq, place);
            assert!(crate::tests::answer(&mut n, &jobs));
            assert_eq!(n.page.paths_of(&n.page.hits.rows, 10), name.into_iter().cloned().collect::<Vec<_>>());
            if !last {
                assert_eq!(n.page.rereads.next_wake(time), Some(time + AGAIN));
                assert_eq!(n.page.rereads.refusal(true, []), Some(WAIT));
                std::fs::remove_file(&new).unwrap();
            }
        }
        assert_eq!(n.page.rereads.refusal(true, []), None);
        assert_eq!(n.page.rereads.next_wake(tick), None);
    }

    #[test]
    fn replacement_and_unreadable_results_keep_the_old_view_safe() {
        let (mut n, _) = crate::tests::dispatching();
        let tree = Arc::new(tree_of(&[("a.bin", 0, 8, false)]));
        let file = tree.path_of(1);
        n.page.tree = Some(tree.clone());
        n.page.scan_id = 4;
        let now = Instant::now();
        n.page.rereads.enqueue(now, 4, vec![RowPath::new(file.clone(), None)]);
        n.page.rereads.supersede();
        assert_eq!(n.page.rereads.note([]), Some(STALE_SCAN));
        assert_eq!(n.page.rereads.next_wake(now), None);

        n.page.scan_id = 5;
        n.page.rereads.scan_replaced(&[], now);
        n.apply_mutation_round(Round { scan: 4, results: vec![(file.clone(), Read::Gone)], last: true });
        assert!(Arc::ptr_eq(n.page.tree.as_ref().unwrap(), &tree));
        assert_eq!(n.page.rereads.refusal(true, []), None);
        n.apply_mutation_round(Round { scan: 5, results: vec![(file.clone(), Read::Unknown)], last: false });
        assert_eq!(n.page.rereads.refusal(true, []), None, "a failed first read can recover");
        n.apply_mutation_round(Round { scan: 5, results: vec![(file, Read::Unknown)], last: true });
        assert_eq!(n.page.rereads.refusal(true, []), Some(STALE_SCAN));
        assert!(Arc::ptr_eq(n.page.tree.as_ref().unwrap(), &tree));
    }

    #[test]
    fn patches_rebuild_the_filter_before_checked_mutations_are_available() {
        let (mut n, _) = crate::tests::dispatching();
        let tree = Arc::new(tree_of(&[("folder", 0, 0, true), ("old.bin", 1, 8, false), ("keep.txt", 0, 3, false)]));
        let folder = tree.path_of(1);
        let old = tree.path_of(2);
        let pattern = "*.bin";
        n.page.filter.field_mut().set_text(pattern);
        n.page.filtered = Some((pattern.into(), Arc::new(sprawl_core::filter_tree(&tree, pattern))));
        n.page.tree = Some(tree);
        assert!(sprawl_advisor::find_path(n.page.shown_tree().unwrap(), &old).is_some());

        let mut replacement = tree_of(&[("new.bin", 0, 4, false)]);
        replacement.root_path = folder.clone();
        n.apply_mutation_round(Round { scan: n.page.scan_id, results: vec![(folder.clone(), Read::Present(replacement))], last: true });
        assert_eq!(n.page.rereads.refusal(true, []), Some(WAIT));
        let base = n.page.tree.clone().unwrap();
        n.filtered(pattern.into(), base.clone(), sprawl_core::filter_tree(&base, pattern));

        assert_eq!(n.page.rereads.refusal(true, []), None);
        let shown = n.page.shown_tree().unwrap();
        assert!(sprawl_advisor::find_path(shown, &old).is_none());
        assert!(sprawl_advisor::find_path(shown, &folder.join("new.bin")).is_some());
        assert_eq!(shown.nodes[ROOT].size, 4);
        assert_eq!(base.nodes[ROOT].size, 7);
    }

    #[test]
    fn bounded_shell_scope_and_other_places_require_a_fresh_read() {
        let (mut n, _) = crate::tests::dispatching();
        let tree = Arc::new(tree_of(&[("a.bin", 0, 8, false)]));
        let file = tree.path_of(1);
        assert_eq!(shell_target(&tree, &file), Some((file, true)));
        n.page.tree = Some(tree.clone());
        let when = Instant::now();
        let area = tree.path_of(ROOT);
        n.record_mutation(when, Vec::new(), &[area], true);
        assert_eq!(n.page.rereads.refusal(true, []), Some(STALE_SCAN));

        let older = when - Duration::from_secs(1);
        let newer = when + Duration::from_secs(1);
        let mut place = find::of_scan(tree);
        place.scan = false;
        place.read_since = Some(older);
        assert_eq!(n.page.rereads.refusal(false, [&place]), Some(STALE_SEARCH));
        place.read_since = Some(newer);
        assert_eq!(n.page.rereads.refusal(false, [&place]), None);
        place.errors = 1;
        assert_eq!(n.page.rereads.refusal(false, [&place]), Some(STALE_SEARCH));
        place.errors = 0;
        place.saved = Some(std::time::SystemTime::now());
        assert_eq!(n.page.rereads.refusal(false, [&place]), Some(STALE_SEARCH));
        place.root = PathBuf::from(r"C:\fixture-neighbor");
        assert_eq!(n.page.rereads.refusal(false, [&place]), None);

        let roots = search_places::current_roots(n.page.tree.as_deref());
        n.page.rereads.scan_replaced(&roots, older);
        assert_eq!(n.page.rereads.refusal(true, []), Some(STALE_SCAN), "scan overlapped the verb");
        n.page.rereads.scan_replaced(&roots, newer);
        assert_eq!(n.page.rereads.refusal(true, []), None);
    }

    #[test]
    fn combined_scan_branches_stop_at_each_real_root() {
        let mut tree = tree_of(&[(r"D:\Data", 0, 0, true), ("direct.bin", 1, 4, false), ("folder", 1, 0, true), ("nested.bin", 3, 8, false)]);
        tree.root_path = PathBuf::from(sprawl_core::MULTIPLE);
        tree.nodes[ROOT].name = sprawl_core::MULTIPLE.into();
        assert_eq!(shell_target(&tree, &tree.path_of(2)), Some((tree.path_of(2), true)));
        assert_eq!(shell_target(&tree, &tree.path_of(4)), Some((tree.path_of(3), false)));
    }

    #[test]
    fn a_missing_branch_comes_off_the_tree_but_a_missing_root_is_stale() {
        let (mut n, _) = crate::tests::dispatching();
        let tree = Arc::new(tree_of(&[("a.bin", 0, 8, false)]));
        let root = tree.path_of(ROOT);
        let file = tree.path_of(1);
        n.page.tree = Some(tree);
        n.apply_mutation_round(Round { scan: 0, results: vec![(file.clone(), Read::Gone)], last: false });
        assert!(sprawl_advisor::find_path(n.page.tree.as_ref().unwrap(), &file).is_none());
        assert_eq!(n.page.tree.as_ref().unwrap().nodes[ROOT].size, 0);
        n.apply_mutation_round(Round { scan: 0, results: vec![(root, Read::Gone)], last: true });
        assert_eq!(n.page.rereads.refusal(true, []), Some(STALE_SCAN));
    }

    #[test]
    fn rereads_refuse_a_changed_volume_even_if_the_path_was_reported_gone() {
        let stamp = |serial| drives::VolumeStamp { root: r"D:\".into(), identity: Some((serial, "test".into())), network: None };
        let row = RowPath::new(r"D:\folder\old.bin".into(), Some(stamp(1)));
        assert!(matches!(read_verified(&row, |_| Some(stamp(2)), |_| panic!("wrong volume")), Read::Unknown));
        let mut stamps = [stamp(1), stamp(2)].into_iter();
        assert!(matches!(read_verified(&row, |_| stamps.next(), |_| Read::Gone), Read::Unknown));
        assert!(matches!(read_verified(&row, |_| Some(stamp(1)), |_| Read::Gone), Read::Gone));
    }
}
