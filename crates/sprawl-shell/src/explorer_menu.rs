//! "Scan with Sprawl" in Explorer's right-click menu of folders and drives: whether it is there,
//! adding and removing it, and moving the entry the app's old name (DiskTree) left over to the
//! new name. Both front ends call this (the WinUI one's `dialogs.rs`, the new one's Options menu
//! and Settings page), and it does what 1.0.16's `dialogs.rs` did, key for key.
//!
//! The keys are the user's own (`HKEY_CURRENT_USER\Software\Classes\...`): no administrator is
//! needed, and an elevated copy run as another account writes that account's. Only these keys are
//! written or deleted:
//!
//! - added: `Directory\shell\Sprawl` and `Drive\shell\Sprawl`, each with its default value
//!   `Scan with Sprawl` and `Icon` = `"<exe>",0`, and under each a `command` key whose default
//!   value is `"<exe>" "%V"` (`<exe>` is this program's own path);
//! - removed: those two `Sprawl` keys, each with everything under it;
//! - moved over at start: when `Directory\shell\DiskTree` is there, it and `Drive\shell\DiskTree`
//!   are removed (with everything under them) and the two `Sprawl` keys are added;
//! - refreshed at port startup: a matching preview command and icon in a known Sprawl
//!   folder or alongside this executable are updated to this program's path.
//!
//! In a picture run (`settings::read_only`) nothing is read or written. Every step goes through a
//! [`Hive`] so tests run against a fake one and never touch the registry.

use std::path::{Component, Path, PathBuf, Prefix};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_NOEXPAND,
    RRF_RT_REG_SZ,
};

/// The two keys the entry is made of, under the user's own classes (1.0.16's `MENU_KEYS`).
pub const MENU_KEYS: [&str; 2] = [r"Software\Classes\Directory\shell\Sprawl", r"Software\Classes\Drive\shell\Sprawl"];

/// The entry the app's old name left: the first is what says it is there.
pub const OLD_KEYS: [&str; 2] = [r"Software\Classes\Directory\shell\DiskTree", r"Software\Classes\Drive\shell\DiskTree"];

/// The menu's text (each key's default value).
pub const TEXT: &str = "Scan with Sprawl";

/// The `Icon` value: the program's first icon.
pub fn icon_value(exe: &str) -> String {
    format!("\"{exe}\",0")
}

/// The `command` key's default value: the program, then the folder or drive Explorer gives.
pub fn command_line(exe: &str) -> String {
    format!("\"{exe}\" \"%V\"")
}

/// What the registry is to this module: a tree of keys under one root (the user's own in
/// [`CurrentUser`], a map in tests).
pub trait Hive {
    /// The key at `path` opens for reading (it is there).
    fn exists(&mut self, path: &str) -> bool;
    /// An existing string value (`None` for the default value's name).
    fn read(&mut self, path: &str, name: Option<&str>) -> Option<String>;
    /// Creates the key at `path` (or opens it, when it is there) for writing and sets each value,
    /// a string (`None` is the default value), in order. `None` when the key could not be
    /// created or opened; otherwise whether every value was set. Every value is tried.
    fn write(&mut self, path: &str, values: &[(Option<&str>, &str)]) -> Option<bool>;
    /// Deletes the key at `path` with everything under it. What it answers is not asked, as
    /// 1.0.16 did not ask (a key that is not there is nothing to remove).
    fn delete_tree(&mut self, path: &str);
}

/// Adds (`on`) or removes the entry in `hive`; `exe` is the program's path (None when it could
/// not be found: adding fails). True when it is done. Removing always says done, as in 1.0.16.
/// Adding stops at the first key that could not be made (what was made before stays).
pub fn set_in(hive: &mut impl Hive, on: bool, exe: Option<&str>) -> bool {
    if !on {
        for k in MENU_KEYS {
            hive.delete_tree(k);
        }
        return true;
    }
    let Some(exe) = exe else { return false };
    let mut ok = true;
    for k in MENU_KEYS {
        let Some(set) = hive.write(k, &[(None, TEXT), (Some("Icon"), &icon_value(exe))]) else { return false };
        ok &= set;
        let Some(set) = hive.write(&format!(r"{k}\command"), &[(None, &command_line(exe))]) else { return false };
        ok &= set;
    }
    ok
}

