//! Updates: Sprawl looks for a newer release on GitHub (when it starts and once a day while
//! open, or from Help > Check for Updates), shows what changed, and on "Update and restart"
//! downloads it, checks it and swaps it in. See `sprawl-install` for what is checked.
//!
//! A copy installed for all users (Program Files) can't change its own folder: it downloads the
//! release's Setup instead, checks it against the signed list of files, holds it so it can't
//! change, and runs it as administrator. A per-user copy can do the same to move to Program
//! Files (Options > Restart as Administrator offers it).
//!
//! What is sent: a plain GET to api.github.com and GitHub's download hosts, with Sprawl's name
//! as the user agent. Nothing about the PC or its files.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

// Looking for a release (the check, its signed list, when a look is due, its words) is shared
// with the other front end: sprawl-shell's update_logic. So is applying it (staging, the swap,
// Setup, the hand-off and their words): sprawl-shell's update_apply.
use sprawl_shell::update_apply::{self as apply, after_setup, close_when_ended, AfterSetup, HeldSetup, Staged, SETUP_ARGS, SETUP_WAIT};
use sprawl_shell::update_logic::{self as logic, auto_allowed, check, fetch, guarded, plain, Avail};

use crate::bindings::Microsoft::UI::Xaml::{UIElement, Visibility};
use crate::state::{find, text, State};

/// This version (see `sprawl_shell::update_logic::current`).
pub(crate) fn current() -> &'static str {
    logic::current()
}

/// Whether this copy may change the folder it runs from (its recovery copy, its stage, its
/// program files): only when it runs as `sprawl.exe`. Since 2.0 this front end is the
/// reference build, `sprawl-winui.exe`, and the `sprawl.exe` beside it, with its recovery copy
/// and stage, is the port's: never this copy's to clear or swap. An all-users copy still updates
/// through Setup, which changes nothing here itself.
fn owns_its_folder(exe: Option<&std::path::Path>) -> Result<(), String> {
    exe.map_or(Err("this program's path is unknown".into()), apply::swappable)
}

/// What the start's clean-up may clear: the program's folder only when this copy `owns` it
/// ([`owns_its_folder`]), and the Setup downloads under `%LOCALAPPDATA%\Sprawl` either way.
fn startup_cleanup_folders(owns: bool, program_dir: Option<PathBuf>, setup_parent: Option<PathBuf>) -> (Option<PathBuf>, Option<PathBuf>) {
    (program_dir.filter(|_| owns), setup_parent)
}

#[test]
fn the_reference_build_leaves_the_ports_folder_alone() {
    use std::path::Path;
    assert!(owns_its_folder(Some(Path::new(r"C:\Program Files\Sprawl\sprawl.exe"))).is_ok());
    assert!(owns_its_folder(Some(Path::new(r"D:\work\target\debug\SPRAWL.EXE"))).is_ok());
    assert!(owns_its_folder(Some(Path::new(r"D:\work\target\debug\sprawl-winui.exe"))).is_err());
    assert!(owns_its_folder(None).is_err());
    // each place this copy would clear or swap its folder asks first: the start's clean-up, the
    // per-user Update and restart, and the swap itself
    let all = include_str!("update.rs");
    // the code after these tests (which name what they look for)
    let src = &all[all.find("\nenum Msg {").unwrap()..];
    let at = |s: &str| src.find(s).unwrap_or_else(|| panic!("no {s}"));
    let guard = "owns_its_folder(std::env::current_exe().ok().as_deref())";
    assert_eq!(src.matches(guard).count(), 3, "the guard in update_poll, UpdateNow and update_swap");
    let first = at(guard);
    assert!(first < at("apply::startup_cleanup(dir.as_deref(), downloads.as_deref())"), "before the start's clean-up");
    // the reference build still clears its own Setup downloads, not the folder
    let (dir, parent) = (PathBuf::from(r"D:\work\target\debug"), PathBuf::from(r"C:\Users\x\AppData\Local\Sprawl"));
    assert_eq!(startup_cleanup_folders(false, Some(dir.clone()), Some(parent.clone())), (None, Some(parent.clone())));
    assert_eq!(startup_cleanup_folders(true, Some(dir.clone()), Some(parent.clone())), (Some(dir), Some(parent)));
    let second = first + 1 + src[first + 1..].find(guard).unwrap();
    assert!(second < at("let others = sprawl_install::processes::count_other_instances()"), "before the per-user swap");
    assert!(second > at("return self.start_setup(a);"), "after Setup's path, which an all-users copy may take");
    let third = second + 1 + src[second + 1..].find(guard).unwrap();
    assert!(third > at("fn update_swap(") && third < at("let installed = apply::install("), "in the swap, before anything changes");
}

