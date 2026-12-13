//! The clean-up flow both the Advisor and the Cleaners tab use, from Review to the result: the
//! glue 1.0.16's `cleanup.rs` puts round the shared [`Cleanup`] (its `cleanup_start`,
//! `cleanup_poll` and `cleanup_finish`, the "AdvClean" and "AdvRun" presses), with the window's
//! state handed in instead of read from one big state.
//!
//! **This is the code that deletes.** It does exactly what 1.0.16 does, in the same order,
//! through the same shared functions ([`Cleanup::plan_run`], [`Running::start`],
//! [`Running::tally`]). [`start`] keeps `cleanup_start`'s gates in 1.0.16's order, each one a
//! [`Refusal`] with 1.0.16's words: busy, the ticks' context changed, rules owed, the privacy
//! setting off on disk, nothing ticked, the privacy consent, the memory unreadable, the
//! commands not shown as runnable in this review (receipts), the own-files consent, the
//! elevated-tool administrator check (it says, and the executor holds the command back), the
//! Keep list read again from disk; then `plan_run`, which checks no consent itself and runs
//! `safety::check` again for every item. Nothing runs before [`start`] is called, and only the
//! review sheet's red button calls it.
//!
//! What the window does round it (which tab, the scan, Settings) comes in through [`Active`]
//! and [`World`]; [`Live`] is the app's, and the tests give their own to test each gate.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use sprawl_advisor::clean::{self, Action, Spare};
use sprawl_advisor::cleaners::{Class, Closed};
use sprawl_advisor::memory::Memory;
use sprawl_advisor::{Finding, Risk, Source};
use sprawl_core::Tree;
use sprawl_shell::advisor_report::Report;
use sprawl_shell::cleanup_logic::{counts_as_space, key, Cleanup, Running, SavedStamp, Selection, SelectionContext, WorkerKeeps};

/// The report a review and a clean-up are for, and what it was made from: the whole scan (never
/// a filtered view of it) and when it began, or the Cleaners tab's own read.
pub struct Active<'a> {
    pub tree: &'a Arc<Tree>,
    pub volumes: &'a [sprawl_shell::drives::VolumeStamp],
    pub report: &'a Report,
    /// When the read began: anything newer is left alone.
    pub began: SystemTime,
    /// Settings > Cleaning, "Show privacy cleaners", as the page has it now.
    pub privacy_on: bool,
    /// Settings > Cleaning, "Send my own files to the Recycle Bin", as the page has it now: how
    /// the review says each item goes, which the consents are given for.
    pub bin_on: bool,
}

/// What the flow asks of Windows and of Settings: [`Live`] in the app, a stand-in in the tests.
pub trait World {
    /// A picture's run, a timed run, or a Sprawl that writes nothing.
    fn read_only(&self) -> bool;
    fn bind_scan_volumes(&self, plan: &mut sprawl_shell::cleanup_logic::PlannedRun, volumes: &[sprawl_shell::drives::VolumeStamp]) -> Result<(), String> {
        plan.bind_scan_volumes(volumes, sprawl_shell::drives::volume_stamp)
    }
    /// The protected "Clean-up commands from your own folders" switch, loaded into the
    /// executor's flag before a review shows what runs (1.0.16 loads it at startup).
    fn load_user_tools(&self) {}
    /// The privacy cleaners' setting, read from disk now.
    fn privacy_setting_on(&self) -> bool;
    /// Why a tool's command would not be run as administrator ([`clean::elevated_risk`]).
    fn elevated_risk(&self, command: &str) -> Option<String>;
    /// Settings > Scanning, "Clean-up commands from your own folders", while elevated
    /// (1.0.16's `admin_allows(&USER_TOOLS)`): Err with the refusal's words.
    fn admin_allows(&self) -> Result<(), String>;
    /// The Keep list as it is on disk now ([`sprawl_advisor::memory::refresh_keeps`]).
    fn refresh_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String>;
    /// The Keep list as a run's worker would load it, for the counts: the same read as
    /// [`refresh_keeps`](Self::refresh_keeps) (PR 27: every count is made with the list the
    /// worker would use, another window's Keeps included).
    fn count_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String> {
        self.refresh_keeps(keep)
    }
    /// The saved memory file's time and size ([`sprawl_advisor::memory::saved_stamp`]): the
    /// saved Keep list is read again for the counts only when they changed.
    fn saved_keeps(&self) -> SavedStamp;
    /// The read of the Keep list a count's worker makes, on that worker (never the window's
    /// thread): what [`count_keeps`](Self::count_keeps) reads.
    fn keeps_reader(&self) -> sprawl_shell::cleanup_logic::KeepsRead;
    /// The programs running now (None: Windows couldn't say).
    fn procs(&self) -> Option<HashSet<String>>;
    /// Whether the community definitions reviewed for this run are still enabled on disk.
    fn community_current(&self, _reviewed: &[&sprawl_advisor::cleaners::CleanerDef]) -> bool { false }
    /// A privacy part as the executor's own preview reads it now, counted in the reviewed
    /// selection `sel` (its plan, its Keep list) as WinUI's confirmation reads it: its exact
    /// files, the rows a database edit would take out, why it is held when that can be said
    /// plainly, and a database's side files (None: it couldn't be read).
    fn privacy_preview(&self, f: &Finding, sel: &Selection, spare: &Spare) -> Option<clean::Preview>;
    /// A registry part's values now: how many, and their fingerprint (None: couldn't be read).
    fn registry_values(&self, part: &str) -> Option<(usize, u64)>;
}

/// The app's [`World`]. `sealed`: this run of Sprawl may write nothing of the user's (a
/// picture's, a timed run's: the page's [`Policy`](crate::cleaners_page::Policy) without
/// `persist`).
pub struct Live {
    pub sealed: bool,
}

/// This process writes nothing: a picture's run or a timed run said so before any page was
/// made (the shell's flag, the Advisor's own).
pub fn process_sealed() -> bool {
    sprawl_shell::settings::read_only() || sprawl_advisor::read_only()
}

/// The administrator switch for tool commands from the user's own folders (1.0.16's
/// `admin::USER_TOOLS`), and what its refusal says.
pub const USER_TOOLS_KEY: &str = "adminUserTools";
pub const USER_TOOLS_WHAT: &str = "Clean-up commands from your own folders";

impl World for Live {
    fn read_only(&self) -> bool {
        self.sealed || process_sealed()
    }

