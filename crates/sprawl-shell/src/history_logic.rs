//! Scan history recording, playback, snapshot projection, and comparison wording.

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use sprawl_advisor::history::{self, Entry};
use sprawl_core::{local_time, Tree, ROOT};

const STEP: Duration = Duration::from_millis(1400);

/// A completed scan accepted by the window, before any display filter.
pub struct ScanSnapshot {
    tree: Arc<Tree>,
    taken: SystemTime,
}

impl ScanSnapshot {
    pub fn new(tree: &Arc<Tree>, taken: SystemTime, enabled: bool) -> Option<Self> {
        (enabled && tree.method != sprawl_core::ScanMethod::Csv && tree.nodes[ROOT].name != sprawl_core::MULTIPLE)
            .then(|| Self { tree: tree.clone(), taken })
    }

    /// Encode and write on a worker. The saved policy is re-read in case another window
    /// changed it since the scan was accepted. A normal save has no footer message.
    pub fn spawn(self, warn: impl FnOnce(String) + Send + 'static) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            let Some(base) = history::base_dir() else { return };
            if let Some(said) = self.write(&base, history::Retention::read) {
                warn(said);
            }
        })
    }

    /// `read_policy` is asked before the save and again under the store's lock, just before
    /// it publishes: History switched off meanwhile (here or in another window) saves nothing.
    /// Under the lock only a settings file read whole that says off is off: one that can't be
    /// read for a moment (being replaced) keeps the save ([`history::Retention::still_on`]).
    fn write(self, base: &Path, read_policy: impl Fn() -> std::io::Result<history::Retention>) -> Option<String> {
        let pending = history::prepare(&self.tree, self.taken, true);
        drop(self.tree);
        let policy = read_policy().or_else(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            read_policy()
        }).unwrap_or_else(|_| history::Retention::parse(|_| None));
        if !policy.enabled { return None; }
        // The store lock has been released when the result is formatted.
        match pending.save_retained_while(base, policy, &|| history::Retention::still_on(&read_policy)) {
            Ok(report) => {
                // the log has the full path; the footer's words have the file's name only
                if let Some(line) = report.log_line() { eprintln!("snapshot: {line}"); }
                report.warning()
            }
            // switched off while it was saved (the store reads the switch again under its
            // lock): as a scan made with History off, nothing to say
            Err(e) if history::is_off(&e) => None,
            // History was cleared after this scan was made: the clear said it was all gone
            Err(e) if history::cleared_meanwhile(&e) => Some(format!("{e}.")),
            Err(e) => {
                let said = format!("History couldn't save this scan: {e}");
                eprintln!("snapshot: {said}");
                Some(said)
            }
        }
    }
}

pub struct Hist {
    entries: Vec<Entry>,
    /// 0..entries.len(); entries.len() is "now".
    pos: usize,
    cache: HashMap<usize, Snap>,
    /// Sizes shown (None: as scanned) and the baseline the colours compare against.
    display: Option<Rc<Vec<u64>>>,
    base: Option<Rc<Vec<u64>>>,
    /// Their real old sizes where those differ from the map's (see [`Snap::real`]).
    display_real: Option<Rc<HashMap<usize, u64>>>,
    base_real: Option<Rc<HashMap<usize, u64>>>,
    /// Snapshots taken off the slider because they couldn't be read (said in the panel).
    unreadable: usize,
    playing: bool,
    next: Instant,
    /// `State::tree_gen` it was opened for.
    gen: u64,
    /// Snapshots being read and laid over the tree on a worker: (index, sizes) as each is done,
    /// `None` for one whose chain can't be read. Reading one is seconds on a big drive, which
    /// froze the window on every slider step.
    job: Option<std::sync::mpsc::Receiver<SnapshotRead>>,
    /// The position on screen (`pos` may be ahead of it while its snapshot is read).
    shown: Option<usize>,
}

/// One snapshot held against the tree on screen.
#[derive(Clone)]
struct Snap {
    /// Each node's size then, made of its parts still here: what the map lays out.
    laid: Rc<Vec<u64>>,
    /// Folders whose real size then differs from `laid` (they held things that are gone now):
    /// their real size, for the words. The rest are as laid.
    real: Rc<HashMap<usize, u64>>,
    /// A folders-only snapshot that the filter on screen couldn't be applied to.
    unfiltered: bool,
}

