//! The command line of 1.0.16 that 2.0 still gets: the scheduled alert task runs
//! `sprawl.exe --check` every four hours, Claude Code and Codex configs run `sprawl.exe --mcp`,
//! Windows' Apps list runs `--uninstall`, and Setup, the updater and "Always run as
//! administrator" start copies with `--from-setup`, `--resume-update`, `--remove-per-user`,
//! `--elevated-restart`, `--advisor`, `--tick` and `--ticks-left`. [`route`] sorts a command
//! line the way 1.0.16's `main` and `args` did; [`run_headless`] answers the ones that must
//! never open a window. Nothing here touches the profile, the registry, a task or the network.
//!
//! Flags the install batch will own (`--uninstall`, `--remove-per-user`) only do something safe
//! here: nothing, quietly. `--resume-update <version>` opens the window, which takes the
//! hand-off (`update_apply::resume_request`) and installs that version.

use std::ffi::OsString;
use std::io::{BufRead, Read, Write};

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    /// `--check` (first): the scheduled alert task. Exits 0 with no window, no notice, no output.
    Check,
    /// `--mcp` (first): an MCP client's stdio server. Answers with the 2.1 error and exits.
    Mcp,
    /// `--migrate-alert-task` (first): a no-op in 1.0.16 too.
    MigrateAlertTask,
    /// `--uninstall [/S]` (first): Settings > Apps. Nothing is removed in 2.0 yet.
    Uninstall { silent: bool },
    /// `--remove-per-user` (anywhere): the helper that removes the per-user copy. Nothing yet.
    RemovePerUser,
    /// Anything else opens the window. These are what is left for the normal parser, with the
    /// 1.0.16 flags that carry no meaning here taken out (`--from-setup`, `--elevated-restart`,
    /// `--advisor`, `--tick <path>`, `--ticks-left <n>`). An elevated copy's hand-off,
    /// `--resume-update <version>` (anywhere), is kept with its version for the window.
    Open(Vec<OsString>),
}

/// What `--uninstall` says (to stderr; with no `/S` also in a box): nothing was removed.
pub const UNINSTALL_NOTE: &str = "Sprawl 2.0 can't uninstall itself yet. Nothing was removed.";

/// Sorts `args` (the command line without the program name) as 1.0.16 did. A picture run
/// (`--screenshot`) is never routed: 1.0.16 skipped these too when it was given one.
pub fn route(args: &[OsString]) -> Route {
    let text: Vec<&str> = args.iter().map(|a| a.to_str().unwrap_or("")).collect();
    if text.contains(&"--screenshot") {
        return Route::Open(args.to_vec());
    }
    match text.first().copied() {
        Some("--mcp") => return Route::Mcp,
        Some("--check") => return Route::Check,
        Some("--migrate-alert-task") => return Route::MigrateAlertTask,
        Some("--uninstall") => return Route::Uninstall { silent: text.contains(&"/S") },
        _ => {}
    }
    if text.contains(&"--remove-per-user") {
        return Route::RemovePerUser;
    }
    let mut rest = Vec::new();
    let mut it = args.iter().zip(&text);
    while let Some((arg, t)) = it.next() {
        match *t {
            "--from-setup" | "--elevated-restart" | "--advisor" => {}
            "--tick" | "--ticks-left" => {
                it.next();
            }
            // the hand-off and its version stay together, whatever the version looks like
            "--resume-update" => {
                rest.push(arg.clone());
                if let Some((version, _)) = it.next() {
                    rest.push(version.clone());
                }
            }
            _ => rest.push(arg.clone()),
        }
    }
    Route::Open(rest)
}

/// Answers a route that never opens a window, and says the exit code; `None` for [`Route::Open`].
/// `input` and `output` are stdin and stdout: only `--mcp` reads or writes them, and what it
/// writes is protocol messages and nothing else.
pub fn run_headless(route: &Route, input: impl BufRead, output: impl Write) -> Option<i32> {
    match route {
        Route::Open(_) => None,
        Route::Check | Route::MigrateAlertTask | Route::RemovePerUser => Some(0),
        Route::Uninstall { .. } => Some(1),
        Route::Mcp => {
            serve_unavailable(input, output);
            Some(0)
        }
    }
}

