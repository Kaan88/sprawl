//! The Advisor tab, redesigned (the port's mockup `adv-new`, plan Part 4 step 3): a summary at the
//! top with one total, one bar and its legend; a rail at the left with every kind of finding,
//! grouped by who does the work (what Sprawl can clean, what the user does, what is worth
//! knowing); the list with a tick box for each group and row; a pane at the right with the
//! picked finding's details (and Ask the AI as its second tab); and the bar with its three
//! steps, Pick, Review and Clean. Review opens the review as a sheet over the page; the clean-up
//! runs in the bar and the pane, and its result takes the bar's place.
//!
//! What it shows is 1.0.16's: the report on the whole scan ([`sprawl_shell::advisor_report`]),
//! made on a worker whenever the scan on screen changes; its findings placed in the groups
//! 1.0.16's list has (what can be cleaned, by what it costs; what needs administrator; left
//! behind; build outputs of active projects; things to do yourself; worth knowing; held back by
//! the safety checks). What the cleaners found ("Application caches") is ticked on the Cleaners
//! tab only: its rail entry opens that tab, so the same cache is never tickable in two places.
//!
//! The ticks, the memory and the clean-up are shared with the Cleaners tab: this page holds that
//! page ([`Shared`]), whose [`Cleanup`](sprawl_shell::cleanup_logic::Cleanup) and memory are the
//! only ones. From Review to the result it is the shared flow (`clean_flow`, `flow_draw`).
//!
//! Remembered shows what the advisor remembers, as 1.0.16's does (`remembered.rs`): what it
//! learned on this PC and Forget learning, the findings hidden by the user's choices with Undo,
//! rule files not used, the preferences and folder labels with Remember and Forget, and the
//! folders Sprawl compressed, with 1.0.16's Uncompress (the undo of a compress: asked first,
//! then run on the folder the question named) and Forget. A finding's details have Keep it, Not
//! now, I still use this and, under a Steam library, Manage this Steam library myself; a Keep is
//! saved at once, before anything else can act. What learning keeps out of automatic choices
//! is listed under the findings ("Not recommended again").
//!
//! Sort and Show choose the order and the kind of finding the list has (1.0.16's chips; the rail's
//! counts and the summary stay the whole scan's). A row Sprawl doesn't tick is ticked on a second
//! click (R7c), made the delete of the whole path to the Recycle Bin that 1.0.16 makes of it,
//! and still reviewed and confirmed like any other. "Compare options" lays out the alternative
//! plans for a goal. Find duplicate files reads on a worker (bounded, stopped by Stop, by a
//! new report, a new scan and the window's close) and its findings join the list. Growth and
//! the space the scan can't see are read after the report, off the UI thread.
//!
//! The Ask the AI pane gives the configured provider context from this scan. Model suggestions
//! enter the normal review flow only when the user chooses them.
//!
//! Dropped (user, 2026-12-10): 1.0.16's "Save as a script instead...". An exported script can't
//! be made as safe as Sprawl's own clean-up, so the port has no control or link for it.

use std::cell::{OnceCell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use mdshared_ui::controls::checkbox::State as TickState;
use mdshared_ui::controls::field::FramedField;
use mdshared_ui::cursor::Cursor;
use mdshared_ui::dropdown::Dropdown;
use mdshared_ui::gfx::{Painter, Rect};
use mdshared_ui::host::{Button, Cx, Event};
use mdshared_ui::keys::KeyName;
use mdshared_ui::press::Armed;
use mdshared_ui::textfield::{FieldInput, FieldOutcome};
use sprawl_advisor::finding::Group as FGroup;
use sprawl_advisor::memory::Memory;
use sprawl_advisor::{Finding, Remedy, Risk};
use sprawl_core::{Progress, Tree};
use sprawl_shell::advisor_logic::{Only, Sort};
use crate::advisor_uninstall::{self, Handoff};
use sprawl_shell::advisor_report::{analyse, analyse_sealed, Report};
use sprawl_shell::cleaners_rows::goal_may_pick;
use sprawl_shell::cleanup_logic::{enough_ticks, key, needs_admin, safe_ticks, still_tickable, untickable};
use sprawl_shell::settings::Settings;

use crate::clean_flow::{self, Active, Origin};
use crate::ask_ai;
use crate::cleaners_page::CleanersPage;
use crate::flow_draw::{FlowHit, RunView};
use crate::tabs::{Background, Body, Frame, Picture, Took};

/// The Cleaners page, which holds the shared ticks, memory and clean-up.
pub type Shared = Rc<RefCell<CleanersPage>>;

/// What the Ask the AI tab says, and the rail entries this step leaves out.
/// What Remembered says over the folders Sprawl compressed (1.0.16's words).
pub const COMPRESSED_HEAD: &str = "Folders Sprawl compressed. An update writes new files uncompressed: when the folder is offered again in Findings, compress it again. Uncompress puts every file back as it was; it needs the space it saved free on the drive.";
/// What the Not seen by the scan group says when the space isn't worked out (1.0.16 works it out
/// for a scan of a whole drive only, and says nothing otherwise).
pub const UNSEEN_NOT_DRIVE: &str = "Worked out for a scan of a whole drive: the space the drive says is used, less what the scan found.";
pub const UNSEEN_WORKING: &str = "Working out what the scan can't see...";
/// The timer of a text selection that scrolls at the edge of the goal box.
pub const GOAL_TIMER: &str = "advisor-goal";
/// The same for Remembered's preference box.
pub const PREF_TIMER: &str = "advisor-pref";

/// A group of the list: the kinds of finding 1.0.16's list has, as the redesign names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Safe,
    Slow,
    Own,
    Admin,
    Left,
    Build,
    Uninstall,
    Howto,
    Know,
    Unseen,
    Held,
}

impl Group {
    pub const ALL: [Group; 11] = [Group::Safe, Group::Slow, Group::Own, Group::Admin, Group::Left, Group::Build, Group::Uninstall, Group::Howto, Group::Know, Group::Unseen, Group::Held];

    pub fn title(self) -> &'static str {
        match self {
            Group::Safe => "Safe to delete",
            Group::Slow => "Takes time to get back",
            Group::Own => "Your own files",
            Group::Admin => "As administrator",
            Group::Left => "Left behind by applications that are no longer installed",
            Group::Build => "Build outputs of projects you are working on",
            Group::Uninstall => "Uninstall or move",
            Group::Howto => "Commands and how-tos",
            Group::Know => "Can't or shouldn't go",
            Group::Unseen => "Not seen by the scan",
            Group::Held => "Held back by safety checks",
        }
    }

    /// The rail's shorter name.
    pub fn rail(self) -> &'static str {
        match self {
            Group::Left => "Left behind",
            Group::Build => "Build outputs",
            other => other.title(),
        }
    }

    /// What the group's heading says after its count (1.0.16's words where it has them).
    pub fn hint(self, bin_on: bool) -> &'static str {
        match self {
            Group::Safe => "comes back by itself, or is not needed again",
            Group::Slow => "you can get these again, by a download or a rebuild",
            Group::Own if bin_on => "go to the Recycle Bin, never deleted for good",
            Group::Own => "deleted for good: Settings > Cleaning can send them to the Recycle Bin",
            Group::Admin => "restart Sprawl as administrator to tick it",
            Group::Left => "decide each one; never ticked for you",
            Group::Build => "never ticked for you",
            Group::Uninstall | Group::Howto => "Sprawl doesn't run these",
            Group::Know => "nothing to do here, or nothing safe to do",
            Group::Unseen => "used on the drive, in no folder Sprawl could read",
            Group::Held => "found, but not offered",
        }
    }

    /// Its rows have tick boxes (the user's own press ticks them; Sprawl ticks only the safe
    /// ones, and only on request).
    pub fn tickable(self) -> bool {
        matches!(self, Group::Safe | Group::Slow | Group::Own | Group::Left | Group::Build)
    }
}

/// The rail's entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Entry {
    All,
    Group(Group),
    /// Application caches: opens the Cleaners tab.
    Caches,
    Growth,
    Remembered,
}

/// A row of the list, by its place in the report on show (only ever used with that report: a
/// press and the pick name a row by [`Pick`] instead).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Row {
    Finding(usize),
    /// What the safety checks held back, by its index in the report's `held`.
    Held(usize),
}

/// A row by what it is (its path's key), never its place: a report made between a press and its
/// release can reorder the rows, and a place would then name another one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Pick {
    Finding(String),
    Held(String),
}

/// Where a press can land. Everything that acts on a row, a group's members or a remembered
/// folder names it by its identity.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Rail(Entry),
    Check,
    Row(Pick),
    /// A finding's tick, by its path's key.
    Tick(String),
    /// A group's tick, with the members (by key) it showed when it was drawn: only those are
    /// ticked, never one that came in a newer report.
    GroupTick(Group, Rc<Vec<String>>),
    Fold(Group),
    /// A control that can't be used now: a press says why, and does nothing else.
    Why(String),
    PaneDetails,
    PaneAsk,
    Ai(ask_ai::Hit),
    RuleProposal(crate::ai_proposals::Decision),
    /// The details' "Clean up just this...".
    CleanOne,
    ShowCommand,
    Explorer,
    Uninstall(Pick, Handoff),
    /// The "As administrator" group's Restart as administrator.
    RestartAdmin,
    /// The details' direct "Delete..." (a finding with no runnable remedy).
    Delete,
    /// Remembered: Uncompress a folder Sprawl compressed, or Forget one that is gone, by the
    /// record's folder.
    Uncompress(String),
    Forget(String),
    /// The details' Keep it, Not now, I still use this, and Manage this Steam library myself, on
    /// the picked finding.
    Keep,
    Later,
    StillUse,
    ManageLibrary,
    /// Remembered: Undo of a decision, by the hidden finding's key; Forget learning; the folds
    /// over the hidden findings and over the preferences and labels; the preference box and its
    /// Remember; Forget of a preference (by its place and words) or a label (by its place and
    /// pattern).
    Undo(String),
    ForgetLearning,
    CopyMcpSetup,
    KeptShow,
    MemShow,
    Pref,
    PrefAdd,
    ForgetPref(usize, String),
    ForgetLabel(usize, String),
    /// The findings' "Not recommended again" fold.
    QuietShow,
    TickSafe,
    Untick,
    Goal,
    GoalTick,
    /// Sort and Show: how the list is ordered and which findings it has (a choice made in their
    /// dropdowns); the dropdowns' fields, and the More menu's.
    Sort(Sort),
    Show(Only),
    SortMenu,
    ShowMenu,
    MoreMenu,
    /// A row Sprawl doesn't tick, by its key: the first press says why, the second ticks it.
    TickAnyway(String),
    /// "Compare options": the alternative plans for the goal in the box; Hide closes them; a
    /// plan's "Tick this option for review" ticks its findings.
    CompareOptions,
    GoalHide,
    GoalOption(sprawl_advisor::goal::Kind),
    FindDupes,
    StopDupes,
    /// The details' "Show in Tree".
    ShowInTree,
    /// Growth: show a folder that grew in the tree (its node in the scan), play the growth in
    /// History, see it as Tideline, colour the map by growth.
    GrowthShow(usize),
    GrowthHistory,
    GrowthTide,
    GrowthPaint,
    Review,
    ListBar,
    SideBar,
    RailBar,
    Flow(FlowHit),
}

impl From<FlowHit> for Hit {
    fn from(h: FlowHit) -> Hit {
        Hit::Flow(h)
    }
}

impl From<ask_ai::Hit> for Hit {
    fn from(hit: ask_ai::Hit) -> Self { Self::Ai(hit) }
}

impl From<crate::ai_proposals::Decision> for Hit {
    fn from(decision: crate::ai_proposals::Decision) -> Self { Self::RuleProposal(decision) }
}

/// A group with its rows, in order.
pub struct Section {
    pub group: Group,
    pub rows: Vec<Row>,
}

/// What the last draw laid out, for the events after it.
#[derive(Default, Clone, Debug)]
pub struct Geo {
    /// The report's generation the places were laid out for: a release over places laid out
    /// for another report does nothing.
    pub gen: Option<u64>,
    /// The review sheet's generation drawn ([`FlowState::sheet_gen`](crate::clean_flow::FlowState)), when it was.
    pub sheet_gen: Option<u64>,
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
    /// Remembered's preference box, as laid out (in the list, under its scroll).
    pub pref: Rect,
    /// The list header's three dropdowns (Sort, Show, More), as laid out.
    pub sort_field: Rect,
    pub show_field: Rect,
    pub more_field: Rect,
    pub sheet_list: Rect,
    pub sheet_content: f32,
    pub sheet_bar: Option<(Rect, Rect)>,
}

/// The report, the rules and memory used to build it, and any saved result checked against it.
type Answer = (Option<Result<Memory, String>>, Option<Report>, u64, Option<ai::saved::SavedRun>);

struct Analysing {
    progress: Arc<Progress>,
    rx: Receiver<Answer>,
    /// What the worker reads after the report (growth, the space the scan can't see).
    extras: Receiver<Extra>,
    tree: Arc<Tree>,
}

/// What the page shows of a report that costs the whole report to work out, worked out once
/// when it is installed (never on a draw): the caches the Cleaners tab ticks, every group with
/// its rows in order and its tickable members, and how many applications those caches are in;
/// and what also depends on the ticks and the measured sizes ([`Memo`]).
#[derive(Default)]
pub struct Cached {
    pub caches: HashSet<usize>,
    /// What the list shows: each group's rows under Show, in Sort's order.
    pub sections: Vec<Section>,
    /// The same groups with every row (the summary and the rail count the whole scan).
    pub full: Vec<Section>,
    pub cache_apps: usize,
    /// Each group's members that can be ticked, by key.
    pub members: std::collections::HashMap<Group, Rc<Vec<String>>>,
    /// What learning keeps out of automatic choices, as "Not recommended again" lists it (each
    /// with its kind's group), and those of them a hand may tick.
    pub quiet: Vec<(usize, Group)>,
    pub quiet_tickable: HashSet<usize>,
    memo: RefCell<Memo>,
}

/// What a draw reads of the report that also depends on the ticks and the measured sizes: each
/// group's tick and total, the summary and selection totals, and what "Tick the safe ones" ticks. Worked
/// out again only when one of those changed (`key`), never on every draw.
#[derive(Default)]
struct Memo {
    key: Option<(u64, u64)>,
    states: std::collections::HashMap<Group, Option<TickState>>,
    bytes: std::collections::HashMap<Group, u64>,
    /// The groups' totals over every row, whatever Show says.
    full_bytes: std::collections::HashMap<Group, u64>,
    totals: Totals,
    safe: (HashSet<String>, u64),
    picked: OnceCell<(usize, u64, bool, u64)>,
    /// How many times it was worked out (the tests count them).
    #[cfg_attr(not(test), allow(dead_code))]
    made: u64,
}

/// Why a press did nothing while a clean-up runs (the ticks, the goal, Check again).
pub const WHY_RUNNING: &str = "A clean-up is running: the ticks stay as they are until it has finished.";
/// The same while another file operation runs (an uncompress).
pub const WHY_FILE_OP: &str = "A file operation is running: the ticks stay as they are until it has finished.";
/// Why the Advisor doesn't look at the scan on screen (1.0.16's words).
pub const WHY_CSV: &str = "This view came from a CSV file, which may not match the disk. Scan the folder to get advice.";
pub const WHY_FILTER: &str = "A filter is on. Clear it to get advice on the whole scan.";
/// Why a scan doesn't start, and the Windows menu doesn't open, while a clean-up or an
/// uncompress runs (1.0.16's words).
pub const WHY_SCAN_BUSY: &str = "A file operation is running: scan again when it has finished.";
/// Why Uncompress and Forget do nothing in a run that writes nothing of the user's.
pub const WHY_SEALED_WRITES: &str = "This run of Sprawl (a test, a picture or a timed run) changes nothing of yours.";
pub const WHY_MENU_BUSY: &str = "A clean-up or file operation is running: the Windows menu is back when it has finished.";

/// The window's wake while a clean-up runs: the bar's progress moves, and its end is taken in
/// even when another tab is on show.
static AWAKE: AtomicBool = AtomicBool::new(false);

/// Wakes the window a few times a second until the clean-up has ended (the window's
/// [`Body::background`] says so, whichever page's paint took the end in).
pub fn keep_awake_while_running() {
    if AWAKE.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        // at most a day of it, whatever happens
        for _ in 0..(4 * 86_400) {
            std::thread::sleep(std::time::Duration::from_millis(250));
            crate::views_body::wake();
            if !AWAKE.load(Ordering::SeqCst) {
                return;
            }
        }
        AWAKE.store(false, Ordering::SeqCst);
    });
}

/// What 1.0.16 asks when the window is closed while a clean-up runs, and when it is closed
/// again while that clean-up finishes its item.
pub const CLOSE_STOP: (&str, &str, &str) = (
    "Close Sprawl?",
    "A clean-up is still running.\n\nSprawl stops it after the item it is on, then closes. What is already deleted stays deleted; the rest is left as it was.",
    "Stop and close",
);
/// Asked when the window is first closed while an Uncompress runs: No (the default) keeps the
/// window open and does nothing else.
pub const CLOSE_AFTER_UNCOMPRESS: (&str, &str, &str) = (
    "Close Sprawl?",
    "An uncompress is still running.\n\nClose when it has finished? Sprawl stays open until then, and closes by itself.",
    "Close when it has finished",
);
/// Said when an Uncompress the close was waiting for failed: the window stays open with it.
pub const STAYED_OPEN_AFTER_UNCOMPRESS: &str = "Sprawl stayed open so you can read this. Close it again to close.";
/// Asked when the window is closed again while it waits for an Uncompress.
pub const CLOSE_UNCOMPRESS: (&str, &str, &str) = (
    "Close Sprawl now?",
    "Sprawl closes when the uncompress has finished. Closing now can leave the folder part uncompressed; it stays in Remembered, to uncompress again.",
    "Close anyway",
);

