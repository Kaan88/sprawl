//! Registry privacy parts (F8, `docs/plans/future-features.md`): the short lists Explorer keeps
//! in this account's own registry, such as the Run box or the recent documents.
//!
//! They follow the privacy rules of [`crate::privacy`], and add what a registry write needs:
//! - **A fixed list, compiled in.** The parts are [`PARTS`]. No rule pack, community import,
//!   settings file or model can name a key: `cleaners::expand` refuses a privacy class at all,
//!   `RulePack::parse` keeps the `registry.` and `privacy.` prefixes for Sprawl, and the only
//!   code that makes an [`Action::Reg`] is this module. Every key is under HKCU and under
//!   `Software\Microsoft\Windows\CurrentVersion\Explorer`; never HKLM, never Prefetch,
//!   UserAssist, ShellBags or anything under Policies. A test checks the list against those
//!   names.
//! - **Values, never keys.** A part deletes the values of its key (and, for the two parts that
//!   keep one subkey per file type, the values of those subkeys too). The keys themselves stay.
//! - **Never through a link, and never by a re-checked path.** Every key is walked one segment
//!   at a time, opened relative to its parent's handle with `REG_OPTION_OPEN_LINK`, and every
//!   handle is kept: reads, the re-read before a delete, deletes and writes go through those
//!   handles, so a key swapped for a link between the check and the use cannot redirect them.
//!   A missing key is made relative to its checked parent, with `REG_OPTION_OPEN_LINK` in the
//!   create options when Windows accepts it, and any existing key is opened as a link if it
//!   became one. A link key (a `SymbolicLinkValue` of type `REG_LINK`) is held, never followed.
//! - **A backup before anything goes.** Every value that will be removed (name, type, exact
//!   bytes and the key it is in) is written first to a file in Sprawl's data folder, atomically
//!   ([`crate::write_local`]), and read back and compared. If that fails, nothing is deleted and
//!   the reason is returned. The last ten backups are kept, none younger than ten minutes; the
//!   backup just written is never pruned. Each backup's name and SHA-256 are also written to a
//!   small list ([`MANIFEST`]) so only files Sprawl itself wrote are listed or put back. That
//!   list catches accidents and corruption, not another program running as the same user.
//! - **Put back, into those keys only.** [`restore`] writes the removed values back with the
//!   same type and bytes, and refuses a backup that names any other key (or a subkey of one the
//!   part doesn't keep), or that is not in Sprawl's list with the hash it recorded. It writes
//!   only the values the clean-up removed, and only where the name is free now: a value
//!   written since with other data stays and is reported ([`Restored`]). In a key whose list
//!   order (`MRUList`, `MRUListEx`) was written since, nothing is written, and Put back says
//!   so (a value written there would be back but unseen, the new order not naming it).
//! - **Which values went, recorded in three states, where 1.0.16 can't erase it.** A backup's
//!   record goes into a file of its own ([`RECORDS`], versioned, keyed by the backup's name
//!   and hash), *pending*, before any value is deleted; once the deletes are done, which
//!   values went replaces that mark. [`MANIFEST`] stays exactly as 1.0.16 reads and writes it
//!   (1.0.16 writes the whole list back with only its own fields, so a record kept there would
//!   be lost). Put back of a backup still pending (Sprawl stopped, or the record couldn't be
//!   written) writes nothing and says why: it can't tell what the clean-up removed from what it
//!   never reached. A backup with no record at all is an older Sprawl's, a full snapshot of the
//!   part, and is named so before it is put back ([`BackupRecord`]); a backup this Sprawl wrote
//!   says so in the file itself, and is never taken for one. The lists are read and written
//!   under one lock, so two clean-ups finishing together keep both entries.
//! - **Put back is bound to what the user was shown.** The done row and Settings' question
//!   pass the record they counted; a record that is pending now, or covers more, writes
//!   nothing ([`GROWN_WORDS`]). Only the keys holding a value the clean-up removed are opened
//!   (or made).
//! - **The deletes and Put back's writes trust no second look.** A value is read again, then
//!   deleted by its name in a second call; Put back reads a name as free, then writes it in a
//!   second call. Windows has no compare-and-delete or compare-and-set for registry values, so
//!   a write to that name between the two calls would be deleted, or written over. The window
//!   is microseconds, and Explorer writes these keys only when the user runs, types or opens
//!   something. Accepted risk: the alternative is never removing or putting back anything.
//! - **Bound to a review, per run.** The port's clean-up carries the fingerprint its review
//!   showed on the registry work item ([`remove_reviewed`]): a part whose values differ now
//!   is held whole. [`remove`] (1.0.16's front end) is not bound.
//! - **Off unless the user turns privacy cleaners on**, never ticked for the user, never in a
//!   space total, at least amber, and plain words that promise nothing (as [`crate::privacy`]).
//! - **No disk space.** The parts remove no files: they are measured by how many values they
//!   would remove, never in bytes.
//!
//! One honesty note is part of every part: Explorer holds some of these lists in memory, so a
//! change may only show after signing out and back in ([`SIGN_OUT_NOTE`]).
//!
//! The registry calls are declared here rather than through windows-sys's
//! `Win32_System_Registry` feature, for the same reason as in [`crate::reg`]: one more feature
//! makes windows-sys's rustc command line too long for the cmd-based rustc wrapper.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::finding::{Action, Finding, Remedy, Risk, Source};

use crate::reg::HKCU;

// Declared here for the same reason as in `reg.rs` (see the module comment).
type HKEY = *mut core::ffi::c_void;

const KEY_READ: u32 = 0x20019;
const KEY_SET_VALUE: u32 = 0x0002;
/// Read a value and delete or write one.
const KEY_EDIT: u32 = KEY_READ | KEY_SET_VALUE;
#[cfg(test)]
const KEY_ALL_ACCESS: u32 = 0xF003F;
const REG_OPTION_NON_VOLATILE: u32 = 0;
/// Open a symbolic link key as the link itself, never its target.
const REG_OPTION_OPEN_LINK: u32 = 0x0008;
#[cfg(test)]
const REG_OPTION_CREATE_LINK: u32 = 0x0002;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_MORE_DATA: u32 = 234;
const ERROR_NO_MORE_ITEMS: u32 = 259;
const REG_OPENED_EXISTING_KEY: u32 = 2;
/// The largest value this module will back up. Registry MRU values are far smaller; a bigger
/// one means the key is not what the list says, and then nothing is removed.
const MAX_VALUE: usize = 64 << 10;
/// The largest backup file it will write or read back.
const MAX_BACKUP: u64 = 4 << 20;
/// How many backups are kept.
pub const KEEP_BACKUPS: usize = 10;
/// A backup is not pruned until it is this old (seconds), so a clock that went back cannot make
/// the newest backups go by themselves. A file stamped in the future is still pruned: it counts
/// as one of the ten by its stamp.
const MIN_AGE: u64 = 600;
/// The most keys a restore may make.
const MAX_CREATED: usize = 500;
/// The value Windows uses to store a symbolic link key's target.
const LINK_VALUE: &str = "SymbolicLinkValue";
const REG_LINK_KIND: u32 = 6;

/// The folder Sprawl keeps its own files in, for the backups.
pub const FOLDER: &str = "registry-backups";
const PREFIX: &str = "registry-backup-";
/// The list of backups Sprawl itself wrote, by name and SHA-256. Kept exactly as 1.0.16 reads
/// and writes it (`version` 1; each entry its name, hash, part and value count, nothing more):
/// 1.0.16 reads it into a struct with those fields only and writes the whole list back.
pub const MANIFEST: &str = "written.json";
/// Which values each new backup's clean-up removed, and whether that record is still pending,
/// keyed by the backup's name and SHA-256. A file of its own, versioned, that 1.0.16 never
/// opens, so a 1.0.16 clean-up rewriting [`MANIFEST`] can't erase a record.
pub const RECORDS: &str = "removals.json";

/// Said on every part: Explorer may not forget until the user signs out.
pub const SIGN_OUT_NOTE: &str = "Explorer keeps some of these lists in memory: the change may only show after you sign out and back in.";

/// The app that owns every part: Explorer's own lists.
pub const OWNER: &str = "Windows Explorer";

/// One fixed registry list. `key` is relative to HKCU; `subkeys` means the part also removes
/// the values of each immediate subkey (the per-file-type lists of the Open/Save dialogs and
/// the recent documents), never the subkeys themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegPart {
    /// The rule id, as `registry.explorer/runmru`.
    pub id: &'static str,
    pub title: &'static str,
    /// What the user loses, in plain words.
    pub cost: &'static str,
    /// What it is and what goes.
    pub why: &'static str,
    pub key: &'static str,
    pub subkeys: bool,
}

/// Every part, compiled in. In the order the user meets them.
pub const PARTS: &[RegPart] = &[
    RegPart {
        id: "registry.explorer/runmru",
        title: "Run box history",
        cost: "The Run box forgets the commands you typed.",
        why: "The Run box (Windows key + R) keeps what you typed in one list under this account's Explorer settings. Sprawl removes the list's values and leaves the key itself.",
        key: r"Software\Microsoft\Windows\CurrentVersion\Explorer\RunMRU",
        subkeys: false,
    },
    RegPart {
        id: "registry.explorer/typedpaths",
        title: "Typed paths in the address bar",
        cost: "Explorer's address bar forgets the paths you typed.",
        why: "When you type a folder path into Explorer's address bar, it keeps the path in a list under this account's Explorer settings. Sprawl removes the list's values and leaves the key itself.",
        key: r"Software\Microsoft\Windows\CurrentVersion\Explorer\TypedPaths",
        subkeys: false,
    },
    RegPart {
        id: "registry.explorer/wordwheel",
        title: "Explorer search box history",
        cost: "Explorer's search box forgets what you searched for.",
        why: "Explorer's search box keeps the words you searched for under this account's Explorer settings. Sprawl removes the list's values and leaves the key itself.",
        key: r"Software\Microsoft\Windows\CurrentVersion\Explorer\WordWheelQuery",
        subkeys: false,
    },
    RegPart {
        id: "registry.explorer/opensave",
        title: "Open and Save dialog recent files",
        cost: "Open and Save dialogs forget their list of recent files.",
        why: "When you open or save a file, Windows keeps the recent choices in a list with one subkey per file type. Sprawl removes the values in that key and in those subkeys, and leaves every key itself.",
        key: r"Software\Microsoft\Windows\CurrentVersion\Explorer\ComDlg32\OpenSavePidlMRU",
        subkeys: true,
    },
    RegPart {
        id: "registry.explorer/lastvisited",
        title: "Open and Save dialog recent folders",
        cost: "Open and Save dialogs forget the folders you used last.",
        why: "When you open or save a file, Windows remembers the folder you were in, in a list under this account's Explorer settings. Sprawl removes the list's values and leaves the key itself.",
        key: r"Software\Microsoft\Windows\CurrentVersion\Explorer\ComDlg32\LastVisitedPidlMRU",
        subkeys: false,
    },
    RegPart {
        id: "registry.explorer/recentdocs",
        title: "Recent documents",
        cost: "Explorer forgets your list of recent documents.",
        why: "Explorer's recent documents list keeps the documents you opened in a list with one subkey per file type. Sprawl removes the values in that key and in those subkeys, and leaves every key itself. The documents stay on disk.",
        key: r"Software\Microsoft\Windows\CurrentVersion\Explorer\RecentDocs",
        subkeys: true,
    },
];

/// The part whose rule id is `id`.
pub fn part(id: &str) -> Option<&'static RegPart> {
    PARTS.iter().find(|p| p.id == id)
}

/// A rule id that is a registry privacy part's.
pub fn is_id(id: &str) -> bool {
    part(id).is_some()
}

/// Where the backups live: `%LOCALAPPDATA%\Sprawl\registry-backups`, beside the clean-up log.
pub fn backup_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Sprawl").join(FOLDER))
}

/// How many values `id` would remove now.
pub fn count(id: &str) -> usize {
    part(id).map_or(0, |p| read_all(p, "").map_or(0, |v| v.len()))
}

/// How many values each part would remove now, by rule id (the ones with nothing are left out).
pub fn counts() -> std::collections::HashMap<String, usize> {
    counts_in("")
}

pub(crate) fn counts_in(root: &str) -> std::collections::HashMap<String, usize> {
    let mut out = std::collections::HashMap::new();
    for p in PARTS {
        if let Ok(values) = read_all(p, root) {
            if !values.is_empty() {
                out.insert(p.id.to_string(), values.len());
            }
        }
    }
    out
}

/// The registry parts that have something to remove now, as findings (not by the scan: a
/// registry value is not in the tree). Only with privacy cleaners on, as their caller decides.
pub fn find() -> Vec<Finding> {
    find_in("")
}

/// [`find`] with the fixed keys taken below `root` under HKCU (empty for this account's own
/// registry; a test key otherwise).
pub(crate) fn find_in(root: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    for p in PARTS {
        let Ok(values) = read_all(p, root) else { continue };
        if values.is_empty() {
            continue;
        }
        let n = values.len();
        let mut f = Finding {
            // not a file: this names the list, and keeps each part's tick apart
            path: PathBuf::from(format!(r"HKCU\{}", p.key)),
            owner: Some(OWNER.into()),
            bytes: 0,
            risk: Risk::Amber,
            remedy: Remedy::Delete,
            command: None,
            title: format!("{OWNER}: {}", p.title),
            evidence: vec![
                p.cost.to_string(),
                p.why.to_string(),
                format!("{n} {} would be removed. Each value is written to a backup first, and can be put back after the clean-up.", if n == 1 { "value" } else { "values" }),
                SIGN_OUT_NOTE.to_string(),
                crate::privacy::DELETED_NOTE.to_string(),
            ],
            confidence: 1.0,
            source: Source::Rule(p.id.into()),
            allow_protected: false,
            trusted: true,
            builtin: true,
            on_path: false,
            action: None,
            admin: false,
            carved: Vec::new(),
            gain: None,
            forced_from: None,
        };
        // the action was made here, so the command is none: `set_action` says the same
        f.set_action(Action::Reg { part: p.id.into() }, false);
        out.push(f);
    }
    out
}

/// What a registry clean-up did, for the done row's "Put back".
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub part: String,
    pub title: String,
    pub removed: usize,
    pub backup: PathBuf,
    /// The record of which values went, as the row shows it: Put back is bound to it
    /// ([`restore`]). Pending when the record couldn't be written: no Put back is offered.
    pub record: BackupRecord,
}

impl Done {
    /// Whether the done row offers Put back: only when the record of which values went was
    /// written (a pending one is never put back).
    pub fn put_back_offered(&self) -> bool {
        matches!(self.record, BackupRecord::Removed(_))
    }
}

/// One backup Sprawl wrote, as Settings lists it (from its list, never by reading the file).
#[derive(Clone, Debug, PartialEq)]
pub struct BackupInfo {
    pub path: PathBuf,
    pub part: String,
    /// The part's title.
    pub title: String,
    /// When it was written, from the file name's ten digits (seconds since 1970).
    pub when: u64,
    /// How many values the backup holds (all the part had when it was written).
    pub values: usize,
    /// Which of them the clean-up removed, as Sprawl's list records it.
    pub record: BackupRecord,
}

/// A backup's record of which values its clean-up removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackupRecord {
    /// These, by their places in the backup: Put back writes only them.
    Removed(Vec<usize>),
    /// The record never completed (Sprawl stopped during the clean-up, or the record couldn't
    /// be written): which values went is unknown, and Put back writes nothing.
    Pending,
    /// No record: an older Sprawl's backup, a full snapshot of the part as it was. Put back
    /// counts every value in it (still only where the name is free now).
    Snapshot,
}

/// Why a backup is never put back: its record never completed.
pub const PENDING_WORDS: &str = "Sprawl's record of which values this clean-up removed was never completed (it stopped, or the record couldn't be written), so it can't tell them from values it never reached. Nothing was put back.";

/// Why a Put back wrote nothing: its record now covers more than the one it was offered with.
pub const GROWN_WORDS: &str = "Sprawl's record of this backup now covers more values than the Put back you were offered, so nothing was put back.";

/// Which of a backup's values a Put back may write: the record as it is now, only when it is the
/// one the user was shown (`shown`) or narrower. None: every value (an older Sprawl's full
/// snapshot, shown as one). A pending record, or one that grew, writes nothing.
fn bound_record(now: BackupRecord, shown: &BackupRecord) -> Result<Option<Vec<usize>>, String> {
    match (now, shown) {
        (BackupRecord::Pending, _) | (_, BackupRecord::Pending) => Err(PENDING_WORDS.into()),
        (BackupRecord::Removed(now), BackupRecord::Removed(shown)) if now.iter().all(|i| shown.contains(i)) => Ok(Some(now)),
        (BackupRecord::Removed(now), BackupRecord::Snapshot) => Ok(Some(now)),
        (BackupRecord::Snapshot, BackupRecord::Snapshot) => Ok(None),
        _ => Err(GROWN_WORDS.into()),
    }
}

/// What Settings' list says of `b`'s values: how many its clean-up removed; an older Sprawl's
/// full snapshot named so; a record that never completed.
pub fn backup_label(b: &BackupInfo) -> String {
    let n = |k: usize| if k == 1 { "1 value".to_string() } else { format!("{k} values") };
    match &b.record {
        BackupRecord::Removed(went) => n(went.len()),
        BackupRecord::Snapshot => format!("{} (full snapshot)", n(b.values)),
        BackupRecord::Pending => "record incomplete".to_string(),
    }
}

/// Whether Settings offers Put back for `b`: never while its record is pending (or missing,
/// for a backup this Sprawl wrote).
pub fn put_back_offered(b: &BackupInfo) -> bool {
    b.record != BackupRecord::Pending
}

/// Settings' question before a Put back of `b`, or why it is not offered: the count is of the
/// values its clean-up removed; an older Sprawl's backup is named as a full snapshot.
pub fn put_back_question(b: &BackupInfo) -> Result<String, String> {
    let n = |k: usize| if k == 1 { "1 value".to_string() } else { format!("{k} values") };
    match &b.record {
        BackupRecord::Removed(went) => Ok(format!("Write back the {} the clean-up removed from {}? Values written since stay.", n(went.len()), b.title)),
        BackupRecord::Pending => Err(PENDING_WORDS.into()),
        BackupRecord::Snapshot => Ok(format!("This backup is from an older Sprawl and is a full snapshot of {}: all {} it had then, not only the ones its clean-up removed. Write back each whose name is free now? Values written since stay.", b.title, n(b.values))),
    }
}

/// The backups Sprawl wrote that are still there, newest first. Files of the backup shape that
/// are not in Sprawl's own list are never listed.
pub fn backups() -> Vec<BackupInfo> {
    match backup_dir() {
        Some(d) => backups_in(&d),
        None => Vec::new(),
    }
}

