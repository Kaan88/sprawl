//! The window's side of the manual Delete (`deleting.rs`): which rows a Delete takes from where
//! it was asked (the key and File menu on the tab shown, a row menu, a map tile's menu, Search's
//! Delete button, the Advisor's direct Delete), the window as the Delete sees it ([`Scene`]),
//! its events while its card or sheet is up, its wakes, and the close.
//!
//! 1.0.16's `commands.rs` `delete`: Tree View goes by its picks (`tree_pick`); File View and
//! Search go by exactly the rows listed and picked, a stale pick refusing; Search's rows from
//! other drives or saved scans have their own Delete (not in the port yet), so a Delete with any
//! of them deletes nothing and says so.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use mdshared_ui::host::{Button, Cx, Event};
use mdshared_ui::keys::KeyName;
use sprawl_shell::manual_delete::{self as md, Picked};

use crate::deleting::{Btn, Modal, Scene};
use crate::page;
use crate::rowmenu::MapTile;
use crate::tabs::DeleteRows;
use crate::{search_ui, Msg, Next};

impl Next {
    /// The window as a Delete sees it now.
    pub(crate) fn delete_scene(&mut self) -> Scene {
        let kept = self.page.slots.get_mut(page::CLEANERS_TAB).and_then(|s| s.body()).and_then(|b| b.kept_paths()).unwrap_or_default();
        let reads = self.page.slots.iter_mut().any(|s| s.body().is_some_and(|b| b.reads_folders()));
        let file_op = self.page.slots.iter().any(|s| s.file_op_running());
        let sealed = !self.saves || crate::clean_flow::process_sealed();
        let busy = (sealed || self.page.header.job.is_some() || file_op || reads).then(|| md::BUSY.to_string());
        let busy = busy.or_else(|| self.page.date_reading.then(|| md::READING_TIMES.to_string()));
        Scene {
            shown: self.page.shown_tree().cloned(),
            whole: self.page.tree.clone(),
            filtered: self.page.filter_on(),
            began: self.page.began,
            kept,
            busy,
            scan_id: self.page.scan_id,
        }
    }

    /// File > Delete and the Delete key (Shift: for good) on the tab shown (1.0.16's `delete`).
    pub(crate) fn delete_command(&mut self, permanent: bool) {
        match self.page.tab {
            page::SEARCH_TAB => {
                let rows = self.page.target_rows();
                self.delete_search_rows(&rows, permanent);
            }
            page::TREE_TAB | page::FILES_TAB => self.delete_view(self.page.tab, permanent),
            _ => self.refuse("Delete works in Tree View, File View and Search (on rows of this scan)"),
        }
        self.delete_settle();
    }

    /// A Delete of the picks of the view in tab `tab`.
    fn delete_view(&mut self, tab: usize, permanent: bool) {
        let files = tab == page::FILES_TAB;
        let (none, stale) = md::pick_words(files);
        let picked = self.page.slots.get_mut(tab).and_then(|s| s.body()).and_then(|b| b.delete_rows());
        let Some((tree, rows)) = picked else {
            if self.page.tree.is_some() {
                self.refuse(crate::preparing_note(tab));
            }
            return;
        };
        // the view's rows are of the scan on screen, or nothing is taken from them
        if !self.page.shown_tree().is_some_and(|t| Arc::ptr_eq(t, &tree)) {
            self.refuse(crate::preparing_note(tab));
            return;
        }
        let scene = self.delete_scene();
        match rows {
            // Tree View says nothing with nothing picked (as 1.0.16); File View says pick first
            DeleteRows::Nothing if files => self.page.deleting.notice("Not deleted", none),
            DeleteRows::Nothing => {}
            DeleteRows::Stale => self.page.deleting.notice("Not deleted", stale),
            DeleteRows::One(n) => self.page.deleting.one(&scene, n, permanent, Picked::ByHand),
            DeleteRows::Many(nodes) => self.page.deleting.many(&scene, nodes, permanent, Picked::ByHand),
        }
    }

