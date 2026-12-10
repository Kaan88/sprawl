//! Whether "Scan with Sprawl" is in Explorer's right-click menu, read only: the key the WinUI
//! front end writes for it (`dialogs::set_explorer_menu`, under the user's own classes) is
//! there. The new front end's Settings page shows the switch as it is; it never adds or
//! removes the menu.

use windows::core::HSTRING;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ};

/// The first of the WinUI front end's `MENU_KEYS`, which it reads for the same answer
/// (`dialogs::explorer_menu_installed`).
const MENU_KEY: &str = r"Software\Classes\Directory\shell\Sprawl";

/// Whether the menu is installed for this account. Opens the key to read and closes it.
pub fn installed() -> bool {
    if crate::settings::read_only() {
        return false;
    }
    let mut key = HKEY::default();
    let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(MENU_KEY), None, KEY_READ, &mut key) };
    if r != ERROR_SUCCESS {
        return false;
    }
    unsafe {
        let _ = RegCloseKey(key);
    }
    true
}
