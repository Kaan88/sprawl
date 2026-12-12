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
        Ok((volume, id ^ u128::from(changed)))
    }

    fn no_bin(&self, path: &Path) -> Option<String> {
        (self.no_bin || path.file_name().is_some_and(|name| name == "item-usb.bin")).then(|| "the test drive has no Recycle Bin".into())
    }
}

struct TestEffects {
    bin: PathBuf,
    keeps: Vec<PathBuf>,
    gate: Option<Gate>,
}

struct Gate {
    at: usize,
    calls: AtomicUsize,
    arrived: mpsc::Sender<()>,
    resume: Mutex<mpsc::Receiver<()>>,
}

impl md::Effects for TestEffects {
    fn exclusions(&self) -> Vec<PathBuf> { Vec::new() }

    fn refresh_keeps(&self, keep: &mut Vec<PathBuf>) -> Result<(), String> {
        keep.extend(self.keeps.iter().cloned());
        if let Some(gate) = &self.gate {
            if gate.calls.fetch_add(1, Ordering::Relaxed) == gate.at {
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
        });
        Self { dir, files, bin, probes }
    }

    fn effects(&self) -> TestEffects {
        TestEffects { bin: self.bin.clone(), keeps: Vec::new(), gate: None }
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
fn saved_folder_review_shows_live_and_saved_values_and_keeps_new_items() {
    let fx = Fixture::new(&[(r"item-folder\old.bin", b"test")], false);
    let saved = fx.place(true);
    std::fs::write(fx.files.join(r"item-folder\before.bin"), b"live").unwrap();
    let mut n = fx.window(vec![saved], "item-folder", fx.effects());
    let (text, _) = review(&mut n, true);
    assert!(text.contains("in 2 files") && text.contains("saved scan from") && text.contains("in 1 file"), "{text}");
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
fn saved_item_identity_is_required_again_after_confirmation() {
    let fx = Fixture::new(&[("item-one.bin", b"test")], false);
    let mut n = fx.window(vec![fx.place(true)], "item", fx.effects());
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
    let mut n = fx.window(vec![fx.place(true)], "item", fx.effects());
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
fn live_drive_stamp_disagreement_refuses_even_when_a_saved_origin_also_lists_the_file() {
    let fx = Fixture::new(&[("item-one.bin", b"test")], false);
    let saved = fx.place(true);
    let mut n = fx.window(vec![fx.place(false)], "item", fx.effects());
    n.page.hits.places.push(saved);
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
    let saved = fx.place(true);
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
    n.delete_answer(Btn::No);
    assert!(fx.files.join("item-ok").exists());
}

#[test]
fn protected_names_are_refused_both_directly_and_inside_a_measured_folder() {
    let fx = Fixture::new(&[(r"item-folder\Default\Login Data", b"protected")], false);
    for (query, why) in [("item-folder", "it holds"), ("Login Data", "is protected")] {
        let mut n = fx.window(vec![fx.place(true)], query, fx.effects());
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
    let effects = TestEffects { gate: Some(Gate { at: 1, calls: AtomicUsize::new(0), arrived, resume: Mutex::new(resume) }), ..fx.effects() };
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
}

#[test]
fn mutation_freshness_is_checked_again_at_confirmation_for_the_captured_place() {
    let fx = Fixture::new(&[("item-one.bin", b"one")], false);
    let mut n = fx.window(vec![fx.place(true)], "item", fx.effects());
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
    let effects = TestEffects { gate: Some(Gate { at: 1, calls: AtomicUsize::new(0), arrived, resume: Mutex::new(resume) }), ..fx.effects() };
    let mut n = fx.window(vec![fx.place(true)], "item", effects);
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
    let mut n = fx.window(vec![fx.place(true)], "item", effects);
    review(&mut n, true);
    click_yes(&mut n);
    until(&mut n, |n| n.page.deleting.run.is_none());
    assert!(kept.exists() && !fx.files.join("item-remove.bin").exists());
    assert!(notice(&n).contains("Keep list"), "{}", notice(&n));
}
