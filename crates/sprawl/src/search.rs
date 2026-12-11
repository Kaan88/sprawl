//! The Search tab: find files and folders by name in the scan, see them on the map, act on them
//! with the same commands as everywhere else. The index (`sprawl_core::search`) is built on
//! another thread the first time the tab is used after a scan; each keystroke starts a new
//! search on other threads and cancels the one before. The tree, the selection and the map's
//! layout are left as they were.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use sprawl_core::search::{Index, Query};

use crate::format::fmt_time;
pub(crate) use crate::search_logic::{can_copy, can_open, gone_note, hidden_from, hidden_to, item_applies, nearest_existing, picked_in_order, picked_selected, scan_targets, LENS_MATCH, MAX_COPY, MAX_OPEN, OVERWRITE_ONLY, SCAN_ONLY};
use crate::search_logic::{filter_word, folder_ranks_if, index_built, picks_hidden, prune_marked, search_lens, second_tap, sort_for_hidden, Changes, Tap, COL_KEYS, SORT_HERE, TYPING_PAUSE_MS};
use crate::search_more::sort_by;
use crate::search_places::merge_rows;
use crate::search_reads::{can_search, dated_may_read, none_message, places_searched, reading_times, reads_for, search_count, search_scan, Reads, Said, DATED_WAIT_NOTE, READING_NOTE};
use crate::state::{find, text, State, View};
use crate::tables::{cell, Col, FILES_LIKE};
use crate::ui;

/// (tree generation, query, sort, matches sorted, the folder ranks it built, what the `dc:`/`da:`
/// reads said)
type Found = (u64, String, (usize, bool), Option<Vec<usize>>, Option<Arc<Vec<u32>>>, Said);
/// (tree generation, sort, the matches sorted again, the folder ranks it built)
type Sorted = (u64, (usize, bool), Vec<usize>, Option<Arc<Vec<u32>>>);

#[derive(Default)]
pub(crate) struct Search {
    /// What is typed.
    pub(crate) query: String,
    /// The `dc:`/`da:` words of what is typed, and what their reads left out.
    pub(crate) reads: Reads,
    /// The map is shown under the results (the Map button; off at first: results take the room).
    pub(crate) map: bool,
    /// The map's tile the row menu was opened on (it counts only while it is still `selected`).
    pub(crate) tile: Option<usize>,
    /// What the no-match message says now ("" hidden; `None` not drawn yet).
    pub(crate) none: Option<String>,
    /// The last tap on a result: (row, when, already taken as a double-click).
    last_tap: Option<Tap>,
    /// The index and the `tree_gen` it was built for.
    index: Option<(u64, Arc<Index>)>,
    pub(crate) building: Option<(u64, Receiver<Index>)>,
    cancel: Arc<AtomicBool>,
    running: Option<Receiver<Found>>,
    /// The search to run once the index is ready.
    pending: bool,
    /// A `dc:`/`da:` search waits for a file operation to end, and is run again then.
    dated_owed: bool,
    /// Matches, sorted, for `results_gen`.
    pub(crate) results: Vec<usize>,
    pub(crate) results_gen: u64,
    pub(crate) sort: (usize, bool),
    /// Matches lit on the map.
    pub(crate) lens: Option<Arc<Vec<u8>>>,
    /// Nodes where the watcher saw a change since the scan, and the `tree_gen` they are for.
    changed: Changes,
    /// Saved scans and other drives.
    pub(crate) more: crate::search_more::More,
    /// When the box last changed: the search runs once typing pauses.
    typed: Option<std::time::Instant>,
    /// Bumped whenever the scan's matches or the other drives' matches change or are re-sorted.
    pub(crate) stamp: u64,
    /// Every folder's place in path order (`folder_ranks`), for the `tree_gen` it was built for.
    ranks: Option<(u64, Arc<Vec<u32>>)>,
    /// A sort of many matches on a worker.
    pub(crate) sorting: Option<Receiver<Sorted>>,
    /// The two lists merged into the table's rows, for (`stamp`, `tree_gen`).
    merged: std::cell::RefCell<Option<((u64, u64), Vec<(usize, usize)>)>>,
    /// The help and the empty state are made (once, when the tab first opens).
    pub(crate) ui_built: bool,
    /// The filter chips as made (their names are looked up in here).
    pub(crate) chips: Option<crate::bindings::Microsoft::UI::Xaml::FrameworkElement>,
    /// The suggestions under the box and the highlighted one.
    pub(crate) suggest: Option<crate::search_query::Suggestions>,
    pub(crate) highlight: Option<usize>,
    /// Saved and recent searches (read when first needed), and what their menu was made for.
    pub(crate) history: Option<crate::search_query::History>,
    pub(crate) saved_shape: String,
    /// The columns hidden (bit i: column i of `COLS`; Name never), remembered in settings.
    pub(crate) cols_hidden: u8,
    cols_loaded: bool,
}

