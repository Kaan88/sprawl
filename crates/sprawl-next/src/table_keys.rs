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
    Binding { hint: "Enter", description: "Toggle a folder or open a Search result; Ctrl+Enter shows a result in the tree", input: Keys(&[(K::Enter, Enter)], Any) },
    Binding { hint: "*", description: "Expand the picked branch (Tree View)", input: Keys(&[(K::Char('*'), ExpandBranch)], Any) },
    Binding { hint: "Ctrl+A", description: "Pick all rows (Tree and File View)", input: Keys(&[(K::Char('a'), SelectAll)], Ctrl) },
    Binding { hint: "Esc", description: "Clear picks or return to the Search box", input: Keys(&[(K::Escape, Escape)], Any) },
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
        Keys(keys, ref modifier) if match modifier { Any => true, Ctrl => mods.ctrl, Shift => mods.shift } => {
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
