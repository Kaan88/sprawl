//! What Tree View and File View share: the scan they show, the rows picked, the table's header
//! with its column chooser, the percent cell and the File Types pane.
//!
//! Nothing here knows the window host. A view is plain state; `draw` paints it into a
//! rectangle and the host's events reach it through the view's own methods, which answer with a
//! [`Reaction`] (what to redraw, what to save).
//!
//! The rules (which rows a click picks, how a sort turns, what the columns are) are the WinUI
//! front end's and come from `sprawl_shell::tables_logic` and `tables_rows_logic`; the picks'
//! own bookkeeping ([`Picks`]) follows `tables.rs` of the WinUI front end (`row_tapped_inner`,
//! `table_key`) and has its tests below.
//!
//! Deliberately not here: anything that changes a file (rename in place, delete, move). The
//! places for them are marked `TODO(port)` in the views, naming the WinUI function.

use crate::theme_style::DrawTheme;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use mdshared_ui::slider::ProgressLook;
use mdshared_ui::cursor::Cursor;
use mdshared_ui::gfx::{mix, Face, Painter, Rect, Rgb};
use mdshared_ui::glyph;
use mdshared_ui::host::{Button, Event};
use mdshared_ui::keys::KeyName;
use mdshared_ui::menu::Menu;
use mdshared_ui::rows::Rows;
use mdshared_ui::scroll::{BarOutcome, BarPointer};
use mdshared_ui::viewport::Viewport;
use mdshared_ui::table::{self, Align, Column, ColumnChoice, HeaderHit, HeaderRelease, HeaderStyle, RowState, Sort, SortMark, Table};
use mdshared_ui::theme::Palette;
use mdshared_ui::{scroll, submenu, tokens};
use sprawl_core::{Tree, ROOT};
use sprawl_shell::format::{file_type, thousands};
use sprawl_shell::search_logic::picked_selected;
use sprawl_shell::tables_logic::{self as logic, ExtRow, Ranks, DEFAULT_SORTS, EXTS};
use sprawl_shell::tables_rows_logic as rows_logic;

use crate::look::{self, Ink};
use crate::page;

/// A table row's height, logical px: the WinUI front end's compact density, which is its
/// default (`tokens.rs`, `Look::row_height`).
pub const ROW_H: f32 = 24.0;
/// The room kept at the right of the rows for the scroll bar.
pub const BAR_W: f32 = 12.0;
/// The space between the view's two panes.
pub const GAP: f32 = 10.0;
/// Under the last row, so no row's fill reaches into the card's rounded corners.
const FOOT: f32 = 6.0;

// The window's two view switches, global as the WinUI front end's are. Under test each test's
// thread has its own, so a test that changes them races no other test.
#[cfg(not(test))]
static UNITS: AtomicU8 = AtomicU8::new(0);
#[cfg(not(test))]
static TYPES_ON: AtomicBool = AtomicBool::new(true);
#[cfg(test)]
thread_local! {
    static UNITS: AtomicU8 = const { AtomicU8::new(0) };
    static TYPES_ON: AtomicBool = const { AtomicBool::new(true) };
}

#[cfg(not(test))]
fn units_cell<R>(f: impl FnOnce(&AtomicU8) -> R) -> R {
    f(&UNITS)
}
#[cfg(test)]
fn units_cell<R>(f: impl FnOnce(&AtomicU8) -> R) -> R {
    UNITS.with(f)
}
#[cfg(not(test))]
fn types_cell<R>(f: impl FnOnce(&AtomicBool) -> R) -> R {
    f(&TYPES_ON)
}
#[cfg(test)]
fn types_cell<R>(f: impl FnOnce(&AtomicBool) -> R) -> R {
    TYPES_ON.with(f)
}

/// Options > Sizes in: the settings' `units` value (`uDyn`, `uB`, `uKB`, `uMB`, `uGB`, `uTB`; any
/// other is best fit). Read by [`size`], which every size on the views' rows and footers goes
/// through, as the WinUI front end's `State::size`.
pub fn set_units(name: &str) {
    let n = match name {
        "uB" => 1,
        "uKB" => 2,
        "uMB" => 3,
        "uGB" => 4,
        "uTB" => 5,
        _ => 0,
    };
    units_cell(|u| u.store(n, Ordering::Relaxed));
}

/// Which unit sizes are shown in (the settings' `units`, as a number): part of what the drawing
/// depends on.
pub fn units() -> u8 {
    units_cell(|u| u.load(Ordering::Relaxed))
}

/// Options > Show > File Types: the pane beside the list, or the list over the whole area.
pub fn set_types_shown(on: bool) {
    types_cell(|t| t.store(on, Ordering::Relaxed));
}

/// Whether the File Types pane is shown beside the list.
pub fn types_shown() -> bool {
    types_cell(|t| t.load(Ordering::Relaxed))
}

/// `v` bytes in the unit chosen (`State::size_with` of the WinUI front end).
pub fn size(v: u64) -> String {
    let power = match units() {
        0 => return sprawl_shell::format::size(v),
        1 => return thousands(v),
        n => n as i32 - 1,
    };
    let (base, labels) = sprawl_shell::format::unit_base();
    format!("{:.1} {}", v as f64 / base.powi(power), labels[power as usize])
}

/// The colours a view draws with, and whether Windows' icon font is there.
#[derive(Clone, Copy)]
pub struct Skin {
    pub pal: Palette,
    pub ink: Ink,
    pub high_contrast: bool,
    /// Sprawl's icons are drawn from Windows' icon font, else from the toolkit's own drawings.
    pub icon_face: bool,
}

impl Skin {
    #[cfg(test)]
    pub fn new(dark: bool, high_contrast: bool, icon_face: bool) -> Skin {
        Skin { pal: look::palette(dark, high_contrast), ink: look::ink(dark), high_contrast, icon_face }
    }

    /// One of Sprawl's icons centred in `r`: the icon font's `code`, or the toolkit's drawing.
    pub fn icon(&self, p: &mut Painter, code: char, stock: &str, size: f32, r: Rect, ink: Rgb) {
        if self.icon_face {
            p.system_icon(code, size, r, ink);
        } else {
            p.icon(stock, size, r.cx(), r.cy(), ink);
        }
    }
}

/// A scanned folder, with everything the tables show of it worked out once: the allocated
/// sizes, every file biggest first, the file types and their colours.
pub struct Scan {
    pub tree: Arc<Tree>,
    pub alloc: Vec<u64>,
    /// The name and folder places File View sorts by, made on the worker after the scan is on
    /// screen ([`Scan::make_ranks`]); until then a sort compares the slow way.
    ranks: OnceLock<Arc<Ranks>>,
    /// Every file, in the order of `files_sort` (biggest first unless File View's saved sort
    /// says another).
    pub files: Arc<Vec<usize>>,
    pub files_sort: (usize, bool),
    /// The file types, biggest first.
    pub exts: Vec<ExtRow>,
    /// Each of the biggest types' place among the colours.
    pub colours: HashMap<String, usize>,
}

impl Scan {
    /// A scan of a small tree for a test, the name and folder places made as well.
    #[cfg(test)]
    pub fn from_tree(tree: Tree) -> Scan {
        let p = logic::prepare(tree, DEFAULT_SORTS, look::COLOUR_COUNT);
        let scan = Scan { tree: p.tree, alloc: p.alloc, ranks: OnceLock::new(), files: Arc::new(p.files), files_sort: DEFAULT_SORTS.files, exts: p.exts, colours: p.colours };
        scan.make_ranks();
        scan
    }