pub(crate) fn backups_in(dir: &Path) -> Vec<BackupInfo> {
    let mut out: Vec<BackupInfo> = known_backups(dir)
        .into_iter()
        .filter_map(|(e, record)| {
            let when = backup_stamp(&e.name)?;
            let path = dir.join(&e.name);
            if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                return None;
            }
            let p = part(&e.part)?;
            // a backup this Sprawl wrote whose record is missing is never listed as an older
            // Sprawl's full snapshot: its own file says where its record was (pending)
            let record = if record == BackupRecord::Snapshot && payload_recorded(&path) { BackupRecord::Pending } else { record };
            Some(BackupInfo { path, part: e.part.clone(), title: p.title.to_string(), when, values: e.values, record })
        })
        .collect();
    out.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| b.path.cmp(&a.path)));
    out
}

/// How many values `id` would remove now, and a fingerprint of exactly those values (their keys,
/// names, types and bytes): what a review shows and binds a clean-up to ([`remove_reviewed`]).
/// None when the part is unknown or its key couldn't be read.
pub fn fingerprint(id: &str) -> Option<(usize, u64)> {
    let values = read_all(part(id)?, "").ok()?;
    Some((values.len(), values_fingerprint(&values)))
}

/// The fingerprint of a set of values, whatever order they were read in.
fn values_fingerprint(values: &[Value]) -> u64 {
    let mut sorted: Vec<&Value> = values.iter().collect();
    sorted.sort();
    let mut h = sha2::Sha256::new();
    for (key, name, kind, data) in sorted {
        for field in [key.as_bytes(), name.as_bytes()] {
            h.update((field.len() as u64).to_le_bytes());
            h.update(field);
        }
        h.update(kind.to_le_bytes());
        h.update((data.len() as u64).to_le_bytes());
        h.update(data);
    }
    let d = h.finalize();
    u64::from_le_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
}

/// Bound to a review (`expect` Some: the fingerprint it showed), the values read now must be
/// exactly the ones reviewed. Unbound (1.0.16's front end), anything read goes.
fn reviewed_ok(expect: Option<u64>, values: &[Value]) -> Result<(), String> {
    match expect {
        None => Ok(()),
        Some(fp) if fp == values_fingerprint(values) => Ok(()),
        Some(_) => Err(format!("nothing was removed: its values changed since the review ({} now). Review it again", values.len())),
    }
}

/// Remove `id`'s values now: read them all, write the backup and check it, then delete each
/// value that is still exactly what was backed up, and note which went (Put back writes only
/// those). Nothing is deleted when any of that fails. Not bound to a review: 1.0.16's front end
/// (the port's clean-up uses [`remove_reviewed`]). Returns what went (None when nothing did) and
/// the problems, in plain words.
pub fn remove(id: &str) -> (Option<Done>, Vec<String>) {
    remove_checked(id, None)
}

/// [`remove`], bound to the review that confirmed it: only while `id`'s values are exactly the
/// ones whose fingerprint ([`fingerprint`]) the review showed; otherwise nothing is removed. The
/// fingerprint travels with the run's work item, so nothing of one run binds another.
pub fn remove_reviewed(id: &str, reviewed: u64) -> (Option<Done>, Vec<String>) {
    remove_checked(id, Some(reviewed))
}

fn remove_checked(id: &str, expect: Option<u64>) -> (Option<Done>, Vec<String>) {
    if let Err(e) = crate::require_write() { return (None, vec![e.to_string()]); }
    let Some(p) = part(id) else {
        return (None, vec!["not a registry part Sprawl knows".into()]);
    };
    let Some(dir) = backup_dir() else {
        return (None, vec!["nothing was removed: Sprawl's data folder couldn't be found".into()]);
    };
    remove_bound(p, "", &dir, expect)
}

#[cfg(test)]
pub(crate) fn remove_in(part: &RegPart, root: &str, dir: &Path) -> (Option<Done>, Vec<String>) {
    remove_bound(part, root, dir, None)
}

/// [`remove`] of `part` under `root`, with backups in `dir`; `expect` the review it is bound to.
fn remove_bound(part: &RegPart, root: &str, dir: &Path, expect: Option<u64>) -> (Option<Done>, Vec<String>) {
    // one walk to the part's key and its subkeys, every segment opened relative to the last and
    // checked, and every handle kept: the read, the backup, the re-read and the deletes all go
    // through these handles, so a key swapped for a link in between cannot redirect them
    let (chain, subs, values) = match read_all_held(part, root, KEY_EDIT) {
        Ok(Some(x)) => x,
        Ok(None) => return (None, Vec::new()),
        Err(e) => return (None, vec![format!("nothing was removed: {e}")]),
    };
    let mut keys: Vec<(String, &dyn KeyIo)> = Vec::new();
    if let Some(h) = chain.last() {
        keys.push((part.key.to_string(), h));
    }
    for (k, h) in &subs {
        keys.push((k.clone(), h));
    }
    let (done, problems, backup) = remove_values(part, &values, dir, expect, &keys);
    drop(keys);
    drop(chain);
    drop(subs);
    // only now, and never the backup this run wrote
    if let Some(b) = &backup {
        prune(dir, Some(b));
    }
    (done, problems)
}

/// One open key, as a removal and a Put back use it: the registry's own through its handle, or
/// a test's in memory (no test writes the registry for these).
trait KeyIo {
    /// The value `name`: its type and bytes, or None when it isn't there.
    fn get(&self, name: &str) -> Result<Option<(u32, Vec<u8>)>, String>;
    /// Delete `name`: false when it wasn't there.
    fn delete(&self, name: &str) -> Result<bool, String>;
    /// Write `name` with this type and these bytes.
    fn set(&self, name: &str, kind: u32, data: &[u8]) -> Result<(), String>;
}

impl KeyIo for Handle {
    fn get(&self, name: &str) -> Result<Option<(u32, Vec<u8>)>, String> {
        read_one(self, name)
    }

    fn delete(&self, name: &str) -> Result<bool, String> {
        delete_value(self, name)
    }

    fn set(&self, name: &str, kind: u32, data: &[u8]) -> Result<(), String> {
        let n = wide(name);
        // SAFETY: the handle is open for writing values; the name is NUL-terminated UTF-16 and
        // the data a slice that outlives the call
        let r = unsafe { RegSetValueExW(self.0, n.as_ptr(), 0, kind, data.as_ptr(), data.len() as u32) };
        if r == 0 {
            Ok(())
        } else {
            Err(format!("Windows couldn't write \"{}\" ({r})", safe(name)))
        }
    }
}

/// The open key `key` among `keys` (the registry compares key names without case).
fn key_io<'a>(keys: &[(String, &'a dyn KeyIo)], key: &str) -> Option<&'a dyn KeyIo> {
    keys.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, h)| *h)
}

/// [`remove_bound`] past the registry read: `values` as read through `keys`. The binding is
/// checked, the backup written and read back, each value deleted only while it is still exactly
/// what was backed up, and which went is noted with the backup. What went, the problems, and
/// the backup written (to keep it from the prune).
fn remove_values(part: &RegPart, values: &[Value], dir: &Path, expect: Option<u64>, keys: &[(String, &dyn KeyIo)]) -> (Option<Done>, Vec<String>, Option<PathBuf>) {
    remove_values_noting(part, values, dir, expect, keys, &note_removed)
}

/// What notes which values went with the backup ([`note_removed`]; a failing one in a test).
type Note<'a> = &'a dyn Fn(&Path, &Path, &[usize]) -> Result<(), String>;

/// [`remove_values`], noting which values went with `note`.
fn remove_values_noting(part: &RegPart, values: &[Value], dir: &Path, expect: Option<u64>, keys: &[(String, &dyn KeyIo)], note: Note) -> (Option<Done>, Vec<String>, Option<PathBuf>) {
    // bound to a review: only the values it showed, read now through these handles (only what
    // this read holds is ever deleted, so a value added after it stays too)
    if let Err(why) = reviewed_ok(expect, values) {
        return (None, vec![why], None);
    }
    if values.is_empty() {
        return (None, Vec::new(), None);
    }
    let backup = match write_backup(part, values, dir) {
        Ok(p) => p,
        Err(e) => return (None, vec![format!("nothing was removed: the backup couldn't be written ({e})")], None),
    };
    // the file must read back exactly as written before a value goes: if it can't, Put back
    // could not be trusted, so nothing is removed
    match read_backup(&backup) {
        Ok(b) if backup_matches(&b, part, values) => {}
        Ok(_) => return (None, vec![format!("nothing was removed: the backup at {} didn't read back as written", backup.display())], None),
        Err(e) => return (None, vec![format!("nothing was removed: the backup at {} couldn't be read back ({e})", backup.display())], None),
    }
    let mut problems = Vec::new();
    let mut went: Vec<usize> = Vec::new();
    let mut strange: Vec<&str> = Vec::new();
    for (i, (key, name, kind, data)) in values.iter().enumerate() {
        let Some(h) = key_io(keys, key) else {
            if !strange.contains(&key.as_str()) {
                strange.push(key);
                problems.push(format!("{} is not one of the part's keys; left as it is", safe(key)));
            }
            continue;
        };
        match h.get(name) {
            Ok(Some((k, d))) if k == *kind && d == *data => match h.delete(name) {
                Ok(true) => went.push(i),
                Ok(false) => {}
                Err(e) => problems.push(format!("{}: {}", safe(key), e)),
            },
            Ok(None) => problems.push(format!("{}: {} is gone; left as it is", safe(key), safe(name))),
            // changed since it was read: it is not the value that was backed up, so it stays
            Ok(Some(_)) => problems.push(format!("{}: {} changed since it was read; left as it is", safe(key), safe(name))),
            Err(e) => problems.push(format!("{}: {}", safe(key), e)),
        }
    }
    if went.is_empty() {
        problems.push("no value could be removed; the backup is kept".into());
    }
    // which values went: Put back writes only those (until it is noted, the backup stays
    // pending, and Put back writes nothing from it, nor is it offered)
    let record = match note(dir, &backup, &went) {
        Ok(()) => BackupRecord::Removed(went.clone()),
        Err(e) => {
            problems.push(format!("which values went couldn't be noted with the backup ({e}), so Put back won't use it"));
            BackupRecord::Pending
        }
    };
    let done = (!went.is_empty()).then(|| Done {
        part: part.id.into(),
        title: part.title.into(),
        removed: went.len(),
        backup: backup.clone(),
        record,
    });
    (done, problems, Some(backup))
}

/// What a Put back did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Restored {
    /// Values written back.
    pub written: usize,
    /// Already there with the same type and bytes: nothing to write.
    pub already: usize,
    /// Written since the clean-up with other data: left as they are (key and name).
    pub conflicts: Vec<String>,
    /// Keys whose list order (`MRUList`, `MRUListEx`) was written since the clean-up: nothing
    /// was written into them.
    pub lists_changed: Vec<String>,
    /// How many of the clean-up's values that held.
    pub list_held: usize,
    /// In the backup, but not removed by the clean-up (changed or gone before it got to them):
    /// not written.
    pub not_removed: usize,
}

impl Restored {
    /// It wrote nothing (all held, written over since, or already back): the part's Put back
    /// stays offered.
    pub fn wrote_nothing(&self) -> bool {
        self.written == 0
    }

    /// It wrote some values and left others the clean-up removed (written over since, or a list
    /// whose order changed): the part is not done, and its Put back stays offered.
    pub fn left_some(&self) -> bool {
        self.written > 0 && (!self.conflicts.is_empty() || !self.lists_changed.is_empty())
    }

    /// Every value it could put back is back: the part's row is done (its Put back goes).
    pub fn finished(&self) -> bool {
        !self.wrote_nothing() && !self.left_some()
    }

    /// What Put back says, for the part titled `title`.
    pub fn words(&self, title: &str) -> String {
        self.words_naming(title, usize::MAX)
    }

    /// [`words`](Self::words), naming at most `lists` of the keys whose list order changed (the
    /// rest counted, "and 4 more"), for a front end that says it in a few lines.
    pub fn words_naming(&self, title: &str, lists: usize) -> String {
        let n = self.written;
        let mut s = format!("Put back {n} {} in {title}. Values written since stay.", if n == 1 { "value" } else { "values" });
        if !self.conflicts.is_empty() {
            let k = self.conflicts.len();
            let shown: Vec<&str> = self.conflicts.iter().take(5).map(String::as_str).collect();
            let more = if k > 5 { format!(" and {} more", k - 5) } else { String::new() };
            s += &format!(" {k} {} written since the clean-up {} left as {} ({}{more}).", if k == 1 { "value" } else { "values" }, if k == 1 { "was" } else { "were" }, if k == 1 { "it is" } else { "they are" }, shown.join(", "));
        }
        if !self.lists_changed.is_empty() {
            let k = self.lists_changed.len();
            let more = if k > lists { format!(" and {} more", k - lists) } else { String::new() };
            s += &format!(" The list's order changed since the clean-up, so nothing was put back in it ({}{more}).", self.lists_changed.iter().take(lists).map(|k| k.rsplit('\\').next().unwrap_or(k)).collect::<Vec<_>>().join(", "));
        }
        if self.not_removed > 0 {
            let k = self.not_removed;
            s += &format!(" {k} {} the clean-up didn't remove {} not written.", if k == 1 { "value" } else { "values" }, if k == 1 { "was" } else { "were" });
        }
        if self.left_some() {
            s += " Some of its values stayed as they are, so its Put back is still offered.";
        }
        s
    }
}

/// Put the values a clean-up removed back from its backup, with the same type and bytes, into
/// the fixed keys only, never over a value written since ([`Restored`] says what stayed).
/// `expect`: the part the caller offered to put back (the done row's), which the backup must
/// name too. `shown`: the record the user was shown with the offer (the done row's, or the one
/// Settings' question counted): Put back writes nothing when the record now is pending or covers
/// more than that one ([`GROWN_WORDS`]). Refuses a backup that isn't in Sprawl's own list with
/// the hash it recorded, that names a key outside the list, or that holds a type Sprawl doesn't
/// write.
pub fn restore(path: &Path, expect: Option<&str>, shown: &BackupRecord) -> Result<Restored, String> {
    crate::require_write().map_err(|e| e.to_string())?;
    restore_in(path, "", expect, shown)
}

pub(crate) fn restore_in(path: &Path, root: &str, expect: Option<&str>, shown: &BackupRecord) -> Result<Restored, String> {
    let (part, checked, removed) = restore_plan(path, expect, shown)?;
    restore_checked(part, checked, removed.as_deref(), root)
}

/// A Put back, checked: the part, the backup's values, and which of them its clean-up removed.
type RestorePlan = (&'static RegPart, Vec<Value>, Option<Vec<usize>>);

/// What a Put back of the backup at `path` would write, checked, with nothing opened in the
/// registry: its part, its values, and which of them its clean-up removed (None: an older
/// Sprawl's full snapshot, every value counts). A backup whose record never completed is
/// refused here ([`PENDING_WORDS`]), and so is one whose record grew past `shown`
/// ([`GROWN_WORDS`]).
fn restore_plan(path: &Path, expect: Option<&str>, shown: &BackupRecord) -> Result<RestorePlan, String> {
    let (bytes, record) = verified_backup_bytes(path)?;
    let backup: Backup = serde_json::from_slice(&bytes).map_err(|e| format!("{} is not a backup file Sprawl can read ({e})", path.display()))?;
    // a backup that says its record is in Sprawl's own record file is never a full snapshot,
    // whatever the list says (1.0.16 rewrites that list without any record)
    let record = if backup.is_recorded() && record == BackupRecord::Snapshot { BackupRecord::Pending } else { record };
    let removed = bound_record(record, shown)?;
    let part = part(&backup.part).ok_or_else(|| format!("\"{}\" is not a registry part Sprawl knows", safe(&backup.part)))?;
    if expect.is_some_and(|e| e != backup.part) {
        return Err(format!("the backup is for {}, not {}, so nothing was put back", safe(&backup.part), safe(expect.unwrap_or(""))));
    }
    // 1: an older Sprawl's (or the port's earlier) backup; 2: this Sprawl's, which the
    // released 1.0.16 refuses (it would write every value back, record or not)
    if backup.version != 1 && backup.version != BACKUP_VERSION {
        return Err(format!("this backup is from another version of Sprawl ({})", backup.version));
    }
    if backup.values.len() > 10_000 {
        return Err("this backup names too many values".into());
    }
    // check every key and every value before writing anything
    let mut checked: Vec<Value> = Vec::new();
    for v in &backup.values {
        if !key_allowed(part, &v.key) {
            return Err(format!("\"{}\" is not one of the fixed keys for {}, so nothing was put back", safe(&v.key), part.title));
        }
        if !allowed_kind(v.kind) {
            return Err(format!("\"{}\" has a type Sprawl doesn't put back ({}), so nothing was put back", safe(&v.name), v.kind));
        }
        if !key_name_ok(&v.key) || !value_name_ok(&v.name) {
            return Err("this backup has a key or value name Sprawl doesn't write, so nothing was put back".into());
        }
        let data = unhex(&v.data).map_err(|_| format!("\"{}\" in \"{}\" is not valid data, so nothing was put back", safe(&v.name), safe(&v.key)))?;
        if data.len() > MAX_VALUE {
            return Err(format!("\"{}\" in \"{}\" is too large to put back, so nothing was put back", safe(&v.name), safe(&v.key)));
        }
        checked.push((v.key.clone(), v.name.clone(), v.kind, data));
    }
    Ok((part, checked, removed))
}

/// The keys a Put back opens (or makes): only those holding a value its clean-up removed, the
/// part's own key first when any is. Empty: nothing to write, and no key is opened or made.
fn keys_to_open(part: &RegPart, checked: &[Value], removed: Option<&[usize]>) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for (i, (key, ..)) in checked.iter().enumerate() {
        if removed.is_none_or(|r| r.contains(&i)) && !keys.iter().any(|k| k.eq_ignore_ascii_case(key)) {
            keys.push(key.clone());
        }
    }
    if !keys.is_empty() && !keys.iter().any(|k| k.eq_ignore_ascii_case(part.key)) {
        keys.insert(0, part.key.to_string());
    }
    keys
}

/// [`restore_in`] past [`restore_plan`]: the keys opened (or made) under `root`, then the writes.
fn restore_checked(part: &'static RegPart, checked: Vec<Value>, removed: Option<&[usize]>, root: &str) -> Result<Restored, String> {
    // the keys to write, picked before any is opened; the part's own key first, one handle
    // chain, then each subkey under it. None: an empty record writes nothing and opens nothing
    let keys = keys_to_open(part, &checked, removed);
    if keys.is_empty() {
        return Ok(Restored { not_removed: checked.len(), ..Restored::default() });
    }
    let mut created = 0usize;
    let part_chain = ensure_chain(&full_segments(root, part.key), KEY_EDIT, &mut created).map_err(|e| format!("{e}; nothing was put back"))?;
    let mut opened: Vec<(String, Handle)> = Vec::new();
    {
        let Some(last) = part_chain.last() else { return Err("the part's key couldn't be opened; nothing was put back".into()) };
        for key in &keys {
            if key == part.key {
                continue;
            }
            let Some(name) = key.strip_prefix(part.key).and_then(|r| r.strip_prefix('\\')) else { continue };
            let h = match open_child(last, name, KEY_EDIT) {
                Ok(Some(h)) => h,
                Ok(None) => {
                    if created + 1 > MAX_CREATED {
                        return Err(format!("this backup names more than {MAX_CREATED} keys to make; nothing more was put back"));
                    }
                    created += 1;
                    match create_child_h(last.0, name, KEY_EDIT, key) {
                        Ok(h) => h,
                        Err(e) => return Err(format!("{e}; nothing more was put back")),
                    }
                }
                Err(e) => return Err(format!("{e}; nothing more was put back")),
            };
            opened.push((key.clone(), h));
        }
    }
    // the part's own handle, from the chain walked once above
    let chain_last = part_chain.last();
    let mut io: Vec<(String, &dyn KeyIo)> = Vec::new();
    if let Some(h) = chain_last {
        io.push((part.key.to_string(), h));
    }
    for (k, h) in &opened {
        io.push((k.clone(), h));
    }
    put_back(&checked, removed, &io)
}

