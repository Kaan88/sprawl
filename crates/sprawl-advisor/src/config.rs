//! Which AI the advisor talks to, where its key lives, and what is already on this machine.
//!
//! The choice (provider, model, base URL) is kept in `%APPDATA%\Sprawl\advisor\ai.toml`.
//! API keys never touch that file: they go to Windows Credential Manager under
//! `Sprawl/<provider>` (per user, protected by Windows).

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    /// Rules only, nothing leaves the machine.
    #[default]
    Off,
    /// Anthropic Messages API with the user's key.
    Anthropic,
    /// The user's own Claude Code (`claude -p`), with its login.
    ClaudeCode,
    /// Any OpenAI-compatible endpoint: OpenAI, OpenRouter, Ollama, LM Studio, vLLM.
    OpenAi,
    /// The user's own Codex CLI (`codex exec`), with its login.
    Codex,
}

impl Provider {
    pub const ALL: [Provider; 5] = [Provider::Off, Provider::Anthropic, Provider::ClaudeCode, Provider::Codex, Provider::OpenAi];

    pub fn label(self) -> &'static str {
        match self {
            Provider::Off => "Off: rules only, nothing is sent anywhere",
            Provider::Anthropic => "Claude (Anthropic API key)",
            Provider::ClaudeCode => "Claude Code (uses your claude login)",
            Provider::OpenAi => "OpenAI-compatible (OpenAI, OpenRouter, Ollama, LM Studio)",
            Provider::Codex => "Codex (uses your codex login)",
        }
    }

    pub fn needs_key(self) -> bool {
        matches!(self, Provider::Anthropic | Provider::OpenAi)
    }

    /// The Credential Manager name the app used before it was renamed from DiskTree.
    fn old_credential(self) -> &'static str {
        match self {
            Provider::Anthropic => "DiskTree/anthropic",
            _ => "DiskTree/openai-compatible",
        }
    }

    fn credential(self) -> &'static str {
        match self {
            Provider::Anthropic => "Sprawl/anthropic",
            _ => "Sprawl/openai-compatible",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Provider::Anthropic => "claude-opus-5-5",
            // the advisor's work is mostly reading lists; Haiku does it fast and costs the least
            Provider::ClaudeCode => "claude-haiku-5-5",
            // Codex picks its own default unless one is chosen
            Provider::OpenAi | Provider::Codex => "",
            Provider::Off => "",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AiConfig {
    pub provider: Provider,
    #[serde(default)]
    pub model: String,
    /// OpenAI-compatible only, e.g. `http://localhost:11434/v1`.
    #[serde(default)]
    pub base_url: String,
    /// "Let the AI search the web (asks each time)": off unless the user turns it on. Off, the
    /// chat isn't offered a web search at all.
    #[serde(default)]
    pub web_lookup: bool,
    /// The reasoning effort picked per model id. Sent only when that model offers the level
    /// (see [`crate::llm::effort`]); a model not listed gets Sprawl's or the provider's default.
    #[serde(default)]
    pub efforts: std::collections::BTreeMap<String, String>,
    /// The custom AI (OpenAI-compatible) in use, by its name in `customs`; empty: unnamed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub custom: String,
    /// Named OpenAI-compatible servers, offered in the Provider list. Each one's key is kept
    /// under its host ([`key_for_host`]), so it is only ever sent there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub customs: Vec<CustomAi>,
}

/// A named OpenAI-compatible server.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CustomAi {
    pub name: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
}

impl AiConfig {
    pub fn model_for_request(&self) -> &str {
        let model = self.model.trim();
        if model.is_empty() { self.provider.default_model() } else { model }
    }

    /// Keep the custom AI in use (`custom`, with this address and model) in `customs`: a new
    /// entry, or the one named `was` (renamed) or `custom` brought up to date. `false`, and
    /// nothing changed: a new one, or a renamed one, takes the name of another that is on the
    /// list (it would have replaced it without a word; Fable review 1.0.4-1.0.5 P3-4).
    pub fn keep_custom(&mut self, was: &str) -> bool {
        let name = self.custom.trim().to_string();
        if self.provider != Provider::OpenAi || name.is_empty() {
            return true;
        }
        if !was.eq_ignore_ascii_case(&name) && self.customs.iter().any(|c| c.name.eq_ignore_ascii_case(&name)) {
            return false;
        }
        if !was.is_empty() && !was.eq_ignore_ascii_case(&name) {
            self.customs.retain(|c| !c.name.eq_ignore_ascii_case(was));
        }
        let entry = CustomAi { name: name.clone(), base_url: self.base_url.clone(), model: self.model.clone() };
        match self.customs.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&name)) {
            Some(c) => *c = entry,
            None => self.customs.push(entry),
        }
        self.custom = name;
        true
    }

    /// Use the custom AI named `name`.
    pub fn use_custom(&mut self, name: &str) -> bool {
        let mut found = self.customs.iter().filter(|c| c.name.eq_ignore_ascii_case(name));
        let (Some(c), None) = (found.next().cloned(), found.next()) else { return false };
        self.provider = Provider::OpenAi;
        self.base_url = c.base_url;
        self.model = c.model;
        self.custom = c.name;
        true
    }
}

fn config_root() -> std::io::Result<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from).ok_or_else(|| std::io::Error::other("APPDATA is not set"))
}

impl AiConfig {
    pub fn load() -> AiConfig {
        Self::load_checked().unwrap_or_default()
    }

    /// Missing is a new config; an existing invalid or unreadable file is never a baseline.
    pub fn load_checked() -> std::io::Result<Self> {
        Ok(Self::load_existing()?.unwrap_or_default())
    }

    /// Distinguishes a missing file from a saved choice of Off.
    pub fn load_existing() -> std::io::Result<Option<Self>> {
        if crate::read_only() { return Ok(None); }
        Self::read_existing(&config_root()?)
    }

