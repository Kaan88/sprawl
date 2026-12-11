//! The window's questions (Stop and close, Close anyway, Uncompress) as Windows' task dialog,
//! with 1.0.16's labels on its buttons (`crates/sprawl/src/ask.rs`: the action's own word, and
//! No) and No the default: Enter starts on No, Esc and the close box answer No. The dialog is
//! modal to the window that asks: the host hands its handle in (never whichever window is
//! active at the time).
//!
//! The task dialog is in Common Controls 6 only, which this program's own manifest doesn't ask
//! for (asking would change how Windows draws every common control in the process). So the
//! build embeds a second manifest that asks for it (resource 3, which Windows never applies by
//! itself), and a question activates it just for its dialog and finds `TaskDialogIndirect` then.
//! When any of that fails (no such resource in a build without the SDK's rc.exe), the question
//! is Windows' message box instead: OK and Cancel, Cancel the default.
//!
//! The calls are declared here rather than through more windows-sys features (as `regclean`
//! does, for the same reason: the command line of windows-sys's build).

use std::ffi::c_void;

/// The action's button, and No's (the dialog's own Cancel: Esc and the close box give it too).
pub const YES_ID: i32 = 100;
pub const NO_ID: i32 = 2;
/// The resource with the manifest that asks for Common Controls 6 (`build.rs`).
const MANIFEST_RESOURCE: usize = 3;
/// Esc and the close box answer No; the dialog sits over the window that asks.
const FLAGS: i32 = 0x0008 | 0x1000;
/// The warning icon (`TD_WARNING_ICON`).
const WARNING_ICON: usize = 0xFFFF;

type Pcwstr = *const u16;

#[repr(C, packed(1))]
struct Button {
    id: i32,
    text: Pcwstr,
}

/// `TASKDIALOGCONFIG`, packed as commctrl.h packs it.
#[repr(C, packed(1))]
struct Config {
    size: u32,
    parent: *mut c_void,
    instance: *mut c_void,
    flags: i32,
    common_buttons: i32,
    title: Pcwstr,
    main_icon: Pcwstr,
    main_instruction: Pcwstr,
    content: Pcwstr,
    buttons_n: u32,
    buttons: *const Button,
    default_button: i32,
    radios_n: u32,
    radios: *const Button,
    default_radio: i32,
    verification: Pcwstr,
    expanded: Pcwstr,
    expanded_control: Pcwstr,
    collapsed_control: Pcwstr,
    footer_icon: Pcwstr,
    footer: Pcwstr,
    callback: *const c_void,
    callback_data: isize,
    width: u32,
}

/// `ACTCTXW`.
#[repr(C)]
struct ActCtx {
    size: u32,
    flags: u32,
    source: Pcwstr,
    arch: u16,
    lang: u16,
    assembly_dir: Pcwstr,
    resource_name: Pcwstr,
    application_name: Pcwstr,
    module: *mut c_void,
}

const ACTCTX_FLAG_RESOURCE_NAME_VALID: u32 = 0x008;

#[link(name = "kernel32")]
extern "system" {
    fn CreateActCtxW(ctx: *const ActCtx) -> *mut c_void;
    fn ActivateActCtx(ctx: *mut c_void, cookie: *mut usize) -> i32;
    fn DeactivateActCtx(flags: u32, cookie: usize) -> i32;
    fn ReleaseActCtx(ctx: *mut c_void);
    fn LoadLibraryW(name: Pcwstr) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

type TaskDialogIndirect = unsafe extern "system" fn(*const Config, *mut i32, *mut i32, *mut i32) -> i32;

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The buttons a question shows, in order: the action's (1.0.16's word), and No.
pub fn buttons(action: &str) -> [(i32, String); 2] {
    [(YES_ID, action.to_string()), (NO_ID, "No".to_string())]
}

/// The button Enter starts on.
pub fn default_button() -> i32 {
    NO_ID
}

/// The dialog's answer is the action's button (No, Esc, the close box and a failure are no).
pub fn answered_yes(id: i32) -> bool {
    id == YES_ID
}

