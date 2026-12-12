//! The window's side of the manual Delete (`deleting.rs`): which rows a Delete takes from where
//! it was asked (the key and File menu on the tab shown, a row menu, a map tile's menu, Search's
//! Delete button, the Advisor's direct Delete), the window as the Delete sees it ([`Scene`]),
//! its events while its card or sheet is up, its wakes, and the close.
//!
//! 1.0.16's `commands.rs` `delete`: Tree View goes by its picks (`tree_pick`); File View and
//! Search go by exactly the rows listed and picked, a stale pick refusing; Search's rows from
//! other drives or saved scans use a live review before entering the same worker.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use mdshared_ui::host::{Button, Cx, Event};
use mdshared_ui::keys::KeyName;
use sprawl_shell::manual_delete::{self as md, Picked};

use crate::deleting::{Btn, Modal, Scene};
use crate::page;
use crate::rowmenu::{MapTile, SearchRows};
use crate::tabs::DeleteRows;
use crate::{search_delete, Msg, Next};

impl Next {
    /// The window as a Delete sees it now.
    pub(crate) fn delete_scene(&mut self) -> Scene {
        self.delete_scene_for_scan(true)
    }

    fn delete_scene_for_scan(&mut self, on_scan: bool) -> Scene {
        let kept = self.page.slots.get_mut(page::CLEANERS_TAB).and_then(|s| s.body()).and_then(|b| b.kept_paths()).unwrap_or_default();
        let reads = self.page.slots.iter_mut().any(|s| s.body().is_some_and(|b| b.reads_folders()));
        let file_op = self.page.slots.iter().any(|s| s.file_op_running());
        let sealed = !self.saves || crate::clean_flow::process_sealed();
        // an update being applied is a file operation too (1.0.16's `delete_busy_refusal`)
        let busy = (sealed || self.page.header.job.is_some() || file_op || reads || self.updater.applying).then(|| md::BUSY.to_string());
        let busy = busy.or_else(|| on_scan.then(|| self.page.rereads.scan_refusal()).flatten().map(str::to_owned));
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
                let selection = self.page.search_selection(self.page.target_rows());
                self.delete_search_rows(&selection, permanent);
            }
            page::TREE_TAB | page::FILES_TAB => self.delete_view(self.page.tab, permanent),
            _ => self.refuse("Delete works in Tree View, File View and Search"),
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
    /// listed and picked, with one review route for each kind of source.
    pub(crate) fn delete_search_rows(&mut self, selection: &SearchRows, permanent: bool) {
        if self.page.deleting.modal() {
            return;
        }
        let (none, _) = md::pick_words(false);
        if selection.rows.is_empty() && self.page.picks.is_empty() {
            self.page.said = Some(none.into());
            return;
        }
        if let Some(why) = self.page.search_mutation_refusal(selection) {
            self.page.said = Some(why.into());
            return;
        }
        let nodes: Option<Vec<usize>> = selection.rows.iter().map(|&r| self.page.search_node(r)).collect();
        let Some(nodes) = nodes else {
            if selection.rows.iter().any(|&row| self.page.hits.item(row).is_some_and(|(place, _)| place.scan)) {
                let why = if selection.rows.iter().any(|&row| self.page.search_node(row).is_some()) {
                    search_delete::MIXED
                } else {
                    md::pick_words(false).1
                };
                self.page.deleting.notice("Not deleted", why);
                return;
            }
            if selection.rows.len() > search_delete::MAX_PICKS {
                let cap = sprawl_shell::format::plural(search_delete::MAX_PICKS as u64, "result");
                self.page.deleting.notice("Not deleted", &format!("Pick up to {cap} for each Delete from other drives or saved scans."));
                return;
            }
            let scene = self.delete_scene_for_scan(false);
            if let Some(why) = self.page.deleting.busy(&scene) {
                self.page.deleting.notice("Not deleted", &why);
                return;
            }
            let deleting = &self.page.deleting;
            let prep = search_delete::Prep::start(&self.page, selection.clone(), permanent, deleting.search_checks.clone(), deleting.worker_wake());
            self.page.deleting.prep = Some(prep);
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
        let running = self.page.deleting.is_running();
        if running != self.delete_file_op {
            self.delete_file_op = running;
            if let Some(b) = self.page.slots.get_mut(page::CLEANERS_TAB).and_then(|s| s.body()) {
                b.set_file_op(running);
            }
        }
    }

    /// On the window's wakes: the check's answer and the Delete's progress and end; true when
    /// a Delete asked to stop for a close has stopped and the window is to close.
    pub(crate) fn delete_background(&mut self, cx: Option<&mut Cx<'_, Msg>>) -> bool {
        // nothing in hand (most wakes): no scene is made (it copies the Keep list)
        if !self.page.deleting.card() {
            self.delete_settle();
            return false;
        }
        self.poll_other_delete();
        let scene = self.delete_scene();
        let polled = self.page.deleting.poll(&scene);
        self.delete_settle();
        if !polled.rescans.is_empty() && polled.rescans_scan == self.page.scan_id {
            self.apply_rescans(&polled.rescans);
        }
        if let Some(other) = polled.other.filter(|other| !other.areas.is_empty()) {
            if let Some(cx) = cx {
                self.reread_after_mutation(cx, other.scan, Vec::new(), &other.areas, false);
            } else {
                self.record_mutation(Instant::now(), Vec::new(), &other.areas, false);
            }
            self.forget_gone_search_results(&other.gone);
        }
        polled.close
    }

    fn poll_other_delete(&mut self) {
        self.cancel_changed_search_delete();
        if let Some(prep) = self.page.deleting.prep.as_ref() {
            if let Some(done) = prep.poll() {
                let prep = self.page.deleting.prep.take().unwrap();
                self.page.deleting.review_other(prep, done);
            }
        }
        if let Some(run) = self.page.deleting.run.as_ref() {
            if let Some(other) = &run.other {
                while let Ok(tx) = other.rx.try_recv() {
                    let why = self.page.search_commit_refusal(&other.selection, &other.places).map(str::to_owned);
                    let _ = tx.send(why);
                }
            }
        }
    }

    pub(crate) fn cancel_changed_search_delete(&mut self) {
        if let Some(why) = self.page.deleting.prep.as_ref().and_then(|prep| self.page.search_mutation_refusal(&prep.selection)) {
            let text = if why.starts_with("The results changed") { search_delete::CHANGED } else { why };
            self.page.deleting.cancel_check();
            self.page.deleting.notice("Not deleted", text);
        }
    }

    pub(crate) fn watch_search_delete(&self, cx: &mut Cx<'_, Msg>) {
        if self.page.deleting.prep.is_some() {
            cx.timer_at(search_delete::TIMER, cx.now() + std::time::Duration::from_millis(150));
        }
    }

    fn confirm_other_delete(&mut self, review: search_delete::Review) {
        let scene = self.delete_scene_for_scan(false);
        let why = self.page.deleting.busy(&scene)
            .or_else(|| self.page.search_mutation_refusal(&review.selection).map(str::to_owned))
            .or_else(|| search_delete::overlap_refusal(&self.page, &review));
        if let Some(why) = why {
            self.page.deleting.notice("Not deleted", &why);
        } else {
            self.page.clear_picks();
            self.page.cursor = None;
            self.page.deleting.start_other(&scene, review, self.page.places.clone());
        }
    }

    /// Esc while a check runs cancels it (1.0.16's `stop_scan`); leaving the tab does too.
    pub(crate) fn delete_cancel_check(&mut self) -> bool {
        let cancelled = self.page.deleting.cancel_check();
        self.delete_settle();
        cancelled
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
                self.page.delete_bar.cancel();
                self.answer_delete_sheet(btn, !is_escape(event), |next, out| next.settings_outcome(cx, out));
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

    pub(crate) fn answer_delete_sheet(&mut self, btn: Btn, acknowledged: bool, effect: impl FnOnce(&mut Self, crate::settings_page::Outcome)) {
        if matches!(self.page.deleting.modals.front(), Some(Modal::Recovery { .. })) {
            if let Some(Modal::Recovery { ack, .. }) = self.page.deleting.modals.pop_front() {
                if acknowledged && btn == Btn::No { self.acknowledge_wipe_recovery(ack); }
            }
            return;
        }
        if matches!(self.page.deleting.modals.front(), Some(Modal::Other { .. })) {
            let Some(Modal::Other { review, .. }) = self.page.deleting.modals.pop_front() else { unreachable!() };
            if btn == Btn::Yes {
                self.confirm_other_delete(*review);
            }
            self.delete_settle();
            return;
        }
        let scene = if matches!(self.page.deleting.modals.front(), Some(Modal::ConfirmWipe { .. })) {
            self.wipe_scene()
        } else {
            self.delete_scene()
        };
        let close = self.page.deleting.answer(&scene, btn);
        self.delete_settle();
        self.close_after_operation(close, effect);
    }

    /// An event on the sheet: the button it answers, if any. `double_click`: the system's
    /// double-click time (a press within it of the sheet's first drawing is not counted).
    pub(crate) fn delete_sheet_event(&mut self, event: &Event, now: Instant, double_click: std::time::Duration) -> Option<Btn> {
        let m = self.page.deleting.modals.front_mut()?;
        let two = m.two_buttons();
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
            Event::Key(k) => k.name.as_ref().and_then(|name| ui.key(name, k.repeat, two, now, double_click)),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deleting::Modal;
    use crate::{find, Marks, Page};
    use sprawl_shell::settings::Settings;
    use std::sync::atomic::AtomicBool;

    /// The window over a scan of a folder of its own under the temp folder, its scan the place
    /// Search searches, every `.bin` found.
    fn window(tag: &str) -> (Next, PathBuf, crate::TestCleanup) {
        let mut base = std::env::temp_dir().join(format!("sprawl-next-delhost-{tag}-{}", std::process::id()));
        let cleanup = crate::TestCleanup::isolate(&mut base);
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("d")).unwrap();
        let base = sprawl_core::canonical_root(&base);
        for (name, n) in [("a.bin", 10), ("b.bin", 20), ("d\\c.bin", 30)] {
            std::fs::write(base.join(name), vec![b'x'; n]).unwrap();
        }
        let began = SystemTime::now();
        let tree = Arc::new(sprawl_core::scan(&base, |_| {}).unwrap());
        let mut n = Next::new(Page::new(true, false, &Settings::default(), false), None, Vec::new(), false, None, Marks::default());
        n.page.tree = Some(tree.clone());
        n.page.began = Some(began);
        n.page.scan_id = 1;
        n.page.places.push(Arc::new(find::of_scan(tree)));
        n.page.tab = page::SEARCH_TAB;
        n.page.field.field_mut().set_text(".bin");
        n.read_box();
        let hits = find::search(&n.page.places, ".bin", Default::default(), n.page.sort(), 1, &AtomicBool::new(false)).unwrap();
        assert!(n.page.set_hits(hits, 1));
        (n, base, cleanup)
    }

    use std::path::PathBuf;
    use std::time::SystemTime;

    /// The test's effects for the window's Delete: no folders skipped, an empty Keep list read
    /// under `hold` (the worker reads it before each item, so a Delete stays running while the
    /// test holds it), no Recycle Bin.
    struct Held(Arc<std::sync::Mutex<()>>);

    impl md::Effects for Held {
        fn exclusions(&self) -> Vec<PathBuf> {
            Vec::new()
        }
        fn refresh_keeps(&self, _keep: &mut Vec<PathBuf>) -> Result<(), String> {
            drop(self.0.lock());
            Ok(())
        }
        fn bin_for(&self, _path: &Path) -> Result<sprawl_advisor::recycle::Bin, String> {
            Err("the test has no Recycle Bin".into())
        }
    }

    /// The Cleaners and Advisor tabs' shared page in its tab: the one whose `flow.file_op` the
    /// Delete sets.
    fn cleaners_tab(n: &mut Next) -> crate::advisor_page::Shared {
        let shared = std::rc::Rc::new(std::cell::RefCell::new(crate::cleaners_page::CleanersPage::new()));
        n.page.slots[page::CLEANERS_TAB] = crate::tabs::Slot::built(crate::advisor_page::CleanersTab(shared.clone()));
        shared
    }

    /// Polls the window's Delete until `done` (at most ten seconds).
    pub(super) fn until(n: &mut Next, mut done: impl FnMut(&Next) -> bool) {
        let end = Instant::now() + std::time::Duration::from_secs(10);
        while !done(n) {
            let _ = n.delete_background(None);
            assert!(Instant::now() < end, "the Delete never got there");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// A click on the drawn sheet's Yes, through the window's sheet events.
    pub(super) fn click_yes(n: &mut Next) {
        let dc = std::time::Duration::from_millis(500);
        let now = Instant::now();
        let (x, y) = {
            let ui = n.page.deleting.modals.front_mut().expect("a question is up").ui();
            ui.yes = mdshared_ui::gfx::Rect::new(300.0, 400.0, 120.0, 32.0);
            ui.no = mdshared_ui::gfx::Rect::new(430.0, 400.0, 74.0, 32.0);
            ui.opened = Some(now - std::time::Duration::from_secs(2));
            (ui.yes.cx(), ui.yes.cy())
        };
        assert_eq!(n.delete_sheet_event(&Event::Press { x, y, button: Button::Left, clicks: 1 }, now, dc), None);
        let btn = n.delete_sheet_event(&Event::Release { x, y, button: Button::Left }, now, dc);
        assert_eq!(btn, Some(Btn::Yes));
        n.answer_delete_sheet(Btn::Yes, true, |_, _| panic!("Delete confirmation must not close the window"));
    }

    /// While a Delete runs, the Cleaners tab's shared page is told (its ticks frozen, no
    /// clean-up starts), and the window refuses a scan and a Windows menu; all of it is let go
    /// once the Delete has ended.
    #[test]
    fn a_running_delete_holds_the_cleaners_file_operation_flag() {
        let (mut n, base, _cleanup) = window("fileop");
        let hold = Arc::new(std::sync::Mutex::new(()));
        n.page.deleting = crate::deleting::Deleting::with(Arc::new(Held(hold.clone())), Arc::new(|| {}));
        let shared = cleaners_tab(&mut n);
        n.page.cursor = Some(0);
        n.delete_command(true);
        until(&mut n, |n| n.page.deleting.modal());
        assert!(!shared.borrow().flow.file_op, "nothing before the yes");
        let held = hold.lock().unwrap();
        click_yes(&mut n);
        assert!(n.page.deleting.run.is_some());
        assert!(shared.borrow().flow.file_op);
        assert_eq!(shared.borrow().frozen(), Some(crate::advisor_page::WHY_FILE_OP), "no clean-up starts");
        assert!(n.file_op_refusal(crate::advisor_page::WHY_SCAN_BUSY).is_some(), "no scan starts");
        assert!(n.file_op_refusal(crate::advisor_page::WHY_MENU_BUSY).is_some(), "no Windows menu opens");
        drop(held);
        until(&mut n, |n| n.page.deleting.run.is_none());
        assert!(!shared.borrow().flow.file_op && shared.borrow().frozen().is_none());
        assert!(n.file_op_refusal(crate::advisor_page::WHY_SCAN_BUSY).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Update and restart waits while a manual Delete checks or runs (1.0.16's update refusal
    /// counts the Advisor's file operations, a Delete among them), and says why.
    #[test]
    fn update_and_restart_waits_for_a_delete_and_its_check() {
        use crate::update_steps::Effect;
        let (mut n, base, _cleanup) = window("update-waits");
        let offer = sprawl_shell::update_logic::Avail { version: "99.0.0".into(), notes: String::new(), files: Vec::new(), setup: None };
        n.update_answer(crate::updates::Answer::Found(offer));
        let hold = Arc::new(std::sync::Mutex::new(()));
        n.page.deleting = crate::deleting::Deleting::with(Arc::new(Held(hold.clone())), Arc::new(|| {}));
        n.page.cursor = Some(0);
        n.delete_command(true);
        assert!(n.page.deleting.checking(), "the Delete's check is out");
        assert_eq!(n.update_now(), Effect::None);
        assert_eq!(n.page.update_bar.as_ref().unwrap().says(), sprawl_shell::update_apply::BUSY);
        assert!(!n.updater.applying);
        until(&mut n, |n| n.page.deleting.modal());
        let held = hold.lock().unwrap();
        click_yes(&mut n);
        assert!(n.page.deleting.run.is_some());
        n.page.update_bar.as_mut().unwrap().set_status("", false);
        assert_eq!(n.update_now(), Effect::None);
        assert_eq!(n.page.update_bar.as_ref().unwrap().says(), sprawl_shell::update_apply::BUSY, "and while it runs");
        drop(held);
        until(&mut n, |n| n.page.deleting.run.is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A manual Delete refuses while an update is being applied (1.0.16's `delete_busy_refusal`).
    #[test]
    fn a_delete_waits_for_an_update_being_applied() {
        let (mut n, base, _cleanup) = window("delete-waits");
        n.updater.applying = true;
        assert_eq!(n.delete_scene().busy.as_deref(), Some(md::BUSY));
        n.page.cursor = Some(0);
        n.delete_command(true);
        assert!(!n.page.deleting.checking() && n.page.deleting.run.is_none(), "no check, nothing deleted");
        match n.page.deleting.modals.front() {
            Some(crate::deleting::Modal::Notice { title, text, .. }) => assert_eq!((title.as_str(), text.as_str()), ("Not deleted", md::BUSY)),
            _ => panic!("the refusal is said, not asked"),
        }
        n.updater.applying = false;
        assert_eq!(n.delete_scene().busy, None);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The window is busy for a Delete while a scan runs, a file operation runs, the cleaners'
    /// folders are being read, or the run may write nothing; Search reading dates says so.
    #[test]
    fn the_scene_says_why_the_window_is_busy() {
        let (mut n, base, _cleanup) = window("scene");
        assert_eq!(n.delete_scene().busy, None);
        // a scan
        n.page.header.job = Some(crate::header::Job { subject: base.clone(), progress: sprawl_core::Progress::new(), started: Instant::now() });
        assert_eq!(n.delete_scene().busy.as_deref(), Some(md::BUSY));
        n.page.header.job = None;
        // a run that writes nothing (a picture's, a timed one's)
        n.saves = false;
        assert_eq!(n.delete_scene().busy.as_deref(), Some(md::BUSY));
        n.saves = true;
        // a clean-up's or uncompress's file operation
        let shared = cleaners_tab(&mut n);
        shared.borrow_mut().flow.file_op = true;
        assert_eq!(n.delete_scene().busy.as_deref(), Some(md::BUSY));
        shared.borrow_mut().flow.file_op = false;
        assert_eq!(n.delete_scene().busy, None);
        // the cleaners' folders being read
        let mut pg = crate::cleaners_page::CleanersPage::new().wired(Some(crate::cleaners_page::tests::ok_reader()), None, None);
        pg.inline = true;
        pg.start_read();
        n.page.slots[page::CLEANERS_TAB] = crate::tabs::Slot::built(crate::advisor_page::CleanersTab(std::rc::Rc::new(std::cell::RefCell::new(pg))));
        assert_eq!(n.delete_scene().busy.as_deref(), Some(md::BUSY));
        cleaners_tab(&mut n);
        // Search reading the results' dates
        n.page.date_reading = true;
        assert_eq!(n.delete_scene().busy.as_deref(), Some(md::READING_TIMES));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The Advisor's direct Delete through the window: asked at once, strictly, for the Recycle
    /// Bin; a row that is no longer the finding's is refused.
    #[test]
    fn the_advisors_delete_through_the_window_is_asked_at_once() {
        let (mut n, base, _cleanup) = window("advisor");
        let tree = n.page.tree.clone().unwrap();
        let d = sprawl_advisor::find_path(&tree, &base.join("d")).unwrap();
        let a = sprawl_advisor::find_path(&tree, &base.join("a.bin")).unwrap();
        n.delete_advisor(a, &base.join("d"));
        assert!(matches!(n.page.deleting.modals.front(), Some(Modal::Notice { text, .. }) if text == md::ADVISOR_STALE));
        n.page.deleting.modals.clear();
        n.delete_advisor(d, &base.join("d"));
        assert!(!n.page.deleting.checking(), "asked at once");
        match n.page.deleting.modals.front() {
            Some(Modal::Confirm { ask, .. }) => assert!(!ask.permanent && ask.picked == Picked::Strict),
            _ => panic!("no question"),
        }
        assert!(base.join("d").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A body that counts how often the window reads its Keep list (each [`Scene`] made).
    struct KeepReads(std::rc::Rc<std::cell::Cell<u32>>);

    impl crate::tabs::Body for KeepReads {
        fn paint(&mut self, _p: &mut mdshared_ui::gfx::Painter, _pane: mdshared_ui::gfx::Rect, _f: &crate::tabs::Frame) {}
        fn kept_paths(&self) -> Option<Vec<PathBuf>> {
            self.0.set(self.0.get() + 1);
            Some(Vec::new())
        }
    }

    /// The window's wakes make no Delete scene (a copy of the Keep list) while no check or
    /// Delete is in hand; while one is, they do.
    #[test]
    fn idle_wakes_make_no_scene() {
        let (mut n, base, _cleanup) = window("idle");
        let reads = std::rc::Rc::new(std::cell::Cell::new(0));
        n.page.slots[page::CLEANERS_TAB] = crate::tabs::Slot::built(KeepReads(reads.clone()));
        for _ in 0..3 {
            assert!(!n.delete_background(None));
        }
        assert_eq!(reads.get(), 0, "idle: no scene");
        n.page.cursor = Some(0);
        n.delete_command(true);
        assert!(n.page.deleting.checking());
        let before = reads.get();
        let _ = n.delete_background(None);
        assert!(reads.get() > before, "a check in hand: the scene is made");
        n.page.deleting.cancel_check();
        let _ = std::fs::remove_dir_all(&base);
    }

    /// With the Delete's sheet up, no key the menus bind is the window's (the Delete keys
    /// among them), and no route starts another Delete under it.
    #[test]
    fn with_a_sheet_up_no_shortcut_or_route_starts_a_delete() {
        let (mut n, base, _cleanup) = window("sheetkeys");
        n.page.focus = crate::Focus::Rows;
        let keys = crate::menus::bound_keys();
        let press = |(name, mods): &(KeyName, mdshared_ui::keys::Mods)| Event::Key(mdshared_ui::host::KeyPress { name: Some(name.clone()), mods: *mods, text: None, repeat: false });
        assert!(keys.iter().any(|k| n.shortcut(&press(k)).is_some_and(|(c, _)| matches!(c, crate::Cmd::Delete(_)))), "the Delete keys are bound");
        n.page.deleting.notice("Not deleted", "why");
        for k in &keys {
            assert_eq!(n.shortcut(&press(k)), None, "{k:?} with the sheet up");
        }
        n.page.cursor = Some(0);
        n.delete_command(true);
        n.delete_search_rows(&n.page.search_selection(vec![n.page.hits.rows[0]]), false);
        let two = n.page.hits.rows[..2].to_vec();
        n.delete_search_rows(&n.page.search_selection(two), false);
        let tree = n.page.tree.clone().unwrap();
        n.delete_tile(&MapTile { tree, node: 1 }, true);
        // the Advisor's: of its finding, and of a row no longer the finding's (no refusal queued)
        let at = |p: &str| sprawl_advisor::find_path(n.page.tree.as_ref().unwrap(), &base.join(p)).unwrap();
        let (a, d) = (at("a.bin"), at("d"));
        n.delete_advisor(a, &base.join("a.bin"));
        n.delete_advisor(d, &base.join("a.bin"));
        assert!(!n.page.deleting.checking() && n.page.deleting.modals.len() == 1, "nothing started or queued");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Search's results of the scan on screen: the keyboard's row is checked, then asked about.
    #[test]
    fn a_search_result_of_the_scan_goes_through_the_check() {
        let (mut n, base, _cleanup) = window("rows");
        assert!(n.page.live());
        n.page.cursor = Some(0);
        n.delete_command(true);
        assert!(n.page.deleting.checking(), "{:?}", n.page.said);
        assert!(n.page.deleting.cancel_check());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A tick on a row no longer listed: nothing from an earlier list is deleted, and Search says
    /// so; with nothing picked it says to pick first.
    #[test]
    fn stale_or_missing_search_picks_delete_nothing() {
        let (mut n, base, _cleanup) = window("stale");
        n.page.cursor = None;
        n.delete_command(false);
        assert_eq!(n.page.said.as_deref(), Some(md::pick_words(false).0));
        n.page.picks.insert(n.page.hits.rows[0]);
        n.page.picks.insert((99, 99));
        n.delete_command(false);
        assert_eq!(n.page.said.as_deref(), Some(md::pick_words(false).1));
        assert!(!n.page.deleting.checking() && !n.page.deleting.modal());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn review57_search_delete_refuses_rows_from_an_invalidated_answer() {
        let (mut n, _) = crate::tests::dispatching();
        let tree = Arc::new(crate::listing::tests::tree_of(&[("a.bin", 0, 8, false)]));
        n.page.tree = Some(tree.clone());
        n.page.places.push(Arc::new(find::of_scan(tree)));
        n.page.tab = page::SEARCH_TAB;
        n.set_launch_query(Some("ext:bin"));
        let hits = find::search(&n.page.places, "ext:bin", Default::default(), n.page.sort(), 1, &AtomicBool::new(false)).unwrap();
        assert!(n.page.set_hits(hits, 1));
        let old = n.page.search_selection(n.page.hits.rows.clone());
        let hits = find::search(&n.page.places, "ext:bin", Default::default(), n.page.sort(), 2, &AtomicBool::new(false)).unwrap();
        assert!(n.page.set_hits(find::Hits { place_gen: n.page.place_gen, ..hits }, 2));
        assert_eq!(n.page.hits.rows, old.rows, "row numbers can be reused by the next answer");
        let current = n.page.search_selection(old.rows.clone());
        assert_eq!(n.page.search_mutation_refusal(&current), None, "the current answer is actionable");
        for selection in [old, SearchRows { place_gen: current.place_gen.wrapping_sub(1), ..current.clone() }, SearchRows { scan_id: current.scan_id.wrapping_sub(1), ..current }] {
            n.page.said = None;
            n.delete_search_rows(&selection, true);
            assert!(n.page.said.as_deref().is_some_and(|s| s.contains("results changed")), "{selection:?}");
            assert!(!n.page.deleting.checking() && !n.page.deleting.modal());
        }
    }

    /// A superseded on-screen scan index must never be treated as an other-place source.
    #[test]
    fn a_superseded_scan_is_not_an_other_place() {
        let (mut n, _, _cleanup) = window("other");
        // the scan on screen replaced: its results are of another scan now
        n.page.tree = Some(Arc::new((**n.page.tree.as_ref().unwrap()).clone()));
        n.page.cursor = Some(0);
        n.delete_command(true);
        assert!(matches!(n.page.deleting.modals.front(), Some(Modal::Notice { text, .. }) if text == md::pick_words(false).1));
        assert!(!n.page.deleting.checking());
    }

    /// A map tile's menu acts only while its scan is the one on screen.
    #[test]
    fn a_tile_of_another_scan_is_not_deleted() {
        let (mut n, base, _cleanup) = window("tile");
        let other = Arc::new((**n.page.tree.as_ref().unwrap()).clone());
        n.delete_tile(&MapTile { tree: other, node: 1 }, true);
        assert!(n.page.said.as_deref().is_some_and(|s| s.contains("scan changed")) && !n.page.deleting.checking());
        let tree = n.page.tree.clone().unwrap();
        n.delete_tile(&MapTile { tree, node: 1 }, true);
        assert!(n.page.deleting.checking());
        n.page.deleting.cancel_check();
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The Delete key is the window's on the rows, and the box's own while it has the keyboard.
    #[test]
    fn the_delete_key_is_a_boxs_while_it_has_the_keyboard() {
        let (mut n, base, _cleanup) = window("key");
        let key = |shift: bool| Event::Key(mdshared_ui::host::KeyPress { name: Some(KeyName::Delete), mods: mdshared_ui::keys::Mods { shift, ..Default::default() }, text: None, repeat: false });
        n.page.focus = crate::Focus::Field;
        assert_eq!(n.shortcut(&key(false)), None, "the search box's own Delete");
        n.page.focus = crate::Focus::Rows;
        assert_eq!(n.shortcut(&key(false)), Some((crate::Cmd::Delete(false), false)));
        assert_eq!(n.shortcut(&key(true)), Some((crate::Cmd::Delete(true), false)));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// While a question is up, the sheet takes the events: a press that began before it was
    /// drawn, or on another place, answers nothing; the Delete is taken off with No.
    #[test]
    fn the_sheet_takes_the_events_and_only_its_buttons_answer() {
        let (mut n, base, _cleanup) = window("sheet");
        n.page.deleting.notice("Not deleted", "why");
        let dc = std::time::Duration::from_millis(500);
        let now = Instant::now();
        let press = |x: f32, y: f32, clicks: u32| Event::Press { x, y, button: Button::Left, clicks };
        let release = |x: f32, y: f32| Event::Release { x, y, button: Button::Left };
        // not drawn: nothing
        assert_eq!(n.delete_sheet_event(&press(10.0, 10.0, 1), now, dc), None);
        {
            let ui = n.page.deleting.modals.front_mut().unwrap().ui();
            ui.no = mdshared_ui::gfx::Rect::new(100.0, 100.0, 74.0, 32.0);
            ui.opened = Some(now - std::time::Duration::from_secs(2));
        }
        assert_eq!(n.delete_sheet_event(&release(120.0, 110.0), now, dc), None, "no press began on it");
        assert_eq!(n.delete_sheet_event(&press(120.0, 110.0, 1), now, dc), None);
        assert_eq!(n.delete_sheet_event(&release(120.0, 110.0), now, dc), Some(Btn::No));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// What a Delete takes from the views' picks (1.0.16's `delete`): File View only the files
    /// listed, a pick that isn't one making it stale; Tree View several marks, or one with the
    /// keyboard elsewhere, as several, top-most.
    #[test]
    fn the_views_give_what_1_0_16_deletes() {
        let (n, base, _cleanup) = window("views");
        let tree = n.page.tree.clone().unwrap();
        let at = |p: &str| sprawl_advisor::find_path(&tree, &base.join(p)).unwrap();
        let (a, d, c) = (at("a.bin"), at("d"), at("d\\c.bin"));
        let scan = |sort| Some(Arc::new(crate::listing::Scan::from_arc_while(tree.clone(), sort, || true).unwrap()));
        let mut files = crate::file_view::FileView::new(&Settings::default());
        files.set_scan(scan(sprawl_shell::tables_logic::DEFAULT_SORTS.files));
        assert_eq!(files.delete_rows().unwrap().1, DeleteRows::Nothing);
        files.picks.select(Some(a));
        assert_eq!(files.delete_rows().unwrap().1, DeleteRows::One(a));
        files.picks.mark(a);
        files.picks.mark(c);
        assert!(matches!(files.delete_rows().unwrap().1, DeleteRows::Many(v) if v.len() == 2));
        files.picks.mark(d);
        assert_eq!(files.delete_rows().unwrap().1, DeleteRows::Stale, "a folder is no row of File View");
        let mut t = crate::tree_view::TreeView::new(&Settings::default());
        t.set_scan(scan(sprawl_shell::tables_logic::DEFAULT_SORTS.files));
        t.picks.select(Some(d));
        assert_eq!(t.delete_rows().unwrap().1, DeleteRows::One(d));
        t.picks.mark(c);
        assert_eq!(t.delete_rows().unwrap().1, DeleteRows::Many(vec![c]), "one marked, the keyboard elsewhere");
        t.picks.mark(d);
        assert_eq!(t.delete_rows().unwrap().1, DeleteRows::Many(vec![d]), "top-most: d holds c");
        t.picks.clear_marks();
        t.picks.select(Some(sprawl_core::ROOT));
        assert_eq!(t.delete_rows().unwrap().1, DeleteRows::Nothing, "never the root");
        let _ = std::fs::remove_dir_all(&base);
    }

}

#[cfg(test)]
#[path = "delete_host/search_tests.rs"]
mod other_places;