    fn read_existing(root: &std::path::Path) -> std::io::Result<Option<Self>> {
        let Some(bytes) = sprawl_core::local::read_checked(root, &["Sprawl", "advisor"], "ai.toml", 1 << 20)? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&bytes).map_err(std::io::Error::other)?;
        toml::from_str(text.trim_start_matches('\u{feff}')).map(Some).map_err(std::io::Error::other)
    }

    #[cfg(test)]
    fn read_at(root: &std::path::Path) -> std::io::Result<Self> {
        Ok(Self::read_existing(root)?.unwrap_or_default())
    }

    /// Credentials are side effects of a successful checked save, never of a failed read
    /// or replace. The callback runs while the same config lock is still held.
    pub fn save_edited<T>(&self, base: &Self, putting_key: bool, credentials: impl FnOnce(&Self) -> T) -> std::io::Result<(bool, T)> {
        crate::require_write()?;
        self.save_edited_at(&config_root()?, base, putting_key, credentials)
    }

    /// Save an editor whose opening baseline may have come from the setup wizard.
    pub fn save_provider_edit<T>(&self, base: &Self, from_wizard: bool, putting_key: bool, credentials: impl FnOnce(&Self) -> T) -> std::io::Result<(bool, T)> {
        crate::require_write()?;
        self.save_provider_at(&config_root()?, base, from_wizard, putting_key, credentials)
    }

    fn save_edited_at<T>(&self, root: &std::path::Path, base: &Self, putting_key: bool, credentials: impl FnOnce(&Self) -> T) -> std::io::Result<(bool, T)> {
        self.save_provider_at(root, base, false, putting_key, credentials)
    }

    fn save_provider_at<T>(&self, root: &std::path::Path, base: &Self, from_wizard: bool, putting_key: bool, credentials: impl FnOnce(&Self) -> T) -> std::io::Result<(bool, T)> {
        use std::io::Write;
        let dir = crate::store::ensure_dir(&root.join("Sprawl").join("advisor"))?;
        let _lock = crate::store::lock(&dir.path)?;
        let disk = Self::read_existing(root)?;
        let merged = self.merge_provider_edit(base, disk.as_ref(), from_wizard, putting_key)?;
        let text = toml::to_string(&merged).map_err(std::io::Error::other)?;
        crate::store::write_atomic(&dir.path, "ai.toml", true, |f| f.write_all(text.as_bytes()))?;
        Ok((disk.as_ref() != Some(&merged), credentials(&merged)))
    }

    fn merge_provider_edit(&self, base: &Self, disk: Option<&Self>, from_wizard: bool, putting_key: bool) -> std::io::Result<Self> {
        let empty = Self::default();
        let disk = disk.unwrap_or(if from_wizard { base } else { &empty });
        let merged = self.merge_edit(base, disk)?;
        if putting_key && (merged.provider != self.provider || merged.base_url != self.base_url) {
            return Err(std::io::Error::other("the selected provider or server changed in another window; reopen AI settings before storing a key"));
        }
        Ok(merged)
    }

    #[cfg(feature = "test-support")]
    pub fn save_provider_fixture<T>(&self, root: &std::path::Path, base: &Self, from_wizard: bool, putting_key: bool, credentials: impl FnOnce(&Self) -> T) -> std::io::Result<(bool, T)> {
        self.save_provider_at(root, base, from_wizard, putting_key, credentials)
    }

    fn merge_edit(&self, base: &Self, disk: &Self) -> std::io::Result<Self> {
        use std::collections::{BTreeMap, BTreeSet};
        fn merge<T: PartialEq>(mine: T, base: T, disk: T) -> std::io::Result<T> {
            if mine == base { return Ok(disk); }
            if disk == base || disk == mine { return Ok(mine); }
            Err(std::io::Error::other("another window edited the same AI setting; reopen AI settings and try again"))
        }
        fn entries<T: Clone + PartialEq>(mine: &BTreeMap<String, T>, base: &BTreeMap<String, T>, disk: &BTreeMap<String, T>) -> std::io::Result<BTreeMap<String, T>> {
            let keys: BTreeSet<_> = mine.keys().chain(base.keys()).chain(disk.keys()).collect();
            keys.into_iter().filter_map(|k| match merge(mine.get(k), base.get(k), disk.get(k)) {
                Ok(v) => v.map(|v| Ok((k.clone(), v.clone()))),
                Err(e) => Some(Err(e)),
            }).collect()
        }
        fn custom_map(c: &AiConfig) -> std::io::Result<BTreeMap<String, CustomAi>> {
            let mut entries = BTreeMap::new();
            for entry in &c.customs {
                if entries.insert(entry.name.to_ascii_lowercase(), entry.clone()).is_some() {
                    return Err(std::io::Error::other("saved providers have the same name (ignoring ASCII case); no changes were written"));
                }
            }
            Ok(entries)
        }
        // Merge the active connection as a unit: a model/name intended for one host must
        // not be silently attached to a concurrently selected host.
        let conn = |c: &Self| (c.provider, c.base_url.clone(), c.model.clone(), c.custom.clone());
        let (provider, base_url, model, custom) = merge(conn(self), conn(base), conn(disk))?;
        Ok(Self {
            provider, base_url, model, custom,
            web_lookup: merge(self.web_lookup, base.web_lookup, disk.web_lookup)?,
            efforts: entries(&self.efforts, &base.efforts, &disk.efforts)?,
            customs: entries(&custom_map(self)?, &custom_map(base)?, &custom_map(disk)?)?.into_values().collect(),
        })
    }
}

#[cfg(test)]
mod edit_tests {
    use super::*;

    #[test]
    fn stale_ai_edit_keeps_added_provider_and_never_touches_keys_on_save_failure() {
        let temp = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-ai-config").unwrap();
        let root = temp.path();
        let base = AiConfig::read_at(root).unwrap();
        assert_eq!(base, AiConfig::default());
        let provider = CustomAi { name: "Local".into(), base_url: "http://localhost:1234/v1".into(), model: "fixture".into() };
        let other = AiConfig { customs: vec![provider.clone()], ..base.clone() };
        other.save_edited_at(root, &base, false, |_| ()).unwrap();
        let mut mine = base.clone();
        mine.efforts.insert("fixture".into(), "high".into());
        let (changed, ()) = mine.save_edited_at(root, &base, false, |saved| {
            assert_eq!(saved.customs, [provider.clone()]);
            assert_eq!(saved.efforts, mine.efforts);
            assert_eq!(AiConfig::read_at(root).unwrap(), *saved, "publish before touching keys");
        }).unwrap();
        assert!(changed);
        let path = root.join(r"Sprawl\advisor\ai.toml");
        std::fs::write(&path, "[broken").unwrap();
        assert!(AiConfig::read_at(root).is_err());
        assert!(mine.save_edited_at(root, &base, false, |_| panic!("credential callback ran on failure")).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "[broken");
    }

    #[test]
    fn a_typed_key_cannot_follow_a_concurrent_provider_change() {
        let temp = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-ai-config-key").unwrap();
        let root = temp.path();
        let initial = AiConfig::default();
        let old = AiConfig { provider: Provider::OpenAi, base_url: "http://localhost:1234/v1".into(), ..initial.clone() };
        old.save_edited_at(root, &initial, false, |_| ()).unwrap();
        let new = AiConfig { base_url: "http://localhost:9999/v1".into(), ..old.clone() };
        new.save_edited_at(root, &old, false, |_| ()).unwrap();
        assert!(old.save_edited_at(root, &old, true, |_| panic!("typed key followed a different host")).is_err());
        assert_eq!(AiConfig::read_at(root).unwrap(), new);
    }

    #[test]
    fn provider_merge_uses_editor_ascii_equivalence_and_refuses_collisions() {
        let provider = |name: &str, port| CustomAi { name: name.into(), base_url: format!("http://localhost:{port}/v1"), model: String::new() };
        let empty = AiConfig::default();
        let baseline = AiConfig { customs: vec![provider("Élan", 3000), provider("élan", 3001)], ..empty.clone() };
        let mut mine = baseline.clone();
        mine.web_lookup = true;
        assert_eq!(mine.merge_edit(&baseline, &baseline).unwrap().customs, baseline.customs, "Unicode case is not editor equivalence");
        let mut invalid = baseline.clone();
        invalid.customs.push(provider("ÉLAN", 3002));
        assert!(!invalid.use_custom("Élan"));
        assert!(mine.merge_edit(&baseline, &invalid).unwrap_err().to_string().contains("same name"));
        let add = |name, port| AiConfig { customs: vec![provider(name, port)], ..empty.clone() };
        assert!(add("Local", 3000).merge_edit(&empty, &add("LOCAL", 3001)).is_err(), "concurrent equivalent names conflict");
    }

