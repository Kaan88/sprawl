//! Watches the scanned folder for changes (ReadDirectoryChangesW on a background thread) so
//! the map can pulse where files are being written, created, renamed or deleted.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::CancelIoEx;

pub struct Watcher {
    handle: isize,
    /// Paths relative to the watched folder.
    pub rx: Receiver<PathBuf>,
}

/// What a front end without an event loop of its own asks for: called on the watcher's thread
/// after a batch of changes was sent, to wake the window.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

impl Watcher {
    pub fn start(root: &Path) -> Option<Watcher> {
        Watcher::start_with(root, None)
    }

    /// [`start`](Self::start), calling `wake` after each batch of changes was sent. The
    /// watcher only reads: it opens the folder to list its changes and writes nothing, and its
    /// thread ends (and the folder is let go) when the watcher is dropped.
    pub fn start_with(root: &Path, wake: Option<Wake>) -> Option<Watcher> {
        let h = unsafe {
            CreateFileW(
                &HSTRING::from(root.as_os_str()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        }
        .ok()?;
        let raw = h.0 as isize;
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("watch".into())
            .spawn(move || {
                let h = HANDLE(raw as *mut _);
                // DWORD-aligned buffer for FILE_NOTIFY_INFORMATION records
                let mut buf = vec![0u32; 16 * 1024];
                loop {
                    let mut got = 0u32;
                    let ok = unsafe {
                        ReadDirectoryChangesW(
                            h,
                            buf.as_mut_ptr() as *mut _,
                            (buf.len() * 4) as u32,
                            true,
                            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE,
                            Some(&mut got),
                            None,
                            None,
                        )
                    };
                    if ok.is_err() {
                        break; // cancelled, or the folder went away
                    }
                    if got == 0 {
                        continue; // overflow: too many changes at once; skip this batch
                    }
                    let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, got as usize) };
                    let mut off = 0usize;
                    let mut sent = false;
                    loop {
                        if off + 12 > bytes.len() {
                            break;
                        }
                        let rd = |o: usize| u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
                        let next = rd(off) as usize;
                        let len = rd(off + 8) as usize;
                        let start = off + 12;
                        if start + len > bytes.len() {
                            break;
                        }
                        let name: Vec<u16> = bytes[start..start + len].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                        if tx.send(PathBuf::from(String::from_utf16_lossy(&name))).is_err() {
                            unsafe {
                                let _ = CloseHandle(h);
                            }
                            return;
                        }
                        sent = true;
                        if next == 0 {
                            break;
                        }
                        off += next;
                    }
                    if let (true, Some(wake)) = (sent, &wake) {
                        wake();
                    }
                }
                unsafe {
                    let _ = CloseHandle(h);
                }
            })
            .ok()?;
        Some(Watcher { handle: raw, rx })
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // Wakes the thread out of ReadDirectoryChangesW; it closes the handle and ends.
        unsafe {
            let _ = CancelIoEx(HANDLE(self.handle as *mut _), None);
        }
    }
}

/// The deepest node of `t` on the way to `rel` (relative to the root).
pub fn find(t: &sprawl_core::Tree, rel: &Path) -> usize {
    let mut n = sprawl_core::ROOT;
    for part in rel.components() {
        let name = part.as_os_str().to_string_lossy();
        match t.nodes[n].children.iter().copied().find(|&c| t.nodes[c].name.eq_ignore_ascii_case(&name)) {
            Some(c) => n = c,
            None => break,
        }
    }
    n
}

/// How many different paths one frame takes in: a flood (a build, an unpacking) is cut here, as
/// the map pulses the same few folders anyway.
pub const MAX_BATCH: usize = 400;

/// The paths the watcher has sent since the last call, at most [`MAX_BATCH`] + 1 different ones.
pub fn drain(rx: &Receiver<PathBuf>) -> HashSet<PathBuf> {
    let mut seen = HashSet::new();
    while let Ok(p) = rx.try_recv() {
        seen.insert(p);
        if seen.len() > MAX_BATCH {
            break;
        }
    }
    seen
}

/// How long Sprawl's own deletes are told apart from changes made by others, unless the clean-up
/// that made them is still running.
const OWN_FOR: Duration = Duration::from_secs(120);

/// The paths Sprawl itself is deleting (a clean-up, a Delete): the folder changes they make are
/// not changes from outside, and the map does not pulse for them.
#[derive(Default)]
pub struct Own(Vec<(String, Instant)>);

impl Own {
    /// `paths` (full paths) are being deleted from `at`.
    pub fn add<S: AsRef<str>>(&mut self, paths: impl IntoIterator<Item = S>, at: Instant) {
        self.0.extend(paths.into_iter().map(|p| (p.as_ref().trim_end_matches(['\\', '/']).to_lowercase(), at)));
    }

