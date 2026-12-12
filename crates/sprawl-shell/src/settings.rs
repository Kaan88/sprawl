//! Options that survive a restart, kept as `key=value` lines in
//! `%APPDATA%\Sprawl\settings.ini`.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

/// Set for screenshot runs: nothing is written.
pub static READ_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn read_only() -> bool {
    READ_ONLY.load(std::sync::atomic::Ordering::Relaxed)
}

const SCHEMA: &str = "settingsSchema";
const VERSION: &str = "1";
pub const SEARCH_HISTORY_AT: &str = "searchHistoryAt";
type Values = BTreeMap<String, String>;

/// The most the settings file may hold: what [`read`] (and the scan exclusions' reader) accepts.
const MAX_FILE: usize = 1 << 20;

#[derive(Clone)]
pub struct Settings {
    values: Values,
    pending: BTreeMap<String, Option<String>>,
    /// Why the settings file couldn't be read at start, when it couldn't: every value is then
    /// a default, and what the user had switched off isn't known.
    unreadable: Option<String>,
    /// A list setting's value before this window first changed it (since the last save): what
    /// another window added to the list meanwhile is told apart from what this one removed.
    bases: Values,
    search_fixed: Option<Vec<String>>,
    /// This save is not to stamp `settingsSchema` ([`save_unstamped`](Self::save_unstamped)).
    unstamped: bool,
    /// A save of this copy refuses to write a file Sprawl could not read back: on for every
    /// copy, without anyone asking ([`check_writes`](Self::check_writes)).
    checked: bool,
    history_choice: Option<HistoryChoice>,
}

impl Default for Settings {
    /// The checks of [`check_writes`](Self::check_writes) are on from the start: a plain derive
    /// would start a copy with them off, and no caller should have to know to turn them on.
    fn default() -> Self {
        Self {
            values: Values::new(),
            pending: BTreeMap::new(),
            unreadable: None,
            bases: Values::new(),
            search_fixed: None,
            unstamped: false,
            checked: true,
            history_choice: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Revision {
    Unknown,
    Missing,
    File { id: Option<(u64, u128)>, len: u64, written_at: u64 },
}

impl Revision {
    fn of(file: &std::fs::File) -> Self {
        use std::os::windows::fs::MetadataExt;
        let Ok(md) = file.metadata() else { return Self::Unknown };
        // Where available, the file ID also distinguishes atomic replacements with
        // identical lengths and write times.
        Self::File { id: sprawl_core::local::full_identity(file).ok(), len: md.len(), written_at: md.last_write_time() }
    }

    fn confirms_same_file(self, previous: Self) -> bool {
        matches!(self, Self::File { id: Some(_), .. }) && self == previous
    }
}

/// A port window's history choice, captured at the control edit or menu action.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HistoryChoice {
    pub keep: bool,
    at: u128,
    revision: Revision,
}

impl HistoryChoice {
    pub fn for_profile(keep: bool, at: u128) -> Self {
        Self::capture(keep, at, path().as_deref())
    }

    pub fn capture(keep: bool, at: u128, file: Option<&Path>) -> Self {
        let revision = if keep {
            file.map_or(Revision::Unknown, |path| match open_revision_folder(path)
                .and_then(|folder| sprawl_core::local::entry_metadata(&folder, "settings.ini"))
            {
                Ok(md) => Revision::File { id: md.id, len: md.len, written_at: md.written_at },
                Err(e) if e.kind() == io::ErrorKind::NotFound => Revision::Missing,
                Err(_) => Revision::Unknown,
            })
        } else {
            Revision::Unknown
        };
        Self { keep, at, revision }
    }
}

/// The settings that are lists, and what separates their items. Two windows that each add to
/// one both keep their item: a save puts this window's additions and removals on the list as
/// it is on disk now, instead of writing its own copy over it.
const LISTS: [(&str, char); 3] = [("scanExclude", ';'), ("programFolders", ';'), ("searchDrivesOn", ',')];

/// `mine` (this window's list, edited from `base`) put onto `theirs` (the list on disk now).
fn merge_list(base: &str, mine: &str, theirs: &str, sep: char) -> String {
    let items = |s: &str| -> Vec<String> { s.split(sep).map(str::trim).filter(|i| !i.is_empty()).map(str::to_string).collect() };
    let has = |list: &[String], item: &str| list.iter().any(|i| i.eq_ignore_ascii_case(item));
    let (base, mine) = (items(base), items(mine));
    let mut out: Vec<String> = items(theirs).into_iter().filter(|i| !has(&base, i) || has(&mine, i)).collect();
    for item in &mine {
        if !has(&base, item) && !has(&out, item) {
            out.push(item.clone());
        }
    }
    out.join(&sep.to_string())
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Sprawl").join("settings.ini"))
}

/// Query the settings file by name through its parent so the released WinUI writer can
/// replace it. Windows' legacy atomic replace can fail even with a share-delete file handle.
fn open_revision_folder(path: &Path) -> io::Result<std::fs::File> {
    use sprawl_core::local::{self, READ_DATA, SHARE_DELETE, SHARE_READ, SHARE_WRITE};
    local::directory(settings_root(path)?)?.open_dir_itself("Sprawl", READ_DATA, SHARE_READ | SHARE_WRITE | SHARE_DELETE)
}

fn settings_root(path: &Path) -> io::Result<&Path> {
    path.parent().and_then(Path::parent).ok_or_else(|| io::Error::other("No settings folder"))
}

fn read(path: &Path) -> io::Result<Values> {
    read_settings(path, false).map(|(values, _)| values)
}

fn read_settings(path: &Path, track_revision: bool) -> io::Result<(Values, Revision)> {
    let root = settings_root(path)?;
    let read = sprawl_core::local::read_checked_with(root, &["Sprawl"], "settings.ini", MAX_FILE as u64, |file| {
        if track_revision { Revision::of(file) } else { Revision::Unknown }
    })?;
    let Some((bytes, revision)) = read else { return Ok((Values::new(), Revision::Missing)) };
    let text = String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let mut values = Values::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.is_empty() || line.starts_with([';', '#']) { continue; }
        if let Some((k, v)) = line.split_once('=').filter(|(k, _)| !k.trim().is_empty()) {
            values.insert(k.trim().to_string(), v.trim().to_string());
        } else {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "The settings file has a malformed line"));
        }
    }
    Ok((values, revision))
}

