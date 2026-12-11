//! The installed copy's start in the new front end: 1.0.16's routes (`--uninstall`,
//! `--remove-per-user`) run their shared code, Setup's `--from-setup` start drops administrator
//! rights, the per-user copy opens the copy in Program Files, the window flags reach the window,
//! and the all-users offer. Every step goes to a fake machine: nothing starts, nothing is run or
//! removed, no registry is read.

use super::*;
use std::ffi::OsString;
use std::io;

/// A machine for tests: what it answers, and every step asked of it, in order.
#[derive(Default)]
struct Fake {
    elevated: bool,
    protected: bool,
    all_users: Option<PathBuf>,
    steps: Vec<String>,
}

impl sprawl_install::lifecycle::System for Fake {
    fn elevation(&self) -> io::Result<bool> {
        Ok(self.elevated)
    }
    fn is_protected_copy(&self) -> bool {
        self.protected
    }
    fn all_users_copy(&self) -> Option<PathBuf> {
        self.all_users.clone()
    }
    fn per_user_install(&self) -> bool {
        true
    }
    fn current_exe(&self) -> Option<PathBuf> {
        Some(PathBuf::from(r"C:\Program Files\Sprawl\sprawl.exe"))
    }
    fn launch_unelevated(&mut self, exe: &Path, args: &[&str]) -> io::Result<()> {
        self.steps.push(format!("unelevated {} {}", exe.display(), args.join(" ")).trim_end().to_string());
        Ok(())
    }
    fn spawn(&mut self, exe: &Path, args: &[OsString]) -> io::Result<()> {
        let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        self.steps.push(format!("spawn {} {}", exe.display(), args.join(" ")).trim_end().to_string());
        Ok(())
    }
    fn remove_per_user_install(&mut self) -> Result<(), String> {
        self.steps.push("uninstall per-user".into());
        Ok(())
    }
    fn explorer_menu_installed(&self) -> bool {
        false
    }
    fn set_explorer_menu(&mut self, on: bool) -> bool {
        self.steps.push(format!("menu {on}"));
        true
    }
}

fn words(line: &[&str]) -> Vec<OsString> {
    line.iter().map(OsString::from).collect()
}

#[test]
fn uninstall_and_the_per_user_helper_run_their_shared_code_and_end() {
    let route = sprawl_shell::legacy_args::route(&words(&["--uninstall", "/S"]));
    let mut asked = None;
    let mut m = Fake::default();
    assert_eq!(run_install_route(&route, &mut m, |quiet| asked = Some(quiet)), Some(0));
    assert_eq!(asked, Some(true), "the shared uninstall, quietly");
    let route = sprawl_shell::legacy_args::route(&words(&["--uninstall"]));
    let mut asked = None;
    assert_eq!(run_install_route(&route, &mut m, |quiet| asked = Some(quiet)), Some(0));
    assert_eq!(asked, Some(false));
    assert!(m.steps.is_empty());
    // the helper: only from Program Files, only unelevated
    let route = sprawl_shell::legacy_args::route(&words(&["--remove-per-user"]));
    for (protected, elevated, ran) in [(true, false, true), (true, true, false), (false, false, false)] {
        let mut m = Fake { protected, elevated, ..Fake::default() };
        assert_eq!(run_install_route(&route, &mut m, |_| panic!("not the uninstall")), Some(0), "it ends either way");
        assert_eq!(m.steps == ["uninstall per-user"], ran, "{protected} {elevated}");
        assert!(ran || m.steps.is_empty());
    }
    // anything else opens the window
    let route = sprawl_shell::legacy_args::route(&words(&[r"D:\Data"]));
    assert_eq!(run_install_route(&route, &mut Fake::default(), |_| panic!("not the uninstall")), None);
}

