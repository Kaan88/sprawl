//! What a starting Sprawl does about the copies installed on this PC, as 1.0.16's `launch` and
//! `restart_elevated_first` did it, shared by both front ends:
//!
//! - **`--remove-per-user`** (the helper an elevated copy starts as the user): the per-user copy
//!   of 1.0.4 and before is removed, only from the copy in Program Files and only without
//!   administrator rights; then the helper ends, with no window.
//! - **Redirect:** the per-user copy, once Sprawl is installed for all users (an old shortcut, or
//!   "Scan with Sprawl" still pointing there), starts the copy in Program Files instead and ends.
//!   Elevated, it starts it as the user, never handing administrator rights on.
//! - **`--from-setup`:** Setup runs as administrator and, after an update Sprawl itself started,
//!   has no other user to start the new Sprawl as, so it comes up elevated: it starts itself
//!   again as the user and ends, unless "Always run as administrator" is on.
//! - **At start, from Program Files:** the per-user copy is removed, by its own uninstaller run as
//!   the user. Elevated, a helper started as the user does it, so that uninstaller (in a folder
//!   the user can change) never runs with administrator rights.
//! - **Before "Always run as administrator"'s restart:** the per-user copy is removed first, as
//!   the user (the elevated copy may run as another administrator account, whose profile doesn't
//!   hold it).
//!
//! Removing the per-user copy is its own Inno uninstaller's work (`machine::remove_per_user_install`,
//! which checks it is that install's own `unins*.exe`, in that install's folder, not this copy's);
//! nothing here deletes a file. Its uninstaller removes "Scan with Sprawl", which is put back
//! pointing at this copy when it was there.
//!
//! Every step asks the machine through a [`System`], so tests start no process, run no
//! uninstaller and read no registry.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// The helper's flag: started by an elevated copy, as the user, only to remove the per-user copy.
pub const REMOVE_PER_USER_ARG: &str = "--remove-per-user";
/// Setup's [Run] entries pass this (installer/sprawl.iss).
pub const FROM_SETUP_ARG: &str = "--from-setup";
/// Settings > Apps' Uninstall for copies of 0.2.0-0.2.2's own installer (`setup::uninstall`).
pub const UNINSTALL_ARG: &str = "--uninstall";

/// 1.0.16's command-line routes for the installed copy, which never open a window.
#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    /// `--uninstall` (first; `/S` anywhere is quiet): [`crate::setup::uninstall`]. Never in a
    /// picture run.
    Uninstall { quiet: bool },
    /// `--migrate-alert-task` (first): 1.0.1 started a copy with it; nothing is done now.
    MigrateAlertTask,
    /// `--remove-per-user` (anywhere): the helper ([`remove_per_user_helper`]), then the end.
    RemovePerUser,
    /// Anything else opens the window.
    Open,
}

/// Sorts `args` (the command line without the program's name) as 1.0.16's `main` and `launch`
/// did; `shot`: a picture run (`--screenshot`).
pub fn route(args: &[String], shot: bool) -> Route {
    match args.first().map(String::as_str) {
        Some(crate::setup::MIGRATE_ARG) => return Route::MigrateAlertTask,
        Some(UNINSTALL_ARG) if !shot => return Route::Uninstall { quiet: args.iter().any(|a| a == "/S") },
        _ => {}
    }
    if args.iter().any(|a| a == REMOVE_PER_USER_ARG) {
        return Route::RemovePerUser;
    }
    Route::Open
}

/// What these steps ask of the machine.
pub trait System {
    /// Windows' answer about this process's elevation (an error when it can't say).
    fn elevation(&self) -> io::Result<bool>;
    /// This copy runs from Program Files.
    fn is_protected_copy(&self) -> bool;
    /// The copy in Program Files, seen from the per-user install (`machine::all_users_copy`).
    fn all_users_copy(&self) -> Option<PathBuf>;
    /// A per-user install of 1.0.4 or before, other than this copy, is there.
    fn per_user_install(&self) -> bool;
    /// This program's own path.
    fn current_exe(&self) -> Option<PathBuf>;
    /// Starts `exe` as the signed-in user without administrator rights (`identity::launch_unelevated`).
    fn launch_unelevated(&mut self, exe: &Path, args: &[&str]) -> io::Result<()>;
    /// Starts `exe` with `args`, as this process is.
    fn spawn(&mut self, exe: &Path, args: &[OsString]) -> io::Result<()>;
    /// Runs the per-user copy's own uninstaller and waits for it (`machine::remove_per_user_install`).
    fn remove_per_user_install(&mut self) -> Result<(), String>;
    /// "Scan with Sprawl" is in Explorer's menu, and adding it (for this copy).
    fn explorer_menu_installed(&self) -> bool;
    fn set_explorer_menu(&mut self, on: bool) -> bool;
}

