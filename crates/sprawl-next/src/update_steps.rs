//! Update and restart in the window, as 1.0.16 does it (`crates/sprawl/src/update.rs`,
//! `update_command`, `update_swap`, `run_setup`): the steps are `sprawl_shell::update_apply`'s,
//! shared with the WinUI front end; this is the order the window takes them in, what it says
//! in the update bar, and what it asks of the host (close, hide, show, exit) as an [`Effect`].
//!
//! - A copy running as administrator writes nothing: it starts itself without administrator
//!   rights with `--resume-update <version>` and closes; that copy looks again, waits for this
//!   one to close, and goes on below.
//! - A copy installed for all users (Program Files) downloads the release's Setup, checks and
//!   holds it, runs it as administrator (Windows asks) and hides until Setup has ended: Setup
//!   starts the new Sprawl; a Setup that fails brings this window back and says so.
//! - Any other copy asks before it closes the other Sprawl processes, downloads and checks the
//!   files into its folder's stage, then (on the window's thread, as 1.0.16) swaps them in with
//!   a recovery copy, starts the new Sprawl on the scan shown and closes.
//!
//! Everything these steps touch outside the window is in [`Machine`]: this copy's file and
//! folder, where Setup is downloaded, the network, the other processes, the prompts and the
//! restart. Tests give fakes and temp folders; nothing in a test goes online, stops a process,
//! runs Setup or changes an installed copy.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sprawl_shell::update_apply::{self as apply, after_setup, AfterSetup, HeldSetup, Staged};
use sprawl_shell::update_logic::{self as logic, Avail};

use crate::updates::Answer;
use crate::{Msg, Next};

/// What an update step asks of the host, which alone can do it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    None,
    /// Close the window the normal way: the new Sprawl was started, or the update was handed
    /// to a copy without administrator rights.
    Quit,
    /// Setup runs: keep the window's place, then hide it until Setup has ended.
    Hide,
    /// Setup failed: the window comes back, and the bar says so.
    Show,
    /// Setup ended well and started the new Sprawl: this copy finishes closing.
    Exit,
}

type Shared<F> = Arc<F>;
type FetchFn = dyn Fn(&str, usize) -> Result<Vec<u8>, String> + Send + Sync;
type CountFn = dyn Fn() -> Result<usize, String> + Send + Sync;
type WaitFn = dyn Fn(Duration) -> Result<usize, String> + Send + Sync;
type HandOffFn = dyn Fn(&Path, &str) -> Result<(), String> + Send + Sync;
type SetupFn = dyn Fn(isize, &Path, &str) -> Option<Option<std::os::windows::io::OwnedHandle>> + Send + Sync;
type RestartFn = dyn Fn(&Path, &[OsString]) -> bool + Send + Sync;
type AskFn = dyn Fn(Option<isize>, &str, &str, &str) -> bool + Send + Sync;

/// What applying an update touches outside the window. [`Machine::default`] is the real one
/// (in a test build, an inert one: no file, no network, no process, no prompt).
#[derive(Clone)]
pub(crate) struct Machine {
    /// This program's file: its folder is the one updated, and it is what restarts.
    pub exe: Option<PathBuf>,
    /// Where Setup is downloaded (`%LOCALAPPDATA%\Sprawl`).
    pub setup_parent: Option<PathBuf>,
    /// A release's file: its URL and the most bytes to take.
    pub fetch: Shared<FetchFn>,
    /// Whether this copy runs as administrator (None: Windows couldn't say).
    pub elevation: Shared<dyn Fn() -> Option<bool> + Send + Sync>,
    /// Installed for all users, in Program Files: Setup updates it.
    pub all_users: Shared<dyn Fn() -> bool + Send + Sync>,
    /// The installed copy, whose Apps entry gets the new version.
    pub installed: Shared<dyn Fn() -> bool + Send + Sync>,
    /// The other Sprawl processes of this installation: how many, stopping them, and waiting
    /// for those this copy can't stop (an elevated one closing).
    pub count_others: Shared<CountFn>,
    pub stop_others: Shared<CountFn>,
    pub wait_for_admin: Shared<WaitFn>,
    /// Start `exe` without administrator rights to install `version`.
    pub hand_off: Shared<HandOffFn>,
    /// Run Setup as administrator, owned by the window (see `update_apply::run_elevated_process`).
    pub run_setup: Shared<SetupFn>,
    /// Start the new Sprawl with these arguments: whether it started.
    pub restart: Shared<RestartFn>,
    /// The window's question (title, text, the action's button): true for the action.
    pub ask: Shared<AskFn>,
}

