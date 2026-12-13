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

use mdshared_ui::gfx::{Painter, Rect};
use mdshared_ui::host::{Cx, Event};
use mdshared_ui::theme::Palette;
use sprawl_core::Tree;
use sprawl_shell::settings::Settings;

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
    /// The whole scan (never the filter's view of it), when it began, and whether a scan runs:
    /// what the Advisor looks at and checks a clean-up against.
    pub whole: Option<&'a Arc<Tree>>,
    pub began: Option<std::time::SystemTime>,
    /// The volume observations made when the whole scan was read.
    pub volumes: &'a [sprawl_shell::drives::VolumeStamp],
    /// The scan on screen by the window's scan generation (0: none): what a clean-up's
    /// rescans are tagged with.
    pub scan_id: u64,
    pub scanning: bool,
    /// A filter is on: its view on screen, or a new scan held for its view (then `tree` is
    /// None). The Advisor gives no advice while it is.
    pub filtered: bool,
}

/// What a picture's run asks of a view (`--expand`, `--pick`, `--pick-run`, `--sort`, `--show`,
/// `--hide`, `--select-type`, `--columns-menu`, `--row-menu`).
#[derive(Default, Clone)]
pub struct Picture {
    pub expand: usize,
    pub picks: Vec<usize>,
    pub run: Option<(usize, usize)>,
    pub sorts: Vec<usize>,
    pub show: Vec<String>,
    pub hide: Vec<String>,
    pub ext: Option<String>,
    pub columns_menu: bool,
    pub row_menu: Option<usize>,
    /// The Cleaners page's steps (`--cleaners <step>`, repeatable; see
    /// `CleanersPage::picture_steps`).
    pub cleaners: Vec<String>,
    /// The Advisor page's steps (`--advisor <step>`, repeatable; see
    /// `AdvisorPage::picture_steps`).
    pub advisor: Vec<String>,
    /// The History folder a picture reads (`--history-root`): the Advisor's growth reads it.
    pub history: Option<PathBuf>,
}

/// The rows a command acts on, as a body keeps them: three different sets, which a command must
/// not mix up. File > Explore Folder, Command Prompt Here and Copy Path act on `primary`;
/// a delete would act on `top`.
// the sets a delete and a several-row command will take (the port's later steps); read by the tests now
#[allow(dead_code)]
#[derive(Default, Debug, PartialEq)]
pub struct RowTargets {
    /// The primary row: the one clicked or the keyboard is on (the WinUI front end's
    /// `selected_path`), the root included.
    pub primary: Option<PathBuf>,
    /// The primary row's node number in the tree on screen.
    pub primary_node: Option<usize>,
    /// Every row picked, those inside a picked folder and the root included (at most 100,000
    /// paths; `picked_count` is the whole number).
    pub picked: Vec<PathBuf>,
    pub picked_count: usize,
    /// The top-most picked rows: what is inside another picked folder is left out, and the root
    /// (what a delete counts; the Windows menu is refused when `top_count` is more than one).
    pub top: Vec<PathBuf>,
    pub top_count: usize,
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
    /// Shift+F10 asked, so the menu opens with its first row lit. From a view `paths` is the
    /// primary row alone, and `picked` the top-most rows picked (what the Windows menu counts).
    RowMenu { surface: Surface, paths: Vec<PathBuf>, picked: usize, on_scan: bool, x: f32, y: f32, by_key: bool },
    /// Shift+right-click on a row: Explorer's own menu for it, straight away (`picked` is how
    /// many rows are picked, which it is refused for when more than one).
    WindowsMenu { path: PathBuf, on_scan: bool, picked: usize },
    /// The body took it, and has a setting of its own to keep (the columns it was left with):
    /// the settings key and its line, written through the window's settings code.
    Saved(&'static str, String),
    /// The body took it, and asks the window to show tab `n` (the Advisor's Application caches
    /// open the Cleaners tab).
    Tab(usize),
    /// The body took it, and asks the window to restart as administrator (the Advisor's "As
    /// administrator" group).
    RestartAdmin,
    /// The Advisor's direct "Delete..." of the finding at `path`, whose row is node `node` of the
    /// scan on screen: the window's manual Delete takes it (`deleting.rs`).
    Delete { node: usize, path: PathBuf },
    /// Start a fresh disk scan of the Advisor review's source.
    ScanAgain { scan_id: u64, root: PathBuf },
    /// The body took it, and asks the window to show something on the map and the tree (the
    /// Advisor's Show in Tree, and Growth's History and Tideline).
    Map(MapAsk),
    AiSetup,
    AiFilter(String),
    AiReview { cleaners: bool },
}

/// A change of the Advisor's Keep list asked for in Settings: Add of a typed path, Remove of a
/// path as its row showed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeepEdit {
    Add(String),
    Remove(PathBuf),
}

