//! What the Advisor page does besides listing and cleaning (batch 8 of the port): Sort and Show,
//! a second click that ticks, the alternative plans for a goal, the duplicate search, what is read
//! after a report (growth, the space the scan can't see) and the links to the tree and the map.
//!
//! Nothing here deletes, moves or writes a file of the user's. A duplicate search and the
//! growth read read: a worker each, which stops when a new report or a new scan replaces what it
//! was for, and when the page goes (the window closes): the stop is dropped with the handle.

use std::sync::atomic::{AtomicBool, Ordering};

use mdshared_ui::dropdown::{Dropdown, Outcome as DdOutcome};
use sprawl_advisor::dupes::Dupes;
use sprawl_advisor::goal::{Kind as GoalKind, OptionPlan};
use sprawl_advisor::growth::Growth;
use sprawl_advisor::hidden::HiddenSpace;
use sprawl_shell::advisor_follow as follow;
use sprawl_shell::cleaners_rows::goal_bytes;
use sprawl_shell::cleanup_logic::{forced_delete, second_try};

use super::*;
use crate::tabs::MapAsk;

/// What 1.0.16 says when the goal changed since the options were compared.
pub const GOAL_CHANGED: &str = "The goal changed. Compare options again to refresh the plan.";
pub const GOAL_CHANGED_PICK: &str = "The goal changed. Compare options again before choosing one.";
pub const GOAL_TYPE: &str = "Type how many GB you need, like 20.";
pub const OPTION_TICKED: &str = "This option is ticked. Check the items, then open Review for the usual review. Nothing has run.";
pub const OPTION_TICKED_MOVES: &str = "The cleanup part is ticked. Move the listed games separately in Steam > Settings > Storage; check free space there before moving. Nothing has run.";

/// What the More dropdown offers: the two actions that used to be buttons in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoreAct {
    /// Find duplicate files, or Stop while the search runs.
    Duplicates,
    CompareOptions,
}

/// Sort's dropdown: 1.0.16's four orders, `sort` chosen.
pub fn sort_dropdown(sort: Sort) -> Dropdown<Sort> {
    let all = [(Sort::Recommended, "Recommended"), (Sort::Size, "Size"), (Sort::Risk, "Risk"), (Sort::Owner, "Owner")];
    Dropdown::new(all, all.iter().position(|(s, _)| *s == sort).unwrap_or(0))
}

/// Show's dropdown: All, Can clean now, My own files, and Compressed (n) only once Sprawl has
/// compressed something (or while it is chosen).
pub fn show_dropdown(only: Only, compressed: usize) -> Dropdown<Only> {
    let mut all = vec![(Only::All, "All".to_string()), (Only::Runnable, "Can clean now".into()), (Only::Decide, "My own files".into())];
    if compressed > 0 || only == Only::Compressed {
        all.push((Only::Compressed, format!("Compressed ({compressed})")));
    }
    let at = all.iter().position(|(o, _)| *o == only).unwrap_or(0);
    Dropdown::new(all, at)
}

/// The More dropdown: no choice is ever kept (its field says More), so a pick runs.
pub fn more_dropdown(searching: bool) -> Dropdown<MoreAct> {
    let find = if searching { "Stop looking for duplicates" } else { "Find duplicate files" };
    Dropdown::new([(MoreAct::Duplicates, find), (MoreAct::CompareOptions, "Compare options")], 0).with_placeholder("More")
}

/// A duplicate search running: its worker's messages, what it says meanwhile and the report it
/// was started for. The stop is set when this is dropped (a new report, a new scan, the window
/// closing), and by its Stop.
pub struct DupeRun {
    pub(super) stop: Arc<AtomicBool>,
    rx: Receiver<DupeMsg>,
    pub status: String,
    gen: u64,
}

impl Drop for DupeRun {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

enum DupeMsg {
    Progress(String),
    Done(Result<Dupes, String>),
}

/// What is read after a report: the worker's answers, and the stop that ends it (dropped with a
/// newer report or scan, and with the page).
pub struct Extras {
    pub(super) progress: Arc<Progress>,
    pub(super) rx: Receiver<Extra>,
    pub(super) gen: u64,
    /// Growth that came while a review was open, a clean-up ran or a press was held: it joins
    /// the report when none is (it changes the list, which closes a review and drops ticks).
    pub(super) held: Vec<Extra>,
}

impl Drop for Extras {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

pub enum Extra {
    Growth(Option<Growth>),
    Hidden(Option<HiddenSpace>),
}

/// The alternative plans for a goal, worked out for the report, the goal and the measured sizes
/// they were made with.
pub struct PlansMemo {
    key: (u64, String, u64, usize),
    plans: Rc<Vec<OptionPlan>>,
}

impl AdvisorPage {
    // ---- the header's dropdowns --------------------------------------------------------------