#[test]
fn the_window_flags_reach_the_window_through_the_routes() {
    let line = ["--elevated-restart", r"D:\Data", "--advisor", "--tick", r"D:\Data\a b", "--ticks-left", "3", "--from-setup"];
    let sprawl_shell::legacy_args::Route::Open(rest) = sprawl_shell::legacy_args::route(&words(&line)) else { panic!("opens the window") };
    let a = args_from(rest.into_iter()).unwrap();
    assert_eq!(a.folders, [PathBuf::from(r"D:\Data")]);
    assert!(a.elevated_restart && a.advisor_restart && a.from_setup);
    assert_eq!((a.ticks, a.ticks_left), (vec![PathBuf::from(r"D:\Data\a b")], 3));
    // Setup's start and an update's hand-off together: both reach the window
    let sprawl_shell::legacy_args::Route::Open(rest) = sprawl_shell::legacy_args::route(&words(&["--from-setup", "--resume-update", "2.0.1"])) else { panic!("opens the window") };
    let a = args_from(rest.into_iter()).unwrap();
    assert!(a.from_setup && a.folders.is_empty());
    assert_eq!(a.resume.as_deref(), Some("2.0.1"));
}

#[test]
fn setup_s_elevated_start_opens_again_as_the_user_and_reads_the_setting_only_then() {
    let pf = PathBuf::from(r"C:\Program Files\Sprawl\sprawl.exe");
    // a start Setup made, elevated, Always run off: again as the user, and this copy ends
    let mut m = Fake { elevated: true, protected: true, ..Fake::default() };
    assert!(installed_copy_steps(&mut m, &[], false, true, || false));
    assert_eq!(m.steps, [format!("unelevated {}", pf.display())]);
    // Always run on: stays elevated
    let mut m = Fake { elevated: true, protected: true, ..Fake::default() };
    assert!(!installed_copy_steps(&mut m, &[], false, true, || true));
    assert!(m.steps.is_empty());
    // not from Setup: the setting is not read at all
    let mut m = Fake { elevated: true, protected: true, ..Fake::default() };
    assert!(!installed_copy_steps(&mut m, &[], false, false, || panic!("the settings were read")));
    // the per-user copy with one in Program Files: that one opens, with this copy's arguments
    let mut m = Fake { all_users: Some(pf.clone()), ..Fake::default() };
    assert!(installed_copy_steps(&mut m, &words(&[r"D:\Data"]), false, false, || panic!("the settings were read")));
    assert_eq!(m.steps, [format!(r"spawn {} D:\Data", pf.display())]);
    // an update's hand-off stays in this copy (1.0.16: no redirect with --resume-update)
    let mut m = Fake { all_users: Some(pf.clone()), ..Fake::default() };
    assert!(!installed_copy_steps(&mut m, &words(&["--resume-update", "2.0.1"]), true, false, || panic!("the settings were read")));
    assert!(m.steps.is_empty());
}

/// The offer shows whole at the default size, at scale 1 and 1.5. (What its buttons do is
/// `all_users_install.rs`'s.)
#[test]
fn the_all_users_offer_fits() {
    for (w, h, scale) in [(1360.0, 860.0, 1.0), (1360.0, 860.0, 1.5)] {
        let mut card = help::Card::new(help::Content::AllUsers);
        let (pal, ink) = crate::look::page_colors(true, false);
        let mut bitmap = mdshared_text::Bitmap::new((w * scale) as u32, (h * scale) as u32);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut p = Painter::new(&mut bitmap, &mut gfx, scale);
        card.paint(&mut p, Rect::new(0.0, 0.0, w, h), &pal, &ink, false);
        assert!(!card.scrolls(), "the whole offer shows at once");
        let (install, no) = card.buttons();
        assert!(install.w > 0.0 && install.right() < no.x && no.right() <= w, "both buttons drawn, in the window");
    }
}

/// 1.0.16's order before the window: the DiskTree folders move, then the restart (which reads
/// the settings where they moved to), then the crash note. A run without its profile moves
/// nothing and never restarts; a restart ends this copy before anything else.
#[test]
fn the_start_moves_old_folders_then_restarts_then_notes_panics_in_1_0_16_s_order() {
    let run = |profile: bool, restarts: bool| {
        let steps = RefCell::new(Vec::new());
        let ended = profile_start(profile, || steps.borrow_mut().push("migrate"), || {
            steps.borrow_mut().push("restart");
            restarts
        }, || steps.borrow_mut().push("crash note"));
        (ended, steps.into_inner())
    };
    assert_eq!(run(true, false), (false, vec!["migrate", "restart", "crash note"]));
    assert_eq!(run(true, true), (true, vec!["migrate", "restart"]), "the elevated copy takes over");
    assert_eq!(run(false, false), (false, vec!["crash note"]), "a timed run moves nothing and never restarts");
    assert_eq!(run(false, true), (false, vec!["crash note"]));
}
