//! Settings > History > History on disk, for both front ends: the count of what History holds,
//! and Clear History with its two presses, as 1.0.16's Settings has them (`wizard.rs`
//! `HistoryDiskUi`, `PfB_histClear`). The first press of Clear arms it ("Press again to delete
//! them all"); the second clears, on a worker, exactly what the count on screen showed
//! ([`sprawl_advisor::history::clear_counted`]), then counts again. The deleting is the store's
//! own; nothing here touches a file.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use sprawl_advisor::history::{self, Counted};

use crate::wizard_logic::{clear_note, HistoryDiskSummary};

/// What a worker reports: the count after it, and what a Clear said.
pub struct Update {
    pub counted: Result<Counted, String>,
    pub note: Option<String>,
}

/// What a worker does: counts History, counts it for a first press of Clear (which arms when the
/// count comes back), or clears and counts again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Count,
    Arm,
    Clear,
}

/// A worker started, and what it does (a window waits for a clear before it closes, not for a
/// count).
pub struct Worker {
    pub job: Job,
    pub handle: JoinHandle<()>,
}

/// How long after Clear is armed a second press is taken as the same click (a double-click) and
/// ignored: Windows' double-click time.
pub fn double_click_gap() -> Duration {
    // SAFETY: no preconditions.
    let ms = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() };
    Duration::from_millis(if ms == 0 { 500 } else { u64::from(ms) })
}

/// The row's state: the last count, the worker counting or clearing, what the last Clear said,
/// and whether Clear was pressed once.
#[derive(Default)]
pub struct HistoryDisk {
    /// None until a count came back; the reason when History couldn't be read.
    pub counted: Option<Result<Counted, String>>,
    job: Option<(Job, Receiver<Update>)>,
    pub note: Option<String>,
    /// Clear was pressed once and the count it asked for came back: the next press clears what
    /// `counted` shows.
    armed: bool,
    /// When it was armed: a press sooner than the double-click time after is ignored.
    armed_at: Option<Instant>,
    /// The first press's count is on its way and nothing pressed since: it arms when it comes.
    arm_wanted: bool,
}

impl HistoryDisk {
    /// The row showing `counted` (a picture's stand-in), with nothing running.
    pub fn showing(counted: Option<Counted>) -> HistoryDisk {
        HistoryDisk { counted: counted.map(Ok), ..Default::default() }
    }

    /// The row as it is while a Clear runs, for a picture: nothing runs, and nothing is polled.
    #[doc(hidden)]
    pub fn picture_clearing(counted: Counted) -> HistoryDisk {
        let (_, rx) = mpsc::channel();
        HistoryDisk { counted: Some(Ok(counted)), job: Some((Job::Clear, rx)), ..Default::default() }
    }

    /// The row with Clear pressed once on `counted`, for a picture.
    #[doc(hidden)]
    pub fn picture_armed(counted: Counted) -> HistoryDisk {
        HistoryDisk { counted: Some(Ok(counted)), armed: true, ..Default::default() }
    }

    /// What the row says (1.0.16's numbers): snapshots, bytes, of them in use now. The files
    /// of a folder History can't tell the root of are counted but are not in use: 1.0.16 said
    /// they were; the confirmation names them instead ([`confirm_note`]).
    pub fn summary(&self) -> Option<HistoryDiskSummary> {
        self.counted.as_ref().map(|c| c.as_ref().map(|c| {
            let strays: usize = c.unknown.iter().map(|(_, n)| n).sum();
            (c.snapshots, c.bytes, c.unreadable.saturating_sub(strays))
        }).map_err(Clone::clone))
    }

    /// Clear can be pressed: a count is on screen with a snapshot Clear would delete in it (not
    /// only files in folders History can't place), and no worker runs.
    pub fn can_clear(&self) -> bool {
        self.job.is_none() && self.has_to_clear()
    }

    fn has_to_clear(&self) -> bool {
        matches!(&self.counted, Some(Ok(c)) if c.to_clear > 0)
    }

    /// Clear isn't offered because the count holds only files History can't place: what the
    /// row says of them instead (None otherwise).
    pub fn only_unknown(&self) -> Option<&[(PathBuf, usize)]> {
        match &self.counted {
            Some(Ok(c)) if c.to_clear == 0 && !c.unknown.is_empty() && !self.armed => Some(&c.unknown),
            _ => None,
        }
    }

