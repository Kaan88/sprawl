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
//! Remembered shows the folders Sprawl compressed, with 1.0.16's Uncompress (the undo of a
//! compress: asked first, then run on the folder the question named) and Forget.
//!
//! Deliberately not here: Ask the AI (its tab says it is not available here), Growth (its rail
//! entry says so), the rest of Remembered (Keep it and Not now, rules, learning), the sort and
//! Show choices, Find duplicate files, Restart as administrator, a row ticked on a second click
//! (R7c), the review's Scan again, the result's Find more with AI, and the hidden space the scan
//! can't see (its entry says it is not counted here).
//!
//! Dropped (user, 2026-12-10): 1.0.16's "Save as a script instead...". An exported script can't
//! be made as safe as Sprawl's own clean-up, so the port has no control or link for it.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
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
use sprawl_advisor::finding::Group as FGroup;
use sprawl_advisor::memory::Memory;
use sprawl_advisor::{Finding, Remedy, Risk};
use sprawl_core::{Progress, Tree};
use sprawl_shell::advisor_report::{analyse, Report};
use sprawl_shell::cleaners_rows::goal_may_pick;
use sprawl_shell::cleanup_logic::{enough_ticks, key, needs_admin, safe_ticks, still_tickable, untickable};
use sprawl_shell::settings::Settings;

use crate::clean_flow::{self, Active, Origin};
use crate::cleaners_page::CleanersPage;
use crate::flow_draw::{FlowHit, RunView};
use crate::tabs::{Background, Body, Frame, Picture, Took};

/// The Cleaners page, which holds the shared ticks, memory and clean-up.
pub type Shared = Rc<RefCell<CleanersPage>>;

/// What the Ask the AI tab says, and the rail entries this step leaves out.
pub const NOT_HERE_AI: &str = "Not available here: this preview does not ask the AI.";
pub const NOT_HERE_GROWTH: &str = "Not available here: Growth comes with History's step.";
pub const NOT_HERE_REMEMBERED: &str = "Not available here: what you kept, rules and learning are changed in 1.0.16's Remembered for now.";
/// What Remembered says over the folders Sprawl compressed (1.0.16's words).
pub const COMPRESSED_HEAD: &str = "Folders Sprawl compressed. An update writes new files uncompressed: when the folder is offered again in Findings, compress it again. Uncompress puts every file back as it was; it needs the space it saved free on the drive.";
pub const NOT_HERE_UNSEEN: &str = "Not counted here: the space the scan can't see (shadow copies, the file table) is worked out in a later step.";
/// The timer of a text selection that scrolls at the edge of the goal box.
pub const GOAL_TIMER: &str = "advisor-goal";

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

/// A row of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Row {
    Finding(usize),
    /// What the safety checks held back, by its index in the report's `held`.
    Held(usize),
}

/// Where a press can land.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Rail(Entry),
    Check,
    Row(Row),
    Tick(usize),
    GroupTick(Group),
    Fold(Group),
    PaneDetails,
    PaneAsk,
    /// The details' "Clean up just this...".
    CleanOne,
    ShowCommand,
    Explorer,
    /// Remembered: Uncompress the nth folder Sprawl compressed, or Forget one that is gone.
    Uncompress(usize),
    Forget(usize),
    AskAbout,
    TickSafe,
    Untick,
    Goal,
    GoalTick,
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

/// A group with its rows, in order.
pub struct Section {
    pub group: Group,
    pub rows: Vec<Row>,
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
    pub sheet_list: Rect,
    pub sheet_content: f32,
}

/// What a report's worker sends back: the memory when it was read for it, the report, and the
/// rules' count the report was made with.
type Answer = (Option<Result<Memory, String>>, Option<Report>, u64);

struct Analysing {
    progress: Arc<Progress>,
    rx: Receiver<Answer>,
    tree: Arc<Tree>,
}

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
pub const CLOSE_NOW: (&str, &str, &str) = (
    "Close Sprawl now?",
    "The clean-up is still finishing the item it is on. Closing now can leave that item part done (a virtual disk still attached, a file under its .sprawl-original name).",
    "Close anyway",
);

