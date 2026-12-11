//! Settings > History > History on disk, for both front ends: the count of what History holds,
//! and Clear History with its two presses, as 1.0.16's Settings has them (`wizard.rs`
//! `HistoryDiskUi`, `PfB_histClear`). The first press of Clear arms it ("Press again to delete
//! them all"); the second clears, on a worker, exactly what the count on screen showed
//! ([`sprawl_advisor::history::clear_counted`]), then counts again. The deleting is the store's
//! own; nothing here touches a file.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::JoinHandle;

use sprawl_advisor::history::{self, Counted};

use crate::wizard_logic::{clear_note, HistoryDiskSummary};

/// What a worker reports: the count after it, and what a Clear said.
pub struct Update {
    pub counted: Result<Counted, String>,
    pub note: Option<String>,
}

/// The row's state: the last count, the worker counting or clearing, what the last Clear said,
/// and whether Clear was pressed once.
#[derive(Default)]
pub struct HistoryDisk {
    /// None until a count came back; the reason when History couldn't be read.
    pub counted: Option<Result<Counted, String>>,
    job: Option<(bool, Receiver<Update>)>,
    pub note: Option<String>,
    /// Clear was pressed once: the next press clears what `counted` shows.
    pub armed: bool,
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
        HistoryDisk { counted: Some(Ok(counted)), job: Some((true, rx)), ..Default::default() }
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

    /// Clear can be pressed: a count is on screen with a snapshot in it, and no worker runs.
    pub fn can_clear(&self) -> bool {
        self.job.is_none() && matches!(&self.counted, Some(Ok(c)) if c.snapshots > 0)
    }

    pub fn clearing(&self) -> bool {
        self.job.as_ref().is_some_and(|(clearing, _)| *clearing)
    }

    /// A worker is counting or clearing.
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Counts History (the snapshots folder `base`; none: nothing to count) on a worker. `wake`
    /// runs on the worker once [`poll`](Self::poll) can take the result. Nothing starts while
    /// another worker runs.
    pub fn count(&mut self, base: Option<PathBuf>, wake: impl FnOnce() + Send + 'static) -> Option<JoinHandle<()>> {
        self.start_with(false, wake, move || work(base.as_deref(), None))
    }

    /// A press of Clear: the first arms it, the second clears what the count shows, on a
    /// worker, and counts again. A press when Clear can't be pressed does nothing. The worker,
    /// when one started (a window waits for it before it closes).
    pub fn press(&mut self, base: Option<PathBuf>, wake: impl FnOnce() + Send + 'static) -> Option<JoinHandle<()>> {
        if !self.can_clear() {
            return None;
        }
        if !self.armed {
            self.armed = true;
            return None;
        }
        self.armed = false;
        let Some(Ok(counted)) = self.counted.clone() else { return None };
        self.start_with(true, wake, move || work(base.as_deref(), Some(&counted)))
    }

