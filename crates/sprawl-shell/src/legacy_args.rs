//! The command line of 1.0.16 that 2.0 still gets: the scheduled alert task runs
//! `sprawl.exe --check` every four hours, Claude Code and Codex configs run `sprawl.exe --mcp`,
//! Windows' Apps list runs `--uninstall`, and Setup, the updater and "Always run as
//! administrator" start copies with `--from-setup`, `--resume-update`, `--remove-per-user`,
//! `--elevated-restart`, `--advisor`, `--tick` and `--ticks-left`. [`route`] sorts a command
//! line the way 1.0.16's `main` and `args` did. The caller dispatches each route.
//!
//! The installed copy's routes are sorted by the shared code (`sprawl_install::lifecycle::route`)
//! and run by the caller: `--uninstall` is `setup::uninstall`, `--remove-per-user` is
//! `lifecycle::remove_per_user_helper`. `--resume-update <version>` opens the window, which takes
//! the hand-off (`update_apply::resume_request`) and installs that version. The flags that only
//! start a window (`--from-setup`, `--elevated-restart`, `--advisor`, `--tick <path>`,
//! `--ticks-left <n>`, `--resume-update <version>`) reach the window's parser as given.

use std::ffi::OsString;

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    /// `--check` (first): runs the scheduled alert check without opening the main window.
    Check,
    /// `--mcp` (first): an MCP client's stdio server. The caller runs the shared server.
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

/// The MCP server owns everything after its leading flag. Otherwise, a picture run
/// (`--screenshot`) bypasses the installed copy's headless routes.
pub fn route(args: &[OsString]) -> Route {
    if args.first().is_some_and(|arg| arg == "--mcp") {
        return Route::Mcp;
    }
    let text: Vec<&str> = args.iter().map(|a| a.to_str().unwrap_or("")).collect();
    if text.contains(&"--screenshot") {
        return Route::Open(args.to_vec());
    }
    if text.first().copied() == Some("--check") {
        return Route::Check;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &[&str]) -> Vec<OsString> {
        line.iter().map(OsString::from).collect()
    }

    fn routed(line: &[&str]) -> Route {
        route(&words(line))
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
    fn the_mcp_mode_owns_screenshot_tokens_in_its_arguments() {
        assert_eq!(routed(&["--mcp", "--tree", "--screenshot"]), Route::Mcp);
        assert_eq!(routed(&["--mcp", "--screenshot", "a.png"]), Route::Mcp);
        assert_eq!(routed(&["--screenshot", "a.png", "--mcp"]), Route::Open(words(&["--screenshot", "a.png", "--mcp"])));
    }

}
