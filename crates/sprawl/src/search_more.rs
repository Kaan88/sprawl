//! The Search tab beyond the scan: other fixed drives the user switches on (read from the MFT
//! as administrator, else folder by folder), and saved scans of places no drive read covers.
//! Their matches sit in the same list as the scan's.
//!
//! What was read is kept as a [`CompactIndex`] (names, sizes, times; no [`sprawl_core::Tree`]):
//! its item ids are its own, not node numbers of the scan on screen. A row from here is
//! `(id, place + 1)` and is never put in `selected` or `marked`, never looked up in `self.tree`,
//! and gets the table's row menu (the items that need the scan on screen shown, off). Several can
//! be picked (`picks`, keyed by the row's full path, so a re-sort can't move a pick to another
//! item) and deleted by path: see `search_delete.rs`, which checks each item on the disk as it is
//! now instead of against a scan. Places live in slots that are never reused, so a row's place
//! number always means the same place (or none, once it is gone).

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Instant;

use sprawl_core::compact::{CompactIndex, SortBy};
use sprawl_core::search::Query;

use crate::bindings::Microsoft::UI::Xaml::Controls::Border;
use crate::bindings::Microsoft::UI::Xaml::Controls::Primitives::ButtonBase;
use crate::bindings::Microsoft::UI::Xaml::{FrameworkElement, UIElement, Visibility};
use crate::format::{fmt_time, thousands};
use crate::menu::{Item, Row};
pub(crate) use crate::search_places::{norm, within, Place};
use crate::search_places::{covered, current_root, offered_drives, saved_scans, search_places, set_list, sort_and_cap, CappedHits, Places};
use crate::search_reads::{can_search, places_searched};
use crate::state::{find, keep, load, with, State, View};
use crate::ui;

/// (places gen, query, sort, every slot's matches sorted, the first MAX_HITS merged, total)
type Found = (u64, String, (usize, bool), Option<CappedHits>);

#[derive(Default)]
pub(crate) struct More {
    pub(crate) scope: Places,
    /// Bumped when places change.
    pub(crate) gen: u64,
    running: Option<Receiver<Found>>,
    /// Every slot's matches (what the scan on screen covers left out), in `hits_sort` order:
    /// the cap is taken from them again when the sort changes.
    all: Arc<Vec<Vec<u32>>>,
    /// (place, id) in the Search sort order, at most MAX_HITS; and how many there were.
    pub(crate) hits: Vec<(usize, usize)>,
    pub(crate) total: usize,
    hits_gen: u64,
    hits_query: String,
    hits_sort: (usize, bool),
    resorting: Option<Receiver<Found>>,
    /// The row from another drive that is picked (place, id): the one the keyboard is on.
    pub(crate) sel: Option<(usize, usize)>,
    /// The rows picked with Ctrl/Shift, by full path (never mixed with the scan's `marked`).
    pub(crate) picks: crate::search_delete::Picks,
    /// A Delete measuring its folders before it asks.
    pub(crate) prep: Option<crate::search_delete::Prep>,
    /// When the strip last showed the reading progress.
    drawn: Option<Instant>,
    /// The drive toggles and the strip as built: while they stay the same only texts change,
    /// so buttons don't move or flicker.
    toggles_shape: String,
    strip_shape: String,
}

impl More {
    /// The page was made again (the theme changed): the strip and the toggles are built again.
    pub(crate) fn restyle(&mut self) {
        self.toggles_shape.clear();
        self.strip_shape.clear();
    }

    /// The matches for the places as they are now (none while they changed under them).
    pub(crate) fn current_hits(&self) -> &[(usize, usize)] {
        if self.hits_gen == self.gen {
            &self.hits
        } else {
            &[]
        }
    }

    pub(crate) fn place(&self, k: usize) -> Option<&Place> {
        self.scope.place(k)
    }

    /// Place `k` and its item `id`, if both still exist.
    pub(crate) fn item(&self, k: usize, id: usize) -> Option<(&CompactIndex, u32)> {
        self.scope.item(k, id)
    }

    /// Items in every place (their roots not counted).
    pub(crate) fn items_searched(&self) -> u64 {
        self.scope.items_searched()
    }

    /// Other drives' rows are being sorted again after a sort change.
    pub(crate) fn is_resorting(&self) -> bool {
        self.resorting.is_some()
    }

    /// The other drives switched on, `D:` style.
    pub(crate) fn on_list(&self) -> Vec<String> {
        self.scope.on_list()
    }

    pub(crate) fn is_reading(&self) -> bool {
        self.scope.is_reading()
    }

    /// The drives and saved scans being read now, by name (for the activity indicator).
    pub(crate) fn reading_now(&self) -> Vec<String> {
        self.scope.reading_now()
    }

    /// Matches from other drives being sorted again on a worker.
    pub(crate) fn sorting_now(&self) -> bool {
        self.resorting.is_some()
    }

    pub(crate) fn has_places(&self) -> bool {
        self.scope.has_places()
    }

    /// Nothing is picked and the keyboard is on no row from here.
    pub(crate) fn drop_picks(&mut self) {
        self.sel = None;
        self.picks.clear();
    }

