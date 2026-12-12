//! The provider editor's draft. Only the AI configuration goes in ai.toml; the typed key
//! has its own edit state and only reaches Credential Manager or an explicit connection test.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, mpsc};

use sprawl_advisor::config::{self, AiConfig, CredentialTarget, Detected, KeyFailures, KeyRepair, Provider};
use sprawl_advisor::llm::{Stop, codex, effort, models};
use sprawl_shell::{format::plural, settings::Settings, wizard_logic};

use crate::settings_data::{Store, snapshot};

pub(crate) const CLI_ADMIN_KEY: &str = "adminClaudeCode";

type Save = fn(&Store, &AiConfig, &AiConfig, bool, Option<&str>, &[CredentialTarget], &[KeyRepair]) -> std::io::Result<(AiConfig, KeyFailures)>;
type List = fn(Provider, &str, Option<&str>) -> Result<Vec<String>, String>;

/// The system side of the editor. A fixture can supply its own config and credentials,
/// detection and transport, including the process-wide offline gate.
#[derive(Clone, Copy)]
pub(crate) struct Io {
    pub load: fn() -> std::io::Result<Option<AiConfig>>,
    pub save: Save,
    pub key_saved: fn(Provider, &str) -> std::io::Result<bool>,
    pub probe: fn() -> Detected,
    pub list: List,
    pub local_models: fn(Provider) -> Vec<String>,
    pub codex_cache: fn() -> codex::ModelCache,
    pub test_cli: fn(&AiConfig, Stop) -> Result<(), String>,
    pub offline: fn() -> bool,
}

impl Io {
    pub const SYSTEM: Self = Self {
        load: AiConfig::load_existing,
        save: |_, edit, base, from_wizard, key, forget, repairs| edit.save_provider_edit(base, from_wizard, key.is_some(), |saved| {
            (saved.clone(), config::apply_key_changes(saved, key, forget, repairs))
        }).map(|(_, saved)| saved),
        key_saved: config::key_presence,
        probe: Detected::probe,
        list: models::list,
        local_models: models::local,
        codex_cache: codex::model_cache,
        test_cli: models::test_cli,
        offline: sprawl_advisor::read_only,
    };
}