    #[test]
    fn writing_a_key_cancels_forget_only_for_the_same_credential_target() {
        let config = AiConfig { provider: Provider::OpenAi, base_url: "https://EXAMPLE.invalid:443/new/path/".into(), ..AiConfig::default() };
        let old = CredentialTarget::for_provider(Provider::OpenAi, "https://example.invalid/v1").unwrap();
        let other = CredentialTarget::for_provider(Provider::OpenAi, "https://example.invalid:8443/v1").unwrap();
        let store = TestCredentials::default();
        store.write_blocked.replace(Some(old.name.clone()));
        let failed = key_changes(&config, Some("fixture"), std::slice::from_ref(&old), &[], &store);
        assert_eq!(failed.messages(), ["couldn't store the API key"]);
        assert!(store.deleted.borrow().is_empty());
        store.write_blocked.replace(None);
        assert!(key_changes(&config, Some("fixture"), std::slice::from_ref(&other), &[], &store).messages().is_empty());
        assert_eq!(&*store.deleted.borrow(), &[other.name]);
        assert_eq!(CredentialTarget::for_provider(Provider::OpenAi, ""), CredentialTarget::for_provider(Provider::OpenAi, "https://api.openai.com:443/v1"));
        assert_eq!(CredentialTarget::for_provider(Provider::Anthropic, ""), CredentialTarget::for_provider(Provider::Anthropic, "https://api.anthropic.com"));
    }
}

// ------------------------------------------------------------------ Credential Manager

#[cfg(windows)]
mod cred {
    use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, FILETIME};
    use windows_sys::Win32::Security::Credentials::{CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub fn write(target: &str, secret: &str) -> bool {
        let mut t = wide(target);
        let mut user = wide("Sprawl");
        let blob = secret.as_bytes();
        let c = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: t.as_mut_ptr(),
            Comment: std::ptr::null_mut(),
            LastWritten: FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 },
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_ptr() as *mut u8,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: std::ptr::null_mut(),
            TargetAlias: std::ptr::null_mut(),
            UserName: user.as_mut_ptr(),
        };
        unsafe { CredWriteW(&c, 0) != 0 }
    }

    fn missing(error: &std::io::Error) -> bool {
        error.raw_os_error() == Some(ERROR_NOT_FOUND as i32)
    }

    pub fn read_checked(target: &str) -> std::io::Result<Option<String>> {
        let t = wide(target);
        let mut p: *mut CREDENTIALW = std::ptr::null_mut();
        unsafe {
            if CredReadW(t.as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) == 0 {
                let error = std::io::Error::last_os_error();
                return if missing(&error) { Ok(None) } else { Err(error) };
            }
            if p.is_null() {
                return Err(std::io::Error::other("Credential Manager returned no record"));
            }
            let c = &*p;
            let out = if c.CredentialBlobSize == 0 {
                Ok(None)
            } else if c.CredentialBlob.is_null() {
                Err(std::io::Error::other("Credential Manager returned no data"))
            } else {
                String::from_utf8(std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec())
                    .map(Some).map_err(|_| std::io::Error::other("Credential Manager returned invalid data"))
            };
            CredFree(p as *const _);
            out
        }
    }

    pub fn delete(target: &str) -> bool {
        let t = wide(target);
        (unsafe { CredDeleteW(t.as_ptr(), CRED_TYPE_GENERIC, 0) != 0 })
            || missing(&std::io::Error::last_os_error())
    }
}

/// The actual Credential Manager entry affected by putting or forgetting a key. Endpoint
/// spellings (paths, host case, default ports) may refer to the same entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialTarget { provider: Provider, name: String, host: Option<String> }

impl CredentialTarget {
    pub fn for_provider(provider: Provider, address: &str) -> Option<Self> {
        match provider {
            Provider::OpenAi => {
                let host = crate::llm::agent::host_of(address)?;
                Some(Self { provider, name: host_credential(&host), host: Some(host) })
            }
            Provider::Anthropic => Some(Self { provider, name: provider.credential().into(), host: None }),
            _ => None,
        }
    }
}

/// An unfinished operation after the key itself was successfully stored or removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyRepair {
    AnthropicHost(String),
    OpenAiLegacy(CredentialTarget),
    RemoveHostMarker { provider: Provider, bound: Option<String> },
}

#[derive(Default)]
pub struct KeyFailures {
    pub put: bool,
    pub forget: Vec<CredentialTarget>,
    pub repairs: Vec<KeyRepair>,
}

impl KeyFailures {
    pub fn messages(&self) -> Vec<&'static str> {
        let mut issues = Vec::new();
        if self.put { issues.push("couldn't store the API key"); }
        if !self.forget.is_empty() { issues.push("couldn't remove a saved API key"); }
        if !self.repairs.is_empty() { issues.push("couldn't finish updating the API key's credential records"); }
        issues
    }
}

pub fn apply_key_changes(config: &AiConfig, typed: Option<&str>, forget: &[CredentialTarget], repairs: &[KeyRepair]) -> KeyFailures {
    key_changes(config, typed, forget, repairs, &SystemCredentials)
}

/// WinUI presents these errors as a single note.
pub fn save_key_changes(config: &AiConfig, typed: Option<&str>, forget: Option<&CredentialTarget>) -> Vec<&'static str> {
    apply_key_changes(config, typed, forget.map_or(&[], std::slice::from_ref), &[]).messages()
}

trait Credentials {
    fn read(&self, name: &str) -> std::io::Result<Option<String>>;
    fn write(&self, name: &str, value: &str) -> bool;
    /// Success includes a record already absent. A denied delete is an error.
    fn delete(&self, name: &str) -> bool;
}

struct SystemCredentials;

impl Credentials for SystemCredentials {
    fn read(&self, name: &str) -> std::io::Result<Option<String>> { cred::read_checked(name) }
    fn write(&self, name: &str, value: &str) -> bool { !crate::read_only() && cred::write(name, value) }
    fn delete(&self, name: &str) -> bool { !crate::read_only() && cred::delete(name) }
}

fn key_changes(config: &AiConfig, typed: Option<&str>, forget: &[CredentialTarget], repairs: &[KeyRepair], store: &impl Credentials) -> KeyFailures {
    let typed = typed.map(str::trim).filter(|s| !s.is_empty());
    let put = typed.and_then(|_| CredentialTarget::for_provider(config.provider, &config.base_url));
    let repair = match (&put, typed) {
        (Some(target), Some(key)) if store.write(&target.name, key) => Some(match &target.host {
            Some(_) => KeyRepair::OpenAiLegacy(target.clone()),
            None => KeyRepair::AnthropicHost(crate::llm::agent::host_of(&config.base_url).unwrap_or_default()),
        }),
        _ => None,
    };
    // A typed replacement also supersedes Forget for the same target if putting it fails.
    let forget: Vec<_> = forget.iter().filter(|target| put.as_ref() != Some(*target)).collect();
    let mut failures = KeyFailures { put: typed.is_some() && repair.is_none(), ..KeyFailures::default() };
    for pending in repairs.iter().filter(|old| !repair.as_ref().is_some_and(|new| same_repair(old, new))).chain(repair.iter()) {
        failures.repairs.extend(repair_key(store, pending));
    }
    for target in forget {
        match forget_key(store, target) {
            Err(()) => failures.forget.push(target.clone()),
            Ok(marker) => {
                failures.repairs.retain(|repair| match repair {
                    KeyRepair::AnthropicHost(_) => target.provider != Provider::Anthropic,
                    KeyRepair::OpenAiLegacy(old) => old != target,
                    KeyRepair::RemoveHostMarker { .. } => true,
                });
                if let Some(marker) = marker.filter(|op| !failures.repairs.contains(op)) {
                    failures.repairs.push(marker);
                }
            }
        }
    }
    failures
}

