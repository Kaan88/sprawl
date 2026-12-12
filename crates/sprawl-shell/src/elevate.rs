//! Restart as administrator, shared by both front ends: the command line an elevated copy is
//! started with (the scan's roots, and from the Advisor its ticks), the "Always run as
//! administrator" restart's, the route a restart takes (already elevated, not allowed from
//! this copy, or the UAC prompt), and the launch itself (`runas`). Moved from the WinUI front
//! end's `commands.rs` (`mAdmin`), `main.rs` (`restart_elevated_first`) and `dialogs.rs`
//! (`restart_elevated`, `quote`), which call it from here; what they do is unchanged.
//!
//! Only the launch starts anything. Everything else is plain data, tested in-process.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use sprawl_core::{ScanMethod, Tree, MULTIPLE, ROOT};

pub use crate::commands_logic::{admin_restart_refusal, ADMIN_ARGS_MAX};

/// Put first on the command line of "Always run as administrator"'s restart: that copy never
/// restarts again.
pub const ELEVATED_RESTART_ARG: &str = "--elevated-restart";
/// The restart came from the Advisor: the new copy opens it again.
pub const ADVISOR_ARG: &str = "--advisor";
/// One tick carried over, as its path.
pub const TICK_ARG: &str = "--tick";
/// How many ticks a restart as administrator had to leave behind (the command line is finite).
pub const TICKS_LEFT_ARG: &str = "--ticks-left";
/// Kept free inside [`ADMIN_ARGS_MAX`] for ` --ticks-left <n>`, which is added after the last tick.
const TICKS_LEFT_ROOM: usize = 32;
/// The most ticks carried over a restart (and taken back from one).
pub const MAX_TICKS: usize = 500;

/// What a restart says when the scan's folders don't fit on a command line.
pub const TOO_MANY_FOLDERS: &str = "This scan has too many folders to hand to a new copy. Scan fewer at once, or start Sprawl as administrator yourself.";
/// What a restart says when Sprawl is already elevated.
pub const ALREADY: &str = "Sprawl is already running as administrator.";
/// What a restart says when the UAC prompt was declined or the start failed.
pub const DIDNT: &str = "Sprawl didn't restart as administrator.";

/// Command-line argument quoting for a path, as CommandLineToArgvW reads it back: an embedded
/// `"` is escaped, and a run of backslashes before a `"` or the closing quote is doubled
/// (`C:\` becomes `"C:\\"`; `"C:\"` would read as `C:"`).
pub fn quote(p: &Path) -> String {
    quote_arg(&p.display().to_string())
}

/// [`quote`] for any argument.
pub fn quote_arg(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    let mut slashes = 0usize;
    for c in s.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                // the backslashes before it doubled, then the quote escaped
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    // before the closing quote, doubled
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

/// Each root the scan on screen really had: the coverage's roots when it has them, else the
/// tree's root, unless the tree is a CSV or a scan of several folders (named after the literal
/// "Multiple", which a new copy would then try to scan). Empty with no scan.
pub fn restart_roots(coverage: Option<&[PathBuf]>, tree: Option<&Tree>) -> Vec<PathBuf> {
    match coverage {
        Some(c) if !c.is_empty() => c.to_vec(),
        _ => tree
            .filter(|t| t.method != ScanMethod::Csv && t.nodes[ROOT].name != MULTIPLE)
            .map(|t| vec![t.root_path.clone()])
            .unwrap_or_default(),
    }
}

/// The arguments of a restart as administrator: each root quoted, then, from the Advisor
/// (`advisor_ticks`, the ticked findings' keys) and only with a root to scan, `--advisor` and
/// one `--tick <path>` for each tick that fits (at most [`MAX_TICKS`]), and `--ticks-left <n>`
/// for those that did not. Err with what to say when the roots alone don't fit.
pub fn restart_args(roots: &[PathBuf], advisor_ticks: Option<&[String]>) -> Result<String, &'static str> {
    let mut arg = roots.iter().map(|r| quote(r)).collect::<Vec<_>>().join(" ");
    // Windows stops at 32,767 characters, and over that ShellExecuteW fails and nothing at all
    // happens. The folders themselves are the scan: too many of them is said, never quietly
    // dropped.
    if arg.len() > ADMIN_ARGS_MAX {
        return Err(TOO_MANY_FOLDERS);
    }
    // from the Advisor: the new copy opens it again with the same ticks. Those that don't fit
    // are counted and said there instead.
    if let Some(ticked) = advisor_ticks.filter(|_| !arg.is_empty()) {
        arg += " ";
        arg += ADVISOR_ARG;
        let room = ADMIN_ARGS_MAX - TICKS_LEFT_ROOM;
        let mut carried = 0;
        for k in ticked.iter().take(MAX_TICKS) {
            let one = format!(" {TICK_ARG} {}", quote(Path::new(k.as_str())));
            if arg.len() + one.len() > room {
                break;
            }
            arg += &one;
            carried += 1;
        }
        let left = ticked.len() - carried;
        if left > 0 {
            arg += &format!(" {TICKS_LEFT_ARG} {left}");
        }
    }
    Ok(arg)
}

