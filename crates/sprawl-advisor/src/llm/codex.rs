//! The user's own Codex CLI: `codex exec` with its login, no key needed. Like Claude Code
//! without Sprawl's server, it answers from the text it is given. Codex can't be given an
//! empty tool set, so before every run Sprawl asks it (in runs that send nothing) what the
//! model would be offered, and starts it only when that is the checked set: its tool features
//! off, every MCP server it would start switched off by name, and no tool beyond those listed
//! in [`CHECKED_TOOLS`]. Its sandbox is read-only besides. This is a check, not a boundary:
//! tool names don't prove what a tool does, and the check runs with a Codex home of its own,
//! not the login's. The user accepts that by choosing Codex (AI setup says so), and Sprawl
//! never picks Codex by itself. The executable itself is trusted code: it runs with Sprawl's
//! own rights, which is why it isn't started as administrator unless allowed.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{log_request, Chat, Turn};

/// Said in AI setup whenever Codex is picked: what choosing it accepts.
pub const RISK: &str = "Codex still offers its model a code runner and helper agents. Sprawl checks the configuration before each answer. Those tools may still run, and Sprawl cannot verify what they will do. Choosing Codex accepts that.";

pub struct Codex {
    exe: PathBuf,
    model: String,
    /// Everything so far: the instructions, the report and the conversation as text.
    prompt: String,
    /// There is something new to answer.
    pending: bool,
    /// Set by the user's Stop: the process tree is ended.
    stop: Option<super::Stop>,
    /// Its answer, once written (Codex sends a message whole, not word by word).
    sink: Option<super::Sink>,
    /// `model_reasoning_effort`, when the model lists the level ([`super::effort::pick`]).
    effort: Option<String>,
}

/// What Codex could act with, switched off: its shell and command runner, code mode (through
/// which its other tools are called: with its host off they fail closed), apps, plugins,
/// browser and computer use, image generation, hooks, sub-agents, memories, goals, skills and
/// tool suggestions. Checked with codex-cli 0.170: every call it tried failed with "code-mode
/// host is disabled".
const OFF: [&str; 16] = [
    "shell_tool", "unified_exec", "code_mode_host", "apps", "plugins", "browser_use", "computer_use", "image_generation", "hooks", "multi_agent", "memories",
    "goals", "sleep_tool", "tool_suggest", "skill_search", "in_app_browser",
];

/// The tools Codex 0.170 still offers with every feature above off, by namespace. None can
/// act: `exec` runs code through the code-mode host, which is off (its calls fail with
/// "code-mode host is disabled"), and the rest wait, ask or message within the run, or start
/// a helper agent under the same settings. A tool or namespace not listed here (an MCP
/// server's, a new feature's) is a Codex Sprawl hasn't checked, and it isn't started.
const CHECKED_TOOLS: [(&str, &[&str]); 2] = [
    ("functions", &["exec", "wait", "request_user_input", "request_user_input_async", "send_message_to_user_async"]),
    ("collaboration", &["followup_task", "interrupt_agent", "list_agents", "send_message", "spawn_agent", "wait_agent"]),
];

/// Features in [`OFF`] that Codex 0.170 keeps on whatever it is told; what they would offer
/// is checked through the tool list instead.
const STAYS_ON: [&str; 1] = ["unified_exec"];

/// The settings every run and every check shares: nothing asked, no web search, the tool
/// features off.
fn common() -> Vec<String> {
    let mut a: Vec<String> = ["-c", "approval_policy=\"never\"", "-c", "web_search=\"disabled\""].iter().map(|s| s.to_string()).collect();
    for f in OFF {
        a.push("--disable".into());
        a.push(f.into());
    }
    a
}

