//! The window's side of update discovery: Help > Check for Updates, the automatic look and its
//! gates, the daily one, the bar's three buttons, and what is kept (the skipped version, the
//! count of failed daily looks). Everything runs in process: the look is a fixed answer, never
//! the network, and the settings go to a recording writer, never the user's file.

use super::*;
use crate::update_bar::Btn;
use crate::updates::{Answer, Updater};
use sprawl_shell::update_logic::{self as logic, Avail};
use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;

const W: f32 = 1360.0;
const H: f32 = 860.0;

fn next() -> Next {
    Next::new(Page::new(true, false, &Settings::default(), false), None, Vec::new(), true, None, Marks::default())
}

fn avail(version: &str) -> Avail {
    Avail { version: version.into(), notes: "- one\n- two".into(), files: Vec::new(), setup: None }
}

type Written = Arc<Mutex<Vec<(String, String)>>>;

/// A window that has started: its first frame is up, the wizard is done, and a look is the
/// fixed `answer`, counted in the second value. What the settings writer is asked to write is
/// the third.
fn window(answer: Result<Option<Avail>, String>) -> (Next, Arc<AtomicUsize>, Written, std::sync::mpsc::Receiver<Msg>) {
    let looks = Arc::new(AtomicUsize::new(0));
    let counted = looks.clone();
    let mut n = next();
    n.updater = Updater::with_look(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        answer.clone()
    });
    n.time = false;
    n.profile = true;
    n.saves = true;
    n.drives_asked = true;
    let (posted, messages) = std::sync::mpsc::channel();
    n.post = Some(Poster::Test(posted));
    let written: Written = Arc::default();
    let record = written.clone();
    n.writer = Some(SettingsWriter::spawn(
        move |batch, _| {
            record.lock().unwrap().extend(batch.iter().map(|(k, v)| (k.to_string(), v.clone())));
            Ok(Settings::default())
        },
        |_| {},
    ));
    n.page.settings.remember("wizard_done", "1");
    (n, looks, written, messages)
}

/// The answer a look posted, given to the window as `message` gives it.
fn deliver(n: &mut Next, messages: &std::sync::mpsc::Receiver<Msg>) {
    let Ok(Msg::Update(answer)) = messages.recv_timeout(Duration::from_secs(5)) else { panic!("no update answer was posted") };
    n.update_answer(answer);
}

