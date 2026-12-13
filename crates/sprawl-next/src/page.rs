//! The window as plain state, one layout function and one drawing function: the title row, the
//! menu bar, the header cards (`header.rs`), the tab row with the filter box, the pane with the
//! tab's body (`tabs.rs`; the Search page is drawn here), the footer, and the popups over them
//! (the row menu is `rowmenu.rs`'s). Nothing here knows the window host, so the same drawing
//! serves the window and the `--screenshot` run's bitmap.
//!
//! The caller (the host application in `main.rs`) owns the events: it asks [`lay`] where things
//! are and changes the [`Page`]; [`Page::paint`] draws it. Painting changes only what the
//! toolkit's models keep from a drawing: the field's scroll, the menu bar's and the tabs'
//! rectangles, and an open menu's place.
//!
//! Deliberately not here: the map and the other tabs' pages (the port's later steps), and every
//! command that deletes, renames or moves a file.

use crate::theme_style::{self, DrawTheme};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use mdshared_ui::anim::{Animator, Id};
use crate::theme_style::check::{self, Tick};
use mdshared_ui::chrome::{self, WinButton};
use crate::theme_style::button::{self, Kind};
use mdshared_ui::controls::checkbox::State as TickState;
use mdshared_ui::controls::chip::{self, Chip};
use crate::theme_style::field::{self, FramedField};
use mdshared_ui::controls::ChoiceLook;
use mdshared_ui::gfx::{Face, Painter, Rect, Rgb};
use mdshared_ui::glyph;
use mdshared_ui::menu::{Glass, Menu};
use mdshared_ui::menu_strip::{self, MenuStrip};
use mdshared_ui::press::Armed;
use mdshared_ui::rows::{Nav, Rows};
use mdshared_ui::scroll;
use mdshared_ui::segments::{self, Segment, UnderlineState};
use mdshared_ui::table::{self, Align, Column, ColumnChoice, HeaderHit, HeaderStyle, RowState, Sort, SortMark, Table};
use mdshared_ui::textfield::FieldInput;
use mdshared_ui::theme::Palette;
use sprawl_core::{Tree, ROOT};
use sprawl_shell::format::{fmt_time, plural, thousands};
use sprawl_shell::search_query::{self, CHIPS};
use sprawl_shell::settings::Settings;

use crate::find::{By, Hits, Place};
use crate::header::{self, Header};
use sprawl_shell::theme_options::Picks;
use crate::look::{self, Ink};
use crate::menus::{self, Cmd, Ticks, COL_ALLOC, COL_FOLDER, COL_MODIFIED, COL_NAME, COL_SIZE, COL_TICK};
use crate::rowmenu::{RowMenu, Surface};
use crate::search_ui::{self, SearchUi};
use sprawl_shell::search_places::{self, Places};
use sprawl_shell::search_reads;
use crate::tabs::{self, Frame, Slot};

/// The window's title before a scan is on screen, as the WinUI front end's.
pub const TITLE: &str = "Sprawl";
/// The window's first size and its least, logical px (the port mockup's window).
pub const SIZE: (f32, f32) = (1360.0, 860.0);
pub const MIN_SIZE: (f32, f32) = (900.0, 560.0);

/// The visible tabs, in the WinUI front end's order.
pub const TABS: [&str; 5] = ["Tree View", "File View", "Advisor", "Cleaners", "Search"];
pub const SEARCH_TAB: usize = 4;
/// Tree View's and File View's tabs.
pub const TREE_TAB: usize = 0;
pub const FILES_TAB: usize = 1;
pub const ADVISOR_TAB: usize = 2;
/// About is entered through Help and has no tab button.
pub const ABOUT_TAB: usize = TABS.len();
/// The Cleaners tab, in `TABS`.
pub const CLEANERS_TAB: usize = 3;
/// A result row's height, logical px.
pub const ROW_H: f32 = 28.0;
/// The height of the controls in the search row.
const CTL_H: f32 = field::HEIGHT;
/// The room a chip's arrow takes at its right end.
const CHIP_ARROW: f32 = 18.0;
/// The widest a chip is (its text is cut to fit).
pub const CHIP_MAX: f32 = 300.0;
/// The help list's line height and a suggestion's.
pub const HELP_ROW: f32 = 25.0;
const SUGGEST_ROW: f32 = 24.0;
/// The "Search in" button's width.
const SCOPE_W: f32 = 200.0;
/// The filter box's width at the tab row's right end, and its placeholder, the WinUI front end's.
const FILTER_W: f32 = 340.0;
const FILTER_HINT: &str = "Filter: *.mp4;  node_modules;  *\\cache\\*";
/// The strip under the results (1.0.16's SearchMore): a line's height, the least the strip
/// takes, and the room above and below its lines.
const STRIP_LINE: f32 = 20.0;
const STRIP_LEAST: f32 = 32.0;
const STRIP_PAD: (f32, f32) = (4.0, 6.0);

struct StripLine {
    text: String,
    warning: bool,
    button: Option<(&'static str, String)>,
}

impl StripLine {
    fn text(text: String) -> Self {
        Self { text, warning: false, button: None }
    }
}

/// The footer's line before anything else is said there.
const FOOT_TIP: &str = "Tip: press F1 for the shortcuts, or right-click a row for its menu.";
/// The settings key of the results table's columns: widths, sort, order and the hidden ones,
/// as the toolkit's table writes them. Visibility also uses `searchColsHidden`.
pub const TABLE_KEY: &str = "nextSearchColumns";

const SEARCH_COLUMNS: [(u32, usize); 4] = [(COL_SIZE, 1), (COL_ALLOC, 2), (COL_MODIFIED, 3), (COL_FOLDER, 4)];

fn apply_search_columns(table: &mut Table, value: &str) {
    let hidden = sprawl_shell::search_logic::hidden_from(value);
    for (id, bit) in SEARCH_COLUMNS {
        if let Some(index) = table.index_of(id) { table.set_shown(index, hidden & (1 << bit) == 0); }
    }
    if table.sort().is_some_and(|sort| table.index_of(sort.column).is_some_and(|index| !table.is_shown(index))) {
        table.set_sort(Some(Sort { column: COL_NAME, descending: false }));
    }
}

pub fn search_columns_hidden(table: &Table) -> String {
    let mut hidden = 0;
    for (id, bit) in SEARCH_COLUMNS {
        if table.index_of(id).is_some_and(|index| !table.is_shown(index)) { hidden |= 1 << bit; }
    }
    sprawl_shell::search_logic::hidden_to(hidden)
}

/// Sprawl's icons, as code points of Windows' icon font (the WinUI front end's own).
pub mod icon {
    pub const SEARCH: char = '\u{E721}';
    pub const RECENT: char = '\u{E81C}';
    pub const MAP: char = '\u{E80A}';
    pub const FILE: char = '\u{E7C3}';
    pub const FOLDER: char = '\u{E8B7}';
    pub const DELETE: char = '\u{E74D}';
}

/// The menus' look, mdplay's (the owner's music player on the same toolkit, its `Look::menu_look`
/// with its default look): the toolkit's rounded menu with 6 px corners, 26 px rows, the soft
/// shadow at 0.6, 11 px for a separator, 13 px labels, a 4 px highlight corner and one column
/// for ticks and icons. Sprawl's own on top: the fill is the toolkit's glass, the window under
/// the menu blurred and tinted with the menu's colour (opaque under a contrast theme).
pub fn menu_look() -> mdshared_ui::menu::Look {
    let mut look = mdshared_ui::menu::Look::ROUNDED;
    look.radius = 6.0;
    look.row = 26.0;
    look.shadow_strength = 0.6;
    look.hover_radius = 4.0;
    look.soft_shadow = true;
    look.separator = 11.0;
    look.text = 13.0;
    look.one_lead = true;
    look.glass = Some(GLASS);
    crate::theme_style::Style::current().popup(look)
}

/// The menus' glass, the toolkit's own.
const GLASS: Glass = Glass::DEFAULT;
/// How far round a menu its blurred copy reads the frame: three of the blur's radii (the
/// toolkit's docs/features/menu-frosted.md). A frame that takes a new copy must have drawn
/// the page that far round the menu.
pub const GLASS_REACH: f32 = 3.0 * GLASS.radius;

/// The menus' palette, as mdplay makes its own: the window's, with the highlight a veil of
/// the scheme's ink over the popup (a tenth of white on dark, 6.5 % of black on light).
pub fn menu_pal(pal: &Palette) -> Palette {
    let (veil, alpha) = if pal.dark { ([255, 255, 255], 0.10) } else { ([0, 0, 0], 0.065) };
    Palette { hover: mdshared_ui::gfx::mix(pal.popup, veil, alpha), ..*pal }
}

/// Which part has the keyboard.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    Field,
    Rows,
    /// The filter box at the tab row's right.
    Filter,
}

/// What the pointer is over, of the things that light up or take a press.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hover {
    Caption(WinButton),
    Tab(usize),
    Header(HeaderHit),
    Row(usize),
    Clear,
    /// The header's drive picker, its Scan (or Stop) button, and "scan this again".
    Drive,
    Scan,
    Rescan,
    Coverage,
    Welcome(crate::welcome::Action),
    /// The filter box's clear button.
    FilterClear,
    /// Search's filter chips (by their place in [`CHIPS`]), the Filter chip, the "?" and the saved
    /// searches' buttons, "Use as filter", Map, Delete, the "Search in" button, one of the help
    /// list's examples and one of the suggestions under the box.
    Chip(usize),
    FilterChip,
    Help,
    Recent,
    UseFilter,
    MapBtn,
    DeleteBtn,
    Scope,
    Example(usize),
    Suggest(usize),
    /// The Refresh or Try again button of the strip's line `.0` under the results.
    StripButton(usize),
    /// The activity pill, and row `.0` of its list.
    Activity,
    ActivityRow(usize),
}

/// Where everything is, logical px, for a window `w` by `h`.
pub struct Lay {
    pub title: Rect,
    pub menu: Rect,
    /// The header cards' row (no height while Options > Show > Header is off).
    pub cards: Rect,
    pub tabs: Rect,
    /// The filter box, at the tab row's right end.
    pub filter: Rect,
    pub pane: Rect,
    pub field: Rect,
    pub help: Rect,
    pub recent: Rect,
    /// The room for the count line, between the saved searches' button and the buttons.
    pub count: Rect,
    pub use_filter: Rect,
    /// The Search page's Map button.
    pub map_button: Rect,
    pub delete: Rect,
    pub chips: Rect,
    /// The "Search in" button, at the chips' right end.
    pub scope: Rect,
    pub hint: Rect,
    pub header: Rect,
    pub rows: Rect,
    pub note: Rect,
    pub foot: Rect,
    /// The map's bar under the pane (no height when the tab has no map), and the map's box under
    /// it, its line included (no height when Options > Show > Map is off).
    pub map_bar: Rect,
    pub map: Rect,
}

/// What of the map a tab shows under its pane.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MapRoom {
    /// No map or map bar.
    None,
    /// The map's bar alone (Options > Show > Map off).
    Bar,
    /// The bar and the map.
    Map,
}

/// Where everything is for a window `w` by `h`, with the header cards shown or not and the map
/// as `room` says: the pane and the map share the room under the tabs as 1.0.16's rows do
/// (1.5 to 1.25), with the map's bar between them.
#[cfg(test)]
pub fn lay(w: f32, h: f32, show_header: bool, room: MapRoom) -> Lay {
    lay_strip(w, h, show_header, room, STRIP_LEAST, false, false)
}

fn lay_strip(w: f32, h: f32, show_header: bool, room: MapRoom, strip_h: f32, compact_map: bool, hides_footer: bool) -> Lay {
    let title = Rect::new(0.0, 0.0, w, chrome::TITLE_H);
    let menu = Rect::new(0.0, title.bottom(), w, menu_strip::HEIGHT);
    let cards = Rect::new(0.0, menu.bottom(), w, if show_header { header::ROW_H } else { 0.0 });
    let tabs = Rect::new(0.0, cards.bottom(), w, segments::UNDERLINE_H);
    let filter = Rect::new((w - 20.0 - FILTER_W).max(0.0), tabs.cy() - field::HEIGHT / 2.0, FILTER_W, field::HEIGHT);
    let foot = if hides_footer { Rect::new(0.0, h, w, 0.0) } else { Rect::new(0.0, h - 30.0, w, 30.0) };
    let top = tabs.bottom() + 2.0;
    let bottom = if hides_footer { h - 10.0 } else { foot.y - 4.0 };
    let all = (bottom - top).max(0.0);
    let (pane_h, map_h) = match room {
        MapRoom::None => (all, 0.0),
        MapRoom::Bar => ((all - crate::map::BAR_H).max(0.0), 0.0),
        MapRoom::Map => {
            let rest = (all + 2.0 - crate::map::BAR_H).max(0.0);
            let share = sprawl_shell::commands_logic::map_share(compact_map, h as f64) as f32;
            let pane_h = (rest * 1.5 / (1.5 + share)).round();
            (pane_h, rest - pane_h)
        }
    };
    let pane = Rect::new(20.0, top, (w - 40.0).max(0.0), pane_h);
    let map_bar = if room == MapRoom::None { Rect::new(20.0, pane.bottom(), (w - 40.0).max(0.0), 0.0) } else { Rect::new(20.0, pane.bottom(), (w - 40.0).max(0.0), crate::map::BAR_H) };
    let map = Rect::new(20.0, map_bar.bottom(), (w - 40.0).max(0.0), map_h);
    // the WinUI front end's Search row: the box takes what the buttons leave, then "?" and the
    // saved searches, the count line, and Use as filter, Map and Delete at the right end
    let x = pane.x + 9.0;
    let top_y = pane.y + 11.0;
    let delete = Rect::new(pane.right() - 9.0 - 80.0, top_y, 80.0, CTL_H);
    let map_button = Rect::new(delete.x - 8.0 - 70.0, top_y, 70.0, CTL_H);
    let use_filter = Rect::new(map_button.x - 8.0 - 100.0, top_y, 100.0, CTL_H);
    let count_w = 190.0;
    let recent = Rect::new(use_filter.x - 8.0 - count_w - CTL_H, top_y, CTL_H, CTL_H);
    let help = Rect::new(recent.x - 8.0 - CTL_H, top_y, CTL_H, CTL_H);
    let field = Rect::new(x, top_y, (help.x - 8.0 - x).max(120.0), CTL_H);
    let count = Rect::new(recent.right() + 10.0, top_y, (use_filter.x - 8.0 - recent.right() - 10.0).max(0.0), CTL_H);
    let chips = Rect::new(x, field.bottom() + 8.0, (pane.w - 18.0).max(0.0), chip::HEIGHT);
    let scope = Rect::new(chips.right() - SCOPE_W, chips.y, SCOPE_W, chip::HEIGHT);
    let hint = Rect::new(x, chips.bottom() + 6.0, (pane.w - 18.0).max(0.0), 18.0);
    let header = Rect::new(pane.x + 1.0, hint.bottom() + 8.0, (pane.w - 2.0).max(0.0), table::HEADER_H);
    let strip_h = strip_h.min(pane.bottom() - 1.0 - header.bottom() - 4.0 * ROW_H).max(STRIP_LEAST);
    let note = Rect::new(pane.x + 1.0, pane.bottom() - 1.0 - strip_h, (pane.w - 2.0).max(0.0), strip_h);
    let rows = Rect::new(header.x, header.bottom(), header.w, (note.y - header.bottom()).max(0.0));
    Lay { title, menu, cards, tabs, filter, pane, field, help, recent, count, use_filter, map_button, delete, chips, scope, hint, header, rows, note, foot, map_bar, map }
}

/// The chips' widths, each at most as wide as it wants, to fit `room` with the 6 px between them and
/// `extra` more chips' share (the Filter chip, kept 120 px): the lit ones, which have text of
/// their own, give way first, to no less than 90 px.
pub fn fit_chips(wanted: &[(f32, bool)], room: f32, extra: usize) -> Vec<f32> {
    let gaps = 6.0 * (wanted.len() + extra).saturating_sub(1) as f32 + 126.0 * extra as f32 - if extra > 0 { 6.0 } else { 0.0 };
    let total: f32 = wanted.iter().map(|w| w.0).sum::<f32>() + gaps;
    let mut out: Vec<f32> = wanted.iter().map(|w| w.0).collect();
    let mut over = total - room;
    if over <= 0.0 {
        return out;
    }
    for lit_first in [true, false] {
        for (w, (_, lit)) in out.iter_mut().zip(wanted) {
            if *lit == lit_first && over > 0.0 {
                let give = (*w - 90.0).max(0.0).min(over);
                *w -= give;
                over -= give;
            }
        }
    }
    out
}

