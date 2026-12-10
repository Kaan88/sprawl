//! The Cleaners tab, redesigned (the port's mockup `cl-new`, plan Part 4 step 2): a summary
//! bar at the top, a rail of kinds at the left, the outline of applications and their parts in
//! the middle, a details pane at the right, privacy cleaners and the sources of cleaners as rail
//! entries, and one shared bar at the bottom that keeps its shape.
//!
//! What it shows is 1.0.16's: the tab reads the folders the cleaners look at on a worker (as the
//! WinUI front end's own read does when no scan covers them), analyses them with the Advisor's
//! report ([`sprawl_shell::advisor_report`]) and lists the applications and parts as
//! [`sprawl_shell::cleaners_rows`] lays them out. The UI never waits: the read reports its count
//! as it goes and wakes the window when it is done. Ticks are the shared clean-up's
//! ([`Cleanup`]): an application's tick, a part's, a privacy part's one by one, Tick the safe
//! ones, Untick all, tick enough for a goal and Tick my usual ones, each as 1.0.16 does it. The
//! user's ticks are remembered in the Advisor's memory as 1.0.16 remembers them, and put back
//! each time the tab opens unless Settings > Cleaning says not to.
//!
//! The model is plain state: [`CleanersPage`] holds the read, the ticks and what is open;
//! `cleaners_draw` lays the page out and paints it from that state, and records where things
//! are for the events here.
//!
//! Review and Preview are the shared clean-up flow's (`clean_flow`, the Advisor's step, which goes
//! through the safety review): Review opens the same review sheet as the Advisor, over this
//! page's own read, and the clean-up runs and ends in this page's bar and pane as it does on
//! the Advisor; Preview counts what the ticks would remove without removing anything. The
//! memory and the ticks here are the ones the Advisor uses too (`advisor_page` holds this page).
//!
//! Deliberately not here: a wipe, and anything that writes a rule. The AI's pane, the community
//! fetch and the approval of the AI's cleaners are not wired either. A picture's run
//! (`--screenshot`) reads the folders on its own thread and never writes.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::SystemTime;

use mdshared_ui::controls::checkbox::State as TickState;
use mdshared_ui::controls::field::FramedField;
use mdshared_ui::cursor::Cursor;
use mdshared_ui::gfx::{Painter, Rect};
use mdshared_ui::host::{Button, Cx, Event};
use mdshared_ui::keys::KeyName;
use mdshared_ui::press::Armed;
use mdshared_ui::textfield::{FieldInput, FieldOutcome};
use sprawl_advisor::cleaners::{Class, Presence, GROUPS};
use sprawl_advisor::memory::Memory;
use sprawl_advisor::{Finding, Risk, Source};
use sprawl_core::{Progress, Tree};
use sprawl_shell::advisor_report::{analyse, Report};
use sprawl_shell::cleaners_logic::{status_parts, OwnFailed, UNCLAIMED_MAX, UNCLAIMED_MIN};
use sprawl_shell::cleaners_rows::{self as rows, app_tick_takes, box_takes, cleaner_layout, own_failed_drops, ClRow, PartRow, OWN_GEN};
use sprawl_shell::cleanup_logic::{enough_ticks, key, safe_ticks, still_tickable, untickable, Cleanup};
use sprawl_shell::settings::Settings;

use crate::clean_flow::{self, Active, FlowState, Origin};
use crate::flow_draw::FlowHit;
use crate::tabs::{Body, Frame, Picture, Took};

/// The settings key of Settings > Cleaning, "Open Cleaners with my usual ticks".
pub const USUAL_TICKS_KEY: &str = "clUsualTicks";
/// How long the tab's own read stays good: an older one is read again when the tab opens.
const FRESH_SECS: u64 = 300;
/// What the bar says for a button whose step is not built yet (the Settings page's wording).
pub const NOT_HERE_AI: &str = "Not available here: this preview does not ask the AI.";
pub const NOT_HERE_SETTING: &str = "Not available here: change it in Sprawl's Settings.";
pub const NOT_HERE_FETCH: &str = "Not available here: this preview does not fetch them.";
/// The timer of a text selection that scrolls at the edge of the goal box.
pub const GOAL_TIMER: &str = "cleaners-goal";
/// The details' tag for a part whose risk says it regrows (Green: "comes back by itself when
/// needed").
pub const COMES_BACK_TAG: &str = "Comes back by itself";
pub const NOT_HERE_APPROVE: &str = "Not available here: this preview does not change your rules.";

/// The rail's entries: the kinds of application, the privacy cleaners, and where cleaners
/// come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Entry {
    All,
    /// A kind, by its index in `GROUPS`.
    Kind(usize),
    Browsers,
    Explorer,
    BuiltIn,
    Community,
    Proposed,
    Unknown,
}

/// What is shown in the details pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sel {
    /// A cleaner's part, by its key.
    Part(String),
    /// A privacy part, by its index in the report's `privacy`.
    Privacy(usize),
    /// What was read for this list, and what was left out (the summary's Details).
    Status,
    /// What Preview counted (the exact files the ticks would remove).
    Preview,
}

/// Where a press can land.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Rail(Entry),
    Check,
    StatusDetails,
    /// An application's row (opens or closes it), by its index in the rows.
    App(usize),
    AppTick(usize),
    /// A part's row (shows it in the details), by its application and its index there.
    Part(usize, usize),
    PartTick(usize, usize),
    Privacy(usize),
    PrivacyTick(usize),
    Usual,
    TickSafe,
    Untick,
    Goal,
    GoalTick,
    Preview,
    Review,
    AskTab,
    KeepMore,
    Definition,
    Files,
    Explorer,
    AskPart,
    Fetch,
    CommunitySwitch,
    LeftOut,
    Approve,
    AskUnknown,
    /// The list's scroll bar, the details pane's and the rail's.
    ListBar,
    SideBar,
    RailBar,
    /// The clean-up flow's pieces: the review sheet, the run's bar, the result.
    Flow(FlowHit),
    /// Preview's Close.
    PreviewClose,
}

impl From<FlowHit> for Hit {
    fn from(h: FlowHit) -> Hit {
        Hit::Flow(h)
    }
}

/// The cleaners' folders as read by the tab itself, and the report made from them.
pub struct Own {
    pub tree: Arc<Tree>,
    pub report: Report,
    /// When the read began: anything newer stays, as with a scan.
    pub began: SystemTime,
    pub roots: usize,
    /// Folders the cleaners look at that couldn't be opened, with Windows' reason.
    pub unread: Vec<(PathBuf, String)>,
}

/// What a read sends back: the memory when it was read for it, and the read.
type Answer = (Option<Result<Memory, String>>, Option<HashSet<String>>, Result<Own, OwnFailed>);

/// A read going on.
struct Reading {
    progress: Arc<Progress>,
    rx: Receiver<Answer>,
}

/// Wakes the window a few times a second while a read goes on, so its count moves; stops when
/// the read is done or dropped.
fn keep_awake(done: Arc<std::sync::atomic::AtomicBool>, progress: Arc<Progress>) {
    std::thread::spawn(move || {
        // at most ten minutes of it, whatever happens to the read
        for _ in 0..2400 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if progress.is_cancelled() || done.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            crate::views_body::wake();
        }
    });
}

/// What the last draw laid out, for the events after it.
#[derive(Default, Clone, Debug)]
pub struct Geo {
    pub hits: Vec<(Rect, Hit)>,
    pub list: Rect,
    pub list_content: f32,
    pub list_bar: Option<(Rect, Rect)>,
    pub side: Rect,
    pub side_content: f32,
    pub side_bar: Option<(Rect, Rect)>,
    pub rail: Rect,
    pub rail_content: f32,
    pub rail_bar: Option<(Rect, Rect)>,
    pub goal: Rect,
    /// The review sheet's list and how tall its content is (for its wheel).
    pub sheet_list: Rect,
    pub sheet_content: f32,
}

pub struct CleanersPage {
    /// Settings > Cleaning, "Show privacy cleaners".
    pub privacy_on: bool,
    /// Settings > Cleaning, "Open Cleaners with my usual ticks".
    pub usual_ticks: bool,
    /// Settings > Cleaning, "Send my own files to the Recycle Bin instead of deleting them".
    pub recycle_on: bool,
    /// A picture's run: nothing is written, the read is made on the caller's thread.
    pub picture: bool,
    /// A picture of the read as it goes: its answer is not taken.
    frozen: bool,
    pub memory: Memory,
    memory_base: Option<Memory>,
    memory_loaded: bool,
    pub memory_error: Option<String>,
    pub own: Option<Own>,
    reading: Option<Reading>,
    pub own_failed: Option<OwnFailed>,
    own_count: u64,
    /// The folders the cleaners look at, and the large ones the quick read leaves out.
    roots: Option<(Vec<PathBuf>, Vec<PathBuf>)>,
    /// The applications and parts of the report on show, in order.
    pub rows: Vec<ClRow>,
    pub cleanup: Cleanup,
    /// The clean-up flow's own state: the review sheet, the run and its result (shared with the
    /// Advisor, which holds this page).
    pub flow: FlowState,
    /// What Preview counted, or is counting.
    pub preview: Option<sprawl_shell::cleaners_logic::PreviewRun>,
    /// The programs running when the folders were read (None inside: Windows couldn't say).
    pub procs: Option<Option<HashSet<String>>>,
    /// A scan is reading (from the window): no clean-up starts meanwhile, as in 1.0.16.
    pub scanning: bool,
    /// The tab just opened: the user's remembered ticks are to be put back.
    restore_pending: bool,
    /// The tab is on screen (it was drawn since it was last left).
    visible: bool,
    pub entry: Entry,
    /// Open applications, by id.
    pub open: HashSet<String>,
    pub sel: Option<Sel>,
    /// Cleaners whose definition is shown, and the part whose biggest files are.
    pub definitions: HashSet<String>,
    pub files: Option<String>,
    pub left_shown: bool,
    pub list_scroll: f32,
    pub side_scroll: f32,
    pub rail_scroll: f32,
    /// The next draw scrolls the list to the part shown in the details (a picture's pick).
    pub reveal: bool,
    pub goal: FramedField,
    goal_input: FieldInput,
    pub goal_focused: bool,
    /// What the bar says instead of its sizes: why a button does nothing here, or what a goal
    /// ticked.
    pub note: Option<String>,
    /// What the window said last (a command's answer): the footer's line, which this page has
    /// in its bar instead.
    pub window_note: Option<String>,
    pub hover: Option<Hit>,
    armed: Armed<Hit>,
    /// A scroll bar's thumb held: which, and where on the thumb.
    drag: Option<(Hit, f32)>,
    pub geo: Geo,
    /// Where the pointer was last, for the wheel.
    pointer: (f32, f32),
    rev: u64,
}

impl Default for CleanersPage {
    fn default() -> Self {
        Self::new()
    }
}