/// The longest line read; a longer one is answered as a parse error and ends the session.
const LINE_LIMIT: u64 = 4 << 20;
/// JSON-RPC's range for errors a server defines.
const ERROR_CODE: i64 = -32000;

fn error(id: &serde_json::Value, code: i64, message: &str) -> String {
    serde_json::json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}).to_string()
}

/// The MCP server of 2.0: one newline-delimited JSON-RPC message per line, as 1.0.16 read them.
/// Every request (it has an id) is answered with an error that says [`crate::later::MCP`];
/// notifications get no answer. It ends when the client closes stdin, sends `shutdown` or
/// `exit`, or has been told no to `initialize` (a client that cannot initialize goes away).
fn serve_unavailable(mut input: impl BufRead, mut output: impl Write) {
    let mut line = Vec::new();
    loop {
        line.clear();
        let got = (&mut input).take(LINE_LIMIT + 1).read_until(b'\n', &mut line);
        if !matches!(got, Ok(n) if n > 0) {
            return;
        }
        if line.len() as u64 > LINE_LIMIT {
            let _ = writeln!(output, "{}", error(&serde_json::Value::Null, -32700, "parse error"));
            let _ = output.flush();
            return;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let reply = match serde_json::from_slice::<serde_json::Value>(&line) {
            Err(_) => Some(error(&serde_json::Value::Null, -32700, "parse error")),
            Ok(msg) if !msg.is_object() => Some(error(&serde_json::Value::Null, -32600, "invalid request")),
            Ok(msg) => {
                if matches!(msg["method"].as_str(), Some("shutdown" | "exit")) {
                    if let Some(id) = msg.get("id") {
                        let _ = writeln!(output, "{}", serde_json::json!({"jsonrpc": "2.0", "id": id, "result": null}));
                        let _ = output.flush();
                    }
                    return;
                }
                let initialize = msg["method"].as_str() == Some("initialize");
                let answer = msg.get("id").filter(|id| !id.is_null()).map(|id| error(id, ERROR_CODE, crate::later::MCP));
                if let (true, Some(answer)) = (initialize, &answer) {
                    let _ = writeln!(output, "{answer}");
                    let _ = output.flush();
                    return;
                }
                answer
            }
        };
        if let Some(reply) = reply {
            if writeln!(output, "{reply}").and_then(|_| output.flush()).is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn words(line: &[&str]) -> Vec<OsString> {
        line.iter().map(OsString::from).collect()
    }

    fn routed(line: &[&str]) -> Route {
        route(&words(line))
    }

    /// Runs `route` headless on `stdin`, and gives the exit code and what reached stdout.
    fn headless(route: &Route, stdin: &str) -> (Option<i32>, String) {
        let mut out = Vec::new();
        let code = run_headless(route, stdin.as_bytes(), &mut out);
        (code, String::from_utf8(out).unwrap())
    }

    #[test]
    fn every_1_0_16_flag_is_routed_as_its_main_and_args_did() {
        assert_eq!(routed(&["--check"]), Route::Check);
        assert_eq!(routed(&["--mcp"]), Route::Mcp);
        assert_eq!(routed(&["--mcp", "--tree", "a.snap", "--out", "b"]), Route::Mcp);
        assert_eq!(routed(&["--migrate-alert-task"]), Route::MigrateAlertTask);
        assert_eq!(routed(&["--uninstall"]), Route::Uninstall { silent: false });
        assert_eq!(routed(&["--uninstall", "/S"]), Route::Uninstall { silent: true });
        // the hand-off opens the window, which installs that version (update_apply)
        assert_eq!(routed(&["--resume-update", "2.0.0"]), Route::Open(words(&["--resume-update", "2.0.0"])));
        assert_eq!(routed(&["--from-setup", "--resume-update", "2.0.0"]), Route::Open(words(&["--resume-update", "2.0.0"])));
        assert_eq!(routed(&["--resume-update", "--from-setup"]), Route::Open(words(&["--resume-update", "--from-setup"])), "its value is never read as a flag");
        assert_eq!(headless(&routed(&["--resume-update", "2.0.0"]), "").0, None, "not headless: a window opens");
        assert_eq!(routed(&["--remove-per-user"]), Route::RemovePerUser);
        // the first-argument flags are the first argument only, as in 1.0.16
        assert_eq!(routed(&["C:\\Data", "--check"]), Route::Open(words(&["C:\\Data", "--check"])));
        // a picture run is never hijacked
        assert_eq!(routed(&["--check", "--screenshot", "a.png"]), Route::Open(words(&["--check", "--screenshot", "a.png"])));
        assert_eq!(routed(&["--advisor", "ticks", "--screenshot", "a.png"]), Route::Open(words(&["--advisor", "ticks", "--screenshot", "a.png"])));
    }

    #[test]
    fn flags_that_only_start_a_window_are_dropped_with_their_values() {
        assert_eq!(routed(&["--from-setup"]), Route::Open(Vec::new()));
        assert_eq!(routed(&["--elevated-restart", "D:\\Games", "E:\\"]), Route::Open(words(&["D:\\Games", "E:\\"])));
        assert_eq!(routed(&["--advisor", "--tick", "C:\\a", "--tick", "C:\\b", "--ticks-left", "4"]), Route::Open(Vec::new()));
        assert_eq!(routed(&["--elevated-restart", "--advisor", "--tick", "C:\\a", "D:\\x"]), Route::Open(words(&["D:\\x"])));
        assert_eq!(routed(&["D:\\x"]), Route::Open(words(&["D:\\x"])));
        assert_eq!(routed(&[]), Route::Open(Vec::new()));
    }

    #[test]
    fn check_and_the_other_no_ops_exit_zero_and_write_nothing() {
        for line in [&["--check"][..], &["--migrate-alert-task"], &["--remove-per-user"]] {
            let (code, out) = headless(&routed(line), "");
            assert_eq!(code, Some(0), "{line:?}");
            assert_eq!(out, "", "{line:?}");
        }
        // even handed a pipe full of input, `--check` never reads it
        assert_eq!(headless(&Route::Check, "{\"id\":1,\"method\":\"initialize\"}\n"), (Some(0), String::new()));
        // opening a window is not headless
        assert_eq!(headless(&Route::Open(Vec::new()), ""), (None, String::new()));
        // nothing is removed, and it says so by its exit code
        assert_eq!(headless(&Route::Uninstall { silent: true }, "").0, Some(1));
    }

    fn replies(out: &str) -> Vec<Value> {
        out.lines().map(|l| serde_json::from_str(l).expect("stdout holds only JSON messages")).collect()
    }

    #[test]
    fn mcp_answers_initialize_with_the_2_1_error_and_writes_nothing_else() {
        let (code, out) = headless(&Route::Mcp, "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n");
        assert_eq!(code, Some(0));
        let got = replies(&out);
        assert_eq!(got.len(), 1, "it ends after the refusal of initialize: {out}");
        assert_eq!(got[0], json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32000, "message": "MCP returns in Sprawl 2.1."}}));
        assert_eq!(got[0]["error"]["message"], crate::later::MCP);
    }

    #[test]
    fn mcp_answers_any_request_and_keeps_quiet_for_notifications_and_blank_lines() {
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "\n",
            "{\"jsonrpc\":\"2.0\",\"id\":\"a\",\"method\":\"tools/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"tools/call\",\"params\":{\"name\":\"x\"}}\n",
            "not json\n",
            "{\"jsonrpc\":\"2.0\",\"id\":8,\"method\":\"shutdown\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"tools/list\"}\n",
        );
        let (code, out) = headless(&Route::Mcp, input);
        assert_eq!(code, Some(0));
        let got = replies(&out);
        assert_eq!(got.len(), 4, "{out}");
        assert_eq!(got[0]["id"], "a");
        assert_eq!(got[0]["error"]["message"], crate::later::MCP);
        assert_eq!(got[1]["id"], 7);
        assert_eq!(got[1]["error"]["message"], crate::later::MCP);
        assert_eq!(got[2], json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}}));
        assert_eq!(got[3], json!({"jsonrpc": "2.0", "id": 8, "result": null}));
    }

    #[test]
    fn mcp_ends_when_the_client_closes_and_when_a_line_is_too_long() {
        assert_eq!(headless(&Route::Mcp, ""), (Some(0), String::new()));
        let long = format!("{}\n", "x".repeat(LINE_LIMIT as usize + 10));
        let (code, out) = headless(&Route::Mcp, &long);
        assert_eq!(code, Some(0));
        assert_eq!(replies(&out)[0]["error"]["code"], -32700);
    }
}