    /// A Delete of Search's results `rows` (the picks, or the keyboard's row): only what is
    /// listed and picked, and only while every one is a row of the scan on screen.
    pub(crate) fn delete_search_rows(&mut self, rows: &[(u32, u32)], permanent: bool) {
        let (none, stale) = md::pick_words(false);
        if rows.is_empty() {
            self.page.said = Some(none.into());
            return;
        }
        // a tick left on a row no longer listed: nothing from an earlier list is deleted
        let listed: std::collections::HashSet<(u32, u32)> = self.page.hits.rows.iter().copied().collect();
        if self.page.picks.iter().any(|r| !listed.contains(r)) {
            self.page.said = Some(stale.into());
            return;
        }
        let nodes: Option<Vec<usize>> = rows.iter().map(|&r| self.page.search_node(r)).collect();
        let Some(nodes) = nodes else {
            self.page.said = Some(search_ui::NOT_HERE_OTHER_DELETE.into());
            return;
        };
        let Some(tree) = self.page.shown_tree().cloned() else { return };
        let set: std::collections::BTreeSet<usize> = nodes.iter().copied().collect();
        // top-most, in the order listed (two rows of one file are one item)
        let top: std::collections::HashSet<usize> = crate::listing::topmost(&tree, &set, None).nodes.into_iter().collect();
        let mut seen = std::collections::HashSet::new();
        let nodes: Vec<usize> = nodes.into_iter().filter(|n| top.contains(n) && seen.insert(*n)).collect();
        let scene = self.delete_scene();
        match nodes.as_slice() {
            [] => self.page.said = Some(none.into()),
            [n] => self.page.deleting.one(&scene, *n, permanent, Picked::ByHand),
            _ => self.page.deleting.many(&scene, nodes, permanent, Picked::ByHand),
        }
    }

    /// A map tile's menu: the tile alone, while its scan is the one on screen.
    pub(crate) fn delete_tile(&mut self, tile: &MapTile, permanent: bool) {
        if !tile.still_shown(self.page.shown_tree()) {
            self.page.said = Some("The scan changed since that menu was opened, so nothing was done.".into());
            return;
        }
        let scene = self.delete_scene();
        self.page.deleting.one(&scene, tile.node, permanent, Picked::ByHand);
        self.delete_settle();
    }

    /// The Advisor's direct "Delete..." of the finding at `path`, its row node `node`.
    pub(crate) fn delete_advisor(&mut self, node: usize, path: &Path) {
        let scene = self.delete_scene();
        self.page.deleting.advisor(&scene, node, path);
        self.delete_settle();
    }

    /// After anything the Delete did: its footer words shown, and the Cleaners tab told whether
    /// a Delete runs (no clean-up or uncompress starts meanwhile).
    pub(crate) fn delete_settle(&mut self) {
        if let Some(foot) = self.page.deleting.foot.take() {
            self.page.said = (!foot.is_empty()).then_some(foot);
        }
        let running = self.page.deleting.run.is_some();
        if running != self.delete_file_op {
            self.delete_file_op = running;
            if let Some(b) = self.page.slots.get_mut(page::CLEANERS_TAB).and_then(|s| s.body()) {
                b.set_file_op(running);
            }
        }
    }

    /// On the window's wakes: the check's answer and the Delete's progress and end; true when
    /// a Delete asked to stop for a close has stopped and the window is to close.
    pub(crate) fn delete_background(&mut self) -> bool {
        let scene = self.delete_scene();
        let polled = self.page.deleting.poll(&scene);
        self.delete_settle();
        if !polled.rescans.is_empty() && polled.rescans_scan == self.page.scan_id {
            self.apply_rescans(&polled.rescans);
        }
        polled.close
    }

    /// Esc while a check runs cancels it (1.0.16's `stop_scan`); leaving the tab does too.
    pub(crate) fn delete_cancel_check(&mut self) -> bool {
        self.page.deleting.cancel_check()
    }