/// What the page says while the window waits for an Uncompress to close.
pub const CLOSING_AFTER_UNCOMPRESS: &str = "Closing when the uncompress has finished...";

pub const CLOSE_NOW: (&str, &str, &str) = (
    "Close Sprawl now?",
    "The clean-up is still finishing the item it is on. Closing now can leave that item part done (a virtual disk still attached, a file under its .sprawl-original name).",
    "Close anyway",
);

pub struct AdvisorPage {
    pub cl: Shared,
    /// The tab is on screen (drawn since it was last left): a report is installed only then.
    visible: bool,
    /// The scan on screen came from a CSV, or a filter is on: no advice (1.0.16's words).
    pub blocked: Option<&'static str>,
    /// What the report costs to work out, worked out when it was installed.
    pub cached: Cached,
    /// The selection is stable while a pass draws the page.
    draw_memo_key: Option<(u64, u64)>,
    /// The review sheet's generation the press held began on (Run acts only on a press that
    /// began on the sheet as drawn).
    press_sheet: Option<u64>,
    /// "Close anyway": what waits for a link being made to finish (1.0.16's bounded
    /// `wait_for_publish`); a test's recorder in a test.
    pub closing_wait: fn(std::time::Duration),
    /// "Close anyway" accepted: the flow polled, a run that ended while the question was up
    /// taken in (tallied, recorded, remembered); true when no run is left. A test's stand-in for
    /// a run still on its item.
    pub poll_run: fn(&Shared) -> bool,
    /// How a report's worker reads the memory when it hasn't been read yet
    /// ([`Memory::load_app`]); a test's in a test.
    pub load_memory: fn() -> Result<Memory, String>,
    /// The whole scan on screen (never a filtered view), when it began, and whether a scan runs.
    pub whole: Option<Arc<Tree>>,
    volumes: Vec<sprawl_shell::drives::VolumeStamp>,
    pub began: Option<SystemTime>,
    pub scanning: bool,
    /// The report on show, and the tree it was made from.
    pub report: Option<Report>,
    pub analysed: Option<Arc<Tree>>,
    analysing: Option<Analysing>,
    gen: u64,
    pub checked_at: Option<SystemTime>,
    /// A picture's run: nothing is written, the report is made on the caller's thread.
    pub picture: bool,
    pub entry: Entry,
    pub sel: Option<Pick>,
    /// The pane's Ask the AI tab is on show.
    pub ask: bool,
    pub ai: ask_ai::Pane,
    pub saved_more: Option<String>,
    ai_out: Option<Took>,
    ai_finding_keys: Vec<String>,
    checked_rules_gen: Option<u64>,
    /// The picked finding's command is shown.
    pub show_command: bool,
    pub folded: HashSet<Group>,
    pub sort: Sort,
    pub only: Only,
    /// The header's labelled dropdowns: Sort, Show and More (the two actions). Their lists open
    /// over the page and take every event while open.
    pub sort_dd: Dropdown<Sort>,
    pub show_dd: Dropdown<Only>,
    pub more_dd: Dropdown<MoreAct>,
    /// What the dropdowns' options were made for (the number of compressed folders, a search
    /// running), to make them again when it changes.
    dd_made: (usize, bool),
    /// "Compare options" is on show for the goal in `goal_compared` (what the box said when it was
    /// pressed: a goal that changed since is said so, never shown as compared).
    pub goal_options: bool,
    pub goal_compared: String,
    plans: RefCell<Option<PlansMemo>>,
    destination_space: Vec<(char, u64, u64)>,
    destination_read: Option<Receiver<Vec<(char, u64, u64)>>>,
    /// The smallest file a duplicate search looks at, and the most bytes it reads (a test's in a test).
    pub dupes_limits: fn() -> (u64, u64),
    /// A picture's History folder (a picture reads no profile: `--history-root`).
    pub picture_history: Option<PathBuf>,
    /// A picture's `open:` step: the dropdown to open once the page has been laid out.
    pub(crate) open_after_draw: Option<Hit>,
    /// The duplicate search running, what it says, and what the last one found.
    pub dupes: Option<DupeRun>,
    pub dupes_note: Option<String>,
    /// A search's answer, waiting for no review and no clean-up to be on show.
    dupes_ready: Option<Result<sprawl_advisor::dupes::Dupes, String>>,
    /// What is read after a report (growth from History, the space the scan can't see), and
    /// what asks it to stop.
    extras: Option<Extras>,
    /// The growth read answered / everything read after the report answered.
    growth_done: bool,
    extras_done: bool,
    /// The map the window is asked to show (History, Tideline, a folder in the tree).
    want_map: Option<crate::tabs::MapAsk>,
    /// The folders that grew, as the map's growth lens would light them (a code per node).
    pub growth_lens: Option<(u64, Arc<Vec<u8>>)>,
    pub list_scroll: f32,
    pub side_scroll: f32,
    pub rail_scroll: f32,
    pub goal: FramedField,
    goal_input: FieldInput,
    pub goal_focused: bool,
    /// Remembered's preference box ("Remember"), and whether it has the keyboard.
    pub pref: FramedField,
    pref_input: FieldInput,
    pub pref_focused: bool,
    /// The folds open: the findings hidden by choices, what the advisor remembers, and what is
    /// not recommended again.
    pub show_kept: bool,
    pub show_memory: bool,
    pub show_quiet: bool,
    /// The rules' count a check owed for changed rules was started for (1.0.16's `owed_tried`).
    owed_tried: Option<u64>,
    /// What the bar says instead of its sizes: why a press did nothing, or what a goal ticked.
    pub note: Option<String>,
    /// What the page was told without a press while a clean-up's result showed (an Uncompress
    /// that ended, a close that waits for one): said under the result's rows, where appearing
    /// moves no Put back; `note`, above them, is left as it was. Gone with the next press, or
    /// with its result (then the bar's note); something said later is added after it, so it
    /// never gets shorter without a press (round 2 of PR 34).
    pub note_below: Option<String>,
    /// The number of the result `note_below` was said under ([`Cleanup::result_no`](sprawl_shell::cleanup_logic::Cleanup::result_no)).
    note_below_for: u64,
    pub window_note: Option<String>,
    pub hover: Option<Hit>,
    armed: Armed<Hit>,
    drag: Option<(Hit, f32)>,
    pub geo: Geo,
    pointer: (f32, f32),
    rev: u64,
    /// A real window also takes in reports for the MCP bridge while this tab is hidden.
    mcp_live: bool,
    report_revision: u64,
    analysis_done: Option<Receiver<()>>,
    analysis_pending: bool,
    /// The window asked to close while a clean-up ran: it closes when the clean-up has stopped.
    close_after: bool,
    /// The window was asked to close while an uncompress ran: it closes once that has ended,
    /// been taken in and its save queued.
    close_after_uncompress: bool,
    /// A close this page called off, and why, for the window to say whichever tab is shown.
    window_said: Option<String>,
    /// A picture's run: a running clean-up as the bar and the pane show one (never a real run).
    pub demo_run: Option<RunView>,
    /// The tab the window is asked to open (Application caches opens Cleaners).
    want_tab: Option<usize>,
    /// The "As administrator" group's Restart as administrator was pressed: the window restarts.
    want_restart: bool,
    want_scan_again: Option<(u64, PathBuf)>,
    /// The direct "Delete..." of the picked finding was pressed: (its row's node, its path), for
    /// the window's manual Delete (1.0.16's "AdvDelete").
    want_delete: Option<(usize, PathBuf)>,
    uninstaller: String,
    uninstall_io: advisor_uninstall::Io,
    /// A report arrived under a Cleaners run or its result: its ticks are set once that is gone
    /// (the result's held privacy ticks are the Cleaners read's, for Check again).
    ticks_owed: bool,
    /// The window's question (title, text, button): true when the button was pressed. A dialog
    /// in the app ([`ask_dialog`]), the test's answer in a test.
    pub question: fn(Option<isize>, &str, &str, &str) -> bool,
    /// The window's handle, from the host on each event: a question is modal to it.
    pub owner: Option<isize>,
    /// An uncompress running (1.0.16's F1 Undo): the exact record, its answer, what it says
    /// meanwhile.
    pub uncompress: Option<Uncompressing>,
}

/// An uncompress running: the record it undoes, its worker's answer (done, and why not), and
/// what Remembered says meanwhile.
pub struct Uncompressing {
    pub record: sprawl_advisor::memory::Compressed,
    rx: Receiver<(bool, String)>,
    pub status: String,
}

/// The window's question: Windows' task dialog with 1.0.16's labels, the action's word and No,
/// No the default (Enter starts on it; Esc answers it), modal to the window
/// ([`crate::question`]). True for the action.
pub fn ask_dialog(owner: Option<isize>, title: &str, text: &str, button: &str) -> bool {
    crate::question::ask(owner, title, text, button)
}

impl AdvisorPage {
    pub fn new(cl: Shared) -> AdvisorPage {
        AdvisorPage {
            cl,
            visible: false,
            blocked: None,
            cached: Cached::default(),
            draw_memo_key: None,
            press_sheet: None,
            closing_wait: sprawl_advisor::clean::wait_for_publish,
            poll_run: poll_run_now,
            load_memory: || Memory::load_app().map_err(|e| e.to_string()),
            whole: None,
            volumes: Vec::new(),
            began: None,
            scanning: false,
            report: None,
            analysed: None,
            analysing: None,
            gen: 0,
            checked_at: None,
            picture: false,
            entry: Entry::All,
            sel: None,
            ask: false,
            ai: ask_ai::Pane::new("Ask about this scan"),
            saved_more: None,
            ai_out: None,
            ai_finding_keys: Vec::new(),
            checked_rules_gen: None,
            show_command: false,
            folded: [Group::Build].into_iter().collect(),
            sort: Sort::default(),
            only: Only::default(),
            sort_dd: sort_dropdown(Sort::default()),
            show_dd: show_dropdown(Only::default(), 0),
            more_dd: more_dropdown(false),
            dd_made: (0, false),
            goal_options: false,
            goal_compared: String::new(),
            plans: RefCell::new(None),
            destination_space: Vec::new(),
            destination_read: None,
            picture_history: None,
            open_after_draw: None,
            dupes_limits: || (sprawl_advisor::tuning::get(&sprawl_advisor::tuning::DUPES_MIN_MB) << 20, sprawl_advisor::tuning::get(&sprawl_advisor::tuning::DUPES_BUDGET_GB) << 30),
            dupes: None,
            dupes_note: None,
            dupes_ready: None,
            extras: None,
            growth_done: false,
            extras_done: false,
            want_map: None,
            growth_lens: None,
            list_scroll: 0.0,
            side_scroll: 0.0,
            rail_scroll: 0.0,
            goal: FramedField::new().with_placeholder(sprawl_shell::advisor_logic::GOAL_EXAMPLE),
            goal_input: FieldInput::new().timer_name(GOAL_TIMER),
            goal_focused: false,
            pref: FramedField::new().with_placeholder(sprawl_shell::remembered::PREF_PLACEHOLDER),
            pref_input: FieldInput::new().timer_name(PREF_TIMER),
            pref_focused: false,
            show_kept: false,
            show_memory: false,
            show_quiet: false,
            owed_tried: None,
            note: None,
            note_below: None,
            note_below_for: 0,
            window_note: None,
            hover: None,
            armed: Armed::default(),
            drag: None,
            geo: Geo::default(),
            pointer: (0.0, 0.0),
            rev: 0,
            mcp_live: false,
            report_revision: 0,
            analysis_done: None,
            analysis_pending: false,
            close_after: false,
            close_after_uncompress: false,
            window_said: None,
            demo_run: None,
            want_tab: None,
            want_restart: false,
            want_scan_again: None,
            want_delete: None,
            uninstaller: String::new(),
            uninstall_io: advisor_uninstall::Io::SYSTEM,
            ticks_owed: false,
            question: ask_dialog,
            owner: None,
            uncompress: None,
        }
    }

    pub fn touch(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    pub fn held(&self) -> Option<&Hit> {
        self.armed.held()
    }

    /// The report as the flow takes it: only while it is of the scan on screen, and the scan may
    /// be advised on (not a CSV, no filter on).
    pub fn active(&self) -> Option<Active<'_>> {
        if self.blocked.is_some() {
            return None;
        }
        let (tree, report, began) = (self.analysed.as_ref()?, self.report.as_ref()?, self.began?);
        self.whole.as_ref().filter(|w| Arc::ptr_eq(w, tree))?;
        Some(Active { tree, volumes: &self.volumes, report, began, privacy_on: false, bin_on: self.cl.borrow().recycle_on })
    }

    /// The rows on show are about to change (a report installed, the scan replaced): a press
    /// held, a thumb held, the hover, the pick and where things were drawn all go.
    fn forget_rows(&mut self) {
        self.armed.cancel();
        self.press_sheet = None;
        self.drag = None;
        self.hover = None;
        self.sel = None;
        self.geo = Geo::default();
    }

    /// This run may write nothing of the user's: a picture's, a timed run's (its policy), or a
    /// process sealed before any page was made.
    pub fn sealed(&self) -> bool {
        !self.cl.borrow().policy.persist || clean_flow::process_sealed()
    }

    /// The flow's [`World`](clean_flow::World) for this run (the Cleaners page's: one for both).
    fn world(&self) -> std::rc::Rc<dyn clean_flow::World> {
        self.cl.borrow().world()
    }

    /// This run counts what the "up to" items would free on the disk: never a picture's or a
    /// timed run, which read nothing live.
    fn counts_live(&self) -> bool {
        !self.picture && !self.sealed()
    }

    // ---- the report ------------------------------------------------------------------------