    /// The window's own tree, shared and not copied (its children keep their order: the views
    /// order the children of a folder themselves when it opens), with every file in the order
    /// `files_sort` says. This is the long job: it runs on a worker ([`crate::views_body`]).
    #[cfg(test)]
    pub fn from_arc(tree: Arc<Tree>, files_sort: (usize, bool)) -> Scan {
        let p = logic::prepare_arc(tree, logic::Sorts { files: files_sort, ..DEFAULT_SORTS }, look::COLOUR_COUNT);
        Scan { tree: p.tree, alloc: p.alloc, ranks: OnceLock::new(), files: Arc::new(p.files), files_sort, exts: p.exts, colours: p.colours }
    }

    /// [`from_arc`](Self::from_arc) in its stages (`tables_logic::prepare_arc`'s: the allocated
    /// sizes, the files biggest first, their order, the file types and their colours), asking
    /// `go_on` before each: None as soon as it says no (the tree is no longer wanted).
    pub fn from_arc_while(tree: Arc<Tree>, files_sort: (usize, bool), mut go_on: impl FnMut() -> bool) -> Option<Scan> {
        go_on().then_some(())?;
        let alloc: Vec<u64> = tree.nodes.iter().map(|n| n.allocated).collect();
        go_on().then_some(())?;
        let mut files = sprawl_core::largest_files(&tree, usize::MAX);
        go_on().then_some(())?;
        logic::sort_file_list(&tree, &alloc, &Ranks::default(), files_sort, &mut files);
        go_on().then_some(())?;
        let mut exts = logic::ext_rows(&tree, &alloc);
        let colours = exts.iter().take(look::COLOUR_COUNT).enumerate().map(|(i, e)| (e.ext.clone(), i)).collect();
        logic::sort_ext_rows(&mut exts, DEFAULT_SORTS.exts);
        go_on().then_some(())?;
        Some(Scan { tree, alloc, ranks: OnceLock::new(), files: Arc::new(files), files_sort, exts, colours })
    }

    /// This scan with its files in the order `files_sort` (a worker's job: the whole list is
    /// sorted), everything else shared or copied. None when `go_on` says no first.
    pub fn reordered(&self, files_sort: (usize, bool), mut go_on: impl FnMut() -> bool) -> Option<Scan> {
        go_on().then_some(())?;
        let ranks = self.ranks();
        let mut files = self.files.as_ref().clone();
        logic::sort_file_list(&self.tree, &self.alloc, &ranks, files_sort, &mut files);
        go_on().then_some(())?;
        let exts = self.exts.iter().map(|e| ExtRow { ext: e.ext.clone(), size: e.size, alloc: e.alloc, files: e.files, percent: e.percent }).collect();
        let kept = OnceLock::new();
        if let Some(r) = self.ranks.get() {
            let _ = kept.set(r.clone());
        }
        Some(Scan { tree: self.tree.clone(), alloc: self.alloc.clone(), ranks: kept, files: Arc::new(files), files_sort, exts, colours: self.colours.clone() })
    }

    /// Makes the name and folder places (seconds on a big scan: the worker does it once the scan
    /// is shown, as the WinUI front end's `ranks_start` does).
    pub fn make_ranks(&self) {
        self.ranks.get_or_init(|| Arc::new(Ranks::of(&self.tree)));
    }

    /// The places, or empty ones while they are being made (a sort then compares directly).
    pub fn ranks(&self) -> Arc<Ranks> {
        self.ranks.get().cloned().unwrap_or_default()
    }

    /// The colour of a file type: its place among the biggest, else the grey.
    pub fn colour_of(&self, ext: &str) -> Rgb {
        self.colours.get(ext).map_or_else(look::ext_grey, |&i| look::ext_colour(i))
    }

    /// The footer's right side: the items scanned and the bytes they hold.
    pub fn footer_right(&self) -> String {
        let root = &self.tree.nodes[ROOT];
        rows_logic::scan_rows_note(root.items(), size(root.size))
    }
}

/// What a click or a key did, for the host: redraw, save a setting, open the row menu.
#[derive(Default, Debug, PartialEq)]
pub struct Reaction {
    /// The picture changed.
    pub redraw: bool,
    /// A setting of this front end's own to write: its key and its line.
    pub save: Option<(&'static str, String)>,
    /// A secondary press (or the menu key) on a row: where the row menu opens. The picks are
    /// already as the menu needs them (`menu_pick` of the WinUI front end).
    pub row_menu: Option<(f32, f32)>,
}

impl Reaction {
    pub fn redraw() -> Reaction {
        Reaction { redraw: true, ..Reaction::default() }
    }

    pub fn saved(key: &'static str, line: String) -> Reaction {
        Reaction { redraw: true, save: Some((key, line)), row_menu: None }
    }
}

/// A key as Windows' virtual-key code, the numbers the WinUI front end's `table_key` and the
/// shared `tables_rows_logic` go by.
pub fn vk(name: &KeyName) -> Option<i32> {
    Some(match name {
        KeyName::Char(c) if c.is_ascii_alphanumeric() => i32::from(c.to_ascii_uppercase() as u8),
        KeyName::Char(_) | KeyName::F(_) | KeyName::Tab | KeyName::Backspace | KeyName::Delete => return None,
        KeyName::Escape => 27,
        KeyName::Enter => 13,
        KeyName::Space => 32,
        KeyName::PageUp => 33,
        KeyName::PageDown => 34,
        KeyName::End => 35,
        KeyName::Home => 36,
        KeyName::Left => 37,
        KeyName::Up => 38,
        KeyName::Right => 39,
        KeyName::Down => 40,
    })
}

// ------------------------------------------------------------------------------ picked rows

/// The rows of a table as nodes of the scan: a row's node, and the row of a node if it is shown.
pub trait RowNodes {
    fn count(&self) -> usize;
    fn node(&self, row: usize) -> usize;
    fn row_of(&self, node: usize) -> Option<usize>;
}

/// What a command acts on: the top-most picked nodes and their size.
#[derive(Debug, PartialEq)]
pub struct Top {
    pub nodes: Vec<usize>,
    pub size: u64,
}

/// [`Picks::top`]'s answer, kept until the picks or the rows change.
#[derive(Default, Clone)]
struct TopCache(RefCell<Option<(u64, Rc<Top>)>>);

impl std::fmt::Debug for TopCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TopCache")
    }
}

/// The keyboard's row and the rows picked, as the WinUI front end keeps them (`selected` and
/// `marked`), by node number, so folding a folder or sorting leaves them where they are.
///
/// Three different sets come out of them, which a command must not mix up: the primary row (the
/// row clicked or the keyboard is on: [`primary`](Self::primary)), every row picked
/// ([`picked`](Self::picked)) and the top-most of those ([`top`](Self::top)), which is what a
/// delete or the footer counts. The fields are private so every change goes through a method
/// that makes the kept answer of `top` stale.
#[derive(Default, Clone, Debug)]
pub struct Picks {
    selected: Option<usize>,
    marked: BTreeSet<usize>,
    /// Counts the changes to the picks and to the rows they are read against.
    rev: u64,
    kept: TopCache,
}

impl PartialEq for Picks {
    fn eq(&self, other: &Picks) -> bool {
        self.selected == other.selected && self.marked == other.marked
    }
}

impl Picks {
    /// The keyboard's row, as the last click, key or menu left it.
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// The row a single-item command acts on: the one clicked or the keyboard is on.
    pub fn primary(&self) -> Option<usize> {
        self.selected
    }

    /// The rows picked on top of the keyboard's row (Ctrl or Shift, Ctrl+A).
    pub fn marked(&self) -> &BTreeSet<usize> {
        &self.marked
    }

    /// The rows the picks are read against changed (a folder opened, a new order): what was
    /// worked out from them is worked out again.
    pub fn touch(&mut self) {
        self.rev += 1;
    }

    /// The keyboard's row goes to `n` (or nowhere); the marks stay.
    pub fn select(&mut self, n: Option<usize>) {
        self.touch();
        self.selected = n;
    }

