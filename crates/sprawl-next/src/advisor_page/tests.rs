//! The Advisor page's tests: the ticks, the review sheet and its red button through the page (the
//! gates the page hands the flow: a scan or another file operation running, the report the
//! review was for), Application caches, the close asked about while a clean-up runs, Remembered's
//! Uncompress up to its question, and a real clean-up through the page, only ever on a fixture
//! profile in a child process of its own (as `clean_flow`'s).

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::time::Duration;

use sprawl_advisor::clean::Action;
use sprawl_advisor::memory::Compressed;
use sprawl_advisor::Source;
use sprawl_shell::cleanup_logic::Running;

use super::*;
use crate::clean_flow::tests::{finding, report, tree, with_fixture};

/// A page over `findings` (nowhere on this PC: a press that got through every gate would find
/// them gone), as a picture's run has it: nothing is written.
fn page(findings: Vec<Finding>) -> AdvisorPage {
    let mut cl = CleanersPage::new();
    cl.picture = true;
    cl.take_memory(Some(Ok(Memory::fresh())));
    let mut pg = AdvisorPage::new(Rc::new(RefCell::new(cl)));
    pg.picture = true;
    let t = tree();
    pg.whole = Some(t.clone());
    pg.analysed = Some(t);
    pg.began = Some(SystemTime::now());
    pg.report = Some(report(findings, vec![]));
    pg
}

fn cache() -> Finding {
    finding("cache", Risk::Green, Action::Clear { days: 0 })
}

fn said(pg: &AdvisorPage) -> Option<String> {
    pg.cl.borrow().flow.said.clone()
}

/// Ticked and reviewed: the sheet open over the page.
fn reviewed(pg: &mut AdvisorPage) {
    pg.act(&Hit::Tick(0));
    pg.act(&Hit::Review);
    assert!(pg.sheet_open());
}

#[test]
fn a_tick_and_a_groups_tick_are_the_shared_ticks() {
    let mut pg = page(vec![cache(), finding("cache2", Risk::Green, Action::Clear { days: 0 })]);
    let s = pg.sections().into_iter().find(|s| s.group == Group::Safe).unwrap();
    assert_eq!(s.rows, [Row::Finding(0), Row::Finding(1)]);
    assert_eq!(pg.group_state(&s), Some(TickState::Unchecked));
    pg.act(&Hit::Tick(1));
    assert_eq!(pg.group_state(&s), Some(TickState::Mixed));
    // partly ticked: the group's box unticks first
    pg.act(&Hit::GroupTick(Group::Safe));
    assert_eq!(pg.group_state(&s), Some(TickState::Unchecked));
    pg.act(&Hit::GroupTick(Group::Safe));
    assert_eq!(pg.group_state(&s), Some(TickState::Checked));
    assert_eq!(pg.cl.borrow().cleanup.ticked().len(), 2, "the Cleaners tab's ticks are these");
}

#[test]
fn review_opens_the_sheet_only_with_ticks_and_nothing_runs_before_its_button() {
    let mut pg = page(vec![cache()]);
    pg.act(&Hit::Review);
    assert!(!pg.sheet_open(), "nothing ticked: no review");
    reviewed(&mut pg);
    // the sheet's boxes, Check again and Back run nothing
    pg.act(&Hit::Flow(FlowHit::OwnOk));
    pg.act(&Hit::Flow(FlowHit::CheckAgain));
    pg.act(&Hit::Flow(FlowHit::Back));
    assert!(!pg.sheet_open());
    let cl = pg.cl.borrow();
    assert!(cl.cleanup.running().is_none() && cl.cleanup.done().is_none());
    assert_eq!(cl.cleanup.ticked().len(), 1, "the ticks stay");
}

