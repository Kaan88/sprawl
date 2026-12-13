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
//! ([`Cleanup`]), bound to the findings they were made on as 1.0.16 binds them: an
//! application's tick, a part's, a privacy part's one by one, Tick the safe ones, Untick all,
//! tick enough for a goal and Tick my usual ones, each as 1.0.16 does it. The user's ticks are
//! remembered in the Advisor's memory as 1.0.16 remembers them (written on a worker), and put
//! back each time the tab opens unless Settings > Cleaning says not to.
//!
//! What a run may read and write is its [`Policy`], given when the page is made: a normal
//! window reads the user's folders and memory and writes the memory; tests, a picture's run
//! (`--screenshot`, which reads only its fixture) and a timed run (`--seconds`,
//! `--time-first-paint`) read none of the user's and write nothing.
//!
//! The model is plain state: [`CleanersPage`] holds the read, the ticks and what is open;
//! `cleaners_draw` lays the page out and paints it from that state, and records where things
//! are for the events here. A press is named by what it is on (a cleaner's id, a part's key),
//! never by a place in a list a newer read may have reordered.
//!
//! Review and Preview are the shared clean-up flow's (`clean_flow`, the Advisor's step, which goes
//! through the safety review): Review opens the same review sheet as the Advisor, over this
//! page's own read, and the clean-up runs and ends in this page's bar and pane as it does on
//! the Advisor; Preview counts what the ticks would remove without removing anything. The
//! memory and the ticks here are the ones the Advisor uses too (`advisor_page` holds this page).
//!
//! The Ask the AI pane uses the current Cleaners report and offers suggestions for review.

use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use mdshared_ui::anim::Animator;
use mdshared_ui::controls::checkbox::State as TickState;
use mdshared_ui::controls::field::FramedField;
use mdshared_ui::cursor::Cursor;
use mdshared_ui::gfx::{Painter, Rect};
use mdshared_ui::host::{Button, Cx, Event};
use mdshared_ui::keys::KeyName;
use mdshared_ui::press::Armed;
use mdshared_ui::textfield::{FieldInput, FieldOutcome};
use sprawl_advisor::cleaners::{Class, Presence, GROUPS};
use sprawl_advisor::community::{self, Pack};
use sprawl_advisor::memory::Memory;
use sprawl_advisor::{Finding, Risk, Source};
use sprawl_core::{Progress, Tree};
use sprawl_shell::advisor_report::{analyse, analyse_fixture, FixtureAnalysis, Report};
use sprawl_shell::cleaners_logic::{status_parts, OwnFailed, UNCLAIMED_MAX, UNCLAIMED_MIN};
use crate::ask_ai;
use sprawl_shell::cleaners_rows::{self as rows, app_tick_takes, cleaner_layout, own_failed_drops, ClRow, PartRow, OWN_GEN};
use sprawl_shell::cleanup_logic::{key, safe_tick_candidate, untickable_in, Cleanup, SelectionContext};
use sprawl_shell::settings::Settings;

use crate::clean_flow::{self, Active, FlowState, Origin};
use crate::community_downloads::{self as downloads, Downloads, Preferences};
use crate::flow_draw::FlowHit;
use crate::tabs::{Body, Frame, Picture, Took};

/// The settings key of Settings > Cleaning, "Open Cleaners with my usual ticks".
pub const USUAL_TICKS_KEY: &str = "clUsualTicks";
/// How long the tab's own read stays good: an older one is read again when the tab opens.
const FRESH_SECS: u64 = 300;
/// How long a look at the programs running stays good (1.0.16's `cleaner_procs`).
const PROCS_FRESH: Duration = Duration::from_secs(3);
/// What the Preview says when its numbers aren't what a run frees now ([`CleanersPage::preview_stale`]).
pub const PREVIEW_STALE: &str = "The ticks or a setting changed since: preview again for these numbers.";
/// Why a control can't be used now: what a press on it says.
pub const WHY_NOT_READ: &str = "Nothing is listed yet: wait for the read of the folders the cleaners look at.";
pub const WHY_BUSY: &str = "The folders the cleaners look at are being read now.";
pub const WHY_NO_USUAL: &str = "None of your usual ones is here to tick, or they are all ticked already.";
/// Review and Preview with nothing ticked, and Preview while it counts.
pub const WHY_NOTHING_TICKED: &str = "Nothing is ticked: tick what should go first.";
pub const WHY_COUNTING: &str = "Preview is counting what would go now.";
/// The longest a Keep waits for a save already going before its own.
const KEEP_SAVE_WAIT: Duration = Duration::from_secs(5);
const MEMORY_SAVE_SUMMARY: &str = "Couldn't save Advisor memory. See Details.";
const AMBER_WARNING: &str = "takes time to get back";
const MEMORY_READ_SUMMARY: &str = "Couldn't read Advisor memory. Saving is off. See Details.";
/// The timer of a text selection that scrolls at the edge of the goal box.
pub const GOAL_TIMER: &str = "cleaners-goal";
const PROCS_TIMER: &str = "cleaners-processes";
/// The goal box's caret, on the window's animator.
pub const GOAL_CARET: &str = "cleaners-goal-caret";
/// The details' tag for a part whose risk says it regrows (Green: "comes back by itself when
/// needed").
pub const COMES_BACK_TAG: &str = "Comes back by itself";
/// The bar's line with nothing ticked (the mockup's): the way to tick, and the promise.
pub const TICK_WHAT: &str = "Tick what should go.";
pub const NOTHING_GOES: &str = "Nothing is removed before you review it and confirm.";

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
    /// A privacy part, by its path's key (`key`).
    Privacy(String),
    /// What was read for this list, and what was left out (the summary's Details).
    Status,
    /// What Preview counted (the exact files the ticks would remove).
    Preview,
}

/// Where a press can land. A row is named by what it is (a cleaner's id, a part's key, a
/// privacy part's path key), never by its place in the list: a read that lands between a press
/// and its release reorders the rows, and a place would then name another row.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Rail(Entry),
    Check,
    StatusDetails,
    /// An application's row (opens or closes it), by its cleaner's id.
    App(String),
    AppTick(String),
    /// A part's row (shows it in the details), by the part's key.
    Part(String),
    PartTick(String),
    /// A privacy part's row and its tick, by its path's key.
    Privacy(String),
    PrivacyTick(String),
    /// A control that can't be used now (a disabled button, a part that can't be ticked): a
    /// press says why, and does nothing else.
    Why(String),
    Usual,
    TickSafe,
    Untick,
    Goal,
    GoalTick,
    Preview,
    Review,
    KeepMore,
    Definition,
    Files,
    Explorer,
    LeftOut,
    FetchCommunity,
    CommunityPack(Pack),
    CommunityDefinition(String),
    CommunityUse(String),
    /// The list's scroll bar, the details pane's and the rail's.
    ListBar,
    SideBar,
    RailBar,
    /// The clean-up flow's pieces: the review sheet, the run's bar, the result.
    Flow(FlowHit),
    /// Preview's Close.
    PreviewClose,
    /// The details pane's two tabs.
    PaneDetails,
    PaneAsk,
    Ai(ask_ai::Hit),
    RuleProposal(crate::ai_proposals::Decision),
}

impl From<FlowHit> for Hit {
    fn from(h: FlowHit) -> Hit {
        Hit::Flow(h)
    }
}

impl From<crate::ai_proposals::Decision> for Hit {
    fn from(decision: crate::ai_proposals::Decision) -> Self { Self::RuleProposal(decision) }
}

/// The cleaners' folders as read by the tab itself, and the report made from them.
pub struct Own {
    pub tree: Arc<Tree>,
    pub volumes: Vec<sprawl_shell::drives::VolumeStamp>,
    pub report: Report,
    /// When the read began: anything newer stays, as with a scan.
    pub began: SystemTime,
    pub roots: usize,
    /// Folders the cleaners look at that couldn't be opened, with Windows' reason.
    pub unread: Vec<(PathBuf, String)>,
    /// What the page shows of this read that costs a walk or a file to work out, worked out
    /// once with it (on the read's worker), never on a draw.
    pub derived: Derived,
    eligibility: Vec<TickEligibility>,
}

struct TickEligibility {
    why_not: Option<&'static str>,
    /// A run would take it once ticked (the run's rule, for this account): what is inside
    /// another is then judged by the ticked items only, not by the report as `why_not` is.
    runs: bool,
    other_account: bool,
    held: bool,
    quiet: bool,
}

impl TickEligibility {
    fn for_report(report: &Report, fixture: Option<&FixtureAnalysis>) -> Vec<Self> {
        match fixture {
            Some(f) => Self::gather(report, Some(&f.home), |finding| fixture_tool_held(finding, f.owner_tools)),
            None => {
                let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
                Self::gather(report, home.as_deref(), resolve_live_tool)
            }
        }
    }

    fn gather(report: &Report, home: Option<&Path>, held: impl Fn(&Finding) -> bool) -> Vec<Self> {
        report.findings.iter().zip(&report.counted).map(|(f, &counted)| Self {
            why_not: untickable_in(f, counted, home),
            runs: untickable_in(f, true, home).is_none(),
            other_account: sprawl_advisor::finding::other_account(&f.path, home),
            held: held(f),
            quiet: report.quiet.contains(&key(&f.path)),
        }).collect()
    }

    fn bulk(&self, f: &Finding) -> bool {
        self.why_not.is_none() && !self.other_account && !self.held && !self.quiet && !f.privacy()
    }
}

#[cfg(not(test))]
fn resolve_live_tool(f: &Finding) -> bool {
    sprawl_shell::cleanup_logic::held_in_app(f).is_some()
}

#[cfg(test)]
fn resolve_live_tool(_: &Finding) -> bool {
    panic!("Cleaners tried to probe the host's owner-tool eligibility");
}

fn fixture_tool_held(f: &Finding, owner_tools: bool) -> bool {
    !owner_tools && sprawl_advisor::clean::action(f).is_some_and(|(action, admin)| {
        admin || matches!(action, sprawl_advisor::finding::Action::Tool { .. })
    })
}

/// What a read's report shows that is worked out once with it: the folders no cleaner knows,
/// what the AI's proposed cleaners match now.
#[derive(Clone, Debug, Default)]
pub struct Derived {
    pub unclaimed: Vec<(PathBuf, u64)>,
    /// By the proposed cleaner's id: how many parts and bytes it matches now (None: it can't be
    /// matched against this read).
    pub proposals: HashMap<String, Option<(usize, u64)>>,
}

impl Derived {
    /// Worked out for `tree` and `catalogue`, with `memory`'s proposals.
    pub fn of(tree: &Tree, catalogue: &[sprawl_advisor::cleaners::CleanerDef], memory: &Memory, fixture: Option<&sprawl_advisor::privacy::Places>) -> Derived {
        let mut unclaimed = match fixture {
            Some(places) => {
                let roots = [&places.local, &places.roaming].map(|p| p.to_string_lossy().into_owned());
                sprawl_advisor::cleaners::unclaimed_fixture(tree, catalogue, UNCLAIMED_MIN, &roots)
            }
            None => sprawl_advisor::cleaners::unclaimed(tree, catalogue, UNCLAIMED_MIN),
        };
        unclaimed.truncate(UNCLAIMED_MAX);
        let proposals = memory.cleaner_proposals.iter().map(|p| (p.cleaner.id.clone(), sprawl_advisor::cleaners::match_now(tree, &p.cleaner).ok())).collect();
        Derived { unclaimed, proposals }
    }
}

/// What a read sends back: the memory when it was read for it, the programs running (None:
/// Windows couldn't say), and the read.
pub struct Answer {
    pub memory: Option<Result<Memory, String>>,
    pub procs: Option<ProcessLook>,
    pub own: Result<Own, OwnFailed>,
}

/// What a read is asked for.
pub struct Job {
    pub roots: Vec<PathBuf>,
    pub covered_scan: Option<(Arc<Tree>, SystemTime, Vec<sprawl_shell::drives::VolumeStamp>)>,
    /// The memory the page has (None: not read yet, the read reads it).
    pub memory: Option<Memory>,
    pub community_choice: Option<bool>,
    pub privacy_on: bool,
    pub gen: u64,
    pub progress: Arc<Progress>,
}

/// What reads the folders: the real [`read`], a picture's [`fixture_reader`], or a test's.
pub type Reader = Arc<dyn Fn(Job) -> Answer + Send + Sync>;
/// What writes the memory, merged with what is on disk since `base` (mine, base), and gives
/// back what it wrote: the real [`Memory::save_merged`], or a test's.
pub type Sink = Arc<dyn Fn(&Memory, &Memory) -> Result<Memory, String> + Send + Sync>;
/// How the memory is read when Settings or a Keep needs it before any read did (1.0.16's
/// `memory_ready`): [`Memory::load_app`], or a test's.
pub type Load = fn() -> Result<Memory, String>;
/// What lists the programs running (None: Windows couldn't say).
pub type Procs = Arc<dyn Fn() -> Option<HashSet<String>> + Send + Sync>;
type ProcessLook = (Instant, Option<HashSet<String>>);

struct CatalogueRead {
    answer: Receiver<Vec<sprawl_advisor::cleaners::CleanerDef>>,
    #[cfg(test)]
    worker: Option<std::thread::JoinHandle<()>>,
}

fn copy_community_choices(target: &mut Memory, from: &Memory) {
    target.community_off = from.community_off;
    target.community_on.clone_from(&from.community_on);
    target.community_packs_off.clone_from(&from.community_packs_off);
}

#[cfg(test)]
impl Drop for CatalogueRead {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() { let _ = worker.join(); }
    }
}

/// What this run of Sprawl lets the page do: write the Advisor's memory (`persist`), and read
/// the user's own (`profile`: the memory, the folders the cleaners look at, the AI's config,
/// the programs running). A normal window does both; tests, a picture's run and a timed run do
/// neither ([`Policy::for_run`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub persist: bool,
    pub profile: bool,
}

impl Policy {
    pub const LIVE: Policy = Policy { persist: true, profile: true };
    pub const SEALED: Policy = Policy { persist: false, profile: false };

    /// The policy of a run: a picture's (`--screenshot`) or a timed one (`--seconds`,
    /// `--time-first-paint`) is sealed, a window opened to be used is live.
    pub fn for_run(picture: bool, timed: bool) -> Policy {
        if picture || timed {
            Policy::SEALED
        } else {
            Policy::LIVE
        }
    }
}

/// A part's folder's biggest files: the part's key, the report's generation, how many files,
/// and the biggest (name, size).
pub type FilesList = (String, u64, u64, Vec<(String, u64)>);

/// A read going on.
struct Reading {
    progress: Arc<Progress>,
    rx: Receiver<Answer>,
    /// The memory's own choices (keep more days) as they were when the read began: a read
    /// begun before a change is dropped, and the folders read again.
    memory_rev: u64,
    /// The rules' count when the read began: its report, made, settles what was owed.
    rules_gen: u64,
    /// The memory wasn't read when the read began: the worker read it for itself, and its
    /// report is made with that memory's rules.
    own_memory: bool,
}

/// The memory's saves: one at a time, on a worker; asked again while one is going, the latest
/// memory goes when it is done (merged with the one before it as its base).
#[derive(Default)]
struct Saves {
    sink: Option<Sink>,
    /// The save going on: the memory sent, and its answer.
    going: Option<(Memory, Receiver<Result<(), String>>)>,
    again: bool,
    /// The last save failed, and why.
    error: Option<String>,
}

/// One piece of the shared bar's line: its text, whether it is never the piece cut to fit (a
/// warning), and how it is coloured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub keep: bool,
    pub tone: Tone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// What ticking or saving costs, or a problem: the warning colour.
    Warn,
    /// What a press of this page's said (why a control does nothing, what a goal ticked).
    Note,
    /// What the window said (a command's answer).
    Said,
    /// The rest: quiet.
    Quiet,
}

impl Piece {
    fn new(text: impl Into<String>, keep: bool, tone: Tone) -> Piece {
        Piece { text: text.into(), keep, tone }
    }
}