    /// `n` alone is picked: no marks, the keyboard on it.
    pub fn pick_only(&mut self, n: usize) {
        self.touch();
        self.marked.clear();
        self.selected = Some(n);
    }

    /// The marks go, the keyboard's row stays.
    pub fn clear_marks(&mut self) {
        self.touch();
        self.marked.clear();
    }

    /// `n` joins the marks.
    pub fn mark(&mut self, n: usize) {
        self.touch();
        self.marked.insert(n);
    }

    /// Only the marks `keep` says yes to stay.
    pub fn retain_marks(&mut self, keep: impl FnMut(&usize) -> bool) {
        self.touch();
        self.marked.retain(keep);
    }

    /// Whether a row is drawn picked: one of the marks, or the keyboard's row when nothing else
    /// is marked.
    pub fn is_picked(&self, node: usize) -> bool {
        picked_selected(&self.marked, self.selected) == Some(node) || self.marked.contains(&node)
    }

    /// The keyboard's row, if the table shows it.
    pub fn selected_listed(&self, rows: &impl RowNodes) -> Option<usize> {
        self.selected.filter(|&s| rows.row_of(s).is_some())
    }

    /// A click on row `k`: Ctrl adds it or takes it away, Shift picks the run from the keyboard's
    /// row, neither picks it alone (`row_tapped_inner`).
    pub fn click(&mut self, rows: &impl RowNodes, k: usize, ctrl: bool, shift: bool) {
        self.touch();
        let n = rows.node(k);
        let pick = crate::table_keys::pick(ctrl, shift);
        if pick == crate::table_keys::Pick::Range {
            let from = self.selected_listed(rows).and_then(|s| rows.row_of(s)).unwrap_or(k);
            let (a, b) = (from.min(k), from.max(k));
            self.marked = (a..=b).map(|i| rows.node(i)).collect();
            if self.selected_listed(rows).is_none() {
                self.selected = Some(rows.node(from));
            }
            return;
        }
        if pick == crate::table_keys::Pick::Toggle {
            // the first Ctrl+click picks the row the keyboard was on too; later ones only toggle
            if self.marked.is_empty() {
                if let Some(s) = self.selected_listed(rows) {
                    self.marked.insert(s);
                }
            }
            let left_out = self.marked.remove(&n);
            if !left_out {
                self.marked.insert(n);
            }
            // the keyboard never stays on a row that is not picked
            self.selected = rows_logic::ctrl_click_selected(&self.marked, left_out, n);
            return;
        }
        self.marked.clear();
        self.selected = Some(n);
    }

    /// The keyboard moves from row `from` to row `to` (an arrow, a page key, Home, End): with
    /// Shift the run joins the picks, without it the picks go unless the keyboard stays on its
    /// row where they stay (`keeps`).
    pub fn step(&mut self, rows: &impl RowNodes, from: usize, to: usize, shift: bool, keeps: bool) {
        self.touch();
        if shift {
            self.marked.extend(self.selected_listed(rows));
        } else if !keeps {
            self.marked.clear();
        }
        self.selected = Some(rows.node(to));
        if shift {
            self.marked.extend((from.min(to)..=from.max(to)).map(|i| rows.node(i)));
        }
    }

    /// Ctrl+A: every row picked.
    pub fn select_all(&mut self, rows: &impl RowNodes) {
        self.touch();
        // sorted before it is a set, which the set then takes in one pass
        let mut all: Vec<usize> = (0..rows.count()).map(|i| rows.node(i)).collect();
        all.sort_unstable();
        self.marked = all.into_iter().collect();
        if self.selected_listed(rows).is_none() && rows.count() > 0 {
            self.selected = Some(rows.node(0));
        }
    }

    /// Esc: the picks go (the keyboard's row stays). False when there were none.
    pub fn drop_marks(&mut self) -> bool {
        let had = !self.marked.is_empty();
        if had {
            self.touch();
        }
        self.marked.clear();
        had
    }

    /// A secondary press on node `n`: the menu acts on the picks when `n` is one of them, else
    /// on `n` alone (`menu_pick`). Either way `n` is the primary row.
    pub fn menu_on(&mut self, n: usize) {
        self.touch();
        if !self.marked.contains(&n) {
            self.marked.clear();
        }
        self.selected = Some(n);
    }

    /// Every node picked, the root and what is inside another picked folder included
    /// (`picked_nodes` before `topmost`): the marks, or the keyboard's row when none are marked.
    #[allow(dead_code)]
    pub fn picked(&self, rows: &impl RowNodes) -> Vec<usize> {
        let mut all: Vec<usize> = self.marked.iter().copied().collect();
        if self.marked.is_empty() {
            all.extend(self.selected_listed(rows));
        }
        all
    }

    /// What a delete or the footer counts, top-most nodes only (what is inside another picked
    /// folder counts once, the root never): the marks, or with none the keyboard's row alone
    /// (`tree_targets`, `topmost`). Worked out once for the picks as they are.
    pub fn top(&self, tree: &Tree) -> Rc<Top> {
        if let Some((rev, top)) = &*self.kept.0.borrow() {
            if *rev == self.rev {
                return top.clone();
            }
        }
        let extra = if self.marked.is_empty() { self.selected } else { None };
        let top = Rc::new(topmost(tree, &self.marked, extra));
        *self.kept.0.borrow_mut() = Some((self.rev, top.clone()));
        top
    }

    /// [`top`](Self::top)'s nodes.
    #[cfg(test)]
    pub fn targets(&self, tree: &Tree) -> Vec<usize> {
        self.top(tree).nodes.clone()
    }

    /// The footer's left side: what is picked and its size, or the keyboard's row and its size.
    pub fn footer(&self, tree: &Tree) -> String {
        if !self.marked.is_empty() {
            let top = self.top(tree);
            return rows_logic::picks_note(top.nodes.len(), size(top.size));
        }
        match self.selected {
            Some(n) if n < tree.nodes.len() => rows_logic::selection_note(&tree.path_of(n), size(tree.nodes[n].size)),
            _ => String::new(),
        }
    }
}

/// `marked` and `extra` as top-most nodes of the scan (the root and numbers past the tree
/// dropped), with the bytes they hold.
pub fn topmost(tree: &Tree, marked: &BTreeSet<usize>, extra: Option<usize>) -> Top {
    let n = tree.nodes.len();
    let all = || marked.iter().copied().chain(extra.filter(|e| !marked.contains(e))).filter(|&i| i != ROOT && i < n);
    // only a folder can hold another picked node: with none picked, nothing needs its parents read
    let folders: HashSet<usize> = all().filter(|&i| tree.nodes[i].is_dir).collect();
    let nodes: Vec<usize> = if folders.is_empty() {
        all().collect()
    } else {
        all()
            .filter(|&i| {
                let mut p = tree.nodes[i].parent;
                while let Some(q) = p {
                    if folders.contains(&q) {
                        return false;
                    }
                    p = tree.nodes[q].parent;
                }
                true
            })
            .collect()
    };
    let size = nodes.iter().map(|&i| tree.nodes[i].size).sum();
    Top { nodes, size }
}

// ------------------------------------------------------------------------------ the percent cell

/// The figure in the percent cell: one decimal and a space before the sign, as the WinUI
/// front end writes it.
pub fn percent_text(pct: f64) -> String {
    format!("{:.1} %", if pct.is_finite() { pct } else { 0.0 })
}

/// How much of the cell's bar is filled, 0 to 1.
pub fn percent_fraction(pct: f64) -> f32 {
    if pct.is_finite() { (pct / 100.0).clamp(0.0, 1.0) as f32 } else { 0.0 }
}

