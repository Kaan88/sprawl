//! What the Search page searches, and one search over it: no window, no drawing.
//!
//! The search itself is Sprawl's own: [`sprawl_core::query::Query`] reads the box,
//! [`CompactIndex`] holds a place's names, sizes and times, and its `search` and `sort` do the
//! work. A place is the scan on screen ("this scan"), a folder given on the command line, or
//! one of 1.0.16's other places, which [`sprawl_shell::search_places::Places`] reads and keeps:
//! the drives switched on in "Search in" and the newest saved scans. The other places are
//! searched with 1.0.16's own shared code (`search_places`: what the scan covers left out, each
//! place sorted, the first `searchMaxHits` merged), and the `dc:` and `da:` words with its reads
//! of each match's own times (`search_reads::read_dates`), on the scan on screen only.
//!
//! Deliberately not here: anything that deletes, renames or moves. Nothing in this file writes
//! to a disk.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::{Instant, SystemTime};

use sprawl_core::compact::{CompactIndex, SortBy};
use sprawl_core::query::{Query, ReadDates};
use sprawl_core::Tree;
use sprawl_shell::search_places::{self as sp, SortVal};
use sprawl_shell::search_reads::{places_searched, Said};

/// What the results are ordered by: a column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Name,
    Size,
    /// The allocated size, which only the scan on screen has (its tree's).
    Allocated,
    Modified,
    Folder,
}

impl By {
    /// The order a compact index sorts by. The other places have no allocated size: by
    /// Allocated they are sorted by their size, as 1.0.16's `sort_by` sorts them.
    pub fn compact(self) -> SortBy {
        match self {
            By::Name => SortBy::Name,
            By::Size | By::Allocated => SortBy::Size,
            By::Modified => SortBy::Modified,
            By::Folder => SortBy::Folder,
        }
    }
}

/// The scan on screen's tree and the node of each item of its index: what the index does not
/// keep (the allocated size, the path to read a time from) is read from the node.
#[derive(Clone)]
pub struct Nodes {
    pub tree: Arc<Tree>,
    pub scan_roots: Vec<String>,
    /// `of[id]`: the node item `id` was made from.
    pub of: Vec<u32>,
}

/// One searchable place: the scan on screen, a folder read now, a drive or a saved scan.
#[derive(Clone)]
pub struct Place {
    pub volume: Option<sprawl_shell::drives::VolumeStamp>,
    pub ix: Arc<CompactIndex>,
    /// Its root, as scanned.
    pub root: PathBuf,
    /// From a saved scan: when that scan was made.
    pub saved: Option<SystemTime>,
    /// Start of a live read outside the displayed scan. A saved scan remains a snapshot.
    pub read_since: Option<Instant>,
    /// When a live read finished, for checking an off-scan folder's modified time.
    pub read_at: Option<SystemTime>,
    /// Folders the read could not open.
    pub errors: u64,
    /// Normalized paths of failed listings from a live drive read, when available.
    pub read_gaps: Arc<[String]>,
    /// It is the scan on screen (the header's), searched as "this scan": a new scan replaces it.
    pub scan: bool,
    /// The scan's own extensions, biggest first (at most 60), for what `ext:` suggests.
    pub exts: Vec<String>,
    /// For a drive or a saved scan: its slot among Search in's places (never reused).
    pub slot: Option<usize>,
    /// For the scan on screen: its tree and the node of each item.
    pub nodes: Option<Nodes>,
    /// Subtrees omitted after a verified rename or confirmed deletion.
    pub gone: Vec<std::ops::Range<u32>>,
}

pub(crate) struct Gone {
    pub(crate) ix: Arc<CompactIndex>,
    pub(crate) ranges: Vec<std::ops::Range<u32>>,
}

/// Find absent names in the indexes that existed when the Delete started, off the window thread.
pub(crate) fn gone_ranges(places: &[Arc<Place>], paths: &[PathBuf]) -> Vec<Gone> {
    places.iter().filter(|place| !place.scan).filter_map(|place| {
        let ranges: Vec<_> = paths.iter().filter_map(|path| {
            gone_range(&place.ix, path)
        }).collect();
        (!ranges.is_empty()).then(|| Gone { ix: place.ix.clone(), ranges })
    }).collect()
}

fn gone_range(ix: &CompactIndex, path: &Path) -> Option<std::ops::Range<u32>> {
    if ix.root_path().starts_with(path) {
        return ix.subtree(0);
    }
    let rel = path.strip_prefix(ix.root_path()).ok()?;
    let mut id = 0;
    for name in rel.iter() {
        let mut child = id + 1;
        loop {
            if child as usize >= ix.len() || ix.parent(child) != Some(id) { return None; }
            if std::ffi::OsStr::new(&*ix.name(child)) == name { break; }
            child = ix.subtree(child)?.end;
        }
        id = child;
    }
    ix.subtree(id)
}

impl Place {
    /// Items in it, its root not counted.
    pub fn items(&self) -> u64 {
        self.ix.len().saturating_sub(1) as u64
    }