impl Machine {
    /// The folder that is updated.
    pub fn dir(&self) -> Option<PathBuf> {
        self.exe.as_deref().and_then(Path::parent).map(Path::to_path_buf)
    }

    /// The real machine: this exe, the network, Windows' processes and prompts.
    pub fn real() -> Machine {
        Machine {
            exe: std::env::current_exe().ok(),
            setup_parent: apply::setup_parent(),
            fetch: Arc::new(logic::fetch),
            elevation: Arc::new(|| sprawl_core::elevation().ok()),
            all_users: Arc::new(apply::all_users_copy),
            installed: Arc::new(apply::installed_copy),
            count_others: Arc::new(apply::count_others),
            stop_others: Arc::new(apply::stop_others),
            wait_for_admin: Arc::new(apply::wait_for_admin),
            hand_off: Arc::new(apply::hand_off_unelevated),
            run_setup: Arc::new(apply::run_elevated_process),
            restart: Arc::new(|exe, args| std::process::Command::new(exe).args(args).spawn().is_ok()),
            ask: Arc::new(crate::question::ask),
        }
    }

    /// Nothing outside the window: no file, no network, no process, no prompt.
    #[cfg(test)]
    pub fn inert() -> Machine {
        Machine {
            exe: None,
            setup_parent: None,
            fetch: Arc::new(|url, _| Err(format!("a test never fetches {url}"))),
            elevation: Arc::new(|| Some(false)),
            all_users: Arc::new(|| false),
            installed: Arc::new(|| false),
            count_others: Arc::new(|| Ok(0)),
            stop_others: Arc::new(|| Err("a test never stops a process".into())),
            wait_for_admin: Arc::new(|_| Ok(0)),
            hand_off: Arc::new(|_, _| Err("a test never starts a copy".into())),
            run_setup: Arc::new(|_, _, _| None),
            restart: Arc::new(|_, _| false),
            ask: Arc::new(|_, _, _, _| false),
        }
    }
}

impl Default for Machine {
    fn default() -> Machine {
        #[cfg(test)]
        {
            Machine::inert()
        }
        #[cfg(not(test))]
        {
            Machine::real()
        }
    }
}

impl Next {
    /// A run that may change files: it writes settings and reads the profile, and is no
    /// timing run (1.0.16: not read-only, not a picture).
    pub(crate) fn update_may_change(&self) -> bool {
        self.saves && self.profile && !self.time && self.bench.is_none()
    }

    /// A scan, a clean-up, a manual Delete (or its check) or another file operation runs: no
    /// update starts or goes in.
    pub(crate) fn update_busy(&self) -> bool {
        self.page.header.job.is_some() || self.page.slots.iter().any(|s| s.file_op_running()) || self.page.deleting.card()
    }

    /// The bar's line under the notes (1.0.16's `UpdateStatus`): a failure or refusal, in
    /// the warning colour.
    fn update_say(&mut self, what: &str) {
        self.update_line(what, true);
    }

    /// The bar's line: what is under way (a download, Setup starting), in the secondary colour.
    fn update_progress(&mut self, what: &str) {
        self.update_line(what, false);
    }