/// The percent cell: a bar (the track in the line colour, the share in the accent washed to
/// 45 %, as the WinUI front end washes it, so the figure reads on it) with the figure at its
/// right end. `cell` is the column's rectangle in the row; the bar sits 6 px in at the sides
/// and 4 px at the top and bottom, as in the WinUI front end.
pub fn pct_cell(p: &mut Painter, skin: &Skin, cell: Rect, pct: f64, text: Rgb) {
    if cell.w <= 12.0 {
        return;
    }
    let bar = Rect::new(cell.x + 6.0, cell.y + 4.0, cell.w - 12.0, (cell.h - 8.0).max(0.0));
    let mut look = ProgressLook::default();
    look.radius = Some(3.0);
    look.min_fill = Some(0.0);
    look.track = Some(skin.pal.line);
    look.fill = Some(mix(skin.ink.card, skin.pal.accent, 0.55));
    look.high_contrast = skin.high_contrast;
    crate::theme_style::Style::current().progress(p, &skin.pal, bar, percent_fraction(pct), look, 0.45);
    p.theme_text_right(Face::Ui, 12.0, bar.right() - 6.0, bar.cy(), &percent_text(pct), text);
}

// ------------------------------------------------------------------------------ the grid

/// What the pointer is over in a table.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hot {
    Header(HeaderHit),
    Row(usize),
}

/// Where a pane's parts are.
#[derive(Clone, Copy, Debug)]
pub struct Geo {
    #[allow(dead_code)] // the pane's whole card, for a view that draws on it
    pub card: Rect,
    pub header: Rect,
    pub rows: Rect,
}

pub fn geo(card: Rect) -> Geo {
    let header = Rect::new(card.x + 1.0, card.y + 1.0, (card.w - 2.0).max(0.0), table::HEADER_H);
    let rows = Rect::new(header.x, header.bottom(), header.w, (card.bottom() - 1.0 - FOOT - header.bottom()).max(0.0));
    Geo { card, header, rows }
}

/// The two panes of a view in `area`: the list two thirds wide, the file types the rest.
pub fn panes(area: Rect) -> (Rect, Rect) {
    if !types_shown() {
        return (area, Rect::new(area.right(), area.y, 0.0, area.h));
    }
    let room = (area.w - GAP).max(0.0);
    let left = (room * 2.0 / 3.0).round();
    (Rect::new(area.x, area.y, left, area.h), Rect::new(area.x + left + GAP, area.y, room - left, area.h))
}

/// A table's header, its columns the user arranges, the rows' scroll and what is lit.
pub struct Grid {
    pub row_height: f32,
    pub table: Table,
    /// The settings key the table's columns are kept under.
    pub key: &'static str,
    pub scroll: f32,
    /// The header's menu of columns, while it is open.
    pub col_menu: Option<Menu<ColumnChoice>>,
    pub hot: Option<Hot>,
    pub pressed_row: Option<usize>,
    header_down: bool,
    /// The line the empty rows show.
    pub note: &'static str,
}

/// What the rows say while there is no scan to list.
pub const NOTHING: &str = "Nothing scanned yet.";
/// What the rows say while the scan is being made ready.
pub const PREPARING: &str = "Preparing the list...";

/// What a press in a header became.
#[derive(Debug, PartialEq)]
pub enum Headed {
    /// Not the header's.
    No,
    /// Taken (an edge or a title in hand): redraw.
    Held,
}

impl Grid {
    pub fn new(table: Table, key: &'static str) -> Grid {
        Grid { table, key, scroll: 0.0, row_height: ROW_H, col_menu: None, hot: None, pressed_row: None, header_down: false, note: NOTHING }
    }

    /// A new scan replaced what the rows showed: back to the top, nothing lit (the lit row was
    /// a row of the old list).
    pub fn reset_for_scan(&mut self) {
        self.scroll = 0.0;
        self.hot = None;
        self.pressed_row = None;
    }

    /// The message an empty list draws, centred in `rows`.
    pub fn draw_note(&self, p: &mut Painter, skin: &Skin, rows: Rect) {
        let w = p.theme_measure(Face::Ui, 13.0, self.note).min(rows.w);
        p.theme_text(Face::Ui, 13.0, rows.x + (rows.w - w) / 2.0, rows.y + (rows.h / 3.0).max(ROW_H), self.note, skin.pal.faint, rows.w);
    }

    /// The rows' geometry for `count` rows in `area` (the pane's `rows`).
    pub fn rows(&self, area: Rect, count: usize) -> Rows {
        let mut r = Rows::new(self.row_height, area.h, count);
        r.scroll = r.clamp_scroll(self.scroll);
        r
    }

    /// The columns laid out for the rows' width, less the scroll bar's room.
    pub fn layout(&mut self, g: &Geo) {
        self.table.layout(g.rows.w - BAR_W);
    }

    /// The settings line of the columns.
    pub fn setting(&self) -> String {
        self.table.to_setting()
    }

    pub fn saved(&self) -> Reaction {
        Reaction::saved(self.key, self.setting())
    }

    /// Draws the header, its line above the rows and the title being carried.
    pub fn draw_header(&mut self, p: &mut Painter, skin: &Skin, g: &Geo) {
        let px = p.px();
        p.fill(Rect::new(g.header.x, g.header.bottom() - px, g.header.w, px), skin.pal.line);
        let hot = match self.hot {
            Some(Hot::Header(h)) => Some(h),
            _ => None,
        };
        let hot = self.table.dragging().map(HeaderHit::Edge).or(hot).filter(|_| self.col_menu.is_none());
        table::draw_header_styled(p, &skin.pal, &self.table, g.header, hot, false, HeaderStyle::new().sort_mark(SortMark::Chevron).skip_untitled_edges(true));
        table::draw_header_move(p, &skin.pal, &self.table, g.header);
    }

    /// The scroll bar's track and thumb, drawn.
    pub fn draw_bar(&self, p: &mut Painter, skin: &Skin, g: &Geo, count: usize, active: bool) {
        if let Some((track, thumb)) = self.rows(g.rows, count).thumb(g.rows) {
            scroll::draw_scrollbar(p, &skin.pal, track, thumb, active);
        }
    }

    /// What the pointer at `(x, y)` is over.
    pub fn target(&self, g: &Geo, count: usize, x: f32, y: f32) -> Option<Hot> {
        if let Some(hit) = self.table.hit(g.header, x, y) {
            return Some(Hot::Header(hit));
        }
        self.rows(g.rows, count).row_at(g.rows, x, y).map(Hot::Row)
    }

    /// The pointer moved: true when what is lit changed.
    pub fn moved(&mut self, g: &Geo, count: usize, x: f32, y: f32) -> bool {
        if self.header_down {
            return self.table.drag_to(g.header, x, y);
        }
        let t = if self.col_menu.is_some() { None } else { self.target(g, count, x, y) };
        let changed = t != self.hot;
        self.hot = t;
        changed
    }

    /// The pointer is over an edge that can be dragged: the host shows the resize cursor.
    pub fn cursor(&self) -> Cursor {
        if self.table.dragging().is_some() || matches!(self.hot, Some(Hot::Header(HeaderHit::Edge(_)))) {
            Cursor::ResizeEw
        } else {
            Cursor::Default
        }
    }

    /// A left press at `(x, y)` in the header: takes hold of an edge or a title.
    pub fn press_header(&mut self, g: &Geo, x: f32, y: f32) -> Headed {
        if self.col_menu.is_some() || !g.header.contains(x, y) {
            return Headed::No;
        }
        if self.table.press_movable(g.header, x, y).is_some() {
            self.header_down = true;
        }
        Headed::Held
    }