fn same_repair(a: &KeyRepair, b: &KeyRepair) -> bool {
    match (a, b) {
        (KeyRepair::AnthropicHost(_), KeyRepair::AnthropicHost(_)) => true,
        _ => a == b,
    }
}

fn remove_single_keys(store: &impl Credentials, p: Provider) -> bool {
    // A key under the old app name would otherwise become active again.
    store.delete(p.old_credential()) && store.delete(p.credential())
}

fn remove_bound_legacy_keys(store: &impl Credentials, target: &CredentialTarget) -> Result<Option<KeyRepair>, ()> {
    let p = target.provider;
    let bound = store.read(&format!("{}/host", p.credential())).map_err(|_| ())?;
    let bound_here = target.host.as_ref().zip(bound.as_ref()).is_some_and(|(host, bound)| bound.eq_ignore_ascii_case(host));
    if !bound_here { return Ok(None); }
    if !remove_single_keys(store, p) { return Err(()); }
    Ok(Some(KeyRepair::RemoveHostMarker { provider: p, bound }))
}

fn forget_key(store: &impl Credentials, target: &CredentialTarget) -> Result<Option<KeyRepair>, ()> {
    if let Some(host) = &target.host {
        // Record an explicit Forget before deleting the key. A retained migration source
        // must never recreate a credential for this address on a subsequent start.
        if bare_host(host) != *host && !store.write(&forgotten_port(host), "1") {
            return Err(());
        }
        if !store.delete(&target.name) { return Err(()); }
        // Once the server entry is gone, any retry is limited to its legacy binding.
        return Ok(repair_key(store, &KeyRepair::OpenAiLegacy(target.clone())));
    }
    if !remove_single_keys(store, target.provider) { return Err(()); }
    Ok(repair_key(store, &KeyRepair::RemoveHostMarker { provider: target.provider, bound: None }))
}

fn repair_key(store: &impl Credentials, repair: &KeyRepair) -> Option<KeyRepair> {
    match repair {
        KeyRepair::AnthropicHost(host) => {
            (!store.write(&format!("{}/host", Provider::Anthropic.credential()), host)).then(|| repair.clone())
        }
        KeyRepair::OpenAiLegacy(target) => match remove_bound_legacy_keys(store, target) {
            Ok(marker) => marker.and_then(|marker| repair_key(store, &marker)),
            Err(()) => Some(repair.clone()),
        },
        KeyRepair::RemoveHostMarker { provider, bound } => {
            (!remove_unused_marker(store, *provider, bound.as_deref())).then(|| repair.clone())
        }
    }
}

fn remove_unused_marker(store: &impl Credentials, provider: Provider, expected: Option<&str>) -> bool {
    // Retrying metadata cleanup must leave newly saved keys and their binding alone.
    for name in [provider.credential(), provider.old_credential()] {
        match store.read(name) {
            Ok(Some(_)) => return true,
            Ok(None) => {}
            Err(_) => return false,
        }
    }
    let marker = format!("{}/host", provider.credential());
    match store.read(&marker) {
        Ok(None) => true,
        Ok(Some(value)) if expected.is_some_and(|host| !value.eq_ignore_ascii_case(host)) => true,
        Ok(Some(_)) => store.delete(&marker),
        Err(_) => false,
    }
}

/// Where an OpenAI-compatible server's key is kept: its host is in the name.
fn host_credential(host: &str) -> String {
    format!("Sprawl/openai-compatible@{}", host.to_lowercase())
}

/// A migration decision, with no secret bytes, stored separately from the provider's key.
fn forgotten_port(host: &str) -> String {
    format!("Sprawl/migration/forgotten-openai@{}", host.to_lowercase())
}

fn port_forgotten(store: &impl Credentials, host: &str) -> std::io::Result<bool> {
    Ok(bare_host(host) != host && store.read(&forgotten_port(host))?.is_some())
}

/// The key saved for the OpenAI-compatible server at `host`.
pub fn key_for_host(host: &str) -> Option<String> {
    read_key_for_host(host).ok().flatten()
}

/// A key saved before hosts were recorded (before 0.3.0) followed whatever address `ai.toml`
/// named at the time: with several custom AIs that changes all the time. Its host is written
/// once, now, from the address saved then, so it stays with that server (Fable AI review P3-4,
/// 1.0.4-1.0.5 P3-3). Run at start, before the user can switch.
///
/// Keys were kept under the host alone before 1.0.6; now under the server (host and a port
/// that isn't the scheme's own). A key under the bare host is moved to each saved address on
/// that host with its own port. Retire the source only after it was copied and all eligible
/// destinations are covered. An address that already owns a key does not prove migration.
pub fn record_key_host() {
    if crate::read_only() { return; }
    let p = Provider::OpenAi;
    let Ok(root) = config_root() else { return; };
    if !matches!(AiConfig::read_existing(&root), Ok(Some(_))) { return; }
    // Share the editor's lock so a startup migration cannot undo a simultaneous Forget.
    let Ok(dir) = crate::store::ensure_dir(&root.join("Sprawl").join("advisor")) else { return; };
    let Ok(_lock) = crate::store::lock(&dir.path) else { return; };
    let Ok(Some(cfg)) = AiConfig::read_existing(&root) else { return; };
    let servers: Vec<String> = std::iter::once(cfg.base_url.as_str()).chain(cfg.customs.iter().map(|c| c.base_url.as_str())).filter_map(crate::llm::agent::host_of).collect();
    migrate_ports(&servers, &SystemCredentials);
    let Some(now) = crate::llm::agent::host_of(&cfg.base_url) else { return; };
    if !matches!(port_forgotten(&SystemCredentials, &now), Ok(false)) { return; }
    let marker = format!("{}/host", p.credential());
    match read_key_host(p) {
        Ok(Some(host)) if host != now && bare_host(&now) == host => { cred::write(&marker, &now); }
        Ok(None) if read_key(p).ok().flatten().is_some() => { cred::write(&marker, &now); }
        _ => {}
    }
}

fn migrate_ports(servers: &[String], store: &impl Credentials) {
    let bare_hosts: std::collections::BTreeSet<_> = servers.iter().map(|s| bare_host(s)).collect();
    for bare in bare_hosts {
        // An address using the bare host owns that credential.
        if servers.contains(&bare) { continue; }
        let source = host_credential(&bare);
        let Ok(Some(key)) = store.read(&source) else { continue; };
        if key.trim().is_empty() { continue; }
        let mut complete = true;
        let mut copied = false;
        for server in servers.iter().filter(|s| bare_host(s) == bare) {
            match port_forgotten(store, server) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(_) => {
                    complete = false;
                    continue;
                }
            }
            let destination = host_credential(server);
            complete &= match store.read(&destination) {
                Ok(Some(saved)) if !saved.trim().is_empty() => true,
                Ok(_) => {
                    let saved = store.write(&destination, &key);
                    copied |= saved;
                    saved
                }
                Err(_) => false,
            };
        }
        if complete && copied && store.read(&source).is_ok_and(|saved| saved.as_deref() == Some(&key)) {
            store.delete(&source);
        }
    }
}