    /// The scan on screen, from the window: a new one (or the same one edited after a clean-up)
    /// is analysed again. `filtered`: the window shows a filter's view of it. A CSV's scan and a
    /// filtered one are not analysed (1.0.16's `advisor_refresh`); a scan that ends with no
    /// report (one stopped after a clean-up's rescans landed) is.
    pub fn scan(&mut self, whole: Option<&Arc<Tree>>, began: Option<SystemTime>, scanning: bool, filtered: bool) {
        let was_scanning = std::mem::replace(&mut self.scanning, scanning);
        self.began = began;
        let blocked = match whole {
            Some(t) if t.method == sprawl_core::ScanMethod::Csv => Some(WHY_CSV),
            Some(_) if filtered => Some(WHY_FILTER),
            _ => None,
        };
        let unblocked = self.blocked.is_some() && blocked.is_none();
        if blocked != self.blocked {
            if blocked.is_some() && self.sheet_open() {
                self.flow_act(FlowHit::Back);
            }
            self.blocked = blocked;
            // an analysis begun before a filter came on is dropped: it would install advice
            // under the filter
            if blocked.is_some() {
                self.ai.invalidate(None);
                self.saved_more = None;
                if let Some(a) = self.analysing.take() {
                    a.progress.cancel();
                }
                self.analysis_pending = false;
                self.dupes = None;
                self.dupes_ready = None;
            }
            self.forget_rows();
            self.touch();
        }
        let same = match (whole, self.whole.as_ref()) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            let stalled = self.report.is_none() || self.analysed.as_ref().zip(self.whole.as_ref()).is_some_and(|(a, w)| !Arc::ptr_eq(a, w));
            // the filter cleared (or a scan ended) with no report of this scan: it is looked at
            if self.blocked.is_none() && !scanning && self.whole.is_some() && self.analysing.is_none() && stalled && (was_scanning || unblocked || self.report.is_none() && self.gen == 0) {
                self.start_analysis();
            }
            return;
        }
        self.whole = whole.cloned();
        self.ai.invalidate(None);
        self.saved_more = None;
        if let Some(a) = self.analysing.take() {
            a.progress.cancel();
        }
        self.report = None;
        self.analysed = None;
        self.cached = Cached::default();
        // what was started for the old scan ends with it
        self.dupes = None;
        self.dupes_ready = None;
        self.dupes_note = None;
        if let Some(extras) = self.extras.take() {
            extras.progress.cancel();
        }
        self.analysis_pending = false;
        self.growth_lens = None;
        self.goal_options = false;
        self.destination_read = None;
        self.destination_space.clear();
        self.growth_done = false;
        self.extras_done = false;
        self.forget_rows();
        self.touch();
        if self.whole.is_some() && !scanning && self.blocked.is_none() {
            self.start_analysis();
        }
    }

    /// Analyse the scan on a worker (on this thread in a picture's run).
    pub fn start_analysis(&mut self) {
        if self.blocked.is_some() {
            return;
        }
        let Some(tree) = self.whole.clone() else { return };
        self.ai.invalidate(None);
        self.saved_more = None;
        if let Some(a) = self.analysing.take() {
            a.progress.cancel();
        }
        // a search or a read for the report that is replaced ends with it
        self.dupes = None;
        self.dupes_ready = None;
        if let Some(extras) = self.extras.take() {
            extras.progress.cancel();
        }
        if !self.analysis_idle() {
            self.analysis_pending = true;
            return;
        }
        self.analysis_pending = false;
        self.gen += 1;
        let gen = self.gen;
        let (memory, policy, community_choice) = {
            let cl = self.cl.borrow();
            (cl.memory_loaded().then(|| cl.memory.clone()), cl.policy, cl.community_prefs.choice)
        };
        let profile = policy.profile;
        let load = self.load_memory;
        let progress = Progress::new();
        let (tx, rx) = channel();
        let (etx, erx) = channel();
        let (t2, p2, p3) = (tree.clone(), progress.clone(), progress);
        let (picture, began) = (self.picture, self.began.unwrap_or_else(SystemTime::now));
        let job = move || {
            let (loaded, mut memory) = match memory {
                Some(m) => (None, m),
                None => match load() {
                    Ok(m) => (Some(Ok(m.clone())), m),
                    Err(e) => (Some(Err(e)), Memory::fresh()),
                },
            };
            if let Some(on) = community_choice {
                memory.community_off = !on;
            }
            // the rules this report is made with: the memory's it was made from (read here on
            // the first report, which can be newer than the page's)
            let rules_gen = memory.rules_gen;
            let measured_at = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let stop = p2.clone();
            // a run that reads none of the user's (a picture's, a timed run's): the scan and the
            // built-in rules only (a picture's on its fixture), nothing of the machine's
            let made = sprawl_shell::advisor_logic::caught(|| match profile {
                true => analyse(&t2, gen, &memory, false, measured_at, move || stop.is_cancelled()),
                false => analyse_sealed(&t2, gen, &memory, measured_at, crate::cleaners_page::sealed_packs(), move || stop.is_cancelled()),
            });
            let (report, facts) = match made.filter(|_| !p2.is_cancelled()) {
                Some((r, f)) => (Some(r), Some(f)),
                None => (None, None),
            };
            // Replay is local and works offline. A failed memory read cannot establish Keeps.
            let saved = if profile && policy.persist && !cfg!(test) && !sprawl_advisor::read_only()
                && !p2.is_cancelled() && !matches!(loaded.as_ref(), Some(Err(_)))
            {
                report.as_ref().and_then(|r| {
                    sprawl_shell::advisor_logic::caught(|| ai::saved::load(&t2, &r.findings, &memory)).flatten()
                })
            } else {
                None
            };
            let _ = tx.send((loaded, report, rules_gen, saved));
            crate::views_body::wake();
            // what follows the report: growth reads a few of History's snapshots, and the space
            // the scan can't see starts PowerShell, so they come after it, off the UI thread, and
            // stop when a newer report or scan replaces this one. A run that reads none of the
            // user's (a picture's, a timed run's) reads neither.
            if let (true, false, Some(facts)) = (profile, picture, facts) {
                let (root, allocated, errors) = (t2.path_of(sprawl_core::ROOT), t2.nodes[sprawl_core::ROOT].allocated, t2.errors);
                let free = sprawl_advisor::hidden::free_space(&root).map(|(_, f)| f);
                let growth = sprawl_advisor::history::base_dir().and_then(|b| sprawl_advisor::growth::growth(&t2, &b, &facts, free, began));
                if p2.is_cancelled() || etx.send(Extra::Growth(growth)).is_err() {
                    return;
                }
                crate::views_body::wake();
                let shadow = sprawl_advisor::hidden::shadow_storage(&root);
                if !p2.is_cancelled() {
                    let _ = etx.send(Extra::Hidden(sprawl_advisor::hidden::account_parts(&root, allocated, errors, shadow)));
                    crate::views_body::wake();
                }
            }
        };
        if self.picture {
            job();
        } else {
            let (done, finished) = channel();
            self.analysis_done = Some(finished);
            std::thread::spawn(move || {
                sprawl_shell::advisor_logic::caught(job);
                let _ = done.send(());
                crate::views_body::wake();
            });
        }
        self.analysing = Some(Analysing { progress: p3, rx, extras: erx, tree });
        self.touch();
    }

    /// Take in a report for the visible Advisor or the live bridge. Bind ticks and count the
    /// "up to" items when the Advisor is shown, so an off-screen report leaves other tabs' ticks alone.
    pub fn poll_analysis(&mut self) -> bool {
        if self.analysis_idle() && self.analysis_pending && !self.scanning && self.blocked.is_none() {
            self.start_analysis();
        }
        if !self.visible && !self.mcp_live {
            return false;
        }
        let Some(a) = &self.analysing else { return false };
        let (memory, report, rules_gen, saved) = match a.rx.try_recv() {
            Ok(v) => v,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => (None, None, 0, None),
        };
        let Some(a) = self.analysing.take() else { return false };
        self.cl.borrow_mut().take_memory(memory);
        if let Some(r) = report {
            self.forget_rows();
            self.cached = Self::cache_with(&r, &self.cl.borrow().memory, self.sort, self.only);
            self.extras = Some(Extras { progress: a.progress, rx: a.extras, gen: r.tree, held: Vec::new() });
            self.growth_done = false;
            self.extras_done = false;
            self.growth_lens = None;
            self.report = Some(r);
            self.checked_rules_gen = Some(rules_gen);
            self.analysed = Some(a.tree);
            self.checked_at = Some(SystemTime::now());
            let world = self.world();
            let cl = self.cl.clone();
            let mut cl = cl.borrow_mut();
            let cl = &mut *cl;
            // a check of this report, begun with the rules as they are, settles what was owed
            // (1.0.16 settles it only on a report made, and saves it); what refilled quickly
            // since it was cleaned is learned (1.0.16's `mark_refills`)
            let refills = self.report.as_ref().map(|r| r.refill_observations.clone()).unwrap_or_default();
            let learned = cl.memory_loaded() && cl.memory.learning.mark_refills(&refills);
            if (cl.memory.check_finished(rules_gen) || learned) && !world.read_only() {
                cl.save_memory_now();
            }
        }
        if let Some(saved) = saved.filter(|_| self.cl.borrow().memory.rules_gen == rules_gen) {
            self.install_saved_ai(saved);
        }
        if self.report.is_some() {
            self.ticks_owed = true;
            if self.visible {
                self.bind_report_ticks();
            }
        }
        self.touch();
        true
    }

    fn analysis_idle(&mut self) -> bool {
        if self.analysis_done.as_ref().is_some_and(|done| matches!(done.try_recv(), Err(TryRecvError::Empty))) {
            return false;
        }
        self.analysis_done = None;
        true
    }

    /// The "Free at least" box takes the keyboard, and Remembered's preference box loses it.
    fn focus_goal(&mut self) {
        self.goal_focused = true;
        self.pref_focused = false;
    }

    /// Remembered's preference box takes the keyboard, and the goal box loses it.
    fn focus_pref(&mut self) {
        self.pref_focused = true;
        self.goal_focused = false;
    }

    /// A Cleaners run or its result is on show: the ticks are the Cleaners read's (its privacy
    /// parts held back stay ticked for Check again), so the Advisor's report doesn't bind them.
    fn cleaners_run(cl: &CleanersPage) -> bool {
        cl.flow.origin == Some(Origin::Cleaners) && (cl.cleanup.running().is_some() || cl.cleanup.done().is_some())
    }

    /// The report's ticks, once it is taken in and no Cleaners run or result is on show
    /// (1.0.16's `cleanup_defaults`): the ticks bound to it, the user's own that still apply
    /// kept (else none: Sprawl never ticks a delete by itself), the "up to" items counted.
    fn bind_report_ticks(&mut self) {
        if !self.ticks_owed {
            return;
        }
        let count = self.counts_live();
        let world = self.world();
        let cl = self.cl.clone();
        let mut cl = cl.borrow_mut();
        let cl = &mut *cl;
        if Self::cleaners_run(cl) {
            return;
        }
        self.ticks_owed = false;
        // the report as it was made: of the scan it read (1.0.16 binds it as it arrives)
        let (Some(tree), Some(r), Some(began)) = (self.analysed.as_ref(), self.report.as_ref(), self.began) else { return };
        let act = Active { tree, volumes: &self.volumes, report: r, began, privacy_on: false, bin_on: cl.recycle_on };
        clean_flow::sync(&mut cl.cleanup, Some(&act));
        // ticks for a new report: the user's own that still apply, else none (Sprawl never
        // ticks a delete by itself)
        if cl.cleanup.ticked_for() != Some(r.tree) {
            if let Some(p) = cl.cleanup.pending() {
                // carried over a restart as administrator: ticks only for findings of this report
                // that can still be ticked, and the review still asks (1.0.16's `cleanup_defaults`)
                let ticked = Self::new_report_ticks(r, p);
                let left = cl.cleanup.adopt_pending(ticked, r.tree);
                if left > 0 {
                    self.note = Some(carried_note(left));
                }
            } else if !cl.cleanup.auto() && cl.cleanup.ticked_for().is_some() {
                let kept = Self::new_report_ticks(r, cl.cleanup.ticked());
                cl.cleanup.keep_ticks(kept, r.tree);
            } else {
                cl.cleanup.no_ticks(r.tree);
            }
        }
        // what each "up to" item would free is measured on the disk: never in a picture's or a
        // timed run, which read nothing live
        if count {
            clean_flow::measure_report(&mut cl.cleanup, &act, &cl.memory, &*world);
        }
    }

    fn new_report_ticks(report: &Report, picks: &HashSet<String>) -> HashSet<String> {
        let mut ticks = still_tickable(&report.findings, &report.counted, picks);
        // Replay adds suggestions to this report. Each needs a pick in the current scan.
        for f in &report.findings {
            if matches!(f.source, sprawl_advisor::Source::Model(_)) {
                ticks.remove(&key(&f.path));
            }
        }
        ticks
    }

    /// The ticks bound to the report on show (1.0.16's `render_advisor` does it each time), but
    /// not under a Cleaners run or its result: its ticks (the privacy parts held back, for Check
    /// again) are the Cleaners read's. A report that arrived under such a run has its ticks set
    /// now that it is gone; bound to it again from the Cleaners read (a visit to that tab took
    /// them, and their counts), its "up to" items are counted again.
    fn bind_shown(&mut self) {
        self.bind_report_ticks();
        let count = self.counts_live();
        let world = self.world();
        let cl = self.cl.clone();
        let mut cl = cl.borrow_mut();
        let cl = &mut *cl;
        let cleaners_run = Self::cleaners_run(cl);
        if let Some(a) = self.active_with(cl.recycle_on).filter(|_| !cleaners_run) {
            clean_flow::sync_counting(&mut cl.cleanup, &a, &cl.memory, &*world, count);
        }
    }

    /// A count owed while the last one went ([`clean_flow::Polled::recount`]) that the Cleaners
    /// page's poll left to this report: made for it when the ticks are bound to it. With no
    /// report on show, or the ticks bound to another, it stays owed. True when it was made.
    /// `count`: this run counts ([`counts_live`](Self::counts_live), read before the page is
    /// borrowed).
    fn make_owed_count(&self, cl: &mut CleanersPage, world: &dyn clean_flow::World, count: bool) -> bool {
        if !cl.flow.recount_owed {
            return false;
        }
        // a picture's or a sealed run reads nothing of the disk for its figures
        if !count {
            cl.flow.recount_owed = false;
            return false;
        }
        let Some(a) = self.active_with(cl.recycle_on) else { return false };
        let made = clean_flow::recount(&mut cl.cleanup, &a, &cl.memory, world);
        if made {
            cl.flow.recount_owed = false;
        }
        made
    }

    /// The report is being made.
    pub fn analysing(&self) -> bool {
        self.analysing.is_some() || self.analysis_pending
    }

    // ---- the groups ------------------------------------------------------------------------

    /// What the cleaners found: shown and ticked on the Cleaners tab, not here (1.0.16's
    /// `cleaner_findings`).
    pub fn cache_findings(r: &Report) -> HashSet<usize> {
        Self::cache_findings_with(r, false)
    }

    /// [`cache_findings`](Self::cache_findings), with those learning keeps out of automatic
    /// choices too (`quiet_too`): a cleaner's part is ticked on the Cleaners tab, quiet or not.
    fn cache_findings_with(r: &Report, quiet_too: bool) -> HashSet<usize> {
        sprawl_shell::cleaners_rows::cleaner_layout(r)
            .iter()
            .filter(|c| c.presence == sprawl_advisor::cleaners::Presence::InScan)
            .flat_map(|c| c.parts.iter().flat_map(|p| p.findings.iter().copied()))
            .filter(|&i| r.findings[i].group() == FGroup::Clean && !r.findings[i].in_active_project())
            .filter(|&i| quiet_too || !r.quiet.contains(&key(&r.findings[i].path)))
            .filter(|&i| untickable(&r.findings[i], r.counted[i]).is_none() && sprawl_shell::cleanup_logic::held_in_app(&r.findings[i]).is_none())
            .collect()
    }

    /// The group finding `i` is listed in, or None (not in the list, or an application cache).
    pub fn place(r: &Report, i: usize, caches: &HashSet<usize>) -> Option<Group> {
        if !r.in_findings_list(i) || caches.contains(&i) {
            return None;
        }
        Some(Self::kind_group(&r.findings[i]))
    }

    /// The group a finding of its kind is listed in.
    fn kind_group(f: &Finding) -> Group {
        if f.in_active_project() {
            return Group::Build;
        }
        match f.group() {
            FGroup::Leftover => Group::Left,
            FGroup::Clean if needs_admin(f) => Group::Admin,
            FGroup::Clean => match f.risk {
                Risk::Green => Group::Safe,
                Risk::Amber => Group::Slow,
                Risk::Orange => Group::Own,
                Risk::Red => Group::Know,
            },
            FGroup::Yourself if matches!(f.remedy, Remedy::Uninstall | Remedy::Move) => Group::Uninstall,
            FGroup::Yourself => Group::Howto,
            FGroup::Know => Group::Know,
        }
    }

    /// What learning keeps out of automatic choices ("Not recommended again", 1.0.16's
    /// `show_quiet` list): the first [`QUIET_SHOWN`](sprawl_shell::remembered::QUIET_SHOWN) of
    /// them, by their place in the report, each with the group its kind is listed in; and those
    /// that can be ticked here by hand, as their group's rows can (never a cleaner's part: that is
    /// the Cleaners tab's, quiet or not).
    fn quiet_rows(r: &Report) -> (Vec<(usize, Group)>, HashSet<usize>) {
        let parts = Self::cache_findings_with(r, true);
        let mut shown = Vec::new();
        let mut tickable = HashSet::new();
        for (i, f) in r.findings.iter().enumerate() {
            if !r.quiet.contains(&key(&f.path)) {
                continue;
            }
            let g = Self::kind_group(f);
            if shown.len() < sprawl_shell::remembered::QUIET_SHOWN {
                shown.push((i, g));
            }
            if !parts.contains(&i) && g.tickable() && r.counted.get(i).is_some_and(|&c| untickable(f, c).is_none()) && !needs_admin(f) {
                tickable.insert(i);
            }
        }
        (shown, tickable)
    }

    /// What the page shows of report `r` that costs the whole report: worked out once, when the
    /// report is installed. Every group with its rows, in the rail's order, each ranked as
    /// 1.0.16's Recommended order ranks it.
    #[cfg(test)]
    pub fn cache_of(r: &Report, memory: &Memory) -> Cached {
        Self::cache_with(r, memory, Sort::default(), Only::default())
    }

    /// [`cache_of`](Self::cache_of) with Sort and Show: the groups' rows in `sort`'s order (the
    /// build outputs largest first and what the checks held back by size, whatever it says, as
    /// 1.0.16 lists them), those `only` has; `full` has every row, for what counts the scan.
    pub fn cache_with(r: &Report, memory: &Memory, sort: Sort, only: Only) -> Cached {
        let caches = Self::cache_findings(r);
        let learning = &memory.learning;
        let mut by: Vec<Section> = Group::ALL.iter().map(|&g| Section { group: g, rows: Vec::new() }).collect();
        for i in 0..r.findings.len() {
            if let Some(g) = Self::place(r, i, &caches) {
                if let Some(s) = by.iter_mut().find(|s| s.group == g) {
                    s.rows.push(Row::Finding(i));
                }
            }
        }
        for s in &mut by {
            match s.group {
                // largest first; one holding a program that ran lately last
                Group::Build => s.rows.sort_by_key(|row| match row {
                    Row::Finding(i) => (r.findings[*i].holds_tool_in_use(), std::cmp::Reverse(r.findings[*i].bytes)),
                    Row::Held(_) => (false, std::cmp::Reverse(0)),
                }),
                _ => s.rows.sort_by(|a, b| match (a, b) {
                    (Row::Finding(i), Row::Finding(j)) => sprawl_shell::advisor_follow::compare(sort, learning, &r.findings[*i], &r.findings[*j]),
                    _ => std::cmp::Ordering::Equal,
                }),
            }
        }
        // what the checks held back: the big ones, largest first (1.0.16 lists them so)
        let mut held: Vec<usize> = (0..r.held.len()).collect();
        held.sort_by_key(|&i| std::cmp::Reverse(r.held[i].0.bytes));
        if let Some(s) = by.iter_mut().find(|s| s.group == Group::Held) {
            s.rows = held.into_iter().map(Row::Held).collect();
        }
        // what Show leaves out: the build outputs of projects being worked on only with "My own files"
        // out (1.0.16 hides that group there), what the checks held back only with "Can clean now"
        // out; a finding only if Show has it
        let full: Vec<Section> = by.iter().map(|s| Section { group: s.group, rows: s.rows.clone() }).collect();
        for s in &mut by {
            let group = s.group;
            s.rows.retain(|row| match row {
                Row::Finding(_) if group == Group::Build => only != Only::Decide && only != Only::Compressed,
                Row::Finding(i) => only.allows(&r.findings[*i], r.counted[*i]),
                Row::Held(_) => !matches!(only, Only::Runnable | Only::Compressed),
            });
        }
        let cache_apps = sprawl_shell::cleaners_rows::cleaner_layout(r).iter().filter(|c| c.parts.iter().flat_map(|p| p.findings.iter()).any(|i| caches.contains(i))).count();
        let members = by
            .iter()
            .map(|s| {
                let keys = s.rows.iter().filter_map(|row| if let Row::Finding(i) = row { Some(*i) } else { None }).filter(|&i| Self::tickable_in(r, i, &caches)).map(|i| key(&r.findings[i].path)).collect();
                (s.group, Rc::new(keys))
            })
            .collect();
        let (quiet, quiet_tickable) = Self::quiet_rows(r);
        Cached { caches, sections: by, full, cache_apps, members, quiet, quiet_tickable, memo: RefCell::default() }
    }

    /// Every group with its rows (worked out with the report).
    pub fn sections(&self) -> &[Section] {
        if self.report.is_none() {
            return &[];
        }
        &self.cached.sections
    }

    /// Every group with every row, whatever Show says (what the rail, the summary and the tab's
    /// count are made of).
    pub fn all_sections(&self) -> &[Section] {
        if self.report.is_none() {
            return &[];
        }
        &self.cached.full
    }

    /// The groups the rail's entry shows.
    pub fn shown_sections(&self) -> Vec<&Section> {
        let want: &[Group] = match self.entry {
            Entry::All => &[Group::Safe, Group::Slow, Group::Own, Group::Admin, Group::Left, Group::Build],
            Entry::Group(Group::Uninstall) => &[Group::Uninstall, Group::Howto],
            Entry::Group(Group::Know) => &[Group::Know, Group::Unseen, Group::Held],
            Entry::Group(g) => return self.sections().iter().filter(|s| s.group == g).collect(),
            Entry::Caches | Entry::Growth | Entry::Remembered => &[],
        };
        self.sections().iter().filter(|s| want.contains(&s.group) && (!s.rows.is_empty() || s.group == Group::Unseen)).collect()
    }

    /// Finding `i` of the report on show can be ticked here (an index out of the report: no).
    pub fn tickable(&self, i: usize) -> bool {
        self.report.as_ref().is_some_and(|r| Self::tickable_in(r, i, &self.cached.caches) || self.cached.quiet_tickable.contains(&i))
    }

    /// Finding `i` of report `r` can be ticked here, `caches` the Cleaners tab's.
    fn tickable_in(r: &Report, i: usize, caches: &HashSet<usize>) -> bool {
        let (Some(f), Some(&counted)) = (r.findings.get(i), r.counted.get(i)) else { return false };
        // a row ticked on a second click stays listed where it was (`Finding::group`), its box
        // as any other's
        let placed = Self::place(r, i, caches);
        (placed.is_some_and(Group::tickable) || placed.is_some() && f.forced_from.is_some()) && untickable(f, counted).is_none() && !needs_admin(f)
    }

    /// Why finding `i` has a lock in a group whose rows are ticked: its own reason (1.0.16's
    /// `untickable`), or that it needs administrator. None when it can be ticked.
    pub fn lock_reason(&self, i: usize) -> Option<String> {
        let r = self.report.as_ref()?;
        let (f, &counted) = (r.findings.get(i)?, r.counted.get(i)?);
        if self.tickable(i) {
            return None;
        }
        Some(match untickable(f, counted) {
            Some(why) if !why.is_empty() => why.to_string(),
            _ if needs_admin(f) => "Needs administrator: restart Sprawl as administrator to tick it".to_string(),
            _ => "Sprawl doesn't clean this one".to_string(),
        })
    }

    /// The index of the finding with path key `k` in the report on show.
    pub fn finding_at(&self, k: &str) -> Option<usize> {
        self.report.as_ref()?.findings.iter().position(|f| key(&f.path) == k)
    }

    /// A row by what it is.
    pub fn pick_of(&self, row: Row) -> Option<Pick> {
        let r = self.report.as_ref()?;
        Some(match row {
            Row::Finding(i) => Pick::Finding(key(&r.findings.get(i)?.path)),
            Row::Held(i) => Pick::Held(key(&r.held.get(i)?.0.path)),
        })
    }

    /// The row a pick names in the report on show.
    pub fn row_of(&self, p: &Pick) -> Option<Row> {
        let r = self.report.as_ref()?;
        match p {
            Pick::Finding(k) => self.finding_at(k).map(Row::Finding),
            Pick::Held(k) => r.held.iter().position(|(f, _)| key(&f.path) == *k).map(Row::Held),
        }
    }

    /// The tick of finding `i`.
    pub fn is_ticked(&self, i: usize) -> bool {
        let Some(f) = self.report.as_ref().and_then(|r| r.findings.get(i)) else { return false };
        self.cl.borrow().cleanup.ticked().contains(&key(&f.path))
    }

    /// A group's tickable members, by key (worked out with the report).
    pub fn group_members(&self, s: &Section) -> Rc<Vec<String>> {
        if self.report.is_none() {
            return Rc::default();
        }
        self.cached.members.get(&s.group).cloned().unwrap_or_default()
    }

    /// What a draw reads of the report besides its rows, worked out again only when the ticks or
    /// the measured sizes changed since ([`Memo`]).
    fn memo(&self) -> std::cell::Ref<'_, Memo> {
        let key = self.draw_memo_key.unwrap_or_else(|| self.memo_key());
        if self.cached.memo.borrow().key != Some(key) {
            let made = self.cached.memo.borrow().made + 1;
            let mut m = Memo { key: Some(key), made, ..Memo::default() };
            for s in self.sections() {
                m.states.insert(s.group, self.group_state_now(s));
                m.bytes.insert(s.group, self.group_bytes_now(s));
            }
            // the summary and the rail count the whole scan, whatever Show says
            for s in self.all_sections() {
                m.full_bytes.insert(s.group, self.group_bytes_now(s));
            }
            m.totals = self.totals_now(&m.full_bytes);
            m.safe = self.safe_now();
            *self.cached.memo.borrow_mut() = m;
        }
        self.cached.memo.borrow()
    }

    pub(crate) fn begin_draw_figures(&mut self) {
        self.draw_memo_key = Some(self.memo_key());
    }

    pub(crate) fn end_draw_figures(&mut self) {
        self.draw_memo_key = None;
    }

    /// Count the selected findings with the same coverage and sizes used by the review.
    /// Scrolling changes neither, so keep the figures in the existing display memo.
    pub(crate) fn picked_totals(&self) -> (usize, u64, bool, u64) {
        let Some(active) = self.active() else { return (0, 0, false, 0) };
        let cl = self.cl.borrow();
        let cleanup = &cl.cleanup;
        let bin_on = cl.recycle_on;
        if cleanup.ticked().is_empty() {
            return (0, 0, false, 0);
        }
        *self.memo().picked.get_or_init(|| {
            let picked = clean_flow::ticked(cleanup, &active);
            let (mut bytes, mut up_to, mut gone) = (0, false, 0);
            for (_, finding) in &picked {
                let (size, estimate) = cleanup.review_size(finding, bin_on);
                bytes += size;
                up_to |= estimate;
                if !sprawl_shell::cleanup_logic::goes_to_bin(finding, bin_on) {
                    gone += size;
                }
            }
            (picked.len(), bytes, up_to, gone)
        })
    }

    /// The ticks and the measured sizes, each as one number (the same sets give the same).
    fn memo_key(&self) -> (u64, u64) {
        use std::hash::{Hash, Hasher};
        let one = |v: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            v(&mut h);
            h.finish()
        };
        let cl = self.cl.borrow();
        let ticks = cl.cleanup.ticked().iter().fold(cl.cleanup.ticked().len() as u64, |acc, k| acc ^ one(&|h| k.hash(h)));
        // every figure is counted in the selection as it is now: its counts, the plan, the
        // Recycle Bin's room and setting, the Keep list (PR 27)
        (ticks, cl.cleanup.figures_key(cl.recycle_on))
    }

    /// How many times the draw's figures were worked out (the tests count them).
    #[cfg(test)]
    pub fn memo_made(&self) -> u64 {
        self.cached.memo.borrow().made
    }

    /// A group's tick: all its tickable rows ticked, some, or none.
    pub fn group_state(&self, s: &Section) -> Option<TickState> {
        self.memo().states.get(&s.group).copied().unwrap_or_else(|| self.group_state_now(s))
    }

    fn group_state_now(&self, s: &Section) -> Option<TickState> {
        let rows = self.group_members(s);
        if !s.group.tickable() || rows.is_empty() {
            return None;
        }
        let cl = self.cl.borrow();
        let n = rows.iter().filter(|k| cl.cleanup.ticked().contains(*k)).count();
        Some(match n {
            0 => TickState::Unchecked,
            n if n == rows.len() => TickState::Checked,
            _ => TickState::Mixed,
        })
    }

    /// The size a row shows, and whether it is "up to" (the review's size for what can be
    /// cleaned, what it would win back for a tip).
    pub fn row_size(&self, i: usize) -> (u64, bool) {
        let Some(f) = self.report.as_ref().and_then(|r| r.findings.get(i)) else { return (0, false) };
        match f.group() {
            FGroup::Yourself | FGroup::Know => (f.expected_gain(), f.estimate()),
            // not ticked here (a restart as administrator first): what it would win back
            FGroup::Clean if needs_admin(f) => (f.expected_gain(), f.estimate()),
            _ => {
                let cl = self.cl.borrow();
                cl.cleanup.review_size(f, cl.recycle_on)
            }
        }
    }

    /// A group's total: what its counted rows free.
    pub fn group_bytes(&self, s: &Section) -> u64 {
        self.memo().bytes.get(&s.group).copied().unwrap_or_else(|| self.group_bytes_now(s))
    }

    fn group_bytes_now(&self, s: &Section) -> u64 {
        let Some(r) = self.report.as_ref() else { return 0 };
        s.rows
            .iter()
            .map(|row| match row {
                Row::Finding(i) if r.counted[*i] => self.row_size(*i).0,
                Row::Finding(_) => 0,
                Row::Held(i) => r.held[*i].0.bytes,
            })
            .sum()
    }

    /// The summary's numbers: what can be cleaned (safe, slow, own), by risk; what needs
    /// administrator; and what is counted elsewhere (application caches, build outputs).
    pub fn totals(&self) -> Totals {
        self.memo().totals
    }

    fn totals_now(&self, bytes: &std::collections::HashMap<Group, u64>) -> Totals {
        let mut t = Totals::default();
        let Some(r) = self.report.as_ref() else { return t };
        for s in self.all_sections() {
            let b = bytes.get(&s.group).copied().unwrap_or(0);
            let n = s.rows.len();
            match s.group {
                Group::Safe => t.safe = (n, b),
                Group::Slow => t.slow = (n, b),
                Group::Own => t.own = (n, b),
                Group::Admin => t.admin = (n, b),
                Group::Left => t.left = (n, b),
                Group::Build => t.build = (n, b),
                Group::Uninstall => t.uninstall = (n, b),
                Group::Howto => t.howto = (n, b),
                Group::Know => t.know = (n, b),
                Group::Held => t.held = n,
                Group::Unseen => {}
            }
        }
        let caches = &self.cached.caches;
        let cl = self.cl.borrow();
        t.caches = (self.cached.cache_apps, caches.iter().filter(|&&i| r.counted.get(i).copied().unwrap_or(false)).map(|&i| cl.cleanup.review_size(&r.findings[i], cl.recycle_on).0).sum());
        t
    }

    // ---- what a press does -------------------------------------------------------------------

    /// A press that changes the ticks or starts something: none does anything while a clean-up
    /// runs (the plan that runs is fixed; the ticks it leaves are its result's).
    fn changes_ticks(h: &Hit) -> bool {
        matches!(h, Hit::Tick(_) | Hit::TickAnyway(_) | Hit::GroupTick(..) | Hit::TickSafe | Hit::Untick | Hit::GoalTick | Hit::GoalOption(_) | Hit::Goal | Hit::Check | Hit::CleanOne | Hit::Review
            // a decision takes its finding and its ticks out of the report; an Undo brings it back
            | Hit::Keep | Hit::Later | Hit::StillUse | Hit::ManageLibrary | Hit::Undo(_) | Hit::ForgetLearning)
    }

    /// What shows around a clean-up result's rows in the pane: above them (this page's note,
    /// what the flow said) and in the box under them; None with no result showing.
    fn around_result(&self) -> Option<(Option<String>, Option<String>)> {
        let cl = self.cl.borrow();
        cl.cleanup.done().map(|_| (crate::flow_draw::said_with(self.note.as_deref(), cl.flow.said.as_deref()), self.note_below.clone()))
    }

    /// A press taken (its release on the same thing): what it does. True when the page changed.
    /// One that changed what shows above a result's rows moved them under the pointer, and so
    /// may one that took the box under them away (the pane scrolled to its end): the rest of its
    /// click sequence is swallowed (`flow.rows_moved`, as on the Cleaners tab).
    pub fn act(&mut self, hit: &Hit) -> bool {
        let above = self.around_result();
        let changed = self.act_now(hit);
        let now = self.around_result();
        if above.is_some() && now.is_some() && above != now {
            self.cl.borrow_mut().flow.rows_moved = true;
        }
        changed
    }

    fn act_now(&mut self, hit: &Hit) -> bool {
        // a note shows above the result's rows: Put back keeps it, so nothing moves under the
        // pointer (round 10)
        if !matches!(hit, Hit::Flow(FlowHit::RegBack(_))) {
            self.note = None;
            self.note_below = None;
        }
        if let Some(why) = self.frozen().filter(|_| Self::changes_ticks(hit)) {
            self.note = Some(why.into());
            self.touch();
            return true;
        }
        match hit.clone() {
            Hit::Why(why) => self.note = Some(why),
            Hit::Rail(Entry::Caches) => {
                // the same caches are ticked in one place only: the Cleaners tab
                self.want_tab = Some(crate::page::CLEANERS_TAB);
                return true;
            }
            Hit::Rail(e) => {
                if self.entry != e {
                    self.entry = e;
                    self.list_scroll = 0.0;
                    self.folded.remove(&Group::Build);
                    if e == Entry::All {
                        self.folded.insert(Group::Build);
                    }
                }
            }
            Hit::Check => {
                if !self.analysing() && !self.scanning {
                    self.start_analysis();
                }
            }
            Hit::Row(p) => {
                self.sel = if self.sel.as_ref() == Some(&p) { None } else { Some(p) };
                self.side_scroll = 0.0;
                self.show_command = false;
                self.ask = false;
            }
            Hit::Tick(k) => {
                // by the finding's identity, in the report on show
                let Some(i) = self.finding_at(&k) else { return false };
                if !self.tickable(i) {
                    return false;
                }
                self.cl.borrow_mut().cleanup.toggle(k);
            }
            Hit::GroupTick(g, shown) => self.tick_group(g, &shown),
            Hit::Fold(g) => {
                if !self.folded.remove(&g) {
                    self.folded.insert(g);
                }
            }
            Hit::PaneDetails => { self.ask = false; self.ai.hide_input(); self.side_scroll = 0.0; }
            Hit::PaneAsk => { self.ask = true; self.side_scroll = 0.0; }
            Hit::Ai(hit) => self.ai_action(hit),
            Hit::RuleProposal(decision) => {
                self.note = Some(self.cl.borrow_mut().review_ai_proposal(&decision));
            }
            Hit::CleanOne => {
                if !self.owed_before_cleaning() {
                    self.review_one();
                }
            }
            Hit::ShowCommand => self.show_command = !self.show_command,
            Hit::Uncompress(path) => self.uncompress_ask(&path),
            Hit::Forget(path) => self.forget(&path),
            Hit::Keep | Hit::StillUse => self.decide_picked(sprawl_advisor::memory::Verdict::Keep),
            Hit::Later => self.decide_picked(sprawl_advisor::memory::Verdict::Later),
            Hit::ManageLibrary => self.manage_library(),
            Hit::Undo(k) => self.undo_kept(&k),
            Hit::ForgetLearning => self.forget_learning(),
            Hit::CopyMcpSetup => self.copy_mcp_setup(mdshared_ui::platform::set_clipboard_text),
            Hit::KeptShow => self.show_kept = !self.show_kept,
            Hit::MemShow => self.show_memory = !self.show_memory,
            Hit::QuietShow => self.show_quiet = !self.show_quiet,
            Hit::Pref => self.focus_pref(),
            Hit::PrefAdd => self.add_pref(),
            Hit::ForgetPref(i, text) => self.forget_pref(i, &text),
            Hit::ForgetLabel(i, pattern) => self.forget_label(i, &pattern),
            Hit::RestartAdmin => {
                self.want_restart = true;
                return false;
            }
            Hit::Explorer => {
                if let Some(path) = self.sel_path() {
                    show_in_explorer(&path);
                }
                return false;
            }
            Hit::Uninstall(pick, handoff) => {
                if self.ask || self.sealed() || self.sel.as_ref() != Some(&pick) || self.uninstall_action().as_ref() != Some(&handoff) {
                    return false;
                }
                if let Some(report) = &self.report {
                    self.note = handoff.run(report, self.owner, self.question, self.uninstall_io);
                }
            }
            Hit::Delete => {
                // only while the picked finding offers it, by the report on show
                self.want_delete = self.direct_delete_target();
                return false;
            }
            Hit::TickSafe => {
                let (safe, _) = self.safe();
                self.cl.borrow_mut().cleanup.select_safe(safe);
            }
            Hit::Untick => self.cl.borrow_mut().cleanup.untick_all(),
            Hit::GoalTick => self.tick_goal(),
            Hit::Sort(sort) => {
                if self.sort != sort {
                    self.sort = sort;
                    self.rebuild_list();
                }
            }
            Hit::Show(only) => {
                if self.only != only {
                    self.only = only;
                    self.rebuild_list();
                }
            }
            Hit::SortMenu | Hit::ShowMenu | Hit::MoreMenu => self.open_dropdown(hit),
            Hit::TickAnyway(k) => self.tick_anyway(&k),
            Hit::CompareOptions => self.compare_options(),
            Hit::GoalHide => self.goal_options = false,
            Hit::GoalOption(kind) => self.tick_option(kind),
            Hit::FindDupes => self.start_dupes(),
            Hit::StopDupes => self.stop_dupes(),
            Hit::ShowInTree => self.show_in_tree(),
            Hit::GrowthShow(n) => {
                if let Some(n) = self.grew_node(n) {
                    self.want_map = Some(crate::tabs::MapAsk::Reveal(n));
                }
            }
            Hit::GrowthHistory => self.want_map = Some(crate::tabs::MapAsk::PlayHistory),
            Hit::GrowthTide => self.want_map = Some(crate::tabs::MapAsk::Tideline),
            Hit::GrowthPaint => self.want_map = Some(crate::tabs::MapAsk::PaintGrowth),
            Hit::Goal => self.focus_goal(),
            Hit::Review => {
                if !self.owed_before_cleaning() {
                    self.review();
                }
            }
            Hit::Flow(h) => self.flow_act(h),
            Hit::ListBar | Hit::SideBar | Hit::RailBar => return false,
        }
        self.touch();
        true
    }

    /// A group's tick, for the members it showed when it was drawn (`shown`) that can still be
    /// ticked: none of them ticked, all are ticked; else (a box that shows a mark) all are
    /// unticked. A member that came in a newer report is never ticked by it.
    fn tick_group(&mut self, g: Group, shown: &[String]) {
        let Some(s) = self.sections().iter().find(|s| s.group == g) else { return };
        let now = self.group_members(s);
        let keys: Vec<String> = shown.iter().filter(|k| now.contains(k)).cloned().collect();
        if keys.is_empty() {
            return;
        }
        let mut cl = self.cl.borrow_mut();
        if keys.iter().any(|k| cl.cleanup.ticked().contains(k)) {
            cl.cleanup.untick_many(keys);
        } else {
            cl.cleanup.tick_more(keys);
        }
    }

    /// What "Tick the safe ones" ticks here (what comes back by itself, from Sprawl's own rules,
    /// in the user's own profile, 1 MB or more), and what that frees. Never an application
    /// cache: those are the Cleaners tab's.
    pub fn safe(&self) -> (HashSet<String>, u64) {
        self.memo().safe.clone()
    }

    /// What "Tick the safe ones" frees (the bar's figure).
    pub fn safe_bytes(&self) -> u64 {
        self.memo().safe.1
    }

    /// What "Tick the safe ones" ticks and frees, now.
    fn safe_now(&self) -> (HashSet<String>, u64) {
        let Some(r) = self.report.as_ref() else { return (HashSet::new(), 0) };
        let caches: HashSet<String> = self.cached.caches.iter().filter_map(|&i| r.findings.get(i)).map(|f| key(&f.path)).collect();
        let safe: HashSet<String> = safe_ticks(&r.findings, &r.counted, &r.quiet).into_iter().filter(|k| !caches.contains(k)).collect();
        let cl = self.cl.borrow();
        let bytes = r.findings.iter().zip(&r.counted).filter(|(f, c)| **c && safe.contains(&key(&f.path))).map(|(f, _)| cl.cleanup.review_size(f, cl.recycle_on).0).sum();
        (safe, bytes)
    }

    /// "Tick" beside the goal: enough ticked for the GB asked (1.0.16's AdvSelGoal), never an
    /// application cache.
    fn tick_goal(&mut self) {
        if self.goal.text().trim().is_empty() {
            self.goal.field_mut().set_text(sprawl_shell::advisor_logic::GOAL_EXAMPLE);
        }
        let Some(need) = sprawl_shell::cleaners_rows::goal_bytes(self.goal.text()) else {
            self.note = Some("Type how many GB you need, like 20.".into());
            return;
        };
        let Some(r) = self.report.as_ref() else { return };
        let caches: HashSet<String> = self.cached.caches.iter().filter_map(|&i| r.findings.get(i)).map(|f| key(&f.path)).collect();
        let (ticked, got) = enough_ticks(&r.findings, &r.counted, &r.quiet, need, |f| goal_may_pick(f) && !caches.contains(&key(&f.path)));
        let size = crate::listing::size;
        let mut cl = self.cl.borrow_mut();
        cl.cleanup.select_enough(ticked);
        // what costs something to get back is named, so it isn't ticked unnoticed
        let amber: Vec<String> = cl.cleanup.ticked_findings(&r.findings, &r.counted).iter().filter(|(_, f)| f.risk == Risk::Amber).map(|(_, f)| f.title.clone()).collect();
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
    }

    /// The report as the flow takes it, with `bin_on` given (for a caller that holds the
    /// Cleaners page already).
    fn active_with(&self, bin_on: bool) -> Option<Active<'_>> {
        if self.blocked.is_some() {
            return None;
        }
        let (tree, report, began) = (self.analysed.as_ref()?, self.report.as_ref()?, self.began?);
        self.whole.as_ref().filter(|w| Arc::ptr_eq(w, tree))?;
        Some(Active { tree, volumes: &self.volumes, report, began, privacy_on: false, bin_on })
    }

    /// Review: the sheet over the page, for the ticks (1.0.16's AdvClean).
    fn review(&mut self) {
        self.goal_focused = false;
        let world = self.world();
        let count = self.counts_live();
        let opened = {
            let cl = self.cl.clone();
            let mut cl = cl.borrow_mut();
            if cl.cleanup.running().is_some() {
                return;
            }
            let Some(a) = self.active_with(cl.recycle_on) else { return };
            let cl = &mut *cl;
            clean_flow::sync(&mut cl.cleanup, Some(&a));
            let opened = clean_flow::open_review(&mut cl.cleanup, &a, &cl.memory, &mut cl.procs, &*world, count);
            if opened == clean_flow::Opened::Review {
                let shown = clean_flow::privacy_shown(&cl.cleanup, &a, &cl.memory, &*world);
                cl.flow.opened(Origin::Advisor, &a.tree.root_path, shown);
            }
            opened
        };
        self.opened(opened);
    }

    /// What a Review or a Clean up just this did: the rules changed since the report, so it
    /// is made again first (1.0.16's `owed_before_cleaning`).
    fn opened(&mut self, opened: clean_flow::Opened) {
        if opened == clean_flow::Opened::Owed {
            self.note = Some(clean_flow::OWED.into());
            self.start_analysis();
        }
    }

    /// The details' "Clean up just this...": the review of the picked finding alone (1.0.16's
    /// AdvRun), named by its identity.
    fn review_one(&mut self) {
        let Some(Pick::Finding(k)) = self.sel.clone() else { return };
        let Some(i) = self.finding_at(&k) else { return };
        if !self.tickable(i) {
            return;
        }
        let world = self.world();
        let count = self.counts_live();
        let opened = {
            let cl = self.cl.clone();
            let mut cl = cl.borrow_mut();
            if cl.cleanup.running().is_some() {
                return;
            }
            let Some(a) = self.active_with(cl.recycle_on) else { return };
            let cl = &mut *cl;
            clean_flow::sync(&mut cl.cleanup, Some(&a));
            let opened = clean_flow::open_one(&mut cl.cleanup, &a, &cl.memory, &k, &*world, count);
            if opened == clean_flow::Opened::Review {
                let shown = clean_flow::privacy_shown(&cl.cleanup, &a, &cl.memory, &*world);
                cl.flow.opened(Origin::Advisor, &a.tree.root_path, shown);
            }
            opened
        };
        self.opened(opened);
    }

    pub(super) fn review_scan_root(&self) -> Option<PathBuf> {
        if self.scanning || self.uncompress.is_some() {
            return None;
        }
        let active = self.active_with(false)?;
        sprawl_shell::commands_logic::current_scan(Some(active.tree)).filter(|root| root.is_absolute())
    }

    /// A press on the review sheet, the run's bar or the result. The result's Check again and
    /// Put back go to the page whose report the run came from.
    fn flow_act(&mut self, h: FlowHit) {
        if h == FlowHit::ScanAgain {
            if !self.sheet_open() {
                return;
            }
            let Some(root) = self.review_scan_root() else { return };
            let mut cl = self.cl.borrow_mut();
            if cl.flow.file_op {
                return;
            }
            cl.cleanup.discard_review_for_rescan();
            cl.flow.privacy_shown = Default::default();
            cl.flow.said = None;
            cl.flow.rows_moved = true;
            self.want_scan_again = Some((cl.flow.window_scan, root));
            return;
        }
        let origin = self.cl.borrow().flow.origin;
        if origin == Some(Origin::Cleaners) && matches!(h, FlowHit::PrivacyAgain | FlowHit::RegBack(_)) {
            // with the window's busy state as this tab's frame has it now (the hidden Cleaners
            // tab's is as it was last drawn)
            let busy = self.scanning || self.uncompress.is_some();
            self.cl.borrow_mut().flow_act_busy(h, busy);
            // the review opened again is the Cleaners tab's: it is shown there
            if self.cl.borrow().sheet_open() {
                self.want_tab = Some(crate::page::CLEANERS_TAB);
            }
            return;
        }
        let world = self.world();
        let busy = self.scanning || self.uncompress.is_some();
        let cl = self.cl.clone();
        let mut cl = cl.borrow_mut();
        let cl = &mut *cl;
        // the sheet over this page is for this page's report; the bar's result and Stop for
        // whichever page started the run
        let a = if origin == Some(Origin::Advisor) { self.active_with(cl.recycle_on) } else { None };
        if h == FlowHit::Run && a.is_none() {
            // the report the review was for is gone: nothing runs
            cl.flow.said = clean_flow::Refusal::Context.words();
            return;
        }
        let mut changed = false;
        let busy = busy || cl.flow.file_op;
        let hold = clean_flow::Hold { memory: &mut cl.memory, memory_error: cl.memory_error.as_deref(), recycle_on: cl.recycle_on, procs: &mut cl.procs, busy, memory_changed: &mut changed };
        let mut out = clean_flow::act(&mut cl.cleanup, &mut cl.flow, h, a.as_ref(), hold, &*world);
        if out.save_memory {
            cl.save_memory_now();
        }
        if out.started {
            cl.own_started.push((std::mem::take(&mut out.own), Instant::now()));
            keep_awake_while_running();
        }
        if out.again {
            self.start_analysis();
        }
    }

    /// Why the ticks are frozen now: a clean-up runs, or another file operation (an uncompress,
    /// on either tab); None when they aren't.
    pub fn frozen(&self) -> Option<&'static str> {
        let cl = self.cl.borrow();
        if cl.cleanup.running().is_some() {
            Some(WHY_RUNNING)
        } else if cl.flow.file_op || self.uncompress.is_some() {
            Some(WHY_FILE_OP)
        } else {
            None
        }
    }

    /// Something else runs: a clean-up, an uncompress, a scan (1.0.16's `file_op`, `job`).
    fn file_busy(&self) -> bool {
        let cl = self.cl.borrow();
        cl.cleanup.running().is_some() || cl.flow.file_op || self.uncompress.is_some() || self.scanning
    }

    /// A clean-up or an uncompress runs: no scan starts, the Windows menu doesn't open (1.0.16's
    /// `start` and `shell_menu`).
    pub fn file_op_running(&self) -> bool {
        let cl = self.cl.borrow();
        cl.cleanup.running().is_some() || cl.flow.file_op || self.uncompress.is_some()
    }

    /// Remembered's Uncompress (1.0.16's `uncompress_ask` and `uncompress_start`), of the record
    /// for folder `path`: not while anything else runs nor in a run that writes nothing; a
    /// folder under Program Files needs administrator; the folder is identified first and the
    /// question names it; the answer Uncompress runs it on exactly that folder, while the record
    /// is still the one asked about.
    pub fn uncompress_ask(&mut self, path: &str) {
        if self.file_busy() || self.sealed() {
            return;
        }
        let Some(c) = self.cl.borrow().memory.compressed.iter().find(|c| c.path == path).cloned() else { return };
        let path = PathBuf::from(&c.path);
        let pf = |v: &str| std::env::var_os(v).is_some_and(|d| sprawl_advisor::finding::within(&path, std::path::Path::new(&d)));
        if (pf("ProgramFiles") || pf("ProgramFiles(x86)")) && !sprawl_core::is_elevated() {
            self.note = Some("That folder needs administrator rights: restart Sprawl as administrator, then Uncompress.".into());
            return;
        }
        let reviewed = match sprawl_advisor::remedies::review_uncompress(&path) {
            Ok(r) => r,
            Err(e) => {
                self.note = Some(format!("Couldn't identify the folder to uncompress: {e}"));
                return;
            }
        };
        let text = format!("Every file in {} goes back to plain storage. That takes about {} more on the drive, and some minutes. Close the program first.", c.path, crate::listing::size(c.saved));
        if !(self.question)(self.owner, "Uncompress this folder?", &text, "Uncompress") {
            return;
        }
        self.uncompress_start(c, reviewed);
    }

    fn uncompress_start(&mut self, record: sprawl_advisor::memory::Compressed, reviewed: sprawl_advisor::remedies::ReviewedUndo) {
        if self.file_busy() || self.sealed() {
            return;
        }
        let (keep, current) = {
            let cl = self.cl.borrow();
            (cl.memory.kept_paths(), cl.memory.compressed.contains(&record))
        };
        if !current || sprawl_core::wof::Alg::parse(&record.alg).is_none() {
            self.note = Some("The compression record changed or is not recognised; nothing was run.".into());
            return;
        }
        let excluded = sprawl_advisor::exclusions::configured();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let result = sprawl_advisor::remedies::uncompress(&reviewed, &keep, &excluded);
            let _ = tx.send((result.is_ok(), result.err().unwrap_or_default()));
            crate::views_body::wake();
        });
        self.cl.borrow_mut().flow.file_op = true;
        self.uncompress = Some(Uncompressing { record, rx, status: "Checking and uncompressing exact files... this takes a few minutes on a big folder.".into() });
        self.touch();
    }

    /// Remembered's Forget, of the record for folder `path`: only the record goes, and only
    /// when Windows says the folder is not there (any other error, access denied included,
    /// keeps it); never while an uncompress runs, nor in a run that writes nothing.
    fn forget(&mut self, path: &str) {
        if self.uncompress.is_some() || self.sealed() || !folder_gone(path) {
            return;
        }
        let mut cl = self.cl.borrow_mut();
        let Some(i) = cl.memory.compressed.iter().position(|c| c.path == path) else { return };
        cl.memory.compressed.remove(i);
        cl.save_memory_now();
        // the list moved under the pointer: a double-click's second press forgets nothing more
        cl.flow.rows_moved = true;
    }

    /// An uncompress that ended takes its folder off the list (1.0.16's `uncompress_poll`).
    /// True when it ended.
    pub fn uncompress_poll(&mut self) -> bool {
        self.uncompress_take().is_some()
    }

    /// [`uncompress_poll`](Self::uncompress_poll): Some when it ended, with whether it finished.
    fn uncompress_take(&mut self) -> Option<bool> {
        let u = self.uncompress.as_ref()?;
        let (ok, msg) = match u.rx.try_recv() {
            Ok(v) => v,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => (false, "it stopped without an answer".into()),
        };
        let u = self.uncompress.take()?;
        let mut cl = self.cl.borrow_mut();
        cl.flow.file_op = false;
        if ok {
            cl.memory.compressed.retain(|current| current != &u.record);
            cl.save_memory_now();
        }
        drop(cl);
        self.say_unpressed(if ok { "Uncompressed: the files are stored as before.".into() } else { format!("Uncompress didn't finish: {msg}") });
        Some(ok)
    }

    /// Whether a clean-up's result shows in the pane, whichever tab's run it was.
    fn result_shows(&self) -> bool {
        self.cl.borrow().cleanup.done().is_some()
    }

    /// What was said last under a result that is gone (dismissed on either tab, a later one
    /// showing or none) is the bar's note now, where the next press clears it as before; never
    /// shown under a later result. Run before the page draws and before it is told something.
    pub fn note_after_result(&mut self) {
        let showing = {
            let cl = self.cl.borrow();
            cl.cleanup.done().map(|_| cl.cleanup.result_no())
        };
        if showing != Some(self.note_below_for) {
            if let Some(below) = self.note_below.take() {
                self.note = below.rsplit('\n').next().map(str::to_string);
            }
        }
    }

    /// The page is told `text` without a press of its own (follow-up 1 to PR 24): with a
    /// clean-up's result showing, it goes under the result's rows and the note above them stays
    /// as it was, so nothing moves under the pointer; otherwise it is the note.
    fn say_unpressed(&mut self, text: String) {
        self.note_after_result();
        if self.result_shows() {
            // after what the box says already: it never gets shorter without a press
            self.note_below = Some(crate::flow_draw::below_with(self.note_below.take(), &text));
            self.note_below_for = self.cl.borrow().cleanup.result_no();
        } else {
            self.note = Some(text);
            self.note_below = None;
        }
        self.touch();
    }

    /// An Uncompress a close was waiting for ended without finishing: the close is called off,
    /// and the window stays open with what went wrong (seen before Sprawl closes).
    fn stay_open_after_failed_uncompress(&mut self) {
        self.close_after_uncompress = false;
        self.note_after_result();
        // what went wrong, where [`say_unpressed`](Self::say_unpressed) put it: under a result,
        // the box's last line (what came before it stays, so the box never gets shorter)
        let why = if self.result_shows() {
            let below = self.note_below.take().unwrap_or_default();
            match below.rsplit_once('\n') {
                Some((before, last)) => {
                    self.note_below = Some(before.to_string());
                    Some(last.to_string())
                }
                None => Some(below),
            }
        } else {
            self.note.take()
        };
        let note = format!("{} {STAYED_OPEN_AFTER_UNCOMPRESS}", why.unwrap_or_default()).trim_start().to_string();
        // said by the window too, whichever tab is shown
        self.window_said = Some(note.clone());
        self.say_unpressed(note);
    }

    /// What the window says in its footer for this page, taken once ([`Body::take_said`]).
    pub fn take_said(&mut self) -> Option<String> {
        self.window_said.take()
    }

    /// The picked finding's path ("Show in Explorer").
    fn sel_path(&self) -> Option<PathBuf> {
        self.sel_finding().map(|(f, _)| f.path.clone())
    }

    /// The picked finding, by its identity in the report on show.
    pub fn sel_finding(&self) -> Option<(&Finding, Option<&str>)> {
        let r = self.report.as_ref()?;
        match self.row_of(self.sel.as_ref()?)? {
            Row::Finding(i) => r.findings.get(i).map(|f| (f, None)),
            Row::Held(i) => r.held.get(i).map(|(f, why)| (f, Some(why.as_str()))),
        }
    }

    pub fn uninstall_action(&self) -> Option<Handoff> {
        let (finding, held) = self.sel_finding()?;
        if held.is_some() {
            return None;
        }
        Handoff::for_finding(finding, self.report.as_ref()?, &self.uninstaller)
    }

    /// The clean-up's progress and end (whichever page started it), the report's arrival (on
    /// screen only), and what the window must do. Called on the window's wakes.
    pub fn background_poll(&mut self) -> Background {
        let mut b = Background { redraw: self.poll_analysis(), ..Background::default() };
        b.redraw |= self.poll_ai();
        b.redraw |= self.poll_extras();
        b.redraw |= self.poll_destinations();
        b.redraw |= self.poll_dupes();
        let ended = self.uncompress_take();
        b.redraw |= ended.is_some();
        // the close waited for the uncompress: it has ended and is taken in (its save queued,
        // which the window's close waits for). One that failed is shown, and the window stays.
        if self.close_after_uncompress && self.uncompress.is_none() {
            if ended == Some(false) {
                self.stay_open_after_failed_uncompress();
            } else {
                self.close_after_uncompress = false;
                b.close = true;
            }
        }
        let world = self.world();
        let count = self.counts_live();
        let mut cl = self.cl.borrow_mut();
        b.redraw |= cl.community_poll();
        b.redraw |= cl.poll_flow();
        // a count owed while the ticks are bound to the Advisor's report: made for it
        b.redraw |= self.make_owed_count(&mut cl, &*world, count);
        // what the clean-up changed, whichever page's poll took its end in, for the scan it ran on
        b.rescans = std::mem::take(&mut cl.flow.rescans);
        b.rescans_scan = cl.flow.run_scan;
        if cl.cleanup.running().is_none() {
            AWAKE.store(false, Ordering::SeqCst);
            // "Stop and close": the run is recorded as usual, then Sprawl closes, unless its
            // record couldn't be saved (the result then offers the text to copy)
            if self.close_after {
                drop(cl);
                b.close = self.closes_after_stop();
            }
        }
        b
    }

    /// The run stopped for a close has ended (and was recorded): true when the window closes
    /// now; when its record couldn't be saved it stays open and says so.
    fn closes_after_stop(&mut self) -> bool {
        self.close_after = false;
        let mut cl = self.cl.borrow_mut();
        if sprawl_shell::cleanup_logic::closes_after(cl.cleanup.done().and_then(|d| d.log.as_ref())) {
            return true;
        }
        cl.flow.said = Some("Sprawl stayed open: this clean-up's record couldn't be saved. Copy summary keeps what was removed.".into());
        false
    }

    /// The window is asked to close while a clean-up runs (1.0.16's `close_requested`): asked
    /// first, it is stopped after the item in hand and the window closes then ("Stop and
    /// close"); asked again meanwhile, the window may close at once ("Close anyway"), after a
    /// link being made has had its moment to finish (1.0.16's bounded `wait_for_publish`). True
    /// when the window stays open for now.
    ///
    /// An uncompress that finished but wasn't taken in yet is taken in first: its folder goes off
    /// Remembered and that save is queued, for the close to wait for with the rest.
    pub fn hold_close(&mut self, ask: &mut dyn FnMut(&str, &str, &str) -> bool) -> bool {
        // one that failed just now, not yet seen: shown, and the window stays open for it
        if self.uncompress_take() == Some(false) {
            self.stay_open_after_failed_uncompress();
            return true;
        }
        // an uncompress running: asked first ("Close when it has finished?", No the default,
        // which keeps the window as it was); yes, the window closes when it has ended. Asked
        // again meanwhile, it may close at once, the record left in Remembered.
        if self.uncompress.is_some() {
            if self.close_after_uncompress {
                let (title, text, button) = CLOSE_UNCOMPRESS;
                return !ask(title, text, button);
            }
            let (title, text, button) = CLOSE_AFTER_UNCOMPRESS;
            if ask(title, text, button) {
                self.close_after_uncompress = true;
                self.say_unpressed(CLOSING_AFTER_UNCOMPRESS.into());
            }
            return true;
        }
        if self.cl.borrow().cleanup.running().is_none() {
            return false;
        }
        if self.close_after {
            let (title, text, button) = CLOSE_NOW;
            if !ask(title, text, button) {
                return true;
            }
            // the run may have ended while the question was up: it is then recorded and the
            // window closes as after Stop and close, not after a blind wait
            if (self.poll_run)(&self.cl) {
                return !self.closes_after_stop();
            }
            (self.closing_wait)(std::time::Duration::from_secs(2));
            return false;
        }
        let (title, text, button) = CLOSE_STOP;
        if ask(title, text, button) {
            let mut cl = self.cl.borrow_mut();
            clean_flow::stop(&mut cl.cleanup);
            cl.flow.stop_pressed = true;
            cl.flow.said = Some("Stopping the clean-up after this item, then closing...".into());
            self.close_after = true;
        }
        true
    }

    // ---- events ----------------------------------------------------------------------------

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        self.geo.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| h.clone())
    }

    pub fn sheet_open(&self) -> bool {
        let cl = self.cl.borrow();
        cl.cleanup.is_reviewing() && cl.flow.origin == Some(Origin::Advisor) && cl.cleanup.running().is_none()
    }

    /// An event: what it did (changed, cursor, taken).
    pub fn handle(&mut self, event: &Event) -> (bool, Option<Cursor>, bool) {
        // an open dropdown list takes every event, whatever is under the pointer
        if let Some(took) = self.dropdown_event(event) {
            return took;
        }
        // the review sheet takes the wheel and the keys while it is open; its presses are hits
        if self.sheet_open() {
            match event {
                Event::Wheel { dy, .. } => {
                    let most = (self.geo.sheet_content - self.geo.sheet_list.h).max(0.0);
                    let mut cl = self.cl.borrow_mut();
                    cl.flow.sheet_scroll = (cl.flow.sheet_scroll - dy).clamp(0.0, most);
                    drop(cl);
                    self.touch();
                    return (true, None, true);
                }
                Event::Key(k) if k.name == Some(KeyName::Escape) => {
                    self.act(&Hit::Flow(FlowHit::Back));
                    return (true, None, true);
                }
                Event::Key(_) => return (false, None, true),
                Event::Press { clicks, button: Button::Left, .. } => {
                    // the click sequence that opened the review is swallowed (the second click of
                    // a double-click on Review), and so is a press before the sheet was drawn
                    let drawn = self.geo.sheet_gen;
                    self.press_sheet = self.cl.borrow_mut().flow.sheet_press(*clicks, drawn);
                    if self.press_sheet.is_none() {
                        self.armed.cancel();
                        return (false, None, true);
                    }
                }
                _ => {}
            }
        }
        match event {
            Event::PointerMove { x, y } => {
                self.pointer = (*x, *y);
                if let Some((which, grab)) = self.drag.clone() {
                    if which == Hit::Flow(FlowHit::SheetBar) {
                        if let Some((track, thumb)) = self.geo.sheet_bar {
                            let off = mdshared_ui::scroll::offset_for_thumb(track, thumb.h, y - grab, self.geo.sheet_content, self.geo.sheet_list.h);
                            self.cl.borrow_mut().flow.sheet_scroll = off;
                            self.touch();
                        }
                        return (true, None, true);
                    }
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
                let cursor = if matches!(h, Some(Hit::Goal | Hit::Pref)) { Some(Cursor::Text) } else { Some(Cursor::Default) };
                let changed = h != self.hover;
                self.hover = h;
                (changed, cursor, true)
            }
            Event::PointerLeave => (self.hover.take().is_some(), None, false),
            Event::Press { x, y, button: Button::Left, clicks } => {
                self.pointer = (*x, *y);
                // the rest of a double-click whose first press put back or forgot a row
                if self.cl.borrow_mut().flow.row_press(*clicks) {
                    self.armed.cancel();
                    return (false, None, true);
                }
                let h = self.hit_at(*x, *y);
                // the rest of a Put back's pointer sequence, decided at the press: what it said
                // moved the rows, so another part's button may be under the pointer
                if matches!(h, Some(Hit::Flow(FlowHit::RegBack(_)))) && self.cl.borrow_mut().flow.put_back_press(*clicks, Instant::now()) {
                    self.armed.cancel();
                    return (false, None, true);
                }
                self.goal_focused = h == Some(Hit::Goal) && self.cl.borrow().cleanup.running().is_none();
                self.pref_focused = h == Some(Hit::Pref);
                // a scroll bar's thumb, the sheet's included, is dragged
                let bar = match &h {
                    Some(Hit::ListBar) => self.geo.list_bar,
                    Some(Hit::RailBar) => self.geo.rail_bar,
                    Some(Hit::SideBar) => self.geo.side_bar,
                    Some(Hit::Flow(FlowHit::SheetBar)) => self.geo.sheet_bar,
                    _ => None,
                };
                if let (Some(which), Some((_, thumb))) = (h.clone(), bar) {
                    let grab = if thumb.contains(*x, *y) { *y - thumb.y } else { thumb.h / 2.0 };
                    self.drag = Some((which, grab));
                    return self.handle(&Event::PointerMove { x: *x, y: *y });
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
                let press_sheet = self.press_sheet.take();
                // places laid out for another report take no press
                if self.geo.gen != self.report.as_ref().map(|r| r.tree) {
                    return (true, None, true);
                }
                // These actions require a press that began on this sheet as it was drawn.
                if matches!(h, Hit::Flow(FlowHit::Run | FlowHit::ScanAgain))
                    && (!self.sheet_open() || !self.cl.borrow().flow.run_release_ok(press_sheet))
                {
                    return (true, None, true);
                }
                self.act(&h);
                (true, None, true)
            }
            Event::Wheel { dy, .. } => {
                let (x, y) = self.pointer;
                let step = -dy;
                let (offset, content, view) = if self.geo.side.contains(x, y) {
                    (&mut self.side_scroll, self.geo.side_content, self.geo.side)
                } else if self.geo.rail.contains(x, y) {
                    (&mut self.rail_scroll, self.geo.rail_content, self.geo.rail)
                } else {
                    (&mut self.list_scroll, self.geo.list_content, self.geo.list)
                };
                let next = (*offset + step).clamp(0.0, (content - view.h).max(0.0));
                let changed = next != *offset;
                if changed {
                    *offset = next;
                    self.touch();
                }
                (changed, None, true)
            }
            Event::Key(k) if self.goal_focused => {
                if k.name == Some(KeyName::Enter) {
                    self.act(&Hit::GoalTick);
                    return (true, None, true);
                }
                (false, None, false)
            }
            Event::Key(k) if self.pref_focused => {
                // a held Enter adds once (its repeats are the box's, and do nothing)
                if k.name == Some(KeyName::Enter) {
                    if !k.repeat {
                        self.act(&Hit::PrefAdd);
                    }
                    return (true, None, true);
                }
                (false, None, false)
            }
            _ => (false, None, false),
        }
    }

    /// A picture's run (`--advisor <step>`, repeatable): the steps, in order, after the scan's
    /// report is made on this thread. `entry:<all|safe|slow|own|admin|left|build|self|howto|know|
    /// unseen|held|growth|remembered>` picks a rail entry; `sel:<n>` picks the nth row of the list; `tick:<n>`
    /// presses its tick; `group:<name>` a group's tick; `safe` Tick the safe ones; `goal:<GB>`
    /// ticks enough for a goal; `review` opens the review sheet; `own-ok` ticks its box; `ask`
    /// shows the pane's Ask the AI; `run` and `done` show a clean-up running and its result as
    /// the bar and the pane draw them (made by hand: a picture's run never cleans anything).
    pub fn picture_steps(&mut self, steps: &[String]) -> Result<(), String> {
        self.picture = true;
        self.cl.borrow_mut().picture = true;
        if self.report.is_none() {
            self.start_analysis();
            self.poll_analysis();
        }
        if self.report.is_none() {
            return Err("the scan's report couldn't be made".into());
        }
        let group = |name: &str| -> Result<Group, String> {
            Ok(match name {
                "safe" => Group::Safe,
                "slow" => Group::Slow,
                "own" => Group::Own,
                "admin" => Group::Admin,
                "left" => Group::Left,
                "build" => Group::Build,
                "self" => Group::Uninstall,
                "howto" => Group::Howto,
                "know" => Group::Know,
                "unseen" => Group::Unseen,
                "held" => Group::Held,
                other => return Err(format!("no group {other}")),
            })
        };
        let rows = |pg: &AdvisorPage| -> Vec<Row> { pg.shown_sections().into_iter().filter(|s| !pg.folded.contains(&s.group)).flat_map(|s| s.rows.iter().copied()).collect() };
        for s in steps {
            let (what, arg) = s.split_once(':').unwrap_or((s.as_str(), ""));
            match what {
                "entry" => {
                    let e = match arg {
                        "all" => Entry::All,
                        "remembered" => Entry::Remembered,
                        "growth" => Entry::Growth,
                        _ => Entry::Group(group(arg)?),
                    };
                    self.act(&Hit::Rail(e));
                }
                "sel" | "tick" => {
                    let n: usize = arg.parse().map_err(|_| format!("{s}: a number"))?;
                    let row = *rows(self).get(n).ok_or_else(|| format!("no row {n}"))?;
                    let pick = self.pick_of(row).ok_or_else(|| format!("no row {n}"))?;
                    match (what, pick) {
                        ("sel", pick) => {
                            self.act(&Hit::Row(pick));
                        }
                        ("tick", Pick::Finding(k)) => {
                            self.act(&Hit::Tick(k));
                        }
                        _ => return Err(format!("row {n} has no tick")),
                    }
                }
                "group" => {
                    let g = group(arg)?;
                    let shown = self.sections().iter().find(|s| s.group == g).map(|s| self.group_members(s)).unwrap_or_default();
                    self.act(&Hit::GroupTick(g, shown));
                }
                "sort" => {
                    let sort = match arg {
                        "recommended" => Sort::Recommended,
                        "size" => Sort::Size,
                        "risk" => Sort::Risk,
                        "owner" => Sort::Owner,
                        other => return Err(format!("no sort {other}")),
                    };
                    self.act(&Hit::Sort(sort));
                }
                "show" => {
                    let only = match arg {
                        "all" => Only::All,
                        "run" => Only::Runnable,
                        "own" => Only::Decide,
                        "compressed" => Only::Compressed,
                        other => return Err(format!("no show {other}")),
                    };
                    self.act(&Hit::Show(only));
                }
                // the second click on the nth row's box (`again:<n>` after `tick:<n>`'s first)
                "again" => {
                    let n: usize = arg.parse().map_err(|_| format!("{s}: a number"))?;
                    let row = *rows(self).get(n).ok_or_else(|| format!("no row {n}"))?;
                    let Some(Pick::Finding(k)) = self.pick_of(row) else { return Err(format!("row {n} has no tick")) };
                    self.act(&Hit::TickAnyway(k));
                }
                "compare" => {
                    self.goal.field_mut().set_text(arg);
                    self.act(&Hit::CompareOptions);
                    if !self.goal_options {
                        return Err("the options didn't open (a goal that is not a number?)".into());
                    }
                }
                "option" => {
                    let kind = match arg {
                        "green" => sprawl_advisor::goal::Kind::Green,
                        "cleanup" => sprawl_advisor::goal::Kind::Cleanup,
                        "compress" => sprawl_advisor::goal::Kind::Compression,
                        "move" => sprawl_advisor::goal::Kind::Moves,
                        other => return Err(format!("no option {other}")),
                    };
                    self.act(&Hit::GoalOption(kind));
                }
                // the duplicate search, run on this thread (a picture's run), its answer taken
                "dupes" => {
                    self.start_dupes();
                    self.poll_dupes();
                    if self.dupes_note.is_none() {
                        return Err("the duplicate search gave no answer".into());
                    }
                }
                // History's growth for this scan (the picture's LOCALAPPDATA holds the snapshots)
                "growth" => self.read_growth_now(),
                // the space a whole drive's scan can't see, worked out for C:\ as if the scan
                // were of it (a picture scans a fixture folder)
                "unseen" => self.read_unseen_now(),
                // a dropdown's list open, as a press on its field leaves it (after the layout)
                "open" => {
                    self.open_after_draw = Some(match arg {
                        "sort" => Hit::SortMenu,
                        "show" => Hit::ShowMenu,
                        "more" => Hit::MoreMenu,
                        other => return Err(format!("no dropdown {other}")),
                    });
                }
                "fold" => {
                    let g = group(arg)?;
                    self.act(&Hit::Fold(g));
                }
                "safe" => {
                    self.act(&Hit::TickSafe);
                }
                "goal" => {
                    self.goal.field_mut().set_text(arg);
                    self.act(&Hit::GoalTick);
                }
                "review" => {
                    self.act(&Hit::Review);
                    if !self.sheet_open() {
                        return Err("the review didn't open (nothing ticked?)".into());
                    }
                }
                "own-ok" => {
                    self.act(&Hit::Flow(FlowHit::OwnOk));
                }
                "ask" => {
                    self.act(&Hit::PaneAsk);
                }
                "run" => {
                    self.demo_run = Some(demo_run(self));
                    self.cl.borrow_mut().flow.started_at = Some(SystemTime::now() - std::time::Duration::from_secs(95));
                }
                "done" => demo_done(self),
                "apps" => self.picture_apps(arg)?,
                // Remembered's: a decision on the picked finding (a picture's memory is never
                // written), the folds open, a preference or a label remembered, what learning
                // keeps (`learned`), the nth listed row made one learning keeps out (`quiet:<n>`)
                "keep" => {
                    self.act(&Hit::Keep);
                }
                // the pane or the list scrolled to its end (the draw brings it back to the end)
                "pane-end" => self.side_scroll = 100_000.0,
                "list-end" => self.list_scroll = 100_000.0,
                "later" => {
                    self.act(&Hit::Later);
                }
                "kept" => {
                    self.act(&Hit::KeptShow);
                }
                "memory" => {
                    self.act(&Hit::MemShow);
                }
                "pref" => {
                    self.pref.field_mut().set_text(arg);
                    self.act(&Hit::PrefAdd);
                }
                "label" => {
                    let (pattern, label) = arg.split_once('=').ok_or_else(|| format!("{s}: label:<pattern>=<label>"))?;
                    self.cl.borrow_mut().memory.add_label(pattern, label, sprawl_advisor::memory::From::You)?;
                }
                "learned" => {
                    let mut cl = self.cl.borrow_mut();
                    let l = &mut cl.memory.learning;
                    l.rules.insert("dev.npm-cache".into(), sprawl_advisor::learning::Counts { cleaned: 3, skipped: 0 });
                    l.rules.insert("games.steam-shadercache".into(), sprawl_advisor::learning::Counts { cleaned: 0, skipped: 2 });
                    l.managed_libraries.push(PathBuf::from(r"D:\SteamLibrary\steamapps\common"));
                }
                "quiet" => {
                    let n: usize = arg.parse().map_err(|_| format!("{s}: a number"))?;
                    let row = *rows(self).get(n).ok_or_else(|| format!("no row {n}"))?;
                    let Some(Pick::Finding(k)) = self.pick_of(row) else { return Err(format!("row {n} is no finding")) };
                    if let Some(r) = self.report.as_mut() {
                        r.quiet.insert(k);
                    }
                    self.rebuild_list();
                    self.show_quiet = true;
                }
                _ => return Err(format!("no Advisor step {s}")),
            }
        }
        Ok(())
    }

    /// `apps:<name>=<folder>;...`: the programs of a picture's fixture, each owning the folder it
    /// names (a picture reads no installed programs), so the map's Owner colour has owners. The
    /// owners are worked out as the report's are, from the facts' own `owner_map`.
    fn picture_apps(&mut self, arg: &str) -> Result<(), String> {
        let apps = arg.split(';').filter(|x| !x.is_empty()).map(|x| {
            let (name, folder) = x.split_once('=').ok_or_else(|| format!("apps:{x}: <name>=<folder>"))?;
            Ok(sprawl_advisor::facts::App { name: name.into(), publisher: None, kind: sprawl_advisor::facts::AppKind::Installed, locations: vec![PathBuf::from(folder)], last_used: None, how_to_remove: String::new() })
        }).collect::<Result<Vec<_>, String>>()?;
        let tree = self.analysed.clone().ok_or("the scan has no report to give owners")?;
        let facts = sprawl_advisor::facts::Facts::from_apps(apps);
        let r = self.report.as_mut().ok_or("the scan has no report to give owners")?;
        r.owners = facts.owner_map(&tree);
        r.apps = facts.apps.iter().map(|a| a.name.clone()).collect();
        Ok(())
    }

    /// Takes the tab the window is asked to open.
    /// What the page hands the window after an event (`took`: the page used it): a tab to show,
    /// the direct Delete a press on "Delete..." asked for, or only whether it was used.
    pub fn handed_on(&mut self, took: bool) -> Took {
        if let Some(out) = self.ai_out.take() {
            return out;
        }
        if let Some(tab) = self.take_tab() {
            return Took::Tab(tab);
        }
        if let Some(ask) = self.take_map() {
            return Took::Map(ask);
        }
        if let Some((node, path)) = self.want_delete.take() {
            return Took::Delete { node, path };
        }
        if let Some((scan_id, root)) = self.want_scan_again.take() {
            return Took::ScanAgain { scan_id, root };
        }
        if std::mem::take(&mut self.want_restart) {
            return Took::RestartAdmin;
        }
        if took { Took::Used } else { Took::Unused }
    }

    pub fn take_tab(&mut self) -> Option<usize> {
        self.want_tab.take()
    }

    /// The ticks a restart as administrator carries over, sorted (the shared clean-up's keys).
    pub fn restart_ticks(&self) -> Vec<String> {
        let mut ticks: Vec<String> = self.cl.borrow().cleanup.ticked().iter().cloned().collect();
        ticks.sort();
        ticks
    }

    /// Why Restart as Administrator waits, while a clean-up or an uncompress runs (1.0.16's
    /// `admin_restart_refusal`: the restart ends this copy at once).
    pub fn restart_refusal(&self) -> Option<&'static str> {
        let cl = self.cl.borrow();
        sprawl_shell::elevate::admin_restart_refusal(cl.cleanup.running().is_some(), false, self.uncompress.is_some() || cl.flow.file_op, false)
    }

    /// The ticks a restart as administrator brought (`--tick`, `--ticks-left`): they wait for the
    /// first report of the new scan, which takes only those that can still be ticked.
    pub fn carry_over(&mut self, ticks: HashSet<String>, left: usize) {
        self.cl.borrow_mut().cleanup.carry_over(ticks, left);
    }

    /// The picked finding's direct "Delete..." (1.0.16's `direct_delete`): offered when its
    /// remedy doesn't run and it has a row in the scan; (that row's node, the finding's path).
    pub fn direct_delete_target(&self) -> Option<(usize, PathBuf)> {
        let r = self.report.as_ref()?;
        let Row::Finding(i) = self.row_of(self.sel.as_ref()?)? else { return None };
        let (f, &counted) = (r.findings.get(i)?, r.counted.get(i)?);
        let n = r.nodes.get(i).copied().flatten()?;
        sprawl_shell::manual_delete::advisor_offers(f, counted).then(|| (n, f.path.clone()))
    }
}