/// Where a restart as administrator goes from here.
#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    /// Sprawl is elevated already: [`ALREADY`] is said.
    Already,
    /// This copy may not be started elevated (a per-user copy any program of the user's could
    /// change): why, and the offer to install for all users.
    NotAllowed,
    /// Ask Windows (the UAC prompt).
    Launch,
}

/// The route a restart takes, as 1.0.16's `mAdmin` checks it, in order.
pub fn route(elevated: bool, may_elevate: bool) -> Route {
    if elevated {
        Route::Already
    } else if !may_elevate {
        Route::NotAllowed
    } else {
        Route::Launch
    }
}

/// Whether "Always run as administrator" asks for the elevated copy now, before any window: not
/// for a picture, a hand-off (`resume`, the per-user remover), a copy that restart started
/// (`elevated_restart`, which never restarts again), an elevated copy or one that may not
/// elevate; only with the setting on.
pub fn always_admin_restart(shot: bool, hand_off: bool, elevated_restart: bool, elevated: bool, may_elevate: bool, setting_on: bool) -> bool {
    !shot && !hand_off && !elevated_restart && !elevated && may_elevate && setting_on
}

/// The command line of "Always run as administrator"'s restart for this copy's arguments
/// `given`: [`ELEVATED_RESTART_ARG`], then each argument quoted. None when an argument has a
/// quote in it: that can't be a folder, and isn't passed on to an elevated copy.
pub fn always_admin_args(given: &[String]) -> Option<String> {
    if given.iter().any(|x| x.contains('"')) {
        return None;
    }
    Some(std::iter::once(ELEVATED_RESTART_ARG.to_string()).chain(given.iter().map(|x| quote_arg(x))).collect::<Vec<_>>().join(" "))
}

/// What a restart from the Advisor carried over (`--tick` paths and `--ticks-left`), as the
/// shared clean-up's keys: at most [`MAX_TICKS`]. They become ticks only for findings of the
/// new report that can still be ticked, and the review still asks.
pub fn carried_ticks(ticks: &[PathBuf]) -> HashSet<String> {
    ticks.iter().take(MAX_TICKS).map(|p| crate::cleanup_logic::key(p)).collect()
}

/// Why a copy may not be started elevated (a per-user copy, which any program running as the
/// user could change).
pub use sprawl_install::machine::WHY_NOT_ELEVATED;

/// Whether this copy may be started elevated: one installed for all users (any copy in a debug
/// build).
pub fn may_elevate() -> bool {
    sprawl_install::machine::may_elevate()
}

/// [`restart_elevated`] from a thread of its own with COM set up there (ShellExecute wants it),
/// leaving the calling thread's apartment alone: for a restart asked before the window is made.
pub fn restart_elevated_apart(args: String) -> bool {
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
        let started = restart_elevated(0, &args);
        if com {
            unsafe { CoUninitialize() };
        }
        started
    })
    .join()
    .unwrap_or(false)
}