/// A server (`host`, `host:port` or `[v6]:port`) without its port.
fn bare_host(server: &str) -> String {
    if let Some(rest) = server.strip_prefix('[') {
        return rest.split_once(']').map_or(server, |(h, _)| h).to_string();
    }
    match server.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') && p.bytes().all(|b| b.is_ascii_digit()) => h.to_string(),
        _ => server.to_string(),
    }
}

/// The host a provider's key was saved for, when that was recorded.
pub fn key_host(p: Provider) -> Option<String> {
    read_key_host(p).ok().flatten()
}

pub fn key(p: Provider) -> Option<String> {
    read_key(p).ok().flatten()
}

pub(crate) fn read_key_host(p: Provider) -> std::io::Result<Option<String>> {
    if crate::read_only() { return Ok(None); }
    Ok(cred::read_checked(&format!("{}/host", p.credential()))?.filter(|h| !h.is_empty()))
}

pub(crate) fn read_key_for_host(host: &str) -> std::io::Result<Option<String>> {
    if crate::read_only() { return Ok(None); }
    Ok(cred::read_checked(&host_credential(host))?.filter(|k| !k.trim().is_empty()))
}

pub(crate) fn read_key(p: Provider) -> std::io::Result<Option<String>> {
    if crate::read_only() { return Ok(None); }
    if let Some(k) = cred::read_checked(p.credential())? {
        return Ok(Some(k));
    }
    // a key saved under the app's old name moves over to the new one
    let k = cred::read_checked(p.old_credential())?;
    if let Some(key) = &k {
        if cred::write(p.credential(), key) {
            cred::delete(p.old_credential());
        }
    }
    Ok(k)
}

/// The app was called DiskTree before 0.1.0: move its settings, advisor config and scan history
/// to the new folders, unless the new ones already exist.
pub fn migrate_old_folders() {
    let bases: Vec<PathBuf> = ["APPDATA", "LOCALAPPDATA"].iter().filter_map(|var| std::env::var_os(var).map(PathBuf::from)).collect();
    migrate_old_folders_in(&bases);
}

/// [`migrate_old_folders`] in these profile folders (Roaming, then Local): each one's
/// `DiskTree` is renamed to `Sprawl` when it is a plain folder and nothing is at `Sprawl` yet.
/// Nothing is merged, copied or overwritten; a run that may not write moves nothing.
pub fn migrate_old_folders_in(bases: &[PathBuf]) {
    if crate::read_only() { return; }
    for base in bases {
        let (old, new) = (base.join("DiskTree"), base.join("Sprawl"));
        // the old folder as itself: a link standing at its name is left where it is
        let plain = std::fs::symlink_metadata(&old).is_ok_and(|m| m.file_type().is_dir());
        if plain && std::fs::symlink_metadata(&new).is_err() {
            let _ = std::fs::rename(&old, &new);
        }
    }
}

pub fn has_key(p: Provider) -> bool {
    key(p).is_some_and(|k| !k.is_empty())
}

/// Whether a key is saved that provider `p` would use, for an OpenAI-compatible server the one
/// at `base_url`: the answer the Settings page's key hint gives (the WinUI front end's
/// `wizard_key_hint`: `saved_key_for` for that server, else `has_key`). It only reads the
/// Credential Manager: unlike [`key`] and [`has_key`], a key kept under the app's old name is
/// not moved to the new one, and nothing is ever written or deleted.
pub fn key_presence(p: Provider, base_url: &str) -> std::io::Result<bool> {
    if crate::read_only() {
        return Ok(false);
    }
    key_presence_in(p, base_url, cred::read_checked)
}

/// [`key_presence`] over a reader of the Credential Manager's entries by name: given no way to
/// write, it cannot. A provider that uses no key reads nothing at all.
fn key_presence_in(p: Provider, base_url: &str, read: impl Fn(&str) -> std::io::Result<Option<String>>) -> std::io::Result<bool> {
    if !p.needs_key() { return Ok(false); }
    if p == Provider::OpenAi {
        let Some(host) = crate::llm::agent::host_of(base_url) else { return Ok(false); };
        if read(&host_credential(&host))?.is_some_and(|k| !k.trim().is_empty()) {
            return Ok(true);
        }
        if !read(&format!("{}/host", p.credential()))?.is_some_and(|bound| bound.eq_ignore_ascii_case(&host)) {
            return Ok(false);
        }
    }
    Ok(match read(p.credential())? {
        Some(k) => !k.trim().is_empty(),
        None => read(p.old_credential())?.is_some_and(|k| !k.trim().is_empty()),
    })
}

// ------------------------------------------------------------------ detection

/// What the setup wizard can offer without the user typing anything.
#[derive(Clone, Debug, Default)]
pub struct Detected {
    /// `claude` on PATH.
    pub claude_code: Option<PathBuf>,
    /// `codex` on PATH, or the one the Codex app keeps for itself.
    pub codex: Option<PathBuf>,
    pub ollama: bool,
    pub lm_studio: bool,
    pub anthropic_env: bool,
    pub openai_env: bool,
}

fn listening(port: u16) -> bool {
    if crate::offline() { return false; }
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok()
}

fn on_path(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    // only absolute folders: an empty or relative entry would mean the current folder
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&path).filter(|d| d.is_absolute()).collect();
    // the native installer puts claude here even when PATH wasn't refreshed yet
    if let Some(h) = std::env::var_os("USERPROFILE") {
        dirs.push(PathBuf::from(h).join(".local").join("bin"));
    }
    dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

/// The newest `codex.exe` the Codex desktop app keeps under `%USERPROFILE%\.codex\packages`
/// (it isn't put on PATH): `app-server-daemon\releases\<version>\bin\codex.exe`.
fn codex_app_cli() -> Option<PathBuf> {
    let releases = PathBuf::from(std::env::var_os("USERPROFILE")?).join(".codex").join("packages").join("app-server-daemon").join("releases");
    let mut found: Vec<(Vec<u64>, PathBuf)> = std::fs::read_dir(&releases)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let exe = e.path().join("bin").join("codex.exe");
            let version: Vec<u64> = name.split(['-', '+']).next()?.split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
            exe.is_file().then_some((version, exe))
        })
        .collect();
    found.sort();
    found.pop().map(|(_, p)| p)
}

impl Detected {
    /// Where the selected command-line provider is installed. No model server is contacted.
    pub fn cli(provider: Provider) -> Option<PathBuf> {
        match provider {
            Provider::ClaudeCode => on_path(&["claude.exe", "claude.cmd"]),
            Provider::Codex => on_path(&["codex.exe", "codex.cmd"]).or_else(codex_app_cli),
            _ => None,
        }
    }

