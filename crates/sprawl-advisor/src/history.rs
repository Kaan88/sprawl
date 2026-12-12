//! Scan history: snapshots saved after each scan, the retention policy, and projecting an old
//! snapshot onto the current tree (for the time-lapse and "what changed").
//!
//! Layout: `%LOCALAPPDATA%\Sprawl\snapshots\<key>\` per scanned root, holding `root.txt`
//! (the root path) and `<unix seconds>.<unique>.fo.dtsn` (folders only), `.df.dtsn` (folders
//! only, stored as changes against the file it names) and `.full.dtsn` (the whole tree).
//! New buckets use a SHA-256 root key; validated legacy buckets and filenames remain readable.
//!
//! Every scan's folders-only snapshot is a delta against the previous one of the same root,
//! with a keyframe (a whole snapshot, `.fo.dtsn`) at least every eight snapshots and whenever
//! the delta would be more than half a whole one. Old whole snapshots (version 1 files) are
//! keyframes too. A chain is only ever read from its keyframe, so a missing or damaged file
//! costs the snapshots built on it, never the rest.
//!
//! Retention (see docs/plans/ai-advisor.md): every folders-only snapshot from the last 30
//! days, then the newest per week for 6 months, then the newest per month; the newest 3 full
//! snapshots per root; and a total cap that removes the oldest folders-only snapshots first,
//! never a file a kept delta is built on.
//!
//! A scan of a folder the History already shows, from a scan of a folder above it made within
//! the last day and with no later point of its own, is not saved at all: the slider can show
//! the drive's snapshot projected onto it.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::io::{Read, Write};
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sprawl_core::{Tree, ROOT};
use windows_sys::Win32::Storage::FileSystem::{GetFileInformationByHandle, GetFileInformationByHandleEx, FileIdInfo, BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO};

use crate::snapshot::{self, FILES_HERE};
use crate::store::{ensure_dir, nonce, delete, write_atomic_until, lock, stage_write, try_lock};
#[cfg(test)]
use crate::store::write_atomic;

pub const KEEP_FULL: usize = 3;
const DAY: u64 = 86_400;
/// A keyframe at least every eight snapshots of a root: at most seven deltas in a row, so a
/// lost file costs at most a short run of the slider.
pub const MAX_DELTAS: usize = 7;
/// How far a chain may be followed before it is treated as damaged (a hand-made loop).
const MAX_CHAIN: usize = 64;

pub fn base_dir() -> Option<PathBuf> {
    if crate::read_only() { return None; }
    std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join("Sprawl").join("snapshots"))
}

/// The same bounded retention policy for the GUI, the scheduled check and standalone MCP.
#[derive(Clone, Copy)]
pub struct Retention {
    pub enabled: bool,
    pub cap_mb: u32,
    pub full_per_root: usize,
}

impl Retention {
    pub const CAPS_MB: [u32; 4] = [500, 1024, 2048, 5120];

    pub fn parse<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Self {
        let enabled = get("snapshots").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let cap_mb = get("snapshot_cap_mb").and_then(|v| v.parse().ok()).filter(|n| Self::CAPS_MB.contains(n)).unwrap_or(1024);
        let k = &crate::tuning::KEEP_FULL;
        let full_per_root = k.clamp(get(k.key).and_then(|s| s.parse().ok()).unwrap_or(k.default)) as usize;
        Self { enabled, cap_mb, full_per_root }
    }

    /// The saved policy; History off when the settings can't be read.
    pub fn load() -> Self {
        Self::read().unwrap_or_else(|_| Self::parse(|_| None))
    }

    /// The saved policy, or why the settings file couldn't be read now (in use while it is
    /// replaced, say). A settings file that isn't there is History off, as Sprawl's defaults
    /// have it.
    pub fn read() -> io::Result<Self> {
        let Some(path) = std::env::var_os("APPDATA").map(PathBuf::from) else { return Ok(Self::parse(|_| None)) };
        let bytes = sprawl_core::local::read_checked(&path, &["Sprawl"], "settings.ini", 1 << 20)?.unwrap_or_default();
        let text = String::from_utf8(bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "settings.ini isn't UTF-8"))?;
        Ok(Self::parse(|key| text.trim_start_matches('\u{feff}').lines().rev().filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim())))
    }

    /// Whether History is still on, read again for a save about to publish: only a settings
    /// file read whole that says off is off. One that can't be read (twice, a moment apart)
    /// leaves the save to the policy it was started with: a scan is never dropped because the
    /// settings were being written as it finished.
    pub fn still_on(read: impl Fn() -> io::Result<Self>) -> bool {
        match read().or_else(|_| {
            std::thread::sleep(Duration::from_millis(20));
            read()
        }) {
            Ok(policy) => policy.enabled,
            Err(_) => true,
        }
    }
}

#[cfg(test)]
#[test]
fn retention_uses_the_saved_bounds_and_fails_closed_without_opt_in() {
    let settings = std::collections::BTreeMap::from([("snapshots", "true"), ("snapshot_cap_mb", "2048"), ("tuneKeepFull", "2")]);
    let policy = Retention::parse(|key| settings.get(key).copied());
    assert!(policy.enabled);
    assert_eq!((policy.cap_mb, policy.full_per_root), (2048, 2));
    let policy = Retention::parse(|key| (key == "snapshot_cap_mb").then_some("18446744073709551615"));
    assert!(!policy.enabled);
    assert_eq!(policy.cap_mb, 1024);
}

/// Collision-resistant identity of the root spelling, without probing that root on disk.
pub fn key(root: &Path) -> String {
    use sha2::{Digest, Sha256};
    let identity = root_id(root).unwrap_or_else(|| root.to_string_lossy().into_owned());
    format!("v3-{:x}", Sha256::digest(identity.as_bytes()))
}

fn folded_key(root: &Path) -> String {
    use sha2::{Digest, Sha256};
    format!("v2-{:x}", Sha256::digest(root_id(root).unwrap_or_default().to_lowercase().as_bytes()))
}

fn root_id(root: &Path) -> Option<String> {
    let s = root.to_str()?.replace('/', "\\");
    let s = if let Some(rest) = s.strip_prefix(r"\\?\UNC\") { format!(r"\\{rest}") }
        else if let Some(rest) = s.strip_prefix(r"\\?\") { rest.to_string() } else { s };
    if s.len() > 128 << 10 || s.chars().any(char::is_control) { return None; }
    let b = s.as_bytes();
    let parts = if let Some(rest) = s.strip_prefix(r"\\") {
        if rest.split('\\').filter(|p| !p.is_empty()).count() < 2 { return None; }
        rest
    } else if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' { &s[3..] }
    else { return None; };
    if parts.split('\\').any(|p| matches!(p, "." | "..") || p.contains([':', '*', '?', '"', '<', '>', '|'])) { return None; }
    let parts = parts.split('\\').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\\");
    if s.starts_with(r"\\") { Some(format!(r"\\{parts}")) }
    else { Some(format!("{}:\\{parts}", b[0].to_ascii_uppercase() as char).trim_end_matches('\\').to_string()) }
}

/// Observation identity preserves component case. Live scans already supply canonical names.
pub fn covers(root: &Path, path: &Path) -> bool {
    root_id(root).zip(root_id(path)).is_some_and(|(root, path)| path == root || path.strip_prefix(&root).is_some_and(|tail| tail.starts_with('\\')))
}

pub fn find_path(tree: &Tree, path: &Path) -> Option<usize> {
    let wanted = root_id(path)?;
    let starts = if tree.nodes.first()?.name == sprawl_core::MULTIPLE { tree.nodes[ROOT].children.clone() } else { vec![ROOT] };
    for start in starts {
        let base = root_id(&tree.path_of(start))?;
        if wanted != base && !wanted.strip_prefix(&base).is_some_and(|tail| tail.starts_with('\\')) { continue; }
        let mut node = start;
        for part in wanted[base.len()..].split('\\').filter(|part| !part.is_empty()) {
            node = tree.nodes[node].children.iter().copied().find(|&child| tree.nodes[child].name == part)?;
        }
        return Some(node);
    }
    None
}

fn legacy_key(root: &Path) -> String {
    let s = root.to_string_lossy();
    let s = s.trim_end_matches(['\\', '/']);
    let k: String = s
        .chars()
        .map(|c| match c {
            '\\' | '/' => '~',
            ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c => c,
        })
        .collect();
    k.replace("_~", "~").trim_end_matches('_').to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub root: PathBuf,
    pub taken: SystemTime,
    pub file: PathBuf,
    pub full: bool,
    /// A folders-only snapshot stored as changes against `delta_base`.
    pub delta: bool,
    pub bytes: u64,
    /// The file this delta continues, as its own header names it (never followed when missing).
    delta_base: Option<PathBuf>,
    base: PathBuf,
    identity: Identity,
    modified: Option<SystemTime>,
}

#[derive(Clone, Debug, PartialEq)]
enum Identity { Full(u64, [u8; 16]), Legacy(u32, u64) }

fn bad() -> io::Error { io::Error::other("History's path, identity or metadata changed") }

fn text(path: &Path, max: u64) -> io::Result<String> {
    let mut file = sprawl_core::local::file(path, max)?;
    let mut text = String::new();
    file.file.read_to_string(&mut text)?;
    Ok(text)
}

fn bucket(path: &Path) -> io::Result<(sprawl_core::local::Directory, PathBuf)> {
    let held = sprawl_core::local::directory(path)?;
    let root = bucket_root(&held)?;
    Ok((held, root))
}

fn bucket_root(held: &sprawl_core::local::Directory) -> io::Result<PathBuf> {
    let root = PathBuf::from(text(&held.path.join("root.txt"), 128 << 10)?);
    root_id(&root).ok_or_else(bad)?;
    let name = held.path.file_name().ok_or_else(bad)?.to_string_lossy();
    if name != key(&root) && name != folded_key(&root) && name != legacy_key(&root) { return Err(bad()); }
    Ok(root)
}

fn stamp(name: &str) -> Option<(SystemTime, bool, bool)> {
    let (stem, full, delta) = if let Some(s) = name.strip_suffix(".full.dtsn") {
        (s, true, false)
    } else if let Some(s) = name.strip_suffix(".df.dtsn") {
        (s, false, true)
    } else if let Some(s) = name.strip_suffix(".fo.dtsn") {
        (s, false, false)
    } else {
        return None;
    };
    let (t, unique) = stem.split_once('.').map_or((stem, None), |(t, n)| (t, Some(n)));
    if unique.is_some_and(|n| n.is_empty() || n.len() > 128 || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) { return None; }
    Some((UNIX_EPOCH.checked_add(Duration::from_secs(t.parse().ok()?))?, full, delta))
}

fn file_id(file: &fs::File) -> io::Result<Identity> {
    let mut full: FILE_ID_INFO = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandleEx(file.as_raw_handle().cast(), FileIdInfo, (&mut full as *mut FILE_ID_INFO).cast(), std::mem::size_of::<FILE_ID_INFO>() as u32) } != 0 {
        return Ok(Identity::Full(full.VolumeSerialNumber, full.FileId.Identifier));
    }
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle().cast(), &mut info) } == 0 { return Err(io::Error::last_os_error()); }
    Ok(Identity::Legacy(info.dwVolumeSerialNumber, (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow)))
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Bodies are encoded by the caller (on its thread); this compresses and writes them.
pub struct Pending {
    /// The scanned folder's size, kept beside the snapshots (the welcome screen shows it).
    pub size: u64,
    pub root: PathBuf,
    pub taken: SystemTime,
    /// When the scan was finished and accepted: a Clear History made after it turns the save
    /// away ([`cleared_since`]). The scan's time unless [`accepted_at`](Self::accepted_at) says.
    accepted: SystemTime,
    /// The folders-only tree, kept so [`Pending::save`] can diff it against the previous
    /// snapshot on its thread.
    folders: Tree,
    /// Its whole-snapshot body: a keyframe, or the fallback when a delta is not worth it.
    folders_body: Vec<u8>,
    full: Option<Vec<u8>>,
}

/// Encode the snapshots for a finished scan (fast; the slow part is [`Pending::save`]).
pub fn prepare(tree: &Tree, taken: SystemTime, full: bool) -> Pending {
    let folders = snapshot::folders_only(tree);
    let folders_body = snapshot::encode_ordered(&folders, taken);
    let full = full.then(|| snapshot::encode(tree, taken));
    Pending { size: tree.nodes[sprawl_core::ROOT].size, root: tree.root_path.clone(), taken, accepted: taken, folders, folders_body, full }
}

/// A successful publication or pruning pass can leave History over its cap.
#[derive(Debug, Default)]
pub struct RetentionReport {
    // Keep the first failure in memory. Never send diagnostics while holding the store lock.
    promotion_failure: Option<(PathBuf, io::Error)>,
}

impl RetentionReport {
    /// The footer's words: the file's name only, and the cause last, because the footer clips
    /// what does not fit and what was kept matters most. [`log_line`](Self::log_line) has the
    /// full path.
    pub fn warning(&self) -> Option<String> {
        let (file, err) = self.promotion_failure.as_ref()?;
        let name = file.file_name().map_or_else(|| file.display().to_string(), |n| n.to_string_lossy().into_owned());
        Some(format!("History retention couldn't rewrite {name}; the snapshots it is built on were kept ({err})."))
    }

    /// The same failure with the file's full path, for the log.
    pub fn log_line(&self) -> Option<String> {
        let (file, err) = self.promotion_failure.as_ref()?;
        Some(format!("History retention couldn't rewrite {} ({err}); the snapshots it is built on were kept.", file.display()))
    }
}

impl Pending {
    /// The scan was finished at `at` (a scan whose time is when it started, as the MCP scan's
    /// is): a Clear History before then does not turn its save away; one after it does.
    pub fn accepted_at(mut self, at: SystemTime) -> Pending {
        self.accepted = at.max(self.taken);
        self
    }

    /// Write into `base` and apply the retention policy with a total cap.
    pub fn save(self, base: &Path, cap_bytes: u64) -> io::Result<RetentionReport> {
        self.save_bounded(base, cap_bytes, crate::tuning::get(&crate::tuning::KEEP_FULL) as usize)
    }

    pub fn save_retained(self, base: &Path, policy: Retention) -> io::Result<RetentionReport> {
        self.save_retained_until(base, policy, &|| false)
    }

    pub(crate) fn save_retained_until(self, base: &Path, policy: Retention, stop: &dyn Fn() -> bool) -> io::Result<RetentionReport> {
        // History may be switched off (in this window's Settings or another's) while the
        // snapshot is encoded and staged: the saved switch is read again under the store lock,
        // just before anything is published
        self.save_retained_gated(base, policy, stop, &|| Retention::still_on(Retention::read))
    }

    /// [`save_retained`](Self::save_retained), with the saved switch read again by `still_on`
    /// under the store lock: the caller's own way of reading the policy it passed (see
    /// [`Retention::still_on`]: a read that fails is not "off").
    pub fn save_retained_while(self, base: &Path, policy: Retention, still_on: &dyn Fn() -> bool) -> io::Result<RetentionReport> {
        self.save_retained_gated(base, policy, &|| false, still_on)
    }

    /// [`save_retained_until`](Self::save_retained_until) with the saved switch read by `on`.
    fn save_retained_gated(self, base: &Path, policy: Retention, stop: &dyn Fn() -> bool, on: &dyn Fn() -> bool) -> io::Result<RetentionReport> {
        if !policy.enabled { return Err(io::Error::other(Off)); }
        let check = || if stop() { Err(io::Error::new(io::ErrorKind::Interrupted, "scan stopped before saving History")) } else { Ok(()) };
        self.save_with(base, u64::from(policy.cap_mb) << 20, policy.full_per_root, &check, &|| if on() { Ok(()) } else { Err(io::Error::other(Off)) }, |_| {}, promote)
    }

    fn save_bounded(self, base: &Path, cap_bytes: u64, full_per_root: usize) -> io::Result<RetentionReport> {
        self.save_checked(base, cap_bytes, full_per_root, &|| Ok(()))
    }

    fn save_checked(self, base: &Path, cap_bytes: u64, full_per_root: usize, check: &dyn Fn() -> io::Result<()>) -> io::Result<RetentionReport> {
        self.save_with(base, cap_bytes, full_per_root, check, &|| Ok(()), |_| {}, promote)
    }

