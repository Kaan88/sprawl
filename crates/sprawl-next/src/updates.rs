//! Update discovery in the window: Help > Check for Updates, the automatic look at start and
//! once a day, and the bar a newer signed release is offered in. What is looked for, checked
//! and said is `sprawl_shell::update_logic`'s, which the WinUI front end calls too; this is
//! the window's side: the worker, the answer, the settings it reads and keeps.
//!
//! The look is a GitHub request on a worker thread, never on the window's. Applying what is
//! offered (Update and restart: download, swap or Setup, the hand-off from an elevated copy,
//! restart) is `update_steps`, on the steps `sprawl_shell::update_apply` shares with WinUI.

use std::sync::Arc;
use std::time::Instant;

use sprawl_shell::update_apply::{self as apply, HeldSetup, SetupEnd, Staged};
use sprawl_shell::update_logic::{self as logic, Avail};

use crate::update_bar::{Out, UpdateBar};
use crate::update_steps::{Effect, Machine};
use crate::{Msg, Next};

/// What a look found, or what a step of applying did, as a worker tells the window.
pub(crate) enum Answer {
    Found(Avail),
    Latest,
    Failed(String),
    /// What applying is doing now (which file is downloading).
    Progress(String),
    /// The release's files are downloaded and checked, in the stage: swap them in.
    Staged(String, Staged),
    /// The answer of "Install for all users"'s own look (the latest release, newer or not):
    /// only this answer goes on to Setup, whatever `Updater::all_users` says.
    ForAllUsers(Result<Option<Avail>, String>),
    /// The release's Setup is downloaded, checked and held: run it.
    SetupReady(HeldSetup),
    /// A download or check of applying failed: why.
    ApplyFailed(String),
    /// A handed-over update: the elevated copy that handed it over has closed (or the wait
    /// ended), so its Update carries on here.
    Resume,
    /// The Setup that was started has ended (or the wait for it has).
    SetupEnded(SetupEnd),
}

/// The look itself. The window's is the GitHub check; a test gives its own, which never goes
/// out.
pub(crate) type Look = Arc<dyn Fn() -> Result<Option<Avail>, String> + Send + Sync>;

pub(crate) struct Updater {
    pub(crate) network_settings: Option<Arc<dyn Fn() -> crate::Settings + Send + Sync>>,
    pub(crate) schedule: logic::Schedule,
    /// The first look's turn has come (the first frame is on screen).
    started: bool,
    /// A look is out and has not answered.
    pub(crate) running: bool,
    /// The look in flight was asked for from the Help menu: say so when there is nothing new
    /// or it failed.
    pub(crate) manual: bool,
    /// What is offered (kept after Later, so the daily look does not offer it again).
    pub(crate) avail: Option<Avail>,
    look: Look,
    /// The look for "Install for all users": the latest release, newer or not (1.0.16's
    /// `check(true)`). A test gives its own.
    pub(crate) look_all: Look,
    /// "Install for all users" runs (1.0.16's `all_users`): its words go in the footer. What
    /// goes on to Setup is decided by the answer ([`Answer::ForAllUsers`]), never by this.
    pub(crate) all_users: bool,
    /// The instant the window's "update" timer was last set for.
    armed: Option<Instant>,
    /// Downloading or swapping: Update and restart does nothing meanwhile (1.0.16's `applying`).
    pub(crate) applying: bool,
    /// A worker of applying is out (a download, the wait for an elevated copy to close, the
    /// wait for Setup): no look and no second Update starts meanwhile.
    pub(crate) working: bool,
    /// Started by an elevated copy to install this version without administrator rights.
    /// Cleared by the first look's answer, whatever it is.
    pub(crate) resume: Option<String>,
    /// Why a hand-off from an elevated copy could not be taken (said at start).
    pub(crate) resume_error: Option<String>,
    /// The user agreed to close the other Sprawl processes for this update.
    pub(crate) others_ok: bool,
    /// Setup started with no process to wait on: held as checked until this copy has closed.
    pub(crate) setup_held: Option<HeldSetup>,
    /// The window questions and Windows' administrator prompt belong to (its handle).
    pub(crate) owner: Option<isize>,
    /// What a press of Update and restart asked of the window, for the host to do.
    pub(crate) pending: Option<Effect>,
    /// What earlier updates left behind, being cleared at start; joined before staging.
    pub(crate) cleaning: Option<std::thread::JoinHandle<()>>,
    /// This copy's file, its folder, the downloads, the processes, the prompts: what applying
    /// touches, a test's fakes in tests.
    pub(crate) machine: Machine,
}

