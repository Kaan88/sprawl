//! Clear History against the saves and reads around it: a save on its way when History is
//! cleared or switched off publishes nothing, a Clear deletes what its count showed and nothing
//! else, and only Sprawl's own snapshot files under the snapshots folder are ever deleted.
//! Everything here is inside a temporary folder of its own.

use super::*;
use super::tests::{round, scratch};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

const WAIT: Duration = Duration::from_secs(20);

/// A save has staged its file (a `.tmp` in a snapshot folder) and not yet published it.
fn staged(base: &Path) -> bool {
    fs::read_dir(base).into_iter().flatten().flatten().filter(|d| d.file_type().is_ok_and(|t| t.is_dir()))
        .any(|d| fs::read_dir(d.path()).into_iter().flatten().flatten().any(|f| f.file_name().to_string_lossy().ends_with(".tmp")))
}

fn ago(s: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs(SystemTime::now()) - s)
}

/// A save whose scan was taken before Clear History, still staging when the clear runs,
/// publishes nothing after it: the user was told History was cleared. A scan taken after the
/// clear is saved as before.
#[test]
fn a_save_on_its_way_when_history_is_cleared_publishes_nothing() {
    let (dir, base, _cleanup) = scratch("clear-race");
    let a = dir.join("a").display().to_string();
    prepare(&round(&a, 0), ago(600), false).save(&base, u64::MAX).unwrap();
    let counted = count(&base).unwrap();
    assert_eq!((counted.to_clear, counted.folders.clone()), (1, vec![PathBuf::from(&a)]));
    // the scan was accepted before the clear; its save is slow (encoding, a busy disk)
    let taken = SystemTime::now();
    let (entered_tx, entered) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let (base_ref, a_ref) = (&base, &a);
    let saved = std::thread::scope(|s| {
        let saver = s.spawn(move || {
            let (base, a) = (base_ref, a_ref);
            let paused = Cell::new(false);
            let check = || {
                if !paused.get() && staged(base) {
                    paused.set(true);
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(WAIT).unwrap();
                }
                Ok(())
            };
            prepare(&round(a, 1), taken, false).save_checked(base, u64::MAX, KEEP_FULL, &check)
        });
        entered.recv_timeout(WAIT).unwrap();
        let cleared = clear_counted(&base, &counted).unwrap();
        assert_eq!((cleared.deleted, cleared.left, cleared.newer), (1, 0, 0));
        release.send(()).unwrap();
        saver.join().unwrap()
    });
    let e = saved.expect_err("a save on its way when History was cleared must not publish");
    assert!(cleared_meanwhile(&e), "{e}");
    assert!(list(&base).is_empty() && count(&base).unwrap().snapshots == 0, "History is as the clear left it");
    assert!(!staged(&base), "and the save's staged file went with it");
    // the next scan is saved
    prepare(&round(&a, 2), SystemTime::now(), false).save(&base, u64::MAX).unwrap();
    assert_eq!(list(&base).len(), 1);
    fs::remove_dir_all(dir).unwrap();
}

/// A save on its way when History is switched off (in Settings, by this window or another)
/// publishes nothing: the saved switch is read again under the store lock.
#[test]
fn a_save_on_its_way_when_history_is_switched_off_publishes_nothing() {
    let (dir, base, _cleanup) = scratch("off-race");
    let a = dir.join("a").display().to_string();
    let policy = Retention { enabled: true, cap_mb: 1024, full_per_root: KEEP_FULL };
    let on = AtomicBool::new(true);
    let on_ref = &on;
    let (entered_tx, entered) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let (base_ref, a_ref) = (&base, &a);
    let saved = std::thread::scope(|s| {
        let saver = s.spawn(move || {
            let (base, a) = (base_ref, a_ref);
            let paused = Cell::new(false);
            let stop = || {
                if !paused.get() && staged(base) {
                    paused.set(true);
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(WAIT).unwrap();
                }
                false
            };
            prepare(&round(a, 0), SystemTime::now(), true).save_retained_gated(base, policy, &stop, &|| on_ref.load(Ordering::SeqCst))
        });
        entered.recv_timeout(WAIT).unwrap();
        on.store(false, Ordering::SeqCst);
        release.send(()).unwrap();
        saver.join().unwrap()
    });
    let e = saved.expect_err("a save on its way when History was switched off must not publish");
    assert!(is_off(&e), "{e}");
    assert!(list(&base).is_empty() && !staged(&base), "nothing published, nothing left staged");
    // switched on again, a save is published
    on.store(true, Ordering::SeqCst);
    prepare(&round(&a, 1), SystemTime::now(), true).save_retained_gated(&base, policy, &|| false, &|| on.load(Ordering::SeqCst)).unwrap();
    assert_eq!(list(&base).len(), 2, "the folders-only snapshot and the whole one");
    fs::remove_dir_all(dir).unwrap();
}

