//! The menu bar's three menus, with the rows, order, texts and shortcut texts of the WinUI
//! front end's (`crates/sprawl/src/ui.rs`, as listed in docs/port/inventory-commands.md on
//! the branch `port/inventories`). Only the bar's titles have access keys, as there.
//!
//! A row whose page or panel is not built yet, or that would delete, rename, move, shrink,
//! update or elevate, is there and greyed: it carries [`Cmd::Off`] and can never be chosen.
//! Each such row says why in a comment beside it. Ticks show what the settings file says (or
//! the setting's default); the two switches this build has (Show > Header and Scan as Soon as
//! a Drive Is Picked) change them.
//!
//! Every shortcut a working row shows is a key in [`shortcut`], which the application asks
//! with the menus closed, as the WinUI front end's bar holds its accelerators.
//!
//! Deliberately not here: what a command does (the application's, in `main.rs`), and the
//! tick of "Add Scan with Sprawl to Explorer", which the WinUI front end reads from the
//! registry: it is shown unticked.

use mdshared_ui::keys::{KeyName, Mods};
use mdshared_ui::menu::Item;
use mdshared_ui::menu_strip::TopMenu;
use mdshared_ui::submenu::Node;
use sprawl_shell::settings::Settings;

/// What a chosen row (or its shortcut) asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    /// A greyed row, and a row that only opens a submenu: nothing.
    Off,
    /// File, Scan Again (F5): the scan on screen again, or the picker's drive.
    ScanAgain,
    /// File, Select Folder... (F3): a folder picked in Windows' dialog, then scanned.
    SelectFolder,
    /// File, Open CSV File... (Ctrl+O): a WizTree or Sprawl CSV read in place of a scan.
    OpenCsv,
    /// File, Stop Scan (Esc).
    StopScan,
    /// File, New Instance (Ctrl+N): another copy of this program.
    NewInstance,
    /// File, Search Names... (Ctrl+F): the keyboard to the search box.
    SearchNames,
    /// File, Filter... (Ctrl+Shift+F): the keyboard to the filter box.
    Filter,
    /// File, Explore Folder (Ctrl+E): the picked results shown in Explorer.
    Explore,
    /// File, Command Prompt Here (Ctrl+P): a command prompt in the row's folder.
    CommandPrompt,
    /// File, Copy Path (Ctrl+Shift+P): the picked results' paths on the clipboard.
    CopyPath,
    /// File, Export to .CSV file... (Ctrl+Shift+E): the scan on screen, in WizTree's format.
    ExportCsv,
    Exit,
    /// Options, Show, Header (Ctrl+H): the three cards on or off.
    ShowHeader,
    /// Options, Sort by: the results table's column with this id.
    Sort(u32),
    /// Options, Sort by, Reverse Order.
    Reverse,
    /// Options, Scan as Soon as a Drive Is Picked.
    AutoScan,
    /// Ctrl+1, 2, 3 and 5: a tab (no menu row has these, as in the WinUI front end).
    Tab(usize),
}

/// The results table's column ids, shared with the page.
pub const COL_TICK: u32 = 0;
pub const COL_NAME: u32 = 1;
pub const COL_SIZE: u32 = 2;
pub const COL_MODIFIED: u32 = 3;
pub const COL_FOLDER: u32 = 4;

/// The switches the menus tick that this build can change, as they stand now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticks {
    pub header: bool,
    pub auto_scan: bool,
}

impl Ticks {
    /// As the settings file has them, or their defaults (both on).
    pub fn from(s: &Settings) -> Ticks {
        Ticks { header: s.bool("oHeader").unwrap_or(true), auto_scan: s.bool("oAuto").unwrap_or(true) }
    }
}

fn off(text: &str, hint: &str) -> Item<Cmd> {
    Item::new(Cmd::Off, text).hint(hint).enabled(false)
}

fn on(cmd: Cmd, text: &str, hint: &str) -> Item<Cmd> {
    Item::new(cmd, text).hint(hint)
}

