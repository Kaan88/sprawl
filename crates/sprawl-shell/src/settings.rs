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
    /// A save of this copy refuses to write a file Sprawl could not read back: on for every
    /// copy, without anyone asking ([`check_writes`](Self::check_writes)).
    checked: bool,
}

impl Default for Settings {
    /// The checks of [`check_writes`](Self::check_writes) are on from the start: a plain derive
    /// would start a copy with them off, and no caller should have to know to turn them on.
    fn default() -> Self {
        Self { values: Values::new(), pending: BTreeMap::new(), unreadable: None, bases: Values::new(), checked: true }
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

fn read(path: &Path) -> io::Result<Values> {
    let root = path.parent().and_then(Path::parent).ok_or_else(|| io::Error::other("No settings folder"))?;
    let bytes = sprawl_core::local::read_checked(root, &["Sprawl"], "settings.ini", MAX_FILE as u64)?;
    let Some(bytes) = bytes else { return Ok(Values::new()) };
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
    Ok(values)
}

/// A machine-wide mutex for one profile file, including separate Sprawl instances. It isn't
/// the settings file (which is atomically replaced), and there is no lock file to get stranded.
struct SettingsLock(windows::Win32::Foundation::HANDLE);

impl SettingsLock {
    fn take(path: &Path) -> io::Result<Self> {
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

    pub fn save(&mut self) -> io::Result<()> {
        self.save_at_controlled(path, read_only())
    }

    fn save_at_controlled(&mut self, locate: impl FnOnce() -> Option<PathBuf>, sandbox: bool) -> io::Result<()> {
        if sandbox { return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Screenshot mode does not save settings")); }
        self.save_at(&locate().ok_or_else(|| io::Error::other("APPDATA is not set"))?)
    }

    fn save_at(&mut self, path: &Path) -> io::Result<()> {
        if self.pending.is_empty() { return Ok(()); }
        let _locked = SettingsLock::take(path)?;
        let mut disk = read(path)?;
        disk.entry(SCHEMA.into()).or_insert_with(|| VERSION.into());
        // a list another window changed since this one read it: both windows' changes stay
        let mut merged = Vec::new();
        for (key, sep) in LISTS {
            let (Some(Some(mine)), Some(base)) = (self.pending.get(key), self.bases.get(key)) else { continue };
            let theirs = disk.get(key).map_or("", String::as_str);
            if theirs != base && theirs != mine {
                merged.push((key.to_string(), merge_list(base, mine, theirs, sep)));
            }
        }
        if self.checked {
            self.check(&disk, &merged)?;
        }
        for (key, value) in &merged {
            self.pending.insert(key.clone(), Some(value.clone()));
        }
        for (key, value) in &self.pending {
            match value {
                Some(v) if !key.contains(['=', '\r', '\n']) && !v.contains(['\r', '\n']) => { disk.insert(key.clone(), v.clone()); }
                Some(_) => return Err(io::Error::new(io::ErrorKind::InvalidInput, "A setting contains a line break")),
                None => { disk.remove(key); }
            }
        }
        let text: String = disk.iter().map(|(k, v)| format!("{k}={v}\r\n")).collect();
        sprawl_advisor::write_local(path, text.as_bytes(), true)?;
        self.pending.clear();
        self.bases.clear();
        self.values.extend(merged);
        Ok(())
    }

    /// Asking for the checks changes nothing: they are on by default, for every copy, and a
    /// save that would write a file Sprawl could not use is refused, leaving the file and what
    /// is staged as they were — a `scanExclude` the scans' reader would refuse once another
    /// window's folders are merged in under the file's lock (more than 100, say), or a file
    /// bigger than the 1 MiB [`load`](Self::load) reads. This stays so the branches that call
    /// it (the ports) keep compiling when main is merged into them.
    pub fn check_writes(&mut self) {
        self.checked = true;
    }

    /// The checks a save makes on the file it would write: `disk` as read under the lock, with
    /// the lists `merged` and this copy's changes put on it.
    fn check(&self, disk: &Values, merged: &[(String, String)]) -> io::Result<()> {
        let mut out = disk.clone();
        let changes = self.pending.iter().map(|(k, v)| (k, v.as_ref())).chain(merged.iter().map(|(k, v)| (k, Some(v))));
        for (key, value) in changes {
            match value {
                Some(v) => out.insert(key.clone(), v.clone()),
                None => out.remove(key),
            };
        }
        if self.pending.contains_key("scanExclude") {
            if let Some(list) = out.get("scanExclude") {
                sprawl_advisor::exclusions::parse(list).map_err(|why| io::Error::new(io::ErrorKind::InvalidData, format!("The folders to skip, with what another Sprawl window added meanwhile, can't be used: {why}")))?;
            }
        }
        // the file as the save writes it: `key=value` and a line break each
        let size: usize = out.iter().map(|(k, v)| k.len() + v.len() + 3).sum();
        if size > MAX_FILE {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "The settings would be bigger than the 1 MiB Sprawl can read, so they weren't saved."));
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
            if LISTS.iter().any(|(list, _)| *list == key) && !self.bases.contains_key(key) {
                self.bases.insert(key.to_string(), self.get(key).unwrap_or("").to_string());
            }
            self.values.insert(key.to_string(), value.clone());
            self.pending.insert(key.to_string(), Some(value));
        }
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
    let dir = std::env::temp_dir().join(format!("sprawl-settings-unreadable-{}", std::process::id()));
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn values_round_trip() {
        let mut s = Settings::default();
        s.set_bool("oTilt", false);
        s.set("lift", 1.5);
        assert_eq!(s.bool("oTilt"), Some(false));
        assert_eq!(s.num("lift"), Some(1.5));
        assert_eq!(s.bool("missing"), None);
    }
}