    /// `gate` is asked once, under the store lock, right before the first file is published:
    /// an error there publishes nothing (History was switched off meanwhile). A Clear History
    /// made after this scan was taken refuses the save there too ([`cleared_since`]).
    #[allow(clippy::too_many_arguments)]
    fn save_with(self, base: &Path, cap_bytes: u64, full_per_root: usize, check: &dyn Fn() -> io::Result<()>, gate: &dyn Fn() -> io::Result<()>,
        selected: impl FnOnce(&Entry),
        promote: impl Fn(&Entry, &dyn Fn() -> io::Result<()>) -> io::Result<()>) -> io::Result<RetentionReport> {
        check()?;
        crate::require_write()?;
        let identity = root_id(&self.root).ok_or_else(bad)?;
        // A scan of a folder a fresh scan above it already shows adds a duplicate point: see
        // [`covered_by_recent`]. Nothing is written, not even a bucket.
        if covered_by_recent(base, &self.root, self.taken) { return Ok(RetentionReport::default()); }
        let base = ensure_dir(base)?;
        check()?;
        let held = ensure_dir(&base.path.join(key(&self.root)))?;
        let dir = &held.path;
        let root_exists = || match text(&dir.join("root.txt"), 128 << 10) {
            Ok(stored) if root_id(Path::new(&stored)).as_ref() == Some(&identity) => Ok(true),
            Ok(_) => Err(bad()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        };
        if let Err(e) = root_exists() {
            if !matches!(e.raw_os_error(), Some(32 | 33)) { return Err(e); }
            let _turn = lock(&base.path)?;
            root_exists()?;
        }
        let t = secs(self.taken);
        let unique = nonce();
        let stage = |body: &[u8], base_name: Option<&str>| {
            stage_write(dir, check, |file| {
                let mut buffered = io::BufWriter::new(file);
                match base_name {
                    Some(b) => snapshot::write_delta_body(body, b, 9, &mut buffered)?,
                    None => snapshot::write_body(body, 9, &mut buffered)?,
                }
                buffered.flush()?;
                if buffered.get_ref().metadata()?.len() > snapshot::MAX_FILE { return Err(io::Error::new(io::ErrorKind::InvalidData, "snapshot exceeds the supported file size")); }
                Ok(())
            })
        };
        let entries = bucket_entries(&base.path, dir);
        check()?;
        let delta = self.delta_for(&entries, dir);
        if let Some((_, links)) = &delta { selected(links[0]); }
        let full = self.full.as_deref().map(|body| stage(body, None)).transpose()?;
        let (mut staged, mut suffix) = match &delta {
            Some((body, links)) => {
                let name = links[0].file.file_name().and_then(|n| n.to_str()).ok_or_else(bad)?;
                (stage(body, Some(name))?, "df")
            }
            None => (stage(&self.folders_body, None)?, "fo"),
        };

        // Retention spans every bucket, so all publishers, pruning and Clear History use
        // the same store-wide lock. The potentially slow encoding and flush above do not.
        let mut turn = lock(&base.path)?;
        if let Some((_, links)) = &delta {
            if !same_chain(links, check)? {
                drop(turn);
                drop(staged);
                staged = stage(&self.folders_body, None)?;
                suffix = "fo";
                turn = lock(&base.path)?;
            }
        }
        check()?;
        // Under the lock, so no Clear and no switch-off can come between these and the publish.
        gate()?;
        if cleared_since(&base.path, self.accepted)? { return Err(io::Error::other(ClearedMeanwhile)); }
        if !root_exists()? {
            write_atomic_until(dir, "root.txt", false, check, |f| f.write_all(self.root.to_string_lossy().as_bytes()))?;
        }
        if let Some(full) = full {
            full.publish(&format!("{t}.{unique}.full.dtsn"), false, check)?;
        }
        staged.publish(&format!("{t}.{unique}.{suffix}.dtsn"), false, check)?;
        let previous = match text(&dir.join("last.txt"), 1024) {
            Ok(last) => last.split_whitespace().next().and_then(|t| t.parse::<u64>().ok()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        if previous.is_none_or(|previous| t >= previous) {
            write_atomic_until(dir, "last.txt", true, check, |file| write!(file, "{t} {}", self.size))?;
        }
        let result = prune_locked(&base, cap_bytes, SystemTime::now(), full_per_root, check, promote);
        drop(turn);
        result
    }

    /// The delta that stands for this scan's folders-only tree, when the previous snapshot is
    /// readable and the chain short enough and the delta under half a whole one.
    fn delta_for<'a>(&self, entries: &'a [Entry], dir: &Path) -> Option<(Vec<u8>, Vec<&'a Entry>)> {
        let prev = previous(entries, dir, self.taken)?;
        let links = walk_bases(prev, |cur| base_of(entries, cur), &|| Ok(())).ok()??;
        if links.len() > MAX_DELTAS { return None; }
        // reading the base also proves its own chain: a gap in it writes a keyframe
        let old = load(prev).ok()?;
        let body = snapshot::encode_delta(&old, &self.folders, self.taken)?;
        if body.len().saturating_mul(2) > self.folders_body.len() { return None; }
        Some((body, links))
    }
}

/// The exact files used to encode this delta must still be present under the publish lock.
fn same_chain(links: &[&Entry], check: &dyn Fn() -> io::Result<()>) -> io::Result<bool> {
    for entry in links {
        check()?;
        let matches = entry_path(entry).and_then(|(_held, path)| {
            let file = sprawl_core::local::file(&path, snapshot::MAX_FILE)?;
            check_entry(entry, &file.file)
        });
        if matches.is_err() { return Ok(false); }
    }
    Ok(true)
}

/// The snapshot of `dir` taken at or before `taken` (the one to build a delta on).
fn previous<'a>(entries: &'a [Entry], dir: &Path, taken: SystemTime) -> Option<&'a Entry> {
    entries.iter().filter(|e| !e.full && e.file.parent() == Some(dir) && e.taken <= taken).max_by(|a, b| (a.taken, &a.file).cmp(&(b.taken, &b.file)))
}

/// The snapshot a delta continues, by the file name its header stores: `None` when that file
/// is gone or belongs to another moment.
fn base_of<'a>(entries: &'a [Entry], e: &'a Entry) -> Option<&'a Entry> {
    let name = e.delta_base.as_ref()?.file_name()?;
    entries.iter().find(|x| !x.full && x.file.parent() == e.file.parent() && x.file.file_name() == Some(name) && x.taken <= e.taken)
}

/// The files `e` is built from, oldest first: the keyframe and the deltas after it, each
/// named by the base its own header stores. A missing or misnamed base breaks the chain.
fn chain<'a>(entries: &'a [Entry], e: &'a Entry) -> Option<Vec<&'a Entry>> {
    let mut out = walk_bases(e, |cur| base_of(entries, cur), &|| Ok(())).ok()??;
    out.reverse();
    Some(out)
}

/// Walk a chain tip-first. Equal timestamps are valid, but revisiting a file, missing a
/// base, or exceeding the depth bound means the chain cannot be safely pruned.
fn walk_bases<'a>(e: &'a Entry, base: impl Fn(&'a Entry) -> Option<&'a Entry>, check: &dyn Fn() -> io::Result<()>) -> io::Result<Option<Vec<&'a Entry>>> {
    let mut out: Vec<&Entry> = Vec::new();
    let mut cur = e;
    loop {
        check()?;
        if out.len() > MAX_CHAIN || out.iter().any(|old| old.file == cur.file) { return Ok(None); }
        out.push(cur);
        if !cur.delta { return Ok(Some(out)); }
        let Some(parent) = base(cur) else { return Ok(None); };
        cur = parent;
    }
}

type Bases<'a> = HashMap<(&'a Path, &'a std::ffi::OsStr), &'a Entry>;

fn index_bases<'a>(entries: &'a [Entry], check: &dyn Fn() -> io::Result<()>) -> io::Result<Bases<'a>> {
    let mut bases = HashMap::new();
    for e in entries {
        check()?;
        if let (false, Some(dir), Some(name)) = (e.full, e.file.parent(), e.file.file_name()) {
            bases.entry((dir, name)).or_insert(e);
        }
    }
    Ok(bases)
}

fn indexed_base<'a>(bases: &Bases<'a>, e: &Entry) -> Option<&'a Entry> {
    let dir = e.file.parent()?;
    let name = e.delta_base.as_deref()?.file_name()?;
    bases.get(&(dir, name)).copied().filter(|base| base.taken <= e.taken)
}

/// The deltas of a *complete* listing that can never be read: one whose header names no base
/// (it is damaged), whose base isn't in its folder (lost, or stranded by a Sprawl before
/// 1.0.11), or whose chain runs into such a delta. Nothing readable is built on one, so
/// removing it strands nothing, and keeping it would switch trimming and Clear History off for
/// good (every pass would find the same broken chain).
///
/// Only for a listing in which every snapshot file was opened: there a base that isn't listed
/// isn't on disk. A file that is only in use for a moment fails the listing itself, and the
/// pass, before this is asked. A chain that loops or is too deep is not lost but corrupt in a
/// way this doesn't judge: it still stops the pass, as before.
fn lost<'a>(entries: &'a [Entry], bases: &Bases<'a>, check: &dyn Fn() -> io::Result<()>) -> io::Result<HashSet<&'a Path>> {
    let mut out = HashSet::new();
    for e in entries.iter().filter(|e| e.delta) {
        let mut cur = e;
        let mut seen: Vec<&Path> = Vec::new();
        let is_lost = loop {
            check()?;
            if !cur.delta || seen.len() > MAX_CHAIN || seen.contains(&cur.file.as_path()) { break false; }
            if out.contains(cur.file.as_path()) { break true; }
            seen.push(cur.file.as_path());
            match indexed_base(bases, cur) {
                Some(base) => cur = base,
                None => break true,
            }
        };
        if is_lost {
            // every delta walked hangs from the lost one
            out.extend(seen);
        }
    }
    Ok(out)
}

/// True when a snapshot of a folder above `root` taken within the last day already shows it,
/// and `root` has no later snapshot of its own. Scanning the folder again would add a point the
/// slider can already show (the drive's snapshot, projected onto the folder), so nothing is
/// saved; once the covering snapshot is a day old, or the folder has a newer point of its own,
/// its history resumes.
fn covered_by_recent(base: &Path, root: &Path, taken: SystemTime) -> bool {
    let Some(me) = root_id(root) else { return false; };
    let scans = last_scans(base);
    let own = scans.iter().filter(|(r, _, _)| root_id(r).as_deref() == Some(me.as_str())).map(|(_, when, _)| *when).max();
    scans.iter().any(|(r, when, _)| {
        root_id(r).is_some_and(|id| id != me && covers(r, root))
            && taken.duration_since(*when).is_ok_and(|age| age <= Duration::from_secs(DAY))
            && own.is_none_or(|own| own <= *when)
    })
}

/// Each scanned root's last scan: (root, when, the folder's size then), newest first. Roots
/// saved before the size was kept are left out.
pub fn last_scans(base: &Path) -> Vec<(PathBuf, SystemTime, u64)> {
    let mut out = Vec::new();
    let Ok(base) = sprawl_core::local::directory(base) else { return out; };
    let Ok(dirs) = fs::read_dir(&base.path) else { return out };
    for d in dirs.flatten() {
        let Ok((held, root)) = bucket(&d.path()) else { continue; };
        let Ok(last) = text(&held.path.join("last.txt"), 1024) else { continue; };
        let mut it = last.split_whitespace().map(|v| v.parse::<u64>());
        let (Some(Ok(t)), Some(Ok(size))) = (it.next(), it.next()) else { continue };
        let Some(when) = UNIX_EPOCH.checked_add(Duration::from_secs(t)) else { continue };
        out.push((root, when, size));
    }
    out.sort_by(|a, b| b.1.cmp(&a.1));
    // A root saved before 1.0 has an older folder beside its new one: name it once, newest.
    let mut named = std::collections::HashSet::new();
    out.retain(|(root, _, _)| named.insert(root_id(root).unwrap_or_else(|| root.display().to_string())));
    out
}

/// Every snapshot under `base`, oldest first.
pub fn list(base: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    let Ok(base) = sprawl_core::local::directory(base) else { return out; };
    let Ok(dirs) = fs::read_dir(&base.path) else { return out };
    for d in dirs.flatten() {
        let Ok((held, root)) = bucket(&d.path()) else { continue; };
        let Ok(files) = fs::read_dir(&held.path) else { continue };
        for f in files.flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            let Some(stamp) = stamp(&name) else { continue; };
            if let Ok(entry) = listed_entry(&base.path, &root, f.path(), stamp) { out.push(entry); }
        }
    }
    out.sort_by(|a, b| a.taken.cmp(&b.taken).then_with(|| a.file.cmp(&b.file)));
    out
}

/// The entries of one bucket folder, as [`list`] makes them (used to follow a delta's chain
/// without reading every other root's files). `base` is the snapshots folder that holds it.
fn bucket_entries(base: &Path, dir: &Path) -> Vec<Entry> {
    let Ok((held, root)) = bucket(dir) else { return Vec::new(); };
    let Ok(files) = fs::read_dir(&held.path) else { return Vec::new(); };
    let mut out = Vec::new();
    for f in files.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let Some(stamp) = stamp(&name) else { continue; };
        if let Ok(entry) = listed_entry(base, &root, f.path(), stamp) { out.push(entry); }
    }
    out.sort_by(|a, b| a.taken.cmp(&b.taken).then_with(|| a.file.cmp(&b.file)));
    out
}

fn listed_entry(base: &Path, root: &Path, path: PathBuf, (taken, full, named_delta): (SystemTime, bool, bool)) -> io::Result<Entry> {
    let mut file = sprawl_core::local::file(&path, snapshot::MAX_FILE)?;
    let meta = file.file.metadata()?;
    let identity = file_id(&file.file)?;
    let (delta, delta_base) = if named_delta { kind(&mut file.file)? } else { (false, None) };
    Ok(Entry { root: root.to_path_buf(), taken, file: path, full, delta, bytes: meta.len(), delta_base, base: base.to_path_buf(), identity, modified: meta.modified().ok() })
}

/// A snapshot file of a folder History knows the root of, as [`inventory`] found it: its path
/// and root, its size as the folder lists it, and the entry, or why it couldn't be opened now.
struct Found {
    file: PathBuf,
    root: PathBuf,
    listed: u64,
    entry: io::Result<Entry>,
}

/// A deletion pass must account for every snapshot. Remember failed opens as occupied
/// slots so Clear History can still report a count; directory errors make the count unknown.
///
/// The second number is the snapshot files in folders History can't tell the scanned root of
/// (`root.txt` missing, or naming another folder). They are nobody's: nothing here reads,
/// trims or deletes them, they are counted so Clear and Settings can say they are there, and
/// they no longer stop the pass for every other root. A `root.txt` that is only in use still
/// fails the pass.
fn inventory(base: &sprawl_core::local::Directory, check: &dyn Fn() -> io::Result<()>) -> io::Result<(Vec<Found>, Vec<(PathBuf, usize)>)> {
    let mut out = Vec::new();
    // each such folder, and how many snapshot files it holds
    let mut strays: Vec<(PathBuf, usize)> = Vec::new();
    for d in fs::read_dir(&base.path)? {
        check()?;
        let d = d?;
        if !d.file_type()?.is_dir() { continue; }
        let held = sprawl_core::local::directory(&d.path())?;
        let mut root: Option<Option<PathBuf>> = None;
        for f in fs::read_dir(&held.path)? {
            check()?;
            let f = f?;
            let name = f.file_name();
            let Some(stamp) = name.to_str().and_then(stamp) else { continue; };
            // An empty bucket (or one with only staging files) has no dependencies.
            let root = match &mut root {
                Some(root) => root,
                slot => slot.insert(match bucket_root(&held) {
                    Ok(root) => Some(root),
                    // in use or not permitted right now: not known, so the pass stops
                    Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => return Err(e),
                    Err(_) => None,
                }),
            };
            match root {
                Some(root) => {
                    // the folder listing's size: a file that can't be opened now still has one
                    let listed = f.metadata().map_or(0, |m| m.len());
                    out.push(Found { file: f.path(), root: root.clone(), listed, entry: listed_entry(&base.path, root, f.path(), stamp) });
                }
                None => match strays.last_mut().filter(|(folder, _)| *folder == held.path) {
                    Some((_, n)) => *n += 1,
                    None => strays.push((held.path.clone(), 1)),
                },
            }
        }
    }
    Ok((out, strays))
}

/// What a snapshot file holds, from its own header: a delta and the file it continues, or a
/// whole tree. A delta written whole when history is thinned keeps its file name (the deltas
/// after it name that file), so the name no longer says which: the header does. A header that
/// that is damaged or cut short makes it a delta with no base: the slider hides it and a
/// trimming pass removes it ([`lost`]). A header that couldn't be read for another reason (the
/// read was cancelled, the disk failed) is an error: the file isn't known to be damaged. So is
/// a header of a version this Sprawl doesn't know (`Unsupported`): a newer Sprawl's snapshot
/// is not damage, and an older copy still on the PC must never delete it.
fn kind(file: &mut fs::File) -> io::Result<(bool, Option<PathBuf>)> {
    match snapshot::read_header(&mut io::BufReader::new(file)) {
        Ok((true, Some(base))) => Ok((true, Some(PathBuf::from(base)))),
        Ok(_) => Ok((false, None)),
        Err(e) if matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof) => Ok((true, None)),
        Err(e) => Err(e),
    }
}

/// Snapshots that cover `root` (taken of it or of a folder above it), one per moment (the
/// full one when both exist), oldest first. A delta whose chain is broken (a file lost in the
/// middle) is left out, so the slider never offers a snapshot that can't be read.
pub fn covering(base: &Path, root: &Path) -> Vec<Entry> {
    let all = list(base);
    let mut memo: HashMap<PathBuf, bool> = HashMap::new();
    let mut v: Vec<Entry> = all
        .iter()
        .filter(|e| covers(&e.root, root) && (!e.delta || chain_ok(&all, e, &mut memo)))
        .cloned()
        .collect();
    // prefer the full snapshot of the same moment and root; then the closest root
    v.sort_by(|a, b| a.taken.cmp(&b.taken).then(b.full.cmp(&a.full)).then(b.root.as_os_str().len().cmp(&a.root.as_os_str().len())));
    v.dedup_by(|b, a| a.taken == b.taken);
    v
}

fn chain_ok(all: &[Entry], e: &Entry, memo: &mut HashMap<PathBuf, bool>) -> bool {
    let mut seen = Vec::new();
    let mut cur = e;
    let ok = loop {
        if let Some(&ok) = memo.get(&cur.file) { break ok; }
        if seen.contains(&cur.file) || seen.len() > MAX_CHAIN { break false; }
        seen.push(cur.file.clone());
        if !cur.delta { break true; }
        match base_of(all, cur) {
            Some(b) => cur = b,
            None => break false,
        }
    };
    for file in seen { memo.insert(file, ok); }
    ok
}

/// Snapshot times have one-second precision. Exclude the scan's entire start second as
/// well as all later entries, even when the question is asked hours after the scan.
pub fn earlier(base: &Path, root: &Path, scan_before: SystemTime) -> Vec<Entry> {
    let Ok(age) = scan_before.duration_since(UNIX_EPOCH) else { return Vec::new(); };
    let Some(bound) = UNIX_EPOCH.checked_add(Duration::from_secs(age.as_secs())) else { return Vec::new(); };
    covering(base, root).into_iter().filter(|entry| entry.taken < bound).collect()
}

/// What pruning will do. Pruning is two steps because a delta that is kept while an earlier
/// snapshot goes must be written whole first: [`plan`] decides (no I/O), pruning applies it.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// Snapshot files to remove.
    pub remove: Vec<PathBuf>,
    /// Deltas to write whole, oldest first. Each keeps its own file name and time, so the
    /// deltas written after it still find it: the name says when, the header says what.
    pub promote: Vec<PathBuf>,
}

/// Which files the policy removes and which deltas it writes whole first, given every entry
/// and the time now.
pub fn plan(entries: &[Entry], cap_bytes: u64, now: SystemTime) -> Plan {
    plan_checked(entries, cap_bytes, now, crate::tuning::get(&crate::tuning::KEEP_FULL) as usize, &|| Ok(())).unwrap_or_default()
}

fn plan_checked(entries: &[Entry], cap_bytes: u64, now: SystemTime, full_per_root: usize, check: &dyn Fn() -> io::Result<()>) -> io::Result<Plan> {
    // deltas that can never be read go, whatever the policy says of their age; the policy is
    // then worked out for the rest, as if they weren't there
    let gone: Vec<PathBuf> = lost(entries, &index_bases(entries, check)?, check)?.into_iter().map(Path::to_path_buf).collect();
    let live: Vec<Entry>;
    let entries = if gone.is_empty() {
        entries
    } else {
        live = entries.iter().filter(|e| !gone.contains(&e.file)).cloned().collect();
        &live[..]
    };
    let mut plan = plan_live(entries, cap_bytes, now, full_per_root, check)?;
    plan.remove.extend(gone);
    Ok(plan)
}

