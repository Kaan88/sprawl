//! The scheduled check's temporary Windows notification icon and hidden message window.

use std::cell::Cell;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NIM_SETVERSION, NIN_BALLOONHIDE, NIN_BALLOONTIMEOUT, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
    NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, LoadImageW, PostQuitMessage, RegisterClassW, SetTimer, TranslateMessage,
    UnregisterClassW, IMAGE_ICON, MSG, SM_CXSMICON, SM_CYSMICON, WM_APP, WM_CLOSE, WM_TIMER, WNDCLASSW,
};

const WM_TRAY: u32 = WM_APP + 1;
const TIMEOUT_MS: u32 = 120_000;

thread_local! {
    static CLICKED: Cell<bool> = const { Cell::new(false) };
}

fn end_notice(message: u32, event: LPARAM) -> Option<bool> {
    match (message, (event & 0xffff) as u32) {
        (WM_TRAY, NIN_BALLOONUSERCLICK) => Some(true),
        (WM_TRAY, NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT) | (WM_TIMER | WM_CLOSE, _) => Some(false),
        _ => None,
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if let Some(clicked) = end_notice(message, l) {
        if clicked {
            CLICKED.set(true);
        }
        unsafe { PostQuitMessage(0) };
        return 0;
    }
    unsafe { DefWindowProcW(window, message, w, l) }
}

fn copy(dst: &mut [u16], text: &str) {
    let mut used = 0;
    for ch in text.chars() {
        let end = used + ch.len_utf16();
        if end >= dst.len() {
            break;
        }
        ch.encode_utf16(&mut dst[used..end]);
        used = end;
    }
    dst[used] = 0;
}

fn with_tray_icon(data: &mut NOTIFYICONDATAW, notify: impl Fn(u32, &NOTIFYICONDATAW) -> bool, posted: impl FnOnce(), wait: impl FnOnce() -> bool) -> bool {
    if !notify(NIM_ADD, data) {
        return false;
    }
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    notify(NIM_SETVERSION, data);
    posted();
    let clicked = wait();
    notify(NIM_DELETE, data);
    clicked
}

/// Returns true only for a click on the notification. Removes the icon when the wait ends.
pub(crate) fn show(title: &str, body: &str, posted: &mut dyn FnMut()) -> bool {
    CLICKED.set(false);
    let class: Vec<_> = "SprawlAlert\0".encode_utf16().collect();
    let name: Vec<_> = "Sprawl\0".encode_utf16().collect();
    // The class, window, icon and message loop all belong to this thread.
    unsafe {
        let instance = GetModuleHandleW(null());
        let registration = WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: instance, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        if RegisterClassW(&registration) == 0 {
            return false;
        }
        let window = CreateWindowExW(0, class.as_ptr(), name.as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), instance, null());
        if window.is_null() {
            UnregisterClassW(class.as_ptr(), instance);
            return false;
        }
        let clicked = if SetTimer(window, 1, TIMEOUT_MS, None) != 0 {
            let icon = LoadImageW(instance, std::ptr::without_provenance(1), IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), 0);
            let mut data: NOTIFYICONDATAW = std::mem::zeroed();
            data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = window;
            data.uID = 1;
            data.uFlags = NIF_MESSAGE | NIF_TIP | NIF_INFO;
            if !icon.is_null() {
                data.uFlags |= NIF_ICON;
                data.hIcon = icon;
            }
            data.uCallbackMessage = WM_TRAY;
            data.dwInfoFlags = NIIF_WARNING;
            copy(&mut data.szTip, "Sprawl");
            copy(&mut data.szInfoTitle, title);
            copy(&mut data.szInfo, body);
            let clicked = with_tray_icon(&mut data, |action, data| Shell_NotifyIconW(action, data) != 0, posted, || {
                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                CLICKED.get()
            });
            if !icon.is_null() {
                DestroyIcon(icon);
            }
            clicked
        } else {
            false
        };
        DestroyWindow(window);
        UnregisterClassW(class.as_ptr(), instance);
        clicked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_balloon_click_requests_a_scan() {
        let lparam = |event| (0x10000 | event) as LPARAM;
        assert_eq!(end_notice(WM_TRAY, lparam(NIN_BALLOONUSERCLICK)), Some(true));
        assert_eq!(end_notice(WM_TRAY, lparam(NIN_BALLOONHIDE)), Some(false));
        assert_eq!(end_notice(WM_TRAY, lparam(NIN_BALLOONTIMEOUT)), Some(false));
        assert_eq!(end_notice(WM_TIMER, 0), Some(false));
        assert_eq!(end_notice(WM_CLOSE, 0), Some(false));
        assert_eq!(end_notice(WM_TRAY, 0), None);
    }

    #[test]
    fn a_registered_icon_is_deleted_when_the_notice_ends() {
        use std::cell::RefCell;

        for event in [NIN_BALLOONUSERCLICK, NIN_BALLOONHIDE, NIN_BALLOONTIMEOUT] {
            let actions = RefCell::new(Vec::new());
            let clicked = with_tray_icon(&mut NOTIFYICONDATAW::default(), |action, _| {
                actions.borrow_mut().push(action);
                true
            }, || {}, || end_notice(WM_TRAY, event as LPARAM).unwrap());
            assert_eq!(clicked, event == NIN_BALLOONUSERCLICK);
            assert_eq!(actions.into_inner(), [NIM_ADD, NIM_SETVERSION, NIM_DELETE]);
        }
        assert!(!with_tray_icon(&mut NOTIFYICONDATAW::default(), |action, _| {
            assert_eq!(action, NIM_ADD);
            false
        }, || panic!("no icon was posted"), || panic!("no icon to wait for")));
    }

    #[test]
    fn receipt_is_given_before_waiting_for_a_click() {
        let posted = Cell::new(false);
        assert!(!with_tray_icon(&mut NOTIFYICONDATAW::default(), |_, _| true, || posted.set(true), || {
            assert!(posted.get());
            false
        }));
    }

    #[test]
    fn notification_buffers_end_with_nul_and_keep_whole_characters() {
        let mut short = [0; 3];
        copy(&mut short, "a🗂");
        assert_eq!(short, [b'a' as u16, 0, 0]);
        let mut fits = [0; 3];
        copy(&mut fits, "🗂a");
        assert_eq!(String::from_utf16(&fits[..2]).unwrap(), "🗂");
        assert_eq!(fits[2], 0);
    }
}
