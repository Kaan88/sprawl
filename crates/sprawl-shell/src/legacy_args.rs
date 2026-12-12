//! The command line of 1.0.16 that 2.0 still gets: the scheduled alert task runs
//! `sprawl.exe --check` every four hours, Claude Code and Codex configs run `sprawl.exe --mcp`,
//! Windows' Apps list runs `--uninstall`, and Setup, the updater and "Always run as
//! administrator" start copies with `--from-setup`, `--resume-update`, `--remove-per-user`,
//! `--elevated-restart`, `--advisor`, `--tick` and `--ticks-left`. [`route`] sorts a command
//! line the way 1.0.16's `main` and `args` did; [`run_headless`] answers the ones that must
//! never open the main window. The caller supplies the alert check. Nothing here directly
//! touches the profile, the registry, a task or the network.
//!
//! The installed copy's routes are sorted by the shared code (`sprawl_install::lifecycle::route`)
//! and run by the caller: `--uninstall` is `setup::uninstall`, `--remove-per-user` is
//! `lifecycle::remove_per_user_helper`. `--resume-update <version>` opens the window, which takes
//! the hand-off (`update_apply::resume_request`) and installs that version. The flags that only
//! start a window (`--from-setup`, `--elevated-restart`, `--advisor`, `--tick <path>`,
//! `--ticks-left <n>`, `--resume-update <version>`) reach the window's parser as given.

use std::ffi::OsString;
use std::io::{BufRead, Read, Write};

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    /// `--check` (first): runs the scheduled alert check without opening the main window.
    Check,
    /// `--mcp` (first): an MCP client's stdio server. Answers with the 2.1 error and exits.
    Mcp,
    /// `--migrate-alert-task` (first): a no-op in 1.0.16 too.
    MigrateAlertTask,
    /// `--uninstall [/S]` (first): Settings > Apps. The caller runs `setup::uninstall`.
    Uninstall { silent: bool },
    /// `--remove-per-user` (anywhere): the helper that removes the per-user copy. The caller runs
    /// `lifecycle::remove_per_user_helper`.
    RemovePerUser,
    /// Anything else opens the window, with the command line as given: 1.0.16's window flags
    /// (`--from-setup`, `--elevated-restart`, `--advisor`, `--tick <path>`, `--ticks-left <n>`)
    /// are the window's parser's, and an elevated copy's hand-off, `--resume-update <version>`
    /// (anywhere), stays with its version for the window.
    Open(Vec<OsString>),
}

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
        _ => {}
    }
    // the installed copy's routes, as the shared code sorts them for both front ends
    let owned: Vec<String> = text.iter().map(|t| t.to_string()).collect();
    match sprawl_install::lifecycle::route(&owned, false) {
        sprawl_install::lifecycle::Route::MigrateAlertTask => return Route::MigrateAlertTask,
        sprawl_install::lifecycle::Route::Uninstall { quiet } => return Route::Uninstall { silent: quiet },
        sprawl_install::lifecycle::Route::RemovePerUser => return Route::RemovePerUser,
        sprawl_install::lifecycle::Route::Open => {}
    }
    Route::Open(args.to_vec())
}

/// Runs a headless route and returns its exit code. Returns `None` for
/// [`Route::Open`] and for the two the caller runs ([`Route::Uninstall`], [`Route::RemovePerUser`]).
/// `input` and `output` are stdin and stdout: only `--mcp` reads or writes them, and what it
/// writes is protocol messages and nothing else.
pub fn run_headless(route: &Route, check: impl FnOnce(), input: impl BufRead, output: impl Write) -> Option<i32> {
    match route {
        Route::Open(_) | Route::Uninstall { .. } | Route::RemovePerUser => None,
        Route::Check => {
            check();
            Some(0)
        }
        Route::MigrateAlertTask => Some(0),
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
        let code = run_headless(route, || {}, stdin.as_bytes(), &mut out);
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
        assert_eq!(routed(&["--from-setup", "--resume-update", "2.0.0"]), Route::Open(words(&["--from-setup", "--resume-update", "2.0.0"])), "the window's flags reach it too");
        assert_eq!(routed(&["--resume-update", "--from-setup"]), Route::Open(words(&["--resume-update", "--from-setup"])), "its value is never read as a flag");
        assert_eq!(headless(&routed(&["--resume-update", "2.0.0"]), "").0, None, "not headless: a window opens");
        assert_eq!(routed(&["--remove-per-user"]), Route::RemovePerUser);
        // the first-argument flags are the first argument only, as in 1.0.16
        assert_eq!(routed(&["C:\\Data", "--check"]), Route::Open(words(&["C:\\Data", "--check"])));
        // a picture run is never hijacked
        assert_eq!(routed(&["--check", "--screenshot", "a.png"]), Route::Open(words(&["--check", "--screenshot", "a.png"])));
        assert_eq!(routed(&["--advisor", "ticks", "--screenshot", "a.png"]), Route::Open(words(&["--advisor", "ticks", "--screenshot", "a.png"])));
    }

    /// 1.0.16's window flags reach the window's parser as given: the restart from the Advisor
    /// carries its ticks, "Always run"'s restart its mark, Setup's start its hand-off.
    #[test]
    fn flags_that_only_start_a_window_reach_it_as_given() {
        for line in [
            &["--from-setup"][..],
            &["--elevated-restart", "D:\\Games", "E:\\"],
            &["D:\\x", "--advisor", "--tick", "C:\\a", "--tick", "C:\\b", "--ticks-left", "4"],
            &["--elevated-restart", "D:\\x", "--advisor", "--tick", "C:\\a"],
            &["D:\\x"],
            &[],
        ] {
            assert_eq!(routed(line), Route::Open(words(line)), "{line:?}");
        }
    }

    #[test]
    fn check_runs_headlessly_and_migration_stays_a_quiet_no_op() {
        let mut checked = false;
        let mut out = Vec::new();
        let code = run_headless(&routed(&["--check"]), || checked = true, b"unused input".as_slice(), &mut out);
        assert_eq!(code, Some(0));
        assert!(checked && out.is_empty());
        assert_eq!(headless(&routed(&["--migrate-alert-task"]), ""), (Some(0), String::new()));
        // opening a window is not headless
        assert_eq!(headless(&Route::Open(Vec::new()), ""), (None, String::new()));
        // the uninstall and the per-user helper are the caller's to run, never answered here
        assert_eq!(headless(&Route::Uninstall { silent: true }, ""), (None, String::new()));
        assert_eq!(headless(&Route::RemovePerUser, ""), (None, String::new()));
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
