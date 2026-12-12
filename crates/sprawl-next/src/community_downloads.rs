use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use sprawl_advisor::cleaners::CleanerDef;
use sprawl_advisor::community::{self, FileRevision, PackRevision, Status, Update};
use sprawl_advisor::memory::Memory;
#[cfg(test)]
use sprawl_advisor::llm::http::Response;
use sprawl_advisor::tuning::COMMUNITY_DAYS;
use sprawl_shell::{format, settings::Settings};

pub const SETTING: &str = "communityFetch";
pub const OFF: &str = "Fetch community cleaners is off in Settings.";
pub const FETCHING: &str = "Fetching winapp2.ini and BleachBit’s cleaners…";
pub const OFFLINE: &str = "Work offline is on.";
pub const UNAVAILABLE: &str = "Community downloads are unavailable in this run.";
pub const MEMORY: &str = "Sprawl couldn’t read the community download preference.";

#[derive(Clone, Copy, PartialEq, Eq)]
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

type Fetch = Arc<dyn Fn(Option<u64>, &AtomicBool) -> Result<Update, String> + Send + Sync>;
type ReadCatalogue = fn(&std::path::Path) -> Vec<CleanerDef>;

#[derive(Default)]
struct Revision {
    packs: PackRevision,
    status: Option<FileRevision>,
}

#[derive(Default)]
pub struct DiskChanges {
    pub packs: bool,
    pub status: bool,
}

struct Running {
    cancel: Arc<AtomicBool>,
    answer: Receiver<Result<Update, String>>,
    #[cfg(test)]
    worker: std::thread::JoinHandle<()>,
}

pub struct Downloads {
    transport: Option<Fetch>,
    dir: Option<PathBuf>,
    catalogue_reader: ReadCatalogue,
    revision: Option<Revision>,
    last_refresh: Option<Instant>,
    profile: Option<PathBuf>,
    profile_revision: Option<(Option<FileRevision>, Option<FileRevision>)>,
    pub status: Option<Status>,
    checked: bool,
    running: Option<Running>,
}

impl Downloads {
    pub fn new(live: bool) -> Self {
        #[cfg(not(test))]
        let transport = live.then(|| Arc::new(|days: Option<u64>, cancel: &AtomicBool| {
            community::update_profile(days, || {
                let prefs = Preferences::read(&Settings::load());
                !cancel.load(Ordering::Acquire) && !prefs.offline && !sprawl_advisor::offline()
                    && prefs.choice.unwrap_or_else(|| Memory::load_app().is_ok_and(|m| !m.community_off))
            })
        }) as Fetch);
        // Unit tests can only start a download after injecting a transport.
        #[cfg(test)]
        let transport: Option<Fetch> = None;
        let profile = (live && cfg!(not(test))).then(|| std::env::var_os("APPDATA").map(PathBuf::from)).flatten();
        let dir = profile.as_ref().map(|profile| profile.join(r"Sprawl\advisor\community"));
        Self {
            transport, dir, profile, profile_revision: None, catalogue_reader: |dir| community::catalogue_in(dir, &mut community::taken_ids()),
            revision: None, last_refresh: None, status: None, checked: false, running: None,
        }
    }

    #[cfg(test)]
    pub fn inject(&mut self, path: PathBuf, fetch: impl Fn(&str) -> Result<Response, String> + Send + Sync + 'static) {
        self.dir = Some(path.clone());
        self.transport = Some(Arc::new(move |days, cancel| {
            community::update_with(&path, days, Default::default, || !cancel.load(Ordering::Acquire), &fetch)
        }));
        self.catalogue_reader = |dir| community::catalogue_in(dir, &mut Default::default());
    }

    #[cfg(test)]
    pub fn watch_profile(&mut self, path: PathBuf) {
        self.profile = Some(path);
    }

    pub fn status(&mut self) -> &Status {
        self.status.get_or_insert_with(|| community::status_in(self.dir.as_deref()))
    }