/// The columns' menu: (the row's name, its words, the column).
pub(crate) const COL_MENU: [(&str, &str, usize); 4] = [("scSize", "Size", 1), ("scAlloc", "Allocated", 2), ("scMod", "Modified", 3), ("scFolder", "Folder", 4)];

pub(crate) const COLS: &[Col] = FILES_LIKE;

impl Search {
    /// A `dc:`/`da:` search is reading times now (see [`reading_times`]).
    pub(crate) fn reading_times(&self) -> bool {
        reading_times(self.running.is_some(), &self.reads.dates)
    }

    /// The watcher saw a change at node `n` (the nearest part of the tree that still exists).
    pub(crate) fn changed(&mut self, gen: u64, n: usize) {
        self.changed.changed(gen, n);
    }

    /// Biggest first.
    pub(crate) fn new() -> Search {
        Search { sort: (1, true), ..Default::default() }
    }
}

impl State {
    /// The columns as shown now: the hidden ones at width 0.
    pub(crate) fn search_cols(&self) -> std::borrow::Cow<'static, [Col]> {
        if self.search.cols_hidden == 0 {
            std::borrow::Cow::Borrowed(COLS)
        } else {
            std::borrow::Cow::Owned(crate::tables::shown_cols(COLS, self.search.cols_hidden))
        }
    }

    /// Whether column `i` is shown.
    pub(crate) fn search_col_shown(&self, i: usize) -> bool {
        i == 0 || self.search.cols_hidden & (1 << i) == 0
    }

    /// The remembered choice of columns is read (once, before the first rows are made).
    pub(crate) fn search_cols_load(&mut self) {
        if !self.search.cols_loaded {
            self.search.cols_loaded = true;
            self.search.cols_hidden = hidden_from(self.settings.get("searchColsHidden").unwrap_or(""));
            self.search_sort_visible();
        }
    }

    /// The list is sorted by a column that is shown: if its column is hidden it is sorted by
    /// Name instead.
    fn search_sort_visible(&mut self) {
        let sort = sort_for_hidden(self.search.sort, self.search.cols_hidden);
        if sort != self.search.sort {
            self.search.sort = sort;
            self.search_sort();
        }
    }

    /// A right-click on the list's header: the columns, each with a check; Name stays.
    pub(crate) fn search_cols_menu(&mut self, at: crate::bindings::Windows::Foundation::Point) {
        if self.view != View::Search {
            return;
        }
        self.search_cols_load();
        let Ok(target) = find::<crate::bindings::Microsoft::UI::Xaml::UIElement>(&self.root, "TreeHeader") else { return };
        for (name, _, i) in COL_MENU {
            let _ = crate::menubar::set_checked(&self.root, name, self.search_col_shown(i));
        }
        crate::menu::show_at("ColsMenu", &target, at, false);
    }

    /// The column's check changed: show or hide it, and remember it. Nothing when it is so
    /// already (the check was set by the menu opening).
    pub(crate) fn search_col_set(&mut self, i: usize, shown: bool) {
        self.search_cols_load();
        if i == 0 || i >= COL_KEYS.len() || self.search_col_shown(i) == shown {
            return;
        }
        let hidden = if shown { self.search.cols_hidden & !(1 << i) } else { self.search.cols_hidden | (1 << i) };
        let v = hidden_to(hidden);
        self.settings.set("searchColsHidden", v);
        self.persist_settings();
        self.apply_search_columns(hidden);
    }

    pub(crate) fn apply_search_columns(&mut self, hidden: u8) {
        self.search.cols_loaded = true;
        self.search.cols_hidden = hidden;
        self.search_sort_visible();
        if self.view == View::Search {
            // the folder paths take the width the shown columns leave
            if let Some(w) = find::<crate::bindings::Microsoft::UI::Xaml::Controls::ScrollViewer>(&self.root, "TreeScroll").ok().and_then(|s| s.ViewportWidth().ok()).filter(|w| *w > 0.0) {
                self.tables.folder_chars = crate::tables::folder_chars_in(w, &self.search_cols());
            }
            self.refresh_rows();
        }
    }

    /// The text in the search box changed.
    pub(crate) fn search_changed(&mut self, q: String) {
        if q == self.search.query && self.search.results_gen == self.tree_gen {
            return;
        }
        self.search.query = q;
        self.search.typed = Some(std::time::Instant::now());
        self.search_box_state();
    }

    /// Start a search for what is typed (or wait for the index).
    pub(crate) fn search_run(&mut self) {
        // whatever is running is about something older
        self.search.cancel.store(true, Ordering::Relaxed);
        self.search.running = None;
        self.search.sorting = None;
        self.search.dated_owed = false;
        self.search.reads.notes.clear();
        // `dc:`/`da:` read each match's own time, which needs a scan and can't be done for a
        // CSV view: the error is set here, once. A scan finishing (or a CSV view opening) while
        // the tab shows such a query changes it, so the hint line is redrawn with it and never
        // contradicts the list (times-14).
        let before = self.search.reads.error.clone();
        self.search_reads();
        if self.search.reads.error != before {
            self.search_hint_state();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.search.cancel = cancel.clone();
        // outside the scan: saved scans and other drives
        self.more_forget_covered();
        self.more_run(cancel.clone());
        let Some(tree) = self.tree.clone() else {
            let m = &self.search.more;
            let note = if m.is_reading() {
                "Reading your drives; results come in as each one is ready."
            } else if !m.has_places() {
                "Scan a folder, or choose drives from Search in or Settings > Search."
            } else if self.search.query.trim().is_empty() {
                "Type to search every drive."
            } else {
                ""
            };
            let note = if note.is_empty() { self.search_count() } else { note.to_string() };
            self.search_show(Vec::new(), note, false);
            return;
        };
        let q = Query::parse(&self.search.reads.plain);
        // a word that can't be understood, or a `dc:`/`da:` word with nothing to narrow it:
        // nothing is searched (the hint line says why)
        if !can_search(&q, &self.search.reads) {
            self.search.pending = false;
            self.search_show(Vec::new(), String::new(), false);
            return;
        }
        let gen = self.tree_gen;
        let index = match &self.search.index {
            Some((g, ix)) if *g == gen => ix.clone(),
            _ => {
                // build it (once) and search when it is ready
                self.search.pending = true;
                if self.search.building.as_ref().is_none_or(|(g, _)| *g != gen) {
                    self.search.index = None;
                    let (tx, rx) = channel();
                    let t = tree.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(Index::build(&t));
                    });
                    self.search.building = Some((gen, rx));
                }
                text(&self.root, "SearchInfo", "Getting the names ready...");
                return;
            }
        };
        self.search.pending = false;
        let (tx, rx) = channel();
        let text_q = self.search.query.clone();
        // sorted on the worker too: a million matches sort slowly
        let (c, desc) = self.search.sort;
        let key = COLS[c.min(COLS.len() - 1)].key();
        let alloc = if key == crate::tables::Key::Alloc { self.alloc.clone() } else { Vec::new() };
        let ranks = self.ranks_for(gen);
        let dates = self.search.reads.dates;
        // a Delete, Overwrite or clean-up removes folders the read would hold open, so they'd be
        // skipped: the read waits for it, with an empty list, and search_poll runs it again then
        if !dated_may_read(&dates, self.file_op_running()) {
            self.search.dated_owed = true;
            self.search.reads.decided = 0;
            self.search_show(Vec::new(), DATED_WAIT_NOTE.to_string(), false);
            return;
        }
        // a `dc:`/`da:` read takes seconds: the older query's rows are never left on screen, ready
        // to be picked and deleted, while the times are read (times-23)
        if !dates.is_empty() {
            self.search.reads.decided = 0;
            self.search_show(Vec::new(), READING_NOTE.to_string(), false);
        }
        std::thread::spawn(move || {
            let (mut r, said) = search_scan(&tree, &index, &q, dates, &cancel);
            let mut built = None;
            if let Some(v) = &mut r {
                let ranks = folder_ranks_if(&tree, key == crate::tables::Key::Folder, v.len(), ranks, &mut built);
                crate::tables::sort_nodes(&tree, &alloc, key, desc, v, ranks.as_deref().map_or(&[], |r| &r[..]));
            }
            let _ = tx.send((gen, text_q, (c, desc), r, built, said));
        });
        self.search.running = Some(rx);
    }

    /// A Delete, Overwrite, uncompress, wipe or clean-up is running.
    fn file_op_running(&self) -> bool {
        self.advisor.file_op() || self.advisor.cleanup.running().is_some()
    }

    /// Read the `dc:`/`da:` words of what is typed into [`Search::reads`]: the query without
    /// them, the two times to read, and why they can't be used here.
    pub(crate) fn search_reads(&mut self) {
        self.search.reads = reads_for(&self.search.query, std::time::SystemTime::now(), self.tree.as_deref(), &self.search.reads);
    }

    /// Each frame: the index, the results, and a tree that changed under the results.
    /// A search that found nothing says so where the results would be, with what was searched
    /// and the ways to widen it (the query stays in the box).
    fn search_none_state(&mut self) {
        let m = &self.search.more;
        let q = self.search.query.trim();
        // a `dc:`/`da:` query doesn't use other drives, so their reading doesn't hold the answer
        // back (and the panel says they are left out)
        let reads_places = places_searched(&self.search.reads.dates);
        let settled = self.search.running.is_none()
            && self.search.sorting.is_none()
            && !self.search.pending
            && !self.search.dated_owed
            && self.search.typed.is_none()
            && (!m.is_reading() || !reads_places);
        let none = self.view == View::Search
            && !q.is_empty()
            && settled
            && self.search.reads.error.is_none()
            && Query::parse(&self.search.reads.plain).errors().is_empty()
            && self.search.results_gen == self.tree_gen
            && self.search.results.is_empty()
            && m.current_hits().is_empty();
        let msg = if none {
            none_message(q, self.tree.is_some(), &m.on_list(), &self.search.reads, self.full_tree.as_ref().map(|_| self.filter.as_str()))
        } else {
            String::new()
        };
        if self.search.none.as_deref() == Some(msg.as_str()) {
            return;
        }
        text(&self.root, "SearchNoneText", &msg);
        if let Ok(e) = find::<crate::bindings::Microsoft::UI::Xaml::UIElement>(&self.root, "SearchNone") {
            let _ = e.SetVisibility(if msg.is_empty() { crate::bindings::Microsoft::UI::Xaml::Visibility::Collapsed } else { crate::bindings::Microsoft::UI::Xaml::Visibility::Visible });
        }
        self.search.none = Some(msg);
    }

    pub(crate) fn search_poll(&mut self) {
        self.search_none_state();
        if self.search.typed.is_some_and(|t| t.elapsed().as_millis() >= TYPING_PAUSE_MS) {
            self.search.typed = None;
            self.search_run();
        }
        // a `dc:`/`da:` search that waited for a file operation runs once none is running: the
        // tree generation may not move when it ends, so it is not left to the rerun below
        if self.search.dated_owed && !self.file_op_running() {
            self.search_run();
        }
        self.more_poll();
        if let Some((g, rx)) = &self.search.building {
            if let Ok(ix) = rx.try_recv() {
                let g = *g;
                self.search.building = None;
                let (keep, rerun) = index_built(g, self.tree_gen, self.search.pending);
                if keep {
                    self.search.index = Some((g, Arc::new(ix)));
                }
                if rerun {
                    self.search_run();
                }
            }
        }
        if let Some(rx) = &self.search.sorting {
            if let Ok((gen, sort, v, built)) = rx.try_recv() {
                self.search.sorting = None;
                self.keep_ranks(gen, built);
                if gen == self.tree_gen && self.search.results_gen == gen && sort == self.search.sort {
                    self.search.results = v;
                    self.search.stamp += 1;
                    // other drives' rows may still be sorting
                    let info = if self.search.more.is_resorting() { "Sorting...".to_string() } else { self.search_count() };
                    text(&self.root, "SearchInfo", &info);
                    if self.view == View::Search {
                        self.refresh_rows();
                    }
                }
            }
        }
        if let Some(rx) = &self.search.running {
            if let Ok((gen, q, sort, r, built, said)) = rx.try_recv() {
                self.search.running = None;
                self.keep_ranks(gen, built);
                if r.is_some() && gen == self.tree_gen && q == self.search.query {
                    self.search.reads.notes = said.notes;
                    self.search.reads.unread = said.unread;
                    self.search.reads.unknown = said.unknown;
                    self.search.reads.partial = said.partial;
                    self.search.reads.too_many = said.too_many;
                    self.search.reads.decided = said.decided;
                }
                if let Some(found) = r.filter(|_| gen == self.tree_gen && q == self.search.query) {
                    let resort = sort != self.search.sort;
                    self.search_show(found, String::new(), resort);
                }
            }
        }
        // a delete or a branch rescan changed the tree: search it again
        if self.view == View::Search
            && self.search.results_gen != self.tree_gen
            && !self.search.query.trim().is_empty()
            && self.search.running.is_none()
            && !self.search.pending
        {
            self.search_run();
        }
    }

    /// Show `found` (sorted here), or `note` when there is nothing to show.
    fn search_show(&mut self, found: Vec<usize>, note: String, sort: bool) {
        self.search.results = found;
        self.search.tile = None;
        self.search.results_gen = self.tree_gen;
        if sort {
            self.search_sort();
        }
        let t = self.tree.as_ref();
        self.search.stamp += 1;
        let info = if !note.is_empty() { note } else { self.search_count() };
        text(&self.root, "SearchInfo", &info);
        // the map: matches lit, the rest dimmed
        self.search.lens = search_lens(t.map(Arc::as_ref), &self.search.results);
        if self.view == View::Search {
            self.refresh_rows();
            self.prune_marked();
            self.map.drawn_once = false;
        }
        if crate::bench::on() {
            crate::bench::note(&format!("search results shown ({})", self.search.results.len()));
        }
    }

    pub(crate) fn search_sort(&mut self) {
        let (c, desc) = self.search.sort;
        let key = COLS[c.min(COLS.len() - 1)].key();
        let gen = self.tree_gen;
        let ranks = self.ranks_for(gen);
        // results of an older tree hold indices that tree doesn't have: the search that is owed
        // sorts by this column when it has run
        if let Some(t) = self.tree.clone().filter(|_| self.search.results_gen == self.tree_gen) {
            if self.search.results.len() <= SORT_HERE {
                let mut v = std::mem::take(&mut self.search.results);
                crate::tables::sort_nodes(&t, &self.alloc, key, desc, &mut v, ranks.as_deref().map_or(&[], |r| &r[..]));
                self.search.results = v;
            } else {
                // many: on a worker; the rows keep their order until it is done
                let v = self.search.results.clone();
                let alloc = if key == crate::tables::Key::Alloc { self.alloc.clone() } else { Vec::new() };
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let mut v = v;
                    let mut built = None;
                    let ranks = folder_ranks_if(&t, key == crate::tables::Key::Folder, v.len(), ranks, &mut built);
                    crate::tables::sort_nodes(&t, &alloc, key, desc, &mut v, ranks.as_deref().map_or(&[], |r| &r[..]));
                    let _ = tx.send((gen, (c, desc), v, built));
                });
                self.search.sorting = Some(rx);
                text(&self.root, "SearchInfo", "Sorting...");
            }
        }
        self.more_sort();
        self.search.stamp += 1;
    }

    /// The folder ranks of tree `gen`, if they were built.
    fn ranks_for(&self, gen: u64) -> Option<Arc<Vec<u32>>> {
        self.search.ranks.as_ref().filter(|(g, _)| *g == gen).map(|(_, r)| r.clone())
    }

    /// Keep folder ranks a worker built, if they are for the tree on screen.
    fn keep_ranks(&mut self, gen: u64, built: Option<Arc<Vec<u32>>>) {
        if let Some(r) = built.filter(|_| gen == self.tree_gen) {
            self.search.ranks = Some((gen, r));
        }
    }

    /// "12 files (3.1 GB), 4 folders": the scan's matches and the other drives' together, and
    /// what a `dc:`/`da:` search couldn't read.
    pub(crate) fn search_count(&self) -> String {
        let scan = self.tree.as_deref().filter(|_| self.search.results_gen == self.tree_gen).map(|t| (t, self.search.results.as_slice()));
        let m = &self.search.more;
        search_count(&self.search.query, &self.search.reads, scan, &m.scope, (m.current_hits(), m.total), self.full_tree.is_some(), |bytes| self.size(bytes))
    }

    /// The rows of the Search tab (none while the tree has changed under the results).
    /// The scan's matches are `(node, 0)`; another drive's are `(node, place + 1)`.
    pub(crate) fn search_rows(&self) -> Vec<(usize, usize)> {
        let at = (self.search.stamp, self.tree_gen);
        if let Some((s, rows)) = self.search.merged.borrow().as_ref() {
            if *s == at {
                return rows.clone();
            }
        }
        let mine: &[usize] = if self.search.results_gen == self.tree_gen { &self.search.results } else { &[] };
        let m = &self.search.more;
        let (c, desc) = self.search.sort;
        let rows = merge_rows(self.tree.as_deref(), mine, &m.scope, m.current_hits(), sort_by(c), desc, crate::tables::cmp_names);
        *self.search.merged.borrow_mut() = Some((at, rows.clone()));
        rows
    }

    /// The matched part of `name` in bold.
    pub(crate) fn name_runs(&self, name: &str) -> String {
        let q = Query::parse(&self.search.query);
        // (a cut inside a character would panic on the window's thread: plain text instead)
        match q.highlight(name).filter(|&(a, b)| a <= b && name.is_char_boundary(a) && name.is_char_boundary(b)) {
            Some((a, b)) => format!(
                r##"<Run Text="{}"/><Run Text="{}" FontWeight="Bold" Foreground="{{$match}}"/><Run Text="{}"/>"##,
                ui::esc(&name[..a]),
                ui::esc(&name[a..b]),
                ui::esc(&name[b..])
            ),
            None => format!(r##"<Run Text="{}"/>"##, ui::esc(name)),
        }
    }

    pub(crate) fn search_row(&self, k: usize) -> String {
        let (n, d) = self.rows[k];
        if d > 0 {
            return self.more_row(k, d - 1, n);
        }
        let t = self.tree.as_ref().unwrap();
        let node = &t.nodes[n];
        let sel = Some(n) == crate::search::picked_selected(&self.marked, self.selected) || self.marked.contains(&n);
        let (bg, sel_bar) = (self.row_bg(k, sel), crate::tables::row_bar(sel));
        let modified = node.modified.map(fmt_time).unwrap_or_default();
        let folder = node.parent.map(|p| t.path_of(p).display().to_string()).unwrap_or_default();
        let (glyph, gc) = if node.is_dir { ("&#xE8B7;", crate::tokens::refer("folder")) } else { ("&#xE7C3;", self.ext_colour_hex(&node.extension())) };
        let runs = self.name_runs(&node.name);
        let full = ui::esc(&t.path_of(n).display().to_string());
        let changed = if self.search.changed.is_changed(self.tree_gen, n, node.parent) {
            r##"<FontIcon Glyph="&#xE895;" FontSize="{$fs11}" Foreground="{$warn}" ToolTipService.ToolTip="Changed since the scan: check it is still there"/>"##
        } else {
            ""
        };
        format!(
            r##"<Grid Height="{height}" Background="{bg}">{cols}{sel_bar}<Grid Margin="10,0,0,0" ColumnSpacing="8" ToolTipService.ToolTip="{full}" Background="Transparent"><Grid.ColumnDefinitions><ColumnDefinition Width="Auto"/><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions><FontIcon Glyph="{glyph}" FontSize="{{$fs13}}" Foreground="{gc}"/><TextBlock Grid.Column="1" VerticalAlignment="Center" FontSize="{{$fs12}}" TextTrimming="CharacterEllipsis">{runs}</TextBlock><Border Grid.Column="2" VerticalAlignment="Center">{changed}</Border></Grid>{c1}{c2}{c3}<TextBlock Grid.Column="4" Visibility="{fv}" Text="{short}" FontSize="{{$fs12}}" Foreground="{{$text3}}" VerticalAlignment="Center" Margin="10,0" TextTrimming="CharacterEllipsis" ToolTipService.ToolTip="{folder}"/></Grid>"##,
            height = crate::state::row_height(),
            short = ui::esc(&crate::format::mid_path(&folder, self.tables.folder_chars)),
            cols = crate::tables::col_defs(&self.search_cols()),
            fv = if self.search_col_shown(4) { "Visible" } else { "Collapsed" },
            c1 = if self.search_col_shown(1) { cell(1, &self.size(node.size)) } else { String::new() },
            c2 = if self.search_col_shown(2) { cell(2, &self.size(self.alloc[n])) } else { String::new() },
            c3 = if self.search_col_shown(3) { cell(3, &modified) } else { String::new() },
            folder = ui::esc(&folder),
        )
    }

    /// Esc in the results: back to the search box.
    pub(crate) fn search_box_focus(&mut self) {
        self.search_ui_build();
        self.search_box_take_focus();
    }

    /// The focus to the Search box, now if it can take it, else on the next frames
    /// ([`State::search_focus_frame`]).
    pub(crate) fn search_box_take_focus(&mut self) {
        if self.search_box_focus_now() {
            crate::bench::note("search box focused");
        }
        // watched for about half a second: the box may not be laid out yet, and the tab button
        // a click came from may take the focus back after its Click
        self.search_focus_wait = 30;
    }

    /// Whether the Search box has the focus after asking for it (false while it is hidden or
    /// not yet laid out).
    fn search_box_focus_now(&self) -> bool {
        use crate::bindings::Microsoft::UI::Xaml::{Controls::TextBox, FocusState};
        let Ok(b) = find::<TextBox>(&self.root, "SearchBox") else { return false };
        b.Focus(FocusState::Programmatic).unwrap_or(false)
    }

    /// Each frame, for a moment after the Search tab opened: the Search box takes the focus if
    /// nothing has it yet or a tab button still does (never from anything the user went to).
    pub(crate) fn search_focus_frame(&mut self) {
        if self.search_focus_wait == 0 {
            return;
        }
        if self.view != View::Search {
            self.search_focus_wait = 0;
            return;
        }
        self.search_focus_wait -= 1;
        use crate::bindings::Microsoft::UI::Xaml::{FrameworkElement, UIElement};
        use windows_core::Interface;
        let Ok(root) = self.root.cast::<UIElement>() else { return };
        let name = crate::menu::focused(&root).and_then(|f| f.cast::<FrameworkElement>().ok()).and_then(|f| f.Name().ok()).map(|n| n.to_string_lossy());
        // a menu title holds it when the window first opens (WinUI's first focus), as long as no
        // menu is open
        let free = match name.as_deref() {
            None => true,
            Some(n) => n.starts_with("Tab") || n.starts_with("Menu") && !crate::menu::any_open(),
        };
        if free && self.search_box_focus_now() {
            crate::bench::note(&format!("search box focused (from {})", name.as_deref().unwrap_or("nothing")));
        }
    }

    /// Ctrl+F: the Search tab, its box focused.
    pub(crate) fn search_focus(&mut self) {
        if self.view != View::Search {
            self.set_view(View::Search);
        }
        self.search_ui_build();
        self.search_box_state();
        self.more_open();
        self.search_box_take_focus();
    }

    /// Enter or a double-click on a result: a file opens with its program, a folder in
    /// Explorer, if it is still there.
    pub(crate) fn search_open(&mut self, path: &std::path::Path) {
        let Ok(m) = std::fs::metadata(path) else {
            text(&self.root, "StatusText", &format!("{} isn't there any more. Scan again to update the results.", path.display()));
            return;
        };
        self.search_note();
        let explorer = std::env::var_os("SystemRoot").map(|w| std::path::PathBuf::from(w).join("explorer.exe")).unwrap_or_else(|| "explorer.exe".into());
        // Explorer opens a folder in a window and a file with its default program
        let _ = std::process::Command::new(explorer).arg(path).spawn();
        text(&self.root, "StatusText", &format!("{} {}", if m.is_dir() { "Opened" } else { "Opening" }, path.display()));
    }

    /// Whether this tap on `row` is a double-click. WinUI's own double-tap is lost when the
    /// results are redrawn between the two clicks (other drives arriving every half second), so
    /// two taps on the same row within the double-click time count too; `gesture` is WinUI's,
    /// which is not counted again when the second tap already was.
    pub(crate) fn tap_is_double(&mut self, row: (usize, usize), gesture: bool) -> bool {
        let window = std::time::Duration::from_millis(crate::win32::double_click_ms());
        let (double, last) = second_tap(self.search.last_tap, row, std::time::Instant::now(), window, gesture);
        self.search.last_tap = Some(last);
        double
    }

    /// Ctrl+Enter or "Show in the Tree" on a result: show it in the tree.
    pub(crate) fn search_reveal(&mut self, n: usize) {
        self.search_note();
        self.set_view(View::Tree);
        self.reveal(n);
    }

    /// How many results [`State::menu_paths`] would give, without building them.
    pub(crate) fn menu_target_count(&self) -> usize {
        let more = &self.search.more;
        if self.view != View::Search {
            self.selected.map_or(0, |_| 1)
        } else if more.sel.is_none() && more.picks.is_empty() {
            self.scan_targets().len()
        } else {
            more.picks.len().max(1)
        }
    }

    /// The full paths of the results the row menu acts on, in the order shown: the scan's picked
    /// rows, or the rows from another drive or a saved scan that are picked (or were right-clicked).
    /// Elsewhere, the selected row.
    pub(crate) fn menu_paths(&self) -> Vec<std::path::PathBuf> {
        if self.view != View::Search {
            return self.selected_path().into_iter().collect();
        }
        let more = &self.search.more;
        if more.sel.is_none() && more.picks.is_empty() {
            let t = self.tree.as_ref();
            return self.scan_targets().iter().filter_map(|&n| t.filter(|t| n < t.nodes.len()).map(|t| t.path_of(n))).collect();
        }
        // a path two places list (saved scans whose roots nest) is one pick: opened, shown and
        // copied once, as Open's limit counts it
        once_each(self.rows.iter().filter_map(|&(n, d)| {
            if d == 0 {
                return None;
            }
            let (k, id) = (d - 1, n);
            let (ix, i) = more.item(k, id)?;
            let p = ix.path_of(i);
            crate::search_delete::counts(more.sel, &more.picks, (k, id), &p).then_some(p)
        }))
    }

    /// The scan's nodes Delete, Open, Show in Explorer and Copy Path act on in Search: the picked
    /// rows that are listed, and the map's tile the menu was opened on. One rule for all of them.
    pub(crate) fn scan_targets(&self) -> Vec<usize> {
        scan_targets(&self.rows, &self.marked, self.selected, self.search.tile)
    }

    /// Whether `marked` or `selected` hold a scan node that is not one of [`State::scan_targets`]
    /// (picked under an earlier list, or left behind by a rescan): Delete then refuses.
    pub(crate) fn scan_picks_hidden(&self) -> bool {
        picks_hidden(&self.scan_targets(), &self.marked)
    }

    /// Picks that are not rows of the list now are dropped (a new list, the keyboard coming down
    /// from the box), so nothing picked is out of sight.
    pub(crate) fn prune_marked(&mut self) {
        if self.view != View::Search {
            return;
        }
        prune_marked(&self.rows, &mut self.marked);
    }

    /// "Use as filter": the words go to the filter box (which narrows the whole analysis).
    pub(crate) fn search_to_filter(&mut self) {
        let f = match filter_word(&self.search.query) {
            Ok(f) => f,
            Err(why) => {
                text(&self.root, "SearchInfo", &why);
                return;
            }
        };
        self.set_filter(&f);
        self.set_view(View::Files);
    }
}