/// Starts this program again elevated (the UAC prompt appears) with `args`. False when the user
/// declined or it failed. A copy other programs running as the user can change is never
/// started elevated.
pub fn restart_elevated(owner: isize, args: &str) -> bool {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    if !sprawl_install::machine::may_elevate() {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    let r = unsafe {
        ShellExecuteW(Some(HWND(owner as *mut _)), w!("runas"), &HSTRING::from(exe.as_os_str()), &HSTRING::from(args), PCWSTR::null(), SW_SHOWNORMAL)
    };
    r.0 as isize > 32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How CommandLineToArgvW splits a command line (its rules since 2008).
    fn argv(line: &str) -> Vec<String> {
        let (mut out, mut cur, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
        let cs: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < cs.len() {
            let c = cs[i];
            if c == '\\' {
                let mut n = 0;
                while i < cs.len() && cs[i] == '\\' {
                    n += 1;
                    i += 1;
                }
                if cs.get(i) == Some(&'"') {
                    cur.extend(std::iter::repeat_n('\\', n / 2));
                    if n % 2 == 1 {
                        cur.push('"');
                        i += 1;
                    }
                } else {
                    cur.extend(std::iter::repeat_n('\\', n));
                }
                any = true;
                continue;
            }
            if c == '"' {
                if quoted && cs.get(i + 1) == Some(&'"') {
                    cur.push('"');
                    i += 2;
                    continue;
                }
                quoted = !quoted;
                any = true;
            } else if c == ' ' && !quoted {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            } else {
                cur.push(c);
                any = true;
            }
            i += 1;
        }
        if any {
            out.push(cur);
        }
        out
    }

    /// How Windows itself splits `line` (shell32's CommandLineToArgvW): starts nothing.
    fn windows_argv(line: &str) -> Vec<String> {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::CommandLineToArgvW;
        // a program name first, as a real command line has
        let full = HSTRING::from(format!("sprawl.exe {line}"));
        let mut n = 0;
        let list = unsafe { CommandLineToArgvW(&full, &mut n) };
        assert!(!list.is_null());
        let out = (1..n as usize).map(|i| unsafe { (*list.add(i)).to_string().unwrap() }).collect();
        unsafe {
            let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(list as *mut _)));
        }
        out
    }

    #[test]
    fn quoted_arguments_read_back_as_they_were() {
        for s in [r"C:\", r"C:\x\\", r"C:\Program Files\x", r#"a"b"#, r#"a\"b"#, r#"\\"x\"#, "", "plain", r"\\server\share\"] {
            let q = quote_arg(s);
            assert_eq!(argv(&format!("{q} {q}")), vec![s.to_string(), s.to_string()], "{s:?} quoted as {q}");
        }
        assert_eq!(quote_arg(r"C:\"), r#""C:\\""#);
        assert_eq!(quote_arg(r"C:\x\\"), r#""C:\x\\\\""#);
        assert_eq!(quote_arg(r#"a"b"#), r#""a\"b""#);
    }

    const ODD: [&str; 7] = [r"C:\", r"D:\My Files\Photos 2026", r"E:\trailing\\", r"\\server\share\", r"C:\a b\x", r"D:\name with ' and %", "C:\\Program Files (x86)\\App"];

    #[test]
    fn the_roots_and_ticks_read_back_as_windows_splits_them() {
        let roots: Vec<PathBuf> = ODD.iter().map(PathBuf::from).collect();
        let line = restart_args(&roots, None).unwrap();
        assert_eq!(windows_argv(&line), ODD.map(String::from));
        let ticks = vec![r"c:\users\me\appdata\local\temp".to_string(), r"d:\build cache\".to_string()];
        let line = restart_args(&roots[..1], Some(&ticks)).unwrap();
        assert_eq!(windows_argv(&line), [r"C:\", "--advisor", "--tick", r"c:\users\me\appdata\local\temp", "--tick", r"d:\build cache\"]);
        // a quote in a path still reads back whole (such a path can't exist; it is never split)
        assert_eq!(windows_argv(&restart_args(&[PathBuf::from(r#"C:\a"b\"#)], None).unwrap()), [r#"C:\a"b\"#]);
    }

    #[test]
    fn the_advisor_part_needs_a_root_and_says_how_many_ticks_were_left() {
        let ticks: Vec<String> = (0..3).map(|i| format!(r"c:\t{i}")).collect();
        assert_eq!(restart_args(&[], Some(&ticks)).unwrap(), "", "nothing to scan: no --advisor");
        assert_eq!(restart_args(&[PathBuf::from(r"C:\x")], Some(&[])).unwrap(), r#""C:\x" --advisor"#);
        // more than 500: the first 500 go, the rest are counted
        let many: Vec<String> = (0..600).map(|i| format!(r"c:\t{i}")).collect();
        let line = restart_args(&[PathBuf::from(r"C:\")], Some(&many)).unwrap();
        let argv = windows_argv(&line);
        assert_eq!(argv.iter().filter(|a| *a == "--tick").count(), 500);
        assert_eq!(argv[argv.len() - 2..], ["--ticks-left", "100"]);
        // long paths: what fits goes, the rest are counted, and the line stays in bounds
        let long: Vec<String> = (0..400).map(|i| format!(r"c:\{}\{i}", "x".repeat(200))).collect();
        let line = restart_args(&[PathBuf::from(r"C:\")], Some(&long)).unwrap();
        assert!(line.len() <= ADMIN_ARGS_MAX, "{}", line.len());
        let argv = windows_argv(&line);
        let carried = argv.iter().filter(|a| *a == "--tick").count();
        assert!(carried > 0 && carried < 400);
        assert_eq!(argv.last().unwrap(), &(400 - carried).to_string());
    }

    #[test]
    fn too_many_folders_is_refused_never_cut() {
        let roots: Vec<PathBuf> = (0..200).map(|i| PathBuf::from(format!(r"C:\{}\{i}", "y".repeat(200)))).collect();
        assert_eq!(restart_args(&roots, None), Err(TOO_MANY_FOLDERS));
        assert_eq!(restart_args(&roots, Some(&["c:\\t".into()])), Err(TOO_MANY_FOLDERS));
    }

    /// A tree of one folder at `root`, named `name`.
    fn one(root: &str, name: &str) -> Tree {
        let node = sprawl_core::Node { name: name.into(), is_dir: true, ..Default::default() };
        Tree { root_path: PathBuf::from(root), nodes: vec![node], ..Tree::default() }
    }

    #[test]
    fn the_roots_are_the_scan_s_own() {
        let mut t = one(r"D:\Data", r"D:\Data");
        assert_eq!(restart_roots(None, Some(&t)), [PathBuf::from(r"D:\Data")]);
        let cov = [PathBuf::from(r"C:\A"), PathBuf::from(r"E:\B")];
        assert_eq!(restart_roots(Some(&cov), Some(&t)), cov, "the coverage's roots first");
        assert_eq!(restart_roots(Some(&[]), Some(&t)), [PathBuf::from(r"D:\Data")]);
        t.method = ScanMethod::Csv;
        assert!(restart_roots(None, Some(&t)).is_empty(), "a CSV is not scanned again");
        let m = one(MULTIPLE, MULTIPLE);
        assert!(restart_roots(None, Some(&m)).is_empty(), "never the literal Multiple");
        assert!(restart_roots(None, None).is_empty());
    }

    #[test]
    fn the_route_and_the_always_restart_follow_1_0_16() {
        assert_eq!(route(true, true), Route::Already);
        assert_eq!(route(true, false), Route::Already);
        assert_eq!(route(false, false), Route::NotAllowed);
        assert_eq!(route(false, true), Route::Launch);
        assert!(always_admin_restart(false, false, false, false, true, true));
        for i in 0..6 {
            let mut a = [false, false, false, false, true, true];
            a[i] = !a[i];
            assert!(!always_admin_restart(a[0], a[1], a[2], a[3], a[4], a[5]), "{i}");
        }
        let given = [r"C:\".to_string(), r"D:\My Files".into()];
        let line = always_admin_args(&given).unwrap();
        assert_eq!(windows_argv(&line), ["--elevated-restart", r"C:\", r"D:\My Files"]);
        assert_eq!(always_admin_args(&[]).unwrap(), "--elevated-restart");
        assert_eq!(always_admin_args(&["C:\"".into()]), None, "a quote: nothing is passed on");
    }

    #[test]
    fn carried_ticks_are_keys_and_at_most_500() {
        let ticks: Vec<PathBuf> = (0..600).map(|i| PathBuf::from(format!(r"C:\Temp\T{i}"))).collect();
        let c = carried_ticks(&ticks);
        assert_eq!(c.len(), 500);
        assert!(c.contains(r"C:\Temp\T0") && !c.contains(r"C:\Temp\T599"));
        assert!(!c.contains(r"C:\Temp\t0"));
    }
}
