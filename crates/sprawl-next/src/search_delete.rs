//! Live review for Search rows from drive indexes, startup folders and saved scans.

use std::collections::BTreeMap;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sprawl_advisor::safety::Never;
use sprawl_core::{local, Progress, ROOT};
use sprawl_shell::drives::{self, VolumeStamp};
use sprawl_shell::format::{fmt_time, plural, thousands};
use sprawl_shell::{manual_delete as md, search_places};

use crate::row_action::RowPath;
use crate::rowmenu::SearchRows;
use crate::Page;

const MEASURE_LIMIT: Duration = Duration::from_secs(60);
pub(crate) const TIMER: &str = "search-delete";
pub(crate) const MAX_PICKS: usize = 5000;
pub(crate) const CHANGED: &str = "The results changed while Sprawl was checking, so nothing was deleted.";
pub(crate) const MIXED: &str = "Results from the scan on screen and results from other drives or saved scans are picked together. Pick one kind at a time. Nothing was deleted.";
const OVERLAP: &str = "it is, or holds, the scan on screen. Delete it from the Tree or Files tab";
const REPLACED: &str = "the file, folder or drive changed since Sprawl checked it";

/// What the row said and, for a live index, the drive on which it was read.
struct Origin {
    row: RowPath,
    unstamped_snapshot: bool,
    is_dir: bool,
    size: u64,
    secs: Option<i64>,
    source: String,
    index: Arc<sprawl_core::compact::CompactIndex>,
    id: u32,
}

type Picks = BTreeMap<PathBuf, Vec<Origin>>;

/// Group exact path names. Distinct names can exist in a case-sensitive Windows folder.
fn inputs(page: &Page, selection: &SearchRows, roots: &[String]) -> (Picks, Vec<String>) {
    let mut picks = Picks::new();
    for &row in &selection.rows {
        let (place, id) = page.hits.item(row).expect("validated Search row");
        let path = place.ix.path_of(id);
        let source = if let Some(time) = place.saved {
            format!("the saved scan from {}", fmt_time(time))
        } else if let Some(slot) = place.slot.and_then(|slot| page.more.place(slot)) {
            format!("the read from {}", fmt_time(slot.read_at))
        } else {
            "the earlier read".into()
        };
        picks.entry(path.clone()).or_default().push(Origin {
            row: RowPath::new(path, place.volume.clone()), unstamped_snapshot: place.saved.is_some() && place.volume.is_none(),
            is_dir: place.ix.is_dir(id), size: place.ix.size(id), secs: place.ix.modified(id).map(secs),
            source, index: place.ix.clone(), id,
        });
    }
    let nested: Vec<_> = picks.keys().filter(|path| path.ancestors().skip(1).any(|parent| picks.contains_key(parent))).cloned().collect();
    for path in nested {
        picks.remove(&path);
    }
    let mut refused = Vec::new();
    picks.retain(|path, _| {
        let overlap = overlaps(path, roots);
        if overlap {
            refused.push(format!("{}: {OVERLAP}", path.display()));
        }
        !overlap
    });
    (picks, refused)
}

fn overlaps(path: &Path, roots: &[String]) -> bool {
    search_places::overlaps_roots(&search_places::norm(path), roots)
}

