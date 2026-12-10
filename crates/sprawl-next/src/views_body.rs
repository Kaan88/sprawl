//! Tree View and File View as the window's tab bodies ([`crate::tabs::Body`]): the events the
//! window gives a body are mapped to the views' methods, what a view answers ([`Reaction`]) to
//! what the window does ([`Took`]), and the window's colours to the views' [`Skin`].
//!
//! The scan a view shows is made from the tree on screen (the window's tree, or the filter
//! box's view of it) on a worker thread the first time a view is drawn or asked something after
//! the tree changed, never per frame, and shared between the two views ([`ScanCache`]) so it is
//! made once. The result is tagged with the tree it was made from and let go if that tree is no
//! longer the one on screen; the view draws "Preparing the list..." meanwhile and the window is
//! woken when the scan is there. Nothing is made before the window's first frame: the views hold
//! no scan until their tab is shown.
//!
//! Three sets of rows come out of a view and a command must pick the right one ([`RowTargets`]):
//! the primary row (the row clicked or the keyboard is on), every row picked, and the top-most
//! of those. Single-item commands (Open, Show in Explorer, Command Prompt Here, Copy Path, the
//! Windows menu) act on the primary row, as the WinUI front end's `selected_path`; a delete
//! would act on the top-most set.
//!
//! Deliberately not here: the row menu, the Windows menu and the clipboard (the window's, which
//! every surface shares), and Search's own page.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use mdshared_ui::gfx::{Painter, Rect};
use mdshared_ui::host::{Button, Cx, Event, KeyPress};
use mdshared_ui::keys::{KeyName, Mods};
use mdshared_ui::scroll::BarPointer;
use sprawl_core::{Tree, ROOT};
use sprawl_shell::commands_logic;
use sprawl_shell::settings::Settings;

use crate::file_view::FileView;
use crate::listing::{self, Grid, Reaction, Scan, Skin, Top, Types};
use crate::rowmenu::Surface;
use crate::tabs::{Body, Done, Frame, Picture, RowTargets, Took, ViewCmd};
use crate::tree_view::{Focus, TreeView};

/// The most paths a command is given (as Search's).
const MOST_PATHS: usize = 100_000;

/// What the workers say when a scan is ready: the window's message (set once by the window).
static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Gives the workers a way to wake the window when a scan they made is ready.
pub fn wake_with(f: impl Fn() + Send + Sync + 'static) {
    let _ = WAKE.set(Box::new(f));
}

fn wake() {
    if let Some(f) = WAKE.get() {
        f();
    }
}

type Arrivals = Arc<Mutex<Vec<(Arc<Tree>, Arc<Scan>)>>>;

/// The scans made for the tree on screen, shared by the two views. Each is made on a worker and
/// tagged with the tree it was made from (`Arc::ptr_eq`): what arrives for a tree that is no
/// longer wanted is dropped.
pub struct ScanCache {
    made: Vec<(Arc<Tree>, Arc<Scan>)>,
    /// The trees being worked on, each with the flag that stops its worker's second step.
    pending: Vec<(Arc<Tree>, Arc<AtomicBool>)>,
    arrivals: Arrivals,
    /// The order File View keeps its list in, which the worker makes the list in.
    pub files_sort: (usize, bool),
}

impl Default for ScanCache {
    fn default() -> ScanCache {
        ScanCache { made: Vec::new(), pending: Vec::new(), arrivals: Arrivals::default(), files_sort: sprawl_shell::tables_logic::DEFAULT_SORTS.files }
    }
}

impl ScanCache {
    pub fn shared() -> Rc<RefCell<ScanCache>> {
        Rc::new(RefCell::new(ScanCache::default()))
    }

    /// Takes what the workers have finished: kept when its tree is still wanted.
    fn take_arrivals(&mut self) {
        let arrived = std::mem::take(&mut *self.arrivals.lock().unwrap_or_else(|e| e.into_inner()));
        for (tree, scan) in arrived {
            let Some(at) = self.pending.iter().position(|(t, _)| Arc::ptr_eq(t, &tree)) else { continue };
            self.pending.remove(at);
            if self.made.len() == 2 {
                self.made.remove(0);
            }
            self.made.push((tree, scan));
        }
    }

    /// The scan of `tree` when it is made; else a worker is started for it (once) and the
    /// answer is `None`: the view draws that it is preparing.
    fn get(&mut self, tree: &Arc<Tree>) -> Option<Arc<Scan>> {
        self.take_arrivals();
        if let Some((_, s)) = self.made.iter().find(|(t, _)| Arc::ptr_eq(t, tree)) {
            return Some(s.clone());
        }
        if !self.pending.iter().any(|(t, _)| Arc::ptr_eq(t, tree)) {
            self.start(tree);
        }
        self.made.iter().find(|(t, _)| Arc::ptr_eq(t, tree)).map(|(_, s)| s.clone())
    }

    fn start(&mut self, tree: &Arc<Tree>) {
        let stop = Arc::new(AtomicBool::new(false));
        let (t, arrivals, sort, flag) = (tree.clone(), self.arrivals.clone(), self.files_sort, stop.clone());
        let job = move || {
            let scan = Arc::new(Scan::from_arc(t.clone(), sort));
            if flag.load(Ordering::Relaxed) {
                return;
            }
            arrivals.lock().unwrap_or_else(|e| e.into_inner()).push((t, scan.clone()));
            wake();
            // the name and folder places File View sorts by come after the scan is on screen
            if !flag.load(Ordering::Relaxed) {
                scan.make_ranks();
            }
        };
        if std::thread::Builder::new().name("sprawl-prepare".into()).spawn(job).is_ok() {
            self.pending.push((tree.clone(), stop));
        } else {
            // no thread to be had: made here, as it was before the worker
            let scan = Arc::new(Scan::from_arc(tree.clone(), self.files_sort));
            self.made.push((tree.clone(), scan));
        }
    }