/// Moves the old name's entry over: only when `Directory\shell\DiskTree` is there, both old keys
/// are removed and the entry is added for `exe`. Nothing else is touched.
pub fn migrate_in(hive: &mut impl Hive, exe: Option<&str>) {
    if !hive.exists(OLD_KEYS[0]) {
        return;
    }
    for k in OLD_KEYS {
        hive.delete_tree(k);
    }
    set_in(hive, true, exe);
}

fn preview_exe(path: &str) -> bool {
    path.rsplit('\\').next().is_some_and(|name| name.eq_ignore_ascii_case("sprawl-next.exe"))
}

/// A standard Cargo build's workspace. The caller checks that it is a Sprawl checkout.
fn build_workspace(dir: &Path) -> Option<&Path> {
    let Component::Prefix(prefix) = dir.components().next()? else { return None };
    if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) {
        return None;
    }
    let profile = dir.file_name()?;
    if !profile.eq_ignore_ascii_case("debug") && !profile.eq_ignore_ascii_case("release") {
        return None;
    }
    let mut target = dir.parent()?;
    if target.file_name()?.eq_ignore_ascii_case("x86_64-pc-windows-msvc") {
        target = target.parent()?;
    }
    if target.file_name()?.eq_ignore_ascii_case("target") {
        target.parent()
    } else {
        None
    }
}

fn sprawl_checkout(dir: &Path) -> bool {
    dir.join(r"crates\sprawl-next\Cargo.toml").is_file()
        && dir.join(r"crates\sprawl\Cargo.toml").is_file()
}

/// Refresh a verb only when its label, command and icon match the preview writer.
fn refresh_preview_in(hive: &mut impl Hive, exe: &str, installs: &[PathBuf], is_checkout: impl Fn(&Path) -> bool) {
    let Some(here) = Path::new(exe).parent().filter(|dir| dir.is_absolute() && !preview_exe(exe)) else {
        return;
    };
    for key in MENU_KEYS {
        if hive.read(key, None).as_deref() != Some(TEXT) {
            continue;
        }
        let command = format!(r"{key}\command");
        let Some(old_command) = hive.read(&command, None) else { continue };
        let Some(preview) = old_command.strip_prefix('"').and_then(|v| v.strip_suffix("\" \"%V\"")) else { continue };
        if !preview_exe(preview) || preview.contains(['"', '/', '\0']) || preview.split('\\').any(|part| matches!(part, "." | "..")) {
            continue;
        }
        if hive.read(key, Some("Icon")).as_deref() != Some(icon_value(preview).as_str()) {
            continue;
        }
        let Some(dir) = Path::new(preview).parent().filter(|dir| dir.is_absolute()) else { continue };
        let known_dir = std::iter::once(here).chain(installs.iter().map(PathBuf::as_path))
            .any(|known| dir.as_os_str().eq_ignore_ascii_case(known.as_os_str()));
        if !known_dir && !build_workspace(dir).is_some_and(&is_checkout) {
            continue;
        }
        // The command is the functional part of the verb. If its write fails, keep the
        // preview pair available for the next startup.
        if hive.write(&command, &[(None, &command_line(exe))]) == Some(true) {
            hive.write(key, &[(Some("Icon"), &icon_value(exe))]);
        }
    }
}

/// Whether the entry is there: its folder key opens (as 1.0.16 asks).
pub fn installed_in(hive: &mut impl Hive) -> bool {
    hive.exists(MENU_KEYS[0])
}

/// This program's own path, as 1.0.16 wrote it.
fn this_exe() -> Option<String> {
    std::env::current_exe().ok().map(|p| p.display().to_string())
}

struct MenuTurn(HANDLE);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuRead {
    Ready(bool),
    Busy,
    Unavailable,
}

impl MenuRead {
    pub fn value(self) -> Option<bool> {
        match self {
            Self::Ready(on) => Some(on),
            Self::Busy | Self::Unavailable => None,
        }
    }
}

enum LockError {
    Busy,
    Unavailable,
}

impl MenuTurn {
    fn take(name: &str, wait_ms: u32) -> Result<Self, LockError> {
        let handle = unsafe { CreateMutexW(None, false, &HSTRING::from(name)) }.map_err(|_| LockError::Unavailable)?;
        let error = match unsafe { WaitForSingleObject(handle, wait_ms) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => return Ok(Self(handle)),
            WAIT_TIMEOUT => LockError::Busy,
            _ => LockError::Unavailable,
        };
        unsafe { let _ = CloseHandle(handle); }
        Err(error)
    }

