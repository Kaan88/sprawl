//! File View on the toolkit: every file of the scan as one flat `table`, biggest first, with
//! the File Types pane beside it. The same model as Tree View ([`crate::tree_view`]): plain
//! state, a `draw` that works on the rows on screen only, and events that answer with a
//! [`Reaction`].
//!
//! The list (up to millions of files) is the scan's own, sorted by the WinUI front end's
//! shared code: `tables_logic::sort_file_list` on name and folder places made once, and
//! `reverse_file_list` when a click only turns the same column round.
//!
//! Deliberately not here: rename in place, delete, move and every other change to a file, and
//! the row menu itself (the host opens it where [`Reaction::row_menu`] says).
//! Delete, Shift+Delete and the row menu's commands are the host's (`deleting`, `row_action`).
//! 1.0.16 renamed only Search's results (F2, back in 2.1), never a File View row.
//! TODO(port): Ctrl+C of the picked files.

use crate::theme_style::DrawTheme;
use std::rc::Rc;
use std::sync::Arc;

use mdshared_ui::gfx::{Face, Painter, Rect};
use mdshared_ui::host::{Button, KeyPress};
use mdshared_ui::keys::Mods;
use mdshared_ui::table::{self, Align, Column, Sort, Table};
use sprawl_shell::format::{fmt_time, mid_path};
use sprawl_shell::settings::Settings;
use sprawl_shell::tables_logic::{self as logic, DEFAULT_SORTS, FILES};
use sprawl_shell::tables_rows_logic as rows_logic;

use crate::listing::{size, draw_card, draw_row_bg, geo, icon, panes, row_inks, vk, Grid, Headed, Hot, Picks, Reaction, RowNodes, Scan, Skin, Top, Types};
use crate::tree_view::Focus;

/// The settings key of the file list's columns: widths, sort, order and the hidden ones, as the
/// toolkit's table writes them. A key of this front end's own.
pub const COLUMNS_KEY: &str = "nextFileColumns";

// the column ids are the places in `FILES`, which the shared sorting goes by
const C_NAME: u32 = 0;
const C_SIZE: u32 = 1;
const C_ALLOC: u32 = 2;
const C_MODIFIED: u32 = 3;
const C_FOLDER: u32 = 4;

fn file_table() -> Table {
    let mut t = Table::new(vec![
        Column::new(C_NAME, "File Name", 360.0).min(160.0).flex(3.0),
        Column::new(C_SIZE, "Size", 92.0).min(72.0).align(Align::Right),
        Column::new(C_ALLOC, "Allocated", 92.0).min(72.0).align(Align::Right),
        Column::new(C_MODIFIED, "Modified", 130.0).min(110.0),
        Column::new(C_FOLDER, "Folder", 240.0).min(120.0).flex(2.0),
    ])
    .with_pinned(&[C_NAME]);
    t.set_sort(Some(Sort { column: DEFAULT_SORTS.files.0 as u32, descending: DEFAULT_SORTS.files.1 }));
    t
}

/// The list's rows as nodes of the scan.
struct FileRows<'a>(&'a [usize]);

impl RowNodes for FileRows<'_> {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn node(&self, row: usize) -> usize {
        self.0[row]
    }

    fn row_of(&self, node: usize) -> Option<usize> {
        self.0.iter().position(|&n| n == node)
    }
}

pub struct FileView {
    pub grid: Grid,
    pub types: Types,
    pub focus: Focus,
    pub picks: Picks,
    scan: Option<Arc<Scan>>,
    /// Every file, in the order of the sort: the scan's own list while the order is the one it
    /// was made in, copied only when a sort changes it.
    files: Arc<Vec<usize>>,
    sort: (usize, bool),
}

impl FileView {
    /// A view with no scan; `settings` gives the columns the user left.
    pub fn new(settings: &Settings) -> FileView {
        let mut v = FileView { grid: Grid::new(file_table(), COLUMNS_KEY), types: Types::new(None), focus: Focus::Tree, picks: Picks::default(), scan: None, files: Arc::new(Vec::new()), sort: DEFAULT_SORTS.files };
        v.apply_settings(settings);
        v
    }

