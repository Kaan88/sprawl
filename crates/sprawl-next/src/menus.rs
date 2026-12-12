//! The menu bar's three menus, with the rows, order, texts and shortcut texts of the WinUI
//! front end's (`crates/sprawl/src/ui.rs`, as listed in docs/port/inventory-commands.md on
//! the branch `port/inventories`). Only the bar's titles have access keys, as there.
//!
//! A row whose page or panel is not built yet, or that would delete, rename, move, shrink
//! or elevate, is there and greyed: it carries [`Cmd::Off`] and can never be chosen.
//! Each such row says why in a comment beside it. Ticks show what the settings file says (or
//! the setting's default); the two switches this build has (Show > Header and Scan as Soon as
//! a Drive Is Picked) change them. "Add Scan with Sprawl to Explorer" is ticked when the entry
//! is in the registry (the window reads it at start, after moving the old name's entry over).
//!
//! The closed-menu shortcuts and the F1 card use the same bindings as the command rows.
//!
//! Deliberately not here: what a command does (the application's, in `main.rs`).

use mdshared_ui::keys::{KeyName, Mods};
use mdshared_ui::menu::Item;
use mdshared_ui::menu_strip::TopMenu;
use mdshared_ui::submenu::Node;
use sprawl_shell::settings::Settings;

use crate::tabs::ViewCmd;

