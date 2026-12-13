//! The clean-up flow's tests: each of `start`'s gates (a test per gate that fails when the gate
//! is skipped), their order, nothing running before the press, receipts only, and a real
//! clean-up, which only ever runs on a fixture profile in a child process of its own (its
//! USERPROFILE, APPDATA, LOCALAPPDATA, SystemDrive and scan root all inside the fixture).

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use sprawl_advisor::clean::Action;
use sprawl_advisor::memory::Memory;
use sprawl_advisor::{Finding, Remedy, Risk, RulePack, Source};
use sprawl_core::{Node, ScanMethod, Tree};
use sprawl_shell::advisor_report::Report;
use sprawl_shell::cleanup_logic::{key, Cleanup};

use super::*;

/// A stand-in for Windows and Settings: every answer is the test's, and what was asked is noted
/// in order.
pub(crate) struct Fake {
    pub(crate) read_only: bool,
    pub(crate) privacy: bool,
    pub(crate) risky: bool,
    pub(crate) admin: Result<(), String>,
    pub(crate) keeps: Result<(), String>,
    pub(crate) asked: RefCell<Vec<&'static str>>,
    /// A privacy part's files as the executor's preview reads them now (None: unreadable).
    pub(crate) preview: RefCell<Option<Vec<(PathBuf, u64)>>>,
    /// The whole preview, when a test gives one (rows, why it is held, side files): it is
    /// what the executor's preview reads then, in place of `preview`.
    pub(crate) full: RefCell<Option<sprawl_advisor::clean::Preview>>,
    /// The selections the privacy previews were read in, their Recycle Bin setting each.
    pub(crate) read_in: RefCell<Vec<bool>>,
    /// For each privacy preview read: whether its selection had a Keep list to read it with.
    pub(crate) keep_known: RefCell<Vec<bool>>,
    /// A registry part's values now (count, fingerprint).
    pub(crate) values: RefCell<Option<(usize, u64)>>,
    /// Kept on disk since (the Keep list read again finds them).
    pub(crate) kept: Vec<PathBuf>,
    /// The saved memory file's time and size, as the counts' Keep list looks at them.
    pub(crate) stamp: sprawl_shell::cleanup_logic::SavedStamp,
    /// Each read of the Keep list, with the thread it was made on (a count's worker reads it,
    /// never the window's thread).
    pub(crate) reads: std::sync::Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>,
    pub(crate) community: Option<(crate::community_downloads::Preferences, Memory, Vec<sprawl_advisor::cleaners::CleanerDef>)>,
}

impl Default for Fake {
    fn default() -> Self {
        Fake {
            read_only: false,
            privacy: true,
            risky: false,
            admin: Ok(()),
            keeps: Ok(()),
            asked: RefCell::new(Vec::new()),
            preview: RefCell::new(Some(vec![(nowhere().join("Cookies"), 4096)])),
            full: RefCell::new(None),
            read_in: RefCell::new(Vec::new()),
            keep_known: RefCell::new(Vec::new()),
            values: RefCell::new(Some((2, 0xA11CE))),
            kept: Vec::new(),
            stamp: None,
            reads: Default::default(),
            community: None,
        }
    }
}

impl World for Fake {
    fn read_only(&self) -> bool {
        self.read_only
    }
    fn bind_scan_volumes(&self, plan: &mut sprawl_shell::cleanup_logic::PlannedRun, volumes: &[sprawl_shell::drives::VolumeStamp]) -> Result<(), String> {
        if volumes.is_empty() { return Ok(()); }
        plan.bind_scan_volumes(volumes, sprawl_shell::drives::volume_stamp)
    }
    fn privacy_setting_on(&self) -> bool {
        self.asked.borrow_mut().push("privacy");
        self.privacy
    }
    fn community_current(&self, reviewed: &[&sprawl_advisor::cleaners::CleanerDef]) -> bool {
        self.asked.borrow_mut().push("community");
        self.community.as_ref().is_some_and(|(prefs, memory, defs)| crate::community_downloads::selection_current(*prefs, memory, reviewed, defs))
    }
    fn elevated_risk(&self, _command: &str) -> Option<String> {
        self.risky.then(|| "a program in a folder you can change".to_string())
    }
    fn admin_allows(&self) -> Result<(), String> {
        self.asked.borrow_mut().push("admin");
        self.admin.clone()
    }
    fn refresh_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String> {
        self.asked.borrow_mut().push("keeps");
        keep.extend(self.kept.iter().cloned());
        self.keeps.clone()
    }
    fn count_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String> {
        // the same list, read for the counts (not one of the press's gates)
        self.reads.lock().unwrap().push(std::thread::current().id());
        keep.extend(self.kept.iter().cloned());
        self.keeps.clone()
    }
    fn keeps_reader(&self) -> sprawl_shell::cleanup_logic::KeepsRead {
        let (kept, keeps, reads) = (self.kept.clone(), self.keeps.clone(), self.reads.clone());
        Box::new(move |keep: &mut Vec<PathBuf>| {
            reads.lock().unwrap().push(std::thread::current().id());
            keep.extend(kept);
            keeps
        })
    }
    fn saved_keeps(&self) -> sprawl_shell::cleanup_logic::SavedStamp {
        self.stamp
    }
    fn procs(&self) -> Option<HashSet<String>> {
        Some(HashSet::new())
    }
    fn load_user_tools(&self) {
        self.asked.borrow_mut().push("tools");
    }
    fn privacy_preview(&self, f: &Finding, sel: &sprawl_shell::cleanup_logic::Selection, _spare: &sprawl_advisor::clean::Spare) -> Option<sprawl_advisor::clean::Preview> {
        self.read_in.borrow_mut().push(sel.bin_on());
        self.keep_known.borrow_mut().push(sel.job(f).is_some());
        if let Some(p) = self.full.borrow().clone() {
            return Some(p);
        }
        self.preview.borrow().clone().map(|files| sprawl_advisor::clean::Preview { files: files.len() as u64, biggest: files, ..Default::default() })
    }
    fn registry_values(&self, _part: &str) -> Option<(usize, u64)> {
        *self.values.borrow()
    }
}

/// A folder that is not on this PC: a finding there is never in a tree a test makes, so the
/// checks run again at the press hold it back and nothing is touched.
fn nowhere() -> PathBuf {
    PathBuf::from(r"C:\sprawl-flow-test-nowhere\Users\Ada")
}

pub(crate) fn finding(rel: &str, risk: Risk, action: Action) -> Finding {
    let mut f = Finding {
        path: nowhere().join(rel),
        owner: None,
        bytes: 3 << 20,
        risk,
        remedy: Remedy::Delete,
        command: None,
        title: rel.to_string(),
        evidence: vec![],
        confidence: 1.0,
        source: Source::Rule(format!("test.{rel}")),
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

pub(crate) fn report(findings: Vec<Finding>, privacy: Vec<Finding>) -> Report {
    let n = findings.len();
    Report {
        facts: Arc::new(sprawl_advisor::facts::Facts::default()),
        tree: 1,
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
        catalogue: sprawl_advisor::cleaners::catalogue_with(&[RulePack::builtin()], false),
        presence: Vec::new(),
        list_min: Default::default(),
        privacy_on: !privacy.is_empty(),
        privacy_rows: Vec::new(),
        privacy,
        privacy_held: Vec::new(),
        registry_counts: Default::default(),
        findings,
    }
}

pub(crate) fn tree() -> Arc<Tree> {
    Arc::new(Tree { volumes: Vec::new(), root_path: nowhere(), nodes: vec![Node { is_dir: true, ..Default::default() }], errors: 0, method: ScanMethod::Walk })
}

/// A privacy part as the engine makes one (cookies of a Chrome profile).
pub(crate) fn privacy_finding() -> Finding {
    let path = nowhere().join(r"AppData\Local\Google\Chrome\User Data\Default\Network\Cookies");
    let mut f = finding("cookies", Risk::Amber, Action::Remove);
    f.path = path.clone();
    f.source = Source::Rule("privacy.chrome/cookies".into());
    f.set_action(Action::Set { part: "privacy.chrome/cookies".into(), files: vec![path] }, false);
    f
}

/// What a test holds: the ticks and the window's state.
pub(crate) struct Bench {
    pub(crate) c: Cleanup,
    tree: Arc<Tree>,
    report: Report,
    pub(crate) memory: Memory,
    memory_error: Option<String>,
    procs: crate::clean_flow::Seen,
    busy: bool,
    /// The privacy parts as the open review read them.
    pub(crate) shown: PrivacyShown,
}

impl Bench {
    pub(crate) fn new(findings: Vec<Finding>, privacy: Vec<Finding>) -> Bench {
        Bench::over(tree(), findings, privacy)
    }

    /// A bench whose scan is `tree` (a count finds its items as the scan saw them).
    pub(crate) fn over(tree: Arc<Tree>, findings: Vec<Finding>, privacy: Vec<Finding>) -> Bench {
        Bench { c: Cleanup::default(), tree, report: report(findings, privacy), memory: Memory::fresh(), memory_error: None, procs: None, busy: false, shown: PrivacyShown::default() }
    }

    pub(crate) fn active(&self) -> Active<'_> {
        Active { tree: &self.tree, volumes: &[], report: &self.report, began: SystemTime::now(), privacy_on: self.report.privacy_on, bin_on: true }
    }

    /// Everything ticked, the review opened as the sheet does, and drawn once (its receipts).
    pub(crate) fn review_all(&mut self) {
        self.review_all_in(&Fake::default());
    }

    /// [`review_all`](Self::review_all), the privacy parts read in `world`.
    pub(crate) fn review_all_in(&mut self, world: &Fake) {
        let keys: Vec<String> = self.report.findings.iter().map(|f| key(&f.path)).collect();
        self.c.tick_many(keys);
        for f in self.report.privacy.clone() {
            self.c.toggle_privacy(key(&f.path));
        }
        let a = Active { tree: &self.tree, volumes: &[], report: &self.report, began: SystemTime::now(), privacy_on: self.report.privacy_on, bin_on: true };
        sync(&mut self.c, Some(&a));
        let opened = open_review(&mut self.c, &a, &self.memory, &mut self.procs, world, true);
        assert_eq!(opened, Opened::Review);
        self.shown = privacy_shown(&self.c, &a, &self.memory, world);
        let _ = review(&self.c, &a, &self.memory, true, self.procs.as_ref().map(|(_, p)| p), SystemTime::now(), &self.shown);
    }

    fn press(&mut self, world: &dyn World) -> Result<Started, Refusal> {
        let a = Active { tree: &self.tree, volumes: &[], report: &self.report, began: SystemTime::now(), privacy_on: self.report.privacy_on, bin_on: true };
        let mut changed = false;
        let h = Hold { memory: &mut self.memory, memory_error: self.memory_error.as_deref(), recycle_on: true, procs: &mut self.procs, busy: self.busy, memory_changed: &mut changed };
        start(&mut self.c, Some(&a), h, &self.shown, world)
    }

    /// A press planned, every gate passed or not, nothing started.
    fn plan(&mut self, world: &dyn World) -> Result<Prepared, Refusal> {
        let a = Active { tree: &self.tree, volumes: &[], report: &self.report, began: SystemTime::now(), privacy_on: self.report.privacy_on, bin_on: true };
        let mut changed = false;
        let h = Hold { memory: &mut self.memory, memory_error: self.memory_error.as_deref(), recycle_on: true, procs: &mut self.procs, busy: self.busy, memory_changed: &mut changed };
        prepare(&mut self.c, Some(&a), h, &self.shown, world)
    }
}

fn cache() -> Finding {
    finding("cache", Risk::Green, Action::Clear { days: 0 })
}

fn mine() -> Finding {
    finding("mine", Risk::Orange, Action::Remove)
}

fn compress() -> Finding {
    finding("compress", Risk::Green, Action::Tool { command: format!("{}xpress16k \"{}\"", sprawl_advisor::remedies::COMPRESS, nowhere().join("compress").display()) })
}

#[test]
fn nothing_runs_before_the_press() {
    let mut b = Bench::new(vec![cache(), mine()], vec![]);
    b.review_all();
    assert!(b.c.is_reviewing());
    // ticks, the review, its consents and drawing it again run nothing
    b.c.toggle_own_ok();
    let a = b.active();
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    assert_eq!(r.picked.len(), 2);
    assert!(b.c.running().is_none() && b.c.done().is_none());
}

#[test]
fn gate_busy_refuses_a_picture_run_and_another_operation() {
    let mut b = Bench::new(vec![cache()], vec![]);
    b.review_all();
    assert_eq!(b.press(&Fake { read_only: true, ..Fake::default() }), Err(Refusal::Busy));
    b.busy = true;
    assert_eq!(b.press(&Fake::default()), Err(Refusal::Busy));
    assert!(b.c.running().is_none());
}

#[test]
fn gate_context_refuses_when_the_report_changed_since_the_review() {
    let mut b = Bench::new(vec![cache()], vec![]);
    b.review_all();
    // the same paths, but the report was made again: what was confirmed is not what is shown
    b.report = report(vec![finding("cache", Risk::Amber, Action::Clear { days: 0 })], vec![]);
    let r = b.press(&Fake::default());
    assert_eq!(r, Err(Refusal::Context));
    assert_eq!(r.unwrap_err().words().unwrap(), "The scan or cleanup actions changed. Review the current items and confirm again.");
}

#[test]
fn gate_context_refuses_when_the_ticks_changed_since_the_review() {
    let mut b = Bench::new(vec![cache(), mine()], vec![]);
    b.review_all();
    b.c.toggle(key(&b.report.findings[1].path));
    assert_eq!(b.press(&Fake::default()), Err(Refusal::Context));
}

#[test]
fn gate_owed_refuses_and_closes_the_review_when_the_rules_changed() {
    let mut b = Bench::new(vec![cache()], vec![]);
    b.review_all();
    b.memory.rules_gen = b.memory.rules_seen + 1;
    assert_eq!(b.press(&Fake::default()), Err(Refusal::Owed));
    assert!(!b.c.is_reviewing());
    assert_eq!(Refusal::Owed.words().as_deref(), Some(OWED));
}

#[test]
fn run_refuses_community_cleaners_changed_or_disabled_since_review() {
    let (cleaners, _) = sprawl_advisor::community::convert_winapp2("[A Cache]\nFileKey1=%LocalAppData%\\A\\Cache|*.*|RECURSE");
    let mut pack = RulePack::empty("Sample");
    pack.cleaners = cleaners;
    let defs = sprawl_advisor::cleaners::catalogue(&[pack]);
    let def = &defs[0];
    let mut f = finding("Cache", Risk::Amber, Action::Remove);
    f.source = Source::Rule(def.parts[0].rule.clone());
    let mut saved = Memory::fresh();
    saved.community_off = false;
    saved.community_on.insert(def.id.clone(), sprawl_advisor::community::fingerprint(&def.text));
    let prefs = crate::community_downloads::Preferences { choice: None, offline: true, days: 7 };
    assert!(crate::community_downloads::selection_current(prefs, &saved, &[def], &defs));
    let mut changed = defs.clone();
    changed[0].text.push('\n');
    let mut disabled = saved.clone();
    disabled.community_on.clear();
    let off = crate::community_downloads::Preferences { choice: Some(false), ..prefs };
    for (prefs, memory, current) in [(prefs, saved.clone(), changed), (prefs, disabled, defs.clone()), (prefs, saved.clone(), Vec::new()), (off, saved.clone(), defs.clone())] {
        let mut b = Bench::new(vec![f.clone()], vec![]);
        b.report.catalogue.extend(defs.clone());
        b.memory = saved.clone();
        b.review_all();
        let world = Fake { community: Some((prefs, memory, current)), ..Fake::default() };
        assert_eq!(b.press(&world), Err(Refusal::Owed));
        assert!(!b.c.is_reviewing());
        assert_eq!(*world.asked.borrow(), ["community"]);
    }
}

#[test]
fn gate_privacy_off_on_disk_drops_the_privacy_ticks() {
    let mut b = Bench::new(vec![cache()], vec![privacy_finding()]);
    b.review_all();
    b.c.toggle_privacy_ok();
    let r = b.press(&Fake { privacy: false, ..Fake::default() });
    assert_eq!(r, Err(Refusal::PrivacyOff));
    assert!(b.c.privacy_ticked().is_empty() && !b.c.privacy_ok());
    assert!(b.c.ticked().contains(&key(&b.report.findings[0].path)), "the space ticks stay");
}

#[test]
fn gate_nothing_ticked_says_nothing() {
    let mut b = Bench::new(vec![cache()], vec![]);
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: false, bin_on: true };
    sync(&mut b.c, Some(&a));
    assert_eq!(b.press(&Fake::default()), Err(Refusal::Nothing));
    assert_eq!(Refusal::Nothing.words(), None);
}