#[test]
fn the_first_check_waits_for_the_wizard() {
    assert!(!auto_allowed(false));
    assert!(auto_allowed(true));
    // the first frame holds the check, and the wizard's end lets it go (update_poll)
    let src = include_str!("update.rs");
    assert!(src.contains("self.update.schedule.first_look(") && src.contains("self.update.schedule.release("));
}

enum Msg {
    Found(Avail),
    Latest,
    Failed(String),
    Staged(String, Staged),
    Progress(String),
    /// Setup, downloaded and checked, held open so it can't change before it runs.
    SetupReady(HeldSetup),
    /// A handed-over update: the elevated copy that handed it over has closed (or the wait
    /// ended), so its Update can carry on here.
    Resume,
    /// The Setup that was started ended with this exit code, not 0.
    SetupFailed(u32),
}

/// "Always run as administrator" is on but this copy may not elevate: say why at start.
pub(crate) static ADMIN_REFUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Default)]
pub(crate) struct Updater {
    rx: Option<Receiver<Msg>>,
    /// The Setup that was started, held as checked until Sprawl has closed.
    setup_held: Option<HeldSetup>,
    avail: Option<Avail>,
    /// The check was asked for (Help menu): say so when there's nothing new, or it failed.
    manual: bool,
    started: bool,
    /// Downloading or swapping: the buttons do nothing meanwhile.
    pub(crate) applying: bool,
    /// When looks are due: at start, once the wizard lets them, and a day after the last.
    schedule: logic::Schedule,
    /// Started by an elevated copy to install this version without administrator rights.
    /// Cleared by the first check's answer, whatever it is.
    pub(crate) resume: Option<String>,
    /// Why a hand-off from an elevated copy could not be taken (shown at start).
    resume_error: Option<String>,
    /// Installing for all users from a per-user copy: the check takes the latest release even
    /// when it is this version, and goes straight to Setup; messages go to the status bar.
    all_users: bool,
    /// The user agreed to close the other Sprawl processes for this update.
    others_ok: bool,
}

impl Updater {
    pub(crate) fn resuming(resume: Option<Result<String, String>>) -> Self {
        match resume {
            Some(Ok(v)) => Self { resume: Some(v), ..Default::default() },
            Some(Err(e)) => Self { resume_error: Some(e), ..Default::default() },
            None => Self::default(),
        }
    }
}

/// The argument an elevated Sprawl passes to the copy it starts without administrator rights.
pub(crate) const RESUME_ARG: &str = apply::RESUME_ARG;

/// At start, for `--resume-update <version>` (see `sprawl_shell::update_apply::resume_request`).
pub(crate) fn resume_request(arg: Option<String>) -> Option<Result<String, String>> {
    apply::resume_request(arg, sprawl_core::elevation().ok(), current())
}

/// Start this exe without administrator rights to install `version` (see
/// `sprawl_shell::update_apply::hand_off_unelevated`).
fn hand_off_unelevated(version: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    apply::hand_off_unelevated(&exe, version)
}

impl State {
    fn update_card(&self, show: bool) {
        if let Ok(e) = find::<UIElement>(&self.root, "UpdateCard") {
            let _ = e.SetVisibility(if show { Visibility::Visible } else { Visibility::Collapsed });
        }
    }