    /// The dropdowns' options as the page is now (not while a list is open: it would change
    /// under the pointer).
    pub fn sync_dropdowns(&mut self) {
        let made = (self.cl.borrow().memory.compressed.len(), self.dupes.is_some());
        if self.dropdown_open() {
            return;
        }
        let want_sort = self.sort_dd.selected_value().copied() != Some(self.sort);
        if want_sort {
            self.sort_dd = sort_dropdown(self.sort);
        }
        if made != self.dd_made || self.show_dd.selected_value().copied() != Some(self.only) {
            self.show_dd = show_dropdown(self.only, made.0);
            self.more_dd = more_dropdown(made.1);
            self.dd_made = made;
        }
    }

    /// A dropdown's list is open.
    pub fn dropdown_open(&self) -> bool {
        self.sort_dd.is_open() || self.show_dd.is_open() || self.more_dd.is_open()
    }

    /// The open list's bounds, for the window's frosted copy.
    pub fn dropdown_bounds(&self) -> Option<Rect> {
        let m = self.sort_dd.menu().or(self.show_dd.menu()).or(self.more_dd.menu())?;
        Some(if m.rect().w > 0.0 { m.drawn_bounds() } else { Rect::default() })
    }

    /// A press on a dropdown's field (its release on it): its list opens, the others close.
    pub(super) fn open_dropdown(&mut self, hit: &Hit) {
        self.sort_dd.close();
        self.show_dd.close();
        self.more_dd.close();
        self.hover = None;
        match hit {
            Hit::SortMenu => {
                self.sort_dd.open_menu(self.geo.sort_field);
            }
            Hit::ShowMenu => {
                self.show_dd.open_menu(self.geo.show_field);
            }
            _ => {
                self.more_dd.open_menu(self.geo.more_field);
            }
        }
    }

    /// An event for the open list, if one is open: the list takes it all (a press outside
    /// closes it and is used up, a release on a row chooses it). None when no list is open.
    pub(super) fn dropdown_event(&mut self, event: &Event) -> Option<(bool, Option<Cursor>, bool)> {
        if !self.dropdown_open() {
            return None;
        }
        let (sort_f, show_f, more_f) = (self.geo.sort_field, self.geo.show_field, self.geo.more_field);
        // the one open
        macro_rules! route {
            ($dd:expr, $field:expr) => {{
                let dd = &mut $dd;
                match event {
                    Event::PointerMove { x, y } => {
                        self.pointer = (*x, *y);
                        return Some((dd.pointer(*x, *y), Some(Cursor::Default), true));
                    }
                    Event::Press { x, y, .. } => dd.press($field, *x, *y),
                    Event::Release { x, y, button: Button::Left } => dd.release($field, *x, *y),
                    Event::Wheel { dy, .. } => {
                        let (x, y) = self.pointer;
                        return Some((dd.wheel(x, y, *dy), None, true));
                    }
                    Event::Key(k) => match &k.name {
                        Some(name) => dd.key($field, name, k.mods),
                        None => return Some((false, None, true)),
                    },
                    _ => return Some((false, None, true)),
                }
            }};
        }
        let (kind, out) = if self.sort_dd.is_open() {
            (0, route!(self.sort_dd, sort_f))
        } else if self.show_dd.is_open() {
            (1, route!(self.show_dd, show_f))
        } else {
            (2, route!(self.more_dd, more_f))
        };
        if let DdOutcome::Changed(i) = out {
            // the list under the pointer is about to change: a double-click's second press
            // lands on nothing
            self.cl.borrow_mut().flow.rows_moved = true;
            match kind {
                0 => {
                    if let Some(&s) = self.sort_dd.value(i) {
                        self.act(&Hit::Sort(s));
                    }
                }
                1 => {
                    if let Some(&o) = self.show_dd.value(i) {
                        self.act(&Hit::Show(o));
                    }
                }
                _ => {
                    let what = self.more_dd.value(i).copied();
                    self.more_dd = more_dropdown(self.dupes.is_some());
                    match what {
                        Some(MoreAct::Duplicates) => {
                            self.act(&if self.dupes.is_some() { Hit::StopDupes } else { Hit::FindDupes });
                        }
                        Some(MoreAct::CompareOptions) => {
                            self.act(&Hit::CompareOptions);
                        }
                        None => {}
                    }
                }
            }
        }
        self.touch();
        Some((true, None, true))
    }

