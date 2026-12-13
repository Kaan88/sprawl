//! The Cleaners page's tests: its state, its ticks and their memory, its reads and saves, and
//! its layout at the window's sizes. Nothing here reads the user's profile or writes their
//! memory: the pages are sealed, and the readers and writers are the tests' own.

use super::*;
use crate::look;
use crate::page::View;
use mdshared_ui::gfx::Gfx;
use sprawl_advisor::clean::Action;
use sprawl_advisor::{Remedy, RulePack};
use sprawl_core::{Node, ScanMethod};
use std::collections::BTreeSet;
use std::sync::Mutex;

/// This account's own folder (another account's would not be tickable).
fn home() -> PathBuf {
    PathBuf::from(r"X:\SprawlFixture\Account")
}

fn places() -> sprawl_advisor::privacy::Places {
    sprawl_advisor::privacy::Places { local: home().join(r"AppData\Local"), roaming: home().join(r"AppData\Roaming") }
}

fn finding_at(rule: &str, path: PathBuf, bytes: u64, risk: Risk) -> Finding {
    let mut f = Finding {
        path: path.clone(),
        owner: None,
        bytes,
        risk,
        remedy: Remedy::Delete,
        command: None,
        title: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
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

fn finding(rule: &str, rel: &str, bytes: u64, risk: Risk) -> Finding {
    finding_at(rule, home().join(rel), bytes, risk)
}

const MB: u64 = 1 << 20;
const FF_CACHE: &str = r"AppData\Local\Mozilla\Firefox\Profiles\a.default\cache2";
const FF_START: &str = r"AppData\Local\Mozilla\Firefox\Profiles\a.default\startupCache";
const CHROME: &str = r"AppData\Local\Google\Chrome\User Data\Default\Cache";
const DISCORD: &str = r"AppData\Roaming\discord\Cache";
const SLACK: &str = r"AppData\Roaming\Slack\Cache";

/// The findings as the read makes them, over the built-in cleaners: Firefox's two parts,
/// Chrome's cache (amber), Discord's, and Slack's two: its cache, which the safety checks
/// raised to orange, and its logs, in another account's folder (they can't be ticked).
fn findings() -> Vec<Finding> {
    let other = PathBuf::from(r"X:\Users\Someone Else");
    let mut logs = finding_at("app.slack/logs", other.join(r"AppData\Roaming\Slack\logs"), 50 * MB, Risk::Green);
    logs.set_action(Action::Tool { command: "Remove-Item x".into() }, false);
    vec![
        finding("web.firefox-cache", FF_CACHE, 600 * MB, Risk::Green),
        finding("app.firefox/startup", FF_START, 30 * MB, Risk::Green),
        finding("app.chrome/cache", CHROME, 2 << 30, Risk::Amber),
        finding("app.discord/cache", DISCORD, 1 << 30, Risk::Green),
        finding("app.slack/cache", SLACK, 300 * MB, Risk::Orange),
        logs,
    ]
}

/// Chrome's cookies, as a privacy part of this account's browser.
fn cookies() -> Finding {
    let local = places().local;
    let id = sprawl_advisor::cleaners::part_rule_id("privacy.chrome", "cookies");
    let mut f = finding_at(&id, local.join(r"Google\Chrome\User Data\Default\Network\Cookies"), 2 * MB, Risk::Amber);
    f.title = "Cookies".into();
    f
}

fn report_of(gen: u64, findings: Vec<Finding>, privacy: Vec<Finding>) -> Report {
    let catalogue = sprawl_advisor::cleaners::catalogue_with(&[RulePack::builtin()], !privacy.is_empty());
    let found: HashSet<&str> = findings.iter().filter_map(|f| if let Source::Rule(id) = &f.source { Some(id.as_str()) } else { None }).collect();
    let presence = catalogue.iter().map(|d| if d.parts.iter().any(|p| found.contains(p.rule.as_str())) { Presence::InScan } else { Presence::Absent }).collect();
    let n = findings.len();
    let privacy_rows = sprawl_shell::advisor_findings::fixture_privacy_rows(&privacy, &places());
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
        privacy_on: !privacy.is_empty(),
        privacy,
        privacy_held: Vec::new(),
        privacy_rows,
        registry_counts: Default::default(),
        findings,
    }
}

fn tree() -> Arc<Tree> {
    Arc::new(Tree { volumes: Vec::new(), root_path: home(), nodes: vec![Node { is_dir: true, ..Default::default() }], errors: 0, method: ScanMethod::Walk })
}

/// A read of `report` over `tree`, for the Advisor's tests (the shared ticks' other page).
pub(crate) fn own_with(tree: Arc<Tree>, report: Report) -> Own {
    let eligibility = TickEligibility::gather(&report, Some(&home()), |f| fixture_tool_held(f, false));
    let volumes = sprawl_shell::drives::volume_stamp(&tree.root_path).into_iter().collect();
    Own { tree, volumes, report, began: SystemTime::now(), roots: 0, unread: Vec::new(), derived: Derived::default(), eligibility }
}

fn own_of(report: Report) -> Own {
    let eligibility = TickEligibility::gather(&report, Some(&home()), |f| fixture_tool_held(f, false));
    Own { tree: tree(), volumes: Vec::new(), report, began: SystemTime::now(), roots: 3, unread: Vec::new(), derived: Derived::default(), eligibility }
}

fn own(gen: u64) -> Own {
    own_of(report_of(gen, findings(), Vec::new()))
}

/// A page with a read taken, whose memory was read; it writes nothing (no sink).
pub(crate) fn page() -> CleanersPage {
    let mut pg = CleanersPage::new();
    pg.inline = true;
    pg.take(own(OWN_GEN + 1));
    pg
}

#[test]
fn cleaners_ai_suggestions_wait_for_a_tick_and_never_open_a_review() {
    use sprawl_advisor::llm::agent::ChatEvent;
    use crate::ask_ai::{Hit as AiHit, Message};
    let mut pg = page();
    let part = pg.rows.iter().flat_map(|c| &c.parts).find(|p| {
        p.findings.iter().any(|&i| pg.auto_takes(pg.report().unwrap(), i))
    }).unwrap().key.clone();
    let (tx, _) = pg.ai.fixture(pg.report().unwrap().tree);
    tx.send(Message::Event(ChatEvent::Suggest {
        parts: vec![part, "privacy.chrome/cookies".into(), "missing/cache".into()],
        why: "Try the cache.".into(), reasons: Vec::new(),
    })).unwrap();
    assert!(pg.poll_ai());
    assert!(pg.cleanup.ticked().is_empty());
    pg.act(&Hit::Ai(AiHit::TickSuggested));
    assert!(!pg.cleanup.ticked().is_empty());
    assert!(pg.cleanup.privacy_ticked().is_empty());
    assert!(!pg.cleanup.is_reviewing() && pg.cleanup.running().is_none());
}

#[test]
fn cleaners_ai_ticks_only_nonempty_parts_whose_tickable_findings_all_qualify() {
    use sprawl_advisor::llm::agent::ChatEvent;
    use crate::ask_ai::{Hit as AiHit, Message};
    let discord = "app.discord/cache";
    let chrome = "app.chrome/cache";
    let firefox = "web.firefox-cache";
    let quiet = finding(chrome, &format!("{CHROME}-second"), MB, Risk::Amber);
    let mut report = report_of(OWN_GEN + 1, vec![
        finding(discord, DISCORD, MB, Risk::Green),
        finding(chrome, CHROME, MB, Risk::Amber), quiet.clone(),
        finding(firefox, FF_CACHE, 0, Risk::Green),
    ], Vec::new());
    report.quiet.insert(key(&quiet.path));
    let mut pg = CleanersPage::new();
    pg.inline = true;
    pg.take(own_of(report));
    let (tx, _) = pg.ai.fixture(pg.report().unwrap().tree);
    tx.send(Message::Event(ChatEvent::Suggest {
        parts: [discord, chrome, firefox].map(str::to_string).to_vec(),
        why: "Fixture suggestion.".into(), reasons: Vec::new(),
    })).unwrap();
    assert!(pg.poll_ai());
    pg.act(&Hit::Ai(AiHit::TickSuggested));
    assert_eq!(pg.cleanup.ticked(), &[key(&home().join(DISCORD))].into_iter().collect());
}

#[test]
fn cleaner_part_details_keep_the_reply_with_the_part_that_was_asked_about() {
    use sprawl_advisor::llm::agent::ChatEvent;
    use crate::ask_ai::{Hit as AiHit, Message};
    let mut pg = page();
    let mut parts = pg.rows.iter().flat_map(|c| &c.parts).filter(|p| !p.findings.is_empty());
    let first = parts.next().unwrap().key.clone();
    let other = parts.next().unwrap().key.clone();
    pg.act(&Hit::Part(first.clone()));
    let (_, before) = drawn(&mut pg, 1360.0, 860.0, false);
    let (tx, _) = pg.ai.fixture_for(pg.report().unwrap().tree, Some(first.clone()));
    pg.act(&Hit::Part(other.clone()));
    tx.send(Message::Event(ChatEvent::Reply("This part removes regenerable data.".into()))).unwrap();
    assert!(pg.poll_ai());
    assert!(pg.ai.row_reply(&other).is_none());
    pg.act(&Hit::Part(first));
    let (_, after) = drawn(&mut pg, 1360.0, 860.0, false);
    assert!(after.side_content > before.side_content);
    pg.act(&Hit::Ai(AiHit::Clear));
    let (_, cleared) = drawn(&mut pg, 1360.0, 860.0, false);
    assert_eq!(cleared.side_content, before.side_content);
    assert!(pg.cleanup.ticked().is_empty() && !pg.cleanup.is_reviewing());
}

pub(crate) type Saved = Arc<Mutex<Vec<(Memory, Memory)>>>;

/// A memory writer that keeps what it was asked to write (mine, base), or fails.
fn sink(fail: bool) -> (Sink, Saved) {
    let saved: Saved = Arc::default();
    let s = saved.clone();
    (
        Arc::new(move |mine: &Memory, base: &Memory| {
            s.lock().unwrap().push((mine.clone(), base.clone()));
            if fail { Err("the disk is full".into()) } else { Ok(mine.clone()) }
        }),
        saved,
    )
}

/// A page that writes its memory to `sink`, with a read memory to merge with.
fn saving_page(sink: Sink) -> CleanersPage {
    let mut pg = CleanersPage::new().wired(None, Some(sink), None);
    pg.inline = true;
    pg.memory_base = Some(pg.memory.clone());
    pg.take(own(OWN_GEN + 1));
    pg
}

#[test]
fn forgetting_ai_notes_saves_the_model_labels_only_and_rolls_back_on_failure() {
    use sprawl_advisor::memory::{From, Label, Proposal};
    for fail in [false, true] {
        let (sink, written) = sink(fail);
        let mut pg = saving_page(sink);
        pg.policy = Policy::LIVE;
        pg.memory.labels = vec![
            Label { pattern: r"C:\Demo\One".into(), label: "Mine".into(), from: From::You },
            Label { pattern: r"C:\Demo\Two".into(), label: "AI".into(), from: From::Model },
        ];
        pg.memory.proposals.push(Proposal {
            id: "local.pending".into(), title: "Pending".into(), why: "A fixture".into(),
            paths: vec![r"C:\Demo\Two".into()], risk: Risk::Amber,
            remedy: sprawl_advisor::Remedy::Info, min_bytes: None,
        });
        let before = pg.memory.clone();
        let result = pg.forget_ai_notes();
        assert_eq!(written.lock().unwrap()[0].0.model_notes(), 0);
        if fail {
            assert!(result.is_err());
            assert_eq!(pg.memory, before);
        } else {
            assert_eq!(result.unwrap(), 2);
            assert_eq!(pg.memory.labels, vec![before.labels[0].clone()]);
            assert!(pg.memory.proposals.is_empty());
            assert!(pg.memory.check_owed());
        }
    }
}

pub(crate) fn queued_saves_for_close() -> (CleanersPage, Saved) {
    let saved: Saved = Arc::default();
    let writes = saved.clone();
    let mut pg = saving_page(Arc::new(move |mine, base| {
        writes.lock().unwrap().push((mine.clone(), base.clone()));
        if mine.cleaner_ticks.len() > 1 { Err("test failure".into()) } else { Ok(mine.clone()) }
    }));
    pg.inline = false;
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    pg.act(&Hit::PartTick("app.firefox/startup".into()));
    assert!(pg.saves.again);
    (pg, saved)
}

pub(crate) fn blocked_save_for_close() -> (CleanersPage, std::sync::mpsc::Sender<()>) {
    let (release, blocked) = channel();
    let blocked = Mutex::new(blocked);
    let mut pg = saving_page(Arc::new(move |_, _| {
        blocked.lock().unwrap().recv_timeout(Duration::from_secs(5)).map_err(|e| e.to_string()).map(|()| Memory::fresh())
    }));
    pg.inline = false;
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    assert!(pg.saves.going.is_some());
    (pg, release)
}

pub(crate) fn process_timer_page(now: Instant) -> (CleanersPage, Receiver<()>) {
    let (sent, ran) = channel();
    let mut pg = page().wired(None, None, Some(Arc::new(move || {
        sent.send(()).unwrap();
        Some(HashSet::new())
    })));
    pg.inline = false;
    pg.visible = true;
    pg.procs = Some((now, Some(HashSet::new())));
    (pg, ran)
}

type Jobs = Arc<Mutex<Vec<Option<Memory>>>>;

/// A reader that answers with `make(gen)` and keeps the memory each job was given.
fn reader(make: impl Fn(u64) -> Answer + Send + Sync + 'static) -> (Reader, Jobs) {
    let jobs: Jobs = Arc::default();
    let j = jobs.clone();
    (
        Arc::new(move |job: Job| {
            j.lock().unwrap().push(job.memory.clone());
            make(job.gen)
        }),
        jobs,
    )
}

fn ok(gen: u64) -> Answer {
    Answer { memory: None, procs: Some((Instant::now(), Some(HashSet::new()))), own: Ok(own(gen)) }
}

/// A reader that answers with this file's report, for the window's tests.
pub(crate) fn ok_reader() -> Reader {
    reader(ok).0
}

/// The page drawn in a window `w` by `h` (dark), for the window's tests.
pub(crate) fn draw_for(pg: &mut CleanersPage, w: f32, h: f32) -> Geo {
    drawn(pg, w, h, true).1
}

fn keys(rels: &[&str]) -> BTreeSet<String> {
    rels.iter().map(|r| key(&home().join(r))).collect()
}

fn row(pg: &CleanersPage, id: &str) -> usize {
    pg.rows.iter().position(|c| c.id == id).unwrap()
}

fn part<'a>(pg: &'a CleanersPage, k: &str) -> (&'a ClRow, &'a PartRow) {
    pg.part_by_key(k).unwrap()
}

fn running(exe: &str) -> Option<(Instant, Option<HashSet<String>>)> {
    Some((Instant::now(), Some([exe.to_string()].into_iter().collect())))
}

#[test]
fn the_rows_and_the_totals_are_the_reports() {
    let pg = page();
    // the applications with something here, in GROUPS' order, the biggest first in a kind
    let ids: Vec<&str> = pg.rows.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["app.chrome", "app.firefox", "app.discord", "app.slack"]);
    let (total, apps, _) = pg.total();
    assert_eq!((total, apps), (630 * MB + (2 << 30) + (1 << 30) + 350 * MB, 4));
    // the rail: Browsers and Chat, with their applications and sizes
    let kinds: Vec<(&str, usize, u64)> = pg.kinds().into_iter().map(|(g, n, b, _)| (GROUPS[g], n, b)).collect();
    assert_eq!(kinds, [("Browsers", 2, (2 << 30) + 630 * MB), ("Chat", 2, (1 << 30) + 350 * MB)]);
    assert_eq!(pg.count(), Some(4));
    // a kind picked in the rail shows only its applications
    let mut pg = pg;
    pg.act(&Hit::Rail(Entry::Kind(GROUPS.iter().position(|g| *g == "Chat").unwrap())));
    assert_eq!(pg.shown_rows(), vec![row(&pg, "app.discord"), row(&pg, "app.slack")]);
}

#[test]
fn fixture_ticks_ignore_both_ambient_profile_values() {
    const CHILD: &str = "SPRAWL_TEST_FIXTURE_TICK_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let mut firefox = findings().remove(0);
        let account = PathBuf::from(r"X:\Users\FixtureAccount");
        firefox.path = account.join(FF_CACHE);
        firefox.remedy = Remedy::Command;
        firefox.set_action(Action::Tool { command: "sprawl-fixture-owner.exe /cache".into() }, false);
        let key = key(&firefox.path);
        let report = report_of(OWN_GEN + 1, vec![firefox], Vec::new());
        let mut pg = CleanersPage::new();
        let mut own = own_of(report);
        let fixture = FixtureAnalysis { drive: PathBuf::from(r"X:\"), home: account, places: places(), packs: Vec::new(), owner_tools: true };
        own.eligibility = TickEligibility::for_report(&own.report, Some(&fixture));
        pg.take(own);
        assert_eq!(pg.safe().0, HashSet::from([key.clone()]));
        pg.act(&Hit::AppTick("app.firefox".into()));
        assert_eq!(pg.ticked_keys(), BTreeSet::from([key]));
        assert_eq!(pg.ticked_sum().0, 1);
        assert_eq!(pg.memory.cleaner_ticks, ["web.firefox-cache"]);
        let fingerprint = sprawl_advisor::cleaners::selection_fingerprint(&pg.report().unwrap().catalogue, "web.firefox-cache").unwrap();
        assert_eq!(pg.memory.cleaner_tick_definitions.get("web.firefox-cache"), Some(&fingerprint));
        return;
    }
    for profile in [r"X:\Users\FixtureAccount", r"X:\Users\UnrelatedAccount"] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "cleaners_page::tests::fixture_ticks_ignore_both_ambient_profile_values"])
            .env(CHILD, "1").env("USERPROFILE", profile).output().unwrap();
        assert!(output.status.success(), "{profile}: {}", String::from_utf8_lossy(&output.stdout));
    }
}