    fn update_line(&mut self, what: &str, warn: bool) {
        // "Install for all users" has no bar: its words go in the footer (1.0.16's `FootLeft`)
        if self.updater.all_users {
            if !what.is_empty() {
                self.page.said = Some(what.to_string());
            }
            self.page.touch();
            return;
        }
        if let Some(bar) = &mut self.page.update_bar {
            bar.set_status(what, warn);
        }
        self.page.touch();
    }

    /// Update and restart (the bar's button, or a handed-over update going on).
    pub(crate) fn update_now(&mut self) -> Effect {
        self.update_now_with_policy(false, false)
    }

    fn update_now_with_policy(&mut self, others_confirmed: bool, policy_checked: bool) -> Effect {
        if self.updater.applying || self.updater.running || self.updater.working {
            return Effect::None;
        }
        if !self.update_may_change() {
            return Effect::None;
        }
        if self.update_busy() {
            self.update_say(apply::BUSY);
            return Effect::None;
        }
        let Some(a) = self.updater.avail.clone() else { return Effect::None };
        if self.update_offline() {
            self.update_say(sprawl_advisor::OFFLINE_MSG);
            return Effect::None;
        }
        if !policy_checked {
            if let (Some(read), Some(post)) = (self.updater.network_settings.clone(), self.post.clone()) {
                self.updater.working = true;
                std::thread::spawn(move || {
                    let answer = if read().offline() {
                        Answer::ApplyFailed(sprawl_advisor::OFFLINE_MSG.into())
                    } else {
                        Answer::ApplyAllowed { others_confirmed }
                    };
                    post.send(Msg::Update(answer));
                });
                return Effect::None;
            }
        }
        let m = self.updater.machine.clone();
        match (m.elevation)() {
            // nothing is written while elevated: a copy as the user takes it over
            Some(true) => {
                self.update_progress(apply::REOPENING);
                if !self.pause_mcp() {
                    self.resume_mcp();
                    self.update_say(crate::mcp_bridge::PIPE_BUSY);
                    return Effect::None;
                }
                let handed = match &m.exe {
                    Some(exe) => (m.hand_off)(exe, &a.version),
                    None => Err("Sprawl's own file is unknown".into()),
                };
                return match handed {
                    Ok(()) => Effect::Quit,
                    Err(e) => {
                        self.resume_mcp();
                        self.update_say(&apply::hand_off_failed_words(&e));
                        Effect::None
                    }
                };
            }
            Some(false) => {}
            None => {
                self.update_say("Windows could not establish that Sprawl is running without administrator rights.");
                return Effect::None;
            }
        }
        // installed for all users: Setup updates it, as administrator (it closes the other
        // Sprawl windows the polite way, and asks when one won't)
        if (m.all_users)() {
            self.update_start_setup(a);
            return Effect::None;
        }
        // only a sprawl.exe swaps itself: what is swapped and started again is sprawl.exe
        if let Some(Err(why)) = m.exe.as_deref().map(apply::swappable) {
            self.update_say(&why);
            return Effect::None;
        }
        // the other Sprawl processes are closed for the swap: asked first, since one may be mid
        // clean-up or serving an AI app
        let others = (m.count_others)().unwrap_or(0);
        if others > 0 && !others_confirmed {
            let (title, text, button) = apply::others_question(others);
            if (m.ask)(self.updater.owner, title, &text, button) {
                return self.update_now_with_policy(true, false);
            }
            return Effect::None;
        }
        let Some(dir) = m.dir() else { return Effect::None };
        let Some(post) = self.post.clone() else { return Effect::None };
        self.updater.applying = true;
        self.updater.working = true;
        let cleaning = self.updater.cleaning.take();
        let network_settings = self.updater.network_settings.clone();
        std::thread::spawn(move || {
            // the start's clean-up of an earlier update's leftovers is done first
            if let Some(c) = cleaning {
                let _ = c.join();
            }
            let progress = post.clone();
            let mut fetch = |url: &str, max| {
                if network_settings.as_ref().is_some_and(|read| read().offline()) {
                    return Err(sprawl_advisor::OFFLINE_MSG.into());
                }
                (m.fetch)(url, max)
            };
            let r = logic::guarded(|| {
                if network_settings.as_ref().is_some_and(|read| read().offline()) {
                    return Err(sprawl_advisor::OFFLINE_MSG.into());
                }
                apply::stage(&a, &dir, &mut fetch, &move |s| progress.send(Msg::Update(Answer::Progress(s))))
            });
            post.send(Msg::Update(match r {
                Ok(staged) => Answer::Staged(a.version.clone(), staged),
                Err(e) => Answer::ApplyFailed(e),
            }));
        });
        Effect::None
    }