/// A picture's run: the ticks as a clean-up running through them would show them, the first
/// ones done, one running, the rest waiting (a picture never cleans: this is only drawn).
fn demo_run(pg: &AdvisorPage) -> RunView {
    use crate::clean_flow::{ItemLine, Mark};
    use sprawl_shell::cleanup_logic::outcome;
    let size = crate::listing::size;
    let Some(a) = pg.active() else { return RunView::default() };
    let cl = pg.cl.borrow();
    let picked = clean_flow::ticked(&cl.cleanup, &a);
    let n = picked.len();
    let mut freed = 0;
    let items = picked
        .iter()
        .enumerate()
        .map(|(k, (_, f))| {
            let (mark, state) = if k + 2 < n || (n <= 2 && k == 0) {
                freed += f.bytes;
                // 1.0.16's words for what went to the bin and what was deleted
                match outcome(f, cl.recycle_on) {
                    sprawl_shell::cleanup_logic::Fate::Bin => (Mark::Good, format!("{} to the Recycle Bin", size(f.bytes))),
                    _ => (Mark::Good, format!("Freed {}", size(f.bytes))),
                }
            } else if k + 2 == n || (n <= 2 && k == 1) {
                (Mark::Running, format!("Removing... {}", size(f.bytes / 3)))
            } else {
                (Mark::Waiting, "Waiting".into())
            };
            ItemLine { title: f.title.clone(), mark, state, fate: outcome(f, cl.recycle_on), privacy: false, freed: 0, recycled: 0 }
        })
        .collect();
    RunView { headline: format!("Cleaning up... {} freed so far", size(freed)), items }
}