impl CleanersPage {
    pub fn new() -> CleanersPage {
        CleanersPage {
            privacy_on: false,
            usual_ticks: true,
            recycle_on: true,
            picture: false,
            frozen: false,
            memory: Memory::fresh(),
            memory_base: None,
            memory_loaded: false,
            memory_error: None,
            own: None,
            reading: None,
            own_failed: None,
            own_count: 0,
            roots: None,
            rows: Vec::new(),
            cleanup: Cleanup::default(),
            flow: FlowState::default(),
            preview: None,
            procs: None,
            scanning: false,
            restore_pending: true,
            visible: false,
            entry: Entry::All,
            open: HashSet::new(),
            sel: None,
            definitions: HashSet::new(),
            files: None,
            left_shown: false,
            list_scroll: 0.0,
            side_scroll: 0.0,
            rail_scroll: 0.0,
            reveal: false,
            goal: FramedField::new().with_placeholder(sprawl_shell::advisor_logic::GOAL_EXAMPLE),
            goal_input: FieldInput::new().timer_name(GOAL_TIMER),
            goal_focused: false,
            note: None,
            window_note: None,
            hover: None,
            armed: Armed::default(),
            drag: None,
            geo: Geo::default(),
            pointer: (0.0, 0.0),
            rev: 0,
        }
    }

    /// The report on show.
    pub fn report(&self) -> Option<&Report> {
        self.own.as_ref().map(|o| &o.report)
    }

    /// The read is going on: how many items it has read so far.
    pub fn reading(&self) -> Option<u64> {
        self.reading.as_ref().map(|r| r.progress.items())
    }

    fn touch(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    // ---- the read ------------------------------------------------------------------------

    /// The folders the cleaners look at (built-in and the user's own cleaners), and the large
    /// Windows folders the quick read leaves to a scan of the drive (1.0.16's
    /// `cleaner_roots_all`).
    ///
    /// A picture's run reads a fixture whose system drive is a folder (`SystemDrive` names it).
    /// There the parts that look on any drive (`?:\**\...`) or straight under the drive's root
    /// (`%SystemDrive%\$Recycle.Bin`) are left out of the folders to read: on a real drive their
    /// root would be the drive's, which is never read; on a folder it would be the whole fixture.
    pub fn roots_all(&mut self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let (privacy_on, picture) = (self.privacy_on, self.picture);
        self.roots
            .get_or_insert_with(|| {
                let mut packs = vec![sprawl_advisor::RulePack::builtin()];
                packs.extend(sprawl_advisor::memory::load_packs().0);
                // with privacy cleaners on, the browsers' profile folders are read too
                let mut catalogue = sprawl_advisor::cleaners::catalogue_with(&packs, privacy_on);
                if picture {
                    for d in &mut catalogue {
                        for p in &mut d.parts {
                            p.paths.retain(|path| {
                                let top = path.strip_prefix(r"%SystemDrive%\").is_some_and(|rest| !rest.contains('\\'));
                                !path.starts_with("?:") && !top
                            });
                        }
                    }
                }
                let (mut read, mut out) = sprawl_advisor::cleaners::quick_roots(&catalogue);
                if picture {
                    // the fixture's Windows folder is read whole (a real one's never is): left
                    // out only when the large folders the quick read leaves are really in it
                    let heavy: Vec<PathBuf> = sprawl_advisor::cleaners::HEAVY.iter().map(|h| PathBuf::from(sprawl_advisor::rules::expand(h))).filter(|h| h.exists()).collect();
                    let (keep, back): (Vec<PathBuf>, Vec<PathBuf>) = out.into_iter().partition(|r| heavy.iter().any(|h| h.starts_with(r)));
                    out = keep;
                    read.extend(back);
                }
                (read, out)
            })
            .clone()
    }

    /// Reads the cleaners' folders and checks them, off the UI thread (the tab opened, Check
    /// again). Every finding passes the same safety checks, against this read. A picture's run
    /// reads on this thread.
    pub fn start_read(&mut self) {
        if self.reading.is_some() {
            return;
        }
        self.own_failed = None;
        let mut roots = self.roots_all().0;
        self.own_count += 1;
        let gen = OWN_GEN + self.own_count;
        let memory = self.memory_loaded.then(|| self.memory.clone());
        let privacy_on = self.privacy_on;
        let progress = sprawl_advisor::exclusions::progress();
        roots.retain(|p| !progress.excludes(&sprawl_core::canonical_root(p)));
        let p2 = progress.clone();
        let (tx, rx) = channel();
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let d2 = done.clone();
        let job = move || {
            let _ = tx.send(read(roots, memory, privacy_on, gen, p2));
            d2.store(true, std::sync::atomic::Ordering::Relaxed);
            crate::views_body::wake();
        };
        if self.picture {
            job();
        } else {
            keep_awake(done, progress.clone());
            std::thread::spawn(job);
        }
        self.reading = Some(Reading { progress, rx });
        self.touch();
    }

    /// The read, when it is done: its report shown, the ticks set for it. True when something
    /// changed.
    pub fn poll(&mut self) -> bool {
        if self.frozen {
            return false;
        }
        let Some(r) = &self.reading else { return false };
        let (memory, procs, got) = match r.rx.try_recv() {
            Ok(a) => a,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => (None, None, Err(OwnFailed::Unreadable)),
        };
        self.reading = None;
        match memory {
            Some(Ok(m)) => {
                self.memory_base = Some(m.clone());
                self.memory = m;
                self.memory_loaded = true;
            }
            Some(Err(e)) => self.memory_error = Some(e),
            None => {}
        }
        self.procs = Some(procs);
        match got {
            Ok(o) => self.take(o),
            Err(why) => {
                // a failed read replaces the last one: its report and its ticks go
                self.own_failed = Some(why);
                own_failed_drops(&mut self.cleanup);
                self.own = None;
                self.rows.clear();
            }
        }
        self.touch();
        true
    }

    /// A read's result on show: its rows, and the ticks for it (1.0.16's `cleanup_defaults`,
    /// then the remembered ticks when the tab has just opened).
    pub fn take(&mut self, o: Own) {
        let r = &o.report;
        let gen = r.tree;
        if self.cleanup.ticked_for() != Some(gen) {
            // ticks the user chose stay, for findings that are still there and can be ticked
            if !self.cleanup.auto() && self.cleanup.ticked_for().is_some() {
                let kept = still_tickable(&r.findings, &r.counted, self.cleanup.ticked());
                self.cleanup.keep_ticks(kept, gen);
            } else {
                self.cleanup.no_ticks(gen);
            }
        }
        self.rows = cleaner_layout(r);
        self.own = Some(o);
        if matches!(&self.sel, Some(Sel::Privacy(_))) {
            self.sel = None;
        }
        self.restore_ticks();
    }

    /// The tab opened: its remembered ticks are put back once a report is there.
    fn restore_ticks(&mut self) {
        if !self.restore_pending {
            return;
        }
        let Some(r) = self.own.as_ref().map(|o| &o.report) else { return };
        self.restore_pending = false;
        // Settings > Cleaning, "Open Cleaners with my usual ticks": off puts none back
        if !self.usual_ticks {
            return;
        }
        let keys = rows::remembered_keys(r, &self.rows, &self.memory);
        self.cleanup.tick_remembered(keys);
    }

    /// The user changed a tick: the parts ticked whole are remembered, as 1.0.16 does.
    fn remember_ticks(&mut self) {
        let Some(r) = self.own.as_ref().map(|o| &o.report) else { return };
        if !self.memory_loaded {
            return;
        }
        if let Some((now, definitions)) = rows::ticks_to_remember(r, &self.rows, self.cleanup.ticked(), &self.memory) {
            self.memory.cleaner_ticks = now;
            self.memory.cleaner_tick_definitions = definitions;
            self.save_memory();
        }
    }

    /// Writes the memory, merged with what is on disk; never in a picture's run, and never one
    /// that was not read first.
    fn save_memory(&mut self) {
        if self.picture || sprawl_shell::settings::read_only() || !self.memory_loaded {
            return;
        }
        let Some(base) = self.memory_base.as_ref() else { return };
        match self.memory.save_merged(base) {
            Ok(out) => {
                self.memory_base = Some(self.memory.clone());
                let _ = out;
            }
            Err(e) => self.note = Some(format!("Couldn't save what the advisor remembers: {e}")),
        }
    }

    /// The memory was read (an empty one is never written over the user's).
    pub fn memory_loaded(&self) -> bool {
        self.memory_loaded
    }

    /// The memory as a worker read it for the Advisor, when it had not been read yet.
    pub fn take_memory(&mut self, m: Option<Result<Memory, String>>) {
        match m {
            Some(Ok(m)) if !self.memory_loaded => {
                self.memory_base = Some(m.clone());
                self.memory = m;
                self.memory_loaded = true;
                self.memory_error = None;
            }
            Some(Err(e)) if !self.memory_loaded => self.memory_error = Some(e),
            _ => {}
        }
    }

    /// Write the memory now (the Advisor's clean-up remembered what it did).
    pub fn save_memory_now(&mut self) {
        self.save_memory();
    }

    // ---- the clean-up flow ---------------------------------------------------------------

    /// This page's read as the flow takes it.
    pub fn active(&self) -> Option<Active<'_>> {
        self.own.as_ref().map(|o| Active { tree: &o.tree, report: &o.report, began: o.began, privacy_on: self.privacy_on })
    }

    /// This page's review is open over it.
    pub fn sheet_open(&self) -> bool {
        self.cleanup.is_reviewing() && self.flow.origin == Some(Origin::Cleaners) && self.cleanup.running().is_none()
    }

    /// The ticks bound to this page's read (1.0.16's `cleanup_context_sync`, done on each draw).
    fn sync_flow(&mut self) {
        if let Some(o) = self.own.as_ref() {
            let a = Active { tree: &o.tree, report: &o.report, began: o.began, privacy_on: self.privacy_on };
            if clean_flow::sync(&mut self.cleanup, Some(&a)) {
                self.preview = None;
            }
        }
    }

    /// Review: the shared review sheet, over this page's read (1.0.16's AdvClean).
    fn review(&mut self) {
        let Some(o) = self.own.as_ref() else { return };
        let a = Active { tree: &o.tree, report: &o.report, began: o.began, privacy_on: self.privacy_on };
        clean_flow::sync(&mut self.cleanup, Some(&a));
        match clean_flow::open_review(&mut self.cleanup, &a, &self.memory, &mut self.procs, &clean_flow::Live) {
            clean_flow::Opened::Review => {
                let root = o.tree.root_path.clone();
                self.flow.opened(Origin::Cleaners, &root);
            }
            clean_flow::Opened::Nothing => {}
            clean_flow::Opened::Owed => {
                // the rules changed since this read: it is made again first
                self.note = Some(clean_flow::OWED.into());
                if self.reading.is_none() && !self.picture {
                    self.start_read();
                }
            }
        }
    }

    /// A press on the review sheet, the run's bar or the result.
    pub fn flow_act(&mut self, h: FlowHit) {
        let mut changed = false;
        // the red button acts on this page's own review only (the Advisor's is over its report)
        if h == FlowHit::Run && self.flow.origin != Some(Origin::Cleaners) {
            self.flow.said = clean_flow::Refusal::Context.words();
            return;
        }
        let a = self.own.as_ref().map(|o| Active { tree: &o.tree, report: &o.report, began: o.began, privacy_on: self.privacy_on });
        let hold = clean_flow::Hold { memory: &mut self.memory, memory_error: self.memory_error.as_deref(), recycle_on: self.recycle_on, procs: &mut self.procs, busy: self.scanning || self.flow.file_op, memory_changed: &mut changed };
        let out = clean_flow::act(&mut self.cleanup, &mut self.flow, h, a.as_ref(), hold, &clean_flow::Live);
        if out.save_memory {
            self.save_memory();
        }
        if out.started {
            self.preview = None;
            crate::advisor_page::keep_awake_while_running();
        }
        if out.again && self.reading.is_none() && !self.picture {
            self.start_read();
        }
    }

    /// The clean-up's progress and its end (whichever page started it): the result kept, the
    /// memory saved, and, when it was this page's, its folders read again (1.0.16's
    /// `cleanup_poll` and `cleanup_finish`). True when something on screen changed.
    pub fn poll_flow(&mut self) -> bool {
        let p = clean_flow::poll(&mut self.cleanup, &mut self.memory);
        if let Some(e) = p.ended {
            let root = self.flow.root.clone();
            self.flow.ended(e, root.as_deref());
            self.save_memory();
            self.preview = None;
            if self.flow.origin == Some(Origin::Cleaners) && self.reading.is_none() && !self.picture {
                self.start_read();
            }
        }
        p.redraw
    }

    /// Preview: what the ticks would remove, counted off the UI thread by the clean-up's own
    /// tests; nothing is deleted (1.0.16's `preview_start`).
    fn preview_start(&mut self) {
        let Some(o) = self.own.as_ref() else { return };
        let a = Active { tree: &o.tree, report: &o.report, began: o.began, privacy_on: self.privacy_on };
        let picked = clean_flow::ticked(&self.cleanup, &a);
        if picked.is_empty() {
            return;
        }
        let spare = clean_flow::spare(&a, &self.memory);
        let work: Vec<(String, String, PathBuf, Option<sprawl_advisor::clean::Action>)> =
            picked.into_iter().map(|(_, f)| (f.title.clone(), key(&f.path), f.path.clone(), sprawl_advisor::clean::action(&f).map(|a| a.0))).collect();
        let (tx, rx) = channel();
        let job = move || {
            let items = work
                .into_iter()
                .map(|(title, key, path, action)| {
                    let got = action.and_then(|a| sprawl_advisor::clean::preview(&path, &a, &spare, sprawl_shell::cleaners_logic::PREVIEW_FILES));
                    sprawl_shell::cleaners_logic::PrevItem { title, key, got }
                })
                .collect::<Vec<_>>();
            let _ = tx.send(items);
            crate::views_body::wake();
        };
        if self.picture {
            job();
        } else {
            std::thread::spawn(job);
        }
        self.preview = Some(sprawl_shell::cleaners_logic::PreviewRun::Counting(rx));
        self.sel = Some(Sel::Preview);
        self.side_scroll = 0.0;
    }

    /// The preview, when counted: its numbers are the review's too (1.0.16's `preview_poll`).
    fn preview_poll(&mut self) -> bool {
        let Some(sprawl_shell::cleaners_logic::PreviewRun::Counting(rx)) = &self.preview else { return false };
        let items = match rx.try_recv() {
            Ok(v) => v,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Vec::new(),
        };
        for it in &items {
            if let Some(g) = &it.got {
                self.cleanup.insert_measured(it.key.clone(), g.bytes);
            }
        }
        let mut keys: Vec<String> = items.iter().map(|it| it.key.clone()).collect();
        keys.sort();
        self.preview = Some(sprawl_shell::cleaners_logic::PreviewRun::Done(items, keys));
        self.touch();
        true
    }

    /// The keys of the ticked findings now, sorted (to tell a preview made for other ticks).
    pub fn ticked_keys(&self) -> Vec<String> {
        let Some(r) = self.report() else { return Vec::new() };
        let mut now: Vec<String> = self.cleanup.ticked_findings(&r.findings, &r.counted).into_iter().map(|(_, f)| key(&f.path)).collect();
        now.sort();
        now
    }

    // ---- numbers -------------------------------------------------------------------------

    /// A part's size as it really is, and whether all of it was counted.
    pub fn part_true(&self, p: &PartRow) -> (u64, bool) {
        match self.report() {
            Some(r) => rows::part_true(r, p, self.cleanup.measured()),
            None => (0, true),
        }
    }

    /// What an application frees: its parts that aren't tips.
    pub fn app_bytes(&self, c: &ClRow) -> u64 {
        c.parts.iter().filter(|p| !p.info).map(|p| self.part_true(p).0).sum()
    }

    /// Everything the cleaners can free, and in how many applications (1.0.16's headline).
    pub fn total(&self) -> (u64, usize) {
        let Some(r) = self.report() else { return (0, 0) };
        let total = self.rows.iter().flat_map(|c| c.parts.iter()).filter(|p| !p.info).map(|p| self.part_true(p).0).sum();
        let apps = self.rows.iter().filter(|c| c.parts.iter().any(|p| p.bytes(r) > 0)).count();
        (total, apps)
    }

    /// The kinds with something listed: (index in `GROUPS`, applications, bytes).
    pub fn kinds(&self) -> Vec<(usize, usize, u64)> {
        GROUPS
            .iter()
            .enumerate()
            .filter_map(|(g, name)| {
                let apps: Vec<&ClRow> = self.rows.iter().filter(|c| c.group == *name).collect();
                (!apps.is_empty()).then(|| (g, apps.len(), apps.iter().map(|c| self.app_bytes(c)).sum()))
            })
            .collect()
    }

    /// The rows the list shows for the rail's entry: every application, or one kind's.
    pub fn shown_rows(&self) -> Vec<usize> {
        match self.entry {
            Entry::Kind(g) => (0..self.rows.len()).filter(|&i| GROUPS.get(g).is_some_and(|n| *n == self.rows[i].group)).collect(),
            _ => (0..self.rows.len()).collect(),
        }
    }

    /// A finding is ticked.
    pub fn is_ticked(&self, i: usize) -> bool {
        self.report().is_some_and(|r| self.cleanup.ticked().contains(&key(&r.findings[i].path)))
    }

    /// The findings an application's tick takes: its safe and amber space parts (privacy parts
    /// are ticked one by one), what can be ticked, never another account's.
    pub fn app_takes(&self, c: &ClRow) -> Vec<usize> {
        let Some(r) = self.report() else { return Vec::new() };
        c.parts.iter().filter(|p| app_tick_takes(p)).flat_map(|p| p.tickable(r)).filter(|&i| box_takes(r, i)).collect()
    }

    /// An application's tick: none (nothing it can take), on, off, or mixed.
    pub fn app_state(&self, c: &ClRow) -> Option<TickState> {
        let takes = self.app_takes(c);
        if takes.is_empty() {
            return None;
        }
        let n_ticked = self.parts_ticked(c);
        Some(if takes.iter().all(|&i| self.is_ticked(i)) {
            TickState::Checked
        } else if takes.iter().any(|&i| self.is_ticked(i)) || n_ticked > 0 {
            TickState::Mixed
        } else {
            TickState::Unchecked
        })
    }

    /// How many of an application's parts have a tick.
    pub fn parts_ticked(&self, c: &ClRow) -> usize {
        c.parts.iter().filter(|p| p.findings.iter().any(|&i| self.is_ticked(i))).count()
    }

    /// A part's tick: None when it has nothing that can be ticked, else whether all of it is.
    pub fn part_state(&self, p: &PartRow) -> Option<bool> {
        let r = self.report()?;
        let t: Vec<usize> = p.tickable(r).collect();
        (!t.is_empty()).then(|| t.iter().all(|&i| self.is_ticked(i)))
    }

    /// Why a part with something in it can't be ticked.
    pub fn part_why_not(&self, p: &PartRow) -> Option<&'static str> {
        let r = self.report()?;
        p.findings.first().and_then(|&i| untickable(&r.findings[i], r.counted[i])).filter(|w| !w.is_empty())
    }

