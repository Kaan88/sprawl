//! Sprawl on the mdshared-ui toolkit: the port's front end (docs/plans/plan-port-mdshared.md),
//! for now a preview that opens straight on the Search page.
//!
//! ```text
//! sprawl-next [<folder>...] [--query <text>]   the window; each folder is read and searched,
//!                                              with the box holding the text given
//! sprawl-next --time-first-paint [<folder>...] prints the time from the process's creation to
//!                                              the first frame on screen, and exits
//! sprawl-next --screenshot <out.png> [<folder>...] [--query <text>] [--dark | --light]
//!             [--scale <n>] [--size <w>x<h>] [--tab <n>] [--menu <title>[:<downs>]]
//!             [--by-pointer] [--columns-menu] [--hide <column>]
//!                                              draws the window into a picture, with no window
//! sprawl-next --seconds <n>                    closes itself after n seconds (a smoke run)
//! ```
//!
//! `MDSHARED_BACKGROUND=1` keeps the window behind the others and never gives it the keyboard,
//! for runs nobody watches. With no folder given, the newest saved scans are searched, as the
//! WinUI front end's Search tab does when no scan is on screen.
//!
//! The model is plain state ([`page::Page`]); `draw` paints from it and `event` changes it, as
//! the toolkit's docs/PORTING.md asks. Workers (reading a place, one search, a settings save)
//! reach the loop only through the host's proxy, or not at all.
//!
//! What it writes: two settings of its own in Sprawl's settings file, the window's place
//! (`nextWindow`) and the results table's columns (`nextSearchColumns`), through Sprawl's own
//! settings code, which keeps every other line. A `--screenshot` or `--time-first-paint` run
//! writes nothing.
//!
//! Deliberately not here: anything that deletes, renames or moves a file, updates, elevation,
//! and the other tabs' pages.

#![windows_subsystem = "windows"]

mod clock;
// The two views' events and settings are called by the window shell (the port's `port/window`
// branch plugs them into its tab slots); until then the picture run and the tests are their
// only callers.
#[allow(dead_code)]
mod file_view;
mod find;
#[allow(dead_code)]
mod listing;
mod look;
mod menus;
mod page;
#[allow(dead_code)]
mod tree_view;
mod winicon;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mdshared_ui::chrome::{self, WinButton};
use mdshared_ui::cursor::Cursor;
use mdshared_ui::gfx::{Face, Gfx, Painter, Rect};
use mdshared_ui::host::{self, App, Button, Config, Cx, Event, Presented, Proxy};
use mdshared_ui::keys::{KeyName, Mods};
use mdshared_ui::menu::Menu;
use mdshared_ui::menu_strip;
use mdshared_ui::rows::Nav;
use mdshared_ui::scroll::BarPointer;
use mdshared_ui::table::{self, ColumnChoice, HeaderHit, HeaderRelease};
use mdshared_ui::textfield::FieldOutcome;
use mdshared_ui::viewport::Viewport;
use mdshared_ui::window_state::Saver;
use mdshared_ui::{platform, press, segments, submenu, window};
use sprawl_shell::settings::Settings;

use find::{Hits, Pending, Place};
use menus::Cmd;
use page::{caption, lay, Focus, Hover, Page, View};

/// The settings key of the window's place, as the toolkit's `window_state` writes it. A key
/// of this front end's own: the WinUI front end's `window` holds another form.
const PLACE_KEY: &str = "nextWindow";
/// How long the tab row's line slides, with room to spare (the toolkit's move is 167 ms).
const TAB_SLIDE: Duration = Duration::from_millis(400);

/// What a worker thread tells the loop.
enum Msg {
    /// The system's light or dark setting may have changed (the settings portal on Linux).
    Theme,
    /// A place is being read: its name meanwhile.
    Reading(String),
    /// A place was read, or could not be: its name while reading, and the result.
    Place(String, Result<Place, String>),
    /// A search's answer.
    Hits(Hits),
}

/// The start-up moments `--time-first-paint` prints, each when it happened.
#[derive(Default)]
struct Marks {
    main: Option<Instant>,
    window: Option<Instant>,
    drawn: Option<Instant>,
    presented_hidden: Option<Instant>,
    /// The steps between `main` and the window, and inside the window's start, in order.
    steps: Vec<(&'static str, Instant)>,
}

impl Marks {
    fn step(&mut self, what: &'static str) {
        self.steps.push((what, Instant::now()));
    }
}

struct Next {
    page: Page,
    proxy: Option<Proxy<Msg>>,
    /// The settings file being read, on a thread started first thing in `main` so the read
    /// runs beside the making of the window; taken when the window exists.
    settings: Option<std::thread::JoinHandle<Settings>>,
    /// The folders given on the command line, read once the window exists.
    folders: Vec<PathBuf>,
    /// The newest search asked for, and its cancel flag.
    gen: u64,
    cancel: Arc<AtomicBool>,
    bar: BarPointer,
    /// A left press on the table's header is held: the moves and the release are the table's.
    header_down: bool,
    /// The window's place, saved once it has been still for a moment.
    place: Saver,
    /// Whether this run may write settings (not a timing run).
    saves: bool,
    /// When the tab was last changed: the line under the tabs slides for a moment after.
    tab_moved: Option<Instant>,
    /// The caret's blink time, read from the system at start.
    blink: Option<Duration>,
    /// Where the pointer was last, for the wheel.
    pointer: (f32, f32),
    /// `--time-first-paint`: print the first frame's time and close.
    time: bool,
    marks: Marks,
    /// `--seconds N`: when the window closes itself.
    seconds: Option<u64>,
    /// While a menu is open: the page's stamp (`Page::under_stamp`) when the menus took their
    /// blurred copy of it, and whether a frame wide enough for a new copy was asked for.
    under: Option<u64>,
    under_asked: bool,
}

/// Writes one setting into Sprawl's settings file on another thread, through Sprawl's own
/// settings code: the file is read again under its lock and only this key changes. A file that
/// cannot be read is left alone. `wait` holds the caller until it is written (at close).
fn save_setting(key: &'static str, value: String, wait: bool) {
    let job = std::thread::spawn(move || {
        let mut s = Settings::load();
        if s.unreadable().is_none() {
            s.set(key, value);
            let _ = s.save();
        }
    });
    if wait {
        let _ = job.join();
    }
}

impl Next {
    /// What lights up or takes a press at `(x, y)`.
    fn target(&self, w: f32, h: f32, x: f32, y: f32) -> Option<Hover> {
        if !chrome::NATIVE_FRAME {
            for b in [WinButton::Close, WinButton::Max, WinButton::Min] {
                if caption(w, b).contains(x, y) {
                    return Some(Hover::Caption(b));
                }
            }
        }
        if let Some(i) = segments::selector_at(&self.page.tab_rects, x, y) {
            return Some(Hover::Tab(i));
        }
        if !self.page.on_search() {
            return None;
        }
        let l = lay(w, h);
        if self.page.field.clear_rect(l.field).is_some_and(|r| r.contains(x, y)) {
            return Some(Hover::Clear);
        }
        if let Some(hit) = self.page.table.hit(l.header, x, y) {
            return Some(Hover::Header(hit));
        }
        self.page.rows(l.rows).row_at(l.rows, x, y).map(Hover::Row)
    }