/// A tag in the details, and how it is coloured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TagTone {
    Muted,
    Link,
    Risk(Risk),
    Alert,
}

/// Wakes the window a few times a second while a read goes on, so its count moves; stops when
/// the read is done or dropped.
fn keep_awake(done: Arc<AtomicBool>, progress: Arc<Progress>) {
    std::thread::spawn(move || {
        // at most ten minutes of it, whatever happens to the read
        for _ in 0..2400 {
            std::thread::sleep(Duration::from_millis(250));
            if progress.is_cancelled() || done.load(Ordering::Relaxed) {
                break;
            }
            crate::views_body::wake();
        }
    });
}

/// What the last draw laid out, for the events after it.
#[derive(Default, Clone, Debug)]
pub struct Geo {
    /// The report the hits were laid out for (its generation): a press made over another
    /// report's rows is let go.
    pub gen: Option<u64>,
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
    pub rail_selection: Option<(f32, f32)>,
    pub goal: Rect,
    /// The review sheet's list and how tall its content is (for its wheel).
    pub sheet_list: Rect,
    pub sheet_content: f32,
    /// The review sheet's scroll bar (track, thumb), and its generation as drawn.
    pub sheet_bar: Option<(Rect, Rect)>,
    pub sheet_gen: Option<u64>,
    /// Where the part shown in the details is in the list's content (its top), when it is
    /// listed.
    pub sel_top: Option<(f32, f32)>,
    /// The line drawn beside or under each part and privacy part (by its key), as drawn.
    pub subs: Vec<(String, String)>,
    #[cfg(test)]
    pub bar_message: (String, f32),
    #[cfg(test)]
    pub goal_has_keyboard: bool,
    #[cfg(test)]
    pub rendered_sizes: Vec<(&'static str, String)>,
    /// The summary's legend items as drawn (an item not drawn has no width).
    #[cfg(test)]
    pub legend: Vec<Rect>,
}

pub struct CleanersPage {
    /// Settings > Cleaning, "Show privacy cleaners".
    pub privacy_on: bool,
    /// Settings > Cleaning, "Open Cleaners with my usual ticks".
    pub usual_ticks: bool,
    /// Settings > Cleaning, "Send my own files to the Recycle Bin instead of deleting them".
    pub recycle_on: bool,
    /// A picture's run: no read starts by itself, the read is made on the caller's thread.
    pub picture: bool,
    /// Reads and saves are made on the caller's thread (a picture's run, tests): their answers
    /// are still taken at the next [`poll`](Self::poll), as a worker's are.
    pub(crate) inline: bool,
    /// How long a Keep's save waits for a save already going ([`KEEP_SAVE_WAIT`]; shorter in
    /// tests).
    pub(crate) keep_wait: Duration,
    /// What this run lets the page read and write.
    pub policy: Policy,
    /// A test's [`World`](clean_flow::World) for the flow, in place of the app's own: no test
    /// reads the real Keep list for its figures.
    #[cfg(test)]
    pub(crate) test_world: Option<std::rc::Rc<dyn clean_flow::World>>,
    /// A picture's fixture: the folder that stands for the system drive (`SystemDrive`), which
    /// every folder of the user's the read looks in is inside. Its paths are shown from `C:`.
    pub fixture: Option<PathBuf>,
    /// What reads the folders (None: this run reads none of the user's).
    reader: Option<Reader>,
    /// What lists the programs running (None: only the read's own look).
    procs_reader: Option<Procs>,
    /// A picture of the read as it goes: its answer is not taken.
    frozen: bool,
    pub memory: Memory,
    pub community_prefs: Preferences,
    pub downloads: Downloads,
    pub community_defs: Option<Vec<sprawl_advisor::cleaners::CleanerDef>>,
    community_loading: Option<CatalogueRead>,
    pub community_definition: Option<String>,
    pub community_error: Option<String>,
    report_refresh: bool,
    memory_base: Option<Memory>,
    /// How the memory is read when it is needed before a read read it (a test's in a test).
    pub load_memory: Load,
    memory_loaded: bool,
    mcp_memory_revision: u64,
    /// The memory couldn't be read: why. Nothing is saved then.
    pub memory_error: Option<String>,
    /// Bumped by each change the read itself acts on (keep more days).
    memory_rev: u64,
    saves: Saves,
    pub own: Option<Own>,
    reading: Option<Reading>,
    /// The paths each clean-up started took, until the window has them (it does not count the
    /// folder changes they make as changes from outside).
    pub own_started: Vec<(Vec<String>, std::time::Instant)>,
    pub own_failed: Option<OwnFailed>,
    own_count: u64,
    /// The folders the cleaners look at, and the large ones the quick read leaves out.
    roots: Option<(Vec<PathBuf>, Vec<PathBuf>)>,
    covered_scan: Option<(Arc<Tree>, SystemTime, Vec<sprawl_shell::drives::VolumeStamp>)>,
    /// The applications and parts of the report on show, in order.
    pub rows: Vec<ClRow>,
    pub cleanup: Cleanup,
    /// The clean-up flow's own state: the review sheet, the run and its result (shared with the
    /// Advisor, which holds this page).
    pub flow: FlowState,
    /// What Preview counted, or is counting.
    pub preview: Option<sprawl_shell::cleaners_logic::PreviewRun>,
    /// The programs running as last looked at, and when (None inside: Windows couldn't say).
    pub procs: Option<ProcessLook>,
    procs_rx: Option<Receiver<ProcessLook>>,
    /// The folder's biggest files of the part whose files are shown, worked out when they were
    /// asked for: its key, the report's generation, how many files, and the biggest twelve.
    pub files_list: Option<FilesList>,
    /// The map codes for the open file list, built once against its report's tree.
    files_lens: std::cell::OnceCell<Option<Arc<Vec<u8>>>>,
    /// What a goal ticked that takes time to get back, named (a warning the bar keeps).
    pub goal_amber: Option<String>,
    /// A scan is reading (from the window): no clean-up starts meanwhile, as in 1.0.16.
    pub scanning: bool,
    /// The review sheet's generation the press held began on (the red button acts only on it).
    press_sheet: Option<u64>,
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
    /// The pane's Ask the AI tab is on show.
    pub ask: bool,
    pub ai: ask_ai::Pane,
    ai_out: Option<Took>,
    ai_count: Option<(u64, ask_ai::Hit, Option<String>)>,
    ai_matches: Option<Receiver<ai::ProposalMatches>>,
    checked_rules_gen: Option<u64>,
    pub rail_scroll: f32,
    /// The summary's height (and the legend's width it was laid out for) held while a clean-up
    /// runs or its result shows: a read made under the result (at the run's end, after a Put
    /// back) can change the kinds, and the legend's wrap must not move the result's buttons.
    pub summary_held: Option<(f32, f32)>,
    /// The next draw scrolls the list to the part shown in the details (a picture's pick).
    pub reveal: bool,
    pub goal: FramedField,
    goal_input: FieldInput,
    pub goal_focused: bool,
    /// What the bar says of a press: why a button does nothing here, or what a goal ticked.
    pub note: Option<String>,
    note_required: bool,
    note_first: bool,
    /// What the window refused without a press here while a clean-up's result showed: said
    /// under the result's rows, where appearing moves no Put back; `note`, above them, is left
    /// as it was. Gone only with the next press here or with the result: going (or getting
    /// shorter) without a press, it could pull the rows down under the pointer when the pane is
    /// scrolled to its end, so a later refusal is added after it (round 2 of PR 34).
    pub note_below: Option<String>,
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
    /// A page that reads and writes nothing of the user's ([`Policy::SEALED`]).
    pub fn new() -> CleanersPage {
        Self::with_policy(Policy::SEALED)
    }

    /// A page for a run with `policy`: a live run reads the folders and the memory, and writes
    /// the memory; a sealed one starts with a new memory it never writes, and reads nothing.
    pub fn with_policy(policy: Policy) -> CleanersPage {
        let reader: Option<Reader> = policy.profile.then(|| Arc::new(read) as Reader);
        let sink: Option<Sink> = policy.persist.then(|| Arc::new(|mine: &Memory, base: &Memory| mine.save_merged(base).map_err(|e| e.to_string())) as Sink);
        let procs_reader: Option<Procs> = policy.profile.then(|| Arc::new(sprawl_advisor::procs::running) as Procs);
        CleanersPage {
            privacy_on: false,
            usual_ticks: true,
            recycle_on: true,
            picture: false,
            inline: false,
            keep_wait: KEEP_SAVE_WAIT,
            policy,
            #[cfg(test)]
            test_world: None,
            fixture: None,
            reader,
            procs_reader,
            frozen: false,
            memory: Memory::fresh(),
            community_prefs: Preferences::read(&Settings::default()),
            downloads: Downloads::new(policy.profile && policy.persist),
            community_defs: None,
            community_loading: None,
            community_definition: None,
            community_error: None,
            report_refresh: false,
            memory_base: None,
            load_memory: || Memory::load_app().map_err(|e| e.to_string()),
            // a sealed run has nothing to read: its memory is a new one, from the start
            memory_loaded: !policy.profile,
            mcp_memory_revision: 0,
            memory_error: None,
            memory_rev: 0,
            saves: Saves { sink, ..Saves::default() },
            own: None,
            reading: None,
            own_started: Vec::new(),
            own_failed: None,
            own_count: 0,
            roots: None,
            covered_scan: None,
            rows: Vec::new(),
            cleanup: Cleanup::default(),
            flow: FlowState::default(),
            preview: None,
            procs: None,
            scanning: false,
            press_sheet: None,
            procs_rx: None,
            files_list: None,
            files_lens: std::cell::OnceCell::new(),
            goal_amber: None,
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
            ask: false,
            ai: ask_ai::Pane::new("Ask about cleaning"),
            ai_out: None,
            ai_count: None,
            ai_matches: None,
            checked_rules_gen: None,
            rail_scroll: 0.0,
            summary_held: None,
            reveal: false,
            goal: FramedField::new().with_placeholder(sprawl_shell::advisor_logic::GOAL_EXAMPLE),
            goal_input: FieldInput::new().timer_name(GOAL_TIMER),
            goal_focused: false,
            note: None,
            note_required: false,
            note_first: false,
            note_below: None,
            window_note: None,
            hover: None,
            armed: Armed::default(),
            drag: None,
            geo: Geo::default(),
            pointer: (0.0, 0.0),
            rev: 0,
        }
    }

    /// The page with these in place of the run's own reader, memory writer and look at the
    /// programs running (tests).
    #[cfg(test)]
    pub(crate) fn wired(mut self, reader: Option<Reader>, sink: Option<Sink>, procs: Option<Procs>) -> CleanersPage {
        self.reader = reader;
        self.saves.sink = sink;
        self.procs_reader = procs;
        self
    }

    /// The page as one whose memory hasn't been read yet (tests: a first read reads it).
    #[cfg(test)]
    pub(crate) fn unread(mut self) -> CleanersPage {
        self.memory_loaded = false;
        self
    }

    /// The report on show.
    pub fn report(&self) -> Option<&Report> {
        self.own.as_ref().map(|o| &o.report)
    }

    /// What this page has running, for the activity pill: its read of the cleaners' folders, the
    /// preview's count, and a clean-up (of the tab whose report it is for).
    pub fn jobs_of(&self, r: &mut sprawl_shell::jobs::Running) {
        r.cleaners_read |= self.reading.is_some();
        r.fetch |= self.downloads.running();
        r.preview |= matches!(self.preview, Some(sprawl_shell::cleaners_logic::PreviewRun::Counting(_)));
        if self.cleanup.running().is_some() {
            r.cleanup = Some(if self.flow.origin == Some(Origin::Cleaners) { "TabCleaners" } else { "TabAdvisor" });
        }
    }

    /// The read is going on: how many items it has read so far.
    pub fn reading(&self) -> Option<u64> {
        self.reading.as_ref().map(|r| r.progress.items())
    }

    /// This run reads the folders the cleaners look at (not a test's or a timed run's).
    pub fn reads(&self) -> bool {
        self.reader.is_some()
    }

    fn touch(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    // ---- the read ------------------------------------------------------------------------

    /// The folders the cleaners look at (built-in and the user's own cleaners), and the large
    /// Windows folders the quick read leaves to a scan of the drive (1.0.16's
    /// `cleaner_roots_all`).
    pub fn roots_all(&mut self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        if !self.policy.profile {
            return self.roots.clone().unwrap_or_default();
        }
        let privacy_on = self.privacy_on;
        self.roots
            .get_or_insert_with(|| {
                let mut packs = vec![sprawl_advisor::RulePack::builtin()];
                packs.extend(sprawl_advisor::memory::load_packs().0);
                sprawl_advisor::cleaners::quick_roots(&sprawl_advisor::cleaners::catalogue_with(&packs, privacy_on))
            })
            .clone()
    }

    /// Reads the cleaners' folders and checks them, off the UI thread (the tab opened, Check
    /// again). Every finding passes the same safety checks, against this read. A run that reads
    /// none of the user's folders starts nothing.
    pub fn start_read(&mut self) {
        if self.reading.is_some() {
            return;
        }
        let Some(reader) = self.reader.clone() else { return };
        if self.ai_count.take().is_some() { self.ai.cancel(); }
        self.ai.invalidate(None);
        #[cfg(test)]
        assert!(!self.policy.profile, "a Cleaners test tried live root or exclusion discovery");
        self.own_failed = None;
        let covered_scan = self.covered_scan.clone();
        let mut roots = if covered_scan.is_some() { Vec::new() } else { self.roots_all().0 };
        self.own_count += 1;
        let gen = OWN_GEN + self.own_count;
        let memory = self.memory_loaded.then(|| self.memory.clone());
        // the folders Settings > Scanning says to skip are the user's: read from their settings
        // only by a run that may
        let progress = if self.policy.profile { sprawl_advisor::exclusions::progress() } else { Progress::new() };
        if self.policy.profile {
            roots.retain(|p| !progress.excludes(&sprawl_core::canonical_root(p)));
        }
        let job = Job { roots, covered_scan, memory, community_choice: self.community_prefs.choice, privacy_on: self.privacy_on, gen, progress: progress.clone() };
        let (tx, rx) = channel();
        let done = Arc::new(AtomicBool::new(false));
        let d2 = done.clone();
        let work = move || {
            let _ = tx.send(reader(job));
            d2.store(true, Ordering::Relaxed);
            crate::views_body::wake();
        };
        if self.picture || self.inline {
            work();
        } else {
            keep_awake(done, progress.clone());
            std::thread::spawn(work);
        }
        self.reading = Some(Reading { progress, rx, memory_rev: self.memory_rev, rules_gen: self.memory.rules_gen, own_memory: !self.memory_loaded });
        self.invalidate_hits();
        self.touch();
    }

    /// What came back from the workers: a read, a save of the memory, a look at the programs
    /// running. A read's report is shown and the ticks set for it; one begun before a change
    /// it acts on (keep more days) is dropped and the folders read again. True when something
    /// changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = self.poll_saves();
        changed |= self.poll_procs();
        if self.frozen {
            return changed;
        }
        let Some(r) = &self.reading else { return changed };
        let a = match r.rx.try_recv() {
            Ok(a) => a,
            Err(TryRecvError::Empty) => return changed,
            Err(TryRecvError::Disconnected) => Answer { memory: None, procs: None, own: Err(OwnFailed::Unreadable) },
        };
        let stale = r.memory_rev != self.memory_rev;
        // the rules the read was made with: the memory's it read for itself on the first read
        // (which can be newer than the page's), else the page's when it began; also when the
        // Advisor installed a memory meanwhile (the read was still made with its own)
        let rules_gen = match (&a.memory, r.own_memory) {
            (Some(Ok(m)), true) => m.rules_gen,
            _ => r.rules_gen,
        };
        self.reading = None;
        self.take_memory(a.memory);
        if let Some(look) = a.procs {
            self.install_procs(look);
        }
        if stale {
            // read with the old choices: its findings would act on them
            self.start_read();
            self.touch();
            return true;
        }
        let made = a.own.is_ok();
        // what refilled quickly since it was cleaned is learned (1.0.16's `mark_refills`)
        let refilled = a.own.as_ref().is_ok_and(|o| self.memory_loaded && self.memory.learning.mark_refills(&o.report.refill_observations));
        self.install(a.own);
        self.checked_rules_gen = made.then_some(rules_gen);
        if refilled {
            self.save_memory();
        }
        // a read begun with the rules as they are, made, settles what was owed (1.0.16 settles it
        // only on a report made, and saves it)
        if made && self.memory.check_finished(rules_gen) {
            self.save_memory();
        }
        self.touch();
        true
    }

