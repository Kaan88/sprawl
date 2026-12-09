//! The window's one page for now: the Search page, as plain state, one layout function and one
//! drawing function. Nothing here knows the window host, so the same drawing serves the window
//! and the `--screenshot` run's bitmap.
//!
//! The caller (the host application in `main.rs`) owns the events: it asks [`lay`] where things
//! are and changes the [`Page`]; [`Page::paint`] draws it and changes nothing but the field's
//! own scroll (which the toolkit's field keeps so its caret stays in view).
//!
//! Deliberately not here: the menu bar, the header cards, the map and the other tabs' pages
//! (the port's later steps), and every command that deletes, renames or moves a file.

use std::collections::HashSet;
use std::sync::Arc;

use mdshared_ui::check::Tick;
use mdshared_ui::chrome::{self, WinButton};
use mdshared_ui::controls::button::{self, Kind};
use mdshared_ui::controls::checkbox::State as TickState;
use mdshared_ui::controls::chip::{self, Chip};
use mdshared_ui::controls::field::{self, FramedField};
use mdshared_ui::controls::{icon_button, ChoiceLook};
use mdshared_ui::gfx::{Face, Painter, Rect};
use mdshared_ui::glyph;
use mdshared_ui::rows::{Nav, Rows};
use mdshared_ui::scroll;
use mdshared_ui::segments::{self, Segment};
use mdshared_ui::table::{self, Align, Column, HeaderHit, HeaderStyle, RowState, Selection, Sort, SortMark, Table};
use mdshared_ui::textfield::FieldInput;
use mdshared_ui::theme::Palette;
use sprawl_core::compact::SortBy;
use sprawl_shell::format::{fmt_time, size, thousands};
use sprawl_shell::search_query::{self, CHIPS};

use crate::find::{Hits, Place};
use crate::look::{self, Ink};

/// The window's title before a scan is on screen, as the WinUI front end's.
pub const TITLE: &str = "Sprawl";
/// The window's first size and its least, logical px (the port mockup's window).
pub const SIZE: (f32, f32) = (1360.0, 860.0);
pub const MIN_SIZE: (f32, f32) = (900.0, 560.0);

/// The tab row, in the WinUI front end's order. Only Search has a page in this build.
const TABS: [&str; 5] = ["Tree View", "File View", "Advisor", "Cleaners", "Search"];
const SEARCH_TAB: usize = 4;
/// A result row's height, logical px.
pub const ROW_H: f32 = 28.0;
/// The height of the controls in the search row.
const CTL_H: f32 = field::HEIGHT;
/// The column ids of the results table.
const COL_TICK: u32 = 0;
const COL_NAME: u32 = 1;
const COL_SIZE: u32 = 2;
const COL_MODIFIED: u32 = 3;
const COL_FOLDER: u32 = 4;

/// Under the search box while it is empty: the words the box understands, in short (the full
/// list is the WinUI front end's "?" button, not built here yet).
const HINT: &str = "Type part of a name.  \\folder\\ keeps to a folder,  >1gb to a size,  ext:mp4 to a type.  Down goes to the results, Esc comes back here.";

/// Which part has the keyboard.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    Field,
    Rows,
}

/// What the pointer is over, of the things that light up.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hover {
    Caption(WinButton),
    Header(HeaderHit),
    Row(usize),
    Clear,
}

/// Where everything is, logical px, for a window `w` by `h`.
pub struct Lay {
    pub title: Rect,
    pub tabs: Rect,
    pub pane: Rect,
    pub field: Rect,
    pub help: Rect,
    pub recent: Rect,
    pub use_filter: Rect,
    pub map: Rect,
    pub chips: Rect,
    pub hint: Rect,
    pub header: Rect,
    pub rows: Rect,
    pub note: Rect,
    pub foot: Rect,
}