fn plan_live(entries: &[Entry], cap_bytes: u64, now: SystemTime, full_per_root: usize, check: &dyn Fn() -> io::Result<()>) -> io::Result<Plan> {
    let bases = index_bases(entries, check)?;
    let mut chains = HashMap::new();
    for e in entries.iter().filter(|e| e.delta) {
        let Some(links) = walk_bases(e, |cur| indexed_base(&bases, cur), check)? else { return Ok(Plan::default()); };
        chains.insert(e.file.as_path(), links);
    }
    let mut kill: Vec<PathBuf> = Vec::new();
    let mut roots: Vec<&PathBuf> = entries.iter().map(|e| &e.root).collect();
    roots.sort();
    roots.dedup();
    let now_s = secs(now);
    for root in roots {
        check()?;
        let mine: Vec<&Entry> = entries.iter().filter(|e| &e.root == root).collect();
        // full: newest 3
        let mut full: Vec<&&Entry> = mine.iter().filter(|e| e.full).collect();
        full.sort_by(|a, b| b.taken.cmp(&a.taken));
        kill.extend(full.iter().skip(full_per_root).map(|e| e.file.clone()));
        // folders only: buckets by age
        let mut fo: Vec<&Entry> = mine.iter().copied().filter(|e| !e.full).collect();
        fo.sort_by(|a, b| b.taken.cmp(&a.taken)); // newest first
        let mut seen = std::collections::HashSet::new();
        for e in fo {
            check()?;
            let age = now_s.saturating_sub(secs(e.taken));
            let bucket = if age <= 30 * DAY {
                None
            } else if age <= 183 * DAY {
                Some(("w", secs(e.taken) / (7 * DAY)))
            } else {
                Some(("m", secs(e.taken) / (30 * DAY)))
            };
            match bucket {
                Some(b) if !seen.insert(b) => kill.push(e.file.clone()),
                _ => {}
            }
        }
    }
    // A delta still kept while the snapshot it continues goes is written whole first: the point
    // stays, its base can go. Only the direct dependencies matter here: a kept base will
    // either still have its own base or be promoted before any deletion takes place.
    let mut promote: Vec<PathBuf> = Vec::new();
    for e in entries.iter().filter(|e| e.delta) {
        check()?;
        let base = chains[e.file.as_path()][1];
        if !kill.contains(&e.file) && kill.contains(&base.file) {
            promote.push(e.file.clone());
        }
    }
    // The cap: whole chains (a keyframe and the deltas built on it) and full snapshots go as
    // units, folders-only first at the same moment, oldest first, but never the unit holding a
    // root's newest snapshot. A chain is a unit because dropping its keyframe while keeping a
    // delta would mean writing that delta whole, which costs more than the keyframe it
    // replaces. A promoted delta counts at the size it will have.
    let keyframe = |e: &Entry| chains.get(e.file.as_path()).and_then(|links| links.last().copied());
    let size = |e: &Entry| if promote.contains(&e.file) { keyframe(e).map_or(e.bytes, |base| base.bytes) } else { e.bytes };
    let mut total: u64 = entries.iter().filter(|e| !kill.contains(&e.file)).map(size).sum();
    if total > cap_bytes {
        let mut newest: HashMap<&PathBuf, &Entry> = HashMap::new();
        for e in entries.iter().filter(|e| !kill.contains(&e.file)) {
            check()?;
            let best = newest.entry(&e.root).or_insert(e);
            if (e.taken, e.full, &e.file) > (best.taken, best.full, &best.file) {
                *best = e;
            }
        }
        let mut units: Vec<((bool, SystemTime, PathBuf), Vec<&Entry>)> = Vec::new();
        let mut groups: HashMap<PathBuf, Vec<&Entry>> = HashMap::new();
        for e in entries.iter().filter(|e| !kill.contains(&e.file)) {
            check()?;
            if e.full {
                units.push(((true, e.taken, e.file.clone()), vec![e]));
            } else {
                let root = keyframe(e).map_or(&e.file, |base| &base.file);
                groups.entry(root.clone()).or_default().push(e);
            }
        }
        for (root, mut g) in groups {
            g.sort_by_key(|e| e.taken);
            let oldest = g.first().map_or(UNIX_EPOCH, |e| e.taken);
            units.push(((false, oldest, root), g));
        }
        units.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, members) in units {
            check()?;
            if total <= cap_bytes {
                break;
            }
            if members.iter().any(|m| newest.get(&m.root).is_some_and(|n| n.file == m.file)) {
                continue;
            }
            for m in &members {
                total = total.saturating_sub(size(m));
                kill.push(m.file.clone());
            }
        }
    }
    // a promotion for a file the cap removed anyway is pointless
    promote.retain(|p| !kill.contains(p));
    // Nothing kept may end up without what it is built on: a promotion that cannot happen
    // leaves the bases in place, and the cap may then stay over, as one snapshot per root
    // already can.
    let live: Vec<&Entry> = entries.iter().filter(|e| e.delta && !kill.contains(&e.file) && !promote.contains(&e.file)).collect();
    for e in live {
        for b in chains[e.file.as_path()].iter().skip(1) {
            check()?;
            kill.retain(|k| k != &b.file);
        }
    }
    Ok(Plan { remove: kill, promote })
}

/// Write a delta whole, in place: its own name and time, so the deltas written after it still
/// find it. The swap is atomic, so a reader sees the old file or the whole one, never half.
fn promote(e: &Entry, check: &dyn Fn() -> io::Result<()>) -> io::Result<()> {
    let tree = load(e)?;
    let (_held, path) = entry_path(e)?;
    let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(bad)?;
    let dir = path.parent().ok_or_else(bad)?;
    let body = snapshot::encode_ordered(&tree, e.taken);
    write_atomic_until(dir, name, true, check, |file| {
        let mut buffered = io::BufWriter::new(file);
        snapshot::write_body(&body, 9, &mut buffered)?;
        buffered.flush()
    })
}

/// Write the deltas whole first, then remove what the plan names. A failed promotion
/// keeps its bases. Returns the removal count, or None if a broken chain prevented deletion.
fn apply_with(entries: &[Entry], plan: &Plan, check: &dyn Fn() -> io::Result<()>,
    promote: impl Fn(&Entry, &dyn Fn() -> io::Result<()>) -> io::Result<()>,
    remove: impl Fn(&Entry, &dyn Fn() -> io::Result<()>) -> io::Result<()>) -> io::Result<(Option<usize>, RetentionReport)> {
    check()?;
    let mut report = RetentionReport::default();
    if plan.remove.is_empty() && plan.promote.is_empty() { return Ok((Some(0), report)); }
    let bases = index_bases(entries, check)?;
    let lost = lost(entries, &bases, check)?;
    let doomed: HashSet<&Path> = plan.remove.iter().map(PathBuf::as_path).collect();
    let mut promoted = HashSet::new();
    for path in &plan.promote {
        check()?;
        let Some(e) = entries.iter().find(|e| &e.file == path) else { continue };
        if let Err(err) = promote(e, check) {
            if report.promotion_failure.is_none() { report.promotion_failure = Some((e.file.clone(), err)); }
        } else {
            promoted.insert(e.file.as_path());
        }
    }

    let mut spared = HashSet::new();
    let mut pending = Vec::new();
    for e in entries {
        // A delta that can never be read has no bases to protect, and nothing readable is
        // built on it: it goes as a leaf when the plan names it.
        if lost.contains(e.file.as_path()) {
            if doomed.contains(e.file.as_path()) { pending.push(vec![e]); }
            continue;
        }
        // Validate even chains not named by the plan. A damaged listing never authorises deletion.
        let Some(links) = walk_bases(e, |cur| indexed_base(&bases, cur), check)? else { return Ok((None, report)); };
        if doomed.contains(e.file.as_path()) {
            pending.push(links);
        } else {
            // A failed promotion is still a delta. It protects its surviving bases too.
            spare_bases(&links, &promoted, &mut spared);
        }
    }

    // Every dependent is strictly deeper than its bases, even at the same timestamp.
    // If we stop mid-pass, only leaves of the remaining chains have disappeared.
    pending.sort_by_key(|links| std::cmp::Reverse(links.len()));
    let mut removed = 0;
    for links in pending {
        check()?;
        let e = links[0];
        if spared.contains(e.file.as_path()) { continue; }
        if remove(e, check).is_err() {
            // A sharing violation (or any other failure) leaves this dependent in place.
            spare_bases(&links, &promoted, &mut spared);
        } else {
            removed += 1;
        }
        check()?;
    }
    Ok((Some(removed), report))
}

fn spare_bases<'a>(links: &[&'a Entry], promoted: &HashSet<&Path>, spared: &mut HashSet<&'a Path>) {
    if promoted.contains(links[0].file.as_path()) { return; }
    for base in links.iter().skip(1) {
        spared.insert(base.file.as_path());
        if promoted.contains(base.file.as_path()) { break; }
    }
}

pub fn prune(base: &Path, cap_bytes: u64, now: SystemTime) -> io::Result<RetentionReport> {
    crate::require_write()?;
    let Some(base) = existing_store(base)? else { return Ok(RetentionReport::default()); };
    let _turn = lock(&base.path)?;
    prune_locked(&base, cap_bytes, now, crate::tuning::get(&crate::tuning::KEEP_FULL) as usize, &|| Ok(()), promote)
}

/// A staging file's name: `<pid>-<count>-<nanoseconds>.tmp`, all hex ([`crate::store::nonce`]).
fn staging_name(name: &str) -> bool {
    name.strip_suffix(".tmp").is_some_and(|stem| {
        let parts: Vec<&str> = stem.split('-').collect();
        parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.len() <= 32 && p.bytes().all(|b| b.is_ascii_hexdigit()))
    })
}

/// A staging file this old belongs to no save still running.
const STAGING_STALE: Duration = Duration::from_secs(DAY);

/// Remove the staging files a save left in a snapshot folder when its process was ended part
/// way (an MCP server killed mid-save): nothing lists them and nothing else removes them. Only
/// plain files named as [`staging_name`] says, a day old by the clock (a save in another
/// process stages outside the lock, and its file is minutes old at most), each opened as
/// itself and removed through that handle. Under the store lock, as all of trimming is.
fn sweep_staging(base: &sprawl_core::local::Directory, now: SystemTime) {
    let Ok(dirs) = fs::read_dir(&base.path) else { return };
    // the snapshots folder's own: the Clear mark's staging file
    sweep_staging_in(&base.path, now);
    for d in dirs.flatten() {
        if !d.file_type().is_ok_and(|t| t.is_dir()) { continue; }
        let Ok(held) = sprawl_core::local::directory(&d.path()) else { continue };
        sweep_staging_in(&held.path, now);
    }
}

/// Deletes the stale staging files directly in `dir` (never in a folder under it).
fn sweep_staging_in(dir: &Path, now: SystemTime) {
    use std::os::windows::fs::MetadataExt;
    let Ok(files) = fs::read_dir(dir) else { return };
    for f in files.flatten() {
        if !f.file_name().to_str().is_some_and(staging_name) { continue; }
        let Ok(file) = fs::OpenOptions::new().access_mode(0x0001_0080).share_mode(1 | 2 | 4).custom_flags(0x0020_0000 | 0x0010_0000).open(f.path()) else { continue };
        let Ok(meta) = file.metadata() else { continue };
        let plain = meta.is_file() && meta.file_attributes() & (0x400 | 0x1000 | 0x0004_0000 | 0x0040_0000) == 0;
        let stale = meta.modified().ok().and_then(|m| now.duration_since(m).ok()).is_some_and(|age| age >= STAGING_STALE);
        if plain && stale {
            let _ = delete(&file);
        }
    }
}

fn existing_store(base: &Path) -> io::Result<Option<sprawl_core::local::Directory>> {
    match sprawl_core::local::directory(base) {
        Ok(base) => Ok(Some(base)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn prune_locked(base: &sprawl_core::local::Directory, cap_bytes: u64, now: SystemTime, full_per_root: usize, check: &dyn Fn() -> io::Result<()>,
    promote: impl Fn(&Entry, &dyn Fn() -> io::Result<()>) -> io::Result<()>) -> io::Result<RetentionReport> {
    sweep_staging(base, SystemTime::now());
    let entries = inventory(base, check).and_then(|(rows, _)| rows.into_iter().map(|f| f.entry).collect::<io::Result<Vec<_>>>());
    check()?;
    let Ok(mut entries) = entries else { return Ok(RetentionReport::default()); }; // An incomplete listing never authorises deletion.
    entries.sort_by(|a, b| (a.taken, &a.file).cmp(&(b.taken, &b.file)));
    let plan = plan_checked(&entries, cap_bytes, now, full_per_root, check)?;
    apply_with(&entries, &plan, check, promote, remove_entry_checked).map(|(_, report)| report)
}

/// How many snapshots History holds and their bytes, counted as Clear History counts them:
/// a snapshot that can't be opened now (in use, locked) is still one, with its size from the
/// folder listing. Returns (snapshots, bytes, of them unreadable now).
pub fn stored(base: &Path) -> io::Result<(usize, u64, usize)> {
    count(base).map(|c| (c.snapshots, c.bytes, c.unreadable))
}

/// What History on disk counted, for Settings to say and for Clear History to clear: a Clear
/// asked for on this count deletes these snapshots and nothing else ([`clear_counted`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Counted {
    /// Every snapshot file, those of `unknown` included, and their bytes ([`stored`]).
    pub snapshots: usize,
    pub bytes: u64,
    /// Of them, the ones that can't be read now: in use, or in a folder of `unknown`.
    pub unreadable: usize,
    /// The folders History can't tell the scanned root of, each with how many snapshot files it
    /// holds: Clear leaves them alone.
    pub unknown: Vec<(PathBuf, usize)>,
    /// What Clear History deletes of them: how many, their bytes (as the folder lists those it
    /// can't open now), and the scanned folders they are the History of, sorted.
    pub to_clear: usize,
    pub to_clear_bytes: u64,
    pub folders: Vec<PathBuf>,
    /// Each of those, as it was counted.
    shown: Vec<Shown>,
}

/// A snapshot as it was counted: its file and scanned root, and what it was when it could be
/// opened then (its identity, size and time written). One that couldn't be opened is known by
/// its name in its folder only.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    file: PathBuf,
    root: PathBuf,
    seen: Option<(Identity, u64, Option<SystemTime>)>,
}

impl Counted {
    /// A count for a picture of Settings: what it says, and nothing a Clear could match.
    #[doc(hidden)]
    pub fn stand_in(to_clear: usize, to_clear_bytes: u64, folders: Vec<PathBuf>, unknown: Vec<(PathBuf, usize)>) -> Counted {
        let strays: usize = unknown.iter().map(|(_, n)| n).sum();
        Counted { snapshots: to_clear + strays, bytes: to_clear_bytes, unreadable: strays, unknown, to_clear, to_clear_bytes, folders, shown: Vec::new() }
    }

    /// `e` is one of the snapshots counted, still as it was then: the same file of the same
    /// root, and, if it could be opened then, the same file by identity, size and time. A
    /// snapshot saved since, or rewritten since (thinning writes a delta whole), is not.
    /// Whichever spelling the snapshots folder was given in for the count and for the clear
    /// (case, a `\\?\` prefix, a short 8.3 name), the same file and root match: paths are
    /// compared by [`path_key`].
    fn shows(&self, e: &Entry) -> bool {
        let root = |r: &Path| root_id(r).map(|id| path_key(Path::new(&id)));
        self.shown.iter().any(|s| path_key(&s.file) == path_key(&e.file) && root(&s.root).is_some() && root(&s.root) == root(&e.root)
            && s.seen.as_ref().is_none_or(|(identity, bytes, modified)| *identity == e.identity && *bytes == e.bytes && *modified == e.modified))
    }
}

/// A path as Windows matches it: no `\\?\` prefix, backslashes, no trailing one, any case. The
/// store's listings give canonical long names; only their case can differ with the spelling
/// the caller gave the snapshots folder in.
fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('/', "\\");
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    s.trim_end_matches('\\').to_lowercase()
}

impl Counted {
    #[cfg(test)]
    pub(crate) fn shown_files(&self) -> Vec<PathBuf> {
        self.shown.iter().map(|s| s.file.clone()).collect()
    }
}

/// History on disk, counted: [`stored`]'s numbers, and what a Clear on this count would delete.
pub fn count(base: &Path) -> io::Result<Counted> {
    let Some(base) = existing_store(base)? else { return Ok(Counted::default()); };
    let (rows, unknown) = inventory(&base, &|| Ok(()))?;
    // a snapshot in a folder History can't tell the root of is there, and can't be read
    let strays: usize = unknown.iter().map(|(_, n)| n).sum();
    let (mut n, mut bytes, mut unreadable) = (strays, 0, strays);
    // the failed rows don't say which file they were: their sizes come from a plain listing
    let listed: u64 = fs::read_dir(&base.path)?
        .flatten()
        .filter(|d| d.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|d| fs::read_dir(d.path()).ok())
        .flat_map(|files| files.flatten())
        .filter(|f| f.file_name().to_str().and_then(stamp).is_some())
        .filter_map(|f| f.metadata().ok().map(|m| m.len()))
        .sum();
    let mut readable_bytes = 0;
    let (mut shown, mut to_clear_bytes, mut folders) = (Vec::new(), 0, Vec::new());
    for r in rows {
        n += 1;
        let seen = match &r.entry {
            Ok(e) => {
                readable_bytes += e.bytes;
                to_clear_bytes += e.bytes;
                Some((e.identity.clone(), e.bytes, e.modified))
            }
            Err(_) => {
                unreadable += 1;
                to_clear_bytes += r.listed;
                None
            }
        };
        if !folders.contains(&r.root) { folders.push(r.root.clone()); }
        shown.push(Shown { file: r.file, root: r.root, seen });
    }
    bytes += if unreadable > 0 { listed.max(readable_bytes) } else { readable_bytes };
    folders.sort();
    Ok(Counted { snapshots: n, bytes, unreadable, unknown, to_clear: shown.len(), to_clear_bytes, folders, shown })
}

/// Clear History without stranding a dependent. Returns (deleted, not cleared). A delta that
/// can never be read ([`lost`]) is deleted like any other snapshot. What is not cleared: a
/// snapshot in use, the snapshots it is built on, and the files of a folder History can't
/// tell the scanned root of (those are left for the user to look at).
pub fn clear(base: &Path) -> io::Result<(usize, usize)> {
    clear_report(base).map(|c| (c.deleted, c.left))
}