    pub(crate) fn start_with(&mut self, clear: bool, wake: impl FnOnce() + Send + 'static, work: impl FnOnce() -> Update + Send + 'static) -> Option<JoinHandle<()>> {
        if self.job.is_some() {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new().spawn(move || {
            let _ = tx.send(work());
            wake();
        }) {
            Ok(handle) => {
                self.job = Some((clear, rx));
                if clear {
                    self.note = None;
                }
                Some(handle)
            }
            Err(e) => {
                if clear {
                    self.note = Some(format!("Couldn't start clearing History: {e}"));
                } else {
                    self.counted = Some(Err(format!("Couldn't read History: {e}")));
                }
                None
            }
        }
    }

    /// Takes the worker's result when it is in: true when the row changed.
    pub fn poll(&mut self) -> bool {
        let Some((clear, rx)) = &self.job else { return false };
        match rx.try_recv() {
            Ok(update) => {
                self.counted = Some(update.counted);
                if let Some(note) = update.note {
                    self.note = Some(note);
                }
            }
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) if *clear => self.note = Some("The History clear worker stopped before reporting a result.".into()),
            Err(TryRecvError::Disconnected) => self.counted = Some(Err("The History count couldn't be read.".into())),
        }
        self.job = None;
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
    use std::time::{Duration, Instant};

    #[test]
    fn history_clear_stays_disabled_until_its_worker_posts_the_result() {
        let mut disk = HistoryDisk { counted: Some(Ok(Counted::stand_in(4, 400, vec![PathBuf::from(r"D:\Data")], Vec::new()))), ..Default::default() };
        assert!(disk.can_clear());
        let (started, entered) = mpsc::channel();
        let (release, resume) = mpsc::channel::<()>();
        disk.start_with(true, || {}, move || {
            started.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
            Update { counted: Ok(Counted::stand_in(3, 300, vec![PathBuf::from(r"D:\Data")], Vec::new())), note: Some("Deleted 1 snapshot. Could not clear 3.".into()) }
        });
        entered.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(disk.clearing() && !disk.can_clear() && !disk.poll());
        assert_eq!(disk.summary().unwrap().unwrap(), (4, 400, 0));
        assert!(disk.start_with(true, || {}, || unreachable!("a clear is already running")).is_none());
        assert!(disk.press(None, || {}).is_none(), "a press while it runs does nothing");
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

    /// Two presses: the first arms, the second clears what the count showed; a count of nothing
    /// can't be cleared.
    #[test]
    fn clear_asks_twice_and_a_stand_in_count_deletes_nothing() {
        let mut disk = HistoryDisk { counted: Some(Ok(Counted::default())), ..Default::default() };
        assert!(!disk.can_clear() && disk.press(None, || {}).is_none() && !disk.armed, "nothing to clear");
        disk.counted = Some(Ok(Counted::stand_in(2, 20, vec![PathBuf::from(r"D:\Data")], Vec::new())));
        assert!(disk.press(None, || {}).is_none() && disk.armed, "the first press arms");
        let (woke, waked) = mpsc::channel();
        let job = disk.press(None, move || woke.send(()).unwrap()).expect("the second press clears");
        assert!(!disk.armed && disk.clearing());
        job.join().unwrap();
        waked.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(disk.poll());
        // no snapshots folder: nothing deleted, nothing counted
        assert_eq!(disk.note.as_deref(), Some("Deleted 0 snapshots of History."));
        assert_eq!(disk.summary().unwrap().unwrap(), (0, 0, 0));
    }

    /// On a real store in a temporary folder: the second press clears what the count showed,
    /// keeps what another window saved after it, says so, and counts again.
    #[test]
    fn the_second_press_clears_what_the_count_showed_and_counts_again() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "history-disk").unwrap();
        let scan = |name: &str| {
            let data = dir.path().join(name);
            std::fs::create_dir_all(&data).unwrap();
            std::fs::write(data.join("a.bin"), b"data").unwrap();
            sprawl_core::scan(&data, |_| {}).unwrap()
        };
        let base = dir.path().join("snapshots");
        let now = std::time::SystemTime::now();
        history::prepare(&scan("a"), now - Duration::from_secs(120), false).save(&base, u64::MAX).unwrap();
        let mut disk = HistoryDisk::default();
        disk.count(Some(base.clone()), || {}).unwrap().join().unwrap();
        assert!(disk.poll());
        assert_eq!(disk.summary().unwrap().unwrap().0, 1);
        // another window saves a scan after this count
        history::prepare(&scan("b"), now - Duration::from_secs(60), false).save(&base, u64::MAX).unwrap();
        assert!(disk.press(Some(base.clone()), || {}).is_none() && disk.armed);
        disk.press(Some(base.clone()), || {}).unwrap().join().unwrap();
        assert!(disk.poll());
        assert_eq!(disk.note.as_deref(), Some("Deleted 1 snapshots of History. Kept 1 snapshot saved after History was counted; press Clear again for it."));
        assert_eq!(disk.summary().unwrap().unwrap().0, 1, "counted again: the one kept");
        assert_eq!(history::list(&base).len(), 1);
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