pub type SnapshotRead = (usize, Option<(history::Then, bool)>);
pub type HistSizes = (Option<Rc<Vec<u64>>>, Option<Rc<Vec<u64>>>);

/// How many snapshots' sizes are kept (each is 8 bytes a node: about 25 MB for a full C:).
const KEEP: usize = 6;

/// "+1.2 GB" / "−300 MB"
fn signed(v: i128) -> String {
    let s = crate::format::size(v.unsigned_abs() as u64);
    if v >= 0 {
        format!("+{s}")
    } else {
        format!("\u{2212}{s}")
    }
}

fn ago(t: SystemTime) -> String {
    let s = SystemTime::now().duration_since(t).map(|d| d.as_secs()).unwrap_or(0);
    match s {
        0..=89 => "just now".into(),
        90..=5399 => format!("{} minutes ago", (s + 30) / 60),
        5400..=129_599 => format!("{} hours ago", (s + 1800) / 3600),
        _ => format!("{} days ago", (s + 43_200) / 86_400),
    }
}

/// Colour for a tile that went from `then` to `now` bytes.
pub fn change_colour(then: u64, now: u64) -> [f32; 3] {
    if then == 0 && now > 0 {
        return [0.12, 0.80, 1.0];
    }
    if now == 0 && then > 0 {
        return [0.25, 0.35, 0.75];
    }
    let g = ((now.max(1) as f64) / (then.max(1) as f64)).ln();
    let t = (g.abs() / 4f64.ln()).min(1.0).sqrt() as f32;
    if g > 0.005 {
        [0.42 + 0.58 * t, 0.18 + 0.12 * t, 0.16 + 0.06 * t]
    } else if g < -0.005 {
        [0.14 + 0.06 * t, 0.24 + 0.24 * t, 0.48 + 0.52 * t]
    } else {
        [0.21, 0.23, 0.28]
    }
}

/// Entries earlier than this scan (with room for the scan timestamp to round).
pub fn earlier_entries(base: &std::path::Path, t: &Tree, taken: SystemTime) -> Vec<Entry> {
    let me = taken - Duration::from_secs(2);
    history::covering(base, &t.path_of(ROOT)).into_iter().filter(|e| e.taken < me).collect()
}

pub fn no_earlier_scans(off: bool) -> &'static str {
    if off {
        "Scan history is off (Options > Settings > History)."
    } else {
        "No earlier scans of this folder yet. Each scan is saved, so the next one can be compared with this one."
    }
}

impl Hist {
    /// Open at Now with an empty cache tied to the current tree generation.
    pub fn new(entries: Vec<Entry>, gen: u64) -> Self {
        let n = entries.len();
        Self { entries, pos: n, cache: HashMap::new(), display: None, base: None, display_real: None, base_real: None, unreadable: 0, playing: false, next: Instant::now(), gen, job: None, shown: None }
    }

    /// The requested slider position, which may still be loading.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// The tree generation this history was opened against.
    pub fn generation(&self) -> u64 {
        self.gen
    }

    /// The number of snapshots taken off the slider after a failed read.
    pub fn unreadable_count(&self) -> usize {
        self.unreadable
    }

    /// How many earlier scans the slider holds: its last position, Now, is this number.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// No earlier scan is left on the slider.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether playback is currently running.
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// The snapshots position `pos` needs (its own, and the one before for the colours), and
    /// while playing the next one too, so the step after is ready when it is due.
    fn hist_needs(h: &Hist, pos: usize) -> Vec<usize> {
        let n = h.entries.len();
        let mut v = Vec::new();
        if pos < n {
            v.push(pos);
        }
        if pos > 0 && pos - 1 < n {
            v.push(pos - 1);
        }
        if h.playing && pos + 1 < n {
            v.push(pos + 1);
        }
        v
    }

    /// Start reading missing snapshots if there is no read in progress.
    pub fn hist_fetch(&mut self, t: std::sync::Arc<Tree>, filter: String) {
        self.hist_fetch_with_wake(t, filter, None);
    }

