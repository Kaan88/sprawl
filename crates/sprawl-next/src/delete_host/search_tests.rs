use super::tests::{click_yes, until};
use super::*;
use sprawl_core::local::OwnedDir;
use sprawl_shell::drives::{drive_root, VolumeStamp};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, SystemTime};

use crate::{find, Marks, Page};
use sprawl_shell::settings::Settings;

struct Probes {
    root: PathBuf,
    drive: AtomicU32,
    changed_id: AtomicBool,
    identity_reads: AtomicUsize,
    change_id_after: AtomicUsize,
    zero_volume: AtomicBool,
    incomplete: AtomicBool,
    no_bin: bool,
}

impl Probes {
    fn stamped(&self, path: &Path, serial: u32) -> VolumeStamp {
        assert!(path.starts_with(&self.root), "unexpected fixture target {}", path.display());
        VolumeStamp { root: drive_root(path).unwrap(), identity: Some((serial, "test drive".into())), network: None }
    }
}

impl search_delete::Checks for Probes {
    fn stamp(&self, path: &Path) -> Option<VolumeStamp> {
        Some(self.stamped(path, self.drive.load(Ordering::Relaxed)))
    }

    fn identity(&self, file: &std::fs::File) -> std::io::Result<(u64, u128)> {
        let (volume, id) = search_delete::Live.identity(file)?;
        let count = self.identity_reads.fetch_add(1, Ordering::Relaxed);
        let changed = self.changed_id.load(Ordering::Relaxed) || count >= self.change_id_after.load(Ordering::Relaxed);
        Ok((if self.zero_volume.load(Ordering::Relaxed) { 0 } else { volume }, id ^ u128::from(changed)))
    }

    fn no_bin(&self, path: &Path) -> Option<String> {
        (self.no_bin || path.file_name().is_some_and(|name| name == "item-usb.bin")).then(|| "the test drive has no Recycle Bin".into())
    }

    fn inventory(&self, pin: sprawl_core::local::Directory, progress: &sprawl_core::Progress, stop: &(dyn Fn() -> bool + Sync)) -> std::io::Result<sprawl_core::Tree> {
        let mut tree = search_delete::Live.inventory(pin, progress, stop)?;
        tree.errors += u64::from(self.incomplete.load(Ordering::Relaxed));
        Ok(tree)
    }
}

struct TestEffects {
    bin: PathBuf,
    keeps: Vec<PathBuf>,
    gate: Option<Gate>,
    policy_reads: AtomicUsize,
    late_keep: Option<(usize, PathBuf)>,
}

struct Gate {
    at: usize,
    arrived: mpsc::Sender<()>,
    resume: Mutex<mpsc::Receiver<()>>,
}

impl md::Effects for TestEffects {
    fn exclusions(&self) -> Vec<PathBuf> { Vec::new() }

    fn refresh_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String> {
        keep.extend(self.keeps.iter().cloned());
        let at = self.policy_reads.fetch_add(1, Ordering::Relaxed);
        if let Some((after, path)) = &self.late_keep {
            if at >= *after { keep.push(path.clone()); }
        }
        if let Some(gate) = &self.gate {
            if at == gate.at {
                gate.arrived.send(()).map_err(|err| err.to_string())?;
                gate.resume.lock().unwrap().recv_timeout(Duration::from_secs(5)).map_err(|err| err.to_string())?;
            }
        }
        Ok(())
    }

    fn bin_for(&self, path: &Path) -> Result<sprawl_advisor::recycle::Bin, String> {
        assert!(path.starts_with(self.bin.parent().unwrap()));
        let drive = drive_root(&self.bin).unwrap();
        sprawl_advisor::recycle::Bin::new(self.bin.clone(), drive.trim_end_matches('\\').into(), 1 << 30)
    }
}

struct Fixture {
    dir: OwnedDir,
    files: PathBuf,
    bin: PathBuf,
    probes: Arc<Probes>,
}