#[test]
fn gate_privacy_consent_is_asked_for() {
    let mut b = Bench::new(vec![], vec![privacy_finding()]);
    b.review_all();
    let r = b.press(&Fake::default());
    assert_eq!(r, Err(Refusal::PrivacyConsent));
    assert_eq!(r.unwrap_err().words().unwrap(), "Tick \"I understand what each of these removes\" first, or untick the privacy items.");
}

#[test]
fn gate_memory_unreadable_cleans_nothing() {
    let mut b = Bench::new(vec![cache()], vec![]);
    b.review_all();
    b.memory_error = Some("bad file".into());
    let r = b.press(&Fake::default());
    assert_eq!(r, Err(Refusal::Memory("bad file".into())));
    assert!(r.unwrap_err().words().unwrap().starts_with("Nothing was cleaned. What the Advisor remembers"));
}

#[test]
fn gate_own_consent_is_asked_for_the_users_own_files() {
    let mut b = Bench::new(vec![cache(), mine()], vec![]);
    b.review_all();
    let fake = Fake::default();
    let r = b.press(&fake);
    assert_eq!(r, Err(Refusal::OwnConsent));
    assert_eq!(r.unwrap_err().words().unwrap(), "Tick \"These are my own files and I want them gone\" first, or untick your own files.");
    assert!(!fake.asked.borrow().contains(&"keeps"), "nothing after the consent was asked");
}

#[test]
fn gate_admin_is_asked_for_a_risky_tool_after_the_consents_and_before_the_keep_list() {
    let mut b = Bench::new(vec![compress(), mine()], vec![]);
    b.review_all();
    // the consent missing: the administrator check is not reached
    let fake = Fake { risky: true, admin: Err("Not as administrator.".into()), keeps: Err("disk gone".into()), ..Fake::default() };
    assert_eq!(b.press(&fake), Err(Refusal::OwnConsent));
    assert!(!fake.asked.borrow().contains(&"admin"));
    // given: the check is asked, then the Keep list, in that order
    b.c.toggle_own_ok();
    let fake = Fake { risky: true, admin: Err("Not as administrator.".into()), keeps: Err("disk gone".into()), ..Fake::default() };
    assert_eq!(b.press(&fake), Err(Refusal::Keeps("disk gone".into())));
    assert_eq!(*fake.asked.borrow(), ["admin", "keeps"]);
    // no risky tool: no check
    let fake = Fake { keeps: Err("disk gone".into()), ..Fake::default() };
    assert_eq!(b.press(&fake), Err(Refusal::Keeps("disk gone".into())));
    assert_eq!(*fake.asked.borrow(), ["keeps"]);
}

#[test]
fn gate_keep_list_read_again_from_disk() {
    let mut b = Bench::new(vec![cache()], vec![]);
    b.review_all();
    let r = b.press(&Fake { keeps: Err("the file is locked".into()), ..Fake::default() });
    assert_eq!(r, Err(Refusal::Keeps("the file is locked".into())));
    assert_eq!(r.unwrap_err().words().unwrap(), "Nothing was cleaned: the file is locked. Try again.");
}

#[test]
fn the_checks_run_again_at_the_press_and_hold_back_what_no_longer_passes() {
    // every gate passes; the item is not in the scan, so plan_run's safety check holds it
    let mut b = Bench::new(vec![cache()], vec![]);
    b.review_all();
    match b.press(&Fake::default()) {
        Err(Refusal::NothingPassed(held)) => {
            assert_eq!(held.len(), 1);
            assert!(held[0].starts_with("cache: not cleaned, "), "{held:?}");
        }
        other => panic!("{other:?}"),
    }
    assert!(b.c.running().is_none());
}

#[test]
fn gates_come_in_order() {
    // the memory before the own-files box; the privacy setting before its consent
    let mut b = Bench::new(vec![mine()], vec![privacy_finding()]);
    b.review_all();
    b.memory_error = Some("x".into());
    assert_eq!(b.press(&Fake { privacy: false, ..Fake::default() }), Err(Refusal::PrivacyOff));
    let mut b = Bench::new(vec![mine()], vec![privacy_finding()]);
    b.review_all();
    b.memory_error = Some("x".into());
    assert_eq!(b.press(&Fake::default()), Err(Refusal::PrivacyConsent));
    b.c.toggle_privacy_ok();
    assert_eq!(b.press(&Fake::default()), Err(Refusal::Memory("x".into())));
    b.memory_error = None;
    assert_eq!(b.press(&Fake::default()), Err(Refusal::OwnConsent));
}

#[test]
fn an_external_command_runs_only_from_its_receipt() {
    // a tool's own clean-up, ticked but never shown as runnable in a review: it is held back
    // (a program that is not there: even a broken gate could start nothing real)
    let mut tool = finding("tool", Risk::Green, Action::Tool { command: "sprawl-test-no-such-tool.exe --nothing".into() });
    // this account's own folder (another account's is not tickable), at a name that is not there
    tool.path = PathBuf::from(std::env::var_os("USERPROFILE").unwrap()).join("sprawl-flow-test-nowhere");
    let mut b = Bench::new(vec![tool], vec![]);
    let k = key(&b.report.findings[0].path);
    b.c.tick_many(vec![k]);
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: false, bin_on: true };
    sync(&mut b.c, Some(&a));
    // no review opened: no receipt
    match b.press(&Fake::default()) {
        Err(Refusal::NothingPassed(held)) => assert!(held.iter().any(|h| h.contains("the external command wasn't shown as runnable in this review")), "{held:?}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_review_shows_its_groups_the_held_and_the_button_as_1_0_16() {
    // a compress of a folder that is not there: its receipt can't be taken, so it is held
    let mut b = Bench::new(vec![cache(), mine(), compress()], vec![]);
    b.review_all();
    let a = b.active();
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    assert_eq!(r.held.len(), 1, "the compress is held back, with its reason");
    assert_eq!(r.held[0].0.title, "compress");
    assert!(!r.held[0].1.is_empty());
    assert_eq!(r.picked.len(), 2, "and not among what runs");
    // the one that can't be undone first, then the bin
    let heads: Vec<&str> = r.groups.iter().map(|g| g.1.split(" \u{b7} ").next().unwrap()).collect();
    assert_eq!(heads, ["Deleted for good", "To the Recycle Bin"]);
    assert!(r.danger && r.own && !r.can_run, "the own-files box is not ticked yet");
    assert_eq!(r.button, "Delete 1 for good, recycle 1");
    assert_eq!(r.own_words, "These are my own files and I want them gone (to the Recycle Bin)");
    b.c.toggle_own_ok();
    let a = b.active();
    assert!(review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown).can_run);
}

#[test]
fn a_review_of_one_row_shows_only_that_row() {
    let mut b = Bench::new(vec![cache(), mine()], vec![]);
    let keys: Vec<String> = b.report.findings.iter().map(|f| key(&f.path)).collect();
    b.c.tick_many(keys);
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: false, bin_on: true };
    sync(&mut b.c, Some(&a));
    let k = key(&b.report.findings[0].path);
    // a key that isn't in the report opens nothing (a report made since can't swap the row)
    assert_eq!(open_one(&mut b.c, &a, &b.memory, "c:\\elsewhere", &Fake::default(), true), Opened::Nothing);
    assert!(!b.c.is_reviewing());
    assert_eq!(open_one(&mut b.c, &a, &b.memory, &k, &Fake::default(), true), Opened::Review);
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    assert_eq!(r.picked.len(), 1);
    assert_eq!(r.picked[0].1.title, "cache");
}

/// A press on the flow's pieces, with the bench's state.
fn act_on(b: &mut Bench, flow: &mut FlowState, hit: crate::flow_draw::FlowHit, world: &dyn World) -> Acted {
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: b.report.privacy_on, bin_on: true };
    let mut changed = false;
    let h = Hold { memory: &mut b.memory, memory_error: None, recycle_on: true, procs: &mut b.procs, busy: b.busy, memory_changed: &mut changed };
    act(&mut b.c, flow, hit, Some(&a), h, world)
}