    /// Starts the search for what the box holds now, on another thread, and cancels the one
    /// before. With nothing to search or an empty box the rows empty at once.
    fn search(&mut self) {
        self.gen += 1;
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        let text = self.page.field.text().to_string();
        let Some(proxy) = self.proxy.clone() else { return };
        if self.page.places.is_empty() || text.trim().is_empty() {
            self.page.set_hits(Hits { gen: self.gen, ..Hits::default() }, self.gen);
            return;
        }
        self.page.searching = true;
        let (places, sort, gen, cancel) = (self.page.places.clone(), self.page.sort(), self.gen, self.cancel.clone());
        std::thread::spawn(move || {
            if let Some(hits) = find::search(&places, &text, sort, gen, &cancel) {
                proxy.send(Msg::Hits(hits));
            }
        });
    }

    /// Lets go of every held press without acting: the window lost the keyboard in the middle
    /// of it, or the scale changed, and no release is coming. Everything the page holds that
    /// can hold a press is in the list; the table is called by hand, as the toolkit says.
    fn let_go(&mut self, cx: &mut Cx<'_, Msg>) {
        let p = &mut self.page;
        press::let_go_all(&mut [&mut p.field, &mut p.input, &mut self.bar, &mut p.armed]);
        p.table.cancel();
        self.header_down = false;
        cx.request_redraw_all();
    }

    /// The scroll bar's view of the rows, and its bars, for the toolkit's bar pointer.
    fn bars(&self, area: Rect) -> (Viewport, mdshared_ui::scroll::Bars) {
        let rows = self.page.rows(area);
        let mut vp = Viewport::new((0.0, f64::from(rows.content())), (0.0, f64::from(rows.view)));
        vp.offset.1 = f64::from(rows.scroll);
        (vp, (rows.thumb(area), None))
    }

    fn theme(&mut self, cx: &mut Cx<'_, Msg>, dark: bool) {
        let hc = cx.high_contrast();
        if dark != self.page.dark || hc != self.page.high_contrast {
            self.page.set_theme(dark, hc);
            cx.set_dark(dark);
            cx.request_redraw_all();
        }
    }

    /// The results table's columns changed (a width, the sort, the order, a hidden one): saved.
    fn save_table(&self) {
        if self.saves {
            save_setting(page::TABLE_KEY, self.page.table.to_setting(), false);
        }
    }

    /// Closes the window, the place it has now saved first.
    fn quit(&mut self, cx: &mut Cx<'_, Msg>) {
        if let Some(value) = self.place.capture_now(cx.window()).filter(|_| self.saves) {
            save_setting(PLACE_KEY, value, true);
        }
        cx.exit();
    }

    /// Shows tab `i`.
    fn show_tab(&mut self, cx: &mut Cx<'_, Msg>, i: usize) {
        if i < page::TABS.len() && i != self.page.tab {
            self.page.tab = i;
            self.page.col_menu = None;
            self.tab_moved = Some(cx.now());
        }
    }

    /// Runs a command of the menu bar (or its shortcut).
    fn run(&mut self, cx: &mut Cx<'_, Msg>, cmd: Cmd) {
        self.page.said = None;
        match cmd {
            Cmd::Off => {}
            Cmd::SearchNames => {
                self.show_tab(cx, page::SEARCH_TAB);
                self.page.focus = Focus::Field;
                self.page.field.field_mut().select_all();
            }
            Cmd::Explore => {
                // as the WinUI front end: every picked result, up to ten windows
                let paths = self.page.target_paths(10);
                if paths.is_empty() {
                    self.page.said = Some("Explore Folder: pick a result first.".into());
                }
                for p in paths {
                    platform::reveal_in_file_manager(&p);
                }
            }
            Cmd::CopyPath => {
                let paths = self.page.target_paths(100_000);
                if paths.is_empty() {
                    self.page.said = Some("Copy Path: pick a result first.".into());
                } else {
                    let text = paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\r\n");
                    let ok = platform::set_clipboard_text(&text);
                    self.page.said = Some(if !ok { "Couldn't put the path on the clipboard.".into() } else if paths.len() == 1 { "Copied the path.".into() } else { format!("Copied {} paths.", paths.len()) });
                }
            }
            Cmd::Exit => return self.quit(cx),
            Cmd::Sort(column) => {
                if self.page.sort_by(column) {
                    self.search();
                    self.save_table();
                }
            }
            Cmd::Reverse => {
                self.page.sort_reverse();
                self.search();
                self.save_table();
            }
        }
        cx.request_redraw_all();
    }

