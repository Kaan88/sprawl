//! Restart as Administrator from the window (Options and the Advisor's button), Always Run as
//! Administrator, and a restart from the Advisor taken back at start. Every launch goes to the
//! thread's fake: no test starts a process or shows the UAC prompt.

use super::*;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use sprawl_shell::coverage::Coverage;
use sprawl_shell::elevate;

thread_local! {
    static ELEVATED: Cell<bool> = const { Cell::new(false) };
    static MAY: Cell<bool> = const { Cell::new(true) };
    static STARTS: Cell<bool> = const { Cell::new(true) };
    static LAUNCHED: RefCell<Vec<(isize, String)>> = const { RefCell::new(Vec::new()) };
}

fn is_elevated() -> bool {
    ELEVATED.get()
}

fn may_elevate() -> bool {
    MAY.get()
}

fn launch(owner: isize, args: &str) -> bool {
    LAUNCHED.with(|l| l.borrow_mut().push((owner, args.to_string())));
    STARTS.get()
}

const FAKE: ElevateIo = ElevateIo { is_elevated, may_elevate, launch };

/// Not elevated, may elevate, the prompt accepted, nothing launched yet.
fn fake(elevated: bool, may: bool, starts: bool) {
    ELEVATED.set(elevated);
    MAY.set(may);
    STARTS.set(starts);
    LAUNCHED.with(|l| l.borrow_mut().clear());
}

fn launched() -> Vec<(isize, String)> {
    LAUNCHED.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// What a restart carried to the Advisor: the ticks and how many were left behind.
type Carried = Rc<RefCell<Option<(HashSet<String>, usize)>>>;

/// A stand-in for the Advisor's body: its ticks, a refusal, and what a restart carried to it.
#[derive(Default)]
struct Advisor {
    ticks: Vec<String>,
    refusal: Option<&'static str>,
    carried: Carried,
}

impl tabs::Body for Advisor {
    fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
    fn restart_refusal(&self) -> Option<&'static str> {
        self.refusal
    }
    fn restart_ticks(&self) -> Option<Vec<String>> {
        Some(self.ticks.clone())
    }
    fn carry_over(&mut self, ticks: HashSet<String>, left: usize) {
        *self.carried.borrow_mut() = Some((ticks, left));
    }
}

/// A window with the fake seam and the scan's roots `roots` (as its coverage records them).
fn window(roots: &[&str]) -> Next {
    let mut n = next();
    n.elevate = FAKE;
    let c = Coverage { roots: roots.iter().map(PathBuf::from).collect(), skips: Vec::new(), elevated: false, network: 0, unknown: 0 };
    n.page.header.coverage = Some((c, SystemTime::now()));
    n
}

#[test]
fn a_test_window_starts_nothing() {
    // `main` alone puts the system's in: the window's own seam is checked before it is asked
    let n = next();
    let none = ElevateIo::NONE;
    assert!(std::ptr::fn_addr_eq(n.elevate.launch, none.launch) && std::ptr::fn_addr_eq(n.elevate.may_elevate, none.may_elevate) && std::ptr::fn_addr_eq(n.elevate.is_elevated, none.is_elevated));
    let none = settings_data::AdminIo::NONE;
    assert!(std::ptr::fn_addr_eq(n.admin_io.set, none.set) && std::ptr::fn_addr_eq(n.admin_io.get, none.get));
    assert!(n.advisor_restart.is_none());
}

