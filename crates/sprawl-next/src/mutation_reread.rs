//! Bounded rereads after a command changes paths displayed by Sprawl.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Weak};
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
const APPROXIMATE: &str = "Scan totals are approximate after a folder reread. Scan again to refresh them.";
const APPROXIMATE_STALE: &str = "Scan results may be out of date and totals are approximate. Scan again before changing files.";

#[derive(Default)]
pub(crate) struct Rereads {
    queued: Vec<Work>,
    running: Option<(Work, Receiver<Vec<Read>>)>,
    fences: Vec<(Instant, Area)>,
    stale_scan: bool,
    approximate: bool,
    pub(crate) unpublished_patch: bool,
    changed_areas: BTreeMap<String, Instant>,
    /// Paths are needed only while startup reads may still deliver older results.
    completed_renames: BTreeMap<String, Instant>,
    startup_reads_pending: bool,
    /// Published indexes keep their stale status for the life of that index.
    renamed_indexes: Vec<Weak<sprawl_core::compact::CompactIndex>>,
    changed_anywhere: Option<Instant>,
    rename_note: Option<String>,
}

enum Area {
    Paths(Vec<String>),
    Anywhere,
}

impl Area {
    fn overlaps(&self, root: &str) -> bool {
        match self {
            Self::Paths(paths) => paths.iter().any(|path| overlaps(path, root)),
            Self::Anywhere => true,
        }
    }

    fn names(&self, path: &Path) -> bool {
        matches!(self, Self::Paths(paths) if paths.contains(&search_places::norm(path)))
    }
}

struct Work {
    scan: u64,
    targets: Vec<RowPath>,
    area: Area,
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
    pub(super) fn busy(&self) -> bool {
        !self.queued.is_empty() || self.running.is_some()
    }

    fn pending(&self) -> impl Iterator<Item = &Work> {
        self.queued.iter().chain(self.running.iter().map(|(work, _)| work))
    }

    fn enqueue(&mut self, now: Instant, scan: u64, targets: Vec<RowPath>, area: Area) {
        if !targets.is_empty() {
            self.queued.push(Work { scan, targets, area, due: now + FIRST, again: true });
        } else if !matches!(&area, Area::Paths(paths) if paths.is_empty()) {
            self.fences.push((now + FIRST + AGAIN, area));
        }
    }

    /// A replacement scan or cleanup supersedes the patches. Keep the pending areas fenced
    /// through the final round even if the scan that owned them has been replaced.
    pub(crate) fn supersede(&mut self, now: Instant) {
        self.stale_scan |= self.busy();
        // Dropping the receiver lets other drives proceed even if Windows is still inside
        // the old read. Its affected area keeps the rest of the observation window.
        let running = self.running.take().map(|(mut work, _)| {
            // An abandoned in-flight round supplied no final observation.
            work.again = true;
            work
        });
        self.fences.extend(self.queued.drain(..).chain(running).map(|work| {
            let last = work.due.max(now) + if work.again { AGAIN } else { Duration::ZERO };
            (last, work.area)
        }));
    }

    pub(crate) fn scan_replaced(&mut self, roots: &[String], began: Instant) {
        self.supersede(Instant::now());
        self.unpublished_patch = false;
        self.approximate = false;
        // Rename refuses while a scan runs. Only delayed shell effects can
        // overlap a replacement scan's read.
        self.stale_scan = roots.iter().any(|root| self.overlaps_change(root, Some(began)));
    }

    fn mark_changed(&mut self, area: &Area, when: Instant) {
        let Area::Paths(paths) = area else {
            self.changed_anywhere = self.changed_anywhere.max(Some(when));
            return;
        };
        for area in paths {
            let time = self.changed_areas.entry(area.clone()).or_insert(when);
            *time = (*time).max(when);
        }
    }

    fn overlaps_change(&self, root: &str, read_since: Option<Instant>) -> bool {
        let older = |when: Instant| read_since.is_none_or(|started| started <= when);
        self.changed_anywhere.is_some_and(older)
            || self.pending().any(|work| work.area.overlaps(root))
            || self.fences.iter().any(|(_, area)| area.overlaps(root))
            || self.changed_areas.iter().any(|(area, when)| older(*when) && overlaps(area, root))
    }

    fn stale_place(&self, place: &Place) -> bool {
        if place.scan { return false; }
        let root = search_places::norm(&place.root);
        // Unknown gaps can hide changes anywhere. When all gaps are located, the selection
        // check can reject just the rows they affect, even if an earlier change was in a gap.
        let read_since = place.read_since.filter(|_| place.saved.is_none()
            && place.errors == place.read_gaps.len() as u64
            && place.read_gaps.iter().all(|gap| search_places::within(gap, &root)));
        self.overlaps_change(&root, read_since) || self.index_was_renamed(place)
    }

    fn index_was_renamed(&self, place: &Place) -> bool {
        let index = Arc::as_ptr(&place.ix);
        self.renamed_indexes.iter().any(|old| old.as_ptr() == index)
    }

    pub(super) fn retire_rename_indexes(&mut self) {
        self.renamed_indexes.retain(|index| index.strong_count() != 0);
    }

    pub(super) fn startup_reads_started(&mut self) {
        self.startup_reads_pending = true;
    }

    pub(super) fn startup_reads_finished(&mut self) {
        self.startup_reads_pending = false;
        self.completed_renames.clear();
    }

    pub(super) fn read_precedes_rename(&self, place: &Place) -> bool {
        place.read_since.is_some_and(|started| {
            let root = search_places::norm(&place.root);
            self.completed_renames.iter().any(|(path, changed)| started <= *changed && overlaps(path, &root))
        })
    }

