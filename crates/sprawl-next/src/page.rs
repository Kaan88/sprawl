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

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use mdshared_ui::anim::Animator;
use mdshared_ui::check::Tick;
use mdshared_ui::chrome::{self, WinButton};
use mdshared_ui::controls::button::{self, Kind};
use mdshared_ui::controls::checkbox::State as TickState;
use mdshared_ui::controls::chip::{self, Chip};
use mdshared_ui::controls::field::{self, FramedField};
use mdshared_ui::controls::{icon_button, ChoiceLook};
use mdshared_ui::gfx::{Face, Painter, Rect, Rgb};
use mdshared_ui::glyph;
use mdshared_ui::menu::{Glass, Menu};
use mdshared_ui::menu_strip::{self, MenuStrip};
use mdshared_ui::press::Armed;
use mdshared_ui::rows::{Nav, Rows};
use mdshared_ui::scroll;
use mdshared_ui::segments::{self, Segment, UnderlineState};
use mdshared_ui::table::{self, Align, Column, ColumnChoice, HeaderHit, HeaderStyle, RowState, Selection, Sort, SortMark, Table};
use mdshared_ui::textfield::FieldInput;
use mdshared_ui::theme::Palette;
use sprawl_core::compact::SortBy;
use sprawl_core::{Tree, ROOT};
use sprawl_shell::format::{fmt_time, thousands};
use sprawl_shell::search_query::{self, CHIPS};
use sprawl_shell::settings::Settings;

use crate::find::{Hits, Place};
use crate::header::{self, Header};
use crate::look::{self, Ink};
use crate::menus::{self, Cmd, Ticks, COL_FOLDER, COL_MODIFIED, COL_NAME, COL_SIZE, COL_TICK};
use crate::rowmenu::{RowMenu, Surface};
use crate::tabs::{self, Frame, Slot};

/// The window's title before a scan is on screen, as the WinUI front end's.
pub const TITLE: &str = "Sprawl";
/// The window's first size and its least, logical px (the port mockup's window).
pub const SIZE: (f32, f32) = (1360.0, 860.0);
pub const MIN_SIZE: (f32, f32) = (900.0, 560.0);

/// The tab row, in the WinUI front end's order (the About tab it hides is left out). Only
/// Search has a page in this build; the others are slots (`tabs.rs`).
pub const TABS: [&str; 5] = ["Tree View", "File View", "Advisor", "Cleaners", "Search"];
pub const SEARCH_TAB: usize = 4;
/// Tree View's and File View's tabs.
pub const TREE_TAB: usize = 0;
pub const FILES_TAB: usize = 1;
/// The Cleaners tab, in `TABS`.
pub const CLEANERS_TAB: usize = 3;
/// A result row's height, logical px.
pub const ROW_H: f32 = 28.0;
/// The height of the controls in the search row.
const CTL_H: f32 = field::HEIGHT;
/// The filter box's width at the tab row's right end, and its placeholder, the WinUI front end's.
const FILTER_W: f32 = 340.0;
const FILTER_HINT: &str = "Filter: *.mp4;  node_modules;  *\\cache\\*";
/// The footer's line before anything else is said there.
const FOOT_TIP: &str = "Preview of the port: the map, Advisor and Cleaners come next. Nothing here deletes, renames or moves a file.";
/// The settings key of the results table's columns: widths, sort, order and the hidden ones,
/// as the toolkit's table writes them. A key of this front end's own, so the WinUI front end's
/// `searchColsHidden` is left as it is.
pub const TABLE_KEY: &str = "nextSearchColumns";

/// Sprawl's icons, as code points of Windows' icon font (the WinUI front end's own).
pub mod icon {
    pub const SEARCH: char = '\u{E721}';
    pub const RECENT: char = '\u{E81C}';
    pub const MAP: char = '\u{E80A}';
    pub const FILE: char = '\u{E7C3}';
    pub const FOLDER: char = '\u{E8B7}';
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
    look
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

/// Under the search box: the words the box understands, in short (the full list is the WinUI
/// front end's "?" button, not built here yet).
const HINT: &str = "Type part of a name.  \\folder\\ keeps to a folder,  >1gb to a size,  ext:mp4 to a type.  Down goes to the results, Esc comes back here.";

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
    /// The filter box's clear button.
    FilterClear,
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
    pub use_filter: Rect,
    /// The Search page's Map button.
    pub map_button: Rect,
    pub chips: Rect,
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
    /// No map (the Advisor, Cleaners and Search; Tree View and File View before any scan).
    None,
    /// The map's bar alone (Options > Show > Map off).
    Bar,
    /// The bar and the map.
    Map,
}