#[test]
fn the_red_button_waits_while_a_scan_or_another_file_operation_runs() {
    // the memory unreadable: a press that gets past the busy gate stops at the next one, before
    // anything is planned (so this test never reaches the executor)
    let mut pg = page(vec![cache()]);
    reviewed(&mut pg);
    pg.cl.borrow_mut().memory_error = Some("x".into());
    pg.scanning = true;
    pg.act(&Hit::Flow(FlowHit::Run));
    assert_eq!(said(&pg), None, "a scan running: nothing is said and nothing runs (1.0.16's)");
    pg.scanning = false;
    pg.cl.borrow_mut().flow.file_op = true;
    pg.act(&Hit::Flow(FlowHit::Run));
    assert_eq!(said(&pg), None, "an uncompress running: the same");
    pg.cl.borrow_mut().flow.file_op = false;
    pg.act(&Hit::Flow(FlowHit::Run));
    assert!(said(&pg).is_some_and(|s| s.starts_with("Nothing was cleaned. What the Advisor remembers")), "{:?}", said(&pg));
    assert!(pg.cl.borrow().cleanup.running().is_none());
}

#[test]
fn a_review_of_another_scan_runs_nothing() {
    let mut pg = page(vec![cache()]);
    reviewed(&mut pg);
    // a new scan came on screen while the sheet was open
    pg.whole = Some(tree());
    pg.act(&Hit::Flow(FlowHit::Run));
    assert_eq!(said(&pg).as_deref(), Some("The scan or cleanup actions changed. Review the current items and confirm again."));
    assert!(pg.cl.borrow().cleanup.running().is_none());
}

#[test]
fn the_cleaners_tabs_red_button_never_runs_the_advisors_review() {
    let mut pg = page(vec![cache()]);
    reviewed(&mut pg);
    let mut cl = pg.cl.borrow_mut();
    assert_eq!(cl.flow.origin, Some(clean_flow::Origin::Advisor));
    cl.flow_act(FlowHit::Run);
    assert_eq!(cl.flow.said.as_deref(), Some("The scan or cleanup actions changed. Review the current items and confirm again."));
    assert!(cl.cleanup.running().is_none());
}

#[test]
fn application_caches_open_the_cleaners_tab() {
    let mut pg = page(vec![cache()]);
    pg.act(&Hit::Rail(Entry::Caches));
    assert_eq!(pg.take_tab(), Some(crate::page::CLEANERS_TAB));
    assert_eq!(pg.entry, Entry::All, "the Advisor's own list stays as it was");
}

#[test]
fn a_tip_has_no_tick() {
    let mut tip = finding("tip", Risk::Green, Action::Clear { days: 0 });
    tip.remedy = Remedy::Info;
    let mut pg = page(vec![tip]);
    assert!(!pg.tickable(0));
    pg.act(&Hit::Tick(0));
    assert!(pg.cl.borrow().cleanup.ticked().is_empty());
}

/// A clean-up "running" with nothing in it: its worker ends at once and touches nothing (never
/// polled here, so no record is written either).
fn start_empty_run(pg: &AdvisorPage) {
    let mut cl = pg.cl.borrow_mut();
    let t = tree();
    let spare = sprawl_advisor::clean::Spare::default();
    let plan = cl.cleanup.plan_run(std::iter::empty(), &mut Vec::new(), &t, &sprawl_advisor::safety::Never::default_list(), &spare, true, |_| None, |_| None);
    assert!(plan.items().is_empty());
    cl.cleanup.started(Running::start(plan, Vec::new(), spare));
}

