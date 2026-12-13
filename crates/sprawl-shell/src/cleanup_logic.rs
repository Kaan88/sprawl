//! The clean-up's ticks, checks, run and words, shared by the front ends: what is ticked, what a
//! run takes and leaves, how it went. Nothing here draws anything.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Instant;

use sprawl_advisor::clean::{self, Action, Outcome};
use sprawl_advisor::cleaners::Closed;
use sprawl_advisor::{Finding, Remedy, Risk, Source};
use sprawl_core::Tree;

/// The ticks and the clean-up's state, kept in the Advisor.
#[derive(Default)]
pub struct Cleanup {
    context: Option<SelectionContext>,
    /// What the consent boxes were ticked for: the ticks, the privacy ticks, the one row under
    /// review, and where things go (the Recycle Bin setting).
    confirmation_selection: Option<Consented>,
    /// What else the consents were given under besides the ticks (the port's front end: how
    /// the review deletes, the privacy setting), as [`Cleanup::sync_confirmation_terms`] was
    /// last told. Unused by the WinUI front end.
    confirmation_terms: Option<u64>,
    /// Ticked findings, by lower-case path.
    ticked: HashSet<String>,
    /// The compression the user picked for a compress item (B1), by lower-case path.
    algs: std::collections::HashMap<String, String>,
    /// The report generation the default ticks were set for.
    ticked_for: Option<u64>,
    /// Ticks carried over a restart as administrator, for the first report.
    pending: Option<HashSet<String>>,
    /// How many ticks did not fit on that restart's command line, to say once.
    pending_left: usize,
    /// The review panel is open.
    review: bool,
    /// External commands shown as runnable in the review, not just ticked.
    reviewed_tools: std::cell::RefCell<std::collections::HashMap<(PathBuf, String), Result<clean::ReviewedExternal, String>>>,
    reviewed_compressions: std::cell::RefCell<std::collections::HashMap<(PathBuf, String), Result<sprawl_advisor::remedies::ReviewedCompression, String>>>,
    reviewed_shrinks: std::cell::RefCell<std::collections::HashMap<PathBuf, Result<sprawl_advisor::remedies::ReviewedShrink, String>>>,
    /// Privacy edits as the confirmation last showed them, by the finding's path
    /// ([`Cleanup::note_edit_review`]): the database and the rows its Preview showed (the ceiling
    /// the run takes), or why it said the edit would be held back. Only an edit shown with rows
    /// runs ([`Cleanup::plan_run`]).
    reviewed_edits: EditReceipts,
    /// What the confirmation being drawn shows for each privacy edit, kept apart until it is on
    /// screen ([`Cleanup::shown_edit_reviews`]); a draw that fails to load drops it
    /// ([`Cleanup::unshown_edit_reviews`]), and the review still on screen stays in force.
    drawn_edits: EditReceipts,
    /// "These are my own files and I want them gone" is ticked.
    own_ok: bool,
    /// The ticks are the ones Sprawl chose.
    auto: bool,
    /// The review is for this one finding (its row's Clean up...), not for the ticks.
    single: Option<String>,
    /// The clean-up running now: set only by [`Cleanup::started`], read through
    /// [`Cleanup::running`], ended by [`Cleanup::take_running`].
    running: Option<Running>,
    /// The last clean-up's result, shown until dismissed.
    done: Option<Done>,
    /// How many results were set to show: the number of the one showing, which tells a later
    /// result from it.
    results: u64,
    /// What an item would free now, counted by the run's own tests (by path key), with what it
    /// was counted in: shown as counted only while that is as it is now ([`Cleanup::counted`]).
    measured: std::collections::HashMap<String, Counted>,
    measuring: Option<Counting>,
    /// What was counted for the reports the ticks were last bound to, by report, with the
    /// generation it was counted at ([`Cleanup::bind`]): bound to one again, unchanged, its
    /// counts are taken back rather than made again. A few at most.
    remembered: Vec<(SelectionContext, u64, std::collections::HashMap<String, Counted>)>,
    /// A count was asked for while another was going ([`Cleanup::owe_recount`]).
    recount_owed: bool,
    /// See [`Cleanup::gen`].
    gen: u64,
    /// The Recycle Bin's room on each drive, as last read for the reviewed plan
    /// ([`Cleanup::read_bin_rooms`]).
    bin_rooms: Arc<std::collections::HashMap<String, u64>>,
    /// The plan's items sent to the Recycle Bin, by drive, when its room was last read for the
    /// whole plan ([`Cleanup::read_plan_rooms`]).
    bin_plan: Option<BinPlan>,
    /// The Keep list the counts were made with ([`Cleanup::set_keeps`]).
    keeps: Vec<PathBuf>,
    /// The Keep list the worker would load couldn't be read ([`Cleanup::keeps_unreadable`]):
    /// no count is exact.
    keeps_unknown: bool,
    /// Moves whenever a count, the Recycle Bin's room or the plan it was read for changes:
    /// with [`Cleanup::gen`], what the figures are worked out from ([`Cleanup::figures_key`]).
    figures: u64,
    /// Ticked privacy parts (Report::privacy), by lower-case path: only ever by the user, one by
    /// one. A set that went is unticked; one held back stays ticked for "Check again".
    privacy_ticked: HashSet<String>,
    /// "I understand what each of these removes" is ticked.
    privacy_ok: bool,
    /// A row Sprawl doesn't tick that was clicked once (R7c), by lower-case path: the row says
    /// why it isn't ticked, and a second click ticks it.
    armed: Option<String>,
    /// Ticked from the AI's suggestion (R9), by lower-case path: shown in the AI's purple
    /// until the user touches the row.
    ai_ticked: HashSet<String>,
}

/// See [`Cleanup::note_edit_review`]: by the finding's path, the database and the rows shown, or
/// why it was shown held back.
type EditReceipts = std::cell::RefCell<std::collections::HashMap<PathBuf, Result<(PathBuf, u64), String>>>;

/// What the consent boxes were ticked for ([`Cleanup::sync_confirmation_selection`]).
type Consented = (HashSet<String>, HashSet<String>, Option<String>, bool);

/// The plan the Recycle Bin's room was last read for ([`Cleanup::read_plan_rooms`]): its items
/// (sorted keys), the Recycle Bin setting, and the keys of the items it sends to the bin on each
/// drive.
#[derive(Clone, Debug)]
struct BinPlan {
    plan: Vec<PathBuf>,
    bin_on: bool,
    drives: std::collections::HashMap<String, Vec<Finding>>,
}

/// How many reports' counts [`Cleanup::bind`] keeps ([`Cleanup::remembered`]).
const REMEMBERED: usize = 4;

/// A count going on its worker ([`Cleanup::count_in_worker`]): its answers, and the word that
/// stops it. Replaced or dropped (another count, another report), it is told to stop: it ends
/// between folders.
struct Counting {
    rx: Receiver<CountMsg>,
    stop: Arc<AtomicBool>,
    #[cfg(test)]
    worker: Option<std::thread::JoinHandle<()>>,
    #[cfg(test)]
    join_on_drop: bool,
}

impl Drop for Counting {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        #[cfg(test)]
        if self.join_on_drop {
            if let Some(worker) = self.worker.take() { let _ = worker.join(); }
        }
    }
}

/// What a count's worker says ([`Cleanup::poll_measured`] takes it in).
enum CountMsg {
    /// Before any figure: the Keep list it read, the Recycle Bin's room it read on each drive,
    /// and, for a review's plan, the plan the rooms were read for.
    Read { keep: Vec<PathBuf>, rooms: std::collections::HashMap<String, u64>, plan: Option<BinPlan> },
    /// The Keep list couldn't be read: nothing was counted, and no figure is exact.
    KeepsUnreadable,
    /// One finding's count, by its path key.
    Counted(String, Counted),
}

/// What a count's worker reads before it counts: the Keep list a run's worker would load,
/// added to the list it is given (the app's own). Err: it couldn't be read.
pub type KeepsRead = Box<dyn FnOnce(&mut Vec<PathBuf>) -> Result<(), String> + Send>;

/// A count, as its worker makes it ([`Cleanup::count_in_worker`]).
struct CountWork {
    /// What to count (each one whose figure may differ from the scan's).
    work: Vec<Finding>,
    /// A review's plan: the Recycle Bin's room is read for all of it, and recorded as read for
    /// it (`keys`, sorted).
    plan: Option<Vec<Finding>>,
    keys: Vec<PathBuf>,
    /// The selection the count was asked in; the Keep list and rooms the worker reads go in it.
    base: Selection,
    /// The counts in hand: one that still holds with what the worker read isn't made again.
    cached: std::collections::HashMap<String, Counted>,
    spare: clean::Spare,
    own_keep: Vec<PathBuf>,
    read: KeepsRead,
    bin_on: bool,
}

impl CountWork {
    /// The count, on its worker: the Keep list and the rooms read first (never on the window's
    /// thread), then each finding not counted already in the selection they make; `stop`
    /// asked before each finding and before each folder.
    fn run(self, tx: &std::sync::mpsc::Sender<CountMsg>, stop: &AtomicBool) {
        let halt = || stop.load(Ordering::SeqCst);
        let mut keep = self.own_keep;
        if (self.read)(&mut keep).is_err() {
            let _ = tx.send(CountMsg::KeepsUnreadable);
            return;
        }
        let mut rooms = std::collections::HashMap::new();
        for f in self.plan.iter().flatten().chain(&self.work).filter(|f| goes_to_bin(f, self.bin_on)) {
            if halt() {
                return;
            }
            rooms.entry(drive_of(&f.path)).or_insert_with(|| bin_room(&f.path));
        }
        let plan = self.plan.as_ref().map(|plan| {
            let mut drives: std::collections::HashMap<String, Vec<Finding>> = std::collections::HashMap::new();
            for f in plan.iter().filter(|f| goes_to_bin(f, self.bin_on)) {
                drives.entry(drive_of(&f.path)).or_default().push(f.clone());
            }
            BinPlan { plan: self.keys.clone(), bin_on: self.bin_on, drives }
        });
        let mut all = (*self.base.rooms).clone();
        all.extend(rooms.clone());
        let sel = Selection { keep: Some(Arc::new(keep.clone())), rooms: Arc::new(all), ..self.base };
        if tx.send(CountMsg::Read { keep, rooms, plan }).is_err() {
            return;
        }
        for f in &self.work {
            if halt() {
                return;
            }
            if self.cached.get(&key(&f.path)).is_some_and(|c| c.stamp == sel.stamp(f)) {
                continue;
            }
            let Some(job) = sel.job(f) else { continue };
            if let Some((_, counted)) = job.preview_until(&self.spare, 0, &halt) {
                if tx.send(CountMsg::Counted(key(&job.path), counted)).is_err() {
                    return;
                }
            }
        }
    }
}

pub struct SelectionContext {
    tree: std::sync::Weak<Tree>,
    findings: Vec<Finding>,
    privacy: Vec<Finding>,
    definitions: Vec<sprawl_advisor::cleaners::CleanerDef>,
}

impl SelectionContext {
    /// The tree and the report the ticks are made on.
    pub fn new(tree: &Arc<Tree>, findings: Vec<Finding>, privacy: Vec<Finding>, definitions: Vec<sprawl_advisor::cleaners::CleanerDef>) -> Self {
        SelectionContext { tree: Arc::downgrade(tree), findings, privacy, definitions }
    }

    fn same(&self, other: &Self) -> bool {
        self.tree.upgrade().zip(other.tree.upgrade()).is_some_and(|(a, b)| Arc::ptr_eq(&a, &b))
            && self.findings == other.findings && self.privacy == other.privacy && self.definitions == other.definitions
    }

    fn unchanged(&self, finding: &Finding, next: &Self) -> bool {
        self.findings.iter().chain(&self.privacy).any(|old| old == finding)
            && match &finding.source {
                Source::Rule(id) => sprawl_advisor::cleaners::selection_fingerprint(&self.definitions, id)
                    == sprawl_advisor::cleaners::selection_fingerprint(&next.definitions, id),
                _ => true,
            }
    }
}

impl Cleanup {
    pub fn begin_review(&mut self) {
        self.reviewed_tools.get_mut().clear();
        self.reviewed_compressions.get_mut().clear();
        self.reviewed_shrinks.get_mut().clear();
        self.reviewed_edits.get_mut().clear();
        self.drawn_edits.get_mut().clear();
        self.review = true;
    }

    pub fn clear_privacy_selection(&mut self) {
        self.privacy_ticked.clear();
        self.privacy_ok = false;
        self.review = false;
        self.reviewed_tools.get_mut().clear();
        self.reviewed_compressions.get_mut().clear();
        self.reviewed_shrinks.get_mut().clear();
        self.reviewed_edits.get_mut().clear();
        self.drawn_edits.get_mut().clear();
        self.confirmation_selection = None;
        self.measuring = None;
    }

    /// The consent boxes hold only for what they were ticked for: the same ticks, and the same
    /// destination (`bin_on`, the Recycle Bin setting now: "to the Recycle Bin" isn't consent
    /// to delete for good). Anything else clears them, and true: the review shows the new
    /// fates, and nothing runs until they are ticked again.
    pub fn sync_confirmation_selection(&mut self, bin_on: bool) -> bool {
        let next = (self.ticked.clone(), self.privacy_ticked.clone(), self.single.clone(), bin_on);
        if self.confirmation_selection.as_ref() == Some(&next) { return false; }
        self.own_ok = false;
        self.privacy_ok = false;
        self.reviewed_tools.get_mut().clear();
        self.reviewed_compressions.get_mut().clear();
        self.reviewed_shrinks.get_mut().clear();
        self.reviewed_edits.get_mut().clear();
        self.drawn_edits.get_mut().clear();
        self.confirmation_selection = Some(next);
        true
    }

    /// The port's front end: what else the review shows and the consents cover besides the
    /// ticks (how each item is deleted, to the Recycle Bin or for good; the privacy setting),
    /// as one fingerprint. When it changes the consents and the review's receipts go, as when the
    /// ticks change, and true is returned; the first fingerprint told takes nothing away.
    pub fn sync_confirmation_terms(&mut self, terms: u64) -> bool {
        match self.confirmation_terms.replace(terms) {
            Some(old) if old != terms => {
                self.own_ok = false;
                self.privacy_ok = false;
                self.reviewed_tools.get_mut().clear();
                self.reviewed_compressions.get_mut().clear();
                self.reviewed_shrinks.get_mut().clear();
                // what a confirmation showed of each privacy edit was under the old terms
                self.reviewed_edits.get_mut().clear();
                self.drawn_edits.get_mut().clear();
                true
            }
            _ => false,
        }
    }

    pub fn bind(&mut self, next: Option<SelectionContext>) -> bool {
        if self.context.as_ref().zip(next.as_ref()).is_some_and(|(a, b)| a.same(b)) || self.context.is_none() && next.is_none() { return false; }
        // No report for now (the Advisor reading the tree again after a clean-up): the ticks
        // wait, still bound to the findings they were made on, and are reconciled with the next
        // report when it comes. Nothing can run meanwhile: there is nothing to review.
        if next.is_none() {
            let had = self.review || self.single.is_some() || self.armed.is_some() || self.own_ok || self.privacy_ok;
            self.own_ok = false;
            self.privacy_ok = false;
            self.review = false;
            self.single = None;
            self.armed = None;
            self.measuring = None;
            self.reviewed_edits.get_mut().clear();
            self.drawn_edits.get_mut().clear();
            self.gen += 1;
            return had;
        }
        if let Some(old) = &self.context {
            self.ticked.retain(|path| next.as_ref().is_some_and(|n| n.findings.iter().any(|f| key(&f.path) == *path && old.unchanged(f, n))));
            self.privacy_ticked.retain(|path| next.as_ref().is_some_and(|n| n.privacy.iter().any(|f| key(&f.path) == *path && old.unchanged(f, n))));
        }
        self.own_ok = false;
        self.privacy_ok = false;
        self.review = false;
        self.single = None;
        self.armed = None;
        self.ai_ticked.clear();
        // what was counted for the report left is kept with it ([`Cleanup::remembered`])
        let counted = std::mem::take(&mut self.measured);
        if let Some(old) = self.context.take() {
            self.remembered.retain(|(c, _, _)| !c.same(&old));
            self.remembered.push((old, self.gen, counted));
            if self.remembered.len() > REMEMBERED {
                self.remembered.remove(0);
            }
        }
        self.figures += 1;
        self.measuring = None;
        // what a confirmation showed was for the report it was on
        self.reviewed_edits.get_mut().clear();
        self.drawn_edits.get_mut().clear();
        self.gen += 1;
        self.context = next;
        // bound again to a report whose counts are kept, unchanged: they are taken back, each
        // that held when it was left holding now in this generation. Each is shown exact only
        // while what it was counted with (the Keep list, the room, the plan, where it goes) is
        // as it is now ([`Cleanup::counted`]); the rest are counted again.
        if let Some(i) = self.context.as_ref().and_then(|now| self.remembered.iter().position(|(c, _, _)| c.same(now))) {
            let (_, gen, counted) = self.remembered.remove(i);
            for (k, mut c) in counted {
                if c.stamp.gen == gen {
                    c.stamp.gen = self.gen;
                    self.measured.insert(k, c);
                }
            }
        }
        true
    }
}

/// The ticks and the consents, read: the front end draws them, and changes them only through
/// the named steps below.
impl Cleanup {
    /// Ticked findings, by lower-case path.
    pub fn ticked(&self) -> &HashSet<String> {
        &self.ticked
    }

    /// The report generation the ticks were set for.
    pub fn ticked_for(&self) -> Option<u64> {
        self.ticked_for
    }

    /// Ticks carried over a restart as administrator, waiting for the first report.
    pub fn pending(&self) -> Option<&HashSet<String>> {
        self.pending.as_ref()
    }

    /// The review panel is open.
    pub fn is_reviewing(&self) -> bool {
        self.review
    }

    /// "These are my own files and I want them gone" is ticked.
    pub fn own_ok(&self) -> bool {
        self.own_ok
    }

    /// "I understand what each of these removes" is ticked.
    pub fn privacy_ok(&self) -> bool {
        self.privacy_ok
    }

    /// The ticks are the ones Sprawl chose.
    pub fn auto(&self) -> bool {
        self.auto
    }

    /// The finding a one-row review is for, by lower-case path.
    pub fn single(&self) -> Option<&str> {
        self.single.as_deref()
    }

    /// The row a first click armed (R7c), by lower-case path.
    pub fn armed(&self) -> Option<&str> {
        self.armed.as_deref()
    }

    /// Ticked from the AI's suggestion (R9) and not touched since, by lower-case path.
    pub fn ai_ticked(&self) -> &HashSet<String> {
        &self.ai_ticked
    }

    /// Ticked privacy parts, by lower-case path.
    pub fn privacy_ticked(&self) -> &HashSet<String> {
        &self.privacy_ticked
    }

    /// The clean-up running now, if any.
    pub fn running(&self) -> Option<&Running> {
        self.running.as_ref()
    }

    /// The clean-up running now, to poll it or ask it to stop.
    pub fn running_mut(&mut self) -> Option<&mut Running> {
        self.running.as_mut()
    }

    /// The last clean-up's result, shown until dismissed.
    pub fn done(&self) -> Option<&Done> {
        self.done.as_ref()
    }

    /// The number of the result showing (see [`Cleanup::set_done`]): what was said about one
    /// result is told from a later one by it.
    pub fn result_no(&self) -> u64 {
        self.results
    }

    /// The last clean-up's result, to change what it shows (a registry part put back).
    pub fn done_mut(&mut self) -> Option<&mut Done> {
        self.done.as_mut()
    }
}

/// The run, its result and the counts, changed: each step as the front end took it.
impl Cleanup {
    /// The run is over: it is taken out, for its tally (nothing runs after this).
    pub fn take_running(&mut self) -> Option<Running> {
        self.running.take()
    }

    /// The result to show (a run's tally, or one made by hand), or None when it is dismissed.
    pub fn set_done(&mut self, done: Option<Done>) {
        if done.is_some() {
            self.results += 1;
        }
        self.done = done;
    }
}

/// The ticks and the consents, changed: each step as the front end took it.
impl Cleanup {
    /// The ticks carried over a restart as administrator, for the first report, and how many
    /// did not fit on its command line, to say once.
    pub fn carry_over(&mut self, ticks: HashSet<String>, left: usize) {
        self.pending = Some(ticks);
        self.pending_left = left;
    }

    /// The user's pick of compression for the compress item at `k`.
    pub fn set_alg(&mut self, k: String, alg: String) {
        self.algs.insert(k, alg);
        self.figures += 1;
    }

    /// Tick or untick "These are my own files and I want them gone".
    pub fn toggle_own_ok(&mut self) {
        self.own_ok = !self.own_ok;
    }

    /// Tick or untick "I understand what each of these removes".
    pub fn toggle_privacy_ok(&mut self) {
        self.privacy_ok = !self.privacy_ok;
    }

    /// Open the review for the one finding at `k` (its row's Clean up...).
    pub fn review_one(&mut self, k: String) {
        self.single = Some(k);
        self.begin_review();
        self.own_ok = false;
    }

    /// Open the review for the ticks.
    pub fn review_ticks(&mut self) {
        self.single = None;
        self.begin_review();
        self.own_ok = false;
        self.privacy_ok = false;
    }

    /// Back from the review to the list.
    pub fn leave_review(&mut self) {
        self.review = false;
        self.single = None;
    }

    /// Close the review, the rest as it is.
    pub fn close_review(&mut self) {
        self.review = false;
    }

    /// Tick all of `keys`, the user's own now.
    pub fn tick_more(&mut self, keys: impl IntoIterator<Item = String>) {
        self.ticked.extend(keys);
        self.single = None;
        self.own_ok = false;
        self.auto = false;
    }

    /// Untick all of `keys`.
    pub fn untick_many(&mut self, keys: impl IntoIterator<Item = String>) {
        for k in keys {
            self.ticked.remove(&k);
        }
        self.single = None;
        self.own_ok = false;
        self.auto = false;
    }

    /// Take the ticks off `keys`, which left the list (a Keep or a Not now on them), and leave
    /// the rest as they were chosen: Sprawl's stay Sprawl's (`auto`) and the AI's the AI's, as
    /// [`Cleanup::findings_changed`] leaves them. A one-row review or a first click on one of
    /// them goes with it.
    pub fn drop_ticks(&mut self, keys: impl IntoIterator<Item = String>) {
        for k in keys {
            self.ticked.remove(&k);
            self.ai_ticked.remove(&k);
            if self.single.as_deref() == Some(k.as_str()) {
                self.single = None;
            }
            if self.armed.as_deref() == Some(k.as_str()) {
                self.armed = None;
            }
        }
    }

    /// Tick `keys` from the AI's suggestion: marked as the AI's until the user touches them.
    pub fn tick_from_ai(&mut self, keys: impl IntoIterator<Item = String>) {
        for k in keys {
            self.ticked.insert(k.clone());
            self.ai_ticked.insert(k);
        }
        self.single = None;
        self.own_ok = false;
        self.auto = false;
    }

    /// Put back the ticks the Cleaners tab remembers (`keys`).
    pub fn tick_remembered(&mut self, keys: impl IntoIterator<Item = String>) {
        self.ticked.extend(keys);
        self.own_ok = false;
    }

    /// The ticks are `ticked`, what "Tick enough" chose.
    pub fn select_enough(&mut self, ticked: HashSet<String>) {
        self.ticked = ticked;
        self.auto = false;
    }

    /// The ticks are exactly `keys`, a goal's option: nothing else ticked, the review closed.
    pub fn tick_goal(&mut self, keys: HashSet<String>) {
        self.ticked = keys;
        self.ai_ticked.clear();
        self.privacy_ticked.clear();
        self.privacy_ok = false;
        self.own_ok = false;
        self.single = None;
        self.auto = false;
        self.review = false;
    }

    /// Nothing ticked, privacy parts included.
    pub fn untick_all(&mut self) {
        self.ticked.clear();
        self.privacy_ticked.clear();
        self.privacy_ok = false;
        self.single = None;
        self.own_ok = false;
    }

    /// The ticks, the review and the consents all dropped, with the report they were for.
    pub fn forget_ticks(&mut self) {
        self.ticked.clear();
        self.ticked_for = None;
        self.review = false;
        self.single = None;
        self.privacy_ticked.clear();
        self.privacy_ok = false;
        self.ai_ticked.clear();
        self.own_ok = false;
    }

    /// Scan again abandons the review and every pick made for it, even if the scan fails.
    pub fn discard_review_for_rescan(&mut self) {
        self.forget_ticks();
        self.pending = None;
        self.pending_left = 0;
        self.armed = None;
        self.confirmation_selection = None;
        self.clear_privacy_selection();
        self.clear_counts();
    }

    /// `running` started: the review closes and the last result goes.
    pub fn started(&mut self, running: Running) {
        self.review = false;
        self.single = None;
        self.done = None;
        self.running = Some(running);
    }
}

#[cfg(test)]
#[test]
fn revoking_privacy_keeps_normal_ticks_but_closes_the_review() {
    let mut c = Cleanup { privacy_ok: true, review: true, ..Cleanup::default() };
    c.privacy_ticked.insert("private item".into());
    c.ticked.insert("space item".into());
    c.clear_privacy_selection();
    assert!(!c.privacy_ok && !c.review && c.privacy_ticked.is_empty());
    assert!(c.ticked.contains("space item"));
}

pub struct Item {
    pub path: PathBuf,
    pub title: String,
    pub bytes: u64,
    pub state: ItemState,
    /// The rule (a cleaner part) it came from, if any: what it freed is remembered for it.
    pub rule: Option<String>,
    /// It goes to the Recycle Bin (the user's own files, with the setting on).
    pub recycle: bool,
    /// A privacy part's set: not counted in what was freed.
    pub privacy: bool,
    /// The tool command it runs, written into the clean-up log with its output (R7).
    pub command: Option<String>,
    /// Advice shown only if this item actually removed something.
    pub prevention: Option<&'static str>,
    pub learn: bool,
    /// What happens to it (deleted, to the bin, compressed in place...), as the review said.
    pub fate: Fate,
    /// The clean-up is over and its folder is being read again for what is left.
    pub measuring: bool,
}

pub enum ItemState {
    Waiting,
    Running(u64),
    Done(Outcome),
}

pub struct Running {
    items: Vec<Item>,
    rx: Receiver<Msg>,
    stop: Arc<AtomicBool>,

    /// What each item's folder holds now: None when it is gone.
    rescans: Vec<(PathBuf, Option<Tree>)>,
    /// Ticked items that didn't pass the checks again, and why.
    held: Vec<String>,
    /// When Stop was pressed: past [`STOP_WAIT`] the item in hand says it is finishing.
    stop_at: Option<Instant>,
    /// That was said.
    told_wait: bool,
}

/// How long Stop waits for the item in hand before saying it can't be stopped part way. The
/// run is never ended while its worker still acts: its result (what was freed, a compress to
/// record, the rescan) would be lost, and the guards that read `running` would stop guarding
/// (Fable 1.0.4-1.0.5 P2-1). "Close anyway" stays the way out.
const STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// From this window height the selection tray opens its fold by itself (below it, the list
/// needs the room: at the smallest window the full tray left it about 150 pixels).
pub const TRAY_ROOM: f64 = 900.0;

/// The selection tray's fold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fold {
    Closed,
    /// A short window: two rows, no hint, nothing cut.
    Compact,
    /// Everything, the hint and the administrator line too.
    Full,
}

/// How the tray is drawn: whether Restart as administrator sits on the top row, and the fold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrayShape {
    pub admin_on_top: bool,
    pub fold: Fold,
}

/// `more`: the fold is open; `win_h`: the window's height; `admin_waiting`: items need a
/// restart as administrator. That restart stays on the top row whenever the fold is closed
/// or the window is short (review: opened at 1000x600 it fell below the cut).
pub fn tray_shape(more: bool, win_h: f64, admin_waiting: bool) -> TrayShape {
    let short = win_h > 0.0 && win_h < TRAY_ROOM;
    let fold = match (more, short) {
        (false, _) => Fold::Closed,
        (true, true) => Fold::Compact,
        (true, false) => Fold::Full,
    };
    TrayShape { admin_on_top: admin_waiting && fold != Fold::Full, fold }
}

#[derive(Default)]
pub struct Done {
    /// What the run's log says, and the file it was saved to (or why it couldn't be).
    pub summary: String,
    pub log: Option<Result<PathBuf, String>>,
    pub freed: u64,
    /// Items that freed something.
    pub items: usize,
    /// Sent to the Recycle Bin (freed when the bin is emptied), and the items that sent some.
    pub recycled: u64,
    pub recycled_items: usize,
    /// Privacy sets that went, and the browsers that held one back (open).
    pub privacy_items: usize,
    /// Registry parts that went, with the backup each can be put back from.
    pub registry_items: usize,
    pub registry: Vec<sprawl_advisor::regclean::Done>,
    /// The registry parts put back from this result (by backup and part): each keeps its row,
    /// its button replaced by a plain line, so nothing moves under the pointer.
    pub registry_put_back: Vec<(PathBuf, String)>,
    /// What each Put back of this result said, in order: shown under the registry rows, where
    /// it only ever adds below them, so no Put back button moves.
    pub registry_said: Vec<String>,
    pub privacy_open: Vec<String>,
    /// The folders holding the copies of databases edited in this run.
    pub edit_backups: Vec<PathBuf>,
    /// Tools that finished but whose saving couldn't be measured.
    pub unmeasured: usize,
    /// Of `items`: deleted (by Sprawl, or by the program's own command), compressed in place,
    /// copies made links, virtual disks shrunk. Only the first deletes anything.
    pub deleted_items: usize,
    pub compressed_items: usize,
    pub linked_items: usize,
    pub shrunk_items: usize,
    /// Files compressed, found compressed already, and left because a program had them open.
    pub compressed_files: usize,
    pub already_compressed: usize,
    pub in_use: usize,
    /// Left because they were new since the scan, or kept by the user.
    pub kept_new: u64,
    /// Left by "leave what is new" because they were newer than its age limit
    /// ([`sprawl_advisor::clean::Outcome::kept_recent`]).
    pub kept_recent: u64,
    pub kept_chosen: u64,
    pub kept_protected: u64,
    pub first_kept_path: Option<PathBuf>,
    pub problems: Vec<String>,
    pub stopped: bool,
    pub output: Vec<String>,
    pub prevention: Vec<&'static str>,
}

enum Msg {
    Start(usize),
    Progress(usize, u64),
    /// The item's clean-up is over; its folder is being read again.
    Measuring(usize),
    /// (item, how it went, a scan of what is there now: None when it is gone, or not read)
    Finished(usize, Outcome, Option<Option<Tree>>),
    End,
}

/// One folder read again after it was cleaned. A plain walk: exact and quick for one folder,
/// where the volume's MFT (when elevated) would read the whole drive, maybe not yet seeing
/// what was just deleted. The quick listing a scan uses (sizes, times and attributes from the
/// folder entries): the detailed walk opens every file for hidden compression and pins every
/// folder's whole chain, which took many minutes on a 600,000-file Temp folder.
pub fn rescan(p: &std::path::Path) -> std::io::Result<Tree> {
    sprawl_core::walk::inventory(p, &sprawl_advisor::exclusions::progress())
}