    /// Gives the menu bar an event; true when the event was the bar's and goes no further.
    fn strip_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        let strip = &mut self.page.strip;
        let out = match event {
            Event::PointerMove { x, y } => {
                let o = strip.route_pointer(*x, *y, cx.now());
                if let Some(due) = strip.deadline() {
                    cx.wake_at(due);
                }
                if o.changed {
                    cx.request_redraw_all();
                }
                if o.over {
                    // nothing under the bar or its open menu is lit
                    cx.set_cursor(Cursor::Default);
                    if self.page.hover.take().is_some() {
                        cx.request_redraw_all();
                    }
                }
                return o.over;
            }
            Event::PointerLeave => {
                if strip.pointer_left() {
                    cx.request_redraw_all();
                }
                return false;
            }
            Event::Press { x, y, button: Button::Left, .. } => strip.press(*x, *y),
            Event::Press { .. } if strip.open().is_some() => {
                strip.close();
                cx.request_redraw_all();
                return true;
            }
            Event::Wheel { dy, .. } => {
                let o = strip.route_wheel(self.pointer.0, self.pointer.1, *dy);
                if o.changed {
                    cx.request_redraw_all();
                }
                return o.over;
            }
            // every change of the modifiers: this is how the bar hears of Alt
            Event::Modifiers(mods) => strip.modifiers(*mods),
            Event::Key(k) => match &k.name {
                Some(name) => strip.key(name, k.mods),
                None => return strip.is_active(),
            },
            Event::Wake(now) => {
                if strip.tick(*now) {
                    cx.request_redraw_all();
                }
                if let Some(due) = strip.deadline() {
                    cx.wake_at(due);
                }
                return false;
            }
            // typing goes nowhere while the bar has the keyboard
            Event::Text(_) | Event::Preedit(_) | Event::MenuKey { .. } => return strip.is_active(),
            _ => return false,
        };
        if let Some(due) = strip.deadline() {
            cx.wake_at(due);
        }
        match out {
            menu_strip::Outcome::Ignored => return false,
            menu_strip::Outcome::Chosen(cmd) => self.run(cx, cmd),
            menu_strip::Outcome::Outside => cx.forget_click(),
            _ => {}
        }
        cx.request_redraw_all();
        true
    }

    /// Opens the header's menu of columns at `(x, y)`.
    fn open_columns(&mut self, cx: &mut Cx<'_, Msg>, x: f32, y: f32) {
        self.page.table.cancel();
        self.header_down = false;
        self.page.hover = None;
        self.page.col_menu = Some(Menu::new(self.page.table.column_menu("Reset columns", |c| c), x, y, false).with_look(page::menu_look()));
        cx.request_redraw_all();
    }

    /// A row of the columns' menu was chosen.
    fn choose_column(&mut self, choice: ColumnChoice) {
        self.page.col_menu = None;
        if self.page.table.apply_choice(choice) {
            self.save_table();
        }
    }

    /// Gives the open menu of columns an event; true when it took it. While it is open it is
    /// a popup: it gets the pointer and the keys first, and nothing under it is lit.
    fn columns_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        let Some(menu) = &mut self.page.col_menu else { return false };
        match event {
            Event::PointerMove { x, y } => {
                self.pointer = (*x, *y);
                let _ = menu.route_pointer(*x, *y);
                cx.set_cursor(Cursor::Default);
            }
            Event::Press { x, y, button: Button::Left, .. } => match menu.click(*x, *y) {
                submenu::Outcome::Chosen(choice) => self.choose_column(choice),
                submenu::Outcome::Outside | submenu::Outcome::Close => {
                    self.page.col_menu = None;
                    cx.forget_click();
                }
                _ => {}
            },
            Event::Press { .. } => self.page.col_menu = None,
            Event::Release { .. } | Event::Text(_) | Event::MenuKey { .. } => {}
            Event::Wheel { dy, .. } => {
                let _ = menu.route_wheel(self.pointer.0, self.pointer.1, *dy);
            }
            Event::Key(k) => match k.name {
                Some(KeyName::Escape) => self.page.col_menu = None,
                Some(KeyName::Up) => menu.step(false),
                Some(KeyName::Down) => menu.step(true),
                Some(KeyName::Enter | KeyName::Space) if !k.repeat => {
                    if let Some(choice) = menu.chosen() {
                        self.choose_column(choice);
                    }
                }
                _ => {}
            },
            _ => return false,
        }
        cx.request_redraw_all();
        true
    }
}

impl App for Next {
    type Message = Msg;

    fn start(&mut self, cx: &mut Cx<'_, Msg>) {
        self.marks.window = Some(Instant::now());
        self.proxy = Some(cx.proxy());
        winicon::set(cx.window());
        self.marks.step("window icon set");
        self.page.icon_face = cx.gfx().is_some_and(|g| g.has_system_icon(page::icon::SEARCH));
        self.marks.step("icon font asked");
        if cx.high_contrast() {
            self.page.set_theme(self.page.dark, true);
        }
        self.blink = platform::caret_blink_time();
        // the settings, read meanwhile: the table's columns, the menus' ticks, and the window
        // where it was left
        let settings = self.settings.take().and_then(|reading| reading.join().ok()).unwrap_or_default();
        sprawl_shell::format::DECIMAL.store(settings.bool("decimal") == Some(true), Ordering::Relaxed);
        self.page.apply_settings(&settings);
        self.marks.step("settings taken");
        if let Some(saved) = settings.get(PLACE_KEY) {
            cx.restore_place(saved);
            self.place = Saver::new().with_saved(saved);
        }
        self.marks.step("place restored");
        // The list of saved scans and every place are read on other threads: the box is on
        // screen and takes typing first, and the results fill in when they are read.
        let (proxy, folders) = (cx.proxy(), std::mem::take(&mut self.folders));
        std::thread::spawn(move || {
            for Pending { label, read } in find::pending(&folders, &settings) {
                if !proxy.send(Msg::Reading(label.clone())) {
                    return;
                }
                let proxy = proxy.clone();
                std::thread::spawn(move || {
                    proxy.send(Msg::Place(label, read()));
                });
            }
        });
        let proxy = cx.proxy();
        platform::watch_system_dark(move || {
            proxy.send(Msg::Theme);
        });
        if let Some(s) = self.seconds {
            cx.timer_at("close", cx.now() + Duration::from_secs(s));
        }
    }