#[test]
fn closing_while_a_clean_up_runs_is_asked_about_first() {
    let mut pg = page(vec![cache()]);
    let asked = RefCell::new(Vec::new());
    // nothing running: the window closes, nothing is asked
    assert!(!pg.hold_close(&mut |t, _, _| {
        asked.borrow_mut().push(t.to_string());
        true
    }));
    assert!(asked.borrow().is_empty());
    start_empty_run(&pg);
    // Cancel: the window stays, the clean-up goes on
    assert!(pg.hold_close(&mut |t, _, b| {
        asked.borrow_mut().push(format!("{t} / {b}"));
        false
    }));
    assert!(!pg.cl.borrow().flow.stop_pressed && !pg.close_after);
    // Stop and close: stopped after the item in hand; the window waits for it
    assert!(pg.hold_close(&mut |t, _, b| {
        asked.borrow_mut().push(format!("{t} / {b}"));
        true
    }));
    assert!(pg.cl.borrow().flow.stop_pressed && pg.close_after);
    assert_eq!(pg.cl.borrow().flow.said.as_deref(), Some("Stopping the clean-up after this item, then closing..."));
    // asked again meanwhile: Close anyway closes at once, Cancel waits on
    assert!(pg.hold_close(&mut |t, _, b| {
        asked.borrow_mut().push(format!("{t} / {b}"));
        false
    }));
    assert!(!pg.hold_close(&mut |t, _, b| {
        asked.borrow_mut().push(format!("{t} / {b}"));
        true
    }));
    assert_eq!(
        *asked.borrow(),
        ["Close Sprawl? / Stop and close", "Close Sprawl? / Stop and close", "Close Sprawl now? / Close anyway", "Close Sprawl now? / Close anyway"]
    );
}

thread_local! {
    static QUESTIONS: Cell<usize> = const { Cell::new(0) };
}

fn cancel(_: &str, _: &str, _: &str) -> bool {
    QUESTIONS.with(|q| q.set(q.get() + 1));
    false
}