#[test]
fn an_applications_tick_takes_exactly_its_parts_and_a_partly_ticked_one_is_unticked_first() {
    let mut pg = page();
    let ff = row(&pg, "app.firefox");
    assert_eq!(pg.app_state(&pg.rows[ff]), Some(TickState::Unchecked));
    pg.act(&Hit::AppTick("app.firefox".into()));
    assert_eq!(pg.ticked_keys(), keys(&[FF_CACHE, FF_START]));
    assert_eq!(pg.app_state(&pg.rows[ff]), Some(TickState::Checked));
    assert_eq!(pg.app_sub(&pg.rows[ff]), "2 parts · 2 ticked");
    pg.act(&Hit::AppTick("app.firefox".into()));
    assert_eq!(pg.ticked_keys(), BTreeSet::new());
    // one part ticked: mixed, and the application's press unticks all of it (1.0.16's AdvClA)
    pg.act(&Hit::PartTick("app.firefox/startup".into()));
    assert_eq!(pg.ticked_keys(), keys(&[FF_START]));
    assert_eq!(pg.app_state(&pg.rows[ff]), Some(TickState::Mixed));
    pg.act(&Hit::AppTick("app.firefox".into()));
    assert_eq!(pg.ticked_keys(), BTreeSet::new(), "mixed: the press unticks");
    // Slack's box takes its orange cache (the user's own press), never its logs of another account
    pg.act(&Hit::AppTick("app.slack".into()));
    assert_eq!(pg.ticked_keys(), keys(&[SLACK]));
    pg.act(&Hit::Untick);
    assert_eq!(pg.ticked_keys(), BTreeSet::new());
    // the bar's count follows the ticks
    pg.act(&Hit::AppTick("app.firefox".into()));
    let (picked, privacy, bytes, up_to, _) = pg.ticked_sum();
    // whole deletes not counted yet: "up to" (PR 27: exact only once counted in the selection)
    assert_eq!((picked, privacy, bytes, up_to), (2, 0, 630 * MB, true));
    // a press on an application or a part that isn't listed does nothing
    assert!(!pg.act(&Hit::AppTick("app.gone".into())));
    assert!(!pg.act(&Hit::PartTick("app.gone/cache".into())));
    assert_eq!(pg.ticked_keys(), keys(&[FF_CACHE, FF_START]));
    // a window's page counts its read as it arrives: the bar's figure is then exact (Discord's
    // cache, alone in its folder; Firefox's two parts share theirs, so ticked together each is
    // counted again in that plan, by the review or Preview: PR 27's rule)
    let (fx, mut pg, _, _cleanup) = counted_page("apps");
    pg.act(&Hit::AppTick("app.discord".into()));
    let (picked, privacy, bytes, up_to, _) = pg.ticked_sum();
    assert_eq!((picked, privacy, bytes, up_to), (1, 0, 10000, false), "counted: exact");
    let _ = std::fs::remove_dir_all(&fx);
}

#[test]
fn ticks_are_remembered_and_put_back_when_the_tab_opens_unless_settings_say_not() {
    let mut pg = page();
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    assert_eq!(pg.memory.cleaner_ticks, vec!["app.discord/cache".to_string()]);
    assert!(pg.memory.cleaner_tick_definitions.contains_key("app.discord/cache"));
    // the next time the tab opens, with this memory
    let mut next = CleanersPage::new();
    next.memory = pg.memory.clone();
    next.take(own(OWN_GEN + 2));
    assert_eq!(next.ticked_keys(), keys(&[DISCORD]), "put back");
    // Settings > Cleaning, "Open Cleaners with my usual ticks" off: none put back
    let mut off = CleanersPage::new();
    off.memory = pg.memory.clone();
    let mut s = Settings::default();
    s.set_bool(USUAL_TICKS_KEY, false);
    off.settings(&s);
    off.take(own(OWN_GEN + 3));
    assert_eq!(off.ticked_keys(), BTreeSet::new());
}

#[test]
fn the_bar_counts_ticked_parts_and_says_what_they_are() {
    let mut pg = page();
    assert_eq!((pg.ticked_parts(), pg.ticked_phrase()), (0, String::new()));
    pg.act(&Hit::AppTick("app.firefox".into()));
    // two parts of Firefox, each safe: deleted for good, and they come back by themselves
    assert_eq!(pg.ticked_parts(), 2);
    assert_eq!(pg.ticked_phrase(), "deleted for good \u{b7} comes back by itself");
    pg.act(&Hit::PartTick("app.chrome/cache".into()));
    assert_eq!(pg.ticked_parts(), 3);
    assert_eq!(pg.ticked_phrase(), "deleted for good \u{b7} comes back by itself \u{b7} takes time to get back");
    // a part's line carries its risk and, for a safe one, that it comes back
    let (c, p) = part(&pg, "app.firefox/startup");
    assert_eq!(pg.part_sub(c, p), "Safe to delete \u{b7} comes back by itself");
    // a ticked part that costs something says what, as 1.0.16's "Ticked: ..."
    let (c, p) = part(&pg, "app.chrome/cache");
    assert_eq!(pg.part_sub(c, p), format!("Ticked: {} Google Chrome is open: close it first", p.cost));
}

#[test]
fn the_risk_shown_is_the_checked_findings_and_privacy_parts_get_privacy_words() {
    let mut pg = page();
    // Slack's cache: green in the catalogue, raised to orange by the checks
    let (c, p) = part(&pg, "app.slack/cache");
    assert_eq!(p.risk, Risk::Green, "the catalogue's");
    assert_eq!(pg.part_risk(p), Risk::Orange);
    let label = sprawl_shell::advisor_findings::risk_label(Risk::Orange);
    assert_eq!(pg.part_sub(c, p), label, "no 'comes back by itself'");
    assert_eq!(pg.part_tags(p), vec![(label.to_string(), TagTone::Risk(Risk::Orange))]);
    // a privacy part: privacy wording, never a space label; its browser open says so
    pg.privacy_on = true;
    pg.take(own_of(report_of(OWN_GEN + 2, findings(), vec![cookies()])));
    pg.procs = running("chrome.exe");
    let f = cookies();
    assert_eq!(pg.privacy_tags(&f), vec![("Privacy".to_string(), TagTone::Link), ("Google Chrome is open".to_string(), TagTone::Alert)]);
    assert_eq!(joined(&pg.privacy_pieces(&f)), "Privacy \u{b7} close Google Chrome first");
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
    assert_eq!(pg.bar_pieces().last().map(|p| (p.text.as_str(), p.tone)), Some(("Copied the path.", Tone::Said)));
}

#[test]
fn tick_the_safe_ones_untick_all_and_a_goal_tick_exactly_what_1_0_16_ticks() {
    let mut pg = page();
    let (safe, bytes, up_to) = pg.safe();
    // what comes back by itself: the green parts, never Chrome's amber cache, Slack's orange
    // one or its logs of another account
    assert_eq!(safe.into_iter().collect::<BTreeSet<_>>(), keys(&[FF_CACHE, FF_START, DISCORD]));
    // not counted (a sealed run's page counts nothing): "up to" (PR 27)
    assert_eq!((bytes, up_to), (630 * MB + (1 << 30), true));
    {
        // a window's page counts its read as it arrives: the same three, exact
        let (fx, pg, f, _cleanup) = counted_page_with("safe", |f| f.iter_mut().for_each(|f| f.bytes = 2 << 20));
        let (safe, bytes, up_to) = pg.safe();
        assert_eq!(safe, HashSet::from([key(&f[0].path), key(&f[1].path), key(&f[3].path)]));
        assert_eq!((bytes, up_to), (6000 + 3000 + 10000, false), "counted: exact");
        let _ = std::fs::remove_dir_all(&fx);
    }
    pg.act(&Hit::TickSafe);
    assert_eq!(pg.ticked_keys(), keys(&[FF_CACHE, FF_START, DISCORD]));
    pg.act(&Hit::Untick);
    assert_eq!(pg.ticked_keys(), BTreeSet::new());
    // enough for 1 GB: the plan's pick, green first; nothing orange, nothing of another
    // account, and not everything
    pg.goal.field_mut().set_text("1");
    pg.act(&Hit::GoalTick);
    assert_eq!(pg.ticked_keys(), keys(&[DISCORD]));
    assert!(pg.note.as_deref().is_some_and(|n| n.starts_with("Ticked ")), "{:?}", pg.note);
    // 20 GB can't be found: what can be is ticked, Chrome's amber cache among it, named
    pg.goal.field_mut().set_text("20");
    pg.act(&Hit::GoalTick);
    assert_eq!(pg.ticked_keys(), keys(&[FF_CACHE, FF_START, DISCORD, CHROME]));
    assert!(pg.note.as_deref().is_some_and(|n| n.starts_with("Only ")), "{:?}", pg.note);
    assert_eq!(pg.goal_amber.as_deref(), Some("takes time to get back: Cache"));
    pg.goal.field_mut().set_text("lots");
    pg.act(&Hit::GoalTick);
    assert_eq!(pg.note.as_deref(), Some("Type how many GB you need, like 20."));
}

/// A page that may write (the red button is not a sealed run's), with nothing wired to write
/// with, and a test's world: its counts read no Keep list of the machine's.
fn writing_page() -> CleanersPage {
    let mut pg = CleanersPage::with_policy(Policy { persist: true, profile: false }).wired(None, None, None);
    pg.inline = true;
    pg.test_world = Some(std::rc::Rc::new(crate::clean_flow::tests::Fake::default()));
    pg.take(own(OWN_GEN + 1));
    pg
}

#[test]
fn a_goal_chooses_the_smaller_eligible_cache_over_a_held_tool() {
    let mut held = finding("app.chrome/cache", CHROME, 2 << 30, Risk::Green);
    held.remedy = Remedy::Command;
    held.set_action(Action::Tool { command: "sprawl-fixture-owner.exe /cache".into() }, false);
    let eligible = finding("app.discord/cache", DISCORD, 1 << 30, Risk::Green);
    let mut pg = CleanersPage::new();
    pg.take(own_of(report_of(OWN_GEN + 1, vec![held, eligible], Vec::new())));
    pg.goal.field_mut().set_text("1");
    assert!(pg.act(&Hit::GoalTick));
    assert_eq!(pg.ticked_keys(), keys(&[DISCORD]));
    assert!(pg.note.as_deref().is_some_and(|n| n.starts_with("Ticked ")));
}

#[test]
fn a_sealed_runs_red_button_runs_nothing() {
    // a test's, a picture's and a timed run's page: refused before any gate that says something
    let mut pg = page();
    assert_eq!(pg.policy, Policy::SEALED);
    pg.memory_error = Some("x".into());
    pg.act(&Hit::AppTick("app.firefox".into()));
    pg.act(&Hit::Review);
    pg.act(&Hit::Flow(FlowHit::Run));
    assert_eq!(pg.flow.said, None);
    let mut w = writing_page();
    w.memory_error = Some("x".into());
    w.act(&Hit::AppTick("app.firefox".into()));
    w.act(&Hit::Review);
    w.act(&Hit::Flow(FlowHit::Run));
    assert!(w.flow.said.as_deref().is_some_and(|s| s.starts_with("Nothing was cleaned. What the Advisor remembers")), "{:?}", w.flow.said);
}

