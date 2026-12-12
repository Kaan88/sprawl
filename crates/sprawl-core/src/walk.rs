//! Fast folder walk that needs no admin rights.
//!
//! * `FindFirstFileExW(FindExInfoBasic, FIND_FIRST_EX_LARGE_FETCH)`: size, attributes and
//!   modified time come straight from the directory listing. Plain nonempty files also get
//!   an optional pinned metadata-only WOF query: Windows can hide compression from that
//!   listing. Interactive inventories omit that per-file probe; explicit detailed walks keep it.
//! * Directories are spread over a pool of worker threads (a shared LIFO work queue, so the walk
//!   stays roughly depth-first and memory stays low).
//! * Reparse points (junctions, symbolic links, mount points) are listed as themselves and
//!   never entered - except the scanned path itself.
//! * Paths are passed as `\\?\` long paths, so deep trees beyond MAX_PATH work.
//! * Allocated size is the listing's own `AllocationSize` wherever a listing gives one: both
//!   handle listings (FILE_ID_EXTD_DIR_INFO and FILE_FULL_DIR_INFO) carry it at offset 48, so a
//!   sparse or NTFS-compressed file is reported as it really lies on the disk. It is the length
//!   rounded up to the volume's cluster size where there is none: `FindFirstFileExW`'s basic
//!   listing has no such field, a file resident in its own MFT record reports zero, and a file
//!   scanned on its own is not listed at all.
//! * So a walk's and an MFT scan's allocated sizes can disagree. A hard-linked file is counted
//!   once per name here (the MFT scanner counts it once in total), and wherever the rounded-up
//!   length is the fallback a sparse or compressed file is overstated.

use std::collections::VecDeque;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{GetLastError, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, GetDiskFreeSpaceW, GetVolumePathNameW,
    FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
};

use crate::progress::{LiveBatch, Progress, ScanMethod};
use crate::{attr, filetime_to_system, top_of, Node, Tree, ROOT};

const NO_JOB: u32 = u32::MAX;

/// One directory entry as listed.
struct Entry {
    name: String,
    size: u64,
    /// What the listing said the entry takes on the disk (0: the listing had no such field,
    /// or the file is resident in its MFT record).
    allocated: u64,
    attrs: u32,
    modified: u64,
    /// The file's id on its volume (0: not known).
    id: u64,
    /// The job that lists this folder, or NO_JOB.
    job: u32,
}

struct Job {
    id: u32,
    /// `\\?\` path, no terminating NUL.
    path: Vec<u16>,
    /// Slot of the root's direct child this folder is under (NO_JOB for the root itself).
    top: u32,
}

struct Queue {
    jobs: Vec<Job>,
    /// Queued plus running jobs; 0 means the walk is finished.
    pending: usize,
}

struct Shared<'a> {
    queue: Mutex<Queue>,
    cv: Condvar,
    next_id: AtomicU32,
    progress: &'a Progress,
    stop: Option<&'a (dyn Fn() -> bool + Sync)>,
    detect_wof: bool,
    /// Local inventories: the root's real path on its volume (lower case, no trailing `\`)
    /// and the length of the root job's path. Each folder is opened (links not followed),
    /// checked to be at this path plus its own relative path, and listed through that handle,
    /// so a folder or ancestor swapped for a junction after it was queued is never listed.
    verify: Option<(Vec<u16>, usize)>,
}

impl Shared<'_> {
    fn cancelled(&self) -> bool { self.progress.is_cancelled() || self.stop.is_some_and(|stop| stop()) }
}

/// How many threads list folders. Listing is I/O- and kernel-bound; a handful more threads than
/// cores doesn't help.
fn worker_count() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(4, 16)
}

/// Walk `path` into a tree, reporting into `progress`. Returns `ErrorKind::Interrupted` when
/// cancelled.
pub fn walk(path: &Path, progress: &Progress) -> io::Result<Tree> {
    walk_with(path, progress, worker_count())
}

/// Fast inventory of an already pinned local folder, with a stop signal checked during
/// enumeration and best-effort interruption of blocked worker I/O.
pub fn inventory_local_until(root: crate::local::Directory, progress: &Progress, stop: &(dyn Fn() -> bool + Sync)) -> io::Result<Tree> {
    let scan = crate::local::ScanRoot { path: root.path.clone(), pinned: Some(root) };
    walk_root(scan, progress, worker_count(), false, Some(stop), true)
}

/// Fast inventory for interactive scans and Cleaner discovery. Directory entries already
/// contain the size, attributes and time; do not open every plain file just to discover
/// WOF compression hidden by Windows. Visible compression tags are still recorded.
/// Use `walk` when an explicit storage operation needs complete WOF metadata.
pub fn inventory(path: &Path, progress: &Progress) -> io::Result<Tree> {
    walk_mode(path, progress, worker_count(), false, None)
}

/// Inventory with a caller's stop signal checked during enumeration, not just between folders.
pub fn inventory_until(path: &Path, progress: &Progress, stop: &(dyn Fn() -> bool + Sync)) -> io::Result<Tree> {
    walk_mode(path, progress, worker_count(), false, Some(stop))
}

/// [`inventory`] with an explicit number of worker threads (a quiet background scan).
pub fn inventory_with(path: &Path, progress: &Progress, threads: usize) -> io::Result<Tree> {
    walk_mode(path, progress, threads, false, None)
}

/// [`walk`] with an explicit number of worker threads (for benchmarks).
pub fn walk_with(path: &Path, progress: &Progress, threads: usize) -> io::Result<Tree> {
    walk_mode(path, progress, threads, true, None)
}

fn walk_mode(path: &Path, progress: &Progress, threads: usize, detect_wof: bool, stop: Option<&(dyn Fn() -> bool + Sync)>) -> io::Result<Tree> {
    if progress.is_cancelled() || stop.is_some_and(|stop| stop()) { return Err(interrupted()); }
    let scan = crate::local::scan_root(path, true)?;
    walk_root(scan, progress, threads, detect_wof, stop, false)
}

fn interrupted() -> io::Error { io::Error::new(io::ErrorKind::Interrupted, "scan cancelled") }

