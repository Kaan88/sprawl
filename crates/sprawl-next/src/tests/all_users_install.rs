//! "Install Sprawl for all users?"'s Install, as 1.0.16's `install_for_all_users`: the latest
//! release looked for, its Setup downloaded and checked and run as administrator, through the
//! update's own steps (`sprawl_shell::update_apply`). Nothing here goes online, runs Setup or
//! starts a process: the look and every outside step are fakes, and Setup is downloaded into a
//! temp folder and never run.

use super::*;
use crate::update_steps::{Effect, Machine};
use crate::updates::{self, Answer};
use crate::updates_tests::window;
use sprawl_install::{sha256_hex, FileEntry};
use sprawl_shell::update_apply as apply;
use sprawl_shell::update_logic::Avail;
use std::sync::mpsc::Receiver;
use std::sync::Mutex;

const SETUP: &[u8] = b"the release's Setup";

fn not_elevated() -> bool {
    sprawl_core::elevation().ok() == Some(false)
}

/// The latest release, 2.0.0, with its Setup.
fn latest() -> Avail {
    let entry = FileEntry { name: sprawl_install::setup_name("2.0.0"), sha256: sha256_hex(SETUP), size: SETUP.len() as u64 };
    Avail { version: "2.0.0".into(), notes: String::new(), files: Vec::new(), setup: Some((entry, "https://x/setup".into())) }
}

/// What the fakes saw: Setup's runs (its file and arguments).
#[derive(Default)]
struct Seen {
    setups: Mutex<Vec<(PathBuf, String)>>,
}

