//! Applying an update on temp folders: staging with fixed bytes (no network), the swap and its
//! recovery when a step fails mid-way, the other processes' stop as a fake, Setup's download
//! and hold, the hand-off request, and 1.0.16's words. Nothing here goes online, stops a
//! process other than a child it started, runs Setup or touches an installed copy.

use super::*;
use sprawl_install::setup::per_user_only;
use sprawl_install::{sha256_hex, FileEntry, FILES};
use std::cell::{Cell, RefCell};

/// A folder of its own in the temp folder, in its long form (CI's TEMP is an 8.3 name).
fn fixture(tag: &str) -> (PathBuf, crate::TestCleanup) {
    let mut dir = std::env::temp_dir().join(format!("sprawl-apply-{}-{tag}", std::process::id()));
    let cleanup = crate::TestCleanup::isolate(&mut dir);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    (sprawl_core::canonical_root(&dir), cleanup)
}

fn entry(name: &str, bytes: &[u8]) -> FileEntry {
    FileEntry { name: name.into(), sha256: sha256_hex(bytes), size: bytes.len() as u64 }
}

/// A release offering `files` (name, bytes), each at `https://x/<name>`.
fn release(version: &str, files: &[(&str, &[u8])]) -> Avail {
    Avail {
        version: version.into(),
        notes: String::new(),
        files: files.iter().map(|(n, b)| (entry(n, b), format!("https://x/{n}"))).collect(),
        setup: None,
    }
}

/// A fetcher that serves `files` by URL and counts what was asked.
fn serve<'a>(files: &'a [(&'a str, &'a [u8])], asked: &'a Cell<usize>) -> impl FnMut(&str, usize) -> Result<Vec<u8>, String> + 'a {
    move |url, _| {
        asked.set(asked.get() + 1);
        files.iter().find(|(n, _)| url.ends_with(&format!("/{n}"))).map(|(_, b)| b.to_vec()).ok_or(format!("no {url}"))
    }
}

/// An installed per-user copy in `dir`: both of today's files, old.
fn installed(dir: &Path) {
    for name in FILES {
        std::fs::write(dir.join(name), format!("old {name}")).unwrap();
    }
}

#[test]
fn staging_writes_each_checked_file_into_the_stage_and_refuses_a_bad_download() {
    if per_user_only().is_err() {
        return;
    }
    let (dir, _cleanup) = fixture("stage");
    installed(&dir);
    let files: [(&str, &[u8]); 1] = [("sprawl.exe", b"new program")];
    let a = release("99.0.0", &files);
    let asked = Cell::new(0);
    let said = RefCell::new(Vec::new());
    let staged = stage(&a, &dir, &mut serve(&files, &asked), &|s| said.borrow_mut().push(s)).unwrap();
    assert_eq!(staged, vec![("sprawl.exe".to_string(), dir.join(STAGE).join("sprawl.exe"), sha256_hex(b"new program"))]);
    assert_eq!(std::fs::read(dir.join(STAGE).join("sprawl.exe")).unwrap(), b"new program");
    assert_eq!(std::fs::read(dir.join("sprawl.exe")).unwrap(), b"old sprawl.exe", "staging changes no installed file");
    assert_eq!(said.borrow().as_slice(), ["Downloading 1 of 1: sprawl.exe (0.0 MB)"]);
    // bytes that don't match the signed list: refused, and the next stage starts clean
    let other: [(&str, &[u8]); 1] = [("sprawl.exe", b"tampered!!!")];
    let err = stage(&a, &dir, &mut serve(&other, &asked), &|_| {}).unwrap_err();
    assert_eq!(err, "sprawl.exe didn't download intact; nothing was changed");
    assert!(!dir.join(STAGE).join("sprawl.exe").exists(), "the earlier staged file was cleared first");
    assert_eq!(std::fs::read(dir.join("sprawl.exe")).unwrap(), b"old sprawl.exe");
    // a name that is not a program file never reaches the disk
    let mut bad = release("99.0.0", &files);
    bad.files[0].0.name = "..\\evil.exe".into();
    assert_eq!(stage(&bad, &dir, &mut serve(&files, &asked), &|_| {}).unwrap_err(), "Invalid update file name");
    std::fs::remove_dir_all(dir).unwrap();
}