    /// The application of a finding's cleaner part when it is open.
    pub fn app_open(&self, f: &Finding) -> Option<(String, sprawl_advisor::cleaners::Closed)> {
        let r = self.report()?;
        let now = self.procs.as_ref().and_then(|s| s.as_ref());
        rows::app_open(r, f, now)
    }

    /// The application's line under its name (1.0.16's wording).
    pub fn app_sub(&self, c: &ClRow) -> String {
        let Some(r) = self.report() else { return String::new() };
        let community = sprawl_advisor::community::is_community(&c.id);
        let turned_on = community && self.community_on(c);
        match &c.presence {
            _ if community && !turned_on => format!("From the community, not used yet · {}", if c.id.starts_with(sprawl_advisor::community::WINAPP2) { "winapp2.ini" } else { "BleachBit" }),
            Presence::Elsewhere(_) => "Not in what was read".to_string(),
            _ if self.app_bytes(c) == 0 => "Nothing to clean now".to_string(),
            _ => {
                let n = c.parts.iter().filter(|p| p.bytes(r) > 0).count();
                let mut s = format!("{n} {}", if n == 1 { "part" } else { "parts" });
                let k = self.parts_ticked(c);
                if k > 0 {
                    s += &format!(" · {k} ticked");
                }
                s
            }
        }
    }

    /// A part's line beside its title (1.0.16's wording): its risk, and its application open.
    pub fn part_sub(&self, c: &ClRow, p: &PartRow) -> String {
        let mut sub = if p.info {
            "Tip".to_string()
        } else {
            match p.class {
                Class::Privacy => "Privacy".to_string(),
                Class::Space => sprawl_shell::advisor_findings::risk_label(p.risk).to_string(),
            }
        };
        if self.part_left_out(c, p) {
            sub += &format!(" · not in the quick read: size shown after a scan of {}", sprawl_shell::cleaners_logic::sys_drive());
        }
        let r = self.report();
        let open = r.and_then(|r| p.findings.first().and_then(|&i| self.app_open(&r.findings[i])));
        match &open {
            Some((app, sprawl_advisor::cleaners::Closed::Must)) => sub += &format!(" · {app} is open: close it first"),
            Some((app, sprawl_advisor::cleaners::Closed::Warn)) => sub += &format!(" · {app} is open"),
            // what its risk says of it: a safe part comes back by itself
            _ if !p.info && p.class == Class::Space && p.risk == Risk::Green && !p.findings.is_empty() => sub += " \u{b7} comes back by itself",
            _ => {}
        }
        sub
    }

    /// How many parts are ticked: a part with any of its findings ticked counts once, a ticked
    /// finding of no part listed here once, and each ticked privacy part (the mockup's count).
    pub fn ticked_parts(&self) -> usize {
        let Some(r) = self.report() else { return 0 };
        let ticked = self.cleanup.ticked();
        let mut seen: HashSet<usize> = HashSet::new();
        let mut n = 0;
        for p in self.rows.iter().flat_map(|c| c.parts.iter()) {
            if p.findings.iter().any(|&i| ticked.contains(&key(&r.findings[i].path))) {
                n += 1;
                seen.extend(p.findings.iter().copied());
            }
        }
        n += self.cleanup.ticked_findings(&r.findings, &r.counted).iter().filter(|(i, _)| !seen.contains(i)).count();
        let privacy = if self.privacy_on { self.cleanup.ticked_privacy(&r.privacy).len() } else { 0 };
        n + privacy
    }