    fn account_name() -> Option<String> {
        let sid = sprawl_core::identity::account_sid().ok()?;
        Some(format!("Global\\Sprawl.ExplorerMenu.{sid}"))
    }
}

impl Drop for MenuTurn {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

/// Serialize the old install's menu snapshot, uninstall and restore with menu changes.
/// The removal thread can wait for a short write, and can restore recursively on the same thread.
pub fn with_install_cleanup<T>(remove: impl FnOnce() -> T) -> Option<T> {
    with_turn(&MenuTurn::account_name()?, 3000, remove)
}

fn with_turn<T>(name: &str, wait_ms: u32, change: impl FnOnce() -> T) -> Option<T> {
    let _turn = MenuTurn::take(name, wait_ms).ok()?;
    Some(change())
}

/// Adds or removes the entry for this account (1.0.16's `set_explorer_menu`). False in a picture
/// run, or when it could not be added.
pub fn set(on: bool) -> bool {
    if crate::settings::read_only() {
        return false;
    }
    // While the old uninstaller owns the turn, report a refusal instead of blocking the UI.
    MenuTurn::account_name().and_then(|name| with_turn(&name, 0, || set_in(&mut CurrentUser, on, this_exe().as_deref()))).unwrap_or(false)
}

/// The start's move of the old name's entry (1.0.16's `migrate_explorer_menu`), run once a start
/// before the menu is ticked. Nothing in a picture run.
pub fn migrate() {
    if crate::settings::read_only() {
        return;
    }
    if let Some(name) = MenuTurn::account_name() {
        with_turn(&name, 0, || migrate_in(&mut CurrentUser, this_exe().as_deref()));
    }
}

/// The port's startup migration and menu read share a turn with changes and install cleanup.
pub fn migrate_port() -> MenuRead {
    menu_read(|hive| {
        let exe = this_exe();
        migrate_in(hive, exe.as_deref());
        if let Some(exe) = exe {
            let installs: Vec<_> = [
                sprawl_install::setup::install_dir(),
                sprawl_install::machine::program_files().map(|dir| dir.join("Sprawl")),
            ].into_iter().flatten().collect();
            refresh_preview_in(hive, &exe, &installs, sprawl_checkout);
        }
        installed_in(hive)
    })
}

#[test]
fn a_menu_change_cannot_interleave_with_the_old_install_restore() {
    let name = format!("Local\\Sprawl.ExplorerMenu.TEST.{}", std::process::id());
    let menu = std::sync::atomic::AtomicBool::new(true);
    use std::sync::atomic::Ordering::SeqCst;
    with_turn(&name, 3000, || {
        let restore = menu.load(SeqCst);
        menu.store(false, SeqCst); // the old uninstaller removed the verb
        std::thread::scope(|s| {
            s.spawn(|| {
                assert!(matches!(MenuTurn::take(&name, 0), Err(LockError::Busy)));
                assert_eq!(with_turn(&name, 0, || menu.store(false, SeqCst)), None);
            }).join().unwrap();
        });
        assert_eq!(with_turn(&name, 0, || menu.store(restore, SeqCst)), Some(()));
    }).unwrap();
    assert!(menu.load(SeqCst));
    assert_eq!(with_turn(&name, 0, || menu.store(false, SeqCst)), Some(()));
    assert!(!menu.load(SeqCst));
}

#[test]
fn a_mutex_creation_error_is_unavailable_instead_of_busy() {
    use windows::Win32::System::Threading::CreateEventW;
    let name = format!("Local\\Sprawl.ExplorerMenu.TEST.Event.{}", std::process::id());
    let event = unsafe { CreateEventW(None, false, false, &HSTRING::from(name.as_str())) }.unwrap();
    let result = MenuTurn::take(&name, 0);
    unsafe { CloseHandle(event).unwrap(); }
    assert!(matches!(result, Err(LockError::Unavailable)));
}

/// Whether the menu is installed for this account (1.0.16's `explorer_menu_installed`). False in a
/// picture run.
pub fn installed() -> bool {
    if crate::settings::read_only() {
        return false;
    }
    MenuTurn::account_name().and_then(|name| with_turn(&name, 3000, || installed_in(&mut CurrentUser))).unwrap_or(false)
}

/// A busy cleanup can temporarily remove the verb. A UI can retain its last stable state.
pub fn try_installed() -> MenuRead {
    menu_read(installed_in)
}

fn menu_read(read: impl FnOnce(&mut CurrentUser) -> bool) -> MenuRead {
    if crate::settings::read_only() {
        return MenuRead::Ready(false);
    }
    let Some(name) = MenuTurn::account_name() else { return MenuRead::Unavailable };
    match MenuTurn::take(&name, 0) {
        Ok(_turn) => MenuRead::Ready(read(&mut CurrentUser)),
        Err(LockError::Busy) => MenuRead::Busy,
        Err(LockError::Unavailable) => MenuRead::Unavailable,
    }
}

/// The user's own keys (`HKEY_CURRENT_USER`), each opened for the one step and closed after.
pub struct CurrentUser;

fn set_value(key: HKEY, name: Option<&str>, value: &str) -> bool {
    let data: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `data` is alive for the call; the byte view covers exactly its u16s
    let bytes = unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2) };
    let name = name.map(HSTRING::from);
    let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
    unsafe { RegSetValueExW(key, name, None, REG_SZ, Some(bytes)) == ERROR_SUCCESS }
}