    fn event(&mut self, cx: &mut Cx<'_, Msg>, event: Event) {
        let (w, h) = cx.size();
        let l = lay(w, h);
        // a press the window lost is let go of, everywhere, before anything else
        if press::is_lost(&event) {
            self.let_go(cx);
            if event == Event::Focus(false) {
                // Alt+Tab took the keyboard: the release of Alt never comes, and menus close
                self.page.strip.close();
                self.page.col_menu = None;
            }
            return;
        }
        // the window's place is saved once it has been still for a moment
        if matches!(event, Event::Moved { .. } | Event::Resize { .. }) {
            let at = self.place.changed(cx.now());
            cx.timer_at("place", at);
            if matches!(event, Event::Moved { .. }) {
                return;
            }
        }
        // the popups first: the header's menu of columns, then the menu bar
        if self.columns_event(cx, &event) || self.strip_event(cx, &event) {
            return;
        }
        if self.page.on_search() {
            // the search box: it answers its own presses, keys, menu and input method
            let focused = self.page.focus == Focus::Field;
            match self.page.field.on_event(cx, &mut self.page.input, l.field, focused, &event) {
                FieldOutcome::Unused => {}
                FieldOutcome::Focus => {
                    self.page.focus = Focus::Field;
                    cx.request_redraw_all();
                    return;
                }
                FieldOutcome::Edited => {
                    self.page.said = None;
                    self.search();
                    cx.request_redraw_all();
                    return;
                }
                _ => return,
            }
            // then the results' scroll bar
            let (mut vp, bars) = self.bars(l.rows);
            let out = self.bar.input_event(cx, &mut vp, bars, &event);
            if out.scrolled {
                self.page.scroll = vp.offset.1 as f32;
            }
            if out.over {
                if self.page.hover.take().is_some() {
                    cx.request_redraw_all();
                }
                return;
            }
        }
        match event {
            Event::PointerMove { x, y } => {
                self.pointer = (x, y);
                if self.header_down {
                    // an edge being dragged, or a title on its way to another place
                    if self.page.table.drag_to(l.header, x, y) {
                        cx.request_redraw_all();
                    }
                    return;
                }
                let t = self.target(w, h, x, y);
                cx.set_cursor(match t {
                    Some(Hover::Header(HeaderHit::Edge(_))) => Cursor::ResizeEw,
                    None | Some(Hover::Row(_)) if self.page.on_search() && self.page.field.text_rect(l.field).contains(x, y) => Cursor::Text,
                    _ => Cursor::Default,
                });
                if t != self.page.hover {
                    self.page.hover = t;
                    cx.request_redraw_all();
                }
            }
            Event::PointerLeave => {
                if self.page.hover.take().is_some() {
                    cx.request_redraw_all();
                }
            }
            Event::Press { x, y, button: Button::Left, clicks } => {
                let t = self.target(w, h, x, y);
                match t {
                    Some(Hover::Caption(_) | Hover::Tab(_)) => {
                        self.page.armed.press(t.unwrap_or(Hover::Clear));
                    }
                    Some(Hover::Header(_)) => {
                        if table::header_check_hit(&self.page.table, l.header, 0, x, y) {
                            self.page.toggle_all();
                        } else if self.page.table.press_movable(l.header, x, y).is_some() {
                            self.header_down = true;
                        }
                    }
                    Some(Hover::Row(i)) => {
                        self.page.focus = Focus::Rows;
                        self.page.cursor = Some(i);
                        let row = self.page.rows(l.rows).rect(l.rows, i);
                        if self.page.table.column_at(row, x) == Some(0) {
                            self.page.toggle_pick(i);
                        }
                    }
                    Some(Hover::Clear) => {}
                    None if y < chrome::TITLE_H => {
                        if clicks == 2 {
                            cx.title_double_click();
                        } else {
                            cx.drag_window();
                        }
                        return;
                    }
                    None => {}
                }
                cx.request_redraw_all();
            }
            // a secondary press on the header: the menu that hides, shows and resets columns
            Event::Press { x, y, button: Button::Right, .. } => {
                if matches!(self.target(w, h, x, y), Some(Hover::Header(_))) {
                    self.open_columns(cx, x, y);
                }
            }
            Event::Release { x, y, button: Button::Left } => {
                if std::mem::take(&mut self.header_down) {
                    match self.page.table.release_at(l.header, x, y) {
                        HeaderRelease::Click(k) => {
                            if self.page.table.toggle_sort(k).is_some() {
                                self.search();
                                self.save_table();
                            }
                        }
                        HeaderRelease::Resized(_) | HeaderRelease::Moved(_) => self.save_table(),
                        _ => {}
                    }
                    cx.request_redraw_all();
                    return;
                }
                let over = self.target(w, h, x, y);
                let Some(fired) = self.page.armed.release(over.as_ref()) else {
                    cx.request_redraw_all();
                    return;
                };
                match fired {
                    Hover::Caption(WinButton::Close) => return self.quit(cx),
                    Hover::Caption(WinButton::Max) => cx.toggle_maximize(),
                    Hover::Caption(WinButton::Min) => cx.minimize(),
                    Hover::Tab(i) => self.show_tab(cx, i),
                    _ => {}
                }
                cx.request_redraw_all();
            }
            Event::Wheel { dy, .. } => {
                if self.page.on_search() && l.rows.contains(self.pointer.0, self.pointer.1) {
                    let rows = self.page.rows(l.rows);
                    let to = rows.clamp_scroll(rows.scroll - dy);
                    if to != self.page.scroll {
                        self.page.scroll = to;
                        self.page.hover = self.target(w, h, self.pointer.0, self.pointer.1);
                        cx.request_redraw_all();
                    }
                }
            }
            // the Menu key or Shift+F10 on the results: the columns' menu, by the keyboard
            Event::MenuKey { .. } if self.page.on_search() && self.page.focus == Focus::Rows => {
                self.open_columns(cx, l.header.x + 40.0, l.header.bottom());
            }
            Event::Key(k) => {
                let Some(name) = k.name else { return };
                // the menu bar's shortcuts, which work with its menus closed
                let shortcut = match (&name, k.mods) {
                    (KeyName::Char('f'), Mods { ctrl: true, shift: false, alt: false, .. }) => Some(Cmd::SearchNames),
                    (KeyName::Char('e'), Mods { ctrl: true, shift: false, alt: false, .. }) => Some(Cmd::Explore),
                    (KeyName::Char('p'), Mods { ctrl: true, shift: true, alt: false, .. }) => Some(Cmd::CopyPath),
                    _ => None,
                };
                if let Some(cmd) = shortcut {
                    if !k.repeat {
                        self.run(cx, cmd);
                    }
                    return;
                }
                if !self.page.on_search() {
                    return;
                }
                let rows = !self.page.hits.rows.is_empty();
                match (self.page.focus, name) {
                    (Focus::Rows, KeyName::F(10)) if k.mods.shift => return self.open_columns(cx, l.header.x + 40.0, l.header.bottom()),
                    (Focus::Field, KeyName::Down | KeyName::Tab) if rows => {
                        self.page.focus = Focus::Rows;
                        if self.page.cursor.is_none() {
                            self.page.nav(l.rows, Nav::Home);
                        }
                    }
                    (Focus::Rows, KeyName::Escape | KeyName::Tab) => self.page.focus = Focus::Field,
                    (Focus::Rows, KeyName::Up) if self.page.cursor == Some(0) => self.page.focus = Focus::Field,
                    (Focus::Rows, KeyName::Up) => self.page.nav(l.rows, Nav::Up),
                    (Focus::Rows, KeyName::Down) => self.page.nav(l.rows, Nav::Down),
                    (Focus::Rows, KeyName::PageUp) => self.page.nav(l.rows, Nav::PageUp),
                    (Focus::Rows, KeyName::PageDown) => self.page.nav(l.rows, Nav::PageDown),
                    (Focus::Rows, KeyName::Home) => self.page.nav(l.rows, Nav::Home),
                    (Focus::Rows, KeyName::End) => self.page.nav(l.rows, Nav::End),
                    (Focus::Rows, KeyName::Space) if !k.repeat => {
                        if let Some(c) = self.page.cursor {
                            self.page.toggle_pick(c);
                        }
                    }
                    _ => return,
                }
                cx.request_redraw_all();
            }
            Event::Theme { dark } => self.theme(cx, dark),
            Event::Contrast(_) => {
                let hc = cx.high_contrast();
                self.page.set_theme(self.page.dark, hc);
                cx.request_redraw_all();
            }
            Event::Focus(true) => cx.request_redraw_all(),
            Event::CloseRequested => self.quit(cx),
            _ => {}
        }
    }