    // ---- Sort and Show ---------------------------------------------------------------------

    /// The groups' rows made again for the Sort and Show choices (and a changed report). What was
    /// laid out is forgotten: the rows moved.
    pub(super) fn rebuild_list(&mut self) {
        if let Some(r) = self.report.as_ref() {
            self.cached = Self::cache_with(r, &self.cl.borrow().memory, self.sort, self.only);
        }
        self.armed.cancel();
        self.press_sheet = None;
        self.hover = None;
        self.geo = Geo::default();
        self.touch();
    }

    /// The report changed under the ticks (duplicates, growth): the list made again, the ticks
    /// bound to the report as it is, what the "up to" ones free measured.
    fn report_changed(&mut self) {
        self.report_revision = self.report_revision.wrapping_add(1);
        self.rebuild_list();
        self.ticks_owed = true;
        if self.visible {
            self.bind_report_ticks();
        }
    }

    // ---- a second click that ticks -----------------------------------------------------------

    /// What the first click on a row Sprawl doesn't tick says (1.0.16's words).
    pub fn tick_anyway_words(f: &Finding, yours: bool) -> String {
        let why = if yours {
            "it holds your own files"
        } else if f.remedy == Remedy::Move {
            "it is a tip to move it, not something to delete"
        } else {
            "it is a tip, not something Sprawl cleans"
        };
        format!(
            "Sprawl doesn't tick this: {why}. Click the box again to tick it anyway: all of {} ({}) goes to the Recycle Bin, and you confirm it in the review.",
            f.path.display(),
            crate::listing::size(f.bytes)
        )
    }

    /// The row at `k` may be ticked on a second click (1.0.16's R7c `second_try`).
    pub fn may_tick_anyway(&self, i: usize) -> bool {
        self.report.as_ref().is_some_and(|r| r.findings.get(i).zip(r.counted.get(i)).is_some_and(|(f, &c)| second_try(f, c)))
    }

    /// The row a first click armed, by key.
    pub fn armed_row(&self) -> Option<String> {
        self.cl.borrow().cleanup.armed().map(str::to_string)
    }

    /// A press on the box of a row Sprawl doesn't tick (1.0.16's `second_try_click`): the first
    /// arms it and says why it isn't ticked; the second makes it the delete of the whole path to
    /// the Recycle Bin, if the deletion checks pass for it as such, and ticks it. The review
    /// still asks, and its own-files box with it.
    pub(super) fn tick_anyway(&mut self, k: &str) {
        let Some(i) = self.finding_at(k) else { return };
        let Some((f, counted)) = self.report.as_ref().and_then(|r| r.findings.get(i).cloned().zip(r.counted.get(i).copied())) else { return };
        if !second_try(&f, counted) {
            return;
        }
        let key = key(&f.path);
        if !self.cl.borrow_mut().cleanup.second_click(&key) {
            // the first click: the row is picked, and says why it isn't ticked
            self.sel = Some(Pick::Finding(key));
            self.side_scroll = 0.0;
            self.ask = false;
            self.note = Some(Self::tick_anyway_words(&f, f.leftover() && f.remedy == Remedy::Info));
            return;
        }
        let Some(tree) = self.analysed.clone() else { return };
        let g = forced_delete(&f);
        let never = sprawl_advisor::safety::Never::default_list();
        match sprawl_advisor::safety::check(&g, &tree, &never) {
            Ok(g) => {
                if let Some(r) = self.report.as_mut() {
                    r.findings[i] = g;
                }
                self.report_revision = self.report_revision.wrapping_add(1);
                self.cl.borrow_mut().cleanup.tick_forced(key);
                self.accept_context();
                self.rebuild_list();
                // the row's risk is raised and it is sorted again: it may jump
                self.cl.borrow_mut().flow.rows_moved = true;
            }
            Err(why) => self.note = Some(format!("{} can't be ticked: {why}", f.title)),
        }
    }