    /// The bar's short phrase for what is ticked (the mockup's "deleted for good · comes back
    /// by itself"): what a clean-up does to them, in the review's groups (`Fate`), then what
    /// their risk says (1.0.16's words), then the privacy parts'.
    pub fn ticked_phrase(&self) -> String {
        use sprawl_shell::cleanup_logic::Fate;
        let Some(r) = self.report() else { return String::new() };
        let picked = self.cleanup.ticked_findings(&r.findings, &r.counted);
        let mut words: Vec<&str> = Vec::new();
        let mut fates: Vec<Fate> = picked.iter().map(|(_, f)| sprawl_shell::cleanup_logic::outcome(f, self.recycle_on)).collect();
        fates.sort_by_key(|f| *f as u8);
        fates.dedup();
        for fate in fates {
            words.push(match fate {
                Fate::Gone => "deleted for good",
                Fate::Bin => "to the Recycle Bin",
                Fate::Tool => "cleaned by its own program",
                Fate::Link => "copies made links",
                Fate::Compress => "compressed in place",
                Fate::Shrink => "shrunk in place",
            });
        }
        let mut risks: Vec<Risk> = picked.iter().filter(|(_, f)| sprawl_shell::cleanup_logic::counts_as_space(f)).map(|(_, f)| f.risk).collect();
        risks.sort();
        risks.dedup();
        for risk in risks {
            words.push(match risk {
                Risk::Green => "comes back by itself",
                Risk::Amber => "takes time to get back",
                Risk::Orange => "your own files",
                Risk::Red => "never",
            });
        }
        if self.privacy_on && !self.cleanup.ticked_privacy(&r.privacy).is_empty() {
            words.push("privacy items are deleted without the Recycle Bin");
        }
        words.join(" \u{b7} ")
    }

    /// Part `p` looks only in folders the quick read left out (the component store,
    /// Windows.old): its size is known after a scan of the drive.
    pub fn part_left_out(&self, c: &ClRow, p: &PartRow) -> bool {
        if !p.findings.is_empty() {
            return false;
        }
        let Some(r) = self.report() else { return false };
        let out = self.roots.as_ref().map(|r| r.1.clone()).unwrap_or_default();
        let Some(d) = c.def.map(|k| &r.catalogue[k]) else { return false };
        d.parts.iter().find(|x| x.rule == p.key).is_some_and(|x| !x.paths.is_empty() && x.paths.iter().all(|path| sprawl_advisor::cleaners::left_out(path, &out)))
    }

    /// Whether the user turned community cleaner `c` on (for its definition as it is now).
    pub fn community_on(&self, c: &ClRow) -> bool {
        let Some(r) = self.report() else { return false };
        let Some(d) = c.def.map(|k| &r.catalogue[k]) else { return false };
        self.memory.community_on.get(&d.id).is_some_and(|f| *f == sprawl_advisor::community::fingerprint(&d.text))
    }

    /// The part's "keep the last N days".
    pub fn part_days(&self, p: &PartRow) -> u32 {
        rows::part_days(p, &self.memory.part_days)
    }