/// A picture's run: the ticks' result as a finished clean-up would show it (only drawn).
fn demo_done(pg: &mut AdvisorPage) {
    use crate::clean_flow::{ItemLine, Mark};
    use sprawl_shell::cleanup_logic::{outcome, Done, Fate};
    let size = crate::listing::size;
    let Some(a) = pg.active() else { return };
    let cl = pg.cl.clone();
    let mut cl = cl.borrow_mut();
    let picked = clean_flow::ticked(&cl.cleanup, &a);
    let mut d = Done { summary: "== picture\r\n".into(), log: Some(Err("screenshot runs save nothing".into())), ..Done::default() };
    let mut lines = Vec::new();
    for (_, f) in &picked {
        let fate = outcome(f, cl.recycle_on);
        let (freed, recycled) = if fate == Fate::Bin { (0, f.bytes) } else { (f.bytes, 0) };
        d.freed += freed;
        d.recycled += recycled;
        if freed > 0 {
            d.items += 1;
            d.deleted_items += 1;
        }
        if recycled > 0 {
            d.recycled_items += 1;
        }
        if let Some(tip) = sprawl_advisor::prevention::for_finding(f) {
            if !d.prevention.contains(&tip) {
                d.prevention.push(tip);
            }
        }
        let state = if fate == Fate::Bin { format!("{} to the Recycle Bin", size(recycled)) } else { format!("Freed {}", size(freed)) };
        lines.push(ItemLine { title: f.title.clone(), mark: Mark::Good, state, fate, privacy: false, freed, recycled });
    }
    let now = SystemTime::now();
    cl.flow.started_at = Some(now - std::time::Duration::from_secs(217));
    cl.flow.ended_at = Some(now);
    cl.flow.lines = lines;
    cl.flow.free_after = pg.whole.as_ref().and_then(|t| sprawl_advisor::hidden::free_space(&t.root_path)).map(|(_, f)| f);
    // what ran is no longer ticked
    cl.cleanup.untick_many(picked.iter().map(|(_, f)| key(&f.path)));
    cl.cleanup.set_done(Some(d));
}

