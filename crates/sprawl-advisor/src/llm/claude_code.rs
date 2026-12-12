//! The user's own Claude Code: `claude -p` with its login, no key needed. With an MCP config
//! (`with_mcp`) it gets Sprawl's own server and nothing else; without, it answers from the text.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{log_request, Chat, Turn};

pub struct ClaudeCode {
    exe: PathBuf,
    model: String,
    /// An MCP config with Sprawl's server alone: its tools are the only ones allowed.
    mcp: Option<PathBuf>,
    /// Everything so far: the instructions, the report and the conversation as text.
    prompt: String,
    /// There is something new to answer.
    pending: bool,
    /// Set by the user's Stop: the process tree is ended.
    stop: Option<super::Stop>,
    /// Text as it is written (`--output-format stream-json`).
    sink: Option<super::Sink>,
    /// `--effort`, when the model takes one ([`super::effort::pick`]).
    effort: Option<String>,
}

/// Arguments for `claude`: print mode, JSON out, and nothing it could act with. No built-in tools,
/// no MCP servers, the user's and project's settings files (their hooks and allow rules) not
/// loaded, and anything that would ask for permission denied. It reads the prompt and answers.
/// With `mcp`, only Sprawl's own server (read-only tools) is loaded and allowed.
/// With `effort`, `--effort <level>` (a plain lowercase word only).
pub(crate) fn args(model: &str, mcp: Option<&Path>, effort: Option<&str>) -> Vec<String> {
    // no transcript of the scan saved under ~/.claude, no slash commands or skills
    let mut a: Vec<String> = ["-p", "--output-format", "json", "--tools", "", "--strict-mcp-config", "--restricted", "--permission-prompts", "none", "--no-session-persistence", "--disable-slash-commands"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if let Some(cfg) = mcp {
        a.push("--mcp-config".into());
        a.push(cfg.display().to_string());
        a.push("--allowedTools".into());
        a.push("mcp__sprawl".into());
    }
    if valid_model(model) {
        a.push("--model".into());
        a.push(model.into());
    }
    if let Some(e) = effort.filter(|e| !e.is_empty() && e.bytes().all(|b| b.is_ascii_lowercase())) {
        a.push("--effort".into());
        a.push(e.into());
    }
    a
}

pub(super) fn valid_model(model: &str) -> bool {
    !model.is_empty() && !model.starts_with('-') && model.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

/// A new, empty folder to run it in, so no CLAUDE.md or settings are picked up: an
/// [`sprawl_core::local::OwnedDir`] made for this turn alone and held until it ends, as Codex's
/// (Fable AI review P3-1). Each folder from AppData down (`Sprawl`, `advisor`, `claude-code`)
/// is opened, or made, through its parent's handle as itself (a link on the way is refused).
fn workdir() -> Result<sprawl_core::local::OwnedDir, String> {
    let appdata = std::env::var_os("APPDATA").ok_or("this account's AppData folder isn't known")?;
    let mut held = sprawl_core::local::directory(Path::new(&appdata)).map_err(|e| format!("its AppData folder isn't a plain local folder ({e})"))?;
    for name in ["Sprawl", "advisor", "claude-code"] {
        held = held.child(name, true).map_err(|e| format!("couldn't make its {name} folder ({e})"))?;
    }
    let at = held.path.display().to_string();
    sprawl_core::local::OwnedDir::create_under(held, "turn").map_err(|e| format!("couldn't make a folder for Claude Code in {at} ({e})"))
}

/// The most of Claude Code's output read for one turn.
const MAX_OUTPUT: u64 = 16 << 20;
const OUTPUT_TOO_LONG: &str = "Claude Code wrote more than 16 MB: no answer was taken from it";

impl ClaudeCode {
    pub fn new(exe: &Path, model: &str, system: &str, first: &str) -> ClaudeCode {
        ClaudeCode { exe: exe.to_path_buf(), model: model.trim().to_string(), mcp: None, prompt: format!("{system}\n\n{first}"), pending: true, stop: None, sink: None, effort: None }
    }

    /// Run with `--effort <level>`; None passes none (Claude Code's own default).
    pub fn with_effort(mut self, effort: Option<String>) -> ClaudeCode {
        self.effort = effort;
        self
    }

    /// End the run when `stop` is set.
    pub fn with_stop(mut self, stop: super::Stop) -> ClaudeCode {
        self.stop = Some(stop);
        self
    }

    /// Give it Sprawl's tools through the MCP config at `cfg` (and nothing else).
    pub fn with_mcp(mut self, cfg: &Path) -> ClaudeCode {
        self.mcp = Some(cfg.to_path_buf());
        self
    }
}

/// What a print-mode run used: its tokens and the cost it reports.
pub(crate) fn usage_of(out: &str) -> super::Usage {
    let v: Value = serde_json::from_str(out.trim()).unwrap_or(Value::Null);
    let u = &v["usage"];
    super::Usage {
        input: u["input_tokens"].as_u64().unwrap_or(0) + u["cache_creation_input_tokens"].as_u64().unwrap_or(0),
        cached: u["cache_read_input_tokens"].as_u64().unwrap_or(0),
        output: u["output_tokens"].as_u64().unwrap_or(0),
        cost_usd: v["total_cost_usd"].as_f64(),
    }
}

/// Parse `claude -p --output-format json` output: `{"type":"result","result":"...","is_error":false}`.
pub(crate) fn parse(out: &str) -> Result<String, String> {
    let v: Value = serde_json::from_str(out.trim()).map_err(|_| format!("Claude Code answered something unexpected: {}", super::short(out)))?;
    if v["is_error"].as_bool() == Some(true) {
        return Err(format!("Claude Code: {}", v["result"].as_str().unwrap_or("failed")));
    }
    v["result"].as_str().map(str::to_string).ok_or_else(|| "Claude Code gave no result".into())
}

/// Why Claude Code isn't started, when Sprawl runs as administrator: it comes from your own
/// folders (PATH, `.local\bin`) and would run, with whatever it loads, as administrator.
pub fn elevated_refusal(elevated: bool, allowed: bool) -> Option<&'static str> {
    (elevated && !allowed).then_some("Not as administrator: Claude Code, found through your PATH, would run as administrator. You can allow it in Settings > Scanning, or restart Sprawl normally.")
}

impl ClaudeCode {
    /// [`Chat::turn`], calling `tick` about every half second while Claude Code works.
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
        log_request(&format!("claude -p ({})", self.exe.display()), &self.prompt);
        // Rust escapes arguments for a .cmd shim itself; the prompt goes on stdin
        let mut cmd = Command::new(&self.exe);
        let mut a = args(&self.model, self.mcp.as_deref(), self.effort.as_deref());
        let streaming = self.sink.is_some();
        if streaming {
            // the same run, its events line by line: text arrives as it is written
            if let Some(i) = a.iter().position(|x| x == "json") {
                a[i] = "stream-json".into();
            }
            a.extend(["--include-partial-messages".to_string(), "--verbose".to_string()]);
        }
        let wd = workdir()?;
        cmd.args(a).current_dir(wd.path());
        // stderr isn't read: a full pipe would stall it
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        // in a job with everything it starts (a .cmd shim starts node): Stop, the time limit and
        // every return end them all (0x0800_0000: CREATE_NO_WINDOW)
        if crate::offline() {
            return Err(crate::OFFLINE_MSG.into());
        }
        if self.stop.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed)) {
            return Err(super::STOPPED.into());
        }
        let mut run = super::contain::spawn(&mut cmd, 0x0800_0000).map_err(|e| format!("couldn't start Claude Code: {e}"))?;
        self.run_turn(&mut run, tick)
    }

    fn run_turn(&mut self, run: &mut super::contain::Contained, tick: &mut dyn FnMut()) -> Result<Turn, String> {
        let streaming = self.sink.is_some();
        let mut stdin = run.child.stdin.take().ok_or("no stdin")?;
        let prompt = self.prompt.clone();
        // never waited for: a helper holding stdin without reading it can't keep this waiting
        std::thread::spawn(move || {
            let _ = stdin.write_all(prompt.as_bytes());
        });
        let stdout = run.child.stdout.take().ok_or("no stdout")?;
        let (otx, orx) = std::sync::mpsc::channel::<Option<String>>();
        // set when it wrote more than is kept (16 MB, as Codex; Fable AI review P3-3): no answer
        let cut = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let c2 = cut.clone();
        std::thread::spawn(move || {
            // each line as it comes, then None at the end
            let mut r = std::io::BufReader::new(std::io::Read::take(stdout, MAX_OUTPUT + 1));
            let mut total = 0u64;
            loop {
                let mut line = String::new();
                match std::io::BufRead::read_line(&mut r, &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        total += n as u64;
                        if total > MAX_OUTPUT {
                            c2.store(true, std::sync::atomic::Ordering::Relaxed);
                            break;
                        }
                        if otx.send(Some(line)).is_err() {
                            return;
                        }
                    }
                }
            }
            let _ = otx.send(None);
        });
        let mut out = String::new();
        let mut written = String::new();
        let mut finished = false;
        let take = |line: String, out: &mut String, written: &mut String, sink: &mut Option<super::Sink>| {
            if !streaming {
                out.push_str(&line);
                return;
            }
            let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return };
            match v["type"].as_str() {
                Some("stream_event") if v["event"]["delta"]["type"] == "text_delta" => {
                    written.push_str(v["event"]["delta"]["text"].as_str().unwrap_or(""));
                    if let Some(s) = sink.as_mut() {
                        s(written);
                    }
                }
                // a new message starts a new text (the turn's text so far)
                Some("stream_event") if v["event"]["type"] == "message_start" => written.clear(),
                Some("result") => *out = line,
                _ => {}
            }
        };
        let start = Instant::now();
        loop {
            while let Ok(m) = orx.try_recv() {
                match m {
                    Some(l) => take(l, &mut out, &mut written, &mut self.sink),
                    None => finished = true,
                }
            }
            if cut.load(std::sync::atomic::Ordering::Relaxed) {
                run.end();
                return Err(OUTPUT_TOO_LONG.into());
            }
            match run.child.try_wait() {
                Ok(Some(_)) => break,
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
                    return Err("Claude Code took longer than 15 minutes".into());
                }
            }
        }
        // the rest of the output; a grandchild still holding the pipe mustn't keep this waiting
        let deadline = Instant::now() + Duration::from_secs(30);
        if !finished {
            loop {
                run.stop_if_offline()?;
                let remaining = deadline.saturating_duration_since(Instant::now());
                match orx.recv_timeout(remaining.min(super::contain::OFFLINE_POLL_INTERVAL)) {
                    Ok(Some(l)) => take(l, &mut out, &mut written, &mut self.sink),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => continue,
                    _ => break,
                }
            }
        }
        // whatever it started ends now
        run.end();
        if cut.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(OUTPUT_TOO_LONG.into());
        }
        let text = parse(&out)?;
        // each new process gets the whole conversation
        self.prompt.push_str(&format!("\n\nYour answer:\n{text}"));
        Ok(Turn { text, usage: usage_of(&out), ..Turn::default() })
    }
}