#[test]
fn put_back_waits_for_other_work_and_says_why_it_failed() {
    use crate::flow_draw::FlowHit;
    let mut b = Bench::new(vec![], vec![]);
    let mut flow = FlowState::default();
    // a result with a registry part whose backup is not there
    let rec = sprawl_advisor::regclean::Done { part: "registry.test".into(), title: "Test part".into(), removed: 2, backup: nowhere().join("backup.reg"), record: sprawl_advisor::regclean::BackupRecord::Removed(vec![0, 1]) };
    let id = reg_id(&rec);
    b.c.set_done(Some(sprawl_shell::cleanup_logic::Done { registry: vec![rec], ..Default::default() }));
    // another file operation or a scan running: nothing is put back, nothing said
    b.busy = true;
    assert_eq!(act_on(&mut b, &mut flow, FlowHit::RegBack(id), &Fake::default()), Acted::default());
    assert_eq!(flow.said, None);
    // a picture's run writes nothing
    b.busy = false;
    act_on(&mut b, &mut flow, FlowHit::RegBack(id), &Fake { read_only: true, ..Fake::default() });
    assert_eq!(flow.said, None);
    assert!(b.c.done().unwrap().registry_said.is_empty());
    // the backup can't be read: said under the registry rows (never above them), and the part
    // stays on the result
    let out = act_on(&mut b, &mut flow, FlowHit::RegBack(id), &Fake::default());
    assert!(!out.again);
    let said = b.c.done().unwrap().registry_said.clone();
    assert!(said.len() == 1 && said[0].starts_with("The backup couldn't be put back: "), "{said:?}");
    assert_eq!(flow.said, None, "nothing said above the rows");
    assert_eq!(b.c.done().unwrap().registry.len(), 1);
    // a part that isn't there: nothing
    flow.put_back_at = None;
    assert_eq!(act_on(&mut b, &mut flow, FlowHit::RegBack(id ^ 1), &Fake::default()), Acted::default());
    assert_eq!(b.c.done().unwrap().registry_said.len(), 1);
}

/// Fable on PR 24: what Put back says is kept for the parts on the result, no more: a part
/// pressed again and again (its backup unreadable, so it keeps its button) says each time, the
/// newest last, and the list stays as long as the parts.
#[test]
fn what_put_back_says_is_capped_to_the_parts_on_the_result() {
    use crate::flow_draw::FlowHit;
    let mut b = Bench::new(vec![], vec![]);
    // each refusal names its backup, so the lines kept can be told apart
    let mut flow = FlowState { restore_with: Some(|p, _, _| Err(p.display().to_string())), ..FlowState::default() };
    let rec = |n: &str| sprawl_advisor::regclean::Done { part: format!("registry.{n}"), title: n.into(), removed: 1, backup: nowhere().join(format!("{n}.reg")), record: sprawl_advisor::regclean::BackupRecord::Removed(vec![0]) };
    let (first, second) = (rec("first"), rec("second"));
    b.c.set_done(Some(sprawl_shell::cleanup_logic::Done { registry: vec![first.clone(), second.clone()], ..Default::default() }));
    for (i, r) in [&first, &second, &first, &second, &first].into_iter().enumerate() {
        flow.put_back_at = None;
        act_on(&mut b, &mut flow, FlowHit::RegBack(reg_id(r)), &Fake::default());
        let said = &b.c.done().unwrap().registry_said;
        assert_eq!(said.len(), (i + 1).min(2), "press {i}: {said:?}");
    }
    let d = b.c.done().unwrap();
    assert_eq!(d.registry.len(), 2, "both parts keep their rows");
    assert!(d.registry_said.iter().all(|s| s.starts_with("The backup couldn't be put back: ")), "{:?}", d.registry_said);
    assert!(d.registry_said[0].ends_with("second.reg") && d.registry_said[1].ends_with("first.reg"), "the newest last: {:?}", d.registry_said);
}

#[test]
fn put_back_is_bound_to_its_backup_and_part_not_its_place() {
    use crate::flow_draw::FlowHit;
    let mut b = Bench::new(vec![], vec![]);
    let mut flow = FlowState::default();
    let rec = |n: &str| sprawl_advisor::regclean::Done { part: format!("registry.{n}"), title: n.into(), removed: 1, backup: nowhere().join(format!("{n}.reg")), record: sprawl_advisor::regclean::BackupRecord::Removed(vec![0]) };
    let (first, second) = (rec("first"), rec("second"));
    let id = reg_id(&second);
    assert_ne!(reg_id(&first), id);
    b.c.set_done(Some(sprawl_shell::cleanup_logic::Done { registry: vec![first.clone(), second], ..Default::default() }));
    // the second part's button, pressed after the first part went from the list: still the second
    b.c.done_mut().unwrap().registry.remove(0);
    act_on(&mut b, &mut flow, FlowHit::RegBack(id), &Fake::default());
    let said = b.c.done().unwrap().registry_said.last().cloned().unwrap_or_default();
    assert!(said.contains("second.reg") || said.starts_with("The backup couldn't be put back"), "{said}");
    // the first part's button, its part gone: nothing is put back, nothing is said
    assert_eq!(act_on(&mut b, &mut flow, FlowHit::RegBack(reg_id(&first)), &Fake::default()), Acted::default());
    assert_eq!(b.c.done().unwrap().registry_said.len(), 1, "no other part is put back in its place");
}

thread_local! {
    static SHOWN: std::cell::RefCell<Option<sprawl_advisor::regclean::BackupRecord>> = const { std::cell::RefCell::new(None) };
}

fn restored_seeing(_: &std::path::Path, _: Option<&str>, shown: &sprawl_advisor::regclean::BackupRecord) -> Result<sprawl_advisor::regclean::Restored, String> {
    SHOWN.with(|s| *s.borrow_mut() = Some(shown.clone()));
    Ok(sprawl_advisor::regclean::Restored { written: 1, ..Default::default() })
}

/// Round 5 #1: the result row's Put back passes the record the row shows, not only the file's
/// name, so a record that grew since is refused by the restore.
#[test]
fn put_back_passes_the_record_its_row_shows() {
    use crate::flow_draw::FlowHit;
    let mut b = Bench::new(vec![], vec![]);
    let mut flow = FlowState { restore_with: Some(restored_seeing), ..FlowState::default() };
    let shown = sprawl_advisor::regclean::BackupRecord::Removed(vec![0, 2]);
    let rec = sprawl_advisor::regclean::Done { part: "registry.test".into(), title: "Test part".into(), removed: 2, backup: nowhere().join("backup.reg"), record: shown.clone() };
    let id = reg_id(&rec);
    b.c.set_done(Some(sprawl_shell::cleanup_logic::Done { registry: vec![rec], ..Default::default() }));
    act_on(&mut b, &mut flow, FlowHit::RegBack(id), &Fake::default());
    assert_eq!(SHOWN.with(|s| s.borrow().clone()), Some(shown));
}

#[test]
fn a_change_of_the_recycle_bin_setting_with_the_review_open_takes_the_consent_away() {
    let mut b = Bench::new(vec![mine()], vec![]);
    b.review_all();
    b.c.toggle_own_ok();
    b.memory_error = Some("x".into());
    // consented to the Recycle Bin; Settings now says delete for good
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: false, bin_on: false };
    let mut changed = false;
    let h = Hold { memory: &mut b.memory, memory_error: Some("x"), recycle_on: false, procs: &mut b.procs, busy: false, memory_changed: &mut changed };
    assert_eq!(start(&mut b.c, Some(&a), h, &b.shown, &Fake::default()), Err(Refusal::Context), "the consent was for another way of deleting");
    assert!(!b.c.own_ok(), "the box is unticked: asked again, under the new words");
    assert!(b.c.is_reviewing(), "the sheet stays, drawn again");
    let r = review(&b.c, &a, &b.memory, false, None, SystemTime::now(), &b.shown);
    assert_eq!(r.own_words, "These are my own files, I want them gone, and I know they can't be brought back");
    assert!(!r.can_run);
    // the same terms again: nothing more is taken away (the memory gate is next)
    b.c.toggle_own_ok();
    let mut changed = false;
    let h = Hold { memory: &mut b.memory, memory_error: Some("x"), recycle_on: false, procs: &mut b.procs, busy: false, memory_changed: &mut changed };
    assert_eq!(start(&mut b.c, Some(&a), h, &b.shown, &Fake::default()), Err(Refusal::Memory("x".into())));
}

#[test]
fn the_administrator_switch_is_loaded_before_the_review_records_what_it_holds() {
    let mut b = Bench::new(vec![cache()], vec![]);
    let keys: Vec<String> = b.report.findings.iter().map(|f| key(&f.path)).collect();
    b.c.tick_many(keys.clone());
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: false, bin_on: true };
    sync(&mut b.c, Some(&a));
    let fake = Fake::default();
    assert_eq!(open_review(&mut b.c, &a, &b.memory, &mut b.procs, &fake, true), Opened::Review);
    assert_eq!(*fake.asked.borrow(), ["tools"]);
    let fake = Fake::default();
    assert_eq!(open_one(&mut b.c, &a, &b.memory, &keys[0], &fake, true), Opened::Review);
    assert_eq!(*fake.asked.borrow(), ["tools"]);
}

#[test]
fn a_review_of_privacy_items_alone_says_they_are_deleted_without_the_recycle_bin() {
    let mut b = Bench::new(vec![], vec![privacy_finding()]);
    b.review_all();
    let a = b.active();
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    assert_eq!(r.lead, "The privacy items are deleted without the Recycle Bin.");
}

#[test]
fn a_sealed_run_writes_nothing() {
    assert!(Live { sealed: true }.read_only());
    let mut b = Bench::new(vec![cache()], vec![]);
    b.review_all();
    assert_eq!(b.press(&Live { sealed: true }), Err(Refusal::Busy));
    assert!(b.c.running().is_none());
}

#[test]
fn check_again_after_a_held_privacy_set_opens_its_review_again() {
    use crate::flow_draw::FlowHit;
    let mut b = Bench::new(vec![], vec![privacy_finding()]);
    b.review_all();
    let mut flow = FlowState { origin: Some(Origin::Cleaners), ..FlowState::default() };
    // the run ended with the set held (its browser open): the result shows, the review closed;
    // the programs as last read are old, and the consent was given for the last review
    b.c.close_review();
    b.procs = None;
    b.c.toggle_privacy_ok();
    assert!(b.c.privacy_ok());
    b.c.set_done(Some(sprawl_shell::cleanup_logic::Done { privacy_open: vec!["Chrome".into()], ..Default::default() }));
    let fake = Fake::default();
    act_on(&mut b, &mut flow, FlowHit::PrivacyAgain, &fake);
    assert!(b.c.done().is_none() && b.c.is_reviewing(), "the result closed and the review open again");
    assert!(fake.asked.borrow().contains(&"tools"), "opened as Review opens it: the administrator switch loaded first");
    assert!(b.procs.is_some(), "the browsers read again");
    assert!(!b.c.privacy_ok(), "asked again");
    assert!(b.c.running().is_none());
    assert_eq!(flow.privacy_shown.parts.len(), 1, "the review opened again read its privacy part again");
}

/// The run's worker holds every privacy part while the privacy setting on disk is off, as it is
/// in the tests' own APPDATA: checked first, so a gate broken in a test can't reach the
/// registry or a browser's files.
fn privacy_off_on_disk() {
    assert!(!sprawl_shell::settings::Settings::disk_enabled(sprawl_advisor::privacy::SETTING), "the tests' APPDATA has privacy cleaners off");
}

#[test]
fn a_privacy_item_the_review_held_back_is_not_run_when_it_can_be_read_at_the_press() {
    privacy_off_on_disk();
    let mut b = Bench::new(vec![], vec![privacy_finding()]);
    // its files couldn't be read as the review opened
    b.review_all_in(&Fake { preview: RefCell::new(None), ..Fake::default() });
    b.c.toggle_privacy_ok();
    let a = b.active();
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    assert!(r.privacy_rows.len() == 1 && r.privacy_rows[0].held, "the sheet says it will be held back");
    assert!(r.privacy.is_empty() && !r.can_run, "and it is not among what runs");
    // at the press its database can be read: it stays held, nothing is edited
    match b.press(&Fake::default()) {
        Err(Refusal::NothingPassed(held)) => assert!(held.iter().any(|h| h == "cookies: not cleaned, the review showed it held back. Review it again to include it"), "{held:?}"),
        other => panic!("{other:?}"),
    }
    assert!(b.c.running().is_none());
    // a fresh review reads it, and shows it as one that runs
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: true, bin_on: true };
    let shown = privacy_shown(&b.c, &a, &b.memory, &Fake::default());
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &shown);
    assert!(r.privacy.len() == 1 && !r.privacy_rows[0].held);
}