/// Arguments for `codex exec`: JSON events out, the prompt on stdin, no session saved, the
/// user's config.toml (their MCP servers, hooks, profiles) and rules files not loaded, a
/// read-only sandbox, the [`common`] settings, and `servers_off` (`-c
/// mcp_servers.<name>.enabled=false` for each server the check found), and the
/// [`effort_setting`] the checks ran with.
pub(crate) fn args(model: &str, dir: &Path, servers_off: &[String], effort: Option<&str>) -> Vec<String> {
    let mut a: Vec<String> = ["exec", "--json", "--color", "never", "--sandbox", "read-only", "--skip-git-repo-check", "--ephemeral", "--ignore-user-config", "--ignore-rules"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    a.extend(common());
    a.extend(servers_off.iter().cloned());
    a.extend(effort_setting(effort));
    a.push("-C".into());
    a.push(dir.display().to_string());
    if valid_model(model) {
        a.push("-m".into());
        a.push(model.into());
    }
    // the prompt comes on stdin
    a.push("-".into());
    a
}

/// Where the run folders go: Sprawl's own advisor folder, never Temp. Each run's folder is an
/// [`sprawl_core::local::OwnedDir`] in it: made by that run alone, held until the run is over,
/// and removed only through that hold.
/// Each folder from AppData down (`Sprawl`, `advisor`, `codex`) is opened, or made, through
/// its parent's handle as itself (a link on the way is refused) and held.
fn base() -> Result<sprawl_core::local::Directory, String> {
    let appdata = std::env::var_os("APPDATA").ok_or("this account's AppData folder isn't known")?;
    let mut held = sprawl_core::local::directory(Path::new(&appdata)).map_err(|e| format!("its AppData folder isn't a plain local folder ({e})"))?;
    for name in ["Sprawl", "advisor", "codex"] {
        held = held.child(name, true).map_err(|e| format!("couldn't make its {name} folder ({e})"))?;
    }
    Ok(held)
}

/// A new folder in [`base`] for this run, or why not.
fn fresh(what: &str) -> Result<sprawl_core::local::OwnedDir, String> {
    let base = base()?;
    let at = base.path.display().to_string();
    sprawl_core::local::OwnedDir::create_under(base, what).map_err(|e| format!("couldn't make a folder for Codex in {at} ({e})"))
}

/// `-c model="..."` for the checks, so they see the model the run will use.
fn model_setting(model: &str) -> Vec<String> {
    if valid_model(model) { vec!["-c".into(), format!("model=\"{model}\"")] } else { Vec::new() }
}

/// `-c model_reasoning_effort="..."` (Codex's config key for it, see its config reference:
/// https://learn.chatgpt.com/docs/config-file/config-reference), for the run and the checks
/// alike, so they see what the run will use. Only a plain lowercase word; never `ultra`.
fn effort_setting(effort: Option<&str>) -> Vec<String> {
    match effort {
        Some(e) if !e.is_empty() && e != "ultra" && e.bytes().all(|b| b.is_ascii_lowercase()) => vec!["-c".into(), format!("model_reasoning_effort=\"{e}\"")],
        _ => Vec::new(),
    }
}

/// The effort levels Codex lists for `model` in its own cache (`supported_reasoning_levels`),
/// fetched by Codex from OpenAI. Empty when the model isn't there. `ultra` ("maximum
/// reasoning with automatic task delegation") is left out: it hands work to helper agents,
/// which Sprawl keeps switched off (`multi_agent` in [`OFF`]).
pub fn efforts(model: &str) -> Vec<String> {
    let Some(home) = std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".codex")) else { return Vec::new() };
    let Ok(dir) = std::fs::read_dir(&home) else { return Vec::new() };
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if !(name.starts_with("models_cache") && name.ends_with(".json")) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
        if let Some(l) = parse_efforts(&text, model) {
            return l;
        }
    }
    Vec::new()
}

/// The levels a Codex model cache lists for `model` (a listed one), or None when it isn't in it.
fn parse_efforts(text: &str, model: &str) -> Option<Vec<String>> {
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let m = v["models"].as_array()?.iter().find(|m| m["slug"].as_str() == Some(model) && m["visibility"].as_str() == Some("list"))?;
    Some(entry_efforts(m))
}

fn entry_efforts(m: &Value) -> Vec<String> {
    m["supported_reasoning_levels"].as_array()
        .map(|ls| ls.iter().filter_map(|l| l["effort"].as_str()).filter(|e| *e != "ultra").map(str::to_string).collect())
        .unwrap_or_default()
}

/// A model name that is one plain argument: letters, digits, `-`, `.`, `_`, not starting with `-`.
pub(super) fn valid_model(model: &str) -> bool {
    !model.is_empty() && !model.starts_with('-') && model.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_')
}

/// The Codex home folder its login is in: `CODEX_HOME`, or `.codex` in the user's folder.
fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME").map(PathBuf::from).or_else(|| std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".codex")))
}

/// One of Codex's own commands that sends nothing (`mcp list`, `features list`, `debug
/// prompt-input`), run in `dir` with `home` as its Codex home: what it printed, or why not.
fn probe(exe: &Path, dir: &Path, home: &Path, sub: &[&str], extra: &[String], tail: &[&str], stopped: &dyn Fn() -> bool) -> Result<String, String> {
    if crate::offline() { return Err(crate::OFFLINE_MSG.into()); }
    let mut cmd = Command::new(exe);
    cmd.args(sub).args(common()).args(extra).args(tail).current_dir(dir).env("CODEX_HOME", home);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut run = super::contain::spawn(&mut cmd, 0x0800_0000).map_err(|e| format!("couldn't start Codex ({e})"))?;
    probe_output(&mut run, stopped)
}

fn probe_output(run: &mut super::contain::Contained, stopped: &dyn Fn() -> bool) -> Result<String, String> {
    use std::io::Read;
    let mut out = run.child.stdout.take().ok_or("no stdout")?;
    let mut err = run.child.stderr.take().ok_or("no stderr")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut v = Vec::new();
        // one byte past the limit says the output was cut: a cut answer is no answer
        let read = (&mut out).take((8 << 20) + 1).read_to_end(&mut v);
        let _ = tx.send(if read.is_err() || v.len() > 8 << 20 { None } else { Some(v) });
    });
    let (etx, erx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = (&mut err).take(64 << 10).read_to_end(&mut v);
        let _ = etx.send(String::from_utf8_lossy(&v).lines().find(|l| l.starts_with("Error")).unwrap_or("").to_string());
    });
    // Stop ends the check at once (its job with it)
    let asked = Instant::now();
    let got = loop {
        if stopped() {
            run.end();
            return Err(super::STOPPED.into());
        }
        run.stop_if_offline()?;
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(v) => break Ok(v),
            Err(_) if asked.elapsed() < Duration::from_secs(30) => continue,
            Err(e) => break Err(e),
        }
    };
    let waited = Instant::now();
    let status = loop {
        if stopped() {
            run.end();
            return Err(super::STOPPED.into());
        }
        run.stop_if_offline()?;
        match run.child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if waited.elapsed() < Duration::from_secs(5) => std::thread::sleep(Duration::from_millis(50)),
            _ => break None,
        }
    };
    run.end();
    let got = got.map_err(|_| "Codex didn't finish a check in time".to_string())?.ok_or("a check's output couldn't be read whole")?;
    match status {
        Some(s) if s.success() => Ok(String::from_utf8_lossy(&got).into_owned()),
        Some(s) => Err(match erx.recv_timeout(Duration::from_secs(2)).ok().filter(|l| !l.is_empty()) {
            Some(l) => super::short(l.trim_start_matches("Error:").trim()),
            None => format!("a check ended with an error ({s})"),
        }),
        None => Err("Codex didn't finish a check in time".into()),
    }
}