    pub fn clearing(&self) -> bool {
        self.job.as_ref().is_some_and(|(job, _)| *job == Job::Clear)
    }

    /// The first press's count is on its way.
    pub fn arming(&self) -> bool {
        self.job.as_ref().is_some_and(|(job, _)| *job == Job::Arm) && self.arm_wanted
    }

    /// Clear was pressed once: "Press again to delete them all".
    pub fn armed(&self) -> bool {
        self.armed
    }

    /// Anything else was pressed: the first press is forgotten, and a count it asked for no
    /// longer arms. True when there was one to forget.
    pub fn disarm(&mut self) -> bool {
        let was = self.armed || self.arm_wanted;
        self.armed = false;
        self.armed_at = None;
        self.arm_wanted = false;
        was
    }

    /// A worker is counting or clearing.
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Counts History (the snapshots folder `base`; none: nothing to count) on a worker. `wake`
    /// runs on the worker once [`poll`](Self::poll) can take the result. Nothing starts while
    /// another worker runs.
    pub fn count(&mut self, base: Option<PathBuf>, wake: impl FnOnce() + Send + 'static) -> Option<Worker> {
        self.start_with(Job::Count, wake, move || work(base.as_deref(), None))
    }

    /// A press of Clear at `at` (`repeat`: a held key's repeat). The first counts History again
    /// and arms when that count comes back, so what the confirmation says (and the second press
    /// deletes) is current. The second clears what that count showed, on a worker, and counts
    /// again; one sooner than `gap` after it armed (the second click of a double-click) is
    /// ignored, and so is a key's repeat and a press when Clear can't be pressed. The worker,
    /// when one started.
    pub fn press(&mut self, base: Option<PathBuf>, at: Instant, gap: Duration, repeat: bool, wake: impl FnOnce() + Send + 'static) -> Option<Worker> {
        if repeat {
            return None;
        }
        if self.armed {
            if self.armed_at.is_some_and(|armed| at.saturating_duration_since(armed) < gap) {
                return None;
            }
            if self.job.is_some() {
                return None;
            }
            self.armed = false;
            self.armed_at = None;
            let Some(Ok(counted)) = self.counted.clone() else { return None };
            return self.start_with(Job::Clear, wake, move || work(base.as_deref(), Some(&counted)));
        }
        if !self.can_clear() {
            return None;
        }
        let worker = self.start_with(Job::Arm, wake, move || work(base.as_deref(), None));
        self.arm_wanted = worker.is_some();
        worker
    }

    pub(crate) fn start_with(&mut self, job: Job, wake: impl FnOnce() + Send + 'static, work: impl FnOnce() -> Update + Send + 'static) -> Option<Worker> {
        if self.job.is_some() {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new().spawn(move || {
            let _ = tx.send(work());
            wake();
        }) {
            Ok(handle) => {
                self.job = Some((job, rx));
                if job != Job::Count {
                    self.note = None;
                }
                Some(Worker { job, handle })
            }
            Err(e) => {
                if job == Job::Clear {
                    self.note = Some(format!("Couldn't start clearing History: {e}"));
                } else {
                    self.counted = Some(Err(format!("Couldn't read History: {e}")));
                }
                None
            }
        }
    }

    /// Takes the worker's result when it is in: true when the row changed. The first press's
    /// count arms Clear when it shows a snapshot and nothing else was pressed meanwhile.
    pub fn poll(&mut self) -> bool {
        let Some((job, rx)) = &self.job else { return false };
        let job = *job;
        match rx.try_recv() {
            Ok(update) => {
                self.counted = Some(update.counted);
                if let Some(note) = update.note {
                    self.note = Some(note);
                }
            }
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) if job == Job::Clear => self.note = Some("The History clear worker stopped before reporting a result.".into()),
            Err(TryRecvError::Disconnected) => self.counted = Some(Err("The History count couldn't be read.".into())),
        }
        self.job = None;
        if job == Job::Arm && std::mem::take(&mut self.arm_wanted) && self.has_to_clear() {
            self.armed = true;
            self.armed_at = Some(Instant::now());
        }
        true
    }
}

