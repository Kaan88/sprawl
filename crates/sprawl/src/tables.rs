//! The folder tree, the file list and the file-type table. Columns sort when their header is
//! clicked, only the rows on screen (plus some either side) exist as XAML, rows have a
//! right-click menu, and the tree can be driven from the keyboard.

use sprawl_core::{Tree, ROOT};
use windows_core::Interface;

use crate::bindings::Microsoft::UI::Xaml::Controls::{Border, ScrollViewer};
use crate::bindings::Microsoft::UI::Xaml::{FocusState, FrameworkElement, UIElement, Visibility};
use crate::bindings::Windows::Foundation::Point;
use crate::format::{file_type, fmt_time, thousands};
use crate::tables_logic::{col_at, ext_cols_of, ext_mode_for, ext_sort_for, folder_chars, next_sort, reverse_file_list, sort_children, sort_col_for, sort_ext_rows, sort_file_list, DEFAULT_SORTS, FILES, TREE, TREE_NARROW};
use crate::tables_rows_logic::{self, ctrl_click_selected, shell_allowed, tree_arrow_keeps_picks, type_find_keeps_picks, ExtKey, FOLDER_CHARS_TOLERANCE, PAGE_ROWS};
pub(crate) use crate::tables_logic::{cmp_names, filter_step, folder_chars_in, shown_cols, sort_nodes, Col, FilterStep, Key, Ranks, Sorts, Which, FILES_LIKE};
pub(crate) use crate::tables_rows_logic::Rows;
use crate::state::{find, load, row_height, text, State, View};
use crate::{paint, ui};

/// Sort order and what part of each table currently exists.
pub(crate) struct Tables {
    compact_tree: bool,
    /// The File Types pane's columns for its width ([`ext_mode_for`]).
    ext_mode: u8,
    /// About how many characters the Folder column of File view and Search holds (0: not
    /// measured yet); longer paths are shortened in the middle to it.
    pub(crate) folder_chars: usize,
    /// (column, descending)
    pub(crate) tree_sort: (usize, bool),
    pub(crate) files_sort: (usize, bool),
    pub(crate) ext_sort: (usize, bool),
    /// The tall content of each table's scroll (Tree, Files, Search, file types): each view has
    /// its own, so going back to a tab shows its rows as they were, not loaded again.
    bodies: [Option<Border>; 4],
    main_span: (usize, usize, usize),
    ext_span: (usize, usize, usize),
    /// The rows' XAML as last loaded (main table, file types): the same text is not loaded
    /// again, so rows that didn't change aren't replaced (other drives' results arrive every
    /// half second; replacing the rows lost a double-click and the scroll's smoothness).
    drawn: [String; 4],
    /// The rows on screen (as `bodies`): a new set of rows changes only the rows that differ
    /// (a selection, a folder opened, a sort), so the others aren't laid out again.
    slots: [crate::reconcile::Slot; 4],
    /// The headers' XAML as last loaded: loaded again only when it changed.
    heads: [String; 2],
}

impl Default for Tables {
    fn default() -> Self {
        Tables {
            compact_tree: false,
            ext_mode: 0,
            folder_chars: 0,
            tree_sort: DEFAULT_SORTS.tree,
            files_sort: DEFAULT_SORTS.files,
            ext_sort: DEFAULT_SORTS.exts,
            bodies: Default::default(),
            main_span: (0, 0, usize::MAX),
            ext_span: (0, 0, usize::MAX),
            drawn: Default::default(),
            slots: Default::default(),
            heads: Default::default(),
        }
    }
}

impl Tables {
    /// The page was made again (the theme changed): what was drawn is drawn again, into new
    /// hosts. The sorts and the measured widths stay.
    pub(crate) fn restyle(&mut self) {
        *self = Tables { compact_tree: self.compact_tree, ext_mode: self.ext_mode, folder_chars: self.folder_chars, tree_sort: self.tree_sort, files_sort: self.files_sort, ext_sort: self.ext_sort, ..Default::default() };
    }
}