/// Two windows: one counts History and clears on that count while the other saves and reads.
/// The clear deletes what its count showed and nothing else; what the other window saved since
/// stays, readable, and so do the counted snapshots it is built on; the reader never sees a
/// damaged snapshot.
#[test]
fn a_clear_deletes_what_its_count_showed_while_another_window_saves_and_reads() {
    let (dir, base, _cleanup) = scratch("clear-two-windows");
    let (a, b, c) = (dir.join("a").display().to_string(), dir.join("b").display().to_string(), dir.join("c").display().to_string());
    for i in 0..3 {
        prepare(&round(&a, i), ago(3600 - 60 * i), false).save(&base, u64::MAX).unwrap();
    }
    for i in 0..2 {
        prepare(&round(&c, i), ago(3000 - 60 * i), false).save(&base, u64::MAX).unwrap();
    }
    // window 1 shows its count, and the confirmation
    let counted = count(&base).unwrap();
    assert_eq!((counted.to_clear, counted.snapshots), (5, 5));
    assert_eq!(counted.folders, vec![PathBuf::from(&a), PathBuf::from(&c)]);
    // window 2 saves meanwhile: a delta built on a's newest counted snapshot, and another folder
    prepare(&round(&a, 3), ago(1200), false).save(&base, u64::MAX).unwrap();
    prepare(&round(&b, 0), ago(1100), false).save(&base, u64::MAX).unwrap();
    let newer: Vec<Entry> = list(&base).into_iter().filter(|e| !counted.shows(e)).collect();
    assert_eq!(newer.len(), 2);
    assert!(newer.iter().any(|e| e.delta && e.root == Path::new(&a)), "a's new snapshot continues a counted one");
    let done = AtomicBool::new(false);
    let cleared = std::thread::scope(|s| {
        // window 2 keeps reading History while window 1 clears
        let reader = s.spawn(|| {
            let mut reads = 0;
            while !done.load(Ordering::SeqCst) || reads == 0 {
                for e in list(&base) {
                    // a snapshot is read whole or not at all (gone meanwhile): never half
                    if let Ok(t) = load(&e) {
                        assert!(t.nodes.len() > 300, "a damaged snapshot was read");
                        reads += 1;
                    }
                }
            }
        });
        let cleared = clear_counted(&base, &counted).unwrap();
        done.store(true, Ordering::SeqCst);
        reader.join().unwrap();
        cleared
    });
    // c's two go; a's three stay, as the new delta is built on them; the two new ones stay
    assert_eq!((cleared.deleted, cleared.newer, cleared.left), (2, 2, 5), "{cleared:?}");
    assert_eq!(cleared.held, 3, "a's three counted snapshots are kept for the new delta built on them, not 'in use'");
    let kept = list(&base);
    assert_eq!(kept.len(), 5);
    assert!(kept.iter().all(|e| e.root != Path::new(&c)), "the counted folder nothing hangs on is cleared");
    for e in &newer {
        assert!(kept.contains(e), "{} was saved after the count and must stay", e.file.display());
    }
    assert!(kept.iter().all(|e| load(e).is_ok()), "everything kept still reads");
    fs::remove_dir_all(dir).unwrap();
}