/// `path` read again after its clean-up: None when it can't be read (or Stop was pressed,
/// the tree then keeps what it had), Some(None) when it is gone. `detailed` opens every file
/// for its compression (after a compress, where the on-disk sizes are the point).
fn rescan_after(path: &Path, detailed: bool, stop: Option<&Arc<AtomicBool>>) -> Option<Option<Tree>> {
    let path = sprawl_core::local::lexical(path).ok()?;
    let _parent = sprawl_core::local::directory(path.parent().unwrap_or(&path)).ok()?;
    match std::fs::symlink_metadata(&path) {
        Ok(_) => {
            let progress = sprawl_advisor::exclusions::progress();
            // Stop also ends the reading: a watcher passes it on until the walk returns
            let done = Arc::new(AtomicBool::new(false));
            if let Some(stop) = stop {
                let (p, s, d) = (progress.clone(), stop.clone(), done.clone());
                std::thread::spawn(move || {
                    while !d.load(Ordering::Relaxed) {
                        if s.load(Ordering::Relaxed) {
                            p.cancel();
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                });
            }
            let tree = if detailed { sprawl_core::walk::walk(&path, &progress) } else { sprawl_core::walk::inventory(&path, &progress) };
            done.store(true, Ordering::Relaxed);
            tree.ok().map(Some)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}

fn complete_size(scan: Option<&Option<Tree>>) -> Option<u64> {
    match scan? {
        None => Some(0),
        Some(tree) if tree.errors == 0 => tree.nodes.get(sprawl_core::ROOT).map(|n| n.size),
        _ => None,
    }
}

/// A running item's state: a compress by how far through it is (the review's size is the
/// folder's), anything else by what it freed so far.
pub fn running_label(it: &Item, so_far: u64) -> String {
    match it.fate {
        _ if it.measuring => "Measuring what's left...".to_string(),
        Fate::Compress if it.bytes > 0 => format!("Compressing... {}%, {} of {}", (so_far.min(it.bytes) * 100 / it.bytes).min(99), crate::format::size(so_far.min(it.bytes)), crate::format::size(it.bytes)),
        Fate::Compress => "Compressing...".to_string(),
        _ if it.privacy => "Removing...".to_string(),
        _ if it.recycle => format!("To the Recycle Bin... {}", crate::format::size(so_far)),
        _ => format!("Removing... {}", crate::format::size(so_far)),
    }
}

/// The done banner's second line: what happened to the items, by what each did. Only a delete
/// says deleted: compressed, linked and shrunk items are all still there.
pub fn done_words(d: &Done) -> String {
    let mut parts: Vec<String> = Vec::new();
    match (d.deleted_items > 0, d.recycled > 0) {
        (true, true) => parts.push("Caches were deleted for good; your own files are in the Recycle Bin, and their space is freed when the bin is emptied.".into()),
        (false, true) => parts.push("Your files are in the Recycle Bin: Explorer can put them back, and their space is freed when the bin is emptied.".into()),
        (true, false) => parts.push(if d.compressed_items + d.linked_items + d.shrunk_items > 0 { "The caches were deleted for good." } else { "They were deleted for good." }.into()),
        (false, false) => {}
    }
    if d.compressed_items > 0 || d.compressed_files + d.already_compressed > 0 {
        let mut s = format!("Compressed in place: nothing was deleted, every file opens as before{}.", if d.compressed_files > 0 { format!(" ({} compressed)", crate::format::plural(d.compressed_files as u64, "file")) } else { String::new() });
        if d.compressed_files == 0 && d.already_compressed > 0 {
            s = "It was compressed already: nothing was changed or deleted.".into();
        }
        if d.in_use > 0 {
            s += &format!(" {} file(s) a program had open were left as they were: close it and compress again for those.", d.in_use);
        }
        s += " Undo it under Compressed.";
        parts.push(s);
    }
    if d.linked_items > 0 {
        parts.push("Copies now share one file on disk: every path still opens the same content.".into());
    }
    if d.shrunk_items > 0 {
        parts.push("The virtual disk was shrunk in place: nothing inside it was deleted.".into());
    }
    if d.privacy_items > 0 {
        parts.push(PV_DONE.into());
    }
    if let Some(text) = edit_backups_text(&d.edit_backups) {
        parts.push(text);
    }
    if d.registry_items > 0 {
        parts.push(PV_REG_DONE.into());
    }
    if parts.is_empty() {
        parts.push("Nothing was removed.".into());
    }
    parts.join(" ")
}

pub fn succeeded(out: &Outcome) -> bool { !out.stopped && !out.timed_out && !out.tool_unconfirmed && out.problems.is_empty() && out.more_problems == 0 }

/// A compress of `path` that ended (`ok`: with no problems) goes into the Compressed list.
fn note_compressed(list: &mut Vec<sprawl_advisor::memory::Compressed>, path: &str, alg: &str, now: u64, bytes: u64, freed: u64, d: &sprawl_core::wof::Done, ok: bool) {
    // only a pass through every file stops it being offered, which the scan alone can't
    // tell; one stopped or with files busy, changed or failing keeps its retry
    let complete = ok && !d.stopped && d.in_use + d.failed + d.changed == 0;
    let same = |r: &sprawl_advisor::memory::Compressed| r.path.eq_ignore_ascii_case(path);
    // a retry that found nothing more to compress (the files done already are left out of
    // its plan, the busy ones didn't get smaller or are gone) still completes a partial one
    let completes = complete && list.iter().any(|r| same(r) && r.partial);
    // compressed now (some files or all), or found compressed already by an earlier run:
    // recorded, so it can be undone
    if freed == 0 && d.compressed == 0 && !(ok && d.already > 0) && !completes {
        return;
    }
    // an earlier run's saving is kept: a run over files compressed already saves no more
    let earlier = list.iter().filter(|r| same(r)).map(|r| r.saved).max().unwrap_or(0);
    list.retain(|r| !same(r));
    // never over what the folder holds (or, if more, what this run measured)
    let saved = earlier.saturating_add(freed).min(bytes.max(freed));
    list.push(sprawl_advisor::memory::Compressed { path: path.to_string(), alg: alg.to_string(), when: now, saved, size: bytes, partial: !complete });
}

fn review_changed(before: &Finding, now: &Finding) -> bool {
    before.path != now.path || before.risk != now.risk || before.remedy != now.remedy
        || before.action != now.action || before.admin != now.admin || before.command != now.command
        || before.carved != now.carved || before.builtin != now.builtin || before.trusted != now.trusted
}

fn credit_tool(out: &mut Outcome, before: Option<u64>, after: Option<u64>) {
    out.freed = 0;
    if !succeeded(out) { return; }
    match before.zip(after) {
        Some((before, after)) => out.freed = before.saturating_sub(after),
        // done, but unmeasured: told apart from a failure, still credited nothing (Astra)
        None => out.saving_unknown = true,
    }
}

pub fn key(p: &std::path::Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Why a part whose application must be closed can't be cleaned now, or None when it can:
/// one of `exes` runs, a program has one of its files open, or Windows can't say.
fn still_open(path: &std::path::Path, app: &str, exes: &[String]) -> Option<String> {
    let now = sprawl_advisor::procs::running();
    match sprawl_advisor::procs::any_running(exes, now.as_ref()) {
        Some(false) => {}
        Some(true) => return Some(format!("{}: left alone, {app} is open", path.display())),
        None => return Some(format!("{}: left alone, Windows couldn't say whether {app} is open", path.display())),
    }
    let files = sprawl_advisor::inuse::files_on_disk(path, sprawl_advisor::inuse::MAX_FILES);
    if !files.complete {
        return Some(format!("{}: left alone, not every file could be checked for use (unreadable, linked or too many files)", path.display()));
    }
    let files = files.files;
    if files.is_empty() {
        return None;
    }
    match sprawl_advisor::inuse::in_use(&files) {
        Some(names) if names.is_empty() => None,
        Some(names) => Some(format!("{}: left alone, in use by {}", path.display(), names.join(", "))),
        None => Some(format!("{}: left alone, Windows couldn't say which programs use it", path.display())),
    }
}

/// The built-in rules whose command is Windows' own clean-up of the whole PC (C, 1.0.4): DISM
/// on the component store, emptying the Recycle Bin, Disk Clean-up for Windows.old. They act on
/// Windows, not on one account's folders, so the "another account's" gate doesn't apply; they
/// still need administrator where they do (held with "Restart as administrator"), and run only
/// as the built-in pack wrote them. Never a user's or the AI's rule.
pub const MACHINE_WIDE: &[&str] = &["win.component-store", "win.windows-old"];

pub fn machine_wide(f: &Finding) -> bool {
    // (and git's own clean-ups of a repository, D: git acts on the folder it is named)
    f.builtin && f.trusted && matches!(&f.source, Source::Rule(id) if MACHINE_WIDE.contains(&id.as_str())
        || id == sprawl_advisor::devgit::WORKTREE || id == sprawl_advisor::devgit::GIT_GC)
}

/// Why a finding can't be ticked, or None when it can.
pub fn untickable(f: &Finding, counted: bool) -> Option<&'static str> {
    untickable_with(f, counted, || std::env::var_os("USERPROFILE").map(PathBuf::from))
}

/// Why a finding cannot be ticked for the supplied account.
pub fn untickable_in(f: &Finding, counted: bool, home: Option<&Path>) -> Option<&'static str> {
    untickable_with(f, counted, || home)
}

fn untickable_with<P: AsRef<Path>>(f: &Finding, counted: bool, home: impl FnOnce() -> Option<P>) -> Option<&'static str> {
    if !matches!(f.remedy, Remedy::Delete | Remedy::Command) || f.risk == Risk::Red {
        return Some("");
    }
    let Some((action, _)) = clean::action(f) else { return Some("") };
    if !counted {
        return Some("Inside another item");
    }
    // a tool's own clean-up acts on the account running it: only the user's own folders (a
    // compress acts on the files named, for every account alike)
    if matches!(action, Action::Tool { .. }) && !sprawl_advisor::remedies::is_compress(&action) && !machine_wide(f) {
        let mine = home().is_some_and(|home| PathBuf::from(f.path.to_string_lossy().to_lowercase())
            .starts_with(PathBuf::from(home.as_ref().to_string_lossy().to_lowercase())));
        if !mine {
            return Some("Another account's");
        }
    }
    None
}

/// R7c: whether a finding Sprawl doesn't tick may be ticked on a second click: a tip or a
/// folder left behind holding the user's files, made a delete of the whole path to the Recycle
/// Bin. Never Red, a model's finding, a privacy part, another account's, a whole folder of the
/// profile (Downloads, Documents...) or above it, Windows or programs, OneDrive (deleting there
/// deletes in the cloud too), or a tip whose win isn't the folder's size (compress, free up).
pub fn second_try(f: &Finding, counted: bool) -> bool {
    if f.forced_from.is_some() || untickable(f, counted).is_none() || !counted {
        return false;
    }
    if f.risk == Risk::Red || !matches!(f.remedy, Remedy::Info | Remedy::Move) || f.action.is_some() || f.command.is_some() || f.gain.is_some() {
        return false;
    }
    if matches!(f.source, Source::Model(_)) || !f.builtin || f.privacy() || f.other_account() {
        return false;
    }
    // a "probably N copies" tip is a guess from names and sizes: no byte was compared, so
    // no copy is made a delete on it
    // the interrupted-link notice names several files and Sprawl must touch none of them: a
    // "tick it anyway" delete would take only the first (Fable backlog P3-5)
    if matches!(&f.source, Source::Rule(id) if id == sprawl_advisor::dupes::INTERRUPTED || id == sprawl_advisor::dupes::LIKELY || id == clean::RECYCLE_BIN_RULE) {
        return false;
    }
    if second_try_place_refused(&PathBuf::from(f.path.to_string_lossy().to_lowercase())) {
        return false;
    }
    // what the deletion checks would refuse anyway gets no box (they run again at the click,
    // with links and the scan's root, and at Clean up)
    static NEVER: std::sync::OnceLock<sprawl_advisor::safety::Never> = std::sync::OnceLock::new();
    let never = NEVER.get_or_init(sprawl_advisor::safety::Never::default_list);
    never.hit(&f.path.to_string_lossy()).is_none()
}

/// The places [`second_try`] never makes a delete of, by lower-case path.
fn second_try_place_refused(p: &Path) -> bool {
    let low = |v: &str| std::env::var_os(v).map(|x| PathBuf::from(x.to_string_lossy().to_lowercase()));
    // a drive's root, or a file or folder right in it (pagefile.sys, Windows, Users...)
    // (`c:` `\` and a name are three components)
    if p.components().count() <= 3 {
        return true;
    }
    for v in ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData", "OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if low(v).is_some_and(|d| p.starts_with(&d)) {
            return true;
        }
    }
    if let Some(home) = low("USERPROFILE") {
        // the profile, what holds it, and its own folders whole (Downloads, AppData...)
        if home.starts_with(p) || p.parent().is_some_and(|q| q == home) {
            return true;
        }
        for sub in ["appdata\\local", "appdata\\roaming", "appdata\\locallow"] {
            if p == home.join(sub) {
                return true;
            }
        }
    }
    false
}

/// "3 hours" when the scan began an hour or more before `now`; None for a fresh one.
pub fn scan_age_words(began: std::time::SystemTime, now: std::time::SystemTime) -> Option<String> {
    scan_age_words_after(began, now, sprawl_advisor::tuning::get(&sprawl_advisor::tuning::OLD_SCAN_MINUTES))
}

/// [`scan_age_words`] with the warning from `after` minutes (Settings, at least 5).
pub fn scan_age_words_after(began: std::time::SystemTime, now: std::time::SystemTime, after: u64) -> Option<String> {
    let mins = now.duration_since(began).ok()?.as_secs() / 60;
    match mins {
        m if m < after.max(1) => None,
        0..=59 => Some(crate::format::plural(mins, "minute")),
        60..=119 => Some("an hour".into()),
        120..=2879 => Some(format!("{} hours", mins / 60)),
        _ => Some(format!("{} days", mins / 1440)),
    }
}

/// Whether `f` goes to the Recycle Bin instead of being deleted: the user's own files (orange),
/// with Settings > Cleaning's "Send my own files to the Recycle Bin" on (`on`). Caches (green,
/// amber) are deleted: recycling them would free nothing. A program's own clean-up command
/// decides for itself.
pub fn goes_to_bin(f: &Finding, on: bool) -> bool {
    // ticked on a second click: always, whatever the setting (R7c)
    if f.forced_from.is_some() {
        return true;
    }
    // a link (F4) deletes nothing: the kept copy holds the bytes
    on && f.risk >= Risk::Orange && !f.privacy() && !f.links() && !matches!(clean::action(f), Some((Action::Tool { .. }, _)))
}


/// Whether `f` may be in a sum of space, a tick Sprawl makes, the usual set or a suggestion:
/// never a privacy part. The report keeps those apart already; this holds every such place to it.
pub fn counts_as_space(f: &Finding) -> bool {
    !f.privacy()
}

/// What "Tick the safe ones" may tick.
pub fn safe_tick(f: &Finding, counted: bool) -> bool {
    counts_as_space(f) && untickable(f, counted).is_none() && held_in_app(f).is_none()
        && safe_tick_candidate(f) && !f.other_account()
}

/// The rule and size gates for a safe tick, without account or tool checks.
pub fn safe_tick_candidate(f: &Finding) -> bool {
    f.risk == Risk::Green && !sprawl_advisor::remedies::compresses(f) && !sprawl_advisor::remedies::shrinks(f)
        && f.builtin && !f.heuristic() && !matches!(f.source, Source::Model(_)) && f.bytes >= 1 << 20
}

/// It needs administrator rights and this Sprawl doesn't have them: it can be ticked (for a
/// script), but the in-app clean-up holds it back.
pub fn needs_admin(f: &Finding) -> bool {
    clean::action(f).is_some_and(|(_, admin)| admin) && !sprawl_core::is_elevated()
}

/// Why the in-app clean-up holds a ticked item back before it starts: it needs administrator,
/// or (elevated) its command starts a program from a folder the user can change.
pub fn held_in_app(f: &Finding) -> Option<String> {
    if needs_admin(f) {
        return Some("needs administrator: restart as administrator, or save as a script".into());
    }
    match clean::action(f) {
        Some((Action::Tool { command }, _)) => clean::elevated_refusal(&command),
        _ => None,
    }
}


/// The line above a database's side files in the privacy confirmation: what they are and what
/// may happen to them. One wording for both front ends.
pub fn side_files_words(n: usize) -> String {
    let (it, they) = if n == 1 { ("its side file", "It is") } else { ("its side files", "They are") };
    format!("...and {it}, which the browser left when it closed (empty, or its index). {they} copied with it, and SQLite may remove {}:", if n == 1 { "it" } else { "them" })
}

/// A privacy edit's `action` held to `shown`, the rows its confirmation showed
/// ([`Cleanup::edit_ceiling`]): never more than that. Anything else is left as it is.
fn cap_edit(action: &mut Action, shown: Option<u64>) {
    if let (Action::Edit { rows, .. }, Some(shown)) = (action, shown) {
        *rows = (*rows).min(shown);
    }
}

/// Why the run would leave `f` as it is: [`held_in_app`], or a Recycle Bin it should go to
/// that its drive doesn't have (a network drive). Sprawl never deletes for good instead.
/// `bin_on`: Settings > Cleaning, "Send my own files to the Recycle Bin".
pub fn held_here(f: &Finding, bin_on: bool) -> Option<String> {
    held_in_app(f).or_else(|| {
        let why = goes_to_bin(f, bin_on).then(|| sprawl_advisor::recycle::no_bin(&f.path)).flatten()?;
        Some(format!("{why}, so it would stay: Sprawl doesn't delete for good what is meant for the bin. Turn \"Send my own files to the Recycle Bin\" off in Settings to delete such files for good"))
    })
}

/// Of `among`, the keys of the findings that are there and can be ticked.
pub fn still_tickable(findings: &[Finding], counted: &[bool], among: &HashSet<String>) -> HashSet<String> {
    findings.iter().zip(counted).filter(|(f, c)| untickable(f, **c).is_none()).map(|(f, _)| key(&f.path)).filter(|k| among.contains(k)).collect()
}

/// What "Tick the safe ones" ticks: what comes back by itself, from Sprawl's own rules (not a
/// guess by shape), inside the user's own profile, 1 MB or more. `quiet`: what the report keeps
/// out of the way.
pub fn safe_ticks(findings: &[Finding], counted: &[bool], quiet: &HashSet<String>) -> HashSet<String> {
    findings.iter().zip(counted).filter(|(f, c)| safe_tick(f, **c) && !quiet.contains(&key(&f.path))).map(|(f, _)| key(&f.path)).collect()
}

/// What "Tick enough for `need` bytes" ticks, and what that frees: the plan's choice (green
/// first, then amber). `may_pick`: whether the goal may pick a finding at all.
pub fn enough_ticks(findings: &[Finding], counted: &[bool], quiet: &HashSet<String>, need: u64, may_pick: impl Fn(&Finding) -> bool) -> (HashSet<String>, u64) {
    // never what can't be undone (emptying the bin, Windows.old) or git's removals: the user
    // ticks those by hand (Fable 1.0.4-1.0.5 P2-5)
    let allowed: Vec<bool> = findings.iter().zip(counted).map(|(f, &c)| c && !quiet.contains(&key(&f.path)) && may_pick(f)).collect();
    let plan = sprawl_advisor::plan::plan(findings, &allowed, need);
    let ticked: HashSet<String> = plan.picked.iter().filter(|&&i| !sprawl_advisor::remedies::compresses(&findings[i]) && !sprawl_advisor::remedies::shrinks(&findings[i]) && counts_as_space(&findings[i]) && untickable(&findings[i], counted[i]).is_none() && held_in_app(&findings[i]).is_none()).map(|&i| key(&findings[i].path)).collect();
    let bytes = findings.iter().filter(|f| ticked.contains(&key(&f.path))).map(|f| f.bytes).sum();
    (ticked, bytes)
}

/// R7c: `f` as the second click on its row makes it: a delete of the whole path to the Recycle
/// Bin. It is not ticked before the deletion checks pass for it as such.
pub fn forced_delete(f: &Finding) -> Finding {
    let mut g = f.clone();
    g.forced_from = Some(g.remedy);
    g.remedy = Remedy::Delete;
    g.risk = g.risk.max(Risk::Orange);
    g.on_path = true;
    // Sprawl writes this command itself (the same Remove a left-behind folder gets)
    g.trusted = true;
    g.set_action(Action::Remove, false);
    g.evidence.push("You ticked this yourself: all of it goes to the Recycle Bin".into());
    g
}

/// What a review shows: the findings that would run (with their place in the list), and those
/// held back, each with its reason.
pub type ReviewSplit = (Vec<(usize, Finding)>, Vec<(Finding, String)>);

/// The reviewed selection: what every figure the review, the Cleaners tab and the AI's count
/// show is counted in, and what the run is planned from ([`Cleanup::selection`],
/// [`Cleanup::plan_run`]). It is the plan the ticks make (the run's
/// [`clean::Spare::plan_roots`]), where each item goes (the Recycle Bin setting), and the
/// report's generation ([`Cleanup::gen`]: a new report, or a finding's action or setting
/// changed). Each finding's action, as it is now, is read with it ([`Selection::stamp`]), and a
/// count sent to the bin keeps the room the bin had. A figure is shown exact only when it was
/// counted in the selection as it is now ([`Cleanup::review_size`]).
#[derive(Clone, Debug)]
pub struct Selection {
    gen: u64,
    roots: Arc<Vec<PathBuf>>,
    bin_on: bool,
    rooms: Arc<std::collections::HashMap<String, u64>>,
    /// The Keep list as the worker would load it ([`Cleanup::set_keeps`]), None when it
    /// couldn't be read: every count is made with it, never with one its caller brings.
    keep: Option<Arc<Vec<PathBuf>>>,
}

/// What a count of one finding was made in, by [`Selection::stamp`]: equal to the stamp the
/// selection gives now, or the count isn't shown as exact.
#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    gen: u64,
    action: Option<Action>,
    /// The plan's items that bear on what it takes ([`clean::plan_context`]), for every path
    /// its action touches (a privacy set's files may be in several folders).
    context: Vec<PathBuf>,
    to_bin: bool,
    /// Sent to the Recycle Bin: the room it had when read for the reviewed plan (None: not
    /// read).
    room: Option<u64>,
    /// The Keep list it was counted with ([`Cleanup::set_keeps`]): one added since, here or in
    /// another window, leaves more than was counted.
    keep: Option<Arc<Vec<PathBuf>>>,
}

impl Selection {
    /// The Recycle Bin setting it was made with.
    pub fn bin_on(&self) -> bool {
        self.bin_on
    }

    /// What a count of `f` is made in, in this selection.
    pub fn stamp(&self, f: &Finding) -> Stamp {
        let action = clean::action(f).map(|(a, _)| a);
        let own: Vec<PathBuf> = match &action {
            Some(Action::Set { files, .. }) => files.clone(),
            Some(Action::Edit { file, .. }) => vec![file.clone()],
            _ => vec![f.path.clone()],
        };
        let mut context: Vec<PathBuf> = own.iter().flat_map(|p| clean::plan_context(&self.roots, p)).filter(|r| !own.iter().any(|o| key(o) == key(r))).collect();
        context.sort();
        context.dedup();
        let to_bin = goes_to_bin(f, self.bin_on);
        let room = if to_bin { self.rooms.get(&drive_of(&f.path)).copied() } else { None };
        Stamp { gen: self.gen, action, context, to_bin, room, keep: self.keep.clone() }
    }

    /// This selection with the Keep list `keep` as just read (None: it couldn't be read, and
    /// nothing is counted or read in it).
    pub fn with_keep(self, keep: Option<Vec<PathBuf>>) -> Selection {
        Selection { keep: keep.map(Arc::new), ..self }
    }

    /// The count of `f` to make in this selection, on any thread; None when Sprawl doesn't
    /// run it.
    pub fn job(&self, f: &Finding) -> Option<CountJob> {
        let keep = self.keep.clone()?;
        let stamp = self.stamp(f);
        let action = stamp.action.clone()?;
        Some(CountJob { path: f.path.clone(), action, stamp, roots: self.roots.clone(), keep })
    }
}

/// A count of what the run would free for one finding, with the [`Stamp`] of the selection it
/// was made in and, sent to the Recycle Bin, the room the bin had then. Made only by a
/// [`CountJob`].
#[derive(Clone, Debug, PartialEq)]
pub struct Counted {
    pub bytes: u64,
    stamp: Stamp,
    /// The drive, for the bin's room.
    drive: String,
}

impl Counted {
    /// Where the item goes, as counted: to the Recycle Bin, or deleted for good.
    pub fn to_bin(&self) -> bool {
        self.stamp.to_bin
    }

    /// It is a count of `f` made in `sel` (as it is now).
    pub fn is_of(&self, sel: &Selection, f: &Finding) -> bool {
        self.stamp == sel.stamp(f)
    }
}

/// One count to make ([`Selection::job`]).
pub struct CountJob {
    pub path: PathBuf,
    action: Action,
    stamp: Stamp,
    roots: Arc<Vec<PathBuf>>,
    /// The Keep list of the selection it was made in: what the count leaves.
    keep: Arc<Vec<PathBuf>>,
}

/// Tests (this crate's, and a front end's with feature `test-support`): the Recycle Bin's room
/// for paths under each folder (none: no limit), so no test reads the real bin.
#[cfg(any(test, feature = "test-support"))]
pub static TEST_ROOMS: std::sync::Mutex<Vec<(PathBuf, u64)>> = std::sync::Mutex::new(Vec::new());

/// Tests: each read of the Recycle Bin's room, with the thread it was made on (a count's worker
/// reads it, never the window's thread).
#[cfg(any(test, feature = "test-support"))]
pub static TEST_ROOM_READS: std::sync::Mutex<Vec<(PathBuf, std::thread::ThreadId)>> = std::sync::Mutex::new(Vec::new());

/// The room the Recycle Bin for `path` has now (0 where there is none).
fn bin_room(path: &Path) -> u64 {
    #[cfg(any(test, feature = "test-support"))]
    TEST_ROOM_READS.lock().unwrap().push((path.to_path_buf(), std::thread::current().id()));
    #[cfg(any(test, feature = "test-support"))]
    return TEST_ROOMS.lock().unwrap().iter().find(|(d, _)| path.starts_with(d)).map_or(u64::MAX, |r| r.1);
    #[cfg(not(any(test, feature = "test-support")))]
    sprawl_advisor::recycle::bin_for(path).map_or(0, |b| b.room)
}

/// What a count's end wakes (the port's window: its figures are taken in on the wake). Set once.
static COUNTED_WAKE: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

/// Gives the counts of [`Cleanup::measure_to`] a way to wake the front end when one ends (a
/// front end that polls on a timer needs none).
pub fn wake_counts_with(f: impl Fn() + Send + Sync + 'static) {
    let _ = COUNTED_WAKE.set(Box::new(f));
}

/// A held item's line at the press: "`title`: not cleaned, `why`", the reason carried on after
/// the comma (one written as a sentence of its own, "The browser didn't close cleanly...", starts
/// lower case there; a name such as "SQLite" keeps its capitals).
pub fn not_cleaned(title: &str, why: &str) -> String {
    let mut chars = why.chars();
    let why = match (chars.next(), chars.next()) {
        (Some(first), Some(second)) if first.is_uppercase() && second.is_lowercase() => format!("{}{}", first.to_lowercase(), &why[first.len_utf8()..]),
        _ => why.to_string(),
    };
    format!("{title}: not cleaned, {why}")
}

/// The drive of `path`, as a key.
fn drive_of(path: &Path) -> String {
    path.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).unwrap_or_default()
}

impl CountJob {
    /// What the run would take, by its own tests, with what `spare` leaves, in the selection's
    /// plan and sent where the run sends it ([`clean::preview_to`], `keep` its biggest files),
    /// and the count to keep; None where Sprawl can't count it (a program's own command).
    pub fn preview(&self, spare: &clean::Spare, keep: usize) -> Option<(clean::Preview, Counted)> {
        // the selection's Keep list, whatever `spare` holds: a count made with another list
        // must not be kept as one of this selection's
        self.preview_until(spare, keep, &|| false)
    }

    /// [`preview`](Self::preview), given up between folders once `stop` says so (None).
    pub fn preview_until(&self, spare: &clean::Spare, keep: usize, stop: &dyn Fn() -> bool) -> Option<(clean::Preview, Counted)> {
        let spare = clean::Spare { plan_roots: Some(self.roots.clone()), keep: self.keep.to_vec(), ..spare.clone() };
        let p = clean::preview_until(&self.path, &self.action, &spare, keep, self.stamp.to_bin, stop)?;
        let c = Counted { bytes: p.bytes, stamp: self.stamp.clone(), drive: drive_of(&self.path) };
        Some((p, c))
    }
}

/// The saved memory file's time and size ([`sprawl_advisor::memory::saved_stamp`]).
pub type SavedStamp = Option<(std::time::SystemTime, u64)>;

/// The Keep list a run's worker would load now ([`sprawl_advisor::memory::refresh_keeps`]: the
/// app's own list with what is saved, another window's Keeps included, each entry resolved as
/// the worker resolves it). The counts are made with it, and [`Cleanup::set_keeps`] is given it:
/// a count is exact only against the list the worker would use. The saved file is read again
/// only when the app's own list, or the file's time or size, changed since the last read.
#[derive(Default)]
pub struct WorkerKeeps {
    basis: Option<(Vec<PathBuf>, SavedStamp)>,
    list: Option<Result<Vec<PathBuf>, String>>,
}

impl WorkerKeeps {
    /// The list for `own` (the app's Keep list) and `saved` (the saved file's time and size,
    /// [`sprawl_advisor::memory::saved_stamp`]); `refresh` reads the saved list into it, as
    /// the worker does. Err: it couldn't be read, and no count is exact.
    pub fn now(&mut self, own: Vec<PathBuf>, saved: Option<(std::time::SystemTime, u64)>, refresh: impl FnOnce(&mut Vec<PathBuf>) -> Result<(), String>) -> Result<Vec<PathBuf>, String> {
        let basis = (own, saved);
        if self.basis.as_ref() != Some(&basis) || self.list.is_none() {
            let mut list = basis.0.clone();
            self.list = Some(refresh(&mut list).map(|()| list));
            self.basis = Some(basis);
        }
        self.list.clone().unwrap_or_else(|| Err("the Keep list wasn't read".into()))
    }
}

/// One item of a run as its worker takes it: the path, what is done to it, the application
/// that must be closed (with its programs), whether it goes to the Recycle Bin, whether it is
/// a privacy set, the external command or the compression exactly as the review showed it, and
/// for a privacy part what its review showed of it ([`PlannedRun::bind_privacy`]; None: unbound,
/// as in 1.0.16).
type Work = (PathBuf, Action, Option<(String, Vec<String>)>, bool, bool, Option<clean::ReviewedExternal>, Option<sprawl_advisor::remedies::ReviewedCompression>, Option<clean::Shown>);

fn mutation_paths<'a>(path: &'a Path, action: &'a Action) -> impl Iterator<Item = &'a Path> {
    let (first, members) = match action {
        Action::Set { files, .. } => (None, files.as_slice()),
        Action::Edit { file, .. } => (Some(file.as_path()), &[][..]),
        Action::Link { keep, copies } => (Some(keep.as_path()), copies.as_slice()),
        _ => (None, &[][..]),
    };
    let path = (!matches!(action, Action::Reg { .. })).then_some(path);
    path.into_iter().chain(first).chain(members.iter().map(PathBuf::as_path))
}

/// A privacy part's work: flagged so, or one that edits, deletes a browser's set or removes
/// registry values, whatever its flag says.
fn privacy_work(w: &Work) -> bool {
    w.4 || matches!(w.1, Action::Set { .. } | Action::Edit { .. } | Action::Reg { .. })
}

/// A run as [`Cleanup::plan_run`] made it: each piece of work with its row, in the order they
/// run. Only `plan_run` makes one and only [`Running::start`] takes it, so no work or row is
/// built or paired by hand.
pub struct PlannedRun {
    work: Vec<Work>,
    items: Vec<Item>,
    /// The plan's items as the review had them ([`Cleanup::plan_keys`]): with the work's own,
    /// they are the run's [`clean::Spare::plan_roots`].
    roots: Vec<PathBuf>,
    scan_volumes: Option<Vec<crate::drives::VolumeStamp>>,
}

impl PlannedRun {
    pub fn bind_scan_volumes(&mut self, volumes: &[crate::drives::VolumeStamp], probe: impl FnMut(&Path) -> Option<crate::drives::VolumeStamp>) -> Result<(), String> {
        crate::drives::verify_scan_volumes(volumes, self.work.iter().flat_map(|w| mutation_paths(&w.0, &w.1)), probe)?;
        self.scan_volumes = Some(volumes.to_vec());
        Ok(())
    }

    /// The rows, one per piece of work, in the order they run.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Binds every privacy part of the run to what the review that confirmed it showed of it
    /// (`shown`, by the part's path key): its worker holds the part whole when what it finds
    /// differs, and a privacy part `shown` doesn't hold runs nothing ([`clean::Shown::Missing`]).
    /// The binding travels with each piece of work: nothing of it outlives this run. The port's
    /// clean-up calls it; 1.0.16's front end never does, and runs as it always has.
    pub fn bind_privacy(&mut self, shown: &std::collections::HashMap<String, clean::Shown>) {
        for w in &mut self.work {
            if privacy_work(w) {
                w.7 = Some(shown.get(&key(&w.0)).cloned().unwrap_or(clean::Shown::Missing));
            }
        }
    }

    /// The first privacy part of the run bound to nothing its review showed (by its flag or by
    /// what it does: a browser set, a database edit, a registry part), if any.
    pub fn unbound(&self) -> Option<&Path> {
        self.work.iter().find(|w| privacy_work(w) && w.7.is_none()).map(|w| w.0.as_path())
    }

    /// What each piece of work is bound to, in the order they run ([`bind_privacy`](Self::bind_privacy)).
    pub fn shown(&self) -> Vec<Option<&clean::Shown>> {
        self.work.iter().map(|w| w.7.as_ref()).collect()
    }

    /// What each piece of work does, in the order they run (a privacy edit's rows already held
    /// to what its confirmation showed).
    pub fn actions(&self) -> Vec<&Action> {
        self.work.iter().map(|w| &w.1).collect()
    }
}

impl Cleanup {
    /// Whether the ticks are bound to this tree and this report (its findings, privacy parts
    /// and cleaner definitions) as they are now.
    pub fn bound_to(&self, tree: Option<Arc<Tree>>, report: Option<(&[Finding], &[Finding], &[sprawl_advisor::cleaners::CleanerDef])>) -> bool {
        self.context.as_ref().zip(tree).zip(report).is_some_and(|((old, tree), (findings, privacy, definitions))|
            old.tree.upgrade().is_some_and(|previous| Arc::ptr_eq(&previous, &tree))
                && old.findings == findings && old.privacy == privacy && old.definitions == definitions)
    }

    /// An explicit user change to a finding keeps their ticks, but requires fresh consent.
    pub fn accept_context(&mut self, next: Option<SelectionContext>) {
        self.context = next;
        self.own_ok = false;
        self.privacy_ok = false;
        self.measured.clear();
        self.figures += 1;
        self.measuring = None;
        self.gen += 1;
    }

    /// The ticks carried over a restart as administrator become report `gen`'s ticks: how many
    /// did not fit on that restart's command line, to say once.
    pub fn adopt_pending(&mut self, ticked: HashSet<String>, gen: u64) -> usize {
        self.ticked = ticked;
        self.ticked_for = Some(gen);
        self.auto = false;
        self.pending = None;
        std::mem::take(&mut self.pending_left)
    }

    /// Report `gen` keeps the ticks the user chose that still apply (`kept`).
    pub fn keep_ticks(&mut self, kept: HashSet<String>, gen: u64) {
        self.ticked = kept;
        self.ticked_for = Some(gen);
        self.review = false;
        self.single = None;
    }

    /// Report `gen` starts with nothing ticked.
    pub fn no_ticks(&mut self, gen: u64) {
        self.ticked.clear();
        self.ticked_for = Some(gen);
        self.review = false;
        self.own_ok = false;
        self.single = None;
        self.auto = false;
    }