fn walk_root(scan: crate::local::ScanRoot, progress: &Progress, threads: usize, detect_wof: bool, stop: Option<&(dyn Fn() -> bool + Sync)>, interrupt_io: bool) -> io::Result<Tree> {
    if progress.is_cancelled() || stop.is_some_and(|stop| stop()) { return Err(interrupted()); }
    let path = &scan.path;
    progress.note_root(path, scan.on_network());
    // WOF is local NTFS: a network share is listed only, never probed.
    let detect_wof = detect_wof && scan.pinned.is_some();
    if progress.excludes(path) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "This folder is excluded in Settings > Scanning"));
    }
    progress.set_method(ScanMethod::Walk);
    progress.set_phase("Scanning folders");
    let meta = std::fs::symlink_metadata(path)?;
    let abs = std::path::absolute(path)?;
    let cluster = cluster_size(&abs).unwrap_or(4096);
    let mut root = Node {
        name: path.display().to_string(),
        is_dir: meta.is_dir(),
        modified: meta.modified().ok(),
        attributes: meta.file_attributes(),
        ..Default::default()
    };
    // Use the pinned root's identity in the same form as the listing's IDs. FAT can
    // return a legacy file index even when it doesn't support FileIdInfo.
    let identity = scan.pinned.as_ref().and_then(|p| p.identity().ok());
    root.id = identity.and_then(|(_, id)| u64::try_from(id).ok()).unwrap_or(0);
    let serial = identity.map(|(volume, _)| volume).or_else(|| crate::volume_serial(path));
    let volumes: Vec<(std::path::PathBuf, u64)> = serial.map(|v| (path.to_path_buf(), v)).into_iter().collect();
    if !meta.is_dir() {
        let mut errors = 0;
        if root.attributes & attr::COMPRESSED == 0 && meta.len() > 0 {
            match scan.pinned.as_ref().map_or(Ok(false), |p| p.externally_backed()) {
                Ok(true) => root.attributes |= attr::WOF,
                Ok(false) => {},
                Err(_) => { errors += 1; progress.add_errors(1); }
            }
        }
        root.size = meta.len();
        root.allocated = round_up(root.size, cluster);
        root.files = 1;
        progress.add_counts(1, 0, root.size);
        progress.set_phase("Done");
        return Ok(Tree { volumes, root_path: path.to_path_buf(), nodes: vec![root], errors, method: ScanMethod::Walk });
    }
    let errors_before = progress.errors();

    let root_job = long_path(&abs);
    // the detailed walk pins every folder's whole chain instead; a share is listed as it is
    let verify = match scan.pinned.as_ref().filter(|_| !detect_wof) {
        Some(root) => Some((dir::real_path(root.handle()?)?, root_job.len())),
        None => None,
    };
    let shared = Shared {
        queue: Mutex::new(Queue { jobs: vec![Job { id: 0, path: root_job, top: NO_JOB }], pending: 1 }),
        cv: Condvar::new(),
        next_id: AtomicU32::new(1),
        progress,
        stop,
        detect_wof,
        verify,
    };
    let io_threads = Mutex::new(Vec::new());
    let results: Vec<Vec<(u32, Vec<Entry>)>> = std::thread::scope(|s| {
        use std::os::windows::io::AsRawHandle;
        let handles: Vec<_> = (0..threads.max(1)).map(|_| s.spawn(|| {
            if interrupt_io {
                if let Some(thread) = worker_io_handle() { io_threads.lock().unwrap_or_else(|e| e.into_inner()).push(thread); }
            }
            worker(&shared)
        })).collect();
        if interrupt_io {
            while handles.iter().any(|h| !h.is_finished()) {
                if shared.cancelled() {
                    for thread in &*io_threads.lock().unwrap_or_else(|e| e.into_inner()) {
                        unsafe { windows_sys::Win32::System::IO::CancelSynchronousIo(thread.as_raw_handle()); }
                    }
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    if shared.cancelled() {
        return Err(interrupted());
    }
    progress.set_phase("Building tree");

    // Lists by job id, then breadth-first so parents get lower indices than their children.
    let jobs = shared.next_id.load(Ordering::Relaxed) as usize;
    let mut lists: Vec<Option<Vec<Entry>>> = (0..jobs).map(|_| None).collect();
    let mut total = 1usize;
    for part in results {
        for (id, entries) in part {
            total += entries.len();
            lists[id as usize] = Some(entries);
        }
    }
    let mut nodes: Vec<Node> = Vec::with_capacity(total);
    nodes.push(root);
    let mut queue: VecDeque<(usize, u32)> = VecDeque::from([(ROOT, 0u32)]);
    while let Some((ni, jid)) = queue.pop_front() {
        if shared.cancelled() { return Err(interrupted()); }
        let entries = lists[jid as usize].take().unwrap_or_default();
        let mut children = Vec::with_capacity(entries.len());
        for e in entries {
            let idx = nodes.len();
            if idx % 256 == 0 && shared.cancelled() { return Err(interrupted()); }
            children.push(idx);
            let is_dir = e.attrs & attr::DIRECTORY != 0;
            nodes.push(Node {
                name: e.name,
                is_dir,
                size: if is_dir { 0 } else { e.size },
                allocated: if is_dir { 0 } else { allocated_of(e.size, e.allocated, cluster) },
                files: u64::from(!is_dir),
                folders: 0,
                modified: filetime_to_system(e.modified),
                attributes: e.attrs,
                parent: Some(ni),
                children: Vec::new(),
                id: e.id,
            });
            if e.job != NO_JOB {
                queue.push_back((idx, e.job));
            }
        }
        nodes[ni].children = children;
    }
    let mut tree = Tree { volumes, root_path: path.to_path_buf(), nodes, errors: progress.errors() - errors_before, method: ScanMethod::Walk };
    tree.compute_totals();
    if shared.cancelled() { return Err(interrupted()); }
    progress.top_reset(top_of(&tree));
    progress.set_phase("Done");
    Ok(tree)
}

fn worker_io_handle() -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread};
    let mut handle = std::ptr::null_mut();
    unsafe {
        let process = GetCurrentProcess();
        (DuplicateHandle(process, GetCurrentThread(), process, &mut handle, 0, 0, DUPLICATE_SAME_ACCESS) != 0)
            .then(|| OwnedHandle::from_raw_handle(handle))
    }
}

/// Holds the `pending` count of the job a worker is listing. A panicking worker loses its
/// lists, and without this its job stays pending for ever: the other workers wait for a folder
/// nobody will finish and only cancelling ends the walk (review P3-5). On unwind the count is
/// released, the others are woken, and the folder is counted unreadable.
struct JobGuard<'a, 'p> {
    sh: &'a Shared<'p>,
    /// A job is in hand (and its `pending` count not yet settled).
    armed: bool,
}

impl Drop for JobGuard<'_, '_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        {
            let mut q = self.sh.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.pending = q.pending.saturating_sub(1);
        }
        self.sh.cv.notify_all();
        self.sh.progress.add_errors(1);
    }
}

fn worker(sh: &Shared) -> Vec<(u32, Vec<Entry>)> {
    let mut guard = JobGuard { sh, armed: false };
    let mut out = Vec::new();
    let mut batch = LiveBatch::default();
    let mut last_flush = Instant::now();
    // SAFETY: WIN32_FIND_DATAW is plain old data; all-zero is a valid value.
    let mut find: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let mut pattern: Vec<u16> = Vec::with_capacity(1024);
    let mut buf: Vec<u64> = Vec::new();
    loop {
        let job = {
            let mut q = sh.queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if sh.cancelled() {
                    return out;
                }
                if let Some(j) = q.jobs.pop() {
                    break j;
                }
                if q.pending == 0 {
                    sh.progress.merge(&mut batch);
                    return out;
                }
                q = sh.cv.wait_timeout(q, Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0;
            }
        };
        guard.armed = true;
        let mut subjobs = Vec::new();
        let entries = list_dir(sh, &job, &mut find, &mut pattern, &mut buf, &mut subjobs, &mut batch);
        out.push((job.id, entries));
        if last_flush.elapsed() > Duration::from_millis(15) {
            batch.current = Some(display_path(&job.path));
            sh.progress.merge(&mut batch);
            last_flush = Instant::now();
        }
        let n = subjobs.len();
        let finished = {
            let mut q = sh.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.jobs.extend(subjobs);
            q.pending = q.pending + n - 1;
            q.pending == 0
        };
        guard.armed = false;
        if finished || n > 1 {
            sh.cv.notify_all();
        } else if n == 1 {
            sh.cv.notify_one();
        }
    }
}