/// The folder of a remembered compression is not there: Windows says "not found" (any other
/// error, access denied included, is not "gone").
pub fn folder_gone(path: &str) -> bool {
    matches!(std::fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// The summary's numbers: (rows, bytes) of each group, and the caches counted on Cleaners.
#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub struct Totals {
    pub safe: (usize, u64),
    pub slow: (usize, u64),
    pub own: (usize, u64),
    pub admin: (usize, u64),
    pub left: (usize, u64),
    pub build: (usize, u64),
    pub uninstall: (usize, u64),
    pub howto: (usize, u64),
    pub know: (usize, u64),
    pub held: usize,
    pub caches: (usize, u64),
}

impl Totals {
    /// What Sprawl can clean as counted at the top: safe, slow and own files (what needs
    /// administrator, the caches and build outputs are named apart).
    pub fn can_clean(&self) -> u64 {
        self.safe.1 + self.slow.1 + self.own.1
    }
}

fn show_in_explorer(path: &std::path::Path) {
    let exe = std::env::var_os("SystemRoot").map(|w| PathBuf::from(w).join("explorer.exe")).unwrap_or_else(|| "explorer.exe".into());
    let mut arg = std::ffi::OsString::from("/select,");
    arg.push(path.as_os_str());
    let _ = std::process::Command::new(exe).arg(arg).spawn();
}

/// The window's scan as the Advisor takes it: the whole scan, when it began, whether a scan
/// reads, and whether a filter is on (its view on screen, or a new scan held for its view: the
/// window says so, as it is never told by a missing view).
fn frame_scan<'a>(f: &Frame<'a>) -> (Option<&'a Arc<Tree>>, Option<SystemTime>, bool, bool) {
    (f.whole, f.began, f.scanning, f.filtered)
}