impl Default for Updater {
    fn default() -> Updater {
        Updater {
            network_settings: None,
            schedule: logic::Schedule::default(),
            started: false,
            running: false,
            manual: false,
            avail: None,
            look: Arc::new(|| logic::guarded(|| logic::check(false))),
            look_all: Arc::new(|| {
                // a test gives its own look: none goes online
                #[cfg(test)]
                {
                    Err("a test never looks".to_string())
                }
                #[cfg(not(test))]
                {
                    logic::guarded(|| logic::check(true))
                }
            }),
            all_users: false,
            armed: None,
            applying: false,
            working: false,
            resume: None,
            resume_error: None,
            others_ok: false,
            setup_held: None,
            owner: None,
            pending: None,
            cleaning: None,
            machine: Machine::default(),
        }
    }
}

impl Updater {
    #[cfg(test)]
    pub(crate) fn with_look(look: impl Fn() -> Result<Option<Avail>, String> + Send + Sync + 'static) -> Updater {
        Updater { look: Arc::new(look), ..Updater::default() }
    }
}

/// What "Install for all users" says (1.0.16's words).
pub(crate) const ALL_USERS_NOT_HERE: &str = "Sprawl can't download Setup in this run.";
pub(crate) const ALL_USERS_BUSY: &str = "A scan or file operation is running. Try again when it has finished.";
pub(crate) const ALL_USERS_LOOKING: &str = "Looking for the latest Sprawl Setup...";
pub(crate) const ALL_USERS_NONE: &str = "there is no release to install";

/// Why "Install for all users" stopped, in 1.0.16's words.
pub(crate) fn all_users_failed(why: &str) -> String {
    format!("Sprawl couldn't be installed for all users: {why}")
}

/// The latest release is older than this copy: Setup would put the older version in Program
/// Files (it has no check of its own), so it is not run.
pub(crate) fn all_users_older(latest: &str, current: &str) -> String {
    format!("the latest release, {latest}, is older than this copy ({current}). Nothing was changed.")
}

/// The setting that holds the version the user skipped, and the count of daily looks that
/// failed (the WinUI front end's keys).
const SKIP_KEY: &str = "update_skip";
const FAILS_KEY: &str = "update_fails";

impl Next {
    /// Whether Work offline, or a sealed profile, keeps every request in.
    fn update_offline(&self) -> bool {
        self.page.settings.offline() || sprawl_advisor::offline()
    }

    pub(crate) fn update_dispatch_offline(&self) -> bool {
        self.update_offline() || self.updater.network_settings.as_ref().is_some_and(|read| read().offline())
    }

    /// Automatic checks wait for setup and respect the saved Network choices.
    pub(crate) fn update_auto(&self) -> bool {
        logic::auto_allowed(self.setup_done()) && self.page.settings.bool("oUpdates").unwrap_or(true) && !self.update_offline() && self.profile && self.saves
    }