/// How many suggestions fit under the box in the window laid out as `l` (at least one): the
/// list shows that many, and the keys reach no further.
pub fn suggest_room(l: &Lay) -> usize {
    (((l.foot.y - l.field.bottom() - 16.0) / SUGGEST_ROW).floor() as usize).max(1)
}

/// The help list, made once.
pub fn help_list() -> &'static [(Vec<&'static str>, &'static str)] {
    static LIST: std::sync::OnceLock<Vec<(Vec<&'static str>, &'static str)>> = std::sync::OnceLock::new();
    LIST.get_or_init(search_query::help)
}

/// A folder's path to fit `room`: whole when it does, else its drive and the last folders that
/// fit after "\...\" (`C:\...\port-search\target`), as the WinUI front end's Folder column.
fn short_folder(p: &mut Painter, folder: &str, room: f32) -> String {
    if p.theme_measure(Face::Ui, 13.0, folder) <= room {
        return folder.to_string();
    }
    let parts: Vec<&str> = folder.split('\\').collect();
    for i in 1..parts.len() {
        let shorter = format!("{}\\...\\{}", parts[0], parts[i..].join("\\"));
        if p.theme_measure(Face::Ui, 13.0, &shorter) <= room {
            return shorter;
        }
    }
    folder.to_string()
}

/// The smallest rectangle holding both; one of no size is left out.
fn join(a: Rect, b: Rect) -> Rect {
    if a.w <= 0.0 || a.h <= 0.0 {
        return b;
    }
    if b.w <= 0.0 || b.h <= 0.0 {
        return a;
    }
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
}

/// The caption button's place: close at the edge, then maximize, then minimize.
pub fn caption(w: f32, b: WinButton) -> Rect {
    let n = match b {
        WinButton::Close => 0,
        WinButton::Max => 1,
        WinButton::Min => 2,
    };
    chrome::win_button_rect(w, n)
}

/// What the frame is drawn for: the window's size and state, or a picture's.
pub struct View {
    pub w: f32,
    pub h: f32,
    /// The window has the keyboard.
    pub active: bool,
    pub maximized: bool,
    /// The field's caret is in its shown half of the blink.
    pub caret_on: bool,
    /// The pointer is on the results' scroll bar, or holds it.
    pub bar_active: bool,
}

#[derive(Default)]
pub(crate) struct ScanVolumes {
    pub single: Option<sprawl_shell::drives::VolumeStamp>,
    pub combined: Vec<sprawl_shell::drives::VolumeStamp>,
}

impl ScanVolumes {
    pub fn as_slice(&self) -> &[sprawl_shell::drives::VolumeStamp] {
        if self.combined.is_empty() { self.single.as_slice() } else { &self.combined }
    }
}

pub struct Page {
    pub dark: bool,
    pub high_contrast: bool,
    pub pal: Palette,
    pub ink: Ink,
    /// The Theme page's choices in use (the settings' `look.<option>` keys): what `pal` and `ink` are made from.
    pub looks: Picks,
    /// Windows' icon font is there: Sprawl's icons are drawn from it, else the toolkit's own.
    pub icon_face: bool,
    pub strip: MenuStrip<Cmd>,
    /// The tab shown, and where each tab was drawn last (the tabs are measured by the painter).
    pub tab: usize,
    navigation: theme_style::Navigation<usize>,
    pub welcome: crate::welcome::Welcome,
    pub tab_rects: Vec<Rect>,
    pub field: FramedField,
    pub input: FieldInput,
    /// The chips, the menus, the help list and the suggestions round the box.
    pub ui: SearchUi,
    pub table: Table,
    /// The header's menu of columns, while it is open.
    pub col_menu: Option<Menu<ColumnChoice>>,
    pub scroll: f32,
    /// What is searched: the scan on screen, the folders given at start, and Search in's places
    /// (`more`), in that order.
    pub places: Vec<Arc<Place>>,
    /// The folders given at start still being read, by name.
    pub reading: Vec<String>,
    /// The folders given at start that could not be read: (name, why).
    pub failed: Vec<(String, String)>,
    /// Search in's places, as 1.0.16 keeps them (shared): the other drives switched on and the
    /// newest saved scans, being read, read or failed.
    pub more: Places,
    /// A `dc:`/`da:` search waits for a file operation to end, and runs again then.
    pub dated_wait: bool,
    /// A date query reached the worker and its answer has yet to arrive.
    pub date_reading: bool,
    /// The strip under the results' height, as last measured (`paint` measures it first).
    strip_h: f32,
    strip_scroll: usize,
    strip_scroll_max: usize,
    pub hits: Hits,
    /// The places' generation: counts every change of [`places`](Self::places) and every reading
    /// of the scan on screen begun (the places are about to change). An answer carries the one it
    /// was searched in, and is taken and acted on only while it is still this one.
    pub place_gen: u64,
    /// A search is running: the rows on screen are the last answer's.
    pub searching: bool,
    /// How many result rows the last paint drew (each row in view is drawn: none is left out).
    pub drawn_rows: usize,
    pub focus: Focus,
    /// The row the keyboard is on.
    pub cursor: Option<usize>,
    /// The result the last left press was on, and the answer it was of: a second press is a
    /// double press only on the same one.
    pub last_press: Option<((u32, u32), u64)>,
    /// The rows ticked, as (place, item).
    pub picks: HashSet<(u32, u32)>,
    pub hover: Option<Hover>,
    /// The left press now held on a caption button or a tab.
    pub armed: Armed<Hover>,
    /// What the last command had to say, shown in the footer until the next one.
    pub said: Option<String>,
    pub(crate) rereads: crate::mutation_reread::Rereads,
    logo: Option<mdshared_text::image::Image>,
    /// The settings as read at start, with this build's own switches kept up to date: the
    /// menus' ticks are made from them.
    pub settings: Settings,
    /// The three header cards, and whether they are shown (Options > Show > Header).
    pub header: Header,
    pub show_header: bool,
    /// "Scan with Sprawl" is in Explorer's menu, as the window last read it (Options ticks it).
    pub explorer_menu: bool,
    /// The filter box at the tab row's right, and its input state (its edit menu, the input
    /// method).
    pub filter: FramedField,
    pub filter_input: FieldInput,
    /// Each tab's body, in the order of [`TABS`].
    pub slots: Vec<Slot>,
    pub scan_cache: Rc<RefCell<crate::views_body::ScanCache>>,
    /// The count pill each tab shows, when its page has one to show (the Advisor's findings,
    /// the Cleaners' cleaners; those pages bring them).
    pub counts: [Option<u64>; 5],
    /// The row menu, while it is open.
    pub row_menu: Option<RowMenu>,
    pub help_card: Option<crate::help::Card>,
    pub(crate) rename: Option<crate::search_rename::Dialog>,
    /// The manual Delete of the scan's rows: its check, question, messages and run
    /// (`deleting.rs`), its card's buttons and its sheet's scroll bar as drawn.
    pub deleting: crate::deleting::Deleting,
    pub delete_card: crate::delete_draw::CardUi,
    pub delete_bar: mdshared_ui::scroll::BarPointer,
    /// What a newer signed release says, while it is offered (Help > Check for Updates, or the
    /// automatic look).
    pub update_bar: Option<crate::update_bar::UpdateBar>,
    pub about_scroll: crate::help::Scroll,
    /// The scan on screen, whole, and the filter box's view of it while a filter is on (its
    /// pattern with it).
    pub tree: Option<Arc<Tree>>,
    pub filtered: Option<(String, Arc<Tree>)>,
    /// When the scan on screen began to be read (for a CSV, when the file was written, if
    /// earlier): a clean-up leaves alone anything newer (the WinUI front end's `scan_began`).
    pub began: Option<std::time::SystemTime>,
    pub(crate) scan_volumes: ScanVolumes,
    /// The scan on screen, by the window's scan generation (0: none yet): a clean-up's rescans
    /// go into the scan they were made for only. A clean-up's edit of it keeps it.
    pub scan_id: u64,
    /// A new scan came while the filter box has text: the views show nothing, and the status
    /// line says it is filtering, until the box's view of the new scan is made. (The whole of
    /// it is never shown under a box that asks for less.)
    pub held: bool,
    /// The filter pattern being made on a thread, if one is: until its view lands, the scan on
    /// screen counts as filtered for what advises on it (the Advisor), though the views keep
    /// what they show meanwhile.
    pub filtering: Option<String>,
    /// The window's title: "[the scan's root]  -  Sprawl", or Sprawl alone.
    pub title: String,
    /// The map under the pane (its bar, the 3D frame and what is drawn over it).
    pub map: crate::map::MapView,
    pub search_map: bool,
    search_lens: Option<Arc<Vec<u8>>>,
    /// The activity pill beside the tabs and its list of what runs now.
    pub activity: crate::activity::Activity,
    /// The page's draw revision: counts the changes [`under_stamp`](Self::under_stamp) does not
    /// read itself (which results are ticked, a box's caret, selection and input method, a
    /// switch or unit changed), bumped by [`touch`](Self::touch).
    rev: u64,
}

fn listed_for_mutation(hits: &Hits, mut rows: impl Iterator<Item = (u32, u32)> + Clone) -> bool {
    let mut selected = rows.clone();
    let Some(first) = selected.next() else { return true };
    if selected.all(|row| row == first) {
        return hits.rows.contains(&first);
    }
    let listed = hits.listed();
    rows.all(|row| listed.contains(&row))
}

impl Page {
    /// The page as it opens. `settings` gives the menus' ticks and the table's saved columns;
    /// `icon_face` says whether Windows' icon font can be drawn (the caller may set the field
    /// later, once it has a painter's fonts to ask). A test's: it reads and writes none of the
    /// user's ([`Policy::SEALED`](crate::cleaners_page::Policy)).
    #[cfg(test)]
    pub fn new(dark: bool, high_contrast: bool, settings: &Settings, icon_face: bool) -> Page {
        Page::with_policy(dark, high_contrast, settings, icon_face, crate::cleaners_page::Policy::SEALED)
    }

    /// The page as it opens for a run with `policy`: what it lets the Cleaners page read and
    /// write (a window opened to be used is [`Policy::LIVE`](crate::cleaners_page::Policy);
    /// [`Page::new`] reads and writes none of the user's).
    pub fn with_policy(dark: bool, high_contrast: bool, settings: &Settings, icon_face: bool, policy: crate::cleaners_page::Policy) -> Page {
        // The box keeps its icon's room and draws no icon of its own (an empty path): the
        // search icon is drawn over that room, from the icon font or the toolkit's drawing.
        let mut field = FramedField::new().with_icon("").with_placeholder("Search files and folders").with_undo();
        field.set_escape_clears(true);
        let mut table = Table::new(vec![
            table::check_column(COL_TICK),
            Column::new(COL_NAME, "Name", 360.0).min(160.0).flex(3.0),
            Column::new(COL_SIZE, "Size", 96.0).min(72.0).align(Align::Right),
            Column::new(COL_ALLOC, "Allocated", 96.0).min(72.0).align(Align::Right),
            Column::new(COL_MODIFIED, "Modified", 140.0).min(110.0),
            Column::new(COL_FOLDER, "Folder", 440.0).min(160.0).flex(2.0),
        ])
        .with_pinned(&[COL_TICK, COL_NAME]);
        table.set_sort(Some(Sort { column: COL_SIZE, descending: true }));
        if let Some(saved) = settings.get(TABLE_KEY) {
            table.apply_setting(saved);
        }
        if let Some(hidden) = settings.get("searchColsHidden") { apply_search_columns(&mut table, hidden); }
        let mut page_settings = settings.clone();
        page_settings.remember("searchColsHidden", search_columns_hidden(&table));
        let logo = mdshared_text::image::decode(include_bytes!("../../../assets/sprawl-256.png"), mdshared_text::image::Limits::new(256, 256 * 256)).ok();
        let ticks = Ticks::from(settings, false);
        let mut strip = MenuStrip::new(vec![menus::file(), menus::options(settings, ticks), menus::help(settings)]).with_menu_look(menu_look()).joined(true);
        // the views' tables and the map share the scans prepared for the tree on screen
        let cache = crate::views_body::ScanCache::shared();
        let mut map = crate::map::MapView::new(cache.clone());
        map.apply_settings(settings);
        strip.set_high_contrast(high_contrast);
        let looks = Picks::from_settings(|k| settings.get(k));
        let (pal, ink) = look::colors_in(&looks, dark, high_contrast);
        let mut page = Page {
            dark,
            high_contrast,
            pal,
            ink,
            looks,
            icon_face,
            strip,
            tab: SEARCH_TAB,
            navigation: theme_style::Navigation::new("main tab content"),
            welcome: crate::welcome::Welcome::default(),
            tab_rects: Vec::new(),
            field,
            input: FieldInput::new().menu_look(menu_look()),
            ui: SearchUi::default(),
            table,
            col_menu: None,
            help_card: None,
            deleting: crate::deleting::Deleting::default(),
            rename: None,
            delete_card: crate::delete_draw::CardUi::default(),
            delete_bar: mdshared_ui::scroll::BarPointer::new(),
            update_bar: None,
            about_scroll: crate::help::Scroll::default(),
            scroll: 0.0,
            places: Vec::new(),
            reading: Vec::new(),
            failed: Vec::new(),
            more: Places::default(),
            dated_wait: false,
            date_reading: false,
            strip_h: STRIP_LEAST,
            strip_scroll: 0,
            strip_scroll_max: 0,
            hits: Hits::default(),
            place_gen: 0,
            searching: false,
            drawn_rows: 0,
            focus: Focus::Field,
            cursor: None,
            last_press: None,
            picks: HashSet::new(),
            hover: None,
            armed: Armed::new(),
            said: None,
            rereads: Default::default(),
            logo,
            settings: page_settings,
            header: Header::new(ticks.auto_scan),
            show_header: ticks.header,
            explorer_menu: false,
            filter: FramedField::new().with_placeholder(FILTER_HINT).with_undo(),
            filter_input: FieldInput::new().menu_look(menu_look()),
            slots: tabs::slots_with(settings, policy, cache.clone()),
            scan_cache: cache,
            counts: [None; 5],
            row_menu: None,
            tree: None,
            filtered: None,
            began: None,
            scan_volumes: ScanVolumes::default(),
            scan_id: 0,
            held: false,
            filtering: None,
            title: TITLE.into(),
            map,
            search_map: false,
            search_lens: None,
            activity: Default::default(),
            rev: 0,
        };
        page.apply_theme_geometry(ROW_H);
        page
    }

    pub fn apply_search_column_visibility(&mut self, hidden: &str) {
        apply_search_columns(&mut self.table, hidden);
    }

