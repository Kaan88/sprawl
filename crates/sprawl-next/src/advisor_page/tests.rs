//! The Advisor page's tests: the ticks, the review sheet and its red button through the page (the
//! gates the page hands the flow: a scan or another file operation running, the report the
//! review was for, the run's policy), presses bound to the report and the sheet they were made
//! on, Application caches, the close asked about while a clean-up runs, Remembered's Uncompress
//! up to its question and Forget, and a real clean-up through the page, only ever on a fixture
//! profile in a child process of its own (as `clean_flow`'s).

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::time::Duration;

use mdshared_ui::gfx::Gfx;
use sprawl_advisor::clean::Action;
use sprawl_advisor::memory::Compressed;
use sprawl_advisor::Source;
use sprawl_shell::cleanup_logic::Running;

use super::*;
use sprawl_shell::advisor_logic::{Only, Sort};
use crate::clean_flow::tests::{finding, report, tree, with_fixture};
use crate::cleaners_page::Policy;

#[path = "uninstall_tests.rs"]
mod uninstall_tests;

/// A run's policy that may write (the red button is not refused as a picture's), with nothing
/// wired to write with: the memory is never saved anywhere.
const WRITES: Policy = Policy { persist: true, profile: false };

/// A Cleaners page for a test: `policy`, no reader, no memory writer, no look at the programs.
fn cleaners(policy: Policy) -> CleanersPage {
    let mut cl = CleanersPage::with_policy(policy).wired(None, None, None);
    cl.picture = true;
    cl.take_memory(Some(Ok(Memory::fresh())));
    cl
}

/// Report `r` installed as the page installs one (its rows worked out with it).
fn install(pg: &mut AdvisorPage, r: Report) {
    pg.cached = AdvisorPage::cache_of(&r, &pg.cl.borrow().memory);
    pg.report = Some(r);
}

/// A page over `findings` (nowhere on this PC: a press that got through every gate would find
/// them gone), on screen, with `policy`.
fn page_with(findings: Vec<Finding>, policy: Policy) -> AdvisorPage {
    let mut pg = AdvisorPage::new(Rc::new(RefCell::new(cleaners(policy))));
    pg.picture = true;
    pg.visible = true;
    let t = tree();
    pg.whole = Some(t.clone());
    pg.analysed = Some(t);
    pg.began = Some(SystemTime::now());
    install(&mut pg, report(findings, vec![]));
    pg
}

fn page(findings: Vec<Finding>) -> AdvisorPage {
    page_with(findings, WRITES)
}

fn cache() -> Finding {
    finding("cache", Risk::Green, Action::Clear { days: 0 })
}

fn green(n: &str) -> Finding {
    finding(n, Risk::Green, Action::Clear { days: 0 })
}

fn k(pg: &AdvisorPage, i: usize) -> String {
    key(&pg.report.as_ref().unwrap().findings[i].path)
}

fn said(pg: &AdvisorPage) -> Option<String> {
    pg.cl.borrow().flow.said.clone()
}

fn ticked(pg: &AdvisorPage) -> std::collections::BTreeSet<String> {
    pg.cl.borrow().cleanup.ticked().iter().cloned().collect()
}

/// Ticked and reviewed: the sheet open over the page.
fn reviewed(pg: &mut AdvisorPage) {
    let k0 = k(pg, 0);
    pg.act(&Hit::Tick(k0));
    pg.act(&Hit::Review);
    assert!(pg.sheet_open());
}

/// What the memory gate says: a press that reached it got past every gate before.
fn memory_words() -> Option<String> {
    clean_flow::Refusal::Memory("x".into()).words()
}

/// The page drawn at `w` by `h` as the window lays it out: the pane, and where things are.
fn drawn(pg: &mut AdvisorPage, w: f32, h: f32, dark: bool) -> Rect {
    let mut gfx = Gfx::new();
    let mut bmp = mdshared_text::Bitmap::new(w as u32, h as u32);
    let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
    let (pal, ink) = (crate::look::palette(dark, false), crate::look::ink(dark));
    let view = crate::page::View { w, h, active: true, maximized: false, caret_on: false, bar_active: false };
    let f = Frame { view: &view, pal: &pal, ink: &ink, high_contrast: false, icon_face: false, tree: None, focused: true, whole: None, began: None, volumes: &[], scan_id: 0, scanning: false, filtered: false };
    let mut pane = crate::page::lay(w, h, true, crate::page::MapRoom::None).pane;
    pane.h = h - 10.0 - pane.y;
    crate::advisor_draw::draw(pg, &mut p, pane, &f);
    pane
}

/// [`drawn`] at `scale` (the window's DPI scale), light.
fn drawn_at(pg: &mut AdvisorPage, w: f32, h: f32, scale: f32) {
    let mut gfx = Gfx::new();
    let mut bmp = mdshared_text::Bitmap::new((w * scale) as u32, (h * scale) as u32);
    let mut p = Painter::new(&mut bmp, &mut gfx, scale);
    let (pal, ink) = (crate::look::palette(false, false), crate::look::ink(false));
    let view = crate::page::View { w, h, active: true, maximized: false, caret_on: false, bar_active: false };
    let f = Frame { view: &view, pal: &pal, ink: &ink, high_contrast: false, icon_face: false, tree: None, focused: true, whole: None, began: None, volumes: &[], scan_id: 0, scanning: false, filtered: false };
    let mut pane = crate::page::lay(w, h, true, crate::page::MapRoom::None).pane;
    pane.h = h - 10.0 - pane.y;
    crate::advisor_draw::draw(pg, &mut p, pane, &f);
}

/// The Put back's pointer sequence ends: its time is moved past the double-click time (a test
/// doesn't wait for it).
fn put_back_window_over(pg: &AdvisorPage) {
    let past = Instant::now() - mdshared_ui::platform::double_click_time() - std::time::Duration::from_millis(50);
    pg.cl.borrow_mut().flow.put_back_at = Some(past);
}

/// Which of [`three_parts`] were put back.
fn put_back_parts(pg: &AdvisorPage, ids: &[u64]) -> Vec<bool> {
    let cl = pg.cl.borrow();
    let d = cl.cleanup.done().unwrap();
    ids.iter().map(|id| d.registry.iter().find(|r| clean_flow::reg_id(r) == *id).is_some_and(|r| d.put_back(r))).collect()
}

/// Every Put back button on the page, by its part, with its place.
fn put_back_rects(pg: &AdvisorPage) -> Vec<(u64, Rect)> {
    pg.geo.hits.iter().filter_map(|(r, h)| match h { Hit::Flow(FlowHit::RegBack(id)) => Some((*id, *r)), _ => None }).collect()
}

/// Put back's restore in a test that couldn't read the backup.
fn restored_err(_: &Path, _: Option<&str>, _: &sprawl_advisor::regclean::BackupRecord) -> Result<sprawl_advisor::regclean::Restored, String> {
    RESTORED.with(|r| r.set(r.get() + 1));
    Err("the backup is gone".into())
}