/// Windows times and the CompactIndex agree to the whole second.
fn secs(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs().min(i64::MAX as u64) as i64,
        Err(e) => {
            let d = e.duration();
            -(d.as_secs().min(i64::MAX as u64 - 1) as i64) - i64::from(d.subsec_nanos() > 0)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    drive: VolumeStamp,
    file: (u64, u128),
}

/// Live probes are injectable so tests never depend on the real drive or Recycle Bin.
pub(crate) trait Checks: Send + Sync {
    fn stamp(&self, path: &Path) -> Option<VolumeStamp> {
        drives::volume_stamp(path)
    }

    fn identity(&self, file: &std::fs::File) -> std::io::Result<(u64, u128)> {
        local::full_identity(file).and_then(|identity| {
            if identity.1 == 0 { Err(std::io::Error::other("Windows did not give the item an ID")) }
            else { Ok(identity) }
        }).or_else(|_| {
            let (volume, id) = local::identity(file)?;
            if id == 0 { return Err(std::io::Error::other("Windows did not give the item an ID")); }
            Ok((u64::from(volume), u128::from(id)))
        })
    }

    fn no_bin(&self, path: &Path) -> Option<String> {
        sprawl_advisor::recycle::no_bin(path)
    }
}

pub(crate) struct Live;
impl Checks for Live {}

fn unreadable(err: std::io::Error) -> String {
    if err.kind() == std::io::ErrorKind::NotFound { "it isn't there any more".into() }
    else { format!("it can't be read now ({err})") }
}

fn check_metadata(m: &std::fs::Metadata, origins: &[Origin]) -> Result<(), String> {
    if m.file_attributes() & sprawl_core::attr::REPARSE_POINT != 0 {
        return Err("it is a link, junction or cloud placeholder (a reparse point)".into());
    }
    for origin in origins {
        if m.is_dir() != origin.is_dir {
            return Err("it changed since it was found (a file became a folder or the other way round)".into());
        }
        if !origin.is_dir && (m.len() != origin.size || m.modified().ok().map(secs) != origin.secs) {
            return Err("it changed since it was found (its size or date is not what the result showed)".into());
        }
    }
    Ok(())
}

fn check_now(path: &Path, origins: &[Origin], expected: Option<&Identity>, checks: &dyn Checks) -> Result<(Identity, local::Directory), String> {
    if let Some(why) = md::path_refusal(path) {
        return Err(why);
    }
    // A saved snapshot stores no historical filesystem ID. Its live identity is established
    // before measurement and kept through confirmation and the worker. Live indexes must
    // also match the volume recorded when they were read, for every selected origin.
    let probe = |path: &Path| checks.stamp(path);
    let stamp = probe(path).filter(|stamp| stamp.network.is_none() && stamp.identity.is_some())
        .ok_or(crate::row_action::ROW_VOLUME_UNRECORDED)?;
    for origin in origins.iter().filter(|origin| !origin.unstamped_snapshot) {
        origin.row.verify(|_| Some(stamp.clone()))?;
    }
    if expected.is_some_and(|id| id.drive != stamp) {
        return Err(REPLACED.into());
    }
    check_metadata(&std::fs::symlink_metadata(path).map_err(unreadable)?, origins)?;
    // Keep the plain ancestor chain and the exact leaf pinned during measurement. Recheck the
    // metadata on the opened item, so the first read can't vouch for a different object.
    let pin = local::scope(path).map_err(unreadable)?;
    if pin.path != path {
        if let Some(why) = md::path_refusal(&pin.path) { return Err(why); }
    }
    check_metadata(&pin.metadata().map_err(unreadable)?, origins)?;
    let file = pin.pins().last().expect("a pinned item");
    let identity = Identity { drive: stamp, file: checks.identity(file).map_err(unreadable)? };
    if expected.is_some_and(|id| id != &identity) || probe(path).as_ref() != Some(&identity.drive) {
        return Err(REPLACED.into());
    }
    Ok((identity, pin))
}

struct Measured {
    bytes: u64,
    files: u64,
    unreadable: u64,
}

struct Ready {
    origins: Vec<Origin>,
    identity: Identity,
    resolved: PathBuf,
    measured: Option<Measured>,
    indexed_files: Vec<u64>,
    no_bin: Option<String>,
}

impl Ready {
    fn bytes(&self) -> u64 {
        self.measured.as_ref().map_or(self.origins[0].size, |m| m.bytes)
    }

    fn details(&self, size: fn(u64) -> String) -> String {
        let Some(m) = &self.measured else { return size(self.bytes()) };
        let short = if m.unreadable > 0 { format!(" ({} could not be read)", plural(m.unreadable, "folder")) } else { String::new() };
        let mut text = format!("Now {} in {}{short}.", size(m.bytes), plural(m.files, "file"));
        for (origin, &count) in self.origins.iter().zip(&self.indexed_files) {
            text.push_str(&format!(" {} showed {} in {}.", origin.source, size(origin.size), plural(count, "file")));
        }
        text
    }
}

type Targets = BTreeMap<PathBuf, Ready>;

pub(crate) struct Prepared {
    since: SystemTime,
    ready: Targets,
    refused: Vec<String>,
}

#[derive(Debug)]
enum MeasureError {
    Interrupted,
    Refused(String),
}

fn measure(pin: local::Directory, progress: &Progress, stop: &(dyn Fn() -> bool + Sync), never: &Never) -> Result<Measured, MeasureError> {
    let tree = sprawl_core::walk::inventory_local_until(pin, progress, stop).map_err(|err| {
        if err.kind() == std::io::ErrorKind::Interrupted { MeasureError::Interrupted }
        else { MeasureError::Refused(unreadable(err)) }
    })?;
    if let Some((at, rule)) = never.hit_inside(&tree, ROOT) {
        return Err(MeasureError::Refused(format!("it holds {at}, which is protected ({rule}). Delete the things around it one by one instead")));
    }
    Ok(Measured { bytes: tree.nodes[ROOT].size, files: tree.nodes[ROOT].files, unreadable: tree.errors })
}

fn saved_files(origin: &Origin, stop: &dyn Fn() -> bool) -> Result<u64, MeasureError> {
    let depth = origin.index.depth(origin.id);
    let mut count = 0;
    for id in (origin.id + 1..origin.index.len() as u32).take_while(|&id| origin.index.depth(id) > depth) {
        if id.is_multiple_of(4096) && stop() { return Err(MeasureError::Interrupted); }
        count += u64::from(!origin.index.is_dir(id));
    }
    Ok(count)
}

fn prepare(picks: Picks, refused: Vec<String>, roots: &[String], progress: &Progress, stop: &(dyn Fn() -> bool + Sync), checks: &dyn Checks, permanent: bool) -> Result<Prepared, MeasureError> {
    let mut prepared = Prepared { since: SystemTime::now(), ready: BTreeMap::new(), refused };
    let never = Never::default_list();
    for (path, origins) in picks {
        if stop() { return Err(MeasureError::Interrupted); }
        let checked = check_now(&path, &origins, None, checks).map_err(MeasureError::Refused).and_then(|(identity, pin)| {
            let resolved = pin.path.clone();
            if overlaps(&resolved, roots) {
                return Err(MeasureError::Refused(OVERLAP.into()));
            }
            let (measured, indexed_files) = if origins[0].is_dir {
                (Some(measure(pin, progress, stop, &never)?), origins.iter().map(|origin| saved_files(origin, &stop)).collect::<Result<_, _>>()?)
            } else {
                (None, Vec::new())
            };
            let no_bin = if permanent { None } else { checks.no_bin(&path) };
            Ok(Ready { origins, identity, resolved, measured, indexed_files, no_bin })
        });
        match checked {
            Ok(ready) => { prepared.ready.insert(path, ready); }
            Err(MeasureError::Refused(why)) => prepared.refused.push(format!("{}: {why}", path.display())),
            Err(err @ MeasureError::Interrupted) => return Err(err),
        }
    }
    if stop() { return Err(MeasureError::Interrupted); }
    Ok(prepared)
}

pub(crate) struct Prep {
    pub(crate) selection: SearchRows,
    pub(crate) progress: Arc<Progress>,
    rx: mpsc::Receiver<Result<Prepared, MeasureError>>,
    label: String,
    permanent: bool,
    deadline: Instant,
}

impl Prep {
    pub(crate) fn start(page: &Page, selection: SearchRows, permanent: bool, checks: Arc<dyn Checks>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let roots = search_places::current_roots(page.tree.as_deref());
        let (picks, refused) = inputs(page, &selection, &roots);
        let label = if picks.len() == 1 { picks.first_key_value().unwrap().0.display().to_string() } else { plural(picks.len() as u64, "item") };
        let progress = Progress::new();
        let worker_progress = progress.clone();
        let (tx, rx) = mpsc::channel();
        let deadline = Instant::now() + MEASURE_LIMIT;
        std::thread::spawn(move || {
            let stop = || worker_progress.is_cancelled() || Instant::now() >= deadline;
            let result = prepare(picks, refused, &roots, &worker_progress, &stop, checks.as_ref(), permanent);
            let _ = tx.send(result);
            wake();
        });
        Self { selection, progress, rx, label, permanent, deadline }
    }

    pub(crate) fn words(&self) -> (String, String, f64) {
        let count = self.progress.items();
        let sub = if count == 0 { md::CHECK_SUB.into() } else { format!("{} checked. Stop or Esc cancels.", plural(count, "item")) };
        (format!("Checking {}...", self.label), sub, 0.0)
    }

    pub(crate) fn poll(&self) -> Option<Result<Prepared, String>> {
        match self.rx.try_recv() {
            Ok(Ok(done)) => Some(Ok(done)),
            Ok(Err(MeasureError::Interrupted)) => Some(Err(self.timeout())),
            Ok(Err(MeasureError::Refused(why))) => Some(Err(why)),
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("The check stopped unexpectedly, so nothing was deleted.".into())),
            Err(mpsc::TryRecvError::Empty) if Instant::now() >= self.deadline => {
                self.progress.cancel();
                Some(Err(self.timeout()))
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }

    fn timeout(&self) -> String {
        format!("Measuring {} took longer than a minute, so nothing was deleted.\n\nUse Scan This Folder first, then delete it from that scan.", self.label)
    }

    pub(crate) fn review(self, mut prepared: Prepared, size: fn(u64) -> String) -> Result<Review, String> {
        let mut permanent = self.permanent;
        if prepared.ready.is_empty() {
            return Err(format!("Nothing can be deleted from these results.\n\n{}", md::notes_text(prepared.refused)));
        }
        let without: BTreeMap<_, _> = prepared.ready.iter().filter_map(|(path, ready)| {
            ready.no_bin.as_ref().map(|reason| (path.clone(), reason.clone()))
        }).collect();
        let mut intro = String::new();
        let mut left_out = String::new();
        if let Some((_, why)) = without.first_key_value() {
            if prepared.ready.len() == without.len() {
                permanent = true;
                intro = format!("There is no Recycle Bin for this selection ({why}). The items will be deleted permanently.\n\n");
            } else {
                prepared.ready.retain(|path, _| !without.contains_key(path));
                let names = without.keys().map(|path| path.display().to_string());
                left_out = format!("\n\nNo Recycle Bin available ({why}). Shift+Delete can delete these permanently.\n{}", list(names, without.len(), 6));
            }
        }
        let ready = prepared.ready;
        let count = ready.len();
        let what = if count == 1 {
            let (path, item) = ready.first_key_value().unwrap();
            let kind = if item.measured.is_some() { "folder" } else { "file" };
            let head = if permanent { format!("Delete this {kind} permanently? It can't be brought back.") }
                else { format!("Move this {kind} to the Recycle Bin?") };
            format!("{head}\n\n{}\n\n{}", item.details(size), path.display())
        } else {
            let items = plural(count as u64, "item");
            let head = if permanent { format!("Delete these {items} permanently? They can't be brought back.") }
                else { format!("Move these {items} to the Recycle Bin?") };
            let names = ready.iter().map(|(path, item)| format!("{}\n    {}", path.display(), item.details(size)));
            format!("{head}\n\nNow {} in all.\n\n{}", size(total(&ready)), list(names, count, 12))
        };
        let refused = if prepared.refused.is_empty() { String::new() } else {
            format!("\n\nLeft alone\n{}", list(prepared.refused.iter().cloned(), prepared.refused.len(), 6))
        };
        let text = format!("{intro}{what}{refused}{left_out}\n\nSprawl checks each item again just before deleting it. Changed items, links and protected items are left alone.");
        Ok(Review { selection: self.selection, since: prepared.since, ready, text, permanent })
    }
}

fn list(lines: impl Iterator<Item = String>, count: usize, limit: usize) -> String {
    let mut shown: Vec<_> = lines.take(limit).collect();
    if count > limit { shown.push(format!("...and {} more", thousands((count - limit) as u64))); }
    shown.join("\n")
}

fn total(ready: &Targets) -> u64 {
    ready.values().fold(0u64, |bytes, item| bytes.saturating_add(item.bytes()))
}

pub(crate) struct Review {
    pub(crate) selection: SearchRows,
    since: SystemTime,
    ready: Targets,
    pub(crate) text: String,
    pub(crate) permanent: bool,
}

pub(crate) struct Freshness {
    pub(crate) selection: SearchRows,
    pub(crate) rx: mpsc::Receiver<mpsc::Sender<Option<String>>>,
    pub(crate) areas: Vec<PathBuf>,
}

impl Review {
    pub(crate) fn paths(&self) -> impl Iterator<Item = &Path> {
        self.ready.keys().map(PathBuf::as_path)
    }

    pub(crate) fn total(&self) -> u64 { total(&self.ready) }

    /// Recheck all the approved targets at confirmation, then recheck each one in the shared
    /// Delete worker. The window owns the current scan and Search generations and answers each
    /// request just before the worker acts. A lost window or Stop fails closed.
    pub(crate) fn run(self, mut work: Work<'_>, fresh: mpsc::Sender<mpsc::Sender<Option<String>>>, places: &[Arc<crate::find::Place>], progress: &mut dyn FnMut(u64)) -> (md::Finished, Vec<crate::find::Gone>) {
        let mut paths = Vec::new();
        let mut notes = Vec::new();
        for (path, item) in &self.ready {
            let result = if work.stop.load(Ordering::Relaxed) { Err("the Delete was stopped".into()) }
                else { check_now(path, &item.origins, Some(&item.identity), work.checks.as_ref()).map(|_| ()) };
            match result {
                Ok(()) => paths.push(path.clone()),
                Err(why) => notes.push(format!("{}: not deleted, {why}", path.display())),
            }
        }
        let total = self.total();
        let ready = Arc::new(self.ready);
        let picked = ready.clone();
        let checks = work.checks.clone();
        let wake = work.wake.clone();
        let precheck = Arc::new(move |path: &Path| {
            let Some(item) = picked.get(path) else { return Some("it is not one of the items that were asked about".into()) };
            check_now(path, &item.origins, Some(&item.identity), checks.as_ref()).err()
        });
        let picked = ready.clone();
        let checks = work.checks.clone();
        let lost_selection = OnceLock::<String>::new();
        let check_opened = move |path: &Path, file: &std::fs::File| {
            let Some(item) = picked.get(path) else { return Some("it is not one of the items that were asked about".into()) };
            if let Some(why) = lost_selection.get() {
                return Some(why.clone());
            }
            let (tx, rx) = mpsc::channel();
            let refusal = if fresh.send(tx).is_err() {
                Some(CHANGED.into())
            } else {
                wake();
                rx.recv_timeout(MEASURE_LIMIT).unwrap_or_else(|_| Some("Sprawl couldn't verify the Search results again".into()))
            };
            if let Some(why) = refusal {
                return Some(lost_selection.get_or_init(|| why).clone());
            }
            if checks.stamp(path).as_ref() != Some(&item.identity.drive)
                || checks.identity(file).ok() != Some(item.identity.file) {
                return Some(REPLACED.into());
            }
            file.metadata().map_err(unreadable).and_then(|metadata| check_metadata(&metadata, &item.origins)).err()
        };
        let basis = md::DeleteBasis { since: self.since, total, seen: None, precheck: Some(precheck), more: true, warned: None, take: Default::default() };
        let mut result = md::run_with_opened_check(paths, self.permanent, basis, std::mem::take(&mut work.kept), work.skipped, work.stop, work.effects, Some(&check_opened), progress);
        notes.append(&mut result.notes);
        result.notes = notes;
        let gone: Vec<_> = result.touched.iter().filter(|path| {
            let observed = &ready[*path].identity.drive;
            let Some(parent) = path.parent().and_then(|parent| local::directory(parent).ok()) else { return false };
            work.checks.stamp(&parent.path).as_ref() == Some(observed)
                && matches!(std::fs::symlink_metadata(path), Err(err) if err.kind() == std::io::ErrorKind::NotFound)
        }).cloned().collect();
        (result, crate::find::gone_ranges(places, &gone))
    }
}

pub(crate) struct Work<'a> {
    pub(crate) effects: &'a dyn md::Effects,
    pub(crate) kept: Vec<PathBuf>,
    pub(crate) skipped: Vec<PathBuf>,
    pub(crate) stop: &'a AtomicBool,
    pub(crate) wake: Arc<dyn Fn() + Send + Sync>,
    pub(crate) checks: Arc<dyn Checks>,
}

pub(crate) fn overlap_refusal(page: &Page, review: &Review) -> Option<String> {
    let roots = search_places::current_roots(page.tree.as_deref());
    review.ready.iter().find(|(path, item)| overlaps(path, &roots) || overlaps(&item.resolved, &roots))
        .map(|(path, _)| format!("{}: {OVERLAP}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(rx: mpsc::Receiver<Result<Prepared, MeasureError>>, deadline: Instant) -> Prep {
        let selection = SearchRows { rows: Vec::new(), primary: None, primary_on_scan: false, gen: 1, place_gen: 1, scan_id: 1 };
        Prep { selection, progress: Progress::new(), rx, label: "a folder".into(), permanent: false, deadline }
    }

    #[test]
    fn an_expired_preparation_cancels_the_walk_and_never_returns_a_partial_review() {
        let (_tx, rx) = mpsc::channel();
        let prep = pending(rx, Instant::now());
        assert!(matches!(prep.poll(), Some(Err(why)) if why.contains("longer than a minute")));
        assert!(prep.progress.is_cancelled());
        assert!(matches!(prepare(Picks::new(), Vec::new(), &[], &prep.progress, &|| true, &Live, false), Err(MeasureError::Interrupted)));
    }

    #[test]
    fn a_lost_measurement_worker_refuses_the_entire_request() {
        let (tx, rx) = mpsc::channel();
        let prep = pending(rx, Instant::now() + MEASURE_LIMIT);
        assert!(prep.poll().is_none());
        drop(tx);
        assert!(matches!(prep.poll(), Some(Err(why)) if why.contains("stopped unexpectedly")));
    }
}