    pub fn hist_fetch_with_wake(&mut self, t: std::sync::Arc<Tree>, filter: String, wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>) -> bool {
        let h = self;
        if h.job.is_some() {
            return false;
        }
        let want: Vec<(usize, Entry)> = Self::hist_needs(h, h.pos).into_iter().filter(|i| !h.cache.contains_key(i)).map(|i| (i, h.entries[i].clone())).collect();
        if want.is_empty() {
            return false;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (i, e) in want {
                // a snapshot whose chain can't be read (a damaged file) is reported as none:
                // the slider leaves it out instead of showing a map of nothing
                let w = match history::load(&e) {
                    // the map's projection, and each folder's real size then
                    Ok(old) => {
                        let (then, filtered) = snap_against(&t, &old, &filter);
                        Some((history::Then { found: Vec::new(), ..then }, filtered))
                    }
                    Err(err) => {
                        eprintln!("history: {err}");
                        None
                    }
                };
                if tx.send((i, w)).is_err() {
                    return;
                }
                if let Some(wake) = &wake {
                    wake();
                }
            }
            // The receiver can now observe Disconnected and queue more missing snapshots.
            drop(tx);
            if let Some(wake) = wake {
                wake();
            }
        });
        h.job = Some(rx);
        true
    }

    pub fn is_reading(&self) -> bool {
        self.job.is_some()
    }

    /// Drain the worker results and release the read slot when the worker disconnects.
    pub fn hist_receive(&mut self) -> Vec<SnapshotRead> {
        let mut got: Vec<SnapshotRead> = Vec::new();
        if let Some(rx) = &self.job {
            loop {
                match rx.try_recv() {
                    Ok(item) => got.push(item),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.job = None;
                        break;
                    }
                }
            }
        }
        got
    }

    /// Add a result while keeping the cache bounded around the requested position.
    pub fn hist_cache(&mut self, i: usize, w: (history::Then, bool)) {
        let h = self;
        let (w, filtered) = w;
        h.cache.insert(i, Snap { laid: Rc::new(w.laid), real: Rc::new(w.real), unfiltered: !filtered });
        // keep the neighbours of where we are (what it needs is within one step)
        let pos = h.pos;
        while h.cache.len() > KEEP {
            let Some(&far) = h.cache.keys().max_by_key(|&&k| k.abs_diff(pos)) else { break };
            h.cache.remove(&far);
        }
    }

    pub fn shown_ready(&self, pos: usize) -> bool {
        self.shown != Some(pos) && self.hist_ready(pos)
    }

    /// Leave an unreadable snapshot and dependent deltas off the slider.
    /// Invalidate positions in the worker and cache, then clamp the requested position.
    pub fn hist_drop(&mut self, bad: usize) -> Option<usize> {
        let h = self;
        if bad >= h.entries.len() { return None; }
        let kill = history::dependents(&h.entries, bad);
        h.unreadable += kill.iter().filter(|&&k| k < h.entries.len()).count();
        for &k in kill.iter().rev() {
            if k < h.entries.len() {
                h.entries.remove(k);
            }
        }
        // what the worker still holds is for positions that no longer exist
        h.job = None;
        h.cache.clear();
        h.shown = None;
        h.display = None;
        h.base = None;
        h.display_real = None;
        h.base_real = None;
        let n = h.entries.len();
        h.pos = h.pos.min(n);
        Some(n)
    }

    /// Clamp the requested position to the slider and report whether its snapshots are ready.
    pub fn hist_seek(&mut self, pos: usize) -> (usize, bool) {
        let h = self;
        let n = h.entries.len();
        let pos = pos.min(n);
        h.pos = pos;
        let ready = h.hist_ready(pos);
        (pos, ready)
    }

    fn hist_ready(&self, pos: usize) -> bool {
        Self::hist_needs(self, pos).iter().take(2).all(|i| self.cache.contains_key(i))
    }

    pub fn reading_when(&self, pos: usize) -> String {
        let h = self;
        let n = h.entries.len();
        format!("{} ({})", ago(h.entries[pos.min(n - 1)].taken), local_time(h.entries[pos.min(n - 1)].taken))
    }

    /// Show a cached position, updating the displayed sizes, comparison base, and playback deadline together.
    pub fn hist_show(&mut self, pos: usize, timing: impl FnOnce(&str, Instant)) -> (String, ShownSnapshot) {
        let h = self;
        let n = h.entries.len();
        let display_snap = if pos < n { h.cache.get(&pos).cloned() } else { None };
        let base_snap = if pos > 0 { h.cache.get(&(pos - 1)).cloned() } else { None };
        // a folders-only scan can't be filtered: said, not compared (review round 2)
        let light_at = if display_snap.as_ref().is_some_and(|s| s.unfiltered) {
            Some(pos)
        } else if base_snap.as_ref().is_some_and(|s| s.unfiltered) {
            pos.checked_sub(1)
        } else {
            None
        };
        let unfiltered = light_at.is_some();
        let light_when = light_at.and_then(|i| h.entries.get(i)).map(|e| local_time(e.taken));
        let display = display_snap.as_ref().map(|s| s.laid.clone());
        let base = base_snap.as_ref().map(|s| s.laid.clone());
        h.shown = Some(pos);
        timing(&format!("History shows {pos} of {n}"), std::time::Instant::now());
        // the next step of a time-lapse counts from when this one is on screen
        h.next = Instant::now() + STEP;
        h.display = display.clone();
        h.base = base.clone();
        h.display_real = display_snap.map(|s| s.real);
        h.base_real = base_snap.as_ref().map(|s| s.real.clone());
        let unreadable = h.unreadable;
        let when = if pos == n { "Now".to_string() } else { format!("{} ({})", ago(h.entries[pos].taken), local_time(h.entries[pos].taken)) };
        let prev = (pos > 0).then(|| h.entries[pos - 1].taken);
        (when, ShownSnapshot { n, display, base, unfiltered, light_when, unreadable, prev })
    }

    /// Toggle playback, reset its deadline, and report whether to restart at the first snapshot.
    pub fn hist_play(&mut self) -> (bool, bool) {
        let h = self;
        h.playing = !h.playing;
        let restart = h.playing && h.pos >= h.entries.len();
        h.next = Instant::now() + STEP;
        let playing = h.playing;
        (playing, restart)
    }

    /// Waiting snapshots wake the frontend when the worker sends their results.
    pub fn playback_deadline(&self) -> Option<Instant> {
        (self.playing && self.shown == Some(self.pos)).then_some(self.next)
    }

    /// Advance playback only after the current position is shown and its deadline has passed.
    pub fn hist_tick(&mut self) -> Option<(usize, bool)> {
        let h = self;
        if !h.playing || h.shown != Some(h.pos) || Instant::now() < h.next {
            return None;
        }
        h.next = Instant::now() + STEP;
        let next = h.pos + 1;
        let end = h.entries.len();
        if next >= end {
            h.playing = false;
        }
        Some((next.min(end), next >= end))
    }

    /// Weight and colour overrides for the layout.
    pub fn hist_view(&self) -> HistSizes {
        (self.display.clone(), self.base.clone())
    }
}

