//! Update discovery in the window: Help > Check for Updates, the automatic look at start and
//! once a day, and the bar a newer signed release is offered in. What is looked for, checked
//! and said is `sprawl_shell::update_logic`'s, which the WinUI front end calls too; this is
//! the window's side: the worker, the answer, the settings it reads and keeps.
//!
//! The look is a GitHub request on a worker thread, never on the window's. Applying what is
//! offered (download, Setup, restart) is the next step of the port: the bar's Update and
//! restart is grey until then.

use std::sync::Arc;
use std::time::Instant;

use sprawl_shell::update_logic::{self as logic, Avail};

use crate::update_bar::{self, Out, UpdateBar};
use crate::{Msg, Next};

/// What a look found, as the worker tells the window.
pub(crate) enum Answer {
    Found(Avail),
    Latest,
    Failed(String),
}

/// The look itself. The window's is the GitHub check; a test gives its own, which never goes
/// out.
pub(crate) type Look = Arc<dyn Fn() -> Result<Option<Avail>, String> + Send + Sync>;

pub(crate) struct Updater {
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
    /// The instant the window's "update" timer was last set for.
    armed: Option<Instant>,
}

impl Default for Updater {
    fn default() -> Updater {
        Updater {
            schedule: logic::Schedule::default(),
            started: false,
            running: false,
            manual: false,
            avail: None,
            look: Arc::new(|| logic::guarded(|| logic::check(false))),
            armed: None,
        }
    }
}

impl Updater {
    #[cfg(test)]
    pub(crate) fn with_look(look: impl Fn() -> Result<Option<Avail>, String> + Send + Sync + 'static) -> Updater {
        Updater { look: Arc::new(look), ..Updater::default() }
    }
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

    /// The automatic look may go out: the switch is on, not offline, and not a timing run. The
    /// port has no setup wizard (it is 2.1's), so nothing holds the first look for one: the
    /// shared schedule can hold for a wizard, and 2.1's wizard should restore the hold here
    /// (pass its `wizard_done` to `first_look` and `release`, and to `auto_allowed`).
    pub(crate) fn update_auto(&self) -> bool {
        self.page.settings.bool("oUpdates").unwrap_or(true) && !self.update_offline() && self.profile && self.saves
    }

    /// Each frame and each "update" timer: the first look when the first frame is up, the
    /// look, the daily one when due. `arm` sets the "update" timer.
    pub(crate) fn update_tick(&mut self, now: Instant, arm: impl FnOnce(Instant)) {
        if !self.updater.started && self.drives_asked && self.profile && self.bench.is_none() && !self.time {
            self.updater.started = true;
            self.updater.schedule.start(now);
            if self.updater.schedule.first_look(self.update_auto(), true) {
                self.update_look(false);
            }
        }
        if !self.updater.started {
            return;
        }
        self.updater.schedule.release(now, true);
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
        if manual {
            if self.update_offline() {
                self.page.said = Some(logic::manual_failed_words(sprawl_advisor::OFFLINE_MSG));
                return;
            }
            self.page.said = Some(logic::LOOKING.into());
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

    /// A look answered.
    pub(crate) fn update_answer(&mut self, answer: Answer) {
        self.updater.running = false;
        let manual = std::mem::take(&mut self.updater.manual);
        match answer {
            Answer::Found(found) => {
                self.update_reached();
                if logic::skipped(self.page.settings.get(SKIP_KEY), &found.version, manual) {
                    return;
                }
                let bar = UpdateBar::new(
                    &found.version,
                    logic::offer_title(&found.version),
                    logic::offer_sub(logic::current()),
                    logic::plain(&found.notes),
                    update_bar::install_later(&logic::releases_page()),
                );
                self.updater.avail = Some(found);
                if manual {
                    self.page.help_card = None;
                }
                self.page.update_bar = Some(bar);
                self.page.touch();
            }
            Answer::Latest => {
                self.update_reached();
                if manual {
                    self.page.said = Some(logic::latest_words(logic::current()));
                }
            }
            Answer::Failed(why) if manual => self.page.said = Some(logic::manual_failed_words(&why)),
            Answer::Failed(why) => {
                // the daily look stays quiet once or twice (offline), then says so
                let fails = self.page.settings.num(FAILS_KEY).unwrap_or(0.0) as u32 + 1;
                self.keep(FAILS_KEY, fails.to_string());
                if let Some(said) = logic::daily_failed_words(fails, &why) {
                    self.page.said = Some(said);
                }
            }
        }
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
        }
    }

    /// Help > Check for Updates Automatically: the switch turned over, kept and ticked.
    pub(crate) fn update_switch(&mut self) {
        let on = !self.page.settings.bool("oUpdates").unwrap_or(true);
        self.page.set_updates_switch(on);
        self.write_setting("oUpdates", if on { "1" } else { "0" }.into());
    }
}