/// The four outcomes of a Put back: wrote all, wrote some and left some, wrote nothing,
/// failed.
pub(crate) fn outcomes() -> [(&'static str, clean_flow::Restore); 4] {
    [("wrote", restored_ok), ("partial", restored_partial), ("nothing", restored_none), ("failed", restored_err)]
}

/// Round 9 #1: nothing moves under a Put back. For each outcome, at scales 1 and 1.5, with no
/// message showing before: every Put back button left keeps its exact rectangle (what Put back
/// says goes under the rows, never above them), and a part done shows no button.
#[test]
fn nothing_moves_under_a_put_back_for_any_outcome() {
    for scale in [1.0, 1.5] {
        for (what, restore) in outcomes() {
            let mut pg = page(vec![]);
            let (done, ids) = three_parts();
            pg.cl.borrow_mut().cleanup.set_done(Some(done));
            pg.cl.borrow_mut().flow.restore_with = Some(restore);
            assert!(pg.cl.borrow().flow.said.is_none());
            drawn_at(&mut pg, 1360.0, 860.0, scale);
            let before = put_back_rects(&pg);
            assert_eq!(before.len(), 3);
            let r = hit_rect(&pg, &Hit::Flow(FlowHit::RegBack(ids[1]))).unwrap();
            press_at(&mut pg, r, 1);
            release_at(&mut pg, r);
            assert!(!pg.cl.borrow().cleanup.done().unwrap().registry_said.is_empty(), "{what}: said");
            drawn_at(&mut pg, 1360.0, 860.0, scale);
            let after = put_back_rects(&pg);
            let kept: Vec<(u64, Rect)> = before.iter().filter(|(id, _)| what != "wrote" || *id != ids[1]).copied().collect();
            assert_eq!(after, kept, "x{scale} {what}: every Put back left is where it was");
            if what == "wrote" {
                assert!(!matches!(pg.hit_at(r.cx(), r.cy()), Some(Hit::Flow(FlowHit::RegBack(_)))), "x{scale}: no Put back under the pointer");
            }
        }
    }
}

/// Round 10 #2: a note showing above the result's rows (why a press did nothing) stays through a
/// Put back, for each outcome: the rows under it don't move up under the pointer.
#[test]
fn a_note_above_the_result_stays_through_a_put_back() {
    let (mut moved, mut gone) = (Vec::new(), Vec::new());
    for (what, restore) in outcomes() {
        let mut pg = page(vec![]);
        let (done, ids) = three_parts();
        pg.cl.borrow_mut().cleanup.set_done(Some(done));
        pg.cl.borrow_mut().flow.restore_with = Some(restore);
        pg.note = Some(WHY_RUNNING.into());
        drawn_at(&mut pg, 1360.0, 860.0, 1.0);
        let before = put_back_rects(&pg);
        assert_eq!(before.len(), 3);
        let r = hit_rect(&pg, &Hit::Flow(FlowHit::RegBack(ids[1]))).unwrap();
        press_at(&mut pg, r, 1);
        release_at(&mut pg, r);
        drawn_at(&mut pg, 1360.0, 860.0, 1.0);
        let kept: Vec<(u64, Rect)> = before.iter().filter(|(id, _)| what != "wrote" || *id != ids[1]).copied().collect();
        if put_back_rects(&pg) != kept {
            moved.push(what);
        }
        if pg.note.is_none() {
            gone.push(what);
        }
    }
    assert!(moved.is_empty(), "the rows moved after {moved:?}");
    assert!(gone.is_empty(), "the note went after {gone:?}");
}

/// Follow-up 1 to PR 24: what the page is told without a press (an Uncompress that finished or
/// failed, a close that waits for one, one that failed while it waited) moves no Put back while
/// a clean-up's result shows, with or without a note above the rows: it is said under them, and
/// the note above stays as it was. Once the result is gone it is the bar's note.
#[test]
fn what_comes_without_a_press_moves_no_put_back() {
    let c = Compressed { path: r"C:\sprawl-test-nowhere\compressed".into(), alg: "xpress8k".into(), when: 0, saved: 1 << 20, size: 2 << 20, partial: false };
    let triggers: [(&str, &str); 4] = [
        ("finished", "Uncompressed: the files are stored as before."),
        ("failed", "Uncompress didn't finish: the drive is full"),
        ("close waits", CLOSING_AFTER_UNCOMPRESS),
        ("failed while the close waits", "Uncompress didn't finish: the drive is full"),
    ];
    let mut moved = Vec::new();
    for above in [None, Some(WHY_RUNNING)] {
        for (what, words) in triggers {
            let mut pg = page(vec![]);
            let (done, _) = three_parts();
            pg.cl.borrow_mut().cleanup.set_done(Some(done));
            let (tx, rx) = channel();
            pg.uncompress = Some(Uncompressing { record: c.clone(), rx, status: String::new() });
            pg.cl.borrow_mut().flow.file_op = true;
            if what == "failed while the close waits" {
                assert!(pg.hold_close(&mut |_, _, button| button == CLOSE_AFTER_UNCOMPRESS.2));
            }
            pg.note = above.map(str::to_string);
            drawn_at(&mut pg, 1360.0, 860.0, 1.0);
            let before = put_back_rects(&pg);
            assert_eq!(before.len(), 3);
            match what {
                "finished" => tx.send((true, String::new())).unwrap(),
                "close waits" => assert!(pg.hold_close(&mut |_, _, button| button == CLOSE_AFTER_UNCOMPRESS.2)),
                _ => tx.send((false, "the drive is full".into())).unwrap(),
            }
            let _ = pg.background_poll();
            drawn_at(&mut pg, 1360.0, 860.0, 1.0);
            if put_back_rects(&pg) != before {
                moved.push((above.is_some(), what));
                continue;
            }
            assert_eq!(pg.note.as_deref(), above, "{what}: the note above the rows stays as it was");
            // said last under the rows (a close that waited, said before it, stays above it)
            let below = pg.note_below.clone().unwrap_or_default();
            assert!(below.rsplit('\n').next().is_some_and(|l| l.starts_with(words)), "{what}: said under the rows: {below:?}");
            // the result dismissed (on the other tab: no press here): the bar's note now
            pg.cl.borrow_mut().cleanup.set_done(None);
            drawn_at(&mut pg, 1360.0, 860.0, 1.0);
            assert!(pg.note.as_deref().is_some_and(|n| n.starts_with(words)) && pg.note_below.is_none(), "{what}: {:?}", pg.note);
        }
    }
    assert!(moved.is_empty(), "a Put back moved after (note above, trigger) {moved:?}");
}

/// Round 2 of PR 34: what was said under a result goes with that result, whichever tab
/// dismisses it. Dismissed on the Cleaners tab and followed by a later result before the Advisor
/// draws again, what was said last is the bar's note, never shown under the later result. While its result
/// shows, something said later is added after it (the box never gets shorter without a press).
#[test]
fn what_was_said_under_a_result_goes_with_it() {
    let mut pg = page(vec![]);
    let (done, _) = three_parts();
    pg.cl.borrow_mut().cleanup.set_done(Some(done));
    drawn_at(&mut pg, 1360.0, 860.0, 1.0);
    pg.say_unpressed("Uncompress didn't finish: the drive is full".into());
    pg.say_unpressed("Uncompressed: the files are stored as before.".into());
    assert_eq!(pg.note_below.as_deref(), Some("Uncompress didn't finish: the drive is full\nUncompressed: the files are stored as before."), "added after, never replaced");
    drawn_at(&mut pg, 1360.0, 860.0, 1.0);
    // the Cleaners tab dismisses it and a later clean-up ends; the Advisor hasn't drawn since
    pg.cl.borrow_mut().cleanup.set_done(None);
    let (later, _) = three_parts();
    pg.cl.borrow_mut().cleanup.set_done(Some(later));
    drawn_at(&mut pg, 1360.0, 860.0, 1.0);
    assert!(pg.note_below.is_none(), "kept under the later result: {:?}", pg.note_below);
    assert_eq!(pg.note.as_deref(), Some("Uncompressed: the files are stored as before."), "what was said last, the bar's note");
    // said under the later result, it is that result's and stays under it
    pg.note = None;
    pg.say_unpressed("Uncompressed: the files are stored as before.".into());
    drawn_at(&mut pg, 1360.0, 860.0, 1.0);
    assert_eq!(pg.note_below.as_deref(), Some("Uncompressed: the files are stored as before."));
}

/// A press on the Advisor that changes what shows above a result's rows (here its note going)
/// moves them under the pointer: the rest of its click sequence is swallowed, so a
/// double-click's second press on a Put back puts nothing back; a single click then acts. A
/// press that changes nothing above the rows sets nothing.
#[test]
fn a_press_that_moves_the_result_swallows_the_rest_of_its_sequence() {
    let mut pg = page(vec![]);
    let (done, ids) = three_parts();
    pg.cl.borrow_mut().cleanup.set_done(Some(done));
    pg.cl.borrow_mut().flow.restore_with = Some(restored_partial);
    pg.note = Some(WHY_RUNNING.into());
    drawn_at(&mut pg, 1360.0, 860.0, 1.0);
    let before = put_back_rects(&pg);
    let rail = pg.geo.hits.iter().find_map(|(r, h)| matches!(h, Hit::Rail(_)).then_some(*r)).unwrap();
    press_at(&mut pg, rail, 1);
    release_at(&mut pg, rail);
    assert!(pg.note.is_none());
    drawn_at(&mut pg, 1360.0, 860.0, 1.0);
    assert_ne!(put_back_rects(&pg), before, "the note going moved the rows");
    let r = hit_rect(&pg, &Hit::Flow(FlowHit::RegBack(ids[1]))).unwrap();
    let n = restored();
    press_at(&mut pg, r, 2);
    release_at(&mut pg, r);
    assert_eq!(restored(), n, "the second press puts nothing back");
    press_at(&mut pg, r, 1);
    release_at(&mut pg, r);
    assert_eq!(restored(), n + 1, "a single click acts");
    // a press that changes nothing above the rows sets nothing
    pg.cl.borrow_mut().flow.put_back_at = None;
    pg.cl.borrow_mut().flow.rows_moved = false;
    press_at(&mut pg, rail, 1);
    release_at(&mut pg, rail);
    assert!(!pg.cl.borrow().flow.rows_moved);
}

/// Round 8 #1, kept as a second guard (round 9 #3): a press on a Put back button within the
/// double-click time of a Put back that acted does nothing, at scales 1 and 1.5. A part that
/// left some values keeps its button under the pointer: the double-click's second press, a
/// press started inside the time (released after it), and a press counted as a second click
/// put nothing back; a fresh press after the time does. (The toolkit's events carry no input
/// time: the time is when the press is handled, and its click count.)
#[test]
fn a_put_back_swallows_the_rest_of_its_pointer_sequence() {
    for scale in [1.0, 1.5] {
        let mut pg = page(vec![]);
        let (done, ids) = three_parts();
        pg.cl.borrow_mut().cleanup.set_done(Some(done));
        pg.cl.borrow_mut().flow.restore_with = Some(restored_partial);
        RESTORED.with(|r| r.set(0));
        drawn_at(&mut pg, 1360.0, 860.0, scale);
        let r = hit_rect(&pg, &Hit::Flow(FlowHit::RegBack(ids[1]))).unwrap();
        press_at(&mut pg, r, 1);
        release_at(&mut pg, r);
        assert_eq!(restored(), 1, "x{scale}");
        drawn_at(&mut pg, 1360.0, 860.0, scale);
        assert_eq!(pg.hit_at(r.cx(), r.cy()), Some(Hit::Flow(FlowHit::RegBack(ids[1]))), "x{scale}: the part that left some keeps its button");
        // the double-click's second press
        press_at(&mut pg, r, 2);
        release_at(&mut pg, r);
        assert_eq!(restored(), 1, "x{scale}: the second press puts nothing back");
        // a press started inside the double-click time, released after it
        press_at(&mut pg, r, 1);
        put_back_window_over(&pg);
        release_at(&mut pg, r);
        assert_eq!(restored(), 1, "x{scale}: decided at the press");
        // a press the toolkit counts as a second click, though the time is over
        press_at(&mut pg, r, 2);
        release_at(&mut pg, r);
        assert_eq!(restored(), 1, "x{scale}: a second click is the same sequence");
        // a fresh press after that time acts
        press_at(&mut pg, r, 1);
        release_at(&mut pg, r);
        assert_eq!(restored(), 2, "x{scale}");
    }
}

fn hit_rect(pg: &AdvisorPage, h: &Hit) -> Option<Rect> {
    pg.geo.hits.iter().rev().find(|(_, x)| x == h).map(|(r, _)| *r)
}

fn press_at(pg: &mut AdvisorPage, r: Rect, clicks: u32) {
    pg.handle(&Event::Press { x: r.cx(), y: r.cy(), button: Button::Left, clicks });
}

fn release_at(pg: &mut AdvisorPage, r: Rect) {
    pg.handle(&Event::Release { x: r.cx(), y: r.cy(), button: Button::Left });
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/// A report made on the worker, as the page takes one in (`poll_analysis`).
fn arrives(pg: &mut AdvisorPage, (memory, report, rules): (Option<Result<Memory, String>>, Option<Report>, u64)) {
    arrives_with_saved(pg, (memory, report, rules, None));
}

fn arrives_with_saved(pg: &mut AdvisorPage, answer: Answer) {
    let (tx, rx) = channel();
    tx.send(answer).unwrap();
    pg.analysing = Some(Analysing { progress: Progress::new(), rx, extras: channel().1, tree: pg.whole.clone().unwrap() });
}

#[test]
fn a_tick_and_a_groups_tick_are_the_shared_ticks() {
    let mut pg = page(vec![cache(), green("cache2")]);
    let state = |pg: &AdvisorPage| pg.group_state(pg.sections().iter().find(|s| s.group == Group::Safe).unwrap());
    assert_eq!(pg.sections().iter().find(|s| s.group == Group::Safe).unwrap().rows, [Row::Finding(0), Row::Finding(1)]);
    let both = vec![k(&pg, 0), k(&pg, 1)];
    assert_eq!(state(&pg), Some(TickState::Unchecked));
    pg.act(&Hit::Tick(k(&pg, 1)));
    assert_eq!(state(&pg), Some(TickState::Mixed));
    // partly ticked: the group's box unticks first
    pg.act(&Hit::GroupTick(Group::Safe, Rc::new(both.clone())));
    assert_eq!(state(&pg), Some(TickState::Unchecked));
    pg.act(&Hit::GroupTick(Group::Safe, Rc::new(both)));
    assert_eq!(state(&pg), Some(TickState::Checked));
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
    let (tree, report) = (pg.analysed.clone().unwrap(), crate::clean_flow::tests::report(vec![cache()], vec![]));
    let mut cl = pg.cl.borrow_mut();
    assert_eq!(cl.flow.origin, Some(clean_flow::Origin::Advisor));
    // the Cleaners page has a read of the very same tree and findings: without its guard, its
    // red button would get past the context gate to the next one
    cl.memory_error = Some("x".into());
    cl.own = Some(crate::cleaners_page::tests::own_with(tree, report));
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

/// The direct "Delete..." of a finding whose remedy doesn't run: a click on its button hands
/// the window the finding's row and path (`Took::Delete`, which the window gives to
/// `delete_advisor`); a finding with a runnable remedy has no such button, and the press
/// asks nothing.
#[test]
fn the_direct_delete_button_hands_the_window_its_finding() {
    // a finding with nothing to run (no command, no action)
    let mut f = cache();
    (f.command, f.action) = (None, None);
    let mut pg = page(vec![f]);
    pg.report.as_mut().unwrap().nodes[0] = Some(0);
    let path = pg.report.as_ref().unwrap().findings[0].path.clone();
    pg.sel = Some(Pick::Finding(k(&pg, 0)));
    assert_eq!(pg.direct_delete_target(), Some((0, path.clone())), "no command: offered");
    drawn(&mut pg, 1200.0, 800.0, false);
    let r = hit_rect(&pg, &Hit::Delete).expect("the Delete... button is drawn");
    assert_eq!(pg.handed_on(false), Took::Unused, "nothing before the click");
    press_at(&mut pg, r, 1);
    release_at(&mut pg, r);
    assert_eq!(pg.handed_on(true), Took::Delete { node: 0, path });
    assert_eq!(pg.handed_on(false), Took::Unused, "handed on once");
    // a finding whose remedy runs: no button, and a press on where it was asks nothing
    let mut pg = page(vec![cache()]);
    pg.report.as_mut().unwrap().nodes[0] = Some(0);
    pg.sel = Some(Pick::Finding(k(&pg, 0)));
    assert!(pg.direct_delete_target().is_none());
    drawn(&mut pg, 1200.0, 800.0, false);
    assert!(hit_rect(&pg, &Hit::Delete).is_none());
    pg.act(&Hit::Delete);
    assert_eq!(pg.handed_on(true), Took::Used);
}

#[test]
fn a_tip_has_no_tick() {
    let mut tip = finding("tip", Risk::Green, Action::Clear { days: 0 });
    tip.remedy = Remedy::Info;
    let mut pg = page(vec![tip]);
    assert!(!pg.tickable(0));
    pg.act(&Hit::Tick(k(&pg, 0)));
    assert!(pg.cl.borrow().cleanup.ticked().is_empty());
}

/// A clean-up "running" with nothing in it: its worker ends at once and touches nothing (never
/// polled here, so no record is written either).
fn start_empty_run(pg: &AdvisorPage) {
    let mut cl = pg.cl.borrow_mut();
    let t = tree();
    let spare = sprawl_advisor::clean::Spare::default();
    let sel = cl.cleanup.selection(true);
    let plan = cl.cleanup.plan_run(std::iter::empty(), &mut Vec::new(), &t, &sprawl_advisor::safety::Never::default_list(), &spare, &sel, |_| None, |_| None);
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
    // asked again meanwhile, the run still on its item: Close anyway closes once a link being
    // made has had its moment, Cancel waits on
    WAITED.with(|w| w.set(0));
    pg.closing_wait = waited;
    pg.poll_run = |_| false;
    assert!(pg.hold_close(&mut |t, _, b| {
        asked.borrow_mut().push(format!("{t} / {b}"));
        false
    }));
    assert_eq!(WAITED.with(Cell::get), 0, "Cancel: nothing waited for");
    assert!(!pg.hold_close(&mut |t, _, b| {
        asked.borrow_mut().push(format!("{t} / {b}"));
        true
    }));
    assert_eq!(
        *asked.borrow(),
        ["Close Sprawl? / Stop and close", "Close Sprawl? / Stop and close", "Close Sprawl now? / Close anyway", "Close Sprawl now? / Close anyway"]
    );
    assert_eq!(WAITED.with(Cell::get), 2000, "Close anyway: 1.0.16's bounded wait for a link being made, two seconds");
}

/// For the window's close test: the Advisor and the Cleaners tab over one page whose memory
/// writer is slow (each save takes 300 ms), with an uncompress that ended (its record forgotten,
/// saved) and then a clean-up stopped for a close and recorded (saved again, queued behind the
/// first). What the writer was asked to write is kept.
pub(crate) fn closing_with_saves_in_flight() -> (AdvisorPage, CleanersTab, crate::cleaners_page::tests::Saved) {
    let saved: crate::cleaners_page::tests::Saved = Default::default();
    let writes = saved.clone();
    let sink: crate::cleaners_page::Sink = Arc::new(move |mine: &Memory, base: &Memory| {
        std::thread::sleep(Duration::from_millis(300));
        writes.lock().unwrap().push((mine.clone(), base.clone()));
        Ok(mine.clone())
    });
    // a window's policy, with nothing wired to read: its memory is the one handed to it below
    let mut cl = CleanersPage::with_policy(Policy { persist: true, profile: true }).wired(None, Some(sink), None);
    let c = Compressed { path: r"C:\sprawl-test-nowhere\compressed".into(), alg: "xpress8k".into(), when: 0, saved: 1 << 20, size: 2 << 20, partial: false };
    let mut m = Memory::fresh();
    m.compressed.push(c.clone());
    cl.take_memory(Some(Ok(m)));
    let shared = Rc::new(RefCell::new(cl));
    let mut pg = AdvisorPage::new(shared.clone());
    pg.visible = true;
    // the uncompress ends: its record goes from the memory, saved (on a worker, slowly)
    let (tx, rx) = channel();
    tx.send((true, String::new())).unwrap();
    pg.uncompress = Some(Uncompressing { record: c, rx, status: String::new() });
    shared.borrow_mut().flow.file_op = true;
    assert!(pg.uncompress_poll());
    // Stop and close: the clean-up stops, is recorded and remembered (a save queued)
    start_empty_run(&pg);
    assert!(pg.hold_close(&mut |_, _, _| true));
    let (_, close) = until_ended(&mut pg);
    assert!(close || pg.cl.borrow().flow.said.is_some());
    (pg, CleanersTab(shared), saved)
}

/// The window closed while an uncompress runs: it stays open until the uncompress has ended,
/// then closes with its folder off Remembered and that save waited for. Closed again meanwhile,
/// it is asked first.
#[test]
fn closing_waits_for_a_running_uncompress() {
    let saved: crate::cleaners_page::tests::Saved = Default::default();
    let writes = saved.clone();
    let sink: crate::cleaners_page::Sink = Arc::new(move |mine: &Memory, base: &Memory| {
        writes.lock().unwrap().push((mine.clone(), base.clone()));
        Ok(mine.clone())
    });
    let mut cl = CleanersPage::with_policy(Policy { persist: true, profile: true }).wired(None, Some(sink), None);
    let c = Compressed { path: r"C:\sprawl-test-nowhere\compressed".into(), alg: "xpress8k".into(), when: 0, saved: 1 << 20, size: 2 << 20, partial: false };
    let mut m = Memory::fresh();
    m.compressed.push(c.clone());
    cl.take_memory(Some(Ok(m)));
    let shared = Rc::new(RefCell::new(cl));
    let mut pg = AdvisorPage::new(shared.clone());
    let (tx, rx) = channel();
    pg.uncompress = Some(Uncompressing { record: c, rx, status: String::new() });
    shared.borrow_mut().flow.file_op = true;
    // the first close is asked (round 5 #8); No, the default, keeps the window as it was
    let mut asked: Vec<String> = Vec::new();
    assert!(pg.hold_close(&mut |title, text, _| { asked.push(format!("{title} {text}")); false }), "the window stays while it runs");
    assert!(asked.len() == 1 && asked[0].contains("Close when it has finished?"), "{asked:?}");
    assert_eq!(pg.note, None, "No: nothing changed");
    assert!(!pg.background_poll().close);
    // asked again, yes: the window closes when it has ended
    assert!(pg.hold_close(&mut |_, _, button| button == CLOSE_AFTER_UNCOMPRESS.2));
    assert_eq!(pg.note.as_deref(), Some(CLOSING_AFTER_UNCOMPRESS));
    assert!(!pg.background_poll().close, "not before it has ended");
    // closed again meanwhile: asked "Close anyway"; No keeps waiting
    QUESTIONS.with(|q| q.set(0));
    assert!(pg.hold_close(&mut cancel));
    assert_eq!(QUESTIONS.with(Cell::get), 1);
    // it ends: taken in, its save queued, and the window closes
    tx.send((true, String::new())).unwrap();
    assert!(pg.background_poll().close);
    assert!(shared.borrow().memory.compressed.is_empty(), "its folder is off Remembered");
    assert!(!pg.hold_close(&mut cancel), "nothing to wait for now");
    let mut tab = CleanersTab(shared);
    assert_eq!(Body::flush_memory(&mut tab, Duration::from_secs(5)), Ok(()));
    assert!(saved.lock().unwrap().last().is_some_and(|(mine, _)| mine.compressed.is_empty()), "the close waited for the save without it");
}

/// Round 5 #7: an uncompress the close was waiting for fails: what went wrong is shown and the
/// window stays open with it; the next close closes. One that failed just before a close, not
/// yet seen, holds that close the same way.
#[test]
fn an_uncompress_that_fails_while_the_close_waits_is_shown_first() {
    let c = Compressed { path: r"C:\sprawl-test-nowhere\compressed".into(), alg: "xpress8k".into(), when: 0, saved: 1 << 20, size: 2 << 20, partial: false };
    let shared = Rc::new(RefCell::new(CleanersPage::new()));
    let mut pg = AdvisorPage::new(shared.clone());
    let (tx, rx) = channel();
    pg.uncompress = Some(Uncompressing { record: c.clone(), rx, status: String::new() });
    shared.borrow_mut().flow.file_op = true;
    assert!(pg.hold_close(&mut |_, _, _| true), "waits for it");
    tx.send((false, "the drive is full".into())).unwrap();
    assert!(!pg.background_poll().close, "the window stays open with the failure");
    let note = pg.note.clone().unwrap_or_default();
    assert!(note.starts_with("Uncompress didn't finish: the drive is full") && note.ends_with(STAYED_OPEN_AFTER_UNCOMPRESS), "{note}");
    // round 6 #8: the window says it too, whichever tab is shown (taken once)
    assert_eq!(pg.take_said().as_deref(), Some(note.as_str()));
    assert_eq!(pg.take_said(), None);
    assert!(!pg.background_poll().close, "and doesn't close by itself later");
    assert!(!pg.hold_close(&mut cancel), "the next close closes");
    // failed just before the close, its answer not yet taken in: the close shows it and stays
    let (tx, rx) = channel();
    tx.send((false, "it stopped".into())).unwrap();
    pg.uncompress = Some(Uncompressing { record: c, rx, status: String::new() });
    pg.note = None;
    assert!(pg.hold_close(&mut cancel), "shown first");
    assert!(pg.note.as_deref().is_some_and(|n| n.starts_with("Uncompress didn't finish: it stopped")), "{:?}", pg.note);
    assert!(!pg.hold_close(&mut cancel));
}

/// An uncompress that ended just before the window closes, its answer not yet taken in: the
/// close takes it in (its folder off Remembered, that save queued) and waits for that save.
#[test]
fn closing_takes_in_an_uncompress_that_ended_and_waits_for_its_save() {
    let saved: crate::cleaners_page::tests::Saved = Default::default();
    let writes = saved.clone();
    let sink: crate::cleaners_page::Sink = Arc::new(move |mine: &Memory, base: &Memory| {
        std::thread::sleep(Duration::from_millis(200));
        writes.lock().unwrap().push((mine.clone(), base.clone()));
        Ok(mine.clone())
    });
    let mut cl = CleanersPage::with_policy(Policy { persist: true, profile: true }).wired(None, Some(sink), None);
    let c = Compressed { path: r"C:\sprawl-test-nowhere\compressed".into(), alg: "xpress8k".into(), when: 0, saved: 1 << 20, size: 2 << 20, partial: false };
    let mut m = Memory::fresh();
    m.compressed.push(c.clone());
    cl.take_memory(Some(Ok(m)));
    let shared = Rc::new(RefCell::new(cl));
    let mut pg = AdvisorPage::new(shared.clone());
    let (tx, rx) = channel();
    tx.send((true, String::new())).unwrap();
    pg.uncompress = Some(Uncompressing { record: c, rx, status: String::new() });
    shared.borrow_mut().flow.file_op = true;
    // the window closes before any paint or wake took the answer in
    assert!(!pg.hold_close(&mut cancel), "nothing to ask: the window closes");
    assert!(pg.uncompress.is_none() && !shared.borrow().flow.file_op, "the uncompress was taken in");
    assert!(shared.borrow().memory.compressed.is_empty(), "its folder is off Remembered");
    let mut tab = CleanersTab(shared);
    assert_eq!(Body::flush_memory(&mut tab, Duration::from_secs(5)), Ok(()));
    let w = saved.lock().unwrap();
    assert!(w.last().is_some_and(|(mine, _)| mine.compressed.is_empty()), "the close waited for the save without it");
}

#[test]
fn close_anyway_records_a_run_that_ended_while_it_was_asked() {
    let mut pg = page(vec![cache()]);
    start_empty_run(&pg);
    assert!(pg.hold_close(&mut |_, _, _| true), "Stop and close");
    // the run ends while "Close Sprawl now?" is up (its worker, empty, ends at once)
    std::thread::sleep(Duration::from_millis(100));
    WAITED.with(|w| w.set(0));
    pg.closing_wait = waited;
    let stays = pg.hold_close(&mut |_, _, _| true);
    assert_eq!(WAITED.with(Cell::get), 0, "no blind wait: the run had ended");
    let cl = pg.cl.borrow();
    assert!(cl.cleanup.running().is_none(), "the run was taken in");
    let d = cl.cleanup.done().expect("and recorded, as after Stop and close");
    // the window closes as Stop and close does: only with the record saved
    assert_eq!(stays, !matches!(d.log, Some(Ok(_))), "{:?} {:?}", d.log, cl.flow.said);
    assert!(!pg.close_after);
}

thread_local! {
    static WAITED: Cell<u128> = const { Cell::new(0) };
}

fn waited(d: Duration) {
    WAITED.with(|w| w.set(w.get() + d.as_millis()));
}

thread_local! {
    static QUESTIONS: Cell<usize> = const { Cell::new(0) };
}

fn cancel(_: &str, _: &str, _: &str) -> bool {
    QUESTIONS.with(|q| q.set(q.get() + 1));
    false
}

thread_local! {
    static ASKED_OF: Cell<Option<isize>> = const { Cell::new(None) };
}

/// The page's question in a test: counted, the window it was modal to noted, answered No.
fn cancel_q(owner: Option<isize>, _: &str, _: &str, _: &str) -> bool {
    ASKED_OF.with(|a| a.set(owner));
    cancel("", "", "")
}

/// A folder of the session's fixtures (never under Documents), made fresh (one already there is
/// never used, nor taken away), and the record of its compress.
fn compressed_folder(name: &str) -> (std::path::PathBuf, Compressed, crate::TestCleanup) {
    let stamp = SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let base = crate::clean_flow::tests::fixture_base();
    std::fs::create_dir_all(&base).unwrap();
    let dir = base.join(format!("sprawl-uncompress-{}-{name}-{stamp}", std::process::id()));
    std::fs::create_dir(&dir).expect("a new folder");
    let cleanup = crate::TestCleanup::Dir(dir.clone());
    let c = Compressed { path: dir.display().to_string(), alg: "xpress8k".into(), when: 0, saved: 1 << 20, size: 2 << 20, partial: false };
    (dir, c, cleanup)
}

#[test]
fn uncompress_asks_first_and_cancel_runs_nothing() {
    let (dir, c, _cleanup) = compressed_folder("cancel");
    let mut pg = page(vec![]);
    pg.question = cancel_q;
    // the window the host handed in on its last event
    pg.owner = Some(0x5150);
    pg.cl.borrow_mut().memory.compressed.push(c.clone());
    QUESTIONS.with(|q| q.set(0));
    pg.act(&Hit::Uncompress(c.path.clone()));
    assert_eq!(QUESTIONS.with(Cell::get), 1, "the question is asked");
    assert_eq!(ASKED_OF.with(Cell::get), Some(0x5150), "modal to the window, not whichever is active");
    assert!(pg.uncompress.is_none() && !pg.cl.borrow().flow.file_op, "Cancel: nothing runs");
    assert_eq!(pg.cl.borrow().memory.compressed, std::slice::from_ref(&c));
    // Forget is only for a folder that is gone
    pg.act(&Hit::Forget(c.path.clone()));
    assert_eq!(pg.cl.borrow().memory.compressed.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn uncompress_is_not_asked_while_a_clean_up_runs() {
    let (dir, c, _cleanup) = compressed_folder("busy");
    let mut pg = page(vec![]);
    pg.question = cancel_q;
    pg.cl.borrow_mut().memory.compressed.push(c.clone());
    start_empty_run(&pg);
    QUESTIONS.with(|q| q.set(0));
    pg.act(&Hit::Uncompress(c.path.clone()));
    assert_eq!(QUESTIONS.with(Cell::get), 0);
    assert!(pg.uncompress.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn uncompress_runs_only_the_record_that_was_asked_about() {
    let (dir, c, _cleanup) = compressed_folder("changed");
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
    // every root checked inside the fixture before the first write
    let fx = crate::clean_flow::tests::child_fixture();
    let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
    // an old installer in Downloads: a finding of the Advisor's own (the fixture's temporary
    // files and crash dumps are the Windows cleaner's, ticked on the Cleaners tab)
    crate::clean_flow::tests::write(&home.join(r"Downloads\old-setup.exe"), 60 << 20, 120);
    let began = SystemTime::now();
    let tree = Arc::new(sprawl_core::scan_auto(&fx, &Progress::new()).unwrap());
    // a window's policy: in this child every folder of the user's is the fixture's
    let mut cl = CleanersPage::with_policy(Policy::LIVE);
    cl.picture = true;
    // deleted for good: a fixture's file never goes to the real Recycle Bin
    cl.recycle_on = false;
    cl.take_memory(Some(Ok(Memory::load_app().unwrap())));
    let mut pg = AdvisorPage::new(Rc::new(RefCell::new(cl)));
    pg.picture = true;
    pg.visible = true;
    pg.volumes = sprawl_shell::drives::volume_stamp(&fx).into_iter().collect();
    pg.scan(Some(&tree), Some(began), false, false);
    pg.poll_analysis();
    let want = |pg: &AdvisorPage, rule: &str| pg.report.as_ref().unwrap().findings.iter().position(|f| matches!(&f.source, Source::Rule(id) if id == rule)).unwrap_or_else(|| panic!("no {rule}"));
    // the cleaners' parts are not ticked here: Application caches are the Cleaners tab's
    for rule in ["win.user-temp", "win.crash-dumps"] {
        let i = want(&pg, rule);
        assert!(!pg.tickable(i), "{rule} is ticked on the Cleaners tab only");
        pg.act(&Hit::Tick(k(&pg, i)));
    }
    assert!(pg.cl.borrow().cleanup.ticked().is_empty());
    let i = want(&pg, "user.old-installers");
    assert_eq!(AdvisorPage::place(pg.report.as_ref().unwrap(), i, &AdvisorPage::cache_findings(pg.report.as_ref().unwrap())), Some(Group::Own), "the user's own files");
    assert!(pg.tickable(i));
    pg.act(&Hit::Tick(k(&pg, i)));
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
        clean_flow::review(&cl.cleanup, &a, &cl.memory, cl.recycle_on, cl.procs.as_ref().map(|(_, p)| p), SystemTime::now(), &cl.flow.privacy_shown)
    };
    assert!(shown.held.is_empty() && shown.can_run && shown.own && shown.privacy.is_empty());
    assert_eq!(shown.button, "Delete 1 for good");
    pg.act(&Hit::Flow(FlowHit::Run));
    {
        let cl = pg.cl.borrow();
        let running: HashSet<String> = cl.cleanup.running().expect("it runs").items().iter().map(|it| key(&it.path)).collect();
        let reviewed: HashSet<String> = shown.picked.iter().map(|(_, f)| key(&f.path)).collect();
        assert_eq!(running, reviewed, "what runs is exactly what the sheet showed");
        // the window is told what the run takes, so the map does not pulse for its deletes
        let own: Vec<String> = cl.own_started.iter().flat_map(|(paths, _)| paths.clone()).collect();
        let items: Vec<String> = cl.cleanup.running().unwrap().items().iter().map(|it| it.path.to_string_lossy().trim_end_matches('\\').to_lowercase()).collect();
        assert!(!own.is_empty() && own == items, "{own:?} against {items:?}");
    }
    let taken = Body::take_own_deletes(&mut pg);
    assert_eq!(taken.len(), 1, "taken once");
    assert!(Body::take_own_deletes(&mut pg).is_empty());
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
    pg.scan(Some(&t), Some(began), false, false);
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
fn the_page_says_it_is_checking_and_that_a_clean_up_runs_and_hands_the_map_its_report() {
    use sprawl_shell::jobs::Running as Jobs;
    let mut pg = page(vec![cache()]);
    let jobs = |pg: &AdvisorPage| {
        let mut r = Jobs::default();
        Body::jobs(pg, &mut r);
        r
    };
    assert_eq!(jobs(&pg), Jobs::default());
    // its report is the map's, for the tree it was made from
    let (tree, r) = Body::map_advice(&pg).expect("the report on show");
    assert!(Arc::ptr_eq(tree, pg.analysed.as_ref().unwrap()) && r.findings.len() == 1);
    // the check of the scan
    pg.start_analysis();
    assert!(jobs(&pg).check, "the report is being made");
    assert!(pg.poll_analysis());
    assert!(!jobs(&pg).check);
    // a clean-up: of the tab whose report it is for
    start_empty_run(&pg);
    assert_eq!(jobs(&pg).cleanup, Some("TabAdvisor"));
    pg.cl.borrow_mut().flow.origin = Some(Origin::Cleaners);
    assert_eq!(jobs(&pg).cleanup, Some("TabCleaners"));
    // the Cleaners tab says the same of the shared page
    let tab = CleanersTab(pg.cl.clone());
    let mut r = Jobs::default();
    Body::jobs(&tab, &mut r);
    assert_eq!(r.cleanup, Some("TabCleaners"));
    // and no report, no map advice
    pg.report = None;
    assert!(Body::map_advice(&pg).is_none());
}

#[test]
fn a_fixture_is_never_under_documents() {
    let docs = PathBuf::from(std::env::var_os("USERPROFILE").unwrap()).join("Documents");
    assert!(!crate::clean_flow::tests::fixture_base().starts_with(Path::new(&docs)));
}

// ---- round 1 of pull request 24: input bound to what the user saw ---------------------------

#[test]
fn a_double_click_on_review_never_confirms_the_review_it_opened() {
    let mut pg = page(vec![cache()]);
    pg.cl.borrow_mut().memory_error = Some("x".into());
    pg.act(&Hit::Tick(k(&pg, 0)));
    drawn(&mut pg, 900.0, 560.0, true);
    let review = hit_rect(&pg, &Hit::Review).expect("Review is pressable");
    press_at(&mut pg, review, 1);
    release_at(&mut pg, review);
    assert!(pg.sheet_open());
    // a press before the sheet was drawn is the sheet's, and does nothing
    press_at(&mut pg, review, 2);
    release_at(&mut pg, review);
    assert_eq!(said(&pg), None);
    drawn(&mut pg, 900.0, 560.0, true);
    let run = hit_rect(&pg, &Hit::Flow(FlowHit::Run)).expect("the green item needs no box: Run is pressable");
    assert!(!overlaps(run, review), "the sheet's red button is never where Review was: {run:?} {review:?}");
    // the double-click's second press, even right on the red button, is swallowed
    press_at(&mut pg, run, 2);
    release_at(&mut pg, run);
    assert_eq!(said(&pg), None, "the opening click sequence confirms nothing");
    assert!(pg.cl.borrow().cleanup.running().is_none() && pg.sheet_open());
    // a press of its own on the red button acts (it reaches the memory gate)
    press_at(&mut pg, run, 1);
    release_at(&mut pg, run);
    assert_eq!(said(&pg), memory_words());
}

#[test]
fn the_red_button_acts_only_on_a_press_made_on_its_own_sheet() {
    let mut pg = page(vec![cache()]);
    pg.cl.borrow_mut().memory_error = Some("x".into());
    reviewed(&mut pg);
    drawn(&mut pg, 1360.0, 860.0, false);
    let run = hit_rect(&pg, &Hit::Flow(FlowHit::Run)).unwrap();
    press_at(&mut pg, run, 1);
    // the review closed and opened again between the press and its release: another sheet
    pg.act(&Hit::Flow(FlowHit::Back));
    pg.act(&Hit::Review);
    release_at(&mut pg, run);
    assert_eq!(said(&pg), None, "a press begun on another sheet runs nothing");
}

#[test]
fn a_report_made_between_a_press_and_its_release_cant_redirect_it() {
    let mut pg = page(vec![green("a"), green("b")]);
    drawn(&mut pg, 1360.0, 860.0, true);
    let (ka, kb) = (k(&pg, 0), k(&pg, 1));
    let tick_a = hit_rect(&pg, &Hit::Tick(ka.clone())).unwrap();
    pg.sel = Some(Pick::Finding(ka.clone()));
    press_at(&mut pg, tick_a, 1);
    // a recheck of the same tree lands, the rows the other way round
    let rules = pg.cl.borrow().memory.rules_gen;
    arrives(&mut pg, (None, Some(report(vec![green("b"), green("a")], vec![])), rules));
    assert!(pg.poll_analysis());
    release_at(&mut pg, tick_a);
    assert!(ticked(&pg).is_empty(), "the press held went with the old rows");
    assert_eq!(pg.sel, None, "the pick goes with the report");
    // a tick names its finding: in the new order it is still "a"
    pg.act(&Hit::Tick(ka.clone()));
    assert_eq!(ticked(&pg), [ka.clone()].into_iter().collect());
    assert_eq!(pg.finding_at(&kb), Some(0));
    // an index out of a shorter report is never reached
    assert!(!pg.tickable(9) && !pg.is_ticked(9) && pg.row_size(9) == (0, false));
}

#[test]
fn a_groups_tick_ticks_only_the_members_it_showed() {
    let mut pg = page(vec![green("a"), green("b"), green("c")]);
    let seen = vec![k(&pg, 0), "c:\\gone".to_string()];
    pg.act(&Hit::GroupTick(Group::Safe, Rc::new(seen)));
    assert_eq!(ticked(&pg), [k(&pg, 0)].into_iter().collect(), "not b or c, which came after it was drawn");
}

#[test]
fn clean_up_just_this_is_bound_to_the_findings_identity() {
    let mut pg = page(vec![green("a"), green("b")]);
    pg.sel = Some(Pick::Finding(k(&pg, 1)));
    pg.act(&Hit::CleanOne);
    assert!(pg.sheet_open());
    assert_eq!(pg.cl.borrow().cleanup.single(), Some(k(&pg, 1).as_str()));
    pg.act(&Hit::Flow(FlowHit::Back));
    // a pick of a finding no longer in the report opens nothing
    pg.sel = Some(Pick::Finding("c:\\gone".into()));
    pg.act(&Hit::CleanOne);
    assert!(!pg.sheet_open());
}

#[test]
fn a_report_made_while_another_tab_shows_waits_until_the_advisor_shows() {
    let mut pg = page(vec![cache()]);
    reviewed(&mut pg);
    // the review's count of the whole delete (PR 27: "up to" until counted) ends first: its end
    // is a redraw of its own
    for _ in 0..500 {
        pg.background_poll();
        if !pg.cl.borrow().cleanup.is_measuring() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    pg.visible = false;
    let rules = pg.cl.borrow().memory.rules_gen;
    arrives(&mut pg, (None, Some(report(vec![green("other")], vec![])), rules));
    assert!(!pg.background_poll().redraw);
    assert_eq!(pg.report.as_ref().unwrap().findings[0].title, "cache", "not installed while away");
    assert!(pg.cl.borrow().cleanup.is_reviewing(), "the ticks under the other tab's review are not rebound");
    pg.visible = true;
    assert!(pg.poll_analysis());
    assert_eq!(pg.report.as_ref().unwrap().findings[0].title, "other");
}

#[test]
fn rules_owed_are_settled_only_by_a_report_made() {
    let mut pg = page(vec![cache()]);
    let rules = {
        let mut cl = pg.cl.borrow_mut();
        cl.memory.rules_gen = cl.memory.rules_seen + 1;
        cl.memory.rules_gen
    };
    // a recheck that failed (or was stopped): what was owed stays owed
    arrives(&mut pg, (None, None, rules));
    pg.poll_analysis();
    assert!(pg.cl.borrow().memory.check_owed(), "a failed check settles nothing");
    arrives(&mut pg, (None, Some(report(vec![cache()], vec![])), rules));
    pg.poll_analysis();
    assert!(!pg.cl.borrow().memory.check_owed());
}

#[test]
fn the_first_reports_rules_are_those_of_the_memory_it_read() {
    let cl = CleanersPage::with_policy(Policy::SEALED).wired(None, None, None).unread();
    let mut pg = AdvisorPage::new(Rc::new(RefCell::new(cl)));
    pg.picture = true;
    pg.visible = true;
    pg.whole = Some(tree());
    pg.began = Some(SystemTime::now());
    // on disk, rules changed since they were last checked (the page's own memory is not read yet)
    pg.load_memory = || {
        let mut m = Memory::fresh();
        m.rules_gen = 4;
        m.rules_seen = 3;
        Ok(m)
    };
    pg.start_analysis();
    assert!(pg.poll_analysis() && pg.report.is_some());
    let cl = pg.cl.borrow();
    assert_eq!(cl.memory.rules_gen, 4, "the memory the worker read is the page's now");
    assert!(!cl.memory.check_owed(), "made with those rules: nothing is owed, no second check");
}

#[test]
fn nothing_changes_the_ticks_while_a_clean_up_runs() {
    let mut pg = page(vec![green("a"), green("b")]);
    pg.act(&Hit::Tick(k(&pg, 0)));
    start_empty_run(&pg);
    let before = ticked(&pg);
    let both = vec![k(&pg, 0), k(&pg, 1)];
    for h in [Hit::Tick(k(&pg, 1)), Hit::GroupTick(Group::Safe, Rc::new(both)), Hit::TickSafe, Hit::Untick, Hit::GoalTick, Hit::Review, Hit::Check] {
        pg.act(&h);
        assert_eq!(ticked(&pg), before, "{h:?}");
        assert_eq!(pg.note.as_deref(), Some(WHY_RUNNING), "{h:?} says why");
    }
    assert!(!pg.analysing() && !pg.sheet_open());
    // drawn: the ticks and Check again say why
    drawn(&mut pg, 1360.0, 860.0, true);
    assert!(hit_rect(&pg, &Hit::Tick(k(&pg, 1))).is_none() && hit_rect(&pg, &Hit::Check).is_none());
    assert!(hit_rect(&pg, &Hit::Why(WHY_RUNNING.into())).is_some());
}

#[test]
fn a_csv_or_a_filtered_view_is_not_advised_on() {
    let mut pg = page(vec![cache()]);
    let csv = Arc::new(Tree { method: sprawl_core::ScanMethod::Csv, ..(*tree()).clone() });
    pg.scan(Some(&csv), Some(SystemTime::now()), false, false);
    assert_eq!(pg.blocked, Some(WHY_CSV));
    assert!(!pg.analysing() && pg.report.is_none() && pg.active().is_none());
    let walk = tree();
    pg.scan(Some(&walk), Some(SystemTime::now()), false, true);
    assert_eq!(pg.blocked, Some(WHY_FILTER));
    assert!(!pg.analysing() && pg.active().is_none());
    // the filter cleared: looked at
    pg.scan(Some(&walk), Some(SystemTime::now()), false, false);
    assert_eq!(pg.blocked, None);
    assert!(pg.analysing() || pg.report.is_some());
}

#[test]
fn a_scan_that_ends_with_no_report_is_looked_at() {
    let mut pg = page(vec![cache()]);
    let t = pg.whole.clone().unwrap();
    // looked at before; the report went (the rescans' tree came while a scan was starting)
    pg.gen = 1;
    pg.report = None;
    pg.scan(Some(&t), Some(SystemTime::now()), true, false);
    assert!(!pg.analysing());
    pg.scan(Some(&t), Some(SystemTime::now()), false, false);
    assert!(pg.analysing() || pg.report.is_some(), "the scan stopped, the same tree on screen: looked at again");
}

#[test]
fn forget_takes_a_record_only_when_its_folder_is_not_found() {
    let mut pg = page(vec![]);
    let odd = Compressed { path: "C:\\bad\0name".into(), alg: "xpress8k".into(), when: 0, saved: 1, size: 2, partial: false };
    let gone = Compressed { path: crate::clean_flow::tests::fixture_base().join("sprawl-never-made-folder").display().to_string(), ..odd.clone() };
    assert!(!folder_gone(&odd.path), "an error other than not found is not gone");
    assert!(folder_gone(&gone.path));
    pg.cl.borrow_mut().memory.compressed = vec![odd.clone(), gone.clone()];
    pg.act(&Hit::Forget(odd.path.clone()));
    assert_eq!(pg.cl.borrow().memory.compressed.len(), 2, "kept");
    pg.act(&Hit::Forget(gone.path.clone()));
    assert_eq!(pg.cl.borrow().memory.compressed, [odd]);
}

#[test]
fn a_timed_or_picture_run_refuses_the_red_button_uncompress_and_forget() {
    // `--seconds` and `--screenshot` settle a sealed policy before any page is made
    let policy = Policy::for_run(false, true);
    assert_eq!(policy, Policy::SEALED);
    let mut pg = page_with(vec![cache()], policy);
    pg.cl.borrow_mut().memory_error = Some("x".into());
    reviewed(&mut pg);
    pg.act(&Hit::Flow(FlowHit::Run));
    assert_eq!(said(&pg), None, "refused before any gate that says something");
    assert!(pg.cl.borrow().cleanup.running().is_none());
    // Uncompress isn't asked, Forget forgets nothing
    let (dir, c, _cleanup) = compressed_folder("sealed");
    let gone = Compressed { path: crate::clean_flow::tests::fixture_base().join("sprawl-never-made-folder").display().to_string(), ..c.clone() };
    pg.question = cancel_q;
    pg.cl.borrow_mut().memory.compressed = vec![c.clone(), gone.clone()];
    QUESTIONS.with(|q| q.set(0));
    pg.act(&Hit::Uncompress(c.path.clone()));
    pg.act(&Hit::Forget(gone.path.clone()));
    assert_eq!(QUESTIONS.with(Cell::get), 0);
    assert_eq!(pg.cl.borrow().memory.compressed.len(), 2);
    let _ = std::fs::remove_dir(&dir);
    // a window's own policy gets to the gate after
    let mut live = page(vec![cache()]);
    live.cl.borrow_mut().memory_error = Some("x".into());
    reviewed(&mut live);
    live.act(&Hit::Flow(FlowHit::Run));
    assert_eq!(said(&live), memory_words());
}

#[test]
fn a_locked_row_says_why_and_the_offsets_are_brought_back_before_a_hit() {
    let mut pg = page(vec![green("a"), green("b")]);
    let mut r = report(vec![green("a"), green("b")], vec![]);
    r.counted[1] = false;
    install(&mut pg, r);
    assert_eq!(pg.lock_reason(1).as_deref(), Some("Inside another item"));
    assert_eq!(pg.lock_reason(0), None);
    pg.list_scroll = 50_000.0;
    drawn(&mut pg, 900.0, 560.0, false);
    assert!(pg.list_scroll <= (pg.geo.list_content - pg.geo.list.h).max(0.0));
    assert!(hit_rect(&pg, &Hit::Why("Inside another item".into())).is_some());
}

#[test]
fn the_sheet_scrolls_as_one_and_nothing_takes_a_press_outside_it() {
    let many: Vec<Finding> = (0..24).map(|i| finding(&format!("mine{i}"), Risk::Orange, Action::Remove)).collect();
    let mut pg = page(many);
    let all: Vec<String> = (0..24).map(|i| k(&pg, i)).collect();
    pg.cl.borrow_mut().cleanup.tick_more(all);
    pg.act(&Hit::Review);
    assert!(pg.sheet_open());
    drawn(&mut pg, 900.0, 560.0, true);
    let view = pg.geo.sheet_list;
    assert!(pg.geo.sheet_content > view.h && pg.geo.sheet_bar.is_some(), "it scrolls");
    assert!(hit_rect(&pg, &Hit::Flow(FlowHit::OwnOk)).is_none(), "the box below the view takes no press");
    // the thumb, dragged to the bottom, brings the box into view, above the buttons
    let (_, thumb) = pg.geo.sheet_bar.unwrap();
    press_at(&mut pg, thumb, 1);
    pg.handle(&Event::PointerMove { x: thumb.cx(), y: view.bottom() + 200.0 });
    pg.handle(&Event::Release { x: thumb.cx(), y: view.bottom() + 200.0, button: Button::Left });
    assert!(pg.cl.borrow().flow.sheet_scroll > 0.0);
    drawn(&mut pg, 900.0, 560.0, true);
    let own = hit_rect(&pg, &Hit::Flow(FlowHit::OwnOk)).expect("in view now");
    let run = hit_rect(&pg, &Hit::Flow(FlowHit::Run));
    assert!(own.y >= view.y && own.bottom() <= view.bottom());
    assert!(run.is_none_or(|r| r.y >= view.bottom()), "the buttons stay under the view");
}

#[test]
fn the_result_scrolls_so_put_back_is_always_reachable_and_says_what_happened() {
    let mut pg = page(vec![]);
    let recs: Vec<sprawl_advisor::regclean::Done> = (0..30).map(|i| sprawl_advisor::regclean::Done { part: format!("registry.p{i}"), title: format!("Part {i}"), removed: 1, backup: PathBuf::from(format!("b{i}.reg")), record: sprawl_advisor::regclean::BackupRecord::Removed(vec![0]) }).collect();
    let last = clean_flow::reg_id(recs.last().unwrap());
    pg.cl.borrow_mut().cleanup.set_done(Some(sprawl_shell::cleanup_logic::Done { registry: recs, ..Default::default() }));
    pg.cl.borrow_mut().flow.said = Some("The clean-up's summary is on the clipboard.".into());
    drawn(&mut pg, 900.0, 560.0, true);
    assert!(pg.geo.side_content > pg.geo.side.h);
    assert!(hit_rect(&pg, &Hit::Flow(FlowHit::RegBack(last))).is_none());
    pg.side_scroll = 1e6;
    drawn(&mut pg, 900.0, 560.0, true);
    let r = hit_rect(&pg, &Hit::Flow(FlowHit::RegBack(last))).expect("scrolled to it");
    assert!(r.bottom() <= pg.geo.side.bottom() + 0.5);
}

thread_local! {
    static RESTORED: Cell<usize> = const { Cell::new(0) };
}

/// Put back's restore in a test: counted, and said to have written one value (the registry is
/// never written by a test).
pub(crate) fn restored_ok(_: &Path, _: Option<&str>, _: &sprawl_advisor::regclean::BackupRecord) -> Result<sprawl_advisor::regclean::Restored, String> {
    RESTORED.with(|r| r.set(r.get() + 1));
    Ok(sprawl_advisor::regclean::Restored { written: 1, ..Default::default() })
}

/// Put back's restore in a test that wrote nothing (everything held or written over since).
pub(crate) fn restored_none(_: &Path, _: Option<&str>, _: &sprawl_advisor::regclean::BackupRecord) -> Result<sprawl_advisor::regclean::Restored, String> {
    RESTORED.with(|r| r.set(r.get() + 1));
    Ok(sprawl_advisor::regclean::Restored { list_held: 3, lists_changed: vec![r"Software\X\RunMRU".into()], ..Default::default() })
}

/// Put back's restore in a test that wrote one value and left one written over since.
pub(crate) fn restored_partial(_: &Path, _: Option<&str>, _: &sprawl_advisor::regclean::BackupRecord) -> Result<sprawl_advisor::regclean::Restored, String> {
    RESTORED.with(|r| r.set(r.get() + 1));
    Ok(sprawl_advisor::regclean::Restored { written: 1, conflicts: vec![r"TypedPaths\url2".into()], ..Default::default() })
}

/// Round 8 (Fable): a Put back that wrote some values and left others is not done: the part
/// keeps its button, says what stayed, and was read again (something was written).
#[test]
fn a_put_back_that_left_some_values_keeps_its_button() {
    let mut pg = page(vec![]);
    let (done, ids) = three_parts();
    pg.cl.borrow_mut().cleanup.set_done(Some(done));
    pg.cl.borrow_mut().flow.restore_with = Some(restored_partial);
    RESTORED.with(|r| r.set(0));
    pg.act(&Hit::Flow(FlowHit::RegBack(ids[0])));
    assert_eq!((restored(), put_back_parts(&pg, &ids)), (1, vec![false, false, false]), "not done");
    let cl = pg.cl.borrow();
    assert!(cl.flow.remake_advisor && cl.flow.remake_cleaners);
    let said = cl.cleanup.done().unwrap().registry_said.last().cloned();
    assert!(said.as_deref().is_some_and(|s| s.contains("left as it is") && s.contains("its Put back is still offered")), "{said:?}");
    drop(cl);
    drawn(&mut pg, 1360.0, 860.0, true);
    assert!(hit_rect(&pg, &Hit::Flow(FlowHit::RegBack(ids[0]))).is_some(), "its button stays");
}

pub(crate) fn restored() -> usize {
    RESTORED.with(Cell::get)
}

/// Three registry parts on a result, each with its Put back (restored by [`restored_ok`]).
pub(crate) fn three_parts() -> (sprawl_shell::cleanup_logic::Done, Vec<u64>) {
    let recs: Vec<sprawl_advisor::regclean::Done> = (0..3).map(|i| sprawl_advisor::regclean::Done { part: format!("registry.p{i}"), title: format!("Part {i}"), removed: 1, backup: PathBuf::from(format!("b{i}.reg")), record: sprawl_advisor::regclean::BackupRecord::Removed(vec![0]) }).collect();
    let ids = recs.iter().map(clean_flow::reg_id).collect();
    (sprawl_shell::cleanup_logic::Done { registry: recs, ..Default::default() }, ids)
}

/// Round 7 #1: a part put back keeps its row where it is, with no button: the next part's
/// button stays at its own place, and a double-click's second press (or any later press) where
/// the first button was puts nothing back.
#[test]
fn put_back_keeps_its_row_so_nothing_moves_under_the_pointer() {
    let mut pg = page(vec![]);
    let (done, ids) = three_parts();
    pg.cl.borrow_mut().cleanup.set_done(Some(done));
    pg.cl.borrow_mut().flow.restore_with = Some(restored_ok);
    RESTORED.with(|r| r.set(0));
    drawn(&mut pg, 1360.0, 860.0, true);
    let r = hit_rect(&pg, &Hit::Flow(FlowHit::RegBack(ids[0]))).unwrap();
    let next = hit_rect(&pg, &Hit::Flow(FlowHit::RegBack(ids[1]))).unwrap();
    press_at(&mut pg, r, 1);
    release_at(&mut pg, r);
    assert_eq!((restored(), pg.cl.borrow().cleanup.done().unwrap().registry.len()), (1, 3), "the first part put back; its row stays");
    // what was put back: both tabs' reports are made again (the flags a real restore sets)
    assert!(pg.cl.borrow().flow.remake_advisor && pg.cl.borrow().flow.remake_cleaners);
    drawn(&mut pg, 1360.0, 860.0, true);
    assert_ne!(pg.hit_at(r.cx(), r.cy()), Some(Hit::Flow(FlowHit::RegBack(ids[0]))), "the put-back row has no button");
    assert_ne!(pg.hit_at(r.cx(), r.cy()), Some(Hit::Flow(FlowHit::RegBack(ids[1]))), "no other part's button moved under the pointer");
    assert_eq!(hit_rect(&pg, &Hit::Flow(FlowHit::RegBack(ids[1]))), Some(next), "the next part's button is at its own place");
    // the double-click's second press, and a click of its own later: nothing more is put back
    for clicks in [2, 1] {
        press_at(&mut pg, r, clicks);
        release_at(&mut pg, r);
        assert_eq!((restored(), pg.cl.borrow().cleanup.done().unwrap().registry.len()), (1, 3));
    }
    // the next part's own button, pressed after the double-click time, puts it back
    put_back_window_over(&pg);
    press_at(&mut pg, next, 1);
    release_at(&mut pg, next);
    assert_eq!(restored(), 2);
}

/// A Put back that wrote nothing keeps the part's row and its Put back, and says why; the
/// reports aren't made again (nothing changed).
#[test]
fn a_put_back_that_wrote_nothing_keeps_its_row() {
    let mut pg = page(vec![]);
    let (done, ids) = three_parts();
    pg.cl.borrow_mut().cleanup.set_done(Some(done));
    pg.cl.borrow_mut().flow.restore_with = Some(restored_none);
    RESTORED.with(|r| r.set(0));
    pg.act(&Hit::Flow(FlowHit::RegBack(ids[0])));
    assert_eq!(restored(), 1);
    let cl = pg.cl.borrow();
    assert_eq!(cl.cleanup.done().unwrap().registry.len(), 3, "the part keeps its row");
    assert!(!cl.flow.rows_moved && !cl.flow.remake_advisor && !cl.flow.remake_cleaners);
    let said = cl.cleanup.done().unwrap().registry_said.last().cloned();
    assert!(said.as_deref().is_some_and(|s| s.starts_with("Put back 0 values in Part 0.") && s.contains("nothing was put back in it")), "{said:?}");
}

#[test]
fn forget_acts_once_for_a_double_click_though_the_next_record_moves_under_it() {
    let mut pg = page(vec![]);
    let gone = |n: &str| Compressed { path: crate::clean_flow::tests::fixture_base().join(format!("sprawl-never-made-{n}")).display().to_string(), alg: "xpress8k".into(), when: 0, saved: 1, size: 2, partial: false };
    let (a, b, c) = (gone("a"), gone("b"), gone("c"));
    // listed newest first: c, b, a
    pg.cl.borrow_mut().memory.compressed = vec![a.clone(), b.clone(), c.clone()];
    pg.act(&Hit::Rail(Entry::Remembered));
    drawn(&mut pg, 1360.0, 860.0, true);
    let r = hit_rect(&pg, &Hit::Forget(c.path.clone())).unwrap();
    press_at(&mut pg, r, 1);
    release_at(&mut pg, r);
    assert_eq!(pg.cl.borrow().memory.compressed, [a.clone(), b.clone()]);
    drawn(&mut pg, 1360.0, 860.0, true);
    assert_eq!(pg.hit_at(r.cx(), r.cy()), Some(Hit::Forget(b.path.clone())), "the next record's Forget is where the pressed one was");
    press_at(&mut pg, r, 2);
    release_at(&mut pg, r);
    assert_eq!(pg.cl.borrow().memory.compressed, [a, b], "the second press of the double-click forgets nothing");
}

/// Remembered shows the whole path of a folder before Forget takes its record: a long one wraps
/// and its row grows, never cut.
#[test]
fn forget_shows_the_whole_path_first() {
    let gone = |tail: &str| Compressed { path: crate::clean_flow::tests::fixture_base().join(format!("sprawl-never-made-{tail}")).display().to_string(), alg: "xpress8k".into(), when: 0, saved: 1, size: 2, partial: false };
    let content = |c: &Compressed| {
        let mut pg = page(vec![]);
        pg.cl.borrow_mut().memory.compressed = vec![c.clone()];
        pg.act(&Hit::Rail(Entry::Remembered));
        drawn(&mut pg, 1360.0, 860.0, true);
        assert!(hit_rect(&pg, &Hit::Forget(c.path.clone())).is_some());
        pg.geo.list_content
    };
    let short = content(&gone("a"));
    let long = content(&gone(&"averylongfoldernamewithoutanyspace\\".repeat(8)));
    assert!(long >= short + 16.0, "the long path wraps onto lines of its own: {long} against {short}");
}

#[test]
fn remembered_offers_the_claude_code_setup_command() {
    let mut pg = page(vec![]);
    pg.act(&Hit::Rail(Entry::Remembered));
    drawn(&mut pg, 1360.0, 860.0, true);
    assert!(hit_rect(&pg, &Hit::CopyMcpSetup).is_some());
    pg.copy_mcp_setup(|command| {
        assert_eq!(command, crate::mcp_setup::setup_command());
        true
    });
    assert!(pg.note.as_deref().unwrap().starts_with("Copied."));
}

#[test]
fn the_bridge_gets_a_hidden_advisors_report_without_rebinding_ticks() {
    let mut pg = page(vec![]);
    pg.visible = false;
    let t = tree();
    let display = crate::mcp_bridge::Display {
        tree: Some(&t), began: Some(SystemTime::now()), scanning: false, filtered: false, cleaners: false,
    };
    pg.cl.borrow_mut().cleanup.keep_ticks(HashSet::from(["existing".into()]), 42);
    let mut bridge = crate::mcp_bridge::Bridge::new(|| {});
    pg.publish_mcp(&mut bridge, &display);
    assert!(pg.poll_analysis());
    assert!(pg.map_advice().is_some_and(|(source, _)| Arc::ptr_eq(source, &t)));
    assert_eq!(pg.cl.borrow().cleanup.ticked_for(), Some(42));
    assert!(pg.ticks_owed);
    pg.publish_mcp(&mut bridge, &display);
}

#[test]
fn program_folder_edits_replace_the_hidden_advisors_report() {
    let mut pg = page(vec![green("old")]);
    pg.visible = false;
    pg.mcp_live = true;
    let gen = pg.gen;
    assert!(Body::program_folders_changed(&mut pg));
    assert!(pg.map_advice().is_none(), "the old findings must disappear immediately");
    assert!(pg.poll_analysis());
    assert!(pg.gen > gen && pg.map_advice().is_some());
}

#[test]
fn cleaner_source_follows_the_map_only_if_it_covers_every_root() {
    let mut t = (*tree()).clone();
    t.root_path = PathBuf::from(r"C:\Programs");
    let t = Arc::new(t);
    let roots = || vec![PathBuf::from(r"c:\PROGRAMS\One"), PathBuf::from(r"C:\Programs\Two")];
    let mut display = crate::mcp_bridge::Display { tree: Some(&t), began: None, scanning: false, filtered: false, cleaners: true };
    assert!(!use_cleaners_read(&display, true, roots), "use the covering map even when Cleaners has its own read");
    display.filtered = true;
    assert!(use_cleaners_read(&display, true, roots));
    display.scanning = true;
    assert!(use_cleaners_read(&display, true, roots));
    assert!(!use_cleaners_read(&display, false, roots));
    assert!(scan_covers_cleaners(Some(&t), roots));
    assert!(!scan_covers_cleaners(Some(&t), || vec![PathBuf::from(r"C:\ProgramsElsewhere\One")]));
    assert!(!scan_covers_cleaners(Some(&t), || [roots(), vec![PathBuf::from(r"D:\Apps")]].concat()));
    assert!(!scan_covers_cleaners(None, || panic!("there is no map to compare")));
    let mut csv = (*t).clone();
    csv.method = sprawl_core::ScanMethod::Csv;
    assert!(!scan_covers_cleaners(Some(&Arc::new(csv)), roots));
}

#[test]
fn advisor_coalesces_requested_rechecks_until_the_running_worker_finishes() {
    let mut pg = page(vec![]);
    let (finished, active) = channel();
    pg.analysis_done = Some(active);
    let gen = pg.gen;
    pg.start_analysis();
    pg.start_analysis();
    assert_eq!(pg.gen, gen, "a new report cannot start while the worker still owns the scan");
    assert!(pg.analysis_pending);
    finished.send(()).unwrap();
    assert!(pg.poll_analysis());
    assert_eq!(pg.gen, gen + 1);
    assert!(!pg.analysis_pending);
}

#[test]
fn clearing_a_filter_delivers_growth_and_unseen_results_already_in_flight() {
    let mut pg = page(vec![]);
    let scan = pg.whole.clone().unwrap();
    let began = pg.began;
    let (tx, rx) = channel();
    pg.extras = Some(Extras { gen: pg.report.as_ref().unwrap().tree, progress: Progress::new(), rx, held: Vec::new() });
    pg.scan(Some(&scan), began, false, true);
    tx.send(Extra::Growth(None)).unwrap();
    tx.send(Extra::Hidden(None)).unwrap();
    assert!(!pg.poll_extras());
    pg.scan(Some(&scan), began, false, false);
    assert!(pg.poll_extras());
    assert!(pg.growth_done && pg.extras_done);
}

#[test]
fn a_filter_already_in_flight_cannot_leave_an_invisible_advisor_review() {
    let mut pg = page(vec![green("reviewed")]);
    reviewed(&mut pg);
    let scan = pg.whole.clone().unwrap();
    pg.scan(Some(&scan), pg.began, false, true);
    assert!(!pg.sheet_open(), "a filtered view cannot render the old review");
    assert!(pg.active().is_none());
}

#[test]
fn put_back_of_a_cleaners_run_pressed_on_the_advisor_waits_for_the_windows_scan() {
    let mut pg = page(vec![]);
    let (done, ids) = three_parts();
    {
        let mut cl = pg.cl.borrow_mut();
        cl.cleanup.set_done(Some(done));
        cl.flow.origin = Some(clean_flow::Origin::Cleaners);
        cl.flow.restore_with = Some(restored_ok);
        // the hidden Cleaners tab as it was last drawn: no scan
        cl.scanning = false;
    }
    let before = restored();
    // the window's frame, as the Advisor has it now: a scan runs
    pg.scanning = true;
    pg.act(&Hit::Flow(FlowHit::RegBack(ids[0])));
    assert_eq!(restored(), before, "nothing is put back while the scan runs");
    pg.scanning = false;
    pg.act(&Hit::Flow(FlowHit::RegBack(ids[0])));
    assert_eq!(restored(), before + 1);
}

/// The page painted as the window paints it (its frame's scan the page's own).
fn painted(pg: &mut AdvisorPage) {
    let mut gfx = Gfx::new();
    let mut bmp = mdshared_text::Bitmap::new(1360, 860);
    let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
    let (pal, ink) = (crate::look::palette(true, false), crate::look::ink(true));
    let view = crate::page::View { w: 1360.0, h: 860.0, active: true, maximized: false, caret_on: false, bar_active: false };
    let t = pg.whole.clone();
    let f = Frame { view: &view, pal: &pal, ink: &ink, high_contrast: false, icon_face: false, tree: t.as_ref(), focused: true, whole: t.as_ref(), began: pg.began, volumes: &[], scan_id: 0, scanning: false, filtered: false };
    let mut pane = crate::page::lay(1360.0, 860.0, true, crate::page::MapRoom::None).pane;
    pane.h = 860.0 - 10.0 - pane.y;
    Body::paint(pg, &mut p, pane, &f);
}

#[test]
fn a_cleaners_result_keeps_its_held_privacy_ticks_while_the_advisor_paints() {
    let mut pg = page(vec![cache()]);
    let pf = crate::clean_flow::tests::privacy_finding();
    {
        // the Cleaners read: a privacy part ticked, its run ended with it held (its browser open)
        let mut cl = pg.cl.borrow_mut();
        let cl = &mut *cl;
        cl.privacy_on = true;
        cl.own = Some(crate::cleaners_page::tests::own_with(tree(), report(vec![], vec![pf.clone()])));
        let o = cl.own.as_ref().unwrap();
        let a = Active { tree: &o.tree, volumes: &o.volumes, report: &o.report, began: o.began, privacy_on: true, bin_on: true };
        clean_flow::sync(&mut cl.cleanup, Some(&a));
        cl.cleanup.toggle_privacy(key(&pf.path));
        cl.cleanup.set_done(Some(sprawl_shell::cleanup_logic::Done { privacy_open: vec!["Chrome".into()], ..Default::default() }));
        cl.flow.origin = Some(clean_flow::Origin::Cleaners);
    }
    // the Advisor shows that result, painted as the window paints it
    painted(&mut pg);
    assert!(!pg.cl.borrow().cleanup.privacy_ticked().is_empty(), "the held part stays ticked");
    // Check again: the Cleaners tab's review of it opens again, over that tab
    pg.act(&Hit::Flow(FlowHit::PrivacyAgain));
    assert!(pg.cl.borrow().sheet_open());
    assert_eq!(pg.take_tab(), Some(crate::page::CLEANERS_TAB));
}

#[test]
fn an_advisor_report_that_arrives_under_a_cleaners_result_keeps_its_held_privacy_ticks() {
    let mut pg = page(vec![cache()]);
    let pf = crate::clean_flow::tests::privacy_finding();
    {
        // the Cleaners read: a privacy part ticked, its run ended with it held (its browser open)
        let mut cl = pg.cl.borrow_mut();
        let cl = &mut *cl;
        cl.privacy_on = true;
        cl.own = Some(crate::cleaners_page::tests::own_with(tree(), report(vec![], vec![pf.clone()])));
        let o = cl.own.as_ref().unwrap();
        let a = Active { tree: &o.tree, volumes: &o.volumes, report: &o.report, began: o.began, privacy_on: true, bin_on: true };
        clean_flow::sync(&mut cl.cleanup, Some(&a));
        cl.cleanup.toggle_privacy(key(&pf.path));
        cl.cleanup.set_done(Some(sprawl_shell::cleanup_logic::Done { privacy_open: vec!["Chrome".into()], ..Default::default() }));
        cl.flow.origin = Some(clean_flow::Origin::Cleaners);
    }
    // the Advisor's own report is made again meanwhile (a recheck after the clean-up) and lands
    let rules = pg.cl.borrow().memory.rules_gen;
    arrives(&mut pg, (None, Some(report(vec![cache(), green("new")], vec![])), rules));
    assert!(pg.poll_analysis());
    assert!(!pg.cl.borrow().cleanup.privacy_ticked().is_empty(), "the held part stays ticked");
    // Check again still finds it: the Cleaners tab's review of it opens again
    pg.act(&Hit::Flow(FlowHit::PrivacyAgain));
    assert!(pg.cl.borrow().sheet_open());
    assert_eq!(pg.take_tab(), Some(crate::page::CLEANERS_TAB));
    // once that run and its result are gone, the report's ticks are set as it would have set them
    {
        let mut cl = pg.cl.borrow_mut();
        cl.cleanup.close_review();
        cl.cleanup.set_done(None);
    }
    painted(&mut pg);
    assert!(!pg.ticks_owed);
    assert_eq!(pg.cl.borrow().cleanup.ticked_for(), Some(pg.report.as_ref().unwrap().tree));
}

#[test]
fn a_sealed_runs_advice_opens_nothing_of_the_users_or_the_machines() {
    // in a process of its own, whose profile and APPDATA are a fixture made fresh for it (and
    // taken away after): the rules folder it writes into is its own
    with_fixture("advisor_page::tests::child_seals_its_advice", |_, said| {
        assert!(said.contains("child sealed its advice"), "{said}");
    });
}

#[test]
#[ignore = "run by a_sealed_runs_advice_opens_nothing_of_the_users_or_the_machines, in a process of its own"]
fn child_seals_its_advice() {
    let fx = crate::clean_flow::tests::child_fixture();
    // a rule pack of the user's that can't be parsed, where an analysis that opened the user's
    // packs would find it and list it as refused: in the fixture's own rules folder, made new
    let dir = sprawl_advisor::memory::rules_dir().expect("a rules folder");
    assert!(dir.starts_with(&fx), "the child's APPDATA is its fixture's: {}", dir.display());
    let dir = crate::clean_flow::tests::fresh_dir(dir.parent().unwrap(), "rules");
    std::fs::write(dir.join("unparsable.toml"), "this is [[[ not a rule pack").unwrap();
    // a picture's or a timed run's page, its report made as the first paint makes it
    let mut pg = page_with(vec![], Policy::SEALED);
    pg.report = None;
    pg.start_analysis();
    assert!(pg.poll_analysis());
    let r = pg.report.as_ref().expect("a report");
    assert!(r.refused.is_empty(), "no rule pack of the user's was opened: {:?}", r.refused);
    assert!(r.apps.is_empty() && r.registry_counts.is_empty(), "no installed program, no registry list");
    println!("child sealed its advice");
}

/// A timed run's page (sealed, not a picture): the report it takes in is not measured on the
/// disk.
#[test]
fn a_timed_runs_report_is_not_measured_live() {
    let mut pg = page_with(vec![], Policy::SEALED);
    pg.picture = false;
    let up_to = finding("old", Risk::Green, Action::Clear { days: 30 });
    let rules = pg.cl.borrow().memory.rules_gen;
    arrives(&mut pg, (None, Some(report(vec![up_to], vec![])), rules));
    assert!(pg.poll_analysis());
    assert!(!pg.cl.borrow().cleanup.is_measuring(), "nothing measured live");
}

#[test]
fn an_analysis_begun_before_a_filter_is_dropped_and_clearing_it_looks_again() {
    let mut pg = page_with(vec![], Policy::SEALED);
    let (whole, began) = (pg.whole.clone(), pg.began);
    // a report was made before (the page's generation is past its first)
    pg.start_analysis();
    assert!(pg.poll_analysis() && pg.gen > 0);
    pg.report = None;
    pg.start_analysis();
    // a filter comes on before it is taken in: it is dropped
    pg.scan(whole.as_ref(), began, false, true);
    assert_eq!(pg.blocked, Some(WHY_FILTER));
    assert!(!pg.poll_analysis() && pg.report.is_none(), "no advice made before the filter is put up under it");
    // the filter cleared: the scan is looked at again
    pg.scan(whole.as_ref(), began, false, false);
    assert!(pg.analysing(), "looked at again");
    assert!(pg.poll_analysis() && pg.report.is_some());
}

#[test]
fn a_press_on_a_disabled_tick_during_a_run_says_why_in_the_running_pane() {
    let mut pg = page(vec![cache()]);
    start_empty_run(&pg);
    drawn(&mut pg, 1360.0, 860.0, true);
    let before = pg.geo.side_content;
    let why = hit_rect(&pg, &Hit::Why(WHY_RUNNING.into())).expect("the tick, disabled, says why");
    press_at(&mut pg, why, 1);
    release_at(&mut pg, why);
    drawn(&mut pg, 1360.0, 860.0, true);
    assert!(pg.geo.side_content >= before + 14.0, "the reason is painted in the running pane: {before} -> {}", pg.geo.side_content);
}

#[test]
fn the_ticks_stay_while_an_uncompress_runs_and_say_why() {
    let mut pg = page(vec![cache()]);
    let (_answer, rx) = channel();
    let record = Compressed { path: r"C:\sprawl-test-nowhere".into(), alg: "xpress8k".into(), when: 0, saved: 1, size: 2, partial: false };
    pg.uncompress = Some(Uncompressing { record, rx, status: String::new() });
    pg.cl.borrow_mut().flow.file_op = true;
    pg.act(&Hit::Tick(k(&pg, 0)));
    assert!(ticked(&pg).is_empty());
    assert_eq!(pg.note.as_deref(), Some(WHY_FILE_OP));
    drawn(&mut pg, 1360.0, 860.0, true);
    assert!(hit_rect(&pg, &Hit::Why(WHY_FILE_OP.into())).is_some(), "drawn disabled, saying why");
    assert!(hit_rect(&pg, &Hit::Tick(k(&pg, 0))).is_none());
    // the Cleaners tab's ticks too
    let mut cl = pg.cl.borrow_mut();
    cl.act(&crate::cleaners_page::Hit::Usual);
    assert_eq!(cl.note.as_deref(), Some(WHY_FILE_OP));
}

#[test]
fn a_draw_works_out_the_groups_figures_only_when_the_ticks_or_sizes_changed() {
    let many: Vec<Finding> = (0..200).map(|i| green(&format!("cache{i}"))).collect();
    let mut pg = page(many);
    drawn(&mut pg, 900.0, 760.0, true);
    let made = pg.memo_made();
    assert!(made >= 1);
    assert_eq!(pg.picked_totals().0, 0);
    assert!(pg.cached.memo.borrow().picked.get().is_none(), "an empty selection did not walk the findings");
    for _ in 0..3 {
        drawn(&mut pg, 900.0, 760.0, true);
    }
    assert_eq!(pg.memo_made(), made, "drawn again with nothing changed: nothing worked out again");
    // a tick: worked out once more, and the group's box says so
    pg.act(&Hit::Tick(k(&pg, 0)));
    drawn(&mut pg, 900.0, 760.0, true);
    drawn(&mut pg, 900.0, 760.0, true);
    assert_eq!(pg.memo_made(), made + 1);
    let picked = pg.picked_totals();
    assert_eq!((picked.0, picked.1), (1, pg.row_size(0).0));
    let safe = pg.sections().iter().find(|s| s.group == Group::Safe).unwrap();
    assert_eq!(pg.group_state(safe), Some(TickState::Mixed));
    // the members a group's tick carries are the report's, not made again for each draw
    assert!(Rc::ptr_eq(&pg.group_members(safe), &pg.group_members(safe)) && pg.group_members(safe).len() == 200);
    // the counts changed (forgotten for a new report's): the same
    pg.cl.borrow_mut().cleanup.clear_counts();
    drawn(&mut pg, 900.0, 760.0, true);
    assert_eq!(pg.memo_made(), made + 2);
    assert_eq!(pg.picked_totals(), picked);
    // only the rows in view are drawn, and only they are looked at
    crate::advisor_draw::ROWS_DRAWN.with(|n| n.set(0));
    crate::advisor_draw::ROWS_SEEN.with(|n| n.set(0));
    drawn(&mut pg, 900.0, 760.0, true);
    let rows = crate::advisor_draw::ROWS_DRAWN.with(std::cell::Cell::get);
    assert!(rows > 0 && rows < 30, "{rows} of 200 rows drawn");
    assert_eq!(crate::advisor_draw::ROWS_SEEN.with(std::cell::Cell::get), rows, "the rows out of view are counted past, not looked at");
}

#[test]
fn a_report_owed_after_put_back_is_made_when_the_advisor_shows() {
    let mut pg = page(vec![cache()]);
    // a window's page (a picture's run never puts anything back)
    pg.picture = false;
    pg.cl.borrow_mut().flow.remake_advisor = true;
    let (pal, ink) = (crate::look::palette(true, false), crate::look::ink(true));
    let view = crate::page::View { w: 900.0, h: 560.0, active: true, maximized: false, caret_on: false, bar_active: false };
    let whole = pg.whole.clone();
    let f = Frame { view: &view, pal: &pal, ink: &ink, high_contrast: false, icon_face: false, tree: whole.as_ref(), focused: true, whole: whole.as_ref(), began: pg.began, volumes: &[], scan_id: 0, scanning: false, filtered: false };
    pg.settle_shown(&f);
    assert!(!pg.cl.borrow().flow.remake_advisor);
    assert!(pg.analysing() || pg.checked_at.is_some(), "made again");
}

#[test]
fn a_cleaners_read_that_comes_back_while_the_tab_is_away_waits() {
    let mut cl = CleanersPage::new().wired(Some(crate::cleaners_page::tests::ok_reader()), None, None);
    cl.inline = true;
    cl.start_read();
    let shared = Rc::new(RefCell::new(cl));
    let mut tab = CleanersTab(shared.clone());
    assert!(!Body::settle(&mut tab), "the Cleaners tab is not on screen: its read waits");
    assert!(shared.borrow().own.is_none() && shared.borrow().reading().is_some());
    // taken when the tab shows (its own poll)
    assert!(shared.borrow_mut().poll());
    assert!(shared.borrow().own.is_some());
}

/// A restart as administrator from the Advisor carries its ticks: they wait for the new scan's
/// first report, become ticks only for findings that can still be ticked, say how many did not
/// fit, and open no review and run nothing (1.0.16's `cleanup_defaults`).
#[test]
fn ticks_carried_over_a_restart_become_ticks_only_where_they_still_can() {
    let mut pg = page(vec![green("a"), green("b")]);
    let ka = k(&pg, 0);
    pg.carry_over(std::collections::HashSet::from([ka.clone(), r"c:\gone\x".to_string()]), 2);
    pg.ticks_owed = true;
    painted(&mut pg);
    assert_eq!(ticked(&pg), std::collections::BTreeSet::from([ka]));
    assert_eq!(pg.note.as_deref(), Some("2 of the ticks couldn't be carried over the restart: tick those again."));
    assert!(pg.cl.borrow().cleanup.pending().is_none());
    assert!(!pg.sheet_open() && pg.cl.borrow().cleanup.running().is_none(), "the review still asks");
    // all carried: nothing is said
    let mut pg = page(vec![green("a")]);
    let ka = k(&pg, 0);
    pg.carry_over(std::collections::HashSet::from([ka.clone()]), 0);
    pg.ticks_owed = true;
    painted(&mut pg);
    assert_eq!(ticked(&pg), std::collections::BTreeSet::from([ka.clone()]));
    assert_eq!(pg.note, None);
    // and what a restart from here carries is these ticks, in order
    assert_eq!(pg.restart_ticks(), [ka]);
}

#[test]
fn the_restart_waits_for_a_running_clean_up_on_either_tab() {
    let pg = page(vec![green("a")]);
    let cleaners = CleanersTab(pg.cl.clone());
    assert_eq!((pg.restart_refusal(), Body::restart_refusal(&cleaners)), (None, None));
    start_empty_run(&pg);
    let why = Some("A clean-up is running: restart as administrator when it has finished.");
    assert_eq!(pg.restart_refusal(), why);
    assert_eq!(Body::restart_refusal(&cleaners), why);
}

#[test]
fn the_restart_waits_for_a_clean_up_or_an_uncompress() {
    let pg = page(vec![green("a")]);
    assert_eq!(pg.restart_refusal(), None);
    pg.cl.borrow_mut().flow.file_op = true;
    assert_eq!(pg.restart_refusal(), Some("Compression is being undone: restart as administrator when it has finished."));
}

/// The "As administrator" group's Restart as administrator asks the window to restart.
#[test]
fn the_admin_group_s_button_asks_the_window_to_restart() {
    let mut pg = page(vec![green("a")]);
    assert!(!pg.act(&Hit::RestartAdmin));
    assert!(pg.want_restart);
}

// ---- batch 8: Sort and Show, a second click, plans for a goal, duplicates, growth, the tree ----------

fn rows_of(pg: &AdvisorPage, g: Group) -> Vec<String> {
    let r = pg.report.as_ref().unwrap();
    pg.sections().iter().find(|s| s.group == g).unwrap().rows.iter().filter_map(|row| if let Row::Finding(i) = row { Some(r.findings[*i].title.clone()) } else { None }).collect()
}

#[test]
fn sort_orders_each_group_and_show_chooses_what_it_has_without_changing_the_scans_figures() {
    let mut a = finding("gA", Risk::Green, Action::Clear { days: 0 });
    a.bytes = 30 << 20;
    a.owner = Some("Beta".into());
    let mut b = finding("gB", Risk::Green, Action::Clear { days: 0 });
    b.bytes = 10 << 20;
    b.owner = Some("alpha".into());
    let mut o = finding("oC", Risk::Orange, Action::Clear { days: 0 });
    o.bytes = 20 << 20;
    let mut pg = page(vec![a, b, o]);
    assert_eq!(rows_of(&pg, Group::Safe), ["gA", "gB"], "Recommended: the bigger win first");
    pg.act(&Hit::Sort(Sort::Owner));
    assert_eq!(rows_of(&pg, Group::Safe), ["gB", "gA"], "Owner: by the application's name, the case ignored");
    pg.act(&Hit::Sort(Sort::Size));
    assert_eq!(rows_of(&pg, Group::Safe), ["gA", "gB"]);
    let totals = pg.totals();
    let rail = (pg.count(), pg.all_sections().iter().map(|s| s.rows.len()).sum::<usize>());
    // My own files: the orange ones; the summary, the rail's counts and the tab's count stay the scan's
    pg.act(&Hit::Show(Only::Decide));
    assert_eq!((rows_of(&pg, Group::Safe), rows_of(&pg, Group::Own)), (vec![], vec!["oC".to_string()]));
    assert_eq!(pg.totals(), totals, "Show never changes what the scan holds");
    assert_eq!((pg.count(), pg.all_sections().iter().map(|s| s.rows.len()).sum::<usize>()), rail);
    // a group's tick takes the rows it shows
    let own = pg.sections().iter().find(|s| s.group == Group::Own).unwrap();
    assert_eq!(pg.group_members(own).len(), 1);
    let safe = pg.sections().iter().find(|s| s.group == Group::Safe).unwrap();
    assert!(pg.group_members(safe).is_empty(), "what Show leaves out is not ticked by its group");
    // Compressed shows the folders Sprawl compressed, in place of the findings
    pg.act(&Hit::Show(Only::Compressed));
    assert!(pg.sections().iter().all(|s| s.rows.is_empty()));
    assert_eq!(pg.totals(), totals);
    pg.act(&Hit::Show(Only::All));
    assert_eq!(rows_of(&pg, Group::Safe), ["gA", "gB"]);
    // the choices are labelled dropdowns in the header: a press on Sort's field opens its list
    // over the page, Down and Enter choose Owner (the order is Recommended, Size, Risk, Owner)
    drawn(&mut pg, 900.0, 760.0, true);
    let field = hit_rect(&pg, &Hit::SortMenu).expect("Sort's dropdown is drawn");
    press_at(&mut pg, field, 1);
    release_at(&mut pg, field);
    assert!(pg.sort_dd.is_open() && Body::menu_open(&pg));
    for name in [KeyName::Down, KeyName::Down, KeyName::Down, KeyName::Enter] {
        pg.handle(&Event::Key(mdshared_ui::host::KeyPress { name: Some(name), mods: Default::default(), text: None, repeat: false }));
    }
    assert!(!pg.sort_dd.is_open());
    assert_eq!(pg.sort, Sort::Owner);
    assert_eq!(rows_of(&pg, Group::Safe), ["gB", "gA"]);
    // an open list takes the press outside it: it closes, and nothing under it is pressed
    let before = ticked(&pg);
    drawn(&mut pg, 900.0, 760.0, true);
    let field = hit_rect(&pg, &Hit::SortMenu).unwrap();
    press_at(&mut pg, field, 1);
    release_at(&mut pg, field);
    assert!(pg.sort_dd.is_open());
    let row = pg.geo.list.cx();
    pg.handle(&Event::Press { x: row, y: pg.geo.list.y + 60.0, button: Button::Left, clicks: 1 });
    assert!(!pg.sort_dd.is_open() && ticked(&pg) == before);
}

#[test]
fn show_can_clean_now_leaves_out_what_is_not_ticked_and_the_held_rows() {
    let mut held = finding("held", Risk::Amber, Action::Clear { days: 0 });
    held.bytes = 1 << 30;
    let mut tip = finding("tip", Risk::Amber, Action::Clear { days: 0 });
    tip.remedy = Remedy::Info;
    tip.action = None;
    let mut r = report(vec![green("g"), tip], vec![]);
    r.held = vec![(held, "an application holds it".into())];
    let mut pg = page(vec![]);
    install(&mut pg, r);
    let all: usize = pg.sections().iter().map(|s| s.rows.len()).sum();
    pg.act(&Hit::Show(Only::Runnable));
    let now: usize = pg.sections().iter().map(|s| s.rows.len()).sum();
    assert!(now < all, "{now} of {all}");
    assert!(pg.sections().iter().find(|s| s.group == Group::Held).unwrap().rows.is_empty(), "held back rows are not what can be cleaned now");
    assert_eq!(rows_of(&pg, Group::Safe), ["g"]);
}

/// A folder of real files on disk for a scan (a tip's folder, copies of a file), removed on drop.
struct Scratch(PathBuf, sprawl_core::local::OwnedDir);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-more").unwrap();
        let dir = owned.path().join(format!("sprawl-more-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let mut scratch = Scratch(dir, owned);
        std::fs::create_dir_all(&scratch.0).unwrap();
        // the long spelling a scan reports (a CI temp folder is 8.3: RUNNER~1)
        scratch.0 = sprawl_core::canonical_root(&scratch.0);
        scratch
    }
    fn file(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, bytes).unwrap();
        p
    }
    fn tree(&self) -> Arc<Tree> {
        Arc::new(sprawl_core::scan(&self.0, |_| {}).unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        let _ = self.1.path();
    }
}

/// A page over a real scan of `scratch`, with `findings` as its report (each at its node).
fn page_on(scratch: &Scratch, findings: Vec<Finding>) -> AdvisorPage {
    let mut pg = page(vec![]);
    let t = scratch.tree();
    let mut r = report(findings, vec![]);
    r.nodes = r.findings.iter().map(|f| sprawl_advisor::find_path(&t, &f.path)).collect();
    // what the scan holds there, so a check at a second click finds the size it claims
    for (f, n) in r.findings.iter_mut().zip(&r.nodes) {
        if let Some(n) = n {
            f.bytes = t.nodes[*n].size;
        }
    }
    pg.whole = Some(t.clone());
    pg.analysed = Some(t);
    install(&mut pg, r);
    pg
}

#[test]
fn review_scan_again_clears_the_plan_and_requires_a_fresh_review_of_the_new_scan() {
    let disk = Scratch::new("review-reread");
    let file = disk.file(r"output\data.bin", &[7; 64]);
    let mut f = green("fixture");
    f.path = file.parent().unwrap().to_owned();
    let mut pg = page_on(&disk, vec![f.clone()]);
    let root = pg.whole.as_ref().unwrap().path_of(sprawl_core::ROOT);
    pg.cl.borrow_mut().flow.window_scan = 41;
    reviewed(&mut pg);
    pg.cl.borrow_mut().cleanup.toggle_own_ok();
    drawn(&mut pg, 900.0, 560.0, true);
    let again = hit_rect(&pg, &Hit::Flow(FlowHit::ScanAgain)).unwrap();
    let run = hit_rect(&pg, &Hit::Flow(FlowHit::Run)).unwrap();
    assert!(!overlaps(again, run));
    press_at(&mut pg, again, 1);
    release_at(&mut pg, again);
    assert_eq!(pg.handed_on(true), Took::ScanAgain { scan_id: 41, root });
    assert!(ticked(&pg).is_empty());
    assert!(!pg.cl.borrow().cleanup.own_ok());
    assert!(!pg.sheet_open());
    pg.act(&Hit::Flow(FlowHit::Run));
    assert!(pg.cl.borrow().cleanup.running().is_none());
    assert_eq!(std::fs::read(&file).unwrap(), [7; 64]);

    std::fs::write(&file, [8; 128]).unwrap();
    let scanned = disk.tree();
    let node = sprawl_advisor::find_path(&scanned, &f.path).unwrap();
    f.bytes = scanned.nodes[node].size;
    pg.scan(Some(&scanned), Some(SystemTime::now()), true, false);
    let mut fresh = report(vec![f], vec![]);
    fresh.tree = 2;
    let rules = pg.cl.borrow().memory.rules_gen;
    arrives(&mut pg, (None, Some(fresh), rules));
    assert!(pg.poll_analysis());
    pg.scan(Some(&scanned), pg.began, false, false);
    assert_eq!(pg.report.as_ref().unwrap().findings[0].bytes, 128);
    assert!(ticked(&pg).is_empty() && !pg.sheet_open());
    reviewed(&mut pg);
    assert!(!pg.cl.borrow().cleanup.own_ok());
    assert_eq!(std::fs::read(file).unwrap(), [8; 128]);
}

fn tip_at(path: PathBuf) -> Finding {
    let mut f = finding("tip", Risk::Amber, Action::Remove);
    f.path = path;
    f.remedy = Remedy::Info;
    f.action = None;
    f.command = None;
    f.title = "A tip about a folder".into();
    f
}

#[test]
fn a_second_click_on_a_tip_ticks_it_as_a_delete_to_the_bin_after_the_first_says_why() {
    let s = Scratch::new("tip");
    let tip = s.file(r"Users\Ada\Stuff\a.bin", &[7u8; 4096]).parent().unwrap().to_path_buf();
    let mut pg = page_on(&s, vec![tip_at(tip)]);
    assert!(pg.may_tick_anyway(0), "a tip about a folder Sprawl doesn't clean may be ticked anyway");
    assert!(!pg.tickable(0));
    let k0 = k(&pg, 0);
    // the first click picks it and says why; nothing is ticked, nothing changed
    pg.act(&Hit::TickAnyway(k0.clone()));
    assert!(pg.note.as_deref().is_some_and(|n| n.starts_with("Sprawl doesn't tick this: it is a tip, not something Sprawl cleans. Click the box again")), "{:?}", pg.note);
    assert!(ticked(&pg).is_empty());
    assert_eq!(pg.sel, Some(Pick::Finding(k0.clone())));
    assert_eq!(pg.report.as_ref().unwrap().findings[0].forced_from, None);
    // the second makes it the delete of the whole path to the Recycle Bin, ticked
    pg.act(&Hit::TickAnyway(k0.clone()));
    let f = &pg.report.as_ref().unwrap().findings[0];
    assert_eq!((f.forced_from, f.remedy), (Some(Remedy::Info), Remedy::Delete), "{:?}", pg.note);
    assert!(f.risk >= Risk::Orange, "the user's own files");
    assert_eq!(ticked(&pg), [k0.clone()].into_iter().collect());
    assert!(pg.tickable(0) && pg.is_ticked(0), "its box is an ordinary one now");
    // and it is the review that asks: the own-files box is still to be ticked
    assert!(pg.cl.borrow().cleanup.ticked().contains(&k0));
    assert!(!pg.cl.borrow().cleanup.own_ok(), "the consents are asked again");
}

#[test]
fn a_second_click_on_what_may_not_be_ticked_anyway_does_nothing() {
    let s = Scratch::new("red");
    let dir = s.file(r"Users\Ada\Stuff\a.bin", &[7u8; 4096]).parent().unwrap().to_path_buf();
    let mut red = tip_at(dir.clone());
    red.risk = Risk::Red;
    let mut model = tip_at(dir.clone());
    model.source = Source::Model("m".into());
    model.path = dir.parent().unwrap().to_path_buf();
    let mut pg = page_on(&s, vec![red, model]);
    for i in 0..2 {
        assert!(!pg.may_tick_anyway(i), "row {i}");
        let key = k(&pg, i);
        pg.act(&Hit::TickAnyway(key.clone()));
        pg.act(&Hit::TickAnyway(key));
        assert!(ticked(&pg).is_empty() && pg.report.as_ref().unwrap().findings[i].forced_from.is_none(), "row {i}");
    }
    assert_eq!(pg.armed_row(), None);
}

#[test]
fn a_second_click_is_refused_while_a_clean_up_runs_and_when_the_deletion_checks_refuse_it() {
    let s = Scratch::new("busy");
    let dir = s.file(r"Users\Ada\Stuff\a.bin", &[7u8; 4096]).parent().unwrap().to_path_buf();
    let mut pg = page_on(&s, vec![tip_at(dir)]);
    let k0 = k(&pg, 0);
    pg.cl.borrow_mut().flow.file_op = true;
    pg.act(&Hit::TickAnyway(k0.clone()));
    assert_eq!(pg.note.as_deref(), Some(WHY_FILE_OP));
    assert_eq!(pg.armed_row(), None, "the press that is refused arms nothing");
    pg.cl.borrow_mut().flow.file_op = false;
    // a folder the tree doesn't have: the checks at the second click refuse it
    let gone = report(vec![tip_at(s.0.join(r"Users\Ada\NotThere"))], vec![]);
    install(&mut pg, gone);
    let k1 = k(&pg, 0);
    pg.act(&Hit::TickAnyway(k1.clone()));
    pg.act(&Hit::TickAnyway(k1));
    assert!(ticked(&pg).is_empty(), "{:?}", pg.note);
    assert!(pg.note.as_deref().is_some_and(|n| n.contains("can't be ticked")), "{:?}", pg.note);
}

#[test]
fn a_tip_row_has_its_box_drawn_and_a_press_on_it_is_taken() {
    let s = Scratch::new("draw");
    let dir = s.file(r"Users\Ada\Stuff\a.bin", &[7u8; 4096]).parent().unwrap().to_path_buf();
    let mut pg = page_on(&s, vec![tip_at(dir)]);
    pg.act(&Hit::Rail(Entry::Group(Group::Howto)));
    drawn(&mut pg, 1100.0, 760.0, true);
    let k0 = k(&pg, 0);
    let r = hit_rect(&pg, &Hit::TickAnyway(k0.clone())).expect("the dimmed box takes a press");
    for _ in 0..2 {
        press_at(&mut pg, r, 1);
        release_at(&mut pg, r);
        drawn(&mut pg, 1100.0, 760.0, true);
    }
    assert!(pg.is_ticked(0), "{:?}", pg.note);
}

fn some_plans_page() -> AdvisorPage {
    let mut a = green("a");
    a.bytes = 600 << 20;
    let mut b = finding("b", Risk::Amber, Action::Clear { days: 0 });
    b.bytes = 700 << 20;
    // the report's drive is the test tree's: findings on C:
    page(vec![a, b])
}

#[test]
fn compare_options_lays_out_plans_for_the_goal_and_ticking_one_ticks_exactly_its_findings() {
    let mut pg = some_plans_page();
    // an empty box means the example; a goal that isn't a number is said
    pg.goal.field_mut().set_text("lots");
    pg.act(&Hit::CompareOptions);
    assert!(!pg.goal_options);
    assert_eq!(pg.note.as_deref(), Some(more::GOAL_TYPE));
    pg.goal.field_mut().set_text("1");
    pg.act(&Hit::CompareOptions);
    assert!(pg.goal_options);
    let (need, plans) = pg.plans().expect("plans for the goal compared");
    assert_eq!(need, 1 << 30);
    assert!(!plans.is_empty());
    let green = plans.iter().find(|p| p.kind == sprawl_advisor::goal::Kind::Green).expect("the cheapest option");
    assert_eq!(green.findings, vec![0]);
    // another tick is replaced, not added to
    let k1 = k(&pg, 1);
    pg.act(&Hit::Tick(k1));
    pg.act(&Hit::GoalOption(sprawl_advisor::goal::Kind::Green));
    assert_eq!(ticked(&pg), [k(&pg, 0)].into_iter().collect(), "exactly the option's findings");
    assert_eq!(pg.note.as_deref(), Some(more::OPTION_TICKED));
    // the same plans are not worked out again for a draw
    let again = pg.plans().unwrap().1;
    assert!(Rc::ptr_eq(&again, &pg.plans().unwrap().1));
}

#[test]
fn a_goal_changed_after_comparing_must_be_compared_again_before_an_option_is_ticked() {
    let mut pg = some_plans_page();
    pg.goal.field_mut().set_text("1");
    pg.act(&Hit::CompareOptions);
    pg.goal.field_mut().set_text("5");
    assert!(pg.goal_changed());
    pg.act(&Hit::GoalOption(sprawl_advisor::goal::Kind::Green));
    assert_eq!(pg.note.as_deref(), Some(more::GOAL_CHANGED_PICK));
    assert!(ticked(&pg).is_empty());
    // the card says so instead of showing plans that are for another goal
    drawn(&mut pg, 1100.0, 760.0, true);
    assert!(hit_rect(&pg, &Hit::GoalOption(sprawl_advisor::goal::Kind::Green)).is_none());
    pg.act(&Hit::CompareOptions);
    assert!(!pg.goal_changed());
    drawn(&mut pg, 1100.0, 760.0, true);
    assert!(hit_rect(&pg, &Hit::GoalOption(sprawl_advisor::goal::Kind::Green)).is_some());
    pg.act(&Hit::GoalHide);
    assert!(!pg.goal_options && pg.plans().is_none());
}

#[test]
fn ticking_an_option_is_refused_while_a_clean_up_runs() {
    let mut pg = some_plans_page();
    pg.goal.field_mut().set_text("1");
    pg.act(&Hit::CompareOptions);
    pg.cl.borrow_mut().flow.file_op = true;
    pg.act(&Hit::GoalOption(sprawl_advisor::goal::Kind::Green));
    assert_eq!(pg.note.as_deref(), Some(WHY_FILE_OP));
    assert!(ticked(&pg).is_empty());
}

fn dupes_scratch() -> Scratch {
    let s = Scratch::new("dupes");
    let big: Vec<u8> = (0..1_200_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    s.file("a/copy1.bin", &big);
    s.file("b/copy2.bin", &big);
    let mut other = big.clone();
    other[600_000] ^= 0xFF;
    s.file("c/same-size-other-bytes.bin", &other);
    s
}

fn wait_for_dupes(pg: &mut AdvisorPage) {
    for _ in 0..400 {
        pg.poll_dupes();
        if pg.dupes.is_none() && pg.dupes_note.is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("the duplicate search never answered");
}

#[test]
fn the_duplicate_search_reads_off_the_ui_thread_confirms_byte_for_byte_and_adds_its_findings() {
    let s = dupes_scratch();
    let mut pg = page_on(&s, vec![green("keep")]);
    pg.picture = false;
    pg.dupes_limits = || (1 << 20, 1 << 30);
    pg.act(&Hit::FindDupes);
    assert!(pg.dupes.is_some(), "it runs on a worker: the press returns with the search going");
    assert_eq!(pg.dupes.as_ref().unwrap().status, sprawl_shell::advisor_follow::DUPES_STARTING);
    wait_for_dupes(&mut pg);
    assert_eq!(pg.dupes_note.as_deref(), Some("1 set of duplicates: 1.1 MiB in copies beyond one of each."), "the same size with other bytes is no copy");
    let r = pg.report.as_ref().unwrap();
    assert_eq!(r.findings.iter().filter(|f| f.source == Source::Rule("remedy.duplicates".into())).count(), 1);
    assert_eq!(r.findings[0].title, "keep", "the findings that were there keep their places");
    assert_eq!((r.nodes.len(), r.counted.len()), (r.findings.len(), r.findings.len()));
    // a second search replaces the first one's findings
    pg.act(&Hit::FindDupes);
    wait_for_dupes(&mut pg);
    let r = pg.report.as_ref().unwrap();
    assert_eq!(r.findings.iter().filter(|f| f.source == Source::Rule("remedy.duplicates".into())).count(), 1);
}

#[test]
fn a_duplicate_search_stops_with_its_stop_button_a_new_scan_a_new_report_and_the_page() {
    let s = dupes_scratch();
    let stop_of = |pg: &AdvisorPage| pg.dupes.as_ref().unwrap().stop.clone();
    let on = |s: &Scratch| {
        let mut pg = page_on(s, vec![]);
        pg.picture = false;
        pg.dupes_limits = || (1 << 20, 1 << 30);
        pg
    };
    // Stop
    let mut pg = on(&s);
    pg.act(&Hit::FindDupes);
    let stop = stop_of(&pg);
    assert!(!stop.load(Ordering::Relaxed));
    pg.act(&Hit::StopDupes);
    assert!(stop.load(Ordering::Relaxed));
    // a new scan on screen
    let mut pg = on(&s);
    pg.act(&Hit::FindDupes);
    let stop = stop_of(&pg);
    let other = Scratch::new("other");
    other.file("x.bin", b"x");
    let t = other.tree();
    // a scan is reading it (no report is begun for it yet): the old scan's search ends all the same
    pg.scan(Some(&t), pg.began, true, false);
    assert!(stop.load(Ordering::Relaxed) && pg.dupes.is_none(), "the old scan's search ends with it");
    // a new report
    let mut pg = on(&s);
    pg.act(&Hit::FindDupes);
    let stop = stop_of(&pg);
    pg.start_analysis();
    assert!(stop.load(Ordering::Relaxed) && pg.dupes.is_none());
    // the page goes (the window closes)
    let mut pg = on(&s);
    pg.act(&Hit::FindDupes);
    let stop = stop_of(&pg);
    drop(pg);
    assert!(stop.load(Ordering::Relaxed));
}

#[test]
fn a_duplicate_answer_for_a_report_that_is_gone_is_dropped_and_one_waits_for_the_review_to_close() {
    let s = dupes_scratch();
    let mut pg = page_on(&s, vec![green("keep")]);
    pg.picture = false;
    let mut copies = green("copies");
    copies.source = Source::Rule("remedy.duplicates".into());
    let answer = |f: Finding| sprawl_advisor::dupes::Dupes { findings: vec![f], wasted: 5, partial: false };
    // the review is open: the list doesn't change under it
    pg.cl.borrow_mut().cleanup.no_ticks(1);
    pg.act(&Hit::Tick(k(&pg, 0)));
    pg.act(&Hit::Review);
    assert!(pg.sheet_open());
    pg.dupes_ready = Some(Ok(answer(copies.clone())));
    assert!(!pg.poll_dupes());
    assert_eq!(pg.report.as_ref().unwrap().findings.len(), 1, "waiting for the review");
    pg.act(&Hit::Flow(FlowHit::Back));
    assert!(!pg.sheet_open());
    assert!(pg.poll_dupes());
    assert_eq!(pg.report.as_ref().unwrap().findings.len(), 2);
    assert!(pg.dupes_note.as_deref().is_some_and(|n| n.starts_with("1 set of duplicates")));
    // the ticks the user made stay
    assert!(ticked(&pg).contains(&k(&pg, 0)));
}

#[test]
fn what_is_read_after_the_report_is_taken_only_for_the_report_on_show() {
    let mut pg = page(vec![green("keep")]);
    let (tx, rx) = channel();
    pg.extras = Some(Extras { progress: Progress::new(), rx, gen: 99, held: Vec::new() });
    tx.send(Extra::Hidden(None)).unwrap();
    pg.visible = true;
    assert!(!pg.poll_extras(), "an answer for another report is dropped");
    assert!(pg.report.as_ref().unwrap().hidden.is_none());
    let (tx, rx) = channel();
    pg.extras = Some(Extras { progress: Progress::new(), rx, gen: 1, held: Vec::new() });
    let h = sprawl_advisor::hidden::HiddenSpace { used: 10 << 30, scanned: 4 << 30, gap: 6 << 30, notable: true, parts: vec![] };
    tx.send(Extra::Hidden(Some(h))).unwrap();
    pg.visible = false;
    assert!(!pg.poll_extras(), "taken only while the tab is on screen, as a report is");
    pg.visible = true;
    assert!(pg.poll_extras());
    assert_eq!(pg.report.as_ref().unwrap().hidden.as_ref().unwrap().gap, 6 << 30);
    // a scan that replaces the report stops the read
    let progress = Progress::new();
    let (_tx, rx) = channel::<Extra>();
    pg.extras = Some(Extras { progress: progress.clone(), rx, gen: 1, held: Vec::new() });
    pg.start_analysis();
    assert!(progress.is_cancelled() && pg.extras.is_none());
}

#[test]
fn the_growth_that_arrives_joins_the_findings_and_lights_the_lens() {
    let s = Scratch::new("growth");
    s.file("big/a.bin", &vec![1u8; 4096]);
    let mut pg = page_on(&s, vec![green("keep")]);
    let t = pg.analysed.clone().unwrap();
    let node = sprawl_advisor::find_path(&t, &s.0.join("big")).unwrap();
    let g = sprawl_advisor::growth::Growth {
        since: Some(SystemTime::now() - Duration::from_secs(9 * 86_400)),
        change: 3 << 30,
        grew: vec![sprawl_advisor::growth::Grower { node, delta: 2 << 30, moved: 0, why: vec![] }],
        ..Default::default()
    };
    pg.take_extra(Extra::Growth(Some(g)));
    assert!(pg.report.as_ref().unwrap().growth.is_some());
    let (gen, lens) = pg.growth_lens.clone().expect("the lens for this report");
    assert_eq!(gen, 1);
    assert!(lens[node] > 0 && lens.len() == t.nodes.len());
    assert!(pg.report.as_ref().unwrap().findings.iter().any(|f| f.source == Source::Rule(sprawl_advisor::growth::ID.into())), "an information finding of its own");
    assert!(pg.growth_done);
    // the card shows it, with a Show for the folder
    pg.act(&Hit::Rail(Entry::Growth));
    drawn(&mut pg, 1100.0, 760.0, true);
    assert!(hit_rect(&pg, &Hit::GrowthShow(node)).is_some());
    for h in [Hit::GrowthHistory, Hit::GrowthTide, Hit::GrowthPaint] {
        assert!(hit_rect(&pg, &h).is_some(), "{h:?}");
    }
    // and without growth the card says what is needed
    let mut none = page(vec![green("keep")]);
    none.visible = true;
    none.act(&Hit::Rail(Entry::Growth));
    drawn(&mut none, 1100.0, 760.0, true);
    assert!(hit_rect(&none, &Hit::GrowthHistory).is_some() && hit_rect(&none, &Hit::GrowthPaint).is_none());
}

#[test]
fn the_space_the_scan_cannot_see_is_drawn_when_it_is_worked_out() {
    let mut pg = page(vec![green("keep")]);
    pg.act(&Hit::Rail(Entry::Group(Group::Know)));
    drawn(&mut pg, 1100.0, 760.0, true);
    let plain = pg.geo.list_content;
    let h = sprawl_advisor::hidden::HiddenSpace {
        used: 10 << 30,
        scanned: 4 << 30,
        gap: 6 << 30,
        notable: true,
        parts: vec![sprawl_advisor::hidden::Part { label: "Shadow copies and restore points", bytes: Some(2 << 30), note: "Old versions of files.".into() }],
    };
    pg.take_extra(Extra::Hidden(Some(h)));
    drawn(&mut pg, 1100.0, 760.0, true);
    assert!(pg.geo.list_content > plain, "the card's lines are in the list now");
}

#[test]
fn show_in_tree_asks_for_the_picked_findings_folder_and_only_when_it_has_one() {
    let s = Scratch::new("tree");
    let dir = s.file(r"Users\Ada\Stuff\a.bin", &[7u8; 64]).parent().unwrap().to_path_buf();
    let mut pg = page_on(&s, vec![green("elsewhere"), tip_at(dir)]);
    let node = pg.report.as_ref().unwrap().nodes[1].expect("the tip's folder is in the scan");
    assert!(pg.report.as_ref().unwrap().nodes[0].is_none());
    let (r0, r1) = (pg.pick_of(Row::Finding(0)).unwrap(), pg.pick_of(Row::Finding(1)).unwrap());
    pg.act(&Hit::Row(r0));
    pg.act(&Hit::ShowInTree);
    assert_eq!(pg.take_map(), None, "a finding with no place in the scan has nothing to show");
    pg.act(&Hit::Row(r1));
    pg.act(&Hit::ShowInTree);
    assert_eq!(pg.take_map(), Some(crate::tabs::MapAsk::Reveal(node)));
    assert_eq!(pg.take_map(), None, "taken once");
}

#[test]
fn the_details_offer_show_in_tree_and_the_growth_links_ask_for_the_map() {
    let s = Scratch::new("links");
    let dir = s.file(r"Users\Ada\Stuff\a.bin", &[7u8; 64]).parent().unwrap().to_path_buf();
    let mut pg = page_on(&s, vec![tip_at(dir)]);
    let r = pg.pick_of(Row::Finding(0)).unwrap();
    pg.act(&Hit::Row(r));
    for (w, h) in [(900.0, 560.0), (1100.0, 760.0)] {
        drawn(&mut pg, w, h, true);
        // the pane scrolls: at the end its last buttons are in view
        pg.side_scroll = (pg.geo.side_content - pg.geo.side.h).max(0.0);
        drawn(&mut pg, w, h, true);
        let b = hit_rect(&pg, &Hit::ShowInTree).expect("Show in Tree is in the details");
        assert!(pg.geo.side.contains(b.cx(), b.cy()) || b.y >= pg.geo.side.y - 1.0, "{b:?} in {:?}", pg.geo.side);
        assert!(b.right() <= pg.geo.side.right() + 0.5, "{w}: the button is not cut at the pane's edge");
    }
    for (hit, want) in [(Hit::GrowthHistory, crate::tabs::MapAsk::PlayHistory), (Hit::GrowthTide, crate::tabs::MapAsk::Tideline), (Hit::GrowthPaint, crate::tabs::MapAsk::PaintGrowth)] {
        pg.act(&hit);
        assert_eq!(pg.take_map(), Some(want));
    }
    // History's "Advisor > Growth" shows the Growth part
    Body::show_growth(&mut pg);
    assert_eq!(pg.entry, Entry::Growth);
}

#[test]
fn the_controls_take_one_line_and_two_rows_show_under_them_at_the_smallest_window() {
    // a list long enough to scroll, with Compressed offered and the plans and a search note open
    let many: Vec<Finding> = (0..8).map(|i| green(&format!("cache{i}"))).collect();
    for (w, h, scale) in [(900.0, 560.0, 1.0), (900.0, 560.0, 1.5), (1100.0, 760.0, 1.0), (1100.0, 760.0, 1.5)] {
        let mut pg = page(many.clone());
        pg.cl.borrow_mut().memory.compressed.push(Compressed { path: r"C:\x".into(), alg: "lzx".into(), when: 1, size: 10, saved: 4, partial: false });
        drawn_at(&mut pg, w, h, scale);
        let list = pg.geo.list;
        let (sort, show, more) = (pg.geo.sort_field, pg.geo.show_field, pg.geo.more_field);
        // one line: Sort and Show level in the list's header, not overlapping, inside it; More
        // (the two actions) beside Check again in the summary
        assert!(sort.w > 0.0 && show.w >= 40.0 && more.w > 0.0, "{w}x{h}@{scale}: Sort, Show and More are drawn");
        assert!((sort.cy() - show.cy()).abs() < 0.5, "{w}x{h}@{scale}: one line");
        assert!(sort.right() <= show.x && sort.x >= list.x && show.right() <= list.right() + 0.5, "{w}x{h}@{scale}: {sort:?} {show:?} in {list:?}");
        assert!(sort.bottom() <= list.y && show.bottom() <= list.y, "{w}x{h}@{scale}: in the header, above the rows");
        // the longest choices together (Recommended, Can clean now): neither field is cut short
        pg.act(&Hit::Show(Only::Runnable));
        drawn_at(&mut pg, w, h, scale);
        let (sort2, show2) = (pg.geo.sort_field, pg.geo.show_field);
        assert!(sort2.right() <= show2.x && show2.right() <= pg.geo.list.right() + 0.5 && show2.w >= 110.0, "{w}x{h}@{scale}: {sort2:?} {show2:?}");
        pg.act(&Hit::Show(Only::All));
        drawn_at(&mut pg, w, h, scale);
        let check = hit_rect(&pg, &Hit::Check).expect("Check again");
        assert!(more.right() <= check.x && more.x > 0.0 && (more.cy() - check.cy()).abs() < 1.0, "{w}x{h}@{scale}: More beside Check again");
        // the rows under them: two whole rows are in view without scrolling
        let whole = pg.geo.hits.iter().filter(|(r, h)| matches!(h, Hit::Row(_)) && r.y >= list.y - 0.5 && r.bottom() <= list.bottom() + 0.5).count();
        assert!(whole >= 2, "{w}x{h}@{scale}: {whole} whole rows in view of {list:?}");
    }
}

#[test]
fn the_dropdowns_lists_open_whole_inside_the_window_and_the_more_menu_runs_its_actions() {
    let mut pg = page(vec![green("a"), green("b")]);
    for (w, h) in [(900.0f32, 560.0f32), (1100.0, 760.0)] {
        for hit in [Hit::SortMenu, Hit::ShowMenu, Hit::MoreMenu] {
            drawn(&mut pg, w, h, true);
            pg.act(&hit);
            assert!(pg.dropdown_open());
            // drawn as the window draws it: over everything, in the window
            let mut gfx = Gfx::new();
            let mut bmp = mdshared_text::Bitmap::new(w as u32, h as u32);
            let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
            let (pal, ink) = (crate::look::palette(true, false), crate::look::ink(true));
            let view = crate::page::View { w, h, active: true, maximized: false, caret_on: false, bar_active: false };
            let f = Frame { view: &view, pal: &pal, ink: &ink, high_contrast: false, icon_face: false, tree: None, focused: true, whole: None, began: None, volumes: &[], scan_id: 0, scanning: false, filtered: false };
            Body::paint_menu(&mut pg, &mut p, w, h, &f);
            let b = Body::menu_bounds(&pg).expect("the open list has bounds");
            assert!(b.x >= -0.5 && b.y >= -0.5 && b.right() <= w + 0.5 && b.bottom() <= h + 0.5, "{w}x{h} {hit:?}: {b:?} is cut at the window");
            assert!(b.w > 0.0 && b.h > 0.0);
            pg.handle(&Event::Key(mdshared_ui::host::KeyPress { name: Some(KeyName::Escape), mods: Default::default(), text: None, repeat: false }));
            assert!(!pg.dropdown_open(), "Escape closes it");
        }
    }
    // More > Compare options runs the comparison (Down, Enter: the second action)
    drawn(&mut pg, 1100.0, 760.0, true);
    pg.act(&Hit::MoreMenu);
    for name in [KeyName::Down, KeyName::Down, KeyName::Enter] {
        pg.handle(&Event::Key(mdshared_ui::host::KeyPress { name: Some(name), mods: Default::default(), text: None, repeat: false }));
    }
    assert!(pg.goal_options, "{:?}", pg.note);
    // and its first action starts the search, the same list then offering Stop
    pg.goal_options = false;
    let s = dupes_scratch();
    let mut on = page_on(&s, vec![green("keep")]);
    on.picture = false;
    on.dupes_limits = || (1 << 20, 1 << 30);
    drawn(&mut on, 1100.0, 760.0, true);
    on.act(&Hit::MoreMenu);
    for name in [KeyName::Down, KeyName::Enter] {
        on.handle(&Event::Key(mdshared_ui::host::KeyPress { name: Some(name), mods: Default::default(), text: None, repeat: false }));
    }
    // (Down from the placeholder lands on the first action)
    assert!(on.dupes.is_some(), "Find duplicate files ran");
    drawn(&mut on, 1100.0, 760.0, true);
    assert!(hit_rect(&on, &Hit::StopDupes).is_some(), "while it runs the list offers Stop");
    assert_eq!(on.more_dd.options()[0].1, "Stop looking for duplicates");
    on.act(&Hit::StopDupes);
    assert!(on.dupes.as_ref().unwrap().stop.load(Ordering::Relaxed));
    wait_for_dupes(&mut on);
}

#[test]
fn a_pick_in_a_dropdown_swallows_the_second_press_of_a_double_click() {
    let mut pg = page(vec![green("a"), green("b")]);
    drawn(&mut pg, 1100.0, 760.0, true);
    pg.act(&Hit::ShowMenu);
    for name in [KeyName::Down, KeyName::Enter] {
        pg.handle(&Event::Key(mdshared_ui::host::KeyPress { name: Some(name), mods: Default::default(), text: None, repeat: false }));
    }
    assert_eq!(pg.only, Only::Runnable);
    drawn(&mut pg, 1100.0, 760.0, true);
    let tick = hit_rect(&pg, &Hit::Tick(k(&pg, 0))).expect("a tick");
    pg.handle(&Event::Press { x: tick.cx(), y: tick.cy(), button: Button::Left, clicks: 2 });
    assert!(pg.held().is_none(), "the rest of the double-click that chose lands on nothing");
}

#[test]
fn growth_that_arrives_under_a_review_or_a_press_waits_and_changes_neither_the_ticks_nor_the_review() {
    let s = Scratch::new("growth-wait");
    s.file("big/a.bin", &vec![1u8; 4096]);
    let mut pg = page_on(&s, vec![green("keep")]);
    pg.visible = true;
    pg.cl.borrow_mut().cleanup.no_ticks(1);
    let t = pg.analysed.clone().unwrap();
    let node = sprawl_advisor::find_path(&t, &s.0.join("big")).unwrap();
    let growth = || sprawl_advisor::growth::Growth {
        since: Some(SystemTime::now() - Duration::from_secs(9 * 86_400)),
        grew: vec![sprawl_advisor::growth::Grower { node, delta: 2 << 30, moved: 0, why: vec![] }],
        ..Default::default()
    };
    let (tx, rx) = channel();
    pg.extras = Some(Extras { progress: Progress::new(), rx, gen: 1, held: Vec::new() });
    let k0 = k(&pg, 0);
    pg.act(&Hit::Tick(k0.clone()));
    pg.act(&Hit::Review);
    assert!(pg.sheet_open());
    tx.send(Extra::Growth(Some(growth()))).unwrap();
    assert!(!pg.poll_extras(), "waits for the review");
    assert!(pg.sheet_open() && ticked(&pg).contains(&k0), "the review and the tick are as they were");
    assert_eq!(pg.report.as_ref().unwrap().findings.len(), 1);
    // a hidden-space answer has no such effect and is taken at once
    tx.send(Extra::Hidden(None)).unwrap();
    pg.poll_extras();
    // the review closed: it joins, and the user's tick stays
    pg.act(&Hit::Flow(FlowHit::Back));
    assert!(pg.poll_extras());
    assert_eq!(pg.report.as_ref().unwrap().findings.len(), 2, "the growth finding joined");
    assert!(ticked(&pg).contains(&k0), "the tick stayed");
}

#[test]
fn a_probably_n_copies_tip_is_not_ticked_on_a_second_click() {
    let s = Scratch::new("likely");
    let dir = s.file(r"Users\Ada\Stuff\a.bin", &[7u8; 64]).parent().unwrap().to_path_buf();
    let mut likely = tip_at(dir);
    likely.source = Source::Rule(sprawl_advisor::dupes::LIKELY.into());
    let pg = page_on(&s, vec![likely]);
    assert!(!pg.may_tick_anyway(0));
}

#[test]
fn a_second_click_that_sorts_the_row_again_swallows_the_rest_of_a_double_click() {
    let s = Scratch::new("jump");
    let dir = s.file(r"Users\Ada\Stuff\a.bin", &[7u8; 64]).parent().unwrap().to_path_buf();
    let mut pg = page_on(&s, vec![tip_at(dir)]);
    let k0 = k(&pg, 0);
    pg.act(&Hit::TickAnyway(k0.clone()));
    pg.cl.borrow_mut().flow.rows_moved = false;
    pg.act(&Hit::TickAnyway(k0));
    assert!(pg.cl.borrow_mut().flow.row_press(2), "a double-click's next press lands on nothing");
}

#[test]
fn advisor_opens_ask_and_receives_a_reply_without_a_provider() {
    let mut pg = page(vec![]);
    assert!(!pg.ask);
    pg.act(&Hit::PaneAsk);
    assert!(pg.ask);
    let (tx, _) = pg.ai.fixture(pg.report.as_ref().unwrap().tree);
    tx.send(crate::ask_ai::Message::Event(sprawl_advisor::llm::agent::ChatEvent::Reply("The folder contains a cache.".into()))).unwrap();
    assert!(pg.poll_ai());
    assert_eq!(pg.ai.log.last().unwrap().1, "The folder contains a cache.");
    drawn(&mut pg, 1360.0, 860.0, true);
    pg.act(&Hit::PaneDetails);
    assert!(!pg.ask);
}

#[test]
fn ai_suggestions_leave_out_tools_held_back_in_the_app() {
    let mut held = finding("held-tool", Risk::Amber, Action::Tool { command: "fixture.exe".into() });
    // Git's repository cleanup can pass the ordinary tick gate outside the current profile.
    held.source = Source::Rule(sprawl_advisor::devgit::GIT_GC.into());
    let mut pg = page(vec![green("safe-cache"), held]);
    pg.ai_finding_keys = vec![k(&pg, 0), k(&pg, 1)];
    assert!(pg.tickable(0) && pg.tickable(1), "both findings pass the ordinary tick gate");
    let suggested = vec!["finding/0".into(), "finding/1".into()];
    assert_eq!(pg.suggested_tick_keys(&suggested, |_| false), pg.ai_finding_keys);
    let keys = pg.suggested_tick_keys(&suggested, |f| matches!(f.action, Some(Action::Tool { .. })));
    assert_eq!(keys, vec![k(&pg, 0)]);
}

#[test]
fn find_more_installs_current_model_findings_without_ticking_them() {
    use sprawl_advisor::llm::agent::AiRun;
    let mut pg = page(vec![cache()]);
    let mut model = green("model");
    model.path = pg.analysed.as_ref().unwrap().root_path.clone();
    model.source = Source::Model("fixture".into());
    let (tx, _) = pg.ai.fixture(pg.report.as_ref().unwrap().tree);
    tx.send(crate::ask_ai::Message::Found(Box::new(Ok(AiRun {
        findings: vec![model.clone()], model: "Fixture".into(), ..AiRun::default()
    })))).unwrap();
    assert!(pg.poll_ai());
    assert_eq!(pg.report.as_ref().unwrap().findings.len(), 2);
    assert_eq!(pg.report.as_ref().unwrap().findings[1].source, model.source);
    assert!(ticked(&pg).is_empty());
    assert!(pg.ai.log.last().unwrap().1.contains("1 finding"));
}

#[test]
fn a_legacy_find_more_file_is_rechecked_before_joining_the_new_report() {
    use serde_json::json;
    let disk = Scratch::new("saved-more");
    let path = |folder: &str, bytes: usize| {
        disk.file(&format!("{folder}\\a.bin"), &vec![1; bytes]).parent().unwrap().to_owned()
    };
    let (same, grown, kept, known) = (path("same", 4096), path("grown", 4097), path("kept", 4096), path("known", 4096));
    let mut rule = green("known");
    rule.path = known.clone();
    let mut pg = page_on(&disk, vec![rule]);
    let tree = pg.whole.clone().unwrap();
    let now = SystemTime::now();
    let when = now.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
    let claim = |p: &Path| json!({
        "path": p, "bytes": 4096, "title": "Fixture cache", "risk": "green", "remedy": "delete",
        "evidence": ["Regenerable output"], "confidence": 0.9, "command": "untrusted.exe",
    });
    let data = json!({
        "when": when, "model": "Fixture", "summary": "These files are build output.",
        "with_tools": true, "turns": 2, "usage": "24 tokens", "claims": [
            claim(&same), claim(&grown), claim(&kept), claim(&known), claim(&disk.0.join("gone")),
        ],
    });
    let file = disk.0.join("legacy.json");
    std::fs::write(&file, data.to_string()).unwrap();
    let mut memory = Memory::fresh();
    memory.decide(&kept, "Keep this", sprawl_advisor::memory::Verdict::Keep);
    pg.cl.borrow_mut().memory = memory.clone();
    let mut base = pg.report.take().unwrap();
    assert!(ai::saved::load_file(&file, &tree, &base.findings, &memory, now + Duration::from_secs(31 * 86_400)).is_none());
    let saved = ai::saved::load_file(&file, &tree, &base.findings, &memory, now).unwrap();
    assert_eq!(saved.findings.iter().map(|f| &f.path).collect::<Vec<_>>(), [&same]);
    assert_eq!(saved.findings[0].risk, Risk::Orange);
    assert_ne!(saved.findings[0].command.as_deref(), Some("untrusted.exe"));

    // A previously ticked model finding must be picked again when replayed.
    pg.cl.borrow_mut().cleanup.keep_ticks(HashSet::from([key(&same)]), base.tree);
    base.tree += 1;
    arrives_with_saved(&mut pg, (None, Some(base), memory.rules_gen, Some(saved)));
    assert!(pg.poll_analysis());
    assert_eq!(pg.report.as_ref().unwrap().findings.last().unwrap().path, same);
    assert!(ticked(&pg).is_empty() && !pg.sheet_open());
    let summary = pg.saved_more.as_deref().unwrap();
    assert!(summary.contains("1 finding") && summary.contains("4 saved claims") && summary.contains("24 tokens"));
}

#[test]
fn finding_details_show_only_the_completed_reply_for_that_finding() {
    use sprawl_advisor::llm::agent::ChatEvent;
    use crate::ask_ai::Message;
    let mut pg = page(vec![green("first"), green("second")]);
    let first = k(&pg, 0);
    let second = k(&pg, 1);
    pg.act(&Hit::Row(Pick::Finding(second.clone())));
    drawn(&mut pg, 1360.0, 860.0, false);
    let other_height = pg.geo.side_content;
    let (tx, _) = pg.ai.fixture_for(pg.report.as_ref().unwrap().tree, Some(first.clone()));
    tx.send(Message::Event(ChatEvent::Partial("Streaming".into()))).unwrap();
    pg.poll_ai();
    assert!(pg.ai.row_reply(&first).is_none());
    tx.send(Message::Event(ChatEvent::Reply("This folder holds cached build results.".into()))).unwrap();
    pg.poll_ai();
    drawn(&mut pg, 1360.0, 860.0, false);
    assert_eq!(pg.geo.side_content, other_height);
    assert!(pg.ai.row_reply(&second).is_none());
    pg.act(&Hit::Row(Pick::Finding(first)));
    drawn(&mut pg, 1360.0, 860.0, false);
    assert!(pg.geo.side_content > other_height);
    pg.ai.invalidate(None);
    drawn(&mut pg, 1360.0, 860.0, false);
    assert_eq!(pg.geo.side_content, other_height);
}

/// A page over `names`, each a folder of the counted scan (4096 bytes each), with a test's world
/// (no Keep list of the machine's), the Recycle Bin setting off: the fixture, the page, the
/// findings.
fn counted_page(tag: &str, names: &[&str]) -> (std::path::PathBuf, AdvisorPage, Vec<Finding>, crate::TestCleanup) {
    let (dir, scanned, items, cleanup) = crate::clean_flow::tests::counted_scan(tag, names);
    let found: Vec<Finding> = items.iter().map(|p| {
        let mut f = green("x");
        f.path = p.clone();
        f.title = p.file_name().unwrap().to_string_lossy().into_owned();
        f
    }).collect();
    let mut pg = page(found.clone());
    pg.whole = Some(scanned.clone());
    pg.analysed = Some(scanned);
    {
        let mut cl = pg.cl.borrow_mut();
        cl.recycle_on = false;
        cl.test_world = Some(Rc::new(crate::clean_flow::tests::Fake::default()));
    }
    (dir, pg, found, cleanup)
}

/// What `f` shows on the Advisor now.
fn figure(pg: &AdvisorPage, f: &Finding) -> (u64, bool) {
    pg.cl.borrow().cleanup.review_size(f, false)
}

/// Round 2 on PR 36 (item 2): a count owed while one goes, with the ticks bound to the Advisor's
/// report, is made for it: kept owed while no report is on show (a filter over the scan), and
/// made on the window's next draw or event (not only on a worker's wake); what was ticked
/// meanwhile is counted then.
#[test]
fn a_count_owed_for_the_advisors_report_is_kept_and_made_on_its_next_draw() {
    // in folders of their own: neither bears on what the other takes (each count holds when the
    // other is ticked)
    let (dir, mut pg, f, _cleanup) = counted_page("owed", &["p\\a", "q\\b"]);
    // drawn once: the ticks bound to the report (a picture's page: nothing counted by itself),
    // then a window's page (it counts)
    pg.bind_shown();
    pg.picture = false;
    pg.act(&Hit::Tick(k(&pg, 0)));
    let measure = |pg: &AdvisorPage| {
        let world = pg.world();
        let cl = pg.cl.clone();
        let mut cl = cl.borrow_mut();
        let cl = &mut *cl;
        let a = pg.active_with(cl.recycle_on).unwrap();
        clean_flow::measure(&mut cl.cleanup, &a, &cl.memory, &*world);
    };
    measure(&pg);
    assert!(pg.cl.borrow().cleanup.is_measuring());
    // b ticked while a is counted, and its count asked for: owed
    pg.act(&Hit::Tick(k(&pg, 1)));
    measure(&pg);
    // a filter comes on: no report on show; the first count ends, and what is owed stays owed
    pg.blocked = Some(WHY_FILTER);
    for _ in 0..1000 {
        pg.background_poll();
        if !pg.cl.borrow().cleanup.is_measuring() && pg.cl.borrow().flow.recount_owed {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(pg.cl.borrow().flow.recount_owed, "owed while there is no report to make it for");
    assert_eq!(figure(&pg, &f[0]), (4096, false));
    assert!(figure(&pg, &f[1]).1, "not counted yet");
    // the filter goes: the next draw makes it
    pg.blocked = None;
    let (pal, ink) = (crate::look::palette(true, false), crate::look::ink(true));
    let view = crate::page::View { w: 900.0, h: 560.0, active: true, maximized: false, caret_on: false, bar_active: false };
    let whole = pg.whole.clone();
    let fr = Frame { view: &view, pal: &pal, ink: &ink, high_contrast: false, icon_face: false, tree: whole.as_ref(), focused: true, whole: whole.as_ref(), began: pg.began, volumes: &[], scan_id: 0, scanning: false, filtered: false };
    pg.settle_shown(&fr);
    assert!(!pg.cl.borrow().flow.recount_owed && pg.cl.borrow().cleanup.is_measuring(), "made on the draw");
    for _ in 0..1000 {
        pg.cl.borrow_mut().poll_flow();
        if !pg.cl.borrow().cleanup.is_measuring() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(figure(&pg, &f[1]), (4096, false), "counted by the owed count");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Round 3 on PR 36 (C): a picture's run reads nothing of the disk for its figures: a count owed
/// for its report isn't made, and is let go.
#[test]
fn a_pictures_advisor_makes_no_owed_count() {
    let (dir, mut pg, _, _cleanup) = counted_page("owed-picture", &["a"]);
    pg.bind_shown();
    pg.act(&Hit::Tick(k(&pg, 0)));
    pg.cl.borrow_mut().flow.recount_owed = true;
    pg.background_poll();
    assert!(!pg.cl.borrow().flow.recount_owed && !pg.cl.borrow().cleanup.is_measuring());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Round 2 on PR 36 (item 1): the Advisor counts its report's "up to" items when it binds the
/// ticks to it. Round 3 (A): bound back to it after a visit to the Cleaners tab (whose read took
/// the ticks), its counts come back with it, with no count. A picture's page counts nothing.
#[test]
fn the_advisor_takes_its_counts_back_when_its_ticks_come_back_from_cleaners() {
    let (dir, mut pg, f, _cleanup) = counted_page("rebind", &["a"]);
    let settle = |pg: &mut AdvisorPage| {
        for _ in 0..1000 {
            pg.cl.borrow_mut().poll_flow();
            if !pg.cl.borrow().cleanup.is_measuring() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the count didn't end");
    };
    // a picture's page: nothing counted
    pg.ticks_owed = true;
    pg.bind_shown();
    assert!(!pg.cl.borrow().cleanup.is_measuring() && figure(&pg, &f[0]).1);
    // a window's page: counted as the ticks are bound to the report
    pg.picture = false;
    pg.ticks_owed = true;
    pg.bind_shown();
    assert!(pg.cl.borrow().cleanup.is_measuring());
    settle(&mut pg);
    assert_eq!(figure(&pg, &f[0]), (4096, false));
    // the Cleaners tab's read took the ticks: its own figures show meanwhile
    let other = tree();
    pg.cl.borrow_mut().cleanup.bind(Some(sprawl_shell::cleanup_logic::SelectionContext::new(&other, vec![], vec![], vec![])));
    assert!(figure(&pg, &f[0]).1);
    // the Advisor draws again: bound back to its report, its counts come back with it (round 3:
    // the same exact figure in this very frame, and no count)
    pg.bind_shown();
    assert_eq!(figure(&pg, &f[0]), (4096, false), "the same figure in the same frame");
    assert!(!pg.cl.borrow().cleanup.is_measuring(), "nothing counted again");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- Remembered: Keep it, Not now, Undo, learning, preferences ------------------------------

/// A folder of the test's own with `names` in it (a Keep checks that its path is there), by
/// its long path, as a scan names it: temp_dir() can be an 8.3 short name (a CI runner's is
/// `C:\Users\RUNNER~1\AppData\Local\Temp`), which a Keep (resolved the long way) never matches
/// and which reads as another account's folder beside `C:\Users\runneradmin`.
fn kept_dir(tag: &str, names: &[&str]) -> (PathBuf, crate::TestCleanup) {
    let mut d = std::env::temp_dir().join(format!("sprawl-adv-keep-{tag}-{}", std::process::id()));
    let cleanup = crate::TestCleanup::isolate(&mut d);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let d = sprawl_core::canonical_root(&d);
    for n in names {
        std::fs::create_dir_all(d.join(n)).unwrap();
    }
    (d, cleanup)
}

/// A green finding at `path` (a folder that exists).
fn at(path: &Path) -> Finding {
    let mut f = green(&path.file_name().unwrap().to_string_lossy());
    f.path = path.to_path_buf();
    f.set_action(Action::Clear { days: 0 }, false);
    f
}

/// A page of a window that writes its memory through `sink` at once (not a picture's), whose
/// memory was read, over `findings`; a report it makes reads nothing of the machine.
fn deciding(findings: Vec<Finding>, sink: crate::cleaners_page::Sink) -> AdvisorPage {
    let mut cl = CleanersPage::with_policy(Policy { persist: true, profile: true }).wired(None, Some(sink), None).unread();
    cl.inline = true;
    cl.take_memory(Some(Ok(Memory::fresh())));
    cl.policy.profile = false;
    let mut pg = AdvisorPage::new(Rc::new(RefCell::new(cl)));
    pg.visible = true;
    let t = tree();
    pg.whole = Some(t.clone());
    pg.analysed = Some(t);
    pg.began = Some(SystemTime::now());
    install(&mut pg, report(findings, vec![]));
    pg
}

/// A writer that keeps what it was asked to write and gives back mine, or fails.
fn recording(fail: bool) -> (crate::cleaners_page::Sink, crate::cleaners_page::tests::Saved) {
    let saved: crate::cleaners_page::tests::Saved = Default::default();
    let s = saved.clone();
    (
        Arc::new(move |mine: &Memory, base: &Memory| {
            s.lock().unwrap().push((mine.clone(), base.clone()));
            if fail { Err("the disk is full".into()) } else { Ok(mine.clone()) }
        }),
        saved,
    )
}

fn kept_keys(pg: &AdvisorPage) -> Vec<String> {
    pg.cl.borrow().memory.kept_paths().iter().map(|p| key(p)).collect()
}

/// Keep it on the picked finding is written before anything else happens (a clean-up or a
/// Delete reads the Keep list from disk before each item); then the finding leaves the list,
/// its tick with it, and is listed as hidden by a choice.
#[test]
fn a_keep_is_saved_before_the_finding_leaves_and_its_tick_goes() {
    let (d, _cleanup) = kept_dir("keep", &["a", "b"]);
    let (sink, saved) = recording(false);
    let mut pg = deciding(vec![at(&d.join("a")), at(&d.join("b"))], sink);
    let k0 = k(&pg, 0);
    pg.act(&Hit::Tick(k0.clone()));
    assert!(ticked(&pg).contains(&k0));
    pg.act(&Hit::Row(Pick::Finding(k0.clone())));
    pg.act(&Hit::Keep);
    let want = key(&sprawl_advisor::memory::keep_path(&d.join("a")).unwrap());
    // written at once, on this thread, with the Keep in it
    let s = saved.lock().unwrap().clone();
    assert_eq!(s.len(), 1, "saved before the press returned");
    assert!(s[0].0.kept_paths().iter().any(|p| key(p) == want));
    assert_eq!(kept_keys(&pg), vec![want]);
    let r = pg.report.as_ref().unwrap();
    assert_eq!(r.findings.len(), 1);
    assert_eq!(key(&r.findings[0].path), key(&d.join("b")));
    assert!(matches!(r.kept.as_slice(), [(f, sprawl_advisor::memory::Verdict::Keep)] if key(&f.path) == k0));
    assert!(!ticked(&pg).contains(&k0), "its tick went with it");
    assert!(pg.sel.is_none() && pg.sections().iter().all(|s| !s.rows.contains(&Row::Finding(1))));
    let _ = std::fs::remove_dir_all(&d);
}

/// Tick the safe ones, then Keep one of them: the ticks left are still Sprawl's, so the next
/// report starts with none (Sprawl never ticks a delete by itself), not with them carried over
/// as if the user had ticked them.
#[test]
fn a_keep_on_one_of_sprawls_ticks_leaves_the_next_report_unticked() {
    let (d, _cleanup) = kept_dir("auto", &["a", "b", "c"]);
    let (sink, _) = recording(false);
    let mut pg = deciding(vec![at(&d.join("a")), at(&d.join("b")), at(&d.join("c"))], sink);
    pg.act(&Hit::TickSafe);
    assert_eq!(ticked(&pg).len(), 3, "Sprawl's choice");
    pg.act(&Hit::Row(Pick::Finding(k(&pg, 0))));
    pg.act(&Hit::Keep);
    assert_eq!(ticked(&pg).len(), 2);
    assert!(pg.cl.borrow().cleanup.auto(), "the ticks left are still Sprawl's");
    // a new report (a scan again) with the two left in it
    let rules = pg.cl.borrow().memory.rules_gen;
    arrives(&mut pg, (None, Some(report(vec![at(&d.join("b")), at(&d.join("c"))], vec![])), rules));
    assert!(pg.poll_analysis());
    assert!(ticked(&pg).is_empty(), "nothing ticked that the user didn't tick");
    let _ = std::fs::remove_dir_all(&d);
}

/// A Keep that can't be written changes nothing: the memory is as it was, the finding stays,
/// and the page says why.
#[test]
fn a_keep_that_cant_be_saved_changes_nothing() {
    let (d, _cleanup) = kept_dir("unsaved", &["a"]);
    let (sink, _) = recording(true);
    let mut pg = deciding(vec![at(&d.join("a"))], sink);
    let k0 = k(&pg, 0);
    pg.act(&Hit::Row(Pick::Finding(k0)));
    pg.act(&Hit::Keep);
    assert!(kept_keys(&pg).is_empty() && pg.cl.borrow().memory.decisions.is_empty());
    assert_eq!(pg.report.as_ref().unwrap().findings.len(), 1);
    assert!(pg.note.as_deref().is_some_and(|n| n.starts_with("Couldn't save what the advisor remembers: the disk is full")), "{:?}", pg.note);
    let _ = std::fs::remove_dir_all(&d);
}

/// Not now hides the finding for 30 days and keeps nothing; I still use this is a Keep.
#[test]
fn not_now_hides_and_i_still_use_this_keeps() {
    let (d, _cleanup) = kept_dir("later", &["a", "b"]);
    let (sink, _) = recording(false);
    let mut pg = deciding(vec![at(&d.join("a")), at(&d.join("b"))], sink);
    pg.act(&Hit::Row(Pick::Finding(k(&pg, 0))));
    pg.act(&Hit::Later);
    assert!(kept_keys(&pg).is_empty());
    assert!(pg.cl.borrow().memory.hides(&d.join("a")).is_some());
    pg.act(&Hit::Row(Pick::Finding(k(&pg, 0))));
    pg.act(&Hit::StillUse);
    assert_eq!(kept_keys(&pg).len(), 1);
    assert!(pg.report.as_ref().unwrap().findings.is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

/// No decision while a clean-up runs (its ticks stay as they are), nor in a run that writes
/// nothing of the user's: each says why.
#[test]
fn decisions_wait_for_a_clean_up_and_a_sealed_run_makes_none() {
    let (d, _cleanup) = kept_dir("frozen", &["a"]);
    let (sink, saved) = recording(false);
    let mut pg = deciding(vec![at(&d.join("a"))], sink);
    pg.act(&Hit::Row(Pick::Finding(k(&pg, 0))));
    start_empty_run(&pg);
    pg.act(&Hit::Keep);
    assert_eq!(pg.note.as_deref(), Some(WHY_RUNNING));
    assert!(saved.lock().unwrap().is_empty() && kept_keys(&pg).is_empty());
    let mut pg = deciding(vec![at(&d.join("a"))], recording(false).0);
    pg.cl.borrow_mut().policy.persist = false;
    pg.act(&Hit::Row(Pick::Finding(k(&pg, 0))));
    pg.act(&Hit::Keep);
    assert_eq!(pg.note.as_deref(), Some(WHY_SEALED_WRITES));
    assert!(kept_keys(&pg).is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

/// Undo of a Keep: the Keep goes and the rules owe a check. Review and Clean up just this are
/// held by the page itself (1.0.16's `owed_before_cleaning`) before anything else looks at the
/// ticks: even with nothing ticked (where the review alone would open nothing and start nothing)
/// the press starts the check and says so; once the check is under way, another press doesn't
/// start a second one, and nothing opens.
#[test]
fn undo_owes_a_check_before_any_review() {
    let (d, _cleanup) = kept_dir("undo", &["a", "b"]);
    let (sink, _) = recording(false);
    let mut pg = deciding(vec![at(&d.join("a")), at(&d.join("b"))], sink);
    let k0 = k(&pg, 0);
    pg.act(&Hit::Row(Pick::Finding(k0.clone())));
    pg.act(&Hit::Keep);
    pg.act(&Hit::Rail(Entry::Remembered));
    pg.act(&Hit::Undo(k0));
    assert!(kept_keys(&pg).is_empty());
    assert!(pg.cl.borrow().memory.check_owed());
    assert_eq!(pg.note.as_deref(), Some(sprawl_shell::remembered::UNDONE));
    // still in Remembered: no check yet
    assert!(!pg.recheck_if_owed() && !pg.analysing());
    // Review with nothing ticked: held by the page, the check starts, the list is shown
    assert!(ticked(&pg).is_empty());
    pg.act(&Hit::Review);
    assert!(!pg.sheet_open());
    assert_eq!(pg.note.as_deref(), Some(crate::clean_flow::OWED));
    assert!(pg.analysing() && pg.entry == Entry::All);
    // Clean up just this on the row left, while the check runs: held, said, nothing opens
    pg.note = None;
    pg.sel = Some(Pick::Finding(k(&pg, 0)));
    pg.act(&Hit::CleanOne);
    assert!(!pg.sheet_open() && pg.cl.borrow().cleanup.single().is_none());
    assert_eq!(pg.note.as_deref(), Some(crate::clean_flow::OWED));
    // once a check is under way for this change, leaving does not start another
    assert!(!pg.recheck_if_owed());
    let _ = std::fs::remove_dir_all(&d);
}

/// Undo on a row acts once, on the row's own decision: with a Keep on a folder above it made
/// since (in Settings), a double-click on the row's Undo takes the row's Keep only, and the
/// folder's Keep stays, whichever comes first in the memory; the row leaves the list and the
/// rest of the double-click acts on nothing.
#[test]
fn a_double_click_on_undo_takes_the_rows_own_decision_only() {
    let (d, _cleanup) = kept_dir("undo-parent", &["p\\x", "p\\y"]);
    let (sink, _) = recording(false);
    let mut pg = deciding(vec![at(&d.join("p").join("x")), at(&d.join("p").join("y"))], sink);
    let (kx, ky) = (k(&pg, 0), k(&pg, 1));
    for kk in [&kx, &ky] {
        pg.act(&Hit::Row(Pick::Finding(kk.clone())));
        pg.act(&Hit::Keep);
    }
    // the folder above them kept in Settings, and listed first in the memory
    let parent = sprawl_advisor::memory::keep_path(&d.join("p")).unwrap();
    {
        let mut cl = pg.cl.borrow_mut();
        cl.memory.decide(&parent, "p", sprawl_advisor::memory::Verdict::Keep);
        cl.memory.decisions.rotate_right(1);
    }
    pg.act(&Hit::Rail(Entry::Remembered));
    assert_eq!(pg.kept_rows().len(), 2);
    pg.cl.borrow_mut().flow.rows_moved = false;
    pg.act(&Hit::Undo(kx.clone()));
    let kept = kept_keys(&pg);
    assert!(kept.contains(&key(&parent)), "the folder's Keep stays: {kept:?}");
    assert!(!kept.iter().any(|p| *p == key(&sprawl_advisor::memory::keep_path(&d.join("p").join("x")).unwrap())), "the row's own Keep went");
    assert_eq!(pg.kept_rows().iter().map(|r| r.0.clone()).collect::<Vec<_>>(), vec![ky.clone()], "the row left the list");
    assert!(pg.cl.borrow().flow.rows_moved, "the rest of the double-click acts on nothing");
    // its second press, had it reached the row: nothing left to take
    pg.act(&Hit::Undo(kx));
    assert!(kept_keys(&pg).contains(&key(&parent)), "still kept");
    assert_eq!(kept_keys(&pg).len(), 2);
    let _ = std::fs::remove_dir_all(&d);
}

/// A row hidden only by a Keep on a folder above it (no decision of its own): its Undo takes
/// that Keep, as 1.0.16's does, once.
#[test]
fn undo_on_a_row_hidden_by_a_folders_keep_takes_that_keep() {
    let (d, _cleanup) = kept_dir("undo-folder", &["p\\x"]);
    let (sink, _) = recording(false);
    let mut pg = deciding(vec![at(&d.join("p").join("x"))], sink);
    let parent = sprawl_advisor::memory::keep_path(&d.join("p")).unwrap();
    pg.cl.borrow_mut().memory.decide(&parent, "p", sprawl_advisor::memory::Verdict::Keep);
    let mut r = pg.report.take().unwrap();
    let f = r.findings.remove(0);
    r.kept.push((f.clone(), sprawl_advisor::memory::Verdict::Keep));
    install(&mut pg, r);
    pg.act(&Hit::Undo(key(&f.path)));
    assert!(kept_keys(&pg).is_empty() && pg.cl.borrow().memory.check_owed());
    assert!(pg.kept_rows().is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

/// Leaving Remembered with the rules changed there starts the check they owe, once.
#[test]
fn leaving_remembered_starts_the_check_owed() {
    let (sink, _) = recording(false);
    let mut pg = deciding(vec![cache()], sink);
    pg.act(&Hit::Rail(Entry::Remembered));
    pg.cl.borrow_mut().memory.rules_changed();
    assert!(!pg.recheck_if_owed());
    pg.act(&Hit::Rail(Entry::All));
    assert!(pg.recheck_if_owed() && pg.analysing());
}

/// Forget learning is asked first: No forgets nothing; yes resets what was learned and keeps
/// the decisions.
#[test]
fn forget_learning_is_asked_first() {
    let (d, _cleanup) = kept_dir("learn", &["a"]);
    let (sink, saved) = recording(false);
    let mut pg = deciding(vec![at(&d.join("a"))], sink);
    pg.act(&Hit::Row(Pick::Finding(k(&pg, 0))));
    pg.act(&Hit::Keep);
    assert!(!pg.cl.borrow().memory.learning.rules.is_empty(), "the Keep was learned as a skip");
    fn no(_: Option<isize>, t: &str, _: &str, b: &str) -> bool {
        assert_eq!((t, b), ("Forget learned preferences?", "Forget learning"));
        false
    }
    fn yes(_: Option<isize>, _: &str, _: &str, _: &str) -> bool {
        true
    }
    pg.question = no;
    pg.act(&Hit::ForgetLearning);
    assert!(!pg.cl.borrow().memory.learning.rules.is_empty());
    pg.question = yes;
    let before = saved.lock().unwrap().len();
    pg.act(&Hit::ForgetLearning);
    assert_eq!(pg.cl.borrow().memory.learning, Default::default());
    assert_eq!(kept_keys(&pg).len(), 1, "decisions stay");
    assert!(saved.lock().unwrap().len() > before);
    let _ = std::fs::remove_dir_all(&d);
}

/// Manage this Steam library myself: only under a library's common folder.
#[test]
fn a_steam_library_is_managed_only_from_one_of_its_games() {
    let (sink, _) = recording(false);
    let mut game = cache();
    game.path = PathBuf::from(r"D:\SteamLibrary\steamapps\common\Game\shadercache");
    let mut pg = deciding(vec![game, cache()], sink);
    pg.act(&Hit::Row(Pick::Finding(k(&pg, 1))));
    pg.act(&Hit::ManageLibrary);
    assert!(pg.cl.borrow().memory.learning.managed_libraries.is_empty());
    pg.act(&Hit::Row(Pick::Finding(k(&pg, 0))));
    pg.act(&Hit::ManageLibrary);
    assert_eq!(pg.cl.borrow().memory.learning.managed_libraries, vec![PathBuf::from(r"D:\SteamLibrary\steamapps\common")]);
}

/// Remember a preference from the box; Forget a preference or a label only while the row is
/// still the one pressed.
#[test]
fn preferences_and_labels_are_remembered_and_forgotten_by_what_they_say() {
    let (sink, _) = recording(false);
    let mut pg = deciding(vec![cache()], sink);
    pg.pref.field_mut().set_text("I still play my Steam games");
    pg.act(&Hit::PrefAdd);
    assert_eq!(pg.cl.borrow().memory.prefs.len(), 1);
    assert_eq!(pg.pref.text(), "", "the box is emptied");
    pg.pref.field_mut().set_text("no");
    pg.act(&Hit::PrefAdd);
    assert_eq!(pg.note.as_deref(), Some("Not added: too short."));
    pg.act(&Hit::ForgetPref(0, "something else".into()));
    assert_eq!(pg.cl.borrow().memory.prefs.len(), 1, "another row's words: nothing");
    pg.act(&Hit::ForgetPref(0, "I still play my Steam games".into()));
    assert!(pg.cl.borrow().memory.prefs.is_empty());
    pg.cl.borrow_mut().memory.add_label(r"C:\Data\Old", "old work", sprawl_advisor::memory::From::You).unwrap();
    pg.act(&Hit::ForgetLabel(0, r"C:\Data\Other".into()));
    assert_eq!(pg.cl.borrow().memory.labels.len(), 1);
    pg.act(&Hit::ForgetLabel(0, r"C:\Data\Old".into()));
    assert!(pg.cl.borrow().memory.labels.is_empty() && pg.cl.borrow().memory.check_owed());
}

/// One box has the keyboard at a time: a press on the goal box takes it from the preference
/// box, and the other way round.
#[test]
fn the_goal_box_and_the_preference_box_take_the_keyboard_from_each_other() {
    let (sink, _) = recording(false);
    let mut pg = deciding(vec![cache()], sink);
    pg.act(&Hit::Pref);
    assert!(pg.pref_focused && !pg.goal_focused);
    pg.act(&Hit::Goal);
    assert!(pg.goal_focused && !pg.pref_focused, "the goal box has it alone");
    pg.act(&Hit::Pref);
    assert!(pg.pref_focused && !pg.goal_focused);
}

/// A held Enter in the preference box remembers it once: its repeats add nothing.
#[test]
fn a_held_enter_in_the_preference_box_adds_once() {
    let (sink, _) = recording(false);
    let mut pg = deciding(vec![cache()], sink);
    pg.act(&Hit::Pref);
    let enter = |repeat: bool| Event::Key(mdshared_ui::host::KeyPress { name: Some(KeyName::Enter), mods: Default::default(), text: None, repeat });
    pg.pref.field_mut().set_text("I still play my Steam games");
    assert!(pg.handle(&enter(true)).2, "a repeat is the box's");
    assert!(pg.cl.borrow().memory.prefs.is_empty(), "a repeat adds nothing");
    pg.handle(&enter(false));
    assert_eq!(pg.cl.borrow().memory.prefs.len(), 1);
    // the box was emptied; typed again and held, the repeats add nothing more
    pg.pref.field_mut().set_text("I still play my Steam games");
    pg.handle(&enter(true));
    pg.handle(&enter(true));
    assert_eq!(pg.cl.borrow().memory.prefs.len(), 1);
}

/// What learning keeps out of automatic choices is listed under Not recommended again, and a
/// hand can tick it as its group's rows; no automatic choice ever does: not Tick the safe ones,
/// the goal's Tick, an option of Compare options, nor the group's tick (it isn't one of the
/// group's rows).
#[test]
fn not_recommended_again_rows_are_listed_and_ticked_only_by_hand() {
    let mut a = green("a");
    a.bytes = 600 << 20;
    let mut q = green("quiet");
    q.bytes = 700 << 20;
    let mut pg = page(vec![a, q]);
    let k1 = k(&pg, 1);
    let mut r = pg.report.take().unwrap();
    r.quiet.insert(k1.clone());
    install(&mut pg, r);
    assert_eq!(pg.cached.quiet.iter().map(|(i, _)| *i).collect::<Vec<_>>(), vec![1]);
    assert!(pg.sections().iter().all(|s| !s.rows.contains(&Row::Finding(1))), "not in its group");
    let untick = |pg: &mut AdvisorPage| pg.cl.borrow_mut().cleanup.no_ticks(0);
    // Tick the safe ones
    pg.act(&Hit::TickSafe);
    assert_eq!(ticked(&pg), [k(&pg, 0)].into_iter().collect(), "Tick the safe ones takes the other only");
    untick(&mut pg);
    // the goal's Tick, for more than the other one frees
    pg.goal.field_mut().set_text("1");
    pg.act(&Hit::GoalTick);
    assert!(!ticked(&pg).contains(&k1), "the goal never takes it: {:?}", ticked(&pg));
    assert!(ticked(&pg).contains(&k(&pg, 0)));
    untick(&mut pg);
    // every option of Compare options
    pg.act(&Hit::CompareOptions);
    let (_, plans) = pg.plans().expect("plans for the goal");
    assert!(!plans.is_empty());
    for kind in plans.iter().map(|p| p.kind).collect::<Vec<_>>() {
        pg.act(&Hit::GoalOption(kind));
        assert!(!ticked(&pg).contains(&k1), "{kind:?} never takes it");
        untick(&mut pg);
    }
    // the group's tick, even one that names it
    pg.act(&Hit::GroupTick(Group::Safe, Rc::new(vec![k(&pg, 0), k1.clone()])));
    assert_eq!(ticked(&pg), [k(&pg, 0)].into_iter().collect(), "the group's tick takes its own rows only");
    untick(&mut pg);
    // a hand may
    assert!(pg.tickable(1));
    pg.act(&Hit::Tick(k1.clone()));
    assert!(ticked(&pg).contains(&k1), "a hand may");
}

/// A cleaner's part that learning keeps out is listed, but never ticked here: it is the
/// Cleaners tab's, quiet or not.
#[test]
fn a_cleaners_part_kept_out_by_learning_is_never_ticked_here() {
    let mut part = green("discord");
    part.source = Source::Rule("app.discord/cache".into());
    let mut pg = page(vec![part, green("a")]);
    let k0 = k(&pg, 0);
    let mut r = pg.report.take().unwrap();
    // Discord is on this PC: its part is the Cleaners tab's
    r.presence = r.catalogue.iter().map(|d| if d.parts.iter().any(|p| p.rule == "app.discord/cache") { sprawl_advisor::cleaners::Presence::InScan } else { sprawl_advisor::cleaners::Presence::Absent }).collect();
    install(&mut pg, r);
    assert!(pg.cached.caches.contains(&0), "the Cleaners tab's part");
    let mut r = pg.report.take().unwrap();
    r.quiet.insert(k0.clone());
    install(&mut pg, r);
    assert_eq!(pg.cached.quiet.iter().map(|(i, _)| *i).collect::<Vec<_>>(), vec![0], "listed under Not recommended again");
    assert!(!pg.cached.quiet_tickable.contains(&0) && !pg.tickable(0));
    pg.act(&Hit::Tick(k0.clone()));
    pg.act(&Hit::TickSafe);
    assert!(!ticked(&pg).contains(&k0));
}

/// What refilled quickly since it was cleaned is learned when a report arrives, and saved.
#[test]
fn a_quick_refill_is_learned_when_the_report_arrives() {
    let (sink, saved) = recording(false);
    let mut pg = deciding(vec![cache()], sink);
    let cleaned = sprawl_advisor::learning::Cleaned { path: PathBuf::from(r"C:\x"), rule: "dev.npm-cache".into(), when: 1, freed: 8 << 20, remaining: 0, refilled: false };
    pg.cl.borrow_mut().memory.learning.cleaned.push(cleaned.clone());
    let mut r = report(vec![cache()], vec![]);
    r.refill_observations = vec![cleaned];
    let rules = pg.cl.borrow().memory.rules_gen;
    arrives(&mut pg, (None, Some(r), rules));
    let before = saved.lock().unwrap().len();
    assert!(pg.poll_analysis());
    assert!(pg.cl.borrow().memory.learning.cleaned[0].refilled);
    assert!(saved.lock().unwrap().len() > before, "saved");
}