pub struct ShownSnapshot {
    n: usize,
    display: Option<Rc<Vec<u64>>>,
    base: Option<Rc<Vec<u64>>>,
    unfiltered: bool,
    light_when: Option<String>,
    unreadable: usize,
    prev: Option<SystemTime>,
}

impl ShownSnapshot {
    pub fn details(self, t: &Tree, h: &Hist, map_root: usize, show_info: impl FnOnce(&str)) -> String {
        let Self { n, display, base, unfiltered, light_when, unreadable, prev } = self;
        // the map's sizes, and the real ones for the words: a folder found by path weighed what
        // its snapshot says, whatever of it is gone now (Astra R02)
        let now_laid = |k: usize| display.as_ref().map_or(t.nodes[k].size, |d| d[k]);
        let now_real = |k: usize| h.display_real.as_ref().and_then(|r| r.get(&k).copied()).unwrap_or_else(|| now_laid(k));
        let base_real = |k: usize| base.as_ref().map_or(0, |b| h.base_real.as_ref().and_then(|r| r.get(&k).copied()).unwrap_or(b[k]));
        let mut info = match (&base, prev) {
            _ if unfiltered => unfiltered_line(light_when.as_deref().unwrap_or("")),
            (Some(b), Some(p)) => {
                let total = now_real(ROOT) as i128 - base_real(ROOT) as i128;
                let here = now_laid(ROOT) as i128 - b[ROOT] as i128;
                change_line(total, here, &ago(p), n)
            }
            _ => format!("The oldest snapshot. {} in all; move right or press play.", n),
        };
        if unreadable > 0 {
            info = format!("{info} {}", unreadable_line(unreadable, false));
        }
        show_info(&info);
        base.as_ref().filter(|_| !unfiltered).map(|_| grew_most(t, map_root, &now_real, &base_real)).unwrap_or_default()
    }
}