/// A machine-wide mutex for one profile file, including separate Sprawl instances. It isn't
/// the settings file (which is atomically replaced), and there is no lock file to get stranded.
pub(crate) struct SettingsLock(windows::Win32::Foundation::HANDLE);

impl SettingsLock {
    pub(crate) fn take(path: &Path) -> io::Result<Self> {
        use windows::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
        let spelling = path.to_string_lossy().replace('/', "\\").to_lowercase();
        let hash = spelling.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
        let name = windows::core::HSTRING::from(format!("Global\\Sprawl.Settings.{hash:016x}"));
        let handle = unsafe { CreateMutexW(None, false, &name) }.map_err(io::Error::other)?;
        if matches!(unsafe { WaitForSingleObject(handle, 3000) }, WAIT_OBJECT_0 | WAIT_ABANDONED) {
            Ok(Self(handle))
        } else {
            let _ = unsafe { CloseHandle(handle) };
            Err(io::Error::other("Couldn't lock the settings file; try saving again"))
        }
    }
}

impl Drop for SettingsLock {
    fn drop(&mut self) {
        let _ = unsafe { windows::Win32::System::Threading::ReleaseMutex(self.0) };
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.0) };
    }
}

impl Settings {
    pub fn load() -> Self {
        if read_only() { return Self::default(); }
        Self::load_at(path().as_deref())
    }

    /// The settings in the file at `path` (`<root>/Sprawl/settings.ini`), for tests and tools that
    /// must never touch the user's own file. Written back only by [`save_to`](Self::save_to).
    pub fn load_from(path: &Path) -> Self {
        Self::load_at(Some(path))
    }

    /// Saves to the file at `path`, as [`save`](Self::save) does to the user's own.
    pub fn save_to(&mut self, path: &Path) -> io::Result<()> {
        self.save_at(path)
    }

    fn load_at(path: Option<&Path>) -> Self {
        match path.map(read).transpose() {
            Ok(values) => Self { values: values.unwrap_or_default(), ..Self::default() },
            Err(e) => {
                eprintln!("Couldn't read Sprawl settings: {e}");
                Self { unreadable: Some(e.to_string()), ..Self::default() }
            }
        }
    }

    /// Work offline: switched on, or not known. A settings file that can't be read (one bad
    /// line in a hand-edited file) used to mean "off", so Sprawl looked for updates and
    /// allowed AI calls for a user who had switched them all off. Everything else about an
    /// unreadable file already failed closed.
    pub fn offline(&self) -> bool {
        self.unreadable.is_some() || self.bool("offline") == Some(true)
    }

    /// Why the settings couldn't be read at start, to say on screen.
    pub fn unreadable(&self) -> Option<&str> {
        self.unreadable.as_deref()
    }

    /// A missing key is never evidence of consent. Only the explicit old all-drive switch
    /// can migrate to an enabled list; never replace a current list with that legacy choice.
    pub fn migrate_search(&mut self, fixed: impl FnOnce() -> Vec<String>) -> bool {
        if self.get(SCHEMA).is_some() || self.bool("oSearchDrives") != Some(true) {
            return false;
        }
        if self.get("searchDrivesOn").is_none() {
            let off = self.get("searchDrivesOff").unwrap_or("").split(',').map(str::trim);
            let off: Vec<_> = off.collect();
            let on: Vec<_> = fixed().into_iter().filter(|d| !off.iter().any(|o| o.eq_ignore_ascii_case(d))).collect();
            self.set("searchDrivesOn", on.join(","));
        }
        self.set_bool("oSearchDrives", false);
        true
    }

    pub fn legacy_search_drives(&self) -> bool {
        self.get(SCHEMA).is_none() && self.get("searchDrivesOn").is_none() && self.bool("oSearchDrives") == Some(true)
    }

    /// Explicit Search drive lists, or the choices implied by the unstamped WinUI switch.
    pub fn search_drive_lists(&self, fixed: &[String]) -> (std::collections::BTreeSet<String>, std::collections::BTreeSet<String>) {
        let mut migrated;
        let settings = if self.legacy_search_drives() {
            migrated = self.clone();
            migrated.migrate_search(|| fixed.to_vec());
            &migrated
        } else {
            self
        };
        (crate::search_places::set_list(settings.get("searchDrivesOn").unwrap_or("")),
         crate::search_places::set_list(settings.get("searchDrivesOff").unwrap_or("")))
    }