pub fn lay(w: f32, h: f32) -> Lay {
    let title = Rect::new(0.0, 0.0, w, chrome::TITLE_H);
    let tabs = Rect::new(20.0, title.bottom() + 6.0, (w - 40.0).max(0.0), segments::SEGMENT_H);
    let foot = Rect::new(0.0, h - 30.0, w, 30.0);
    let top = tabs.bottom() + 10.0;
    let pane = Rect::new(20.0, top, (w - 40.0).max(0.0), (foot.y - 4.0 - top).max(0.0));
    let x = pane.x + 16.0;
    let field_w = (pane.w * 0.4).clamp(260.0, 520.0);
    let field = Rect::new(x, pane.y + 12.0, field_w, CTL_H);
    let help = Rect::new(field.right() + 8.0, field.y, CTL_H, CTL_H);
    let recent = Rect::new(help.right() + 8.0, field.y, CTL_H, CTL_H);
    let map = Rect::new(pane.right() - 16.0 - 78.0, field.y, 78.0, CTL_H);
    let use_filter = Rect::new(map.x - 8.0 - 112.0, field.y, 112.0, CTL_H);
    let chips = Rect::new(x, field.bottom() + 8.0, (pane.w - 32.0).max(0.0), chip::HEIGHT);
    let hint = Rect::new(x, chips.bottom() + 6.0, (pane.w - 32.0).max(0.0), 18.0);
    let header = Rect::new(pane.x + 1.0, hint.bottom() + 8.0, (pane.w - 2.0).max(0.0), table::HEADER_H);
    let note = Rect::new(pane.x + 1.0, pane.bottom() - 33.0, (pane.w - 2.0).max(0.0), 32.0);
    let rows = Rect::new(header.x, header.bottom(), header.w, (note.y - header.bottom()).max(0.0));
    Lay { title, tabs, pane, field, help, recent, use_filter, map, chips, hint, header, rows, note, foot }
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
    pub field: FramedField,
    pub input: FieldInput,
    pub table: Table,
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
    /// The left press now held on a caption button or a header title.
    pub pressed: Option<Hover>,
    logo: Option<mdshared_text::image::Image>,
}

impl Page {
    pub fn new(dark: bool, high_contrast: bool) -> Page {
        let mut field = FramedField::new().with_icon(glyph::SEARCH).with_placeholder("Search files and folders").with_undo();
        field.set_escape_clears(true);
        let mut table = Table::new(vec![
            table::check_column(COL_TICK),
            Column::new(COL_NAME, "Name", 360.0).min(160.0).flex(3.0),
            Column::new(COL_SIZE, "Size", 96.0).min(72.0).align(Align::Right),
            Column::new(COL_MODIFIED, "Modified", 140.0).min(110.0),
            Column::new(COL_FOLDER, "Folder", 440.0).min(160.0).flex(2.0),
        ]);
        table.set_sort(Some(Sort { column: COL_SIZE, descending: true }));
        let logo = mdshared_text::image::decode(include_bytes!("../../../assets/sprawl-256.png"), mdshared_text::image::Limits::new(256, 256 * 256)).ok();
        Page {
            dark,
            high_contrast,
            pal: look::palette(dark, high_contrast),
            ink: look::ink(dark),
            field,
            input: FieldInput::new(),
            table,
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
            pressed: None,
            logo,
        }
    }