pub(crate) fn col_defs(cols: &[Col]) -> String {
    let mut s = String::from("<Grid.ColumnDefinitions>");
    for c in cols {
        if c.width < 0.0 {
            s += &format!(r##"<ColumnDefinition Width="{}*"/>"##, -c.width);
        } else {
            s += &format!(r##"<ColumnDefinition Width="{}"/>"##, c.width);
        }
    }
    s + "</Grid.ColumnDefinitions>"
}

fn header(cols: &[Col], sort: (usize, bool)) -> String {
    let mut s = format!(r##"<Grid {} Height="30" Background="{{$shade}}">{}"##, ui::NS, col_defs(cols));
    for (i, c) in cols.iter().enumerate() {
        if c.width == 0.0 { continue; }
        let align = if c.right { "Right" } else { "Left" };
        let arrow = if i == sort.0 { if sort.1 { "&#xE70D;" } else { "&#xE70E;" } } else { "" };
        let colour = if i == sort.0 { crate::tokens::refer("rest") } else { crate::tokens::refer("text2") };
        s += &format!(
            r##"<StackPanel Grid.Column="{i}" Orientation="Horizontal" Spacing="5" HorizontalAlignment="{align}" Margin="10,0,10,0"><TextBlock Text="{}" FontSize="{{$fs12}}" FontWeight="SemiBold" Foreground="{colour}" VerticalAlignment="Center"/><FontIcon Glyph="{arrow}" FontSize="{{$fs12}}" Foreground="{{$accenttext}}" VerticalAlignment="Center"/></StackPanel>"##,
            ui::esc(c.title)
        );
    }
    s + r##"<Border Grid.ColumnSpan="9" Height="1" VerticalAlignment="Bottom" Background="{$pressed}"/></Grid>"##
}

pub(crate) fn cell(col: usize, s: &str) -> String {
    format!(r##"<TextBlock Grid.Column="{col}" Text="{}" {} FontSize="{{$fs12}}" HorizontalAlignment="Right" VerticalAlignment="Center" Margin="0,0,10,0"/>"##, ui::esc(s), crate::look::NUM)
}

/// A percentage bar: the track, then the share in the accent, washed so the figure on it reads
/// whichever accent the look uses. The look's `bars` option decides whether the fill is one
/// colour, a gradient to a lighter accent, or a 4 px line along the bottom.
/// The selected row's accent line (the Selection option's Accent bar and Both): 3 px, rounded,
/// at the row's left edge. Every row has one, shown or collapsed, so a row picked or unpicked is
/// changed in place (an element that came or went would load the row again: see reconcile.rs).
/// Nothing at all when the option is the tint alone.
pub(crate) fn row_bar(selected: bool) -> String {
    if !crate::tokens::current().selection.bar() {
        return String::new();
    }
    let shown = if selected { "Visible" } else { "Collapsed" };
    format!(r##"<Border Width="3" Margin="1,4,0,4" HorizontalAlignment="Left" CornerRadius="{{$rc2}}" Background="{{$accent}}" Visibility="{shown}" IsHitTestVisible="False"/>"##)
}

pub(crate) fn pct_bar(col: usize, pct: f64) -> String {
    let w = pct.clamp(0.0, 100.0);
    let num = crate::look::NUM;
    let fill = crate::look::accent().fill;
    let bars = crate::tokens::current().bars;
    // the lit top edge of the fill (the Soft finish)
    let lit = crate::look::top_light("hlbar", &crate::tokens::rc(3.0), true);
    let (track, fill_border) = match bars {
        crate::tokens::Bars::Thin => (
            r##"<Border CornerRadius="{$rc3}" Background="{$line1}" VerticalAlignment="Bottom" Height="4"/>"##.to_string(),
            format!(r##"<Border CornerRadius="{{$rc3}}" HorizontalAlignment="Left" Width="{w:.1}" Background="{fill}" Opacity="0.45" VerticalAlignment="Bottom" Height="4"/>"##),
        ),
        crate::tokens::Bars::Gradient => (
            r##"<Border CornerRadius="{$rc3}" Background="{$line1}"/>"##.to_string(),
            format!(
                r##"<Border CornerRadius="{{$rc3}}" HorizontalAlignment="Left" Width="{w:.1}" Opacity="0.45"><Border.Background>{}</Border.Background>{lit}</Border>"##,
                crate::look::accent_gradient()
            ),
        ),
        crate::tokens::Bars::Solid => (
            r##"<Border CornerRadius="{$rc3}" Background="{$line1}"/>"##.to_string(),
            format!(r##"<Border CornerRadius="{{$rc3}}" HorizontalAlignment="Left" Width="{w:.1}" Background="{fill}" Opacity="0.45">{lit}</Border>"##),
        ),
    };
    format!(
        r##"<Grid Grid.Column="{col}" Margin="6,4,6,4">{track}{fill_border}<TextBlock Text="{pct:.1} %" {num} FontSize="{{$fs12}}" Foreground="{{$text1}}" HorizontalAlignment="Right" VerticalAlignment="Center" Margin="0,0,6,0"/></Grid>"##
    )
}

impl State {
    // ------------------------------------------------------------ sorting

    /// dev: the middle of the main table's column `k` at this width (the benchmark's sort step).
    pub(crate) fn main_col_middle(&self, k: usize, width: f64) -> f64 {
        crate::tables_logic::main_col_middle(&self.main_cols().0, k, width)
    }

    fn main_cols(&self) -> (std::borrow::Cow<'static, [Col]>, (usize, bool)) {
        use std::borrow::Cow;
        if self.view == View::Files {
            (Cow::Borrowed(FILES), self.tables.files_sort)
        } else if self.view == View::Search {
            (self.search_cols(), self.search.sort)
        } else {
            (Cow::Borrowed(if self.tables.compact_tree { TREE_NARROW } else { TREE }), self.tables.tree_sort)
        }
    }

    /// Order every folder's children by the tree view's sort column.
    pub(crate) fn sort_tree(&mut self) {
        self.order_gen += 1;
        let sort = self.tables.tree_sort;
        let Some(t) = self.tree.as_mut().map(std::sync::Arc::make_mut) else { return };
        sort_children(t, &self.alloc, sort);
    }

    /// Make the name and folder places for the tree on screen on a worker, unless the ones
    /// held fit it already (a filter cleared: the full tree's are kept with it).
    pub(crate) fn ranks_start(&mut self) {
        crate::tables_logic::ranks_start(&self.tree, &self.ranks, self.tree_set, &mut self.ranks_job);
    }
    /// Each frame: places made on the worker are kept if they are for the tree still shown.
    /// With `wait`, a File View click waits for them (no longer than making them here).
    pub(crate) fn ranks_poll(&mut self, wait: bool) {
        crate::tables_logic::ranks_poll(&self.tree, &mut self.ranks, self.tree_set, &mut self.ranks_job, wait);
    }

    pub(crate) fn sort_files(&mut self) {
        self.ranks_poll(true);
        let Some(t) = &self.tree else { return };
        // a rescan added nodes since: made again here, once, not the slow sort every click
        if !self.ranks.fits(t) {
            let t0 = std::time::Instant::now();
            self.ranks = std::sync::Arc::new(Ranks::of(t));
            crate::state::timing("name and folder places made again", t0);
        }
        let t0 = std::time::Instant::now();
        sort_file_list(t, &self.alloc, &self.ranks, self.tables.files_sort, &mut self.files);
        crate::state::timing(&format!("File View sort ({} files)", self.files.len()), t0);
    }

    pub(crate) fn sort_exts(&mut self) {
        sort_ext_rows(&mut self.exts, self.tables.ext_sort);
    }

    /// A click on a table header at `x` (header coordinates).
    pub(crate) fn header_clicked(&mut self, which: Which, x: f64, width: f64) {
        let t0 = std::time::Instant::now();
        self.header_clicked_inner(which, x, width);
        crate::state::timing("header click (sort)", t0);
    }

    fn header_clicked_inner(&mut self, which: Which, x: f64, width: f64) {
        let cols: std::borrow::Cow<[Col]> = match which {
            Which::Exts => std::borrow::Cow::Borrowed(ext_cols_of(self.tables.ext_mode)),
            Which::Main => self.main_cols().0,
        };
        let Some(c) = col_at(&cols, width, x) else { return };
        self.sort_by_col(which, &cols, c);
    }

    /// Options > Sort by (the keyboard's way to sort, Astra R03): the main table of the tab on
    /// screen by the column named `title`, as a click on its header would; the same column
    /// again turns the order around. False when the tab has no such column shown.
    pub(crate) fn sort_by_title(&mut self, title: &str) -> bool {
        if !matches!(self.view, View::Tree | View::Files | View::Search) {
            return false;
        }
        let cols = self.main_cols().0;
        match sort_col_for(&cols, title) {
            Some(c) => {
                self.sort_by_col(Which::Main, &cols, c);
                true
            }
            None => false,
        }
    }

    /// The main table's sort turned around, on the column it is sorted by.
    pub(crate) fn sort_reverse(&mut self) -> bool {
        if !matches!(self.view, View::Tree | View::Files | View::Search) {
            return false;
        }
        let (cols, (c, _)) = self.main_cols();
        if c >= cols.len() {
            return false;
        }
        self.sort_by_col(Which::Main, &cols, c);
        true
    }

    fn sort_by_col(&mut self, which: Which, cols: &[Col], c: usize) {
        if cols[c].key() == Key::None {
            return;
        }
        let flip = |s: &mut (usize, bool)| *s = next_sort(c, cols[c].key(), *s);
        match which {
            Which::Exts => {
                flip(&mut self.tables.ext_sort);
                self.sort_exts();
                self.refresh_exts();
            }
            Which::Main if self.view == View::Files => {
                let before = self.tables.files_sort;
                flip(&mut self.tables.files_sort);
                // the same column again: the list turned around, exactly as sorting it would
                // (a few ms, where sorting millions of files takes about a tenth of a second)
                let turned = before.0 == self.tables.files_sort.0 && before.1 != self.tables.files_sort.1 && self.tree.as_ref().is_some_and(|t| reverse_file_list(t, &self.alloc, &self.ranks, before.0, &mut self.files));
                if !turned {
                    self.sort_files();
                }
                self.refresh_rows();
            }
            Which::Main if self.view == View::Search => {
                flip(&mut self.search.sort);
                self.search_sort();
                self.refresh_rows();
            }
            Which::Main => {
                // only the open folders are put in the new order, as they are shown
                // (visible_rows); the tree itself is left as it is
                flip(&mut self.tables.tree_sort);
                self.order_gen += 1;
                self.refresh_rows();
            }
        }
    }

    // ------------------------------------------------------------ rows

    pub(crate) fn visible_rows(&self) -> Vec<(usize, usize)> {
        let t = self.tree.as_ref().unwrap();
        let sort = self.tables.tree_sort;
        let key = (std::sync::Arc::as_ptr(t) as usize, self.tree_set, sort, self.order_gen);
        crate::tables_logic::visible_rows(t, &self.alloc, &self.expanded, key, &mut self.kid_order.borrow_mut())
    }

    /// Rebuild the main table (tree or file list) after the data, selection or view changed.
    pub(crate) fn refresh_rows(&mut self) {
        if self.tree.is_none() && self.view != View::Search {
            return;
        }
        let t0 = std::time::Instant::now();
        self.search_cols_load();
        self.rows = match self.view {
            View::Files => self.files.iter().map(|&f| (f, 0)).collect(),
            View::Search => self.search_rows(),
            _ => self.visible_rows(),
        };
        let (cols, sort) = self.main_cols();
        let head = header(&cols, sort);
        if head != self.tables.heads[0] {
            if let (Ok(h), Ok(el)) = (find::<Border>(&self.root, "TreeHeader"), load::<UIElement>(&head)) {
                let _ = h.SetChild(&el);
                self.tables.heads[0] = head;
            }
        }
        let total = self.tree.as_ref().map_or(0, |t| t.nodes[ROOT].size);
        let items = self.tree.as_ref().map_or(0, |t| t.nodes[ROOT].items());
        if self.view == View::Search {
            let more = self.search.more.items_searched();
            text(&self.root, "FootRight", &tables_rows_logic::search_rows_note(self.rows.len(), items, more));
            crate::welcome::tree_hint_shown(self, false);
        } else {
            text(&self.root, "FootRight", &tables_rows_logic::scan_rows_note(items, self.size(total)));
        }
        self.tables.main_span = (0, 0, usize::MAX);
        crate::state::timing("refresh_rows: rows and header", t0);
        self.fill(Which::Main);
        crate::state::timing(&format!("refresh_rows ({} rows)", self.rows.len()), t0);
    }

    pub(crate) fn refresh_exts(&mut self) {
        let head = header(ext_cols_of(self.tables.ext_mode), self.tables.ext_sort);
        if head != self.tables.heads[1] {
            if let (Ok(h), Ok(el)) = (find::<Border>(&self.root, "ExtHeader"), load::<UIElement>(&head)) {
                let _ = h.SetChild(&el);
                self.tables.heads[1] = head;
            }
        }
        self.tables.ext_span = (0, 0, usize::MAX);
        self.fill(Which::Exts);
    }

    /// Make sure the rows on screen exist (called after scrolling and resizing too).
    pub(crate) fn fill(&mut self, which: Which) {
        let (scroll, count) = match which {
            Which::Main => ("TreeScroll", if self.tree.is_some() || self.view == View::Search { self.rows.len() } else { 0 }),
            Which::Exts => ("ExtScroll", self.exts.len()),
        };
        let Ok(sv) = find::<ScrollViewer>(&self.root, scroll) else { return };
        if which == Which::Exts {
            let mode = ext_mode_for(sv.ViewportWidth().unwrap_or(0.0));
            if mode != self.tables.ext_mode {
                self.tables.ext_mode = mode;
                // a sort on a column left out goes to Size (review: the list stayed sorted by a
                // column no longer on screen)
                let sort = ext_sort_for(mode, self.tables.ext_sort);
                if sort != self.tables.ext_sort {
                    self.tables.ext_sort = sort;
                    self.sort_exts();
                }
                self.refresh_exts();
                return;
            }
        }
        if which == Which::Main && !matches!(self.view, View::Files | View::Search) {
            let width = sv.ViewportWidth().unwrap_or(0.0);
            let compact = tables_rows_logic::compact_tree(width);
            if compact != self.tables.compact_tree {
                self.tables.compact_tree = compact;
                self.refresh_rows();
                return;
            }
        }
        if which == Which::Main && matches!(self.view, View::Files | View::Search) {
            let w = sv.ViewportWidth().unwrap_or(0.0);
            let chars = if self.view == View::Search { folder_chars_in(w, &self.search_cols()) } else { folder_chars(w) };
            if chars.abs_diff(self.tables.folder_chars) > FOLDER_CHARS_TOLERANCE {
                self.tables.folder_chars = chars;
                self.refresh_rows();
                return;
            }
        }
        let off = sv.VerticalOffset().unwrap_or(0.0);
        let vh = sv.ViewportHeight().unwrap_or(0.0);
        let vh = tables_rows_logic::viewport_height(vh);
        let g = Rows { count, off, vh, row_height };
        let (first, last) = g.visible_span();
        let span = if which == Which::Main { self.tables.main_span } else { self.tables.ext_span };
        if span.2 == count && span.0 <= first && last <= span.1 {
            // a long list's rows move with the scroll (see Rows): the loaded ones are moved
            if g.scaled() {
                let ix = self.body_ix(which);
                if let Some(fe) = self.tables.bodies[ix].as_ref().and_then(|b| b.Child().ok()).and_then(|c| c.cast::<FrameworkElement>().ok()) {
                    let _ = fe.SetMargin(crate::bindings::Microsoft::UI::Xaml::Thickness { Left: 0.0, Top: g.y_of(span.0), Right: 0.0, Bottom: 0.0 });
                    // the screen no longer shows the string's place: the next rows load whole
                    self.tables.slots[ix].forget();
                }
            }
            return;
        }
        let (a, b) = g.overscan(first, last);

        // The tall, empty content that gives the scroll bar its range; rows sit inside it.
        let slot = self.body_ix(which);
        if self.tables.bodies[slot].is_none() {
            self.tables.bodies[slot] = load::<Border>(&format!(r##"<Border {} VerticalAlignment="Top" Background="Transparent"/>"##, ui::NS)).ok();
        }
        let Some(body) = self.tables.bodies[slot].clone() else { return };
        // this view's rows in the scroll (another tab's stay as they are, for coming back)
        let shown = sv.Content().ok().and_then(|c| c.cast::<Border>().ok()).is_some_and(|c| c == body);
        if !shown {
            if let Ok(u) = body.cast::<UIElement>() {
                let _ = sv.SetContent(&u);
            }
        }
        if let Ok(fe) = body.cast::<FrameworkElement>() {
            let _ = fe.SetHeight(g.body());
        }
        let mut xaml = format!(r##"<StackPanel {} VerticalAlignment="Top" Margin="0,{},0,0">"##, ui::NS, g.y_of(a));
        for k in a..b {
            xaml += &match which {
                Which::Main if self.view == View::Files => self.file_row(k),
                Which::Main if self.view == View::Search => self.search_row(k),
                Which::Main => self.tree_row(k),
                Which::Exts => self.ext_row(k),
            };
        }
        xaml += "</StackPanel>";
        let span = (a, b, count);
        if self.tables.drawn[slot] == xaml && body.Child().is_ok() {
            if which == Which::Main {
                self.tables.main_span = span;
            } else {
                self.tables.ext_span = span;
            }
            return;
        }
        let t0 = std::time::Instant::now();
        let shown = self.tables.slots[slot].show(&body, &xaml, true);
        crate::state::timing(&format!("fill: {} {} rows", if shown.as_ref().is_ok_and(|s| s.whole) { "load" } else { "change" }, b - a), t0);
        match shown {
            Ok(_) => {
                self.tables.drawn[slot] = xaml;
            }
            Err(e) => {
                // leave the span stale so the next scroll tries again
                eprintln!("rows: {e:?}");
                return;
            }
        }
        let span = (a, b, count);
        if which == Which::Main {
            self.tables.main_span = span;
        } else {
            self.tables.ext_span = span;
        }
    }

    /// Which of `bodies` (and `slots`, `drawn`) a table shows now.
    fn body_ix(&self, which: Which) -> usize {
        match which {
            Which::Exts => 3,
            Which::Main => match self.view {
                View::Files => 1,
                View::Search => 2,
                _ => 0,
            },
        }
    }

    fn tree_row(&self, k: usize) -> String {
        let t = self.tree.as_ref().unwrap();
        let (n, d) = self.rows[k];
        let node = &t.nodes[n];
        let sel = Some(n) == crate::search::picked_selected(&self.marked, self.selected) || self.marked.contains(&n);
        let (bg, sel_bar) = (self.row_bg(k, sel), row_bar(sel));
        let pct = t.percent_of_parent(n);
        let has_kids = node.is_dir && !node.children.is_empty();
        let chevron = if !has_kids { "" } else if self.expanded.contains(&n) { "&#xE70D;" } else { "&#xE76C;" };
        let (glyph, gc) = if n == ROOT {
            ("&#xEDA2;", crate::tokens::refer("link"))
        } else if node.is_dir {
            ("&#xE8B7;", crate::tokens::refer("folder"))
        } else {
            ("&#xE7C3;", self.ext_colour_hex(&node.extension()))
        };
        let items = if node.is_dir { thousands(node.items()) } else { String::new() };
        let files = if node.is_dir { thousands(node.files) } else { String::new() };
        let hidden = n != ROOT && (node.is_hidden() || node.is_system());
        let fg = if hidden { crate::tokens::refer("faint") } else { crate::tokens::refer("text0") };
        let label = |n: usize| {
            let l = self.label(n);
            // the scanned folder's own name first: its long path is cut from the end
            if n != ROOT {
                return l;
            }
            tables_rows_logic::root_label(l)
        };
        let name = if node.is_compressed() { format!("{} · compressed", label(n)) } else if self.advisor.memory.compressed.iter().any(|c| crate::cleanup::key(std::path::Path::new(&c.path)) == crate::cleanup::key(&t.path_of(n))) { format!("{} · compressed by Sprawl (record)", label(n)) } else { label(n) };
        format!(
            r##"<Grid x:Name="TRow{n}" Height="{height}" Background="{bg}">{cols}{sel_bar}<Grid ColumnSpacing="6" Margin="{indent},0,6,0" ToolTipService.ToolTip="{name}"><Grid.ColumnDefinitions><ColumnDefinition Width="{chevron_width}"/><ColumnDefinition Width="{icon_width}"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions><FontIcon Glyph="{chevron}" FontSize="{{$fs12}}" Width="{chevron_width}" Foreground="{{$text3}}"/><FontIcon Grid.Column="1" Glyph="{glyph}" FontSize="{{$fs14}}" Foreground="{gc}" Opacity="{op}"/><TextBlock Grid.Column="2" Text="{name}" VerticalAlignment="Center" FontSize="{{$fs12}}" Foreground="{fg}" TextTrimming="CharacterEllipsis"/></Grid>{bar}{c2}{c3}{c4}{c5}{c6}</Grid>"##,
            height = row_height(),
            chevron_width = crate::tokens::current().row_glyph_width(12.0),
            icon_width = crate::tokens::current().row_glyph_width(16.0),
            cols = col_defs(&self.main_cols().0),
            indent = 8 + d * 16,
            op = if hidden { "0.55" } else { "1" },
            name = ui::esc(&name),
            bar = pct_bar(1, pct),
            c2 = cell(2, &self.size(node.size)),
            c3 = cell(3, &self.size(self.alloc[n])),
            c4 = if self.tables.compact_tree { String::new() } else { cell(4, &items) },
            c5 = if self.tables.compact_tree { String::new() } else { cell(5, &files) },
            // the app that owns it; dimmed where it just continues from the parent
            c6 = match self.owner_of(n).filter(|_| !self.tables.compact_tree) {
                // an uninstall mark where the app starts, when Sprawl knows where it is uninstalled
                Some((name, inherited, can_uninstall)) => format!(
                    r##"<TextBlock Grid.Column="6" FontSize="{{$fs12}}" Margin="12,0,6,0" VerticalAlignment="Center" TextTrimming="CharacterEllipsis" Foreground="{}">{}<Run Text="{}"/></TextBlock>"##,
                    if inherited { crate::tokens::refer("text3") } else { crate::tokens::refer("text2") },
                    if can_uninstall && !inherited { r##"<Run Text="&#xE74D; " FontFamily="Segoe Fluent Icons,Segoe MDL2 Assets" FontSize="{$fs12}" Foreground="{$text3}"/>"## } else { "" },
                    ui::esc(&name),
                ),
                None => String::new(),
            },
        )
    }

    fn file_row(&self, k: usize) -> String {
        let t = self.tree.as_ref().unwrap();
        let n = self.rows[k].0;
        let node = &t.nodes[n];
        let sel = Some(n) == crate::search::picked_selected(&self.marked, self.selected) || self.marked.contains(&n);
        let (bg, sel_bar) = (self.row_bg(k, sel), row_bar(sel));
        let modified = node.modified.map(fmt_time).unwrap_or_default();
        let folder = node.parent.map(|p| t.path_of(p).display().to_string()).unwrap_or_default();
        format!(
            r##"<Grid x:Name="FRow{n}" Height="{height}" Background="{bg}">{cols}{sel_bar}<Grid Margin="10,0,0,0" ColumnSpacing="8"><Grid.ColumnDefinitions><ColumnDefinition Width="Auto"/><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions><FontIcon Glyph="&#xE7C3;" FontSize="{{$fs13}}" Foreground="{fc}"/><TextBlock Grid.Column="1" Text="{name}" VerticalAlignment="Center" FontSize="{{$fs12}}" TextTrimming="CharacterEllipsis" ToolTipService.ToolTip="{name}"/></Grid>{c1}{c2}{c3}<TextBlock Grid.Column="4" Text="{short}" FontSize="{{$fs12}}" Foreground="{{$text3}}" VerticalAlignment="Center" Margin="10,0" TextTrimming="CharacterEllipsis" ToolTipService.ToolTip="{folder}"/></Grid>"##,
            height = row_height(),
            short = ui::esc(&crate::format::mid_path(&folder, self.tables.folder_chars)),
            cols = col_defs(FILES),
            fc = self.ext_colour_hex(&node.extension()),
            name = ui::esc(&node.name),
            c1 = cell(1, &self.size(node.size)),
            c2 = cell(2, &self.size(self.alloc[n])),
            c3 = cell(3, &modified),
            folder = ui::esc(&folder),
        )
    }

    fn ext_row(&self, k: usize) -> String {
        let e = &self.exts[k];
        let sel = self.ext_selected.as_deref() == Some(e.ext.as_str());
        let (bg, sel_bar) = (self.row_bg(k, sel), row_bar(sel));
        let shown = tables_rows_logic::extension_label(&e.ext);
        let cols = ext_cols_of(self.tables.ext_mode);
        // a column left out has no cell (a width of 0 doesn't stop a cell drawing past it)
        let has = |i: usize| cols[i].width != 0.0;
        format!(
            r##"<Grid Height="{height}" Background="{bg}">{cols}{sel_bar}<Border Width="12" Height="12" CornerRadius="{{$rc3}}" Background="{c}" Margin="8,0,0,0"/><TextBlock Grid.Column="1" Text="{ext}" FontSize="{{$fs12}}" VerticalAlignment="Center" Margin="8,0,0,0" TextTrimming="CharacterEllipsis"/><TextBlock Grid.Column="2" Text="{kind}" FontSize="{{$fs12}}" Foreground="{{$text2}}" VerticalAlignment="Center" Margin="10,0" TextTrimming="CharacterEllipsis"/>{bar}{c4}{c5}{c6}</Grid>"##,
            height = row_height(),
            cols = col_defs(cols),
            c = self.ext_colour_hex(&e.ext),
            ext = ui::esc(&shown),
            kind = if has(2) { ui::esc(&file_type(&e.ext)) } else { String::new() },
            bar = pct_bar(3, e.percent),
            c4 = cell(4, &self.size(e.size)),
            c5 = if has(5) { cell(5, &self.size(e.alloc)) } else { String::new() },
            c6 = cell(6, &thousands(e.files)),
        )
    }

    pub(crate) fn row_bg(&self, k: usize, selected: bool) -> String {
        if selected && crate::tokens::current().selection.fill() {
            crate::tokens::refer("selected")
        } else if k % 2 == 1 {
            crate::tokens::refer("stripe")
        } else {
            "Transparent".to_string()
        }
    }

    pub(crate) fn ext_colour_hex(&self, ext: &str) -> String {
        let (r, g, b) = self.colours.get(ext).map(|&i| paint::colour(i)).unwrap_or(paint::GREY);
        format!("#FF{r:02X}{g:02X}{b:02X}")
    }

    // ------------------------------------------------------------ mouse and keyboard

    /// Where the rows of a table sit now.
    pub(crate) fn rows_now(&self, which: Which) -> Rows {
        let (scroll, count) = match which {
            Which::Main => ("TreeScroll", if self.tree.is_some() || self.view == View::Search { self.rows.len() } else { 0 }),
            Which::Exts => ("ExtScroll", self.exts.len()),
        };
        let (off, vh) = find::<ScrollViewer>(&self.root, scroll).map_or((0.0, 0.0), |sv| (sv.VerticalOffset().unwrap_or(0.0), sv.ViewportHeight().unwrap_or(0.0)));
        Rows { count, off, vh: tables_rows_logic::viewport_height(vh), row_height }
    }

    pub(crate) fn row_tapped(&mut self, x: f64, y: f64, double: bool) {
        let t0 = std::time::Instant::now();
        self.row_tapped_inner(x, y, double);
        crate::state::timing("row tap", t0);
    }

    fn row_tapped_inner(&mut self, x: f64, y: f64, double: bool) {
        let k = self.rows_now(Which::Main).at(y);
        let Some(&(n, d)) = self.rows.get(k) else { return };
        // a click on a row ends the map tile's turn as the menu's target
        self.search.tile = None;
        let double = if self.view == View::Search { self.tap_is_double((n, d), double) } else { double };
        if self.view == View::Search {
            if d > 0 {
                self.more_tapped(k, d - 1, n, double);
                return;
            }
            self.search.more.sel = None;
            self.search.more.picks.clear();
        }
        let on_chevron = self.view == View::Tree && x < (8 + d * 16 + 20) as f64;
        // Ctrl adds or takes away a row, Shift picks the run from the selected row
        let (ctrl, shift) = if double || on_chevron { (false, false) } else { crate::win32::ctrl_shift_down() };
        if shift {
            let from = self.selected.and_then(|s| self.rows.iter().position(|r| r.0 == s && self.scan_row(r))).unwrap_or(k);
            let (a, b) = (from.min(k), from.max(k));
            self.marked = self.rows[a..=b].iter().filter(|r| self.scan_row(r)).map(|r| r.0).collect();
            if self.selected_listed().is_none() {
                self.selected = Some(self.rows[from].0).filter(|_| self.scan_row(&self.rows[from]));
            }
            self.refresh_rows();
            self.show_selection();
            return;
        }
        if ctrl {
            // the first Ctrl+click picks the row the keyboard was on too; later ones only toggle
            if self.marked.is_empty() {
                if let Some(s) = self.selected_listed() {
                    self.marked.insert(s);
                }
            }
            let left_out = self.marked.remove(&n);
            if !left_out {
                self.marked.insert(n);
            }
            // the keyboard never stays on a row that is not picked (the Menu key and Delete
            // would then act on different rows): it moves to a pick left, or to none
            self.selected = ctrl_click_selected(&self.marked, left_out, n);
            self.refresh_rows();
            self.show_selection();
            return;
        }
        if double && self.view == View::Search {
            self.marked.clear();
            self.selected = Some(n);
            self.refresh_rows();
            if let Some(p) = self.tree.as_ref().map(|t| t.path_of(n)) {
                self.search_open(&p);
            }
            return;
        }
        self.marked.clear();
        self.selected = Some(n);
        if self.view == View::Tree && (double || on_chevron) {
            self.toggle(n);
        }
        self.focus_main();
        self.refresh_rows();
        self.show_selection();
    }

    fn toggle(&mut self, n: usize) {
        tables_rows_logic::toggle(self.tree.as_deref(), &mut self.expanded, n);
    }

    pub(crate) fn focus_main(&self) {
        if let Ok(sv) = find::<UIElement>(&self.root, "TreeScroll") {
            let _ = sv.Focus(FocusState::Pointer);
        }
    }

    pub(crate) fn ext_tapped(&mut self, y: f64) {
        let k = self.rows_now(Which::Exts).at(y);
        let Some(e) = self.exts.get(k) else { return };
        self.ext_selected = tables_rows_logic::next_extension(self.ext_selected.as_deref(), &e.ext);
        self.refresh_exts();
        // so the arrow keys work here next
        if let Ok(sv) = find::<UIElement>(&self.root, "ExtScroll") {
            let _ = sv.Focus(FocusState::Pointer);
        }
    }

    /// Arrow keys, Page Up/Down, Home/End and Escape in the types table. True when used.
    pub(crate) fn ext_key(&mut self, key: i32) -> bool {
        if self.exts.is_empty() {
            return false;
        }
        let last = self.exts.len() - 1;
        let k = self.ext_selected.as_ref().and_then(|s| self.exts.iter().position(|e| &e.ext == s));
        let target = match tables_rows_logic::ext_key(key, k, last) {
            ExtKey::Clear => {
                self.ext_selected = None;
                self.refresh_exts();
                return true;
            }
            ExtKey::Select(target) => target,
            ExtKey::Ignore => return false,
        };
        self.ext_selected = Some(self.exts[target].ext.clone());
        self.refresh_exts();
        if let Some(y) = self.rows_now(Which::Exts).off_to_show(target) {
            if let Ok(sv) = find::<ScrollViewer>(&self.root, "ExtScroll") {
                let _ = sv.ChangeView(None, Some(y), None);
            }
        }
        true
    }

    /// The scan's node `n` is about to get the row menu (a right-click on its row or its tile on
    /// the map): the menu's commands act on it, as [`menu_pick`] leaves the picks, and the
    /// Windows menu is on only when it would act on what the others do.
    pub(crate) fn menu_on_node(&mut self, n: usize) {
        let search = self.view == View::Search;
        menu_pick(&mut self.marked, &mut self.search.more.sel, &mut self.search.more.picks, search, n);
        self.search.tile = None;
        self.selected = Some(n);
        self.refresh_rows();
        self.show_selection();
        self.row_menu_state(true);
    }

    /// The row menu's rows as they are for what was right-clicked: a row (or tile) of the scan on
    /// screen (`scan`), or a Search result from another drive or a saved scan. The items that need
    /// the scan are shown, off, saying why; those that go by path stay on, on every pick.
    pub(crate) fn row_menu_state(&mut self, scan: bool) {
        let search = self.view == View::Search;
        use crate::bindings::Microsoft::UI::Xaml::Controls::Control;
        for &(name, on, off) in crate::search::SCAN_ONLY {
            if let Ok(i) = find::<Control>(&self.root, name) {
                let _ = i.SetIsEnabled(crate::search::item_applies(name, scan));
            }
            crate::menu::set_tip(&self.root, name, if scan { on } else { off });
        }
        // overwrite runs on the scan in Tree View and File View, never in Search
        if let Ok(i) = find::<Control>(&self.root, "cOverwrite") {
            let _ = i.SetIsEnabled(!search);
        }
        crate::menu::set_tip(&self.root, "cOverwrite", if search { crate::search::OVERWRITE_ONLY } else { "Write over every file in it once with random data, then delete it" });
        // the tree's own item and the folder a row is in are Search's
        for name in ["cInTree", "cScan"] {
            if let Ok(i) = find::<UIElement>(&self.root, name) {
                let _ = i.SetVisibility(if search { Visibility::Visible } else { Visibility::Collapsed });
            }
        }
        // with several rows picked the Windows menu is off: it would act on one of them only
        if let Ok(i) = find::<Control>(&self.root, "cShell") {
            // ...nor during a clean-up, nor as administrator unless Settings > Scanning allows it
            let admin_ok = !crate::admin::elevated() || self.admin_on(&crate::admin::SHELL_MENU);
            // (on another drive's row: only if that row is what Delete and Open act on too)
            let on_target = scan || self.more_sel_counts();
            let _ = i.SetIsEnabled(on_target && shell_allowed(self.menu_pick_count(scan), self.advisor.cleanup.running().is_some(), admin_ok));
        }
    }

    /// Whether the other-drive row the keyboard is on is one the menu's commands act on (a pick,
    /// or with no picks the row itself).
    fn more_sel_counts(&self) -> bool {
        let m = &self.search.more;
        let Some((k, id)) = m.sel else { return false };
        let Some((ix, i)) = m.item(k, id) else { return false };
        crate::search_delete::counts(m.sel, &m.picks, (k, id), &ix.path_of(i))
    }

    /// How many results the row menu acts on: the scan's picked nodes, or another drive's picks
    /// with the row right-clicked.
    fn menu_pick_count(&self, scan: bool) -> usize {
        if scan {
            return match self.view {
                View::Search => self.scan_targets().len(),
                // as Delete and Overwrite count them there: the map's tile included
                View::Files => self.scan_targets_top().len(),
                _ => self.picked_nodes().len(),
            };
        }
        let m = &self.search.more;
        crate::search_delete::count(&m.picks, m.sel.is_some_and(|(k, id)| m.item(k, id).is_some()))
    }

    /// Right-click on a row: select it and open the row menu at the pointer (`by_key`: the menu
    /// key or Shift+F10, at the row: [`State::row_menu_by_key`]).
    pub(crate) fn row_menu(&mut self, y_content: f64, at: Point, by_key: bool) {
        let k = self.rows_now(Which::Main).at(y_content);
        let Some(&(n, d)) = self.rows.get(k) else { return };
        if self.view == View::Search && d > 0 {
            let Some((ix, i)) = self.search.more.item(d - 1, n) else { return };
            let path = ix.path_of(i);
            // a row among the picks keeps them (the menu acts on them all); another is alone
            crate::search_delete::menu_keeps_picks(&mut self.search.more.picks, &path, by_key);
            self.search.more.sel = Some((d - 1, n));
            // as more_tapped does: a Delete afterwards must not act on a scan row
            self.selected = None;
            self.marked.clear();
            self.refresh_rows();
            self.row_menu_state(false);
            // Shift+right-click: straight to the Windows menu, with one result
            if !by_key && crate::win32::ctrl_shift_down().1 && self.menu_pick_count(false) <= 1 {
                self.shell_menu(path, false);
                return;
            }
            if let Ok(target) = find::<UIElement>(&self.root, "TreeScroll") {
                if !by_key {
                    let _ = target.Focus(FocusState::Pointer);
                }
                crate::menu::show_at("RowMenu", &target, at, by_key);
            }
            return;
        }
        self.menu_on_node(n);
        // Shift+right-click: straight to the Windows menu (Shift+F10 is the keyboard's menu key)
        if !by_key && crate::win32::ctrl_shift_down().1 && self.menu_pick_count(true) <= 1 {
            if let Some(p) = self.selected_path() {
                self.shell_menu(p, true);
                return;
            }
        }
        // the table takes the focus, as a list does under a right-click: it is where the focus
        // goes back to when the menu closes
        if let Ok(target) = find::<UIElement>(&self.root, "TreeScroll") {
            if !by_key {
                let _ = target.Focus(FocusState::Pointer);
            }
            crate::menu::show_at("RowMenu", &target, at, by_key);
        }
    }

    /// The menu key or Shift+F10 on the table: the menu of the keyboard's row, its top left
    /// corner under the row, in from its left edge (where the name starts).
    pub(crate) fn row_menu_by_key(&mut self) {
        if self.rows.is_empty() || (self.tree.is_none() && self.view != View::Search) {
            return;
        }
        let k = self.key_row().min(self.rows.len() - 1);
        let r = self.rows_now(Which::Main);
        // the row in view first, as the arrow keys leave it
        if let Some(off) = r.off_to_show(k) {
            if let Ok(sv) = find::<ScrollViewer>(&self.root, "TreeScroll") {
                let _ = sv.ChangeView(None, Some(off), None);
            }
        }
        let r = Rows { off: r.off_to_show(k).unwrap_or(r.off), ..r };
        let y = r.y_of(k);
        let height = row_height();
        let at = Point { X: 32.0, Y: (y - r.off + height) as f32 };
        self.row_menu(y + height / 2.0, at, true);
    }

    /// Arrow keys and friends in the main table. Returns true when the key was used.
    /// A row of the scan on screen (in Search, a row can be from another drive).
    /// The selected node, but in Search only while it is a row of the list (a node left over
    /// from Tree View or an earlier list is not one, and must not join the picks).
    pub(crate) fn selected_listed(&self) -> Option<usize> {
        let is_file = |s: usize| self.tree.as_ref().is_some_and(|t| t.nodes.get(s).is_some_and(|x| !x.is_dir));
        self.selected.filter(|&s| listed_in(self.view, &self.rows, s, is_file))
    }

    pub(crate) fn scan_row(&self, r: &(usize, usize)) -> bool {
        self.view != View::Search || r.1 == 0
    }

    /// Enter or Down in the search box: keep the row the keyboard is on if it is still listed,
    /// otherwise take the first one. A row from another drive is only looked at (`more.sel`),
    /// never put in `selected`/`marked`, which index the scan's tree.
    pub(crate) fn search_box_down(&mut self) {
        self.search.tile = None;
        let Some(&first) = self.rows.first() else { return };
        let on_listed = match self.search.more.sel.filter(|_| self.view == View::Search) {
            Some((p, n)) => self.rows.iter().any(|r| r.1 == p + 1 && r.0 == n),
            None => self.selected.is_some_and(|s| self.rows.iter().any(|r| r.0 == s && self.scan_row(r))),
        };
        self.prune_marked();
        if !on_listed {
            if self.scan_row(&first) {
                self.search.more.sel = None;
                self.search.more.picks.clear();
                self.selected = Some(first.0);
            } else {
                self.search.more.sel = Some((first.1 - 1, first.0));
                self.search.more.picks.clear();
                self.selected = None;
                self.marked.clear();
            }
        }
        self.refresh_rows();
        self.scroll_to_selected();
        self.show_selection();
        self.focus_main();
    }

    /// The row the keyboard is on.
    fn key_row(&self) -> usize {
        if let Some((p, n)) = self.search.more.sel.filter(|_| self.view == View::Search) {
            if let Some(k) = self.rows.iter().position(|r| r.1 == p + 1 && r.0 == n) {
                return k;
            }
        }
        self.selected.and_then(|n| self.rows.iter().position(|r| r.0 == n && self.scan_row(r))).unwrap_or(0)
    }

    /// The name on row `k`, whichever tree it is from.
    fn row_name(&self, k: usize) -> String {
        let Some(&(n, d)) = self.rows.get(k) else { return String::new() };
        if !self.scan_row(&(n, d)) {
            return self.search.more.item(d - 1, n).map(|(ix, i)| ix.name(i).to_lowercase()).unwrap_or_default();
        }
        self.tree.as_ref().map(|t| t.nodes[n].name.to_lowercase()).unwrap_or_default()
    }

    pub(crate) fn table_key(&mut self, key: i32) -> bool {
        if self.tree.is_none() && self.view != View::Search {
            return false;
        }
        let k = self.key_row();
        let last = self.rows.len().saturating_sub(1);
        let page = PAGE_ROWS;
        let mut target = k;
        let (ctrl, shift) = crate::win32::ctrl_shift_down();
        match key {
            // F2 renames the one picked result; Ctrl+C copies the picked results as files
            113 if self.view == View::Search => {
                self.search_rename();
                return true;
            }
            67 if ctrl && !shift && self.view == View::Search => {
                self.search_copy_files();
                return true;
            }
            // Esc drops the picks; Ctrl+A picks every row
            27 if !self.marked.is_empty() || (self.view == View::Search && !self.search.more.picks.is_empty()) => {
                self.marked.clear();
                self.search.more.picks.clear();
                self.refresh_rows();
                self.show_selection();
                return true;
            }
            // Esc with nothing picked: in Search, back to the box
            27 if self.view == View::Search => {
                self.search_box_focus();
                return true;
            }
            // (in Search, on a row from another drive: every such row, up to the most that
            // can be picked; never together with the scan's rows)
            65 if ctrl && self.view == View::Search && self.rows.get(k).is_some_and(|r| !self.scan_row(r)) => {
                self.selected = None;
                self.marked.clear();
                self.search.more.picks.clear();
                let last = self.rows.len().saturating_sub(1);
                self.more_pick_run(0, last);
                self.more_picked_note();
                self.refresh_rows();
                return true;
            }
            65 if ctrl => {
                self.search.tile = None;
                self.search.more.picks.clear();
                self.marked = self.rows.iter().filter(|r| self.scan_row(r)).map(|r| r.0).collect();
                if self.selected_listed().is_none() {
                    self.selected = self.rows.iter().find(|r| self.scan_row(r)).map(|r| r.0);
                }
                self.refresh_rows();
                self.show_selection();
                return true;
            }
            _ => {}
        }
        // Tree View: Left/Right keep the picks only where the keyboard stays on its row
        let arrow_keeps = self.view == View::Tree
            && self.rows.get(k).zip(self.tree.as_ref()).is_some_and(|(&(n, _), t)| {
                let node = &t.nodes[n];
                tree_arrow_keeps_picks(key, node.is_dir, self.expanded.contains(&n), node.parent.is_some())
            });
        // moving: Shift extends the picks, otherwise they go
        if matches!(key, 33..=40) {
            // and the map's tile is no longer what the menu or Delete acts on
            self.search.tile = None;
            if shift {
                self.marked.extend(self.selected_listed());
                // a row from another drive the keyboard is on starts the run of picks there
                if let Some((p, n)) = self.search.more.sel.filter(|_| self.view == View::Search) {
                    if self.search.more.picks.is_empty() {
                        self.more_pick(p, n);
                    }
                }
            } else if !arrow_keeps {
                self.marked.clear();
                self.search.more.picks.clear();
            }
        }
        match key {
            38 => target = k.saturating_sub(1),     // up
            40 => target = (k + 1).min(last),       // down
            33 => target = k.saturating_sub(page),  // page up
            34 => target = (k + page).min(last),    // page down
            36 => target = 0,                       // home
            35 => target = last,                    // end
            // Enter opens; Ctrl+Enter shows it in the tree (another drive's row: in Explorer)
            13 if self.view == View::Search => {
                match self.rows.get(k) {
                    Some(&(n, 0)) if ctrl => self.search_reveal(n),
                    Some(&(n, 0)) => {
                        if let Some(p) = self.tree.as_ref().map(|t| t.path_of(n)) {
                            self.search_open(&p);
                        }
                    }
                    Some(&(n, d)) if ctrl => self.more_command('E', d - 1, n),
                    Some(&(n, d)) => self.more_command('O', d - 1, n),
                    None => {}
                }
                return true;
            }
            39 | 37 | 13 if self.view == View::Tree => {
                let Some(&(n, _)) = self.rows.get(k) else { return false };
                let Some(t) = self.tree.clone() else { return false };
                let node = &t.nodes[n];
                let open = self.expanded.contains(&n);
                match key {
                    39 if node.is_dir && !open => {
                        self.expanded.insert(n);
                    }
                    39 if node.is_dir => target = (k + 1).min(last),
                    37 if open => {
                        self.expanded.remove(&n);
                    }
                    37 => {
                        if let Some(p) = node.parent {
                            // Shift: the folder above joins the picks (it covers the row left),
                            // so the keyboard rests on a picked row; without Shift the picks
                            // went above
                            shift_left_picks(&mut self.marked, shift, p);
                            self.selected = Some(p);
                            self.refresh_rows();
                            self.scroll_to_selected();
                            self.show_selection();
                            return true;
                        }
                    }
                    13 => self.toggle(n),
                    _ => return false,
                }
            }
            // type-to-find: letters and digits typed within a second jump to the next row whose
            // name starts with them
            48..=57 | 65..=90 if !crate::win32::ctrl_or_alt_down() => {
                let typed = tables_rows_logic::typed_prefix(key);
                let hit = tables_rows_logic::type_find(k, self.rows.len(), &typed, |i| self.row_name(i));
                match hit {
                    Some(i) => {
                        // a plain move, as an arrow without Shift: the picks go when the keyboard
                        // goes to another row, so it never rests on a row that is not picked
                        if !type_find_keeps_picks(k, i) {
                            self.marked.clear();
                            self.search.more.picks.clear();
                        }
                        target = i;
                    }
                    None => return true,
                }
            }
            _ => return false,
        }
        self.search.tile = None;
        if let Some(&(n, d)) = self.rows.get(target) {
            if !self.scan_row(&(n, d)) {
                // a row from another drive: only looked at, never part of the scan's picks
                self.search.more.sel = Some((d - 1, n));
                self.selected = None;
                self.marked.clear();
                if shift && matches!(key, 33..=40) {
                    // the whole run of rows from other drives from where it started
                    self.more_pick_run(k.min(target), k.max(target));
                    self.more_picked_note();
                }
            } else {
                self.search.more.sel = None;
                self.search.more.picks.clear();
                self.selected = Some(n);
                if shift && matches!(key, 33..=40) {
                    // the whole run from where it started
                    let (a, b) = (k.min(target), k.max(target));
                    let run: Vec<usize> = self.rows[a..=b].iter().filter(|r| self.scan_row(r)).map(|r| r.0).collect();
                    self.marked.extend(run);
                }
            }
        }
        self.refresh_rows();
        self.scroll_to_selected();
        self.show_selection();
        true
    }

    /// Scroll the main table just enough to show the selected row.
    pub(crate) fn scroll_to_selected(&mut self) {
        let k = self.key_row();
        if self.rows.is_empty() {
            return;
        }
        let Ok(sv) = find::<ScrollViewer>(&self.root, "TreeScroll") else { return };
        if let Some(y) = self.rows_now(Which::Main).off_to_show(k) {
            let _ = sv.ChangeView(None, Some(y), None);
        }
    }

    pub(crate) fn show_selection(&self) {
        if let (Some(t), false) = (&self.tree, self.marked.is_empty()) {
            // what is inside another picked folder counts once, as Delete will
            let top = self.picked_nodes();
            let total: u64 = top.iter().map(|&n| t.nodes[n].size).sum();
            text(&self.root, "FootLeft", &tables_rows_logic::picks_note(top.len(), self.size(total)));
            return;
        }
        if let (Some(t), Some(n)) = (&self.tree, self.selected) {
            text(&self.root, "FootLeft", &tables_rows_logic::selection_note(&t.path_of(n), self.size(t.nodes[n].size)));
            return;
        }
        // nothing picked or selected: the "N picked" line of a moment ago must not stay
        if self.marked.is_empty() && self.selected.is_none() {
            text(&self.root, "FootLeft", "");
        }
    }
}

/// Whether the selected node `s` is a row of the table in `view`: in Search a row of the scan, in
/// File View a file (its rows are files only), in Tree View a row on screen (not one under a
/// folded folder, nor one left selected in File View). `is_file` is asked in File View only.
pub(crate) fn listed_in(view: View, rows: &[(usize, usize)], s: usize, is_file: impl Fn(usize) -> bool) -> bool {
    match view {
        View::Search => rows.iter().any(|r| r.0 == s && r.1 == 0),
        View::Files => is_file(s),
        View::Tree => rows.iter().any(|r| r.0 == s),
        _ => true,
    }
}

/// Tree View, Left to the folder above `parent`: with Shift the folder joins the picks (the row
/// left was added before, and the folder covers it), without Shift the picks were dropped already.
pub(crate) fn shift_left_picks(marked: &mut std::collections::BTreeSet<usize>, shift: bool, parent: usize) {
    if shift {
        marked.insert(parent);
    } else {
        marked.clear();
    }
}

/// Tree View after its rows change without a move (F4 folds everything): only the picks still on
/// screen stay picked, so nothing folded away is counted or deleted.
pub(crate) fn keep_picks_on_rows(marked: &mut std::collections::BTreeSet<usize>, rows: &[(usize, usize)]) {
    marked.retain(|n| rows.iter().any(|r| r.0 == *n));
}

/// What the row menu's commands (Delete among them) act on after a right-click on the scan's node
/// `n`, by its row or its tile on the map: in Search, never a row from another drive picked
/// before (`more_sel`, `picks`); and `n` alone unless it is one of the rows picked already.
pub(crate) fn menu_pick(marked: &mut std::collections::BTreeSet<usize>, more_sel: &mut Option<(usize, usize)>, picks: &mut crate::search_delete::Picks, search: bool, n: usize) {
    if search {
        *more_sel = None;
        picks.clear();
    }
    if !marked.contains(&n) {
        marked.clear();
    }
}

#[cfg(test)]
mod menu_pick_tests {
    use super::{keep_picks_on_rows, listed_in, menu_pick, shift_left_picks, tree_arrow_keeps_picks};
    use crate::search_delete::{Pick, Picks};
    use crate::state::View;
    use std::collections::BTreeSet;

    /// picks-20 (2): Shift+Left from file a (11) to its folder P (4) picks P, which covers a, so
    /// the keyboard rests on a picked row and Del and the Menu key both act on P.
    #[test]
    fn tree_shift_left_picks_the_folder_above() {
        // the Shift branch has already added a, the keyboard's row
        let mut marked = BTreeSet::from([11]);
        shift_left_picks(&mut marked, true, 4);
        assert_eq!(marked, BTreeSet::from([4, 11]));
        assert_eq!(crate::search::picked_selected(&marked, Some(4)), Some(4), "the keyboard's row is picked");
        // without Shift nothing stays picked
        let mut marked = BTreeSet::from([11]);
        shift_left_picks(&mut marked, false, 4);
        assert!(marked.is_empty());
        // Left to the folder above is not one of the moves that keep the picks
        assert!(!tree_arrow_keeps_picks(37, false, false, true));
    }

    /// picks-20 (3): F4 folds the tree; picks folded away are no longer picked.
    #[test]
    fn tree_reset_drops_picks_folded_away() {
        let mut marked = BTreeSet::from([4, 11, 12]);
        // after the reset only the root (0) and its children 4 and 6 are rows
        keep_picks_on_rows(&mut marked, &[(0, 0), (4, 1), (6, 1)]);
        assert_eq!(marked, BTreeSet::from([4]));
    }

    /// Tree View: a node selected in File View that sits under folded folders is not a row, so
    /// a Ctrl+click on one folder picks that folder alone.
    #[test]
    fn tree_view_counts_the_selected_node_only_as_a_row_on_screen() {
        // rows on screen: the root (0), D:\Projects (4) and D:\Games (6); a.bin (11) is folded away
        let rows = [(0, 0), (4, 1), (6, 1)];
        assert!(!listed_in(View::Tree, &rows, 11, |_| true), "a.bin is not on screen");
        assert!(listed_in(View::Tree, &rows, 4, |_| false));
        // the first Ctrl+click folds in the keyboard's row only when it is listed
        let mut marked = BTreeSet::new();
        if marked.is_empty() && listed_in(View::Tree, &rows, 11, |_| true) {
            marked.insert(11);
        }
        marked.insert(4);
        assert_eq!(crate::search::picked_selected(&marked, Some(11)), None);
        assert_eq!(marked, BTreeSet::from([4]), "one row picked, one target");
        // File View and Search keep their rules
        assert!(listed_in(View::Files, &[], 11, |n| n == 11));
        assert!(!listed_in(View::Files, &[(4, 0)], 4, |_| false), "a folder is not a File View row");
        assert!(!listed_in(View::Search, &[(4, 1)], 4, |_| true), "another drive's row 4 is not node 4");
    }

    fn picks() -> Picks {
        let mut p = Picks::default();
        p.add(Pick { path: r"D:\other\a.bin".into(), is_dir: false, size: 1, secs: None, place: 0, id: 1, gen: 0 });
        p
    }

    #[test]
    fn a_node_outside_the_picked_rows_is_acted_on_alone() {
        let (mut marked, mut sel, mut p) = (BTreeSet::from([3, 4]), None, Picks::default());
        menu_pick(&mut marked, &mut sel, &mut p, false, 7);
        assert!(marked.is_empty());
    }

    #[test]
    fn a_node_among_the_picked_rows_keeps_them() {
        let (mut marked, mut sel, mut p) = (BTreeSet::from([3, 4]), None, Picks::default());
        menu_pick(&mut marked, &mut sel, &mut p, false, 4);
        assert_eq!(marked, BTreeSet::from([3, 4]));
    }

    #[test]
    fn in_search_another_drives_pick_goes() {
        let (mut marked, mut sel, mut p) = (BTreeSet::new(), Some((0, 9)), picks());
        menu_pick(&mut marked, &mut sel, &mut p, true, 2);
        assert_eq!(sel, None);
        assert!(p.is_empty());
    }

    #[test]
    fn outside_search_another_drives_pick_is_left_alone() {
        // (not on screen there; Search's own right-click clears it when it opens)
        let (mut marked, mut sel, mut p) = (BTreeSet::new(), Some((0, 9)), picks());
        menu_pick(&mut marked, &mut sel, &mut p, false, 2);
        assert_eq!(sel, Some((0, 9)));
        assert_eq!(p.len(), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_use_the_winui_row_height() {
        use crate::state::row_height;
        use crate::tables_rows_logic::MAX_BODY;

        let short = Rows { count: 1_000, off: 0.0, vh: 300.0, row_height };
        let k = 8;
        assert!(!short.scaled());
        assert_eq!(short.y_of(k), k as f64 * row_height());
        assert_eq!(short.at(short.y_of(k)), k);

        let long = Rows { count: (MAX_BODY / row_height()).ceil() as usize + 1, ..short };
        assert!(long.scaled());
        assert_eq!(long.body(), MAX_BODY);
    }

    /// The percentage bar's figure sits on a washed accent, so it reads on whatever accent
    /// the look uses: the fill at 45% over the track, the text in the page's brightest.
    #[test]
    fn a_percentage_reads_on_a_washed_accent() {
        let b = pct_bar(1, 42.0);
        assert!(b.contains(&format!(r##"Background="{}" Opacity="0.45""##, crate::look::accent().fill)), "{b}");
        assert!(b.contains(r#"Foreground="{$text1}""#), "{b}");
        assert!(b.contains(r#"Background="{$line1}""#), "{b}");
        // the track still fills the cell, the fill its share of it
        assert!(b.contains(r##"Width="42.0""##) && b.contains("42.0 %"), "{b}");
        // and the bar loads as XAML with the tokens filled in
        let x = crate::tokens::expand(&b);
        let open = format!("{}{}", '{', '$');
        assert!(!x.contains(&open), "{x}");
    }

    /// The bars option: today's solid accent, the accent's gradient, or a 4 px line at the
    /// bottom; the figure stays where it is in each.
    #[test]
    fn the_percentage_bar_follows_the_bars_option() {
        use crate::tokens::{Bars, Look};
        let fill = crate::look::accent().fill;

        let solid = pct_bar(1, 42.0);
        assert!(solid.contains(&format!(r##"Background="{fill}" Opacity="0.45""##)), "{solid}");

        crate::tokens::set(&Look { bars: Bars::Gradient, ..Look::classic() });
        let g = pct_bar(1, 42.0);
        assert!(g.contains("<LinearGradientBrush StartPoint=\"0,0.5\" EndPoint=\"1,0.5\">"), "{g}");
        assert!(g.contains(&format!(r##"GradientStop Color="{fill}" Offset="0""##)), "{g}");
        assert!(g.contains(&format!(r##"GradientStop Color="{}" Offset="1""##, crate::tokens::lighter(&fill))), "{g}");
        assert!(g.contains(r##"Opacity="0.45""##) && g.contains("42.0 %"), "{g}");

        crate::tokens::set(&Look { bars: Bars::Thin, ..Look::classic() });
        let t = pct_bar(1, 42.0);
        assert_eq!(t.matches(r#"VerticalAlignment="Bottom" Height="4""#).count(), 2, "{t}");
        // the figure keeps its place in the cell
        assert!(t.contains(r#"Text="42.0 %""#) && t.contains(r#"VerticalAlignment="Center""#), "{t}");
        // and every shape loads as XAML with the tokens filled in
        for b in [solid, g, t] {
            let x = crate::tokens::expand(&b);
            assert!(!x.contains(&format!("{}{}", '{', '$')), "{x}");
        }
        crate::tokens::set(&Look::classic());
    }

    #[test]
    fn hidden_columns_have_no_header() {
        let some = shown_cols(FILES_LIKE, 0b10011);
        assert_eq!(col_defs(&some), r##"<Grid.ColumnDefinitions><ColumnDefinition Width="3*"/><ColumnDefinition Width="0"/><ColumnDefinition Width="92"/><ColumnDefinition Width="130"/><ColumnDefinition Width="0"/></Grid.ColumnDefinitions>"##);
        // the header draws no title over a hidden column
        let h = header(&some, (0, false));
        assert!(h.contains("Name") && h.contains("Allocated") && h.contains("Modified"));
        assert!(!h.contains(r##"Text="Size""##) && !h.contains(r##"Text="Folder""##));
    }

}

pub(crate) type Prepared = crate::tables_logic::Prepared<crate::state::ExtRow>;
pub(crate) type Parts = crate::tables_logic::Parts<crate::state::ExtRow>;

impl From<crate::tables_logic::ExtRow> for crate::state::ExtRow {
    fn from(row: crate::tables_logic::ExtRow) -> Self {
        Self { ext: row.ext, size: row.size, alloc: row.alloc, files: row.files, percent: row.percent }
    }
}

impl crate::tables_logic::AsExtRow for crate::state::ExtRow {
    fn as_ext_row(&self) -> crate::tables_logic::ExtRow<&str> {
        crate::tables_logic::ExtRow { ext: &self.ext, size: self.size, alloc: self.alloc, files: self.files, percent: self.percent }
    }
}

pub(crate) fn prepare(tree: Tree, sorts: Sorts) -> Prepared {
    let crate::tables_logic::Prepared { tree, alloc, ranks, files, exts, colours, sorts } = crate::tables_logic::prepare(tree, sorts, paint::COUNT);
    Prepared { tree, alloc, ranks, files, exts: exts.into_iter().map(Into::into).collect(), colours, sorts }
}

pub(crate) fn ext_rows(t: &Tree, alloc: &[u64]) -> Vec<crate::state::ExtRow> {
    crate::tables_logic::ext_rows(t, alloc).into_iter().map(Into::into).collect()
}