    /// Apply a single drive choice to the profile as it stands under the settings lock.
    pub fn edit_search_drive(root: &str, on: bool, fixed: &[String]) -> io::Result<(String, String)> {
        if read_only() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Screenshot mode does not save settings"));
        }
        let file = path().ok_or_else(|| io::Error::other("APPDATA is not set"))?;
        Self::edit_search_drive_at(&file, root, on, fixed)
    }

    #[doc(hidden)]
    pub fn edit_search_drive_at(file: &Path, root: &str, on: bool, fixed: &[String]) -> io::Result<(String, String)> {
        let _locked = SettingsLock::take(file)?;
        let disk = read(file)?;
        let mut settings = Self { values: disk.clone(), checked: true, unstamped: true, ..Self::default() };
        settings.migrate_search(|| fixed.to_vec());
        let (mut enabled, mut disabled) = settings.search_drive_lists(fixed);
        if on {
            disabled.remove(root);
            enabled.insert(root.to_owned());
        } else {
            enabled.remove(root);
            disabled.insert(root.to_owned());
        }
        let join = |items: std::collections::BTreeSet<String>| items.into_iter().collect::<Vec<_>>().join(",");
        let (enabled, disabled) = (join(enabled), join(disabled));
        settings.set("searchDrivesOn", &enabled);
        settings.set("searchDrivesOff", &disabled);
        if settings.has_pending() {
            settings.save_locked(file, disk, Revision::Unknown)?;
        }
        Ok((enabled, disabled))
    }

    /// Stage the drive edits relative to the effective list shown by the Settings draft.
    pub fn stage_search_drives(&mut self, base: &str, desired: String, fixed: Vec<String>) {
        self.stage("searchDrivesOn", desired);
        self.bases.insert("searchDrivesOn".into(), base.into());
        self.search_fixed = Some(fixed);
    }

    pub fn save(&mut self) -> io::Result<()> {
        self.save_at_controlled(path, read_only())
    }

    /// [`save`](Self::save), but a file with no `settingsSchema` is left without one: for a
    /// front end that does not run [`migrate_search`](Self::migrate_search) (the mdshared-ui
    /// port), whose stamp would tell the WinUI front end the migration had been done.
    pub fn save_unstamped(&mut self) -> io::Result<()> {
        self.save_unstamped_controlled(path, read_only())
    }

    /// [`save_unstamped`](Self::save_unstamped) to the file at `path`
    /// (`<root>/Sprawl/settings.ini`), for tests that must never touch the user's own file.
    pub fn save_unstamped_to(&mut self, path: &Path) -> io::Result<()> {
        self.save_unstamped_controlled(|| Some(path.to_path_buf()), read_only())
    }

    fn save_unstamped_controlled(&mut self, locate: impl FnOnce() -> Option<PathBuf>, sandbox: bool) -> io::Result<()> {
        self.unstamped = true;
        let saved = self.save_at_controlled(locate, sandbox);
        self.unstamped = false;
        saved
    }

    fn save_at_controlled(&mut self, locate: impl FnOnce() -> Option<PathBuf>, sandbox: bool) -> io::Result<()> {
        if sandbox { return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Screenshot mode does not save settings")); }
        self.save_at(&locate().ok_or_else(|| io::Error::other("APPDATA is not set"))?)
    }

    fn save_at(&mut self, path: &Path) -> io::Result<()> {
        if self.pending.is_empty() { return Ok(()); }
        let _locked = SettingsLock::take(path)?;
        let (disk, revision) = read_settings(path, self.history_choice.is_some_and(|choice| choice.keep))?;
        self.save_locked(path, disk, revision)
    }

    fn save_locked(&mut self, path: &Path, mut disk: Values, revision: Revision) -> io::Result<()> {
        let enabling = self.history_choice.filter(|choice| choice.keep);
        // An opt-out always lands. A delayed opt-in must also respect the unstamped
        // opt-out an older Sprawl can write by replacing the file.
        let superseded = enabling.is_some_and(|choice| {
            let stored = disk.get(SEARCH_HISTORY_AT).and_then(|value| value.parse::<u128>().ok());
            let disk_off = disk.get("searchHistory").is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("false"));
            let replaced = !revision.confirms_same_file(choice.revision);
            stored.is_some_and(|stored| stored >= choice.at) || (disk_off && replaced)
        });
        let history_key = |key: &str| matches!(key, "searchHistory" | SEARCH_HISTORY_AT);
        let changes = self.pending.iter().filter(|(key, _)| !(superseded && history_key(key)));
        let writes_file = changes.clone().next().is_some();
        if writes_file && !self.unstamped {
            disk.entry(SCHEMA.into()).or_insert_with(|| VERSION.into());
        }
        let mut merged = Vec::new();
        if let Some(fixed) = &self.search_fixed {
            let latest = Self { values: disk.clone(), ..Self::default() };
            let (mut on, mut off) = latest.search_drive_lists(fixed);
            let base = crate::search_places::set_list(&self.bases["searchDrivesOn"]);
            let desired = crate::search_places::set_list(self.get("searchDrivesOn").unwrap_or(""));
            for drive in base.difference(&desired) {
                on.remove(drive);
                off.insert(drive.clone());
            }
            for drive in desired.difference(&base) {
                off.remove(drive);
                on.insert(drive.clone());
            }
            let join = |set: std::collections::BTreeSet<String>| set.into_iter().collect::<Vec<_>>().join(",");
            merged.extend([("searchDrivesOn".into(), join(on)), ("searchDrivesOff".into(), join(off)), ("oSearchDrives".into(), "0".into())]);
        }
        // a list another window changed since this one read it: both windows' changes stay
        for (key, sep) in LISTS {
            if key == "searchDrivesOn" && self.search_fixed.is_some() { continue; }
            let (Some(Some(mine)), Some(base)) = (self.pending.get(key), self.bases.get(key)) else { continue };
            let theirs = disk.get(key).map_or("", String::as_str);
            if theirs != base && theirs != mine {
                merged.push((key.to_string(), merge_list(base, mine, theirs, sep)));
            }
        }
        let merged_values = merged.iter().map(|(key, value)| (key, Some(value.as_str())));
        for (key, value) in changes.map(|(key, value)| (key, value.as_deref())).chain(merged_values) {
            match value {
                Some(v) if !key.contains(['=', '\r', '\n']) && !v.contains(['\r', '\n']) => { disk.insert(key.clone(), v.to_owned()); }
                Some(_) => return Err(io::Error::new(io::ErrorKind::InvalidInput, "A setting contains a line break")),
                None => { disk.remove(key); }
            }
        }
        if writes_file {
            if self.checked {
                Self::check(&disk, self.pending.contains_key("scanExclude"))?;
            }
            let text: String = disk.iter().map(|(k, v)| format!("{k}={v}\r\n")).collect();
            sprawl_advisor::write_local(path, text.as_bytes(), true)?;
        }
        if superseded {
            for key in ["searchHistory", SEARCH_HISTORY_AT] {
                match disk.get(key) {
                    Some(value) => self.remember(key, value),
                    None => self.forget(key),
                }
            }
        }
        self.pending.clear();
        self.bases.clear();
        self.search_fixed = None;
        self.history_choice = None;
        self.values.extend(merged);
        Ok(())
    }

    /// Asking for the checks changes nothing: they are on by default, for every copy, and a
    /// save that would write a file Sprawl could not use is refused, leaving the file and what
    /// is staged as they were: a `scanExclude` the scans' reader would refuse once another
    /// window's folders are merged in under the file's lock (more than 100, say), or a file
    /// bigger than the 1 MiB [`load`](Self::load) reads. Kept so the callers that ask for it
    /// keep compiling.
    pub fn check_writes(&mut self) {
        self.checked = true;
    }

    /// The checks a save makes on the file it would write (`disk`, as read under the lock with
    /// another window's lists and this copy's changes put on it).
    fn check(disk: &Values, exclusions_changed: bool) -> io::Result<()> {
        if exclusions_changed {
            if let Some(list) = disk.get("scanExclude") {
                sprawl_advisor::exclusions::parse(list).map_err(|why| refused(format!("The folders to skip, with what another Sprawl window added meanwhile, can't be used: {why}")))?;
            }
        }
        // the file as the save writes it: `key=value` and a line break each
        let size: usize = disk.iter().map(|(k, v)| k.len() + v.len() + 3).sum();
        if size > MAX_FILE {
            return Err(refused("The settings would be bigger than the 1 MiB Sprawl can read, so they weren't saved.".into()));
        }
        Ok(())
    }

    pub fn disk_enabled(key: &str) -> bool {
        if read_only() { return false; }
        path().and_then(|p| read(&p).ok()).and_then(|v| v.get(key).cloned())
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    pub fn bool(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(|v| match v {
            "1" => Some(true),
            "0" => Some(false),
            _ if v.eq_ignore_ascii_case("true") => Some(true),
            _ if v.eq_ignore_ascii_case("false") => Some(false),
            _ => None,
        })
    }

    pub fn num(&self, key: &str) -> Option<f64> {
        self.get(key)?.parse::<f64>().ok().filter(|v| v.is_finite())
    }

    pub fn set(&mut self, key: &str, value: impl ToString) {
        let value = value.to_string();
        if self.get(key) != Some(&value) {
            self.stage(key, value);
        }
    }

    /// Stage an explicit write even when this snapshot already holds that value.
    pub fn stage(&mut self, key: &str, value: String) {
        if LISTS.iter().any(|(list, _)| *list == key) && !self.bases.contains_key(key) {
            self.bases.insert(key.to_string(), self.get(key).unwrap_or("").to_string());
        }
        self.values.insert(key.to_string(), value.clone());
        self.pending.insert(key.to_string(), Some(value));
    }

    /// Stage a history choice captured at submission.
    pub fn stage_search_history(&mut self, choice: HistoryChoice) {
        self.stage("searchHistory", if choice.keep { "1" } else { "0" }.into());
        self.stage(SEARCH_HISTORY_AT, choice.at.to_string());
        self.history_choice = Some(choice);
    }

    /// For a retry of a list, merge against the preceding successful intent of this draft.
    pub fn rebase_staged_list(&mut self, key: &str, previous: &str) {
        if let Some(base) = self.bases.get_mut(key) {
            previous.clone_into(base);
        }
    }

    /// `key` is `value` in this copy only: nothing is staged for a save. For a copy kept to read
    /// from (the menus' ticks) whose writes go to the file through another instance.
    pub fn remember(&mut self, key: &str, value: impl ToString) {
        self.values.insert(key.to_string(), value.to_string());
    }

    /// `key` is unset in this copy only, as [`remember`](Self::remember): nothing is staged.
    pub fn forget(&mut self, key: &str) {
        self.values.remove(key);
    }

    /// Whether this copy has changes staged that a save would write.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Whether saving this copy would write or remove this key.
    pub fn has_pending_key(&self, key: &str) -> bool {
        self.pending.contains_key(key)
    }

    pub fn remove(&mut self, key: &str) {
        self.values.remove(key);
        self.pending.insert(key.to_string(), None);
    }

    pub fn set_bool(&mut self, key: &str, on: bool) {
        self.set(key, if on { "1" } else { "0" });
    }
}