impl Hive for CurrentUser {
    fn exists(&mut self, path: &str) -> bool {
        let mut key = HKEY::default();
        let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, KEY_READ, &mut key) };
        if r != ERROR_SUCCESS {
            return false;
        }
        unsafe {
            let _ = RegCloseKey(key);
        }
        true
    }

    fn read(&mut self, path: &str, name: Option<&str>) -> Option<String> {
        let path = HSTRING::from(path);
        let name = name.map(HSTRING::from);
        let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
        let mut bytes = 0;
        let get = |data, bytes| unsafe {
            RegGetValueW(HKEY_CURRENT_USER, &path, name, RRF_RT_REG_SZ | RRF_NOEXPAND, None, data, Some(bytes))
        };
        if get(None, &mut bytes) != ERROR_SUCCESS {
            return None;
        }
        let mut value = vec![0u16; (bytes as usize).div_ceil(2)];
        if get(Some(value.as_mut_ptr().cast()), &mut bytes) != ERROR_SUCCESS {
            return None;
        }
        let value = value.get(..bytes as usize / 2)?.strip_suffix(&[0])?;
        String::from_utf16(value).ok()
    }

    fn write(&mut self, path: &str, values: &[(Option<&str>, &str)]) -> Option<bool> {
        let mut key = HKEY::default();
        let r = unsafe {
            RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut key, None)
        };
        if r != ERROR_SUCCESS {
            return None;
        }
        let mut ok = true;
        for (name, value) in values {
            ok &= set_value(key, *name, value);
        }
        unsafe {
            let _ = RegCloseKey(key);
        }
        Some(ok)
    }

    fn delete_tree(&mut self, path: &str) {
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(path));
        }
    }
}

/// A folder Explorer gave through the entry's `"%V"`: a drive's is `C:\`, and quoted that reads
/// back as `C:"` (the backslash before the closing quote makes it a quote, by Windows' own rules
/// for splitting a command line). That one form is the drive's root again; any other argument is
/// as given.
pub fn folder_arg(arg: std::ffi::OsString) -> std::ffi::OsString {
    match arg.to_str().map(str::as_bytes) {
        Some([letter, b':', b'"']) if letter.is_ascii_alphabetic() => format!("{}:\\", *letter as char).into(),
        _ => arg,
    }
}

/// A registry in memory for tests: its keys (paths as given, matched without case, as the
/// registry does), their values, and every step taken in order.
#[cfg(test)]
pub mod fake {
    use super::Hive;

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Step {
        Open(String),
        Write(String, Vec<(Option<String>, String)>),
        Delete(String),
    }

    type Values = Vec<(Option<String>, String)>;
    /// A key's values as a test gives them.
    type Given<'a> = &'a [(Option<&'a str>, &'a str)];

    #[derive(Default)]
    pub struct FakeHive {
        /// The keys there, each with its values (`None` is the default value).
        pub keys: Vec<(String, Values)>,
        pub steps: Vec<Step>,
        /// Keys that cannot be created, and keys whose values cannot be set.
        pub refuse_create: Vec<String>,
        pub refuse_set: Vec<String>,
    }