fn nodes(items: Vec<Item<Cmd>>) -> Vec<Node<Cmd>> {
    items.into_iter().map(Node::new).collect()
}

pub fn file() -> TopMenu<Cmd> {
    TopMenu::new("&File", file_nodes())
}

fn file_nodes() -> Vec<Node<Cmd>> {
    nodes(vec![
        on(Cmd::ScanAgain, "Scan Again", "F5"),
        on(Cmd::SelectFolder, "Select Folder...", "F3"),
        // the toolkit's folder dialog picks one folder (platform::pick_folder); several at
        // once wait for a picker that takes many
        off("Select Multiple Folders...", "Shift+F3"),
        on(Cmd::OpenCsv, "Open CSV File...", "Ctrl+O"),
        on(Cmd::StopScan, "Stop Scan", "Esc"),
        on(Cmd::NewInstance, "New Instance", "Ctrl+N"),
        // the tree's folding and its selection: Tree View, Part 3 step 2 (port/views)
        off("Reset tree expansion", "F4").sep(),
        off("Expand All", "Shift+F4"),
        off("Select Parent", "F6"),
        off("Reselect Child", "Shift+F6"),
        // the map: Part 3 step 4
        off("Zoom in Treemap", "F10"),
        off("Zoom out Treemap", "F11"),
        off("Save Treemap Image as .png file", "Ctrl+S"),
        on(Cmd::SearchNames, "Search Names...", "Ctrl+F"),
        on(Cmd::Filter, "Filter...", "Ctrl+Shift+F"),
        on(Cmd::Explore, "Explore Folder", "Ctrl+E").sep(),
        on(Cmd::CommandPrompt, "Command Prompt Here", "Ctrl+P"),
        on(Cmd::CopyPath, "Copy Path", "Ctrl+Shift+P"),
        // deletes: wired to nothing until they go through the safety gate (plan, Part 3 step 5)
        off("Delete (to Recycle Bin)", "Delete").sep(),
        off("Delete (No undelete possible)", "Shift+Delete"),
        // overwrites a drive's free space: wired to nothing in the window step
        off("Wipe Free Space on the Selected Drive...", ""),
        on(Cmd::ExportCsv, "Export to .CSV file...", "Ctrl+Shift+E").sep(),
        // copies the tree's rows on screen: Tree View, Part 3 step 2
        off("Copy file and size info to clipboard", "Ctrl+Shift+C"),
        // the file-types table: Part 3 step 2
        off("Export File Types to CSV file...", "Ctrl+Shift+X"),
        on(Cmd::Exit, "Exit", "Alt+F4").sep(),
    ])
}

pub fn options(s: &Settings, t: Ticks) -> TopMenu<Cmd> {
    TopMenu::new("&Options", options_nodes(s, t))
}