/// What a chosen row (or its shortcut) asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    /// A greyed row, and a row that only opens a submenu: nothing.
    Off,
    /// File, Scan Again (F5): the scan on screen again, or the picker's drive.
    ScanAgain,
    /// File, Select Folder... (F3): a folder picked in Windows' dialog, then scanned.
    SelectFolder,
    /// File, Select Multiple Folders... (Shift+F3): scan all picks as one tree.
    SelectMultiple,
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
    /// File, Export File Types to CSV file... (Ctrl+Shift+X).
    ExportTypes,
    Exit,
    /// Options, Settings... (Ctrl+Shift+S): the Settings page over the window.
    Settings,
    Tweaks,
    About,
    Shortcuts,
    /// Help, Check for Updates: a look at GitHub now, whatever the switch says.
    CheckUpdates,
    /// Help, Check for Updates Automatically: the switch (`oUpdates`) turned over.
    UpdatesAuto,
    /// Options, Show, Header (Ctrl+H): the three cards on or off.
    ShowHeader,
    /// Options, Sort by: the results table's column with this id.
    Sort(u32),
    /// Options, Sort by, Reverse Order.
    Reverse,
    /// Options, Sort by: Allocated, Items or Files, which only the views' tables have.
    SortTitle(&'static str),
    /// File, a command on the views' rows: Reset tree expansion, Expand All, Select Parent,
    /// Reselect Child, Copy file and size info.
    View(ViewCmd),
    /// Options, Show, File Types (F8).
    ShowTypes,
    /// Options, Sizes in: the setting's value (`uB`, `uKB` and so on).
    Units(&'static str),
    /// Options, Scan as Soon as a Drive Is Picked.
    AutoScan,
    /// Options, Restart as Administrator (and the Advisor's button): this copy started again
    /// elevated with the scan's roots, and from the Advisor its ticks.
    RestartAdmin,
    /// Options, Always Run as Administrator: the setting the next start reads.
    AlwaysAdmin,
    /// Options, Add "Scan with Sprawl" to Explorer: the entry added or removed.
    ExplorerMenu,
    /// Ctrl+1, 2, 3 and 5: a tab (no menu row has these, as in the WinUI front end).
    Tab(usize),
    /// Options, Show, Map (F9), and Options, Map's switches: the setting's key (`oTreemap`,
    /// `oTilt`, `oNames`, `oAlloc`, `oCushion`, `oFree`, `oMirror`).
    MapSwitch(&'static str),
    /// Options, Map, 3D Antialiasing: the setting's value (`aaOff` ... `aaHigh`).
    Antialias(&'static str),
    /// File, Zoom in Treemap (F10) and Zoom out Treemap (F11).
    ZoomIn,
    ZoomOut,
    /// File, Save Treemap Image as .png file (Ctrl+S): the map's next frame, in Pictures.
    SaveMap,
    /// File, Delete (to Recycle Bin) (Delete) and Delete (No undelete possible) (Shift+Delete,
    /// `true`): the rows picked in Tree View, File View or Search, through the manual Delete.
    Delete(bool),
    /// File, Wipe Free Space on the Selected Drive: asks about the reviewed volume.
    WipeFree,
}

/// The results table's column ids, shared with the page.
pub const COL_TICK: u32 = 0;
pub const COL_NAME: u32 = 1;
pub const COL_SIZE: u32 = 2;
pub const COL_MODIFIED: u32 = 3;
pub const COL_FOLDER: u32 = 4;
/// Allocated, which came after the others (ids are kept in the saved columns' line).
pub const COL_ALLOC: u32 = 5;

pub fn sort_title(column: u32) -> Option<&'static str> {
    Some(match column {
        COL_NAME => "Name",
        COL_SIZE => "Size",
        COL_ALLOC => "Allocated",
        COL_MODIFIED => "Modified",
        COL_FOLDER => "Folder",
        _ => return None,
    })
}

/// The switches the menus tick that this build can change, as they stand now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticks {
    pub header: bool,
    pub auto_scan: bool,
    pub types: bool,
    /// "Scan with Sprawl" is in Explorer's menu (not a setting: the registry has it).
    pub explorer: bool,
}

impl Ticks {
    /// As the settings file has them, or their defaults (all on); `explorer` as the registry has it.
    pub fn from(s: &Settings, explorer: bool) -> Ticks {
        Ticks { header: s.bool("oHeader").unwrap_or(true), auto_scan: s.bool("oAuto").unwrap_or(true), types: s.bool("oTypes").unwrap_or(true), explorer }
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
        on(Cmd::SelectMultiple, "Select Multiple Folders...", "Shift+F3"),
        on(Cmd::OpenCsv, "Open CSV File...", "Ctrl+O"),
        on(Cmd::StopScan, "Stop Scan", "Esc"),
        on(Cmd::NewInstance, "New Instance", "Ctrl+N"),
        on(Cmd::View(ViewCmd::Reset), "Reset tree expansion", "F4").sep(),
        on(Cmd::View(ViewCmd::ExpandAll), "Expand All", "Shift+F4"),
        on(Cmd::View(ViewCmd::SelectParent), "Select Parent", "F6"),
        on(Cmd::View(ViewCmd::ReselectChild), "Reselect Child", "Shift+F6"),
        on(Cmd::ZoomIn, "Zoom in Treemap", "F10"),
        on(Cmd::ZoomOut, "Zoom out Treemap", "F11"),
        on(Cmd::SaveMap, "Save Treemap Image as .png file", "Ctrl+S"),
        on(Cmd::SearchNames, "Search Names...", "Ctrl+F"),
        on(Cmd::Filter, "Filter...", "Ctrl+Shift+F"),
        on(Cmd::Explore, "Explore Folder", "Ctrl+E").sep(),
        on(Cmd::CommandPrompt, "Command Prompt Here", "Ctrl+P"),
        on(Cmd::CopyPath, "Copy Path", "Ctrl+Shift+P"),
        // the manual Delete of the rows picked in Tree View, File View or Search (deleting.rs)
        on(Cmd::Delete(false), "Delete (to Recycle Bin)", "Delete").sep(),
        on(Cmd::Delete(true), "Delete (No undelete possible)", "Shift+Delete"),
        on(Cmd::WipeFree, "Wipe Free Space on the Selected Drive...", ""),
        on(Cmd::ExportCsv, "Export to .CSV file...", "Ctrl+Shift+E").sep(),
        on(Cmd::View(ViewCmd::CopyInfo), "Copy file and size info to clipboard", "Ctrl+Shift+C"),
        on(Cmd::ExportTypes, "Export File Types to CSV file...", "Ctrl+Shift+X"),
        on(Cmd::Exit, "Exit", "Alt+F4").sep(),
    ])
}

pub fn options(s: &Settings, t: Ticks) -> TopMenu<Cmd> {
    TopMenu::new("&Options", options_nodes(s, t))
}