/// A folder of the session's fixtures (never under Documents), and the record of its compress.
fn compressed_folder(name: &str) -> (std::path::PathBuf, Compressed) {
    let dir = crate::clean_flow::tests::fixture_base().join(format!("sprawl-uncompress-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let c = Compressed { path: dir.display().to_string(), alg: "xpress8k".into(), when: 0, saved: 1 << 20, size: 2 << 20, partial: false };
    (dir, c)
}

#[test]
fn uncompress_asks_first_and_cancel_runs_nothing() {
    let (dir, c) = compressed_folder("cancel");
    let mut pg = page(vec![]);
    pg.question = cancel;
    pg.cl.borrow_mut().memory.compressed.push(c.clone());
    QUESTIONS.with(|q| q.set(0));
    pg.act(&Hit::Uncompress(0));
    assert_eq!(QUESTIONS.with(Cell::get), 1, "the question is asked");
    assert!(pg.uncompress.is_none() && !pg.cl.borrow().flow.file_op, "Cancel: nothing runs");
    assert_eq!(pg.cl.borrow().memory.compressed, [c]);
    // Forget is only for a folder that is gone
    pg.act(&Hit::Forget(0));
    assert_eq!(pg.cl.borrow().memory.compressed.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn uncompress_is_not_asked_while_a_clean_up_runs() {
    let (dir, c) = compressed_folder("busy");
    let mut pg = page(vec![]);
    pg.question = cancel;
    pg.cl.borrow_mut().memory.compressed.push(c);
    start_empty_run(&pg);
    QUESTIONS.with(|q| q.set(0));
    pg.act(&Hit::Uncompress(0));
    assert_eq!(QUESTIONS.with(Cell::get), 0);
    assert!(pg.uncompress.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn uncompress_runs_only_the_record_that_was_asked_about() {
    let (dir, c) = compressed_folder("changed");
    let mut pg = page(vec![]);
    let reviewed = sprawl_advisor::remedies::review_uncompress(&dir).unwrap();
    // the record is no longer the one on the list (another window changed it meanwhile)
    pg.uncompress_start(c, reviewed);
    assert!(pg.uncompress.is_none() && !pg.cl.borrow().flow.file_op);
    assert_eq!(pg.note.as_deref(), Some("The compression record changed or is not recognised; nothing was run."));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- a real clean-up through the page, on a fixture profile only --------------------------

/// The fixture read as a scan, and the Advisor page over it with its report made, the temporary
/// files and the crash dumps ticked and reviewed (a child's own process only).
fn child_page() -> (AdvisorPage, Arc<Tree>, SystemTime) {
    let fx = PathBuf::from(std::env::var_os("SPRAWL_FLOW_CHILD").expect("only as the parent's child"));
    let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
    assert!(home.starts_with(&fx) && PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).starts_with(&fx));
    // an old installer in Downloads: a finding of the Advisor's own (the fixture's temporary
    // files and crash dumps are the Windows cleaner's, ticked on the Cleaners tab)
    crate::clean_flow::tests::write(&home.join(r"Downloads\old-setup.exe"), 60 << 20, 120);
    let began = SystemTime::now();
    let tree = Arc::new(sprawl_core::scan_auto(&fx, &Progress::new()).unwrap());
    let mut cl = CleanersPage::new();
    cl.picture = true;
    // deleted for good: a fixture's file never goes to the real Recycle Bin
    cl.recycle_on = false;
    cl.take_memory(Some(Ok(Memory::load_app().unwrap())));
    let mut pg = AdvisorPage::new(Rc::new(RefCell::new(cl)));
    pg.picture = true;
    pg.scan(Some(&tree), Some(began), false);
    pg.poll_analysis();
    let want = |pg: &AdvisorPage, rule: &str| pg.report.as_ref().unwrap().findings.iter().position(|f| matches!(&f.source, Source::Rule(id) if id == rule)).unwrap_or_else(|| panic!("no {rule}"));
    // the cleaners' parts are not ticked here: Application caches are the Cleaners tab's
    for rule in ["win.user-temp", "win.crash-dumps"] {
        let i = want(&pg, rule);
        assert!(!pg.tickable(i), "{rule} is ticked on the Cleaners tab only");
        pg.act(&Hit::Tick(i));
    }
    assert!(pg.cl.borrow().cleanup.ticked().is_empty());
    let i = want(&pg, "user.old-installers");
    assert_eq!(AdvisorPage::place(pg.report.as_ref().unwrap(), i, &AdvisorPage::cache_findings(pg.report.as_ref().unwrap())), Some(Group::Own), "the user's own files");
    assert!(pg.tickable(i));
    pg.act(&Hit::Tick(i));
    pg.act(&Hit::Review);
    assert!(pg.sheet_open());
    // the counts of the "up to" items come in
    for _ in 0..200 {
        if !pg.cl.borrow().cleanup.is_measuring() {
            break;
        }
        pg.cl.borrow_mut().poll_flow();
        std::thread::sleep(Duration::from_millis(20));
    }
    (pg, tree, began)
}

/// The page's clean-up until it ends: what it changed in the scan.
fn until_ended(pg: &mut AdvisorPage) -> (Vec<(PathBuf, Option<Tree>)>, bool) {
    let mut rescans = Vec::new();
    for _ in 0..1500 {
        let b = pg.background_poll();
        rescans.extend(b.rescans);
        if b.close || (pg.cl.borrow().cleanup.running().is_none() && !pg.close_after) {
            return (rescans, b.close);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the clean-up didn't end");
}

#[test]
fn a_clean_up_through_the_advisors_sheet_on_a_fixture() {
    with_fixture("advisor_page::tests::child_cleans_through_the_sheet", |home, said| {
        let local = home.join(r"AppData\Local");
        assert!(said.contains("child done"), "{said}");
        assert!(!home.join(r"Downloads\old-setup.exe").exists(), "what was reviewed went");
        // nothing else: not what was not ticked, not the user's documents
        assert!(local.join(r"CrashDumps\app.exe.4242.dmp").exists() && local.join(r"Temp\old-a.tmp").exists());
        assert!(local.join(r"Temp\new.tmp").exists() && home.join(r"Documents\mine.txt").exists());
    });
}

#[test]
fn closing_during_a_clean_up_stops_it_and_closes_after_on_a_fixture() {
    with_fixture("advisor_page::tests::child_closes_after_stop", |home, said| {
        assert!(said.contains("child closed"), "{said}");
        assert!(home.join(r"Documents\mine.txt").exists());
    });
}

/// The child: review, the red button, the result, and the scan brought up to date.
#[test]
#[ignore = "run by a_clean_up_through_the_advisors_sheet_on_a_fixture, in a process of its own"]
fn child_cleans_through_the_sheet() {
    let (mut pg, tree, began) = child_page();
    // the user's own files: not without "These are my own files and I want them gone"
    pg.act(&Hit::Flow(FlowHit::Run));
    assert!(pg.cl.borrow().cleanup.running().is_none());
    assert_eq!(said(&pg).as_deref(), Some("Tick \"These are my own files and I want them gone\" first, or untick your own files."));
    pg.act(&Hit::Flow(FlowHit::OwnOk));
    let shown = {
        let cl = pg.cl.borrow();
        let a = pg.active().unwrap();
        clean_flow::review(&cl.cleanup, &a, &cl.memory, cl.recycle_on, cl.procs.as_ref().map(|(_, p)| p), SystemTime::now())
    };
    assert!(shown.held.is_empty() && shown.can_run && shown.own && shown.privacy.is_empty());
    assert_eq!(shown.button, "Delete 1 for good");
    pg.act(&Hit::Flow(FlowHit::Run));
    {
        let cl = pg.cl.borrow();
        let running: HashSet<String> = cl.cleanup.running().expect("it runs").items().iter().map(|it| key(&it.path)).collect();
        let reviewed: HashSet<String> = shown.picked.iter().map(|(_, f)| key(&f.path)).collect();
        assert_eq!(running, reviewed, "what runs is exactly what the sheet showed");
    }
    let (rescans, close) = until_ended(&mut pg);
    assert!(!close);
    {
        let cl = pg.cl.borrow();
        let d = cl.cleanup.done().expect("a result");
        assert_eq!((d.freed, d.recycled, d.items), (60 << 20, 0, 1), "{:?}", d.problems);
        assert_eq!(cl.flow.lines.len(), 1);
        assert!(cl.flow.lines.iter().all(|l| l.mark == clean_flow::Mark::Good), "{:?}", cl.flow.lines);
    }
    // the window puts the rescans into the scan; the Advisor looks at the new one
    let mut t = (*tree).clone();
    assert!(sprawl_shell::tree_edit::apply_rescans(&mut t, &rescans));
    let t = Arc::new(t);
    pg.scan(Some(&t), Some(began), false);
    pg.poll_analysis();
    let r = pg.report.as_ref().unwrap();
    assert!(!r.findings.iter().any(|f| matches!(&f.source, Source::Rule(id) if id == "user.old-installers")), "the installer is gone from the findings");
    println!("child done");
}

/// The child: the window closed while the clean-up runs; Stop and close; it closes when stopped.
#[test]
#[ignore = "run by closing_during_a_clean_up_stops_it_and_closes_after_on_a_fixture, in a process of its own"]
fn child_closes_after_stop() {
    let (mut pg, _, _) = child_page();
    pg.act(&Hit::Flow(FlowHit::OwnOk));
    pg.act(&Hit::Flow(FlowHit::Run));
    assert!(pg.cl.borrow().cleanup.running().is_some());
    assert!(pg.hold_close(&mut |_, _, _| true), "the window waits for the item in hand");
    let (_, close) = until_ended(&mut pg);
    assert!(close, "closed once it stopped, its record saved");
    assert!(pg.cl.borrow().cleanup.done().is_some_and(|d| d.stopped && matches!(d.log, Some(Ok(_)))));
    println!("child closed");
}

#[test]
fn a_fixture_is_never_under_documents() {
    let docs = PathBuf::from(std::env::var_os("USERPROFILE").unwrap()).join("Documents");
    assert!(!crate::clean_flow::tests::fixture_base().starts_with(Path::new(&docs)));
}