    fn load_user_tools(&self) {
        // 1.0.16's `admin_flags` at startup: the switch is read where only an administrator can
        // write it (a sealed run reads none of the user's)
        if !self.sealed {
            sprawl_advisor::ELEVATED_USER_TOOLS.store(sprawl_shell::admin_store::get(USER_TOOLS_KEY), std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn privacy_setting_on(&self) -> bool {
        sprawl_shell::settings::Settings::disk_enabled(sprawl_advisor::privacy::SETTING)
    }

    fn community_current(&self, reviewed: &[&sprawl_advisor::cleaners::CleanerDef]) -> bool {
        let settings = sprawl_shell::settings::Settings::load();
        if settings.unreadable().is_some() { return false; }
        let Ok(memory) = Memory::load_app() else { return false; };
        let prefs = crate::community_downloads::Preferences::read(&settings);
        let current = sprawl_advisor::community::catalogue(&memory.community_packs_off);
        crate::community_downloads::selection_current(prefs, &memory, reviewed, &current)
    }

    fn elevated_risk(&self, command: &str) -> Option<String> {
        clean::elevated_risk(command)
    }

    fn admin_allows(&self) -> Result<(), String> {
        // the switch is read where only an administrator can write it; the executor's own check
        // follows the same switch (1.0.16's `admin_flags`)
        let on = sprawl_shell::admin_store::get(USER_TOOLS_KEY);
        sprawl_advisor::ELEVATED_USER_TOOLS.store(on, std::sync::atomic::Ordering::Relaxed);
        // not elevated, everything runs; when Windows can't say, the switch decides
        if !sprawl_core::elevation().unwrap_or(true) || on {
            Ok(())
        } else {
            Err(format!("Not as administrator. You can allow it in Settings > Scanning ({USER_TOOLS_WHAT})."))
        }
    }

    fn refresh_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String> {
        sprawl_advisor::memory::refresh_keeps(keep)
    }

    fn count_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String> {
        // a sealed run reads none of the user's files for its figures (and runs nothing)
        if self.sealed {
            return Ok(());
        }
        sprawl_advisor::memory::refresh_keeps(keep)
    }

    fn saved_keeps(&self) -> SavedStamp {
        if self.sealed {
            return None;
        }
        sprawl_advisor::memory::saved_stamp()
    }

    fn keeps_reader(&self) -> sprawl_shell::cleanup_logic::KeepsRead {
        // a sealed run reads none of the user's files for its figures
        if self.sealed {
            return Box::new(|_| Ok(()));
        }
        Box::new(sprawl_advisor::memory::refresh_keeps)
    }

    fn procs(&self) -> Option<HashSet<String>> {
        sprawl_advisor::procs::running()
    }

    fn privacy_preview(&self, f: &Finding, sel: &Selection, spare: &Spare) -> Option<clean::Preview> {
        // the selection's job: its plan and the Keep list the worker would load, whatever
        // `spare` holds (WinUI's `privacy_review_xaml`)
        sel.job(f)?.preview(spare, 0).map(|(p, _)| p)
    }

    fn registry_values(&self, part: &str) -> Option<(usize, u64)> {
        // a sealed run reads none of the user's registry (and runs nothing)
        if self.sealed {
            return None;
        }
        sprawl_advisor::regclean::fingerprint(part)
    }
}

/// What the review showed of each ticked privacy part when it opened (1.0.16's
/// `privacy_review_xaml` reads it on every draw; here it is read once, so what the sheet shows
/// is what was confirmed): its exact files and rows, or for a registry part its values (count
/// and fingerprint). By the part's path key.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrivacyShown {
    pub parts: HashMap<String, ShownPart>,
}

/// One privacy part as the review showed it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShownPart {
    pub files: Vec<(PathBuf, u64)>,
    pub rows: u64,
    /// A registry part: how many values would go, and their fingerprint.
    pub values: Option<(usize, u64)>,
    /// The executor's preview it was read from (None: a registry part, or it couldn't be read):
    /// why it is held when that can be said plainly ([`clean::Preview::held`]), a database's
    /// side files ([`clean::Preview::sides`]), and what the confirmation's receipt for a
    /// database edit is made from ([`Cleanup::note_edit_review`]).
    pub preview: Option<clean::Preview>,
}

impl ShownPart {
    /// The review showed it as one that runs: a registry part whose values were read, or a part
    /// whose files were (else it said why it will be held back).
    pub fn runnable(&self) -> bool {
        self.values.is_some() || (!self.files.is_empty() && self.held().is_none())
    }

    /// Why the review says it will be held back, when that can be said plainly (a browser that
    /// didn't close cleanly: [`sprawl_advisor::privacy::edit::UNCLEAN`]).
    pub fn held(&self) -> Option<&str> {
        self.preview.as_ref().and_then(|p| p.held.as_deref())
    }