/// Only Sprawl's own snapshot files under its snapshots folder are deleted: never a file whose
/// name doesn't parse as a snapshot's, never a folder History can't tell the root of, never a
/// file loose in the snapshots folder, and never anything through a junction to elsewhere.
#[test]
fn a_clear_deletes_only_sprawls_own_snapshots() {
    let (dir, base, _cleanup) = scratch("clear-only-own");
    let a = dir.join("a").display().to_string();
    let b = dir.join("b").display().to_string();
    prepare(&round(&a, 0), ago(900), false).save(&base, u64::MAX).unwrap();
    prepare(&round(&a, 1), ago(800), false).save(&base, u64::MAX).unwrap();
    let bucket = list(&base)[0].file.parent().unwrap().to_path_buf();
    let now = secs(SystemTime::now());
    // in a folder of History's: files that are not snapshots by their names
    let decoys: Vec<PathBuf> = ["notes.txt".to_string(), format!("{now}.fo.dtsn.bak"), format!("{now}.zz.dtsn"), format!("x{now}.fo.dtsn"), format!("{now}.a.b.fo.dtsn")]
        .into_iter().map(|n| bucket.join(n)).collect();
    for d in &decoys {
        fs::write(d, b"not a snapshot").unwrap();
    }
    // a folder History can't tell the scanned root of (its root.txt names another folder)
    let stray = base.join("0123456789abcdef");
    fs::create_dir_all(&stray).unwrap();
    fs::write(stray.join("root.txt"), dir.join("elsewhere").display().to_string()).unwrap();
    let stray_file = stray.join(format!("{now}.fo.dtsn"));
    fs::write(&stray_file, b"whose?").unwrap();
    // a snapshot's name loose in the snapshots folder
    let loose = base.join(format!("{now}.fo.dtsn"));
    fs::write(&loose, b"loose").unwrap();
    // a junction in the snapshots folder, named as b's folder, to b's real History elsewhere
    let elsewhere = dir.join("elsewhere-history");
    prepare(&round(&b, 0), ago(700), false).save(&elsewhere, u64::MAX).unwrap();
    let outside = list(&elsewhere).pop().unwrap();
    let link = base.join(key(Path::new(&b)));
    let made = std::process::Command::new(crate::clean::system_dir().unwrap().join("cmd.exe"))
        .args(["/C", "mklink", "/J"]).arg(&link).arg(outside.file.parent().unwrap()).output().unwrap();
    assert!(made.status.success(), "{made:?}");

    let counted = count(&base).unwrap();
    assert_eq!(counted.to_clear, 2, "a's two snapshots are what Clear would delete: {counted:?}");
    assert_eq!(counted.folders, vec![PathBuf::from(&a)]);
    assert_eq!(counted.unknown, vec![(sprawl_core::local::directory(&stray).unwrap().path.clone(), 1)]);
    let cleared = clear_counted(&base, &counted).unwrap();
    assert_eq!((cleared.deleted, cleared.left, cleared.newer), (2, 1, 0), "{cleared:?}");
    assert!(list(&base).is_empty());
    for kept in decoys.iter().chain([&stray_file, &loose, &stray.join("root.txt")]) {
        assert!(kept.exists(), "{} must not be deleted", kept.display());
    }
    assert!(outside.file.exists() && load(&outside).is_ok(), "nothing through the junction");
    fs::remove_dir(&link).unwrap();
    fs::remove_dir_all(dir).unwrap();
}

/// The mark that turns away saves on their way is written before the first deletion: a Clear
/// that can't write it deletes nothing.
#[test]
fn a_clear_that_cannot_mark_itself_deletes_nothing() {
    let (dir, base, _cleanup) = scratch("clear-unmarked");
    let a = dir.join("a").display().to_string();
    prepare(&round(&a, 0), ago(600), false).save(&base, u64::MAX).unwrap();
    // a folder with something in it where the mark goes: the mark can't replace it
    fs::create_dir_all(base.join(CLEARED_MARK)).unwrap();
    fs::write(base.join(CLEARED_MARK).join("someone's.txt"), b"keep").unwrap();
    let counted = count(&base).unwrap();
    assert_eq!(counted.to_clear, 1);
    assert!(clear_counted(&base, &counted).is_err_and(|e| e.to_string().contains("nothing was deleted")));
    assert_eq!(list(&base).len(), 1, "nothing deleted");
    assert!(base.join(CLEARED_MARK).join("someone's.txt").exists(), "and nothing of the folder");
    fs::remove_dir_all(dir).unwrap();
}