/// The servers `codex mcp list --json` printed: (name, enabled). A name that couldn't be
/// switched off by name in a setting is refused.
fn parse_servers(out: &str) -> Result<Vec<(String, bool)>, String> {
    // no servers is `[]`: nothing at all is not an answer
    let t = out.trim();
    let v: Value = serde_json::from_str(t).map_err(|_| "its list of MCP servers couldn't be read".to_string())?;
    let list = v.as_array().ok_or("its list of MCP servers couldn't be read")?;
    list.iter()
        .map(|s| {
            let name = s["name"].as_str().ok_or("an MCP server without a name")?;
            if name.is_empty() || name.len() > 64 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
                return Err(format!("an MCP server named {:?}, which can't be switched off by name", super::short(name)));
            }
            Ok((name.to_string(), s["enabled"].as_bool().ok_or("an MCP server whose state isn't given")?))
        })
        .collect()
}

/// `codex features list`: each feature in [`OFF`] is known to this Codex and off (bar
/// [`STAYS_ON`]).
fn check_features(out: &str) -> Result<(), String> {
    for f in OFF {
        let line = out.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).find(|w| w.first() == Some(&f));
        match line.as_deref().and_then(|w| w.last().copied()) {
            Some("false") => {}
            Some(_) if STAYS_ON.contains(&f) => {}
            Some(_) => return Err(format!("its feature {f} stays on")),
            None => return Err(format!("this version doesn't list its feature {f}")),
        }
    }
    Ok(())
}

/// `codex debug prompt-input`: the tools the model would be offered are within
/// [`CHECKED_TOOLS`].
fn check_tools(out: &str) -> Result<(), String> {
    let v: Value = serde_json::from_str(out.trim()).map_err(|_| "what it would offer the model couldn't be read".to_string())?;
    let items = v.as_array().ok_or("what it would offer the model couldn't be read")?;
    // the list of tools is part of the format checked: without it, what the model would be
    // offered wasn't seen
    if !items.iter().any(|i| i["type"] == "additional_tools") {
        return Err("it didn't say which tools it would offer the model".into());
    }
    for item in items {
        // only the kinds checked: messages, and the tool list; anything else (a tool list in a
        // new shape, say) is something Sprawl hasn't checked
        match item["type"].as_str() {
            Some("message") if item.get("tools").is_none() => continue,
            Some("additional_tools") => {}
            other => return Err(format!("it would give the model something Sprawl hasn't checked ({})", super::short(other.unwrap_or("?")))),
        }
        for ns in item["tools"].as_array().ok_or("its tool list couldn't be read")? {
            let name = ns["name"].as_str().unwrap_or("");
            let allowed = CHECKED_TOOLS.iter().find(|(n, _)| *n == name).filter(|_| ns["type"] == "namespace");
            let Some((_, allowed)) = allowed else { return Err(format!("it would offer the model tools Sprawl hasn't checked ({})", super::short(name))) };
            for t in ns["tools"].as_array().ok_or("its tool list couldn't be read")? {
                let tool = t["name"].as_str().unwrap_or("");
                if !allowed.contains(&tool) {
                    return Err(format!("it would offer the model a tool Sprawl hasn't checked ({name}.{})", super::short(tool)));
                }
            }
        }
    }
    Ok(())
}

/// Before a run: what this Codex, in this folder, would start and offer, asked with a home
/// folder of its own (`home`, without the user's config.toml, as the run skips it). Every MCP
/// server it lists is switched off by name and must then list as off; the tool features must
/// be off and the tools offered within [`CHECKED_TOOLS`]. The settings that switch the
/// servers off, for the run; or why it isn't started.
fn verify(exe: &Path, dir: &Path, home: &Path, model: &str, effort: Option<&str>, stopped: &dyn Fn() -> bool) -> Result<Vec<String>, String> {
    // a configuration an administrator put in the login's home isn't seen by the check; one
    // that can't be looked for counts as there
    let h = codex_home().ok_or("the Codex home folder isn't known")?;
    for f in ["managed_config.toml", "requirements.toml"] {
        match std::fs::symlink_metadata(h.join(f)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => return Err(format!("a managed configuration ({}) Sprawl can't check", h.join(f).display())),
            Err(e) => return Err(format!("{} couldn't be looked for ({e})", h.join(f).display())),
        }
    }
    let mut with_model = model_setting(model);
    with_model.extend(effort_setting(effort));
    let listed = parse_servers(&probe(exe, dir, home, &["mcp", "list", "--json"], &with_model, &[], stopped)?)?;
    let off: Vec<String> = listed.iter().flat_map(|(n, _)| ["-c".to_string(), format!("mcp_servers.{n}.enabled=false")]).collect();
    let checked: Vec<String> = with_model.iter().chain(off.iter()).cloned().collect();
    let again = parse_servers(&probe(exe, dir, home, &["mcp", "list", "--json"], &checked, &[], stopped)?)?;
    if let Some((n, _)) = again.iter().find(|(n, on)| *on || !listed.iter().any(|(l, _)| l == n)) {
        return Err(format!("its MCP server {n} couldn't be switched off"));
    }
    check_features(&probe(exe, dir, home, &["features", "list"], &checked, &[], stopped)?)?;
    check_tools(&probe(exe, dir, home, &["debug", "prompt-input"], &checked, &["x"], stopped)?)?;
    Ok(off)
}

