//! Update and restart in the window, on temp folders and fakes: the per-user swap (with a step
//! failing mid-way), the question before other processes are stopped, Setup for a copy
//! installed for all users (declined, failed, ended well), the hand-off from an elevated copy
//! and its resume, and the bar's words. Nothing here goes online, stops a real process, runs
//! Setup, starts a copy of Sprawl or touches an installed folder: every outside step is a fake
//! in [`Machine`], the folder updated is a temp folder, and Setup is `cmd /c exit <code>`.

use super::*;
use crate::update_bar::Btn;
use crate::update_steps::{Effect, Machine};
use crate::updates::Answer;
use crate::updates_tests::{button_centre, paint, press, release, window};
use sprawl_shell::update_apply as apply;
use sprawl_shell::update_logic::Avail;
use sprawl_install::{sha256_hex, FileEntry, FILES};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::mpsc::Receiver;
use std::ffi::OsString;
use std::sync::Mutex;

const NEW: &[u8] = b"the new program";

fn not_elevated() -> bool {
    sprawl_core::elevation().ok() == Some(false)
}

/// A per-user copy of Sprawl in a temp folder of its own (long form: CI's TEMP is 8.3).
fn copy_in_temp(tag: &str) -> (PathBuf, sprawl_core::local::OwnedDir) {
    let cleanup = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), &format!("sprawl-next-apply-{tag}")).unwrap();
    let dir = cleanup.path().join("app");
    std::fs::create_dir(&dir).unwrap();
    let dir = sprawl_core::canonical_root(&dir);
    for name in FILES {
        std::fs::write(dir.join(name), format!("old {name}")).unwrap();
    }
    (dir, cleanup)
}

/// A release newer than this copy (9.0.0) offering `sprawl.exe` (NEW) and its Setup.
fn two_oh() -> Avail {
    let file = |name: &str, bytes: &[u8]| (FileEntry { name: name.into(), sha256: sha256_hex(bytes), size: bytes.len() as u64 }, format!("https://x/{name}"));
    Avail { version: "9.0.0".into(), notes: "- new".into(), files: vec![file("sprawl.exe", NEW)], setup: Some(file("Sprawl-Setup-9.0.0.exe", b"setup")) }
}

/// What the fakes saw.
#[derive(Default)]
struct Seen {
    fetched: AtomicUsize,
    stopped: AtomicUsize,
    asked: Mutex<Vec<String>>,
    restarted: Mutex<Vec<(PathBuf, Vec<OsString>)>>,
    /// At each restart: whether the new program could be written to (it must be held).
    writable_at_restart: Mutex<Vec<bool>>,
    handed: Mutex<Vec<(PathBuf, String)>>,
    setups: Mutex<Vec<(PathBuf, String)>>,
    waited: AtomicUsize,
}

/// A machine whose copy is `dir`'s sprawl.exe, serving `bytes` for every file, with `others`
/// other processes and the question answered `yes`.
fn machine(dir: &Path, bytes: &'static [u8], others: usize, yes: bool, seen: &Arc<Seen>) -> Machine {
    let mut m = Machine::inert();
    m.exe = Some(dir.join("sprawl.exe"));
    m.setup_parent = Some(dir.join("local"));
    let s = seen.clone();
    m.fetch = Arc::new(move |_, _, permit| {
        permit()?;
        s.fetched.fetch_add(1, Ordering::SeqCst);
        Ok(bytes.to_vec())
    });
    m.review_others = Arc::new(move || Ok((0..others).map(|n| sprawl_install::processes::UpdatePeer { pid: n as u32, created: 0 }).collect()));
    let s = seen.clone();
    m.stop_others = Arc::new(move |peers| {
        s.stopped.fetch_add(1, Ordering::SeqCst);
        Ok(peers.len())
    });
    let s = seen.clone();
    m.ask = Arc::new(move |_, title, text, button| {
        s.asked.lock().unwrap().push(format!("{title}|{text}|{button}"));
        yes
    });
    let s = seen.clone();
    m.restart = Arc::new(move |exe, args| {
        s.restarted.lock().unwrap().push((exe.to_path_buf(), args.to_vec()));
        s.writable_at_restart.lock().unwrap().push(std::fs::OpenOptions::new().write(true).open(exe).is_ok());
        true
    });
    let s = seen.clone();
    m.hand_off = Arc::new(move |exe, v| {
        s.handed.lock().unwrap().push((exe.to_path_buf(), v.to_string()));
        Ok(())
    });
    let s = seen.clone();
    m.wait_for_admin = Arc::new(move |_| {
        s.waited.fetch_add(1, Ordering::SeqCst);
        Ok(0)
    });
    m
}

/// A window offering `release()` with `m` as its machine, the bar drawn.
fn offering(m: Machine) -> (Next, Receiver<Msg>) {
    let (mut n, _, _, messages) = window(Ok(None));
    n.updater.machine = m;
    n.update_answer(Answer::Found(two_oh()));
    paint(&mut n, true, 1.0);
    (n, messages)
}

