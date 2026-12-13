//! Tree View on the toolkit: the toolkit's `outline` keeps which folders are open and hands the
//! rows, the toolkit's `table` gives the header (sorting, widths, the column chooser), and the
//! rows are drawn here over Sprawl's own scan model, with the File Types pane beside them.
//!
//! The model is plain state ([`TreeView`]); [`TreeView::draw`] paints it into a rectangle and
//! the host's events reach it through [`TreeView::press`], [`TreeView::key`] and the others,
//! each answering with a [`Reaction`]. Nothing here knows the window host.
//!
//! The 1.2 million items stay in the scan. The outline holds only the folders that were opened
//! and their children: a folder is given its children (in the order of the sorted column, by
//! `tables_logic::cmp_children`, the WinUI front end's own) when it first opens. `draw` makes
//! the cells of the rows on screen only.
//!
//! Deliberately not here: rename in place, delete, move and every other change to a file, and
//! the row menu itself (the host opens it where [`Reaction::row_menu`] says).
//! Delete, Shift+Delete and the row menu's commands are the host's (`deleting`, `row_action`).
//! 1.0.16 renamed only Search's results (F2, back in 2.1), never a Tree View row.
//! TODO(port): the Owner column's data (`State::owner_of` in the WinUI front end's `advisor.rs`,
//! which needs the Advisor's analysis: until a host gives [`TreeView::owner`] the column is empty).

use crate::theme_style::DrawTheme;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use mdshared_ui::gfx::{mix, Face, Painter, Rect};
use mdshared_ui::glyph;
use mdshared_ui::host::{Button, KeyPress};
use mdshared_ui::keys::{KeyName, Mods};
use mdshared_ui::outline::{Node, Outline};
use mdshared_ui::table::{self, Align, Column, Sort, Table};
use sprawl_core::ROOT;
use sprawl_shell::format::thousands;
use sprawl_shell::settings::Settings;
use sprawl_shell::tables_logic::{self as logic, DEFAULT_SORTS, TREE};
use sprawl_shell::tables_rows_logic as rows_logic;

use crate::listing::{self, size, draw_card, draw_row_bg, geo, icon, panes, pct_cell, row_inks, vk, Grid, Headed, Hot, Picks, Reaction, RowNodes, Scan, Skin, Top, Types};

/// The settings key of the tree's columns: widths, sort, order and the hidden ones, as the
/// toolkit's table writes them. A key of this front end's own, so the WinUI front end's
/// settings are left as they are.
pub const COLUMNS_KEY: &str = "nextTreeColumns";

// the column ids are the places in `TREE`, which the shared sorting goes by
const C_NAME: u32 = 0;
const C_PERCENT: u32 = 1;
const C_SIZE: u32 = 2;
const C_ALLOC: u32 = 3;
const C_ITEMS: u32 = 4;
const C_FILES: u32 = 5;
const C_OWNER: u32 = 6;

/// Which pane has the keyboard.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    Tree,
    Types,
}

/// The app that owns a node, for the Owner column: its name, and whether it only continues
/// from the parent's (drawn dimmer).
pub type OwnerOf = Box<dyn Fn(usize) -> Option<(String, bool)>>;

fn tree_table() -> Table {
    let mut t = Table::new(vec![
        Column::new(C_NAME, "Folder", 360.0).min(180.0).flex(1.0),
        Column::new(C_PERCENT, "% of Parent", 118.0).min(100.0).align(Align::Center),
        Column::new(C_SIZE, "Size", 92.0).min(72.0).align(Align::Right),
        Column::new(C_ALLOC, "Allocated", 92.0).min(72.0).align(Align::Right),
        Column::new(C_ITEMS, "Items", 84.0).min(60.0).align(Align::Right),
        Column::new(C_FILES, "Files", 84.0).min(60.0).align(Align::Right),
        Column::new(C_OWNER, "Owner", 150.0).min(100.0).unsortable(),
    ])
    .with_pinned(&[C_NAME]);
    // The mockup's Tree View shows four columns; the others come from the header's menu.
    for id in [C_ITEMS, C_FILES, C_OWNER] {
        if let Some(k) = t.index_of(id) {
            t.set_shown(k, false);
        }
    }
    t.set_sort(Some(Sort { column: DEFAULT_SORTS.tree.0 as u32, descending: DEFAULT_SORTS.tree.1 }));
    t
}

/// The outline's rows as nodes of the scan.
struct OutlineRows<'a>(&'a Outline<usize>);

impl RowNodes for OutlineRows<'_> {
    fn count(&self) -> usize {
        self.0.visible().len()
    }

    fn node(&self, row: usize) -> usize {
        self.0.visible()[row].id
    }

    fn row_of(&self, node: usize) -> Option<usize> {
        self.0.index_of(&node)
    }
}

pub struct TreeView {
    pub grid: Grid,
    pub types: Types,
    pub focus: Focus,
    pub picks: Picks,
    /// The Owner column's data, once the Advisor has it.
    pub owner: Option<OwnerOf>,
    scan: Option<Arc<Scan>>,
    outline: Outline<usize>,
    /// The folders given their children.
    loaded: HashSet<usize>,
    sort: (usize, bool),
    /// The rows Select Parent left, so Reselect Child can go back down (`child_stack`).
    child_stack: Vec<usize>,
}

impl TreeView {
    /// A view with no scan; `settings` gives the columns the user left.
    pub fn new(settings: &Settings) -> TreeView {
        let mut v = TreeView { grid: Grid::new(tree_table(), COLUMNS_KEY), types: Types::new(None), focus: Focus::Tree, picks: Picks::default(), owner: None, scan: None, outline: Outline::new(), loaded: HashSet::new(), sort: DEFAULT_SORTS.tree, child_stack: Vec::new() };
        v.apply_settings(settings);
        v
    }