/// The model names and their reasoning levels, captured in one pass over the local cache.
#[derive(Default)]
pub struct ModelCache {
    pub models: Vec<String>,
    efforts: std::collections::HashMap<String, Vec<String>>,
}

impl ModelCache {
    pub fn efforts(&self, model: &str) -> Vec<String> {
        self.efforts.get(model.trim()).cloned().unwrap_or_default()
    }

    fn from_files(files: impl IntoIterator<Item = String>) -> Self {
        let mut cache = Self::default();
        let mut listed = Vec::new();
        for text in files {
            let Ok(data) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else { continue; };
            for m in data["models"].as_array().into_iter().flatten().filter(|m| m["visibility"].as_str() == Some("list")) {
                let Some(slug) = m["slug"].as_str().filter(|s| valid_model(s)) else { continue; };
                listed.push((m["priority"].as_i64().unwrap_or(i64::MAX), slug.to_string()));
                cache.efforts.entry(slug.to_string()).or_insert_with(|| super::effort::ordered(entry_efforts(m)));
            }
        }
        listed.sort_by_key(|(p, _)| *p);
        let mut seen = std::collections::HashSet::new();
        cache.models = listed.into_iter().map(|(_, s)| s).filter(|s| seen.insert(s.clone())).collect();
        cache
    }

    #[cfg(feature = "test-support")]
    pub fn fixture(text: &str) -> Self {
        Self::from_files([text.into()])
    }
}

pub fn model_cache() -> ModelCache {
    let Some(home) = std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".codex")) else { return ModelCache::default(); };
    let Ok(dir) = std::fs::read_dir(&home) else { return ModelCache::default(); };
    ModelCache::from_files(dir.flatten().filter_map(|e| {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if !name.starts_with("models_cache") || !name.ends_with(".json") { return None; }
        std::fs::read_to_string(e.path()).ok()
    }))
}

/// The model ids in Codex's own order. Empty when there is no cache.
pub fn models() -> Vec<String> {
    model_cache().models
}

impl Codex {
    pub fn new(exe: &Path, model: &str, system: &str, first: &str) -> Codex {
        Codex { exe: exe.to_path_buf(), model: model.trim().to_string(), prompt: format!("{system}\n\n{first}"), pending: true, stop: None, sink: None, effort: None }
    }

    /// Run (and check) with `model_reasoning_effort` at this level; None sets none (Codex's
    /// own default for the model).
    pub fn with_effort(mut self, effort: Option<String>) -> Codex {
        self.effort = effort;
        self
    }

    /// End the run when `stop` is set.
    pub fn with_stop(mut self, stop: super::Stop) -> Codex {
        self.stop = Some(stop);
        self
    }
}

/// Codex's events (`codex exec --json`, one JSON object a line): its last message is the
/// answer, `turn.completed` carries the tokens, and a failed turn or a top-level error is the
/// failure. Items of type "error" are warnings (a setting it ignores) and are skipped.
///
/// Only a stream read whole counts: every line one whole event, and the last of them the
/// turn's end, after its answer. A line that doesn't parse, or a turn begun after the last end
/// (an unfinished turn), is no answer.
pub(crate) fn parse(out: &str) -> Result<(String, super::Usage), String> {
    let mut text: Option<String> = None;
    let mut usage = super::Usage::default();
    let mut failed: Option<String> = None;
    let mut completed = false;
    let mut last: Option<String> = None;
    // a turn was begun (so an empty answer is an unfinished or empty turn, not no output)
    let mut began = false;
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            return Err(if text.is_some() { "Codex's output ended in something that isn't one of its events: no answer is taken from it".into() } else { format!("Codex answered something unexpected: {}", super::short(out)) });
        };
        last = v["type"].as_str().map(str::to_string);
        match v["type"].as_str() {
            Some("item.completed") if v["item"]["type"] == "agent_message" => {
                text = v["item"]["text"].as_str().map(str::to_string);
                // the turn's end counts only after the message it ends
                completed = false;
            }
            // a turn begun anew isn't finished until its own end, and its answer is its own:
            // an earlier turn's message isn't carried into it (Astra 1.0.2 round 4, S2 #4)
            Some("turn.started") => {
                completed = false;
                text = None;
                began = true;
            }
            Some("turn.completed") => {
                completed = true;
                let u = &v["usage"];
                let cached = u["cached_input_tokens"].as_u64().unwrap_or(0);
                usage = super::Usage { input: u["input_tokens"].as_u64().unwrap_or(0).saturating_sub(cached), cached, output: u["output_tokens"].as_u64().unwrap_or(0), cost_usd: None };
            }
            Some("turn.failed") => failed = Some(v["error"]["message"].as_str().unwrap_or("failed").to_string()),
            Some("error") => failed = Some(v["message"].as_str().unwrap_or("failed").to_string()),
            _ => {}
        }
    }
    if let Some(why) = failed {
        return Err(format!("Codex: {}", super::short(&why)));
    }
    match text {
        Some(t) if completed && last.as_deref() == Some("turn.completed") => Ok((t, usage)),
        Some(_) => Err("Codex stopped before finishing its answer".into()),
        None if began && completed => Err("Codex's last turn ended without an answer".into()),
        None if began => Err("Codex stopped before finishing its answer".into()),
        None if out.trim().is_empty() => Err("Codex gave no answer. Is it signed in? Run codex login once.".into()),
        None => Err(format!("Codex answered something unexpected: {}", super::short(out))),
    }
}