pub struct AdvisorPage {
    pub cl: Shared,
    /// The whole scan on screen (never a filtered view), when it began, and whether a scan runs.
    pub whole: Option<Arc<Tree>>,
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
    pub sel: Option<Row>,
    /// The pane's Ask the AI tab is on show.
    pub ask: bool,
    /// The picked finding's command is shown.
    pub show_command: bool,
    pub folded: HashSet<Group>,
    pub list_scroll: f32,
    pub side_scroll: f32,
    pub rail_scroll: f32,
    pub goal: FramedField,
    goal_input: FieldInput,
    pub goal_focused: bool,
    /// What the bar says instead of its sizes: why a press did nothing, or what a goal ticked.
    pub note: Option<String>,
    pub window_note: Option<String>,
    pub hover: Option<Hit>,
    armed: Armed<Hit>,
    drag: Option<(Hit, f32)>,
    pub geo: Geo,
    pointer: (f32, f32),
    rev: u64,
    /// The window asked to close while a clean-up ran: it closes when the clean-up has stopped.
    close_after: bool,
    /// A picture's run: a running clean-up as the bar and the pane show one (never a real run).
    pub demo_run: Option<RunView>,
    /// The tab the window is asked to open (Application caches opens Cleaners).
    want_tab: Option<usize>,
    /// The window's question (title, text, button): true when the button was pressed. A dialog
    /// in the app ([`ask_dialog`]), the test's answer in a test.
    pub question: fn(&str, &str, &str) -> bool,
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

/// The window's question as a Windows dialog: `button` or Cancel. True when `button` was pressed.
pub fn ask_dialog(title: &str, text: &str, button: &str) -> bool {
    let answer = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title(title)
        .set_description(text)
        .set_buttons(rfd::MessageButtons::OkCancelCustom(button.into(), "Cancel".into()))
        .show();
    matches!(answer, rfd::MessageDialogResult::Ok) || matches!(&answer, rfd::MessageDialogResult::Custom(b) if b == button)
}

impl AdvisorPage {
    pub fn new(cl: Shared) -> AdvisorPage {
        AdvisorPage {
            cl,
            whole: None,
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
            show_command: false,
            folded: [Group::Build].into_iter().collect(),
            list_scroll: 0.0,
            side_scroll: 0.0,
            rail_scroll: 0.0,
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
            close_after: false,
            demo_run: None,
            want_tab: None,
            question: ask_dialog,
            uncompress: None,
        }
    }

    pub fn touch(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    pub fn held(&self) -> Option<&Hit> {
        self.armed.held()
    }

    /// The report as the flow takes it: only while it is of the scan on screen.
    pub fn active(&self) -> Option<Active<'_>> {
        let (tree, report, began) = (self.analysed.as_ref()?, self.report.as_ref()?, self.began?);
        self.whole.as_ref().filter(|w| Arc::ptr_eq(w, tree))?;
        Some(Active { tree, report, began, privacy_on: false })
    }

    // ---- the report ------------------------------------------------------------------------

    /// The scan on screen, from the window: a new one (or the same one edited after a clean-up)
    /// is analysed again.
    pub fn scan(&mut self, whole: Option<&Arc<Tree>>, began: Option<SystemTime>, scanning: bool) {
        self.scanning = scanning;
        self.began = began;
        let same = match (whole, self.whole.as_ref()) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.whole = whole.cloned();
        if let Some(a) = self.analysing.take() {
            a.progress.cancel();
        }
        self.report = None;
        self.analysed = None;
        self.sel = None;
        self.touch();
        if self.whole.is_some() && !scanning {
            self.start_analysis();
        }
    }

    /// Analyse the scan on a worker (on this thread in a picture's run).
    pub fn start_analysis(&mut self) {
        let Some(tree) = self.whole.clone() else { return };
        if let Some(a) = self.analysing.take() {
            a.progress.cancel();
        }
        self.gen += 1;
        let gen = self.gen;
        let (memory, rules_gen) = {
            let cl = self.cl.borrow();
            (cl.memory_loaded().then(|| cl.memory.clone()), cl.memory.rules_gen)
        };
        let progress = Progress::new();
        let (tx, rx) = channel();
        let (t2, p2, p3) = (tree.clone(), progress.clone(), progress);
        let job = move || {
            let (loaded, memory) = match memory {
                Some(m) => (None, m),
                None => match Memory::load_app() {
                    Ok(m) => (Some(Ok(m.clone())), m),
                    Err(e) => (Some(Err(e.to_string())), Memory::fresh()),
                },
            };
            let measured_at = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let stop = p2.clone();
            let report = sprawl_shell::advisor_logic::caught(|| analyse(&t2, gen, &memory, false, measured_at, move || stop.is_cancelled()).0);
            let report = report.filter(|_| !p2.is_cancelled());
            let _ = tx.send((loaded, report, rules_gen));
            crate::views_body::wake();
        };
        if self.picture {
            job();
        } else {
            std::thread::spawn(job);
        }
        self.analysing = Some(Analysing { progress: p3, rx, tree });
        self.touch();
    }