/// List one folder. Subfolders to enter are appended to `subjobs`.
fn list_dir(
    sh: &Shared,
    job: &Job,
    find: &mut WIN32_FIND_DATAW,
    pattern: &mut Vec<u16>,
    buf: &mut Vec<u64>,
    subjobs: &mut Vec<Job>,
    batch: &mut LiveBatch,
) -> Vec<Entry> {
    let mut entries = Vec::new();
    // Only the detailed walk opens files (the WOF probe), so only it pins the folder's whole
    // chain first. An inventory opens the folder itself once and checks where it really is
    // (`Shared::verify`): pinning every ancestor of every folder made scans 15-55x slower (1.0).
    let pinned = if sh.detect_wof {
        match crate::local::directory(Path::new(&display_path(&job.path))) {
            Ok(p) => Some(p),
            Err(_) => { sh.progress.add_directory_error(|| display_path(&job.path).into()); return entries; }
        }
    } else {
        None
    };
    let is_root = job.top == NO_JOB;
    let mut top_names: Vec<(String, u64)> = Vec::new();
    let (mut files, mut folders, mut bytes) = (0u64, 0u64, 0u64);
    let mut visit = |wname: &[u16], raw_attrs: u32, tag: u32, size: u64, alloc: u64, modified: u64, id: u64| -> bool {
        if sh.cancelled() { return false; }
        let dot = wname == [b'.' as u16] || wname == [b'.' as u16, b'.' as u16];
        let excluded = !dot && sh.progress.has_exclusions() && sh.progress.excludes(&Path::new(&display_path(&job.path)).join(String::from_utf16_lossy(wname)));
        if !dot && !excluded {
            let name = String::from_utf16_lossy(wname);
            let mut attrs = raw_attrs | if raw_attrs & attr::REPARSE_POINT != 0 && tag == 0x8000_0017 { attr::WOF } else { 0 };
            if size > 0 && attrs & (attr::DIRECTORY | attr::REPARSE_POINT | attr::COMPRESSED | attr::OFFLINE | 0x0004_0000 | 0x0040_0000) == 0 {
                if let Some(pinned) = &pinned {
                    #[cfg(test)]
                    sh.progress.wof_probes.fetch_add(1, Ordering::Relaxed);
                    match pinned.child_externally_backed(&name) {
                        Ok(true) => attrs |= attr::WOF,
                        Ok(false) => {},
                        Err(_) => {
                            attrs |= attr::WOF_UNCHECKED;
                            sh.progress.add_errors(1);
                        }
                    }
                } else if sh.verify.is_some() {
                    attrs |= attr::WOF_UNCHECKED;
                }
            }
            let is_dir = attrs & attr::DIRECTORY != 0;
            let slot = if is_root { entries.len() as u32 } else { job.top };
            let mut child_job = NO_JOB;
            if is_dir {
                folders += 1;
                if attrs & attr::REPARSE_POINT == 0 {
                    child_job = sh.next_id.fetch_add(1, Ordering::Relaxed);
                    let mut path = Vec::with_capacity(job.path.len() + 1 + wname.len());
                    path.extend_from_slice(&job.path);
                    if path.last() != Some(&(b'\\' as u16)) {
                        path.push(b'\\' as u16);
                    }
                    path.extend_from_slice(wname);
                    subjobs.push(Job { id: child_job, path, top: slot });
                }
            } else {
                files += 1;
                bytes += size;
                batch.add_file(&name, size);
                if is_root {
                    batch.add_top(slot as usize, size);
                }
            }
            if is_root {
                top_names.push((name.clone(), 0));
            }
            entries.push(Entry { name, size, allocated: alloc, attrs, modified, id, job: child_job });
        }
        true
    };
    // the detailed walk lists through the folder it pinned (that handle may list it)
    let listed = match (&sh.verify, pinned.as_ref().and_then(|p| p.handle().ok())) {
        (_, Some(h)) => dir::list_alloc(h, buf, &mut visit),
        (Some((root, root_len)), None) => list_by_handle(job, root, *root_len, buf, &mut visit),
        (None, None) => list_by_name(job, find, pattern, &mut visit),
    };
    if !listed {
        sh.progress.add_directory_error(|| display_path(&job.path).into());
    }
    if is_root {
        sh.progress.top_reset(top_names);
    } else {
        batch.add_top(job.top as usize, bytes);
    }
    sh.progress.add_counts(files, folders, bytes);
    entries
}

/// What a listing calls for each entry: (name, attributes, reparse tag, size, last written,
/// file id); false stops the listing.
pub(crate) type Visit<'a> = dyn FnMut(&[u16], u32, u32, u64, u64, u64) -> bool + 'a;

/// [`Visit`] with the entry's allocation size after its size (0: the listing has no such
/// field, or the file is resident in its MFT record).
pub(crate) type VisitAlloc<'a> = dyn FnMut(&[u16], u32, u32, u64, u64, u64, u64) -> bool + 'a;