fn options_nodes(s: &Settings, t: Ticks) -> Vec<Node<Cmd>> {
    let tick = |text: &str, hint: &str, key: &str, default: bool| off(text, hint).checked(s.bool(key).unwrap_or(default));
    let dot = |text: &str, key: &str, value: &str, default: &str| off(text, "").checked(s.get(key).unwrap_or(default) == value);
    let opens = |text: &str| Item::new(Cmd::Off, text).checked(false);
    let sort = |text: &str, id: u32| Item::new(Cmd::Sort(id), text);
    vec![
        // the Settings page: Part 4
        Node::new(off("Settings...", "Ctrl+Shift+S").checked(false)),
        Node::submenu(
            opens("Show").sep(),
            vec![
                Node::new(on(Cmd::ShowHeader, "Header", "Ctrl+H").checked(t.header)),
                // the file-types pane: Part 3 step 2
                Node::new(tick("File Types", "F8", "oTypes", true)),
                // the map: Part 3 step 4
                Node::new(tick("Map", "F9", "oTreemap", true)),
            ],
        ),
        // fixed units are the tables' (and the shared size format has none yet): Part 3 step 2
        Node::submenu(
            opens("Sizes in"),
            nodes(vec![dot("Best fit", "units", "uDyn", "uDyn"), dot("Bytes", "units", "uB", "uDyn"), dot("KB", "units", "uKB", "uDyn"), dot("MB", "units", "uMB", "uDyn"), dot("GB", "units", "uGB", "uDyn"), dot("TB", "units", "uTB", "uDyn")]),
        ),
        // every row here sets the map up: Part 3 step 4
        Node::submenu(
            opens("Map"),
            vec![
                Node::new(tick("3D", "Ctrl+Shift+T", "oTilt", true)),
                Node::new(tick("Folder and File Names", "Ctrl+Shift+N", "oNames", true)),
                Node::new(tick("Allocated Size", "", "oAlloc", false)),
                Node::new(tick("Cushion Shading", "", "oCushion", true)),
                Node::new(tick("Free Space", "", "oFree", false)),
                Node::new(tick("Mirror Floor", "", "oMirror", true)),
                Node::new(tick("Live Change Pulses", "", "oPulses", true)),
                Node::submenu(opens("3D Antialiasing"), nodes(vec![dot("Off", "aa", "aaOff", "aaMedium"), dot("Low (2x)", "aa", "aaLow", "aaMedium"), dot("Medium (4x)", "aa", "aaMedium", "aaMedium"), dot("High (8x)", "aa", "aaHigh", "aaMedium")])),
            ],
        ),
        Node::submenu(
            opens("Sort by"),
            nodes(vec![
                sort("Name", COL_NAME),
                sort("Size", COL_SIZE),
                // the Search table has no Allocated, Items or Files column; Tree View and
                // File View bring them (Part 3 step 2)
                off("Allocated", ""),
                sort("Modified", COL_MODIFIED),
                off("Items", ""),
                off("Files", ""),
                sort("Folder", COL_FOLDER),
                Item::new(Cmd::Reverse, "Reverse Order").sep(),
            ]),
        ),
        Node::new(on(Cmd::AutoScan, "Scan as Soon as a Drive Is Picked", "").checked(t.auto_scan)),
        // elevation: wired to nothing in the window step
        Node::new(off("Restart as Administrator", "").checked(false).sep()),
        Node::new(tick("Always Run as Administrator", "", "oAlwaysAdmin", false)),
        // writes Explorer's menu keys in the registry; that code is still the WinUI front
        // end's (dialogs.rs): Part 5
        Node::new(off("Add \"Scan with Sprawl\" to Explorer", "").checked(false)),
        // the setup wizard: Part 4, with Settings
        Node::new(off("Setup Wizard...", "").checked(false).sep()),
    ]
}

pub fn help(s: &Settings) -> TopMenu<Cmd> {
    TopMenu::new("&Help", help_nodes(s))
}

fn help_nodes(s: &Settings) -> Vec<Node<Cmd>> {
    nodes(vec![
        // the shortcuts page (a rich message box of the WinUI front end): Part 5
        off("Keyboard Shortcuts", "F1").checked(false),
        // updates: wired to nothing in the window step
        off("Check for Updates", "").checked(false),
        off("Check for Updates Automatically", "").checked(s.bool("oUpdates").unwrap_or(true)),
        // the About page: Part 5
        off("About Sprawl", "").checked(false).sep(),
    ])
}