/// Asks `title` / `text` with the action `button`, modal to the window `owner` (its handle, from
/// the host): true for the action. The task dialog, else the message box (see the module's
/// words).
pub fn ask(owner: Option<isize>, title: &str, text: &str, button: &str) -> bool {
    match task_dialog(owner, title, text, button) {
        Some(id) => answered_yes(id),
        None => message_box(owner, title, text, button),
    }
}

/// The window a question is modal to: the one the host handed in, or none.
fn parent(owner: Option<isize>) -> *mut c_void {
    owner.map_or(std::ptr::null_mut(), |h| h as *mut c_void)
}

/// `with` a module `load` found, and the module let go after on every path (`free`, once, only
/// when it was found); None when it wasn't.
fn with_library<R>(load: impl FnOnce() -> *mut c_void, free: impl FnOnce(*mut c_void), with: impl FnOnce(*mut c_void) -> Option<R>) -> Option<R> {
    let module = load();
    if module.is_null() {
        return None;
    }
    let r = with(module);
    free(module);
    r
}

/// The task dialog's answer, or None when it couldn't be shown.
fn task_dialog(owner: Option<isize>, title: &str, text: &str, action: &str) -> Option<i32> {
    let exe = wide(&std::env::current_exe().ok()?.to_string_lossy());
    let ctx = ActCtx {
        size: std::mem::size_of::<ActCtx>() as u32,
        flags: ACTCTX_FLAG_RESOURCE_NAME_VALID,
        source: exe.as_ptr(),
        arch: 0,
        lang: 0,
        assembly_dir: std::ptr::null(),
        resource_name: MANIFEST_RESOURCE as Pcwstr,
        application_name: std::ptr::null(),
        module: std::ptr::null_mut(),
    };
    // SAFETY: every pointer handed in is to a NUL-terminated UTF-16 string or a struct that
    // outlives the call; the context is released and the function found under it is called
    // only while it is active
    unsafe {
        let handle = CreateActCtxW(&ctx);
        if handle.is_null() || handle as isize == -1 {
            return None;
        }
        let mut cookie = 0usize;
        if ActivateActCtx(handle, &mut cookie) == 0 {
            ReleaseActCtx(handle);
            return None;
        }
        let name = wide("comctl32.dll");
        let free = |m: *mut c_void| {
            FreeLibrary(m);
        };
        let answer = with_library(|| LoadLibraryW(name.as_ptr()), free, |comctl| {
            let f = GetProcAddress(comctl, c"TaskDialogIndirect".as_ptr().cast());
            if f.is_null() {
                return None;
            }
            let f: TaskDialogIndirect = std::mem::transmute(f);
            let labels: Vec<(i32, Vec<u16>)> = buttons(action).into_iter().map(|(id, l)| (id, wide(&l))).collect();
            let shown: Vec<Button> = labels.iter().map(|(id, l)| Button { id: *id, text: l.as_ptr() }).collect();
            let (t, c, app) = (wide(title), wide(text), wide("Sprawl"));
            let config = Config {
                size: std::mem::size_of::<Config>() as u32,
                parent: parent(owner),
                instance: std::ptr::null_mut(),
                flags: FLAGS,
                common_buttons: 0,
                title: app.as_ptr(),
                main_icon: WARNING_ICON as Pcwstr,
                main_instruction: t.as_ptr(),
                content: c.as_ptr(),
                buttons_n: shown.len() as u32,
                buttons: shown.as_ptr(),
                default_button: default_button(),
                radios_n: 0,
                radios: std::ptr::null(),
                default_radio: 0,
                verification: std::ptr::null(),
                expanded: std::ptr::null(),
                expanded_control: std::ptr::null(),
                collapsed_control: std::ptr::null(),
                footer_icon: std::ptr::null(),
                footer: std::ptr::null(),
                callback: std::ptr::null(),
                callback_data: 0,
                width: 0,
            };
            let mut pressed = 0i32;
            let hr = f(&config, &mut pressed, std::ptr::null_mut(), std::ptr::null_mut());
            (hr >= 0).then_some(pressed)
        });
        DeactivateActCtx(0, cookie);
        ReleaseActCtx(handle);
        answer
    }
}