    /// An explicit change to a finding: the ticks stay, the consents are asked again (1.0.16's
    /// `cleanup_accept_context`).
    fn accept_context(&mut self) {
        let cl = self.cl.clone();
        let mut cl = cl.borrow_mut();
        let a = self.active_with(cl.recycle_on);
        cl.cleanup.accept_context(clean_flow::context(a.as_ref()));
    }

    // ---- the plans for a goal ----------------------------------------------------------------

    /// "Compare options" (1.0.16's `AdvGoalOptions`): the goal in the box, or the example when
    /// it is empty; a goal that isn't a number is said.
    pub(super) fn compare_options(&mut self) {
        if self.goal.text().trim().is_empty() {
            self.goal.field_mut().set_text(sprawl_shell::advisor_logic::GOAL_EXAMPLE);
        }
        if goal_bytes(self.goal.text()).is_none() {
            self.note = Some(GOAL_TYPE.into());
            return;
        }
        self.goal_options = true;
        self.goal_compared = self.goal.text().to_string();
        self.entry = if matches!(self.entry, Entry::All | Entry::Group(_)) { self.entry } else { Entry::All };
        self.destination_space.clear();
        self.destination_read = None;
        *self.plans.borrow_mut() = None;
        if self.report.as_ref().is_some_and(|r| !r.games.is_empty()) {
            let (tx, rx) = channel();
            if std::thread::Builder::new().spawn(move || {
                let _ = tx.send(sprawl_advisor::hidden::fixed_drives());
                crate::views_body::wake();
            }).is_ok() {
                self.destination_read = Some(rx);
            }
        }
    }

    pub(super) fn poll_destinations(&mut self) -> bool {
        if self.armed.held().is_some() { return false; }
        let Some(read) = &self.destination_read else { return false };
        match read.try_recv() {
            Ok(space) => {
                self.destination_read = None;
                self.destination_space = space;
                *self.plans.borrow_mut() = None;
                self.touch();
                true
            }
            Err(TryRecvError::Disconnected) => {
                self.destination_read = None;
                false
            }
            Err(TryRecvError::Empty) => false,
        }
    }

    /// The goal in the box is not the one the options were compared for.
    pub fn goal_changed(&self) -> bool {
        self.goal_options && self.goal.text() != self.goal_compared
    }

    /// What it would take to free the goal that was compared, lowest cost first, worked out again
    /// only when the report, the goal or the measured sizes changed. These are alternatives:
    /// their totals are not added up.
    pub fn plans(&self) -> Option<(u64, Rc<Vec<OptionPlan>>)> {
        if !self.goal_options {
            return None;
        }
        let need = goal_bytes(&self.goal_compared)?;
        let (r, tree) = (self.report.as_ref()?, self.analysed.as_ref()?);
        let key = (r.tree, self.goal_compared.clone(), self.memo_key().1, r.findings.len());
        if let Some(m) = self.plans.borrow().as_ref().filter(|m| m.key == key) {
            return Some((need, m.plans.clone()));
        }
        let cl = self.cl.borrow();
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
        let (review, bin_on) = (|f: &Finding| cl.cleanup.review_size(f, cl.recycle_on).0, cl.recycle_on);
        let figure = |picked: &[usize]| cl.cleanup.plan_figure(&picked.iter().map(|&i| &r.findings[i]).collect::<Vec<_>>(), bin_on);
        let plans = Rc::new(follow::goal_plans(r, &tree.path_of(sprawl_core::ROOT), &cl.memory, home.as_deref(), &review, &figure, need, &|c| sprawl_advisor::goal::destinations(c, &self.destination_space)));
        *self.plans.borrow_mut() = Some(PlansMemo { key, plans: plans.clone() });
        Some((need, plans))
    }