    /// The report, when it is made: its ticks set (1.0.16's `cleanup_defaults`) and the "up
    /// to" items counted. True when something changed.
    pub fn poll_analysis(&mut self) -> bool {
        let Some(a) = &self.analysing else { return false };
        let (memory, report, rules_gen) = match a.rx.try_recv() {
            Ok(v) => v,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => (None, None, 0),
        };
        let Some(a) = self.analysing.take() else { return false };
        let mut cl = self.cl.borrow_mut();
        cl.take_memory(memory);
        // a check that began with the rules as they are settles what was owed
        cl.memory.check_finished(rules_gen);
        if let Some(r) = report {
            self.report = Some(r);
            self.analysed = Some(a.tree);
            self.checked_at = Some(SystemTime::now());
            let cl = &mut *cl;
            if let (Some(tree), Some(r), Some(began)) = (self.analysed.as_ref(), self.report.as_ref(), self.began) {
                let act = Active { tree, report: r, began, privacy_on: false };
                clean_flow::sync(&mut cl.cleanup, Some(&act));
                // ticks for a new report: the user's own that still apply, else none (Sprawl never
                // ticks a delete by itself)
                if cl.cleanup.ticked_for() != Some(r.tree) {
                    if !cl.cleanup.auto() && cl.cleanup.ticked_for().is_some() {
                        let kept = still_tickable(&r.findings, &r.counted, cl.cleanup.ticked());
                        cl.cleanup.keep_ticks(kept, r.tree);
                    } else {
                        cl.cleanup.no_ticks(r.tree);
                    }
                }
                if !self.picture {
                    clean_flow::measure_report(&mut cl.cleanup, &act, &cl.memory);
                }
            }
        }
        drop(cl);
        self.touch();
        true
    }

    /// The report is being made.
    pub fn analysing(&self) -> bool {
        self.analysing.is_some()
    }

    // ---- the groups ------------------------------------------------------------------------

    /// What the cleaners found: shown and ticked on the Cleaners tab, not here (1.0.16's
    /// `cleaner_findings`).
    pub fn cache_findings(r: &Report) -> HashSet<usize> {
        sprawl_shell::cleaners_rows::cleaner_layout(r)
            .iter()
            .filter(|c| c.presence == sprawl_advisor::cleaners::Presence::InScan)
            .flat_map(|c| c.parts.iter().flat_map(|p| p.findings.iter().copied()))
            .filter(|&i| r.findings[i].group() == FGroup::Clean && !r.findings[i].in_active_project())
            .filter(|&i| !r.quiet.contains(&key(&r.findings[i].path)))
            .filter(|&i| untickable(&r.findings[i], r.counted[i]).is_none() && sprawl_shell::cleanup_logic::held_in_app(&r.findings[i]).is_none())
            .collect()
    }

    /// The group finding `i` is listed in, or None (not in the list, or an application cache).
    pub fn place(r: &Report, i: usize, caches: &HashSet<usize>) -> Option<Group> {
        if !r.in_findings_list(i) || caches.contains(&i) {
            return None;
        }
        let f = &r.findings[i];
        if f.in_active_project() {
            return Some(Group::Build);
        }
        Some(match f.group() {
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
        })
    }

