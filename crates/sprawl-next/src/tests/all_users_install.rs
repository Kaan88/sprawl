//! "Install Sprawl for all users?"'s Install, as 1.0.16's `install_for_all_users`: the latest
//! release looked for, its Setup downloaded and checked and run as administrator, through the
//! update's own steps (`sprawl_shell::update_apply`). Nothing here goes online, runs Setup or
//! starts a copy of Sprawl: the looks and every outside step are fakes, Setup is downloaded into
//! a temp folder and never run (a Setup that "ran" is `cmd /c exit <code>`).
//!
//! Only "Install for all users"'s own look goes on to Setup: after an install that ended any
//! way, or with its flag left set, a Check for Updates offers the bar and never runs Setup.

use super::*;
use crate::update_steps::{Effect, Machine};
use crate::updates::{self, Answer};
use crate::updates_tests::window;
use sprawl_install::{sha256_hex, FileEntry};
use sprawl_shell::update_apply as apply;
use sprawl_shell::update_logic::{self as logic, Avail};
use std::sync::mpsc::Receiver;
use std::sync::Mutex;

const SETUP: &[u8] = b"the release's Setup";

fn not_elevated() -> bool {
    sprawl_core::elevation().ok() == Some(false)
}

/// A release of `version` offering its Setup (`SETUP`).
fn release(version: &str) -> Avail {
    let entry = FileEntry { name: sprawl_install::setup_name(version), sha256: sha256_hex(SETUP), size: SETUP.len() as u64 };
    Avail { version: version.into(), notes: String::new(), files: Vec::new(), setup: Some((entry, "https://x/setup".into())) }
}

/// The latest release, 9.0.0, newer than this copy.
fn latest() -> Avail {
    release("9.0.0")
}

/// What the fakes saw: Setup's runs (its file and arguments).
#[derive(Default)]
struct Seen {
    setups: Mutex<Vec<(PathBuf, String)>>,
}

type Run = Option<Option<std::os::windows::io::OwnedHandle>>;

/// A window whose Check for Updates finds `latest()` and whose all-users look answers `look`;
/// Setup downloads into a temp folder of its own, and `run` stands for running it as
/// administrator (None: the prompt was declined; Some(None): started, no process to wait on).
fn window_with(tag: &str, look: Result<Option<Avail>, String>, run: Run) -> (sprawl_core::local::OwnedDir, Next, Receiver<Msg>, Arc<Seen>, PathBuf) {
    let (mut n, _, _, messages) = window(Ok(Some(latest())));
    let cleanup = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), &format!("sprawl-next-all-users-{tag}")).unwrap();
    let parent = cleanup.path().join("setup");
    let seen = Arc::new(Seen::default());
    let mut m = Machine::inert();
    m.setup_parent = Some(parent.clone());
    m.fetch = Arc::new(|_, _, permit| { permit()?; Ok(SETUP.to_vec()) });
    let s = seen.clone();
    let run = Mutex::new(Some(run));
    m.run_setup = Arc::new(move |_, path, args| {
        s.setups.lock().unwrap().push((path.to_path_buf(), args.to_string()));
        run.lock().unwrap().take().flatten()
    });
    n.updater.machine = m;
    n.updater.look_all = Arc::new(move |permit| { permit()?; look.clone() });
    (cleanup, n, messages, seen, parent)
}

#[test]
fn equal_tags_get_distinct_owned_setup_parents() {
    let (first, n1, _, _, p1) = window_with("busy", Ok(None), None);
    let (second, n2, _, _, p2) = window_with("busy", Ok(None), None);
    assert_ne!(p1, p2);
    let root1 = first.path().to_path_buf();
    let root2 = second.path().to_path_buf();
    drop((n1, n2));
    drop((first, second));
    assert!(!root1.exists() && !root2.exists());
}

/// `cmd /c exit <code>`: a stand-in for Setup that ends with `code`.
fn ends_with(code: u32) -> std::os::windows::io::OwnedHandle {
    let child = std::process::Command::new(std::env::var_os("ComSpec").unwrap()).args(["/c", &format!("exit {code}")]).spawn().unwrap();
    std::os::windows::io::OwnedHandle::from(child)
}

/// The next answer a worker posts, given to the window (progress lines too): its effect.
fn next_step(n: &mut Next, messages: &Receiver<Msg>) -> Effect {
    loop {
        let Ok(Msg::Update(answer)) = messages.recv_timeout(Duration::from_secs(10)) else { panic!("nothing was posted") };
        let progress = matches!(answer, Answer::Progress(_));
        let effect = n.update_answer(answer);
        if !progress {
            return effect;
        }
    }
}