    /// The settings file was read: the columns the user left are taken from it. A list on
    /// screen in another order than theirs is let go (none of it is sorted here, on the
    /// window's thread): the view's body takes the scan again, ordered on a worker.
    pub fn apply_settings(&mut self, settings: &Settings) {
        if let Some(saved) = settings.get(COLUMNS_KEY) {
            self.grid.table.apply_setting(saved);
            let before = self.sort;
            self.sort = self.grid.table.sort().map_or(DEFAULT_SORTS.files, |s| (s.column as usize, s.descending));
            if self.sort.0 >= FILES.len() {
                self.sort = DEFAULT_SORTS.files;
            }
            if self.sort != before && self.scan.is_some() {
                self.set_scan(None);
            }
        }
    }

    /// Shows a scan: every file, in the order of the sort, none picked.
    pub fn set_scan(&mut self, scan: Option<Arc<Scan>>) {
        self.types.set_scan(scan.as_deref());
        self.files = scan.as_ref().map(|s| s.files.clone()).unwrap_or_default();
        let made_in = scan.as_ref().map(|s| s.files_sort);
        self.scan = scan;
        self.picks = Picks::default();
        self.grid.reset_for_scan();
        // the worker sorted the list as File View's saved sort says; one that has changed since
        // is sorted here
        if made_in.is_some_and(|m| m != self.sort) {
            self.sort_list();
        }
    }

    /// The order the list is kept in now: the cache of scans makes the next one in it.
    pub fn sort_in_use(&self) -> (usize, bool) {
        self.sort
    }

    pub fn scan(&self) -> Option<&Arc<Scan>> {
        self.scan.as_ref()
    }

    #[cfg(test)]
    pub fn sort(&self) -> (usize, bool) {
        self.sort
    }

    /// A click on row `k` as the pointer makes it, with Ctrl and Shift as held.
    pub fn click_row(&mut self, k: usize, ctrl: bool, shift: bool) {
        if k < self.files.len() {
            self.picks.click(&FileRows(&self.files), k, ctrl, shift);
        }
    }

    /// The files in the order shown.
    pub fn files(&self) -> &[usize] {
        &self.files
    }

    // ------------------------------------------------------------------ sorting

    /// Orders the list by the sort (`State::sort_files`), with the name and folder places when
    /// the worker has made them, else by comparing.
    fn sort_list(&mut self) {
        let Some(scan) = self.scan.clone() else { return };
        logic::sort_file_list(&scan.tree, &scan.alloc, &scan.ranks(), self.sort, Arc::make_mut(&mut self.files).as_mut_slice());
    }

    /// Sorts by column `c` as a click on its title does (`next_sort`): another column starts
    /// biggest first (A to Z for a name, a folder), the same one turns round, which turns the
    /// list round without sorting it again where it can. False for a column with no order.
    pub fn sort_by_column(&mut self, c: usize) -> bool {
        let Some(col) = FILES.get(c) else { return false };
        if col.key() == logic::Key::None {
            return false;
        }
        let before = self.sort;
        self.sort = logic::next_sort(c, col.key(), before);
        self.grid.table.set_sort(Some(Sort { column: self.sort.0 as u32, descending: self.sort.1 }));
        let turned = before.0 == self.sort.0 && before.1 != self.sort.1 && self.scan.clone().is_some_and(|s| logic::reverse_file_list(&s.tree, &s.alloc, &s.ranks(), before.0, Arc::make_mut(&mut self.files).as_mut_slice()));
        if !turned {
            self.sort_list();
        }
        true
    }

    /// Options > Sort by: the column named `title`, as a click on it would. False when this
    /// table has none shown by that name.
    pub fn sort_by_title(&mut self, title: &str) -> bool {
        // a column the chooser has hidden is no column to sort by (it has no width)
        let hidden = (0..FILES.len()).filter(|&i| !self.grid.table.index_of(i as u32).is_some_and(|k| self.grid.table.is_shown(k))).fold(0u8, |bits, i| bits | 1 << i);
        let cols = logic::shown_cols(FILES, hidden);
        match logic::sort_col_for(&cols, title) {
            Some(c) => self.sort_by_column(c),
            None => false,
        }
    }

    /// Options > Sort by, Reverse Order.
    pub fn sort_reverse(&mut self) -> bool {
        self.sort_by_column(self.sort.0)
    }

    // ------------------------------------------------------------------ the footer

    pub fn footer_left(&self) -> String {
        match &self.scan {
            Some(scan) => self.picks.footer(&scan.tree),
            None => String::new(),
        }
    }