    fn message(&mut self, cx: &mut Cx<'_, Msg>, message: Msg) {
        match message {
            Msg::Theme => {
                let dark = platform::system_is_dark();
                self.theme(cx, dark);
            }
            Msg::Reading(label) => {
                self.page.reading.push(label);
                cx.request_redraw_all();
            }
            Msg::Place(label, result) => {
                if let Some(at) = self.page.reading.iter().position(|r| *r == label) {
                    self.page.reading.remove(at);
                }
                match result {
                    Ok(place) => self.page.places.push(Arc::new(place)),
                    Err(why) => self.page.failed.push((label, why)),
                }
                // what is typed already is searched in the place that has just come
                self.search();
                cx.request_redraw_all();
            }
            Msg::Hits(hits) => {
                if self.page.set_hits(hits, self.gen) {
                    cx.request_redraw_all();
                }
            }
        }
    }

    fn timer_fired(&mut self, cx: &mut Cx<'_, Msg>, name: &str) {
        match name {
            "close" => return self.quit(cx),
            "place" => {
                if let Some(value) = self.place.capture(cx.now(), cx.window()).filter(|_| self.saves) {
                    save_setting(PLACE_KEY, value, false);
                }
                return;
            }
            _ => {}
        }
        let (w, h) = cx.size();
        let l = lay(w, h);
        self.page.field.on_timer(cx, &mut self.page.input, l.field, name);
        let (mut vp, bars) = self.bars(l.rows);
        if self.bar.on_timer(cx, &mut vp, bars, name).scrolled {
            self.page.scroll = vp.offset.1 as f32;
        }
    }

    fn draw(&mut self, cx: &mut Cx<'_, Msg>, p: &mut Painter, damage: Rect) {
        let (w, h) = cx.size();
        let active = cx.focused();
        let l = lay(w, h);
        let typing = self.page.on_search() && self.page.focus == Focus::Field && !self.page.strip.is_active() && self.page.col_menu.is_none();
        let focused = typing && active;
        let caret_on = self.page.field.field_mut().blink_caret(cx.anim(), "search", self.blink, focused);
        let view = View { w, h, active, maximized: cx.maximized(), caret_on, bar_active: self.bar.active().0 };
        let sliding = self.tab_moved.is_some_and(|at| cx.now().saturating_duration_since(at) < TAB_SLIDE);
        // The menus are frosted: each keeps a blurred copy of the page under it, taken when it
        // opens. When this frame draws the page under an open menu with anything changed, the
        // menus are told first, and take a new copy. The copy is read from the frame, which
        // outside this frame's damage still holds the last frame's menu: a frame whose damage
        // does not hold the menus and the blur's reach round them (the caret's blink, the
        // tabs' line) leaves the copy as it is and asks for one that does.
        let reach = self.page.menu_bounds().map(|b| within(b.inset(-page::GLASS_REACH), Rect::new(0.0, 0.0, w, h)));
        match reach {
            Some(reach) => {
                let stamp = self.page.under_stamp(&view);
                if sliding || self.under != Some(stamp) {
                    if holds(damage, reach) || self.under_asked {
                        self.page.under_changed();
                        (self.under, self.under_asked) = (Some(stamp), false);
                    } else {
                        cx.request_redraw(reach);
                        self.under_asked = true;
                    }
                }
            }
            None => (self.under, self.under_asked) = (None, false),
        }
        self.page.paint(p, &view, Some(cx.anim()));
        if focused {
            // the caret's blink redraws the field only
            cx.animating(l.field);
        }
        if sliding {
            // the line under the tabs is on its way to the tab just picked; an open menu over
            // it takes a new copy on each of those frames
            cx.animating(l.tabs);
            if let Some(reach) = reach {
                cx.animating(reach);
            }
        } else {
            self.tab_moved = None;
        }
        // The input method is allowed while the box has the keyboard, its candidate window by
        // the box's text. (The framed field gives no caret rectangle to place it exactly.)
        let ime = typing && !self.page.input.menu_open();
        cx.set_ime_focus(ime.then(|| self.page.field.text_rect(l.field)));
        if !chrome::NATIVE_FRAME {
            // Windows 11's snap layouts over the maximize button, clear of the resize band
            let mut max = caption(w, WinButton::Max);
            if !cx.maximized() {
                max.y += window::EDGE;
                max.h -= window::EDGE;
            }
            cx.set_maximize_button(Some(max));
        }
        self.marks.drawn.get_or_insert_with(Instant::now);
    }

