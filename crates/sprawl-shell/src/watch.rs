//! Watches the scanned folder for changes (ReadDirectoryChangesW on a background thread) so
//! the map can pulse where files are being written, created, renamed or deleted.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetLongPathNameW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::CancelIoEx;

/// How many paths wait between the watcher's thread and the window. A longer flood (a build, an
/// unpacking) is not kept: what does not fit is only counted ([`Watcher::dropped`]).
pub const QUEUE: usize = 4096;

/// The folder watcher. It owns the folder's handle for as long as it lives: the thread only
/// reads with it, and [`Drop`] ends the thread first and closes the handle after, so the handle
/// is never closed under a read nor cancelled after it was closed (and maybe reused).
pub struct Watcher {
    handle: isize,
    stop: Arc<AtomicBool>,
    dropped: Arc<AtomicU64>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Set once the handle was closed (so a test can see that it was).
    #[cfg(test)]
    closed: Arc<AtomicBool>,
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
        let (tx, rx) = sync_channel(QUEUE);
        let stop = Arc::new(AtomicBool::new(false));
        let dropped = Arc::new(AtomicU64::new(0));
        let (stop2, dropped2) = (stop.clone(), dropped.clone());
        let thread = std::thread::Builder::new()
            .name("watch".into())
            .spawn(move || {
                let h = HANDLE(raw as *mut _);
                // DWORD-aligned buffer for FILE_NOTIFY_INFORMATION records
                let mut buf = vec![0u32; 16 * 1024];
                // the handle is the Watcher's: this thread never closes it
                while !stop2.load(Ordering::SeqCst) {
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
                        match tx.try_send(PathBuf::from(String::from_utf16_lossy(&name))) {
                            Ok(()) => {}
                            // a flood nobody has taken yet: counted, not kept (never blocks)
                            Err(TrySendError::Full(_)) => {
                                dropped2.fetch_add(1, Ordering::SeqCst);
                            }
                            Err(TrySendError::Disconnected(_)) => return,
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
            });
        let Ok(thread) = thread else {
            unsafe {
                let _ = CloseHandle(h);
            }
            return None;
        };
        Some(Watcher { handle: raw, stop, dropped, thread: Some(thread), #[cfg(test)] closed: Arc::new(AtomicBool::new(false)), rx })
    }

    /// How many changes did not fit the queue since the last call (they are counted, and pulse
    /// nothing more: the paths that fit already pulse the same places).
    pub fn dropped(&self) -> u64 {
        self.dropped.swap(0, Ordering::SeqCst)
    }

    /// For tests of the window's side: pretends `n` changes did not fit the queue.
    #[doc(hidden)]
    pub fn add_dropped(&self, n: u64) {
        self.dropped.fetch_add(n, Ordering::SeqCst);
    }

    /// Whether the thread has ended (it ends on a failed read, such as the folder going away).
    pub fn ended(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }
}

/// The longest `drop` waits for the thread before it lets the handle and the thread go: it
/// never holds the window up for longer.
const DROP_WAIT: Duration = Duration::from_secs(2);

impl Drop for Watcher {
    fn drop(&mut self) {
        let h = HANDLE(self.handle as *mut _);
        self.stop.store(true, Ordering::SeqCst);
        let Some(thread) = self.thread.take() else { return };
        // The handle is still ours (the thread never closes it), so CancelIoEx always ends the
        // read the thread is blocked in. A cancel that comes just before the thread starts its
        // next read finds nothing to cancel, so it is repeated until the thread, which looks at
        // the stop flag before each read, is out.
        let until = Instant::now() + DROP_WAIT;
        while !thread.is_finished() && Instant::now() < until {
            unsafe {
                let _ = CancelIoEx(h, None);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        if thread.is_finished() {
            let _ = thread.join();
            unsafe {
                let _ = CloseHandle(h);
            }
            #[cfg(test)]
            self.closed.store(true, Ordering::SeqCst);
        }
        // else: stuck beyond reason. Closing a handle a read is still using is worse than holding
        // the folder, so the handle is left open and the thread detached.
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

/// The folder to watch for the scan `t`, if it has one: not a CSV (paths of another machine) and
/// not a combined scan ("Multiple" is no folder: opened, it would be the current folder's).
pub fn watchable(t: &sprawl_core::Tree) -> Option<PathBuf> {
    if t.method == sprawl_core::ScanMethod::Csv || t.root_path.as_os_str() == sprawl_core::MULTIPLE {
        return None;
    }
    Some(t.path_of(sprawl_core::ROOT))
}

/// How many different paths one frame takes in: a flood (a build, an unpacking) is cut here, as
/// the map pulses the same few folders anyway.
pub const MAX_BATCH: usize = 400;

/// The paths the watcher has sent since the last call, at most [`MAX_BATCH`] + 1 different ones.
pub fn drain(rx: &Receiver<PathBuf>) -> HashSet<PathBuf> {
    drain_more(rx).0
}

/// [`drain`], and whether the cap was reached, so more may wait: the caller takes again soon.
pub fn drain_more(rx: &Receiver<PathBuf>) -> (HashSet<PathBuf>, bool) {
    let mut seen = HashSet::new();
    while let Ok(p) = rx.try_recv() {
        seen.insert(p);
        if seen.len() > MAX_BATCH {
            return (seen, true);
        }
    }
    (seen, false)
}

/// How long Sprawl's own deletes are told apart from changes made by others, unless the clean-up
/// that made them is still running.
const OWN_FOR: Duration = Duration::from_secs(120);

/// The paths Sprawl itself is deleting (a clean-up, a Delete): the folder changes they make are
/// not changes from outside, and the map does not pulse for them.
pub struct Own {
    items: Vec<(String, Instant)>,
    /// Gives a path in its long form (8.3 short names written out); see [`long_form`].
    expand: fn(&str) -> String,
    /// The root last asked about, as given and as compared (expanded once, not at each taking).
    root: Option<(PathBuf, String)>,
}

impl Default for Own {
    fn default() -> Own {
        Own::with_expander(long_form)
    }
}

/// `path` with 8.3 short names written out in full (`C:\PROGRA~1` is `C:\Program Files`). The
/// last parts may not exist (a file just deleted), so the longest existing ancestor is expanded
/// and the rest put back as it was. A path that cannot be expanded is returned as it is.
pub fn long_form(path: &str) -> String {
    // a short name always has a `~`: any other path is left alone (and a share that does not
    // answer is not asked)
    if !path.contains('~') {
        return path.to_string();
    }
    let mut rest: Vec<&str> = Vec::new();
    let mut head = path;
    loop {
        if !head.is_empty() {
            let wide: Vec<u16> = head.encode_utf16().chain(std::iter::once(0)).collect();
            let mut buf = vec![0u16; 1024];
            let n = unsafe { GetLongPathNameW(windows::core::PCWSTR(wide.as_ptr()), Some(&mut buf)) } as usize;
            if n > 0 && n <= buf.len() {
                let mut out = String::from_utf16_lossy(&buf[..n]);
                for part in rest.iter().rev() {
                    out.push('\\');
                    out.push_str(part);
                }
                return out;
            }
        }
        match head.trim_end_matches(['\\', '/']).rfind(['\\', '/']) {
            Some(i) if i > 0 => {
                rest.push(&head.trim_end_matches(['\\', '/'])[i + 1..]);
                head = &head[..i];
            }
            _ => return path.to_string(),
        }
    }
}

/// For tests: the 8.3 short form of an existing `path`, if the volume has short names.
#[doc(hidden)]
pub fn short_form(path: &str) -> Option<String> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = vec![0u16; 1024];
    let n = unsafe { windows::Win32::Storage::FileSystem::GetShortPathNameW(windows::core::PCWSTR(wide.as_ptr()), Some(&mut buf)) } as usize;
    let short = String::from_utf16_lossy(buf.get(..n)?);
    (n > 0 && short.contains('~')).then_some(short)
}

impl Own {
    /// An `Own` that writes paths out in full with `expand` instead of [`long_form`].
    pub fn with_expander(expand: fn(&str) -> String) -> Own {
        Own { items: Vec::new(), expand, root: None }
    }

    /// `paths` (full paths) are being deleted from `at`. Each is written out in its long form
    /// here, once, so a short name and the long one of the same folder are the same place.
    pub fn add<S: AsRef<str>>(&mut self, paths: impl IntoIterator<Item = S>, at: Instant) {
        let expand = self.expand;
        self.items.extend(paths.into_iter().map(|p| (norm(&expand(p.as_ref())), at)));
    }

    /// Forgets what is older than two minutes, unless `running`: a clean-up still at work.
    pub fn retain(&mut self, running: bool, now: Instant) {
        self.items.retain(|(_, at)| running || now.saturating_duration_since(*at) < OWN_FOR);
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// `seen` (paths relative to `root`) without the paths that are one of Sprawl's own deletes,
    /// or inside one.
    pub fn from_outside(&mut self, root: &Path, seen: HashSet<PathBuf>) -> HashSet<PathBuf> {
        if self.items.is_empty() {
            return seen;
        }
        if self.root.as_ref().is_none_or(|(r, _)| r != root) {
            self.root = Some((root.to_path_buf(), norm(&(self.expand)(&root.to_string_lossy()))));
        }
        let base = self.root.as_ref().map(|(_, b)| b.clone()).unwrap_or_default();
        seen.into_iter()
            .filter(|rel| {
                let full = norm(&format!("{base}\\{}", rel.to_string_lossy()));
                !self.items.iter().any(|(o, _)| full == *o || full.strip_prefix(o.as_str()).is_some_and(|r| r.starts_with('\\')))
            })
            .collect()
    }
}

/// A path as it is compared: lower case, `\\` for `/`, without the `\\?\` (or `\\?\UNC\`) prefix
/// or a trailing separator.
fn norm(path: &str) -> String {
    let p = path.replace('/', "\\").to_lowercase();
    let p = match p.strip_prefix(r"\\?\unc\") {
        Some(rest) => format!(r"\\{rest}"),
        None => p.strip_prefix(r"\\?\").map_or(p.clone(), str::to_string),
    };
    p.trim_end_matches('\\').to_string()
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
        let _cleanup_dir = crate::TestCleanup(dir.clone());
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
        let _cleanup_dir = crate::TestCleanup(dir.clone());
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
        let (tx, rx) = std::sync::mpsc::channel();
        for i in 0..1000 {
            tx.send(PathBuf::from(format!("f{}", i % 700))).unwrap();
        }
        let seen = drain(&rx);
        assert_eq!(seen.len(), MAX_BATCH + 1);
        // the rest waits for the next frame
        assert!(rx.try_recv().is_ok());
        let (_tx, empty) = std::sync::mpsc::channel::<PathBuf>();
        assert!(drain(&empty).is_empty());
    }

    #[test]
    fn a_backlog_says_it_has_more_until_it_is_empty() {
        let (tx, rx) = std::sync::mpsc::channel();
        for i in 0..1000 {
            tx.send(PathBuf::from(format!("f{i}"))).unwrap();
        }
        let mut takings = 0;
        let mut total = 0;
        loop {
            let (seen, more) = drain_more(&rx);
            total += seen.len();
            takings += 1;
            if !more {
                break;
            }
            assert!(takings < 10, "a backlog must empty");
        }
        assert_eq!(total, 1000);
        assert!(takings >= 3, "{takings}");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_flood_nobody_takes_is_bounded_and_counted() {
        let dir = std::env::temp_dir().join(format!("dt-watch-flood-{}", std::process::id()));
        let _cleanup_dir = crate::TestCleanup(dir.clone());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let w = Watcher::start(&dir).expect("watch");
        std::thread::sleep(Duration::from_millis(100));
        for i in 0..(QUEUE + 1500) {
            std::fs::write(dir.join(format!("f{i}.t")), b"").unwrap();
        }
        // wait until the thread has caught up with everything (kept or counted)
        let mut kept = 0u64;
        let mut lost = 0u64;
        let mut quiet = 0;
        while quiet < 15 {
            std::thread::sleep(Duration::from_millis(100));
            let d = w.dropped();
            lost += d;
            if d == 0 { quiet += 1 } else { quiet = 0 }
        }
        while w.rx.try_recv().is_ok() {
            kept += 1;
        }
        assert!(kept <= QUEUE as u64, "the queue holds at most {QUEUE}: {kept}");
        assert!(lost > 0, "what did not fit is counted");
        drop(w);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dropping_ends_the_thread_and_lets_the_folder_go_at_once() {
        for round in 0..20 {
            let dir = std::env::temp_dir().join(format!("dt-watch-drop-{}-{round}", std::process::id()));
            let _cleanup_dir = crate::TestCleanup(dir.clone());
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("a")).unwrap();
            let w = Watcher::start(&dir).expect("watch");
            // a drop at any moment, even before the first read began, ends it
            if round % 2 == 1 {
                std::thread::sleep(Duration::from_millis(round as u64));
            }
            let t = Instant::now();
            let closed = w.closed.clone();
            drop(w);
            assert!(closed.load(Ordering::SeqCst), "the handle is closed by the drop, after the thread ended");
            assert!(t.elapsed() < Duration::from_secs(1), "the drop waits for the read to end, not for a change");
            let moved = dir.with_extension("moved");
            let _cleanup_moved = crate::TestCleanup(moved.clone());
            let _ = std::fs::remove_dir_all(&moved);
            std::fs::rename(&dir, &moved).expect("the folder is not held after the drop");
            std::fs::remove_dir_all(&moved).unwrap();
        }
    }

    #[test]
    fn a_folder_that_goes_away_ends_the_thread_and_the_drop_still_closes_once() {
        let dir = std::env::temp_dir().join(format!("dt-watch-gone-{}", std::process::id()));
        let _cleanup_dir = crate::TestCleanup(dir.clone());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let w = Watcher::start(&dir).expect("watch");
        std::thread::sleep(Duration::from_millis(100));
        std::fs::remove_dir_all(&dir).unwrap();
        for _ in 0..100 {
            if w.ended() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // a handle of its own for as long as the Watcher lives: a new one opened now is not it
        let other = std::env::temp_dir().join(format!("dt-watch-gone2-{}", std::process::id()));
        let _cleanup_other = crate::TestCleanup(other.clone());
        std::fs::create_dir_all(&other).unwrap();
        let w2 = Watcher::start(&other).expect("watch");
        std::thread::sleep(Duration::from_millis(100));
        drop(w);
        // written again until the watcher is listening (a write before that is not seen), for 5 s
        let until = Instant::now() + Duration::from_secs(5);
        let mut got = false;
        while !got && Instant::now() < until {
            std::fs::write(other.join("x.bin"), b"x").unwrap();
            got = w2.rx.recv_timeout(Duration::from_millis(200)).is_ok();
        }
        assert!(got, "the second watcher is not cancelled by the first's drop");
        drop(w2);
        std::fs::remove_dir_all(&other).unwrap();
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
        // `\\?\`, `\\?\UNC\` and `/` are the same place
        let mut own = Own::default();
        own.add([r"\\?\C:\Data\Cache", "//?/c:/data/b/", r"\\?\UNC\srv\share\x"], now);
        let seen: HashSet<PathBuf> = [r"Cache\a", r"b", r"c"].iter().map(PathBuf::from).collect();
        assert_eq!(own.from_outside(Path::new(r"C:\Data"), seen.clone()), [PathBuf::from("c")].into());
        assert_eq!(own.from_outside(Path::new(r"\\?\c:\data"), seen), [PathBuf::from("c")].into());
        let seen: HashSet<PathBuf> = [r"x\f", r"y"].iter().map(PathBuf::from).collect();
        assert_eq!(own.from_outside(Path::new(r"\\srv\share"), seen), [PathBuf::from("y")].into());
        // two minutes on they are forgotten, unless the clean-up is still running
        own.retain(true, now + Duration::from_secs(600));
        assert!(!own.is_empty());
        own.retain(false, now + Duration::from_secs(119));
        assert!(!own.is_empty());
        own.retain(false, now + Duration::from_secs(120));
        assert!(own.is_empty());
    }

    fn fake_long(p: &str) -> String {
        p.replace("PROGRA~1", "Program Files").replace("progra~1", "Program Files")
    }

    #[test]
    fn a_short_name_and_the_long_one_are_the_same_folder_for_the_own_filter() {
        let now = Instant::now();
        let gone: HashSet<PathBuf> = [PathBuf::from(r"cache\a.tmp"), PathBuf::from("other")].into();
        let only_other: HashSet<PathBuf> = [PathBuf::from("other")].into();
        // own delete given short, root watched long
        let mut own = Own::with_expander(fake_long);
        own.add([r"C:\PROGRA~1\App\Cache"], now);
        assert_eq!(own.from_outside(Path::new(r"C:\Program Files\App"), gone.clone()), only_other);
        // own delete given long, root watched short
        let mut own = Own::with_expander(fake_long);
        own.add([r"C:\Program Files\App\Cache"], now);
        assert_eq!(own.from_outside(Path::new(r"C:\PROGRA~1\App"), gone.clone()), only_other);
        // without the expansion they would not match
        let mut own = Own::with_expander(|p| p.to_string());
        own.add([r"C:\PROGRA~1\App\Cache"], now);
        assert_eq!(own.from_outside(Path::new(r"C:\Program Files\App"), gone.clone()), gone);
    }

    #[test]
    fn long_form_writes_short_names_out_and_keeps_what_is_gone() {
        let base = long_form(&std::env::temp_dir().display().to_string());
        let dir = PathBuf::from(&base).join(format!("dt-long-name-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wide: Vec<u16> = dir.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
        let mut buf = vec![0u16; 1024];
        let n = unsafe { windows::Win32::Storage::FileSystem::GetShortPathNameW(windows::core::PCWSTR(wide.as_ptr()), Some(&mut buf)) } as usize;
        let short = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
        if n == 0 || !short.contains('~') {
            eprintln!("SKIPPED: this volume has no 8.3 names, so there is no short form to expand (the fake-expander test covers the matching)");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        assert_eq!(long_form(&short).to_lowercase(), dir.display().to_string().to_lowercase());
        // a leaf that no longer exists: the folder is written out, the leaf put back as it was
        let gone = format!(r"{short}\deleted\f.bin");
        assert_eq!(long_form(&gone).to_lowercase(), format!(r"{}\deleted\f.bin", dir.display()).to_lowercase());
        // and the filter, with the real expander
        let mut own = Own::default();
        own.add([format!(r"{short}\old")], Instant::now());
        let seen: HashSet<PathBuf> = [PathBuf::from(r"old\a"), PathBuf::from("new")].into();
        assert_eq!(own.from_outside(&dir, seen.clone()), [PathBuf::from("new")].into());
        let mut own = Own::default();
        own.add([dir.join("old").display().to_string()], Instant::now());
        assert_eq!(own.from_outside(Path::new(&short), seen), [PathBuf::from("new")].into());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_footer_says_how_many_changes() {
        assert_eq!(changes_line(1), "Live: 1 change in this folder since the scan");
        assert_eq!(changes_line(1234), "Live: 1,234 changes in this folder since the scan");
    }
}