    /// The ticked findings of a report, in list order (index, finding). Which of them another
    /// covers is decided by the ticked items only ([`crate::advisor_logic::covered_by_ticked`]),
    /// not by the report-wide `counted`: a ticked row inside an unticked one (a parent the
    /// report gained after the tick) still runs. `counted` is kept for the front ends' calls.
    pub fn ticked_findings(&self, findings: &[Finding], counted: &[bool]) -> Vec<(usize, Finding)> {
        let _ = counted;
        self.ticked_findings_in(findings, |i| untickable(&findings[i], true).is_none())
    }

    /// [`ticked_findings`](Self::ticked_findings) with the front end's own "can it be ticked"
    /// for finding `i` (the port: judged for the account it was given). Coverage is still by
    /// the ticked items only.
    pub fn ticked_findings_in(&self, findings: &[Finding], tickable: impl Fn(usize) -> bool) -> Vec<(usize, Finding)> {
        findings
            .iter()
            .enumerate()
            .filter(|(i, f)| {
                let k = key(&f.path);
                let chosen = match &self.single {
                    Some(one) => *one == k,
                    None => self.ticked.contains(&k),
                };
                // one a ticked item covers doesn't run (nor count) on its own
                chosen && tickable(*i) && (self.single.is_some() || !crate::advisor_logic::covered_by_ticked(findings, f, &self.ticked))
            })
            .map(|(i, f)| (i, self.with_choices(f)))
            .collect()
    }

    /// `f` as the user set it up: a compress with the algorithm they picked. The clean-up's
    /// checks then run on that command.
    pub fn with_choices(&self, f: &Finding) -> Finding {
        self.algs.get(&key(&f.path))
            .and_then(|alg| sprawl_advisor::remedies::with_compress_alg(f, alg))
            .unwrap_or_else(|| f.clone())
    }

    /// The algorithm a compress item will use: the user's pick, or the one Sprawl chose.
    pub fn compress_alg_of(&self, f: &Finding) -> Option<String> {
        let f = self.with_choices(f);
        match sprawl_advisor::clean::action(&f) {
            Some((sprawl_advisor::clean::Action::Tool { command }, _)) => sprawl_advisor::remedies::compress_alg(&command).map(str::to_string),
            _ => None,
        }
    }

    /// The ticked ones of a report's privacy parts. Never for a one-row review.
    pub fn ticked_privacy(&self, privacy: &[Finding]) -> Vec<Finding> {
        if self.single.is_some() {
            return Vec::new();
        }
        privacy.iter().filter(|f| self.privacy_ticked.contains(&key(&f.path))).cloned().collect()
    }

    /// Tick or untick the privacy part at `k` (the user's own tick: the only way one is ticked).
    pub fn toggle_privacy(&mut self, k: String) {
        if !self.privacy_ticked.remove(&k) {
            self.privacy_ticked.insert(k);
        }
        self.privacy_ok = false;
        self.single = None;
    }

    /// Tick or untick the finding at `f`.
    pub fn toggle(&mut self, f: String) {
        // the user's own now
        self.ai_ticked.remove(&f);
        if !self.ticked.remove(&f) {
            self.ticked.insert(f);
        }
        // the ticks are what counts now, and a changed set is confirmed again
        self.single = None;
        self.own_ok = false;
        self.auto = false;
    }

    /// R7c: a click on a row Sprawl doesn't tick. The first arms it (false: the row says why it
    /// isn't ticked); the second disarms it (true: it may be made a delete and ticked).
    pub fn second_click(&mut self, k: &str) -> bool {
        if self.armed.as_deref() != Some(k) {
            self.armed = Some(k.to_string());
            return false;
        }
        self.armed = None;
        true
    }

    /// R7c: tick the row a second click made a delete, once the deletion checks passed for it.
    pub fn tick_forced(&mut self, k: String) {
        self.ticked.insert(k);
        self.single = None;
        self.own_ok = false;
        self.auto = false;
    }

    /// R7c: tick finding `i` of `findings`, which a second click made a delete of its whole
    /// path ([`forced_delete`]; `findings[i]` is that delete now). What it holds is inside
    /// another item from now on, as in a report made so
    /// ([`crate::advisor_logic::inside_another`]): `counted` is made again, and a covered
    /// finding's tick goes. Preview and the run then take each file once, in one item.
    pub fn tick_promoted(&mut self, i: usize, findings: &[Finding], counted: &mut Vec<bool>) {
        let Some(at) = findings.get(i).map(|f| f.path.clone()) else { return };
        self.tick_forced(key(&at));
        self.recount(findings, counted);
    }

    /// The report's findings changed (some added, such as duplicates or the AI's; some gone):
    /// `counted` is made again ([`crate::advisor_logic::counted_of`]), and a ticked row that a
    /// ticked item covers now loses its tick ([`crate::advisor_logic::covered_by_ticked`]).
    pub fn findings_changed(&mut self, findings: &[Finding], counted: &mut Vec<bool>) {
        self.recount(findings, counted);
    }

    /// `counted` made again for `findings`; the ticks go from rows a ticked item covers (an
    /// item nobody ticked takes no tick).
    fn recount(&mut self, findings: &[Finding], counted: &mut Vec<bool>) {
        *counted = crate::advisor_logic::counted_of(findings);
        let ticked = self.ticked.clone();
        for f in findings.iter().filter(|f| crate::advisor_logic::covered_by_ticked(findings, f, &ticked)) {
            let k = key(&f.path);
            self.ticked.remove(&k);
            self.ai_ticked.remove(&k);
        }
    }

    /// Tick all of `keys` (a cleaner's part), or untick them when they are all ticked already.
    pub fn tick_many(&mut self, keys: Vec<String>) {
        if keys.is_empty() {
            return;
        }
        if keys.iter().all(|k| self.ticked.contains(k)) {
            for k in &keys {
                self.ticked.remove(k);
            }
        } else {
            self.ticked.extend(keys);
        }
        self.single = None;
        self.own_ok = false;
        self.auto = false;
    }

    /// The ticks are `safe`, the ones Sprawl chose (on the user's request).
    pub fn select_safe(&mut self, safe: HashSet<String>) {
        self.ticked = safe;
        self.single = None;
        self.own_ok = false;
        self.auto = true;
    }

    /// A count of what the ticked "up to" findings would free is still going.
    pub fn is_measuring(&self) -> bool {
        self.measuring.is_some()
    }

    /// The review's figures were asked for while a count was going, which may be of another
    /// selection: one more count is owed, of the selection as it is when that one ends
    /// ([`Cleanup::recount_due`]).
    pub fn owe_recount(&mut self) {
        self.recount_owed = true;
    }

    /// A count is owed ([`Cleanup::owe_recount`]) and none is going: true once, and it is
    /// owed no more.
    pub fn recount_due(&mut self) -> bool {
        let due = self.recount_owed && self.measuring.is_none();
        if due {
            self.recount_owed = false;
        }
        due
    }

    /// The reviewed selection as it is now, with the Recycle Bin setting `bin_on`: every
    /// figure is counted in one, whoever asks for it (the review, Preview, the AI's question),
    /// and the run is planned from one ([`Cleanup::plan_run`]).
    pub fn selection(&self, bin_on: bool) -> Selection {
        self.selection_of(self.plan_keys(), bin_on)
    }

    /// The selection whose plan is `roots` (path keys), with everything else as it is now.
    fn selection_of(&self, roots: Vec<PathBuf>, bin_on: bool) -> Selection {
        let keep = (!self.keeps_unknown).then(|| Arc::new(self.keeps.clone()));
        Selection { gen: self.gen, roots: Arc::new(roots), bin_on, rooms: self.bin_rooms.clone(), keep }
    }

    /// The report's generation: it moves with a new report, a finding's action or setting
    /// changed, and the counts forgotten. A count made before it moved is not exact now.
    pub fn gen(&self) -> u64 {
        self.gen
    }

    /// One number for everything the figures every display shows are worked out from
    /// ([`Cleanup::review_size`]): the counts and the report's generation, the Recycle Bin's
    /// room and the plan it was read for, the plan the ticks make, and the Recycle Bin setting
    /// `bin_on`. The same number gives the same figures (a front end's memo key).
    pub fn figures_key(&self, bin_on: bool) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut plan = self.plan_keys();
        plan.sort();
        (self.gen, self.figures, bin_on, plan).hash(&mut h);
        h.finish()
    }

    /// Keep `c`, the count of the finding at `k`.
    pub fn note_counted(&mut self, k: String, c: Counted) {
        self.measured.insert(k, c);
        self.figures += 1;
    }

    /// Forget every count (a new report).
    pub fn clear_counts(&mut self) {
        self.measured.clear();
        self.figures += 1;
        self.gen += 1;
    }

    /// What `f` would free, as counted in the selection as it is now (`bin_on`, the setting);
    /// None when it wasn't counted so.
    pub fn counted(&self, f: &Finding, bin_on: bool) -> Option<u64> {
        if self.keeps_unknown {
            return None;
        }
        let c = self.measured.get(&key(&f.path))?;
        (c.stamp == self.selection(bin_on).stamp(f)).then_some(c.bytes)
    }

    /// `f` was counted in the selection as it is now ([`Cleanup::counted`]).
    pub fn measured_now(&self, f: &Finding, bin_on: bool) -> bool {
        self.counted(f, bin_on).is_some()
    }

    /// Whether the count `c` of the item at `k`, sent to the Recycle Bin, may not fit: the bin's
    /// room on its drive, as last read for the whole plan as it is now ([`Cleanup::read_plan_rooms`]),
    /// must hold every item the plan sends there, each counted from the current selection with
    /// that room, and `c` too when it isn't one of them. Anything not known (the room not read
    /// for this plan or this setting, an item on the drive not counted so) may not fit: the run
    /// holds what doesn't fit, so the figure is "up to".
    fn bin_overflows(&self, k: &str, c: &Counted, bin_on: bool) -> bool {
        let Some(bp) = &self.bin_plan else { return true };
        let mut plan = self.plan_keys();
        plan.sort();
        if bp.plan != plan || bp.bin_on != bin_on {
            return true;
        }
        let room = self.bin_rooms.get(&c.drive).copied();
        let sel = self.selection(bin_on);
        let mut sum = 0u64;
        let mine = bp.drives.get(&c.drive).map_or(&[][..], Vec::as_slice);
        // each counted in the selection as it is now, by its whole stamp (its action and the
        // plan's items beside it too): a count from another selection doesn't add up here
        for item in mine {
            match self.measured.get(&key(&item.path)) {
                Some(m) if m.stamp.to_bin && m.is_of(&sel, item) && m.stamp.room == room && m.drive == c.drive => sum = sum.saturating_add(m.bytes),
                _ => return true,
            }
        }
        if !mine.iter().any(|m| key(&m.path) == k) {
            sum = sum.saturating_add(c.bytes);
        }
        room.is_none_or(|r| sum > r)
    }

    /// Read the Recycle Bin's room again for every drive the plan as it is now sends items to
    /// (`plan`: its findings; `bin_on`, the setting), and note which items those are: a figure
    /// sent there is exact only when all of them are counted with that room
    /// ([`Cleanup::review_size`]). Called before any count is looked up, so a cached count made
    /// with another room isn't taken as current.
    pub fn read_plan_rooms(&mut self, plan: &[Finding], bin_on: bool) {
        self.read_bin_rooms(plan, bin_on);
        let mut drives: std::collections::HashMap<String, Vec<Finding>> = std::collections::HashMap::new();
        for f in plan.iter().filter(|f| goes_to_bin(f, bin_on)) {
            drives.entry(drive_of(&f.path)).or_default().push(f.clone());
        }
        let mut keys = self.plan_keys();
        keys.sort();
        self.bin_plan = Some(BinPlan { plan: keys, bin_on, drives });
        self.figures += 1;
    }

    /// Read again the Recycle Bin's room on each drive that `findings` sent there (`bin_on`)
    /// would use: counts made with another room are no longer exact ([`Stamp`]).
    pub fn read_bin_rooms(&mut self, findings: &[Finding], bin_on: bool) {
        let mut rooms = std::collections::HashMap::new();
        for f in findings.iter().filter(|f| goes_to_bin(f, bin_on)) {
            rooms.entry(drive_of(&f.path)).or_insert_with(|| bin_room(&f.path));
        }
        if !rooms.is_empty() {
            let mut all = (*self.bin_rooms).clone();
            all.extend(rooms);
            self.bin_rooms = Arc::new(all);
            self.figures += 1;
        }
    }

    /// The Keep list as the run's worker would load it now ([`WorkerKeeps`]): one other than
    /// the counts were made with makes them no longer exact (a Keep added after a count, in this
    /// window or another, leaves more than it counted).
    pub fn set_keeps(&mut self, keeps: &[PathBuf]) {
        if self.keeps != keeps || self.keeps_unknown {
            self.keeps = keeps.to_vec();
            self.keeps_unknown = false;
            // each count carries the list it was made with ([`Stamp`]): one made with another
            // is no longer exact
            self.figures += 1;
        }
    }

    /// The Keep list the worker would load couldn't be read: no count is exact until it can be.
    pub fn keeps_unreadable(&mut self) {
        if !self.keeps_unknown {
            self.keeps_unknown = true;
            self.figures += 1;
        }
    }

    /// A count of what `f` frees may differ from the scan's figure, so it is shown "up to"
    /// until counted: an estimate, a whole delete (an id proves which folder it is, not
    /// what in it will go: anything new or changed inside stays), or a duplicate link run (each
    /// copy is compared again first, and one that differs or changed stays). A link run has no
    /// count ([`clean::preview_to`]): it stays "up to".
    pub fn needs_count(&self, f: &Finding, bin_on: bool) -> bool {
        let _ = bin_on;
        f.estimate() || matches!(f.action, Some(Action::Remove) | Some(Action::Clear { days: 0 }) | Some(Action::Link { .. }))
    }

    /// Count again, on a thread, what the run would free for each of `findings` whose figure
    /// may differ from the scan's ([`Cleanup::needs_count`]), in the selection as it is now
    /// (`bin_on`, the setting), with the Keep list `spare` holds, as the run counts it; the
    /// answers replace the earlier ones as they come.
    pub fn measure_to(&mut self, findings: Vec<Finding>, spare: clean::Spare, bin_on: bool) {
        let keep = spare.keep.clone();
        self.count_in_worker(findings, spare, keep, Box::new(|_| Ok(())), bin_on, None);
    }

    /// Count, on a worker, what the run would free for each of `findings` whose figure may
    /// differ from the scan's, in the selection as it is now (`bin_on`, the setting). The
    /// worker reads what the counts are made with, never the window's thread: the Keep list
    /// (`own_keep` with what `read` adds) and the Recycle Bin's room on each drive it sends
    /// to; for a review, `plan`: the room for every drive the plan sends to, recorded as read
    /// for it ([`Cleanup::read_plan_rooms`]). A count in hand that holds with what it read
    /// isn't made again. A count still going is told to stop; nothing is started when there
    /// is nothing to count or read.
    pub fn count_in_worker(&mut self, findings: Vec<Finding>, spare: clean::Spare, own_keep: Vec<PathBuf>, read: KeepsRead, bin_on: bool, plan: Option<Vec<Finding>>) {
        let work: Vec<Finding> = findings.into_iter().filter(|f| self.needs_count(f, bin_on)).collect();
        if work.is_empty() && plan.is_none() {
            return;
        }
        let mut keys = self.plan_keys();
        keys.sort();
        let job = CountWork { work, plan, keys, base: self.selection(bin_on), cached: self.measured.clone(), spare, own_keep, read, bin_on };
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let worker = std::thread::spawn(move || {
            job.run(&tx, &flag);
            // over: the front end is woken to take the figures in (the end is seen once the
            // sender is gone)
            drop(tx);
            if let Some(wake) = COUNTED_WAKE.get() {
                wake();
            }
        });
        // one still going is told to stop as it is replaced
        #[cfg(not(test))]
        drop(worker);
        self.measuring = Some(Counting { rx, stop,
            #[cfg(test)] worker: Some(worker),
            #[cfg(test)] join_on_drop: false,
        });
    }

    /// The word that stops the count going (tests: a replaced count is told to stop).
    #[cfg(any(test, feature = "test-support"))]
    pub fn counting_stop(&self) -> Option<Arc<AtomicBool>> {
        self.measuring.as_ref().map(|c| c.stop.clone())
    }

    /// The answers of [`Cleanup::count_in_worker`] so far, taken in: None when no count is
    /// going, else whether any came, and whether the count is over. What the worker read (the
    /// Keep list, the rooms, the plan they were read for) is taken first: the counts are held
    /// to it.
    pub fn poll_measured(&mut self) -> Option<(bool, bool)> {
        let rx = &self.measuring.as_ref()?.rx;
        let mut got = Vec::new();
        let done = loop {
            match rx.try_recv() {
                Ok(m) => got.push(m),
                Err(std::sync::mpsc::TryRecvError::Empty) => break false,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break true,
            }
        };
        if done {
            self.measuring = None;
        }
        let any = !got.is_empty();
        for m in got {
            match m {
                CountMsg::Read { keep, rooms, plan } => {
                    self.set_keeps(&keep);
                    if !rooms.is_empty() {
                        let mut all = (*self.bin_rooms).clone();
                        all.extend(rooms);
                        self.bin_rooms = Arc::new(all);
                    }
                    if let Some(plan) = plan {
                        self.bin_plan = Some(plan);
                    }
                    self.figures += 1;
                }
                CountMsg::KeepsUnreadable => self.keeps_unreadable(),
                CountMsg::Counted(k, c) => {
                    self.measured.insert(k, c);
                    self.figures += 1;
                }
            }
        }
        Some((any, done))
    }

    /// The plan the ticks make now, by path key: the one row under review, or every ticked
    /// finding and privacy part. Each of a run's items, and each count of what one would free,
    /// is judged in it ([`clean::Spare::plan_roots`]).
    fn plan_keys(&self) -> Vec<PathBuf> {
        match &self.single {
            Some(one) => vec![PathBuf::from(one)],
            None => self.ticked.iter().chain(&self.privacy_ticked).map(PathBuf::from).collect(),
        }
    }

    /// The size every display shows for a finding (the review's rows, headings and totals, the
    /// headline, the Cleaners tab's parts): counted in the selection as it is now
    /// ([`Cleanup::counted`]) and fitting the Recycle Bin's room, exact; anything else "up
    /// to" where a count may differ ([`Cleanup::needs_count`]).
    pub fn review_size(&self, f: &Finding, bin_on: bool) -> (u64, bool) {
        match self.counted(f, bin_on) {
            Some(b) => {
                let k = key(&f.path);
                let c = &self.measured[&k];
                (b, c.stamp.to_bin && (c.stamp.room.is_none_or(|r| b > r) || self.bin_overflows(&k, c, bin_on)))
            }
            None => match f.gain {
                Some(g) => (g, true),
                None => (f.bytes, self.needs_count(f, bin_on)),
            },
        }
    }

    /// Whether every figure of `plan`, findings proposed together (a goal's option), is exact in
    /// that plan's own selection, as [`Cleanup::review_size`] judges one in the selection ticked
    /// now: each counted in a selection with these findings as its plan (a count holds where
    /// the plan's items bearing on it are the same, [`clean::plan_context`]), or needing no
    /// count; and what goes to the Recycle Bin on each drive fitting the room last read. False:
    /// the plan's sum is only "up to".
    pub fn plan_exact(&self, plan: &[&Finding], bin_on: bool) -> bool {
        !self.plan_figure(plan, bin_on).1
    }

    /// What `plan`, findings proposed together (a goal's option), frees, and whether that is
    /// only "up to", from one look at that plan's own selection ([`Cleanup::plan_exact`]): each
    /// finding's count made in it, else its gain or the scan's size, "up to" where a count may
    /// differ. A goal takes its option's bytes and its exactness from this one call.
    pub fn plan_figure(&self, plan: &[&Finding], bin_on: bool) -> (u64, bool) {
        let sel = self.selection_of(plan.iter().map(|f| PathBuf::from(key(&f.path))).collect(), bin_on);
        let mut to_bin: std::collections::HashMap<&str, u64> = std::collections::HashMap::new();
        let (mut bytes, mut up_to) = (0u64, self.keeps_unknown);
        for f in plan {
            match self.measured.get(&key(&f.path)).filter(|c| !self.keeps_unknown && c.is_of(&sel, f)) {
                Some(c) => {
                    bytes = bytes.saturating_add(c.bytes);
                    if c.stamp.to_bin {
                        let sum = to_bin.entry(c.drive.as_str()).or_default();
                        *sum = sum.saturating_add(c.bytes);
                        up_to |= c.stamp.room.is_none_or(|room| *sum > room);
                    }
                }
                None => {
                    bytes = bytes.saturating_add(f.gain.unwrap_or(f.bytes));
                    up_to |= f.gain.is_some() || self.needs_count(f, bin_on) || goes_to_bin(f, bin_on);
                }
            }
        }
        (bytes, up_to)
    }

    /// The review's two lists: what would run (`picked`), and what the run will hold back,
    /// with its reason (shown, and not counted). An external command or a compression is
    /// reviewed here once, and that review is what [`Cleanup::plan_run`] later asks for.
    /// `kept_paths`: what the user keeps, read only when a command needs it.
    pub fn review_split(&self, all: Vec<(usize, Finding)>, kept_paths: impl FnOnce() -> Vec<PathBuf>, bin_on: bool) -> ReviewSplit {
        // what the run will hold back is shown with its reason, and not counted
        let policy = all.iter().any(|(_, f)| external_command(f).is_some())
            .then(|| clean::ToolProtection::load(&kept_paths()));
        let mut held = Vec::new();
        let mut picked = Vec::new();
        let mut reviewed = self.reviewed_tools.borrow_mut();
        for (i, f) in all {
            let shrink_error = if sprawl_advisor::remedies::shrinks(&f) {
                self.reviewed_shrinks.borrow_mut().entry(f.path.clone())
                    .or_insert_with(|| sprawl_advisor::remedies::ReviewedShrink::review(&f.path))
                    .as_ref().err().cloned()
            } else { None };
            let compression_error = compression_command(&f).and_then(|command| {
                // Redraws must not replace the identity that was shown at review.
                let mut receipts = self.reviewed_compressions.borrow_mut();
                receipts.entry((f.path.clone(), command.clone()))
                    .or_insert_with(|| sprawl_advisor::remedies::review_compression(&f.path, &command))
                    .as_ref().err().cloned()
            });
            let tool = external_command(&f);
            let tool_error = tool.as_ref().zip(policy.as_ref()).and_then(|(command, policy)| {
                let held_here = held_here(&f, bin_on);
                reviewed.entry((f.path.clone(), command.clone())).or_insert_with(|| {
                    if let Some(why) = held_here { return Err(why); }
                    policy.as_ref().map_err(String::clone).and_then(|policy| clean::review_external(&f, policy))
                }).as_ref().err().cloned()
            });
            if let Some(why) = shrink_error.or(compression_error).or(tool_error).or_else(|| held_here(&f, bin_on)) {
                held.push((f, why));
            } else {
                picked.push((i, f));
            }
        }
        (picked, held)
    }

    /// What a review row says under its title: a command as it was reviewed, a link, or the
    /// path. `what`: the words for its risk.
    pub fn review_row_words(&self, f: &Finding, what: &str, bin_on: bool) -> String {
        let reviewed = self.reviewed_tools.borrow();
        match clean::action(f) {
            Some((Action::Tool { command }, _)) => match reviewed.get(&(f.path.clone(), command.clone())) {
                Some(Ok(receipt)) => format!("{what} · {}", receipt.description()),
                _ => format!("{what} · runs: {command}"),
            },
            Some((Action::Link { keep, copies }, _)) => format!("{} to {}, compared again first", if copies.len() == 1 { "1 copy made a link".to_string() } else { format!("{} copies made links", copies.len()) }, keep.display()),
            // not "gone for good": the bin can give it back (its group says so)
            _ if goes_to_bin(f, bin_on) => {
                let what = if f.forced_from.is_some() { "You ticked it yourself" } else if f.risk == Risk::Orange { "Your own files" } else { what };
                format!("{what} · {}", f.path.display())
            }
            _ => format!("{what} · {}", f.path.display()),
        }
    }

    /// The confirmation being drawn shows the privacy edit `f` with `preview` (its Preview,
    /// None when it couldn't be made): rows that would go, which become the run's ceiling for
    /// that database, or a line saying it will be held back, which holds it. Nothing counts
    /// until that confirmation is on screen ([`Cleanup::shown_edit_reviews`]); every other
    /// finding is ignored.
    pub fn note_edit_review(&self, f: &Finding, preview: Option<&clean::Preview>) {
        let Some(Action::Edit { file, .. }) = &f.action else { return };
        let shown = match preview {
            Some(p) if p.rows > 0 && p.files > 0 && p.held.is_none() => Ok((file.clone(), p.rows)),
            Some(p) => Err(p.held.clone().unwrap_or_else(|| "its files couldn't be read when the confirmation was shown".into())),
            None => Err("its files couldn't be read when the confirmation was shown".into()),
        };
        self.drawn_edits.borrow_mut().insert(f.path.clone(), shown);
    }

    /// The confirmation just drawn is on screen: what it shows for each privacy edit is what a
    /// yes runs, in place of what the one before showed.
    pub fn shown_edit_reviews(&self) {
        let drawn = std::mem::take(&mut *self.drawn_edits.borrow_mut());
        *self.reviewed_edits.borrow_mut() = drawn;
    }

    /// The confirmation just drawn didn't load: the one still on screen stays what a yes runs.
    pub fn unshown_edit_reviews(&self) {
        self.drawn_edits.borrow_mut().clear();
    }

    /// The ceiling a run of the privacy edit `f` takes: the rows its confirmation showed, for
    /// that database, while the review is open. Err: why it stays (held back there, or never
    /// shown).
    pub fn edit_ceiling(&self, f: &Finding) -> Result<u64, String> {
        let Some(Action::Edit { file, .. }) = &f.action else { return Err("it isn't a database edit".into()) };
        match self.reviewed_edits.borrow().get(&f.path) {
            Some(Ok((shown, rows))) if self.review && shown == file && *rows > 0 => Ok(*rows),
            Some(Err(why)) if self.review => Err(why.clone()),
            _ => Err("the confirmation didn't show what it would take out: review it again".into()),
        }
    }

    /// Of the ticked findings, those the run may take as far as the review goes, and the
    /// reasons for the rest. A command held back on screen cannot become runnable behind that
    /// review, even if another instance removed a protection. The executor also checks current
    /// protections.
    pub fn shown_as_runnable(&self, picked: Vec<(usize, Finding)>) -> (Vec<(usize, Finding)>, Vec<String>) {
        let reviewed = self.reviewed_tools.borrow();
        let mut held = Vec::new();
        let picked: Vec<_> = picked.into_iter().filter(|(_, f)| {
            let Some(command) = external_command(f) else { return true; };
            if self.review && reviewed.get(&(f.path.clone(), command)).is_some_and(|r| r.as_ref().is_ok_and(|r| r.matches_finding(f))) { return true; }
            held.push(format!("{}: not cleaned, the external command wasn't shown as runnable in this review", f.title));
            false
        }).collect();
        (picked, held)
    }

    /// What a run takes, from what is ticked: each of `ticked` is checked again, and becomes
    /// one piece of work and its row, or a line in `held` saying why it stays. `t`: the whole
    /// scan (not a filtered view of it). `spare`: what the run leaves, with the Keep list as
    /// it is on disk now. `sel`: the reviewed selection ([`Cleanup::selection`]). `part_gate`
    /// and `app_open`: the application a cleaner's part needs closed, and whether it is open.
    #[allow(clippy::too_many_arguments)]
    pub fn plan_run(
        &self,
        ticked: impl Iterator<Item = Finding>,
        held: &mut Vec<String>,
        t: &Tree,
        never: &sprawl_advisor::safety::Never,
        spare: &clean::Spare,
        sel: &Selection,
        part_gate: impl Fn(&Finding) -> Option<(String, Vec<String>)>,
        app_open: impl Fn(&Finding) -> Option<(String, Closed)>,
    ) -> PlannedRun {
        // the reviewed selection: its plan and its Recycle Bin setting
        let bin_on = sel.bin_on;
        let mut work = Vec::new();
        let mut items = Vec::new();
        // consent is for one destination: a plan made with another Recycle Bin setting than the
        // one the consent boxes were ticked for (or none recorded) runs nothing. The front end
        // reads the setting once per Clean and passes that to both.
        if self.confirmation_selection.as_ref().map(|c| c.3) != Some(bin_on) {
            held.push("the Recycle Bin setting isn't the one the review was confirmed for: review the items and confirm again".into());
            return PlannedRun { work, items, roots: sel.roots.to_vec(), scan_volumes: None };
        }
        // the privacy sets after the rest, checked the same way (their own set checks inside)
        for f in ticked {
            if let Some(why) = held_here(&f, bin_on) {
                held.push(not_cleaned(&f.title, &why));
                continue;
            }
            if let Some(keep) = spare.kept_path(&f.path) {
                held.push(format!("{}: not cleaned. {}", f.title, sprawl_advisor::memory::keep_reason(keep)));
                continue;
            }
            // a privacy edit runs only as its confirmation showed it: with rows, for that
            // database, which are its ceiling; one the confirmation held back stays
            let edit_ceiling = match &f.action {
                Some(Action::Edit { .. }) => match self.edit_ceiling(&f) {
                    Ok(rows) => Some(rows),
                    Err(why) => {
                        held.push(not_cleaned(&f.title, &why));
                        continue;
                    }
                },
                _ => None,
            };
            // the same checks as when it was found, against this scan; a registry part has no
            // path in the tree: its own module reads the fixed keys again and backs them up. A
            // finding merely *named* registry.* without an executable action never skips this.
            let registry_action = matches!(f.action, Some(Action::Reg { .. })) && clean::action(&f).is_some();
            let f = if registry_action {
                f
            } else {
                match sprawl_advisor::safety::check(&f, t, never) {
                    Ok(current) if review_changed(&f, &current) => {
                        held.push(format!("{}: its risk or cleanup scope changed. Check again and review the updated item before cleaning it.", f.title));
                        continue;
                    }
                    Ok(f) => f,
                    Err(why) => {
                        held.push(not_cleaned(&f.title, &why.to_string()));
                        continue;
                    }
                }
            };
            let Some((mut action, _)) = clean::action(&f) else {
                held.push(format!("{}: not cleaned, its command is not one Sprawl can run", f.title));
                continue;
            };
            cap_edit(&mut action, edit_ceiling);
            let reviewed = if let Some(command) = external_command(&f) {
                let tools = self.reviewed_tools.borrow();
                let Some(Ok(receipt)) = tools.get(&(f.path.clone(), command)).filter(|r| r.as_ref().is_ok_and(|r| r.matches_finding(&f))) else {
                    held.push(format!("{}: not cleaned, review the external command again", f.title));
                    continue;
                };
                Some(receipt.clone())
            } else { None };
            let compression = if let Some(command) = compression_command(&f) {
                let reviewed = self.reviewed_compressions.borrow();
                let Some(Ok(receipt)) = reviewed.get(&(f.path.clone(), command.clone())).filter(|receipt|
                    self.review && receipt.as_ref().is_ok_and(|r| r.matches(&f.path, &command))) else {
                    held.push(format!("{}: not compressed, review the directory again", f.title));
                    continue;
                };
                Some(receipt.clone())
            } else { None };
            let shown = if sprawl_advisor::remedies::is_shrink(&action) {
                let receipts = self.reviewed_shrinks.borrow();
                let Some(Ok(receipt)) = receipts.get(&f.path).filter(|_| self.review) else {
                    held.push(not_cleaned(&f.title, "review the virtual disk again before shrinking"));
                    continue;
                };
                if let Err(why) = receipt.confirm(&f.path) {
                    held.push(not_cleaned(&f.title, &why));
                    continue;
                }
                Some(clean::Shown::Shrink(receipt.clone()))
            } else { None };
            // its application must be closed: checked now, and again just before it runs
            let gate = part_gate(&f);
            if let Some((app, Closed::Must)) = app_open(&f) {
                held.push(format!("{}: not cleaned, {app} is open. Close it, then clean up again.", f.title));
                continue;
            }
            let recycle = goes_to_bin(&f, bin_on);
            work.push((f.path.clone(), action, gate, recycle, f.privacy(), reviewed, compression, shown));
            items.push(Item {
                path: f.path.clone(),
                title: f.title.clone(),
                bytes: f.bytes,
                state: ItemState::Waiting,
                measuring: false,
                rule: match &f.source {
                    sprawl_advisor::Source::Rule(r) => Some(r.clone()),
                    sprawl_advisor::Source::Model(_) => None,
                },
                recycle,
                privacy: f.privacy(),
                prevention: sprawl_advisor::prevention::for_finding(&f),
                learn: !f.privacy() && !f.heuristic()
                    && matches!(f.source, Source::Rule(_)) && !f.links()
                    && !sprawl_advisor::remedies::compresses(&f) && !sprawl_advisor::remedies::shrinks(&f),
                command: match clean::action(&f) {
                    Some((Action::Tool { command }, _)) => Some(command),
                    _ => None,
                },
                fate: outcome(&f, bin_on),
            });
        }
        PlannedRun { work, items, roots: sel.roots.to_vec(), scan_volumes: None }
    }

    /// What ran no longer counts as ticked (only the items that started: a stopped batch's
    /// waiting ones stay ticked); the other ticks stay as they were.
    pub fn untick_started(&mut self, items: &[Item]) {
        let c = self;
        for it in items.iter().filter(|it| !matches!(it.state, ItemState::Waiting)) {
            c.ticked.remove(&key(&it.path));
        }
        c.auto = false;
    }
}