/// The message box, when the task dialog can't be shown: OK and Cancel, Cancel the default,
/// owned by `owner` and modal to the window's thread. Its buttons can't carry the action's
/// word: the text says what OK does, and only what is true of Enter (it starts on Cancel).
fn message_box(owner: Option<isize>, title: &str, text: &str, button: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDOK};
    let (t, c) = (wide(&message_box_text(text, button)), wide(title));
    // SAFETY: both strings are NUL-terminated UTF-16 that outlive the call; the owner is the
    // host's live window, or none
    let answer = unsafe { MessageBoxW(parent(owner), t.as_ptr(), c.as_ptr(), message_box_style()) };
    answer == IDOK
}

/// The message box's style: OK and Cancel, the second (Cancel) the default, a warning, modal to
/// the window's thread.
pub fn message_box_style() -> windows_sys::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_DEFBUTTON2, MB_ICONWARNING, MB_OKCANCEL, MB_SETFOREGROUND, MB_TASKMODAL};
    MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONWARNING | MB_TASKMODAL | MB_SETFOREGROUND
}

/// The message box's text: 1.0.16's, and what each button does.
pub fn message_box_text(text: &str, button: &str) -> String {
    format!("{text}\n\nOK: {button}. Cancel or Esc: nothing is done. Enter starts on Cancel.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_has_its_actions_word_and_no_with_no_the_default() {
        for (_, _, action) in [crate::advisor_page::CLOSE_STOP, crate::advisor_page::CLOSE_NOW, crate::advisor_page::CLOSE_UNCOMPRESS, ("", "", "Uncompress")] {
            let b = buttons(action);
            assert_eq!(b[0], (YES_ID, action.to_string()));
            assert_eq!(b[1], (NO_ID, "No".to_string()));
        }
        assert_eq!(default_button(), NO_ID, "Enter starts on No");
        assert_eq!(NO_ID, windows_sys::Win32::UI::WindowsAndMessaging::IDCANCEL, "Esc and the close box answer No");
        assert_eq!(FLAGS & 0x0008, 0x0008, "Esc can answer it");
        assert!(answered_yes(YES_ID) && !answered_yes(NO_ID) && !answered_yes(0) && !answered_yes(1));
        // the layout commctrl.h gives the structs (packed): what TaskDialogIndirect reads
        assert_eq!(std::mem::size_of::<Config>(), 160);
        assert_eq!(std::mem::size_of::<Button>(), 12);
    }

    /// The dialog is modal to the window the host handed in, never to whichever is active.
    #[test]
    fn a_question_is_modal_to_the_window_handed_in() {
        assert_eq!(parent(Some(0x1234)) as isize, 0x1234);
        assert!(parent(None).is_null());
    }

    /// comctl32 is let go after the question, on every path: shown, or its function not found;
    /// a module that didn't load is never let go.
    #[test]
    fn the_library_is_let_go_on_every_path() {
        let freed = std::cell::Cell::new(0);
        let module = 0x10 as *mut c_void;
        let free = |m: *mut c_void| {
            assert_eq!(m, module);
            freed.set(freed.get() + 1);
        };
        assert_eq!(with_library(|| module, free, |_| Some(7)), Some(7));
        assert_eq!(freed.get(), 1, "after the dialog");
        assert_eq!(with_library(|| module, free, |_| None::<i32>), None);
        assert_eq!(freed.get(), 2, "when its function isn't there");
        assert_eq!(with_library(std::ptr::null_mut, free, |_| -> Option<i32> { panic!("used a module that didn't load") }), None);
        assert_eq!(freed.get(), 2, "not loaded: nothing let go");
    }

    #[test]
    fn the_message_box_starts_on_cancel_and_says_only_that_of_enter() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_DEFBUTTON2, MB_OKCANCEL};
        let style = message_box_style();
        assert_eq!(style & MB_DEFBUTTON2, MB_DEFBUTTON2);
        assert_eq!(style & 0xF, MB_OKCANCEL);
        let (_, text, button) = crate::advisor_page::CLOSE_NOW;
        let t = message_box_text(text, button);
        assert!(t.starts_with(text) && t.ends_with("OK: Close anyway. Cancel or Esc: nothing is done. Enter starts on Cancel."));
    }
}