#[cfg(test)]
mod filter_tests {
    /// Astra R01b: the three ways a filter reaches the Filter box (Search's "Use as filter", the
    /// AI chat, and the MCP set_filter tool) all go through `State::set_filter`, which applies
    /// it itself. Setting the box's text and waiting for its TextChanged left the filter shown
    /// but not applied whenever the box was collapsed (it is, on the Search tab): a collapsed
    /// TextBox doesn't raise TextChanged.
    #[test]
    fn every_filter_goes_through_the_one_setter() {
        let sources = [
            ("search.rs", include_str!("search.rs")),
            ("advisor.rs", include_str!("advisor.rs")),
            ("state.rs", include_str!("state.rs")),
            ("commands.rs", include_str!("commands.rs")),
            ("main.rs", include_str!("main.rs")),
            ("search_box.rs", include_str!("search_box.rs")),
            ("search_query.rs", include_str!("../../sprawl-shell/src/search_query.rs")),
        ];
        let mut setters = 0;
        for (name, src) in sources {
            // only the setter writes the box's text (the dev `field=` step writes any box by name)
            for (at, _) in src.match_indices("\"FilterBox\")") {
                let line = &src[src[..at].rfind('\n').map_or(0, |i| i + 1)..];
                let line = &line[..line.find('\n').unwrap_or(line.len())];
                let next = &src[at..(at + 200).min(src.len())];
                if next.contains("SetText") {
                    assert!(name == "state.rs" && line.contains("let Ok(b)"), "{name}: the Filter box's text is set outside State::set_filter: {line}");
                    setters += 1;
                }
            }
        }
        assert_eq!(setters, 1, "State::set_filter");
        let search = include_str!("search.rs");
        let advisor = include_str!("advisor.rs");
        let after = |src: &'static str, what: &str, room: usize| -> &'static str {
            let at = src.find(what).unwrap_or_else(|| panic!("{what}"));
            &src[at..(at + room).min(src.len())]
        };
        assert!(after(search, "fn search_to_filter", 400).contains("self.set_filter(&f)"), "Use as filter");
        assert!(after(advisor, "ChatMsg::Event(ChatEvent::Filter(f))", 200).contains("self.set_filter(&f)"), "the AI chat");
        assert!(after(advisor, "for f in crate::bridge::take_filters(", 200).contains("self.set_filter(&f)"), "MCP set_filter");
    }
}