/// The value names that order a list (Explorer's MRU lists).
const INDEX_NAMES: [&str; 2] = ["MRUList", "MRUListEx"];

/// [`restore_in`] past the checks and the keys' opening: `checked`, the backup's values in its
/// order, written through `keys`. `removed`: which of them the clean-up removed (their places
/// in the backup), None when that wasn't noted (all count). Each value the clean-up removed is
/// written only where its name is free now; one written since with the same type and bytes is
/// already back; one with other data stays and is reported. In a key whose list order
/// (`MRUList`, `MRUListEx`) is there now and is not the one the clean-up removed, nothing is
/// written: a value written there would be back but unseen, the new order not naming it.
fn put_back(checked: &[Value], removed: Option<&[usize]>, keys: &[(String, &dyn KeyIo)]) -> Result<Restored, String> {
    let went = |i: usize| removed.is_none_or(|r| r.contains(&i));
    let mut done = Restored::default();
    let mut order: Vec<&str> = Vec::new();
    for (key, ..) in checked {
        if !order.iter().any(|k| k.eq_ignore_ascii_case(key)) {
            order.push(key);
        }
    }
    for key in order {
        let in_key: Vec<(usize, &Value)> = checked.iter().enumerate().filter(|(_, v)| v.0.eq_ignore_ascii_case(key)).collect();
        // a key none of whose values the clean-up removed: nothing to write, and it was never
        // opened ([`keys_to_open`])
        if !in_key.iter().any(|(i, _)| went(*i)) {
            done.not_removed += in_key.len();
            continue;
        }
        let Some(h) = key_io(keys, key) else {
            return Err(format!("{}: its key wasn't open; {} value(s) were put back before it", safe(key), done.written));
        };
        // the list's order as it is now: written since the clean-up, nothing goes into this key
        let mut changed = false;
        for index in INDEX_NAMES {
            let now = h.get(index).map_err(|e| format!("{}: {e}; {} value(s) were put back before it", safe(key), done.written))?;
            let Some((kind, data)) = now else { continue };
            let ours = in_key.iter().any(|(i, v)| went(*i) && v.1.eq_ignore_ascii_case(index) && v.2 == kind && v.3 == data);
            changed |= !ours;
        }
        if changed {
            done.lists_changed.push(key.to_string());
        }
        for (i, (_, name, kind, data)) in in_key {
            if !went(i) {
                done.not_removed += 1;
                continue;
            }
            if changed {
                done.list_held += 1;
                continue;
            }
            match h.get(name).map_err(|e| format!("{}: {e}; {} value(s) were put back before it", safe(key), done.written))? {
                None => {
                    h.set(name, *kind, data).map_err(|e| format!("{}: {e}; {} value(s) were put back before it", safe(key), done.written))?;
                    done.written += 1;
                }
                Some((k, d)) if k == *kind && d == *data => done.already += 1,
                Some(_) => done.conflicts.push(format!(r"{}\{}", key.rsplit('\\').next().unwrap_or(key), safe(name))),
            }
        }
    }
    Ok(done)
}

/// A value read from the registry: its key relative to HKCU, its name, its type and bytes.
type Value = (String, String, u32, Vec<u8>);

/// Every value of `part` now, including those in its immediate subkeys when it has them. The
/// handles are dropped at the end: for a read-and-measure only.
fn read_all(part: &RegPart, root: &str) -> Result<Vec<Value>, String> {
    Ok(read_all_held(part, root, KEY_READ)?.map_or_else(Vec::new, |(_, _, v)| v))
}

/// [`read_all`], with the handles kept: the whole chain to the part's key, a handle to each
/// subkey read, and every value. A clean-up holds these through the read, the backup and the
/// deletes, so no path is looked up twice (see [`remove_in`]).
fn read_all_held(part: &RegPart, root: &str, sam: u32) -> Result<Option<(Vec<Handle>, Vec<(String, Handle)>, Vec<Value>)>, String> {
    let segs = full_segments(root, part.key);
    let Some(chain) = open_chain(&segs, sam)? else { return Ok(None) };
    let Some(key) = chain.last() else { return Ok(Some((chain, Vec::new(), Vec::new()))) };
    let mut subs: Vec<(String, Handle)> = Vec::new();
    let mut out = Vec::new();
    for (name, kind, data) in read_values(key)? {
        out.push((part.key.to_string(), name, kind, data));
    }
    if part.subkeys {
        for sub in read_subkeys(key)? {
            let Some(child) = open_child(key, &sub, sam)? else { continue };
            for (name, kind, data) in read_values(&child)? {
                out.push((format!(r"{}\{sub}", part.key), name, kind, data));
            }
            subs.push((format!(r"{}\{sub}", part.key), child));
        }
    }
    Ok(Some((chain, subs, out)))
}

fn read_values(h: &Handle) -> Result<Vec<(String, u32, Vec<u8>)>, String> {
    let mut out = Vec::new();
    let mut name = vec![0u16; 16_384];
    let mut data = vec![0u8; MAX_VALUE];
    let mut ended = false;
    for i in 0..100_000u32 {
        let mut nlen = name.len() as u32;
        let mut dlen = data.len() as u32;
        let mut kind = 0u32;
        let r = unsafe { RegEnumValueW(h.0, i, name.as_mut_ptr(), &mut nlen, std::ptr::null(), &mut kind, data.as_mut_ptr(), &mut dlen) };
        match r {
            0 => {
                let name = String::from_utf16(&name[..nlen as usize]).map_err(|_| "a value name isn't valid text, so nothing was removed".to_string())?;
                if !value_name_ok(&name) {
                    return Err("a value name isn't one Sprawl writes back, so nothing was removed".into());
                }
                // a value whose type Sprawl can't write back would break "Put back": hold the
                // whole part, before anything is removed
                if kind == REG_LINK_KIND {
                    return Err("a key is a registry link, so nothing was removed".into());
                }
                if !allowed_kind(kind) {
                    return Err("a value in it has a type Sprawl can't put back, so nothing was removed".into());
                }
                out.push((name, kind, data[..dlen as usize].to_vec()));
            }
            ERROR_MORE_DATA => return Err("a value is too large to back up, so nothing was removed".into()),
            ERROR_NO_MORE_ITEMS => {
                ended = true;
                break;
            }
            e => return Err(format!("it couldn't be read completely ({e})")),
        }
    }
    if !ended {
        return Err("it has more values than Sprawl reads (100,000), so nothing was removed".into());
    }
    Ok(out)
}

fn read_subkeys(h: &Handle) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut name = vec![0u16; 512];
    let mut ended = false;
    for i in 0..100_000u32 {
        let mut nlen = name.len() as u32;
        let r = unsafe { RegEnumKeyExW(h.0, i, name.as_mut_ptr(), &mut nlen, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
        match r {
            0 => {
                let name = String::from_utf16(&name[..nlen as usize]).map_err(|_| "a subkey name isn't valid text, so nothing was removed".to_string())?;
                if !plain_name(&name) {
                    return Err("a subkey name isn't one Sprawl reads, so nothing was removed".into());
                }
                out.push(name);
            }
            ERROR_MORE_DATA => return Err("a subkey name is too long to read, so nothing was removed".into()),
            ERROR_NO_MORE_ITEMS => {
                ended = true;
                break;
            }
            e => return Err(format!("its subkeys couldn't be read completely ({e})")),
        }
    }
    if !ended {
        return Err("it has more subkeys than Sprawl reads (100,000), so nothing was removed".into());
    }
    Ok(out)
}

/// The value `name` in the open key: its type and bytes, or None when it is gone.
fn read_one(h: &Handle, name: &str) -> Result<Option<(u32, Vec<u8>)>, String> {
    let n = wide(name);
    let mut kind = 0u32;
    let mut size = 0u32;
    let r = unsafe { RegQueryValueExW(h.0, n.as_ptr(), std::ptr::null(), &mut kind, std::ptr::null_mut(), &mut size) };
    if r == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if r != 0 {
        return Err(format!("Windows couldn't read it ({r})"));
    }
    if size as usize > MAX_VALUE {
        return Err("it is larger than Sprawl backs up".into());
    }
    let mut data = vec![0u8; size as usize];
    let mut size2 = size;
    let r = unsafe { RegQueryValueExW(h.0, n.as_ptr(), std::ptr::null(), &mut kind, data.as_mut_ptr(), &mut size2) };
    if r == ERROR_MORE_DATA {
        return Err("it changed while it was read".into());
    }
    if r != 0 {
        return Err(format!("Windows couldn't read it ({r})"));
    }
    data.truncate(size2 as usize);
    Ok(Some((kind, data)))
}

fn delete_value(h: &Handle, name: &str) -> Result<bool, String> {
    let n = wide(name);
    match unsafe { RegDeleteValueW(h.0, n.as_ptr()) } {
        0 => Ok(true),
        ERROR_FILE_NOT_FOUND => Ok(false),
        e => Err(format!("Windows didn't remove it ({e})")),
    }
}

#[cfg(test)]
fn key_exists(root: &str, key: &str) -> bool {
    matches!(open_chain(&full_segments(root, key), KEY_READ), Ok(Some(_)))
}

/// One segment of a path, opened under `base` as itself (never through a link key).
fn open_seg(base: HKEY, name: &str, sam: u32, path: &str) -> Result<Option<Handle>, String> {
    let w = wide(name);
    let mut h: HKEY = std::ptr::null_mut();
    let r = unsafe { RegOpenKeyExW(base, w.as_ptr(), REG_OPTION_OPEN_LINK, sam, &mut h) };
    if r == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if r != 0 {
        return Err(format!("{path} couldn't be opened ({r})"));
    }
    let handle = Handle(h);
    if is_link(&handle)? {
        return Err(format!("{path} is a registry link, so nothing was done"));
    }
    Ok(Some(handle))
}

/// Open `segments` under HKCU one at a time, each relative to the previous handle, keeping every
/// handle; None when a segment is missing. The last handle is the key itself. Every segment on
/// the way is opened read-only; only the last (`sam`) is opened for what the caller needs.
fn open_chain(segments: &[String], sam: u32) -> Result<Option<Vec<Handle>>, String> {
    let mut out: Vec<Handle> = Vec::new();
    let mut base: HKEY = HKCU;
    let mut sofar = String::new();
    let last = segments.len().saturating_sub(1);
    for (i, seg) in segments.iter().enumerate() {
        sofar = if sofar.is_empty() { seg.clone() } else { format!(r"{sofar}\{seg}") };
        let access = if i == last { sam } else { KEY_READ };
        match open_seg(base, seg, access, &safe(&sofar))? {
            Some(h) => {
                base = h.0;
                out.push(h);
            }
            None => return Ok(None),
        }
    }
    Ok(Some(out))
}

/// Open `name` under an open key as itself.
fn open_child(parent: &Handle, name: &str, sam: u32) -> Result<Option<Handle>, String> {
    open_seg(parent.0, name, sam, name)
}

/// Walk to `segments` under HKCU, making the missing ones one segment at a time under the
/// checked parent. The count of keys made goes in `created` (the caller caps it). Here every
/// existing segment is opened with the access the caller asked for: making a key needs write on
/// its parent, so a restore that has to make a key could not do it through a read-only handle.
fn ensure_chain(segments: &[String], sam: u32, created: &mut usize) -> Result<Vec<Handle>, String> {
    let mut out: Vec<Handle> = Vec::new();
    let mut base: HKEY = HKCU;
    let mut sofar = String::new();
    for seg in segments {
        sofar = if sofar.is_empty() { seg.clone() } else { format!(r"{sofar}\{seg}") };
        match open_seg(base, seg, sam, &safe(&sofar))? {
            Some(h) => {
                base = h.0;
                out.push(h);
            }
            None => {
                if *created + 1 > MAX_CREATED {
                    return Err(format!("making {sofar} would go past the {MAX_CREATED} keys Sprawl makes"));
                }
                *created += 1;
                let h = create_child_h(base, seg, sam, &safe(&sofar))?;
                base = h.0;
                out.push(h);
            }
        }
    }
    Ok(out)
}

/// Make `name` under the open key `base`, as a plain key, never through a link. Only
/// `REG_OPTION_OPEN_LINK` is used: where Windows refuses it, nothing is made (a plain create
/// would follow a link put at the name). A key found there is opened again as itself and
/// checked, so a link is seen.
fn create_child_h(base: HKEY, name: &str, sam: u32, path: &str) -> Result<Handle, String> {
    let w = wide(name);
    let try_create = |options: u32| -> Result<(HKEY, u32), u32> {
        let mut h: HKEY = std::ptr::null_mut();
        let mut disposition = 0u32;
        let r = unsafe { RegCreateKeyExW(base, w.as_ptr(), 0, std::ptr::null(), options, sam, std::ptr::null(), &mut h, &mut disposition) };
        if r == 0 {
            Ok((h, disposition))
        } else {
            Err(r)
        }
    };
    let (h, disposition) = match try_create(REG_OPTION_NON_VOLATILE | REG_OPTION_OPEN_LINK) {
        Ok(x) => x,
        // making a key plainly could follow a link put at its name: refuse rather than guess
        Err(ERROR_INVALID_PARAMETER) => return Err(format!("Windows here doesn't take REG_OPTION_OPEN_LINK when making {path}, so nothing was made (87)")),
        Err(e) => return Err(format!("{path} couldn't be made ({e})")),
    };
    let handle = Handle(h);
    if disposition == REG_OPENED_EXISTING_KEY {
        // it was there already: open it as itself and check again, so a link put there is seen
        drop(handle);
        return match open_seg(base, name, sam, path)? {
            Some(h) => Ok(h),
            None => Err(format!("{path} was there, then wasn't; nothing more was done")),
        };
    }
    // a new key cannot be a link; still check, in case Windows made one
    if is_link(&handle)? {
        return Err(format!("{path} is a registry link, so nothing was done"));
    }
    Ok(handle)
}

/// Whether an opened key is a symbolic link. Windows here has no documented key-flags query for
/// links; opened with `REG_OPTION_OPEN_LINK`, a link key shows its `SymbolicLinkValue` (type
/// `REG_LINK`), which is the reliable check `regedit` itself relies on. A user value of that
/// name only holds a part, never lets it through.
fn is_link(h: &Handle) -> Result<bool, String> {
    let n = wide(LINK_VALUE);
    let mut kind = 0u32;
    let mut size = 0u32;
    let r = unsafe { RegQueryValueExW(h.0, n.as_ptr(), std::ptr::null(), &mut kind, std::ptr::null_mut(), &mut size) };
    match r {
        0 => Ok(true),
        ERROR_FILE_NOT_FOUND => Ok(false),
        e => Err(format!("Windows couldn't tell whether a key is a registry link ({e})")),
    }
}

struct Handle(HKEY);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

/// A backup file: one part, and every value that goes, with its exact type and bytes.
#[derive(Serialize, Deserialize)]
struct Backup {
    version: u32,
    part: String,
    when: u64,
    values: Vec<BackupValue>,
    /// Its record of which values went is in [`RECORDS`]: never a full snapshot, whatever
    /// [`MANIFEST`] says. 1.0.16 reads the file and ignores this field.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    recorded: bool,
}

/// The version of the backups this Sprawl writes. The released 1.0.16 puts back only version
/// 1, and writes every value of it back (no record, no check for a value written since): a
/// version 2 backup is refused there, so only a Sprawl that reads its record puts it back.
const BACKUP_VERSION: u32 = 2;

impl Backup {
    /// Its record of which values went is in [`RECORDS`]: never a full snapshot.
    fn is_recorded(&self) -> bool {
        self.recorded || self.version >= BACKUP_VERSION
    }
}

/// The part of a backup file that says whether its record is in [`RECORDS`].
#[derive(Deserialize)]
struct PayloadMark {
    version: u32,
    #[serde(default)]
    recorded: bool,
}

/// Whether the backup file at `path` says its record is in [`RECORDS`] (this Sprawl wrote it).
/// A file that can't be read says nothing.
fn payload_recorded(path: &Path) -> bool {
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_BACKUP) {
        return false;
    }
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<PayloadMark>(&b).ok()).is_some_and(|m| m.recorded || m.version >= BACKUP_VERSION)
}

#[derive(Serialize, Deserialize)]
struct BackupValue {
    /// The fixed key, or (for the two parts with subkeys) one of its immediate subkeys.
    key: String,
    name: String,
    kind: u32,
    /// The bytes, in hex.
    data: String,
}

/// Sprawl's own list of the backups it wrote: their names, SHA-256 and what they hold, so a
/// planted file of the same shape is never listed or put back.
#[derive(Serialize, Deserialize, Default)]
struct Manifest {
    version: u32,
    files: Vec<ManifestFile>,
}

/// One entry of [`MANIFEST`]: the fields 1.0.16 reads and writes. Sprawl writes nothing more
/// into it.
#[derive(Clone, Serialize, Deserialize)]
struct ManifestFile {
    name: String,
    sha256: String,
    part: String,
    values: usize,
    /// Only read, never written by this Sprawl: a record an earlier build of the port put in
    /// the list itself. Kept as it is when the list is written again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    removed: Option<Vec<usize>>,
    /// The same: that earlier build's pending mark.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pending: bool,
}

impl ManifestFile {
    /// What the list entry itself says of which values went: none of it from this Sprawl, so
    /// an older Sprawl's full snapshot unless an earlier build of the port noted a record there.
    fn listed_record(&self) -> BackupRecord {
        match (&self.removed, self.pending) {
            (_, true) => BackupRecord::Pending,
            (Some(went), false) => BackupRecord::Removed(went.clone()),
            (None, false) => BackupRecord::Snapshot,
        }
    }
}

/// [`RECORDS`]: the removal record of each backup this Sprawl wrote.
#[derive(Serialize, Deserialize, Default)]
struct Records {
    version: u32,
    files: Vec<RecordEntry>,
}

/// The record of one backup, keyed by its name and SHA-256 (as in [`MANIFEST`]).
#[derive(Clone, Serialize, Deserialize)]
struct RecordEntry {
    name: String,
    sha256: String,
    /// The backup's part and how many values it holds, so it is found from its record alone
    /// when [`MANIFEST`] doesn't list it (a released writer published an older list).
    #[serde(default)]
    part: String,
    #[serde(default)]
    values: usize,
    /// Which of the backup's values the clean-up removed (their places in it), noted after the
    /// deletes.
    #[serde(default)]
    removed: Option<Vec<usize>>,
    /// Written before any value is deleted; cleared when which values went is noted. Still
    /// set: the record never completed.
    pending: bool,
}