/// `cur` (the tree on screen, filtered by `filter` when that isn't empty) against the old
/// snapshot `old`, filtered by the same pattern first, so the totals and what is gone are of
/// what the filter lets through then and now.
///
/// A folders-only snapshot names no files, so a filter can't be applied to it (filtering it
/// would drop every folder's file total and read as all of it new): the second value is then
/// false, and the map lays the tree out as it is now, unchanged, instead of comparing.
pub fn snap_against(cur: &Tree, old: &Tree, filter: &str) -> (history::Then, bool) {
    if filter.trim().is_empty() {
        (history::then(cur, old), true)
    } else if history::folders_only(old) {
        let laid: Vec<u64> = cur.nodes.iter().map(|n| n.size).collect();
        (history::Then { laid, ..Default::default() }, false)
    } else {
        (history::then(cur, &sprawl_core::filter_tree(old, filter.trim())), true)
    }
}

/// The panel's line: the real change, and when part of it is in things not in the tree now
/// (removed, moved out of view, renamed), how much is in what is still here and how much in those.
fn change_line(total: i128, here: i128, ago: &str, n: usize) -> String {
    let all = format!(" \u{00B7} {} snapshot{} in all", n, if n == 1 { "" } else { "s" });
    let gone = total - here;
    if gone == 0 {
        return format!("{} since the scan {ago}{all}", signed(total));
    }
    format!("{} since the scan {ago}: {} in what is here now, {} in things no longer here{all}", signed(total), signed(here), signed(gone))
}

/// The panel's line for a filter on screen and a folders-only scan of `when`.
fn unfiltered_line(when: &str) -> String {
    format!("History kept only folder totals for the scan of {when}, so the filter can't be applied to it. Clear the filter to compare.")
}

/// "2 snapshots couldn't be read and were left out." (`none_left`: History had nothing else).
pub fn unreadable_line(n: usize, none_left: bool) -> String {
    let (count, verb) = if n == 1 { ("1 snapshot".to_string(), "was") } else { (format!("{n} snapshots"), "were") };
    if none_left {
        format!("History couldn't read its earlier scans of this folder ({count} {verb} damaged or in use).")
    } else {
        format!("{count} couldn't be read and {verb} left out.")
    }
}

/// Follow the growth down from `root` while one folder holds most of it. Sizes are real: a
/// folder's old size includes what it held then that is gone now.
fn grew_most(t: &Tree, root: usize, now: &dyn Fn(usize) -> u64, base: &dyn Fn(usize) -> u64) -> String {
    let delta = |k: usize| now(k) as i128 - base(k) as i128;
    let total = delta(root);
    if total <= 0 {
        let shrank: i128 = -total;
        return if shrank > 0 { format!("Shrank overall by {}", crate::format::size(shrank as u64)) } else { "No change in size".into() };
    }
    let mut n = root;
    loop {
        let best = t.nodes[n].children.iter().copied().filter(|&c| t.nodes[c].is_dir).max_by_key(|&c| delta(c));
        match best {
            Some(c) if delta(c) * 10 >= delta(n) * 6 && delta(c) > 0 => n = c,
            _ => break,
        }
    }
    if n == root {
        return format!("Grew {} spread over many folders", signed(total));
    }
    let rel = t.path_of(n);
    let base_path = t.path_of(root);
    let shown = rel.strip_prefix(&base_path).map(|p| p.display().to_string()).unwrap_or_else(|_| rel.display().to_string());
    format!("Grew most: {} ({} of {})", shown, signed(delta(n)), signed(total))
}