    /// A database's side files beside it as the review read them, with their lengths: named
    /// with it, since they are copied with it and SQLite may remove them.
    pub fn sides(&self) -> &[(PathBuf, u64)] {
        self.preview.as_ref().filter(|p| p.held.is_none() && !p.biggest.is_empty()).map_or(&[], |p| &p.sides)
    }
}

impl PrivacyShown {
    /// Privacy part `f` is one the review showed as runnable: what its consent box and its Run
    /// button count, and all the red button may run of the privacy parts.
    pub fn runnable(&self, f: &Finding) -> bool {
        self.parts.get(&key(&f.path)).is_some_and(ShownPart::runnable)
    }
}

/// The ticked privacy parts as the review opening now shows them ([`PrivacyShown`]), each read
/// in the reviewed selection (its plan, and the Keep list the worker would load, as the counts
/// set it: [`measure`] runs first) as WinUI's confirmation reads it.
pub fn privacy_shown(c: &Cleanup, a: &Active, memory: &Memory, world: &dyn World) -> PrivacyShown {
    let sp = spare(a, memory);
    // in the reviewed selection, with the Keep list the run's worker would load, read now (as
    // the review opens: the counts' worker reads its own); unreadable, nothing is read in it
    let sel = c.selection(a.bin_on).with_keep(keeps_now(memory, world).ok());
    let mut parts = HashMap::new();
    for f in ticked_privacy(c, a) {
        let reg = match &f.source {
            Source::Rule(id) => sprawl_advisor::regclean::part(id),
            _ => None,
        };
        let part = match reg {
            Some(p) => ShownPart { values: world.registry_values(p.id), ..ShownPart::default() },
            None => {
                let preview = world.privacy_preview(&f, &sel, &sp);
                let (files, rows) = preview.as_ref().map(|p| (p.biggest.clone(), p.rows)).unwrap_or_default();
                ShownPart { files, rows, values: None, preview }
            }
        };
        parts.insert(key(&f.path), part);
    }
    PrivacyShown { parts }
}

/// Of the ticked privacy parts, those that run: only what the review showed as runnable (an
/// item it said would be held back stays held, even if it can be read now: a fresh review shows
/// it), and a registry part only while its values are the ones it showed. The rest, with why,
/// and what each part that runs is bound to on its work item, by its path key: a browser set to
/// the files the review showed, a database edit to its rows, a registry part to its values.
fn privacy_to_run(privacy: Vec<Finding>, shown: &PrivacyShown, world: &dyn World) -> (Vec<Finding>, Vec<String>, HashMap<String, clean::Shown>) {
    let (mut run, mut held, mut bound) = (Vec::new(), Vec::new(), HashMap::new());
    for f in privacy {
        let Some(part) = shown.parts.get(&key(&f.path)).filter(|p| p.runnable()) else {
            // held with its plain reason where the review gave one (a browser that didn't close
            // cleanly), as the review said it
            match shown.parts.get(&key(&f.path)).and_then(ShownPart::held) {
                Some(why) => held.push(sprawl_shell::cleanup_logic::not_cleaned(&f.title, why)),
                None => held.push(format!("{}: not cleaned, the review showed it held back. Review it again to include it", f.title)),
            }
            continue;
        };
        match &f.action {
            Some(Action::Set { .. }) => {
                bound.insert(key(&f.path), clean::Shown::Files(part.files.iter().map(|(p, _)| p.clone()).collect()));
            }
            Some(Action::Edit { .. }) => {
                bound.insert(key(&f.path), clean::Shown::Rows(part.rows));
            }
            _ => {}
        }
        if let (Some((n, fp)), Source::Rule(id)) = (part.values, &f.source) {
            match world.registry_values(id) {
                Some((_, now)) if now == fp => {
                    bound.insert(key(&f.path), clean::Shown::Values(fp));
                }
                Some((m, _)) => {
                    held.push(format!("{}: not cleaned, its values changed since the review ({m} now, {n} reviewed). Review it again", f.title));
                    continue;
                }
                None => {
                    held.push(format!("{}: not cleaned, its values couldn't be read again", f.title));
                    continue;
                }
            }
        }
        run.push(f);
    }
    (run, held, bound)
}

/// The programs running as last looked at, and when (None inside: Windows couldn't say).
pub type Seen = Option<(Instant, Option<HashSet<String>>)>;

/// The ticks' context: the tree and the report they are made on.
pub fn context(a: Option<&Active>) -> Option<SelectionContext> {
    let a = a?;
    Some(SelectionContext::new(a.tree, a.report.findings.clone(), a.report.privacy.clone(), a.report.catalogue.clone()))
}

/// 1.0.16's `cleanup_context_sync`: the ticks bound to the report on show. True when the
/// context or the ticks changed since (the consents were then dropped). (1.0.16's
/// `cleanup_accept_context`, an explicit change to a finding, is [`Cleanup::accept_context`]
/// with [`context`].)
///
/// What the consents were given under besides the ticks is checked too ([`terms`]): a change of
/// how the review deletes (Settings' Recycle Bin switch saved with the review open) takes the
/// consents and the receipts away, as a change of the ticks does.
pub fn sync(c: &mut Cleanup, a: Option<&Active>) -> bool {
    // the destination the consents are for: the page's Recycle Bin setting (with no report,
    // nothing can run, and the next report's sync asks again)
    sync_with(c, a, a.is_some_and(|a| a.bin_on))
}

/// [`sync`] with the Recycle Bin setting `bin_on` as read once for a Clean (WinUI's
/// `cleanup_context_sync_with`): the consent is checked with the very value the plan is made
/// with ([`Cleanup::plan_run`] refuses a plan whose setting isn't the consented one).
pub fn sync_with(c: &mut Cleanup, a: Option<&Active>, bin_on: bool) -> bool {
    sync_bound(c, a, bin_on).0
}

/// [`sync_with`], and whether the ticks were bound to another report than they were (the
/// report compared once).
fn sync_bound(c: &mut Cleanup, a: Option<&Active>, bin_on: bool) -> (bool, bool) {
    let terms_changed = a.is_some_and(|a| c.sync_confirmation_terms(terms(a)));
    let unchanged = c.bound_to(a.map(|a| a.tree.clone()), a.map(|a| (&a.report.findings[..], &a.report.privacy[..], &a.report.catalogue[..])));
    if unchanged {
        return (c.sync_confirmation_selection(bin_on) | terms_changed, false);
    }
    let changed = c.bind(context(a));
    let selection_changed = c.sync_confirmation_selection(bin_on);
    (changed || selection_changed || terms_changed, changed)
}

/// What the review shows besides the ticks and the report, which the consents are given for:
/// to the Recycle Bin or for good, and whether privacy parts are shown.
pub fn terms(a: &Active) -> u64 {
    u64::from(a.bin_on) | (u64::from(a.privacy_on) << 1)
}

/// The ticked findings of the report, in list order (index, finding).
pub fn ticked(c: &Cleanup, a: &Active) -> Vec<(usize, Finding)> {
    c.ticked_findings(&a.report.findings, &a.report.counted)
}

/// The ticked privacy parts of the report (never with privacy cleaners off).
pub fn ticked_privacy(c: &Cleanup, a: &Active) -> Vec<Finding> {
    if !a.privacy_on {
        return Vec::new();
    }
    c.ticked_privacy(&a.report.privacy)
}

/// What a clean-up of the report leaves alone: anything new since its read began, what the user
/// keeps, and anything that is not the item the read saw at its path (1.0.16's `spare`).
pub fn spare(a: &Active, memory: &Memory) -> Spare {
    Spare { since: Some(a.began), keep: memory.kept_paths(), seen: Some(clean::seen_in(a.tree.clone())), warned: None, take_new: false, take_root_replaced: None, asked: None, plan_roots: None }
}

/// The Keep list a run's worker would load now: the app's own list with what is saved (another
/// window's Keeps too), each entry as the worker resolves it. Every count is made with it.
pub fn keeps_now(memory: &Memory, world: &dyn World) -> Result<Vec<PathBuf>, String> {
    let mut keep = memory.kept_paths();
    world.count_keeps(&mut keep).map(|()| keep)
}

/// The application of `f`'s cleaner part when it is open (1.0.16's `app_open`).
pub fn app_open(a: &Active, procs: Option<&Option<HashSet<String>>>, f: &Finding) -> Option<(String, Closed)> {
    sprawl_shell::cleaners_rows::app_open(a.report, f, procs.and_then(|p| p.as_ref()))
}

/// For a part that must have its application closed: the application and its programs, to
/// check again just before the part is cleaned (1.0.16's `part_gate`).
pub fn part_gate(a: &Active, f: &Finding) -> Option<(String, Vec<String>)> {
    let Source::Rule(id) = &f.source else { return None };
    let (d, p) = sprawl_advisor::cleaners::part_of(&a.report.catalogue, id)?;
    (p.closed == Closed::Must && !d.running.is_empty()).then(|| (d.name.clone(), d.running.clone()))
}

/// Remember the amber space parts in a clean-up, for "Tick my usual ones" next time (1.0.16's
/// `remember_usual`). True when the memory changed and is to be saved.
pub fn remember_usual(a: &Active, memory: &mut Memory, picked: &[Finding]) -> bool {
    let r = a.report;
    let mut ids: Vec<String> = picked
        .iter()
        .filter(|f| f.risk == Risk::Amber && counts_as_space(f))
        .filter_map(|f| if let Source::Rule(id) = &f.source { Some(id.clone()) } else { None })
        .filter(|id| sprawl_advisor::cleaners::part_of(&r.catalogue, id).is_some_and(|(_, p)| p.class == Class::Space))
        .collect();
    ids.sort();
    ids.dedup();
    let definitions = ids.iter().filter_map(|id| sprawl_advisor::cleaners::selection_fingerprint(&r.catalogue, id).map(|fp| (id.clone(), fp))).collect();
    if !ids.is_empty() && (ids != memory.usual || definitions != memory.usual_definitions) {
        memory.usual = ids;
        memory.usual_definitions = definitions;
        return true;
    }
    false
}

/// The review opened: count what each item whose figure may differ from the scan's would free
/// now, off the UI thread, in the selection the ticks make and where the run sends it (WinUI's
/// `cleanup_measure` after PR 27). A count still going (maybe of another selection) owes one more,
/// made once it ends ([`poll`]). The count's worker reads the Keep list the run's worker would
/// load, and the Recycle Bin's room for every drive the plan sends to, before it looks at what
/// is counted already: one made with another list or another room is counted again (never left
/// "up to"), and nothing of the disk is read on the window's thread.
pub fn measure(c: &mut Cleanup, a: &Active, memory: &Memory, world: &dyn World) {
    if c.is_measuring() {
        c.owe_recount();
        return;
    }
    let plan: Vec<Finding> = ticked(c, a).into_iter().map(|(_, f)| f).collect();
    c.count_in_worker(plan.clone(), spare(a, memory), memory.kept_paths(), world.keeps_reader(), a.bin_on, Some(plan));
}

/// A new report: what each "up to" finding would free now (1.0.16's `cleanup_measure_report`),
/// counted on a worker that reads the Keep list and the rooms itself.
pub fn measure_report(c: &mut Cleanup, a: &Active, memory: &Memory, world: &dyn World) {
    c.clear_counts();
    c.count_in_worker(report_counted(a), spare(a, memory), memory.kept_paths(), world.keeps_reader(), a.bin_on, None);
}

/// The report's findings that count as space (not inside another).
fn report_counted(a: &Active) -> Vec<Finding> {
    a.report.findings.iter().zip(&a.report.counted).filter(|(_, k)| **k).map(|(f, _)| f.clone()).collect()
}

/// [`sync`] for a page about to draw report `a`. Bound to it from another report (the other
/// tab's read or report had the ticks), the counts kept for it come back with it
/// ([`Cleanup::bind`]), shown exact in this very frame where they still hold; only what doesn't
/// hold is counted again, on a worker (nothing of the disk is read here). `count`: a live run;
/// a picture's or a sealed run reads nothing of the disk.
pub fn sync_counting(c: &mut Cleanup, a: &Active, memory: &Memory, world: &dyn World, count: bool) -> bool {
    let (changed, rebound) = sync_bound(c, Some(a), a.bin_on);
    if rebound && count {
        let todo: Vec<Finding> = report_counted(a).into_iter().filter(|f| !c.measured_now(f, a.bin_on)).collect();
        c.count_in_worker(todo, spare(a, memory), memory.kept_paths(), world.keeps_reader(), a.bin_on, None);
    }
    changed
}

/// What a press on Review (or a row's Clean up just this) did.
#[derive(Debug, PartialEq)]
pub enum Opened {
    /// The review is open.
    Review,
    /// Nothing is ticked: nothing happens.
    Nothing,
    /// The rules changed since this report was made: no review on it; the report is made again.
    Owed,
}

/// What 1.0.16 says when the rules changed since the report (its `owed_before_cleaning`).
pub const OWED: &str = "Your rules changed since this list was made: checking again before cleaning. Review and clean up when it's done.";

/// 1.0.16's "AdvClean": the review of the ticks, with the running programs read again and the
/// "up to" items counted (`count`: a live run; a picture's or a sealed run reads nothing of the
/// disk for its figures).
pub fn open_review(c: &mut Cleanup, a: &Active, memory: &Memory, procs: &mut Seen, world: &dyn World, count: bool) -> Opened {
    if ticked(c, a).is_empty() && ticked_privacy(c, a).is_empty() {
        return Opened::Nothing;
    }
    if memory.check_owed() {
        return Opened::Owed;
    }
    // the review records what it holds back: with the administrator switch as it is
    world.load_user_tools();
    c.review_ticks();
    // the browsers: as they are now
    *procs = Some((Instant::now(), world.procs()));
    if count {
        measure(c, a, memory, world);
    }
    Opened::Review
}

/// 1.0.16's "AdvRun": the review of one finding (its row's Clean up just this...).
pub fn open_one(c: &mut Cleanup, a: &Active, memory: &Memory, k: &str, world: &dyn World, count: bool) -> Opened {
    if memory.check_owed() {
        return Opened::Owed;
    }
    // by the finding's identity: a report made since can't put another finding in its place
    if !a.report.findings.iter().any(|f| key(&f.path) == k) {
        return Opened::Nothing;
    }
    world.load_user_tools();
    c.review_one(k.to_string());
    if count {
        measure(c, a, memory, world);
    }
    Opened::Review
}

/// Why a press on the red button cleaned nothing: each of `cleanup_start`'s gates, in 1.0.16's
/// order, with what 1.0.16 says ([`Refusal::words`]).
#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// A picture's run, a clean-up or another file operation running, a scan: nothing is said.
    Busy,
    /// The scan or the report changed since the review.
    Context,
    /// The rules changed since the report: it is made again first (the review closes).
    Owed,
    /// Privacy parts ticked, but the setting is off on disk (or couldn't be read).
    PrivacyOff,
    /// Nothing ticked: nothing is said.
    Nothing,
    /// "I understand what each of these removes" not ticked.
    PrivacyConsent,
    /// The Advisor's memory couldn't be read: its words.
    Memory(String),
    /// "These are my own files and I want them gone" not ticked.
    OwnConsent,
    /// The Keep list couldn't be read again.
    Keeps(String),
    Volume(String),
    /// Every item was held back by the checks run again: the reasons.
    NothingPassed(Vec<String>),
    /// A privacy part would have run bound to nothing its review showed: its path.
    Unbound(String),
}