/// What Clear History did.
#[derive(Debug, Default, PartialEq)]
pub struct Cleared {
    pub deleted: usize,
    /// Snapshots still there, those of `unknown`, `newer` and `held` included.
    pub left: usize,
    /// The folders History can't tell the scanned root of, each with how many snapshot files
    /// it holds: left for the user to look at, and named so they can.
    pub unknown: Vec<(PathBuf, usize)>,
    /// Snapshots the count Clear was asked on didn't show (saved or rewritten since): kept.
    pub newer: usize,
    /// Of those it did show, the ones a kept newer one is built on: kept with it.
    pub held: usize,
}

/// [`clear`], with the folders it left alone.
pub fn clear_report(base: &Path) -> io::Result<Cleared> {
    clear_with(base, &|_| true)
}

/// Clear History as Settings asked for it on `counted`: the snapshots counted there go (as
/// [`clear_report`] clears, a dependent never stranded), and nothing else. One saved since the
/// count, or rewritten since, stays, and so do the snapshots it is built on.
pub fn clear_counted(base: &Path, counted: &Counted) -> io::Result<Cleared> {
    clear_with(base, &|e| counted.shows(e))
}

fn clear_with(base: &Path, shown: &dyn Fn(&Entry) -> bool) -> io::Result<Cleared> {
    clear_marking(base, shown, &mark_cleared)
}

/// [`clear_with`], marking with `mark` ([`mark_cleared`]; a test's own to make it fail).
fn clear_marking(base: &Path, shown: &dyn Fn(&Entry) -> bool, mark: &dyn Fn(&Path) -> io::Result<()>) -> io::Result<Cleared> {
    crate::require_write()?;
    let Some(base) = existing_store(base)? else { return Ok(Cleared::default()); };
    let _turn = try_lock(&base.path).map_err(|e| match e.raw_os_error() {
        Some(32 | 33) => io::Error::new(io::ErrorKind::WouldBlock, "History is busy; try again shortly."),
        _ => e,
    })?;
    sweep_staging(&base, SystemTime::now());
    let check = || Ok(());
    let (rows, unknown) = inventory(&base, &check)?;
    let total = rows.len() + unknown.iter().map(|(_, n)| n).sum::<usize>();
    let Ok(entries) = rows.into_iter().map(|f| f.entry).collect::<io::Result<Vec<_>>>() else {
        return Ok(Cleared { deleted: 0, left: total, unknown, newer: 0, held: 0 });
    };
    let remove: Vec<PathBuf> = entries.iter().filter(|e| shown(e)).map(|e| e.file.clone()).collect();
    let newer = entries.len() - remove.len();
    let held = held_for_newer(&entries, &remove, &check)?;
    // A save of a scan accepted before now that is still on its way publishes nothing after
    // this ([`cleared_since`]): the mark goes down right before the first deletion, or nothing
    // is deleted. A Clear that deletes nothing (nothing counted, or every deletion refused)
    // leaves the mark as it was.
    let before = mark_now(&base.path);
    let marked = std::cell::Cell::new(false);
    let unmarked = std::cell::RefCell::new(None);
    let plan = Plan { remove, promote: Vec::new() };
    let deleted = apply_with(&entries, &plan, &check, promote, |e, check| {
        // once the mark failed nothing is deleted, nor marked again: a mark that works on a
        // later try would delete the rest while the error says nothing was
        if unmarked.borrow().is_some() {
            return Err(io::Error::other("not marked"));
        }
        if !marked.get() {
            if let Err(err) = mark(&base.path) {
                let why = io::Error::new(err.kind(), format!("History couldn't mark itself cleared, so nothing was deleted: {err}"));
                *unmarked.borrow_mut() = Some(why);
                return Err(io::Error::other("not marked"));
            }
            marked.set(true);
        }
        remove_entry_checked(e, check)
    })?.0.unwrap_or(0);
    if let Some(err) = unmarked.into_inner() {
        return Err(err);
    }
    if deleted == 0 {
        if marked.get() { unmark(&base.path, before); }
    } else {
        // and again, for a scan accepted while this ran (the first mark holds if this one fails)
        let _ = mark(&base.path);
    }
    Ok(Cleared { deleted, left: total - deleted, unknown, newer, held })
}

/// Of the snapshots a Clear is to delete (`remove`), how many a kept one (saved since the count)
/// is built on: they stay with it.
fn held_for_newer(entries: &[Entry], remove: &[PathBuf], check: &dyn Fn() -> io::Result<()>) -> io::Result<usize> {
    let doomed: HashSet<&Path> = remove.iter().map(PathBuf::as_path).collect();
    let bases = index_bases(entries, check)?;
    let mut held: HashSet<&Path> = HashSet::new();
    for e in entries.iter().filter(|e| !doomed.contains(e.file.as_path())) {
        if let Some(links) = walk_bases(e, |cur| indexed_base(&bases, cur), check)? {
            held.extend(links.iter().skip(1).map(|b| b.file.as_path()).filter(|f| doomed.contains(f)));
        }
    }
    Ok(held.len())
}

/// The file in the snapshots folder that says when History was last cleared: nanoseconds since
/// 1970, as text. Nothing lists it as a snapshot (it is no folder), and nothing deletes it.
const CLEARED_MARK: &str = ".cleared";

fn nanos(t: SystemTime) -> u128 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

fn mark_cleared(base: &Path) -> io::Result<()> {
    let at = nanos(SystemTime::now());
    let path = base.join(CLEARED_MARK);
    // a bad mark (a folder, a link) is taken away where it can be, so a Clear can mark again: an
    // empty folder or the link itself, never what a link points to or a folder with anything in it
    if let Ok(m) = fs::symlink_metadata(&path) {
        if m.file_type().is_symlink() || is_reparse(&m) {
            let _ = fs::remove_dir(&path).or_else(|_| fs::remove_file(&path));
        } else if m.is_dir() {
            let _ = fs::remove_dir(&path);
        }
    }
    write_atomic_until(base, CLEARED_MARK, true, &|| Ok(()), |file| write!(file, "{at}"))
}

fn is_reparse(m: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x400 != 0
}

/// The mark as it is now, to put back when a Clear deleted nothing: its text, or None when there
/// was no mark (or only one that isn't a mark).
fn mark_now(base: &Path) -> Option<Vec<u8>> {
    let mut file = sprawl_core::local::file(&base.join(CLEARED_MARK), 64).ok()?;
    let mut bytes = Vec::new();
    file.file.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// A Clear that deleted nothing leaves the mark as it found it: no scan is turned away by a
/// Clear that cleared nothing.
fn unmark(base: &Path, before: Option<Vec<u8>>) {
    let path = base.join(CLEARED_MARK);
    let _ = match before {
        Some(bytes) => write_atomic_until(base, CLEARED_MARK, true, &|| Ok(()), |file| file.write_all(&bytes)),
        None => fs::remove_file(&path),
    };
}

/// The mark's time: None when there is none, or when what is there isn't a mark (a folder, a
/// link, a cloud file, more than 64 bytes): that is said in the log and History goes on. An
/// error only while it is in use (sharing), for the caller to try again.
fn read_mark(path: &Path) -> io::Result<Option<u128>> {
    let not_a_mark = |why: &dyn std::fmt::Display| {
        eprintln!("History: {} isn't a mark Sprawl wrote ({why}); it is ignored.", path.display());
        Ok(None)
    };
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) => return Err(e),
        Err(e) => return not_a_mark(&e),
        Ok(m) if !m.is_file() || is_reparse(&m) || m.len() > 64 => return not_a_mark(&"not a small plain file"),
        Ok(_) => {}
    }
    let mut file = match sprawl_core::local::file(path, 64) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) => return Err(e),
        Err(e) => return not_a_mark(&e),
    };
    let mut text = String::new();
    Ok(Some(match file.file.read_to_string(&mut text).ok().and_then(|_| text.trim().parse::<u128>().ok()) {
        Some(at) => at,
        // damaged text: the time it was written
        None => match file.file.metadata().and_then(|m| m.modified()) {
            Ok(t) => nanos(t),
            Err(e) => return not_a_mark(&e),
        },
    }))
}

/// History was cleared after a scan accepted at `accepted`: its save, still on its way when the
/// user was told History was cleared, must not publish. A mark ahead of the clock (the clock was
/// set back since) says nothing of this scan; a mark whose text is damaged is read by the time it
/// was written; what isn't a mark is no mark. In use: tried again for a moment, then the save
/// fails this once (the next one reads it again).
fn cleared_since(base: &Path, accepted: SystemTime) -> io::Result<bool> {
    let path = base.join(CLEARED_MARK);
    let mut tries = 0;
    let at = loop {
        match read_mark(&path) {
            Ok(at) => break at,
            Err(e) if tries < 20 => {
                let _ = e;
                tries += 1;
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e),
        }
    };
    Ok(at.is_some_and(|at| nanos(accepted) <= at && at <= nanos(SystemTime::now())))
}

/// The save published nothing: History is switched off ([`is_off`]).
#[derive(Debug)]
struct Off;

impl std::fmt::Display for Off {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Scan history is off")
    }
}

impl std::error::Error for Off {}

/// The save published nothing: History was cleared after the scan was taken ([`cleared_meanwhile`]).
#[derive(Debug)]
struct ClearedMeanwhile;

impl std::fmt::Display for ClearedMeanwhile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("History was cleared after this scan was made, so the scan wasn't added to it")
    }
}

impl std::error::Error for ClearedMeanwhile {}

/// A save's error says History is off (switched off before or while it was saved).
pub fn is_off(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|r| r.is::<Off>())
}

/// A save's error says History was cleared after the scan was taken.
pub fn cleared_meanwhile(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|r| r.is::<ClearedMeanwhile>())
}

/// Rebuilt trees kept for the slider: a chain is rebuilt once and moving the slider back and
/// forth over it does not read it again. Bounded by node count (a node is about 120 bytes), so
/// a big drive keeps its newest point and little else.
#[derive(Default)]
struct Cache {
    nodes: usize,
    order: Vec<PathBuf>,
    kept: HashMap<PathBuf, Kept>,
}

struct Kept {
    identity: Identity,
    modified: Option<SystemTime>,
    bytes: u64,
    tree: Tree,
}

static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
const CACHE_NODES: usize = 1_000_000;

/// The tree read from `e`'s file before, when that file is still the very same one: the same
/// bytes, time and identity, and the same root. A path never stands for another snapshot.
fn cached(e: &Entry) -> Option<Tree> {
    let c = CACHE.get()?.lock().ok()?;
    let kept = c.kept.get(&e.file)?;
    if kept.identity != e.identity || kept.modified != e.modified || kept.bytes != e.bytes { return None; }
    if root_id(&kept.tree.root_path) != root_id(&e.root) { return None; }
    Some(kept.tree.clone())
}

fn remember(e: &Entry, tree: &Tree) {
    let cache = CACHE.get_or_init(|| Mutex::new(Cache::default()));
    let Ok(mut c) = cache.lock() else { return; };
    c.insert(e, tree, CACHE_NODES);
}

impl Cache {
    /// Keep this tree, dropping the oldest ones until what is left fits `budget` nodes — or is
    /// the single newest tree, which stays even when it alone is over the budget (a drive of
    /// ten million nodes would otherwise never be cached). In all: about two trees' worth.
    fn insert(&mut self, e: &Entry, tree: &Tree, budget: usize) {
        if let Some(old) = self.kept.get(&e.file) {
            if old.identity == e.identity && old.modified == e.modified && old.bytes == e.bytes { return; }
        }
        // the file was written again since (a delta made whole when history was thinned): what
        // was kept is not it any more
        if let Some(old) = self.kept.remove(&e.file) {
            self.order.retain(|p| p != &e.file);
            self.nodes = self.nodes.saturating_sub(old.tree.nodes.len());
        }
        self.order.push(e.file.clone());
        self.nodes += tree.nodes.len();
        self.kept.insert(e.file.clone(), Kept { identity: e.identity.clone(), modified: e.modified, bytes: e.bytes, tree: tree.clone() });
        while self.order.len() > 1 {
            let newest = self.order.last().and_then(|p| self.kept.get(p)).map_or(0, |k| k.tree.nodes.len());
            if self.nodes <= budget.max(newest) { break; }
            let old = self.order.remove(0);
            if let Some(kept) = self.kept.remove(&old) {
                self.nodes = self.nodes.saturating_sub(kept.tree.nodes.len());
            }
        }
    }
}

/// Forget every kept tree (the timing test measures a cold rebuild).
#[cfg(test)]
fn clear_cache() {
    if let Some(cache) = CACHE.get() {
        if let Ok(mut c) = cache.lock() {
            *c = Cache::default();
        }
    }
}

pub fn load(e: &Entry) -> io::Result<Tree> {
    match load_chain(e) {
        Ok(tree) => Ok(tree),
        Err(first) => {
            // The file may have been written again since it was listed (a delta written whole
            // when history was thinned keeps its name): list its bucket once more and read
            // what is there now, as a fresh look would.
            let Some(dir) = e.file.parent() else { return Err(first) };
            let fresh = bucket_entries(&e.base, dir).into_iter().find(|x| x.file == e.file && x.taken == e.taken);
            match fresh {
                // only a delta that has been written whole (its kind changed, which is what
                // thinning does) is read again: a file swapped for another of the same kind is
                // still refused, as it was listed and is no longer the file it was
                Some(f) if f.delta != e.delta => load_chain(&f),
                _ => Err(first),
            }
        }
    }
}

fn load_chain(e: &Entry) -> io::Result<Tree> {
    if !e.delta { return read_one(e, None); }
    let dir = e.file.parent().ok_or_else(bad)?;
    let entries = bucket_entries(&e.base, dir);
    let links = chain(&entries, e).ok_or_else(bad)?;
    let mut tree: Option<Tree> = None;
    for link in links {
        tree = Some(read_one(link, tree.as_ref())?);
    }
    tree.ok_or_else(bad)
}

/// Read one snapshot of a chain: a whole one by itself, a delta on top of its base.
fn read_one(e: &Entry, base: Option<&Tree>) -> io::Result<Tree> {
    let (_bucket, path) = entry_path(e)?;
    let mut held = sprawl_core::local::file(&path, snapshot::MAX_FILE)?;
    check_entry(e, &held.file)?;
    if let Some(tree) = cached(e) { return Ok(tree); }
    let opened = snapshot::open(&mut io::BufReader::new(&mut held.file))?;
    let tree = if opened.delta {
        if !e.delta { return Err(bad()); }
        let old = base.ok_or_else(bad)?;
        let name = opened.base.as_deref().ok_or_else(bad)?;
        if e.delta_base.as_deref().and_then(Path::file_name) != Some(std::ffi::OsStr::new(name)) { return Err(bad()); }
        let (tree, meta) = snapshot::decode_delta(old, &opened.body)?;
        if root_id(&meta.root_path) != root_id(&e.root) || meta.taken != e.taken { return Err(bad()); }
        tree
    } else {
        if e.delta { return Err(bad()); }
        let (tree, meta) = snapshot::decode(&opened.body)?;
        if root_id(&meta.root_path) != root_id(&e.root) || meta.taken != e.taken { return Err(bad()); }
        tree
    };
    remember(e, &tree);
    Ok(tree)
}

/// The indexes of `entries[i]` and every snapshot that would be unreadable without it: the
/// deltas whose chain runs through it. The app leaves them off the slider.
pub fn dependents(entries: &[Entry], i: usize) -> Vec<usize> {
    let mut out = vec![i];
    let Some(broken) = entries.get(i) else { return out; };
    for (j, e) in entries.iter().enumerate() {
        if j == i || !e.delta || e.file.parent() != broken.file.parent() { continue; }
        let (mut cur, mut n) = (e, 0);
        while let Some(b) = base_of(entries, cur) {
            if b.file == broken.file { out.push(j); break; }
            if n > MAX_CHAIN { break; }
            cur = b;
            n += 1;
        }
    }
    out
}

fn entry_path(e: &Entry) -> io::Result<(sprawl_core::local::Directory, PathBuf)> {
    let base = sprawl_core::local::directory(&e.base)?;
    let path = sprawl_core::local::lexical(&e.file)?;
    let parent = path.parent().ok_or_else(bad)?;
    if parent.parent() != Some(base.path.as_path()) { return Err(bad()); }
    let (held, root) = bucket(parent)?;
    if root_id(&root) != root_id(&e.root) { return Err(bad()); }
    let Some((taken, full, _)) = path.file_name().and_then(|n| n.to_str()).and_then(stamp) else { return Err(bad()); };
    if taken != e.taken || full != e.full { return Err(bad()); }
    Ok((held, path))
}

fn check_entry(e: &Entry, file: &fs::File) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.file_attributes() & (0x400 | 0x1000 | 0x0004_0000 | 0x0040_0000) != 0
        || meta.len() != e.bytes || meta.modified().ok() != e.modified || file_id(file)? != e.identity { return Err(bad()); }
    Ok(())
}

/// Delete only this listed History file, after revalidating its pinned bucket and identity.
pub fn remove_entry(e: &Entry) -> io::Result<()> {
    remove_entry_checked(e, &|| Ok(()))
}

pub(crate) fn remove_entry_checked(e: &Entry, check: &dyn Fn() -> io::Result<()>) -> io::Result<()> {
    crate::require_write()?;
    let (_bucket, path) = entry_path(e)?;
    let file = fs::OpenOptions::new().access_mode(0x0001_0080).share_mode(1 | 2 | 4)
        .custom_flags(0x0020_0000 | 0x0010_0000).open(path)?;
    check_entry(e, &file)?;
    check()?;
    delete(&file)
}

/// The size every node of `cur` had in `old` (0 where it didn't exist), consistent so folders
/// are the sum of their children. Files a folders-only snapshot doesn't list individually get
/// a share of that folder's old `<files>` total in proportion to their size now; a folders-only
/// tree's `<files>` total gets the sum of the files the old snapshot names in that folder.
/// Names are matched without case.
/// For laying out the History map only: a folder's number here leaves out whatever it held then
/// that isn't in `cur` any more. Sizes "then" for words (totals, what grew) come from [`then`].
pub fn project(cur: &Tree, old: &Tree) -> Vec<u64> {
    then(cur, old).laid
}

/// `cur` held against an older snapshot `old`.
#[derive(Clone, Debug, Default)]
pub struct Then {
    /// [`project`]: each node's old size made of its children that are still here, for the map.
    pub laid: Vec<u64>,
    /// Folders (and the root) found by path in `old` whose old size was not what `laid` says,
    /// because they also held things that are gone, moved out or renamed: their real old size.
    pub real: HashMap<usize, u64>,
    /// Whether a node of the same path and kind was in `old`.
    pub found: Vec<bool>,
}

impl Then {
    /// What node `n` really weighed in the old snapshot: None when it wasn't there.
    pub fn old(&self, n: usize) -> Option<u64> {
        self.found.get(n).copied().unwrap_or(false).then(|| self.real.get(&n).copied().unwrap_or(self.laid[n]))
    }

