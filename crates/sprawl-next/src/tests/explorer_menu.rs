//! Options > Add "Scan with Sprawl" to Explorer, its Settings row seen from the window, the
//! start's move of the old name's entry, and the folder Explorer hands over. Every registry step
//! goes to the thread's fake (`settings_data::menu_fake`), never the registry.

use super::*;
use crate::settings_data::menu_fake;

/// Whether the Options menu, as the window has it now, shows the row ticked.
fn options_tick(n: &mut Next) -> bool {
    assert!(n.page.strip.open_menu(1));
    let menu = n.page.strip.cascade().unwrap().menu(0).unwrap();
    let on = menu.items.iter().find(|i| i.id == Cmd::ExplorerMenu).expect("the row").checked;
    n.page.strip.close();
    on
}

#[test]
fn a_window_made_for_tests_never_has_the_registry() {
    // `main` alone puts the registry's in; a fake added here sees every call the window makes
    menu_fake::reset(true, true);
    let mut n = next();
    // the seam itself, checked before anything is asked of it (a window with the registry's
    // would otherwise read and move real keys here)
    let (io, none) = (n.explorer_menu, settings_data::MenuIo::NONE);
    assert!(std::ptr::fn_addr_eq(io.set, none.set) && std::ptr::fn_addr_eq(io.migrate, none.migrate) && std::ptr::fn_addr_eq(io.installed, none.installed), "Next::new has MenuIo::NONE");
    n.apply_startup_settings(&Settings::default(), Instant::now());
    assert!(!n.page.explorer_menu, "the window's own seam reads nothing as there");
    assert!(menu_fake::calls().is_empty());
}

#[test]
fn the_start_moves_the_old_name_over_then_ticks_what_is_there() {
    menu_fake::reset(true, true);
    let mut n = next();
    n.explorer_menu = menu_fake::IO;
    n.apply_startup_settings(&Settings::default(), Instant::now());
    assert_eq!(menu_fake::calls(), ["migrate", "installed"], "once, in 1.0.16's order");
    assert!(n.page.explorer_menu);
    assert!(options_tick(&mut n));
    // a later reading of the settings, or a Save of other keys, keeps the tick: it is not a setting
    n.page.apply_settings(&Settings::default());
    assert!(n.page.explorer_menu && options_tick(&mut n));
    n.page.apply_saved(&Settings::default(), &["oHeader"]);
    assert!(options_tick(&mut n));
}

#[test]
fn startup_retries_the_migration_after_install_cleanup_releases_the_menu() {
    menu_fake::reset(true, true);
    menu_fake::busy(true);
    let mut n = next();
    n.explorer_menu = menu_fake::IO;
    n.apply_startup_settings(&Settings::default(), Instant::now());
    assert_eq!(menu_fake::calls(), ["migrate", "installed"]);
    assert!(n.explorer_menu_pending && !n.page.explorer_menu);

    menu_fake::busy(false);
    n.read_explorer_menu();
    assert_eq!(menu_fake::calls(), ["migrate", "installed"]);
    assert!(!n.explorer_menu_pending && options_tick(&mut n));

    n.read_explorer_menu();
    assert_eq!(menu_fake::calls(), ["installed"]);
}

#[test]
fn the_options_row_adds_and_removes_it_and_says_so_in_1_0_16_s_words() {
    menu_fake::reset(false, true);
    let mut n = next();
    n.explorer_menu = menu_fake::IO;
    n.toggle_explorer_menu();
    assert_eq!(menu_fake::calls(), ["installed", "set true", "installed"]);
    assert_eq!(n.page.said.as_deref(), Some("Added \"Scan with Sprawl\" to the right-click menu of folders and drives."));
    assert!(n.page.explorer_menu && options_tick(&mut n));
    n.toggle_explorer_menu();
    assert_eq!(menu_fake::calls(), ["installed", "set false", "installed"]);
    assert_eq!(n.page.said.as_deref(), Some("Removed \"Scan with Sprawl\" from Explorer."));
    assert!(!n.page.explorer_menu);
    // it cannot be added: said, and the tick stays what the registry has
    menu_fake::works(false);
    n.toggle_explorer_menu();
    assert_eq!(n.page.said.as_deref(), Some("Couldn't change Explorer's menu."));
    assert!(!n.page.explorer_menu && !options_tick(&mut n));
}

#[test]
fn the_options_menu_offers_the_row_as_a_command() {
    let mut n = next();
    // Options, then Explorer immediately above Setup Wizard.
    assert!(n.page.strip.open_menu(1));
    n.page.strip.key(&KeyName::End, Mods::default());
    n.page.strip.key(&KeyName::Up, Mods::default());
    let menu_strip::Outcome::Chosen(cmd) = n.page.strip.key(&KeyName::Enter, Mods::default()) else {
        panic!("Options did not offer the row");
    };
    assert_eq!(cmd, Cmd::ExplorerMenu);
}

#[test]
fn a_settings_save_changes_the_menu_through_the_window_s_seam_and_ticks_options() {
    let dir = temp("explorer-settings");
    let file = dir.path().join("Sprawl").join("settings.ini");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "settingsSchema=1\r\nkeepMe=1\r\n").unwrap();
    menu_fake::reset(false, true);
    let mut n = next();
    n.explorer_menu = menu_fake::IO;
    // the page gets the window's seam, whatever the reading of the system gave
    assert!(n.open_settings_section(sprawl_shell::prefs::Sec::Scanning, true, |_| settings_data::Env { explorer: true, ..settings_data::Env::demo() }));
    assert_eq!(menu_fake::calls(), ["installed"], "the switch is read through the window's seam");
    let sp = n.settings_open.as_mut().unwrap();
    assert_eq!(sp.draft.get("oExplorer"), "0", "as the seam has it, not as the reading of the system said");
    sp.draft.store = settings_data::Store::File(file.clone());
    sp.draft.set("oExplorer", "1");
    let out = sp.save();
    assert_eq!(out, settings_page::Outcome::Saved(vec!["oExplorer"]));
    assert_eq!(menu_fake::calls(), ["set true", "installed"]);
    n.route_settings_outcome(&WINDOW, out, |_, _| {});
    assert!(n.page.explorer_menu && options_tick(&mut n), "Options ticks what the Save left");
    assert_eq!(n.page.settings.get("oExplorer"), None, "nothing of it in the window's settings");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "settingsSchema=1\r\nkeepMe=1\r\n");
}

#[test]
fn explorer_s_folder_and_drive_reach_the_window_as_folders_to_scan() {
    // what "%V" gives for a folder, and for a drive (`"C:\"`, split by Windows' rules)
    let a = args_from([r"D:\Photos\2026", "C:\""].into_iter().map(std::ffi::OsString::from)).unwrap();
    assert_eq!(a.folders, [PathBuf::from(r"D:\Photos\2026"), PathBuf::from(r"C:\")]);
    assert!(a.shot.is_none() && a.query.is_none() && !a.time);
}