/// A window whose all-users look answers `look`, Setup downloads into a temp folder of its own,
/// and `run` stands for running Setup as administrator.
fn window_with(tag: &str, look: Result<Option<Avail>, String>, run: Option<Option<std::os::windows::io::OwnedHandle>>) -> (Next, Receiver<Msg>, Arc<Seen>, PathBuf) {
    let (mut n, _, _, messages) = window(Ok(None));
    let parent = std::env::temp_dir().join(format!("sprawl-next-all-users-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&parent);
    let seen = Arc::new(Seen::default());
    let mut m = Machine::inert();
    m.setup_parent = Some(parent.clone());
    m.fetch = Arc::new(|_, _| Ok(SETUP.to_vec()));
    let s = seen.clone();
    let run = Mutex::new(Some(run));
    m.run_setup = Arc::new(move |_, path, args| {
        s.setups.lock().unwrap().push((path.to_path_buf(), args.to_string()));
        run.lock().unwrap().take().flatten()
    });
    n.updater.machine = m;
    n.updater.look_all = Arc::new(move || look.clone());
    (n, messages, seen, parent)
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

/// The offer's Install for all users pressed and let go on the card, as the window takes it.
fn press_install(n: &mut Next) {
    n.show_help_card(help::Content::AllUsers);
    let (pal, ink) = crate::look::page_colors(true, false);
    let mut bitmap = mdshared_text::Bitmap::new(1360, 860);
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut p = Painter::new(&mut bitmap, &mut gfx, 1.0);
    n.page.help_card.as_mut().unwrap().paint(&mut p, Rect::new(0.0, 0.0, 1360.0, 860.0), &pal, &ink, false);
    let (install, _) = n.page.help_card.as_ref().unwrap().buttons();
    let card = n.page.help_card.as_mut().unwrap();
    assert!(!card.event(&Event::Press { x: install.cx(), y: install.cy(), button: Button::Left, clicks: 1 }));
    assert!(card.event(&Event::Release { x: install.cx(), y: install.cy(), button: Button::Left }), "the card closes");
    assert!(card.install_chosen);
    // as the window's event loop does with a dismissed card
    n.page.help_card = None;
    n.install_for_all_users();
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
    for event in [Event::Key(mdshared_ui::host::KeyPress { name: Some(KeyName::Enter), mods: Mods::default(), text: None, repeat: false }), Event::Key(mdshared_ui::host::KeyPress { name: Some(KeyName::Escape), mods: Mods::default(), text: None, repeat: false })] {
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

#[test]
fn install_looks_for_the_latest_release_and_runs_its_checked_setup_as_administrator() {
    if !not_elevated() {
        return;
    }
    // Setup started with no process to wait on: held, and this copy closes (1.0.16)
    let (mut n, messages, seen, parent) = window_with("ok", Ok(Some(latest())), Some(None));
    press_install(&mut n);
    assert_eq!(n.page.said.as_deref(), Some(updates::ALL_USERS_LOOKING));
    assert!(n.updater.all_users);
    // the look answers: Setup is downloaded and checked, then run
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(next_step(&mut n, &messages), Effect::Quit);
    let setups = seen.setups.lock().unwrap().clone();
    assert_eq!(setups.len(), 1);
    assert_eq!(setups[0].1, apply::SETUP_ARGS);
    assert_eq!(setups[0].0.file_name().unwrap().to_string_lossy(), sprawl_install::setup_name("2.0.0"));
    assert!(setups[0].0.starts_with(sprawl_core::canonical_root(&parent)) || setups[0].0.starts_with(&parent), "downloaded where the update downloads Setup");
    assert!(n.updater.setup_held.is_some(), "held as checked until this copy has closed");
    assert!(n.page.update_bar.is_none(), "no bar: its words are in the footer");
    assert_eq!(n.page.said.as_deref(), Some(apply::STARTING_SETUP));
    drop(n);
    let _ = std::fs::remove_dir_all(parent);
}

#[test]
fn declined_or_failed_installs_say_so_in_1_0_16_s_words_and_change_nothing() {
    if !not_elevated() {
        return;
    }
    // the prompt declined: nothing ran, and it says so
    let (mut n, messages, seen, parent) = window_with("declined", Ok(Some(latest())), None);
    press_install(&mut n);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(seen.setups.lock().unwrap().len(), 1);
    assert_eq!(n.page.said.as_deref(), Some(apply::SETUP_DECLINED));
    assert!(!n.updater.all_users && !n.updater.applying);
    let _ = std::fs::remove_dir_all(parent);
    // no release, and a look that failed
    for (look, why) in [(Ok(None), updates::ALL_USERS_NONE.to_string()), (Err("GitHub didn't answer".to_string()), "GitHub didn't answer".to_string())] {
        let (mut n, messages, seen, parent) = window_with("none", look, None);
        press_install(&mut n);
        assert_eq!(next_step(&mut n, &messages), Effect::None);
        assert_eq!(n.page.said.as_deref(), Some(updates::all_users_failed(&why).as_str()));
        assert_eq!(n.page.said.as_deref().map(|s| s.starts_with("Sprawl couldn't be installed for all users: ")), Some(true));
        assert!(seen.setups.lock().unwrap().is_empty() && !n.updater.all_users);
        let _ = std::fs::remove_dir_all(parent);
    }
    // a Setup that doesn't download intact is never run
    let (mut n, messages, seen, parent) = window_with("bad", Ok(Some(latest())), Some(None));
    n.updater.machine.fetch = Arc::new(|_, _| Ok(b"something else".to_vec()));
    press_install(&mut n);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert_eq!(next_step(&mut n, &messages), Effect::None);
    assert!(seen.setups.lock().unwrap().is_empty());
    assert!(n.page.said.as_deref().unwrap().starts_with("Sprawl couldn't be installed for all users: Setup didn't download intact"), "{:?}", n.page.said);
    let _ = std::fs::remove_dir_all(parent);
}

#[test]
fn install_is_refused_where_1_0_16_refused_it() {
    // a run that may change nothing (a picture, a timing run)
    let (mut n, _messages, seen, _) = window_with("sealed", Ok(Some(latest())), Some(None));
    n.saves = false;
    n.install_for_all_users();
    assert_eq!(n.page.said.as_deref(), Some(updates::ALL_USERS_NOT_HERE));
    // working offline
    let (mut n, _messages, _, _) = window_with("offline", Ok(Some(latest())), Some(None));
    n.page.settings.remember("offline", "1");
    n.install_for_all_users();
    assert_eq!(n.page.said.as_deref(), Some(updates::ALL_USERS_NOT_HERE));
    // a file operation runs
    let (mut n, _messages, _, _) = window_with("busy", Ok(Some(latest())), Some(None));
    n.page.deleting.pretend_running();
    n.install_for_all_users();
    assert_eq!(n.page.said.as_deref(), Some(updates::ALL_USERS_BUSY));
    // an update is already being applied: nothing, quietly
    let (mut n, _messages, _, _) = window_with("applying", Ok(Some(latest())), Some(None));
    n.updater.applying = true;
    n.install_for_all_users();
    assert_eq!(n.page.said, None);
    assert!(!n.updater.all_users && !n.updater.running);
    assert!(seen.setups.lock().unwrap().is_empty());
}