    /// "Tick this option for review" (1.0.16's `AdvGoalGreen` and its kin): exactly the option's
    /// findings that can be ticked, the review closed, nothing run.
    pub(super) fn tick_option(&mut self, kind: GoalKind) {
        if self.goal_changed() {
            self.note = Some(GOAL_CHANGED_PICK.into());
            return;
        }
        let Some((_, plans)) = self.plans() else { return };
        let Some(option) = plans.iter().find(|o| o.kind == kind) else { return };
        let Some(r) = self.report.as_ref() else { return };
        let keys = follow::option_ticks(r, option);
        self.cl.borrow_mut().cleanup.tick_goal(keys);
        self.note = Some(if option.moves.is_empty() { OPTION_TICKED } else { OPTION_TICKED_MOVES }.into());
    }

    // ---- duplicate files ---------------------------------------------------------------------

    /// "Find duplicate files": files of 50 MB or more, confirmed byte for byte, on a worker
    /// that reads at most 40 GB; Stop, a new report and a new scan end it. Nothing is changed:
    /// what it finds joins the findings, which only the usual review can act on.
    pub fn start_dupes(&mut self) {
        if self.dupes.is_some() || self.blocked.is_some() || self.analysing() {
            return;
        }
        let (Some(tree), Some(r)) = (self.analysed.clone(), self.report.as_ref()) else { return };
        if self.whole.as_ref().is_none_or(|w| !Arc::ptr_eq(w, &tree)) {
            return;
        }
        let gen = r.tree;
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let (worker_stop, ptx) = (stop.clone(), tx.clone());
        let (min, budget) = (self.dupes_limits)();
        let job = move || {
            let mut progress = move |s: String| {
                let _ = ptx.send(DupeMsg::Progress(s));
                crate::views_body::wake();
            };
            let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sprawl_advisor::dupes::find(&tree, min, budget, &worker_stop, &mut progress)))
                .map_err(|_| "The duplicate search stopped with an internal error.".to_string());
            let _ = tx.send(DupeMsg::Done(found));
            crate::views_body::wake();
        };
        if self.picture {
            job();
        } else {
            std::thread::spawn(job);
        }
        self.dupes = Some(DupeRun { stop, rx, status: follow::DUPES_STARTING.into(), gen });
        self.dupes_note = None;
        self.touch();
    }

    /// Stop: the search ends at its next check and says what it has.
    pub fn stop_dupes(&mut self) {
        if let Some(d) = &self.dupes {
            d.stop.store(true, Ordering::Relaxed);
        }
    }

    /// The search's progress and end taken in; its findings join the report once no review is open
    /// and no clean-up runs (a list that changes under a review is a review for another report).
    /// True when the page changed.
    pub(super) fn poll_dupes(&mut self) -> bool {
        let mut changed = false;
        let mut done = None;
        if let Some(d) = self.dupes.as_mut() {
            loop {
                match d.rx.try_recv() {
                    Ok(DupeMsg::Progress(s)) => {
                        d.status = s;
                        changed = true;
                    }
                    Ok(DupeMsg::Done(r)) => {
                        done = Some(r);
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        done = Some(Err("The duplicate search stopped without an answer.".to_string()));
                        break;
                    }
                }
            }
        }
        if let Some(r) = done {
            if let Some(d) = self.dupes.take() {
                // an answer for a report that is gone is dropped
                if self.report.as_ref().is_some_and(|rep| rep.tree == d.gen) {
                    self.dupes_ready = Some(r);
                }
            }
            changed = true;
        }
        changed | self.install_dupes()
    }

    fn install_dupes(&mut self) -> bool {
        if self.dupes_ready.is_none() || !self.visible || self.sheet_open() || self.cl.borrow().cleanup.running().is_some() || self.armed.held().is_some() {
            return false;
        }
        match self.dupes_ready.take() {
            Some(Ok(d)) => {
                self.dupes_note = Some(follow::dupes_note(&d, crate::listing::size));
                if let (Some(tree), Some(r)) = (self.analysed.clone(), self.report.as_mut()) {
                    follow::append_findings(r, &tree, &self.cl.borrow().memory, d.findings);
                }
                self.report_changed();
            }
            Some(Err(e)) => self.dupes_note = Some(e),
            None => {}
        }
        self.touch();
        true
    }

    // ---- what is read after a report ---------------------------------------------------------

