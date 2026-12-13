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
#[allow(dead_code)]
const MOST_PATHS: usize = 100_000;

/// What the workers say when a scan is ready: the window's message (set once by the window).
static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static WAKE_PENDING: WakePending = WakePending(AtomicBool::new(false));

struct WakePending(AtomicBool);

impl WakePending {
    fn request(&self) -> bool {
        !self.0.swap(true, Ordering::SeqCst)
    }

    fn begin_poll(&self) {
        // Workers publish before request(). Their swaps pass that publication to this
        // acquiring swap, including when they saw a pending wake. A worker ordered after the
        // clear can queue another wake. The clearing RMW also orders the polls that follow it.
        self.0.swap(false, Ordering::SeqCst);
    }
}

/// Gives the workers a way to wake the window when a scan they made is ready.
pub fn wake_with(f: impl Fn() + Send + Sync + 'static) {
    let _ = WAKE.set(Box::new(f));
}

pub(crate) fn wake() {
    if let Some(f) = WAKE.get() {
        if WAKE_PENDING.request() {
            f();
        }
    }
}

/// Clear before taking any results, so a worker publishing during the poll can wake us again.
pub(crate) fn begin_wake() {
    WAKE_PENDING.begin_poll();
}

type Arrivals = Arc<Mutex<Vec<(Arc<Tree>, Arc<Scan>)>>>;

/// A job for a worker.
type Job = Box<dyn FnOnce() + Send>;

/// How the cache's jobs run: each on a thread of its own, or (a test's) queued until the test
/// runs them, so the order things arrive in is the test's.
enum Runner {
    Threads,
    #[cfg(test)]
    Queue(Vec<Job>),
}

/// A scan being made for a tree: the order File View's list is made in, and the flag that
/// tells its worker to stop between stages.
struct Pending {
    tree: Arc<Tree>,
    sort: (usize, bool),
    stop: Arc<AtomicBool>,
}

/// The scans made for the tree on screen, shared by the two views. Each is made on a worker and
/// tagged with the tree it was made from (`Arc::ptr_eq`): what arrives for a tree that is no
/// longer wanted is dropped, and a worker for such a tree stops at its next stage.
///
/// File View's list comes in its own order: the cache keeps that order ([`files_sort`]) as the
/// view's settings and sorts change, so the first view shown, whichever it is, has the list made
/// in it; a scan made in another order (the sort changed while it was being made) is ordered
/// again on a worker, never on the window's thread.
///
/// [`files_sort`]: ScanCache::files_sort
pub struct ScanCache {
    made: Vec<(Arc<Tree>, Arc<Scan>)>,
    pending: Vec<Pending>,
    arrivals: Arrivals,
    /// The order File View keeps its list in, which the worker makes the list in.
    pub files_sort: (usize, bool),
    types_sort: (usize, bool),
    runner: Runner,
}

impl Default for ScanCache {
    fn default() -> ScanCache {
        ScanCache { made: Vec::new(), pending: Vec::new(), arrivals: Arrivals::default(), files_sort: sprawl_shell::tables_logic::DEFAULT_SORTS.files, types_sort: sprawl_shell::tables_logic::DEFAULT_SORTS.exts, runner: Runner::Threads }
    }
}

impl ScanCache {
    pub fn export_type_rows(&mut self, tree: &Arc<Tree>) -> Vec<sprawl_shell::tables_logic::ExtRow> {
        use sprawl_shell::tables_logic::{ext_rows, sort_ext_rows};

        self.take_arrivals();
        let mut rows = self.made.iter().find(|(t, _)| Arc::ptr_eq(t, tree)).map_or_else(|| {
            let alloc: Vec<_> = tree.nodes.iter().map(|n| n.allocated).collect();
            ext_rows(tree, &alloc)
        }, |(_, scan)| scan.exts.clone());
        sort_ext_rows(&mut rows, self.types_sort);
        rows
    }

    pub fn shared() -> Rc<RefCell<ScanCache>> {
        Rc::new(RefCell::new(ScanCache::default()))
    }

    /// A cache whose jobs wait for [`run_queued`](Self::run_queued) (a test's).
    #[cfg(test)]
    pub fn queued() -> Rc<RefCell<ScanCache>> {
        Rc::new(RefCell::new(ScanCache { runner: Runner::Queue(Vec::new()), ..ScanCache::default() }))
    }

    /// Runs the jobs queued so far, in the order they were started; how many ran.
    #[cfg(test)]
    pub fn run_queued(&mut self) -> usize {
        match &mut self.runner {
            Runner::Queue(q) => {
                let jobs = std::mem::take(q);
                let n = jobs.len();
                for job in jobs {
                    job();
                }
                n
            }
            Runner::Threads => 0,
        }
    }

    /// Takes what the workers have finished: kept when its tree is still wanted in that order.
    /// A tree's scan in a new order takes the place of the one before.
    fn take_arrivals(&mut self) {
        let arrived = std::mem::take(&mut *self.arrivals.lock().unwrap_or_else(|e| e.into_inner()));
        for (tree, scan) in arrived {
            let Some(at) = self.pending.iter().position(|p| Arc::ptr_eq(&p.tree, &tree) && p.sort == scan.files_sort) else { continue };
            self.pending.remove(at);
            self.made.retain(|(t, _)| !Arc::ptr_eq(t, &tree));
            if self.made.len() == 2 {
                self.made.remove(0);
            }
            self.made.push((tree, scan));
        }
    }

    /// The scan of `tree` when it is made, with File View's list in the order `files` when one
    /// is asked for (File View asks; Tree View takes any). Else a worker is started for it (once)
    /// and the answer is `None`: the view draws that it is preparing.
    fn get(&mut self, tree: &Arc<Tree>, files: Option<(usize, bool)>) -> Option<Arc<Scan>> {
        self.take_arrivals();
        let made = self.made.iter().find(|(t, _)| Arc::ptr_eq(t, tree)).map(|(_, s)| s.clone());
        let busy = |sort: Option<(usize, bool)>| self.pending.iter().any(|p| Arc::ptr_eq(&p.tree, tree) && sort.is_none_or(|s| s == p.sort));
        match made {
            Some(scan) if files.is_none_or(|f| f == scan.files_sort) => Some(scan),
            // made in another order: ordered again on a worker
            Some(scan) => {
                let want = files.unwrap_or(self.files_sort);
                if !busy(Some(want)) {
                    self.reorder(tree, &scan, want);
                }
                None
            }
            None => {
                // a scan already being made is waited for, and ordered again if need be
                if !busy(None) {
                    self.start(tree, files.unwrap_or(self.files_sort));
                }
                None
            }
        }
    }