#[test]
fn the_red_button_waits_while_a_scan_or_another_file_operation_runs() {
    let mut pg = writing_page();
    pg.act(&Hit::AppTick("app.firefox".into()));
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
    pg.act(&Hit::AppTick("app.firefox".into()));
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
fn a_part_picked_shows_in_the_details_and_a_second_press_closes_them() {
    let mut pg = page();
    pg.act(&Hit::Part("app.chrome/cache".into()));
    assert_eq!(pg.sel, Some(Sel::Part("app.chrome/cache".into())));
    assert_eq!(pg.sel_row().map(|(c, p)| (c.name.as_str(), p.title.as_str())), Some(("Google Chrome", "Cache")));
    pg.act(&Hit::Part("app.chrome/cache".into()));
    assert_eq!(pg.sel, None);
    // Keep more days: the next choice up, remembered (Chrome's cache keeps none of its own)
    pg.act(&Hit::Part("app.chrome/cache".into()));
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
    pg.take(own_of(report_of(OWN_GEN + 5, findings(), vec![cookies()])));
    let k = key(&cookies().path);
    pg.act(&Hit::Rail(Entry::Browsers));
    pg.act(&Hit::PrivacyTick(k.clone()));
    assert_eq!(pg.cleanup.privacy_ticked().iter().cloned().collect::<Vec<_>>(), vec![k.clone()], "a real privacy part ticked");
    s.set_bool(sprawl_advisor::privacy::SETTING, false);
    pg.settings(&s);
    assert_eq!(pg.entry, Entry::All);
    assert!(pg.cleanup.privacy_ticked().is_empty());
    // and a press on it now does nothing
    assert!(!pg.act(&Hit::PrivacyTick(k)));
}

#[test]
fn the_bar_gives_way_in_order_and_keeps_the_count_its_room() {
    use crate::cleaners_draw::{bar_fit, BarFit};
    // all of it
    assert_eq!(bar_fit(1328.0, 250.0, 150.0, 540.0, 110.0, 50.0, 100.0), BarFit { step_names: true, steps: true, lead: true, safe_size: true });
    // the steps' names first, then the goal's lead-in, the size, the steps (the count keeps
    // 170 px: 150 + 170 + 540 + 110 + 50 = 1020)
    let fit = |avail| {
        let f = bar_fit(avail, 250.0, 150.0, 540.0, 110.0, 50.0, 100.0);
        (f.step_names, f.lead, f.safe_size, f.steps)
    };
    assert_eq!(fit(1030.0), (false, true, true, true));
    assert_eq!(fit(1000.0), (false, false, true, true));
    assert_eq!(fit(900.0), (false, false, false, true));
    assert_eq!(fit(800.0), (false, false, false, false));
    // a long line under the count asks for more room (up to 360 px), and the steps' names go
    let f = bar_fit(1300.0, 250.0, 150.0, 540.0, 110.0, 50.0, 400.0);
    assert!(!f.step_names && f.lead && f.safe_size && f.steps);
}

#[test]
fn the_bars_warnings_are_never_what_is_cut_and_notes_yield_to_them() {
    let mut measure = |s: &str| s.chars().count() as f32 * 6.0;
    let mut pg = page();
    pg.privacy_on = true;
    pg.take(own_of(report_of(OWN_GEN + 2, findings(), vec![cookies()])));
    pg.act(&Hit::AppTick("app.firefox".into()));
    pg.act(&Hit::PartTick("app.chrome/cache".into()));
    pg.act(&Hit::AppTick("app.slack".into()));
    pg.act(&Hit::PrivacyTick(key(&cookies().path)));
    let pieces = pg.bar_pieces();
    let texts: Vec<&str> = pieces.iter().map(|p| p.text.as_str()).collect();
    // (Slack's orange cache is the user's own: to the Recycle Bin)
    assert_eq!(texts, ["deleted for good", "to the Recycle Bin", "comes back by itself", "takes time to get back", "your own files", "privacy items are deleted without the Recycle Bin"]);
    // a short room: what may go goes, from the end, never a warning
    let (shown, fits) = crate::cleaners_draw::fit_pieces(&mut measure, &pieces, 700.0);
    let texts: Vec<&str> = shown.iter().map(|p| p.text.as_str()).collect();
    assert!(fits);
    assert_eq!(texts, ["deleted for good", "takes time to get back", "your own files", "privacy items are deleted without the Recycle Bin"]);
    let (shown, fits) = crate::cleaners_draw::fit_pieces(&mut measure, &pieces, 100.0);
    assert!(!fits && shown.iter().all(|p| p.keep) && shown.len() == 3, "only the warnings, shortened as one");
    // a press's note and the window's yield to them: the warnings first
    pg.show_said(Some("Copied the path."));
    let texts: Vec<String> = pg.bar_pieces().into_iter().map(|p| p.text).collect();
    assert_eq!(texts, ["takes time to get back", "your own files", "privacy items are deleted without the Recycle Bin", "Copied the path."]);
    // a goal's named amber note is a warning too, never the first to go
    let mut pg = page();
    pg.goal.field_mut().set_text("20");
    pg.act(&Hit::GoalTick);
    let pieces = pg.bar_pieces();
    assert!(pieces.iter().any(|p| p.keep && p.text == "takes time to get back: Cache"), "{pieces:?}");
    let (shown, _) = crate::cleaners_draw::fit_pieces(&mut measure, &pieces, 200.0);
    assert!(shown.iter().any(|p| p.text == "takes time to get back: Cache"), "{shown:?}");
}

/// Draws the page in the window's pane at `w` by `h`: what it laid out.
fn drawn(pg: &mut CleanersPage, w: f32, h: f32, dark: bool) -> (Rect, Geo) {
    drawn_with_focus(pg, w, h, dark, true)
}

fn drawn_with_focus(pg: &mut CleanersPage, w: f32, h: f32, dark: bool, focused: bool) -> (Rect, Geo) {
    let (pane, geo, _) = painted(pg, w, h, dark, focused);
    (pane, geo)
}

fn painted(pg: &mut CleanersPage, w: f32, h: f32, dark: bool, focused: bool) -> (Rect, Geo, mdshared_text::Bitmap) {
    let mut gfx = Gfx::new();
    let mut bmp = mdshared_text::Bitmap::new(w as u32, h as u32);
    let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
    let (pal, ink) = (look::palette(dark, false), look::ink(dark));
    let view = View { w, h, active: true, maximized: false, caret_on: false, bar_active: false };
    let f = Frame { view: &view, pal: &pal, ink: &ink, high_contrast: false, icon_face: false, tree: None, focused, whole: None, began: None, volumes: &[], scan_id: 0, scanning: false, filtered: false };
    // as the window lays it out for this page: no footer, the pane down to 10 px above the edge
    let mut pane = crate::page::lay(w, h, true, crate::page::MapRoom::None).pane;
    pane.h = h - 10.0 - pane.y;
    crate::cleaners_draw::draw(pg, &mut p, pane, &f);
    (pane, pg.geo.clone(), bmp)
}

/// [`drawn`] at the window's DPI `scale`, dark.
fn drawn_at(pg: &mut CleanersPage, w: f32, h: f32, scale: f32) -> (Rect, Geo) {
    let mut gfx = Gfx::new();
    let mut bmp = mdshared_text::Bitmap::new((w * scale) as u32, (h * scale) as u32);
    let mut p = Painter::new(&mut bmp, &mut gfx, scale);
    let (pal, ink) = (look::palette(true, false), look::ink(true));
    let view = View { w, h, active: true, maximized: false, caret_on: false, bar_active: false };
    let f = Frame { view: &view, pal: &pal, ink: &ink, high_contrast: false, icon_face: false, tree: None, focused: true, whole: None, began: None, volumes: &[], scan_id: 0, scanning: false, filtered: false };
    let mut pane = crate::page::lay(w, h, true, crate::page::MapRoom::None).pane;
    pane.h = h - 10.0 - pane.y;
    crate::cleaners_draw::draw(pg, &mut p, pane, &f);
    (pane, pg.geo.clone())
}

fn hit_rect(geo: &Geo, h: &Hit) -> Option<Rect> {
    geo.hits.iter().find(|(_, x)| x == h).map(|(r, _)| *r)
}

fn press(pg: &mut CleanersPage, r: Rect) {
    pg.handle(&Event::Press { x: r.cx(), y: r.cy(), button: Button::Left, clicks: 1 });
}

fn release(pg: &mut CleanersPage, r: Rect) {
    pg.handle(&Event::Release { x: r.cx(), y: r.cy(), button: Button::Left });
}

#[test]
fn everything_drawn_is_inside_the_pane_and_the_three_columns_split_it() {
    for (w, h) in [(1360.0, 860.0), (900.0, 560.0)] {
        for dark in [true, false] {
            let mut pg = page();
            pg.act(&Hit::App("app.firefox".into()));
            pg.act(&Hit::Part("web.firefox-cache".into()));
            let (pane, geo) = drawn(&mut pg, w, h, dark);
            for (r, hit) in &geo.hits {
                assert!(r.x >= pane.x - 0.5 && r.right() <= pane.right() + 0.5 && r.y >= pane.y - 0.5 && r.bottom() <= pane.bottom() + 0.5, "{hit:?} at {r:?} outside {pane:?} ({w}x{h})");
                // a row's hit is inside its own column: scrolled out of sight, it takes no press
                if matches!(hit, Hit::App(_) | Hit::Part(..) | Hit::AppTick(_) | Hit::PartTick(..)) {
                    assert!(r.y >= geo.list.y - 0.5 && r.bottom() <= geo.list.bottom() + 0.5, "{hit:?} at {r:?} outside the list {:?}", geo.list);
                }
                // the details' buttons and links are inside the pane's width
                if matches!(hit, Hit::Files | Hit::Explorer | Hit::KeepMore | Hit::Definition) {
                    assert!(r.x >= geo.side.x - 0.5 && r.right() <= geo.side.right() + 0.5, "{hit:?} at {r:?} outside the details {:?} ({w}x{h})", geo.side);
                }
            }
            // the details' two buttons are both there (the pane scrolled to its end), side by
            // side or one under the other
            pg.side_scroll = 1e6;
            let (_, end) = drawn(&mut pg, w, h, dark);
            let (files, explorer) = (hit_rect(&end, &Hit::Files).unwrap(), hit_rect(&end, &Hit::Explorer).unwrap());
            assert!(files.right() <= explorer.x || files.bottom() <= explorer.y, "{files:?} {explorer:?}");
            // whole, inside the pane's margin: not cut at its edge
            for b in [files, explorer] {
                assert!(b.right() <= end.side.right() - 13.0 && b.w > 100.0, "{b:?} in {:?} ({w}x{h})", end.side);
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
            for b in [Hit::TickSafe, Hit::GoalTick, Hit::Goal] {
                assert!(geo.hits.iter().any(|(_, h)| *h == b), "{b:?} at {w}x{h}");
            }
            // Review and Preview: pressable, or (nothing ticked) saying why
            for b in [Hit::Review, Hit::Preview] {
                assert!(geo.hits.iter().any(|(_, h)| *h == b || *h == Hit::Why(WHY_NOTHING_TICKED.into())), "{b:?} at {w}x{h}");
            }
        }
    }
}

#[test]
fn a_press_and_release_on_a_tick_ticks_it_and_the_wheel_scrolls() {
    let mut pg = page();
    let _ = drawn(&mut pg, 1360.0, 860.0, true);
    let r = hit_rect(&pg.geo, &Hit::AppTick("app.firefox".into())).unwrap();
    press(&mut pg, r);
    release(&mut pg, r);
    assert_eq!(pg.ticked_keys(), keys(&[FF_CACHE, FF_START]));
    // the wheel over a list longer than its room moves it, within its content
    for id in ["app.chrome", "app.firefox", "app.discord", "app.slack"] {
        pg.act(&Hit::App(id.into()));
    }
    let _ = drawn(&mut pg, 900.0, 560.0, true);
    let l = pg.geo.list;
    assert!(pg.geo.list_content > l.h + 60.0, "{} in {}", pg.geo.list_content, l.h);
    pg.handle(&Event::PointerMove { x: l.cx(), y: l.cy() });
    pg.handle(&Event::Wheel { dx: 0.0, dy: -60.0, precise: true });
    assert_eq!(pg.list_scroll, 60.0, "moved");
    pg.handle(&Event::Wheel { dx: 0.0, dy: -100000.0, precise: true });
    assert_eq!(pg.list_scroll, pg.geo.list_content - l.h, "to the end, no further");
}

#[test]
fn a_read_installed_between_press_and_release_cant_redirect_the_click() {
    let (s, saved) = sink(false);
    let mut pg = saving_page(s);
    let _ = drawn(&mut pg, 1360.0, 860.0, true);
    // the press on Chrome's tick, the first row
    assert_eq!(pg.rows[0].id, "app.chrome");
    let r = hit_rect(&pg.geo, &Hit::AppTick("app.chrome".into())).unwrap();
    press(&mut pg, r);
    // a read lands: Firefox is now the bigger, and the first row
    let mut f = findings();
    f[0].bytes = 5 << 30;
    pg.take(own_of(report_of(OWN_GEN + 2, f, Vec::new())));
    assert_eq!(pg.rows[0].id, "app.firefox");
    assert!(pg.held().is_none() && pg.geo.hits.is_empty(), "the press let go, the old places forgotten");
    release(&mut pg, r);
    pg.poll();
    assert_eq!(pg.ticked_keys(), BTreeSet::new(), "nothing ticked");
    assert!(saved.lock().unwrap().is_empty() && pg.memory.cleaner_ticks.is_empty(), "nothing remembered");
    // a press over places laid out for the report before, with none drawn since, takes nothing
    pg.geo.hits = vec![(r, Hit::AppTick("app.chrome".into()))];
    pg.geo.gen = Some(OWN_GEN + 1);
    press(&mut pg, r);
    release(&mut pg, r);
    assert_eq!(pg.ticked_keys(), BTreeSet::new(), "laid out for another report");
}

#[test]
fn a_disabled_control_only_says_why() {
    let (s, saved) = sink(false);
    let mut pg = CleanersPage::new().wired(None, Some(s), None);
    pg.inline = true;
    // the choices saved last time, and Settings says not to put them back
    let mut s = Settings::default();
    s.set_bool(USUAL_TICKS_KEY, false);
    pg.settings(&s);
    let mut first = CleanersPage::new();
    first.take(own(OWN_GEN + 1));
    first.act(&Hit::PartTick("app.discord/cache".into()));
    pg.memory = first.memory.clone();
    pg.memory_base = Some(pg.memory.clone());
    let before = pg.memory.clone();
    assert_eq!(before.cleaner_ticks, ["app.discord/cache"]);
    // nothing read yet: Tick the safe ones and the goal's Tick say so
    let _ = drawn(&mut pg, 1360.0, 860.0, true);
    assert!(hit_rect(&pg.geo, &Hit::TickSafe).is_none() && hit_rect(&pg.geo, &Hit::GoalTick).is_none());
    assert!(hit_rect(&pg.geo, &Hit::Why(WHY_NOT_READ.into())).is_some());
    pg.take(own(OWN_GEN + 2));
    assert_eq!(pg.ticked_keys(), BTreeSet::new(), "not put back");
    // Tick my usual ones with none to tick: drawn disabled, and its press only says why
    let _ = drawn(&mut pg, 1360.0, 860.0, true);
    assert!(hit_rect(&pg.geo, &Hit::Usual).is_none());
    let r = hit_rect(&pg.geo, &Hit::Why(WHY_NO_USUAL.into())).unwrap();
    press(&mut pg, r);
    release(&mut pg, r);
    assert_eq!(pg.note.as_deref(), Some(WHY_NO_USUAL));
    // and Usual itself, with no keys, ticks and remembers nothing
    pg.act(&Hit::Usual);
    pg.poll();
    assert_eq!(pg.ticked_keys(), BTreeSet::new());
    assert!(saved.lock().unwrap().is_empty(), "the memory on disk is not written");
    assert_eq!(pg.memory.cleaner_ticks, before.cleaner_ticks);
    // Check again while a read goes on says so
    let (rd, _) = reader(ok);
    let mut busy = CleanersPage::new().wired(Some(rd), None, None);
    busy.inline = true;
    busy.start_read();
    let _ = drawn(&mut busy, 1360.0, 860.0, true);
    assert!(hit_rect(&busy.geo, &Hit::Check).is_none() && hit_rect(&busy.geo, &Hit::Why(WHY_BUSY.into())).is_some());
}

#[test]
fn a_tick_goes_when_its_finding_changed_and_a_removed_privacy_part_doesnt_come_back_ticked() {
    let mut pg = page();
    pg.privacy_on = true;
    pg.take(own_of(report_of(OWN_GEN + 2, findings(), vec![cookies()])));
    pg.act(&Hit::PartTick("app.chrome/cache".into()));
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    pg.act(&Hit::PrivacyTick(key(&cookies().path)));
    // a new read: Discord's the same, Chrome's cache at the same path is now orange
    let mut f = findings();
    f[2].risk = Risk::Orange;
    pg.take(own_of(report_of(OWN_GEN + 3, f, vec![cookies()])));
    assert_eq!(pg.ticked_keys(), keys(&[DISCORD]), "the changed one goes");
    assert_eq!(pg.cleanup.privacy_ticked().len(), 1, "the unchanged privacy part stays");
    // its action changed: it goes too
    let mut f = findings();
    f[3].set_action(Action::Remove, false);
    pg.take(own_of(report_of(OWN_GEN + 4, f, vec![cookies()])));
    assert_eq!(pg.ticked_keys(), BTreeSet::new());
    // the privacy part gone in a read, and back in the next: not ticked
    pg.take(own_of(report_of(OWN_GEN + 5, findings(), Vec::new())));
    pg.take(own_of(report_of(OWN_GEN + 6, findings(), vec![cookies()])));
    assert!(pg.cleanup.privacy_ticked().is_empty());
    // Keep more days is the user's own change: the tick stays on the finding it changed
    pg.act(&Hit::PartTick("app.chrome/cache".into()));
    pg.act(&Hit::Part("app.chrome/cache".into()));
    pg.act(&Hit::KeepMore);
    let mut f = findings();
    f[2].set_action(Action::Clear { days: 1 }, false);
    pg.take(own_of(report_of(OWN_GEN + 7, f, vec![cookies()])));
    assert_eq!(pg.ticked_keys(), keys(&[CHROME]));
}

#[test]
fn retention_is_reloaded_for_shape_and_chromium() {
    retention_refresh(false);
}

#[test]
fn keep_more_days_during_a_read_reaches_the_replacement_action() {
    retention_refresh(true);
}

fn retention_refresh(during_read: bool) {
    let (root, _cleanup) = scratch(if during_read { "during-read" } else { "retention" });
    let fixture_root = root.join("drive");
    let local = fixture_root.join(r"Users\Ada\AppData\Local");
    let shape = local.join(r"Sample\Cache");
    let chromium = local.join(r"Electron\Cache");
    for dir in [&shape, &chromium.join("Cache_Data")] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::File::create(dir.join("cache.bin")).unwrap().set_len(2 * MB).unwrap();
    }
    std::fs::write(local.join(r"Electron\Cookies"), b"marker").unwrap();
    let fixture = Arc::new(Fixture::open(&fixture_root, |_| None).unwrap());
    let rd = fixture_reader(fixture, move |_, _| vec![local.clone()]);
    let mut pg = CleanersPage::new().wired(Some(rd), None, None);
    pg.inline = true;
    pg.start_read();
    assert!(pg.poll());
    let action = |pg: &CleanersPage, path: &Path| {
        pg.report().unwrap().findings.iter().find(|f| key(&f.path) == key(path))
            .map(|f| (f.source.clone(), f.action.clone()))
    };
    for (path, rule) in [(&shape, sprawl_advisor::cleaners::SHAPE), (&chromium, sprawl_advisor::chromium::ID)] {
        assert_eq!(action(&pg, path), Some((Source::Rule(rule.into()), Some(Action::Clear { days: 0 }))));
    }
    if during_read {
        pg.start_read();
    }
    for path in [&shape, &chromium] {
        assert!(pg.act(&Hit::Part(key(path))));
        assert!(pg.act(&Hit::KeepMore));
    }
    if during_read {
        assert!(pg.poll());
        assert_eq!(pg.report().unwrap().tree, OWN_GEN + 1, "discarded the stale report");
    } else {
        pg.start_read();
    }
    assert!(pg.poll(), "installed the replacement");
    assert_eq!(pg.report().unwrap().tree, if during_read { OWN_GEN + 3 } else { OWN_GEN + 2 });
    for (path, rule) in [(&shape, sprawl_advisor::cleaners::SHAPE), (&chromium, sprawl_advisor::chromium::ID)] {
        assert_eq!(action(&pg, path), Some((Source::Rule(rule.into()), Some(Action::Clear { days: 1 }))));
        assert_eq!(pg.memory.part_days.get(&key(path)), Some(&1));
    }
    drop(pg);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_read_that_came_back_while_the_tab_was_away_is_checked_for_age() {
    let (rd, jobs) = reader(|gen| {
        let mut o = own(gen);
        o.began = SystemTime::now() - Duration::from_secs(600);
        Answer { memory: None, procs: None, own: Ok(o) }
    });
    let mut pg = CleanersPage::new().wired(Some(rd), None, None);
    pg.inline = true;
    pg.start_read();
    // the tab opens later: the read's answer is taken, and it is old
    pg.shown();
    assert!(pg.own.is_some());
    assert_eq!(jobs.lock().unwrap().len(), 2, "read again");
}

#[test]
fn a_memory_that_couldnt_be_read_is_said_and_nothing_is_saved() {
    let (rd, _) = reader(|gen| Answer { memory: Some(Err("line 3: expected a table".into())), procs: None, own: Ok(own(gen)) });
    let (s, saved) = sink(false);
    let mut pg = CleanersPage::new().wired(Some(rd), Some(s), None);
    pg.memory_loaded = false;
    pg.inline = true;
    pg.start_read();
    pg.poll();
    let first = pg.bar_pieces().into_iter().next().unwrap();
    assert_eq!(first, Piece::new(MEMORY_READ_SUMMARY, true, Tone::Warn));
    assert_eq!(pg.status().1[0], ("Advisor memory", "line 3: expected a table".into()));
    let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
    assert!(geo.bar_message.0.contains(&first.text), "{:?}", geo.bar_message);
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    pg.poll();
    assert!(saved.lock().unwrap().is_empty());
}

#[test]
fn synthetic_privacy_rows_use_fixture_paths_and_the_fixture_profile_name() {
    let mut cookies = cookies();
    assert_eq!(cookies.path, places().local.join(r"Google\Chrome\User Data\Default\Network\Cookies"));
    cookies.path = places().local.join(r"Google\Chrome\User Data\Profile 23\Network\Cookies");
    let report = report_of(OWN_GEN + 1, Vec::new(), vec![cookies]);
    assert_eq!(report.privacy_rows.len(), 1);
    assert_eq!(report.privacy_rows[0].label, "Chrome · Profile 23");
}

#[test]
fn the_long_memory_error_leaves_the_list_reachable_and_details_scrollable() {
    let mut pg = page();
    let error = format!("line 37: {}\nexpected a table", "long-parser-token".repeat(300));
    pg.memory_error = Some(error.clone());
    let (pane, geo) = drawn(&mut pg, 900.0, 560.0, true);
    assert!(geo.bar_message.0.contains(MEMORY_READ_SUMMARY) && geo.bar_message.1 < 65.0);
    assert!(geo.list.y >= pane.y && geo.list.bottom() < pane.bottom() && geo.list.h >= 70.0, "{:?}", geo.list);
    let app = Hit::AppTick("app.chrome".into());
    assert!(hit_rect(&geo, &app).is_some(), "the list is still reachable");
    let hit = hit_rect(&geo, &Hit::StatusDetails).unwrap();
    press(&mut pg, hit);
    release(&mut pg, hit);
    let (_, details) = drawn(&mut pg, 900.0, 560.0, true);
    assert!(details.side_bar.is_some() && details.side_content > details.side.h);
    assert_eq!(pg.status().1[0], ("Advisor memory", error));

    pg.own = None;
    let (_, no_report) = drawn(&mut pg, 900.0, 560.0, true);
    assert!(hit_rect(&no_report, &Hit::StatusDetails).is_some(), "details remain available after a failed read");
}

#[test]
fn runs_that_may_not_read_the_profile_read_and_write_nothing() {
    assert_eq!(Policy::for_run(true, false), Policy::SEALED, "a picture's");
    assert_eq!(Policy::for_run(false, true), Policy::SEALED, "a timed run's");
    assert_eq!(Policy::for_run(false, false), Policy::LIVE);
    // a sealed page (every test's) has nothing to read with and nothing to write with
    let mut pg = CleanersPage::new();
    assert!(!pg.reads() && pg.saves.sink.is_none() && pg.procs_reader.is_none());
    pg.start_read();
    assert!(pg.reading().is_none());
    pg.take(own(OWN_GEN + 1));
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    assert!(pg.saves.going.is_none(), "nothing written");
    let live = CleanersPage::with_policy(Policy::LIVE);
    assert!(live.reads() && live.saves.sink.is_some() && live.procs_reader.is_some());
}

/// A folder of this test's own under the worktree's target folder, made new: one already there
/// is never used, nor taken away.
fn scratch(tag: &str) -> (PathBuf, crate::TestCleanup) {
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(r"..\..\target\c22r1-tests");
    let p = crate::clean_flow::tests::fresh_dir(&base, &format!("{tag}-{}-{stamp}", std::process::id()));
    let cleanup = crate::TestCleanup::Dir(p.clone());
    (sprawl_core::canonical_root(&p), cleanup)
}

#[test]
fn a_pictures_read_reads_only_inside_its_fixture_and_shows_it_as_c() {
    let (root, _cleanup) = scratch("fixture");
    let fx = root.join("drive");
    let inside = fx.join(r"Users\Ada\AppData\Local\Temp");
    let outside = root.join("outside");
    for d in [&inside, &outside] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join("a.tmp"), vec![b'x'; 10]).unwrap();
    }
    let local = inside.parent().unwrap();
    let profile = local.join(r"Google\Chrome\User Data\Default");
    std::fs::create_dir_all(profile.join("Network")).unwrap();
    std::fs::write(profile.join("Preferences"), b"{}").unwrap();
    std::fs::write(profile.join(r"Network\Cookies"), b"fixture cookies").unwrap();
    let fixture = Arc::new(Fixture::open(&fx, |_| None).unwrap());
    let read = fixture_reader(fixture.clone(), |job, _| job.roots.clone());
    let a = read(Job { roots: vec![inside.clone(), outside.clone()], covered_scan: None, memory: None, community_choice: None, privacy_on: false, gen: OWN_GEN + 1, progress: Progress::new() });
    let own = a.own.unwrap();
    assert_eq!(own.roots, 1, "only the folder inside the fixture");
    assert!(a.memory.is_none() && a.procs.is_some_and(|(_, procs)| procs == Some(HashSet::new())), "no memory read, nothing running");
    // nor the machine's programs or its registry lists, privacy cleaners on or not
    let a = read(Job { roots: vec![local.to_path_buf()], covered_scan: None, memory: None, community_choice: None, privacy_on: true, gen: OWN_GEN + 3, progress: Progress::new() });
    let own = a.own.unwrap();
    assert!(own.report.facts.apps.is_empty(), "no installed programs gathered");
    assert!(own.report.registry_counts.is_empty() && !own.report.privacy.iter().any(|f| f.path.starts_with("HKCU")), "no registry list read");
    assert!(own.report.privacy.iter().any(|f| f.path == profile.join(r"Network\Cookies")), "{:?}", own.report.privacy_held);
    assert_eq!(own.report.privacy_rows.len(), 1, "privacy rows use the supplied fixture locations");
    assert_eq!(own.report.privacy_rows[0].label, "Chrome · Default");
    let chrome = own.report.catalogue.iter().position(|d| d.id == "privacy.chrome").unwrap();
    assert_eq!(own.report.catalogue[chrome].present, [local.join(r"Google\Chrome\User Data").display().to_string()]);
    assert_eq!(own.report.presence[chrome], Presence::InScan);
    // a fixture's own folder: a sibling whose name starts the same is outside it
    let twin = root.join("drive2");
    std::fs::create_dir_all(&twin).unwrap();
    let a = read(Job { roots: vec![twin.clone()], covered_scan: None, memory: None, community_choice: None, privacy_on: false, gen: OWN_GEN + 2, progress: Progress::new() });
    assert!(matches!(a.own, Err(OwnFailed::NoFolders)));
    // its paths shown from C:, whatever their case
    let mut pg = CleanersPage::new();
    pg.fixture = Some(fx.clone());
    let shown = pg.shown_text(&format!(r"{}\Users\Ada", fx.display().to_string().to_uppercase()));
    assert_eq!(shown, r"C:\Users\Ada");
    pg.fixture = None;
    assert_eq!(pg.shown_text(r"D:\x"), r"D:\x", "not a picture: as it is");
    for refused in [&root, &twin, &fx, &fx.join(r"..\outside")] {
        assert_eq!(fixture.resolve_root(refused, |_| panic!("outside path was probed")), None::<()>);
    }
    assert_eq!(fixture.resolve_root(&inside, |_| Some(())), Some(()));
    assert!(Fixture::open(fx.ancestors().last().unwrap_or(&fx), |_| None).is_err());
    drop((read, fixture));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn saves_go_one_at_a_time_on_a_worker_merged_with_the_last_saved_and_failures_are_said() {
    let (s, saved) = sink(false);
    let caller = std::thread::current().id();
    let (began, started) = channel();
    let (finish, gate) = channel();
    let gate = Mutex::new(Some(gate));
    let mut pg = saving_page(Arc::new(move |mine, base| {
        assert_ne!(std::thread::current().id(), caller);
        if let Some(gate) = gate.lock().unwrap().take() {
            began.send(()).unwrap();
            gate.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        s(mine, base)
    }));
    pg.inline = false;
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    started.recv_timeout(Duration::from_secs(5)).unwrap();
    pg.act(&Hit::PartTick("app.firefox/startup".into()));
    pg.act(&Hit::PartTick("web.firefox-cache".into()));
    assert!(saved.lock().unwrap().is_empty(), "first worker is still blocked");
    assert!(pg.saves.again);
    finish.send(()).unwrap();
    pg.flush_saves(Duration::from_secs(5)).unwrap();
    {
        let saved = saved.lock().unwrap();
        assert_eq!(saved.len(), 2, "the latest goes once the first is done");
        assert_eq!(saved[1].1, saved[0].0, "merged with what the first saved");
        assert_eq!(saved[1].0.cleaner_ticks, ["app.discord/cache", "app.firefox/startup", "web.firefox-cache"]);
    }
    assert_eq!(pg.memory_base.as_ref().map(|m| m.cleaner_ticks.clone()), Some(pg.memory.cleaner_ticks.clone()), "the last saved is the next base");
    // a failure is said in the bar
    let (s, _) = sink(true);
    let mut pg = saving_page(s);
    pg.inline = false;
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    assert_eq!(pg.flush_saves(Duration::from_secs(5)).unwrap_err(), "Couldn't save what the Advisor remembers: the disk is full");
    assert_eq!(pg.save_error(), Some("the disk is full"));
    assert!(pg.bar_pieces().iter().any(|p| p.keep && p.text == MEMORY_SAVE_SUMMARY));
}

#[test]
fn drawing_uses_what_was_worked_out_with_the_read() {
    let big = home().join(r"AppData\Local\Big");
    let mut pg = CleanersPage::new();
    let mut o = own(OWN_GEN + 1);
    // the tree has nothing in it: a list worked out on the draw would be empty
    o.derived.unclaimed = vec![(big.clone(), 5 << 30)];
    pg.take(o);
    assert_eq!(pg.unclaimed(), [(big, 5 << 30)]);
    pg.act(&Hit::Rail(Entry::Unknown));
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    let mut two = CleanersPage::new();
    let mut o = own(OWN_GEN + 1);
    o.derived.unclaimed = vec![(home().join(r"AppData\Local\Big"), 5 << 30), (home().join(r"AppData\Local\Bigger"), 6 << 30)];
    two.take(o);
    two.act(&Hit::Rail(Entry::Unknown));
    let (_, more) = drawn(&mut two, 1360.0, 860.0, true);
    assert_eq!(more.list_content - geo.list_content, crate::cleaners_draw::PART_H, "a row for each");
    // the biggest files: a bounded pick, biggest first, and the count of them all
    let mut nodes = vec![Node { is_dir: true, children: (1..=20).collect(), ..Default::default() }];
    for i in 1..=20u64 {
        nodes.push(Node { name: format!("f{i}"), size: i * 100, ..Default::default() });
    }
    let t = Tree { volumes: Vec::new(), root_path: home(), nodes, errors: 0, method: ScanMethod::Walk };
    let (count, top) = biggest_files(&t, [0usize].into_iter(), 12);
    assert_eq!(count, 20);
    assert_eq!(top.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(), (9..=20).rev().map(|i| format!("f{i}")).collect::<Vec<_>>());
    // worked out when asked for, not on a draw
    let mut pg = page();
    pg.act(&Hit::Part("app.discord/cache".into()));
    assert!(pg.files_list.is_none());
    pg.act(&Hit::Files);
    assert_eq!(pg.files_list.as_ref().map(|(k, g, n, _)| (k.as_str(), *g, *n)), Some(("app.discord/cache", OWN_GEN + 1, 0)));
}

#[test]
fn at_900_by_560_a_parts_line_has_room_and_its_warnings_show_whole() {
    let mut pg = page();
    pg.procs = running("chrome.exe");
    pg.act(&Hit::App("app.chrome".into()));
    pg.act(&Hit::App("app.slack".into()));
    let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
    let sub = |geo: &Geo, k: &str| geo.subs.iter().find(|(key, _)| key == k).map(|(_, s)| s.clone());
    assert_eq!(sub(&geo, "app.chrome/cache").as_deref(), Some("Takes time to get back \u{b7} Google Chrome is open: close it first"));
    assert_eq!(sub(&geo, "app.slack/cache").as_deref(), Some(sprawl_shell::advisor_findings::risk_label(Risk::Orange)));
    // a ticked part's cost, whole
    pg.act(&Hit::PartTick("app.chrome/cache".into()));
    let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
    let cost = part(&pg, "app.chrome/cache").1.cost.clone();
    assert_eq!(sub(&geo, "app.chrome/cache"), Some(joined(&[
        Piece::new(format!("Ticked: {cost}"), true, Tone::Warn),
        Piece::new("Google Chrome is open: close it first", true, Tone::Warn),
    ])));
    // the privacy parts' lines too
    let mut pg = page();
    pg.privacy_on = true;
    pg.take(own_of(report_of(OWN_GEN + 2, findings(), vec![cookies()])));
    pg.procs = running("chrome.exe");
    pg.act(&Hit::Rail(Entry::Browsers));
    let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
    assert_eq!(sub(&geo, &key(&cookies().path)).as_deref(), Some("Privacy \u{b7} close Google Chrome first"));
}

#[test]
fn scrolled_out_app_and_part_rows_lose_their_animation_tracks() {
    use crate::theme_style::{hit_id, motion_scope};
    use mdshared_ui::anim::{Animator, Clock, ManualClock, Policy};

    let mut pg = page();
    for id in ["app.chrome", "app.firefox", "app.discord", "app.slack"] {
        pg.act(&Hit::App(id.into()));
    }
    let clock = ManualClock::new();
    let mut anim = Animator::new();
    anim.set_policy(Policy::Always);
    let draw = |anim: &mut Animator, pg: &mut CleanersPage| {
        anim.begin_frame(clock.now());
        let geo = {
            let _motion = motion_scope(Some(anim));
            drawn(pg, 900.0, 560.0, true).1
        };
        anim.end_frame();
        let rows = geo.hits.into_iter().filter_map(|(_, hit)| {
            matches!(hit, Hit::App(_) | Hit::Part(_)).then_some(hit)
        }).collect::<Vec<_>>();
        (geo.list_content, geo.list.h, rows)
    };
    let (height, view, top_rows) = draw(&mut anim, &mut pg);
    assert!(height > view);
    for hit in &top_rows {
        assert!(anim.get::<f32>(hit_id(hit).with("selection")).is_some());
    }
    pg.list_scroll = height - view;
    clock.advance_ms(16);
    let (_, _, bottom_rows) = draw(&mut anim, &mut pg);
    let disappeared: Vec<_> = top_rows.iter().filter(|hit| !bottom_rows.contains(hit)).collect();
    assert!(disappeared.iter().any(|hit| matches!(hit, Hit::App(_))));
    assert!(disappeared.iter().any(|hit| matches!(hit, Hit::Part(_))));
    for hit in disappeared {
        assert!(anim.get::<f32>(hit_id(hit).with("selection")).is_none(), "{hit:?}");
        let tick = match hit {
            Hit::App(id) => Hit::AppTick(id.clone()),
            Hit::Part(id) => Hit::PartTick(id.clone()),
            _ => unreachable!(),
        };
        assert!(anim.get::<(f32, f32)>(hit_id(&tick).with("tick stroke")).is_none(), "{tick:?}");
    }
}

#[test]
fn the_scroll_offsets_are_brought_back_when_the_window_grows() {
    let mut pg = page();
    for id in ["app.chrome", "app.firefox", "app.discord", "app.slack"] {
        pg.act(&Hit::App(id.into()));
    }
    pg.act(&Hit::Part("app.slack/logs".into()));
    let _ = drawn(&mut pg, 900.0, 560.0, true);
    pg.list_scroll = 1e6;
    pg.side_scroll = 1e6;
    pg.rail_scroll = 1e6;
    let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
    assert!((pg.list_scroll - (geo.list_content - geo.list.h)).abs() < 0.5, "at the bottom: {} of {}", pg.list_scroll, geo.list_content - geo.list.h);
    assert!(pg.list_scroll > 0.0);
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    assert_eq!(pg.list_scroll, (geo.list_content - geo.list.h).max(0.0));
    assert!((pg.side_scroll - (geo.side_content - geo.side.h).max(0.0)).abs() < 0.5 && (pg.rail_scroll - (geo.rail_content - geo.rail.h).max(0.0)).abs() < 0.5);
    // the first entry is in view, and takes a press
    pg.list_scroll = 1e6;
    let _ = drawn(&mut pg, 900.0, 560.0, true);
    pg.act(&Hit::App("app.slack".into()));
    pg.act(&Hit::App("app.discord".into()));
    pg.act(&Hit::App("app.firefox".into()));
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    let r = hit_rect(&geo, &Hit::App("app.chrome".into())).expect("the first entry takes a press");
    assert!(r.y >= geo.list.y - 0.5 && r.h > 30.0, "{r:?} in {:?}", geo.list);
    let r = hit_rect(&geo, &Hit::Rail(Entry::All)).unwrap();
    assert!(r.h > 20.0 && r.y >= geo.rail.y);
}

#[test]
fn every_unavailable_control_says_why() {
    let mut pg = page();
    pg.act(&Hit::App("app.slack".into()));
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    // Slack's logs, of another account: a lock, and why
    let (_, logs) = part(&pg, "app.slack/logs");
    assert_eq!(pg.part_why_not(logs), Some("Another account's"));
    let r = hit_rect(&geo, &Hit::Why("Another account's".into())).expect("the lock says why");
    press(&mut pg, r);
    release(&mut pg, r);
    assert_eq!(pg.note.as_deref(), Some("Another account's"));
    assert!(pg.ticked_keys().is_empty());
    // held privacy parts are named, with their reasons, before there being nothing
    let mut pg = page();
    pg.privacy_on = true;
    let mut r = report_of(OWN_GEN + 2, findings(), Vec::new());
    r.privacy_held = vec![(cookies(), "Chrome is open".into())];
    pg.take(own_of(r));
    pg.act(&Hit::Rail(Entry::Browsers));
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    assert!(geo.subs.iter().any(|(k, s)| k == "held" && s == "Cookies: Chrome is open"), "{:?}", geo.subs);
}

#[test]
fn a_process_refresh_keeps_a_press_when_its_row_is_unchanged() {
    for (names, expect_tick) in [(&[][..], true), (&["sprawl-fixture-unrelated.exe"][..], true), (&["chrome.exe"][..], false)] {
        let next = names.iter().map(|name| name.to_string()).collect::<HashSet<_>>();
        let mut pg = page().wired(None, None, Some(Arc::new(move || Some(next.clone()))));
        pg.procs = Some((Instant::now() - PROCS_FRESH, Some(HashSet::new())));
        pg.act(&Hit::App("app.chrome".into()));
        let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
        let tick = hit_rect(&geo, &Hit::PartTick("app.chrome/cache".into())).unwrap();
        press(&mut pg, tick);
        pg.refresh_procs(Instant::now());
        assert!(pg.poll_procs());
        release(&mut pg, tick);
        assert_eq!(pg.ticked_keys().contains(&key(&home().join(CHROME))), expect_tick, "{names:?}");
    }
}

#[test]
fn a_process_refresh_keeps_a_discord_press_when_chrome_is_hidden() {
    let chat = GROUPS.iter().position(|name| *name == "Chat").unwrap();
    for chrome_details in [false, true] {
        let mut pg = page().wired(None, None, Some(Arc::new(|| Some(HashSet::from(["chrome.exe".into()])))));
        pg.procs = Some((Instant::now() - PROCS_FRESH, Some(HashSet::new())));
        pg.act(&Hit::App("app.chrome".into()));
        if chrome_details {
            pg.act(&Hit::Part("app.chrome/cache".into()));
        }
        pg.act(&Hit::Rail(Entry::Kind(chat)));
        pg.act(&Hit::App("app.discord".into()));
        let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
        assert!(hit_rect(&geo, &Hit::App("app.chrome".into())).is_none());
        let tick = hit_rect(&geo, &Hit::PartTick("app.discord/cache".into())).unwrap();
        press(&mut pg, tick);
        pg.refresh_procs(Instant::now());
        assert!(pg.poll_procs());
        release(&mut pg, tick);
        let expected = if chrome_details { BTreeSet::new() } else { keys(&[DISCORD]) };
        assert_eq!(pg.ticked_keys(), expected, "Chrome Details shown: {chrome_details}");
    }
}

#[test]
fn a_save_result_keeps_a_press_when_its_visible_status_is_unchanged() {
    for (before, after, show_details, expect_tick) in [
        (None, None, false, true),
        (Some("old"), Some("old"), true, true),
        (Some("old"), Some("new"), false, true),
        (Some("old"), Some("new"), true, false),
        (None, Some("new"), false, false),
        (Some("old"), None, false, false),
    ] {
        let mut pg = saving_page(Arc::new(move |mine, _| after.map_or(Ok(mine.clone()), |reason| Err(reason.to_string()))));
        pg.saves.error = before.map(str::to_owned);
        if show_details {
            pg.act(&Hit::StatusDetails);
        }
        pg.save_memory();
        let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
        let tick = hit_rect(&geo, &Hit::AppTick("app.chrome".into())).unwrap();
        press(&mut pg, tick);
        assert!(pg.poll_saves());
        release(&mut pg, tick);
        assert_eq!(pg.ticked_keys().contains(&key(&home().join(CHROME))), expect_tick, "{before:?}, {after:?}, {show_details}");
    }
}

#[test]
fn the_programs_running_are_looked_at_again_as_the_look_ages() {
    let looks = Arc::new(Mutex::new(0));
    let l = looks.clone();
    let procs: Procs = Arc::new(move || {
        *l.lock().unwrap() += 1;
        Some(["discord.exe".to_string()].into_iter().collect())
    });
    let mut pg = CleanersPage::new().wired(None, None, Some(procs));
    pg.inline = true;
    pg.take(own(OWN_GEN + 1));
    let t0 = Instant::now();
    pg.procs = Some((t0, Some(HashSet::new())));
    pg.visible = true;
    assert_eq!(pg.redraw_timer(), Some((PROCS_TIMER, t0 + PROCS_FRESH)));
    pg.refresh_procs(t0 + Duration::from_secs(1));
    assert_eq!(*looks.lock().unwrap(), 0, "still fresh");
    pg.refresh_procs(t0 + Duration::from_secs(4));
    assert_eq!(*looks.lock().unwrap(), 1);
    assert!(pg.redraw_timer().is_none(), "the process worker wakes the tab when it is done");
    let before_receipt = Instant::now();
    pg.poll();
    assert!(pg.procs.as_ref().unwrap().0 <= before_receipt, "timestamp came from the worker");
    pg.leave();
    assert!(pg.redraw_timer().is_none());
    let f = pg.report().unwrap().findings[3].clone();
    assert_eq!(pg.app_open(&f).map(|(app, _)| app), Some("Discord".to_string()));
}

#[test]
fn estimated_sizes_say_up_to_wherever_they_are_shown() {
    let mut f = findings();
    // Firefox's startup cache keeps its last week: what goes is up to its size
    f[1].set_action(Action::Clear { days: 7 }, false);
    let mut pg = CleanersPage::new();
    pg.take(own_of(report_of(OWN_GEN + 1, f, Vec::new())));
    let (_, _, up_to) = pg.safe();
    assert!(up_to, "Tick the safe ones' size");
    assert!(pg.app_estimate(&pg.rows[row(&pg, "app.firefox")]));
    // a whole delete not counted (a sealed run's page counts nothing) says "up to" too (PR 27)
    assert!(pg.app_estimate(&pg.rows[row(&pg, "app.discord")]));
    {
        // counted as the read arrives (a window's page): it doesn't, and Firefox's part that
        // keeps its last week, counted too, is exact as well
        let (fx, mut pg, f, _cleanup) = counted_page_with("estimated", |f| f[1].set_action(Action::Clear { days: 7 }, false));
        assert_eq!(pg.cleanup.review_size(&f[3], false), (10000, false));
        assert!(!pg.app_estimate(&pg.rows[row(&pg, "app.discord")]));
        assert!(!pg.app_estimate(&pg.rows[row(&pg, "app.firefox")]));
        assert!(!pg.total().2, "headline and All rail total");
        pg.recycle_on = false;
        let _ = std::fs::remove_dir_all(&fx);
    }
    assert!(pg.total().2, "headline and All rail total");
    assert!(pg.kinds().iter().any(|&(g, _, _, estimated)| GROUPS[g] == "Browsers" && estimated), "group, legend and rail");
    pg.goal.field_mut().set_text("20");
    pg.act(&Hit::GoalTick);
    assert!(pg.note.as_deref().is_some_and(|n| n.starts_with("Only up to ")), "{:?}", pg.note);
}

/// The parts of [`findings`] this account can tick, each a real folder in a fresh fixture with
/// one file of its size, read as a scan (so the clean-up's own count finds them as the scan
/// did); the scan, and the findings over it.
fn counted_fixture(tag: &str) -> (PathBuf, Arc<Tree>, Vec<Finding>, crate::TestCleanup) {
    let (fx, cleanup) = fresh_fixture(tag);
    let parts = [("web.firefox-cache", FF_CACHE, 6000, Risk::Green), ("app.firefox/startup", FF_START, 3000, Risk::Green), ("app.chrome/cache", CHROME, 20000, Risk::Amber), ("app.discord/cache", DISCORD, 10000, Risk::Green), ("app.slack/cache", SLACK, 3000, Risk::Orange)];
    for (_, rel, n, _) in parts {
        // made a month ago, the folders too: nothing is new since a read that begins now
        crate::clean_flow::tests::write(&fx.join(rel).join("entry"), n as u64, 30);
        crate::clean_flow::tests::age_dir(&fx.join(rel), 30);
    }
    let tree = Arc::new(sprawl_core::scan(&fx, |_| {}).unwrap());
    let found = parts.iter().map(|&(rule, rel, n, risk)| finding_at(rule, fx.join(rel), n as u64, risk)).collect();
    (fx, tree, found, cleanup)
}

/// A page whose read is `findings` over `tree` (rooted at the fixture `fx`, its account).
fn page_over(fx: &Path, tree: &Arc<Tree>, findings: Vec<Finding>, gen: u64) -> Own {
    let mut own = own_of(report_of(gen, findings, Vec::new()));
    own.tree = tree.clone();
    own.eligibility = TickEligibility::gather(&own.report, Some(fx), |f| fixture_tool_held(f, false));
    own
}

/// A window's page (it may write; not a picture's) with a test's world (no Keep list of the
/// machine's), its Recycle Bin setting off, over the counted fixture's parts (`change`d first):
/// what the read counted as it arrived, every count ended.
fn counted_page_with(tag: &str, change: impl FnOnce(&mut Vec<Finding>)) -> (PathBuf, CleanersPage, Vec<Finding>, crate::TestCleanup) {
    let (fx, scanned, mut f, cleanup) = counted_fixture(tag);
    change(&mut f);
    let mut pg = CleanersPage::with_policy(Policy { persist: true, profile: false }).wired(None, None, None);
    pg.inline = true;
    pg.recycle_on = false;
    pg.test_world = Some(std::rc::Rc::new(crate::clean_flow::tests::Fake::default()));
    pg.take(page_over(&fx, &scanned, f.clone(), OWN_GEN + 2));
    counts_end(&mut pg);
    (fx, pg, f, cleanup)
}

fn counted_page(tag: &str) -> (PathBuf, CleanersPage, Vec<Finding>, crate::TestCleanup) {
    counted_page_with(tag, |_| {})
}

/// The count going ends, taken in as the window's wakes take it.
fn counts_end(pg: &mut CleanersPage) {
    assert!(pg.cleanup.is_measuring(), "a count was started");
    for _ in 0..1000 {
        pg.poll_flow();
        if !pg.cleanup.is_measuring() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the count didn't end");
}

/// Round 2 on PR 36 (item 1): the Cleaners tab counts its read as it arrives (WinUI's
/// `cleanup_measure_report`), so a plain cache's figure is exact without a Preview or a review.
/// Round 3 (A): the Advisor taking the shared ticks for its report and giving them back, the tab
/// shows the same exact figures in the very frame it is bound to its read again, and starts no
/// count. A picture's run counts nothing.
#[test]
fn a_read_is_counted_as_it_arrives_and_its_counts_come_back_with_its_ticks() {
    let (fx, mut pg, f, _cleanup) = counted_page("arrives");
    assert!(!pg.total().2, "every part counted: exact");
    let figures = |pg: &CleanersPage| (pg.total(), f.iter().map(|f| pg.cleanup.review_size(f, false)).collect::<Vec<_>>());
    let before = figures(&pg);
    assert_eq!(before.1[3], (10000, false));
    // the Advisor's report took the ticks: its own figures show meanwhile
    let other = tree();
    pg.cleanup.bind(Some(SelectionContext::new(&other, vec![], vec![], vec![])));
    assert!(pg.cleanup.review_size(&f[3], false).1);
    // the tab draws again: bound to its read, the same exact figures, and no count
    pg.sync_flow();
    assert_eq!(figures(&pg), before, "the same figures in the same frame");
    assert!(!pg.cleanup.is_measuring(), "nothing counted again");
    // a picture's page counts nothing as its read arrives
    let (fx2, scanned, f2, _cleanup) = counted_fixture("arrives-picture");
    let mut pic = CleanersPage::with_policy(Policy { persist: true, profile: false }).wired(None, None, None);
    pic.picture = true;
    pic.test_world = Some(std::rc::Rc::new(crate::clean_flow::tests::Fake::default()));
    pic.take(page_over(&fx2, &scanned, f2, OWN_GEN + 2));
    assert!(!pic.cleanup.is_measuring());
    let _ = std::fs::remove_dir_all(&fx);
    let _ = std::fs::remove_dir_all(&fx2);
}

/// Round 3 on PR 36 (A): bound to its read again when what its counts were made with changed
/// meanwhile (a Keep saved while the Advisor had the ticks), the tab counts again, and the Keep
/// list and the Recycle Bin's room are read by the count's worker: nothing of the disk is read
/// on the window's thread by the switch.
#[test]
fn a_switch_back_that_must_count_reads_nothing_on_the_windows_thread() {
    let (fx, mut pg, f, _cleanup) = counted_page_with("switch-reads", |_| {});
    // Slack's cache (orange) goes to the Recycle Bin: its room is read for its count
    pg.recycle_on = true;
    let fake = std::rc::Rc::new(crate::clean_flow::tests::Fake::default());
    pg.test_world = Some(fake.clone());
    let ui = std::thread::current().id();
    let room_reads_here = || sprawl_shell::cleanup_logic::TEST_ROOM_READS.lock().unwrap().iter().filter(|(p, t)| p.starts_with(&fx) && *t == ui).count();
    let other = tree();
    pg.cleanup.bind(Some(SelectionContext::new(&other, vec![], vec![], vec![])));
    // a Keep saved meanwhile (as the poll would see it): the counts kept no longer hold
    pg.cleanup.set_keeps(&[fx.join("kept meanwhile")]);
    fake.reads.lock().unwrap().clear();
    let rooms_before = room_reads_here();
    pg.sync_flow();
    assert!(pg.cleanup.is_measuring(), "counted again");
    assert_eq!(room_reads_here(), rooms_before, "no room read on the window's thread");
    assert!(!fake.reads.lock().unwrap().contains(&ui), "no Keep list read on the window's thread");
    counts_end(&mut pg);
    assert!(!fake.reads.lock().unwrap().is_empty(), "the worker read it");
    assert!(sprawl_shell::cleanup_logic::TEST_ROOM_READS.lock().unwrap().iter().any(|(p, t)| p.starts_with(&fx) && *t != ui), "the worker read the room");
    assert_eq!(room_reads_here(), rooms_before);
    assert_eq!(pg.cleanup.review_size(&f[3], true), (10000, false), "exact with the list read now");
    let _ = std::fs::remove_dir_all(&fx);
}

/// Round 3 on PR 36 (C): a picture's or a sealed run reads nothing of the disk for its figures:
/// not as a review opens, and not for a count owed (left to the Advisor, which lets it go when
/// it counts nothing either). A window's page counts at the review.
#[test]
fn a_picture_or_sealed_run_counts_nothing_at_a_review_or_for_an_owed_count() {
    let (fx, scanned, f, _cleanup) = counted_fixture("gated");
    for (what, picture, persist) in [("a picture's", true, true), ("a sealed run's", false, false), ("a window's", false, true)] {
        let mut pg = CleanersPage::with_policy(Policy { persist, profile: false }).wired(None, None, None);
        pg.inline = true;
        pg.picture = picture;
        pg.recycle_on = false;
        pg.test_world = Some(std::rc::Rc::new(crate::clean_flow::tests::Fake::default()));
        pg.take(page_over(&fx, &scanned, f.clone(), OWN_GEN + 2));
        if pg.cleanup.is_measuring() {
            counts_end(&mut pg);
        }
        pg.cleanup.clear_counts();
        pg.act(&Hit::AppTick("app.discord".into()));
        pg.act(&Hit::Review);
        assert!(pg.sheet_open(), "{what}");
        let counts = what == "a window's";
        assert_eq!(pg.cleanup.is_measuring(), counts, "{what}: a count at the review");
        if counts {
            counts_end(&mut pg);
            continue;
        }
        // a count owed: not made by this page's poll
        pg.cleanup.owe_recount();
        pg.poll_flow();
        assert!(!pg.cleanup.is_measuring(), "{what}: no owed count made");
    }
    let _ = std::fs::remove_dir_all(&fx);
}

/// Round 2 on PR 36 (item 6): the bar counts the ticks as the run takes them. A ticked part the
/// report now has inside an unticked one (a parent it gained since) is counted by the bar, as
/// the review shows it and the run runs it: what is inside another is judged by the ticked
/// items, not by the report.
#[test]
fn the_bar_counts_a_ticked_part_inside_an_unticked_one_as_the_run_takes_it() {
    let mut r = report_of(OWN_GEN + 1, findings(), Vec::new());
    // Discord's cache: inside another item by the report (its parent isn't ticked)
    r.counted[3] = false;
    let mut pg = CleanersPage::new();
    pg.take(own_of(r));
    pg.cleanup.tick_many(vec![key(&home().join(DISCORD))]);
    let o = pg.own.as_ref().unwrap();
    let a = Active { tree: &o.tree, volumes: &o.volumes, report: &o.report, began: o.began, privacy_on: false, bin_on: pg.recycle_on };
    let runs = clean_flow::ticked(&pg.cleanup, &a).len();
    assert_eq!(runs, 1, "the run takes it");
    let (picked, _, bytes, _, _) = pg.ticked_sum();
    assert_eq!((picked, bytes), (1, 1 << 30), "the bar counts what the run takes");
}

#[test]
fn the_headline_rail_legend_and_group_draw_the_estimate_qualifier() {
    // every part ticked and counted by Preview in the selection: every figure exact (PR 27)
    let (fx, scanned, f, _cleanup) = counted_fixture("legend");
    let mut pg = writing_page();
    pg.picture = true;
    pg.recycle_on = false;
    pg.take(page_over(&fx, &scanned, f.clone(), OWN_GEN + 2));
    for app in ["app.firefox", "app.chrome", "app.discord", "app.slack"] {
        pg.act(&Hit::AppTick(app.into()));
    }
    pg.act(&Hit::Preview);
    pg.preview_poll();
    assert!(!pg.total().2, "counted in the selection: exact");
    let (pane, _, exact) = painted(&mut pg, 900.0, 560.0, true, true);
    // the same parts, Firefox's startup cache keeping its last week, and every part but that
    // one counted again: its figure is an estimate until counted, so "up to" shows on every
    // surface that adds it in, and only for it
    let mut f = f;
    f[1].set_action(Action::Clear { days: 7 }, false);
    pg.take(page_over(&fx, &scanned, f.clone(), OWN_GEN + 3));
    pg.act(&Hit::Untick);
    for app in ["app.firefox", "app.chrome", "app.discord", "app.slack"] {
        pg.act(&Hit::AppTick(app.into()));
    }
    pg.act(&Hit::PartTick("app.firefox/startup".into()));
    pg.act(&Hit::Preview);
    pg.preview_poll();
    assert_eq!(pg.cleanup.review_size(&f[1], false), (3000, true), "the estimate: up to");
    assert!([0, 2, 3, 4].iter().all(|&i| !pg.cleanup.review_size(&f[i], false).1), "the rest counted: exact");
    let (_, geo, estimated) = painted(&mut pg, 900.0, 560.0, true, true);
    let missing: Vec<_> = ["headline", "rail all", "rail kind", "group"].into_iter().filter(|surface| {
        !geo.rendered_sizes.iter().any(|(where_, label)| where_ == surface && label.starts_with("up to "))
    }).collect();
    assert!(missing.is_empty(), "missing estimates at {missing:?}: {:?}", geo.rendered_sizes);
    let stride = exact.pixels.len() / exact.height as usize;
    let top = (pane.y as usize + 67) * stride;
    let bottom = top + 16 * stride;
    assert!(exact.pixels[top..bottom] != estimated.pixels[top..bottom],
        "the estimated and exact sizes must paint different text in the legend");
    let _ = std::fs::remove_dir_all(&fx);
}

/// PR 27 round 5 on this tab: a count asked for while one goes (the ticks changed under it) is
/// owed, and the page's poll makes it once the first ends, for this tab's read: what was ticked
/// meanwhile is counted too.
#[test]
fn a_count_owed_while_one_goes_is_made_by_this_tabs_poll() {
    let (fx, scanned, f, _cleanup) = counted_fixture("recount");
    let mut pg = writing_page();
    pg.picture = true;
    pg.recycle_on = false;
    pg.take(page_over(&fx, &scanned, f.clone(), OWN_GEN + 2));
    // a window's page from here (it counts; the read above was taken as a picture's, uncounted)
    pg.picture = false;
    pg.test_world = Some(std::rc::Rc::new(crate::clean_flow::tests::Fake::default()));
    pg.act(&Hit::AppTick("app.discord".into()));
    pg.sync_flow();
    let count = |pg: &mut CleanersPage| {
        let world = pg.world();
        let o = pg.own.as_ref().unwrap();
        let a = Active { tree: &o.tree, volumes: &o.volumes, report: &o.report, began: o.began, privacy_on: pg.privacy_on, bin_on: pg.recycle_on };
        clean_flow::measure(&mut pg.cleanup, &a, &pg.memory, &*world);
    };
    count(&mut pg);
    assert!(pg.cleanup.is_measuring());
    // the ticks change while it goes, and their count is asked for: owed
    pg.cleanup.tick_many(vec![key(&f[0].path)]);
    pg.sync_flow();
    count(&mut pg);
    for _ in 0..500 {
        pg.poll_flow();
        if !pg.cleanup.review_size(&f[0], false).1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(pg.cleanup.review_size(&f[0], false), (6000, false), "counted by the owed count");
    let _ = std::fs::remove_dir_all(&fx);
}

/// PR 27 rounds 5, 8 and 9 on this tab: Preview counts each ticked part in the selection the
/// ticks make (its plan, where each goes, the Keep list the worker would load) and keeps the
/// count for the review's figures, which are exact from then on; a Keep saved since (another
/// window's, read again on the poll) makes them "up to" again, and Preview says its numbers are
/// stale.
#[test]
fn preview_counts_are_the_reviews_figures_until_a_keep_changes_them() {
    let (fx, scanned, f, _cleanup) = counted_fixture("counts");
    let mut pg = writing_page();
    pg.picture = true;
    pg.recycle_on = false;
    pg.take(page_over(&fx, &scanned, f.clone(), OWN_GEN + 2));
    pg.act(&Hit::AppTick("app.discord".into()));
    let discord = f[3].clone();
    assert!(pg.cleanup.review_size(&discord, false).1, "not counted yet: up to");
    pg.act(&Hit::Preview);
    pg.preview_poll();
    assert_eq!(pg.cleanup.review_size(&discord, false), (10000, false), "counted by Preview: the review's figure, exact");
    let Some(sprawl_shell::cleaners_logic::PreviewRun::Done(items, keys)) = &pg.preview else { panic!("counted") };
    assert!(!pg.preview_stale(items, keys));
    // a Keep inside it, saved since: the poll reads the Keep list the worker would load again
    pg.memory.decisions.push(sprawl_advisor::memory::Decision { path: discord.path.join("entry"), title: "kept".into(), verdict: sprawl_advisor::memory::Verdict::Keep, when: 0, exact: true });
    pg.poll_flow();
    assert!(pg.cleanup.review_size(&discord, false).1, "a Keep since the count: up to again");
    let Some(sprawl_shell::cleaners_logic::PreviewRun::Done(items, keys)) = &pg.preview else { panic!("kept") };
    assert!(pg.preview_stale(items, keys), "Preview says its numbers are stale");
    let _ = std::fs::remove_dir_all(&fx);
}

#[test]
fn full_paint_uses_the_fixture_owner_tool_eligibility() {
    let mut f = findings().remove(0);
    f.remedy = Remedy::Command;
    f.set_action(Action::Tool { command: "sprawl-fixture-tool.exe /cache".into() }, true);
    let chosen = key(&f.path);
    let report = report_of(OWN_GEN + 1, vec![f], Vec::new());
    let mut own = own_of(report);
    let mut fixture = FixtureAnalysis { drive: PathBuf::from(r"X:\"), home: home(), places: places(), packs: Vec::new(), owner_tools: true };
    let mut pg = CleanersPage::new();
    own.eligibility = TickEligibility::for_report(&own.report, Some(&fixture));
    pg.take(own);
    let _ = painted(&mut pg, 900.0, 560.0, true, true);
    assert_eq!(pg.safe().0, HashSet::from([chosen]));
    assert_eq!(pg.app_state(&pg.rows[0]), Some(TickState::Unchecked));

    let mut own = pg.own.take().unwrap();
    fixture.owner_tools = false;
    own.eligibility = TickEligibility::for_report(&own.report, Some(&fixture));
    pg.take(own);
    let _ = painted(&mut pg, 900.0, 560.0, false, true);
    assert!(pg.safe().0.is_empty());
    assert_eq!(pg.app_state(&pg.rows[0]), None);
}

#[test]
fn a_thumb_drag_refuses_a_fresh_click_before_repaint() {
    let mut pg = page();
    for id in ["app.chrome", "app.firefox", "app.discord", "app.slack"] {
        pg.act(&Hit::App(id.into()));
    }
    let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
    let tick = hit_rect(&geo, &Hit::AppTick("app.chrome".into())).unwrap();
    let (track, thumb) = geo.list_bar.unwrap();
    press(&mut pg, thumb);
    pg.handle(&Event::PointerMove { x: track.cx(), y: track.bottom() - 1.0 });
    release(&mut pg, track);
    assert!(pg.list_scroll > 0.0);
    press(&mut pg, tick);
    release(&mut pg, tick);
    assert!(pg.ticked_keys().is_empty());
}

#[test]
fn mandatory_bar_text_wraps_and_the_goals_named_warning_tracks_the_ticks() {
    let mut pg = page();
    pg.goal.field_mut().set_text("20");
    pg.act(&Hit::GoalTick);
    let amber = pg.goal_amber.clone().expect("goal picked an Amber part");
    let reason = "A long refusal is readable alongside the named Amber warning. ".repeat(5);
    pg.act(&Hit::Why(reason.clone()));
    let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
    assert!(geo.bar_message.1 > 20.0, "mandatory text has a full-width area");
    assert!(geo.bar_message.0.to_lowercase().contains(&amber.to_lowercase()) && geo.bar_message.0.contains(&reason));
    pg.act(&Hit::Rail(Entry::All));
    assert_eq!(pg.goal_amber.as_deref(), Some(amber.as_str()));
    pg.act(&Hit::Untick);
    assert!(pg.goal_amber.is_none());
}

#[test]
fn changing_rows_refuses_a_fresh_click_before_repaint() {
    for change in [Hit::Rail(Entry::Kind(GROUPS.iter().position(|g| *g == "Chat").unwrap())), Hit::App("app.chrome".into())] {
        let mut pg = page();
        let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
        let tick = hit_rect(&geo, &Hit::AppTick("app.firefox".into())).unwrap();
        let change = hit_rect(&geo, &change).unwrap();
        press(&mut pg, change);
        release(&mut pg, change);
        press(&mut pg, tick);
        release(&mut pg, tick);
        assert!(pg.ticked_keys().is_empty());
    }
}

#[test]
fn the_save_worker_error_leaves_the_list_reachable_and_details_scrollable() {
    let error = format!("line 37: {}\nexpected a table", "long-parser-token".repeat(300));
    let returned = error.clone();
    let mut pg = saving_page(Arc::new(move |_, _| Err(returned.clone())));
    pg.inline = false;
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    assert!(pg.flush_saves(Duration::from_secs(5)).is_err());
    let (pane, geo) = drawn(&mut pg, 900.0, 560.0, true);
    assert!(geo.bar_message.0.contains("Couldn't save Advisor memory. See Details.") && geo.bar_message.1 < 65.0);
    assert!(geo.list.y >= pane.y && geo.list.bottom() < pane.bottom() && geo.list.h >= 70.0);
    assert!(hit_rect(&geo, &Hit::AppTick("app.chrome".into())).is_some());
    let hit = hit_rect(&geo, &Hit::StatusDetails).unwrap();
    press(&mut pg, hit);
    release(&mut pg, hit);
    let (_, details) = drawn(&mut pg, 900.0, 560.0, true);
    assert!(details.side_bar.is_some() && details.side_content > details.side.h);
    assert!(pg.status().1.contains(&("Saving Advisor memory", error)));
}

#[test]
fn the_amber_warning_starts_the_bar_with_a_capital_and_keeps_the_goal_colon() {
    let mut pg = page();
    pg.goal.field_mut().set_text("20");
    pg.act(&Hit::GoalTick);
    let (fitted, _) = crate::cleaners_draw::fit_pieces(&mut |s| s.len() as f32, &pg.bar_pieces(), 0.0);
    assert!(joined(&fitted).starts_with("Takes time to get back: "));
    pg.goal_amber = None;
    let (fitted, _) = crate::cleaners_draw::fit_pieces(&mut |s| s.len() as f32, &pg.bar_pieces(), 0.0);
    assert_eq!(joined(&fitted), "Takes time to get back");
}

#[test]
fn wheel_and_resize_invalidate_a_tick_before_repaint() {
    let mut pg = page();
    for id in ["app.chrome", "app.firefox", "app.discord", "app.slack"] {
        pg.act(&Hit::App(id.into()));
    }
    for resize in [false, true] {
        let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
        let tick = geo.hits.iter().find(|(_, hit)| matches!(hit, Hit::AppTick(_) | Hit::PartTick(_))).unwrap().0;
        press(&mut pg, tick);
        if resize {
            pg.viewport_changed();
        } else {
            pg.handle(&Event::Wheel { dx: 0.0, dy: -40.0, precise: true });
        }
        release(&mut pg, tick);
        assert!(pg.ticked_keys().is_empty(), "stale click, resize={resize}");
        assert!(pg.hit_at(tick.cx(), tick.cy()).is_none(), "stale hit, resize={resize}");
        pg.list_scroll = 0.0;
    }
}

#[test]
fn a_refresh_collapses_the_folder_file_list() {
    let mut pg = page();
    pg.act(&Hit::Part("app.discord/cache".into()));
    pg.act(&Hit::Files);
    assert!(pg.files.is_some() && pg.files_list.is_some());
    pg.take(own(OWN_GEN + 2));
    assert!(pg.files.is_none() && pg.files_list.is_none());
    pg.act(&Hit::Files);
    assert_eq!(pg.files_list.as_ref().map(|list| list.1), Some(OWN_GEN + 2));
}

#[test]
fn fixture_path_display_keeps_original_unicode_boundaries() {
    let mut pg = page();
    pg.fixture = Some(PathBuf::from(r"D:\Fİxture"));
    assert_eq!(pg.shown_text("İ D:\\Fİxture\\é"), "İ C:\\é");
    assert_eq!(pg.shown_text("Önce İ D:\\FİXTURE\\a.txt, sonra d:\\fi\u{307}xture\\b.txt."),
        r"Önce İ C:\a.txt, sonra C:\b.txt.");
}

#[test]
fn the_goal_paint_uses_the_host_keyboard_focus() {
    let mut pg = page();
    pg.goal_focused = true;
    let (_, active) = drawn_with_focus(&mut pg, 900.0, 560.0, true, true);
    let (_, inactive) = drawn_with_focus(&mut pg, 900.0, 560.0, true, false);
    assert!(active.goal_has_keyboard);
    assert!(!inactive.goal_has_keyboard);
}

#[test]
fn the_goal_drag_timer_moves_the_selection_and_lost_input_stops_it() {
    let mut pg = page();
    pg.goal.field_mut().set_text(&"1234567890".repeat(20));
    pg.goal.field_mut().key(mdshared_ui::textfield::EditKey::Home, false, false);
    pg.goal_focused = true;
    drawn(&mut pg, 900.0, 560.0, true);
    let mut gfx = Gfx::new();
    let now = Instant::now();
    let grab = |pg: &mut CleanersPage, gfx: &mut Gfx| {
        let r = pg.geo.goal;
        let area = pg.goal.input_area(r, 1.0);
        assert_eq!(pg.goal_input.press(pg.goal.field_mut(), gfx, area, (r.x + 10.0, r.cy()), Default::default(), now), FieldOutcome::Focus);
        assert!(pg.goal_input.pointer_move(pg.goal.field_mut(), gfx, area, (r.right() + 70.0, r.cy()), now).taken());
        pg.goal_input.deadline().expect("edge-scroll timer armed")
    };
    let deadline = grab(&mut pg, &mut gfx);
    let selected = pg.goal.field().selected_text().len();
    assert!(pg.goal_timer(GOAL_TIMER, |goal, input, rect| {
        let area = goal.input_area(rect, 1.0);
        input.tick(goal.field_mut(), &mut gfx, area, deadline)
    }));
    assert!(pg.goal.field().selected_text().len() > selected);

    pg.let_go();
    assert!(!pg.goal_input.is_dragging() && pg.goal_input.deadline().is_none(), "lost capture ended the drag");
    grab(&mut pg, &mut gfx);
    pg.leave();
    assert!(!pg.goal_input.is_dragging() && pg.goal_input.deadline().is_none(), "leaving the tab ended the drag");
}

#[test]
fn a_privacy_selection_and_its_rail_entry_are_in_view_at_900_by_560() {
    let mut pg = page();
    let c = cookies();
    let part = key(&c.path);
    pg.privacy_on = true;
    pg.take(own_of(report_of(OWN_GEN + 2, findings(), vec![c])));
    pg.act(&Hit::Rail(Entry::Browsers));
    pg.act(&Hit::Privacy(part.clone()));
    pg.act(&Hit::PrivacyTick(part.clone()));
    pg.reveal = true;
    let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
    assert!(hit_rect(&geo, &Hit::Rail(Entry::Browsers)).is_some());
    assert!(hit_rect(&geo, &Hit::PrivacyTick(part)).is_some());
    assert!(geo.bar_message.0.contains("privacy items are deleted without the Recycle Bin"));
}

#[test]
fn a_part_brought_into_view_shows_its_top_in_a_short_list() {
    let mut pg = page();
    for id in ["app.chrome", "app.firefox", "app.discord", "app.slack"] {
        pg.act(&Hit::App(id.into()));
    }
    // Chrome's cache ticked, its cost under its title: a tall row
    pg.act(&Hit::PartTick("app.chrome/cache".into()));
    pg.act(&Hit::Part("app.chrome/cache".into()));
    pg.reveal = true;
    let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
    let (top, h) = geo.sel_top.unwrap();
    assert!(h + 80.0 > geo.list.h, "a row and two after it don't fit: {h} in {}", geo.list.h);
    assert!(top >= pg.list_scroll - 0.5 && top + h.min(geo.list.h) <= pg.list_scroll + geo.list.h + 0.5, "{top} {h} at {} in {}", pg.list_scroll, geo.list.h);
}

// ---- round 1 of pull request 24: the clean-up flow on this tab ------------------------------

#[test]
fn a_double_click_on_review_never_confirms_the_review_it_opened() {
    // Discord's cache alone: green, so the red button needs no box ticked
    let mut pg = writing_page();
    pg.memory_error = Some("x".into());
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
    let review = hit_rect(&geo, &Hit::Review).expect("Review is pressable");
    press(&mut pg, review);
    release(&mut pg, review);
    assert!(pg.sheet_open());
    let (_, geo) = drawn(&mut pg, 900.0, 560.0, true);
    let run = hit_rect(&geo, &Hit::Flow(FlowHit::Run)).expect("the red button is pressable");
    assert!(!(run.x < review.right() && review.x < run.right() && run.y < review.bottom() && review.y < run.bottom()), "never where Review was");
    // the second press of the double-click, even on the red button
    let second = Event::Press { x: run.cx(), y: run.cy(), button: Button::Left, clicks: 2 };
    if pg.sheet_input(&second).is_none() {
        pg.handle(&second);
    }
    let up = Event::Release { x: run.cx(), y: run.cy(), button: Button::Left };
    if pg.sheet_input(&up).is_none() {
        pg.handle(&up);
    }
    assert_eq!(pg.flow.said, None, "the opening click sequence confirms nothing");
    // a press of its own acts (it reaches the memory gate)
    let one = Event::Press { x: run.cx(), y: run.cy(), button: Button::Left, clicks: 1 };
    if pg.sheet_input(&one).is_none() {
        pg.handle(&one);
    }
    if pg.sheet_input(&up).is_none() {
        pg.handle(&up);
    }
    assert!(pg.flow.said.as_deref().is_some_and(|s| s.starts_with("Nothing was cleaned. What the Advisor remembers")), "{:?}", pg.flow.said);
}

#[test]
fn nothing_changes_the_ticks_or_the_read_while_a_clean_up_runs() {
    let mut pg = writing_page();
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    let before = pg.ticked_keys();
    let spare = sprawl_advisor::clean::Spare::default();
    let plan = pg.cleanup.plan_run(std::iter::empty(), &mut Vec::new(), &tree(), &sprawl_advisor::safety::Never::default_list(), &spare, &pg.cleanup.selection(true), |_| None, |_| None);
    pg.cleanup.started(sprawl_shell::cleanup_logic::Running::start(plan, Vec::new(), spare));
    for h in [Hit::AppTick("app.firefox".into()), Hit::PartTick("app.discord/cache".into()), Hit::Usual, Hit::TickSafe, Hit::Untick, Hit::GoalTick, Hit::Check, Hit::Review, Hit::Preview] {
        pg.act(&h);
        assert_eq!(pg.ticked_keys(), before, "{h:?}");
        assert_eq!(pg.note.as_deref(), Some(crate::advisor_page::WHY_RUNNING), "{h:?} says why");
    }
    assert!(pg.reading().is_none() && !pg.sheet_open() && pg.preview.is_none());
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    assert!(hit_rect(&geo, &Hit::Check).is_none() && hit_rect(&geo, &Hit::Why(crate::advisor_page::WHY_RUNNING.into())).is_some());
}

#[test]
fn rules_owed_are_settled_by_this_tabs_own_read_when_it_is_made() {
    let (rd, _) = reader(ok);
    let mut pg = CleanersPage::new().wired(Some(rd), None, None);
    pg.inline = true;
    pg.memory.rules_gen = pg.memory.rules_seen + 1;
    // the read failed: still owed
    let (bad, _) = reader(|_| Answer { memory: None, procs: None, own: Err(OwnFailed::Unreadable) });
    let mut failed = CleanersPage::new().wired(Some(bad), None, None);
    failed.inline = true;
    failed.memory.rules_gen = failed.memory.rules_seen + 1;
    failed.start_read();
    failed.poll();
    assert!(failed.memory.check_owed());
    pg.start_read();
    pg.poll();
    assert!(!pg.memory.check_owed(), "a read made with the rules as they are settles it");
}

#[test]
fn a_read_after_put_back_is_made_again_even_with_one_in_flight() {
    let (rd, jobs) = reader(ok);
    let mut pg = CleanersPage::new().wired(Some(rd), None, None);
    pg.inline = true;
    pg.frozen = true;
    pg.start_read();
    assert_eq!(jobs.lock().unwrap().len(), 1);
    pg.flow.remake_cleaners = true;
    pg.poll_flow();
    assert_eq!(jobs.lock().unwrap().len(), 2, "read again, the one in flight dropped");
    assert!(!pg.flow.remake_cleaners);
}

/// A fixture folder made fresh under the session's fixture base (never under Documents, never one
/// already there).
fn fresh_fixture(name: &str) -> (PathBuf, crate::TestCleanup) {
    let base = crate::clean_flow::tests::fixture_base();
    std::fs::create_dir_all(&base).unwrap();
    let stamp = SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let fx = base.join(format!("sprawl-{name}-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&fx).expect("a new folder");
    let cleanup = crate::TestCleanup::Dir(fx.clone());
    (fx, cleanup)
}

#[test]
fn preview_counts_on_a_fixture_and_deletes_nothing() {
    let (fx, _cleanup) = fresh_fixture("preview");
    let cache = fx.join(FF_CACHE);
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(cache.join("entry"), vec![0u8; 4096]).unwrap();
    let mut pg = writing_page();
    pg.picture = true;
    let mut own = own_of(report_of(OWN_GEN + 2, vec![finding_at("web.firefox-cache", cache.clone(), 4096, Risk::Green), finding_at("app.firefox/startup", fx.join(FF_START), 0, Risk::Green)], Vec::new()));
    own.tree = Arc::new(Tree { root_path: fx.clone(), ..(*tree()).clone() });
    // the fixture is this read's account (its parts are the user's own there)
    own.eligibility = TickEligibility::gather(&own.report, Some(&fx), |f| fixture_tool_held(f, false));
    pg.take(own);
    pg.act(&Hit::AppTick("app.firefox".into()));
    pg.act(&Hit::Preview);
    pg.preview_poll();
    assert!(matches!(pg.preview, Some(sprawl_shell::cleaners_logic::PreviewRun::Done(..))));
    assert_eq!(pg.sel, Some(Sel::Preview));
    assert!(pg.cleanup.running().is_none());
    assert!(cache.join("entry").exists(), "Preview only counts");
    pg.act(&Hit::PreviewClose);
    assert!(pg.preview.is_none() && pg.sel.is_none());
    let _ = std::fs::remove_dir_all(&fx);
}

/// Round 9 #1 on this tab: for each outcome, every Put back button left keeps its exact
/// rectangle (what Put back says goes under the rows), with no message showing before.
#[test]
fn nothing_moves_under_a_put_back_on_this_tab_for_any_outcome() {
    for (what, restore) in crate::advisor_page::tests::outcomes() {
        let mut pg = writing_page();
        let (done, ids) = crate::advisor_page::tests::three_parts();
        pg.cleanup.set_done(Some(done));
        pg.flow.restore_with = Some(restore);
        assert!(pg.flow.said.is_none());
        let rects = |geo: &Geo| geo.hits.iter().filter_map(|(r, h)| match h { Hit::Flow(FlowHit::RegBack(id)) => Some((*id, *r)), _ => None }).collect::<Vec<_>>();
        let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
        let before = rects(&geo);
        let r = hit_rect(&geo, &Hit::Flow(FlowHit::RegBack(ids[1]))).unwrap();
        press(&mut pg, r);
        release(&mut pg, r);
        let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
        let kept: Vec<_> = before.iter().filter(|(id, _)| what != "wrote" || *id != ids[1]).copied().collect();
        assert_eq!(rects(&geo), kept, "{what}: every Put back left is where it was");
    }
}

/// Round 10 #2 on this tab: a note showing above the result's rows (why a press did nothing)
/// stays through a Put back, for each outcome: the rows under it don't move up.
#[test]
fn a_note_above_the_result_on_this_tab_stays_through_a_put_back() {
    let (mut moved, mut gone) = (Vec::new(), Vec::new());
    for (what, restore) in crate::advisor_page::tests::outcomes() {
        let mut pg = writing_page();
        let (done, ids) = crate::advisor_page::tests::three_parts();
        pg.cleanup.set_done(Some(done));
        pg.flow.restore_with = Some(restore);
        pg.note = Some(crate::advisor_page::WHY_RUNNING.into());
        let rects = |geo: &Geo| geo.hits.iter().filter_map(|(r, h)| match h { Hit::Flow(FlowHit::RegBack(id)) => Some((*id, *r)), _ => None }).collect::<Vec<_>>();
        let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
        let before = rects(&geo);
        assert_eq!(before.len(), 3);
        let r = hit_rect(&geo, &Hit::Flow(FlowHit::RegBack(ids[1]))).unwrap();
        press(&mut pg, r);
        release(&mut pg, r);
        let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
        let kept: Vec<_> = before.iter().filter(|(id, _)| what != "wrote" || *id != ids[1]).copied().collect();
        if rects(&geo) != kept {
            moved.push(what);
        }
        if pg.note.is_none() {
            gone.push(what);
        }
    }
    assert!(moved.is_empty(), "the rows moved after {moved:?}");
    assert!(gone.is_empty(), "the note went after {gone:?}");
}

/// [`findings`]' two kinds (Browsers, Chat) and Media and Games: four kinds.
fn four_kinds() -> Vec<Finding> {
    let mut f = findings();
    f.push(finding("app.spotify/browser", r"AppData\Local\Spotify\Browser\Cache", 100 * MB, Risk::Green));
    f.push(finding("app.steam/web", r"AppData\Local\Steam\htmlcache", 80 * MB, Risk::Green));
    f
}

/// [`four_kinds`] and Developer tools: one kind more.
fn five_kinds() -> Vec<Finding> {
    let mut f = four_kinds();
    f.push(finding("app.vscode/code-cache", r"AppData\Roaming\Code\Code Cache", 60 * MB, Risk::Green));
    f
}

/// A writing page whose reads answer with what `next` holds when each read is made.
fn page_reading(next: &Arc<Mutex<Result<Vec<Finding>, OwnFailed>>>) -> CleanersPage {
    let n = next.clone();
    let (rd, _) = reader(move |gen| {
        let own = n.lock().unwrap().clone().map(|f| own_of(report_of(gen, f, Vec::new())));
        Answer { memory: None, procs: Some((Instant::now(), Some(HashSet::new()))), own }
    });
    let mut pg = CleanersPage::with_policy(Policy { persist: true, profile: false }).wired(Some(rd), None, None);
    pg.inline = true;
    // its parts are nowhere on disk: a Keep list that can't be read counts none of them (each
    // stays "up to" the read's figure, as drawn)
    pg.test_world = Some(std::rc::Rc::new(crate::clean_flow::tests::Fake { keeps: Err("not read".into()), ..Default::default() }));
    pg.start_read();
    pg.poll();
    pg
}

/// Round 10 #1: a Put back that wrote reads this tab again, and the new report can have a kind
/// more, a kind fewer, or fail. At a width where the kinds' legend wraps differently for the
/// two reports, the summary keeps its height while the result shows: every Put back left keeps
/// its exact rectangle. The read is the real one (`poll_flow` makes it again, `poll` takes it);
/// once the result is gone the summary takes the new report's own height.
#[test]
fn a_read_under_the_result_moves_no_put_back() {
    // the four kinds' legend is one line here, the five kinds' two
    const W: f32 = 660.0;
    let cases = [
        ("a kind more", four_kinds(), Ok(five_kinds())),
        ("a kind fewer", five_kinds(), Ok(four_kinds())),
        ("a failed read", five_kinds(), Err(OwnFailed::Unreadable)),
    ];
    let mut moved = Vec::new();
    for (what, first, then) in cases {
        let next = Arc::new(Mutex::new(Ok(first)));
        let mut pg = page_reading(&next);
        let kinds = pg.kinds().len();
        let (_, geo) = drawn(&mut pg, W, 860.0, true);
        let summary_before = geo.rail.y;
        let (done, ids) = crate::advisor_page::tests::three_parts();
        pg.cleanup.set_done(Some(done));
        pg.flow.restore_with = Some(crate::advisor_page::tests::restored_ok);
        let rects = |geo: &Geo| geo.hits.iter().filter_map(|(r, h)| match h { Hit::Flow(FlowHit::RegBack(id)) => Some((*id, *r)), _ => None }).collect::<Vec<_>>();
        let (_, geo) = drawn(&mut pg, W, 860.0, true);
        let before = rects(&geo);
        assert_eq!(before.len(), 3, "{what}: three Put backs shown");
        *next.lock().unwrap() = then;
        let r = hit_rect(&geo, &Hit::Flow(FlowHit::RegBack(ids[1]))).unwrap();
        press(&mut pg, r);
        release(&mut pg, r);
        assert!(pg.flow.remake_cleaners, "{what}: Put back wrote, so the tab reads again");
        // the window's next frames: the read made again, then taken
        pg.poll_flow();
        pg.poll();
        assert_ne!(pg.kinds().len(), kinds, "{what}: the new report is on show");
        let (_, geo) = drawn(&mut pg, W, 860.0, true);
        let kept: Vec<_> = before.iter().filter(|(id, _)| *id != ids[1]).copied().collect();
        if rects(&geo) != kept {
            moved.push(what);
        }
        // the result dismissed: the summary is the new report's own, which is not the old one's
        pg.cleanup.set_done(None);
        pg.poll_flow();
        let (_, geo) = drawn(&mut pg, W, 860.0, true);
        assert_ne!(geo.rail.y, summary_before, "{what}: at this width the legend wraps differently for the two reads");
    }
    assert!(moved.is_empty(), "a Put back moved after {moved:?}");
}

/// Fable on PR 24: the summary's legend is cut to the lines that fit only while the summary's
/// height is held under a clean-up's result. Not held, at scales 1, 1.25, 1.5 and 1.75 and at
/// widths where the legend takes one line and two, every line draws, the last one included
/// (its snapped place may end a hair past the unsnapped height it was given). A result shown
/// over the same legend keeps every line too.
#[test]
fn the_legends_last_line_draws_whenever_the_summary_is_its_own() {
    let mut cut = Vec::new();
    let mut lines = BTreeSet::new();
    for scale in [1.0, 1.25, 1.5, 1.75] {
        for w in (560..=1400).step_by(20) {
            let w = w as f32;
            let mut pg = page();
            pg.take(own_of(report_of(OWN_GEN + 2, five_kinds(), Vec::new())));
            let (_, geo) = drawn_at(&mut pg, w, 860.0, scale);
            assert_eq!(geo.legend.len(), 5, "x{scale} {w}: five kinds");
            let tops: BTreeSet<i32> = geo.legend.iter().filter(|r| r.w > 0.0).map(|r| r.y.round() as i32).collect();
            lines.insert(tops.len());
            if geo.legend.iter().any(|r| r.w <= 0.0) {
                cut.push((scale, w, "its own"));
            }
            // a result shown over the same legend: held at the height it was given
            let (done, _) = crate::advisor_page::tests::three_parts();
            pg.cleanup.set_done(Some(done));
            let (_, geo) = drawn_at(&mut pg, w, 860.0, scale);
            if geo.legend.iter().any(|r| r.w <= 0.0) {
                cut.push((scale, w, "held"));
            }
        }
    }
    assert!(cut.is_empty(), "a legend line was not drawn at {cut:?}");
    assert!(lines.contains(&1) && lines.contains(&2), "one line and two were drawn: {lines:?}");
}

/// Every Put back button on the page as drawn, by its part, with its place.
fn put_back_rects(geo: &Geo) -> Vec<(u64, Rect)> {
    geo.hits.iter().filter_map(|(r, h)| match h { Hit::Flow(FlowHit::RegBack(id)) => Some((*id, *r)), _ => None }).collect()
}

/// Follow-up 1 to PR 24: what the window tells this tab without a press moves no Put back
/// while a clean-up's result shows, at scales 1 and 1.5. A refusal that comes then is said under
/// the rows; the window's next message leaves it there, and leaves a refusal note that was above
/// the rows before the result came where it is (both until a press: round 2 of PR 34).
#[test]
fn what_the_window_says_moves_no_put_back_under_a_result() {
    let mut moved = Vec::new();
    for scale in [1.0, 1.5] {
        for what in ["a refusal comes", "the next message comes after one under the rows", "the next message drops one above the rows"] {
            let mut pg = writing_page();
            if what.ends_with("above the rows") {
                // refused before the result came: the refusal note is first in the bar
                pg.show_refusal("Preparing Tree View. Try again in a moment.");
            }
            let (done, _) = crate::advisor_page::tests::three_parts();
            pg.cleanup.set_done(Some(done));
            if what.ends_with("under the rows") {
                pg.show_refusal("Preparing Tree View. Try again in a moment.");
                if pg.note_below.is_none() || pg.note.is_some() {
                    moved.push((scale, "a refusal under a result went above its rows"));
                    continue;
                }
            }
            let (_, geo) = drawn_at(&mut pg, 1360.0, 860.0, scale);
            let before = put_back_rects(&geo);
            assert_eq!(before.len(), 3);
            if what == "a refusal comes" {
                pg.show_refusal("Preparing Tree View. Try again in a moment.");
            } else {
                pg.show_said(Some("Copied the path."));
            }
            let (_, geo) = drawn_at(&mut pg, 1360.0, 860.0, scale);
            if put_back_rects(&geo) != before {
                moved.push((scale, what));
                continue;
            }
            let below = if what.ends_with("above the rows") { None } else { Some("Preparing Tree View. Try again in a moment.") };
            assert_eq!(pg.note_below.as_deref(), below, "{what}");
        }
    }
    assert!(moved.is_empty(), "a Put back moved when {moved:?}");
    // with no result, a refusal is the bar's first note and the next message drops it, as before
    let mut pg = writing_page();
    pg.show_refusal("Preparing Tree View. Try again in a moment.");
    assert_eq!(pg.bar_pieces().first().map(|p| p.text.as_str()), Some("Preparing Tree View. Try again in a moment."));
    pg.show_said(Some("Copied the path."));
    assert!(pg.note.is_none() && pg.note_below.is_none());
}

/// Round 2 of PR 34: with a result taller than the pane, scrolled to its end, what the window
/// tells this tab without a press moves no Put back at scales 1 and 1.5: the box under the rows
/// neither goes (the window's next message) nor gets shorter (a shorter refusal after a longer
/// one), so the pane's end, and the rows, stay where they are. A press here takes the box away,
/// and swallows the rest of its click sequence.
#[test]
fn what_the_window_says_moves_no_put_back_scrolled_to_the_end() {
    const LONG: &str = "Sprawl can't do that while the drive is being read. It goes on by itself when the read ends; try again then, or press Stop on the read first if it should go now.";
    const SHORT: &str = "Preparing Tree View. Try again in a moment.";
    let mut moved = Vec::new();
    for scale in [1.0, 1.5] {
        for what in ["the window's next message", "a shorter refusal"] {
            let mut pg = writing_page();
            let (done, _) = crate::advisor_page::tests::three_parts();
            pg.cleanup.set_done(Some(done));
            pg.show_refusal(LONG);
            pg.side_scroll = 1e6;
            let (_, geo) = drawn_at(&mut pg, 1360.0, 620.0, scale);
            assert!(geo.side_content > geo.side.h + 40.0, "the result is taller than the pane: {} in {}", geo.side_content, geo.side.h);
            assert!((pg.side_scroll - (geo.side_content - geo.side.h)).abs() < 0.5, "scrolled to its end");
            let before = put_back_rects(&geo);
            assert_eq!(before.len(), 3);
            if what == "a shorter refusal" {
                pg.show_refusal(SHORT);
            } else {
                pg.show_said(Some("Copied the path."));
            }
            let (_, geo) = drawn_at(&mut pg, 1360.0, 620.0, scale);
            if put_back_rects(&geo) != before {
                moved.push((scale, what));
            }
        }
    }
    assert!(moved.is_empty(), "a Put back moved after {moved:?}");
    // a press here (a rail row, which changes nothing above the rows) takes the box away: the
    // rest of its sequence is swallowed
    let mut pg = writing_page();
    let (done, _) = crate::advisor_page::tests::three_parts();
    pg.cleanup.set_done(Some(done));
    pg.show_refusal(SHORT);
    let (_, geo) = drawn_at(&mut pg, 1360.0, 620.0, 1.0);
    let rail = geo.hits.iter().find_map(|(_, h)| matches!(h, Hit::Rail(_)).then(|| h.clone())).unwrap();
    pg.flow.rows_moved = false;
    let above = crate::flow_draw::said_with(pg.note.as_deref(), pg.flow.said.as_deref());
    pg.act(&rail);
    assert_eq!(crate::flow_draw::said_with(pg.note.as_deref(), pg.flow.said.as_deref()), above, "nothing above the rows changed");
    assert!(pg.note_below.is_none() && pg.flow.rows_moved);
}

/// Follow-up 2 to PR 24: a press on this tab that changes what shows above a result's rows
/// (here a note going) moves them under the pointer: the rest of its click sequence is
/// swallowed, so a double-click's second press puts nothing back; a single click then acts.
#[test]
fn a_press_that_moves_the_result_swallows_the_rest_of_its_sequence() {
    let mut pg = writing_page();
    let (done, ids) = crate::advisor_page::tests::three_parts();
    pg.cleanup.set_done(Some(done));
    pg.flow.restore_with = Some(crate::advisor_page::tests::restored_partial);
    pg.note = Some(WHY_BUSY.into());
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    let before = put_back_rects(&geo);
    let rail = geo.hits.iter().find_map(|(r, h)| matches!(h, Hit::Rail(_)).then_some(*r)).unwrap();
    press(&mut pg, rail);
    release(&mut pg, rail);
    assert!(pg.note.is_none());
    assert!(pg.flow.rows_moved, "the rows moved under the pointer");
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    assert_ne!(put_back_rects(&geo), before, "the note going moved the rows");
    let r = hit_rect(&geo, &Hit::Flow(FlowHit::RegBack(ids[1]))).unwrap();
    let restored = crate::advisor_page::tests::restored();
    pg.handle(&Event::Press { x: r.cx(), y: r.cy(), button: Button::Left, clicks: 2 });
    release(&mut pg, r);
    assert_eq!(crate::advisor_page::tests::restored(), restored, "the second press puts nothing back");
    press(&mut pg, r);
    release(&mut pg, r);
    assert_eq!(crate::advisor_page::tests::restored(), restored + 1, "a single click acts");
    // a press that changes nothing above the rows moves nothing
    pg.flow.put_back_at = None;
    pg.flow.rows_moved = false;
    press(&mut pg, rail);
    release(&mut pg, rail);
    assert!(!pg.flow.rows_moved);
}

/// Round 9 #3 on this tab: the second guard. A part that left some values keeps its button
/// under the pointer; the double-click's second press is swallowed at the press.
#[test]
fn put_back_on_this_tab_swallows_the_rest_of_its_sequence() {
    let mut pg = writing_page();
    let (done, ids) = crate::advisor_page::tests::three_parts();
    pg.cleanup.set_done(Some(done));
    pg.flow.restore_with = Some(crate::advisor_page::tests::restored_partial);
    let before = crate::advisor_page::tests::restored();
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    let r = hit_rect(&geo, &Hit::Flow(FlowHit::RegBack(ids[1]))).unwrap();
    press(&mut pg, r);
    release(&mut pg, r);
    assert_eq!(crate::advisor_page::tests::restored(), before + 1);
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    assert_eq!(hit_rect(&geo, &Hit::Flow(FlowHit::RegBack(ids[1]))), Some(r), "its button stays under the pointer");
    pg.handle(&Event::Press { x: r.cx(), y: r.cy(), button: Button::Left, clicks: 2 });
    release(&mut pg, r);
    assert_eq!(crate::advisor_page::tests::restored(), before + 1, "the second press puts nothing back");
}

#[test]
fn put_back_on_this_tab_acts_once_for_a_double_click() {
    let mut pg = writing_page();
    let (done, ids) = crate::advisor_page::tests::three_parts();
    pg.cleanup.set_done(Some(done));
    pg.flow.restore_with = Some(crate::advisor_page::tests::restored_ok);
    let before = crate::advisor_page::tests::restored();
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    let r = hit_rect(&geo, &Hit::Flow(FlowHit::RegBack(ids[0]))).unwrap();
    let next = hit_rect(&geo, &Hit::Flow(FlowHit::RegBack(ids[1]))).unwrap();
    press(&mut pg, r);
    release(&mut pg, r);
    assert_eq!(crate::advisor_page::tests::restored(), before + 1);
    // round 7 #1: the row stays, with no button; the next part's button is at its own place
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    assert!(geo.hits.iter().all(|(x, h)| !(x.contains(r.cx(), r.cy()) && matches!(h, Hit::Flow(FlowHit::RegBack(_))))), "no Put back under the pointer");
    assert_eq!(hit_rect(&geo, &Hit::Flow(FlowHit::RegBack(ids[1]))), Some(next));
    // the double-click's second press
    pg.handle(&Event::Press { x: r.cx(), y: r.cy(), button: Button::Left, clicks: 2 });
    release(&mut pg, r);
    assert_eq!(crate::advisor_page::tests::restored(), before + 1, "nothing more is put back");
    assert_eq!(pg.cleanup.done().unwrap().registry.len(), 3);
}

#[test]
fn remembered_ticks_wait_while_a_clean_up_runs() {
    let mut pg = page();
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    // the next time the tab opens, with this memory, while a clean-up runs (one with nothing
    // in it, never polled here)
    let mut next = CleanersPage::new();
    next.memory = pg.memory.clone();
    let t = tree();
    let spare = sprawl_advisor::clean::Spare::default();
    let plan = next.cleanup.plan_run(std::iter::empty(), &mut Vec::new(), &t, &sprawl_advisor::safety::Never::default_list(), &spare, &next.cleanup.selection(true), |_| None, |_| None);
    next.cleanup.started(sprawl_shell::cleanup_logic::Running::start(plan, Vec::new(), spare));
    next.take(own(OWN_GEN + 2));
    assert_eq!(next.ticked_keys(), BTreeSet::new(), "nothing put back under the run");
    assert!(next.restore_pending, "put back once it has ended");
}

#[test]
fn a_press_on_a_disabled_tick_during_a_run_says_why_in_this_tabs_running_pane() {
    let mut pg = writing_page();
    let t = tree();
    let spare = sprawl_advisor::clean::Spare::default();
    let plan = pg.cleanup.plan_run(std::iter::empty(), &mut Vec::new(), &t, &sprawl_advisor::safety::Never::default_list(), &spare, &pg.cleanup.selection(true), |_| None, |_| None);
    pg.cleanup.started(sprawl_shell::cleanup_logic::Running::start(plan, Vec::new(), spare));
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    let before = geo.side_content;
    let why = hit_rect(&geo, &Hit::Why(crate::advisor_page::WHY_RUNNING.into())).expect("a tick, disabled, says why");
    press(&mut pg, why);
    release(&mut pg, why);
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    assert!(geo.side_content >= before + 14.0, "the reason is painted in the running pane: {before} -> {}", geo.side_content);
}

#[test]
fn the_first_reads_rules_are_those_of_the_memory_it_read() {
    // the page's memory not read yet; the read reads it, with rules changed since last checked
    let (r, _) = reader(|gen| {
        let mut m = Memory::fresh();
        m.rules_gen = 4;
        m.rules_seen = 3;
        Answer { memory: Some(Ok(m)), procs: Some((Instant::now(), Some(HashSet::new()))), own: Ok(own(gen)) }
    });
    let mut pg = CleanersPage::with_policy(Policy::SEALED).wired(Some(r), None, None).unread();
    pg.inline = true;
    pg.start_read();
    assert!(pg.poll() && pg.report().is_some());
    assert_eq!(pg.memory.rules_gen, 4);
    assert!(!pg.memory.check_owed(), "made with those rules: nothing is owed, no second read");
}

#[test]
fn the_first_read_keeps_its_own_rules_when_the_advisor_installs_the_memory_first() {
    let read = || {
        let mut m = Memory::fresh();
        m.rules_gen = 4;
        m.rules_seen = 3;
        m
    };
    let (r, _) = reader(move |gen| Answer { memory: Some(Ok(read())), procs: Some((Instant::now(), Some(HashSet::new()))), own: Ok(own(gen)) });
    let mut pg = CleanersPage::with_policy(Policy::SEALED).wired(Some(r), None, None).unread();
    pg.inline = true;
    pg.start_read();
    // the Advisor's own read of the memory lands first, before this read is taken in
    pg.take_memory(Some(Ok(read())));
    assert!(pg.memory.check_owed());
    assert!(pg.poll() && pg.report().is_some());
    assert!(!pg.memory.check_owed(), "made with the rules of the memory it read: what was owed is settled");
}

/// The AI lists and a sealed Community view offer no live operation.
#[test]
fn sealed_community_and_ai_lists_offer_no_live_action() {
    for entry in [Entry::Community, Entry::Proposed, Entry::Unknown] {
        for (w, h) in [(1360.0, 860.0), (900.0, 560.0)] {
            let mut pg = page();
            pg.act(&Hit::Rail(entry));
            let (_, geo) = drawn(&mut pg, w, h, true);
            for (r, hit) in &geo.hits {
                if r.x >= geo.list.x - 0.5 {
                    assert!(matches!(hit, Hit::ListBar | Hit::SideBar | Hit::PaneDetails | Hit::PaneAsk | Hit::LeftOut | Hit::StatusDetails | Hit::Review | Hit::Preview | Hit::TickSafe | Hit::GoalTick | Hit::Goal | Hit::Why(_)), "{entry:?} at {w}x{h}: {hit:?} at {r:?}");
                }
            }
            assert!(!geo.hits.iter().any(|(_, h)| matches!(h, Hit::Usual)), "{entry:?}: no usual ticks on an AI or community list");
        }
    }
}

fn community_page(prefs: &Settings) -> CleanersPage {
    let mut pg = CleanersPage::with_policy(Policy::LIVE).wired(None, None, None);
    pg.take_memory(Some(Ok(Memory::fresh())));
    pg.settings(prefs);
    pg.act(&Hit::Rail(Entry::Community));
    pg
}

#[test]
fn saved_community_choice_and_work_offline_gate_manual_and_automatic_downloads() {
    use std::sync::atomic::AtomicUsize;
    let scratch = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-cleans-download").unwrap();
    let mut settings = Settings::default();
    let mut pg = community_page(&settings);
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    pg.downloads.inject(scratch.path().join("community"), move |url| {
        seen.fetch_add(1, Ordering::SeqCst);
        let body = match url {
            community::WINAPP2_URL => "[A Cache]\nFileKey1=%LocalAppData%\\A\\Cache|*.*|RECURSE",
            community::CLEANERML_LIST => "[]",
            _ => panic!("unexpected GET {url}"),
        };
        Ok(sprawl_advisor::llm::http::Response { status: 200, retry_after: None, body: body.into() })
    });
    pg.community_visit();
    pg.act(&Hit::FetchCommunity);
    assert_eq!(pg.note.as_deref(), Some(downloads::OFF));
    settings.set_bool(downloads::SETTING, true);
    settings.set_bool("offline", true);
    pg.settings(&settings);
    pg.community_visit();
    pg.act(&Hit::FetchCommunity);
    assert_eq!(pg.note.as_deref(), Some(downloads::OFFLINE));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(!pg.downloads.running());

    settings.set_bool("offline", false);
    settings.set("tuneCommunityDays", 1);
    pg.settings(&settings);
    pg.community_visit();
    assert!(pg.downloads.running(), "the configured one-day interval is due");
    pg.act(&Hit::FetchCommunity);
    assert_eq!(pg.note.as_deref(), Some(downloads::FETCHING));
    finish_community_download(&mut pg);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert!(pg.downloads.status.as_ref().unwrap().sources[1].error.contains("no CleanerML file"));
    assert!(pg.community_status().unwrap().contains("download failed"));
    pg.community_visit();
    assert!(!pg.downloads.running());
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    assert!(geo.hits.iter().any(|(_, hit)| *hit == Hit::FetchCommunity));
    pg.act(&Hit::FetchCommunity);
    finish_community_download(&mut pg);
    assert_eq!(calls.load(Ordering::SeqCst), 4, "manual fetch bypasses the interval");

    pg.memory.community_off = false;
    settings.set_bool(downloads::SETTING, false);
    pg.settings(&settings);
    pg.community_visit();
    pg.act(&Hit::FetchCommunity);
    assert_eq!(pg.note.as_deref(), Some(downloads::OFF), "an explicit off beats legacy memory");
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert!(!pg.downloads.running());
}

fn finish_community_download(pg: &mut CleanersPage) {
    let limit = Instant::now() + Duration::from_secs(5);
    while !pg.community_poll() {
        assert!(Instant::now() < limit, "the injected download did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn community_settings_on() -> Settings {
    let mut settings = Settings::default();
    settings.set_bool(downloads::SETTING, true);
    settings
}

fn sample_community_response(url: &str) -> Result<sprawl_advisor::llm::http::Response, String> {
    let body = if url == community::WINAPP2_URL { "[A Cache]\nFileKey1=%LocalAppData%\\A\\Cache|*.*|RECURSE" } else { "[]" };
    Ok(sprawl_advisor::llm::http::Response { status: 200, retry_after: None, body: body.into() })
}

#[test]
fn pack_changes_invalidate_the_review_even_if_status_cannot_be_saved() {
    let scratch = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-community-review").unwrap();
    std::fs::create_dir(scratch.path().join("status.toml")).unwrap();
    let mut pg = community_page(&community_settings_on());
    pg.downloads.inject(scratch.path().to_path_buf(), sample_community_response);
    pg.take(page().own.take().unwrap());
    pg.cleanup.review_ticks();
    pg.flow.origin = Some(Origin::Cleaners);
    pg.flow.remake_advisor = false;
    pg.act(&Hit::FetchCommunity);
    finish_community_download(&mut pg);
    assert!(pg.flow.remake_advisor && !pg.sheet_open());
    assert!(pg.community_error.as_deref().unwrap().contains("save community download status"));
}

#[test]
fn a_failed_fetch_keeps_the_existing_review() {
    let scratch = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-community-failed").unwrap();
    let mut pg = community_page(&community_settings_on());
    pg.downloads.inject(scratch.path().to_path_buf(), |_| Err("source unreachable".into()));
    pg.take(page().own.take().unwrap());
    pg.cleanup.review_ticks();
    pg.flow.origin = Some(Origin::Cleaners);
    pg.flow.remake_advisor = false;
    pg.act(&Hit::FetchCommunity);
    finish_community_download(&mut pg);
    assert!(!pg.flow.remake_advisor && pg.sheet_open());
    assert_eq!(pg.downloads.status.as_ref().unwrap().sources[0].error, "source unreachable");
}

#[test]
fn another_windows_published_catalogue_and_saved_choices_replace_cached_values() {
    let scratch = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-community-profile").unwrap();
    let config = scratch.path().join("Sprawl").join("settings.ini");
    let advisor = scratch.path().join(r"Sprawl\advisor");
    let dir = advisor.join("community");
    std::fs::create_dir_all(&advisor).unwrap();
    let mut settings = community_settings_on();
    settings.save_unstamped_to(&config).unwrap();
    let mut watcher = community_page(&settings);
    watcher.downloads.inject(dir.clone(), |_| panic!("the saved switch should block fetches"));
    watcher.downloads.watch_profile(scratch.path().to_path_buf());
    watcher.refresh_community_profile();

    let mut publisher = community_page(&settings);
    publisher.downloads.inject(dir, sample_community_response);
    publisher.act(&Hit::FetchCommunity);
    finish_community_download(&mut publisher);
    watcher.community_defs = Some(Vec::new());
    watcher.flow.remake_advisor = false;
    std::fs::write(advisor.join("memory.toml"), "community_packs_off = ['winapp2']\n").unwrap();
    settings.set_bool(downloads::SETTING, false);
    settings.save_unstamped_to(&config).unwrap();
    watcher.act(&Hit::FetchCommunity);
    assert_eq!(watcher.note.as_deref(), Some(downloads::OFF));
    assert_eq!(watcher.memory.community_packs_off, [Pack::Winapp2]);
    assert!(watcher.community_defs.is_none() && watcher.flow.remake_advisor);
    assert_eq!(watcher.downloads.status.as_ref().unwrap().sources[0].imported, 1);
}

#[test]
fn community_catalogue_arrives_from_a_worker() {
    let scratch = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-community-catalogue").unwrap();
    let mut pg = community_page(&community_settings_on());
    pg.downloads.inject(scratch.path().to_path_buf(), sample_community_response);
    pg.act(&Hit::FetchCommunity);
    finish_community_download(&mut pg);
    pg.community_catalogue();
    assert!(pg.community_loading.is_some() && pg.community_defs.is_none());
    let limit = Instant::now() + Duration::from_secs(5);
    while pg.community_defs.is_none() {
        assert!(Instant::now() < limit, "the catalogue worker did not finish");
        pg.community_catalogue();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(pg.community_defs.as_ref().unwrap()[0].id, "winapp2.a-cache");
}

#[test]
fn cleaners_read_jobs_reuse_the_covering_unfiltered_inventory() {
    let mut pg = CleanersPage::new();
    pg.roots = Some((vec![PathBuf::from(r"C:\Tools\Cache")], Vec::new()));
    let mut scan = (*crate::clean_flow::tests::tree()).clone();
    scan.root_path = PathBuf::from(r"C:\Tools");
    let scan = Arc::new(scan);
    let began = SystemTime::UNIX_EPOCH;
    let (sent, jobs) = channel();
    pg.inline = true;
    pg.reader = Some(Arc::new(move |job| {
        sent.send((job.roots, job.covered_scan)).unwrap();
        Answer { memory: None, procs: None, own: Err(OwnFailed::Unreadable) }
    }));
    pg.select_read_source(Some(&scan), Some(began), false, false, &[]);
    pg.start_read();
    let (roots, covered) = jobs.try_recv().unwrap();
    assert!(roots.is_empty());
    let (tree, stamp, _) = covered.unwrap();
    assert!(Arc::ptr_eq(&tree, &scan));
    assert_eq!(stamp, began);
    pg.select_read_source(Some(&scan), Some(began), true, false, &[]);
    let (roots, covered) = jobs.try_recv().unwrap();
    assert_eq!(roots, [PathBuf::from(r"C:\Tools\Cache")]);
    assert!(covered.is_none());
}

#[test]
fn pack_switch_and_definition_toggle_save_and_refresh_cleaner_usage() {
    let mut settings = Settings::default();
    settings.set_bool(downloads::SETTING, true);
    let mut pg = community_page(&settings);
    pg.saves.sink = Some(Arc::new(|mine, base| Ok(Memory::merged(base, mine, base))));
    let pack = Pack::Winapp2;
    pg.act(&Hit::CommunityPack(pack));
    assert_eq!(pg.memory.community_packs_off, [pack]);
    assert!(pg.flow.remake_advisor);
    pg.act(&Hit::CommunityPack(pack));
    assert!(pg.memory.community_packs_off.is_empty());

    let (cleaners, _) = community::convert_winapp2("[A Cache]\nFileKey1=%LocalAppData%\\A\\Cache|*.*|RECURSE");
    let mut pack = sprawl_advisor::RulePack::empty("Example pack");
    pack.cleaners = cleaners;
    let defs = sprawl_advisor::cleaners::catalogue(&[pack.clone()]);
    let def = &defs[0];
    pg.community_defs = Some(defs.clone());
    pg.act(&Hit::CommunityDefinition(def.id.clone()));
    assert_eq!(pg.community_definition.as_deref(), Some(def.id.as_str()));
    pg.act(&Hit::CommunityUse(def.id.clone()));
    assert!(pg.community_uses(def));
    assert_eq!(pg.community_rail_status(), ("1".into(), "listed"), "definitions can be listed without any scan matches");
    assert_eq!(community::for_analysis(&[pack.clone()], &pg.memory.community_on)[0].cleaners.len(), 1);
    pack.cleaners[0].name.push('!');
    assert!(community::for_analysis(&[pack], &pg.memory.community_on)[0].cleaners.is_empty());
    assert_eq!(pg.community_defs.as_ref(), Some(&defs), "saving a choice keeps the checked definitions");
    assert_eq!(pg.community_definition.as_deref(), Some(def.id.as_str()));
    pg.act(&Hit::CommunityUse(def.id.clone()));
    assert!(!pg.community_uses(def));
}

#[test]
fn the_cleaners_ask_the_ai_tab_shows_a_pane_with_no_details_and_picking_a_part_brings_them_back() {
    let mut pg = page();
    pg.act(&Hit::App("app.firefox".into()));
    pg.act(&Hit::Part("web.firefox-cache".into()));
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    assert!(hit_rect(&geo, &Hit::PaneAsk).is_some() && hit_rect(&geo, &Hit::PaneDetails).is_some());
    pg.act(&Hit::PaneAsk);
    assert!(pg.ask);
    let (_, geo) = drawn(&mut pg, 1360.0, 860.0, true);
    assert!(hit_rect(&geo, &Hit::Files).is_none() && hit_rect(&geo, &Hit::Explorer).is_none(), "the AI pane holds no part's buttons");
    pg.act(&Hit::Part("web.firefox-cache".into()));
    assert!(!pg.ask);
}

// ---- the Keep list: saved at once -------------------------------------------------------------

fn keep_folder(tag: &str) -> (PathBuf, crate::TestCleanup) {
    let mut d = std::env::temp_dir().join(format!("sprawl-cl-keep-{tag}-{}", std::process::id()));
    let cleanup = crate::TestCleanup::isolate(&mut d);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("Photos")).unwrap();
    (d, cleanup)
}

/// Settings' Add saves the Keep on this thread before it answers; a save already going is
/// waited for first, and the Keep is in what is written last.
#[test]
fn a_keep_waits_for_a_save_going_and_is_written_before_add_answers() {
    let (d, _cleanup) = keep_folder("wait");
    let (release, blocked) = channel::<()>();
    let blocked = Mutex::new(blocked);
    let saved: Saved = Arc::default();
    let s = saved.clone();
    let mut pg = saving_page(Arc::new(move |mine: &Memory, base: &Memory| {
        // the first save waits until the test lets it go
        if s.lock().unwrap().is_empty() {
            let _ = blocked.lock().unwrap().recv_timeout(Duration::from_secs(5));
        }
        s.lock().unwrap().push((mine.clone(), base.clone()));
        Ok(mine.clone())
    }));
    pg.inline = false;
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    assert!(pg.saves.going.is_some(), "a save is going");
    let typed = d.join("Photos").display().to_string();
    let worker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        let _ = release.send(());
    });
    let (said, kept) = pg.keep_add(&typed);
    worker.join().unwrap();
    assert!(kept, "{said}");
    let want = key(&sprawl_advisor::memory::keep_path(&d.join("Photos")).unwrap());
    assert_eq!(said, format!("Added {} to the Keep list.", sprawl_advisor::memory::keep_path(&d.join("Photos")).unwrap().display()));
    let s = saved.lock().unwrap().clone();
    assert_eq!(s.len(), 2, "the save going, then the Keep's");
    assert!(s[1].0.kept_paths().iter().any(|p| key(p) == want), "the Keep is written before Add answers");
    assert!(pg.saves.going.is_none() && !pg.saves.again);
    assert_eq!(pg.memory_base.as_ref().map(|m| m.kept_paths().len()), Some(1), "what was written is the next base");
    let _ = std::fs::remove_dir_all(&d);
}

/// A Keep that can't be written is not made: the memory is as it was, and Add says nothing was
/// added; a path that isn't a local item says how to give one.
#[test]
fn a_keep_that_cant_be_saved_is_not_made() {
    let (d, _cleanup) = keep_folder("fail");
    let (s, _) = sink(true);
    let mut pg = saving_page(s);
    let (said, kept) = pg.keep_add(&d.join("Photos").display().to_string());
    assert!(!kept);
    assert_eq!(said, sprawl_shell::remembered::KEEP_ADD_UNSAVED);
    assert!(pg.memory.kept_paths().is_empty());
    let (said, kept) = pg.keep_add("not a path");
    assert!(!kept && said.starts_with("Use the full path of an existing local file or folder."));
    let _ = std::fs::remove_dir_all(&d);
}

/// A page whose first save waits until `release` lets it go, with a second change queued
/// behind it (`again`); its writer records each memory it was given, and fails a write that
/// holds a Keep when `keeps_fail`.
fn queued_behind_a_blocked_save(keeps_fail: bool) -> (CleanersPage, Saved, std::sync::mpsc::Sender<()>) {
    let (release, blocked) = channel::<()>();
    let blocked = Mutex::new(blocked);
    let saved: Saved = Arc::default();
    let s = saved.clone();
    let mut pg = saving_page(Arc::new(move |mine: &Memory, base: &Memory| {
        if s.lock().unwrap().is_empty() {
            let _ = blocked.lock().unwrap().recv_timeout(Duration::from_secs(5));
        }
        s.lock().unwrap().push((mine.clone(), base.clone()));
        if keeps_fail && !mine.kept_paths().is_empty() { Err("the disk is full".into()) } else { Ok(mine.clone()) }
    }));
    pg.inline = false;
    pg.act(&Hit::PartTick("app.discord/cache".into()));
    pg.act(&Hit::PartTick("app.firefox/startup".into()));
    assert!(pg.saves.going.is_some() && pg.saves.again, "a save going, a change queued behind it");
    (pg, saved, release)
}

/// A Keep whose own save fails after the save going was waited for puts the memory back, and
/// the change queued behind that save is still written (nothing else would write it now).
#[test]
fn a_keep_that_fails_after_the_wait_still_writes_the_change_queued() {
    let (d, _cleanup) = keep_folder("queued");
    let (mut pg, saved, release) = queued_behind_a_blocked_save(true);
    let _ = release.send(());
    let (_, kept) = pg.keep_add(&d.join("Photos").display().to_string());
    assert!(!kept && pg.memory.kept_paths().is_empty(), "the Keep isn't made");
    assert_eq!(pg.memory.cleaner_ticks.len(), 2, "both ticks are still in the memory");
    let _ = pg.flush_saves(Duration::from_secs(5));
    let s = saved.lock().unwrap().clone();
    assert_eq!(s.len(), 3, "the save going, the Keep's (failed), then the change queued");
    assert_eq!(s[2].0.cleaner_ticks.len(), 2, "the queued change is written");
    assert!(s[2].0.kept_paths().is_empty(), "without the Keep");
    assert!(pg.saves.going.is_none() && !pg.saves.again);
    let _ = std::fs::remove_dir_all(&d);
}

/// A save going that doesn't end in time refuses the Keep: the memory is put back, the change
/// queued behind it stays queued, and the save going takes it when it ends.
#[test]
fn a_keep_that_waits_too_long_is_not_made_and_the_change_queued_stays_queued() {
    let (d, _cleanup) = keep_folder("timeout");
    let (mut pg, saved, release) = queued_behind_a_blocked_save(false);
    pg.keep_wait = Duration::from_millis(50);
    let (said, kept) = pg.keep_add(&d.join("Photos").display().to_string());
    assert!(!kept, "{said}");
    assert_eq!(said, sprawl_shell::remembered::KEEP_ADD_UNSAVED);
    assert!(pg.memory.kept_paths().is_empty() && pg.memory.cleaner_ticks.len() == 2, "the memory as it was");
    assert!(pg.saves.going.is_some() && pg.saves.again, "still going, the change still queued");
    assert!(pg.save_error().is_some_and(|e| e.contains("took longer than")), "{:?}", pg.save_error());
    let _ = release.send(());
    let _ = pg.flush_saves(Duration::from_secs(5));
    let s = saved.lock().unwrap().clone();
    assert_eq!(s.len(), 2, "the save going, then the change queued; never the Keep");
    assert_eq!(s[1].0.cleaner_ticks.len(), 2);
    assert!(s.iter().all(|(m, _)| m.kept_paths().is_empty()));
    let _ = std::fs::remove_dir_all(&d);
}

/// Remove takes the Keep off at once; when the merged save still keeps it (another window kept
/// it meanwhile), it says so and nothing counts as removed.
#[test]
fn remove_takes_the_keep_off_unless_another_window_kept_it() {
    let (d, _cleanup) = keep_folder("remove");
    let (s, _) = sink(false);
    let mut pg = saving_page(s);
    assert!(pg.keep_add(&d.join("Photos").display().to_string()).1);
    let k = pg.memory.kept_paths()[0].clone();
    let (said, gone) = pg.keep_remove(&k);
    assert!(gone && pg.memory.kept_paths().is_empty());
    assert_eq!(said, format!("{} removed from the Keep list.", k.display()));
    // a Keep this window has, which another window keeps too: it comes back in the merge
    let theirs = k.clone();
    let mut pg = saving_page(Arc::new(move |mine: &Memory, _: &Memory| {
        let mut out = mine.clone();
        out.decide(&theirs, "Photos", sprawl_advisor::memory::Verdict::Keep);
        Ok(out)
    }));
    assert!(pg.keep_add(&d.join("Photos").display().to_string()).1);
    assert_eq!(pg.memory.kept_paths(), vec![k.clone()], "this window has the Keep");
    let (said, gone) = pg.keep_remove(&k);
    assert!(!gone && said.starts_with("Another window changed this Keep."));
    assert_eq!(pg.memory.kept_paths(), vec![k.clone()], "the list on screen is what was written");
    let _ = std::fs::remove_dir_all(&d);
}

/// A memory not read yet is read when the Keep list needs it (a run that reads the user's);
/// one that can't be read keeps nothing.
#[test]
fn the_keep_list_reads_the_memory_when_no_read_has() {
    let mut pg = CleanersPage::with_policy(Policy { persist: true, profile: true }).wired(None, None, None).unread();
    pg.load_memory = || {
        let mut m = Memory::fresh();
        m.decide(std::path::Path::new(r"C:\Kept"), "Kept", sprawl_advisor::memory::Verdict::Keep);
        Ok(m)
    };
    assert!(pg.memory_ready());
    assert_eq!(pg.memory.kept_paths(), vec![PathBuf::from(r"C:\Kept")]);
    let mut pg = CleanersPage::with_policy(Policy { persist: true, profile: true }).wired(None, None, None).unread();
    pg.load_memory = || Err("unreadable".into());
    assert!(!pg.memory_ready());
    assert_eq!(pg.keep_add(r"C:\Kept"), (sprawl_shell::remembered::KEEP_ADD_UNSAVED.to_string(), false));
}

/// What refilled quickly since it was cleaned is learned when the Cleaners tab's own read
/// arrives, and saved.
#[test]
fn a_quick_refill_is_learned_from_the_cleaners_read() {
    let (s, saved) = sink(false);
    let mut pg = saving_page(s);
    let cleaned = sprawl_advisor::learning::Cleaned { path: PathBuf::from(r"C:\x"), rule: "dev.npm-cache".into(), when: 1, freed: 8 << 20, remaining: 0, refilled: false };
    pg.memory.learning.cleaned.push(cleaned.clone());
    let before = saved.lock().unwrap().len();
    let mut o = own(OWN_GEN + 2);
    o.report.refill_observations = vec![cleaned];
    let (tx, rx) = channel();
    tx.send(Answer { memory: None, procs: None, own: Ok(o) }).unwrap();
    pg.reading = Some(Reading { progress: Progress::new(), rx, memory_rev: pg.memory_rev, rules_gen: pg.memory.rules_gen, own_memory: false });
    pg.poll();
    assert!(pg.memory.learning.cleaned[0].refilled);
    assert!(saved.lock().unwrap().len() > before);
}