/// What a Delete in a view takes (1.0.16's `delete` on Tree View's or File View's picks).
#[derive(Debug, PartialEq, Eq)]
pub enum DeleteRows {
    /// Nothing picked.
    Nothing,
    /// File View: something picked is not a file of the list (1.0.16's `scan_picks_hidden`).
    Stale,
    One(usize),
    /// Several, top-most (or, in Tree View, the marks when one is marked with the keyboard
    /// elsewhere, as 1.0.16's `delete_many`).
    Many(Vec<usize>),
}

/// What a body asks of the tree and the map. Nodes are of the scan on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapAsk {
    /// Tree View on this row, its ancestors open.
    Reveal(usize),
    /// The map's History panel open on the oldest scan, playing.
    PlayHistory,
    /// The map's Tideline view.
    Tideline,
    /// The map coloured by growth.
    PaintGrowth,
}

/// What a body asks of the window between its own events (on a wake): a redraw, the scan
/// brought up to date after a clean-up (each path read again, or None when it is gone), the
/// window closed now that a clean-up asked to stop for a close has stopped.
#[derive(Default)]
pub struct Background {
    pub redraw: bool,
    pub rescans: Vec<(PathBuf, Option<Tree>)>,
    /// The scan the clean-up ran on (the window's scan generation): the rescans go into that
    /// scan only, never into one that replaced it.
    pub rescans_scan: Option<u64>,
    pub close: bool,
}

/// A command of the menu bar or the row menu that acts on a view's rows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewCmd {
    /// File > Reset tree expansion (F4).
    Reset,
    /// File > Expand All (Shift+F4), the row menu's Expand All: the keyboard's row and all under it.
    ExpandAll,
    /// File > Select Parent (F6).
    SelectParent,
    /// File > Reselect Child (Shift+F6).
    ReselectChild,
    /// Options > Sort by, a column by its title.
    Sort(&'static str),
    /// Options > Sort by > Reverse Order.
    Reverse,
    /// File > Copy file and size info to clipboard (Ctrl+Shift+C), the row menu's Copy Name and Size.
    CopyInfo,
    /// Options > Show > File Types changed: the panes are laid out again.
    Layout,
}

/// What a body did with a [`ViewCmd`].
#[derive(Default, Debug, PartialEq)]
pub struct Done {
    /// The body has no such thing to do (a sort by a column it does not show).
    pub refused: bool,
    /// The view's rows are still being prepared for the scan on screen: the command was not
    /// run, and the window says so.
    pub preparing: bool,
    /// The command did something (the picture changed); false when there was nothing to do.
    pub redraw: bool,
    /// Text for the clipboard, and what to say about it.
    pub copy: Option<(String, String)>,
    pub save: Option<(&'static str, String)>,
}

/// A tab's page: Tree View, File View, and the later ones.
pub trait Body {
    fn set_table_row_height(&mut self, _height: f32) {}

    /// Draws the pane's room. The window has drawn the card round it and clips to it; a body
    /// paints inside and changes nothing else.
    fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame);

    /// An event while this tab is shown and no popup took it (pointer events are in window
    /// px). Moves, presses, releases, the wheel, keys and timers all come here.
    fn event(&mut self, _cx: &mut Cx<'_, crate::Msg>, _event: &Event, _pane: Rect, _f: &Frame) -> Took {
        Took::Unused
    }