fn options_nodes(s: &Settings, t: Ticks) -> Vec<Node<Cmd>> {
    // the map's switches, which this build has
    let map = |text: &str, hint: &str, key: &'static str, default: bool| on(Cmd::MapSwitch(key), text, hint).checked(s.bool(key).unwrap_or(default));
    let aa = |text: &str, value: &'static str| on(Cmd::Antialias(value), text, "").checked(s.get("aa").unwrap_or("aaMedium") == value);
    let unit = |text: &str, name: &'static str| on(Cmd::Units(name), text, "").checked(s.get("units").unwrap_or("uDyn") == name);
    let opens = |text: &str| Item::new(Cmd::Off, text).checked(false);
    let sort = |text: &str, id: u32| Item::new(Cmd::Sort(id), text);
    vec![
        Node::new(on(Cmd::Settings, "Settings...", "Ctrl+Shift+S").checked(false)),
        Node::submenu(
            opens("Show").sep(),
            vec![
                Node::new(on(Cmd::ShowHeader, "Header", "Ctrl+H").checked(t.header)),
                Node::new(on(Cmd::ShowTypes, "File Types", "F8").checked(t.types)),
                Node::new(map("Map", "F9", "oTreemap", true)),
            ],
        ),
        Node::submenu(opens("Sizes in"), nodes(vec![unit("Best fit", "uDyn"), unit("Bytes", "uB"), unit("KB", "uKB"), unit("MB", "uMB"), unit("GB", "uGB"), unit("TB", "uTB")])),
        Node::submenu(
            opens("Map"),
            vec![
                Node::new(map("3D", "Ctrl+Shift+T", "oTilt", true)),
                Node::new(map("Folder and File Names", "Ctrl+Shift+N", "oNames", true)),
                Node::new(map("Allocated Size", "", "oAlloc", false)),
                Node::new(map("Cushion Shading", "", "oCushion", true)),
                Node::new(map("Free Space", "", "oFree", false)),
                Node::new(map("Mirror Floor", "", "oMirror", true)),
                Node::new(map("Live Change Pulses", "", "oPulses", true)),
                Node::submenu(opens("3D Antialiasing"), nodes(vec![aa("Off", "aaOff"), aa("Low (2x)", "aaLow"), aa("Medium (4x)", "aaMedium"), aa("High (8x)", "aaHigh")])),
            ],
        ),
        Node::submenu(
            opens("Sort by"),
            nodes(vec![
                sort("Name", COL_NAME),
                sort("Size", COL_SIZE),
                sort("Allocated", COL_ALLOC),
                sort("Modified", COL_MODIFIED),
                Item::new(Cmd::SortTitle("Items"), "Items"),
                Item::new(Cmd::SortTitle("Files"), "Files"),
                sort("Folder", COL_FOLDER),
                Item::new(Cmd::Reverse, "Reverse Order").sep(),
            ]),
        ),
        Node::new(on(Cmd::AutoScan, "Scan as Soon as a Drive Is Picked", "").checked(t.auto_scan)),
        Node::new(on(Cmd::RestartAdmin, "Restart as Administrator", "").checked(false).sep()),
        Node::new(on(Cmd::AlwaysAdmin, "Always Run as Administrator", "").checked(s.bool("oAlwaysAdmin").unwrap_or(false))),
        Node::new(on(Cmd::ExplorerMenu, "Add \"Scan with Sprawl\" to Explorer", "").checked(t.explorer)),
        // the setup wizard: Part 4, with Settings
        Node::new(off("Setup Wizard...", "").checked(false).sep()),
    ]
}

pub fn help(s: &Settings) -> TopMenu<Cmd> {
    TopMenu::new("&Help", help_nodes(s))
}

fn help_nodes(s: &Settings) -> Vec<Node<Cmd>> {
    nodes(vec![
        on(Cmd::Shortcuts, "Keyboard Shortcuts", "F1").checked(false),
        on(Cmd::CheckUpdates, "Check for Updates", "").checked(false),
        on(Cmd::UpdatesAuto, "Check for Updates Automatically", "").checked(s.bool("oUpdates").unwrap_or(true)),
        on(Cmd::About, "About Sprawl", "").checked(false).sep(),
    ])
}

pub const TWEAKS_HINT: &str = "Ctrl+T";