/// The privacy consent counts what the Run button counts: a privacy part the review held back
/// asks for no consent (its box changes nothing of what runs), and doesn't stop the rest; one it
/// shows as runnable does, on the button and at the press alike.
#[test]
fn the_consent_and_the_button_count_the_same_privacy_parts() {
    privacy_off_on_disk();
    let mut b = Bench::new(vec![cache()], vec![privacy_finding()]);
    // its files couldn't be read as the review opened: held back
    b.review_all_in(&Fake { preview: RefCell::new(None), ..Fake::default() });
    let a = b.active();
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    assert!(r.privacy.is_empty() && r.can_run, "the button: the cache runs, nothing asks for the privacy consent");
    match b.press(&Fake::default()) {
        Err(Refusal::NothingPassed(held)) => assert!(held.iter().any(|h| h.starts_with("cookies: not cleaned, the review showed it held back")), "{held:?}"),
        other => panic!("the press is refused for nothing the button didn't ask: {other:?}"),
    }
    // shown as runnable: the button and the press both ask for it
    let mut b = Bench::new(vec![cache()], vec![privacy_finding()]);
    b.review_all();
    let a = b.active();
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    assert!(r.privacy.len() == 1 && !r.can_run);
    assert_eq!(b.press(&Fake::default()), Err(Refusal::PrivacyConsent));
    assert!(b.c.running().is_none());
}

/// A registry part as regclean makes one (the Run box's history).
pub(crate) fn registry_finding() -> Finding {
    let id = "registry.explorer/runmru";
    let mut f = finding("runmru", Risk::Amber, Action::Remove);
    f.path = PathBuf::from(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\RunMRU");
    f.title = "Windows Explorer: Run box history".into();
    f.source = Source::Rule(id.into());
    f.set_action(Action::Reg { part: id.into() }, false);
    f
}

#[test]
fn a_registry_value_added_after_the_review_is_not_removed() {
    privacy_off_on_disk();
    let mut b = Bench::new(vec![], vec![registry_finding()]);
    b.review_all_in(&Fake { values: RefCell::new(Some((2, 0xA))), ..Fake::default() });
    b.c.toggle_privacy_ok();
    let a = b.active();
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    assert_eq!(r.privacy_rows[0].values, Some(2), "the count the review read (the report's is 0)");
    // a third value since: the part is held, nothing planned, no run started
    // (kept on disk too: were this gate broken, the plan would hold it, and still nothing starts)
    let at_run = Fake { values: RefCell::new(Some((3, 0xB))), kept: vec![registry_finding().path], ..Fake::default() };
    match b.press(&at_run) {
        Err(Refusal::NothingPassed(held)) => assert!(held.iter().any(|h| h == "Windows Explorer: Run box history: not cleaned, its values changed since the review (3 now, 2 reviewed). Review it again"), "{held:?}"),
        other => panic!("{other:?}"),
    }
    assert!(b.c.running().is_none());
    // the same values: it is planned, its own work item bound to exactly them (planned only:
    // nothing starts here)
    let same = Fake { values: RefCell::new(Some((2, 0xA))), ..Fake::default() };
    let p = b.plan(&same).unwrap_or_else(|r| panic!("{r:?}"));
    assert_eq!(p.plan.items().len(), 1);
    assert_eq!(p.plan.shown(), [Some(&sprawl_advisor::clean::Shown::Values(0xA))]);
    assert!(b.c.running().is_none());
}

/// Each privacy part that runs is bound to what its review showed: a browser set to the files
/// it listed, side files included; a database edit to its rows; a registry part to its values.
/// A part held back is bound to nothing (the plan then binds it to "missing", which runs
/// nothing).
#[test]
fn a_privacy_part_runs_bound_to_what_its_review_showed() {
    let set = privacy_finding();
    let mut edit = finding("history", Risk::Amber, Action::Remove);
    edit.path = nowhere().join(r"AppData\Roaming\Mozilla\Firefox\Profiles\p\places.sqlite");
    edit.source = Source::Rule("privacy.firefox/history".into());
    edit.set_action(Action::Edit { part: "privacy.firefox/history".into(), file: edit.path.clone(), rows: 9 }, false);
    let reg = registry_finding();
    let files = vec![(set.path.clone(), 4096), (PathBuf::from(format!("{}-journal", set.path.display())), 512)];
    let mut shown = PrivacyShown::default();
    shown.parts.insert(key(&set.path), ShownPart { files: files.clone(), rows: 0, values: None, preview: None });
    shown.parts.insert(key(&edit.path), ShownPart { files: vec![(edit.path.clone(), 1 << 20)], rows: 7, values: None, preview: None });
    shown.parts.insert(key(&reg.path), ShownPart { values: Some((2, 0xA11CE)), ..ShownPart::default() });
    let (run, held, bound) = privacy_to_run(vec![set.clone(), edit.clone(), reg.clone()], &shown, &Fake::default());
    assert!(held.is_empty() && run.len() == 3, "{held:?}");
    use sprawl_advisor::clean::Shown;
    assert_eq!(bound.get(&key(&set.path)), Some(&Shown::Files(files.into_iter().map(|(p, _)| p).collect())));
    assert_eq!(bound.get(&key(&edit.path)), Some(&Shown::Rows(7)), "the rows the review counted, not the report's");
    assert_eq!(bound.get(&key(&reg.path)), Some(&Shown::Values(0xA11CE)));
    // one the review showed held back: not run, bound to nothing
    shown.parts.insert(key(&set.path), ShownPart::default());
    let (run, held, bound) = privacy_to_run(vec![set.clone()], &shown, &Fake::default());
    assert!(run.is_empty() && held.len() == 1 && bound.is_empty());
}

#[test]
fn a_child_refuses_a_root_that_leads_out_of_its_fixture_and_a_fixture_is_never_reused() {
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let base = fresh_dir(&fixture_base(), &format!("sprawl-containment-{}-{stamp}", std::process::id()));
    let _cleanup = crate::TestCleanup::Dir(base.clone());
    // taken away when the test ends, also when it fails: the junction first (never followed)
    struct Away(PathBuf, PathBuf);
    impl Drop for Away {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir(&self.1);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let fx = fresh_dir(&base, &format!("{FIXTURE_PREFIX}check"));
    let _away = Away(base.clone(), fx.join(r"Users\Ada\LinkedLocal"));
    std::fs::write(fx.join(FIXTURE_MARK), b"sprawl test fixture").unwrap();
    let home = fx.join(r"Users\Ada");
    for d in [r"AppData\Local", r"AppData\Roaming"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let outside = fresh_dir(&base, "outside");
    let env = |local: PathBuf| {
        let (home, fx) = (home.clone(), fx.clone());
        move |v: &str| {
            Some(match v {
                "USERPROFILE" => home.clone(),
                "APPDATA" => home.join(r"AppData\Roaming"),
                "LOCALAPPDATA" => local.clone(),
                "TEMP" | "TMP" => home.join(r"AppData\Local\Temp"),
                "SystemDrive" => fx.clone(),
                _ => return None,
            })
        }
    };
    let temp = home.join(r"AppData\Local\Temp");
    assert_eq!(fixture_checked(&fx, &base, &env(home.join(r"AppData\Local")), &temp), Ok(()));
    // LOCALAPPDATA written inside the fixture, but a junction to a folder outside it
    let link = home.join("LinkedLocal");
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&outside).output().unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stdout));
    let why = fixture_checked(&fx, &base, &env(link.clone()), &temp).unwrap_err();
    assert!(why.starts_with("LOCALAPPDATA"), "{why}");
    // a fixture folder that is not directly in the base it was handed
    assert!(fixture_checked(&fx, &outside, &env(home.join(r"AppData\Local")), &temp).is_err());
    // a folder already there is never made a fixture of
    assert!(std::panic::catch_unwind(|| fresh_dir(&base, "outside")).is_err(), "a fixture's folder is new");
    assert!(outside.is_dir());
}

// ---- PR 27 in the port: what goes is what the sheet showed ------------------------------

/// A Firefox history edit as the engine makes one: its database, and the rows the scan counted.
pub(crate) fn edit_finding() -> Finding {
    let path = nowhere().join(r"AppData\Roaming\Mozilla\Firefox\Profiles\p\places.sqlite");
    let mut f = finding("history", Risk::Amber, Action::Remove);
    f.path = path.clone();
    f.source = Source::Rule("privacy.firefox/history".into());
    f.set_action(Action::Edit { part: "privacy.firefox/history".into(), file: path, rows: 30 }, false);
    f
}

/// The executor's preview of [`edit_finding`]'s database: 26 rows, and the side files a clean
/// close leaves (an empty log, Firefox's index).
pub(crate) fn edit_preview() -> sprawl_advisor::clean::Preview {
    let db = edit_finding().path;
    let side = |sfx: &str| PathBuf::from(format!("{}{sfx}", db.display()));
    sprawl_advisor::clean::Preview { files: 1, logical: 5 << 20, biggest: vec![(db.clone(), 5 << 20)], rows: 26, sides: vec![(side("-wal"), 0), (side("-shm"), 32768)], ..Default::default() }
}

/// A Fake whose privacy preview is `p`.
fn previewing(p: sprawl_advisor::clean::Preview) -> Fake {
    Fake { full: RefCell::new(Some(p)), ..Fake::default() }
}

/// `b`'s review drawn as the sheet draws it (the smallest window, dark).
fn draw_sheet(b: &Bench) -> crate::flow_draw::SheetGeo {
    let a = b.active();
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    on_small(|k| crate::flow_draw::sheet(k, small_pane(), &r, &b.c, true, 0.0, None, "C:", None, &|s: &str| s.to_string(), false, &FlowState::default()))
}

#[test]
fn review_back_works_on_the_first_frame_and_run_needs_a_fresh_press_after_the_fade() {
    use crate::flow_draw::{FlowHit, sheet};
    use crate::theme_style::{self, Style};
    use mdshared_ui::anim::{Animator, Clock, ManualClock};
    use mdshared_ui::gfx::{Gfx, Painter, Rect};
    use mdshared_ui::press::Armed;

    let mut b = Bench::new(vec![cache()], vec![]);
    b.review_all();
    let a = b.active();
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    assert!(r.can_run);

    let mut picks = sprawl_shell::theme_options::Picks::default();
    assert!(picks.set("motion", "lively"));
    let style = Style::from_picks(&picks, false, false);
    let mut anim = Animator::new();
    style.apply_motion_policy(&mut anim);
    anim.set_max_step(std::time::Duration::from_secs(1));
    let _style = style.scope();
    let clock = ManualClock::new();
    let mut gfx = Gfx::new();
    let mut bitmap = mdshared_text::Bitmap::new(900, 560);
    let (pal, ink) = (crate::look::palette(true, false), crate::look::ink(true));
    let t = crate::cleaners_draw::tones(&pal, &ink, false);
    let mut draw = |flow: &FlowState, ms, filename| {
        clock.set(std::time::Duration::from_millis(ms));
        anim.begin_frame(clock.now());
        let (geo, hits) = {
            let _motion = theme_style::motion_scope(Some(&mut anim));
            let mut p = Painter::new(&mut bitmap, &mut gfx, 1.0);
            p.fill(Rect::new(0.0, 0.0, 900.0, 560.0), pal.page);
            let mut k = crate::kit::Kit { p: &mut p, pal, t, hc: false, hits: Vec::<(Rect, FlowHit)>::new(), hover: None, held: None };
            let geo = sheet(&mut k, small_pane(), &r, &b.c, true, 0.0, None, "C:", None, &str::to_owned, false, flow);
            (geo, k.hits)
        };
        anim.end_frame();
        if let Some(dir) = std::env::var_os("SPRAWL_THEME_FRAME_DIR") {
            bitmap.write_png(&PathBuf::from(dir).join(filename)).unwrap();
        }
        let run = hits.iter().rev().find(|(rect, _)| rect.contains(geo.run.cx(), geo.run.cy())).map(|(_, hit)| *hit);
        let back = hits.iter().find(|(_, hit)| *hit == FlowHit::Back).map(|(rect, _)| *rect);
        (geo.run, run, back)
    };

    let mut flow = FlowState { swallow: true, ..FlowState::default() };
    let generation = Some(flow.sheet_gen);
    let (run, first, back) = draw(&flow, 0, "cleanup-review-first.png");
    let back = back.expect("Back is interactive on the first frame");
    assert_eq!(first, Some(FlowHit::Run));
    assert_eq!(flow.sheet_press(2, None, true), None);
    assert_eq!(flow.sheet_press(2, generation, false), None);
    assert_eq!(flow.sheet_press(2, generation, true), generation);
    let mut pointer = Armed::default();
    pointer.press(FlowHit::Back);
    assert_eq!(pointer.release(Some(&FlowHit::Back)), Some(FlowHit::Back));
    let (middle_run, _, middle_back) = draw(&flow, 80, "cleanup-review-80ms.png");
    draw(&flow, 320, "cleanup-review-before-arming.png");
    assert_eq!(flow.sheet_press(1, generation, false), None);
    assert!(flow.swallow);
    let (final_run, opaque, final_back) = draw(&flow, 340, "cleanup-review-settled.png");
    assert_eq!((middle_run, final_run), (run, run));
    assert_eq!((middle_back, final_back), (Some(back), Some(back)));
    assert_eq!(pointer.release(opaque.as_ref()), None);
    assert_eq!(flow.sheet_press(2, generation, false), None, "the second click began after the fade");
    assert!(flow.swallow);
    assert_eq!(flow.sheet_press(1, generation, false), generation);
    pointer.press(opaque.unwrap());
    assert_eq!(pointer.release(opaque.as_ref()), Some(FlowHit::Run));
}