impl Fixture {
    fn new(contents: &[(&str, &[u8])], no_bin: bool) -> Self {
        let dir = OwnedDir::create_in(&std::env::temp_dir(), "sprawl-other-del").unwrap();
        let files = dir.path().join("indexed");
        let bin = dir.path().join("bin");
        std::fs::create_dir(&files).unwrap();
        std::fs::create_dir(&bin).unwrap();
        for &(rel, data) in contents {
            let path = files.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, data).unwrap();
        }
        let probes = Arc::new(Probes {
            root: dir.path().to_path_buf(), drive: AtomicU32::new(1), changed_id: AtomicBool::new(false),
            identity_reads: AtomicUsize::new(0), change_id_after: AtomicUsize::new(usize::MAX), no_bin,
            zero_volume: AtomicBool::new(false), incomplete: AtomicBool::new(false),
        });
        Self { dir, files, bin, probes }
    }

    fn effects(&self) -> TestEffects {
        TestEffects { bin: self.bin.clone(), keeps: Vec::new(), gate: None, policy_reads: AtomicUsize::new(0), late_keep: None }
    }

    fn place(&self, saved: bool) -> Arc<find::Place> {
        let mut place = find::scan(&self.files, &[]).unwrap();
        if saved {
            place.saved = Some(SystemTime::now());
            place.read_since = None;
        } else {
            place.volume = Some(self.probes.stamped(&self.files, 1));
        }
        Arc::new(place)
    }

    fn window(&self, places: Vec<Arc<find::Place>>, query: &str, fx: TestEffects) -> Next {
        let mut n = Next::new(Page::new(true, false, &Settings::default(), false), None, Vec::new(), false, None, Marks::default());
        n.page.deleting = crate::deleting::Deleting::with(Arc::new(fx), Arc::new(|| {}));
        n.page.deleting.search_checks = self.probes.clone();
        n.page.tab = page::SEARCH_TAB;
        n.set_launch_query(Some(query));
        n.page.places = places;
        self.publish(&mut n, query, 1);
        n
    }

    fn publish(&self, n: &mut Next, query: &str, gen: u64) {
        let mut hits = find::search(&n.page.places, query, Default::default(), n.page.sort(), gen, &AtomicBool::new(false)).unwrap();
        hits.place_gen = n.page.place_gen;
        assert!(n.page.set_hits(hits, gen));
    }
}

fn review(n: &mut Next, permanent: bool) -> (String, bool) {
    n.page.toggle_all();
    n.delete_command(permanent);
    until(n, |n| n.page.deleting.modal());
    match n.page.deleting.modals.front().unwrap() {
        Modal::Other { review, .. } => (review.text.clone(), review.permanent),
        Modal::Notice { text, .. } => panic!("expected a confirmation: {text}"),
        _ => panic!("expected an other-place review"),
    }
}

fn notice(n: &Next) -> &str {
    match n.page.deleting.modals.front() {
        Some(Modal::Notice { text, .. }) => text,
        _ => panic!("expected a notice"),
    }
}