/// Why Codex isn't started, when Sprawl runs as administrator: like Claude Code it comes from
/// your own folders and would run as administrator. The same switch allows both.
pub fn elevated_refusal(elevated: bool, allowed: bool) -> Option<&'static str> {
    (elevated && !allowed).then_some("Not as administrator: Codex, found in your own folders, would run as administrator. You can allow it in Settings > Scanning, or restart Sprawl normally.")
}

impl Codex {
    /// [`Chat::turn`], calling `tick` about every half second while Codex works.
    pub fn turn_with(&mut self, tick: &mut dyn FnMut()) -> Result<Turn, String> {
        if !self.pending {
            return Ok(Turn::default());
        }
        self.pending = false;
        // an elevation Windows can't confirm counts as elevated: the switch then has to allow it
        if let Some(why) = elevated_refusal(sprawl_core::elevation().unwrap_or(true), crate::ELEVATED_CLAUDE_CODE.load(std::sync::atomic::Ordering::Relaxed)) {
            return Err(why.into());
        }
        if crate::offline() {
            return Err(crate::OFFLINE_MSG.into());
        }
        // a folder of its own, and the check, before anything is sent; both folders go when
        // this returns, after the run (declared before it, so dropped after it ends)
        let dir = fresh("run").map_err(|e| format!("Codex isn't started: {e}"))?;
        let home = fresh("check").map_err(|e| format!("Codex isn't started: {e}"))?;
        let stop = self.stop.clone();
        let stopped = move || stop.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed));
        let off = verify(&self.exe, dir.path(), home.path(), &self.model, self.effort.as_deref(), &stopped).map_err(|e| {
            if e == super::STOPPED { e } else { format!("Codex isn't started, as it isn't a set-up Sprawl has checked: {e}") }
        })?;
        drop(home);
        // Stop pressed during the check: nothing is sent
        if stopped() {
            return Err(super::STOPPED.into());
        }
        log_request(&format!("codex exec ({})", self.exe.display()), &self.prompt);
        // and once more right before it starts
        if stopped() {
            return Err(super::STOPPED.into());
        }
        let mut cmd = Command::new(&self.exe);
        cmd.args(args(&self.model, dir.path(), &off, self.effort.as_deref())).current_dir(dir.path());
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        // in a job with everything it starts: Stop, the time limit and every return end them all
        // (0x0800_0000: CREATE_NO_WINDOW)
        if crate::offline() {
            return Err(crate::OFFLINE_MSG.into());
        }
        let mut run = super::contain::spawn(&mut cmd, 0x0800_0000).map_err(|e| format!("couldn't start Codex: {e}"))?;
        self.run_turn(&mut run, tick)
    }

    fn run_turn(&mut self, run: &mut super::contain::Contained, tick: &mut dyn FnMut()) -> Result<Turn, String> {
        let mut stdin = run.child.stdin.take().ok_or("no stdin")?;
        let prompt = self.prompt.clone();
        let stop_writer = self.stop.clone();
        // never waited for: a helper holding stdin without reading it can't keep this waiting;
        // nothing is sent once Stop is pressed
        std::thread::spawn(move || {
            if !stop_writer.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed)) {
                let _ = stdin.write_all(prompt.as_bytes());
            }
        });
        // kept as it comes (at most 16 MB): a helper process that outlives Codex and still holds
        // the pipe mustn't keep its answer from being read
        let mut stdout = run.child.stdout.take().ok_or("no stdout")?;
        let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        // set when the output was more than is kept, or couldn't be read: then it is no answer
        let cut = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (otx, orx) = std::sync::mpsc::channel::<()>();
        let (g2, c2) = (got.clone(), cut.clone());
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            loop {
                match std::io::Read::read(&mut stdout, &mut chunk) {
                    Ok(0) => break,
                    Ok(n) => match g2.lock() {
                        Ok(mut g) if g.len() + n <= 16 << 20 => g.extend_from_slice(&chunk[..n]),
                        _ => c2.store(true, std::sync::atomic::Ordering::Relaxed),
                    },
                    // a broken pipe once Codex is ended is the normal end
                    Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => break,
                    Err(_) => {
                        c2.store(true, std::sync::atomic::Ordering::Relaxed);
                        break;
                    }
                }
            }
            let _ = otx.send(());
        });
        // its log lines, read as they come so a full pipe can't stall it (the first 64 KB kept):
        // the "Error:" line says why when it refused to start (an option this version doesn't know)
        let mut stderr = run.child.stderr.take().ok_or("no stderr")?;
        let (etx, erx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            let (mut kept, mut chunk) = (Vec::new(), [0u8; 8192]);
            while let Ok(n) = std::io::Read::read(&mut stderr, &mut chunk) {
                if n == 0 {
                    break;
                }
                if kept.len() < 64 << 10 {
                    kept.extend_from_slice(&chunk[..n]);
                }
            }
            let s = String::from_utf8_lossy(&kept).into_owned();
            let _ = etx.send(s.lines().find(|l| l.starts_with("Error")).unwrap_or("").to_string());
        });
        let start = Instant::now();
        let status = loop {
            match run.child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if self.stop.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed)) => {
                    run.end();
                    return Err(super::STOPPED.into());
                }
                Ok(None) if start.elapsed() < Duration::from_secs(900) => {
                    run.stop_if_offline()?;
                    std::thread::sleep(Duration::from_millis(500));
                    tick();
                }
                _ => {
                    run.end();
                    return Err("Codex took longer than 15 minutes".into());
                }
            }
        };
        // Codex has ended: whatever it started ends now too, which closes the pipes they held, and
        // the reader then reaches the end of the output. Only that whole output is read for the
        // answer; a reader that doesn't finish in time is no answer.
        run.end();
        let waited = Instant::now();
        loop {
            if self.stop.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed)) {
                return Err(super::STOPPED.into());
            }
            match orx.recv_timeout(Duration::from_millis(100)) {
                Ok(()) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if waited.elapsed() < Duration::from_secs(10) => continue,
                Err(_) => return Err("Codex's output couldn't be read to its end: no answer is taken from it".into()),
            }
        }
        let out = got.lock().map(|g| String::from_utf8_lossy(&g).into_owned()).map_err(|_| "Codex's output couldn't be read".to_string())?;
        if cut.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("Codex's output was longer than Sprawl reads, or couldn't be read whole: no answer is taken from it".into());
        }
        let error_line = || erx.recv_timeout(Duration::from_secs(2)).ok().filter(|l| !l.is_empty());
        let (text, usage) = match parse(&out) {
            // an answer counts only with the turn's end and a clean exit
            Ok(_) if !status.success() => {
                return Err(match error_line() {
                    Some(l) => format!("Codex: {}", super::short(l.trim_start_matches("Error:").trim())),
                    None => format!("Codex stopped with an error ({status})"),
                });
            }
            Ok(r) => r,
            Err(e) => {
                return Err(match error_line() {
                    Some(l) if out.trim().is_empty() => format!("Codex: {}", super::short(l.trim_start_matches("Error:").trim())),
                    _ => e,
                });
            }
        };
        if let Some(s) = self.sink.as_mut() {
            s(&text);
        }
        // each new process gets the whole conversation
        self.prompt.push_str(&format!("\n\nYour answer:\n{text}"));
        Ok(Turn { text, usage, ..Turn::default() })
    }
}