    /// The status line under the total, and what its Details hold.
    pub fn status(&self) -> (String, Vec<(&'static str, String)>) {
        let Some(o) = self.own.as_ref() else { return (String::new(), Vec::new()) };
        let when = minutes_ago(o.began);
        let out = self.roots.as_ref().map(|r| r.1.clone()).unwrap_or_default();
        let drive = sprawl_shell::cleaners_logic::sys_drive();
        status_parts(&when, o.roots, false, &o.unread, &out, &drive)
    }

    /// A text with paths in it as a picture shows it: the fixture's folder that stands for the
    /// system drive (`SystemDrive` naming a folder) is written as `C:`, so no path of the
    /// machine the picture was made on is in it. Elsewhere the text as it is.
    pub fn shown_text(&self, text: &str) -> String {
        match std::env::var("SystemDrive") {
            Ok(sys) if self.picture && sys.len() > 2 => text.replace(&sys, "C:"),
            _ => text.to_string(),
        }
    }

    /// What a clean-up of the ticks would do to them, in the review's own first line (1.0.16's
    /// `lead_line`): deleted for good, to the Recycle Bin, changed in place.
    #[allow(dead_code)] // the review's own words, for the review sheet of the Advisor step
    pub fn ticked_fates(&self) -> String {
        let Some(r) = self.report() else { return String::new() };
        let picked = self.cleanup.ticked_findings(&r.findings, &r.counted);
        let privacy = if self.privacy_on { self.cleanup.ticked_privacy(&r.privacy).len() } else { 0 };
        let outcomes: Vec<sprawl_shell::cleanup_logic::Fate> = picked.iter().map(|(_, f)| sprawl_shell::cleanup_logic::outcome(f, self.recycle_on)).collect();
        sprawl_shell::cleanup_logic::lead_line(&outcomes, privacy)
    }

    /// The ticked findings, the ticked privacy parts, what they free, whether that is "up to",
    /// and what they take on disk now.
    pub fn ticked_sum(&self) -> (usize, usize, u64, bool, u64) {
        let Some(r) = self.report() else { return (0, 0, 0, false, 0) };
        let picked = self.cleanup.ticked_findings(&r.findings, &r.counted);
        let privacy = if self.privacy_on { self.cleanup.ticked_privacy(&r.privacy).len() } else { 0 };
        let bytes = picked.iter().map(|(_, f)| self.cleanup.review_size(f).0).sum();
        let up_to = picked.iter().any(|(_, f)| self.cleanup.review_size(f).1);
        let on_disk = picked.iter().map(|(_, f)| f.bytes).sum();
        (picked.len(), privacy, bytes, up_to, on_disk)
    }

    /// What "Tick the safe ones" ticks, and what that frees.
    pub fn safe(&self) -> (HashSet<String>, u64) {
        let Some(r) = self.report() else { return (HashSet::new(), 0) };
        let safe = safe_ticks(&r.findings, &r.counted, &r.quiet);
        let bytes = r.findings.iter().zip(&r.counted).filter(|(f, c)| **c && safe.contains(&key(&f.path))).map(|(f, _)| self.cleanup.review_size(f).0).sum();
        (safe, bytes)
    }

    /// The privacy rows of browsers (not Explorer's), and the Explorer lists' parts.
    pub fn privacy_counts(&self) -> (usize, usize) {
        let Some(r) = self.report() else { return (0, 0) };
        let browsers = r.privacy_rows.iter().filter(|row| !is_registry_row(r, row)).count();
        let lists = r.privacy_rows.iter().filter(|row| is_registry_row(r, row)).map(|row| row.parts().len()).sum();
        (browsers, lists)
    }

    /// Folders of programs no cleaner knows (1.0.16's Unknown applications card).
    pub fn unclaimed(&self) -> Vec<(PathBuf, u64)> {
        let Some(o) = self.own.as_ref() else { return Vec::new() };
        let mut v = sprawl_advisor::cleaners::unclaimed(&o.tree, &o.report.catalogue, UNCLAIMED_MIN);
        v.truncate(UNCLAIMED_MAX);
        v
    }

    /// The built-in cleaners in the catalogue (privacy ones only while they are on).
    pub fn builtin(&self) -> Vec<&sprawl_advisor::cleaners::CleanerDef> {
        let Some(r) = self.report() else { return Vec::new() };
        r.catalogue.iter().filter(|d| d.builtin && !sprawl_advisor::rules::reserved_id(&d.id)).collect()
    }

    /// The community cleaners listed (those with something here).
    pub fn community_listed(&self) -> usize {
        self.rows.iter().filter(|c| sprawl_advisor::community::is_community(&c.id)).count()
    }

    // ---- what a press does ---------------------------------------------------------------

    /// A press taken (its release on the same thing): what it does. True when the page changed.
    pub fn act(&mut self, hit: &Hit) -> bool {
        self.note = None;
        match hit.clone() {
            Hit::Rail(e) => {
                if self.entry != e {
                    self.entry = e;
                    self.list_scroll = 0.0;
                }
                if matches!(e, Entry::Browsers | Entry::Explorer) {
                    if matches!(self.sel, Some(Sel::Part(_))) {
                        self.sel = None;
                    }
                } else if matches!(self.sel, Some(Sel::Privacy(_))) {
                    self.sel = None;
                }
            }
            Hit::Check => {
                if self.reading.is_none() {
                    self.start_read();
                }
            }
            Hit::StatusDetails => self.pick(Sel::Status),
            Hit::App(ci) => {
                let Some(c) = self.rows.get(ci) else { return false };
                if !self.open.remove(&c.id) {
                    self.open.insert(c.id.clone());
                }
            }
            Hit::AppTick(ci) => self.tick_app(ci),
            Hit::Part(ci, pi) => {
                let Some(p) = self.rows.get(ci).and_then(|c| c.parts.get(pi)) else { return false };
                let k = p.key.clone();
                self.pick(Sel::Part(k));
            }
            Hit::PartTick(ci, pi) => self.tick_part(ci, pi),
            Hit::Privacy(i) => self.pick(Sel::Privacy(i)),
            Hit::PrivacyTick(i) => {
                if !self.privacy_on {
                    return false;
                }
                let Some(k) = self.report().and_then(|r| r.privacy.get(i)).map(|f| key(&f.path)) else { return false };
                self.cleanup.toggle_privacy(k);
            }
            Hit::Usual => {
                let keys = match self.report() {
                    Some(r) => rows::usual_keys(r, &self.memory, self.cleanup.ticked()),
                    None => return false,
                };
                self.cleanup.tick_many(keys);
                self.remember_ticks();
            }
            Hit::TickSafe => {
                let (safe, _) = self.safe();
                self.cleanup.select_safe(safe);
                self.remember_ticks();
            }
            Hit::Untick => {
                self.cleanup.untick_all();
                self.remember_ticks();
            }
            Hit::GoalTick => self.tick_goal(),
            Hit::Goal => self.goal_focused = true,
            Hit::Preview => {
                let counting = matches!(self.preview, Some(sprawl_shell::cleaners_logic::PreviewRun::Counting(_)));
                if !counting && self.cleanup.running().is_none() {
                    self.preview_start();
                }
            }
            Hit::PreviewClose => {
                self.preview = None;
                if self.sel == Some(Sel::Preview) {
                    self.sel = None;
                }
            }
            Hit::Review => {
                if self.cleanup.running().is_none() {
                    self.review();
                }
            }
            Hit::Flow(h) => self.flow_act(h),
            Hit::AskTab | Hit::AskPart | Hit::AskUnknown => self.note = Some(NOT_HERE_AI.into()),
            Hit::Fetch => self.note = Some(NOT_HERE_FETCH.into()),
            Hit::CommunitySwitch => self.note = Some(NOT_HERE_SETTING.into()),
            Hit::Approve => self.note = Some(NOT_HERE_APPROVE.into()),
            Hit::LeftOut => self.left_shown = !self.left_shown,
            Hit::KeepMore => self.keep_more(),
            Hit::Definition => {
                let Some(id) = self.sel_row().map(|(c, _)| c.id.clone()) else { return false };
                if !self.definitions.remove(&id) {
                    self.definitions.insert(id);
                }
            }
            Hit::Files => {
                let Some(k) = self.sel_row().map(|(_, p)| p.key.clone()) else { return false };
                self.files = if self.files.as_deref() == Some(k.as_str()) { None } else { Some(k) };
            }
            Hit::Explorer => {
                if let Some(path) = self.sel_path() {
                    show_in_explorer(&path);
                }
                return false;
            }
            Hit::ListBar | Hit::SideBar | Hit::RailBar => return false,
        }
        self.touch();
        true
    }

    /// A part or a privacy part picked: the details show it, or a second press on the same
    /// one closes them (1.0.16's `pick`).
    fn pick(&mut self, s: Sel) {
        if self.sel.as_ref() == Some(&s) {
            self.sel = None;
        } else {
            self.sel = Some(s);
            self.side_scroll = 0.0;
        }
    }

    /// The application and part the details show.
    pub fn sel_row(&self) -> Option<(&ClRow, &PartRow)> {
        let Some(Sel::Part(k)) = &self.sel else { return None };
        self.rows.iter().flat_map(|c| c.parts.iter().map(move |p| (c, p))).find(|(_, p)| p.key == *k)
    }

    /// The folder or file "Show in Explorer" shows: the part's first place, or the privacy
    /// part's file.
    fn sel_path(&self) -> Option<PathBuf> {
        let r = self.report()?;
        match &self.sel {
            Some(Sel::Part(_)) => self.sel_row().and_then(|(_, p)| p.findings.first()).map(|&i| r.findings[i].path.clone()),
            Some(Sel::Privacy(i)) => r.privacy.get(*i).map(|f| f.path.clone()),
            _ => None,
        }
    }

    /// An application's tick pressed (1.0.16's AdvClA): partly ticked, the first press unticks
    /// the application, as a box that shows a mark; else its caches and logs are ticked, or
    /// unticked when all already are.
    fn tick_app(&mut self, ci: usize) {
        let Some(r) = self.report() else { return };
        let Some(c) = self.rows.get(ci) else { return };
        let keys: Vec<String> = self.app_takes(c).iter().map(|&k| key(&r.findings[k].path)).collect();
        let any = c.parts.iter().flat_map(|p| p.findings.iter()).any(|&k| self.cleanup.ticked().contains(&key(&r.findings[k].path)));
        let all = !keys.is_empty() && keys.iter().all(|k| self.cleanup.ticked().contains(k));
        if any && !all {
            let mine: Vec<String> = c.parts.iter().flat_map(|p| p.findings.iter()).map(|&k| key(&r.findings[k].path)).collect();
            self.cleanup.untick_many(mine);
        } else {
            self.cleanup.tick_many(keys);
        }
        self.remember_ticks();
    }

    /// A part's tick pressed (1.0.16's AdvClT): all of it ticked, or unticked when it all is.
    fn tick_part(&mut self, ci: usize, pi: usize) {
        let Some(r) = self.report() else { return };
        let Some(p) = self.rows.get(ci).and_then(|c| c.parts.get(pi)) else { return };
        let keys: Vec<String> = p.tickable(r).map(|k| key(&r.findings[k].path)).collect();
        self.cleanup.tick_many(keys);
        self.remember_ticks();
    }

    /// "Tick" beside the goal: enough ticked for the GB asked (1.0.16's AdvSelGoal).
    fn tick_goal(&mut self) {
        if self.goal.text().trim().is_empty() {
            self.goal.field_mut().set_text(sprawl_shell::advisor_logic::GOAL_EXAMPLE);
        }
        let Some(need) = rows::goal_bytes(self.goal.text()) else {
            self.note = Some("Type how many GB you need, like 20.".into());
            return;
        };
        let Some(r) = self.own.as_ref().map(|o| &o.report) else { return };
        let (ticked, got) = enough_ticks(&r.findings, &r.counted, &r.quiet, need, rows::goal_may_pick);
        self.cleanup.select_enough(ticked);
        let size = crate::listing::size;
        // what costs something to get back is named, so it isn't ticked unnoticed
        let amber: Vec<String> = self.cleanup.ticked_findings(&r.findings, &r.counted).iter().filter(|(_, f)| f.risk == Risk::Amber).map(|(_, f)| f.title.clone()).collect();
        let named = match amber.len() {
            0 => String::new(),
            1..=3 => format!(" Takes time to get back: {}.", amber.join(", ")),
            n => format!(" Takes time to get back: {} and {} more.", amber[..3].join(", "), n - 3),
        };
        self.note = Some(if got >= need {
            format!("Ticked {} of findings for the {} you need.{named}", size(got), size(need))
        } else {
            format!("Only {} can be found without your own files; tick those yourself if you want.{named}", size(got))
        });
        self.remember_ticks();
    }

    /// "Keep more days" (1.0.16's AdvClK): the next choice up, remembered, and the report's
    /// findings act on it now.
    fn keep_more(&mut self) {
        let Some((rule, findings, def, cur)) = self.sel_row().map(|(_, p)| (p.key.clone(), p.findings.clone(), p.keep_days.unwrap_or(0), self.part_days(p))) else { return };
        let choices = sprawl_shell::cleaners_logic::day_choices(def);
        let next = choices.iter().copied().find(|&d| d > cur).unwrap_or(def);
        if next == def {
            self.memory.part_days.remove(&rule);
        } else {
            self.memory.part_days.insert(rule, next);
        }
        self.save_memory();
        if let Some(o) = self.own.as_mut() {
            for k in findings {
                if let Some(f) = o.report.findings.get_mut(k) {
                    if let Some(sprawl_advisor::clean::Action::Clear { .. }) = f.action {
                        let admin = f.admin;
                        f.set_action(sprawl_advisor::clean::Action::Clear { days: next }, admin);
                    }
                }
            }
        }
    }

    // ---- events --------------------------------------------------------------------------

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        // the last drawn on top wins: the list and the pane are drawn before the bar
        self.geo.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| h.clone())
    }

    /// An event: what it did.
    pub fn handle(&mut self, event: &Event) -> (bool, Option<Cursor>, bool) {
        match event {
            Event::PointerMove { x, y } => {
                self.pointer = (*x, *y);
                if let Some((which, grab)) = self.drag.clone() {
                    let (bar, content, view) = match which {
                        Hit::ListBar => (self.geo.list_bar, self.geo.list_content, self.geo.list.h),
                        Hit::RailBar => (self.geo.rail_bar, self.geo.rail_content, self.geo.rail.h),
                        _ => (self.geo.side_bar, self.geo.side_content, self.geo.side.h),
                    };
                    if let Some((track, thumb)) = bar {
                        let off = mdshared_ui::scroll::offset_for_thumb(track, thumb.h, y - grab, content, view);
                        match which {
                            Hit::ListBar => self.list_scroll = off,
                            Hit::RailBar => self.rail_scroll = off,
                            _ => self.side_scroll = off,
                        }
                        self.touch();
                        return (true, None, true);
                    }
                }
                let h = self.hit_at(*x, *y);
                let cursor = match &h {
                    Some(Hit::Goal) => Some(Cursor::Text),
                    _ => Some(Cursor::Default),
                };
                let changed = h != self.hover;
                self.hover = h;
                (changed, cursor, true)
            }
            Event::PointerLeave => {
                let changed = self.hover.take().is_some();
                (changed, None, false)
            }
            Event::Press { x, y, button: Button::Left, .. } => {
                self.pointer = (*x, *y);
                let h = self.hit_at(*x, *y);
                self.goal_focused = h == Some(Hit::Goal);
                if let Some(which @ (Hit::ListBar | Hit::SideBar | Hit::RailBar)) = &h {
                    let bar = match which {
                        Hit::ListBar => self.geo.list_bar,
                        Hit::RailBar => self.geo.rail_bar,
                        _ => self.geo.side_bar,
                    };
                    if let Some((_, thumb)) = bar {
                        let grab = if thumb.contains(*x, *y) { *y - thumb.y } else { thumb.h / 2.0 };
                        self.drag = Some((which.clone(), grab));
                        return self.handle(&Event::PointerMove { x: *x, y: *y });
                    }
                }
                match h {
                    Some(h) => {
                        self.armed.press(h);
                        self.touch();
                        (true, None, true)
                    }
                    None => (false, None, false),
                }
            }
            Event::Release { x, y, button: Button::Left } => {
                if self.drag.take().is_some() {
                    return (true, None, true);
                }
                let at = self.hit_at(*x, *y);
                let Some(h) = self.armed.release(at.as_ref()) else { return (false, None, false) };
                let changed = self.act(&h);
                (changed || true, None, true)
            }
            Event::Wheel { dy, .. } => {
                let (x, y) = self.pointer();
                let step = -dy;
                if self.geo.side.contains(x, y) {
                    let most = (self.geo.side_content - self.geo.side.h).max(0.0);
                    self.side_scroll = (self.side_scroll + step).clamp(0.0, most);
                } else if self.geo.rail.contains(x, y) {
                    let most = (self.geo.rail_content - self.geo.rail.h).max(0.0);
                    self.rail_scroll = (self.rail_scroll + step).clamp(0.0, most);
                } else {
                    let most = (self.geo.list_content - self.geo.list.h).max(0.0);
                    self.list_scroll = (self.list_scroll + step).clamp(0.0, most);
                }
                self.touch();
                (true, None, true)
            }
            Event::Key(k) if self.goal_focused => {
                if k.name == Some(KeyName::Enter) {
                    self.act(&Hit::GoalTick);
                    return (true, None, true);
                }
                (false, None, false)
            }
            _ => (false, None, false),
        }
    }

    fn pointer(&self) -> (f32, f32) {
        self.pointer
    }
}

/// One read of the cleaners' folders and its report (1.0.16's `own_start` worker): one folder
/// this account can't open is left out and named, not a failure of the whole read. The memory
/// is read first when it has not been, and the running programs after.
fn read(roots: Vec<PathBuf>, memory: Option<Memory>, privacy_on: bool, gen: u64, progress: Arc<Progress>) -> Answer {
    let (loaded, memory) = match memory {
        Some(m) => (None, m),
        None => match Memory::load_app() {
            Ok(m) => (Some(Ok(m.clone())), m),
            Err(e) => (Some(Err(e.to_string())), Memory::fresh()),
        },
    };
    let began = SystemTime::now();
    let own = (|| {
        if roots.is_empty() {
            return Err(OwnFailed::NoFolders);
        }
        let (mut ok, mut unread) = (Vec::new(), Vec::new());
        for r in roots {
            match std::fs::read_dir(&r) {
                Ok(_) => ok.push(r),
                Err(e) => unread.push((r, e.to_string())),
            }
        }
        let roots = ok;
        if roots.is_empty() {
            return Err(OwnFailed::Unreadable);
        }
        let tree = Arc::new(sprawl_core::scan_many_inventory(&roots, &progress).map_err(|_| OwnFailed::Unreadable)?);
        if progress.is_cancelled() {
            return Err(OwnFailed::Unreadable);
        }
        let measured_at = began.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let stop = progress.clone();
        let (report, _) = sprawl_shell::advisor_logic::caught(|| analyse(&tree, gen, &memory, privacy_on, measured_at, move || stop.is_cancelled())).ok_or(OwnFailed::Unreadable)?;
        if progress.is_cancelled() {
            return Err(OwnFailed::Unreadable);
        }
        Ok(Own { tree, report, began, roots: roots.len(), unread })
    })();
    (loaded, sprawl_advisor::procs::running(), own)
}