/// What a look at the run's worker asks of the screen.
#[derive(Default)]
pub struct Polled {
    /// Rows whose state text changed, in the order it changed: (item, text).
    pub labels: Vec<(usize, String)>,
    /// A row started or finished: the panel is drawn again.
    pub redraw: bool,
    /// The worker is done.
    pub ended: bool,
}

/// What the run's worker asks of Windows and does to the disk, besides reading folders again:
/// [`Live`] in the app, the calls the worker always made; a harmless stand-in in the tests.
trait Effects: Send + 'static {
    /// The privacy cleaners' setting, read from disk now.
    fn privacy_on(&self) -> bool;
    /// [`still_open`].
    fn still_open(&self, path: &Path, app: &str, exes: &[String]) -> Option<String>;
    /// [`sprawl_advisor::memory::refresh_keeps`].
    fn refresh_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String>;
    fn exclusions(&self) -> Result<Vec<PathBuf>, String>;
    fn volume_stamp(&self, path: &Path) -> Option<crate::drives::VolumeStamp> {
        crate::drives::volume_stamp(path)
    }
    /// The item's clean-up itself: a reviewed external command, a reviewed compression, or
    /// Sprawl's own run.
    #[allow(clippy::too_many_arguments)]
    fn execute(
        &self,
        path: &Path,
        action: &Action,
        reviewed: Option<&clean::ReviewedExternal>,
        compression: Option<&sprawl_advisor::remedies::ReviewedCompression>,
        shown: Option<&clean::Shown>,
        spare: &clean::Spare,
        bin: Option<&mut Result<sprawl_advisor::recycle::Bin, String>>,
        stop: &AtomicBool,
        progress: &mut dyn FnMut(u64),
        batch: &mut sprawl_advisor::remedies::CompressionBatch,
    ) -> Outcome;
}

/// The app's [`Effects`].
struct Live;

impl Effects for Live {
    fn privacy_on(&self) -> bool {
        crate::settings::Settings::disk_enabled(sprawl_advisor::privacy::SETTING)
    }

    fn still_open(&self, path: &Path, app: &str, exes: &[String]) -> Option<String> {
        still_open(path, app, exes)
    }

    fn refresh_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String> {
        sprawl_advisor::memory::refresh_keeps(keep)
    }

    fn exclusions(&self) -> Result<Vec<PathBuf>, String> {
        sprawl_advisor::exclusions::for_overwrite()
    }

    fn execute(
        &self,
        path: &Path,
        action: &Action,
        reviewed: Option<&clean::ReviewedExternal>,
        compression: Option<&sprawl_advisor::remedies::ReviewedCompression>,
        shown: Option<&clean::Shown>,
        spare: &clean::Spare,
        bin: Option<&mut Result<sprawl_advisor::recycle::Bin, String>>,
        stop: &AtomicBool,
        progress: &mut dyn FnMut(u64),
        batch: &mut sprawl_advisor::remedies::CompressionBatch,
    ) -> Outcome {
        if let Some(reviewed) = reviewed {
            clean::run_reviewed_external(reviewed, spare, stop)
        } else if let Some(receipt) = compression {
            clean::run_reviewed_compression(path, receipt, spare, stop, progress, batch)
        } else {
            clean::run_shown(path, action, spare, bin, stop, shown, progress)
        }
    }
}

impl Running {
    /// Start the run's worker on `plan`, in order, one item at a time. `held`: the ticked items
    /// that didn't pass the checks again.
    pub fn start(plan: PlannedRun, held: Vec<String>, spare: clean::Spare) -> Running {
        Running::start_with(plan, held, spare, Live)
    }

    /// The port's start: only a run whose every privacy part is bound to what its review showed
    /// ([`PlannedRun::bind_privacy`]). One that isn't: nothing starts, and its path comes back.
    /// (1.0.16's front end runs unbound, through [`start`](Self::start).)
    pub fn start_bound(plan: PlannedRun, held: Vec<String>, spare: clean::Spare) -> Result<Running, PathBuf> {
        Running::start_bound_with(plan, held, spare, Live)
    }

    fn start_bound_with(plan: PlannedRun, held: Vec<String>, spare: clean::Spare, fx: impl Effects) -> Result<Running, PathBuf> {
        if let Some(p) = plan.unbound() {
            return Err(p.to_path_buf());
        }
        Ok(Running::start_with(plan, held, spare, fx))
    }

    /// [`Running::start`] with the worker's effects given.
    fn start_with(plan: PlannedRun, held: Vec<String>, mut spare: clean::Spare, fx: impl Effects) -> Running {
        let PlannedRun { work, items, roots, scan_volumes } = plan;
        // each item is judged in the whole plan, whatever order they run in: one the scan can't
        // tell for sure stays beside another of them ([`clean::plan_crowded`])
        spare.plan_roots = Some(Arc::new(roots.into_iter().chain(work.iter().map(|w| w.0.clone())).collect()));
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        std::thread::spawn(move || {
            if let Some(volumes) = scan_volumes.as_deref() {
                if let Err(why) = crate::drives::verify_scan_volumes(volumes, work.iter().flat_map(|w| mutation_paths(&w.0, &w.1)), |path| fx.volume_stamp(path)) {
                    for i in 0..work.len() {
                        let out = Outcome { problems: vec![why.clone()], ..Outcome::default() };
                        let _ = tx.send(Msg::Finished(i, out, None));
                    }
                    let _ = tx.send(Msg::End);
                    return;
                }
            }
            // each volume's Recycle Bin, found once; what this run sends counts against its room
            let mut bins: std::collections::HashMap<String, Result<sprawl_advisor::recycle::Bin, String>> = Default::default();
            let mut compression_batch = sprawl_advisor::remedies::CompressionBatch::default();
            for (i, (path, action, gate, recycle, privacy, reviewed, compression, shown)) in work.into_iter().enumerate() {
                if stop2.load(Ordering::Relaxed) {
                    break;
                }
                let _ = tx.send(Msg::Start(i));
                if privacy && !fx.privacy_on() {
                    let mut out = Outcome::default();
                    out.problems.push("Privacy cleaners are off or their setting couldn't be read.".into());
                    let _ = tx.send(Msg::Finished(i, out, None));
                    continue;
                }
                // an application that must be closed: the process list and the files' users,
                // just before; an answer Windows can't give counts as open
                if let Some((app, exes)) = &gate {
                    if let Some(why) = fx.still_open(&path, app, exes) {
                        let mut out = Outcome::default();
                        out.problems.push(why);
                        let _ = tx.send(Msg::Finished(i, out, None));
                        continue;
                    }
                }
                let mut last = Instant::now();
                let bin = recycle.then(|| {
                    let vol = path.to_string_lossy().chars().take(2).collect::<String>().to_uppercase();
                    bins.entry(vol).or_insert_with(|| sprawl_advisor::recycle::bin_for(&path))
                });
                let tool = matches!(action, Action::Tool { .. });
                // a compress measures what it saved on each file it compresses: the folder isn't
                // read twice more for it
                let compress = sprawl_advisor::remedies::is_compress(&action);
                let in_place = sprawl_advisor::remedies::in_place(&action);
                let before = if compress { None }
                    else if in_place { sprawl_advisor::remedies::on_disk(&path) }
                    else if tool { complete_size(rescan_after(&path, false, None).as_ref()) } else { None };
                if let Err(why) = fx.refresh_keeps(&mut spare.keep) {
                    let mut out = Outcome::default();
                    out.problems.push(why);
                    let _ = tx.send(Msg::Finished(i, out, None));
                    continue;
                }
                if let Some(keep) = spare.kept_path(&path) {
                    let mut out = Outcome::default();
                    out.problems.push(format!("Not cleaned after review. {}.", sprawl_advisor::memory::keep_reason(keep)));
                    let _ = tx.send(Msg::Finished(i, out, None));
                    continue;
                }
                let checked = sprawl_advisor::exclusions::check_cleanup(mutation_paths(&path, &action), || fx.exclusions())
                    .and_then(|()| {
                        scan_volumes.as_deref().map_or(Ok(()), |volumes| {
                            crate::drives::verify_scan_volumes(volumes, mutation_paths(&path, &action), |p| fx.volume_stamp(p))
                        })
                    });
                if let Err(why) = checked {
                    let mut out = Outcome::default();
                    out.problems.push(why);
                    let _ = tx.send(Msg::Finished(i, out, None));
                    continue;
                }
                let mut progress = |freed| {
                    if last.elapsed().as_millis() >= 200 {
                        last = Instant::now();
                        let _ = tx.send(Msg::Progress(i, freed));
                    }
                };
                let mut out = fx.execute(&path, &action, reviewed.as_ref(), compression.as_ref(), shown.as_ref(), &spare, bin, &stop2, &mut progress, &mut compression_batch);
                if out.tool_unconfirmed {
                    // Do not measure a still-running command as finished or continue the batch.
                    let _ = tx.send(Msg::Finished(i, out, None));
                    break;
                }
                // what is there now, for the tree
                let _ = tx.send(Msg::Measuring(i));
                let now = rescan_after(&path, compress, Some(&stop2));
                if compress {
                    // what the files compressed now saved, also when it was stopped part way
                    out.freed = out.compress.as_ref().map_or(0, |d| d.before.saturating_sub(d.after));
                } else if tool {
                    let after = if in_place { sprawl_advisor::remedies::on_disk(&path) }
                        else { complete_size(now.as_ref()) };
                    credit_tool(&mut out, before, after);
                }
                let _ = tx.send(Msg::Finished(i, out, now));
            }
            let _ = tx.send(Msg::End);
        });
        Running { items, rx, stop, rescans: Vec::new(), held, stop_at: None, told_wait: false }
    }

    /// The rows, one per piece of work, in the order they run.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Stop pressed: nothing after the item in hand starts. The first press starts the wait
    /// before the item in hand says it is finishing.
    pub fn request_stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop_at.get_or_insert_with(Instant::now);
    }

    /// The worker's messages so far, taken into the rows, and what the screen must do.
    pub fn poll(&mut self) -> Polled {
        let run = self;
        let mut polled = Polled::default();
        for m in run.rx.try_iter().collect::<Vec<_>>() {
            match m {
                Msg::Start(i) => {
                    if let Some(it) = run.items.get_mut(i) {
                        it.state = ItemState::Running(0);
                    }
                    polled.redraw = true;
                }
                Msg::Progress(i, freed) => {
                    if let Some(it) = run.items.get_mut(i) {
                        it.state = ItemState::Running(freed);
                        polled.labels.push((i, running_label(it, freed)));
                    }
                }
                Msg::Measuring(i) => {
                    if let Some(it) = run.items.get_mut(i) {
                        it.measuring = true;
                        let so_far = match it.state { ItemState::Running(f) => f, _ => 0 };
                        polled.labels.push((i, running_label(it, so_far)));
                    }
                }
                Msg::Finished(i, out, now) => {
                    if let Some(it) = run.items.get_mut(i) {
                        if let Some(now) = now {
                            run.rescans.push((it.path.clone(), now));
                        }
                        it.state = ItemState::Done(out);
                    }
                    polled.redraw = true;
                }
                Msg::End => polled.ended = true,
            }
        }
        // Stop pressed and the item in hand still not back (a big file being compressed, a
        // rescan of a large folder, a slow drive): nothing after it starts, and the run ends
        // when it does
        if !polled.ended && !run.told_wait && run.stop_at.is_some_and(|t| t.elapsed() >= STOP_WAIT) {
            run.told_wait = true;
            for (i, it) in run.items.iter().enumerate() {
                if matches!(it.state, ItemState::Running(_)) {
                    polled.labels.push((i, "Finishing this item: Windows can't stop it part way. Nothing after it starts.".to_string()));
                }
            }
        }
        polled
    }

    /// The run is over: its record is written, and what it did is counted, and remembered in
    /// `memory` (which the caller saves). A privacy set that went is unticked in `cleanup`; one
    /// held back stays ticked for "Check again".
    pub fn tally(&self, cleanup: &mut Cleanup, memory: &mut sprawl_advisor::memory::Memory) -> Done {
        self.tally_with(&mut cleanup.privacy_ticked, memory, log_run)
    }

    /// [`Running::tally`] with the record's writing given.
    fn tally_with(&self, privacy_ticked: &mut HashSet<String>, memory: &mut sprawl_advisor::memory::Memory, record: impl FnOnce(&[Item], &[String], bool) -> (String, Result<PathBuf, String>)) -> Done {
        let run = self;
        let (summary, log) = record(&run.items, &run.held, run.stop.load(Ordering::Relaxed));
        let mut done = Done { problems: run.held.clone(), stopped: run.stop.load(Ordering::Relaxed), summary, log: Some(log), ..Done::default() };
        let learned_at = sprawl_advisor::learning::now();
        for it in &run.items {
            if let (true, Some(rule), ItemState::Done(o)) = (it.learn, &it.rule, &it.state) {
                if succeeded(o) && o.freed > 0 {
                    let remaining = run.rescans.iter().find(|(p, _)| p == &it.path).and_then(|(_, t)| match t {
                        None => Some(0), Some(t) if t.errors == 0 => Some(t.nodes[sprawl_core::ROOT].size), _ => None,
                    });
                    if remaining.is_some() { memory.learning.success(&it.path, rule, o.freed, remaining, learned_at); }
                }
            }
        }
        for it in &run.items {
            if let ItemState::Done(o) = &it.state {
                // a privacy set: counted on its own, never in what was freed; one that went is
                // unticked, one held back stays ticked for "Check again"
                if it.privacy {
                    let browser = it.rule.as_deref().and_then(sprawl_advisor::privacy::part).map(|p| p.browser().short);
                    // a registry part went when its values did; it has its backup to put back
                    let reg_went = o.registry.as_ref().is_some_and(|r| r.removed > 0) && o.problems.is_empty();
                    // Put back is offered only for a part whose record of what went was written
                    if let Some(reg) = o.registry.as_ref().filter(|r| r.put_back_offered()) {
                        done.registry.push(reg.clone());
                    }
                    // the copy is there whatever else was said about the item
                    done.edit_backups.extend(o.edit_backup.clone());
                    if (o.problems.is_empty() && (o.files > 0 || o.edited.is_some())) || reg_went {
                        if it.rule.as_deref().is_some_and(sprawl_advisor::regclean::is_id) {
                            done.registry_items += 1;
                        } else {
                            done.privacy_items += 1;
                        }
                        privacy_ticked.remove(&key(&it.path));
                    } else {
                        for who in o.problems.iter().filter_map(|p| holder(p, browser)) {
                            if !done.privacy_open.contains(&who) {
                                done.privacy_open.push(who);
                            }
                        }
                    }
                    done.problems.extend(o.problems.iter().map(|p| format!("{}: {p}", it.title)));
                    // not a failure, but something the user should see: a copy left behind
                    done.problems.extend(o.notes.iter().map(|n| format!("{}: {n}", it.title)));
                    continue;
                }
                if o.freed > 0 {
                    done.items += 1;
                }
                // what happened to it, for the banner's words: only a delete deletes
                match it.fate {
                    Fate::Compress => {
                        if let Some(c) = &o.compress {
                            done.compressed_files += c.compressed;
                            done.already_compressed += c.already;
                            done.in_use += c.in_use;
                        }
                        if o.freed > 0 { done.compressed_items += 1; }
                    }
                    Fate::Link if o.freed > 0 => done.linked_items += 1,
                    Fate::Shrink if o.freed > 0 => done.shrunk_items += 1,
                    Fate::Gone | Fate::Tool if o.freed > 0 => done.deleted_items += 1,
                    _ => {}
                }
                if o.recycled > 0 {
                    done.recycled_items += 1;
                }
                done.freed += o.freed;
                done.recycled += o.recycled;
                if o.saving_unknown && succeeded(o) { done.unmeasured += 1; }
                done.kept_new += o.kept_new;
                done.kept_recent += o.kept_recent;
                done.kept_chosen += o.kept_chosen;
                done.kept_protected += o.kept_protected;
                if done.first_kept_path.is_none() {
                    done.first_kept_path.clone_from(&o.first_kept_path);
                }
                done.problems.extend(o.problems.iter().take(3).cloned());
                if o.more_problems > 0 || o.problems.len() > 3 {
                    done.problems.push(format!("{}: and {} more", it.title, o.more_problems + o.problems.len().saturating_sub(3) as u64));
                }
                done.output.extend(o.output.iter().cloned());
                if succeeded(o) && (o.freed > 0 || o.recycled > 0) {
                    if let Some(tip) = it.prevention {
                        if !done.prevention.contains(&tip) { done.prevention.push(tip); }
                    }
                }
                // remembered as done when most of it went, never over the user's own Keep
                let kept = memory.hides(&it.path).is_some_and(|d| d.verdict == sprawl_advisor::memory::Verdict::Keep);
                // (a compress is remembered under Compressed instead, complete or not)
                if it.fate != Fate::Compress && succeeded(o) && o.freed.saturating_add(o.recycled) > 0 && o.freed.saturating_add(o.recycled) >= it.bytes / 2 && !kept {
                    memory.decide(&it.path, &it.title, sprawl_advisor::memory::Verdict::Done);
                }
            }
        }
        // what each cleaner part really freed this time, for the AI's numbers next time
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut freed: std::collections::BTreeMap<String, u64> = Default::default();
        for it in &run.items {
            if let (Some(rule), ItemState::Done(o), false) = (&it.rule, &it.state, it.privacy) {
                if !succeeded(o) || o.freed == 0 { continue; }
                *freed.entry(rule.clone()).or_default() += o.freed;
            }
        }
        for (rule, b) in freed {
            memory.freed.insert(rule, (b, now));
        }
        // the folders compressed, for "Compressed" and Uncompress (F1)
        for it in &run.items {
            let (Some(c), ItemState::Done(o)) = (&it.command, &it.state) else { continue };
            let Some(alg) = sprawl_advisor::remedies::compress_alg(c) else { continue };
            // compressed now (some files or all), or found compressed already by an earlier run:
            // recorded, so it can be undone
            let Some(d) = &o.compress else { continue };
            note_compressed(&mut memory.compressed, &it.path.display().to_string(), alg, now, it.bytes, o.freed, d, succeeded(o));
        }
        done
    }

    /// What each item's folder holds now, to bring the tree up to date: None when it is gone.
    pub fn into_rescans(self) -> Vec<(PathBuf, Option<Tree>)> {
        self.rescans
    }
}

impl Running {
    /// The running panel's first line. `size`: a size in the user's units.
    pub fn headline(&self, size: &dyn Fn(u64) -> String) -> String {
        let run = self;
        // a compress reports what it has gone through, not what it freed
        let freed: u64 = run.items.iter().filter(|it| !it.recycle && !it.privacy).map(|it| match &it.state {
            ItemState::Running(_) if it.fate == Fate::Compress => 0,
            ItemState::Running(f) => *f,
            ItemState::Done(o) => o.freed,
            ItemState::Waiting => 0,
        }).sum();
        let only_compress = run.items.iter().all(|it| it.fate == Fate::Compress);
        // a compress's saving is measured when it ends: meanwhile, how far through it is
        let through: u64 = run.items.iter().map(|it| match &it.state {
            ItemState::Running(f) => (*f).min(it.bytes),
            ItemState::Done(_) => it.bytes,
            ItemState::Waiting => 0,
        }).sum();
        let total: u64 = run.items.iter().map(|it| it.bytes).sum();
        if only_compress && freed == 0 { format!("Compressing... {} of {} gone through", size(through), size(total)) }
            else if only_compress { format!("Compressing... {} of {} gone through, {} saved so far", size(through), size(total), size(freed)) }
            else { format!("Cleaning up... {} freed so far", size(freed)) }
    }
}

impl Done {
    /// Whether registry part `r` of this result was put back (its row shows no button).
    pub fn put_back(&self, r: &sprawl_advisor::regclean::Done) -> bool {
        self.registry_put_back.iter().any(|(b, p)| *b == r.backup && *p == r.part)
    }

    /// Registry part `r` was put back: its row stays where it is, without its button.
    pub fn mark_put_back(&mut self, r: &sprawl_advisor::regclean::Done) {
        if !self.put_back(r) {
            self.registry_put_back.push((r.backup.clone(), r.part.clone()));
        }
    }

    /// What a Put back said, kept under the registry rows: one line for each part on the result
    /// at most, the oldest going first, so pressing Put back again and again can't grow the list
    /// (Fable on PR 24). The lines are under the rows, so none going moves a Put back.
    pub fn say_registry(&mut self, said: String) {
        self.registry_said.push(said);
        let extra = self.registry_said.len().saturating_sub(self.registry.len().max(1));
        self.registry_said.drain(..extra);
    }

    /// The run did something and left nothing to warn of.
    pub fn fine(&self) -> bool {
        let d = self;
        d.problems.is_empty() && !d.stopped && d.freed + d.recycled + (d.privacy_items + d.registry_items) as u64 + d.unmeasured as u64 > 0
    }

    /// The result card's first line. `size`: a size in the user's units.
    pub fn headline(&self, size: &dyn Fn(u64) -> String) -> String {
        let d = self;
        let items = if d.items == 1 { "1 item".to_string() } else { format!("{} items", d.items) };
        let head = match (d.stopped, d.items) {
            (true, 0) if d.recycled == 0 && d.privacy_items + d.registry_items == 0 => "Stopped. Nothing was freed.".to_string(),
            (false, 0) if d.recycled == 0 && d.privacy_items + d.registry_items == 0 => "Nothing was freed.".to_string(),
            (true, 0) => "Stopped.".to_string(),
            (false, 0) => String::new(),
            (true, _) => format!("Stopped. Freed {} from {items}.", size(d.freed)),
            (false, _) => format!("Freed {} from {items}.", size(d.freed)),
        };
        let binned = if d.recycled_items == 1 { "1 item".to_string() } else { format!("{} items", d.recycled_items) };
        let head = match d.recycled {
            0 => head,
            r => format!("{head} {} ({binned}) sent to the Recycle Bin.", size(r)).trim().to_string(),
        };
        let head = match d.unmeasured {
            0 => head,
            n => {
                let head = if head == "Nothing was freed." { String::new() } else { head };
                let what = if n == 1 { "1 tool finished; what it saved couldn't be measured.".to_string() } else { format!("{n} tools finished; what they saved couldn't be measured.") };
                format!("{head} {what}").trim().to_string()
            }
        };
        match d.privacy_items + d.registry_items {
            0 => head,
            n => format!("{head} {} removed.", privacy_count(n)).trim().to_string(),
        }
    }

    /// What the run left alone and why, for "Left alone: ...": None when it left nothing.
    pub fn left_alone(&self) -> Option<String> {
        let d = self;
        if d.kept_new + d.kept_recent + d.kept_chosen + d.kept_protected > 0 {
            let mut parts = Vec::new();
            if d.kept_new > 0 {
                parts.push(format!("{} new since the scan", d.kept_new));
            }
            if d.kept_recent > 0 {
                parts.push(format!("{} newer than the age limit", d.kept_recent));
            }
            if d.kept_chosen > 0 {
                parts.push(format!("{} you chose to keep", d.kept_chosen));
            }
            if d.kept_protected > 0 {
                parts.push(format!("{} protected (mail stores, disk images and the like)", d.kept_protected));
            }
            return Some(parts.join(", "));
        }
        None
    }
}

/// Whether a finding that can be ticked waits for a restart as administrator.
pub fn admin_waiting(findings: &[Finding], counted: &[bool]) -> bool {
    findings.iter().zip(counted).any(|(f, c)| untickable(f, *c).is_none() && needs_admin(f))
}

/// The selection bar's count: how many are ticked and what they free. `bytes`: that size, as
/// text.
pub fn bar_title(picked: usize, privacy: usize, up_to: bool, bytes: &str) -> String {
    match (picked == 0, privacy) {
        (true, 0) => "Nothing ticked".to_string(),
        (true, n) => format!("{} ticked", privacy_count(n)),
        (false, 0) => format!("{} ticked · {}{}", picked, if up_to { "up to " } else { "" }, bytes),
        (false, n) => format!("{} ticked · {}{}, and {}", picked, if up_to { "up to " } else { "" }, bytes, privacy_count(n)),
    }
}

/// B2: what the ticked items take on disk now, and about what is left after.
pub fn bar_sizes(on_disk: u64, bytes: u64, up_to: bool, size: &dyn Fn(u64) -> String) -> String {
    format!(
        "On disk now {}  ·  after {}{}  ·  frees {}{}",
        size(on_disk), if up_to { "at least " } else { "about " }, size(on_disk.saturating_sub(bytes)), if up_to { "up to " } else { "about " }, size(bytes)
    )
}

/// The review's title: what would be cleaned up, and about how much. `bytes`, `up_to`: what
/// `picked` frees ([`Cleanup::review_size`]); `privacy`: the ticked privacy items.
pub fn review_title(picked: &[(usize, Finding)], privacy: usize, bytes: u64, up_to: bool, size: &dyn Fn(u64) -> String) -> String {
    // the privacy items: by number, never in the space
    // a shrink's win is known only after it ran (F3)
    let unknown = picked.iter().any(|(_, f)| sprawl_advisor::remedies::shrinks(f));
    let space = match picked.len() {
        0 => String::new(),
        n => format!(
            "{}, {}",
            if n == 1 { "1 item".to_string() } else { format!("{n} items") },
            if unknown && bytes == 0 {
                "the space known only after".to_string()
            } else if unknown {
                format!("{} and more", size(bytes))
            } else if up_to {
                format!("up to {}", size(bytes))
            } else {
                format!("about {}", size(bytes))
            }
        ),
    };
    match (space.is_empty(), privacy) {
        // everything ticked is held back
        (true, 0) => "Nothing ticked can run now".to_string(),
        (_, 0) => format!("Clean up {space}?"),
        (true, n) => format!("Clean up {}?", privacy_count(n)),
        (false, n) => format!("Clean up {space}, and {}?", privacy_count(n)),
    }
}

/// The review's third line: how the run goes about it, for what Sprawl removes itself and for
/// what a program's own clean-up removes. `began`: when the scan began.
pub fn review_method(picked: &[(usize, Finding)], began: std::time::SystemTime) -> String {
    let tools = picked.iter().filter(|(_, f)| external_command(f).is_some()).count();
    let in_place = picked.iter().filter(|(_, f)| sprawl_advisor::remedies::compresses(f) || sprawl_advisor::remedies::shrinks(f)).count();
    let own = format!(
        "Sprawl removes them itself. Links inside are never followed: deleted for good, a link is removed as a link; with the Recycle Bin it stays where it is (what it points to stays either way). Files a program has locked are skipped, and anything created or changed since the scan began ({}) is left alone, as is anything you chose to keep.",
        sprawl_core::local_time(began)
    );
    let tool = "Sprawl checks the program's cleanup scope again before launching it. An unknown scope or one that reaches a kept path or skipped folder is held back. Inside an allowed scope the program decides what goes, including files new since the scan.";
    let mut text = Vec::new();
    if tools + in_place < picked.len() { text.push(own.as_str()); }
    if tools > 0 { text.push(tool); }
    text.join(" ")
}

/// Of what the user keeps (`kept`), what is inside a ticked folder that Sprawl removes itself:
/// it stays, and the review says which.
pub fn kept_inside(kept: Vec<PathBuf>, picked: &[(usize, Finding)]) -> Vec<PathBuf> {
    kept
        .into_iter()
        .filter(|k| {
            let k = PathBuf::from(key(k));
            picked.iter().any(|(_, f)| !matches!(clean::action(f), Some((Action::Tool { .. }, _))) && k.starts_with(PathBuf::from(key(&f.path))))
        })
        .collect()
}

/// The words of the review's "my own files" box, by what happens to the user's own files.
pub fn own_ok_words(picked: &[(usize, Finding)], bin_on: bool) -> &'static str {
    // all of the user's own go to the bin: they can be brought back from there
    // copies made links lose nothing, but behave as one file from then on (F4)
    let mine = || picked.iter().filter(|(_, f)| f.risk >= Risk::Orange);
    let all_links = mine().all(|(_, f)| f.links());
    let all_binned = mine().all(|(_, f)| goes_to_bin(f, bin_on) || f.links());
    if all_links {
        "These are my own files: make the copies links (then a change to one changes all)"
    } else if all_binned {
        "These are my own files and I want them gone (to the Recycle Bin)"
    } else {
        "These are my own files, I want them gone, and I know they can't be brought back"
    }
}

/// Whether the review's button is the red one: anything is deleted for good (privacy sets skip
/// the Recycle Bin too). Otherwise everything can be brought back or is a cleaner's own
/// clean-up.
pub fn review_is_danger(outcomes: &[Fate], privacy: usize) -> bool {
    outcomes.contains(&Fate::Gone) || privacy != 0
}

impl Cleanup {
    /// A review group's heading: what happens to its items, how many, and their size.
    pub fn review_group_heading(&self, o: Fate, picked: &[(usize, Finding)], bin_on: bool, size: &dyn Fn(u64) -> String) -> String {
        let of: Vec<&Finding> = picked.iter().map(|(_, f)| f).filter(|f| outcome(f, bin_on) == o).collect();
        let total: u64 = of.iter().map(|f| self.review_size(f, bin_on).0).sum();
        let up_to = of.iter().any(|f| self.review_size(f, bin_on).1);
        let n = if of.len() == 1 { "1 item".to_string() } else { format!("{} items", of.len()) };
        let total = if o == Fate::Link || total == 0 { String::new() } else { format!(" · {}{}", if up_to { "up to " } else { "" }, size(total)) };
        format!("{} · {n}{total}", o.heading())
    }

    /// Whether the review's button may be pressed: something would run, and each box the
    /// review shows is ticked (`own`: it shows the "my own files" box).
    pub fn review_can_run(&self, picked: usize, privacy: usize, own: bool) -> bool {
        !((picked == 0 && privacy == 0) || (own && !self.own_ok) || (privacy != 0 && !self.privacy_ok))
    }
}

pub fn external_command(f: &Finding) -> Option<String> {
    let (action, _) = clean::action(f)?;
    if !clean::is_external_cleanup(&action) { return None; }
    match action { Action::Tool { command } => Some(command), _ => None }
}

fn compression_command(f: &Finding) -> Option<String> {
    let (action, _) = clean::action(f)?;
    if !sprawl_advisor::remedies::is_compress(&action) { return None; }
    match action { Action::Tool { command } => Some(command), _ => None }
}

/// What a clean-up does to one item, as the review groups them: the order is the review's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fate {
    /// Deleted, not to the Recycle Bin.
    Gone = 0,
    Bin = 1,
    /// Its own program's clean-up command runs.
    Tool = 2,
    /// Copies made links: nothing is deleted.
    Link = 3,
    /// Compressed in place (compact.exe): nothing is deleted, and it can be undone.
    Compress = 4,
    /// A virtual disk file shrunk: nothing inside it is deleted.
    Shrink = 5,
}

impl Fate {
    pub fn heading(self) -> &'static str {
        match self {
            Fate::Gone => "Deleted for good",
            Fate::Bin => "To the Recycle Bin",
            Fate::Tool => "Cleaned by its own program (it decides what goes; usually not to the Recycle Bin)",
            Fate::Link => "Copies made links",
            Fate::Compress => "Compressed in place (nothing deleted; can be undone)",
            Fate::Shrink => "Virtual disk shrunk (nothing inside it deleted)",
        }
    }
}

/// The same tests the run uses: a command, a link, the bin, or deleted for good.
pub fn outcome(f: &Finding, bin_on: bool) -> Fate {
    if sprawl_advisor::remedies::shrinks(f) {
        return Fate::Shrink;
    }
    if sprawl_advisor::remedies::compresses(f) {
        return Fate::Compress;
    }
    match clean::action(f) {
        Some((Action::Tool { .. }, _)) => Fate::Tool,
        _ if f.links() => Fate::Link,
        _ if goes_to_bin(f, bin_on) => Fate::Bin,
        _ => Fate::Gone,
    }
}

/// The review's first line, from the same outcomes as its groups and button: what is deleted
/// for good (privacy sets included: they never go to the Recycle Bin), what goes to the bin,
/// and what only changes in place.
pub fn lead_line(outcomes: &[Fate], privacy: usize) -> String {
    let count = |o: Fate| outcomes.iter().filter(|x| **x == o).count();
    let (gone, bin) = (count(Fate::Gone), count(Fate::Bin));
    let mut s: Vec<&str> = Vec::new();
    // each group named for what it is, never "the rest": compressed or linked items aren't
    // deleted at all (privacy wording promises nothing about recovery: deleted, not to the bin)
    match (gone > 0, privacy > 0) {
        (true, true) => s.push("What is under \"Deleted for good\", and the privacy items, are deleted without the Recycle Bin."),
        (true, false) if outcomes.iter().all(|o| *o == Fate::Gone) => s.push("Deleted for good, not sent to the Recycle Bin."),
        (true, false) => s.push("What is under \"Deleted for good\" is deleted without the Recycle Bin."),
        (false, true) => s.push("The privacy items are deleted without the Recycle Bin."),
        (false, false) => {}
    }
    if bin > 0 {
        // named whenever anything else is in the review too (a tool's clean-up, links...):
        // an unqualified "Sent to the Recycle Bin" would read as the whole review's fate
        s.push(if privacy > 0 || outcomes.iter().any(|o| *o != Fate::Bin) {
            "What is under \"To the Recycle Bin\" goes there: Explorer can put it back, and its space is freed when the bin is emptied. What can't go to the bin is left as it is."
        } else {
            "Sent to the Recycle Bin: Explorer can put them back. Their space is freed when the bin is emptied. What can't go to the bin (too big for it, or a drive without one) is left as it is."
        });
    }
    if count(Fate::Tool) > 0 {
        s.push("A program's own clean-up decides what it removes, usually for good rather than to the Recycle Bin.");
    }
    if count(Fate::Link) > 0 {
        s.push(if outcomes.iter().all(|o| *o == Fate::Link) && privacy == 0 {
            "Nothing is deleted: each copy becomes a link to the one kept, so every path still opens the same file. Then a change to one changes all."
        } else {
            "Copies made links keep their contents: the kept one holds the bytes, and copies with an extra stream (data of their own, such as a download mark) are left as they are."
        });
    }
    if count(Fate::Compress) > 0 {
        s.push("Compressed in place: nothing is deleted, and it can be undone.");
    }
    if count(Fate::Shrink) > 0 {
        s.push("Virtual disks are shrunk: nothing inside them is deleted.");
    }
    s.join(" ")
}