/// Update and restart pressed and let go: what it asked of the window.
fn press_update(n: &mut Next) -> Effect {
    let (x, y) = button_centre(n, Btn::Now);
    assert!(n.update_bar_event(&press(x, y)));
    assert!(n.update_bar_event(&release(x, y)));
    n.updater.pending.take().expect("the press asks something of the window")
}

/// The next answer a worker posts, given to the window: its effect. Progress lines are given
/// too, and skipped.
fn next_step(n: &mut Next, messages: &Receiver<Msg>) -> Effect {
    loop {
        let Ok(Msg::Update(answer)) = messages.recv_timeout(Duration::from_secs(10)) else { panic!("no update step was posted") };
        let progress = matches!(answer, Answer::Progress(_));
        let effect = n.update_answer(answer);
        if !progress {
            return effect;
        }
    }
}

fn says(n: &Next) -> String {
    n.page.update_bar.as_ref().unwrap().says().to_string()
}

#[test]
fn both_asset_download_workers_recheck_saved_work_offline_at_each_request() {
    if !not_elevated() {
        return;
    }
    for setup in [false, true] {
        let (dir, _cleanup) = copy_in_temp("offline-asset-redirect");
        let path = dir.join("Sprawl/settings.ini");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        let seen = Arc::new(Seen::default());
        let mut m = machine(&dir, NEW, 0, true, &seen);
        let saved = path.clone();
        let requests = seen.clone();
        m.fetch = Arc::new(move |_, _, permit| {
            permit()?;
            requests.fetched.fetch_add(1, Ordering::SeqCst);
            let mut settings = Settings::default();
            settings.set_bool("offline", true);
            settings.save_to(&saved).unwrap();
            permit()?;
            requests.fetched.fetch_add(1, Ordering::SeqCst);
            Ok(if setup { b"setup".to_vec() } else { NEW.to_vec() })
        });
        let (mut n, inbox) = offering(m);
        n.updater.network_settings = Some(Arc::new(move || Settings::load_from(&path)));
        if setup {
            n.update_start_setup(two_oh());
        } else {
            assert_eq!(press_update(&mut n), Effect::None);
            assert_eq!(next_step(&mut n, &inbox), Effect::None);
        }
        assert_eq!(next_step(&mut n, &inbox), Effect::None);
        assert!(says(&n).contains(sprawl_advisor::OFFLINE_MSG));
        assert_eq!(seen.fetched.load(Ordering::SeqCst), 1);
        assert_eq!(seen.stopped.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn late_update_policy_approval_cannot_handoff_with_an_open_editor() {
    for setup in [false, true] {
        let (dir, _cleanup) = copy_in_temp("approval-editor");
        let seen = Arc::new(Seen::default());
        let mut m = machine(&dir, NEW, 0, true, &seen);
        m.elevation = Arc::new(|| Some(true));
        let (mut n, inbox) = offering(m);
        n.updater.network_settings = Some(Arc::new(Settings::default));
        assert_eq!(press_update(&mut n), Effect::None);
        let Msg::Update(answer @ Answer::ApplyAllowed { .. }) = inbox.recv_timeout(Duration::from_secs(5)).unwrap()
            else { panic!("expected policy approval") };
        if setup {
            assert!(n.open_setup());
        } else {
            assert!(n.open_settings_section(sprawl_shell::prefs::Sec::General, true, |_| crate::settings_data::Env::demo()));
            n.settings_open.as_mut().unwrap().draft.set("units", "2");
        }
        assert_eq!(n.update_answer(answer), Effect::None);
        assert!(says(&n).contains("Close Settings or finish setup"));
        assert!(seen.handed.lock().unwrap().is_empty());
        if !setup {
            assert!(n.settings_open.as_ref().unwrap().draft.dirty());
        }
    }
}

#[test]
fn update_refuses_to_download_when_windows_cannot_review_other_processes() {
    let (dir, _cleanup) = copy_in_temp("peers-initial-error");
    let seen = Arc::new(Seen::default());
    let mut m = machine(&dir, NEW, 0, true, &seen);
    m.review_others = Arc::new(|| Err("Windows couldn't list other Sprawl processes.".into()));
    let (mut n, _) = offering(m);
    assert_eq!(press_update(&mut n), Effect::None);
    assert!(says(&n).contains("couldn't list other Sprawl processes"));
    assert!(!n.updater.working);
    assert_eq!(seen.fetched.load(Ordering::SeqCst), 0);
}

#[test]
fn update_requires_consent_for_a_peer_with_a_new_lifetime_and_refuses_a_failed_final_review() {
    if !not_elevated() {
        return;
    }
    for after in [
        Ok(vec![sprawl_install::processes::UpdatePeer { pid: 7, created: 2 }]),
        Err("Windows couldn't list other Sprawl processes.".to_string()),
    ] {
        let (dir, _cleanup) = copy_in_temp("peers-final-review");
        let seen = Arc::new(Seen::default());
        let mut m = machine(&dir, NEW, 0, true, &seen);
        let snapshots = Mutex::new([
            Ok(vec![sprawl_install::processes::UpdatePeer { pid: 7, created: 1 }]),
            after.clone(),
        ].into_iter());
        m.review_others = Arc::new(move || snapshots.lock().unwrap().next().expect("only two reviews"));
        let asked = seen.clone();
        m.ask = Arc::new(move |_, _, words, _| {
            let mut asks = asked.asked.lock().unwrap();
            asks.push(words.into());
            asks.len() == 1
        });
        let (mut n, inbox) = offering(m);
        assert_eq!(press_update(&mut n), Effect::None);
        assert_eq!(next_step(&mut n, &inbox), Effect::None);
        assert_eq!(seen.asked.lock().unwrap().len(), if after.is_ok() { 2 } else { 1 });
        assert!(says(&n).contains(if after.is_ok() { "Update was cancelled" } else { "couldn't list other Sprawl processes" }));
        assert_eq!(seen.stopped.load(Ordering::SeqCst), 0);
        assert_eq!(std::fs::read(dir.join("sprawl.exe")).unwrap(), b"old sprawl.exe");
    }
}

#[test]
fn the_bar_offers_update_and_restart_with_nothing_said_under_the_notes() {
    let (n, _) = offering(Machine::inert());
    assert_eq!(says(&n), "", "1.0.16's card starts with an empty status line");
}

#[test]
fn an_already_offered_update_and_setup_respect_work_offline_before_downloading() {
    let (dir, _cleanup) = copy_in_temp("offline-offer");
    let seen = Arc::new(Seen::default());
    let (mut n, _) = offering(machine(&dir, NEW, 0, true, &seen));
    n.page.settings.remember("offline", "1");
    assert_eq!(press_update(&mut n), Effect::None);
    assert!(!n.updater.applying && !n.updater.working);
    assert_eq!(says(&n), sprawl_advisor::OFFLINE_MSG);
    n.update_start_setup(two_oh());
    assert!(!n.updater.applying && !n.updater.working);
    assert_eq!(seen.fetched.load(Ordering::SeqCst), 0);
}

#[test]
fn going_offline_in_the_confirmation_requires_fresh_consent_on_retry() {
    let (dir, _cleanup) = copy_in_temp("offline-confirmation");
    let file = dir.join("Sprawl/settings.ini");
    std::fs::create_dir(file.parent().unwrap()).unwrap();
    let seen = Arc::new(Seen::default());
    let mut m = machine(&dir, NEW, 2, true, &seen);
    let asks = Arc::new(AtomicUsize::new(0));
    let ask_count = asks.clone();
    let saved = file.clone();
    m.ask = Arc::new(move |_, _, _, _| {
        if ask_count.fetch_add(1, Ordering::SeqCst) == 0 {
            let mut settings = Settings::default();
            settings.set_bool("offline", true);
            settings.save_to(&saved).unwrap();
            true
        } else {
            false
        }
    });
    let (mut n, messages) = offering(m);
    let path = file.clone();
    n.updater.network_settings = Some(Arc::new(move || Settings::load_from(&path)));
    assert_eq!(press_update(&mut n), Effect::None);
    while n.updater.working {
        assert_eq!(next_step(&mut n, &messages), Effect::None);
    }
    assert!(!n.updater.applying && !n.updater.working);
    let mut settings = Settings::load_from(&file);
    settings.set_bool("offline", false);
    settings.save_to(&file).unwrap();
    assert_eq!(press_update(&mut n), Effect::None);
    while n.updater.working {
        assert_eq!(next_step(&mut n, &messages), Effect::None);
    }
    assert_eq!(asks.load(Ordering::SeqCst), 2);
    assert_eq!(seen.stopped.load(Ordering::SeqCst), 0);
    assert_eq!(seen.fetched.load(Ordering::SeqCst), 0);
}

#[test]
fn an_offline_all_users_refusal_preserves_the_ordinary_offer_slot() {
    for had_offer in [false, true] {
        let (mut n, _, _, _) = window(Ok(None));
        let ordinary = had_offer.then(two_oh);
        n.updater.avail = ordinary.clone();
        n.updater.all_users = true;
        n.page.settings.remember("offline", "1");
        let mut installer = two_oh();
        installer.version = "9.99.1".into();
        assert_eq!(n.update_answer(Answer::ForAllUsers(Ok(Some(installer)))), Effect::None);
        assert_eq!(n.updater.avail, ordinary);
        assert!(!n.updater.all_users && !n.updater.working);
    }
}

#[test]
fn a_per_user_copy_asks_before_closing_others_then_downloads_swaps_and_restarts_on_the_scan_shown() {
    if !not_elevated() {
        return;
    }
    let (dir, _cleanup) = copy_in_temp("swap");
    let seen = Arc::new(Seen::default());
    let (mut n, messages) = offering(machine(&dir, NEW, 2, true, &seen));
    n.page.tree = Some(Arc::new(sprawl_core::Tree {
        root_path: PathBuf::from(r"D:\Games"),
        nodes: vec![sprawl_core::Node { name: r"D:\Games".into(), is_dir: true, ..Default::default() }],
        ..Default::default()
    }));
    assert_eq!(press_update(&mut n), Effect::None, "downloading, on a worker");
    let asked = seen.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].starts_with("Close the other Sprawl processes?|2 other Sprawl processes are running") && asked[0].ends_with("|Close and update"), "{asked:?}");
    assert!(n.updater.applying && n.updater.working);
    assert_eq!(seen.stopped.load(Ordering::SeqCst), 0, "nothing stopped while downloading");
    // a second press meanwhile does nothing, and no look starts
    assert_eq!(press_update(&mut n), Effect::None);
    n.update_look(true);
    assert!(!n.updater.running);
    let effect = next_step(&mut n, &messages);
    assert_eq!(effect, Effect::Quit, "the new Sprawl started, this window closes");
    assert_eq!(seen.fetched.load(Ordering::SeqCst), 1, "one download, once");
    assert_eq!(seen.stopped.load(Ordering::SeqCst), 1, "the others stopped once, after the download checked out");
    assert_eq!(std::fs::read(dir.join("sprawl.exe")).unwrap(), NEW);
    assert_eq!(std::fs::read(dir.join(sprawl_install::recovery::DIRECTORY).join("sprawl.exe")).unwrap(), b"old sprawl.exe");
    assert_eq!(seen.restarted.lock().unwrap().as_slice(), [(dir.join("sprawl.exe"), vec![OsString::from(r"D:\Games")])]);
    assert_eq!(seen.writable_at_restart.lock().unwrap().as_slice(), [false], "the new program is held as checked until it has started");
    assert_eq!(says(&n), apply::CLOSING_OTHERS, "the last thing said before the window goes");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn no_to_the_question_downloads_nothing_and_stops_nothing() {
    let (dir, _cleanup) = copy_in_temp("no");
    let seen = Arc::new(Seen::default());
    let (mut n, _messages) = offering(machine(&dir, NEW, 1, false, &seen));
    assert_eq!(press_update(&mut n), Effect::None);
    assert_eq!(seen.asked.lock().unwrap().len(), 1);
    assert!(seen.asked.lock().unwrap()[0].contains("1 other Sprawl process is running"));
    assert!(!n.updater.applying && !n.updater.working);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!((seen.fetched.load(Ordering::SeqCst), seen.stopped.load(Ordering::SeqCst)), (0, 0));
    assert_eq!(std::fs::read(dir.join("sprawl.exe")).unwrap(), b"old sprawl.exe");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_bad_download_says_so_changes_nothing_and_update_can_be_pressed_again() {
    if !not_elevated() {
        return;
    }
    let (dir, _cleanup) = copy_in_temp("bad");
    let seen = Arc::new(Seen::default());
    let (mut n, messages) = offering(machine(&dir, b"tampered", 0, true, &seen));
    press_update(&mut n);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(says(&n), "The update didn't work: sprawl.exe didn't download intact; nothing was changed");
    assert!(!n.updater.applying && !n.updater.working);
    assert_eq!(seen.stopped.load(Ordering::SeqCst), 0);
    assert_eq!(std::fs::read(dir.join("sprawl.exe")).unwrap(), b"old sprawl.exe");
    press_update(&mut n);
    assert!(n.updater.applying, "pressed again, it tries again");
    next_step(&mut n, &messages);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_swap_that_fails_mid_way_leaves_the_old_copy_and_says_so() {
    use std::os::windows::fs::OpenOptionsExt;
    if !not_elevated() {
        return;
    }
    let (dir, _cleanup) = copy_in_temp("mid");
    let seen = Arc::new(Seen::default());
    let (mut n, messages) = offering(machine(&dir, NEW, 0, true, &seen));
    // the release replaces both files; the second is held open by another program
    let mut a = two_oh();
    let dll = (FileEntry { name: FILES[1].into(), sha256: sha256_hex(NEW), size: NEW.len() as u64 }, format!("https://x/{}", FILES[1]));
    a.files.push(dll);
    n.updater.avail = Some(a);
    let blocker = std::fs::OpenOptions::new().read(true).share_mode(1).open(dir.join(FILES[1])).unwrap();
    press_update(&mut n);
    assert_eq!(next_step(&mut n, &messages), Effect::None, "no restart");
    drop(blocker);
    let said = says(&n);
    assert!(said.starts_with("The update didn't work: could not open") && said.ends_with("nothing was changed"), "{said}");
    for name in FILES {
        assert_eq!(std::fs::read(dir.join(name)).unwrap(), format!("old {name}").as_bytes());
    }
    assert!(seen.restarted.lock().unwrap().is_empty());
    assert!(!n.updater.applying);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_new_copy_that_does_not_start_says_open_it_by_hand_and_update_stays_idle() {
    if !not_elevated() {
        return;
    }
    let (dir, _cleanup) = copy_in_temp("nostart");
    let seen = Arc::new(Seen::default());
    let mut m = machine(&dir, NEW, 0, true, &seen);
    m.restart = Arc::new(|_, _| false);
    let (mut n, messages) = offering(m);
    press_update(&mut n);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(says(&n), apply::REOPEN_BY_HAND);
    assert!(n.updater.applying, "as in 1.0.16, this copy doesn't apply it twice");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn nothing_starts_while_a_scan_runs_or_in_a_run_that_may_not_change_files() {
    let (dir, _cleanup) = copy_in_temp("busy");
    let seen = Arc::new(Seen::default());
    let (mut n, _messages) = offering(machine(&dir, NEW, 0, true, &seen));
    n.page.header.job = Some(crate::header::Job { subject: dir.clone(), progress: sprawl_core::Progress::new(), started: Instant::now() });
    assert_eq!(press_update(&mut n), Effect::None);
    assert_eq!(says(&n), apply::BUSY);
    n.page.header.job = None;
    n.saves = false;
    n.page.update_bar.as_mut().unwrap().set_status("", false);
    assert_eq!(press_update(&mut n), Effect::None);
    assert_eq!(says(&n), "", "a timing run says nothing and does nothing");
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(seen.fetched.load(Ordering::SeqCst), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_elevated_copy_writes_nothing_and_hands_the_version_to_a_copy_without_administrator_rights() {
    let (dir, _cleanup) = copy_in_temp("elevated");
    let seen = Arc::new(Seen::default());
    let mut m = machine(&dir, NEW, 3, true, &seen);
    m.elevation = Arc::new(|| Some(true));
    let (mut n, _messages) = offering(m.clone());
    assert_eq!(press_update(&mut n), Effect::Quit, "this copy closes");
    assert_eq!(seen.handed.lock().unwrap().as_slice(), [(dir.join("sprawl.exe"), "9.0.0".to_string())]);
    assert_eq!(says(&n), apply::REOPENING);
    assert!(seen.asked.lock().unwrap().is_empty() && seen.fetched.load(Ordering::SeqCst) == 0, "no question, no download while elevated");
    // the start failed: it stays open and says what to do
    m.hand_off = Arc::new(|_, _| Err("could not start Sprawl without administrator rights (denied)".into()));
    let (mut n, _messages) = offering(m);
    assert_eq!(press_update(&mut n), Effect::None);
    assert_eq!(says(&n), "could not start Sprawl without administrator rights (denied). Close Sprawl, turn off Options > Always Run as Administrator, and update from a normal Sprawl.");
    // Windows can't say: as 1.0.16's per_user_only
    let mut m = machine(&dir, NEW, 0, true, &seen);
    m.elevation = Arc::new(|| None);
    let (mut n, _messages) = offering(m);
    press_update(&mut n);
    assert_eq!(says(&n), "Windows could not establish that Sprawl is running without administrator rights.");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_handed_over_update_looks_at_once_waits_for_the_elevated_copy_then_goes_on() {
    if !not_elevated() {
        return;
    }
    let (dir, _cleanup) = copy_in_temp("resume");
    let seen = Arc::new(Seen::default());
    let (mut n, _, _, messages) = window(Ok(Some(two_oh())));
    n.updater = crate::updates::Updater::with_look(|| Ok(Some(two_oh())));
    n.updater.machine = machine(&dir, NEW, 0, true, &seen);
    n.updater.resume = Some("9.0.0".into());
    n.page.settings.remember("oUpdates", "0");
    n.update_tick(Instant::now(), |_| {});
    assert!(n.updater.running, "the switch is off, the hand-off looks anyway");
    assert_eq!(n.page.said.as_deref(), Some(apply::RESUMING));
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(says(&n), apply::WAITING_FOR_ADMIN);
    assert!(n.updater.resume.is_none(), "used once");
    // the wait answers: Update goes on by itself, as if pressed
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(seen.waited.load(Ordering::SeqCst), 1);
    assert!(n.updater.applying, "downloading");
    assert_eq!(next_step(&mut n, &messages), Effect::Quit);
    assert_eq!(std::fs::read(dir.join("sprawl.exe")).unwrap(), NEW);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_hand_off_for_another_version_or_refused_at_start_is_only_said() {
    let seen = Arc::new(Seen::default());
    let (dir, _cleanup) = copy_in_temp("resume-other");
    let (mut n, _, _, messages) = window(Ok(None));
    n.updater = crate::updates::Updater::with_look(|| Ok(Some(two_oh())));
    n.updater.machine = machine(&dir, NEW, 0, true, &seen);
    n.updater.resume = Some("2.0.1".into());
    // what an earlier update left in this copy's folder goes at start, off the window's thread
    std::fs::create_dir_all(dir.join(".sprawl-update")).unwrap();
    std::fs::write(dir.join(".sprawl-update").join("sprawl.exe"), b"staged").unwrap();
    n.update_tick(Instant::now(), |_| {});
    next_step(&mut n, &messages);
    assert_eq!(says(&n), "", "offered as any release is, no wait");
    assert_eq!(seen.waited.load(Ordering::SeqCst), 0);
    n.updater.cleaning.take().expect("the start's clean-up").join().unwrap();
    assert_eq!(!dir.join(".sprawl-update").exists(), not_elevated(), "cleared, never by an elevated copy");
    let (mut n, _, _, _messages) = window(Ok(None));
    n.updater.resume_error = Some(apply::RESUME_REFUSED.into());
    n.update_tick(Instant::now(), |_| {});
    assert_eq!(n.page.said.as_deref(), Some(apply::RESUME_REFUSED));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A copy installed for all users: Setup's download, then what `run` does with it.
fn setup_run(tag: &str, run: impl Fn(isize, &Path, &str) -> Option<Option<std::os::windows::io::OwnedHandle>> + Send + Sync + 'static) -> (sprawl_core::local::OwnedDir, Next, Receiver<Msg>, Effect, Arc<Seen>, PathBuf) {
    let (dir, cleanup) = copy_in_temp(tag);
    let seen = Arc::new(Seen::default());
    let mut m = machine(&dir, b"setup", 4, true, &seen);
    m.all_users = Arc::new(|| true);
    let s = seen.clone();
    m.run_setup = Arc::new(move |owner, path, args| {
        s.setups.lock().unwrap().push((path.to_path_buf(), args.to_string()));
        run(owner, path, args)
    });
    let (mut n, messages) = offering(m);
    assert_eq!(press_update(&mut n), Effect::None);
    assert!(seen.asked.lock().unwrap().is_empty(), "Setup closes the other windows itself: no question");
    let effect = next_step(&mut n, &messages);
    (cleanup, n, messages, effect, seen, dir)
}

/// `cmd /c exit <code>`: a stand-in for Setup that ends with `code`.
fn ends_with(code: u32) -> std::os::windows::io::OwnedHandle {
    let child = std::process::Command::new(std::env::var_os("ComSpec").unwrap()).args(["/c", &format!("exit {code}")]).spawn().unwrap();
    std::os::windows::io::OwnedHandle::from(child)
}

#[test]
fn an_all_users_copy_runs_its_checked_setup_hidden_and_closes_when_it_ends_well() {
    if !not_elevated() {
        return;
    }
    let (_cleanup, mut n, messages, effect, seen, dir) = setup_run("setup-ok", |_, _, _| Some(Some(ends_with(0))));
    assert_eq!(effect, Effect::Hide, "hidden while Setup runs");
    let setups = seen.setups.lock().unwrap().clone();
    assert_eq!(setups.len(), 1);
    assert!(setups[0].0.starts_with(dir.join("local")) && setups[0].0.ends_with("Sprawl-Setup-9.0.0.exe"), "{setups:?}");
    assert_eq!(setups[0].1, "/SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /RESTARTSPRAWL");
    assert_eq!(says(&n), apply::STARTING_SETUP);
    assert_eq!(next_step(&mut n, &messages), Effect::Exit, "Setup ended well: this copy goes");
    assert_eq!(std::fs::read(dir.join("sprawl.exe")).unwrap(), b"old sprawl.exe", "Setup's to install, not this copy's");
    assert_eq!(seen.stopped.load(Ordering::SeqCst), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_setup_that_fails_brings_the_window_back_and_says_so() {
    if !not_elevated() {
        return;
    }
    let (_cleanup, mut n, messages, effect, _seen, dir) = setup_run("setup-fails", |_, _, _| Some(Some(ends_with(3))));
    assert_eq!(effect, Effect::Hide);
    assert_eq!(next_step(&mut n, &messages), Effect::Show);
    assert_eq!(says(&n), apply::setup_failed_words(3));
    assert!(!n.updater.applying && !n.updater.working, "Update can be pressed again");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_declined_administrator_prompt_changes_nothing_and_no_process_handle_keeps_setup_held_while_closing() {
    if !not_elevated() {
        return;
    }
    let (_cleanup, n, _messages, effect, _seen, dir) = setup_run("setup-declined", |_, _, _| None);
    assert_eq!(effect, Effect::None);
    assert_eq!(says(&n), apply::SETUP_DECLINED);
    assert!(!n.updater.applying);
    std::fs::remove_dir_all(dir).unwrap();
    let (_cleanup, n, _messages, effect, _seen, dir) = setup_run("setup-nohandle", |_, _, _| Some(None));
    assert_eq!(effect, Effect::Quit, "closes, as 1.0.16 does");
    let held = n.updater.setup_held.as_ref().expect("held as checked for as long as this copy lives");
    assert!(std::fs::OpenOptions::new().write(true).open(held.path()).is_err());
    drop(n);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_real_machine_updates_this_programs_own_folder() {
    let m = Machine::real();
    let exe = std::env::current_exe().unwrap();
    assert_eq!(m.exe.as_deref(), Some(exe.as_path()));
    assert_eq!(m.dir().as_deref(), exe.parent());
    assert_eq!(m.setup_parent, std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("Sprawl")));
    // and a test's default is inert: no folder to change
    assert!(Machine::default().exe.is_none());
}

#[test]
fn the_pictures_states_say_1_0_16s_words() {
    assert_eq!(update_picture_status(None).unwrap(), (String::new(), false));
    assert_eq!(update_picture_status(Some("failed")).unwrap(), ("The update didn't work: sprawl.exe didn't download intact; nothing was changed".to_string(), true));
    let (said, warn) = update_picture_status(Some("setup-failed")).unwrap();
    assert!(said.starts_with("Setup ended with a problem (exit code 2)") && warn);
    for progress in ["downloading", "setup", "waiting"] {
        assert!(!update_picture_status(Some(progress)).unwrap().1, "{progress} is under way, not a failure");
    }
    assert!(update_picture_status(Some("nonsense")).is_err());
}

#[test]
fn the_bar_fits_with_each_state_in_both_themes_and_scales() {
    for state in ["downloading", "setup", "waiting", "failed", "setup-failed"] {
        for (dark, scale) in [(true, 1.0), (false, 1.0), (true, 1.5), (false, 1.5)] {
            let (mut n, _messages) = offering(Machine::inert());
            let (said, warn) = update_picture_status(Some(state)).unwrap();
            n.page.update_bar.as_mut().unwrap().set_status(&said, warn);
            paint(&mut n, dark, scale);
            let bar = n.page.update_bar.as_ref().unwrap();
            let r = bar.rect();
            assert!(r.x >= 0.0 && r.y >= 100.0 && r.right() <= 1360.0 - 20.0 + 0.5, "{state}: {r:?}");
            for b in [Btn::Now, Btn::Later, Btn::Skip] {
                let br = bar.button(b);
                assert!(br.x >= r.x && br.right() <= r.right() && br.bottom() <= r.bottom(), "{state} {b:?} {br:?} inside {r:?}");
            }
        }
    }
}

// Review round 1 (PR 45).

#[test]
fn a_copy_not_running_as_sprawl_exe_refuses_to_swap_and_touches_nothing() {
    let (dir, _cleanup) = copy_in_temp("preview-name");
    let seen = Arc::new(Seen::default());
    let mut m = machine(&dir, NEW, 2, true, &seen);
    m.exe = Some(dir.join("sprawl-next.exe"));
    let (mut n, messages) = offering(m);
    assert_eq!(press_update(&mut n), Effect::None);
    assert_eq!(says(&n), "This copy of Sprawl runs as sprawl-next.exe, not sprawl.exe, so it can't update itself. Get the new version from github.com/Kaan88/sprawl/releases.");
    assert!(n.page.update_bar.as_ref().unwrap().says_warning());
    assert!(seen.asked.lock().unwrap().is_empty(), "no question about the others");
    assert!(!n.updater.applying && !n.updater.working);
    // and files staged some other way are never swapped in by it
    let staged = vec![("sprawl.exe".to_string(), dir.join(".sprawl-update").join("sprawl.exe"), sha256_hex(NEW))];
    std::fs::create_dir_all(dir.join(".sprawl-update")).unwrap();
    std::fs::write(&staged[0].1, NEW).unwrap();
    n.updater.applying = true;
    assert_eq!(n.update_answer(Answer::Staged("9.0.0".into(), staged, Vec::new())), Effect::None);
    assert!(says(&n).starts_with("This copy of Sprawl runs as sprawl-next.exe"));
    assert_eq!(std::fs::read(dir.join("sprawl.exe")).unwrap(), b"old sprawl.exe");
    assert_eq!((seen.fetched.load(Ordering::SeqCst), seen.stopped.load(Ordering::SeqCst)), (0, 0));
    assert!(seen.restarted.lock().unwrap().is_empty());
    assert!(messages.try_recv().is_err(), "no worker started");
    std::fs::remove_dir_all(dir).unwrap();
}

/// Files staged some other way reaching a copy its machine says runs as administrator (or
/// can't say) are never swapped in: refused as 1.0.16's per_user_only words it, before any
/// other step, whatever this test process itself runs as.
#[test]
fn staged_files_reaching_an_elevated_copy_are_refused_and_touch_nothing() {
    let (dir, _cleanup) = copy_in_temp("staged-elevated");
    let staged = vec![("sprawl.exe".to_string(), dir.join(".sprawl-update").join("sprawl.exe"), sha256_hex(NEW))];
    std::fs::create_dir_all(dir.join(".sprawl-update")).unwrap();
    std::fs::write(&staged[0].1, NEW).unwrap();
    let words = [
        (Some(true), apply::ELEVATED),
        (None, apply::ELEVATION_UNKNOWN),
    ];
    for (elevation, said) in words {
        let seen = Arc::new(Seen::default());
        let mut m = machine(&dir, NEW, 2, true, &seen);
        m.elevation = Arc::new(move || elevation);
        let (mut n, messages) = offering(m);
        n.updater.applying = true;
        assert_eq!(n.update_answer(Answer::Staged("9.0.0".into(), staged.clone(), Vec::new())), Effect::None);
        assert_eq!(says(&n), said, "{elevation:?}");
        assert!(n.page.update_bar.as_ref().unwrap().says_warning());
        assert!(!n.updater.applying && !n.updater.working);
        assert_eq!(std::fs::read(dir.join("sprawl.exe")).unwrap(), b"old sprawl.exe");
        assert_eq!((seen.fetched.load(Ordering::SeqCst), seen.stopped.load(Ordering::SeqCst)), (0, 0), "{elevation:?}");
        assert!(seen.asked.lock().unwrap().is_empty() && seen.restarted.lock().unwrap().is_empty());
        assert!(messages.try_recv().is_err(), "no worker started");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn setups_download_waits_for_the_starts_clean_up_of_old_downloads() {
    if !not_elevated() {
        return;
    }
    let (dir, _cleanup) = copy_in_temp("setup-after-cleanup");
    let seen = Arc::new(Seen::default());
    let mut m = machine(&dir, b"setup", 0, true, &seen);
    m.all_users = Arc::new(|| true);
    let cleaned = Arc::new(AtomicBool::new(false));
    let at_fetch = Arc::new(Mutex::new(Vec::new()));
    let (c, f) = (cleaned.clone(), at_fetch.clone());
    m.fetch = Arc::new(move |_, _, permit| {
        permit()?;
        f.lock().unwrap().push(c.load(Ordering::SeqCst));
        Ok(b"setup".to_vec())
    });
    let (mut n, messages) = offering(m);
    let done = cleaned.clone();
    n.updater.cleaning = Some(std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        done.store(true, Ordering::SeqCst);
    }));
    press_update(&mut n);
    next_step(&mut n, &messages);
    assert_eq!(at_fetch.lock().unwrap().as_slice(), [true], "Setup was fetched only after the clean-up had finished");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_hand_off_whose_look_cannot_go_is_dropped_and_never_installs_later_by_itself() {
    let (dir, _cleanup) = copy_in_temp("resume-offline");
    let seen = Arc::new(Seen::default());
    let (mut n, _, _, messages) = window(Ok(None));
    n.updater = crate::updates::Updater::with_look(|| Ok(Some(two_oh())));
    n.updater.machine = machine(&dir, NEW, 0, true, &seen);
    n.updater.resume = Some("9.0.0".into());
    n.page.settings.remember("offline", "1");
    let now = Instant::now();
    n.update_tick(now, |_| {});
    assert!(!n.updater.running);
    assert!(n.updater.resume.is_none(), "the hand-off is used up");
    // back online, the daily look finds that version: offered, not installed
    n.page.settings.remember("offline", "0");
    n.update_tick(now + sprawl_shell::update_logic::AGAIN, |_| {});
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert!(n.page.update_bar.is_some());
    assert_eq!(seen.waited.load(Ordering::SeqCst), 0);
    assert!(!n.updater.applying && !n.updater.working, "nothing runs without a press");
    if let Some(c) = n.updater.cleaning.take() {
        c.join().unwrap();
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn everything_is_kept_when_the_window_hides_for_setup_and_nothing_after_setup_ends() {
    let (mut n, _, written, _messages) = window(Ok(None));
    // a history save still running, as a close would wait for it
    n.snapshot_saves.push(std::thread::spawn(|| {}));
    n.update_saves_before(&Effect::Hide, Some("10,10,1360,860,0".into()));
    assert!(crate::updates_tests::wrote(&written, PLACE_KEY, "10,10,1360,860,0"), "the place is kept before hiding");
    assert!(n.snapshot_saves.is_empty(), "the close's saves were waited for");
    n.snapshot_saves.push(std::thread::spawn(|| {}));
    let before = written.lock().unwrap().len();
    n.update_saves_before(&Effect::Exit, None);
    assert_eq!(n.snapshot_saves.len(), 1, "after Setup ended, this copy saves nothing more");
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(written.lock().unwrap().len(), before);
}

#[test]
fn progress_reads_as_progress_and_failures_as_warnings() {
    if !not_elevated() {
        return;
    }
    let (dir, _cleanup) = copy_in_temp("colours");
    let seen = Arc::new(Seen::default());
    let (mut n, messages) = offering(machine(&dir, b"tampered", 0, true, &seen));
    press_update(&mut n);
    let Ok(Msg::Update(first)) = messages.recv_timeout(Duration::from_secs(10)) else { panic!("no progress") };
    assert!(matches!(first, Answer::Progress(_)));
    n.update_answer(first);
    assert!(says(&n).starts_with("Downloading 1 of 1: sprawl.exe"));
    assert!(!n.page.update_bar.as_ref().unwrap().says_warning(), "a download under way is not a failure");
    next_step(&mut n, &messages);
    assert!(says(&n).starts_with("The update didn't work:"));
    assert!(n.page.update_bar.as_ref().unwrap().says_warning());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_elevated_copys_hand_off_reaches_the_window_through_1_0_16s_command_line() {
    let line: Vec<OsString> = ["--from-setup", "--resume-update", "9.0.0"].iter().map(OsString::from).collect();
    let sprawl_shell::legacy_args::Route::Open(rest) = sprawl_shell::legacy_args::route(&line) else { panic!("the hand-off opens the window") };
    let a = args_from(rest.into_iter()).unwrap();
    assert_eq!(a.resume.as_deref(), Some("9.0.0"));
    assert!(a.folders.is_empty(), "the version is not taken for a folder to scan");
}
