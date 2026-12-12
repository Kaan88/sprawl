use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use sprawl_advisor::community::{self, Status};
use sprawl_advisor::llm::http::Response;
use sprawl_advisor::tuning::COMMUNITY_DAYS;
use sprawl_shell::{format, settings::Settings};

pub const SETTING: &str = "communityFetch";
pub const OFF: &str = "Fetch community cleaners is off in Settings.";
pub const FETCHING: &str = "Fetching winapp2.ini and BleachBit’s cleaners…";
pub const OFFLINE: &str = "Work offline is on.";
pub const UNAVAILABLE: &str = "Community downloads are unavailable in this run.";
pub const MEMORY: &str = "Sprawl couldn’t read the community download preference.";

#[derive(Clone, Copy)]
pub struct Preferences {
    pub choice: Option<bool>,
    pub offline: bool,
    pub days: u64,
}

impl Preferences {
    pub fn read(settings: &Settings) -> Self {
        Self {
            choice: settings.get(SETTING).map(|_| settings.bool(SETTING) == Some(true)),
            offline: settings.offline(),
            days: COMMUNITY_DAYS.clamp(settings.num(COMMUNITY_DAYS.key).map_or(COMMUNITY_DAYS.default, |days| days as u64)),
        }
    }

    pub fn enabled(self, legacy_off: bool) -> bool {
        self.choice.unwrap_or(!legacy_off)
    }
}

pub fn status_line(status: &Status) -> String {
    let Some(fetched) = UNIX_EPOCH.checked_add(std::time::Duration::from_secs(status.fetched)).filter(|_| status.fetched > 0) else {
        return "Community cleaners haven’t been fetched yet.".into();
    };
    let sources: Vec<_> = status.sources.iter().map(|source| {
        let name = format!("{} · {}", source.name, format::plural(source.imported as u64, "cleaner"));
        if source.error.is_empty() { name } else { format!("{name} (download failed)") }
    }).collect();
    format!("Last download attempt {}. {}", format::fmt_time(fetched), sources.join(". ")).trim_end().to_string()
}

type Fetch = Arc<dyn Fn(&str) -> Result<Response, String> + Send + Sync>;
type Gate = Arc<dyn Fn(bool) -> bool + Send + Sync>;
type DownloadResult = Result<Status, String>;

struct Running {
    cancel: Arc<AtomicBool>,
    answer: Receiver<DownloadResult>,
}

pub struct Downloads {
    transport: Option<(Option<PathBuf>, Fetch, Gate)>,
    pub status: Option<Status>,
    checked: bool,
    running: Option<Running>,
}

impl Downloads {
    pub fn new(live: bool) -> Self {
        #[cfg(not(test))]
        let transport = live.then(|| {
            let fetch: Fetch = Arc::new(community::get);
            let gate: Gate = Arc::new(|legacy_off| {
                let prefs = Preferences::read(&Settings::load());
                !prefs.offline && !sprawl_advisor::offline() && prefs.enabled(legacy_off)
            });
            (community::dir(), fetch, gate)
        });
        // Unit tests can only start a download after injecting a transport.
        #[cfg(test)]
        let transport = { let _ = live; None };
        Self { transport, status: None, checked: false, running: None }
    }

    #[cfg(test)]
    pub fn inject(&mut self, path: PathBuf, fetch: impl Fn(&str) -> Result<Response, String> + Send + Sync + 'static) {
        self.transport = Some((Some(path), Arc::new(fetch), Arc::new(|_| true)));
        self.status = Some(Status::default());
    }

    pub fn status(&mut self) -> &Status {
        self.status.get_or_insert_with(|| if self.transport.is_some() { community::status() } else { Status::default() })
    }

    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    pub fn cancel(&self) {
        if let Some(running) = &self.running {
            running.cancel.store(true, Ordering::Release);
        }
    }

    pub fn start(&mut self, automatic: bool, days: u64, legacy_off: bool) -> bool {
        if self.running() || (automatic && self.checked) {
            return false;
        }
        let Some((dir, get, gate)) = self.transport.clone() else { return false };
        self.checked = true;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs());
        if automatic && !community::due_at(self.status(), now, days) {
            return false;
        }
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stopped = cancel.clone();
        std::thread::spawn(move || {
            let allowed = || !stopped.load(Ordering::Acquire) && gate(legacy_off);
            let status = community::update_with(dir.as_deref(), allowed, |url| get(url));
            let _ = tx.send(status);
            crate::views_body::wake();
        });
        self.running = Some(Running { cancel, answer: rx });
        true
    }

    pub fn poll(&mut self) -> Option<Result<bool, String>> {
        let running = self.running.as_ref()?;
        let result = match running.answer.try_recv() {
            Ok(Ok(status)) => { self.status = Some(status); Ok(true) }
            Ok(Err(_)) if running.cancel.load(Ordering::Acquire) => Ok(false),
            Ok(Err(error)) => Err(error),
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("The community download stopped unexpectedly.".into()),
        };
        self.running = None;
        Some(result)
    }
}