    pub fn probe() -> Detected {
        Detected {
            claude_code: Self::cli(Provider::ClaudeCode),
            codex: Self::cli(Provider::Codex),
            ollama: listening(11434),
            lm_studio: listening(1234),
            anthropic_env: std::env::var_os("ANTHROPIC_API_KEY").is_some(),
            openai_env: std::env::var_os("OPENAI_API_KEY").is_some(),
        }
    }

    /// The best choice for someone who hasn't picked: Claude Code if it is installed (no key
    /// needed), then an API key, then a local model server, then off. Never Codex: it keeps
    /// tools Sprawl can't remove, so only the user picks it (see `llm::codex::RISK`).
    pub fn suggest(&self) -> AiConfig {
        if self.claude_code.is_some() {
            AiConfig { provider: Provider::ClaudeCode, model: Provider::ClaudeCode.default_model().into(), ..AiConfig::default() }
        } else if self.anthropic_env {
            AiConfig { provider: Provider::Anthropic, model: Provider::Anthropic.default_model().into(), ..AiConfig::default() }
        } else if self.ollama {
            AiConfig { provider: Provider::OpenAi, base_url: "http://localhost:11434/v1".into(), ..AiConfig::default() }
        } else if self.lm_studio {
            AiConfig { provider: Provider::OpenAi, base_url: "http://localhost:1234/v1".into(), ..AiConfig::default() }
        } else {
            AiConfig::default()
        }
    }

    /// One line for the wizard: what was found.
    pub fn summary(&self) -> String {
        let mut found = Vec::new();
        if self.claude_code.is_some() {
            found.push("Claude Code");
        }
        if self.codex.is_some() {
            found.push("Codex");
        }
        if self.anthropic_env {
            found.push("ANTHROPIC_API_KEY");
        }
        if self.ollama {
            found.push("Ollama (port 11434)");
        }
        if self.lm_studio {
            found.push("LM Studio (port 1234)");
        }
        if self.openai_env {
            found.push("OPENAI_API_KEY");
        }
        if found.is_empty() {
            "Nothing found on this PC yet. You can add a key or install Claude Code or Codex later.".into()
        } else {
            format!("Found on this PC: {}", found.join(", "))
        }
    }
}

#[cfg(test)]
#[derive(Default)]
struct TestCredentials {
    data: std::cell::RefCell<std::collections::HashMap<String, String>>,
    read_blocked: std::cell::RefCell<Option<String>>,
    write_blocked: std::cell::RefCell<Option<String>>,
    delete_blocked: std::cell::RefCell<Option<String>>,
    written: std::cell::RefCell<Vec<String>>,
    deleted: std::cell::RefCell<Vec<String>>,
}