    /// A release: what the header's press became. `Some(column id)` is a click on that
    /// column's title (the view sorts); the reaction says what else changed.
    pub fn release_header(&mut self, g: &Geo, x: f32, y: f32) -> Option<(Option<usize>, Reaction)> {
        if !std::mem::take(&mut self.header_down) {
            return None;
        }
        Some(match self.table.release_at(g.header, x, y) {
            HeaderRelease::Click(k) => (self.table.columns().get(k).map(|c| c.id as usize), Reaction::redraw()),
            HeaderRelease::Resized(_) | HeaderRelease::Moved(_) => (None, self.saved()),
            _ => (None, Reaction::redraw()),
        })
    }

    /// A secondary press in the header: the menu that shows and hides columns, at `(x, y)`.
    pub fn open_menu(&mut self, x: f32, y: f32) {
        self.table.cancel();
        self.header_down = false;
        self.hot = None;
        self.col_menu = Some(Menu::new(self.table.column_menu("Reset columns", |c| c), x, y, false).with_look(page::menu_look()));
    }

    /// Lets go of a press held in the header (the window lost the keyboard, or Escape).
    pub fn cancel(&mut self) {
        self.table.cancel();
        self.header_down = false;
        self.pressed_row = None;
    }

    /// A row of the columns' menu was chosen.
    fn choose(&mut self, choice: ColumnChoice) -> Reaction {
        self.col_menu = None;
        if self.table.apply_choice(choice) { self.saved() } else { Reaction::redraw() }
    }

    /// Gives the open menu of columns an event; `None` when no menu is open, else what it
    /// did. While it is open it is a popup: it gets the pointer and the keys first.
    pub fn menu_event(&mut self, event: &Event, pointer: (f32, f32)) -> Option<Reaction> {
        let menu = self.col_menu.as_mut()?;
        let mut chosen = None;
        let mut closed = false;
        match event {
            Event::PointerMove { x, y } => {
                let _ = menu.route_pointer(*x, *y);
            }
            Event::Press { x, y, button: Button::Left, .. } => match menu.click(*x, *y) {
                submenu::Outcome::Chosen(choice) => chosen = Some(choice),
                submenu::Outcome::Outside | submenu::Outcome::Close => closed = true,
                _ => {}
            },
            Event::Press { .. } => closed = true,
            Event::Wheel { dy, .. } => {
                let _ = menu.route_wheel(pointer.0, pointer.1, *dy);
            }
            Event::Key(k) => match k.name {
                Some(KeyName::Escape) => closed = true,
                Some(KeyName::Up) => menu.step(false),
                Some(KeyName::Down) => menu.step(true),
                Some(KeyName::Enter | KeyName::Space) if !k.repeat => chosen = menu.chosen(),
                _ => {}
            },
            _ => {}
        }
        if let Some(choice) = chosen {
            return Some(self.choose(choice));
        }
        if closed {
            self.col_menu = None;
        }
        Some(Reaction::redraw())
    }

    /// The open menu of columns drawn over everything, in the host's window of `w` by `h`.
    pub fn draw_menu(&mut self, p: &mut Painter, skin: &Skin, w: f32, h: f32) {
        if let Some(menu) = &mut self.col_menu {
            crate::theme_style::menu(p, &page::menu_pal(&skin.pal), menu, Rect::new(0.0, 0.0, w, h),
                mdshared_ui::anim::Id::new(("Columns menu", self.key)));
        }
    }

    /// The menu's drawn bounds, for the host's frost.
    pub fn menu_bounds(&self) -> Option<Rect> {
        self.col_menu.as_ref().map(|m| if m.rect().w > 0.0 && m.rect().h > 0.0 { m.drawn_bounds() } else { Rect::default() })
    }

    /// The page under the menu changed: it takes a new blurred copy at its next draw.
    pub fn under_changed(&mut self) {
        if let Some(menu) = &mut self.col_menu {
            menu.under_changed();
        }
    }

    /// The wheel over the rows: true when the scroll moved.
    pub fn wheel(&mut self, g: &Geo, count: usize, dy: f32) -> bool {
        let rows = self.rows(g.rows, count);
        let to = rows.clamp_scroll(rows.scroll - dy);
        let moved = to != self.scroll;
        self.scroll = to;
        moved
    }
}

/// A press, a move or a release the scroll bar of a list may take, before the rows under it see
/// it (as Search's list does through the toolkit's bar pointer): the new scroll when the bar
/// moved it, and the outcome. `over` says the event was the bar's. The repeat of a held track
/// has no timer here: a press on the track pages once.
pub fn bar_event(bar: &mut BarPointer, rows: &Rows, area: Rect, event: &Event, now: Instant) -> (BarOutcome, Option<f32>) {
    let mut vp = Viewport::new((0.0, f64::from(rows.content())), (0.0, f64::from(rows.view)));
    vp.offset.1 = f64::from(rows.scroll);
    let out = bar_pointer_event(bar, &mut vp, (rows.thumb(area), None), event, now);
    let scrolled = out.scrolled.then(|| rows.clamp_scroll(vp.offset.1 as f32));
    (out, scrolled)
}

pub fn bar_pointer_event(bar: &mut BarPointer, vp: &mut Viewport, bars: scroll::Bars, event: &Event, now: Instant) -> BarOutcome {
    let changed = |c: bool| {
        let mut out = BarOutcome::default();
        out.changed = c;
        out
    };
    match event {
        Event::Press { x, y, button: Button::Left, .. } => bar.press(vp, bars, *x, *y, now),
        Event::Release { x, y, button: Button::Left } => bar.release(bars, *x, *y),
        Event::Press { x, y, .. } => bar.other_press_taken(bars, *x, *y),
        Event::Release { x, y, .. } => bar.other_release(bars, *x, *y),
        Event::PointerMove { x, y } => bar.pointer_move(vp, bars, *x, *y),
        Event::PointerLeave => changed(bar.leave()),
        Event::Focus(false) | Event::PressLost { .. } => changed(bar.cancel()),
        _ => BarOutcome::default(),
    }
}

/// A pane's card: its shadow, then the fill and the line round it.
pub fn draw_card(p: &mut Painter, skin: &Skin, card: Rect) {
    p.shadow_with(card, 8.0, skin.pal.dark, 0.35);
    crate::theme_style::card(p, &skin.pal, card, 8.0, skin.ink.card, skin.pal.line);
}

/// One row's background: the stripe, the picked fill with its accent mark, the lit row.
pub fn draw_row_bg(p: &mut Painter, skin: &Skin, r: Rect, i: usize, id: mdshared_ui::anim::Id, picked: bool, hovered: bool, pressed: bool) {
    if i % 2 == 1 {
        p.fill(r, skin.ink.stripe);
    }
    let style = crate::theme_style::Style::current();
    style.table_row(p, &skin.pal, r, id, RowState { selected: picked, hovered, pressed, high_contrast: skin.high_contrast });
}

/// The text colours of a row: its main text, a quiet one, and a faint one (the second and
/// third of the table's palette; a picked row under a contrast theme takes the selection's).
pub fn row_inks(skin: &Skin, picked: bool) -> (Rgb, Rgb, Rgb) {
    let pal = &skin.pal;
    if skin.high_contrast && picked {
        let (_, on) = tokens::selected(pal, true);
        return (on, on, on);
    }
    (pal.text, pal.muted, pal.faint)
}

// ------------------------------------------------------------------------------ File Types

/// Column ids of the types table: the places in [`EXTS`].
const T_SWATCH: u32 = 0;
const T_EXT: u32 = 1;
const T_TYPE: u32 = 2;
const T_PERCENT: u32 = 3;
const T_SIZE: u32 = 4;
const T_ALLOC: u32 = 5;
const T_FILES: u32 = 6;