/// "just now", "a minute ago", "5 minutes ago", "3 hours ago" (1.0.16's `cl_status`).
pub fn minutes_ago(t: SystemTime) -> String {
    let mins = t.elapsed().map_or(0, |d| d.as_secs() / 60);
    match mins {
        0 => "just now".to_string(),
        1 => "a minute ago".to_string(),
        m if m < 120 => format!("{m} minutes ago"),
        m => format!("{} hours ago", m / 60),
    }
}

/// A privacy row of the registry lists (Explorer's), not a browser profile.
pub fn is_registry_row(r: &Report, row: &sprawl_shell::advisor_findings::PrivRow) -> bool {
    row.parts().first().and_then(|&i| r.privacy.get(i)).is_some_and(|f| matches!(&f.source, Source::Rule(id) if sprawl_advisor::regclean::part(id).is_some()))
}

/// Explorer opened with `path` picked.
fn show_in_explorer(path: &std::path::Path) {
    let windir = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let _ = std::process::Command::new(windir.join("explorer.exe")).arg(format!("/select,{}", path.display())).spawn();
}

impl CleanersPage {
    /// The press held, for the buttons' pressed look.
    pub fn held(&self) -> Option<&Hit> {
        self.armed.held()
    }

    /// The settings: privacy cleaners shown or not, the usual ticks put back or not. Turning
    /// privacy cleaners on or off reads the folders again (their profiles are read only while
    /// they are on), and its ticks go (1.0.16's `privacy_settings_changed`).
    pub fn settings(&mut self, settings: &Settings) {
        let privacy = settings.bool(sprawl_advisor::privacy::SETTING) == Some(true);
        self.usual_ticks = settings.bool(USUAL_TICKS_KEY) != Some(false);
        self.recycle_on = settings.bool("recycleOwn") != Some(false);
        if privacy != self.privacy_on {
            self.privacy_on = privacy;
            self.cleanup.clear_privacy_selection();
            self.roots = None;
            let had = self.own.take().is_some();
            self.rows.clear();
            if let Some(r) = self.reading.take() {
                r.progress.cancel();
            }
            if matches!(self.entry, Entry::Browsers | Entry::Explorer) && !privacy {
                self.entry = Entry::All;
            }
            if (had || self.visible) && !self.picture {
                self.start_read();
            }
        }
        self.touch();
    }

    /// The tab came on screen: its remembered ticks are put back, and the folders read again
    /// when the last read is older than a few minutes.
    fn shown(&mut self) {
        if self.visible {
            return;
        }
        self.visible = true;
        self.restore_pending = true;
        self.restore_ticks();
        let old = self.own.as_ref().is_none_or(|o| o.began.elapsed().map_or(true, |d| d.as_secs() > FRESH_SECS));
        if old && self.reading.is_none() && !self.picture {
            self.start_read();
        }
    }

    /// A picture's run (`--cleaners <step>`, repeatable): the steps, in order. `privacy` turns
    /// privacy cleaners on; `reading` draws the read as it goes (the read is left running);
    /// `entry:<all|kind name|browsers|explorer|builtin|community|proposed|unknown>` picks a rail
    /// entry; `open:<cleaner id>` opens an application; `app:<cleaner id>` presses its tick;
    /// `tick:<part key>` presses a part's tick; `sel:<part key>` shows a part's details;
    /// `privacy-tick:<n>` and `privacy-sel:<n>` the nth privacy part's; `safe` presses Tick the
    /// safe ones; `goal:<GB>` ticks enough for a goal; `files` and `definition` open those in
    /// the details; `review` presses Review; `details` shows the status's Details.
    pub fn picture_steps(&mut self, steps: &[String]) -> Result<(), String> {
        self.picture = true;
        self.visible = true;
        // a read the first draw started is let go: the picture's own is made here
        if let Some(r) = self.reading.take() {
            r.progress.cancel();
        }
        self.roots = None;
        if steps.iter().any(|s| s == "privacy") {
            self.privacy_on = true;
        }
        if steps.iter().any(|s| s == "reading") {
            // the real read, on a worker, drawn while it goes: its folders worked out as a
            // picture's are, and its answer never taken
            self.roots_all();
            self.picture = false;
            self.start_read();
            self.picture = true;
            self.frozen = true;
            std::thread::sleep(std::time::Duration::from_millis(150));
            return Ok(());
        }
        self.start_read();
        self.poll();
        if self.own.is_none() {
            return Err(format!("the cleaners' folders couldn't be read: {:?}", self.own_failed));
        }
        let find_part = |pg: &CleanersPage, k: &str| -> Result<(usize, usize), String> {
            pg.rows.iter().enumerate().find_map(|(ci, c)| c.parts.iter().position(|p| p.key == k).map(|pi| (ci, pi))).ok_or_else(|| format!("no part {k}"))
        };
        let find_app = |pg: &CleanersPage, id: &str| -> Result<usize, String> { pg.rows.iter().position(|c| c.id == id).ok_or_else(|| format!("no cleaner {id}")) };
        for s in steps {
            let (what, arg) = s.split_once(':').unwrap_or((s.as_str(), ""));
            match what {
                "privacy" | "reading" => {}
                "entry" => {
                    let e = match arg {
                        "all" => Entry::All,
                        "browsers" => Entry::Browsers,
                        "explorer" => Entry::Explorer,
                        "builtin" => Entry::BuiltIn,
                        "community" => Entry::Community,
                        "proposed" => Entry::Proposed,
                        "unknown" => Entry::Unknown,
                        kind => Entry::Kind(GROUPS.iter().position(|g| g.eq_ignore_ascii_case(kind)).ok_or_else(|| format!("no entry {kind}"))?),
                    };
                    self.act(&Hit::Rail(e));
                }
                "open" => {
                    let ci = find_app(self, arg)?;
                    self.act(&Hit::App(ci));
                }
                "app" => {
                    let ci = find_app(self, arg)?;
                    self.act(&Hit::AppTick(ci));
                }
                "tick" => {
                    let (ci, pi) = find_part(self, arg)?;
                    self.act(&Hit::PartTick(ci, pi));
                }
                "sel" => {
                    let (ci, pi) = find_part(self, arg)?;
                    self.act(&Hit::Part(ci, pi));
                    self.reveal = true;
                }
                "privacy-tick" | "privacy-sel" => {
                    let n: usize = arg.parse().map_err(|_| format!("{s}: a number"))?;
                    let i = self.report().and_then(|r| r.privacy_rows.iter().flat_map(|row| row.parts().iter().copied()).nth(n)).ok_or_else(|| format!("no privacy part {n}"))?;
                    self.act(&if what == "privacy-tick" { Hit::PrivacyTick(i) } else { Hit::Privacy(i) });
                }
                "safe" => {
                    self.act(&Hit::TickSafe);
                }
                "goal" => {
                    self.goal.field_mut().set_text(arg);
                    self.act(&Hit::GoalTick);
                }
                "files" => {
                    self.act(&Hit::Files);
                }
                "definition" => {
                    self.act(&Hit::Definition);
                }
                "review" => {
                    self.act(&Hit::Review);
                }
                "details" => {
                    self.act(&Hit::StatusDetails);
                }
                _ => return Err(format!("no Cleaners step {s}")),
            }
        }
        Ok(())
    }
}