fn elevated(sys: &impl System) -> bool {
    sys.elevation().unwrap_or(false)
}

/// The per-user copy removed by its own uninstaller, run as the user; "Scan with Sprawl", which
/// it removes, put back pointing here when it was there. Why it failed, when it did.
pub fn remove_per_user_copy(sys: &mut impl System) -> Option<String> {
    let menu = sys.explorer_menu_installed();
    let failed = sys.remove_per_user_install().err();
    if let Some(e) = &failed {
        eprintln!("per-user copy: {e}");
    }
    if menu {
        sys.set_explorer_menu(true);
    }
    failed
}

/// `--remove-per-user`: the per-user copy is removed only from the copy in Program Files, only
/// when Windows says this process is not elevated (an unknown answer counts as elevated), and
/// never in a picture run. The caller then ends, with no window, whatever happened.
pub fn remove_per_user_helper(sys: &mut impl System, shot: bool) -> bool {
    if !shot && sys.elevation().ok() == Some(false) && sys.is_protected_copy() {
        remove_per_user_copy(sys);
        return true;
    }
    false
}

/// The per-user copy, once Sprawl is installed for all users: the copy in Program Files is
/// started instead (as the user when this one is elevated, with no arguments; else with this
/// copy's `args`). True when it started: this copy then ends. Never in a picture run or an
/// update's hand-off (`resume`).
pub fn redirect_to_all_users(sys: &mut impl System, shot: bool, resume: bool, args: &[OsString]) -> bool {
    if shot || resume {
        return false;
    }
    let Some(exe) = sys.all_users_copy() else { return false };
    if elevated(sys) {
        // never hand administrator rights on from this copy
        sys.launch_unelevated(&exe, &[]).is_ok()
    } else {
        sys.spawn(&exe, args).is_ok()
    }
}

/// `--from-setup` in an elevated copy, with "Always run as administrator" off: this program is
/// started again as the user (no arguments). True when it started: this copy then ends.
pub fn drop_admin_after_setup(sys: &mut impl System, shot: bool, from_setup: bool, always_admin: bool) -> bool {
    if !from_setup || shot || !elevated(sys) || always_admin {
        return false;
    }
    let Some(exe) = sys.current_exe() else { return false };
    sys.launch_unelevated(&exe, &[]).is_ok()
}

/// What [`remove_per_user_at_start`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum AtStart {
    /// Nothing to do (not from Program Files, no per-user copy, or a picture run).
    Nothing,
    /// The per-user copy's uninstaller was run here, as the user.
    Removed,
    /// Elevated: the helper was started as the user to do it.
    Helper,
    /// Elevated, and the helper didn't start (why).
    HelperFailed(String),
}

/// From Program Files with a per-user copy still installed: removed here when not elevated,
/// else by the `--remove-per-user` helper started as the user.
pub fn remove_per_user_at_start(sys: &mut impl System, shot: bool) -> AtStart {
    if shot || !sys.is_protected_copy() || !sys.per_user_install() {
        return AtStart::Nothing;
    }
    if !elevated(sys) {
        remove_per_user_copy(sys);
        return AtStart::Removed;
    }
    let Some(exe) = sys.current_exe() else { return AtStart::HelperFailed("this program's path is unknown".into()) };
    match sys.launch_unelevated(&exe, &[REMOVE_PER_USER_ARG]) {
        Ok(()) => AtStart::Helper,
        Err(e) => {
            eprintln!("per-user copy: {e}");
            AtStart::HelperFailed(e.to_string())
        }
    }
}

/// Before "Always run as administrator"'s restart (this copy not elevated): from Program Files,
/// the per-user copy is removed first, as the user. True when it was asked to.
pub fn remove_per_user_before_restart(sys: &mut impl System) -> bool {
    if sys.is_protected_copy() && sys.per_user_install() {
        remove_per_user_copy(sys);
        return true;
    }
    false
}

/// The machine itself: `machine`, `identity::launch_unelevated` and the process's own spawn;
/// the Explorer menu through the front end's own code (it lives in `sprawl-shell`).
pub struct Machine {
    pub explorer_menu_installed: fn() -> bool,
    pub set_explorer_menu: fn(bool) -> bool,
}