/// The command a key asks for with the menus closed: the shortcuts of the rows that work, and
/// Ctrl+1, 2, 3 and 5 for the tabs. Esc is not here: it stops a scan only when nothing on the
/// page took it first (the caller's).
pub fn shortcut(key: &KeyName, m: Mods) -> Option<Cmd> {
    let plain = !m.ctrl && !m.shift && !m.alt;
    let ctrl = m.ctrl && !m.shift && !m.alt;
    let ctrl_shift = m.ctrl && m.shift && !m.alt;
    Some(match key {
        KeyName::F(5) if plain => Cmd::ScanAgain,
        KeyName::F(3) if plain => Cmd::SelectFolder,
        KeyName::Char('o') if ctrl => Cmd::OpenCsv,
        KeyName::Char('n') if ctrl => Cmd::NewInstance,
        KeyName::Char('f') if ctrl => Cmd::SearchNames,
        KeyName::Char('f') if ctrl_shift => Cmd::Filter,
        KeyName::Char('e') if ctrl => Cmd::Explore,
        KeyName::Char('p') if ctrl => Cmd::CommandPrompt,
        KeyName::Char('p') if ctrl_shift => Cmd::CopyPath,
        KeyName::Char('e') if ctrl_shift => Cmd::ExportCsv,
        KeyName::Char('h') if ctrl => Cmd::ShowHeader,
        KeyName::Char('1') if ctrl => Cmd::Tab(0),
        KeyName::Char('2') if ctrl => Cmd::Tab(1),
        KeyName::Char('3') if ctrl => Cmd::Tab(2),
        KeyName::Char('5') if ctrl => Cmd::Tab(3),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(nodes: &[Node<Cmd>]) -> Vec<(String, String, bool)> {
        fn walk(nodes: &[Node<Cmd>], out: &mut Vec<(String, String, bool)>) {
            for n in nodes {
                out.push((n.item.label.clone(), n.item.hint.clone(), n.item.enabled));
                walk(&n.children, out);
            }
        }
        let mut out = Vec::new();
        walk(nodes, &mut out);
        out
    }

    #[test]
    fn the_three_menus_have_the_winui_front_ends_titles_and_none_is_empty() {
        let s = Settings::default();
        let menus = [file(), options(&s, Ticks::from(&s)), help(&s)];
        assert_eq!(menus.iter().map(|m| m.title()).collect::<Vec<_>>(), ["&File", "&Options", "&Help"]);
        assert!(menus.iter().all(|m| !m.is_empty()));
    }

    #[test]
    fn every_shortcut_a_working_row_shows_is_a_key_that_runs_it() {
        let s = Settings::default();
        let menus = [file_nodes(), options_nodes(&s, Ticks::from(&s)), help_nodes(&s)];
        let key = |hint: &str| -> (KeyName, Mods) {
            let mut m = Mods::default();
            let mut name = None;
            for part in hint.split('+') {
                match part {
                    "Ctrl" => m.ctrl = true,
                    "Shift" => m.shift = true,
                    "Alt" => m.alt = true,
                    f if f.len() > 1 && f.starts_with('F') => name = Some(KeyName::F(f[1..].parse().unwrap())),
                    c => name = Some(KeyName::Char(c.to_ascii_lowercase().chars().next().unwrap())),
                }
            }
            (name.unwrap(), m)
        };
        let mut checked = 0;
        for m in &menus {
            for (label, hint, enabled) in rows(m) {
                // Esc and Alt+F4 are the window's own (Esc goes to the page first)
                if !enabled || hint.is_empty() || hint == "Esc" || hint == "Alt+F4" {
                    continue;
                }
                let (k, mods) = key(&hint);
                assert!(shortcut(&k, mods).is_some(), "{label} shows {hint}, which runs nothing");
                checked += 1;
            }
        }
        assert_eq!(checked, 11, "F5, F3, Ctrl+O, N, F, Shift+F, E, P, Shift+P, Shift+E and H");
        assert_eq!(shortcut(&KeyName::Char('5'), Mods { ctrl: true, ..Mods::default() }), Some(Cmd::Tab(3)), "Ctrl+5 is Cleaners, as in the WinUI front end");
        assert_eq!(shortcut(&KeyName::Char('4'), Mods { ctrl: true, ..Mods::default() }), None, "Ctrl+4 was the hidden About tab's");
    }

    #[test]
    fn the_switches_tick_as_they_stand() {
        let s = Settings::default();
        for (header, auto_scan) in [(true, true), (false, false), (true, false)] {
            let o = options_nodes(&s, Ticks { header, auto_scan });
            let shown = &o[1].children[0].item;
            let auto = o.iter().map(|n| &n.item).find(|i| i.label.starts_with("Scan as Soon")).unwrap();
            assert!(shown.enabled && auto.enabled);
            assert_eq!((shown.checked, auto.checked), (header, auto_scan));
        }
    }
}