    pub fn footer_right(&self) -> String {
        self.scan.as_ref().map(|s| s.footer_right()).unwrap_or_default()
    }

    /// What a delete acts on: the picked files, or the keyboard's row.
    #[cfg(test)]
    pub fn targets(&self) -> Vec<usize> {
        match &self.scan {
            Some(scan) => self.picks.targets(&scan.tree),
            None => Vec::new(),
        }
    }

    /// The row a single-item command acts on: the one clicked or the keyboard is on.
    pub fn primary(&self) -> Option<usize> {
        self.picks.primary()
    }

    /// Every file picked.
    #[allow(dead_code)]
    pub fn picked(&self) -> Vec<usize> {
        self.picks.picked(&FileRows(&self.files))
    }

    /// The top-most picked rows and their size (worked out once for the picks as they are).
    pub fn top(&self) -> Rc<Top> {
        match &self.scan {
            Some(scan) => self.picks.top(&scan.tree),
            None => Rc::new(Top { nodes: Vec::new(), size: 0 }),
        }
    }

    /// What a Delete takes here (1.0.16's `delete` in File View, by `scan_targets`): the files of
    /// the list that are picked, in its order (with none marked, the keyboard's row when it is
    /// one); a mark that is not a file of the list makes it [`Stale`](crate::tabs::DeleteRows::Stale).
    pub fn delete_rows(&self) -> Option<(Arc<sprawl_core::Tree>, crate::tabs::DeleteRows)> {
        use crate::tabs::DeleteRows;
        let t = &self.scan.as_ref()?.tree;
        let marked = self.picks.marked();
        let targets: Vec<usize> = if marked.is_empty() {
            self.picks.selected_listed(&FileRows(&self.files)).into_iter().collect()
        } else {
            self.files.iter().copied().filter(|n| marked.contains(n)).collect()
        };
        let rows = match targets.as_slice() {
            _ if sprawl_shell::search_logic::picks_hidden(&targets, marked) => DeleteRows::Stale,
            [] => DeleteRows::Nothing,
            [n] => DeleteRows::One(*n),
            _ => DeleteRows::Many(targets),
        };
        Some((t.clone(), rows))
    }

    // ------------------------------------------------------------------ drawing

    /// Draws the view in `area`: the files on the left, the file types on the right. `bars` says
    /// which of the two scroll bars the pointer is on, to light it. Only the rows on screen are worked on.
    pub fn draw(&mut self, p: &mut Painter, skin: &Skin, area: Rect, bars: (bool, bool)) {
        let (left, right) = panes(area);
        let g = geo(left);
        self.grid.layout(&g);
        draw_card(p, skin, left);
        self.grid.draw_header(p, skin, &g);
        let rows = self.grid.rows(g.rows, self.files.len());
        let clip = p.clip(g.rows);
        match self.scan.clone() {
            Some(scan) => {
                let col = |id: u32| self.grid.table.index_of(id).filter(|&k| self.grid.table.is_shown(k));
                let (c_name, c_size, c_alloc, c_modified, c_folder) = (col(C_NAME), col(C_SIZE), col(C_ALLOC), col(C_MODIFIED), col(C_FOLDER));
                for i in rows.visible() {
                    let r = rows.rect(g.rows, i);
                    let n = self.files[i];
                    let node = &scan.tree.nodes[n];
                    let picked = self.picks.is_picked(n);
                    let hovered = self.grid.hot == Some(Hot::Row(i));
                    draw_row_bg(p, skin, r, i, mdshared_ui::anim::Id::new(("File row", &scan.tree.root_path, n)),
                        picked, hovered, hovered && self.grid.pressed_row == Some(n));
                    let (text, quiet, _) = row_inks(skin, picked);
                    if let Some(c) = c_name {
                        let cell = self.grid.table.cell(r, c);
                        let old = p.clip(cell);
                        let (code, stock) = icon::FILE;
                        skin.icon(p, code, stock, 13.0, Rect::new(cell.x + 10.0, r.y, 16.0, r.h), scan.colour_of(&node.extension()));
                        let tx = cell.x + 10.0 + 16.0 + 8.0;
                        p.theme_text(Face::Ui, 12.0, tx, cell.cy(), &node.name, if skin.high_contrast { text } else { skin.ink.text0 }, (cell.right() - tx - table::CELL_PAD).max(0.0));
                        p.restore(old);
                    }
                    if let Some(c) = c_size {
                        table::draw_cell_text(p, self.grid.table.cell(r, c), Align::Right, &size(node.size), text);
                    }
                    if let Some(c) = c_alloc {
                        table::draw_cell_text(p, self.grid.table.cell(r, c), Align::Right, &size(scan.alloc[n]), text);
                    }
                    if let Some(c) = c_modified {
                        let when = node.modified.map(fmt_time).unwrap_or_default();
                        table::draw_cell_text(p, self.grid.table.cell(r, c), Align::Left, &when, quiet);
                    }
                    if let Some(c) = c_folder {
                        let cell = self.grid.table.cell(r, c);
                        let folder = node.parent.map(|q| scan.tree.path_of(q).display().to_string()).unwrap_or_default();
                        // shortened in the middle, where the name of the place is: the whole path is
                        // what a tooltip would say
                        let chars = (((cell.w - 2.0 * table::CELL_PAD) / 6.5).max(0.0) as usize).max(16);
                        table::draw_cell_text(p, cell, Align::Left, &mid_path(&folder, chars), quiet);
                    }
                }
            }
            None => self.grid.draw_note(p, skin, g.rows),
        }
        p.restore(clip);
        self.grid.draw_bar(p, skin, &g, self.files.len(), bars.0);
        self.types.draw(p, skin, self.scan.as_deref(), right, bars.1);
    }