fn types_table(mode: u8) -> Table {
    let ext_flex = if mode >= 2 { 1.0 } else { 0.0 };
    let mut t = Table::new(vec![
        Column::new(T_SWATCH, "", 22.0).min(22.0).unsortable().fixed(),
        Column::new(T_EXT, "Extension", 78.0).min(60.0).flex(ext_flex),
        Column::new(T_TYPE, "File Type", 120.0).min(90.0).flex(1.0),
        Column::new(T_PERCENT, "Percent", 96.0).min(80.0).align(Align::Center),
        Column::new(T_SIZE, "Size", 80.0).min(64.0).align(Align::Right),
        Column::new(T_ALLOC, "Allocated", 100.0).min(96.0).align(Align::Right),
        Column::new(T_FILES, "Files", 70.0).min(50.0).align(Align::Right),
    ]);
    // the columns a narrow pane leaves out, as `ext_cols_of` does
    let cols = logic::ext_cols_of(mode);
    for (k, c) in cols.iter().enumerate() {
        if c.width == 0.0 {
            t.set_shown(k, false);
        }
    }
    t
}

/// The File Types pane: a table of the types, biggest first, the colour each has on the map,
/// and the type the user picked.
pub struct Types {
    pub row_height: f32,
    table: Table,
    mode: u8,
    pub scroll: f32,
    pub sort: (usize, bool),
    pub rows: Vec<ExtRow>,
    /// The type picked (its extension, as the scan names it), if any.
    pub selected: Option<String>,
    hot: Option<Hot>,
    pressed_row: Option<String>,
    header_down: bool,
}

impl Types {
    pub fn new(scan: Option<&Scan>) -> Types {
        let mut t = Types { row_height: ROW_H, table: types_table(0), mode: 0, scroll: 0.0, sort: DEFAULT_SORTS.exts, rows: Vec::new(), selected: None, hot: None, pressed_row: None, header_down: false };
        t.set_scan(scan);
        t
    }

    pub fn set_scan(&mut self, scan: Option<&Scan>) {
        self.rows = scan.map(|s| s.exts.iter().map(|e| ExtRow { ext: e.ext.clone(), size: e.size, alloc: e.alloc, files: e.files, percent: e.percent }).collect()).unwrap_or_default();
        self.selected = None;
        self.scroll = 0.0;
        // the lit row and a title in hand belonged to the old list
        self.hot = None;
        self.pressed_row = None;
        self.header_down = false;
        self.table.cancel();
        self.sorted();
    }

    /// The pane's rows and where its scroll bar is, for the bar's pointer.
    pub fn bar_rows(&self, card: Rect) -> (Rows, Rect) {
        let g = geo(card);
        (self.row_rows(&g), g.rows)
    }

    fn sorted(&mut self) {
        self.sort = logic::ext_sort_for(self.mode, self.sort);
        logic::sort_ext_rows(&mut self.rows, self.sort);
        self.table.set_sort(Some(Sort { column: self.sort.0 as u32, descending: self.sort.1 }));
    }

    pub fn set_sort(&mut self, sort: (usize, bool)) {
        let sort = logic::ext_sort_for(self.mode, sort);
        if sort != self.sort {
            self.sort = sort;
            self.sorted();
        }
    }

    /// Which columns a pane `width` wide shows (`ext_mode_for`), and the table made for them.
    pub(crate) fn fit(&mut self, width: f32) {
        let mode = logic::ext_mode_for(f64::from(width));
        if mode != self.mode {
            self.mode = mode;
            self.table = types_table(mode);
            self.sorted();
        }
    }

    fn row_rows(&self, g: &Geo) -> Rows {
        let mut r = Rows::new(self.row_height, g.rows.h, self.rows.len());
        r.scroll = r.clamp_scroll(self.scroll);
        r
    }

    /// The pane drawn in `card`.
    pub fn draw(&mut self, p: &mut Painter, skin: &Skin, scan: Option<&Scan>, card: Rect, bar_active: bool) {
        if card.w <= 0.0 {
            return;
        }
        let g = geo(card);
        self.fit(card.w);
        self.table.layout(g.rows.w - BAR_W);
        let pal = skin.pal;
        draw_card(p, skin, card);
        let px = p.px();
        p.fill(Rect::new(g.header.x, g.header.bottom() - px, g.header.w, px), pal.line);
        let hot = match self.hot {
            Some(Hot::Header(h)) => Some(h),
            _ => None,
        };
        table::draw_header_styled(p, &pal, &self.table, g.header, hot, false, HeaderStyle::new().sort_mark(SortMark::Chevron).skip_untitled_edges(true));
        let rows = self.row_rows(&g);
        let clip = p.clip(g.rows);
        let col = |id: u32| self.table.index_of(id).filter(|&k| self.table.is_shown(k));
        let (c_sw, c_ext, c_type, c_pct, c_size, c_alloc, c_files) = (col(T_SWATCH), col(T_EXT), col(T_TYPE), col(T_PERCENT), col(T_SIZE), col(T_ALLOC), col(T_FILES));
        for i in rows.visible() {
            let e = &self.rows[i];
            let r = rows.rect(g.rows, i);
            let picked = self.selected.as_deref() == Some(e.ext.as_str());
            let hovered = self.hot == Some(Hot::Row(i));
            draw_row_bg(p, skin, r, i, mdshared_ui::anim::Id::new(("File type row", &e.ext)),
                picked, hovered, hovered && self.pressed_row.as_ref() == Some(&e.ext));
            let (text, quiet, faint) = row_inks(skin, picked);
            if let (Some(c), Some(scan)) = (c_sw, scan) {
                let cell = self.table.cell(r, c);
                p.rbox(Rect::new(cell.x + 8.0, cell.cy() - 6.0, 12.0, 12.0), 3.0, scan.colour_of(&e.ext));
            }
            if let Some(c) = c_ext {
                let cell = self.table.cell(r, c);
                let label = rows_logic::extension_label(&e.ext);
                let (label, ink_label) = if label.is_empty() { ("(none)".to_string(), faint) } else { (label, text) };
                let old = p.clip(cell);
                p.theme_text(Face::Ui, 12.0, cell.x + 8.0, cell.cy(), &label, ink_label, (cell.w - 8.0 - 4.0).max(0.0));
                p.restore(old);
            }
            if let Some(c) = c_type {
                table::draw_cell_text(p, self.table.cell(r, c), Align::Left, &file_type(&e.ext), quiet);
            }
            if let Some(c) = c_pct {
                pct_cell(p, skin, self.table.cell(r, c), e.percent, text);
            }
            if let Some(c) = c_size {
                table::draw_cell_text(p, self.table.cell(r, c), Align::Right, &size(e.size), text);
            }
            if let Some(c) = c_alloc {
                table::draw_cell_text(p, self.table.cell(r, c), Align::Right, &size(e.alloc), text);
            }
            if let Some(c) = c_files {
                table::draw_cell_text(p, self.table.cell(r, c), Align::Right, &thousands(e.files), text);
            }
        }
        p.restore(clip);
        if let Some((track, thumb)) = rows.thumb(g.rows) {
            scroll::draw_scrollbar(p, &pal, track, thumb, bar_active);
        }
    }

    /// The pointer moved over the pane drawn in `card`: true when what is lit changed.
    pub fn moved(&mut self, card: Rect, x: f32, y: f32) -> bool {
        let g = geo(card);
        if self.header_down {
            return self.table.drag(x);
        }
        let t = self.table.hit(g.header, x, y).map(Hot::Header).or_else(|| self.row_rows(&g).row_at(g.rows, x, y).map(Hot::Row));
        let changed = t != self.hot;
        self.hot = t;
        changed
    }

    pub fn leave(&mut self) -> bool {
        self.hot.take().is_some()
    }

    /// A left press at `(x, y)`: a title (a sort, on release), or a row (its type picked, or let
    /// go when it is the one picked). True when the press was in the pane.
    pub fn press(&mut self, card: Rect, x: f32, y: f32) -> bool {
        let g = geo(card);
        if !card.contains(x, y) {
            return false;
        }
        if self.table.press_movable(g.header, x, y).is_some() {
            self.header_down = true;
            return true;
        }
        if let Some(i) = self.row_rows(&g).row_at(g.rows, x, y) {
            let ext = self.rows[i].ext.clone();
            self.selected = rows_logic::next_extension(self.selected.as_deref(), &ext);
            self.pressed_row = Some(ext);
        }
        true
    }