    /// The settings file was read: the columns the user left are taken from it.
    pub fn apply_settings(&mut self, settings: &Settings) {
        if let Some(saved) = settings.get(COLUMNS_KEY) {
            self.grid.table.apply_setting(saved);
            self.sort = self.grid.table.sort().map_or(DEFAULT_SORTS.tree, |s| (s.column as usize, s.descending));
            if self.sort.0 >= TREE.len() {
                self.sort = DEFAULT_SORTS.tree;
            }
            self.resort();
        }
    }

    /// Shows a scan: the root open, selected, and nothing else.
    pub fn set_scan(&mut self, scan: Option<Arc<Scan>>) {
        self.types.set_scan(scan.as_deref());
        self.scan = scan;
        self.outline.clear();
        self.loaded.clear();
        self.child_stack.clear();
        self.picks = Picks::default();
        self.grid.reset_for_scan();
        if self.scan.is_some() {
            self.outline.set_children(None, [Node::branch(ROOT)]);
            self.outline.expand(&ROOT);
            self.fill();
            self.picks.select(Some(ROOT));
        }
    }

    pub fn scan(&self) -> Option<&Arc<Scan>> {
        self.scan.as_ref()
    }

    /// How the children are ordered now: the column and whether it runs biggest first.
    #[cfg(test)]
    pub fn sort(&self) -> (usize, bool) {
        self.sort
    }

    /// How many rows are on screen.
    pub fn row_count(&self) -> usize {
        self.outline.visible().len()
    }

    /// The rows on screen, top to bottom: node and depth.
    pub fn rows(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.outline.visible().iter().map(|r| (r.id, r.depth))
    }

    pub(crate) fn expanded_folders(&self) -> Vec<usize> {
        self.loaded.iter().copied().filter(|n| self.outline.is_expanded(n)).collect()
    }

    pub(crate) fn reopen_folders(&mut self, nodes: Vec<usize>) {
        let Some(scan) = &self.scan else { return };
        let open: HashSet<_> = nodes.into_iter().collect();
        let mut loaded = HashSet::from([ROOT]);
        for &node in &open {
            let mut ancestor = Some(node);
            while let Some(n) = ancestor.filter(|&n| loaded.insert(n)) {
                ancestor = scan.tree.nodes[n].parent;
            }
        }
        self.rebuild(&open, &loaded, true);
    }

    #[cfg(test)]
    pub fn is_open(&self, node: usize) -> bool {
        self.outline.is_expanded(&node)
    }

    // ------------------------------------------------------------------ the rows

    /// How the outline takes node `c`: a folder with children opens, anything else is a leaf.
    fn node_of(&self, c: usize) -> Node<usize> {
        match &self.scan {
            Some(scan) if scan.tree.nodes[c].is_dir && !scan.tree.nodes[c].children.is_empty() => Node::branch(c),
            _ => Node::leaf(c),
        }
    }

    /// The children of `n` as the outline takes them, in the order of the sort.
    fn kids(&self, n: usize) -> Vec<Node<usize>> {
        let Some(scan) = &self.scan else { return Vec::new() };
        let t = &scan.tree;
        let mut kids = t.nodes[n].children.clone();
        kids.sort_by(|&a, &b| logic::cmp_children(t, &scan.alloc, self.sort, a, b));
        kids.into_iter().map(|c| self.node_of(c)).collect()
    }

    /// Gives every open folder that waits for its children the children it was opened for. (One
    /// folder at a time: each hand-over makes the outline's rows again, which is what a single
    /// click can afford; the jobs that touch many folders use [`rebuild`](Self::rebuild).)
    fn fill(&mut self) {
        loop {
            let wanted = self.outline.wanted();
            if wanted.is_empty() {
                break;
            }
            for id in wanted {
                let kids = self.kids(id);
                self.outline.set_children(Some(&id), kids);
                self.loaded.insert(id);
            }
        }
        self.picks.touch();
    }

    /// The outline made again in one pass, for a job that changes many folders (the toolkit's
    /// outline flattens every row again after each change it is told of, so a change per folder
    /// costs the rows on screen each time and Expand All on a big scan was quadratic).
    ///
    /// Every folder of `loaded` is given its children while only the root is a row (so each hand-over
    /// flattens one row), then the folders of `open` are opened from the deepest up (a folder
    /// opened under a closed one is kept for later and costs nothing), the root last: the rows
    /// are flattened once, at the end. A folder keeps the order its children were in unless
    /// `reorder` says they are sorted again.
    fn rebuild(&mut self, open: &HashSet<usize>, loaded: &HashSet<usize>, reorder: bool) {
        if self.scan.is_none() {
            return;
        }
        let old = std::mem::take(&mut self.outline);
        let mut o: Outline<usize> = Outline::new();
        o.set_children(None, [Node::branch(ROOT)]);
        let mut order = Vec::new();
        let mut stack = vec![ROOT];
        while let Some(id) = stack.pop() {
            if !loaded.contains(&id) {
                continue;
            }
            let kids = if !reorder && self.loaded.contains(&id) { old.children(Some(&id)).iter().map(|&c| self.node_of(c)).collect() } else { self.kids(id) };
            stack.extend(kids.iter().rev().map(|k| *k.id()));
            o.set_children(Some(&id), kids);
            order.push(id);
        }
        for id in order.iter().rev() {
            if open.contains(id) {
                o.expand(id);
            }
        }
        self.outline = o;
        self.loaded = order.into_iter().collect();
        self.fill();
    }

    /// The sort changed: every folder that has its children is given them again, in the new
    /// order.
    fn resort(&mut self) {
        if self.loaded.is_empty() {
            return;
        }
        let open: HashSet<usize> = self.outline.expanded().into_iter().collect();
        let loaded = self.loaded.clone();
        self.rebuild(&open, &loaded, true);
    }