    pub(crate) fn scan_refusal(&self) -> Option<&'static str> {
        if self.busy() || self.unpublished_patch {
            Some(WAIT)
        } else {
            self.stale_scan.then_some(STALE_SCAN)
        }
    }

    pub(crate) fn search_refusal<'a>(&self, places: impl Iterator<Item = &'a Place> + Clone) -> Option<&'static str> {
        let scan = places.clone().any(|place| place.scan);
        scan.then(|| self.scan_refusal()).flatten().or_else(|| self.other_place_refusal(places))
    }

    fn other_place_refusal<'a>(&self, places: impl IntoIterator<Item = &'a Place>) -> Option<&'static str> {
        places.into_iter().any(|place| self.stale_place(place)).then_some(STALE_SEARCH)
    }

    pub(crate) fn note<'a>(&self, places: impl IntoIterator<Item = &'a Place>) -> Option<&'static str> {
        if self.busy() || self.unpublished_patch {
            Some(READING)
        } else if self.stale_scan {
            Some(if self.approximate { APPROXIMATE_STALE } else { STALE_SCAN })
        } else {
            self.other_place_refusal(places).or(self.approximate.then_some(APPROXIMATE))
        }
    }

    fn next_wake(&self, now: Instant) -> Option<Instant> {
        let read = if self.running.is_some() { Some(now + POLL) } else { self.queued.iter().map(|work| work.due).min() };
        read.into_iter().chain(self.fences.iter().map(|(due, _)| *due)).min()
    }

    fn finish_fences(&mut self, now: Instant) -> bool {
        let due: Vec<_> = self.fences.extract_if(.., |(due, _)| *due <= now).collect();
        for (deadline, area) in &due {
            self.mark_changed(area, *deadline);
        }
        !due.is_empty()
    }

    fn start_due(&mut self, now: Instant) {
        if self.running.is_some() {
            return;
        }
        let Some((idx, _)) = self.queued.iter().enumerate().min_by_key(|(_, work)| work.due).filter(|(_, work)| work.due <= now) else { return };
        let work = self.queued.remove(idx);
        let (tx, rx) = mpsc::channel();
        let targets = work.targets.clone();
        // One live worker, so a slower observation cannot undo a later one.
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
        let results: Vec<_> = match answer {
            Some(reads) => paths.zip(reads).collect(),
            None => paths.map(|path| (path, Read::Unknown)).collect(),
        };
        let round = Round { scan: work.scan, results, last: !work.again };
        if work.again {
            work.again = false;
            work.due = now + AGAIN;
            self.queued.push(work);
        } else {
            // Any independent read started during the observation window may have missed a
            // late shell effect. A fresh read has to start after the final observation.
            self.mark_changed(&work.area, now);
            // A missing containing folder may have moved beside its old path, outside the
            // branch we just read. Removing its old rows cannot establish the new totals.
            self.stale_scan |= round.results.iter().any(|(path, read)| {
                matches!(read, Read::Gone) && work.area.names(path)
            });
        }
        Some(round)
    }
}

fn overlaps(a: &str, b: &str) -> bool {
    search_places::within(a, b) || search_places::within(b, a)
}

