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

    fn read_at(root: &std::path::Path) -> std::io::Result<Self> {
        Ok(Self::read_existing(root)?.unwrap_or_default())
    }

    /// Credentials are side effects of a successful checked save, never of a failed read
    /// or replace. The callback runs while the same config lock is still held.
    pub fn save_edited<T>(&self, base: &Self, putting_key: bool, credentials: impl FnOnce(&Self) -> T) -> std::io::Result<(bool, T)> {
        crate::require_write()?;
        self.save_edited_at(&config_root()?, base, putting_key, credentials)
    }

    fn save_edited_at<T>(&self, root: &std::path::Path, base: &Self, putting_key: bool, credentials: impl FnOnce(&Self) -> T) -> std::io::Result<(bool, T)> {
        use std::io::Write;
        let dir = crate::store::ensure_dir(&root.join("Sprawl").join("advisor"))?;
        let _lock = crate::store::lock(&dir.path)?;
        let disk = Self::read_at(root)?;
        let merged = self.merge_edit(base, &disk)?;
        if putting_key && (merged.provider != self.provider || merged.base_url != self.base_url) {
            return Err(std::io::Error::other("the selected provider or server changed in another window; reopen AI settings before storing a key"));
        }
        let text = toml::to_string(&merged).map_err(std::io::Error::other)?;
        crate::store::write_atomic(&dir.path, "ai.toml", true, |f| f.write_all(text.as_bytes()))?;
        Ok((merged != disk, credentials(&merged)))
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
        let mut calls = Vec::new();
        let failed = key_changes(&config, Some("fixture"), Some(&old), |target, key, _| {
            calls.push((target.name.clone(), !key.is_empty()));
            false
        });
        assert_eq!(calls, [(old.name.clone(), true)]);
        assert_eq!(failed, ["couldn't store the API key"]);
        calls.clear();
        assert!(key_changes(&config, Some("fixture"), Some(&other), |target, key, _| {
            calls.push((target.name.clone(), !key.is_empty()));
            true
        }).is_empty());
        assert_eq!(calls, [(old.name, true), (other.name, false)]);
        assert_eq!(CredentialTarget::for_provider(Provider::OpenAi, ""), CredentialTarget::for_provider(Provider::OpenAi, "https://api.openai.com:443/v1"));
        assert_eq!(CredentialTarget::for_provider(Provider::Anthropic, ""), CredentialTarget::for_provider(Provider::Anthropic, "https://api.anthropic.com"));
    }
}

// ------------------------------------------------------------------ Credential Manager

#[cfg(windows)]
mod cred {
    use windows_sys::Win32::Foundation::FILETIME;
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

    pub fn read(target: &str) -> Option<String> {
        let t = wide(target);
        let mut p: *mut CREDENTIALW = std::ptr::null_mut();
        unsafe {
            if CredReadW(t.as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) == 0 || p.is_null() {
                return None;
            }
            let c = &*p;
            // an empty credential may come back with a null blob
            let out = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                None
            } else {
                String::from_utf8(std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()).ok()
            };
            CredFree(p as *const _);
            out
        }
    }

    pub fn delete(target: &str) -> bool {
        let t = wide(target);
        unsafe { CredDeleteW(t.as_ptr(), CRED_TYPE_GENERIC, 0) != 0 }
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

/// The new key replaces a pending Forget for the same credential. Even a failed write
/// must not turn that replacement attempt into a deletion of the old key.
pub fn save_key_changes(config: &AiConfig, typed: Option<&str>, forget: Option<&CredentialTarget>) -> Vec<&'static str> {
    key_changes(config, typed, forget, set_key)
}

fn key_changes(config: &AiConfig, typed: Option<&str>, forget: Option<&CredentialTarget>,
    mut set: impl FnMut(&CredentialTarget, &str, &str) -> bool) -> Vec<&'static str> {
    let mut problems = Vec::new();
    let mut put = None;
    if let Some(key) = typed.map(str::trim).filter(|s| !s.is_empty()) {
        put = CredentialTarget::for_provider(config.provider, &config.base_url);
        let Some(target) = &put else { return vec!["couldn't identify where to store the API key"]; };
        if !set(target, key, &config.base_url) { problems.push("couldn't store the API key"); }
    }
    if let Some(target) = forget.filter(|target| !put.as_ref().is_some_and(|put| put.name == target.name)) {
        if !set(target, "", "") { problems.push("couldn't remove the saved API key"); }
    }
    problems
}