    /// The tab was left for another (not: the window lost the keyboard): [`hide`](Self::hide),
    /// and the picks made go.
    /// Clears pointer hover when another part of the page takes the pointer.
    fn pointer_leave(&mut self) -> bool {
        false
    }

    fn leave(&mut self) {
        self.hide();
    }

    /// The rows a command acts on: the primary row, every row picked, and the top-most of those.
    #[allow(dead_code)]
    fn targets(&self) -> RowTargets {
        RowTargets::default()
    }

    /// The primary row's node number in the tree on screen (what [`targets`](Self::targets)
    /// names `primary_node`), without the lists of paths `targets` builds.
    fn primary_node(&self) -> Option<usize> {
        None
    }

    /// The Advisor's report and the tree it was made from, for the map's Risk and Owner colours.
    fn map_advice(&self) -> Option<(&Arc<Tree>, &sprawl_shell::advisor_report::Report)> {
        None
    }

    fn part_map_lens(&self, _tree: &Arc<Tree>) -> Option<Arc<Vec<u8>>> {
        None
    }

    /// The Advisor keeps the bridge up to date with the scan and its shared Cleaners state.
    fn publish_mcp(&mut self, _bridge: &mut crate::mcp_bridge::Bridge, _display: &crate::mcp_bridge::Display<'_>) {}

    /// The paths of the clean-ups this body started since the last call, with when each began:
    /// the window does not pulse the map for the folder changes they make.
    fn take_own_deletes(&mut self) -> Vec<(Vec<String>, std::time::Instant)> {
        Vec::new()
    }

    /// What this body has running, for the activity pill: it sets what runs and leaves the rest
    /// as it is. Reads and changes nothing.
    fn jobs(&self, _running: &mut sprawl_shell::jobs::Running) {}

    /// A command from another tab acts on this body's tree with the row the user had there: node
    /// `node` becomes the row this body is on, its folders opened. `redraw` when it did;
    /// `preparing` when this body's rows are not made yet; `refused` when it has no such thing.
    fn carry(&mut self, _node: usize, _pane: Rect, _f: &Frame) -> Done {
        Done { refused: true, ..Done::default() }
    }

    /// The tree on screen was replaced (a new scan, a filter on or off): rows, picks and
    /// places in the old one mean nothing now.
    fn tree_changed(&mut self, _tree: Option<&Arc<Tree>>) {}

    fn tree_patched(&mut self, tree: Option<&Arc<Tree>>) {
        self.tree_changed(tree);
    }

    /// A number that changes whenever [`paint`](Self::paint) would draw anything else, for the
    /// frosted menus' copy of what is under them (`Page::under_stamp`).
    fn stamp(&self) -> u64 {
        0
    }

    /// The body draws its own cards (the window then draws none round the pane).
    fn own_cards(&self) -> bool {
        false
    }

    /// What the footer says: its left and right sides. None: the window's own.
    fn footer(&self) -> Option<(String, String)> {
        None
    }

    /// The count in the tab's pill (the Cleaners tab's applications). None: no pill.
    fn count(&self) -> Option<u64> {
        None
    }

    /// The page has a bar of its own at the bottom and the window draws no footer under it.
    fn hides_footer(&self) -> bool {
        false
    }

    /// What the window said (a command's answer), for a page that hides the footer to show.
    fn show_said(&mut self, _said: Option<&str>) {}

    fn show_refusal(&mut self, reason: &str) {
        self.show_said(Some(reason));
    }

    /// A popup of the body's own (the columns' menu) is open: it takes every event first, and
    /// the window counts it among its popups.
    fn menu_open(&self) -> bool {
        false
    }

    /// The popup's drawn bounds, for the window's frosted copy.
    fn menu_bounds(&self) -> Option<Rect> {
        None
    }

    /// The page under the popup is about to be drawn with something changed.
    fn under_changed(&mut self) {}

    /// Draws the popup, over everything else, in a window `w` by `h`.
    fn paint_menu(&mut self, _p: &mut Painter, _w: f32, _h: f32, _f: &Frame) {}

    fn place_menu(&mut self, _p: &mut Painter, _window: Rect) {}

    /// The tab was left, or the window lost the keyboard: presses held are let go and the
    /// popup closes.
    fn hide(&mut self) {}

    /// A press the window lost (the keyboard gone, the press lost, the scale changed): every
    /// press the body holds is let go of, with no release; its popup stays.
    fn let_go(&mut self) {}

    fn viewport_changed(&mut self) {}

    fn redraw_timer(&self) -> Option<(&'static str, std::time::Instant)> {
        None
    }

    fn wake_timer(&mut self, _name: &str, _now: std::time::Instant) -> bool {
        false
    }

    /// Finish pending memory writes on window close, within the host's time limit.
    fn flush_memory(&mut self, _limit: std::time::Duration) -> Result<(), String> {
        Ok(())
    }

    /// The settings file was read: the columns the user left are taken from it.
    fn apply_settings(&mut self, _settings: &Settings) {}

    fn community_status(&mut self) -> Option<String> { None }

    /// A picture's run only: the view set up as the flags ask (levels opened, rows picked, titles
    /// clicked, columns shown, a type picked, a menu open). An answer of [`Took::RowMenu`] is the
    /// row menu to open.
    fn picture(&mut self, _s: &Picture, _pane: Rect, _f: &Frame) -> Result<Option<Took>, String> {
        Ok(None)
    }

    /// A command of the menu bar or the row menu.
    fn command(&mut self, _cmd: ViewCmd, _pane: Rect, _f: &Frame) -> Done {
        Done { refused: true, ..Done::default() }
    }

    /// What a Delete takes from the view's picks, with the tree they are nodes of. None: the body
    /// shows no rows of the scan.
    fn delete_rows(&self) -> Option<(Arc<Tree>, DeleteRows)> {
        None
    }

    /// Right-clicking a marked tile retains its group for Overwrite.
    fn marked_tile_rows(&self, _node: usize) -> Option<(Arc<Tree>, DeleteRows)> {
        None
    }

    /// Clear the marked rows when a confirmed overwrite starts.
    fn clear_marks(&mut self) {}

    /// The Keep list as the body holds it (the Cleaners tab's memory, shared with the Advisor).
    fn kept_paths(&self) -> Option<Vec<PathBuf>> {
        None
    }

    /// The window's manual Delete started (`true`) or ended: no clean-up, uncompress or other
    /// file operation of the body's starts meanwhile (1.0.16's `file_op` holds `deleting`).
    fn set_file_op(&mut self, _on: bool) {}

    /// The body reads folders a Delete could be asked to remove, holding them open meanwhile
    /// (the Cleaners tab's own read: 1.0.16's `advisor.reading`).
    fn reads_folders(&self) -> bool {
        false
    }

    /// The row File > Explore Folder, Command Prompt Here and Copy Path act on: the primary row
    /// (the keyboard's row), as the WinUI front end's `selected_path` is off Search. None with
    /// no scan or no such row.
    fn primary_path(&self) -> Option<PathBuf> {
        None
    }

    /// Between events, on the window's wakes, whether or not the tab is shown: a clean-up's
    /// progress and end are taken in here.
    fn background(&mut self) -> Background {
        Background::default()
    }

    /// The window is asked to close. `ask(title, text, button)` puts the window's question and
    /// says whether `button` was pressed. True when the window stays open for now (a clean-up was
    /// asked to stop after the item in hand, and [`background`](Self::background) says when to
    /// close; or the user kept it open).
    fn hold_close(&mut self, _ask: &mut dyn FnMut(&str, &str, &str) -> bool) -> bool {
        false
    }

    /// What the body asks the window to say in its footer, whichever tab is shown (taken once):
    /// a close it called off, and why.
    fn take_said(&mut self) -> Option<String> {
        None
    }

    /// A clean-up or another file operation (an uncompress) of the body's runs: the window
    /// starts no scan and opens no Windows menu meanwhile.
    fn file_op_running(&self) -> bool {
        false
    }

    /// Why Restart as Administrator waits for this body (a clean-up or an uncompress of its
    /// runs: the restart ends this copy at once), else None.
    fn restart_refusal(&self) -> Option<&'static str> {
        None
    }

