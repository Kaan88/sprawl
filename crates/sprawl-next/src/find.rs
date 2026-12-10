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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::SystemTime;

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
pub struct Nodes {
    pub tree: Arc<Tree>,
    /// `of[id]`: the node item `id` was made from.
    pub of: Vec<u32>,
}

/// One searchable place: the scan on screen, a folder read now, a drive or a saved scan.
pub struct Place {
    pub ix: Arc<CompactIndex>,
    /// Its root, as scanned.
    pub root: PathBuf,
    /// From a saved scan: when that scan was made.
    pub saved: Option<SystemTime>,
    /// Folders the read could not open.
    pub errors: u64,
    /// It is the scan on screen (the header's), searched as "this scan": a new scan replaces it.
    pub scan: bool,
    /// The scan's own extensions, biggest first (at most 60), for what `ext:` suggests.
    pub exts: Vec<String>,
    /// A drive read for Search ("D:\"), switched on in "Search in".
    pub drive: Option<String>,
    /// For a drive or a saved scan: its slot among Search in's places (never reused).
    pub slot: Option<usize>,
    /// For the scan on screen: its tree and the node of each item.
    pub nodes: Option<Nodes>,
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
            ix: p.ix.clone(),
            root: p.ix.root_path().to_path_buf(),
            saved: p.as_of,
            errors: p.errors,
            scan: false,
            exts: Vec::new(),
            drive: p.drive.clone(),
            slot: Some(k),
            nodes: None,
        }
    }

    /// This place as the shared search takes one (only its index, date and drive are read).
    fn shared(&self) -> Arc<sp::Place> {
        Arc::new(sp::Place { ix: self.ix.clone(), as_of: self.saved, read_at: SystemTime::UNIX_EPOCH, errors: self.errors, drive: self.drive.clone() })
    }

    /// A place whose root is read now (not a saved scan, not the scan on screen).
    fn fresh(&self) -> bool {
        !self.scan && self.saved.is_none()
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
    let progress = sprawl_core::Progress::with_exclusions(skips);
    let tree = sprawl_core::scan_auto(folder, &progress).map_err(|e| e.to_string())?;
    Ok(Place { ix: Arc::new(CompactIndex::build(&tree)), root: tree.root_path.clone(), saved: None, errors: tree.errors, scan: false, exts: Vec::new(), drive: None, slot: None, nodes: None })
}

/// The scan on screen as a place, read from its tree (the names, sizes and times a search needs,
/// and the node of each item, for its allocated size and the `dc:`/`da:` reads).
pub fn of_scan(tree: Arc<Tree>) -> Place {
    let (ix, of) = CompactIndex::build_with_nodes(&tree);
    let ix = Arc::new(ix);
    let exts = extensions(&ix);
    Place { ix, root: tree.root_path.clone(), saved: None, errors: tree.errors, scan: true, exts, drive: None, slot: None, nodes: Some(Nodes { tree, of }) }
}

