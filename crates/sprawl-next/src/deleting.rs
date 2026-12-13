//! Delete and Shift+Delete of rows of the scan on screen: Tree View, File View, their map
//! menus, Search's rows of the scan and its Delete button, and the Advisor's direct Delete of a
//! finding with no runnable remedy. 1.0.16's `commands.rs` (`delete`, `delete_single`,
//! `start_check`, `delete_question`, `delete_nodes`, `delete_poll`, `delete_card`) as the port's
//! window state, with the window handed in as a [`Scene`] each time.
//!
//! **This is code that deletes.** Every policy, word and the worker are the one copy in
//! [`sprawl_shell::manual_delete`], which WinUI calls too. What is here is the glue, in
//! 1.0.16's order:
//!
//! 1. A Delete is resolved to nodes of the tree on screen by the window, and refused as
//!    1.0.16 refuses it ([`Deleting::refusal`]: busy, then the row's own refusal).
//! 2. Picked by hand, the check runs on a thread ("Checking what is in there now...", its Stop
//!    and Esc cancel it); the Advisor's Delete is asked at once.
//! 3. The question is drawn over the window ([`Modal::Confirm`]): only a press that begins on
//!    the drawn sheet after the double-click time, the rest of the click sequence that was going
//!    on when it opened swallowed, or Enter or Space (never a repeat) on its button once the
//!    keyboard was moved there, answers yes ([`SheetUi`]).
//! 4. A yes more than a minute after the check began checks again first, and asks again when
//!    more turned up ([`md::after_check`]).
//! 5. At the yes the scan must still be the one asked about with each node at its path, and
//!    each is refused again as at the start ([`Deleting::yes`]); then the worker runs
//!    ([`md::run`]) on exactly the question's paths, taking exactly what the question showed.
//! 6. Its end puts what is there now into the scan ([`Polled::rescans`]) and says what was left.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime};

use mdshared_ui::gfx::Rect;
use mdshared_ui::keys::KeyName;
use sprawl_advisor::clean::Surprises;
use sprawl_core::{Tree, ROOT};
use sprawl_shell::manual_delete::{self as md, AfterCheck, DeleteBasis, DeleteVerb, Effects, Picked, Question, Take};
use sprawl_shell::wiping_logic;

use crate::{find, search_delete, wiping};

use crate::{overwriting as ow, row_action::RowPath};

/// The window as a Delete sees it, made by the window each time it asks (a test makes its own).
pub struct Scene {
    /// The scan as the views show it: the filter's view when a filter is on.
    pub shown: Option<Arc<Tree>>,
    /// The whole scan (never the filter's view of it): what was seen, for the check and the worker.
    pub whole: Option<Arc<Tree>>,
    pub filtered: bool,
    /// When the scan on screen began to be read: anything newer is new.
    pub began: Option<SystemTime>,
    /// The Keep list as the window holds it.
    pub kept: Vec<PathBuf>,
    /// The window's own reason no Delete may start now (a scan, a clean-up or another file
    /// operation, a run that writes nothing, a dated search reading its times).
    pub busy: Option<String>,
    /// The scan on screen by the window's scan generation: what the rescans go into.
    pub scan_id: u64,
    pub volumes: Vec<sprawl_shell::drives::VolumeStamp>,
}

/// A Delete asked about, kept while its check runs and its question is open.
pub struct Ask {
    pub q: Question,
    pub permanent: bool,
    pub picked: Picked,
    /// The scan the question is about: a yes acts only while it is the one on screen.
    pub tree: Arc<Tree>,
    /// Each node asked about, at the path the question names.
    pub nodes: Vec<(usize, PathBuf)>,
    volumes: Vec<sprawl_shell::drives::VolumeStamp>,
    /// One item (1.0.16's `delete_one`) or several (`delete_many_now`): their refusals' words differ.
    pub single: bool,
}

/// A check running before a hand-picked Delete's question.
struct Check {
    rx: mpsc::Receiver<Result<Surprises, String>>,
    stop: Arc<AtomicBool>,
    ask: Ask,
    prior: Option<Surprises>,
    /// When it began: a yes more than [`md::RECHECK_AFTER`] later checks again.
    started: Instant,
}

/// From a Delete's worker.
enum RunMsg {
    Done(md::Finished, Vec<find::Gone>),
    Overwritten(ow::Finished),
}

pub(crate) const PROGRESS_TIMER: &str = "delete-progress";
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

struct WakeOnExit(Arc<dyn Fn() + Send + Sync>);

impl Drop for WakeOnExit {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// A Delete running on its own thread.
pub struct Run {
    rx: mpsc::Receiver<RunMsg>,
    /// The worker always publishes its latest total. The window samples this on its timer.
    progress: Arc<AtomicU64>,
    next_progress: Instant,
    pub stop: Arc<AtomicBool>,
    pub verb: DeleteVerb,
    pub count: usize,
    pub total: u64,
    pub done: u64,
    /// The scan it ran on: its rescans go into that scan only.
    scan_id: u64,
    pub(crate) other: Option<search_delete::Freshness>,
    /// The approved branches, kept in case an overwrite's worker stops without a report.
    overwrite: Vec<ow::Work>,
}

impl Run {
    fn sample_progress(&mut self) -> Option<u64> {
        let bytes = self.progress.load(Ordering::Relaxed);
        (std::mem::replace(&mut self.done, bytes) != bytes).then_some(bytes)
    }
}

/// A button of a drawn sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Btn {
    Yes,
    No,
}

/// A drawn sheet's input: where its buttons were drawn, the press held, the keyboard's button.
#[derive(Default, Debug)]
pub struct SheetUi {
    /// When it was first drawn (None: not yet; no press acts on a sheet never drawn).
    pub opened: Option<Instant>,
    /// The click sequence going on when it opened is swallowed, until a single click.
    pub swallow: bool,
    /// The keyboard is on Yes (it starts on No).
    pub on_yes: bool,
    pub armed: Option<Btn>,
    pub hover: Option<Btn>,
    pub yes: Rect,
    pub no: Rect,
    pub card: Rect,
    /// The body's scroll, its most, and the room it has (set as it is drawn).
    pub scroll: f32,
    pub max_scroll: f32,
    pub visible: f32,
    pub body: Rect,
}