    fn presented(&mut self, cx: &mut Cx<'_, Msg>, report: &Presented) {
        if !self.time || !report.ok {
            return;
        }
        if !report.on_screen {
            // the first frame goes to the window while it is still hidden
            self.marks.presented_hidden.get_or_insert(report.at);
            return;
        }
        // The first frame the system took for a window that is shown: it holds the search box,
        // as every frame does. Timed from the process's creation as Windows recorded it.
        let m = &self.marks;
        let at = |t: Option<Instant>| t.map_or_else(|| "?".to_string(), |t| format!("{:.1}", clock::ms(t)));
        println!("first paint: {:.1} ms", clock::ms(report.at));
        println!(
            "  from the process's creation{}: main entered {} ms, window made {} ms, first frame drawn {} ms, presented to the hidden window {} ms, shown and presented {:.1} ms",
            if clock::known() { "" } else { " (NOT KNOWN: counted from main instead)" },
            at(m.main),
            at(m.window),
            at(m.drawn),
            at(m.presented_hidden),
            clock::ms(report.at),
        );
        let steps: Vec<String> = m.steps.iter().map(|(what, t)| format!("{what} {:.1}", clock::ms(*t))).collect();
        println!("  steps: {}", steps.join(", "));
        println!("  background {}, scale {}, size {:?}, window has the keyboard {}, icon font {}", cx.background(), cx.scale(), cx.size(), cx.focused(), self.page.icon_face);
        self.time = false;
        cx.exit();
    }
}

/// The part of `r` inside `area`.
fn within(r: Rect, area: Rect) -> Rect {
    let (x, y) = (r.x.max(area.x), r.y.max(area.y));
    Rect::new(x, y, (r.right().min(area.right()) - x).max(0.0), (r.bottom().min(area.bottom()) - y).max(0.0))
}

/// Whether `outer` holds all of `inner`, to half a pixel.
fn holds(outer: Rect, inner: Rect) -> bool {
    outer.x <= inner.x + 0.5 && outer.y <= inner.y + 0.5 && outer.right() >= inner.right() - 0.5 && outer.bottom() >= inner.bottom() - 0.5
}

/// What the command line asked for.
#[derive(Default)]
struct Args {
    folders: Vec<PathBuf>,
    time: bool,
    seconds: Option<u64>,
    shot: Option<PathBuf>,
    query: String,
    dark: Option<bool>,
    scale: f32,
    size: (f32, f32),
    /// Pictures only: the tab shown, a menu of the bar open (its title, and how many rows
    /// down the keyboard went before Right), the columns' menu open, columns hidden.
    tab: Option<usize>,
    menu: Option<(String, usize)>,
    /// Pictures only: the menu is opened by a press on its title, as the pointer opens it (no
    /// access keys underlined), in place of the keyboard's way.
    by_pointer: bool,
    columns_menu: bool,
    hide: Vec<String>,
    /// Pictures of a view alone (`--view tree|files`): the folder shown as another path, the
    /// levels of the tree opened, the rows picked (a click and Ctrl+clicks, then a Shift+click
    /// run), the titles clicked, the columns brought back, and the file type picked.
    view: Option<String>,
    shown_as: Option<PathBuf>,
    expand: usize,
    picks: Vec<usize>,
    run: Option<(usize, usize)>,
    sorts: Vec<usize>,
    show: Vec<String>,
    ext: Option<String>,
}

fn args() -> Args {
    let mut a = Args { scale: 1.0, size: page::SIZE, ..Args::default() };
    let mut it = std::env::args_os().skip(1);
    while let Some(x) = it.next() {
        let mut text = || it.next().map(|v| v.to_string_lossy().into_owned()).unwrap_or_default();
        match x.to_str() {
            Some("--time-first-paint") => a.time = true,
            Some("--seconds") => a.seconds = text().parse().ok(),
            Some("--screenshot") => a.shot = it.next().map(PathBuf::from),
            Some("--query") => a.query = text(),
            Some("--dark") => a.dark = Some(true),
            Some("--light") => a.dark = Some(false),
            Some("--scale") => a.scale = text().parse().ok().filter(|s: &f32| s.is_finite() && *s >= 0.5 && *s <= 4.0).unwrap_or(1.0),
            Some("--size") => {
                let v = text();
                if let Some((w, h)) = v.split_once('x').and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))) {
                    if w >= page::MIN_SIZE.0 && h >= page::MIN_SIZE.1 && w <= 8000.0 && h <= 8000.0 {
                        a.size = (w, h);
                    }
                }
            }
            Some("--tab") => a.tab = text().parse().ok().filter(|t| *t < page::TABS.len()),
            Some("--menu") => {
                let v = text();
                let (title, downs) = v.split_once(':').unwrap_or((&v, "0"));
                a.menu = Some((title.to_string(), downs.parse().unwrap_or(0)));
            }
            Some("--by-pointer") => a.by_pointer = true,
            Some("--columns-menu") => a.columns_menu = true,
            Some("--hide") => a.hide.push(text()),
            Some("--show") => a.show.push(text()),
            Some("--view") => a.view = Some(text()),
            Some("--as") => a.shown_as = Some(PathBuf::from(text())),
            Some("--expand") => a.expand = text().parse().unwrap_or(0),
            Some("--pick") => a.picks = text().split(',').filter_map(|v| v.parse().ok()).collect(),
            Some("--pick-run") => a.run = text().split_once('-').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))),
            Some("--sort") => a.sorts.extend(text().parse::<usize>().ok()),
            Some("--select-type") => a.ext = Some(text()),
            _ => a.folders.push(PathBuf::from(x)),
        }
    }
    a
}