impl Refusal {
    /// What 1.0.16 says for it; None where it says nothing.
    pub fn words(&self) -> Option<String> {
        Some(match self {
            Refusal::Busy | Refusal::Nothing => return None,
            Refusal::Context => "The scan or cleanup actions changed. Review the current items and confirm again.".into(),
            Refusal::Owed => OWED.into(),
            Refusal::PrivacyOff => "Privacy cleaners are off or their setting couldn't be read. Review the remaining items again.".into(),
            Refusal::PrivacyConsent => "Tick \"I understand what each of these removes\" first, or untick the privacy items.".into(),
            Refusal::Memory(e) => format!("Nothing was cleaned. {}", sprawl_shell::advisor_logic::memory_unreadable(e)),
            Refusal::OwnConsent => "Tick \"These are my own files and I want them gone\" first, or untick your own files.".into(),
            Refusal::Keeps(e) => format!("Nothing was cleaned: {e}. Try again."),
            Refusal::Volume(why) => format!("Nothing was cleaned. {why}"),
            Refusal::NothingPassed(held) if held.is_empty() => "Nothing was cleaned: the items no longer pass the safety checks. Scan again.".into(),
            Refusal::NothingPassed(held) => format!("Nothing was cleaned. {}", held.join(". ")),
            Refusal::Unbound(at) => format!("Nothing was cleaned: {at} would have run without what its review showed. Review it again."),
        })
    }
}

/// A clean-up that started.
#[derive(Debug, Default, PartialEq)]
pub struct Started {
    /// What the administrator check said (the run goes on; the executor holds such a command
    /// back with the reason).
    pub said: Option<String>,
    /// The paths the run takes, lower case, for the window's own-change list.
    pub paths: Vec<String>,
}

/// What the window holds besides the report, for [`start`].
pub struct Hold<'a> {
    pub memory: &'a mut Memory,
    /// Why the memory couldn't be read, if it couldn't.
    pub memory_error: Option<&'a str>,
    /// Settings > Cleaning, "Send my own files to the Recycle Bin".
    pub recycle_on: bool,
    /// The programs running, as last read: read again here.
    pub procs: &'a mut Seen,
    /// A scan or another file operation is running.
    pub busy: bool,
    /// Set when the memory changed (the usual ticks) and is to be saved.
    pub memory_changed: &'a mut bool,
}

/// 1.0.16's `cleanup_start`, from the review sheet's red button: each item is checked again
/// first, and the gates come in 1.0.16's order. On `Ok` the clean-up is running
/// ([`Cleanup::running`]); on `Err` nothing ran.
pub fn start(c: &mut Cleanup, a: Option<&Active>, h: Hold, shown: &PrivacyShown, world: &dyn World) -> Result<Started, Refusal> {
    let p = prepare(c, a, h, shown, world)?;
    // only a run whose every privacy part is bound to what its review showed starts
    let running = Running::start_bound(p.plan, p.held, p.spare).map_err(|at| Refusal::Unbound(at.display().to_string()))?;
    c.started(running);
    Ok(p.started)
}

/// [`start`] up to the run: every gate in its order and the plan, nothing started.
pub fn prepare(c: &mut Cleanup, a: Option<&Active>, h: Hold, shown: &PrivacyShown, world: &dyn World) -> Result<Prepared, Refusal> {
    if world.read_only() || c.running().is_some() || h.busy {
        return Err(Refusal::Busy);
    }
    // the Recycle Bin setting, read once: the consent and the plan both go by this value
    let bin_on = h.recycle_on;
    if sync_with(c, a, bin_on) {
        return Err(Refusal::Context);
    }
    // approved rules since the review: the findings may be classed differently now
    if h.memory.check_owed() {
        c.close_review();
        return Err(Refusal::Owed);
    }
    // checked against the whole scan, not a filtered view of it
    let Some(a) = a else { return Err(Refusal::Nothing) };
    let t = a.tree.clone();
    let picked = ticked(c, a);
    let privacy = ticked_privacy(c, a);
    if !privacy.is_empty() && !world.privacy_setting_on() {
        c.clear_privacy_selection();
        return Err(Refusal::PrivacyOff);
    }
    if picked.is_empty() && privacy.is_empty() {
        return Err(Refusal::Nothing);
    }
    // the consent covers what the Run button counts: the privacy parts the review showed as
    // runnable (one it held back is held at the press with its reason, consent or not)
    if privacy.iter().any(|f| shown.runnable(f)) && !c.privacy_ok() {
        return Err(Refusal::PrivacyConsent);
    }
    // the Keep list must be known: not read, nothing is cleaned; and what is on disk now
    // counts too (another Sprawl window may have kept something since)
    if let Some(e) = h.memory_error {
        return Err(Refusal::Memory(e.to_string()));
    }
    // A command held back on screen cannot become runnable behind that review, even if
    // another instance removed a protection. The executor also checks current protections.
    let (picked, mut held) = c.shown_as_runnable(picked);
    let community: Option<Vec<_>> = picked.iter().filter_map(|(_, f)| match &f.source {
        Source::Rule(id) if sprawl_advisor::community::is_community(id) => Some(id),
        _ => None,
    }).map(|id| sprawl_advisor::cleaners::part_of(&a.report.catalogue, id).map(|(def, _)| def)).collect();
    if community.is_none_or(|defs| !defs.is_empty() && !world.community_current(&defs)) {
        c.close_review();
        return Err(Refusal::Owed);
    }
    let needs_ok = picked.iter().any(|(_, f)| f.risk >= Risk::Orange);
    if needs_ok && !c.own_ok() {
        return Err(Refusal::OwnConsent);
    }
    // a tool command from the user's own folders, as administrator: allowed in Settings, asked
    // once; refused, the executor holds it back with the reason
    let mut said = None;
    let risky = picked.iter().any(|(_, f)| matches!(clean::action(f), Some((Action::Tool { command }, _)) if world.elevated_risk(&command).is_some()));
    if risky {
        if let Err(why) = world.admin_allows() {
            said = Some(why);
        }
    }
    let never = sprawl_advisor::safety::Never::default_list();
    // what the run leaves: anything new since the scan began, and what the user keeps
    let mut spare = spare(a, h.memory);
    if let Err(e) = world.refresh_keeps(&mut spare.keep) {
        return Err(Refusal::Keeps(e));
    }
    *h.procs = Some((Instant::now(), world.procs()));
    if remember_usual(a, h.memory, &picked.iter().map(|(_, f)| f.clone()).collect::<Vec<_>>()) {
        *h.memory_changed = true;
    }
    let procs = h.procs.clone().map(|(_, p)| p);
    // of the privacy parts, only what the review showed as runnable, a registry part only with
    // the values it showed
    let (privacy, privacy_held, bound) = privacy_to_run(privacy, shown, world);
    held.extend(privacy_held);
    // the privacy sets after the rest, checked the same way (their own set checks inside); the
    // plan is the reviewed selection's, with the consented Recycle Bin setting, and a database
    // edit runs only as the confirmation on screen showed it ([`Cleanup::edit_ceiling`])
    let sel = c.selection(bin_on);
    let mut plan = c.plan_run(picked.into_iter().map(|(_, f)| f).chain(privacy), &mut held, &t, &never, &spare, &sel, |f| part_gate(a, f), |f| app_open(a, procs.as_ref(), f));
    if plan.items().is_empty() {
        return Err(Refusal::NothingPassed(held));
    }
    // each privacy part bound, on its own work item, to what the review showed of it: the
    // worker holds it whole when what it opens differs (a part not bound runs nothing)
    plan.bind_privacy(&bound);
    world.bind_scan_volumes(&mut plan, a.volumes).map_err(Refusal::Volume)?;
    let paths = plan.items().iter().map(|it| it.path.to_string_lossy().trim_end_matches('\\').to_lowercase()).collect();
    Ok(Prepared { plan, held, spare, started: Started { said, paths } })
}