/// Where everything is for a window `w` by `h`, with the header cards shown or not and the map
/// as `room` says: the pane and the map share the room under the tabs as 1.0.16's rows do
/// (1.5 to 1.25), with the map's bar between them.
pub fn lay(w: f32, h: f32, show_header: bool, room: MapRoom) -> Lay {
    let title = Rect::new(0.0, 0.0, w, chrome::TITLE_H);
    let menu = Rect::new(0.0, title.bottom(), w, menu_strip::HEIGHT);
    let cards = Rect::new(0.0, menu.bottom(), w, if show_header { header::ROW_H } else { 0.0 });
    let tabs = Rect::new(0.0, cards.bottom(), w, segments::UNDERLINE_H);
    let filter = Rect::new((w - 20.0 - FILTER_W).max(0.0), tabs.cy() - field::HEIGHT / 2.0, FILTER_W, field::HEIGHT);
    let foot = Rect::new(0.0, h - 30.0, w, 30.0);
    let top = tabs.bottom() + 2.0;
    let all = (foot.y - 4.0 - top).max(0.0);
    let (pane_h, map_h) = match room {
        MapRoom::None => (all, 0.0),
        MapRoom::Bar => ((all - crate::map::BAR_H).max(0.0), 0.0),
        MapRoom::Map => {
            let rest = (all + 2.0 - crate::map::BAR_H).max(0.0);
            let pane_h = (rest * 1.5 / (1.5 + crate::map::SHARE)).round();
            (pane_h, rest - pane_h)
        }
    };
    let pane = Rect::new(20.0, top, (w - 40.0).max(0.0), pane_h);
    let map_bar = if room == MapRoom::None { Rect::new(20.0, pane.bottom(), (w - 40.0).max(0.0), 0.0) } else { Rect::new(20.0, pane.bottom(), (w - 40.0).max(0.0), crate::map::BAR_H) };
    let map = Rect::new(20.0, map_bar.bottom(), (w - 40.0).max(0.0), map_h);
    let x = pane.x + 16.0;
    let field_w = (pane.w * 0.4).clamp(260.0, 520.0);
    let field = Rect::new(x, pane.y + 12.0, field_w, CTL_H);
    let help = Rect::new(field.right() + 8.0, field.y, CTL_H, CTL_H);
    let recent = Rect::new(help.right() + 8.0, field.y, CTL_H, CTL_H);
    let map_button = Rect::new(pane.right() - 16.0 - 78.0, field.y, 78.0, CTL_H);
    let use_filter = Rect::new(map_button.x - 8.0 - 112.0, field.y, 112.0, CTL_H);
    let chips = Rect::new(x, field.bottom() + 8.0, (pane.w - 32.0).max(0.0), chip::HEIGHT);
    let hint = Rect::new(x, chips.bottom() + 6.0, (pane.w - 32.0).max(0.0), 18.0);
    let header = Rect::new(pane.x + 1.0, hint.bottom() + 8.0, (pane.w - 2.0).max(0.0), table::HEADER_H);
    let note = Rect::new(pane.x + 1.0, pane.bottom() - 33.0, (pane.w - 2.0).max(0.0), 32.0);
    let rows = Rect::new(header.x, header.bottom(), header.w, (note.y - header.bottom()).max(0.0));
    Lay { title, menu, cards, tabs, filter, pane, field, help, recent, use_filter, map_button, chips, hint, header, rows, note, foot, map_bar, map }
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

pub struct Page {
    pub dark: bool,
    pub high_contrast: bool,
    pub pal: Palette,
    pub ink: Ink,
    /// Windows' icon font is there: Sprawl's icons are drawn from it, else the toolkit's own.
    pub icon_face: bool,
    pub strip: MenuStrip<Cmd>,
    /// The tab shown, and where each tab was drawn last (the tabs are measured by the painter).
    pub tab: usize,
    pub tab_rects: Vec<Rect>,
    pub field: FramedField,
    pub input: FieldInput,
    pub table: Table,
    /// The header's menu of columns, while it is open.
    pub col_menu: Option<Menu<ColumnChoice>>,
    pub scroll: f32,
    pub places: Vec<Arc<Place>>,
    /// The places still being read, by name.
    pub reading: Vec<String>,
    /// The places that could not be read: (name, why).
    pub failed: Vec<(String, String)>,
    pub hits: Hits,
    /// A search is running: the rows on screen are the last answer's.
    pub searching: bool,
    pub focus: Focus,
    /// The row the keyboard is on.
    pub cursor: Option<usize>,
    /// The rows ticked, as (place, item).
    pub picks: HashSet<(u32, u32)>,
    pub hover: Option<Hover>,
    /// The left press now held on a caption button or a tab.
    pub armed: Armed<Hover>,
    /// What the last command had to say, shown in the footer until the next one.
    pub said: Option<String>,
    logo: Option<mdshared_text::image::Image>,
    /// The settings as read at start, with this build's own switches kept up to date: the
    /// menus' ticks are made from them.
    pub settings: Settings,
    /// The three header cards, and whether they are shown (Options > Show > Header).
    pub header: Header,
    pub show_header: bool,
    /// The filter box at the tab row's right, and its input state (its edit menu, the input
    /// method).
    pub filter: FramedField,
    pub filter_input: FieldInput,
    /// Each tab's body, in the order of [`TABS`].
    pub slots: Vec<Slot>,
    /// The count pill each tab shows, when its page has one to show (the Advisor's findings,
    /// the Cleaners' cleaners; those pages bring them).
    pub counts: [Option<u64>; 5],
    /// The row menu, while it is open.
    pub row_menu: Option<RowMenu>,
    /// The scan on screen, whole, and the filter box's view of it while a filter is on (its
    /// pattern with it).
    pub tree: Option<Arc<Tree>>,
    pub filtered: Option<(String, Arc<Tree>)>,
    /// When the scan on screen began to be read (for a CSV, when the file was written, if
    /// earlier): a clean-up leaves alone anything newer (the WinUI front end's `scan_began`).
    pub began: Option<std::time::SystemTime>,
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
    /// The page's draw revision: counts the changes [`under_stamp`](Self::under_stamp) does not
    /// read itself (which results are ticked, a box's caret, selection and input method, a
    /// switch or unit changed), bumped by [`touch`](Self::touch).
    rev: u64,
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
            Column::new(COL_MODIFIED, "Modified", 140.0).min(110.0),
            Column::new(COL_FOLDER, "Folder", 440.0).min(160.0).flex(2.0),
        ])
        .with_pinned(&[COL_TICK, COL_NAME]);
        table.set_sort(Some(Sort { column: COL_SIZE, descending: true }));
        if let Some(saved) = settings.get(TABLE_KEY) {
            table.apply_setting(saved);
        }
        let logo = mdshared_text::image::decode(include_bytes!("../../../assets/sprawl-256.png"), mdshared_text::image::Limits::new(256, 256 * 256)).ok();
        let ticks = Ticks::from(settings);
        let mut strip = MenuStrip::new(vec![menus::file(), menus::options(settings, ticks), menus::help(settings)]).with_menu_look(menu_look()).joined(true);
        // the views' tables and the map share the scans prepared for the tree on screen
        let cache = crate::views_body::ScanCache::shared();
        let mut map = crate::map::MapView::new(cache.clone());
        map.apply_settings(settings);
        strip.set_high_contrast(high_contrast);
        let (pal, ink) = look::page_colors(dark, high_contrast);
        Page {
            dark,
            high_contrast,
            pal,
            ink,
            icon_face,
            strip,
            tab: SEARCH_TAB,
            tab_rects: Vec::new(),
            field,
            input: FieldInput::new().menu_look(menu_look()),
            table,
            col_menu: None,
            scroll: 0.0,
            places: Vec::new(),
            reading: Vec::new(),
            failed: Vec::new(),
            hits: Hits::default(),
            searching: false,
            focus: Focus::Field,
            cursor: None,
            picks: HashSet::new(),
            hover: None,
            armed: Armed::new(),
            said: None,
            logo,
            settings: settings.clone(),
            header: Header::new(ticks.auto_scan),
            show_header: ticks.header,
            filter: FramedField::new().with_placeholder(FILTER_HINT).with_undo(),
            filter_input: FieldInput::new().menu_look(menu_look()),
            slots: tabs::slots_with(settings, policy, cache),
            counts: [None; 5],
            row_menu: None,
            tree: None,
            filtered: None,
            began: None,
            scan_id: 0,
            held: false,
            filtering: None,
            title: TITLE.into(),
            map,
            rev: 0,
        }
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
        let ticks = Ticks::from(settings);
        self.show_header = ticks.header;
        self.header.auto_scan = ticks.auto_scan;
        self.settings = settings.clone();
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
        let ticks = Ticks::from(settings);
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
        if has(crate::tree_view::COLUMNS_KEY) || has(crate::file_view::COLUMNS_KEY) {
            for slot in &mut self.slots {
                if let Some(body) = slot.body() {
                    body.apply_settings(settings);
                }
            }
        }
        // the Cleaners page's own: privacy cleaners shown (its folders are read again), the
        // usual ticks put back, the Recycle Bin for the user's own files
        if has(sprawl_advisor::privacy::SETTING) || has(crate::cleaners_page::USUAL_TICKS_KEY) || has("recycleOwn") {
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

    fn options_menu(&mut self) {
        let ticks = Ticks { header: self.show_header, auto_scan: self.header.auto_scan, types: self.settings.bool("oTypes").unwrap_or(true) };
        self.strip.set_menu(1, menus::options(&self.settings, ticks));
    }

    /// Where everything is now, for a window `w` by `h`.
    pub fn lay(&self, w: f32, h: f32) -> Lay {
        let mut l = lay(w, h, self.show_header, self.map_room());
        // Cleaners has a bar of its own and takes the room otherwise reserved for the footer.
        if self.slots.get(self.tab).is_some_and(|s| s.hides_footer()) {
            l.pane.h = (h - 10.0 - l.pane.y).max(0.0);
            l.foot = Rect::new(0.0, h, w, 0.0);
        }
        l
    }

    /// What of the map the tab shows (1.0.16's `map_room`): none on the Advisor and Cleaners,
    /// nor on Search (whose own Map button is not in the port yet), nor on Tree View and File
    /// View before anything is scanned or scanning (1.0.16's welcome page is there); the bar
    /// alone while Options > Show > Map is off.
    pub fn map_room(&self) -> MapRoom {
        let views = self.tab == TREE_TAB || self.tab == FILES_TAB;
        if !views || (self.tree.is_none() && self.header.job.is_none()) {
            return MapRoom::None;
        }
        if self.map.shown {
            MapRoom::Map
        } else {
            MapRoom::Bar
        }
    }

    /// The tree on screen was replaced (a new scan, a filter on or off): every built body is told,
    /// and a row menu open on a view's rows closes, since its rows are of the old tree.
    pub fn tree_changed(&mut self) {
        if self.row_menu.as_ref().is_some_and(|m| m.target.surface != Surface::Search) {
            self.row_menu = None;
        }
        let shown = self.shown_tree().cloned();
        self.map.tree_changed(shown.as_ref(), self.header.job.is_some());
        self.map.filter = self.filtered.as_ref().map(|(filter, _)| filter.clone()).unwrap_or_default();
        for slot in &mut self.slots {
            if let Some(body) = slot.body() {
                body.tree_changed(shown.as_ref());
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
        (self.pal, self.ink) = look::page_colors(dark, high_contrast);
        self.strip.set_high_contrast(high_contrast);
    }

    /// The Search page is the one shown.
    pub fn on_search(&self) -> bool {
        self.tab == SEARCH_TAB
    }

    /// What the results are sorted by, from the table's header.
    pub fn sort(&self) -> (SortBy, bool) {
        let s = self.table.sort().unwrap_or(Sort { column: COL_SIZE, descending: true });
        let by = match s.column {
            COL_NAME => SortBy::Name,
            COL_MODIFIED => SortBy::Modified,
            COL_FOLDER => SortBy::Folder,
            _ => SortBy::Size,
        };
        (by, s.descending)
    }

    /// Options, Sort by: the column with this id, biggest or newest first for sizes and
    /// dates and A to Z for the rest. False when the table is sorted that way already.
    pub fn sort_by(&mut self, column: u32) -> bool {
        let to = Sort { column, descending: matches!(column, COL_SIZE | COL_MODIFIED) };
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

    /// The rows' geometry in `area` (the layout's `rows`).
    pub fn rows(&self, area: Rect) -> Rows {
        let mut r = Rows::new(ROW_H, area.h, self.hits.rows.len());
        r.scroll = r.clamp_scroll(self.scroll);
        r
    }

    /// A new answer: the rows change, so the place in the list, the keyboard's row, the ticks
    /// and a row menu open on a result are for the old ones and go. An answer to an older search
    /// is dropped (false).
    pub fn set_hits(&mut self, hits: Hits, newest: u64) -> bool {
        if hits.gen != newest {
            return false;
        }
        if self.row_menu.as_ref().is_some_and(|m| m.target.surface == Surface::Search) {
            self.row_menu = None;
        }
        self.hits = hits;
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

    /// The full paths a command acts on: the ticked rows in the order on screen, or with none
    /// ticked the keyboard's row. At most `most` of them.
    pub fn target_paths(&self, most: usize) -> Vec<std::path::PathBuf> {
        let path = |&(k, id): &(u32, u32)| self.places.get(k as usize).map(|p| p.ix.path_of(id));
        if self.picks.is_empty() {
            return self.cursor.and_then(|c| self.hits.rows.get(c)).and_then(path).into_iter().collect();
        }
        self.hits.rows.iter().filter(|r| self.picks.contains(r)).filter_map(path).take(most).collect()
    }

    /// The bytes of the ticked files (a ticked folder's total is not added to its files').
    fn picked_bytes(&self) -> u64 {
        self.picks.iter().filter_map(|&(k, id)| self.places.get(k as usize).map(|p| if p.ix.is_dir(id) { 0 } else { p.ix.size(id) })).sum()
    }

    /// The line beside the search buttons: what was found, or why nothing can be.
    fn count_line(&self) -> (String, bool) {
        if let Some(e) = &self.hits.error {
            return (e.clone(), true);
        }
        if self.field.text().trim().is_empty() {
            return (String::new(), false);
        }
        if self.places.is_empty() {
            return (if self.reading.is_empty() { "Nothing to search yet".into() } else { "Reading...".into() }, false);
        }
        let plural = |n: u64| if n == 1 { "" } else { "s" };
        let (f, d) = (self.hits.files, self.hits.folders);
        let text = match (f, d) {
            (0, 0) if self.searching => "Searching...".to_string(),
            (0, 0) => "Nothing found".to_string(),
            (f, 0) => format!("{} file{}, {}", thousands(f), plural(f), crate::listing::size(self.hits.bytes)),
            (0, d) => format!("{} folder{}", thousands(d), plural(d)),
            (f, d) => format!("{} file{} ({}), {} folder{}", thousands(f), plural(f), crate::listing::size(self.hits.bytes), thousands(d), plural(d)),
        };
        (text, false)
    }

    /// The names of the places searched, for "Search in".
    fn places_line(&self) -> String {
        let mut names: Vec<String> = self.places.iter().map(|p| p.root.display().to_string()).collect();
        names.extend(self.reading.iter().map(|r| format!("{r} (reading)")));
        if names.is_empty() {
            "nothing yet".into()
        } else {
            names.join(",  ")
        }
    }

    /// The line at the foot of the pane: where the results come from.
    fn note_line(&self) -> String {
        if let Some((name, why)) = self.failed.first() {
            return format!("Couldn't read {name}: {why}");
        }
        if !self.reading.is_empty() {
            return format!("Reading {}...  The box takes your typing meanwhile, and the results fill in when it is read.", self.reading.join(", "));
        }
        if self.places.is_empty() {
            return "No scan to search yet. This preview searches a folder given to it at start (sprawl-next <folder>), or Sprawl's saved scans when scan history is on.".into();
        }
        let parts: Vec<String> = self
            .places
            .iter()
            .map(|p| {
                let unread = if p.errors > 0 { format!(", {} unreadable", thousands(p.errors)) } else { String::new() };
                match p.saved {
                    Some(t) => format!("Results on {} come from its saved scan of {} ({} items{unread}).", p.root.display(), fmt_time(t), thousands(p.items())),
                    None => format!("{} was read at start ({} items{unread}).", p.root.display(), thousands(p.items())),
                }
            })
            .collect();
        parts.join("  ")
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
        let window = Rect::new(0.0, 0.0, v.w, v.h);
        let l = self.lay(v.w, v.h);
        if let Some(menu) = self.strip.cascade_mut() {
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
        let field = |input: &FieldInput| input.menu_open().then(|| input.edit_menu_bounds().unwrap_or_default());
        [strip, columns, rows, body, drives, map, field(&self.input), field(&self.filter_input)]
            .into_iter().flatten().reduce(|a, b| if a.w <= 0.0 || b.w <= 0.0 { Rect::default() } else { join(a, b) })
    }

    /// The page under the open menus is about to be drawn with something changed: each menu
    /// takes a new blurred copy of it at its next draw (the toolkit's `under_changed`).
    pub fn under_changed(&mut self) {
        self.strip.under_changed();
        if let Some(menu) = &mut self.col_menu {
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
        let title = self.lay(v.w, v.h).title;
        p.fill(title, pal.title);
        let logo = Rect::new(14.0, (title.h - 18.0) / 2.0, 18.0, 18.0);
        if let Some(img) = &self.logo {
            p.image(&img.rgba, img.width, img.height, logo, 0.0, 1.0);
        }
        let title_ink = if v.active { pal.muted } else { pal.faint };
        p.text(Face::Ui, 12.0, logo.right() + 10.0, title.cy(), &self.title, title_ink, (v.w - 220.0).max(0.0));
        if !chrome::NATIVE_FRAME {
            for b in [WinButton::Min, WinButton::Max, WinButton::Close] {
                let t = Hover::Caption(b);
                chrome::draw_win_button(p, &pal, b, caption(v.w, b), v.maximized, self.hover == Some(t), self.armed.shows_pressed(&t, self.hover.as_ref()));
            }
        }
    }

    /// Draws the whole window. Everything is painted every time; the painter's clip cuts it to
    /// the frame's damage. With an animator the tab row's line slides to a newly picked tab;
    /// without one (a picture) it is drawn at rest. The map's 3D frame is the last one read back
    /// ([`paint_map_picture`](Self::paint_map_picture)); the window places its composition
    /// layer there instead, between [`paint_base`](Self::paint_base) and
    /// [`paint_over`](Self::paint_over).
    pub fn paint(&mut self, p: &mut Painter, v: &View, anim: Option<&mut Animator>) {
        self.paint_base(p, v, anim);
        self.paint_map_picture(p, v);
        self.paint_over(p, v);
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
        let (pal, ink) = (self.pal, self.ink);
        let l = self.lay(v.w, v.h);
        let window = Rect::new(0.0, 0.0, v.w, v.h);
        p.fill(window, pal.page);

        self.paint_title(p, v);

        // the menu bar's titles (its open menu is drawn last)
        self.strip.layout(p, l.menu);
        menu_strip::draw_bar(p, &pal, &self.strip);

        // the header cards; their bar runs on the animator while a scan reads
        let mut anim = anim;
        if self.show_header {
            let pressed = self.armed.held().copied().filter(|_| self.armed.held() == self.hover.as_ref());
            let look = header::Look { pal, ink, high_contrast: self.high_contrast, icon_face: self.icon_face, hover: self.hover, pressed, now: Instant::now() };
            self.header.paint(p, l.cards, &look, anim.as_deref_mut(), self.logo.as_ref());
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
        let state = UnderlineState { selected: Some(self.tab), hovered: tab_of(self.hover), pressed: tab_of(self.armed.held().copied()).filter(|_| self.armed.held() == self.hover.as_ref()), focused: None };
        let row = Rect::new(l.tabs.x, l.tabs.y, (l.filter.x - 16.0 - l.tabs.x).max(0.0), l.tabs.h);
        self.tab_rects = match anim {
            Some(anim) => segments::draw_segments_underline_animated(p, &pal, anim, "tabs", row, &tabs, state),
            None => segments::draw_segments_underline(p, &pal, row, &tabs, state),
        };
        let filter_focused = self.focus == Focus::Filter && v.active && !self.strip.is_active();
        let flook = field::Look { focused: filter_focused, hovered_clear: self.hover == Some(Hover::FilterClear), pressed_clear: self.filter.clear_held(), high_contrast: self.high_contrast, ..field::Look::default() };
        // on the window's ground, its placeholder and clear button in the quiet ink, as the
        // mockup's filter box
        field::draw(p, &Palette { field: ink.ground, muted: pal.faint, ..pal }, l.filter, &mut self.filter, flook, v.caret_on);

        // the pane, and the tab's body in it
        // a body that draws its own cards (the views') has the window's ground round them
        let own_cards = self.slots.get(self.tab).is_some_and(|s| s.own_cards());
        if !own_cards {
            p.shadow_with(l.pane, 8.0, pal.dark, 0.35);
            p.frame(l.pane, 8.0, ink.card, pal.line);
        }
        if self.on_search() {
            self.paint_search(p, v, &l);
        } else {
            let shown = self.shown_tree().cloned();
            let focused = v.active && self.focus == Focus::Rows && !self.strip.is_active()
                && self.col_menu.is_none() && self.row_menu.is_none() && !self.header.drive.is_open();
            let f = Frame { view: v, pal: &pal, ink: &ink, high_contrast: self.high_contrast, icon_face: self.icon_face, tree: shown.as_ref(), focused, whole: self.tree.as_ref(), began: self.began, scan_id: self.scan_id, scanning: self.header.job.is_some(), filtered: self.filter_on() };
            if let Some(slot) = self.slots.get_mut(self.tab) {
                // with no footer, what the window said shows in the page's own bar
                if slot.hides_footer() {
                    slot.show_said(self.said.as_deref());
                }
                slot.paint(p, l.pane, &f, TABS[self.tab]);
            }
        }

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
    pub fn paint_over(&mut self, p: &mut Painter, v: &View) {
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
            let searched: u64 = self.places.iter().map(|pl| pl.items()).sum();
            let shown = if (self.hits.rows.len() as u64) < self.hits.total() { format!("{} found, the first {} shown", thousands(self.hits.total()), thousands(self.hits.rows.len() as u64)) } else { format!("{} found", thousands(self.hits.total())) };
            format!("{shown}  |  {} items searched", thousands(searched))
        } else if let Some(t) = self.shown_tree().filter(|_| !self.on_search()) {
            let n = &t.nodes[ROOT];
            format!("{} items  |  {}", thousands(n.items()), crate::listing::size(n.size))
        } else {
            String::new()
        };
        let right = if hides_footer { String::new() } else { right };
        let right_w = p.text_right(Face::Ui, 12.0, l.foot.right() - 24.0, l.foot.cy(), &right, pal.faint);
        let left = match &self.said {
            Some(said) => said.clone(),
            None if body_foot.as_ref().is_some_and(|(l, _)| !l.is_empty()) => body_foot.map(|(l, _)| l).unwrap_or_default(),
            None if self.on_search() && !self.picks.is_empty() => format!("{} picked  \u{b7}  {}", thousands(self.picks.len() as u64), crate::listing::size(self.picked_bytes())),
            None => FOOT_TIP.to_string(),
        };
        if !hides_footer {
            p.text(Face::Ui, 12.0, 24.0, l.foot.cy(), &left, pal.faint, (l.foot.w - 72.0 - right_w).max(0.0));
        }

        // the popups, over everything else: the boxes' edit menus, the picker's list, the
        // columns' menu, the row menu, the bar's
        let mpal = menu_pal(&pal);
        self.input.draw_menu(p, &mpal, window);
        self.filter_input.draw_menu(p, &mpal, window);
        self.header.draw_list(p, &mpal, window);
        if let Some(menu) = &mut self.col_menu {
            menu.set_high_contrast(self.high_contrast);
            menu.draw(p, &mpal, v.w, v.h);
        }
        let shown = self.shown_tree().cloned();
        let filtered = self.filter_on();
        if let Some(slot) = self.slots.get_mut(self.tab) {
            let f = Frame { view: v, pal: &pal, ink: &ink, high_contrast: self.high_contrast, icon_face: self.icon_face, tree: shown.as_ref(), focused: false, whole: self.tree.as_ref(), began: self.began, scan_id: self.scan_id, scanning: self.header.job.is_some(), filtered };
            slot.paint_menu(p, v.w, v.h, &f);
        }
        if let Some(m) = &mut self.row_menu {
            let danger = if pal.dark && !self.high_contrast { mdshared_ui::infobar::DARK_ERROR_INK } else { pal.danger };
            m.draw(p, &mpal, v.w, v.h, self.high_contrast, danger);
        }
        // The bar's menu is placed and kept from the bar's top down: it hangs flush under its
        // title and is joined to it as a tab (the strip's joined mode), and one too tall for
        // the room scrolls and never opens upwards over its own title.
        self.map.paint_menu(p, &mpal, window);
        menu_strip::draw_menus(p, &mpal, &mut self.strip, Rect::new(0.0, l.menu.y, v.w, (v.h - l.menu.y).max(0.0)));
    }

    /// The Search page inside the pane.
    fn paint_search(&mut self, p: &mut Painter, v: &View, l: &Lay) {
        let (pal, ink) = (self.pal, self.ink);
        // the search row; the box shows no caret while the menu bar has the keyboard
        let box_focused = self.focus == Focus::Field && v.active && !self.strip.is_active();
        let flook = field::Look { focused: box_focused, hovered_clear: self.hover == Some(Hover::Clear), pressed_clear: self.field.clear_held(), high_contrast: self.high_contrast, ..field::Look::default() };
        field::draw(p, &pal, l.field, &mut self.field, flook, v.caret_on);
        if let Some(r) = self.field.icon_rect(l.field) {
            self.icon(p, icon::SEARCH, glyph::SEARCH, 15.0, r, pal.muted);
        }
        let off = button::Look { disabled: true, high_contrast: self.high_contrast, ..button::Look::default() };
        button::draw(p, &pal, l.help, "?", Kind::Secondary, off);
        if self.icon_face {
            button::draw(p, &pal, l.recent, "", Kind::Secondary, off);
            p.system_icon(icon::RECENT, 15.0, l.recent, pal.faint);
        } else {
            icon_button::draw(p, &pal, l.recent, glyph::RECENT, off);
        }
        let (count, bad) = self.count_line();
        let count_x = l.recent.right() + 16.0;
        let count_room = (l.use_filter.x - 16.0 - count_x).max(0.0);
        p.text(Face::Semibold, 14.0, count_x, l.field.cy(), &count, if bad { pal.warn } else { pal.text }, count_room);
        button::draw(p, &pal, l.use_filter, "Use as filter", Kind::Secondary, off);
        if self.icon_face {
            // the button's own drawing takes only the toolkit's icons: the box is drawn bare,
            // and the icon and the word are put in it as the button would put them
            button::draw(p, &pal, l.map_button, "", Kind::Secondary, off);
            let word = p.measure(Face::Ui, 13.0, "Map");
            let x = l.map_button.x + (l.map_button.w - 16.0 - 7.0 - word) / 2.0;
            p.system_icon(icon::MAP, 15.0, Rect::new(x, l.map_button.y, 16.0, l.map_button.h), pal.faint);
            p.text(Face::Ui, 13.0, x + 23.0, l.map_button.cy(), "Map", pal.faint, word + 1.0);
        } else {
            button::draw_with_icon(p, &pal, l.map_button, Some(glyph::TREEMAP), "Map", Kind::Secondary, off);
        }

        // the filter chips, lit from the words in the box, and what is searched
        let lit = search_query::lit(self.field.text());
        let mut x = l.chips.x;
        for (c, on) in CHIPS.iter().zip(lit.iter()) {
            let label = on.clone().unwrap_or_else(|| c.title().to_string());
            let model = Chip::new(label);
            let w = model.width(p);
            let r = Rect::new(x, l.chips.y, w, chip::HEIGHT);
            let chip_pal = if on.is_some() && !self.high_contrast { Palette { field: ink.wash, popup_line: ink.wash, ..pal } } else { Palette { field: ink.card, popup_line: ink.edge, ..pal } };
            chip::draw(p, &chip_pal, r, &model, ChoiceLook { high_contrast: self.high_contrast, ..ChoiceLook::default() });
            x += w + 6.0;
        }
        let places = self.places_line();
        let places_w = p.measure(Face::Ui, 12.0, &places).min((l.chips.right() - x - 90.0).max(0.0));
        let places_x = l.chips.right() - places_w;
        p.text(Face::Ui, 12.0, places_x, l.chips.cy(), &places, pal.muted, places_w);
        p.text_right(Face::Ui, 12.0, places_x - 8.0, l.chips.cy(), "Search in", pal.faint);
        p.text(Face::Ui, 12.0, l.hint.x, l.hint.cy(), HINT, pal.faint, l.hint.w);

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
        table::draw_header_check(p, &pal, self.table.cell(l.header, 0), all, Tick { on: all == TickState::Checked, enabled: any_rows, focused: false });

        let rows = self.rows(l.rows);
        let clip = p.clip(l.rows);
        let rows_focused = self.focus == Focus::Rows && v.active && !self.strip.is_active();
        let col = |id: u32| self.table.index_of(id).filter(|&k| self.table.is_shown(k));
        let (c_name, c_size, c_modified, c_folder) = (col(COL_NAME), col(COL_SIZE), col(COL_MODIFIED), col(COL_FOLDER));
        for i in rows.visible() {
            let r = rows.rect(l.rows, i);
            let (k, id) = self.hits.rows[i];
            let Some(place) = self.places.get(k as usize) else { continue };
            let ix = &place.ix;
            let picked = self.picks.contains(&(k, id));
            if i % 2 == 1 {
                p.fill(r, ink.stripe);
            }
            let at_cursor = self.cursor == Some(i) && rows_focused;
            if picked && !at_cursor {
                p.fill(r, pal.on);
            }
            let state = RowState { selected: at_cursor, hovered: self.hover == Some(Hover::Row(i)), pressed: false, high_contrast: self.high_contrast };
            table::draw_row_fill(p, &pal, r, state, Selection::Marked);
            let (_, on_sel) = mdshared_ui::tokens::selected(&pal, self.high_contrast);
            let strong = if !self.high_contrast { ink.text0 } else if at_cursor { on_sel } else { pal.text };
            let quiet = if at_cursor && self.high_contrast { on_sel } else { pal.muted };
            table::draw_check(p, &pal, self.table.cell(r, 0), Tick { on: picked, enabled: true, focused: false });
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
                match dot {
                    Some(d) if p.measure(Face::Ui, 13.0, &name) <= room => {
                        let w = p.text(Face::Ui, 13.0, tx, cell.cy(), &name[..d], strong, room);
                        p.text(Face::Ui, 13.0, tx + w, cell.cy(), &name[d..], if at_cursor && self.high_contrast { on_sel } else { pal.faint }, room - w);
                    }
                    _ => {
                        p.text(Face::Ui, 13.0, tx, cell.cy(), &name, strong, room);
                    }
                }
                p.restore(old);
            }
            if let Some(c) = c_size {
                table::draw_cell_text(p, self.table.cell(r, c), Align::Right, &crate::listing::size(ix.size(id)), strong);
            }
            if let Some(c) = c_modified {
                let when = ix.modified(id).map(fmt_time).unwrap_or_default();
                table::draw_cell_text(p, self.table.cell(r, c), Align::Left, &when, quiet);
            }
            if let Some(c) = c_folder {
                let folder = ix.path_of(id).parent().map(|f| f.display().to_string()).unwrap_or_default();
                table::draw_cell_text(p, self.table.cell(r, c), Align::Left, &folder, quiet);
            }
        }
        if !any_rows {
            let (text, _) = self.count_line();
            let empty = if self.field.text().trim().is_empty() { "Results show here as you type." } else { text.as_str() };
            let w = p.measure(Face::Ui, 13.0, empty).min(l.rows.w);
            p.text(Face::Ui, 13.0, l.rows.x + (l.rows.w - w) / 2.0, l.rows.y + (l.rows.h / 3.0).max(ROW_H), empty, pal.faint, l.rows.w);
        }
        p.restore(clip);
        if let Some((track, thumb)) = rows.thumb(l.rows) {
            scroll::draw_scrollbar(p, &pal, track, thumb, v.bar_active);
        }

        // where the results come from
        p.fill(Rect::new(l.note.x, l.note.y, l.note.w, px), pal.line);
        let note = self.note_line();
        p.text(Face::Ui, 12.0, l.note.x + 15.0, l.note.cy(), &note, if self.failed.is_empty() { pal.faint } else { pal.warn }, (l.note.w - 30.0).max(0.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Page {
        Page::new(true, false, &Settings::default(), false)
    }

    #[test]
    fn the_layout_keeps_every_part_inside_the_window_at_the_first_and_the_least_size() {
        for (w, h) in [SIZE, MIN_SIZE] {
            for shown in [true, false] {
                let l = lay(w, h, shown, MapRoom::None);
                for r in [l.title, l.menu, l.tabs, l.filter, l.pane, l.field, l.help, l.recent, l.use_filter, l.map_button, l.chips, l.hint, l.header, l.rows, l.note, l.foot] {
                    assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= w + 0.01 && r.bottom() <= h + 0.01 && r.w > 0.0 && r.h > 0.0, "{r:?} in {w}x{h}");
                }
                assert_eq!(l.cards.h > 0.0, shown);
                assert!(l.filter.y >= l.tabs.y && l.filter.bottom() <= l.tabs.bottom() && l.pane.y >= l.tabs.bottom(), "the filter box sits in the tab row");
                assert!(l.recent.right() < l.use_filter.x, "the search row's two ends do not meet at {w}");
                assert!(l.rows.h >= 4.0 * ROW_H, "room for results at {h}");
            }
        }
    }

    #[test]
    fn the_header_names_the_sort_and_an_old_answer_is_dropped() {
        let mut page = page();
        assert_eq!(page.sort(), (SortBy::Size, true));
        page.table.toggle_sort(1);
        assert_eq!(page.sort().0, SortBy::Name);
        assert!(!page.set_hits(Hits { gen: 3, ..Hits::default() }, 4));
        assert!(page.set_hits(Hits { gen: 4, ..Hits::default() }, 4));
    }

    #[test]
    fn sort_by_takes_the_column_once_and_reverse_order_turns_it_round() {
        let mut page = page();
        assert!(!page.sort_by(COL_SIZE), "sorted by size as it opens");
        assert!(page.sort_by(COL_NAME));
        assert_eq!(page.sort(), (SortBy::Name, false));
        page.sort_reverse();
        assert_eq!(page.sort(), (SortBy::Name, true));
        assert!(page.sort_by(COL_MODIFIED));
        assert_eq!(page.sort(), (SortBy::Modified, true));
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
        assert!(page.set_hits(Hits { gen: 1, rows: Vec::new(), files: 1, folders: 0, bytes: 2048, error: None }, 1));
        crate::listing::set_units("uB");
        assert_eq!(page.count_line().0, "1 file, 2,048");
        page.set_units("uKB");
        assert_eq!(page.count_line().0, "1 file, 2.0 KiB");
    }

    #[test]
    fn a_row_menu_closes_when_the_rows_it_was_opened_on_are_replaced() {
        use crate::rowmenu::Target;
        let mut page = page();
        let menu = |surface| Some(RowMenu::new(Target { surface, paths: vec![std::path::PathBuf::from(r"C:\old")], picked: 1, on_scan: surface != Surface::Search }, 10.0, 10.0, menu_look(), false, true));
        for surface in [Surface::Tree, Surface::Files] {
            page.row_menu = menu(surface);
            page.set_hits(Hits { gen: 1, ..Hits::default() }, 1);
            assert!(page.row_menu.is_some(), "a new search answer leaves a view's menu open");
            page.tree_changed();
            assert!(page.row_menu.is_none(), "a new scan or filter closes {surface:?}'s menu");
        }
        page.row_menu = menu(Surface::Search);
        page.tree_changed();
        assert!(page.row_menu.is_some(), "a new scan leaves a menu on a result open");
        assert!(!page.set_hits(Hits { gen: 1, ..Hits::default() }, 2) && page.row_menu.is_some(), "an old answer changes nothing");
        assert!(page.set_hits(Hits { gen: 2, ..Hits::default() }, 2));
        assert!(page.row_menu.is_none(), "a new answer closes a menu on a result");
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
        assert_eq!(again.table.shown().collect::<Vec<_>>(), [tick, name, folder, size]);
        assert_eq!(again.table.to_setting(), line);
    }
}