impl System for Machine {
    fn elevation(&self) -> io::Result<bool> {
        sprawl_core::elevation()
    }
    fn is_protected_copy(&self) -> bool {
        crate::machine::is_protected_copy()
    }
    fn all_users_copy(&self) -> Option<PathBuf> {
        crate::machine::all_users_copy()
    }
    fn per_user_install(&self) -> bool {
        crate::machine::per_user_install().is_some()
    }
    fn current_exe(&self) -> Option<PathBuf> {
        std::env::current_exe().ok()
    }
    fn launch_unelevated(&mut self, exe: &Path, args: &[&str]) -> io::Result<()> {
        sprawl_core::identity::launch_unelevated(exe, args).map(drop)
    }
    fn spawn(&mut self, exe: &Path, args: &[OsString]) -> io::Result<()> {
        std::process::Command::new(exe).args(args).spawn().map(drop)
    }
    fn remove_per_user_install(&mut self) -> Result<(), String> {
        crate::machine::remove_per_user_install(std::time::Duration::from_secs(60))
    }
    fn explorer_menu_installed(&self) -> bool {
        (self.explorer_menu_installed)()
    }
    fn set_explorer_menu(&mut self, on: bool) -> bool {
        (self.set_explorer_menu)(on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine for tests: what it answers, and every step asked of it, in order.
    #[derive(Default)]
    struct Fake {
        elevation: Option<bool>,
        protected: bool,
        all_users: Option<PathBuf>,
        per_user: bool,
        menu: bool,
        fails: bool,
        steps: Vec<String>,
    }

    impl System for Fake {
        fn elevation(&self) -> io::Result<bool> {
            self.elevation.ok_or_else(|| io::Error::other("no token"))
        }
        fn is_protected_copy(&self) -> bool {
            self.protected
        }
        fn all_users_copy(&self) -> Option<PathBuf> {
            self.all_users.clone()
        }
        fn per_user_install(&self) -> bool {
            self.per_user
        }
        fn current_exe(&self) -> Option<PathBuf> {
            Some(PathBuf::from(r"C:\Program Files\Sprawl\sprawl.exe"))
        }
        fn launch_unelevated(&mut self, exe: &Path, args: &[&str]) -> io::Result<()> {
            self.steps.push(format!("unelevated {} {}", exe.display(), args.join(" ")).trim_end().to_string());
            if self.fails { Err(io::Error::other("the shell runs as administrator")) } else { Ok(()) }
        }
        fn spawn(&mut self, exe: &Path, args: &[OsString]) -> io::Result<()> {
            let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
            self.steps.push(format!("spawn {} {}", exe.display(), args.join(" ")).trim_end().to_string());
            if self.fails { Err(io::Error::other("no")) } else { Ok(()) }
        }
        fn remove_per_user_install(&mut self) -> Result<(), String> {
            self.steps.push("uninstall per-user".into());
            if self.fails { Err("still installed".into()) } else { Ok(()) }
        }
        fn explorer_menu_installed(&self) -> bool {
            self.menu
        }
        fn set_explorer_menu(&mut self, on: bool) -> bool {
            self.steps.push(format!("menu {on}"));
            true
        }
    }

    const PF: &str = r"C:\Program Files\Sprawl\sprawl.exe";

    #[test]
    fn the_helper_removes_only_from_program_files_and_only_unelevated() {
        // every state but the one: nothing is run
        for (elevation, protected, shot) in [(Some(true), true, false), (None, true, false), (Some(false), false, false), (Some(false), true, true)] {
            let mut m = Fake { elevation, protected, per_user: true, ..Fake::default() };
            assert!(!remove_per_user_helper(&mut m, shot));
            assert!(m.steps.is_empty(), "{elevation:?} {protected} {shot}");
        }
        let mut m = Fake { elevation: Some(false), protected: true, per_user: true, menu: true, ..Fake::default() };
        assert!(remove_per_user_helper(&mut m, false));
        assert_eq!(m.steps, ["uninstall per-user", "menu true"], "the Explorer entry it removes comes back pointing here");
        // no Explorer entry before: none is added
        let mut m = Fake { elevation: Some(false), protected: true, ..Fake::default() };
        remove_per_user_helper(&mut m, false);
        assert_eq!(m.steps, ["uninstall per-user"]);
        // the uninstaller failed: the entry is still put back as it was
        let mut m = Fake { elevation: Some(false), protected: true, menu: true, fails: true, ..Fake::default() };
        assert_eq!(remove_per_user_copy(&mut m).as_deref(), Some("still installed"));
        assert_eq!(m.steps, ["uninstall per-user", "menu true"]);
    }

    #[test]
    fn a_per_user_copy_opens_the_all_users_one_and_never_hands_on_admin_rights() {
        let args = [OsString::from(r"D:\Data")];
        let mut m = Fake { elevation: Some(false), all_users: Some(PF.into()), ..Fake::default() };
        assert!(redirect_to_all_users(&mut m, false, false, &args));
        assert_eq!(m.steps, [format!(r"spawn {PF} D:\Data")]);
        let mut m = Fake { elevation: Some(true), all_users: Some(PF.into()), ..Fake::default() };
        assert!(redirect_to_all_users(&mut m, false, false, &args));
        assert_eq!(m.steps, [format!("unelevated {PF}")], "elevated: as the user, and no arguments");
        for (shot, resume) in [(true, false), (false, true)] {
            let mut m = Fake { elevation: Some(false), all_users: Some(PF.into()), ..Fake::default() };
            assert!(!redirect_to_all_users(&mut m, shot, resume, &args));
            assert!(m.steps.is_empty());
        }
        let mut m = Fake { elevation: Some(false), ..Fake::default() };
        assert!(!redirect_to_all_users(&mut m, false, false, &args), "no copy in Program Files");
        let mut m = Fake { elevation: Some(false), all_users: Some(PF.into()), fails: true, ..Fake::default() };
        assert!(!redirect_to_all_users(&mut m, false, false, &args), "it didn't start: this copy goes on");
    }

    #[test]
    fn after_setup_an_elevated_copy_opens_again_as_the_user_unless_always_run_is_on() {
        let mut m = Fake { elevation: Some(true), ..Fake::default() };
        assert!(drop_admin_after_setup(&mut m, false, true, false));
        assert_eq!(m.steps, [format!("unelevated {PF}")]);
        for (elevation, shot, from_setup, always) in [(Some(false), false, true, false), (None, false, true, false), (Some(true), true, true, false), (Some(true), false, false, false), (Some(true), false, true, true)] {
            let mut m = Fake { elevation, ..Fake::default() };
            assert!(!drop_admin_after_setup(&mut m, shot, from_setup, always));
            assert!(m.steps.is_empty(), "{elevation:?} {shot} {from_setup} {always}");
        }
        let mut m = Fake { elevation: Some(true), fails: true, ..Fake::default() };
        assert!(!drop_admin_after_setup(&mut m, false, true, false), "the shell runs elevated: this copy goes on");
    }

    #[test]
    fn at_start_the_per_user_copy_goes_as_the_user_and_never_from_an_elevated_copy() {
        let mut m = Fake { elevation: Some(false), protected: true, per_user: true, ..Fake::default() };
        assert_eq!(remove_per_user_at_start(&mut m, false), AtStart::Removed);
        assert_eq!(m.steps, ["uninstall per-user"]);
        // elevated: never here, the helper as the user
        let mut m = Fake { elevation: Some(true), protected: true, per_user: true, ..Fake::default() };
        assert_eq!(remove_per_user_at_start(&mut m, false), AtStart::Helper);
        assert_eq!(m.steps, [format!("unelevated {PF} --remove-per-user")]);
        // Windows can't say: as 1.0.16, the uninstall is asked for here, and its own guard
        // (`setup::per_user_only`, in `machine::remove_per_user_install`) refuses an unknown answer
        let mut m = Fake { elevation: None, protected: true, per_user: true, ..Fake::default() };
        assert_eq!(remove_per_user_at_start(&mut m, false), AtStart::Removed);
        assert_eq!(m.steps, ["uninstall per-user"]);
        let mut m = Fake { elevation: Some(true), protected: true, per_user: true, fails: true, ..Fake::default() };
        assert!(matches!(remove_per_user_at_start(&mut m, false), AtStart::HelperFailed(_)));
        assert!(!m.steps.iter().any(|s| s == "uninstall per-user"));
        for (protected, per_user, shot) in [(false, true, false), (true, false, false), (true, true, true)] {
            let mut m = Fake { elevation: Some(false), protected, per_user, ..Fake::default() };
            assert_eq!(remove_per_user_at_start(&mut m, shot), AtStart::Nothing);
            assert!(m.steps.is_empty());
        }
    }

    #[test]
    fn the_routes_are_1_0_16_s() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(route(&v(&["--uninstall"]), false), Route::Uninstall { quiet: false });
        assert_eq!(route(&v(&["--uninstall", "/S"]), false), Route::Uninstall { quiet: true });
        assert_eq!(route(&v(&["--uninstall"]), true), Route::Open, "never from a picture run");
        assert_eq!(route(&v(&[r"C:\x", "--uninstall"]), false), Route::Open, "only first");
        assert_eq!(route(&v(&["--migrate-alert-task"]), false), Route::MigrateAlertTask);
        assert_eq!(route(&v(&[r"C:\x", "--remove-per-user"]), false), Route::RemovePerUser);
        assert_eq!(route(&v(&["--from-setup"]), false), Route::Open);
        assert_eq!(route(&v(&[]), false), Route::Open);
    }

    #[test]
    fn before_the_always_run_restart_the_per_user_copy_goes_first() {
        let mut m = Fake { elevation: Some(false), protected: true, per_user: true, ..Fake::default() };
        assert!(remove_per_user_before_restart(&mut m));
        assert_eq!(m.steps, ["uninstall per-user"]);
        for (protected, per_user) in [(false, true), (true, false)] {
            let mut m = Fake { elevation: Some(false), protected, per_user, ..Fake::default() };
            assert!(!remove_per_user_before_restart(&mut m));
            assert!(m.steps.is_empty());
        }
    }
}