/// The review's button, naming what it does: "Delete 2 for good, recycle 1". Privacy sets are
/// counted as sets, in the same part as what is deleted for good (none goes to the bin).
pub fn final_action(outcomes: &[Fate], privacy: usize) -> String {
    let count = |o: Fate| outcomes.iter().filter(|x| **x == o).count();
    let gone = count(Fate::Gone);
    let mut parts = Vec::new();
    // privacy sets go in the same clause, which says the Recycle Bin is skipped for all of it
    match (gone, privacy) {
        (0, 0) => {}
        (n, 0) => parts.push(format!("delete {n} for good")),
        (0, p) => parts.push(format!("delete {} without the Recycle Bin", privacy_count(p))),
        (n, p) => parts.push(format!("delete {n} {} and {} without the Recycle Bin", if n == 1 { "item" } else { "items" }, privacy_count(p))),
    }
    let forever = parts.len();
    for (o, word) in [(Fate::Bin, "recycle {}"), (Fate::Tool, "run {} clean-up"), (Fate::Link, "link {}"), (Fate::Compress, "compress {}"), (Fate::Shrink, "shrink {}")] {
        let n = count(o);
        if n > 0 {
            let s = word.replace("{}", &n.to_string());
            parts.push(if o == Fate::Tool && n > 1 { s + "s" } else { s });
        }
    }
    if parts.is_empty() {
        return "Clean up now".into();
    }
    // too many for a button: what is deleted for good is always named, the rest counted
    if parts.len() > 3 {
        let rest = outcomes.len() - gone;
        parts = if forever > 0 { vec![parts.swap_remove(0), format!("clean up {rest} more")] } else { vec!["clean up now".to_string()] };
    }
    let s = parts.join(", ");
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or(s)
}


/// The privacy wording of the review and the result card, held to `privacy::PROMISE_WORDS`.
pub const PV_REVIEW_HEAD: &str = "Privacy items, deleted without the Recycle Bin and not counted in the space above. Each one goes whole, or not at all, and only with its browser closed:";
pub const PV_REG_REVIEW: &str = "Registry items: the list's values go, the key itself stays, and every value is copied to a backup first. After the clean-up, Put back writes the removed values back: values written since stay:";
pub const PV_OK: &str = "I understand what each of these removes";
/// Where the copies of the edited databases are, for the result card: the folder itself for one,
/// the folder they share for several.
pub fn edit_backups_text(folders: &[PathBuf]) -> Option<String> {
    let first = folders.first()?;
    if folders.len() == 1 {
        return Some(format!("A copy of the database from before the edit is in {}. To put it back, close the browser and copy its files over the ones in the profile.", first.display()));
    }
    let mut shared = first.clone();
    while !folders.iter().all(|f| f.starts_with(&shared)) {
        if !shared.pop() {
            break;
        }
    }
    Some(format!("A copy of each edited database from before its edit is under {}. To put one back, close the browser and copy its files over the ones in the profile.", shared.display()))
}

pub const PV_DONE: &str = "The privacy items are done: files deleted, or rows taken out of their databases. An edited database may not get smaller.";
pub const PV_REG_DONE: &str = "The Explorer registry lists were cleared. Explorer keeps some of them in memory: the change may only show after you sign out and back in.";

/// "1 privacy item", "3 privacy items".
pub fn privacy_count(n: usize) -> String {
    if n == 1 { "1 privacy item".into() } else { format!("{n} privacy items") }
}

/// Who held a privacy set back, from the executor's reason: its browser when that was open (or
/// Windows couldn't say), else the programs Windows named as using its files.
pub fn holder(problem: &str, browser: Option<&str>) -> Option<String> {
    if let Some(b) = browser.filter(|b| problem.contains(&format!("{b} is open")) || problem.contains(&format!("whether {b} is open"))) {
        return Some(b.to_string());
    }
    let rest = problem.split_once("in use by ")?.1;
    Some(rest.split_once(';').map_or(rest, |(names, _)| names).trim().to_string()).filter(|s| !s.is_empty())
}

/// What a set held back by an open program asks of the user.
pub fn close_then(browsers: &[String]) -> String {
    format!("Close {}, then Check again.", browsers.join(" and "))
}


/// `%LOCALAPPDATA%\Sprawl\Cleanup logs`: one file per clean-up, what it removed, kept for the
/// user. (Before 1.0.13 every run was added to the end of one `cleanup-log.txt`, which opened
/// at its oldest run; that file is left as it is.)
pub fn log_dir() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Sprawl").join("Cleanup logs"))
}


/// The file name of a run's log: its local time, so the folder lists them in order.
fn log_name(parts: Option<[u16; 6]>, n: u32) -> String {
    let stamp = parts.map_or_else(|| "cleanup".to_string(), |[y, mo, d, h, mi, s]| format!("{y:04}-{mo:02}-{d:02} {h:02}.{mi:02}.{s:02}"));
    if n == 0 { format!("{stamp}.txt") } else { format!("{stamp} ({n}).txt") }
}

/// Write `text` to a new file in `dir`, never over another run's: the file it wrote.
fn log_write(dir: &std::path::Path, parts: Option<[u16; 6]>, text: &str) -> std::io::Result<std::path::PathBuf> {
    log_write_with(dir, parts, text, &|f, bytes| {
        use std::io::Write;
        f.write_all(bytes)?;
        f.sync_all()
    })
}

/// [`log_write`] with the writing given: a file that couldn't be written whole is removed, so
/// no half record stands for the run (and the result card offers the text instead).
fn log_write_with(dir: &std::path::Path, parts: Option<[u16; 6]>, text: &str, write: &dyn Fn(&mut std::fs::File, &[u8]) -> std::io::Result<()>) -> std::io::Result<std::path::PathBuf> {
    use sprawl_core::local::{dispose, Disposition, Kind, DELETE, SHARE_READ, WRITE_DATA};
    // Sprawl may be elevated and this folder is the user's own: it is held with every folder
    // above it, and each record is made and removed through that hold, so a link planted at
    // the folder or at a record's name is refused, never followed.
    let held = sprawl_advisor::held_dir(dir)?;
    for n in 0..100 {
        let name = log_name(parts, n);
        match held.open_in(&name, WRITE_DATA | DELETE, SHARE_READ, Disposition::Create, Kind::File, true) {
            Ok(mut f) => {
                if let Err(e) = write(&mut f, text.as_bytes()) {
                    let _ = dispose(&f);
                    return Err(e);
                }
                drop(f);
                prune_held(&held, LOGS_KEPT, Some(&name));
                return Ok(held.path.join(name));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "too many logs with the same time"))
}

/// How many clean-up records are kept: the newest.
const LOGS_KEPT: usize = 50;

/// Whether `name` is one of the records [`log_name`] makes ("2026-12-01 09.05.07.txt", or
/// with " (n)" before ".txt"). Nothing else in the folder is ever removed.
fn is_log_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".txt") else { return false };
    // the stamp, then nothing or " (digits)": "2026-12-01 09.05.07 (my notes).txt" is the
    // user's own file
    let (stamp, number) = match stem.split_once(" (") {
        Some((stamp, rest)) => (stamp, Some(rest)),
        None => (stem, None),
    };
    if number.is_some_and(|n| !n.strip_suffix(')').is_some_and(|d| !d.is_empty() && d.len() <= 9 && d.bytes().all(|c| c.is_ascii_digit()))) {
        return false;
    }
    let b = stamp.as_bytes();
    b.len() == 19
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b' ',
            13 | 16 => *c == b'.',
            _ => c.is_ascii_digit(),
        })
}

/// The " (n)" of a record's name (0 for the first of its second).
fn log_number(name: &str) -> u32 {
    name.strip_suffix(").txt").and_then(|s| s.rsplit_once(" (")).and_then(|(_, n)| n.parse().ok()).unwrap_or(0)
}

/// Keep the newest `keep` records in `dir` (their names sort by time) and remove the rest.
/// `spare`, the record just written, is never removed, whatever the times of the others say
/// (50 records written while the clock was ahead are all "newer" than it).
#[cfg(test)]
fn prune_logs(dir: &std::path::Path, keep: usize, spare: Option<&str>) {
    if let Ok(held) = sprawl_core::local::directory(dir) {
        prune_held(&held, keep, spare);
    }
}

/// [`prune_logs`] in a held folder: each record is opened through the hold as itself (a plain
/// file with one name; a link at a record's name is left) and removed through that handle.
fn prune_held(held: &sprawl_core::local::Directory, keep: usize, spare: Option<&str>) {
    use sprawl_core::local::{dispose, Disposition, Kind, DELETE, SHARE_READ};
    let open = |name: &str| held.open_in(name, DELETE, SHARE_READ, Disposition::Open, Kind::File, true);
    let Ok(names) = held.names() else { return };
    // oldest first by when each was written (a clock set wrong once can't keep a record for
    // ever), then by its stamp and its number in that second ("(1)" after the plain one)
    let mut logs: Vec<((Option<std::time::SystemTime>, String, u32), String)> = names
        .into_iter()
        .filter(|n| is_log_name(n))
        .filter_map(|name| {
            let written = open(&name).ok()?.metadata().ok().and_then(|m| m.modified().ok());
            Some(((written, name[..19].to_string(), log_number(&name)), name))
        })
        .collect();
    if logs.len() <= keep {
        return;
    }
    logs.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, name) in logs[..logs.len() - keep].iter().filter(|(_, n)| spare != Some(n.as_str())) {
        if let Ok(f) = open(name) {
            let _ = dispose(&f);
        }
    }
}

/// "Stop and close" closes once the run is recorded. When the record couldn't be saved Sprawl
/// stays open instead: the result says so and offers the summary to copy, which closing would
/// throw away with nobody told.
pub fn closes_after(log: Option<&Result<std::path::PathBuf, String>>) -> bool {
    !matches!(log, Some(Err(_)))
}

/// Record a clean-up in a file of its own (time, each item's path, what it freed and what
/// couldn't go). The text, and where it went or why it couldn't be saved (Astra R11: said on
/// the result card, which then offers the text to copy).
fn log_run(items: &[Item], held: &[String], stopped: bool) -> (String, Result<std::path::PathBuf, String>) {
    let now = std::time::SystemTime::now();
    let s = log_text(items, held, stopped, now);
    if crate::settings::read_only() {
        return (s, Err("screenshot runs save nothing".into()));
    }
    let saved = match log_dir() {
        Some(dir) => log_write(&dir, sprawl_core::local_parts(now), &s).map_err(|e| e.to_string()),
        None => Err("LOCALAPPDATA isn't set".into()),
    };
    (s, saved)
}

/// [`log_run`]'s text, for a run that ended at `now`.
fn log_text(items: &[Item], held: &[String], stopped: bool, now: std::time::SystemTime) -> String {
    let mut s = format!("== {} (local time){}\r\n", sprawl_core::local_time(now), if stopped { " (stopped)" } else { "" });
    for it in items {
        match &it.state {
            ItemState::Done(o) => {
                match o.edited {
                    // a database edited in place: rows, not bytes (a privacy part, never space)
                    Some(rows) => {
                        s += &format!("{}\t{} rows taken out of the database, in one transaction\r\n", it.path.display(), rows);
                        if let Some(b) = &o.edit_backup {
                            s += &format!("\t  the copy from before the edit: {}\r\n", b.display());
                        }
                    }
                    None => s += &format!("{}\tfreed {} bytes, {} files\r\n", it.path.display(), o.freed, o.files),
                }
                // a compress ran in Sprawl itself: what it did, file by file
                let alg = it.command.as_deref().and_then(sprawl_advisor::remedies::compress_alg);
                if let (Some(alg), Some(d)) = (alg, &o.compress) {
                    s += &format!("\t  compressed in place ({alg}, in Sprawl): {} compressed, {} compressed already, {} in use, {} changed since the plan, {} failed{}{}\r\n",
                        d.compressed, d.already, d.in_use, d.changed, d.failed,
                        if d.unmeasured > 0 { format!(", {} not measured", d.unmeasured) } else { String::new() },
                        if d.stopped { ", stopped" } else { "" });
                    if let Some(e) = &d.first_error {
                        s += &format!("\t  first error: {e}\r\n");
                    }
                } else if alg.is_some() {
                    s += "\t  compress in place (in Sprawl): not started\r\n";
                } else if let Some(c) = &it.command {
                    // a tool's command, as run, and the last lines it wrote (R7)
                    s += &format!("\t  ran: {c}\r\n");
                    for l in &o.output {
                        s += &format!("\t  | {l}\r\n");
                    }
                }
                if o.recycled > 0 {
                    s += &format!("\t  sent to the Recycle Bin: {} bytes, {} files\r\n", o.recycled, o.recycled_files);
                }
                if let Some(r) = &o.registry {
                    s += &format!("\t  registry values removed: {} ({})\r\n\t  backup: {}\r\n", r.removed, r.title, r.backup.display());
                }
                if o.kept_new > 0 {
                    s += &format!("\t  left {} items new since the scan\r\n", o.kept_new);
                }
                if o.kept_recent > 0 {
                    s += &format!("\t  left {} items newer than the age limit\r\n", o.kept_recent);
                }
                if o.kept_chosen > 0 {
                    s += &format!("\t  left {} items you chose to keep\r\n", o.kept_chosen);
                }
                if o.kept_protected > 0 {
                    s += &format!("\t  left {} items protected (mail stores, disk images and the like)\r\n", o.kept_protected);
                }
                if let Some(keep) = &o.first_kept_path {
                    s += &format!("\t  {}.\r\n", sprawl_advisor::memory::keep_reason(keep));
                }
                for pr in &o.problems {
                    s += &format!("\t  not removed: {pr}\r\n");
                }
                if o.more_problems > 0 {
                    s += &format!("\t  and {} more not removed\r\n", o.more_problems);
                }
                for n in &o.notes {
                    s += &format!("\t  note: {n}\r\n");
                }
            }
            _ => s += &format!("{}\tnot started\r\n", it.path.display()),
        }
    }
    for h in held {
        s += &format!("held back: {h}\r\n");
    }
    s
}

#[cfg(test)]
mod admin_tests {
    use super::*;
    use sprawl_advisor::finding::Source;

    /// Review: opened at the smallest window, the fold scrolls in a capped box and leaves the
    /// list its rows; in a tall window it takes what it needs.
    #[test]
    fn the_open_tray_leaves_the_list_room() {
        // review: opened at 1000x600 the restart fell below a box that cut its text
        assert_eq!(tray_shape(true, 600.0, true), TrayShape { admin_on_top: true, fold: Fold::Compact });
        assert_eq!(tray_shape(false, 600.0, true), TrayShape { admin_on_top: true, fold: Fold::Closed });
        assert_eq!(tray_shape(true, 1000.0, true), TrayShape { admin_on_top: false, fold: Fold::Full });
        assert_eq!(tray_shape(true, 600.0, false).admin_on_top, false);
        assert_eq!(tray_shape(true, 0.0, false).fold, Fold::Full, "not measured yet");
    }