    /// Starts `job` for `tree` in the order `sort`; false when no worker could be had.
    fn launch(&mut self, tree: &Arc<Tree>, sort: (usize, bool), stop: Arc<AtomicBool>, job: Job) -> bool {
        let started = match &mut self.runner {
            Runner::Threads => std::thread::Builder::new().name("sprawl-prepare".into()).spawn(job).is_ok(),
            #[cfg(test)]
            Runner::Queue(q) => {
                q.push(job);
                true
            }
        };
        if started {
            self.pending.push(Pending { tree: tree.clone(), sort, stop });
        }
        started
    }

    fn start(&mut self, tree: &Arc<Tree>, sort: (usize, bool)) {
        let stop = Arc::new(AtomicBool::new(false));
        let (t, arrivals, flag) = (tree.clone(), self.arrivals.clone(), stop.clone());
        let job = Box::new(move || {
            let go_on = || !flag.load(Ordering::Relaxed);
            let Some(scan) = Scan::from_arc_while(t.clone(), sort, go_on) else { return };
            let scan = Arc::new(scan);
            arrivals.lock().unwrap_or_else(|e| e.into_inner()).push((t, scan.clone()));
            wake();
            // the name and folder places File View sorts by come after the scan is on screen
            if go_on() {
                scan.make_ranks();
            }
        });
        if !self.launch(tree, sort, stop, job) {
            // no thread to be had: made here, as it was before the worker
            if let Some(scan) = Scan::from_arc_while(tree.clone(), sort, || true) {
                self.made.push((tree.clone(), Arc::new(scan)));
            }
        }
    }

    /// `scan` of `tree` with File View's list in the order `sort`, made on a worker.
    fn reorder(&mut self, tree: &Arc<Tree>, scan: &Arc<Scan>, sort: (usize, bool)) {
        let stop = Arc::new(AtomicBool::new(false));
        let (t, from, arrivals, flag) = (tree.clone(), scan.clone(), self.arrivals.clone(), stop.clone());
        let job = Box::new(move || {
            let go_on = || !flag.load(Ordering::Relaxed);
            let Some(scan) = from.reordered(sort, go_on) else { return };
            let scan = Arc::new(scan);
            arrivals.lock().unwrap_or_else(|e| e.into_inner()).push((t, scan.clone()));
            wake();
            if go_on() {
                scan.make_ranks();
            }
        });
        if !self.launch(tree, sort, stop, job) {
            if let Some(again) = scan.reordered(sort, || true) {
                self.made.retain(|(t, _)| !Arc::ptr_eq(t, tree));
                self.made.push((tree.clone(), Arc::new(again)));
            }
        }
    }

    /// The scan of `tree` in whatever order it was made (the map's colours and sizes), or None
    /// while a worker makes it (one is started when none is).
    pub fn scan_for(&mut self, tree: &Arc<Tree>) -> Option<Arc<Scan>> {
        self.get(tree, None)
    }