/// What a press would hold back, every gate passed (nothing starts).
fn held_at_press(b: &mut Bench, world: &dyn World) -> Vec<String> {
    match b.plan(world) {
        Err(Refusal::NothingPassed(held)) => held,
        Ok(p) => p.held,
        Err(other) => panic!("{other:?}"),
    }
}

/// PR 27 rounds 10 to 12 in the port: a database edit runs only as the sheet on screen showed
/// it. Read when the review opened but never drawn, a press holds it ("the confirmation didn't
/// show what it would take out"); drawn, its rows are what a yes runs (here the checks run
/// again at the press then hold it: its database isn't in the test's scan). The review opened
/// again forgets the drawn sheet's receipt until it is drawn again.
#[test]
fn a_database_edit_runs_only_as_the_drawn_sheet_showed_it() {
    privacy_off_on_disk();
    let world = previewing(edit_preview());
    let mut b = Bench::new(vec![], vec![edit_finding()]);
    b.review_all_in(&world);
    b.c.toggle_privacy_ok();
    let unshown = "history: not cleaned, the confirmation didn't show what it would take out: review it again";
    let held = held_at_press(&mut b, &world);
    assert!(held.iter().any(|h| h == unshown), "never drawn: {held:?}");
    draw_sheet(&b);
    assert_eq!(b.c.edit_ceiling(&edit_finding()), Ok(26), "the rows the drawn sheet showed are the run's ceiling");
    let held = held_at_press(&mut b, &world);
    assert!(!held.iter().any(|h| h == unshown) && held.iter().any(|h| h.starts_with("history: not cleaned")), "drawn: past the receipt, to the checks run again: {held:?}");
    // the review opened again: the drawn sheet's receipt went with the old review
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: true, bin_on: true };
    assert_eq!(open_review(&mut b.c, &a, &b.memory, &mut b.procs, &world, true), Opened::Review);
    b.c.toggle_privacy_ok();
    let held = held_at_press(&mut b, &world);
    assert!(held.iter().any(|h| h == unshown), "opened again, before it is drawn: {held:?}");
}

/// PR 27 round 10 in the port: a database whose browser didn't close cleanly is held with that
/// reason on the sheet (not "its files couldn't be read") and at the press, and nothing of it is
/// planned; the sheet records it as held, so no receipt lets it run.
#[test]
fn an_unclean_database_is_held_with_its_reason_on_the_sheet_and_at_the_press() {
    privacy_off_on_disk();
    use sprawl_advisor::privacy::UNCLEAN;
    let world = previewing(sprawl_advisor::clean::Preview { held: Some(UNCLEAN.into()), ..Default::default() });
    let mut b = Bench::new(vec![cache()], vec![edit_finding()]);
    b.review_all_in(&world);
    let a = b.active();
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    let row = &r.privacy_rows[0];
    assert!(row.held && r.privacy.is_empty());
    assert_eq!(crate::flow_draw::privacy_note(row).as_deref(), Some(format!("{UNCLEAN}. It will be held back.").as_str()));
    assert!(crate::flow_draw::privacy_more(row).is_empty(), "no rows and no side files for a held part");
    draw_sheet(&b);
    assert_eq!(b.c.edit_ceiling(&edit_finding()), Err(UNCLEAN.to_string()), "the drawn sheet holds it");
    let held = held_at_press(&mut b, &world);
    // the reason carried on after the comma, lower case: "...not cleaned, the browser didn't..."
    let said = format!("history: not cleaned, t{}", &UNCLEAN[1..]);
    assert!(UNCLEAN.starts_with("The browser") && held.contains(&said), "{held:?}");
}

/// PR 27 rounds 9 and 12 in the port: the sheet names a database's side files with their
/// lengths (what a clean close leaves: copied with it, and SQLite may remove them), and says the
/// rows as the ceiling they are ("Up to 26 rows"), never "at least"; each line is in what
/// scrolls, so the sheet grows by them.
#[test]
fn the_sheet_names_side_files_and_says_up_to_the_rows() {
    let mut b = Bench::new(vec![], vec![edit_finding()]);
    b.review_all_in(&previewing(edit_preview()));
    let a = b.active();
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    let row = &r.privacy_rows[0];
    assert!(!row.held && row.rows == 26);
    let more = crate::flow_draw::privacy_more(row);
    let db = edit_finding().path.display().to_string();
    use crate::flow_draw::More;
    // the side files' lines are paths (drawn as the files above them), the rest sentences
    assert_eq!(more, [
        More::Words(sprawl_shell::cleanup_logic::side_files_words(2)),
        More::Path(format!("{db}-wal ({})", crate::listing::size(0))),
        More::Path(format!("{db}-shm ({})", crate::listing::size(32768))),
        More::Words("Up to 26 rows would go, in one transaction: all of them or none. The file may not get smaller.".to_string()),
    ]);
    assert!(!more.iter().any(|l| matches!(l, More::Words(t) | More::Path(t) if t.contains("At least"))));
    // drawn: the side files take their lines in what scrolls
    let with = draw_sheet(&b).content;
    let mut plain = edit_preview();
    plain.sides.clear();
    let mut b2 = Bench::new(vec![], vec![edit_finding()]);
    b2.review_all_in(&previewing(plain));
    let without = draw_sheet(&b2).content;
    assert!(with >= without + 3.0 * 14.0, "{without} -> {with}");
}

/// PR 27 round 8 in the port: the privacy parts are read in the reviewed selection, with the Keep
/// list the worker would load: when that list can't be read, the executor's preview gives
/// nothing, and the sheet holds the part.
#[test]
fn a_privacy_part_is_read_in_the_reviewed_selection() {
    let mut b = Bench::new(vec![], vec![edit_finding()]);
    let fake = Fake { keeps: Err("the Keep list couldn't be read".into()), ..previewing(edit_preview()) };
    // the list as last known is readable; as the review opens it can't be read
    b.c.set_keeps(&[]);
    b.review_all_in(&fake);
    assert_eq!(*fake.read_in.borrow(), [true], "read in the selection with the page's Recycle Bin setting");
    assert_eq!(*fake.keep_known.borrow(), [false], "with the Keep list read as the review opens (unreadable: none), not the last one known");
    // the review's count found the list unreadable too: taken in, no figure is exact
    counted_all(&mut b, &mut WorkerKeeps::default(), &fake);
    // the app's own preview in a selection whose Keep list couldn't be read: nothing
    let sel = b.c.selection(true);
    let spare = sprawl_advisor::clean::Spare::default();
    assert_eq!(Live { sealed: false }.privacy_preview(&edit_finding(), &sel, &spare), None);
    b.c.set_keeps(&[]);
    let sel = b.c.selection(true);
    assert!(Live { sealed: false }.privacy_preview(&edit_finding(), &sel, &spare).is_some(), "read once the list is known (the engine's own checks then find nothing here)");
}

/// PR 27 round 8 in the port: the Recycle Bin setting is read once per Clean, and the consent is
/// checked with that very value: a press whose setting differs from the one the review was
/// consented under is refused as changed, before any plan is made.
#[test]
fn the_consent_is_checked_with_the_setting_the_press_reads() {
    let mut b = Bench::new(vec![mine()], vec![]);
    b.review_all();
    b.c.toggle_own_ok();
    // the page's review is for the Recycle Bin (Active), the press reads "for good"
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: false, bin_on: true };
    let mut changed = false;
    let h = Hold { memory: &mut b.memory, memory_error: None, recycle_on: false, procs: &mut b.procs, busy: false, memory_changed: &mut changed };
    assert_eq!(prepare(&mut b.c, Some(&a), h, &b.shown, &Fake::default()).err(), Some(Refusal::Context));
    assert!(!b.c.own_ok());
}

/// A folder of its own under the fixture base, with one file in it, old.
fn counted_dir(tag: &str) -> (PathBuf, crate::TestCleanup) {
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let base = fixture_base();
    let dir = fresh_dir(&base, &format!("sprawl-flow-count-{tag}-{}-{stamp}", std::process::id()));
    let cleanup = crate::TestCleanup::Dir(dir.clone());
    write(&dir.join("old.tmp"), 4096, 30);
    // the folder's own times old too: nothing in it is new since a read that begins now
    age_dir(&dir, 30);
    (dir, cleanup)
}

/// A fresh fixture folder with a folder for each of `names`, each holding one 4096-byte file,
/// all made a month ago, read as a scan: the folders, and the scan (a count finds them as the
/// scan saw them).
pub(crate) fn counted_scan(tag: &str, names: &[&str]) -> (PathBuf, Arc<Tree>, Vec<PathBuf>, crate::TestCleanup) {
    let (dir, cleanup) = counted_dir(tag);
    let items: Vec<PathBuf> = names.iter().map(|n| dir.join(n)).collect();
    for item in &items {
        write(&item.join("old.tmp"), 4096, 30);
        age_dir(item, 30);
    }
    age_dir(&dir, 30);
    let tree = Arc::new(sprawl_core::scan(&dir, |_| {}).unwrap());
    (dir, tree, items, cleanup)
}