    pub fn ready_for_auto(&self) -> bool {
        !self.checked && self.transport.is_some()
    }

    pub fn refresh_disk(&mut self) -> DiskChanges {
        let Some(dir) = &self.dir else { return DiskChanges::default() };
        let current = Revision { packs: community::pack_revision(dir), status: community::file_revision(&dir.join("status.toml")) };
        let changes = DiskChanges {
            packs: self.revision.as_ref().is_some_and(|old| old.packs != current.packs),
            status: self.revision.as_ref().is_none_or(|old| old.status != current.status),
        };
        if changes.status {
            self.status = Some(community::status_in(Some(dir)));
        }
        self.revision = Some(current);
        changes
    }

    pub fn refresh_due(&mut self) -> bool {
        if self.last_refresh.is_some_and(|last| last.elapsed() < Duration::from_millis(500)) {
            return false;
        }
        self.last_refresh = Some(Instant::now());
        true
    }

    pub fn profile_changes(&mut self) -> Option<(Preferences, Result<Memory, String>)> {
        let profile = self.profile.as_ref()?;
        let base = profile.join("Sprawl");
        let revision = (community::file_revision(&base.join("settings.ini")), community::file_revision(&base.join(r"advisor\memory.toml")));
        if self.profile_revision == Some(revision) { return None; }
        self.profile_revision = Some(revision);
        Some((Preferences::read(&Settings::load_from(&base.join("settings.ini"))), Memory::load_app_from(profile).map_err(|e| e.to_string())))
    }

    pub fn catalogue_job(&self) -> Option<impl FnOnce() -> Vec<CleanerDef> + Send + 'static> {
        let dir = self.dir.clone()?;
        let reader = self.catalogue_reader;
        Some(move || reader(&dir))
    }

    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    pub fn cancel(&self) {
        if let Some(running) = &self.running {
            running.cancel.store(true, Ordering::Release);
        }
    }

    pub fn start(&mut self, automatic: bool, days: u64) -> bool {
        if self.running() || (automatic && self.checked) {
            return false;
        }
        let Some(fetch) = self.transport.clone() else { return false };
        self.checked = true;
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stopped = cancel.clone();
        let _worker = std::thread::spawn(move || {
            let status = fetch(automatic.then_some(days), &stopped);
            let _ = tx.send(status);
            crate::views_body::wake();
        });
        self.running = Some(Running { cancel, answer: rx, #[cfg(test)] worker: _worker });
        true
    }

    pub fn poll(&mut self) -> Option<(bool, Option<String>)> {
        let running = self.running.as_ref()?;
        let result = match running.answer.try_recv() {
            Ok(Ok(update)) => {
                let changed = self.refresh_disk();
                if update.status_error.is_some() { self.status = Some(update.status); }
                (changed.packs || update.packs_changed, update.status_error.map(|error| format!("Couldn’t save community download status. {error}")))
            }
            Ok(Err(_)) if running.cancel.load(Ordering::Acquire) => (false, None),
            Ok(Err(error)) => (false, Some(error)),
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => (false, Some("The community download stopped unexpectedly.".into())),
        };
        let _finished = self.running.take();
        #[cfg(test)]
        if let Some(finished) = _finished { finished.worker.join().unwrap(); }
        Some(result)
    }
}

#[cfg(test)]
impl Drop for Downloads {
    fn drop(&mut self) {
        self.cancel();
        if let Some(running) = self.running.take() { let _ = running.worker.join(); }
    }
}

pub fn selection_current(prefs: Preferences, memory: &Memory, reviewed: &[&CleanerDef], current: &[CleanerDef]) -> bool {
    prefs.enabled(memory.community_off) && reviewed.iter().all(|def| {
        memory.community_on.get(&def.id).is_some_and(|hash| *hash == community::fingerprint(&def.text))
            && current.iter().any(|now| now.id == def.id && now.text == def.text)
    })
}