impl SheetUi {
    pub(crate) fn new() -> SheetUi {
        SheetUi { swallow: true, ..SheetUi::default() }
    }

    /// A left press at `(x, y)`, `clicks` its click count, at `now`: the button it may arm.
    /// None for a press on a sheet not yet drawn, within the double-click time of its first
    /// drawing (aimed at what was there before), or the rest of the click sequence that was
    /// going on when it opened.
    pub fn press(&mut self, x: f32, y: f32, clicks: u32, now: Instant, double_click: Duration) -> Option<Btn> {
        self.armed = None;
        let swallowing = self.swallow;
        if clicks < 2 {
            self.swallow = false;
        }
        if (clicks >= 2 && swallowing) || !self.settled(now, double_click) {
            return None;
        }
        let at = self.button_at(x, y);
        self.armed = at;
        at
    }

    /// The sheet has been drawn and up for the double-click time: a press or key now is aimed
    /// at it, not at what was there before.
    pub fn settled(&self, now: Instant, double_click: Duration) -> bool {
        self.opened.is_some_and(|opened| now.saturating_duration_since(opened) >= double_click)
    }

    /// A left release: the button it answers, when the press that began on it is let go on it.
    pub fn release(&mut self, x: f32, y: f32) -> Option<Btn> {
        let armed = self.armed.take()?;
        (self.button_at(x, y) == Some(armed)).then_some(armed)
    }

    pub fn button_at(&self, x: f32, y: f32) -> Option<Btn> {
        if self.yes.w > 0.0 && self.yes.contains(x, y) {
            Some(Btn::Yes)
        } else if self.no.contains(x, y) {
            Some(Btn::No)
        } else {
            None
        }
    }

    /// A key on the sheet at `now` (1.0.16's `dialog_key`): Esc says no; Tab and the arrows
    /// move between the two buttons; Enter and Space press the one the keyboard is on (No until
    /// moved). A repeat does nothing, so a held key never answers; and until the sheet has been
    /// drawn and up for the double-click time (`settled`), the keys that move or press do
    /// nothing either, so keys typed for the window before it came up (Down, then Enter, while
    /// the check card was up) never answer it. `two`: the sheet has a Yes.
    pub fn key(&mut self, name: &KeyName, repeat: bool, two: bool, now: Instant, double_click: Duration) -> Option<Btn> {
        if repeat {
            return None;
        }
        let moves_or_presses = matches!(name, KeyName::Tab | KeyName::Left | KeyName::Right | KeyName::Up | KeyName::Down | KeyName::Enter | KeyName::Space);
        if moves_or_presses && !self.settled(now, double_click) {
            return None;
        }
        match name {
            KeyName::Escape => Some(Btn::No),
            KeyName::Tab | KeyName::Left | KeyName::Right | KeyName::Up | KeyName::Down if two => {
                self.on_yes = !self.on_yes;
                None
            }
            KeyName::Enter | KeyName::Space => Some(if self.on_yes && two { Btn::Yes } else { Btn::No }),
            KeyName::PageUp => {
                self.scroll = (self.scroll - self.visible).max(0.0);
                None
            }
            KeyName::PageDown => {
                self.scroll = (self.scroll + self.visible).min(self.max_scroll);
                None
            }
            KeyName::Home => {
                self.scroll = 0.0;
                None
            }
            KeyName::End => {
                self.scroll = self.max_scroll;
                None
            }
            _ => None,
        }
    }

    pub fn wheel(&mut self, dy: f32) {
        self.scroll = (self.scroll - dy).clamp(0.0, self.max_scroll);
    }
}