    /// The open menu of columns, over everything the host drew, in its window `w` by `h`.
    pub fn draw_menu(&mut self, p: &mut Painter, skin: &Skin, w: f32, h: f32) {
        self.grid.draw_menu(p, skin, w, h);
    }

    // ------------------------------------------------------------------ events

    fn geos(&self, area: Rect) -> (Rect, crate::listing::Geo) {
        let (left, right) = panes(area);
        (right, geo(left))
    }

    /// The pointer moved to `(x, y)`: true when something lit changed.
    pub fn pointer_move(&mut self, area: Rect, x: f32, y: f32) -> bool {
        let (right, g) = self.geos(area);
        let a = self.grid.moved(&g, self.files.len(), x, y);
        let b = self.types.moved(right, x, y);
        a || b
    }

    pub fn pointer_leave(&mut self) -> bool {
        let a = self.grid.hot.take().is_some();
        let b = self.types.leave();
        a || b
    }

    /// The cursor the pointer wants over the view.
    pub fn cursor(&self) -> mdshared_ui::cursor::Cursor {
        self.grid.cursor()
    }

    /// A press at `(x, y)`. While the columns' menu is open the host gives events to
    /// [`Grid::menu_event`] on `self.grid` first.
    pub fn press(&mut self, area: Rect, x: f32, y: f32, button: Button, clicks: u32, mods: Mods) -> Reaction {
        let (right, g) = self.geos(area);
        if button == Button::Left && self.types.press(right, x, y) {
            self.focus = Focus::Types;
            return Reaction::redraw();
        }
        match button {
            Button::Left => {
                if self.grid.press_header(&g, x, y) == Headed::Held {
                    self.focus = Focus::Tree;
                    return Reaction::redraw();
                }
            }
            Button::Right => {
                if self.grid.table.hit(g.header, x, y).is_some() {
                    self.grid.open_menu(x, y);
                    return Reaction::redraw();
                }
            }
            _ => return Reaction::default(),
        }
        let rows = self.grid.rows(g.rows, self.files.len());
        let Some(k) = rows.row_at(g.rows, x, y) else { return Reaction::default() };
        self.focus = Focus::Tree;
        if button == Button::Right {
            self.picks.menu_on(self.files[k]);
            return Reaction { redraw: true, row_menu: Some((x, y)), ..Reaction::default() };
        }
        self.grid.pressed_row = Some(self.files[k]);
        // Ctrl adds or takes away a row, Shift picks the run from the keyboard's row; neither on
        // a double click, which picks the row alone (`row_tapped_inner`)
        let (ctrl, shift) = if clicks >= 2 { (false, false) } else { (mods.ctrl, mods.shift) };
        self.picks.click(&FileRows(&self.files), k, ctrl, shift);
        Reaction::redraw()
    }