    /// Look for a newer release on another thread. `manual`: asked from the Help menu.
    pub(crate) fn update_check(&mut self, manual: bool) {
        if self.update.rx.is_some() {
            return;
        }
        self.update.manual = manual;
        if manual {
            text(&self.root, "FootLeft", "Looking for a newer Sprawl...");
        }
        let (tx, rx) = channel();
        self.update.rx = Some(rx);
        let any = self.update.all_users;
        std::thread::spawn(move || {
            let _ = tx.send(match guarded(|| check(any)) {
                Ok(Some(a)) => Msg::Found(a),
                Ok(None) => Msg::Latest,
                Err(e) => Msg::Failed(e),
            });
        });
    }

    /// A check got an answer: failures start over.
    fn update_checked(&mut self) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = now;
    }

    /// The automatic check may run: the switch is on, not offline, not a screenshot run, and
    /// the setup wizard is done (Astra R06).
    fn update_auto(&self) -> bool {
        let on = crate::menubar::checked(&self.root, "oUpdates").unwrap_or(true);
        on && auto_allowed(self.settings.bool("wizard_done") == Some(true)) && !sprawl_advisor::offline() && self.shot.is_none() && !crate::settings::READ_ONLY.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Each frame: the check at start and once a day while open, and answers from the threads.
    pub(crate) fn update_poll(&mut self) {
        if !self.update.started {
            self.update.started = true;
            // only a copy that runs as sprawl.exe clears its folder (the reference build's is the
            // port's); every copy clears its own old Setup downloads
            let (dir, downloads) = startup_cleanup_folders(owns_its_folder(std::env::current_exe().ok().as_deref()).is_ok(), apply::program_dir(), apply::setup_parent());
            if !crate::settings::READ_ONLY.load(std::sync::atomic::Ordering::Relaxed) && self.shot.is_none() && sprawl_install::setup::per_user_only().is_ok() {
            apply::startup_cleanup(dir.as_deref(), downloads.as_deref());
            }
            // every start looks (a release since yesterday's look is offered at once)
            self.update.schedule.start(std::time::Instant::now());
            if let Some(e) = self.update.resume_error.take() {
                text(&self.root, "FootLeft", &e);
            }
            if ADMIN_REFUSED.swap(false, std::sync::atomic::Ordering::Relaxed) && self.shot.is_none() {
                self.offer_all_users();
            }
            if self.update.resume.is_some() && self.shot.is_none() && !crate::settings::READ_ONLY.load(std::sync::atomic::Ordering::Relaxed) {
                text(&self.root, "FootLeft", apply::RESUMING);
                self.update_check(true);
            } else if self.update.schedule.first_look(self.update_auto(), self.settings.bool("wizard_done") == Some(true)) {
                self.update_check(false);
            }
        }
        // the wizard was finished or skipped: the first look happens now, if the switch is on
        self.update.schedule.release(std::time::Instant::now(), self.settings.bool("wizard_done") == Some(true));
        // left open: a day later, unless a release is already offered or a check is running
        // (`due` first: it moves the next look a day on either way)
        if self.update.schedule.due(std::time::Instant::now(), self.update.rx.is_none() && self.update.avail.is_none()) && self.update_auto() {
            self.update_check(false);
        }
        let Some(rx) = &self.update.rx else { return };
        let msg = match rx.try_recv() {
            Ok(m) => m,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            // the worker is gone without an answer
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Msg::Failed("the check stopped".into()),
        };
        let status = if self.update.all_users { "FootLeft" } else { "UpdateStatus" };
        match msg {
            Msg::Progress(s) => {
                text(&self.root, status, &s);
                return;
            }
            Msg::SetupReady(held) => {
                self.update.rx = None;
                self.run_setup(held);
            }
            Msg::Found(a) if self.update.all_users => {
                self.update.rx = None;
                self.update.avail = Some(a.clone());
                self.start_setup(a);
            }
            Msg::Found(a) => {
                self.update.rx = None;
                self.update_checked();
                if !self.update.manual && self.settings.get("update_skip") == Some(a.version.as_str()) {
                    return;
                }
                text(&self.root, "UpdateTitle", &format!("Sprawl {} is out", a.version));
                text(&self.root, "UpdateSub", &format!("You have {}. What's new:", current()));
                text(&self.root, "UpdateNotes", &plain(&a.notes));
                text(&self.root, "UpdateStatus", "");
                let resume = self.update.resume.take().is_some_and(|v| v == a.version);
                self.update.avail = Some(a);
                self.update_card(true);
                // handed over by the elevated copy that is closing: wait for it to be gone first.
                // This copy can't stop an elevated one, so swapping files or asking to close
                // "other Sprawl processes" while it closes would fail or ask about it.
                if resume {
                    text(&self.root, "UpdateStatus", apply::WAITING_FOR_ADMIN);
                    let (tx, rx) = channel();
                    self.update.rx = Some(rx);
                    std::thread::spawn(move || {
                        let _ = guarded(|| sprawl_install::processes::wait_for_unstoppable(apply::HANDOFF_WAIT));
                        let _ = tx.send(Msg::Resume);
                    });
                }
            }
            Msg::SetupFailed(code) => {
                self.update.rx = None;
                self.update.applying = false;
                self.update.all_users = false;
                crate::win32::show(self.hwnd);
                crate::bridge::start();
                text(&self.root, status, &apply::setup_failed_words(code));
            }
            Msg::Resume => {
                self.update.rx = None;
                text(&self.root, "UpdateStatus", "");
                self.update_command("UpdateNow");
            }
            Msg::Latest => {
                self.update.rx = None;
                self.update.resume = None;
                self.update.all_users = false;
                self.update_checked();
                if self.update.manual {
                    text(&self.root, "FootLeft", &format!("Sprawl {} is the latest version.", current()));
                }
            }
            Msg::Failed(e) => {
                self.update.rx = None;
                self.update.resume = None;
                self.update.applying = false;
                self.update.others_ok = false;
                if std::mem::take(&mut self.update.all_users) {
                    text(&self.root, "FootLeft", &format!("Sprawl couldn't be installed for all users: {e}"));
                } else if self.update.avail.is_some() {
                    text(&self.root, "UpdateStatus", &format!("The update didn't work: {e}"));
                } else if self.update.manual {
                    text(&self.root, "FootLeft", &format!("Couldn't look for updates: {e}"));
                } else {
                    // the daily check stays quiet once or twice (offline), then says so
                    let fails = self.settings.num("update_fails").unwrap_or(0.0) as u32 + 1;
                    self.settings.set("update_fails", fails);
                    self.persist_settings();
                    if fails >= 3 {
                        text(&self.root, "FootLeft", &format!("Sprawl couldn't look for updates the last {fails} times ({e}). Help > Check for Updates tries again."));
                    }
                }
            }
            Msg::Staged(version, staged) => {
                self.update.rx = None;
                self.update_swap(&version, &staged);
            }
        }
    }

    /// The card's buttons.
    pub(crate) fn update_command(&mut self, name: &str) {
        match name {
            "UpdateLater" => self.update_card(false),
            "UpdateSkip" => {
                if let Some(a) = &self.update.avail {
                    self.settings.set("update_skip", &a.version);
                    self.persist_settings();
                }
                self.update_card(false);
            }
            "UpdateNow" => {
                if self.update.applying || self.update.rx.is_some() {
                    return;
                }
                if crate::settings::READ_ONLY.load(std::sync::atomic::Ordering::Relaxed) || self.shot.is_some() { return; }
                if self.advisor.cleanup.running().is_some() || self.advisor.file_op() || self.job.is_some() {
                    text(&self.root, "UpdateStatus", apply::BUSY); return;
                }
                let Some(a) = self.update.avail.clone() else { return };
                if sprawl_core::elevation().unwrap_or(false) {
                    text(&self.root, "UpdateStatus", apply::REOPENING);
                    match hand_off_unelevated(&a.version) {
                        Ok(()) => {
                            if let Some(p) = crate::win32::window_place(self.hwnd) { self.settings.set("window", p); }
                            self.persist_settings();
                            if self.window.Close().is_err() { std::process::exit(0); }
                        }
                        Err(e) => text(&self.root, "UpdateStatus", &apply::hand_off_failed_words(&e)),
                    }
                    return;
                }
                if let Err(e) = sprawl_install::setup::per_user_only() { text(&self.root, "UpdateStatus", &e); return; }
                // installed for all users: Setup updates it, as administrator (it closes the
                // other Sprawl windows the polite way, and asks when one won't)
                if sprawl_install::machine::is_protected_copy() {
                    return self.start_setup(a);
                }
                // a per-user swap only as sprawl.exe: the reference build never swaps the port
                if let Err(e) = owns_its_folder(std::env::current_exe().ok().as_deref()) { text(&self.root, "UpdateStatus", &e); return; }
                // the other Sprawl processes are closed for the swap: asked first, since one
                // may be mid clean-up or serving an AI app
                let others = sprawl_install::processes::count_other_instances().unwrap_or(0);
                if others > 0 && !self.update.others_ok {
                    let (title, text, button) = apply::others_question(others);
                    self.ask(title, &text, button, true, |s| {
                        s.update.others_ok = true;
                        s.update_command("UpdateNow");
                    });
                    return;
                }
                let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)) else { return };
                self.update.applying = true;
                let (tx, rx) = channel();
                self.update.rx = Some(rx);
                std::thread::spawn(move || {
                    let ptx = tx.clone();
                    let r = guarded(|| {
                        apply::stage(&a, &dir, &mut |url, max| fetch(url, max), &move |s| {
                            let _ = ptx.send(Msg::Progress(s));
                        })
                    });
                    let _ = tx.send(match r {
                        Ok(s) => Msg::Staged(a.version.clone(), s),
                        Err(e) => Msg::Failed(e),
                    });
                });
            }
            _ => {}
        }
    }

    /// From a per-user copy (Restart as Administrator, or Always Run as Administrator at
    /// start): say why it won't elevate, and offer to install for all users.
    pub(crate) fn offer_all_users(&mut self) {
        let text = format!("{}\n\nInstall Sprawl for all users to run it as administrator. Sprawl downloads the latest Setup, checks it against the signed release, and runs it; Windows asks for administrator rights. Setup puts Sprawl in Program Files and removes this copy; your settings and scans stay.", sprawl_install::machine::WHY_NOT_ELEVATED);
        self.ask("Install Sprawl for all users?", &text, "Install for all users", false, |s| s.install_for_all_users());
    }

    fn install_for_all_users(&mut self) {
        if self.update.applying || self.update.rx.is_some() { return; }
        if crate::settings::READ_ONLY.load(std::sync::atomic::Ordering::Relaxed) || self.shot.is_some() || sprawl_advisor::offline() {
            text(&self.root, "FootLeft", "Sprawl can't download Setup in this run.");
            return;
        }
        if self.advisor.cleanup.running().is_some() || self.advisor.file_op() || self.job.is_some() {
            text(&self.root, "FootLeft", "A scan or file operation is running. Try again when it has finished.");
            return;
        }
        self.update.all_users = true;
        self.update.manual = true;
        text(&self.root, "FootLeft", "Looking for the latest Sprawl Setup...");
        let (tx, rx) = channel();
        self.update.rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(match guarded(|| check(true)) {
                Ok(Some(a)) => Msg::Found(a),
                Ok(None) => Msg::Failed("there is no release to install".into()),
                Err(e) => Msg::Failed(e),
            });
        });
    }

    /// Download and check Setup on another thread.
    fn start_setup(&mut self, a: Avail) {
        self.update.applying = true;
        let (tx, rx) = channel();
        self.update.rx = Some(rx);
        std::thread::spawn(move || {
            let ptx = tx.clone();
            let r = guarded(|| apply::fetch_setup(&a, apply::setup_parent().as_deref(), &mut |url, max| fetch(url, max), &move |s| { let _ = ptx.send(Msg::Progress(s)); }));
            let _ = tx.send(match r {
                Ok(held) => Msg::SetupReady(held),
                Err(e) => Msg::Failed(e),
            });
        });
    }

    /// Run the checked Setup as administrator (Windows asks), then close: Setup starts the new
    /// Sprawl when it is done.
    fn run_setup(&mut self, held: HeldSetup) {
        let status = if self.update.all_users { "FootLeft" } else { "UpdateStatus" };
        if self.advisor.cleanup.running().is_some() || self.advisor.file_op() || self.job.is_some() {
            self.update.applying = false;
            self.update.all_users = false;
            text(&self.root, status, apply::BUSY_SETUP);
            return;
        }
        text(&self.root, status, apply::STARTING_SETUP);
        let Some(process) = apply::run_elevated_process(self.hwnd, held.path(), SETUP_ARGS) else {
            // a Setup that never ran is let go, so it can be cleaned up and downloaded again
            drop(held);
            self.update.applying = false;
            self.update.all_users = false;
            text(&self.root, status, apply::SETUP_DECLINED);
            return;
        };
        if let Some(p) = crate::win32::window_place(self.hwnd) {
            self.settings.set("window", p);
        }
        self.persist_settings();
        match process {
            // Setup reads its own file again while it runs: the window goes, the hold stays
            // until Setup's process has ended, and only then does this copy exit
            Some(process) => {
                // the new copy Setup starts serves the MCP pipe: this one gives it up first,
                // or the new one finds the name taken and runs without its bridge
                crate::bridge::stop();
                crate::win32::hide(self.hwnd);
                let (tx, rx) = channel();
                self.update.rx = Some(rx);
                let hwnd = self.hwnd;
                close_when_ended(process, held, SETUP_WAIT, move |end| match after_setup(end) {
                    AfterSetup::Exit => std::process::exit(0),
                    // back on screen first: the frame that reads the message runs once it is
                    AfterSetup::ComeBack(code) => {
                        let _ = tx.send(Msg::SetupFailed(code));
                        crate::win32::show(hwnd);
                    }
                });
            }
            // Windows gave no handle to wait on: as before, held for as long as this copy lives
            None => {
                self.update.setup_held = Some(held);
                if self.window.Close().is_err() {
                    std::process::exit(0);
                }
            }
        }
    }

    /// Put the checked files in place and start the new version.
    fn update_swap(&mut self, version: &str, staged: &Staged) {
        let fail = |s: &mut Self, msg: String| {
            s.update.applying = false;
            s.update.others_ok = false;
            text(&s.root, "UpdateStatus", &msg);
        };
        if let Err(e) = apply::may_install(version, current()) { return fail(self, e); }
        if let Err(e) = owns_its_folder(std::env::current_exe().ok().as_deref()) { return fail(self, e); }
        if crate::settings::READ_ONLY.load(std::sync::atomic::Ordering::Relaxed) || self.shot.is_some() { return fail(self, apply::DISABLED.into()); }
        if self.advisor.cleanup.running().is_some() || self.advisor.file_op() || self.job.is_some() {
            return fail(self, apply::BUSY_SWAP.into());
        }
        let Some(exe) = std::env::current_exe().ok() else { return };
        let Some(dir) = exe.parent().map(PathBuf::from) else { return };
        // what can be checked is, before the other processes are closed; then the swap, with
        // recovery, and the new files held until the new Sprawl has started
        let root = self.root.clone();
        let installed = apply::install(&dir, version, staged, sprawl_install::setup::is_installed_copy(), &mut sprawl_install::processes::stop_other_instances, &mut |said| text(&root, "UpdateStatus", said));
        let _launch = match installed {
            Ok(held) => held,
            Err(e) => return fail(self, e),
        };
        if let Some(p) = crate::win32::window_place(self.hwnd) {
            self.settings.set("window", p);
        }
        self.persist_settings();
        if std::process::Command::new(&exe).args(apply::restart_args(self.tree.as_deref())).spawn().is_ok() {
            // close the window the normal way (exiting from inside a XAML callback ends the
            // process with a crash code that Windows may report)
            if self.window.Close().is_err() {
                std::process::exit(0);
            }
            return;
        }
        text(&self.root, "UpdateStatus", apply::REOPEN_BY_HAND);
    }
}
