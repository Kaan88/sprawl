//! Tree View and File View as the window's tab bodies ([`crate::tabs::Body`]): the events the
//! window gives a body are mapped to the views' methods, what a view answers ([`Reaction`]) to
//! what the window does ([`Took`]), and the window's colours to the views' [`Skin`].
//!
//! The scan a view shows is made from the tree on screen (the window's tree, or the filter
//! box's view of it) the first time the view is drawn or asked something after the tree
//! changed, never per frame, and shared between the two views ([`ScanCache`]) so it is made
//! once. Nothing is made before the window's first frame: the views hold no scan until their
//! tab is shown.
//!
//! Deliberately not here: the row menu, the Windows menu and the clipboard (the window's, which
//! every surface shares), and Search's own page.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use mdshared_ui::gfx::{Painter, Rect};
use mdshared_ui::host::{Button, Cx, Event, KeyPress};
use mdshared_ui::keys::{KeyName, Mods};
use sprawl_core::{Tree, ROOT};
use sprawl_shell::commands_logic;
use sprawl_shell::settings::Settings;

use crate::file_view::FileView;
use crate::listing::{self, Grid, Picks, Reaction, Scan, Skin, Types};
use crate::rowmenu::Surface;
use crate::tabs::{Body, Done, Frame, Picture, Took, ViewCmd};
use crate::tree_view::{Focus, TreeView};

/// The most paths a row menu is opened on (as Search's).
const MOST_PATHS: usize = 100_000;

/// The scans made for the last two trees on screen (the whole tree and the filter box's view of
/// it), shared by the two views.
#[derive(Default)]
pub struct ScanCache {
    made: Vec<(Arc<Tree>, Arc<Scan>)>,
}

impl ScanCache {
    pub fn shared() -> Rc<RefCell<ScanCache>> {
        Rc::new(RefCell::new(ScanCache::default()))
    }

    /// The scan of `tree`: the one made before, else made now (the window's tree is shared, not
    /// copied).
    fn get(&mut self, tree: &Arc<Tree>) -> Arc<Scan> {
        if let Some((_, s)) = self.made.iter().find(|(t, _)| Arc::ptr_eq(t, tree)) {
            return s.clone();
        }
        let scan = Arc::new(Scan::from_arc(tree.clone()));
        if self.made.len() == 2 {
            self.made.remove(0);
        }
        self.made.push((tree.clone(), scan.clone()));
        scan
    }