    /// Light or dark, or the contrast theme, changed: the colours are made again.
    pub fn set_theme(&mut self, dark: bool, high_contrast: bool) {
        self.dark = dark;
        self.high_contrast = high_contrast;
        self.pal = look::palette(dark, high_contrast);
        self.ink = look::ink(dark);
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

    /// The rows' geometry in `area` (the layout's `rows`).
    pub fn rows(&self, area: Rect) -> Rows {
        let mut r = Rows::new(ROW_H, area.h, self.hits.rows.len());
        r.scroll = r.clamp_scroll(self.scroll);
        r
    }

    /// A new answer: the rows change, so the place in the list, the keyboard's row and the
    /// ticks are for the old ones and go. An answer to an older search is dropped (false).
    pub fn set_hits(&mut self, hits: Hits, newest: u64) -> bool {
        if hits.gen != newest {
            return false;
        }
        self.hits = hits;
        self.searching = false;
        self.scroll = 0.0;
        self.cursor = None;
        self.picks.clear();
        if self.hits.rows.is_empty() {
            self.focus = Focus::Field;
        }
        true
    }

    /// Ticks row `i`, or takes its tick off.
    pub fn toggle_pick(&mut self, i: usize) {
        if let Some(&row) = self.hits.rows.get(i) {
            if !self.picks.remove(&row) {
                self.picks.insert(row);
            }
        }
    }

    /// The header's tick: every row ticked when not all are, none when all are.
    pub fn toggle_all(&mut self) {
        if self.picks.len() >= self.hits.rows.len() {
            self.picks.clear();
        } else {
            self.picks = self.hits.rows.iter().copied().collect();
        }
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
            (f, 0) => format!("{} file{}, {}", thousands(f), plural(f), size(self.hits.bytes)),
            (0, d) => format!("{} folder{}", thousands(d), plural(d)),
            (f, d) => format!("{} file{} ({}), {} folder{}", thousands(f), plural(f), size(self.hits.bytes), thousands(d), plural(d)),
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

    /// Draws the whole page. Everything is painted every time; the painter's clip cuts it to
    /// the frame's damage.
    pub fn paint(&mut self, p: &mut Painter, v: &View) {
        let (pal, ink) = (self.pal, self.ink);
        let l = lay(v.w, v.h);
        p.fill(Rect::new(0.0, 0.0, v.w, v.h), pal.page);

        // the title row: the logo, the title, the caption buttons
        p.fill(l.title, pal.title);
        let logo = Rect::new(14.0, (l.title.h - 18.0) / 2.0, 18.0, 18.0);
        if let Some(img) = &self.logo {
            p.image(&img.rgba, img.width, img.height, logo, 0.0, 1.0);
        }
        let title_ink = if v.active { pal.muted } else { pal.faint };
        p.text(Face::Ui, 12.0, logo.right() + 10.0, l.title.cy(), TITLE, title_ink, (v.w - 220.0).max(0.0));
        if !chrome::NATIVE_FRAME {
            for b in [WinButton::Min, WinButton::Max, WinButton::Close] {
                let t = Some(Hover::Caption(b));
                chrome::draw_win_button(p, &pal, b, caption(v.w, b), v.maximized, self.hover == t, self.pressed == t && self.hover == t);
            }
        }

        // the tab row: Search is the page shown; the others have no page in this build
        let tabs: Vec<Segment> = TABS.iter().map(|t| Segment::new(t)).collect();
        let bar_w = segments::bar_width_with(p, &tabs).min(l.tabs.w);
        segments::draw_selector_with(p, &pal, Rect::new(l.tabs.x, l.tabs.y, bar_w, l.tabs.h), &tabs, Some(SEARCH_TAB), None);

        // the pane
        p.shadow_with(l.pane, 8.0, pal.dark, 0.35);
        p.frame(l.pane, 8.0, ink.card, pal.line);

        // the search row
        let hover_clear = self.hover == Some(Hover::Clear);
        let flook = field::Look { focused: self.focus == Focus::Field && v.active, hovered_clear: hover_clear, pressed_clear: self.field.clear_held(), high_contrast: self.high_contrast, ..field::Look::default() };
        field::draw(p, &pal, l.field, &mut self.field, flook, v.caret_on);
        let off = button::Look { disabled: true, high_contrast: self.high_contrast, ..button::Look::default() };
        button::draw(p, &pal, l.help, "?", Kind::Secondary, off);
        icon_button::draw(p, &pal, l.recent, glyph::RECENT, off);
        let (count, bad) = self.count_line();
        let count_x = l.recent.right() + 16.0;
        let count_room = (l.use_filter.x - 16.0 - count_x).max(0.0);
        p.text(Face::Semibold, 14.0, count_x, l.field.cy(), &count, if bad { pal.warn } else { pal.text }, count_room);
        button::draw(p, &pal, l.use_filter, "Use as filter", Kind::Secondary, off);
        button::draw_with_icon(p, &pal, l.map, Some(glyph::TREEMAP), "Map", Kind::Secondary, off);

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
        let held = matches!(self.pressed, Some(Hover::Header(_))) && self.pressed == self.hover;
        let hot = self.table.dragging().map(HeaderHit::Edge).or(hot);
        table::draw_header_styled(p, &pal, &self.table, l.header, hot, held, HeaderStyle::new().sort_mark(SortMark::Chevron).skip_untitled_edges(true));
        let all = match (self.picks.len(), self.hits.rows.len()) {
            (0, _) => TickState::Unchecked,
            (n, m) if n >= m => TickState::Checked,
            _ => TickState::Mixed,
        };
        let any_rows = !self.hits.rows.is_empty();
        table::draw_header_check(p, &pal, self.table.cell(l.header, 0), all, Tick { on: all == TickState::Checked, enabled: any_rows, focused: false });

        let rows = self.rows(l.rows);
        let clip = p.clip(l.rows);
        let rows_focused = self.focus == Focus::Rows && v.active;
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
            let cell = self.table.cell(r, 1);
            let dir = ix.is_dir(id);
            let old = p.clip(cell);
            p.icon(if dir { glyph::FOLDER } else { glyph::DOC }, 16.0, cell.x + 14.0, cell.cy(), if dir { pal.folder } else { quiet });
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
            table::draw_cell_text(p, self.table.cell(r, 2), Align::Right, &size(ix.size(id)), strong);
            let when = ix.modified(id).map(fmt_time).unwrap_or_default();
            table::draw_cell_text(p, self.table.cell(r, 3), Align::Left, &when, quiet);
            let folder = ix.path_of(id).parent().map(|f| f.display().to_string()).unwrap_or_default();
            table::draw_cell_text(p, self.table.cell(r, 4), Align::Left, &folder, quiet);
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

        // the footer
        let right = if any_rows || !self.places.is_empty() {
            let searched: u64 = self.places.iter().map(|pl| pl.items()).sum();
            let shown = if (self.hits.rows.len() as u64) < self.hits.total() { format!("{} found, the first {} shown", thousands(self.hits.total()), thousands(self.hits.rows.len() as u64)) } else { format!("{} found", thousands(self.hits.total())) };
            format!("{shown}  |  {} items searched", thousands(searched))
        } else {
            String::new()
        };
        let right_w = p.text_right(Face::Ui, 12.0, l.foot.right() - 20.0, l.foot.cy(), &right, pal.faint);
        let left = if self.picks.is_empty() {
            "Preview of the port: the Search page only. The other tabs, the menus, the map and every command that changes a file are not in this build.".to_string()
        } else {
            format!("{} picked  \u{b7}  {}", thousands(self.picks.len() as u64), size(self.picked_bytes()))
        };
        p.text(Face::Ui, 12.0, 20.0, l.foot.cy(), &left, pal.faint, (l.foot.w - 60.0 - right_w).max(0.0));

        // the field's edit menu, over everything else
        self.input.draw_menu(p, &pal, Rect::new(0.0, 0.0, v.w, v.h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_keeps_every_part_inside_the_window_at_the_first_and_the_least_size() {
        for (w, h) in [SIZE, MIN_SIZE] {
            let l = lay(w, h);
            for r in [l.title, l.tabs, l.pane, l.field, l.help, l.recent, l.use_filter, l.map, l.chips, l.hint, l.header, l.rows, l.note, l.foot] {
                assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= w + 0.01 && r.bottom() <= h + 0.01 && r.w > 0.0 && r.h > 0.0, "{r:?} in {w}x{h}");
            }
            assert!(l.recent.right() < l.use_filter.x, "the search row's two ends do not meet at {w}");
            assert!(l.rows.h >= 4.0 * ROW_H, "room for results at {h}");
        }
    }

    #[test]
    fn the_header_names_the_sort_and_an_old_answer_is_dropped() {
        let mut page = Page::new(true, false);
        assert_eq!(page.sort(), (SortBy::Size, true));
        page.table.toggle_sort(1);
        assert_eq!(page.sort().0, SortBy::Name);
        assert!(!page.set_hits(Hits { gen: 3, ..Hits::default() }, 4));
        assert!(page.set_hits(Hits { gen: 4, ..Hits::default() }, 4));
    }
}