    /// The Advisor's ticks, which a restart as administrator from it carries over. None: not the
    /// Advisor.
    fn restart_ticks(&self) -> Option<Vec<String>> {
        None
    }

    /// The ticks a restart as administrator brought, waiting for the new scan's first report.
    fn carry_over(&mut self, _ticks: std::collections::HashSet<String>, _left: usize) {}

    /// What of the body's runs, for Settings' registry Put back (1.0.16's
    /// `registry_put_back_refusal`): a clean-up, another file operation (an uncompress).
    fn put_back_busy(&self) -> sprawl_shell::reg_backups::Busy {
        sprawl_shell::reg_backups::Busy::default()
    }

    /// Whether this run may put registry values back, from the body that holds the clean-ups'
    /// shared state (the Cleaners tab's): not in a picture's or a timed run. None: not this
    /// body's to say.
    fn registry_writes(&self) -> Option<bool> {
        None
    }

    /// Settings' Put back of a registry backup, answered on its drawn question (`busy`: what
    /// runs now, which refuses it): done by the body that holds the clean-ups' shared state,
    /// with the result's Put back's own restore. None: not this body's.
    fn registry_put_back(&mut self, _offer: &sprawl_shell::reg_backups::Offer, _busy: Option<&str>) -> Option<sprawl_shell::reg_backups::Answer> {
        None
    }