    /// Drop the picks (and the keyboard's row) that are not among the listed matches any more;
    /// how many picks went.
    pub(crate) fn prune_picks(&mut self) -> usize {
        let listed: std::collections::HashSet<(usize, usize)> = self.hits.iter().copied().collect();
        if self.sel.is_some_and(|s| !listed.contains(&s)) {
            self.sel = None;
        }
        self.picks.retain(|p| listed.contains(&(p.place, p.id)))
    }

    /// The places changed: matches and the picked row are for the old ones.
    fn bump(&mut self) {
        self.gen += 1;
        self.sel = None;
        self.picks.clear();
        self.resorting = None;
    }
}

/// The Search column as a compact index sorts.
pub(crate) fn sort_by(col: usize) -> SortBy {
    match crate::search::COLS[col.min(crate::search::COLS.len() - 1)].key() {
        crate::tables::Key::Name => SortBy::Name,
        crate::tables::Key::Modified => SortBy::Modified,
        crate::tables::Key::Folder => SortBy::Folder,
        _ => SortBy::Size,
    }
}

/// Reconcile the data already held by Search before starting new work. Dropping a saved
/// scan's receiver ensures an old load cannot publish after a scope change.
fn reconcile_scope(m: &mut More, on: BTreeSet<String>, off: BTreeSet<String>) {
    // the drives switched off are dropped, then the scope reset (`Places::reconcile`, shared)
    let bump = m.scope.reconcile(on, off);
    m.running = None;
    m.hits.clear();
    m.all = Arc::new(Vec::new());
    m.total = 0;
    if bump {
        m.bump();
    }
}

impl State {
    fn current_root(&self) -> Option<String> {
        current_root(self.tree.as_deref())
    }

    /// The fixed drives (removable and network ones are not offered).
    fn fixed_drives() -> Vec<String> {
        crate::win32::drives().into_iter().filter(|d| d.kind == 3).map(|d| d.root).collect()
    }

    /// The fixed drives, for Settings.
    pub(crate) fn fixed_drives_pub() -> Vec<String> {
        Self::fixed_drives()
    }

    /// The Settings dialog and the Search menu both reconcile the same live scope.
    pub(crate) fn more_settings_changed(&mut self) {
        let on = set_list(self.settings.get("searchDrivesOn").unwrap_or(""));
        let off = set_list(self.settings.get("searchDrivesOff").unwrap_or(""));
        self.search.more.scope.mark_scope_remembered();
        reconcile_scope(&mut self.search.more, on, off);
        self.search.stamp += 1;
        self.cancel_prep();
        if self.view == crate::state::View::Search && !crate::settings::read_only() {
            self.more_open();
            self.search_run();
        }
    }

    /// The tab opened: read the drives switched on, and load the saved scans (once a session)
    /// that the current scan and those drives don't cover.
    pub(crate) fn more_open(&mut self) {
        if crate::settings::read_only() { return; }
        self.search.more.scope.initialize_scope(|| {
            let on = set_list(self.settings.get("searchDrivesOn").unwrap_or(""));
            let off = set_list(self.settings.get("searchDrivesOff").unwrap_or(""));
            (on, off)
        });
        self.more_forget_covered();
        self.more_all_drives();
        let count = sprawl_advisor::tuning::get(&sprawl_advisor::tuning::SEARCH_SNAPSHOTS) as usize;
        if !self.search.more.scope.try_saved_scans(self.settings.bool("snapshots"), count) {
            self.render_more();
            return;
        }
        let Some(base) = sprawl_advisor::history::base_dir() else { return };
        let cur = self.current_root();
        let newest = saved_scans(sprawl_advisor::history::list(&base), cur.as_deref(), self.search.more.scope.drives_on(), count);
        self.search.more.scope.read_saved(newest);
        self.render_more();
    }

    fn more_all_drives(&mut self) {
        let cur = self.current_root();
        let m = &self.search.more;
        let want = m.scope.drives_to_read(&Self::fixed_drives(), cur.as_deref());
        for d in want {
            self.more_read(d);
        }
    }

    /// Read drive `root` (again): the place it had stays searchable until the new one arrives.
    fn more_read(&mut self, root: String) {
        if !self.search.more.scope.read_drive(root) {
            return;
        }
        self.render_more();
    }

    /// A drive toggle: switched on, it is read; switched off, its read stops (what it would
    /// have found is dropped) and its place goes.
    pub(crate) fn more_drive(&mut self, letter: char) {
        if crate::settings::read_only() { return; }
        let root = format!("{letter}:\\");
        let (on, off) = self.search.more.scope.toggle_drive(root);
        let mut staged = self.settings.clone();
        staged.set("searchDrivesOn", on.into_iter().collect::<Vec<_>>().join(","));
        staged.set("searchDrivesOff", off.into_iter().collect::<Vec<_>>().join(","));
        match staged.save() {
            Ok(()) => { self.settings = staged; self.more_settings_changed(); }
            Err(e) => crate::state::text(&self.root, "SearchInfo", &format!("Couldn't save Search scope: {e}")),
        }
    }

    /// Read a drive again (Refresh, or Try again after a failure).
    pub(crate) fn more_refresh(&mut self, root: String) {
        if self.search.more.scope.drives_on().contains(&root) {
            self.more_read(root);
        }
    }