/// What `install` was asked to do, in order.
fn install_logged(dir: &Path, staged: &Staged, stop: Result<usize, String>) -> (Result<Vec<sprawl_core::local::LocalFile>, String>, Vec<String>) {
    let log = RefCell::new(Vec::new());
    let mut stop_others = || {
        log.borrow_mut().push("stop".to_string());
        stop.clone()
    };
    let mut say = |s: &str| log.borrow_mut().push(s.to_string());
    let r = install(dir, "99.0.0", staged, false, &mut stop_others, &mut say);
    (r, log.into_inner())
}

fn staged_new(dir: &Path, files: &[(&str, &[u8])]) -> Staged {
    std::fs::create_dir_all(dir.join(STAGE)).unwrap();
    files
        .iter()
        .map(|(name, bytes)| {
            let p = dir.join(STAGE).join(name);
            std::fs::write(&p, bytes).unwrap();
            (name.to_string(), p, sha256_hex(bytes))
        })
        .collect()
}

#[test]
fn install_stops_the_others_only_after_the_files_check_out_then_swaps_keeps_recovery_and_holds_the_new_files() {
    if per_user_only().is_err() {
        return;
    }
    let (dir, _cleanup) = fixture("install");
    installed(&dir);
    let staged = staged_new(&dir, &[("sprawl.exe", b"new program")]);
    let (held, log) = install_logged(&dir, &staged, Ok(2));
    let held = held.unwrap();
    assert_eq!(log, [CLOSING_OTHERS, "stop"], "said, then the others stopped once");
    assert_eq!(std::fs::read(dir.join("sprawl.exe")).unwrap(), b"new program");
    assert_eq!(std::fs::read(dir.join("sprawl.exe.old")).unwrap(), b"old sprawl.exe", "the old program moved aside");
    assert_eq!(std::fs::read(dir.join(FILES[1])).unwrap(), format!("old {}", FILES[1]).as_bytes(), "a file the release doesn't list is left");
    let recovery = dir.join(sprawl_install::recovery::DIRECTORY);
    for name in FILES {
        assert_eq!(std::fs::read(recovery.join(name)).unwrap(), format!("old {name}").as_bytes(), "a complete old bundle is kept");
    }
    assert!(recovery.join("READY").exists());
    assert!(!dir.join(STAGE).exists(), "the stage is cleared");
    // held for the launch: the new program can't be changed or moved until the restart
    assert!(std::fs::write(dir.join("sprawl.exe"), b"swapped").is_err());
    assert!(std::fs::rename(dir.join("sprawl.exe"), dir.join("moved.exe")).is_err());
    drop(held);
    // the next start removes the .old file; the recovery copy stays until a running version
    // matches a complete bundle (this test build is neither the old 1.0.x bundle nor 99.0.0)
    startup_cleanup(Some(&dir), None);
    assert!(!dir.join("sprawl.exe.old").exists());
    assert!(recovery.join("READY").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_bad_staged_file_stops_nothing_and_changes_nothing() {
    if per_user_only().is_err() {
        return;
    }
    let (dir, _cleanup) = fixture("preflight");
    installed(&dir);
    let mut staged = staged_new(&dir, &[("sprawl.exe", b"new program")]);
    staged[0].2 = sha256_hex(b"something else");
    let (r, log) = install_logged(&dir, &staged, Ok(0));
    assert!(r.err().unwrap().starts_with("The update didn't work: "));
    assert!(log.is_empty(), "no process stopped, nothing said: {log:?}");
    assert_eq!(std::fs::read(dir.join("sprawl.exe")).unwrap(), b"old sprawl.exe");
    assert!(!dir.join(sprawl_install::recovery::DIRECTORY).exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn others_that_cannot_be_stopped_leave_the_installed_files_as_they_were() {
    if per_user_only().is_err() {
        return;
    }
    let (dir, _cleanup) = fixture("stop-fails");
    installed(&dir);
    let staged = staged_new(&dir, &[("sprawl.exe", b"new program")]);
    let why = "Another Sprawl process could not be stopped. Close it and try Update again.".to_string();
    let (r, log) = install_logged(&dir, &staged, Err(why.clone()));
    assert_eq!(r.err().unwrap(), why, "the stop's own words");
    assert_eq!(log, [CLOSING_OTHERS, "stop"]);
    assert_eq!(std::fs::read(dir.join("sprawl.exe")).unwrap(), b"old sprawl.exe");
    assert!(!dir.join("sprawl.exe.old").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Review question for the safety gate: a step that fails after the first old file moved aside
/// puts it back, and the complete old bundle is kept in the recovery folder.
#[test]
fn a_swap_that_fails_mid_way_puts_the_old_files_back() {
    use std::os::windows::fs::OpenOptionsExt;
    if per_user_only().is_err() {
        return;
    }
    let (dir, _cleanup) = fixture("mid-swap");
    installed(&dir);
    let staged = staged_new(&dir, &[("sprawl.exe", b"new program"), (FILES[1], b"new bootstrap")]);
    // another program holds the second file open without letting it be renamed: sprawl.exe has
    // already moved aside when the swap reaches it
    let blocker = std::fs::OpenOptions::new().read(true).share_mode(1).open(dir.join(FILES[1])).unwrap();
    let (r, log) = install_logged(&dir, &staged, Ok(0));
    let err = r.err().unwrap();
    assert!(err.starts_with("The update didn't work: ") && err.ends_with("nothing was changed"), "{err}");
    assert!(err.contains(&format!("could not open {} for updating", FILES[1])), "it failed at the second file, after the first moved aside: {err}");
    assert_eq!(log, [CLOSING_OTHERS, "stop"]);
    drop(blocker);
    for name in FILES {
        assert_eq!(std::fs::read(dir.join(name)).unwrap(), format!("old {name}").as_bytes(), "{name} is the old one again");
        assert!(!dir.join(format!("{name}.old")).exists());
        assert_eq!(std::fs::read(dir.join(sprawl_install::recovery::DIRECTORY).join(name)).unwrap(), format!("old {name}").as_bytes());
    }
    // the old version starting again retires the recovery copy: its bundle matches
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_a_newer_version_may_be_installed() {
    if per_user_only().is_err() {
        assert!(may_install("99.0.0", "1.0.16").is_err(), "never elevated");
        return;
    }
    assert_eq!(may_install("1.0.16", "1.0.16"), Err(NOT_NEWER.into()));
    assert_eq!(may_install("1.0.15", "1.0.16"), Err(NOT_NEWER.into()));
    assert_eq!(may_install("2.0.0", "1.0.16"), Ok(()));
}

/// The same checks with the elevation already read: the same on a PC and on an elevated CI
/// runner.
#[test]
fn may_install_as_refuses_an_elevated_copy_or_an_unknown_answer_and_an_older_version() {
    assert_eq!(may_install_as(Some(false), "2.0.0", "1.0.16"), Ok(()));
    assert_eq!(may_install_as(Some(false), "1.0.16", "1.0.16"), Err(NOT_NEWER.into()));
    assert_eq!(may_install_as(Some(false), "1.0.15", "1.0.16"), Err(NOT_NEWER.into()));
    assert_eq!(may_install_as(Some(true), "2.0.0", "1.0.16"), Err(ELEVATED.into()));
    assert_eq!(may_install_as(None, "2.0.0", "1.0.16"), Err(ELEVATION_UNKNOWN.into()));
    assert_eq!(may_install("2.0.0", "1.0.16"), may_install_as(sprawl_core::elevation().ok(), "2.0.0", "1.0.16"), "may_install asks Windows");
    // the words are per_user_only's own
    let per_user_only_src = include_str!("../../sprawl-install/src/setup.rs");
    for words in [ELEVATED, ELEVATION_UNKNOWN] {
        assert!(per_user_only_src.contains(&format!("Err(\"{words}\".into())")), "{words}");
    }
}

#[test]
fn startup_cleanup_removes_what_an_update_left_and_only_that() {
    if per_user_only().is_err() {
        return;
    }
    let (dir, _cleanup) = fixture("startup");
    installed(&dir);
    std::fs::write(dir.join("sprawl.exe.old"), b"old").unwrap();
    std::fs::write(dir.join("notes.old"), b"keep").unwrap();
    std::fs::create_dir_all(dir.join(STAGE)).unwrap();
    std::fs::write(dir.join(STAGE).join("sprawl.exe"), b"staged").unwrap();
    let parent = dir.join("local-sprawl");
    std::fs::create_dir_all(parent.join("setup-1-2")).unwrap();
    std::fs::write(parent.join("setup-1-2").join("Sprawl-Setup-9.9.9.exe"), b"x").unwrap();
    std::fs::create_dir_all(parent.join("history")).unwrap();
    std::fs::write(parent.join("setup-notes.txt"), b"keep").unwrap();
    startup_cleanup(Some(&dir), Some(&parent));
    assert!(!dir.join("sprawl.exe.old").exists() && !dir.join(STAGE).exists());
    assert!(dir.join("notes.old").exists(), "not one of Sprawl's files");
    assert!(!parent.join("setup-1-2").exists());
    assert!(parent.join("history").exists() && parent.join("setup-notes.txt").exists(), "only setup-* folders go");
    std::fs::remove_dir_all(dir).unwrap();
}

fn with_setup(version: &str, bytes: &[u8]) -> Avail {
    let mut a = release(version, &[("sprawl.exe", b"p")]);
    a.setup = Some((entry(&sprawl_install::setup_name(version), bytes), format!("https://x/{}", sprawl_install::setup_name(version))));
    a
}

#[test]
fn setup_is_downloaded_into_a_new_folder_checked_and_held() {
    if per_user_only().is_err() {
        return;
    }
    let (parent, _cleanup) = fixture("setup-fetch");
    let a = with_setup("9.9.9", b"setup bytes");
    let files: [(&str, &[u8]); 1] = [("Sprawl-Setup-9.9.9.exe", b"setup bytes")];
    let asked = Cell::new(0);
    let said = RefCell::new(Vec::new());
    let held = fetch_setup(&a, Some(&parent), &mut serve(&files, &asked), &|s| said.borrow_mut().push(s)).unwrap();
    assert!(held.path().starts_with(&parent) && held.path().parent().unwrap().file_name().unwrap().to_string_lossy().starts_with("setup-"));
    assert_eq!(std::fs::read(held.path()).unwrap(), b"setup bytes", "readable and runnable");
    assert!(std::fs::OpenOptions::new().write(true).open(held.path()).is_err(), "not writable while held");
    assert_eq!(said.borrow().as_slice(), ["Downloading Setup (0.0 MB)..."]);
    drop(held);
    // what didn't download as signed is never held or run
    let wrong: [(&str, &[u8]); 1] = [("Sprawl-Setup-9.9.9.exe", b"other bytes")];
    assert_eq!(fetch_setup(&a, Some(&parent), &mut serve(&wrong, &asked), &|_| {}).unwrap_err(), "Setup didn't download intact; nothing was changed");
    // a release whose signed list has no Setup, or the wrong one, downloads nothing
    let before = asked.get();
    let none = release("9.9.9", &[("sprawl.exe", b"p")]);
    assert!(fetch_setup(&none, Some(&parent), &mut serve(&files, &asked), &|_| {}).unwrap_err().starts_with("this release has no Setup Sprawl can check."));
    let mut misnamed = with_setup("9.9.9", b"setup bytes");
    misnamed.setup.as_mut().unwrap().0.name = "Sprawl-Setup-9.9.8.exe".into();
    assert_eq!(fetch_setup(&misnamed, Some(&parent), &mut serve(&files, &asked), &|_| {}).unwrap_err(), "the release's Setup has the wrong name");
    assert_eq!(fetch_setup(&a, None, &mut serve(&files, &asked), &|_| {}).unwrap_err(), "there is no local app data folder");
    assert_eq!(asked.get(), before);
    clean_setup_downloads(&parent);
    assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 0, "the downloads go at the next start");
    std::fs::remove_dir_all(parent).unwrap();
}

#[test]
fn a_hand_off_is_taken_only_unelevated_and_only_for_a_newer_version() {
    assert_eq!(resume_request(None, Some(false), "1.0.16"), None);
    assert_eq!(resume_request(Some("2.0.0".into()), Some(false), "1.0.16"), Some(Ok("2.0.0".into())));
    for elevated in [Some(true), None] {
        assert_eq!(resume_request(Some("2.0.0".into()), elevated, "1.0.16"), Some(Err(RESUME_REFUSED.into())), "{elevated:?}");
    }
    for version in ["1.0.16", "1.0.1", "junk", ""] {
        assert_eq!(resume_request(Some(version.into()), Some(false), "1.0.16"), None, "{version}");
    }
    assert_eq!(hand_off_unelevated(Path::new("C:\\nowhere\\sprawl.exe"), "not a version"), Err("the release's version is not valid".into()));
}

#[test]
fn the_restart_reopens_the_scanned_folder_but_not_a_csv_or_several() {
    let mut t = sprawl_core::Tree {
        root_path: PathBuf::from(r"D:\Games"),
        nodes: vec![sprawl_core::Node { name: r"D:\Games".into(), is_dir: true, ..Default::default() }],
        ..Default::default()
    };
    assert_eq!(restart_args(Some(&t)), vec![OsString::from(r"D:\Games")]);
    assert!(restart_args(None).is_empty());
    t.method = sprawl_core::ScanMethod::Csv;
    assert!(restart_args(Some(&t)).is_empty());
    t.method = sprawl_core::ScanMethod::Walk;
    t.nodes[0].name = sprawl_core::MULTIPLE.into();
    assert!(restart_args(Some(&t)).is_empty());
}

#[test]
fn only_a_sprawl_exe_updates_itself_by_a_swap() {
    assert_eq!(swappable(Path::new(r"C:\Programs\Sprawl\sprawl.exe")), Ok(()));
    assert_eq!(swappable(Path::new(r"C:\Programs\Sprawl\SPRAWL.EXE")), Ok(()));
    assert_eq!(
        swappable(Path::new(r"C:\Previews\sprawl-next.exe")),
        Err("This copy of Sprawl runs as sprawl-next.exe, not sprawl.exe, so it can't update itself. Get the new version from github.com/Kaan88/sprawl/releases.".into())
    );
}

#[test]
fn the_words_are_1_0_16s() {
    let (title, text, button) = others_question(1);
    assert_eq!((title, button), ("Close the other Sprawl processes?", "Close and update"));
    assert_eq!(text, "1 other Sprawl process is running: another window, the low-space check, or an AI app connected to Sprawl. Updating closes it at once; a clean-up running there stops part way.\n\nClose it first if you can, or let the update close it.");
    assert_eq!(others_question(3).1, "3 other Sprawl processes are running: another window, the low-space check, or an AI app connected to Sprawl. Updating closes them at once; a clean-up running there stops part way.\n\nClose them first if you can, or let the update close them.");
    assert_eq!(setup_failed_words(5), "Setup ended with a problem (exit code 5) and may not have updated Sprawl. This copy is still the one installed. Try the update again, or get Setup from github.com/Kaan88/sprawl/releases.");
    assert_eq!(failed_words("x"), "The update didn't work: x");
    assert_eq!(hand_off_failed_words("x"), "x. Close Sprawl, turn off Options > Always Run as Administrator, and update from a normal Sprawl.");
    assert_eq!(SETUP_ARGS, "/SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /RESTARTSPRAWL");
    assert_eq!(RESUME_ARG, "--resume-update");
    assert_eq!((SETUP_WAIT, HANDOFF_WAIT), (Duration::from_secs(1800), Duration::from_secs(20)));
}

// 1.0.16's tests of the held Setup, moved here with the code.

/// What a program running as the user would try once the administrator prompt is answered:
/// (Setup's file renamed aside and another put in its place, the file opened for writing, its
/// folder renamed).
fn swap_tried(dir: &Path, p: &Path) -> (bool, bool, bool) {
    let aside = p.with_extension("aside");
    let renamed = std::fs::rename(p, &aside).is_ok();
    if renamed {
        std::fs::write(p, b"swapped").unwrap();
    }
    let written = std::fs::OpenOptions::new().write(true).open(p).is_ok();
    let moved = std::fs::rename(dir, dir.with_extension("moved")).is_ok();
    (renamed, written, moved)
}

/// Review P2-1: the checked Setup can't be changed while it is held, and can once let go.
#[test]
fn the_checked_setup_cannot_be_swapped_while_held() {
    let _cleanup = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-held-setup").unwrap();
    let dir = _cleanup.path().join("setup");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("Sprawl-Setup.exe");
    std::fs::write(&p, b"checked").unwrap();
    let held = hold_setup(sprawl_core::local::directory(&dir).unwrap(), &p, &|_| Ok(())).unwrap();
    assert_eq!(swap_tried(&dir, &p), (false, false, false), "not renamed aside, written, or its folder moved");
    assert_eq!(std::fs::read(&p).unwrap(), b"checked", "and others can still read and run it");
    drop(held);
    assert_eq!(swap_tried(&dir, &p), (true, true, true), "a Setup that never started is let go");
    let _ = std::fs::remove_dir_all(dir.with_extension("moved"));
}

/// The stand-in for Setup in the tests below: this test program, started from the held copy of
/// itself. Like Inno's loader it is busy for a moment first, then opens its own file again by
/// path and reads it; it writes what it found where the test looks.
#[test]
#[ignore = "run by the_setup_is_held_until_its_process_has_ended, as its child"]
fn setup_stand_in() {
    let Some(report) = std::env::var_os("SPRAWL_TEST_SETUP_REPORT") else { return };
    std::thread::sleep(Duration::from_millis(1500));
    let me = std::env::current_exe().unwrap();
    let found = match std::fs::read(&me) {
        Ok(bytes) => format!("read {} bytes of {}", bytes.len(), me.display()),
        Err(e) => format!("could not read itself: {e}"),
    };
    std::fs::write(report, found).unwrap();
    // a Setup that fails: its exit code is all it leaves
    if let Some(code) = std::env::var("SPRAWL_TEST_SETUP_EXIT").ok().and_then(|c| c.parse().ok()) {
        std::process::exit(code);
    }
}

const STAND_IN: [&str; 5] = ["--exact", "update_apply::tests::setup_stand_in", "--ignored", "--test-threads", "1"];

fn path_with_me(me: &Path) -> std::ffi::OsString {
    let mut path = std::ffi::OsString::from(me.parent().unwrap());
    path.push(";");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    path
}

/// Review round 3, R3-2 (backlog): a Setup that ends with a problem (a non-zero exit code)
/// used to end the hidden Sprawl without a word. The real exit code of a stand-in child that
/// fails brings the window back; one that ends well, or outlives the limit, doesn't.
#[test]
fn a_failed_setup_brings_the_window_back() {
    let _cleanup = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-setup-fails").unwrap();
    let dir = _cleanup.path().join("setup");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let me = std::env::current_exe().unwrap();
    let p = dir.join("Sprawl-Setup.exe");
    std::fs::copy(&me, &p).unwrap();
    let path = path_with_me(&me);
    let mut ends = Vec::new();
    for code in ["5", "0"] {
        let report = dir.with_extension(format!("report{code}.txt"));
        let held = hold_setup(sprawl_core::local::directory(&dir).unwrap(), &p, &|_| Ok(())).unwrap();
        let child = std::process::Command::new(&p)
            .args(STAND_IN)
            .env("SPRAWL_TEST_SETUP_REPORT", &report)
            .env("SPRAWL_TEST_SETUP_EXIT", code)
            .env("PATH", &path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("the held Setup starts");
        let (tx, rx) = std::sync::mpsc::channel();
        let end = close_when_ended(std::os::windows::io::OwnedHandle::from(child), held, Duration::from_secs(120), move |end| {
            let _ = tx.send(after_setup(end));
        })
        .join()
        .unwrap();
        assert!(report.exists(), "the child ran");
        let _ = std::fs::remove_file(&report);
        ends.push((end, rx.recv().unwrap()));
    }
    assert_eq!(ends[0], (SetupEnd { ended: true, code: Some(5) }, AfterSetup::ComeBack(5)), "a failed Setup: back on screen, with its code");
    assert_eq!(ends[1], (SetupEnd { ended: true, code: Some(0) }, AfterSetup::Exit));
    // no code to read (an elevated process may not give one), or the limit passed: as before
    assert_eq!(after_setup(SetupEnd { ended: true, code: None }), AfterSetup::Exit);
    assert_eq!(after_setup(SetupEnd { ended: false, code: None }), AfterSetup::Exit);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Review round 2, R2-1: the hold lasts until Setup's process has ended, not until Sprawl has
/// closed its window. A stand-in child is started (not elevated) from the held file; while it
/// runs, and before it has opened its own file again, nothing can be swapped; the child then
/// reads the file that was checked; only after it has ended is the hold let go and the exit
/// step run.
#[test]
fn the_setup_is_held_until_its_process_has_ended() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let _cleanup = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-setup-wait").unwrap();
    let dir = _cleanup.path().join("setup");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(dir.with_extension("moved"));
    std::fs::create_dir_all(&dir).unwrap();
    let me = std::env::current_exe().unwrap();
    let p = dir.join("Sprawl-Setup.exe");
    let size = std::fs::copy(&me, &p).unwrap();
    let report = dir.with_extension("report.txt");
    let _ = std::fs::remove_file(&report);
    let held = hold_setup(sprawl_core::local::directory(&dir).unwrap(), &p, &|_| Ok(())).unwrap();
    // the held file can be run: the hold shares reading
    let child = std::process::Command::new(&p)
        .args(STAND_IN)
        .env("SPRAWL_TEST_SETUP_REPORT", &report)
        .env("PATH", path_with_me(&me))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the held Setup starts");
    let exited = std::sync::Arc::new(AtomicBool::new(false));
    let (seen, report_then) = (exited.clone(), report.clone());
    let waiter = close_when_ended(std::os::windows::io::OwnedHandle::from(child), held, Duration::from_secs(120), move |end| {
        // the app exits here: Setup has ended, and it had read its file by then
        assert!(end.ended && report_then.exists(), "the exit step runs after the child has ended");
        seen.store(true, Ordering::SeqCst);
    });
    // Sprawl's window is hidden by now and a watcher sees no window; the swap still fails,
    // for as long as the child lives
    let mut tries = 0;
    while !report.exists() {
        assert!(!exited.load(Ordering::SeqCst), "not let go before the child had read its file");
        assert_eq!(swap_tried(&dir, &p), (false, false, false), "held while Setup runs");
        tries += 1;
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(tries > 5, "the child was busy first, as Setup's loader is: {tries}");
    assert_eq!(waiter.join().unwrap(), SetupEnd { ended: true, code: Some(0) }, "the child ended within the limit, well");
    assert!(exited.load(Ordering::SeqCst));
    assert_eq!(std::fs::read_to_string(&report).unwrap(), format!("read {size} bytes of {}", p.display()), "the child read the file that was checked");
    assert_eq!(swap_tried(&dir, &p), (true, true, true), "let go once Setup has ended");
    // a Setup that outlives the limit: the wait ends, the hold is let go, the exit step runs
    let slow = std::process::Command::new(std::env::var_os("ComSpec").unwrap()).args(["/c", "ping -n 4 127.0.0.1 >nul"]).spawn().unwrap();
    let dir2 = dir.with_extension("slow");
    let _ = std::fs::remove_dir_all(&dir2);
    std::fs::create_dir_all(&dir2).unwrap();
    std::fs::write(dir2.join("Sprawl-Setup.exe"), b"x").unwrap();
    let held = hold_setup(sprawl_core::local::directory(&dir2).unwrap(), &dir2.join("Sprawl-Setup.exe"), &|_| Ok(())).unwrap();
    let ended = close_when_ended(std::os::windows::io::OwnedHandle::from(slow), held, Duration::from_millis(200), |_| {}).join().unwrap();
    assert_eq!(ended, SetupEnd { ended: false, code: None }, "the limit, not the child");
    for d in [dir.with_extension("moved"), dir2] {
        let _ = std::fs::remove_dir_all(d);
    }
    let _ = std::fs::remove_file(&report);
}