/// The 60 extensions that hold the most bytes of `ix`, biggest first, lower case.
fn extensions(ix: &CompactIndex) -> Vec<String> {
    let mut by: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    for id in 1..ix.len() as u32 {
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
    all.into_iter().take(60).map(|(e, _)| e).collect()
}

/// The folders given on the command line, each to read. (Saved scans and other drives are
/// Search in's places, read as 1.0.16 reads them: see `Next::places_open`.)
pub fn pending(folders: &[PathBuf]) -> Vec<Pending> {
    folders
        .iter()
        .map(|f| {
            let folder = f.clone();
            Pending { label: f.display().to_string(), read: Box::new(move || scan(&folder, &sprawl_advisor::exclusions::configured())) }
        })
        .collect()
}

/// The answer to one search.
#[derive(Default)]
pub struct Hits {
    /// Which search it answers: the newest one asked for wins, older answers are dropped.
    pub gen: u64,
    /// The words searched (the box's, without the `dc:` and `da:` words): the rows are the answer
    /// to these, and act only while the box still holds them.
    pub query: String,
    /// The `dc:` and `da:` words searched with them.
    pub dates: ReadDates,
    /// The places it was searched in, as they were: `rows` index into these, and a scan or a
    /// filter that changes the page's places meanwhile changes nothing about what these rows are.
    pub places: Vec<Arc<Place>>,
    /// (place, item) in the sort order: the scan's matches all, the other places' at most the
    /// Search tab's cap (`searchMaxHits`).
    pub rows: Vec<(u32, u32)>,
    /// The rows listed: files, folders, and the files' bytes (1.0.16's count line counts these).
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    /// When the cap kept fewer of the other places' matches than there are: how many it kept and
    /// how many there are.
    pub capped: Option<(u64, u64)>,
    /// The first word the box could not understand, in the query's own words.
    pub error: Option<String>,
    /// What the `dc:`/`da:` reads said (with such a word): matches not read, not fully read,
    /// with no time to read, and the notes that say why.
    pub said: Option<Said>,
}

impl Hits {
    /// The rows listed.
    pub fn total(&self) -> u64 {
        self.files + self.folders
    }

    /// Every match, those the cap left out included.
    pub fn matches(&self) -> u64 {
        self.rows.len() as u64 + self.capped.map_or(0, |(shown, all)| all.saturating_sub(shown))
    }

    /// The place and item of row `i` of the answer.
    pub fn item(&self, row: (u32, u32)) -> Option<(&Place, u32)> {
        self.places.get(row.0 as usize).map(|p| (&**p, row.1))
    }
}

/// The scan on screen's root, in the lower case the overlap rules compare (none for a "Select
/// Multiple" scan, as `search_places::current_root`).
fn scan_root(places: &[Arc<Place>]) -> Option<String> {
    places.iter().find(|p| p.scan).filter(|p| p.root.as_os_str() != sprawl_core::MULTIPLE).map(|p| sp::norm(&p.root))
}

/// Whether place `k` is left out of a search because another place says what is there: a
/// saved scan of the scan's folder, or of a folder round it or inside it (1.0.16's
/// `forget_covered`, which Search in's places have done already), or a folder read now inside
/// another one read now (a folder given at start on a drive switched on: the drive holds it).
fn left_out(places: &[Arc<Place>], k: usize, cur: Option<&str>) -> bool {
    let p = &places[k];
    let r = sp::norm(&p.root);
    if p.saved.is_some() && cur.is_some_and(|c| sp::within(c, &r) || sp::within(&r, c)) {
        return true;
    }
    p.fresh() && places.iter().enumerate().any(|(j, o)| j != k && o.fresh() && sp::within(&r, &sp::norm(&o.root)) && (sp::norm(&o.root) != r || j < k))
}

/// Sorts the ids of place `p`: by its allocated size when that is asked for and it has one (the
/// scan on screen), else as its index sorts. Equal keys keep their order.
fn sort_ids(p: &Place, ids: &mut [u32], (by, desc): (By, bool)) {
    if by == By::Allocated && p.nodes.is_some() {
        ids.sort_by(|&a, &b| {
            let o = p.alloc(a).cmp(&p.alloc(b));
            if desc {
                o.reverse()
            } else {
                o
            }
        });
    } else {
        p.ix.sort(ids, by.compact(), desc);
    }
}

/// The key a row is merged by: the place's own sort key (the allocated size for the scan's rows
/// by Allocated, which the others do not have: their size stands for it).
fn key(p: &Place, id: u32, (by, desc): (By, bool)) -> SortVal {
    match p.alloc(id).filter(|_| by == By::Allocated) {
        Some(a) => SortVal::Num(a),
        None => sp::compact_val(&p.ix, id, by.compact(), desc),
    }
}

/// The matches of the scan on screen, `p`, whose created and last-opened times are inside the
/// `dc:`/`da:` ranges, and what the reads said; `None` when `cancel` was set on the way. The
/// times are read from each match's node path, as 1.0.16 reads them (`search_reads`).
fn read_dates(p: &Place, ids: Vec<u32>, dates: ReadDates, cancel: &AtomicBool) -> Option<(Vec<u32>, Said)> {
    let Some(n) = &p.nodes else { return Some((Vec::new(), Said::default())) };
    let hits: Vec<usize> = ids.iter().map(|&id| n.of[id as usize] as usize).collect();
    let (kept, said) = sprawl_shell::search_reads::read_dates(&n.tree, hits, dates, cancel);
    let kept = kept?;
    // the matches kept are in the order given: the ids are walked beside them
    let mut out = Vec::with_capacity(kept.len());
    let mut next = kept.iter().peekable();
    for id in ids {
        if next.peek().is_some_and(|&&node| n.of[id as usize] as usize == node) {
            out.push(id);
            next.next();
        }
    }
    Some((out, said))
}

/// Searches every place for `text` and orders the matches. The scan on screen's matches are all
/// listed, read for the `dc:`/`da:` words when there are any; with such a word nothing else is
/// searched (`search_reads::places_searched`). The other places are searched with 1.0.16's
/// shared code: what the scan covers left out (its filter's view says what is there), each
/// sorted, and the first `searchMaxHits` of them merged; a saved scan that overlaps the scan is
/// left out whole. `None` when `cancel` was set on the way (a newer search has started).
pub fn search(places: &[Arc<Place>], text: &str, dates: ReadDates, sort: (By, bool), gen: u64, cancel: &AtomicBool) -> Option<Hits> {
    let q = Query::parse(text);
    let mut hits = Hits { gen, query: text.to_string(), dates, places: places.to_vec(), ..Hits::default() };
    if q.is_empty() {
        return Some(hits);
    }
    if let Some(e) = q.errors().first() {
        hits.error = Some(e.clone());
        return Some(hits);
    }
    let cur = scan_root(places);
    let scan = places.iter().position(|p| p.scan);
    let mut mine: Vec<u32> = Vec::new();
    if let Some(k) = scan {
        let p = &places[k];
        mine = p.ix.search(&q, cancel)?;
        if !dates.is_empty() {
            let (kept, said) = read_dates(p, mine, dates, cancel)?;
            mine = kept;
            hits.said = Some(said);
        }
        sort_ids(p, &mut mine, sort);
    }
    // the other places, by 1.0.16's shared search: never for `dc:`/`da:`, which read each
    // match's own time and only the scan on screen can do that
    let mut others: Vec<(usize, u32)> = Vec::new();
    if places_searched(&dates) {
        let ks: Vec<usize> = (0..places.len()).filter(|&k| Some(k) != scan).collect();
        let slots: Vec<Option<Arc<sp::Place>>> = ks.iter().map(|&k| (!left_out(places, k, cur.as_deref())).then(|| places[k].shared())).collect();
        let (_, shown, total) = sp::search_places(&slots, &[], cur.as_deref(), &q, (sort.0.compact(), sort.1), cancel)?;
        others = shown.into_iter().map(|(s, id)| (ks[s], id as u32)).collect();
        if others.len() < total {
            hits.capped = Some((others.len() as u64, total as u64));
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    hits.rows = match scan {
        Some(k) if !others.is_empty() => {
            // the scan's rows and the others' merged in the same order (a tie keeps the scan's first)
            let lists = [mine, (0..others.len() as u32).collect()];
            let merged = sp::merge_capped(&lists, |list, i| if list == 0 { key(&places[k], i, sort) } else { key(&places[others[i as usize].0], others[i as usize].1, sort) }, sort.1, usize::MAX);
            merged.into_iter().map(|(list, i)| if list == 0 { (k as u32, i as u32) } else { (others[i].0 as u32, others[i].1) }).collect()
        }
        Some(k) => mine.into_iter().map(|id| (k as u32, id)).collect(),
        None => others.into_iter().map(|(k, id)| (k as u32, id)).collect(),
    };
    count(&mut hits, cancel)?;
    Some(hits)
}

/// The rows' files, folders and bytes counted; `None` when `cancel` was set on the way.
fn count(hits: &mut Hits, cancel: &AtomicBool) -> Option<()> {
    let (mut files, mut folders, mut bytes) = (0u64, 0u64, 0u64);
    for (n, &(k, id)) in hits.rows.iter().enumerate() {
        if n.is_multiple_of(4096) && cancel.load(Ordering::Relaxed) {
            return None;
        }
        let ix = &hits.places[k as usize].ix;
        if ix.is_dir(id) {
            folders += 1;
        } else {
            files += 1;
            bytes += ix.size(id);
        }
    }
    (hits.files, hits.folders, hits.bytes) = (files, folders, bytes);
    Some(())
}

/// The answer `hits` in another order, for a `dc:`/`da:` search, whose rows are all the scan's:
/// sorted again rather than searched again, so the times are not read twice (1.0.16 sorts the
/// scan's results again on a sort change). `None` when it is not such an answer.
pub fn resort(hits: &Hits, sort: (By, bool), gen: u64) -> Option<Hits> {
    let k = hits.places.iter().position(|p| p.scan)?;
    if hits.dates.is_empty() || hits.rows.iter().any(|&(pk, _)| pk as usize != k) {
        return None;
    }
    let mut ids: Vec<u32> = hits.rows.iter().map(|&(_, id)| id).collect();
    sort_ids(&hits.places[k], &mut ids, sort);
    Some(Hits {
        gen,
        query: hits.query.clone(),
        dates: hits.dates,
        places: hits.places.clone(),
        rows: ids.into_iter().map(|id| (k as u32, id)).collect(),
        files: hits.files,
        folders: hits.folders,
        bytes: hits.bytes,
        capped: None,
        error: hits.error.clone(),
        said: hits.said.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_DATES: ReadDates = ReadDates { created: None, accessed: None };

    fn fixture(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sprawl-next-find-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::write(dir.join("docs").join("report.txt"), vec![b'x'; 300]).unwrap();
        std::fs::write(dir.join("docs").join("notes.md"), vec![b'x'; 100]).unwrap();
        std::fs::write(dir.join("big.bin"), vec![b'x'; 5000]).unwrap();
        dir
    }

    #[test]
    fn a_folder_read_now_is_searched_with_sprawls_own_query_language_and_sorted_by_size() {
        let dir = fixture("one");
        let place = Arc::new(scan(&dir, &[]).unwrap());
        assert_eq!(place.items(), 4);
        let cancel = AtomicBool::new(false);
        let all = search(std::slice::from_ref(&place), "file:", NO_DATES, (By::Size, true), 7, &cancel).unwrap();
        assert_eq!((all.gen, all.files, all.folders, all.bytes), (7, 3, 0, 5400));
        let names: Vec<String> = all.rows.iter().map(|&(_, id)| place.ix.name(id)).collect();
        assert_eq!(names, ["big.bin", "report.txt", "notes.md"]);
        let some = search(std::slice::from_ref(&place), "ext:txt", NO_DATES, (By::Size, true), 8, &cancel).unwrap();
        assert_eq!((some.files, some.rows.len()), (1, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_box_finds_nothing_and_a_word_not_understood_is_reported_not_searched() {
        let dir = fixture("two");
        let place = Arc::new(scan(&dir, &[]).unwrap());
        let cancel = AtomicBool::new(false);
        let none = search(std::slice::from_ref(&place), "  ", NO_DATES, (By::Size, true), 1, &cancel).unwrap();
        assert!(none.rows.is_empty() && none.error.is_none());
        let bad = search(std::slice::from_ref(&place), "dm:2026-13", NO_DATES, (By::Size, true), 2, &cancel).unwrap();
        assert!(bad.rows.is_empty() && bad.error.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_places_are_merged_in_the_sort_order_and_a_cancelled_search_answers_nothing() {
        let (a, b) = (fixture("three-a"), fixture("three-b"));
        std::fs::write(b.join("huge.bin"), vec![b'x'; 9000]).unwrap();
        let places = [Arc::new(scan(&a, &[]).unwrap()), Arc::new(scan(&b, &[]).unwrap())];
        let cancel = AtomicBool::new(false);
        let hits = search(&places, "ext:bin", NO_DATES, (By::Size, true), 1, &cancel).unwrap();
        let rows: Vec<(u32, String)> = hits.rows.iter().map(|&(k, id)| (k, places[k as usize].ix.name(id))).collect();
        assert_eq!(rows, [(1, "huge.bin".to_string()), (0, "big.bin".to_string()), (1, "big.bin".to_string())]);
        let by_name = search(&places, "ext:bin", NO_DATES, (By::Name, false), 2, &cancel).unwrap();
        let names: Vec<String> = by_name.rows.iter().map(|&(k, id)| places[k as usize].ix.name(id)).collect();
        assert_eq!(names, ["big.bin", "big.bin", "huge.bin"]);
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(search(&places, "ext:bin", NO_DATES, (By::Size, true), 3, &cancel).is_none());
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }
}