impl Body for CleanersPage {
    fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame) {
        self.scanning = f.scanning;
        self.shown();
        self.poll();
        self.preview_poll();
        self.sync_flow();
        self.poll_flow();
        crate::cleaners_draw::draw(self, p, pane, f);
    }

    fn event(&mut self, cx: &mut Cx<'_, crate::Msg>, event: &Event, _pane: Rect, f: &Frame) -> Took {
        self.scanning = f.scanning;
        if self.poll() | self.preview_poll() | self.poll_flow() {
            cx.request_redraw_all();
        }
        // the review sheet takes the wheel and Escape while it is open; its presses are hits
        if self.sheet_open() {
            self.goal_focused = false;
            match event {
                Event::Wheel { dy, .. } => {
                    let most = (self.geo.sheet_content - self.geo.sheet_list.h).max(0.0);
                    self.flow.sheet_scroll = (self.flow.sheet_scroll - dy).clamp(0.0, most);
                    self.touch();
                    cx.request_redraw_all();
                    return Took::Used;
                }
                Event::Key(k) if k.name == Some(KeyName::Escape) => {
                    self.act(&Hit::Flow(FlowHit::Back));
                    cx.request_redraw_all();
                    return Took::Used;
                }
                Event::Key(_) => return Took::Used,
                _ => {}
            }
        }
        // the goal box has its own keys and caret while it has the keyboard, and a press on it
        let on_box = matches!(event, Event::Press { x, y, .. } if self.geo.goal.contains(*x, *y));
        let enter = matches!(event, Event::Key(k) if k.name == Some(KeyName::Enter));
        let escape = matches!(event, Event::Key(k) if k.name == Some(KeyName::Escape));
        if (self.goal_focused || on_box) && !enter && !(escape && self.goal_focused) {
            let goal = self.geo.goal;
            match self.goal.on_event(cx, &mut self.goal_input, goal, self.goal_focused, event) {
                FieldOutcome::Unused => {}
                FieldOutcome::Focus => {
                    self.goal_focused = true;
                    self.touch();
                    cx.request_redraw_all();
                    return Took::Used;
                }
                _ => {
                    self.touch();
                    cx.request_redraw_all();
                    return Took::Used;
                }
            }
        }
        if escape && self.goal_focused {
            self.goal_focused = false;
            self.touch();
            cx.request_redraw_all();
            return Took::Used;
        }
        let (changed, cursor, took) = self.handle(event);
        if let Some(c) = cursor {
            cx.set_cursor(c);
        }
        if changed {
            cx.request_redraw_all();
        }
        if took { Took::Used } else { Took::Unused }
    }

    fn leave(&mut self) {
        self.hide();
        self.visible = false;
        self.goal_focused = false;
    }

    fn hide(&mut self) {
        self.armed.cancel();
        self.drag = None;
        self.hover = None;
        self.touch();
    }

    fn let_go(&mut self) {
        self.armed.cancel();
        self.drag = None;
    }

    fn apply_settings(&mut self, settings: &Settings) {
        self.settings(settings);
    }

    fn stamp(&self) -> u64 {
        self.rev.wrapping_mul(1_000_003).wrapping_add(self.reading().unwrap_or(0))
    }

    fn hides_footer(&self) -> bool {
        true
    }

    fn show_said(&mut self, said: Option<&str>) {
        if self.window_note.as_deref() != said {
            self.window_note = said.map(str::to_string);
            self.touch();
        }
    }

    fn count(&self) -> Option<u64> {
        self.report().map(|_| self.total().1 as u64)
    }

    fn picture(&mut self, s: &Picture, _pane: Rect, _f: &Frame) -> Result<Option<Took>, String> {
        if !s.cleaners.is_empty() {
            self.picture_steps(&s.cleaners)?;
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look;
    use crate::page::View;
    use mdshared_ui::gfx::Gfx;
    use sprawl_advisor::clean::Action;
    use sprawl_advisor::{Remedy, RulePack};
    use sprawl_core::{Node, ScanMethod};

    /// This account's own folder (another account's would not be tickable).
    fn home() -> PathBuf {
        std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Users\Test"))
    }

    fn finding(rule: &str, rel: &str, bytes: u64, risk: Risk) -> Finding {
        let path = home().join(rel);
        let mut f = Finding {
            path: path.clone(),
            owner: None,
            bytes,
            risk,
            remedy: Remedy::Delete,
            command: None,
            title: rel.to_string(),
            evidence: vec![],
            confidence: 1.0,
            source: Source::Rule(rule.into()),
            allow_protected: false,
            trusted: true,
            builtin: true,
            on_path: true,
            action: None,
            admin: false,
            carved: Vec::new(),
            gain: None,
            forced_from: None,
        };
        f.set_action(Action::Clear { days: 0 }, false);
        f
    }

    /// A report as the read makes one, over the built-in cleaners: Firefox's two parts, Chrome's
    /// cache (amber) and Discord's.
    fn report(gen: u64) -> Report {
        let catalogue = sprawl_advisor::cleaners::catalogue_with(&[RulePack::builtin()], false);
        let findings = vec![
            finding("web.firefox-cache", r"AppData\Local\Mozilla\Firefox\Profiles\a.default\cache2", 600 << 20, Risk::Green),
            finding("app.firefox/startup", r"AppData\Local\Mozilla\Firefox\Profiles\a.default\startupCache", 30 << 20, Risk::Green),
            finding("app.chrome/cache", r"AppData\Local\Google\Chrome\User Data\Default\Cache", 2 << 30, Risk::Amber),
            finding("app.discord/cache", r"AppData\Roaming\discord\Cache", 1 << 30, Risk::Green),
        ];
        let found: HashSet<&str> = findings.iter().filter_map(|f| if let Source::Rule(id) = &f.source { Some(id.as_str()) } else { None }).collect();
        let presence = catalogue.iter().map(|d| if d.parts.iter().any(|p| found.contains(p.rule.as_str())) { Presence::InScan } else { Presence::Absent }).collect();
        let n = findings.len();
        Report {
            facts: Arc::new(sprawl_advisor::facts::Facts::default()),
            tree: gen,
            nodes: vec![None; n],
            counted: vec![true; n],
            held: Vec::new(),
            kept: Vec::new(),
            hidden: None,
            growth: None,
            owners: Vec::new(),
            apps: Vec::new(),
            uninstall: Vec::new(),
            handoff: Vec::new(),
            games: Vec::new(),
            unexplained: Vec::new(),
            quiet: HashSet::new(),
            refill_observations: Vec::new(),
            lens: Arc::new(Vec::new()),
            refused: Vec::new(),
            catalogue,
            presence,
            list_min: Default::default(),
            privacy_on: false,
            privacy: Vec::new(),
            privacy_held: Vec::new(),
            privacy_rows: Vec::new(),
            registry_counts: Default::default(),
            findings,
        }
    }

    fn own(gen: u64) -> Own {
        let tree = Tree { volumes: Vec::new(), root_path: home(), nodes: vec![Node { is_dir: true, ..Default::default() }], errors: 0, method: ScanMethod::Walk };
        Own { tree: Arc::new(tree), report: report(gen), began: SystemTime::now(), roots: 3, unread: Vec::new() }
    }

    /// A page with a read taken, whose memory was read (and is never written: a picture's).
    fn page() -> CleanersPage {
        let mut pg = CleanersPage::new();
        pg.picture = true;
        pg.memory_loaded = true;
        pg.take(own(OWN_GEN + 1));
        pg
    }

    fn row(pg: &CleanersPage, id: &str) -> usize {
        pg.rows.iter().position(|c| c.id == id).unwrap()
    }

    fn part(pg: &CleanersPage, key: &str) -> (usize, usize) {
        pg.rows.iter().enumerate().find_map(|(ci, c)| c.parts.iter().position(|p| p.key == key).map(|pi| (ci, pi))).unwrap()
    }

    #[test]
    fn the_rows_and_the_totals_are_the_reports() {
        let pg = page();
        // the applications with something here, in GROUPS' order, the biggest first in a kind
        let ids: Vec<&str> = pg.rows.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["app.chrome", "app.firefox", "app.discord"]);
        let (total, apps) = pg.total();
        assert_eq!((total, apps), ((600 << 20) + (30 << 20) + (2 << 30) + (1 << 30), 3));
        // the rail: Browsers and Chat, with their applications and sizes
        let kinds: Vec<(&str, usize, u64)> = pg.kinds().into_iter().map(|(g, n, b)| (GROUPS[g], n, b)).collect();
        assert_eq!(kinds, [("Browsers", 2, (2 << 30) + (630 << 20)), ("Chat", 1, 1 << 30)]);
        assert_eq!(pg.count(), Some(3));
        // a kind picked in the rail shows only its applications
        let mut pg = pg;
        pg.act(&Hit::Rail(Entry::Kind(GROUPS.iter().position(|g| *g == "Chat").unwrap())));
        assert_eq!(pg.shown_rows(), vec![row(&pg, "app.discord")]);
    }

    #[test]
    fn an_applications_tick_takes_its_parts_and_a_partly_ticked_one_is_unticked_first() {
        let mut pg = page();
        let ff = row(&pg, "app.firefox");
        assert_eq!(pg.app_state(&pg.rows[ff]), Some(TickState::Unchecked));
        pg.act(&Hit::AppTick(ff));
        assert_eq!(pg.app_state(&pg.rows[ff]), Some(TickState::Checked));
        assert_eq!(pg.app_sub(&pg.rows[ff]), "2 parts · 2 ticked");
        pg.act(&Hit::AppTick(ff));
        assert_eq!(pg.app_state(&pg.rows[ff]), Some(TickState::Unchecked));
        // one part ticked: mixed, and the application's press unticks it (1.0.16's AdvClA)
        let (ci, pi) = part(&pg, "app.firefox/startup");
        pg.act(&Hit::PartTick(ci, pi));
        assert_eq!(pg.app_state(&pg.rows[ff]), Some(TickState::Mixed));
        assert_eq!(pg.part_state(&pg.rows[ci].parts[pi]), Some(true));
        pg.act(&Hit::AppTick(ff));
        assert_eq!(pg.app_state(&pg.rows[ff]), Some(TickState::Unchecked));
        // the bar's count follows the ticks
        pg.act(&Hit::AppTick(ff));
        let (picked, privacy, bytes, up_to, _) = pg.ticked_sum();
        assert_eq!((picked, privacy, bytes, up_to), (2, 0, 630 << 20, false));
    }

    #[test]
    fn ticks_are_remembered_and_put_back_when_the_tab_opens_unless_settings_say_not() {
        let mut pg = page();
        let (ci, pi) = part(&pg, "app.discord/cache");
        pg.act(&Hit::PartTick(ci, pi));
        assert_eq!(pg.memory.cleaner_ticks, vec!["app.discord/cache".to_string()]);
        assert!(pg.memory.cleaner_tick_definitions.contains_key("app.discord/cache"));
        // the next time the tab opens, with this memory
        let mut next = CleanersPage::new();
        next.picture = true;
        next.memory = pg.memory.clone();
        next.memory_loaded = true;
        next.take(own(OWN_GEN + 2));
        let c = &next.rows[row(&next, "app.discord")];
        assert_eq!(next.part_state(&c.parts[0]), Some(true), "put back");
        assert_eq!(next.ticked_sum().0, 1);
        // Settings > Cleaning, "Open Cleaners with my usual ticks" off: none put back
        let mut off = CleanersPage::new();
        off.picture = true;
        off.memory = pg.memory.clone();
        off.memory_loaded = true;
        let mut s = Settings::default();
        s.set_bool(USUAL_TICKS_KEY, false);
        off.settings(&s);
        off.take(own(OWN_GEN + 3));
        assert_eq!(off.ticked_sum().0, 0);
    }

    #[test]
    fn the_bar_counts_ticked_parts_and_says_what_they_are() {
        let mut pg = page();
        assert_eq!((pg.ticked_parts(), pg.ticked_phrase()), (0, String::new()));
        let ff = row(&pg, "app.firefox");
        pg.act(&Hit::AppTick(ff));
        // two parts of Firefox, each safe: deleted for good, and they come back by themselves
        assert_eq!(pg.ticked_parts(), 2);
        assert_eq!(pg.ticked_phrase(), "deleted for good \u{b7} comes back by itself");
        let (ci, pi) = part(&pg, "app.chrome/cache");
        pg.act(&Hit::PartTick(ci, pi));
        assert_eq!(pg.ticked_parts(), 3);
        assert_eq!(pg.ticked_phrase(), "deleted for good \u{b7} comes back by itself \u{b7} takes time to get back");
        // a part's line carries its risk and, for a safe one, that it comes back
        let (ci, pi) = part(&pg, "app.firefox/startup");
        assert_eq!(pg.part_sub(&pg.rows[ci], &pg.rows[ci].parts[pi]), "Safe to delete \u{b7} comes back by itself");
        let (ci, pi) = part(&pg, "app.chrome/cache");
        assert!(pg.part_sub(&pg.rows[ci], &pg.rows[ci].parts[pi]).starts_with("Takes time to get back"));
    }

    #[test]
    fn the_window_draws_no_footer_under_this_page_and_its_notes_come_to_the_bar() {
        let mut page = crate::page::Page::new(true, false, &Settings::default(), false);
        page.tab = crate::page::CLEANERS_TAB;
        let l = page.lay(1360.0, 860.0);
        assert_eq!((l.pane.bottom(), l.foot.h), (850.0, 0.0));
        page.tab = crate::page::SEARCH_TAB;
        assert!(page.lay(1360.0, 860.0).foot.h > 0.0, "the other tabs keep it");
        let mut pg = CleanersPage::new();
        assert!(pg.hides_footer());
        pg.show_said(Some("Copied the path."));
        assert_eq!(pg.window_note.as_deref(), Some("Copied the path."));
    }

    #[test]
    fn tick_the_safe_ones_untick_all_and_a_goal_tick_as_1_0_16_does() {
        let mut pg = page();
        let (safe, bytes) = pg.safe();
        // what comes back by itself: the green parts, never Chrome's amber cache
        assert_eq!(safe.len(), 3);
        assert_eq!(bytes, (630 << 20) + (1 << 30));
        pg.act(&Hit::TickSafe);
        assert_eq!(pg.ticked_sum().0, 3);
        pg.act(&Hit::Untick);
        assert_eq!(pg.ticked_sum().0, 0);
        pg.goal.field_mut().set_text("1");
        pg.act(&Hit::GoalTick);
        assert!(pg.ticked_sum().2 >= 1 << 30, "enough for 1 GB");
        assert!(pg.note.as_deref().is_some_and(|n| n.starts_with("Ticked ")), "{:?}", pg.note);
        pg.goal.field_mut().set_text("lots");
        pg.act(&Hit::GoalTick);
        assert_eq!(pg.note.as_deref(), Some("Type how many GB you need, like 20."));
    }

    #[test]
    fn the_red_button_waits_while_a_scan_or_another_file_operation_runs() {
        let mut pg = page();
        let ff = row(&pg, "app.firefox");
        pg.act(&Hit::AppTick(ff));
        pg.act(&Hit::Review);
        assert!(pg.sheet_open());
        // the memory unreadable: a press past the busy gate stops at the next one, before
        // anything is planned
        pg.memory_error = Some("x".into());
        pg.scanning = true;
        pg.act(&Hit::Flow(FlowHit::Run));
        assert_eq!(pg.flow.said, None, "a scan running: nothing is said and nothing runs (1.0.16's)");
        pg.scanning = false;
        pg.flow.file_op = true;
        pg.act(&Hit::Flow(FlowHit::Run));
        assert_eq!(pg.flow.said, None, "an uncompress running: the same");
        pg.flow.file_op = false;
        pg.act(&Hit::Flow(FlowHit::Run));
        assert!(pg.flow.said.as_deref().is_some_and(|s| s.starts_with("Nothing was cleaned. What the Advisor remembers")), "{:?}", pg.flow.said);
        assert!(pg.cleanup.running().is_none());
    }

    #[test]
    fn review_opens_the_shared_sheet_and_nothing_runs_before_its_button() {
        let mut pg = page();
        let ff = row(&pg, "app.firefox");
        pg.act(&Hit::AppTick(ff));
        pg.act(&Hit::Review);
        assert!(pg.sheet_open(), "the review sheet is open over this page");
        assert!(pg.cleanup.running().is_none() && pg.cleanup.done().is_none());
        // the sheet's boxes and Back run nothing
        pg.act(&Hit::Flow(FlowHit::OwnOk));
        pg.act(&Hit::Flow(FlowHit::CheckAgain));
        pg.act(&Hit::Flow(FlowHit::Back));
        assert!(!pg.sheet_open() && pg.cleanup.running().is_none());
        // the ticks are still there
        assert_eq!(pg.ticked_sum().0, 2);
        // the red button does nothing with the review closed
        pg.act(&Hit::Flow(FlowHit::Run));
        assert!(pg.cleanup.running().is_none());
    }

    #[test]
    fn preview_counts_and_deletes_nothing() {
        let mut pg = page();
        let ff = row(&pg, "app.firefox");
        pg.act(&Hit::AppTick(ff));
        pg.act(&Hit::Preview);
        // a picture's page counts on this thread
        pg.preview_poll();
        assert!(matches!(pg.preview, Some(sprawl_shell::cleaners_logic::PreviewRun::Done(..))));
        assert_eq!(pg.sel, Some(Sel::Preview));
        assert!(pg.cleanup.running().is_none());
        pg.act(&Hit::PreviewClose);
        assert!(pg.preview.is_none() && pg.sel.is_none());
    }

    #[test]
    fn a_part_picked_shows_in_the_details_and_a_second_press_closes_them() {
        let mut pg = page();
        let (ci, pi) = part(&pg, "app.chrome/cache");
        pg.act(&Hit::Part(ci, pi));
        assert_eq!(pg.sel, Some(Sel::Part("app.chrome/cache".into())));
        assert_eq!(pg.sel_row().map(|(c, p)| (c.name.as_str(), p.title.as_str())), Some(("Google Chrome", "Cache")));
        pg.act(&Hit::Part(ci, pi));
        assert_eq!(pg.sel, None);
        // Keep more days: the next choice up, remembered (Chrome's cache keeps none of its own)
        pg.act(&Hit::Part(ci, pi));
        pg.act(&Hit::KeepMore);
        assert_eq!(pg.memory.part_days.get("app.chrome/cache"), Some(&1));
    }

    #[test]
    fn turning_privacy_cleaners_off_leaves_their_entries_and_ticks() {
        let mut pg = page();
        let mut s = Settings::default();
        s.set_bool(sprawl_advisor::privacy::SETTING, true);
        pg.settings(&s);
        assert!(pg.privacy_on && pg.own.is_none(), "their profiles are read: the read starts again");
        pg.take(own(OWN_GEN + 5));
        pg.act(&Hit::Rail(Entry::Browsers));
        s.set_bool(sprawl_advisor::privacy::SETTING, false);
        pg.settings(&s);
        assert_eq!(pg.entry, Entry::All);
        assert!(pg.cleanup.privacy_ticked().is_empty());
    }

    #[test]
    fn the_bar_gives_way_in_order_and_keeps_the_count_its_room() {
        // all of it
        assert_eq!(crate::cleaners_draw::bar_fit(1328.0, 250.0, 150.0, 540.0, 110.0, 50.0, 100.0), crate::cleaners_draw::BarFit { step_names: true, steps: true, lead: true, safe_size: true });
        // the steps' names first, then the goal's lead-in, the size, the steps (the count keeps
        // 170 px: 150 + 170 + 540 + 110 + 50 = 1020)
        let fit = |avail| {
            let f = crate::cleaners_draw::bar_fit(avail, 250.0, 150.0, 540.0, 110.0, 50.0, 100.0);
            (f.step_names, f.lead, f.safe_size, f.steps)
        };
        assert_eq!(fit(1030.0), (false, true, true, true));
        assert_eq!(fit(1000.0), (false, false, true, true));
        assert_eq!(fit(900.0), (false, false, false, true));
        assert_eq!(fit(800.0), (false, false, false, false));
        // a long line under the count asks for more room (up to 360 px), and the steps' names go
        let f = crate::cleaners_draw::bar_fit(1300.0, 250.0, 150.0, 540.0, 110.0, 50.0, 400.0);
        assert!(!f.step_names && f.lead && f.safe_size && f.steps);
    }

    /// Draws the page in the window's pane at `w` by `h`: what it laid out.
    fn drawn(pg: &mut CleanersPage, w: f32, h: f32, dark: bool) -> (Rect, Geo) {
        let mut gfx = Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(w as u32, h as u32);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        let (pal, ink) = (look::palette(dark, false), look::ink(dark));
        let view = View { w, h, active: true, maximized: false, caret_on: false, bar_active: false };
        let f = Frame { view: &view, pal: &pal, ink: &ink, high_contrast: false, icon_face: false, tree: None, focused: true, whole: None, began: None, scanning: false };
        // as the window lays it out for this page: no footer, the pane down to 10 px above the edge
        let mut pane = crate::page::lay(w, h, true).pane;
        pane.h = h - 10.0 - pane.y;
        crate::cleaners_draw::draw(pg, &mut p, pane, &f);
        (pane, pg.geo.clone())
    }

    #[test]
    fn everything_drawn_is_inside_the_pane_and_the_three_columns_split_it() {
        for (w, h) in [(1360.0, 860.0), (900.0, 560.0)] {
            for dark in [true, false] {
                let mut pg = page();
                let ff = row(&pg, "app.firefox");
                pg.act(&Hit::App(ff));
                let (ci, pi) = part(&pg, "web.firefox-cache");
                pg.act(&Hit::Part(ci, pi));
                let (pane, geo) = drawn(&mut pg, w, h, dark);
                for (r, hit) in &geo.hits {
                    assert!(r.x >= pane.x - 0.5 && r.right() <= pane.right() + 0.5 && r.y >= pane.y - 0.5 && r.bottom() <= pane.bottom() + 0.5, "{hit:?} at {r:?} outside {pane:?} ({w}x{h})");
                    // a row's hit is inside its own column: scrolled out of sight, it takes no press
                    if matches!(hit, Hit::App(_) | Hit::Part(..) | Hit::AppTick(_) | Hit::PartTick(..)) {
                        assert!(r.y >= geo.list.y - 0.5 && r.bottom() <= geo.list.bottom() + 0.5, "{hit:?} at {r:?} outside the list {:?}", geo.list);
                    }
                }
                // the rail, the list and the details side by side, the list the widest at 1360
                assert!(geo.list.x >= pane.x + 200.0 && geo.side.x > geo.list.right() - 1.0, "{geo:?}");
                if w > 1000.0 {
                    assert_eq!(geo.side.w + 1.0, crate::cleaners_draw::SIDE_W);
                    assert!(geo.list.w > 600.0);
                }
                // every rail entry is there, or (a short window) the rail scrolls to it
                let entries = [Entry::All, Entry::BuiltIn, Entry::Community, Entry::Proposed, Entry::Unknown];
                if geo.rail_bar.is_none() {
                    for e in entries {
                        assert!(geo.hits.iter().any(|(_, h)| *h == Hit::Rail(e)), "{e:?}");
                    }
                } else {
                    assert!(h < 700.0 && geo.rail_content > geo.rail.h && geo.hits.iter().any(|(_, h)| *h == Hit::Rail(Entry::All)));
                }
                for b in [Hit::TickSafe, Hit::GoalTick, Hit::Preview, Hit::Review, Hit::Goal] {
                    assert!(geo.hits.iter().any(|(_, h)| *h == b), "{b:?} at {w}x{h}");
                }
            }
        }
    }

    #[test]
    fn a_press_and_release_on_a_tick_ticks_it() {
        let mut pg = page();
        let _ = drawn(&mut pg, 1360.0, 860.0, true);
        let ff = row(&pg, "app.firefox");
        let r = pg.geo.hits.iter().find(|(_, h)| *h == Hit::AppTick(ff)).map(|(r, _)| *r).unwrap();
        let (x, y) = (r.cx(), r.cy());
        pg.handle(&Event::Press { x, y, button: Button::Left, clicks: 1 });
        pg.handle(&Event::Release { x, y, button: Button::Left });
        assert_eq!(pg.app_state(&pg.rows[ff]), Some(TickState::Checked));
        // the wheel over the list scrolls it, within its content
        let _ = drawn(&mut pg, 1360.0, 560.0, true);
        let l = pg.geo.list;
        pg.handle(&Event::PointerMove { x: l.cx(), y: l.cy() });
        pg.handle(&Event::Wheel { dx: 0.0, dy: -400.0, precise: true });
        assert!(pg.list_scroll >= 0.0 && pg.list_scroll <= (pg.geo.list_content - l.h).max(0.0));
    }

    #[test]
    fn a_picture_shows_the_fixtures_drive_as_c() {
        let mut pg = CleanersPage::new();
        let sys = std::env::var("SystemDrive").unwrap_or_default();
        assert_eq!(pg.shown_text(&format!(r"{sys}\x")), format!(r"{sys}\x"), "not a picture: as it is");
        pg.picture = true;
        if sys.len() <= 2 {
            assert_eq!(pg.shown_text(r"C:\x"), r"C:\x", "a real drive stays");
        }
    }
}