    /// A Save changed the program folders the compression rule reads: the body that holds the
    /// Advisor's report has it made again (1.0.16 ran the Advisor again). True when it was this
    /// body's.
    fn program_folders_changed(&mut self) -> bool {
        false
    }

    /// The History panel's "Advisor > Growth" was pressed, and this body's tab is on show now: a
    /// body that has a Growth part shows it.
    fn show_growth(&mut self) {}

    fn show_ai_proposals(&mut self) {}

    /// The page has a proposal review whose buttons can persist a decision.
    fn shows_ai_proposals(&self) -> bool { false }

    fn ai_notes(&mut self) -> Option<usize> { None }

    fn forget_ai_notes(&mut self) -> Option<Result<usize, String>> { None }

    fn clear_ai_conversation(&mut self) {}

    fn ai_settings_changed(&mut self) {}

    /// The body has a review sheet open over it: Settings doesn't open over it (a setting saved
    /// there could change what the sheet's consents were given for).
    fn sheet_open(&self) -> bool {
        false
    }

    /// The body shows a table of the scan's files and folders, which the file commands (Copy
    /// file and size info, Select Parent, Expand All) act on.
    fn has_table(&self) -> bool {
        false
    }

    /// What the body's workers sent back is taken (a read done while its tab was away), before
    /// the window reads the body's count. True when something changed.
    fn settle(&mut self) -> bool {
        false
    }

    /// A text box of the body's has the keyboard: its frame (the window keeps its caret
    /// blinking there). None when none has.
    fn typing(&self) -> Option<Rect> {
        None
    }

    /// The Advisor's Keep list, as the body's memory has it (read now when no read has): the
    /// Cleaners tab's. None from a body that holds no memory, or when it can't be read.
    fn keep_list(&mut self) -> Option<Vec<PathBuf>> {
        None
    }

    /// A Keep list change from Settings, saved at once: what to say, and whether it was made.
    /// None from a body that holds no memory.
    fn keep_edit(&mut self, _edit: &KeepEdit) -> Option<(String, bool)> {
        None
    }

    /// A text box of the body's has the keyboard and takes its editing keys (Delete among
    /// them), whether or not the window draws its caret.
    fn box_has_keyboard(&self) -> bool {
        self.typing().is_some()
    }

    /// The caret of the body's box that has the keyboard, blinking on the window's animator:
    /// whether it is shown now.
    fn caret(&mut self, _anim: &mut mdshared_ui::anim::Animator, _blink: Option<std::time::Duration>, _focused: bool) -> bool {
        false
    }