impl RecordEntry {
    fn record(&self) -> BackupRecord {
        match (&self.removed, self.pending) {
            (Some(went), false) => BackupRecord::Removed(went.clone()),
            // pending, or a record that names nothing: never a snapshot
            _ => BackupRecord::Pending,
        }
    }
}

/// The version of [`RECORDS`] this Sprawl reads and writes.
const RECORDS_VERSION: u32 = 1;

/// The record of the backup that `e` lists, from [`RECORDS`] (`records`, as read): by its name
/// and hash. A record file that can't be read, or an entry of that name with another hash,
/// holds every backup (pending). A backup with no entry is what the list itself says: an older
/// Sprawl's full snapshot (Put back still reads the backup's own mark, [`Backup::recorded`]).
fn record_for(records: &Result<Records, String>, e: &ManifestFile) -> BackupRecord {
    if e.listed_record() == BackupRecord::Pending {
        return BackupRecord::Pending;
    }
    let Ok(records) = records else { return BackupRecord::Pending };
    let mut named = records.files.iter().filter(|r| r.name == e.name).peekable();
    if named.peek().is_none() {
        return e.listed_record();
    }
    match named.find(|r| r.sha256 == e.sha256) {
        Some(r) => r.record(),
        None => BackupRecord::Pending,
    }
}

/// Every backup listed: [`MANIFEST`]'s entries, and those [`RECORDS`] holds that the list
/// doesn't (a released 1.0.16 writing back a list it read before this Sprawl's entry went in
/// drops it there), each with its record.
fn known_backups(dir: &Path) -> Vec<(ManifestFile, BackupRecord)> {
    let manifest = load_manifest(dir);
    let records = read_records(dir);
    let mut out: Vec<(ManifestFile, BackupRecord)> = manifest.files.iter().map(|e| (e.clone(), record_for(&records, e))).collect();
    if let Ok(r) = &records {
        for x in &r.files {
            if x.part.is_empty() || out.iter().any(|(e, _)| e.name == x.name) {
                continue;
            }
            out.push((ManifestFile { name: x.name.clone(), sha256: x.sha256.clone(), part: x.part.clone(), values: x.values, removed: None, pending: false }, x.record()));
        }
    }
    out
}

fn write_backup(part: &RegPart, values: &[Value], dir: &Path) -> Result<PathBuf, String> {
    let when = now();
    let backup = Backup {
        version: BACKUP_VERSION,
        part: part.id.into(),
        when,
        values: values
            .iter()
            .map(|(key, name, kind, data)| BackupValue { key: key.clone(), name: name.clone(), kind: *kind, data: hex(data) })
            .collect(),
        recorded: true,
    };
    let bytes = serde_json::to_vec(&backup).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BACKUP {
        return Err(format!("the backup would be {} MB, over Sprawl's {} MB limit", bytes.len().div_ceil(1 << 20), MAX_BACKUP >> 20));
    }
    let name = format!("{PREFIX}{when:010}-{}.json", crate::store::nonce());
    let path = dir.join(name);
    crate::write_local(&path, &bytes, false).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Err(e) = remember_backup(dir, &path, &bytes, part.id, values.len()) {
        let _ = crate::remove_local(&path);
        return Err(format!("the list of backups couldn't be written ({e})"));
    }
    Ok(path)
}

/// Read a backup's bytes, only when its name is in Sprawl's list and its SHA-256 is the one
/// recorded there; with its record of which values the clean-up removed.
fn verified_backup_bytes(path: &Path) -> Result<(Vec<u8>, BackupRecord), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() || meta.len() > MAX_BACKUP {
        return Err(format!("{} is not a backup file Sprawl wrote", path.display()));
    }
    let Some(dir) = path.parent() else { return Err("the backup has no folder".into()) };
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return Err("the backup's name isn't text".into()) };
    let known = known_backups(dir);
    let Some((entry, record)) = known.into_iter().find(|(e, _)| e.name == name) else {
        return Err("this file is not one of the backups Sprawl wrote, so nothing was put back".into());
    };
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if hash_hex(&bytes) != entry.sha256 {
        return Err("this backup changed since Sprawl wrote it, so nothing was put back".into());
    }
    Ok((bytes, record))
}

fn read_backup(path: &Path) -> Result<Backup, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() || meta.len() > MAX_BACKUP {
        return Err(format!("{} is not a backup file Sprawl wrote", path.display()));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{} is not a backup file Sprawl can read ({e})", path.display()))
}

fn manifest_path(dir: &Path) -> PathBuf {
    dir.join(MANIFEST)
}