/// PR 36 round 3 (CI): an item named by its short 8.3 form isn't the path it leads to, so the
/// run refuses it ("it doesn't lead where its path says") and its count is what the run would
/// take of it: nothing. Named as Windows resolves it, it counts in full. (Where the volume keeps
/// no short names there is no short form to try, and only the long form is checked.)
#[test]
fn a_short_form_path_counts_what_the_run_takes_of_it_nothing() {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    #[link(name = "kernel32")]
    extern "system" {
        fn GetShortPathNameW(long: *const u16, short: *mut u16, len: u32) -> u32;
    }
    let (dir, _, items, _cleanup) = counted_scan("short-form", &["a long folder name"]);
    let long = &items[0];
    let whole = sprawl_advisor::clean::preview_to(long, &Action::Remove, &Default::default(), 0, false).unwrap();
    assert_eq!(whole.bytes, 4096, "the long form counts in full");
    let wide: Vec<u16> = long.as_os_str().encode_wide().chain([0]).collect();
    let mut buf = vec![0u16; 1024];
    let n = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    let short = PathBuf::from(std::ffi::OsString::from_wide(&buf[..n]));
    if n > 0 && short != *long {
        let p = sprawl_advisor::clean::preview_to(&short, &Action::Remove, &Default::default(), 0, false).unwrap();
        assert_eq!(p.bytes, 0, "{} isn't its final path: nothing", short.display());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every count going ends, polled as the page polls.
fn counted_all(b: &mut Bench, keeps: &mut WorkerKeeps, world: &dyn World) {
    for _ in 0..500 {
        poll(&mut b.c, &mut b.memory, keeps, world);
        if !b.c.is_measuring() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the count didn't end");
}

/// PR 27 rounds 8 and 9 in the port: a count is made with the Keep list the run's worker would
/// load (another window's Keeps too), so it is exact against what the worker would leave; each
/// poll holds the counts to that list, and a Keep saved since (in another window) makes them
/// "up to" again.
#[test]
fn counts_are_held_to_the_keep_list_the_worker_would_load() {
    let (dir, scanned, items, _cleanup) = counted_scan("keeps", &["item"]);
    let mut f = finding("folder", Risk::Green, Action::Remove);
    f.path = items[0].clone();
    let mut b = Bench::over(scanned, vec![f.clone()], vec![]);
    // a Keep another window saved: on disk, not in this window's own list
    let other = Fake { kept: vec![items[0].join("kept by another window")], ..Fake::default() };
    b.review_all_in(&other);
    let mut keeps = WorkerKeeps::default();
    counted_all(&mut b, &mut keeps, &other);
    assert_eq!(b.c.review_size(&f, true), (4096, false), "counted with the worker's own list: exact");
    // another Keep saved since: the saved file changed, the list is read again
    let later = Fake { kept: vec![items[0].join("kept by another window"), items[0].join("kept since")], stamp: Some((SystemTime::UNIX_EPOCH, 2)), ..Fake::default() };
    poll(&mut b.c, &mut b.memory, &mut keeps, &later);
    assert!(b.c.review_size(&f, true).1, "a Keep added since: up to again");
    // a list that can't be read: no figure is exact
    let mut keeps2 = WorkerKeeps::default();
    let unreadable = Fake { keeps: Err("busy".into()), ..Fake::default() };
    poll(&mut b.c, &mut b.memory, &mut keeps2, &unreadable);
    assert!(b.c.review_size(&f, true).1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// PR 27 round 5 in the port: a review opened while a count goes (maybe of another selection)
/// owes one more, made for the report the ticks are bound to once the first ends.
#[test]
fn a_count_asked_for_while_one_goes_is_made_after_it() {
    let (dir, scanned, items, _cleanup) = counted_scan("recount", &["item"]);
    let mut f = finding("folder", Risk::Green, Action::Remove);
    f.path = items[0].clone();
    let mut b = Bench::over(scanned, vec![f.clone()], vec![]);
    b.review_all();
    assert!(b.c.is_measuring());
    // asked again while it goes: owed
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: false, bin_on: true };
    measure(&mut b.c, &a, &b.memory, &Fake::default());
    let mut keeps = WorkerKeeps::default();
    let mut owed = false;
    for _ in 0..500 {
        let p = poll(&mut b.c, &mut b.memory, &mut keeps, &Fake::default());
        if p.recount {
            owed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(owed, "the poll says a count is owed once the first ended");
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: false, bin_on: true };
    assert!(recount(&mut b.c, &a, &b.memory, &Fake::default()), "made for the report the ticks are bound to");
    let _ = std::fs::remove_dir_all(&dir);
}

/// PR 27 round 8 in the port: a figure sent to the Recycle Bin is exact only when the bin's room
/// was read for the whole plan before the counts were looked up, and every item it sends there
/// fits. The room is the test's (`TEST_ROOMS`): no test reads the real bin.
#[test]
fn a_count_sent_to_the_bin_is_exact_only_with_the_room_read_for_the_plan() {
    use sprawl_shell::cleanup_logic::TEST_ROOMS;
    let (dir, scanned, items, _cleanup) = counted_scan("bin", &["item"]);
    let mut f = finding("mine", Risk::Orange, Action::Remove);
    f.path = items[0].clone();
    assert!(sprawl_shell::cleanup_logic::goes_to_bin(&f, true));
    // a bin with room for it
    TEST_ROOMS.lock().unwrap().push((dir.clone(), 1 << 20));
    let mut b = Bench::over(scanned, vec![f.clone()], vec![]);
    b.review_all();
    let mut keeps = WorkerKeeps::default();
    counted_all(&mut b, &mut keeps, &Fake::default());
    assert_eq!(b.c.review_size(&f, true), (4096, false), "the room read for the plan, the count fits: exact");
    // the bin has less room than it needs now, read for the plan again: "up to" (the run holds
    // what doesn't fit)
    TEST_ROOMS.lock().unwrap().iter_mut().filter(|r| r.0 == dir).for_each(|r| r.1 = 1000);
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: false, bin_on: true };
    measure(&mut b.c, &a, &b.memory, &Fake::default());
    counted_all(&mut b, &mut keeps, &Fake::default());
    assert_eq!(b.c.review_size(&f, true), (4096, true), "4096 bytes don't fit 1000");
    TEST_ROOMS.lock().unwrap().retain(|r| r.0 != dir);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Round 2 on PR 36 (Opus 6): a review's count reads the Keep list the worker would load before
/// it looks up what is counted already, so a count made with another list (a Keep saved since,
/// in another window) is counted again, not skipped and left "up to" with nothing counting it.
#[test]
fn a_count_reads_the_keep_list_before_it_skips_what_is_counted() {
    let (dir, scanned, items, _cleanup) = counted_scan("keeps-first", &["item"]);
    let mut f = finding("folder", Risk::Green, Action::Remove);
    f.path = items[0].clone();
    let mut b = Bench::over(scanned, vec![f.clone()], vec![]);
    b.review_all();
    let mut keeps = WorkerKeeps::default();
    counted_all(&mut b, &mut keeps, &Fake::default());
    assert_eq!(b.c.review_size(&f, true), (4096, false));
    // a Keep saved since (nowhere inside: what goes is the same), then the review counts again
    let later = Fake { kept: vec![items[0].join("kept since")], stamp: Some((SystemTime::UNIX_EPOCH, 7)), ..Fake::default() };
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: false, bin_on: true };
    measure(&mut b.c, &a, &b.memory, &later);
    assert!(b.c.is_measuring(), "counted again with the list as it is now");
    counted_all(&mut b, &mut keeps, &later);
    assert_eq!(b.c.review_size(&f, true), (4096, false), "exact with the new list");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The merge's stricter rule in the port: what a sheet showed of a database edit was under the
/// terms it was drawn with. A change of them with the review open (Settings' privacy switch, the
/// ticks and the Recycle Bin setting as they were) drops the receipt with the consents; until
/// the sheet is drawn again, nothing of the edit runs.
#[test]
fn a_change_of_terms_drops_the_drawn_sheets_receipt() {
    privacy_off_on_disk();
    let world = previewing(edit_preview());
    let mut b = Bench::new(vec![], vec![edit_finding()]);
    b.review_all_in(&world);
    draw_sheet(&b);
    assert_eq!(b.c.edit_ceiling(&edit_finding()), Ok(26));
    // Settings' privacy switch changed: the press is refused as changed, the consents asked again
    let a = Active { tree: &b.tree, volumes: &[], report: &b.report, began: SystemTime::now(), privacy_on: false, bin_on: true };
    let mut changed = false;
    let h = Hold { memory: &mut b.memory, memory_error: None, recycle_on: true, procs: &mut b.procs, busy: false, memory_changed: &mut changed };
    assert_eq!(prepare(&mut b.c, Some(&a), h, &b.shown, &world).err(), Some(Refusal::Context));
    assert!(b.c.edit_ceiling(&edit_finding()).is_err(), "the receipt went with the consents");
}

/// Pictures of the review sheet with PR 27's privacy rows: a database edit naming its side files
/// and "Up to" its rows, one held because its browser didn't close cleanly, and a cookie set;
/// dark and light, at 1x and 1.5x: the whole sheet page by page (1000 by 900), and the smallest
/// window (900 by 560) scrolled to its end. Written to `SPRAWL_PICTURE_DIR`; run by hand.
#[test]
#[ignore = "pictures: run by hand with SPRAWL_PICTURE_DIR"]
fn picture_the_sheets_privacy_rows() {
    let Some(dir) = std::env::var_os("SPRAWL_PICTURE_DIR").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&dir).unwrap();
    let clean = edit_finding();
    let mut unclean = edit_finding();
    unclean.path = nowhere().join(r"AppData\Roaming\Mozilla\Firefox\Profiles\work\places.sqlite");
    unclean.title = "Firefox: Browsing history (work)".into();
    unclean.set_action(Action::Edit { part: "privacy.firefox/history".into(), file: unclean.path.clone(), rows: 12 }, false);
    let mut clean = clean;
    clean.title = "Firefox: Browsing history (default-release)".into();
    let cookies = privacy_finding();
    let mut b = Bench::new(vec![cache()], vec![clean.clone(), unclean.clone(), cookies.clone()]);
    b.review_all_in(&previewing(edit_preview()));
    // each part as the executor's preview read it
    let held = sprawl_advisor::clean::Preview { held: Some(sprawl_advisor::privacy::UNCLEAN.into()), ..Default::default() };
    b.shown.parts.insert(key(&unclean.path), ShownPart { values: None, files: Vec::new(), rows: 0, preview: Some(held) });
    let jar = cookies.path.clone();
    let set = sprawl_advisor::clean::Preview { files: 2, biggest: vec![(jar.clone(), 20480), (PathBuf::from(format!("{}-journal", jar.display())), 0)], ..Default::default() };
    b.shown.parts.insert(key(&cookies.path), ShownPart { files: set.biggest.clone(), rows: 0, values: None, preview: Some(set) });
    b.c.toggle_privacy_ok();
    let a = b.active();
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    for dark in [true, false] {
        for scale in [1.0f32, 1.5] {
            for (w, h, end) in [(1000.0f32, 900.0f32, false), (900.0, 560.0, true)] {
                let draw = |scroll: f32, out: Option<&Path>| {
                    let mut gfx = mdshared_ui::gfx::Gfx::new();
                    let mut bmp = mdshared_text::Bitmap::new((w * scale).round() as u32, (h * scale).round() as u32);
                    let geo = {
                        let mut p = mdshared_ui::gfx::Painter::new(&mut bmp, &mut gfx, scale);
                        let (pal, ink) = (crate::look::palette(dark, false), crate::look::ink(dark));
                        p.fill(mdshared_ui::gfx::Rect::new(0.0, 0.0, w, h), pal.page);
                        let t = crate::cleaners_draw::tones(&pal, &ink, false);
                        let mut k: crate::kit::Kit<crate::flow_draw::FlowHit> = crate::kit::Kit { p: &mut p, pal, t, hc: false, hits: Vec::new(), hover: None, held: None };
                        let mut pane = crate::page::lay(w, h, true, crate::page::MapRoom::None).pane;
                        pane.h = h - 10.0 - pane.y;
                        crate::flow_draw::sheet(&mut k, pane, &r, &b.c, true, scroll, Some((500 << 30, 120 << 30)), "C:", None, &|s: &str| s.to_string(), false, &FlowState::default())
                    };
                    if let Some(out) = out {
                        bmp.write_png(out).unwrap();
                    }
                    geo
                };
                let geo = draw(0.0, None);
                let last = (geo.content - geo.view.h).max(0.0);
                // the whole sheet page by page at the larger size; its end at the smallest window
                let scrolls: Vec<f32> = if end { vec![last] } else { (0..).map(|i| (i as f32 * (geo.view.h - 40.0)).min(last)).take_while(|&y| y < last).chain([last]).collect() };
                for (i, scroll) in scrolls.into_iter().enumerate() {
                    let name = format!("sheet-privacy-{}-{}x-{}-{}.png", if dark { "dark" } else { "light" }, scale, w as u32, if end { "end".to_string() } else { format!("p{i}") });
                    draw(scroll, Some(&dir.join(name)));
                }
            }
        }
    }
}

// ---- what names a target is never cut short, at the smallest window ----------------------

/// The Advisor's pane at the smallest window (900 by 560), as the window lays it out.
fn small_pane() -> mdshared_ui::gfx::Rect {
    let mut pane = crate::page::lay(900.0, 560.0, true, crate::page::MapRoom::None).pane;
    pane.h = 560.0 - 10.0 - pane.y;
    pane
}

/// `draw` with a kit on a 900 by 560 bitmap (dark).
fn on_small<T>(draw: impl FnOnce(&mut crate::kit::Kit<crate::flow_draw::FlowHit>) -> T) -> T {
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut bmp = mdshared_text::Bitmap::new(900, 560);
    let mut p = mdshared_ui::gfx::Painter::new(&mut bmp, &mut gfx, 1.0);
    let (pal, ink) = (crate::look::palette(true, false), crate::look::ink(true));
    let t = crate::cleaners_draw::tones(&pal, &ink, false);
    let mut k = crate::kit::Kit { p: &mut p, pal, t, hc: false, hits: Vec::new(), hover: None, held: None };
    draw(&mut k)
}

/// The review of `findings` and `privacy` (each privacy part's file at `file`) as the sheet
/// draws it at the smallest window, with `said` under it.
fn small_sheet(findings: Vec<Finding>, privacy: Vec<Finding>, file: &str, said: Option<&str>) -> crate::flow_draw::SheetGeo {
    let mut b = Bench::new(findings, privacy);
    b.review_all_in(&Fake { preview: RefCell::new(Some(vec![(PathBuf::from(file), 4096)])), ..Fake::default() });
    let a = b.active();
    let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
    on_small(|k| crate::flow_draw::sheet(k, small_pane(), &r, &b.c, true, 0.0, None, "C:", said, &|s: &str| s.to_string(), false, &FlowState::default()))
}

/// A name with no space in it, far wider than the sheet: a path, say.
fn long_name(tag: &str) -> String {
    format!("{tag}-{}", "AppData-Local-Packages-Microsoft.WindowsStore_8wekyb3d8bbwe-LocalCache-".repeat(6))
}

#[test]
fn what_names_an_item_on_the_review_wraps_and_is_never_cut_at_900_by_560() {
    let file = r"C:\Users\Ada\Cookies";
    let base = small_sheet(vec![cache()], vec![privacy_finding()], file, None).content;
    // a row's long title, and the long path under it
    let mut titled = cache();
    titled.title = long_name("title");
    let grown = small_sheet(vec![titled], vec![privacy_finding()], file, None).content;
    assert!(grown >= base + 14.0, "the title takes more lines: {base} -> {grown}");
    let mut pathed = cache();
    pathed.path = nowhere().join(long_name("path"));
    let grown = small_sheet(vec![pathed], vec![privacy_finding()], file, None).content;
    assert!(grown >= base + 14.0, "the path takes more lines: {base} -> {grown}");
    // a held item's long title
    let mut held = compress();
    held.title = long_name("held");
    let with_held = small_sheet(vec![cache(), compress()], vec![privacy_finding()], file, None).content;
    let held_grown = small_sheet(vec![cache(), held], vec![privacy_finding()], file, None).content;
    assert!(held_grown >= with_held + 14.0, "{with_held} -> {held_grown}");
    // a privacy part's long title, and its long exact file
    let mut pf = privacy_finding();
    pf.title = long_name("privacy");
    let privacy_titled = small_sheet(vec![cache()], vec![pf], file, None).content;
    assert!(privacy_titled >= base + 14.0, "{base} -> {privacy_titled}");
    let long_file = format!(r"C:\Users\Ada\{}\Cookies", long_name("file"));
    let filed = small_sheet(vec![cache()], vec![privacy_finding()], &long_file, None).content;
    assert!(filed >= base + 14.0, "{base} -> {filed}");
}

#[test]
fn a_kept_folder_on_the_review_wraps_and_is_never_cut_at_900_by_560() {
    let kept = |name: &str| {
        let mut b = Bench::new(vec![cache()], vec![]);
        b.memory.decisions.push(sprawl_advisor::memory::Decision { path: nowhere().join("cache").join(name), title: "kept".into(), verdict: sprawl_advisor::memory::Verdict::Keep, when: 0, exact: false });
        b.review_all();
        let a = b.active();
        let r = review(&b.c, &a, &b.memory, true, None, SystemTime::now(), &b.shown);
        assert_eq!(r.kept.len(), 1);
        on_small(|k| crate::flow_draw::sheet(k, small_pane(), &r, &b.c, true, 0.0, None, "C:", None, &|s: &str| s.to_string(), false, &FlowState::default())).content
    };
    let (short, long) = (kept("mine"), kept(&long_name("kept")));
    assert!(long >= short + 14.0, "{short} -> {long}");
}

#[test]
fn a_long_refusal_scrolls_with_the_review_and_leaves_its_room_at_900_by_560() {
    let file = r"C:\Users\Ada\Cookies";
    let quiet = small_sheet(vec![cache()], vec![], file, None);
    let held: Vec<String> = (0..30).map(|i| format!("item {i}: not cleaned, it changed since the review")).collect();
    let refusal = Refusal::NothingPassed(held).words().unwrap();
    let said = small_sheet(vec![cache()], vec![], file, Some(&refusal));
    assert_eq!(said.view.h, quiet.view.h, "the buttons' footer keeps its height: the review keeps its room");
    assert!(said.content > quiet.content + 3.0 * 14.0, "the message is in what scrolls");
    // a one-line message stays by the button
    let short = small_sheet(vec![cache()], vec![], file, Some("Tick the box first."));
    assert!(short.view.h < quiet.view.h && short.content == quiet.content);
}

#[test]
fn a_refusal_brings_the_sheet_to_its_end() {
    use crate::flow_draw::FlowHit;
    let mut b = Bench::new(vec![cache()], vec![]);
    b.review_all();
    b.memory_error = Some("x".into());
    let mut flow = FlowState::default();
    act_on(&mut b, &mut flow, FlowHit::Run, &Fake::default());
    assert!(flow.said.is_some() && flow.sheet_scroll >= 1.0e6, "the page's draw brings it back to the end");
}

#[test]
fn a_registry_parts_title_on_the_result_wraps_and_is_never_cut() {
    let content = |title: &str| {
        let d = sprawl_shell::cleanup_logic::Done { registry: vec![sprawl_advisor::regclean::Done { part: "registry.p".into(), title: title.into(), removed: 2, backup: PathBuf::from("b.reg"), record: sprawl_advisor::regclean::BackupRecord::Removed(vec![0, 1]) }], ..Default::default() };
        let mut pane = small_pane();
        pane.w = 396.0;
        on_small(|k| crate::flow_draw::done_pane(k, pane, &d, &[], None, None, None, None, 0.0))
    };
    let (short, long) = (content("Run box history"), content(&long_name("part")));
    assert!(long >= short + 14.0, "{short} -> {long}");
}

// ---- a real clean-up, on a fixture profile only ------------------------------------------

/// Where a fixture is made: `SPRAWL_FIXTURE_BASE` (the session's scratch folder), else the
/// system's temporary folder. Never under Documents (where every file counts as the user's own).
pub(crate) fn fixture_base() -> PathBuf {
    let base = std::env::var_os("SPRAWL_FIXTURE_BASE").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&base).unwrap();
    // as Windows resolves it, long names and all: a runner's TEMP can be a short 8.3 form
    // (C:\Users\RUNNER~1\...), and a path that isn't its own final path is refused by the run, so
    // counted as nothing ([`a_short_form_path_counts_what_the_run_takes_of_it_nothing`])
    resolved(&base)
}

/// `p` as Windows resolves it: its deepest folder that is there, through every link and short
/// name, with the rest after it (a part that climbs, `..`, is refused). Two of these compare by
/// where they are, not by how they were written.
pub(crate) fn resolved(p: &Path) -> PathBuf {
    assert!(!p.components().any(|c| c == std::path::Component::ParentDir), "{} climbs out", p.display());
    let mut rest = Vec::new();
    let mut at = p.to_path_buf();
    loop {
        if let Ok(real) = std::fs::canonicalize(&at) {
            // written as a drive path again (C:\...), as the rest of Windows writes it
            let text = real.to_string_lossy();
            let real = match text.strip_prefix(r"\\?\") {
                Some(plain) if plain.as_bytes().get(1) == Some(&b':') => PathBuf::from(plain),
                _ => real,
            };
            return rest.iter().rev().fold(real, |acc, c: &std::ffi::OsString| acc.join(c));
        }
        match (at.file_name().map(|n| n.to_os_string()), at.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                at = parent.to_path_buf();
            }
            _ => panic!("{} has no folder that is there", p.display()),
        }
    }
}

/// Folder `name` in `base`, made new: one already there is never written into nor taken
/// away (the test stops instead).
pub(crate) fn fresh_dir(base: &Path, name: &str) -> PathBuf {
    std::fs::create_dir_all(base).unwrap();
    let p = base.join(name);
    std::fs::create_dir(&p).unwrap_or_else(|e| panic!("{} is new ({e})", p.display()));
    p
}

pub(crate) fn write(p: &Path, len: u64, age_days: u64) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let f = std::fs::File::create(p).unwrap();
    f.set_len(len).unwrap();
    drop(f);
    // made, written, opened and changed that long ago: a clean-up that keeps what is recent sees
    // it so (Clear counts a file's change time too since PR 23)
    age_all(p, age_days);
}

/// A folder made, changed and opened `age_days` ago (after its files were written).
pub(crate) fn age_dir(p: &Path, age_days: u64) {
    age_all(p, age_days);
}

/// All four times of the file or folder at `p` set to `age_days` ago, its change time too
/// (which std can't set: `SetFileInformationByHandle`, FileBasicInfo).
fn age_all(p: &Path, age_days: u64) {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    struct Basic {
        created: i64,
        accessed: i64,
        written: i64,
        changed: i64,
        attrs: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn SetFileInformationByHandle(file: *mut core::ffi::c_void, class: i32, info: *const core::ffi::c_void, size: u32) -> i32;
    }
    let at = SystemTime::now() - Duration::from_secs(age_days * 86_400);
    // a FILETIME: 100 ns since 1601
    let t = (at.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos() / 100) as i64 + 116_444_736_000_000_000;
    // FILE_WRITE_ATTRIBUTES; FILE_FLAG_BACKUP_SEMANTICS (a folder opens too)
    let f = std::fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(p).unwrap();
    let basic = Basic { created: t, accessed: t, written: t, changed: t, attrs: 0 };
    let ok = unsafe { SetFileInformationByHandle(f.as_raw_handle().cast(), 0, (&basic as *const Basic).cast(), std::mem::size_of::<Basic>() as u32) };
    assert!(ok != 0, "{}: {}", p.display(), std::io::Error::last_os_error());
}

/// The fixture's profile: old temporary files and a crash dump (what goes), a new temporary file
/// (kept: newer than a week), and a document (never touched).
pub(crate) fn build_fixture(fx: &Path) -> PathBuf {
    let home = fx.join(r"Users\Ada");
    let local = home.join(r"AppData\Local");
    write(&local.join(r"Temp\old-a.tmp"), 2 << 20, 30);
    write(&local.join(r"Temp\setup\old-b.log"), 3 << 20, 30);
    write(&local.join(r"Temp\new.tmp"), 1 << 20, 0);
    age_dir(&local.join(r"Temp\setup"), 30);
    write(&local.join(r"CrashDumps\app.exe.4242.dmp"), 12 << 20, 30);
    write(&home.join(r"Documents\mine.txt"), 4096, 30);
    std::fs::create_dir_all(home.join(r"AppData\Roaming")).unwrap();
    std::fs::create_dir_all(fx.join("tmp")).unwrap();
    home
}

/// The parent's side: makes a fixture outside Documents, runs test `child` in a process of its own
/// with every profile folder pointed inside it, hands what is on disk afterwards to `check`
/// (with what the child printed), and takes the fixture away.
pub(crate) fn with_fixture(child: &str, check: impl FnOnce(&Path, &str)) {
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    // the base as Windows resolves it, handed to the child as it is (the child's own TEMP is
    // the fixture's, so it could not work the base out again)
    std::fs::create_dir_all(fixture_base()).unwrap();
    let base = resolved(&fixture_base());
    let fx = base.join(format!("{FIXTURE_PREFIX}{}-{stamp}", std::process::id()));
    if let Some(docs) = std::env::var_os("USERPROFILE").map(|h| resolved(&PathBuf::from(h).join("Documents"))) {
        assert!(!fx.starts_with(&docs), "a fixture is never made under Documents");
    }
    // made fresh: a folder already there is never written into, nor taken away after
    let fx = fresh_dir(&base, &fx.file_name().unwrap().to_string_lossy());
    let _cleanup = crate::TestCleanup::Dir(fx.clone());
    std::fs::write(fx.join(FIXTURE_MARK), b"sprawl test fixture").unwrap();
    let home = build_fixture(&fx);
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([child, "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env("SPRAWL_FLOW_CHILD", &fx)
        .env("SPRAWL_FIXTURE_BASE", &base)
        .env("USERPROFILE", &home)
        .env("APPDATA", home.join(r"AppData\Roaming"))
        .env("LOCALAPPDATA", home.join(r"AppData\Local"))
        .env("SystemDrive", &fx)
        .env("HOMEDRIVE", &fx)
        .env("HOMEPATH", r"\Users\Ada")
        .env("TEMP", fx.join("tmp"))
        .env("TMP", fx.join("tmp"))
        .output()
        .unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let ok = out.status.success() && said.contains("1 passed");
    let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(&home, &said)));
    let _ = std::fs::remove_dir_all(&fx);
    assert!(ok, "the child failed:\n{said}");
    if let Err(e) = checked {
        std::panic::resume_unwind(e);
    }
}

#[test]
fn a_real_clean_up_runs_on_a_fixture_profile_and_only_there() {
    with_fixture("clean_flow::tests::child_cleans_its_fixture", |home, said| {
        let local = home.join(r"AppData\Local");
        assert!(!local.join(r"Temp\old-a.tmp").exists() && !local.join(r"Temp\setup\old-b.log").exists(), "what was reviewed went:\n{said}");
        assert!(!local.join(r"CrashDumps\app.exe.4242.dmp").exists());
        assert!(local.join(r"Temp\new.tmp").exists(), "a temporary file newer than a week stays");
        assert!(home.join(r"Documents\mine.txt").exists(), "nothing else is touched");
        let logs = std::fs::read_dir(local.join(r"Sprawl\Cleanup logs")).map(|d| d.count()).unwrap_or(0);
        assert_eq!(logs, 1, "the run's record is written in the fixture's own LOCALAPPDATA");
    });
}

#[test]
fn stop_ends_the_run_after_the_item_in_hand_on_a_fixture() {
    with_fixture("clean_flow::tests::child_stops_its_clean_up", |home, said| {
        assert!(said.contains("child stopped"), "{said}");
        assert!(home.join(r"Documents\mine.txt").exists());
    });
}

/// Round 2 on PR 36: what a press plans for a database edit is what the drawn sheet showed: the
/// edit's rows (its ceiling) and what its work is bound to are the sheet's 26, not the 30 the
/// scan found. On a fixture profile in a child process (an edit's checks read the account's
/// AppData); nothing runs, only the plan is made.
#[test]
fn a_planned_edit_takes_the_rows_the_drawn_sheet_showed() {
    with_fixture("clean_flow::tests::child_plans_an_edit", |_, said| {
        assert!(said.contains("child planned Edit 26, Rows(26)"), "{said}");
    });
}

/// The child of the planned edit's test: a Firefox history database in the fixture's AppData,
/// in the scan, reviewed with 26 rows shown, the sheet drawn, the consent given, the press
/// planned.
#[test]
#[ignore = "run by a_planned_edit_takes_the_rows_the_drawn_sheet_showed, in a process of its own"]
fn child_plans_an_edit() {
    let fx = child_fixture();
    let db = PathBuf::from(std::env::var_os("APPDATA").unwrap()).join(r"Mozilla\Firefox\Profiles\p\places.sqlite");
    write(&db, 4096, 30);
    let tree = Arc::new(sprawl_core::scan_auto(&fx, &sprawl_core::Progress::new()).unwrap());
    let mut f = edit_finding();
    f.path = db.clone();
    f.set_action(Action::Edit { part: "privacy.firefox/history".into(), file: db.clone(), rows: 30 }, false);
    let preview = sprawl_advisor::clean::Preview { files: 1, logical: 4096, biggest: vec![(db.clone(), 4096)], rows: 26, ..Default::default() };
    let world = previewing(preview);
    let mut b = Bench { c: Cleanup::default(), tree, report: report(vec![], vec![f.clone()]), memory: Memory::fresh(), memory_error: None, procs: None, busy: false, shown: PrivacyShown::default() };
    b.review_all_in(&world);
    draw_sheet(&b);
    b.c.toggle_privacy_ok();
    let p = b.plan(&world).unwrap_or_else(|e| panic!("every gate passes: {e:?}"));
    assert!(p.held.is_empty(), "{:?}", p.held);
    let (actions, shown) = (p.plan.actions(), p.plan.shown());
    assert_eq!(actions.len(), 1);
    let Action::Edit { rows, file, .. } = actions[0] else { panic!("{:?}", actions[0]) };
    assert_eq!(file, &db);
    assert_eq!(shown[0], Some(&sprawl_advisor::clean::Shown::Rows(26)));
    println!("child planned Edit {rows}, {:?}", shown[0].unwrap());
}

/// A fixture's folder name starts so, and the parent leaves this file in it.
const FIXTURE_PREFIX: &str = "sprawl-flow-fixture-";
const FIXTURE_MARK: &str = "sprawl-fixture.txt";

/// A child's fixture, checked before anything is written: the parent's folder (named as the
/// parent names them, inside the fixture base, with the parent's mark in it), and every root a
/// clean-up writes to or under (the profile, its two AppData folders, the temporary folders,
/// Downloads) inside it.
pub(crate) fn child_fixture() -> PathBuf {
    let given = PathBuf::from(std::env::var_os("SPRAWL_FLOW_CHILD").expect("only as the parent's child"));
    let base = PathBuf::from(std::env::var_os("SPRAWL_FIXTURE_BASE").expect("the parent hands its fixture base"));
    if let Err(why) = fixture_checked(&given, &base, &|v| std::env::var_os(v).map(PathBuf::from), &std::env::temp_dir()) {
        panic!("{why}");
    }
    given
}

/// [`child_fixture`]'s checks, of `given` in `base` with the environment `var` and the
/// temporary folder `temp`: by where each folder is (through links and short names), never by
/// how it is written.
pub(crate) fn fixture_checked(given: &Path, base: &Path, var: &dyn Fn(&str) -> Option<PathBuf>, temp: &Path) -> Result<(), String> {
    let (fx, base) = (resolved(given), resolved(base));
    let name = fx.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if !name.starts_with(FIXTURE_PREFIX) || fx.parent() != Some(base.as_path()) {
        return Err(format!("{} is not a fixture's folder in {}", fx.display(), base.display()));
    }
    if !fx.join(FIXTURE_MARK).is_file() {
        return Err(format!("the parent's mark is not in {}", fx.display()));
    }
    for v in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "SystemDrive"] {
        let p = var(v).ok_or_else(|| format!("{v} is not set"))?;
        if !resolved(&p).starts_with(&fx) {
            return Err(format!("{v} ({}) is not inside the fixture", p.display()));
        }
    }
    let downloads = var("USERPROFILE").unwrap_or_default().join("Downloads");
    if !resolved(&downloads).starts_with(&fx) || !resolved(temp).starts_with(&fx) {
        return Err("Downloads or the temporary folder is not inside the fixture".into());
    }
    Ok(())
}