    /// Something the drawing shows changed that the stamp does not read itself.
    pub fn touch(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    /// The settings file was read (the window is made while it is, so the page opens with
    /// none): the table's saved columns and the menus' ticks are taken from it.
    pub fn apply_settings(&mut self, settings: &Settings) {
        if let Some(saved) = settings.get(TABLE_KEY) {
            self.table.apply_setting(saved);
        }
        if let Some(hidden) = settings.get("searchColsHidden") { apply_search_columns(&mut self.table, hidden); }
        let ticks = Ticks::from(settings, self.explorer_menu);
        self.show_header = ticks.header;
        self.header.auto_scan = ticks.auto_scan;
        self.settings = settings.clone();
        self.settings.remember("searchColsHidden", search_columns_hidden(&self.table));
        self.set_looks(Picks::from_settings(|k| settings.get(k)));
        crate::listing::set_units(settings.get("units").unwrap_or("uDyn"));
        crate::listing::set_types_shown(ticks.types);
        self.map.apply_settings(settings);
        for slot in &mut self.slots {
            if let Some(body) = slot.body() {
                body.apply_settings(settings);
            }
        }
        self.strip.set_menu(1, menus::options(settings, ticks));
        self.strip.set_menu(2, menus::help(settings));
        self.touch();
    }

    /// A Settings Save wrote the settings file's keys `keys`: `settings` is the window's copy
    /// with their new values, and only what they change is applied. What no key of theirs
    /// touches stays as it is on screen: the results table's columns and the views' columns and
    /// sorts (applied again, Tree View would sort its rows again), whatever the window's copy
    /// holds of them.
    pub fn apply_saved(&mut self, settings: &Settings, keys: &[&str]) {
        let has = |k: &str| keys.contains(&k);
        if has(TABLE_KEY) {
            if let Some(saved) = settings.get(TABLE_KEY) {
                self.table.apply_setting(saved);
            }
        }
        if has("searchColsHidden") { apply_search_columns(&mut self.table, settings.get("searchColsHidden").unwrap_or("")); }
        let ticks = Ticks::from(settings, self.explorer_menu);
        if has("oHeader") {
            self.show_header = ticks.header;
        }
        if has("oAuto") {
            self.header.auto_scan = ticks.auto_scan;
        }
        if has("oTypes") {
            crate::listing::set_types_shown(ticks.types);
        }
        if has("units") {
            crate::listing::set_units(settings.get("units").unwrap_or("uDyn"));
        }
        self.settings = settings.clone();
        if keys.iter().any(|k| k.starts_with("look.")) {
            self.set_looks(Picks::from_settings(|k| settings.get(k)));
        }
        if has(crate::tree_view::COLUMNS_KEY) || has(crate::file_view::COLUMNS_KEY) {
            for slot in &mut self.slots {
                if let Some(body) = slot.body() {
                    body.apply_settings(settings);
                }
            }
        } else if has("uninstaller") {
            if let Some(body) = self.slots.get_mut(ADVISOR_TAB).and_then(|s| s.body()) {
                body.apply_settings(settings);
            }
        }
        // the Cleaners page's own: privacy cleaners shown (its folders are read again), the
        // usual ticks put back, the Recycle Bin for the user's own files
        if has(sprawl_advisor::privacy::SETTING) || has(crate::cleaners_page::USUAL_TICKS_KEY) || has("recycleOwn")
            || has(crate::community_downloads::SETTING) || has("offline") || has(sprawl_advisor::tuning::COMMUNITY_DAYS.key) {
            if let Some(body) = self.slots.get_mut(CLEANERS_TAB).and_then(|s| s.body()) {
                body.apply_settings(settings);
            }
        }
        self.strip.set_menu(1, menus::options(settings, ticks));
        self.strip.set_menu(2, menus::help(settings));
        self.touch();
    }

    /// Options > Show > Header or File Types, or Scan as Soon as a Drive Is Picked, changed: the
    /// setting is kept and the Options menu ticks it.
    pub fn set_switch(&mut self, key: &str, on: bool) {
        match key {
            "oHeader" => self.show_header = on,
            "oAuto" => self.header.auto_scan = on,
            "oTypes" => crate::listing::set_types_shown(on),
            _ => return,
        }
        // the page's copy is read for the menus' ticks; the file is written by the window's
        // settings writer, so nothing is staged here
        self.settings.remember(key, if on { "1" } else { "0" });
        self.options_menu();
        self.touch();
    }

    /// Options > Show > Map or one of Options > Map's settings changed (`key`, its new
    /// value): kept in the page's copy, which the Options menu ticks from.
    pub fn set_map_switch(&mut self, key: &str, value: &str) {
        self.settings.remember(key, value);
        self.options_menu();
        self.touch();
    }

    /// Options > Sizes in: the unit is kept (`uDyn`, `uB`, `uKB`, `uMB`, `uGB`, `uTB`) and ticked.
    pub fn set_units(&mut self, name: &'static str) {
        crate::listing::set_units(name);
        self.settings.remember("units", name);
        self.options_menu();
        self.touch();
    }

    /// Help > Check for Updates Automatically was turned over: the setting is kept in the
    /// page's copy and the Help menu ticks it.
    pub fn set_updates_switch(&mut self, on: bool) {
        self.settings.remember("oUpdates", if on { "1" } else { "0" });
        self.strip.set_menu(2, menus::help(&self.settings));
        self.touch();
    }

    /// Whether "Scan with Sprawl" is in Explorer's menu, as just read: Options ticks it.
    pub fn set_explorer_menu(&mut self, on: bool) {
        self.explorer_menu = on;
        self.options_menu();
        self.touch();
    }

    fn options_menu(&mut self) {
        let ticks = Ticks { header: self.show_header, auto_scan: self.header.auto_scan, types: self.settings.bool("oTypes").unwrap_or(true), explorer: self.explorer_menu };
        self.strip.set_menu(1, menus::options(&self.settings, ticks));
    }

    /// Where everything is now, for a window `w` by `h`.
    pub fn lay(&self, w: f32, h: f32) -> Lay {
        let compact_map = self.on_search() || self.tab == CLEANERS_TAB;
        let hides_footer = self.slots.get(self.tab).is_some_and(|s| s.hides_footer());
        lay_strip(w, h, self.show_header, self.map_room(), self.strip_h, compact_map, hides_footer)
    }

    /// The filter box has the keyboard; a focused Welcome card lets go of it, whichever way the
    /// box was reached (its menu command, a click, the shortcut).
    pub fn focus_filter_box(&mut self) {
        self.focus = Focus::Filter;
        self.welcome.focused = None;
    }

    pub fn welcome_shown(&self) -> bool {
        matches!(self.tab, TREE_TAB | FILES_TAB) && self.tree.is_none() && self.header.job.is_none()
    }

    /// The Map button requests the Search map. Options > Show > Map still controls its tiles.
    pub fn map_room(&self) -> MapRoom {
        let views = matches!(self.tab, TREE_TAB | FILES_TAB | ABOUT_TAB) || self.cleaners_map_lens().is_some();
        let search = self.on_search();
        if !sprawl_shell::commands_logic::map_room(!views && !search, search, self.search_map, ||
            views && self.tree.is_none() && self.header.job.is_none())
        {
            return MapRoom::None;
        }
        if self.map.shown {
            MapRoom::Map
        } else {
            MapRoom::Bar
        }
    }

    pub(crate) fn cleaners_map_lens(&self) -> Option<Arc<Vec<u8>>> {
        if self.tab != CLEANERS_TAB || self.header.job.is_some() || self.filter_on() {
            return None;
        }
        self.slots.get(CLEANERS_TAB)?.body_ref()?.part_map_lens(self.shown_tree()?)
    }

    /// The tree on screen was replaced (a new scan, a filter on or off): every built body is told,
    /// and a row menu open on rows closes: a view's rows are of the old tree, and Search's results
    /// of the places the old tree was one of.
    pub fn tree_changed(&mut self) {
        self.publish_tree(false);
    }

    pub(crate) fn publish_tree(&mut self, patched: bool) {
        self.row_menu = None;
        self.search_lens = None;
        let shown = self.shown_tree().cloned();
        self.map.tree_changed(shown.as_ref(), self.header.job.is_some());
        self.map.filter = self.filtered.as_ref().map(|(filter, _)| filter.clone()).unwrap_or_default();
        for slot in &mut self.slots {
            if let Some(body) = slot.body() {
                if patched {
                    body.tree_patched(shown.as_ref());
                } else {
                    body.tree_changed(shown.as_ref());
                }
            }
        }
    }

    /// A filter is on: its view is on screen, a new scan waits for it, or it is being made.
    pub fn filter_on(&self) -> bool {
        self.held || self.filtered.is_some() || self.filtering.is_some()
    }

    /// The scan on screen as the views show it: the filter's view while a filter is on, and
    /// nothing while a new scan waits for the filter box's view of it ([`held`](Self::held)).
    pub fn shown_tree(&self) -> Option<&Arc<Tree>> {
        if self.held {
            return None;
        }
        self.filtered.as_ref().map(|(_, t)| t).or(self.tree.as_ref())
    }

    /// Light or dark, or the contrast theme, changed: the colours are made again.
    pub fn set_theme(&mut self, dark: bool, high_contrast: bool) {
        self.dark = dark;
        self.high_contrast = high_contrast;
        (self.pal, self.ink) = look::colors_in(&self.looks, dark, high_contrast);
        self.strip.set_high_contrast(high_contrast);
    }

    /// Windows' accent palette changed: the colours are made again.
    pub fn refresh_colors(&mut self) {
        (self.pal, self.ink) = look::colors_in(&self.looks, self.dark, self.high_contrast);
    }

    pub fn theme_style(&self) -> crate::theme_style::Style {
        crate::theme_style::Style::from_picks(&self.looks, self.high_contrast, mdshared_ui::platform::motion_reduced())
    }

    /// Apply a draft, saved Theme or Cancel to both drawing and hit geometry.
    pub fn set_looks(&mut self, looks: Picks) {
        if self.looks != looks {
            let before = self.search_row_height();
            self.looks = looks;
            (self.pal, self.ink) = look::colors_in(&self.looks, self.dark, self.high_contrast);
            self.apply_theme_geometry(before);
        }
    }

    fn apply_theme_geometry(&mut self, previous_search_height: f32) {
        let style = self.theme_style();
        self.scroll *= style.row_height(ROW_H) / previous_search_height;
        let row_height = style.row_height(crate::listing::ROW_H);
        for body in self.slots.iter_mut().filter_map(Slot::body) {
            body.set_table_row_height(row_height);
        }
    }

    /// The Search page is the one shown.
    pub fn on_search(&self) -> bool {
        self.tab == SEARCH_TAB
    }

    /// What the results are sorted by, from the table's header.
    pub fn sort(&self) -> (By, bool) {
        let s = self.table.sort().unwrap_or(Sort { column: COL_SIZE, descending: true });
        let by = match s.column {
            COL_NAME => By::Name,
            COL_ALLOC => By::Allocated,
            COL_MODIFIED => By::Modified,
            COL_FOLDER => By::Folder,
            _ => By::Size,
        };
        (by, s.descending)
    }

    /// Options, Sort by: the column with this id, biggest or newest first for sizes and
    /// dates and A to Z for the rest. False when the table is sorted that way already.
    pub fn sort_by(&mut self, column: u32) -> bool {
        let to = Sort { column, descending: matches!(column, COL_SIZE | COL_ALLOC | COL_MODIFIED) };
        let changed = self.table.sort().map(|s| s.column) != Some(column);
        if changed {
            self.table.set_sort(Some(to));
        }
        changed
    }

    /// Options, Sort by, Reverse Order.
    pub fn sort_reverse(&mut self) {
        let s = self.table.sort().unwrap_or(Sort { column: COL_SIZE, descending: true });
        self.table.set_sort(Some(Sort { descending: !s.descending, ..s }));
    }

    fn search_row_height(&self) -> f32 {
        crate::theme_style::Style::from_picks(&self.looks, self.high_contrast, false).row_height(ROW_H)
    }

    /// The rows' geometry in `area` (the layout's `rows`).
    pub fn rows(&self, area: Rect) -> Rows {
        let mut r = Rows::new(self.search_row_height(), area.h, self.hits.rows.len());
        r.scroll = r.clamp_scroll(self.scroll);
        r
    }

    /// A new answer: the rows change, so the place in the list, the keyboard's row, the ticks
    /// and a row menu open on a result are for the old ones and go. An answer to an older search
    /// is dropped (false).
    pub fn set_hits(&mut self, hits: Hits, newest: u64) -> bool {
        if hits.gen != newest || hits.place_gen != self.place_gen {
            return false;
        }
        if self.row_menu.as_ref().is_some_and(|m| m.target.surface == Surface::Search) {
            self.row_menu = None;
        }
        if let Some(said) = &hits.said {
            self.ui.reads.notes.clone_from(&said.notes);
            self.ui.reads.unread = said.unread;
            self.ui.reads.unknown = said.unknown;
            self.ui.reads.partial = said.partial;
            self.ui.reads.too_many = said.too_many;
            self.ui.reads.decided = said.decided;
        }
        self.hits = hits;
        self.search_lens = self.shown_tree().and_then(|tree| {
            let mut matches = self.hits.rows.iter().filter_map(|&row| self.search_node(row));
            let first = matches.next()?;
            let mut lens = vec![0; tree.nodes.len()];
            for n in std::iter::once(first).chain(matches) {
                lens[n] = sprawl_shell::search_logic::LENS_MATCH;
            }
            Some(Arc::new(lens))
        });
        self.date_reading = false;
        self.dated_wait = false;
        self.last_press = None;
        self.searching = false;
        self.scroll = 0.0;
        self.cursor = None;
        self.clear_picks();
        // the results' rows had the keyboard and are gone: it goes back to the search box. Only
        // then: another tab's rows, or the filter box, keep it
        if self.hits.rows.is_empty() && self.on_search() && self.focus == Focus::Rows {
            self.focus = Focus::Field;
        }
        true
    }

    /// The answer on screen is no longer the one to act on (a newer search, the places about to
    /// change): it stays shown and says "Searching..." while the box has words, and a row menu
    /// open on it closes. Its rows act again only once a new answer is in.
    pub fn invalidate(&mut self) {
        self.date_reading = false;
        self.dated_wait = false;
        self.searching = !self.field.text().trim().is_empty();
        if self.row_menu.as_ref().is_some_and(|m| m.target.surface == Surface::Search) {
            self.row_menu = None;
        }
        self.touch();
    }

    /// The places changed (one added, the scan's replaced or gone), or are about to: an answer
    /// searched in them before is of other places.
    pub fn places_changed(&mut self) {
        self.place_gen += 1;
        self.touch();
    }

    /// Every tick taken off.
    pub fn clear_picks(&mut self) {
        self.picks.clear();
        self.touch();
    }

    /// Ticks row `i`, or takes its tick off.
    pub fn toggle_pick(&mut self, i: usize) {
        if let Some(&row) = self.hits.rows.get(i) {
            if !self.picks.remove(&row) {
                self.picks.insert(row);
            }
            self.touch();
        }
    }

    /// Picks the run of rows from `a` to `b` (either way round), and only it.
    pub fn pick_run(&mut self, a: usize, b: usize) {
        let (lo, hi) = (a.min(b), a.max(b));
        self.picks = self.hits.rows.iter().enumerate().filter(|(i, _)| (lo..=hi).contains(i)).map(|(_, &r)| r).collect();
        self.touch();
    }

    /// The header's tick: every row ticked when not all are, none when all are.
    pub fn toggle_all(&mut self) {
        if self.picks.len() >= self.hits.rows.len() {
            self.picks.clear();
        } else {
            self.picks = self.hits.rows.iter().copied().collect();
        }
        self.touch();
    }

    /// Moves the keyboard's row and scrolls it into view.
    pub fn nav(&mut self, area: Rect, nav: Nav) {
        let mut rows = self.rows(area);
        self.cursor = rows.nav(self.cursor, nav);
        if let Some(c) = self.cursor {
            rows.scroll = rows.reveal(c);
            self.scroll = rows.scroll;
        }
    }

    /// Count the command's rows before resolving paths.
    pub fn target_row_count(&self) -> usize {
        if !self.live() {
            return 0;
        }
        if self.picks.is_empty() {
            usize::from(self.cursor.is_some_and(|i| i < self.hits.rows.len()))
        } else {
            self.picks.len()
        }
    }

    /// The rows a command acts on: the ticked rows in the order on screen, or with none ticked
    /// the keyboard's row; none unless the rows are [`live`](Self::live).
    pub fn target_rows(&self) -> Vec<(u32, u32)> {
        if !self.live() {
            return Vec::new();
        }
        if self.picks.is_empty() {
            self.cursor.and_then(|c| self.hits.rows.get(c)).copied().into_iter().collect()
        } else {
            self.hits.rows.iter().filter(|r| self.picks.contains(r)).copied().collect()
        }
    }

    /// The full paths of `rows` of the answer on screen, each once (two places may hold the same
    /// file), at most `most` of them.
    pub fn paths_of(&self, rows: &[(u32, u32)], most: usize) -> Vec<std::path::PathBuf> {
        let mut seen = HashSet::new();
        rows.iter().filter_map(|&row| self.hits.item(row).map(|(p, id)| p.ix.path_of(id))).filter(|p| seen.insert(p.to_string_lossy().to_lowercase())).take(most).collect()
    }

    /// The row menu's target for results `rows` of the answer on screen: their count (two rows
    /// of one file are two), whether all are of the scan on screen, and the answer they are of.
    /// Their paths are made when a command is chosen and its limit is known.
    pub fn search_target(&self, rows: Vec<(u32, u32)>) -> crate::rowmenu::Target {
        crate::rowmenu::Target {
            surface: Surface::Search,
            paths: Vec::new(),
            picked: rows.len(),
            on_scan: self.rows_on_scan(&rows),
            tile: None,
            search: Some(self.search_selection(rows)),
        }
    }

    pub(crate) fn search_selection(&self, rows: Vec<(u32, u32)>) -> crate::rowmenu::SearchRows {
        let primary = self.cursor.and_then(|i| self.hits.rows.get(i)).copied();
        crate::rowmenu::SearchRows {
            rows, primary, primary_on_scan: primary.is_some_and(|row| self.search_node(row).is_some()),
            gen: self.hits.gen, place_gen: self.place_gen, scan_id: self.scan_id,
        }
    }

    /// A checked mutation can only keep using a selection from this scan and Search answer.
    /// Use the row origins from that answer to check freshness, even for mixed selections.
    pub(crate) fn search_mutation_refusal(&self, selection: &crate::rowmenu::SearchRows) -> Option<&'static str> {
        if let Some(why) = self.search_generation_refusal(selection) {
            return Some(why);
        }
        let mut rows = selection.rows.iter().chain(&self.picks);
        if !listed_for_mutation(&self.hits, rows.clone().copied()) || rows.any(|row| !self.mutation_row_has_item(row)) {
            return Some(sprawl_shell::manual_delete::pick_words(false).1);
        }
        let origins = selection.rows.iter().filter_map(|&row| self.hits.item(row));
        self.rereads.search_refusal(origins.clone().map(|(place, _)| place)).or_else(|| {
            origins.filter(|(place, _)| !place.read_gaps.is_empty()).any(|(place, id)| {
                let path = search_places::norm(&place.ix.path_of(id));
                search_places::overlaps_roots(&path, &place.read_gaps)
            }).then_some("A selected result is in or contains a folder that could not be read. Use Scan This Folder and pick the result again.")
        })
    }