/// A mark that fails once and would work on the next snapshot isn't tried again: nothing is
/// deleted, and the Clear says so truly.
#[test]
fn a_mark_that_fails_once_is_not_tried_again() {
    let (dir, base, _cleanup) = scratch("clear-mark-once");
    for (i, name) in ["a", "b", "c"].into_iter().enumerate() {
        let root = dir.join(name).display().to_string();
        prepare(&round(&root, i as u64), ago(600), false).save(&base, u64::MAX).unwrap();
    }
    let tries = Cell::new(0);
    let flaky = |b: &Path| {
        tries.set(tries.get() + 1);
        if tries.get() == 1 { Err(io::Error::other("the first try fails")) } else { mark_cleared(b) }
    };
    let err = clear_marking(&base, &|_| true, &flaky).expect_err("the mark failed");
    assert!(err.to_string().contains("nothing was deleted"), "{err}");
    assert_eq!(tries.get(), 1, "tried once");
    assert_eq!(list(&base).len(), 3, "nothing deleted");
    assert!(!base.join(CLEARED_MARK).exists(), "and no mark");
    fs::remove_dir_all(dir).unwrap();
}

/// A mark ahead of the clock (the clock was set back since the clear) doesn't stop saves.
#[test]
fn a_mark_from_the_future_does_not_stop_history() {
    let (dir, base, _cleanup) = scratch("clear-future");
    let a = dir.join("a").display().to_string();
    fs::create_dir_all(&base).unwrap();
    fs::write(base.join(CLEARED_MARK), (nanos(SystemTime::now()) + 86_400 * 1_000_000_000).to_string()).unwrap();
    prepare(&round(&a, 0), SystemTime::now(), false).save(&base, u64::MAX).unwrap();
    assert_eq!(list(&base).len(), 1);
    // and a mark of now turns away a scan taken before it
    fs::write(base.join(CLEARED_MARK), nanos(SystemTime::now()).to_string()).unwrap();
    assert!(prepare(&round(&a, 1), ago(5), false).save(&base, u64::MAX).is_err_and(|e| cleared_meanwhile(&e)));
    assert_eq!(list(&base).len(), 1);
    fs::remove_dir_all(dir).unwrap();
}

fn junction(at: &Path, to: &Path) {
    let made = std::process::Command::new(crate::clean::system_dir().unwrap().join("cmd.exe"))
        .args(["/C", "mklink", "/J"]).arg(at).arg(to).output().unwrap();
    assert!(made.status.success(), "{made:?}");
}

/// What sits where the mark goes but isn't a mark Sprawl wrote (a folder, a link, a file too
/// big to be one) is no mark: History goes on saving. A Clear replaces an empty folder or a link
/// (the link itself, never what it points to) with its mark.
#[test]
fn a_mark_that_is_not_a_small_plain_file_does_not_stop_history() {
    let (dir, base, _cleanup) = scratch("bad-mark");
    let a = dir.join("a").display().to_string();
    prepare(&round(&a, 0), ago(900), false).save(&base, u64::MAX).unwrap();
    let mark = base.join(CLEARED_MARK);
    let target = dir.join("pointed-at");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("keep.txt"), b"keep").unwrap();
    let shapes: [(&str, &dyn Fn()); 4] = [
        ("an empty folder", &|| fs::create_dir(&mark).unwrap()),
        ("a folder with a file in it", &|| { fs::create_dir(&mark).unwrap(); fs::write(mark.join("x"), b"x").unwrap(); }),
        ("a junction", &|| junction(&mark, &target)),
        ("a file too big to be a mark", &|| fs::write(&mark, vec![b'9'; 100]).unwrap()),
    ];
    for (i, (shape, make)) in shapes.iter().enumerate() {
        make();
        prepare(&round(&a, i as u64 + 1), ago(800 - 60 * i as u64), false).save(&base, u64::MAX)
            .unwrap_or_else(|e| panic!("a save with {shape} at the mark: {e}"));
        if *shape == "a folder with a file in it" {
            fs::remove_dir_all(&mark).unwrap();
        } else if *shape == "a file too big to be a mark" {
            // a Clear replaces it with its own mark
            let counted = count(&base).unwrap();
            assert_eq!(clear_counted(&base, &counted).unwrap().deleted, counted.to_clear, "{shape}");
            assert!(read_mark(&mark).unwrap().is_some());
            fs::remove_file(&mark).unwrap();
        } else {
            // a Clear takes it away (the link itself) and marks
            prepare(&round(&a, 9), ago(100), false).save(&base, u64::MAX).unwrap();
            let counted = count(&base).unwrap();
            let cleared = clear_counted(&base, &counted).unwrap();
            assert_eq!(cleared.deleted, counted.to_clear, "{shape}: {cleared:?}");
            assert!(fs::symlink_metadata(&mark).unwrap().is_file() && read_mark(&mark).unwrap().is_some(), "{shape}: marked");
            fs::remove_file(&mark).unwrap();
        }
    }
    assert!(target.join("keep.txt").exists(), "nothing through the junction");
    fs::remove_dir_all(dir).unwrap();
}