const TAB_SHORTCUTS: [(Cmd, &str, &str); 4] = [
    (Cmd::Tab(crate::page::TREE_TAB), "Ctrl+1", "Tree View"),
    (Cmd::Tab(crate::page::FILES_TAB), "Ctrl+2", "File View"),
    (Cmd::Tab(crate::page::ADVISOR_TAB), "Ctrl+3", "Advisor"),
    (Cmd::Tab(crate::page::CLEANERS_TAB), "Ctrl+5", "Cleaners"),
];

struct Shortcut {
    cmd: Cmd,
    hint: String,
    label: String,
    binding: Option<(KeyName, Mods)>,
}

fn binding(hint: &str) -> Option<(KeyName, Mods)> {
    // Esc goes to the focused control first. The host handles Alt+F4.
    if matches!(hint, "Esc" | "Alt+F4") {
        return None;
    }
    let (mods, key) = hint.rsplit_once('+').unwrap_or(("", hint));
    let name = if key == "Delete" {
        KeyName::Delete
    } else if let Some(n) = key.strip_prefix('F').filter(|n| !n.is_empty()) {
        KeyName::F(n.parse().ok()?)
    } else {
        KeyName::Char(key.as_bytes().first()?.to_ascii_lowercase() as char)
    };
    Some((name, Mods {
        ctrl: mods.split('+').any(|m| m == "Ctrl"),
        shift: mods.split('+').any(|m| m == "Shift"),
        alt: mods.split('+').any(|m| m == "Alt"),
        ..Mods::default()
    }))
}

fn bindings() -> &'static [Shortcut] {
    use std::sync::OnceLock;
    static ITEMS: OnceLock<Vec<Shortcut>> = OnceLock::new();
    fn add(out: &mut Vec<Shortcut>, cmd: Cmd, hint: &str, label: &str) {
        if cmd != Cmd::Off && !hint.is_empty() {
            out.push(Shortcut { cmd, hint: hint.into(), label: label.into(), binding: binding(hint) });
        }
    }
    fn visit(out: &mut Vec<Shortcut>, nodes: &[Node<Cmd>]) {
        for node in nodes {
            let item = &node.item;
            if item.enabled {
                add(out, item.id, &item.hint, &item.label);
                visit(out, &node.children);
            }
        }
    }
    ITEMS.get_or_init(|| {
        let mut out = Vec::new();
        for (cmd, hint, label) in TAB_SHORTCUTS {
            add(&mut out, cmd, hint, label);
        }
        let s = Settings::default();
        for menu in [file_nodes(), options_nodes(&s, Ticks::from(&s, false)), help_nodes(&s)] {
            visit(&mut out, &menu);
        }
        add(&mut out, Cmd::Tweaks, TWEAKS_HINT, "Open Treemap settings");
        out
    })
}

pub fn shortcuts() -> impl Iterator<Item = (Cmd, &'static str, &'static str)> {
    bindings().iter().map(|row| (row.cmd, row.hint.as_str(), row.label.as_str()))
}

/// Every key the menus bind (for tests that press them all).
#[cfg(test)]
pub(crate) fn bound_keys() -> Vec<(KeyName, Mods)> {
    bindings().iter().filter_map(|row| row.binding.clone()).collect()
}