impl AdvisorPage {
    /// What every draw and event does first: the scan taken in, the tab marked as shown, what
    /// came back from the workers taken (a report only now that the tab shows), and a report
    /// owed after a Put back made again.
    fn settle_shown(&mut self, f: &Frame) -> bool {
        self.visible = true;
        self.cl.borrow_mut().community_visit();
        let (whole, began, scanning, filtered) = frame_scan(f);
        if self.volumes != f.volumes {
            self.volumes = f.volumes.to_vec();
        }
        self.scan(whole, began, scanning, filtered);
        self.cl.borrow_mut().flow.window_scan = f.scan_id;
        let mut changed = self.poll_analysis();
        changed |= self.poll_extras();
        changed |= self.poll_destinations();
        changed |= self.poll_dupes();
        if std::mem::take(&mut self.cl.borrow_mut().flow.remake_advisor) && !self.picture {
            self.start_analysis();
            changed = true;
        }
        changed |= self.recheck_if_owed();
        let world = self.world();
        let count = self.counts_live();
        let cl = self.cl.clone();
        let mut cl = cl.borrow_mut();
        changed |= cl.poll_flow();
        // a count owed for this report is made on the window's draws and events too, not only
        // on a worker's wake
        changed | self.make_owed_count(&mut cl, &*world, count)
    }
}