    /// The scanned root's real old total (0 when the old snapshot didn't hold it).
    pub fn total(&self) -> u64 {
        self.old(ROOT).unwrap_or(0)
    }

    /// The part of the old total that was in things not in the current tree: its real old total
    /// less what the map lays out for it.
    pub fn gone(&self) -> u64 {
        self.total().saturating_sub(self.laid.first().copied().unwrap_or(0))
    }
}

/// A name as two snapshots are matched by it: Windows names differ by more than case, so
/// `games` and `Games` are one folder (renamed in case only, or spelled differently by a scan).
pub(crate) fn fold(name: &str) -> std::borrow::Cow<'_, str> {
    if name.chars().any(char::is_uppercase) {
        std::borrow::Cow::Owned(name.to_lowercase())
    } else {
        std::borrow::Cow::Borrowed(name)
    }
}

/// [`fold`], or the name as it is in a folder that holds two names differing in case only.
fn name_key(name: &str, exact: bool) -> std::borrow::Cow<'_, str> {
    if exact { std::borrow::Cow::Borrowed(name) } else { fold(name) }
}

/// The old node of each node of `cur` (same path and kind, names compared without case) in
/// `old`, None where it had none; and the old nodes under `cur`'s root that have no node in
/// `cur` (outermost only: a gone folder stands for everything in it). `<files>` totals are
/// never listed, and where `cur` holds folders only no old file is: its files have no names
/// to miss. For telling a move from growth.
pub fn pairs(cur: &Tree, old: &Tree) -> (Vec<Option<usize>>, Vec<usize>) {
    pairs_with(cur, old, &[])
}

/// [`pairs`], with folders known to be the same though their paths differ (`same`: a folder
/// of `cur` and the folder of `old` it was, renamed or moved). What is in them is paired by
/// name from there on, as for folders that kept their path.
pub fn pairs_with(cur: &Tree, old: &Tree, same: &[(usize, usize)]) -> (Vec<Option<usize>>, Vec<usize>) {
    let mut of = vec![None; cur.nodes.len()];
    let mut gone = Vec::new();
    let Some(start) = find_path(old, &cur.path_of(ROOT)) else { return (of, gone) };
    if cur.nodes[ROOT].is_dir != old.nodes[start].is_dir {
        return (of, gone);
    }
    let nameless = folders_only(cur);
    of[ROOT] = Some(start);
    let mut stack = vec![(ROOT, start)];
    for &(c, o) in same {
        of[c] = Some(o);
        stack.push((c, o));
    }
    while let Some((c, o)) = stack.pop() {
        if !cur.nodes[c].is_dir {
            continue;
        }
        // names without case, unless this folder holds two that differ in case only (a
        // case-sensitive folder): then exactly
        let mut here: HashMap<std::borrow::Cow<'_, str>, usize> = HashMap::with_capacity(cur.nodes[c].children.len());
        let mut exact = false;
        for &k in &cur.nodes[c].children {
            exact |= here.insert(fold(&cur.nodes[k].name), k).is_some();
        }
        if exact {
            here = cur.nodes[c].children.iter().map(|&k| (std::borrow::Cow::Borrowed(cur.nodes[k].name.as_str()), k)).collect();
        }
        for &ok in &old.nodes[o].children {
            let on = &old.nodes[ok];
            match here.get(&name_key(&on.name, exact)) {
                // each node now is one old node's, the first that asks
                Some(&ck) if cur.nodes[ck].is_dir == on.is_dir && of[ck].is_none() => {
                    of[ck] = Some(ok);
                    stack.push((ck, ok));
                }
                _ if !on.is_dir && (nameless || on.name == FILES_HERE) => {}
                _ => gone.push(ok),
            }
        }
    }
    if !same.is_empty() {
        // a folder that is here under another path isn't gone. One that was inside a gone
        // folder opens that folder up: what else it held is gone, each thing on its own, and
        // the folders on the way down to the one that is here are neither here nor gone.
        let here: HashSet<usize> = same.iter().map(|&(_, o)| o).collect();
        let mut tops: HashSet<usize> = gone.iter().copied().collect();
        for &(_, o) in same {
            let mut path = vec![o];
            while !tops.contains(path.last().unwrap()) {
                let Some(up) = old.nodes[*path.last().unwrap()].parent else { break };
                path.push(up);
            }
            let Some(&top) = path.last().filter(|t| tops.contains(t) && **t != o) else { continue };
            tops.remove(&top);
            for pair in path.windows(2) {
                let (below, above) = (pair[0], pair[1]);
                for &k in old.nodes[above].children.iter().filter(|&&k| k != below) {
                    let n = &old.nodes[k];
                    if n.is_dir || !(nameless || n.name == FILES_HERE) {
                        tops.insert(k);
                    }
                }
            }
        }
        gone = tops.into_iter().filter(|g| !here.contains(g)).collect();
        gone.sort_unstable();
    }
    (of, gone)
}

/// Whether a tree holds folders only (each folder's files as one `<files>` total), as a
/// light snapshot does.
pub fn folders_only(t: &Tree) -> bool {
    t.nodes.iter().any(|n| !n.is_dir && n.name == FILES_HERE)
}

/// `cur` against `old`: the map's projection, and each matched node's real old size.
pub fn then(cur: &Tree, old: &Tree) -> Then {
    then_with(cur, old, &[])
}

/// [`then`], with the folders of [`pairs_with`]'s `same` held against each other too.
pub fn then_with(cur: &Tree, old: &Tree, same: &[(usize, usize)]) -> Then {
    let mut w = vec![0u64; cur.nodes.len()];
    let mut found = vec![false; cur.nodes.len()];
    let mut matched_dirs: Vec<(usize, usize)> = Vec::new();
    let Some(start) = find_path(old, &cur.path_of(ROOT)) else { return Then { laid: w, real: HashMap::new(), found } };
    let mut stack = vec![(ROOT, start)];
    stack.extend_from_slice(same);
    while let Some((c, o)) = stack.pop() {
        let cn = &cur.nodes[c];
        if !cn.is_dir {
            if !old.nodes[o].is_dir {
                w[c] = old.nodes[o].size;
                found[c] = true;
            }
            continue;
        }
        if !old.nodes[o].is_dir {
            continue;
        }
        found[c] = true;
        matched_dirs.push((c, o));
        let on = &old.nodes[o];
        let mut by_name: std::collections::HashMap<std::borrow::Cow<'_, str>, usize> = std::collections::HashMap::with_capacity(on.children.len());
        let mut files_here = None;
        // the old folder's named files, for a tree now that holds its files as one total
        let mut named = 0u64;
        let mut any_named = false;
        // names without case, unless the old folder held two that differ in case only
        let mut exact = false;
        for &k in &on.children {
            if old.nodes[k].name == FILES_HERE && !old.nodes[k].is_dir {
                files_here = Some(old.nodes[k].size);
            } else {
                if !old.nodes[k].is_dir {
                    named += old.nodes[k].size;
                    any_named = true;
                }
                exact |= by_name.insert(fold(&old.nodes[k].name), k).is_some();
            }
        }
        if exact {
            by_name = on.children.iter().filter(|&&k| old.nodes[k].is_dir || old.nodes[k].name != FILES_HERE).map(|&k| (std::borrow::Cow::Borrowed(old.nodes[k].name.as_str()), k)).collect();
        }
        let direct_now: u64 = cn.children.iter().filter(|&&k| !cur.nodes[k].is_dir).map(|&k| cur.nodes[k].size).sum();
        let mut shared = Vec::new();
        for &k in &cn.children {
            let kn = &cur.nodes[k];
            // each old node is one node's now, the first that asks
            match by_name.remove(&name_key(&kn.name, exact)) {
                Some(ok) if old.nodes[ok].is_dir == kn.is_dir => {
                    if kn.is_dir {
                        stack.push((k, ok));
                    } else {
                        w[k] = old.nodes[ok].size;
                        found[k] = true;
                    }
                }
                // the tree now holds folders only and the old snapshot names its files: the
                // folder's files then were all of them (before, this total got 0, every folder's
                // old size read as 0 and the whole old total as gone)
                _ if !kn.is_dir && kn.name == FILES_HERE && files_here.is_none() => {
                    w[k] = named;
                    found[k] = any_named;
                }
                _ if !kn.is_dir => shared.push(k),
                _ => {}
            }
        }
        // a folders-only snapshot: share the folder's old file total out by size now, exactly
        if let (Some(total), false) = (files_here, shared.is_empty()) {
            if direct_now > 0 {
                let mut given = 0u64;
                for &k in &shared {
                    w[k] = (total as u128 * cur.nodes[k].size as u128 / direct_now as u128) as u64;
                    given += w[k];
                }
                let big = *shared.iter().max_by_key(|&&k| cur.nodes[k].size).unwrap();
                w[big] += total - given;
            }
        }
    }
    // folders: sum of children (children come after parents)
    for i in (1..cur.nodes.len()).rev() {
        if cur.nodes[i].is_dir && cur.nodes[i].children.is_empty() {
            continue;
        }
        if let Some(p) = cur.nodes[i].parent {
            w[p] += w[i];
        }
    }
    // a folder found by path weighed what the old snapshot says, whatever of it is gone now
    let real = matched_dirs.into_iter().filter(|&(c, o)| old.nodes[o].size != w[c]).map(|(c, o)| (c, old.nodes[o].size)).collect();
    Then { laid: w, real, found }
}