    /// Every group with its rows, in the rail's order, each ranked as 1.0.16's Recommended
    /// order ranks it.
    pub fn sections(&self) -> Vec<Section> {
        let Some(r) = self.report.as_ref() else { return Vec::new() };
        let caches = Self::cache_findings(r);
        let cl = self.cl.borrow();
        let learning = &cl.memory.learning;
        let mut by: Vec<Section> = Group::ALL.iter().map(|&g| Section { group: g, rows: Vec::new() }).collect();
        for i in 0..r.findings.len() {
            if let Some(g) = Self::place(r, i, &caches) {
                by.iter_mut().find(|s| s.group == g).unwrap().rows.push(Row::Finding(i));
            }
        }
        for s in &mut by {
            let gain = |row: &Row| match row {
                Row::Finding(i) => std::cmp::Reverse(r.findings[*i].expected_gain()),
                Row::Held(_) => std::cmp::Reverse(0),
            };
            match s.group {
                // largest first; one holding a program that ran lately last
                Group::Build => s.rows.sort_by_key(|row| match row {
                    Row::Finding(i) => (r.findings[*i].holds_tool_in_use(), std::cmp::Reverse(r.findings[*i].bytes)),
                    Row::Held(_) => (false, std::cmp::Reverse(0)),
                }),
                _ => s.rows.sort_by_key(|row| match row {
                    Row::Finding(i) => {
                        let f = &r.findings[*i];
                        (learning.priority(f), f.risk, std::cmp::Reverse((f.confidence * 100.0) as i32), gain(row))
                    }
                    Row::Held(_) => (Default::default(), Risk::Red, std::cmp::Reverse(0), gain(row)),
                }),
            }
        }
        // what the checks held back: the big ones, largest first (1.0.16 lists them so)
        let mut held: Vec<usize> = (0..r.held.len()).collect();
        held.sort_by_key(|&i| std::cmp::Reverse(r.held[i].0.bytes));
        by.iter_mut().find(|s| s.group == Group::Held).unwrap().rows = held.into_iter().map(Row::Held).collect();
        by
    }

    /// The groups the rail's entry shows.
    pub fn shown_sections(&self) -> Vec<Section> {
        let want: &[Group] = match self.entry {
            Entry::All => &[Group::Safe, Group::Slow, Group::Own, Group::Admin, Group::Left, Group::Build],
            Entry::Group(Group::Uninstall) => &[Group::Uninstall, Group::Howto],
            Entry::Group(Group::Know) => &[Group::Know, Group::Unseen, Group::Held],
            Entry::Group(g) => return self.sections().into_iter().filter(|s| s.group == g).collect(),
            Entry::Caches | Entry::Growth | Entry::Remembered => &[],
        };
        self.sections().into_iter().filter(|s| want.contains(&s.group) && (!s.rows.is_empty() || s.group == Group::Unseen)).collect()
    }

    /// Finding `i` can be ticked here.
    pub fn tickable(&self, i: usize) -> bool {
        let Some(r) = self.report.as_ref() else { return false };
        let caches = Self::cache_findings(r);
        Self::place(r, i, &caches).is_some_and(Group::tickable) && untickable(&r.findings[i], r.counted[i]).is_none() && !needs_admin(&r.findings[i])
    }

    /// The tick of finding `i`.
    pub fn is_ticked(&self, i: usize) -> bool {
        let Some(r) = self.report.as_ref() else { return false };
        self.cl.borrow().cleanup.ticked().contains(&key(&r.findings[i].path))
    }

    /// A group's tick: all its tickable rows ticked, some, or none.
    pub fn group_state(&self, s: &Section) -> Option<TickState> {
        let rows: Vec<usize> = s.rows.iter().filter_map(|r| if let Row::Finding(i) = r { Some(*i) } else { None }).filter(|&i| self.tickable(i)).collect();
        if !s.group.tickable() || rows.is_empty() {
            return None;
        }
        let n = rows.iter().filter(|&&i| self.is_ticked(i)).count();
        Some(match n {
            0 => TickState::Unchecked,
            n if n == rows.len() => TickState::Checked,
            _ => TickState::Mixed,
        })
    }

    /// The size a row shows, and whether it is "up to" (the review's size for what can be
    /// cleaned, what it would win back for a tip).
    pub fn row_size(&self, i: usize) -> (u64, bool) {
        let Some(r) = self.report.as_ref() else { return (0, false) };
        let f = &r.findings[i];
        match f.group() {
            FGroup::Yourself | FGroup::Know => (f.expected_gain(), f.estimate()),
            // not ticked here (a restart as administrator first): what it would win back
            FGroup::Clean if needs_admin(f) => (f.expected_gain(), f.estimate()),
            _ => self.cl.borrow().cleanup.review_size(f),
        }
    }

