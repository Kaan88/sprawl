//! The menu bar's three menus, with the rows, order, texts and shortcut texts of the WinUI
//! front end's (`crates/sprawl/src/ui.rs`, as listed in docs/port/inventory-commands.md on
//! the branch `port/inventories`). Only the bar's titles have access keys, as there.
//!
//! A row that would change a file, or whose page or panel is not built yet, is there and
//! greyed: it carries [`Cmd::Off`] and can never be chosen. The rows that work in this build
//! are Search Names, Explore Folder, Copy Path, Exit and Sort by. Ticks show what the settings
//! file says (or the setting's default), and cannot be changed from here yet.
//!
//! Deliberately not here: what a command does (the application's, in `main.rs`), the
//! shortcuts' keys (also there), and the tick of "Add Scan with Sprawl to Explorer", which
//! the WinUI front end reads from the registry: it is shown unticked.

use mdshared_ui::menu::Item;
use mdshared_ui::menu_strip::TopMenu;
use mdshared_ui::submenu::Node;
use sprawl_shell::settings::Settings;

/// What a chosen row asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    /// A greyed row, and a row that only opens a submenu: nothing.
    Off,
    /// File, Search Names...: the keyboard to the search box.
    SearchNames,
    /// File, Explore Folder: the picked results shown in Explorer.
    Explore,
    /// File, Copy Path: the picked results' paths on the clipboard.
    CopyPath,
    Exit,
    /// Options, Sort by: the results table's column with this id.
    Sort(u32),
    /// Options, Sort by, Reverse Order.
    Reverse,
}

/// The results table's column ids, shared with the page.
pub const COL_TICK: u32 = 0;
pub const COL_NAME: u32 = 1;
pub const COL_SIZE: u32 = 2;
pub const COL_MODIFIED: u32 = 3;
pub const COL_FOLDER: u32 = 4;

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
    TopMenu::new(
        "&File",
        nodes(vec![
            off("Scan Again", "F5"),
            off("Select Folder...", "F3"),
            off("Select Multiple Folders...", "Shift+F3"),
            off("Open CSV File...", "Ctrl+O"),
            off("Stop Scan", "Esc"),
            off("New Instance", "Ctrl+N"),
            off("Reset tree expansion", "F4").sep(),
            off("Expand All", "Shift+F4"),
            off("Select Parent", "F6"),
            off("Reselect Child", "Shift+F6"),
            off("Zoom in Treemap", "F10"),
            off("Zoom out Treemap", "F11"),
            off("Save Treemap Image as .png file", "Ctrl+S"),
            on(Cmd::SearchNames, "Search Names...", "Ctrl+F"),
            off("Filter...", "Ctrl+Shift+F"),
            on(Cmd::Explore, "Explore Folder", "Ctrl+E").sep(),
            off("Command Prompt Here", "Ctrl+P"),
            on(Cmd::CopyPath, "Copy Path", "Ctrl+Shift+P"),
            off("Delete (to Recycle Bin)", "Delete").sep(),
            off("Delete (No undelete possible)", "Shift+Delete"),
            off("Wipe Free Space on the Selected Drive...", ""),
            off("Export to .CSV file...", "Ctrl+Shift+E").sep(),
            off("Copy file and size info to clipboard", "Ctrl+Shift+C"),
            off("Export File Types to CSV file...", "Ctrl+Shift+X"),
            on(Cmd::Exit, "Exit", "Alt+F4").sep(),
        ]),
    )
}

pub fn options(s: &Settings) -> TopMenu<Cmd> {
    let tick = |text: &str, hint: &str, key: &str, default: bool| off(text, hint).checked(s.bool(key).unwrap_or(default));
    let dot = |text: &str, key: &str, value: &str, default: &str| off(text, "").checked(s.get(key).unwrap_or(default) == value);
    let opens = |text: &str| Item::new(Cmd::Off, text).checked(false);
    let sort = |text: &str, id: u32| Item::new(Cmd::Sort(id), text);
    TopMenu::new(
        "&Options",
        vec![
            Node::new(off("Settings...", "Ctrl+Shift+S").checked(false)),
            Node::submenu(opens("Show").sep(), nodes(vec![tick("Header", "Ctrl+H", "oHeader", true), tick("File Types", "F8", "oTypes", true), tick("Map", "F9", "oTreemap", true)])),
            Node::submenu(
                opens("Sizes in"),
                nodes(vec![dot("Best fit", "units", "uDyn", "uDyn"), dot("Bytes", "units", "uB", "uDyn"), dot("KB", "units", "uKB", "uDyn"), dot("MB", "units", "uMB", "uDyn"), dot("GB", "units", "uGB", "uDyn"), dot("TB", "units", "uTB", "uDyn")]),
            ),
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
                    off("Allocated", ""),
                    sort("Modified", COL_MODIFIED),
                    off("Items", ""),
                    off("Files", ""),
                    sort("Folder", COL_FOLDER),
                    Item::new(Cmd::Reverse, "Reverse Order").sep(),
                ]),
            ),
            Node::new(tick("Scan as Soon as a Drive Is Picked", "", "oAuto", true)),
            Node::new(off("Restart as Administrator", "").checked(false).sep()),
            Node::new(tick("Always Run as Administrator", "", "oAlwaysAdmin", false)),
            Node::new(off("Add \"Scan with Sprawl\" to Explorer", "").checked(false)),
            Node::new(off("Setup Wizard...", "").checked(false).sep()),
        ],
    )
}

pub fn help(s: &Settings) -> TopMenu<Cmd> {
    TopMenu::new(
        "&Help",
        nodes(vec![
            off("Keyboard Shortcuts", "F1").checked(false),
            off("Check for Updates", "").checked(false),
            off("Check for Updates Automatically", "").checked(s.bool("oUpdates").unwrap_or(true)),
            off("About Sprawl", "").checked(false).sep(),
        ]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_menus_have_the_winui_front_ends_titles_and_none_is_empty() {
        let s = Settings::default();
        let menus = [file(), options(&s), help(&s)];
        assert_eq!(menus.iter().map(|m| m.title()).collect::<Vec<_>>(), ["&File", "&Options", "&Help"]);
        assert!(menus.iter().all(|m| !m.is_empty()));
    }
}