    /// Forgets what is older than two minutes, unless `running`: a clean-up still at work.
    pub fn retain(&mut self, running: bool, now: Instant) {
        self.0.retain(|(_, at)| running || now.saturating_duration_since(*at) < OWN_FOR);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `seen` (paths relative to `root`) without the paths that are one of Sprawl's own deletes,
    /// or inside one.
    pub fn from_outside(&self, root: &Path, seen: HashSet<PathBuf>) -> HashSet<PathBuf> {
        if self.0.is_empty() {
            return seen;
        }
        let base = root.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
        seen.into_iter()
            .filter(|rel| {
                let full = format!("{base}\\{}", rel.to_string_lossy().to_lowercase());
                !self.0.iter().any(|(o, _)| full == *o || full.strip_prefix(o.as_str()).is_some_and(|r| r.starts_with('\\')))
            })
            .collect()
    }
}

/// The footer's line for `count` changes seen since the scan.
pub fn changes_line(count: u64) -> String {
    format!("Live: {} change{} in this folder since the scan", crate::format::thousands(count), if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn sees_a_new_file_and_finds_its_folder() {
        let dir = std::env::temp_dir().join(format!("dt-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let w = Watcher::start(&dir).expect("watch");
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(dir.join("sub").join("new.bin"), b"hello").unwrap();
        let got = w.rx.recv_timeout(Duration::from_secs(5)).expect("a change");
        assert!(got.starts_with("sub"), "{got:?}");

        let tree = sprawl_core::scan(&dir, |_| {}).unwrap();
        let n = find(&tree, Path::new(r"sub\new.bin"));
        assert_eq!(tree.nodes[n].name, "new.bin");
        let n = find(&tree, Path::new(r"sub\gone.bin"));
        assert_eq!(tree.nodes[n].name, "sub");
        drop(w);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_wake_is_called_after_a_batch_and_the_watcher_writes_nothing() {
        let dir = std::env::temp_dir().join(format!("dt-watch-wake-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let woke = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let w2 = woke.clone();
        let w = Watcher::start_with(&dir, Some(Arc::new(move || {
            w2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })))
        .expect("watch");
        std::thread::sleep(Duration::from_millis(100));
        // watching leaves the folder as it was
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::write(dir.join("a.bin"), b"x").unwrap();
        w.rx.recv_timeout(Duration::from_secs(5)).expect("a change");
        for _ in 0..50 {
            if woke.load(std::sync::atomic::Ordering::SeqCst) > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(woke.load(std::sync::atomic::Ordering::SeqCst) > 0, "the window was woken");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "only the file the test made");
        drop(w);
        // the watcher is gone with its handle: the folder can be removed at once
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_flood_is_cut_at_four_hundred_different_paths() {
        let (tx, rx) = channel();
        for i in 0..1000 {
            tx.send(PathBuf::from(format!("f{}", i % 700))).unwrap();
        }
        let seen = drain(&rx);
        assert_eq!(seen.len(), MAX_BATCH + 1);
        // the rest waits for the next frame
        assert!(rx.try_recv().is_ok());
        let (_tx, empty) = channel::<PathBuf>();
        assert!(drain(&empty).is_empty());
    }

    #[test]
    fn sprawls_own_deletes_are_not_changes_from_outside() {
        let root = Path::new(r"D:\Data");
        let now = Instant::now();
        let mut own = Own::default();
        assert!(own.is_empty());
        own.add([r"D:\Data\Cache\", r"d:\data\old.bin"], now);
        let seen: HashSet<PathBuf> = [r"Cache", r"CACHE\sub\a.tmp", r"Cached", r"old.bin", r"other\new.txt", r"old.bin.bak"].iter().map(PathBuf::from).collect();
        let mut out: Vec<String> = own.from_outside(root, seen).into_iter().map(|p| p.display().to_string()).collect();
        out.sort();
        // what is inside a deleted folder, in any case, is Sprawl's own; a name that only starts the same is not
        assert_eq!(out, [r"Cached", r"old.bin.bak", r"other\new.txt"]);
        // nothing of its own: everything passes
        let seen: HashSet<PathBuf> = [PathBuf::from("a")].into();
        assert_eq!(Own::default().from_outside(root, seen.clone()), seen);
        // two minutes on they are forgotten, unless the clean-up is still running
        own.retain(true, now + Duration::from_secs(600));
        assert!(!own.is_empty());
        own.retain(false, now + Duration::from_secs(119));
        assert!(!own.is_empty());
        own.retain(false, now + Duration::from_secs(120));
        assert!(own.is_empty());
    }

    #[test]
    fn the_footer_says_how_many_changes() {
        assert_eq!(changes_line(1), "Live: 1 change in this folder since the scan");
        assert_eq!(changes_line(1234), "Live: 1,234 changes in this folder since the scan");
    }
}
