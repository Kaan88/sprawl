//! The Search scope, reads and result ordering across drives and saved scans.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use sprawl_core::compact::{CompactIndex, SortBy};
use sprawl_core::search::Query;
use sprawl_core::Tree;

use crate::format::{fmt_time, plural, thousands};

/// Matches from other drives kept at most (the first ones in the sort order): 100,000 unless
/// the user changed it (Settings > Search, `searchMaxHits`).
pub fn max_hits() -> usize {
    sprawl_advisor::tuning::get(&sprawl_advisor::tuning::SEARCH_MAX_HITS) as usize
}
/// What the status adds when other drives have more matches than are listed: the list is the
/// first `shown` of all `total` in the sort order on screen (a sort orders every match before the
/// cap is taken, so another sort lists others).
pub fn capped_note(shown: usize, total: usize) -> String {
    capped_note_in(shown, total, "on other drives")
}

pub(crate) fn capped_note_in(shown: usize, total: usize, where_: &str) -> String {
    if shown > 0 && total > shown {
        format!("; showing the first {} of {} {where_}", thousands(shown as u64), thousands(total as u64))
    } else {
        String::new()
    }
}

/// A place that isn't the scan on screen, as a search-only index.
pub struct Place {
    pub volume: Option<crate::drives::VolumeStamp>,
    pub ix: Arc<CompactIndex>,
    /// From a saved scan: its date.
    pub as_of: Option<SystemTime>,
    /// When it was read (or loaded).
    pub read_at: SystemTime,
    /// Folders it could not read.
    pub errors: u64,
    /// The drive it is ("D:\"); None for a saved scan.
    pub drive: Option<String>,
}

impl Place {
    /// The item `id`, if it is one of this place's.
    fn has(&self, id: usize) -> bool {
        id < self.ix.len()
    }
}

/// A drive or saved scan being read.
struct Reading {
    label: String,
    drive: Option<String>,
    started: Instant,
    progress: Option<Arc<sprawl_core::Progress>>,
    rx: Receiver<Result<Place, String>>,
}

struct DriveRead {
    started: Instant,
    gaps: Arc<[String]>,
}