fn wizard_config(settings: &Settings) -> AiConfig {
    let provider = match settings.get("wizardAiProvider") {
        Some("anthropic") => Provider::Anthropic,
        Some("claude-code") => Provider::ClaudeCode,
        Some("codex") => Provider::Codex,
        Some("open-ai") => Provider::OpenAi,
        _ => Provider::Off,
    };
    AiConfig {
        provider, model: provider.default_model().into(),
        web_lookup: settings.bool("aiWebLookup").unwrap_or(false), ..AiConfig::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field { Provider, Saved, Name, Service, Address, Key, Model, ModelList, Effort }

impl Field {
    pub fn key(self) -> &'static str {
        match self {
            Self::Provider => "ai",
            Self::Saved => "aiSaved",
            Self::Name => "aiName",
            Self::Service => "aiService",
            Self::Address => "aiAddress",
            Self::Key => "aiKey",
            Self::Model => "aiModel",
            Self::ModelList => "aiModelList",
            Self::Effort => "aiEffort",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action { Detect, UseDetected, Test, Forget, Remove }

enum Answer { Detected(Detected), Tested(Vec<String>) }
type Reply = Result<Answer, String>;

struct Job {
    rx: mpsc::Receiver<Reply>,
    stop: Stop,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

pub(crate) struct Editor {
    pub config: AiConfig,
    disk: AiConfig,
    from_wizard: bool,
    load_failed: bool,
    pub io: Option<Io>,
    named_from: String,
    typed: String,
    forget: Vec<CredentialTarget>,
    repairs: Vec<KeyRepair>,
    pub has_key: bool,
    pub key_read_failed: bool,
    pub detected: Option<Detected>,
    models: Vec<String>,
    codex: Option<codex::ModelCache>,
    codex_rx: Option<mpsc::Receiver<codex::ModelCache>>,
    job: Option<Job>,
    key_saved_for: Option<CredentialTarget>,
}

impl Editor {
    pub fn new(settings: &Settings, fixture: &AiConfig, io: Option<Io>) -> Self {
        let (config, from_wizard, load_failed) = match io.map(|io| (io.load)()) {
            Some(Ok(Some(saved))) => (saved, false, false),
            Some(Ok(None)) => (wizard_config(settings), true, false),
            Some(Err(_)) => (AiConfig::default(), false, true),
            None if settings.get(crate::settings_data::WIZARD_PROVIDER).is_some() => (wizard_config(settings), false, false),
            None => (fixture.clone(), false, false),
        };
        let mut editor = Self {
            named_from: config.custom.clone(), disk: config.clone(), config, from_wizard, load_failed, io, typed: String::new(),
            forget: Vec::new(), repairs: Vec::new(), has_key: false, key_read_failed: false, detected: None,
            models: Vec::new(), codex: None, codex_rx: None, job: None, key_saved_for: None,
        };
        editor.check_key();
        editor.models = editor.local_models();
        editor
    }

    pub fn unavailable(&self, store: &Store) -> Option<&'static str> {
        if *store == Store::Never || self.io.is_none() {
            Some("AI settings are unavailable in this run.")
        } else if self.load_failed {
            Some("Couldn't read the saved AI settings. Reopen Settings after fixing the file.")
        } else {
            None
        }
    }

    pub fn request_refusal(&self, store: &Store, saved_offline: bool, draft_offline: bool) -> Option<&'static str> {
        self.unavailable(store).or_else(|| {
            let offline = saved_offline || self.io.is_some_and(|io| (io.offline)());
            (!wizard_logic::request_allowed(draft_offline, offline)).then_some(sprawl_advisor::OFFLINE_MSG)
        })
    }

    pub fn typed(&self) -> &str { &self.typed }

    fn target(&self) -> Option<CredentialTarget> {
        CredentialTarget::for_provider(self.config.provider, &self.config.base_url)
    }

    pub fn forgetting(&self) -> bool {
        self.target().is_some_and(|target| self.forget.contains(&target))
    }

    pub fn has_saved_provider(&self) -> bool {
        !self.named_from.is_empty()
    }

    pub fn saved_provider_pick(&self) -> usize {
        self.config.customs.iter().position(|c| c.name.eq_ignore_ascii_case(&self.named_from)).map_or(0, |i| i + 1)
    }

    fn check_key(&mut self) {
        let target = self.target();
        if target != self.key_saved_for {
            let read = self.io.filter(|_| target.is_some()).map_or(Ok(false), |io| (io.key_saved)(self.config.provider, &self.config.base_url));
            self.key_read_failed = read.is_err();
            self.has_key = read.unwrap_or(false);
            self.key_saved_for = target;
        }
    }

    fn local_models(&self) -> Vec<String> {
        if self.config.provider == Provider::ClaudeCode {
            self.io.map_or_else(Vec::new, |io| (io.local_models)(Provider::ClaudeCode))
        } else {
            Vec::new()
        }
    }

    pub fn load_codex_cache(&mut self, wake: Option<Arc<dyn Fn() + Send + Sync>>) {
        let (Some(io), Some(wake)) = (self.io, wake) else { return; };
        if self.config.provider != Provider::Codex || self.codex.is_some() || self.codex_rx.is_some() { return; }
        let (tx, rx) = mpsc::channel();
        self.codex_rx = Some(rx);
        std::thread::spawn(move || {
            let cache = std::panic::catch_unwind(io.codex_cache).unwrap_or_default();
            let _ = tx.send(cache);
            wake();
        });
    }

    pub fn poll_codex_cache(&mut self) -> bool {
        let Some(rx) = &self.codex_rx else { return false; };
        let cache = match rx.try_recv() {
            Ok(cache) => cache,
            Err(mpsc::TryRecvError::Disconnected) => codex::ModelCache::default(),
            Err(mpsc::TryRecvError::Empty) => return false,
        };
        self.codex = Some(cache);
        self.codex_rx = None;
        true
    }

    pub fn model_choices(&self) -> &[String] {
        if self.config.provider == Provider::Codex {
            self.codex.as_ref().map_or(&[], |cache| cache.models.as_slice())
        } else {
            &self.models
        }
    }

    pub fn model_pick(&self) -> usize {
        self.model_choices().iter().position(|model| model == self.config.model.trim()).map_or(0, |i| i + 1)
    }

    pub fn effort_levels(&self) -> Vec<String> {
        if self.config.provider == Provider::Codex {
            self.codex.as_ref().map_or_else(Vec::new, |cache| cache.efforts(&self.config.model))
        } else {
            effort::levels(self.config.provider, &self.config.base_url, &self.config.model)
        }
    }

    pub fn cancel_request(&mut self) {
        self.job = None;
    }

    fn connection_changed(&mut self) {
        self.typed.clear();
        self.cancel_request();
        self.models = self.local_models();
        self.check_key();
    }

    fn select(&mut self, provider: Provider) {
        if self.config.provider != provider {
            self.config.provider = provider;
            self.config.custom.clear();
            self.named_from.clear();
            if wizard_logic::use_default_model(provider, &self.config.model) {
                self.config.model = provider.default_model().into();
            }
            self.connection_changed();
        }
    }

    fn address(&mut self, url: String) {
        if url != self.config.base_url {
            self.config.base_url = url;
            self.connection_changed();
        }
    }

    /// Returns true when the controls or options changed and must be laid out again.
    pub fn change(&mut self, field: Field, value: mdshared_ui::settings::Value) -> bool {
        use mdshared_ui::settings::Value::{Choice, Text};
        match (field, value) {
            (Field::Provider, Choice(i)) => self.select(wizard_logic::provider_at(i)),
            (Field::Saved, Choice(i)) => {
                if let Some(saved) = i.checked_sub(1).and_then(|i| self.config.customs.get(i)) {
                    let name = saved.name.clone();
                    if self.config.use_custom(&name) {
                        self.named_from = name;
                        self.connection_changed();
                    }
                }
            }
            (Field::Service, Choice(i)) => {
                if let Some(url) = models::preset_url(i) { self.address(url.into()); }
            }
            (Field::Address, Text(url)) => {
                let before = (self.has_key, self.key_read_failed, self.forgetting(), models::preset_index(&self.config.base_url), self.effort_levels());
                let had_key_or_models = !self.typed.is_empty() || !self.models.is_empty();
                self.address(url);
                return had_key_or_models || before != (
                    self.has_key, self.key_read_failed, self.forgetting(), models::preset_index(&self.config.base_url), self.effort_levels(),
                );
            }
            (Field::Name, Text(name)) => {
                self.config.custom = name;
                return false;
            }
            (Field::Key, Text(key)) => {
                self.cancel_request();
                self.typed = key;
                return !std::mem::take(&mut self.models).is_empty();
            }
            (Field::Model, Text(model)) => {
                let levels = self.effort_levels();
                self.cancel_request();
                self.config.model = model;
                return levels != self.effort_levels();
            }
            (Field::ModelList, Choice(i)) => {
                if let Some(model) = i.checked_sub(1).and_then(|i| self.model_choices().get(i)) {
                    self.config.model = model.clone();
                    self.cancel_request();
                }
            }
            (Field::Effort, Choice(i)) => {
                self.cancel_request();
                let model = self.config.model.trim();
                if let Some(level) = i.checked_sub(1).and_then(|i| self.effort_levels().into_iter().nth(i)) {
                    self.config.efforts.insert(model.into(), level);
                } else {
                    self.config.efforts.remove(model);
                }
                return false;
            }
            _ => return false,
        }
        true
    }

    pub fn running(&self) -> bool { self.job.is_some() }

    pub fn start(&mut self, action: Action, store: &Store, settings: &Settings,
        wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Result<&'static str, String> {
        if self.running() { return Err("An AI check is already running.".into()); }
        let Some(io) = self.io else { return Err("AI settings are unavailable in this run.".into()); };
        let mut config = self.config.clone();
        config.base_url = config.base_url.trim().into();
        config.model = config.model.trim().into();
        let key = self.typed.trim().to_string();
        if action == Action::Test {
            if config.provider == Provider::Off { return Err("Choose a provider first.".into()); }
            if let Some(why) = wizard_logic::ai_address_error(&config) { return Err(why); }
            if config.provider.needs_key() { self.models.clear(); }
        }
        let store = store.clone();
        let settings = settings.clone();
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.job = Some(Job { rx, stop: stop.clone() });
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(|| {
                if stop.load(Relaxed) || (io.offline)() || snapshot(&store, &settings).offline() {
                    Err(sprawl_advisor::OFFLINE_MSG.into())
                } else if action == Action::Detect {
                    Ok(Answer::Detected((io.probe)()))
                } else if config.provider.needs_key() {
                    (io.list)(config.provider, &config.base_url, (!key.is_empty()).then_some(key.as_str())).map(Answer::Tested)
                } else {
                    (io.test_cli)(&config, stop).map(|()| Answer::Tested(Vec::new()))
                }
            }).unwrap_or_else(|_| Err("The check didn't finish. Try again.".into()));
            let _ = tx.send(result);
            if let Some(wake) = wake { wake(); }
        });
        Ok(if action == Action::Detect { "Looking for providers on this PC..." } else { "Testing the connection..." })
    }

    pub fn poll(&mut self) -> Option<(String, bool)> {
        let result = match self.job.as_ref()?.rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("The check didn't finish. Try again.".into()),
        };
        self.job = None;
        Some(match result {
            Ok(Answer::Detected(found)) => {
                let summary = found.summary();
                self.detected = Some(found);
                (summary, false)
            }
            Ok(Answer::Tested(list)) if list.is_empty() => ("Connection worked.".into(), false),
            Ok(Answer::Tested(list)) => {
                let note = format!("Connection worked. Found {}.", plural(list.len() as u64, "model"));
                self.models = list;
                (note, false)
            }
            Err(why) => (why, true),
        })
    }

    pub fn use_detected(&mut self) {
        let Some(found) = self.detected.as_ref().map(Detected::suggest).filter(|c| c.provider != Provider::Off) else { return; };
        self.config.provider = found.provider;
        self.config.custom.clear();
        self.named_from.clear();
        self.config.base_url = found.base_url;
        self.config.model = found.model;
        self.connection_changed();
    }

    pub fn forget_key(&mut self) {
        if self.has_key && !self.forgetting() {
            self.forget.extend(self.target());
            self.connection_changed();
        }
    }

    pub fn remove_provider(&mut self) {
        self.config.customs.retain(|c| !c.name.eq_ignore_ascii_case(&self.named_from));
        self.named_from.clear();
        self.config.custom.clear();
    }

    pub fn reset(&mut self) {
        self.select(Provider::Off);
        self.forget.clear();
        self.repairs.clear();
    }

    pub fn cancel(&mut self, original: &AiConfig) {
        self.config = original.clone();
        self.named_from = original.custom.clone();
        self.forget.clear();
        self.repairs.clear();
        self.connection_changed();
    }

    pub fn dirty(&self, original: &AiConfig, web_lookup: bool) -> bool {
        &self.config != original || web_lookup != original.web_lookup || !self.typed.trim().is_empty()
            || !self.forget.is_empty() || !self.repairs.is_empty()
    }

    pub fn prepare(&self, web_lookup: bool) -> Result<AiConfig, String> {
        let mut config = self.config.clone();
        config.web_lookup = web_lookup;
        config.base_url = config.base_url.trim().into();
        config.model = config.model.trim().into();
        config.custom = wizard_logic::ai_name(&config.custom);
        if let Some(why) = wizard_logic::ai_address_error(&config) { return Err(why); }
        if !config.keep_custom(&self.named_from) {
            return Err("Another saved provider already has that name.".into());
        }
        Ok(config)
    }

    pub fn save(&mut self, store: &Store, edit: &AiConfig) -> Result<(AiConfig, Vec<&'static str>), String> {
        let io = self.io.ok_or("AI settings are unavailable in this run.")?;
        let key = self.typed.trim();
        let (saved, failures) = (io.save)(store, edit, &self.disk, self.from_wizard, (!key.is_empty()).then_some(key), &self.forget, &self.repairs)
            .map_err(|e| format!("Couldn't save the AI settings. {e}"))?;
        let issues = failures.messages();
        let retry_key = if failures.put { std::mem::take(&mut self.typed) } else { String::new() };
        self.disk = saved.clone();
        self.from_wizard = false;
        self.key_saved_for = None;
        self.has_key = false;
        self.key_read_failed = false;
        self.cancel(&saved);
        self.typed = retry_key;
        self.forget = failures.forget;
        self.repairs = failures.repairs;
        Ok((saved, issues))
    }
}