#[cfg(test)]
mod tests {
    use super::{change_line, grew_most, history, unreadable_line, ScanSnapshot};
    use sprawl_core::{Node, Tree};
    use std::sync::{Arc, Barrier};
    use std::time::{Duration, SystemTime};

    /// root \ a (a\x), b
    fn tree() -> Tree {
        let node = |name: &str, parent: Option<usize>, children: Vec<usize>| Node { name: name.into(), is_dir: true, parent, children, ..Default::default() };
        Tree { volumes: Vec::new(), root_path: r"C:\Data".into(), nodes: vec![node("Data", None, vec![1, 2]), node("a", Some(0), vec![3]), node("b", Some(0), Vec::new()), node("x", Some(1), Vec::new())], errors: 0, method: sprawl_core::ScanMethod::Walk }
    }

    #[test]
    fn history_writer_checks_tree_eligibility_and_the_saved_opt_in() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "history-writer-off").unwrap();
        let base = dir.path().join("Sprawl").join("snapshots");
        let taken = SystemTime::now();
        let mut scan = Arc::new(tree());
        assert!(ScanSnapshot::new(&scan, taken, false).is_none());
        let pending = ScanSnapshot::new(&scan, taken, true).unwrap();
        let off = history::Retention::parse(|_| None);
        assert!(pending.write(&base, || Ok(off)).is_none());
        assert!(!base.exists());
        Arc::make_mut(&mut scan).method = sprawl_core::ScanMethod::Csv;
        assert!(ScanSnapshot::new(&scan, taken, true).is_none());
        Arc::make_mut(&mut scan).method = sprawl_core::ScanMethod::Walk;
        Arc::make_mut(&mut scan).nodes[0].name = sprawl_core::MULTIPLE.into();
        assert!(ScanSnapshot::new(&scan, taken, true).is_none());
    }

    /// History switched off after the writer read the policy, before it published: nothing is
    /// saved and nothing is said, as for a scan made with History off. A scan taken before a
    /// Clear History says it wasn't added.
    #[test]
    fn a_writer_saves_nothing_when_history_is_switched_off_or_cleared_on_its_way() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "history-writer-late").unwrap();
        let base = dir.path().join("Sprawl").join("snapshots");
        let on = history::Retention::parse(|key| (key == "snapshots").then_some("1"));
        let off = history::Retention::parse(|_| None);
        let scan = Arc::new(tree());
        // the first read (before the save) is on, the second (under the store lock) off
        let reads = std::cell::Cell::new(0);
        let switched = || {
            reads.set(reads.get() + 1);
            Ok(if reads.get() == 1 { on } else { off })
        };
        assert_eq!(ScanSnapshot::new(&scan, SystemTime::now(), true).unwrap().write(&base, switched), None);
        assert_eq!(reads.get(), 2, "read again under the lock");
        assert!(history::list(&base).is_empty(), "nothing published");
        // a settings file that can't be read under the lock (being replaced) is not "off": the
        // scan is saved on the policy it started with
        let reads = std::cell::Cell::new(0);
        let busy = || {
            reads.set(reads.get() + 1);
            if reads.get() == 1 { Ok(on) } else { Err(std::io::Error::from_raw_os_error(32)) }
        };
        assert_eq!(ScanSnapshot::new(&scan, SystemTime::now() - Duration::from_secs(200), true).unwrap().write(&base, busy), None);
        assert_eq!(reads.get(), 3, "read again under the lock, and once more a moment later");
        assert_eq!(history::list(&base).len(), 2, "saved: its folders-only and whole snapshots");
        assert_eq!(history::clear_report(&base).unwrap().deleted, 2);
        // (that clear's mark would turn away the scan below, taken before it)
        std::fs::remove_file(base.join(".cleared")).unwrap();
        // saved, then a scan from before a Clear History comes in late
        let before = SystemTime::now() - Duration::from_secs(30);
        assert_eq!(ScanSnapshot::new(&scan, before - Duration::from_secs(60), true).unwrap().write(&base, || Ok(on)), None);
        assert_eq!(history::clear_report(&base).unwrap().deleted, 2, "its folders-only and whole snapshots");
        let late = ScanSnapshot::new(&scan, before, true).unwrap().write(&base, || Ok(on));
        assert_eq!(late.as_deref(), Some("History was cleared after this scan was made, so the scan wasn't added to it."));
        assert!(history::list(&base).is_empty());
    }

    #[test]
    fn concurrent_history_writers_keep_both_scans_and_retain_the_newest_full_scans() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "history-writers").unwrap();
        let base = dir.path().join("Sprawl").join("snapshots");
        let taken = SystemTime::now() - Duration::from_secs(60);
        let policy = history::Retention::parse(|key| match key {
            "snapshots" => Some("1"),
            "snapshot_cap_mb" => Some("500"),
            "tuneKeepFull" => Some("2"),
            _ => None,
        });
        let snapshot = |size, time| {
            let mut scan = tree();
            scan.nodes[3].is_dir = false;
            scan.nodes[3].size = size;
            scan.compute_totals();
            ScanSnapshot::new(&Arc::new(scan), time, true).unwrap()
        };
        let ready = Barrier::new(2);
        std::thread::scope(|scope| {
            let jobs = [17, 31].map(|size| {
                let snapshot = snapshot(size, taken);
                let (ready, base) = (&ready, &base);
                scope.spawn(move || {
                    ready.wait();
                    assert!(snapshot.write(base, || Ok(policy)).is_none());
                })
            });
            for job in jobs { job.join().unwrap(); }
        });
        let sizes = |full| {
            let mut sizes: Vec<_> = history::list(&base).iter().filter(|e| e.full == full)
                .map(|e| history::load(e).unwrap().nodes[0].size).collect();
            sizes.sort_unstable();
            sizes
        };
        assert_eq!(sizes(true), [17, 31]);
        assert_eq!(sizes(false), [17, 31]);
        for (seconds, size) in [(1, 47), (2, 79)] {
            assert!(snapshot(size, taken + Duration::from_secs(seconds)).write(&base, || Ok(policy)).is_none());
        }
        assert_eq!(sizes(true), [47, 79]);
        assert_eq!(sizes(false), [17, 31, 47, 79]);
    }

    #[test]
    fn history_writer_reports_a_refused_store_without_touching_it() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "history-writer-error").unwrap();
        let base = dir.path().join("snapshots");
        std::fs::write(&base, b"keep").unwrap();
        let policy = history::Retention::parse(|key| (key == "snapshots").then_some("1"));
        let pending = ScanSnapshot::new(&Arc::new(tree()), SystemTime::now(), true).unwrap();
        let warning = pending.write(&base, || Ok(policy)).unwrap();
        assert!(warning.starts_with("History couldn't save this scan: "));
        assert_eq!(std::fs::read(&base).unwrap(), b"keep");
    }

    #[test]
    fn history_matches_released_1_0_16_full_keyframe_and_delta_fixtures() {
        use sprawl_advisor::snapshot::FILES_HERE;
        use sprawl_core::ROOT;
        use std::time::UNIX_EPOCH;

        // These files were written by Pending::save_retained at tag v1.0.16. The delta
        // stores the original keyframe's name, so keep the names when staging the fixture.
        let fixtures = [
            ("1800000000.18d04-0-18f010886314120c.fo.dtsn", include_bytes!("../tests/fixtures/history-1.0.16/1800000000.18d04-0-18f010886314120c.fo.dtsn").as_slice()),
            ("1800000000.18d04-0-18f010886314120c.full.dtsn", include_bytes!("../tests/fixtures/history-1.0.16/1800000000.18d04-0-18f010886314120c.full.dtsn").as_slice()),
            ("1800000001.18d04-5-18f0108868e2197c.df.dtsn", include_bytes!("../tests/fixtures/history-1.0.16/1800000001.18d04-5-18f0108868e2197c.df.dtsn").as_slice()),
            ("1800000001.18d04-5-18f0108868e2197c.full.dtsn", include_bytes!("../tests/fixtures/history-1.0.16/1800000001.18d04-5-18f0108868e2197c.full.dtsn").as_slice()),
        ];
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "history-1.0.16").unwrap();
        let released = dir.path().join("released").join("Sprawl").join("snapshots");
        let current = dir.path().join("current").join("Sprawl").join("snapshots");
        let root = r"C:\SprawlHistoryFixture";
        let bucket = "v3-627491ff7a56c92d102c3cad731989ba6396373edbbdce73119c128809311290";
        let input = released.join(bucket);
        std::fs::create_dir_all(&input).unwrap();
        std::fs::write(input.join("root.txt"), root).unwrap();
        for (name, bytes) in fixtures { std::fs::write(input.join(name), bytes).unwrap(); }

        let released = history::list(&released);
        assert_eq!(released.len(), 4);
        assert_eq!(released.iter().filter(|e| e.delta).count(), 1);
        let first = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        for e in &released {
            let tree = history::load(e).unwrap();
            assert_eq!(tree.root_path, std::path::Path::new(root));
            let size = if e.taken == first { 17 } else { assert_eq!(e.taken, first + Duration::from_secs(1)); 31 };
            assert_eq!(tree.nodes[ROOT].size, size);
            let file = if e.full { "saved.bin" } else { FILES_HERE };
            assert!(tree.nodes.iter().any(|n| n.name == file && n.size == size));
        }

        let policy = history::Retention::parse(|key| (key == "snapshots").then_some("1"));
        // Keep the second scan fresh so this fixture keeps both points as it ages.
        let second = SystemTime::now().max(first + Duration::from_secs(1));
        for e in released.iter().filter(|e| e.full) {
            let tree = Arc::new(history::load(e).unwrap());
            let taken = if e.taken == first { first } else { second };
            let snapshot = ScanSnapshot::new(&tree, taken, true).unwrap();
            assert!(snapshot.write(&current, || Ok(policy)).is_none());
        }
        let saved = history::list(&current);
        assert_eq!(saved.len(), 4);
        for new in saved {
            let old = released.iter().find(|e| (e.taken == first, e.full, e.delta) == (new.taken == first, new.full, new.delta)).unwrap();
            assert_eq!(new.file.parent(), Some(current.join(bucket).as_path()));
            // The delta body refers to a unique keyframe name. Full scans and keyframes
            // should be byte compatible with the released files as written.
            if !new.delta && old.taken == new.taken {
                assert_eq!(std::fs::read(&new.file).unwrap(), std::fs::read(&old.file).unwrap());
            }
            assert_eq!(history::load(&new).unwrap().nodes[ROOT].size, history::load(old).unwrap().nodes[ROOT].size);
        }
    }

    /// Astra R02: 200 GB removed and 10 GB grown is -190 GB, said with both parts.
    #[test]
    fn the_line_says_the_real_change_and_what_is_gone() {
        let gb = 1i128 << 30;
        let line = change_line(-190 * gb, 10 * gb, "1 day ago", 3);
        assert!(line.starts_with("\u{2212}190"), "{line}");
        assert!(line.contains("+10") && line.contains("in what is here now") && line.contains("\u{2212}200") && line.contains("no longer here"), "{line}");
        // nothing gone: the short line
        assert_eq!(change_line(5 * gb, 5 * gb, "1 day ago", 1), format!("+{} since the scan 1 day ago \u{00B7} 1 snapshot in all", crate::format::size(5 << 30)));
        assert!(unreadable_line(2, false).starts_with("2 snapshots couldn't be read"));
        assert!(unreadable_line(1, true).contains("1 snapshot was"));
    }

    /// Per folder, the real old size: `a` lost 50 and `a\x` grew 20, so `a` shrank and the
    /// whole grew by `b`'s 30; a folder that grew while another shrank is still named.
    #[test]
    fn grew_most_uses_real_old_sizes() {
        let t = tree();
        let now = |k: usize| [130u64, 70, 60, 70][k];
        let then = |k: usize| [100u64, 100, 30, 50][k];
        assert_eq!(grew_most(&t, 0, &now, &then), format!("Grew most: b (+{} of +{})", crate::format::size(30), crate::format::size(30)));
        // b grew 60 while a lost 59 (review: it read "spread over many folders")
        let now = |k: usize| [101u64, 41, 60, 41][k];
        let then = |k: usize| [100u64, 100, 0, 100][k];
        assert!(grew_most(&t, 0, &now, &then).starts_with("Grew most: b"), "{}", grew_most(&t, 0, &now, &then));
    }
}