    /// Item `id`'s allocated size: the scan on screen's only (other places do not keep it).
    pub fn alloc(&self, id: u32) -> Option<u64> {
        let n = self.nodes.as_ref()?;
        let node = *n.of.get(id as usize)? as usize;
        n.tree.nodes.get(node).map(|x| x.allocated)
    }

    /// A drive or a saved scan of Search in's places, as slot `k` holds it.
    pub fn of_slot(k: usize, p: &sp::Place) -> Place {
        Place {
            volume: p.volume.clone(),
            ix: p.ix.clone(),
            root: p.ix.root_path().to_path_buf(),
            saved: p.as_of,
            read_since: None,
            read_at: Some(p.read_at),
            errors: p.errors,
            read_gaps: Arc::default(),
            scan: false,
            exts: Vec::new(),
            slot: Some(k),
            nodes: None,
            gone: Vec::new(),
        }
    }


}

/// A place still to be read: what to call it meanwhile, and how to read it.
pub struct Pending {
    pub label: String,
    pub read: Box<dyn FnOnce() -> Result<Place, String> + Send>,
}

/// Reads `folder` now, the fastest way this process may (the folder walk unless it runs as
/// administrator on NTFS), and keeps only what a search needs. `skips`: the folders not read,
/// Settings > Scanning's list as the WinUI front end's scans take it (none for a picture).
pub fn scan(folder: &Path, skips: &[PathBuf]) -> Result<Place, String> {
    let started = Instant::now();
    let progress = sprawl_core::Progress::with_exclusions(skips);
    let tree = super::scan_folder(folder, &progress).map_err(|e| e.to_string())?;
    let ix = CompactIndex::build_live_until(&tree, || true).expect("an uncancelled index build completes");
    Ok(Place { volume: None, ix: Arc::new(ix), root: tree.root_path.clone(), saved: None, read_since: Some(started), read_at: Some(SystemTime::now()), errors: tree.errors, read_gaps: Arc::default(), scan: false, exts: Vec::new(), slot: None, nodes: None, gone: Vec::new() })
}

/// Index the visible scan, retaining the tree for allocated sizes and date reads.
#[cfg(test)]
pub fn of_scan(tree: Arc<Tree>) -> Place {
    of_scan_until(tree, || true).expect("never stopped")
}

/// Stop work on an index that was superseded while being built.
#[cfg(test)]
pub fn of_scan_until(tree: Arc<Tree>, wanted: impl Fn() -> bool) -> Option<Place> {
    let scan_roots = sp::current_roots(Some(&tree));
    of_scan_with_roots(tree, scan_roots, wanted)
}

pub fn of_scan_with_roots(tree: Arc<Tree>, scan_roots: Vec<String>, wanted: impl Fn() -> bool) -> Option<Place> {
    let (ix, of) = CompactIndex::build_with_nodes_until(&tree, &wanted)?;
    let exts = extensions(&ix, &wanted)?;
    Some(Place { volume: None, ix: Arc::new(ix), root: tree.root_path.clone(), saved: None, read_since: None, read_at: None, errors: tree.errors, read_gaps: Arc::default(), scan: true, exts, slot: None, nodes: Some(Nodes { tree, of, scan_roots }), gone: Vec::new() })
}

/// The 60 extensions that hold the most bytes of `ix`, biggest first, lower case; None when
/// `wanted` stopped saying so on the way.
fn extensions(ix: &CompactIndex, wanted: &dyn Fn() -> bool) -> Option<Vec<String>> {
    let mut by: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    for id in 1..ix.len() as u32 {
        if id.is_multiple_of(4096) && !wanted() {
            return None;
        }
        if ix.is_dir(id) {
            continue;
        }
        let name = ix.name(id);
        if let Some(d) = name.rfind('.').filter(|&d| d > 0 && d + 1 < name.len()) {
            *by.entry(name[d + 1..].to_lowercase()).or_default() += ix.size(id);
        }
    }
    let mut all: Vec<(String, u64)> = by.into_iter().collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Some(all.into_iter().take(60).map(|(e, _)| e).collect())
}

/// The folders given on the command line, each to read. (Saved scans and other drives are
/// Search in's places, read as 1.0.16 reads them: see `Next::places_open`.)
pub fn pending(folders: &[PathBuf], profile: bool) -> Vec<Pending> {
    folders
        .iter()
        .map(|f| {
            let folder = f.clone();
            Pending { label: f.display().to_string(), read: Box::new(move || {
                stamped_folder(&folder, sprawl_shell::drives::scan_stamp, || {
                    let skips = if profile { sprawl_advisor::exclusions::configured() } else { Vec::new() };
                    scan(&folder, &skips)
                })
            }) }
        })
        .collect()
}