/// A run [`prepare`] made, not started: the plan (each privacy part bound to what its review
/// showed), what it holds back, what it leaves, and what [`start`] hands back.
pub struct Prepared {
    pub plan: sprawl_shell::cleanup_logic::PlannedRun,
    pub held: Vec<String>,
    pub spare: Spare,
    pub started: Started,
}

/// One ticked privacy part as the review shows it (1.0.16's `privacy_review_xaml`).
pub struct PrivacyRow {
    pub title: String,
    pub risk: Risk,
    /// What it removes, in the part's own words.
    pub cost: &'static str,
    /// A registry part: how many values would go.
    pub values: Option<usize>,
    /// Its exact files (the executor's own preview), with their sizes.
    pub files: Vec<(PathBuf, u64)>,
    /// Rows a database edit would take out.
    pub rows: u64,
    /// The review holds it back (its files couldn't be read when it opened, or `held_why`): it
    /// doesn't run.
    pub held: bool,
    /// Why it is held, when that can be said plainly (a browser that didn't close cleanly).
    pub held_why: Option<String>,
    /// A database's side files beside it, with their lengths: named, since they are copied with
    /// it and SQLite may remove them.
    pub sides: Vec<(PathBuf, u64)>,
    /// A registry part (it removes values, not files).
    pub registry: bool,
}

/// What the review shows, worked out as 1.0.16's `cleanup_review_xaml` works it out: the items
/// that would run grouped by what happens to them (the one that can't be undone first), what
/// the run will hold back with its reason, the privacy parts, the warnings, the boxes and the
/// button. The sheet draws exactly this, and what runs is exactly its `picked` and `privacy`.
pub struct Review {
    /// What would run, with its place in the list.
    pub picked: Vec<(usize, Finding)>,
    pub held: Vec<(Finding, String)>,
    /// The privacy parts that would run: only those the review showed as runnable (the tests
    /// hold it against what runs).
    #[cfg_attr(not(test), allow(dead_code))]
    pub privacy: Vec<Finding>,
    pub privacy_rows: Vec<PrivacyRow>,
    /// Each ticked database edit with the preview its row shows: what the confirmation's
    /// receipt is made from when the sheet is drawn ([`crate::flow_draw::sheet`],
    /// [`Cleanup::note_edit_review`]): an edit runs only as the sheet on screen showed it.
    pub edits: Vec<(Finding, Option<clean::Preview>)>,
    /// What `picked` frees, and whether that is "up to".
    pub bytes: u64,
    pub up_to: bool,
    pub title: String,
    pub lead: String,
    pub method: String,
    /// The groups in the review's order: what happens, its heading, and the indices into
    /// `picked`.
    pub groups: Vec<(sprawl_shell::cleanup_logic::Fate, String, Vec<usize>)>,
    /// "The scan is 3 hours old..."
    pub age: Option<String>,
    /// "<title>: what is in it now cannot be brought back afterwards."
    pub gone_warnings: Vec<String>,
    /// What the user keeps inside a ticked folder: it stays.
    pub kept: Vec<PathBuf>,
    /// Applications open that must be closed first, and those whose files in use are skipped.
    pub must: Vec<String>,
    pub warn: Vec<String>,
    /// Browsers open that hold a privacy part.
    pub privacy_open: Vec<String>,
    /// The "my own files" box is shown, and its words.
    pub own: bool,
    pub own_words: &'static str,
    /// The button is the red one, its words, and whether it may be pressed.
    pub danger: bool,
    pub button: String,
    pub can_run: bool,
}

/// What a review row says under its title, and the size it shows at the right (1.0.16's).
pub fn review_row(c: &Cleanup, f: &Finding, bin_on: bool) -> (String, String) {
    let what = sprawl_shell::advisor_findings::risk_words_for(f);
    let ai = if matches!(f.source, Source::Model(_)) { " \u{b7} suggested by the AI" } else { "" };
    let words = format!("{}{ai}", c.review_row_words(f, what, bin_on));
    let size = crate::listing::size;
    let right = match c.review_size(f, bin_on) {
        (b, true) => format!("up to {}", size(b)),
        (b, false) if f.estimate() => format!("{} now", size(b)),
        (b, false) => size(b),
    };
    (words, right)
}

/// The review of the ticks, as the sheet shows it. `procs`: the programs running, as last read;
/// `shown`: the privacy parts as the review read them when it opened ([`privacy_shown`]).
#[allow(clippy::too_many_arguments)]
pub fn review(c: &Cleanup, a: &Active, memory: &Memory, bin_on: bool, procs: Option<&Option<HashSet<String>>>, now: SystemTime, shown: &PrivacyShown) -> Review {
    use sprawl_shell::cleanup_logic::{
        final_action, goes_to_bin, kept_inside, lead_line, outcome, own_ok_words, review_is_danger, review_method, review_title, scan_age_words, Fate,
    };
    let size = crate::listing::size;
    let all = ticked(c, a);
    // what the run will hold back is shown with its reason, and not counted
    let (picked, held) = c.review_split(all, || memory.kept_paths(), bin_on);
    // a privacy part runs only as the review showed it when it opened; one it holds back says so
    let ticked_privacy = ticked_privacy(c, a);
    let runnable = |f: &Finding| shown.runnable(f);
    let privacy: Vec<Finding> = ticked_privacy.iter().filter(|f| runnable(f)).cloned().collect();
    let bytes: u64 = picked.iter().map(|(_, f)| c.review_size(f, bin_on).0).sum();
    let up_to = picked.iter().any(|(_, f)| c.review_size(f, bin_on).1);
    let own = picked.iter().any(|(_, f)| f.risk >= Risk::Orange);
    let outcomes: Vec<Fate> = picked.iter().map(|(_, f)| outcome(f, bin_on)).collect();
    // grouped by what will happen to each, the one that can't be undone first
    let mut order: Vec<usize> = (0..picked.len()).collect();
    order.sort_by_key(|&i| outcome(&picked[i].1, bin_on) as u8);
    let mut groups: Vec<(Fate, String, Vec<usize>)> = Vec::new();
    for i in order {
        let o = outcome(&picked[i].1, bin_on);
        match groups.last_mut() {
            Some(g) if g.0 == o => g.2.push(i),
            _ => groups.push((o, c.review_group_heading(o, &picked, bin_on, &|v| size(v)), vec![i])),
        }
    }
    let gone_warnings = picked
        .iter()
        .filter(|(_, f)| sprawl_shell::advisor_findings::gone_for_good(f) && !goes_to_bin(f, bin_on))
        .map(|(_, f)| format!("{}: what is in it now cannot be brought back afterwards.", f.title))
        .collect();
    let kept = kept_inside(memory.kept_paths(), &picked);
    // an open application: a part that must have it closed stays, the rest skip what it holds
    let (mut must, mut warn): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for (_, f) in &picked {
        match app_open(a, procs, f) {
            Some((app, Closed::Must)) if !must.contains(&app) => must.push(app),
            Some((app, Closed::Warn)) if !warn.contains(&app) => warn.push(app),
            _ => {}
        }
    }
    // the privacy parts: each with what it removes and its exact files, as read when the review
    // opened
    let mut privacy_rows = Vec::new();
    let mut edits = Vec::new();
    let mut privacy_open: Vec<String> = Vec::new();
    for f in &ticked_privacy {
        let browser = match &f.source {
            Source::Rule(id) => sprawl_advisor::privacy::part(id),
            _ => None,
        };
        let reg = match &f.source {
            Source::Rule(id) => sprawl_advisor::regclean::part(id),
            _ => None,
        };
        let part = shown.parts.get(&key(&f.path));
        if matches!(f.action, Some(Action::Edit { .. })) {
            edits.push((f.clone(), part.and_then(|p| p.preview.clone())));
        }
        if let Some((app, _)) = app_open(a, procs, f) {
            let short = browser.map_or(app.as_str(), |p| p.browser().short).to_string();
            if !privacy_open.contains(&short) {
                privacy_open.push(short);
            }
        }
        privacy_rows.push(PrivacyRow {
            title: f.title.clone(),
            risk: f.risk,
            cost: browser.map_or_else(|| reg.map_or("", |p| p.cost), |p| p.cost),
            // the values the review read (the removal is bound to exactly those), not the report's
            values: reg.and(part.and_then(|p| p.values)).map(|(n, _)| n),
            files: part.map(|p| p.files.clone()).unwrap_or_default(),
            rows: part.map_or(0, |p| p.rows),
            held: !runnable(f),
            held_why: part.and_then(ShownPart::held).map(str::to_string),
            sides: part.map(|p| p.sides().to_vec()).unwrap_or_default(),
            registry: reg.is_some(),
        });
    }
    Review {
        title: review_title(&picked, privacy.len(), bytes, up_to, &|v| size(v)),
        // 1.0.16's: the privacy items alone still say they are deleted without the Recycle Bin
        lead: lead_line(&outcomes, privacy.len()),
        method: if picked.is_empty() { String::new() } else { review_method(&picked, a.began) },
        age: scan_age_words(a.began, now),
        own_words: own_ok_words(&picked, bin_on),
        danger: review_is_danger(&outcomes, privacy.len()),
        button: final_action(&outcomes, privacy.len()),
        can_run: c.review_can_run(picked.len(), privacy.len(), own),
        groups,
        gone_warnings,
        kept,
        must,
        warn,
        privacy_open,
        own,
        bytes,
        up_to,
        privacy_rows,
        edits,
        picked,
        held,
        privacy,
    }
}