    fn search_generation_refusal(&self, selection: &crate::rowmenu::SearchRows) -> Option<&'static str> {
        (!self.live() || (selection.gen, selection.place_gen, selection.scan_id) != (self.hits.gen, self.place_gen, self.scan_id))
            .then_some("The results changed since that selection was made, so nothing was done.")
    }

    fn mutation_row_listed(&self, row: &(u32, u32)) -> bool {
        self.hits.listed().contains(row) && self.mutation_row_has_item(row)
    }

    fn mutation_row_has_item(&self, row: &(u32, u32)) -> bool {
        self.hits.item(*row).is_some_and(|(place, id)| id != 0 && (id as usize) < place.ix.len())
    }

    /// Confirmation already checked membership and coverage. Same generations preserve those rows and origins.
    pub(crate) fn search_commit_refusal(&self, selection: &crate::rowmenu::SearchRows, places: &[u32]) -> Option<&'static str> {
        if self.search_generation_refusal(selection).is_some() || self.picks.iter().any(|r| !self.mutation_row_listed(r))
            || places.iter().any(|&id| self.hits.places.get(id as usize).is_none()) {
            return Some(crate::search_delete::WORKER_CHANGED);
        }
        self.rereads.search_refusal(places.iter().filter_map(|&id| self.hits.places.get(id as usize).map(Arc::as_ref)))
    }

    /// An index ID identifies a node only when its tree is still on screen.
    pub fn search_node(&self, row: (u32, u32)) -> Option<usize> {
        let (place, id) = self.hits.item(row)?;
        let nodes = place.nodes.as_ref()?;
        if !place.scan || !Arc::ptr_eq(&nodes.tree, self.shown_tree()?) {
            return None;
        }
        Some(*nodes.of.get(id as usize)? as usize)
    }

    pub fn search_map_lens(&self) -> Option<Arc<Vec<u8>>> {
        if self.on_search() && self.search_map && self.header.job.is_none() {
            self.search_lens.clone()
        } else {
            None
        }
    }

    /// The full paths a command acts on ([`target_rows`](Self::target_rows)), at most `most`.
    pub fn target_paths(&self, most: usize) -> Vec<std::path::PathBuf> {
        self.paths_of(&self.target_rows(), most)
    }

    /// The scan's extensions for what `ext:` suggests (the first 60, biggest first).
    pub fn suggest_exts(&self) -> Vec<String> {
        self.places.iter().find(|p| p.scan).map(|p| p.exts.clone()).unwrap_or_default()
    }

    /// The help list's rows, scrolled as it is.
    pub fn help_rows(&self, area: Rect) -> Rows {
        let mut r = Rows::new(HELP_ROW, area.h, self.ui.help_rows);
        r.scroll = r.clamp_scroll(self.ui.help_scroll);
        r
    }

    /// The rows on screen answer what the box holds now and no search is running: only then do
    /// Open, the menus and the commands act on them (the rows stay shown while a newer search runs).
    pub fn actionable(&self) -> bool {
        !self.searching && self.hits.query == self.ui.reads.plain && self.hits.dates == self.ui.reads.dates && self.hits.place_gen == self.place_gen
    }

    /// The results are on screen and are the answer to act on: the one predicate every press,
    /// key and command on them asks (not while the help list hides them, nor while a newer
    /// search or a change of the places is pending).
    pub fn live(&self) -> bool {
        self.on_search() && !self.help_shown() && self.actionable()
    }

    /// The box's words read once for as long as they stay the same: the query, the tip under the
    /// box and the chips they light.
    pub fn parsed(&self) -> Rc<search_ui::Parsed> {
        let (text, reads) = (self.field.text(), &self.ui.reads);
        let mut slot = self.ui.parsed.borrow_mut();
        if let Some(p) = slot.as_ref().filter(|p| p.text == text && p.plain == reads.plain && p.error == reads.error) {
            return p.clone();
        }
        self.ui.fills.set(self.ui.fills.get() + 1);
        let p = Rc::new(search_ui::Parsed {
            text: text.to_string(),
            plain: reads.plain.clone(),
            error: reads.error.clone(),
            query: sprawl_core::query::Query::parse(&reads.plain),
            hint: sprawl_shell::search_logic::search_hint(reads),
            lit: search_query::lit(text),
        });
        *slot = Some(p.clone());
        p
    }

    /// Whether the rows `rows` come from the scan on screen (not a folder read at start or a saved scan).
    pub fn rows_on_scan(&self, rows: &[(u32, u32)]) -> bool {
        !rows.is_empty() && rows.iter().all(|&(k, _)| self.hits.places.get(k as usize).is_some_and(|p| p.scan))
    }

    /// The bytes of the ticked files (a ticked folder's total is not added to its files').
    fn picked_bytes(&self) -> u64 {
        self.picks.iter().filter_map(|&row| self.hits.item(row).map(|(p, id)| if p.ix.is_dir(id) { 0 } else { p.ix.size(id) })).sum()
    }

    /// The line beside the search buttons: what was found, or why nothing can be. The words are
    /// the WinUI front end's (`search_reads::search_count`, which takes its own place model).
    pub fn count_line(&self) -> (String, bool) {
        if self.field.text().trim().is_empty() {
            return (String::new(), false);
        }
        let reads = &self.ui.reads;
        let (_, unclear) = self.parsed().hint;
        if unclear {
            let why = if reads.error.is_none() { "Nothing searched: a word can't be understood (see below the box)" } else { "Nothing searched (see below the box)" };
            return (why.into(), true);
        }
        // pending first: an older answer's error is not this search's
        if self.searching {
            let status = if self.dated_wait {
                search_reads::DATED_WAIT_NOTE
            } else if self.date_reading {
                search_reads::READING_NOTE
            } else {
                "Searching..."
            };
            return (status.into(), false);
        }
        if let Some(e) = &self.hits.error {
            return (e.clone(), true);
        }
        let reading = self.more.is_reading() || !self.reading.is_empty();
        if self.places.is_empty() && !self.more.is_reading() && !self.reading.is_empty() {
            return ("Reading...".into(), false);
        }
        if self.places.is_empty() && !reading {
            return ("Nothing to search yet".into(), false);
        }
        let found = search_reads::Found {
            files: self.hits.files,
            folders: self.hits.folders,
            bytes: self.hits.bytes,
            others: self.hits.capped.map_or((0, 0), |(shown, all)| (shown as usize, all as usize)),
            includes_startup: self.hits.places.iter().any(|p| !p.scan && p.slot.is_none()),
            reading,
            has_places: self.places.iter().any(|p| !p.scan),
            filtered: self.filtered.is_some() && self.places.iter().any(|p| p.scan),
        };
        (search_reads::count_words(reads, &found, crate::listing::size), false)
    }

    /// The list of what the box understands is shown: asked for with "?", or in place of the
    /// results while the box is empty (with its introduction then).
    pub fn help_shown(&self) -> bool {
        self.ui.help || self.field.text().trim().is_empty()
    }

    /// What the no-match panel says: the shared wording, over the places searched.
    pub fn none_text(&self) -> Option<String> {
        if self.hits.places.is_empty() {
            return None;
        }
        let q = self.field.text().trim();
        let has_scan = self.hits.places.iter().any(|p| p.scan);
        let drives: Vec<String> = self.hits.places.iter().filter(|p| !p.scan).map(|p| p.root.display().to_string()).collect();
        let filter = self.filtered.as_ref().map(|(f, _)| f.as_str());
        let can_add = self.offered_drives().iter().any(|d| !self.more.drives_on().contains(d));
        Some(search_reads::none_message_with(q, has_scan, &drives, &self.ui.reads, filter, can_add))
    }

    /// The panel over the results while nothing matches (the WinUI front end's SearchNone), and
    /// nothing while a search runs, a word is not understood or there is nothing to search.
    fn paint_nothing(&self, p: &mut Painter, l: &Lay) {
        let pal = self.pal;
        let (_, unclear) = self.parsed().hint;
        if self.searching || unclear || self.hits.error.is_some() || self.places.is_empty() || !self.reading.is_empty() || self.more.is_reading() {
            return;
        }
        let Some(text) = self.none_text() else { return };
        let mut y = l.rows.y + 23.0;
        for (i, line) in text.lines().enumerate() {
            let ink = if i == 0 { pal.text } else { pal.muted };
            p.theme_text(Face::Ui, 13.0, l.rows.x + 16.0, y, line, ink, (l.rows.w - 32.0).max(0.0));
            y += 22.0;
        }
    }

    /// The help list, over the results' room: each line's examples (a press puts one in the
    /// box) and what they do; with the box empty, a line of introduction first.
    fn paint_help(&mut self, p: &mut Painter, l: &Lay, v: &View) {
        let (pal, ink) = (self.pal, self.ink);
        p.fill(l.rows, ink.card);
        let help = help_list();
        let intro = self.field.text().trim().is_empty();
        // the introduction is one line when it fits, else two (the sentences apart)
        const FIRST: &str = "to find it in this scan (and the places Search in lists).";
        const SECOND: &str = "The filters under the box write their words into it. Or start from an example:";
        let lead = p.theme_measure(Face::Semibold, 13.0, "Type a name") + 4.0;
        let one_line = lead + p.theme_measure(Face::Ui, 13.0, &format!("{FIRST} {SECOND}")) + 40.0 <= l.rows.w;
        let lines = if !intro { 0 } else if one_line { 1 } else { 2 };
        let n = help.len() + lines;
        self.ui.help_rows = n;
        let mut rows = Rows::new(HELP_ROW, l.rows.h, n);
        rows.scroll = rows.clamp_scroll(self.ui.help_scroll);
        self.ui.help_scroll = rows.scroll;
        self.ui.examples.clear();
        let desc_x = l.rows.x + 16.0 + 232.0;
        for i in rows.visible() {
            let r = rows.rect(l.rows, i);
            if i < lines {
                let room = (r.w - 32.0).max(0.0);
                match (one_line, i) {
                    (true, _) | (false, 0) => {
                        let w = p.theme_text(Face::Semibold, 13.0, r.x + 16.0, r.cy(), "Type a name", pal.text, room);
                        let rest = if one_line { format!("{FIRST} {SECOND}") } else { FIRST.to_string() };
                        p.theme_text(Face::Ui, 13.0, r.x + 16.0 + w + 4.0, r.cy(), &rest, pal.muted, (room - w - 4.0).max(0.0));
                    }
                    _ => {
                        p.theme_text(Face::Ui, 13.0, r.x + 16.0, r.cy(), SECOND, pal.muted, room);
                    }
                }
                continue;
            }
            let (examples, what) = &help[i - lines];
            let mut x = r.x + 16.0;
            for e in examples {
                let w = p.theme_measure(Face::Mono, 12.0, e) + 12.0;
                let cell = Rect::new(x, r.cy() - 10.0, w, 20.0);
                if x + w > desc_x - 8.0 {
                    break;
                }
                let at = self.ui.examples.len();
                let hot = self.hover == Some(Hover::Example(at));
                p.rbox(cell, 4.0, if hot { ink.edge } else { ink.wash });
                p.theme_text(Face::Mono, 12.0, x + 6.0, cell.cy(), e, pal.text, w);
                self.ui.examples.push((cell, e));
                x += w + 6.0;
            }
            p.theme_text(Face::Ui, 12.0, desc_x, r.cy(), what, pal.faint, (r.right() - desc_x - 16.0).max(0.0));
        }
        if let Some((track, thumb)) = rows.thumb(l.rows) {
            scroll::draw_scrollbar(p, &pal, track, thumb, v.bar_active);
        }
    }

    /// The suggestions under the box while a keyword is typed, over everything under them.
    fn paint_suggestions(&mut self, p: &mut Painter, l: &Lay, active: bool) {
        let room_rows = suggest_room(l);
        self.ui.suggest_rows.clear();
        let (pal, ink) = (self.pal, self.ink);
        let Some(s) = self.ui.suggest.as_ref().filter(|_| active && self.focus == Focus::Field && !self.ui.menu_open()) else { return };
        if s.items.is_empty() {
            return;
        }
        let shown = s.items.len().min(room_rows);
        let r = Rect::new(l.field.x, l.field.bottom() + 2.0, l.field.w.min(360.0), SUGGEST_ROW * shown as f32 + 8.0);
        theme_style::panel(p, r.inset(-24.0), Id::new("Search suggestions"), |p| {
            p.shadow_with(r, 6.0, pal.dark, 0.5);
            theme_style::card(p, &pal, r, 6.0, pal.popup, pal.popup_line);
            for (i, (shown, _)) in s.items.iter().take(shown).enumerate() {
                let row = Rect::new(r.x + 4.0, r.y + 4.0 + SUGGEST_ROW * i as f32, r.w - 8.0, SUGGEST_ROW);
                let hit = Hover::Suggest(i);
                theme_style::Style::current().table_row(p, &pal, row, Id::new(("Suggestion", i, shown)), RowState {
                    selected: self.ui.highlight == Some(i), hovered: self.hover == Some(hit),
                    pressed: self.armed.shows_pressed(&hit, self.hover.as_ref()), high_contrast: self.high_contrast,
                });
                let text = if self.high_contrast && self.ui.highlight == Some(i) { pal.on_accent } else { pal.text };
                p.theme_text(Face::Mono, 12.0, row.x + 8.0, row.cy(), shown, text, row.w - 16.0);
                self.ui.suggest_rows.push(row);
            }
        });
        let _ = ink;
    }

    /// The footer's right end on Search: what was found and listed, and the items searched (those
    /// of the places the search went through, less what the overlap rules left out).
    pub fn search_footer(&self) -> String {
        if self.field.text().trim().is_empty() {
            return String::new();
        }
        if self.searching {
            return "Searching...".to_string();
        }
        let shown = if self.hits.capped.is_some() {
            format!("{} found, {} listed", thousands(self.hits.matches()), thousands(self.hits.rows.len() as u64))
        } else {
            format!("{} found", thousands(self.hits.matches()))
        };
        format!("{shown}  |  {} searched", plural(self.hits.searched, "item"))
    }

    fn strip_lines(&self) -> Vec<StripLine> {
        let offer = self.offered_drives();
        let (entries, note) = self.more.strip(self.shown_tree().map(Arc::as_ref), &offer);
        let mut lines: Vec<_> = entries.into_iter().map(|(kind, mut text, drive)| {
            if kind == "rereading" {
                text.push_str("  Refreshing...");
            }
            let button = drive.filter(|d| offer.contains(d)).and_then(|d| match kind {
                "read" => Some(("Refresh", d)),
                "failed" => Some(("Try again", d)),
                _ => None,
            });
            StripLine { text, warning: kind == "failed", button }
        }).collect();
        for p in self.places.iter().filter(|p| !p.scan && p.slot.is_none()) {
            let unread = if p.errors == 0 { String::new() } else { format!(", {} unreadable", thousands(p.errors)) };
            lines.push(StripLine::text(format!("{} was read at start ({}{unread}).", p.root.display(), plural(p.items(), "item"))));
        }
        if !self.reading.is_empty() {
            lines.push(StripLine::text(format!("Reading {}...", self.reading.join(", "))));
        }
        for (name, why) in &self.failed {
            lines.push(StripLine { text: format!("Couldn't read {name}: {why}"), warning: true, button: None });
        }
        if self.dated_wait {
            lines.insert(0, StripLine::text(search_reads::DATED_WAIT_NOTE.into()));
        } else if self.date_reading {
            lines.insert(0, StripLine::text(search_reads::READING_NOTE.into()));
        }
        lines.push(StripLine::text(note.trim().into()));
        lines
    }

    fn paint_strip(&mut self, p: &mut Painter, l: &Lay, lines: &[StripLine]) {
        let pal = self.pal;
        self.ui.strip_buttons.clear();
        p.fill(Rect::new(l.note.x, l.note.y, l.note.w, p.px()), pal.line);
        let shown = ((l.note.h - STRIP_PAD.0 - STRIP_PAD.1) / STRIP_LINE).max(1.0) as usize;
        self.strip_scroll_max = lines.len().saturating_sub(shown);
        self.strip_scroll = self.strip_scroll.min(self.strip_scroll_max);
        let shown_entries = lines.iter().skip(self.strip_scroll).take(shown.saturating_sub(1));
        for (i, line) in shown_entries.chain(lines.last()).enumerate() {
            let r = Rect::new(l.note.x + 15.0, l.note.y + STRIP_PAD.0 + i as f32 * STRIP_LINE, (l.note.w - 30.0).max(0.0), STRIP_LINE);
            let mut text_w = r.w;
            if let Some((word, drive)) = &line.button {
                let w = p.theme_measure(Face::Ui, 12.0, word) + 24.0;
                let x = (r.x + p.theme_measure(Face::Ui, 12.0, &line.text) + 12.0).min(r.right() - w);
                let at = Rect::new(x, r.y, w, r.h);
                let i = self.ui.strip_buttons.len();
                self.ui.strip_buttons.push((at, drive.clone()));
                let hit = Hover::StripButton(i);
                button::draw_named(p, &pal, at, word, Kind::Secondary, button::Look {
                    hovered: self.hover == Some(hit),
                    pressed: self.armed.shows_pressed(&hit, self.hover.as_ref()),
                    high_contrast: self.high_contrast,
                    ..button::Look::default()
                }, Id::new(("Search strip button", drive, word)));
                text_w = (x - r.x - 8.0).max(0.0);
            }
            p.theme_text(Face::Ui, 12.0, r.x, r.cy(), &line.text, if line.warning { pal.warn } else { pal.faint }, text_w);
        }
    }

    pub fn scroll_strip(&mut self, dy: f32) -> bool {
        if dy == 0.0 {
            return false;
        }
        let old = self.strip_scroll;
        let rows = (-dy / STRIP_LINE).round();
        let rows = if rows == 0.0 { -dy.signum() } else { rows };
        self.strip_scroll = old.saturating_add_signed(rows as isize).min(self.strip_scroll_max);
        self.strip_scroll != old
    }

    pub fn fixed_search_drives(&self) -> Vec<String> {
        self.header.drives.iter().filter(|d| d.kind == 3).map(|d| d.root.clone()).collect()
    }

    pub fn offered_drives(&self) -> Vec<String> {
        let cur = search_places::current_roots(self.tree.as_deref());
        search_places::offered_drives_for_roots(self.fixed_search_drives(), &cur)
    }

    pub fn scope_menu(&self, at: Rect) -> Menu<search_ui::Pop> {
        search_ui::scope_menu(&self.places, &self.more, &self.offered_drives(), at, menu_look())
    }

    /// A filter chip's pill: lit (the washed fill) when its words are in the box, the card's
    /// fill and edge otherwise, the quiet hover fill under the pointer or while its menu is open.
    fn chip_pill(&self, p: &mut Painter, r: Rect, model: &Chip, lit: bool, hit: Hover, open: bool, arrow: bool, id: Id) {
        let choice = ChoiceLook { hovered: self.hover == Some(hit) || open,
            pressed: open || self.armed.shows_pressed(&hit, self.hover.as_ref()),
            high_contrast: self.high_contrast, ..ChoiceLook::default() };
        let pal = Palette { field: self.ink.card, popup_line: self.ink.edge, ..self.pal };
        theme_style::choice_chip(p, &pal, r, model, choice, lit, arrow, id);
    }

    /// A button with Windows' icon and a word (the button's own drawing takes only the toolkit's
    /// icons: the box is drawn bare and the icon and the word are put in it as it would).
    fn icon_word(&self, p: &mut Painter, r: Rect, code: char, stock: &'static str, word: &str, look: button::Look) {
        let pal = self.pal;
        let id = Id::new(("Search button", stock));
        if self.icon_face {
            let pose = button::draw_named(p, &pal, r, "", Kind::Secondary, look, id);
            let r = pose.rect(r);
            let w = p.theme_measure(Face::Ui, 13.0, word);
            let x = r.x + (r.w - 16.0 - 7.0 - w) / 2.0;
            let ink = if look.disabled { pal.faint } else { pal.text };
            p.system_icon(code, 15.0, Rect::new(x, r.y, 16.0, r.h), ink);
            p.theme_text(Face::Ui, 13.0, x + 23.0, r.cy(), word, ink, w + 1.0);
        } else {
            button::draw_icon_named(p, &pal, r, Some(stock), word, Kind::Secondary, look, id);
        }
    }

    /// One of Sprawl's icons centred in `r`: from Windows' icon font when it is there, else
    /// the toolkit's own drawing `stock`.
    fn icon(&self, p: &mut Painter, code: char, stock: &str, size: f32, r: Rect, ink: Rgb) {
        if self.icon_face {
            p.system_icon(code, size, r, ink);
        } else {
            p.icon(stock, size, r.cx(), r.cy(), ink);
        }
    }

    /// Measure popups before the map decides whether to supply pixels for their blur.
    pub fn place_menus(&mut self, p: &mut Painter, v: &View) {
        let _theme = self.theme_style().scope();
        let window = Rect::new(0.0, 0.0, v.w, v.h);
        let l = self.lay(v.w, v.h);
        if let Some(menu) = self.strip.cascade_mut() {
            let mut level = 0;
            while let Some(panel) = menu.menu_mut(level) {
                panel.set_look(menu_look());
                level += 1;
            }
            menu.place_in(p, Rect::new(0.0, l.menu.y, v.w, (v.h - l.menu.y).max(0.0)));
        }
        for input in [&mut self.input, &mut self.filter_input] {
            if let Some(menu) = input.menu_mut() {
                menu.place_in(p, window);
            }
            if let Some(menu) = input.edit_menu_mut() {
                menu.place_in(p, window);
            }
        }
        if let Some((_, menu)) = &mut self.map.menu {
            menu.place_in(p, window);
        }
        if let Some((_, menu)) = &mut self.ui.menu {
            menu.place_in(p, window);
        }
        if let Some(menu) = self.header.drive.menu_mut() {
            menu.place_in(p, window);
        }
        if let Some(menu) = &mut self.col_menu {
            menu.place_in(p, window);
        }
        if let Some(m) = &mut self.row_menu {
            m.menu.place_in(p, window);
        }
        if let Some(body) = self.slots.get_mut(self.tab).and_then(|s| s.body()) {
            body.place_menu(p, window);
        }
    }

    /// Everything the open menus draw, as they were placed last: the bar's menu with its
    /// submenus and its title's tab, the columns' menu, the row menu, the drive picker's list,
    /// the two boxes' edit menus. `None` with no menu open.
    pub fn menu_bounds(&self) -> Option<Rect> {
        let footprint = |rect: Rect, bounds: Rect| if rect.w > 0.0 && rect.h > 0.0 { bounds } else { Rect::default() };
        let strip = self.strip.cascade().map(|c| {
            let root = c.menu(0).map_or(Rect::default(), |m| m.rect());
            footprint(root, join(c.presence_bounds(), self.strip.open().map_or(Rect::default(), |i| self.strip.tab_rect(i))))
        });
        let columns = self.col_menu.as_ref().map(|m| footprint(m.rect(), m.drawn_bounds()));
        let rows = self.row_menu.as_ref().map(|m| footprint(m.menu.rect(), m.menu.drawn_bounds()));
        let body = self.slots.get(self.tab).and_then(|s| s.menu_bounds());
        let drives = self.header.drive.menu().map(|m| footprint(m.rect(), m.drawn_bounds()));
        let map = self.map.menu.as_ref().map(|(_, c)| footprint(c.menu(0).map_or(Rect::default(), |m| m.rect()), c.presence_bounds()));
        let search = self.ui.menu.as_ref().map(|(_, m)| footprint(m.rect(), m.drawn_bounds()));
        let field = |input: &FieldInput| input.menu_open().then(|| input.edit_menu_bounds().unwrap_or_default());
        let activity = self.activity.bounds();
        [strip, columns, rows, body, drives, map, search, field(&self.input), field(&self.filter_input), activity]
            .into_iter().flatten().reduce(|a, b| if a.w <= 0.0 || b.w <= 0.0 { Rect::default() } else { join(a, b) })
    }

    /// The page under the open menus is about to be drawn with something changed: each menu
    /// takes a new blurred copy of it at its next draw (the toolkit's `under_changed`).
    pub fn under_changed(&mut self) {
        self.strip.under_changed();
        if let Some(menu) = &mut self.col_menu {
            menu.under_changed();
        }
        if let Some((_, menu)) = &mut self.ui.menu {
            menu.under_changed();
        }
        if let Some(menu) = self.input.menu_mut() {
            menu.under_changed();
        }
        if let Some(menu) = self.input.edit_menu_mut() {
            menu.under_changed();
        }
        if let Some(menu) = self.filter_input.menu_mut() {
            menu.under_changed();
        }
        if let Some(menu) = self.filter_input.edit_menu_mut() {
            menu.under_changed();
        }
        if let Some(m) = &mut self.row_menu {
            m.menu.under_changed();
        }
        if let Some(body) = self.slots.get_mut(self.tab).and_then(|s| s.body()) {
            body.under_changed();
        }
        if let Some(menu) = self.header.drive.menu_mut() {
            menu.under_changed();
        }
        if let Some((_, menu)) = &mut self.map.menu {
            menu.under_changed();
        }
    }

    /// A number that changes whenever [`paint`](Self::paint) would draw anything else under
    /// the menus: everything the drawing reads but the menus themselves and the tab row's
    /// sliding line (which the caller knows of). The caller compares it between frames while
    /// a menu is open, to tell the menus when their blurred copy is of an old page.
    pub fn under_stamp(&self, v: &View) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (v.w.to_bits(), v.h.to_bits(), v.active, v.maximized, v.caret_on, v.bar_active).hash(&mut h);
        (self.dark, self.high_contrast, self.icon_face, self.tab, self.focus == Focus::Field, self.cursor, self.scroll.to_bits()).hash(&mut h);
        // what is lit or pressed, the bar's titles (their underlines, and whether the bar has
        // the keyboard, which takes the caret from the box)
        format!("{:?} {:?}", self.hover, self.armed.held()).hash(&mut h);
        (self.strip.access_visible(), self.strip.is_active(), self.field.clear_held()).hash(&mut h);
        // the page's draw revision: which results are ticked (one tick moved to another row draws
        // differently), the boxes' input method, a switch; read here without going over them
        self.rev.hash(&mut h);
        // the units every size is written in (Search's, the views', the footer's), read from
        // outside the page
        (crate::listing::units(), sprawl_shell::format::DECIMAL.load(std::sync::atomic::Ordering::Relaxed)).hash(&mut h);
        // the boxes, the answer and its ticks, the lines of text about them; a box's caret and
        // selection
        (self.field.text(), self.field.field().caret(), self.filter.field().caret(), self.hits.gen, self.hits.rows.len(), self.searching, self.picks.len(), &self.said).hash(&mut h);
        (self.places.len(), &self.reading, self.failed.len()).hash(&mut h);
        // the controls round the box: the help list, the suggestions, the reads the box's words ask for
        (self.ui.help, self.ui.help_scroll.to_bits(), format!("{:?}", self.ui.suggest), self.ui.highlight, &self.ui.reads.plain, &self.ui.reads.error).hash(&mut h);
        // the table: widths, sort, order, hidden columns, an edge being dragged, a title being
        // moved (where its picture and its mark are)
        let moving = self.table.moving().map(|m| (m.column, m.ghost_x.to_bits(), m.mark_x.map(f32::to_bits)));
        (self.table.to_setting(), self.table.dragging(), moving).hash(&mut h);
        // the window round the page: the cards, the title, the filter box, the tabs' pills,
        // the scan on screen and the tab's body
        let hd = &self.header;
        (self.show_header, hd.status_line(Instant::now()), hd.ended, hd.drive.selected(), hd.drives.len(), hd.auto_scan).hash(&mut h);
        (hd.scanned.as_ref().map(|s| (s.root.clone(), s.bytes, s.files)), hd.selected.clone(), hd.space).hash(&mut h);
        // the busy bar of a scan runs by itself: a new step of it every 33 ms while one is running
        hd.job.as_ref().map(|j| Instant::now().saturating_duration_since(j.started).as_millis() / 33).hash(&mut h);
        (&self.title, self.filter.text(), self.focus == Focus::Filter, self.filter.clear_held(), self.counts).hash(&mut h);
        (self.tree.as_ref().map(Arc::as_ptr), self.filtered.as_ref().map(|(f, _)| f.clone()), self.held, self.filtering.is_some(), self.slots.get(self.tab).map(Slot::stamp)).hash(&mut h);
        // the map: a new frame of it, what the pointer is on, its panels
        self.map.stamp().hash(&mut h);
        h.finish()
    }

    /// The title row: the logo, the title, the caption buttons. (The Settings page, which fills
    /// the window under this row, draws it too.)
    pub fn paint_title(&self, p: &mut Painter, v: &View) {
        let pal = self.pal;
        let _theme = self.theme_style().scope();
        let title = self.lay(v.w, v.h).title;
        if p.frost_key().is_none() { p.fill(title, pal.title); }
        let logo = Rect::new(14.0, (title.h - 18.0) / 2.0, 18.0, 18.0);
        if let Some(img) = &self.logo {
            p.image(&img.rgba, img.width, img.height, logo, 0.0, 1.0);
        }
        let title_ink = if v.active { pal.muted } else { pal.faint };
        p.theme_text(Face::Ui, 12.0, logo.right() + 10.0, title.cy(), &self.title, title_ink, (v.w - 220.0).max(0.0));
        if !chrome::NATIVE_FRAME {
            for b in [WinButton::Min, WinButton::Max, WinButton::Close] {
                let t = Hover::Caption(b);
                chrome::draw_win_button(p, &pal, b, caption(v.w, b), v.maximized, self.hover == Some(t), self.armed.shows_pressed(&t, self.hover.as_ref()));
            }
        }
    }

    pub(crate) fn activity_pill_rect(&self, l: &Lay) -> Option<Rect> {
        let tabs_right = self.tab_rects.iter().map(|r| r.right()).fold(l.tabs.x, f32::max);
        crate::activity::Activity::pill_rect(l.filter, tabs_right)
    }

    /// Draws the whole window. Everything is painted every time; the painter's clip cuts it to
    /// the frame's damage. With an animator the tab row's line slides to a newly picked tab;
    /// without one (a picture) it is drawn at rest. The map's 3D frame is the last one read back
    /// ([`paint_map_picture`](Self::paint_map_picture)); the window places its composition
    /// layer there instead, between [`paint_base`](Self::paint_base) and
    /// [`paint_over`](Self::paint_over).
    pub fn paint(&mut self, p: &mut Painter, v: &View, mut anim: Option<&mut Animator>) {
        self.paint_base(p, v, anim.as_deref_mut());
        self.paint_map_picture(p, v);
        self.paint_over(p, v, anim);
    }

    /// The map's slot: its box less its line, None when no map is shown.
    pub fn map_slot(&self, v: &View) -> Option<Rect> {
        let l = self.lay(v.w, v.h);
        (l.map.h > 2.0 && l.map.w > 2.0).then(|| l.map.inset(1.0))
    }

    /// The map's last frame read back from the graphics card, drawn into the slot over the map's
    /// ground (its gaps show the ground, as they show the window through the layer).
    pub fn paint_map_picture(&mut self, p: &mut Painter, v: &View) {
        let Some(slot) = self.map_slot(v) else { return };
        let Some((w, h, px)) = &self.map.picture else { return };
        if self.map.waiting() {
            return;
        }
        p.fill(slot, crate::map_draw::ground(self.pal.dark));
        let frame = mdshared_ui::live_picture::Frame::new(px, *w, *h);
        mdshared_ui::live_picture::LivePicture::new(mdshared_ui::live_picture::Format::Premultiplied).draw(p, frame, slot);
    }

    /// Everything under the map's 3D frame: the window up to the pane's body, the map's bar and
    /// the map's line and ground.
    pub fn paint_base(&mut self, p: &mut Painter, v: &View, anim: Option<&mut Animator>) {
        self.paint_base_with_background(p, v, anim, |_| {});
    }

    fn navigation_style(&self, mut style: theme_style::Style) -> theme_style::Style {
        // Confirmations and Stop use the final layout on the first frame.
        if self.slots.get(self.tab).is_some_and(|slot| slot.sheet_open() || slot.file_op_running() || slot.shows_ai_proposals()) {
            style.motion = mdshared_ui::controls::surface::MotionStyle::None;
        }
        style
    }

    pub(crate) fn navigation_input(&mut self, event: &mdshared_ui::host::Event, pane: Rect, pointer: (f32, f32)) -> theme_style::NavigationInput {
        let style = self.navigation_style(self.theme_style());
        self.navigation.input(event, pane, pointer, self.tab, style)
    }

    pub fn paint_base_with_background(&mut self, p: &mut Painter, v: &View, anim: Option<&mut Animator>,
        background: impl FnOnce(&mut Painter),
    ) {
        let style = self.theme_style();
        let _theme = style.scope();
        let _motion = theme_style::motion_scope(anim);
        let (pal, ink) = (self.pal, self.ink);
        let strip = if self.on_search() { self.strip_lines() } else { Vec::new() };
        self.strip_h = STRIP_PAD.0 + strip.len() as f32 * STRIP_LINE + STRIP_PAD.1;
        let l = self.lay(v.w, v.h);
        let navigation_style = self.navigation_style(style);
        self.navigation.paint_background(p, l.pane, self.tab, navigation_style, background);
        let window = Rect::new(0.0, 0.0, v.w, v.h);
        if p.frost_key().is_none() { p.fill(window, pal.page); }

        self.paint_title(p, v);

        // the menu bar's titles (its open menu is drawn last)
        self.strip.layout(p, l.menu);
        menu_strip::draw_bar(p, &pal, &self.strip);

        // the header cards; their bar runs on the animator while a scan reads
        if self.show_header {
            let pressed = self.armed.held().copied().filter(|_| self.armed.held() == self.hover.as_ref());
            let look = header::Look { pal, ink, high_contrast: self.high_contrast, icon_face: self.icon_face, hover: self.hover, pressed, now: Instant::now() };
            self.header.paint(p, l.cards, &look, self.logo.as_ref());
        }

        // the tab row, its count pills, and the filter box at its right end
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if slot.is_built() {
                // what a body's workers sent while its tab was away is taken first
                slot.settle();
                self.counts[i] = slot.count();
            }
        }
        let tabs: Vec<Segment> = TABS
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let s = if i == SEARCH_TAB { Segment::new(t).with_icon(glyph::SEARCH) } else { Segment::new(t) };
                match self.counts[i] {
                    Some(n) => s.with_count(n),
                    None => s,
                }
            })
            .collect();
        let tab_of = |h: Option<Hover>| match h {
            Some(Hover::Tab(i)) => Some(i),
            _ => None,
        };
        let state = UnderlineState { selected: (self.tab < TABS.len()).then_some(self.tab), hovered: tab_of(self.hover), pressed: tab_of(self.armed.held().copied()).filter(|_| self.armed.held() == self.hover.as_ref()), focused: None };
        let row = Rect::new(l.tabs.x, l.tabs.y, (l.filter.x - 16.0 - l.tabs.x).max(0.0), l.tabs.h);
        self.tab_rects = style.draw_tabs(p, &pal, row, &tabs, state, Id::new("main tabs"));
        // the activity pill between the tabs and the filter box, when something runs
        match self.activity_pill_rect(&l) {
            Some(r) => {
                let (hovered, pressed) = (self.hover == Some(Hover::Activity), self.armed.shows_pressed(&Hover::Activity, self.hover.as_ref()));
                self.activity.paint_pill(p, &pal, &ink, self.high_contrast, r, hovered, pressed, Instant::now());
            }
            None => self.activity.pill = Rect::default(),
        }
        let filter_focused = self.focus == Focus::Filter && v.active && !self.strip.is_active() && self.help_card.is_none();
        let flook = field::Look { focused: filter_focused, hovered_clear: self.hover == Some(Hover::FilterClear), pressed_clear: self.filter.clear_held(), high_contrast: self.high_contrast, ..field::Look::default() };
        // on the window's ground, its placeholder and clear button in the quiet ink, as the
        // mockup's filter box
        // (Search has no filter box: its Filter chip stands for it, as in the WinUI front end)
        if !self.on_search() {
            field::draw(p, &Palette { field: ink.ground, muted: pal.faint, ..pal }, l.filter, &mut self.filter, flook, v.caret_on);
        }

        // the pane, and the tab's body in it
        // a body that draws its own cards (the views') has the window's ground round them
        let own_cards = self.slots.get(self.tab).is_some_and(|s| s.own_cards());
        let welcome = self.welcome_shown();
        if welcome || !own_cards {
            crate::theme_style::pane_shadow(p, l.pane, window, pal.dark);
            crate::theme_style::card(p, &pal, l.pane, 8.0, ink.card, pal.line);
        }
        let navigation = self.navigation.begin_content(p, l.pane);
        if welcome {
            let pressed = self.armed.held().copied().filter(|_| self.armed.held() == self.hover.as_ref());
            self.welcome.paint(p, l.pane, &pal, &ink, self.hover, pressed);
        } else if self.on_search() {
            self.paint_search(p, v, &l, &strip);
        } else if self.tab == ABOUT_TAB {
            crate::help::about(p, l.pane, &pal, self.logo.as_ref(), &mut self.about_scroll);
        } else {
            let shown = self.shown_tree().cloned();
            let focused = v.active && self.focus == Focus::Rows && !self.strip.is_active() && self.help_card.is_none()
                && self.col_menu.is_none() && self.row_menu.is_none() && !self.header.drive.is_open();
            let f = Frame { view: v, pal: &pal, ink: &ink, high_contrast: self.high_contrast, icon_face: self.icon_face, tree: shown.as_ref(), focused, whole: self.tree.as_ref(), began: self.began, volumes: self.scan_volumes.as_slice(), scan_id: self.scan_id, scanning: self.header.job.is_some(), filtered: self.filter_on() };
            if let Some(slot) = self.slots.get_mut(self.tab) {
                // with no footer, what the window said shows in the page's own bar
                if slot.hides_footer() {
                    slot.show_said(self.said.as_deref());
                }
                slot.paint(p, l.pane, &f);
            }
        }
        self.navigation.finish_content(p, navigation);

        // the map's bar and the map's line and ground
        let skin = crate::map_draw::Skin { pal: &pal, ink: &ink, high_contrast: self.high_contrast, icon_face: self.icon_face };
        if l.map_bar.h > 0.0 {
            self.map.paint_bar(p, &skin, l.map_bar, l.map.h > 0.0);
        }
        if l.map.h > 0.0 {
            self.map.paint_under(p, &skin, l.map);
        }
    }

    /// Everything over the map's 3D frame: what the map draws over it (the names, the panels,
    /// the tooltip, its rounded corners), the footer and the popups.
    pub fn paint_over(&mut self, p: &mut Painter, v: &View, anim: Option<&mut Animator>) {
        let style = self.theme_style();
        let _theme = style.scope();
        let _motion = theme_style::motion_scope(anim);
        let (pal, ink) = (self.pal, self.ink);
        let l = self.lay(v.w, v.h);
        let window = Rect::new(0.0, 0.0, v.w, v.h);
        if let Some(slot) = self.map_slot(v) {
            let skin = crate::map_draw::Skin { pal: &pal, ink: &ink, high_contrast: self.high_contrast, icon_face: self.icon_face };
            self.map.paint_over(p, &skin, slot);
            self.map.paint_corners(p, &skin, l.map, pal.page);
        }

        // the footer: what was said or picked at the left, what is on screen at the right
        let hides_footer = self.slots.get(self.tab).is_some_and(|s| s.hides_footer());
        let body_foot = self.slots.get(self.tab).and_then(|s| s.footer());
        let right = if let Some((_, r)) = &body_foot {
            r.clone()
        } else if self.on_search() && !self.places.is_empty() {
            self.search_footer()
        } else if let Some(t) = self.shown_tree().filter(|_| !self.on_search()) {
            let n = &t.nodes[ROOT];
            format!("{}  |  {}", plural(n.items(), "item"), crate::listing::size(n.size))
        } else {
            String::new()
        };
        let right = if hides_footer { String::new() } else { right };
        let right_w = p.theme_text_right(Face::Ui, 12.0, l.foot.right() - 24.0, l.foot.cy(), &right, pal.faint);
        let note = self.said.as_deref().or_else(|| self.rereads.note(self.places.iter().filter(|_| self.on_search()).map(Arc::as_ref)));
        let left = match note {
            Some(said) => said.to_string(),
            None if body_foot.as_ref().is_some_and(|(l, _)| !l.is_empty()) => body_foot.map(|(l, _)| l).unwrap_or_default(),
            None if self.on_search() && !self.picks.is_empty() => format!("{} picked  \u{b7}  {}", thousands(self.picks.len() as u64), crate::listing::size(self.picked_bytes())),
            None => FOOT_TIP.to_string(),
        };
        if !hides_footer {
            p.theme_note(&pal, 24.0, l.foot.cy(), &left, pal.faint, (l.foot.w - 72.0 - right_w).max(0.0));
        }

        if let Some(bar) = &mut self.update_bar {
            // above the footer, and above the map's room where one shows: the map's 3D frame is
            // a layer the bar cannot be drawn over, and under a bar it would fall back to a
            // read-back picture for as long as the offer stays
            let bottom = if l.map_bar.h > 0.0 { l.map_bar.y.min(l.foot.y) } else { l.foot.y };
            bar.paint(p, window, l.pane.y + 8.0, bottom, &pal, &ink, self.high_contrast);
        }

        // the popups, over everything else: the boxes' edit menus, the picker's list, the
        // columns' menu, the row menu, the bar's
        let mpal = menu_pal(&pal);
        theme_style::field_menus(p, &mpal, &mut self.input, window, Id::new("Search edit menu"));
        theme_style::field_menus(p, &mpal, &mut self.filter_input, window, Id::new("Filter edit menu"));
        self.header.draw_list(p, &mpal, window);
        if let Some(menu) = &mut self.col_menu {
            theme_style::menu(p, &mpal, menu, window, Id::new("Search columns menu"));
        }
        if self.on_search() {
            if let Some((anchor, menu)) = &mut self.ui.menu {
                theme_style::menu(p, &mpal, menu, window, Id::new("Search options menu").with(*anchor));
            }
        }
        let shown = self.shown_tree().cloned();
        let filtered = self.filter_on();
        if let Some(slot) = self.slots.get_mut(self.tab) {
            let f = Frame { view: v, pal: &pal, ink: &ink, high_contrast: self.high_contrast, icon_face: self.icon_face, tree: shown.as_ref(), focused: false, whole: self.tree.as_ref(), began: self.began, volumes: self.scan_volumes.as_slice(), scan_id: self.scan_id, scanning: self.header.job.is_some(), filtered };
            slot.paint_menu(p, v.w, v.h, &f);
        }
        if let Some(m) = &mut self.row_menu {
            let danger = if pal.dark && !self.high_contrast { mdshared_ui::infobar::DARK_ERROR_INK } else { pal.danger };
            // Keep the other-place command explanations visible while their menu is open.
            let bottom = if m.target.is_other_place() { l.foot.y } else { v.h };
            m.draw(p, &mpal, v.w, bottom, self.high_contrast, danger);
        }
        // The bar's menu is placed and kept from the bar's top down: it hangs flush under its
        // title and is joined to it as a tab (the strip's joined mode), and one too tall for
        // the room scrolls and never opens upwards over its own title.
        self.map.paint_menu(p, &mpal, window);
        theme_style::strip_menus(p, &mpal, &mut self.strip, Rect::new(0.0, l.menu.y, v.w, (v.h - l.menu.y).max(0.0)));
        if let Some(card) = &mut self.help_card {
            card.paint(p, window, &pal, &ink, self.high_contrast);
        }
        // the list of what runs, under the pill
        let row = match self.hover {
            Some(Hover::ActivityRow(i)) => Some(i),
            _ => None,
        };
        self.activity.paint_list(p, &mpal, self.high_contrast, window, row);
        // the manual Delete's card, and its question or message over everything
        crate::delete_draw::paint(&mut self.deleting, &mut self.delete_card, &self.delete_bar, p, window, &pal, &ink, self.high_contrast, std::time::Instant::now());
        if let Some(rename) = &mut self.rename {
            rename.paint(p, window, &pal, self.high_contrast, v);
        }
    }

    /// Keep file-operation sheets and the wipe's Stop available over the Settings draft.
    pub(crate) fn paint_settings_file_operation(&mut self, p: &mut Painter, v: &View, now: std::time::Instant) -> bool {
        let modal = self.deleting.modal();
        if modal || self.deleting.wipe.is_some() {
            let window = Rect::new(0.0, 0.0, v.w, v.h);
            crate::delete_draw::paint(&mut self.deleting, &mut self.delete_card, &self.delete_bar, p, window, &self.pal, &self.ink, self.high_contrast, now);
        }
        modal
    }
    /// The Search page inside the pane.
    fn paint_search(&mut self, p: &mut Painter, v: &View, l: &Lay, strip: &[StripLine]) {
        let (pal, ink) = (self.pal, self.ink);
        // the search row; the box shows no caret while the menu bar has the keyboard
        let box_focused = self.focus == Focus::Field && v.active && !self.strip.is_active();
        let flook = field::Look { focused: box_focused, hovered_clear: self.hover == Some(Hover::Clear), pressed_clear: self.field.clear_held(), high_contrast: self.high_contrast, ..field::Look::default() };
        field::draw(p, &pal, l.field, &mut self.field, flook, v.caret_on);
        if let Some(r) = self.field.icon_rect(l.field) {
            self.icon(p, icon::SEARCH, glyph::SEARCH, 15.0, r, pal.muted);
        }
        // the buttons at the box's side and the row's right end: "?" and the saved searches
        // work, and Delete is the manual Delete of the picked results (deleting.rs).
        let blook = |this: &Page, h: Hover, disabled: bool, open: bool| button::Look {
            hovered: this.hover == Some(h) && !disabled,
            pressed: this.armed.shows_pressed(&h, this.hover.as_ref()) && !disabled,
            open,
            disabled,
            high_contrast: this.high_contrast,
            ..button::Look::default()
        };
        let look = blook(self, Hover::Help, false, self.ui.help);
        button::draw(p, &pal, l.help, "?", Kind::Secondary, look);
        let look = blook(self, Hover::Recent, false, self.ui.menu.as_ref().is_some_and(|(f, _)| *f == search_ui::Anchor::Saved));
        let pose = button::draw_named(p, &pal, l.recent, "", Kind::Secondary, look, Id::new("Search recent"));
        self.icon(p, icon::RECENT, glyph::RECENT, 15.0 * pose.scale(), pose.rect(l.recent), pal.muted);
        let (count, bad) = self.count_line();
        // The full date-read status has its own line under the table.
        let count = match count.as_str() {
            search_reads::DATED_WAIT_NOTE => "Waiting for file operation...",
            search_reads::READING_NOTE => "Reading dates...",
            count => count,
        };
        p.theme_text(Face::Ui, 13.0, l.count.x, l.count.cy(), count, if bad { pal.warn } else { pal.muted }, l.count.w);
        let look = blook(self, Hover::UseFilter, false, false);
        button::draw(p, &pal, l.use_filter, "Use as filter", Kind::Secondary, look);
        let look = blook(self, Hover::MapBtn, false, self.search_map);
        self.icon_word(p, l.map_button, icon::MAP, glyph::TREEMAP, "Map", look);
        let look = blook(self, Hover::DeleteBtn, false, false);
        self.icon_word(p, l.delete, icon::DELETE, glyph::DELETE, "Delete", look);

        // the filter chips, lit from the words in the box (a lit chip ends in its cross and a
        // press takes its words out; an unlit one has an arrow and opens its options), the
        // Filter chip while the filter box holds a pattern, and what is searched
        let parsed = self.parsed();
        let lit = &parsed.lit;
        self.ui.chips.clear();
        let mut x = l.chips.x;
        let room = (l.scope.x - 8.0 - l.chips.x).max(0.0);
        let models: Vec<(Chip, bool, f32)> = CHIPS
            .iter()
            .zip(lit.iter())
            .map(|(c, on)| {
                let (label, model) = match on {
                    Some(v) if !v.is_empty() => (format!("{}: {v}", c.title()), true),
                    _ => (c.title().to_string(), false),
                };
                let chip_model = if model { Chip::new(label).removable() } else { Chip::new(label) };
                // a chip's text is at most 280 px, as in the WinUI front end
                let w = (crate::theme_style::chip_width(p, &chip_model) + if model { 0.0 } else { CHIP_ARROW }).min(CHIP_MAX);
                (chip_model, model, w)
            })
            .collect();
        let widths = fit_chips(&models.iter().map(|m| (m.2, m.1)).collect::<Vec<_>>(), room, usize::from(!self.filter.text().trim().is_empty()));
        for (k, ((chip_model, model, _), w)) in models.into_iter().zip(widths).enumerate() {
            let on = &lit[k];
            let r = Rect::new(x, l.chips.y, w, chip::HEIGHT);
            let open = self.ui.open_chip() == Some(k);
            self.chip_pill(p, r, &chip_model, on.is_some(), Hover::Chip(k), open, !model, Id::new(("Search chip", k)));
            self.ui.chips.push(r);
            x += w + 6.0;
        }
        self.ui.filter_chip = None;
        let pattern = self.filter.text().trim().to_string();
        if !pattern.is_empty() {
            let chip_model = Chip::new(format!("Filter: {pattern}")).removable();
            let w = crate::theme_style::chip_width(p, &chip_model).min(CHIP_MAX).min((l.scope.x - 8.0 - x).max(0.0));
            let r = Rect::new(x, l.chips.y, w, chip::HEIGHT);
            self.chip_pill(p, r, &chip_model, true, Hover::FilterChip, false, false, Id::new("Search filter chip"));
            self.ui.filter_chip = Some(r);
        }
        // "Search in": a button with what is searched, over the places' menu
        let offer = self.offered_drives();
        let scope = if offer.iter().any(|d| self.more.drives_on().contains(d)) {
            self.more.drive_label(&offer, self.places.iter().any(|p| p.scan))
        } else {
            search_ui::scope_label(&self.places, self.reading.len() + self.more.pending_reads())
        };
        let open = self.ui.menu.as_ref().is_some_and(|(f, _)| *f == search_ui::Anchor::Scope);
        let pose = button::draw_named(p, &pal, l.scope, "", Kind::Secondary, blook(self, Hover::Scope, false, open), Id::new("Search scope"));
        let scope_rect = pose.rect(l.scope);
        let word = format!("Search in: {scope}");
        p.theme_text(Face::Ui, 12.0 * pose.scale(), scope_rect.x + 10.0, scope_rect.cy(), &word, pal.muted, (scope_rect.w - 34.0).max(0.0));
        p.icon(glyph::DOWN, 10.0 * pose.scale(), scope_rect.right() - 14.0, scope_rect.cy(), pal.muted);
        let (hint, bad_hint) = parsed.hint.clone();
        p.theme_text(Face::Ui, 12.0, l.hint.x, l.hint.cy(), &hint, if bad_hint { pal.warn } else { pal.faint }, l.hint.w);

        // the results: the header, the rows, the bar
        self.table.layout(l.rows.w - 12.0);
        let px = p.px();
        p.fill(Rect::new(l.header.x, l.header.y - px, l.header.w, px), pal.line);
        let hot = match self.hover {
            Some(Hover::Header(h)) => Some(h),
            _ => None,
        };
        let hot = self.table.dragging().map(HeaderHit::Edge).or(hot).filter(|_| self.col_menu.is_none());
        table::draw_header_styled(p, &pal, &self.table, l.header, hot, false, HeaderStyle::new().sort_mark(SortMark::Chevron).skip_untitled_edges(true));
        table::draw_header_move(p, &pal, &self.table, l.header);
        let all = match (self.picks.len(), self.hits.rows.len()) {
            (0, _) => TickState::Unchecked,
            (n, m) if n >= m => TickState::Checked,
            _ => TickState::Mixed,
        };
        let any_rows = !self.hits.rows.is_empty();
        // the tick for every row takes a press only while the rows are the answer to act on
        check::draw_named(p, &pal, table::check_box(self.table.cell(l.header, 0)), all,
            Tick { on: all == TickState::Checked, enabled: any_rows && self.live(), focused: false },
            ChoiceLook::default(), Id::new("Search select all"));

        let rows = self.rows(l.rows);
        let clip = p.clip(l.rows);
        let rows_focused = self.focus == Focus::Rows && v.active && !self.strip.is_active();
        let col = |id: u32| self.table.index_of(id).filter(|&k| self.table.is_shown(k));
        let c_alloc = col(COL_ALLOC);
        let (c_name, c_size, c_modified, c_folder) = (col(COL_NAME), col(COL_SIZE), col(COL_MODIFIED), col(COL_FOLDER));
        // the box's words parsed once for as long as they stay the same
        let hl_query = Some(&parsed.query);
        self.drawn_rows = 0;
        for i in rows.visible() {
            let r = rows.rect(l.rows, i);
            let (k, id) = self.hits.rows[i];
            // the answer's rows index its own places: each resolves
            let Some((place, _)) = self.hits.item((k, id)) else { continue };
            self.drawn_rows += 1;
            let ix = &place.ix;
            let picked = self.picks.contains(&(k, id));
            if i % 2 == 1 {
                p.fill(r, ink.stripe);
            }
            let at_cursor = self.cursor == Some(i) && rows_focused;
            let hit = Hover::Row(i);
            let row_id = Id::new(("Search result", self.hits.gen, k, id));
            let hovered = self.hover == Some(hit);
            let pressed = self.armed.shows_pressed(&hit, self.hover.as_ref());
            let state = RowState { selected: picked || at_cursor, hovered, pressed, high_contrast: self.high_contrast };
            theme_style::Style::current().table_row(p, &pal, r, row_id, state);
            let (_, on_sel) = mdshared_ui::tokens::selected(&pal, self.high_contrast);
            let strong = if !self.high_contrast { ink.text0 } else if state.selected { on_sel } else { pal.text };
            let quiet = if state.selected && self.high_contrast { on_sel } else { pal.muted };
            let tick_rect = table::check_box(self.table.cell(r, 0));
            check::draw_named(p, &pal, tick_rect, if picked { TickState::Checked } else { TickState::Unchecked },
                Tick::new(picked), ChoiceLook { hovered, pressed, high_contrast: self.high_contrast, ..ChoiceLook::default() }, row_id.with("tick"));
            // the name: an icon, the stem, and the extension a step dimmer
            if let Some(c) = c_name {
                let cell = self.table.cell(r, c);
                let dir = ix.is_dir(id);
                let old = p.clip(cell);
                let (code, stock) = if dir { (icon::FOLDER, glyph::FOLDER) } else { (icon::FILE, glyph::DOC) };
                self.icon(p, code, stock, 15.0, Rect::new(cell.x + 6.0, cell.y, 16.0, cell.h), if dir { pal.folder } else { quiet });
                let name = ix.name(id);
                let (tx, room) = (cell.x + 28.0, (cell.w - 28.0 - table::CELL_PAD).max(0.0));
                let dot = if dir { None } else { name.rfind('.').filter(|&d| d > 0 && d + 1 < name.len()) };
                // the name in pieces: the first plain word of the box in bold and the link's
                // colour, the extension a step dimmer (when the whole name fits)
                let hl = hl_query.and_then(|q| q.highlight(&name)).filter(|&(a, b)| a < b && name.is_char_boundary(a) && name.is_char_boundary(b));
                let dot = dot.filter(|_| p.theme_measure(Face::Ui, 13.0, &name) <= room);
                let mut cuts = vec![0, name.len()];
                cuts.extend(dot);
                cuts.extend(hl.into_iter().flat_map(|(a, b)| [a, b]));
                cuts.sort_unstable();
                cuts.dedup();
                let dim = if at_cursor && self.high_contrast { on_sel } else { pal.faint };
                let mut x = tx;
                for w in cuts.windows(2) {
                    let (a, b) = (w[0], w[1]);
                    let (face, colour) = if hl.is_some_and(|(s, e)| a >= s && b <= e) {
                        (Face::Semibold, if self.high_contrast || at_cursor { strong } else { ink.link })
                    } else if dot.is_some_and(|d| a >= d) {
                        (Face::Ui, dim)
                    } else {
                        (Face::Ui, strong)
                    };
                    x += p.theme_text(face, 13.0, x, cell.cy(), &name[a..b], colour, (tx + room - x).max(0.0));
                }
                p.restore(old);
            }
            if let Some(c) = c_size {
                table::draw_cell_text(p, self.table.cell(r, c), Align::Right, &crate::listing::size(ix.size(id)), strong);
            }
            if let (Some(c), Some(allocated)) = (c_alloc, place.alloc(id)) {
                table::draw_cell_text(p, self.table.cell(r, c), Align::Right, &crate::listing::size(allocated), strong);
            }
            if let Some(c) = c_modified {
                let when = ix.modified(id).map(fmt_time).unwrap_or_default();
                table::draw_cell_text(p, self.table.cell(r, c), Align::Left, &when, quiet);
            }
            if let Some(c) = c_folder {
                let folder = ix.path_of(id).parent().map(|f| f.display().to_string()).unwrap_or_default();
                let cell = self.table.cell(r, c);
                let folder = short_folder(p, &folder, (cell.w - 2.0 * table::CELL_PAD).max(0.0));
                table::draw_cell_text(p, cell, Align::Left, &folder, quiet);
            }
        }
        let helping = self.help_shown();
        if helping {
            self.paint_help(p, l, v);
        } else if !any_rows {
            self.paint_nothing(p, l);
        }
        p.restore(clip);
        if let Some((track, thumb)) = rows.thumb(l.rows).filter(|_| !helping) {
            scroll::draw_scrollbar(p, &pal, track, thumb, v.bar_active);
        }
        self.paint_suggestions(p, l, v.active);

        self.paint_strip(p, l, strip);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_single_selected_row_does_not_build_a_membership_table() {
        let hits = Hits { rows: vec![(0, 1), (0, 2), (0, 3)], ..Hits::default() };
        assert!(super::listed_for_mutation(&hits, [(0, 3), (0, 3)].into_iter()));
        assert!(!super::listed_for_mutation(&hits, [(0, 4)].into_iter()));
        assert!(hits.listed.get().is_none());
        assert!(!super::listed_for_mutation(&hits, [(0, 2), (0, 4)].into_iter()));
        assert!(hits.listed.get().is_some());
    }
    use super::*;

    fn page() -> Page {
        Page::new(true, false, &Settings::default(), false)
    }

    #[test]
    fn switching_to_a_proposal_review_paints_it_on_the_first_frame() {
        use mdshared_ui::anim::{Clock, ManualClock};
        use crate::tabs::Body;

        struct ReviewPage;
        impl Body for ReviewPage {
            fn shows_ai_proposals(&self) -> bool { true }
            fn paint(&mut self, p: &mut Painter, pane: Rect, _: &Frame) {
                p.fill(pane, [0xD0, 0x40, 0x20]);
            }
        }

        let mut pg = page();
        let mut looks = pg.looks.clone();
        assert!(looks.set("motion", "lively"));
        pg.set_looks(looks);
        let mut anim = Animator::new();
        pg.theme_style().apply_motion_policy(&mut anim);
        let clock = ManualClock::new();
        let view = View { w: 900.0, h: 600.0, active: true, maximized: false, caret_on: false, bar_active: false };
        let mut bmp = mdshared_text::Bitmap::new(view.w as u32, view.h as u32);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        for (ms, tab) in [(0, TREE_TAB), (1, ADVISOR_TAB), (2, CLEANERS_TAB)] {
            pg.tab = tab;
            if tab != TREE_TAB { pg.slots[tab] = crate::tabs::Slot::Built(Box::new(ReviewPage)); }
            clock.set(std::time::Duration::from_millis(ms));
            anim.begin_frame(clock.now());
            pg.paint_base(&mut Painter::new(&mut bmp, &mut gfx, 1.0), &view, Some(&mut anim));
            anim.end_frame();
            if tab != TREE_TAB {
                let pane = pg.lay(view.w, view.h).pane;
                // Sample near the top, where an incoming slide would leave the page ground.
                let at = (pane.y.ceil() as usize + 2) * bmp.width as usize + pane.cx() as usize;
                assert_eq!(&bmp.pixels[at * 4..at * 4 + 3], &[0x20, 0x40, 0xD0]);
            }
        }
    }

    #[test]
    fn search_strip_animates_same_label_buttons_independently() {
        use mdshared_ui::anim::{Clock, ManualClock, Policy};
        let mut page = page();
        let _style = theme_style::Style::from_picks(&page.looks, false, false).scope();
        let mut layout = page.lay(1000.0, 730.0);
        layout.note = Rect::new(0.0, 0.0, 700.0, 100.0);
        let lines = [
            StripLine { text: "Q:".into(), warning: false, button: Some(("Refresh", r"Q:\".into())) },
            StripLine { text: "R:".into(), warning: false, button: Some(("Refresh", r"R:\".into())) },
            StripLine::text("Show both drives".into()),
        ];
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(700, 110);
        let clock = ManualClock::new();
        let mut anim = Animator::new();
        anim.set_policy(Policy::Always);
        for hover in [None, Some(Hover::StripButton(0)), Some(Hover::StripButton(1))] {
            page.hover = hover;
            anim.begin_frame(clock.now());
            {
                let _motion = theme_style::motion_scope(Some(&mut anim));
                page.paint_strip(&mut Painter::new(&mut bmp, &mut gfx, 1.0), &layout, &lines);
            }
            assert_eq!(page.ui.strip_buttons.len(), 2);
            anim.end_frame();
            clock.advance_ms(30);
        }
    }

    #[test]
    fn search_strip_lists_excluded_fixed_drives_and_shared_read_failures() {
        let mut page = page();
        let off = r"Q:\".to_string();
        let on = r"R:\".to_string();
        let network = r"S:\".to_string();
        page.header.set_drives(vec![
            sprawl_shell::drives::Drive { root: off.clone(), label: "Off".into(), kind: 3 },
            sprawl_shell::drives::Drive { root: on.clone(), label: "On".into(), kind: 3 },
            sprawl_shell::drives::Drive { root: network.clone(), label: "Network".into(), kind: 4 },
        ], None);
        let _ = page.more.reconcile([on.clone()].into(), Default::default());
        let (tx, rx) = std::sync::mpsc::channel();
        let progress = sprawl_core::Progress::new();
        page.more.queue_read_for_test(on.clone(), Some(on.clone()), Some(progress), rx);
        assert!(page.strip_lines().iter().any(|line| line.text == format!("Reading {on} starting")));
        tx.send(Err("fixture access denied".into())).ok().unwrap();
        assert!(page.more.poll_reading(0));
        let lines = page.strip_lines();
        let failure = lines.iter().find(|l| l.warning).unwrap();
        assert_eq!(failure.text, format!("{on} could not be read: fixture access denied"));
        assert_eq!(failure.button, Some(("Try again", on.clone())));
        let note = &lines.last().unwrap().text;
        assert!(note.starts_with(&format!("Not included: {off}.")), "{note}");
        assert!(!note.contains(&on) && !note.contains(&network), "{note}");
    }

    #[test]
    fn the_layout_keeps_every_part_inside_the_window_at_the_first_and_the_least_size() {
        for (w, h) in [SIZE, MIN_SIZE] {
            for shown in [true, false] {
                let l = lay(w, h, shown, MapRoom::None);
                for r in [l.title, l.menu, l.tabs, l.filter, l.pane, l.field, l.help, l.recent, l.count, l.use_filter, l.map_button, l.delete, l.chips, l.scope, l.hint, l.header, l.rows, l.note, l.foot] {
                    assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= w + 0.01 && r.bottom() <= h + 0.01 && r.w > 0.0 && r.h > 0.0, "{r:?} in {w}x{h}");
                }
                assert_eq!(l.cards.h > 0.0, shown);
                assert_eq!((l.map_bar.h, l.map.h), (0.0, 0.0), "Search reserves no map viewport");
                assert!(l.filter.y >= l.tabs.y && l.filter.bottom() <= l.tabs.bottom() && l.pane.y >= l.tabs.bottom(), "the filter box sits in the tab row");
                assert!(l.recent.right() < l.use_filter.x, "the search row's two ends do not meet at {w}");
                assert!(l.rows.h >= 4.0 * ROW_H, "room for results at {h}");
            }
        }
    }

    #[test]
    fn the_count_line_says_what_was_found_or_why_nothing_was_searched_in_the_winui_front_ends_words() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-next-count").unwrap();
        std::fs::write(dir.path().join("a.bin"), vec![b'x'; 2048]).unwrap();
        let mut page = page();
        assert_eq!(page.count_line(), (String::new(), false), "an empty box says nothing");
        page.field.field_mut().set_text("a");
        assert_eq!(page.count_line().0, "Nothing to search yet");
        page.reading.push("X:\\".into());
        assert_eq!(page.count_line().0, "Reading...");
        page.reading.clear();
        page.places.push(Arc::new(crate::find::of_scan(Arc::new(sprawl_core::scan_auto(dir.path(), &sprawl_core::Progress::new()).unwrap()))));
        let found = crate::find::search(&page.places, "a", Default::default(), page.sort(), 1, &std::sync::atomic::AtomicBool::new(false)).unwrap();
        assert!(page.set_hits(found, 1));
        assert_eq!(page.count_line(), ("1 file, 2.0 KiB".into(), false));
        page.set_hits(Hits { gen: 2, ..Hits::default() }, 2);
        assert_eq!(page.count_line().0, "Nothing found");
        // a word the box cannot understand: nothing was searched, and the line points at the hint
        page.field.field_mut().set_text("dm:2026-13");
        page.ui.reads = sprawl_shell::search_reads::reads_for("dm:2026-13", std::time::SystemTime::now(), None, &Default::default());
        assert_eq!(page.count_line(), ("Nothing searched: a word can't be understood (see below the box)".into(), true));
        // the places are named in "Search in"
        assert_eq!(search_ui::scope_label(&page.places, 0), "this scan");
        assert_eq!(search_ui::scope_label(&page.places, 2), "this scan, 2 reading");
    }

    #[test]
    fn the_boxs_words_are_read_once_per_text_for_the_count_the_hint_the_chips_and_the_names() {
        let mut page = page();
        let text = "report ext:jpg";
        page.field.field_mut().set_text(text);
        page.ui.reads = sprawl_shell::search_reads::reads_for(text, std::time::SystemTime::now(), None, &Default::default());
        let fills = page.ui.fills.get();
        assert_eq!(page.count_line().0, "Nothing to search yet");
        assert_eq!(page.ui.fills.get(), fills + 1, "the count line takes the reading");
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(SIZE.0 as u32, SIZE.1 as u32);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        let v = View { w: SIZE.0, h: SIZE.1, active: true, maximized: false, caret_on: true, bar_active: false };
        page.paint(&mut p, &v, None);
        page.paint(&mut p, &v, None);
        let _ = page.count_line();
        assert_eq!(page.ui.fills.get(), fills + 1, "the hint, the chips and the names take the same reading");
        assert_eq!(page.parsed().lit, search_query::lit(text));
        assert_eq!(page.parsed().hint, sprawl_shell::search_logic::search_hint(&page.ui.reads));
        // new words: read once more
        page.field.field_mut().set_text("report");
        page.ui.reads = sprawl_shell::search_reads::reads_for("report", std::time::SystemTime::now(), None, &Default::default());
        page.paint(&mut p, &v, None);
        let _ = page.count_line();
        assert_eq!(page.ui.fills.get(), fills + 2);
    }

    #[test]
    fn a_run_of_results_is_picked_either_way_round_and_only_it() {
        let mut page = page();
        page.hits.rows = (0..6).map(|i| (0, i)).collect();
        page.pick_run(1, 3);
        assert_eq!(page.picks.len(), 3);
        assert!((1..=3).all(|i| page.picks.contains(&(0, i))));
        page.pick_run(5, 4);
        assert_eq!(page.picks, [(0, 4), (0, 5)].into_iter().collect());
    }

    #[test]
    fn the_header_names_the_sort_and_an_old_answer_is_dropped() {
        let mut page = page();
        assert_eq!(page.sort(), (By::Size, true));
        page.table.toggle_sort(1);
        assert_eq!(page.sort().0, By::Name);
        assert!(!page.set_hits(Hits { gen: 3, ..Hits::default() }, 4));
        assert!(page.set_hits(Hits { gen: 4, ..Hits::default() }, 4));
    }

    #[test]
    fn sort_by_takes_the_column_once_and_reverse_order_turns_it_round() {
        let mut page = page();
        assert!(!page.sort_by(COL_SIZE), "sorted by size as it opens");
        assert!(page.sort_by(COL_NAME));
        assert_eq!(page.sort(), (By::Name, false));
        page.sort_reverse();
        assert_eq!(page.sort(), (By::Name, true));
        assert!(page.sort_by(COL_MODIFIED));
        assert_eq!(page.sort(), (By::Modified, true));
    }

    #[test]
    fn the_menus_are_frosted_and_take_a_new_copy_only_when_told_the_page_under_them_changed() {
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(SIZE.0 as u32, SIZE.1 as u32);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        let v = View { w: SIZE.0, h: SIZE.1, active: true, maximized: false, caret_on: true, bar_active: false };
        let mut page = page();
        assert!(page.strip.is_joined() && menu_look().glass.is_some());
        page.paint(&mut p, &v, None);
        assert!(page.menu_bounds().is_none());
        page.strip.open_menu(0);
        let l = page.lay(v.w, v.h);
        page.col_menu = Some(Menu::new(page.table.column_menu("Reset columns", |c| c), l.header.cx(), l.header.bottom(), false).with_look(menu_look()));
        let taken = |page: &Page| (page.strip.cascade().and_then(|c| c.menu(0)).map(|m| m.glass_taken()), page.col_menu.as_ref().map(|m| m.glass_taken()));
        page.paint(&mut p, &v, None);
        page.paint(&mut p, &v, None);
        assert_eq!(taken(&page), (Some(1), Some(1)), "one copy while nothing under the menus changes");
        let bounds = page.menu_bounds().expect("menus are open");
        let (bar, columns) = (page.strip.cascade().and_then(|c| c.menu(0)).map(|m| m.rect()).unwrap(), page.col_menu.as_ref().map(|m| m.rect()).unwrap());
        for r in [bar, columns, page.strip.tab_rect(0)] {
            assert!(bounds.x <= r.x && bounds.y <= r.y && bounds.right() >= r.right() && bounds.bottom() >= r.bottom(), "{r:?} in {bounds:?}");
        }
        // the page changes under them: the stamp says so, and the menus take a new copy
        let before = page.under_stamp(&v);
        assert_eq!(before, page.under_stamp(&v));
        page.said = Some("Copied the path.".into());
        assert_ne!(before, page.under_stamp(&v));
        page.under_changed();
        page.paint(&mut p, &v, None);
        assert_eq!(taken(&page), (Some(2), Some(2)));
    }

    #[test]
    fn the_stamp_of_the_page_under_the_menus_follows_what_is_drawn_there() {
        let v = View { w: SIZE.0, h: SIZE.1, active: true, maximized: false, caret_on: true, bar_active: false };
        let mut page = page();
        let mut last = page.under_stamp(&v);
        let mut differs = |page: &Page, v: &View, what: &str| {
            let now = page.under_stamp(v);
            assert_ne!(now, last, "{what}");
            last = now;
        };
        differs(&page, &View { w: v.w - 1.0, ..v }, "the window's size");
        differs(&page, &View { caret_on: false, ..v }, "the caret's blink");
        differs(&page, &View { active: false, ..v }, "the window losing the keyboard");
        differs(&page, &View { bar_active: true, ..v }, "the scroll bar lit");
        page.set_hits(Hits { gen: 1, ..Hits::default() }, 1);
        differs(&page, &v, "an answer");
        page.scroll = 56.0;
        differs(&page, &v, "the list scrolled");
        page.hover = Some(Hover::Row(3));
        differs(&page, &v, "a row lit");
        page.tab = 0;
        differs(&page, &v, "another tab");
        page.reading.push("C:".into());
        differs(&page, &v, "a place being read");
        page.sort_reverse();
        differs(&page, &v, "the sort");
        page.field.field_mut().set_text("a");
        differs(&page, &v, "the box's text");
        page.set_theme(false, false);
        differs(&page, &v, "the theme");
        page.set_switch("oHeader", false);
        differs(&page, &v, "the header hidden");
        page.filter.field_mut().set_text("*.mp4");
        differs(&page, &v, "the filter's text");
        page.tree = Some(Arc::new(Tree { nodes: vec![sprawl_core::Node::default()], ..Tree::default() }));
        differs(&page, &v, "a scan on screen");
        page.header.status = "Scan stopped.".into();
        differs(&page, &v, "the status line");
        // the units, on Search and on a tab with no page (its footer shows the scan's size)
        page.set_units("uB");
        differs(&page, &v, "the units on Search");
        page.tab = 2;
        differs(&page, &v, "a placeholder tab");
        page.set_units("uKB");
        differs(&page, &v, "the units under a placeholder");
        page.tab = SEARCH_TAB;
        differs(&page, &v, "Search again");
        // a box's caret and selection
        page.field.field_mut().select_all();
        differs(&page, &v, "the box's selection");
        // one tick moved to another row: as many ticks as before, drawn elsewhere
        page.set_hits(Hits { gen: 2, rows: vec![(0, 1), (0, 2)], ..Hits::default() }, 2);
        page.toggle_pick(0);
        differs(&page, &v, "a tick");
        page.toggle_pick(0);
        page.toggle_pick(1);
        assert_eq!(page.picks.len(), 1);
        differs(&page, &v, "the tick on another row");
        // a column's title being moved along the header
        let l = page.lay(v.w, v.h);
        page.table.layout(l.rows.w - 12.0);
        let title = page.table.cell(l.header, page.table.index_of(COL_SIZE).unwrap());
        assert!(page.table.press_movable(l.header, title.cx(), title.cy()).is_some());
        page.table.drag_to(l.header, title.cx() + 60.0, title.cy());
        assert!(page.table.moving().is_some());
        differs(&page, &v, "a title picked up");
        page.table.drag_to(l.header, title.cx() + 90.0, title.cy());
        differs(&page, &v, "the title moved on");
    }

    #[test]
    fn an_empty_answer_gives_the_keyboard_back_to_the_box_only_from_searchs_own_rows() {
        let mut page = page();
        let mut gen = 0;
        let mut empty = |page: &mut Page| {
            gen += 1;
            assert!(page.set_hits(Hits { gen, ..Hits::default() }, gen));
        };
        page.focus = Focus::Rows;
        empty(&mut page);
        assert_eq!(page.focus, Focus::Field, "Search's rows had it");
        page.focus = Focus::Filter;
        empty(&mut page);
        assert_eq!(page.focus, Focus::Filter, "the filter box keeps it");
        for tab in [TREE_TAB, FILES_TAB] {
            page.tab = tab;
            page.focus = Focus::Rows;
            empty(&mut page);
            assert_eq!(page.focus, Focus::Rows, "{}'s rows keep it", TABS[tab]);
        }
    }

    #[test]
    fn the_pages_copy_of_the_settings_records_switches_and_units_and_stages_no_write() {
        let mut page = page();
        page.set_switch("oHeader", false);
        page.set_switch("oAuto", true);
        // (Sizes in goes through the same remember; not set here, as the unit is the views'
        // global, which other tests read)
        assert_eq!((page.settings.bool("oHeader"), page.settings.bool("oAuto")), (Some(false), Some(true)));
        assert!(!page.settings.has_pending(), "the writer writes the file; this copy only reads");
    }

    #[test]
    fn searchs_count_line_writes_its_size_in_the_unit_sizes_in_has() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-next-count").unwrap();
        std::fs::write(dir.path().join("a.bin"), vec![b'x'; 2048]).unwrap();
        let mut page = page();
        page.places.push(Arc::new(crate::find::scan(dir.path(), &[]).unwrap()));
        page.field.field_mut().set_text("a.bin");
        assert!(page.set_hits(Hits { gen: 1, files: 1, bytes: 2048, ..Hits::default() }, 1));
        crate::listing::set_units("uB");
        assert_eq!(page.count_line().0, "1 file, 2,048");
        page.set_units("uKB");
        assert_eq!(page.count_line().0, "1 file, 2.0 KiB");
    }

    #[test]
    fn a_row_menu_closes_when_the_rows_it_was_opened_on_are_replaced() {
        use crate::rowmenu::Target;
        let mut page = page();
        let menu = |surface| Some(RowMenu::new(Target { surface, paths: vec![crate::row_action::RowPath::new(r"C:\old".into(), None)], picked: 1, on_scan: surface != Surface::Search, search: None, tile: None }, 10.0, 10.0, menu_look(), false, true));
        for surface in [Surface::Tree, Surface::Files] {
            page.row_menu = menu(surface);
            page.set_hits(Hits { gen: 1, ..Hits::default() }, 1);
            assert!(page.row_menu.is_some(), "a new search answer leaves a view's menu open");
            page.tree_changed();
            assert!(page.row_menu.is_none(), "a new scan or filter closes {surface:?}'s menu");
        }
        // a new scan or filter changes the places the results were searched in: a menu on a result closes too
        page.row_menu = menu(Surface::Search);
        page.tree_changed();
        assert!(page.row_menu.is_none(), "a new scan closes a menu on a result");
        page.row_menu = menu(Surface::Search);
        assert!(!page.set_hits(Hits { gen: 1, ..Hits::default() }, 2) && page.row_menu.is_some(), "an old answer changes nothing");
        assert!(page.set_hits(Hits { gen: 2, ..Hits::default() }, 2));
        assert!(page.row_menu.is_none(), "a new answer closes a menu on a result");
    }

    #[test]
    fn search_column_preferences_apply_live_and_on_restart() {
        let mut settings = Settings::default();
        settings.remember("searchColsHidden", "size,folder");
        let mut page = Page::new(true, false, &settings, false);
        assert_eq!(search_columns_hidden(&page.table), "size,folder");
        assert_eq!(page.sort(), (By::Name, false));
        let name = page.table.index_of(COL_NAME).unwrap();
        assert!(page.table.is_shown(name));
        settings.remember("searchColsHidden", "alloc,modified");
        page.apply_saved(&settings, &["searchColsHidden"]);
        assert_eq!(search_columns_hidden(&page.table), "alloc,modified");
        settings.remember("searchColsHidden", "");
        page.apply_saved(&settings, &["searchColsHidden"]);
        assert_eq!(search_columns_hidden(&page.table), "");
    }

    #[test]
    fn name_and_the_ticks_cannot_be_hidden_and_the_columns_come_back_from_the_saved_line() {
        let mut page = page();
        let k = |id| page.table.index_of(id).unwrap();
        let (name, tick, folder, modified, size) = (k(COL_NAME), k(COL_TICK), k(COL_FOLDER), k(COL_MODIFIED), k(COL_SIZE));
        assert!(!page.table.can_hide(name) && !page.table.can_hide(tick));
        assert!(page.table.set_shown(modified, false));
        assert!(page.table.move_before(folder, Some(size)));
        let line = page.table.to_setting();
        let mut s = Settings::default();
        s.set(TABLE_KEY, &line);
        let again = Page::new(true, false, &s, false);
        assert!(!again.table.is_shown(modified));
        assert_eq!(again.table.shown().collect::<Vec<_>>(), [tick, name, folder, size, again.table.index_of(COL_ALLOC).unwrap()]);
        assert_eq!(again.table.to_setting(), line);
    }
}