    /// A release at `(x, y)`: a click on a title sorts, a drag of an edge or a title is saved.
    pub fn release(&mut self, area: Rect, x: f32, y: f32, button: Button) -> Reaction {
        if button != Button::Left {
            return Reaction::default();
        }
        let (right, g) = self.geos(area);
        let released_row = self.grid.pressed_row.take().is_some();
        if let Some((click, mut reaction)) = self.grid.release_header(&g, x, y) {
            if let Some(c) = click {
                if self.sort_by_column(c) {
                    reaction = self.grid.saved();
                }
            }
            return reaction;
        }
        if self.types.release(right, x, y) {
            return Reaction::redraw();
        }
        Reaction { redraw: released_row, ..Reaction::default() }
    }

    /// The wheel at `(x, y)`, `dy` positive to scroll up: true when the view scrolled.
    pub fn wheel(&mut self, area: Rect, x: f32, y: f32, dy: f32) -> bool {
        let (right, g) = self.geos(area);
        if right.contains(x, y) {
            return self.types.wheel(right, dy);
        }
        self.grid.wheel(&g, self.files.len(), dy)
    }

    /// Lets go of any press held (the window lost the keyboard).
    pub fn cancel(&mut self) {
        self.grid.cancel();
        self.types.cancel();
    }

    /// The keyboard's row, or the first.
    fn key_row(&self) -> usize {
        self.picks.selected().and_then(|n| FileRows(&self.files).row_of(n)).unwrap_or(0)
    }

    fn reveal(&mut self, area: Rect) {
        let (_, g) = self.geos(area);
        let rows = self.grid.rows(g.rows, self.files.len());
        self.grid.scroll = rows.reveal(self.key_row());
    }

    /// The menu key or Shift+F10: the row menu at the keyboard's row.
    pub fn menu_key(&mut self, area: Rect) -> Reaction {
        // with no row of the keyboard's in the list the first row is the one (`row_menu_by_key`)
        let Some(n) = self.picks.selected().filter(|&n| self.files.contains(&n)).or_else(|| self.files.first().copied()) else { return Reaction::default() };
        self.picks.menu_on(n);
        self.reveal(area);
        let (_, g) = self.geos(area);
        let r = self.grid.rows(g.rows, self.files.len()).rect(g.rows, self.key_row());
        Reaction { redraw: true, row_menu: Some((r.x + 40.0, r.bottom())), ..Reaction::default() }
    }