    /// The scans are no longer wanted (a new scan replaced the old: the trees they hold go).
    fn forget(&mut self, keep: Option<&Arc<Tree>>) {
        self.made.retain(|(t, _)| keep.is_some_and(|k| Arc::ptr_eq(t, k)));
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
    fn picks(&self) -> &Picks;
    fn click(&mut self, row: usize, ctrl: bool, shift: bool);
    fn sort_column(&mut self, column: usize) -> bool;
    /// A picture's levels of the tree opened (File View has none).
    fn open(&mut self, _depth: usize) {}
    fn draw(&mut self, p: &mut Painter, skin: &Skin, area: Rect);
    fn draw_menu(&mut self, p: &mut Painter, skin: &Skin, w: f32, h: f32);
    fn footer(&self) -> (String, String);
    fn targets(&self) -> Vec<usize>;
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
    /// How many rows there are, and how they are sorted: for the stamp.
    fn shape(&self) -> (usize, (usize, bool));
    fn sort_title(&mut self, title: &str) -> bool;
    fn sort_reverse(&mut self) -> bool;
    /// The commands only Tree View has: folding and the parent. None for another view.
    fn tree_command(&mut self, _cmd: ViewCmd, _area: Rect) -> Option<bool> {
        None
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
            fn picks(&self) -> &Picks {
                &self.picks
            }
            fn draw(&mut self, p: &mut Painter, skin: &Skin, area: Rect) {
                <$ty>::draw(self, p, skin, area, false)
            }
            fn draw_menu(&mut self, p: &mut Painter, skin: &Skin, w: f32, h: f32) {
                <$ty>::draw_menu(self, p, skin, w, h)
            }
            fn footer(&self) -> (String, String) {
                (self.footer_left(), self.footer_right())
            }
            fn targets(&self) -> Vec<usize> {
                <$ty>::targets(self)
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
            $($extra)*
        }
    };
}

listing! {
    TreeView, Surface::Tree,
    fn copy_rows(&self) -> Vec<(usize, usize)> {
        self.rows().collect()
    }
    fn shape(&self) -> (usize, (usize, bool)) {
        (self.rows().count(), self.sort())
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
    fn shape(&self) -> (usize, (usize, bool)) {
        (self.files().len(), self.sort())
    }
    fn sort_title(&mut self, title: &str) -> bool {
        self.sort_by_title(title)
    }
    fn sort_reverse(&mut self) -> bool {
        FileView::sort_reverse(self)
    }
}

/// A view in a tab's slot.
pub struct ViewBody<V: Listing> {
    view: V,
    cache: Rc<RefCell<ScanCache>>,
    /// The tree the view's scan was made from.
    shown: Option<Arc<Tree>>,
    pointer: (f32, f32),
}

pub fn tree(settings: &Settings, cache: Rc<RefCell<ScanCache>>) -> ViewBody<TreeView> {
    ViewBody { view: TreeView::new(settings), cache, shown: None, pointer: (-1.0, -1.0) }
}

pub fn files(settings: &Settings, cache: Rc<RefCell<ScanCache>>) -> ViewBody<FileView> {
    ViewBody { view: FileView::new(settings), cache, shown: None, pointer: (-1.0, -1.0) }
}

fn skin(f: &Frame) -> Skin {
    Skin { pal: *f.pal, ink: *f.ink, high_contrast: f.high_contrast, icon_face: f.icon_face }
}

impl<V: Listing> ViewBody<V> {
    /// The view shows the tree on screen: its scan is made when the tree is not the one it has.
    fn ensure(&mut self, tree: Option<&Arc<Tree>>) {
        let same = match (&self.shown, tree) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.shown = tree.cloned();
        let scan = tree.map(|t| self.cache.borrow_mut().get(t));
        self.view.set_scan(scan);
    }

    /// The paths of the nodes a command acts on.
    fn paths(&self) -> Vec<std::path::PathBuf> {
        let Some(scan) = self.view.scan() else { return Vec::new() };
        self.view.targets().into_iter().take(MOST_PATHS).map(|n| scan.tree.path_of(n)).collect()
    }

    fn took(&mut self, cx: &mut Cx<'_, crate::Msg>, r: Reaction, by_key: bool, shift: bool) -> Took {
        if r.redraw {
            cx.request_redraw_all();
        }
        self.answer(r, by_key, shift)
    }

    /// What the window does for what the view answered.
    fn answer(&mut self, r: Reaction, by_key: bool, shift: bool) -> Took {
        if let Some((x, y)) = r.row_menu {
            let paths = self.paths();
            // Shift+right-click: Explorer's own menu for the row, straight away
            if shift && !by_key {
                if let Some(path) = paths.into_iter().next() {
                    return Took::WindowsMenu { path, on_scan: true };
                }
                return Took::Used;
            }
            return Took::RowMenu { surface: V::SURFACE, paths, on_scan: true, x, y, by_key };
        }
        match r.save {
            Some((key, line)) => Took::Saved(key, line),
            None if r.redraw => Took::Used,
            None => Took::Unused,
        }
    }
}

impl<V: Listing> Body for ViewBody<V> {
    fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame) {
        self.ensure(f.tree);
        self.view.draw(p, &skin(f), pane);
    }

    fn event(&mut self, cx: &mut Cx<'_, crate::Msg>, event: &Event, pane: Rect, f: &Frame) -> Took {
        self.ensure(f.tree);
        // the columns' menu is a popup: it takes the pointer and the keys while it is open
        if self.view.grid().col_menu.is_some() {
            if !matches!(event, Event::PointerMove { .. } | Event::Press { .. } | Event::Wheel { .. } | Event::Key(_)) {
                return Took::Unused;
            }
            if let Event::PointerMove { .. } = event {
                cx.set_cursor(mdshared_ui::cursor::Cursor::Default);
            }
            if let Some(r) = self.view.grid_mut().menu_event(event, self.pointer) {
                let took = self.took(cx, r, false, false);
                cx.request_redraw_all();
                return if took == Took::Unused { Took::Used } else { took };
            }
        }
        let mods = cx.mods();
        match event {
            Event::PointerMove { x, y } => {
                self.pointer = (*x, *y);
                if self.view.pointer_move(pane, *x, *y) {
                    cx.request_redraw_all();
                }
                cx.set_cursor(self.view.cursor());
                Took::Used
            }
            Event::PointerLeave => {
                if self.view.pointer_leave() {
                    cx.request_redraw_all();
                }
                Took::Unused
            }
            Event::Press { x, y, button, clicks } => {
                let r = self.view.press(pane, *x, *y, *button, *clicks, mods);
                let took = self.took(cx, r, false, mods.shift);
                // a press in the pane is the body's, which then has the keyboard
                if took == Took::Unused { Took::Used } else { took }
            }
            Event::Release { x, y, button } => {
                let r = self.view.release(pane, *x, *y, *button);
                self.took(cx, r, false, false)
            }
            Event::Wheel { dy, .. } => {
                let (x, y) = self.pointer;
                if !pane.contains(x, y) {
                    return Took::Unused;
                }
                if self.view.wheel(pane, x, y, *dy) {
                    cx.request_redraw_all();
                }
                Took::Used
            }
            Event::MenuKey { .. } => {
                let r = self.view.menu_key(pane);
                self.took(cx, r, true, false)
            }
            // F4, F6 and F8 (with Shift or not) are the window's menu commands, which act on the
            // views through `command`
            Event::Key(k) if matches!(k.name, Some(KeyName::F(4 | 6 | 8))) => Took::Unused,
            Event::Key(k) => {
                // Shift+F10 is the menu key's twin
                let r = if k.name == Some(KeyName::F(10)) && k.mods.shift { self.view.menu_key(pane) } else { self.view.key(pane, k) };
                self.took(cx, r, k.name == Some(KeyName::F(10)), false)
            }
            _ => Took::Unused,
        }
    }

    fn tree_changed(&mut self, tree: Option<&Arc<Tree>>) {
        // what the view holds belongs to the old tree: it is let go, and the new one is taken
        // when the view is next drawn
        self.shown = None;
        self.view.set_scan(None);
        self.cache.borrow_mut().forget(tree);
    }

    fn stamp(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.shown.as_ref().map(Arc::as_ptr).hash(&mut h);
        let g = self.view.grid();
        let picks = self.view.picks();
        (format!("{:?}", g.hot), g.scroll.to_bits(), g.table.to_setting(), g.table.dragging(), g.col_menu.is_some()).hash(&mut h);
        (picks.selected, &picks.marked).hash(&mut h);
        (self.view.types().state(), self.view.shape(), listing::types_shown()).hash(&mut h);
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
    }

    fn picture(&mut self, s: &Picture, pane: Rect, f: &Frame) -> Result<Option<Took>, String> {
        self.ensure(f.tree);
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
        if let Some(i) = s.row_menu {
            // as a right-click on the row's name would open it
            let count = self.view.shape().0;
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
    }

    fn command(&mut self, cmd: ViewCmd, pane: Rect, f: &Frame) -> Done {
        self.ensure(f.tree);
        if self.view.scan().is_none() && cmd != ViewCmd::Layout {
            return Done::default();
        }
        let redraw = |save: Option<(&'static str, String)>| Done { redraw: true, save, ..Done::default() };
        match cmd {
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
        }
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
            t.command(ViewCmd::Layout, PANE, fr);
            f.command(ViewCmd::Layout, PANE, fr);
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
        with_frame(Some(&b), |fr| t.command(ViewCmd::Layout, PANE, fr));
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
