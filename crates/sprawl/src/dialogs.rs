//! Shell dialogs and integration: folder and file pickers, restarting elevated, and the
//! "Scan with Sprawl" entry in Explorer's right-click menu (per user, no admin needed).

pub use sprawl_shell::dialogs::{pick_csv, pick_folders, pick_setting_folder, pick_uninstaller};

/// The stock Windows colour dialog. The theme is not changed unless the user confirms.
pub(crate) fn pick_colour(owner: isize, initial_rgb: u32) -> Option<u32> {
    sprawl_shell::theme_colours::pick_colour(owner, initial_rgb)
}

/// Start this program again elevated (the UAC prompt appears) with `args`: the shared code's.
pub use sprawl_shell::elevate::restart_elevated;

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

/// Add or remove "Scan with Sprawl" on folders and drives in Explorer (the shared code's).
pub fn set_explorer_menu(on: bool) -> bool {
    sprawl_shell::explorer_menu::set(on)
}

/// Move a "Scan with DiskTree" entry left by the app's old name over to the new name.
pub fn migrate_explorer_menu() {
    sprawl_shell::explorer_menu::migrate()
}

pub fn explorer_menu_installed() -> bool {
    sprawl_shell::explorer_menu::installed()
}