    /// Sorts by column `c` as a click on its title does (`next_sort`): another column starts
    /// biggest first (A to Z for a name), the same one turns round. False for a column that
    /// has no order.
    pub fn sort_by_column(&mut self, c: usize) -> bool {
        let Some(col) = TREE.get(c) else { return false };
        if col.key() == logic::Key::None {
            return false;
        }
        self.set_sort(logic::next_sort(c, col.key(), self.sort));
        true
    }

    /// Sorts as `sort` says: the column and whether it runs biggest (or Z to A) first.
    pub fn set_sort(&mut self, sort: (usize, bool)) {
        self.sort = sort;
        self.grid.table.set_sort(Some(Sort { column: sort.0 as u32, descending: sort.1 }));
        self.resort();
    }

    /// Opens or closes folder `n`.
    pub fn toggle(&mut self, n: usize) {
        if self.outline.toggle(&n) {
            self.fill();
        }
    }

    /// Options > Sort by: the column named `title`, as a click on it would. False when this
    /// table has none shown by that name.
    pub fn sort_by_title(&mut self, title: &str) -> bool {
        // a column the chooser has hidden is no column to sort by (it has no width)
        let hidden = (0..TREE.len()).filter(|&i| !self.grid.table.index_of(i as u32).is_some_and(|k| self.grid.table.is_shown(k))).fold(0u8, |bits, i| bits | 1 << i);
        let cols = logic::shown_cols(TREE, hidden);
        match logic::sort_col_for(&cols, title) {
            Some(c) => self.sort_by_column(c),
            None => false,
        }
    }

    /// Options > Sort by, Reverse Order.
    pub fn sort_reverse(&mut self) -> bool {
        self.sort_by_column(self.sort.0)
    }

    /// The row the keyboard is on, if the scan has one.
    pub fn selected(&self) -> Option<usize> {
        self.picks.selected()
    }

    /// Opens every folder above `n`, makes `n` the only pick and scrolls to it (`reveal`).
    fn reveal_node(&mut self, area: Rect, n: usize) {
        let Some(scan) = self.scan.clone() else { return };
        let mut above = Vec::new();
        let mut p = scan.tree.nodes[n].parent;
        while let Some(i) = p {
            above.push(i);
            p = scan.tree.nodes[i].parent;
        }
        for id in above.into_iter().rev() {
            // a folder that is open already costs nothing (each change flattens the rows)
            if !self.outline.is_expanded(&id) {
                self.outline.expand(&id);
                self.fill();
            }
        }
        self.picks.pick_only(n);
        self.reveal(area);
    }

    /// File > Select Parent (F6): the folder above the keyboard's row, which is remembered.
    /// False when the row is the root or there is none.
    pub fn select_parent(&mut self, area: Rect) -> bool {
        let Some(scan) = self.scan.clone() else { return false };
        let Some(s) = self.picks.selected() else { return false };
        let Some(parent) = scan.tree.nodes[s].parent else { return false };
        self.child_stack.push(s);
        self.reveal_node(area, parent);
        true
    }

    /// File > Reselect Child (Shift+F6): back down to the row Select Parent left last.
    pub fn reselect_child(&mut self, area: Rect) -> bool {
        let Some(scan) = self.scan.clone() else { return false };
        match self.child_stack.pop().filter(|&c| c < scan.tree.nodes.len()) {
            Some(c) => {
                self.reveal_node(area, c);
                true
            }
            None => false,
        }
    }

    /// Opens `n` and everything under it (the row menu's Expand All, the number pad's `*`):
    /// every folder below is given its children and opened, and the rows are flattened once.
    pub fn expand_all(&mut self, n: usize) {
        let Some(scan) = self.scan.clone() else { return };
        let t = &scan.tree;
        let mut open: HashSet<usize> = self.outline.expanded().into_iter().collect();
        let mut loaded = self.loaded.clone();
        let mut folders = Vec::new();
        let mut stack = vec![n];
        while let Some(x) = stack.pop() {
            if t.nodes[x].is_dir && !t.nodes[x].children.is_empty() {
                folders.push(x);
                stack.extend(t.nodes[x].children.iter().copied());
            }
        }
        // nothing to open: the rows are as they were
        if folders.iter().all(|f| open.contains(f) && loaded.contains(f)) {
            return;
        }
        for f in folders {
            open.insert(f);
            loaded.insert(f);
        }
        self.rebuild(&open, &loaded, false);
    }

    /// Opens every folder down to `depth` levels under the root (a picture's run uses it).
    pub fn open_to(&mut self, depth: usize) {
        for _ in 0..depth {
            let open: Vec<usize> = self.outline.visible().iter().filter(|r| r.has_children && !r.expanded && r.depth < depth).map(|r| r.id).collect();
            for id in open {
                self.outline.expand(&id);
            }
            self.fill();
        }
    }

    /// A click on row `k` as the pointer makes it, with Ctrl and Shift as held.
    pub fn click_row(&mut self, k: usize, ctrl: bool, shift: bool) {
        if k < self.outline.visible().len() {
            self.picks.click(&OutlineRows(&self.outline), k, ctrl, shift);
        }
    }

    /// F4: every folder closed but the root, which is open (`{ROOT}` in the WinUI front end), and
    /// the picks left are the rows still on screen.
    pub fn collapse_all(&mut self) {
        if self.scan.is_some() {
            // a new outline over the root's children alone: closing folder by folder would
            // flatten the rows after each one
            self.outline = Outline::new();
            self.loaded.clear();
            self.outline.set_children(None, [Node::branch(ROOT)]);
            self.outline.expand(&ROOT);
            self.fill();
        }
        let shown: HashSet<usize> = self.outline.visible().iter().map(|r| r.id).collect();
        self.picks.retain_marks(|n| shown.contains(n));
        if self.picks.selected().is_some_and(|s| !shown.contains(&s)) {
            // the keyboard's row was folded away: it goes to the first mark still on screen, so
            // a single-item command (Copy Path, Command Prompt Here) acts on a row that is
            // picked, never on an unpicked root beside picks; with none left, to the root
            let first_mark = self.outline.visible().iter().map(|r| r.id).find(|n| self.picks.marked().contains(n));
            self.picks.select(Some(first_mark.unwrap_or(ROOT)));
        }
    }