/// The worker's work: clear on `clear`'s count when asked, then count (as Clear counts: a
/// snapshot in use is still one).
pub fn work(base: Option<&Path>, clear: Option<&Counted>) -> Update {
    let note = clear.map(|c| clear_note(base.map_or(Ok(Default::default()), |b| history::clear_counted(b, c))));
    let counted = match base.map(history::count) {
        None => Ok(Counted::default()),
        Some(Ok(c)) => Ok(c),
        Some(Err(e)) => Err(format!("Couldn't read History: {e}")),
    };
    Update { counted, note }
}

/// What the second press deletes, said while Clear is armed: how many snapshots, their size,
/// and whose History (the scanned folders, three named at most); and what it leaves. One
/// sentence each, as Settings shows a sentence a line.
pub fn confirm_note(c: &Counted, size: impl Fn(u64) -> String) -> String {
    let n = c.to_clear;
    let mut note = match n {
        0 => "Deletes no snapshots.".to_string(),
        1 => format!("Deletes 1 snapshot, {}. It is the History of {}.", size(c.to_clear_bytes), folders(&c.folders)),
        n => format!("Deletes {n} snapshots, {}. They are the History of {}.", size(c.to_clear_bytes), folders(&c.folders)),
    };
    let unknown: usize = c.unknown.iter().map(|(_, n)| n).sum();
    if unknown > 0 {
        note += &format!(
            " Leaves {unknown} snapshot {} in {} History can't tell the scanned folder of.",
            if unknown == 1 { "file" } else { "files" },
            if c.unknown.len() == 1 { "a folder" } else { "folders" },
        );
    }
    note
}