/// `--screenshot`: the window drawn into a bitmap and written as a PNG, with no window.
/// The folders given are read and the query searched before the picture is drawn, on this
/// thread. Nothing of the user's is read or written: no settings, no saved scans.
fn screenshot(a: &Args, out: &std::path::Path) -> Result<(), String> {
    sprawl_shell::settings::READ_ONLY.store(true, Ordering::Relaxed);
    let dark = a.dark.unwrap_or_else(platform::system_is_dark);
    let mut gfx = Gfx::new();
    if let Some(kind) = &a.view {
        return view_screenshot(a, out, kind, dark, &mut gfx);
    }
    let mut page = Page::new(dark, false, &Settings::default(), gfx.has_system_icon(page::icon::SEARCH));
    if let Some(tab) = a.tab {
        page.tab = tab;
    }
    for title in &a.hide {
        let k = page.table.columns().iter().position(|c| c.title.eq_ignore_ascii_case(title)).ok_or_else(|| format!("no column {title}"))?;
        page.table.set_shown(k, false);
    }
    for f in &a.folders {
        match find::scan(f) {
            Ok(place) => page.places.push(Arc::new(place)),
            Err(why) => page.failed.push((f.display().to_string(), why)),
        }
    }
    if !a.query.is_empty() {
        page.field.field_mut().set_text(&a.query);
        if let Some(hits) = find::search(&page.places, &a.query, page.sort(), 1, &AtomicBool::new(false)) {
            page.set_hits(hits, 1);
        }
    }
    let (w, h) = a.size;
    let view = View { w, h, active: true, maximized: false, caret_on: true, bar_active: false };
    let mut bmp = mdshared_text::Bitmap::new((w * a.scale).round() as u32, (h * a.scale).round() as u32);
    let mut p = Painter::new(&mut bmp, &mut gfx, a.scale);
    // drawn once so the bar and the header know their places, then the menu asked for is
    // opened as the keyboard or a secondary press would open it, and the picture drawn
    page.paint(&mut p, &view, None);
    if let Some((title, downs)) = &a.menu {
        let at = ["file", "options", "help"].iter().position(|t| t.eq_ignore_ascii_case(title)).ok_or_else(|| format!("no menu {title}"))?;
        if a.by_pointer {
            let title = page.strip.title_rect(at);
            let _ = page.strip.press(title.cx(), title.cy());
        } else {
            page.strip.open_menu(at);
        }
        for _ in 0..*downs {
            page.strip.key(&KeyName::Down, Mods::default());
        }
        if *downs > 0 {
            page.strip.key(&KeyName::Right, Mods::default());
        }
    }
    if a.columns_menu {
        let l = lay(w, h);
        let at = page.table.cell(l.header, 2);
        let mut menu = Menu::new(page.table.column_menu("Reset columns", |c| c), at.cx(), l.header.bottom(), false).with_look(page::menu_look());
        menu.step(true);
        page.col_menu = Some(menu);
    }
    page.paint(&mut p, &view, None);
    drop(p);
    bmp.write_png(out).map_err(|e| format!("{}: {e}", out.display()))
}

/// What a picture's run needs of a view, the same for Tree View and File View.
trait Shot {
    fn load(&mut self, scan: Arc<listing::Scan>);
    fn grid(&mut self) -> &mut listing::Grid;
    fn types(&mut self) -> &mut listing::Types;
    fn sort(&mut self, column: usize) -> bool;
    fn click(&mut self, row: usize, ctrl: bool, shift: bool);
    fn open(&mut self, depth: usize);
    fn draw(&mut self, p: &mut Painter, skin: &listing::Skin, area: Rect);
    fn draw_menu(&mut self, p: &mut Painter, skin: &listing::Skin, w: f32, h: f32);
    /// The footer's two sides.
    fn footer(&self) -> (String, String);
}

impl Shot for tree_view::TreeView {
    fn load(&mut self, scan: Arc<listing::Scan>) {
        self.set_scan(Some(scan));
    }
    fn grid(&mut self) -> &mut listing::Grid {
        &mut self.grid
    }
    fn types(&mut self) -> &mut listing::Types {
        &mut self.types
    }
    fn sort(&mut self, column: usize) -> bool {
        self.sort_by_column(column)
    }
    fn click(&mut self, row: usize, ctrl: bool, shift: bool) {
        self.click_row(row, ctrl, shift);
    }
    fn open(&mut self, depth: usize) {
        self.open_to(depth);
    }
    fn draw(&mut self, p: &mut Painter, skin: &listing::Skin, area: Rect) {
        tree_view::TreeView::draw(self, p, skin, area, false);
    }
    fn draw_menu(&mut self, p: &mut Painter, skin: &listing::Skin, w: f32, h: f32) {
        tree_view::TreeView::draw_menu(self, p, skin, w, h);
    }
    fn footer(&self) -> (String, String) {
        (self.footer_left(), self.footer_right())
    }
}