    /// A group's total: what its counted rows free.
    pub fn group_bytes(&self, s: &Section) -> u64 {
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
        let mut t = Totals::default();
        let Some(r) = self.report.as_ref() else { return t };
        for s in self.sections() {
            let b = self.group_bytes(&s);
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
        let caches = Self::cache_findings(r);
        let cl = self.cl.borrow();
        t.caches = (
            sprawl_shell::cleaners_rows::cleaner_layout(r).iter().filter(|c| c.parts.iter().flat_map(|p| p.findings.iter()).any(|i| caches.contains(i))).count(),
            caches.iter().filter(|&&i| r.counted[i]).map(|&i| cl.cleanup.review_size(&r.findings[i]).0).sum(),
        );
        t
    }

    // ---- what a press does -------------------------------------------------------------------

    /// A press taken (its release on the same thing): what it does. True when the page changed.
    pub fn act(&mut self, hit: &Hit) -> bool {
        self.note = None;
        match hit.clone() {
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
                if e == Entry::Growth {
                    self.note = Some(NOT_HERE_GROWTH.into());
                }
            }
            Hit::Check => {
                if !self.analysing() && !self.scanning && self.cl.borrow().cleanup.running().is_none() {
                    self.start_analysis();
                }
            }
            Hit::Row(row) => {
                self.sel = if self.sel == Some(row) { None } else { Some(row) };
                self.side_scroll = 0.0;
                self.show_command = false;
                self.ask = false;
            }
            Hit::Tick(i) => {
                if !self.tickable(i) || self.cl.borrow().cleanup.running().is_some() {
                    return false;
                }
                let k = key(&self.report.as_ref().unwrap().findings[i].path);
                self.cl.borrow_mut().cleanup.toggle(k);
            }
            Hit::GroupTick(g) => self.tick_group(g),
            Hit::Fold(g) => {
                if !self.folded.remove(&g) {
                    self.folded.insert(g);
                }
            }
            Hit::PaneDetails => self.ask = false,
            Hit::PaneAsk | Hit::AskAbout => self.ask = true,
            Hit::CleanOne => self.review_one(),
            Hit::ShowCommand => self.show_command = !self.show_command,
            Hit::Uncompress(i) => self.uncompress_ask(i),
            Hit::Forget(i) => {
                // a record whose folder is gone: only the record goes
                let mut cl = self.cl.borrow_mut();
                let gone = cl.memory.compressed.get(i).is_some_and(|c| std::fs::symlink_metadata(&c.path).is_err());
                if gone && self.uncompress.is_none() {
                    cl.memory.compressed.remove(i);
                    cl.save_memory_now();
                }
            }
            Hit::Explorer => {
                if let Some(path) = self.sel_path() {
                    show_in_explorer(&path);
                }
                return false;
            }
            Hit::TickSafe => {
                let (safe, _) = self.safe();
                self.cl.borrow_mut().cleanup.select_safe(safe);
            }
            Hit::Untick => self.cl.borrow_mut().cleanup.untick_all(),
            Hit::GoalTick => self.tick_goal(),
            Hit::Goal => self.goal_focused = true,
            Hit::Review => self.review(),
            Hit::Flow(h) => self.flow_act(h),
            Hit::ListBar | Hit::SideBar | Hit::RailBar => return false,
        }
        self.touch();
        true
    }

    /// A group's tick: partly ticked, the first press unticks the group (a box that shows a
    /// mark); else all its tickable rows are ticked, or unticked when all already are.
    fn tick_group(&mut self, g: Group) {
        let Some(s) = self.sections().into_iter().find(|s| s.group == g) else { return };
        let Some(state) = self.group_state(&s) else { return };
        let Some(r) = self.report.as_ref() else { return };
        let keys: Vec<String> = s.rows.iter().filter_map(|row| if let Row::Finding(i) = row { Some(*i) } else { None }).filter(|&i| self.tickable(i)).map(|i| key(&r.findings[i].path)).collect();
        let mut cl = self.cl.borrow_mut();
        if cl.cleanup.running().is_some() {
            return;
        }
        match state {
            TickState::Unchecked => cl.cleanup.tick_more(keys),
            _ => cl.cleanup.untick_many(keys),
        }
    }