    /// An event while this page's review sheet is open: Some(whether something changed) when
    /// the sheet took it whole (the wheel, a key, Escape for Back, a press swallowed, the sheet's
    /// thumb, a release of the red button pressed on another sheet); None when it goes on to
    /// [`handle`](Self::handle). The click sequence that opened the review is swallowed (a
    /// double-click's second press on Review), and so is a press before the sheet was drawn.
    pub fn sheet_input(&mut self, event: &Event) -> Option<bool> {
        if !self.sheet_open() {
            return None;
        }
        if let Event::Press { x, y, button: Button::Left, .. } = event {
            let back = self.hit_at(*x, *y) == Some(Hit::Flow(FlowHit::Back));
            if !self.flow.sheet_accepts_press(self.geo.sheet_gen, back) {
                return Some(false);
            }
        }
        self.goal_focused = false;
        match event {
            Event::Wheel { dy, .. } => {
                let most = (self.geo.sheet_content - self.geo.sheet_list.h).max(0.0);
                self.flow.sheet_scroll = (self.flow.sheet_scroll - dy).clamp(0.0, most);
                self.touch();
                Some(true)
            }
            Event::Key(k) if k.name == Some(KeyName::Escape) => {
                self.act(&Hit::Flow(FlowHit::Back));
                Some(true)
            }
            Event::Key(_) => Some(false),
            Event::Press { x, y, clicks, button: Button::Left } => {
                let hit = self.hit_at(*x, *y);
                let back = hit == Some(Hit::Flow(FlowHit::Back));
                self.press_sheet = self.flow.sheet_press(*clicks, self.geo.sheet_gen, back);
                if self.press_sheet.is_none() {
                    self.let_go();
                    return Some(false);
                }
                // the sheet's thumb is dragged
                if let (Some(Hit::Flow(FlowHit::SheetBar)), Some((_, thumb))) = (hit, self.geo.sheet_bar) {
                    let grab = if thumb.contains(*x, *y) { *y - thumb.y } else { thumb.h / 2.0 };
                    self.drag = Some((Hit::Flow(FlowHit::SheetBar), grab));
                    self.sheet_drag(*y);
                    return Some(true);
                }
                None
            }
            Event::PointerMove { y, .. } if matches!(self.drag, Some((Hit::Flow(FlowHit::SheetBar), _))) => {
                self.sheet_drag(*y);
                Some(true)
            }
            Event::Release { button: Button::Left, .. } => {
                // the red button: only for a press that began on this sheet as drawn
                let pressed = self.press_sheet.take();
                if self.held() == Some(&Hit::Flow(FlowHit::Run)) && !self.flow.run_release_ok(pressed) {
                    self.let_go();
                    return Some(true);
                }
                None
            }
            _ => None,
        }
    }

    /// The sheet's thumb held at `y`: its list scrolled to match.
    fn sheet_drag(&mut self, y: f32) {
        let (Some((_, grab)), Some((track, thumb))) = (self.drag.clone(), self.geo.sheet_bar) else { return };
        self.flow.sheet_scroll = mdshared_ui::scroll::offset_for_thumb(track, thumb.h, y - grab, self.geo.sheet_content, self.geo.sheet_list.h);
        self.touch();
    }

    /// The tab is on screen.
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// The folders read again now, a read in flight dropped first (Put back wrote registry
    /// values back: what it read may be from before).
    pub fn read_again(&mut self) {
        if let Some(r) = self.reading.take() {
            r.progress.cancel();
        }
        self.start_read();
    }

    fn select_read_source(&mut self, tree: Option<&Arc<Tree>>, began: Option<SystemTime>, filtered: bool, scanning: bool, volumes: &[sprawl_shell::drives::VolumeStamp]) {
        if scanning || self.frozen().is_some() { return; }
        let scan = (!filtered && crate::advisor_page::scan_covers_cleaners(tree, || self.roots_all().0))
            .then(|| (tree.unwrap().clone(), began.unwrap_or_else(SystemTime::now), volumes.to_vec()));
        let changed = match (&self.covered_scan, &scan) {
            (Some((previous, _, before)), Some((current, _, now))) => !Arc::ptr_eq(previous, current) || before != now,
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.covered_scan = scan;
            self.report_refresh = true;
            self.refresh_report();
        }
    }

    /// A read's result on show, or its failure: either way the rows change, so a press held
    /// over the old ones is let go and their places forgotten.
    fn install(&mut self, got: Result<Own, OwnFailed>) {
        match got {
            Ok(o) => self.take(o),
            Err(why) => {
                self.forget_rows();
                // a failed read replaces the last one: its report and its ticks go
                self.own_failed = Some(why);
                own_failed_drops(&mut self.cleanup);
                self.cleanup.bind(None);
                self.goal_amber = None;
                self.own = None;
                self.rows.clear();
            }
        }
    }

    /// The rows on show are about to change: a press held over them, a thumb held, the hover
    /// and where things were drawn all go.
    fn forget_rows(&mut self) {
        self.viewport_changed();
        self.files_list = None;
        self.files = None;
        self.files_lens.take();
    }

    /// A read's result on show: its rows, and the ticks for it (1.0.16's `cleanup_defaults`:
    /// the ticks bound to this report first, then the user's own ticks that still apply, then
    /// the remembered ticks when the tab has just opened).
    pub fn take(&mut self, o: Own) {
        let goal_ticks = self.goal_amber.as_ref().map(|_| self.cleanup.ticked().clone());
        self.forget_rows();
        let r = &o.report;
        let gen = r.tree;
        // 1.0.16's `cleanup_context_sync`: a tick whose finding changed (its action, its risk,
        // its cleaner's definition) or went goes, a privacy part's too
        self.cleanup.bind(Some(SelectionContext::new(&o.tree, r.findings.clone(), r.privacy.clone(), r.catalogue.clone())));
        if self.cleanup.ticked_for() != Some(gen) {
            // ticks the user chose stay, for findings that are still there and can be ticked
            if !self.cleanup.auto() && self.cleanup.ticked_for().is_some() {
                let kept = r.findings.iter().zip(&o.eligibility)
                    .filter(|(_, e)| e.why_not.is_none()).map(|(f, _)| key(&f.path))
                    .filter(|k| self.cleanup.ticked().contains(k)).collect();
                self.cleanup.keep_ticks(kept, gen);
            } else {
                self.cleanup.no_ticks(gen);
            }
        }
        self.rows = cleaner_layout(r);
        if let Some(Sel::Privacy(k)) = &self.sel {
            if !r.privacy.iter().any(|f| key(&f.path) == *k) {
                self.sel = None;
            }
        }
        self.own = Some(o);
        self.restore_ticks();
        if goal_ticks.as_ref().is_some_and(|old| old != self.cleanup.ticked()) {
            self.goal_amber = None;
        }
        // what each "up to" item of the read would free, counted on the disk as it arrives
        // (WinUI's `cleanup_measure_report` on a read)
        if self.counts_live() {
            let world = self.world();
            if let Some(o) = self.own.as_ref() {
                let a = Active { tree: &o.tree, volumes: &o.volumes, report: &o.report, began: o.began, privacy_on: self.privacy_on, bin_on: self.recycle_on };
                clean_flow::measure_report(&mut self.cleanup, &a, &self.memory, &*world);
            }
        }
    }

    /// The tab opened: its remembered ticks are put back once a report is there, never while a
    /// clean-up runs (its plan is fixed and the ticks it leaves are its result's): then once it
    /// has ended.
    fn restore_ticks(&mut self) {
        if !self.restore_pending || self.cleanup.running().is_some() {
            return;
        }
        let Some(r) = self.own.as_ref().map(|o| &o.report) else { return };
        self.restore_pending = false;
        // Settings > Cleaning, "Open Cleaners with my usual ticks": off puts none back
        if !self.usual_ticks {
            return;
        }
        let keys = rows::remembered_keys_in(r, &self.rows, &self.memory, |i| self.auto_takes(r, i));
        self.cleanup.tick_remembered(keys);
    }

    /// The user changed a tick: the parts ticked whole are remembered, as 1.0.16 does.
    fn remember_ticks(&mut self) {
        let Some(r) = self.own.as_ref().map(|o| &o.report) else { return };
        if !self.memory_loaded {
            return;
        }
        if let Some((now, definitions)) = rows::ticks_to_remember_in(r, &self.rows, self.cleanup.ticked(), &self.memory, |i| self.tickable(i)) {
            self.memory.cleaner_ticks = now;
            self.memory.cleaner_tick_definitions = definitions;
            self.save_memory();
        }
    }

    /// Writes the memory, merged with what is on disk, on a worker: never in a run that may
    /// not write it, and never one that was not read first. Asked again while a save is going,
    /// the latest memory goes when that one is done.
    fn save_memory(&mut self) {
        if !self.memory_loaded {
            return;
        }
        self.mcp_memory_revision = self.mcp_memory_revision.wrapping_add(1);
        let Some(sink) = self.saves.sink.clone() else { return };
        let Some(base) = self.memory_base.clone() else { return };
        if self.saves.going.is_some() {
            self.saves.again = true;
            return;
        }
        let mine = self.memory.clone();
        let sent = mine.clone();
        let (tx, rx) = channel();
        let work = move || {
            let _ = tx.send(sink(&sent, &base).map(|_| ()));
            crate::views_body::wake();
        };
        if self.inline {
            work();
        } else {
            std::thread::spawn(work);
        }
        self.saves.going = Some((mine, rx));
    }

    /// A save's answer: the memory saved is the base the next one is merged with; a failure is
    /// said in the bar until a save goes through.
    fn poll_saves(&mut self) -> bool {
        let Some((_, rx)) = &self.saves.going else { return false };
        let got = match rx.try_recv() {
            Ok(got) => got,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("the save stopped before it was done".to_string()),
        };
        self.finish_save(got);
        true
    }

    fn finish_save(&mut self, got: Result<(), String>) {
        let Some((mut mine, _)) = self.saves.going.take() else { return };
        let previous_error = self.saves.error.take();
        match got {
            Ok(()) => {
                // A profile refresh can take another window's choices during this save.
                // Keep that baseline so the next save doesn't write them back as a local edit.
                if let Some(base) = &self.memory_base { copy_community_choices(&mut mine, base); }
                self.memory_base = Some(mine);
                self.saves.error = None;
            }
            Err(e) => self.saves.error = Some(e),
        }
        let summary_changed = previous_error.is_some() != self.saves.error.is_some();
        let details_changed = self.sel == Some(Sel::Status) && previous_error != self.saves.error;
        if summary_changed || details_changed {
            self.invalidate_hits();
        }
        if std::mem::take(&mut self.saves.again) {
            self.save_memory();
        }
        self.touch();
    }

    fn flush_saves(&mut self, limit: Duration) -> Result<(), String> {
        use std::sync::mpsc::RecvTimeoutError;
        let deadline = Instant::now() + limit;
        while let Some((_, rx)) = &self.saves.going {
            let got = match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(got) => got,
                Err(RecvTimeoutError::Disconnected) => Err("the save stopped before it was done".into()),
                Err(RecvTimeoutError::Timeout) => return Err(format!("Saving what the Advisor remembers took longer than {} seconds. The last changes may be unsaved.", limit.as_secs())),
            };
            self.finish_save(got);
        }
        self.saves.error.as_ref().map_or(Ok(()), |e| Err(format!("Couldn't save what the Advisor remembers: {e}")))
    }

    /// Why the memory couldn't be read, when it couldn't.
    pub fn memory_error(&self) -> Option<&str> {
        self.memory_error.as_deref()
    }

    /// The last save of the memory failed: why.
    pub fn save_error(&self) -> Option<&str> {
        self.saves.error.as_deref()
    }

    /// The programs running are looked at again when the last look is older than a few
    /// seconds (1.0.16's `cleaner_procs`), on a worker; the answer comes at a later poll.
    pub fn refresh_procs(&mut self, now: Instant) {
        if self.procs_rx.is_some() {
            return;
        }
        let Some(look) = self.procs_reader.clone() else { return };
        if self.procs.as_ref().is_some_and(|(t, _)| now.saturating_duration_since(*t) < PROCS_FRESH) {
            return;
        }
        let (tx, rx) = channel();
        let work = move || {
            let started = Instant::now();
            let _ = tx.send((started, look()));
            crate::views_body::wake();
        };
        if self.inline {
            work();
        } else {
            std::thread::spawn(work);
        }
        self.procs_rx = Some(rx);
    }

    fn poll_procs(&mut self) -> bool {
        let Some(rx) = &self.procs_rx else { return false };
        match rx.try_recv() {
            Ok(now) => {
                self.procs_rx = None;
                self.install_procs(now);
                self.touch();
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.procs_rx = None;
                false
            }
        }
    }

    /// The memory was read (an empty one is never written over the user's).
    pub fn memory_loaded(&self) -> bool {
        self.memory_loaded
    }

    pub(crate) fn mcp_memory_revision(&self) -> u64 {
        self.mcp_memory_revision
    }

    pub(crate) fn mcp_report_revision(&self) -> u64 {
        // Settings such as Keep more days can revise the findings within this read.
        self.memory_rev
    }