    /// A scan replaced the tree: saved scans it now covers go (they would only repeat it,
    /// older). A whole drive read now still adds the rest of the volume.
    pub(crate) fn more_forget_covered(&mut self) {
        let Some(cur) = self.current_root() else { return };
        let m = &mut self.search.more;
        if m.scope.forget_covered(&cur) {
            m.bump();
            self.search.stamp += 1;
        }
    }

    /// Search the places for the current words (called with the main search).
    pub(crate) fn more_run(&mut self, cancel: Arc<AtomicBool>) {
        let cur = self.current_root();
        let m = &mut self.search.more;
        m.running = None;
        m.resorting = None;
        let q = Query::parse(&self.search.reads.plain);
        // `dc:`/`da:` read each match's own time, which only the scan on screen can do: other
        // drives and saved scans are not searched at all for such a query (see search_reads::places_searched)
        if !can_search(&q, &self.search.reads)
            || !places_searched(&self.search.reads.dates)
            || !m.has_places()
        {
            m.hits.clear();
            m.all = Arc::new(Vec::new());
            m.total = 0;
            m.hits_gen = m.gen;
            m.hits_query = self.search.query.clone();
            // nothing is listed now: nothing is picked
            m.drop_picks();
            self.cancel_prep();
            self.render_more();
            return;
        }
        let places = m.scope.slots().to_vec();
        let gone = m.scope.gone_ranges().to_vec();
        let gen = m.gen;
        let text_q = self.search.query.clone();
        let sort = self.search.sort;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = search_places(&places, &gone, cur.as_deref(), &q, (sort_by(sort.0), sort.1), &cancel);
            let _ = tx.send((gen, text_q, sort, r));
        });
        m.running = Some(rx);
    }

    /// Each frame: places that arrived, results that arrived.
    pub(crate) fn more_poll(&mut self) {
        let mut changed = false;
        let mut i = 0;
        while i < self.search.more.scope.pending_reads() {
            let m = &mut self.search.more;
            if m.scope.poll_reading(i) {
                m.bump();
                changed = true;
            } else {
                i += 1;
            }
        }
        if changed {
            self.cancel_prep();
            self.search.stamp += 1;
            self.more_forget_covered();
            // a drive that finished reading only matters to a query that searches it: `dc:`/`da:`
            // search the scan on screen, and re-running would read every match's time again
            if self.view == View::Search && places_searched(&self.search.reads.dates) {
                self.search_run();
            }
            self.render_more();
        } else if self.search.more.is_reading() && self.view == View::Search && self.search.more.drawn.is_none_or(|t| t.elapsed().as_millis() > 500) {
            // the counts going up
            self.render_more();
        }
        for which in [false, true] {
            let m = &self.search.more;
            let rx = if which { &m.resorting } else { &m.running };
            let Some(Ok((gen, q, sort, r))) = rx.as_ref().map(|rx| rx.try_recv()) else { continue };
            let m = &mut self.search.more;
            if which {
                m.resorting = None;
            } else {
                m.running = None;
            }
            if let Some((all, hits, total)) = r.filter(|_| gen == m.gen && q == self.search.query) {
                m.all = Arc::new(all);
                m.hits = hits;
                m.total = total;
                m.hits_gen = gen;
                m.hits_query = q;
                m.hits_sort = sort;
                let mut dropped = 0;
                if !which {
                    // a new list of results: what was picked is for the old one (a re-sort
                    // keeps the picks, which are by path)
                    m.sel = None;
                    m.picks.clear();
                } else {
                    // a re-sort takes the cap again: a pick the new order cut off is not on the
                    // list any more, so it is not picked any more
                    dropped = m.prune_picks();
                }
                // a Delete still measuring went with the picks it was for
                if !which || dropped > 0 {
                    self.cancel_prep();
                }
                if sort != self.search.sort {
                    self.more_sort();
                }
                self.search.stamp += 1;
                if self.view == View::Search {
                    self.refresh_rows();
                    // the scan's own rows may still be sorting
                    let info = if self.search.sorting.is_some() {
                        "Sorting...".to_string()
                    } else if dropped > 0 {
                        format!("{} picked result{} left the list when it was sorted again (it lists only the first {} from other drives)", thousands(dropped as u64), if dropped == 1 { "" } else { "s" }, thousands(self.search.more.hits.len() as u64))
                    } else {
                        self.search_count()
                    };
                    crate::state::text(&self.root, "SearchInfo", &info);
                }
            }
        }
    }

    /// The sort changed (a click on a column): the matches from other drives are sorted again
    /// and the first MAX_HITS taken again in the new order, on a worker.
    pub(crate) fn more_sort(&mut self) {
        let sort = self.search.sort;
        let m = &mut self.search.more;
        if m.hits_gen != m.gen || m.hits_query != self.search.query || m.hits_sort == sort || m.all.is_empty() {
            return;
        }
        let places = m.scope.slots().to_vec();
        let all = m.all.clone();
        let (gen, q, total) = (m.gen, m.hits_query.clone(), m.total);
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = sort_and_cap(&places, (*all).clone(), (sort_by(sort.0), sort.1), &AtomicBool::new(false)).map(|(all, shown)| (all, shown, total));
            let _ = tx.send((gen, q, sort, r));
        });
        m.resorting = Some(rx);
        if self.view == View::Search {
            crate::state::text(&self.root, "SearchInfo", "Sorting...");
        }
    }

    /// A click on a row from another drive (the table's row `row`): picked (never part of the
    /// scan's picks); Ctrl adds or takes away a row, Shift picks the run from the row the
    /// keyboard is on; a double-click opens it (a file with its program, a folder in Explorer).
    pub(crate) fn more_tapped(&mut self, row: usize, k: usize, id: usize, double: bool) {
        if self.search.more.item(k, id).is_none() {
            return;
        }
        let (ctrl, shift) = if double { (false, false) } else { crate::win32::ctrl_shift_down() };
        let before = self.search.more.sel;
        // the scan's rows and these never share a pick
        self.selected = None;
        self.marked.clear();
        if shift {
            let from = before.and_then(|(p, n)| self.rows.iter().position(|r| r.1 == p + 1 && r.0 == n)).unwrap_or(row);
            self.more_pick_run(from.min(row), from.max(row));
            self.search.more.sel = Some((k, id));
        } else if ctrl {
            if self.search.more.picks.is_empty() {
                if let Some((p, n)) = before {
                    self.more_pick(p, n);
                }
            }
            let now = self.search.more.item(k, id).map(|(ix, i)| ix.path_of(i)).map(|p| crate::search_delete::key(&p)).unwrap_or_default();
            if self.search.more.picks.contains_key(&now) {
                self.search.more.picks.remove(&now);
            } else {
                self.more_pick(k, id);
            }
            self.search.more.sel = Some((k, id));
        } else {
            self.search.more.picks.clear();
            self.search.more.sel = Some((k, id));
        }
        if ctrl || shift {
            self.more_picked_note();
            self.focus_main();
            self.refresh_rows();
            return;
        }
        if double {
            self.more_command('O', k, id);
        } else {
            self.more_show_path(k, id);
        }
        self.focus_main();
        self.refresh_rows();
    }

    /// Pick the item `id` of place `k`, by its full path, with what the row shows of it (size,
    /// date, file or folder): a Delete holds it to that. False when it is not an item or the
    /// picks are full.
    pub(crate) fn more_pick(&mut self, k: usize, id: usize) -> bool {
        let m = &self.search.more;
        let Some((ix, i)) = m.item(k, id) else { return false };
        let pick = crate::search_delete::Pick::of(ix, i, k, id, m.gen);
        self.search.more.picks.add(pick)
    }

    /// Pick every row from other drives among the table's rows `a..=b`.
    pub(crate) fn more_pick_run(&mut self, a: usize, b: usize) {
        let run: Vec<(usize, usize)> = self.rows[a.min(self.rows.len())..(b + 1).min(self.rows.len())].iter().filter(|r| r.1 > 0).map(|r| (r.1 - 1, r.0)).collect();
        for (k, id) in run {
            if !self.more_pick(k, id) {
                break;
            }
        }
    }

    /// Say how many are picked (and that the picks are full).
    pub(crate) fn more_picked_note(&self) {
        // (only the picks: the row the keyboard is on counts only when nothing is picked, and
        // then there is nothing to say)
        let n = self.search.more.picks.len();
        let full = if n >= crate::search_delete::MAX_PICKS { format!(" (the most Sprawl picks at once: {})", crate::search_delete::MAX_PICKS) } else { String::new() };
        let note = match n {
            0 => String::new(),
            1 => format!("1 result picked{full}"),
            n => format!("{} results picked{full}", thousands(n as u64)),
        };
        crate::state::text(&self.root, "SearchInfo", &if note.is_empty() { self.search_count() } else { note });
    }

    /// Paths a Delete went through: those no longer on the disk leave the results (and every
    /// later search). A folder that is still there, even if only part of it went, stays.
    pub(crate) fn more_forget_deleted(&mut self, paths: &[std::path::PathBuf]) {
        let mut any = false;
        for path in paths {
            if !matches!(std::fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
                continue;
            }
            let cur = norm(path);
            let m = &mut self.search.more;
            for k in 0..m.scope.slots().len() {
                let Some(r) = m.place(k).and_then(|p| covered(&p.ix, &cur)) else { continue };
                // (a root is never an item of its own to delete: covered() of a drive root is all)
                if r.len() == m.place(k).map_or(0, |p| p.ix.len()) {
                    continue;
                }
                let r2 = r.clone();
                let all = Arc::make_mut(&mut m.all);
                if let Some(list) = all.get_mut(k) {
                    list.retain(|id| !r2.contains(id));
                }
                m.hits.retain(|&(pk, id)| !(pk == k && r.contains(&(id as u32))));
                any |= m.scope.record_gone(k, r);
            }
        }
        if !any {
            return;
        }
        let m = &mut self.search.more;
        m.total = m.all.iter().map(Vec::len).sum();
        m.sel = None;
        m.picks.clear();
        self.search.stamp += 1;
        if self.view == View::Search {
            self.refresh_rows();
            let info = self.search_count();
            crate::state::text(&self.root, "SearchInfo", &info);
        }
    }

    /// The full path of a row from another drive, under the table.
    pub(crate) fn more_show_path(&self, k: usize, id: usize) {
        if let Some((ix, i)) = self.search.more.item(k, id) {
            let p = &self.search.more.place(k);
            let when = p.map(|p| p.as_of.unwrap_or(p.read_at)).map(fmt_time).unwrap_or_default();
            crate::state::text(&self.root, "FootLeft", &format!("{}   -   {}   (read {when})", ix.path_of(i).display(), self.size(ix.size(i))));
        }
    }

    /// A row from another drive, in the same columns as the scan's.
    pub(crate) fn more_row(&self, row: usize, k: usize, id: usize) -> String {
        let Some(p) = self.search.more.place(k) else { return String::new() };
        let Some((ix, i)) = self.search.more.item(k, id) else { return String::new() };
        let name = ix.name(i);
        let full = ix.path_of(i).display().to_string();
        let picked = crate::search_delete::counts(self.search.more.sel, &self.search.more.picks, (k, id), Path::new(&full));
        let (bg, sel_bar) = (self.row_bg(row, picked), crate::tables::row_bar(picked));
        let folder = ix.parent(i).map(|q| ix.path_of(q).display().to_string()).unwrap_or_default();
        let ext = name.rsplit_once('.').filter(|(a, b)| !a.is_empty() && !b.is_empty()).map(|(_, e)| e.to_lowercase()).unwrap_or_default();
        let (glyph, gc) = if ix.is_dir(i) { ("&#xE8B7;", crate::tokens::refer("folder")) } else { ("&#xE7C3;", self.ext_colour_hex(&ext)) };
        let saved = match p.as_of {
            Some(t) => format!(
                r##"<Border Background="{{$warnwash}}" CornerRadius="{{$rc3}}" Padding="5,0" VerticalAlignment="Center" ToolTipService.ToolTip="From a saved scan: how it was then, not checked now"><TextBlock Text="saved {}" FontSize="{{$fs11}}" Foreground="{{$warn}}"/></Border>"##,
                ui::esc(&fmt_time(t))
            ),
            None => String::new(),
        };
        format!(
            r##"<Grid Height="{height}" Background="{bg}">{cols}{sel_bar}<Grid Margin="10,0,0,0" ColumnSpacing="8" ToolTipService.ToolTip="{full}" Background="Transparent"><Grid.ColumnDefinitions><ColumnDefinition Width="Auto"/><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions><FontIcon Glyph="{glyph}" FontSize="{{$fs13}}" Foreground="{gc}"/><TextBlock Grid.Column="1" VerticalAlignment="Center" FontSize="{{$fs12}}" TextTrimming="CharacterEllipsis">{runs}</TextBlock><Border Grid.Column="2" VerticalAlignment="Center">{saved}</Border></Grid>{c1}{c2}{c3}<TextBlock Grid.Column="4" Visibility="{fv}" Text="{short}" FontSize="{{$fs12}}" Foreground="{{$text3}}" VerticalAlignment="Center" Margin="10,0" TextTrimming="CharacterEllipsis" ToolTipService.ToolTip="{folder}"/></Grid>"##,
            height = crate::state::row_height(),
            short = ui::esc(&crate::format::mid_path(&folder, self.tables.folder_chars)),
            cols = crate::tables::col_defs(&self.search_cols()),
            runs = self.name_runs(&name),
            fv = if self.search_col_shown(4) { "Visible" } else { "Collapsed" },
            c1 = if self.search_col_shown(1) { crate::tables::cell(1, &self.size(ix.size(i))) } else { String::new() },
            c2 = if self.search_col_shown(2) { crate::tables::cell(2, "") } else { String::new() },
            c3 = if self.search_col_shown(3) { crate::tables::cell(3, &ix.modified(i).map(fmt_time).unwrap_or_default()) } else { String::new() },
            folder = ui::esc(&folder),
            full = ui::esc(&full),
        )
    }

    pub(crate) fn more_command(&mut self, kind: char, k: usize, id: usize) {
        let Some(path) = self.search.more.item(k, id).map(|(ix, i)| ix.path_of(i)) else { return };
        match kind {
            'E' => {
                // show it in Explorer if it is still there, else its nearest folder that is
                let target = sprawl_shell::search_logic::nearest_existing_path(&path, Path::exists);
                match target {
                    Some(t) if t == path => {
                        crate::win32::reveal(t);
                    }
                    Some(t) => {
                        crate::win32::reveal(t);
                        crate::state::text(&self.root, "SearchInfo", "That is gone now; its nearest folder is open.");
                    }
                    None => crate::state::text(&self.root, "SearchInfo", "That path is gone."),
                }
            }
            'O' => self.search_open(&path),
            // a row from another drive: not part of the scan on screen, nothing to read again
            'W' => self.shell_menu(path, false),
            _ => {}
        }
    }

    /// The drive toggles beside the chips, and the strip under the results: what is included,
    /// when each drive was read (with Refresh), what is being read or failed, and what is not.
    pub(crate) fn render_more(&mut self) {
        crate::bench::note("search drives panel drawn");
        self.render_drive_toggles();
        let Ok(host) = find::<Border>(&self.root, "SearchMore") else { return };
        let cur = self.current_root();
        let offer = offered_drives(Self::fixed_drives(), cur.as_deref());
        self.search.more.drawn = Some(Instant::now());
        let m = &self.search.more;
        let (entries, note) = m.scope.strip(self.tree.as_deref(), &offer);
        if entries.is_empty() && offer.is_empty() {
            let _ = host.cast::<UIElement>().and_then(|u| u.SetVisibility(Visibility::Collapsed));
            return;
        }
        let shape = entries.iter().map(|e| format!("{}|{}", e.0, e.2.as_deref().unwrap_or(""))).collect::<Vec<_>>().join(";");
        let built = host.Child().ok().and_then(|c| c.cast::<FrameworkElement>().ok());
        if let Some(fe) = built.filter(|_| shape == self.search.more.strip_shape) {
            for (i, e) in entries.iter().enumerate() {
                crate::state::text(&fe, &format!("SxE{i}"), &e.1);
            }
            crate::state::text(&fe, "SxNote", &note);
            let _ = host.cast::<UIElement>().and_then(|u| u.SetVisibility(Visibility::Visible));
            return;
        }
        let mut x = format!(r##"<StackPanel {} Spacing="2" Padding="8,4,8,6">"##, ui::NS);
        for (i, (kind, line, drive)) in entries.iter().enumerate() {
            let (glyph, colour) = match *kind {
                "scan" => ("&#xE8B7;", crate::tokens::refer("text2")),
                "saved" => ("&#xE81C;", crate::tokens::refer("warn")),
                "failed" => ("&#xE783;", crate::tokens::refer("fail")),
                _ => ("&#xEDA2;", crate::tokens::refer("text2")),
            };
            x += r##"<StackPanel Orientation="Horizontal" Spacing="8">"##;
            if matches!(*kind, "reading" | "rereading") {
                x += r##"<ProgressRing IsActive="True" Width="12" Height="12" MinWidth="0" MinHeight="0" VerticalAlignment="Center"/>"##;
            } else {
                x += &format!(r##"<FontIcon Glyph="{glyph}" FontSize="{{$fs12}}" Foreground="{colour}" VerticalAlignment="Center"/>"##);
            }
            x += &format!(r##"<TextBlock x:Name="SxE{i}" Text="{}" {} FontSize="{{$fs12}}" Foreground="{{$text3}}" VerticalAlignment="Center" TextTrimming="CharacterEllipsis" MaxWidth="700"/>"##, ui::esc(line), crate::look::NUM);
            if drive.is_some() && *kind != "rereading" {
                let label = if *kind == "failed" { "Try again" } else { "Refresh" };
                x += &format!(r##"<Button x:Name="SxR{i}" Content="{label}" FontSize="{{$fs11}}" Padding="8,1" ToolTipService.ToolTip="Read this drive again: new files show, deleted ones go"/>"##);
            }
            if *kind == "rereading" {
                x += r##"<TextBlock Text="reading again..." FontSize="{$fs12}" Foreground="{$faint}" VerticalAlignment="Center"/>"##;
            }
            x += "</StackPanel>";
        }
        x += &format!(r##"<TextBlock x:Name="SxNote" Text="{}" FontSize="{{$fs11}}" Foreground="{{$faint}}" TextWrapping="Wrap"/>"##, ui::esc(&note));
        x += "</StackPanel>";
        let Ok(content) = load::<UIElement>(&x) else { return };
        let _ = host.SetChild(&content);
        self.search.more.strip_shape = shape;
        let _ = host.cast::<UIElement>().and_then(|u| u.SetVisibility(Visibility::Visible));
        let Ok(fe) = content.cast::<FrameworkElement>() else { return };
        for (i, (_, _, drive)) in entries.into_iter().enumerate() {
            let Some(d) = drive else { continue };
            if let Ok(b) = find::<ButtonBase>(&fe, &format!("SxR{i}")) {
                if let Ok(t) = b.Click(move |_, _| {
                    let d = d.clone();
                    with(|s| s.more_refresh(d));
                }) {
                    keep(t);
                }
            }
        }
    }

    /// "Search in: this scan + D:" beside the chips: its menu switches each fixed drive (not
    /// the scan's own) on or off.
    fn render_drive_toggles(&mut self) {
        let Ok(host) = find::<Border>(&self.root, "SearchDrives") else { return };
        let cur = self.current_root();
        let offer = offered_drives(Self::fixed_drives(), cur.as_deref());
        let m = &self.search.more;
        let shape = offer.iter().map(|d| format!("{d}{}", m.scope.drives_on().contains(d))).collect::<Vec<_>>().join(",") + if self.tree.is_some() { ";scan" } else { "" };
        if shape == m.toggles_shape && host.Child().is_ok() {
            return;
        }
        let label = m.scope.drive_label(&offer, self.tree.is_some());
        // drawn and run as every menu (menu.rs); a drive's check is its click's to flip
        let mut rows = Vec::new();
        if self.tree.is_some() {
            rows.push(Row::Item(Item::new("", "This scan: always searched").off(true)));
            rows.push(Row::Sep);
        }
        for d in &offer {
            let letter = d.chars().next().unwrap_or('C');
            rows.push(Row::Toggle {
                name: format!("SxD{letter}"),
                text: format!("Also drive {letter}:"),
                checked: m.scope.drives_on().contains(d),
                key: String::new(),
                mods: String::new(),
                tip: format!("Search {} too: it is read now and kept in memory until Sprawl closes (remembered for next time). Choose again to leave it out.", ui::esc(d)),
            });
        }
        if offer.is_empty() {
            rows.push(Row::Item(Item::new("", "No other fixed drive to add").off(true)));
        }
        let x = format!(
            r##"<DropDownButton {} x:Name="SxDrives" FontSize="{{$fs12}}" Padding="10,3,6,3" ToolTipService.ToolTip="Where Search looks: this scan, and the other drives you switch on"><TextBlock Text="Search in: {}" FontSize="{{$fs12}}"/><DropDownButton.Flyout>{}</DropDownButton.Flyout></DropDownButton>"##,
            ui::NS,
            ui::esc(&label),
            crate::menu::xaml("SxDrivesFly", "SxDrives", "Bottom", &rows)
        );
        let Ok(content) = load::<UIElement>(&x) else { return };
        let _ = host.SetChild(&content);
        self.search.more.toggles_shape = shape;
        let Ok(fe) = content.cast::<FrameworkElement>() else { return };
        if let Err(e) = crate::menu::bind(&fe, "SxDrivesFly", crate::menu::How::Button) {
            eprintln!("search in: {e:?}");
        }
        // a drive's check, however it is flipped (a click, Enter, Space, a screen reader's
        // Toggle), switches the drive to match it: once, and not at all when it is so already
        for d in &offer {
            let letter = d.chars().next().unwrap_or('C');
            let root = d.clone();
            let _ = crate::menu::on_mark(&fe, &format!("SxD{letter}"), move |on| {
                with(|s| {
                    if s.search.more.scope.drives_on().contains(&root) != on {
                        s.more_drive(letter);
                    }
                });
            });
        }
    }
}

/// Drive `root` switched off: its read, place, failure and picks go. (A scope change drops its
/// drives through `Places::reconcile`; this is the one drive's step, as its test takes it.)
#[cfg(test)]
fn more_drop_drive(m: &mut More, root: &str) {
    if m.scope.drop_drive(root) {
        m.bump();
    }
}

use windows_core::Interface;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search_places::{compact_val, merge_capped};
    use sprawl_core::{Node, Tree};
    use std::time::SystemTime;
    use std::path::PathBuf;

    fn tree(root: &str, names: &[(&str, bool, usize, u64)]) -> Tree {
        let mut nodes = vec![Node { name: root.into(), is_dir: true, ..Default::default() }];
        for &(name, dir, parent, size) in names {
            let i = nodes.len();
            nodes.push(Node { name: name.into(), is_dir: dir, size, parent: Some(parent), ..Default::default() });
            nodes[parent].children.push(i);
        }
        let mut t = Tree { volumes: Vec::new(), root_path: PathBuf::from(root), nodes, errors: 0, method: Default::default() };
        t.compute_totals();
        t
    }

    fn place(t: &Tree, drive: &str) -> Arc<Place> {
        Arc::new(Place { volume: None, ix: Arc::new(CompactIndex::build(t)), as_of: None, read_at: SystemTime::now(), errors: 0, drive: Some(drive.into()) })
    }

    #[test]
    fn search_column_indices_choose_the_order_and_cap() {
        use crate::tables::Key;

        let d = tree("D:\\", &[("a.txt", false, 0, 5), ("b.txt", false, 0, 50), ("z.txt", false, 0, 1), ("Alpha", true, 0, 0), ("Zed", true, 0, 0)]);
        let e = tree("E:\\", &[("c.txt", false, 0, 40), ("y.txt", false, 0, 2), ("Mid", true, 0, 0)]);
        let places = [Some(place(&d, "D:\\")), None, Some(place(&e, "E:\\"))];
        let cancel = AtomicBool::new(false);
        let by = |key| sort_by(crate::search::COLS.iter().position(|c| c.key() == key).unwrap());
        let names = |shown: &[(usize, usize)]| -> Vec<String> { shown.iter().map(|&(k, id)| places[k].as_ref().unwrap().ix.name(id as u32)).collect() };
        let first_two = |all: &[Vec<u32>], key, desc| {
            let by = by(key);
            merge_capped(all, |k, id| places[k].as_ref().map(|p| compact_val(&p.ix, id, by, desc)), desc, 2)
        };
        let files = Query::parse("file:");
        let all = places.iter().map(|p| p.as_ref().map_or_else(Vec::new, |p| p.ix.search(&files, &cancel).unwrap())).collect();

        let (all, shown) = sort_and_cap(&places, all, (by(Key::Size), true), &cancel).unwrap();
        assert_eq!(names(&shown), ["b.txt", "c.txt", "a.txt", "y.txt", "z.txt"]);
        assert_eq!(names(&first_two(&all, Key::Size, true)), ["b.txt", "c.txt"]);
        let (all, _) = sort_and_cap(&places, all, (by(Key::Name), false), &cancel).unwrap();
        assert_eq!(names(&first_two(&all, Key::Name, false)), ["a.txt", "b.txt"]);
        let (_, shown) = sort_and_cap(&places, all, (by(Key::Folder), false), &cancel).unwrap();
        assert_eq!(names(&shown), ["a.txt", "b.txt", "z.txt", "c.txt", "y.txt"]);

        let all = places.iter().map(|p| p.as_ref().map_or_else(Vec::new, |p| (1..p.ix.len() as u32).collect())).collect();
        let (all, shown) = sort_and_cap(&places, all, (by(Key::Name), false), &cancel).unwrap();
        assert_eq!(names(&shown), ["Alpha", "Mid", "Zed", "a.txt", "b.txt", "c.txt", "y.txt", "z.txt"]);
        let (_, shown) = sort_and_cap(&places, all, (by(Key::Name), true), &cancel).unwrap();
        assert_eq!(names(&shown), ["Zed", "Mid", "Alpha", "z.txt", "y.txt", "c.txt", "b.txt", "a.txt"]);
    }

    #[test]
    fn a_scope_change_cancels_removed_drives_and_discards_old_saved_scans() {
        let t = tree("D:\\", &[("one", false, 1, 1)]);
        let mut m = More::default();
        m.scope.initialize_scope(|| (set_list("d:\\,E:\\"), BTreeSet::new()));
        m.scope.push_place_for_test(place(&t, "D:\\"));
        m.scope.push_place_for_test(place(&t, "E:\\"));
        let (tx, rx) = channel();
        let (saved_tx, saved_rx) = channel();
        let progress = sprawl_core::Progress::new();
        m.scope.queue_read_for_test("D".into(), Some("D:\\".into()), Some(progress.clone()), rx);
        m.scope.queue_read_for_test("Saved".into(), None, None, saved_rx);
        assert!(m.scope.try_saved_scans(Some(true), 1));
        reconcile_scope(&mut m, set_list("E:\\"), set_list("D:\\"));
        assert!(progress.is_cancelled() && m.scope.place(0).is_none() && m.scope.place(1).is_some());
        assert!(m.scope.try_saved_scans(Some(true), 1) && !m.scope.is_reading());
        assert!(tx.send(Err("old drive".into())).is_err());
        assert!(saved_tx.send(Err("old snapshot".into())).is_err());
    }

    fn pick(place: usize, id: usize, path: &str) -> crate::search_delete::Pick {
        crate::search_delete::Pick { path: path.into(), is_dir: false, size: 1, secs: None, place, id, gen: 0 }
    }

    #[test]
    fn a_re_sort_that_cuts_the_list_drops_the_picks_it_cut() {
        // A, B, C picked; the new order lists only A and B: C is no longer picked (SRCH finding 1)
        let mut m = More::default();
        m.picks.add(pick(0, 1, r"D:\a"));
        m.picks.add(pick(0, 2, r"D:\b"));
        m.picks.add(pick(0, 3, r"D:\c"));
        m.sel = Some((0, 3));
        m.hits = vec![(0, 1), (0, 2), (0, 9)];
        assert_eq!(m.prune_picks(), 1);
        assert_eq!(m.picks.len(), 2);
        assert!(m.picks.contains_key(&crate::search_delete::key(Path::new(r"D:\a"))) && !m.picks.contains_key(&crate::search_delete::key(Path::new(r"D:\c"))));
        assert_eq!(m.sel, None, "the keyboard's row left the list too");
        // nothing cut: nothing changes
        m.sel = Some((0, 2));
        assert_eq!(m.prune_picks(), 0);
        assert_eq!(m.sel, Some((0, 2)));
        // an emptied or unparsable query lists nothing: nothing stays picked
        m.drop_picks();
        assert!(m.picks.is_empty() && m.sel.is_none());
    }

    #[test]
    fn a_drive_switched_off_while_read_is_dropped() {
        // SRCH-5: switched off mid-read, the read is cancelled and what it sends is dropped
        let mut m = More::default();
        let (tx, rx) = channel();
        let progress = sprawl_core::Progress::new();
        m.scope.queue_read_for_test("D:\\".into(), Some("D:\\".into()), Some(progress.clone()), rx);
        m.scope.initialize_scope(|| (set_list("D:\\"), BTreeSet::new()));
        let t = tree("D:\\", &[("a", false, 0, 1)]);
        m.scope.push_place_for_test(place(&t, "D:\\"));
        m.sel = Some((0, 1));
        let gen = m.gen;
        more_drop_drive(&mut m, "D:\\");
        assert!(progress.is_cancelled());
        assert!(!m.scope.is_reading());
        assert!(m.place(0).is_none(), "its slot is empty, not reused");
        assert!(m.sel.is_none() && m.gen != gen);
        assert!(tx.send(Ok(Place { volume: None, ix: Arc::new(CompactIndex::build(&t)), as_of: None, read_at: SystemTime::now(), errors: 0, drive: Some("D:\\".into()) })).is_err(), "nobody takes the result");
        // a row of a slot that is gone, or an id past its index, is no item
        assert!(m.item(0, 1).is_none());
        m.scope.push_place_for_test(place(&t, "D:\\"));
        assert!(m.item(1, 1).is_some());
        assert!(m.item(1, 99).is_none());
        assert!(m.item(7, 0).is_none());
        assert_eq!(m.items_searched(), 1);
    }
}