/// No look and no step of an update was posted.
fn quiet(messages: &Receiver<Msg>) {
    if let Ok(Msg::Update(_)) = messages.recv_timeout(Duration::from_millis(200)) {
        panic!("an update look or step was posted");
    }
}

/// The offer shown and drawn, as the window shows it: where its Install and No are.
fn open_offer(n: &mut Next) -> (Rect, Rect) {
    n.show_help_card(help::Content::AllUsers);
    let (pal, ink) = crate::look::page_colors(true, false);
    let mut bitmap = mdshared_text::Bitmap::new(1360, 860);
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut p = Painter::new(&mut bitmap, &mut gfx, 1.0);
    n.page.help_card.as_mut().unwrap().paint(&mut p, Rect::new(0.0, 0.0, 1360.0, 860.0), &pal, &ink, false);
    n.page.help_card.as_ref().unwrap().buttons()
}

/// A press and release on `r`, through the window's card handling.
fn click(n: &mut Next, r: Rect) {
    n.help_card_event(&Event::Press { x: r.cx(), y: r.cy(), button: Button::Left, clicks: 1 });
    n.help_card_event(&Event::Release { x: r.cx(), y: r.cy(), button: Button::Left });
}

/// The offer's Install for all users pressed and let go, as the window takes it.
fn press_install(n: &mut Next) {
    let (install, _) = open_offer(n);
    click(n, install);
    assert!(n.page.help_card.is_none(), "the card closes");
}

/// Nothing of an install that ended is left, and a Check for Updates that finds a release
/// offers it in the bar, as any update: Setup is not run again, and no step follows.
fn an_ordinary_look_offers_the_bar(n: &mut Next, messages: &Receiver<Msg>, seen: &Seen) {
    assert!(!n.updater.all_users && !n.updater.applying && !n.updater.working, "nothing of the install is left");
    let setups = seen.setups.lock().unwrap().len();
    n.page.update_bar = None;
    n.update_look(true);
    assert_eq!(next_step(n, messages), Effect::None);
    assert!(n.page.update_bar.is_some(), "offered in the bar");
    quiet(messages);
    assert_eq!(seen.setups.lock().unwrap().len(), setups, "Setup is not run");
}

#[test]
fn the_card_s_install_is_chosen_only_by_its_own_press_and_no_is_the_default() {
    let (pal, ink) = crate::look::page_colors(false, false);
    let mut bitmap = mdshared_text::Bitmap::new(1360, 860);
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut p = Painter::new(&mut bitmap, &mut gfx, 1.0);
    let mut card = help::Card::new(help::Content::AllUsers);
    card.paint(&mut p, Rect::new(0.0, 0.0, 1360.0, 860.0), &pal, &ink, false);
    let (install, no) = card.buttons();
    assert!(install.w > 0.0 && install.right() < no.x);
    // No, Enter and Esc close it without installing
    for event in [key(KeyName::Enter, false, false), key(KeyName::Escape, false, false)] {
        let mut card = help::Card::new(help::Content::AllUsers);
        card.paint(&mut p, Rect::new(0.0, 0.0, 1360.0, 860.0), &pal, &ink, false);
        assert!(card.event(&event));
        assert!(!card.install_chosen);
    }
    assert!(!card.event(&Event::Press { x: no.cx(), y: no.cy(), button: Button::Left, clicks: 1 }));
    assert!(card.event(&Event::Release { x: no.cx(), y: no.cy(), button: Button::Left }));
    assert!(!card.install_chosen);
    // a press that starts on Install and ends elsewhere does nothing
    let mut card = help::Card::new(help::Content::AllUsers);
    card.paint(&mut p, Rect::new(0.0, 0.0, 1360.0, 860.0), &pal, &ink, false);
    assert!(!card.event(&Event::Press { x: install.cx(), y: install.cy(), button: Button::Left, clicks: 1 }));
    assert!(!card.event(&Event::Release { x: 5.0, y: 5.0, button: Button::Left }));
    assert!(!card.install_chosen);
    // the other cards have no second button
    let mut card = help::Card::new(help::Content::Shortcuts);
    card.paint(&mut p, Rect::new(0.0, 0.0, 1360.0, 860.0), &pal, &ink, false);
    assert!(!card.event(&Event::Press { x: install.cx(), y: install.cy(), button: Button::Left, clicks: 1 }));
    assert!(!card.event(&Event::Release { x: install.cx(), y: install.cy(), button: Button::Left }));
    assert!(!card.install_chosen);
}