    /// Each frame and each "update" timer: the first look when the first frame is up, the
    /// look, the daily one when due. `arm` sets the "update" timer.
    pub(crate) fn update_tick(&mut self, now: Instant, arm: impl FnOnce(Instant)) {
        if !self.updater.started && self.drives_asked && self.profile && self.bench.is_none() && !self.time {
            self.updater.started = true;
            // what earlier updates left (a recovery copy no longer needed, .old files, a stage,
            // Setup downloads), cleared off the window's thread
            if self.update_may_change() {
                let (dir, parent) = (self.updater.machine.dir(), self.updater.machine.setup_parent.clone());
                self.updater.cleaning = Some(std::thread::spawn(move || apply::startup_cleanup(dir.as_deref(), parent.as_deref())));
            }
            self.updater.schedule.start(now);
            if let Some(why) = self.updater.resume_error.take() {
                self.page.said = Some(why);
            }
            if self.updater.resume.is_some() && self.update_may_change() {
                // handed over by an elevated copy: look now, whatever the switch says
                self.update_look(true);
                if self.updater.running {
                    self.page.said = Some(apply::RESUMING.into());
                } else {
                    // the look didn't go (working offline): the hand-off is dropped, so a later
                    // automatic look never installs without a press
                    self.updater.resume = None;
                }
            } else if self.updater.schedule.first_look(self.update_auto(), self.setup_done()) {
                self.update_look(false);
            }
        }
        if !self.updater.started {
            return;
        }
        self.updater.schedule.release(now, self.setup_done());
        if self.updater.schedule.due(now, !self.updater.running && self.updater.avail.is_none()) && self.update_auto() {
            self.update_look(false);
        }
        if let Some(at) = self.updater.schedule.next().filter(|at| self.updater.armed != Some(*at)) {
            self.updater.armed = Some(at);
            arm(at);
        }
    }

    /// Looks for a newer release on a worker. `manual`: asked from the Help menu, so it says
    /// what it found; the automatic look says nothing unless something is out.
    pub(crate) fn update_look(&mut self, manual: bool) {
        // applying runs: 1.0.16 starts no look meanwhile, and says nothing
        if self.updater.working {
            return;
        }
        if manual {
            if self.update_dispatch_offline() {
                self.page.said = Some(logic::manual_failed_words(sprawl_advisor::OFFLINE_MSG));
                return;
            }
            self.page.said = Some(logic::LOOKING.into());
        } else if self.updater.network_settings.as_ref().is_some_and(|read| {
            let settings = read();
            !logic::auto_allowed(settings.bool(crate::settings_data::WIZARD_DONE) == Some(true))
                || settings.offline() || !settings.bool("oUpdates").unwrap_or(true)
        }) {
            return;
        }
        if self.updater.running {
            // a look is out already (the automatic one at start): the user's ask is its
            // answer's to say
            self.updater.manual |= manual;
            return;
        }
        let Some(post) = self.post.clone() else { return };
        self.updater.manual = manual;
        self.updater.running = true;
        let look = self.updater.look.clone();
        std::thread::spawn(move || {
            post.send(Msg::Update(match look() {
                Ok(Some(found)) => Answer::Found(found),
                Ok(None) => Answer::Latest,
                Err(why) => Answer::Failed(why),
            }));
        });
    }

    /// "Install for all users" (the offer's button), as 1.0.16's `install_for_all_users`: not
    /// while an update or a look runs, nor in a run that may change nothing or works offline, nor
    /// while a scan or a file operation runs; then the latest release is looked for, and its
    /// Setup downloaded, checked and run as administrator (the update's own steps,
    /// `update_start_setup` and `update_run_setup`).
    pub(crate) fn install_for_all_users(&mut self) {
        if self.updater.applying || self.updater.running || self.updater.working {
            return;
        }
        if !self.update_may_change() || self.update_dispatch_offline() {
            self.page.said = Some(ALL_USERS_NOT_HERE.into());
            return;
        }
        if self.update_busy() {
            self.page.said = Some(ALL_USERS_BUSY.into());
            return;
        }
        let Some(post) = self.post.clone() else { return };
        self.updater.all_users = true;
        self.updater.manual = true;
        self.updater.running = true;
        self.page.said = Some(ALL_USERS_LOOKING.into());
        let look = self.updater.look_all.clone();
        std::thread::spawn(move || post.send(Msg::Update(Answer::ForAllUsers(look()))));
    }

    /// "Install for all users"'s look answered: the release found goes in at once, through
    /// Setup (`update_start_setup`, then `update_run_setup`), unless it is older than this copy.
    fn all_users_answer(&mut self, found: Result<Option<Avail>, String>) -> Effect {
        self.updater.running = false;
        // a Check for Updates asked meanwhile is answered by this: nothing more to say
        self.updater.manual = false;
        let found = match found {
            Ok(Some(f)) if sprawl_install::newer(logic::current(), &f.version) => Err(all_users_older(&f.version, logic::current())),
            Ok(Some(f)) => Ok(f),
            Ok(None) => Err(ALL_USERS_NONE.to_string()),
            Err(why) => Err(why),
        };
        match found {
            Ok(f) => {
                self.updater.avail = Some(f.clone());
                self.update_start_setup(f);
            }
            Err(why) => {
                self.updater.all_users = false;
                self.page.said = Some(all_users_failed(&why));
            }
        }
        Effect::None
    }