    /// Growth and the space the scan can't see, taken in as the worker reads them. True when the
    /// page changed.
    pub(super) fn poll_extras(&mut self) -> bool {
        // The live bridge also publishes growth findings from a hidden Advisor.
        if self.blocked.is_some() || !self.visible && !self.mcp_live {
            return false;
        }
        let Some(e) = self.extras.as_mut() else { return false };
        let gen = e.gen;
        while let Ok(x) = e.rx.try_recv() {
            e.held.push(x);
        }
        if e.held.is_empty() || self.report.as_ref().is_none_or(|r| r.tree != gen) {
            return false;
        }
        // growth changes the findings: not under an open review, a running clean-up or a press
        let busy = self.sheet_open() || self.cl.borrow().cleanup.running().is_some() || self.armed.held().is_some();
        let Some(e) = self.extras.as_mut() else { return false };
        let (now, later): (Vec<Extra>, Vec<Extra>) = std::mem::take(&mut e.held).into_iter().partition(|x| !busy || matches!(x, Extra::Hidden(_)));
        e.held = later;
        let changed = !now.is_empty();
        for x in now {
            self.take_extra(x);
        }
        changed
    }

    /// One answer of the read after the report, taken into the report on show.
    pub(super) fn take_extra(&mut self, x: Extra) {
        match x {
            Extra::Growth(g) => {
                self.growth_done = true;
                let (Some(tree), Some(r)) = (self.analysed.clone(), self.report.as_mut()) else { return };
                r.growth = g;
                self.growth_lens = r.growth.as_ref().map(|g| (r.tree, Arc::new(follow::growth_lens(&tree, g))));
                follow::merge_growth(r, &tree, &self.cl.borrow().memory, SystemTime::now());
                self.report_changed();
            }
            Extra::Hidden(h) => {
                self.extras_done = true;
                if let Some(r) = self.report.as_mut() {
                    r.hidden = h;
                }
                self.touch();
            }
        }
    }

    /// A picture's run: History's growth for this scan, read on this thread from the profile's
    /// History folder (the picture's own), as the worker reads it.
    pub fn read_growth_now(&mut self) {
        let (Some(tree), Some(r)) = (self.analysed.clone(), self.report.as_ref()) else { return };
        let free = sprawl_advisor::hidden::free_space(&tree.path_of(sprawl_core::ROOT)).map(|(_, f)| f);
        let began = self.began.unwrap_or_else(SystemTime::now);
        let growth = self.picture_history.clone().and_then(|b| sprawl_advisor::growth::growth(&tree, &b, &r.facts, free, began));
        self.take_extra(Extra::Growth(growth));
    }

    /// A picture's run: the accounting of a whole drive's scan, with the fixture's size as what
    /// the scan found, for `C:\`.
    pub fn read_unseen_now(&mut self) {
        let Some(tree) = self.analysed.clone() else { return };
        let allocated = tree.nodes[sprawl_core::ROOT].allocated;
        let h = sprawl_advisor::hidden::account_parts(std::path::Path::new(r"C:\"), allocated, tree.errors, None);
        self.take_extra(Extra::Hidden(h));
    }

    // ---- the tree and the map ------------------------------------------------------------------

    /// The picked finding's node in the scan on screen.
    pub fn sel_node(&self) -> Option<usize> {
        let r = self.report.as_ref()?;
        let Row::Finding(i) = self.row_of(self.sel.as_ref()?)? else { return None };
        let n = r.nodes.get(i).copied().flatten()?;
        self.analysed.as_ref().filter(|t| t.nodes.len() > n)?;
        Some(n)
    }

    /// "Show in Tree": Tree View on the picked finding's folder (1.0.16's AdvShow).
    pub(super) fn show_in_tree(&mut self) {
        if let Some(n) = self.sel_node() {
            self.want_map = Some(MapAsk::Reveal(n));
        }
    }

    /// Takes the map the window is asked to show.
    pub fn take_map(&mut self) -> Option<MapAsk> {
        self.want_map.take()
    }

    /// What is read after the report is still being read (growth, then the space the scan can't see).
    pub fn extras_pending(&self) -> bool {
        self.extras.is_some() && !self.extras_done
    }

    /// The growth read has not answered yet.
    pub fn growth_pending(&self) -> bool {
        self.extras.is_some() && !self.growth_done
    }

    /// The growth card's folders by node, for a folder that grew: only one of this scan.
    pub fn grew_node(&self, node: usize) -> Option<usize> {
        self.analysed.as_ref().filter(|t| t.nodes.len() > node).map(|_| node)
    }
}