#[test]
fn search_delete_and_free_space_wipe_keep_each_others_busy_refusals() {
    let fx = Fixture::new(&[("item.bin", b"keep")], false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    n.page.toggle_all();
    n.delete_command(true);
    assert!(n.page.deleting.card());
    let scene = n.wipe_scene();
    assert_eq!(n.page.deleting.wipe_busy(&scene).as_deref(), Some(md::CHECKING));
    until(&mut n, |n| n.page.deleting.modal());
    assert!(matches!(n.page.deleting.modals.front(), Some(Modal::Other { .. })));
    assert!(n.page.deleting.modals.front().unwrap().two_buttons());

    let (_tx, result) = mpsc::channel();
    n.page.deleting.wipe = Some(crate::wiping::Run {
        letter: "E:".into(), stop: Arc::default(), close_after: false, result,
        cleanup: Default::default(), pending: None, mount_cleanup: Default::default(),
    });
    click_yes(&mut n);
    assert!(n.page.deleting.run.is_none());
    assert!(n.page.deleting.wipe.is_some());
    assert_eq!(notice(&n), md::BUSY);
    assert!(fx.files.join("item.bin").is_file());
}

#[test]
fn search_delete_and_overwrite_keep_each_others_busy_refusals() {
    let external = Fixture::new(&[("external.bin", b"keep")], false);
    let on_scan = Fixture::new(&[("current.bin", b"keep too")], false);
    let mut n = external.window(vec![external.place(false)], "external", external.effects());
    let tree = Arc::new(sprawl_core::walk::inventory(&on_scan.files, &sprawl_core::Progress::new()).unwrap());
    let current = on_scan.files.join("current.bin");
    let node = sprawl_advisor::find_path(&tree, &current).unwrap();
    n.page.tree = Some(tree);
    n.page.toggle_all();
    n.delete_command(true);
    assert!(n.page.deleting.card());

    let scene = n.delete_scene();
    let row = n.view_row_path(current.clone());
    n.page.deleting.overwrite(&scene, vec![(node, row)]);
    assert_eq!(notice(&n), md::CHECKING);
    n.answer_delete_sheet(Btn::No, true, |_, _| panic!("dismissing the refusal closed the window"));
    until(&mut n, |n| n.page.deleting.modal());
    assert!(matches!(n.page.deleting.modals.front(), Some(Modal::Other { .. })));

    n.page.deleting.pretend_running();
    n.page.deleting.run.as_mut().unwrap().verb = md::DeleteVerb::Overwrite;
    click_yes(&mut n);
    assert!(n.page.deleting.running_overwrite());
    assert_eq!(notice(&n), md::BUSY);
    assert_eq!(std::fs::read(external.files.join("external.bin")).unwrap(), b"keep");
    assert_eq!(std::fs::read(current).unwrap(), b"keep too");
}

#[test]
fn live_drive_folder_and_picked_child_are_one_review_and_confirmed_gone_results_leave_search() {
    let fx = Fixture::new(&[(r"item-folder\item-child.bin", b"test"), ("item-other.bin", b"abc")], false);
    let place = fx.place(false);
    let mut n = fx.window(Vec::new(), "item", fx.effects());
    n.page.more.push_place_for_test(Arc::new(sprawl_shell::search_places::Place {
        volume: place.volume.clone(), ix: place.ix.clone(), as_of: None, read_at: SystemTime::now(),
        errors: 0, drive: drive_root(&fx.files),
    }));
    n.sync_search_places();
    fx.publish(&mut n, "item", 2);
    assert_eq!(n.page.hits.rows.len(), 3);
    let (text, permanent) = review(&mut n, true);
    assert!(permanent && text.contains("Delete these 2 items permanently"), "{text}");
    assert!(text.contains("in 1 file") && !text.contains("item-child"), "{text}");
    assert!(fx.files.join(r"item-folder\item-child.bin").exists());
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(!fx.files.join("item-folder").exists());
    assert!(!fx.files.join("item-other.bin").exists());
    assert!(n.page.rereads.search_refusal([&*place].into_iter()).is_some());
    n.sync_search_places();
    fx.publish(&mut n, "item", 3);
    assert!(n.page.hits.rows.is_empty());
}

#[test]
fn indexed_folder_review_shows_live_and_indexed_values_and_keeps_new_items() {
    let fx = Fixture::new(&[(r"item-folder\old.bin", b"test")], false);
    let saved = fx.place(false);
    std::fs::write(fx.files.join(r"item-folder\before.bin"), b"live").unwrap();
    let mut n = fx.window(vec![saved], "item-folder", fx.effects());
    let (text, _) = review(&mut n, true);
    assert!(text.contains("in 2 files") && text.contains("earlier read") && text.contains("in 1 file"), "{text}");
    let late = fx.files.join(r"item-folder\late.bin");
    std::fs::write(&late, b"new").unwrap();
    // Give the new file a write time beyond the check even on a coarse clock.
    std::fs::File::options().write(true).open(&late).unwrap().set_modified(SystemTime::now() + Duration::from_secs(3)).unwrap();
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(late.exists());
    assert!(notice(&n).contains("left alone"), "{}", notice(&n));
}

#[test]
fn indexed_item_identity_is_required_again_after_confirmation() {
    let fx = Fixture::new(&[("item-one.bin", b"test")], false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    review(&mut n, true);
    fx.probes.changed_id.store(true, Ordering::Relaxed);
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(fx.files.join("item-one.bin").exists());
    assert!(notice(&n).contains("changed since Sprawl checked"));
}

#[test]
fn the_opened_handle_must_still_be_the_prepared_item_after_the_path_precheck() {
    let fx = Fixture::new(&[("item-one.bin", b"test")], false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    review(&mut n, true);
    assert_eq!(fx.probes.identity_reads.load(Ordering::Relaxed), 1);
    // Preparation, the confirmation pass and the worker's path precheck agree. The identity
    // read on the DELETE handle is the first one to see a different item.
    fx.probes.change_id_after.store(3, Ordering::Relaxed);
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert_eq!(fx.probes.identity_reads.load(Ordering::Relaxed), 4);
    assert!(fx.files.join("item-one.bin").exists());
    assert!(notice(&n).contains("changed since Sprawl checked"));
}

#[test]
fn live_drive_stamp_disagreement_refuses_duplicate_origins() {
    let fx = Fixture::new(&[("item-one.bin", b"test")], false);
    let duplicate = fx.place(false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    n.page.hits.places.push(duplicate);
    n.page.hits.rows.push((1, n.page.hits.rows[0].1));
    n.page.toggle_all();
    fx.probes.drive.store(2, Ordering::Relaxed);
    n.delete_command(true);
    until(&mut n, |n| n.page.deleting.modal());
    assert!(notice(&n).contains("drive has changed"), "{}", notice(&n));
    assert!(fx.files.join("item-one.bin").exists());
}

#[test]
fn a_mixed_selection_and_an_other_place_folder_containing_the_scan_are_refused() {
    let fx = Fixture::new(&[(r"item-folder\item-live.bin", b"test")], false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    let tree = Arc::new(sprawl_core::scan(&fx.files.join("item-folder"), |_| {}).unwrap());
    n.page.tree = Some(tree.clone());
    let on_scan = Arc::new(find::of_scan(tree));
    n.page.hits.places.push(on_scan);
    n.page.hits.rows.push((1, 1));
    n.page.toggle_all();
    n.delete_command(true);
    assert_eq!(notice(&n), search_delete::MIXED);
    assert!(!n.page.deleting.checking());
    n.page.deleting.modals.clear();
    n.page.clear_picks();
    n.page.cursor = n.page.hits.rows.iter().position(|&row| {
        let (place, id) = n.page.hits.item(row).unwrap();
        !place.scan && place.ix.is_dir(id)
    });
    n.delete_command(true);
    until(&mut n, |n| n.page.deleting.modal());
    assert!(notice(&n).contains("holds, the scan on screen"));
    assert!(fx.files.join(r"item-folder\item-live.bin").exists());
}

#[test]
fn changed_metadata_missing_and_reparse_targets_are_left_out_of_the_review() {
    let fx = Fixture::new(&[
        ("item-size", b"1"), ("item-date", b"2"), ("item-kind", b"3"),
        ("item-missing", b"4"), (r"item-link\old", b"5"), ("item-ok", b"6"),
    ], false);
    let saved = fx.place(false);
    std::fs::write(fx.files.join("item-size"), b"different").unwrap();
    let date = std::fs::File::options().write(true).open(fx.files.join("item-date")).unwrap();
    date.set_modified(SystemTime::now() - Duration::from_secs(86400)).unwrap();
    drop(date);
    for name in ["item-kind", "item-missing", "item-link"] {
        std::fs::rename(fx.files.join(name), fx.dir.path().join(name)).unwrap();
    }
    std::fs::create_dir(fx.files.join("item-kind")).unwrap();
    let junction = std::process::Command::new("cmd").args(["/c", "mklink", "/J"])
        .arg(fx.files.join("item-link")).arg(fx.dir.path().join("item-link")).output().unwrap();
    assert!(junction.status.success(), "{}", String::from_utf8_lossy(&junction.stdout));
    let mut n = fx.window(vec![saved], "item", fx.effects());
    let (text, _) = review(&mut n, true);
    for why in ["size or date", "became a folder", "isn't there", "reparse point"] {
        assert!(text.contains(why), "{text}");
    }
    assert!(text.contains("Delete this file") && text.contains("item-ok"), "{text}");
    n.answer_delete_sheet(Btn::No, true, |_, _| panic!("cancelling Delete must not close the window"));
    assert!(fx.files.join("item-ok").exists());
}

#[test]
fn protected_names_are_refused_both_directly_and_inside_a_measured_folder() {
    let fx = Fixture::new(&[(r"item-folder\Default\Login Data", b"protected")], false);
    for (query, why) in [("item-folder", "it holds"), ("Login Data", "is protected")] {
        let mut n = fx.window(vec![fx.place(false)], query, fx.effects());
        n.page.toggle_all();
        n.delete_command(true);
        until(&mut n, |n| n.page.deleting.modal());
        assert!(notice(&n).contains(why), "{query}: {}", notice(&n));
    }
    assert!(fx.files.join(r"item-folder\Default\Login Data").exists());
}

#[test]
fn the_recycle_review_leaves_out_drives_without_a_bin_and_recycles_into_the_test_bin() {
    let fx = Fixture::new(&[("item-fixed.bin", b"one"), ("item-usb.bin", b"two")], false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    let (text, permanent) = review(&mut n, false);
    assert!(!permanent && text.contains("Recycle Bin?") && text.contains("item-usb.bin"), "{text}");
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(!fx.files.join("item-fixed.bin").exists());
    assert!(fx.files.join("item-usb.bin").exists());
    assert_eq!(std::fs::read_dir(&fx.bin).unwrap().count(), 2);
}

fn recycle_first_result(fx: &Fixture, n: &mut Next) {
    let (text, permanent) = review(n, false);
    assert!(!permanent && text.contains("item1.bin"), "{text}");
    n.answer_delete_sheet(Btn::No, true, |_, _| unreachable!());
    assert!(fx.files.join("item1.bin").exists());
    n.delete_command(false);
    until(n, |n| n.page.deleting.modal());
    click_yes(n);
    until(n, |n| n.page.deleting.run.is_none());
    assert!(!fx.files.join("item1.bin").exists());
    assert!(fx.files.join("item2.bin").exists());
    n.set_launch_query(Some("item2"));
    fx.publish(n, "item2", 2);
}

#[test]
fn a_second_delete_on_the_same_unrefreshed_drive_explains_the_refusal() {
    let fx = Fixture::new(&[("item1.bin", b"one"), ("item2.bin", b"two")], false);
    let mut n = fx.window(vec![fx.place(false)], "item1", fx.effects());
    recycle_first_result(&fx, &mut n);
    n.page.cursor = Some(0);
    n.delete_command(false);
    assert!(matches!(n.page.deleting.modals.front(), Some(Modal::Notice { title, .. }) if title == "Not deleted"));
    assert!(notice(&n).contains("out of date") && notice(&n).contains("Refresh"));
    n.answer_delete_sheet(Btn::No, true, |_, _| unreachable!());

    n.page.toggle_all();
    let layout = n.page.lay(page::SIZE.0, page::SIZE.1);
    n.fire_search(Instant::now(), page::Hover::DeleteBtn, &layout);
    assert!(notice(&n).contains("Refresh"));
    assert!(n.page.deleting.prep.is_none() && fx.files.join("item2.bin").exists());
}

struct DenyListing(PathBuf);

impl DenyListing {
    fn new(path: PathBuf) -> Self {
        std::fs::create_dir_all(&path).unwrap();
        let output = std::process::Command::new("icacls").arg(&path).args(["/deny", "*S-1-1-0:(RD)"]).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        Self(path)
    }
}

impl Drop for DenyListing {
    fn drop(&mut self) {
        let _ = std::process::Command::new("icacls").arg(&self.0).arg("/reset").output();
    }
}

fn read_drive(fx: &Fixture, n: &mut Next, query: &str, errors: u64, gen: u64) {
    let root = fx.files.clone();
    let drive = root.to_string_lossy().into_owned();
    let stamp = fx.probes.stamped(&root, 1);
    assert!(n.page.more.read_drive_using(drive, Vec::new, move |_| Some(stamp.clone()), move |progress| {
        sprawl_core::walk::inventory(&root, progress)
    }));
    let deadline = Instant::now() + Duration::from_secs(5);
    while n.page.more.is_reading() {
        n.poll_search_reads();
        assert!(Instant::now() < deadline, "drive Refresh did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(n.page.places.len(), 1);
    assert_eq!(n.page.places[0].errors, errors);
    fx.publish(n, query, gen);
}

#[test]
fn refreshing_after_recycle_clears_staleness_with_an_unreadable_bin_branch() {
    let fx = Fixture::new(&[("item1.bin", b"one"), ("item2.bin", b"two")], false);
    let mut n = fx.window(Vec::new(), "item1", fx.effects());
    read_drive(&fx, &mut n, "item1", 0, 1);
    let first_slot = n.page.places[0].slot.unwrap();
    recycle_first_result(&fx, &mut n);
    let _unreadable = DenyListing::new(fx.files.join(r"$Recycle.Bin\S-1-5-21-test"));
    read_drive(&fx, &mut n, "item2", 1, 3);
    assert!(n.page.more.place(first_slot).is_none(), "Refresh replaced the drive index");
    assert!(n.page.rereads.note(n.page.places.iter().map(Arc::as_ref)).is_none());

    n.set_launch_query(Some("recycle"));
    fx.publish(&mut n, "recycle", 4);
    assert_eq!(n.page.hits.rows.len(), 1);
    n.page.cursor = Some(0);
    n.delete_command(true);
    assert!(notice(&n).contains("folder that could not be read"));
    n.answer_delete_sheet(Btn::No, true, |_, _| unreachable!());

    n.set_launch_query(Some("item2"));
    fx.publish(&mut n, "item2", 5);
    let (text, permanent) = review(&mut n, false);
    assert!(!permanent && text.contains("item2.bin"), "{text}");
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(!fx.files.join("item2.bin").exists());
    assert_eq!(std::fs::read_dir(&fx.bin).unwrap().count(), 4);
}

#[test]
fn delete_without_a_bin_requires_explicit_permanent_confirmation() {
    let fx = Fixture::new(&[("item-usb.bin", b"two")], true);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    let (text, permanent) = review(&mut n, false);
    assert!(permanent && text.contains("There is no Recycle Bin") && text.contains("permanently?"), "{text}");
    assert!(fx.files.join("item-usb.bin").exists());
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(!fx.files.join("item-usb.bin").exists());
    assert_eq!(std::fs::read_dir(&fx.bin).unwrap().count(), 0);
}

#[test]
fn cancelling_preparation_or_changing_the_answer_during_check_or_confirmation_deletes_nothing() {
    let fx = Fixture::new(&[("item-one.bin", b"one")], false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    n.page.cursor = Some(0);
    n.delete_command(true);
    assert!(n.delete_cancel_check());
    assert!(!n.page.deleting.modal());
    n.delete_command(true);
    fx.publish(&mut n, "item", 2);
    until(&mut n, |n| n.page.deleting.modal());
    assert_eq!(notice(&n), search_delete::CHANGED);
    n.page.deleting.modals.clear();
    review(&mut n, true);
    n.page.scan_id += 1;
    click_yes(&mut n);
    assert!(notice(&n).contains("results changed"));
    assert!(fx.files.join("item-one.bin").exists());
    assert!(n.page.deleting.run.is_none());
}

#[test]
fn a_new_search_answer_stops_the_next_item_after_the_first_went() {
    let fx = Fixture::new(&[("item-a.bin", b"one"), ("item-b.bin", b"two")], false);
    let (arrived, entered) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    let effects = TestEffects { gate: Some(Gate { at: 3, arrived, resume: Mutex::new(resume) }), ..fx.effects() };
    let mut n = fx.window(vec![fx.place(false)], "item", effects);
    review(&mut n, true);
    click_yes(&mut n);
    until(&mut n, |_| entered.try_recv().is_ok());
    assert!(!fx.files.join("item-a.bin").exists());
    fx.publish(&mut n, "item", 2);
    release.send(()).unwrap();
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(fx.files.join("item-b.bin").exists());
    assert!(notice(&n).contains("results changed"), "{}", notice(&n));
    assert!(!notice(&n).contains("nothing was done"), "{}", notice(&n));
}

#[test]
fn mutation_freshness_is_checked_again_at_confirmation_for_the_captured_place() {
    let fx = Fixture::new(&[("item-one.bin", b"one")], false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    review(&mut n, true);
    let target = fx.files.join("item-one.bin");
    n.record_mutation(Instant::now(), Vec::new(), std::slice::from_ref(&target), false);
    click_yes(&mut n);
    assert!(notice(&n).contains("out of date"), "{}", notice(&n));
    assert!(target.exists());
    assert!(n.page.deleting.run.is_none());
}

#[test]
fn stopping_after_the_first_item_leaves_the_remaining_target_and_reports_it() {
    let fx = Fixture::new(&[("item-a.bin", b"one"), ("item-b.bin", b"two")], false);
    let (arrived, entered) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    let effects = TestEffects { gate: Some(Gate { at: 3, arrived, resume: Mutex::new(resume) }), ..fx.effects() };
    let mut n = fx.window(vec![fx.place(false)], "item", effects);
    review(&mut n, true);
    click_yes(&mut n);
    until(&mut n, |_| entered.try_recv().is_ok());
    n.page.deleting.stop();
    release.send(()).unwrap();
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(!fx.files.join("item-a.bin").exists());
    assert!(fx.files.join("item-b.bin").exists());
    assert!(notice(&n).contains("stopped"), "{}", notice(&n));
}

#[test]
fn keep_entries_seen_by_the_manual_worker_survive_and_are_reported() {
    let fx = Fixture::new(&[("item-keep.bin", b"one"), ("item-remove.bin", b"two")], false);
    let kept = fx.files.join("item-keep.bin");
    let effects = TestEffects { keeps: vec![kept.clone()], ..fx.effects() };
    let mut n = fx.window(vec![fx.place(false)], "item", effects);
    review(&mut n, true);
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(kept.exists() && !fx.files.join("item-remove.bin").exists());
    assert!(notice(&n).contains("Keep list"), "{}", notice(&n));
}

fn refuse_review(n: &mut Next, permanent: bool, why: &str) {
    n.page.toggle_all();
    n.delete_command(permanent);
    until(n, |n| n.page.deleting.modal());
    assert!(notice(n).contains(why), "{}", notice(n));
}

#[test]
fn h1_a_saved_row_cannot_authorize_the_same_name_on_todays_drive() {
    let fx = Fixture::new(&[("item.bin", b"same")], false);
    let mut n = fx.window(vec![fx.place(true)], "item", fx.effects());
    fx.probes.drive.store(2, Ordering::Relaxed);
    refuse_review(&mut n, true, "saved scan doesn't record the original");
    assert!(fx.files.join("item.bin").is_file());
    assert_eq!(fx.probes.identity_reads.load(Ordering::Relaxed), 0);
}

#[test]
fn h2_a_same_size_and_date_replacement_before_preparation_does_not_match_the_index() {
    let fx = Fixture::new(&[("item.bin", b"same")], false);
    let indexed = fx.place(false);
    let item = fx.files.join("item.bin");
    let when = item.metadata().unwrap().modified().unwrap();
    std::fs::rename(&item, fx.dir.path().join("original")).unwrap();
    std::fs::write(&item, b"same").unwrap();
    std::fs::File::options().write(true).open(&item).unwrap().set_modified(when).unwrap();
    let mut n = fx.window(vec![indexed], "item", fx.effects());
    refuse_review(&mut n, true, "changed since Sprawl checked");
    assert!(item.is_file());
}

#[test]
fn h3_a_picked_child_that_fails_its_own_check_holds_the_parent_too() {
    let fx = Fixture::new(&[(r"item-folder\item-child.bin", b"old")], false);
    let indexed = fx.place(false);
    let child = fx.files.join(r"item-folder\item-child.bin");
    std::fs::write(&child, b"changed after the index").unwrap();
    let mut n = fx.window(vec![indexed], "item", fx.effects());
    assert_eq!(n.page.hits.rows.len(), 2);
    refuse_review(&mut n, true, "it holds");
    assert!(notice(&n).contains("size or date"));
    assert!(child.is_file());
}

#[test]
fn h3_case_variant_picks_cannot_steal_another_picked_folders_child_constraint() {
    let fx = Fixture::new(&[], false);
    let mut tree = crate::listing::tests::tree_of(&[("Item", 0, 0, true), ("item", 0, 0, true), ("item-child", 1, 1, false)]);
    tree.root_path = fx.files.clone();
    let place = find::Place { ix: Arc::new(sprawl_core::compact::CompactIndex::build(&tree)), ..(*fx.place(false)).clone() };
    let mut n = fx.window(vec![Arc::new(place)], "item", fx.effects());
    assert_eq!(n.page.hits.rows.len(), 3);
    refuse_review(&mut n, true, "differ only by case");
}

#[test]
fn h4_an_incomplete_inventory_does_not_authorize_a_folder() {
    let fx = Fixture::new(&[(r"item-folder\held.bin", b"data")], false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    fx.probes.incomplete.store(true, Ordering::Relaxed);
    refuse_review(&mut n, true, "1 folder could not be read");
    assert!(fx.files.join(r"item-folder\held.bin").is_file());
}

#[test]
fn h5_the_worker_rechecks_keep_policy_for_the_opened_descendant() {
    let fx = Fixture::new(&[(r"item-folder\held.bin", b"data")], false);
    let held = fx.files.join(r"item-folder\held.bin");
    let effects = TestEffects { late_keep: Some((2, held.clone())), ..fx.effects() };
    let mut n = fx.window(vec![fx.place(false)], "item", effects);
    review(&mut n, true);
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(held.is_file());
    assert!(notice(&n).contains("Keep list"));
}

#[test]
fn h5_recycle_rechecks_keep_before_the_rename_and_cleans_up_its_unused_record() {
    let fx = Fixture::new(&[("item.bin", b"data")], false);
    let held = fx.files.join("item.bin");
    let effects = TestEffects { late_keep: Some((2, held.clone())), ..fx.effects() };
    let mut n = fx.window(vec![fx.place(false)], "item", effects);
    review(&mut n, false);
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(held.is_file());
    assert!(notice(&n).contains("Keep list"));
    assert_eq!(std::fs::read_dir(&fx.bin).unwrap().count(), 0);
}

#[test]
fn h6_recycle_cannot_move_an_entire_external_folder() {
    let fx = Fixture::new(&[(r"item-folder\held.bin", b"data")], false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    refuse_review(&mut n, false, "can't safely move this folder");
    assert!(fx.files.join(r"item-folder\held.bin").is_file());
    assert_eq!(std::fs::read_dir(&fx.bin).unwrap().count(), 0);
}

#[test]
fn h6_refusing_the_only_bin_target_cannot_switch_a_mixed_selection_to_permanent() {
    let fx = Fixture::new(&[(r"item-folder\held.bin", b"data"), ("item-usb.bin", b"usb")], false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    refuse_review(&mut n, false, "Nothing can be deleted");
    assert!(fx.files.join("item-usb.bin").is_file());
}

#[test]
fn m1_a_zero_volume_from_the_full_identity_probe_fails_closed() {
    let fx = Fixture::new(&[("item.bin", b"data")], false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    fx.probes.zero_volume.store(true, Ordering::Relaxed);
    refuse_review(&mut n, true, "can't verify this item");
    assert!(fx.files.join("item.bin").is_file());
    fx.probes.zero_volume.store(false, Ordering::Relaxed);
    fx.probes.drive.store(0, Ordering::Relaxed);
    let place = find::Place { volume: Some(fx.probes.stamped(&fx.files, 0)), ..(*fx.place(false)).clone() };
    let mut n = fx.window(vec![Arc::new(place)], "item", fx.effects());
    refuse_review(&mut n, true, "no recorded volume identity");
}

#[test]
fn m2_keyboard_menu_does_not_replace_ticks_with_the_unpicked_cursor() {
    let fx = Fixture::new(&[("item-a.bin", b"a"), ("item-b.bin", b"b"), ("item-c.bin", b"c")], false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    n.page.toggle_pick(0);
    n.page.toggle_pick(1);
    let picked = n.page.target_rows();
    let Some(crate::SearchMenu::Rows(target)) = n.search_menu(2, false, true) else { panic!("keyboard menu") };
    assert_eq!(n.page.target_rows(), picked);
    assert_eq!(target.search.as_ref().unwrap().rows, picked);
    n.delete_row_menu(true, target);
    assert!(notice(&n).contains("outside the picks"));
    assert!(!n.page.deleting.checking());
}

#[test]
fn m3_permanent_recursion_leaves_an_existing_junction_as_well_as_its_target() {
    let fx = Fixture::new(&[(r"item-folder\ordinary.bin", b"data")], false);
    let target = fx.dir.path().join("link-target");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("untouched.bin"), b"data").unwrap();
    let link = fx.files.join(r"item-folder\nested-link");
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&target).output().unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stdout));
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    review(&mut n, true);
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(std::fs::symlink_metadata(&link).is_ok() && target.join("untouched.bin").is_file());
    assert!(notice(&n).contains("reparse point"));
}

#[test]
fn m5_a_held_root_does_not_invalidate_its_index() {
    let fx = Fixture::new(&[("item.bin", b"data")], false);
    let place = fx.place(false);
    let item = fx.files.join("item.bin");
    let effects = TestEffects { keeps: vec![item.clone()], ..fx.effects() };
    let mut n = fx.window(vec![place.clone()], "item", effects);
    review(&mut n, true);
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(item.is_file());
    assert_eq!(n.page.rereads.search_refusal([&*place].into_iter()), None);
}

#[test]
fn m6_an_external_delete_preserves_an_unrelated_pending_reread() {
    let fx = Fixture::new(&[("item.bin", b"data")], false);
    let shown = fx.dir.path().join("shown");
    std::fs::create_dir(&shown).unwrap();
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    let now = Instant::now();
    let branch = crate::row_action::RowPath::new(shown.clone(), Some(fx.probes.stamped(&shown, 1)));
    n.record_mutation(now, vec![branch], &[shown], false);
    let pending = n.page.rereads.scan_refusal();
    assert!(pending.is_some_and(|why| why.contains("reading")));
    review(&mut n, true);
    click_yes(&mut n);
    n.supersede_rereads_for_file_op(now);
    assert_eq!(n.page.rereads.scan_refusal(), pending);
    until(&mut n, |n| n.page.deleting.run.is_none());
}

#[test]
fn m7_partial_deletion_removes_only_confirmed_gone_names_from_search() {
    let fx = Fixture::new(&[(r"item-folder\item-held.bin", b"hold"), (r"item-folder\item-gone.bin", b"")], false);
    let held = fx.files.join(r"item-folder\item-held.bin");
    let gone = fx.files.join(r"item-folder\item-gone.bin");
    let effects = TestEffects { keeps: vec![held.clone()], ..fx.effects() };
    let mut n = fx.window(vec![fx.place(false)], "item-folder", effects);
    review(&mut n, true);
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(held.is_file() && !gone.exists());
    let place = &n.page.places[0];
    let range = &place.gone[0];
    assert_eq!(place.ix.path_of(range.start), gone);
    assert_eq!(range.len(), 1);
    assert!(n.page.rereads.search_refusal([&**place].into_iter()).is_some());
}

#[test]
fn m7_a_removed_folder_also_masks_an_index_rooted_under_it() {
    let fx = Fixture::new(&[(r"item-folder\inside\leaf.bin", b"data")], false);
    let mut n = fx.window(vec![fx.place(false)], "item-folder", fx.effects());
    let inner = Arc::new(find::scan(&fx.files.join(r"item-folder\inside"), &[]).unwrap());
    n.page.places.push(inner);
    review(&mut n, true);
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    let inner = &n.page.places[1];
    assert_eq!(inner.gone.len(), 1);
    assert_eq!(inner.gone[0], 0..inner.ix.len() as u32);
}

#[test]
fn m8_commit_checks_reuse_the_published_membership_and_check_freshness() {
    let fx = Fixture::new(&[("item.bin", b"data")], false);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    let pick = n.page.search_selection(n.page.hits.rows.clone());
    assert!(n.page.hits.listed.get().is_none());
    assert_eq!(n.page.search_mutation_refusal(&pick), None);
    let listed = std::ptr::from_ref(n.page.hits.listed());
    for _ in 0..3 {
        assert_eq!(n.page.search_commit_refusal(&pick, &[0]), None);
        assert_eq!(std::ptr::from_ref(n.page.hits.listed()), listed);
    }
    n.page.hits.listed.take();
    assert_eq!(n.page.search_commit_refusal(&pick, &[0]), None);
    assert!(n.page.hits.listed.get().is_none(), "a commit must not rebuild the full hit set");
    n.record_mutation(Instant::now(), Vec::new(), &[fx.files.join("item.bin")], false);
    assert!(n.page.search_commit_refusal(&pick, &[0]).is_some());
}