    fn same(a: &str, b: &str) -> bool {
        a.eq_ignore_ascii_case(b)
    }

    fn same_name(a: &Option<String>, b: Option<&str>) -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(a), Some(b)) => same(a, b),
            _ => false,
        }
    }

    /// `path` is `root` or a key under it.
    fn under(path: &str, root: &str) -> bool {
        same(path, root) || path.get(..root.len()).is_some_and(|p| same(p, root)) && path.as_bytes().get(root.len()) == Some(&b'\\')
    }

    impl FakeHive {
        /// A hive holding `keys` (each with its values) and every key above them.
        pub fn with(keys: &[(&str, Given)]) -> FakeHive {
            let mut h = FakeHive::default();
            for (path, values) in keys {
                h.make(path);
                let at = h.at(path).unwrap();
                h.keys[at].1 = values.iter().map(|(n, v)| (n.map(str::to_string), v.to_string())).collect();
            }
            h
        }

        fn at(&self, path: &str) -> Option<usize> {
            self.keys.iter().position(|(k, _)| same(k, path))
        }

        /// The key and every key above it, as creating a key makes them.
        fn make(&mut self, path: &str) {
            let mut upto = String::new();
            for part in path.split('\\') {
                if !upto.is_empty() {
                    upto.push('\\');
                }
                upto.push_str(part);
                if self.at(&upto).is_none() {
                    self.keys.push((upto.clone(), Vec::new()));
                }
            }
        }

        /// The value `name` of the key at `path`.
        pub fn value(&self, path: &str, name: Option<&str>) -> Option<&str> {
            let (_, values) = &self.keys[self.at(path)?];
            values.iter().find(|(n, _)| same_name(n, name)).map(|(_, v)| v.as_str())
        }

        pub fn has(&self, path: &str) -> bool {
            self.at(path).is_some()
        }

        /// Every key with its values, sorted, for comparing whole hives.
        pub fn all(&self) -> Vec<(String, Values)> {
            let mut all = self.keys.clone();
            all.sort_by_key(|(k, _)| k.to_ascii_lowercase());
            all
        }
    }

    impl Hive for FakeHive {
        fn exists(&mut self, path: &str) -> bool {
            self.steps.push(Step::Open(path.to_string()));
            self.has(path)
        }

        fn read(&mut self, path: &str, name: Option<&str>) -> Option<String> {
            self.value(path, name).map(str::to_string)
        }

        fn write(&mut self, path: &str, values: &[(Option<&str>, &str)]) -> Option<bool> {
            self.steps.push(Step::Write(path.to_string(), values.iter().map(|(n, v)| (n.map(str::to_string), v.to_string())).collect()));
            if self.refuse_create.iter().any(|k| same(k, path)) {
                return None;
            }
            self.make(path);
            if self.refuse_set.iter().any(|k| same(k, path)) {
                return Some(false);
            }
            let at = self.at(path).unwrap();
            for (name, value) in values {
                let slot = &mut self.keys[at].1;
                match slot.iter_mut().find(|(n, _)| same_name(n, *name)) {
                    Some(v) => v.1 = value.to_string(),
                    None => slot.push((name.map(str::to_string), value.to_string())),
                }
            }
            Some(true)
        }

        fn delete_tree(&mut self, path: &str) {
            self.steps.push(Step::Delete(path.to_string()));
            self.keys.retain(|(k, _)| !under(k, path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{FakeHive, Step};
    use super::*;

    const EXE: &str = r"C:\Program Files\Sprawl\sprawl.exe";
    const DIR: &str = r"Software\Classes\Directory\shell\Sprawl";
    const DRIVE: &str = r"Software\Classes\Drive\shell\Sprawl";

    /// Another program's entries and keys near Sprawl's, which nothing here may touch.
    fn others() -> FakeHive {
        FakeHive::with(&[
            (r"Software\Classes\Directory\shell\Other", &[(None, "Other app")]),
            (r"Software\Classes\Directory\shell\Other\command", &[(None, "other.exe %1")]),
            (r"Software\Classes\Drive\shell\Other", &[(None, "Other app")]),
            (r"Software\Classes\Directory\shell\SprawlPlus", &[(None, "Not ours")]),
            (r"Software\Classes\Directory\Background\shell\Sprawl", &[(None, "Not this key")]),
            (r"Software\Sprawl", &[(Some("x"), "y")]),
        ])
    }

    fn write(path: &str, values: &[(Option<&str>, &str)]) -> Step {
        Step::Write(path.into(), values.iter().map(|(n, v)| (n.map(str::to_string), v.to_string())).collect())
    }

    #[test]
    fn adding_writes_exactly_the_four_keys_and_their_values_with_the_exe_quoted() {
        let mut h = FakeHive::default();
        assert!(set_in(&mut h, true, Some(EXE)));
        let icon = r#""C:\Program Files\Sprawl\sprawl.exe",0"#;
        let cmd = r#""C:\Program Files\Sprawl\sprawl.exe" "%V""#;
        assert_eq!((icon_value(EXE).as_str(), command_line(EXE).as_str()), (icon, cmd));
        assert_eq!(h.steps, vec![
            write(DIR, &[(None, "Scan with Sprawl"), (Some("Icon"), icon)]),
            write(&format!(r"{DIR}\command"), &[(None, cmd)]),
            write(DRIVE, &[(None, "Scan with Sprawl"), (Some("Icon"), icon)]),
            write(&format!(r"{DRIVE}\command"), &[(None, cmd)]),
        ]);
        assert_eq!(h.value(DIR, None), Some("Scan with Sprawl"));
        assert_eq!(h.value(DRIVE, Some("Icon")), Some(icon));
        assert_eq!(h.value(&format!(r"{DRIVE}\command"), None), Some(cmd));
        assert!(installed_in(&mut h));
    }

    #[test]
    fn removing_deletes_only_the_two_sprawl_keys_and_leaves_every_other_key() {
        let mut h = others();
        let before = h.all();
        assert!(set_in(&mut h, true, Some(EXE)));
        assert!(set_in(&mut h, false, None));
        assert_eq!(h.steps[4..], [Step::Delete(DIR.into()), Step::Delete(DRIVE.into())]);
        assert!(!h.has(DIR) && !h.has(&format!(r"{DIR}\command")) && !h.has(DRIVE) && !h.has(&format!(r"{DRIVE}\command")));
        assert!(!installed_in(&mut h));
        // the hive is as it was: every other key there still, with its values
        assert_eq!(h.all(), before);
        // from an empty hive, the keys above Sprawl's that the add made stay, as 1.0.16 left them
        let mut h = FakeHive::default();
        set_in(&mut h, true, Some(EXE));
        set_in(&mut h, false, None);
        let left: Vec<String> = h.all().into_iter().map(|(k, _)| k).collect();
        assert_eq!(left, [r"Software", r"Software\Classes", r"Software\Classes\Directory", r"Software\Classes\Directory\shell", r"Software\Classes\Drive", r"Software\Classes\Drive\shell"]);
    }

    #[test]
    fn removing_when_nothing_is_there_says_done_and_changes_nothing() {
        let mut h = others();
        let before = h.all();
        assert!(set_in(&mut h, false, Some(EXE)));
        assert_eq!(h.steps, [Step::Delete(DIR.into()), Step::Delete(DRIVE.into())]);
        assert_eq!(h.all(), before);
    }

    #[test]
    fn adding_fails_without_the_exe_and_stops_at_a_key_it_cannot_make() {
        let mut h = FakeHive::default();
        assert!(!set_in(&mut h, true, None));
        assert!(h.steps.is_empty(), "nothing written without the program's path");
        // the drive's key cannot be made: false, and its command is not tried
        let mut h = FakeHive { refuse_create: vec![DRIVE.into()], ..FakeHive::default() };
        assert!(!set_in(&mut h, true, Some(EXE)));
        assert_eq!(h.steps.len(), 3);
        assert!(h.has(&format!(r"{DIR}\command")), "what was made before stays, as in 1.0.16");
        // a value that cannot be set: false, and every key is still tried
        let mut h = FakeHive { refuse_set: vec![DIR.into()], ..FakeHive::default() };
        assert!(!set_in(&mut h, true, Some(EXE)));
        assert_eq!(h.steps.len(), 4);
    }

    #[test]
    fn nothing_of_the_old_name_opens_one_key_and_changes_nothing() {
        let mut h = others();
        let before = h.all();
        migrate_in(&mut h, Some(EXE));
        assert_eq!(h.steps, [Step::Open(OLD_KEYS[0].into())]);
        assert_eq!(h.all(), before);
        // only the drive's old key: left as it is (1.0.16 asks the folder's)
        let mut h = FakeHive::with(&[(OLD_KEYS[1], &[(None, "Scan with DiskTree")])]);
        migrate_in(&mut h, Some(EXE));
        assert!(h.has(OLD_KEYS[1]) && !h.has(DIR));
        assert_eq!(h.steps, [Step::Open(OLD_KEYS[0].into())]);
    }

    #[test]
    fn the_entry_disktree_wrote_becomes_sprawl_s_and_nothing_else_changes() {
        // DiskTree's own writer (before the rename): the same form under its name
        let old = r"C:\Users\me\AppData\Local\DiskTree\disktree.exe";
        let (icon, cmd) = (icon_value(old), command_line(old));
        let mut h = others();
        let before = h.all();
        for k in OLD_KEYS {
            h.write(k, &[(None, "Scan with DiskTree"), (Some("Icon"), &icon)]);
            h.write(&format!(r"{k}\command"), &[(None, &cmd)]);
        }
        h.steps.clear();
        migrate_in(&mut h, Some(EXE));
        assert_eq!(h.steps[..3], [Step::Open(OLD_KEYS[0].into()), Step::Delete(OLD_KEYS[0].into()), Step::Delete(OLD_KEYS[1].into())]);
        assert_eq!(h.steps[3..], [
            write(DIR, &[(None, "Scan with Sprawl"), (Some("Icon"), &icon_value(EXE))]),
            write(&format!(r"{DIR}\command"), &[(None, &command_line(EXE))]),
            write(DRIVE, &[(None, "Scan with Sprawl"), (Some("Icon"), &icon_value(EXE))]),
            write(&format!(r"{DRIVE}\command"), &[(None, &command_line(EXE))]),
        ]);
        // the hive is as it was, with Sprawl's four keys in place of DiskTree's
        let mut sprawl = others();
        set_in(&mut sprawl, true, Some(EXE));
        assert_eq!(h.all(), sprawl.all());
        assert!(before.iter().all(|key| h.all().contains(key)));
        // a second start finds nothing to move
        h.steps.clear();
        migrate_in(&mut h, Some(EXE));
        assert_eq!(h.steps, [Step::Open(OLD_KEYS[0].into())]);
    }

    #[test]
    fn preview_commands_and_icons_are_refreshed_only_in_sprawls_keys() {
        let installs = [PathBuf::from(r"C:\Users\me\AppData\Local\Programs\Sprawl")];
        for preview in [
            r"c:\Program Files\sprawl\SPRAWL-NEXT.EXE",
            r"C:\Users\me\AppData\Local\Programs\Sprawl\sprawl-next.exe",
        ] {
            let mut h = others();
            let neighbour = r"Software\Classes\Directory\shell\SprawlPlus\command";
            h.write(neighbour, &[(None, &command_line(preview))]);
            let before = h.all();
            set_in(&mut h, true, Some(preview));
            h.write(DIR, &[(Some("Extended"), "")]);
            h.steps.clear();
            refresh_preview_in(&mut h, EXE, &installs, |_| false);
            for key in MENU_KEYS {
                assert_eq!(h.value(key, Some("Icon")), Some(icon_value(EXE).as_str()));
                assert_eq!(h.value(&format!(r"{key}\command"), None), Some(command_line(EXE).as_str()));
                assert_eq!(h.value(key, None), Some(TEXT));
            }
            assert_eq!(h.value(DIR, Some("Extended")), Some(""));
            assert_eq!(h.steps.len(), 4);
            assert!(before.iter().all(|entry| h.all().contains(entry)));

            h.steps.clear();
            refresh_preview_in(&mut h, EXE, &installs, |_| false);
            assert!(h.steps.is_empty());
        }
    }

    #[test]
    fn a_preview_build_folder_must_belong_to_a_sprawl_checkout() {
        let in_checkout = |dir: &Path| dir == Path::new(r"D:\Source\worktree");
        for (preview, refreshes) in [
            (r"D:\Source\worktree\target\debug\sprawl-next.exe", true),
            (r"D:\Source\worktree\target\x86_64-pc-windows-msvc\release\sprawl-next.exe", true),
            (r"D:\Source\worktree\target\release\..\debug\sprawl-next.exe", false),
            (r"D:\Source\worktree\Saved\sprawl-next.exe", false),
            (r"D:\Another Project\target\release\sprawl-next.exe", false),
        ] {
            let mut h = FakeHive::default();
            set_in(&mut h, true, Some(preview));
            h.steps.clear();
            refresh_preview_in(&mut h, EXE, &[], in_checkout);
            let expected = if refreshes { EXE } else { preview };
            assert_eq!(h.value(DRIVE, Some("Icon")), Some(icon_value(expected).as_str()), "{preview}");
            assert_eq!(h.steps.len(), if refreshes { 4 } else { 0 }, "{preview}");
        }
    }

    #[test]
    fn preview_refresh_leaves_edited_mismatched_and_missing_values_alone() {
        let preview = r"C:\Program Files\Sprawl\sprawl-next.exe";
        let cmd = format!(r"{DRIVE}\command");
        let install = [PathBuf::from(r"D:\Programs\Sprawl")];
        let unknown = r"C:\My Tools\sprawl-next.exe";
        let command = command_line(preview);
        let icon = icon_value(preview);
        for (command, icon) in [
            (Some(command_line(unknown)), Some(icon_value(unknown))),
            (Some(r#""C:\Program Files\Sprawl\sprawl-next.exe" --custom "%V""#.into()), Some(icon.clone())),
            (Some(command.clone()), Some(r#""C:\Program Files\Sprawl\sprawl-next.exe",1"#.into())),
            (Some(command.clone()), Some(icon_value(r"D:\Programs\Sprawl\sprawl-next.exe"))),
            (Some(command.clone()), None),
            (None, Some(icon)),
        ] {
            let command_values = command.as_deref().map(|value| (None, value));
            let icon_values = icon.as_deref().map(|value| (Some("Icon"), value));
            let mut values = vec![(None, TEXT)];
            values.extend(icon_values);
            let mut h = FakeHive::with(&[(DRIVE, &values), (&cmd, command_values.as_slice())]);
            let before = h.all();
            refresh_preview_in(&mut h, EXE, &install, |_| false);
            assert_eq!(h.all(), before);
            assert!(h.steps.is_empty());
        }
    }

    #[test]
    fn preview_refresh_requires_the_original_display_name() {
        let preview = r"C:\Program Files\Sprawl\sprawl-next.exe";
        let cmd = format!(r"{DRIVE}\command");
        for label in [None, Some("Scan this drive"), Some("")] {
            let mut values = vec![(Some("Icon"), icon_value(preview))];
            values.extend(label.map(|text| (None, text.into())));
            let values: Vec<_> = values.iter().map(|(name, value)| (*name, value.as_str())).collect();
            let mut hive = FakeHive::with(&[(DRIVE, &values), (&cmd, &[(None, &command_line(preview))])]);
            refresh_preview_in(&mut hive, EXE, &[], |_| false);
            assert!(hive.steps.is_empty(), "{label:?}");
        }
    }

    #[test]
    fn a_refused_preview_command_write_keeps_the_pair_for_the_next_startup() {
        let preview = r"C:\Program Files\Sprawl\sprawl-next.exe";
        let cmd = format!(r"{DRIVE}\command");
        let mut h = FakeHive::with(&[(DRIVE, &[(None, TEXT), (Some("Icon"), &icon_value(preview))]), (&cmd, &[(None, &command_line(preview))])]);
        h.refuse_set.push(cmd.clone());
        refresh_preview_in(&mut h, EXE, &[], |_| false);
        assert_eq!(h.value(DRIVE, Some("Icon")), Some(icon_value(preview).as_str()));
        h.refuse_set.clear();
        refresh_preview_in(&mut h, EXE, &[], |_| false);
        assert_eq!(h.value(DRIVE, Some("Icon")), Some(icon_value(EXE).as_str()));
        assert_eq!(h.value(&cmd, None), Some(command_line(EXE).as_str()));
        assert!(!h.has(DIR));
    }

    #[test]
    fn a_drive_root_from_explorer_reads_back_as_the_root() {
        use std::ffi::OsString;
        assert_eq!(folder_arg(OsString::from("C:\"")), OsString::from(r"C:\"));
        assert_eq!(folder_arg(OsString::from("e:\"")), OsString::from(r"e:\"));
        for same in [r"C:\", r"D:\Photos", "C:", "1:\"", "CD:\"", r#"D:\a""#, "--dark"] {
            assert_eq!(folder_arg(OsString::from(same)), OsString::from(same));
        }
    }
}