/// A mark in use for a moment (being written) is read again: the save goes through. One in use
/// throughout fails this one save (said, not dropped quietly), and the next reads it again.
#[test]
fn a_mark_in_use_for_a_moment_is_read_again() {
    let (dir, base, _cleanup) = scratch("busy-mark");
    fs::create_dir_all(&base).unwrap();
    let mark = base.join(CLEARED_MARK);
    let at = SystemTime::now() - Duration::from_secs(600);
    fs::write(&mark, nanos(at).to_string()).unwrap();
    let hold = || fs::OpenOptions::new().read(true).share_mode(0).open(&mark).unwrap();
    // in use for a moment
    let held = hold();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        drop(held);
    });
    assert!(!cleared_since(&base, SystemTime::now()).unwrap(), "read again once it was let go");
    release.join().unwrap();
    assert!(cleared_since(&base, at - Duration::from_secs(1)).unwrap(), "and read right");
    // in use throughout: this save fails, nothing is refused for good
    let held = hold();
    assert!(cleared_since(&base, SystemTime::now()).is_err_and(|e| e.raw_os_error() == Some(32)));
    drop(held);
    let a = dir.join("a").display().to_string();
    prepare(&round(&a, 0), SystemTime::now(), false).save(&base, u64::MAX).unwrap();
    assert_eq!(list(&base).len(), 1);
    fs::remove_dir_all(dir).unwrap();
}

/// A damaged mark is read by the time it was written: a scan accepted before turned away, one
/// after saved.
#[test]
fn a_damaged_mark_is_read_by_when_it_was_written() {
    let (dir, base, _cleanup) = scratch("damaged-mark");
    let a = dir.join("a").display().to_string();
    prepare(&round(&a, 0), ago(900), false).save(&base, u64::MAX).unwrap();
    fs::write(base.join(CLEARED_MARK), b"not a number").unwrap();
    assert!(prepare(&round(&a, 1), ago(30), false).save(&base, u64::MAX).is_err_and(|e| cleared_meanwhile(&e)), "accepted before it was written");
    std::thread::sleep(Duration::from_millis(30));
    prepare(&round(&a, 2), SystemTime::now(), false).save(&base, u64::MAX).unwrap();
    assert_eq!(list(&base).len(), 2);
    fs::remove_dir_all(dir).unwrap();
}

/// Between the count and the clear a snapshot was rewritten in place (thinning writes a delta
/// whole): the clear doesn't take it for the one counted. It keeps it, and the counted base it is
/// built on. A Clear that deleted nothing leaves no mark: a scan accepted just before it is
/// still saved.
#[test]
fn a_snapshot_rewritten_since_the_count_is_kept_and_a_clear_of_nothing_leaves_no_mark() {
    let (dir, base, _cleanup) = scratch("rewritten");
    let a = dir.join("a").display().to_string();
    prepare(&round(&a, 0), ago(900), false).save(&base, u64::MAX).unwrap();
    prepare(&round(&a, 1), ago(800), false).save(&base, u64::MAX).unwrap();
    let counted = count(&base).unwrap();
    assert_eq!(counted.to_clear, 2);
    let delta = list(&base).into_iter().find(|e| e.delta).expect("the second is a delta");
    // rewritten whole: the same bytes, a new file
    let bytes = fs::read(&delta.file).unwrap();
    fs::remove_file(&delta.file).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    fs::write(&delta.file, &bytes).unwrap();
    let accepted = SystemTime::now();
    let cleared = clear_counted(&base, &counted).unwrap();
    assert_eq!((cleared.deleted, cleared.newer, cleared.held, cleared.left), (0, 1, 1, 2), "{cleared:?}");
    assert_eq!(list(&base).len(), 2);
    assert!(!base.join(CLEARED_MARK).exists(), "nothing deleted: no mark");
    prepare(&round(&a, 2), accepted - Duration::from_secs(1), false).save(&base, u64::MAX).unwrap();
    assert_eq!(list(&base).len(), 3, "a scan accepted before a Clear of nothing is saved");
    fs::remove_dir_all(dir).unwrap();
}