    /// A release: a click on a title sorts by its column, as the WinUI front end's header does
    /// (`next_sort`). True when anything changed.
    pub fn release(&mut self, card: Rect, x: f32, y: f32) -> bool {
        if !std::mem::take(&mut self.header_down) {
            return self.pressed_row.take().is_some();
        }
        let g = geo(card);
        let k = match self.table.release_at(g.header, x, y) {
            HeaderRelease::Click(k) => k,
            _ => return true,
        };
        let c = self.table.columns().get(k).map_or(0, |c| c.id as usize);
        let key = EXTS[c].key();
        if key == logic::Key::None {
            return true;
        }
        self.sort = logic::next_sort(c, key, self.sort);
        self.sorted();
        true
    }

    pub fn cancel(&mut self) {
        self.table.cancel();
        self.header_down = false;
        self.pressed_row = None;
    }

    pub fn wheel(&mut self, card: Rect, dy: f32) -> bool {
        let g = geo(card);
        let rows = self.row_rows(&g);
        let to = rows.clamp_scroll(rows.scroll - dy);
        let moved = to != self.scroll;
        self.scroll = to;
        moved
    }

    /// A key while the pane has the keyboard (`ext_key`): the arrows and page keys move the
    /// picked type, Esc lets it go. True when it was used.
    pub fn key(&mut self, card: Rect, name: &KeyName) -> bool {
        // no types, no keys: Esc goes on to whoever else wants it (`ext_key` of the WinUI front end)
        if self.rows.is_empty() {
            return false;
        }
        if !matches!(crate::table_keys::key(name, Default::default()), Some(crate::table_keys::Action::Move(_) | crate::table_keys::Action::Escape)) {
            return false;
        }
        let Some(code) = vk(name) else { return false };
        let g = geo(card);
        let at = self.selected.as_ref().and_then(|s| self.rows.iter().position(|r| &r.ext == s));
        match rows_logic::ext_key(code, at, self.rows.len().saturating_sub(1)) {
            rows_logic::ExtKey::Clear => self.selected = None,
            rows_logic::ExtKey::Select(i) if i < self.rows.len() => {
                self.selected = Some(self.rows[i].ext.clone());
                let rows = self.row_rows(&g);
                self.scroll = rows.reveal(i);
            }
            _ => return false,
        }
        true
    }

    /// How many columns the pane shows now.
    #[cfg(test)]
    pub fn columns(&self) -> usize {
        self.table.shown().count()
    }
}

/// The icon-font code points and the toolkit's fallbacks the views use.
pub mod icon {
    use super::glyph;
    pub const FOLDER: (char, &str) = ('\u{E8B7}', glyph::FOLDER);
    pub const FILE: (char, &str) = ('\u{E7C3}', glyph::DOC);
    pub const ROOT: (char, &str) = ('\u{EDA2}', glyph::DRIVE);
    pub const CHEVRON_RIGHT: char = '\u{E76C}';
    pub const CHEVRON_DOWN: char = '\u{E70D}';
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use sprawl_core::Node;

    /// A tree of `(name, parent, size, is_dir)`; folders add up what is below them.
    pub fn tree_of(items: &[(&str, usize, u64, bool)]) -> Tree {
        let mut t = Tree { root_path: std::path::PathBuf::from("C:\\fixture"), ..Tree::default() };
        t.nodes.push(Node { name: "fixture".into(), is_dir: true, ..Node::default() });
        for (i, (name, parent, size, is_dir)) in items.iter().enumerate() {
            let id = i + 1;
            t.nodes.push(Node { name: (*name).into(), is_dir: *is_dir, size: if *is_dir { 0 } else { *size }, allocated: if *is_dir { 0 } else { *size }, files: u64::from(!*is_dir), parent: Some(*parent), ..Node::default() });
            t.nodes[*parent].children.push(id);
        }
        for id in (1..t.nodes.len()).rev() {
            let p = t.nodes[id].parent.unwrap_or(0);
            let (size, alloc, files, folders) = (t.nodes[id].size, t.nodes[id].allocated, t.nodes[id].files, t.nodes[id].folders + u64::from(t.nodes[id].is_dir));
            t.nodes[p].size += size;
            t.nodes[p].allocated += alloc;
            t.nodes[p].files += files;
            t.nodes[p].folders += folders;
        }
        t
    }

    /// Ten rows, node numbers 10 to 19 in order.
    struct Ten;
    impl RowNodes for Ten {
        fn count(&self) -> usize {
            10
        }
        fn node(&self, row: usize) -> usize {
            10 + row
        }
        fn row_of(&self, node: usize) -> Option<usize> {
            (10..20).contains(&node).then(|| node - 10)
        }
    }

    #[test]
    fn a_plain_click_picks_one_row_and_drops_the_others() {
        let mut p = Picks::default();
        p.click(&Ten, 3, false, false);
        p.click(&Ten, 5, true, false);
        assert!(p.is_picked(13) && p.is_picked(15));
        p.click(&Ten, 7, false, false);
        assert_eq!((p.selected, p.marked.len()), (Some(17), 0));
        assert!(p.is_picked(17) && !p.is_picked(13));
    }

    #[test]
    fn ctrl_click_adds_and_takes_away_and_the_first_one_picks_the_keyboards_row_too() {
        let mut p = Picks::default();
        p.click(&Ten, 2, false, false);
        p.click(&Ten, 6, true, false);
        assert_eq!(p.marked.iter().copied().collect::<Vec<_>>(), [12, 16]);
        assert_eq!(p.selected, Some(16));
        p.click(&Ten, 8, true, false);
        // taking one out leaves the keyboard on a row still picked
        p.click(&Ten, 8, true, false);
        assert_eq!(p.marked.iter().copied().collect::<Vec<_>>(), [12, 16]);
        assert_eq!(p.selected, Some(16));
        p.click(&Ten, 6, true, false);
        assert_eq!(p.marked.iter().copied().collect::<Vec<_>>(), [12]);
        assert_eq!(p.selected, Some(12));
        p.click(&Ten, 2, true, false);
        assert!(p.marked.is_empty() && p.selected.is_none());
    }

    #[test]
    fn shift_click_picks_the_run_from_the_keyboards_row_either_way() {
        let mut p = Picks::default();
        p.click(&Ten, 6, false, false);
        p.click(&Ten, 3, false, true);
        assert_eq!(p.marked.iter().copied().collect::<Vec<_>>(), [13, 14, 15, 16]);
        assert_eq!(p.selected, Some(16));
        p.click(&Ten, 8, false, true);
        assert_eq!(p.marked.iter().copied().collect::<Vec<_>>(), [16, 17, 18]);
        // with no keyboard row the click's own row starts the run
        let mut q = Picks::default();
        q.click(&Ten, 4, false, true);
        assert_eq!((q.selected, q.marked.len()), (Some(14), 1));
    }

    #[test]
    fn the_keyboard_moves_the_picks_with_shift_and_drops_them_without() {
        let mut p = Picks::default();
        p.click(&Ten, 4, false, false);
        p.step(&Ten, 4, 5, true, false);
        p.step(&Ten, 5, 6, true, false);
        assert_eq!(p.marked.iter().copied().collect::<Vec<_>>(), [14, 15, 16]);
        assert_eq!(p.selected, Some(16));
        p.step(&Ten, 6, 7, false, false);
        assert!(p.marked.is_empty());
        assert_eq!(p.selected, Some(17));
        // a move that stays on its row keeps the picks
        p.click(&Ten, 2, true, false);
        p.step(&Ten, 2, 2, false, true);
        assert!(!p.marked.is_empty());
    }