fn set_key(target: &CredentialTarget, key: &str, base_url: &str) -> bool {
    if crate::read_only() { return false; }
    set_key_in(target, key, base_url, cred::read, cred::write, cred::delete)
}

fn set_key_in(target: &CredentialTarget, key: &str, base_url: &str,
    read: impl Fn(&str) -> Option<String>, write: impl Fn(&str, &str) -> bool, delete: impl Fn(&str) -> bool,
) -> bool {
    let p = target.provider;
    let host_target = format!("{}/host", p.credential());
    let remove = |name| delete(name) || read(name).is_none();
    let remove_single = || {
        // A key under the old app name would otherwise become active again.
        let removed = remove(p.credential()) & remove(p.old_credential());
        if removed { delete(&host_target); }
        removed
    };
    if let Some(host) = &target.host {
        let bound_here = read(&host_target).is_some_and(|h| h.eq_ignore_ascii_case(host));
        if key.is_empty() {
            // and the older single key, when it was this host's: it would be sent in its place
            let removed_single = !bound_here || remove_single();
            return remove(&target.name) && removed_single;
        }
        if !write(&target.name, key) {
            return false;
        }
        // the older single key, when it was this host's, is replaced by this one
        return !bound_here || remove_single();
    }
    if key.is_empty() {
        return remove_single();
    }
    let host = crate::llm::agent::host_of(base_url).unwrap_or_default();
    write(&target.name, key) && write(&host_target, &host)
}

/// Where an OpenAI-compatible server's key is kept: its host is in the name.
fn host_credential(host: &str) -> String {
    format!("Sprawl/openai-compatible@{}", host.to_lowercase())
}

/// The key saved for the OpenAI-compatible server at `host`.
pub fn key_for_host(host: &str) -> Option<String> {
    if crate::read_only() { return None; }
    cred::read(&host_credential(host)).filter(|k| !k.trim().is_empty())
}