    /// The scan of `tree` (in File View's order `files` when asked), waiting for the worker (a
    /// picture's run, which has no window to wake).
    fn wait(&mut self, tree: &Arc<Tree>, files: Option<(usize, bool)>) -> Arc<Scan> {
        loop {
            if let Some(s) = self.get(tree, files) {
                return s;
            }
            #[cfg(test)]
            if self.run_queued() > 0 {
                continue;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The scans are no longer wanted (a new scan replaced the old: the trees they hold go) but
    /// for `keep`'s; a worker still busy for another is told to stop at its next stage.
    fn forget(&mut self, keep: Option<&Arc<Tree>>) {
        let wanted = |t: &Arc<Tree>| keep.is_some_and(|k| Arc::ptr_eq(t, k));
        self.made.retain(|(t, _)| wanted(t));
        self.pending.retain(|p| {
            let keep = wanted(&p.tree);
            if !keep {
                p.stop.store(true, Ordering::Relaxed);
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
    fn picks(&mut self) -> &mut listing::Picks;
    fn node_at(&self, row: usize) -> Option<usize>;
    fn row_of(&self, node: usize) -> Option<usize>;
    fn expanded(&self) -> Option<Vec<usize>> { None }
    fn restore_expanded(&mut self, _nodes: Vec<usize>) {}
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
    #[allow(dead_code)]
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
    /// What a Delete takes from the picks, with the tree they are nodes of.
    fn delete_rows(&self) -> Option<(Arc<Tree>, crate::tabs::DeleteRows)>;
    fn is_marked(&self, node: usize) -> bool;
    fn clear_marks(&mut self);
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
            fn picks(&mut self) -> &mut listing::Picks {
                &mut self.picks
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
            fn delete_rows(&self) -> Option<(Arc<Tree>, crate::tabs::DeleteRows)> {
                <$ty>::delete_rows(self)
            }
            fn is_marked(&self, node: usize) -> bool {
                self.picks.marked().contains(&node)
            }
            fn clear_marks(&mut self) {
                self.picks.clear_marks();
            }
            $($extra)*
        }
    };
}

listing! {
    TreeView, Surface::Tree,
    fn node_at(&self, row: usize) -> Option<usize> {
        self.rows().nth(row).map(|(node, _)| node)
    }
    fn row_of(&self, node: usize) -> Option<usize> {
        self.rows().position(|(n, _)| n == node)
    }
    fn expanded(&self) -> Option<Vec<usize>> {
        Some(self.expanded_folders())
    }
    fn restore_expanded(&mut self, nodes: Vec<usize>) {
        self.reopen_folders(nodes);
    }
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
    fn node_at(&self, row: usize) -> Option<usize> {
        self.files().get(row).copied()
    }
    fn row_of(&self, node: usize) -> Option<usize> {
        self.files().iter().position(|&n| n == node)
    }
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
    navigation: Option<Navigation>,
    pointer: (f32, f32),
    /// The scroll bars' pointers: the list's and the file types'.
    bar: BarPointer,
    types_bar: BarPointer,
    /// Counts what changed the drawing, for the window's stamp of a frame ([`Body::stamp`]).
    rev: u64,
}

/// A replacement branch can renumber every child, even the ones that still exist.
struct RowAddress {
    path: PathBuf,
    id: u64,
    folder: bool,
}

impl RowAddress {
    fn of(tree: &Tree, n: usize) -> Self {
        Self { path: tree.path_of(n), id: tree.nodes[n].id, folder: tree.nodes[n].is_dir }
    }

    fn in_tree(&self, tree: &Tree) -> Option<usize> {
        let n = sprawl_advisor::find_path(tree, &self.path)?;
        let item = &tree.nodes[n];
        (tree.path_of(n) == self.path && item.is_dir == self.folder && (self.id == 0 || self.id == item.id)).then_some(n)
    }
}

struct Navigation {
    selected: Option<RowAddress>,
    marked: Vec<RowAddress>,
    expanded: Option<Vec<RowAddress>>,
    top: Option<RowAddress>,
    scroll: f32,
}

pub fn tree(settings: &Settings, cache: Rc<RefCell<ScanCache>>) -> ViewBody<TreeView> {
    ViewBody::new(TreeView::new(settings), cache)
}

pub fn files(settings: &Settings, cache: Rc<RefCell<ScanCache>>) -> ViewBody<FileView> {
    let mut body = ViewBody::new(FileView::new(settings), cache);
    // the worker makes the list in the order the user left it in
    body.sync_sort();
    body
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
        ViewBody { view, cache, shown: None, navigation: None, pointer: (-1.0, -1.0), bar: BarPointer::new(), types_bar: BarPointer::new(), rev: 0 }
    }

    fn remember_navigation(&mut self) -> Option<Navigation> {
        let scan = self.view.scan()?.clone();
        let address = |n| RowAddress::of(&scan.tree, n);
        let scroll = self.view.grid().scroll;
        let row_height = self.view.grid().row_height;
        let top = self.view.node_at((scroll / row_height) as usize).map(address);
        let expanded = self.view.expanded().map(|nodes| nodes.into_iter().map(address).collect());
        let picks = self.view.picks();
        Some(Navigation {
            selected: picks.selected().map(address),
            marked: picks.marked().iter().copied().map(address).collect(),
            expanded, top, scroll,
        })
    }

    fn restore_navigation(&mut self, nav: Navigation, tree: &Tree) {
        if let Some(folders) = nav.expanded {
            self.view.restore_expanded(folders.iter().filter_map(|p| p.in_tree(tree)).collect());
        }
        let selected = nav.selected.and_then(|p| p.in_tree(tree)).filter(|&n| self.view.row_of(n).is_some());
        // A directory cannot be a surviving pick in File View.
        let marked: Vec<_> = nav.marked.iter().filter_map(|p| p.in_tree(tree))
            .filter(|&n| V::SURFACE != Surface::Files || !tree.nodes[n].is_dir).collect();
        let picks = self.view.picks();
        picks.select(selected.filter(|_| nav.marked.is_empty() || !marked.is_empty()));
        for n in marked {
            picks.mark(n);
        }
        let top = nav.top.and_then(|p| p.in_tree(tree)).and_then(|n| self.view.row_of(n));
        let grid = self.view.grid_mut();
        grid.scroll = top.map_or(nav.scroll, |row| row as f32 * grid.row_height + nav.scroll % grid.row_height);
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
        self.sync_sort();
        let scan = self.cache.borrow_mut().get(tree, self.view.files_sort());
        self.take(tree, scan);
    }

    /// The cache makes File View's list in the order File View keeps now (its settings read, a
    /// title clicked, Options > Sort by): whichever view is shown first.
    fn sync_sort(&mut self) {
        if let Some(sort) = self.view.files_sort() {
            self.cache.borrow_mut().files_sort = sort;
        }
    }

    /// The scan of `tree` is here (or not yet).
    fn take(&mut self, tree: &Arc<Tree>, scan: Option<Arc<Scan>>) {
        self.rev += 1;
        match scan {
            Some(scan) => {
                self.shown = Some(tree.clone());
                self.view.set_scan(Some(scan));
                if let Some(nav) = self.navigation.take() {
                    self.restore_navigation(nav, tree);
                }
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
            let scan = self.cache.borrow_mut().wait(tree, self.view.files_sort());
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
        self.fit_type_sort(pane);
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
                let before = self.view.types().sort;
                let r = self.view.release(pane, *x, *y, *button);
                let after = self.view.types().sort;
                if before != after {
                    self.cache.borrow_mut().types_sort = after;
                }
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
                let menu = k.name.as_ref().and_then(|name| crate::table_keys::key(name, k.mods)) == Some(crate::table_keys::Action::Menu);
                let r = if menu { self.view.menu_key(pane) } else { self.view.key(pane, k) };
                out.took = self.react(&mut out.redraw, r, menu, false);
            }
            _ => {}
        }
        self.finish(out)
    }

    fn fit_type_sort(&mut self, pane: Rect) {
        let width = listing::panes(pane).1.w;
        if width <= 0.0 { return; }
        let mut cache = self.cache.borrow_mut();
        let types = self.view.types_mut();
        types.fit(width);
        types.set_sort(cache.types_sort);
        cache.types_sort = types.sort;
    }

    fn finish(&mut self, out: Handled) -> Handled {
        if out.redraw {
            self.rev += 1;
            self.sync_sort();
        }
        out
    }
}

impl<V: Listing> Body for ViewBody<V> {
    fn set_table_row_height(&mut self, height: f32) {
        let grid = self.view.grid_mut();
        grid.scroll *= height / grid.row_height;
        grid.row_height = height;
        let types = self.view.types_mut();
        types.scroll *= height / types.row_height;
        types.row_height = height;
    }

    fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame) {
        self.ensure(f.tree);
        self.fit_type_sort(pane);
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
        self.navigation = None;
        self.view.set_scan(None);
        self.cache.borrow_mut().forget(tree);
        self.bar.cancel();
        self.types_bar.cancel();
        self.rev += 1;
    }

    fn tree_patched(&mut self, tree: Option<&Arc<Tree>>) {
        let navigation = self.remember_navigation().or_else(|| self.navigation.take());
        self.tree_changed(tree);
        self.navigation = navigation;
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

    fn place_menu(&mut self, p: &mut Painter, window: Rect) {
        if let Some(menu) = &mut self.view.grid_mut().col_menu {
            menu.place_in(p, window);
        }
    }

    fn pointer_leave(&mut self) -> bool {
        let changed = self.view.pointer_leave();
        if changed {
            self.rev += 1;
        }
        changed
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

    fn let_go(&mut self) {
        self.view.cancel();
        self.bar.cancel();
        self.types_bar.cancel();
        self.rev += 1;
    }

    fn primary_path(&self) -> Option<PathBuf> {
        self.menu_target().0
    }

    fn delete_rows(&self) -> Option<(Arc<Tree>, crate::tabs::DeleteRows)> {
        // only the scan the view shows (one being prepared has no rows yet)
        self.shown.as_ref()?;
        self.view.delete_rows()
    }

    fn marked_tile_rows(&self, node: usize) -> Option<(Arc<Tree>, crate::tabs::DeleteRows)> {
        self.view.is_marked(node).then(|| self.delete_rows()).flatten()
    }

    fn clear_marks(&mut self) {
        self.view.clear_marks();
        self.rev += 1;
    }

    fn has_table(&self) -> bool {
        true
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

    fn primary_node(&self) -> Option<usize> {
        let scan = self.view.scan()?;
        self.view.primary().filter(|&n| n < scan.tree.nodes.len())
    }

    fn carry(&mut self, node: usize, pane: Rect, f: &Frame) -> Done {
        self.ensure(f.tree);
        if self.view.scan().is_none() {
            return Done { preparing: f.tree.is_some(), refused: f.tree.is_none(), ..Done::default() };
        }
        if !self.view.carry(pane, node) {
            return Done { refused: true, ..Done::default() };
        }
        self.rev += 1;
        Done { redraw: true, ..Done::default() }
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
        self.sync_sort();
        self.rev += 1;
    }

    fn command(&mut self, cmd: ViewCmd, pane: Rect, f: &Frame) -> Done {
        self.ensure(f.tree);
        // a sort and the layout are the table's own and need no rows: they are kept, and the
        // scan follows them when it lands; the rest wait for the rows
        let needs_rows = !matches!(cmd, ViewCmd::Layout | ViewCmd::Sort(_) | ViewCmd::Reverse);
        if needs_rows && self.view.scan().is_none() {
            // being prepared: said so, not dropped (with no scan on screen there is nothing to
            // act on, as the WinUI front end's commands do nothing without a tree)
            return Done { preparing: f.tree.is_some(), ..Done::default() };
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
                let text = commands_logic::copy_info(&scan.tree, self.view.copy_rows().into_iter().map(|r| r.0), listing::size);
                Done { redraw: true, copy: Some((text, "Copied the visible rows to the clipboard".into())), ..Done::default() }
            }
            other => match self.view.tree_command(other, pane) {
                Some(true) => redraw(None),
                // nothing to do from here (the root has no parent, no child to go back to)
                Some(false) => Done::default(),
                None => Done { refused: true, ..Done::default() },
            },
        };
        if done.redraw {
            self.rev += 1;
            self.sync_sort();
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

    #[test]
    fn a_cleanup_guard_dropped_during_poll_is_seen_or_wakes_the_window_again() {
        for _ in 0..64 {
            let pending = WakePending(AtomicBool::new(false));
            let pin = Arc::new(());
            let guard = Arc::downgrade(&pin);
            let start = std::sync::Barrier::new(2);
            assert!(pending.request());
            std::thread::scope(|scope| {
                let finish = scope.spawn(|| {
                    start.wait();
                    drop(pin);
                    pending.request()
                });
                start.wait();
                pending.begin_poll();
                let saw_cleanup = guard.strong_count() == 0;
                assert!(finish.join().unwrap() || saw_cleanup);
            });
        }
    }
    const PANE: Rect = Rect { x: 20.0, y: 100.0, w: 1200.0, h: 500.0 };

    /// 1 docs/ (2 a.txt, 3 sub/ (4 big.bin)), 5 media/ (6 v.mp4, 7 w.mp4), 8 c.txt.
    fn fixture() -> Arc<Tree> {
        Arc::new(tree_of(&[("docs", 0, 0, true), ("a.txt", 1, 10, false), ("sub", 1, 0, true), ("big.bin", 3, 500, false), ("media", 0, 0, true), ("v.mp4", 5, 300, false), ("w.mp4", 5, 100, false), ("c.txt", 0, 5, false)]))
    }

    /// Runs `f` with a frame over `tree`.
    fn with_frame<R>(tree: Option<&Arc<Tree>>, f: impl FnOnce(&Frame) -> R) -> R {
        let (pal, ink) = (look::palette(true, false), look::ink(true));
        let view = View { w: 1360.0, h: 860.0, active: true, maximized: false, caret_on: false, bar_active: false };
        f(&Frame { view: &view, pal: &pal, ink: &ink, high_contrast: false, icon_face: false, tree, focused: true, whole: None, began: None, volumes: &[], scan_id: 0, scanning: false, filtered: false })
    }

    #[test]
    fn rereview_branch_patches_keep_surviving_tree_and_file_navigation() {
        let cache = ScanCache::queued();
        let (mut t, mut f) = (super::tree(&Settings::default(), cache.clone()), super::files(&Settings::default(), cache));
        let old = fixture();
        with_frame(Some(&old), |fr| {
            wait_for_scan(&mut t, fr);
            wait_for_scan(&mut f, fr);
        });
        t.view.expand_all(ROOT);
        t.view.picks.select(Some(2));
        f.view.picks.select(Some(2));
        t.view.picks.mark(6);
        f.view.picks.mark(6);
        t.view.picks.mark(2);
        f.view.picks.mark(2);
        t.view.grid.scroll = 3.0;
        f.view.grid.scroll = 4.0;
        let mut patched = (*old).clone();
        let sub = tree_of(&[("a.txt", 0, 10, false)]);
        sprawl_shell::tree_edit::replace_branch(&mut patched, 1, &sub);
        sprawl_shell::tree_edit::detach(&mut patched, 6);
        let patched = Arc::new(patched);
        let moved = sprawl_advisor::find_path(&patched, &old.path_of(2)).unwrap();
        assert_ne!(moved, 2);
        t.tree_patched(Some(&patched));
        f.tree_patched(Some(&patched));
        with_frame(Some(&patched), |fr| {
            wait_for_scan(&mut t, fr);
            wait_for_scan(&mut f, fr);
        });
        assert_eq!((t.view.primary(), f.view.primary()), (Some(moved), Some(moved)));
        assert_eq!((t.view.picks.marked().len(), f.view.picks.marked().len()), (1, 1));
        assert!(t.view.is_open(1));
        assert_eq!((t.view.grid.scroll, f.view.grid.scroll), (3.0, 4.0));
    }

    #[test]
    fn the_two_views_share_one_scan_made_when_they_are_first_asked_and_again_only_for_a_new_tree() {
        let cache = ScanCache::queued();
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
    fn f1s_tree_shortcuts_expand_pick_and_open_the_row_menu() {
        let mut body = super::tree(&Settings::default(), ScanCache::queued());
        let tree = fixture();
        with_frame(Some(&tree), |frame| {
            wait_for_scan(&mut body, frame);
            let press = |name, mods| Event::Key(mdshared_ui::host::KeyPress { name: Some(name), mods, text: None, repeat: false });
            let now = Instant::now();
            assert_eq!(body.view.rows().count(), 4);
            let star = press(KeyName::Char('*'), Mods::default());
            assert!(body.handle(&star, Mods::default(), now, PANE, frame).redraw);
            assert_eq!(body.view.rows().count(), 9);

            let ctrl = Mods { ctrl: true, ..Mods::default() };
            assert!(body.handle(&press(KeyName::Char('a'), ctrl), ctrl, now, PANE, frame).redraw);
            assert_eq!(body.view.picks.marked().len(), 9);
            let shift = Mods { shift: true, ..Mods::default() };
            let out = body.handle(&press(KeyName::F(10), shift), shift, now, PANE, frame);
            assert!(matches!(out.took, Took::RowMenu { by_key: true, .. }));
        });
    }

    #[test]
    fn the_folding_and_parent_commands_do_what_the_winui_front_end_does() {
        let mut t = super::tree(&Settings::default(), ScanCache::queued());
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
        let mut t = super::tree(&Settings::default(), ScanCache::queued());
        let mut f = super::files(&Settings::default(), ScanCache::queued());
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

    #[test]
    fn density_keeps_the_scrolled_selection_and_painted_hits_in_tree_and_file_views() {
        fn check<V: Listing>(mut body: ViewBody<V>, tree: &Arc<Tree>) {
            with_frame(Some(tree), |frame| wait_for_scan(&mut body, frame));
            let rows = listing::geo(listing::panes(PANE).0).rows;
            let scrolled_rows = 12.25;
            let picked_row = 21;
            let picked_node = body.view.node_at(picked_row).unwrap();
            let next_node = body.view.node_at(picked_row + 1).unwrap();
            body.view.grid_mut().scroll = scrolled_rows * listing::ROW_H;
            body.view.click(picked_row, false, false);

            let mut picks = sprawl_shell::theme_options::Picks::default();
            assert!(picks.set("density", "roomy"));
            let style = crate::theme_style::Style::from_picks(&picks, false, false);
            body.set_table_row_height(style.row_height(listing::ROW_H));
            assert_eq!(body.primary_node(), Some(picked_node));
            assert_eq!(body.view.grid().scroll, scrolled_rows * 32.0);

            let cy = rows.y + (picked_row as f32 - scrolled_rows + 0.5) * 32.0;
            let mut gfx = mdshared_ui::gfx::Gfx::new();
            let mut bitmap = mdshared_text::Bitmap::new(1280, 640);
            with_frame(Some(tree), |frame| {
                let _theme = style.scope();
                body.paint(&mut Painter::new(&mut bitmap, &mut gfx, 1.0), PANE, frame);
                let at = (cy as usize * bitmap.width as usize + (rows.x + 5.0) as usize) * 4;
                let [r, g, b] = frame.pal.on;
                assert_eq!(&bitmap.pixels[at..at + 4], &[b, g, r, 255], "the selected row is painted here");
            });

            let x = rows.cx();
            send(&mut body, press(x, cy + 32.0, Button::Left, 1), Mods::default(), tree);
            assert_eq!(body.primary_node(), Some(next_node));
            send(&mut body, press(x, cy, Button::Left, 1), Mods::default(), tree);
            assert_eq!(body.primary_node(), Some(picked_node));
        }

        let items: Vec<_> = (0..64).map(|i| (format!("file-{i:02}.bin"), ROOT, i + 1, false)).collect();
        let tree = Arc::new(tree_of_names(&items));
        check(super::tree(&Settings::default(), ScanCache::queued()), &tree);
        check(super::files(&Settings::default(), ScanCache::queued()), &tree);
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
        let mut f = super::files(&Settings::default(), ScanCache::queued());
        with_frame(Some(&a), |fr| wait_for_scan(&mut f, fr));
        laid_out(&mut f);
        // files biggest first: big.bin 4, v.mp4 6, w.mp4 7, a.txt 2, c.txt 8
        f.view.click(0, false, false);
        let (x, y) = row_at(2);
        let h = send(&mut f, press(x, y, Button::Right, 1), shift(), &a);
        assert_eq!(h.took, Took::WindowsMenu { path: a.path_of(7), on_scan: true, picked: 1 }, "the row clicked, not the first of the picks");
        // three rows picked (a.txt node 2, v.mp4 node 6, big.bin node 4, the keyboard on big.bin),
        // then Shift+right-click on v.mp4: the row menu, the row clicked as primary (neither
        // node 2, the first of the picks in node order, nor the keyboard's row), the real count
        f.view.click(3, false, false);
        f.view.click(1, true, false);
        f.view.click(0, true, false);
        assert_eq!(f.view.primary(), Some(4));
        let (x, y) = row_at(1);
        let h = send(&mut f, press(x, y, Button::Right, 1), shift(), &a);
        let Took::RowMenu { paths, picked, .. } = h.took else { panic!("{:?}", h.took) };
        assert_eq!((paths, picked), (vec![a.path_of(6)], 3), "v.mp4, the row clicked");
        // the plain right-click opens the row menu on the row too: one not picked, alone
        let (x, y) = row_at(2);
        let h = send(&mut f, press(x, y, Button::Right, 1), Mods::default(), &a);
        assert!(matches!(h.took, Took::RowMenu { picked: 1, ref paths, .. } if *paths == [a.path_of(7)]), "{:?}", h.took);
    }

    #[test]
    fn the_primary_row_the_picks_and_the_top_most_picks_are_three_sets() {
        let a = fixture();
        let mut t = super::tree(&Settings::default(), ScanCache::queued());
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
        let mut f = super::files(&Settings::default(), ScanCache::queued());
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

    #[test]
    fn a_lost_press_lets_go_of_a_scroll_bar_being_dragged() {
        let items: Vec<(String, usize, u64, bool)> = (0..200).map(|i| (format!("f{i}.dat"), 0usize, 10 + i as u64, false)).collect();
        let t = Arc::new(tree_of_names(&items));
        let mut f = super::files(&Settings::default(), ScanCache::queued());
        with_frame(Some(&t), |fr| wait_for_scan(&mut f, fr));
        laid_out(&mut f);
        let g = listing::geo(listing::panes(PANE).0);
        let (_, thumb) = f.view.grid().rows(g.rows, 200).thumb(g.rows).unwrap();
        let (x, y) = (thumb.cx(), thumb.cy());
        send(&mut f, press(x, y, Button::Left, 1), Mods::default(), &t);
        assert!(f.bar.active().0, "the thumb is held");
        // the press is lost (the window's let_go on PressLost, Focus(false) or Scale): no
        // release comes, and the next move drags nothing
        Body::let_go(&mut f);
        assert!(!f.bar.active().0);
        let at = f.view.grid().scroll;
        send(&mut f, Event::PointerMove { x, y: y + 60.0 }, Mods::default(), &t);
        assert_eq!(f.view.grid().scroll, at, "nothing dragged after the press was lost");
    }

    /// Like `tree_of` with names of its own.
    fn tree_of_names(items: &[(String, usize, u64, bool)]) -> Tree {
        let refs: Vec<(&str, usize, u64, bool)> = items.iter().map(|(n, p, s, d)| (n.as_str(), *p, *s, *d)).collect();
        tree_of(&refs)
    }

    #[test]
    fn a_scan_made_for_a_tree_that_is_no_longer_on_screen_is_dropped() {
        let cache = ScanCache::queued();
        let mut t = super::tree(&Settings::default(), cache.clone());
        let (a, b) = (fixture(), fixture());
        with_frame(Some(&a), |fr| t.command(ViewCmd::Layout, PANE, fr));
        assert!(t.view.scan().is_none(), "a worker is making it: the view draws that it is preparing");
        assert_eq!(t.view.grid().note, listing::PREPARING);
        // the window changed the tree before the worker was done
        t.tree_changed(Some(&b));
        with_frame(Some(&b), |fr| wait_for_scan(&mut t, fr));
        assert!(Arc::ptr_eq(&t.view.scan().unwrap().tree, &b));
        let mut c = cache.borrow_mut();
        c.run_queued();
        c.take_arrivals();
        assert!(c.made.iter().all(|(tree, _)| !Arc::ptr_eq(tree, &a)), "the old tree's scan was not kept");
    }

    #[test]
    fn closing_the_root_and_then_resetting_opens_it_as_the_winui_reset_does() {
        let a = fixture();
        let mut t = super::tree(&Settings::default(), ScanCache::queued());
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
        let mut f = super::files(&Settings::default(), ScanCache::queued());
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
        let mut t = super::tree(&Settings::default(), ScanCache::queued());
        with_frame(Some(&a), |fr| wait_for_scan(&mut t, fr));
        laid_out(&mut t);
        let s0 = t.stamp();
        // a folder opens and another closes, the rows as many and the keyboard's row the same
        // (the root) in both: only what is open differs, which a stamp of the row count and the
        // selection did not see
        let key = |name: KeyName| Event::Key(KeyPress { name: Some(name), mods: Mods::default(), text: None, repeat: false });
        for k in [KeyName::Down, KeyName::Right, KeyName::Up] {
            send(&mut t, key(k), Mods::default(), &a);
        }
        let s1 = t.stamp();
        let docs_open = (t.view.rows().count(), t.view.selected(), t.view.is_open(1), t.view.is_open(5));
        for k in [KeyName::Down, KeyName::Left, KeyName::Down, KeyName::Right, KeyName::Up, KeyName::Up] {
            send(&mut t, key(k), Mods::default(), &a);
        }
        let s2 = t.stamp();
        let media_open = (t.view.rows().count(), t.view.selected(), t.view.is_open(1), t.view.is_open(5));
        assert_eq!((docs_open, media_open), ((6, Some(ROOT), true, false), (6, Some(ROOT), false, true)), "the same rows and keyboard row, another folder open");
        assert_ne!(s0, s1);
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
        let mut t = super::tree(&Settings::default(), ScanCache::queued());
        let mut f = super::files(&Settings::default(), ScanCache::queued());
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
        let mut empty = super::files(&Settings::default(), ScanCache::queued());
        with_frame(Some(&a), |fr| wait_for_scan(&mut empty, fr));
        laid_out(&mut empty);
        let h = send(&mut empty, Event::MenuKey { mods: Mods::default(), repeat: false }, Mods::default(), &a);
        assert!(matches!(h.took, Took::RowMenu { ref paths, .. } if *paths == [a.path_of(4)]), "{:?}", h.took);
        let h = send(&mut empty, key(KeyName::F(10), shift()), shift(), &a);
        assert!(matches!(h.took, Took::RowMenu { by_key: true, ref paths, .. } if *paths == [a.path_of(4)]), "{:?}", h.took);
        let h = send(&mut t, key(KeyName::F(10), shift()), shift(), &a);
        assert!(matches!(h.took, Took::RowMenu { by_key: true, ref paths, .. } if *paths == [a.path_of(1)]), "{:?}", h.took);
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
    fn file_types_export_uses_the_last_header_sort_from_either_view() {
        let cache = ScanCache::queued();
        let settings = Settings::default();
        let mut tree_view = super::tree(&settings, cache.clone());
        let mut file_view = super::files(&settings, cache.clone());
        let tree = Arc::new(crate::listing::tests::tree_of(&[("a.txt", 0, 30, false), ("b.bin", 0, 10, false)]));
        let mut n = crate::Next::new(crate::page::Page::new(true, false, &settings, false), None, Vec::new(), true, None, crate::Marks::default());
        n.page.scan_cache = cache;
        n.page.tree = Some(tree.clone());
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-types-sort").unwrap();
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(1360, 860);
        let mut painter = Painter::new(&mut bmp, &mut gfx, 1.0);
        let header = listing::geo(listing::panes(PANE).1).header;
        let (x, y) = (header.x + 48.0, header.cy());
        let press = Event::Press { x, y, button: Button::Left, clicks: 1 };
        let release = Event::Release { x, y, button: Button::Left };
        let now = Instant::now();
        with_frame(Some(&tree), |frame| {
            wait_for_scan(&mut tree_view, frame);
            Body::paint(&mut tree_view, &mut painter, PANE, frame);
            tree_view.handle(&press, Mods::default(), now, PANE, frame);
            tree_view.handle(&release, Mods::default(), now, PANE, frame);
            assert_eq!(tree_view.view.types().sort, (1, false));
            wait_for_scan(&mut file_view, frame);
            Body::paint(&mut file_view, &mut painter, PANE, frame);
            assert_eq!(file_view.view.types().rows[0].ext, "bin");
        });
        for (tab, minute) in [(crate::page::FILES_TAB, "10.00"), (crate::page::SEARCH_TAB, "10.01")] {
            n.page.tab = tab;
            n.export_file_types(dir.path(), minute);
            let csv = std::fs::read_to_string(dir.path().join(format!("Sprawl file types {minute}.csv"))).unwrap();
            assert!(csv.lines().nth(1).unwrap().starts_with("\"bin\","));
        }
        with_frame(Some(&tree), |frame| {
            file_view.handle(&press, Mods::default(), now, PANE, frame);
            file_view.handle(&release, Mods::default(), now, PANE, frame);
            Body::paint(&mut tree_view, &mut painter, PANE, frame);
            assert_eq!(tree_view.view.types().sort, (1, true));
        });
        n.page.tab = crate::page::TREE_TAB;
        n.export_file_types(dir.path(), "10.02");
        let csv = std::fs::read_to_string(dir.path().join("Sprawl file types 10.02.csv")).unwrap();
        assert!(csv.lines().nth(1).unwrap().starts_with("\"txt\","));
    }

    fn types_with_different_size_and_alloc_order() -> Arc<Tree> {
        let mut tree = crate::listing::tests::tree_of(&[("a.bin", 0, 30, false), ("b.txt", 0, 10, false)]);
        tree.nodes[2].allocated = 128;
        Arc::new(tree)
    }

    #[test]
    fn file_types_export_keeps_the_effective_sort_after_resize() {
        let cache = ScanCache::queued();
        cache.borrow_mut().types_sort = (5, true);
        let mut view = super::files(&Settings::default(), cache.clone());
        let tree = types_with_different_size_and_alloc_order();
        let wide = Rect { w: 1800.0, ..PANE };
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(1920, 860);
        let mut painter = Painter::new(&mut bmp, &mut gfx, 1.0);
        with_frame(Some(&tree), |frame| {
            wait_for_scan(&mut view, frame);
            Body::paint(&mut view, &mut painter, wide, frame);
            assert_eq!(view.view.types().sort, (5, true));
            assert_eq!(view.view.types().rows[0].ext, "txt");
            let csv = commands_logic::export_types(&cache.borrow_mut().export_type_rows(&tree));
            assert!(csv.lines().nth(1).unwrap().starts_with("\"txt\","));

            Body::paint(&mut view, &mut painter, PANE, frame);
            assert_eq!(view.view.types().sort, (4, true));
            assert_eq!(view.view.types().rows[0].ext, "bin");
            let csv = commands_logic::export_types(&cache.borrow_mut().export_type_rows(&tree));
            assert!(csv.lines().nth(1).unwrap().starts_with("\"bin\","));

            Body::paint(&mut view, &mut painter, wide, frame);
            assert_eq!(view.view.types().sort, (4, true));
        });
    }

    #[test]
    fn file_types_swatch_header_keeps_pane_and_csv_order() {
        let cache = ScanCache::queued();
        let mut view = super::tree(&Settings::default(), cache.clone());
        let tree = types_with_different_size_and_alloc_order();
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(1360, 860);
        let mut painter = Painter::new(&mut bmp, &mut gfx, 1.0);
        with_frame(Some(&tree), |frame| {
            wait_for_scan(&mut view, frame);
            Body::paint(&mut view, &mut painter, PANE, frame);
            let before = commands_logic::export_types(&cache.borrow_mut().export_type_rows(&tree));
            let header = listing::geo(listing::panes(PANE).1).header;
            let (x, y) = (header.x + 10.0, header.cy());
            let now = Instant::now();
            view.handle(&Event::Press { x, y, button: Button::Left, clicks: 1 }, Mods::default(), now, PANE, frame);
            view.handle(&Event::Release { x, y, button: Button::Left }, Mods::default(), now, PANE, frame);
            assert_eq!(view.view.types().sort, (4, true));
            assert_eq!(view.view.types().rows[0].ext, "bin");
            assert_eq!(commands_logic::export_types(&cache.borrow_mut().export_type_rows(&tree)), before);
        });
    }

    #[test]
    fn carrying_a_row_into_tree_view_makes_it_the_row_a_parent_command_starts_from() {
        let a = fixture();
        let mut t = super::tree(&Settings::default(), ScanCache::queued());
        with_frame(Some(&a), |fr| {
            wait_for_scan(&mut t, fr);
            // big.bin (4) was the row in File View: Tree View opens its folders and goes to it
            assert!(t.carry(4, PANE, fr).redraw);
            assert_eq!(t.view.selected(), Some(4));
            assert_eq!(t.view.rows().count(), 7, "root, docs, sub and big.bin are open down to it");
            t.command(ViewCmd::SelectParent, PANE, fr);
            assert_eq!(t.view.selected(), Some(3));
            assert!(t.carry(99, PANE, fr).refused);
        });
    }

    #[test]
    fn a_worker_for_a_tree_no_longer_wanted_stops_between_its_stages() {
        let a = fixture();
        // every stage asks first; the whole run makes what prepare_arc makes
        let mut asked = 0;
        let whole = Scan::from_arc_while(a.clone(), (1, true), || {
            asked += 1;
            true
        })
        .unwrap();
        let reference = Scan::from_arc(a.clone(), (1, true));
        assert_eq!((whole.files.as_ref(), &whole.alloc, whole.exts.len(), &whole.colours), (reference.files.as_ref(), &reference.alloc, reference.exts.len(), &reference.colours));
        assert!(asked >= 5, "asked before each stage: {asked}");
        // told to stop after the first stages: nothing more is made
        for stop_at in 1..=asked {
            let mut n = 0;
            let made = Scan::from_arc_while(a.clone(), (1, true), || {
                n += 1;
                n < stop_at
            });
            assert!(made.is_none() && n == stop_at, "stopped at stage {stop_at}, asked {n} times");
        }
        // in the cache: a tree replaced before its worker ran makes nothing
        let cache = ScanCache::queued();
        let mut t = super::tree(&Settings::default(), cache.clone());
        with_frame(Some(&a), |fr| t.command(ViewCmd::Layout, PANE, fr));
        t.tree_changed(None);
        assert_eq!(cache.borrow_mut().run_queued(), 1);
        assert!(cache.borrow().arrivals.lock().unwrap().is_empty(), "the old tree's worker stopped before it made its scan");
    }

    /// Settings with File View's columns sorted by name, A to Z.
    fn files_by_name() -> Settings {
        let mut v = crate::file_view::FileView::new(&Settings::default());
        v.sort_by_column(0);
        assert_eq!(v.sort_in_use(), (0, false));
        let mut s = Settings::default();
        s.set(crate::file_view::COLUMNS_KEY, v.grid.table.to_setting());
        s
    }

    #[test]
    fn file_views_saved_sort_is_the_caches_when_tree_view_is_prepared_first_and_nothing_is_sorted_on_the_window_thread() {
        let a = fixture();
        let cache = ScanCache::queued();
        // the window makes its views before the settings are read, then gives them the settings
        let (mut t, mut f) = (super::tree(&Settings::default(), cache.clone()), super::files(&Settings::default(), cache.clone()));
        let saved = files_by_name();
        Body::apply_settings(&mut t, &saved);
        Body::apply_settings(&mut f, &saved);
        assert_eq!(cache.borrow().files_sort, (0, false), "the cache follows the settings read");
        // Tree View is shown first: its scan is made with File View's list in the saved order
        with_frame(Some(&a), |fr| {
            wait_for_scan(&mut t, fr);
            wait_for_scan(&mut f, fr);
        });
        let scan = f.view.scan().unwrap().clone();
        assert!(Arc::ptr_eq(&scan, t.view.scan().unwrap()), "one scan for both");
        assert_eq!(scan.files_sort, (0, false));
        assert_eq!(f.view.files().as_ptr(), scan.files.as_ptr(), "the list is the worker's own: not copied and sorted here");
        let names: Vec<&str> = f.view.files().iter().map(|&n| a.nodes[n].name.as_str()).collect();
        assert_eq!(names, ["a.txt", "big.bin", "c.txt", "v.mp4", "w.mp4"]);
        // a click on Size in File View: the cache makes the next scan in that order
        f.view.sort_by_column(1);
        f.finish(Handled { took: Took::Used, redraw: true, cursor: None });
        assert_eq!(cache.borrow().files_sort, (1, true));
    }

    #[test]
    fn a_scan_made_in_another_order_is_ordered_again_on_a_worker() {
        let a = fixture();
        let cache = ScanCache::queued();
        let (mut t, mut f) = (super::tree(&Settings::default(), cache.clone()), super::files(&Settings::default(), cache.clone()));
        // Tree View's scan is made with the list biggest first...
        with_frame(Some(&a), |fr| wait_for_scan(&mut t, fr));
        assert_eq!(t.view.scan().unwrap().files_sort, (1, true));
        // ...and File View's sort is changed (its settings read again) before it is shown
        Body::apply_settings(&mut f, &files_by_name());
        with_frame(Some(&a), |fr| f.command(ViewCmd::Layout, PANE, fr));
        assert!(f.view.scan().is_none() && f.view.grid().note == listing::PREPARING, "not sorted here: a worker orders it");
        assert_eq!(cache.borrow_mut().run_queued(), 1, "one job: the order, not the scan again");
        with_frame(Some(&a), |fr| f.command(ViewCmd::Layout, PANE, fr));
        let scan = f.view.scan().unwrap().clone();
        assert_eq!(scan.files_sort, (0, false));
        assert!(Arc::ptr_eq(&scan.tree, &a) && f.view.files().as_ptr() == scan.files.as_ptr());
        // a File View showing a list whose order its settings change lets it go for the worker's
        let mut by_size = Settings::default();
        let mut v = crate::file_view::FileView::new(&Settings::default());
        v.sort_by_column(2);
        by_size.set(crate::file_view::COLUMNS_KEY, v.grid.table.to_setting());
        Body::apply_settings(&mut f, &by_size);
        assert!(f.view.scan().is_none(), "let go, not sorted on the window's thread");
        with_frame(Some(&a), |fr| wait_for_scan(&mut f, fr));
        assert_eq!(f.view.scan().unwrap().files_sort, (2, true));
    }

    #[test]
    fn a_command_before_the_rows_are_prepared_is_said_and_a_sort_is_kept_for_them() {
        let a = fixture();
        let cache = ScanCache::queued();
        let (mut t, mut f) = (super::tree(&Settings::default(), cache.clone()), super::files(&Settings::default(), cache.clone()));
        with_frame(Some(&a), |fr| {
            for cmd in [ViewCmd::ExpandAll, ViewCmd::Reset, ViewCmd::SelectParent, ViewCmd::CopyInfo] {
                let done = t.command(cmd, PANE, fr);
                assert!(done.preparing && !done.redraw && done.copy.is_none(), "{cmd:?}: {done:?}");
            }
            assert!(t.carry(4, PANE, fr).preparing);
            // a sort needs no rows: kept, and the list is made in it
            let done = f.command(ViewCmd::Sort("Name"), PANE, fr);
            assert!(!done.preparing && !done.refused && done.save.is_some());
            assert_eq!(cache.borrow().files_sort, (0, false));
        });
        // with no scan on screen there is nothing to act on, and nothing is said
        with_frame(None, |fr| assert_eq!(t.command(ViewCmd::ExpandAll, PANE, fr), Done::default()));
        with_frame(Some(&a), |fr| {
            wait_for_scan(&mut t, fr);
            wait_for_scan(&mut f, fr);
            assert!(t.command(ViewCmd::ExpandAll, PANE, fr).redraw, "runs once the rows are there");
        });
        assert_eq!(f.view.scan().unwrap().files_sort, (0, false));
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
            // a test's cache: its jobs run here, in the order they were started; a window's (the
            // timing run's): its workers are waited for
            if b.cache.borrow_mut().run_queued() == 0 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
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