    /// Where the input method's window goes: by the body's box that has the keyboard, none
    /// while its edit menu is open.
    fn ime_rect(&self) -> Option<Rect> {
        None
    }

    /// Whether timer `name` is the body's (a text box's edge scroll).
    fn owns_timer(&self, _name: &str) -> bool {
        false
    }

    /// A timer of the body's fired. True when it was the body's.
    fn timer(&mut self, _cx: &mut Cx<'_, crate::Msg>, _name: &str) -> bool {
        false
    }
}

/// The body a tab shows. (A slot is `Built` once a view is pointed at it.)
#[allow(dead_code)]
pub enum Slot {
    /// The Search page, whose state and drawing are `page.rs`'s (`Page::paint_search`).
    Search,
    /// A body built in its own file: Tree View and File View are pointed here when they merge.
    Built(Box<dyn Body>),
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

    /// The built body, when the slot has one, to read.
    pub fn body_ref(&self) -> Option<&(dyn Body + 'static)> {
        match self {
            Slot::Built(b) => Some(b.as_ref()),
            _ => None,
        }
    }

    /// The built body, when the slot has one.
    pub fn body(&mut self) -> Option<&mut (dyn Body + 'static)> {
        match self {
            Slot::Built(b) => Some(b.as_mut()),
            _ => None,
        }
    }