#[cfg(test)]
impl Credentials for TestCredentials {
    fn read(&self, name: &str) -> std::io::Result<Option<String>> {
        if self.read_blocked.borrow().as_deref() == Some(name) {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        Ok(self.data.borrow().get(name).cloned())
    }

    fn write(&self, name: &str, value: &str) -> bool {
        if self.write_blocked.borrow().as_deref() == Some(name) { return false; }
        self.written.borrow_mut().push(name.into());
        self.data.borrow_mut().insert(name.into(), value.into());
        true
    }

    fn delete(&self, name: &str) -> bool {
        if self.delete_blocked.borrow().as_deref() == Some(name) { return false; }
        self.deleted.borrow_mut().push(name.into());
        self.data.borrow_mut().remove(name);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trips_as_toml() {
        let c = AiConfig { provider: Provider::OpenAi, model: "llama3".into(), base_url: "http://localhost:11434/v1".into(), ..AiConfig::default() };
        assert!(!AiConfig::default().web_lookup, "the web search is off until the user turns it on");
        let t = toml::to_string(&c).unwrap();
        assert!(t.contains("provider = \"open-ai\""));
        assert_eq!(toml::from_str::<AiConfig>(&t).unwrap(), c);
        assert_eq!(toml::from_str::<AiConfig>("provider = \"off\"").unwrap(), AiConfig::default());
        assert_eq!(toml::from_str::<AiConfig>("provider = \"codex\"").unwrap().provider, Provider::Codex);
    }

    #[test]
    fn credentials_keep_the_winui_names_and_forget_the_bound_key_and_its_fallback() {
        let store = TestCredentials::default();
        store.write("Sprawl/openai-compatible", "old-single");
        store.write("Sprawl/openai-compatible/host", "localhost:11434");
        store.write("Sprawl/openai-compatible@localhost:1234", "another-provider");
        store.write("DiskTree/anthropic", "legacy-anthropic");
        let read = |name: &str| store.read(name);
        let change = |p, url: &str, key: &str| {
            let config = AiConfig { provider: p, base_url: url.into(), ..AiConfig::default() };
            let target = CredentialTarget::for_provider(p, url).unwrap();
            let failed = if key.is_empty() {
                key_changes(&config, None, &[target], &[], &store)
            } else {
                key_changes(&config, Some(key), &[], &[], &store)
            };
            assert!(failed.messages().is_empty());
        };

        let url = "http://LOCALHOST:11434/v1";
        change(Provider::OpenAi, url, "replacement");
        assert_eq!(read("Sprawl/openai-compatible@localhost:11434").unwrap().as_deref(), Some("replacement"));
        assert!(read("Sprawl/openai-compatible").unwrap().is_none());
        change(Provider::OpenAi, url, "");
        assert!(!key_presence_in(Provider::OpenAi, url, read).unwrap());
        assert!(key_presence_in(Provider::OpenAi, "http://localhost:1234/v1", read).unwrap());
        change(Provider::Anthropic, "", "new-anthropic");
        assert_eq!(read("Sprawl/anthropic").unwrap().as_deref(), Some("new-anthropic"));
        change(Provider::Anthropic, "", "");
        assert!(!key_presence_in(Provider::Anthropic, "", read).unwrap());
    }

    #[test]
    fn denied_reads_and_deletes_are_errors_and_a_marker_retry_does_not_rewrite_the_key() {
        let store = TestCredentials::default();
        let cfg = AiConfig { provider: Provider::Anthropic, ..AiConfig::default() };
        let marker = "Sprawl/anthropic/host";
        store.write_blocked.replace(Some(marker.into()));
        let incomplete = key_changes(&cfg, Some("test-key"), &[], &[], &store);
        assert!(!incomplete.put);
        assert_eq!(incomplete.repairs.len(), 1);
        assert_eq!(&*store.written.borrow(), &["Sprawl/anthropic"]);
        store.write_blocked.replace(None);
        assert!(key_changes(&cfg, None, &[], &incomplete.repairs, &store).messages().is_empty());
        assert_eq!(&*store.written.borrow(), &["Sprawl/anthropic", marker]);

        store.read_blocked.replace(Some("Sprawl/anthropic".into()));
        assert!(key_presence_in(cfg.provider, "", |name| store.read(name)).is_err());
        store.delete_blocked.replace(Some("Sprawl/anthropic".into()));
        let target = CredentialTarget::for_provider(cfg.provider, "").unwrap();
        let incomplete = key_changes(&cfg, None, std::slice::from_ref(&target), &[], &store);
        assert_eq!(incomplete.forget, [target]);
    }

    #[test]
    fn legacy_port_migration_keeps_the_source_until_every_destination_is_covered() {
        let store = TestCredentials::default();
        let source = "Sprawl/openai-compatible@example.test";
        let first = format!("{source}:8000");
        let second = format!("{source}:8001");
        let servers = ["example.test:8000".into(), "example.test:8001".into()];
        store.write(source, "legacy");
        store.write_blocked.replace(Some(second.clone()));
        migrate_ports(&servers, &store);
        assert_eq!(store.read(source).unwrap().as_deref(), Some("legacy"));
        assert_eq!(store.read(&first).unwrap().as_deref(), Some("legacy"));
        assert_eq!(store.read(&second).unwrap(), None);
        store.write(&first, "already-rotated");
        store.write_blocked.replace(None);
        migrate_ports(&servers, &store);
        assert_eq!(store.read(source).unwrap(), None);
        assert_eq!(store.read(&first).unwrap().as_deref(), Some("already-rotated"));
        assert_eq!(store.read(&second).unwrap().as_deref(), Some("legacy"));
    }

    #[test]
    fn port_migration_with_no_copies_preserves_the_independent_bare_host_key() {
        let store = TestCredentials::default();
        let bare = "example.test";
        let servers: [String; 2] = ["example.test:8000".into(), "example.test:8001".into()];
        store.write(&host_credential(bare), "default-port-key");
        store.write(&host_credential(&servers[0]), "first-port-key");
        store.write(&host_credential(&servers[1]), "second-port-key");
        store.written.borrow_mut().clear();
        migrate_ports(&servers, &store);
        assert!(store.written.borrow().is_empty());
        assert!(store.deleted.borrow().is_empty());
        assert_eq!(store.read(&host_credential(bare)).unwrap().as_deref(), Some("default-port-key"));
        assert_eq!(store.read(&host_credential(&servers[0])).unwrap().as_deref(), Some("first-port-key"));
        assert_eq!(store.read(&host_credential(&servers[1])).unwrap().as_deref(), Some("second-port-key"));
    }

    #[test]
    fn a_forgotten_port_cannot_be_recreated_from_a_retained_migration_source() {
        let store = TestCredentials::default();
        let servers: [String; 2] = ["example.test:8000".into(), "example.test:8001".into()];
        let source = host_credential("example.test");
        let first = host_credential(&servers[0]);
        let second = host_credential(&servers[1]);
        let cfg = AiConfig { provider: Provider::OpenAi, base_url: "https://example.test:8000/v1".into(), ..AiConfig::default() };
        let target = CredentialTarget::for_provider(cfg.provider, &cfg.base_url).unwrap();
        store.write(&source, "legacy");
        store.write_blocked.replace(Some(second.clone()));
        migrate_ports(&servers, &store);
        assert_eq!(store.read(&source).unwrap().as_deref(), Some("legacy"));
        assert_eq!(store.read(&first).unwrap().as_deref(), Some("legacy"));

        assert!(key_changes(&cfg, None, &[target], &[], &store).messages().is_empty());
        assert!(port_forgotten(&store, &servers[0]).unwrap());
        store.write_blocked.replace(None);
        migrate_ports(&servers, &store);
        assert_eq!(store.read(&first).unwrap(), None);
        assert_eq!(store.read(&second).unwrap().as_deref(), Some("legacy"));
    }

    #[test]
    fn a_failed_host_marker_delete_does_not_retry_deleting_a_replacement_key() {
        for provider in [Provider::Anthropic, Provider::OpenAi] {
            let store = TestCredentials::default();
            let cfg = AiConfig { provider, base_url: "https://example.test:8000/v1".into(), ..AiConfig::default() };
            let target = CredentialTarget::for_provider(provider, &cfg.base_url).unwrap();
            let marker = format!("{}/host", provider.credential());
            store.write(provider.credential(), "old-key");
            store.write(&marker, "example.test:8000");
            if provider == Provider::OpenAi { store.write(&target.name, "old-port-key"); }
            store.delete_blocked.replace(Some(marker.clone()));

            let failures = key_changes(&cfg, None, &[target], &[], &store);
            assert!(failures.forget.is_empty());
            assert_eq!(failures.repairs.len(), 1);
            assert_eq!(store.read(provider.credential()).unwrap(), None);
            store.write(provider.credential(), "replacement");
            store.delete_blocked.replace(None);
            store.deleted.borrow_mut().clear();
            assert!(key_changes(&cfg, None, &[], &failures.repairs, &store).messages().is_empty());
            assert_eq!(store.read(provider.credential()).unwrap().as_deref(), Some("replacement"));
            assert_eq!(store.read(&marker).unwrap().as_deref(), Some("example.test:8000"));
            assert!(store.deleted.borrow().is_empty());
        }
    }

    #[test]
    fn a_failed_legacy_delete_does_not_retry_a_successful_port_delete() {
        let store = TestCredentials::default();
        let provider = Provider::OpenAi;
        let cfg = AiConfig { provider, base_url: "https://example.test:8000/v1".into(), ..AiConfig::default() };
        let target = CredentialTarget::for_provider(provider, &cfg.base_url).unwrap();
        let marker = format!("{}/host", provider.credential());
        store.write(&target.name, "old-port-key");
        store.write(provider.credential(), "old-legacy-key");
        store.write(&marker, "example.test:8000");
        store.delete_blocked.replace(Some(provider.credential().into()));

        let incomplete = key_changes(&cfg, None, std::slice::from_ref(&target), &[], &store);
        assert!(incomplete.forget.is_empty());
        assert_eq!(incomplete.repairs, [KeyRepair::OpenAiLegacy(target.clone())]);
        assert_eq!(store.read(&target.name).unwrap(), None);
        store.write(&target.name, "replacement-port-key");
        store.delete_blocked.replace(None);

        let repaired = key_changes(&cfg, None, &incomplete.forget, &incomplete.repairs, &store);
        assert!(repaired.messages().is_empty());
        assert_eq!(store.read(provider.credential()).unwrap(), None);
        assert_eq!(store.read(&marker).unwrap(), None);
        assert_eq!(store.read(&target.name).unwrap().as_deref(), Some("replacement-port-key"));
    }

    /// The Settings page's presence check reads, as `has_key` and `saved_key_for` decide, and
    /// takes no writer at all: a key under the old name is found and left where it is.
    #[test]
    fn a_saved_key_is_found_by_reading_only() {
        use std::collections::HashMap;
        let store = |pairs: &[(&str, &str)]| -> HashMap<String, String> { pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
        let check = |s: &HashMap<String, String>, p: Provider, url: &str| key_presence_in(p, url, |name| Ok(s.get(name).cloned())).unwrap();
        let none = store(&[]);
        for p in Provider::ALL {
            assert!(!check(&none, p, ""), "{p:?}");
        }
        // Anthropic: the key, or the key under the old name, which is not moved
        assert!(check(&store(&[("Sprawl/anthropic", "sk")]), Provider::Anthropic, ""));
        let old = store(&[("DiskTree/anthropic", "sk")]);
        assert!(check(&old, Provider::Anthropic, ""));
        assert!(old.contains_key("DiskTree/anthropic") && !old.contains_key("Sprawl/anthropic"));
        // a provider with no key never has one, and no entry is read for it
        assert!(!check(&store(&[("Sprawl/openai-compatible", "sk")]), Provider::ClaudeCode, ""));
        for p in Provider::ALL.into_iter().filter(|p| !p.needs_key()) {
            assert!(!key_presence_in(p, "", |name| panic!("{p:?} read {name}")).unwrap(), "{p:?}");
        }
        // OpenAI-compatible: the server's own key
        let own = store(&[("Sprawl/openai-compatible@api.example.com", "sk")]);
        assert!(check(&own, Provider::OpenAi, "https://api.example.com/v1"));
        assert!(!check(&own, Provider::OpenAi, "https://other.example.com/v1"));
        // A single legacy key can only be used when its server is known.
        let bound = store(&[("Sprawl/openai-compatible", "sk"), ("Sprawl/openai-compatible/host", "api.example.com")]);
        assert!(check(&bound, Provider::OpenAi, "https://api.example.com/v1"));
        assert!(!check(&bound, Provider::OpenAi, "https://other.example.com/v1"), "saved for another server");
        assert!(!check(&store(&[("Sprawl/openai-compatible", "sk")]), Provider::OpenAi, "https://other.example.com/v1"));
        // an empty key is none
        assert!(!check(&store(&[("Sprawl/openai-compatible@api.example.com", " ")]), Provider::OpenAi, "https://api.example.com/v1"));
    }
}

#[cfg(test)]
mod migrate_tests {
    use super::migrate_old_folders_in;
    use std::path::{Path, PathBuf};

    /// Profile folders (Roaming, Local, and a third) of a temp folder of their own.
    fn profile(tag: &str) -> (PathBuf, [PathBuf; 3], crate::fixtures::Cleanup) {
        let mut dir = std::env::temp_dir().join(format!("sprawl-migrate-{}-{tag}", std::process::id()));
        let cleanup = crate::fixtures::Cleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        let bases = [dir.join("Roaming"), dir.join("Local"), dir.join("Third")];
        for b in &bases {
            std::fs::create_dir_all(b).unwrap();
        }
        (dir, bases, cleanup)
    }

    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn disktree_s_folders_become_sprawl_s_with_everything_in_them() {
        let (dir, [roaming, local, _], _cleanup) = profile("move");
        put(&roaming.join("DiskTree").join("settings.json"), "roaming settings");
        put(&local.join("DiskTree").join("history").join("C").join("1.snap"), "a scan");
        migrate_old_folders_in(&[roaming.clone(), local.clone()]);
        assert!(!roaming.join("DiskTree").exists() && !local.join("DiskTree").exists());
        assert_eq!(read(&roaming.join("Sprawl").join("settings.json")), "roaming settings");
        assert_eq!(read(&local.join("Sprawl").join("history").join("C").join("1.snap")), "a scan");
        // again: nothing left to move, nothing changes
        migrate_old_folders_in(&[roaming.clone(), local.clone()]);
        assert_eq!(read(&roaming.join("Sprawl").join("settings.json")), "roaming settings");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_sprawl_folder_already_there_is_never_merged_or_overwritten() {
        let (dir, [roaming, local, third], _cleanup) = profile("kept");
        // a Sprawl folder with files in it
        put(&roaming.join("DiskTree").join("settings.json"), "old settings");
        put(&roaming.join("Sprawl").join("settings.json"), "new settings");
        // a file by that name, and an empty Sprawl folder (both of which a rename could replace)
        put(&local.join("DiskTree").join("a.txt"), "old");
        put(&local.join("Sprawl"), "a file");
        put(&third.join("DiskTree").join("b.txt"), "old too");
        std::fs::create_dir(third.join("Sprawl")).unwrap();
        migrate_old_folders_in(&[roaming.clone(), local.clone(), third.clone()]);
        assert_eq!(read(&roaming.join("Sprawl").join("settings.json")), "new settings");
        assert_eq!(read(&roaming.join("DiskTree").join("settings.json")), "old settings", "the old folder stays as it was");
        assert_eq!(read(&local.join("Sprawl")), "a file");
        assert_eq!(read(&local.join("DiskTree").join("a.txt")), "old");
        assert!(std::fs::read_dir(third.join("Sprawl")).unwrap().next().is_none(), "the empty Sprawl folder stays empty");
        assert_eq!(read(&third.join("DiskTree").join("b.txt")), "old too");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_plain_disktree_folder_moves_never_a_link_or_a_file() {
        let (dir, [roaming, local, _], _cleanup) = profile("link");
        // a junction at Roaming's DiskTree, to a folder elsewhere: left where it is
        let elsewhere = dir.join("elsewhere");
        put(&elsewhere.join("secret.txt"), "not Sprawl's");
        let made = std::process::Command::new(crate::clean::system_dir().unwrap().join("cmd.exe"))
            .args(["/C", "mklink", "/J"]).arg(roaming.join("DiskTree")).arg(&elsewhere).output().unwrap().status.success();
        assert!(made);
        // a file named DiskTree in Local: left too
        put(&local.join("DiskTree"), "a file");
        migrate_old_folders_in(&[roaming.clone(), local.clone()]);
        assert!(!roaming.join("Sprawl").exists() && !local.join("Sprawl").exists());
        assert_eq!(read(&roaming.join("DiskTree").join("secret.txt")), "not Sprawl's", "the junction is still where it was");
        assert_eq!(read(&elsewhere.join("secret.txt")), "not Sprawl's");
        assert_eq!(read(&local.join("DiskTree")), "a file");
        std::fs::remove_dir(roaming.join("DiskTree")).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod custom_tests {
    use super::{AiConfig, Provider};

    #[test]
    fn custom_ais_are_kept_renamed_and_picked() {
        let mut c = AiConfig { provider: Provider::OpenAi, base_url: "https://api.deepseek.com/v1".into(), model: "deepseek-chat".into(), custom: "DeepSeek".into(), ..Default::default() };
        c.keep_custom("");
        c.base_url = "http://localhost:11434/v1".into();
        c.model = "llama3".into();
        c.custom = "Ollama".into();
        c.keep_custom("");
        assert_eq!(c.customs.len(), 2, "two servers, two entries");
        // a new name for the one in use renames it
        assert!(c.use_custom("DeepSeek"));
        assert_eq!((c.base_url.as_str(), c.model.as_str()), ("https://api.deepseek.com/v1", "deepseek-chat"));
        c.custom = "DeepSeek work".into();
        c.keep_custom("DeepSeek");
        assert!(c.customs.iter().all(|x| x.name != "DeepSeek") && c.customs.iter().any(|x| x.name == "DeepSeek work"));
        // renamed to, or a new one called, the name of another: refused, nothing replaced
        let before = c.customs.clone();
        c.custom = "ollama".into();
        assert!(!c.keep_custom("DeepSeek work"));
        assert!(!c.keep_custom(""));
        assert_eq!(c.customs, before);
        c.custom = "DeepSeek work".into();
        // unnamed, or another provider: nothing kept
        let mut d = AiConfig { provider: Provider::OpenAi, ..Default::default() };
        d.keep_custom("");
        assert!(d.customs.is_empty());
        // the list survives ai.toml
        let back: AiConfig = toml::from_str(&toml::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
        // an ai.toml from before has none
        let old: AiConfig = toml::from_str("provider = \"open-ai\"\nbase_url = \"x\"").unwrap();
        assert!(old.customs.is_empty() && old.custom.is_empty());
    }
}