impl Chat for Codex {
    fn turn(&mut self) -> Result<Turn, String> {
        self.turn_with(&mut || {})
    }

    fn turn_ticking(&mut self, tick: &mut dyn FnMut()) -> Result<Turn, String> {
        self.turn_with(tick)
    }

    fn answer(&mut self, _: Vec<(String, String, bool)>) {}

    fn stream_to(&mut self, sink: Option<super::Sink>) {
        self.sink = sink;
    }

    fn say(&mut self, text: &str) {
        self.prompt.push_str(&format!("\n\nThe user:\n{text}"));
        self.pending = true;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn going_offline_ends_a_running_turn() {
        let mut chat = super::Codex::new(std::path::Path::new("unused"), "", "", "");
        super::super::contain::assert_turn_stops_when_offline(|run, tick| chat.run_turn(run, tick));
    }

    #[test]
    fn going_offline_ends_a_codex_probe() {
        use std::process::{Command, Stdio};
        let sys = crate::clean::system_dir().unwrap();
        let mut cmd = Command::new(sys.join("cmd.exe"));
        cmd.args(["/d", "/c", "ping", "-n", "4", "127.0.0.1", ">nul"])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut run = super::super::contain::spawn(&mut cmd, 0x0800_0000).unwrap();
        crate::TEST_OFFLINE.set(Some(false));
        let result = super::probe_output(&mut run, &|| {
            crate::TEST_OFFLINE.set(Some(true));
            false
        });
        crate::TEST_OFFLINE.set(None);
        assert_eq!(result.unwrap_err(), crate::OFFLINE_MSG);
        assert!(!run.child.try_wait().unwrap().unwrap().success());
    }

    #[test]
    fn as_administrator_only_when_allowed() {
        assert!(super::elevated_refusal(true, false).is_some_and(|w| w.contains("Settings > Scanning")));
        assert_eq!(super::elevated_refusal(true, true), None);
        assert_eq!(super::elevated_refusal(false, false), None);
    }

    #[test]
    fn nothing_to_act_with() {
        let dir = std::path::Path::new(r"C:\x\codex");
        let a = super::args("gpt-6-luna", dir, &["-c".into(), "mcp_servers.node_repl.enabled=false".into()], None);
        assert!(a.windows(2).any(|w| w[0] == "-c" && w[1] == "mcp_servers.node_repl.enabled=false"), "the servers the check found are switched off");
        let after = |flag: &str| a[a.iter().position(|x| x == flag).unwrap() + 1].clone();
        assert_eq!(a[0], "exec");
        assert_eq!(after("--sandbox"), "read-only");
        assert_eq!(after("-C"), r"C:\x\codex");
        assert_eq!(after("-m"), "gpt-6-luna");
        assert_eq!(a.last().unwrap(), "-", "the prompt comes on stdin");
        for flag in ["--ephemeral", "--ignore-user-config", "--ignore-rules", "--skip-git-repo-check", "--json"] {
            assert!(a.contains(&flag.to_string()), "{flag}");
        }
        for c in ["approval_policy=\"never\"", "web_search=\"disabled\""] {
            assert!(a.contains(&c.to_string()), "{c}");
        }
        for f in ["shell_tool", "unified_exec", "code_mode_host", "apps", "plugins", "computer_use", "hooks"] {
            assert!(a.windows(2).any(|w| w[0] == "--disable" && w[1] == f), "{f} is off");
        }
        assert!(!a.iter().any(|x| x.contains("dangerously")));
        assert!(!super::args("--dangerously-bypass-approvals-and-sandbox", dir, &[], None).contains(&"-m".to_string()), "a model name can't be a flag");
        assert!(!super::args("", dir, &[], None).contains(&"-m".to_string()), "no model: Codex picks its default");
    }

    #[test]
    fn only_a_checked_codex_starts() {
        // Astra 1.0.2 S5 #1: servers by name, features off, tools within the checked set
        assert_eq!(super::parse_servers("[]\n").unwrap(), vec![]);
        assert!(super::parse_servers("").is_err(), "no output isn't an empty list");
        assert_eq!(super::parse_servers(r#"[{"name":"node_repl","enabled":true},{"name":"x-y_1","enabled":false}]"#).unwrap(), vec![("node_repl".to_string(), true), ("x-y_1".to_string(), false)]);
        assert!(super::parse_servers(r#"[{"name":"a.b","enabled":true}]"#).is_err(), "a name a setting can't address");
        assert!(super::parse_servers(r#"[{"name":"a","enabled":"yes"}]"#).is_err());
        assert!(super::parse_servers("WARNING: something").is_err());
        let all_off: String = super::OFF.iter().map(|f| format!("{f:<40} stable  {}\n", if super::STAYS_ON.contains(f) { "true" } else { "false" })).collect();
        assert!(super::check_features(&all_off).is_ok());
        assert!(super::check_features(&all_off.replace("shell_tool                               stable  false", "shell_tool                               stable  true")).unwrap_err().contains("shell_tool"));
        assert!(super::check_features(&all_off.replace("hooks", "hooks_renamed")).unwrap_err().contains("doesn't list"));
        let tools = |extra: &str| format!(r#"[{{"type":"additional_tools","tools":[{{"type":"namespace","name":"functions","tools":[{{"type":"custom","name":"exec"}},{{"type":"function","name":"wait"}}{extra}]}}]}},{{"type":"message","role":"user","content":[]}}]"#);
        assert!(super::check_tools(&tools("")).is_ok());
        assert!(super::check_tools(&tools(r#",{"type":"function","name":"shell"}"#)).unwrap_err().contains("functions.shell"));
        assert!(super::check_tools(r#"[{"type":"additional_tools","tools":[{"type":"namespace","name":"mcp__node_repl","tools":[]}]}]"#).is_err(), "an MCP server's tools");
        assert!(super::check_tools(r#"[{"type":"additional_tools","tools":[{"type":"function","name":"functions","tools":[]}]}]"#).is_err(), "only namespaces");
        assert!(super::check_tools("not json").is_err());
        assert!(super::check_tools("[]").is_err(), "no tool list at all isn't the format checked");
        assert!(super::check_tools(r#"[{"type":"message","role":"user","content":[]}]"#).is_err(), "messages only: no tool list seen");
        assert!(super::check_tools(r#"[{"type":"tool_list_v2","items":[{"name":"shell"}]}]"#).is_err(), "an item of a kind not checked");
        assert!(super::check_tools(r#"[{"type":"additional_tools"}]"#).is_err(), "a tool list without its tools");
        assert!(super::check_tools(r#"[{"type":"message","role":"user","content":[],"tools":[]}]"#).is_err());
        assert_eq!(super::model_setting("gpt-6-luna"), vec!["-c".to_string(), "model=\"gpt-6-luna\"".to_string()]);
        assert!(super::model_setting("--x").is_empty() && super::model_setting("").is_empty());
    }

    /// The Codex installed here passes the check (sends nothing; run by hand with --ignored).
    #[test]
    #[ignore]
    fn the_installed_codex_is_checked() {
        let exe = crate::config::Detected::probe().codex.expect("no Codex here");
        let dir = super::fresh("run").unwrap();
        let home = super::fresh("check").unwrap();
        let off = super::verify(&exe, dir.path(), home.path(), "", None, &|| false);
        assert_eq!(super::verify(&exe, dir.path(), home.path(), "", None, &|| true).unwrap_err(), super::super::STOPPED, "Stop ends the check");
        eprintln!("{exe:?}: {off:?}");
        assert!(off.is_ok());
        // a model and a level it lists: the same checked set
        let model = super::models().into_iter().next().expect("no models in Codex's cache");
        let level = super::efforts(&model).into_iter().next_back().expect("no levels for it");
        let with = super::verify(&exe, dir.path(), home.path(), &model, Some(&level), &|| false);
        eprintln!("{model} at {level}: {with:?}");
        assert!(with.is_ok());
    }

    #[test]
    fn parses_exec_events() {
        let out = r#"{"type":"thread.started","thread_id":"t"}
{"type":"item.completed","item":{"id":"item_0","type":"error","message":"Codex is ignoring 1 unrecognized configuration setting."}}
{"type":"turn.started"}
{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"Looking."}}
{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"ready"}}
{"type":"turn.completed","usage":{"input_tokens":11611,"cached_input_tokens":611,"output_tokens":5}}"#;
        let (text, usage) = super::parse(out).unwrap();
        assert_eq!(text, "ready", "the last message is the answer; error items are warnings");
        assert_eq!((usage.input, usage.cached, usage.output), (11000, 611, 5));
        assert!(super::parse(r#"{"type":"turn.failed","error":{"message":"not signed in"}}"#).unwrap_err().contains("not signed in"));
        assert!(super::parse("").unwrap_err().contains("codex login"));
        assert!(super::parse("garbage").is_err());
        // the turn's end before the last message doesn't end that message (Astra 1.0.2 re-review S2 #4)
        assert!(super::parse(concat!(r#"{"type":"turn.completed","usage":{}}"#, "\n", r#"{"type":"item.completed","item":{"type":"agent_message","text":"late"}}"#)).unwrap_err().contains("before finishing"));
        // an answer without the turn's end is not an answer
        assert!(super::parse(r#"{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"half"}}"#).unwrap_err().contains("before finishing"));
        // only a stream read whole (Astra 1.0.2 round 3, S2 #4): a malformed tail, or a turn
        // begun after the last end, is no answer
        assert!(super::parse(&format!("{out}\n{{\"type\":\"item.compl")).unwrap_err().contains("isn't one of its events"));
        assert!(super::parse(&format!("{out}\n{{\"type\":\"turn.started\"}}")).unwrap_err().contains("before finishing"));
        assert!(super::parse(&format!("{out}\n{{\"type\":\"turn.started\"}}\n{{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":\"x\"}}}}")).unwrap_err().contains("before finishing"));
        assert!(super::parse(&format!("{out}\n{{\"type\":\"thread.closed\"}}")).unwrap_err().contains("before finishing"), "the last event must be the turn's end");
        // round 4: a later turn that completes without a message of its own doesn't return
        // the earlier turn's answer (with the later turn's usage)
        let e = super::parse(&format!("{out}\n{{\"type\":\"turn.started\"}}\n{{\"type\":\"turn.completed\",\"usage\":{{}}}}")).unwrap_err();
        assert!(e.contains("without an answer"), "{e}");
    }

    #[test]
    fn lists_the_models_codex_lists() {
        let cache = r#"{"models":[{"slug":"b-model","visibility":"list","priority":2},{"slug":"hidden","visibility":"hide","priority":0},{"slug":"a-model","visibility":"list","priority":1},{"slug":"bad name","visibility":"list","priority":3}]}"#;
        assert_eq!(super::ModelCache::from_files([cache.into()]).models, ["a-model", "b-model"]);
        assert!(super::ModelCache::from_files(["not json".into()]).models.is_empty());
    }

    /// The levels come from the model's entry in Codex's cache, without `ultra`; the level
    /// goes to the run and to every check as `-c model_reasoning_effort="..."`.
    #[test]
    fn effort_from_the_cache_into_the_args() {
        let cache = r#"{"models":[{"slug":"gpt-6.2-sol","visibility":"list","supported_reasoning_levels":[{"effort":"low"},{"effort":"high"},{"effort":"max"},{"effort":"ultra"}]},{"slug":"hidden","visibility":"hide","supported_reasoning_levels":[{"effort":"low"}]},{"slug":"plain","visibility":"list"}]}"#;
        assert_eq!(super::parse_efforts(cache, "gpt-6.2-sol").unwrap(), ["low", "high", "max"]);
        assert!(super::parse_efforts(cache, "hidden").is_none());
        assert!(super::parse_efforts(cache, "plain").unwrap().is_empty());
        assert!(super::parse_efforts(cache, "other").is_none() && super::parse_efforts("x", "plain").is_none());
        let dir = std::path::Path::new(r"C:\run");
        let a = super::args("gpt-6.2-sol", dir, &[], Some("high"));
        let i = a.iter().position(|x| x == "model_reasoning_effort=\"high\"").expect("the effort setting");
        assert_eq!(a[i - 1], "-c");
        assert!(i < a.iter().position(|x| x == "-").unwrap(), "before the prompt marker");
        for bad in [None, Some(""), Some("ultra"), Some("x\" -c y=\"z"), Some("HIGH")] {
            assert!(!super::args("m", dir, &[], bad).iter().any(|x| x.starts_with("model_reasoning_effort")), "{bad:?}");
        }
        assert_eq!(super::effort_setting(Some("max")), vec!["-c".to_string(), "model_reasoning_effort=\"max\"".to_string()]);
    }
}