    /// Draws the pane's room (not the Search page's: the page draws that).
    pub fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame) {
        match self {
            Slot::Search => {}
            Slot::Built(body) => {
                let old = p.clip(pane);
                body.paint(p, pane, f);
                p.restore(old);
            }
        }
    }

    pub fn own_cards(&self) -> bool {
        matches!(self, Slot::Built(b) if b.own_cards())
    }

    /// The tab has a body of its own.
    pub fn is_built(&self) -> bool {
        matches!(self, Slot::Built(_))
    }

    /// The slot's [`Body::has_table`]: the file commands act on its rows.
    pub fn has_table(&self) -> bool {
        matches!(self, Slot::Built(b) if b.has_table())
    }

    /// The slot's [`Body::settle`].
    pub fn settle(&mut self) -> bool {
        match self {
            Slot::Built(b) => b.settle(),
            _ => false,
        }
    }

    pub fn footer(&self) -> Option<(String, String)> {
        match self {
            Slot::Built(b) => b.footer(),
            _ => None,
        }
    }

    /// The slot's [`Body::hides_footer`].
    pub fn hides_footer(&self) -> bool {
        matches!(self, Slot::Built(b) if b.hides_footer())
    }

    /// The slot's [`Body::show_said`].
    pub fn show_said(&mut self, said: Option<&str>) {
        if let Slot::Built(b) = self {
            b.show_said(said);
        }
    }

    /// The slot's [`Body::jobs`].
    pub fn jobs(&self, running: &mut sprawl_shell::jobs::Running) {
        if let Slot::Built(b) = self {
            b.jobs(running);
        }
    }

    /// The slot's [`Body::count`].
    pub fn count(&self) -> Option<u64> {
        match self {
            Slot::Built(b) => b.count(),
            _ => None,
        }
    }

    pub fn menu_open(&self) -> bool {
        matches!(self, Slot::Built(b) if b.menu_open())
    }

    pub fn menu_bounds(&self) -> Option<Rect> {
        match self {
            Slot::Built(b) => b.menu_bounds(),
            _ => None,
        }
    }

    pub fn paint_menu(&mut self, p: &mut Painter, w: f32, h: f32, f: &Frame) {
        if let Slot::Built(b) = self {
            b.paint_menu(p, w, h, f);
        }
    }

    /// The slot's [`Body::primary_path`].
    pub fn primary_path(&self) -> Option<PathBuf> {
        match self {
            Slot::Built(b) => b.primary_path(),
            _ => None,
        }
    }

    /// The slot's [`Body::background`].
    pub fn background(&mut self) -> Background {
        match self {
            Slot::Built(b) => b.background(),
            _ => Background::default(),
        }
    }

    /// The slot's [`Body::restart_refusal`].
    pub fn restart_refusal(&self) -> Option<&'static str> {
        match self {
            Slot::Built(b) => b.restart_refusal(),
            _ => None,
        }
    }

    /// The slot's [`Body::file_op_running`].
    pub fn file_op_running(&self) -> bool {
        match self {
            Slot::Built(b) => b.file_op_running(),
            _ => false,
        }
    }

    /// The slot's [`Body::put_back_busy`].
    pub fn put_back_busy(&self) -> sprawl_shell::reg_backups::Busy {
        match self {
            Slot::Built(b) => b.put_back_busy(),
            _ => sprawl_shell::reg_backups::Busy::default(),
        }
    }

    /// The slot's [`Body::registry_writes`].
    pub fn registry_writes(&self) -> Option<bool> {
        match self {
            Slot::Built(b) => b.registry_writes(),
            _ => None,
        }
    }

    /// The slot's [`Body::program_folders_changed`].
    pub fn program_folders_changed(&mut self) -> bool {
        match self {
            Slot::Built(b) => b.program_folders_changed(),
            _ => false,
        }
    }

    /// The slot's [`Body::registry_put_back`].
    pub fn registry_put_back(&mut self, offer: &sprawl_shell::reg_backups::Offer, busy: Option<&str>) -> Option<sprawl_shell::reg_backups::Answer> {
        match self {
            Slot::Built(b) => b.registry_put_back(offer, busy),
            _ => None,
        }
    }

    /// The slot's [`Body::sheet_open`].
    pub fn sheet_open(&self) -> bool {
        match self {
            Slot::Built(b) => b.sheet_open(),
            _ => false,
        }
    }

    /// The slot's [`Body::shows_ai_proposals`].
    pub fn shows_ai_proposals(&self) -> bool {
        matches!(self, Slot::Built(body) if body.shows_ai_proposals())
    }

    /// The slot's [`Body::take_said`].
    pub fn take_said(&mut self) -> Option<String> {
        match self {
            Slot::Built(b) => b.take_said(),
            _ => None,
        }
    }

    /// The slot's [`Body::hold_close`].
    pub fn hold_close(&mut self, ask: &mut dyn FnMut(&str, &str, &str) -> bool) -> bool {
        match self {
            Slot::Built(b) => b.hold_close(ask),
            _ => false,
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

/// The slots in the tab row's order (`page::TABS`): Tree View, File View, the Advisor and
/// Cleaners built, Search as it is. Tree View and File View share the map's scan cache. The
/// Advisor holds the Cleaners page: the ticks, the memory and the clean-up are one for both.
/// `policy`: what this run lets the two pages read and write.
pub fn slots_with(settings: &Settings, policy: crate::cleaners_page::Policy, cache: std::rc::Rc<std::cell::RefCell<crate::views_body::ScanCache>>) -> Vec<Slot> {
    let mut cleaners = crate::cleaners_page::CleanersPage::with_policy(policy);
    cleaners.settings(settings);
    let shared = std::rc::Rc::new(std::cell::RefCell::new(cleaners));
    let mut advisor = crate::advisor_page::AdvisorPage::new(shared.clone());
    advisor.apply_settings(settings);
    vec![
        Slot::built(crate::views_body::tree(settings, cache.clone())),
        Slot::built(crate::views_body::files(settings, cache)),
        Slot::built(advisor),
        Slot::built(crate::advisor_page::CleanersTab(shared)),
        Slot::Search,
    ]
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
        let mut s = slots_with(&Settings::default(), crate::cleaners_page::Policy::SEALED, crate::views_body::ScanCache::shared());
        assert_eq!(s.len(), crate::page::TABS.len());
        assert_eq!(s.iter().position(Slot::is_search), Some(crate::page::SEARCH_TAB));
        assert!(s[0].body().is_some() && s[1].body().is_some() && s[2].body().is_some() && s[3].body().is_some());
        s[2] = Slot::built(Blank);
        assert!(s[2].body().is_some());
        assert_eq!((s[2].stamp(), s[4].stamp()), (7, 0));
    }
}