    /// The memory as a worker read it for the Advisor, when it had not been read yet.
    pub fn take_memory(&mut self, m: Option<Result<Memory, String>>) {
        match m {
            Some(Ok(m)) if !self.memory_loaded => {
                self.memory_base = Some(m.clone());
                self.memory = m;
                self.memory_loaded = true;
                self.mcp_memory_revision = self.mcp_memory_revision.wrapping_add(1);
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

    /// The memory, read now on this thread when no read has read it yet (1.0.16's
    /// `memory_ready`, before Settings shows the Keep list or a Keep is made). True when it is
    /// read; a run that reads nothing of the user's has its own new one from the start.
    pub fn memory_ready(&mut self) -> bool {
        if !self.memory_loaded && self.policy.profile {
            let m = (self.load_memory)();
            self.take_memory(Some(m));
        }
        self.memory_loaded
    }

    /// A change to the Keep list (`before`: the memory as it was before it) saved at once, on
    /// this thread, merged with what is on disk (1.0.16's `save_keep_edit`): a clean-up or a
    /// Delete reads the Keep list from disk before each item, so once this returns true they
    /// find it. The memory then is what was written (another window's changes with it). A save
    /// going on is waited for first. False when it couldn't be saved: the memory is put back as
    /// it was, and the caller says nothing was changed. A picture's run writes nothing and keeps
    /// the change on screen only.
    pub fn save_keep_edit(&mut self, before: Memory) -> bool {
        if self.picture {
            return true;
        }
        let saved = (|| {
            if !self.memory_loaded {
                return Err("the memory wasn't read".to_string());
            }
            let sink = self.saves.sink.clone().ok_or("this run writes nothing")?;
            if self.saves.going.is_some() {
                // the change goes with this save, not again after it
                let again = std::mem::take(&mut self.saves.again);
                let waited = self.flush_saves(self.keep_wait);
                self.saves.again = again;
                if self.saves.going.is_some() {
                    return Err(waited.err().unwrap_or_else(|| "a save was still going".into()));
                }
            }
            let base = self.memory_base.clone().ok_or("the memory wasn't read")?;
            sink(&self.memory, &base)
        })();
        match saved {
            Ok(out) => {
                self.memory_base = Some(out.clone());
                self.memory = out;
                self.mcp_memory_revision = self.mcp_memory_revision.wrapping_add(1);
                self.saves.error = None;
                self.saves.again = false;
                self.memory_rev += 1;
                self.touch();
                true
            }
            Err(e) => {
                self.memory = before;
                self.saves.error = Some(e);
                // a change made before this one and queued behind the save waited for is still
                // owed: with no save going now to take it when it ends, it goes now
                if self.saves.going.is_none() && std::mem::take(&mut self.saves.again) {
                    self.save_memory();
                }
                self.touch();
                false
            }
        }
    }

    /// Settings' Keep list, Add of the typed path: (what to say, whether it was kept).
    pub fn keep_add(&mut self, typed: &str) -> (String, bool) {
        if !self.memory_ready() {
            return (sprawl_shell::remembered::KEEP_ADD_UNSAVED.into(), false);
        }
        let before = self.memory.clone();
        match sprawl_shell::remembered::keep_typed(&mut self.memory, typed) {
            Ok(path) if self.save_keep_edit(before) => (sprawl_shell::remembered::keep_added(&path), true),
            Ok(_) => (sprawl_shell::remembered::KEEP_ADD_UNSAVED.into(), false),
            Err(e) => (e, false),
        }
    }

    /// Settings' Keep list, Remove of `path` as its row showed it: (what to say, whether the
    /// Keep is gone: not when the save failed, nor when another window's Keep of it was merged in).
    pub fn keep_remove(&mut self, path: &std::path::Path) -> (String, bool) {
        if !self.memory_ready() {
            return (sprawl_shell::remembered::KEEP_REMOVE_UNSAVED.into(), false);
        }
        let before = self.memory.clone();
        sprawl_shell::remembered::unkeep(&mut self.memory, path);
        if !self.save_keep_edit(before) {
            return (sprawl_shell::remembered::KEEP_REMOVE_UNSAVED.into(), false);
        }
        let k = key(path);
        let gone = !self.memory.kept_paths().iter().any(|p| key(p) == k);
        (sprawl_shell::remembered::unkept(&self.memory, path), gone)
    }

    // ---- the clean-up flow ---------------------------------------------------------------

    /// This page's read as the flow takes it.
    pub fn active(&self) -> Option<Active<'_>> {
        self.own.as_ref().map(|o| Active { tree: &o.tree, volumes: &o.volumes, report: &o.report, began: o.began, privacy_on: self.privacy_on, bin_on: self.recycle_on })
    }

    /// Why the ticks are frozen now: a clean-up runs, or another file operation (the Advisor's
    /// uncompress); None when they aren't.
    pub fn frozen(&self) -> Option<&'static str> {
        if self.cleanup.running().is_some() {
            Some(crate::advisor_page::WHY_RUNNING)
        } else if self.flow.file_op {
            Some(crate::advisor_page::WHY_FILE_OP)
        } else {
            None
        }
    }

    /// This page's review is open over it.
    pub fn sheet_open(&self) -> bool {
        self.cleanup.is_reviewing() && self.flow.origin == Some(Origin::Cleaners) && self.cleanup.running().is_none()
    }

    /// The flow's [`World`](clean_flow::World) for this run: the app's own, sealed when the run
    /// may write nothing of the user's (a test's own in its place).
    pub(crate) fn world(&self) -> std::rc::Rc<dyn clean_flow::World> {
        #[cfg(test)]
        if let Some(w) = &self.test_world {
            return w.clone();
        }
        std::rc::Rc::new(clean_flow::Live { sealed: !self.policy.persist })
    }

    /// This run counts what the "up to" items would free on the disk: never a picture's or a
    /// sealed one, which read nothing live (as the Advisor's).
    pub(crate) fn counts_live(&self) -> bool {
        !self.picture && self.policy.persist && !clean_flow::process_sealed()
    }

    /// The ticks bound to this page's read (1.0.16's `cleanup_context_sync`, done on each draw):
    /// bound to it from the Advisor's report, its "up to" items are counted again for it.
    fn sync_flow(&mut self) {
        let world = self.world();
        let count = self.counts_live();
        if let Some(o) = self.own.as_ref() {
            let a = Active { tree: &o.tree, volumes: &o.volumes, report: &o.report, began: o.began, privacy_on: self.privacy_on, bin_on: self.recycle_on };
            if clean_flow::sync_counting(&mut self.cleanup, &a, &self.memory, &*world, count) {
                self.preview = None;
            }
        }
    }

    /// Review: the shared review sheet, over this page's read (1.0.16's AdvClean).
    fn review(&mut self) {
        if self.rules_need_read() {
            self.note = Some(clean_flow::OWED.into());
            if self.reading.is_none() { self.start_read(); }
            return;
        }
        let Some(o) = self.own.as_ref() else { return };
        let a = Active { tree: &o.tree, volumes: &o.volumes, report: &o.report, began: o.began, privacy_on: self.privacy_on, bin_on: self.recycle_on };
        clean_flow::sync(&mut self.cleanup, Some(&a));
        let world = self.world();
        let count = self.counts_live();
        match clean_flow::open_review(&mut self.cleanup, &a, &self.memory, &mut self.procs, &*world, count) {
            clean_flow::Opened::Review => {
                let root = o.tree.root_path.clone();
                let shown = clean_flow::privacy_shown(&self.cleanup, &a, &self.memory, &*world);
                self.flow.opened(Origin::Cleaners, &root, shown);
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

    /// A press on the review sheet, the run's bar or the result, on this tab: busy while this
    /// tab's frame says a scan runs, or another file operation does.
    pub fn flow_act(&mut self, h: FlowHit) {
        self.flow_act_busy(h, self.scanning);
    }

    /// [`flow_act`](Self::flow_act) with the window's busy state given: a result's Put back or
    /// Check again pressed on the Advisor comes here while this tab is hidden, its own
    /// `scanning` as last drawn (the Advisor's frame is the window's now).
    pub fn flow_act_busy(&mut self, h: FlowHit, busy: bool) {
        let mut changed = false;
        // the red button acts on this page's own review only (the Advisor's is over its report)
        if h == FlowHit::Run && self.flow.origin != Some(Origin::Cleaners) {
            self.flow.said = clean_flow::Refusal::Context.words();
            return;
        }
        let world = self.world();
        let a = self.own.as_ref().map(|o| Active { tree: &o.tree, volumes: &o.volumes, report: &o.report, began: o.began, privacy_on: self.privacy_on, bin_on: self.recycle_on });
        let hold = clean_flow::Hold { memory: &mut self.memory, memory_error: self.memory_error.as_deref(), recycle_on: self.recycle_on, procs: &mut self.procs, busy: busy || self.flow.file_op, memory_changed: &mut changed };
        let mut out = clean_flow::act(&mut self.cleanup, &mut self.flow, h, a.as_ref(), hold, &*world);
        if out.save_memory {
            self.save_memory();
        }
        if out.started {
            self.preview = None;
            self.own_started.push((std::mem::take(&mut out.own), std::time::Instant::now()));
            crate::advisor_page::keep_awake_while_running();
        }
        if out.again && self.reading.is_none() && !self.picture {
            self.refresh_community_profile();
            self.start_read();
        }
    }

    /// Whether this run may put registry values back: the result's Put back's own test (not a
    /// picture's run, a timed run, nor a Sprawl that writes nothing).
    pub fn registry_writes(&self) -> bool {
        use clean_flow::World;
        !clean_flow::Live { sealed: !self.policy.persist }.read_only()
    }

    /// Settings' Put back of a registry backup, its question answered (1.0.16's
    /// `registry_put_back`), with `busy` what runs now: through the result's Put back's restore
    /// ([`FlowState::restore_with`], a test's stand-in in a test), the backup named by the
    /// question in Sprawl's own backup folder, bound to the part and the record it counted.
    /// When the restore ran, both tabs' reports read the registry counts again.
    pub fn settings_put_back(&mut self, offer: &sprawl_shell::reg_backups::Offer, busy: Option<&str>) -> sprawl_shell::reg_backups::Answer {
        use sprawl_shell::reg_backups::{self, Answer};
        if !self.registry_writes() {
            return Answer { said: reg_backups::WRITES_NOTHING.into(), restored: None };
        }
        if let Some(why) = busy {
            return Answer { said: why.into(), restored: None };
        }
        // a test never writes the registry: it gives its stand-in, or this stops it here
        #[cfg(test)]
        let restore = self.flow.restore_with.expect("a test gives Put back a stand-in restore");
        #[cfg(not(test))]
        let restore = self.flow.restore_with.unwrap_or(sprawl_advisor::regclean::restore);
        let answer = reg_backups::put_back(sprawl_advisor::regclean::backup_dir().as_deref(), offer, None, restore, reg_backups::LISTS_NAMED);
        if answer.restored.is_some() {
            self.flow.remake_advisor = true;
            self.flow.remake_cleaners = true;
        }
        answer
    }

    /// The clean-up's progress and its end (whichever page started it): the result kept, the
    /// memory saved, and, when it was this page's, its folders read again (1.0.16's
    /// `cleanup_poll` and `cleanup_finish`). True when something on screen changed.
    pub fn poll_flow(&mut self) -> bool {
        let world = self.world();
        let p = clean_flow::poll(&mut self.cleanup, &mut self.memory, &mut self.flow.keeps, &*world);
        if p.recount {
            // made here when the ticks are bound to this tab's read and this run counts (a
            // picture's or a sealed one reads nothing of the disk for its figures); else it is
            // left owed to the Advisor, which makes it for its report or, counting nothing
            // either, lets it go
            let made = match self.own.as_ref().filter(|_| self.counts_live()) {
                Some(o) => {
                    let a = Active { tree: &o.tree, volumes: &o.volumes, report: &o.report, began: o.began, privacy_on: self.privacy_on, bin_on: self.recycle_on };
                    clean_flow::recount(&mut self.cleanup, &a, &self.memory, &*world)
                }
                None => false,
            };
            self.flow.recount_owed = !made;
        }
        if let Some(e) = p.ended {
            let root = self.flow.root.clone();
            self.flow.ended(e, root.as_deref());
            self.save_memory();
            self.preview = None;
            if self.flow.origin == Some(Origin::Cleaners) && self.reading.is_none() && !self.picture {
                self.start_read();
            }
        }
        // a result dismissed (on either tab) lets the summary take its own height again
        if self.cleanup.running().is_none() && self.cleanup.done().is_none() {
            self.summary_held = None;
        }
        // what was said under a result goes with it (the window's bar still says it), never
        // kept for the next one
        if self.cleanup.done().is_none() {
            self.note_below = None;
        }
        // Put back wrote registry values back: this tab's read is made again (the summary's
        // height is held while the result shows, so its legend can't move the result)
        if std::mem::take(&mut self.flow.remake_cleaners) && !self.picture {
            self.read_again();
            return true;
        }
        let redraw = self.flow.poll_space(self.cleanup.is_reviewing(), self.cleanup.done().is_some()) || p.redraw;
        if redraw {
            self.touch();
        }
        redraw
    }

    /// Preview: what the ticks would remove, counted off the UI thread by the clean-up's own
    /// tests; nothing is deleted (1.0.16's `preview_start`).
    fn preview_start(&mut self) {
        let Some(o) = self.own.as_ref() else { return };
        let a = Active { tree: &o.tree, volumes: &o.volumes, report: &o.report, began: o.began, privacy_on: self.privacy_on, bin_on: self.recycle_on };
        let picked = clean_flow::ticked(&self.cleanup, &a);
        if picked.is_empty() {
            return;
        }
        let spare = clean_flow::spare(&a, &self.memory);
        // counted in the plan the ticks make, each where the run sends it, with the Keep list
        // the worker would load, as the run counts (WinUI's `preview_start` after PR 27)
        let world = self.world();
        match clean_flow::keeps_now(&self.memory, &*world) {
            Ok(keeps) => self.cleanup.set_keeps(&keeps),
            Err(_) => self.cleanup.keeps_unreadable(),
        }
        let sel = self.cleanup.selection(self.recycle_on);
        let work: Vec<(String, String, Option<sprawl_shell::cleanup_logic::CountJob>)> = picked.into_iter().map(|(_, f)| (f.title.clone(), key(&f.path), sel.job(&f))).collect();
        let (tx, rx) = channel();
        let job = move || {
            let items = work
                .into_iter()
                .map(|(title, key, job)| {
                    let (got, counted) = job.and_then(|j| j.preview(&spare, sprawl_shell::cleaners_logic::PREVIEW_FILES)).unzip();
                    sprawl_shell::cleaners_logic::PrevItem { title, key, got, counted }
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
            if let Some(c) = &it.counted {
                self.cleanup.note_counted(it.key.clone(), c.clone());
            }
        }
        let mut keys: Vec<String> = items.iter().map(|it| it.key.clone()).collect();
        keys.sort();
        self.preview = Some(sprawl_shell::cleaners_logic::PreviewRun::Done(items, keys));
        self.touch();
        true
    }

    /// Whether a Preview's numbers (`items`, made for the ticks `keys`) aren't what a run frees
    /// now: made for other ticks, or counted in another selection than the one now (a setting,
    /// the Recycle Bin setting, a Keep added since, a new report), as WinUI's Preview card
    /// tells it after PR 27.
    pub fn preview_stale(&self, items: &[sprawl_shell::cleaners_logic::PrevItem], keys: &[String]) -> bool {
        if self.preview_keys() != keys {
            return true;
        }
        let Some(r) = self.report() else { return true };
        let ticked = self.cleanup.ticked_findings(&r.findings, &r.counted);
        let sel = self.cleanup.selection(self.recycle_on);
        items.iter().any(|it| it.counted.as_ref().is_some_and(|c| !ticked.iter().any(|(_, f)| key(&f.path) == it.key && c.is_of(&sel, f))))
    }

    /// The keys of the ticked findings now, sorted (to tell a preview made for other ticks).
    pub fn preview_keys(&self) -> Vec<String> {
        let Some(r) = self.report() else { return Vec::new() };
        let mut now: Vec<String> = self.cleanup.ticked_findings(&r.findings, &r.counted).into_iter().map(|(_, f)| key(&f.path)).collect();
        now.sort();
        now
    }

    fn install_procs(&mut self, look: ProcessLook) {
        if self.procs.as_ref().is_some_and(|(at, _)| look.0 < *at) {
            return;
        }
        let previous = self.procs.as_ref().and_then(|(_, processes)| processes.as_ref());
        let current = look.1.as_ref();
        let rows_changed = previous != current && self.report().is_some_and(|report| {
            // Process warnings can move the part below them and change scrollbar geometry.
            let changed = |f: &Finding| rows::app_open(report, f, previous) != rows::app_open(report, f, current);
            let part_changed = |p: &PartRow| p.findings.first().is_some_and(|&i| changed(&report.findings[i]));
            let list_changed = match self.entry {
                Entry::All | Entry::Kind(_) => self.shown_rows().into_iter()
                    .map(|i| &self.rows[i]).filter(|c| self.open.contains(&c.id))
                    .flat_map(|c| &c.parts).any(part_changed),
                Entry::Browsers | Entry::Explorer => report.privacy_rows.iter()
                    .filter(|row| is_registry_row(report, row) == (self.entry == Entry::Explorer))
                    .flat_map(|row| row.parts()).any(|&i| changed(&report.privacy[i])),
                _ => false,
            };
            list_changed || match &self.sel {
                Some(Sel::Part(_)) => self.sel_row().is_some_and(|(_, p)| part_changed(p)),
                Some(Sel::Privacy(k)) => self.privacy_by_key(k).is_some_and(|i| changed(&report.privacy[i])),
                _ => false,
            }
        });
        self.procs = Some(look);
        if rows_changed {
            self.invalidate_hits();
        }
    }

    // ---- numbers -------------------------------------------------------------------------

    /// A part's size as it really is, and whether all of it was counted.
    pub fn part_true(&self, p: &PartRow) -> (u64, bool) {
        match self.report() {
            Some(r) => rows::part_true(r, p, |f| self.cleanup.review_size(f, self.recycle_on)),
            None => (0, true),
        }
    }

    /// What an application frees: its parts that aren't tips.
    pub fn app_bytes(&self, c: &ClRow) -> u64 {
        c.parts.iter().filter(|p| !p.info).map(|p| self.part_true(p).0).sum()
    }

    /// Whether what an application frees is an estimate (a part whose clean-up takes only some
    /// of its folder): its size is "up to".
    pub fn app_estimate(&self, c: &ClRow) -> bool {
        c.parts.iter().filter(|p| !p.info).any(|p| !self.part_true(p).1)
    }

    /// Everything the cleaners can free, and in how many applications (1.0.16's headline).
    pub fn total(&self) -> (u64, usize, bool) {
        let Some(r) = self.report() else { return (0, 0, false) };
        let bytes = self.rows.iter().map(|c| self.app_bytes(c)).sum();
        let apps = self.rows.iter().filter(|c| c.parts.iter().any(|p| p.bytes(r) > 0)).count();
        (bytes, apps, self.rows.iter().any(|c| self.app_estimate(c)))
    }

    /// The kinds with something listed: (index in `GROUPS`, applications, bytes, estimated).
    pub fn kinds(&self) -> Vec<(usize, usize, u64, bool)> {
        GROUPS
            .iter()
            .enumerate()
            .filter_map(|(g, name)| {
                let apps: Vec<&ClRow> = self.rows.iter().filter(|c| c.group == *name).collect();
                (!apps.is_empty()).then(|| (g, apps.len(), apps.iter().map(|c| self.app_bytes(c)).sum(), apps.iter().any(|c| self.app_estimate(c))))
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

    fn auto_takes(&self, r: &Report, i: usize) -> bool {
        let f = &r.findings[i];
        matches!(f.risk, Risk::Green | Risk::Amber) && self.own.as_ref().is_some_and(|o| o.eligibility[i].bulk(f))
    }

    pub fn usual_keys(&self) -> Vec<String> {
        self.report().map_or_else(Vec::new, |r| rows::usual_keys_in(r, &self.memory, self.cleanup.ticked(), |i| self.auto_takes(r, i)))
    }

    fn tickable(&self, i: usize) -> bool {
        self.own.as_ref().is_some_and(|o| o.eligibility[i].why_not.is_none())
    }

    /// The ticked findings as a run takes them (the bar, the review and the run agree): what is
    /// inside another is judged by the ticked items only, not by the report, so a ticked row in a
    /// parent the report gained since still counts here, as it runs.
    fn ticked_findings(&self, r: &Report) -> Vec<(usize, Finding)> {
        self.cleanup.ticked_findings_in(&r.findings, |i| self.own.as_ref().is_some_and(|o| o.eligibility[i].runs))
    }

    /// The findings an application's tick takes: its safe and amber space parts (privacy parts
    /// are ticked one by one), what can be ticked, never another account's.
    pub fn app_takes(&self, c: &ClRow) -> Vec<usize> {
        let Some(o) = &self.own else { return Vec::new() };
        c.parts.iter().filter(|p| app_tick_takes(p)).flat_map(|p| p.findings.iter().copied()).filter(|&i| {
            let f = &o.report.findings[i];
            f.risk <= Risk::Orange && o.eligibility[i].bulk(f)
        }).collect()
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
        let t: Vec<usize> = p.findings.iter().copied().filter(|&i| self.tickable(i)).collect();
        (!t.is_empty()).then(|| t.iter().all(|&i| self.is_ticked(i)))
    }

    /// Why a part with something in it can't be ticked.
    pub fn part_why_not(&self, p: &PartRow) -> Option<&'static str> {
        let o = self.own.as_ref()?;
        p.findings.first().and_then(|&i| o.eligibility[i].why_not).filter(|w| !w.is_empty())
    }

    /// A part's risk as its findings were checked (the safety checks raise a catalogue's risk:
    /// another account's, the user's own files), the catalogue's when nothing of it is here.
    pub fn part_risk(&self, p: &PartRow) -> Risk {
        let Some(r) = self.report() else { return p.risk };
        p.findings.iter().map(|&i| r.findings[i].risk).max().unwrap_or(p.risk)
    }

    /// The application of a finding's cleaner part when it is open.
    pub fn app_open(&self, f: &Finding) -> Option<(String, sprawl_advisor::cleaners::Closed)> {
        let r = self.report()?;
        let now = self.procs.as_ref().and_then(|(_, s)| s.as_ref());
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

    /// A part's line beside its title (1.0.16's wording), as pieces: its risk (the checked
    /// finding's), that its size waits for a scan, and its application open. The warnings (the
    /// application open, a ticked part's cost) are the pieces kept when the line is cut.
    pub fn part_pieces(&self, c: &ClRow, p: &PartRow) -> Vec<Piece> {
        let risk = self.part_risk(p);
        // a part with a real cost says so while it is ticked (1.0.16's "Ticked: ...")
        let cost = self.part_state(p) == Some(true) && !p.cost.is_empty() && risk >= Risk::Amber;
        let label = if p.info {
            "Tip".to_string()
        } else {
            match p.class {
                Class::Privacy => "Privacy".to_string(),
                Class::Space => sprawl_shell::advisor_findings::risk_label(risk).to_string(),
            }
        };
        let mut out = if cost {
            vec![Piece::new(format!("Ticked: {}", p.cost), true, Tone::Warn)]
        } else {
            vec![Piece::new(label, false, Tone::Quiet)]
        };
        if self.part_left_out(c, p) {
            out.push(Piece::new(format!("not in the quick read: size shown after a scan of {}", sprawl_shell::cleaners_logic::sys_drive()), false, Tone::Quiet));
        }
        let r = self.report();
        let open = r.and_then(|r| p.findings.first().and_then(|&i| self.app_open(&r.findings[i])));
        match &open {
            Some((app, sprawl_advisor::cleaners::Closed::Must)) => out.push(Piece::new(format!("{app} is open: close it first"), true, Tone::Warn)),
            Some((app, sprawl_advisor::cleaners::Closed::Warn)) => out.push(Piece::new(format!("{app} is open"), true, Tone::Warn)),
            // what its risk says of it: a safe part comes back by itself
            _ if !p.info && p.class == Class::Space && risk == Risk::Green && !p.findings.is_empty() => out.push(Piece::new("comes back by itself", false, Tone::Quiet)),
            _ => {}
        }
        out
    }

    /// A part's line, whole.
    #[cfg(test)]
    pub fn part_sub(&self, c: &ClRow, p: &PartRow) -> String {
        joined(&self.part_pieces(c, p))
    }

    /// A privacy part's line (1.0.16's: not the space labels, what it is and whether it can go
    /// now).
    pub fn privacy_pieces(&self, f: &Finding) -> Vec<Piece> {
        let mut out = vec![Piece::new("Privacy", false, Tone::Quiet)];
        if let Some((app, _)) = self.app_open(f) {
            out.push(Piece::new(format!("close {app} first"), true, Tone::Warn));
        }
        out
    }

    /// The details' tags for a part: its risk (the checked finding's), a tip or privacy, that
    /// it comes back, its application open.
    pub fn part_tags(&self, p: &PartRow) -> Vec<(String, TagTone)> {
        let risk = self.part_risk(p);
        let mut out = Vec::new();
        if p.info {
            out.push(("Tip".to_string(), TagTone::Muted));
        } else if p.class == Class::Privacy {
            out.push(("Privacy".to_string(), TagTone::Link));
        } else {
            out.push((sprawl_shell::advisor_findings::risk_label(risk).to_string(), TagTone::Risk(risk)));
            // what its risk says of it: safe parts come back by themselves
            if risk == Risk::Green {
                out.push((COMES_BACK_TAG.to_string(), TagTone::Muted));
            }
        }
        let r = self.report();
        if let Some((app, _)) = r.and_then(|r| p.findings.first().and_then(|&i| self.app_open(&r.findings[i]))) {
            out.push((format!("{app} is open"), TagTone::Alert));
        }
        out
    }

    /// The details' tags for a privacy part: privacy wording, never a space label.
    pub fn privacy_tags(&self, f: &Finding) -> Vec<(String, TagTone)> {
        let mut out = vec![("Privacy".to_string(), TagTone::Link)];
        if let Some((app, _)) = self.app_open(f) {
            out.push((format!("{app} is open"), TagTone::Alert));
        }
        out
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
        n += self.ticked_findings(r).iter().filter(|(i, _)| !seen.contains(i)).count();
        let privacy = if self.privacy_on { self.cleanup.ticked_privacy(&r.privacy).len() } else { 0 };
        n + privacy
    }

    /// What is ticked, in the bar's short phrase (the mockup's "deleted for good · comes back
    /// by itself"): what a clean-up does to them, in the review's groups (`Fate`), then what
    /// their risk says (1.0.16's words), then the privacy parts'. What costs something (amber,
    /// orange, privacy) is a warning, never cut to fit.
    pub fn ticked_pieces(&self) -> Vec<Piece> {
        use sprawl_shell::cleanup_logic::Fate;
        let Some(r) = self.report() else { return Vec::new() };
        let picked = self.ticked_findings(r);
        let mut out = Vec::new();
        let mut fates: Vec<Fate> = picked.iter().map(|(_, f)| sprawl_shell::cleanup_logic::outcome(f, self.recycle_on)).collect();
        fates.sort_by_key(|f| *f as u8);
        fates.dedup();
        for fate in fates {
            out.push(Piece::new(
                match fate {
                    Fate::Gone => "deleted for good",
                    Fate::Bin => "to the Recycle Bin",
                    Fate::Tool => "cleaned by its own program",
                    Fate::Link => "copies made links",
                    Fate::Compress => "compressed in place",
                    Fate::Shrink => "shrunk in place",
                },
                false,
                Tone::Quiet,
            ));
        }
        let mut risks: Vec<Risk> = picked.iter().filter(|(_, f)| sprawl_shell::cleanup_logic::counts_as_space(f)).map(|(_, f)| f.risk).collect();
        risks.sort();
        risks.dedup();
        for risk in risks {
            out.push(match risk {
                Risk::Green => Piece::new("comes back by itself", false, Tone::Quiet),
                // what a goal ticked of it, named
                Risk::Amber => Piece::new(self.goal_amber.clone().unwrap_or_else(|| AMBER_WARNING.into()), true, Tone::Warn),
                Risk::Orange => Piece::new("your own files", true, Tone::Warn),
                Risk::Red => Piece::new("never", true, Tone::Warn),
            });
        }
        if self.privacy_on && !self.cleanup.ticked_privacy(&r.privacy).is_empty() {
            out.push(Piece::new("privacy items are deleted without the Recycle Bin", true, Tone::Warn));
        }
        out
    }

    /// The short phrase, whole.
    #[cfg(test)]
    pub fn ticked_phrase(&self) -> String {
        joined(&self.ticked_pieces())
    }

    /// The shared bar's line under the count, as pieces in order: a memory that couldn't be
    /// read or saved, then what is ticked (its warnings kept), or a press's note after the
    /// warnings of what is ticked (a note yields to them), or with nothing ticked the way to
    /// tick and the promise.
    pub fn bar_pieces(&self) -> Vec<Piece> {
        let mut out = Vec::new();
        if self.memory_error.is_some() {
            out.push(Piece::new(MEMORY_READ_SUMMARY, true, Tone::Warn));
        }
        if self.save_error().is_some() {
            out.push(Piece::new(MEMORY_SAVE_SUMMARY, true, Tone::Warn));
        }
        let ticked = self.ticked_pieces();
        let note = match (&self.note, &self.window_note) {
            (Some(n), _) => Some(Piece::new(n.clone(), self.note_required, Tone::Note)),
            (None, Some(n)) => Some(Piece::new(n.clone(), false, Tone::Said)),
            _ => None,
        };
        match note {
            Some(note) => {
                out.extend(ticked.into_iter().filter(|p| p.keep));
                if self.note_first {
                    out.insert(0, note);
                } else {
                    out.push(note);
                }
            }
            None if !ticked.is_empty() => out.extend(ticked),
            None => {
                out.push(Piece::new(TICK_WHAT, false, Tone::Quiet));
                out.push(Piece::new(NOTHING_GOES, true, Tone::Quiet));
            }
        }
        out
    }

    /// Part `p` looks only in folders the quick read left out (the component store,
    /// Windows.old): its size is known after a scan of the drive.
    pub fn part_left_out(&self, c: &ClRow, p: &PartRow) -> bool {
        if !p.findings.is_empty() {
            return false;
        }
        let Some(r) = self.report() else { return false };
        let out = self.roots.as_ref().map(|r| r.1.as_slice()).unwrap_or_default();
        let Some(d) = c.def.map(|k| &r.catalogue[k]) else { return false };
        d.parts.iter().find(|x| x.rule == p.key).is_some_and(|x| !x.paths.is_empty() && x.paths.iter().all(|path| sprawl_advisor::cleaners::left_out(path, out)))
    }

    /// Whether the user turned community cleaner `c` on (for its definition as it is now).
    pub fn community_on(&self, c: &ClRow) -> bool {
        let Some(r) = self.report() else { return false };
        let Some(d) = c.def.map(|k| &r.catalogue[k]) else { return false };
        self.community_uses(d)
    }

    pub fn community_uses(&self, def: &sprawl_advisor::cleaners::CleanerDef) -> bool {
        self.memory.community_on.get(&def.id).is_some_and(|f| *f == community::fingerprint(&def.text))
    }

    pub fn community_enabled(&self) -> bool {
        self.community_prefs.enabled(self.memory.community_off)
    }

    pub fn community_fetch_blocked(&self) -> Option<&'static str> {
        if !self.policy.profile || !self.policy.persist || self.picture {
            Some(downloads::UNAVAILABLE)
        } else if self.community_prefs.offline || sprawl_advisor::offline() {
            Some(downloads::OFFLINE)
        } else if !self.memory_loaded && self.community_prefs.choice.is_none() {
            Some(downloads::MEMORY)
        } else if !self.community_enabled() {
            Some(downloads::OFF)
        } else if self.downloads.running() {
            Some(downloads::FETCHING)
        } else {
            None
        }
    }

    pub fn community_visit(&mut self) {
        if self.downloads.refresh_due() {
            self.refresh_community_profile();
        }
        if self.downloads.ready_for_auto() {
            self.community_fetch(true);
        }
    }

    fn refresh_community_profile(&mut self) {
        let changes = self.downloads.refresh_disk();
        if changes.packs { self.community_packs_changed(); }
        if changes.status { self.community_error = None; }
        let Some((prefs, memory)) = self.downloads.profile_changes() else { return };
        let before = self.community_enabled();
        let choices_changed = if self.memory_loaded {
            memory.ok().is_some_and(|saved| {
                let different = self.memory.community_off != saved.community_off
                    || self.memory.community_packs_off != saved.community_packs_off
                    || self.memory.community_on != saved.community_on;
                if different {
                    copy_community_choices(&mut self.memory, &saved);
                    if let Some(base) = &mut self.memory_base { copy_community_choices(base, &saved); }
                }
                different
            })
        } else {
            self.take_memory(Some(memory));
            false
        };
        self.community_prefs = prefs;
        if prefs.offline || !self.community_enabled() { self.downloads.cancel(); }
        if choices_changed || before != self.community_enabled() { self.community_changed(); }
    }

    fn community_fetch(&mut self, automatic: bool) {
        self.refresh_community_profile();
        if let Some(why) = self.community_fetch_blocked() {
            if !automatic {
                self.note = Some(why.into());
            }
            return;
        }
        if self.downloads.start(automatic, self.community_prefs.days) {
            self.community_error = None;
            self.touch();
        }
    }

    pub fn community_poll(&mut self) -> bool {
        let Some((changed, error)) = self.downloads.poll() else { return false };
        if changed { self.community_packs_changed(); }
        self.community_error = error;
        self.invalidate_hits();
        self.touch();
        true
    }

    pub fn community_status(&mut self) -> Option<String> {
        if !self.policy.profile { return None; }
        let status = if self.downloads.running() {
            downloads::FETCHING.into()
        } else {
            let mut summary = downloads::status_line(self.downloads.status());
            if let Some(error) = &self.community_error {
                summary.push(' ');
                summary.push_str(error);
            }
            summary
        };
        Some(status)
    }

    fn community_packs_changed(&mut self) {
        self.community_defs = None;
        self.community_loading = None;
        self.community_definition = None;
        if self.community_enabled() { self.community_changed(); }
    }

    fn community_catalogue(&mut self) {
        if self.community_defs.is_some() || !self.community_enabled() || self.entry != Entry::Community { return; }
        if let Some(loading) = &self.community_loading {
            match loading.answer.try_recv() {
                Ok(defs) => { self.community_defs = Some(defs); self.community_loading = None; }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.community_error = Some("Couldn’t read the community catalogue.".into());
                    self.community_defs = Some(Vec::new());
                    self.community_loading = None;
                }
            }
        } else if let Some(read) = self.downloads.catalogue_job() {
            let (tx, rx) = channel();
            let _worker = std::thread::spawn(move || {
                let _ = tx.send(read());
                crate::views_body::wake();
            });
            self.community_loading = Some(CatalogueRead { answer: rx, #[cfg(test)] worker: Some(_worker) });
        }
    }

    pub fn community_pack_enabled(&self, id: &str) -> bool {
        !self.memory.community_packs_off.iter().any(|pack| pack.owns(id))
    }

    fn community_changed(&mut self) {
        self.report_refresh = true;
        self.flow.remake_advisor = true;
        self.refresh_report();
    }

    fn refresh_report(&mut self) {
        if !self.report_refresh || self.frozen().is_some() { return; }
        self.report_refresh = false;
        let had_read = self.own.take().is_some() || self.reading.is_some();
        self.rows.clear();
        self.preview = None;
        self.invalidate_hits();
        if self.sheet_open() {
            self.cleanup.bind(None);
        }
        if (had_read || self.visible) && !self.picture {
            self.read_again();
        }
    }

    fn community_edit(&mut self, edit: impl FnOnce(&mut Memory)) {
        if !self.policy.persist || !self.community_enabled() || !self.memory_ready() {
            self.note = Some("Community cleaner preferences are unavailable here.".into());
            return;
        }
        let before = self.memory.clone();
        edit(&mut self.memory);
        if self.save_keep_edit(before) {
            self.community_changed();
        } else {
            self.note = Some("Couldn’t save the community cleaner preference.".into());
        }
    }

    /// The part's "keep the last N days".
    pub fn part_days(&self, p: &PartRow) -> u32 {
        rows::part_days(p, &self.memory.part_days)
    }

    /// The status line under the total, and what its Details hold.
    pub fn status(&self) -> (String, Vec<(&'static str, String)>) {
        let (line, mut details) = self.own.as_ref().map_or_else(|| (String::new(), Vec::new()), |o| {
            let when = minutes_ago(o.began);
            let out = self.roots.as_ref().map(|r| r.1.as_slice()).unwrap_or_default();
            let drive = if self.policy.profile { sprawl_shell::cleaners_logic::sys_drive() } else { "C:".into() };
            status_parts(&when, o.roots, false, &o.unread, out, &drive)
        });
        if let Some(error) = &self.memory_error {
            details.insert(0, ("Advisor memory", error.clone()));
        }
        if let Some(error) = self.save_error() {
            details.insert(0, ("Saving Advisor memory", error.to_string()));
        }
        (line, details)
    }

    /// A text with paths in it as a picture shows it: the fixture's folder that stands for the
    /// system drive is written as `C:`, so no path of the machine the picture was made on is in
    /// it. Elsewhere the text as it is.
    pub fn shown_text(&self, text: &str) -> String {
        match &self.fixture {
            Some(fx) => {
                let fx = fx.to_string_lossy();
                let fx = fx.trim_end_matches('\\');
                if fx.is_empty() {
                    return text.to_string();
                }
                // as written, whatever its case
                let needle: String = fx.chars().flat_map(char::to_lowercase).collect();
                let mut lower = String::new();
                let mut offsets = Vec::new();
                for (original, ch) in text.char_indices() {
                    offsets.push((lower.len(), original));
                    lower.extend(ch.to_lowercase());
                }
                offsets.push((lower.len(), text.len()));
                let original = |folded| offsets.binary_search_by_key(&folded, |&(start, _)| start).ok().map(|i| offsets[i].1);
                let mut out = String::with_capacity(text.len());
                let mut at = 0;
                for (i, _) in lower.match_indices(&needle) {
                    if let (Some(start), Some(end)) = (original(i), original(i + needle.len())) {
                        out.push_str(&text[at..start]);
                        out.push_str("C:");
                        at = end;
                    }
                }
                out.push_str(&text[at..]);
                out
            }
            None => text.to_string(),
        }
    }

    /// What a clean-up of the ticks would do to them, in the review's own first line (1.0.16's
    /// `lead_line`): deleted for good, to the Recycle Bin, changed in place.
    #[allow(dead_code)] // the review's own words, for the review sheet of the Advisor step
    pub fn ticked_fates(&self) -> String {
        let Some(r) = self.report() else { return String::new() };
        let picked = self.ticked_findings(r);
        let privacy = if self.privacy_on { self.cleanup.ticked_privacy(&r.privacy).len() } else { 0 };
        let outcomes: Vec<sprawl_shell::cleanup_logic::Fate> = picked.iter().map(|(_, f)| sprawl_shell::cleanup_logic::outcome(f, self.recycle_on)).collect();
        sprawl_shell::cleanup_logic::lead_line(&outcomes, privacy)
    }

    /// The ticked findings, the ticked privacy parts, what they free, whether that is "up to",
    /// and what they take on disk now.
    pub fn ticked_sum(&self) -> (usize, usize, u64, bool, u64) {
        let Some(r) = self.report() else { return (0, 0, 0, false, 0) };
        let picked = self.ticked_findings(r);
        let privacy = if self.privacy_on { self.cleanup.ticked_privacy(&r.privacy).len() } else { 0 };
        let bytes = picked.iter().map(|(_, f)| self.cleanup.review_size(f, self.recycle_on).0).sum();
        let up_to = picked.iter().any(|(_, f)| self.cleanup.review_size(f, self.recycle_on).1);
        let on_disk = picked.iter().map(|(_, f)| f.bytes).sum();
        (picked.len(), privacy, bytes, up_to, on_disk)
    }

    /// The keys of the ticked findings (for the tests' exact sets).
    #[cfg(test)]
    pub fn ticked_keys(&self) -> std::collections::BTreeSet<String> {
        self.cleanup.ticked().iter().cloned().collect()
    }

    /// What "Tick the safe ones" ticks, what that frees, and whether that is "up to".
    pub fn safe(&self) -> (HashSet<String>, u64, bool) {
        let Some(o) = &self.own else { return (HashSet::new(), 0, false) };
        let mut keys = HashSet::new();
        let mut bytes = 0;
        let mut up_to = false;
        for (f, _) in o.report.findings.iter().zip(&o.eligibility).filter(|(f, e)| e.bulk(f) && safe_tick_candidate(f)) {
            let (size, estimate) = self.cleanup.review_size(f, self.recycle_on);
            bytes += size;
            up_to |= estimate;
            keys.insert(key(&f.path));
        }
        (keys, bytes, up_to)
    }

    /// The privacy rows of browsers (not Explorer's), and the Explorer lists' parts.
    pub fn privacy_counts(&self) -> (usize, usize) {
        let Some(r) = self.report() else { return (0, 0) };
        let browsers = r.privacy_rows.iter().filter(|row| !is_registry_row(r, row)).count();
        let lists = r.privacy_rows.iter().filter(|row| is_registry_row(r, row)).map(|row| row.parts().len()).sum();
        (browsers, lists)
    }

    /// The privacy part at path key `k`: its index in the report's privacy parts.
    pub fn privacy_by_key(&self, k: &str) -> Option<usize> {
        self.report()?.privacy.iter().position(|f| key(&f.path) == k)
    }

    /// What was worked out with the read on show (empty before one).
    pub fn derived(&self) -> &Derived {
        static NONE: std::sync::OnceLock<Derived> = std::sync::OnceLock::new();
        self.own.as_ref().map_or_else(|| NONE.get_or_init(Derived::default), |o| &o.derived)
    }

    /// Folders of programs no cleaner knows (1.0.16's Unknown applications card), as worked
    /// out with the read.
    pub fn unclaimed(&self) -> &[(PathBuf, u64)] {
        &self.derived().unclaimed
    }

    /// The built-in cleaners in the catalogue (privacy ones only while they are on).
    pub fn builtin(&self) -> Vec<&sprawl_advisor::cleaners::CleanerDef> {
        let Some(r) = self.report() else { return Vec::new() };
        r.catalogue.iter().filter(|d| d.builtin && !sprawl_advisor::rules::reserved_id(&d.id)).collect()
    }

    pub fn community_rail_status(&self) -> (String, &'static str) {
        if !self.community_enabled() { return (String::new(), "Off"); }
        let Some(defs) = &self.community_defs else { return (String::new(), ""); };
        (defs.iter().filter(|def| self.community_pack_enabled(&def.id)).count().to_string(), "listed")
    }

    // ---- what a press does ---------------------------------------------------------------

    /// What shows around a clean-up result's rows: above them (a press's note, what the flow
    /// said) and in the box under them; None with no result showing.
    fn around_result(&self) -> Option<(Option<String>, Option<String>)> {
        self.cleanup.done().map(|_| (crate::flow_draw::said_with(self.note.as_deref(), self.flow.said.as_deref()), self.note_below.clone()))
    }

    /// A press taken (its release on the same thing): what it does. True when the page changed.
    /// One that changed what shows above a result's rows moved them under the pointer, and so
    /// may one that took the box under them away (the pane scrolled to its end): the rest of its
    /// click sequence is swallowed (`flow.rows_moved`, follow-up 2 to PR 24).
    pub fn act(&mut self, hit: &Hit) -> bool {
        let above = self.around_result();
        // picking a part or a privacy row brings its details back
        if matches!(hit, Hit::Part(..) | Hit::Privacy(_)) {
            self.ask = false;
        }
        let changed = self.act_now(hit);
        let now = self.around_result();
        if above.is_some() && now.is_some() && above != now {
            self.flow.rows_moved = true;
        }
        changed
    }

    fn act_now(&mut self, hit: &Hit) -> bool {
        self.invalidate_hits();
        // a note shows above the result's rows: Put back keeps it, so nothing moves under the
        // pointer (round 10)
        if !matches!(hit, Hit::Flow(FlowHit::RegBack(_))) {
            self.note = None;
            self.note_required = true;
            self.note_first = false;
            self.note_below = None;
        }
        // while a clean-up runs the plan is fixed: nothing changes the ticks, the remembered
        // choices or the read
        let changes = matches!(hit, Hit::AppTick(_) | Hit::PartTick(_) | Hit::PrivacyTick(_) | Hit::Usual | Hit::TickSafe | Hit::Untick | Hit::GoalTick | Hit::Goal | Hit::Check | Hit::KeepMore | Hit::Review | Hit::Preview | Hit::CommunityPack(_) | Hit::CommunityUse(_));
        if let Some(why) = self.frozen().filter(|_| changes) {
            self.note = Some(why.into());
            self.touch();
            return true;
        }
        let goal_ticks = if matches!(hit, Hit::AppTick(_) | Hit::PartTick(_) | Hit::Usual | Hit::TickSafe | Hit::Untick) && self.goal_amber.is_some() {
            Some(self.cleanup.ticked().clone())
        } else {
            None
        };
        match hit.clone() {
            Hit::FetchCommunity => self.community_fetch(false),
            Hit::CommunityPack(pack) => self.community_edit(|memory| {
                if memory.community_packs_off.contains(&pack) {
                    memory.community_packs_off.retain(|&p| p != pack);
                } else {
                    memory.community_packs_off.push(pack);
                }
            }),
            Hit::CommunityDefinition(id) => {
                self.community_definition = (self.community_definition.as_ref() != Some(&id)).then_some(id);
            }
            Hit::CommunityUse(id) => {
                self.refresh_community_profile();
                if self.community_definition.as_ref() != Some(&id) || !self.community_pack_enabled(&id) { return false; }
                let Some(def) = self.community_defs.as_ref().and_then(|defs| defs.iter().find(|def| def.id == id)) else { return false };
                let hash = community::fingerprint(&def.text);
                self.community_edit(|memory| {
                    if memory.community_on.get(&id) == Some(&hash) {
                        memory.community_on.remove(&id);
                    } else {
                        memory.community_on.insert(id, hash);
                    }
                });
            }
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
                if e != Entry::Proposed && self.rules_need_read() && self.frozen().is_none() {
                    self.start_read();
                }
            }
            Hit::Check => {
                if self.reading.is_some() {
                    self.note = Some(WHY_BUSY.into());
                } else {
                    self.start_read();
                }
            }
            Hit::Why(why) => self.note = Some(why),
            Hit::StatusDetails => self.pick(Sel::Status),
            Hit::App(id) => {
                if !self.rows.iter().any(|c| c.id == id) {
                    return false;
                }
                if !self.open.remove(&id) {
                    self.open.insert(id);
                }
            }
            Hit::AppTick(id) => {
                if !self.tick_app(&id) {
                    return false;
                }
            }
            Hit::Part(k) => {
                if self.part_by_key(&k).is_none() {
                    return false;
                }
                self.pick(Sel::Part(k));
            }
            Hit::PartTick(k) => {
                if !self.tick_part(&k) {
                    return false;
                }
            }
            Hit::Privacy(k) => {
                if self.privacy_by_key(&k).is_none() {
                    return false;
                }
                self.pick(Sel::Privacy(k));
            }
            Hit::PrivacyTick(k) => {
                if !self.privacy_on || self.privacy_by_key(&k).is_none() {
                    return false;
                }
                self.cleanup.toggle_privacy(k);
            }
            Hit::Usual => {
                if self.report().is_none() {
                    return false;
                }
                let keys = self.usual_keys();
                // nothing to tick: said, and nothing ticked or remembered
                if keys.is_empty() {
                    self.note = Some(WHY_NO_USUAL.into());
                    self.touch();
                    return true;
                }
                self.cleanup.tick_many(keys);
                self.remember_ticks();
            }
            Hit::TickSafe => {
                if self.report().is_none() {
                    return false;
                }
                let (safe, _, _) = self.safe();
                self.cleanup.select_safe(safe);
                self.remember_ticks();
            }
            Hit::Untick => {
                if self.report().is_none() {
                    return false;
                }
                self.cleanup.untick_all();
                self.remember_ticks();
            }
            Hit::GoalTick => {
                if self.report().is_none() {
                    return false;
                }
                self.tick_goal();
            }
            Hit::Goal => self.goal_focused = true,
            Hit::Preview => {
                let counting = matches!(self.preview, Some(sprawl_shell::cleaners_logic::PreviewRun::Counting(_)));
                if !counting && self.cleanup.running().is_none() {
                    self.preview_start();
                }
            }
            Hit::PaneDetails => { self.ask = false; self.ai.hide_input(); self.side_scroll = 0.0; }
            Hit::PaneAsk => { self.ask = true; self.side_scroll = 0.0; }
            Hit::Ai(hit) => self.ai_action(hit),
            Hit::RuleProposal(decision) => self.note = Some(self.review_ai_proposal(&decision)),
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
                self.files_lens.take();
                if self.files.as_deref() == Some(k.as_str()) {
                    self.files = None;
                } else {
                    self.files_list = self.list_files(&k);
                    self.files = Some(k);
                }
            }
            Hit::Explorer => {
                if let Some(path) = self.sel_path() {
                    show_in_explorer(&path);
                }
                return false;
            }
            Hit::ListBar | Hit::SideBar | Hit::RailBar => return false,
        }
        if goal_ticks.as_ref().is_some_and(|old| old != self.cleanup.ticked()) {
            self.goal_amber = None;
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

    /// The application and part at part key `k`.
    pub fn part_by_key(&self, k: &str) -> Option<(&ClRow, &PartRow)> {
        self.rows.iter().flat_map(|c| c.parts.iter().map(move |p| (c, p))).find(|(_, p)| p.key == k)
    }

    /// The application and part the details show.
    pub fn sel_row(&self) -> Option<(&ClRow, &PartRow)> {
        let Some(Sel::Part(k)) = &self.sel else { return None };
        self.part_by_key(k)
    }

    /// The folder or file "Show in Explorer" shows: the part's first place, or the privacy
    /// part's file.
    fn sel_path(&self) -> Option<PathBuf> {
        let r = self.report()?;
        match &self.sel {
            Some(Sel::Part(_)) => self.sel_row().and_then(|(_, p)| p.findings.first()).map(|&i| r.findings[i].path.clone()),
            Some(Sel::Privacy(k)) => self.privacy_by_key(k).map(|i| r.privacy[i].path.clone()),
            _ => None,
        }
    }

    /// The folder's biggest files for part `k` (1.0.16's `part_files`): how many files it holds
    /// and the biggest twelve, worked out once, when they are asked for.
    fn list_files(&self, k: &str) -> Option<FilesList> {
        let o = self.own.as_ref()?;
        let (_, p) = self.part_by_key(k)?;
        let nodes = p.findings.iter().filter_map(|&i| o.report.nodes.get(i).copied().flatten());
        let (count, top) = biggest_files(&o.tree, nodes, 12);
        Some((k.to_string(), o.report.tree, count, top))
    }

    /// Only the scan that supplied the report has the right node numbers for the part.
    pub(crate) fn part_map_lens(&self, tree: &Arc<Tree>) -> Option<Arc<Vec<u8>>> {
        let own = self.own.as_ref()?;
        let Some(Sel::Part(selected)) = &self.sel else { return None };
        if !Arc::ptr_eq(tree, &own.tree) || self.files.as_ref() != Some(selected)
            || self.ask || self.cleanup.running().is_some() || self.cleanup.done().is_some()
        {
            return None;
        }
        self.files_lens.get_or_init(|| {
            let (_, part) = self.sel_row()?;
            let nodes: Vec<_> = part.findings.iter().filter_map(|&i| own.report.nodes.get(i).copied().flatten())
                .filter(|&id| id < tree.nodes.len()).collect();
            (!nodes.is_empty()).then(|| Arc::new(sprawl_shell::advisor_follow::part_lens(tree, nodes)))
        }).clone()
    }

    /// An application's tick pressed (1.0.16's AdvClA): partly ticked, the first press unticks
    /// the application, as a box that shows a mark; else its caches and logs are ticked, or
    /// unticked when all already are. False when no such application is listed.
    fn tick_app(&mut self, id: &str) -> bool {
        let Some(r) = self.report() else { return false };
        let Some(c) = self.rows.iter().find(|c| c.id == id) else { return false };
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
        true
    }

    /// A part's tick pressed (1.0.16's AdvClT): all of it ticked, or unticked when it all is.
    /// False when no such part is listed.
    fn tick_part(&mut self, k: &str) -> bool {
        let Some(r) = self.report() else { return false };
        let Some((_, p)) = self.part_by_key(k) else { return false };
        let keys: Vec<String> = p.findings.iter().copied().filter(|&i| self.tickable(i)).map(|i| key(&r.findings[i].path)).collect();
        self.cleanup.tick_many(keys);
        self.remember_ticks();
        true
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
        let Some(o) = &self.own else { return };
        let r = &o.report;
        self.note_required = false;
        let allowed: Vec<_> = r.findings.iter().zip(&r.counted).zip(&o.eligibility)
            .map(|((f, &counted), e)| counted && e.bulk(f) && rows::goal_may_pick(f)).collect();
        let plan = sprawl_advisor::plan::plan_in(&r.findings, &allowed, need, |i| o.eligibility[i].other_account);
        let ticked = plan.picked.into_iter().map(|i| key(&r.findings[i].path)).collect();
        self.cleanup.select_enough(ticked);
        let size = crate::listing::size;
        let picked = self.ticked_findings(r);
        let got: u64 = picked.iter().map(|(_, f)| self.cleanup.review_size(f, self.recycle_on).0).sum();
        let up_to = if picked.iter().any(|(_, f)| self.cleanup.review_size(f, self.recycle_on).1) { "up to " } else { "" };
        // what costs something to get back is named, so it isn't ticked unnoticed: a warning
        // the bar keeps
        let amber: Vec<String> = picked.iter().filter(|(_, f)| f.risk == Risk::Amber).map(|(_, f)| f.title.clone()).collect();
        self.goal_amber = match amber.len() {
            0 => None,
            1..=3 => Some(format!("{AMBER_WARNING}: {}", amber.join(", "))),
            n => Some(format!("{AMBER_WARNING}: {} and {} more", amber[..3].join(", "), n - 3)),
        };
        self.note = Some(if got >= need {
            format!("Ticked {up_to}{} of findings for the {} you need.", size(got), size(need))
        } else {
            format!("Only {up_to}{} can be found without your own files; tick those yourself if you want.", size(got))
        });
        self.remember_ticks();
    }

    /// "Keep more days" (1.0.16's AdvClK): the next choice up, remembered, and the report's
    /// findings act on it now; the ticks stay on them (1.0.16's `cleanup_accept_context`), and
    /// a read begun before the change is read again.
    fn keep_more(&mut self) {
        let Some((rule, findings, def, cur)) = self.sel_row().map(|(_, p)| (p.key.clone(), p.findings.clone(), p.keep_days.unwrap_or(0), self.part_days(p))) else { return };
        let choices = sprawl_shell::cleaners_logic::day_choices(def);
        let next = choices.iter().copied().find(|&d| d > cur).unwrap_or(def);
        if next == def {
            self.memory.part_days.remove(&rule);
        } else {
            self.memory.part_days.insert(rule, next);
        }
        self.memory_rev += 1;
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
            let r = &o.report;
            self.cleanup.accept_context(Some(SelectionContext::new(&o.tree, r.findings.clone(), r.privacy.clone(), r.catalogue.clone())));
        }
    }

    // ---- events --------------------------------------------------------------------------

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        // the last drawn on top wins: the list and the pane are drawn before the bar
        self.geo.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| h.clone())
    }

    fn invalidate_hits(&mut self) {
        self.armed.cancel();
        self.hover = None;
        self.geo.hits.clear();
        self.geo.goal = Rect::default();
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
                        let scroll = match which {
                            Hit::ListBar => &mut self.list_scroll,
                            Hit::RailBar => &mut self.rail_scroll,
                            _ => &mut self.side_scroll,
                        };
                        if *scroll != off {
                            *scroll = off;
                            self.invalidate_hits();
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
            Event::Press { x, y, button: Button::Left, clicks } => {
                self.pointer = (*x, *y);
                // the rest of a double-click whose first press put back a registry part
                if self.flow.row_press(*clicks) {
                    self.armed.cancel();
                    return (false, None, true);
                }
                let h = self.hit_at(*x, *y);
                // the rest of a Put back's pointer sequence, decided at the press
                if matches!(h, Some(Hit::Flow(FlowHit::RegBack(_)))) && self.flow.put_back_press(*clicks, Instant::now()) {
                    self.armed.cancel();
                    return (false, None, true);
                }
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
                // a press made over another report's rows does nothing
                if self.geo.gen != self.report().map(|r| r.tree) {
                    self.touch();
                    return (true, None, true);
                }
                self.act(&h);
                (true, None, true)
            }
            Event::Wheel { dy, .. } => {
                self.invalidate_hits();
                let (x, y) = self.pointer;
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

    /// A right-click on the goal box, as the window passes it on: its edit menu opens (tests).
    #[cfg(test)]
    pub(crate) fn right_click_goal(&mut self, gfx: &mut mdshared_ui::gfx::Gfx) {
        let r = self.geo.goal;
        let area = self.goal.input_area(r, 1.0);
        self.goal_input.secondary_press(self.goal.field_mut(), gfx, area, (r.cx(), r.cy()), Instant::now());
    }

    /// The goal box has the keyboard (and no edit menu of its is open): where the input
    /// method's window goes.
    pub fn goal_ime(&self) -> Option<Rect> {
        (self.goal_focused && !self.goal_input.menu_open() && self.geo.goal.w > 0.0).then(|| self.goal.text_rect(self.geo.goal))
    }

    fn goal_timer(&mut self, name: &str, fire: impl FnOnce(&mut FramedField, &mut FieldInput, Rect) -> FieldOutcome) -> bool {
        if name != GOAL_TIMER {
            return false;
        }
        if fire(&mut self.goal, &mut self.goal_input, self.geo.goal) != FieldOutcome::Unused {
            self.touch();
        }
        true
    }
}

pub fn piece_text(piece: &Piece, first: bool) -> std::borrow::Cow<'_, str> {
    if first && piece.tone == Tone::Warn && piece.text.starts_with(AMBER_WARNING) {
        format!("T{}", &piece.text[1..]).into()
    } else {
        piece.text.as_str().into()
    }
}

/// Pieces joined as they read: after a sentence a space, else a middle dot.
pub fn joined(pieces: &[Piece]) -> String {
    let mut s = String::new();
    for p in pieces {
        if !s.is_empty() {
            s += if s.ends_with('.') { " " } else { " \u{b7} " };
        }
        s += &piece_text(p, s.is_empty());
    }
    s
}

/// The biggest `n` files under `nodes` of `tree`, biggest first, and how many files there are:
/// a selection bounded to `n` (a heap), not a sort of them all.
pub fn biggest_files(tree: &Tree, nodes: impl Iterator<Item = usize>, n: usize) -> (u64, Vec<(String, u64)>) {
    use std::cmp::Reverse;
    let mut heap: BinaryHeap<Reverse<(u64, Reverse<usize>)>> = BinaryHeap::with_capacity(n + 1);
    let mut count = 0u64;
    for start in nodes {
        let mut stack = vec![start];
        while let Some(k) = stack.pop() {
            let Some(node) = tree.nodes.get(k) else { continue };
            if node.is_dir {
                stack.extend_from_slice(&node.children);
            } else {
                count += 1;
                heap.push(Reverse((node.size, Reverse(k))));
                if heap.len() > n {
                    heap.pop();
                }
            }
        }
    }
    let mut top: Vec<(u64, usize)> = heap.into_iter().map(|Reverse((s, Reverse(k)))| (s, k)).collect();
    top.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    (count, top.into_iter().map(|(s, k)| (tree.nodes[k].name.clone(), s)).collect())
}

/// One read of the cleaners' folders and its report (1.0.16's `own_start` worker), for a run
/// that may read the user's own: the memory is read first when it has not been, and the
/// running programs after.
fn read(job: Job) -> Answer {
    let (loaded, mut memory) = match job.memory {
        Some(m) => (None, m),
        None => match Memory::load_app() {
            Ok(m) => (Some(Ok(m.clone())), m),
            Err(e) => (Some(Err(e.to_string())), Memory::fresh()),
        },
    };
    if let Some(on) = job.community_choice {
        memory.community_off = !on;
    }
    let own = match job.covered_scan {
        Some((tree, began, volumes)) => {
            let roots = sprawl_shell::search_places::current_roots(Some(&tree)).len();
            report_for_read(tree, began, (roots, Vec::new(), volumes), &memory, job.privacy_on, job.gen, &job.progress, None)
        }
        None => read_folders(job.roots, &memory, job.privacy_on, job.gen, &job.progress, None),
    };
    let at = Instant::now();
    Answer { memory: loaded, procs: Some((at, sprawl_advisor::procs::running())), own }
}

/// A picture's read: only the folders inside its fixture (the folder that stands for the
/// system drive, where its user's profile is), with a new memory, and nothing running.
fn fixture_reader(fixture: Arc<Fixture>, discover: impl Fn(&Job, &Fixture) -> Vec<PathBuf> + Send + Sync + 'static) -> Reader {
    Arc::new(move |job: Job| {
        let analysis = fixture.analysis();
        let held: Vec<_> = discover(&job, &fixture).iter().filter_map(|r| fixture.pin_root(r)).collect();
        let roots = held.iter().map(|d| d.path.clone()).collect();
        let memory = job.memory.unwrap_or_else(Memory::fresh);
        let own = read_folders(roots, &memory, job.privacy_on, job.gen, &job.progress, Some(&analysis));
        Answer { memory: None, procs: Some((Instant::now(), Some(HashSet::new()))), own }
    })
}

/// The rule packs a run that reads none of the user's analyses with: the built-in rules, a
/// picture's expanded to its fixture (the folder `SystemDrive` names), as the Cleaners read
/// does.
pub fn sealed_packs() -> Vec<sprawl_advisor::RulePack> {
    std::env::var_os("SystemDrive")
        .map(PathBuf::from)
        .and_then(|root| Fixture::open(&root, |name| std::env::var_os(name).map(PathBuf::from)).ok())
        .map_or_else(|| vec![sprawl_advisor::RulePack::builtin()], |f| f.analysis().packs)
}

struct Fixture {
    dir: sprawl_core::local::Directory,
    home: PathBuf,
    places: sprawl_advisor::privacy::Places,
}

impl Fixture {
    fn open(root: &Path, location: impl Fn(&str) -> Option<PathBuf>) -> Result<Fixture, String> {
        use std::path::Component::Normal;
        if !root.is_absolute() || !matches!(root.components().next_back(), Some(Normal(_))) {
            return Err("SystemDrive must name a dedicated fixture folder, below the drive root.".into());
        }
        let dir = sprawl_core::local::directory(root).map_err(|e| format!("Fixture folder: {e}"))?;
        let location = |name| location(name).filter(|p| Self::under(&dir.path, p));
        let home = location("USERPROFILE").unwrap_or_else(|| dir.path.join(r"Users\Ada"));
        let places = sprawl_advisor::privacy::Places {
            local: location("LOCALAPPDATA").unwrap_or_else(|| home.join(r"AppData\Local")),
            roaming: location("APPDATA").unwrap_or_else(|| home.join(r"AppData\Roaming")),
        };
        Ok(Self { dir, home, places })
    }

    fn under(root: &Path, path: &Path) -> bool {
        use std::path::Component::Normal;
        path.strip_prefix(root).is_ok_and(|rel| !rel.as_os_str().is_empty() && rel.components().all(|c| matches!(c, Normal(_))))
    }

    fn pin_root(&self, path: &Path) -> Option<sprawl_core::local::Directory> {
        self.resolve_root(path, |p| sprawl_core::local::directory(p).ok())
    }

    fn resolve_root<T>(&self, path: &Path, probe: impl FnOnce(&Path) -> Option<T>) -> Option<T> {
        if !Self::under(&self.dir.path, path) {
            return None;
        }
        // Open each component as itself and hold it through the inventory. Links and junctions
        // cannot redirect either probing the candidate or scanning it.
        probe(path)
    }

    fn expand(&self, pattern: &str) -> String {
        let expanded = sprawl_advisor::rules::expand_with(pattern, |key| {
            sprawl_advisor::rules::fixture_location(&self.dir.path, &self.home, &self.places, key)
        });
        match expanded.strip_prefix("?:") {
            Some(tail) => format!("{}{tail}", self.dir.path.display()),
            None => expanded,
        }
    }

    fn analysis(&self) -> FixtureAnalysis {
        let mut pack = sprawl_advisor::RulePack::builtin();
        for rule in pack.rules.iter_mut().chain(&mut pack.part_rules) {
            for p in &mut rule.paths {
                *p = self.expand(p);
            }
        }
        for cleaner in &mut pack.cleaners {
            for p in cleaner.present.iter_mut().chain(cleaner.parts.iter_mut().flat_map(|p| &mut p.paths)) {
                *p = self.expand(p);
            }
        }
        FixtureAnalysis { drive: self.dir.path.clone(), home: self.home.clone(), places: self.places.clone(), packs: vec![pack], owner_tools: false }
    }

    fn roots(&self, privacy: bool) -> Vec<PathBuf> {
        let FixtureAnalysis { packs, places, .. } = self.analysis();
        let mut catalogue = sprawl_advisor::cleaners::catalogue(&packs);
        if privacy {
            catalogue.extend(sprawl_advisor::privacy::catalogue_for(&places));
        }
        let mut roots = vec![places.local, places.roaming, self.home.join(r"AppData\LocalLow")];
        for pattern in catalogue.iter().flat_map(|d| &d.parts).flat_map(|p| &p.paths) {
            let path: PathBuf = Path::new(pattern).components()
                .take_while(|c| !c.as_os_str().to_string_lossy().contains(['*', '?'])).collect();
            if let Some(parent) = path.parent().filter(|p| Self::under(&self.dir.path, p) && *p != self.home) {
                roots.push(parent.to_path_buf());
            }
        }
        roots.sort();
        roots.dedup();
        let all = roots.clone();
        roots.retain(|p| !all.iter().any(|other| p != other && p.starts_with(other)));
        roots
    }
}

/// The folders read and checked: one folder this account can't open is left out and named,
/// not a failure of the whole read.
fn read_folders(roots: Vec<PathBuf>, memory: &Memory, privacy_on: bool, gen: u64, progress: &Arc<Progress>, fixture: Option<&FixtureAnalysis>) -> Result<Own, OwnFailed> {
    let began = SystemTime::now();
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
    let read = crate::scan_with_combined_volumes(&roots, || sprawl_core::scan_many_inventory(&roots, progress), sprawl_shell::drives::scan_stamp);
    let tree = Arc::new(read.result.map_err(|_| OwnFailed::Unreadable)?);
    report_for_read(tree, began, (roots.len(), unread, read.combined_volumes), memory, privacy_on, gen, progress, fixture)
}

#[allow(clippy::too_many_arguments)]
fn report_for_read(tree: Arc<Tree>, began: SystemTime, (roots, unread, volumes): (usize, Vec<(PathBuf, String)>, Vec<sprawl_shell::drives::VolumeStamp>), memory: &Memory, privacy_on: bool, gen: u64, progress: &Arc<Progress>, fixture: Option<&FixtureAnalysis>) -> Result<Own, OwnFailed> {
    if progress.is_cancelled() {
        return Err(OwnFailed::Unreadable);
    }
    let measured_at = began.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let stop = progress.clone();
    let (report, _) = sprawl_shell::advisor_logic::caught(|| match fixture {
        Some(fixture) => analyse_fixture(&tree, gen, memory, privacy_on, measured_at, fixture),
        None => analyse(&tree, gen, memory, privacy_on, measured_at, move || stop.is_cancelled()),
    }).ok_or(OwnFailed::Unreadable)?;
    if progress.is_cancelled() {
        return Err(OwnFailed::Unreadable);
    }
    let derived = Derived::of(&tree, &report.catalogue, memory, fixture.map(|f| &f.places));
    let eligibility = TickEligibility::for_report(&report, fixture);
    Ok(Own { tree, volumes, report, began, roots, unread, derived, eligibility })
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
fn show_in_explorer(path: &Path) {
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
        let was_on = self.community_enabled();
        self.community_prefs = Preferences::read(settings);
        if self.community_prefs.offline || !self.community_enabled() {
            self.downloads.cancel();
        }
        if was_on != self.community_enabled() {
            self.community_changed();
        }
        let privacy = settings.bool(sprawl_advisor::privacy::SETTING) == Some(true);
        self.usual_ticks = settings.bool(USUAL_TICKS_KEY) != Some(false);
        self.recycle_on = settings.bool("recycleOwn") != Some(false);
        if privacy != self.privacy_on {
            self.privacy_on = privacy;
            self.cleanup.clear_privacy_selection();
            self.roots = None;
            self.forget_rows();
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

    /// The tab came on screen: a read that came back while it was away is taken, its
    /// remembered ticks are put back, and the folders read again when the read on show is
    /// older than a few minutes.
    fn shown(&mut self) {
        if self.visible {
            return;
        }
        self.visible = true;
        self.poll();
        self.restore_pending = true;
        self.restore_ticks();
        let old = self.own.as_ref().is_none_or(|o| o.began.elapsed().map_or(true, |d| d.as_secs() > FRESH_SECS))
            || self.entry != Entry::Proposed && self.rules_need_read();
        if old && self.reading.is_none() && !self.picture {
            self.start_read();
        }
    }

    /// A picture's run (`--cleaners <step>`, repeatable): the steps, in order. The folders read
    /// are only those inside the fixture `SystemDrive` names (a folder): a picture never reads
    /// the machine's own. `privacy` turns privacy cleaners on; `reading` draws the read as it
    /// goes (the read is left running); `entry:<all|kind name|browsers|explorer|builtin|
    /// community|proposed|unknown>` picks a rail entry; `open:<cleaner id>` opens an
    /// application; `app:<cleaner id>` presses its tick; `tick:<part key>` presses a part's
    /// tick; `sel:<part key>` shows a part's details; `privacy-tick:<n>` and `privacy-sel:<n>`
    /// the nth privacy part's; `safe` presses Tick the safe ones; `goal:<GB>` ticks enough for
    /// a goal; `files` and `definition` open those in the details; `review` presses Review;
    /// `details` shows the status's Details.
    pub fn picture_steps(&mut self, steps: &[String]) -> Result<(), String> {
        let root = std::env::var_os("SystemDrive").map(PathBuf::from).ok_or("SystemDrive must name the fixture folder.")?;
        let fixture = Arc::new(Fixture::open(&root, |name| std::env::var_os(name).map(PathBuf::from))?);
        self.picture = true;
        self.visible = true;
        self.fixture = Some(fixture.dir.path.clone());
        self.reader = Some(fixture_reader(fixture, |job, fixture| fixture.roots(job.privacy_on)));
        self.procs = Some((Instant::now(), Some(HashSet::new())));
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
            std::thread::sleep(Duration::from_millis(150));
            return Ok(());
        }
        self.start_read();
        self.poll();
        if self.own.is_none() {
            return Err(format!("the cleaners' folders couldn't be read: {:?}", self.own_failed));
        }
        let has_part = |pg: &CleanersPage, k: &str| -> Result<String, String> { pg.part_by_key(k).map(|(_, p)| p.key.clone()).ok_or_else(|| format!("no part {k}")) };
        let has_app = |pg: &CleanersPage, id: &str| -> Result<String, String> { pg.rows.iter().find(|c| c.id == id).map(|c| c.id.clone()).ok_or_else(|| format!("no cleaner {id}")) };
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
                    let id = has_app(self, arg)?;
                    self.act(&Hit::App(id));
                }
                "app" => {
                    let id = has_app(self, arg)?;
                    self.act(&Hit::AppTick(id));
                }
                "tick" => {
                    let k = has_part(self, arg)?;
                    self.act(&Hit::PartTick(k));
                }
                "sel" => {
                    let k = has_part(self, arg)?;
                    self.act(&Hit::Part(k));
                    self.reveal = true;
                }
                "privacy-tick" | "privacy-sel" => {
                    let n: usize = arg.parse().map_err(|_| format!("{s}: a number"))?;
                    let k = self.report().and_then(|r| r.privacy_rows.iter().flat_map(|row| row.parts().iter().copied()).nth(n).map(|i| key(&r.privacy[i].path))).ok_or_else(|| format!("no privacy part {n}"))?;
                    self.act(&if what == "privacy-tick" { Hit::PrivacyTick(k) } else { Hit::Privacy(k) });
                    if what == "privacy-sel" {
                        self.reveal = true;
                    }
                }
                "ask" => {
                    self.act(&Hit::PaneAsk);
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
    fn take_own_deletes(&mut self) -> Vec<(Vec<String>, std::time::Instant)> {
        std::mem::take(&mut self.own_started)
    }

    fn jobs(&self, running: &mut sprawl_shell::jobs::Running) {
        self.jobs_of(running);
    }

    fn flush_memory(&mut self, limit: Duration) -> Result<(), String> {
        self.flush_saves(limit)
    }

    fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame) {
        self.scanning = f.scanning;
        self.flow.window_scan = f.scan_id;
        if self.policy.profile && !self.picture { self.select_read_source(f.whole, f.began, f.filtered, f.scanning, f.volumes); }
        self.shown();
        self.community_poll();
        self.refresh_report();
        self.community_visit();
        self.community_catalogue();
        self.poll();
        self.poll_ai();
        self.preview_poll();
        self.sync_flow();
        self.poll_flow();
        if self.own.is_some() {
            self.refresh_procs(Instant::now());
        }
        crate::cleaners_draw::draw(self, p, pane, f);
    }

    fn event(&mut self, cx: &mut Cx<'_, crate::Msg>, event: &Event, _pane: Rect, f: &Frame) -> Took {
        self.scanning = f.scanning;
        self.flow.window_scan = f.scan_id;
        if self.policy.profile && !self.picture { self.select_read_source(f.whole, f.began, f.filtered, f.scanning, f.volumes); }
        if self.poll() | self.preview_poll() | self.poll_flow() | self.poll_ai() {
            cx.request_redraw_all();
        }
        // the review sheet takes the wheel, the keys and the presses it must hold while it is open
        if let Some(changed) = self.sheet_input(event) {
            if changed {
                cx.request_redraw_all();
            }
            return Took::Used;
        }
        let ai_input = self.ask && self.cleanup.done().is_none() && self.cleanup.running().is_none();
        if let Some(send) = ai_input.then(|| self.ai.input_event(cx, event, f.focused)).flatten() {
            self.goal_focused = false;
            if send { self.ai_action(ask_ai::Hit::Send); }
            self.touch();
            cx.request_redraw_all();
            return self.ai_out.take().unwrap_or(Took::Used);
        }
        if matches!(event, Event::Press { .. }) { self.ai.focused = false; }
        // the goal box has its own keys, caret, menu and input method while it has the
        // keyboard, and a press on it
        let on_box = matches!(event, Event::Press { x, y, .. } if self.geo.goal.contains(*x, *y));
        let enter = matches!(event, Event::Key(k) if k.name == Some(KeyName::Enter));
        let escape = matches!(event, Event::Key(k) if k.name == Some(KeyName::Escape));
        let menu = self.goal_input.menu_open();
        if !self.sheet_open() && ((self.goal_focused && f.focused) || on_box || menu) && !(enter && !menu) && !(escape && self.goal_focused && !menu) {
            let goal = self.geo.goal;
            let focused = self.goal_focused && f.focused;
            match self.goal.on_event(cx, &mut self.goal_input, goal, focused, event) {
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
        if escape && self.goal_focused && f.focused {
            self.goal_focused = false;
            self.touch();
            cx.request_redraw_all();
            return Took::Used;
        }
        if enter && !f.focused {
            return Took::Unused;
        }
        let (changed, cursor, took) = self.handle(event);
        if let Some(c) = cursor {
            cx.set_cursor(c);
        }
        if changed {
            cx.request_redraw_all();
        }
        self.ai_out.take().unwrap_or(if took { Took::Used } else { Took::Unused })
    }

    fn leave(&mut self) {
        self.hide();
        self.geo = Geo::default();
        self.visible = false;
        self.goal_focused = false;
    }

    fn hide(&mut self) {
        self.ai.hide_input();
        self.let_go();
        self.hover = None;
        self.goal_input.close_menu();
        self.touch();
    }

    fn let_go(&mut self) {
        self.armed.cancel();
        self.drag = None;
        mdshared_ui::press::let_go_all(&mut [&mut self.goal, &mut self.goal_input]);
    }

    fn viewport_changed(&mut self) {
        self.let_go();
        self.hover = None;
        self.geo = Geo::default();
    }

    fn apply_settings(&mut self, settings: &Settings) {
        self.settings(settings);
    }

    fn ai_settings_changed(&mut self) {
        self.ai_count = None;
        self.ai.cancel();
        self.touch();
    }

    fn settle(&mut self) -> bool {
        self.poll() | self.poll_ai()
    }

    fn stamp(&self) -> u64 {
        self.rev.wrapping_mul(1_000_003).wrapping_add(self.reading().unwrap_or(0))
    }

    fn hides_footer(&self) -> bool {
        true
    }

    fn show_said(&mut self, said: Option<&str>) {
        if self.window_note.as_deref() != said {
            // a refusal goes when the window says something else, but around a result's rows
            // it stays until a press: above them going would move them under the pointer, and
            // so would the box under them going with the pane scrolled to its end (follow-up 1
            // to PR 24, round 2 of PR 34)
            if self.cleanup.done().is_none() {
                if self.note_first {
                    self.note = None;
                    self.note_first = false;
                }
                self.note_below = None;
            }
            self.window_note = said.map(str::to_string);
            self.invalidate_hits();
            self.touch();
        }
    }

    fn show_refusal(&mut self, reason: &str) {
        self.window_note = Some(reason.into());
        // with a result showing, said under its rows: above them it would move them under the
        // pointer, with no press (follow-up 1 to PR 24); after what the box says already, which
        // stays (round 2 of PR 34)
        if self.cleanup.done().is_some() {
            self.note_below = Some(crate::flow_draw::below_with(self.note_below.take(), reason));
        } else {
            self.note = Some(reason.into());
            self.note_required = true;
            self.note_first = true;
        }
        self.invalidate_hits();
        self.touch();
    }

    fn count(&self) -> Option<u64> {
        self.report().map(|_| self.total().1 as u64)
    }

    fn menu_open(&self) -> bool {
        self.goal_input.menu_open() || self.ai.input.menu_open()
    }

    fn menu_bounds(&self) -> Option<Rect> {
        self.ai.input.edit_menu_bounds().or_else(|| self.goal_input.edit_menu_bounds())
    }

    fn paint_menu(&mut self, p: &mut Painter, w: f32, h: f32, f: &Frame) {
        use crate::theme_style::field_menus;
        use mdshared_ui::anim::Id;
        let area = Rect::new(0.0, 0.0, w, h);
        field_menus(p, f.pal, &mut self.goal_input, area, Id::new("Cleaners goal edit menu"));
        field_menus(p, f.pal, &mut self.ai.input, area, Id::new("Cleaners Ask the AI edit menu"));
    }

    fn typing(&self) -> Option<Rect> {
        self.ai.typing().or_else(|| (self.goal_focused && self.geo.goal.w > 0.0).then_some(self.geo.goal))
    }

    fn caret(&mut self, anim: &mut Animator, blink: Option<Duration>, focused: bool) -> bool {
        if self.ai.typing().is_some() { return self.ai.caret(anim, blink, focused); }
        self.goal.field_mut().blink_caret(anim, GOAL_CARET, blink, focused && self.goal_focused)
    }

    fn ime_rect(&self) -> Option<Rect> {
        self.ai.ime_rect().or_else(|| self.goal_ime())
    }

    fn owns_timer(&self, name: &str) -> bool {
        matches!(name, GOAL_TIMER | PROCS_TIMER | ask_ai::TIMER)
    }

    fn redraw_timer(&self) -> Option<(&'static str, Instant)> {
        if !self.visible || self.procs_reader.is_none() || self.procs_rx.is_some() || self.own.is_none() {
            return None;
        }
        Some((PROCS_TIMER, self.procs.as_ref()?.0 + PROCS_FRESH))
    }

    fn wake_timer(&mut self, name: &str, now: Instant) -> bool {
        if name != PROCS_TIMER {
            return false;
        }
        if self.visible && self.own.is_some() {
            self.refresh_procs(now);
        }
        true
    }

    fn timer(&mut self, cx: &mut Cx<'_, crate::Msg>, name: &str) -> bool {
        if name == ask_ai::TIMER { return self.ai.timer(cx); }
        self.goal_timer(name, |goal, input, rect| goal.on_timer(cx, input, rect, name))
    }

    fn picture(&mut self, s: &Picture, _pane: Rect, _f: &Frame) -> Result<Option<Took>, String> {
        if !s.cleaners.is_empty() {
            self.picture_steps(&s.cleaners)?;
        }
        Ok(None)
    }
}

mod ai;

#[cfg(test)]
#[path = "cleaners_page_tests.rs"]
pub(crate) mod tests;