#[cfg(test)]
mod col_tests {
    use super::{COLS, COL_KEYS, COL_MENU};

    #[test]
    fn the_menu_lists_every_column_but_name() {
        assert_eq!(COL_KEYS.len(), COLS.len());
        assert_eq!(COL_MENU.iter().map(|m| m.2).collect::<Vec<_>>(), [1, 2, 3, 4]);
    }
}

/// `paths` in order, each path (as picks key it) once.
pub(crate) fn once_each(paths: impl Iterator<Item = std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    let mut seen = std::collections::HashSet::new();
    paths.filter(|p| seen.insert(crate::search_delete::key(p))).collect()
}

#[cfg(test)]
mod menu_tests {
    use super::{item_applies, once_each, SCAN_ONLY};

    /// Two saved scans whose roots nest both list D:\Games\x.iso: the menu opens it once.
    #[test]
    fn a_path_two_places_list_is_one_target() {
        use std::path::PathBuf;
        let ps = [r"D:\Games\x.iso", r"D:\a.txt", r"D:\Games\x.iso", r"d:\games\X.ISO"].map(PathBuf::from);
        let out = once_each(ps.into_iter());
        assert_eq!(out.len(), 2, "{out:?}");
        assert_eq!(out[0], PathBuf::from(r"D:\Games\x.iso"));
        assert_eq!(out[1], PathBuf::from(r"D:\a.txt"));
    }

    /// Every row of the right-click menu is in one list or the other: a new item has to choose
    /// whether it works by path or needs the scan on screen.
    #[test]
    fn every_row_menu_item_is_known_here() {
        for &(item, _) in crate::ROW_MENU {
            match item {
                "cOverwrite" => assert!(!item_applies(item, true)),
                "cOpen" | "cExplore" | "cCmd" | "cCopyPath" | "cDelete" | "cDeleteForever" | "cShell" | "cScan" => assert!(item_applies(item, false), "{item}"),
                _ => assert!(SCAN_ONLY.iter().any(|&(n, _, _)| n == item), "{item} is neither by path nor listed as scan-only"),
            }
        }
    }
}