#[cfg(test)]
#[path = "history_clear_tests.rs"]
mod clear_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(tag: &str) -> (PathBuf, PathBuf, Tree, crate::fixtures::Cleanup) {
        let (dir, cleanup) = crate::fixtures::dir(&format!("sprawl-history-{tag}"));
        let data = dir.join("data");
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("a.bin"), b"data").unwrap();
        let tree = sprawl_core::scan(&data, |_| {}).unwrap();
        (dir.clone(), dir.join("history"), tree, cleanup)
    }

    #[test]
    fn concurrent_same_second_saves_keep_every_snapshot() {
        let (dir, base, tree, _cleanup) = fixture("concurrent");
        let taken = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 60);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        std::thread::scope(|scope| {
            let mut jobs = Vec::new();
            for size in 1..=8 {
                let mut tree = tree.clone();
                let file = tree.nodes[ROOT].children[0];
                tree.nodes[file].size = size;
                tree.compute_totals();
                let pending = prepare(&tree, taken, false);
                let (barrier, base) = (barrier.clone(), base.clone());
                jobs.push(scope.spawn(move || { barrier.wait(); pending.save(&base, u64::MAX).unwrap(); }));
            }
            let joined: Vec<_> = jobs.into_iter().map(|job| job.join()).collect();
            for result in joined { result.unwrap(); }
        });
        let entries = list(&base);
        assert_eq!(entries.len(), 8);
        let mut sizes: Vec<_> = entries.iter().map(|e| { assert_eq!(e.taken, taken); load(e).unwrap().nodes[ROOT].size }).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, (1..=8).collect::<Vec<_>>());
        assert_eq!(entries.iter().map(|e| e.file.clone()).collect::<std::collections::HashSet<_>>().len(), 8);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn comparisons_exclude_the_current_second_and_newer_scans() {
        let (dir, base, tree, _cleanup) = fixture("time-bound");
        let current = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 3600);
        for taken in [current - Duration::from_secs(60), current, current + Duration::from_secs(60)] {
            prepare(&tree, taken, false).save(&base, u64::MAX).unwrap();
        }
        let earlier = earlier(&base, &tree.root_path, current + Duration::from_millis(900));
        assert_eq!(earlier.len(), 1);
        assert_eq!(earlier[0].taken, current - Duration::from_secs(60));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn replaced_files_and_wrong_roots_are_refused() {
        let (dir, base, tree, _cleanup) = fixture("identity");
        let taken = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 60);
        prepare(&tree, taken, false).save(&base, u64::MAX).unwrap();
        let entry = list(&base).pop().unwrap();
        let preserved = entry.file.with_extension("keep");
        fs::rename(&entry.file, &preserved).unwrap();
        fs::copy(&preserved, &entry.file).unwrap();
        fs::File::options().write(true).open(&entry.file).unwrap().set_modified(entry.modified.unwrap()).unwrap();
        assert!(load(&entry).is_err() && remove_entry(&entry).is_err(), "identity matters even when bytes, size and time match");
        let current = list(&base).pop().unwrap();
        assert!(load(&current).is_ok());
        let root_file = current.file.parent().unwrap().join("root.txt");
        fs::write(&root_file, dir.join("another-root").display().to_string()).unwrap();
        assert!(list(&base).is_empty());
        assert!(load(&current).is_err() && remove_entry(&current).is_err());
        assert!(current.file.exists());
        fs::write(&root_file, tree.root_path.display().to_string()).unwrap();
        remove_entry(&current).unwrap();
        assert!(preserved.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn case_distinct_roots_and_single_file_snapshots_remain_separate() {
        let (dir, base, mut upper, _cleanup) = fixture("case-identity");
        upper.root_path = PathBuf::from(r"C:\CaseSensitive\Project");
        upper.nodes[ROOT].name = upper.root_path.display().to_string();
        let mut lower = upper.clone();
        lower.root_path = PathBuf::from(r"C:\CaseSensitive\project");
        lower.nodes[ROOT].name = lower.root_path.display().to_string();
        let taken = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 60);
        prepare(&upper, taken, true).save(&base, u64::MAX).unwrap();
        prepare(&lower, taken, true).save(&base, u64::MAX).unwrap();
        assert_ne!(key(&upper.root_path), key(&lower.root_path));
        for tree in [&upper, &lower] {
            let entries = covering(&base, &tree.root_path);
            assert_eq!(entries.len(), 1);
            assert_eq!(load(&entries[0]).unwrap().root_path, tree.root_path);
        }
        assert!(project(&upper, &lower).iter().all(|bytes| *bytes == 0));
        assert!(find_path(&upper, &upper.root_path.join("A.bin")).is_none(), "descendant names also preserve case");
        let legacy = base.join(folded_key(&upper.root_path));
        fs::create_dir(&legacy).unwrap();
        fs::write(legacy.join("root.txt"), upper.root_path.display().to_string()).unwrap();
        let legacy_file = legacy.join(format!("{}.full.dtsn", secs(taken)));
        snapshot::write(&lower, taken, 3, &mut fs::File::create(&legacy_file).unwrap()).unwrap();
        let entry = list(&base).into_iter().find(|entry| entry.file == legacy_file).unwrap();
        assert!(load(&entry).is_err(), "a legacy folded bucket cannot relabel a case-distinct snapshot");
        let file = Tree { volumes: Vec::new(), root_path: r"C:\Files\one.bin".into(), nodes: vec![sprawl_core::Node { name: r"C:\Files\one.bin".into(), size: 40, allocated: 4096, files: 1, ..Default::default() }], errors: 0, method: sprawl_core::ScanMethod::Walk };
        prepare(&file, taken, false).save(&base, u64::MAX).unwrap();
        let entry = covering(&base, &file.root_path).pop().unwrap();
        let back = load(&entry).unwrap();
        assert_eq!(back.nodes.len(), 1);
        assert!(!back.nodes[ROOT].is_dir);
        assert_eq!(project(&file, &back), vec![40]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_buckets_load_only_their_recorded_root() {
        let (dir, base, tree, _cleanup) = fixture("legacy");
        let bucket = base.join(legacy_key(&tree.root_path));
        fs::create_dir_all(&bucket).unwrap();
        fs::write(bucket.join("root.txt"), tree.root_path.display().to_string()).unwrap();
        let taken = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 60);
        let path = bucket.join(format!("{}.full.dtsn", secs(taken)));
        snapshot::write(&tree, taken, 3, &mut fs::File::create(&path).unwrap()).unwrap();
        assert!(load(&list(&base).pop().unwrap()).is_ok());
        let mut wrong = tree.clone();
        wrong.root_path = dir.join("another-root");
        snapshot::write(&wrong, taken, 3, &mut fs::File::create(&path).unwrap()).unwrap();
        assert!(load(&list(&base).pop().unwrap()).is_err(), "root.txt cannot relabel a different snapshot");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn redirected_buckets_and_base_never_escape_history() {
        let (dir, base, tree, _cleanup) = fixture("junction");
        let taken = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 60);
        prepare(&tree, taken, false).save(&base, u64::MAX).unwrap();
        let entry = list(&base).pop().unwrap();
        let original = entry.file.parent().unwrap();
        let outside = dir.join("outside-bucket");
        fs::rename(original, &outside).unwrap();
        let junction = |at: &Path, to: &Path| std::process::Command::new(crate::clean::system_dir().unwrap().join("cmd.exe"))
            .args(["/C", "mklink", "/J"]).arg(at).arg(to).output().unwrap().status.success();
        assert!(junction(original, &outside));
        assert!(list(&base).is_empty() && last_scans(&base).is_empty());
        assert!(load(&entry).is_err() && remove_entry(&entry).is_err());
        assert!(prepare(&tree, taken, false).save(&base, u64::MAX).is_err());
        prune(&base, 0, SystemTime::now()).unwrap();
        assert!(outside.join(entry.file.file_name().unwrap()).exists());
        fs::remove_dir(original).unwrap();
        let moved = dir.join("outside-base");
        fs::rename(&base, &moved).unwrap();
        assert!(junction(&base, &moved));
        assert!(list(&base).is_empty());
        assert!(prepare(&tree, taken, false).save(&base.join("must-not-create"), u64::MAX).is_err());
        assert!(!moved.join("must-not-create").exists());
        fs::remove_dir(&base).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_writes_only_remove_their_own_temporary_handle() {
        let (dir, base, _, _cleanup) = fixture("write-failure");
        let held = ensure_dir(&base).unwrap();
        fs::write(base.join("existing"), b"keep").unwrap();
        assert!(write_atomic(&base, "existing", false, |file| file.write_all(b"replacement")).is_err());
        assert_eq!(fs::read(base.join("existing")).unwrap(), b"keep");
        let moved = base.join("moved.tmp");
        let mut occupied = None;
        let result = write_atomic(&base, "never-published", false, |file| {
            file.write_all(b"partial output")?;
            let tmp = fs::read_dir(&base)?.filter_map(Result::ok).map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "tmp")).unwrap();
            fs::rename(&tmp, &moved)?;
            fs::write(&tmp, b"unrelated arrival")?;
            occupied = Some(tmp);
            Err(io::Error::other("simulated write failure"))
        });
        assert!(result.is_err());
        assert!(!moved.exists() && !base.join("never-published").exists());
        assert_eq!(fs::read(occupied.unwrap()).unwrap(), b"unrelated arrival");
        drop(held);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cancelled_history_write_cannot_replace_an_existing_result() {
        let (dir, base, _, _cleanup) = fixture("write-cancel");
        let held = ensure_dir(&base).unwrap();
        fs::write(base.join("existing"), b"keep").unwrap();
        let cancelled = std::cell::Cell::new(false);
        let check = || {
            if cancelled.get() { Err(io::ErrorKind::Interrupted.into()) } else { Ok(()) }
        };
        let result = write_atomic_until(&base, "existing", true, &check, |file| {
            file.write_all(b"late result")?;
            cancelled.set(true);
            Ok(())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert_eq!(fs::read(base.join("existing")).unwrap(), b"keep");
        assert!(!fs::read_dir(&base).unwrap().any(|e| e.unwrap().path().extension().is_some_and(|ext| ext == "tmp")));
        drop(held);
        fs::remove_dir_all(dir).unwrap();
    }

    fn e(root: &str, days_ago: u64, full: bool, bytes: u64, now: SystemTime) -> Entry {
        let t = now - Duration::from_secs(days_ago * DAY);
        Entry { root: root.into(), taken: t, file: PathBuf::from(format!("{root}-{days_ago}-{full}")), full, delta: false, bytes, delta_base: None, base: PathBuf::new(), identity: Identity::Legacy(0, 0), modified: None }
    }

    #[test]
    fn keys() {
        assert_eq!(legacy_key(Path::new(r"C:\")), "C");
        assert_eq!(legacy_key(Path::new(r"C:\Program Files")), "C~Program Files");
        assert_ne!(key(Path::new(r"C:\a~b")), key(Path::new(r"C:\a\b")));
        assert_eq!(key(Path::new(r"C:\Program Files\")), key(Path::new(r"c:/Program Files")));
        assert_ne!(key(Path::new(r"C:\Program Files")), key(Path::new(r"C:\program files")));
        assert_eq!(key(Path::new(r"\\?\C:\Program Files")), key(Path::new(r"C:\Program Files")));
    }

    #[test]
    fn retention() {
        let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let mut v = Vec::new();
        for d in 0..400 {
            v.push(e("C", d, false, 5, now));
        }
        for d in 0..6 {
            v.push(e("C", d, true, 27, now));
        }
        let kill = plan(&v, u64::MAX, now).remove;
        let left: Vec<&Entry> = v.iter().filter(|x| !kill.contains(&x.file)).collect();
        assert_eq!(left.iter().filter(|x| x.full).count(), 3);
        assert!(left.iter().filter(|x| x.full).all(|x| x.taken >= now - Duration::from_secs(2 * DAY)));
        let fo = left.iter().filter(|x| !x.full).count();
        // 31 daily + about 22 weekly + about 7 monthly
        assert!((55..=65).contains(&fo), "{fo}");
        // a tight cap removes the oldest but keeps the newest
        let kill = plan(&v, 100, now).remove;
        let left: Vec<&Entry> = v.iter().filter(|x| !kill.contains(&x.file)).collect();
        // the newest is a full and a folders-only snapshot from the same second: the full one
        // is the one protected
        assert!(left.iter().any(|x| x.full && x.taken == now));
        assert!(left.iter().map(|x| x.bytes).sum::<u64>() <= 100);
        // Under the cap's pressure a tie keeps just one snapshot per root, and it is the full one.
        let tie = vec![e("C", 0, false, 50, now), e("C", 0, true, 80, now), e("D", 0, true, 80, now), e("D", 0, false, 50, now)];
        let kill = plan(&tie, 160, now).remove;
        let left: Vec<&Entry> = tie.iter().filter(|x| !kill.contains(&x.file)).collect();
        assert_eq!(left.len(), 2, "{left:?}");
        assert!(left.iter().all(|x| x.full));
        // the cap can stay exceeded when one snapshot per root is already over it
        let kill = plan(&tie, 100, now).remove;
        assert_eq!(tie.iter().filter(|x| !kill.contains(&x.file)).count(), 2);
        // Full snapshots count toward the cap too: many roots with three each must not stay over it.
        let mut many = Vec::new();
        for r in ["C", "D", "E", "F"] {
            for d in 1..=3 { many.push(e(r, d, true, 30, now)); }
        }
        let kill = plan(&many, 200, now).remove;
        let left: Vec<&Entry> = many.iter().filter(|x| !kill.contains(&x.file)).collect();
        assert!(left.iter().map(|x| x.bytes).sum::<u64>() <= 200, "full snapshots are thinned for the cap");
        for r in ["C", "D", "E", "F"] {
            assert!(left.iter().any(|x| x.root == Path::new(r) && x.taken == now - Duration::from_secs(DAY)), "each root keeps its newest");
        }
    }

    #[test]
    fn save_list_project() {
        let (base, _cleanup) = crate::fixtures::dir("dt-hist");
        let (data, _cleanup) = crate::fixtures::dir("dt-hist-data");
        fs::create_dir_all(data.join("sub")).unwrap();
        fs::write(data.join("sub").join("a.bin"), vec![1u8; 1000]).unwrap();
        fs::write(data.join("b.bin"), vec![1u8; 300]).unwrap();
        let old = sprawl_core::scan(&data, |_| {}).unwrap();
        // recent, so retention keeps both
        let t0 = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 3600);
        prepare(&old, t0, false).save(&base, u64::MAX).unwrap();

        fs::write(data.join("sub").join("a.bin"), vec![1u8; 4000]).unwrap();
        fs::write(data.join("new.bin"), vec![1u8; 50]).unwrap();
        let cur = sprawl_core::scan(&data, |_| {}).unwrap();
        prepare(&cur, t0 + Duration::from_secs(60), true).save(&base, u64::MAX).unwrap();

        let all = covering(&base, &data);
        assert_eq!(all.len(), 2);
        assert!(!all[0].full && all[1].full);
        let first = load(&all[0]).unwrap();
        let w = project(&cur, &first);
        let find = |t: &Tree, name: &str| t.nodes.iter().position(|n| n.name == name).unwrap();
        assert_eq!(w[find(&cur, "sub")], 1000);
        // b.bin and new.bin share the folder's old 300 bytes of direct files by size now
        assert_eq!(w[find(&cur, "b.bin")] + w[find(&cur, "new.bin")], 300);
        assert_eq!(w[ROOT], 1300);
        // a subfolder scan finds its part in the snapshot of the parent
        let sub = sprawl_core::scan(&data.join("sub"), |_| {}).unwrap();
        assert_eq!(covering(&base, &data.join("sub")).len(), 2);
        assert_eq!(project(&sub, &first)[ROOT], 1000);
        // Settings' count: a snapshot open elsewhere with no sharing is still counted (the
        // lenient listing leaves it out)
        let listed = list(&base);
        let (n, bytes, busy) = stored(&base).unwrap();
        assert_eq!((n, busy), (listed.len(), 0));
        assert_eq!(bytes, listed.iter().map(|e| e.bytes).sum::<u64>());
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&all[1].file).unwrap();
        assert_eq!(list(&base).len(), listed.len() - 1, "the lenient listing skips it");
        let (n2, bytes2, busy2) = stored(&base).unwrap();
        assert_eq!((n2, busy2), (listed.len(), 1));
        assert_eq!(bytes2, bytes);
        drop(held);
        assert_eq!(stored(&std::env::temp_dir().join("dt-hist-none-at-all")).unwrap(), (0, 0, 0));
        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&data);
    }

    // ------------------------------------------------------------ deltas

    /// A synthetic tree: `root` with one folder per entry, each holding its (name, size) files.
    fn build(root: &str, folders: &[(&str, &[(&str, u64)])]) -> Tree {
        let mut nodes = vec![sprawl_core::Node { name: root.into(), is_dir: true, ..Default::default() }];
        for (folder, files) in folders {
            let d = nodes.len();
            nodes.push(sprawl_core::Node { name: (*folder).into(), is_dir: true, parent: Some(0), ..Default::default() });
            nodes[0].children.push(d);
            for (name, size) in *files {
                let f = nodes.len();
                nodes.push(sprawl_core::Node { name: (*name).into(), size: *size, allocated: size.div_ceil(4096) * 4096, files: 1, parent: Some(d), modified: Some(UNIX_EPOCH + Duration::from_secs(1_700_000_000 + *size)), ..Default::default() });
                nodes[d].children.push(f);
            }
        }
        let mut t = Tree { volumes: Vec::new(), root_path: root.into(), nodes, errors: 0, method: sprawl_core::ScanMethod::Walk };
        t.compute_totals();
        t
    }

    pub(super) fn assert_same(a: &Tree, b: &Tree) {
        assert_eq!(a.root_path, b.root_path);
        assert_eq!(a.nodes.len(), b.nodes.len());
        for i in 0..a.nodes.len() {
            let at = a.path_of(i);
            assert_eq!(at, b.path_of(i), "node {i}");
            assert_eq!(a.nodes[i].is_dir, b.nodes[i].is_dir, "{}", at.display());
            assert_eq!(a.nodes[i].size, b.nodes[i].size, "{}", at.display());
            assert_eq!(a.nodes[i].allocated, b.nodes[i].allocated, "{}", at.display());
            assert_eq!(a.nodes[i].files, b.nodes[i].files, "{}", at.display());
            assert_eq!(a.nodes[i].folders, b.nodes[i].folders, "{}", at.display());
            assert_eq!(a.nodes[i].modified, b.nodes[i].modified, "{}", at.display());
            assert_eq!(a.nodes[i].attributes, b.nodes[i].attributes, "{}", at.display());
            assert_eq!(a.nodes[i].children, b.nodes[i].children, "{}", at.display());
        }
    }

    /// The tree of the i-th round: adds a folder, drops one, renames one, changes sizes.
    pub(super) fn round(root: &str, i: u64) -> Tree {
        let mut folders: Vec<(String, Vec<(String, u64)>)> =
            (0..300).map(|f| (format!("folder{f}"), vec![("a".into(), 10 + f), ("b".into(), 20 + f)])).collect();
        for k in 0..3usize {
            folders[(k * 97 + i as usize * 13) % 300].1[0].1 += 1 + i;
        }
        match i % 5 {
            0 => folders.push((format!("new{i}"), vec![("f".into(), 40)])),
            1 => { folders.remove(7); }
            2 => folders[9].0 = format!("renamed{i}"),
            _ => {}
        }
        build_owned(root, &folders)
    }

    fn build_owned(root: &str, folders: &[(String, Vec<(String, u64)>)]) -> Tree {
        let files: Vec<(&str, Vec<(&str, u64)>)> = folders.iter().map(|(n, f)| (n.as_str(), f.iter().map(|(a, b)| (a.as_str(), *b)).collect())).collect();
        let view: Vec<(&str, &[(&str, u64)])> = files.iter().map(|(n, f)| (*n, f.as_slice())).collect();
        build(root, &view)
    }

    pub(super) fn scratch(tag: &str) -> (PathBuf, PathBuf, crate::fixtures::Cleanup) {
        let mut dir = std::env::temp_dir().join(format!("sprawl-history-{}-{tag}", std::process::id()));
        let cleanup = crate::fixtures::Cleanup::isolate(&mut dir);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let base = dir.join("history");
        (dir, base, cleanup)
    }

    fn same_second_pruning_fixture(tag: &str) -> (PathBuf, PathBuf, Vec<Entry>, PathBuf, u64, SystemTime, crate::fixtures::Cleanup) {
        let (dir, base, cleanup) = scratch(tag);
        let root = dir.join("data");
        let held = ensure_dir(&base.join(key(&root))).unwrap();
        fs::write(held.path.join("root.txt"), root.display().to_string()).unwrap();
        let now = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()));
        let taken = now - Duration::from_secs(60);
        let names = [
            format!("{}.a-base.fo.dtsn", secs(taken)),
            format!("{}.z-middle.df.dtsn", secs(taken)),
            format!("{}.b-tip.df.dtsn", secs(taken)),
            format!("{}.newest.fo.dtsn", secs(now)),
        ];
        // In listing order K, tip, middle: neither timestamp nor filename order is a
        // dependency order. All three old snapshots are selected together by the cap.
        let trees: Vec<_> = (0..4).map(|i| snapshot::folders_only(&build(
            &root.display().to_string(), &[("folder", &[("file", 1 + i)])],
        ))).collect();
        for i in 0..4 {
            let mut file = fs::File::create(held.path.join(&names[i])).unwrap();
            if matches!(i, 1 | 2) {
                let body = snapshot::encode_delta(&trees[i - 1], &trees[i], taken).unwrap();
                snapshot::write_delta_body(&body, &names[i - 1], 3, &mut file).unwrap();
            } else {
                let body = snapshot::encode_ordered(&trees[i], if i == 0 { taken } else { now });
                snapshot::write_body(&body, 3, &mut file).unwrap();
            }
        }
        let entries = list(&base);
        assert_eq!(entries.len(), 4);
        assert!(entries.iter().all(|e| load(e).is_ok()));
        let tip = held.path.join(&names[2]);
        assert_eq!(entries[1].file, tip);
        let cap = entries[3].bytes;
        (dir, base, entries, tip, cap, now, cleanup)
    }

    #[test]
    fn pruning_interrupted_after_one_deletion_leaves_a_valid_chain_and_can_resume() {
        let (dir, base, entries, tip, cap, now, _cleanup) = same_second_pruning_fixture("prune-interrupted");
        let plan = plan_checked(&entries, cap, now, 3, &|| Ok(())).unwrap();
        assert_eq!(plan.remove.len(), 3);
        let stopped = std::cell::Cell::new(false);
        let check = || if stopped.get() { Err(io::ErrorKind::Interrupted.into()) } else { Ok(()) };
        let result = apply_with(&entries, &plan, &check, promote, |e, check| {
            remove_entry_checked(e, check)?;
            assert_eq!(e.file, tip, "the tip is the only safe first deletion");
            stopped.set(true);
            Ok(())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        let rest = list(&base);
        assert_eq!(rest.len(), 3);
        assert!(rest.iter().any(|e| e.delta));
        assert!(rest.iter().filter(|e| e.delta).all(|e| load(e).is_ok()));
        prune(&base, cap, now).unwrap();
        assert_eq!(list(&base), vec![entries[3].clone()], "the next pass still enforces the cap");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_dependent_blocked_by_windows_sharing_keeps_its_bases() {
        use std::os::windows::fs::OpenOptionsExt;
        let (dir, base, entries, tip, cap, now, _cleanup) = same_second_pruning_fixture("prune-sharing");
        let share = fs::OpenOptions::new().read(true).share_mode(1 | 2).open(&tip).unwrap();
        assert_eq!(remove_entry(&entries[1]).unwrap_err().raw_os_error(), Some(32)); // ERROR_SHARING_VIOLATION
        prune(&base, cap, now).unwrap();
        assert_eq!(list(&base), entries, "the blocked tip and both its bases stay");
        drop(share);

        // This time the ordinary listing can't even see the tip. In particular, its
        // absence must not make the keyframe and middle look disposable.
        let no_read = fs::OpenOptions::new().read(true).share_mode(0).open(&tip).unwrap();
        assert_eq!(list(&base).len(), entries.len() - 1);
        prune(&base, cap, now).unwrap();
        assert!(entries.iter().all(|e| e.file.is_file()));
        assert_eq!(clear(&base).unwrap(), (0, 4), "all four remain when a dependent cannot be identified");
        drop(no_read);
        assert!(list(&base).iter().filter(|e| e.delta).all(|e| load(e).is_ok()));
        prune(&base, cap, now).unwrap();
        assert_eq!(list(&base), vec![entries[3].clone()]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clear_reports_a_blocked_delta_and_the_bases_it_keeps() {
        let (dir, base, entries, tip, _, _, _cleanup) = same_second_pruning_fixture("clear-sharing");
        let open = fs::OpenOptions::new().read(true).share_mode(1 | 2).open(tip).unwrap();
        assert_eq!(clear(&base).unwrap(), (1, 3), "the unrelated keyframe can go, but the chain must stay");
        drop(open);
        let kept = list(&base);
        assert_eq!(kept, entries[..3]);
        assert!(kept.iter().all(|e| load(e).is_ok()));
        assert_eq!(clear(&base).unwrap(), (3, 0));
        assert!(list(&base).is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    /// Review P2-3: a delta whose base is already gone (stranded by a Sprawl before 1.0.11) or
    /// whose header is damaged used to stop every trimming pass and every Clear History, for
    /// good. In a complete listing it is a leaf nothing readable hangs from: trimming removes
    /// it and goes on to enforce the cap, and Clear clears everything.
    #[test]
    fn a_stranded_or_damaged_delta_no_longer_switches_trimming_and_clear_off() {
        for damage in ["base lost", "header damaged", "header cut short"] {
            let (dir, base, entries, tip, cap, now, _cleanup) = same_second_pruning_fixture(&format!("stranded-{}", damage.len()));
            let middle = entries.iter().find(|e| e.delta && e.file != tip).unwrap().file.clone();
            match damage {
                "base lost" => fs::remove_file(&middle).unwrap(),
                "header damaged" => fs::write(&middle, b"not a snapshot at all").unwrap(),
                _ => fs::write(&middle, &fs::read(&middle).unwrap()[..6]).unwrap(),
            }
            let left = if damage == "base lost" { 3 } else { 4 };
            assert_eq!(stored(&base).unwrap().0, left);
            assert!(covering(&base, &entries[0].root).iter().all(|e| e.file != tip), "{damage}: the slider never offers it");
            // the cap is enforced again: the unreadable deltas go, then the old keyframe
            prune(&base, cap, now).unwrap();
            assert_eq!(list(&base), vec![entries[3].clone()], "{damage}");
            assert_eq!(clear(&base).unwrap(), (1, 0), "{damage}");
            fs::remove_dir_all(dir).unwrap();

            let (dir, base, entries, tip, _, _, _cleanup) = same_second_pruning_fixture(&format!("stranded-clear-{}", damage.len()));
            let middle = entries.iter().find(|e| e.delta && e.file != tip).unwrap().file.clone();
            match damage {
                "base lost" => fs::remove_file(&middle).unwrap(),
                "header damaged" => fs::write(&middle, b"not a snapshot at all").unwrap(),
                _ => fs::write(&middle, &fs::read(&middle).unwrap()[..6]).unwrap(),
            }
            assert_eq!(clear(&base).unwrap(), (left, 0), "{damage}: Clear History clears");
            assert_eq!(stored(&base).unwrap(), (0, 0, 0));
            fs::remove_dir_all(dir).unwrap();
        }
    }

    /// Review round 2, R2-2: a delta in a snapshot format this Sprawl doesn't know (written by
    /// a newer one) is not damage. Nothing is trimmed or cleared on its account, and it stays.
    #[test]
    fn a_snapshot_of_a_newer_format_is_never_deleted() {
        let (dir, base, entries, tip, cap, now, _cleanup) = same_second_pruning_fixture("newer-format");
        let middle = entries.iter().find(|e| e.delta && e.file != tip).unwrap().file.clone();
        let mut newer = b"DTSN".to_vec();
        newer.extend_from_slice(&99u32.to_le_bytes());
        newer.extend_from_slice(b"a body only a later Sprawl can read");
        fs::write(&middle, &newer).unwrap();
        let err = kind(&mut fs::File::open(&middle).unwrap()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Unsupported, "{err}");
        prune(&base, cap, now).unwrap();
        assert!(entries.iter().all(|e| e.file.is_file()), "the pass stops: nothing is trimmed");
        assert_eq!(fs::read(&middle).unwrap(), newer);
        assert_eq!(clear(&base).unwrap(), (0, 4), "and Clear leaves all four, counted");
        assert_eq!(fs::read(&middle).unwrap(), newer);
        fs::remove_dir_all(dir).unwrap();
    }

    /// The other half of the same rule: a file that is only in use, or a chain that loops, is
    /// not "lost". Nothing is deleted on that account (the tests around this one hold the
    /// in-use cases; this is the plan's view).
    #[test]
    fn only_a_delta_with_no_base_at_all_is_lost() {
        let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let entries = [
            chain_entry("C", now, "keyframe", None, 100),
            chain_entry("C", now, "good", Some("keyframe"), 10),
            chain_entry("C", now, "orphan", Some("never-there"), 10),
            chain_entry("C", now, "on-orphan", Some("orphan"), 10),
            chain_entry("C", now, "headerless", None, 10),
        ];
        let mut entries = entries.to_vec();
        entries[4].delta = true;
        let bases = index_bases(&entries, &|| Ok(())).unwrap();
        let mut gone: Vec<&Path> = lost(&entries, &bases, &|| Ok(())).unwrap().into_iter().collect();
        gone.sort();
        assert_eq!(gone, [Path::new("headerless"), Path::new("on-orphan"), Path::new("orphan")]);
        let plan = plan_checked(&entries, u64::MAX, now, 3, &|| Ok(())).unwrap();
        let mut remove = plan.remove.clone();
        remove.sort();
        assert_eq!(remove, [PathBuf::from("headerless"), PathBuf::from("on-orphan"), PathBuf::from("orphan")], "the readable chain stays whole");
        assert!(plan.promote.is_empty());
        // a header that couldn't be read at all is an error, not a damaged file
        let (dir, _, _cleanup) = scratch("kind");
        let p = dir.join("x.df.dtsn");
        fs::write(&p, b"DT").unwrap();
        assert_eq!(kind(&mut fs::File::open(&p).unwrap()).unwrap(), (true, None), "cut short: damaged");
        let mut write_only = fs::OpenOptions::new().write(true).open(&p).unwrap();
        assert!(kind(&mut write_only).is_err(), "a read that failed says nothing about the file");
        fs::remove_dir_all(dir).unwrap();
    }

    /// Review P3-7: a save ended part way (its process killed) leaves `<nonce>.tmp` in the
    /// snapshot folder. A trimming pass removes the stale ones and nothing else.
    #[test]
    fn stale_staging_files_are_swept_when_history_is_trimmed() {
        let (dir, base, entries, _, _, now, _cleanup) = same_second_pruning_fixture("staging");
        let bucket = entries[0].file.parent().unwrap().to_path_buf();
        let aged = |name: &str, hours: u64| {
            let f = fs::File::create(bucket.join(name)).unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(hours * 3600)).unwrap();
            bucket.join(name)
        };
        let stale = aged("1a2b-0-17f3c0de9a.tmp", 49);
        let fresh = aged("1a2b-1-17f3c0de9b.tmp", 1);
        let mine = aged("notes.tmp", 49);
        let other = aged("1a2b-0-17f3c0de9a.txt", 49);
        assert!(staging_name("1a2b-0-17f3c0de9a.tmp") && !staging_name("notes.tmp") && !staging_name("1-2.tmp") && !staging_name("1-2-zz.tmp"));
        prune(&base, u64::MAX, now).unwrap();
        assert!(!stale.exists(), "a day old: no save still owns it");
        assert!(fresh.exists() && mine.exists() && other.exists(), "a save in progress, and files that aren't staging files");
        assert_eq!(list(&base), entries, "no snapshot was touched");
        fs::remove_dir_all(dir).unwrap();
    }

    /// Review P2-3, second part: a folder in History with no usable root.txt used to fail the
    /// listing, so nothing was trimmed anywhere and Clear History returned an error. Its files
    /// are counted and left alone; every other root is trimmed and cleared as usual.
    #[test]
    fn a_folder_without_its_root_does_not_stop_the_others() {
        let (dir, base, entries, _, cap, now, _cleanup) = same_second_pruning_fixture("stray-bucket");
        let stray = base.join("0123456789abcdef");
        fs::create_dir_all(&stray).unwrap();
        fs::write(stray.join(format!("{}.fo.dtsn", secs(now) - 5)), b"whose?").unwrap();
        fs::write(stray.join("notes.txt"), b"not a snapshot").unwrap();
        assert_eq!(stored(&base).unwrap().0, 5);
        assert_eq!(stored(&base).unwrap().2, 1, "counted as one that can't be read");
        prune(&base, cap, now).unwrap();
        assert_eq!(list(&base), vec![entries[3].clone()], "the cap holds for the roots History knows");
        let cleared = clear_report(&base).unwrap();
        assert_eq!((cleared.deleted, cleared.left), (1, 1), "the stray file is said, not deleted");
        assert_eq!(cleared.unknown, [(sprawl_core::local::directory(&stray).unwrap().path.clone(), 1)], "and its folder is named");
        assert_eq!(fs::read_dir(&stray).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_save_whose_selected_base_is_pruned_publishes_a_keyframe() {
        let (dir, base, _cleanup) = scratch("publish-after-prune");
        let root = dir.join("data").display().to_string();
        let t0 = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 180);
        let t1 = t0 + Duration::from_secs(60);
        let t2 = t1 + Duration::from_secs(60);
        let older = round(&root, 0);
        prepare(&older, t0, false).save(&base, u64::MAX).unwrap();
        let original = list(&base).pop().unwrap();
        assert!(!original.delta);
        let earlier = prepare(&older, t1, false);
        let later = prepare(&build(&root, &[("unrelated", &[("file", 1)])]), t2, false);
        assert!(later.delta_for(std::slice::from_ref(&original), original.file.parent().unwrap()).is_none());
        let (selected, selection) = std::sync::mpsc::channel();
        let (resume, released) = std::sync::mpsc::channel();
        let base_for_worker = base.clone();
        let save = std::thread::spawn(move || {
            earlier.save_with(&base_for_worker, u64::MAX, KEEP_FULL, &|| Ok(()), &|| Ok(()), |e| {
                selected.send(e.file.clone()).unwrap();
                released.recv_timeout(Duration::from_secs(10)).unwrap();
            }, promote)
        });
        assert_eq!(selection.recv_timeout(Duration::from_secs(5)).unwrap(), original.file);
        later.save(&base, 0).unwrap();
        let remaining = list(&base);
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].taken, t2);
        assert!(!original.file.exists(), "the competing saver prunes the selected keyframe");
        resume.send(()).unwrap();
        save.join().unwrap().unwrap();
        let entries = list(&base);
        assert_eq!(entries.len(), 2);
        let resumed = &entries[0];
        assert_eq!(resumed.taken, t1);
        assert!(!resumed.delta && resumed.file.to_string_lossy().ends_with(".fo.dtsn"));
        let expected = snapshot::decode(&snapshot::encode_ordered(&snapshot::folders_only(&older), t1)).unwrap().0;
        assert_same(&load(resumed).unwrap(), &expected);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_blocked_promotion_error_formatter_does_not_hold_the_store_lock() {
        #[derive(Debug)]
        struct BlockingDiagnostic {
            reporting: std::sync::mpsc::Sender<()>,
            resume: Mutex<std::sync::mpsc::Receiver<()>>,
        }
        impl std::fmt::Display for BlockingDiagnostic {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.reporting.send(()).unwrap();
                self.resume.lock().unwrap().recv_timeout(Duration::from_secs(15)).unwrap();
                f.write_str("injected promotion failure")
            }
        }
        impl std::error::Error for BlockingDiagnostic {}
        let (dir, base, _cleanup) = scratch("promotion-diagnostic");
        let root = dir.join("data").display().to_string();
        let week = 7 * DAY;
        // Two points in the same retention week; the newer delta needs promotion.
        let t0 = UNIX_EPOCH + Duration::from_secs((secs(SystemTime::now()) / week - 6) * week + DAY);
        let t1 = t0 + Duration::from_secs(60);
        let tree = round(&root, 0);
        prepare(&tree, t0, false).save(&base, u64::MAX).unwrap();
        let (reporting, blocked) = std::sync::mpsc::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let (saved, completed) = std::sync::mpsc::channel();
        let saver_base = base.clone();
        let saver = std::thread::spawn(move || {
            let diagnostic = Mutex::new(Some(BlockingDiagnostic { reporting, resume: Mutex::new(resume) }));
            let report = prepare(&tree, t1, false).save_with(&saver_base, u64::MAX, KEEP_FULL, &|| Ok(()), &|| Ok(()), |_| {}, |e, _| {
                assert!(e.delta && e.taken == t1);
                Err(io::Error::other(diagnostic.lock().unwrap().take().unwrap()))
            }).unwrap();
            saved.send(()).unwrap();
            report.warning().expect("the completed save reports the failure")
        });
        completed.recv_timeout(Duration::from_secs(5)).unwrap();
        blocked.recv_timeout(Duration::from_secs(5)).unwrap();
        let kept = list(&base);
        assert_eq!(kept.len(), 2);
        assert!(kept[1].delta && kept.iter().all(|e| load(e).is_ok()));
        assert!(try_lock(&base).is_ok(), "the completed save already released the store");
        let other = dir.join("other");
        prepare(&round(&other.display().to_string(), 0), SystemTime::now(), false).save(&base, u64::MAX).unwrap();
        assert!(list(&base).iter().any(|e| e.root == other));
        release.send(()).unwrap();
        assert!(saver.join().unwrap().contains("injected promotion failure"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_chain_of_deltas_rebuilds_every_snapshot_and_keeps_a_keyframe_every_eight() {
        let (dir, base, _cleanup) = scratch("chain");
        let root = dir.join("data").display().to_string();
        let t0 = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 20 * 3600);
        let trees: Vec<Tree> = (0..12).map(|i| round(&root, i)).collect();
        for (i, tree) in trees.iter().enumerate() {
            prepare(tree, t0 + Duration::from_secs(60 * i as u64), false).save(&base, u64::MAX).unwrap();
        }
        let entries = list(&base);
        assert_eq!(entries.len(), 12);
        let deltas = entries.iter().filter(|e| e.delta).count();
        assert!(deltas >= 8, "most snapshots are deltas, {deltas} were not");
        let mut run = 0;
        for e in &entries {
            if e.delta {
                run += 1;
                assert!(run <= MAX_DELTAS, "a keyframe at least every eight snapshots");
            } else {
                run = 0;
            }
        }
        for (i, e) in entries.iter().enumerate() {
            let back = load(e).unwrap();
            let taken = t0 + Duration::from_secs(60 * i as u64);
            let (whole, meta) = snapshot::decode(&snapshot::encode_ordered(&snapshot::folders_only(&trees[i]), taken)).unwrap();
            assert_eq!(meta.taken, taken);
            assert_same(&back, &whole);
            assert_eq!(e.taken, taken, "whole-second times");
        }
        // and the trees agree node for node in either direction (back to front too)
        for (i, e) in entries.iter().enumerate().rev() {
            assert_same(&load(e).unwrap(), &snapshot::decode(&snapshot::encode_ordered(&snapshot::folders_only(&trees[i]), e.taken)).unwrap().0);
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_delta_more_than_half_a_whole_one_is_written_as_a_keyframe() {
        let (dir, base, _cleanup) = scratch("half");
        let root = dir.join("data").display().to_string();
        let names: Vec<String> = (0..300).map(|i| format!("folder{i}")).collect();
        let renames: Vec<String> = (0..300).map(|i| format!("renamed-folder-{i}")).collect();
        let folders = |names: &[String]| -> Vec<(String, Vec<(&str, u64)>)> {
            names.iter().map(|n| (n.clone(), vec![("f", 500)])).collect()
        };
        let a = { let f = folders(&names); build(&root, &f.iter().map(|(n, s)| (n.as_str(), s.as_slice())).collect::<Vec<_>>()) };
        let b = { let f = folders(&renames); build(&root, &f.iter().map(|(n, s)| (n.as_str(), s.as_slice())).collect::<Vec<_>>()) };
        let t0 = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 3600);
        prepare(&a, t0, false).save(&base, u64::MAX).unwrap();
        prepare(&b, t0 + Duration::from_secs(60), false).save(&base, u64::MAX).unwrap();
        let entries = list(&base);
        assert_eq!(entries.len(), 2);
        assert!(!entries[1].delta, "every name changed: that is a keyframe");
        // the rule itself: this delta is over half a whole snapshot
        let delta = snapshot::encode_delta(&a, &b, t0).unwrap();
        let whole = snapshot::encode_ordered(&b, t0);
        assert!(delta.len() * 2 > whole.len(), "{} vs {}", delta.len(), whole.len());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_version_one_file_is_a_keyframe_a_delta_can_continue() {
        let (dir, base, _cleanup) = scratch("v1");
        let root = dir.join("data").display().to_string();
        let t0 = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 3600);
        let old = build(&root, &[("a", &[("x", 1)]), ("b", &[("y", 2)])]);
        // what 1.0.7 wrote: the magic, version 1 and the frame, no kind byte
        let held = ensure_dir(&base.join(key(&old.root_path))).unwrap();
        fs::write(held.path.join("root.txt"), old.root_path.display().to_string()).unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"DTSN");
        bytes.extend_from_slice(&1u32.to_le_bytes());
        {
            let mut z = zstd::stream::Encoder::new(&mut bytes, 3).unwrap();
            z.write_all(&snapshot::encode(&snapshot::folders_only(&old), t0)).unwrap();
            z.finish().unwrap();
        }
        fs::write(held.path.join(format!("{}.fo.dtsn", secs(t0))), bytes).unwrap();
        assert_eq!(load(&list(&base)[0]).unwrap().nodes[0].size, old.nodes[0].size);
        let next = build(&root, &[("a", &[("x", 9)]), ("b", &[("y", 2)])]);
        prepare(&next, t0 + Duration::from_secs(60), false).save(&base, u64::MAX).unwrap();
        let entries = list(&base);
        assert_eq!(entries.len(), 2);
        assert!(entries[1].delta, "the old file serves as the keyframe");
        let (whole, _) = snapshot::decode(&snapshot::encode_ordered(&snapshot::folders_only(&next), t0 + Duration::from_secs(60))).unwrap();
        assert_same(&load(&entries[1]).unwrap(), &whole);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_lost_or_damaged_file_hides_only_what_is_built_on_it() {
        let (dir, base, _cleanup) = scratch("lost");
        let root = dir.join("data").display().to_string();
        let t0 = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 20 * 3600);
        let trees: Vec<Tree> = (0..10).map(|i| round(&root, i)).collect();
        for (i, tree) in trees.iter().enumerate() {
            prepare(tree, t0 + Duration::from_secs(60 * i as u64), false).save(&base, u64::MAX).unwrap();
        }
        let all = list(&base);
        let middle: Vec<Entry> = all.iter().filter(|e| e.delta).cloned().collect();
        assert!(middle.len() >= 5);
        // one file lost from the middle of the chain
        fs::remove_file(&middle[1].file).unwrap();
        let visible = covering(&base, Path::new(&root));
        assert!(visible.len() < all.len(), "the snapshots built on it are not offered");
        assert!(!visible.iter().any(|e| e.file == middle[1].file));
        for e in &visible {
            assert!(load(e).is_ok(), "everything else still loads: {}", e.file.display());
        }
        // with the newest snapshot unreadable, the next save cannot build on it: a keyframe
        let last = all.last().unwrap().clone();
        let mut bytes = fs::read(&last.file).unwrap();
        bytes.truncate(bytes.len() - 8);
        fs::write(&last.file, &bytes).unwrap();
        prepare(&trees[0], t0 + Duration::from_secs(600), false).save(&base, u64::MAX).unwrap();
        let newest = list(&base).pop().unwrap();
        assert!(!newest.delta, "a gap in the chain is closed with a keyframe");
        assert!(load(&newest).is_ok());

        // damage inside a file rather than its loss: the reader refuses it, and the app drops
        // it and the deltas built on it from the slider (see `dependents`)
        let (dir2, base2, _cleanup) = scratch("damaged");
        for (i, tree) in trees.iter().enumerate() {
            prepare(tree, t0 + Duration::from_secs(60 * i as u64), false).save(&base2, u64::MAX).unwrap();
        }
        let all = list(&base2);
        let deltas: Vec<usize> = (0..all.len()).filter(|&i| all[i].delta).collect();
        let broken = deltas[1];
        let mut bytes = fs::read(&all[broken].file).unwrap();
        bytes.truncate(bytes.len() - 8);
        fs::write(&all[broken].file, &bytes).unwrap();
        // the entry's own listing still matches (same file), so the app reads it and is refused
        let e = list(&base2).into_iter().find(|e| e.file == all[broken].file).unwrap();
        assert!(load(&e).is_err());
        let doomed = dependents(&all, broken);
        assert!(doomed.contains(&broken) && doomed.len() > 1, "the deltas built on it go too: {doomed:?}");
        // with the newest snapshot unreadable, the next save cannot build on it: a keyframe
        let last = all.last().unwrap().clone();
        assert!(last.delta);
        let mut bytes = fs::read(&last.file).unwrap();
        bytes.truncate(bytes.len() - 8);
        fs::write(&last.file, &bytes).unwrap();
        let last_now = list(&base2).into_iter().find(|e| e.file == last.file).unwrap();
        assert!(load(&last_now).is_err());
        prepare(&trees[0], t0 + Duration::from_secs(600), false).save(&base2, u64::MAX).unwrap();
        let newest = list(&base2).pop().unwrap();
        assert!(!newest.delta, "the previous snapshot can't be read: a keyframe is written");
        assert!(load(&newest).is_ok());
        let _ = fs::remove_dir_all(dir);
        let _ = fs::remove_dir_all(dir2);
    }

    fn chain_entry(root: &str, at: SystemTime, name: &str, base: Option<&str>, bytes: u64) -> Entry {
        Entry { root: root.into(), taken: at, file: PathBuf::from(name), full: false, delta: base.is_some(), bytes, delta_base: base.map(PathBuf::from), base: PathBuf::new(), identity: Identity::Legacy(0, 0), modified: None }
    }

    #[test]
    fn cyclic_delta_chains_skip_planning_and_failed_promotion_pruning() {
        let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        for (name, base) in [("first", "first"), ("first", "second")] {
            let entries = [
                chain_entry("C", now, "keyframe", None, 100),
                chain_entry("C", now, name, Some(base), 100),
                chain_entry("C", now, "second", Some("first"), 100),
            ];
            let check = || Ok(());
            assert_eq!(plan_checked(&entries, 1, now, 3, &check).unwrap(), Plan::default());
            let forced = Plan { remove: vec!["keyframe".into()], promote: vec![name.into()] };
            let tried = std::cell::Cell::new(false);
            let (pruned, report) = apply_with(&entries, &forced, &check, |entry, _| {
                assert_eq!(entry.file, Path::new(name));
                tried.set(true);
                Err(io::Error::other("injected failed promotion"))
            }, |_, _| panic!("a corrupt chain must not delete anything")).unwrap();
            assert!(tried.get() && pruned.is_none(), "a corrupt chain must leave all snapshots alone");
            assert!(report.warning().unwrap().contains("injected failed promotion"));
            let long = Path::new("C:\\Users\\someone\\AppData\\Local\\Sprawl\\snapshots\\v3-0123\\1800000000.18d04-0-18f010886314120c.full.dtsn");
            let report = RetentionReport { promotion_failure: Some((long.to_path_buf(), io::Error::other("denied"))) };
            let said = report.warning().unwrap();
            assert!(said.contains("rewrite 1800000000.18d04-0-18f010886314120c.full.dtsn; the snapshots it is built on were kept (denied).") && !said.contains("AppData"), "{said}");
            assert!(report.log_line().unwrap().contains("AppData"));
        }
    }

    #[test]
    fn a_base_walk_checks_for_cancellation_and_limits_depth() {
        let now = UNIX_EPOCH;
        let mut entries = vec![chain_entry("C", now, "0", None, 1)];
        for i in 1..=MAX_CHAIN + 1 {
            entries.push(chain_entry("C", now, &i.to_string(), Some(&(i - 1).to_string()), 1));
        }
        let bases = index_bases(&entries, &|| Ok(())).unwrap();
        let last = entries.last().unwrap();
        let next = |e: &Entry| indexed_base(&bases, e);
        assert!(walk_bases(last, next, &|| Ok(())).unwrap().is_none());
        let checks = std::cell::Cell::new(0);
        let interrupted = walk_bases(last, next, &|| {
            checks.set(checks.get() + 1);
            if checks.get() == 3 { return Err(io::ErrorKind::Interrupted.into()); }
            Ok(())
        });
        assert_eq!(interrupted.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn the_cap_never_leaves_a_kept_delta_without_its_base() {
        let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let mut v = vec![
            chain_entry("C", now - Duration::from_secs(40), "k1", None, 10),
            chain_entry("C", now - Duration::from_secs(30), "d1", Some("k1"), 10),
            chain_entry("C", now - Duration::from_secs(2), "k2", None, 10),
            chain_entry("C", now - Duration::from_secs(1), "d2", Some("k2"), 10),
        ];
        v.sort_by_key(|e| e.taken);
        // all within 30 days, so the cap is what removes: the oldest chain goes whole, never a
        // keyframe while a delta built on it stays
        let young = now;
        let p = plan(&v, 35, young);
        let kept: Vec<&Entry> = v.iter().filter(|e| !p.remove.contains(&e.file)).collect();
        assert!(kept.iter().any(|e| e.file == Path::new("d2")), "a root's newest is never removed");
        // every kept snapshot still reads: it is whole, written whole first, or keeps its base
        for e in &kept {
            if !e.delta || p.promote.contains(&e.file) {
                continue;
            }
            let base = e.delta_base.as_ref().and_then(|d| d.file_name()).unwrap();
            assert!(kept.iter().any(|b| b.file.file_name() == Some(base)), "{} keeps its base", e.file.display());
        }
        assert!(p.promote.iter().all(|x| !p.remove.contains(x)), "nothing is rewritten and then removed");
        assert!(p.promote.is_empty(), "the cap takes a whole chain, it never rewrites one");
        assert!(kept.iter().all(|e| e.file != Path::new("k1") && e.file != Path::new("d1")), "the old chain went whole: {kept:?}");
        // the newest chain cannot shrink: its base is kept even when that alone is over the cap
        let tight = plan(&v, 5, young).remove;
        let kept: Vec<&Entry> = v.iter().filter(|e| !tight.contains(&e.file)).collect();
        assert!(kept.iter().any(|e| e.file == Path::new("k2")), "the newest delta's base stays");
        assert!(kept.iter().any(|e| e.file == Path::new("d2")));
    }

    #[test]
    fn a_subfolder_already_shown_by_a_fresh_scan_above_it_is_not_saved() {
        let (dir, base, _cleanup) = scratch("covered");
        let parent = dir.display().to_string();
        let sub = dir.join("data").display().to_string();
        let t0 = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 3600);
        prepare(&build(&parent, &[("data", &[("x", 1)])]), t0, false).save(&base, u64::MAX).unwrap();
        let count_sub = |base: &Path| list(base).iter().filter(|e| root_id(&e.root) == root_id(Path::new(&sub))).count();
        prepare(&build(&sub, &[("x", &[("f", 1)])]), t0 + Duration::from_secs(60), false).save(&base, u64::MAX).unwrap();
        assert_eq!(count_sub(&base), 0, "the drive's snapshot already shows it");
        // a day later the drive's snapshot is old news: the folder's own history starts
        prepare(&build(&sub, &[("x", &[("f", 2)])]), t0 + Duration::from_secs(25 * 3600), false).save(&base, u64::MAX).unwrap();
        assert_eq!(count_sub(&base), 1);
        // ...and once it has a later point of its own, later scans are saved again
        prepare(&build(&sub, &[("x", &[("f", 3)])]), t0 + Duration::from_secs(26 * 3600), false).save(&base, u64::MAX).unwrap();
        assert_eq!(count_sub(&base), 2);
        let _ = fs::remove_dir_all(dir);
    }

    /// F7's number: a chain of ten snapshots against ten whole ones, on a synthetic tree of
    /// 50,000 folders-only nodes where about 1% changes between snapshots. Run with
    /// `--nocapture` to see the sizes.
    #[test]
    fn ten_snapshots_with_deltas_take_a_fraction_of_ten_whole_ones() {
        let (dir, base, _cleanup) = scratch("size");
        let root = dir.join("drive").display().to_string();
        let mut cur = big_tree(&root, 250, 100, 4);
        assert!(snapshot::folders_only(&cur).nodes.len() >= 50_000);
        let t0 = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 20 * 3600);
        let mut whole = 0u64;
        for i in 0..10 {
            let taken = t0 + Duration::from_secs(60 * i);
            prepare(&cur, taken, false).save(&base, u64::MAX).unwrap();
            // one whole snapshot of the same tree, for comparison
            let body = snapshot::encode_ordered(&snapshot::folders_only(&cur), taken);
            let mut file = Vec::new();
            snapshot::write_body(&body, 9, &mut file).unwrap();
            whole += file.len() as u64;
            if i < 9 {
                churn(&mut cur, i as usize);
            }
        }
        let entries = list(&base);
        let chain: u64 = entries.iter().map(|e| e.bytes).sum();
        let deltas: Vec<&Entry> = entries.iter().filter(|e| e.delta).collect();
        let average = deltas.iter().map(|e| e.bytes).sum::<u64>() / deltas.len().max(1) as u64;
        eprintln!(
            "history size: ten snapshots as a delta chain {chain} bytes ({} keyframes, {} deltas averaging {average} bytes), ten whole ones {whole} bytes ({:.1}x)",
            entries.len() - deltas.len(),
            deltas.len(),
            whole as f64 / chain as f64
        );
        assert!(chain * 3 < whole, "a day of scans is many times smaller: {chain} against {whole}");
        assert!(entries.iter().filter(|e| e.delta).count() >= 8);
        assert_same(&load(&entries[9]).unwrap(), &snapshot::decode(&snapshot::encode_ordered(&snapshot::folders_only(&cur), entries[9].taken)).unwrap().0);
        let _ = fs::remove_dir_all(dir);
    }

    /// The schema of F7's thinning: a month of daily snapshots stays a month of daily points,
    /// the older ones become one a week — and every file left on disk still reads as exactly
    /// the tree a whole snapshot of that day gives.
    #[test]
    fn thinning_still_thins_a_month_of_daily_snapshots_and_every_kept_one_loads() {
        let (dir, base, _cleanup) = scratch("thinning");
        let root = dir.join("data").display().to_string();
        let now = SystemTime::now();
        let today = secs(now);
        let mut day: HashMap<u64, u64> = HashMap::new();
        for i in 0..40u64 {
            // midday, so no snapshot sits on the 30-day line while the test runs
            let taken = UNIX_EPOCH + Duration::from_secs(today - (39 - i) * DAY + 12 * 3600);
            day.insert(secs(taken), i);
            // saved as the app does, so the saves' own pruning thins as it goes
            prepare(&round(&root, i), taken, false).save(&base, u64::MAX).unwrap();
        }
        prune(&base, u64::MAX, now).unwrap();
        let all = list(&base);
        // every snapshot left, on disk, is readable and is the tree of its own day
        for e in &all {
            let i = day[&secs(e.taken)];
            let (whole, _) = snapshot::decode(&snapshot::encode_ordered(&snapshot::folders_only(&round(&root, i)), e.taken)).unwrap();
            assert_same(&load(e).unwrap(), &whole);
        }
        // and none is hidden from the slider: no chain was broken by the thinning
        assert_eq!(covering(&base, Path::new(&root)).len(), all.len(), "no chain is broken");
        // older than 30 days: one per week, as before deltas — not the nine there were
        let old: Vec<&Entry> = all.iter().filter(|e| now.duration_since(e.taken).is_ok_and(|age| age.as_secs() > 30 * DAY)).collect();
        let mut weeks = HashSet::new();
        for e in &old {
            assert!(weeks.insert(secs(e.taken) / (7 * DAY)), "one snapshot per week");
        }
        assert!(!old.is_empty() && old.len() <= 3, "{} older than 30 days kept, of nine", old.len());
        assert!(all.len() >= 30, "the last 30 days are all kept: {}", all.len());
        // and the base that went was replaced by a rewrite, not by keeping everything
        let rewritten = all.iter().filter(|e| !e.delta && e.file.to_string_lossy().contains(".df.")).count();
        assert!(rewritten >= 1, "a delta written whole when its base was thinned");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn thinning_plans_a_rewrite_instead_of_keeping_every_base() {
        let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        // a keyframe and the delta after it, in one weekly bucket and both older than 30 days:
        // the bucket keeps the newer point, so the keyframe goes and the delta is written whole
        let week = secs(now) / (7 * DAY) - 9;
        let k = UNIX_EPOCH + Duration::from_secs(week * 7 * DAY + 10);
        let d = UNIX_EPOCH + Duration::from_secs(week * 7 * DAY + 20);
        let v = vec![
            chain_entry("C", k, "k", None, 100),
            chain_entry("C", d, "d", Some("k"), 10),
            chain_entry("C", now, "n", None, 100),
        ];
        let p = plan(&v, u64::MAX, now);
        assert_eq!(p.remove, vec![PathBuf::from("k")], "the old keyframe goes, as before deltas");
        assert_eq!(p.promote, vec![PathBuf::from("d")], "the delta built on it is written whole");
        // nothing to rewrite when the base stays
        let p = plan(&v, u64::MAX, UNIX_EPOCH + Duration::from_secs(secs(now) - 40 * DAY));
        assert!(p.remove.is_empty() && p.promote.is_empty(), "all within 30 days: all kept");
    }

    fn an_entry_named(name: &str) -> Entry {
        Entry { root: "C".into(), taken: UNIX_EPOCH, file: PathBuf::from(name), full: false, delta: false, bytes: 1, delta_base: None, base: PathBuf::new(), identity: Identity::Legacy(0, 0), modified: None }
    }

    fn tree_of(n: usize) -> Tree {
        let mut nodes = vec![sprawl_core::Node { name: "C".into(), is_dir: true, ..Default::default() }];
        for i in 1..n {
            nodes.push(sprawl_core::Node { name: format!("f{i}"), size: 1, files: 1, parent: Some(0), ..Default::default() });
            nodes[0].children.push(i);
        }
        let mut t = Tree { volumes: Vec::new(), root_path: "C".into(), nodes, errors: 0, method: sprawl_core::ScanMethod::Walk };
        t.compute_totals();
        t
    }

    /// A drive of ten million nodes is the same case as this one, smaller: over the budget, and
    /// still the one tree kept (the newest), so moving the slider does not rebuild it each time.
    #[test]
    fn the_cache_keeps_the_newest_tree_even_when_it_is_bigger_than_its_budget() {
        let mut c = Cache::default();
        c.insert(&an_entry_named("a"), &tree_of(100), 10);
        assert_eq!(c.kept.len(), 1, "a tree over the budget is still kept");
        // two trees fit the budget; a third pushes the oldest out, never the newest
        let mut c = Cache::default();
        c.insert(&an_entry_named("a"), &tree_of(40), 100);
        c.insert(&an_entry_named("b"), &tree_of(40), 100);
        assert_eq!(c.kept.len(), 2);
        c.insert(&an_entry_named("c"), &tree_of(40), 100);
        assert_eq!(c.kept.len(), 2, "at most about two trees' worth");
        assert!(c.kept.contains_key(Path::new("b")) && c.kept.contains_key(Path::new("c")));
        assert!(!c.kept.contains_key(Path::new("a")), "the oldest goes");
        assert!(c.nodes <= 100);
        // one big tree beside a small one: the big one stays alone
        let mut c = Cache::default();
        c.insert(&an_entry_named("small"), &tree_of(50), 100);
        c.insert(&an_entry_named("big"), &tree_of(300), 100);
        assert_eq!(c.kept.len(), 1);
        assert!(c.kept.contains_key(Path::new("big")));
        // the same file written again (a delta made whole) replaces what was kept of it
        let mut c = Cache::default();
        let mut e = an_entry_named("p");
        c.insert(&e, &tree_of(40), 100);
        e.bytes = 2;
        c.insert(&e, &tree_of(60), 100);
        assert_eq!(c.kept.len(), 1);
        assert_eq!(c.nodes, 60, "counted once, the newer one");
    }

    /// F7's worst case: the deepest snapshot of a chain (seven deltas, the most there is), read
    /// cold. Ignored because two million nodes take a while to build and measure. Run with
    ///
    ///     cargo test --release -p sprawl-advisor history::tests::the_worst_case_chain_rebuild -- --ignored --nocapture
    #[test]
    #[ignore]
    fn the_worst_case_chain_rebuild() {
        for (label, files) in [("50,000 nodes", 4usize), ("2,000,000 nodes", 79)] {
            let (dir, base, _cleanup) = scratch(&format!("cold-{files}"));
            let root = dir.join("drive").display().to_string();
            let mut tree = big_tree(&root, 250, 100, files);
            let t0 = UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - 20 * 3600);
            for i in 0..8u64 {
                if i > 0 {
                    churn(&mut tree, i as usize);
                }
                prepare(&tree, t0 + Duration::from_secs(60 * i), false).save(&base, u64::MAX).unwrap();
            }
            let nodes = snapshot::folders_only(&tree).nodes.len();
            let entries = list(&base);
            assert_eq!(entries.len(), 8);
            let last = &entries[7];
            assert!(last.delta, "seven deltas deep");
            let mut worst = 0.0f64;
            for _ in 0..3 {
                clear_cache();
                let t = std::time::Instant::now();
                let rebuilt = load(last).unwrap();
                worst = worst.max(t.elapsed().as_secs_f64());
                assert_eq!(rebuilt.nodes.len(), nodes);
                let _ = rebuilt;
            }
            let bytes: u64 = entries.iter().map(|e| e.bytes).sum();
            eprintln!("{label}: seven-delta chain rebuilt cold in {:.0} ms (chain {bytes} bytes)", worst * 1000.0);
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// `dirs` folders of `subs` folders of `files` files each: about 50,000 nodes folders-only.
    /// Names carry a spread-out tag, as real folder names do, so the whole snapshot's name
    /// table is the bulk of it (a synthetic tree of `d0`, `s0` would compress unrealistically).
    fn big_tree(root: &str, dirs: usize, subs: usize, files: usize) -> Tree {
        let mut nodes = vec![sprawl_core::Node { name: root.into(), is_dir: true, ..Default::default() }];
        for d in 0..dirs {
            let di = nodes.len();
            nodes.push(sprawl_core::Node { name: format!("d{d}-{}", tag(d as u64)), is_dir: true, parent: Some(0), ..Default::default() });
            nodes[0].children.push(di);
            for s in 0..subs {
                let si = nodes.len();
                nodes.push(sprawl_core::Node { name: format!("s{s}-{}", tag((d * 1000 + s) as u64)), is_dir: true, parent: Some(di), ..Default::default() });
                nodes[di].children.push(si);
                for f in 0..files {
                    let fi = nodes.len();
                    let size = 100 + (d * 31 + s * 7 + f * 13) as u64 % 900;
                    nodes.push(sprawl_core::Node { name: format!("f{f}"), size, allocated: size.div_ceil(4096) * 4096, files: 1, parent: Some(si), modified: Some(UNIX_EPOCH + Duration::from_secs(1_700_000_000 + f as u64)), ..Default::default() });
                    nodes[si].children.push(fi);
                }
            }
        }
        let mut t = Tree { volumes: Vec::new(), root_path: root.into(), nodes, errors: 0, method: sprawl_core::ScanMethod::Walk };
        t.compute_totals();
        t
    }

    fn tag(seed: u64) -> String {
        format!("{:08x}{:04x}", seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(17), (seed.wrapping_mul(0x85eb_ca6b) >> 40) as u16)
    }

    /// About 1% of the tree differs from the last snapshot: one file in fifty changed, and a
    /// folder in a few hundred renamed.
    fn churn(t: &mut Tree, round: usize) {
        let mut renamed = 0;
        for (i, n) in t.nodes.iter_mut().enumerate() {
            if !n.is_dir && i % 50 == 0 {
                n.size += 37;
                n.allocated = n.size.div_ceil(4096) * 4096;
                n.modified = Some(UNIX_EPOCH + Duration::from_secs(1_750_000_000 + round as u64));
            }
            if n.is_dir && n.parent.is_some() && n.parent != Some(0) && renamed < 10 && i % 20_000 == 0 {
                n.name = format!("moved-{round}-{i}");
                renamed += 1;
            }
        }
        t.compute_totals();
    }
}