/// Sprawl's own list, read: a missing list is an empty one; anything else that can't be read or
/// parsed is an error, never "empty" (writing an empty one would orphan every backup before it).
fn read_manifest(dir: &Path) -> Result<Manifest, String> {
    match std::fs::read(manifest_path(dir)) {
        Ok(text) => match serde_json::from_slice::<Manifest>(&text) {
            Ok(m) if m.version == 1 => Ok(m),
            _ => Err(format!("{} couldn't be read as Sprawl's list of backups", manifest_path(dir).display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Manifest { version: 1, files: Vec::new() }),
        Err(e) => Err(format!("{}: {e}", manifest_path(dir).display())),
    }
}

/// [`read_manifest`] for the list shown in Settings: a list it can't read shows nothing.
fn load_manifest(dir: &Path) -> Manifest {
    read_manifest(dir).unwrap_or_default()
}

fn save_manifest(dir: &Path, m: &Manifest) -> Result<(), String> {
    let bytes = serde_json::to_vec(m).map_err(|e| e.to_string())?;
    crate::write_local(&manifest_path(dir), &bytes, true).map_err(|e| e.to_string())
}

/// [`RECORDS`], read: a missing file is an empty one; one that can't be read or parsed, or of
/// another version, is an error (every backup is then held as pending, and no new one is made).
fn read_records(dir: &Path) -> Result<Records, String> {
    let path = dir.join(RECORDS);
    match std::fs::read(&path) {
        Ok(text) => match serde_json::from_slice::<Records>(&text) {
            Ok(r) if r.version == RECORDS_VERSION => Ok(r),
            _ => Err(format!("{} couldn't be read as Sprawl's record of what its clean-ups removed", path.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Records { version: RECORDS_VERSION, files: Vec::new() }),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn save_records(dir: &Path, r: &Records) -> Result<(), String> {
    let bytes = serde_json::to_vec(r).map_err(|e| e.to_string())?;
    crate::write_local(&dir.join(RECORDS), &bytes, true).map_err(|e| e.to_string())
}

/// Run `f`, a read-modify-write of Sprawl's lists ([`MANIFEST`], [`RECORDS`]), holding the
/// backup folder's lock, which every Sprawl that writes these lists takes (another window, the
/// MCP server): two clean-ups finishing together can't drop each other's entries. 1.0.16 as
/// released takes no lock.
fn locked<T>(dir: &Path, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    crate::held_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _lock = crate::store::lock(dir).map_err(|e| format!("Sprawl's list of backups is busy ({e})"))?;
    f()
}

/// Add (or replace) a backup in Sprawl's lists: its record, pending, in [`RECORDS`] first, then
/// its entry in [`MANIFEST`] as 1.0.16 writes one. The hash is of `bytes`, the ones just
/// written, so the lists never depend on a second read of the file.
fn remember_backup(dir: &Path, path: &Path, bytes: &[u8], part: &str, values: usize) -> Result<(), String> {
    let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else { return Err("the backup's name isn't text".into()) };
    let sha256 = hash_hex(bytes);
    locked(dir, || {
        migrate_inline(dir)?;
        // pending until the deletes are done and which values went is noted
        let mut r = read_records(dir)?;
        r.version = RECORDS_VERSION;
        r.files.retain(|e| e.name != name);
        r.files.push(RecordEntry { name: name.clone(), sha256: sha256.clone(), part: part.into(), values, removed: None, pending: true });
        save_records(dir, &r)?;
        let mut m = read_manifest(dir)?;
        m.version = 1;
        m.files.retain(|e| e.name != name);
        m.files.push(ManifestFile { name: name.clone(), sha256: sha256.clone(), part: part.into(), values, removed: None, pending: false });
        save_manifest(dir, &m)
    })
}

/// Note in Sprawl's record ([`RECORDS`]) which values of the backup at `path` the clean-up
/// removed (their places in it): Put back writes only those.
fn note_removed(dir: &Path, path: &Path, went: &[usize]) -> Result<(), String> {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return Err("the backup's name isn't text".into()) };
    locked(dir, || {
        let mut r = read_records(dir)?;
        let Some(entry) = r.files.iter_mut().find(|e| e.name == name) else { return Err("the backup isn't in Sprawl's record".into()) };
        entry.removed = Some(went.to_vec());
        entry.pending = false;
        save_records(dir, &r)
    })
}

fn hash_hex(bytes: &[u8]) -> String {
    hex(&sha2::Sha256::digest(bytes))
}

/// The backup file holds exactly the values read, for the same part.
fn backup_matches(b: &Backup, part: &RegPart, values: &[Value]) -> bool {
    b.version == BACKUP_VERSION
        && b.part == part.id
        && b.values.len() == values.len()
        && b.values.iter().zip(values).all(|(v, (key, name, kind, data))| v.key == *key && v.name == *name && v.kind == *kind && unhex(&v.data).is_ok_and(|d| d == *data))
}

/// Keep the last [`KEEP_BACKUPS`] backups. Runs after the deletes; `keep` (the backup just
/// written) is never removed, a backup younger than [`MIN_AGE`] isn't either (one stamped in
/// the future still counts by its stamp and can go). Only files in Sprawl's own list are counted
/// or removed, so a planted file of the same shape is left alone; an entry whose file is gone is
/// dropped from the list. A list that can't be read holds everything as it is. Under the lists'
/// lock ([`locked`]); a record in [`RECORDS`] whose backup is gone is dropped too. The clock is
/// read once the lock is held: read before, another clean-up's backup listed meanwhile would be
/// stamped after it, counted as one from the future, and could go.
fn prune(dir: &Path, keep: Option<&Path>) {
    prune_with(dir, keep, now);
}

/// [`prune`] with the clock `clock` (a test's fixed time).
fn prune_with(dir: &Path, keep: Option<&Path>, clock: impl FnOnce() -> u64) {
    let _ = locked(dir, || {
        prune_held(dir, keep, clock());
        Ok(())
    });
}

/// Move the records an earlier build of the port kept in [`MANIFEST`] itself (`removed`,
/// `pending`) into [`RECORDS`], the lists' lock held: a released 1.0.16 rewriting the list would
/// drop them there. A backup [`RECORDS`] already names keeps its record there. The list is
/// written back with 1.0.16's fields only, after the records are saved.
fn migrate_inline(dir: &Path) -> Result<(), String> {
    let mut m = read_manifest(dir)?;
    if !m.files.iter().any(|e| e.removed.is_some() || e.pending) {
        return Ok(());
    }
    let mut r = read_records(dir)?;
    r.version = RECORDS_VERSION;
    for e in m.files.iter_mut().filter(|e| e.removed.is_some() || e.pending) {
        if !r.files.iter().any(|x| x.name == e.name) {
            r.files.push(RecordEntry { name: e.name.clone(), sha256: e.sha256.clone(), part: e.part.clone(), values: e.values, removed: e.removed.clone(), pending: e.pending });
        }
        e.removed = None;
        e.pending = false;
    }
    save_records(dir, &r)?;
    save_manifest(dir, &m)
}

/// [`prune`], the lock held.
fn prune_held(dir: &Path, keep: Option<&Path>, now: u64) {
    let _ = migrate_inline(dir);
    let Ok(mut m) = read_manifest(dir) else { return };
    let before = m.files.len();
    let mut protected = 0usize;
    let mut listed: Vec<(u64, PathBuf, String)> = Vec::new();
    // entries whose file is gone are dropped; the rest are counted or candidates
    m.files.retain(|e| {
        let path = dir.join(&e.name);
        if !path.is_file() {
            return false;
        }
        let Some(stamp) = backup_stamp(&e.name) else { return true };
        let young = now.checked_sub(stamp).is_some_and(|age| age < MIN_AGE);
        if keep.is_some_and(|k| k == path) || young {
            protected += 1;
        } else {
            listed.push((stamp, path, e.name.clone()));
        }
        true
    });
    let keep_listed = KEEP_BACKUPS.saturating_sub(protected);
    listed.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let mut removed: Vec<String> = Vec::new();
    for (_, p, name) in listed.into_iter().skip(keep_listed) {
        if p == keep.unwrap_or(Path::new("")) {
            continue;
        }
        if crate::remove_local(&p).is_ok() {
            removed.push(name);
        }
    }
    if !removed.is_empty() {
        m.files.retain(|e| !removed.contains(&e.name));
    }
    if !removed.is_empty() || m.files.len() != before {
        m.version = 1;
        let _ = save_manifest(dir, &m);
    }
    // the records of backups that are gone (pruned here, or by a 1.0.16 that doesn't keep this
    // file); one whose backup is still there stays, listed or not
    if let Ok(mut r) = read_records(dir) {
        let had = r.files.len();
        r.files.retain(|e| dir.join(&e.name).is_file());
        if r.files.len() != had {
            let _ = save_records(dir, &r);
        }
    }
}

/// The timestamp in a backup file's own name (`registry-backup-<10 digits>-<nonce>.json`), or
/// None for any other name.
fn backup_stamp(name: &str) -> Option<u64> {
    let stem = name.strip_prefix(PREFIX)?.strip_suffix(".json")?;
    let (stamp, nonce) = stem.split_once('-')?;
    if stamp.len() != 10 || !stamp.bytes().all(|b| b.is_ascii_digit()) || nonce.is_empty() || nonce.len() > 80 || !nonce.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return None;
    }
    stamp.parse().ok()
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Whether `key` is one of `part`'s fixed keys: the key itself, or (when the part keeps one
/// subkey per file type) exactly one plain child of it.
fn key_allowed(part: &RegPart, key: &str) -> bool {
    let key = key.trim_matches('\\');
    if key.eq_ignore_ascii_case(part.key) {
        return true;
    }
    if !part.subkeys {
        return false;
    }
    let parent = part.key.as_bytes();
    let b = key.as_bytes();
    if b.len() > parent.len() + 1 && b[..parent.len()].eq_ignore_ascii_case(parent) && b[parent.len()] == b'\\' {
        let child = &key[parent.len() + 1..];
        return plain_name(child);
    }
    false
}

/// A registry key name Sprawl will write under a fixed key: not empty, not `.` or `..`, no
/// separator or control character, and not absurdly long.
fn plain_name(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && s.len() <= 255 && !s.chars().any(|c| c.is_control() || matches!(c, '\\' | '/' | ':'))
}

/// A value name Sprawl reads and writes: one line, no NUL or other control character.
fn value_name_ok(s: &str) -> bool {
    s.len() <= 16_383 && !s.chars().any(char::is_control)
}

/// A key path from a backup: plain segments only (checked again here, so a file someone edited
/// cannot name `..` or a separator).
fn key_name_ok(s: &str) -> bool {
    let t = s.trim_matches('\\');
    !t.is_empty() && t.split('\\').all(|seg| plain_name(seg) && seg != "." && seg != "..")
}

/// The value types Sprawl puts back: the ones Windows' own lists use, never a link or something
/// whose meaning depends on a program.
fn allowed_kind(kind: u32) -> bool {
    matches!(kind, 1 | 2 | 3 | 4 | 7 | 11)
}

/// The path under HKCU, as segments: the test root first (none for this account), then the key.
fn full_segments(root: &str, key: &str) -> Vec<String> {
    root.split('\\').chain(key.split('\\')).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn hex(data: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(data.len() * 2);
    for &b in data {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 15) as usize] as char);
    }
    s
}

fn unhex(s: &str) -> Result<Vec<u8>, ()> {
    if s.len() % 2 != 0 {
        return Err(());
    }
    let digit = |c: u8| -> Result<u8, ()> {
        match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            b'A'..=b'F' => Ok(c - b'A' + 10),
            _ => Err(()),
        }
    };
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len() / 2);
    for pair in b.chunks(2) {
        out.push((digit(pair[0])? << 4) | digit(pair[1])?);
    }
    Ok(out)
}

/// A name from a file, for a message: one line, short, no control characters.
fn safe(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(hkey: HKEY, subkey: *const u16, options: u32, sam: u32, result: *mut HKEY) -> u32;
    fn RegCreateKeyExW(hkey: HKEY, subkey: *const u16, reserved: u32, class: *const u16, options: u32, sam: u32, security: *const core::ffi::c_void, result: *mut HKEY, disposition: *mut u32) -> u32;
    fn RegCloseKey(hkey: HKEY) -> u32;
    fn RegEnumKeyExW(hkey: HKEY, index: u32, name: *mut u16, name_len: *mut u32, reserved: *const u32, class: *mut u16, class_len: *mut u32, written: *mut u64) -> u32;
    fn RegEnumValueW(hkey: HKEY, index: u32, name: *mut u16, name_len: *mut u32, reserved: *const u32, kind: *mut u32, data: *mut u8, data_len: *mut u32) -> u32;
    fn RegQueryValueExW(hkey: HKEY, name: *const u16, reserved: *const u32, kind: *mut u32, data: *mut u8, len: *mut u32) -> u32;
    fn RegDeleteValueW(hkey: HKEY, name: *const u16) -> u32;
    fn RegSetValueExW(hkey: HKEY, name: *const u16, reserved: u32, kind: u32, data: *const u8, len: u32) -> u32;
}

#[cfg(test)]
#[link(name = "ntdll")]
extern "system" {
    fn NtDeleteKey(hkey: HKEY) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No registry is read or written here: the values are made in memory.
    #[test]
    fn a_bound_removal_takes_only_the_values_its_review_showed() {
        let v = |name: &str, data: &[u8]| (r"Software\X".to_string(), name.to_string(), 3u32, data.to_vec());
        let reviewed = vec![v("a", b"1"), v("b", b"2")];
        let fp = values_fingerprint(&reviewed);
        // the same values, read in another order: the same fingerprint
        assert_eq!(values_fingerprint(&[v("b", b"2"), v("a", b"1")]), fp);
        assert!(reviewed_ok(Some(fp), &reviewed).is_ok());
        // a value added after the review: nothing is removed
        let added = vec![v("a", b"1"), v("b", b"2"), v("c", b"3")];
        let why = reviewed_ok(Some(fp), &added).unwrap_err();
        assert!(why.starts_with("nothing was removed: its values changed since the review (3 now)"), "{why}");
        // one changed, one gone: the same
        assert!(reviewed_ok(Some(fp), &[v("a", b"1"), v("b", b"9")]).is_err());
        assert!(reviewed_ok(Some(fp), &[v("a", b"1")]).is_err());
        // unbound (the WinUI front end): as before
        assert!(reviewed_ok(None, &added).is_ok());
    }

    /// A key in memory: what a removal and a Put back see and do, with no registry.
    #[derive(Default)]
    struct MemKey(std::cell::RefCell<Vec<(String, u32, Vec<u8>)>>);

    impl MemKey {
        fn with(values: &[(&str, u32, &[u8])]) -> MemKey {
            MemKey(std::cell::RefCell::new(values.iter().map(|(n, k, d)| (n.to_string(), *k, d.to_vec())).collect()))
        }

        fn value(&self, name: &str) -> Option<(u32, Vec<u8>)> {
            self.0.borrow().iter().find(|(n, ..)| n.eq_ignore_ascii_case(name)).map(|(_, k, d)| (*k, d.clone()))
        }

        fn names(&self) -> Vec<String> {
            let mut n: Vec<String> = self.0.borrow().iter().map(|(n, ..)| n.clone()).collect();
            n.sort();
            n
        }
    }

    impl KeyIo for MemKey {
        fn get(&self, name: &str) -> Result<Option<(u32, Vec<u8>)>, String> {
            Ok(self.value(name))
        }

        fn delete(&self, name: &str) -> Result<bool, String> {
            let mut v = self.0.borrow_mut();
            let before = v.len();
            v.retain(|(n, ..)| !n.eq_ignore_ascii_case(name));
            Ok(v.len() < before)
        }

        fn set(&self, name: &str, kind: u32, data: &[u8]) -> Result<(), String> {
            let mut v = self.0.borrow_mut();
            v.retain(|(n, ..)| !n.eq_ignore_ascii_case(name));
            v.push((name.to_string(), kind, data.to_vec()));
            Ok(())
        }
    }

    /// A key's values as a removal reads them (`read_all_held`'s shape).
    fn read_mem(part: &RegPart, key: &MemKey) -> Vec<Value> {
        key.0.borrow().iter().map(|(n, k, d)| (part.key.to_string(), n.clone(), *k, d.clone())).collect()
    }

    /// The backup a removal wrote, as Put back reads it: its values in order, and which went.
    /// Through [`restore_plan`], as Put back reads it (all its checks, no registry opened), bound
    /// to the record Settings lists for it.
    fn backup_of(dir: &Path, backup: &Path) -> (Vec<Value>, Option<Vec<usize>>) {
        let (_, values, removed) = restore_plan(backup, None, &listed(dir, backup)).unwrap();
        (values, removed)
    }

    /// The record Settings' list shows for the backup at `backup`.
    fn listed(dir: &Path, backup: &Path) -> BackupRecord {
        backups_in(dir).into_iter().find(|b| b.path == backup).map(|b| b.record).expect("the backup is listed")
    }

    /// `remove_bound` past the registry read, through a key in memory: bound to a review, a part
    /// whose values changed since is held whole; unbound (1.0.16's), it goes as before. The
    /// binding is the call's own: nothing of one removal binds the next.
    #[test]
    fn a_removal_bound_on_its_work_item_takes_only_what_its_review_showed() {
        let dir = test_dir();
        let part = part("registry.explorer/runmru").unwrap();
        let key = MemKey::with(&[("a", SZ, &utf16("notepad")), ("MRUList", SZ, &utf16("a"))]);
        let fp = values_fingerprint(&read_mem(part, &key));
        // a command typed since the review: held, nothing removed, no backup written
        key.set("b", SZ, &utf16("calc")).unwrap();
        let keys: Vec<(String, &dyn KeyIo)> = vec![(part.key.to_string(), &key)];
        let (done, problems, backup) = remove_values(part, &read_mem(part, &key), &dir.0, Some(fp), &keys);
        assert!(done.is_none() && backup.is_none(), "{problems:?}");
        assert!(problems[0].starts_with("nothing was removed: its values changed since the review (3 now)"), "{problems:?}");
        assert_eq!(key.names(), ["MRUList", "a", "b"]);
        // unbound, the next removal (1.0.16's) takes what it reads: the earlier binding is gone
        let (done, problems, _) = remove_values(part, &read_mem(part, &key), &dir.0, None, &keys);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(done.unwrap().removed, 3);
        assert!(key.names().is_empty());
        // bound to exactly what is there: it goes
        let key = MemKey::with(&[("a", SZ, &utf16("notepad"))]);
        let keys: Vec<(String, &dyn KeyIo)> = vec![(part.key.to_string(), &key)];
        let fp = values_fingerprint(&read_mem(part, &key));
        let (done, problems, _) = remove_values(part, &read_mem(part, &key), &dir.0, Some(fp), &keys);
        assert!(problems.is_empty() && done.is_some_and(|d| d.removed == 1), "{problems:?}");
    }

    /// Put back into a key the user filled again since the clean-up (a command typed in the Run
    /// box): nothing is written into it (an old entry would be back but unseen, the new order
    /// not naming it), and Put back says so. Nothing is written over a value with other data,
    /// and a value already back is left alone.
    #[test]
    fn put_back_never_writes_over_a_list_filled_again() {
        let dir = test_dir();
        let part = part("registry.explorer/runmru").unwrap();
        let key = MemKey::with(&[("a", SZ, &utf16("notepad")), ("b", SZ, &utf16("calc")), ("MRUList", SZ, &utf16("ba"))]);
        let keys: Vec<(String, &dyn KeyIo)> = vec![(part.key.to_string(), &key)];
        let (done, problems, backup) = remove_values(part, &read_mem(part, &key), &dir.0, None, &keys);
        assert!(problems.is_empty() && done.is_some_and(|d| d.removed == 3), "{problems:?}");
        let (values, removed) = backup_of(&dir.0, &backup.unwrap());
        assert_eq!(removed.as_deref(), Some(&[0, 1, 2][..]), "which values went is noted with the backup");
        // a new command typed since: Explorer writes `a` and an order that names it
        key.set("a", SZ, &utf16("cmd")).unwrap();
        key.set("MRUList", SZ, &utf16("a")).unwrap();
        let r = put_back(&values, removed.as_deref(), &keys).unwrap();
        assert_eq!(key.value("a"), Some((SZ, utf16("cmd"))), "the new command stays");
        assert_eq!(key.value("MRUList"), Some((SZ, utf16("a"))), "its order stays");
        assert_eq!(key.value("b"), None, "an old entry the new order doesn't name is not written either");
        assert_eq!((r.written, r.list_held, r.lists_changed.len(), r.conflicts.len()), (0, 3, 1, 0), "{r:?}");
        let words = r.words(part.title);
        assert!(words.starts_with("Put back 0 values in Run box history.") && words.contains("order changed since the clean-up, so nothing was put back in it (RunMRU)"), "{words}");
        // a list without an order: a value written since with other data stays and is named,
        // one already back is left, a free name is written
        let typed = super::part("registry.explorer/typedpaths").unwrap();
        let key = MemKey::with(&[("url1", SZ, &utf16(r"C:\a")), ("url2", SZ, &utf16(r"C:\b")), ("url3", SZ, &utf16(r"C:\c"))]);
        let keys: Vec<(String, &dyn KeyIo)> = vec![(typed.key.to_string(), &key)];
        let (_, _, backup) = remove_values(typed, &read_mem(typed, &key), &dir.0, None, &keys);
        let (values, removed) = backup_of(&dir.0, &backup.unwrap());
        key.set("url1", SZ, &utf16(r"D:\new")).unwrap();
        key.set("url3", SZ, &utf16(r"C:\c")).unwrap();
        let r = put_back(&values, removed.as_deref(), &keys).unwrap();
        assert_eq!(key.value("url1"), Some((SZ, utf16(r"D:\new"))), "never written over");
        assert_eq!(key.value("url2"), Some((SZ, utf16(r"C:\b"))));
        assert_eq!((r.written, r.already, r.conflicts.clone()), (1, 1, vec![r"TypedPaths\url1".to_string()]), "{r:?}");
        assert!(r.words(typed.title).contains("1 value written since the clean-up was left as it is (TypedPaths\\url1)"), "{}", r.words(typed.title));
        // round 8 (Fable): written some and left some: not done, and its Put back stays offered
        if r.written > 0 {
            assert!(r.left_some() && !r.finished() && r.words(typed.title).ends_with("its Put back is still offered."));
        }
    }

    /// A clean-up that removed only some values (one changed under it): Put back writes only
    /// those it removed, whatever is at the others' names now.
    #[test]
    fn put_back_after_a_partial_removal_writes_only_what_went() {
        let dir = test_dir();
        let part = part("registry.explorer/typedpaths").unwrap();
        let key = MemKey::with(&[("url1", SZ, &utf16(r"C:\a")), ("url2", SZ, &utf16(r"C:\b")), ("url3", SZ, &utf16(r"C:\c"))]);
        let keys: Vec<(String, &dyn KeyIo)> = vec![(part.key.to_string(), &key)];
        // url2 changes between the read and its delete: it stays, as the removal says
        let mut values = read_mem(part, &key);
        key.set("url2", SZ, &utf16(r"C:\changed")).unwrap();
        values.sort();
        let (done, problems, backup) = remove_values(part, &values, &dir.0, None, &keys);
        assert_eq!(done.unwrap().removed, 2);
        assert!(problems.iter().any(|p| p.contains("url2 changed since it was read")), "{problems:?}");
        let (values, removed) = backup_of(&dir.0, &backup.unwrap());
        let at = |n: &str| values.iter().position(|v| v.1 == n).unwrap();
        assert!(removed.as_ref().is_some_and(|r| r.len() == 2 && !r.contains(&at("url2"))));
        // the user removes url2 since: its old bytes, which the clean-up never removed, are not
        // written back
        key.delete("url2").unwrap();
        let r = put_back(&values, removed.as_deref(), &keys).unwrap();
        assert_eq!(key.names(), ["url1", "url3"]);
        assert_eq!((r.written, r.not_removed), (2, 1), "{r:?}");
        assert!(r.words(part.title).contains("1 value the clean-up didn't remove was not written"));
        // a backup whose note is missing (an older Sprawl's): every value counts, still never
        // over one that is there
        key.set("url1", SZ, &utf16(r"E:\x")).unwrap();
        let r = put_back(&values, None, &keys).unwrap();
        assert_eq!(key.value("url1"), Some((SZ, utf16(r"E:\x"))));
        assert_eq!(key.value("url2"), Some((SZ, utf16(r"C:\b"))));
        assert_eq!((r.written, r.already, r.conflicts.len()), (1, 1, 1), "{r:?}");
    }

    /// A key whose order is there now and isn't the clean-up's gets nothing written, whatever
    /// that order names (even an order Sprawl can't read); a key with the clean-up's own order
    /// back, or none, is written as usual.
    #[test]
    fn a_key_whose_order_changed_gets_nothing() {
        let run = part("registry.explorer/runmru").unwrap();
        let values = vec![(run.key.to_string(), "z".to_string(), SZ, utf16("x")), (run.key.to_string(), "MRUList".to_string(), SZ, utf16("z"))];
        for order in [(SZ, utf16("q")), (DWORD, vec![1, 0, 0, 0]), (BINARY, vec![0xff, 0xff, 0xff, 0xff])] {
            let key = MemKey::with(&[("MRUList", order.0, &order.1)]);
            let keys: Vec<(String, &dyn KeyIo)> = vec![(run.key.to_string(), &key)];
            let r = put_back(&values, None, &keys).unwrap();
            assert_eq!((r.written, r.list_held, r.lists_changed.len()), (0, 2, 1), "{order:?}");
            assert!(key.value("z").is_none());
        }
        // no order there now: both go back
        let key = MemKey::default();
        let keys: Vec<(String, &dyn KeyIo)> = vec![(run.key.to_string(), &key)];
        assert_eq!(put_back(&values, None, &keys).unwrap().written, 2);
    }

    /// A backup goes into Sprawl's list pending, before any value is deleted. If which values
    /// went is never noted (the note failed, or Sprawl stopped before it), Put back writes
    /// nothing from it and says why; noted, it writes those values.
    #[test]
    fn a_removal_whose_record_never_completed_is_never_put_back() {
        let dir = test_dir();
        let part = part("registry.explorer/typedpaths").unwrap();
        let key = MemKey::with(&[("url1", SZ, &utf16(r"C:\a")), ("url2", SZ, &utf16(r"C:\b"))]);
        let keys: Vec<(String, &dyn KeyIo)> = vec![(part.key.to_string(), &key)];
        // the record of what went fails after the deletes
        let failing = |_: &Path, _: &Path, _: &[usize]| -> Result<(), String> { Err("the disk is full".into()) };
        let (done, problems, backup) = remove_values_noting(part, &read_mem(part, &key), &dir.0, None, &keys, &failing);
        let backup = backup.unwrap();
        let done = done.unwrap();
        assert!(done.removed == 2 && problems.iter().any(|p| p.contains("so Put back won't use it")), "{problems:?}");
        // the done row carries the record as it is, and offers no Put back for it
        assert_eq!(done.record, BackupRecord::Pending);
        assert!(!done.put_back_offered(), "no Put back on the done row for a record that failed");
        assert_eq!(restore_plan(&backup, None, &BackupRecord::Removed(vec![0, 1])).unwrap_err(), PENDING_WORDS, "nothing is put back");
        let list = backups_in(&dir.0);
        assert_eq!(list.iter().find(|b| b.path == backup).map(|b| b.record.clone()), Some(BackupRecord::Pending));
        assert_eq!(put_back_question(list.iter().find(|b| b.path == backup).unwrap()), Err(PENDING_WORDS.to_string()), "Settings doesn't offer it");
        assert_eq!(backup_label(list.iter().find(|b| b.path == backup).unwrap()), "record incomplete");
        // a backup written, then Sprawl stopped before any record: the same
        let stopped = write_backup(part, &[(part.key.to_string(), "url9".into(), SZ, utf16("x"))], &dir.0).unwrap();
        assert_eq!(restore_plan(&stopped, None, &BackupRecord::Removed(vec![0])).unwrap_err(), PENDING_WORDS);
        // noted: it is put back as usual
        let key = MemKey::with(&[("url1", SZ, &utf16(r"C:\a"))]);
        let keys: Vec<(String, &dyn KeyIo)> = vec![(part.key.to_string(), &key)];
        let (noted_done, _, noted) = remove_values(part, &read_mem(part, &key), &dir.0, None, &keys);
        assert!(noted_done.is_some_and(|d| d.record == BackupRecord::Removed(vec![0]) && d.put_back_offered()));
        let noted = noted.unwrap();
        let (_, values, removed) = restore_plan(&noted, None, &listed(&dir.0, &noted)).unwrap();
        assert_eq!(removed.as_deref(), Some(&[0][..]));
        assert_eq!(put_back(&values, removed.as_deref(), &keys).unwrap().written, 1);
    }

    /// An older Sprawl's backup (no record in the list at all) is a full snapshot: listed as
    /// one, and Settings' question names it so with every value it holds. A recorded backup's
    /// question counts the values its clean-up removed, not all it holds.
    #[test]
    fn an_old_backup_is_named_a_full_snapshot_and_a_recorded_one_asks_with_its_count() {
        let dir = test_dir();
        let part = part("registry.explorer/typedpaths").unwrap();
        // three values backed up, one changed under the clean-up: two went
        let key = MemKey::with(&[("url1", SZ, &utf16(r"C:\a")), ("url2", SZ, &utf16(r"C:\b")), ("url3", SZ, &utf16(r"C:\c"))]);
        let keys: Vec<(String, &dyn KeyIo)> = vec![(part.key.to_string(), &key)];
        let mut values = read_mem(part, &key);
        values.sort();
        key.set("url2", SZ, &utf16("changed")).unwrap();
        let (_, _, backup) = remove_values(part, &values, &dir.0, None, &keys);
        let backup = backup.unwrap();
        let info = backups_in(&dir.0).into_iter().find(|b| b.path == backup).unwrap();
        assert_eq!(info.values, 3);
        assert_eq!(backup_label(&info), "2 values");
        assert_eq!(put_back_question(&info).unwrap(), "Write back the 2 values the clean-up removed from Typed paths in the address bar? Values written since stay.");
        // the same values backed up as an older Sprawl wrote them: no mark in the file, and no
        // record anywhere but its list entry
        let mut file: serde_json::Value = serde_json::from_slice(&std::fs::read(&backup).unwrap()).unwrap();
        assert_eq!(file["recorded"], serde_json::json!(true), "this Sprawl's backup says where its record is");
        file.as_object_mut().unwrap().remove("recorded");
        file["version"] = serde_json::json!(1);
        let old_name = format!("{PREFIX}0000000001-0d.json");
        remember(&dir.0, &old_name, &serde_json::to_vec(&file).unwrap(), part.id, 3);
        let old = dir.0.join(&old_name);
        let info = backups_in(&dir.0).into_iter().find(|b| b.path == old).unwrap();
        assert_eq!(info.record, BackupRecord::Snapshot);
        assert_eq!(backup_label(&info), "3 values (full snapshot)");
        let q = put_back_question(&info).unwrap();
        assert!(q.starts_with("This backup is from an older Sprawl and is a full snapshot of Typed paths in the address bar: all 3 values it had then"), "{q}");
        assert_eq!(restore_plan(&old, None, &info.record).unwrap().2, None, "every value counts");
    }

    /// The shape 1.0.16 reads `written.json` into, and writes back whole (v1.0.16 regclean.rs:
    /// `Manifest`, `ManifestFile`): no record field of any kind.
    #[derive(Serialize, Deserialize)]
    struct Released {
        version: u32,
        files: Vec<ReleasedFile>,
    }

    #[derive(Serialize, Deserialize)]
    struct ReleasedFile {
        name: String,
        sha256: String,
        part: String,
        values: usize,
    }

    /// What a 1.0.16 clean-up does to `written.json`: reads it (version 1 only), adds its own
    /// backup's entry, and writes the whole list back with its own fields only.
    fn released_clean_up(dir: &Path, own: Option<(&str, &[u8])>) {
        let mut m: Released = serde_json::from_slice(&std::fs::read(dir.join(MANIFEST)).unwrap()).unwrap();
        assert_eq!(m.version, 1, "1.0.16 reads only version 1");
        if let Some((name, bytes)) = own {
            crate::write_local(&dir.join(name), bytes, false).unwrap();
            m.files.push(ReleasedFile { name: name.into(), sha256: hash_hex(bytes), part: "registry.explorer/typedpaths".into(), values: 1 });
        }
        crate::write_local(&dir.join(MANIFEST), &serde_json::to_vec(&m).unwrap(), true).unwrap();
    }

    /// Round 5 #1: the removal record lives where 1.0.16 can't rewrite it. A 1.0.16 clean-up on
    /// the same profile rewrites `written.json` with no record at all: Put back of a recorded
    /// backup still writes only the values its clean-up removed, a pending one still refuses,
    /// and 1.0.16 itself reads the list this Sprawl writes. A backup this Sprawl wrote is never
    /// a full snapshot, even with its record gone.
    #[test]
    fn a_released_clean_up_rewriting_the_list_keeps_every_record() {
        let dir = test_dir();
        let part = part("registry.explorer/typedpaths").unwrap();
        // three values backed up, url2 changed under the clean-up: url1 and url3 went
        let key = MemKey::with(&[("url1", SZ, &utf16(r"C:\a")), ("url2", SZ, &utf16(r"C:\b")), ("url3", SZ, &utf16(r"C:\c"))]);
        let keys: Vec<(String, &dyn KeyIo)> = vec![(part.key.to_string(), &key)];
        let mut values = read_mem(part, &key);
        values.sort();
        key.set("url2", SZ, &utf16(r"C:\changed")).unwrap();
        let (done, _, recorded) = remove_values(part, &values, &dir.0, None, &keys);
        let (done, recorded) = (done.unwrap(), recorded.unwrap());
        assert_eq!(done.record, BackupRecord::Removed(vec![0, 2]));
        // a second clean-up whose record never completed
        let other = MemKey::with(&[("url7", SZ, &utf16(r"C:\x"))]);
        let other_keys: Vec<(String, &dyn KeyIo)> = vec![(part.key.to_string(), &other)];
        let failing = |_: &Path, _: &Path, _: &[usize]| -> Result<(), String> { Err("the disk is full".into()) };
        let (_, _, pending) = remove_values_noting(part, &read_mem(part, &other), &dir.0, None, &other_keys, &failing);
        let pending = pending.unwrap();
        // the list this Sprawl wrote is exactly 1.0.16's: no record field in it
        let text = String::from_utf8(std::fs::read(dir.0.join(MANIFEST)).unwrap()).unwrap();
        assert!(!text.contains("removed") && !text.contains("pending"), "{text}");
        // 1.0.16 cleans up on the same profile: it reads the list, adds its own, writes it back
        let own = br#"{"version":1,"part":"registry.explorer/typedpaths","when":2,"values":[{"key":"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\TypedPaths","name":"url9","kind":1,"data":"7800"}]}"#;
        let own_name = format!("{PREFIX}0000000002-0e.json");
        released_clean_up(&dir.0, Some((&own_name, own)));
        // every record kept: the recorded backup, the pending one, and 1.0.16's own a snapshot
        assert_eq!(listed(&dir.0, &recorded), BackupRecord::Removed(vec![0, 2]));
        assert_eq!(listed(&dir.0, &pending), BackupRecord::Pending);
        assert_eq!(listed(&dir.0, &dir.0.join(&own_name)), BackupRecord::Snapshot);
        // the user cleared url2 since: Put back writes url1 and url3 back, never url2
        key.delete("url2").unwrap();
        let (_, values, removed) = restore_plan(&recorded, Some(part.id), &done.record).unwrap();
        let r = put_back(&values, removed.as_deref(), &keys).unwrap();
        assert_eq!(key.names(), ["url1", "url3"]);
        assert_eq!((r.written, r.not_removed), (2, 1), "{r:?}");
        // the pending one still refuses, whatever it is offered with
        for shown in [BackupRecord::Snapshot, BackupRecord::Removed(vec![0])] {
            assert_eq!(restore_plan(&pending, Some(part.id), &shown).unwrap_err(), PENDING_WORDS);
        }
        // the record file gone too: a backup this Sprawl wrote says so itself, so it is held
        // as pending, never put back as a full snapshot
        std::fs::remove_file(dir.0.join(RECORDS)).unwrap();
        // (round 6 #9: Settings lists it as pending, from the file itself, and offers no Put back)
        assert_eq!(listed(&dir.0, &recorded), BackupRecord::Pending);
        let info = backups_in(&dir.0).into_iter().find(|b| b.path == recorded).unwrap();
        assert!(!put_back_offered(&info) && backup_label(&info) == "record incomplete");
        assert_eq!(restore_plan(&recorded, Some(part.id), &BackupRecord::Snapshot).unwrap_err(), PENDING_WORDS);
        // and 1.0.16 still reads and writes the list after all of this
        released_clean_up(&dir.0, None);
    }

    /// The shape 1.0.16 reads a backup file into (v1.0.16 regclean.rs: `Backup`).
    #[derive(Deserialize)]
    struct ReleasedBackup {
        version: u32,
        #[allow(dead_code)]
        part: String,
        #[allow(dead_code)]
        when: u64,
        #[allow(dead_code)]
        values: Vec<serde_json::Value>,
    }

    /// 1.0.16's own check before its Put back writes anything (v1.0.16 regclean.rs:406).
    fn released_accepts(bytes: &[u8]) -> Result<(), String> {
        let b: ReleasedBackup = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if b.version != 1 {
            return Err(format!("this backup is from another version of Sprawl ({})", b.version));
        }
        Ok(())
    }

    /// Round 6 #1: a new backup's payload is version 2, which the released 1.0.16 refuses (it
    /// would write every value back, record or not); this Sprawl puts it back as before, and
    /// still puts back an older Sprawl's version 1. `written.json` stays version 1.
    #[test]
    fn a_new_backup_is_version_2_and_the_released_put_back_refuses_it() {
        let dir = test_dir();
        let part = part("registry.explorer/typedpaths").unwrap();
        let key = MemKey::with(&[("url1", SZ, &utf16(r"C:\a"))]);
        let keys: Vec<(String, &dyn KeyIo)> = vec![(part.key.to_string(), &key)];
        let (done, _, backup) = remove_values(part, &read_mem(part, &key), &dir.0, None, &keys);
        let (done, backup) = (done.unwrap(), backup.unwrap());
        let bytes = std::fs::read(&backup).unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["version"], serde_json::json!(2));
        assert!(released_accepts(&bytes).unwrap_err().contains("another version of Sprawl (2)"));
        let (_, values, removed) = restore_plan(&backup, Some(part.id), &done.record).unwrap();
        assert_eq!(put_back(&values, removed.as_deref(), &keys).unwrap().written, 1);
        // the list itself is still the version 1.0.16 reads
        released_clean_up(&dir.0, None);
        // an older Sprawl's version 1 backup: both read it
        let old = br#"{"version":1,"part":"registry.explorer/typedpaths","when":2,"values":[]}"#;
        assert!(released_accepts(old).is_ok());
        let old_name = format!("{PREFIX}0000000002-0f.json");
        remember(&dir.0, &old_name, old, part.id, 0);
        assert!(restore_plan(&dir.0.join(&old_name), Some(part.id), &BackupRecord::Snapshot).is_ok());
    }

    /// Round 6 #4: a backup a released writer dropped from `written.json` (it wrote back a list
    /// it read before this Sprawl's entry went in) is still found from its own record: listed
    /// with it, and put back by it.
    #[test]
    fn a_backup_dropped_from_the_list_is_found_from_its_record() {
        let dir = test_dir();
        let part = part("registry.explorer/typedpaths").unwrap();
        released_clean_up_seed(&dir.0);
        let before = std::fs::read(dir.0.join(MANIFEST)).unwrap();
        let key = MemKey::with(&[("url1", SZ, &utf16(r"C:\a")), ("url2", SZ, &utf16(r"C:\b"))]);
        let keys: Vec<(String, &dyn KeyIo)> = vec![(part.key.to_string(), &key)];
        let (done, _, backup) = remove_values(part, &read_mem(part, &key), &dir.0, None, &keys);
        let (done, backup) = (done.unwrap(), backup.unwrap());
        // the released writer publishes the list it read before
        crate::write_local(&dir.0.join(MANIFEST), &before, true).unwrap();
        assert!(!String::from_utf8(std::fs::read(dir.0.join(MANIFEST)).unwrap()).unwrap().contains(backup.file_name().unwrap().to_str().unwrap()));
        let info = backups_in(&dir.0).into_iter().find(|b| b.path == backup).expect("listed from its record");
        assert_eq!((info.values, info.record.clone()), (2, BackupRecord::Removed(vec![0, 1])));
        let (_, values, removed) = restore_plan(&backup, Some(part.id), &done.record).unwrap();
        assert_eq!(put_back(&values, removed.as_deref(), &keys).unwrap().written, 2);
    }

    /// An empty `written.json`, as a released 1.0.16 leaves it before any clean-up of its own.
    fn released_clean_up_seed(dir: &Path) {
        crate::write_local(&dir.join(MANIFEST), br#"{"version":1,"files":[]}"#, true).unwrap();
    }

    /// Round 6 #7: a record an earlier build of the port kept in `written.json` itself moves into
    /// `removals.json` under the lists' lock, so a released 1.0.16 rewriting the list can't erase
    /// it; the list keeps 1.0.16's fields only.
    #[test]
    fn an_inline_record_moves_to_the_record_file() {
        let dir = test_dir();
        let part = part("registry.explorer/typedpaths").unwrap();
        let body = br#"{"version":1,"part":"registry.explorer/typedpaths","when":3,"values":[]}"#;
        let name = format!("{PREFIX}0000000003-1a.json");
        remember(&dir.0, &name, body, part.id, 2);
        let mut m = read_manifest(&dir.0).unwrap();
        m.files[0].removed = Some(vec![1]);
        save_manifest(&dir.0, &m).unwrap();
        let path = dir.0.join(&name);
        assert_eq!(listed(&dir.0, &path), BackupRecord::Removed(vec![1]));
        // the next write of the lists (here a prune) moves it
        prune(&dir.0, None);
        let text = String::from_utf8(std::fs::read(dir.0.join(MANIFEST)).unwrap()).unwrap();
        assert!(!text.contains("removed") && !text.contains("pending"), "{text}");
        assert!(read_records(&dir.0).unwrap().files.iter().any(|r| r.name == name && r.removed == Some(vec![1])));
        // a released clean-up rewrites the list: the record stays
        released_clean_up(&dir.0, None);
        assert_eq!(listed(&dir.0, &path), BackupRecord::Removed(vec![1]));
    }

    /// Round 8 (Fable): a Put back that wrote some values and left others (written over since,
    /// or a list whose order changed) is not done; one that wrote them all is; one that wrote
    /// nothing is neither.
    #[test]
    fn a_partial_put_back_is_not_done() {
        let all = Restored { written: 2, ..Restored::default() };
        assert!(all.finished() && !all.left_some() && !all.words("P").contains("still offered"));
        let conflict = Restored { written: 1, conflicts: vec!["K\\a".into()], ..Restored::default() };
        assert!(!conflict.finished() && conflict.left_some() && conflict.words("P").ends_with("so its Put back is still offered."));
        let list = Restored { written: 1, lists_changed: vec!["K".into()], ..Restored::default() };
        assert!(!list.finished() && list.left_some());
        let none = Restored { conflicts: vec!["K\\a".into()], ..Restored::default() };
        assert!(!none.finished() && !none.left_some() && none.wrote_nothing());
    }

    /// Round 5 #1: Put back is bound to the record it was offered with. A record that grew past
    /// the one shown (another backup's record, or a snapshot where values were counted) writes
    /// nothing; the same record or a narrower one goes.
    #[test]
    fn put_back_refuses_a_record_that_grew_past_the_one_shown() {
        let went = |v: &[usize]| BackupRecord::Removed(v.to_vec());
        assert_eq!(bound_record(went(&[0, 2]), &went(&[0, 2])), Ok(Some(vec![0, 2])));
        assert_eq!(bound_record(went(&[2]), &went(&[0, 2])), Ok(Some(vec![2])), "narrower: only what both name");
        assert_eq!(bound_record(went(&[0, 1, 2]), &went(&[0, 2])), Err(GROWN_WORDS.to_string()));
        assert_eq!(bound_record(BackupRecord::Snapshot, &went(&[0, 2])), Err(GROWN_WORDS.to_string()), "a snapshot is every value");
        assert_eq!(bound_record(went(&[0]), &BackupRecord::Snapshot), Ok(Some(vec![0])));
        assert_eq!(bound_record(BackupRecord::Snapshot, &BackupRecord::Snapshot), Ok(None));
        assert_eq!(bound_record(BackupRecord::Pending, &went(&[0])), Err(PENDING_WORDS.to_string()));
        assert_eq!(bound_record(went(&[0]), &BackupRecord::Pending), Err(PENDING_WORDS.to_string()));
        // through Put back's plan: a record changed on disk since the row was shown
        let dir = test_dir();
        let part = part("registry.explorer/typedpaths").unwrap();
        let key = MemKey::with(&[("url1", SZ, &utf16(r"C:\a")), ("url2", SZ, &utf16(r"C:\b"))]);
        let keys: Vec<(String, &dyn KeyIo)> = vec![(part.key.to_string(), &key)];
        let mut values = read_mem(part, &key);
        values.sort();
        key.set("url2", SZ, &utf16("changed")).unwrap();
        let (done, _, backup) = remove_values(part, &values, &dir.0, None, &keys);
        let (done, backup) = (done.unwrap(), backup.unwrap());
        assert_eq!(done.record, went(&[0]));
        note_removed(&dir.0, &backup, &[0, 1]).unwrap();
        assert_eq!(restore_plan(&backup, Some(part.id), &done.record).unwrap_err(), GROWN_WORDS);
    }

    /// Round 5 #2: Sprawl's lists are read and written under one lock: clean-ups finishing
    /// together (here four, three backups each) leave every backup listed with its complete
    /// record. The lock waits about 10 s; on a loaded machine a writer can still find the lists
    /// busy, which is the safe outcome production gives (a backup that couldn't be listed is
    /// removed and its clean-up removes nothing; a record that couldn't be noted stays pending,
    /// and Put back won't use it). Such a writer is accepted only with that outcome; any other
    /// error, an entry lost, or a record undone by another writer fails.
    #[test]
    fn writers_finishing_together_keep_every_backup_complete() {
        const WRITERS: usize = 4;
        const ROUNDS: usize = 3;
        let dir = test_dir();
        let part = part("registry.explorer/runmru").unwrap();
        let busy = |e: &str| e.contains("is busy");
        let threads: Vec<_> = (0..WRITERS)
            .map(|t| {
                let dir = dir.0.clone();
                std::thread::spawn(move || {
                    // (path, its record was noted)
                    let mut made = Vec::new();
                    let mut unlisted = 0;
                    for i in 0..ROUNDS {
                        let values = vec![(part.key.to_string(), format!("v{t}-{i}"), SZ, utf16("x"))];
                        let path = match write_backup(part, &values, &dir) {
                            Ok(p) => p,
                            Err(e) if busy(&e) => {
                                unlisted += 1;
                                continue;
                            }
                            Err(e) => return Err(format!("backup {t}-{i}: {e}")),
                        };
                        let noted = match note_removed(&dir, &path, &[0]) {
                            Ok(()) => true,
                            Err(e) if busy(&e) => false,
                            Err(e) => return Err(format!("record {t}-{i}: {e}")),
                        };
                        prune(&dir, Some(&path));
                        made.push((path, noted));
                    }
                    Ok::<_, String>((made, unlisted))
                })
            })
            .collect();
        let (mut made, mut unlisted) = (Vec::new(), 0);
        for t in threads {
            let (m, u) = t.join().unwrap().unwrap();
            made.extend(m);
            unlisted += u;
        }
        assert_eq!(made.len() + unlisted, WRITERS * ROUNDS);
        assert!(made.iter().any(|(_, noted)| *noted), "no writer got through");
        let list = backups_in(&dir.0);
        for (p, noted) in &made {
            let want = if *noted { BackupRecord::Removed(vec![0]) } else { BackupRecord::Pending };
            assert_eq!(list.iter().find(|b| &b.path == p).map(|b| b.record.clone()), Some(want), "{}", p.display());
        }
        assert_eq!(list.len(), made.len(), "only the backups written are listed");
        // a backup that couldn't be listed left no file behind
        let files = std::fs::read_dir(&dir.0).unwrap().flatten().filter(|e| e.file_name().to_str().is_some_and(|n| backup_stamp(n).is_some())).count();
        assert_eq!(files, made.len());
    }

    /// Round 5 #5: Put back picks the keys to open before it opens (or makes) any: only those
    /// holding a value its clean-up removed. An empty record opens none, and a key none of whose
    /// values went is never asked for.
    #[test]
    fn put_back_opens_only_the_keys_it_writes() {
        let docs = part("registry.explorer/recentdocs").unwrap();
        let sub = format!(r"{}\docx", docs.key);
        let checked = vec![
            (docs.key.to_string(), "0".to_string(), SZ, utf16("a")),
            (sub.clone(), "0".to_string(), SZ, utf16("b")),
            (sub.clone(), "1".to_string(), SZ, utf16("c")),
        ];
        assert!(keys_to_open(docs, &checked, Some(&[])).is_empty(), "nothing removed: no key");
        assert_eq!(keys_to_open(docs, &checked, Some(&[0])), [docs.key.to_string()], "the subkey isn't opened or made");
        assert_eq!(keys_to_open(docs, &checked, Some(&[2])), [docs.key.to_string(), sub.clone()], "its parent first, for the walk");
        assert_eq!(keys_to_open(docs, &checked, None), [docs.key.to_string(), sub.clone()]);
        // an empty record returns before any key is opened: under a root no key can be made at
        // (a name longer than Windows allows), an open would fail, so Ok means none was tried
        let root = format!(r"Software\SprawlTest-{}", "x".repeat(300));
        let r = restore_checked(docs, checked.clone(), Some(&[]), &root).unwrap();
        assert_eq!((r.written, r.not_removed), (0, 3));
        // the writes, through only the part's key: the subkey's values were not removed
        let key = MemKey::default();
        let keys: Vec<(String, &dyn KeyIo)> = vec![(docs.key.to_string(), &key)];
        let r = put_back(&checked, Some(&[0]), &keys).unwrap();
        assert_eq!((r.written, r.not_removed), (1, 2), "{r:?}");
    }

    /// A key under HKCU\Software\SprawlTest-<random> for one test, removed when it goes out of
    /// scope, also when the test fails part way.
    struct TestKey(String);

    impl Drop for TestKey {
        fn drop(&mut self) {
            delete_tree(&self.0);
        }
    }

    fn test_root() -> String {
        format!(r"Software\SprawlTest-{}", crate::store::nonce())
    }

    /// A folder for one test's backups, removed when it goes out of scope.
    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn test_dir() -> TestDir {
        let d = std::env::temp_dir().join(format!("sprawl-regbackup-{}", crate::store::nonce()));
        let dir = TestDir(d);
        std::fs::create_dir_all(&dir.0).unwrap();
        dir
    }

    /// Open a key of any kind, links included, as the link itself.
    fn open_any_handle(path: &str, sam: u32) -> Option<Handle> {
        let mut base: HKEY = HKCU;
        let mut keep: Option<Handle> = None;
        for seg in path.split('\\').filter(|s| !s.is_empty()) {
            let w = wide(seg);
            let mut h: HKEY = std::ptr::null_mut();
            let r = unsafe { RegOpenKeyExW(base, w.as_ptr(), REG_OPTION_OPEN_LINK, sam, &mut h) };
            if r != 0 {
                return None;
            }
            let handle = Handle(h);
            base = handle.0;
            keep = Some(handle);
        }
        keep
    }

    /// Delete `h` and everything under it, children first, through handles: a link key is
    /// deleted as itself, never through its target. False when Windows refused a delete.
    fn delete_handle(h: Handle) -> bool {
        let mut ok = true;
        for n in subkey_names(&h) {
            if let Some(c) = open_any_handle_at(&h, &n) {
                ok &= delete_handle(c);
            }
        }
        let status = unsafe { NtDeleteKey(h.0) };
        if status != 0 {
            println!("NtDeleteKey failed: status {status:#x}");
            ok = false;
        }
        ok
    }

    fn open_any_handle_at(parent: &Handle, name: &str) -> Option<Handle> {
        let w = wide(name);
        let mut h: HKEY = std::ptr::null_mut();
        let r = unsafe { RegOpenKeyExW(parent.0, w.as_ptr(), REG_OPTION_OPEN_LINK, KEY_ALL_ACCESS, &mut h) };
        (r == 0).then_some(Handle(h))
    }

    fn subkey_names(h: &Handle) -> Vec<String> {
        let mut out = Vec::new();
        let mut name = vec![0u16; 512];
        for i in 0..100_000u32 {
            let mut nlen = name.len() as u32;
            let r = unsafe { RegEnumKeyExW(h.0, i, name.as_mut_ptr(), &mut nlen, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
            if r != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..nlen as usize]));
        }
        out
    }

    fn delete_tree(path: &str) {
        if let Some(h) = open_any_handle(path, KEY_ALL_ACCESS) {
            if !delete_handle(h) {
                println!("a test key was left behind: {path}");
            }
        }
    }

    fn set_in(root: &str, key: &str, name: &str, kind: u32, data: &[u8]) {
        let mut created = 0;
        let chain = ensure_chain(&full_segments(root, key), KEY_EDIT, &mut created).unwrap();
        let h = chain.last().unwrap();
        let n = wide(name);
        let r = unsafe { RegSetValueExW(h.0, n.as_ptr(), 0, kind, data.as_ptr(), data.len() as u32) };
        assert_eq!(r, 0, "couldn't write a test value");
    }

    fn values_of(root: &str, key: &str) -> Vec<(String, u32, Vec<u8>)> {
        let chain = open_chain(&full_segments(root, key), KEY_READ).unwrap().expect("the test key");
        read_values(chain.last().unwrap()).unwrap()
    }

    /// Every value name in `key`, whatever its type (a test of a type read_values refuses).
    fn raw_names(root: &str, key: &str) -> Vec<String> {
        let chain = open_chain(&full_segments(root, key), KEY_READ).unwrap().expect("the test key");
        let h = chain.last().unwrap();
        let mut out = Vec::new();
        let mut name = vec![0u16; 16_384];
        let mut data = vec![0u8; 1024];
        for i in 0..1000u32 {
            let mut nlen = name.len() as u32;
            let mut dlen = data.len() as u32;
            let mut kind = 0u32;
            let r = unsafe { RegEnumValueW(h.0, i, name.as_mut_ptr(), &mut nlen, std::ptr::null(), &mut kind, data.as_mut_ptr(), &mut dlen) };
            if r != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..nlen as usize]));
        }
        out
    }

    fn one(values: &[(String, u32, Vec<u8>)], name: &str) -> (u32, Vec<u8>) {
        let v = values.iter().find(|(n, _, _)| n == name).unwrap_or_else(|| panic!("{name} is not there: {values:?}"));
        (v.1, v.2.clone())
    }

    const SZ: u32 = 1;
    const BINARY: u32 = 3;
    const DWORD: u32 = 4;
    const EXPAND: u32 = 2;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(|c| c.to_le_bytes()).chain([0, 0]).collect()
    }

    /// A backup goes into Sprawl's folder before a value does, and holds every value's exact
    /// type and bytes; the key itself stays.
    #[test]
    fn the_backup_is_written_before_anything_is_removed() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let dir = test_dir();
        let part = part("registry.explorer/runmru").unwrap();
        set_in(&root, part.key, "a", SZ, &utf16("notepad"));
        set_in(&root, part.key, "MRUListEx", BINARY, &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
        assert_eq!(read_all(part, &root).unwrap().len(), 2);

        let (done, problems) = remove_in(part, &root, &dir.0);
        assert!(problems.is_empty(), "{problems:?}");
        let done = done.unwrap();
        assert_eq!((done.removed, done.part.as_str()), (2, part.id));
        assert!(done.backup.starts_with(&dir.0) && done.backup.exists());
        // the backup holds both values, under the fixed key, as the exact bytes
        let backup = read_backup(&done.backup).unwrap();
        // this Sprawl's version (the released 1.0.16 refuses it), its record in Sprawl's own file
        assert_eq!((backup.version, backup.part.as_str(), backup.values.len()), (BACKUP_VERSION, part.id, 2));
        assert!(backup.is_recorded());
        let mut names: Vec<&str> = backup.values.iter().map(|v| v.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["MRUListEx", "a"], "each value once, by its own name");
        for v in &backup.values {
            assert_eq!(v.key, part.key);
            let original = if v.name == "a" { (SZ, utf16("notepad")) } else { (BINARY, vec![0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]) };
            assert_eq!((v.kind, unhex(&v.data).unwrap()), original, "{}", v.name);
        }
        // every value is gone, the key is not
        assert!(read_all(part, &root).unwrap().is_empty());
        assert!(key_exists(&root, part.key));
    }

    /// Ten backups stamped later than the new one can't prune it away: it is protected, and
    /// the values go with it intact.
    #[test]
    fn ten_later_dated_backups_do_not_prune_the_new_one() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let dir = test_dir();
        let part = part("registry.explorer/typedpaths").unwrap();
        set_in(&root, part.key, "url1", SZ, &utf16(r"C:\Users\sam\Documents"));
        let later = now() + 1000;
        for i in 0..10 {
            let p = dir.0.join(format!("{PREFIX}{:010}-{:x}.json", later + i, i));
            crate::write_local(&p, br#"{"version":1,"part":"registry.explorer/typedpaths","when":1,"values":[]}"#, false).unwrap();
        }
        let (done, problems) = remove_in(part, &root, &dir.0);
        assert!(problems.is_empty(), "{problems:?}");
        let done = done.unwrap();
        assert_eq!(done.removed, 1);
        // the new backup is still there, readable, and holds the value that went
        let read = read_backup(&done.backup).unwrap();
        assert_eq!((read.part.as_str(), read.values.len()), (part.id, 1));
        assert_eq!(unhex(&read.values[0].data).unwrap(), utf16(r"C:\Users\sam\Documents"));
        assert_eq!(shaped_count(&dir.0), 11, "the ten later ones and the new one");
        assert!(read_all(part, &root).unwrap().is_empty());
    }

    /// Prune keeps the ten newest by their parsed stamp, never the file it is given, and leaves
    /// a file it can't remove (it still counts as kept). A future stamp is never "young".
    #[test]
    fn prune_keeps_ten_by_stamp_and_never_the_new_one() {
        let dir = test_dir();
        let body = br#"{"version":1,"part":"registry.explorer/runmru","when":1,"values":[]}"#;
        let mut made = Vec::new();
        for i in 0..12u64 {
            let name = format!("{PREFIX}{:010}-{:x}.json", 1000 + i * 1000, i);
            remember(&dir.0, &name, body, "registry.explorer/runmru", 0);
            made.push(dir.0.join(name));
        }
        let new_name = format!("{PREFIX}0000000500-aa.json");
        remember(&dir.0, &new_name, body, "registry.explorer/runmru", 0);
        let new = dir.0.join(&new_name);
        // a folder of the backup shape that can't be removed, and is not in the list
        let folder = dir.0.join(format!("{PREFIX}0000000000-bb.json"));
        std::fs::create_dir(&folder).unwrap();
        prune_with(&dir.0, Some(&new), || 20_000);
        assert!(new.exists(), "the backup just written stays");
        assert!(folder.exists(), "a file outside the list is never removed");
        // ten are kept in all, the new one among them: three of the twelve go
        assert!(!made[0].exists() && !made[1].exists() && !made[2].exists(), "the three oldest go");
        assert!(made[3..].iter().all(|p| p.exists()), "the nine newest stay, with the new one");
        assert_eq!(shaped_count(&dir.0), 11, "nine + the new one + the folder");
        // the list lost exactly the three that went
        let m = read_manifest(&dir.0).unwrap();
        assert_eq!(m.files.len(), 10, "nine + the new one");
        let names: Vec<&str> = m.files.iter().map(|e| e.name.as_str()).collect();
        for p in &made[..3] {
            assert!(!names.contains(&p.file_name().unwrap().to_str().unwrap()));
        }
    }

    /// Prune only touches files in Sprawl's list: ten planted, shape-named, future-stamped files
    /// leave every real backup alone, and a list entry whose file is gone is dropped.
    #[test]
    fn prune_ignores_files_outside_the_list() {
        let dir = test_dir();
        let body = br#"{"version":1,"part":"registry.explorer/runmru","when":1,"values":[]}"#;
        let real_name = format!("{PREFIX}{:010}-01.json", 1_000_000_000u64);
        remember(&dir.0, &real_name, body, "registry.explorer/runmru", 0);
        let real = dir.0.join(&real_name);
        for i in 0..10u64 {
            let p = dir.0.join(format!("{PREFIX}{:010}-{:02x}.json", 9_000_000_000u64 + i, i));
            crate::write_local(&p, body, false).unwrap();
        }
        // a listed backup whose file someone deleted
        let mut m = read_manifest(&dir.0).unwrap();
        m.files.push(ManifestFile { name: format!("{PREFIX}{:010}-99.json", 5), sha256: "00".into(), part: "registry.explorer/runmru".into(), values: 0, removed: None, pending: false });
        save_manifest(&dir.0, &m).unwrap();
        prune(&dir.0, Some(&real));
        assert!(real.exists(), "the real backup survives");
        assert_eq!(shaped_count(&dir.0), 11, "the real one and the ten planted ones");
        let m = read_manifest(&dir.0).unwrap();
        assert_eq!(m.files.len(), 1, "only the real backup is listed");
        assert_eq!(m.files[0].name, real_name);
    }

    /// A list that can't be read is never treated as empty: nothing is removed, and the list is
    /// left exactly as it is.
    #[test]
    fn an_unreadable_list_holds_the_part() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let dir = test_dir();
        let part = part("registry.explorer/runmru").unwrap();
        set_in(&root, part.key, "a", SZ, &utf16("notepad"));
        let garbage = b"this is not a list";
        crate::write_local(&dir.0.join(MANIFEST), garbage, true).unwrap();
        let (done, problems) = remove_in(part, &root, &dir.0);
        assert!(done.is_none(), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("nothing was removed") && p.contains("list of backups")), "{problems:?}");
        assert_eq!(read_all(part, &root).unwrap().len(), 1, "the value is still there");
        assert_eq!(std::fs::read(dir.0.join(MANIFEST)).unwrap(), garbage, "the list is untouched");
        assert_eq!(shaped_count(&dir.0), 0, "the backup that couldn't be listed was removed");
        // prune leaves it alone too, rather than rewriting an empty list
        prune(&dir.0, None);
        assert_eq!(std::fs::read(dir.0.join(MANIFEST)).unwrap(), garbage);
    }

    /// A backup that can't be written means nothing is deleted, with the reason.
    #[test]
    fn nothing_is_removed_when_the_backup_cannot_be_written() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let dir = test_dir();
        let part = part("registry.explorer/typedpaths").unwrap();
        set_in(&root, part.key, "url1", SZ, &utf16(r"C:\Users\sam\Documents"));
        // a plain file where the backup folder should be
        let blocked = dir.0.join("blocked");
        std::fs::write(&blocked, b"not a folder").unwrap();
        let (done, problems) = remove_in(part, &root, &blocked);
        assert!(done.is_none());
        assert!(problems.iter().any(|p| p.contains("backup") && p.contains("nothing was removed")), "{problems:?}");
        let left = read_all(part, &root).unwrap();
        assert_eq!(left.len(), 1, "the value must still be there");
        assert!(key_exists(&root, part.key));
    }

    /// A backup puts back the same types and bytes, the per-file-type subkeys included, and
    /// creates any subkey that is not there any more. It won't put back another part's backup.
    #[test]
    fn restore_puts_back_the_same_type_and_bytes() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let dir = test_dir();
        let part = part("registry.explorer/recentdocs").unwrap();
        set_in(&root, part.key, "MRUListEx", BINARY, &[1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
        set_in(&root, part.key, "0", SZ, &utf16("report.docx"));
        set_in(&root, &format!(r"{}\docx", part.key), "0", SZ, &utf16("report.docx"));
        set_in(&root, &format!(r"{}\docx", part.key), "MRUListEx", BINARY, &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
        set_in(&root, &format!(r"{}\Folder", part.key), "0", SZ, &utf16(r"C:\Users\sam\Documents"));
        set_in(&root, part.key, "flag", DWORD, &7u32.to_le_bytes());
        set_in(&root, part.key, "old", EXPAND, &utf16(r"%USERPROFILE%\Documents"));
        let before = values_of(&root, part.key);
        assert_eq!(read_all(part, &root).unwrap().len(), 7);
        assert_eq!(count_in(part, &root), 7);

        let (done, problems) = remove_in(part, &root, &dir.0);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(done.unwrap().removed, 7);
        assert!(read_all(part, &root).unwrap().is_empty());
        // parent keys, subkeys included, stay
        assert!(key_exists(&root, part.key));
        assert!(key_exists(&root, &format!(r"{}\docx", part.key)));
        assert!(key_exists(&root, &format!(r"{}\Folder", part.key)));

        let path = dir.0.read_dir().unwrap().map(|e| e.unwrap().path()).find(|p| backup_stamp(&p.file_name().unwrap().to_string_lossy()).is_some()).unwrap();
        // another part's backup is refused
        assert!(restore_in(&path, &root, Some("registry.explorer/runmru"), &BackupRecord::Snapshot).unwrap_err().contains("not registry.explorer/runmru"));
        assert_eq!(restore_in(&path, &root, Some(part.id), &BackupRecord::Snapshot).unwrap().written, 7);
        let after = values_of(&root, part.key);
        for name in ["MRUListEx", "0", "flag", "old"] {
            assert_eq!(one(&after, name), one(&before, name), "{name}");
        }
        let sub = values_of(&root, &format!(r"{}\docx", part.key));
        assert_eq!(one(&sub, "0"), (SZ, utf16("report.docx")));
        assert_eq!(one(&sub, "MRUListEx"), (BINARY, vec![0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]));
        let folder = values_of(&root, &format!(r"{}\Folder", part.key));
        assert_eq!(one(&folder, "0"), (SZ, utf16(r"C:\Users\sam\Documents")));
    }

    /// A backup that names a key outside the fixed list is refused whole, before anything is
    /// written; so is a subkey under a part that keeps none; and so is a file not in Sprawl's
    /// list of backups it wrote. Each is refused in the test's form (no part expected, the
    /// record shown as a snapshot) and in the form Put back calls it (Fable on PR 24: the part
    /// the row names, and the row's record of what went).
    #[test]
    fn restore_refuses_a_key_outside_the_list() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let dir = test_dir();
        let part = part("registry.explorer/runmru").unwrap();
        set_in(&root, part.key, "a", SZ, &utf16("notepad"));
        let (_, problems) = remove_in(part, &root, &dir.0);
        assert!(problems.is_empty(), "{problems:?}");
        let path = dir.0.read_dir().unwrap().map(|e| e.unwrap().path()).find(|p| backup_stamp(&p.file_name().unwrap().to_string_lossy()).is_some()).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        // the crafted files are listed and recorded as a completed clean-up's are (version 2,
        // its record in Sprawl's own file, which value went noted): the record check passes, so
        // each refusal below is the one it is about. The same payload unchanged is taken
        remember_done(&dir.0, "good.json", &bytes, part.id, 1, &[0]);
        assert!(restore_plan(&dir.0.join("good.json"), Some(part.id), &BackupRecord::Removed(vec![0])).is_ok(), "a crafted backup passes the record check");
        // refused in both forms: what each said, the test's form first
        let refused = |path: &Path| -> [String; 2] {
            [
                restore_in(path, &root, None, &BackupRecord::Snapshot).unwrap_err(),
                restore_in(path, &root, Some(part.id), &BackupRecord::Removed(vec![0])).unwrap_err(),
            ]
        };
        let mut backup: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(backup["version"], serde_json::json!(BACKUP_VERSION));
        backup["values"][0]["key"] = serde_json::json!(r"Software\Microsoft\Windows\CurrentVersion\Run");
        remember_done(&dir.0, "bad.json", &serde_json::to_vec(&backup).unwrap(), part.id, 1, &[0]);
        for err in refused(&dir.0.join("bad.json")) {
            assert!(err.contains("not one of the fixed keys") && err.contains("nothing was put back"), "{err}");
        }
        // the fixed key is still empty: the refused file wrote nothing anywhere
        assert!(read_all(part, &root).unwrap().is_empty());

        // a subkey under a part that has none
        assert!(!part.subkeys);
        let mut backup: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        backup["values"][0]["key"] = serde_json::json!(format!(r"{}\sub", part.key));
        remember_done(&dir.0, "bad2.json", &serde_json::to_vec(&backup).unwrap(), part.id, 1, &[0]);
        for err in refused(&dir.0.join("bad2.json")) {
            assert!(err.contains("not one of the fixed keys") && err.contains("nothing was put back"), "{err}");
        }
        assert!(read_all(part, &root).unwrap().is_empty());

        // a part Sprawl doesn't know
        let mut backup: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        backup["part"] = serde_json::json!("registry.explorer/passwords");
        remember_done(&dir.0, "bad3.json", &serde_json::to_vec(&backup).unwrap(), "registry.explorer/passwords", 1, &[0]);
        for err in refused(&dir.0.join("bad3.json")) {
            assert!(err.contains("is not a registry part Sprawl knows"), "{err}");
        }
        assert!(read_all(part, &root).unwrap().is_empty());

        // a file of the backup shape that Sprawl never wrote
        let planted = dir.0.join(format!("{PREFIX}0000000001-cc.json"));
        crate::write_local(&planted, &bytes, false).unwrap();
        for err in refused(&planted) {
            assert!(err.contains("not one of the backups Sprawl wrote"), "{err}");
        }
        assert!(read_all(part, &root).unwrap().is_empty());
    }

    /// A backup changed after it was written is refused, and a planted file of the shape is not
    /// listed.
    #[test]
    fn a_changed_or_planted_backup_is_refused() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let dir = test_dir();
        let part = part("registry.explorer/runmru").unwrap();
        set_in(&root, part.key, "a", SZ, &utf16("notepad"));
        let (done, problems) = remove_in(part, &root, &dir.0);
        assert!(problems.is_empty(), "{problems:?}");
        let done = done.unwrap();
        let mut bytes = std::fs::read(&done.backup).unwrap();
        let len = bytes.len();
        bytes.truncate(len - 2);
        std::fs::write(&done.backup, &bytes).unwrap();
        let err = restore_in(&done.backup, &root, Some(part.id), &BackupRecord::Snapshot).unwrap_err();
        assert!(err.contains("changed since Sprawl wrote it"), "{err}");
        // a planted file of the backup shape gets no row
        let planted = dir.0.join(format!("{PREFIX}0000000001-dd.json"));
        crate::write_local(&planted, b"{}", false).unwrap();
        assert!(backups_in(&dir.0).iter().all(|b| b.path != planted));
        assert_eq!(backups_in(&dir.0).len(), 1, "only the one Sprawl wrote");
    }

    /// The compiled list: the six required lists, HKCU Explorer only, and none of the names that
    /// are never cleaned.
    #[test]
    fn the_list_holds_only_allowed_keys() {
        assert_eq!(PARTS.len(), 6);
        let explorer = r"Software\Microsoft\Windows\CurrentVersion\Explorer";
        let wanted = ["RunMRU", "TypedPaths", "WordWheelQuery", r"ComDlg32\OpenSavePidlMRU", r"ComDlg32\LastVisitedPidlMRU", "RecentDocs"];
        let forbidden = ["prefetch", "userassist", "shellbags", "policies", "run", "runonce", "startup", "shell folders"];
        for w in wanted {
            assert!(PARTS.iter().any(|p| p.key.ends_with(w)), "{w} is missing");
        }
        for p in PARTS {
            assert!(p.key.starts_with(explorer), "{}: {}", p.id, p.key);
            assert!(!p.key.to_lowercase().contains("hkey") && !p.key.to_lowercase().contains("hklm"), "{}", p.key);
            let segs: Vec<String> = p.key.split('\\').map(str::to_lowercase).collect();
            for f in forbidden {
                assert!(!segs.iter().any(|s| s == f), "{} names {f}", p.id);
            }
            assert!(is_id(p.id) && part(p.id).is_some());
            assert!(!p.title.is_empty() && !p.cost.is_empty() && p.cost.len() < 240, "{}", p.id);
            assert!(p.why.contains("leaves"), "{}: the words say the key stays", p.id);
        }
        assert_eq!(PARTS.iter().filter(|p| p.subkeys).map(|p| p.id).collect::<Vec<_>>(), ["registry.explorer/opensave", "registry.explorer/recentdocs"]);
        for (i, a) in PARTS.iter().enumerate() {
            for b in &PARTS[i + 1..] {
                assert_ne!(a.id, b.id);
                assert_ne!(a.key.to_lowercase(), b.key.to_lowercase());
            }
        }
    }

    /// The words promise nothing: the privacy module's own list, for every string a part, a
    /// finding or a backup message shows.
    #[test]
    fn the_words_promise_nothing() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let part = part("registry.explorer/wordwheel").unwrap();
        set_in(&root, part.key, "0", SZ, &utf16("invoice"));
        let found = find_in(&root);
        assert_eq!(found.len(), 1);
        let mut texts = vec![SIGN_OUT_NOTE.to_string(), crate::privacy::DELETED_NOTE.to_string()];
        for p in PARTS {
            texts.extend([p.title.to_string(), p.cost.to_string(), p.why.to_string()]);
        }
        texts.extend(found[0].evidence.clone());
        texts.push(found[0].title.clone());
        for t in &texts {
            let low = t.to_lowercase();
            for w in crate::privacy::PROMISE_WORDS {
                assert!(!low.contains(w), "{w:?} in {t:?}");
            }
        }
        for p in PARTS {
            assert!(p.cost.ends_with('.'), "{}", p.cost);
        }
    }

    /// Only Sprawl's own finding, for a part in the list, is accepted by the executor; a model
    /// or a made-up part is not. Off, nothing is offered.
    #[test]
    fn only_sprawls_own_registry_findings_are_accepted() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let part = part("registry.explorer/runmru").unwrap();
        assert!(find_in(&root).is_empty(), "nothing to offer with no values");
        set_in(&root, part.key, "a", SZ, &utf16("notepad"));
        let found = find_in(&root);
        assert_eq!(found.len(), 1);
        let f = &found[0];
        assert!(f.privacy() && f.risk == Risk::Amber && f.bytes == 0 && f.command.is_none());
        assert!(crate::clean::action(f).is_some());
        let mut forged = f.clone();
        forged.action = Some(Action::Reg { part: "registry.explorer/passwords".into() });
        assert!(crate::clean::action(&forged).is_none(), "a part not in the list");
        let mut forged = f.clone();
        forged.action = Some(Action::Reg { part: part.id.into() });
        forged.builtin = false;
        assert!(crate::clean::action(&forged).is_none(), "not built in");
        let mut forged = f.clone();
        forged.action = Some(Action::Reg { part: part.id.into() });
        forged.command = Some("Remove-Item x".into());
        assert!(crate::clean::action(&forged).is_none(), "with a command");
    }

    /// A value of a type Sprawl can't put back holds the whole part: no backup is written and
    /// nothing is removed, so "Put back" can always be exact.
    #[test]
    fn a_value_type_sprawl_cannot_put_back_holds_the_whole_part() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let dir = test_dir();
        let part = part("registry.explorer/runmru").unwrap();
        set_in(&root, part.key, "a", SZ, &utf16("notepad"));
        set_in(&root, part.key, "none", 0, &[]);
        let (done, problems) = remove_in(part, &root, &dir.0);
        assert!(done.is_none());
        assert!(problems.iter().any(|p| p.contains("can't put back") && p.contains("nothing was removed")), "{problems:?}");
        let left = read_all(part, &root).unwrap_err();
        assert!(left.contains("can't put back"), "{left}");
        let raw = raw_names(&root, part.key);
        assert_eq!(raw.len(), 2, "both values are still there: {raw:?}");
        assert_eq!(dir.0.read_dir().unwrap().count(), 0, "no backup was written");
    }

    /// A value name Sprawl can't write back (a control character) holds the whole part, and a
    /// subkey name like that does too.
    #[test]
    fn a_name_sprawl_cannot_write_holds_the_whole_part() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let dir = test_dir();
        let mru = part("registry.explorer/runmru").unwrap();
        set_in(&root, mru.key, "a", SZ, &utf16("notepad"));
        set_in(&root, mru.key, "bad\u{1}name", SZ, &utf16("x"));
        let (done, problems) = remove_in(mru, &root, &dir.0);
        assert!(done.is_none());
        assert!(problems.iter().any(|p| p.contains("value name") && p.contains("nothing was removed")), "{problems:?}");
        assert_eq!(raw_names(&root, mru.key).len(), 2, "both values are still there");

        // a per-file-type subkey whose name can't be written back
        let docs = part("registry.explorer/recentdocs").unwrap();
        let mut created = 0;
        ensure_chain(&full_segments(&root, &format!("{}\\bad\u{1}ext", docs.key)), KEY_EDIT, &mut created).unwrap();
        let (done, problems) = remove_in(docs, &root, &dir.0);
        assert!(done.is_none());
        assert!(problems.iter().any(|p| p.contains("subkey name") && p.contains("nothing was removed")), "{problems:?}");
        assert_eq!(raw_names(&root, mru.key).len(), 2);
    }

    /// Windows either takes `REG_OPTION_OPEN_LINK` in `RegCreateKeyExW` (then a new key is made)
    /// or refuses it with `ERROR_INVALID_PARAMETER`, which is the fallback the module uses.
    #[test]
    fn create_takes_open_link_or_refuses_it_by_name() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let mut created = 0;
        let parent_chain = ensure_chain(&full_segments(&root, "p"), KEY_EDIT, &mut created).unwrap();
        let parent = parent_chain.last().unwrap();
        let w = wide("child");
        let mut h: HKEY = std::ptr::null_mut();
        let mut disposition = 0u32;
        let r = unsafe { RegCreateKeyExW(parent.0, w.as_ptr(), 0, std::ptr::null(), REG_OPTION_NON_VOLATILE | REG_OPTION_OPEN_LINK, KEY_EDIT, std::ptr::null(), &mut h, &mut disposition) };
        println!("RegCreateKeyExW with REG_OPTION_OPEN_LINK: {r}");
        if r == 0 {
            drop(Handle(h));
        } else {
            assert_eq!(r, ERROR_INVALID_PARAMETER, "the only refusal the fallback covers");
            drop(create_child_h(parent.0, "child", KEY_EDIT, "child").unwrap());
        }
        let child = open_child(parent, "child", KEY_READ).unwrap().expect("the new key");
        assert!(!is_link(&child).unwrap());
    }

    /// A registry link key is never followed: its target is not read, deleted or restored, and
    /// the part is held whole.
    #[test]
    fn a_link_key_is_held_and_its_target_untouched() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let dir = test_dir();
        let part = part("registry.explorer/recentdocs").unwrap();
        let target_key = format!(r"{root}\target");
        set_in(&root, &target_key, "secret", SZ, &utf16("keep me"));
        set_in(&root, part.key, "0", SZ, &utf16("mine.txt"));
        let sid = sprawl_core::identity::account_sid().expect("this account's SID");
        let target = format!(r"\REGISTRY\USER\{sid}\{target_key}");
        create_link(&join_for_test(&root, part.key), "link", &target).expect("a link key can be made in this account's registry");

        let found = find_in(&root);
        assert!(!found.iter().any(|f| matches!(&f.source, Source::Rule(id) if id == part.id)), "the part is held, not offered");
        let err = read_all(part, &root).unwrap_err();
        assert!(err.contains("registry link"), "{err}");
        let (done, problems) = remove_in(part, &root, &dir.0);
        assert!(done.is_none(), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("registry link")), "{problems:?}");
        assert_eq!(values_of(&root, part.key).len(), 1);
        assert_eq!(one(&values_of(&root, &target_key), "secret"), (SZ, utf16("keep me")));
        assert_eq!(dir.0.read_dir().unwrap().count(), 0);
    }

    /// A link swapped in above the final key is refused on remove and on restore.
    #[test]
    fn a_link_above_the_key_is_refused() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let dir = test_dir();
        let part = part("registry.explorer/runmru").unwrap();
        let target_key = format!(r"{root}\target");
        set_in(&root, &target_key, "secret", SZ, &utf16("keep me"));
        let sid = sprawl_core::identity::account_sid().expect("this account's SID");
        let target = format!(r"\REGISTRY\USER\{sid}\{target_key}");
        // a link where the part's own key sits: the whole part is held
        create_link(&root, "midlink", &target).expect("a link key can be made");
        let mut link_part = *part;
        link_part.key = r"midlink\RunMRU";
        let (done, problems) = remove_in(&link_part, &root, &dir.0);
        assert!(done.is_none(), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("registry link")), "{problems:?}");
        assert_eq!(one(&values_of(&root, &target_key), "secret"), (SZ, utf16("keep me")));
        // a link at an intermediate key above the real fixed path: restore refuses it too
        let parent = format!(r"{root}\Software\Microsoft\Windows\CurrentVersion");
        let mut created = 0;
        ensure_chain(&full_segments("", &parent), KEY_EDIT, &mut created).unwrap();
        create_link(&parent, "Explorer", &target).expect("a link key can be made");
        let backup = serde_json::json!({
            "version": 1, "part": part.id, "when": 1,
            "values": [{"key": part.key, "name": "a", "kind": SZ, "data": hex(&utf16("x"))}]
        });
        remember(&dir.0, "crafted.json", &serde_json::to_vec(&backup).unwrap(), part.id, 1);
        let err = restore_in(&dir.0.join("crafted.json"), &root, Some(part.id), &BackupRecord::Snapshot).unwrap_err();
        assert!(err.contains("registry link"), "{err}");
        assert_eq!(one(&values_of(&root, &target_key), "secret"), (SZ, utf16("keep me")));
    }

    /// A dangling link at a name Sprawl would create is refused, and the link's target is not
    /// created: without OPEN_LINK, a plain create would follow it and make the target.
    #[test]
    fn a_dangling_link_at_the_created_name_is_refused() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let sid = sprawl_core::identity::account_sid().expect("this account's SID");
        let gone_key = format!(r"{root}\gone");
        set_in(&root, "gone", "x", SZ, &utf16("there for now"));
        let target = format!(r"\REGISTRY\USER\{sid}\{gone_key}");
        create_link(&root, "dangling", &target).expect("a link key can be made");
        // the target goes: the link now points at a key that is not there
        delete_tree(&format!(r"{root}\gone"));
        assert!(open_chain(&full_segments(&root, "gone"), KEY_READ).unwrap().is_none());
        let mut created = 0;
        let err = ensure_chain(&full_segments(&root, "dangling"), KEY_EDIT, &mut created).err().expect("a link where a key would be made is refused");
        assert!(err.contains("registry link"), "{err}");
        assert_eq!(created, 0);
        // the link's target was not made
        assert!(open_chain(&full_segments(&root, "gone"), KEY_READ).unwrap().is_none(), "the target must not be created");
    }

    /// Creating a key where a link was planted is refused: the target gets nothing.
    #[test]
    fn create_never_writes_through_a_planted_link() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let target_key = format!(r"{root}\target");
        set_in(&root, &target_key, "secret", SZ, &utf16("keep me"));
        let sid = sprawl_core::identity::account_sid().expect("this account's SID");
        let target = format!(r"\REGISTRY\USER\{sid}\{target_key}");
        create_link(&root, "planted", &target).expect("a link key can be made");
        let mut created = 0;
        let err = ensure_chain(&full_segments(&root, r"planted\child"), KEY_EDIT, &mut created).err().expect("a link on the way is refused");
        assert!(err.contains("registry link"), "{err}");
        assert_eq!(one(&values_of(&root, &target_key), "secret"), (SZ, utf16("keep me")));
        assert_eq!(created, 0, "no key was made");
    }

    /// The list in Settings: only Sprawl's own backups, newest first, with the part and count,
    /// from the list and the file names (a backup is not read to list it).
    #[test]
    fn the_kept_backups_are_listed() {
        let root = test_root();
        let _key = TestKey(root.clone());
        let dir = test_dir();
        let part = part("registry.explorer/runmru").unwrap();
        set_in(&root, part.key, "a", SZ, &utf16("notepad"));
        let (done, _) = remove_in(part, &root, &dir.0);
        let done = done.unwrap();
        let list = backups_in(&dir.0);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].part.as_str(), list[0].title.as_str(), list[0].values), (part.id, "Run box history", 1));
        assert_eq!(list[0].path, done.backup);
        // a file not of the backup shape, and a planted one of the shape, are left out
        std::fs::write(dir.0.join("notes.json"), b"{}").unwrap();
        crate::write_local(&dir.0.join(format!("{PREFIX}0000000001-aa.json")), b"{}", false).unwrap();
        assert_eq!(backups_in(&dir.0).len(), 1);
    }

    /// The leftovers of an interrupted run can be cleaned once by hand; only keys whose name
    /// starts with SprawlTest- under HKCU\Software are touched, listed first.
    #[test]
    #[ignore]
    fn remove_leftover_test_keys() {
        let software = "Software";
        let Some(h) = open_any_handle(software, KEY_ALL_ACCESS) else { return };
        let left: Vec<String> = subkey_names(&h).into_iter().filter(|n| n.starts_with("SprawlTest-")).collect();
        println!("SprawlTest- keys under HKCU\\Software: {}", left.len());
        for n in &left {
            println!("  removing {n}");
        }
        let mut removed = 0;
        for n in &left {
            if let Some(c) = open_any_handle_at(&h, n) {
                if delete_handle(c) {
                    removed += 1;
                }
            }
        }
        println!("removed {removed}");
    }

    fn count_in(part: &RegPart, root: &str) -> usize {
        read_all(part, root).map_or(0, |v| v.len())
    }

    /// How many entries in `dir` have the backup file shape.
    fn shaped_count(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .map(|d| d.flatten().filter(|e| e.file_name().to_str().is_some_and(|n| backup_stamp(n).is_some())).count())
            .unwrap_or(0)
    }

    fn join_for_test(root: &str, key: &str) -> String {
        format!(r"{root}\{key}")
    }

    /// Put bytes in the manifest as if Sprawl had just written them (for crafted test backups).
    fn remember(dir: &Path, name: &str, bytes: &[u8], part: &str, values: usize) {
        crate::write_local(&dir.join(name), bytes, true).unwrap();
        let mut m = read_manifest(dir).unwrap();
        m.version = 1;
        m.files.retain(|e| e.name != name);
        m.files.push(ManifestFile { name: name.into(), sha256: hash_hex(bytes), part: part.into(), values, removed: None, pending: false });
        save_manifest(dir, &m).unwrap();
    }

    /// Put bytes in Sprawl's lists as a completed clean-up's backup is: listed with its hash,
    /// its record pending first, then which values went (`went`) noted (for crafted test
    /// backups of this Sprawl's version, whose record is in Sprawl's own file).
    fn remember_done(dir: &Path, name: &str, bytes: &[u8], part: &str, values: usize, went: &[usize]) {
        let path = dir.join(name);
        crate::write_local(&path, bytes, true).unwrap();
        remember_backup(dir, &path, bytes, part, values).unwrap();
        note_removed(dir, &path, went).unwrap();
    }

    /// A symbolic link key at `parent\name`, pointing at `target`, for the tests.
    fn create_link(parent: &str, name: &str, target: &str) -> Result<(), u32> {
        let Some(ph) = open_any_handle(parent, KEY_ALL_ACCESS) else { return Err(ERROR_FILE_NOT_FOUND) };
        let w = wide(name);
        let mut h: HKEY = std::ptr::null_mut();
        let mut disposition = 0u32;
        let r = unsafe { RegCreateKeyExW(ph.0, w.as_ptr(), 0, std::ptr::null(), REG_OPTION_CREATE_LINK, KEY_ALL_ACCESS, std::ptr::null(), &mut h, &mut disposition) };
        if r != 0 {
            return Err(r);
        }
        let handle = Handle(h);
        let n = wide(LINK_VALUE);
        let data: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
        let bytes: Vec<u8> = data.iter().flat_map(|c| c.to_le_bytes()).collect();
        let r = unsafe { RegSetValueExW(handle.0, n.as_ptr(), 0, REG_LINK_KIND, bytes.as_ptr(), bytes.len() as u32) };
        if r != 0 {
            return Err(r);
        }
        Ok(())
    }
}

#[cfg(test)]
mod words_tests {
    use super::Restored;

    /// What Put back says names every changed list, or at most a few with the rest counted;
    /// what follows the list is said either way.
    #[test]
    fn put_back_words_can_name_fewer_lists() {
        let r = Restored { written: 2, lists_changed: [".txt", ".pdf", ".png", ".jpg", ".zip"].iter().map(|k| format!(r"Software\X\RecentDocs\{k}")).collect(), ..Restored::default() };
        assert_eq!(r.words("Recent documents"), r.words_naming("Recent documents", usize::MAX));
        assert!(r.words("Recent documents").contains("(.txt, .pdf, .png, .jpg, .zip)."));
        let short = r.words_naming("Recent documents", 3);
        assert!(short.contains("(.txt, .pdf, .png and 2 more)."), "{short}");
        assert!(short.ends_with("so its Put back is still offered."), "{short}");
        assert!(r.words_naming("Recent documents", 5).contains("(.txt, .pdf, .png, .jpg, .zip)."));
    }
}
