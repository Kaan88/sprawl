//! The manual Delete's guards, run in-process on folders of the test's own under the temp
//! folder; the Recycle Bin is a folder of the test's own ([`Fake`]), never the user's.

use super::*;
use std::path::Path;

/// A fresh folder for a test, by its long path (a scan says every folder the long way; a CI
/// runner's temp folder is an 8.3 short name).
fn temp(tag: &str) -> (PathBuf, crate::TestCleanup) {
    let mut base = std::env::temp_dir().join(format!("sprawl-next-del-{tag}-{}", std::process::id()));
    let cleanup = crate::TestCleanup::isolate(&mut base);
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    (sprawl_core::canonical_root(&base), cleanup)
}

/// The test's effects: no folders skipped, its own Keep list, its own bin (or none). `hold`:
/// while the test holds it, the worker waits at its first item (it reads the Keep list before
/// each item; the check reads it too), so the test can act with a Delete surely running.
#[derive(Default)]
struct Fake {
    keeps: std::sync::Mutex<Vec<PathBuf>>,
    bin: Option<PathBuf>,
    hold: Option<Arc<std::sync::Mutex<()>>>,
    keeps_read: AtomicBool,
}

impl Effects for Fake {
    fn exclusions(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn refresh_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String> {
        self.keeps_read.store(true, Ordering::Relaxed);
        if let Some(hold) = &self.hold {
            drop(hold.lock());
        }
        keep.extend(self.keeps.lock().unwrap().iter().cloned());
        Ok(())
    }
    fn bin_for(&self, _path: &Path) -> Result<sprawl_advisor::recycle::Bin, String> {
        match &self.bin {
            Some(dir) => sprawl_advisor::recycle::Bin::new(dir.clone(), "C:".into(), 1 << 30),
            None => Err("the test has no Recycle Bin".into()),
        }
    }
}

fn deleting(fx: Fake) -> Deleting {
    let mut d = Deleting::with(Arc::new(fx), Arc::new(|| {}));
    d.size = |b| format!("{b} B");
    d
}

#[test]
fn progress_tick_takes_the_latest_total_while_the_worker_is_still_busy() {
    let (base, _cleanup) = temp("progress");
    let scene = scanned(&base, &[]);
    let mut d = deleting(Fake::default());
    let (wake, wakes) = mpsc::channel();
    d.wake = Arc::new(move || { let _ = wake.send(()); });
    let (reported, updates) = mpsc::channel();
    let (resume, next) = mpsc::channel();
    d.spawn_run(&scene, true, 3, 100, None, move |_, progress| {
        progress(20);
        reported.send(()).unwrap();
        next.recv().unwrap();
        progress(40);
        progress(60);
        reported.send(()).unwrap();
        next.recv().unwrap();
        progress(100);
        (md::Finished::default(), Vec::new())
    });

    let timeout = Duration::from_secs(5);
    updates.recv_timeout(timeout).unwrap();
    let first = d.progress_due().unwrap();
    assert!(d.poll_progress(first));
    assert_eq!(d.run.as_ref().unwrap().done, 20);
    resume.send(()).unwrap();
    updates.recv_timeout(timeout).unwrap();
    let second = d.progress_due().unwrap();
    assert_eq!(second - first, PROGRESS_EVERY);
    assert!(!d.poll_progress(second - Duration::from_millis(1)));
    assert!(d.poll_progress(second));
    assert_eq!(d.run.as_ref().unwrap().done, 60);
    assert_eq!(d.foot.as_deref(), Some(md::foot_progress(DeleteVerb::Forever, "60 B").as_str()));
    assert_eq!(wakes.try_recv(), Err(mpsc::TryRecvError::Empty));

    resume.send(()).unwrap();
    wakes.recv_timeout(timeout).unwrap();
    assert!(d.poll(&scene).redraw, "completion is available without another progress tick");
    assert!(d.progress_due().is_none());
    assert!(!d.poll_progress(second + PROGRESS_EVERY));
}

/// `base` with `names` (files of 10 bytes) written, then scanned: the scene of a window showing
/// that scan, begun after they were written.
fn scanned(base: &Path, names: &[&str]) -> Scene {
    for n in names {
        let p = base.join(n);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, [7u8; 10]).unwrap();
    }
    std::thread::sleep(Duration::from_millis(30));
    let began = SystemTime::now();
    let tree = Arc::new(sprawl_core::scan(base, |_| {}).unwrap());
    Scene { shown: Some(tree.clone()), whole: Some(tree), filtered: false, began: Some(began), kept: Vec::new(), busy: None, scan_id: 1, volumes: sprawl_shell::drives::volume_stamp(base).into_iter().collect() }
}

fn node(scene: &Scene, path: &Path) -> usize {
    sprawl_advisor::find_path(scene.shown.as_ref().unwrap(), path).unwrap_or_else(|| panic!("{} is not in the scan", path.display()))
}