    /// A look answered, or a step of applying did: what the window does next.
    pub(crate) fn update_answer(&mut self, answer: Answer) -> Effect {
        let answer = match answer {
            Answer::ForAllUsers(found) => return self.all_users_answer(found),
            Answer::Found(_) | Answer::Latest | Answer::Failed(_) => answer,
            step => return self.update_step(step),
        };
        self.updater.running = false;
        // an ordinary look's answer: no install for all users runs (none starts while a look is
        // out, and no look starts while one runs), so a flag left set is cleared here and the
        // update's words go back to its bar
        self.updater.all_users = false;
        let manual = std::mem::take(&mut self.updater.manual);
        match answer {
            Answer::Found(found) => {
                self.update_reached();
                if logic::skipped(self.page.settings.get(SKIP_KEY), &found.version, manual) {
                    return Effect::None;
                }
                let bar = UpdateBar::new(&found.version, logic::offer_title(&found.version), logic::offer_sub(logic::current()), logic::plain(&found.notes), String::new());
                // handed over by the elevated copy that is closing: this one is it
                let resume = self.updater.resume.take().is_some_and(|v| v == found.version);
                self.updater.avail = Some(found);
                if manual {
                    self.page.help_card = None;
                }
                self.page.update_bar = Some(bar);
                self.page.touch();
                if resume {
                    self.update_wait_for_admin();
                }
            }
            Answer::Latest => {
                self.updater.resume = None;
                self.update_reached();
                if manual {
                    self.page.said = Some(logic::latest_words(logic::current()));
                }
            }
            Answer::Failed(why) if manual => {
                self.updater.resume = None;
                self.page.said = Some(logic::manual_failed_words(&why));
            }
            Answer::Failed(why) => {
                self.updater.resume = None;
                // the daily look stays quiet once or twice (offline), then says so
                let fails = self.page.settings.num(FAILS_KEY).unwrap_or(0.0) as u32 + 1;
                self.keep(FAILS_KEY, fails.to_string());
                if let Some(said) = logic::daily_failed_words(fails, &why) {
                    self.page.said = Some(said);
                }
            }
            _ => {}
        }
        Effect::None
    }

    /// GitHub answered: the run of failed daily looks starts over.
    fn update_reached(&mut self) {
        if self.page.settings.num(FAILS_KEY).is_some_and(|n| n > 0.0) {
            self.keep(FAILS_KEY, "0".into());
        }
    }

    /// An event for the bar, when one is shown and no popup is over it. True when the bar took
    /// it.
    pub(crate) fn update_bar_event(&mut self, event: &mdshared_ui::host::Event) -> bool {
        if self.popup_open() {
            return false;
        }
        let pointer = self.pointer;
        let Some(bar) = &mut self.page.update_bar else { return false };
        match bar.event(event, pointer) {
            Out::Unused => false,
            Out::Used => {
                self.page.hover = None;
                true
            }
            Out::Later => {
                self.page.update_bar = None;
                self.page.hover = None;
                self.page.touch();
                true
            }
            Out::Skip => {
                if let Some(bar) = self.page.update_bar.take() {
                    self.keep(SKIP_KEY, bar.version);
                }
                self.page.hover = None;
                self.page.touch();
                true
            }
            Out::Now => {
                self.page.hover = None;
                let effect = self.update_now();
                self.updater.pending = Some(effect);
                self.page.touch();
                true
            }
        }
    }

    /// Help > Check for Updates Automatically: the switch turned over, kept and ticked.
    pub(crate) fn update_switch(&mut self) {
        let on = !self.page.settings.bool("oUpdates").unwrap_or(true);
        self.page.set_updates_switch(on);
        self.write_setting("oUpdates", if on { "1" } else { "0" }.into());
    }
}
