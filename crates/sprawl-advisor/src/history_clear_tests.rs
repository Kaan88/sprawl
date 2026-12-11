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
    let (dir, base) = scratch("clear-race");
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
    let (dir, base) = scratch("off-race");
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
    let (dir, base) = scratch("clear-two-windows");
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
    let (dir, base) = scratch("clear-only-own");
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
    let (dir, base) = scratch("clear-unmarked");
    let a = dir.join("a").display().to_string();
    prepare(&round(&a, 0), ago(600), false).save(&base, u64::MAX).unwrap();
    // a folder where the mark goes: the mark can't replace it
    fs::create_dir_all(base.join(CLEARED_MARK)).unwrap();
    let counted = count(&base).unwrap();
    assert_eq!(counted.to_clear, 1);
    assert!(clear_counted(&base, &counted).is_err());
    assert_eq!(list(&base).len(), 1, "nothing deleted");
    fs::remove_dir_all(dir).unwrap();
}

/// A mark ahead of the clock (the clock was set back since the clear) doesn't stop saves.
#[test]
fn a_mark_from_the_future_does_not_stop_history() {
    let (dir, base) = scratch("clear-future");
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