/// The fixture read as a scan, the Advisor's report on it, and its two findings ticked
/// (temporary files, crash dumps), for a child.
fn child_bench() -> (Bench, SystemTime) {
    let fx = child_fixture();
    let began = SystemTime::now();
    let tree = Arc::new(sprawl_core::scan_auto(&fx, &sprawl_core::Progress::new()).unwrap());
    let memory = Memory::load_app().unwrap();
    let (report, _) = sprawl_shell::advisor_report::analyse(&tree, 7, &memory, false, 0, || false);
    let want = |rule: &str| report.findings.iter().position(|f| matches!(&f.source, Source::Rule(id) if id == rule)).unwrap_or_else(|| panic!("no {rule} in {:?}", report.findings.iter().map(|f| &f.source).collect::<Vec<_>>()));
    let (temp, dumps) = (want("win.user-temp"), want("win.crash-dumps"));
    let mut b = Bench { c: Cleanup::default(), tree, report, memory, memory_error: None, procs: None, busy: false, shown: PrivacyShown::default() };
    let keys = vec![key(&b.report.findings[temp].path), key(&b.report.findings[dumps].path)];
    b.c.tick_many(keys);
    (b, began)
}

/// The child of the Stop test: Stop pressed as soon as the run starts. Nothing after the item in
/// hand starts; what never started stays on disk and stays ticked; the result says it stopped.
#[test]
#[ignore = "run by stop_ends_the_run_after_the_item_in_hand_on_a_fixture, in a process of its own"]
fn child_stops_its_clean_up() {
    let (mut b, began) = child_bench();
    let volumes = sprawl_shell::drives::volume_stamp(&b.tree.root_path).unwrap();
    let a = Active { tree: &b.tree, volumes: std::slice::from_ref(&volumes), report: &b.report, began, privacy_on: false, bin_on: false };
    sync(&mut b.c, Some(&a));
    assert_eq!(open_review(&mut b.c, &a, &b.memory, &mut b.procs, &Live { sealed: false }, true), Opened::Review);
    let mut changed = false;
    let h = Hold { memory: &mut b.memory, memory_error: None, recycle_on: false, procs: &mut b.procs, busy: false, memory_changed: &mut changed };
    start(&mut b.c, Some(&a), h, &PrivacyShown::default(), &Live { sealed: false }).expect("every gate passes");
    stop(&mut b.c);
    let items: Vec<(PathBuf, String)> = b.c.running().unwrap().items().iter().map(|it| (it.path.clone(), key(&it.path))).collect();
    let mut ended = false;
    let mut waiting: Vec<(PathBuf, String)> = Vec::new();
    for _ in 0..1500 {
        // what has not started when the run ends never will
        if let Some(run) = b.c.running() {
            waiting = run.items().iter().filter(|it| matches!(it.state, sprawl_shell::cleanup_logic::ItemState::Waiting)).map(|it| (it.path.clone(), key(&it.path))).collect();
        }
        if poll(&mut b.c, &mut b.memory, &mut WorkerKeeps::default(), &Live { sealed: false }).ended.is_some() {
            ended = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(ended);
    let d = b.c.done().unwrap();
    assert!(d.stopped, "the result says it was stopped");
    assert!(d.headline(&crate::listing::size).starts_with("Stopped."), "{}", d.headline(&crate::listing::size));
    for (path, k) in &waiting {
        assert!(path.exists(), "{} never started and is still there", path.display());
        assert!(b.c.ticked().contains(k), "what never started stays ticked");
    }
    assert_eq!(items.len(), 2);
    assert!(!waiting.is_empty(), "Stop pressed at once: an item after the one in hand never started");
    println!("child stopped ({} of 2 never started)", waiting.len());
}

/// The child: only ever inside the fixture the parent made. It reads the fixture as a scan, makes
/// the Advisor's report on it, ticks the two findings, opens the review, consents, presses, and
/// waits for the result.
#[test]
#[ignore = "run by a_real_clean_up_runs_on_a_fixture_profile_and_only_there, in a process of its own"]
fn child_cleans_its_fixture() {
    let (mut b, began) = child_bench();
    let volumes = sprawl_shell::drives::volume_stamp(&b.tree.root_path).unwrap();
    let a = Active { tree: &b.tree, volumes: std::slice::from_ref(&volumes), report: &b.report, began, privacy_on: false, bin_on: false };
    sync(&mut b.c, Some(&a));
    assert_eq!(open_review(&mut b.c, &a, &b.memory, &mut b.procs, &Live { sealed: false }, true), Opened::Review);
    // the counts of the "up to" item come in
    for _ in 0..200 {
        if !b.c.is_measuring() {
            break;
        }
        poll(&mut b.c, &mut b.memory, &mut WorkerKeeps::default(), &Live { sealed: false });
        std::thread::sleep(Duration::from_millis(20));
    }
    let shown = review(&b.c, &a, &b.memory, false, b.procs.as_ref().map(|(_, p)| p), SystemTime::now(), &PrivacyShown::default());
    assert!(shown.held.is_empty(), "{:?}", shown.held.iter().map(|h| &h.1).collect::<Vec<_>>());
    assert!(shown.can_run && !shown.own, "green items: no box to tick");
    let mut changed = false;
    let h = Hold { memory: &mut b.memory, memory_error: None, recycle_on: false, procs: &mut b.procs, busy: false, memory_changed: &mut changed };
    let started = start(&mut b.c, Some(&a), h, &PrivacyShown::default(), &Live { sealed: false }).expect("every gate passes");
    // what runs is exactly what the review showed
    let running: HashSet<String> = b.c.running().unwrap().items().iter().map(|it| key(&it.path)).collect();
    let reviewed: HashSet<String> = shown.picked.iter().map(|(_, f)| key(&f.path)).collect();
    assert_eq!(running, reviewed);
    assert_eq!(started.paths.len(), 2);
    let mut ended = None;
    for _ in 0..1500 {
        let p = poll(&mut b.c, &mut b.memory, &mut WorkerKeeps::default(), &Live { sealed: false });
        if let Some(e) = p.ended {
            ended = Some(e);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let ended = ended.expect("the run ended");
    let d = b.c.done().expect("a result");
    assert!(!d.stopped);
    assert_eq!(d.freed, (2 << 20) + (3 << 20) + (12 << 20), "the result's numbers: kept new {} chosen {} protected {} {:?}", d.kept_new, d.kept_chosen, d.kept_protected, d.problems);
    assert_eq!(d.items, 2);
    assert!(d.problems.is_empty(), "{:?}", d.problems);
    assert_eq!(d.headline(&crate::listing::size), format!("Freed {} from 2 items.", crate::listing::size((2 << 20) + (3 << 20) + (12 << 20))));
    assert!(matches!(d.log, Some(Ok(_))), "{:?}", d.log);
    assert_eq!(ended.rescans.len(), 2, "each item's folder read again");
    assert!(b.c.ticked().is_empty(), "what ran is unticked");
    println!("child done");
}