/// Polls until the check or the run has answered (at most ten seconds).
fn settle(d: &mut Deleting, scene: &Scene) -> Polled {
    let until = Instant::now() + Duration::from_secs(10);
    let mut all = Polled::default();
    loop {
        let p = d.poll(scene);
        all.redraw |= p.redraw;
        all.close |= p.close;
        if !p.rescans.is_empty() {
            all.rescans = p.rescans;
            all.rescans_scan = p.rescans_scan;
        }
        if p.overwrite.is_some() {
            all.overwrite = p.overwrite;
        }
        if d.check.is_none() && d.run.is_none() {
            return all;
        }
        assert!(Instant::now() < until, "the Delete never answered");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The sheet on top as drawn: its buttons placed, first drawn long enough ago that a press counts.
fn drawn(d: &mut Deleting) -> &mut SheetUi {
    let ui = d.modals.front_mut().expect("a sheet is up").ui();
    ui.yes = Rect::new(300.0, 400.0, 120.0, 32.0);
    ui.no = Rect::new(430.0, 400.0, 74.0, 32.0);
    ui.opened = Some(Instant::now() - Duration::from_secs(5));
    ui
}

/// A single click on the sheet's Yes, its answer given to the Delete.
fn click_yes(d: &mut Deleting, scene: &Scene) {
    let ui = drawn(d);
    let (x, y) = (ui.yes.cx(), ui.yes.cy());
    ui.press(x, y, 1, Instant::now(), Duration::from_millis(500));
    let btn = ui.release(x, y).expect("a click on Yes answers yes");
    d.answer(scene, btn);
}

fn title_of(d: &Deleting) -> Option<String> {
    match d.modals.front()? {
        Modal::Notice { title, .. } => Some(title.clone()),
        Modal::Confirm { ask, .. } => Some(ask.q.title.to_string()),
        Modal::Other { review, .. } => Some(md::title_yes(review.permanent).0.into()),
        Modal::Overwrite { .. } => Some(ow::TITLE.into()),
        _ => panic!("expected a Delete sheet"),
    }
}

fn text_of(d: &Deleting) -> String {
    match d.modals.front() {
        Some(Modal::Notice { text, .. } | Modal::Confirm { text, .. } | Modal::Overwrite { text, .. }) => text.clone(),
        Some(Modal::Other { review, .. }) => review.text.clone(),
        _ => String::new(),
    }
}

/// The whole route on a hand-picked file: the check, the drawn question, a click on its Yes,
/// the worker, and the end with the path read back as gone. Nothing goes before the press.
#[test]
fn a_hand_picked_delete_checks_asks_and_deletes_only_on_the_press() {
    let (base, _cleanup) = temp("route");
    let scene = scanned(&base, &["a\\one.bin", "b\\two.bin"]);
    let mut d = deleting(Fake::default());
    d.one(&scene, node(&scene, &base.join("a")), true, Picked::ByHand);
    assert!(d.checking() && d.card_words().unwrap().0 == md::CHECK_TITLE, "the check card first");
    settle(&mut d, &scene);
    assert_eq!(title_of(&d).as_deref(), Some("Delete permanently?"));
    assert!(text_of(&d).contains("Delete this folder permanently?") && text_of(&d).contains(&base.join("a").display().to_string()));
    assert!(base.join("a").exists(), "nothing goes before the press");
    click_yes(&mut d, &scene);
    assert!(d.run.is_some() && d.modals.is_empty());
    let end = settle(&mut d, &scene);
    assert!(!base.join("a").exists() && base.join("b").join("two.bin").exists());
    assert!(matches!(end.rescans.as_slice(), [(p, None)] if p == &base.join("a")) && end.rescans_scan == 1);
    assert!(d.modals.is_empty(), "nothing left alone, nothing said: {:?}", title_of(&d));
    let _ = std::fs::remove_dir_all(&base);
}

/// No press counts on a sheet not yet drawn, within the double-click time of its first
/// drawing, or as the rest of the click sequence going on when it opened; a release without
/// a press on the button, and a press dragged off it, answer nothing.
#[test]
fn only_a_fresh_single_press_on_the_drawn_yes_confirms() {
    let dc = Duration::from_millis(500);
    let mut ui = SheetUi::new();
    ui.yes = Rect::new(300.0, 400.0, 120.0, 32.0);
    ui.no = Rect::new(430.0, 400.0, 74.0, 32.0);
    let (x, y) = (ui.yes.cx(), ui.yes.cy());
    // not drawn yet
    assert_eq!(ui.press(x, y, 1, Instant::now(), dc), None);
    assert_eq!(ui.release(x, y), None);
    // drawn just now: a press aimed at what was there before is not counted
    let now = Instant::now();
    ui.opened = Some(now);
    ui.swallow = true;
    assert_eq!(ui.press(x, y, 1, now + Duration::from_millis(100), dc), None);
    assert_eq!(ui.release(x, y), None);
    // the double-click's second press, after the time: still swallowed until a single click
    let mut ui2 = SheetUi { opened: Some(now - Duration::from_secs(2)), swallow: true, yes: ui.yes, no: ui.no, ..SheetUi::default() };
    assert_eq!(ui2.press(x, y, 2, now, dc), None);
    assert_eq!(ui2.release(x, y), None);
    assert_eq!(ui2.press(x, y, 1, now, dc), Some(Btn::Yes), "a single click ends the sequence");
    // dragged off before the release: nothing
    assert_eq!(ui2.release(x, y + 100.0), None);
    // a release with no press on the button (the press began before the sheet): nothing
    assert_eq!(ui2.release(x, y), None);
    assert_eq!(ui2.press(x, y, 1, now, dc), Some(Btn::Yes));
    assert_eq!(ui2.release(x, y), Some(Btn::Yes));
}

/// Enter and Space press the button the keyboard is on, No until moved; a repeat (a held key)
/// never answers; Esc says no.
#[test]
fn a_held_or_repeated_key_never_confirms() {
    let dc = Duration::from_millis(500);
    let now = Instant::now();
    let mut ui = SheetUi { opened: Some(now - Duration::from_secs(2)), ..SheetUi::new() };
    assert_eq!(ui.key(&KeyName::Enter, false, true, now, dc), Some(Btn::No), "No has the keyboard first");
    assert_eq!(ui.key(&KeyName::Tab, false, true, now, dc), None);
    assert!(ui.on_yes);
    assert_eq!(ui.key(&KeyName::Enter, true, true, now, dc), None, "a repeat does nothing");
    assert_eq!(ui.key(&KeyName::Space, true, true, now, dc), None);
    assert_eq!(ui.key(&KeyName::Enter, false, true, now, dc), Some(Btn::Yes));
    assert_eq!(ui.key(&KeyName::Escape, false, true, now, dc), Some(Btn::No));
    // a message has only OK
    let mut ok = SheetUi { opened: Some(now - Duration::from_secs(2)), ..SheetUi::new() };
    assert_eq!(ok.key(&KeyName::Tab, false, false, now, dc), None);
    assert_eq!(ok.key(&KeyName::Enter, false, false, now, dc), Some(Btn::No));
}

/// Keys typed before the sheet came up, or within the double-click time of its first drawing
/// (Down then Enter while the check card was up), neither move to Yes nor press anything; Esc
/// still says no. Once the time has passed the keys work.
#[test]
fn keys_typed_as_the_sheet_comes_up_never_confirm() {
    let dc = Duration::from_millis(500);
    let now = Instant::now();
    let mut ui = SheetUi::new();
    // not drawn yet
    assert_eq!(ui.key(&KeyName::Down, false, true, now, dc), None);
    assert_eq!(ui.key(&KeyName::Enter, false, true, now, dc), None);
    assert!(!ui.on_yes, "the arrow before the sheet moved nothing");
    // drawn just now
    ui.opened = Some(now);
    let soon = now + Duration::from_millis(200);
    for k in [KeyName::Down, KeyName::Up, KeyName::Left, KeyName::Right, KeyName::Tab] {
        assert_eq!(ui.key(&k, false, true, soon, dc), None);
        assert!(!ui.on_yes, "{k:?} within the time moved nothing");
    }
    assert_eq!(ui.key(&KeyName::Enter, false, true, soon, dc), None);
    assert_eq!(ui.key(&KeyName::Space, false, true, soon, dc), None);
    assert_eq!(ui.key(&KeyName::Escape, false, true, soon, dc), Some(Btn::No), "Esc always says no");
    // after the time: the keys are the sheet's
    let later = now + dc;
    assert_eq!(ui.key(&KeyName::Down, false, true, later, dc), None);
    assert!(ui.on_yes);
    assert_eq!(ui.key(&KeyName::Enter, false, true, later, dc), Some(Btn::Yes));
}

/// No says no: nothing runs. A notice's OK only takes it away.
#[test]
fn no_deletes_nothing() {
    let (base, _cleanup) = temp("no");
    let scene = scanned(&base, &["a.bin"]);
    let mut d = deleting(Fake::default());
    d.one(&scene, node(&scene, &base.join("a.bin")), true, Picked::ByHand);
    settle(&mut d, &scene);
    d.answer(&scene, Btn::No);
    assert!(d.modals.is_empty() && d.run.is_none() && base.join("a.bin").exists());
    let _ = std::fs::remove_dir_all(&base);
}

/// The scan replaced while the question was open (a rescan, a filter, a clean-up's rereads):
/// nothing is deleted, and the question's path is named.
#[test]
fn a_yes_on_a_scan_no_longer_on_screen_deletes_nothing() {
    let (base, _cleanup) = temp("stale");
    let scene = scanned(&base, &["a.bin"]);
    let mut d = deleting(Fake::default());
    d.one(&scene, node(&scene, &base.join("a.bin")), true, Picked::ByHand);
    settle(&mut d, &scene);
    // the same files, scanned again: another scan on screen
    let again = Scene { shown: Some(Arc::new((**scene.shown.as_ref().unwrap()).clone())), ..scanned(&base, &[]) };
    click_yes(&mut d, &again);
    assert!(d.run.is_none() && base.join("a.bin").exists());
    assert!(text_of(&d).starts_with(md::SCAN_CHANGED_ONE) && text_of(&d).contains("a.bin"), "{}", text_of(&d));
    let _ = std::fs::remove_dir_all(&base);
}

/// The scan replaced while the check ran: no question, nothing deleted.
#[test]
fn a_scan_changed_during_the_check_asks_nothing() {
    let (base, _cleanup) = temp("checkstale");
    let scene = scanned(&base, &["a.bin"]);
    let mut d = deleting(Fake::default());
    d.one(&scene, node(&scene, &base.join("a.bin")), true, Picked::ByHand);
    let other = Scene { shown: Some(Arc::new((**scene.shown.as_ref().unwrap()).clone())), ..scanned(&base, &[]) };
    settle(&mut d, &other);
    assert!(d.modals.is_empty() && d.foot.as_deref() == Some(md::SCAN_CHANGED_CHECKING));
    let _ = std::fs::remove_dir_all(&base);
}

/// An item that changed after the question (here: gone and made again as a folder) is refused
/// at the yes, as at the start.
#[test]
fn each_item_is_refused_again_at_the_yes() {
    let (base, _cleanup) = temp("again");
    let scene = scanned(&base, &["a.bin", "b.bin"]);
    let mut d = deleting(Fake::default());
    d.many(&scene, vec![node(&scene, &base.join("a.bin")), node(&scene, &base.join("b.bin"))], true, Picked::ByHand);
    settle(&mut d, &scene);
    assert!(text_of(&d).contains("Delete these 2 items permanently?"));
    std::fs::remove_file(base.join("b.bin")).unwrap();
    std::fs::create_dir(base.join("b.bin")).unwrap();
    click_yes(&mut d, &scene);
    assert!(d.run.is_none() && base.join("a.bin").exists(), "nothing goes when one is refused");
    assert!(text_of(&d).contains("It changed since the scan") && text_of(&d).ends_with("Nothing was deleted."), "{}", text_of(&d));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn on_scan_delete_refuses_a_changed_volume_at_confirmation_and_worker_start() {
    use sprawl_shell::drives::VolumeStamp;
    struct Stamps(std::sync::Mutex<std::collections::VecDeque<VolumeStamp>>);
    impl search_delete::Checks for Stamps {
        fn stamp(&self, _: &Path) -> Option<VolumeStamp> {
            self.0.lock().unwrap().pop_front()
        }
    }
    let (base, _cleanup) = temp("volume-stamp");
    let path = base.join("a.bin");
    let mut scene = scanned(&base, &["a.bin"]);
    // Model a listing without file IDs, as on FAT32 or exFAT.
    let mut tree = (**scene.shown.as_ref().unwrap()).clone();
    let n = node(&scene, &path);
    tree.nodes[n].id = 0;
    let tree = Arc::new(tree);
    scene.shown = Some(tree.clone());
    scene.whole = Some(tree);
    let reviewed = scene.volumes[0].clone();
    let mut changed = reviewed.clone();
    changed.identity.as_mut().unwrap().0 ^= 1;
    for changes_during_confirmation in [true, false] {
        let effects = Arc::new(Fake { keeps: std::sync::Mutex::new(vec![path.clone()]), ..Default::default() });
        let mut d = Deleting::with(effects.clone(), Arc::new(|| {}));
        let mut stamps = std::collections::VecDeque::from([changed.clone()]);
        if !changes_during_confirmation {
            stamps.push_front(reviewed.clone());
        }
        d.search_checks = Arc::new(Stamps(std::sync::Mutex::new(stamps)));
        d.one(&scene, n, true, Picked::Strict);
        click_yes(&mut d, &scene);
        assert_eq!(d.run.is_none(), changes_during_confirmation);
        settle(&mut d, &scene);
        assert!(!effects.keeps_read.load(Ordering::Relaxed), "the worker must refuse before preparing its first item");
        assert!(path.exists());
        assert!(text_of(&d).contains("has changed"), "{}", text_of(&d));
    }
}

/// A yes more than a minute after the check began checks again first; with nothing more found
/// the yes stands and the Delete runs, taking what the question showed.
#[test]
fn a_late_yes_checks_again_first() {
    let (base, _cleanup) = temp("late");
    let scene = scanned(&base, &["a.bin"]);
    let mut d = deleting(Fake::default());
    d.one(&scene, node(&scene, &base.join("a.bin")), true, Picked::ByHand);
    settle(&mut d, &scene);
    if let Some(Modal::Confirm { checked, .. }) = d.modals.front_mut() {
        *checked = Instant::now() - md::RECHECK_AFTER - Duration::from_secs(1);
    }
    click_yes(&mut d, &scene);
    assert!(d.checking() && d.run.is_none() && base.join("a.bin").exists(), "checked again, not run");
    settle(&mut d, &scene);
    assert!(!base.join("a.bin").exists(), "nothing more turned up: the yes stood");
    let _ = std::fs::remove_dir_all(&base);
}

/// A late yes whose re-check finds more asks again, naming it; nothing goes meanwhile.
#[test]
fn a_late_yes_that_finds_more_asks_again() {
    let (base, _cleanup) = temp("latemore");
    let scene = scanned(&base, &["d\\a.bin"]);
    let mut d = deleting(Fake::default());
    d.one(&scene, node(&scene, &base.join("d")), true, Picked::ByHand);
    settle(&mut d, &scene);
    if let Some(Modal::Confirm { checked, .. }) = d.modals.front_mut() {
        *checked = Instant::now() - md::RECHECK_AFTER - Duration::from_secs(1);
    }
    std::fs::write(base.join("d").join("new.bin"), [1u8; 3]).unwrap();
    click_yes(&mut d, &scene);
    settle(&mut d, &scene);
    assert!(base.join("d").join("new.bin").exists() && base.join("d").join("a.bin").exists());
    assert!(text_of(&d).contains("created or changed after the scan") && text_of(&d).contains("new.bin"), "{}", text_of(&d));
    let _ = std::fs::remove_dir_all(&base);
}

/// One Delete at a time, and none while the window is busy: each says why, and nothing is asked.
#[test]
fn a_busy_window_or_a_delete_in_hand_refuses() {
    let (base, _cleanup) = temp("busy");
    let scene = scanned(&base, &["a.bin", "b.bin"]);
    let (a, b) = (node(&scene, &base.join("a.bin")), node(&scene, &base.join("b.bin")));
    let hold = Arc::new(std::sync::Mutex::new(()));
    let mut d = deleting(Fake { hold: Some(hold.clone()), ..Fake::default() });
    let busy = Scene { busy: Some(md::BUSY.into()), ..scanned(&base, &[]) };
    d.one(&busy, node(&busy, &base.join("a.bin")), true, Picked::ByHand);
    assert!(!d.checking() && text_of(&d) == md::BUSY);
    d.modals.clear();
    d.one(&scene, a, true, Picked::ByHand);
    d.one(&scene, b, true, Picked::ByHand);
    assert_eq!(text_of(&d), md::CHECKING, "a check in hand");
    d.modals.clear();
    settle(&mut d, &scene);
    let held = hold.lock().unwrap();
    click_yes(&mut d, &scene);
    assert!(d.run.is_some(), "the Delete runs, held at its first item");
    d.one(&scene, b, true, Picked::ByHand);
    assert_eq!(text_of(&d), md::BUSY, "a Delete running");
    assert!(!d.checking());
    drop(held);
    d.modals.clear();
    settle(&mut d, &scene);
    assert!(!base.join("a.bin").exists() && base.join("b.bin").exists(), "only the first Delete's item");
    let _ = std::fs::remove_dir_all(&base);
}

/// The card says one thing about Stop: while the check runs, that Stop or Esc cancels it
/// (under the bar), and while the Delete runs, that Stop ends it after the item in hand.
#[test]
fn the_cards_words_say_what_stop_does_now() {
    let (base, _cleanup) = temp("cardwords");
    let scene = scanned(&base, &["a.bin"]);
    let hold = Arc::new(std::sync::Mutex::new(()));
    let mut d = deleting(Fake { hold: Some(hold.clone()), ..Fake::default() });
    d.one(&scene, node(&scene, &base.join("a.bin")), true, Picked::ByHand);
    let (_, sub, _) = d.card_words().unwrap();
    assert_eq!((sub.as_str(), d.card_note()), (md::CHECK_SUB, md::CHECK_NOTE));
    assert!(!d.card_note().contains("Stop"), "the check's Stop is said once, under the bar");
    settle(&mut d, &scene);
    let held = hold.lock().unwrap();
    click_yes(&mut d, &scene);
    assert_eq!(d.card_note(), md::CARD_NOTE);
    drop(held);
    settle(&mut d, &scene);
    let _ = std::fs::remove_dir_all(&base);
}

/// Esc, Stop or another tab cancels the check: nothing is asked or deleted.
#[test]
fn a_cancelled_check_asks_nothing() {
    let (base, _cleanup) = temp("cancel");
    let scene = scanned(&base, &["a.bin"]);
    let mut d = deleting(Fake::default());
    d.one(&scene, node(&scene, &base.join("a.bin")), true, Picked::ByHand);
    assert!(d.cancel_check());
    std::thread::sleep(Duration::from_millis(50));
    settle(&mut d, &scene);
    assert!(d.modals.is_empty() && base.join("a.bin").exists());
    let _ = std::fs::remove_dir_all(&base);
}

/// The Advisor's direct Delete: asked at once (no check), strictly, to the Recycle Bin (the
/// test's own); a row that is no longer the finding's path is refused with 1.0.16's words.
#[test]
fn the_advisors_delete_is_strict_to_the_bin_and_refuses_a_stale_row() {
    let (base, _cleanup) = temp("advisor");
    let bin = base.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let scene = scanned(&base, &["cache\\x.bin", "other.bin"]);
    let mut d = deleting(Fake { bin: Some(bin.clone()), ..Fake::default() });
    let n = node(&scene, &base.join("cache"));
    d.advisor(&scene, node(&scene, &base.join("other.bin")), &base.join("cache"));
    assert_eq!(text_of(&d), md::ADVISOR_STALE);
    d.modals.clear();
    d.advisor(&scene, n, &base.join("cache"));
    assert!(!d.checking(), "asked at once");
    assert_eq!(title_of(&d).as_deref(), Some("Move to the Recycle Bin?"));
    assert!(text_of(&d).ends_with(md::left_alone(Picked::Strict, false)));
    click_yes(&mut d, &scene);
    settle(&mut d, &scene);
    assert!(!base.join("cache").exists());
    assert!(std::fs::read_dir(&bin).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("$R")), "in the test's bin");
    let _ = std::fs::remove_dir_all(&base);
}

/// Closing with a Delete running asks first; a yes stops it after the item in hand and closes
/// once it has; No keeps it running and the window open; a check is only cancelled. What the
/// stopped Delete did is still handed on, and a close called off after it (another page's
/// question) leaves nothing waiting: the next Delete ends without closing the window.
#[test]
fn close_asks_stops_the_delete_and_closes_when_it_has() {
    let (base, _cleanup) = temp("close");
    let scene = scanned(&base, &["a.bin", "b.bin"]);
    let mut d = deleting(Fake::default());
    let mut never = |_: &str, _: &str, _: &str| -> bool { panic!("nothing runs: nothing to ask") };
    assert!(!d.hold_close(&mut never));
    d.one(&scene, node(&scene, &base.join("a.bin")), true, Picked::ByHand);
    assert!(!d.hold_close(&mut never) && !d.checking(), "a check is cancelled");
    d.one(&scene, node(&scene, &base.join("a.bin")), true, Picked::ByHand);
    settle(&mut d, &scene);
    click_yes(&mut d, &scene);
    let mut asked = Vec::new();
    assert!(d.hold_close(&mut |t: &str, w: &str, b: &str| {
        asked.push((t.to_string(), w.to_string(), b.to_string()));
        false
    }), "No: the window stays");
    assert!(!d.close_after && asked[0].0 == "Close Sprawl?" && asked[0].2 == "Stop and close" && asked[0].1.starts_with("A Delete is still running."));
    assert!(d.hold_close(&mut |_: &str, _: &str, _: &str| true));
    assert!(d.close_after);
    assert!(d.hold_close(&mut never), "asked once");
    let end = settle(&mut d, &scene);
    assert!(end.close, "closes once it has stopped");
    assert!(!d.close_after, "the close is the window's now");
    assert_eq!(end.rescans.is_empty(), base.join("a.bin").exists(), "what it did is handed on: {:?}", end.rescans);
    assert!(d.foot.is_some(), "and said");
    // the window's close was called off: the next Delete runs to its end, and the window stays
    d.modals.clear();
    d.one(&scene, node(&scene, &base.join("b.bin")), true, Picked::ByHand);
    settle(&mut d, &scene);
    click_yes(&mut d, &scene);
    let end = settle(&mut d, &scene);
    assert!(!end.close && !base.join("b.bin").exists(), "no close left over");
    assert!(matches!(end.rescans.as_slice(), [(p, None)] if p == &base.join("b.bin")));
    let _ = std::fs::remove_dir_all(&base);
}

/// A check that couldn't look stops the Delete with its reason.
#[test]
fn a_check_that_could_not_look_deletes_nothing() {
    struct Blind;
    impl Effects for Blind {
        fn refresh_keeps(&self, _keep: &mut Vec<PathBuf>) -> Result<(), String> {
            Err("your Keep list couldn't be read (test)".into())
        }
    }
    let (base, _cleanup) = temp("blind");
    let scene = scanned(&base, &["a.bin"]);
    let mut d = Deleting::with(Arc::new(Blind), Arc::new(|| {}));
    d.one(&scene, node(&scene, &base.join("a.bin")), true, Picked::ByHand);
    settle(&mut d, &scene);
    assert!(text_of(&d).starts_with("Sprawl couldn't check what is in there now") && text_of(&d).contains("(test)"), "{}", text_of(&d));
    assert!(base.join("a.bin").exists());
    let _ = std::fs::remove_dir_all(&base);
}

/// A Keep made after the check (here, before the worker reaches the item) keeps; the end says
/// what was left alone.
#[test]
fn a_keep_made_after_the_question_keeps_and_is_said() {
    let (base, _cleanup) = temp("keep");
    let scene = scanned(&base, &["d\\kept.bin", "d\\other.bin"]);
    let fx = Arc::new(Fake::default());
    let mut d = Deleting::with(fx.clone(), Arc::new(|| {}));
    d.one(&scene, node(&scene, &base.join("d")), true, Picked::ByHand);
    settle(&mut d, &scene);
    fx.keeps.lock().unwrap().push(base.join("d").join("kept.bin"));
    click_yes(&mut d, &scene);
    settle(&mut d, &scene);
    assert!(base.join("d").join("kept.bin").exists() && !base.join("d").join("other.bin").exists());
    assert_eq!(title_of(&d).as_deref(), Some("Some items were left alone"));
    let _ = std::fs::remove_dir_all(&base);
}

/// A by-hand Delete of a leftover browser profile outside AppData is warned about by name, the
/// button in the warning colour (it is refused in AppData, and by the Advisor's).
#[test]
fn a_name_protected_item_is_warned_about_by_hand_and_refused_strictly() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
    let base = repo.join("target").join(format!("sprawl-next-del-named-{}", std::process::id()));
    if sprawl_advisor::safety::Never::default_list().in_app_data(&base.to_string_lossy()) {
        eprintln!("skipped: the checkout is inside AppData, and this test needs a folder outside it");
        return;
    }
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let base = sprawl_core::canonical_root(&base);
    let scene = scanned(&base, &["prof\\Default\\Login Data", "prof\\notes.txt"]);
    let n = node(&scene, &base.join("prof"));
    let mut d = deleting(Fake::default());
    d.one(&scene, n, false, Picked::ByHand);
    settle(&mut d, &scene);
    assert!(text_of(&d).starts_with("Careful: this looks like saved passwords"), "{}", text_of(&d));
    assert!(matches!(d.modals.front(), Some(Modal::Confirm { danger: true, .. })));
    d.modals.clear();
    d.one(&scene, n, false, Picked::Strict);
    assert!(title_of(&d).as_deref() == Some("Not deleted") && text_of(&d).contains("protected"), "{}", text_of(&d));
    let _ = std::fs::remove_dir_all(&base);
}

#[derive(Default)]
struct OverwriteProbe {
    base: PathBuf,
    reject_worker_path: Option<PathBuf>,
    calls: std::sync::Mutex<Vec<PathBuf>>,
    writes: std::sync::Mutex<Vec<PathBuf>>,
    entered: Option<mpsc::Sender<()>>,
    resume: Option<std::sync::Mutex<mpsc::Receiver<()>>>,
}

impl ow::Io for OverwriteProbe {
    fn verify(&self, row: &RowPath) -> Result<(), String> {
        let path = row.named_path();
        assert!(path.starts_with(&self.base) && path != self.base);
        let mut calls = self.calls.lock().unwrap();
        let worker = calls.iter().filter(|p| *p == path).count() == 2;
        calls.push(path.to_path_buf());
        if worker && self.reject_worker_path.as_deref() == Some(path) {
            return Err("The drive has changed.".into());
        }
        Ok(())
    }

    fn overwrite(&self, path: &Path, spare: &sprawl_advisor::clean::Spare, _: &AtomicBool, _: &mut sprawl_advisor::overwrite::Recheck<'_>, progress: &mut dyn FnMut(u64)) -> sprawl_advisor::overwrite::Outcome {
        assert!(path.starts_with(&self.base) && path != self.base);
        assert!(spare.since.is_some() && spare.seen.is_some() && !spare.take_new && spare.warned.is_none());
        if let Some(tx) = &self.entered {
            tx.send(()).unwrap();
            self.resume.as_ref().unwrap().lock().unwrap().recv_timeout(Duration::from_secs(10)).unwrap();
        }
        self.writes.lock().unwrap().push(path.to_path_buf());
        progress(10);
        let damaged = if self.entered.is_some() {
            (0..15).map(|i| format!("{} damage {i}", path.display())).collect()
        } else {
            Vec::new()
        };
        sprawl_advisor::overwrite::Outcome { files: 1, bytes: 10, overwritten: 10, damaged, ..Default::default() }
    }
}

fn overwrite_picks(scene: &Scene, base: &Path, names: &[&str]) -> Vec<(usize, RowPath)> {
    names.iter().map(|name| {
        let path = base.join(name);
        (node(scene, &path), RowPath::new(path, None))
    }).collect()
}

#[test]
fn overwrite_has_its_own_warning_and_rechecks_the_scan_and_every_pick() {
    let (base, _cleanup) = temp("overwrite-review");
    let mut scene = scanned(&base, &["a.bin", "b.bin", "profile\\Default\\Login Data"]);
    let probe = Arc::new(OverwriteProbe { base: base.clone(), ..Default::default() });
    let mut d = deleting(Fake::default());
    d.overwrite_io = probe.clone();
    d.overwrite(&scene, overwrite_picks(&scene, &base, &["profile"]));
    assert_eq!(title_of(&d).as_deref(), Some(ow::REFUSED));
    assert!(text_of(&d).contains("protected"));
    d.modals.clear();

    let picks = overwrite_picks(&scene, &base, &["a.bin", "b.bin"]);
    d.overwrite(&scene, picks.clone());
    assert!(!d.card());
    assert_eq!(title_of(&d).as_deref(), Some(ow::TITLE));
    let text = text_of(&d);
    for line in ["a.bin", "b.bin", "2 items, 20 B", "random data", "named streams", "hard link", "harder to recover"] {
        assert!(text.contains(line), "missing {line} in {text}");
    }
    d.answer(&scene, Btn::No);
    assert!(!d.modal() && !d.card());

    d.overwrite(&scene, picks.clone());
    scene.scan_id += 1;
    click_yes(&mut d, &scene);
    assert!(text_of(&d).contains("The scan changed while the question was open"));
    d.modals.clear();

    d.overwrite(&scene, picks.clone());
    scene.busy = Some("Scan results may be out of date.".into());
    click_yes(&mut d, &scene);
    assert!(text_of(&d).contains("out of date"));
    d.modals.clear();
    scene.busy = None;

    d.overwrite(&scene, picks);
    std::fs::remove_file(base.join("b.bin")).unwrap();
    click_yes(&mut d, &scene);
    assert!(text_of(&d).contains("no longer there"));
    assert!(!d.card() && probe.writes.lock().unwrap().is_empty());
}

#[test]
fn overwrite_worker_refuses_a_late_volume_change_and_returns_the_affected_branch() {
    let (base, _cleanup) = temp("overwrite-volume");
    let scene = scanned(&base, &["d\\a.bin", "b.bin"]);
    let probe = Arc::new(OverwriteProbe { base: base.clone(), reject_worker_path: Some(base.join("b.bin")), ..Default::default() });
    let mut d = deleting(Fake::default());
    d.overwrite_io = probe.clone();
    d.overwrite(&scene, overwrite_picks(&scene, &base, &["d\\a.bin", "b.bin"]));
    click_yes(&mut d, &scene);
    let change = settle(&mut d, &scene).overwrite.unwrap();
    assert_eq!(change.scan, scene.scan_id);
    assert_eq!(change.targets, [RowPath::new(base.join("d"), None)]);
    assert_eq!(change.areas, [base.join("d")]);
    assert_eq!(*probe.writes.lock().unwrap(), [base.join("d").join("a.bin")]);
    assert!(text_of(&d).contains("b.bin: not overwritten, The drive has changed"));
}

#[test]
fn overwrite_stop_and_close_wait_for_the_current_file_and_report_all_damage() {
    for close in [false, true] {
        let (base, _cleanup) = temp("overwrite-stop");
        let scene = scanned(&base, &["a.bin", "b.bin"]);
        let (entered, wait) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let probe = Arc::new(OverwriteProbe { base: base.clone(), entered: Some(entered), resume: Some(std::sync::Mutex::new(paused)), ..Default::default() });
        let mut d = deleting(Fake::default());
        d.overwrite_io = probe.clone();
        d.overwrite(&scene, overwrite_picks(&scene, &base, &["a.bin", "b.bin"]));
        click_yes(&mut d, &scene);
        wait.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(d.card_words().unwrap().0, "Overwriting and deleting 2 items...");
        // An update is waiting to be sampled while the worker is held in the current file.
        d.run.as_ref().unwrap().progress.store(10, Ordering::Relaxed);
        if close {
            assert!(d.hold_close(&mut |title, words, button| {
                assert_eq!((title, button), ("Close Sprawl?", "Stop and close"));
                assert!(words.contains("An Overwrite and delete is still running"));
                false
            }));
            assert!(!d.run.as_ref().unwrap().stop.load(Ordering::Relaxed));
            assert!(d.hold_close(&mut |_, _, _| true));
        } else {
            d.stop();
        }
        assert!(d.card_words().unwrap().0.contains("Stopping"));
        let footer = d.foot.take(); // the window has already taken the stopping message
        if close {
            assert_eq!(footer.as_deref(), Some("Stopping the Delete, then closing..."));
        }
        assert!(d.poll_progress(d.progress_due().unwrap()));
        assert_eq!(d.run.as_ref().unwrap().done, 10);
        assert!(d.foot.is_none(), "a late progress tick leaves the window's footer alone");
        assert!(!d.poll(&scene).close);
        resume.send(()).unwrap();
        let end = settle(&mut d, &scene);
        assert!(!end.close, "the report must be acknowledged before closing");
        assert_eq!(*probe.writes.lock().unwrap(), [base.join("a.bin")]);
        assert!(end.overwrite.unwrap().uncertain, "a renamed file can escape a bounded reread at the scan root");
        assert_eq!(title_of(&d).as_deref(), Some("Some files were damaged"));
        let text = text_of(&d);
        assert_eq!(text.matches(" damage ").count(), 15);
        assert!(text.contains("b.bin: not overwritten, the run was stopped"));
        assert_eq!(d.answer(&scene, Btn::No), close);
    }
}