#[test]
fn the_welcome_restart_is_keyboard_reachable_before_the_inventory_and_after_it() {
    let mut n = Next::new(Page::new(true, false, &Settings::default(), false), None, Vec::new(), false, None, Marks::default());
    n.elevate = FAKE;
    let pane = Rect::new(0.0, 0.0, 900.0, 500.0);
    let mut bitmap = mdshared_text::Bitmap::new(900, 500);
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut painter = Painter::new(&mut bitmap, &mut gfx, 1.0);
    let key = |name| mdshared_ui::host::KeyPress { name: Some(name), mods: Mods::default(), text: None, repeat: false };
    for (elevated, live) in [(false, true), (true, true), (false, false)] {
        fake(elevated, true, false);
        n.profile = live;
        n.apply_startup_settings(&Settings::default(), Instant::now());
        assert!(n.page.welcome_shown());
        for refresh in [false, true] {
            if refresh {
                n.page.welcome.refresh_inventory(welcome::fixture());
            }
            n.page.welcome.paint(&mut painter, pane, &n.page.pal, &n.page.ink, None, None);
            let action = welcome::Action::RestartAdmin;
            n.page.welcome.focused = Some(action);
            let enter = n.welcome_key(pane, &key(KeyName::Enter));
            assert_eq!(matches!(enter, Some(welcome::KeyAction::Activate(welcome::Action::RestartAdmin))), live && !elevated);
        }
        if live && !elevated {
            assert!(!n.restart_admin(7));
            assert_eq!(launched(), [(7, String::new())]);
        }
    }
}