/// The window's card handling: Enter, Esc and No close the offer and look for nothing; its
/// Install closes it and starts the all-users look.
#[test]
fn the_window_starts_the_install_only_from_the_offer_s_install() {
    let (_cleanup, mut n, messages, seen, _) = window_with("card", Err("GitHub didn't answer".into()), Some(None));
    for name in [KeyName::Enter, KeyName::Escape] {
        open_offer(&mut n);
        n.help_card_event(&key(name, false, false));
        assert!(n.page.help_card.is_none(), "the card closes");
        quiet(&messages);
        assert!(!n.updater.all_users && !n.updater.running);
    }
    let (_, no) = open_offer(&mut n);
    click(&mut n, no);
    assert!(n.page.help_card.is_none());
    quiet(&messages);
    assert!(!n.updater.all_users && !n.updater.running);
    press_install(&mut n);
    assert!(n.updater.all_users && n.updater.running);
    let Ok(Msg::Update(answer @ Answer::ForAllUsers(_))) = messages.recv_timeout(Duration::from_secs(10)) else { panic!("Install starts the all-users look") };
    assert_eq!(n.update_answer(answer), Effect::None);
    assert!(seen.setups.lock().unwrap().is_empty());
}

#[test]
fn install_looks_for_the_latest_release_and_runs_its_checked_setup_as_administrator() {
    if !not_elevated() {
        return;
    }
    // Setup started with no process to wait on: held, and this copy closes (1.0.16)
    let (_cleanup, mut n, messages, seen, parent) = window_with("ok", Ok(Some(latest())), Some(None));
    press_install(&mut n);
    assert_eq!(n.page.said.as_deref(), Some(updates::ALL_USERS_LOOKING));
    assert!(n.updater.all_users);
    // the look answers: Setup is downloaded and checked, then run
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(next_step(&mut n, &messages), Effect::Quit);
    let setups = seen.setups.lock().unwrap().clone();
    assert_eq!(setups.len(), 1);
    assert_eq!(setups[0].1, apply::SETUP_ARGS);
    assert_eq!(setups[0].0.file_name().unwrap().to_string_lossy(), sprawl_install::setup_name("9.0.0"));
    assert!(setups[0].0.starts_with(sprawl_core::canonical_root(&parent)) || setups[0].0.starts_with(&parent), "downloaded where the update downloads Setup");
    assert!(n.updater.setup_held.is_some(), "held as checked until this copy has closed");
    assert!(n.page.update_bar.is_none(), "no bar: its words are in the footer");
    assert_eq!(n.page.said.as_deref(), Some(apply::STARTING_SETUP));
    drop(n);
    let _ = std::fs::remove_dir_all(parent);
}

/// Every other way an install with a download ends says so, clears what it set, and leaves the
/// next Check for Updates to offer its bar.
#[test]
fn an_install_that_ends_any_other_way_leaves_nothing_for_the_next_update() {
    if !not_elevated() {
        return;
    }
    // the prompt declined: nothing ran
    let (_cleanup, mut n, messages, seen, parent) = window_with("declined", Ok(Some(latest())), None);
    press_install(&mut n);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(seen.setups.lock().unwrap().len(), 1);
    assert_eq!(n.page.said.as_deref(), Some(apply::SETUP_DECLINED));
    an_ordinary_look_offers_the_bar(&mut n, &messages, &seen);
    let _ = std::fs::remove_dir_all(parent);
    // a Setup that doesn't download intact is never run
    let (_cleanup, mut n, messages, seen, parent) = window_with("bad", Ok(Some(latest())), Some(None));
    n.updater.machine.fetch = Arc::new(|_, _, permit| { permit()?; Ok(b"something else".to_vec()) });
    press_install(&mut n);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert!(seen.setups.lock().unwrap().is_empty());
    assert!(n.page.said.as_deref().unwrap().starts_with("Sprawl couldn't be installed for all users: Setup didn't download intact"), "{:?}", n.page.said);
    an_ordinary_look_offers_the_bar(&mut n, &messages, &seen);
    let _ = std::fs::remove_dir_all(parent);
    // Setup ran and failed: the window comes back and says so
    let (_cleanup, mut n, messages, seen, parent) = window_with("failed", Ok(Some(latest())), Some(Some(ends_with(1))));
    press_install(&mut n);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(next_step(&mut n, &messages), Effect::Hide, "hidden while Setup runs");
    assert_eq!(next_step(&mut n, &messages), Effect::Show, "back when it failed");
    assert_eq!(n.page.said.as_deref(), Some(apply::setup_failed_words(1).as_str()));
    an_ordinary_look_offers_the_bar(&mut n, &messages, &seen);
    let _ = std::fs::remove_dir_all(parent);
    // a file operation started while Setup downloaded: Setup is not run
    let (_cleanup, mut n, messages, seen, parent) = window_with("busy", Ok(Some(latest())), Some(None));
    press_install(&mut n);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    n.page.deleting.pretend_running();
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(n.page.said.as_deref(), Some(apply::BUSY_SETUP));
    assert!(seen.setups.lock().unwrap().is_empty());
    an_ordinary_look_offers_the_bar(&mut n, &messages, &seen);
    let _ = std::fs::remove_dir_all(parent);
}