    /// The Delete's events: while its sheet is up it takes every event (but the window's own:
    /// the theme, the size, the close); its card takes the presses on it. True when taken.
    pub(crate) fn delete_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        let now = cx.now();
        if self.page.deleting.modal() {
            match event {
                Event::CloseRequested => {
                    self.close_window(cx);
                    return true;
                }
                Event::Theme { .. } | Event::Contrast(_) | Event::Resize { .. } | Event::Wake(_) => return false,
                _ => {}
            }
            let answer = self.delete_sheet_event(event, now, mdshared_ui::platform::double_click_time());
            if let Some(btn) = answer {
                let scene = self.delete_scene();
                self.page.deleting.answer(&scene, btn);
                self.page.delete_bar.cancel();
                self.delete_settle();
            }
            cx.request_redraw_all();
            return true;
        }
        let card = self.page.delete_card.card;
        if card.w <= 0.0 || !self.page.deleting.card() {
            return false;
        }
        match event {
            Event::PointerMove { x, y } => {
                let over = self.page.delete_card.stop.contains(*x, *y);
                if over != self.page.delete_card.hover {
                    self.page.delete_card.hover = over;
                    cx.request_redraw_all();
                }
                card.contains(*x, *y)
            }
            Event::Press { x, y, button: Button::Left, .. } if card.contains(*x, *y) => {
                self.page.delete_card.armed = self.page.delete_card.stop.contains(*x, *y);
                cx.request_redraw_all();
                true
            }
            Event::Press { x, y, .. } => card.contains(*x, *y),
            Event::Release { x, y, button: Button::Left } if self.page.delete_card.armed => {
                self.page.delete_card.armed = false;
                if self.page.delete_card.stop.contains(*x, *y) {
                    self.page.deleting.stop();
                    self.delete_settle();
                }
                cx.request_redraw_all();
                true
            }
            _ => false,
        }
    }

    /// An event on the sheet: the button it answers, if any. `double_click`: the system's
    /// double-click time (a press within it of the sheet's first drawing is not counted).
    pub(crate) fn delete_sheet_event(&mut self, event: &Event, now: Instant, double_click: std::time::Duration) -> Option<Btn> {
        let Some(m) = self.page.deleting.modals.front_mut() else { return None };
        let two = matches!(m, Modal::Confirm { .. });
        let ui = m.ui();
        // the words' scroll bar first
        let (bars, mut vp) = crate::delete_draw::sheet_bars(ui);
        let out = crate::listing::bar_pointer_event(&mut self.page.delete_bar, &mut vp, bars, event, now);
        if out.taken() {
            ui.scroll = (vp.offset.1 as f32).clamp(0.0, ui.max_scroll);
            ui.hover = None;
            return None;
        }
        match event {
            Event::PointerMove { x, y } => {
                ui.hover = ui.button_at(*x, *y);
                None
            }
            Event::PointerLeave => {
                ui.hover = None;
                None
            }
            Event::Press { x, y, button: Button::Left, clicks } => {
                ui.press(*x, *y, *clicks, now, double_click);
                None
            }
            Event::Press { .. } => None,
            Event::Release { x, y, button: Button::Left } => ui.release(*x, *y),
            Event::Wheel { dy, .. } => {
                ui.wheel(*dy);
                None
            }
            Event::Key(k) => k.name.as_ref().and_then(|name| ui.key(name, k.repeat, two)),
            _ => None,
        }
    }

    /// The window is asked to close with a Delete running: asked first, and the window waits for
    /// it to stop after the item in hand. True when the window stays open for now.
    pub(crate) fn delete_hold_close(&mut self, ask: &mut dyn FnMut(&str, &str, &str) -> bool) -> bool {
        let held = self.page.deleting.hold_close(ask);
        self.delete_settle();
        held
    }
}

/// Esc's key, not repeated.
pub(crate) fn is_escape(event: &Event) -> bool {
    matches!(event, Event::Key(k) if k.name == Some(KeyName::Escape) && !k.repeat)
}