    /// The keyboard's row, or the first.
    fn key_row(&self) -> usize {
        self.picks.selected().and_then(|n| self.outline.index_of(&n)).unwrap_or(0)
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

    /// What a delete acts on: the top-most picked nodes, or the keyboard's row.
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

    /// Every row picked, nested ones and the root included.
    #[allow(dead_code)]
    pub fn picked(&self) -> Vec<usize> {
        self.picks.picked(&OutlineRows(&self.outline))
    }

    /// The top-most picked rows and their size (worked out once for the picks as they are).
    pub fn top(&self) -> Rc<Top> {
        match &self.scan {
            Some(scan) => self.picks.top(&scan.tree),
            None => Rc::new(Top { nodes: Vec::new(), size: 0 }),
        }
    }

    /// What a Delete takes here (1.0.16's `delete` in Tree View, through sprawl-shell's
    /// `manual_delete::tree_pick`): several marked, or one marked with the keyboard elsewhere,
    /// are the marks (and the keyboard's row when it is one of them and on screen), top-most;
    /// else the keyboard's row, never the root.
    pub fn delete_rows(&self) -> Option<(Arc<sprawl_core::Tree>, crate::tabs::DeleteRows)> {
        use crate::tabs::DeleteRows;
        use sprawl_shell::manual_delete::{tree_pick, TreePick};
        let t = &self.scan.as_ref()?.tree;
        let marked = self.picks.marked();
        let rows = match tree_pick(marked, self.picks.selected()) {
            TreePick::Nothing => DeleteRows::Nothing,
            TreePick::One(n) if n < t.nodes.len() => DeleteRows::One(n),
            TreePick::One(_) => DeleteRows::Nothing,
            TreePick::Many => {
                let mut all = marked.clone();
                all.extend(sprawl_shell::search_logic::picked_selected(marked, self.picks.selected_listed(&OutlineRows(&self.outline))));
                DeleteRows::Many(listing::topmost(t, &all, None).nodes)
            }
        };
        Some((t.clone(), rows))
    }

    /// Makes `n` the only pick with its folders above open, as Select Parent leaves a row (a
    /// command from another tab acts on the row the user had there).
    pub fn carry(&mut self, area: Rect, n: usize) -> bool {
        if self.scan.as_ref().is_none_or(|s| n >= s.tree.nodes.len()) {
            return false;
        }
        self.reveal_node(area, n);
        true
    }

    // ------------------------------------------------------------------ drawing

    /// The name the row shows: the scan's own folder first, with the long path after it.
    fn label(&self, n: usize) -> String {
        let Some(scan) = &self.scan else { return String::new() };
        let t = &scan.tree;
        if n == ROOT {
            return rows_logic::root_label(t.root_path.display().to_string());
        }
        if t.nodes[n].is_compressed() { format!("{} \u{b7} compressed", t.nodes[n].name) } else { t.nodes[n].name.clone() }
    }

    /// Draws the view in `area`: the tree on the left, the file types on the right. `bars` says
    /// which of the two scroll bars the pointer is on, to light it. Only the rows on screen are worked on.
    pub fn draw(&mut self, p: &mut Painter, skin: &Skin, area: Rect, bars: (bool, bool)) {
        let (left, right) = panes(area);
        let g = geo(left);
        self.grid.layout(&g);
        draw_card(p, skin, left);
        self.grid.draw_header(p, skin, &g);
        let count = self.outline.visible().len();
        let rows = self.grid.rows(g.rows, count);
        let clip = p.clip(g.rows);
        match self.scan.clone() {
            Some(scan) => {
                let col = |id: u32| self.grid.table.index_of(id).filter(|&k| self.grid.table.is_shown(k));
                let cols = (col(C_NAME), col(C_PERCENT), col(C_SIZE), col(C_ALLOC), col(C_ITEMS), col(C_FILES), col(C_OWNER));
                for i in rows.visible() {
                    let r = rows.rect(g.rows, i);
                    let row = &self.outline.visible()[i];
                    let picked = self.picks.is_picked(row.id);
                    let hovered = self.grid.hot == Some(Hot::Row(i));
                    draw_row_bg(p, skin, r, i, mdshared_ui::anim::Id::new(("Tree row", &scan.tree.root_path, row.id)),
                        picked, hovered, hovered && self.grid.pressed_row == Some(row.id));
                    self.draw_row(p, skin, &scan, r, i, picked, cols);
                }
            }
            None => self.grid.draw_note(p, skin, g.rows),
        }
        p.restore(clip);
        self.grid.draw_bar(p, skin, &g, count, bars.0);
        self.types.draw(p, skin, self.scan.as_deref(), right, bars.1);
    }

    /// The open menu of columns, over everything the host drew, in its window `w` by `h`.
    pub fn draw_menu(&mut self, p: &mut Painter, skin: &Skin, w: f32, h: f32) {
        self.grid.draw_menu(p, skin, w, h);
    }

    #[allow(clippy::too_many_arguments, clippy::type_complexity)] // one row's drawing: what it is drawn from and where its columns are
    fn draw_row(&self, p: &mut Painter, skin: &Skin, scan: &Scan, r: Rect, i: usize, picked: bool, cols: (Option<usize>, Option<usize>, Option<usize>, Option<usize>, Option<usize>, Option<usize>, Option<usize>)) {
        let (pal, ink) = (skin.pal, skin.ink);
        let row = &self.outline.visible()[i];
        let (n, d) = (row.id, row.depth);
        let t = &scan.tree;
        let node = &t.nodes[n];
        let (text, quiet, faint) = row_inks(skin, picked);
        let hidden = n != ROOT && (node.is_hidden() || node.is_system());
        let (c_name, c_pct, c_size, c_alloc, c_items, c_files, c_owner) = cols;
        if let Some(c) = c_name {
            let cell = self.grid.table.cell(r, c);
            let old = p.clip(cell);
            let x0 = cell.x + 8.0 + d as f32 * 16.0;
            let cy = cell.cy();
            if row.has_children {
                let chevron = if row.expanded { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT };
                if skin.icon_face {
                    p.system_icon(chevron, 12.0, Rect::new(x0, r.y, 12.0, r.h), faint);
                } else {
                    glyph::draw_disclosure(p, x0 + 6.0, cy, 12.0, if row.expanded { 1.0 } else { 0.0 }, faint);
                }
            }
            let ((code, stock), colour) = if n == ROOT {
                (icon::ROOT, pal.accent)
            } else if node.is_dir {
                (icon::FOLDER, pal.folder)
            } else {
                (icon::FILE, scan.colour_of(&node.extension()))
            };
            let colour = if hidden { mix(ink.card, colour, 0.55) } else { colour };
            skin.icon(p, code, stock, 14.0, Rect::new(x0 + 18.0, r.y, 16.0, r.h), colour);
            let label = self.label(n);
            let tx = x0 + 40.0;
            let fg = if hidden { faint } else if skin.high_contrast { text } else { ink.text0 };
            p.theme_text(Face::Ui, 12.0, tx, cy, &label, fg, (cell.right() - tx - table::CELL_PAD).max(0.0));
            p.restore(old);
        }
        if let Some(c) = c_pct {
            pct_cell(p, skin, self.grid.table.cell(r, c), t.percent_of_parent(n), text);
        }
        if let Some(c) = c_size {
            table::draw_cell_text(p, self.grid.table.cell(r, c), Align::Right, &size(node.size), text);
        }
        if let Some(c) = c_alloc {
            table::draw_cell_text(p, self.grid.table.cell(r, c), Align::Right, &size(scan.alloc[n]), text);
        }
        if node.is_dir {
            if let Some(c) = c_items {
                table::draw_cell_text(p, self.grid.table.cell(r, c), Align::Right, &thousands(node.items()), text);
            }
            if let Some(c) = c_files {
                table::draw_cell_text(p, self.grid.table.cell(r, c), Align::Right, &thousands(node.files), text);
            }
        }
        if let (Some(c), Some(owner)) = (c_owner, &self.owner) {
            if let Some((name, inherited)) = owner(n) {
                let cell = self.grid.table.cell(r, c);
                let old = p.clip(cell);
                p.theme_text(Face::Ui, 12.0, cell.x + 12.0, cell.cy(), &name, if inherited { faint } else { quiet }, (cell.w - 12.0 - 6.0).max(0.0));
                p.restore(old);
            }
        }
    }

    // ------------------------------------------------------------------ events

    fn rows_geo(&self, area: Rect) -> (Rect, Rect, listing::Geo) {
        let (left, right) = panes(area);
        (left, right, geo(left))
    }

    /// The pointer moved to `(x, y)`: true when something lit changed.
    pub fn pointer_move(&mut self, area: Rect, x: f32, y: f32) -> bool {
        let (_, right, g) = self.rows_geo(area);
        let count = self.outline.visible().len();
        let a = self.grid.moved(&g, count, x, y);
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
        let (_, right, g) = self.rows_geo(area);
        let count = self.outline.visible().len();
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
        let rows = self.grid.rows(g.rows, count);
        let Some(k) = rows.row_at(g.rows, x, y) else { return Reaction::default() };
        self.focus = Focus::Tree;
        let (n, d) = (self.outline.visible()[k].id, self.outline.visible()[k].depth);
        if button == Button::Right {
            self.picks.menu_on(n);
            return Reaction { redraw: true, row_menu: Some((x, y)), ..Reaction::default() };
        }
        self.grid.pressed_row = Some(n);
        let on_chevron = self.grid.table.index_of(C_NAME).map(|c| self.grid.table.cell(rows.rect(g.rows, k), c)).is_some_and(|cell| self.outline.visible()[k].has_children && x < cell.x + 8.0 + d as f32 * 16.0 + 20.0);
        let double = clicks >= 2;
        // Ctrl adds or takes away a row, Shift picks the run from the keyboard's row; neither on
        // a double click or the chevron
        let (ctrl, shift) = if double || on_chevron { (false, false) } else { (mods.ctrl, mods.shift) };
        self.picks.click(&OutlineRows(&self.outline), k, ctrl, shift);
        if !ctrl && !shift && (double || on_chevron) {
            self.toggle(n);
        }
        Reaction::redraw()
    }

    /// A release at `(x, y)`: a click on a title sorts, a drag of an edge or a title is saved.
    pub fn release(&mut self, area: Rect, x: f32, y: f32, button: Button) -> Reaction {
        if button != Button::Left {
            return Reaction::default();
        }
        let (_, right, g) = self.rows_geo(area);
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
        let (_, right, g) = self.rows_geo(area);
        let count = self.outline.visible().len();
        if right.contains(x, y) {
            return self.types.wheel(right, dy);
        }
        self.grid.wheel(&g, count, dy)
    }

    /// Lets go of any press held (the window lost the keyboard).
    pub fn cancel(&mut self) {
        self.grid.cancel();
        self.types.cancel();
    }

    /// Scrolls the keyboard's row into view.
    fn reveal(&mut self, area: Rect) {
        let (_, _, g) = self.rows_geo(area);
        let rows = self.grid.rows(g.rows, self.outline.visible().len());
        if let Some(i) = self.picks.selected().and_then(|n| self.outline.index_of(&n)) {
            self.grid.scroll = rows.reveal(i);
        }
    }

    /// Moves the keyboard to row `to`, with the picks as a move leaves them.
    fn go(&mut self, area: Rect, from: usize, to: usize, shift: bool, keeps: bool) {
        self.picks.step(&OutlineRows(&self.outline), from, to, shift, keeps);
        self.reveal(area);
    }

    /// The menu key or Shift+F10: the row menu at the keyboard's row.
    pub fn menu_key(&mut self, area: Rect) -> Reaction {
        // with no row of the keyboard's on screen the first row is the one (`row_menu_by_key`)
        let Some(n) = self.picks.selected().filter(|n| self.outline.index_of(n).is_some()).or_else(|| self.outline.visible().first().map(|r| r.id)) else { return Reaction::default() };
        self.picks.menu_on(n);
        self.reveal(area);
        let (_, _, g) = self.rows_geo(area);
        let rows = self.grid.rows(g.rows, self.outline.visible().len());
        let r = rows.rect(g.rows, self.key_row());
        Reaction { redraw: true, row_menu: Some((r.x + 40.0, r.bottom())), ..Reaction::default() }
    }

    /// A key (`table_key` of the WinUI front end for Tree View): the arrows, page keys, Home and
    /// End move, with Shift they pick the run; Right opens, Left closes or goes to the folder
    /// above, Enter opens or closes; `*` opens everything under the row; Esc drops the picks,
    /// Ctrl+A picks every row on screen; letters go to the next name that starts with them.
    pub fn key(&mut self, area: Rect, k: &KeyPress) -> Reaction {
        let Some(name) = &k.name else { return Reaction::default() };
        if self.focus == Focus::Types {
            let (_, right, _) = self.rows_geo(area);
            return if self.types.key(right, name) { Reaction::redraw() } else { Reaction::default() };
        }
        let Some(scan) = self.scan.clone() else { return Reaction::default() };
        use crate::table_keys::Action;
        let action = crate::table_keys::key(name, k.mods);
        let shift = matches!(action, Some(Action::Extend(_) | Action::ExtendFold));
        let count = self.outline.visible().len();
        let last = count.saturating_sub(1);
        let at = self.key_row();
        match action {
            _ if *name == KeyName::F(4) => {
                self.collapse_all();
                return Reaction::redraw();
            }
            Some(Action::ExpandBranch) => {
                if let Some(n) = self.picks.selected() {
                    self.expand_all(n);
                    return Reaction::redraw();
                }
                return Reaction::default();
            }
            Some(Action::Escape) if !self.picks.marked().is_empty() => {
                self.picks.drop_marks();
                return Reaction::redraw();
            }
            Some(Action::SelectAll) => {
                self.picks.select_all(&OutlineRows(&self.outline));
                return Reaction::redraw();
            }
            Some(Action::Move(_) | Action::Extend(_) | Action::Fold | Action::ExtendFold | Action::Enter | Action::Find) => {}
            _ => return Reaction::default(),
        }
        let Some(code) = vk(name) else { return Reaction::default() };
        if count == 0 {
            return Reaction::default();
        }
        let node = self.outline.visible()[at].id;
        let n = &scan.tree.nodes[node];
        let open = self.outline.is_expanded(&node);
        let page = rows_logic::PAGE_ROWS;
        let moving = matches!(code, 33..=40);
        // Left and Right keep the picks only where the keyboard stays on its row
        let keeps = rows_logic::tree_arrow_keeps_picks(code, n.is_dir, open, n.parent.is_some());
        let mut to = at;
        match code {
            38 => to = at.saturating_sub(1),
            40 => to = (at + 1).min(last),
            33 => to = at.saturating_sub(page),
            34 => to = (at + page).min(last),
            36 => to = 0,
            35 => to = last,
            // Right opens a closed folder, or goes to its first row; Left closes an open one, or
            // goes to the folder above
            39 | 37 | 13 => match code {
                39 if n.is_dir && !n.children.is_empty() && !open => self.toggle(node),
                39 if n.is_dir && open => to = (at + 1).min(last),
                37 if open => self.toggle(node),
                37 => {
                    if let Some(parent) = n.parent {
                        // Shift: the row left and the folder above both join the picks (the folder
                        // covers the row, which a delete counts once); without it the picks went
                        // above (`shift_left_picks`)
                        if shift {
                            if let Some(left) = self.picks.selected_listed(&OutlineRows(&self.outline)) {
                                self.picks.mark(left);
                            }
                            self.picks.mark(parent);
                        } else {
                            self.picks.clear_marks();
                        }
                        self.picks.select(Some(parent));
                        self.reveal(area);
                        return Reaction::redraw();
                    }
                }
                13 => self.toggle(node),
                _ => return Reaction::default(),
            },
            // type to find: letters and digits typed within a second jump to the next row whose
            // name starts with them
            48..=57 | 65..=90 => {
                let typed = rows_logic::typed_prefix(code);
                let t = &scan.tree;
                let hit = rows_logic::type_find(at, count, &typed, |i| t.nodes[self.outline.visible()[i].id].name.to_lowercase());
                match hit {
                    Some(i) => {
                        if !rows_logic::type_find_keeps_picks(at, i) {
                            self.picks.clear_marks();
                        }
                        self.go(area, at, i, false, true);
                        return Reaction::redraw();
                    }
                    None => return Reaction::default(),
                }
            }
            _ => return Reaction::default(),
        }
        if moving {
            self.go(area, at, to, shift, keeps);
        } else {
            self.reveal(area);
        }
        Reaction::redraw()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::tests::tree_of;
    use crate::listing::ROW_H;
    use mdshared_ui::host::KeyPress;

    const AREA: Rect = Rect { x: 0.0, y: 0.0, w: 1200.0, h: 400.0 };

    /// 1 docs/ (2 a.txt 10, 3 sub/ (4 big.bin 500)), 5 media/ (6 v.mp4 300, 7 w.mp4 100), 8 c.txt 5.
    fn view() -> TreeView {
        let t = tree_of(&[("docs", 0, 0, true), ("a.txt", 1, 10, false), ("sub", 1, 0, true), ("big.bin", 3, 500, false), ("media", 0, 0, true), ("v.mp4", 5, 300, false), ("w.mp4", 5, 100, false), ("c.txt", 0, 5, false)]);
        let mut v = TreeView::new(&Settings::default());
        v.set_scan(Some(Arc::new(Scan::from_tree(t))));
        v
    }

    fn names(v: &TreeView) -> Vec<String> {
        let t = &v.scan().unwrap().tree;
        v.rows().map(|(n, d)| format!("{}{}", " ".repeat(d), t.nodes[n].name)).collect()
    }

    fn key(v: &mut TreeView, name: KeyName) {
        v.key(AREA, &KeyPress { name: Some(name), mods: Mods::default(), text: None, repeat: false });
    }

    fn key_with(v: &mut TreeView, name: KeyName, mods: Mods) {
        v.key(AREA, &KeyPress { name: Some(name), mods, text: None, repeat: false });
    }

    #[test]
    fn it_opens_on_the_root_with_its_children_biggest_first() {
        let v = view();
        // docs 510, media 400, c.txt 5
        assert_eq!(names(&v), ["fixture", " docs", " media", " c.txt"]);
        assert_eq!(v.picks.selected(), Some(ROOT));
        assert_eq!(v.sort(), (2, true));
    }

    #[test]
    fn f4_moves_a_folded_keyboard_row_to_a_mark_still_on_screen_never_to_an_unpicked_root() {
        let mut v = view();
        v.expand_all(ROOT);
        let row = |v: &TreeView, n: usize| v.rows().position(|(r, _)| r == n).unwrap();
        // media and c.txt marked, then the keyboard on big.bin inside docs/sub, marked too
        v.click_row(row(&v, 5), false, false);
        v.click_row(row(&v, 8), true, false);
        v.click_row(row(&v, 4), true, false);
        assert_eq!(v.picks.selected(), Some(4));
        v.collapse_all();
        // big.bin is folded away: the keyboard goes to media, the first mark on screen
        assert_eq!(v.picks.marked().iter().copied().collect::<Vec<_>>(), [5, 8]);
        assert_eq!(v.primary(), Some(5), "a picked row, not the root");
        // with no mark left on screen, the root
        let mut v = view();
        v.expand_all(ROOT);
        v.click_row(row(&v, 4), false, false);
        v.collapse_all();
        assert_eq!((v.primary(), v.picks.marked().len()), (Some(ROOT), 0));
    }

    #[test]
    fn folders_open_and_close_and_only_the_open_ones_are_rows() {
        let mut v = view();
        v.toggle(1);
        assert_eq!(names(&v), ["fixture", " docs", "  sub", "  a.txt", " media", " c.txt"]);
        v.toggle(3);
        assert_eq!(names(&v)[3], "   big.bin");
        v.toggle(1);
        assert_eq!(names(&v), ["fixture", " docs", " media", " c.txt"]);
        // a file does not open
        v.toggle(8);
        assert_eq!(v.rows().count(), 4);
        // what was open under it is open again
        v.toggle(1);
        assert_eq!(v.rows().count(), 7);
        v.collapse_all();
        assert_eq!(v.rows().count(), 4);
        v.expand_all(ROOT);
        assert_eq!(v.rows().count(), 9);
    }

    #[test]
    fn sorting_orders_the_children_of_every_open_folder_the_way_the_winui_header_does() {
        let mut v = view();
        v.expand_all(ROOT);
        assert_eq!(names(&v)[1..4], [" docs", "  sub", "   big.bin"]);
        // the same column again turns it round
        assert!(v.sort_by_column(2));
        assert_eq!(v.sort(), (2, false));
        assert_eq!(names(&v), ["fixture", " c.txt", " media", "  w.mp4", "  v.mp4", " docs", "  a.txt", "  sub", "   big.bin"]);
        // the name column starts A to Z, and the table's header says so
        assert!(v.sort_by_column(0));
        assert_eq!(v.sort(), (0, false));
        assert_eq!(names(&v), ["fixture", " c.txt", " docs", "  a.txt", "  sub", "   big.bin", " media", "  v.mp4", "  w.mp4"]);
        assert_eq!(v.grid.table.sort(), Some(Sort { column: 0, descending: false }));
        // a column with no order does nothing
        assert!(!v.sort_by_column(6));
        // Items counts files and folders below
        assert!(v.sort_by_column(4));
        assert_eq!(v.sort(), (4, true));
        assert_eq!(names(&v)[1], " docs");
        // folders closed in the meantime come back in the new order
        v.toggle(5);
        v.set_sort((2, true));
        v.toggle(5);
        assert_eq!(names(&v)[names(&v).iter().position(|n| n == " media").unwrap() + 1], "  v.mp4");
    }

    #[test]
    fn a_click_picks_and_ctrl_and_shift_pick_several_rows_and_the_footer_counts_them_once() {
        let mut v = view();
        v.expand_all(ROOT);
        let (left, _) = panes(AREA);
        let g = geo(left);
        let at = |k: usize| (g.rows.x + 200.0, g.rows.y + ROW_H * k as f32 + ROW_H / 2.0);
        let (x, y) = at(1);
        v.grid.layout(&g);
        v.press(AREA, x, y, Button::Left, 1, Mods::default());
        assert_eq!(v.picks.selected(), Some(1));
        // Ctrl+click on media (row 5) joins it
        let (x, y) = at(5);
        v.press(AREA, x, y, Button::Left, 1, Mods { ctrl: true, ..Mods::default() });
        assert_eq!(v.picks.marked().iter().copied().collect::<Vec<_>>(), [1, 5]);
        // Shift+click on row 8 picks the run from the keyboard's row (media) down
        let (x, y) = at(8);
        v.press(AREA, x, y, Button::Left, 1, Mods { shift: true, ..Mods::default() });
        assert_eq!(v.picks.marked().iter().copied().collect::<Vec<_>>(), [5, 6, 7, 8]);
        assert!(v.footer_left().starts_with("2 picked"), "{}", v.footer_left());
        // Esc drops the picks
        key(&mut v, KeyName::Escape);
        assert!(v.picks.marked().is_empty());
        // Ctrl+A picks every row on screen
        key_with(&mut v, KeyName::Char('a'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(v.picks.marked().len(), 9);
        assert_eq!(v.targets(), [1, 5, 8]);
    }

    #[test]
    fn the_chevron_and_a_double_click_open_a_folder_and_pick_it_alone() {
        let mut v = view();
        let (left, _) = panes(AREA);
        let g = geo(left);
        v.grid.layout(&g);
        let y = g.rows.y + ROW_H * 1.0 + ROW_H / 2.0;
        // row 1 (docs) is at depth 1: its chevron is at 8 + 16 .. 8 + 16 + 12
        v.press(AREA, g.rows.x + 8.0 + 16.0 + 5.0, y, Button::Left, 1, Mods { ctrl: true, ..Mods::default() });
        assert!(v.is_open(1), "Ctrl on the chevron opens it and picks nothing else");
        assert!(v.picks.marked().is_empty());
        v.press(AREA, g.rows.x + 300.0, y, Button::Left, 2, Mods::default());
        assert!(!v.is_open(1));
        assert_eq!(v.picks.selected(), Some(1));
    }

    #[test]
    fn the_keys_move_open_and_close_as_the_winui_tree_view_does() {
        let mut v = view();
        key(&mut v, KeyName::Down);
        assert_eq!(v.picks.selected(), Some(1));
        key(&mut v, KeyName::Right);
        assert!(v.is_open(1));
        key(&mut v, KeyName::Right);
        assert_eq!(v.picks.selected(), Some(3), "Right on an open folder goes into it");
        key(&mut v, KeyName::Left);
        assert_eq!(v.picks.selected(), Some(1), "Left on a closed one goes up");
        key(&mut v, KeyName::Left);
        assert!(!v.is_open(1));
        key(&mut v, KeyName::Enter);
        assert!(v.is_open(1));
        // Shift+Down picks the run
        key_with(&mut v, KeyName::Down, Mods { shift: true, ..Mods::default() });
        key_with(&mut v, KeyName::Down, Mods { shift: true, ..Mods::default() });
        assert_eq!(v.picks.marked().iter().copied().collect::<Vec<_>>(), [1, 2, 3]);
        key(&mut v, KeyName::Up);
        assert!(v.picks.marked().is_empty());
        key(&mut v, KeyName::End);
        assert_eq!(v.picks.selected(), Some(8));
        key(&mut v, KeyName::Home);
        assert_eq!(v.picks.selected(), Some(ROOT));
        // typing finds the next name that starts with it
        key(&mut v, KeyName::Char('m'));
        assert_eq!(v.picks.selected(), Some(5));
        // * opens everything under the row, F4 closes it all
        key(&mut v, KeyName::Home);
        key(&mut v, KeyName::Char('*'));
        assert_eq!(v.rows().count(), 9);
        key(&mut v, KeyName::F(4));
        assert_eq!(v.rows().count(), 4);
    }

    #[test]
    fn the_columns_chooser_hides_and_brings_back_columns_and_the_line_is_kept() {
        let mut v = view();
        let k = |v: &TreeView, id| v.grid.table.index_of(id).unwrap();
        assert!(!v.grid.table.is_shown(k(&v, C_ITEMS)), "the mockup's four columns");
        assert!(v.grid.table.set_shown(k(&v, C_ITEMS), true));
        assert!(v.grid.table.set_shown(k(&v, C_ALLOC), false));
        assert!(!v.grid.table.can_hide(k(&v, C_NAME)));
        v.sort_by_column(2);
        let line = v.grid.setting();
        let mut s = Settings::default();
        s.set(COLUMNS_KEY, &line);
        let again = TreeView::new(&s);
        assert!(again.grid.table.is_shown(k(&again, C_ITEMS)) && !again.grid.table.is_shown(k(&again, C_ALLOC)));
        assert_eq!(again.sort(), v.sort());
        assert_eq!(again.grid.setting(), line);
    }

    #[test]
    fn drawing_a_big_tree_works_on_the_rows_on_screen_only() {
        // 60,000 files in 300 folders: the outline holds the open folders only
        let mut items = vec![];
        for f in 0..300usize {
            items.push(("dir", 0usize, 0u64, true));
            for _ in 0..200 {
                items.push(("f.dat", 1 + f * 201, 10, false));
            }
        }
        let mut v = TreeView::new(&Settings::default());
        v.set_scan(Some(Arc::new(Scan::from_tree(tree_of(&items)))));
        assert_eq!(v.rows().count(), 301, "the root and its folders: no file is a row yet");
        v.toggle(1);
        assert_eq!(v.rows().count(), 501);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(1200, 400);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        v.draw(&mut p, &Skin::new(true, false, false), AREA, (false, false));
    }
}
