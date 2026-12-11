//! Shell dialogs and integration: folder and file pickers, restarting elevated, and the
//! "Scan with Sprawl" entry in Explorer's right-click menu (per user, no admin needed).

pub use sprawl_shell::dialogs::{pick_csv, pick_folders, pick_setting_folder, pick_uninstaller};

/// The stock Windows colour dialog. The theme is not changed unless the user confirms.
pub(crate) fn pick_colour(owner: isize, initial_rgb: u32) -> Option<u32> {
    sprawl_shell::theme_colours::pick_colour(owner, initial_rgb)
}

/// Start this program again elevated (the UAC prompt appears) with `args`: the shared code's.
pub use sprawl_shell::elevate::restart_elevated;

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