pub fn shortcut(key: &KeyName, mods: Mods) -> Option<Cmd> {
    bindings().iter().find_map(|row| {
        let (name, m) = row.binding.as_ref()?;
        (name == key && (m.ctrl, m.shift, m.alt) == (mods.ctrl, mods.shift, mods.alt)).then_some(row.cmd)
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
        let menus = [file(), options(&s, Ticks::from(&s, false)), help(&s)];
        assert_eq!(menus.iter().map(|m| m.title()).collect::<Vec<_>>(), ["&File", "&Options", "&Help"]);
        assert!(menus.iter().all(|m| !m.is_empty()));
    }

    #[test]
    fn free_space_wipe_is_a_file_command_without_a_shortcut() {
        let menu = file_nodes();
        let wipe = menu.iter().map(|node| &node.item).find(|item| item.id == Cmd::WipeFree).unwrap();
        assert_eq!(wipe.label, "Wipe Free Space on the Selected Drive...");
        assert!(wipe.enabled && wipe.hint.is_empty());
    }

    #[test]
    fn help_has_both_update_rows_on_and_the_switch_ticks_as_the_setting_stands() {
        for (value, ticked) in [(None, true), (Some("1"), true), (Some("0"), false)] {
            let mut s = Settings::default();
            if let Some(v) = value {
                s.remember("oUpdates", v);
            }
            let help = help_nodes(&s);
            let find = |label: &str| help.iter().map(|n| &n.item).find(|i| i.label == label).unwrap_or_else(|| panic!("{label}"));
            let (check, auto) = (find("Check for Updates"), find("Check for Updates Automatically"));
            assert!(check.enabled && auto.enabled);
            assert_eq!((check.id, auto.id), (Cmd::CheckUpdates, Cmd::UpdatesAuto));
            assert_eq!(auto.checked, ticked, "{value:?}");
            assert!(check.hint.is_empty() && auto.hint.is_empty(), "no shortcut, as in the WinUI front end");
        }
    }

    #[test]
    fn the_file_types_menu_item_and_shortcut_run_the_same_command() {
        let menu = file_nodes();
        assert!(rows(&menu).contains(&("Export File Types to CSV file...".into(), "Ctrl+Shift+X".into(), true)));
        assert_eq!(shortcut(&KeyName::Char('x'), Mods { ctrl: true, shift: true, ..Mods::default() }), Some(Cmd::ExportTypes));
        assert_eq!(shortcut(&KeyName::Char('x'), Mods { ctrl: true, ..Mods::default() }), None);
    }

    #[test]
    fn every_shortcut_a_working_row_shows_is_a_key_that_runs_it() {
        let s = Settings::default();
        let menus = [file_nodes(), options_nodes(&s, Ticks::from(&s, false)), help_nodes(&s)];
        let key = |hint: &str| -> (KeyName, Mods) {
            let mut m = Mods::default();
            let mut name = None;
            for part in hint.split('+') {
                match part {
                    "Ctrl" => m.ctrl = true,
                    "Shift" => m.shift = true,
                    "Alt" => m.alt = true,
                    "Delete" => name = Some(KeyName::Delete),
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
        assert_eq!(checked, 29, "base's 26, Shift+F3, and Delete and Shift+Delete");
        assert_eq!(shortcut(&KeyName::Delete, Mods::default()), Some(Cmd::Delete(false)));
        assert_eq!(shortcut(&KeyName::Delete, Mods { shift: true, ..Mods::default() }), Some(Cmd::Delete(true)));
        assert_eq!(shortcut(&KeyName::F(3), Mods::default()), Some(Cmd::SelectFolder));
        assert_eq!(shortcut(&KeyName::F(3), Mods { shift: true, ..Mods::default() }), Some(Cmd::SelectMultiple));
        assert_eq!(shortcut(&KeyName::F(3), Mods { ctrl: true, shift: true, ..Mods::default() }), None);
        assert_eq!(shortcut(&KeyName::Char('5'), Mods { ctrl: true, ..Mods::default() }), Some(Cmd::Tab(3)), "Ctrl+5 is Cleaners, as in the WinUI front end");
        assert_eq!(shortcut(&KeyName::Char('4'), Mods { ctrl: true, ..Mods::default() }), None, "Ctrl+4 was the hidden About tab's");
    }

    #[test]
    fn the_switches_tick_as_they_stand() {
        let s = Settings::default();
        for (header, auto_scan, explorer) in [(true, true, true), (false, false, false), (true, false, false), (false, true, true)] {
            let o = options_nodes(&s, Ticks { header, auto_scan, types: true, explorer });
            let shown = &o[1].children[0].item;
            let auto = o.iter().map(|n| &n.item).find(|i| i.label.starts_with("Scan as Soon")).unwrap();
            let menu = o.iter().map(|n| &n.item).find(|i| i.label == "Add \"Scan with Sprawl\" to Explorer").unwrap();
            assert!(shown.enabled && auto.enabled && menu.enabled);
            assert_eq!((shown.checked, auto.checked, menu.checked), (header, auto_scan, explorer));
            assert_eq!(menu.id, Cmd::ExplorerMenu);
        }
    }
}