fn stamped_folder(folder: &Path, mut stamp: impl FnMut(&Path) -> Option<sprawl_shell::drives::VolumeStamp>, read: impl FnOnce() -> Result<Place, String>) -> Result<Place, String> {
    let volume = stamp(folder);
    let mut place = read()?;
    if stamp(folder) != volume {
        return Err("The drive changed while reading this folder.".into());
    }
    place.volume = volume;
    Ok(place)
}

/// The answer to one search.
#[derive(Default)]
pub struct Hits {
    /// Which search it answers: the newest one asked for wins, older answers are dropped.
    pub gen: u64,
    /// The generation of the places searched by the worker.
    pub place_gen: u64,
    /// The words searched (the box's, without the `dc:` and `da:` words): the rows are the answer
    /// to these, and act only while the box still holds them.
    pub query: String,
    /// The `dc:` and `da:` words searched with them.
    pub dates: ReadDates,
    /// The places it actually searched, after scope and overlap filtering: `rows` index into these, and a scan or a
    /// filter that changes the page's places meanwhile changes nothing about what these rows are.
    pub places: Vec<Arc<Place>>,
    /// (place, item) in the sort order: the scan's matches all, the other places' at most the
    /// Search tab's cap (`searchMaxHits`).
    pub rows: Vec<(u32, u32)>,
    /// Cached only if a mutation asks for row membership. Published rows are immutable.
    pub(crate) listed: OnceLock<std::collections::HashSet<(u32, u32)>>,
    /// The rows listed: files, folders, and the files' bytes (1.0.16's count line counts these).
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    /// When the cap kept fewer of the other places' matches than there are: how many it kept and
    /// how many there are.
    pub capped: Option<(u64, u64)>,
    /// Items searched after scope and overlap filtering.
    pub searched: u64,
    /// The first word the box could not understand, in the query's own words.
    pub error: Option<String>,
    /// What the `dc:`/`da:` reads said (with such a word): matches not read, not fully read,
    /// with no time to read, and the notes that say why.
    pub said: Option<Said>,
}

impl Hits {
    pub(crate) fn listed(&self) -> &std::collections::HashSet<(u32, u32)> {
        self.listed.get_or_init(|| self.rows.iter().copied().collect())
    }
    /// The rows listed.
    pub fn total(&self) -> u64 {
        self.files + self.folders
    }

    /// Every match, those the cap left out included.
    pub fn matches(&self) -> u64 {
        self.total() + self.capped.map_or(0, |(shown, all)| all.saturating_sub(shown))
    }

    /// The place and item of row `i` of the answer.
    pub fn item(&self, row: (u32, u32)) -> Option<(&Place, u32)> {
        self.places.get(row.0 as usize).map(|p| (&**p, row.1))
    }
}