impl Chat for ClaudeCode {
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
        let mut chat = super::ClaudeCode::new(std::path::Path::new("unused"), "", "", "");
        super::super::contain::assert_turn_stops_when_offline(|run, tick| chat.run_turn(run, tick));
    }

    /// As administrator Claude Code runs only when the user allowed it; not elevated, always.
    #[test]
    fn elevated_only_when_allowed() {
        assert!(super::elevated_refusal(true, false).is_some_and(|w| w.contains("Settings > Scanning")));
        assert_eq!(super::elevated_refusal(true, true), None);
        assert_eq!(super::elevated_refusal(false, false), None);
        assert!(!crate::ELEVATED_CLAUDE_CODE.load(std::sync::atomic::Ordering::Relaxed), "off until the app says so");
    }

    #[test]
    fn nothing_to_act_with() {
        let a = super::args("claude-opus-5-5", None, None);
        assert!(!a.contains(&"--mcp-config".to_string()));
        let m = super::args("claude-opus-5-5", Some(std::path::Path::new(r"C:\x\mcp.json")), None);
        assert_eq!(m[m.iter().position(|x| x == "--allowedTools").unwrap() + 1], "mcp__sprawl", "only Sprawl's tools");
        assert!(m.contains(&"--strict-mcp-config".to_string()));
        let i = a.iter().position(|x| x == "--tools").unwrap();
        assert_eq!(a[i + 1], "", "no built-in tools");
        for flag in ["--strict-mcp-config", "--restricted", "-p", "--no-session-persistence", "--disable-slash-commands"] {
            assert!(a.contains(&flag.to_string()), "{flag}");
        }
        assert_eq!(a[a.iter().position(|x| x == "--permission-prompts").unwrap() + 1], "none");
        assert!(!super::args("--dangerously-skip-permissions", None, None).contains(&"--model".to_string()), "a model name can't be a flag");
    }

    /// `--effort <level>` (as `claude --help` documents it), only for a level the model takes.
    #[test]
    fn effort_flag() {
        use crate::config::{AiConfig, Provider};
        let mut cfg = AiConfig { provider: Provider::ClaudeCode, ..AiConfig::default() };
        assert!(!super::args("claude-haiku-5-5", None, crate::llm::effort::pick(&cfg, "claude-haiku-5-5").as_deref()).contains(&"--effort".to_string()), "nothing picked: Claude Code's default");
        cfg.efforts.insert("claude-haiku-5-5".into(), "low".into());
        let a = super::args("claude-haiku-5-5", None, crate::llm::effort::pick(&cfg, "claude-haiku-5-5").as_deref());
        assert_eq!(a[a.iter().position(|x| x == "--effort").unwrap() + 1], "low");
        cfg.efforts.insert("claude-sonnet-4-6".into(), "xhigh".into());
        assert!(!super::args("claude-sonnet-4-6", None, crate::llm::effort::pick(&cfg, "claude-sonnet-4-6").as_deref()).contains(&"--effort".to_string()), "Sonnet 4.6 has no xhigh");
        assert!(!super::args("m", None, Some("--x")).contains(&"--effort".to_string()), "a level can't be a flag");
    }

    /// Each flag Sprawl relies on is one the installed `claude` lists in its help (Fable AI
    /// review P3-2; the audit's AI-12): `--restricted` and `--permission-prompts none` carry the
    /// claim that settings files and hooks aren't loaded. Run by hand where Claude Code is.
    #[test]
    #[ignore]
    fn the_installed_claude_code_knows_the_flags() {
        let exe = crate::config::Detected::probe().claude_code.expect("no Claude Code here");
        let out = std::process::Command::new(&exe).arg("--help").output().expect("claude --help");
        let help = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
        let a = super::args("m", Some(std::path::Path::new("mcp.json")), Some("low"));
        let missing: Vec<&String> = a.iter().filter(|f| f.starts_with("--")).filter(|f| !help.contains(f.as_str())).collect();
        eprintln!("{exe:?}");
        assert!(missing.is_empty(), "not in `claude --help`: {missing:?}");
    }

    #[test]
    fn parses_print_mode_output() {
        assert_eq!(super::parse(r#"{"type":"result","is_error":false,"result":"hello"}"#).unwrap(), "hello");
        assert!(super::parse(r#"{"type":"result","is_error":true,"result":"not logged in"}"#).is_err());
        assert!(super::parse("garbage").is_err());
    }
}