/// Only "Install for all users"'s own look goes on to Setup: with its flag left set, a Check
/// for Updates still offers its bar, and the flag is cleared.
#[test]
fn a_flag_left_set_never_sends_an_update_to_setup() {
    let (_cleanup, mut n, messages, seen, _) = window_with("stale", Ok(Some(latest())), Some(None));
    n.updater.all_users = true;
    n.update_look(true);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert!(n.page.update_bar.is_some(), "offered in the bar");
    assert!(!n.updater.all_users && !n.updater.applying && !n.updater.working);
    quiet(&messages);
    assert!(seen.setups.lock().unwrap().is_empty());
}

/// A latest release older than this copy is not installed: Setup has no check of its own.
#[test]
fn install_refuses_a_release_older_than_this_copy() {
    let (_cleanup, mut n, messages, seen, _) = window_with("older", Ok(Some(release("0.0.1"))), Some(None));
    press_install(&mut n);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(n.page.said.as_deref(), Some(updates::all_users_failed(&updates::all_users_older("0.0.1", logic::current())).as_str()));
    assert!(n.page.said.as_deref().unwrap().starts_with("Sprawl couldn't be installed for all users: the latest release, 0.0.1, is older than this copy"));
    quiet(&messages);
    assert!(seen.setups.lock().unwrap().is_empty());
    an_ordinary_look_offers_the_bar(&mut n, &messages, &seen);
}

/// No release, and a look that failed: said in 1.0.16's words, nothing downloaded or run.
#[test]
fn no_release_or_a_failed_look_says_so_and_changes_nothing() {
    for (look, why) in [(Ok(None), updates::ALL_USERS_NONE.to_string()), (Err("GitHub didn't answer".to_string()), "GitHub didn't answer".to_string())] {
        let (_cleanup, mut n, messages, seen, _) = window_with("none", look, Some(None));
        press_install(&mut n);
        assert_eq!(next_step(&mut n, &messages), Effect::None);
        assert_eq!(n.page.said.as_deref(), Some(updates::all_users_failed(&why).as_str()));
        assert!(n.page.said.as_deref().unwrap().starts_with("Sprawl couldn't be installed for all users: "));
        quiet(&messages);
        assert!(seen.setups.lock().unwrap().is_empty());
        an_ordinary_look_offers_the_bar(&mut n, &messages, &seen);
    }
}

#[test]
fn install_is_refused_where_1_0_16_refused_it() {
    let refused = |tag: &str, set: &dyn Fn(&mut Next), said: Option<&str>| {
        let (_cleanup, mut n, messages, seen, _) = window_with(tag, Ok(Some(latest())), Some(None));
        set(&mut n);
        n.install_for_all_users();
        assert_eq!(n.page.said.as_deref(), said, "{tag}");
        assert!(!n.updater.all_users, "{tag}");
        quiet(&messages);
        assert!(seen.setups.lock().unwrap().is_empty(), "{tag}");
        n
    };
    // a run that may change nothing (a picture, a timing run), and working offline
    let n = refused("sealed", &|n| n.saves = false, Some(updates::ALL_USERS_NOT_HERE));
    assert!(!n.updater.running);
    let n = refused("offline", &|n| n.page.settings.remember("offline", "1"), Some(updates::ALL_USERS_NOT_HERE));
    assert!(!n.updater.running);
    // a file operation runs
    let n = refused("busy", &|n| n.page.deleting.pretend_running(), Some(updates::ALL_USERS_BUSY));
    assert!(!n.updater.running);
    // an update being applied, a look out, a step of applying running: nothing, quietly
    refused("applying", &|n| n.updater.applying = true, None);
    refused("running", &|n| n.updater.running = true, None);
    refused("working", &|n| n.updater.working = true, None);
    // a test build's own all-users look never goes online
    assert!((crate::updates::Updater::default().look_all)(&mut || Ok(())).is_err());
}