/// A Clear whose every deletion is refused (all in use) leaves the mark as it found it.
#[test]
fn a_clear_whose_deletions_all_fail_leaves_the_mark_as_it_was() {
    let (dir, base, _cleanup) = scratch("all-refused");
    let a = dir.join("a").display().to_string();
    prepare(&round(&a, 0), ago(900), false).save(&base, u64::MAX).unwrap();
    let earlier = nanos(SystemTime::now() - Duration::from_secs(3600)).to_string();
    fs::write(base.join(CLEARED_MARK), &earlier).unwrap();
    let counted = count(&base).unwrap();
    let e = list(&base).pop().unwrap();
    let open = fs::OpenOptions::new().read(true).share_mode(1).open(&e.file).unwrap();
    let cleared = clear_counted(&base, &counted).unwrap();
    drop(open);
    assert_eq!((cleared.deleted, cleared.left), (0, 1), "{cleared:?}");
    assert_eq!(fs::read_to_string(base.join(CLEARED_MARK)).unwrap(), earlier, "the mark as it was");
    fs::remove_dir_all(dir).unwrap();
}

/// A snapshot that couldn't be read when History was counted (in use) is still one the count
/// showed: Clear deletes it once it can.
#[test]
fn a_snapshot_unreadable_at_the_count_is_cleared() {
    let (dir, base, _cleanup) = scratch("unreadable-count");
    let a = dir.join("a").display().to_string();
    prepare(&round(&a, 0), ago(900), false).save(&base, u64::MAX).unwrap();
    let e = list(&base).pop().unwrap();
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&e.file).unwrap();
    let counted = count(&base).unwrap();
    drop(held);
    assert_eq!((counted.to_clear, counted.unreadable), (1, 1), "{counted:?}");
    let cleared = clear_counted(&base, &counted).unwrap();
    assert_eq!((cleared.deleted, cleared.newer), (1, 0), "{cleared:?}");
    assert!(list(&base).is_empty());
    fs::remove_dir_all(dir).unwrap();
}

/// The mark's staging file left by a Clear that stopped half way is swept once it is a day old;
/// one of today, and any other file, stays.
#[test]
fn a_clear_sweeps_the_marks_old_staging_file() {
    let (dir, base, _cleanup) = scratch("mark-staging");
    let a = dir.join("a").display().to_string();
    prepare(&round(&a, 0), ago(900), false).save(&base, u64::MAX).unwrap();
    let old = base.join("0123abcd-4567-89ef.tmp");
    let new = base.join("89abcdef-0123-4567.tmp");
    let other = base.join("notes.tmp");
    for f in [&old, &new, &other] {
        fs::write(f, b"x").unwrap();
    }
    for f in [&old, &other] {
        fs::OpenOptions::new().write(true).open(f).unwrap().set_modified(SystemTime::now() - Duration::from_secs(3 * DAY)).unwrap();
    }
    clear_counted(&base, &count(&base).unwrap()).unwrap();
    assert!(!old.exists(), "swept");
    assert!(new.exists() && other.exists(), "not a day old, or not a staging file");
    fs::remove_dir_all(dir).unwrap();
}

