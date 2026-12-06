//! Shell dialogs and integration: folder and file pickers, restarting elevated, and the
//! "Scan with Sprawl" entry in Explorer's right-click menu (per user, no admin needed).

use std::path::PathBuf;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, ShellExecuteW, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
    FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

fn open_dialog(owner: isize, title: &str, folders: bool, multi: bool, csv: bool) -> Vec<PathBuf> {
    let run = || -> windows::core::Result<Vec<PathBuf>> {
        unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let mut opts = d.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
            if folders {
                opts |= FOS_PICKFOLDERS;
            } else {
                opts |= FOS_FILEMUSTEXIST;
            }
            if multi {
                opts |= FOS_ALLOWMULTISELECT;
            }
            d.SetOptions(opts)?;
            d.SetTitle(&HSTRING::from(title))?;
            if csv {
                let specs = [
                    COMDLG_FILTERSPEC { pszName: w!("CSV files (WizTree or Sprawl export)"), pszSpec: w!("*.csv") },
                    COMDLG_FILTERSPEC { pszName: w!("All files"), pszSpec: w!("*.*") },
                ];
                d.SetFileTypes(&specs)?;
            }
            if d.Show(Some(hwnd(owner))).is_err() {
                return Ok(Vec::new()); // cancelled
            }
            let items = d.GetResults()?;
            let mut out = Vec::new();
            for i in 0..items.GetCount()? {
                let p = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                out.push(PathBuf::from(p.to_string().unwrap_or_default()));
                CoTaskMemFree(Some(p.0 as *const _));
            }
            Ok(out)
        }
    };
    run().unwrap_or_else(|e| {
        eprintln!("dialog: {e}");
        Vec::new()
    })
}

/// Pick one folder, or several with `multi`.
pub fn pick_folders(owner: isize, multi: bool) -> Vec<PathBuf> {
    let title = if multi { "Select folders or drives to scan together" } else { "Select a folder to scan" };
    open_dialog(owner, title, true, multi, false)
}

/// Pick one folder for a setting, with a title that names what it is for.
pub fn pick_setting_folder(owner: isize, title: &str) -> Option<PathBuf> {
    open_dialog(owner, title, true, false, false).into_iter().next()
}

pub fn pick_csv(owner: isize) -> Option<PathBuf> {
    open_dialog(owner, "Open a CSV file exported by WizTree or Sprawl", false, false, true).into_iter().next()
}

pub fn pick_uninstaller(owner: isize) -> Option<PathBuf> {
    open_dialog(owner, "Choose an uninstaller executable (.exe)", false, false, false).into_iter().next()
}

/// The stock Windows colour dialog. The theme is not changed unless the user confirms.
pub(crate) fn pick_colour(owner: isize, initial_rgb: u32) -> Option<u32> {
    #[repr(C)]
    struct ChooseColour {
        size: u32,
        owner: isize,
        instance: isize,
        result: u32,
        custom: *mut u32,
        flags: u32,
        data: isize,
        hook: usize,
        template: *const u16,
    }
    #[link(name = "comdlg32")]
    unsafe extern "system" { fn ChooseColorW(c: *mut ChooseColour) -> i32; }
    let swap = |c: u32| ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF);
    let mut custom = [0x00FF_FFFF; 16];
    let mut c = ChooseColour { size: std::mem::size_of::<ChooseColour>() as u32, owner, instance: 0,
        result: swap(initial_rgb), custom: custom.as_mut_ptr(), flags: 3, data: 0, hook: 0, template: std::ptr::null() };
    (unsafe { ChooseColorW(&mut c) } != 0).then(|| swap(c.result))
}

/// Start this program again elevated (the UAC prompt appears) with `args`. False when the
/// user declined or it failed.
pub fn restart_elevated(owner: isize, args: &str) -> bool {
    // a copy other programs running as the user can change is never started elevated
    if !sprawl_install::machine::may_elevate() {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    let r = unsafe {
        ShellExecuteW(Some(hwnd(owner)), w!("runas"), &HSTRING::from(exe.as_os_str()), &HSTRING::from(args), PCWSTR::null(), SW_SHOWNORMAL)
    };
    r.0 as isize > 32
}

/// SHELLEXECUTEINFOW, as shell32 lays it out.
#[repr(C)]
struct ShellExecuteInfo {
    size: u32,
    mask: u32,
    hwnd: isize,
    verb: *const u16,
    file: *const u16,
    parameters: *const u16,
    directory: *const u16,
    show: i32,
    inst_app: isize,
    id_list: *mut core::ffi::c_void,
    class: *const u16,
    class_key: isize,
    hot_key: u32,
    icon_or_monitor: isize,
    process: isize,
}

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteExW(info: *mut ShellExecuteInfo) -> i32;
}

/// Start `exe` as administrator (the UAC prompt appears) and keep its process: None when the
/// user declined or it failed; Some(None) when it started but Windows gave no process to wait
/// on. The handle can be waited on from this, unelevated, process.
pub fn run_elevated_process(owner: isize, exe: &std::path::Path, args: &str) -> Option<Option<std::os::windows::io::OwnedHandle>> {
    use std::os::windows::io::FromRawHandle;
    let wide = |s: &std::ffi::OsStr| -> Vec<u16> { std::os::windows::ffi::OsStrExt::encode_wide(s).chain(Some(0)).collect() };
    let (verb, file, parameters) = (wide("runas".as_ref()), wide(exe.as_os_str()), wide(args.as_ref()));
    let mut info = ShellExecuteInfo {
        size: std::mem::size_of::<ShellExecuteInfo>() as u32,
        // SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC: the process's handle, and the start done
        // by the time this returns
        mask: 0x40 | 0x100,
        hwnd: owner,
        verb: verb.as_ptr(),
        file: file.as_ptr(),
        parameters: parameters.as_ptr(),
        directory: std::ptr::null(),
        show: 1, // SW_SHOWNORMAL
        inst_app: 0,
        id_list: std::ptr::null_mut(),
        class: std::ptr::null(),
        class_key: 0,
        hot_key: 0,
        icon_or_monitor: 0,
        process: 0,
    };
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return None;
    }
    Some((info.process != 0).then(|| unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(info.process as _) }))
}