/// Each entry of `job`'s folder as (name, attributes, reparse tag, size, modified), by name
/// (`FindFirstFileExW`). False when the listing failed (a folder that is gone is not a failure).
/// This listing has no allocation size, so every entry is given 0 and the caller rounds up.
fn list_by_name(job: &Job, find: &mut WIN32_FIND_DATAW, pattern: &mut Vec<u16>, visit: &mut VisitAlloc<'_>) -> bool {
    pattern.clear();
    pattern.extend_from_slice(&job.path);
    if pattern.last() != Some(&(b'\\' as u16)) {
        pattern.push(b'\\' as u16);
    }
    pattern.push(b'*' as u16);
    pattern.push(0);
    // SAFETY: `pattern` is NUL-terminated, `find` is a valid WIN32_FIND_DATAW.
    let h = unsafe {
        FindFirstFileExW(
            pattern.as_ptr(),
            FindExInfoBasic,
            find as *mut WIN32_FIND_DATAW as *mut _,
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        // SAFETY: trivially safe.
        return unsafe { GetLastError() } == ERROR_FILE_NOT_FOUND;
    }
    let mut ok = true;
    loop {
        let len = find.cFileName.iter().position(|&c| c == 0).unwrap_or(find.cFileName.len());
        let size = (u64::from(find.nFileSizeHigh) << 32) | u64::from(find.nFileSizeLow);
        let modified = (u64::from(find.ftLastWriteTime.dwHighDateTime) << 32) | u64::from(find.ftLastWriteTime.dwLowDateTime);
        if !visit(&find.cFileName[..len], find.dwFileAttributes, find.dwReserved0, size, 0, modified, 0) { break; }
        // SAFETY: `h` is a valid find handle.
        if unsafe { FindNextFileW(h, find) } == 0 {
            // SAFETY: trivially safe.
            ok = unsafe { GetLastError() } == ERROR_NO_MORE_FILES;
            break;
        }
    }
    // SAFETY: `h` is a valid find handle, closed once.
    unsafe { FindClose(h) };
    ok
}

/// [`list_by_name`] through a handle to the folder itself, after checking that it is a plain
/// folder at `root` plus the job's own relative path. A folder that has become a link, or whose
/// path now leads elsewhere, is not listed (and counts as unreadable).
fn list_by_handle(job: &Job, root: &[u16], root_len: usize, buf: &mut Vec<u64>, visit: &mut VisitAlloc<'_>) -> bool {
    let h = match dir::open(&job.path) {
        Ok(h) => h,
        Err(e) => return e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32),
    };
    let expected = expected_path(root, &job.path[root_len.min(job.path.len())..]);
    if !dir::is_plain_dir(&h) || dir::real_path(&h).ok().as_deref() != Some(&expected[..]) {
        return false;
    }
    dir::list_alloc(&h, buf, visit)
}

/// Where a queued folder must really be: the root's real path (volume included) and the job's
/// path below the root, joined by exactly one `\` (a drive root's job path keeps its own).
/// Compared exactly, in Windows' own UTF-16 units (never decoded: two names with different
/// unpaired surrogates would both decode to U+FFFD), so a folder of another case on a
/// case-sensitive volume is not taken either.
fn expected_path(root: &[u16], below: &[u16]) -> Vec<u16> {
    const SEP: u16 = b'\\' as u16;
    let start = below.iter().position(|&c| c != SEP).unwrap_or(below.len());
    let end = below.iter().rposition(|&c| c != SEP).map_or(start, |i| i + 1);
    let rel = &below[start..end.max(start)];
    let mut out = root.to_vec();
    if !rel.is_empty() {
        out.push(SEP);
        out.extend_from_slice(rel);
    }
    out
}

/// Folders opened as themselves and listed through their handle.
pub(crate) mod dir {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FileBasicInfo, GetFileInformationByHandleEx, GetFinalPathNameByHandleW, FILE_BASIC_INFO};

    pub(super) fn open(long: &[u16]) -> std::io::Result<OwnedHandle> {
        const LIST_DIRECTORY: u32 = 0x1;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const OPEN_EXISTING: u32 = 3;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let mut w = long.to_vec();
        w.push(0);
        // SAFETY: `w` is NUL-terminated; the handle is owned below.
        let h = unsafe { CreateFileW(w.as_ptr(), LIST_DIRECTORY | SYNCHRONIZE, 0x1 | 0x2 | 0x4, std::ptr::null(), OPEN_EXISTING, BACKUP_SEMANTICS | OPEN_REPARSE_POINT, std::ptr::null_mut()) };
        if h as isize == -1 { return Err(std::io::Error::last_os_error()); }
        // SAFETY: a fresh handle from CreateFileW.
        Ok(unsafe { OwnedHandle::from_raw_handle(h) })
    }

    /// Check the attributes on the opened folder itself. FAT32 rejects FileAttributeTagInfo,
    /// and FileBasicInfo supplies the flags needed to refuse reparse points.
    pub(super) fn is_plain_dir(h: &OwnedHandle) -> bool {
        let mut info = FILE_BASIC_INFO::default();
        // SAFETY: the pointer and size match the FileBasicInfo output structure.
        let ok = unsafe { GetFileInformationByHandleEx(h.as_raw_handle(), FileBasicInfo, (&mut info as *mut FILE_BASIC_INFO).cast(), std::mem::size_of::<FILE_BASIC_INFO>() as u32) } != 0;
        ok && info.FileAttributes & (crate::attr::DIRECTORY | crate::attr::REPARSE_POINT) == crate::attr::DIRECTORY
    }

    /// Where the opened folder really is, with its volume (`\\?\Volume{...}`) and the names'
    /// own case, without a trailing `\`, in UTF-16 units as Windows gives them.
    pub(super) fn real_path(h: &impl AsRawHandle) -> std::io::Result<Vec<u16>> {
        const VOLUME_NAME_GUID: u32 = 0x1;
        let mut out = vec![0u16; 512];
        loop {
            // SAFETY: `out` has the capacity given.
            let n = unsafe { GetFinalPathNameByHandleW(h.as_raw_handle(), out.as_mut_ptr(), out.len() as u32, VOLUME_NAME_GUID) } as usize;
            if n == 0 { return Err(std::io::Error::last_os_error()); }
            if n < out.len() {
                out.truncate(n);
                while out.last() == Some(&(b'\\' as u16)) { out.pop(); }
                return Ok(out);
            }
            if n > 65_536 { return Err(std::io::Error::other("The final path is too long")); }
            out.resize(n + 1, 0);
        }
    }

    /// [`list_alloc`] for callers that don't want the allocation size.
    pub(crate) fn list(h: &impl AsRawHandle, buf: &mut Vec<u64>, visit: &mut super::Visit<'_>) -> bool {
        list_alloc(h, buf, &mut |name, attrs, tag, size, _alloc, written, id| visit(name, attrs, tag, size, written, id))
    }

    /// Every entry: (name, attributes, reparse tag, size, allocation size, write time, file id),
    /// from FILE_ID_EXTD_DIR_INFO. A volume without that listing (FAT, for one) is listed as
    /// FindFirstFileExW's basic listing is (FILE_FULL_DIR_INFO), with no ids (0); so is an id
    /// wider than 64 bits (ReFS), which a handle's file index couldn't be compared with. Both
    /// listings hold AllocationSize at offset 48 (review P3-4); it is 0 for a file that lives
    /// inside its own MFT record.
    pub(crate) fn list_alloc(h: &impl AsRawHandle, buf: &mut Vec<u64>, visit: &mut super::VisitAlloc<'_>) -> bool {
        // (class, restart class, where the name starts)
        const ID_EXTD: (i32, i32, usize) = (19, 20, 88);
        const FULL: (i32, i32, usize) = (14, 15, 68);
        const NO_MORE_FILES: i32 = 18;
        if buf.len() < 8192 { buf.resize(8192, 0); } // 64 KiB, 8-byte aligned
        let bytes = buf.len() * 8;
        let mut kind = ID_EXTD;
        let mut class = kind.1;
        loop {
            // SAFETY: `buf` holds `bytes` bytes.
            if unsafe { GetFileInformationByHandleEx(h.as_raw_handle(), class, buf.as_mut_ptr().cast(), bytes as u32) } == 0 {
                let e = std::io::Error::last_os_error().raw_os_error();
                if class == ID_EXTD.1 && matches!(e, Some(1 | 50 | 87 | 124)) {
                    kind = FULL;
                    class = FULL.1;
                    continue;
                }
                return e == Some(NO_MORE_FILES);
            }
            class = kind.0;
            let at_name = kind.2;
            // SAFETY: the reads below stay inside `buf` (checked against `bytes`).
            let base = buf.as_ptr() as *const u8;
            let mut off = 0usize;
            loop {
                if off + at_name > bytes { return false; }
                let rd = |at: usize| unsafe { std::ptr::read_unaligned(base.add(off + at) as *const u32) };
                let rd64 = |at: usize| unsafe { std::ptr::read_unaligned(base.add(off + at) as *const u64) };
                let (next, written, size, alloc, attrs, name_len, ea) = (rd(0) as usize, rd64(24), rd64(40), rd64(48), rd(56), rd(60) as usize, rd(64));
                if off + at_name + name_len > bytes || name_len % 2 != 0 { return false; }
                // SAFETY: in bounds (checked above); u16 reads unaligned-safe via a copy.
                let name: Vec<u16> = (0..name_len / 2).map(|i| unsafe { std::ptr::read_unaligned(base.add(off + at_name + 2 * i) as *const u16) }).collect();
                let (tag, id) = if kind == ID_EXTD {
                    // ReparsePointTag, then the 128-bit FileId
                    let (low, high) = (rd64(72), rd64(80));
                    (rd(68), if high == 0 { low } else { 0 })
                } else {
                    // the reparse tag is in EaSize for a reparse point, as FindFirstFile's dwReserved0
                    (ea, 0)
                };
                if !visit(&name, attrs, if attrs & crate::attr::REPARSE_POINT != 0 { tag } else { 0 }, size, alloc, written, id) { return true; }
                if next == 0 { break; }
                off += next;
            }
        }
    }
}