/// For these canonical verbs the row or its parent is the expected scope. Other verbs may
/// use clipboard sources, different destinations, or extension-defined side effects.
fn shell_may_change_elsewhere(verb: &str) -> bool {
    !["delete", "properties"].iter().any(|name| verb.eq_ignore_ascii_case(name))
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
pub(crate) fn shell_target(tree: &Tree, path: &Path) -> Option<(PathBuf, bool)> {
    let node = sprawl_advisor::find_path(tree, path)?;
    if tree.path_of(node) != path {
        return None;
    }
    Some(indexed_target(tree, node, path))
}

/// A confirmed row already names its exact node, including its case on a case-sensitive drive.
pub(crate) fn indexed_target(tree: &Tree, mut node: usize, path: &Path) -> (PathBuf, bool) {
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
    (target, bounded)
}

#[cfg(test)]
#[test]
fn confirmed_reread_uses_the_exact_node_even_for_case_only_siblings() {
    let tree = crate::listing::tests::tree_of(&[("data", 0, 0, true), ("Data", 0, 0, true), ("a.bin", 1, 8, false), ("a.bin", 2, 8, false)]);
    let selected = tree.path_of(4);
    assert!(shell_target(&tree, &selected).is_none(), "a case-folding search could not recover that row");
    assert_eq!(indexed_target(&tree, 4, &selected), (tree.path_of(2), false));
}

impl Next {
    pub(super) fn reread_after_shell_verb(&mut self, cx: &mut Cx<'_, Msg>, scan: u64, row: &RowPath, on_scan: bool, verb: &str) {
        let (targets, area, uncertain) = self.shell_change(scan, row, on_scan, verb);
        if shell_may_change_elsewhere(verb) {
            self.record_mutation_area(Instant::now(), targets, Area::Anywhere, self.page.tree.is_some());
            self.watch_mutation_rereads(cx);
        } else {
            self.reread_after_mutation(cx, scan, targets, &[area], uncertain);
        }
    }

    fn shell_change(&self, scan: u64, row: &RowPath, on_scan: bool, verb: &str) -> (Vec<RowPath>, PathBuf, bool) {
        let path = row.named_path();
        let area = path.parent().filter(|p| p.is_absolute()).unwrap_or(path);
        let mut targets = Vec::new();
        let mut uncertain = shell_may_change_elsewhere(verb);
        if on_scan && scan == self.page.scan_id {
            match self.page.tree.as_ref().and_then(|tree| shell_target(tree, path)) {
                Some((target, bounded)) => {
                    targets.push(row.at(&target));
                    uncertain |= bounded;
                }
                None => uncertain = true,
            }
        }
        (targets, area.to_path_buf(), uncertain)
    }

    /// Queue branch patches for this scan, and mark overlapping older Search indexes stale.
    /// Pass an empty target list for results from elsewhere. Use checked row origins for
    /// every branch, and set `uncertain` when the scan's coverage cannot show the outcome.
    pub(crate) fn reread_after_mutation(&mut self, cx: &mut Cx<'_, Msg>, scan: u64, mut targets: Vec<RowPath>, areas: &[PathBuf], uncertain: bool) {
        let same_scan = scan == self.page.scan_id;
        if !same_scan {
            targets.clear();
        }
        // A native shell menu can have kept this event open for some time.
        self.record_mutation(Instant::now(), targets, areas, uncertain && same_scan);
        self.watch_mutation_rereads(cx);
    }

    pub(crate) fn record_mutation(&mut self, now: Instant, targets: Vec<RowPath>, areas: &[PathBuf], uncertain: bool) {
        let area = Area::Paths(areas.iter().map(|area| search_places::norm(area)).collect());
        self.record_mutation_area(now, targets, area, uncertain);
    }

    /// A checked recycle moves the file by handle before the worker returns. A drive
    /// read started after that result can observe the change immediately.
    pub(super) fn record_completed_search_recycle(&mut self, now: Instant, areas: &[PathBuf]) {
        let area = Area::Paths(areas.iter().map(|area| search_places::norm(area)).collect());
        self.mark_mutation_area(now, &area, true, false);
        self.page.touch();
    }

    /// A rename is already complete when it returns. Its rereads are observations
    /// and need no delayed fence for a drive read started after the rename.
    pub(super) fn reread_after_rename(&mut self, cx: &mut Cx<'_, Msg>, scan: u64, targets: Vec<RowPath>, areas: &[PathBuf], uncertain: bool) {
        self.record_completed_rename(Instant::now(), scan, targets, areas, uncertain);
        self.watch_mutation_rereads(cx);
    }

    pub(super) fn record_completed_rename(&mut self, now: Instant, scan: u64, targets: Vec<RowPath>, areas: &[PathBuf], uncertain: bool) {
        let same_scan = scan == self.page.scan_id;
        let targets = if same_scan { targets } else { Vec::new() };
        let area = Area::Paths(areas.iter().map(|area| search_places::norm(area)).collect());
        let uncovered = targets.is_empty() && search_places::current_roots(self.page.tree.as_deref()).iter().any(|root| area.overlaps(root));
        self.page.rereads.stale_scan |= (same_scan && uncertain) || uncovered;
        self.page.more.cancel_overlapping_drive_reads(areas);
        let rereads = &mut self.page.rereads;
        rereads.retire_rename_indexes();
        for place in self.page.places.iter().filter(|place| !place.scan && area.overlaps(&search_places::norm(&place.root))) {
            if !rereads.index_was_renamed(place) {
                rereads.renamed_indexes.push(Arc::downgrade(&place.ix));
            }
        }
        // Overlapping drive reads lost their receivers above. With no startup
        // read left, the only older results are the indexes we just marked.
        if rereads.startup_reads_pending {
            for path in areas {
                rereads.completed_renames.insert(search_places::norm(path), now);
            }
        }
        self.page.rereads.enqueue(now, self.page.scan_id, targets, Area::Paths(Vec::new()));
        self.page.touch();
    }

    pub(super) fn say_rename_reread(&mut self, note: String) {
        self.page.rereads.rename_note = Some(note.clone());
        self.page.said = Some(note);
    }

    fn record_mutation_area(&mut self, now: Instant, targets: Vec<RowPath>, area: Area, uncertain: bool) {
        self.mark_mutation_area(now, &area, targets.is_empty(), uncertain);
        self.page.rereads.enqueue(now, self.page.scan_id, targets, area);
        self.page.touch();
    }

    fn mark_mutation_area(&mut self, now: Instant, area: &Area, unpatched: bool, uncertain: bool) {
        let uncovered = unpatched && search_places::current_roots(self.page.tree.as_deref()).iter().any(|root| {
            area.overlaps(root)
        });
        self.page.rereads.stale_scan |= uncertain || uncovered;
        self.page.rereads.mark_changed(area, now);
    }

    fn watch_mutation_rereads(&self, cx: &mut Cx<'_, Msg>) {
        if let Some(due) = self.page.rereads.next_wake(cx.now()) {
            cx.timer_at(TIMER, due);
        }
    }

    pub(super) fn poll_mutation_rereads(&mut self, cx: &mut Cx<'_, Msg>) {
        let now = Instant::now();
        self.supersede_rereads_for_file_op(now);
        if self.page.rereads.finish_fences(now) {
            self.page.touch();
        }
        if let Some(round) = self.page.rereads.take_ready(now) {
            self.apply_mutation_round(round);
        }
        self.page.rereads.start_due(now);
        self.clear_mutation_wait_note();
        self.watch_mutation_rereads(cx);
    }

    pub(crate) fn supersede_rereads_for_file_op(&mut self, now: Instant) {
        // Other-place Delete refuses overlap with the displayed scan and checks Search
        // freshness again if a pending reread publishes a new answer.
        let external_delete = self.page.deleting.run.as_ref().is_some_and(|run| run.other.is_some());
        if !external_delete && self.page.rereads.busy() && self.file_op_refusal(crate::advisor_page::WHY_MENU_BUSY).is_some() {
            self.page.rereads.supersede(now);
            self.page.touch();
        }
    }

    pub(super) fn clear_mutation_wait_note(&mut self) {
        if self.page.said.as_deref() == Some(WAIT) && self.page.rereads.scan_refusal() != Some(WAIT) {
            self.page.said = None;
        }
        if !self.page.rereads.busy() && !self.page.rereads.unpublished_patch {
            if let Some(note) = self.page.rereads.rename_note.take() {
                if self.page.said.as_deref() == Some(note.as_str()) { self.page.said = None; }
            }
        }
    }

    fn apply_mutation_round(&mut self, round: Round) {
        if round.scan != self.page.scan_id {
            return;
        }
        let Some(tree) = self.page.tree.as_ref() else { return };
        let mut staged: Option<Tree> = None;
        let mut equivalent = false;
        let mixed_scan = tree.method != sprawl_core::ScanMethod::Walk || tree.root_path == Path::new(sprawl_core::MULTIPLE);
        let mut observations = round.results.into_iter().peekable();
        while let Some((path, result)) = observations.next() {
            let current = staged.as_ref().unwrap_or(tree);
            if matches!(&result, Read::Gone) {
                let mut paths = vec![path];
                while observations.peek().is_some_and(|(_, read)| matches!(read, Read::Gone)) {
                    paths.push(observations.next().unwrap().0);
                }
                let (gone, uncertain) = sprawl_shell::tree_edit::gone_nodes(current, paths.iter().map(PathBuf::as_path), true);
                self.page.rereads.stale_scan |= round.last && uncertain;
                if !gone.is_empty() {
                    self.page.rereads.approximate |= mixed_scan;
                    sprawl_shell::tree_edit::detach_many(staged.get_or_insert_with(|| (**tree).clone()), gone, None);
                }
                continue;
            }
            let existing = sprawl_advisor::find_path(current, &path);
            if existing.is_some_and(|n| current.path_of(n) != path) {
                self.page.rereads.stale_scan |= round.last;
                continue;
            }
            match (existing, result) {
                (Some(n), Read::Present(sub)) if sprawl_shell::tree_edit::branch_matches(current, n, &path, &sub) => {
                    equivalent = true;
                }
                (Some(n), Read::Present(sub)) => {
                    // A standalone file read estimates allocation even when the previous
                    // walk had the real allocation from the parent directory's listing.
                    self.page.rereads.approximate |= mixed_scan || tree.method != sub.method || !sub.nodes[ROOT].is_dir;
                    sprawl_shell::tree_edit::replace_branch(staged.get_or_insert_with(|| (**tree).clone()), n, &sub);
                }
                (None, Read::Present(sub)) if staged.is_some() => {
                    // A later read can find a child that the earlier parent observation had
                    // removed. Restore it only below its exact, still-present parent.
                    let parent = path.parent().and_then(|p| sprawl_advisor::find_path(current, p).filter(|&n| current.path_of(n) == p));
                    if let (Some(parent), Some(name)) = (parent, path.file_name().and_then(|name| name.to_str())) {
                        self.page.rereads.approximate |= mixed_scan || tree.method != sub.method || !sub.nodes[ROOT].is_dir;
                        sprawl_shell::tree_edit::insert_branch(staged.as_mut().unwrap(), parent, name, &sub);
                    } else {
                        self.page.rereads.stale_scan |= round.last;
                    }
                }
                _ => self.page.rereads.stale_scan |= round.last,
            }
        }
        if let Some(tree) = staged {
            self.publish_rescanned_tree(tree);
        } else if round.last && equivalent && !self.page.rereads.unpublished_patch && !self.page.ui.reads.dates.is_empty() {
            // Creation and access times are read on demand and aren't stored in the tree.
            self.search();
        }
        self.page.touch();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{find, header::Scanned, listing::tests::tree_of, Poster};
    use std::sync::Arc;

    #[test]
    fn a_completed_rename_only_invalidates_overlapping_reads_older_than_it() {
        let (mut n, _) = crate::tests::dispatching();
        let now = Instant::now();
        let old: PathBuf = r"X:\Parent\Old".into();
        let new: PathBuf = r"X:\Parent\New".into();
        let mut dormant = find::of_scan(Arc::new(tree_of(&[("file", 0, 1, false)])));
        dormant.scan = false;
        dormant.read_since = Some(now - Duration::from_millis(1));
        dormant.root = r"X:\Parent".into();
        let fresh_index = || Arc::new(sprawl_core::compact::CompactIndex::default());
        let sibling = Place { root: r"X:\Parent\Sibling".into(), ix: fresh_index(), ..dormant.clone() };
        let refreshed = Place { read_since: Some(now + Duration::from_millis(1)), errors: 1, ix: fresh_index(), ..dormant.clone() };
        n.page.places = vec![Arc::new(dormant.clone()), Arc::new(sibling.clone())];
        n.page.rereads.startup_reads_started();
        n.record_completed_rename(now, n.page.scan_id, Vec::new(), &[old, new], false);
        assert_eq!(n.page.rereads.next_wake(now), None, "a completed rename creates no fence");
        assert!(n.page.rereads.stale_place(&dormant));
        assert!(n.page.rereads.read_precedes_rename(&dormant));
        assert!(!n.page.rereads.stale_place(&sibling));
        assert!(!n.page.rereads.read_precedes_rename(&sibling));
        assert!(!n.page.rereads.stale_place(&refreshed));
        assert_eq!(n.page.rereads.completed_renames.len(), 2);

        n.page.rereads.startup_reads_finished();
        assert!(n.page.rereads.completed_renames.is_empty(), "no older startup read can arrive");
        assert!(n.page.rereads.stale_place(&dormant), "published results still need Refresh");
        for item in 0..20 {
            let file = PathBuf::from(format!(r"X:\Parent\file{item}.txt"));
            n.record_completed_rename(now, n.page.scan_id, Vec::new(), &[file], false);
        }
        assert!(n.page.rereads.completed_renames.is_empty());
        assert_eq!(n.page.rereads.renamed_indexes.len(), 1, "one marker per stale index");
        n.page.places.clear();
        drop(dormant);
        n.page.rereads.retire_rename_indexes();
        assert!(n.page.rereads.renamed_indexes.is_empty());
    }

    #[test]
    fn a_failed_final_rename_reread_clears_its_temporary_status() {
        let (mut n, _) = crate::tests::dispatching();
        n.page.tree = Some(Arc::new(tree_of(&[("new.txt", 0, 1, false)])));
        let path = n.page.tree.as_ref().unwrap().path_of(1);
        n.say_rename_reread("Renamed old.txt to new.txt. Reading its folder again…".into());
        let round = Round { scan: n.page.scan_id, results: vec![(path, Read::Unknown)], last: true };
        n.apply_mutation_round(round);
        n.clear_mutation_wait_note();
        assert!(n.page.said.is_none(), "the temporary success line cannot hide the final stale warning");
        assert_eq!(n.page.rereads.note([]), Some(STALE_SCAN));
    }

    #[test]
    fn rereview_reverting_to_the_shown_filter_rebuilds_it_after_a_patch() {
        let (mut n, _) = crate::tests::dispatching();
        let base = Arc::new(tree_of(&[("a.bin", 0, 8, false), ("b.txt", 0, 4, false)]));
        n.page.tree = Some(base.clone());
        n.page.filtered = Some(("*.bin".into(), Arc::new(sprawl_core::filter_tree(&base, "*.bin"))));
        n.page.filter.field_mut().set_text("*.txt");
        n.apply_filter(false);
        n.apply_rescans(&[(base.path_of(1), None)]);
        let patched = n.page.tree.clone().unwrap();
        n.page.filter.field_mut().set_text("*.bin");
        n.filtered("*.txt".into(), patched.clone(), sprawl_core::filter_tree(&patched, "*.txt"));
        assert_eq!(n.page.filtering.as_deref(), Some("*.bin"));
        n.filtered("*.bin".into(), patched.clone(), sprawl_core::filter_tree(&patched, "*.bin"));
        assert_eq!(n.page.shown_tree().unwrap().nodes[ROOT].size, 0);
        assert_eq!(n.page.rereads.scan_refusal(), None);
    }

    #[test]
    fn rereview_obsolete_held_worker_does_not_block_the_next_drives_rereads() {
        let now = Instant::now();
        let mut rereads = Rereads::default();
        rereads.enqueue(now, 1, vec![RowPath::new(r"D:\old".into(), None)], Area::Paths(vec![r"d:\old".into()]));
        let (hold, rx) = mpsc::channel();
        rereads.running = Some((rereads.queued.remove(0), rx));
        rereads.scan_replaced(&[r"e:\current".into()], now + FIRST);
        assert_eq!(rereads.scan_refusal(), None);
        assert!(rereads.overlaps_change(r"d:\old", Some(now + FIRST)));
        rereads.enqueue(now + FIRST, 2, vec![RowPath::new(r"E:\current".into(), None)], Area::Paths(vec![r"e:\current".into()]));
        rereads.start_due(now + FIRST * 2);
        assert_eq!(rereads.running.as_ref().map(|(work, _)| work.scan), Some(2));
        assert!(hold.send(vec![Read::Gone]).is_err(), "the old receiver is detached");
    }

    #[test]
    fn rereview_abandoned_final_worker_fences_only_its_area() {
        let mut rereads = Rereads::default();
        let now = Instant::now();
        let cancelled = now + FIRST + AGAIN;
        let (held, rx) = mpsc::channel();
        rereads.running = Some((Work {
            scan: 1, targets: vec![RowPath::new(r"D:\old".into(), None)], area: Area::Paths(vec![r"d:\old".into()]),
            due: cancelled, again: false,
        }, rx));
        rereads.supersede(cancelled);
        assert!(held.send(vec![Read::Gone]).is_err());
        let new_read = cancelled + POLL;
        assert!(!rereads.overlaps_change(r"e:\fresh", Some(new_read)));
        assert!(rereads.overlaps_change(r"d:\old", Some(new_read)), "starting after cancellation is still inside the observation window");
        assert!(rereads.finish_fences(cancelled + AGAIN));
        assert!(rereads.overlaps_change(r"d:\old", Some(new_read)), "the final cutoff survives the fence");
        assert!(!rereads.overlaps_change(r"d:\old", Some(cancelled + AGAIN + POLL)));
    }

    #[test]
    fn rereview_an_equivalent_final_observation_reschedules_a_dated_search() {
        let (mut n, jobs) = crate::tests::dispatching();
        let tree = Arc::new(tree_of(&[("a.bin", 0, 8, false)]));
        n.page.tree = Some(tree.clone());
        n.page.places.push(Arc::new(find::of_scan(tree.clone())));
        n.page.field.field_mut().set_text("ext:bin dc:today");
        n.read_box();
        assert!(!n.page.ui.reads.dates.is_empty());
        let apply = |n: &mut Next, last| n.apply_mutation_round(Round { scan: 0, results: vec![(tree.path_of(ROOT), Read::Present((*tree).clone()))], last });
        apply(&mut n, false);
        assert!(jobs.try_recv().is_err());
        apply(&mut n, true);
        assert!(!jobs.try_recv().expect("the date query is run again").dates.is_empty());
        assert!(Arc::ptr_eq(n.page.tree.as_ref().unwrap(), &tree));
    }

    #[test]
    fn rereview_overlapping_observations_use_the_staged_tree() {
        let (mut n, _) = crate::tests::dispatching();
        let tree = Arc::new(tree_of(&[("folder", 0, 0, true), ("a.bin", 1, 8, false)]));
        let parent = tree.path_of(1);
        let file = tree.path_of(2);
        let mut latest_file = tree_of(&[]);
        latest_file.root_path = file.clone();
        latest_file.nodes[ROOT] = tree.nodes[2].clone();
        for observed in [&[("a.bin", 0, 3, false)][..], &[]] {
            n.page.tree = Some(tree.clone());
            let mut older_parent = tree_of(observed);
            older_parent.root_path = parent.clone();
            n.apply_mutation_round(Round { scan: 0, results: vec![(parent.clone(), Read::Present(older_parent)), (file.clone(), Read::Present(latest_file.clone()))], last: true });
            assert_eq!(n.page.tree.as_ref().unwrap().nodes[ROOT].size, 8);
        }
    }

    #[test]
    fn rereview_verbs_that_can_change_other_locations_keep_the_scan_stale() {
        let (mut n, _) = crate::tests::dispatching();
        let tree = Arc::new(tree_of(&[("folder", 0, 0, true), ("a.bin", 1, 8, false)]));
        let row = RowPath::new(tree.path_of(2), None);
        n.page.tree = Some(tree);
        assert!(n.shell_change(0, &row, true, "Paste").2);
        assert!(n.shell_change(0, &row, true, "rename").2);
        assert!(!n.shell_change(0, &row, true, "properties").2);
    }

    // Deliver a worker observation through the same queue used by the timer.
    fn deliver(n: &mut Next, now: Instant, reads: Vec<Read>) {
        let (tx, rx) = mpsc::channel();
        tx.send(reads).unwrap();
        let (at, _) = n.page.rereads.queued.iter().enumerate().min_by_key(|(_, work)| work.due).unwrap();
        n.page.rereads.running = Some((n.page.rereads.queued.remove(at), rx));
        let round = n.page.rereads.take_ready(now).unwrap();
        n.apply_mutation_round(round);
    }

    #[test]
    fn review57_delayed_change_invalidates_a_refresh_started_between_rounds() {
        let (mut n, _) = crate::tests::dispatching();
        let tree = Arc::new(tree_of(&[("a.bin", 0, 8, false)]));
        let root = tree.path_of(ROOT);
        let file = tree.path_of(1);
        n.page.tree = Some(tree.clone());
        let now = Instant::now();
        n.record_mutation(now, vec![RowPath::new(file, None)], &[root], false);
        let mut other = find::of_scan(tree);
        other.scan = false;
        other.read_since = Some(now + FIRST);
        assert_eq!(n.page.rereads.search_refusal([&other].into_iter()), Some(STALE_SEARCH));
        let mut unchanged = tree_of(&[]);
        unchanged.nodes[ROOT].is_dir = false;
        unchanged.nodes[ROOT].files = 1;
        unchanged.nodes[ROOT].size = 8;
        unchanged.nodes[ROOT].allocated = 8;
        deliver(&mut n, now + FIRST, vec![Read::Present(unchanged)]);
        deliver(&mut n, now + FIRST + AGAIN, vec![Read::Gone]);
        assert_eq!(n.page.rereads.search_refusal([&other].into_iter()), Some(STALE_SEARCH), "the old refresh missed the delayed delete");
        other.read_since = Some(now + FIRST + AGAIN + POLL);
        assert_eq!(n.page.rereads.search_refusal([&other].into_iter()), None);
    }

    #[test]
    fn rereview_expiring_one_fence_keeps_a_later_overlapping_fence() {
        let mut rereads = Rereads::default();
        let now = Instant::now();
        let first = now + FIRST + AGAIN;
        let second = first + Duration::from_secs(1);
        rereads.enqueue(now, 0, Vec::new(), Area::Paths(vec![r"d:\folder".into()]));
        rereads.enqueue(now + Duration::from_secs(1), 0, Vec::new(), Area::Paths(vec![r"d:\folder\child".into()]));
        assert!(rereads.finish_fences(first));
        let between = first + POLL;
        assert!(rereads.overlaps_change(r"d:\folder", Some(between)));
        assert!(!rereads.overlaps_change(r"d:\folder\sibling", Some(between)), "neither the expired fence nor the sibling masks this check");
        assert!(rereads.finish_fences(second));
        assert!(rereads.overlaps_change(r"d:\folder", Some(between)));
        assert!(!rereads.overlaps_change(r"d:\folder", Some(second + POLL)));
    }

    #[test]
    fn review57_replacement_during_pending_shell_effects_blocks_delete_routes() {
        use crate::rowmenu::{MapTile, Surface, Target};
        use crate::{deleting::Modal, page, tabs};

        struct Selected(Arc<Tree>);
        impl tabs::Body for Selected {
            fn paint(&mut self, _: &mut mdshared_ui::gfx::Painter, _: mdshared_ui::gfx::Rect, _: &tabs::Frame) {}
            fn delete_rows(&self) -> Option<(Arc<Tree>, tabs::DeleteRows)> {
                Some((self.0.clone(), tabs::DeleteRows::One(1)))
            }
        }

        let (mut n, jobs) = crate::tests::dispatching();
        n.saves = true;
        n.page.began = Some(std::time::SystemTime::now());
        let tree = Arc::new(tree_of(&[("a.bin", 0, 8, false)]));
        let root = tree.path_of(ROOT);
        let file = tree.path_of(1);
        n.page.tree = Some(tree.clone());
        let now = Instant::now();
        n.record_mutation(now, vec![RowPath::new(file.clone(), None)], std::slice::from_ref(&root), false);
        n.page.rereads.supersede(now);
        n.page.scan_id += 1;
        let replacement = Arc::new((*tree).clone());
        n.page.tree = Some(replacement.clone());
        n.page.rereads.scan_replaced(&search_places::current_roots(Some(&replacement)), now + FIRST);

        for (tab, surface) in [(page::TREE_TAB, Surface::Tree), (page::FILES_TAB, Surface::Files)] {
            n.page.tab = tab;
            n.page.slots[tab] = tabs::Slot::built(Selected(replacement.clone()));
            n.delete_command(true);
            assert!(matches!(n.page.deleting.modals.pop_front(), Some(Modal::Notice { text, .. }) if text == STALE_SCAN), "{surface:?} Delete");
            n.delete_row_menu(false, Target { surface, paths: Vec::new(), picked: 1, on_scan: true, search: None, tile: None });
            assert!(matches!(n.page.deleting.modals.pop_front(), Some(Modal::Notice { text, .. }) if text == STALE_SCAN), "{surface:?} row menu");
        }
        n.delete_tile(&MapTile { tree: replacement.clone(), node: 1 }, true);
        assert!(matches!(n.page.deleting.modals.pop_front(), Some(Modal::Notice { text, .. }) if text == STALE_SCAN));
        n.delete_row_menu(true, Target { surface: Surface::Tree, paths: Vec::new(), picked: 1, on_scan: true, search: None, tile: Some(MapTile { tree: replacement.clone(), node: 1 }) });
        assert!(matches!(n.page.deleting.modals.pop_front(), Some(Modal::Notice { text, .. }) if text == STALE_SCAN));
        n.delete_advisor(1, &file);
        assert!(matches!(n.page.deleting.modals.pop_front(), Some(Modal::Notice { text, .. }) if text == STALE_SCAN));

        n.page.tab = page::SEARCH_TAB;
        n.page.places.push(Arc::new(find::of_scan(replacement.clone())));
        n.set_launch_query(Some("ext:bin"));
        n.search();
        assert!(crate::tests::answer(&mut n, &jobs));
        n.page.cursor = Some(0);
        n.delete_command(false);
        assert!(matches!(n.page.deleting.modals.pop_front(), Some(Modal::Notice { text, .. }) if text == STALE_SCAN));
        n.delete_row_menu(true, n.page.search_target(n.page.target_rows()));
        assert!(matches!(n.page.deleting.modals.pop_front(), Some(Modal::Notice { text, .. }) if text == STALE_SCAN));
        assert!(!n.page.deleting.checking());

        let mut other = tree_of(&[("other.bin", 0, 2, false)]);
        other.root_path = PathBuf::from(r"E:\other");
        let mut other = find::of_scan(Arc::new(other));
        other.scan = false;
        n.page.places.push(Arc::new(other));
        n.search();
        assert!(crate::tests::answer(&mut n, &jobs));
        assert_eq!(n.page.hits.rows.len(), 2);
        let mix = n.page.search_selection(n.page.hits.rows.clone());
        assert_eq!(n.page.search_mutation_refusal(&mix), Some(STALE_SCAN));
        let other_only = mix.rows.into_iter().filter(|&r| n.page.hits.item(r).is_some_and(|(p, _)| !p.scan)).collect();
        assert_eq!(n.page.search_mutation_refusal(&n.page.search_selection(other_only)), None);
        assert!(n.page.rereads.finish_fences(now + FIRST + AGAIN));
        assert!(Arc::ptr_eq(n.page.tree.as_ref().unwrap(), &replacement), "late results never patch the replacement");
        let roots = search_places::current_roots(Some(&replacement));
        n.page.rereads.scan_replaced(&roots, now + FIRST);
        assert_eq!(n.page.rereads.scan_refusal(), Some(STALE_SCAN), "a scan that finishes late can still have begun too early");
        n.page.rereads.scan_replaced(&roots, now + FIRST + AGAIN + POLL);
        assert_eq!(n.page.rereads.scan_refusal(), None);
    }

    #[test]
    fn review57_clearing_the_first_filter_publishes_the_patched_tree() {
        let (mut n, _) = crate::tests::dispatching();
        let tree = Arc::new(tree_of(&[("a.bin", 0, 8, false)]));
        let file = tree.path_of(1);
        n.page.tree = Some(tree.clone());
        n.page.filter.field_mut().set_text("*.bin");
        n.apply_filter(false);
        n.apply_mutation_round(Round { scan: 0, results: vec![(file, Read::Gone)], last: true });
        let before = n.place_seq;
        n.page.filter.field_mut().set_text("");
        n.filtered("*.bin".into(), tree.clone(), sprawl_core::filter_tree(&tree, "*.bin"));
        assert_eq!(n.place_seq, before + 1, "publish and reindex the patched tree");
        assert_eq!(n.page.rereads.scan_refusal(), None);
    }

    #[test]
    fn review57_a_disappeared_containing_folder_stays_unresolved() {
        let (mut n, _) = crate::tests::dispatching();
        let tree = Arc::new(tree_of(&[("folder", 0, 0, true), ("a.bin", 1, 8, false)]));
        let folder = tree.path_of(1);
        n.page.tree = Some(tree);
        let now = Instant::now();
        n.record_mutation(now, vec![RowPath::new(folder.clone(), None)], &[folder], false);
        deliver(&mut n, now + FIRST, vec![Read::Gone]);
        deliver(&mut n, now + FIRST + AGAIN, vec![Read::Gone]);
        assert_eq!(n.page.rereads.scan_refusal(), Some(STALE_SCAN), "the folder may have been renamed beside the reread scope");
    }

    #[test]
    fn review57_equivalent_rereads_keep_the_published_tree_and_index() {
        let (mut n, _) = crate::tests::dispatching();
        let tree = Arc::new(tree_of(&[("folder", 0, 0, true), ("a.bin", 1, 8, false), ("b.bin", 1, 2, false)]));
        let folder = tree.path_of(1);
        n.page.tree = Some(tree.clone());
        let seq = n.place_seq;
        let mut reordered = tree_of(&[("b.bin", 0, 2, false), ("a.bin", 0, 8, false)]);
        reordered.root_path = folder.clone();
        reordered.nodes[ROOT].name = folder.to_string_lossy().into_owned();
        n.apply_mutation_round(Round { scan: 0, results: vec![(folder, Read::Present(reordered))], last: true });
        assert!(Arc::ptr_eq(n.page.tree.as_ref().unwrap(), &tree));
        assert_eq!(n.place_seq, seq);
    }

    #[test]
    fn review57_walk_accounting_in_an_mft_scan_is_labelled_approximate() {
        let (mut n, _) = crate::tests::dispatching();
        let mut tree = tree_of(&[("folder", 0, 0, true), ("a.bin", 1, 8, false)]);
        tree.method = sprawl_core::ScanMethod::Mft;
        let folder = tree.path_of(1);
        n.page.tree = Some(Arc::new(tree));
        let mut reread = tree_of(&[("a.bin", 0, 8, false), ("link.bin", 0, 8, false)]);
        reread.method = sprawl_core::ScanMethod::Walk;
        reread.root_path = folder.clone();
        n.apply_mutation_round(Round { scan: 0, results: vec![(folder, Read::Present(reread))], last: true });
        assert!(n.page.rereads.note([]).is_some_and(|note| note.contains("approximate")));

        n.page.rereads.scan_replaced(&[], Instant::now());
        let tree = Arc::new(tree_of(&[("a.bin", 0, 8, false)]));
        let file = tree.path_of(1);
        let mut file_read = tree_of(&[]);
        file_read.root_path = file.clone();
        file_read.nodes[ROOT] = tree.nodes[1].clone();
        file_read.nodes[ROOT].allocated = 4096;
        n.page.tree = Some(tree);
        n.apply_mutation_round(Round { scan: 0, results: vec![(file, Read::Present(file_read))], last: true });
        assert_eq!(n.page.rereads.note([]), Some(APPROXIMATE), "a standalone file read rounds up the allocation");
    }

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
        assert_eq!(n.page.rereads.scan_refusal(), Some(WAIT));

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
                assert_eq!(n.page.rereads.scan_refusal(), Some(WAIT));
                std::fs::remove_file(&new).unwrap();
            }
        }
        assert_eq!(n.page.rereads.scan_refusal(), None);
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
        n.page.rereads.enqueue(now, 4, vec![RowPath::new(file.clone(), None)], Area::Paths(Vec::new()));
        n.page.rereads.supersede(now);
        assert_eq!(n.page.rereads.note([]), Some(STALE_SCAN));
        assert_eq!(n.page.rereads.next_wake(now), Some(now + FIRST + AGAIN));

        n.page.scan_id = 5;
        n.page.rereads.scan_replaced(&[], now);
        n.apply_mutation_round(Round { scan: 4, results: vec![(file.clone(), Read::Gone)], last: true });
        assert!(Arc::ptr_eq(n.page.tree.as_ref().unwrap(), &tree));
        assert_eq!(n.page.rereads.scan_refusal(), None);
        n.apply_mutation_round(Round { scan: 5, results: vec![(file.clone(), Read::Unknown)], last: false });
        assert_eq!(n.page.rereads.scan_refusal(), None, "a failed first read can recover");
        n.apply_mutation_round(Round { scan: 5, results: vec![(file, Read::Unknown)], last: true });
        assert_eq!(n.page.rereads.scan_refusal(), Some(STALE_SCAN));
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
        assert_eq!(n.page.rereads.scan_refusal(), Some(WAIT));
        let base = n.page.tree.clone().unwrap();
        n.filtered(pattern.into(), base.clone(), sprawl_core::filter_tree(&base, pattern));

        assert_eq!(n.page.rereads.scan_refusal(), None);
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
        assert_eq!(n.page.rereads.scan_refusal(), Some(STALE_SCAN));
        assert!(n.page.rereads.finish_fences(when + FIRST + AGAIN));

        let older = when - Duration::from_secs(1);
        let newer = when + FIRST + AGAIN + POLL;
        let mut place = find::of_scan(tree);
        place.scan = false;
        place.read_since = Some(older);
        assert_eq!(n.page.rereads.search_refusal([&place].into_iter()), Some(STALE_SEARCH));
        place.read_since = Some(newer);
        assert_eq!(n.page.rereads.search_refusal([&place].into_iter()), None);
        place.errors = 1;
        assert_eq!(n.page.rereads.search_refusal([&place].into_iter()), Some(STALE_SEARCH));
        place.errors = 0;
        place.saved = Some(std::time::SystemTime::now());
        assert_eq!(n.page.rereads.search_refusal([&place].into_iter()), Some(STALE_SEARCH));
        place.root = PathBuf::from(r"C:\fixture-neighbor");
        assert_eq!(n.page.rereads.search_refusal([&place].into_iter()), None);

        let roots = search_places::current_roots(n.page.tree.as_deref());
        n.page.rereads.scan_replaced(&roots, older);
        assert_eq!(n.page.rereads.scan_refusal(), Some(STALE_SCAN), "scan overlapped the verb");
        n.page.rereads.scan_replaced(&roots, newer);
        assert_eq!(n.page.rereads.scan_refusal(), None);
    }

    #[test]
    fn a_known_read_gap_only_refuses_overlapping_rows_after_refresh() {
        let (mut n, _) = crate::tests::dispatching();
        let mut tree = tree_of(&[("picked.bin", 0, 1, false), ("picked-folder", 0, 0, true), ("unreadable", 2, 0, true)]);
        tree.root_path = r"T:\".into();
        let unreadable = tree.path_of(3);
        let when = Instant::now();
        n.record_mutation(when, Vec::new(), std::slice::from_ref(&unreadable), false);
        assert!(n.page.rereads.finish_fences(when + FIRST + AGAIN));

        let mut place = find::of_scan(Arc::new(tree));
        place.scan = false;
        place.read_since = Some(when + FIRST + AGAIN + POLL);
        place.errors = 1;
        place.read_gaps = Arc::from([search_places::norm(&unreadable)]);
        n.page.places.push(Arc::new(place));
        n.page.tab = crate::page::SEARCH_TAB;
        n.set_launch_query(Some("picked"));
        let hits = find::search(&n.page.places, "picked", Default::default(), n.page.sort(), 1, &std::sync::atomic::AtomicBool::new(false)).unwrap();
        assert!(n.page.set_hits(hits, 1));
        assert_eq!(n.page.hits.rows.len(), 2);
        for &row in &n.page.hits.rows {
            let (place, id) = n.page.hits.item(row).unwrap();
            let refusal = n.page.search_mutation_refusal(&n.page.search_selection(vec![row]));
            if place.ix.is_dir(id) {
                assert!(refusal.is_some_and(|why| why.contains("could not be read")));
            } else {
                assert_eq!(refusal, None, "the earlier change in an unreadable sibling cannot hide this file");
            }
        }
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
        assert_eq!(n.page.rereads.scan_refusal(), Some(STALE_SCAN));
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