    /// The scan of `tree`, waiting for the worker (a picture's run, which has no window to wake).
    fn wait(&mut self, tree: &Arc<Tree>) -> Arc<Scan> {
        loop {
            if let Some(s) = self.get(tree) {
                return s;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The scans are no longer wanted (a new scan replaced the old: the trees they hold go) but
    /// for `keep`'s; a worker still busy for another is told to stop what it can.
    fn forget(&mut self, keep: Option<&Arc<Tree>>) {
        let wanted = |t: &Arc<Tree>| keep.is_some_and(|k| Arc::ptr_eq(t, k));
        self.made.retain(|(t, _)| wanted(t));
        self.pending.retain(|(t, stop)| {
            let keep = wanted(t);
            if !keep {
                stop.store(true, Ordering::Relaxed);
            }
            keep
        });
        self.take_arrivals();
    }
}

/// What the two views have in common, as the body needs it.
pub trait Listing {
    const SURFACE: Surface;
    fn set_scan(&mut self, scan: Option<Arc<Scan>>);
    fn apply_settings(&mut self, settings: &Settings);
    fn scan(&self) -> Option<&Arc<Scan>>;
    fn grid(&self) -> &Grid;
    fn grid_mut(&mut self) -> &mut Grid;
    fn types(&self) -> &Types;
    fn types_mut(&mut self) -> &mut Types;
    fn click(&mut self, row: usize, ctrl: bool, shift: bool);
    fn sort_column(&mut self, column: usize) -> bool;
    /// A picture's levels of the tree opened (File View has none).
    fn open(&mut self, _depth: usize) {}
    /// Draws the view; `bars` says which of the list's and the types' scroll bars are lit.
    fn draw(&mut self, p: &mut Painter, skin: &Skin, area: Rect, bars: (bool, bool));
    fn draw_menu(&mut self, p: &mut Painter, skin: &Skin, w: f32, h: f32);
    fn footer(&self) -> (String, String);
    /// The row a single-item command acts on.
    fn primary(&self) -> Option<usize>;
    /// Every row picked.
    fn picked(&self) -> Vec<usize>;
    /// The top-most picked rows with their size.
    fn top(&self) -> Rc<Top>;
    fn row_count(&self) -> usize;
    fn pointer_move(&mut self, area: Rect, x: f32, y: f32) -> bool;
    fn pointer_leave(&mut self) -> bool;
    fn cursor(&self) -> mdshared_ui::cursor::Cursor;
    fn press(&mut self, area: Rect, x: f32, y: f32, button: Button, clicks: u32, mods: Mods) -> Reaction;
    fn release(&mut self, area: Rect, x: f32, y: f32, button: Button) -> Reaction;
    fn wheel(&mut self, area: Rect, x: f32, y: f32, dy: f32) -> bool;
    fn cancel(&mut self);
    fn menu_key(&mut self, area: Rect) -> Reaction;
    fn key(&mut self, area: Rect, k: &KeyPress) -> Reaction;
    /// The File Types pane was hidden or shown: the keyboard leaves it when it is hidden.
    fn layout(&mut self);
    /// The rows on screen with their depth, as Copy file and size info lists them.
    fn copy_rows(&self) -> Vec<(usize, usize)>;
    fn sort_title(&mut self, title: &str) -> bool;
    fn sort_reverse(&mut self) -> bool;
    /// The order the file list is kept in (File View only).
    fn files_sort(&self) -> Option<(usize, bool)> {
        None
    }
    /// The tab was left: the picks that were made go (`set_view` of the WinUI front end).
    fn leave(&mut self);
    /// The commands only Tree View has: folding and the parent. None for another view.
    fn tree_command(&mut self, _cmd: ViewCmd, _area: Rect) -> Option<bool> {
        None
    }
    /// Makes node `n` the row the view is on, its folders open (Tree View only).
    fn carry(&mut self, _area: Rect, _n: usize) -> bool {
        false
    }
}

macro_rules! listing {
    ($ty:ty, $surface:expr, $($extra:item)*) => {
        impl Listing for $ty {
            const SURFACE: Surface = $surface;
            fn set_scan(&mut self, scan: Option<Arc<Scan>>) {
                <$ty>::set_scan(self, scan)
            }
            fn apply_settings(&mut self, settings: &Settings) {
                <$ty>::apply_settings(self, settings)
            }
            fn scan(&self) -> Option<&Arc<Scan>> {
                <$ty>::scan(self)
            }
            fn grid(&self) -> &Grid {
                &self.grid
            }
            fn grid_mut(&mut self) -> &mut Grid {
                &mut self.grid
            }
            fn types(&self) -> &Types {
                &self.types
            }
            fn types_mut(&mut self) -> &mut Types {
                &mut self.types
            }
            fn click(&mut self, row: usize, ctrl: bool, shift: bool) {
                self.click_row(row, ctrl, shift)
            }
            fn sort_column(&mut self, column: usize) -> bool {
                self.sort_by_column(column)
            }
            fn draw(&mut self, p: &mut Painter, skin: &Skin, area: Rect, bars: (bool, bool)) {
                <$ty>::draw(self, p, skin, area, bars)
            }
            fn draw_menu(&mut self, p: &mut Painter, skin: &Skin, w: f32, h: f32) {
                <$ty>::draw_menu(self, p, skin, w, h)
            }
            fn footer(&self) -> (String, String) {
                (self.footer_left(), self.footer_right())
            }
            fn primary(&self) -> Option<usize> {
                <$ty>::primary(self)
            }
            fn picked(&self) -> Vec<usize> {
                <$ty>::picked(self)
            }
            fn top(&self) -> Rc<Top> {
                <$ty>::top(self)
            }
            fn pointer_move(&mut self, area: Rect, x: f32, y: f32) -> bool {
                <$ty>::pointer_move(self, area, x, y)
            }
            fn pointer_leave(&mut self) -> bool {
                <$ty>::pointer_leave(self)
            }
            fn cursor(&self) -> mdshared_ui::cursor::Cursor {
                <$ty>::cursor(self)
            }
            fn press(&mut self, area: Rect, x: f32, y: f32, button: Button, clicks: u32, mods: Mods) -> Reaction {
                <$ty>::press(self, area, x, y, button, clicks, mods)
            }
            fn release(&mut self, area: Rect, x: f32, y: f32, button: Button) -> Reaction {
                <$ty>::release(self, area, x, y, button)
            }
            fn wheel(&mut self, area: Rect, x: f32, y: f32, dy: f32) -> bool {
                <$ty>::wheel(self, area, x, y, dy)
            }
            fn cancel(&mut self) {
                <$ty>::cancel(self)
            }
            fn menu_key(&mut self, area: Rect) -> Reaction {
                <$ty>::menu_key(self, area)
            }
            fn key(&mut self, area: Rect, k: &KeyPress) -> Reaction {
                <$ty>::key(self, area, k)
            }
            fn layout(&mut self) {
                if !listing::types_shown() && self.focus == Focus::Types {
                    self.focus = Focus::Tree;
                }
            }
            fn leave(&mut self) {
                self.picks.drop_marks();
            }
            $($extra)*
        }
    };
}

listing! {
    TreeView, Surface::Tree,
    fn copy_rows(&self) -> Vec<(usize, usize)> {
        self.rows().collect()
    }
    fn row_count(&self) -> usize {
        TreeView::row_count(self)
    }
    fn sort_title(&mut self, title: &str) -> bool {
        self.sort_by_title(title)
    }
    fn sort_reverse(&mut self) -> bool {
        TreeView::sort_reverse(self)
    }
    fn open(&mut self, depth: usize) {
        self.open_to(depth);
    }
    fn carry(&mut self, area: Rect, n: usize) -> bool {
        TreeView::carry(self, area, n)
    }
    fn tree_command(&mut self, cmd: ViewCmd, area: Rect) -> Option<bool> {
        Some(match cmd {
            ViewCmd::Reset => {
                self.collapse_all();
                true
            }
            ViewCmd::ExpandAll => {
                let from = self.selected().unwrap_or(ROOT);
                self.expand_all(from);
                true
            }
            ViewCmd::SelectParent => self.select_parent(area),
            ViewCmd::ReselectChild => self.reselect_child(area),
            _ => return None,
        })
    }
}

listing! {
    FileView, Surface::Files,
    fn copy_rows(&self) -> Vec<(usize, usize)> {
        self.files().iter().map(|&n| (n, 0)).collect()
    }
    fn row_count(&self) -> usize {
        self.files().len()
    }
    fn sort_title(&mut self, title: &str) -> bool {
        self.sort_by_title(title)
    }
    fn sort_reverse(&mut self) -> bool {
        FileView::sort_reverse(self)
    }
    fn files_sort(&self) -> Option<(usize, bool)> {
        Some(self.sort_in_use())
    }
}

/// A view in a tab's slot.
pub struct ViewBody<V: Listing> {
    view: V,
    cache: Rc<RefCell<ScanCache>>,
    /// The tree the view's scan was made from.
    shown: Option<Arc<Tree>>,
    pointer: (f32, f32),
    /// The scroll bars' pointers: the list's and the file types'.
    bar: BarPointer,
    types_bar: BarPointer,
    /// Counts what changed the drawing, for the window's stamp of a frame ([`Body::stamp`]).
    rev: u64,
}

pub fn tree(settings: &Settings, cache: Rc<RefCell<ScanCache>>) -> ViewBody<TreeView> {
    ViewBody::new(TreeView::new(settings), cache)
}

pub fn files(settings: &Settings, cache: Rc<RefCell<ScanCache>>) -> ViewBody<FileView> {
    let view = FileView::new(settings);
    // the worker makes the list in the order the user left it in
    cache.borrow_mut().files_sort = view.sort_in_use();
    ViewBody::new(view, cache)
}

fn skin(f: &Frame) -> Skin {
    Skin { pal: *f.pal, ink: *f.ink, high_contrast: f.high_contrast, icon_face: f.icon_face }
}

/// What the body made of one event: what the window is to do.
struct Handled {
    took: Took,
    redraw: bool,
    cursor: Option<mdshared_ui::cursor::Cursor>,
}

impl<V: Listing> ViewBody<V> {
    fn new(view: V, cache: Rc<RefCell<ScanCache>>) -> ViewBody<V> {
        ViewBody { view, cache, shown: None, pointer: (-1.0, -1.0), bar: BarPointer::new(), types_bar: BarPointer::new(), rev: 0 }
    }

    /// The view shows the tree on screen: its scan is taken when it is there, else the worker
    /// is started and the view says it is preparing.
    fn ensure(&mut self, tree: Option<&Arc<Tree>>) {
        let same = match (&self.shown, tree) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same && (tree.is_none() || self.view.scan().is_some()) {
            return;
        }
        let Some(tree) = tree else {
            self.shown = None;
            self.view.set_scan(None);
            self.view.grid_mut().note = listing::NOTHING;
            self.rev += 1;
            return;
        };
        let scan = {
            let mut cache = self.cache.borrow_mut();
            if let Some(sort) = self.view.files_sort() {
                cache.files_sort = sort;
            }
            cache.get(tree)
        };
        self.take(tree, scan);
    }

    /// The scan of `tree` is here (or not yet).
    fn take(&mut self, tree: &Arc<Tree>, scan: Option<Arc<Scan>>) {
        self.rev += 1;
        match scan {
            Some(scan) => {
                self.shown = Some(tree.clone());
                self.view.set_scan(Some(scan));
                self.view.grid_mut().note = listing::NOTHING;
            }
            None => {
                self.shown = None;
                if self.view.scan().is_some() {
                    self.view.set_scan(None);
                }
                self.view.grid_mut().note = listing::PREPARING;
            }
        }
    }

    /// [`ensure`](Self::ensure), waiting for the worker (a picture's run).
    fn ensure_now(&mut self, tree: Option<&Arc<Tree>>) {
        self.ensure(tree);
        if let (Some(tree), None) = (tree, self.view.scan()) {
            let scan = self.cache.borrow_mut().wait(tree);
            self.take(tree, Some(scan));
        }
    }

    /// The row a single-item command acts on and how many rows the Windows menu would act on
    /// (the top-most picked: it is refused for several).
    fn menu_target(&self) -> (Option<PathBuf>, usize) {
        let Some(scan) = self.view.scan() else { return (None, 0) };
        let primary = self.view.primary().filter(|&n| n < scan.tree.nodes.len()).map(|n| scan.tree.path_of(n));
        (primary, self.view.top().nodes.len())
    }

    fn react(&mut self, redraw: &mut bool, r: Reaction, by_key: bool, shift: bool) -> Took {
        if r.redraw {
            *redraw = true;
        }
        self.answer(r, by_key, shift)
    }

    /// What the window does for what the view answered.
    fn answer(&mut self, r: Reaction, by_key: bool, shift: bool) -> Took {
        if let Some((x, y)) = r.row_menu {
            let (primary, picked) = self.menu_target();
            // Shift+right-click: Explorer's own menu for the row, straight away, when one row is
            // picked; with several the row menu opens, where the Windows menu is off
            if shift && !by_key && picked <= 1 {
                return match primary {
                    Some(path) => Took::WindowsMenu { path, on_scan: true, picked },
                    None => Took::Used,
                };
            }
            // a single-item command acts on the primary row alone
            return Took::RowMenu { surface: V::SURFACE, paths: primary.into_iter().collect(), picked, on_scan: true, x, y, by_key };
        }
        match r.save {
            Some((key, line)) => Took::Saved(key, line),
            None if r.redraw => Took::Used,
            None => Took::Unused,
        }
    }

    /// The scroll bars take their presses, moves and releases before the rows under them do.
    /// True when the event was a bar's.
    fn bars(&mut self, event: &Event, now: Instant, pane: Rect, out: &mut Handled) -> bool {
        let (left, right) = listing::panes(pane);
        let area = listing::geo(left).rows;
        let rows = self.view.grid().rows(area, self.view.row_count());
        let (o, scroll) = listing::bar_event(&mut self.bar, &rows, area, event, now);
        if let Some(to) = scroll {
            self.view.grid_mut().scroll = to;
        }
        if o.changed || o.scrolled {
            out.redraw = true;
        }
        let mut over = o.taken();
        if !over && right.w > 0.0 {
            let (rows, area) = self.view.types().bar_rows(right);
            let (o, scroll) = listing::bar_event(&mut self.types_bar, &rows, area, event, now);
            if let Some(to) = scroll {
                self.view.types_mut().scroll = to;
            }
            if o.changed || o.scrolled {
                out.redraw = true;
            }
            over = o.taken();
        }
        if over {
            // the pointer is on a bar: no row is lit under it
            if self.view.grid_mut().hot.take().is_some() {
                out.redraw = true;
            }
            self.view.pointer_leave();
        }
        over
    }

    /// One event, without the window: what to do for it. ([`Body::event`] gives the window's
    /// part of it.)
    fn handle(&mut self, event: &Event, mods: Mods, now: Instant, pane: Rect, f: &Frame) -> Handled {
        self.ensure(f.tree);
        let mut out = Handled { took: Took::Unused, redraw: false, cursor: None };
        // the columns' menu is a popup: it takes the pointer and the keys while it is open
        if self.view.grid().col_menu.is_some() {
            if !matches!(event, Event::PointerMove { .. } | Event::Press { .. } | Event::Wheel { .. } | Event::Key(_)) {
                return out;
            }
            if let Event::PointerMove { .. } = event {
                out.cursor = Some(mdshared_ui::cursor::Cursor::Default);
            }
            if let Some(r) = self.view.grid_mut().menu_event(event, self.pointer) {
                let took = self.react(&mut out.redraw, r, false, false);
                out.redraw = true;
                out.took = if took == Took::Unused { Took::Used } else { took };
                return self.finish(out);
            }
        }
        if self.bars(event, now, pane, &mut out) {
            out.took = Took::Used;
            return self.finish(out);
        }
        match event {
            Event::PointerMove { x, y } => {
                self.pointer = (*x, *y);
                if self.view.pointer_move(pane, *x, *y) {
                    out.redraw = true;
                }
                out.cursor = Some(self.view.cursor());
                out.took = Took::Used;
            }
            Event::PointerLeave => {
                if self.view.pointer_leave() {
                    out.redraw = true;
                }
            }
            Event::Press { x, y, button, clicks } => {
                let r = self.view.press(pane, *x, *y, *button, *clicks, mods);
                let took = self.react(&mut out.redraw, r, false, mods.shift);
                // a press in the pane is the body's, which then has the keyboard
                out.took = if took == Took::Unused { Took::Used } else { took };
            }
            Event::Release { x, y, button } => {
                let r = self.view.release(pane, *x, *y, *button);
                out.took = self.react(&mut out.redraw, r, false, false);
            }
            Event::Wheel { dy, .. } => {
                let (x, y) = self.pointer;
                if !pane.contains(x, y) {
                    return out;
                }
                if self.view.wheel(pane, x, y, *dy) {
                    out.redraw = true;
                }
                out.took = Took::Used;
            }
            Event::MenuKey { .. } => {
                let r = self.view.menu_key(pane);
                out.took = self.react(&mut out.redraw, r, true, false);
            }
            // F4, F6 and F8 (with Shift or not) are the window's menu commands, which act on the
            // views through `command`
            Event::Key(k) if matches!(k.name, Some(KeyName::F(4 | 6 | 8))) => {}
            Event::Key(k) => {
                // Shift+F10 is the menu key's twin
                let r = if k.name == Some(KeyName::F(10)) && k.mods.shift { self.view.menu_key(pane) } else { self.view.key(pane, k) };
                out.took = self.react(&mut out.redraw, r, k.name == Some(KeyName::F(10)), false);
            }
            _ => {}
        }
        self.finish(out)
    }

    fn finish(&mut self, out: Handled) -> Handled {
        if out.redraw {
            self.rev += 1;
        }
        out
    }
}

impl<V: Listing> Body for ViewBody<V> {
    fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame) {
        self.ensure(f.tree);
        let bars = (self.bar.active().0, self.types_bar.active().0);
        self.view.draw(p, &skin(f), pane, bars);
    }

    fn event(&mut self, cx: &mut Cx<'_, crate::Msg>, event: &Event, pane: Rect, f: &Frame) -> Took {
        let out = self.handle(event, cx.mods(), cx.now(), pane, f);
        if let Some(c) = out.cursor {
            cx.set_cursor(c);
        }
        if out.redraw {
            cx.request_redraw_all();
        }
        out.took
    }

    fn tree_changed(&mut self, tree: Option<&Arc<Tree>>) {
        // what the view holds belongs to the old tree: it is let go, and the new one is taken
        // when the view is next drawn
        self.shown = None;
        self.view.set_scan(None);
        self.cache.borrow_mut().forget(tree);
        self.bar.cancel();
        self.types_bar.cancel();
        self.rev += 1;
    }

    fn stamp(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.shown.as_ref().map(Arc::as_ptr).hash(&mut h);
        // every change that alters the drawing bumps `rev` (an event that redrew, a scan taken, a
        // command, a setting); what lives outside the body is read here
        (self.rev, listing::units(), listing::types_shown()).hash(&mut h);
        h.finish()
    }

    fn own_cards(&self) -> bool {
        true
    }

    fn footer(&self) -> Option<(String, String)> {
        Some(self.view.footer())
    }

    fn menu_open(&self) -> bool {
        self.view.grid().col_menu.is_some()
    }

    fn menu_bounds(&self) -> Option<Rect> {
        self.view.grid().menu_bounds()
    }

    fn under_changed(&mut self) {
        self.view.grid_mut().under_changed();
    }

    fn paint_menu(&mut self, p: &mut Painter, w: f32, h: f32, f: &Frame) {
        self.view.draw_menu(p, &skin(f), w, h);
    }

    fn hide(&mut self) {
        self.view.cancel();
        self.view.grid_mut().col_menu = None;
        self.view.pointer_leave();
        self.bar.cancel();
        self.types_bar.cancel();
        self.rev += 1;
    }

    fn leave(&mut self) {
        self.hide();
        self.view.leave();
    }

    fn primary_path(&self) -> Option<PathBuf> {
        self.menu_target().0
    }

    fn targets(&self) -> RowTargets {
        let Some(scan) = self.view.scan() else { return RowTargets::default() };
        let t = &scan.tree;
        let path = |n: &usize| t.path_of(*n);
        let primary_node = self.view.primary().filter(|&n| n < t.nodes.len());
        let (picked, top) = (self.view.picked(), self.view.top());
        RowTargets {
            primary: primary_node.as_ref().map(path),
            primary_node,
            picked_count: picked.len(),
            picked: picked.iter().filter(|&&n| n < t.nodes.len()).take(MOST_PATHS).map(path).collect(),
            top_count: top.nodes.len(),
            top: top.nodes.iter().take(MOST_PATHS).map(path).collect(),
        }
    }

    fn carry(&mut self, node: usize, pane: Rect, f: &Frame) -> bool {
        self.ensure(f.tree);
        let done = self.view.carry(pane, node);
        if done {
            self.rev += 1;
        }
        done
    }

    fn picture(&mut self, s: &Picture, pane: Rect, f: &Frame) -> Result<Option<Took>, String> {
        self.ensure_now(f.tree);
        let column = |v: &mut V, title: &str| v.grid().table.columns().iter().position(|c| c.title.eq_ignore_ascii_case(title)).ok_or_else(|| format!("no column {title}"));
        for title in &s.hide {
            let k = column(&mut self.view, title)?;
            self.view.grid_mut().table.set_shown(k, false);
        }
        for title in &s.show {
            let k = column(&mut self.view, title)?;
            self.view.grid_mut().table.set_shown(k, true);
        }
        for &c in &s.sorts {
            self.view.sort_column(c);
        }
        self.view.open(s.expand);
        for (i, &k) in s.picks.iter().enumerate() {
            self.view.click(k, i > 0, false);
        }
        if let Some((x, y)) = s.run {
            self.view.click(x, false, false);
            self.view.click(y, false, true);
        }
        if let Some(ext) = &s.ext {
            self.view.types_mut().selected = Some(ext.clone());
        }
        let g = listing::geo(listing::panes(pane).0);
        if s.columns_menu {
            let at = self.view.grid().table.cell(g.header, 2);
            self.view.grid_mut().open_menu(at.cx(), g.header.bottom());
            if let Some(menu) = &mut self.view.grid_mut().col_menu {
                menu.step(true);
            }
        }
        self.rev += 1;
        if let Some(i) = s.row_menu {
            // as a right-click on the row's name would open it
            let count = self.view.row_count();
            if i >= count {
                return Err(format!("no row {i}"));
            }
            let r = self.view.grid().rows(g.rows, count).rect(g.rows, i);
            let reaction = self.view.press(pane, r.x + 150.0, r.cy(), Button::Right, 1, Mods::default());
            return Ok(Some(self.answer(reaction, false, false)));
        }
        Ok(None)
    }

    fn apply_settings(&mut self, settings: &Settings) {
        self.view.apply_settings(settings);
        self.rev += 1;
    }

    fn command(&mut self, cmd: ViewCmd, pane: Rect, f: &Frame) -> Done {
        self.ensure(f.tree);
        if self.view.scan().is_none() && cmd != ViewCmd::Layout {
            return Done::default();
        }
        let redraw = |save: Option<(&'static str, String)>| Done { redraw: true, save, ..Done::default() };
        let done = match cmd {
            ViewCmd::Layout => {
                self.view.layout();
                redraw(None)
            }
            ViewCmd::Sort(title) => {
                if self.view.sort_title(title) {
                    redraw(self.view.grid().saved().save)
                } else {
                    Done { refused: true, ..Done::default() }
                }
            }
            ViewCmd::Reverse => {
                if self.view.sort_reverse() {
                    redraw(self.view.grid().saved().save)
                } else {
                    Done { refused: true, ..Done::default() }
                }
            }
            ViewCmd::CopyInfo => {
                let Some(scan) = self.view.scan() else { return Done { refused: true, ..Done::default() } };
                let text = commands_logic::copy_info(&scan.tree, &scan.alloc, &self.view.copy_rows(), |_| true, listing::size);
                Done { redraw: true, copy: Some((text, "Copied the visible rows to the clipboard".into())), ..Done::default() }
            }
            other => match self.view.tree_command(other, pane) {
                Some(_) => redraw(None),
                None => Done { refused: true, ..Done::default() },
            },
        };
        if done.redraw {
            self.rev += 1;
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::tests::tree_of;
    use crate::look;
    use crate::page::View;

    const PANE: Rect = Rect { x: 20.0, y: 100.0, w: 1200.0, h: 500.0 };

    /// 1 docs/ (2 a.txt, 3 sub/ (4 big.bin)), 5 media/ (6 v.mp4, 7 w.mp4), 8 c.txt.
    fn fixture() -> Arc<Tree> {
        Arc::new(tree_of(&[("docs", 0, 0, true), ("a.txt", 1, 10, false), ("sub", 1, 0, true), ("big.bin", 3, 500, false), ("media", 0, 0, true), ("v.mp4", 5, 300, false), ("w.mp4", 5, 100, false), ("c.txt", 0, 5, false)]))
    }

    /// Runs `f` with a frame over `tree`.
    fn with_frame<R>(tree: Option<&Arc<Tree>>, f: impl FnOnce(&Frame) -> R) -> R {
        let (pal, ink) = (look::palette(true, false), look::ink(true));
        let view = View { w: 1360.0, h: 860.0, active: true, maximized: false, caret_on: false, bar_active: false };
        f(&Frame { view: &view, pal: &pal, ink: &ink, high_contrast: false, icon_face: false, tree, focused: true })
    }

    #[test]
    fn the_two_views_share_one_scan_made_when_they_are_first_asked_and_again_only_for_a_new_tree() {
        let cache = ScanCache::shared();
        let (mut t, mut f) = (super::tree(&Settings::default(), cache.clone()), super::files(&Settings::default(), cache));
        let a = fixture();
        assert!(t.view.scan().is_none() && f.view.scan().is_none(), "nothing is made before a view is used");
        with_frame(Some(&a), |fr| {
            wait_for_scan(&mut t, fr);
            wait_for_scan(&mut f, fr);
        });
        let (x, y) = (t.view.scan().unwrap(), f.view.scan().unwrap());
        assert!(Arc::ptr_eq(x, y) && Arc::ptr_eq(&x.tree, &a), "one scan, over the window's own tree");
        let before = Arc::as_ptr(x);
        with_frame(Some(&a), |fr| t.command(ViewCmd::Layout, PANE, fr));
        assert_eq!(Arc::as_ptr(t.view.scan().unwrap()), before, "the same tree is not scanned again");
        // a filter or a new scan: the views let the old one go and take the new at their next use
        let b = fixture();
        t.tree_changed(Some(&b));
        assert!(t.view.scan().is_none());
        with_frame(Some(&b), |fr| wait_for_scan(&mut t, fr));
        assert!(Arc::ptr_eq(&t.view.scan().unwrap().tree, &b));
        t.tree_changed(None);
        with_frame(None, |fr| t.command(ViewCmd::Layout, PANE, fr));
        assert!(t.view.scan().is_none());
    }

    #[test]
    fn the_folding_and_parent_commands_do_what_the_winui_front_end_does() {
        let mut t = super::tree(&Settings::default(), ScanCache::shared());
        let a = fixture();
        with_frame(Some(&a), |fr| {
            wait_for_scan(&mut t, fr);
            t.command(ViewCmd::ExpandAll, PANE, fr);
            assert_eq!(t.view.rows().count(), 9, "the root's every folder open: all 8 items and the root");
            t.command(ViewCmd::Reset, PANE, fr);
            assert_eq!(t.view.rows().count(), 4, "only the root open: it and its three children");
            // Select Parent from a file inside docs/sub goes up one folder and Reselect Child comes back
            t.command(ViewCmd::ExpandAll, PANE, fr);
            let at = t.view.rows().position(|(n, _)| n == 4).unwrap();
            t.view.click(at, false, false);
            t.command(ViewCmd::SelectParent, PANE, fr);
            assert_eq!(t.view.selected(), Some(3));
            t.command(ViewCmd::SelectParent, PANE, fr);
            assert_eq!(t.view.selected(), Some(1));
            t.command(ViewCmd::ReselectChild, PANE, fr);
            assert_eq!(t.view.selected(), Some(3));
            t.command(ViewCmd::ReselectChild, PANE, fr);
            assert_eq!(t.view.selected(), Some(4));
        });
    }

    #[test]
    fn copy_info_lists_the_rows_on_screen_and_a_missing_column_is_refused() {
        let mut t = super::tree(&Settings::default(), ScanCache::shared());
        let mut f = super::files(&Settings::default(), ScanCache::shared());
        let a = fixture();
        with_frame(Some(&a), |fr| {
            wait_for_scan(&mut t, fr);
            wait_for_scan(&mut f, fr);
            let done = t.command(ViewCmd::CopyInfo, PANE, fr);
            let (text, said) = done.copy.unwrap();
            assert!(text.starts_with("Name\tSize\tAllocated\tItems\tFiles\r\n") && said.contains("visible rows"));
            assert_eq!(text.lines().count(), 1 + 4, "the header, the root and its three children");
            let (text, _) = f.command(ViewCmd::CopyInfo, PANE, fr).copy.unwrap();
            assert_eq!(text.lines().count(), 1 + 5, "the header and the five files");
            assert!(t.command(ViewCmd::Sort("Modified"), PANE, fr).refused, "Tree View has no Modified column");
            assert!(!t.command(ViewCmd::Sort("Allocated"), PANE, fr).refused);
            assert!(t.command(ViewCmd::Sort("Items"), PANE, fr).refused, "the Items column is hidden until the chooser brings it back");
            assert!(f.command(ViewCmd::Sort("Items"), PANE, fr).refused, "File View has no Items column");
            let done = f.command(ViewCmd::Sort("Name"), PANE, fr);
            assert!(!done.refused && done.save.is_some_and(|(k, _)| k == crate::file_view::COLUMNS_KEY), "a sort is kept with the columns");
        });
    }

    #[test]
    fn sizes_follow_the_unit_chosen_and_the_types_pane_can_be_hidden() {
        listing::set_units("uKB");
        assert_eq!(listing::size(2048), "2.0 KiB");
        listing::set_units("uB");
        assert_eq!(listing::size(2048), "2,048");
        listing::set_units("uDyn");
        assert_eq!(listing::size(2048), sprawl_shell::format::size(2048));
        let area = Rect::new(0.0, 0.0, 1000.0, 400.0);
        listing::set_types_shown(false);
        let (left, right) = listing::panes(area);
        listing::set_types_shown(true);
        assert_eq!((left, right.w), (area, 0.0), "the list takes the whole area");
        assert!(listing::panes(area).1.w > 0.0);
    }

    fn press(x: f32, y: f32, button: Button, clicks: u32) -> Event {
        Event::Press { x, y, button, clicks }
    }

    /// The point on row `k`'s name, window px.
    fn row_at(k: usize) -> (f32, f32) {
        let g = listing::geo(listing::panes(PANE).0);
        (g.rows.x + 200.0, g.rows.y + listing::ROW_H * k as f32 + listing::ROW_H / 2.0)
    }

    fn laid_out<V: Listing>(b: &mut ViewBody<V>) {
        let g = listing::geo(listing::panes(PANE).0);
        b.view.grid_mut().layout(&g);
    }

    fn send<V: Listing>(b: &mut ViewBody<V>, e: Event, mods: Mods, tree: &Arc<Tree>) -> Handled {
        with_frame(Some(tree), |fr| b.handle(&e, mods, Instant::now(), PANE, fr))
    }

    fn shift() -> Mods {
        Mods { shift: true, ..Mods::default() }
    }
    fn ctrl() -> Mods {
        Mods { ctrl: true, ..Mods::default() }
    }

    #[test]
    fn shift_right_click_opens_explorers_menu_for_the_row_clicked_and_with_several_picked_the_row_menu() {
        let a = fixture();
        let mut f = super::files(&Settings::default(), ScanCache::shared());
        with_frame(Some(&a), |fr| wait_for_scan(&mut f, fr));
        laid_out(&mut f);
        // files biggest first: big.bin 4, v.mp4 6, w.mp4 7, a.txt 2, c.txt 8
        f.view.click(0, false, false);
        let (x, y) = row_at(2);
        let h = send(&mut f, press(x, y, Button::Right, 1), shift(), &a);
        assert_eq!(h.took, Took::WindowsMenu { path: a.path_of(7), on_scan: true, picked: 1 }, "the row clicked, not the first of the picks");
        // two rows picked, then Shift+right-click on one of them: the row menu, the row clicked as primary, the real count
        f.view.click(0, false, false);
        f.view.click(3, true, false);
        let (x, y) = row_at(3);
        let h = send(&mut f, press(x, y, Button::Right, 1), shift(), &a);
        let Took::RowMenu { paths, picked, .. } = h.took else { panic!("{:?}", h.took) };
        assert_eq!((paths, picked), (vec![a.path_of(2)], 2), "node 2 is not the first of the picks in node order");
        // the plain right-click opens the row menu on the row too
        let (x, y) = row_at(1);
        let h = send(&mut f, press(x, y, Button::Right, 1), Mods::default(), &a);
        assert!(matches!(h.took, Took::RowMenu { picked: 1, ref paths, .. } if *paths == [a.path_of(6)]));
    }

    #[test]
    fn the_primary_row_the_picks_and_the_top_most_picks_are_three_sets() {
        let a = fixture();
        let mut t = super::tree(&Settings::default(), ScanCache::shared());
        with_frame(Some(&a), |fr| {
            wait_for_scan(&mut t, fr);
            t.command(ViewCmd::ExpandAll, PANE, fr);
        });
        // rows: root, docs, sub, big.bin, a.txt, media, v.mp4, w.mp4, c.txt; docs and its file picked, the keyboard on the file
        let at = |n: usize| t.view.rows().position(|(r, _)| r == n).unwrap();
        let (docs, file) = (at(1), at(2));
        t.view.click(docs, false, false);
        t.view.click(file, true, false);
        let got = t.targets();
        assert_eq!(got.primary_node, Some(2));
        assert_eq!(got.primary, Some(a.path_of(2)));
        assert_eq!((got.picked_count, got.top_count), (2, 1));
        assert_eq!(got.top, [a.path_of(1)]);
        assert_eq!(t.primary_path(), Some(a.path_of(2)));
        // the root is a primary row though no delete takes it
        t.view.click(0, false, false);
        let got = t.targets();
        assert_eq!((got.primary_node, got.top_count, got.picked_count), (Some(ROOT), 0, 1));
    }

    #[test]
    fn a_press_on_the_scroll_bar_scrolls_and_picks_no_row() {
        let items: Vec<(String, usize, u64, bool)> = (0..200).map(|i| (format!("f{i}.dat"), 0usize, 10 + i as u64, false)).collect();
        let t = Arc::new(tree_of_names(&items));
        let mut f = super::files(&Settings::default(), ScanCache::shared());
        with_frame(Some(&t), |fr| wait_for_scan(&mut f, fr));
        laid_out(&mut f);
        let g = listing::geo(listing::panes(PANE).0);
        let (track, thumb) = f.view.grid().rows(g.rows, 200).thumb(g.rows).expect("a bar");
        let (x, y) = (track.cx(), (thumb.bottom() + track.bottom()) / 2.0);
        let before = f.view.picks.selected();
        let h = send(&mut f, press(x, y, Button::Left, 1), Mods::default(), &t);
        assert_eq!(h.took, Took::Used);
        assert!(f.view.grid().scroll > 0.0, "the track paged");
        assert_eq!(f.view.picks.selected(), before, "no row was picked under the bar");
        // a release, and the thumb dragged: still no pick
        send(&mut f, Event::Release { x, y, button: Button::Left }, Mods::default(), &t);
        let (track, thumb) = f.view.grid().rows(g.rows, 200).thumb(g.rows).unwrap();
        let (x, y) = (thumb.cx(), thumb.cy());
        send(&mut f, press(x, y, Button::Left, 1), Mods::default(), &t);
        let h = send(&mut f, Event::PointerMove { x, y: y + 30.0 }, Mods::default(), &t);
        assert!(h.redraw && f.view.grid().scroll > 0.0 && track.h > 0.0);
        assert_eq!(f.view.picks.selected(), before);
        send(&mut f, Event::Release { x, y: y + 30.0, button: Button::Left }, Mods::default(), &t);
        // a press on a row still picks it
        let (x, y) = row_at(2);
        send(&mut f, press(x, y, Button::Left, 1), Mods::default(), &t);
        assert!(f.view.picks.selected().is_some());
    }

    /// Like `tree_of` with names of its own.
    fn tree_of_names(items: &[(String, usize, u64, bool)]) -> Tree {
        let refs: Vec<(&str, usize, u64, bool)> = items.iter().map(|(n, p, s, d)| (n.as_str(), *p, *s, *d)).collect();
        tree_of(&refs)
    }

    #[test]
    fn a_scan_made_for_a_tree_that_is_no_longer_on_screen_is_dropped() {
        let cache = ScanCache::shared();
        let mut t = super::tree(&Settings::default(), cache.clone());
        let (a, b) = (fixture(), fixture());
        with_frame(Some(&a), |fr| t.command(ViewCmd::Layout, PANE, fr));
        assert!(t.view.scan().is_none(), "a worker is making it: the view draws that it is preparing");
        assert_eq!(t.view.grid().note, listing::PREPARING);
        // the window changed the tree before the worker was done
        t.tree_changed(Some(&b));
        with_frame(Some(&b), |fr| wait_for_scan(&mut t, fr));
        assert!(Arc::ptr_eq(&t.view.scan().unwrap().tree, &b));
        std::thread::sleep(std::time::Duration::from_millis(100));
        let mut c = cache.borrow_mut();
        c.take_arrivals();
        assert!(c.made.iter().all(|(tree, _)| !Arc::ptr_eq(tree, &a)), "the old tree's scan was not kept");
    }

    #[test]
    fn closing_the_root_and_then_resetting_opens_it_as_the_winui_reset_does() {
        let a = fixture();
        let mut t = super::tree(&Settings::default(), ScanCache::shared());
        with_frame(Some(&a), |fr| {
            wait_for_scan(&mut t, fr);
            t.view.toggle(ROOT);
            assert_eq!(t.view.rows().count(), 1, "the root closed");
            t.command(ViewCmd::Reset, PANE, fr);
            assert_eq!(t.view.rows().count(), 4, "{{ROOT}} open: the root and its three children");
        });
    }

    #[test]
    fn a_new_scan_clears_what_was_lit_in_the_old_one() {
        let a = fixture();
        let mut f = super::files(&Settings::default(), ScanCache::shared());
        with_frame(Some(&a), |fr| wait_for_scan(&mut f, fr));
        laid_out(&mut f);
        let (x, y) = row_at(1);
        send(&mut f, Event::PointerMove { x, y }, Mods::default(), &a);
        assert!(f.view.grid().hot.is_some());
        let b = fixture();
        f.tree_changed(Some(&b));
        with_frame(Some(&b), |fr| wait_for_scan(&mut f, fr));
        assert!(f.view.grid().hot.is_none());
    }

    #[test]
    fn the_stamp_follows_what_changes_the_drawing() {
        let a = fixture();
        let mut t = super::tree(&Settings::default(), ScanCache::shared());
        with_frame(Some(&a), |fr| wait_for_scan(&mut t, fr));
        laid_out(&mut t);
        let s0 = t.stamp();
        // a folder opens and another closes with the same number of rows: the old stamp (a row count) saw no change
        let (x, y) = row_at(1);
        send(&mut t, press(x, y, Button::Left, 2), Mods::default(), &a);
        let s1 = t.stamp();
        assert_ne!(s0, s1);
        let (x, y) = row_at(1);
        send(&mut t, press(x, y, Button::Left, 2), Mods::default(), &a);
        let (x, y) = row_at(2);
        send(&mut t, press(x, y, Button::Left, 2), Mods::default(), &a);
        let s2 = t.stamp();
        assert_ne!(s1, s2);
        // the units are read from outside the body
        listing::set_units("uB");
        let s3 = t.stamp();
        listing::set_units("uDyn");
        assert_ne!(s2, s3);
        assert_eq!(t.stamp(), s2, "nothing changed: the same stamp");
    }

    #[test]
    fn selection_details_follow_the_winui_front_end() {
        let a = fixture();
        let mut t = super::tree(&Settings::default(), ScanCache::shared());
        let mut f = super::files(&Settings::default(), ScanCache::shared());
        with_frame(Some(&a), |fr| {
            wait_for_scan(&mut t, fr);
            wait_for_scan(&mut f, fr);
            t.command(ViewCmd::ExpandAll, PANE, fr);
        });
        laid_out(&mut t);
        laid_out(&mut f);
        let key = |name: KeyName, mods: Mods| Event::Key(KeyPress { name: Some(name), mods, text: None, repeat: false });
        // Shift+Left from a.txt: the file and its folder both stay picked
        let k = t.view.rows().position(|(n, _)| n == 2).unwrap();
        t.view.click(k, false, false);
        send(&mut t, key(KeyName::Left, shift()), Mods::default(), &a);
        assert_eq!(t.view.picks.marked().iter().copied().collect::<Vec<_>>(), [1, 2]);
        assert_eq!(t.view.picks.selected(), Some(1));
        // a Ctrl or Shift double click in File View picks the row alone
        f.view.click(0, false, false);
        let (x, y) = row_at(2);
        send(&mut f, press(x, y, Button::Left, 2), ctrl(), &a);
        assert!(f.view.picks.marked().is_empty());
        assert_eq!(f.view.picks.selected(), Some(7));
        // the menu key with no keyboard row opens the menu on the first row
        let mut empty = super::files(&Settings::default(), ScanCache::shared());
        with_frame(Some(&a), |fr| wait_for_scan(&mut empty, fr));
        laid_out(&mut empty);
        let h = send(&mut empty, Event::MenuKey { mods: Mods::default(), repeat: false }, Mods::default(), &a);
        assert!(matches!(h.took, Took::RowMenu { ref paths, .. } if *paths == [a.path_of(4)]), "{:?}", h.took);
        // leaving the tab drops the picks, not the keyboard's row
        f.view.click(0, false, false);
        f.view.click(1, true, false);
        Body::leave(&mut f);
        assert!(f.view.picks.marked().is_empty() && f.view.picks.selected().is_some());
        // hiding for a lost keyboard keeps them
        f.view.click(0, false, false);
        f.view.click(1, true, false);
        Body::hide(&mut f);
        assert_eq!(f.view.picks.marked().len(), 2);
    }

    #[test]
    fn an_empty_file_types_table_leaves_escape_to_others() {
        let mut types = Types::new(None);
        assert!(!types.key(Rect::new(0.0, 0.0, 400.0, 300.0), &KeyName::Escape));
    }

    #[test]
    fn carrying_a_row_into_tree_view_makes_it_the_row_a_parent_command_starts_from() {
        let a = fixture();
        let mut t = super::tree(&Settings::default(), ScanCache::shared());
        with_frame(Some(&a), |fr| {
            wait_for_scan(&mut t, fr);
            // big.bin (4) was the row in File View: Tree View opens its folders and goes to it
            assert!(t.carry(4, PANE, fr));
            assert_eq!(t.view.selected(), Some(4));
            assert_eq!(t.view.rows().count(), 7, "root, docs, sub and big.bin are open down to it");
            t.command(ViewCmd::SelectParent, PANE, fr);
            assert_eq!(t.view.selected(), Some(3));
            assert!(!t.carry(99, PANE, fr));
        });
    }

    /// Asks the view for its scan until it has one (a worker may be making it); the time the
    /// calls took on this thread, in ms, not the waiting between them.
    fn wait_for_scan<V: Listing>(b: &mut ViewBody<V>, f: &Frame) -> f64 {
        let mut spent = std::time::Duration::ZERO;
        for _ in 0..60_000 {
            let at = std::time::Instant::now();
            b.command(ViewCmd::Layout, PANE, f);
            spent += at.elapsed();
            if b.view.scan().is_some() {
                return spent.as_secs_f64() * 1000.0;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the scan was never made");
    }

    /// A tree of about `top * (1 + sub * (1 + files))` nodes: `top` folders, each with `sub`
    /// folders, each with `files` files.
    fn big_tree(top: usize, sub: usize, files: usize) -> Arc<Tree> {
        use sprawl_core::Node;
        let mut t = Tree { root_path: std::path::PathBuf::from("C:\\synthetic"), ..Tree::default() };
        t.nodes.push(Node { name: "synthetic".into(), is_dir: true, ..Node::default() });
        let add = |t: &mut Tree, name: String, parent: usize, size: u64, is_dir: bool| {
            let id = t.nodes.len();
            t.nodes.push(Node { name, is_dir, size, allocated: size, files: u64::from(!is_dir), parent: Some(parent), ..Node::default() });
            t.nodes[parent].children.push(id);
            id
        };
        for a in 0..top {
            let d = add(&mut t, format!("top{a}"), 0, 0, true);
            for b in 0..sub {
                let e = add(&mut t, format!("sub{b}"), d, 0, true);
                for f in 0..files {
                    add(&mut t, format!("file{f}.dat"), e, ((a * 7 + b * 13 + f * 31) % 9973) as u64 + 1, false);
                }
            }
        }
        for id in (1..t.nodes.len()).rev() {
            let p = t.nodes[id].parent.unwrap_or(0);
            let (size, alloc, files, folders) = (t.nodes[id].size, t.nodes[id].allocated, t.nodes[id].files, t.nodes[id].folders + u64::from(t.nodes[id].is_dir));
            t.nodes[p].size += size;
            t.nodes[p].allocated += alloc;
            t.nodes[p].files += files;
            t.nodes[p].folders += folders;
        }
        Arc::new(t)
    }

    /// The time the UI thread spends on the big-tree jobs (`cargo test --release -p sprawl-next
    /// -- --ignored --nocapture timing`). `SPRAWL_TIMING_SIZES` gives the node counts to try
    /// (default 1.2 million; `SPRAWL_TIMING_SKIP_FOLDING` leaves out the folding jobs); the tree is made in memory, nothing touches the disk.
    #[test]
    #[ignore = "a timing run, not a check"]
    fn timing_of_the_jobs_on_a_big_tree() {
        use std::time::Instant;
        let sizes: Vec<usize> = std::env::var("SPRAWL_TIMING_SIZES").ok().map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect()).unwrap_or_else(|| vec![1_220_000]);
        for size in sizes {
            // top folders of 100 subfolders of 60 files: 6,101 nodes each
            let tree = big_tree((size / 6_101).max(1), 100, 60);
            println!("--- {} nodes", tree.nodes.len());
            let cache = ScanCache::shared();
            let (mut t, mut f) = (super::tree(&Settings::default(), cache.clone()), super::files(&Settings::default(), cache));
            let ms = |at: Instant| at.elapsed().as_secs_f64() * 1000.0;
            with_frame(Some(&tree), |fr| {
                // the first view: what the UI thread does until the view can draw
                println!("first view (Tree):        UI thread {:9.1} ms", wait_for_scan(&mut t, fr));
                println!("first view (Files):       UI thread {:9.1} ms", wait_for_scan(&mut f, fr));
                let ctrl_a = KeyPress { name: Some(KeyName::Char('a')), mods: Mods { ctrl: true, ..Mods::default() }, text: None, repeat: false };
                let at = Instant::now();
                f.view.key(PANE, &ctrl_a);
                let a = ms(at);
                let at = Instant::now();
                let footer = f.view.footer();
                println!("Ctrl+A (Files):           UI thread {a:9.1} ms, then the footer {:9.1} ms ({})", ms(at), footer.0);
                let at = Instant::now();
                let _ = f.view.footer();
                println!("footer again (a paint):   UI thread {:9.1} ms", ms(at));
                let at = Instant::now();
                f.view.sort_by_column(0);
                println!("resort Files by name:     UI thread {:9.1} ms", ms(at));
                if std::env::var_os("SPRAWL_TIMING_SKIP_FOLDING").is_some() {
                    return;
                }
                let at = Instant::now();
                t.command(ViewCmd::ExpandAll, PANE, fr);
                println!("Expand All (Tree):        UI thread {:9.1} ms, {} rows", ms(at), t.view.rows().count());
                let at = Instant::now();
                t.view.sort_by_column(0);
                println!("resort Tree by name:      UI thread {:9.1} ms", ms(at));
                let at = Instant::now();
                t.view.key(PANE, &ctrl_a);
                let a = ms(at);
                let at = Instant::now();
                let footer = t.view.footer();
                println!("Ctrl+A (Tree, all rows):  UI thread {a:9.1} ms, then the footer {:9.1} ms ({})", ms(at), footer.0);
                let at = Instant::now();
                t.command(ViewCmd::Reset, PANE, fr);
                println!("Reset (F4):               UI thread {:9.1} ms, {} rows", ms(at), t.view.rows().count());
                let at = Instant::now();
                t.view.toggle(1);
                println!("open one folder:          UI thread {:9.1} ms", ms(at));
            });
        }
    }
}
