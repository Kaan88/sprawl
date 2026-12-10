//! What the Search page searches, and one search over it: no window, no drawing.
//!
//! The search itself is Sprawl's own: [`sprawl_core::query::Query`] reads the box,
//! [`CompactIndex`] holds a place's names, sizes and times, and its `search` and `sort` do the
//! work, as in the WinUI front end's Search tab (`search_more.rs`, the places that are not the
//! scan on screen). A place here is a folder given on the command line, read now, or the
//! newest saved scan of each root, as the WinUI front end loads them for Search.
//!
//! Deliberately not here: reading whole drives ("Also search"), the `dc:` and `da:` words'
//! reads of each match's times, and anything that deletes, renames or moves. Nothing in this
//! file writes to a disk.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::SystemTime;

use sprawl_core::compact::{CompactIndex, SortBy};
use sprawl_core::query::Query;
use sprawl_shell::settings::Settings;

/// One searchable place: a folder read now, or a saved scan.
pub struct Place {
    pub ix: Arc<CompactIndex>,
    /// Its root, as scanned.
    pub root: PathBuf,
    /// From a saved scan: when that scan was made.
    pub saved: Option<SystemTime>,
    /// Folders the read could not open.
    pub errors: u64,
}

impl Place {
    /// Items in it, its root not counted.
    pub fn items(&self) -> u64 {
        self.ix.len().saturating_sub(1) as u64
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
    Ok(Place { ix: Arc::new(CompactIndex::build(&tree)), root: tree.root_path.clone(), saved: None, errors: tree.errors })
}

/// The places to read at start: each folder given, or with none given the newest full saved
/// scan of each root, when the user keeps scan history (`snapshots`) and Search may use it
/// (`searchSnapshots`, three roots unless changed). The same choice the WinUI front end makes
/// for its Search tab when no scan is on screen.
pub fn pending(folders: &[PathBuf], settings: &Settings, profile: bool) -> Vec<Pending> {
    pending_with(folders, profile, || saved_scans(settings))
}

pub(crate) fn pending_with(folders: &[PathBuf], profile: bool, saved: impl FnOnce() -> Vec<Pending>) -> Vec<Pending> {
    if !folders.is_empty() {
        return folders
            .iter()
            .map(|f| {
                let folder = f.clone();
                Pending {
                    label: f.display().to_string(),
                    read: Box::new(move || {
                        let skips = if profile { sprawl_advisor::exclusions::configured() } else { Vec::new() };
                        scan(&folder, &skips)
                    }),
                }
            })
            .collect();
    }
    if profile { saved() } else { Vec::new() }
}

fn saved_scans(settings: &Settings) -> Vec<Pending> {
    let count = sprawl_advisor::tuning::get(&sprawl_advisor::tuning::SEARCH_SNAPSHOTS) as usize;
    if settings.bool("snapshots") != Some(true) || count == 0 {
        return Vec::new();
    }
    let Some(base) = sprawl_advisor::history::base_dir() else { return Vec::new() };
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let mut newest: Vec<sprawl_advisor::history::Entry> = Vec::new();
    for e in sprawl_advisor::history::list(&base).into_iter().rev().filter(|e| e.full) {
        if !newest.iter().any(|n| norm(&n.root) == norm(&e.root)) {
            newest.push(e);
        }
    }
    newest.truncate(count);
    newest
        .into_iter()
        .map(|e| Pending {
            label: format!("{} (saved {})", e.root.display(), sprawl_shell::format::fmt_time(e.taken)),
            read: Box::new(move || {
                let tree = sprawl_advisor::history::load(&e).map_err(|x| x.to_string())?;
                Ok(Place { ix: Arc::new(CompactIndex::build(&tree)), root: e.root.clone(), saved: Some(e.taken), errors: tree.errors })
            }),
        })
        .collect()
}

/// The answer to one search.
#[derive(Default)]
pub struct Hits {
    /// Which search it answers: the newest one asked for wins, older answers are dropped.
    pub gen: u64,
    /// (place, item) in the sort order, at most the Search tab's cap (`searchMaxHits`).
    pub rows: Vec<(u32, u32)>,
    /// How many matched in all, files and folders, and the files' bytes.
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    /// The first word the box could not understand, in the query's own words.
    pub error: Option<String>,
}

impl Hits {
    pub fn total(&self) -> u64 {
        self.files + self.folders
    }
}

/// One merge key: what a row is ordered by across places.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Size(u64),
    Time(Option<SystemTime>),
    Text(u8, String, String),
}

fn key(ix: &CompactIndex, id: u32, by: SortBy, desc: bool) -> Key {
    match by {
        SortBy::Size => Key::Size(ix.size(id)),
        SortBy::Modified => Key::Time(ix.modified(id)),
        // folders before files whichever way round, as `CompactIndex::sort` orders one place
        SortBy::Name => Key::Text(u8::from(ix.is_dir(id) == desc), ix.name(id).to_lowercase(), String::new()),
        SortBy::Folder => {
            let folder = ix.path_of(id).parent().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
            Key::Text(0, folder, ix.name(id).to_lowercase())
        }
    }
}