/// "D:\Data", "D:\Data and E:\Photos", "D:\Data, E:\Photos and C:\Work", "D:\Data, E:\Photos
/// and 3 other folders".
fn folders(list: &[PathBuf]) -> String {
    let names: Vec<String> = list.iter().map(|p| p.display().to_string()).collect();
    match names.len() {
        0 => "no folder".into(),
        1 => names[0].clone(),
        2 | 3 => format!("{} and {}", names[..names.len() - 1].join(", "), names[names.len() - 1]),
        n => format!("{} and {} other folders", names[..2].join(", "), n - 2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAP: Duration = Duration::from_millis(500);

    #[test]
    fn history_clear_stays_disabled_until_its_worker_posts_the_result() {
        let mut disk = HistoryDisk { counted: Some(Ok(Counted::stand_in(4, 400, vec![PathBuf::from(r"D:\Data")], Vec::new()))), ..Default::default() };
        assert!(disk.can_clear());
        let (started, entered) = mpsc::channel();
        let (release, resume) = mpsc::channel::<()>();
        disk.start_with(Job::Clear, || {}, move || {
            started.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
            Update { counted: Ok(Counted::stand_in(3, 300, vec![PathBuf::from(r"D:\Data")], Vec::new())), note: Some("Deleted 1 snapshot. Could not clear 3.".into()) }
        });
        entered.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(disk.clearing() && !disk.can_clear() && !disk.poll());
        assert_eq!(disk.summary().unwrap().unwrap(), (4, 400, 0));
        assert!(disk.start_with(Job::Clear, || {}, || unreachable!("a clear is already running")).is_none());
        assert!(disk.press(None, Instant::now(), GAP, false, || {}).is_none(), "a press while it runs does nothing");
        release.send(()).unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        while !disk.poll() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!disk.clearing() && disk.can_clear());
        assert_eq!(disk.summary().unwrap().unwrap(), (3, 300, 0));
        assert!(disk.note.as_deref().unwrap().contains("Could not clear 3"));
    }

    /// A store of its own in a temporary folder, and a way to save a scan of folder `name` into it.
    struct Store {
        dir: sprawl_core::local::OwnedDir,
        base: PathBuf,
    }

    impl Store {
        fn new(tag: &str) -> Store {
            let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), tag).unwrap();
            let base = dir.path().join("snapshots");
            Store { dir, base }
        }

        fn save(&self, name: &str, ago: u64) {
            let data = self.dir.path().join(name);
            std::fs::create_dir_all(&data).unwrap();
            std::fs::write(data.join("a.bin"), name.as_bytes()).unwrap();
            let tree = sprawl_core::scan(&data, |_| {}).unwrap();
            history::prepare(&tree, std::time::SystemTime::now() - Duration::from_secs(ago), false).save(&self.base, u64::MAX).unwrap();
        }
    }

    /// The worker, waited for, and its result taken in.
    fn done(disk: &mut HistoryDisk, worker: Option<Worker>) -> Job {
        let worker = worker.expect("a worker started");
        worker.handle.join().unwrap();
        assert!(disk.poll());
        worker.job
    }

    /// The first press counts History again and arms on that count, so the confirmation and the
    /// second press see what was saved since the section was opened; the second press clears it
    /// and counts again. A count with nothing in it can't be cleared.
    #[test]
    fn the_first_press_counts_again_and_the_second_clears_that_count() {
        let store = Store::new("history-disk-arm");
        store.save("a", 300);
        let mut disk = HistoryDisk::default();
        let count = disk.count(Some(store.base.clone()), || {});
        assert_eq!(done(&mut disk, count), Job::Count);
        assert_eq!(disk.summary().unwrap().unwrap().0, 1);
        // another window saves a scan after the section counted
        store.save("b", 200);
        let first = disk.press(Some(store.base.clone()), Instant::now(), GAP, false, || {});
        assert!(disk.arming() && !disk.armed(), "not armed until its count is back");
        assert_eq!(done(&mut disk, first), Job::Arm);
        assert!(disk.armed() && !disk.arming());
        let Some(Ok(counted)) = &disk.counted else { unreachable!() };
        assert_eq!(counted.to_clear, 2, "the confirmation's count is current");
        let second = disk.press(Some(store.base.clone()), Instant::now() + GAP, GAP, false, || {});
        assert_eq!(done(&mut disk, second), Job::Clear);
        assert_eq!(disk.note.as_deref(), Some("Deleted 2 snapshots of History."));
        assert_eq!(disk.summary().unwrap().unwrap(), (0, 0, 0), "counted again");
        assert!(!disk.can_clear() && disk.press(Some(store.base.clone()), Instant::now(), GAP, false, || {}).is_none(), "nothing to clear");
        assert!(history::list(&store.base).is_empty());
    }

    /// Files only in a folder History can't place: Clear isn't offered (it would delete none),
    /// a first press's count that finds only those doesn't arm, and the row says where they are.
    #[test]
    fn only_files_history_cannot_place_offer_no_clear() {
        let store = Store::new("history-disk-strays");
        let stray = store.base.join("0123456789abcdef");
        std::fs::create_dir_all(&stray).unwrap();
        std::fs::write(stray.join("root.txt"), store.dir.path().join("elsewhere").display().to_string()).unwrap();
        std::fs::write(stray.join("1700000000.fo.dtsn"), b"whose?").unwrap();
        let mut disk = HistoryDisk::default();
        let count = disk.count(Some(store.base.clone()), || {});
        assert_eq!(done(&mut disk, count), Job::Count);
        assert_eq!(disk.summary().unwrap().unwrap().0, 1, "the file is counted");
        assert!(!disk.can_clear(), "nothing Clear would delete");
        assert_eq!(disk.only_unknown().map(<[_]>::len), Some(1));
        assert!(disk.press(Some(store.base.clone()), Instant::now(), GAP, false, || {}).is_none(), "no press");
        // a first press made while a real snapshot was there, whose count finds only the stray
        store.save("a", 100);
        let mut disk = HistoryDisk::default();
        let count = disk.count(Some(store.base.clone()), || {});
        done(&mut disk, count);
        assert!(disk.can_clear());
        for f in history::list(&store.base) {
            std::fs::remove_file(&f.file).unwrap();
        }
        let first = disk.press(Some(store.base.clone()), Instant::now(), GAP, false, || {});
        assert_eq!(done(&mut disk, first), Job::Arm);
        assert!(!disk.armed() && !disk.can_clear(), "an arm count with nothing to clear doesn't arm");
        assert!(disk.only_unknown().is_some());
    }

    /// The second click of a double-click, and a held key's repeat, never clear: only a press
    /// at least the double-click time after Clear armed does.
    #[test]
    fn a_double_click_or_a_held_key_does_not_clear() {
        let store = Store::new("history-disk-double");
        store.save("a", 300);
        let mut disk = HistoryDisk::showing(Some(history::count(&store.base).unwrap()));
        let first = disk.press(Some(store.base.clone()), Instant::now(), GAP, false, || {});
        done(&mut disk, first);
        assert!(disk.armed());
        let at = Instant::now();
        assert!(disk.press(Some(store.base.clone()), at, GAP, false, || {}).is_none(), "the double-click's second click");
        assert!(disk.press(Some(store.base.clone()), at + GAP / 2, GAP, false, || {}).is_none());
        assert!(disk.press(Some(store.base.clone()), at + GAP * 4, GAP, true, || {}).is_none(), "a held key's repeat");
        assert!(disk.armed() && history::list(&store.base).len() == 1, "still armed, nothing deleted");
        let second = disk.press(Some(store.base.clone()), at + GAP, GAP, false, || {});
        assert_eq!(done(&mut disk, second), Job::Clear);
        assert!(history::list(&store.base).is_empty());
    }

    /// Anything pressed while the first press's count is on its way: it doesn't arm.
    #[test]
    fn a_press_elsewhere_while_the_first_press_counts_forgets_it() {
        let store = Store::new("history-disk-forget");
        store.save("a", 300);
        let mut disk = HistoryDisk::showing(Some(history::count(&store.base).unwrap()));
        let first = disk.press(Some(store.base.clone()), Instant::now(), GAP, false, || {});
        assert!(disk.disarm(), "there was a first press to forget");
        done(&mut disk, first);
        assert!(!disk.armed() && !disk.disarm());
        assert_eq!(history::list(&store.base).len(), 1);
    }

    /// On a real store: the second press clears what the arming count showed, keeps what another
    /// window saved after it, says so, and counts again.
    #[test]
    fn the_second_press_clears_what_the_count_showed_and_counts_again() {
        let store = Store::new("history-disk");
        store.save("a", 120);
        let mut disk = HistoryDisk::showing(Some(history::count(&store.base).unwrap()));
        let first = disk.press(Some(store.base.clone()), Instant::now(), GAP, false, || {});
        done(&mut disk, first);
        // another window saves a scan after this count
        store.save("b", 60);
        let second = disk.press(Some(store.base.clone()), Instant::now() + GAP, GAP, false, || {});
        done(&mut disk, second);
        assert_eq!(disk.note.as_deref(), Some("Deleted 1 snapshots of History. Kept 1 snapshot saved or changed after History was counted; press Clear again for it."));
        assert_eq!(disk.summary().unwrap().unwrap().0, 1, "counted again: the one kept");
        assert_eq!(history::list(&store.base).len(), 1);
    }

    #[test]
    fn the_confirmation_says_what_goes_and_what_stays() {
        let size = |b: u64| format!("{b} B");
        let one = Counted::stand_in(1, 40, vec![PathBuf::from(r"D:\Data")], Vec::new());
        assert_eq!(confirm_note(&one, size), r"Deletes 1 snapshot, 40 B. It is the History of D:\Data.");
        let folders: Vec<PathBuf> = ["C:\\Work", "D:\\Data", "E:\\Photos", "F:\\Music", "G:\\Games"].iter().map(PathBuf::from).collect();
        let three = Counted::stand_in(38, 412, folders[..3].to_vec(), Vec::new());
        assert_eq!(confirm_note(&three, size), r"Deletes 38 snapshots, 412 B. They are the History of C:\Work, D:\Data and E:\Photos.");
        let many = Counted::stand_in(9, 9, folders.clone(), vec![(PathBuf::from(r"C:\h\0123"), 2)]);
        assert_eq!(confirm_note(&many, size), r"Deletes 9 snapshots, 9 B. They are the History of C:\Work, D:\Data and 3 other folders. Leaves 2 snapshot files in a folder History can't tell the scanned folder of.");
        // those files are counted, and not in use
        let disk = HistoryDisk::showing(Some(many));
        assert_eq!(disk.summary().unwrap().unwrap(), (11, 9, 0));
        let strays = Counted::stand_in(0, 0, Vec::new(), vec![(PathBuf::from(r"C:\h\0123"), 1)]);
        assert_eq!(confirm_note(&strays, size), "Deletes no snapshots. Leaves 1 snapshot file in a folder History can't tell the scanned folder of.");
    }
}