/// What a press on the flow's pieces asks of the page.
#[derive(Debug, Default, PartialEq)]
pub struct Acted {
    /// The memory changed (the usual ticks) and is to be saved.
    pub save_memory: bool,
    /// The report is made again: the rules changed since it was made.
    pub again: bool,
    /// The clean-up started: the page keeps the window awake while it runs.
    pub started: bool,
    /// The paths the started run takes (lower case): the window does not count the folder
    /// changes they make as changes from outside.
    pub own: Vec<String>,
}

/// A press on the review sheet, the run's bar or the result (1.0.16's AdvReviewBack, AdvOwnOk,
/// AdvPrivOk, AdvClCheck, AdvCleanNow, AdvCleanStop, AdvCleanedOk, AdvCleanLog, AdvCleanCopy).
/// The clean-up starts only from [`FlowHit::Run`], the sheet's red button.
pub fn act(c: &mut Cleanup, flow: &mut FlowState, hit: crate::flow_draw::FlowHit, a: Option<&Active>, h: Hold, world: &dyn World) -> Acted {
    use crate::flow_draw::FlowHit;
    let mut out = Acted::default();
    match hit {
        FlowHit::Back => {
            c.leave_review();
            flow.said = None;
        }
        FlowHit::OwnOk => c.toggle_own_ok(),
        FlowHit::PrivacyOk => c.toggle_privacy_ok(),
        FlowHit::CheckAgain | FlowHit::CheckPrivacyAgain => *h.procs = Some((Instant::now(), world.procs())),
        FlowHit::Run => {
            if !c.is_reviewing() {
                return out;
            }
            let memory_changed = &mut *h.memory_changed;
            let hold = Hold { memory: h.memory, memory_error: h.memory_error, recycle_on: h.recycle_on, procs: h.procs, busy: h.busy, memory_changed };
            match start(c, a, hold, &flow.privacy_shown, world) {
                Ok(s) => {
                    flow.started();
                    flow.said = s.said;
                    out.started = true;
                    out.own = s.paths;
                }
                Err(why) => {
                    out.again = why == Refusal::Owed;
                    flow.said = why.words();
                    // the sheet at its end: what was said is by the button (a long message at
                    // the end of what scrolls), with the boxes it may name
                    flow.sheet_scroll = 1.0e6;
                }
            }
            out.save_memory = *h.memory_changed;
        }
        FlowHit::Stop => {
            stop(c);
            flow.stop_pressed = c.running().is_some();
        }
        FlowHit::Dismiss => {
            c.set_done(None);
            flow.lines.clear();
            flow.said = None;
        }
        FlowHit::Log => {
            // this run's own record (one file per run); a record that is gone or a Notepad that
            // won't start is said, not ignored (Astra R11)
            let log = c.done().and_then(|d| d.log.clone()).and_then(Result::ok);
            flow.said = match log {
                Some(p) if p.is_file() => open_log(&p).err().map(|e| format!("Notepad couldn't open the clean-up's record ({e}). It is at {}.", p.display())),
                Some(p) => Some(format!("The clean-up's record is no longer at {}.", p.display())),
                None => Some("This clean-up has no record to open.".to_string()),
            };
        }
        FlowHit::Copy => {
            let summary = c.done().map(|d| d.summary.clone()).unwrap_or_default();
            flow.said = Some(if mdshared_ui::platform::set_clipboard_text(&summary) { "The clean-up's summary is on the clipboard.".into() } else { "Couldn't put the summary on the clipboard.".into() });
        }
        FlowHit::RegBack(id) => {
            // 1.0.16's `registry_restore`: not while anything else runs, and a picture's run
            // writes nothing
            if c.running().is_some() || h.busy || world.read_only() {
                return out;
            }
            // the record by its backup and part, never by its place; one put back already acts
            // on nothing (its row shows no button)
            let Some(rec) = c.done().and_then(|d| d.registry.iter().find(|r| reg_id(r) == id && !d.put_back(r))).cloned() else { return out };
            let restore = flow.restore_with.unwrap_or(sprawl_advisor::regclean::restore);
            // a second guard: the rest of this pointer sequence puts nothing back
            flow.put_back_at = Some(Instant::now());
            // bound to the record this row shows: a record that grew since writes nothing
            // said under the registry rows, never above them (round 9: nothing moves under a
            // Put back)
            let said = match restore(&rec.backup, Some(&rec.part), &rec.record) {
                // nothing written: the part keeps its row and its Put back, and nothing was
                // changed for the reports to read again
                Ok(r) if r.wrote_nothing() => r.words(&rec.title),
                Ok(r) => {
                    // the row stays where it is, its button replaced by a plain line: no other
                    // part's button moves under the pointer. A part that left some values (written
                    // over since) is not done: it keeps its button, and says what stayed
                    if r.finished() {
                        if let Some(d) = c.done_mut() {
                            d.mark_put_back(&rec);
                        }
                    }
                    // both tabs' reports read again, so their registry counts match what is back
                    flow.remake_advisor = true;
                    flow.remake_cleaners = true;
                    // only what the clean-up removed, never over a value written since: what stayed
                    // is said
                    r.words(&rec.title)
                }
                Err(e) => format!("The backup couldn't be put back: {e}"),
            };
            if let Some(d) = c.done_mut() {
                d.say_registry(said);
            }
        }
        FlowHit::PrivacyAgain => {
            // 1.0.16's AdvPvAgain: the result closed, the browsers read now, the review again
            c.set_done(None);
            flow.lines.clear();
            flow.said = None;
            *h.procs = Some((Instant::now(), world.procs()));
            if let Some(a) = a {
                // the review opened as Review opens it (the protected setting loaded first, the
                // programs read, the "up to" items counted; rules owed make the report again)
                if !ticked_privacy(c, a).is_empty() {
                    // (a run that writes nothing reads nothing of the disk for its figures)
                    match open_review(c, a, h.memory, h.procs, world, !world.read_only()) {
                        Opened::Review => {
                            let origin = flow.origin.unwrap_or(Origin::Cleaners);
                            let shown = privacy_shown(c, a, h.memory, world);
                            flow.opened(origin, &a.tree.root_path, shown);
                        }
                        Opened::Owed => {
                            out.again = true;
                            flow.said = Some(OWED.into());
                        }
                        Opened::Nothing => {}
                    }
                }
            }
        }
        FlowHit::ScanAgain | FlowHit::Card | FlowHit::SheetBar => {}
    }
    out
}

/// A registry record's identity for its Put back: its backup file and its part.
pub fn reg_id(r: &sprawl_advisor::regclean::Done) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    r.backup.hash(&mut h);
    r.part.hash(&mut h);
    h.finish()
}

