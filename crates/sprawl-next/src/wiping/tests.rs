use super::*;
use crate::deleting::{Btn, Deleting};
use crate::{Marks, Page};
use sprawl_advisor::clean::Outcome;
use sprawl_core::local::OwnedDir;
use sprawl_shell::settings::Settings;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(5);

fn drive(root: &str, kind: u32) -> Drive {
    Drive { root: root.into(), label: String::new(), kind }
}

fn window() -> Next {
    let mut n = Next::new(Page::new(true, false, &Settings::default(), false), None, Vec::new(), false, None, Marks::default());
    n.page.header.set_drives(vec![drive(r"E:\", 3), drive(r"F:\", 3)], None);
    n
}

fn ask(n: &mut Next, recheck: impl FnOnce() -> Result<Worker, Refusal> + 'static) {
    n.wipe_command_with(|| vec![drive(r"E:\", 3)], |root| {
        assert_eq!(root, Path::new(r"E:\"));
        Ok(Approval { letter: "E:".into(), question: "Review for the first volume".into(), recheck: Box::new(recheck) })
    });
}

fn answer(n: &mut Next, btn: Btn) -> bool {
    let scene = n.delete_scene();
    let close = n.page.deleting.answer(&scene, btn);
    n.delete_settle();
    close
}

#[test]
fn the_row_overrides_the_scan_and_picker_and_the_scan_overrides_the_picker() {
    struct Selected(PathBuf);
    impl crate::tabs::Body for Selected {
        fn primary_path(&self) -> Option<PathBuf> { Some(self.0.clone()) }
        fn paint(&mut self, _: &mut mdshared_ui::gfx::Painter, _: mdshared_ui::gfx::Rect, _: &crate::tabs::Frame) {}
    }
    let mut n = window();
    let mut roots = Vec::new();
    let mut review = |n: &mut Next| {
        n.wipe_command_with(|| vec![drive(r"E:\", 3), drive(r"F:\", 3), drive(r"G:\", 3)], |root| {
            roots.push(root.to_path_buf());
            Err(Refusal::new("fixture".into()))
        });
        n.page.deleting.modals.clear();
    };
    review(&mut n);
    let temp = OwnedDir::create_in(&std::env::temp_dir(), "sprawl-next-wipe-drive").unwrap();
    let mut tree = sprawl_core::scan_std(temp.path(), |_| {}).unwrap();
    tree.root_path = PathBuf::from(r"F:\scanned");
    n.page.tree = Some(Arc::new(tree));
    review(&mut n);
    n.page.tab = crate::page::TREE_TAB;
    n.page.slots[crate::page::TREE_TAB] = crate::tabs::Slot::built(Selected(r"G:\folder\file".into()));
    review(&mut n);
    assert_eq!(roots, [PathBuf::from(r"E:\"), PathBuf::from(r"F:\"), PathBuf::from(r"G:\")]);
}

#[test]
fn refuses_network_and_device_paths_and_nonfixed_or_missing_drive_letters() {
    for path in [r"\\server\share\dir", r"\\?\E:\dir", r"\\.\E:\dir"] {
        let Err(why) = drive_root(Some(Path::new(path)), Some(r"F:\".into()), || panic!("no fallback drive")) else { panic!("{path}") };
        assert!(why.text.contains("isn't on a local drive"));
    }
    for kind in [0, 1, 2, 4, 5, 6] {
        let Err(why) = drive_root(Some(Path::new(r"e:\dir")), None, || vec![drive(r"E:\", kind)]) else { panic!("accepted drive type {kind}") };
        assert!(why.text.contains("isn't a fixed local drive"));
    }
    let Err(why) = drive_root(None, Some(r"E:\".into()), || vec![drive(r"F:\", 3)]) else { panic!("accepted missing drive") };
    assert!(why.text.contains("isn't a drive Sprawl can see"));
    let Err(why) = drive_root(None, None, || panic!("nothing picked")) else { panic!("accepted no drive") };
    assert!(why.text.contains("Pick a drive"));
}

#[test]
fn the_busy_checks_apply_before_review_and_again_at_yes() {
    let mut n = window();
    for why in [BUSY, sprawl_shell::manual_delete::READING_TIMES] {
        n.saves = why != BUSY;
        n.page.date_reading = why != BUSY;
        n.wipe_command_with(|| panic!("drive inventory was called"), |_| panic!("reviewed while busy"));
        assert!(matches!(n.page.deleting.modals.pop_front(), Some(Modal::Notice { text, .. }) if text == why));
    }
    n.page.date_reading = false;
    ask(&mut n, || panic!("volume rechecked while an update is applying"));
    n.updater.applying = true;
    assert!(!answer(&mut n, Btn::Yes));
    assert!(!n.page.deleting.card());
    assert!(matches!(n.page.deleting.modals.pop_front(), Some(Modal::Notice { text, .. }) if text.contains("Nothing was wiped")));

    n.updater.applying = false;
    n.page.deleting.pretend_running();
    n.wipe_command_with(|| panic!("looked for drives during a Delete"), |_| panic!("reviewed during a Delete"));
    assert!(matches!(n.page.deleting.modals.pop_front(), Some(Modal::Notice { text, .. }) if text == BUSY));
}

#[test]
fn confirmation_defaults_to_no_and_rechecks_scratch_before_starting() {
    let mut n = window();
    ask(&mut n, || panic!("rechecked after declining"));
    let modal = n.page.deleting.modals.front_mut().unwrap();
    assert!(modal.two_buttons() && !modal.ui().on_yes);
    assert!(matches!(modal, Modal::ConfirmWipe { approval, .. } if approval.title() == "Wipe free space on E:?"));
    assert!(n.delete_hold_close(&mut |_, _, _| panic!("asked to stop before the wipe started")));
    assert!(!answer(&mut n, Btn::No));
    assert!(!n.page.deleting.card());

    let temp = OwnedDir::create_in(&std::env::temp_dir(), "sprawl-next-wipe-confirm").unwrap();
    let scratch = temp.path().join("EFSTMPWP");
    let check = scratch.clone();
    ask(&mut n, move || {
        let plan = WipePlan { marker: check.with_extension("marker"), scratch_present: check.exists(), scratch: check, marker_refusal: None };
        Err(Refusal { title: "Free space wipe not started", text: plan.refusal().expect("scratch was created after asking") })
    });
    std::fs::create_dir(&scratch).unwrap();
    assert!(!answer(&mut n, Btn::Yes));
    assert!(!n.page.deleting.card());
    assert!(matches!(n.page.deleting.modals.pop_front(), Some(Modal::Notice { title, text, .. }) if title == "Free space wipe not started" && text.contains("EFSTMPWP")));
    assert!(scratch.is_dir());
}

#[test]
fn stop_and_close_waits_for_cipher_and_requires_review_of_leftover_scratch() {
    let mut n = window();
    let (wake, woke) = mpsc::channel();
    n.page.deleting = Deleting::with(Arc::new(sprawl_shell::manual_delete::Live), Arc::new(move || { let _ = wake.send(()); }));
    let shared = std::rc::Rc::new(std::cell::RefCell::new(crate::cleaners_page::CleanersPage::with_policy(crate::cleaners_page::Policy::SEALED)));
    n.page.slots[crate::page::CLEANERS_TAB] = crate::tabs::Slot::built(crate::advisor_page::CleanersTab(shared.clone()));
    let temp = OwnedDir::create_in(&std::env::temp_dir(), "sprawl-next-wipe-stop").unwrap();
    let scratch = temp.path().join("EFSTMPWP");
    let worker_scratch = scratch.clone();
    let (ready, running) = mpsc::channel();
    let (release, released) = mpsc::channel();
    ask(&mut n, move || Ok(Box::new(move |stop| {
        std::fs::create_dir(&worker_scratch).unwrap();
        std::fs::write(worker_scratch.join("fixture"), b"tiny scratch").unwrap();
        ready.send(()).unwrap();
        released.recv_timeout(WAIT).unwrap();
        assert!(stop.load(Ordering::Relaxed));
        Wiped { outcome: Outcome { stopped: true, ..Default::default() }, ok: false, left_before_start: false, scratch_left: Some(worker_scratch) }
    })));
    n.page.header.set_drives(vec![drive(r"F:\", 3)], None);
    assert!(!answer(&mut n, Btn::Yes));
    running.recv_timeout(WAIT).unwrap();
    assert!(shared.borrow().flow.file_op);
    assert!(n.update_busy() && n.file_operation_running());
    assert!(n.begin_scan(crate::Source::Folder(temp.path().into())).is_none());
    assert_eq!(n.page.deleting.card_words().unwrap().0, "Free space wipe for the volume reviewed as E:...");

    assert!(n.delete_hold_close(&mut |title, words, button| {
        assert_eq!((title, words, button), CLOSE_QUESTION);
        false
    }));
    assert!(!n.page.deleting.wipe.as_ref().unwrap().stop.load(Ordering::Relaxed));
    n.page.deleting.stop();
    assert_eq!(n.page.deleting.card_words().unwrap().0, "Stopping cipher...");
    assert!(n.delete_hold_close(&mut |_, _, _| true));
    assert!(n.delete_hold_close(&mut |_, _, _| panic!("asked again while stopping")));
    assert!(!n.delete_background(), "must wait for the worker");
    release.send(()).unwrap();
    woke.recv_timeout(WAIT).unwrap();
    assert!(!n.delete_background(), "must show the result first");
    assert!(!n.page.deleting.card() && !shared.borrow().flow.file_op);
    assert!(matches!(n.page.deleting.modals.front(), Some(Modal::WipeResult { title: "Free space wiping stopped", close: true, .. })));
    assert!(scratch.join("fixture").is_file());
    assert!(n.delete_hold_close(&mut |_, _, _| panic!("cannot skip the result")));
    assert!(answer(&mut n, Btn::Yes));
}

#[test]
fn clean_completion_and_uncertain_worker_outcomes_are_reported() {
    for (close_after, unconfirmed, has_note, disconnected, title) in [
        (false, false, false, false, Some("Free space wiped")),
        (false, false, false, true, Some("Free space wipe ended unexpectedly")),
        (true, false, false, false, None),
        (true, false, false, true, None),
        (true, true, false, false, Some("Free space wipe: end not confirmed")),
        (true, false, true, false, Some("Free space wiped")),
    ] {
        let mut n = window();
        let (tx, result) = mpsc::channel();
        if !disconnected {
            let notes = if has_note { vec!["The private mount could not be detached.".into()] } else { Vec::new() };
            tx.send(Wiped { outcome: Outcome { notes, tool_unconfirmed: unconfirmed, ..Default::default() }, ok: !unconfirmed, left_before_start: false, scratch_left: None }).unwrap();
        }
        drop(tx);
        let stop = Arc::new(AtomicBool::new(false));
        n.page.deleting.wipe = Some(Run { letter: "E:".into(), stop: stop.clone(), close_after: false, result });
        if close_after {
            assert!(n.delete_hold_close(&mut |_, _, _| true));
            assert!(stop.load(Ordering::Relaxed));
        }
        assert_eq!(n.delete_background(), close_after && title.is_none());
        assert!(!n.page.deleting.card());
        if let Some(expected) = title {
            let Some(Modal::WipeResult { title, close, .. }) = n.page.deleting.modals.front() else { panic!("missing result") };
            assert_eq!((*title, *close), (expected, close_after));
            assert!(!answer(&mut n, Btn::No));
        } else {
            assert!(!n.page.deleting.modal());
        }
    }
}

#[test]
fn startup_sweeps_before_inspection_and_sealed_runs_touch_nothing() {
    assert!(start_recovery(false, || panic!("mount sweep in a sealed run"),
        || panic!("disk inspection in a sealed run"), |_| panic!("notice in a sealed run")).is_none());

    let temp = OwnedDir::create_in(&std::env::temp_dir(), "sprawl-next-wipe-startup").unwrap();
    let root = temp.path().to_path_buf();
    let owned_mount = root.join("owned-mount");
    let scratch = root.join("EFSTMPWP");
    std::fs::create_dir(&owned_mount).unwrap();
    std::fs::create_dir(&scratch).unwrap();
    let (send, recv) = mpsc::channel();
    start_recovery(true,
        || std::fs::remove_dir(&owned_mount).unwrap(),
        move || {
            assert!(!root.join("owned-mount").exists());
            let shrink = vec![root.join("fixture.vhdx")];
            WipeLeftovers { scratch: overwrite::leftover_scratch(&[root]), shrink }
        },
        move |found| send.send(found).unwrap(),
    ).unwrap().join().unwrap();
    let found = recv.recv_timeout(WAIT).unwrap();
    assert_eq!(found.scratch.as_slice(), std::slice::from_ref(&scratch));
    assert_eq!(found.shrink, [temp.path().join("fixture.vhdx")]);
    assert!(scratch.is_dir());
}