    /// Download and check Setup on a worker.
    pub(crate) fn update_start_setup(&mut self, a: Avail) {
        if self.update_offline() {
            self.update_say(sprawl_advisor::OFFLINE_MSG);
            self.updater.all_users = false;
            return;
        }
        let Some(post) = self.post.clone() else { return };
        self.updater.applying = true;
        self.updater.working = true;
        let m = self.updater.machine.clone();
        let cleaning = self.updater.cleaning.take();
        let network_settings = self.updater.network_settings.clone();
        std::thread::spawn(move || {
            // the start's clean-up of old Setup downloads is done first: it could take this one
            if let Some(c) = cleaning {
                let _ = c.join();
            }
            let progress = post.clone();
            let mut fetch = |url: &str, max| {
                if network_settings.as_ref().is_some_and(|read| read().offline()) {
                    return Err(sprawl_advisor::OFFLINE_MSG.into());
                }
                (m.fetch)(url, max)
            };
            let r = logic::guarded(|| {
                if network_settings.as_ref().is_some_and(|read| read().offline()) {
                    return Err(sprawl_advisor::OFFLINE_MSG.into());
                }
                apply::fetch_setup(&a, m.setup_parent.as_deref(), &mut fetch, &move |s| progress.send(Msg::Update(Answer::Progress(s))))
            });
            post.send(Msg::Update(match r {
                Ok(held) => Answer::SetupReady(held),
                Err(e) => Answer::ApplyFailed(e),
            }));
        });
    }

    /// Handed over by the elevated copy that is closing: wait for it to be gone first. This
    /// copy can't stop an elevated one, so swapping files or asking to close "other Sprawl
    /// processes" while it closes would fail or ask about it.
    pub(crate) fn update_wait_for_admin(&mut self) {
        let Some(post) = self.post.clone() else { return };
        self.update_progress(apply::WAITING_FOR_ADMIN);
        self.updater.working = true;
        let wait = self.updater.machine.wait_for_admin.clone();
        std::thread::spawn(move || {
            let _ = logic::guarded(|| wait(apply::HANDOFF_WAIT));
            post.send(Msg::Update(Answer::Resume));
        });
    }

    /// A step of applying answered.
    pub(crate) fn update_step(&mut self, answer: Answer) -> Effect {
        match answer {
            Answer::Progress(what) => {
                self.update_progress(&what);
                Effect::None
            }
            Answer::Staged(version, staged) => {
                self.updater.working = false;
                self.update_swap(&version, &staged)
            }
            Answer::SetupReady(held) => {
                self.updater.working = false;
                self.update_run_setup(held)
            }
            Answer::ApplyFailed(why) => {
                self.updater.working = false;
                self.updater.applying = false;
                if self.updater.all_users {
                    self.update_say(&crate::updates::all_users_failed(&why));
                    self.updater.all_users = false;
                } else {
                    self.update_say(&apply::failed_words(&why));
                }
                Effect::None
            }
            Answer::ApplyAllowed { others_confirmed } => {
                self.updater.working = false;
                self.update_now_with_policy(others_confirmed, true)
            }
            Answer::Resume => {
                self.updater.working = false;
                self.update_progress("");
                self.update_now()
            }
            Answer::SetupEnded(end) => {
                self.updater.working = false;
                match after_setup(end) {
                    AfterSetup::Exit => Effect::Exit,
                    // Setup said nothing (its message boxes are off): this copy comes back
                    AfterSetup::ComeBack(code) => {
                        self.updater.applying = false;
                        self.update_say(&apply::setup_failed_words(code));
                        self.updater.all_users = false;
                        Effect::Show
                    }
                }
            }
            Answer::Found(_) | Answer::Latest | Answer::Failed(_) | Answer::Deferred | Answer::ForAllUsers(_) => Effect::None,
        }
    }