/// A key saved before hosts were recorded (before 0.3.0) followed whatever address `ai.toml`
/// named at the time: with several custom AIs that changes all the time. Its host is written
/// once, now, from the address saved then, so it stays with that server (Fable AI review P3-4,
/// 1.0.4-1.0.5 P3-3). Run at start, before the user can switch.
///
/// Keys were kept under the host alone before 1.0.6; now under the server (host and a port
/// that isn't the scheme's own). A key under the bare host is moved to each saved address on
/// that host with its own port, and removed when no saved address uses the host as it is.
pub fn record_key_host() {
    if crate::read_only() { return; }
    let p = Provider::OpenAi;
    let Ok(Some(cfg)) = AiConfig::load_existing() else { return; };
    let servers: Vec<String> = std::iter::once(cfg.base_url.as_str()).chain(cfg.customs.iter().map(|c| c.base_url.as_str())).filter_map(crate::llm::agent::host_of).collect();
    let mut moved = Vec::new();
    for s in &servers {
        let bare = bare_host(s);
        // A saved address that is the bare host itself owns the key under it: that key is in
        // use where it is, not one from before 1.0.6, and is never copied to another port of
        // the host (it was, at every start, and a forgotten key came back that way).
        if bare == *s || key_for_host(s).is_some() || servers.iter().any(|other| *other == bare) {
            continue;
        }
        if let Some(k) = key_for_host(&bare) {
            if cred::write(&host_credential(s), &k) {
                moved.push(bare);
            }
        }
    }
    for bare in moved {
        if !servers.iter().any(|s| *s == bare) {
            cred::delete(&host_credential(&bare));
        }
    }
    if key_host(p).is_some() || !has_key(p) {
        // the single key's host, when it was the bare host of the address in use, gets its port
        if let (Some(h), Some(now)) = (key_host(p), crate::llm::agent::host_of(&cfg.base_url)) {
            if h != now && bare_host(&now) == h {
                cred::write(&format!("{}/host", p.credential()), &now);
            }
        }
        return;
    }
    if let Some(host) = crate::llm::agent::host_of(&cfg.base_url) {
        cred::write(&format!("{}/host", p.credential()), &host);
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
    if crate::read_only() { return None; }
    cred::read(&format!("{}/host", p.credential())).filter(|h| !h.is_empty())
}

pub fn key(p: Provider) -> Option<String> {
    if crate::read_only() { return None; }
    if let Some(k) = cred::read(p.credential()) {
        return Some(k);
    }
    // a key saved under the app's old name moves over to the new one
    let k = cred::read(p.old_credential())?;
    if cred::write(p.credential(), &k) {
        cred::delete(p.old_credential());
    }
    Some(k)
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
pub fn key_saved(p: Provider, base_url: &str) -> bool {
    if crate::read_only() {
        return false;
    }
    key_saved_in(p, base_url, cred::read)
}

/// [`key_saved`] over a reader of the Credential Manager's entries by name: given no way to
/// write, it cannot. A provider that uses no key reads nothing at all.
fn key_saved_in(p: Provider, base_url: &str, read: impl Fn(&str) -> Option<String>) -> bool {
    if !p.needs_key() {
        return false;
    }
    // `has_key`: the key under the app's name, else (when there is none) under its old name
    let single = match read(p.credential()) {
        Some(k) => !k.is_empty(),
        None => read(p.old_credential()).is_some_and(|k| !k.is_empty()),
    };
    if p != Provider::OpenAi {
        return single;
    }
    // `saved_key_for`: the server's own key, or the single key when it was not saved for
    // another server (`key_elsewhere`)
    let host = crate::llm::agent::host_of(base_url);
    if host.as_deref().and_then(|h| read(&host_credential(h))).is_some_and(|k| !k.trim().is_empty()) {
        return true;
    }
    let bound = read(&format!("{}/host", p.credential())).filter(|h| !h.is_empty());
    single && match (bound, host) {
        (Some(bound), Some(host)) => bound.eq_ignore_ascii_case(&host),
        _ => true,
    }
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
        use std::{cell::RefCell, collections::HashMap};
        let store = RefCell::new(HashMap::from([
            ("Sprawl/openai-compatible".to_string(), "old-single".to_string()),
            ("Sprawl/openai-compatible/host".to_string(), "localhost:11434".to_string()),
            ("Sprawl/openai-compatible@localhost:1234".to_string(), "another-provider".to_string()),
            ("DiskTree/anthropic".to_string(), "legacy-anthropic".to_string()),
        ]));
        let read = |name: &str| store.borrow().get(name).cloned();
        let write = |name: &str, value: &str| { store.borrow_mut().insert(name.into(), value.into()); true };
        let delete = |name: &str| store.borrow_mut().remove(name).is_some();
        let change = |p, url, key| set_key_in(&CredentialTarget::for_provider(p, url).unwrap(), key, url, read, write, delete);

        let url = "http://LOCALHOST:11434/v1";
        assert!(change(Provider::OpenAi, url, "replacement"));
        assert_eq!(read("Sprawl/openai-compatible@localhost:11434").as_deref(), Some("replacement"));
        assert!(read("Sprawl/openai-compatible").is_none());
        assert!(change(Provider::OpenAi, url, ""));
        assert!(!key_saved_in(Provider::OpenAi, url, read));
        assert!(key_saved_in(Provider::OpenAi, "http://localhost:1234/v1", read));
        assert!(change(Provider::Anthropic, "", "new-anthropic"));
        assert_eq!(read("Sprawl/anthropic").as_deref(), Some("new-anthropic"));
        assert!(change(Provider::Anthropic, "", ""));
        assert!(!key_saved_in(Provider::Anthropic, "", read));
    }

    /// The Settings page's presence check reads, as `has_key` and `saved_key_for` decide, and
    /// takes no writer at all: a key under the old name is found and left where it is.
    #[test]
    fn a_saved_key_is_found_by_reading_only() {
        use std::collections::HashMap;
        let store = |pairs: &[(&str, &str)]| -> HashMap<String, String> { pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
        let check = |s: &HashMap<String, String>, p: Provider, url: &str| key_saved_in(p, url, |name| s.get(name).cloned());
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
            assert!(!key_saved_in(p, "", |name| panic!("{p:?} read {name}")), "{p:?}");
        }
        // OpenAI-compatible: the server's own key
        let own = store(&[("Sprawl/openai-compatible@api.example.com", "sk")]);
        assert!(check(&own, Provider::OpenAi, "https://api.example.com/v1"));
        assert!(!check(&own, Provider::OpenAi, "https://other.example.com/v1"));
        // the single key of before: for the server it was saved for, or any when none was said
        let bound = store(&[("Sprawl/openai-compatible", "sk"), ("Sprawl/openai-compatible/host", "api.example.com")]);
        assert!(check(&bound, Provider::OpenAi, "https://api.example.com/v1"));
        assert!(!check(&bound, Provider::OpenAi, "https://other.example.com/v1"), "saved for another server");
        assert!(check(&store(&[("Sprawl/openai-compatible", "sk")]), Provider::OpenAi, "https://other.example.com/v1"));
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
