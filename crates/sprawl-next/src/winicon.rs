//! The window's icon on Windows, and its handle: the program's own icon resource (number 1,
//! embedded by `build.rs`) given to the window, so the taskbar and Alt+Tab show Sprawl's icon.
//!
//! The toolkit's host sets no window icon on Windows (its `Config::icon_png` is the X11 icon
//! only), so this stands in until the host has one; it is the WinUI front end's
//! `win32::set_app_icon`. A window that is not a Win32 window, or a program built without the
//! icon, is left as it is.

use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[link(name = "user32")]
extern "system" {
    fn LoadImageW(inst: isize, name: *const u16, kind: u32, cx: i32, cy: i32, load: u32) -> isize;
    fn GetSystemMetrics(index: i32) -> i32;
    fn SendMessageW(hwnd: isize, msg: u32, w: usize, l: isize) -> isize;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
}

pub fn set(window: &winit::window::Window) {
    const IMAGE_ICON: u32 = 1;
    const WM_SETICON: u32 = 0x0080;
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::Win32(h) = handle.as_raw() else { return };
    let hwnd = h.hwnd.get();
    // SAFETY: `hwnd` is this process's live window (the host lends it for the call), the
    // module handle is this program's, and resource number 1 is passed as MAKEINTRESOURCE.
    // LoadImageW answers 0 when there is no such icon, and nothing is sent then.
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        // ICON_BIG takes SM_CXICON by SM_CYICON, ICON_SMALL SM_CXSMICON by SM_CYSMICON
        for (which, cx, cy) in [(1usize, 11, 12), (0usize, 49, 50)] {
            let icon = LoadImageW(inst, std::ptr::without_provenance::<u16>(1), IMAGE_ICON, GetSystemMetrics(cx), GetSystemMetrics(cy), 0);
            if icon != 0 {
                SendMessageW(hwnd, WM_SETICON, which, icon);
            }
        }
    }
}

/// The window's Win32 handle, for a system call that needs an owner window (Explorer's own
/// menu, `sprawl_shell::shellmenu`). None when the window is not a Win32 window.
pub fn hwnd(window: &winit::window::Window) -> Option<isize> {
    let handle = window.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}