/// Searches every place for `text` and orders the matches. `None` when `cancel` was set on
/// the way (a newer search has started).
pub fn search(places: &[Arc<Place>], text: &str, (by, desc): (SortBy, bool), gen: u64, cancel: &AtomicBool) -> Option<Hits> {
    let q = Query::parse(text);
    let mut hits = Hits { gen, ..Hits::default() };
    if q.is_empty() {
        return Some(hits);
    }
    if let Some(e) = q.errors().first() {
        hits.error = Some(e.clone());
        return Some(hits);
    }
    let mut lists: Vec<Vec<u32>> = Vec::with_capacity(places.len());
    for p in places {
        let mut ids = p.ix.search(&q, cancel)?;
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        for &id in &ids {
            if p.ix.is_dir(id) {
                hits.folders += 1;
            } else {
                hits.files += 1;
                hits.bytes += p.ix.size(id);
            }
        }
        p.ix.sort(&mut ids, by, desc);
        lists.push(ids);
    }
    let cap = sprawl_advisor::tuning::get(&sprawl_advisor::tuning::SEARCH_MAX_HITS) as usize;
    if lists.len() == 1 {
        hits.rows = lists[0].iter().take(cap).map(|&id| (0, id)).collect();
        return Some(hits);
    }
    // several places: the first `cap` of the sorted lists, merged in the same order
    let mut pos = vec![0usize; lists.len()];
    let head = |k: usize, at: usize| lists[k].get(at).map(|&id| key(&places[k].ix, id, by, desc));
    let mut heads: Vec<Option<Key>> = (0..lists.len()).map(|k| head(k, 0)).collect();
    while hits.rows.len() < cap {
        let mut best: Option<usize> = None;
        for k in 0..lists.len() {
            let Some(h) = &heads[k] else { continue };
            let better = match best.and_then(|b| heads[b].as_ref()) {
                None => true,
                Some(b) => {
                    if desc {
                        h > b
                    } else {
                        h < b
                    }
                }
            };
            if better {
                best = Some(k);
            }
        }
        let Some(k) = best else { break };
        hits.rows.push((k as u32, lists[k][pos[k]]));
        pos[k] += 1;
        heads[k] = head(k, pos[k]);
        if hits.rows.len().is_multiple_of(4096) && cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
    }
    Some(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let all = search(std::slice::from_ref(&place), "file:", (SortBy::Size, true), 7, &cancel).unwrap();
        assert_eq!((all.gen, all.files, all.folders, all.bytes), (7, 3, 0, 5400));
        let names: Vec<String> = all.rows.iter().map(|&(_, id)| place.ix.name(id)).collect();
        assert_eq!(names, ["big.bin", "report.txt", "notes.md"]);
        let some = search(std::slice::from_ref(&place), "ext:txt", (SortBy::Size, true), 8, &cancel).unwrap();
        assert_eq!((some.files, some.rows.len()), (1, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_box_finds_nothing_and_a_word_not_understood_is_reported_not_searched() {
        let dir = fixture("two");
        let place = Arc::new(scan(&dir, &[]).unwrap());
        let cancel = AtomicBool::new(false);
        let none = search(std::slice::from_ref(&place), "  ", (SortBy::Size, true), 1, &cancel).unwrap();
        assert!(none.rows.is_empty() && none.error.is_none());
        let bad = search(std::slice::from_ref(&place), "dm:2026-13", (SortBy::Size, true), 2, &cancel).unwrap();
        assert!(bad.rows.is_empty() && bad.error.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_places_are_merged_in_the_sort_order_and_a_cancelled_search_answers_nothing() {
        let (a, b) = (fixture("three-a"), fixture("three-b"));
        std::fs::write(b.join("huge.bin"), vec![b'x'; 9000]).unwrap();
        let places = [Arc::new(scan(&a, &[]).unwrap()), Arc::new(scan(&b, &[]).unwrap())];
        let cancel = AtomicBool::new(false);
        let hits = search(&places, "ext:bin", (SortBy::Size, true), 1, &cancel).unwrap();
        let rows: Vec<(u32, String)> = hits.rows.iter().map(|&(k, id)| (k, places[k as usize].ix.name(id))).collect();
        assert_eq!(rows, [(1, "huge.bin".to_string()), (0, "big.bin".to_string()), (1, "big.bin".to_string())]);
        let by_name = search(&places, "ext:bin", (SortBy::Name, false), 2, &cancel).unwrap();
        let names: Vec<String> = by_name.rows.iter().map(|&(k, id)| places[k as usize].ix.name(id)).collect();
        assert_eq!(names, ["big.bin", "big.bin", "huge.bin"]);
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(search(&places, "ext:bin", (SortBy::Size, true), 3, &cancel).is_none());
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }
}