/// Open a run's record in Notepad, from the Windows folder (not whatever `notepad.exe` the search
/// path finds first), as 1.0.16 does.
pub fn open_log(p: &std::path::Path) -> std::io::Result<()> {
    let win = std::env::var_os("SystemRoot").map(PathBuf::from).ok_or_else(|| std::io::Error::other("the Windows folder is unknown"))?;
    let notepad = win.join("notepad.exe");
    let notepad = if notepad.is_file() { notepad } else { win.join("System32").join("notepad.exe") };
    std::process::Command::new(notepad).arg(p).spawn().map(|_| ())
}

/// Stop pressed: nothing after the item in hand starts.
pub fn stop(c: &mut Cleanup) {
    if let Some(r) = c.running_mut() {
        r.request_stop();
    }
}

/// A clean-up that ended, for the window: what each item's folder holds now (None: gone), to
/// bring the scan up to date, and each item's last line for the result's pane.
pub struct Ended {
    pub rescans: Vec<(PathBuf, Option<Tree>)>,
    pub lines: Vec<ItemLine>,
}

/// How an item of a run shows: a mark, its title and its state, in 1.0.16's words.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemLine {
    pub title: String,
    pub mark: Mark,
    pub state: String,
    pub fate: sprawl_shell::cleanup_logic::Fate,
    pub privacy: bool,
    /// What it freed, and what it sent to the Recycle Bin.
    pub freed: u64,
    pub recycled: u64,
}

/// An item's mark: waiting, running (a turning ring), done well, done with something to say.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Waiting,
    Running,
    Good,
    Warn,
}

/// A finished compress's line: what it saved, and what it left (1.0.16's `compress_label`).
fn compress_line(o: &clean::Outcome) -> (Mark, String) {
    use sprawl_shell::cleanup_logic::succeeded;
    let saved = crate::listing::size(o.freed);
    let Some(c) = &o.compress else {
        return (Mark::Warn, "Not compressed; nothing changed".to_string());
    };
    let busy = if c.in_use > 0 { format!("; {} in use left as {} {}", sprawl_shell::format::plural(c.in_use as u64, "file"), if c.in_use == 1 { "it" } else { "they" }, if c.in_use == 1 { "was" } else { "were" }) } else { String::new() };
    match (succeeded(o), c.compressed) {
        (true, 0) if c.already > 0 => (Mark::Good, "Already compressed".to_string()),
        (true, 0) => (Mark::Good, format!("Nothing to compress{busy}")),
        (true, n) => (Mark::Good, format!("Compressed {}, saved {saved}{busy}", sprawl_shell::format::plural(n as u64, "file"))),
        (false, _) if o.stopped => (Mark::Warn, format!("Stopped part way: saved {saved}")),
        (false, _) => (Mark::Warn, format!("Saved {saved}; some files couldn't be compressed")),
    }
}

/// An item's line as 1.0.16's running panel writes it (its `cleanup_status_xaml`).
pub fn item_line(it: &sprawl_shell::cleanup_logic::Item) -> ItemLine {
    use sprawl_shell::cleanup_logic::{running_label, succeeded, Fate, ItemState};
    let size = crate::listing::size;
    let (mark, state) = match &it.state {
        ItemState::Waiting => (Mark::Waiting, "Waiting".to_string()),
        ItemState::Running(_) if it.privacy => (Mark::Running, "Removing...".to_string()),
        ItemState::Done(o) if it.privacy && it.rule.as_deref().is_some_and(sprawl_advisor::regclean::is_id) && o.registry.as_ref().is_none_or(|r| r.removed == 0) => (Mark::Warn, "Nothing was removed".to_string()),
        ItemState::Done(o) if it.privacy && o.problems.is_empty() && (o.edited.is_some() || o.files > 0 || o.registry.as_ref().is_some_and(|r| r.removed > 0)) => (Mark::Good, "Removed".to_string()),
        ItemState::Done(o) if it.privacy && o.registry.as_ref().is_some_and(|r| r.removed > 0) => {
            let n = o.registry.as_ref().map_or(0, |r| r.removed);
            (Mark::Warn, format!("{n} {} removed; some couldn't go", if n == 1 { "value" } else { "values" }))
        }
        ItemState::Done(_) if it.privacy => (Mark::Warn, "Held back: nothing was changed".to_string()),
        ItemState::Running(f) => (Mark::Running, running_label(it, *f)),
        ItemState::Done(o) if it.fate == Fate::Compress => compress_line(o),
        ItemState::Done(o) if o.tool_unconfirmed => (Mark::Warn, "Windows hasn't confirmed the tool stopped".to_string()),
        ItemState::Done(o) if it.recycle && o.problems.is_empty() => (Mark::Good, format!("{} to the Recycle Bin", size(o.recycled))),
        ItemState::Done(o) if it.recycle => (Mark::Warn, format!("{} to the Recycle Bin; some couldn't go", size(o.recycled))),
        ItemState::Done(o) if o.saving_unknown && succeeded(o) => (Mark::Good, "Done; the saving couldn't be measured".to_string()),
        ItemState::Done(o) if o.problems.is_empty() => (Mark::Good, format!("Freed {}", size(o.freed))),
        ItemState::Done(o) => (Mark::Warn, format!("Freed {}; some couldn't go", size(o.freed))),
    };
    let (freed, recycled) = match &it.state {
        ItemState::Done(o) => (o.freed, o.recycled),
        _ => (0, 0),
    };
    ItemLine { title: it.title.clone(), mark, state, fate: it.fate, privacy: it.privacy, freed, recycled }
}

/// Which page a review and its clean-up are for: the report on that page's screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Advisor,
    Cleaners,
}

/// The flow's own state besides the ticks (which are the shared [`Cleanup`]'s): what the pages
/// draw of the review, the run and the result. Kept with the ticks, so both pages draw the same.
#[derive(Default)]
pub struct FlowState {
    /// The page whose report the review or the clean-up is for.
    pub origin: Option<Origin>,
    /// The flow's last message (1.0.16's `adv_say`).
    pub said: Option<String>,
    /// The review sheet's list, scrolled.
    pub sheet_scroll: f32,
    /// The drive's size and free space when the review opened, and its letter ("C:").
    pub free: Option<(u64, u64)>,
    free_read: Option<SpaceRead>,
    pub drive: String,
    /// The root of the tree the review is of (its drive's free space is read after the run).
    pub root: Option<PathBuf>,
    /// When the run started and ended, and Stop pressed.
    pub started_at: Option<SystemTime>,
    pub ended_at: Option<SystemTime>,
    pub stop_pressed: bool,
    /// The run's items as they ended, for the result's pane.
    pub lines: Vec<ItemLine>,
    /// The drive's free space after the run.
    pub free_after: Option<u64>,
    free_after_read: Option<SpaceRead>,
    /// What each cleaned item's folder holds now, for the window to put into the scan.
    pub rescans: Vec<(PathBuf, Option<Tree>)>,
    /// Another file operation runs (an uncompress, the Advisor's Remembered): no clean-up
    /// starts meanwhile (1.0.16's `file_op`).
    pub file_op: bool,
    /// Bumped each time the review opens: the red button acts only on a press that began on
    /// the sheet of this generation, as drawn.
    pub sheet_gen: u64,
    /// The review just opened: the rest of the click sequence that opened it (a double-click's
    /// second press) is swallowed, until a single click.
    pub swallow: bool,
    pub confirm: crate::theme_style::ConfirmArm,
    /// The scan on screen by the window's scan generation (from the window, on each draw and
    /// event), and the scan the running or last clean-up ran on: its rescans go only into that
    /// scan (never a time: two scans can share one).
    pub window_scan: u64,
    pub run_scan: Option<u64>,
    /// Put back wrote registry values back: each page's report is made again (the Advisor's,
    /// the Cleaners tab's), a read in flight read again.
    pub remake_advisor: bool,
    pub remake_cleaners: bool,
    /// The privacy parts as the open review read them: what the sheet shows of them, and all a
    /// press on its red button may run of them.
    pub privacy_shown: PrivacyShown,
    /// The Keep list a run's worker would load, as last read: what the counts are held to on
    /// each poll ([`poll`]).
    pub keeps: WorkerKeeps,
    /// A count is owed and the page whose report the ticks are bound to is to make it
    /// ([`Polled::recount`], [`recount`]).
    pub recount_owed: bool,
    /// A row action (Put back, the Advisor's Forget) changed the rows under the pointer: the
    /// rest of its click sequence is swallowed ([`row_press`](Self::row_press)).
    pub rows_moved: bool,
    /// When a Put back last acted (wrote, or said why not): what it says above the rows moves
    /// them, so the rest of its pointer sequence is swallowed by every Put back button
    /// ([`put_back_press`](Self::put_back_press)).
    pub put_back_at: Option<Instant>,
    /// Put back's restore: [`sprawl_advisor::regclean::restore`], a test's stand-in in a test
    /// (a test never writes the registry).
    pub restore_with: Option<Restore>,
}