impl Shot for file_view::FileView {
    fn load(&mut self, scan: Arc<listing::Scan>) {
        self.set_scan(Some(scan));
    }
    fn grid(&mut self) -> &mut listing::Grid {
        &mut self.grid
    }
    fn types(&mut self) -> &mut listing::Types {
        &mut self.types
    }
    fn sort(&mut self, column: usize) -> bool {
        self.sort_by_column(column)
    }
    fn click(&mut self, row: usize, ctrl: bool, shift: bool) {
        self.click_row(row, ctrl, shift);
    }
    fn open(&mut self, _depth: usize) {}
    fn draw(&mut self, p: &mut Painter, skin: &listing::Skin, area: Rect) {
        file_view::FileView::draw(self, p, skin, area, false);
    }
    fn draw_menu(&mut self, p: &mut Painter, skin: &listing::Skin, w: f32, h: f32) {
        file_view::FileView::draw_menu(self, p, skin, w, h);
    }
    fn footer(&self) -> (String, String) {
        (self.footer_left(), self.footer_right())
    }
}

/// `--screenshot` with `--view tree|files`: one of the two views drawn alone on the window's
/// ground, with its footer, over the first folder given. The folder may be shown as another
/// path (`--as`) so no real path is on the picture.
fn view_screenshot(a: &Args, out: &std::path::Path, kind: &str, dark: bool, gfx: &mut Gfx) -> Result<(), String> {
    let folder = a.folders.first().ok_or("--view needs a folder")?;
    let scan = Arc::new(listing::Scan::read(folder, a.shown_as.as_deref())?);
    let skin = listing::Skin::new(dark, false, gfx.has_system_icon(page::icon::SEARCH));
    let settings = Settings::default();
    let mut tree;
    let mut files;
    let view: &mut dyn Shot = match kind {
        "tree" => {
            tree = tree_view::TreeView::new(&settings);
            &mut tree
        }
        "files" => {
            files = file_view::FileView::new(&settings);
            &mut files
        }
        other => return Err(format!("no view {other}: tree or files")),
    };
    view.load(scan);
    let column = |view: &mut dyn Shot, title: &str| view.grid().table.columns().iter().position(|c| c.title.eq_ignore_ascii_case(title)).ok_or_else(|| format!("no column {title}"));
    for title in &a.hide {
        let k = column(view, title)?;
        view.grid().table.set_shown(k, false);
    }
    for title in &a.show {
        let k = column(view, title)?;
        view.grid().table.set_shown(k, true);
    }
    for &c in &a.sorts {
        view.sort(c);
    }
    view.open(a.expand);
    for (i, &k) in a.picks.iter().enumerate() {
        view.click(k, i > 0, false);
    }
    if let Some((x, y)) = a.run {
        view.click(x, false, false);
        view.click(y, false, true);
    }
    if let Some(ext) = &a.ext {
        view.types().selected = Some(ext.clone());
    }
    let (w, h) = a.size;
    let area = Rect::new(20.0, 16.0, w - 40.0, h - 16.0 - 40.0);
    let mut bmp = mdshared_text::Bitmap::new((w * a.scale).round() as u32, (h * a.scale).round() as u32);
    let mut p = Painter::new(&mut bmp, gfx, a.scale);
    // drawn once so the columns know their places, then the menu asked for is opened as a
    // secondary press on a title opens it, and the picture drawn
    p.fill(Rect::new(0.0, 0.0, w, h), skin.pal.page);
    view.draw(&mut p, &skin, area);
    if a.columns_menu {
        let (card, _) = listing::panes(area);
        let g = listing::geo(card);
        let at = view.grid().table.cell(g.header, 2);
        view.grid().open_menu(at.cx(), g.header.bottom());
        if let Some(menu) = &mut view.grid().col_menu {
            menu.step(true);
        }
    }
    p.fill(Rect::new(0.0, 0.0, w, h), skin.pal.page);
    view.draw(&mut p, &skin, area);
    let (left, right) = view.footer();
    let foot = Rect::new(0.0, h - 30.0, w, 30.0);
    let right_w = p.text_right(Face::Ui, 12.0, foot.right() - 20.0, foot.cy(), &right, skin.pal.faint);
    p.text(Face::Ui, 12.0, 20.0, foot.cy(), &left, skin.pal.faint, (foot.w - 60.0 - right_w).max(0.0));
    view.draw_menu(&mut p, &skin, w, h);
    drop(p);
    bmp.write_png(out).map_err(|e| format!("{}: {e}", out.display()))
}

fn main() {
    let main = Instant::now();
    clock::born();
    let a = args();
    if let Some(out) = &a.shot {
        if let Err(e) = screenshot(&a, out) {
            eprintln!("sprawl-next: {e}");
            std::process::exit(1);
        }
        return;
    }
    // The settings (one small file) are read on another thread while the window is made: the
    // window's place, the table's columns and the menus' ticks need them before the first
    // frame, and the read costs a few milliseconds the window need not wait for.
    let reading = std::thread::spawn(Settings::load);
    let mut marks = Marks { main: Some(main), ..Marks::default() };
    marks.step("arguments read");
    let dark = platform::system_is_dark();
    marks.step("theme asked");
    let mut page = Page::new(dark, false, &Settings::default(), false);
    marks.step("page made");
    if !a.query.is_empty() {
        // searched as soon as a place is read
        page.field.field_mut().set_text(&a.query);
    }
    let app = Next {
        page,
        proxy: None,
        settings: Some(reading),
        folders: a.folders,
        gen: 0,
        cancel: Arc::new(AtomicBool::new(false)),
        bar: BarPointer::new(),
        header_down: false,
        place: Saver::new(),
        saves: !a.time,
        tab_moved: None,
        blink: None,
        pointer: (-1.0, -1.0),
        time: a.time,
        marks,
        seconds: a.seconds,
        under: None,
        under_asked: false,
    };
    // `dark` is kept by the host through the system's settings changes (the toolkit's W14)
    let config = Config::new(page::TITLE).size(page::SIZE.0, page::SIZE.1).min_size(page::MIN_SIZE.0, page::MIN_SIZE.1).app_id("Sprawl").dark(dark).background_from_env();
    if let Err(e) = host::run(config, app) {
        eprintln!("sprawl-next: {e}");
        std::process::exit(1);
    }
}