    /// What "Tick the safe ones" ticks here (what comes back by itself, from Sprawl's own rules,
    /// in the user's own profile, 1 MB or more), and what that frees. Never an application
    /// cache: those are the Cleaners tab's.
    pub fn safe(&self) -> (HashSet<String>, u64) {
        let Some(r) = self.report.as_ref() else { return (HashSet::new(), 0) };
        let caches: HashSet<String> = Self::cache_findings(r).into_iter().map(|i| key(&r.findings[i].path)).collect();
        let safe: HashSet<String> = safe_ticks(&r.findings, &r.counted, &r.quiet).into_iter().filter(|k| !caches.contains(k)).collect();
        let cl = self.cl.borrow();
        let bytes = r.findings.iter().zip(&r.counted).filter(|(f, c)| **c && safe.contains(&key(&f.path))).map(|(f, _)| cl.cleanup.review_size(f).0).sum();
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
        let caches: HashSet<String> = Self::cache_findings(r).into_iter().map(|i| key(&r.findings[i].path)).collect();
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

    /// Review: the sheet over the page, for the ticks (1.0.16's AdvClean).
    fn review(&mut self) {
        self.goal_focused = false;
        let opened = {
            let cl = self.cl.clone();
            let mut cl = cl.borrow_mut();
            if cl.cleanup.running().is_some() {
                return;
            }
            let Some(a) = self.active() else { return };
            let cl = &mut *cl;
            clean_flow::sync(&mut cl.cleanup, Some(&a));
            let opened = clean_flow::open_review(&mut cl.cleanup, &a, &cl.memory, &mut cl.procs, &clean_flow::Live);
            if opened == clean_flow::Opened::Review {
                cl.flow.opened(Origin::Advisor, &a.tree.root_path);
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
    /// AdvRun).
    fn review_one(&mut self) {
        let Some(Row::Finding(i)) = self.sel else { return };
        if !self.tickable(i) {
            return;
        }
        let opened = {
            let cl = self.cl.clone();
            let mut cl = cl.borrow_mut();
            if cl.cleanup.running().is_some() {
                return;
            }
            let Some(a) = self.active() else { return };
            let cl = &mut *cl;
            clean_flow::sync(&mut cl.cleanup, Some(&a));
            let opened = clean_flow::open_one(&mut cl.cleanup, &a, &cl.memory, i);
            if opened == clean_flow::Opened::Review {
                cl.flow.opened(Origin::Advisor, &a.tree.root_path);
            }
            opened
        };
        self.opened(opened);
    }

    /// A press on the review sheet, the run's bar or the result.
    fn flow_act(&mut self, h: FlowHit) {
        let cl = self.cl.clone();
        let mut cl = cl.borrow_mut();
        let cl = &mut *cl;
        // the sheet over this page is for this page's report; the bar's result and Stop for
        // whichever page started the run
        let a = if cl.flow.origin == Some(Origin::Advisor) { self.active() } else { None };
        let a = match (h, a) {
            (FlowHit::Run, None) => {
                // the report the review was for is gone: nothing runs
                cl.flow.said = clean_flow::Refusal::Context.words();
                return;
            }
            (_, a) => a,
        };
        let mut changed = false;
        let busy = self.scanning || cl.flow.file_op;
        let hold = clean_flow::Hold { memory: &mut cl.memory, memory_error: cl.memory_error.as_deref(), recycle_on: cl.recycle_on, procs: &mut cl.procs, busy, memory_changed: &mut changed };
        let out = clean_flow::act(&mut cl.cleanup, &mut cl.flow, h, a.as_ref(), hold, &clean_flow::Live);
        if out.save_memory {
            cl.save_memory_now();
        }
        if out.started {
            keep_awake_while_running();
        }
        if out.again {
            self.start_analysis();
        }
    }

    /// Something else runs: a clean-up, an uncompress, a scan (1.0.16's `file_op`, `job`).
    fn file_busy(&self) -> bool {
        let cl = self.cl.borrow();
        cl.cleanup.running().is_some() || cl.flow.file_op || self.uncompress.is_some() || self.scanning
    }

    /// Remembered's Uncompress (1.0.16's `uncompress_ask` and `uncompress_start`): not while
    /// anything else runs nor in a run that writes nothing; a folder under Program Files needs
    /// administrator; the folder is identified first and the question names it; the answer
    /// Uncompress runs it on exactly that folder, while the record is still the one asked about.
    pub fn uncompress_ask(&mut self, i: usize) {
        if self.file_busy() || sprawl_shell::settings::read_only() {
            return;
        }
        let Some(c) = self.cl.borrow().memory.compressed.get(i).cloned() else { return };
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
        if !(self.question)("Uncompress this folder?", &text, "Uncompress") {
            return;
        }
        self.uncompress_start(c, reviewed);
    }

    fn uncompress_start(&mut self, record: sprawl_advisor::memory::Compressed, reviewed: sprawl_advisor::remedies::ReviewedUndo) {
        if self.file_busy() || sprawl_shell::settings::read_only() {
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

    /// An uncompress that ended takes its folder off the list (1.0.16's `uncompress_poll`).
    /// True when it ended.
    pub fn uncompress_poll(&mut self) -> bool {
        let Some(u) = &self.uncompress else { return false };
        let (ok, msg) = match u.rx.try_recv() {
            Ok(v) => v,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => (false, "it stopped without an answer".into()),
        };
        let Some(u) = self.uncompress.take() else { return false };
        let mut cl = self.cl.borrow_mut();
        cl.flow.file_op = false;
        if ok {
            cl.memory.compressed.retain(|current| current != &u.record);
            cl.save_memory_now();
            self.note = Some("Uncompressed: the files are stored as before.".into());
        } else {
            self.note = Some(format!("Uncompress didn't finish: {msg}"));
        }
        drop(cl);
        self.touch();
        true
    }

    /// The picked finding's path ("Show in Explorer").
    fn sel_path(&self) -> Option<PathBuf> {
        let r = self.report.as_ref()?;
        match self.sel? {
            Row::Finding(i) => r.findings.get(i).map(|f| f.path.clone()),
            Row::Held(i) => r.held.get(i).map(|(f, _)| f.path.clone()),
        }
    }

    /// The picked finding.
    pub fn sel_finding(&self) -> Option<(&Finding, Option<&str>)> {
        let r = self.report.as_ref()?;
        match self.sel? {
            Row::Finding(i) => r.findings.get(i).map(|f| (f, None)),
            Row::Held(i) => r.held.get(i).map(|(f, why)| (f, Some(why.as_str()))),
        }
    }

    /// The clean-up's progress and end (whichever page started it), the report's arrival, and
    /// what the window must do. Called on the window's wakes.
    pub fn background_poll(&mut self) -> Background {
        let mut b = Background { redraw: self.poll_analysis(), ..Background::default() };
        b.redraw |= self.uncompress_poll();
        let mut cl = self.cl.borrow_mut();
        b.redraw |= cl.poll_flow();
        // what the clean-up changed, whichever page's poll took its end in
        b.rescans = std::mem::take(&mut cl.flow.rescans);
        if cl.cleanup.running().is_none() {
            AWAKE.store(false, Ordering::SeqCst);
            // "Stop and close": the run is recorded as usual, then Sprawl closes, unless its
            // record couldn't be saved (the result then offers the text to copy)
            if std::mem::take(&mut self.close_after) {
                if sprawl_shell::cleanup_logic::closes_after(cl.cleanup.done().and_then(|d| d.log.as_ref())) {
                    b.close = true;
                } else {
                    cl.flow.said = Some("Sprawl stayed open: this clean-up's record couldn't be saved. Copy summary keeps what was removed.".into());
                }
            }
        }
        b
    }

    /// The window is asked to close while a clean-up runs (1.0.16's `close_requested`): asked
    /// first, it is stopped after the item in hand and the window closes then ("Stop and
    /// close"); asked again meanwhile, the window may close at once ("Close anyway"). True when
    /// the window stays open for now.
    pub fn hold_close(&mut self, ask: &mut dyn FnMut(&str, &str, &str) -> bool) -> bool {
        if self.cl.borrow().cleanup.running().is_none() {
            return false;
        }
        if self.close_after {
            let (title, text, button) = CLOSE_NOW;
            return !ask(title, text, button);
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

    fn sheet_open(&self) -> bool {
        let cl = self.cl.borrow();
        cl.cleanup.is_reviewing() && cl.flow.origin == Some(Origin::Advisor) && cl.cleanup.running().is_none()
    }

    /// An event: what it did (changed, cursor, taken).
    pub fn handle(&mut self, event: &Event) -> (bool, Option<Cursor>, bool) {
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
                _ => {}
            }
        }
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
                let cursor = if h == Some(Hit::Goal) { Some(Cursor::Text) } else { Some(Cursor::Default) };
                let changed = h != self.hover;
                self.hover = h;
                (changed, cursor, true)
            }
            Event::PointerLeave => (self.hover.take().is_some(), None, false),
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
                self.act(&h);
                (true, None, true)
            }
            Event::Wheel { dy, .. } => {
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
        let rows = |pg: &AdvisorPage| -> Vec<Row> { pg.shown_sections().into_iter().filter(|s| !pg.folded.contains(&s.group)).flat_map(|s| s.rows).collect() };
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
                    match (what, row) {
                        ("sel", row) => {
                            self.act(&Hit::Row(row));
                        }
                        ("tick", Row::Finding(i)) => {
                            self.act(&Hit::Tick(i));
                        }
                        _ => return Err(format!("row {n} has no tick")),
                    }
                }
                "group" => {
                    let g = group(arg)?;
                    self.act(&Hit::GroupTick(g));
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
                _ => return Err(format!("no Advisor step {s}")),
            }
        }
        Ok(())
    }

    /// Takes the tab the window is asked to open.
    pub fn take_tab(&mut self) -> Option<usize> {
        self.want_tab.take()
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

impl Body for AdvisorPage {
    fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame) {
        self.scan(f.whole, f.began, f.scanning);
        self.poll_analysis();
        // the ticks bound to the report on show (1.0.16's `render_advisor` does it each time)
        {
            let cl = self.cl.clone();
            let mut cl = cl.borrow_mut();
            if let Some(a) = self.active() {
                clean_flow::sync(&mut cl.cleanup, Some(&a));
            }
            cl.poll_flow();
        }
        crate::advisor_draw::draw(self, p, pane, f);
    }

    fn event(&mut self, cx: &mut Cx<'_, crate::Msg>, event: &Event, _pane: Rect, f: &Frame) -> Took {
        self.scan(f.whole, f.began, f.scanning);
        if self.poll_analysis() | self.cl.borrow_mut().poll_flow() {
            cx.request_redraw_all();
        }
        // the goal box has its own keys and caret while it has the keyboard, and a press on it
        let on_box = matches!(event, Event::Press { x, y, .. } if self.geo.goal.contains(*x, *y));
        let enter = matches!(event, Event::Key(k) if k.name == Some(KeyName::Enter));
        let escape = matches!(event, Event::Key(k) if k.name == Some(KeyName::Escape));
        if !self.sheet_open() && (self.goal_focused || on_box) && !enter && !(escape && self.goal_focused) {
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
        if let Some(tab) = self.take_tab() {
            return Took::Tab(tab);
        }
        if took { Took::Used } else { Took::Unused }
    }

    fn leave(&mut self) {
        self.hide();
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
        // Settings > Cleaning, "Send my own files to the Recycle Bin", is the Cleaners page's
        self.cl.borrow_mut().recycle_on = settings.bool("recycleOwn") != Some(false);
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
        self.report.as_ref().map(|_| self.sections().iter().filter(|s| s.group.tickable() || s.group == Group::Admin).map(|s| s.rows.len() as u64).sum())
    }

    fn picture(&mut self, s: &Picture, _pane: Rect, f: &Frame) -> Result<Option<Took>, String> {
        self.scan(f.whole, f.began, f.scanning);
        // a picture's run: the report made on this thread, then the steps asked for
        if self.whole.is_some() {
            self.picture_steps(&s.advisor)?;
        }
        Ok(None)
    }

    fn background(&mut self) -> Background {
        self.background_poll()
    }

    fn hold_close(&mut self, ask: &mut dyn FnMut(&str, &str, &str) -> bool) -> bool {
        AdvisorPage::hold_close(self, ask)
    }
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
    fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame) {
        self.0.borrow_mut().paint(p, pane, f);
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
        self.0.borrow_mut().settle()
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

#[cfg(test)]
mod tests;