/// Put back's restore: a backup, the part it must name and the record the row showed, and
/// what it wrote and left.
pub type Restore = fn(&std::path::Path, Option<&str>, &sprawl_advisor::regclean::BackupRecord) -> Result<sprawl_advisor::regclean::Restored, String>;

type SpaceRead = Receiver<Option<(u64, u64)>>;

fn read_space(root: &Path) -> Option<SpaceRead> {
    let root = root.to_path_buf();
    let (tx, rx) = channel();
    std::thread::Builder::new().spawn(move || {
        let _ = tx.send(sprawl_advisor::hidden::free_space(&root));
        crate::views_body::wake();
    }).ok()?;
    Some(rx)
}

fn take_space(read: &mut Option<SpaceRead>) -> Option<(u64, u64)> {
    let got = match read.as_ref()?.try_recv() {
        Err(TryRecvError::Empty) => return None,
        got => got.ok().flatten(),
    };
    *read = None;
    got
}

impl FlowState {
    /// The review opened for `origin`'s report of the tree rooted at `root`, its privacy parts
    /// read as `shown` ([`privacy_shown`]).
    pub fn opened(&mut self, origin: Origin, root: &std::path::Path, shown: PrivacyShown) {
        self.privacy_shown = shown;
        self.sheet_gen = self.sheet_gen.wrapping_add(1);
        self.swallow = true;
        self.confirm = Default::default();
        self.origin = Some(origin);
        self.said = None;
        self.sheet_scroll = 0.0;
        self.drive = drive_of(root);
        self.free = None;
        self.free_read = read_space(root);
        self.root = Some(root.to_path_buf());
    }

    pub fn poll_space(&mut self, review: bool, done: bool) -> bool {
        if !review { self.free_read = None; }
        if !done { self.free_after_read = None; }
        let free = take_space(&mut self.free_read);
        let after = take_space(&mut self.free_after_read).map(|(_, free)| free);
        self.free = free.or(self.free);
        self.free_after = after.or(self.free_after);
        free.is_some() || after.is_some()
    }

    /// A left press on the open sheet, `clicks` its click count, `drawn` the sheet's generation
    /// as last drawn: the generation it may arm for, or None when it is swallowed (the rest of
    /// the click sequence that opened the review, a press before the sheet was drawn).
    /// Back can arm as soon as this sheet has been drawn.
    pub fn sheet_press(&mut self, clicks: u32, drawn: Option<u64>, back: bool) -> Option<u64> {
        if !self.sheet_accepts_press(drawn, back) {
            return None;
        }
        let swallowing = self.swallow;
        // a single click ends the sequence that opened it
        if clicks < 2 && self.confirm.allows(false) {
            self.swallow = false;
        }
        if clicks >= 2 && swallowing && !back {
            return None;
        }
        Some(self.sheet_gen)
    }

    pub fn sheet_accepts_press(&self, drawn: Option<u64>, back: bool) -> bool {
        drawn == Some(self.sheet_gen) && self.confirm.allows(back)
    }

    /// A left press on a page (outside the sheet), `clicks` its click count: true when it is
    /// swallowed, being the rest of a click sequence whose press changed the rows (one press,
    /// one row action). A single click ends the sequence.
    /// A left press at `now` on a Put back button, `clicks` its click count: true when it is
    /// swallowed with its release, decided at the press: one that starts within the double-click
    /// time of a Put back that acted, or the second click of a sequence after one. A single
    /// click after that time ends it and acts.
    pub fn put_back_press(&mut self, clicks: u32, now: Instant) -> bool {
        let Some(at) = self.put_back_at else { return false };
        if clicks >= 2 || now.saturating_duration_since(at) < mdshared_ui::platform::double_click_time() {
            return true;
        }
        self.put_back_at = None;
        false
    }

    pub fn row_press(&mut self, clicks: u32) -> bool {
        if clicks < 2 {
            self.rows_moved = false;
        }
        clicks >= 2 && self.rows_moved
    }

    /// The red button's release acts only for a press that began on this sheet as drawn.
    pub fn run_release_ok(&self, pressed: Option<u64>) -> bool {
        pressed == Some(self.sheet_gen)
    }

    /// The run started.
    pub fn started(&mut self) {
        self.run_scan = Some(self.window_scan);
        self.started_at = Some(SystemTime::now());
        self.ended_at = None;
        self.stop_pressed = false;
        self.lines.clear();
        self.free_after = None;
        self.free_after_read = None;
    }

    /// The run ended: its lines kept, its rescans for the window, the drive's free space read.
    pub fn ended(&mut self, e: Ended, root: Option<&std::path::Path>) {
        self.ended_at = Some(SystemTime::now());
        self.lines = e.lines;
        self.rescans.extend(e.rescans);
        self.free_after = None;
        self.free_after_read = root.and_then(read_space);
    }
}

/// "C:" for a path on drive C (what the review's free-space line names), else the path's root.
pub fn drive_of(p: &std::path::Path) -> String {
    let s = p.to_string_lossy();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    match s.get(..2) {
        Some(d) if d.ends_with(':') => d.to_uppercase(),
        _ => s.split('\\').take(4).collect::<Vec<_>>().join("\\"),
    }
}

/// What [`poll`] saw.
#[derive(Default)]
pub struct Polled {
    /// Something on screen changed.
    pub redraw: bool,
    /// The run is over and tallied (its result is [`Cleanup::done`]); the memory is to be saved.
    pub ended: Option<Ended>,
    /// A count was asked for while the last one went ([`Cleanup::owe_recount`]): the page whose
    /// report the ticks are bound to counts again ([`recount`]).
    pub recount: bool,
}

/// The ticks are bound to `a`'s report (its tree and findings, as [`sync`] bound them).
pub fn bound(c: &Cleanup, a: &Active) -> bool {
    c.bound_to(Some(a.tree.clone()), Some((&a.report.findings[..], &a.report.privacy[..], &a.report.catalogue[..])))
}

/// A count owed ([`Polled::recount`]), made for `a` when the ticks are bound to its report:
/// true when it was made here.
pub fn recount(c: &mut Cleanup, a: &Active, memory: &Memory, world: &dyn World) -> bool {
    if !bound(c, a) {
        return false;
    }
    measure(c, a, memory, world);
    true
}

/// Progress from the clean-up's worker and the review's counts (1.0.16's `cleanup_poll`); at
/// the end the run is tallied (1.0.16's `cleanup_finish`): its record written, what it did
/// remembered in `memory`, what ran unticked. Each poll holds the counts to the Keep list the
/// run's worker would load now (`keeps`, read again only when the saved file's time or size
/// changed): a Keep added since a count, here or in another window, makes it "up to" again.
pub fn poll(c: &mut Cleanup, memory: &mut Memory, keeps: &mut WorkerKeeps, world: &dyn World) -> Polled {
    let mut out = Polled::default();
    if let Some((any, done)) = c.poll_measured() {
        out.redraw |= any || done;
    }
    let gen = c.gen();
    match keeps.now(memory.kept_paths(), world.saved_keeps(), |k| world.count_keeps(k)) {
        Ok(k) => c.set_keeps(&k),
        Err(_) => c.keeps_unreadable(),
    }
    out.redraw |= c.gen() != gen;
    // a count asked for while the last one went, of the selection as it is now
    out.recount = c.recount_due();
    let Some(run) = c.running_mut() else { return out };
    let polled = run.poll();
    out.redraw |= polled.redraw || !polled.labels.is_empty();
    if polled.ended {
        let Some(run) = c.take_running() else { return out };
        let done = run.tally(c, memory);
        c.set_done(Some(done));
        // (only the items that started: a stopped batch's waiting ones stay ticked)
        c.untick_started(run.items());
        let lines = run.items().iter().map(item_line).collect();
        out.ended = Some(Ended { rescans: run.into_rescans(), lines });
        out.redraw = true;
    }
    out
}

#[cfg(test)]
pub(crate) mod tests;