impl Body for AdvisorPage {
    fn restart_refusal(&self) -> Option<&'static str> {
        AdvisorPage::restart_refusal(self)
    }

    fn restart_ticks(&self) -> Option<Vec<String>> {
        Some(AdvisorPage::restart_ticks(self))
    }

    fn carry_over(&mut self, ticks: HashSet<String>, left: usize) {
        AdvisorPage::carry_over(self, ticks, left);
    }

    fn map_advice(&self) -> Option<(&Arc<Tree>, &Report)> {
        Some((self.analysed.as_ref()?, self.report.as_ref()?))
    }

    fn program_folders_changed(&mut self) -> bool {
        if self.sheet_open() {
            self.flow_act(FlowHit::Back);
        }
        self.report = None;
        self.analysed = None;
        self.cached = Cached::default();
        self.forget_rows();
        if let Some(a) = self.analysing.take() { a.progress.cancel(); }
        if let Some(extras) = self.extras.take() { extras.progress.cancel(); }
        if !self.scanning { self.start_analysis(); }
        self.touch();
        true
    }

    fn publish_mcp(&mut self, bridge: &mut crate::mcp_bridge::Bridge, display: &crate::mcp_bridge::Display<'_>) {
        self.mcp_live = true;
        self.scan(display.tree, display.began, display.scanning, display.filtered);
        let mut cl = self.cl.borrow_mut();
        let own = use_cleaners_read(display, cl.own.is_some(), || cl.roots_all().0);
        let (tree, began, report) = if own {
            match &cl.own {
                Some(own) => (Some(&own.tree), Some(own.began), Some(&own.report)),
                None => (None, None, None),
            }
        } else {
            let report = self.map_advice().filter(|(source, _)| {
                !display.scanning && !self.analysing() && self.blocked.is_none()
                    && display.tree.is_some_and(|tree| Arc::ptr_eq(source, tree))
            }).map(|(_, report)| report);
            (display.tree, display.began, report)
        };
        let memory_revision = cl.mcp_memory_revision();
        let revision = if own { cl.mcp_report_revision() } else { self.report_revision };
        let report = report.map(|r| {
            let cleaners = bridge.cleaners_revision(&cl.cleanup, cl.recycle_on, memory_revision);
            (r, crate::mcp_bridge::ReportStamp { generation: r.tree, advisor: revision, cleaners })
        });
        let memory = cl.memory_loaded().then_some((&cl.memory, (memory_revision, 0)));
        bridge.publish(display, tree, began, report, |r| crate::mcp_bridge::cleaners_text(tree.expect("a report has a source"), r, &cl), memory);
    }

    fn take_own_deletes(&mut self) -> Vec<(Vec<String>, std::time::Instant)> {
        self.cl.try_borrow_mut().map(|mut cl| std::mem::take(&mut cl.own_started)).unwrap_or_default()
    }

    fn jobs(&self, running: &mut sprawl_shell::jobs::Running) {
        running.check |= self.analysing();
        // the clean-up and the cleaners' read are the shared page's
        if let Ok(cl) = self.cl.try_borrow() {
            cl.jobs_of(running);
        }
    }

    fn box_has_keyboard(&self) -> bool {
        // its goal box draws its own caret (no `typing`), and takes the keys as `event` does
        (self.ai.focused || self.goal_focused || self.pref_focused) && !self.sheet_open()
    }

    fn typing(&self) -> Option<Rect> {
        self.ai.typing().filter(|_| self.ask && !self.sheet_open())
    }

    fn ime_rect(&self) -> Option<Rect> {
        self.typing().and_then(|_| self.ai.ime_rect())
    }

    fn caret(&mut self, anim: &mut mdshared_ui::anim::Animator, blink: Option<std::time::Duration>, focused: bool) -> bool {
        self.ai.caret(anim, blink, focused)
    }

    fn owns_timer(&self, name: &str) -> bool { name == ask_ai::TIMER }

    fn timer(&mut self, cx: &mut Cx<'_, crate::Msg>, name: &str) -> bool {
        name == ask_ai::TIMER && self.ai.timer(cx)
    }

    fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame) {
        self.settle_shown(f);
        self.bind_shown();
        crate::advisor_draw::draw(self, p, pane, f);
    }

    fn event(&mut self, cx: &mut Cx<'_, crate::Msg>, event: &Event, _pane: Rect, f: &Frame) -> Took {
        // the window a question this event asks is modal to
        self.owner = crate::winicon::hwnd(cx.window());
        if self.settle_shown(f) {
            cx.request_redraw_all();
        }
        if self.ask && !self.sheet_open() {
            if let Some(send) = self.ai.input_event(cx, event, f.focused) {
                self.goal_focused = false;
                self.pref_focused = false;
                if send { self.ai_action(ask_ai::Hit::Send); }
                self.touch();
                cx.request_redraw_all();
                return self.handed_on(true);
            }
        }
        if matches!(event, Event::Press { .. }) { self.ai.focused = false; }
        // the goal box has its own keys and caret while it has the keyboard, and a press on it
        let on_box = matches!(event, Event::Press { x, y, .. } if self.geo.goal.contains(*x, *y));
        let enter = matches!(event, Event::Key(k) if k.name == Some(KeyName::Enter));
        let escape = matches!(event, Event::Key(k) if k.name == Some(KeyName::Escape));
        if !self.sheet_open() && (self.goal_focused || on_box) && !enter && !(escape && self.goal_focused) {
            let goal = self.geo.goal;
            match self.goal.on_event(cx, &mut self.goal_input, goal, self.goal_focused, event) {
                FieldOutcome::Unused => {}
                FieldOutcome::Focus => {
                    self.focus_goal();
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
        // Remembered's preference box likewise
        let on_pref = matches!(event, Event::Press { x, y, .. } if self.geo.pref.contains(*x, *y));
        if !self.sheet_open() && (self.pref_focused || on_pref) && !enter && !(escape && self.pref_focused) {
            let pref = self.geo.pref;
            match self.pref.on_event(cx, &mut self.pref_input, pref, self.pref_focused, event) {
                FieldOutcome::Unused => {}
                FieldOutcome::Focus => {
                    self.focus_pref();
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
        if escape && self.pref_focused {
            self.pref_focused = false;
            self.touch();
            cx.request_redraw_all();
            return Took::Used;
        }
        let (side, rail, list) = (self.side_scroll, self.rail_scroll, self.list_scroll);
        let (changed, cursor, took) = self.handle(event);
        if let Some(c) = cursor {
            cx.set_cursor(c);
        }
        if changed {
            if matches!(event, Event::Wheel { .. } | Event::PointerMove { .. }) && !self.sheet_open() && !self.menu_open() {
                if side != self.side_scroll {
                    cx.request_redraw(self.geo.side);
                } else if rail != self.rail_scroll {
                    cx.request_redraw(self.geo.rail);
                } else if list != self.list_scroll {
                    cx.request_redraw(self.geo.list);
                } else {
                    cx.request_redraw_all();
                }
            } else {
                cx.request_redraw_all();
            }
        }
        self.handed_on(took)
    }

    fn leave(&mut self) {
        self.hide();
        self.ai.cancel();
        self.visible = false;
        self.goal_focused = false;
        self.pref_focused = false;
    }

    fn hide(&mut self) {
        self.ai.hide_input();
        self.sort_dd.close();
        self.show_dd.close();
        self.more_dd.close();
        self.armed.cancel();
        self.press_sheet = None;
        self.drag = None;
        self.hover = None;
        self.touch();
    }

    fn let_go(&mut self) {
        self.armed.cancel();
        self.drag = None;
    }

    fn apply_settings(&mut self, settings: &Settings) {
        // Settings > Cleaning, "Send my own files to the Recycle Bin", is the Cleaners page's
        self.cl.borrow_mut().recycle_on = settings.bool("recycleOwn") != Some(false);
        self.uninstaller = settings.get("uninstaller").unwrap_or_default().to_owned();
        self.touch();
    }

    fn stamp(&self) -> u64 {
        let cl = self.cl.borrow();
        self.rev.wrapping_mul(1_000_003).wrapping_add(cl.stamp()).wrapping_add(run_stamp(&cl))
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
        self.report.as_ref().map(|_| self.all_sections().iter().filter(|s| s.group.tickable() || s.group == Group::Admin).map(|s| s.rows.len() as u64).sum())
    }

    fn picture(&mut self, s: &Picture, _pane: Rect, f: &Frame) -> Result<Option<Took>, String> {
        self.visible = true;
        let (whole, began, scanning, filtered) = frame_scan(f);
        self.scan(whole, began, scanning, filtered);
        // a picture's run: the report made on this thread, then the steps asked for
        if self.whole.is_some() {
            self.picture_history = s.history.clone();
            self.picture_steps(&s.advisor)?;
        }
        Ok(None)
    }

    fn background(&mut self) -> Background {
        self.background_poll()
    }

    fn show_growth(&mut self) {
        self.act(&Hit::Rail(Entry::Growth));
    }

    fn show_ai_proposals(&mut self) {
        self.act(&Hit::Rail(Entry::Remembered));
        self.list_scroll = 0.0;
    }

    fn shows_ai_proposals(&self) -> bool {
        self.entry == Entry::Remembered
    }

    fn clear_ai_conversation(&mut self) {
        self.ai.clear();
        self.ai_finding_keys.clear();
        self.touch();
    }

    fn ai_settings_changed(&mut self) {
        self.ai.cancel();
        self.touch();
    }

    fn menu_open(&self) -> bool {
        self.dropdown_open() || self.ai.input.menu_open()
    }

    fn menu_bounds(&self) -> Option<Rect> {
        self.ai.input.edit_menu_bounds().or_else(|| self.dropdown_bounds())
    }

    fn paint_menu(&mut self, p: &mut Painter, w: f32, h: f32, f: &Frame) {
        let (pal, area) = (*f.pal, Rect::new(0.0, 0.0, w, h));
        use crate::theme_style::dropdown::draw_menu;
        use mdshared_ui::anim::Id;
        draw_menu(p, &pal, &mut self.sort_dd, area, Id::new("Advisor sort"));
        draw_menu(p, &pal, &mut self.show_dd, area, Id::new("Advisor show"));
        draw_menu(p, &pal, &mut self.more_dd, area, Id::new("Advisor more"));
        crate::theme_style::field_menus(p, &pal, &mut self.ai.input, area, Id::new("Advisor Ask the AI edit menu"));
    }

    fn take_said(&mut self) -> Option<String> {
        AdvisorPage::take_said(self)
    }

    fn hold_close(&mut self, ask: &mut dyn FnMut(&str, &str, &str) -> bool) -> bool {
        AdvisorPage::hold_close(self, ask)
    }

    fn file_op_running(&self) -> bool {
        AdvisorPage::file_op_running(self)
    }

    fn put_back_busy(&self) -> sprawl_shell::reg_backups::Busy {
        let cl = self.cl.borrow();
        sprawl_shell::reg_backups::Busy { cleanup: cl.cleanup.running().is_some(), file_op: cl.flow.file_op || self.uncompress.is_some(), ..Default::default() }
    }

    fn sheet_open(&self) -> bool {
        AdvisorPage::sheet_open(self)
    }
}

pub(crate) fn scan_covers_cleaners(tree: Option<&Arc<Tree>>, roots: impl FnOnce() -> Vec<PathBuf>) -> bool {
    use sprawl_shell::search_places::{current_roots, norm, within};
    let Some(tree) = tree.filter(|tree| tree.method != sprawl_core::ScanMethod::Csv) else { return false };
    let tops = current_roots(Some(tree));
    roots().iter().all(|path| {
        let path = norm(path);
        tops.iter().any(|top| within(&path, top))
    })
}

fn use_cleaners_read(display: &crate::mcp_bridge::Display<'_>, has_own: bool, roots: impl FnOnce() -> Vec<PathBuf>) -> bool {
    display.cleaners && if display.scanning {
        has_own
    } else {
        display.filtered || !scan_covers_cleaners(display.tree, roots)
    }
}

/// The flow polled now: a run that ended taken in (tallied, its record written, the memory
/// saved). True when no run is left.
fn poll_run_now(cl: &Shared) -> bool {
    let mut cl = cl.borrow_mut();
    cl.poll_flow();
    cl.cleanup.running().is_none()
}

/// How far a running clean-up has gone (its bar and pane draw it), and its result.
fn run_stamp(cl: &CleanersPage) -> u64 {
    let moving = cl.cleanup.running().map_or(0, |r| r.items().iter().map(|it| match it.state {
        sprawl_shell::cleanup_logic::ItemState::Running(f) => f,
        sprawl_shell::cleanup_logic::ItemState::Done(_) => 1,
        _ => 0,
    }).sum::<u64>());
    moving.wrapping_add(cl.cleanup.done().map_or(0, |d| d.freed.wrapping_add(d.registry.len() as u64)))
}

/// The Cleaners tab's body: the page the Advisor holds too.
pub struct CleanersTab(pub Shared);

impl Body for CleanersTab {
    fn part_map_lens(&self, tree: &Arc<Tree>) -> Option<Arc<Vec<u8>>> {
        self.0.borrow().part_map_lens(tree)
    }

    fn ai_settings_changed(&mut self) {
        self.0.borrow_mut().ai_settings_changed();
    }
    fn ai_notes(&mut self) -> Option<usize> {
        let mut cl = self.0.borrow_mut();
        cl.memory_ready().then(|| cl.memory.model_notes())
    }

    fn forget_ai_notes(&mut self) -> Option<Result<usize, String>> {
        Some(self.0.borrow_mut().forget_ai_notes())
    }

    fn clear_ai_conversation(&mut self) {
        self.0.borrow_mut().clear_ai_conversation();
    }
    fn show_ai_proposals(&mut self) {
        let mut cl = self.0.borrow_mut();
        cl.act(&crate::cleaners_page::Hit::Rail(crate::cleaners_page::Entry::Proposed));
        cl.list_scroll = 0.0;
    }

    fn shows_ai_proposals(&self) -> bool {
        self.0.borrow().entry == crate::cleaners_page::Entry::Proposed
    }

    fn community_status(&mut self) -> Option<String> {
        self.0.borrow_mut().community_status()
    }

    fn restart_refusal(&self) -> Option<&'static str> {
        let cl = self.0.borrow();
        sprawl_shell::elevate::admin_restart_refusal(cl.cleanup.running().is_some(), false, cl.flow.file_op, false)
    }

    fn take_own_deletes(&mut self) -> Vec<(Vec<String>, std::time::Instant)> {
        self.0.try_borrow_mut().map(|mut cl| std::mem::take(&mut cl.own_started)).unwrap_or_default()
    }

    fn jobs(&self, running: &mut sprawl_shell::jobs::Running) {
        if let Ok(cl) = self.0.try_borrow() {
            cl.jobs_of(running);
        }
    }

    fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame) {
        self.0.borrow_mut().paint(p, pane, f);
    }

    /// The window closes: the memory saves in flight or queued, the Advisor's (a clean-up's
    /// record of what it did, an uncompress's) and the Cleaners tab's, are one queue, the shared
    /// page's: waited for, bounded, and a failure said.
    fn flush_memory(&mut self, limit: std::time::Duration) -> Result<(), String> {
        crate::tabs::Body::flush_memory(&mut *self.0.borrow_mut(), limit)
    }

    fn event(&mut self, cx: &mut Cx<'_, crate::Msg>, event: &Event, pane: Rect, f: &Frame) -> Took {
        let took = self.0.borrow_mut().event(cx, event, pane, f);
        if self.0.borrow().cleanup.running().is_some() {
            keep_awake_while_running();
        }
        took
    }

    fn leave(&mut self) {
        self.0.borrow_mut().leave();
    }

    fn hide(&mut self) {
        self.0.borrow_mut().hide();
    }

    fn let_go(&mut self) {
        self.0.borrow_mut().let_go();
    }

    fn apply_settings(&mut self, settings: &Settings) {
        self.0.borrow_mut().apply_settings(settings);
    }

    fn stamp(&self) -> u64 {
        let cl = self.0.borrow();
        cl.stamp().wrapping_add(run_stamp(&cl))
    }

    fn hides_footer(&self) -> bool {
        true
    }

    fn show_said(&mut self, said: Option<&str>) {
        self.0.borrow_mut().show_said(said);
    }

    fn count(&self) -> Option<u64> {
        self.0.borrow().count()
    }

    fn picture(&mut self, s: &Picture, pane: Rect, f: &Frame) -> Result<Option<Took>, String> {
        self.0.borrow_mut().picture(s, pane, f)
    }

    fn settle(&mut self) -> bool {
        // a read that came back while the tab is away waits until it shows: taken now, it would
        // bind the shared ticks to it under the Advisor's review
        let mut cl = self.0.borrow_mut();
        if !cl.is_visible() {
            return false;
        }
        cl.settle()
    }

    fn file_op_running(&self) -> bool {
        let cl = self.0.borrow();
        cl.cleanup.running().is_some() || cl.flow.file_op
    }

    fn put_back_busy(&self) -> sprawl_shell::reg_backups::Busy {
        let cl = self.0.borrow();
        sprawl_shell::reg_backups::Busy { cleanup: cl.cleanup.running().is_some(), file_op: cl.flow.file_op, ..Default::default() }
    }

    fn registry_writes(&self) -> Option<bool> {
        Some(self.0.borrow().registry_writes())
    }

    fn registry_put_back(&mut self, offer: &sprawl_shell::reg_backups::Offer, busy: Option<&str>) -> Option<sprawl_shell::reg_backups::Answer> {
        Some(self.0.borrow_mut().settings_put_back(offer, busy))
    }

    fn kept_paths(&self) -> Option<Vec<PathBuf>> {
        Some(self.0.borrow().memory.kept_paths())
    }

    fn set_file_op(&mut self, on: bool) {
        self.0.borrow_mut().flow.file_op = on;
    }

    fn reads_folders(&self) -> bool {
        self.0.borrow().reading().is_some()
    }

    fn keep_list(&mut self) -> Option<Vec<PathBuf>> {
        let mut cl = self.0.borrow_mut();
        cl.memory_ready().then(|| cl.memory.kept_paths())
    }

    fn keep_edit(&mut self, edit: &crate::tabs::KeepEdit) -> Option<(String, bool)> {
        let mut cl = self.0.borrow_mut();
        Some(match edit {
            crate::tabs::KeepEdit::Add(typed) => cl.keep_add(typed),
            crate::tabs::KeepEdit::Remove(path) => cl.keep_remove(path),
        })
    }

    fn sheet_open(&self) -> bool {
        self.0.borrow().sheet_open()
    }

    fn menu_open(&self) -> bool {
        self.0.borrow().menu_open()
    }

    fn menu_bounds(&self) -> Option<Rect> {
        self.0.borrow().menu_bounds()
    }

    fn paint_menu(&mut self, p: &mut Painter, w: f32, h: f32, f: &Frame) {
        self.0.borrow_mut().paint_menu(p, w, h, f);
    }

    fn typing(&self) -> Option<Rect> {
        self.0.borrow().typing()
    }

    fn caret(&mut self, anim: &mut mdshared_ui::anim::Animator, blink: Option<std::time::Duration>, focused: bool) -> bool {
        self.0.borrow_mut().caret(anim, blink, focused)
    }

    fn ime_rect(&self) -> Option<Rect> {
        self.0.borrow().ime_rect()
    }

    fn owns_timer(&self, name: &str) -> bool {
        self.0.borrow().owns_timer(name)
    }

    fn timer(&mut self, cx: &mut Cx<'_, crate::Msg>, name: &str) -> bool {
        self.0.borrow_mut().timer(cx, name)
    }
}

mod more;
mod remembered;
mod ai;
pub use more::{more_dropdown, show_dropdown, sort_dropdown, DupeRun, Extra, Extras, MoreAct, PlansMemo, GOAL_CHANGED};

#[cfg(test)]
pub(crate) mod tests;

/// What the Advisor says when a restart as administrator could not carry every tick (1.0.16's words).
pub fn carried_note(left: usize) -> String {
    format!("{left} of the ticks couldn't be carried over the restart: tick those again.")
}