#[test]
fn the_restart_carries_the_scan_s_roots_quoted() {
    fake(false, true, true);
    let roots = [r"C:\", r"D:\My Files\Photos 2026", r"E:\trailing\\"];
    let mut n = window(&roots);
    assert!(n.restart_admin(7), "started: the window closes");
    let want = elevate::restart_args(&roots.map(PathBuf::from), None).unwrap();
    assert_eq!(launched(), [(7, want.clone())]);
    assert_eq!(want, r#""C:\\" "D:\My Files\Photos 2026" "E:\trailing\\\\""#);
}

#[test]
fn already_elevated_not_allowed_and_declined_say_1_0_16_s_words_and_stay() {
    for (elevated, starts, said) in [(true, true, "Sprawl is already running as administrator."), (false, false, "Sprawl didn't restart as administrator.")] {
        fake(elevated, true, starts);
        let mut n = window(&[r"C:\"]);
        assert!(!n.restart_admin(0));
        assert_eq!(n.page.said.as_deref(), Some(said));
        assert_eq!(launched().len(), usize::from(!elevated), "the prompt is asked for only when it may be");
        assert!(n.page.help_card.is_none());
    }
    // a copy that may not elevate: why, and 1.0.16's offer to install for all users
    fake(false, false, true);
    let mut n = window(&[r"C:\"]);
    assert!(!n.restart_admin(0));
    assert_eq!(n.page.help_card.as_ref().map(|c| &c.content), Some(&help::Content::AllUsers));
    assert!(launched().is_empty());
}

#[test]
fn a_file_operation_holds_the_restart_and_too_many_folders_are_refused() {
    fake(false, true, true);
    let mut n = window(&[r"C:\"]);
    let why = elevate::admin_restart_refusal(true, false, false, false).unwrap();
    n.page.slots[page::ADVISOR_TAB] = tabs::Slot::built(Advisor { refusal: Some(why), ..Advisor::default() });
    // from any tab: the restart would end this copy in the middle of it
    assert!(!n.restart_admin(0));
    assert_eq!(n.page.said.as_deref(), Some(why));
    assert!(launched().is_empty());
    let long: Vec<String> = (0..200).map(|i| format!(r"C:\{}\{i}", "y".repeat(200))).collect();
    let mut n = window(&long.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(!n.restart_admin(0));
    assert_eq!(n.page.said.as_deref(), Some(elevate::TOO_MANY_FOLDERS));
    assert!(launched().is_empty());
}

#[test]
fn from_the_advisor_its_ticks_go_along_and_from_another_tab_they_do_not() {
    fake(false, true, true);
    let ticks = vec![r"c:\users\me\appdata\local\temp".to_string(), r"d:\build cache\".to_string()];
    let mut n = window(&[r"C:\"]);
    n.page.slots[page::ADVISOR_TAB] = tabs::Slot::built(Advisor { ticks: ticks.clone(), ..Advisor::default() });
    n.show_tab_at(Instant::now(), page::TREE_TAB);
    assert!(n.restart_admin(0));
    assert_eq!(launched()[0].1, r#""C:\\""#);
    n.show_tab_at(Instant::now(), page::ADVISOR_TAB);
    assert!(n.restart_admin(0));
    assert_eq!(launched()[0].1, elevate::restart_args(&[PathBuf::from(r"C:\")], Some(&ticks)).unwrap());
    // no scan: nothing to scan again, so no --advisor either
    let mut n = next();
    n.elevate = FAKE;
    n.page.slots[page::ADVISOR_TAB] = tabs::Slot::built(Advisor { ticks, ..Advisor::default() });
    n.show_tab_at(Instant::now(), page::ADVISOR_TAB);
    assert!(n.restart_admin(0));
    assert_eq!(launched()[0].1, "");
}

#[test]
fn a_restart_from_the_advisor_opens_it_again_with_its_ticks_waiting() {
    let carried = Rc::new(RefCell::new(None));
    let start = |folders: Vec<PathBuf>| {
        let mut n = Next::new(Page::new(true, false, &Settings::default(), false), None, folders, false, None, Marks::default());
        n.page.slots[page::ADVISOR_TAB] = tabs::Slot::built(Advisor { carried: carried.clone(), ..Advisor::default() });
        let a = args_from([r"D:\Data", "--advisor", "--tick", r"D:\Data\Cache", "--ticks-left", "4"].into_iter().map(std::ffi::OsString::from)).unwrap();
        assert!(a.advisor_restart && a.advisor.is_empty(), "1.0.16's flag, not a picture's step");
        n.advisor_restart = Some((elevate::carried_ticks(&a.ticks), a.ticks_left));
        let source = n.apply_startup_settings(&Settings::default(), Instant::now());
        (n, source)
    };
    let (n, source) = start(vec![PathBuf::from(r"D:\Data")]);
    assert_eq!(n.page.tab, page::ADVISOR_TAB);
    assert!(matches!(source, Some(Source::Folder(ref f)) if f == Path::new(r"D:\Data")), "the folder is scanned again");
    assert_eq!(carried.borrow_mut().take(), Some((HashSet::from([r"d:\data\cache".to_string()]), 4)));
    // 1.0.16: only with a folder to scan
    let (n, _) = start(Vec::new());
    assert_ne!(n.page.tab, page::ADVISOR_TAB);
    assert!(carried.borrow().is_none());
}

#[test]
fn the_restart_flags_never_become_folders_and_a_picture_keeps_its_advisor_steps() {
    let a = args_from(["--elevated-restart", r"C:\x", "--advisor", "--tick", r"C:\x\a b", "--tick", r"C:\x\c", "--ticks-left", "2"].into_iter().map(std::ffi::OsString::from)).unwrap();
    assert_eq!(a.folders, [PathBuf::from(r"C:\x")]);
    assert!(a.elevated_restart && a.advisor_restart);
    assert_eq!(a.ticks, [PathBuf::from(r"C:\x\a b"), PathBuf::from(r"C:\x\c")]);
    assert_eq!(a.ticks_left, 2);
    let a = args_from(["--screenshot", "out.png", "--advisor", "entry:admin"].into_iter().map(std::ffi::OsString::from)).unwrap();
    assert_eq!(a.advisor, ["entry:admin"]);
    assert!(!a.advisor_restart);
}

/// Whether the Options menu, as the window has it now, shows row `cmd` ticked, and live.
fn options_row(n: &mut Next, cmd: Cmd) -> (bool, bool) {
    assert!(n.page.strip.open_menu(1));
    let menu = n.page.strip.cascade().unwrap().menu(0).unwrap();
    let item = menu.items.iter().find(|i| i.id == cmd).expect("the row");
    let row = (item.checked, item.enabled);
    n.page.strip.close();
    row
}

#[test]
fn the_options_rows_are_live_and_always_run_is_the_setting() {
    let mut n = next();
    assert_eq!(options_row(&mut n, Cmd::RestartAdmin), (false, true));
    assert_eq!(options_row(&mut n, Cmd::AlwaysAdmin), (false, true));
    n.toggle_always_admin();
    assert_eq!(n.page.settings.bool("oAlwaysAdmin"), Some(true));
    assert!(n.settings_applied.contains_key("oAlwaysAdmin"), "handed to the window's settings writer");
    assert_eq!(options_row(&mut n, Cmd::AlwaysAdmin), (true, true));
    n.toggle_always_admin();
    assert_eq!(n.page.settings.bool("oAlwaysAdmin"), Some(false));
    assert_eq!(options_row(&mut n, Cmd::AlwaysAdmin), (false, true));
}

#[test]
fn always_run_on_in_a_copy_that_may_not_elevate_says_why_at_start() {
    fake(false, false, true);
    let mut n = next();
    n.elevate = FAKE;
    let mut s = Settings::default();
    s.set("oAlwaysAdmin", "1");
    n.apply_startup_settings(&s, Instant::now());
    assert_eq!(n.page.help_card.as_ref().map(|c| &c.content), Some(&help::Content::AllUsers), "why, and the offer, at start");
    // a copy that may: nothing is said here (the restart was asked for before the window)
    fake(false, true, true);
    let mut n = next();
    n.elevate = FAKE;
    n.apply_startup_settings(&s, Instant::now());
    assert_eq!(n.page.said, None);
    assert!(n.page.help_card.is_none());
    assert!(launched().is_empty(), "nothing is started once the window is up");
}

/// Turning "Clean-up commands from your own folders" off takes effect at Save, as 1.0.16's
/// `admin_flags`: a clean-up already running holds tool commands back from then on.
#[test]
fn saving_the_clean_up_commands_switch_applies_it_at_once() {
    fn get(_: &str) -> bool {
        false
    }
    fn set(_: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    use std::sync::atomic::Ordering::Relaxed;
    let before = sprawl_advisor::ELEVATED_USER_TOOLS.load(Relaxed);
    sprawl_advisor::ELEVATED_USER_TOOLS.store(true, Relaxed);
    let mut n = next();
    n.admin_io = settings_data::AdminIo { get, set };
    let env = |_: &Page| settings_data::Env { elevated: true, admin: vec![("adminUserTools", true)], ..settings_data::Env::demo() };
    assert!(n.open_settings_section(sprawl_shell::prefs::Sec::Scanning, true, env));
    let dir = temp("admin-tools");
    let sp = n.settings_open.as_mut().unwrap();
    sp.draft.store = settings_data::Store::File(dir.path().join("Sprawl").join("settings.ini"));
    sp.draft.set("adminUserTools", "0");
    let out = sp.save();
    assert_eq!(out, settings_page::Outcome::Saved(vec!["adminUserTools"]));
    n.route_settings_outcome(&WINDOW, out, |_, _| {});
    let now = sprawl_advisor::ELEVATED_USER_TOOLS.load(Relaxed);
    sprawl_advisor::ELEVATED_USER_TOOLS.store(before, Relaxed);
    assert!(!now, "off at once, as the store holds it");
}

#[test]
fn settings_saves_the_permissions_through_the_window_s_store() {
    fn get(_: &str) -> bool {
        true
    }
    fn set(_: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    let mut n = next();
    n.admin_io = settings_data::AdminIo { get, set };
    assert!(n.open_settings_section(sprawl_shell::prefs::Sec::Scanning, true, |_| settings_data::Env::demo()));
    let io = n.settings_open.as_ref().unwrap().draft.env.admin_io;
    assert!(std::ptr::fn_addr_eq(io.set, set as fn(&str, bool) -> Result<(), String>) && std::ptr::fn_addr_eq(io.get, get as fn(&str) -> bool));
}

/// A Delete of the window's own (Tree View, File View, the Advisor's direct one) holds the
/// restart as a clean-up does (1.0.16's `admin_restart_refusal`: the restart ends this copy).
#[test]
fn a_running_delete_holds_the_restart() {
    fake(false, true, true);
    let mut n = window(&[r"C:\"]);
    n.page.deleting.pretend_running();
    assert!(!n.restart_admin(0));
    assert_eq!(n.page.said.as_deref(), Some("A Delete is running: restart as administrator when it has finished."));
    assert!(launched().is_empty());
}