/// What is drawn over the window and takes every event while it is up: one at a time, in order.
pub enum Modal {
    /// A message with OK (1.0.16's `tell`).
    Notice { title: String, text: String, overwrite_report: bool, ui: SheetUi },
    Recovery { title: &'static str, text: String, ack: wiping::RecoveryAck, ui: SheetUi },
    /// A Delete's question. `found`: what its check found (None: the Advisor's, asked at once);
    /// `checked`: when that check began.
    Confirm { ask: Box<Ask>, found: Option<Box<Surprises>>, checked: Instant, text: String, danger: bool, ui: SheetUi },
    Other { review: Box<search_delete::Review>, ui: SheetUi },
    Overwrite { ask: ow::Ask, text: String, ui: SheetUi },
    ConfirmWipe { approval: wiping::Approval, ui: SheetUi },
    WipeResult { title: &'static str, text: String, close: bool, ui: SheetUi },
}

impl Modal {
    pub fn ui(&mut self) -> &mut SheetUi {
        match self {
            Self::Notice { ui, .. } | Self::Recovery { ui, .. } | Self::Confirm { ui, .. }
            | Self::Other { ui, .. } | Self::Overwrite { ui, .. } | Self::ConfirmWipe { ui, .. } | Self::WipeResult { ui, .. } => ui,
        }
    }

    pub fn two_buttons(&self) -> bool {
        matches!(self, Self::Confirm { .. } | Self::Other { .. } | Self::Overwrite { .. }
            | Self::ConfirmWipe { .. } | Self::WipeResult { close: true, .. })
    }
}

/// What a poll saw, for the window.
#[derive(Default)]
pub struct Polled {
    pub redraw: bool,
    /// What each path the Delete went through is now, for the scan numbered `rescans_scan`.
    pub rescans: Vec<(PathBuf, Option<Tree>)>,
    pub rescans_scan: u64,
    pub other: Option<OtherChanges>,
    pub overwrite: Option<ow::Change>,
    /// A Delete asked to stop for a close has stopped: the window closes now.
    pub close: bool,
}

pub(crate) struct OtherChanges {
    pub(crate) scan: u64,
    pub(crate) areas: Vec<PathBuf>,
    pub(crate) gone: Vec<find::Gone>,
    pub(crate) recycle_finished: bool,
}

/// The manual Delete's state in the window.
pub struct Deleting {
    check: Option<Check>,
    pub(crate) prep: Option<search_delete::Prep>,
    pub(crate) search_checks: Arc<dyn search_delete::Checks>,
    pub modals: VecDeque<Modal>,
    pub run: Option<Run>,
    pub wipe: Option<wiping::Run>,
    /// Asked to stop for a close: the window closes when it has.
    pub close_after: bool,
    /// The footer's words for the window to show (taken once).
    pub foot: Option<String>,
    fx: Arc<dyn Effects>,
    pub(crate) overwrite_io: Arc<dyn ow::Io>,
    /// Wakes the window when a worker has something (the app's; none in a test).
    wake: Arc<dyn Fn() + Send + Sync>,
    /// Bytes as the window writes them (Options > Sizes in).
    size: fn(u64) -> String,
}

impl Default for Deleting {
    fn default() -> Deleting {
        Deleting::with(Arc::new(md::Live), Arc::new(crate::views_body::wake))
    }
}

impl Deleting {
    /// The Delete with its effects `fx` (the app's [`md::Live`], a test's own) and the window's wake.
    pub fn with(fx: Arc<dyn Effects>, wake: Arc<dyn Fn() + Send + Sync>) -> Deleting {
        Deleting { check: None, prep: None, search_checks: Arc::new(search_delete::Live), modals: VecDeque::new(),
            run: None, wipe: None, close_after: false, foot: None, fx, overwrite_io: Arc::new(ow::Live), wake, size: crate::listing::size }
    }

    /// A Delete running, for a test: nothing runs, its worker is never there.
    #[cfg(test)]
    pub fn pretend_running(&mut self) {
        let (_, rx) = mpsc::channel();
        self.run = Some(Run { rx, progress: Arc::new(AtomicU64::new(0)), next_progress: Instant::now() + PROGRESS_EVERY, stop: Arc::new(AtomicBool::new(false)), verb: DeleteVerb::Recycle, count: 1, total: 1, done: 0, scan_id: 0, other: None, overwrite: Vec::new() });
    }

    /// A check runs before a question.
    #[cfg(test)]
    pub fn checking(&self) -> bool {
        self.check.is_some() || self.prep.is_some()
    }

    /// Something of the Delete's is over the window and takes every event.
    pub fn modal(&self) -> bool {
        !self.modals.is_empty()
    }

    /// The card at the bottom right: a check, Delete or free-space wipe running.
    pub fn card(&self) -> bool {
        self.check.is_some() || self.prep.is_some() || self.is_running()
    }

    pub fn is_running(&self) -> bool {
        self.run.is_some() || self.wipe.is_some()
    }

    pub fn wipe_modal(&self) -> bool {
        self.modals.iter().any(|m| matches!(m, Modal::ConfirmWipe { .. } | Modal::WipeResult { .. }))
    }

    /// A message over the window (1.0.16's `tell`).
    pub fn notice(&mut self, title: &str, text: &str) {
        self.modals.push_back(Modal::Notice { title: title.into(), text: text.into(), overwrite_report: false, ui: SheetUi::new() });
    }

    fn overwrite_report(&mut self, title: &str, text: String) {
        self.modals.push_back(Modal::Notice { title: title.into(), text, overwrite_report: true, ui: SheetUi::new() });
    }

    pub(crate) fn running_overwrite(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.verb == DeleteVerb::Overwrite)
    }

    pub(crate) fn overwrite_report_pending(&self) -> bool {
        self.modals.iter().any(|m| matches!(m, Modal::Notice { overwrite_report: true, .. }))
    }

    pub(crate) fn defer_close_for_overwrite_report(&mut self) -> bool {
        if self.overwrite_report_pending() {
            self.close_after = true;
            return true;
        }
        false
    }

    /// Why no Delete may start now (1.0.16's `delete_busy_refusal`): the window's reason, a
    /// Delete running, then a check before its question.
    pub fn busy(&self, scene: &Scene) -> Option<String> {
        if let Some(why) = &scene.busy {
            return Some(why.clone());
        }
        if self.is_running() {
            return Some(md::BUSY.into());
        }
        (self.check.is_some() || self.prep.is_some()).then(|| md::CHECKING.into())
    }

    pub fn wipe_busy(&self, scene: &Scene) -> Option<String> {
        self.busy(scene).map(|why| match why.as_str() {
            md::BUSY => wiping::BUSY.into(),
            md::READING_TIMES => wiping::READING_TIMES.into(),
            _ => why,
        })
    }

    /// Why node `n` (at `path`) of the scan on screen may not be deleted now (1.0.16's
    /// `delete_refusal_with`).
    pub fn refusal(&self, scene: &Scene, n: usize, path: &std::path::Path, named_ok: bool) -> Option<String> {
        if let Some(why) = self.busy(scene) {
            return Some(why);
        }
        let t = scene.shown.as_ref()?;
        md::node_refusal(t, n, path, named_ok, scene.filtered)
    }

    fn overwrite_refusal(&self, scene: &Scene, n: usize, row: &RowPath) -> Option<String> {
        let path = row.named_path();
        self.refusal(scene, n, path, false)
            .or_else(|| sprawl_shell::wiping_logic::whole_drive_refusal(path))
            .or_else(|| self.overwrite_io.verify(row).err())
    }

    /// Overwrite has its own warning and no consent to take new or protected files.
    pub(crate) fn overwrite(&mut self, scene: &Scene, rows: Vec<(usize, RowPath)>) {
        if self.modal() || rows.is_empty() {
            return;
        }
        let Some(tree) = scene.shown.clone() else { return };
        for (n, row) in &rows {
            if let Some(why) = self.overwrite_refusal(scene, *n, row) {
                self.notice(ow::REFUSED, &why);
                return;
            }
        }
        let picked: Vec<_> = rows.iter().map(|(n, row)| (*n, row.named_path().to_path_buf())).collect();
        let total = picked.iter().map(|(n, _)| tree.nodes[*n].size).sum();
        let text = sprawl_shell::wiping_logic::overwrite_question(&tree, &picked, total, &self.size);
        let ask = ow::Ask { tree, scan: scene.scan_id, rows };
        self.modals.push_back(Modal::Overwrite { ask, text, ui: SheetUi::new() });
    }

    fn overwrite_yes(&mut self, scene: &Scene, ask: ow::Ask) {
        let Some((since, whole)) = scene.began.zip(scene.whole.as_ref()) else {
            self.notice(ow::REFUSED, "Sprawl doesn't know when this scan was read. Scan again first.");
            return;
        };
        for (n, row) in &ask.rows {
            let path = row.named_path();
            let same = scene.scan_id == ask.scan && scene.shown.as_ref().is_some_and(|t| {
                Arc::ptr_eq(t, &ask.tree) && *n != ROOT && *n < t.nodes.len() && t.path_of(*n) == path
            });
            if !same {
                self.notice(ow::REFUSED, &format!("The scan changed while the question was open, so nothing was overwritten.\n\n{}", path.display()));
                return;
            }
            if let Some(why) = self.overwrite_refusal(scene, *n, row) {
                self.notice(ow::REFUSED, &why);
                return;
            }
        }
        let total = ask.rows.iter().map(|(n, _)| ask.tree.nodes[*n].size).sum();
        // A filtered tree keeps the original paths and ancestors. Only the confirmed node
        // is needed to compute the reread scope, while `whole` supplies scan identity.
        let work: Vec<_> = ask.rows.into_iter().map(|(node, row)| {
            let (path, bounded) = crate::mutation_reread::indexed_target(&ask.tree, node, row.named_path());
            let reread = (row.at(&path), bounded);
            ow::Work { row, reread }
        }).collect();
        let spare = md::check_spare(since, scene.kept.clone(), Some(sprawl_advisor::clean::seen_in(whole.clone())), None);
        let skipped = match self.fx.overwrite_exclusions() {
            Ok(paths) => paths,
            Err(why) => { self.notice(ow::REFUSED, &why); return; }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(AtomicU64::new(0));
        let (flag, bytes, fx, io, wake) = (stop.clone(), progress.clone(), self.fx.clone(), self.overwrite_io.clone(), self.wake.clone());
        let queued = work.clone();
        let started = std::thread::Builder::new().spawn(move || {
            let _wake_on_exit = WakeOnExit(wake.clone());
            // The channel must disconnect before the wake on either return or unwind.
            let tx = tx;
            let finished = ow::run(queued, spare, skipped, &flag, fx.as_ref(), io.as_ref(), &mut |n| bytes.store(n, Ordering::Relaxed));
            let _ = tx.send(RunMsg::Overwritten(finished));
        });
        if let Err(e) = started {
            self.notice(ow::REFUSED, &format!("Sprawl couldn't start the overwrite ({e})."));
            return;
        }
        self.run = Some(Run { rx, progress, next_progress: Instant::now() + PROGRESS_EVERY, stop, verb: DeleteVerb::Overwrite, count: work.len(), total, done: 0, scan_id: ask.scan, other: None, overwrite: work });
        self.foot = Some("Overwriting and deleting...".into());
    }

    /// Delete one node of the scan on screen (1.0.16's `delete_single`). Nothing while a sheet
    /// is up: it takes every event, and no Delete is asked for under it (here, for any route).
    pub fn one(&mut self, scene: &Scene, n: usize, permanent: bool, picked: Picked) {
        if self.modal() {
            return;
        }
        let Some(t) = scene.shown.clone().filter(|t| n < t.nodes.len()) else { return };
        let path = t.path_of(n);
        if let Some(why) = self.refusal(scene, n, &path, picked == Picked::ByHand) {
            self.notice("Not deleted", &why);
            return;
        }
        let q = md::question_one(&t, n, permanent, picked, &self.size);
        let ask = Ask { q, permanent, picked, tree: t, nodes: vec![(n, path)], volumes: scene.volumes.clone(), single: true };
        self.ask_after_check(scene, ask);
    }

    /// Delete several nodes of the scan on screen (1.0.16's `delete_nodes`).
    pub fn many(&mut self, scene: &Scene, nodes: Vec<usize>, permanent: bool, picked: Picked) {
        if self.modal() {
            return;
        }
        let Some(t) = scene.shown.clone() else { return };
        if nodes.is_empty() || nodes.iter().any(|&n| n >= t.nodes.len()) {
            return;
        }
        for &n in &nodes {
            let path = t.path_of(n);
            if let Some(why) = self.refusal(scene, n, &path, picked == Picked::ByHand) {
                self.notice("Not deleted", &format!("{why}\n\n{}\n\nNothing was deleted.", path.display()));
                return;
            }
        }
        let q = md::question_many(&t, &nodes, permanent, picked, &self.size);
        let picked_nodes = nodes.iter().map(|&n| (n, t.path_of(n))).collect();
        let ask = Ask { q, permanent, picked, tree: t, nodes: picked_nodes, volumes: scene.volumes.clone(), single: false };
        self.ask_after_check(scene, ask);
    }

    /// The Advisor's direct Delete of the finding at `path`, whose row is node `n` (1.0.16's
    /// "AdvDelete"): the row must still be the finding's path in the scan on screen; then
    /// strictly, to the Recycle Bin.
    pub fn advisor(&mut self, scene: &Scene, n: usize, path: &std::path::Path) {
        if self.modal() {
            return;
        }
        if scene.shown.as_ref().is_none_or(|t| md::advisor_stale(t, n, path)) {
            self.notice("Not deleted", md::ADVISOR_STALE);
            return;
        }
        self.one(scene, n, false, Picked::Strict);
    }

    /// Picked by hand, first look at what is there now; anything else is asked at once and takes
    /// nothing more (1.0.16's `ask_after_check`).
    fn ask_after_check(&mut self, scene: &Scene, ask: Ask) {
        if ask.picked == Picked::Strict {
            let (text, danger) = ask.q.shown(None);
            self.modals.push_back(Modal::Confirm { ask: Box::new(ask), found: None, checked: Instant::now(), text, danger, ui: SheetUi::new() });
            return;
        }
        self.start_check(scene, ask, None);
    }

    /// The check for `ask`; `prior` is what an earlier check of it found (1.0.16's `start_check`).
    fn start_check(&mut self, scene: &Scene, ask: Ask, prior: Option<Surprises>) {
        self.cancel_check();
        let Some(began) = scene.began else {
            self.notice("Not deleted", "Sprawl doesn't know when this scan was read. Scan again first.");
            return;
        };
        let spare = md::check_spare(began, scene.kept.clone(), scene.whole.clone().map(sprawl_advisor::clean::seen_in), ask.q.warned.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (flag, paths, fx, wake) = (stop.clone(), ask.q.paths.clone(), self.fx.clone(), self.wake.clone());
        // what the question before couldn't read: the check notes which of it it reads itself
        let watch: Vec<PathBuf> = prior.as_ref().map(|p| p.unseen.clone()).unwrap_or_default();
        std::thread::spawn(move || {
            let found = md::check(&paths, spare, &flag, &watch, fx.as_ref());
            let _ = tx.send(found);
            wake();
        });
        self.check = Some(Check { rx, stop, ask, prior, started: Instant::now() });
    }

    /// Stop a running check, if any: nothing is asked or deleted (Esc, Stop, another tab).
    pub fn cancel_check(&mut self) -> bool {
        if let Some(prep) = self.prep.take() {
            prep.progress.cancel();
            self.foot = Some(String::new());
            return true;
        }
        match self.check.take() {
            Some(c) => {
                c.stop.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    /// The card's Stop cancels a check, stops cipher, or stops a Delete after the item it is on.
    pub fn stop(&mut self) {
        self.cancel_check();
        if let Some(r) = &self.run {
            r.stop.store(true, Ordering::Relaxed);
        }
        if let Some(wipe) = &self.wipe {
            wipe.stop.store(true, Ordering::Relaxed);
        }
    }

    /// The sheet on top answered `btn`. True when a reviewed result allows closing.
    pub fn answer(&mut self, scene: &Scene, btn: Btn) -> bool {
        let Some(m) = self.modals.pop_front() else { return false };
        if matches!(m, Modal::Notice { overwrite_report: true, .. }) {
            return std::mem::take(&mut self.close_after);
        }
        if btn != Btn::Yes {
            return false;
        }
        match m {
            Modal::Confirm { ask, found, checked, .. } => match found {
                // counted from when the check began: what it saw is that old
                Some(found) if checked.elapsed() > md::RECHECK_AFTER => self.start_check(scene, *ask, Some(*found)),
                Some(found) => self.yes(scene, *ask, md::take_of(&found)),
                None => self.yes(scene, *ask, Take::default()),
            },
            Modal::Overwrite { ask, .. } => self.overwrite_yes(scene, ask),
            Modal::ConfirmWipe { approval, .. } => self.start_wipe(scene, approval),
            Modal::WipeResult { close, .. } => return close,
            // The window handles Other and Recovery because they need Search or profile state.
            Modal::Notice { .. } | Modal::Other { .. } | Modal::Recovery { .. } => {}
        }
        false
    }

    fn start_wipe(&mut self, scene: &Scene, approval: wiping::Approval) {
        if let Some(why) = self.wipe_busy(scene) {
            self.notice("Not wiped", &format!("{why}\n\nNothing was wiped."));
            return;
        }
        match wiping::Run::start(approval, self.wake.clone()) {
            Ok(run) => {
                self.foot = Some(run.title());
                self.wipe = Some(run);
            }
            Err(why) => self.notice(why.title, &why.text),
        }
    }

    pub(crate) fn worker_wake(&self) -> Arc<dyn Fn() + Send + Sync> { self.wake.clone() }

    pub(crate) fn review_other(&mut self, prep: search_delete::Prep, done: Result<search_delete::Prepared, String>) {
        match done.and_then(|done| prep.review(done, self.size)) {
            Ok(review) => self.modals.push_back(Modal::Other { review: Box::new(review), ui: SheetUi::new() }),
            Err(why) => self.notice("Not deleted", &why),
        }
    }

    pub(crate) fn start_other(&mut self, scene: &Scene, review: search_delete::Review, places: Vec<Arc<find::Place>>) {
        let (count, total) = (review.paths().count(), review.total());
        let areas = review.paths().map(PathBuf::from).collect();
        let permanent = review.permanent;
        let (fresh, requests) = mpsc::channel();
        let places_in_selection: std::collections::BTreeSet<_> = review.selection.rows.iter().map(|&(place, _)| place).collect();
        let other = search_delete::Freshness { selection: review.selection.clone(), places: places_in_selection.into_iter().collect(), rx: requests, areas };
        self.spawn_run(scene, permanent, count, total, Some(other), move |work, progress| review.run(work, fresh, &places, progress));
    }

    fn poll_wipe(&mut self) -> Polled {
        let Some(run) = &mut self.wipe else { return Polled::default() };
        if run.pending.is_none() {
            let result = run.result.try_recv();
            if matches!(result, Err(mpsc::TryRecvError::Empty)) { return Polled::default(); }
            run.pending = Some(result);
        }
        if run.cleanup.strong_count() != 0 {
            self.foot = Some(run.title());
            return Polled { redraw: true, ..Polled::default() };
        }
        let mut result = run.pending.take().unwrap();
        let late_mount = run.mount_cleanup.take_note();
        if let (Ok(wiped), Some(note)) = (&mut result, &late_mount) {
            wiped.outcome.notes.push(note.clone());
        }
        let close = run.close_after;
        self.wipe = None;
        self.foot = Some(String::new());
        let (title, mut text) = match result {
            Ok(wiped) if !close || wiping_logic::says_before_closing(&wiped) => wiping_logic::wipe_words_after_cleanup(&wiped),
            Err(_) => (
                "Free space wipe ended unexpectedly",
                [
                    "The wipe worker stopped without reporting the result. Check the drive after Windows has stopped cipher and inspect any EFSTMPWP folder it left behind.",
                    late_mount.as_deref().unwrap_or(""),
                ].into_iter().filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n\n"),
            ),
            _ => return Polled { redraw: true, close: true, ..Polled::default() },
        };
        if close {
            text.push_str("\n\nChoose Close Sprawl to continue closing the window.");
        }
        self.modals.push_back(Modal::WipeResult { title, text, close, ui: SheetUi::new() });
        Polled { redraw: true, ..Polled::default() }
    }

    /// "Yes": every node checked again (the same scan, each still where it was, each still
    /// allowed) before any goes, then deleted (1.0.16's `delete_one` and `delete_many_now`).
    fn yes(&mut self, scene: &Scene, ask: Ask, mut take: Take) {
        // what the warning didn't name stays, whatever else would grant it
        take.unnamed = ask.q.unnamed.clone();
        let by_hand = ask.picked == Picked::ByHand;
        for (n, path) in &ask.nodes {
            let same = scene.shown.as_ref().is_some_and(|t| Arc::ptr_eq(t, &ask.tree) && *n < t.nodes.len() && *n != ROOT && t.path_of(*n) == *path);
            if !same {
                let text = if ask.single { format!("{}\n\n{}", md::SCAN_CHANGED_ONE, path.display()) } else { md::SCAN_CHANGED_ONE.to_string() };
                self.notice("Not deleted", &text);
                return;
            }
            if let Some(why) = self.refusal(scene, *n, path, by_hand) {
                let text = if ask.single { why } else { format!("{why}\n\n{}\n\nNothing was deleted.", path.display()) };
                self.notice("Not deleted", &text);
                return;
            }
        }
        let paths: Vec<_> = ask.nodes.into_iter().map(|(_, p)| p).collect();
        if let Err(why) = sprawl_shell::drives::verify_scan_volumes(&ask.volumes, paths.iter().map(PathBuf::as_path), |path| self.search_checks.stamp(path)) {
            self.notice("Not deleted", &why);
            return;
        }
        self.start_run(scene, paths, ask.volumes, ask.permanent, ask.q.warned, take);
    }

    /// The worker on its own thread (1.0.16's `manual_delete_paths` and `manual_delete_with`).
    fn start_run(&mut self, scene: &Scene, paths: Vec<PathBuf>, volumes: Vec<sprawl_shell::drives::VolumeStamp>, permanent: bool, warned: md::Warned, take: Take) {
        if self.run.is_some() {
            return;
        }
        let Some(since) = scene.began else { return };
        // what the scan says they hold, for the card's bar
        let total: u64 = scene.whole.as_ref().map_or(0, |t| paths.iter().filter_map(|p| sprawl_advisor::find_path(t, p)).map(|n| t.nodes[n].size).sum());
        let mut basis = DeleteBasis { since, seen: scene.whole.clone().map(sprawl_advisor::clean::seen_in), total, precheck: None, more: false, warned, take };
        self.spawn_run(scene, permanent, paths.len(), total, None, move |work, progress| {
            use sprawl_shell::drives::verify_scan_volumes;
            if let Err(why) = verify_scan_volumes(&volumes, paths.iter().map(PathBuf::as_path), |path| work.checks.stamp(path)) {
                return (md::Finished { notes: vec![why], ..Default::default() }, Vec::new());
            }
            let checks = work.checks.clone();
            basis.precheck = Some(Arc::new(move |path| verify_scan_volumes(&volumes, [path], |p| checks.stamp(p)).err()));
            (md::run(paths, permanent, basis, work.kept, work.skipped, work.stop, work.effects, progress), Vec::new())
        });
    }

    fn spawn_run(&mut self, scene: &Scene, permanent: bool, count: usize, total: u64, other: Option<search_delete::Freshness>, run: impl FnOnce(search_delete::Work<'_>, &mut dyn FnMut(u64)) -> (md::Finished, Vec<find::Gone>) + Send + 'static) {
        // what was kept and skipped when the user said yes; each item adds what is kept and
        // skipped by then (a folder skipped in Settings meanwhile is never deleted)
        let confirmed = scene.kept.clone();
        let skipped_at_confirmation = self.fx.exclusions();
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(AtomicU64::new(0));
        let (flag, bytes, fx, wake) = (stop.clone(), progress.clone(), self.fx.clone(), self.wake.clone());
        let checks = self.search_checks.clone();
        std::thread::spawn(move || {
            let _wake_on_exit = WakeOnExit(wake.clone());
            let tx = tx;
            let work = search_delete::Work { effects: fx.as_ref(), kept: confirmed, skipped: skipped_at_confirmation, stop: &flag, wake: wake.clone(), checks };
            let (f, gone) = run(work, &mut |n| bytes.store(n, Ordering::Relaxed));
            let _ = tx.send(RunMsg::Done(f, gone));
        });
        let verb = if permanent { DeleteVerb::Forever } else { DeleteVerb::Recycle };
        self.run = Some(Run { rx, progress, next_progress: Instant::now() + PROGRESS_EVERY, stop, verb, count, total, done: 0, scan_id: scene.scan_id, other, overwrite: Vec::new() });
        self.foot = Some(md::foot_start(permanent).into());
    }

    pub(crate) fn progress_due(&self) -> Option<Instant> {
        self.run.as_ref().map(|run| run.next_progress)
    }

    /// Refresh the card and footer even when the worker has moved on to a long item.
    pub(crate) fn poll_progress(&mut self, now: Instant) -> bool {
        let Some(run) = self.run.as_mut().filter(|run| now >= run.next_progress) else { return false };
        run.next_progress = now + PROGRESS_EVERY;
        let Some(bytes) = run.sample_progress() else { return false };
        if !run.stop.load(Ordering::Relaxed) {
            self.foot = Some(md::foot_progress(run.verb, &(self.size)(bytes)));
        }
        true
    }

    /// On the window's wakes: a check's answer (asked about once it is here) and a Delete's
    /// end (1.0.16's `delete_check_poll` and `delete_poll`). The timer samples progress.
    pub fn poll(&mut self, scene: &Scene) -> Polled {
        if self.wipe.is_some() {
            return self.poll_wipe();
        }
        let mut out = Polled::default();
        if let Some(c) = &self.check {
            match c.rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {}
                Ok(found) => {
                    let c = self.check.take().unwrap();
                    out.redraw = true;
                    if !scene.shown.as_ref().is_some_and(|t| Arc::ptr_eq(t, &c.ask.tree)) {
                        self.foot = Some(md::SCAN_CHANGED_CHECKING.into());
                    } else {
                        match md::after_check(found, c.prior) {
                            AfterCheck::Refused(why) => self.notice("Not deleted", &md::check_refused(&why)),
                            AfterCheck::Go(take) => self.yes(scene, c.ask, take),
                            AfterCheck::Ask(found) => {
                                let (text, danger) = c.ask.q.shown(Some(&found));
                                self.modals.push_back(Modal::Confirm { ask: Box::new(c.ask), found: Some(Box::new(found)), checked: c.started, text, danger, ui: SheetUi::new() });
                            }
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.check = None;
                    out.redraw = true;
                    self.foot = Some(md::CHECK_LOST.into());
                }
            }
        }
        let Some(run) = &mut self.run else { return out };
        let (done, overwritten, gone) = match run.rx.try_recv() {
            Ok(RunMsg::Done(f, gone)) => (Some((f, gone)), None, false),
            Ok(RunMsg::Overwritten(f)) => (None, Some(f), false),
            Err(mpsc::TryRecvError::Empty) => return out,
            Err(mpsc::TryRecvError::Disconnected) => (None, None, true),
        };
        // Receive the terminal message before sampling, so the worker's final total is
        // visible. Take it before handling completion, which retires the card and its timer.
        run.sample_progress();
        if let Some((f, gone)) = done {
            let run = self.run.take().unwrap();
            out.redraw = true;
            // a close waiting for the Delete is the window's now; what the Delete did is still
            // taken in and said, for a window whose close is called off after all (another
            // page's question)
            out.close = std::mem::take(&mut self.close_after);
            self.foot = Some(md::foot_done(f.took_new));
            out.rescans = f.results;
            out.rescans_scan = run.scan_id;
            let all_held = run.other.is_some() && f.touched.is_empty();
            if run.other.is_some() {
                out.other = Some(OtherChanges { scan: run.scan_id, areas: f.touched, gone, recycle_finished: run.verb == DeleteVerb::Recycle });
            }
            let late = if f.took_new > 0 { md::late_text(&f.late) } else { String::new() };
            if let Some((title, body)) = md::end_message(Vec::new(), f.notes, &late) {
                self.notice(if all_held { "Not deleted" } else { title }, &body);
            }
        } else if let Some(mut finished) = overwritten {
            let run = self.run.take().unwrap();
            out.redraw = true;
            self.foot = Some(String::new());
            if !finished.change.areas.is_empty() {
                finished.change.scan = run.scan_id;
                out.overwrite = Some(finished.change);
            }
            if let Some((title, body)) = md::overwrite_end_message(finished.damaged, finished.notes, finished.stopped.as_deref()) {
                self.overwrite_report(title, body);
            } else {
                out.close = std::mem::take(&mut self.close_after);
            }
        } else if gone {
            let run = self.run.take().unwrap();
            out.redraw = true;
            if run.verb == DeleteVerb::Overwrite {
                out.overwrite = Some(ow::Change::interrupted(run.scan_id, run.overwrite));
                self.foot = Some(String::new());
                self.overwrite_report("Overwrite stopped unexpectedly", "Some files may have been partly overwritten. Scan again to see what is there now.".into());
            } else {
                if let Some(other) = run.other {
                    out.other = Some(OtherChanges { scan: run.scan_id, areas: other.areas, gone: Vec::new(), recycle_finished: false });
                }
                out.close = std::mem::take(&mut self.close_after);
                self.foot = Some(md::STOPPED_UNEXPECTEDLY.into());
            }
        }
        let _ = scene;
        out
    }

    /// The window is asked to close (1.0.16's `ask_close`): with a Delete running, asked first
    /// (`ask(title, text, button)`), then stopped after the item in hand and the window closed
    /// when it has ([`Polled::close`]). True when the window stays open for now. A check is
    /// only a look: it is cancelled and the window closes.
    pub fn hold_close(&mut self, ask: &mut dyn FnMut(&str, &str, &str) -> bool) -> bool {
        if self.wipe_modal() || (self.wipe.is_some() && self.modal()) {
            return true;
        }
        if let Some(wipe) = &mut self.wipe {
            if wipe.pending.is_some() {
                return !ask("Close Sprawl?", "Windows hasn't confirmed that cipher stopped. Sprawl is holding the private mount and other protections while it checks. If you close now, restart Sprawl as administrator to check the mount, and inspect EFSTMPWP after cipher has stopped.", "Close anyway");
            }
            let (title, text, button) = wiping::CLOSE_QUESTION;
            if !wipe.close_after && ask(title, text, button) {
                wipe.stop.store(true, Ordering::Relaxed);
                wipe.close_after = true;
                self.foot = Some("Stopping cipher, then closing...".into());
            }
            return true;
        }
        self.cancel_check();
        if self.defer_close_for_overwrite_report() {
            return true;
        }
        let Some(run) = &self.run else { return false };
        if self.close_after {
            return true;
        }
        let (title, words, button) = md::close_question(run.verb);
        if ask(title, &words, button) {
            run.stop.store(true, Ordering::Relaxed);
            self.close_after = true;
            self.foot = Some("Stopping the Delete, then closing...".into());
        }
        true
    }

    /// The card's last line: what Stop does while a Delete runs; while the check runs its line
    /// under the bar says that (Stop cancels), so only that Sprawl stays usable.
    pub fn card_note(&self) -> &'static str {
        if self.wipe.is_some() {
            return "Sprawl checks the reviewed volume before running Windows' cipher. The wipe can take hours.";
        }
        match self.run.as_ref().map(|run| run.verb) {
            Some(DeleteVerb::Overwrite) => "You can keep using Sprawl meanwhile. Stop finishes the current file, then stops.",
            Some(_) => md::CARD_NOTE,
            None => md::CHECK_NOTE,
        }
    }

    /// The card's words: its title, the line under the bar and the bar's share.
    pub fn card_words(&self) -> Option<(String, String, f64)> {
        if let Some(wipe) = &self.wipe {
            return Some((wipe.title(), String::new(), 0.0));
        }
        if let Some(r) = &self.run {
            let title = if r.stop.load(Ordering::Relaxed) {
                if r.verb == DeleteVerb::Overwrite { "Stopping after the current file...".into() } else { md::STOPPING.to_string() }
            } else { md::card_title(r.verb, r.count) };
            let (sub, share) = md::card_sub(r.done, r.total, &self.size);
            return Some((title, sub, share));
        }
        if let Some(prep) = &self.prep {
            return Some(prep.words());
        }
        self.check.as_ref().map(|_| (md::CHECK_TITLE.to_string(), md::CHECK_SUB.to_string(), 0.0))
    }
}

impl Deleting {
    /// A picture's run (`--delete <step>`): the Delete's card, question or message as the window
    /// shows it, made from the scan on screen without a check or a worker (a picture deletes
    /// nothing). The question's words are the real ones for the scan's first items; `step` names
    /// what its check found: `recycle`, `permanent` (three items), `new`, `kept`, `named` (the
    /// name-protection warning), `unseen`, `replaced`; or `check`, `running`, `refused`, `left`,
    /// `late`, `advisor`.
    pub fn picture(&mut self, scene: &Scene, step: &str) -> Result<(), String> {
        let t = scene.shown.clone().ok_or("--delete needs --scan <folder>")?;
        let mut kids = t.nodes[ROOT].children.clone();
        kids.sort_by_key(|&k| std::cmp::Reverse(t.nodes[k].size));
        let first = *kids.first().ok_or("the scan is empty")?;
        let path = t.path_of(first);
        let some = |name: &str| path.join(name);
        let mut found = Surprises { all_new: Some(Vec::new()), ..Surprises::default() };
        let (permanent, picked, nodes) = match step {
            "permanent" => (true, Picked::ByHand, kids.iter().copied().take(3).collect::<Vec<_>>()),
            "advisor" => (false, Picked::Strict, vec![first]),
            _ => (false, Picked::ByHand, vec![first]),
        };
        match step {
            "recycle" | "permanent" | "advisor" | "named" => {}
            "new" => {
                found.new = (1..=6).map(|i| some(&format!("build-output-{i}.obj"))).collect();
                found.new_count = 9;
            }
            "kept" => {
                found.kept = vec![some("keep-this")];
                found.kept_count = 1;
                found.kept_all = found.kept.clone();
                found.keeps = found.kept.clone();
            }
            "unseen" => found.unseen = vec![some("locked-by-another-user")],
            "replaced" => found.replaced = vec![sprawl_advisor::clean::Replaced { path: path.clone(), id: 1, volume: None }],
            "check" | "running" | "refused" | "left" | "late" => {}
            other => return Err(format!("no Delete step {other}")),
        }
        let q = if nodes.len() == 1 { md::question_one(&t, first, permanent, picked, &self.size) } else { md::question_many(&t, &nodes, permanent, picked, &self.size) };
        let mut q = q;
        if step == "named" {
            // the warning as a leftover browser profile outside AppData makes it
            q.warning = format!("Careful: this looks like saved passwords, cookies, site storage, chat data, a password vault, mail, a wallet or a disk image:\n{}  (?:\\**\\Default\\Login Data)\n{}  (?:\\**\\Network\\Cookies)\n\nGo ahead only if you don't need it (a test or leftover browser profile, say). Sprawl would normally leave these alone.\n\n", some(r"Default\Login Data").display(), some(r"Default\Network\Cookies").display());
            q.danger = true;
        }
        let ask = Ask { q, permanent, picked, tree: t.clone(), nodes: nodes.iter().map(|&n| (n, t.path_of(n))).collect(), volumes: scene.volumes.clone(), single: nodes.len() == 1 };
        match step {
            "check" => {
                let (_tx, rx) = mpsc::channel();
                self.check = Some(Check { rx, stop: Arc::new(AtomicBool::new(false)), ask, prior: None, started: Instant::now() });
            }
            "running" => {
                let (_tx, rx) = mpsc::channel();
                let total: u64 = nodes.iter().map(|&n| t.nodes[n].size).sum::<u64>().max(1);
                let done = total * 2 / 5;
                self.run = Some(Run { rx, progress: Arc::new(AtomicU64::new(done)), next_progress: Instant::now() + PROGRESS_EVERY, stop: Arc::new(AtomicBool::new(false)), verb: DeleteVerb::Recycle, count: 1, total, done, scan_id: scene.scan_id, other: None, overwrite: Vec::new() });
            }
            "refused" => self.notice("Not deleted", &format!("{}\n\nis protected (it matches ?:\\Windows). Deleting it could break Windows, an app or your profile.", r"C:\Windows\System32")),
            "left" => {
                let notes = vec![
                    format!("{}: in use by another program", some("app.log").display()),
                    format!("{}: left alone: 2 items on your Keep list or in a folder skipped in Settings", path.display()),
                ];
                let (title, body) = md::end_message(Vec::new(), notes, "").unwrap_or_default();
                self.notice(title, &body);
            }
            "late" => {
                let late = md::late_text(&md::Late { count: 2, paths: vec![some("new-1.tmp"), some("new-2.tmp")], untracked: false });
                let (title, body) = md::end_message(Vec::new(), Vec::new(), &late).unwrap_or_default();
                self.notice(title, &body);
            }
            "advisor" => {
                let (text, danger) = ask.q.shown(None);
                self.modals.push_back(Modal::Confirm { ask: Box::new(ask), found: None, checked: Instant::now(), text, danger, ui: SheetUi::new() });
            }
            _ => {
                let (text, danger) = ask.q.shown(Some(&found));
                self.modals.push_back(Modal::Confirm { ask: Box::new(ask), found: Some(Box::new(found)), checked: Instant::now(), text, danger, ui: SheetUi::new() });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