    /// Review nit: records are pruned by when they were written, and "(1)" is newer than the
    /// plain one of the same second; a record stamped in the future can still go.
    #[test]
    fn logs_are_pruned_by_real_time() {
        let mut dir = std::env::temp_dir().join(format!("sprawl-cleanup-prune-{}", std::process::id()));
        let _cleanup_dir = crate::TestCleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let at = |name: &str, secs: u64| {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)).unwrap();
        };
        at("2099-01-01 00.00.00.txt", 1_000);
        at("2026-12-02 11.00.00 (1).txt", 2_000);
        at("2026-12-02 11.00.00.txt", 2_000);
        prune_logs(&dir, 2, None);
        assert!(!dir.join("2099-01-01 00.00.00.txt").exists(), "written first, whatever its stamp");
        prune_logs(&dir, 1, None);
        assert!(dir.join("2026-12-02 11.00.00 (1).txt").exists(), "the later of the same second stays");
        assert!(!dir.join("2026-12-02 11.00.00.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review P3-1: only "stamp.txt" and "stamp (n).txt" are records. A file the user named
    /// after one is theirs, and pruning leaves it.
    #[test]
    fn only_records_are_pruned() {
        assert!(is_log_name("2026-12-01 09.05.07.txt") && is_log_name("2026-12-01 09.05.07 (12).txt"));
        for mine in ["2026-12-01 09.05.07 (my notes).txt", "2026-12-01 09.05.07 (1) copy.txt", "2026-12-01 09.05.07 ().txt", "2026-12-01 09.05.07 (1.txt", "2026-12-01 09.05.07 (1) (2).txt", "2026-12-01 09.05.07 - Copy.txt"] {
            assert!(!is_log_name(mine), "{mine}");
        }
        let mut dir = std::env::temp_dir().join(format!("sprawl-cleanup-mine-{}", std::process::id()));
        let _cleanup_dir = crate::TestCleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("2026-12-01 09.05.07 (my notes).txt"), b"mine").unwrap();
        for s in 0..4u16 {
            log_write(&dir, Some([2026, 12, 2, 10, 0, s]), "run").unwrap();
        }
        prune_logs(&dir, 1, None);
        assert!(dir.join("2026-12-01 09.05.07 (my notes).txt").exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "one record and the user's file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review P3-2: the kept records all carry times later than now (the clock was ahead, then
    /// corrected). The record just written is the oldest by time, and still there to open.
    #[test]
    fn the_record_just_written_is_never_pruned() {
        let mut dir = std::env::temp_dir().join(format!("sprawl-cleanup-ahead-{}", std::process::id()));
        let _cleanup_dir = crate::TestCleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ahead = std::time::SystemTime::now() + std::time::Duration::from_secs(30 * 86_400);
        for k in 0..LOGS_KEPT as u16 {
            let f = std::fs::File::create(dir.join(log_name(Some([2027, 1, 1, 0, k / 60, k % 60]), 0))).unwrap();
            f.set_modified(ahead).unwrap();
        }
        let new = log_write(&dir, Some([2026, 12, 2, 10, 0, 0]), "this run").unwrap();
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "this run", "the record \"See what was removed\" opens");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), LOGS_KEPT + 1, "nothing newer went in its place");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review P3-3: "Stop and close" doesn't close on a record that couldn't be saved.
    #[test]
    fn stop_and_close_stays_open_when_the_record_failed() {
        let mut dir = std::env::temp_dir().join(format!("sprawl-cleanup-norecord-{}", std::process::id()));
        let _cleanup_dir = crate::TestCleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // the record's folder is a file: the save fails as it would on a full or read-only disk
        std::fs::write(dir.join("Cleanup logs"), b"x").unwrap();
        let failed = log_write(&dir.join("Cleanup logs"), None, "run").map_err(|e| e.to_string());
        assert!(failed.is_err());
        assert!(!closes_after(Some(&failed)), "the result card says so and offers the summary");
        let saved = log_write(&dir.join("logs"), None, "run").map_err(|e| e.to_string());
        assert!(closes_after(Some(&saved)) && closes_after(None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Fable on R11: each run has a log of its own (opened at that run, not at the oldest), and
    /// two runs in the same second never write into one file.
    #[test]
    fn each_clean_up_has_its_own_log() {
        let mut dir = std::env::temp_dir().join(format!("sprawl-cleanup-logs-{}", std::process::id()));
        let _cleanup_dir = crate::TestCleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        let when = Some([2026, 12, 1, 9, 5, 7]);
        assert_eq!(log_name(when, 0), "2026-12-01 09.05.07.txt");
        let a = log_write(&dir, when, "first run\r\n").unwrap();
        let b = log_write(&dir, when, "second run\r\n").unwrap();
        assert_ne!(a, b);
        assert_eq!(b.file_name().unwrap(), "2026-12-01 09.05.07 (1).txt");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "first run\r\n");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "second run\r\n");
        // review: a record that can't be written whole is removed, not left half written
        let failing = log_write_with(&dir, Some([2026, 12, 1, 9, 6, 0]), "x", &|f, _| {
            use std::io::Write;
            f.write_all(b"half")?;
            Err(std::io::Error::other("disk full"))
        });
        assert!(failing.is_err());
        assert!(!dir.join("2026-12-01 09.06.00.txt").exists(), "no half record");
        // only the newest are kept, and nothing else in the folder is touched
        std::fs::write(dir.join("notes.txt"), b"mine").unwrap();
        for s in 0..5u16 {
            log_write(&dir, Some([2026, 12, 2, 10, 0, s]), "run").unwrap();
        }
        prune_logs(&dir, 3, None);
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["2026-12-02 10.00.02.txt", "2026-12-02 10.00.03.txt", "2026-12-02 10.00.04.txt", "notes.txt"]);
        assert!(is_log_name("2026-12-01 09.05.07 (1).txt") && !is_log_name("cleanup-log.txt"));
        // a folder that can't be made is an error to say, not silence
        let blocked = dir.join("a file");
        std::fs::write(&blocked, b"x").unwrap();
        assert!(log_write(&blocked.join("sub"), when, "x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_link_at_the_log_folder_or_at_a_record_is_never_followed() {
        let mut dir = std::env::temp_dir().join(format!("sprawl-log-link-{}", std::process::id()));
        let _cleanup_dir = crate::TestCleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        let (elsewhere, logs) = (dir.join("elsewhere"), dir.join("Cleanup logs"));
        std::fs::create_dir_all(&elsewhere).unwrap();
        for s in 0..3 {
            std::fs::write(elsewhere.join(format!("2026-12-02 10.00.0{s}.txt")), b"theirs").unwrap();
        }
        // the folder is a junction: nothing is written through it and nothing there is pruned
        // (where no junction can be made, only this half is left out)
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&logs).arg(&elsewhere).output().is_ok_and(|o| o.status.success());
        if made {
            assert!(log_write(&logs, Some([2026, 12, 2, 11, 0, 0]), "run").is_err());
            prune_logs(&logs, 1, None);
            assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 3, "nothing written or removed through the link");
            std::fs::remove_dir(&logs).unwrap();
        } else {
            eprintln!("the junction half was skipped: no junction could be made here");
        }
        // a record with a second name (a hard link) is not removed by pruning
        std::fs::create_dir_all(&logs).unwrap();
        let outside = dir.join("outside.txt");
        std::fs::write(&outside, b"theirs").unwrap();
        std::fs::hard_link(&outside, logs.join("2026-12-02 09.00.00.txt")).unwrap();
        log_write(&logs, Some([2026, 12, 2, 11, 0, 1]), "run").unwrap();
        prune_logs(&logs, 0, None);
        assert_eq!(std::fs::read(&outside).unwrap(), b"theirs");
        assert!(logs.join("2026-12-02 09.00.00.txt").exists(), "a file with another name is left");
        assert!(!logs.join("2026-12-02 11.00.01.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A privacy part as the engine makes one (cookies of a Chrome profile).
    fn privacy_finding(risk: Risk) -> Finding {
        let path = PathBuf::from(r"C:\Users\Sam\AppData\Local\Google\Chrome\User Data\Default\Network\Cookies");
        let mut f = Finding {
            path: path.clone(),
            owner: Some("Google Chrome".into()),
            bytes: 2 << 20,
            risk,
            remedy: Remedy::Delete,
            command: None,
            title: "Chrome: Cookies (Sam)".into(),
            evidence: vec![],
            confidence: 1.0,
            source: Source::Rule("privacy.chrome/cookies".into()),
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
        f.set_action(Action::Set { part: "privacy.chrome/cookies".into(), files: vec![path] }, false);
        f
    }

    /// Every place that sums, ticks, plans, saves or suggests skips a privacy part, whatever its
    /// risk or size: the headline sums and "Tick the safe ones" (counts_as_space, safe_tick),
    /// "tick enough for N GB" (the plan, and counts_as_space after it), the usual set
    /// (counts_as_space), the saved script, and the Recycle Bin.
    #[test]
    fn privacy_parts_are_never_summed_ticked_planned_or_saved() {
        for risk in [Risk::Green, Risk::Amber, Risk::Orange] {
            let f = privacy_finding(risk);
            assert!(f.privacy());
            assert!(!counts_as_space(&f), "headline sums and the usual set");
            assert!(!safe_tick(&f, true), "Tick the safe ones");
            assert!(sprawl_advisor::plan::plan(std::slice::from_ref(&f), &[true], 1).picked.is_empty(), "tick enough for N GB");
            let s = sprawl_advisor::export::script(&[&f], r"C:\", std::time::SystemTime::now());
            assert!(!s.contains("Cookies"), "the saved script");
            assert!(!goes_to_bin(&f, true), "a privacy set is never recycled");
        }
    }

    /// A registry part (Run box history) is a privacy part too: never in a sum, never ticked for
    /// the user, never to the Recycle Bin, never written to a script.
    #[test]
    fn registry_parts_are_privacy_parts_too() {
        let mut f = Finding {
            path: PathBuf::from(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\RunMRU"),
            owner: Some("Windows Explorer".into()),
            bytes: 0,
            risk: Risk::Amber,
            remedy: Remedy::Delete,
            command: None,
            title: "Windows Explorer: Run box history".into(),
            evidence: vec![],
            confidence: 1.0,
            source: Source::Rule("registry.explorer/runmru".into()),
            allow_protected: false,
            trusted: true,
            builtin: true,
            on_path: false,
            action: None,
            admin: false,
            carved: Vec::new(),
            gain: None,
            forced_from: None,
        };
        f.set_action(Action::Reg { part: "registry.explorer/runmru".into() }, false);
        assert!(f.privacy() && f.registry() && f.command.is_none());
        assert!(!counts_as_space(&f), "never in a space total");
        assert!(!goes_to_bin(&f, true), "never to the Recycle Bin");
        let s = sprawl_advisor::export::script(&[&f], r"C:\", std::time::SystemTime::now());
        assert!(!s.contains("RunMRU") && !s.contains("registry"), "never in a saved script: {s}");
    }

    /// Only the user's own files go to the Recycle Bin, and only with the setting on; caches and
    /// a program's own clean-up command are not recycled.
    #[test]
    fn only_own_files_go_to_the_bin() {
        let mk = |risk: Risk, action: Action| {
            let mut f = Finding {
                path: PathBuf::from(r"C:\Users\Sam\Old project"),
                owner: None,
                bytes: 1 << 20,
                risk,
                remedy: Remedy::Delete,
                command: None,
                title: "x".into(),
                evidence: vec![],
                confidence: 1.0,
                source: Source::Rule("t".into()),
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
            f.set_action(action, false);
            f
        };
        assert!(goes_to_bin(&mk(Risk::Orange, Action::Remove), true));
        assert!(goes_to_bin(&mk(Risk::Orange, Action::Match { pattern: "*.iso".into() }), true));
        assert!(!goes_to_bin(&mk(Risk::Orange, Action::Remove), false), "the setting off: deleted");
        assert!(!goes_to_bin(&mk(Risk::Green, Action::Remove), true), "a cache frees nothing in the bin");
        assert!(!goes_to_bin(&mk(Risk::Amber, Action::Clear { days: 0 }), true));
        assert!(!goes_to_bin(&mk(Risk::Orange, Action::Tool { command: "npm cache clean --force".into() }), true), "a tool decides itself");
    }

    #[test]
    fn an_item_that_needs_administrator_can_be_ticked_for_a_script() {
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Users\Sam"));
        let mut f = Finding {
            path: home.join(r"AppData\Local\Temp"),
            owner: None,
            bytes: 1 << 20,
            risk: Risk::Green,
            remedy: Remedy::Delete,
            command: None,
            title: "Temp".into(),
            evidence: vec![],
            confidence: 1.0,
            source: Source::Rule("t".into()),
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
        f.set_action(Action::Clear { days: 7 }, true);
        // tickable either way; the in-app run holds it back only when not elevated
        assert_eq!(untickable(&f, true), None);
        assert_eq!(held_in_app(&f).is_some(), !sprawl_core::is_elevated());
        f.set_action(Action::Clear { days: 7 }, false);
        assert_eq!(held_in_app(&f), None);
    }

    /// What a gone application left that holds the user's work is shown only: no tick. One
    /// without stays tickable, through the own-files box.
    #[test]
    fn a_leftover_holding_the_users_work_cannot_be_ticked() {
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Users\Sam"));
        let mut f = Finding {
            path: home.join(r"AppData\Local\GoneGame"),
            owner: None,
            bytes: 100 << 20,
            risk: Risk::Orange,
            remedy: Remedy::Info,
            command: None,
            title: "GoneGame (left behind, holds your saved games)".into(),
            evidence: vec![],
            confidence: 0.6,
            source: Source::Rule(sprawl_advisor::leftovers::ID.into()),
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
        assert!(untickable(&f, true).is_some());
        f.remedy = Remedy::Delete;
        f.set_action(Action::Remove, false);
        assert_eq!(untickable(&f, true), None);
        assert!(f.risk >= Risk::Orange, "the own-files box is needed");
    }
}

#[cfg(test)]
mod accounting_tests {
    use super::*;

    #[test]
    fn tool_credit_needs_success_and_complete_comparable_sizes() {
        for (before, after, expected) in [(Some(100), Some(40), 60), (Some(100), Some(100), 0),
            (Some(100), Some(120), 0), (None, Some(0), 0), (Some(100), None, 0)] {
            let mut out = Outcome::default();
            credit_tool(&mut out, before, after);
            assert_eq!(out.freed, expected);
            // unmeasured is not a failure, and credits nothing
            assert!(succeeded(&out));
            assert_eq!(out.saving_unknown, before.is_none() || after.is_none());
        }
        for mut out in [Outcome { problems: vec!["tool failed".into()], ..Default::default() },
            Outcome { stopped: true, ..Default::default() }, Outcome { more_problems: 1, ..Default::default() }] {
            out.freed = 900;
            credit_tool(&mut out, Some(1000), Some(1));
            assert_eq!(out.freed, 0, "failure cannot become a successful saving");
            assert!(!succeeded(&out));
        }
        let tree = |errors| Tree { volumes: Vec::new(), root_path: r"C:\Data".into(), nodes: vec![sprawl_core::Node { size: 40, ..Default::default() }], errors, method: sprawl_core::ScanMethod::Walk };
        assert_eq!(complete_size(None), None);
        assert_eq!(complete_size(Some(&None)), Some(0));
        assert_eq!(complete_size(Some(&Some(tree(1)))), None);
        assert_eq!(complete_size(Some(&Some(tree(0)))), Some(40));
    }
}

#[cfg(test)]
mod selection_context_tests {
    use super::*;

    #[test]
    fn scan_again_drops_every_pick_and_consent_even_before_a_new_report() {
        let mut c = Cleanup::default();
        c.tick_from_ai(["item".into()]);
        c.toggle_privacy("privacy".into());
        c.carry_over(HashSet::from(["restart".into()]), 1);
        c.review_one("item".into());
        c.sync_confirmation_selection(true);
        c.toggle_own_ok();
        c.toggle_privacy_ok();
        c.discard_review_for_rescan();
        assert!(c.ticked().is_empty() && c.privacy_ticked().is_empty());
        assert!(c.pending().is_none() && c.single().is_none());
        assert!(!c.own_ok() && !c.privacy_ok() && !c.is_reviewing());
        assert!(c.running().is_none());
    }

    #[test]
    fn changed_definitions_actions_and_selection_require_fresh_consent() {
        let tree = || Arc::new(Tree { volumes: Vec::new(), root_path: r"C:\Data".into(), nodes: vec![sprawl_core::Node::default()], errors: 0, method: sprawl_core::ScanMethod::Walk });
        let a = tree();
        let b = tree();
        let definitions = sprawl_advisor::cleaners::catalogue(&[sprawl_advisor::rules::RulePack::builtin()]);
        let rule = &definitions[0].parts[0].rule;
        let finding: Finding = serde_json::from_value(serde_json::json!({"path": "C:\\Data\\item", "bytes": 10, "risk": "amber", "remedy": "delete", "title": "item", "evidence": [], "confidence": 1.0, "source": {"kind": "rule", "id": rule}})).unwrap();
        let context = |tree: &Arc<Tree>, f: Finding, defs: Vec<sprawl_advisor::cleaners::CleanerDef>| SelectionContext { tree: Arc::downgrade(tree), findings: vec![f], privacy: vec![], definitions: defs };
        let mut c = Cleanup::default();
        c.bind(Some(context(&a, finding.clone(), definitions.clone())));
        c.ticked.insert(key(&finding.path));
        c.sync_confirmation_selection(false);
        c.own_ok = true;
        c.privacy_ok = true;
        assert!(!c.bind(Some(context(&a, finding.clone(), definitions.clone()))));
        assert!(c.own_ok && c.privacy_ok);
        assert!(c.bind(Some(context(&b, finding.clone(), definitions.clone()))));
        assert!(c.ticked.contains(&key(&finding.path)), "an identical action may stay selected after a fresh scan");
        assert!(!c.own_ok && !c.privacy_ok);
        let mut changed = definitions.clone();
        changed[0].text.push_str("\n# changed");
        assert!(c.bind(Some(context(&b, finding.clone(), changed))));
        assert!(c.ticked.is_empty(), "same rule ID cannot carry a tick to another definition");
        c.ticked.insert(key(&finding.path));
        let mut raised = finding.clone();
        raised.risk = Risk::Orange;
        assert!(review_changed(&finding, &raised), "live revalidation cannot silently raise the consent requirement");
        assert!(!review_changed(&finding, &finding));
        c.bind(Some(context(&b, raised, definitions)));
        assert!(c.ticked.is_empty(), "raised risk cannot inherit the old tick");
        c.own_ok = true;
        c.privacy_ok = true;
        c.privacy_ticked.insert("new privacy selection".into());
        assert!(c.sync_confirmation_selection(false));
        assert!(!c.own_ok && !c.privacy_ok);
    }

    /// Astra on PR 27, round 7 #2: consent given for the Recycle Bin isn't consent to delete
    /// for good: turning recycling off clears the boxes, and the review asks again.
    #[test]
    fn consent_is_bound_to_the_destination() {
        let mut c = Cleanup::default();
        c.ticked.insert(r"c:\data\mine".into());
        c.sync_confirmation_selection(true);
        c.own_ok = true;
        c.privacy_ok = true;
        assert!(!c.sync_confirmation_selection(true), "nothing changed");
        assert!(c.own_ok() && c.privacy_ok);
        assert!(c.sync_confirmation_selection(false), "recycling off: the selection changed");
        assert!(!c.own_ok() && !c.privacy_ok, "consent given again before anything runs");
    }

    /// Astra 1.0.3 review: the Advisor reading the tree again after a clean-up shows no report
    /// for a moment; the other ticks wait for the new one, and stay where it still has them.
    #[test]
    fn ticks_wait_through_a_refresh_with_no_report() {
        let a = Arc::new(Tree { volumes: Vec::new(), root_path: r"C:\Data".into(), nodes: vec![sprawl_core::Node::default()], errors: 0, method: sprawl_core::ScanMethod::Walk });
        let b = Arc::new((*a).clone());
        let item = |p: &str| -> Finding { serde_json::from_value(serde_json::json!({"path": p, "bytes": 10, "risk": "green", "remedy": "delete", "title": "x", "evidence": [], "confidence": 1.0, "source": {"kind": "model", "id": "m"}})).unwrap() };
        let (one, two) = (item(r"C:\Data\one"), item(r"C:\Data\two"));
        let ctx = |t: &Arc<Tree>, f: Vec<Finding>| SelectionContext { tree: Arc::downgrade(t), findings: f, privacy: vec![], definitions: vec![] };
        let mut c = Cleanup::default();
        c.bind(Some(ctx(&a, vec![one.clone(), two.clone()])));
        c.ticked.insert(key(&one.path));
        c.ticked.insert(key(&two.path));
        c.bind(None);
        assert_eq!(c.ticked.len(), 2, "no report: the ticks wait");
        // the refreshed report: `one` went (cleaned), `two` is as it was
        c.bind(Some(ctx(&b, vec![two.clone()])));
        assert_eq!(c.ticked.iter().collect::<Vec<_>>(), [&key(&two.path)]);
    }
}

#[cfg(test)]
mod age_tests {
    #[test]
    fn an_old_scan_says_how_old() {
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        let after = |m: u64| t + std::time::Duration::from_secs(m * 60);
        assert_eq!(super::scan_age_words(t, after(59)), None);
        assert_eq!(super::scan_age_words(t, after(61)).as_deref(), Some("an hour"));
        assert_eq!(super::scan_age_words(t, after(185)).as_deref(), Some("3 hours"));
        assert_eq!(super::scan_age_words(t, after(3 * 1440)).as_deref(), Some("3 days"));
        // a clock set back: nothing to say
        assert_eq!(super::scan_age_words(after(10), t), None);
        // the user's own warning time
        assert_eq!(super::scan_age_words_after(t, after(20), 15).as_deref(), Some("20 minutes"));
        assert_eq!(super::scan_age_words_after(t, after(20), 30), None);
    }
}

#[cfg(test)]
mod machine_wide_tests {
    use super::*;

    fn dism(builtin: bool, id: &str) -> Finding {
        let mut f = Finding {
            path: r"C:\Windows\WinSxS".into(), owner: None, bytes: 5 << 30, risk: Risk::Green,
            remedy: Remedy::Command, command: None, title: "Windows component store".into(), evidence: vec![],
            confidence: 0.9, source: Source::Rule(id.into()), allow_protected: true,
            trusted: builtin, builtin, on_path: true, action: None, admin: false,
            carved: vec![], gain: None, forced_from: None,
        };
        f.set_action(Action::Tool { command: "DISM /Online /Cleanup-Image /StartComponentCleanup".into() }, true);
        f
    }

    /// DISM from the built-in pack can be ticked (it acts on Windows, not an account's
    /// folders); the same command from anything else is still another account's.
    #[test]
    fn windows_own_clean_ups_can_be_ticked() {
        assert_eq!(untickable(&dism(true, "win.component-store"), true), None);
        assert_eq!(untickable(&dism(false, "win.component-store"), true), Some(""), "not the built-in pack: no action at all");
        assert_eq!(untickable(&dism(true, "user.dism"), true), Some("Another account's"));
        // git's own clean-ups of a repository act on the folder named, too
        assert_eq!(untickable(&dism(true, sprawl_advisor::devgit::WORKTREE), true), None);
    }
}

#[cfg(test)]
mod compressed_tests {
    use sprawl_advisor::memory::Compressed;
    use sprawl_core::wof::Done;

    fn rec(saved: u64, partial: bool) -> Compressed {
        Compressed { path: r"C:\Games\Old".into(), alg: "xpress8k".into(), when: 1, saved, size: 1000, partial }
    }

    /// Run 1 compressed A and found B busy. The retry leaves A out (compressed already) and B
    /// doesn't get smaller, or is gone: nothing more, no errors, so the record is complete
    /// with run 1's saving.
    #[test]
    fn a_clean_retry_that_saves_nothing_completes_the_record() {
        let mut list = vec![rec(300, true)];
        super::note_compressed(&mut list, r"c:\games\old", "xpress8k", 2, 1000, 0, &Done::default(), true);
        assert_eq!(list, vec![Compressed { path: r"c:\games\old".into(), when: 2, ..rec(300, false) }]);
        // a retry with B still busy stays partial (nothing new to record)
        let mut list = vec![rec(300, true)];
        super::note_compressed(&mut list, r"C:\Games\Old", "xpress8k", 2, 1000, 0, &Done { in_use: 1, ..Done::default() }, true);
        assert_eq!(list, vec![rec(300, true)]);
        // nor does a run with problems complete it
        super::note_compressed(&mut list, r"C:\Games\Old", "xpress8k", 2, 1000, 0, &Done::default(), false);
        assert_eq!(list, vec![rec(300, true)]);
        // and a clean run that saved nothing records nothing for a folder never compressed
        let mut list = Vec::new();
        super::note_compressed(&mut list, r"C:\Games\Old", "xpress8k", 2, 1000, 0, &Done::default(), true);
        assert!(list.is_empty());
    }
}

#[cfg(test)]
mod second_try_tests {
    use super::*;

    #[test]
    fn a_second_click_never_deletes_these_whole() {
        let home = PathBuf::from(std::env::var("USERPROFILE").unwrap().to_lowercase());
        let win = PathBuf::from(std::env::var("SystemRoot").unwrap().to_lowercase());
        for p in [PathBuf::from(r"c:\pagefile.sys"), PathBuf::from(r"c:\games"), win.join(r"temp"), home.clone(), home.parent().unwrap().to_path_buf(), home.join(r"downloads"), home.join(r"appdata"), home.join(r"appdata\local")] {
            assert!(second_try_place_refused(&p), "{}", p.display());
        }
        for p in [home.join(r"downloads\old installers"), home.join(r"appdata\local\sandfall"), PathBuf::from(r"d:\games\old")] {
            assert!(!second_try_place_refused(&p), "{}", p.display());
        }
    }
}

#[cfg(test)]
mod review_tests {
    use super::{done_words, final_action, lead_line, Done, Fate};

    /// The banner after compressing: never "deleted", and what was left is said.
    #[test]
    fn a_compress_is_never_called_a_delete() {
        let d = Done { freed: 3 << 30, items: 1, compressed_items: 1, compressed_files: 900, in_use: 2, ..Done::default() };
        let w = done_words(&d);
        assert!(!w.contains("deleted for good") && w.contains("nothing was deleted") && w.contains("2 file(s)"), "{w}");
        let d = Done { already_compressed: 40, ..Done::default() };
        assert!(done_words(&d).contains("compressed already"));
        // a delete and a compress together: each said as it is
        let d = Done { items: 2, deleted_items: 1, compressed_items: 1, compressed_files: 5, ..Done::default() };
        let w = done_words(&d);
        assert!(w.starts_with("The caches were deleted for good.") && w.contains("Compressed in place"), "{w}");
        assert_eq!(done_words(&Done { items: 1, deleted_items: 1, ..Done::default() }), "They were deleted for good.");
    }

    #[test]
    fn the_button_names_what_it_does() {
        assert_eq!(final_action(&[Fate::Gone], 0), "Delete 1 for good");
        assert_eq!(final_action(&[Fate::Bin, Fate::Gone, Fate::Bin], 0), "Delete 1 for good, recycle 2");
        assert_eq!(final_action(&[Fate::Tool, Fate::Tool], 1), "Delete 1 privacy item without the Recycle Bin, run 2 clean-ups");
        assert_eq!(final_action(&[], 2), "Delete 2 privacy items without the Recycle Bin");
        assert_eq!(final_action(&[Fate::Gone, Fate::Bin], 1), "Delete 1 item and 1 privacy item without the Recycle Bin, recycle 1");
        assert_eq!(final_action(&[Fate::Link], 0), "Link 1");
        assert_eq!(final_action(&[], 0), "Clean up now");
        assert_eq!(final_action(&[Fate::Gone, Fate::Bin, Fate::Tool, Fate::Link], 0), "Delete 1 for good, clean up 3 more", "what can't be undone is always named");
        assert_eq!(final_action(&[Fate::Bin, Fate::Tool, Fate::Link], 2), "Delete 2 privacy items without the Recycle Bin, clean up 3 more", "privacy sets are named with what is deleted (Astra 1.0.2 S4 #2)");
        assert_eq!(final_action(&[Fate::Bin, Fate::Tool, Fate::Link, Fate::Compress], 0), "Clean up now", "too many parts for a button");
        // the first line agrees with the groups (Astra 1.0.2 S4 #3)
        assert!(!lead_line(&[Fate::Compress], 0).contains("Deleted for good"));
        assert!(!lead_line(&[Fate::Shrink], 0).contains("Deleted for good"));
        assert!(lead_line(&[Fate::Tool], 0).contains("usually for good"));
        assert!(lead_line(&[Fate::Bin, Fate::Bin], 0).starts_with("Sent to the Recycle Bin"), "the bin alone: plainly");
        // anything else beside the bin (a tool, compression...): the bin group is named, so its
        // sentence isn't read as the whole review's fate (round 3, S4 #3)
        for o in [&[Fate::Bin, Fate::Compress][..], &[Fate::Bin, Fate::Tool][..], &[Fate::Bin, Fate::Link][..], &[Fate::Bin, Fate::Shrink][..]] {
            let l = lead_line(o, 0);
            assert!(l.starts_with("What is under \"To the Recycle Bin\" goes there") && !l.contains("Sent to the Recycle Bin"), "{o:?}: {l}");
        }
        assert!(lead_line(&[], 1).starts_with("The privacy items are deleted without the Recycle Bin"));
        // mixed: only the counted groups skip the bin; compression deletes nothing (re-review S4 #3)
        for (o, p) in [(&[Fate::Gone, Fate::Bin, Fate::Compress][..], 0), (&[Fate::Bin, Fate::Link][..], 1)] {
            let l = lead_line(o, p);
            assert!(!l.contains("the rest") && l.contains("To the Recycle Bin"), "{l}");
        }
        assert!(lead_line(&[Fate::Gone, Fate::Compress], 0).starts_with("What is under \"Deleted for good\""));
        assert!(lead_line(&[Fate::Link], 0).starts_with("Nothing is deleted"));
        assert!(!lead_line(&[Fate::Link, Fate::Gone], 0).contains("lose nothing"));
        assert_eq!(lead_line(&[], 0), "");
        assert_eq!(final_action(&[Fate::Compress, Fate::Shrink], 0), "Compress 1, shrink 1");
    }
}

/// The run's boundaries: the review and the plan, the worker, and what the screen and the
/// record take from it. Each test works in a folder of its own under the temp folder, and the
/// worker's effects are a stand-in that deletes nothing.
#[cfg(test)]
mod run_tests {
    use super::*;
    use sprawl_advisor::finding::Source;
    use std::sync::mpsc::Sender;
    use std::sync::Mutex;
    use std::time::Duration;

    /// The consent boxes ticked for what is ticked now, with the Recycle Bin setting `bin_on`
    /// (as `sync_confirmation_selection` records it, without clearing the review's receipts).
    fn consent_to(c: &mut Cleanup, bin_on: bool) {
        c.confirmation_selection = Some((c.ticked.clone(), c.privacy_ticked.clone(), c.single.clone(), bin_on));
    }

    /// A folder of this test's own in the temp folder, made empty: the only place it touches.
    /// temp_dir() can be an 8.3 short name (as on a runner, `C:\Users\RUNNER~1\...`) while a
    /// rescan says every folder the long way, so the test's own paths say it the long way too.
    fn fixture(name: &str) -> (PathBuf, crate::TestCleanup) {
        let mut dir = std::env::temp_dir().join(format!("sprawl-run-{name}-{}", std::process::id()));
        let cleanup = crate::TestCleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (sprawl_core::canonical_root(&dir), cleanup)
    }

    /// A folder `name` in `dir` holding one file of 1000 bytes.
    fn folder(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("data.bin"), vec![0u8; 1000]).unwrap();
        p
    }

    /// A built-in rule's finding of 1000 bytes at `path`, titled by its name.
    fn finding(path: &Path, risk: Risk, remedy: Remedy, action: Action) -> Finding {
        let mut f = Finding {
            path: path.to_path_buf(),
            owner: None,
            bytes: 1000,
            risk,
            remedy,
            command: None,
            title: path.file_name().unwrap().to_string_lossy().into_owned(),
            evidence: vec![],
            confidence: 1.0,
            source: Source::Rule("test.rule".into()),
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
        f.set_action(action, false);
        f
    }

    fn titles(items: &[Item]) -> Vec<&str> {
        items.iter().map(|it| it.title.as_str()).collect()
    }

    /// (a) What the review shows as running is what the run takes, unless something changed
    /// after the review (the risk, the Keep list, the application). What the review holds
    /// back, the run holds back too. Each refusal is said, in the order of the ticks.
    #[test]
    fn the_review_and_the_plan_agree() {
        let (dir, _cleanup) = fixture("agree");
        let delete = |name: &str| finding(&folder(&dir, name), Risk::Green, Remedy::Delete, Action::Remove);
        let ok = delete("ok");
        // not from the built-in rules: the check again raises it to amber
        let mut raised = delete("raised");
        raised.builtin = false;
        let kept = delete("kept");
        // the user's own files with the bin on, on a drive that has none: never deleted instead
        let net = finding(Path::new(r"\\nohost.invalid\share\net"), Risk::Orange, Remedy::Delete, Action::Remove);
        let (open, unknown, warn, closed) = (delete("open"), delete("unknown"), delete("warn"), delete("closed"));
        let ticks = vec![ok, raised, kept.clone(), net.clone(), open, unknown, warn, closed];
        let t = rescan(&dir).unwrap();
        let never = sprawl_advisor::safety::Never::default_list();
        let spare = clean::Spare { keep: vec![kept.path.clone()], ..clean::Spare::default() };
        // the front end gives a part a gate only when its application must be closed: `warn`
        // has none, and `closed` has one though its application isn't open now
        let gate = |f: &Finding| matches!(f.title.as_str(), "open" | "unknown" | "closed").then(|| ("Editor".to_string(), vec!["editor.exe".to_string()]));
        // the front end says an application Windows can't answer for is open, when it must be closed
        let app_open = |f: &Finding| match f.title.as_str() {
            "open" | "unknown" => Some(("Editor".to_string(), Closed::Must)),
            "warn" => Some(("Editor".to_string(), Closed::Warn)),
            _ => None,
        };
        let mut c = Cleanup::default();
        c.begin_review();
        let (shown, review_held) = c.review_split(ticks.iter().cloned().enumerate().collect(), || unreachable!("no command to review"), true);
        let net_why = held_here(&net, true).unwrap();
        assert!(net_why.starts_with("a network folder has no Recycle Bin, so it would stay"), "{net_why}");
        assert_eq!(shown.iter().map(|(i, f)| (*i, f.title.as_str())).collect::<Vec<_>>(), [(0, "ok"), (1, "raised"), (2, "kept"), (4, "open"), (5, "unknown"), (6, "warn"), (7, "closed")]);
        assert_eq!(review_held.iter().map(|(f, why)| (f.title.as_str(), why.as_str())).collect::<Vec<_>>(), [("net", net_why.as_str())]);
        // the run, as the front end starts it: every tick, checked again
        for f in &ticks {
            c.toggle(key(&f.path));
        }
        let mut all: Vec<PathBuf> = ticks.iter().map(|f| PathBuf::from(key(&f.path))).collect();
        let (picked, mut held) = c.shown_as_runnable(ticks.into_iter().enumerate().collect());
        assert!(held.is_empty());
        consent_to(&mut c, true);
        let plan = c.plan_run(picked.into_iter().map(|(_, f)| f), &mut held, &t, &never, &spare, &c.selection(true), gate, app_open);
        assert_eq!(titles(plan.items()), ["ok", "warn", "closed"]);
        // each item is judged in the plan as the review had it: every tick, those held back too
        let mut roots = plan.roots.clone();
        roots.sort();
        all.sort();
        assert_eq!(roots, all);
        assert!(plan.items().iter().all(|it| !it.recycle && matches!(it.state, ItemState::Waiting)));
        // each row's work: in the same order, and the application to check again just before
        assert_eq!(plan.work.iter().map(|w| (w.0.clone(), w.2.clone())).collect::<Vec<_>>(),
            [(dir.join("ok"), None), (dir.join("warn"), None), (dir.join("closed"), Some(("Editor".to_string(), vec!["editor.exe".to_string()])))]);
        assert_eq!(held, [
            "raised: its risk or cleanup scope changed. Check again and review the updated item before cleaning it.".to_string(),
            format!("kept: not cleaned. {}", sprawl_advisor::memory::keep_reason(&kept.path)),
            format!("net: not cleaned, {net_why}"),
            "open: not cleaned, Editor is open. Close it, then clean up again.".to_string(),
            "unknown: not cleaned, Editor is open. Close it, then clean up again.".to_string(),
        ]);
        // what the run takes, the review showed as running
        assert!(plan.items().iter().all(|it| shown.iter().any(|(_, f)| f.path == it.path)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// (a) An external command runs only on the receipt its review made: missing or failed, it
    /// is held before the run (not shown as runnable) and again in the plan. A compression's
    /// review is kept as it was shown until the review opens again.
    #[test]
    fn a_command_runs_only_on_its_review() {
        let (dir, _cleanup) = fixture("receipts");
        let tool = |name: &str| finding(&folder(&dir, name), Risk::Green, Remedy::Command, Action::Tool { command: "npm cache clean --force".into() });
        let (missing, failed) = (tool("missing"), tool("failed"));
        let packed = folder(&dir, "packed");
        let t = rescan(&dir).unwrap();
        let never = sprawl_advisor::safety::Never::default_list();
        let mut c = Cleanup::default();
        c.begin_review();
        c.reviewed_tools.get_mut().insert((failed.path.clone(), "npm cache clean --force".into()), Err("its scope couldn't be resolved".into()));
        let ticks = vec![(0, missing.clone()), (1, failed.clone())];
        let (picked, mut held) = c.shown_as_runnable(ticks.clone());
        assert!(picked.is_empty());
        assert_eq!(held, ["missing: not cleaned, the external command wasn't shown as runnable in this review", "failed: not cleaned, the external command wasn't shown as runnable in this review"]);
        // the plan holds them too, whatever reaches it
        held.clear();
        consent_to(&mut c, false);
        let plan = c.plan_run(ticks.into_iter().map(|(_, f)| f), &mut held, &t, &never, &clean::Spare::default(), &c.selection(false), |_| None, |_| None);
        assert!(plan.items().is_empty());
        if sprawl_core::is_elevated() {
            // elevated (a CI runner is), the administrator check refuses npm before the review is asked
            assert!(held.len() == 2 && held.iter().zip(["missing", "failed"]).all(|(h, t)| h.starts_with(&format!("{t}: not cleaned, not run as administrator: "))), "{held:?}");
        } else {
            assert_eq!(held, ["missing: not cleaned, review the external command again", "failed: not cleaned, review the external command again"]);
        }
        // a compression: the refusal shown stays the one shown while the review is open
        let command = format!("{}xpress8k {}", sprawl_advisor::remedies::COMPRESS, sprawl_advisor::rules::ps_quote(&format!("{}\\*", packed.display())));
        let mut f = finding(&packed, Risk::Green, Remedy::Command, Action::Tool { command: command.clone() });
        f.source = Source::Rule("remedy.compact".into());
        f.set_action(Action::Tool { command: command.clone() }, false);
        assert_eq!(compression_command(&f).as_deref(), Some(command.as_str()));
        c.reviewed_compressions.get_mut().insert((packed.clone(), command.clone()), Err("shown at review".into()));
        let (shown, review_held) = c.review_split(vec![(0, f.clone())], || unreachable!("no external command"), false);
        assert!(shown.is_empty());
        assert_eq!(review_held.iter().map(|(_, why)| why.as_str()).collect::<Vec<_>>(), ["shown at review"]);
        // opened again: the shown refusal is forgotten and the folder reviewed again. A command
        // that names another folder is refused by the review itself, wherever TEMP is.
        c.begin_review();
        let elsewhere = format!("{}xpress8k {}", sprawl_advisor::remedies::COMPRESS, sprawl_advisor::rules::ps_quote(&format!("{}\\*", dir.join("elsewhere").display())));
        let mut again = f.clone();
        again.set_action(Action::Tool { command: elsewhere }, false);
        let (shown, review_held) = c.review_split(vec![(0, again)], || unreachable!("no external command"), false);
        assert!(shown.is_empty());
        assert_eq!(review_held.iter().map(|(_, why)| why.as_str()).collect::<Vec<_>>(), ["not a compression command for this folder"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A compress command for `p`, from a rule that is not the compress rule: the check again
    /// passes it in any temp folder, so the plan reaches the receipt whatever TEMP is.
    fn compress_finding(p: &Path) -> (Finding, String) {
        let command = format!("{}xpress8k {}", sprawl_advisor::remedies::COMPRESS, sprawl_advisor::rules::ps_quote(&format!("{}\\*", p.display())));
        (finding(p, Risk::Green, Remedy::Command, Action::Tool { command: command.clone() }), command)
    }

    /// (a) A reviewed external command runs on its receipt: accepted, it is shown as runnable
    /// and planned with that receipt; made for another item, or kept after the review closed,
    /// it is held.
    #[test]
    fn an_external_commands_receipt_is_taken_only_as_reviewed() {
        let (dir, _cleanup) = fixture("tool-receipts");
        let command = "npm cache clean --force";
        let tool = |name: &str| finding(&folder(&dir, name), Risk::Green, Remedy::Command, Action::Tool { command: command.into() });
        let (good, other_item, other_rule, other_made_for) = (tool("good"), tool("item"), tool("rule"), tool("made-for"));
        let mut rule_changed = other_made_for.clone();
        rule_changed.source = Source::Rule("another.rule".into());
        let t = rescan(&dir).unwrap();
        let never = sprawl_advisor::safety::Never::default_list();
        let key = |f: &Finding| (f.path.clone(), command.to_string());
        let mut c = Cleanup::default();
        c.begin_review();
        {
            let receipts = c.reviewed_tools.get_mut();
            receipts.insert(key(&good), Ok(clean::ReviewedExternal::for_test(&good)));
            // a receipt made for another folder's finding, and one made for another rule's
            receipts.insert(key(&other_item), Ok(clean::ReviewedExternal::for_test(&other_made_for)));
            receipts.insert(key(&other_rule), Ok(clean::ReviewedExternal::for_test(&{ let mut r = other_rule.clone(); r.source = Source::Rule("another.rule".into()); r })));
        }
        let ticks: Vec<_> = [&good, &other_item, &other_rule].into_iter().cloned().enumerate().collect();
        let (picked, held) = c.shown_as_runnable(ticks.clone());
        assert_eq!(picked.iter().map(|(_, f)| f.title.as_str()).collect::<Vec<_>>(), ["good"]);
        assert_eq!(held, ["item: not cleaned, the external command wasn't shown as runnable in this review", "rule: not cleaned, the external command wasn't shown as runnable in this review"]);
        let mut held = Vec::new();
        consent_to(&mut c, false);
        let plan = c.plan_run(ticks.iter().cloned().map(|(_, f)| f), &mut held, &t, &never, &clean::Spare::default(), &c.selection(false), |_| None, |_| None);
        if sprawl_core::is_elevated() {
            // elevated (a CI runner is), the administrator check refuses npm before any receipt is read
            assert!(plan.items().is_empty());
            assert!(held.len() == 3 && held.iter().all(|h| h.contains(": not cleaned, not run as administrator: ")), "{held:?}");
        } else {
            assert_eq!(titles(plan.items()), ["good"]);
            assert_eq!(plan.work[0].5.as_ref().map(|r| r.description()), Some(clean::ReviewedExternal::for_test(&good).description()));
            assert_eq!(held, ["item: not cleaned, review the external command again", "rule: not cleaned, review the external command again"]);
        }
        // the review closed: the receipt is still in hand, and no longer lets the item run
        c.close_review();
        let (picked, held) = c.shown_as_runnable(vec![(0, good)]);
        assert!(picked.is_empty());
        assert_eq!(held, ["good: not cleaned, the external command wasn't shown as runnable in this review"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// (a) A reviewed compression runs on its receipt: accepted, shown and planned with it;
    /// made for another command or folder, or kept after the review closed, it is held, said
    /// in the compression's own words.
    #[test]
    fn a_compressions_receipt_is_taken_only_as_reviewed() {
        let (dir, _cleanup) = fixture("compress-receipts");
        let (good, good_cmd) = compress_finding(&folder(&dir, "good"));
        let (cmd_item, cmd_item_cmd) = compress_finding(&folder(&dir, "cmd"));
        let (path_item, path_item_cmd) = compress_finding(&folder(&dir, "path"));
        let t = rescan(&dir).unwrap();
        let never = sprawl_advisor::safety::Never::default_list();
        let made = |path: &Path, command: &str| Ok(sprawl_advisor::remedies::ReviewedCompression::for_test(path, command));
        let mut c = Cleanup::default();
        c.begin_review();
        c.reviewed_compressions.get_mut().extend([
            ((good.path.clone(), good_cmd.clone()), made(&good.path, &good_cmd)),
            // kept under the item, but made for another command, and for another folder
            ((cmd_item.path.clone(), cmd_item_cmd.clone()), made(&cmd_item.path, &cmd_item_cmd.replace("xpress8k", "lzx"))),
            ((path_item.path.clone(), path_item_cmd.clone()), made(&good.path, &path_item_cmd)),
        ]);
        let (shown, review_held) = c.review_split(vec![(0, good.clone())], || unreachable!("no external command"), false);
        assert_eq!((shown.len(), review_held.len()), (1, 0));
        let said = "not compressed, review the directory again";
        let all = [good.clone(), cmd_item, path_item];
        let mut held = Vec::new();
        consent_to(&mut c, false);
        let plan = c.plan_run(all.iter().cloned(), &mut held, &t, &never, &clean::Spare::default(), &c.selection(false), |_| None, |_| None);
        assert_eq!(titles(plan.items()), ["good"]);
        assert!(plan.work[0].6.as_ref().is_some_and(|r| r.matches(&good.path, &good_cmd)));
        assert_eq!(held, [format!("cmd: {said}"), format!("path: {said}")]);
        // the review closed: nothing compresses on the receipts it left
        c.close_review();
        let mut held = Vec::new();
        consent_to(&mut c, false);
        let plan = c.plan_run(std::iter::once(good), &mut held, &t, &never, &clean::Spare::default(), &c.selection(false), |_| None, |_| None);
        assert!(plan.items().is_empty());
        assert_eq!(held, [format!("good: {said}")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Astra on PR 27, round 9 (round 10 #2): a held edit doesn't run. The confirmation's
    /// Preview failed (a log beside the database, or its files unreadable), or was never shown:
    /// the run is handed no work for that database, says why, and the database is byte for
    /// byte as it was. Shown with rows, the edit takes those rows as its ceiling, while the
    /// review is open and for that database only.
    #[test]
    fn a_held_edit_does_not_run() {
        let (dir, _cleanup) = fixture("held-edit");
        let db = dir.join("places.sqlite");
        std::fs::write(&db, b"a history database").unwrap();
        let before = std::fs::read(&db).unwrap();
        let mut f = finding(&db, Risk::Amber, Remedy::Delete, Action::Edit { part: "privacy.firefox/history".into(), file: db.clone(), rows: 26 });
        f.source = Source::Rule("privacy.firefox/history".into());
        let t = rescan(&dir).unwrap();
        let never = sprawl_advisor::safety::Never::default_list();
        let plan = |c: &mut Cleanup| {
            let mut held = Vec::new();
            consent_to(c, false);
            let p = c.plan_run(std::iter::once(f.clone()), &mut held, &t, &never, &clean::Spare::default(), &c.selection(false), |_| None, |_| None);
            (p.work.len(), held)
        };
        let mut c = Cleanup::default();
        c.begin_review();
        let unclean = sprawl_advisor::privacy::UNCLEAN;
        // shown held back, for a log beside it: held, in those words
        c.note_edit_review(&f, Some(&clean::Preview { held: Some(unclean.to_string()), ..Default::default() }));
        c.shown_edit_reviews();
        // its reason carried on after the comma, lower case
        assert_eq!(plan(&mut c), (0, vec![format!("{}: not cleaned, the browser{}", f.title, &unclean["The browser".len()..])]));
        // shown with no files (they couldn't be read), or with no Preview at all
        c.note_edit_review(&f, Some(&clean::Preview::default()));
        c.shown_edit_reviews();
        assert_eq!(plan(&mut c), (0, vec![format!("{}: not cleaned, its files couldn't be read when the confirmation was shown", f.title)]));
        c.note_edit_review(&f, None);
        c.shown_edit_reviews();
        assert_eq!(plan(&mut c).0, 0);
        // never shown in this review
        c.begin_review();
        assert_eq!(plan(&mut c), (0, vec![format!("{}: not cleaned, the confirmation didn't show what it would take out: review it again", f.title)]));
        assert_eq!(std::fs::read(&db).unwrap(), before, "the database is byte for byte as it was");
        // shown with rows: those are the ceiling, for that database, while the review is open
        let shown = clean::Preview { files: 1, rows: 20, biggest: vec![(db.clone(), 18)], ..Default::default() };
        c.note_edit_review(&f, Some(&shown));
        assert!(c.edit_ceiling(&f).is_err(), "drawn, not yet on screen");
        c.shown_edit_reviews();
        assert_eq!(c.edit_ceiling(&f), Ok(20));
        let mut action = f.action.clone().unwrap();
        cap_edit(&mut action, c.edit_ceiling(&f).ok());
        assert!(matches!(action, Action::Edit { rows: 20, .. }), "the run is handed the rows shown: {action:?}");
        let mut other = f.clone();
        other.action = Some(Action::Edit { part: "privacy.firefox/history".into(), file: dir.join("other.sqlite"), rows: 26 });
        assert!(c.edit_ceiling(&other).is_err(), "another database isn't the one shown");
        c.close_review();
        assert!(c.edit_ceiling(&f).is_err(), "the review closed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Astra on PR 27, round 11 #4: a receipt counts only once its review is on screen. A
    /// confirmation showing the edit held is on screen; a new draw with rows fails to load: the
    /// one on screen (held) stays what a yes runs.
    #[test]
    fn a_receipt_counts_only_once_its_review_is_shown() {
        let db = PathBuf::from(r"C:\t\places.sqlite");
        let mut f = finding(&db, Risk::Amber, Remedy::Delete, Action::Edit { part: "privacy.firefox/history".into(), file: db.clone(), rows: 26 });
        f.source = Source::Rule("privacy.firefox/history".into());
        let mut c = Cleanup::default();
        c.begin_review();
        let unclean = sprawl_advisor::privacy::UNCLEAN;
        c.note_edit_review(&f, Some(&clean::Preview { held: Some(unclean.to_string()), ..Default::default() }));
        c.shown_edit_reviews();
        assert_eq!(c.edit_ceiling(&f), Err(unclean.to_string()));
        // drawn again with rows, and the draw didn't load
        c.note_edit_review(&f, Some(&clean::Preview { files: 1, rows: 26, biggest: vec![(db.clone(), 1)], ..Default::default() }));
        c.unshown_edit_reviews();
        assert_eq!(c.edit_ceiling(&f), Err(unclean.to_string()), "the review on screen still holds it");
        // and a later draw that loads shows what it shows
        c.note_edit_review(&f, Some(&clean::Preview { files: 1, rows: 26, biggest: vec![(db.clone(), 1)], ..Default::default() }));
        c.shown_edit_reviews();
        assert_eq!(c.edit_ceiling(&f), Ok(26));
        // round 12 #5: a draw made before the review began again isn't published by a later show
        c.note_edit_review(&f, Some(&clean::Preview { files: 1, rows: 26, biggest: vec![(db.clone(), 1)], ..Default::default() }));
        c.begin_review();
        c.shown_edit_reviews();
        assert!(c.edit_ceiling(&f).is_err(), "the earlier review's draw went with it");
    }

    /// What each refresh of the Keep list does, in turn: fails, or finds a new Keep.
    type KeepSteps = std::collections::VecDeque<Result<Option<PathBuf>, String>>;

    /// An execution's item, and the names of the plan's items it was judged in.
    type Judged = (String, Option<Vec<String>>);

    /// A stand-in for the worker's effects: it deletes nothing, and notes what it was asked.
    #[derive(Clone, Default)]
    struct Fake {
        privacy_on: bool,
        /// [`KeepSteps`].
        keeps: Arc<Mutex<KeepSteps>>,
        skipped: Arc<Mutex<std::collections::VecDeque<Result<Vec<PathBuf>, String>>>>,
        stamp: Option<crate::drives::VolumeStamp>,
        calls: Arc<Mutex<Vec<String>>>,
        /// What each execution was handed: the item, its action, the receipts, the Keep list.
        execs: Arc<Mutex<Vec<String>>>,
        /// And what its review showed of it.
        shown: ShownSeen,
        /// See [`Judged`].
        plans: Arc<Mutex<Vec<Judged>>>,
    }

    /// Each execution's item and what its review showed of it.
    type ShownSeen = Arc<Mutex<Vec<(String, Option<clean::Shown>)>>>;

    fn name(p: &Path) -> String {
        p.file_name().unwrap().to_string_lossy().into_owned()
    }

    impl Fake {
        fn note(&self, s: String) {
            self.calls.lock().unwrap().push(s);
        }

        /// The items it was asked to clean up.
        fn ran(&self) -> Vec<String> {
            self.calls.lock().unwrap().iter().filter_map(|c| c.strip_prefix("run ").map(str::to_string)).collect()
        }
    }

    impl Effects for Fake {
        fn privacy_on(&self) -> bool {
            self.note("privacy".into());
            self.privacy_on
        }

        fn still_open(&self, path: &Path, app: &str, _exes: &[String]) -> Option<String> {
            self.note(format!("open {}", name(path)));
            (app == "Editor").then(|| format!("{}: left alone, {app} is open", path.display()))
        }

        fn refresh_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String> {
            self.note("keeps".into());
            match self.keeps.lock().unwrap().pop_front() {
                Some(Err(why)) => Err(why),
                Some(Ok(Some(new))) => {
                    keep.push(new);
                    Ok(())
                }
                _ => Ok(()),
            }
        }

        fn exclusions(&self) -> Result<Vec<PathBuf>, String> {
            self.skipped.lock().unwrap().pop_front().unwrap_or_else(|| Ok(Vec::new()))
        }

        fn volume_stamp(&self, _: &Path) -> Option<crate::drives::VolumeStamp> {
            self.stamp.clone()
        }

        fn execute(
            &self,
            path: &Path,
            action: &Action,
            reviewed: Option<&clean::ReviewedExternal>,
            compression: Option<&sprawl_advisor::remedies::ReviewedCompression>,
            shown: Option<&clean::Shown>,
            spare: &clean::Spare,
            _bin: Option<&mut Result<sprawl_advisor::recycle::Bin, String>>,
            stop: &AtomicBool,
            _progress: &mut dyn FnMut(u64),
            _batch: &mut sprawl_advisor::remedies::CompressionBatch,
        ) -> Outcome {
            let n = name(path);
            self.note(format!("run {n}"));
            self.plans.lock().unwrap().push((n.clone(), spare.plan_roots.as_ref().map(|r| {
                let mut names: Vec<String> = r.iter().map(|p| name(p)).collect();
                names.sort();
                names
            })));
            let command = match action { Action::Tool { command } => command.as_str(), _ => "" };
            self.execs.lock().unwrap().push(format!(
                "{n}: {action:?}, external {:?}, compression {:?}, keep {:?}",
                reviewed.map(clean::ReviewedExternal::description),
                compression.map(|c| c.matches(path, command)),
                spare.keep.iter().map(|k| name(k)).collect::<Vec<_>>(),
            ));
            self.shown.lock().unwrap().push((n.clone(), shown.cloned()));
            match n.as_str() {
                // a tool whose end couldn't be confirmed: it may still be running
                "unconfirmed" => Outcome { tool_unconfirmed: true, problems: vec!["the tool's end couldn't be confirmed".into()], ..Outcome::default() },
                // Stop pressed while this one ran
                "stopped" => {
                    stop.store(true, Ordering::Relaxed);
                    Outcome { freed: 7, stopped: true, ..Outcome::default() }
                }
                // left things, for every reason
                "kept" => Outcome { freed: 10, files: 1, kept_new: 1, kept_recent: 2, kept_chosen: 3, kept_protected: 4, ..Outcome::default() },
                _ => Outcome { freed: 100, files: 1, ..Outcome::default() },
            }
        }
    }

    fn row(path: &Path, fate: Fate) -> Item {
        Item { path: path.to_path_buf(), title: name(path), bytes: 1000, state: ItemState::Waiting, rule: None, recycle: false, privacy: false, command: None, prevention: None, learn: false, fate, measuring: false }
    }

    /// A run of folders `names` in `dir`, by hand: what `plan_run` would make of them, the
    /// one named "app" with its application to check, the one named "privacy" a privacy set,
    /// the one named "both" a privacy set with an application to check.
    fn planned(dir: &Path, names: &[&str]) -> PlannedRun {
        let mut work = Vec::new();
        let mut items = Vec::new();
        for n in names {
            let p = folder(dir, n);
            let gate = matches!(*n, "app" | "both").then(|| ("Editor".to_string(), vec!["editor.exe".to_string()]));
            let privacy = matches!(*n, "privacy" | "both");
            work.push((p.clone(), Action::Remove, gate, false, privacy, None, None, None));
            items.push(Item { privacy, ..row(&p, Fate::Gone) });
        }
        PlannedRun { work, items, roots: Vec::new(), scan_volumes: None }
    }

    /// Poll until the worker ends: the labels, in order.
    fn finish(run: &mut Running) -> Vec<(usize, String)> {
        let until = Instant::now() + Duration::from_secs(60);
        let mut labels = Vec::new();
        loop {
            let polled = run.poll();
            labels.extend(polled.labels);
            if polled.ended {
                return labels;
            }
            assert!(Instant::now() < until, "the worker never ended");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn problems(it: &Item) -> Vec<String> {
        match &it.state {
            ItemState::Done(o) => o.problems.clone(),
            _ => panic!("{} didn't finish", it.title),
        }
    }

    /// (b) An item refused just before it runs is skipped, said, and never reaches the
    /// executor; the batch goes on: its application open, privacy cleaners turned off since the
    /// review, a Keep list that can't be read, a Keep added since the review.
    #[test]
    fn a_refused_item_is_skipped_and_the_batch_goes_on() {
        let (dir, _cleanup) = fixture("skip");
        let fake = Fake::default();
        let kept_since = dir.join("kept");
        fake.keeps.lock().unwrap().extend([Ok(None), Err("the Keep list couldn't be read".to_string()), Ok(Some(kept_since.clone())), Ok(None)]);
        let mut run = Running::start_with(planned(&dir, &["first", "app", "privacy", "unread", "kept", "last"]), vec![], clean::Spare::default(), fake.clone());
        finish(&mut run);
        assert_eq!(fake.ran(), ["first", "last"]);
        let it = run.items();
        assert!(matches!(&it[0].state, ItemState::Done(o) if o.freed == 100 && succeeded(o)));
        assert_eq!(problems(&it[1]), [format!("{}: left alone, Editor is open", dir.join("app").display())]);
        assert_eq!(problems(&it[2]), ["Privacy cleaners are off or their setting couldn't be read."]);
        assert_eq!(problems(&it[3]), ["the Keep list couldn't be read"]);
        assert_eq!(problems(&it[4]), [format!("Not cleaned after review. {}.", sprawl_advisor::memory::keep_reason(&kept_since))]);
        assert!(matches!(&it[5].state, ItemState::Done(o) if o.freed == 100 && succeeded(o)));
        // the application, the setting and the Keep list are asked in the order of the checks
        assert_eq!(*fake.calls.lock().unwrap(), ["keeps", "run first", "open app", "privacy", "keeps", "keeps", "keeps", "run last"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tick_selects_only_its_case_exact_finding() {
        let base = Path::new(r"C:\fixture");
        let findings = ["Cache", "cache"].map(|name| finding(&base.join(name), Risk::Green, Remedy::Delete, Action::Remove));
        let mut cleanup = Cleanup::default();
        cleanup.toggle(key(&findings[1].path));
        let picked = cleanup.ticked_findings_in(&findings, |_| true);
        assert_eq!(picked.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn cleanup_rereads_skipped_folders_before_every_item() {
        let (dir, _cleanup) = fixture("live-exclusions");
        let fake = Fake::default();
        fake.skipped.lock().unwrap().extend([
            Ok(Vec::new()), Ok(vec![dir.join("second").join("private")]), Err("settings unavailable".into()),
        ]);
        let plan = planned(&dir, &["first", "second", "third"]);
        let mut run = Running::start_with(plan, vec![], clean::Spare::default(), fake.clone());
        finish(&mut run);
        assert_eq!(fake.ran(), ["first"]);
        assert!(problems(&run.items()[1])[0].contains("excluded folder"));
        assert!(problems(&run.items()[2])[0].contains("couldn't be read"));
    }

    #[test]
    fn cleanup_refuses_a_changed_scan_volume_at_confirmation() {
        use crate::drives::{drive_root, VolumeStamp};
        let (dir, _cleanup) = fixture("cleanup-volume");
        let mut plan = planned(&dir, &["first", "second"]);
        let reviewed = VolumeStamp { root: drive_root(&dir).unwrap(), identity: Some((100, "reviewed".into())), network: None };
        let replacement = VolumeStamp { identity: Some((200, "replacement".into())), ..reviewed.clone() };
        assert!(plan.bind_scan_volumes(std::slice::from_ref(&reviewed), |_| Some(replacement.clone())).unwrap_err().contains("has changed"));
    }

    #[test]
    fn cleanup_refuses_a_changed_scan_volume_at_worker_start() {
        use crate::drives::{drive_root, VolumeStamp};
        let (dir, _cleanup) = fixture("cleanup-worker-volume");
        let mut plan = planned(&dir, &["first", "second"]);
        let reviewed = VolumeStamp { root: drive_root(&dir).unwrap(), identity: Some((100, "reviewed".into())), network: None };
        let replacement = VolumeStamp { identity: Some((200, "replacement".into())), ..reviewed.clone() };
        plan.bind_scan_volumes(std::slice::from_ref(&reviewed), |_| Some(reviewed.clone())).unwrap();
        let fake = Fake { stamp: Some(replacement), ..Fake::default() };
        let mut run = Running::start_with(plan, vec![], clean::Spare::default(), fake.clone());
        finish(&mut run);
        assert!(fake.ran().is_empty());
        assert!(fake.calls.lock().unwrap().is_empty(), "the worker must refuse before preparing its first item");
        assert!(run.items().iter().all(|item| problems(item)[0].contains("has changed")));
    }

    /// A privacy part's work carries what its review showed of it to the worker, which hands it
    /// to the executor; a privacy part the review didn't hold is bound to nothing it can run
    /// ("missing"); the rest run unbound, as an unbound run (1.0.16's) runs every part.
    #[test]
    fn what_a_review_showed_of_a_privacy_part_travels_with_its_work() {
        let (dir, _cleanup) = fixture("shown");
        let fake = Fake { privacy_on: true, ..Fake::default() };
        let mut plan = planned(&dir, &["first", "privacy", "both"]);
        assert!(plan.shown().iter().all(Option::is_none), "unbound, as 1.0.16's");
        let files = clean::Shown::Files(vec![dir.join("privacy").join("Cookies")]);
        plan.bind_privacy(&[(key(&dir.join("privacy")), files.clone())].into_iter().collect());
        assert_eq!(plan.shown(), [None, Some(&files), Some(&clean::Shown::Missing)]);
        let mut run = Running::start_with(plan, vec![], clean::Spare::default(), fake.clone());
        finish(&mut run);
        assert_eq!(*fake.shown.lock().unwrap(), [("first".to_string(), None), ("privacy".to_string(), Some(files))], "both: its application open, never run");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A work item that edits, deletes a set or removes registry values is bound by what it does,
    /// whatever its privacy flag says; the port's start refuses a run with a privacy part bound
    /// to nothing, and nothing runs.
    #[test]
    fn a_privacy_action_is_bound_by_what_it_does_and_never_starts_unbound() {
        let (dir, _cleanup) = fixture("unbound");
        let p = folder(&dir, "reg");
        let mk = || PlannedRun { work: vec![(p.clone(), Action::Reg { part: "registry.explorer/runmru".into() }, None, false, false, None, None, None)], items: vec![row(&p, Fate::Gone)], roots: Vec::new(), scan_volumes: None };
        // bound by its action, flag or not
        let mut plan = mk();
        plan.bind_privacy(&Default::default());
        assert_eq!(plan.shown(), [Some(&clean::Shown::Missing)]);
        assert!(plan.unbound().is_none());
        // never bound: the port's start refuses it, nothing runs
        let fake = Fake::default();
        match Running::start_bound_with(mk(), vec![], clean::Spare::default(), fake.clone()) {
            Err(at) => assert_eq!(at, p),
            Ok(_) => panic!("an unbound registry part started"),
        }
        std::thread::sleep(Duration::from_millis(50));
        assert!(fake.ran().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// (b) A tool whose end couldn't be confirmed may still be running: it isn't measured as
    /// finished, and nothing after it starts. The batch is broken, not the item skipped.
    #[test]
    fn an_unconfirmed_tool_end_breaks_the_batch() {
        let (dir, _cleanup) = fixture("unconfirmed");
        let fake = Fake::default();
        let mut run = Running::start_with(planned(&dir, &["first", "unconfirmed", "after"]), vec![], clean::Spare::default(), fake.clone());
        let labels = finish(&mut run);
        assert_eq!(fake.ran(), ["first", "unconfirmed"]);
        let it = run.items();
        assert!(matches!(&it[1].state, ItemState::Done(o) if o.tool_unconfirmed));
        assert!(matches!(it[2].state, ItemState::Waiting), "nothing after it starts");
        // the first was read again for the tree; the unconfirmed one wasn't
        assert_eq!(labels, [(0, "Measuring what's left...".to_string())]);
        assert!(!it[1].measuring);
        assert_eq!(run.into_rescans().iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(), [dir.join("first")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// (b) Stop: the item in hand finishes and is counted; nothing after it starts, and the
    /// record says so.
    #[test]
    fn stop_ends_the_batch_after_the_item_in_hand() {
        let (dir, _cleanup) = fixture("stop");
        let fake = Fake::default();
        let mut run = Running::start_with(planned(&dir, &["first", "stopped", "after"]), vec![], clean::Spare::default(), fake.clone());
        finish(&mut run);
        assert_eq!(fake.ran(), ["first", "stopped"]);
        assert!(matches!(&run.items()[1].state, ItemState::Done(o) if o.stopped && o.freed == 7));
        assert!(matches!(run.items()[2].state, ItemState::Waiting));
        // the item in hand is counted with the ones before it: 100 and 7
        let freed = run.tally_with(&mut HashSet::new(), &mut sprawl_advisor::memory::Memory::default(), |_, _, _| (String::new(), Err("not saved in a test".into()))).freed;
        assert_eq!(freed, 107);
        let mut recorded = None;
        let done = run.tally_with(&mut HashSet::new(), &mut sprawl_advisor::memory::Memory::default(), |items, _, stopped| {
            recorded = Some((items.iter().filter(|it| matches!(it.state, ItemState::Waiting)).count(), stopped));
            (String::new(), Err("not saved in a test".into()))
        });
        assert_eq!(recorded, Some((1, true)));
        assert!(done.stopped);
        // the waiting one stays ticked, the ones that started don't
        let mut c = Cleanup::default();
        c.tick_more(["first", "stopped", "after"].map(|n| key(&dir.join(n))));
        c.untick_started(run.items());
        assert_eq!(c.ticked().iter().collect::<Vec<_>>(), [&key(&dir.join("after"))]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// PR 23 review: what Clear left because it was newer than its age limit is told apart from
    /// what was new since the scan, on the result card and in the saved record, and every reason
    /// a run left something is carried by the run's own tally into both.
    #[test]
    fn what_clear_left_by_its_age_limit_is_not_called_new_since_the_scan() {
        let d = Done { kept_recent: 3, ..Done::default() };
        assert_eq!(d.left_alone().as_deref(), Some("3 newer than the age limit"));
        let (dir, _cleanup) = fixture("kept");
        let mut run = Running::start_with(planned(&dir, &["kept"]), vec![], clean::Spare::default(), Fake::default());
        finish(&mut run);
        let mut text = String::new();
        let done = run.tally_with(&mut HashSet::new(), &mut sprawl_advisor::memory::Memory::default(), |items, held, stopped| {
            text = log_text(items, held, stopped, std::time::SystemTime::now());
            (String::new(), Err("not saved in a test".into()))
        });
        assert_eq!((done.kept_new, done.kept_recent, done.kept_chosen, done.kept_protected), (1, 2, 3, 4));
        assert_eq!(done.left_alone().as_deref(), Some("1 new since the scan, 2 newer than the age limit, 3 you chose to keep, 4 protected (mail stores, disk images and the like)"));
        for line in ["left 1 items new since the scan", "left 2 items newer than the age limit", "left 3 items you chose to keep", "left 4 items protected (mail stores, disk images and the like)"] {
            assert!(text.contains(&format!("\t  {line}\r\n")), "the saved record: {line}\n{text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// (b) What an execution is handed: a tool action with its receipt, a compression with
    /// its own, a plain removal with neither, and the Keep list as it was read just before.
    #[test]
    fn the_executor_is_handed_what_was_planned() {
        let (dir, _cleanup) = fixture("handed");
        let fake = Fake::default();
        let kept_since = dir.join("kept-since");
        fake.keeps.lock().unwrap().extend([Ok(None), Ok(Some(kept_since)), Ok(None)]);
        let command = "npm cache clean --force";
        let tool = finding(&folder(&dir, "tool"), Risk::Green, Remedy::Command, Action::Tool { command: command.into() });
        let (packed, packed_cmd) = compress_finding(&folder(&dir, "packed"));
        let receipt = clean::ReviewedExternal::for_test(&tool);
        let described = receipt.description();
        let compression = sprawl_advisor::remedies::ReviewedCompression::for_test(&packed.path, &packed_cmd);
        let plain = folder(&dir, "plain");
        let work = vec![
            (tool.path.clone(), Action::Tool { command: command.into() }, None, false, false, Some(receipt), None, None),
            (packed.path.clone(), Action::Tool { command: packed_cmd.clone() }, None, false, false, None, Some(compression), None),
            (plain.clone(), Action::Remove, None, false, false, None, None, None),
        ];
        let items = vec![row(&tool.path, Fate::Tool), row(&packed.path, Fate::Compress), row(&plain, Fate::Gone)];
        let mut run = Running::start_with(PlannedRun { work, items, roots: Vec::new(), scan_volumes: None }, vec![], clean::Spare::default(), fake.clone());
        finish(&mut run);
        assert_eq!(*fake.execs.lock().unwrap(), [
            format!("tool: Tool {{ command: {command:?} }}, external Some({described:?}), compression None, keep []"),
            format!("packed: Tool {{ command: {packed_cmd:?} }}, external None, compression Some(true), keep [\"kept-since\"]"),
            "plain: Remove, external None, compression None, keep [\"kept-since\"]".to_string(),
        ]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// (b) An item that is both a privacy set and has an application to check: the privacy
    /// setting is asked first, and with it off the application is never asked about; with it
    /// on, the application is the refusal.
    #[test]
    fn the_privacy_refusal_comes_before_the_applications() {
        let (dir, _cleanup) = fixture("order");
        let fake = Fake::default();
        let mut run = Running::start_with(planned(&dir, &["both"]), vec![], clean::Spare::default(), fake.clone());
        finish(&mut run);
        assert_eq!(problems(&run.items()[0]), ["Privacy cleaners are off or their setting couldn't be read."]);
        assert_eq!(*fake.calls.lock().unwrap(), ["privacy"]);
        let fake = Fake { privacy_on: true, ..Fake::default() };
        let mut run = Running::start_with(planned(&dir, &["both"]), vec![], clean::Spare::default(), fake.clone());
        finish(&mut run);
        assert_eq!(problems(&run.items()[0]), [format!("{}: left alone, Editor is open", dir.join("both").display())]);
        assert_eq!(*fake.calls.lock().unwrap(), ["privacy", "open both"]);
        assert!(fake.ran().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// (b) Stop's wait starts at the first press and a second press keeps it, and no word of
    /// finishing is said before the wait is over.
    #[test]
    fn the_stop_wait_starts_at_the_first_press() {
        let (mut run, tx) = by_hand(vec![row(Path::new(r"C:\Fixture\a"), Fate::Gone)], vec![]);
        assert!(run.stop_at.is_none());
        tx.send(Msg::Start(0)).unwrap();
        run.request_stop();
        let first = run.stop_at.expect("the first press is noted");
        assert!(run.stop.load(Ordering::Relaxed));
        std::thread::sleep(Duration::from_millis(20));
        run.request_stop();
        assert_eq!(run.stop_at, Some(first), "a second press keeps the first's time");
        assert!(run.poll().labels.is_empty(), "nothing is said before the wait is over");
    }

    /// (c) A privacy set held back stays ticked for "Check again", and says why; one that went
    /// is unticked.
    #[test]
    fn a_privacy_set_held_back_stays_ticked() {
        let dir = PathBuf::from(r"C:\Fixture");
        let (held, went) = (dir.join("held"), dir.join("went"));
        let items = vec![Item { privacy: true, ..row(&held, Fate::Gone) }, Item { privacy: true, ..row(&went, Fate::Gone) }];
        let (mut run, tx) = by_hand(items, vec![]);
        let refused = Outcome { problems: vec!["Privacy cleaners are off or their setting couldn't be read.".into()], ..Outcome::default() };
        for m in [Msg::Start(0), Msg::Finished(0, refused, None), Msg::Start(1), Msg::Finished(1, Outcome { files: 2, ..Outcome::default() }, None), Msg::End] {
            tx.send(m).unwrap();
        }
        assert!(run.poll().ended);
        let mut ticked: HashSet<String> = [key(&held), key(&went)].into();
        let done = run.tally_with(&mut ticked, &mut sprawl_advisor::memory::Memory::default(), |_, _, _| (String::new(), Err("not saved in a test".into())));
        assert_eq!(ticked, [key(&held)].into());
        assert_eq!(done.privacy_items, 1);
        assert_eq!(done.problems, ["held: Privacy cleaners are off or their setting couldn't be read."]);
    }

    /// Round 5 #9: a registry part whose record of what went failed is not offered Put back on
    /// the result (the restore would refuse it anyway); one whose record was written is.
    #[test]
    fn put_back_is_not_offered_for_a_part_whose_record_failed() {
        use sprawl_advisor::regclean::{BackupRecord, Done as RegDone};
        let dir = PathBuf::from(r"C:\Fixture");
        let rule = Some("registry.explorer/runmru".to_string());
        let items = vec![Item { privacy: true, rule: rule.clone(), ..row(&dir.join("failed"), Fate::Gone) }, Item { privacy: true, rule, ..row(&dir.join("noted"), Fate::Gone) }];
        let (mut run, tx) = by_hand(items, vec![]);
        let reg = |name: &str, record: BackupRecord| RegDone { part: "registry.explorer/runmru".into(), title: "Run box history".into(), removed: 2, backup: dir.join(name), record };
        let failed = Outcome { registry: Some(reg("failed.json", BackupRecord::Pending)), problems: vec!["which values went couldn't be noted with the backup (full), so Put back won't use it".into()], ..Outcome::default() };
        let noted = Outcome { registry: Some(reg("noted.json", BackupRecord::Removed(vec![0, 1]))), ..Outcome::default() };
        for m in [Msg::Start(0), Msg::Finished(0, failed, None), Msg::Start(1), Msg::Finished(1, noted, None), Msg::End] {
            tx.send(m).unwrap();
        }
        assert!(run.poll().ended);
        let done = run.tally_with(&mut HashSet::new(), &mut sprawl_advisor::memory::Memory::default(), |_, _, _| (String::new(), Err("not saved in a test".into())));
        assert_eq!(done.registry.iter().map(|r| r.backup.clone()).collect::<Vec<_>>(), [dir.join("noted.json")]);
    }

    /// A run made by hand, fed through its channel by the test.
    fn by_hand(items: Vec<Item>, held: Vec<String>) -> (Running, Sender<Msg>) {
        let (tx, rx) = channel();
        (Running { items, rx, stop: Arc::new(AtomicBool::new(false)), rescans: Vec::new(), held, stop_at: None, told_wait: false }, tx)
    }

    /// (c) The worker's messages, as the screen and the record take them: each row's label in
    /// the order the messages came, the wait after Stop said once, the final states, the one
    /// left waiting; what was freed apart from what went to the bin, and the compress recorded.
    #[test]
    fn the_screen_and_the_record_follow_the_worker() {
        let dir = PathBuf::from(r"C:\Fixture");
        let command = format!("{}xpress8k 'C:\\Fixture\\packed\\*'", sprawl_advisor::remedies::COMPRESS);
        let items = vec![
            row(&dir.join("gone"), Fate::Gone),
            Item { recycle: true, ..row(&dir.join("bin"), Fate::Bin) },
            Item { command: Some(command), ..row(&dir.join("packed"), Fate::Compress) },
            row(&dir.join("waiting"), Fate::Gone),
            Item { privacy: true, rule: Some("privacy.chrome/cookies".into()), ..row(&dir.join("cookies"), Fate::Gone) },
        ];
        let (mut run, tx) = by_hand(items, vec!["held: not cleaned, it changed".into()]);
        let size = crate::format::size;
        for m in [
            Msg::Start(0), Msg::Progress(0, 300), Msg::Measuring(0), Msg::Finished(0, Outcome { freed: 600, files: 2, ..Outcome::default() }, Some(None)),
            Msg::Start(1), Msg::Progress(1, 500), Msg::Measuring(1), Msg::Finished(1, Outcome { recycled: 500, recycled_files: 1, ..Outcome::default() }, None),
            Msg::Start(4), Msg::Finished(4, Outcome { files: 2, ..Outcome::default() }, None),
            Msg::Start(2), Msg::Progress(2, 250),
        ] {
            tx.send(m).unwrap();
        }
        let polled = run.poll();
        assert!(polled.redraw && !polled.ended);
        assert_eq!(polled.labels, [
            (0, format!("Removing... {}", size(300))),
            (0, "Measuring what's left...".to_string()),
            (1, format!("To the Recycle Bin... {}", size(500))),
            (1, "Measuring what's left...".to_string()),
            (2, format!("Compressing... 25%, {} of {}", size(250), size(1000))),
        ]);
        // Stop pressed long enough ago: the item in hand says it is finishing, once
        run.request_stop();
        run.stop_at = Instant::now().checked_sub(STOP_WAIT + Duration::from_secs(1));
        assert_eq!(run.poll().labels, [(2, "Finishing this item: Windows can't stop it part way. Nothing after it starts.".to_string())]);
        assert!(run.poll().labels.is_empty());
        let compressed = sprawl_core::wof::Done { compressed: 3, already: 1, before: 1000, after: 600, ..sprawl_core::wof::Done::default() };
        for m in [Msg::Measuring(2), Msg::Finished(2, Outcome { freed: 400, compress: Some(compressed), ..Outcome::default() }, None), Msg::End] {
            tx.send(m).unwrap();
        }
        let polled = run.poll();
        assert!(polled.ended && polled.redraw);
        assert_eq!(polled.labels, [(2, "Measuring what's left...".to_string())]);
        assert!(run.items().iter().enumerate().all(|(i, it)| matches!(it.state, ItemState::Waiting) == (i == 3)), "only the one never started waits");
        assert_eq!(run.rescans.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(), [dir.join("gone")]);
        let mut privacy_ticked: HashSet<String> = [key(&dir.join("cookies"))].into();
        let mut memory = sprawl_advisor::memory::Memory::default();
        let done = run.tally_with(&mut privacy_ticked, &mut memory, |items, held, stopped| {
            assert_eq!((items.len(), held, stopped), (5, &["held: not cleaned, it changed".to_string()][..], true));
            ("the record".into(), Err("not saved in a test".into()))
        });
        assert_eq!((done.summary.as_str(), done.stopped), ("the record", true));
        assert_eq!(done.problems, ["held: not cleaned, it changed"]);
        // freed: deleted and compressed; the bin's apart (freed when it is emptied); privacy apart
        assert_eq!((done.freed, done.items, done.deleted_items, done.compressed_items), (1000, 2, 1, 1));
        assert_eq!((done.recycled, done.recycled_items), (500, 1));
        assert_eq!((done.privacy_items, privacy_ticked.len()), (1, 0), "a privacy set that went is unticked");
        assert_eq!((done.compressed_files, done.already_compressed), (3, 1));
        // remembered as done: most of it went (to the bin too); not a compress, nor what never started
        let decided: Vec<&Path> = memory.decisions.iter().filter(|d| d.verdict == sprawl_advisor::memory::Verdict::Done).map(|d| d.path.as_path()).collect();
        assert_eq!(decided, [dir.join("gone").as_path(), dir.join("bin").as_path()]);
        // the compress, for Compressed and Uncompress
        assert_eq!(memory.compressed.len(), 1);
        let r = &memory.compressed[0];
        assert_eq!((r.path.as_str(), r.alg.as_str(), r.saved, r.size, r.partial), (r"C:\Fixture\packed", "xpress8k", 400, 1000, false));
    }

    /// Astra on PR 27, round 4 #1: every item of a run is judged in the whole plan, whatever
    /// order they run in: each is handed the plan's items, its own work and what the review had
    /// ticked ([`clean::Spare::plan_roots`]).
    #[test]
    fn each_item_is_judged_in_the_whole_plan() {
        let (dir, _cleanup) = fixture("plan-roots");
        let fake = Fake::default();
        let mut plan = planned(&dir, &["first", "after"]);
        plan.roots = vec![dir.join("ticked")];
        let mut run = Running::start_with(plan, vec![], clean::Spare::default(), fake.clone());
        finish(&mut run);
        let all = Some(vec!["after".to_string(), "first".into(), "ticked".into()]);
        assert_eq!(*fake.plans.lock().unwrap(), [("first".to_string(), all.clone()), ("after".to_string(), all)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Astra on PR 27, round 4 #1: what the review counts for an item is counted in the plan
    /// the ticks make, as the run judges it. Two ticked items side by side that the scan has no
    /// id for (as on FAT) count nothing; unticking one makes the other's count stale (shown "up
    /// to" again, and counted again), and counted again it is what it frees alone.
    #[test]
    fn the_review_counts_each_item_in_the_plan_the_ticks_make() {
        let (dir, _cleanup) = fixture("plan-measure");
        let (a, b) = (folder(&dir, "a"), folder(&dir, "b"));
        let fa = finding(&a, Risk::Green, Remedy::Delete, Action::Match { pattern: "*.bin".into() });
        let fb = finding(&b, Risk::Green, Remedy::Delete, Action::Match { pattern: "*.bin".into() });
        assert!(fa.estimate() && fb.estimate());
        std::thread::sleep(Duration::from_millis(50));
        let since = std::time::SystemTime::now();
        std::thread::sleep(Duration::from_millis(50));
        let seen: clean::Seen = Arc::new(|_: &Path| clean::SeenAt::Unknown);
        let spare = clean::Spare { since: Some(since), seen: Some(seen), ..Default::default() };
        let measure = |c: &mut Cleanup, findings: Vec<Finding>| {
            c.measure_to(findings, spare.clone(), false);
            let until = Instant::now() + Duration::from_secs(60);
            while !matches!(c.poll_measured(), Some((_, true)) | None) {
                assert!(Instant::now() < until, "the count never ended");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let mut c = Cleanup::default();
        c.toggle(key(&a));
        c.toggle(key(&b));
        measure(&mut c, vec![fa.clone(), fb.clone()]);
        assert_eq!((c.review_size(&fa, false), c.review_size(&fb, false)), ((0, false), (0, false)), "side by side, neither goes");
        c.toggle(key(&b));
        assert!(!c.measured_now(&fa, false));
        assert_eq!(c.review_size(&fa, false), (1000, true), "counted beside b: shown \"up to\" now");
        measure(&mut c, vec![fa.clone()]);
        assert_eq!(c.review_size(&fa, false), (1000, false), "alone, its file goes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Astra on PR 27, round 5 #3: whole deletes side by side that the scan has no id for (as
    /// on FAT) are shown "up to" until counted, and counted they are what the run takes:
    /// nothing. Every count is made through the plan and kept with it and with where the item
    /// goes; a count made for another destination isn't shown as counted.
    #[test]
    fn whole_deletes_side_by_side_count_what_the_run_takes() {
        let (dir, _cleanup) = fixture("plan-whole");
        let mk = |n: &str| {
            let p = dir.join(n);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("data.bin"), b"12345").unwrap();
            let mut f = finding(&p, Risk::Green, Remedy::Delete, Action::Remove);
            f.bytes = 5;
            (p, f)
        };
        let ((a, fa), (b, fb)) = (mk("a"), mk("b"));
        assert!(!fa.estimate());
        // one of the user's own, alone in its folder, its file with another name outside it:
        // deleted for good it frees nothing, sent to the bin its bytes go there
        let solo = dir.join("solo").join("c");
        std::fs::create_dir_all(&solo).unwrap();
        std::fs::write(solo.join("data.bin"), b"12345").unwrap();
        std::fs::hard_link(solo.join("data.bin"), dir.join("other-name.bin")).unwrap();
        let mut own = finding(&solo, Risk::Orange, Remedy::Delete, Action::Remove);
        own.bytes = 5;
        std::thread::sleep(Duration::from_millis(50));
        let since = std::time::SystemTime::now();
        std::thread::sleep(Duration::from_millis(50));
        let seen: clean::Seen = Arc::new(|_: &Path| clean::SeenAt::Unknown);
        let spare = clean::Spare { since: Some(since), seen: Some(seen), ..Default::default() };
        let mut c = Cleanup::default();
        c.toggle(key(&a));
        assert_eq!(c.review_size(&fa, false), (5, true), "alone in the plan, with no scan that knows it: \"up to\"");
        c.toggle(key(&b));
        assert_eq!((c.review_size(&fa, false), c.review_size(&fb, false)), ((5, true), (5, true)), "side by side: \"up to\" until counted");
        c.measure_to(vec![fa.clone(), fb.clone()], spare.clone(), false);
        let until = Instant::now() + Duration::from_secs(60);
        while !matches!(c.poll_measured(), Some((_, true)) | None) {
            assert!(Instant::now() < until, "the count never ended");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!((c.review_size(&fa, false), c.review_size(&fb, false)), ((0, false), (0, false)));
        // Preview (the Cleaners tab's, the AI's count) is made the same way and says the same
        let plan = c.selection(false);
        for f in [&fa, &fb] {
            let (p, counted) = plan.job(f).unwrap().preview(&spare, 5).unwrap();
            assert_eq!((p.files, p.bytes, counted.bytes), (0, 0, 0), "{}", f.path.display());
        }
        // ...and the run, judged in the same plan, takes nothing
        let in_plan = clean::Spare { plan_roots: Some(Arc::new(vec![a.clone(), b.clone()])), ..spare.clone() };
        for p in [&a, &b] {
            let o = clean::run_with(p, &Action::Remove, &in_plan, None, &AtomicBool::new(false), &mut |_| {});
            assert_eq!((o.files, o.freed), (0, 0), "{:?}", o.problems);
            assert!(p.join("data.bin").exists());
        }
        // counted where the run sends it, and kept with that: a count made for deleting isn't
        // one for the bin
        let (_, to_bin) = c.selection(true).job(&own).unwrap().preview(&spare, 0).unwrap();
        let (_, gone) = c.selection(false).job(&own).unwrap().preview(&spare, 0).unwrap();
        assert_eq!((to_bin.bytes, gone.bytes), (5, 0));
        c.note_counted(key(&solo), gone);
        assert_eq!(c.counted(&own, false), Some(0));
        assert_eq!(c.counted(&own, true), None, "to the bin now: not counted so");
        assert_eq!(c.review_size(&own, true), (5, true), "\"up to\", not the count for deleting");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Astra on PR 27, round 5 #5: a folder made a delete of its whole path on a second click
    /// covers what is ticked inside it: that is inside another item from then on, its tick
    /// goes, and Preview counts each file once, as the run takes it once.
    #[test]
    fn a_promoted_folder_covers_what_is_ticked_inside_it() {
        let (dir, _cleanup) = fixture("promote");
        let parent = folder(&dir, "parent");
        let child = folder(&parent, "cache");
        let mut info = finding(&parent, Risk::Green, Remedy::Info, Action::Remove);
        (info.action, info.command) = (None, None);
        let cache = finding(&child, Risk::Green, Remedy::Delete, Action::Remove);
        let mut findings = vec![info.clone(), cache];
        let mut counted = vec![true, true];
        let mut c = Cleanup::default();
        c.toggle(key(&child));
        findings[0] = forced_delete(&info);
        c.tick_promoted(0, &findings, &mut counted);
        assert_eq!(counted, [true, false], "the cache is inside the folder now");
        assert!(!c.ticked().contains(&key(&child)) && c.ticked().contains(&key(&parent)), "its tick went: it isn't in the plan");
        let picked = c.ticked_findings(&findings, &counted);
        assert_eq!(picked.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0]);
        let plan = c.selection(true);
        let counts: Vec<(u64, u64)> = picked.iter().map(|(_, f)| plan.job(f).unwrap().preview(&clean::Spare::default(), 0).map(|(p, _)| (p.files, p.bytes)).unwrap()).collect();
        assert_eq!(counts, [(2, 2000)], "each file once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Astra on PR 27, round 5 #6: a count asked for while another is going isn't lost: one
    /// more is owed, and due once that one ends, of the selection as it is then.
    #[test]
    fn a_recount_asked_for_mid_count_is_made_after_it() {
        let (dir, _cleanup) = fixture("recount");
        let a = folder(&dir, "a");
        let fa = finding(&a, Risk::Green, Remedy::Delete, Action::Match { pattern: "*.bin".into() });
        let mut c = Cleanup::default();
        c.toggle(key(&a));
        c.measure_to(vec![fa.clone()], clean::Spare::default(), false);
        assert!(c.is_measuring());
        // the review asks while it goes (the WinUI app's `cleanup_measure`)
        c.owe_recount();
        assert!(!c.recount_due(), "not while a count is going");
        let until = Instant::now() + Duration::from_secs(60);
        while !matches!(c.poll_measured(), Some((_, true)) | None) {
            assert!(Instant::now() < until, "the count never ended");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(c.recount_due(), "due once it ended");
        assert!(!c.recount_due(), "and only once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Astra on PR 27, round 6 #3: which rows another covers is made again whenever findings
    /// change: a copy Find duplicates adds inside a promoted folder is covered, not tickable;
    /// promoting a folder takes ticks only from rows under it.
    #[test]
    fn coverage_follows_the_findings() {
        let (dir, _cleanup) = fixture("coverage");
        let parent = folder(&dir, "parent");
        let mut info = finding(&parent, Risk::Green, Remedy::Info, Action::Remove);
        (info.action, info.command) = (None, None);
        // a row inside a Delete nobody ticked, ticked all the same
        let other = folder(&dir, "other");
        let inner = folder(&other, "inner");
        let mut findings = vec![info.clone(), finding(&other, Risk::Green, Remedy::Delete, Action::Remove), finding(&inner, Risk::Green, Remedy::Delete, Action::Remove)];
        let mut counted = crate::advisor_logic::counted_of(&findings);
        assert_eq!(counted, [true, true, false]);
        let mut c = Cleanup::default();
        c.toggle(key(&inner));
        findings[0] = forced_delete(&info);
        c.tick_promoted(0, &findings, &mut counted);
        assert!(c.ticked().contains(&key(&inner)), "a row not under the promoted folder keeps its tick");
        // Find duplicates adds a copy inside the promoted folder
        let copy = parent.join("copy.bin");
        std::fs::write(&copy, b"x").unwrap();
        findings.push(finding(&copy, Risk::Orange, Remedy::Delete, Action::Remove));
        counted.push(true);
        c.toggle(key(&copy));
        c.findings_changed(&findings, &mut counted);
        assert!(!counted[3], "covered by the promoted folder");
        assert_eq!(untickable(&findings[3], counted[3]), Some("Inside another item"));
        assert!(!c.ticked().contains(&key(&copy)), "and its tick went");
        assert!(c.ticked().contains(&key(&inner)), "the other still ticked");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Astra on PR 27, round 6 #2: every figure comes from the reviewed selection, and is
    /// exact only when counted in it as it is now; otherwise it is "up to".
    #[test]
    fn every_figure_is_exact_only_when_counted_in_the_selection_now() {
        let (dir, _cleanup) = fixture("selection");
        let count_with = |c: &mut Cleanup, f: &Finding, bin_on: bool, keep: Vec<PathBuf>| {
            c.measure_to(vec![f.clone()], clean::Spare { keep, ..Default::default() }, bin_on);
            let until = Instant::now() + Duration::from_secs(60);
            while !matches!(c.poll_measured(), Some((_, true)) | None) {
                assert!(Instant::now() < until, "the count never ended");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let count = |c: &mut Cleanup, f: &Finding, bin_on: bool| {
            c.measure_to(vec![f.clone()], clean::Spare::default(), bin_on);
            let until = Instant::now() + Duration::from_secs(60);
            while !matches!(c.poll_measured(), Some((_, true)) | None) {
                assert!(Instant::now() < until, "the count never ended");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let five = |n: &str| {
            let p = dir.join(n);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("data.bin"), b"12345").unwrap();
            let mut f = finding(&p, Risk::Green, Remedy::Delete, Action::Remove);
            f.bytes = 5;
            (p, f)
        };
        // a lone whole delete: exact where the scan knows it for sure (an id, on NTFS), "up to"
        // where it doesn't, until counted; and the group's heading says so
        let (a, fa) = five("a");
        let mut tree = sprawl_core::scan(&dir, |_| {}).unwrap();
        let known = Arc::new(tree.clone());
        let mut c = Cleanup::default();
        c.bind(Some(SelectionContext::new(&known, vec![fa.clone()], vec![], vec![])));
        c.toggle(key(&a));
        assert_eq!(c.review_size(&fa, false), (5, true), "an id proves which folder, not what in it goes: \"up to\" until counted");
        count(&mut c, &fa, false);
        assert_eq!(c.review_size(&fa, false), (5, false), "counted");
        // a Keep added after the count: it leaves more than counted
        c.set_keeps(&[a.join("data.bin")]);
        assert_eq!(c.review_size(&fa, false), (5, true), "a Keep since the count: \"up to\"");
        count_with(&mut c, &fa, false, vec![a.join("data.bin")]);
        assert_eq!(c.review_size(&fa, false), (0, false), "counted with it: the kept file stays");
        let n = sprawl_advisor::find_path(&tree, &a).unwrap();
        tree.nodes[n].id = 0;
        let unknown = Arc::new(tree);
        let mut c = Cleanup::default();
        c.bind(Some(SelectionContext::new(&unknown, vec![fa.clone()], vec![], vec![])));
        c.toggle(key(&a));
        assert_eq!(c.review_size(&fa, false), (5, true), "no id: \"up to\"");
        let size = |b: u64| format!("{b} B");
        assert!(c.review_group_heading(Fate::Gone, &[(0, fa.clone())], false, &size).contains("up to 5 B"));
        count(&mut c, &fa, false);
        assert_eq!(c.review_size(&fa, false), (5, false), "counted: what the run frees");
        // a count made before a setting changed (a late AI count, a Preview card): not exact
        let (m, mut fm) = five("m");
        fm.set_action(Action::Match { pattern: "*.bin".into() }, false);
        c.toggle(key(&m));
        let (_, old) = c.selection(false).job(&fm).unwrap().preview(&clean::Spare::default(), 0).unwrap();
        fm.set_action(Action::Match { pattern: "*.tmp".into() }, false);
        c.note_counted(key(&m), old.clone());
        assert_eq!(c.review_size(&fm, false), (5, true), "another action: \"up to\"");
        fm.set_action(Action::Match { pattern: "*.bin".into() }, false);
        assert_eq!(c.review_size(&fm, false), (5, false));
        c.clear_counts();
        c.note_counted(key(&m), old);
        assert_eq!(c.review_size(&fm, false), (5, true), "counted before the report changed: \"up to\"");
        // ...or with the Recycle Bin setting otherwise (the Preview card's numbers too)
        let mut own = fm.clone();
        own.risk = Risk::Orange;
        let (_, gone) = c.selection(false).job(&own).unwrap().preview(&clean::Spare::default(), 0).unwrap();
        assert!(gone.is_of(&c.selection(false), &own) && !gone.is_of(&c.selection(true), &own));
        // to the Recycle Bin: exact only when what goes there fits the room it has
        let (b1, mut f1) = five("bin1");
        let (b2, mut f2) = five("bin2");
        f1.risk = Risk::Orange;
        f2.risk = Risk::Orange;
        let mut c = Cleanup::default();
        c.toggle(key(&b1));
        c.toggle(key(&b2));
        TEST_ROOMS.lock().unwrap().push((dir.clone(), 10));
        c.read_plan_rooms(&[f1.clone(), f2.clone()], true);
        count(&mut c, &f1, true);
        count(&mut c, &f2, true);
        assert_eq!((c.review_size(&f1, true), c.review_size(&f2, true)), ((5, false), (5, false)), "10 bytes fit 10");
        // the room read again for the plan, smaller now: the counts made with the old room
        // aren't exact, without counting again
        TEST_ROOMS.lock().unwrap().iter_mut().filter(|r| r.0 == dir).for_each(|r| r.1 = 7);
        c.read_plan_rooms(&[f1.clone(), f2.clone()], true);
        assert_eq!((c.review_size(&f1, true), c.review_size(&f2, true)), ((5, true), (5, true)), "the room changed");
        TEST_ROOMS.lock().unwrap().iter_mut().filter(|r| r.0 == dir).for_each(|r| r.1 = 9);
        count(&mut c, &f1, true);
        count(&mut c, &f2, true);
        TEST_ROOMS.lock().unwrap().retain(|r| r.0 != dir);
        assert_eq!((c.review_size(&f1, true), c.review_size(&f2, true)), ((5, true), (5, true)), "10 bytes don't fit 9");
        // a privacy set's files in two folders: the plan beside each of them counts
        let set_files = vec![dir.join("p1").join("History"), dir.join("p2").join("Visited Links")];
        let mut set = finding(&set_files[0], Risk::Amber, Remedy::Delete, Action::Remove);
        set.source = Source::Rule("privacy.chrome/history".into());
        set.set_action(Action::Set { part: "privacy.chrome/history".into(), files: set_files.clone() }, false);
        let beside = dir.join("p2").join("Cache");
        let mut c = Cleanup::default();
        c.toggle(key(&beside));
        let with = c.selection(false).stamp(&set);
        c.toggle(key(&beside));
        assert_ne!(with, c.selection(false).stamp(&set), "an item beside its second file bears on it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Count `fs` in `c`'s selection as it is now, and wait for the counts.
    fn count_all(c: &mut Cleanup, fs: &[Finding], bin_on: bool, keep: Vec<PathBuf>) {
        c.measure_to(fs.to_vec(), clean::Spare { keep, ..Default::default() }, bin_on);
        let until = Instant::now() + Duration::from_secs(60);
        while !matches!(c.poll_measured(), Some((_, true)) | None) {
            assert!(Instant::now() < until, "the count never ended");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Astra on PR 27, round 8 #3 (and Fable low #2): a to-bin figure is exact only when the
    /// whole plan's use of the bin's room is counted. One item counted and another on the same
    /// drive not yet: "up to", though the first alone fits; both counted and fitting: exact.
    /// The room read for another plan, or before the plan changed: "up to".
    #[test]
    fn a_to_bin_figure_is_exact_only_with_the_whole_plan_counted() {
        let (dir, _cleanup) = fixture("bin-plan");
        let five = |n: &str| {
            let p = dir.join(n);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("data.bin"), b"12345").unwrap();
            let mut f = finding(&p, Risk::Orange, Remedy::Delete, Action::Remove);
            f.bytes = 5;
            (p, f)
        };
        let (b1, f1) = five("one");
        let (b2, f2) = five("two");
        TEST_ROOMS.lock().unwrap().push((dir.clone(), 7));
        let mut c = Cleanup::default();
        c.toggle(key(&b1));
        c.toggle(key(&b2));
        c.read_plan_rooms(&[f1.clone(), f2.clone()], true);
        count_all(&mut c, std::slice::from_ref(&f1), true, Vec::new());
        assert!(c.review_size(&f1, true).1, "5 bytes fit 7, but the other item there isn't counted: \"up to\"");
        count_all(&mut c, std::slice::from_ref(&f2), true, Vec::new());
        assert_eq!((c.review_size(&f1, true), c.review_size(&f2, true)), ((5, true), (5, true)), "10 bytes don't fit 7");
        // a bigger bin, read again for the whole plan: the counts made with the old room aren't
        // current, and once counted again both fit
        TEST_ROOMS.lock().unwrap().iter_mut().filter(|r| r.0 == dir).for_each(|r| r.1 = 20);
        c.read_plan_rooms(&[f1.clone(), f2.clone()], true);
        assert!(!c.measured_now(&f1, true), "counted with another room");
        count_all(&mut c, &[f1.clone(), f2.clone()], true, Vec::new());
        assert_eq!((c.review_size(&f1, true), c.review_size(&f2, true)), ((5, false), (5, false)), "both counted, 10 fit 20");
        // a third item ticked after the room was read: not known to fit
        let (b3, _) = five("three");
        c.toggle(key(&b3));
        assert!(c.review_size(&f1, true).1, "the plan changed since the room was read");
        TEST_ROOMS.lock().unwrap().retain(|r| r.0 != dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Astra and Fable on PR 27, round 8 #6: a duplicate link run is "up to" (each copy is
    /// compared again first); a goal's option is judged in its own selection (two siblings
    /// each counted alone aren't exact together); and a count is exact only against the Keep
    /// list the worker would load (another window's Keep makes it "up to").
    #[test]
    fn links_goals_and_other_windows_keeps_stay_up_to() {
        let (dir, _cleanup) = fixture("up-to-r8");
        // a link run: never counted, always "up to"
        let keeper = folder(&dir, "a").join("keep.bin");
        let copy = folder(&dir, "b").join("copy.bin");
        std::fs::write(&keeper, b"12345").unwrap();
        std::fs::write(&copy, b"12345").unwrap();
        let mut dup = finding(&copy, Risk::Orange, Remedy::Command, Action::Remove);
        dup.set_action(Action::Link { keep: keeper.clone(), copies: vec![copy.clone()] }, false);
        dup.bytes = 5;
        let mut c = Cleanup::default();
        c.toggle(key(&copy));
        assert_eq!(c.review_size(&dup, false), (5, true), "a link run: \"up to\"");
        count_all(&mut c, std::slice::from_ref(&dup), false, Vec::new());
        assert_eq!(c.review_size(&dup, false), (5, true), "it has no count: still \"up to\"");
        // three siblings ticked and counted together: exact in that selection, not in an
        // option that picks two of them (each beside one sibling fewer)
        let sib = folder(&dir, "sib");
        let (s1, s2, s3) = (folder(&sib, "x"), folder(&sib, "y"), folder(&sib, "z"));
        for s in [&s1, &s2, &s3] {
            std::fs::write(s.join("data.bin"), b"12345").unwrap();
        }
        let g = |p: &PathBuf| finding(p, Risk::Green, Remedy::Delete, Action::Remove);
        let (g1, g2, g3) = (g(&s1), g(&s2), g(&s3));
        let mut c = Cleanup::default();
        for s in [&s1, &s2, &s3] {
            c.toggle(key(s));
        }
        count_all(&mut c, &[g1.clone(), g2.clone(), g3.clone()], false, Vec::new());
        assert!(!c.review_size(&g1, false).1 && !c.review_size(&g2, false).1, "exact as ticked now");
        assert!(c.plan_exact(&[&g1, &g2, &g3], false), "the option that is the selection: exact");
        assert!(!c.plan_exact(&[&g1, &g2], false), "two of them, as an option picks them: \"up to\"");
        // each counted alone: exact alone, not together
        let mut c = Cleanup::default();
        c.toggle(key(&s1));
        count_all(&mut c, std::slice::from_ref(&g1), false, Vec::new());
        c.toggle(key(&s1));
        c.toggle(key(&s2));
        count_all(&mut c, std::slice::from_ref(&g2), false, Vec::new());
        assert!(c.plan_exact(&[&g1], false) && c.plan_exact(&[&g2], false), "each alone: exact");
        assert!(!c.plan_exact(&[&g1, &g2], false), "together, each beside the other: \"up to\"");
        // the worker's Keep list: another window's Keep since the count makes it "up to"
        let mut wk = WorkerKeeps::default();
        let t0 = std::time::SystemTime::UNIX_EPOCH;
        let saved = std::cell::RefCell::new(Vec::<PathBuf>::new());
        let read = |l: &mut Vec<PathBuf>| { l.extend(saved.borrow().iter().cloned()); Ok(()) };
        let keeps = wk.now(Vec::new(), Some((t0, 1)), read).unwrap();
        count_all(&mut c, std::slice::from_ref(&g2), false, keeps.clone());
        c.set_keeps(&keeps);
        assert!(!c.review_size(&g2, false).1, "counted with the worker's list");
        saved.borrow_mut().push(s2.join("data.bin"));
        let read = |l: &mut Vec<PathBuf>| { l.extend(saved.borrow().iter().cloned()); Ok(()) };
        let keeps = wk.now(Vec::new(), Some((t0 + Duration::from_secs(1), 2)), read).unwrap();
        assert_eq!(keeps, [s2.join("data.bin")], "the saved file changed: read again");
        c.set_keeps(&keeps);
        assert!(c.review_size(&g2, false).1, "another window's Keep since the count: \"up to\"");
        // the same file: not read again; unreadable: no count is exact
        assert_eq!(wk.now(Vec::new(), Some((t0 + Duration::from_secs(1), 2)), |_| Err("not read".into())), Ok(keeps.clone()));
        count_all(&mut c, std::slice::from_ref(&g2), false, keeps);
        assert!(!c.review_size(&g2, false).1);
        c.keeps_unreadable();
        assert!(c.review_size(&g2, false).1, "the worker's list unknown: \"up to\"");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Astra on PR 27, round 9 #5, #6 and #7. A to-bin count from another selection (a stale
    /// zero) doesn't add up for the plan's room; a goal's option takes its bytes and exactness
    /// from one call on its own selection; and a count job counts with the selection's Keep
    /// list, whatever its caller brings.
    #[test]
    fn counts_hold_only_in_their_own_selection_and_keep_list() {
        let (dir, _cleanup) = fixture("r9-counts");
        let five = |n: &str, risk: Risk| {
            let p = dir.join(n);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("data.bin"), b"12345").unwrap();
            let mut f = finding(&p, risk, Remedy::Delete, Action::Remove);
            f.bytes = 999;
            (p, f)
        };
        // #5: f2 counted as nothing with a sibling ticked that isn't any more
        let (b1, f1) = five("one", Risk::Orange);
        let (b2, f2) = five("two", Risk::Orange);
        let (bx, _) = five("x", Risk::Green);
        TEST_ROOMS.lock().unwrap().push((dir.clone(), 7));
        let mut c = Cleanup::default();
        for b in [&b1, &b2, &bx] {
            c.toggle(key(b));
        }
        c.read_plan_rooms(&[f1.clone(), f2.clone()], true);
        let kept = clean::Spare { keep: vec![b2.join("data.bin")], ..Default::default() };
        let (_, mut zero) = c.selection(true).job(&f2).unwrap().preview(&kept, 0).unwrap();
        assert_eq!(zero.bytes, 5, "the job counts with the selection's Keep list, not the caller's");
        zero.bytes = 0;
        c.note_counted(key(&b2), zero);
        c.toggle(key(&bx));
        c.read_plan_rooms(&[f1.clone(), f2.clone()], true);
        count_all(&mut c, std::slice::from_ref(&f1), true, Vec::new());
        assert!(c.review_size(&f1, true).1, "f2's zero was counted beside x: it doesn't add up now");
        TEST_ROOMS.lock().unwrap().retain(|r| r.0 != dir);
        // #6: three siblings counted together; an option of two takes its bytes and its
        // exactness from its own selection
        let (g1, g2, g3) = (five("s1", Risk::Green).1, five("s2", Risk::Green).1, five("s3", Risk::Green).1);
        let mut c = Cleanup::default();
        for g in [&g1, &g2, &g3] {
            c.toggle(key(&g.path));
        }
        count_all(&mut c, &[g1.clone(), g2.clone(), g3.clone()], false, Vec::new());
        assert_eq!(c.plan_figure(&[&g1, &g2, &g3], false), (15, false), "the selection counted: its counts, exact");
        assert_eq!(c.plan_figure(&[&g1, &g2], false), (1998, true), "two of them: the scan's sizes, \"up to\"");
        // #7: the selection's Keep list is what a job counts with; unknown, no job
        c.set_keeps(&[g1.path.join("data.bin")]);
        let (_, n) = c.selection(false).job(&g1).unwrap().preview(&clean::Spare::default(), 0).unwrap();
        assert_eq!(n.bytes, 0, "kept by the selection's list, though the caller's has nothing");
        c.keeps_unreadable();
        assert!(c.selection(false).job(&g1).is_none(), "the worker's list unknown: nothing is counted");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Fable on PR 27, round 8 #8 (low #3): the Recycle Bin setting a plan is made with must be
    /// the one the consent boxes were ticked for: otherwise nothing is planned.
    #[test]
    fn a_plan_with_another_bin_setting_than_the_consent_runs_nothing() {
        let (dir, _cleanup) = fixture("bin-consent");
        let own = folder(&dir, "own");
        std::fs::write(own.join("data.bin"), b"12345").unwrap();
        let f = finding(&own, Risk::Orange, Remedy::Delete, Action::Remove);
        let tree = sprawl_core::scan(&dir, |_| {}).unwrap();
        let never = sprawl_advisor::safety::Never::default_list();
        let mut c = Cleanup::default();
        c.toggle(key(&own));
        c.sync_confirmation_selection(true);
        let plan = |c: &Cleanup, bin_on: bool| {
            let mut held = Vec::new();
            let p = c.plan_run(std::iter::once(f.clone()), &mut held, &tree, &never, &clean::Spare::default(), &c.selection(bin_on), |_| None, |_| None);
            (p.items().len(), held)
        };
        let (n, held) = plan(&c, false);
        assert_eq!(n, 0, "consent to the Recycle Bin, a plan to delete for good: nothing");
        assert!(held.iter().any(|h| h.contains("Recycle Bin setting")), "{held:?}");
        let (n, held) = plan(&c, true);
        assert!(held.iter().all(|h| !h.contains("Recycle Bin setting")), "the same setting: planned as usual ({n} items, {held:?})");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Astra and Fable on PR 27, round 7 #5: only a ticked item covers, and by every path the
    /// covered one needs: an unticked parent added later takes no tick, and a duplicate group
    /// whose kept copy is inside a ticked folder doesn't run (its keeper would go from under it).
    #[test]
    fn only_ticked_items_cover_by_every_path() {
        let (dir, _cleanup) = fixture("cover-paths");
        let parent = folder(&dir, "parent");
        let inner = folder(&parent, "inner");
        let mut findings = vec![finding(&inner, Risk::Green, Remedy::Delete, Action::Remove)];
        let mut counted = vec![true];
        let mut c = Cleanup::default();
        c.toggle(key(&inner));
        // a parent nobody ticked arrives
        findings.push(finding(&parent, Risk::Green, Remedy::Delete, Action::Remove));
        counted.push(true);
        c.findings_changed(&findings, &mut counted);
        assert!(c.ticked().contains(&key(&inner)), "an unticked parent takes no tick");
        // round 8 #4: and the child still runs: the report-wide count doesn't decide it
        assert!(!counted[0], "the report counts it inside the parent");
        assert!(c.ticked_findings(&findings, &counted).iter().any(|(_, f)| f.path == inner), "ticked, and nothing ticked covers it: it runs");
        // a duplicate group: copies elsewhere, the kept copy inside a ticked folder
        let ticked_dir = folder(&dir, "ticked");
        let keeper = ticked_dir.join("keep.bin");
        let copy = folder(&dir, "elsewhere").join("copy.bin");
        let mut dup = finding(&copy, Risk::Orange, Remedy::Command, Action::Remove);
        dup.source = Source::Rule("remedy.duplicates".into());
        dup.set_action(Action::Link { keep: keeper.clone(), copies: vec![copy.clone()] }, false);
        assert!(clean::action(&dup).is_some() && untickable(&dup, true).is_none(), "a link run that could run");
        findings.push(finding(&ticked_dir, Risk::Green, Remedy::Delete, Action::Remove));
        findings.push(dup);
        counted.extend([true, true]);
        c.toggle(key(&copy));
        assert!(c.ticked_findings(&findings, &counted).iter().any(|(_, f)| f.path == copy), "alone, it runs");
        c.toggle(key(&ticked_dir));
        let picked: Vec<PathBuf> = c.ticked_findings(&findings, &counted).into_iter().map(|(_, f)| f.path).collect();
        assert!(!picked.contains(&copy), "covered by its keeper's folder: it doesn't run");
        c.findings_changed(&findings, &mut counted);
        assert!(!c.ticked().contains(&key(&copy)) && c.ticked().contains(&key(&ticked_dir)) && c.ticked().contains(&key(&inner)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Round 2 on the port's PR 36: a count's end wakes the front end (the port's window takes
    /// its figures in on that wake, not at the next press or move).
    #[test]
    fn a_counts_end_wakes_the_front_end() {
        static WOKEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        wake_counts_with(|| {
            WOKEN.fetch_add(1, Ordering::SeqCst);
        });
        let (dir, _cleanup) = fixture("wake");
        let p = dir.join("a");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("data.bin"), b"12345").unwrap();
        let f = finding(&p, Risk::Green, Remedy::Delete, Action::Remove);
        let mut c = Cleanup::default();
        c.toggle(key(&p));
        let before = WOKEN.load(Ordering::SeqCst);
        c.measure_to(vec![f], clean::Spare::default(), false);
        let until = Instant::now() + Duration::from_secs(60);
        while !matches!(c.poll_measured(), Some((_, true)) | None) {
            assert!(Instant::now() < until, "the count never ended");
            std::thread::sleep(Duration::from_millis(5));
        }
        // the end is seen once the sender is gone; the wake comes right after it
        while WOKEN.load(Ordering::SeqCst) == before {
            assert!(Instant::now() < until, "the count's end woke nothing");
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Round 2 on the port's PR 36: a held item's line carries its reason on after the comma in
    /// lower case ("...not cleaned, the browser didn't close cleanly..."), a name keeps its
    /// capitals, and a reason already in lower case is as it was.
    #[test]
    fn a_held_line_carries_its_reason_on_in_lower_case() {
        let unclean = sprawl_advisor::privacy::UNCLEAN;
        assert_eq!(not_cleaned("History", unclean), format!("History: not cleaned, the browser{}", &unclean["The browser".len()..]));
        assert_eq!(not_cleaned("History", "SQLite couldn't open it"), "History: not cleaned, SQLite couldn't open it");
        assert_eq!(not_cleaned("Cache", "its folder changed"), "Cache: not cleaned, its folder changed");
    }

    /// PR 36 round 3: a count replaced by another (a tab switched, a review opened again) is
    /// told to stop, and a worker told to stop counts nothing more: it doesn't walk on.
    #[test]
    fn a_replaced_count_is_told_to_stop_and_counts_nothing_more() {
        let (dir, _cleanup) = fixture("replaced");
        let p = dir.join("a");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("data.bin"), b"12345").unwrap();
        let f = finding(&p, Risk::Green, Remedy::Delete, Action::Remove);
        let mut c = Cleanup::default();
        c.toggle(key(&p));
        c.measure_to(vec![f.clone()], clean::Spare::default(), false);
        c.measuring.as_mut().unwrap().join_on_drop = true;
        let first = c.counting_stop().unwrap();
        assert!(!first.load(Ordering::SeqCst));
        c.measure_to(vec![f.clone()], clean::Spare::default(), false);
        c.measuring.as_mut().unwrap().join_on_drop = true;
        assert!(first.load(Ordering::SeqCst), "the replaced count is told to stop");
        // a worker told to stop counts nothing more: a folder (whose walk asks too) nor a file
        // (which no walk asks for)
        let file = finding(&p.join("data.bin"), Risk::Green, Remedy::Delete, Action::Remove);
        c.toggle(key(&file.path));
        let work = |stopped: bool| {
            let job = CountWork { work: vec![f.clone(), file.clone()], plan: None, keys: Vec::new(), base: c.selection(false), cached: Default::default(), spare: clean::Spare::default(), own_keep: Vec::new(), read: Box::new(|_| Ok(())), bin_on: false };
            let (tx, rx) = channel();
            job.run(&tx, &AtomicBool::new(stopped));
            drop(tx);
            rx.iter().filter(|m| matches!(m, CountMsg::Counted(..))).count()
        };
        assert_eq!(work(false), 2);
        assert_eq!(work(true), 0, "told to stop: nothing counted");
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// PR 36 round 3: what was counted for a report comes back with it when the ticks are bound
    /// to it again, unchanged: exact at once, with no count. Each count holds only while what it
    /// was counted with is as it is now: a Keep added meanwhile makes it "up to".
    #[test]
    fn a_report_bound_again_takes_back_its_counts() {
        let (dir, _cleanup) = fixture("bound-again");
        let a = dir.join("a");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::write(a.join("data.bin"), b"12345").unwrap();
        let mut fa = finding(&a, Risk::Green, Remedy::Delete, Action::Remove);
        fa.bytes = 5;
        let known = Arc::new(sprawl_core::scan(&dir, |_| {}).unwrap());
        let x = || SelectionContext::new(&known, vec![fa.clone()], vec![], vec![]);
        let y = || SelectionContext::new(&known, vec![], vec![], vec![]);
        let mut c = Cleanup::default();
        c.bind(Some(x()));
        c.toggle(key(&a));
        c.measure_to(vec![fa.clone()], clean::Spare::default(), false);
        let until = Instant::now() + Duration::from_secs(60);
        while !matches!(c.poll_measured(), Some((_, true)) | None) {
            assert!(Instant::now() < until, "the count never ended");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(c.review_size(&fa, false), (5, false));
        // bound to another report, then to this one again: its count is back, nothing counts
        c.bind(Some(y()));
        assert!(c.review_size(&fa, false).1);
        c.toggle(key(&a));
        c.bind(Some(x()));
        assert_eq!(c.review_size(&fa, false), (5, false), "taken back: exact at once");
        assert!(!c.is_measuring());
        // a Keep added while another report had the ticks: the count is back, but not exact
        c.bind(Some(y()));
        c.set_keeps(&[a.join("data.bin")]);
        c.toggle(key(&a));
        c.bind(Some(x()));
        assert_eq!(c.review_size(&fa, false), (5, true), "counted with another Keep list: up to");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