    /// A key (`table_key` of the WinUI front end for File View): the arrows, page keys, Home and
    /// End move, with Shift they pick the run; Esc drops the picks, Ctrl+A picks every file;
    /// letters go to the next name that starts with them.
    pub fn key(&mut self, area: Rect, k: &KeyPress) -> Reaction {
        let Some(name) = &k.name else { return Reaction::default() };
        if self.focus == Focus::Types {
            let (right, _) = self.geos(area);
            return if self.types.key(right, name) { Reaction::redraw() } else { Reaction::default() };
        }
        let Some(scan) = self.scan.clone() else { return Reaction::default() };
        use crate::table_keys::Action;
        let action = crate::table_keys::key(name, k.mods);
        let shift = matches!(action, Some(Action::Extend(_)));
        match action {
            Some(Action::Escape) if !self.picks.marked().is_empty() => {
                self.picks.drop_marks();
                return Reaction::redraw();
            }
            Some(Action::SelectAll) => {
                self.picks.select_all(&FileRows(&self.files));
                return Reaction::redraw();
            }
            Some(Action::Move(_) | Action::Extend(_) | Action::Find) => {}
            _ => return Reaction::default(),
        }
        let Some(code) = vk(name) else { return Reaction::default() };
        let count = self.files.len();
        if count == 0 {
            return Reaction::default();
        }
        let (at, last, page) = (self.key_row(), count - 1, rows_logic::PAGE_ROWS);
        let to = match code {
            38 => at.saturating_sub(1),
            40 => (at + 1).min(last),
            33 => at.saturating_sub(page),
            34 => (at + page).min(last),
            36 => 0,
            35 => last,
            48..=57 | 65..=90 => {
                let typed = rows_logic::typed_prefix(code);
                let Some(i) = rows_logic::type_find(at, count, &typed, |i| scan.tree.nodes[self.files[i]].name.to_lowercase()) else { return Reaction::default() };
                if !rows_logic::type_find_keeps_picks(at, i) {
                    self.picks.clear_marks();
                }
                self.picks.step(&FileRows(&self.files), at, i, false, true);
                self.reveal(area);
                return Reaction::redraw();
            }
            _ => return Reaction::default(),
        };
        self.picks.step(&FileRows(&self.files), at, to, shift, false);
        self.reveal(area);
        Reaction::redraw()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::tests::tree_of;
    use crate::listing::ROW_H;
    use mdshared_ui::host::KeyPress;
    use mdshared_ui::keys::KeyName;

    const AREA: Rect = Rect { x: 0.0, y: 0.0, w: 1200.0, h: 400.0 };

    /// 1 docs/ (2 a.txt 10, 3 sub/ (4 big.bin 500)), 5 media/ (6 v.mp4 300, 7 w.mp4 100), 8 c.txt 5.
    fn view() -> FileView {
        let t = tree_of(&[("docs", 0, 0, true), ("a.txt", 1, 10, false), ("sub", 1, 0, true), ("big.bin", 3, 500, false), ("media", 0, 0, true), ("v.mp4", 5, 300, false), ("w.mp4", 5, 100, false), ("c.txt", 0, 5, false)]);
        let mut v = FileView::new(&Settings::default());
        v.set_scan(Some(Arc::new(Scan::from_tree(t))));
        v
    }

    fn names(v: &FileView) -> Vec<String> {
        let t = &v.scan().unwrap().tree;
        v.files().iter().map(|&n| t.nodes[n].name.clone()).collect()
    }

    fn key(v: &mut FileView, name: KeyName, mods: Mods) {
        v.key(AREA, &KeyPress { name: Some(name), mods, text: None, repeat: false });
    }

    #[test]
    fn it_lists_every_file_and_no_folder_biggest_first() {
        let v = view();
        assert_eq!(names(&v), ["big.bin", "v.mp4", "w.mp4", "a.txt", "c.txt"]);
        assert_eq!(v.sort(), (1, true));
    }

    #[test]
    fn a_click_on_a_title_sorts_and_the_same_title_again_turns_the_list_round() {
        let mut v = view();
        assert!(v.sort_by_column(0));
        assert_eq!(v.sort(), (0, false));
        assert_eq!(names(&v), ["a.txt", "big.bin", "c.txt", "v.mp4", "w.mp4"]);
        assert!(v.sort_by_column(0));
        assert_eq!(names(&v), ["w.mp4", "v.mp4", "c.txt", "big.bin", "a.txt"]);
        // Size starts biggest first
        assert!(v.sort_by_column(1));
        assert_eq!(v.sort(), (1, true));
        assert_eq!(names(&v)[0], "big.bin");
        assert!(v.sort_by_column(1));
        assert_eq!(names(&v), ["c.txt", "a.txt", "w.mp4", "v.mp4", "big.bin"]);
        // by folder: a file's folder path, then its name
        assert!(v.sort_by_column(4));
        assert_eq!(v.sort(), (4, false));
        assert_eq!(names(&v), ["c.txt", "a.txt", "big.bin", "v.mp4", "w.mp4"]);
        assert_eq!(v.grid.table.sort(), Some(Sort { column: 4, descending: false }));
    }

    #[test]
    fn a_turned_list_is_the_list_the_sort_would_make() {
        let mut v = view();
        for c in [0usize, 1, 2, 3, 4] {
            v.sort_by_column(c);
            v.sort_by_column(c);
            let turned = v.files().to_vec();
            let s = v.scan().unwrap().clone();
            let mut sorted = s.files.to_vec();
            logic::sort_file_list(&s.tree, &s.alloc, &s.ranks(), v.sort(), &mut sorted);
            assert_eq!(turned, sorted, "column {c}");
        }
    }

    #[test]
    fn options_sort_by_names_a_column_and_reverse_order_turns_it() {
        let mut v = view();
        assert!(v.sort_by_title("Name"));
        assert_eq!(v.sort(), (0, false));
        assert!(v.sort_by_title("Size"));
        assert_eq!(v.sort(), (1, true));
        assert!(!v.sort_by_title("Items"));
        assert!(v.sort_reverse());
        assert_eq!(v.sort(), (1, false));
        // a column hidden from the header is no column to sort by
        let k = v.grid.table.index_of(C_MODIFIED).unwrap();
        v.grid.table.set_shown(k, false);
        assert!(!v.sort_by_title("Modified"));
    }

    #[test]
    fn rows_are_picked_with_a_click_ctrl_shift_and_the_keys() {
        let mut v = view();
        let (left, _) = panes(AREA);
        let g = geo(left);
        v.grid.layout(&g);
        let at = |k: usize| (g.rows.x + 100.0, g.rows.y + ROW_H * k as f32 + ROW_H / 2.0);
        let (x, y) = at(1);
        v.press(AREA, x, y, Button::Left, 1, Mods::default());
        assert_eq!(v.picks.selected(), Some(6));
        let (x, y) = at(3);
        v.press(AREA, x, y, Button::Left, 1, Mods { ctrl: true, ..Mods::default() });
        assert_eq!(v.picks.marked().iter().copied().collect::<Vec<_>>(), [2, 6]);
        let (x, y) = at(4);
        v.press(AREA, x, y, Button::Left, 1, Mods { shift: true, ..Mods::default() });
        assert_eq!(v.picks.marked().iter().copied().collect::<Vec<_>>(), [2, 8]);
        assert!(v.footer_left().starts_with("2 picked"), "{}", v.footer_left());
        key(&mut v, KeyName::Escape, Mods::default());
        assert!(v.picks.marked().is_empty());
        key(&mut v, KeyName::Home, Mods::default());
        key(&mut v, KeyName::Down, Mods { shift: true, ..Mods::default() });
        key(&mut v, KeyName::Down, Mods { shift: true, ..Mods::default() });
        assert_eq!(v.picks.marked().iter().copied().collect::<Vec<_>>(), [4, 6, 7]);
        assert_eq!(v.targets(), [4, 6, 7]);
        key(&mut v, KeyName::Char('a'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(v.picks.marked().len(), 5);
        // the picks stay with their files when the order changes
        v.sort_by_column(0);
        assert_eq!(v.picks.marked().len(), 5);
        key(&mut v, KeyName::Char('w'), Mods::default());
        assert_eq!(v.picks.selected(), Some(7));
    }

    #[test]
    fn the_chooser_hides_a_column_and_the_choice_comes_back_from_the_saved_line() {
        let mut v = view();
        let k = |v: &FileView, id| v.grid.table.index_of(id).unwrap();
        assert!(!v.grid.table.can_hide(k(&v, C_NAME)));
        assert!(v.grid.table.set_shown(k(&v, C_ALLOC), false));
        assert!(v.grid.table.move_before(k(&v, C_FOLDER), Some(k(&v, C_SIZE))));
        v.sort_by_column(3);
        let line = v.grid.setting();
        let mut s = Settings::default();
        s.set(COLUMNS_KEY, &line);
        let again = FileView::new(&s);
        assert!(!again.grid.table.is_shown(k(&again, C_ALLOC)));
        assert_eq!(again.grid.table.shown().collect::<Vec<_>>(), v.grid.table.shown().collect::<Vec<_>>());
        assert_eq!(again.sort(), (3, true));
        assert_eq!(again.grid.setting(), line);
    }

    #[test]
    fn a_menu_of_columns_opens_on_a_secondary_press_in_the_header_and_a_choice_is_saved() {
        let mut v = view();
        let (left, _) = panes(AREA);
        let g = geo(left);
        v.grid.layout(&g);
        v.press(AREA, g.header.x + 500.0, g.header.cy(), Button::Right, 1, Mods::default());
        assert!(v.grid.col_menu.is_some());
        v.grid.cancel();
        let ev = mdshared_ui::host::Event::Key(KeyPress { name: Some(KeyName::Escape), mods: Mods::default(), text: None, repeat: false });
        assert!(v.grid.menu_event(&ev, (0.0, 0.0)).is_some());
        assert!(v.grid.col_menu.is_none());
        assert!(v.grid.menu_event(&ev, (0.0, 0.0)).is_none());
    }

    #[test]
    fn a_list_of_twenty_thousand_files_draws_the_rows_on_screen_only() {
        let mut items = vec![("d", 0usize, 0u64, true)];
        for i in 0..20_000u64 {
            items.push(("file.dat", 1, i % 997, false));
        }
        let mut v = FileView::new(&Settings::default());
        v.set_scan(Some(Arc::new(Scan::from_tree(tree_of(&items)))));
        assert_eq!(v.files().len(), 20_000);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(1200, 400);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        v.draw(&mut p, &Skin::new(false, false, false), AREA, (false, false));
    }
}