    #[test]
    fn select_all_picks_every_row_and_escape_drops_the_picks_but_not_the_keyboards_row() {
        let mut p = Picks::default();
        p.select_all(&Ten);
        assert_eq!(p.marked.len(), 10);
        assert_eq!(p.selected, Some(10));
        assert!(p.drop_marks());
        assert!(!p.drop_marks());
        assert_eq!(p.selected, Some(10));
    }

    #[test]
    fn the_row_menu_acts_on_the_picks_when_the_row_is_one_of_them_else_on_it_alone() {
        let mut p = Picks::default();
        p.click(&Ten, 1, false, false);
        p.click(&Ten, 3, true, false);
        p.menu_on(11);
        assert_eq!(p.marked.len(), 2);
        p.menu_on(15);
        assert!(p.marked.is_empty());
        assert_eq!(p.selected, Some(15));
    }

    /// All of a small tree's rows in node order, for the picks' tests.
    struct All(usize);
    impl RowNodes for All {
        fn count(&self) -> usize {
            self.0
        }
        fn node(&self, row: usize) -> usize {
            row + 1
        }
        fn row_of(&self, node: usize) -> Option<usize> {
            (node >= 1 && node <= self.0).then(|| node - 1)
        }
    }

    /// 1 docs/, 2 docs/a.txt, 3 docs/b.txt, 4 c.txt
    fn docs() -> Tree {
        tree_of(&[("docs", 0, 0, true), ("a.txt", 1, 10, false), ("b.txt", 1, 20, false), ("c.txt", 0, 5, false)])
    }

    #[test]
    fn what_a_command_acts_on_counts_a_folder_and_what_is_inside_it_once() {
        let t = docs();
        let rows = All(4);
        let mut p = Picks::default();
        p.mark(1);
        p.mark(2);
        p.mark(4);
        p.select(Some(4));
        assert_eq!(p.targets(&t), [1, 4]);
        assert!(p.footer(&t).starts_with("2 picked"), "{}", p.footer(&t));
        // a lone keyboard row is what a command acts on
        let q = Picks { selected: Some(3), ..Picks::default() };
        assert_eq!(q.targets(&t), [3]);
        assert!(q.footer(&t).contains("b.txt"));
        // the root is never a target
        let r = Picks { selected: Some(ROOT), ..Picks::default() };
        assert!(r.targets(&t).is_empty());
        // ...but it is the primary row and a picked one: the three sets are not the same set
        assert_eq!((r.primary(), r.picked(&rows).len()), (Some(ROOT), 0), "the root is not a row of this list");
        let both = Picks { selected: Some(2), marked: [1, 2, 4].into_iter().collect(), ..Picks::default() };
        assert_eq!(both.primary(), Some(2), "the primary row is the keyboard's, whichever the top-most are");
        assert_eq!(both.picked(&rows), [1, 2, 4], "every pick, the file inside the picked folder included");
        assert_eq!(both.top(&t).nodes, [1, 4], "the top-most leave it out");
        assert_eq!(both.top(&t).size, 35);
    }

    #[test]
    fn the_top_most_set_and_its_size_are_kept_until_the_picks_change() {
        let t = docs();
        let rows = All(4);
        let mut p = Picks::default();
        p.select_all(&rows);
        let (a, b) = (p.top(&t), p.top(&t));
        assert!(Rc::ptr_eq(&a, &b), "asked again without a change: the same answer, not worked out again");
        assert_eq!((a.nodes.as_slice(), a.size), ([1, 4].as_slice(), 35));
        // every kind of change makes it stale
        p.click(&rows, 3, false, false);
        let c = p.top(&t);
        assert!(!Rc::ptr_eq(&a, &c) && c.nodes == [4]);
        p.menu_on(1);
        assert_eq!(p.top(&t).nodes, [1]);
        p.mark(4);
        assert_eq!(p.top(&t).nodes, [4], "with a mark, the keyboard's row alone is not a pick");
        p.clear_marks();
        assert_eq!(p.top(&t).nodes, [1]);
        p.retain_marks(|_| true);
        p.select(Some(3));
        assert_eq!(p.top(&t).nodes, [3]);
        assert_eq!(p.clone().top(&t).nodes, [3], "a copy of the picks answers the same");
    }

    #[test]
    fn two_hundred_thousand_picked_files_have_no_folder_above_them_to_check() {
        // all the files of one folder picked: no folder is picked, so none of their parents is read
        let mut items = vec![("d", 0usize, 0u64, true)];
        items.extend((0..200_000u64).map(|i| ("f", 1usize, i % 100, false)));
        let t = tree_of(&items);
        let marked: BTreeSet<usize> = (2..=items.len()).collect();
        let top = topmost(&t, &marked, None);
        assert_eq!(top.nodes.len(), 200_000);
        assert_eq!(top.size, t.nodes[1].size);
        // with the folder picked as well, it covers them all
        let mut with_folder = marked.clone();
        with_folder.insert(1);
        assert_eq!(topmost(&t, &with_folder, None).nodes, [1]);
    }

    #[test]
    fn the_percent_cell_says_one_decimal_and_fills_its_share() {
        assert_eq!(percent_text(42.0), "42.0 %");
        assert_eq!(percent_text(7.25), "7.2 %");
        assert_eq!(percent_text(100.0), "100.0 %");
        assert_eq!(percent_text(f64::NAN), "0.0 %");
        assert_eq!(percent_fraction(25.0), 0.25);
        assert_eq!(percent_fraction(180.0), 1.0);
        assert_eq!(percent_fraction(-4.0), 0.0);
        assert_eq!(percent_fraction(f64::INFINITY), 0.0);
        // a folder's share is its size of its parent's, the root's is the whole
        let t = tree_of(&[("a", 0, 300, false), ("b", 0, 100, false)]);
        assert_eq!(percent_text(t.percent_of_parent(1)), "75.0 %");
        assert_eq!(percent_text(t.percent_of_parent(2)), "25.0 %");
        assert_eq!(percent_text(t.percent_of_parent(ROOT)), "100.0 %");
    }

    #[test]
    fn keys_become_virtual_key_codes() {
        assert_eq!(vk(&KeyName::Char('a')), Some(65));
        assert_eq!(vk(&KeyName::Char('7')), Some(55));
        assert_eq!(vk(&KeyName::Down), Some(40));
        assert_eq!(vk(&KeyName::PageUp), Some(33));
        assert_eq!(vk(&KeyName::Char('*')), None);
    }

    #[test]
    fn the_types_pane_leaves_columns_out_as_it_narrows_and_sorts_like_the_winui_header() {
        let t = tree_of(&[("a.txt", 0, 10, false), ("b.bin", 0, 300, false), ("c.bin", 0, 100, false)]);
        let scan = Scan::from_tree(t);
        let mut types = Types::new(Some(&scan));
        assert_eq!(types.rows[0].ext, "bin");
        // 500 wide: no Allocated; 430 wide: no File Type either
        types.fit(500.0);
        assert_eq!(types.columns(), 6);
        types.fit(430.0);
        assert_eq!(types.columns(), 5);
        types.fit(800.0);
        assert_eq!(types.columns(), 7);
        // extension A to Z on the first click on its title, then back
        types.sort = logic::next_sort(1, EXTS[1].key(), types.sort);
        types.sorted();
        assert_eq!(types.rows.iter().map(|r| r.ext.as_str()).collect::<Vec<_>>(), ["bin", "txt"]);
        types.sort = logic::next_sort(1, EXTS[1].key(), types.sort);
        types.sorted();
        assert_eq!(types.rows.iter().map(|r| r.ext.as_str()).collect::<Vec<_>>(), ["txt", "bin"]);
    }
}