/// Whether the writer is asked to write `value` for `key`, waiting for it a moment (the writer
/// is a thread of its own).
fn wrote(written: &Written, key: &str, value: &str) -> bool {
    for _ in 0..300 {
        if written.lock().unwrap().iter().any(|(k, v)| k == key && v == value) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn nothing_was_asked(looks: &AtomicUsize) -> bool {
    std::thread::sleep(Duration::from_millis(50));
    looks.load(Ordering::SeqCst) == 0
}

fn paint(n: &mut Next, dark: bool, scale: f32) {
    let (pal, ink) = crate::look::page_colors(dark, false);
    let mut bitmap = mdshared_text::Bitmap::new((W * scale) as u32, (H * scale) as u32);
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut p = Painter::new(&mut bitmap, &mut gfx, scale);
    let window = Rect::new(0.0, 0.0, W, H);
    n.page.update_bar.as_mut().unwrap().paint(&mut p, window, Rect::new(0.0, H - 28.0, W, 28.0), &pal, &ink, false);
}

fn press(x: f32, y: f32) -> Event {
    Event::Press { x, y, button: Button::Left, clicks: 1 }
}

fn release(x: f32, y: f32) -> Event {
    Event::Release { x, y, button: Button::Left }
}

fn offered(n: &mut Next, version: &str) {
    n.update_answer(Answer::Found(avail(version)));
    paint(n, true, 1.0);
}

fn button_centre(n: &Next, which: Btn) -> (f32, f32) {
    let r = n.page.update_bar.as_ref().unwrap().button(which);
    (r.cx(), r.cy())
}

#[test]
fn a_manual_look_says_so_runs_on_a_worker_and_offers_what_it_finds() {
    let (mut n, looks, _, messages) = window(Ok(Some(avail("2.0.0"))));
    n.update_look(true);
    assert_eq!(n.page.said.as_deref(), Some("Looking for a newer Sprawl..."));
    assert!(n.updater.running);
    deliver(&mut n, &messages);
    assert_eq!(looks.load(Ordering::SeqCst), 1);
    assert!(!n.updater.running);
    let bar = n.page.update_bar.as_ref().expect("the bar is up");
    assert_eq!(bar.version, "2.0.0");
    assert!(n.updater.avail.is_some());
}

#[test]
fn a_look_in_flight_is_not_started_twice() {
    let (mut n, looks, _, messages) = window(Ok(None));
    n.update_look(true);
    n.update_look(true);
    n.update_look(false);
    deliver(&mut n, &messages);
    assert_eq!(looks.load(Ordering::SeqCst), 1);
}

#[test]
fn nothing_newer_is_said_only_to_a_manual_look() {
    let (mut n, _, _, messages) = window(Ok(None));
    n.update_look(true);
    deliver(&mut n, &messages);
    assert_eq!(n.page.said.as_deref(), Some(&*format!("Sprawl {} is the latest version.", logic::current())));
    assert!(n.page.update_bar.is_none());
    n.page.said = None;
    n.update_look(false);
    deliver(&mut n, &messages);
    assert_eq!(n.page.said, None, "the automatic look says nothing when there is nothing new");
}

#[test]
fn a_failed_manual_look_says_why() {
    let (mut n, _, _, messages) = window(Err("the server answered 503".into()));
    n.update_look(true);
    deliver(&mut n, &messages);
    assert_eq!(n.page.said.as_deref(), Some("Couldn't look for updates: the server answered 503"));
    assert!(n.page.update_bar.is_none());
}

#[test]
fn a_manual_look_while_working_offline_goes_nowhere_and_says_so() {
    let (mut n, looks, _, _messages) = window(Ok(Some(avail("2.0.0"))));
    n.page.settings.remember("offline", "1");
    n.update_look(true);
    assert_eq!(n.page.said.as_deref(), Some("Couldn't look for updates: Sprawl is working offline (Settings > AI and connections)."));
    assert!(!n.updater.running);
    assert!(nothing_was_asked(&looks));
}

#[test]
fn the_daily_look_stays_quiet_twice_then_says_so_and_a_good_look_starts_over() {
    let (mut n, _, written, messages) = window(Err("offline".into()));
    for count in 1..=3u32 {
        n.update_look(false);
        deliver(&mut n, &messages);
        assert_eq!(n.page.settings.num("update_fails"), Some(f64::from(count)));
        assert!(wrote(&written, "update_fails", &count.to_string()));
        assert_eq!(n.page.said.is_some(), count == 3, "after {count}: {:?}", n.page.said);
    }
    assert!(n.page.said.as_deref().unwrap().starts_with("Sprawl couldn't look for updates the last 3 times (offline)."));
    n.updater = Updater::with_look(|| Ok(None));
    n.update_look(false);
    deliver(&mut n, &messages);
    assert_eq!(n.page.settings.num("update_fails"), Some(0.0), "reaching GitHub starts the count over");
    assert!(wrote(&written, "update_fails", "0"));
}

#[test]
fn the_automatic_look_needs_the_switch_the_wizard_and_a_run_that_may_go_online() {
    let (mut n, _, _, _) = window(Ok(None));
    assert!(n.update_auto());
    assert!(n.update_auto(), "the switch is on by default");
    n.page.settings.remember("oUpdates", "0");
    assert!(!n.update_auto(), "the switch is off");
    n.page.settings.remember("oUpdates", "1");
    n.page.settings.remember("offline", "1");
    assert!(!n.update_auto(), "working offline");
    n.page.settings.remember("offline", "0");
    n.page.settings.remember("wizard_done", "0");
    assert!(!n.update_auto(), "the wizard is not done");
    n.page.settings.remember("wizard_done", "1");
    n.profile = false;
    assert!(!n.update_auto(), "a timing run");
    n.profile = true;
    n.saves = false;
    assert!(!n.update_auto(), "a run that writes no settings");
}

#[test]
fn the_first_look_goes_once_the_first_frame_is_up_and_not_before() {
    let (mut n, looks, _, messages) = window(Ok(None));
    n.drives_asked = false;
    let now = Instant::now();
    n.update_tick(now, |_| panic!("no timer before the start"));
    assert!(nothing_was_asked(&looks));
    n.drives_asked = true;
    let mut armed = Vec::new();
    n.update_tick(now, |at| armed.push(at));
    deliver(&mut n, &messages);
    assert_eq!(looks.load(Ordering::SeqCst), 1);
    assert_eq!(armed, [now + logic::AGAIN], "and the daily look is timed from it");
    n.update_tick(now, |_| panic!("the same time is not set twice"));
}

#[test]
fn a_switch_that_is_off_sends_nothing_at_start_or_a_day_later() {
    let (mut n, looks, _, _messages) = window(Ok(None));
    n.page.settings.remember("oUpdates", "0");
    let now = Instant::now();
    n.update_tick(now, |_| {});
    n.update_tick(now + logic::AGAIN, |_| {});
    n.update_tick(now + logic::AGAIN * 3, |_| {});
    assert!(nothing_was_asked(&looks));
    // turned on, the next daily look goes
    n.page.settings.remember("oUpdates", "1");
    n.update_tick(now + logic::AGAIN * 4, |_| {});
    assert!(n.updater.running);
}

#[test]
fn the_wizard_holds_the_first_look_and_its_end_lets_it_go() {
    let (mut n, looks, _, messages) = window(Ok(None));
    n.page.settings.remember("wizard_done", "0");
    let now = Instant::now();
    n.update_tick(now, |_| {});
    assert!(nothing_was_asked(&looks), "nothing goes out before the user has seen the Network page");
    n.update_tick(now + Duration::from_secs(60), |_| {});
    assert!(nothing_was_asked(&looks));
    n.page.settings.remember("wizard_done", "1");
    n.update_tick(now + Duration::from_secs(120), |_| {});
    deliver(&mut n, &messages);
    assert_eq!(looks.load(Ordering::SeqCst), 1);
}

#[test]
fn a_timing_run_and_a_window_not_on_screen_never_start_the_schedule() {
    let (mut n, looks, _, _messages) = window(Ok(None));
    n.profile = false;
    n.update_tick(Instant::now(), |_| panic!("no timer"));
    n.profile = true;
    n.time = true;
    n.update_tick(Instant::now(), |_| panic!("no timer"));
    assert!(nothing_was_asked(&looks));
}

#[test]
fn the_daily_look_waits_a_day_and_not_while_a_release_is_offered() {
    let (mut n, looks, _, messages) = window(Ok(Some(avail("2.0.0"))));
    let now = Instant::now();
    n.update_tick(now, |_| {});
    deliver(&mut n, &messages);
    assert_eq!(looks.load(Ordering::SeqCst), 1);
    n.update_tick(now + logic::AGAIN - Duration::from_secs(1), |_| {});
    assert!(!n.updater.running, "not yet a day");
    n.update_tick(now + logic::AGAIN, |_| {});
    assert!(!n.updater.running, "a release is offered, so no new look");
    n.updater.avail = None;
    n.update_tick(now + logic::AGAIN * 2, |_| {});
    deliver(&mut n, &messages);
    assert_eq!(looks.load(Ordering::SeqCst), 2);
}

#[test]
fn later_hides_the_bar_and_remembers_nothing() {
    let (mut n, _, written, _) = window(Ok(None));
    offered(&mut n, "2.0.0");
    let (x, y) = button_centre(&n, Btn::Later);
    assert!(n.update_bar_event(&press(x, y)));
    assert!(n.page.update_bar.is_some(), "a press alone does nothing");
    assert!(n.update_bar_event(&release(x, y)));
    assert!(n.page.update_bar.is_none());
    assert!(n.updater.avail.is_some(), "kept, so the daily look does not offer it again");
    assert_eq!(n.page.settings.get("update_skip"), None);
    assert!(written.lock().unwrap().is_empty());
}

#[test]
fn skip_remembers_the_version_and_only_that_one_and_a_manual_look_still_shows_it() {
    let (mut n, _, written, _) = window(Ok(None));
    offered(&mut n, "2.0.0");
    let (x, y) = button_centre(&n, Btn::Skip);
    assert!(n.update_bar_event(&press(x, y)));
    assert!(n.update_bar_event(&release(x, y)));
    assert!(n.page.update_bar.is_none());
    assert_eq!(n.page.settings.get("update_skip"), Some("2.0.0"));
    assert!(wrote(&written, "update_skip", "2.0.0"));
    // the automatic look finds it again: quiet
    n.updater.avail = None;
    n.update_answer(Answer::Found(avail("2.0.0")));
    assert!(n.page.update_bar.is_none(), "a skipped version stays skipped");
    // the user's own look shows it
    n.updater.manual = true;
    n.update_answer(Answer::Found(avail("2.0.0")));
    assert!(n.page.update_bar.is_some());
    n.page.update_bar = None;
    // a newer one is offered again
    n.update_answer(Answer::Found(avail("2.0.1")));
    assert_eq!(n.page.update_bar.as_ref().unwrap().version, "2.0.1");
}

#[test]
fn update_and_restart_is_grey_does_nothing_and_the_bar_says_why() {
    let (mut n, _, written, _) = window(Ok(None));
    offered(&mut n, "2.0.0");
    let (x, y) = button_centre(&n, Btn::Now);
    for event in [press(x, y), release(x, y)] {
        assert!(n.update_bar_event(&event), "the bar takes the press, so nothing under it does");
    }
    assert!(n.page.update_bar.is_some(), "still offered");
    assert!(written.lock().unwrap().is_empty());
    assert!(n.page.update_bar.as_ref().unwrap().says().contains("comes before 2.0 ships"));
    assert!(n.page.update_bar.as_ref().unwrap().says().contains("github.com/Kaan88/sprawl/releases"));
}

#[test]
fn a_press_on_later_let_go_elsewhere_does_nothing() {
    let (mut n, _, _, _) = window(Ok(None));
    offered(&mut n, "2.0.0");
    let (x, y) = button_centre(&n, Btn::Later);
    assert!(n.update_bar_event(&press(x, y)));
    assert!(!n.update_bar_event(&release(10.0, 10.0)), "let go outside, the page gets the release");
    assert!(n.page.update_bar.is_some());
}

#[test]
fn the_bar_takes_only_what_is_over_it_and_leaves_a_popup_its_events() {
    let (mut n, _, _, _) = window(Ok(None));
    offered(&mut n, "2.0.0");
    let r = n.page.update_bar.as_ref().unwrap().rect();
    assert!(!n.update_bar_event(&press(r.x - 5.0, r.y - 5.0)), "outside it is the page's");
    assert!(n.update_bar_event(&press(r.x + 5.0, r.y + 5.0)), "over it, the bar swallows the press");
    n.page.update_bar.as_mut().unwrap().cancel_press();
    // a popup over the page has the events first
    n.page.help_card = Some(help::Card::new(help::Content::Shortcuts));
    assert!(!n.update_bar_event(&press(r.x + 5.0, r.y + 5.0)));
}

#[test]
fn the_bar_fits_the_window_in_both_themes_and_scales_and_long_notes_scroll() {
    for (dark, scale) in [(true, 1.0), (false, 1.0), (true, 1.5), (false, 1.5)] {
        let (mut n, _, _, _) = window(Ok(None));
        n.update_answer(Answer::Found(Avail { notes: (1..=60).map(|i| format!("- change number {i}")).collect::<Vec<_>>().join("\n"), ..avail("2.0.0") }));
        paint(&mut n, dark, scale);
        let bar = n.page.update_bar.as_ref().unwrap();
        let r = bar.rect();
        assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= W - 20.0 + 0.5 && r.bottom() <= H - 28.0, "{r:?}");
        assert!((r.w - 400.0).abs() < 0.5, "as wide as the WinUI card");
        for b in [Btn::Now, Btn::Later, Btn::Skip] {
            let br = bar.button(b);
            assert!(br.x >= r.x && br.right() <= r.right() && br.bottom() <= r.bottom(), "{b:?} {br:?} inside {r:?}");
        }
        assert!(r.h <= 300.0 + 160.0, "the notes stop at 300 and scroll: {r:?}");
        // the wheel over the notes scrolls them
        let (x, y) = (r.cx(), r.y + 100.0);
        n.pointer = (x, y);
        let before = n.page.update_bar.as_ref().unwrap().notes_top();
        assert!(n.update_bar_event(&Event::Wheel { dx: 0.0, dy: -120.0, precise: false }));
        paint(&mut n, dark, scale);
        assert!(n.page.update_bar.as_ref().unwrap().notes_top() > before, "scrolled");
    }
}

#[test]
fn the_wheel_away_from_the_bar_is_the_pages() {
    let (mut n, _, _, _) = window(Ok(None));
    offered(&mut n, "2.0.0");
    n.pointer = (100.0, 100.0);
    assert!(!n.update_bar_event(&Event::Wheel { dx: 0.0, dy: -120.0, precise: false }));
}

#[test]
fn the_help_toggle_turns_the_switch_over_keeps_it_and_ticks_it() {
    let (mut n, _, written, _) = window(Ok(None));
    assert_eq!(n.page.settings.bool("oUpdates"), None);
    n.update_switch();
    assert_eq!(n.page.settings.bool("oUpdates"), Some(false), "on by default, so the first press turns it off");
    assert!(wrote(&written, "oUpdates", "0"));
    assert!(!n.update_auto());
    n.update_switch();
    assert_eq!(n.page.settings.bool("oUpdates"), Some(true));
    assert!(wrote(&written, "oUpdates", "1"));
}

#[test]
fn a_two_oh_build_is_never_offered_one_oh_sixteen() {
    // the look compares against the compiled version (the shared tests cover the comparison)
    assert_eq!(logic::current(), env!("CARGO_PKG_VERSION"));
}