/// Review P3-12: a settings file that can't be read doesn't turn Work offline off.
#[test]
fn unreadable_settings_work_offline() {
    let mut dir = std::env::temp_dir().join(format!("sprawl-settings-unreadable-{}", std::process::id()));
    let _cleanup_dir = crate::TestCleanup::isolate(&mut dir);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Sprawl")).unwrap();
    let file = dir.join("Sprawl").join("settings.ini");
    // as saved with Work offline on, then hand-edited with one line that isn't key=value
    std::fs::write(&file, "offline=1\r\noUpdates=0\r\n").unwrap();
    let good = Settings::load_at(Some(&file));
    assert!(good.offline() && good.unreadable().is_none());
    std::fs::write(&file, "offline=1\r\noUpdates=0\r\nthis line is broken\r\n").unwrap();
    let bad = Settings::load_at(Some(&file));
    assert!(bad.get("offline").is_none(), "nothing of the file was taken");
    assert!(bad.offline(), "not known is offline");
    assert!(bad.unreadable().is_some_and(|why| why.contains("malformed line")), "{:?}", bad.unreadable());
    // a file that says online, or no file at all (a first start), is online
    std::fs::write(&file, "offline=0\r\n").unwrap();
    assert!(!Settings::load_at(Some(&file)).offline());
    std::fs::remove_file(&file).unwrap();
    let first = Settings::load_at(Some(&file));
    assert!(!first.offline() && first.unreadable().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A save refused by its own checks ([`Settings::check_writes`]): the words are a whole
/// sentence, said as they are.
#[derive(Debug)]
struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

fn refused(why: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, Refused(why))
}

/// What a failed save says: a save its checks refused says why in a sentence of its own;
/// anything else (the disk, the lock) after `failed`, as "`failed`: `e`".
pub fn save_error_words(failed: &str, e: &io::Error) -> String {
    match e.get_ref().and_then(|inner| inner.downcast_ref::<Refused>()) {
        Some(r) => r.0.clone(),
        None => format!("{failed}: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn revision_fixture() -> (sprawl_core::local::OwnedDir, PathBuf) {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().join("target/round10");
        std::fs::create_dir_all(&target).unwrap();
        let dir = sprawl_core::local::OwnedDir::create_in(&target, "settings-revision").unwrap();
        let file = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&file, b"searchHistory=0\r\n", false).unwrap();
        (dir, file)
    }

    #[test]
    fn history_revision_needs_no_payload_access() {
        use std::os::windows::fs::OpenOptionsExt;
        use sprawl_core::local::{SHARE_DELETE, SHARE_WRITE};
        let (_dir, file) = revision_fixture();
        // The open writer shares neither reads of the payload nor parseable contents.
        let mut writer = std::fs::OpenOptions::new().write(true).share_mode(SHARE_WRITE | SHARE_DELETE).open(&file).unwrap();
        std::io::Write::write_all(&mut writer, b"this is not an ini file").unwrap();
        writer.sync_all().unwrap();
        assert!(std::fs::read(&file).is_err(), "the fixture denies payload access");
        let choice = HistoryChoice::capture(true, 1, Some(&file));
        assert!(matches!(choice.revision, Revision::File { id: Some(_), .. }), "file revision from metadata alone");
    }

    #[test]
    fn history_revision_handle_allows_the_settings_writer_to_replace_the_file() {
        let (_dir, file) = revision_fixture();
        let before = HistoryChoice::capture(true, 1, Some(&file)).revision;
        let folder = open_revision_folder(&file).unwrap();
        // The capture handle stays open through the same atomic replacement WinUI uses.
        std::thread::scope(|threads| {
            threads.spawn(|| sprawl_advisor::write_local(&file, b"searchHistory=1\r\n", true)).join().unwrap().unwrap();
        });
        let after = sprawl_core::local::entry_metadata(&folder, "settings.ini").unwrap().id.unwrap();
        assert!(matches!(before, Revision::File { id: Some(id), .. } if id != after));
        assert_eq!(Settings::load_from(&file).bool("searchHistory"), Some(true));
    }

    #[test]
    fn equal_history_metadata_without_a_file_id_cannot_confirm_an_unchanged_file() {
        let revision = Revision::File { id: None, len: 42, written_at: 100 };
        assert!(!revision.confirms_same_file(revision));
    }

    #[test]
    fn migration_requires_an_explicit_legacy_choice() {
        let mut s = Settings::default();
        s.set("window", "placed");
        assert!(!s.migrate_search(|| panic!("no drive enumeration for ambiguous files")));
        assert_eq!(s.bool("snapshots"), None);
        s.set_bool("oSearchDrives", true);
        s.set("searchDrivesOff", "d:\\");
        assert!(s.migrate_search(|| vec!["C:\\".into(), "D:\\".into()]));
        assert_eq!(s.get("searchDrivesOn"), Some("C:\\"));
        assert!(!s.migrate_search(Vec::new));
    }

    #[test]
    fn stale_writers_merge_and_stamp_first_save() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-settings").unwrap();
        let p = dir.path().join("Sprawl").join("settings.ini");
        let (mut a, mut b) = (Settings::default(), Settings::default());
        a.set("scanExclude", "D:\\Private");
        a.save_at(&p).unwrap();
        b.set("window", "placed");
        b.save_at(&p).unwrap();
        let disk = read(&p).unwrap();
        assert_eq!((disk[SCHEMA].as_str(), disk["scanExclude"].as_str(), disk["window"].as_str()), (VERSION, "D:\\Private", "placed"));
        assert!(!disk.contains_key("snapshots"));
        assert!(!disk.contains_key("searchDrivesOn"));
    }

    /// The port's save before the WinUI front end ran its Search-drive migration (`commands.rs`,
    /// `migrate_search` at start): the migration still runs afterwards.
    #[test]
    fn an_unstamped_save_leaves_the_legacy_search_migration_to_the_winui_front_end() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-settings").unwrap();
        let p = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&p, b"oSearchDrives=1\r\nsearchDrivesOff=D:\\\r\n", false).unwrap();
        let mut next = Settings::load_at(Some(&p));
        next.set("nextWindow", "placed");
        next.unstamped = true;
        next.save_at(&p).unwrap();
        next.unstamped = false;
        let disk = read(&p).unwrap();
        assert!(!disk.contains_key(SCHEMA), "no stamp");
        assert_eq!((disk["nextWindow"].as_str(), disk["oSearchDrives"].as_str()), ("placed", "1"), "the key written, the rest kept");
        // the WinUI front end's start: its migration runs, as it would have before
        let mut winui = Settings::load_at(Some(&p));
        assert!(winui.migrate_search(|| vec!["C:\\".into(), "D:\\".into()]));
        assert_eq!(winui.get("searchDrivesOn"), Some("C:\\"));
        winui.save_at(&p).unwrap();
        assert_eq!(read(&p).unwrap()[SCHEMA], VERSION, "its own save stamps");
        // a stamped save first, as before this change, had it skip the migration
        sprawl_advisor::write_local(&p, b"oSearchDrives=1\r\n", true).unwrap();
        let mut stamped = Settings::load_at(Some(&p));
        stamped.set("nextWindow", "placed");
        stamped.save_at(&p).unwrap();
        assert!(!Settings::load_at(Some(&p)).migrate_search(|| vec!["C:\\".into()]));
        // a file stamped already keeps its stamp through an unstamped save
        let mut again = Settings::load_at(Some(&p));
        again.set("units", "uGB");
        again.unstamped = true;
        again.save_at(&p).unwrap();
        assert_eq!(read(&p).unwrap()[SCHEMA], VERSION);
    }

    /// `save_unstamped` itself (its flag set and cleared round the save), on a temp location.
    #[test]
    fn save_unstamped_writes_its_keys_without_a_stamp_and_stamps_again_after() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-settings").unwrap();
        let p = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&p, b"oSearchDrives=1\r\n", false).unwrap();
        let mut next = Settings::load_at(Some(&p));
        next.set("nextWindow", "placed");
        next.save_unstamped_controlled(|| Some(p.clone()), false).unwrap();
        let disk = read(&p).unwrap();
        assert!(!disk.contains_key(SCHEMA), "no stamp");
        assert_eq!((disk["nextWindow"].as_str(), disk["oSearchDrives"].as_str()), ("placed", "1"));
        assert!(!next.unstamped, "the flag is cleared after");
        next.set("units", "uGB");
        next.save_unstamped_to(&p).unwrap();
        assert!(!read(&p).unwrap().contains_key(SCHEMA));
        // a picture's run writes nothing
        next.set("units", "uMB");
        assert!(next.save_unstamped_controlled(|| Some(p.clone()), true).is_err());
        assert_eq!(read(&p).unwrap()["units"], "uGB");
        // the same copy's plain save stamps
        next.save_at(&p).unwrap();
        assert_eq!(read(&p).unwrap()[SCHEMA], VERSION);
    }

    #[test]
    fn two_windows_adding_to_a_list_both_keep_their_item() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-settings").unwrap();
        let p = dir.path().join("Sprawl").join("settings.ini");
        let mut first = Settings::default();
        first.set("scanExclude", "D:\\Old;D:\\Gone");
        first.save_at(&p).unwrap();
        let (mut a, mut b) = (Settings::load_at(Some(&p)), Settings::load_at(Some(&p)));
        a.set("scanExclude", "D:\\Old;D:\\Gone;D:\\Private");
        a.save_at(&p).unwrap();
        // the other window, which never saw D:\Private, removes one and adds one
        b.set("scanExclude", "D:\\Old;E:\\Mine");
        b.save_at(&p).unwrap();
        assert_eq!(read(&p).unwrap()["scanExclude"], "D:\\Old;D:\\Private;E:\\Mine");
        assert_eq!(b.get("scanExclude"), Some("D:\\Old;D:\\Private;E:\\Mine"), "the window shows what was saved");
        // with nothing changed elsewhere, the list is saved exactly as typed
        b.set("scanExclude", "E:\\Mine");
        b.save_at(&p).unwrap();
        assert_eq!(read(&p).unwrap()["scanExclude"], "E:\\Mine");
        assert_eq!(merge_list("C:\\", "C:\\,D:\\", "c:\\,E:\\", ','), "c:\\,E:\\,D:\\");
    }

    /// 99 folders to skip, then two windows that each add one: with the checks on, the second
    /// save, whose merged list has 101, is refused and the file is left as the first wrote it.
    #[test]
    fn a_checked_save_refuses_a_merged_exclusion_list_the_reader_would_refuse() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-settings").unwrap();
        let p = dir.path().join("Sprawl").join("settings.ini");
        let list: Vec<String> = (1..=99).map(|i| format!("D:\\Skip {i}")).collect();
        let mut first = Settings::default();
        first.set("scanExclude", list.join(";"));
        first.save_at(&p).unwrap();
        let (mut a, mut b) = (Settings::load_at(Some(&p)), Settings::load_at(Some(&p)));
        a.check_writes();
        b.check_writes();
        a.set("scanExclude", format!("{};D:\\One", list.join(";")));
        a.save_at(&p).unwrap();
        let written = std::fs::read(&p).unwrap();
        assert_eq!(sprawl_advisor::exclusions::parse(&read(&p).unwrap()["scanExclude"]).unwrap().len(), 100);
        b.set("scanExclude", format!("{};D:\\Two", list.join(";")));
        let why = b.save_at(&p).unwrap_err();
        assert!(why.to_string().contains("at most 100"), "{why}");
        assert_eq!(std::fs::read(&p).unwrap(), written, "the file is unchanged");
        assert_eq!(b.get("scanExclude"), Some(format!("{};D:\\Two", list.join(";")).as_str()), "this copy keeps its own list");
        assert!(b.has_pending(), "and its change is still staged");
        // removing one of its own first, the same copy saves: the merged list has 100 again
        b.set("scanExclude", list[1..].join(";") + ";D:\\Two");
        b.save_at(&p).unwrap();
        assert_eq!(sprawl_advisor::exclusions::parse(&read(&p).unwrap()["scanExclude"]).unwrap().len(), 100);
    }

    /// With the checks on, a file bigger than the reader takes is never written; one that fits
    /// to the byte is.
    #[test]
    fn a_checked_save_refuses_a_file_bigger_than_the_reader_takes() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-settings").unwrap();
        let p = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&p, b"keepMe=1\r\n", false).unwrap();
        let mut s = Settings::load_at(Some(&p));
        s.check_writes();
        s.unstamped = true;
        // "keepMe=1\r\n" is 10 bytes, "big=" and its "\r\n" 6 more
        s.set("big", "x".repeat(MAX_FILE - 16 + 1));
        assert!(s.save_at(&p).unwrap_err().to_string().contains("1 MiB"));
        assert_eq!(std::fs::read(&p).unwrap(), b"keepMe=1\r\n", "the file is unchanged");
        assert!(s.has_pending());
        s.set("big", "x".repeat(MAX_FILE - 16));
        s.save_at(&p).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().len(), MAX_FILE as u64);
        assert_eq!(read(&p).unwrap()["big"].len(), MAX_FILE - 16, "and the reader takes it");
    }

    /// 99 folders to skip on disk, then two windows that each add one: the second save, whose
    /// merged list has 101, is refused — and the file is left exactly as the first wrote it,
    /// with this window's change still staged to save again.
    #[test]
    fn a_save_refuses_a_merged_exclusion_list_the_reader_would_refuse() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-settings").unwrap();
        let p = dir.path().join("Sprawl").join("settings.ini");
        let list: Vec<String> = (1..=99).map(|i| format!("D:\\Skip {i}")).collect();
        let mut first = Settings::default();
        first.set("scanExclude", list.join(";"));
        first.save_at(&p).unwrap();
        let (mut a, mut b) = (Settings::load_at(Some(&p)), Settings::load_at(Some(&p)));
        a.set("scanExclude", format!("{};D:\\One", list.join(";")));
        a.save_at(&p).unwrap();
        let written = std::fs::read(&p).unwrap();
        assert_eq!(sprawl_advisor::exclusions::parse(&read(&p).unwrap()["scanExclude"]).unwrap().len(), 100);
        b.set("scanExclude", format!("{};D:\\Two", list.join(";")));
        let why = b.save_at(&p).unwrap_err();
        assert!(why.to_string().contains("another Sprawl window"), "{why}");
        assert!(why.to_string().contains("at most 100"), "{why}");
        assert_eq!(std::fs::read(&p).unwrap(), written, "the file is unchanged");
        assert_eq!(b.get("scanExclude"), Some(format!("{};D:\\Two", list.join(";")).as_str()), "this copy keeps its own list");
        assert!(b.pending.contains_key("scanExclude"), "and its change is still staged");
        // removing one of its own first, the same copy saves: the merged list has 100 again
        b.set("scanExclude", list[1..].join(";") + ";D:\\Two");
        b.save_at(&p).unwrap();
        assert_eq!(sprawl_advisor::exclusions::parse(&read(&p).unwrap()["scanExclude"]).unwrap().len(), 100);
    }

    /// A save that would write more than the 1 MiB the reader takes is refused, and the file
    /// keeps what it had; one that fits to the byte is written, and the reader takes it back.
    #[test]
    fn a_save_refuses_a_file_bigger_than_the_reader_takes() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-settings").unwrap();
        let p = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&p, b"keepMe=1\r\n", false).unwrap();
        let mut s = Settings::load_at(Some(&p));
        // the save stamps settingsSchema: "keepMe=1\r\n" is 10 bytes, it is 18 more, and "big="
        // with its "\r\n" is 6 more than the value
        s.set("big", "x".repeat(MAX_FILE - 33));
        let why = s.save_at(&p).unwrap_err();
        assert!(why.to_string().contains("1 MiB"), "{why}");
        assert_eq!(std::fs::read(&p).unwrap(), b"keepMe=1\r\n", "the file is unchanged");
        assert!(s.pending.contains_key("big"), "and the change is still staged");
        s.set("big", "x".repeat(MAX_FILE - 34));
        s.save_at(&p).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().len(), MAX_FILE as u64);
        assert_eq!(read(&p).unwrap()["big"].len(), MAX_FILE - 34, "and the reader takes it");
    }

    /// With the checks on, an ordinary save of each list still works, and two windows merging
    /// into a short list keep both windows' changes, as Search's drive menu saves them.
    #[test]
    fn ordinary_saves_of_the_lists_still_work() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-settings").unwrap();
        let p = dir.path().join("Sprawl").join("settings.ini");
        let mut s = Settings::default();
        s.set("scanExclude", "D:\\Private; C:\\Work\\Secret");
        s.set("programFolders", "D:\\Tools");
        s.set("searchDrivesOn", "C:\\,D:\\");
        s.set("searchDrivesOff", "E:\\");
        s.save_at(&p).unwrap();
        let disk = read(&p).unwrap();
        assert_eq!(disk["scanExclude"], "D:\\Private; C:\\Work\\Secret");
        assert_eq!(disk["programFolders"], "D:\\Tools");
        assert_eq!(disk["searchDrivesOn"], "C:\\,D:\\");
        assert_eq!(disk["searchDrivesOff"], "E:\\");
        // one window unticks D:, another ticks F:: both changes stay
        let (mut a, mut b) = (Settings::load_at(Some(&p)), Settings::load_at(Some(&p)));
        a.set("searchDrivesOn", "C:\\");
        a.save_at(&p).unwrap();
        b.set("searchDrivesOn", "C:\\,F:\\");
        b.save_at(&p).unwrap();
        assert_eq!(read(&p).unwrap()["searchDrivesOn"], "C:\\,F:\\");
    }

    /// No caller asks for the checks, so a fresh `default()` and a copy loaded from disk both
    /// have them on: a list the reader would refuse is refused by the first save of each.
    #[test]
    fn the_checks_are_on_without_anyone_asking() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-settings").unwrap();
        let p = dir.path().join("Sprawl").join("settings.ini");
        assert!(Settings::default().checked);
        let list: Vec<String> = (1..=99).map(|i| format!("D:\\Skip {i}")).collect();
        let mut first = Settings::default();
        first.set("scanExclude", list.join(";"));
        first.save_at(&p).unwrap();
        assert!(Settings::load_at(Some(&p)).checked);
        let mut s = Settings::load_at(Some(&p));
        s.set("scanExclude", (1..=101).map(|i| format!("D:\\Skip {i}")).collect::<Vec<_>>().join(";"));
        let why = s.save_at(&p).unwrap_err();
        assert!(why.to_string().contains("another Sprawl window"), "{why}");
        assert_eq!(read(&p).unwrap()["scanExclude"], list.join(";"), "the disk keeps the 99");
    }

    #[test]
    fn a_malformed_file_is_not_replaced_by_defaults() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-settings").unwrap();
        let p = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&p, b"not a setting\n", false).unwrap();
        let mut s = Settings::default();
        s.set_bool("snapshots", false);
        assert!(s.save_at(&p).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"not a setting\n");
        assert!(s.pending.contains_key("snapshots"));
    }

    #[test]
    fn screenshot_save_is_refused_before_locating_any_profile_path() {
        let mut s = Settings::default();
        s.set("scanExclude", "D:\\Private");
        let r = s.save_at_controlled(|| panic!("screenshot cannot inspect the profile"), true);
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn a_remembered_value_is_read_back_and_never_staged() {
        let mut s = Settings::default();
        s.remember("units", "uGB");
        assert_eq!(s.get("units"), Some("uGB"));
        assert!(!s.has_pending());
        s.set("units", "uMB");
        assert!(s.has_pending());
    }

    #[test]
    fn values_round_trip() {
        let mut s = Settings::default();
        s.set_bool("oTilt", false);
        s.set("lift", 1.5);
        assert_eq!(s.bool("oTilt"), Some(false));
        assert_eq!(s.num("lift"), Some(1.5));
        assert_eq!(s.bool("missing"), None);
    }
}