/// Command-line argument quoting for a path, as CommandLineToArgvW reads it back: an embedded
/// `"` is escaped, and a run of backslashes before a `"` or the closing quote is doubled
/// (`C:\` becomes `"C:\\"`; `"C:\"` would read as `C:"`).
pub fn quote(p: &std::path::Path) -> String {
    quote_arg(&p.display().to_string())
}

/// [`quote`] for any argument.
pub fn quote_arg(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    let mut slashes = 0usize;
    for c in s.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                // the backslashes before it doubled, then the quote escaped
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    // before the closing quote, doubled
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

#[cfg(test)]
mod quote_tests {
    use super::quote_arg;

    /// How CommandLineToArgvW splits a command line (its rules since 2008).
    fn argv(line: &str) -> Vec<String> {
        let (mut out, mut cur, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
        let cs: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < cs.len() {
            let c = cs[i];
            if c == '\\' {
                let mut n = 0;
                while i < cs.len() && cs[i] == '\\' {
                    n += 1;
                    i += 1;
                }
                if cs.get(i) == Some(&'"') {
                    cur.extend(std::iter::repeat_n('\\', n / 2));
                    if n % 2 == 1 {
                        cur.push('"');
                        i += 1;
                    }
                } else {
                    cur.extend(std::iter::repeat_n('\\', n));
                }
                any = true;
                continue;
            }
            if c == '"' {
                if quoted && cs.get(i + 1) == Some(&'"') {
                    cur.push('"');
                    i += 2;
                    continue;
                }
                quoted = !quoted;
                any = true;
            } else if c == ' ' && !quoted {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            } else {
                cur.push(c);
                any = true;
            }
            i += 1;
        }
        if any {
            out.push(cur);
        }
        out
    }

    #[test]
    fn quoted_arguments_read_back_as_they_were() {
        for s in [r"C:\", r"C:\x\\", r"C:\Program Files\x", r#"a"b"#, r#"a\"b"#, r#"\\"x\"#, "", "plain", r"\\server\share\"] {
            let q = quote_arg(s);
            assert_eq!(argv(&format!("{q} {q}")), vec![s.to_string(), s.to_string()], "{s:?} quoted as {q}");
        }
        assert_eq!(quote_arg(r"C:\"), r#""C:\\""#);
        assert_eq!(quote_arg(r"C:\x\\"), r#""C:\x\\\\""#);
        assert_eq!(quote_arg(r#"a"b"#), r#""a\"b""#);
    }
}

const MENU_KEYS: [&str; 2] = [r"Software\Classes\Directory\shell\Sprawl", r"Software\Classes\Drive\shell\Sprawl"];

fn set_value(key: HKEY, name: PCWSTR, value: &str) -> bool {
    let data: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    let bytes = unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2) };
    unsafe { RegSetValueExW(key, name, None, REG_SZ, Some(bytes)) == ERROR_SUCCESS }
}

fn create(path: &str) -> Option<HKEY> {
    let mut key = HKEY::default();
    let r = unsafe {
        RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut key, None)
    };
    (r == ERROR_SUCCESS).then_some(key)
}

/// Add or remove "Scan with Sprawl" on folders and drives in Explorer.
pub fn set_explorer_menu(on: bool) -> bool {
    if crate::settings::read_only() { return false; }
    if !on {
        for k in MENU_KEYS {
            unsafe {
                let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(k));
            }
        }
        return true;
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    let exe = exe.display().to_string();
    let mut ok = true;
    for k in MENU_KEYS {
        let Some(key) = create(k) else { return false };
        ok &= set_value(key, PCWSTR::null(), "Scan with Sprawl");
        ok &= set_value(key, w!("Icon"), &format!("\"{exe}\",0"));
        unsafe {
            let _ = RegCloseKey(key);
        }
        let Some(cmd) = create(&format!(r"{k}\command")) else { return false };
        ok &= set_value(cmd, PCWSTR::null(), &format!("\"{exe}\" \"%V\""));
        unsafe {
            let _ = RegCloseKey(cmd);
        }
    }
    ok
}

/// Move a "Scan with DiskTree" entry left by the app's old name over to the new name.
pub fn migrate_explorer_menu() {
    if crate::settings::read_only() { return; }
    let old = r"Software\Classes\Directory\shell\DiskTree";
    let mut key = HKEY::default();
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(old), None, KEY_READ, &mut key) } != ERROR_SUCCESS {
        return;
    }
    unsafe {
        let _ = RegCloseKey(key);
        for k in [old, r"Software\Classes\Drive\shell\DiskTree"] {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(k));
        }
    }
    set_explorer_menu(true);
}

pub fn explorer_menu_installed() -> bool {
    if crate::settings::read_only() { return false; }
    let mut key = HKEY::default();
    let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(MENU_KEYS[0]), None, KEY_READ, &mut key) };
    if r == ERROR_SUCCESS {
        unsafe {
            let _ = RegCloseKey(key);
        }
        true
    } else {
        false
    }
}