    /// Put the checked files in place and start the new version (on the window's thread, as
    /// 1.0.16 does).
    fn update_swap(&mut self, version: &str, staged: &Staged) -> Effect {
        let fail = |n: &mut Next, why: &str| {
            n.updater.applying = false;
            n.update_say(why);
            Effect::None
        };
        let m = self.updater.machine.clone();
        // elevated as the machine says, as Update and restart asked it (the swap's own steps
        // ask Windows again before they change anything)
        if let Err(e) = apply::may_install_as((m.elevation)(), version, logic::current()) {
            return fail(self, &e);
        }
        if !self.update_may_change() {
            return fail(self, apply::DISABLED);
        }
        if self.update_busy() {
            return fail(self, apply::BUSY_SWAP);
        }
        let (Some(exe), Some(dir)) = (m.exe.clone(), m.dir()) else { return Effect::None };
        if let Err(why) = apply::swappable(&exe) {
            return fail(self, &why);
        }
        let installed = apply::install(&dir, version, staged, (m.installed)(), &mut || (m.stop_others)(), &mut |said| self.update_progress(said));
        let _launch = match installed {
            Ok(held) => held,
            Err(e) => return fail(self, &e),
        };
        // Give the restarted window the pipe before it tries to claim the name.
        if !self.pause_mcp() {
            self.resume_mcp();
            return fail(self, crate::mcp_bridge::PIPE_BUSY);
        }
        if (m.restart)(&exe, &apply::restart_args(self.page.tree.as_deref())) {
            return Effect::Quit;
        }
        self.resume_mcp();
        // the files are in: Update and restart stays idle in this copy (1.0.16 keeps `applying`)
        self.update_say(apply::REOPEN_BY_HAND);
        Effect::None
    }

    /// Run the checked Setup as administrator (Windows asks), then hide: Setup starts the new
    /// Sprawl when it is done.
    fn update_run_setup(&mut self, held: HeldSetup) -> Effect {
        if self.update_busy() {
            self.updater.applying = false;
            self.update_say(apply::BUSY_SETUP);
            self.updater.all_users = false;
            return Effect::None;
        }
        self.update_progress(apply::STARTING_SETUP);
        if !self.pause_mcp() {
            self.resume_mcp();
            self.updater.applying = false;
            self.updater.all_users = false;
            self.update_say(crate::mcp_bridge::PIPE_BUSY);
            return Effect::None;
        }
        let m = self.updater.machine.clone();
        let Some(process) = (m.run_setup)(self.updater.owner.unwrap_or(0), held.path(), apply::SETUP_ARGS) else {
            self.resume_mcp();
            // a Setup that never ran is let go, so it can be cleaned up and downloaded again
            drop(held);
            self.updater.applying = false;
            self.update_say(apply::SETUP_DECLINED);
            self.updater.all_users = false;
            return Effect::None;
        };
        match process {
            // Setup reads its own file again while it runs: the window goes, the hold stays
            // until Setup's process has ended, and only then does this copy exit
            Some(process) => {
                self.updater.working = true;
                let post = self.post.clone();
                apply::close_when_ended(process, held, apply::SETUP_WAIT, move |end| {
                    if let Some(post) = post {
                        post.send(Msg::Update(Answer::SetupEnded(end)));
                    }
                });
                Effect::Hide
            }
            // Windows gave no handle to wait on: held for as long as this copy lives
            None => {
                self.updater.setup_held = Some(held);
                Effect::Quit
            }
        }
    }
}
