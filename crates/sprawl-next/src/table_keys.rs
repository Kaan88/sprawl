//! Bindings shared by the row handlers and the Keyboard Shortcuts card.

use mdshared_ui::keys::{KeyName, Mods};
use mdshared_ui::rows::Nav;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Move(Nav),
    Extend(Nav),
    Fold,
    ExtendFold,
    Enter,
    Escape,
    Tab,
    TogglePick,
    SelectAll,
    ExpandBranch,
    Menu,
    Find,
    /// Ctrl+C on Search's results: the picked results on the clipboard as files.
    CopyFiles,
    Rename,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Only,
    Toggle,
    Range,
}

enum Modifier {
    Any,
    Ctrl,
    Shift,
    Plain,
}

enum Input {
    Keys(&'static [(KeyName, Action)], Modifier),
    Name,
    Click(Pick),
}

struct Binding {
    hint: &'static str,
    description: &'static str,
    input: Input,
}

use Action::*;
use Input::*;
use KeyName as K;
use Modifier::*;

/// Enter's row: the lists', and the goal box's on the Advisor and Cleaners tabs (one key, one
/// row on the card).
pub const ENTER: &str = "Toggle a folder or open a Search result; Ctrl+Enter shows a result in the tree; in a goal box (Advisor, Cleaners), tick to the goal";
/// Esc's row: the lists', and a clean-up review's Back (one key, one row on the card).
pub const ESC: &str = "Clear picks or return to the Search box; on a clean-up review, go back";

/// Ctrl+C's row: Search's copy of the picked results as files (1.0.16's words).
pub const COPY_FILES: &str = "Copy the picked results as files (Search)";

const BINDINGS: &[Binding] = &[
    Binding {
        hint: "Shift+navigation keys",
        description: "Extend the pick (Tree and File View)",
        input: Keys(&[
            (K::Up, Extend(Nav::Up)), (K::Down, Extend(Nav::Down)),
            (K::PageUp, Extend(Nav::PageUp)), (K::PageDown, Extend(Nav::PageDown)),
            (K::Home, Extend(Nav::Home)), (K::End, Extend(Nav::End)),
            (K::Left, ExtendFold), (K::Right, ExtendFold),
        ], Shift),
    },
    Binding { hint: "Up+Down", description: "Move through the rows", input: Keys(&[(K::Up, Move(Nav::Up)), (K::Down, Move(Nav::Down))], Any) },
    Binding { hint: "Page Up+Page Down", description: "A page at a time", input: Keys(&[(K::PageUp, Move(Nav::PageUp)), (K::PageDown, Move(Nav::PageDown))], Any) },
    Binding { hint: "Home+End", description: "First or last row", input: Keys(&[(K::Home, Move(Nav::Home)), (K::End, Move(Nav::End))], Any) },
    Binding { hint: "Left+Right", description: "Fold or move between folders (Tree View)", input: Keys(&[(K::Left, Fold), (K::Right, Fold)], Any) },
    Binding { hint: "Enter", description: ENTER, input: Keys(&[(K::Enter, Enter)], Any) },
    Binding { hint: "*", description: "Expand the picked branch (Tree View)", input: Keys(&[(K::Char('*'), ExpandBranch)], Any) },
    Binding { hint: "Ctrl+A", description: "Pick all rows (Tree and File View)", input: Keys(&[(K::Char('a'), SelectAll)], Ctrl) },
    Binding { hint: "Ctrl+C", description: COPY_FILES, input: Keys(&[(K::Char('c'), CopyFiles)], Ctrl) },
    Binding { hint: "F2", description: "Rename one result (Search)", input: Keys(&[(K::F(2), Rename)], Plain) },
    Binding { hint: "Esc", description: ESC, input: Keys(&[(K::Escape, Escape)], Any) },
    Binding { hint: "Tab", description: "Move between the Search box and results", input: Keys(&[(K::Tab, Tab)], Any) },
    Binding { hint: "Space", description: "Toggle a pick (Search)", input: Keys(&[(K::Space, TogglePick)], Any) },
    Binding { hint: "Shift+F10", description: "Open the row menu (also Menu key)", input: Keys(&[(K::F(10), Menu)], Shift) },
    Binding { hint: "Ctrl+click", description: "Pick several", input: Click(Pick::Toggle) },
    Binding { hint: "Shift+click", description: "Pick a range", input: Click(Pick::Range) },
    Binding { hint: "type a name", description: "Jump to it (Tree and File View)", input: Name },
];

pub fn descriptions() -> impl Iterator<Item = (&'static str, &'static str)> {
    BINDINGS.iter().map(|b| (b.hint, b.description))
}

pub fn key(name: &KeyName, mods: Mods) -> Option<Action> {
    BINDINGS.iter().find_map(|binding| match binding.input {
        Keys(keys, ref modifier) if match modifier { Any => true, Ctrl => mods.ctrl, Shift => mods.shift, Plain => mods.none() } => {
            keys.iter().find(|(key, _)| key == name).map(|(_, action)| *action)
        }
        Name if !mods.ctrl && !mods.alt && matches!(name, K::Char(c) if c.is_ascii_alphanumeric()) => Some(Find),
        _ => None,
    })
}

pub fn pick(ctrl: bool, shift: bool) -> Pick {
    let wanted = if shift { Pick::Range } else if ctrl { Pick::Toggle } else { return Pick::Only };
    BINDINGS.iter().find_map(|b| match b.input {
        Click(pick) if pick == wanted => Some(pick),
        _ => None,
    }).unwrap_or(Pick::Only)
}

/// No key is in two bindings with the same modifier (the first would always win).
#[cfg(test)]
pub fn each_key_bound_once() -> bool {
    let keys: Vec<(&KeyName, u8)> = BINDINGS.iter().flat_map(|b| match &b.input {
        Keys(keys, m) => {
            let m = match m { Any => 0, Ctrl => 1, Shift => 2, Plain => 3 };
            keys.iter().map(move |(k, _)| (k, m)).collect::<Vec<_>>()
        }
        _ => Vec::new(),
    }).collect();
    keys.iter().enumerate().all(|(i, k)| !keys[..i].contains(k))
}