/// What tells a search that a newer one has begun: the search worker's flag. A search asks it
/// between its steps (`at` names the step) and every 4096 items of a long one, and gives up when
/// it says so.
pub trait Stop {
    /// The flag the index's own search polls.
    fn flag(&self) -> &AtomicBool;
    /// Whether to give up now, at step `at`.
    fn stop(&self, at: &'static str) -> bool {
        let _ = at;
        self.flag().load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Stop for AtomicBool {
    fn flag(&self) -> &AtomicBool {
        self
    }
}

/// A live scan owns its whole subtree, even if its filter left some items out. Saved scans
/// that overlap a fresh read go as a whole. Nested fresh reads prefer the outer root.
/// A saved place is superseded whole only by an equal or newer covering snapshot.
fn eligible_places(places: &[Arc<Place>], roots: &[String], cur: &[String], dates: &ReadDates) -> Vec<usize> {
    let fresh: Vec<_> = places.iter().enumerate().filter_map(|(k, p)| {
        if p.scan {
            return Some(k);
        }
        if !places_searched(dates) || p.saved.is_some() || cur.iter().any(|c| sp::within(&roots[k], c)) {
            return None;
        }
        let covered = places.iter().enumerate().any(|(j, other)| {
            !other.scan && other.saved.is_none() && j != k &&
                sp::within(&roots[k], &roots[j]) && (roots[k] != roots[j] || j < k)
        });
        (!covered).then_some(k)
    }).collect();
    if !places_searched(dates) {
        return fresh;
    }
    let saved: Vec<_> = places.iter().enumerate().filter_map(|(k, p)| {
        p.saved?;
        let root = &roots[k];
        let overlaps = |other: &str| sp::within(root, other) || sp::within(other, root);
        (!sp::overlaps_roots(root, cur) && !fresh.iter().any(|&j| !places[j].scan && overlaps(&roots[j]))).then_some(k)
    }).collect();
    let mut eligible = fresh;
    eligible.extend(saved.iter().copied().filter(|&k| !saved.iter().any(|&j| {
        j != k && sp::within(&roots[k], &roots[j]) &&
            (places[j].saved > places[k].saved ||
                (places[j].saved == places[k].saved && (roots[k] != roots[j] || j < k)))
    })));
    eligible.sort_unstable();
    eligible
}

fn omit_covered(ids: &mut Vec<u32>, mut spans: Vec<std::ops::Range<u32>>, cancel: &dyn Stop) -> Option<u64> {
    if spans.is_empty() {
        return Some(0);
    }
    spans.sort_unstable_by_key(|span| span.start);
    let mut ranges: Vec<std::ops::Range<u32>> = Vec::new();
    for span in spans {
        if let Some(last) = ranges.last_mut().filter(|last| last.end >= span.start) {
            last.end = last.end.max(span.end);
        } else {
            ranges.push(span);
        }
    }
    let mut kept = 0;
    for n in 0..ids.len() {
        if n.is_multiple_of(4096) && cancel.stop("overlap filter") {
            return None;
        }
        let id = ids[n];
        let range = ranges.partition_point(|range| range.end <= id);
        if !ranges.get(range).is_some_and(|range| range.contains(&id)) {
            ids[kept] = id;
            kept += 1;
        }
    }
    ids.truncate(kept);
    Some(ranges.iter().map(|range| range.len() as u64).sum())
}

fn sort_ids(p: &Place, ids: &mut [u32], (by, desc): (By, bool)) {
    if by == By::Allocated && p.nodes.is_some() {
        ids.sort_by(|&a, &b| {
            let order = p.alloc(a).cmp(&p.alloc(b));
            if desc { order.reverse() } else { order }
        });
    } else {
        p.ix.sort(ids, by.compact(), desc);
    }
}

fn key(p: &Place, id: u32, (by, desc): (By, bool)) -> SortVal {
    if by == By::Allocated {
        SortVal::Num(p.alloc(id).unwrap_or_else(|| p.ix.size(id)))
    } else {
        sp::compact_val(&p.ix, id, by.compact(), desc)
    }
}

fn read_dates(p: &Place, ids: Vec<u32>, dates: ReadDates, cancel: &dyn Stop, opened: Option<&mut dyn sprawl_shell::search_reads::AccessTimes>) -> Option<(Vec<u32>, Said)> {
    let n = p.nodes.as_ref()?;
    let mut nodes = Vec::with_capacity(ids.len());
    for (i, &id) in ids.iter().enumerate() {
        if i.is_multiple_of(4096) && cancel.stop("date nodes") {
            return None;
        }
        nodes.push(n.of[id as usize] as usize);
    }
    let (kept, said) = sprawl_shell::search_reads::read_dates_using(&n.tree, nodes, dates, cancel.flag(), opened);
    let kept = kept?;
    let mut out = Vec::with_capacity(kept.len());
    let mut next = kept.into_iter().peekable();
    for (i, id) in ids.into_iter().enumerate() {
        if i.is_multiple_of(4096) && cancel.stop("date rows") {
            return None;
        }
        if next.peek() == Some(&(n.of[id as usize] as usize)) {
            out.push(id);
            next.next();
        }
    }
    Some((out, said))
}

fn collect_rows(rows: impl Iterator<Item = (usize, usize)>, cancel: &dyn Stop) -> Option<Vec<(u32, u32)>> {
    let mut out = Vec::with_capacity(rows.size_hint().0);
    for (i, (k, id)) in rows.enumerate() {
        if i != 0 && i.is_multiple_of(4096) && cancel.stop("row conversion") {
            return None;
        }
        out.push((k as u32, id as u32));
    }
    Some(out)
}

/// The visible scan's matches are uncapped. Other places use the shared overlap, ordering and
/// cap rules. Date words only search the visible scan, using each match's own on-disk times.
pub fn search(places: &[Arc<Place>], text: &str, dates: ReadDates, sort: (By, bool), gen: u64, cancel: &dyn Stop) -> Option<Hits> {
    search_using(places, text, dates, sort, gen, cancel, None)
}

pub fn search_using(places: &[Arc<Place>], text: &str, dates: ReadDates, sort: (By, bool), gen: u64, cancel: &dyn Stop, mut opened: Option<&mut dyn sprawl_shell::search_reads::AccessTimes>) -> Option<Hits> {
    let q = Query::parse(text);
    let mut hits = Hits { gen, query: text.to_string(), dates, ..Hits::default() };
    if cancel.stop("start") {
        return None;
    }
    if let Some(e) = q.errors().first() {
        hits.error = Some(e.clone());
        return Some(hits);
    }
    if q.is_empty() {
        return Some(hits);
    }
    let roots: Vec<_> = places.iter().map(|p| sp::norm(&p.root)).collect();
    let cur = places.iter().find_map(|p| p.nodes.as_ref().filter(|_| p.scan)).map_or(&[][..], |n| n.scan_roots.as_slice());
    let mut scan = None;
    let mut lists = Vec::with_capacity(places.len());
    let eligible = eligible_places(places, &roots, cur, &dates);
    for &k in &eligible {
        let p = &places[k];
        if p.scan {
            scan = Some(hits.places.len());
        }
        hits.places.push(p.clone());
        let mut ids = p.ix.search_candidates(&q, cancel.flag())?;
        if cancel.stop("overlap") {
            return None;
        }
        let mut covered = p.gone.clone();
        if !p.scan {
            for cur in cur {
                covered.extend(sp::covered_until(&p.ix, cur, || !cancel.stop("overlap walk"))?);
            }
            if let Some(taken) = p.saved {
                for &j in &eligible {
                    let root = &roots[j];
                    if places[j].saved.is_some_and(|t| t > taken) && sp::within(root, &roots[k]) {
                        covered.extend(sp::covered_until(&p.ix, root, || !cancel.stop("overlap walk"))?);
                    }
                }
            }
        }
        let omitted = omit_covered(&mut ids, covered, cancel)?;
        ids = p.ix.duplicate_matches(&q, ids);
        hits.searched += p.items().saturating_sub(omitted);
        if !dates.is_empty() {
            let (kept, said) = read_dates(p, ids, dates, cancel, opened.take())?;
            ids = kept;
            hits.said = Some(said);
        }
        if cancel.stop("sort") {
            return None;
        }
        sort_ids(p, &mut ids, sort);
        lists.push(ids);
    }
    let mine = scan.map(|k| std::mem::take(&mut lists[k])).unwrap_or_default();
    let other_total: usize = lists.iter().map(Vec::len).sum();
    let others = if other_total == 0 {
        Vec::new()
    } else {
        sp::merge_capped_until(&lists, |k, id| key(&hits.places[k], id, sort), sort.1, sp::max_hits(), || cancel.stop("merge"))?
    };
    if others.len() < other_total {
        hits.capped = Some((others.len() as u64, other_total as u64));
    }
    if cancel.stop("rows") {
        return None;
    }
    hits.rows = match scan {
        Some(k) if !mine.is_empty() && !others.is_empty() => {
            let lists = [mine, (0..others.len() as u32).collect()];
            let merged = sp::merge_capped_until(&lists, |list, id| {
                if list == 0 {
                    key(&hits.places[k], id, sort)
                } else {
                    let (place, item) = others[id as usize];
                    key(&hits.places[place], item as u32, sort)
                }
            }, sort.1, usize::MAX, || cancel.stop("merge"))?;
            collect_rows(merged.into_iter().map(|(list, id)| if list == 0 { (k, id) } else { others[id] }), cancel)?
        }
        Some(k) if !mine.is_empty() => collect_rows(mine.into_iter().map(|id| (k, id as usize)), cancel)?,
        _ => collect_rows(others.into_iter(), cancel)?,
    };
    for (i, &(k, id)) in hits.rows.iter().enumerate() {
        if i.is_multiple_of(4096) && cancel.stop("count") {
            return None;
        }
        let ix = &hits.places[k as usize].ix;
        if ix.is_dir(id) {
            hits.folders += 1;
        } else {
            hits.files += 1;
            hits.bytes += ix.size(id);
        }
    }
    Some(hits)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l1_gone_ranges_follow_exact_case_and_depth_beyond_the_display_cap() {
        let mut names = vec![("Foo", 0, 0, true), ("foo", 0, 0, true)];
        for parent in 2..262 {
            names.push(("d", parent, 0, true));
        }
        names.push(("leaf.bin", 262, 1, false));
        names.push(("sibling.bin", 2, 1, false));
        let mut tree = crate::listing::tests::tree_of(&names);
        tree.root_path = r"C:\fixture".into();
        let ix = CompactIndex::build(&tree);
        let path = tree.root_path.join("foo").join(["d"; 260].join("\\"));
        let range = gone_range(&ix, &path).expect("exact lowercase root and deep directory");
        assert_eq!(range.len(), 2);
        assert_eq!(ix.path_of(range.start), path);
        assert_eq!(ix.name(range.end - 1), "leaf.bin");
        assert!(gone_range(&ix, &tree.root_path.join("FOO")).is_none(), "keep ambiguous case spellings");
    }

    #[test]
    fn a_startup_folder_keeps_the_stamp_taken_while_reading_it() {
        use sprawl_shell::drives::VolumeStamp;
        let stamp = VolumeStamp { root: r"D:\".into(), identity: Some((9, "fixture".into())), network: None };
        let folder = Path::new(r"D:\Work");
        let mut tree = crate::listing::tests::tree_of(&[("report.pdf", 0, 10, false)]);
        tree.root_path = folder.into();
        let tree = Arc::new(tree);
        let reading = || Ok(of_scan(tree.clone()));
        let place = stamped_folder(folder, |_| Some(stamp.clone()), reading).unwrap();
        assert_eq!(place.volume, Some(stamp.clone()));
        let different = VolumeStamp { identity: Some((10, "fixture".into())), ..stamp.clone() };
        let mut probes = [Some(stamp), Some(different)].into_iter();
        assert!(stamped_folder(folder, |_| probes.next().unwrap(), reading).is_err());
    }

    #[test]
    fn nested_saved_scans_use_the_freshest_answer_under_each_root() {
        use crate::listing::tests::tree_of;
        let mut outer = tree_of(&[("inner", 0, 0, true), ("old.bin", 1, 20, false), ("outside.bin", 0, 10, false)]);
        outer.root_path = PathBuf::from(r"X:\fixture");
        let mut inner = tree_of(&[("new.bin", 0, 30, false)]);
        inner.root_path = outer.root_path.join("inner");
        let saved = |tree: &Tree, age| Arc::new(Place {
            volume: None,
            ix: Arc::new(CompactIndex::build(tree)),
            root: tree.root_path.clone(),
            saved: Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(age)),
            read_since: None,
            read_at: None,
            errors: 0, read_gaps: Arc::default(), scan: false, exts: Vec::new(), slot: None, nodes: None, gone: Vec::new(),
        });
        for (a, b, expected) in [(1, 2, "new.bin"), (2, 1, "old.bin")] {
            let (outer, inner) = (saved(&outer, a), saved(&inner, b));
            for places in [[outer.clone(), inner.clone()], [inner.clone(), outer.clone()]] {
                let hits = search(&places, "ext:bin", ReadDates::default(), (By::Size, true), 0, &AtomicBool::new(false)).unwrap();
                let names: Vec<_> = hits.rows.iter().map(|&row| {
                    let (p, id) = hits.item(row).unwrap();
                    p.ix.name(id)
                }).collect();
                assert_eq!(names, [expected, "outside.bin"]);
                assert_eq!(hits.files, 2);
            }
        }
    }

    fn synthetic_place(root: &str, nodes: &[(&str, usize, u64, bool)], time: Option<u64>) -> Arc<Place> {
        let mut tree = crate::listing::tests::tree_of(nodes);
        tree.root_path = root.into();
        Arc::new(Place {
            volume: None, root: tree.root_path.clone(), ix: Arc::new(CompactIndex::build(&tree)),
            saved: time.map(|t| std::time::UNIX_EPOCH + std::time::Duration::from_secs(t)),
            read_since: None,
            read_at: None,
            errors: 0, read_gaps: Arc::default(), scan: false, exts: Vec::new(), slot: None, nodes: None, gone: Vec::new(),
        })
    }

    fn names(hits: &Hits) -> Vec<String> {
        hits.rows.iter().map(|&row| {
            let (p, id) = hits.item(row).unwrap();
            p.ix.name(id)
        }).collect()
    }

    #[test]
    fn an_excluded_saved_ancestor_cannot_suppress_a_saved_sibling_subtree() {
        let startup = synthetic_place(r"D:\Work\Other", &[("startup.bin", 0, 10, false)], None);
        let outer = synthetic_place(r"D:\Work", &[("outer.bin", 0, 10, false)], Some(2));
        let child = synthetic_place(r"D:\Work\Client", &[("client.bin", 0, 20, false)], Some(1));
        let hits = search(&[startup, outer, child], "ext:bin", ReadDates::default(), (By::Size, true), 0, &AtomicBool::new(false)).unwrap();
        assert_eq!(names(&hits), ["client.bin", "startup.bin"]);
    }

    #[test]
    fn duplicate_queries_ignore_rows_masked_by_a_newer_saved_subtree() {
        let outer = synthetic_place(r"D:\Work", &[("Client", 0, 0, true), ("repeated.bin", 1, 20, false),
            ("repeated.bin", 0, 20, false), ("one.bin", 0, 9, false), ("two.bin", 0, 9, false)], Some(1));
        let child = synthetic_place(r"D:\Work\Client", &[("new.bin", 0, 30, false)], Some(2));
        for (query, expected) in [("dupe:", vec![]), ("sizedupe:", vec!["one.bin", "two.bin"])] {
            let hits = search(&[outer.clone(), child.clone()], query, ReadDates::default(), (By::Size, true), 0, &AtomicBool::new(false)).unwrap();
            assert_eq!(names(&hits), expected);
        }
    }

    fn fixture(tag: &str) -> (PathBuf, crate::TestCleanup) {
        let mut dir = std::env::temp_dir().join(format!("sprawl-next-find-{tag}-{}", std::process::id()));
        let cleanup = crate::TestCleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::write(dir.join("docs").join("report.txt"), vec![b'x'; 300]).unwrap();
        std::fs::write(dir.join("docs").join("notes.md"), vec![b'x'; 100]).unwrap();
        std::fs::write(dir.join("big.bin"), vec![b'x'; 5000]).unwrap();
        (dir, cleanup)
    }

    #[test]
    fn a_folder_read_now_is_searched_with_sprawls_own_query_language_and_sorted_by_size() {
        let (dir, _cleanup) = fixture("one");
        let place = Arc::new(scan(&dir, &[]).unwrap());
        assert_eq!(place.items(), 4);
        let cancel = AtomicBool::new(false);
        let all = search(std::slice::from_ref(&place), "file:", ReadDates::default(), (By::Size, true), 7, &cancel).unwrap();
        assert_eq!((all.gen, all.files, all.folders, all.bytes), (7, 3, 0, 5400));
        let names: Vec<String> = all.rows.iter().map(|&(_, id)| place.ix.name(id)).collect();
        assert_eq!(names, ["big.bin", "report.txt", "notes.md"]);
        let some = search(std::slice::from_ref(&place), "ext:txt", ReadDates::default(), (By::Size, true), 8, &cancel).unwrap();
        assert_eq!((some.files, some.rows.len()), (1, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_box_finds_nothing_and_a_word_not_understood_is_reported_not_searched() {
        let (dir, _cleanup) = fixture("two");
        let place = Arc::new(scan(&dir, &[]).unwrap());
        let cancel = AtomicBool::new(false);
        let none = search(std::slice::from_ref(&place), "  ", ReadDates::default(), (By::Size, true), 1, &cancel).unwrap();
        assert!(none.rows.is_empty() && none.error.is_none());
        let bad = search(std::slice::from_ref(&place), "dm:2026-13", ReadDates::default(), (By::Size, true), 2, &cancel).unwrap();
        assert!(bad.rows.is_empty() && bad.error.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_places_are_merged_in_the_sort_order_and_a_cancelled_search_answers_nothing() {
        let (a, _cleanup_a) = fixture("three-a");
        let (b, _cleanup_b) = fixture("three-b");
        std::fs::write(b.join("huge.bin"), vec![b'x'; 9000]).unwrap();
        let places = [Arc::new(scan(&a, &[]).unwrap()), Arc::new(scan(&b, &[]).unwrap())];
        let cancel = AtomicBool::new(false);
        let hits = search(&places, "ext:bin", ReadDates::default(), (By::Size, true), 1, &cancel).unwrap();
        let rows: Vec<(u32, String)> = hits.rows.iter().map(|&(k, id)| (k, places[k as usize].ix.name(id))).collect();
        assert_eq!(rows, [(1, "huge.bin".to_string()), (0, "big.bin".to_string()), (1, "big.bin".to_string())]);
        let by_name = search(&places, "ext:bin", ReadDates::default(), (By::Name, false), 2, &cancel).unwrap();
        let names: Vec<String> = by_name.rows.iter().map(|&(k, id)| places[k as usize].ix.name(id)).collect();
        assert_eq!(names, ["big.bin", "big.bin", "huge.bin"]);
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(search(&places, "ext:bin", ReadDates::default(), (By::Size, true), 3, &cancel).is_none());
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    /// A stop that records the steps it was asked at, and says stop at `trip`.
    struct Steps {
        flag: AtomicBool,
        seen: std::cell::RefCell<Vec<&'static str>>,
        trip: Option<(&'static str, usize)>,
        progress: std::cell::Cell<usize>,
    }

    impl Steps {
        fn new(trip: Option<&'static str>) -> Steps {
            Self::after(trip.map(|step| (step, 1)))
        }

        fn after(trip: Option<(&'static str, usize)>) -> Steps {
            Steps { flag: AtomicBool::new(false), seen: Default::default(), trip, progress: Default::default() }
        }
    }

    impl Stop for Steps {
        fn flag(&self) -> &AtomicBool {
            &self.flag
        }
        fn stop(&self, at: &'static str) -> bool {
            self.seen.borrow_mut().push(at);
            let Some((step, poll)) = self.trip else { return false };
            if step != at {
                return false;
            }
            self.progress.set(self.progress.get() + 1);
            self.progress.get() == poll
        }
    }

    #[test]
    fn a_newer_search_stops_one_at_each_of_its_steps_and_the_scans_rows_are_not_merged_again() {
        let (dir, _cleanup) = fixture("steps");
        let place = Arc::new(scan(&dir, &[]).unwrap());
        let all = Steps::new(None);
        assert!(search(std::slice::from_ref(&place), "file:", ReadDates::default(), (By::Size, true), 1, &all).is_some());
        let seen = all.seen.borrow().clone();
        // after the overlap rules, while counting, before the sort, before the rows are made
        for step in ["overlap", "count", "sort", "rows"] {
            assert!(seen.contains(&step), "{step} in {seen:?}");
            assert!(search(std::slice::from_ref(&place), "file:", ReadDates::default(), (By::Size, true), 1, &Steps::new(Some(step))).is_none(), "stopped at {step}");
        }
        // the scan on screen alone: its rows are in order already, and never merged again (a merge
        // asks every 4096 rows)
        let names: Vec<(String, u32, u64, bool)> = (0..5000).map(|i| (format!("f{i:05}.bin"), 0, 1 + i as u64, false)).collect();
        let parts: Vec<(&str, usize, u64, bool)> = names.iter().map(|(n, p, s, d)| (n.as_str(), *p as usize, *s, *d)).collect();
        let tree = crate::listing::tests::tree_of(&parts);
        let live = Arc::new(of_scan(Arc::new(tree)));
        let steps = Steps::new(None);
        let hits = search(std::slice::from_ref(&live), "file:", ReadDates::default(), (By::Size, true), 2, &steps).unwrap();
        assert_eq!(hits.rows.len(), 5000);
        assert!(!steps.seen.borrow().contains(&"merge"), "{:?}", steps.seen.borrow().iter().filter(|s| **s == "merge").count());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reading_of_the_scan_overtaken_by_a_newer_one_stops_while_it_counts_the_extensions() {
        let names: Vec<String> = (0..9000).map(|i| format!("f{i:05}.e{}", i % 7)).collect();
        let parts: Vec<(&str, usize, u64, bool)> = names.iter().map(|n| (n.as_str(), 0, 3, false)).collect();
        let tree = crate::listing::tests::tree_of(&parts);
        assert!(of_scan_until(Arc::new(tree.clone()), || false).is_none(), "not wanted before construction");
        let asked = std::cell::Cell::new(0);
        CompactIndex::build_until(&tree, || {
            asked.set(asked.get() + 1);
            true
        }).unwrap();
        let indexing = asked.replace(0);
        let wanted = || {
            asked.set(asked.get() + 1);
            asked.get() <= indexing + 1
        };
        assert!(of_scan_until(Arc::new(tree.clone()), wanted).is_none());
        assert_eq!(of_scan_until(Arc::new(tree.clone()), || true).map(|p| p.exts.len()), Some(7));
    }

    #[test]
    fn the_worker_can_stop_during_overlap_walk_filtering_and_row_conversion() {
        let names: Vec<String> = (0..9_000).map(|i| format!("f{i:05}.bin")).collect();
        let mut parts: Vec<_> = names.iter().map(|n| (n.as_str(), 0, 1, false)).collect();
        let covered = parts.len() + 1;
        parts.push(("covered", 0, 0, true));
        parts.extend(names.iter().map(|n| (n.as_str(), covered, 1, false)));
        let mut tree = crate::listing::tests::tree_of(&parts);
        tree.root_path = PathBuf::from(r"X:\");
        let drive = sp::Place { volume: None, ix: Arc::new(CompactIndex::build(&tree)), as_of: None, read_at: SystemTime::now(), errors: 0, drive: Some(r"X:\".into()) };
        let startup = Arc::new(Place::of_slot(0, &drive));
        let mut live_tree = crate::listing::tests::tree_of(&[]);
        live_tree.root_path = PathBuf::from(r"X:\covered");
        let live = Arc::new(of_scan(Arc::new(live_tree)));
        let places = [startup, live];

        // Three polls while looking for the folder and three while walking its subtree.
        // The filter sees 18,000 matches, and row conversion still has 9,000 after filtering.
        let missed: Vec<_> = [("overlap walk", 6), ("overlap filter", 3), ("row conversion", 2)].into_iter().filter(|&(step, poll)| {
            let stop = Steps::after(Some((step, poll)));
            let answer = search(&places, "file:", ReadDates::default(), (By::Size, true), 1, &stop);
            answer.is_some() || stop.progress.get() != poll
        }).collect();
        assert!(missed.is_empty(), "did not stop at these phases and polls: {missed:?}");
        let all = search(&places, "file:", ReadDates::default(), (By::Size, true), 1, &Steps::new(None)).unwrap();
        assert_eq!(all.files, 9_000);
    }

    #[test]
    fn an_obsolete_scan_read_stops_while_building_the_index() {
        let names: Vec<String> = (0..9_000).map(|i| format!("f{i:05}.bin")).collect();
        let parts: Vec<_> = names.iter().map(|n| (n.as_str(), 0, 1, false)).collect();
        let tree = crate::listing::tests::tree_of(&parts);
        let polls = std::cell::Cell::new(0);
        let wanted = || {
            polls.set(polls.get() + 1);
            polls.get() != 2
        };
        assert!(of_scan_until(Arc::new(tree.clone()), wanted).is_none(), "poll the newer reading during construction");
        assert_eq!(polls.get(), 2);
        polls.set(0);
        assert!(of_scan_until(Arc::new(tree.clone()), || {
            polls.set(polls.get() + 1);
            true
        }).is_some());
        // The wide child list, the main traversal and the extension count all poll.
        assert!(polls.get() >= 8, "{} polls", polls.get());
    }

    #[test]
    fn a_place_read_at_start_inside_the_scans_folder_is_left_out_whole() {
        let (dir, _cleanup) = fixture("inside");
        let live = Arc::new(of_scan(Arc::new(sprawl_core::walk::inventory(&dir, &sprawl_core::Progress::new()).unwrap())));
        let sub = Arc::new(scan(&dir.join("docs"), &[]).unwrap());
        let hits = search(&[live.clone(), sub.clone()], "file:", ReadDates::default(), (By::Size, true), 1, &AtomicBool::new(false)).unwrap();
        assert_eq!((hits.files, hits.rows.len()), (3, 3), "docs' two files once, from the scan");
        assert_eq!(hits.searched, live.items(), "the folder inside it was not searched");
        assert!(hits.rows.iter().all(|&(k, _)| k == 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