type StripEntry = (&'static str, String, Option<String>);

type PlaceLists = Vec<Vec<u32>>;
type PlaceRows = Vec<(usize, usize)>;

/// Every place's matches sorted, the capped rows merged, and the total matches.
pub type CappedHits = (PlaceLists, PlaceRows, usize);

/// The other drives and saved scans available to Search.
#[derive(Default)]
pub struct Places {
    /// Never reused: a row's place number always means the same place (None: gone).
    places: Vec<Option<Arc<Place>>>,
    /// Freshness and coverage of each published drive read.
    drive_reads: BTreeMap<usize, DriveRead>,
    snapshots_tried: bool,
    reading: Vec<Reading>,
    /// Reads that failed: (drive or label, why).
    failed: Vec<(String, String)>,
    /// Drives switched on (read, being read, or failed) and the ones switched off; both
    /// remembered between runs (`searchDrivesOn`, `searchDrivesOff`).
    drives_on: BTreeSet<String>,
    drives_off: BTreeSet<String>,
    remembered: bool,
    /// What was deleted from the places, as (slot, run of ids): gone from the rows and from
    /// every later search, though the places keep what they read.
    gone: Vec<(usize, std::ops::Range<u32>)>,
}

impl Places {
    /// The slot indices identify places. A vacant slot stays vacant.
    pub fn slots(&self) -> &[Option<Arc<Place>>] {
        &self.places
    }

    pub fn read_started(&self, slot: usize) -> Option<Instant> {
        self.drive_reads.get(&slot).map(|read| read.started)
    }

    /// Normalized paths of failed directory listings in this read.
    pub fn read_gaps(&self, slot: usize) -> Arc<[String]> {
        self.drive_reads.get(&slot).map_or_else(Arc::default, |read| read.gaps.clone())
    }

    pub fn drives_on(&self) -> &BTreeSet<String> {
        &self.drives_on
    }

    /// Deleted item ranges for a worker's snapshot of these slots.
    pub fn gone_ranges(&self) -> &[(usize, std::ops::Range<u32>)] {
        &self.gone
    }

    pub fn place(&self, k: usize) -> Option<&Place> {
        self.places.get(k).and_then(|p| p.as_deref())
    }

    /// Place `k` and its item `id`, if both still exist.
    pub fn item(&self, k: usize, id: usize) -> Option<(&CompactIndex, u32)> {
        let p = self.place(k).filter(|p| p.has(id))?;
        if self.is_gone(k, id as u32) {
            return None;
        }
        Some((&p.ix, id as u32))
    }

    /// The item was deleted from the disk by Sprawl since the place was read.
    fn is_gone(&self, k: usize, id: u32) -> bool {
        self.gone.iter().any(|(pk, r)| *pk == k && r.contains(&id))
    }

    /// Items in every place (their roots not counted).
    pub fn items_searched(&self) -> u64 {
        self.places.iter().flatten().map(|p| p.ix.len().saturating_sub(1) as u64).sum()
    }

    /// The other drives switched on, `D:` style.
    pub fn on_list(&self) -> Vec<String> {
        self.drives_on.iter().map(|d| d.trim_end_matches('\\').to_string()).collect()
    }

    pub fn is_reading(&self) -> bool {
        !self.reading.is_empty()
    }

    /// The drives and saved scans being read now, by name (for the activity indicator).
    pub fn reading_now(&self) -> Vec<String> {
        self.reading.iter().map(|r| r.label.clone()).collect()
    }

    pub fn has_places(&self) -> bool {
        self.places.iter().any(Option::is_some)
    }

    /// Load the remembered drive lists on first open. The callback runs only on the first
    /// initialization. The caller can keep the current generation and picks.
    pub fn initialize_scope(&mut self, drives: impl FnOnce() -> (BTreeSet<String>, BTreeSet<String>)) {
        if !self.remembered {
            self.remembered = true;
            (self.drives_on, self.drives_off) = drives();
        }
    }

    /// Mark the scope initialized before reconciling a settings change. The marker itself
    /// leaves the generation and picks alone. Follow with the drive removals and scope reset.
    pub fn mark_scope_remembered(&mut self) {
        self.remembered = true;
    }

    /// True when the caller should load saved scans, once when enabled and the cap permits it.
    /// Either way, the caller can keep the current generation and picks.
    pub fn try_saved_scans(&mut self, snapshots: Option<bool>, count: usize) -> bool {
        let skip = self.snapshots_tried || snapshots != Some(true) || count == 0;
        self.snapshots_tried = true;
        !skip
    }

    pub fn pending_reads(&self) -> usize {
        self.reading.len()
    }

    /// A read that was already running when a rename completed can contain the old
    /// name. Keep its last published index and allow a fresh read of the drive.
    pub fn cancel_overlapping_drive_reads(&mut self, changed: &[PathBuf]) {
        let changed: Vec<_> = changed.iter().map(|path| norm(path)).collect();
        self.reading.retain(|read| {
            let overlaps = read.drive.as_deref().is_some_and(|drive| overlaps_roots(&norm(Path::new(drive)), &changed));
            if overlaps {
                if let Some(progress) = &read.progress { progress.cancel(); }
            }
            !overlaps
        });
    }

    /// Drives to read for the remembered scope.
    pub fn drives_to_read(&self, fixed: &[String], cur: Option<&str>) -> Vec<String> {
        let busy = |d: &str| {
            self.reading.iter().any(|r| r.drive.as_deref() == Some(d))
                || self.places.iter().flatten().any(|p| p.drive.as_deref() == Some(d))
                || self.failed.iter().any(|f| f.0 == d)
        };
        drives_to_read(fixed, cur, false, &self.drives_on, &self.drives_off, &busy)
    }

    /// Queue the saved scans selected when Search opens. Keep the current generation and
    /// picks until a read completes and [`Self::poll_reading`] asks for invalidation.
    pub fn read_saved(&mut self, newest: Vec<sprawl_advisor::history::Entry>) {
        for e in newest {
            let (tx, rx) = channel();
            let label = format!("{} (saved {})", e.root.display(), fmt_time(e.taken));
            std::thread::spawn(move || {
                let r = sprawl_advisor::history::load(&e).map_err(|x| x.to_string()).map(|t| {
                    let ix = Arc::new(CompactIndex::build(&t));
                    Place { volume: None, ix, as_of: Some(e.taken), read_at: SystemTime::now(), errors: t.errors, drive: None }
                });
                let _ = tx.send(r);
            });
            self.reading.push(Reading { label, drive: None, started: Instant::now(), progress: None, rx });
        }
    }

    /// True when a drive read started and the caller should refresh its status. Keep the old
    /// index, generation and picks until [`Self::poll_reading`] asks for invalidation.
    pub fn read_drive(&mut self, root: String) -> bool {
        let path = std::path::PathBuf::from(&root);
        self.read_drive_using(root, sprawl_advisor::exclusions::configured, crate::drives::volume_stamp, move |progress| sprawl_core::scan_auto(&path, progress))
    }

    #[doc(hidden)]
    pub fn read_drive_using(&mut self, root: String, exclusions: impl FnOnce() -> Vec<std::path::PathBuf> + Send + 'static, mut stamp: impl FnMut(&Path) -> Option<crate::drives::VolumeStamp> + Send + 'static, read: impl FnOnce(&sprawl_core::Progress) -> std::io::Result<sprawl_core::Tree> + Send + 'static) -> bool {
        if self.reading.iter().any(|r| r.drive.as_deref() == Some(&root)) {
            return false;
        }
        self.failed.retain(|f| f.0 != root);
        let progress = sprawl_core::Progress::new();
        progress.track_read_gaps();
        let started = Instant::now();
        let (tx, rx) = channel();
        let (p2, r2) = (progress.clone(), root.clone());
        std::thread::spawn(move || {
            if p2.is_cancelled() { return; }
            p2.set_exclusions(&exclusions());
            if p2.is_cancelled() { return; }
            let path = Path::new(&r2);
            let before = stamp(path);
            let tree = read(&p2);
            let r = match tree {
                // switched off meanwhile: nobody waits for it
                _ if p2.is_cancelled() => return,
                Ok(t) => {
                    let after = stamp(path);
                    if before != after {
                        let _ = tx.send(Err("The drive changed while reading it.".into()));
                        return;
                    }
                    let Some(ix) = CompactIndex::build_live_until(&t, || !p2.is_cancelled()) else { return };
                    let ix = Arc::new(ix);
                    Ok(Place { volume: after, ix, as_of: None, read_at: SystemTime::now(), errors: t.errors, drive: Some(r2) })
                }
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send(r);
        });
        self.reading.push(Reading { label: root.clone(), drive: Some(root), started, progress: Some(progress), rx });
        true
    }

    /// Discard saved scans that overlap the scan on screen. On true the caller must bump the
    /// generation and invalidate picks before using results again.
    #[must_use = "discarding a place requires a generation bump and pick invalidation"]
    pub fn forget_covered(&mut self, cur: &str) -> bool {
        let mut gone = false;
        for slot in self.places.iter_mut() {
            if let Some(p) = slot {
                let r = norm(p.ix.root_path());
                if p.as_of.is_some() && (within(cur, &r) || within(&r, cur)) {
                    *slot = None;
                    gone = true;
                }
            }
        }
        gone
    }

    /// Collect one completed read. On true the caller must bump the generation and invalidate
    /// picks, even on a failed read. On false the read is pending and stays in place.
    #[must_use = "completing a read requires a generation bump and pick invalidation"]
    pub fn poll_reading(&mut self, i: usize) -> bool {
        match self.reading[i].rx.try_recv() {
            Err(TryRecvError::Empty) => false,
            got => {
                let r = self.reading.remove(i);
                let key = r.drive.clone().unwrap_or_else(|| r.label.clone());
                match got {
                    Ok(Ok(p)) => {
                        // a drive read again replaces what it had
                        if let Some(d) = &p.drive {
                            for (k, slot) in self.places.iter_mut().enumerate() {
                                if slot.as_ref().is_some_and(|q| q.drive.as_ref() == Some(d)) {
                                    *slot = None;
                                    self.drive_reads.remove(&k);
                                }
                            }
                            let gaps = r.progress.map_or_else(Arc::default, |progress| {
                                progress.read_gaps().iter().map(|path| norm(path)).collect()
                            });
                            self.drive_reads.insert(self.places.len(), DriveRead { started: r.started, gaps });
                        }
                        self.places.push(Some(Arc::new(p)));
                    }
                    Ok(Err(why)) => self.failed.push((key, why)),
                    Err(_) => self.failed.push((key, "the read stopped".into())),
                }
                true
            }
        }
    }

    /// Remember the new scope and discard saved scans after the caller has dropped the removed
    /// drives. Always returns true: clear the old results, then bump the generation and
    /// invalidate picks, even when the saved-scan slots were already empty.
    #[must_use = "resetting scope requires a generation bump and pick invalidation"]
    pub fn reset_scope(&mut self, on: BTreeSet<String>, off: BTreeSet<String>) -> bool {
        self.drives_on = on;
        self.drives_off = off;
        self.reset_saved_scans();
        true
    }

    pub fn reset_saved_scans(&mut self) {
        self.reading.retain(|r| r.drive.is_some());
        for p in &mut self.places {
            if p.as_ref().is_some_and(|p| p.drive.is_none()) { *p = None; }
        }
        self.snapshots_tried = false;
    }

    /// The drive lists changed (Search in, Settings): each drive switched off is dropped (its
    /// read stopped, its place and failure gone), then the new lists are kept and the saved
    /// scans go, to be chosen again with the new lists. Always returns true: clear the old
    /// results, then bump the generation and invalidate picks.
    #[must_use = "reconciling the scope requires a generation bump and pick invalidation"]
    pub fn reconcile(&mut self, on: BTreeSet<String>, off: BTreeSet<String>) -> bool {
        let disabled: Vec<String> = self.drives_on.difference(&on).cloned().collect();
        for d in disabled {
            let _ = self.drop_drive(&d);
        }
        self.reset_scope(on, off)
    }

    /// Drive `root` switched off: its read is stopped and forgotten, its place and failure go.
    /// Always returns true: the caller must bump the generation and invalidate picks for each
    /// drive removed from the scope, even when it had no index.
    #[must_use = "dropping a drive requires a generation bump and pick invalidation"]
    pub fn drop_drive(&mut self, root: &str) -> bool {
        for r in self.reading.iter().filter(|r| r.drive.as_deref() == Some(root)) {
            if let Some(p) = &r.progress {
                p.cancel();
            }
        }
        // the receiver goes with it: whatever the read sends now is dropped
        self.reading.retain(|r| r.drive.as_deref() != Some(root));
        self.failed.retain(|f| f.0 != root);
        for (k, slot) in self.places.iter_mut().enumerate() {
            if slot.as_ref().is_some_and(|p| p.drive.as_deref() == Some(root)) {
                *slot = None;
                self.drive_reads.remove(&k);
            }
        }
        true
    }

    /// Record a verified deleted item range after removing it from the cached results.
    /// True tells the caller to clear picks, recount the results and refresh the rows after
    /// the batch. Keep the generation: the slot and all remaining item IDs still identify the
    /// same items.
    #[must_use = "recording a deleted range requires clearing picks and refreshing results"]
    pub fn record_gone(&mut self, slot: usize, range: std::ops::Range<u32>) -> bool {
        self.gone.push((slot, range));
        true
    }

    /// The proposed drive lists after toggling `root`, for the caller to persist.
    pub fn toggle_drive(&self, root: String) -> (BTreeSet<String>, BTreeSet<String>) {
        let enabled = !self.drives_on.contains(&root);
        self.drive_choice(root, enabled)
    }

    pub fn drive_choice(&self, root: String, enabled: bool) -> (BTreeSet<String>, BTreeSet<String>) {
        let mut on = self.drives_on.clone();
        let mut off = self.drives_off.clone();
        if !enabled {
            on.remove(&root);
            off.insert(root);
        } else {
            off.remove(&root);
            on.insert(root);
        }
        (on, off)
    }

    /// The drive strip's entries and note, from the scans and reads on hand.
    pub fn strip(&self, tree: Option<&Tree>, offer: &[String]) -> (Vec<StripEntry>, String) {
        // (kind, text, the drive a button acts on)
        let mut entries: Vec<StripEntry> = Vec::new();
        if let Some(t) = tree {
            entries.push(("scan", format!("This scan: {}", t.root_path.display()), None));
        }
        for p in self.places.iter().flatten() {
            let root = p.ix.root_path().display().to_string();
            let errs = if p.errors > 0 { format!(", {} unreadable", thousands(p.errors)) } else { String::new() };
            let items = plural(p.ix.len().saturating_sub(1) as u64, "item");
            match (&p.as_of, &p.drive) {
                (Some(t), _) => entries.push(("saved", format!("{root}: saved scan of {} ({items})", fmt_time(*t)), None)),
                (None, Some(d)) => {
                    let again = self.reading.iter().any(|r| r.drive.as_ref() == Some(d));
                    let kind = if again { "rereading" } else { "read" };
                    entries.push((kind, format!("{root}: read {} ({items}{errs})", fmt_time(p.read_at)), Some(d.clone())));
                }
                (None, None) => {}
            }
        }
        // the drives being read, on one line
        let reading: Vec<String> = self
            .reading
            .iter()
            // a drive read again shows on its entry above
            .filter(|r| !r.drive.as_ref().is_some_and(|d| self.places.iter().flatten().any(|p| p.drive.as_ref() == Some(d))))
            .map(reading_label)
            .collect();
        if !reading.is_empty() {
            entries.push(("reading", format!("Reading {}", reading.join("   ·   ")), None));
        }
        for (what, why) in &self.failed {
            let d = self.drives_on.contains(what).then(|| what.clone());
            entries.push(("failed", format!("{what} could not be read: {why}"), d));
        }
        let left_out: Vec<&str> = offer.iter().filter(|d| !self.drives_on.contains(*d)).map(String::as_str).collect();
        let mut note = if left_out.is_empty() { String::new() } else { format!("Not included: {}.", left_out.join(", ")) };
        note += "  Removable and network drives are not offered. New files show after a drive is read again.";
        if self.is_reading() && !sprawl_core::is_elevated() {
            note += "  Read folder by folder; as administrator it takes seconds.";
        }
        (entries, note)
    }

    /// The current scope shown beside the search chips.
    pub fn drive_label(&self, offer: &[String], has_scan: bool) -> String {
        let on: Vec<String> = offer.iter().filter(|d| self.drives_on.contains(*d)).map(|d| d.trim_end_matches('\\').to_string()).collect();
        match (has_scan, on.is_empty()) {
            (true, true) => "this scan".to_string(),
            (true, false) => format!("this scan + {}", on.join(", ")),
            (false, false) => on.join(", "),
            (false, true) => "nothing yet".to_string(),
        }
    }

    /// Append a fixture place before publishing results or picks. Slots are append-only and
    /// a vacant slot is never reused.
    #[doc(hidden)]
    pub fn push_place_for_test(&mut self, place: Arc<Place>) {
        self.places.push(Some(place));
    }

    /// Queue a fixture read. Complete or cancel it through the same methods as a real read.
    #[doc(hidden)]
    pub fn queue_read_for_test(&mut self, label: String, drive: Option<String>, progress: Option<Arc<sprawl_core::Progress>>, rx: Receiver<Result<Place, String>>) {
        self.reading.push(Reading { label, drive, started: Instant::now(), progress, rx });
    }
}

/// "D:\ 1,234,567 items", or "C:\ (saved 12 Nov)".
fn reading_label(r: &Reading) -> String {
    match &r.progress {
        Some(p) if p.items() > 0 => format!("{} {}", r.label, plural(p.items(), "item")),
        Some(_) => format!("{} starting", r.label),
        None => r.label.clone(),
    }
}

pub fn norm(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches('\\').to_lowercase()
}

/// `a` is `b` or inside it.
pub fn within(a: &str, b: &str) -> bool {
    a == b || a.strip_prefix(b).is_some_and(|r| r.starts_with('\\')) || (b.len() == 2 && a.starts_with(b))
}

/// The items of `ix` inside folder `cur` (lower case, no trailing `\`), as an id range (a
/// folder and what is inside it are one run of ids); None when `cur` is not in it.
pub fn covered(ix: &CompactIndex, cur: &str) -> Option<std::ops::Range<u32>> {
    covered_until(ix, cur, || true).flatten()
}

/// The covered range, with an outer None when traversal was cancelled.
pub fn covered_until(ix: &CompactIndex, cur: &str, wanted: impl Fn() -> bool) -> Option<Option<std::ops::Range<u32>>> {
    let root = norm(ix.root_path());
    if !within(cur, &root) {
        return Some(None);
    }
    let n = ix.len() as u32;
    let rel = cur.get(root.len()..).unwrap_or("").trim_start_matches('\\');
    let mut id = 0u32;
    for comp in rel.split('\\').filter(|c| !c.is_empty()) {
        let d = ix.depth(id);
        let mut j = id + 1;
        let mut found = None;
        while j < n && ix.depth(j) > d {
            if (j - id - 1).is_multiple_of(4096) && !wanted() {
                return None;
            }
            if ix.parent(j) == Some(id) && ix.name(j).to_lowercase() == comp {
                found = Some(j);
                break;
            }
            j += 1;
        }
        let Some(found) = found else { return Some(None) };
        id = found;
    }
    let d = ix.depth(id);
    let mut end = id + 1;
    while end < n && ix.depth(end) > d {
        if (end - id - 1).is_multiple_of(4096) && !wanted() {
            return None;
        }
        end += 1;
    }
    Some(Some(id..end))
}

/// The scan root used to exclude overlapping search places.
pub fn current_root(tree: Option<&Tree>) -> Option<String> {
    tree.filter(|t| t.root_path.as_os_str() != sprawl_core::MULTIPLE).map(|t| norm(&t.root_path))
}

/// Every path covered by the unfiltered scan on screen.
pub fn current_roots(tree: Option<&Tree>) -> Vec<String> {
    tree.map_or_else(Vec::new, |tree| tree.component_roots().iter().map(|path| norm(path)).collect())
}

pub fn overlaps_roots(path: &str, roots: &[String]) -> bool {
    roots.iter().any(|root| within(path, root) || within(root, path))
}

/// Fixed drives offered beyond the scan on screen.
pub fn offered_drives(fixed: Vec<String>, cur: Option<&str>) -> Vec<String> {
    fixed.into_iter().filter(|d| cur.is_none_or(|c| norm(Path::new(d)) != c)).collect()
}

pub fn offered_drives_for_roots(fixed: Vec<String>, roots: &[String]) -> Vec<String> {
    fixed.into_iter().filter(|d| !roots.contains(&norm(Path::new(d)))).collect()
}

/// A row's value for the sort, comparable across places (and with the scan's rows), the way
/// [`CompactIndex::sort`] orders one place.
#[derive(PartialEq, Eq, PartialOrd, Ord, Debug, Clone)]
pub enum SortVal {
    Num(u64),
    Time(Option<SystemTime>),
    /// (the folder's path, then the name), lower case
    Text(String, String),
    /// By name: folders first whichever way round (see [`name_group`]), then the name, lower case
    Name(u8, String),
}

/// The part of a name sort's key that puts folders before files. The sort takes the biggest key
/// first when `desc`, so a folder is the biggest group then; the names inside a group run A-Z or
/// Z-A as the key does.
pub fn name_group(is_dir: bool, desc: bool) -> u8 {
    u8::from(is_dir == desc)
}

pub fn compact_val(ix: &CompactIndex, id: u32, by: SortBy, desc: bool) -> SortVal {
    match by {
        SortBy::Size => SortVal::Num(ix.size(id)),
        SortBy::Modified => SortVal::Time(ix.modified(id)),
        SortBy::Name => SortVal::Name(name_group(ix.is_dir(id), desc), ix.name(id).to_lowercase()),
        SortBy::Folder => SortVal::Text(ix.parent(id).map(|p| ix.path_of(p).to_string_lossy().to_lowercase()).unwrap_or_default(), ix.name(id).to_lowercase()),
    }
}

/// The same for a node of the scan on screen, so its rows and other drives' rows merge.
pub fn scan_val(t: &sprawl_core::Tree, n: usize, by: SortBy, desc: bool) -> SortVal {
    let x = &t.nodes[n];
    match by {
        SortBy::Size => SortVal::Num(x.size),
        SortBy::Modified => SortVal::Time(x.modified),
        SortBy::Name => SortVal::Name(name_group(x.is_dir, desc), x.name.to_lowercase()),
        SortBy::Folder => SortVal::Text(x.parent.map(|p| t.path_of(p).to_string_lossy().to_lowercase()).unwrap_or_default(), x.name.to_lowercase()),
    }
}

/// The first `cap` of several sorted lists, merged in the same order (`desc`: biggest key
/// first). Equal keys keep the list order.
pub fn merge_capped<K: Ord>(lists: &[Vec<u32>], key: impl Fn(usize, u32) -> K, desc: bool, cap: usize) -> Vec<(usize, usize)> {
    merge_capped_until(lists, key, desc, cap, || false).expect("never cancelled")
}

/// Merge sorted lists, checking for cancellation before each batch of rows.
pub fn merge_capped_until<K: Ord>(lists: &[Vec<u32>], key: impl Fn(usize, u32) -> K, desc: bool, cap: usize, stop: impl Fn() -> bool) -> Option<Vec<(usize, usize)>> {
    let mut pos = vec![0usize; lists.len()];
    let mut heads: Vec<Option<K>> = lists.iter().enumerate().map(|(k, l)| l.first().map(|&id| key(k, id))).collect();
    let mut out = Vec::new();
    while out.len() < cap {
        if out.len().is_multiple_of(4096) && stop() {
            return None;
        }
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
        out.push((k, lists[k][pos[k]] as usize));
        pos[k] += 1;
        heads[k] = lists[k].get(pos[k]).map(|&id| key(k, id));
    }
    Some(out)
}

/// Every slot's matches sorted, and the first MAX_HITS of them merged.
pub fn sort_and_cap(places: &[Option<Arc<Place>>], mut all: Vec<Vec<u32>>, (by, desc): (SortBy, bool), cancel: &AtomicBool) -> Option<(PlaceLists, PlaceRows)> {
    for (k, hits) in all.iter_mut().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if let Some(p) = places.get(k).and_then(|p| p.as_ref()) {
            p.ix.sort(hits, by, desc);
        }
    }
    let shown = merge_capped(&all, |k, id| places[k].as_ref().map(|p| compact_val(&p.ix, id, by, desc)), desc, max_hits());
    Some((all, shown))
}

/// Search all places, leave out overlaps with the scan, and take the cap in the current order.
pub fn search_places(places: &[Option<Arc<Place>>], gone: &[(usize, std::ops::Range<u32>)], cur: Option<&str>, q: &Query, (by, desc): (SortBy, bool), cancel: &AtomicBool) -> Option<CappedHits> {
    let mut all: Vec<Vec<u32>> = Vec::with_capacity(places.len());
    for (slot, p) in places.iter().enumerate() {
        let Some(p) = p else {
            all.push(Vec::new());
            continue;
        };
        let mut v = p.ix.search(q, cancel)?;
        // what the scan on screen already shows is left out
        if let Some(r) = cur.and_then(|c| covered(&p.ix, c)) {
            v.retain(|id| !r.contains(id));
        }
        // what Sprawl deleted since the place was read
        if gone.iter().any(|(k, _)| *k == slot) {
            v.retain(|id| !gone.iter().any(|(k, r)| *k == slot && r.contains(id)));
        }
        all.push(v);
    }
    let total = all.iter().map(Vec::len).sum();
    sort_and_cap(places, all, (by, desc), cancel).map(|(all, shown)| (all, shown, total))
}

/// Merge the scan's matches and the capped matches from other places in table order.
pub fn merge_rows(tree: Option<&Tree>, mine: &[usize], places: &Places, others: &[(usize, usize)], by: SortBy, desc: bool, cmp_names: impl Fn(&str, &str) -> std::cmp::Ordering) -> Vec<(usize, usize)> {
    let len = tree.map_or(0, |t| t.nodes.len());
    let mine: Vec<usize> = mine.iter().copied().filter(|&n| n < len).collect();
    let mut rows = Vec::with_capacity(mine.len() + others.len());
    match tree {
        Some(t) if !others.is_empty() && !mine.is_empty() => {
            let (mut i, mut j) = (0, 0);
            // by folder: both lists are in folder order, so a folder's path is built once
            // for its run of rows, not for every comparison
            let mut mine_dir: (Option<usize>, String) = (None, String::new());
            let mut other_dir: (Option<(usize, u32)>, String) = (None, String::new());
            while i < mine.len() && j < others.len() {
                let (k, n) = others[j];
                let Some((ix, id)) = places.item(k, n) else {
                    j += 1;
                    continue;
                };
                let a = &t.nodes[mine[i]];
                let o = if by == SortBy::Folder {
                    if mine_dir.0 != a.parent || mine_dir.1.is_empty() {
                        mine_dir = (a.parent, a.parent.map(|p| t.path_of(p).to_string_lossy().into_owned()).unwrap_or_default());
                    }
                    let here = ix.parent(id).map(|p| (k, p));
                    if other_dir.0 != here || other_dir.1.is_empty() {
                        other_dir = (here, ix.parent(id).map(|p| ix.path_of(p).to_string_lossy().into_owned()).unwrap_or_default());
                    }
                    // the one comparison both sorts use
                    cmp_names(&mine_dir.1, &other_dir.1).then_with(|| cmp_names(&a.name, &ix.name(id)))
                } else if by == SortBy::Name {
                    // folders first (the same key the lists were sorted by), then the name
                    let group = |dir| name_group(dir, desc);
                    group(a.is_dir).cmp(&group(ix.is_dir(id))).then_with(|| cmp_names(&a.name, &ix.name(id)))
                } else {
                    scan_val(t, mine[i], by, desc).cmp(&compact_val(ix, id, by, desc))
                };
                let mine_first = if desc { o != std::cmp::Ordering::Less } else { o != std::cmp::Ordering::Greater };
                if mine_first {
                    rows.push((mine[i], 0));
                    i += 1;
                } else {
                    rows.push((n, k + 1));
                    j += 1;
                }
            }
            rows.extend(mine[i..].iter().map(|&n| (n, 0)));
            rows.extend(others[j..].iter().filter(|&&(k, n)| places.item(k, n).is_some()).map(|&(k, n)| (n, k + 1)));
        }
        _ => {
            rows.extend(mine.iter().map(|&n| (n, 0)));
            rows.extend(others.iter().filter(|&&(k, n)| places.item(k, n).is_some()).map(|&(k, n)| (n, k + 1)));
        }
    }
    rows
}

/// The drives to read when Search opens: those switched on, or every fixed drive when "every
/// drive" is on, except those switched off, the scan's own drive, and those already read,
/// being read or failed (`busy`).
pub fn drives_to_read(fixed: &[String], cur: Option<&str>, every: bool, on: &BTreeSet<String>, off: &BTreeSet<String>, busy: &dyn Fn(&str) -> bool) -> Vec<String> {
    fixed
        .iter()
        .filter(|d| cur.is_none_or(|c| norm(Path::new(d)) != c))
        .filter(|d| on.contains(*d) || (every && !off.contains(*d)))
        .filter(|d| !busy(d))
        .cloned()
        .collect()
}

pub fn set_list(s: &str) -> BTreeSet<String> {
    s.split(',').map(str::trim).filter(|d| !d.is_empty()).map(str::to_ascii_uppercase).collect()
}

/// The newest full saved scan of each uncovered root, up to the requested count.
pub fn saved_scans(entries: Vec<sprawl_advisor::history::Entry>, cur: Option<&str>, drives_on: &BTreeSet<String>, count: usize) -> Vec<sprawl_advisor::history::Entry> {
    saved_scans_with(entries, cur, drives_on, count, |_| true)
}

/// Select saved scans after checking additional overlap rules for the caller’s live places.
pub fn saved_scans_with(entries: Vec<sprawl_advisor::history::Entry>, cur: Option<&str>, drives_on: &BTreeSet<String>, count: usize, eligible: impl Fn(&str) -> bool) -> Vec<sprawl_advisor::history::Entry> {
    // the newest full snapshot of each root, newest roots first
    let mut newest: Vec<sprawl_advisor::history::Entry> = Vec::new();
    for e in entries.into_iter().rev().filter(|e| e.full) {
        if newest.iter().any(|n| norm(&n.root) == norm(&e.root)) {
            continue;
        }
        let r = norm(&e.root);
        if !eligible(&r) || cur.is_some_and(|c| within(c, &r) || within(&r, c)) {
            continue;
        }
        // a drive read now is newer than any saved scan on it
        if drives_on.iter().any(|d| within(&r, &norm(Path::new(d)))) {
            continue;
        }
        newest.push(e);
    }
    // A covering snapshot owns a nested root when it is at least as recent. Do this
    // before the cap so an older nested snapshot cannot crowd out an independent root.
    let roots: Vec<_> = newest.iter().map(|entry| (norm(&entry.root), entry.taken)).collect();
    let mut at = 0;
    newest.retain(|_| {
        let (root, taken) = &roots[at];
        at += 1;
        !roots.iter().any(|(other, other_taken)| other != root && other_taken >= taken && within(root, other))
    });
    newest.truncate(count);
    newest
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprawl_core::{Node, Tree};
    use std::path::PathBuf;

    #[test]
    fn a_drive_fixture_uses_the_supplied_exclusions_and_reader() {
        let mut places = Places::default();
        let fixture = PathBuf::from(r"Q:\fixture");
        let skip = fixture.join("skip");
        let path = skip.clone();
        let (observed, events) = channel();
        assert!(places.read_drive_using(r"Q:\".into(), move || vec![skip], |_| None, move |progress| {
            observed.send(progress.excludes(&path)).unwrap();
            Ok(tree(r"Q:\fixture", &[("kept.bin", false, 0, 4)]))
        }));
        assert!(events.recv_timeout(std::time::Duration::from_secs(5)).unwrap());
    }

    #[test]
    fn refreshed_drive_slots_keep_the_start_of_their_own_read() {
        let root = r"Q:\";
        let mut places = Places::default();
        for slot in 0..2 {
            let (tx, rx) = channel();
            let stamp = Instant::now() + std::time::Duration::from_secs(slot);
            places.reading.push(Reading { label: root.into(), drive: Some(root.into()), started: stamp, progress: None, rx });
            let p = place(&tree(root, &[]), root).and_then(Arc::into_inner).unwrap();
            tx.send(Ok(p)).unwrap();
            assert!(places.poll_reading(0));
            assert_eq!(places.read_started(slot as usize), Some(stamp));
            if slot > 0 {
                assert_eq!(places.read_started(0), None);
            }
        }
        let _ = places.drop_drive(root);
        assert_eq!(places.read_started(1), None);
    }

    #[test]
    fn a_drive_can_be_cancelled_while_its_worker_resolves_exclusions() {
        let (entered, worker) = channel();
        let (release, resume) = channel();
        let root = r"Q:\";
        let mut places = Places::default();
        assert!(places.read_drive_using(root.into(), move || {
            entered.send(std::thread::current().id()).unwrap();
            let _ = resume.recv_timeout(std::time::Duration::from_secs(2));
            Vec::new()
        }, |_| None, |_| panic!("cancelled read reached its reader")));
        assert_ne!(worker.recv_timeout(std::time::Duration::from_secs(5)).unwrap(), std::thread::current().id());
        let progress = places.reading[0].progress.clone().unwrap();
        assert!(!progress.is_cancelled());
        let _ = places.drop_drive(root);
        assert!(progress.is_cancelled());
        release.send(()).unwrap();
        assert!(!places.is_reading());
    }

    fn tree(root: &str, names: &[(&str, bool, usize, u64)]) -> Tree {
        let mut nodes = vec![Node { name: root.into(), is_dir: true, ..Default::default() }];
        for &(name, dir, parent, size) in names {
            let i = nodes.len();
            nodes.push(Node { name: name.into(), is_dir: dir, size, parent: Some(parent), ..Default::default() });
            nodes[parent].children.push(i);
        }
        let mut t = Tree { volumes: Vec::new(), root_path: PathBuf::from(root), nodes, errors: 0, method: Default::default() };
        t.compute_totals();
        t
    }

    fn place(t: &Tree, drive: &str) -> Option<Arc<Place>> {
        Some(Arc::new(Place { volume: None, ix: Arc::new(CompactIndex::build(t)), as_of: None, read_at: SystemTime::now(), errors: 0, drive: Some(drive.into()) }))
    }

    #[test]
    fn the_first_rows_are_taken_again_in_each_order() {
        // the cap must come from all the matches in the order asked for, not from the rows
        // kept under another order (SRCH-6)
        let d = tree("D:\\", &[("a.txt", false, 0, 5), ("b.txt", false, 0, 50), ("z.txt", false, 0, 1)]);
        let e = tree("E:\\", &[("c.txt", false, 0, 40), ("y.txt", false, 0, 2)]);
        let places = vec![place(&d, "D:\\"), None, place(&e, "E:\\")];
        let all: Vec<Vec<u32>> = places.iter().map(|p| p.as_ref().map_or(Vec::new(), |p| p.ix.search(&Query::parse("file:"), &AtomicBool::new(false)).unwrap())).collect();
        let names = |shown: &[(usize, usize)]| -> Vec<String> { shown.iter().map(|&(k, id)| places[k].as_ref().unwrap().ix.name(id as u32)).collect() };
        // biggest first: the biggest two
        let (all, shown) = sort_and_cap(&places, all, (SortBy::Size, true), &AtomicBool::new(false)).unwrap();
        assert_eq!(names(&shown), ["b.txt", "c.txt", "a.txt", "y.txt", "z.txt"]);
        let capped = merge_capped(&all, |k, id| places[k].as_ref().map(|p| compact_val(&p.ix, id, SortBy::Size, true)), true, 2);
        assert_eq!(names(&capped), ["b.txt", "c.txt"]);
        // by name: the first two names of all of them, not of the biggest two
        let (all, _) = sort_and_cap(&places, all, (SortBy::Name, false), &AtomicBool::new(false)).unwrap();
        let capped = merge_capped(&all, |k, id| places[k].as_ref().map(|p| compact_val(&p.ix, id, SortBy::Name, false)), false, 2);
        assert_eq!(names(&capped), ["a.txt", "b.txt"]);
        // by folder: D:\ then E:\, names within
        let (_, shown) = sort_and_cap(&places, all, (SortBy::Folder, false), &AtomicBool::new(false)).unwrap();
        assert_eq!(names(&shown), ["a.txt", "b.txt", "z.txt", "c.txt", "y.txt"]);
    }

    #[test]
    fn by_name_every_folder_is_above_every_file_in_both_directions() {
        let d = tree("D:\\", &[("b.txt", false, 0, 1), ("Zed", true, 0, 0), ("a.txt", false, 0, 1), ("Alpha", true, 0, 0)]);
        let e = tree("E:\\", &[("c.txt", false, 0, 1), ("Mid", true, 0, 0), ("z.txt", false, 0, 1)]);
        let places = vec![place(&d, "D:\\"), place(&e, "E:\\")];
        let all: Vec<Vec<u32>> = places.iter().map(|p| p.as_ref().map_or(Vec::new(), |p| (1..p.ix.len() as u32).collect())).collect();
        let names = |shown: &[(usize, usize)]| -> Vec<String> { shown.iter().map(|&(k, id)| places[k].as_ref().unwrap().ix.name(id as u32)).collect() };
        let (all, shown) = sort_and_cap(&places, all, (SortBy::Name, false), &AtomicBool::new(false)).unwrap();
        assert_eq!(names(&shown), ["Alpha", "Mid", "Zed", "a.txt", "b.txt", "c.txt", "z.txt"]);
        let (_, shown) = sort_and_cap(&places, all, (SortBy::Name, true), &AtomicBool::new(false)).unwrap();
        assert_eq!(names(&shown), ["Zed", "Mid", "Alpha", "z.txt", "c.txt", "b.txt", "a.txt"], "folders still first, each group reversed");
        // the scan's rows merge with them by the same key: a scan folder between other drives' folders
        let t = tree("C:\\", &[("Beta", true, 0, 0)]);
        for desc in [false, true] {
            let a = scan_val(&t, 1, SortBy::Name, desc);
            let f = compact_val(&places[0].as_ref().unwrap().ix, 1, SortBy::Name, desc);
            let dir_id = (1..places[0].as_ref().unwrap().ix.len() as u32).find(|&i| places[0].as_ref().unwrap().ix.is_dir(i)).unwrap();
            let d = compact_val(&places[0].as_ref().unwrap().ix, dir_id, SortBy::Name, desc);
            // (a folder against a file: the folder is the one that comes first in this direction)
            let folder_first = if desc { a > f } else { a < f };
            assert!(folder_first, "a scan folder is ahead of another drive's file (desc {desc})");
            assert!(if desc { d > f } else { d < f }, "and so is another drive's");
        }
    }

    #[test]
    fn merged_rows_keep_scan_ties_and_skip_stale_hits() {
        let scan = tree("C:\\", &[("a.txt", false, 0, 1), ("z.txt", false, 0, 1)]);
        let drive = tree("D:\\", &[("a.txt", false, 0, 1), ("b.txt", false, 0, 1), ("y.txt", false, 0, 1)]);
        let places = Places { places: vec![None, place(&drive, "D:\\")], gone: vec![(1, 2..3)], ..Default::default() };
        let rows = merge_rows(Some(&scan), &[1, 99, 2], &places, &[(0, 1), (1, 1), (1, 2), (1, 3)], SortBy::Name, false, str::cmp);
        assert_eq!(rows, [(1, 0), (1, 2), (3, 2), (2, 0)]);
    }

    #[test]
    fn the_status_says_how_many_of_how_many_are_listed() {
        assert_eq!(capped_note(100_000, 250_000), "; showing the first 100,000 of 250,000 on other drives");
        assert_eq!(capped_note(5, 5), "");
        assert_eq!(capped_note(0, 0), "");
    }

    #[test]
    fn merging_keeps_order_and_ties() {
        let lists = vec![vec![1, 4, 9], vec![], vec![2, 4, 5]];
        let key = |_k: usize, id: u32| (id, ());
        let m = merge_capped(&lists, |k, id| key(k, id), false, 10);
        assert_eq!(m, [(0, 1), (2, 2), (0, 4), (2, 4), (2, 5), (0, 9)], "a tie keeps the list order");
        assert_eq!(merge_capped(&lists, |k, id| key(k, id), false, 3).len(), 3);
        let rev = vec![vec![9, 4, 1], vec![5, 4, 2]];
        assert_eq!(merge_capped(&rev, |_, id| id, true, 4), [(0, 9), (1, 5), (0, 4), (1, 4)]);
        assert!(merge_capped::<u32>(&[], |_, id| id, false, 5).is_empty());
    }

    #[test]
    fn what_the_scan_covers_is_one_run_of_ids() {
        let t = tree("D:\\", &[("Games", true, 0, 0), ("Steam", true, 1, 0), ("x.vdf", false, 2, 1), ("y.txt", false, 1, 1), ("top.txt", false, 0, 1)]);
        let ix = CompactIndex::build(&t);
        let r = covered(&ix, "d:\\games").unwrap();
        let mut inside: Vec<String> = r.clone().map(|i| ix.name(i)).collect();
        inside.sort();
        assert_eq!(inside, ["Games", "Steam", "x.vdf", "y.txt"]);
        let r = covered(&ix, "d:\\games\\steam").unwrap();
        assert_eq!(r.clone().map(|i| ix.name(i)).collect::<Vec<_>>(), ["Steam", "x.vdf"]);
        assert_eq!(covered(&ix, "d:").unwrap(), 0..ix.len() as u32, "the whole drive");
        assert_eq!(covered(&ix, "d:\\nothere"), None);
        assert_eq!(covered(&ix, "e:\\games"), None);
        assert_eq!(covered(&ix, "d:\\gam"), None, "a name, not a prefix of one");
    }

    #[test]
    fn which_drives_are_read_when_search_opens() {
        let fixed: Vec<String> = ["C:\\", "D:\\", "E:\\", "F:\\"].iter().map(|s| s.to_string()).collect();
        let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<BTreeSet<String>>();
        let none = |_: &str| false;
        // only those switched on, never the scan's own drive
        assert_eq!(drives_to_read(&fixed, Some("c:"), false, &set(&["C:\\", "E:\\"]), &set(&[]), &none), ["E:\\"]);
        // every drive: but not those switched off
        assert_eq!(drives_to_read(&fixed, Some("c:"), true, &set(&[]), &set(&["E:\\"]), &none), ["D:\\", "F:\\"]);
        // a scan of a folder: its drive can be added (the rest of the volume)
        assert_eq!(drives_to_read(&fixed, Some("c:\\users"), false, &set(&["C:\\"]), &set(&[]), &none), ["C:\\"]);
        // already read, being read or failed: not again
        let busy = |d: &str| d == "D:\\";
        assert_eq!(drives_to_read(&fixed, None, true, &set(&[]), &set(&[]), &busy), ["C:\\", "E:\\", "F:\\"]);
        // a remembered drive that is no longer there is not offered
        assert_eq!(drives_to_read(&fixed, None, false, &set(&["Z:\\"]), &set(&[]), &none), Vec::<String>::new());
        assert_eq!(set_list(" D:\\, ,E:\\"), set(&["D:\\", "E:\\"]));
    }
}