/// A scan whose time is when it started (an MCP scan) is decided by when it finished: a Clear
/// while it ran doesn't turn it away.
#[test]
fn a_scan_is_judged_by_when_it_was_accepted() {
    let (dir, base, _cleanup) = scratch("accepted");
    let a = dir.join("a").display().to_string();
    let started = ago(120);
    fs::create_dir_all(&base).unwrap();
    fs::write(base.join(CLEARED_MARK), nanos(SystemTime::now() - Duration::from_secs(60)).to_string()).unwrap();
    assert!(prepare(&round(&a, 0), started, false).save(&base, u64::MAX).is_err_and(|e| cleared_meanwhile(&e)), "by its start");
    prepare(&round(&a, 0), started, false).accepted_at(SystemTime::now()).save(&base, u64::MAX).unwrap();
    assert_eq!(list(&base).len(), 1);
    assert_eq!(list(&base)[0].taken, started, "the snapshot keeps the scan's own time");
    fs::remove_dir_all(dir).unwrap();
}

/// Read again under the lock, only a settings file read whole that says off is off.
#[test]
fn only_a_settings_file_that_says_off_switches_a_save_off() {
    let on = Retention::parse(|k| (k == "snapshots").then_some("1"));
    let off = Retention::parse(|_| None);
    let busy = || Err(io::Error::from_raw_os_error(32));
    assert!(Retention::still_on(|| Ok(on)));
    assert!(!Retention::still_on(|| Ok(off)));
    assert!(Retention::still_on(busy), "can't be read: the save keeps its policy");
    let tries = Cell::new(0);
    assert!(!Retention::still_on(|| { tries.set(tries.get() + 1); if tries.get() == 1 { busy() } else { Ok(off) } }), "read again a moment later");
}

/// The 8.3 short spelling of `p`, when the volume has short names (else `p` as it is).
fn short_form(p: &Path) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let wide: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut out = vec![0u16; 1024];
    // SAFETY: both buffers are valid for the lengths given.
    let n = unsafe { windows_sys::Win32::Storage::FileSystem::GetShortPathNameW(wide.as_ptr(), out.as_mut_ptr(), out.len() as u32) } as usize;
    if n == 0 || n >= out.len() { return p.to_path_buf(); }
    PathBuf::from(std::ffi::OsString::from_wide(&out[..n]))
}

/// A count made through one spelling of the snapshots folder and a Clear through another (its
/// case changed, a `\\?\` prefix, the 8.3 short name a CI runner's TEMP has) see the same
/// snapshots: the Clear deletes what was counted.
#[test]
fn a_clear_matches_its_count_whichever_spelling_the_folder_was_given_in() {
    let (dir, base, _cleanup) = scratch("spelling-of-the-snapshots-folder");
    let a = dir.join("a").display().to_string();
    let mut spellings: Vec<(String, PathBuf)> = vec![
        ("lower case".into(), PathBuf::from(base.display().to_string().to_lowercase())),
        ("upper case".into(), PathBuf::from(base.display().to_string().to_uppercase())),
        ("a \\\\?\\ prefix".into(), PathBuf::from(format!(r"\\?\{}", base.display()))),
    ];
    for i in 0..3 {
        prepare(&round(&a, i), ago(900 - 60 * i), false).save(&base, u64::MAX).unwrap();
    }
    let short = short_form(&base);
    if short != base {
        spellings.push(("the 8.3 short name".into(), short));
    } else {
        eprintln!("this volume has no 8.3 names: the short spelling is not tried here");
    }
    let unmark = || { let _ = fs::remove_file(base.join(CLEARED_MARK)); };
    for (what, spelling) in &spellings {
        unmark();
        prepare(&round(&a, 7), ago(300), false).save(&base, u64::MAX).unwrap();
        let counted = count(&base).unwrap();
        assert!(counted.to_clear > 0);
        let cleared = clear_counted(spelling, &counted).unwrap();
        assert_eq!((cleared.deleted, cleared.newer), (counted.to_clear, 0), "{what}: {}", spelling.display());
        assert!(list(&base).is_empty(), "{what}");
        // and the other way round: counted through it, cleared through the folder as made
        unmark();
        prepare(&round(&a, 8), ago(200), false).save(spelling, u64::MAX).unwrap();
        let counted = count(spelling).unwrap();
        assert!(counted.shown_files().iter().all(|f| f.starts_with(counted.shown_files()[0].parent().unwrap())));
        let cleared = clear_counted(&base, &counted).unwrap();
        assert_eq!((cleared.deleted, cleared.newer), (counted.to_clear, 0), "{what}, the other way: {cleared:?}");
    }
    fs::remove_dir_all(dir).unwrap();
}
