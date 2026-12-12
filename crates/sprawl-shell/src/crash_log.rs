//! The note a panic leaves, shared by both front ends (1.0.16's hook in `crates/sprawl/src/main.rs`):
//! a panic inside a window callback can end the process with nothing on screen, so its message,
//! where it happened and a backtrace go to stderr and to `%LOCALAPPDATA%\Sprawl\crash.log`,
//! which each panic replaces. Written as any of Sprawl's own files ([`sprawl_advisor::write_local`]:
//! no link followed, never in a run that may not write).

use std::fmt::Display;
use std::path::{Path, PathBuf};

/// Where the note goes: `%LOCALAPPDATA%\Sprawl\crash.log`, read when the panic happens (None: no
/// local app data folder).
pub fn path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Sprawl").join("crash.log"))
}

/// The note: the panic (its message and where), then the backtrace.
pub fn note(panic: &dyn Display, backtrace: &dyn Display) -> String {
    format!("{panic}\n{backtrace}\n")
}

/// Keep the note at `path`, replacing an earlier note, then say it on stderr. The file comes
/// first, and neither step can panic (a panic inside the hook ends the process at once): a
/// failed write, or a stderr that is gone (a closed pipe), is let go.
pub fn record(note: &str, path: Option<&Path>) {
    use std::io::Write;
    if let Some(path) = path {
        let _ = sprawl_advisor::write_local(path, note.as_bytes(), true);
    }
    let _ = writeln!(std::io::stderr(), "{note}");
}

/// Every panic from now on leaves its note.
pub fn install() {
    std::panic::set_hook(Box::new(|info| {
        record(&note(info, &std::backtrace::Backtrace::force_capture()), path().as_deref());
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temp folder of its own, by its long name.
    fn temp(tag: &str) -> (PathBuf, crate::TestCleanup) {
        let mut dir = std::env::temp_dir().join(format!("sprawl-crash-log-{}-{tag}", std::process::id()));
        let cleanup = crate::TestCleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (sprawl_core::canonical_root(&dir), cleanup)
    }

    #[test]
    fn the_note_is_the_panic_then_its_backtrace() {
        assert_eq!(note(&"panicked at a.rs:1:2:\nboom", &"   0: main"), "panicked at a.rs:1:2:\nboom\n   0: main\n");
    }

    #[test]
    fn a_note_is_written_and_replaces_the_last_one() {
        let (dir, _cleanup) = temp("record");
        let log = dir.join("Sprawl").join("crash.log");
        record("the first", Some(&log));
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "the first", "its folder made where missing");
        record("the second", Some(&log));
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "the second");
        // no folder to write in: stderr only
        record("nowhere", None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    const CHILD: &str = "SPRAWL_CRASH_LOG_CHILD";

    /// Run by [`a_real_panic_leaves_its_note_in_local_app_data`] as a process of its own: the
    /// hook installed, then a panic.
    #[test]
    #[ignore = "a child process of a_real_panic_leaves_its_note_in_local_app_data"]
    fn a_child_that_panics() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        install();
        panic!("the child's panic, on purpose");
    }

    #[test]
    fn a_real_panic_leaves_its_note_in_local_app_data() {
        let (dir, _cleanup) = temp("panic");
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["crash_log::tests::a_child_that_panics", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .env("LOCALAPPDATA", &dir)
            .output()
            .unwrap();
        assert!(!out.status.success(), "the child panicked");
        let log = std::fs::read_to_string(dir.join("Sprawl").join("crash.log")).expect("the panic's note was written");
        assert!(log.contains("panicked at") && log.contains("the child's panic, on purpose"), "{log}");
        assert!(log.contains("crash_log.rs"), "where it happened: {log}");
        // the backtrace follows the message: its frames, numbered from 0
        let (_, after) = log.split_once("the child's panic, on purpose").unwrap();
        assert!(after.lines().any(|l| l.trim_start().starts_with("0: ")) && after.lines().filter(|l| !l.trim().is_empty()).count() > 1, "a backtrace after the message: {log}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("the child's panic, on purpose"), "said on stderr too");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// stderr closed (a pipe whose reader has gone): the note is still written, and the hook
    /// itself never panics on the failed print.
    #[test]
    fn a_panic_with_stderr_gone_still_leaves_its_note() {
        let (dir, _cleanup) = temp("no-stderr");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["crash_log::tests::a_child_that_panics", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .env("LOCALAPPDATA", &dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // the reading end goes before the child prints anything there
        drop(child.stderr.take());
        let status = child.wait().unwrap();
        // the test failed the ordinary way (libtest's 101): a panic inside the hook would have
        // aborted the process instead
        assert_eq!(status.code(), Some(101), "the hook did not panic on the closed stderr");
        let log = std::fs::read_to_string(dir.join("Sprawl").join("crash.log")).expect("the note was written with stderr gone");
        assert!(log.contains("the child's panic, on purpose"), "{log}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
