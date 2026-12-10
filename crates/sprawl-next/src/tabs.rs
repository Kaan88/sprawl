//! The tab row's bodies: what fills the pane when a tab is picked.
//!
//! Each tab has a slot ([`Slot`]). The Search page is built and stays as it is: its state and
//! drawing are `page.rs`'s and its events `main.rs`'s, and its slot only says so. Tree View
//! and File View are built on another branch; when they merge, the coordinator points their
//! slots at them with [`Slot::built`], each a type implementing [`Body`]. A tab with no page
//! yet shows a plain placeholder that names it.
//!
//! A body gets the pane's rectangle and what it needs of the window ([`Frame`]): the colours,
//! the scan on screen, whether it has the keyboard. It answers the window's events while its
//! tab is shown and no popup (a menu, the picker's list) took them first, and asks the window
//! for the row menu through [`Took::RowMenu`]; the window draws and runs that menu, so every
//! surface offers the same one.
//!
//! Deliberately not here: the tab row's drawing and its hit tests (`page.rs` and `main.rs`,
//! with the rest of the window), and the busy pill (the jobs' list comes with the pages that
//! make jobs).

use std::path::PathBuf;
use std::sync::Arc;

use mdshared_ui::gfx::{Face, Painter, Rect};
use mdshared_ui::host::{Cx, Event};
use mdshared_ui::theme::Palette;
use sprawl_core::Tree;

use crate::look::Ink;
use crate::page::View;
use crate::rowmenu::Surface;

/// What a body sees of the window. (Read by the views once they are in their slots.)
#[allow(dead_code)]
pub struct Frame<'a> {
    pub view: &'a View,
    pub pal: &'a Palette,
    pub ink: &'a Ink,
    pub high_contrast: bool,
    /// Windows' icon font is there (`Painter::system_icon`); else the toolkit's glyphs.
    pub icon_face: bool,
    /// The scan on screen as the views show it: the filter box's view of it when a filter is
    /// on, else the whole scan. None before a scan.
    pub tree: Option<&'a Arc<Tree>>,
    /// The body has the keyboard (the window has it, and no box or the menu bar does).
    pub focused: bool,
}

/// What a body did with an event. (Made by the views once they are in their slots.)
#[allow(dead_code)]
#[derive(Debug, PartialEq)]
pub enum Took {
    /// Not the body's: the window may use it.
    Unused,
    /// The body took it (and asked for the redraw it needs).
    Used,
    /// Open the row menu at `(x, y)` (window px) for these rows. `by_key`: the Menu key or
    /// Shift+F10 asked, so the menu opens with its first row lit.
    RowMenu { surface: Surface, paths: Vec<PathBuf>, on_scan: bool, x: f32, y: f32, by_key: bool },
    /// Shift+right-click on a row: Explorer's own menu for it, straight away.
    WindowsMenu { path: PathBuf, on_scan: bool },
}

/// A tab's page: Tree View, File View, and the later ones.
pub trait Body {
    /// Draws the pane's room. The window has drawn the card round it and clips to it; a body
    /// paints inside and changes nothing else.
    fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame);

    /// An event while this tab is shown and no popup took it (pointer events are in window
    /// px). Moves, presses, releases, the wheel, keys and timers all come here.
    fn event(&mut self, _cx: &mut Cx<'_, crate::Msg>, _event: &Event, _pane: Rect, _f: &Frame) -> Took {
        Took::Unused
    }

    /// The tree on screen was replaced (a new scan, a filter on or off): rows, picks and
    /// places in the old one mean nothing now.
    fn tree_changed(&mut self, _tree: Option<&Arc<Tree>>) {}

    /// A number that changes whenever [`paint`](Self::paint) would draw anything else, for the
    /// frosted menus' copy of what is under them (`Page::under_stamp`).
    fn stamp(&self) -> u64 {
        0
    }
}

/// The body a tab shows. (A slot is `Built` once a view is pointed at it.)
#[allow(dead_code)]
pub enum Slot {
    /// The Search page, whose state and drawing are `page.rs`'s (`Page::paint_search`).
    Search,
    /// A body built in its own file: Tree View and File View are pointed here when they merge.
    Built(Box<dyn Body>),
    /// No page yet: the pane names the tab.
    Placeholder,
}

#[allow(dead_code)]
impl Slot {
    /// A body of the caller's, in the slot.
    pub fn built(body: impl Body + 'static) -> Slot {
        Slot::Built(Box::new(body))
    }

    /// Whether the pane is drawn by `page.rs`'s Search page.
    pub fn is_search(&self) -> bool {
        matches!(self, Slot::Search)
    }

    /// The built body, when the slot has one.
    pub fn body(&mut self) -> Option<&mut (dyn Body + 'static)> {
        match self {
            Slot::Built(b) => Some(b.as_mut()),
            _ => None,
        }
    }

    /// Draws the pane's room (not the Search page's: the page draws that). `tab` names the
    /// tab, for the placeholder's line.
    pub fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame, tab: &str) {
        match self {
            Slot::Search => {}
            Slot::Built(body) => {
                let old = p.clip(pane);
                body.paint(p, pane, f);
                p.restore(old);
            }
            Slot::Placeholder => {
                let text = format!("{tab} is not in this preview yet.");
                let w = p.measure(Face::Ui, 14.0, &text).min(pane.w);
                p.text(Face::Ui, 14.0, pane.x + (pane.w - w) / 2.0, pane.y + pane.h / 3.0, &text, f.pal.faint, pane.w);
            }
        }
    }

    /// The slot's [`Body::stamp`]; a placeholder never changes.
    pub fn stamp(&self) -> u64 {
        match self {
            Slot::Built(b) => b.stamp(),
            _ => 0,
        }
    }
}

/// The slots in the tab row's order (`page::TABS`): Tree View, File View, Advisor and Cleaners
/// as placeholders until their pages come, Search as it is.
pub fn slots() -> Vec<Slot> {
    vec![Slot::Placeholder, Slot::Placeholder, Slot::Placeholder, Slot::Placeholder, Slot::Search]
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Blank;
    impl Body for Blank {
        fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
        fn stamp(&self) -> u64 {
            7
        }
    }

    #[test]
    fn only_the_search_slot_is_the_search_page_and_a_built_body_is_reached() {
        let mut s = slots();
        assert_eq!(s.len(), crate::page::TABS.len());
        assert_eq!(s.iter().position(Slot::is_search), Some(crate::page::SEARCH_TAB));
        s[0] = Slot::built(Blank);
        assert!(s[0].body().is_some() && s[1].body().is_none());
        assert_eq!((s[0].stamp(), s[1].stamp()), (7, 0));
    }
}