/// What a listed file takes on the disk: the allocation size the listing gave, or the length
/// rounded up to a cluster where it gave none (review P3-4).
fn allocated_of(size: u64, listed: u64, cluster: u64) -> u64 {
    if listed != 0 {
        listed
    } else {
        round_up(size, cluster)
    }
}

pub(crate) fn round_up(size: u64, cluster: u64) -> u64 {
    if cluster == 0 {
        size
    } else {
        size.div_ceil(cluster) * cluster
    }
}

/// `C:\x` -> `\\?\C:\x`, `\\server\share` -> `\\?\UNC\server\share`. `abs` must be absolute.
pub(crate) fn long_path(abs: &Path) -> Vec<u16> {
    let s: Vec<u16> = abs.as_os_str().encode_wide().collect();
    let w = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
    if s.starts_with(&w(r"\\?\")) || s.starts_with(&w(r"\\.\")) {
        s
    } else if s.starts_with(&w(r"\\")) {
        let mut out = w(r"\\?\UNC\");
        out.extend_from_slice(&s[2..]);
        out
    } else {
        let mut out = w(r"\\?\");
        out.extend_from_slice(&s);
        out
    }
}

/// A `\\?\` path back to the usual form, for display.
pub(crate) fn display_path(p: &[u16]) -> String {
    let s = String::from_utf16_lossy(p);
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s
    }
}

pub(crate) fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// The volume root (`C:\`, or a mount folder) that `path` lives on, NUL-terminated.
pub(crate) fn volume_path_name(path: &Path) -> Option<Vec<u16>> {
    let p = wide(path.as_os_str());
    let mut buf = vec![0u16; 1024];
    // SAFETY: `p` is NUL-terminated, `buf` has the given capacity.
    if unsafe { GetVolumePathNameW(p.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } == 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0)?;
    buf.truncate(n + 1);
    Some(buf)
}

/// Bytes per cluster of the volume holding `path`.
pub(crate) fn cluster_size(path: &Path) -> Option<u64> {
    let root = volume_path_name(path)?;
    let (mut spc, mut bps, mut free, mut total) = (0u32, 0u32, 0u32, 0u32);
    // SAFETY: `root` is NUL-terminated; out-pointers are valid.
    if unsafe { GetDiskFreeSpaceW(root.as_ptr(), &mut spc, &mut bps, &mut free, &mut total) } == 0 {
        return None;
    }
    let c = u64::from(spc) * u64::from(bps);
    (c > 0).then_some(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(tag: &str) -> (std::path::PathBuf, crate::TestCleanup) {
        let mut dir = std::env::temp_dir().join(format!("sprawl-walk-{tag}-{}", std::process::id()));
        let cleanup = crate::TestCleanup::isolate(&mut dir);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // temp_dir() can be an 8.3 short name (as on a runner) while a scan says every folder
        // the long way: the test's own paths must say it the same way
        (crate::canonical_root(&dir), cleanup)
    }

    #[test]
    fn long_paths() {
        let s = |v: Vec<u16>| String::from_utf16(&v).unwrap();
        assert_eq!(s(long_path(Path::new(r"C:\x\y"))), r"\\?\C:\x\y");
        assert_eq!(s(long_path(Path::new(r"\\srv\share\x"))), r"\\?\UNC\srv\share\x");
        assert_eq!(s(long_path(Path::new(r"\\?\C:\x"))), r"\\?\C:\x");
        assert_eq!(display_path(&long_path(Path::new(r"\\srv\share\x"))), r"\\srv\share\x");
        assert_eq!(round_up(1, 4096), 4096);
        assert_eq!(round_up(0, 4096), 0);
        assert_eq!(round_up(8192, 4096), 8192);
    }

    #[test]
    #[ignore = "set SPRAWL_FAT_TEST_ROOT to a populated FAT32 or exFAT test path"]
    fn fat_inventory_matches_std_scan_without_file_ids() {
        let path = crate::canonical_root(Path::new(&std::env::var_os("SPRAWL_FAT_TEST_ROOT").unwrap()));
        let reference = crate::scan_std(&path, |_| {}).unwrap();
        assert!(reference.nodes[ROOT].files > 0 && reference.nodes[ROOT].folders > 0);
        let entries = |tree: &Tree| {
            (1..tree.nodes.len()).map(|i| {
                let node = &tree.nodes[i];
                (tree.path_of(i), (node.is_dir, node.size))
            }).collect::<std::collections::BTreeMap<_, _>>()
        };

        let tree = inventory(&path, &Progress::new()).unwrap();
        assert_eq!(tree.errors, reference.errors, "unreadable folders");
        assert_eq!(entries(&tree), entries(&reference));
        assert!(tree.nodes.iter().all(|node| node.id == 0));
    }

    #[test]
    fn interactive_inventory_does_not_probe_every_plain_file() {
        let (dir, _cleanup) = temp_dir("inventory-probes");
        let path = dir.join("busy.bin");
        fs::write(&path, vec![7u8; 8192]).unwrap();
        let progress = Progress::new();
        let fast = inventory(&dir, &progress).unwrap();
        assert_eq!(fast.nodes[ROOT].size, 8192);
        assert_eq!(fast.nodes[ROOT].files, 1);
        assert_eq!(fast.errors, 0, "listing must not probe each ordinary file's WOF backing");
        assert_eq!(progress.wof_probes.load(Ordering::Relaxed), 0);
        assert_ne!(fast.nodes[1].attributes & attr::WOF_UNCHECKED, 0);
        let detailed_progress = Progress::new();
        let detailed = walk(&dir, &detailed_progress).unwrap();
        assert_eq!(detailed.errors, 0);
        assert_eq!(detailed_progress.wof_probes.load(Ordering::Relaxed), 1, "explicit detailed walks retain WOF discovery");
        assert_eq!(detailed.nodes[1].attributes & attr::WOF_UNCHECKED, 0);
        let many = crate::scan_many_inventory(&[dir.clone()], &Progress::new()).unwrap();
        assert_eq!(many.method, ScanMethod::Walk);
        assert_eq!(many.errors, 0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pinned_inventory_for_mcp_does_not_probe_plain_files() {
        let (dir, _cleanup) = temp_dir("mcp-inventory-probes");
        fs::create_dir(dir.join("nested")).unwrap();
        fs::write(dir.join(r"nested\plain.bin"), [7; 8192]).unwrap();
        let progress = Progress::new();
        let tree = inventory_local_until(crate::local::directory(&dir).unwrap(), &progress, &|| false).unwrap();
        assert_eq!((tree.nodes[ROOT].files, tree.nodes[ROOT].size, tree.errors), (1, 8192, 0));
        assert_eq!(progress.wof_probes.load(Ordering::Relaxed), 0);
        let stopped = inventory_local_until(crate::local::directory(&dir).unwrap(), &progress, &|| true);
        assert_eq!(stopped.unwrap_err().kind(), io::ErrorKind::Interrupted);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_inventory_knows_which_file_each_entry_is() {
        // Astra 1.0.2 round 3, S1 #3: the clean-up tells the item scanned from another one put
        // at its path by the id the scan saw there
        let (dir, _cleanup) = temp_dir("ids");
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub").join("a.bin"), b"a").unwrap();
        let t = inventory(&dir, &Progress::new()).unwrap();
        let id_of = |p: &Path| {
            use std::os::windows::fs::OpenOptionsExt;
            let file = fs::OpenOptions::new().access_mode(0x80).custom_flags(0x0200_0000 | 0x0020_0000).open(p).unwrap();
            crate::local::identity(&file).unwrap().1
        };
        let sub = t.nodes[ROOT].children.iter().copied().find(|&c| t.nodes[c].name == "sub").unwrap();
        let a = t.nodes[sub].children[0];
        assert!(t.nodes[ROOT].id != 0 && t.nodes[ROOT].id == id_of(&dir), "the root");
        assert_eq!(t.nodes[sub].id, id_of(&dir.join("sub")));
        assert_eq!(t.nodes[a].id, id_of(&dir.join("sub").join("a.bin")));
        // the detailed walk too (a rescan after a clean-up uses it)
        let d = walk(&dir, &Progress::new()).unwrap();
        let sub = d.nodes[ROOT].children.iter().copied().find(|&c| d.nodes[c].name == "sub").unwrap();
        assert_eq!((d.nodes[ROOT].id, d.nodes[sub].id, d.nodes[d.nodes[sub].children[0]].id), (id_of(&dir), id_of(&dir.join("sub")), id_of(&dir.join("sub").join("a.bin"))));
        // a file scanned on its own knows which file it is too (round 4)
        let f = inventory(&dir.join("sub").join("a.bin"), &Progress::new()).unwrap();
        assert_eq!(f.nodes[ROOT].id, id_of(&dir.join("sub").join("a.bin")));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn queued_folders_are_expected_below_the_root_by_one_separator() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let vol = &w(r"\\?\Volume{1}");
        // a drive root: its job path ends in `\`, so a child's path below it has no leading one
        assert_eq!(expected_path(vol, &w("")), *vol);
        assert_eq!(expected_path(vol, &w("Users")), w(r"\\?\Volume{1}\Users"));
        assert_eq!(expected_path(vol, &w(r"Users\Me")), w(r"\\?\Volume{1}\Users\Me"));
        // a folder root, with or without a trailing separator given
        let root = &w(r"\\?\Volume{1}\Work");
        assert_eq!(expected_path(root, &w(r"\src")), w(r"\\?\Volume{1}\Work\src"));
        assert_eq!(expected_path(root, &w("src")), w(r"\\?\Volume{1}\Work\src"));
        assert_eq!(expected_path(root, &w(r"\src\")), w(r"\\?\Volume{1}\Work\src"));
        assert_eq!(expected_path(root, &w(r"\\")), *root);
        // exact: another case is another folder
        assert_ne!(expected_path(root, &w("SRC")), expected_path(root, &w("src")));
        // and two different unpaired surrogates are two names, not one U+FFFD (re-review S1 #7)
        assert_ne!(expected_path(root, &[0xD800]), expected_path(root, &[0xD801]));
        // and on the disk: a drive root's direct child is listed (one folder listing, no scan)
        let temp = std::path::absolute(std::env::temp_dir()).unwrap();
        let mut parts = temp.components();
        let drive = std::path::PathBuf::from(format!("{}\\", parts.next().unwrap().as_os_str().to_string_lossy()));
        let _ = parts.next();
        let child = drive.join(parts.next().unwrap().as_os_str());
        let root_job = long_path(&drive);
        let real = dir::real_path(&dir::open(&root_job).unwrap()).unwrap();
        assert!(String::from_utf16_lossy(&real).starts_with(r"\\?\Volume{"), "{}", String::from_utf16_lossy(&real));
        let mut seen = 0;
        let mut visit = |_: &[u16], _: u32, _: u32, _: u64, _: u64, _: u64, _: u64| { seen += 1; true };
        assert!(list_by_handle(&Job { id: 1, path: long_path(&child), top: 0 }, &real, root_job.len(), &mut Vec::new(), &mut visit), "{}", child.display());
        assert!(seen > 0);
    }

    #[test]
    fn a_folder_reached_through_a_junction_is_not_listed() {
        let mut base = std::env::temp_dir().join(format!("sprawl-walk-swap-{}", std::process::id()));
        let _cleanup = crate::TestCleanup::isolate(&mut base);
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("real").join("inner")).unwrap();
        std::fs::write(base.join("real").join("inner").join("secret.txt"), b"x").unwrap();
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(base.join("link")).arg(base.join("real")).output().is_ok_and(|o| o.status.success());
        if !made { let _ = std::fs::remove_dir_all(&base); return; }
        let abs = std::path::absolute(&base).unwrap();
        let root_job = long_path(&abs);
        let root = dir::real_path(&dir::open(&root_job).unwrap()).unwrap();
        let job = |p: &Path| Job { id: 1, path: long_path(p), top: 0 };
        let mut buf = Vec::new();
        let mut names = Vec::new();
        let mut visit = |w: &[u16], _: u32, _: u32, _: u64, _: u64, _: u64, _: u64| { names.push(String::from_utf16_lossy(w)); true };
        // the folder where it really is: listed
        assert!(list_by_handle(&job(&abs.join("real").join("inner")), &root, root_job.len(), &mut buf, &mut visit));
        // the same folder through a junction above it (a queued folder's parent swapped for a
        // link, Astra's case): refused, nothing listed
        assert!(!list_by_handle(&job(&abs.join("link").join("inner")), &root, root_job.len(), &mut buf, &mut visit));
        // the junction itself in place of a queued folder: refused
        assert!(!list_by_handle(&job(&abs.join("link")), &root, root_job.len(), &mut buf, &mut visit));
        assert_eq!(names.iter().filter(|n| *n == "secret.txt").count(), 1, "{names:?}");
        // and an inventory lists the link as a link, never what is behind it
        let t = inventory(&base, &Progress::new()).unwrap();
        assert_eq!((t.nodes[ROOT].files, t.errors), (1, 0));
        let _ = std::fs::remove_dir(base.join("link"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn excluded_scopes_are_not_enumerated_or_counted() {
        let (dir, _cleanup) = temp_dir("excluded");
        fs::create_dir_all(dir.join("skip/deep")).unwrap();
        fs::create_dir_all(dir.join("skip-other")).unwrap();
        fs::write(dir.join("skip/deep/secret"), vec![0u8; 100]).unwrap();
        fs::write(dir.join("skip-other/kept"), vec![0u8; 7]).unwrap();
        let excluded = dir.join("skip");
        let p = Progress::with_exclusions(&[excluded.clone()]);
        let tree = crate::scan_auto(&dir, &p).unwrap();
        // an elevated machine reads the whole volume through the MFT instead, and the same
        // exclusions hold there; where there is no MFT read to be had the scan walks
        if !crate::is_elevated() {
            assert_eq!(tree.method, ScanMethod::Walk);
        }
        assert_eq!(tree.nodes[ROOT].size, 7);
        assert_eq!(tree.nodes[ROOT].files, 1);
        assert!(!tree.nodes.iter().any(|n| n.name == "skip" || n.name == "secret"));
        assert_eq!(walk(&excluded, &p).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        let p = Progress::with_exclusions(std::slice::from_ref(&excluded));
        let many = crate::scan_many_inventory(&[dir.clone(), dir.join("skip-other")], &p).unwrap();
        // The second pick is inside the first. The non-excluded file still appears only once.
        assert_eq!((many.nodes[ROOT].size, many.nodes[ROOT].files), (7, 1));
        let p = Progress::with_exclusions(std::slice::from_ref(&excluded));
        let error = crate::scan_many_inventory(&[dir.clone(), excluded], &p).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn walk_matches_std_scan() {
        let (dir, _cleanup) = temp_dir("agree");
        // A few levels, many files, some empty folders.
        for a in 0..5 {
            let da = dir.join(format!("dir{a}"));
            fs::create_dir_all(da.join("empty")).unwrap();
            for b in 0..4 {
                let db = da.join(format!("sub{b}"));
                fs::create_dir_all(&db).unwrap();
                for f in 0..7 {
                    fs::write(db.join(format!("f{f}.{}", ["txt", "bin", "dat"][f % 3])), vec![1u8; a * 1000 + b * 100 + f]).unwrap();
                }
            }
            fs::write(da.join("top.log"), vec![0u8; 12345]).unwrap();
        }
        fs::write(dir.join("root.txt"), b"hello").unwrap();

        let p = Progress::new();
        let fast = walk_with(&dir, &p, 3).unwrap();
        let slow = crate::scan_std(&dir, |_| {}).unwrap();
        assert_eq!(fast.nodes.len(), slow.nodes.len());
        let (fr, sr) = (&fast.nodes[ROOT], &slow.nodes[ROOT]);
        assert_eq!((fr.size, fr.files, fr.folders), (sr.size, sr.files, sr.folders));
        assert_eq!(fast.errors, 0);
        // Same paths with the same sizes and times. (A folder's time in its parent's listing
        // can lag behind the folder itself on NTFS, so only file times are compared.)
        let collect = |t: &Tree| {
            let mut v: Vec<(String, bool, u64, u64, Option<std::time::SystemTime>)> = (0..t.nodes.len())
                .map(|i| {
                    let n = &t.nodes[i];
                    (t.path_of(i).display().to_string(), n.is_dir, n.size, n.files, if n.is_dir { None } else { n.modified })
                })
                .collect();
            v.sort_by(|a, b| a.0.cmp(&b.0));
            v
        };
        assert_eq!(collect(&fast), collect(&slow));
        // Children have higher indices than parents.
        for (i, n) in fast.nodes.iter().enumerate() {
            for &c in &n.children {
                assert!(c > i);
                assert_eq!(fast.nodes[c].parent, Some(i));
            }
        }
        // Allocated is what the volume gives each file (the length rounded up where it gives
        // nothing), and is summed.
        let cluster = cluster_size(&dir).unwrap();
        let alloc: u64 = fast
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| !n.is_dir)
            .map(|(i, n)| allocated_of(n.size, allocation_of(&fast.path_of(i)), cluster))
            .sum();
        assert_eq!(fr.allocated, alloc);
        // Progress agrees with the tree.
        let s = p.snapshot();
        assert_eq!((s.files, s.folders, s.bytes), (fr.files, fr.folders, fr.size));
        assert_eq!(s.method, ScanMethod::Walk);
        assert_eq!(s.top.len(), 6);
        assert_eq!(s.top.iter().map(|t| t.1).sum::<u64>(), fr.size);
        assert!(s.by_ext.iter().any(|e| e.0 == "log" && e.2 == 5));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn junctions_are_not_followed() {
        let (dir, _cleanup) = temp_dir("junction");
        let target = dir.join("target");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("big.bin"), vec![0u8; 5000]).unwrap();
        let link = dir.join("link");
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok {
            eprintln!("mklink /J unavailable; skipping");
            return;
        }
        let tree = walk(&dir, &Progress::new()).unwrap();
        let root = &tree.nodes[ROOT];
        assert_eq!(root.size, 5000);
        assert_eq!(root.files, 1);
        let l = root.children.iter().map(|&c| &tree.nodes[c]).find(|n| n.name == "link").unwrap();
        assert!(l.is_reparse_point());
        assert!(l.children.is_empty());
        assert!(walk(&link, &Progress::new()).is_err(), "an explicit junction root must not be entered");
        assert!(crate::scan_auto(&link.join("big.bin"), &Progress::new()).is_err(), "a junction ancestor must not be followed either");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deep_paths_beyond_max_path() {
        let (dir, _cleanup) = temp_dir("deep");
        let mut p = long_path(&dir);
        let seg: Vec<u16> = "\\abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz".encode_utf16().collect();
        for _ in 0..6 {
            p.extend_from_slice(&seg);
        }
        let deep = std::path::PathBuf::from(String::from_utf16(&p).unwrap());
        assert!(fs::create_dir_all(&deep).is_ok());
        fs::write(deep.join("x.txt"), b"12345").unwrap();
        let tree = walk(&dir, &Progress::new()).unwrap();
        assert_eq!(tree.nodes[ROOT].size, 5);
        assert_eq!(tree.nodes[ROOT].folders, 6);
        assert_eq!(tree.errors, 0);
        let _ = fs::remove_dir_all(String::from_utf16(&long_path(&dir)).unwrap());
    }

    /// What the volume really gives a file (FILE_STANDARD_INFO's AllocationSize).
    fn allocation_of(p: &Path) -> u64 {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::GetFileInformationByHandleEx;
        let f = fs::File::open(p).unwrap();
        let mut info = [0u8; 24]; // AllocationSize, EndOfFile, NumberOfLinks and two flags
        // SAFETY: the buffer is the size given; class 1 is FileStandardInfo.
        assert!(unsafe { GetFileInformationByHandleEx(f.as_raw_handle(), 1, info.as_mut_ptr().cast(), 24) } != 0);
        u64::from_le_bytes(info[..8].try_into().unwrap())
    }

    #[test]
    fn allocated_comes_from_the_listing_when_it_has_one() {
        // review P3-4: a sparse file takes far less than its length rounded up to a cluster
        let (dir, _cleanup) = temp_dir("allocated");
        let sparse = dir.join("sparse.bin");
        fs::write(&sparse, b"").unwrap();
        let made = std::process::Command::new("fsutil").args(["sparse", "setflag"]).arg(&sparse).output().is_ok_and(|o| o.status.success());
        if made {
            use std::io::{Seek, SeekFrom, Write};
            let mut f = fs::OpenOptions::new().write(true).open(&sparse).unwrap();
            f.seek(SeekFrom::Start(1_000_000)).unwrap();
            f.write_all(b"x").unwrap();
            drop(f);
        } else {
            eprintln!("fsutil sparse unavailable; only the fallback is checked");
        }
        let tiny = dir.join("tiny.txt");
        fs::write(&tiny, b"abc").unwrap();
        let cluster = cluster_size(&dir).unwrap();
        // the rule itself: the listing's number, or the length rounded up when it gave none
        assert_eq!(allocated_of(5000, 8192, 4096), 8192);
        assert_eq!(allocated_of(5000, 4096, 4096), 4096, "a compressed file is not rounded up");
        assert_eq!(allocated_of(5000, 0, 4096), 8192, "no allocation size: the length rounded up");
        assert_eq!(allocated_of(0, 0, 4096), 0);
        for t in [inventory(&dir, &Progress::new()).unwrap(), walk(&dir, &Progress::new()).unwrap()] {
            let node = |name: &str| t.nodes.iter().find(|n| n.name == name).unwrap().clone();
            if made {
                let n = node("sparse.bin");
                assert_eq!(n.size, 1_000_001);
                assert_eq!(n.allocated, allocation_of(&sparse), "the listing's own allocation size");
                assert!(n.allocated < round_up(n.size, cluster), "a sparse file is not the length rounded up");
            }
            // a file small enough to live inside its MFT record has no allocation size of its
            // own: the length rounded up stays the fallback
            let real = allocation_of(&tiny);
            assert_eq!(node("tiny.txt").allocated, if real == 0 { round_up(3, cluster) } else { real });
            assert_eq!(t.nodes[ROOT].allocated, t.nodes.iter().filter(|n| !n.is_dir).map(|n| n.allocated).sum::<u64>());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn listing_by_name_has_no_allocation_size() {
        let (dir, _cleanup) = temp_dir("by-name");
        fs::write(dir.join("a.bin"), vec![0u8; 9000]).unwrap();
        // SAFETY: WIN32_FIND_DATAW is plain old data; all-zero is a valid value.
        let mut find: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
        let mut seen: Vec<(String, u64, u64)> = Vec::new();
        let mut visit = |w: &[u16], _: u32, _: u32, size: u64, alloc: u64, _: u64, _: u64| {
            seen.push((String::from_utf16_lossy(w), size, alloc));
            true
        };
        let job = Job { id: 0, path: long_path(&std::path::absolute(&dir).unwrap()), top: NO_JOB };
        assert!(list_by_name(&job, &mut find, &mut Vec::new(), &mut visit));
        let a = seen.iter().find(|e| e.0 == "a.bin").unwrap();
        assert_eq!((a.1, a.2), (9000, 0), "FindFirstFileExW gives no allocation size");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_panicking_worker_releases_its_job() {
        // review P3-5: without the guard the other workers wait for a folder nobody finishes
        let progress = Progress::new();
        let shared = Shared {
            queue: Mutex::new(Queue { jobs: Vec::new(), pending: 1 }),
            cv: Condvar::new(),
            next_id: AtomicU32::new(1),
            progress: &progress,
            stop: None,
            detect_wof: false,
            verify: None,
        };
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = JobGuard { sh: &shared, armed: true };
            panic!("a worker panicked while listing");
        }));
        std::panic::set_hook(hook);
        assert!(caught.is_err());
        assert_eq!(shared.queue.lock().unwrap().pending, 0, "the job must not stay pending");
        assert_eq!(progress.errors(), 1, "the folder is counted unreadable");
        // a worker that took no job leaves the count alone
        drop(JobGuard { sh: &shared, armed: false });
        assert_eq!(progress.errors(), 1);
    }

    #[test]
    fn single_file_and_cancel() {
        let (dir, _cleanup) = temp_dir("single");
        let f = dir.join("one.txt");
        fs::write(&f, b"abc").unwrap();
        let t = walk(&f, &Progress::new()).unwrap();
        assert_eq!(t.nodes.len(), 1);
        assert_eq!(t.nodes[ROOT].size, 3);
        let p = Progress::new();
        p.cancel();
        assert_eq!(walk(&dir, &p).unwrap_err().kind(), io::ErrorKind::Interrupted);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn external_stop_interrupts_inventory_inside_one_directory() {
        let temp = crate::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-inventory-stop").unwrap();
        for i in 0..256 { fs::write(temp.path().join(format!("{i}.txt")), b"fixture").unwrap(); }
        let progress = Progress::new();
        let calls = AtomicU32::new(0);
        let stop = || calls.fetch_add(1, Ordering::Relaxed) >= 32;
        let e = walk_mode(temp.path(), &progress, 1, false, Some(&stop)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
        // The root has no subdirectories. Reaching the stop threshold with one worker
        // required the per-entry check, but listing all 256 would make far more calls.
        assert!((33..48).contains(&calls.load(Ordering::Relaxed)));
        assert!(!progress.is_cancelled(), "it used the cleanup stop source");
    }
}
