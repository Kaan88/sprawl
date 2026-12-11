//! Applying an update, shared by both front ends (1.0.16's `crates/sprawl/src/update.rs`, moved
//! here so the port runs the same steps): downloading and staging the signed files, swapping
//! them in with a recovery copy, Setup for a copy installed for all users, the hand-off from an
//! elevated copy to one without administrator rights, the restart, and the words for each.
//! What is checked and how files are swapped is `sprawl_install`'s; this is the order of the
//! steps and what they say.
//!
//! Every step that touches files takes its folder as an argument and every download goes
//! through a fetcher the caller gives, so tests run them on temp folders with fixed bytes. The
//! front end decides when a step may run (no scan or clean-up running, a run that may write)
//! and shows what it says.
//!
//! - **Per-user copy** (anywhere but Program Files): [`stage`] downloads each file of the
//!   signed list into `<folder>\.sprawl-update`, checking size and SHA-256; [`install`] checks
//!   them again, stops the other Sprawl processes of this installation (the caller's
//!   `stop_others`, asked about first: [`others_question`]), keeps a complete recovery copy of
//!   the old files in `.sprawl-recovery`, moves each old file aside to `<name>.old` and the new
//!   one in by its checked handle, rolls back when a step fails, and holds the new files so
//!   they can't change until the new Sprawl has been started ([`restart_args`]).
//! - **All-users copy** (Program Files): [`fetch_setup`] downloads the release's Setup into a
//!   new folder under `%LOCALAPPDATA%\Sprawl`, checks it, holds it ([`HeldSetup`]) and the
//!   front end runs it as administrator ([`run_elevated_process`], [`SETUP_ARGS`]) and waits,
//!   hidden, for it to end ([`close_when_ended`]); a Setup that fails brings the window back.
//! - **Elevated copy**: nothing is written while elevated. [`hand_off_unelevated`] starts this
//!   exe as the signed-in user with [`RESUME_ARG`] and the version; that copy takes it with
//!   [`resume_request`], waits for the elevated one to close, and updates.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sprawl_install::setup::{clean_stage, remove_old, swap_in, STAGE};
use sprawl_install::{newer, REPO};

use crate::update_logic::{Avail, Fetcher};

/// The argument an elevated Sprawl passes to the copy it starts without administrator rights.
pub const RESUME_ARG: &str = "--resume-update";

/// How Setup runs for an update: progress only, Sprawl closed and started again after
/// (`installer/sprawl.iss` starts `sprawl.exe --from-setup` when it sees `/RESTARTSPRAWL`).
pub const SETUP_ARGS: &str = "/SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /RESTARTSPRAWL";

/// How long Sprawl waits, hidden, for a Setup it started: longer than any install takes. Then
/// it exits anyway, so no hidden copy stays for good behind a Setup that hangs.
pub const SETUP_WAIT: Duration = Duration::from_secs(30 * 60);

/// How long a handed-over update waits for the elevated copy that handed it over to close.
pub const HANDOFF_WAIT: Duration = Duration::from_secs(20);

/// A downloaded file waiting to be swapped in: name, where it is, its expected SHA-256.
pub type Staged = Vec<(String, PathBuf, String)>;

// What the steps say (1.0.16's words).

/// Update and restart while a scan or file operation runs.
pub const BUSY: &str = "A scan or file operation is running. Update when it has finished.";
/// The files are downloaded but a scan or file operation started meanwhile.
pub const BUSY_SWAP: &str = "A scan or file operation is running; press Update again when it's done.";
/// Setup is downloaded but a scan or file operation started meanwhile.
pub const BUSY_SETUP: &str = "A scan or file operation started meanwhile; try again when it's done.";
/// A run that may not change anything (a picture, a sealed profile).
pub const DISABLED: &str = "Updates are disabled in this run.";
pub const NOT_NEWER: &str = "This update is not newer than this copy of Sprawl.";
pub const CLOSING_OTHERS: &str = "Closing other Sprawl processes before updating...";
pub const REOPENING: &str = "Reopening Sprawl without administrator rights to install the update...";
pub const RESUMING: &str = "Installing the update without administrator rights...";
pub const WAITING_FOR_ADMIN: &str = "Waiting for the administrator copy of Sprawl to close...";
pub const STARTING_SETUP: &str = "Starting Setup (Windows asks for administrator rights)...";
pub const SETUP_DECLINED: &str = "Setup didn't start: administrator rights were not given. Nothing was changed.";
/// The new files are in but the new Sprawl didn't start.
pub const REOPEN_BY_HAND: &str = "Updated. Close and open Sprawl to use the new version.";
/// Why a hand-off could not be taken: this copy is elevated too.
pub const RESUME_REFUSED: &str = "Sprawl could not reopen without administrator rights to install the update. Close Sprawl, turn off Options > Always Run as Administrator, open Sprawl normally and update.";

/// A step of the update failed with `why`.
pub fn failed_words(why: &str) -> String {
    format!("The update didn't work: {why}")
}

/// The hand-off to a copy without administrator rights failed with `why`.
pub fn hand_off_failed_words(why: &str) -> String {
    format!("{why}. Close Sprawl, turn off Options > Always Run as Administrator, and update from a normal Sprawl.")
}

/// What Sprawl says when it comes back after a Setup that failed.
pub fn setup_failed_words(code: u32) -> String {
    format!("Setup ended with a problem (exit code {code}) and may not have updated Sprawl. This copy is still the one installed. Try the update again, or get Setup from github.com/{REPO}/releases.")
}

/// The question asked before the update stops `others` other Sprawl processes: its title, text
/// and the action's button (the other is No).
pub fn others_question(others: usize) -> (&'static str, String, &'static str) {
    let (are, them) = if others == 1 { (" is", "it") } else { ("es are", "them") };
    let text = format!("{others} other Sprawl process{are} running: another window, the low-space check, or an AI app connected to Sprawl. Updating closes {them} at once; a clean-up running there stops part way.\n\nClose {them} first if you can, or let the update close {them}.");
    ("Close the other Sprawl processes?", text, "Close and update")
}

/// The program file a release swaps in and the restart starts again.
pub const PROGRAM: &str = "sprawl.exe";

/// Whether the copy running as `exe` may update itself by a swap: only a `sprawl.exe` (any
/// case). A copy running under another name (the 1.0 reference build's `sprawl-winui.exe`, or an
/// old preview's `sprawl-next.exe`, beside a `sprawl.exe`) would replace a `sprawl.exe` it never
/// stopped and then start its own, unchanged file again.
pub fn swappable(exe: &Path) -> Result<(), String> {
    let name = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if name.eq_ignore_ascii_case(PROGRAM) {
        Ok(())
    } else {
        Err(format!("This copy of Sprawl runs as {name}, not {PROGRAM}, so it can't update itself. Get the new version from github.com/{REPO}/releases."))
    }
}

/// Installed for all users, in Program Files: Setup updates this copy, not a swap.
pub fn all_users_copy() -> bool {
    sprawl_install::machine::is_protected_copy()
}

/// The installed copy (Setup's or the old installer's), whose Apps entry an update keeps current.
pub fn installed_copy() -> bool {
    sprawl_install::setup::is_installed_copy()
}

/// The other Sprawl processes of this installation and this account: how many run, stopping
/// them (each verified by handle, never by name alone), and waiting at most `wait` for the
/// ones this copy can't stop (an elevated copy that handed an update over and is closing).
pub fn count_others() -> Result<usize, String> {
    sprawl_install::processes::count_other_instances()
}

pub fn stop_others() -> Result<usize, String> {
    sprawl_install::processes::stop_other_instances()
}

pub fn wait_for_admin(wait: Duration) -> Result<usize, String> {
    sprawl_install::processes::wait_for_unstoppable(wait)
}

/// The folder this program runs from.
pub fn program_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from))
}

/// Where Setup is downloaded: a new folder under `%LOCALAPPDATA%\Sprawl` each time.
pub fn setup_parent() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Sprawl"))
}

/// At start, for `--resume-update <version>`: the version an elevated copy asked this one to
/// install. The request is bound to this launch (an argument, not a file) and used once. It is
/// accepted only when Windows confirms this copy is not elevated (`elevated`, from
/// `sprawl_core::elevation`); anyone able to start Sprawl with it could equally press Update,
/// and the release must still be newer than `current`, signed and match. None: no request, or
/// a version that is no version or not newer (ignored, as 1.0.16 ignores it).
pub fn resume_request(arg: Option<String>, elevated: Option<bool>, current: &str) -> Option<Result<String, String>> {
    let version = arg?;
    if elevated != Some(false) {
        return Some(Err(RESUME_REFUSED.into()));
    }
    let ok = sprawl_install::parse_version(&version).is_some() && newer(&version, current);
    ok.then_some(Ok(version))
}

/// An elevated Sprawl can't update its per-user folder (1.0 refused, which left "Always run as
/// administrator" copies unable to update). Start `exe` as the signed-in user without
/// administrator rights (with the desktop shell as its parent) and let that copy download,
/// check and install. Nothing is written while elevated.
pub fn hand_off_unelevated(exe: &Path, version: &str) -> Result<(), String> {
    if sprawl_install::parse_version(version).is_none() {
        return Err("the release's version is not valid".into());
    }
    sprawl_core::identity::launch_unelevated(exe, &[RESUME_ARG, version])
        .map(drop)
        .map_err(|e| format!("could not start Sprawl without administrator rights ({e})"))
}

/// Download each file of `a` into `<dir>\.sprawl-update` with `fetch`, checking its size and
/// SHA-256 against the signed list. `progress` hears what is being downloaded.
pub fn stage(a: &Avail, dir: &Path, fetch: &mut Fetcher<'_>, progress: &dyn Fn(String)) -> Result<Staged, String> {
    use std::io::Write;
    sprawl_install::setup::per_user_only()?;
    let root = sprawl_core::local::directory(dir).map_err(|e| e.to_string())?;
    let dir = &root.path;
    if sprawl_install::recovery::running_copy() {
        return Err("This is the retained recovery copy. Use Sprawl Setup to restore the main installation.".into());
    }
    let st = dir.join(STAGE);
    clean_stage(dir);
    let cant = || format!("Sprawl's folder ({}) can't be written to, so it can't update itself here. Get the new version from github.com/{REPO}/releases.", dir.display());
    std::fs::create_dir(&st).map_err(|_| cant())?;
    // a folder put there as a link could send the files elsewhere
    let _stage = sprawl_core::local::directory(&st).map_err(|_| cant())?;
    let mut out = Vec::new();
    for (i, (f, url)) in a.files.iter().enumerate() {
        if !sprawl_install::valid_name(&f.name) {
            return Err("Invalid update file name".into());
        }
        progress(format!("Downloading {} of {}: {} ({:.1} MB)", i + 1, a.files.len(), f.name, f.size as f64 / 1048576.0));
        let bytes = fetch(url, (f.size as usize).saturating_add(1).min(512 << 20))?;
        if bytes.len() as u64 != f.size || sprawl_install::sha256_hex(&bytes) != f.sha256 {
            return Err(format!("{} didn't download intact; nothing was changed", f.name));
        }
        let p = st.join(&f.name);
        let mut target = std::fs::OpenOptions::new().write(true).create_new(true).open(&p).map_err(|e| format!("could not create {}: {e}", f.name))?;
        target.write_all(&bytes).and_then(|_| target.sync_all()).map_err(|e| format!("could not save {}: {e}", f.name))?;
        out.push((f.name.clone(), p, f.sha256.clone()));
    }
    Ok(out)
}

/// Whether this copy may put `version` in: it runs without administrator rights, and the
/// version is newer than `current`. Asked first, before the front end's own checks.
pub fn may_install(version: &str, current: &str) -> Result<(), String> {
    sprawl_install::setup::per_user_only()?;
    if !newer(version, current) {
        return Err(NOT_NEWER.into());
    }
    Ok(())
}

/// `sprawl_install::setup::per_user_only`'s words (that file stays 1.0.16's, see
/// sprawl-release's acceptance tests): elevated, and Windows couldn't say.
pub const ELEVATED: &str = "Close Sprawl and reopen it normally to update or maintain this per-user installation.";
pub const ELEVATION_UNKNOWN: &str = "Windows could not establish that Sprawl is running without administrator rights.";

/// [`may_install`] with whether this copy runs as administrator already read (`elevated`,
/// None: Windows couldn't say), as a front end's machine reads it. The swap itself
/// ([`install`]) still asks Windows before it changes anything.
pub fn may_install_as(elevated: Option<bool>, version: &str, current: &str) -> Result<(), String> {
    match elevated {
        Some(false) => {}
        Some(true) => return Err(ELEVATED.into()),
        None => return Err(ELEVATION_UNKNOWN.into()),
    }
    if !newer(version, current) {
        return Err(NOT_NEWER.into());
    }
    Ok(())
}

/// Put the checked, staged files into `dir`: what can be checked first is (so a bad download
/// doesn't close the other windows), then `stop_others` closes the other Sprawl processes of
/// this installation (the user agreed), then the files are swapped in with a recovery copy and
/// rollback (`sprawl_install::setup::swap_in`), then the new files are held, hashed from their
/// open handles, until the caller has started the new Sprawl (drop what this returns after).
/// `register`: this is the installed copy, so its Apps entry gets the new version. `say` hears
/// what is happening. The error is what the bar says.
pub fn install(
    dir: &Path,
    version: &str,
    staged: &[(String, PathBuf, String)],
    register: bool,
    stop_others: &mut dyn FnMut() -> Result<usize, String>,
    say: &mut dyn FnMut(&str),
) -> Result<Vec<sprawl_core::local::LocalFile>, String> {
    if let Err(e) = sprawl_install::setup::preflight(dir, staged) {
        return Err(failed_words(&e));
    }
    say(CLOSING_OTHERS);
    stop_others()?;
    // The installer hashes open sources and publishes those exact handles.
    swap_in(dir, version, staged).map_err(|e| failed_words(&e))?;
    let held = sprawl_install::setup::verified_launch(dir, staged)
        .map_err(|e| format!("The replacement could not be verified for launch: {e}. Reinstall with Sprawl Setup."))?;
    clean_stage(dir);
    if register {
        let _ = sprawl_install::setup::register(dir, version);
    }
    Ok(held)
}

/// What the new Sprawl is started with after a swap: the folder of the scan on screen, unless
/// it is a CSV or several folders (1.0.16 passes the same).
pub fn restart_args(tree: Option<&sprawl_core::Tree>) -> Vec<OsString> {
    match tree {
        Some(t) if t.method != sprawl_core::ScanMethod::Csv && t.nodes[sprawl_core::ROOT].name != sprawl_core::MULTIPLE => {
            vec![t.path_of(sprawl_core::ROOT).into_os_string()]
        }
        _ => Vec::new(),
    }
}

/// At start, in a run that may change files: what earlier updates left in the program's
/// folder `dir` (a recovery copy the running version no longer needs, `.old` files, a staging
/// folder) and Setup downloads under `setup_parent` (Setup has finished with them by the next
/// start). Never when elevated.
pub fn startup_cleanup(dir: Option<&Path>, setup_parent: Option<&Path>) {
    if sprawl_install::setup::per_user_only().is_err() {
        return;
    }
    if let Some(dir) = dir {
        sprawl_install::recovery::cleanup(dir);
        remove_old(dir);
        clean_stage(dir);
    }
    if let Some(parent) = setup_parent {
        clean_setup_downloads(parent);
    }
}

/// Setup folders from earlier updates under `parent`: only `setup-*` folders, never a link.
pub fn clean_setup_downloads(parent: &Path) {
    let Ok(rd) = std::fs::read_dir(parent) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with("setup-") && e.file_type().is_ok_and(|t| t.is_dir()) && !sprawl_install::setup::is_link(&p) {
            let _ = std::fs::remove_dir_all(&p);
        }
    }
}

/// The checked Setup and what keeps it the file that was checked: its own handle (others may
/// read and run it, not write, rename or delete it) and its folder's pin (the folder and those
/// above can't be renamed). Both are held from the check until Setup's process has ended, not
/// only until it has started: Setup opens its own file again by path while it runs, to read
/// what it installs, and a file swapped in just after the administrator prompt would be
/// installed with administrator rights. So Sprawl doesn't close when Setup starts: it hides
/// its window and waits for Setup's process ([`close_when_ended`]), holding both, then exits.
pub struct HeldSetup {
    path: PathBuf,
    _file: std::fs::File,
    _dir: sprawl_core::local::Directory,
}

impl HeldSetup {
    /// The checked Setup's path, to run.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl std::fmt::Debug for HeldSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeldSetup").field("path", &self.path).finish()
    }
}

/// Hold `path`, a file in the pinned folder `dir`, as [`HeldSetup`] says, and give its handle
/// to `check` before anyone is told it is ready.
pub fn hold_setup(dir: sprawl_core::local::Directory, path: &Path, check: &dyn Fn(&mut std::fs::File) -> Result<(), String>) -> Result<HeldSetup, String> {
    use std::io::Seek;
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_SHARE_READ only: others may read and run it, not change it
    let mut held = std::fs::OpenOptions::new().read(true).share_mode(0x1).open(path).map_err(|e| format!("could not hold Setup: {e}"))?;
    if sprawl_install::setup::is_link(path) {
        return Err("Setup's file was replaced; nothing was run".into());
    }
    check(&mut held)?;
    let _ = held.rewind();
    Ok(HeldSetup { path: path.to_path_buf(), _file: held, _dir: dir })
}

/// Download Setup with `fetch` into a new folder of its own under `parent` (see
/// [`setup_parent`]), check its size and SHA-256 against the signed list, then reopen it so no
/// one else can write, rename or delete it, and check it again from that handle: what runs is
/// what was checked.
pub fn fetch_setup(a: &Avail, parent: Option<&Path>, fetch: &mut Fetcher<'_>, progress: &dyn Fn(String)) -> Result<HeldSetup, String> {
    use std::io::Write;
    sprawl_install::setup::per_user_only()?;
    let (f, url) = a.setup.as_ref().ok_or(format!("this release has no Setup Sprawl can check. Get it from github.com/{REPO}/releases."))?;
    if f.name != sprawl_install::setup_name(&a.version) {
        return Err("the release's Setup has the wrong name".into());
    }
    let parent = parent.ok_or("there is no local app data folder")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let parent = sprawl_core::local::directory(parent).map_err(|e| e.to_string())?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = parent.path.join(format!("setup-{}-{nanos}", std::process::id()));
    std::fs::create_dir(&dir).map_err(|e| format!("could not make a folder for Setup ({e})"))?;
    let pinned = sprawl_core::local::directory(&dir).map_err(|e| e.to_string())?;
    progress(format!("Downloading Setup ({:.1} MB)...", f.size as f64 / 1048576.0));
    let bytes = fetch(url, (f.size as usize).saturating_add(1).min(512 << 20))?;
    if bytes.len() as u64 != f.size || sprawl_install::sha256_hex(&bytes) != f.sha256 {
        return Err("Setup didn't download intact; nothing was changed".into());
    }
    let p = dir.join(&f.name);
    {
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&p).map_err(|e| format!("could not save Setup: {e}"))?;
        out.write_all(&bytes).and_then(|_| out.sync_all()).map_err(|e| format!("could not save Setup: {e}"))?;
    }
    hold_setup(pinned, &p, &|held| {
        let sha = sprawl_install::setup::hash_file(held).map_err(|e| format!("could not check Setup: {e}"))?;
        if sha != f.sha256 || held.metadata().map(|m| m.len()).ok() != Some(f.size) {
            return Err("Setup changed after it downloaded; nothing was run".into());
        }
        Ok(())
    })
}

/// SHELLEXECUTEINFOW, as shell32 lays it out.
#[repr(C)]
struct ShellExecuteInfo {
    size: u32,
    mask: u32,
    hwnd: isize,
    verb: *const u16,
    file: *const u16,
    parameters: *const u16,
    directory: *const u16,
    show: i32,
    inst_app: isize,
    id_list: *mut core::ffi::c_void,
    class: *const u16,
    class_key: isize,
    hot_key: u32,
    icon_or_monitor: isize,
    process: isize,
}

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteExW(info: *mut ShellExecuteInfo) -> i32;
}

/// Start `exe` as administrator (the UAC prompt appears) and keep its process: None when the
/// user declined or it failed; Some(None) when it started but Windows gave no process to wait
/// on. The handle can be waited on from this, unelevated, process. `owner`: the window the
/// prompt belongs to.
pub fn run_elevated_process(owner: isize, exe: &Path, args: &str) -> Option<Option<std::os::windows::io::OwnedHandle>> {
    use std::os::windows::io::FromRawHandle;
    let wide = |s: &std::ffi::OsStr| -> Vec<u16> { std::os::windows::ffi::OsStrExt::encode_wide(s).chain(Some(0)).collect() };
    let (verb, file, parameters) = (wide("runas".as_ref()), wide(exe.as_os_str()), wide(args.as_ref()));
    let mut info = ShellExecuteInfo {
        size: std::mem::size_of::<ShellExecuteInfo>() as u32,
        // SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC: the process's handle, and the start done
        // by the time this returns
        mask: 0x40 | 0x100,
        hwnd: owner,
        verb: verb.as_ptr(),
        file: file.as_ptr(),
        parameters: parameters.as_ptr(),
        directory: std::ptr::null(),
        show: 1, // SW_SHOWNORMAL
        inst_app: 0,
        id_list: std::ptr::null_mut(),
        class: std::ptr::null(),
        class_key: 0,
        hot_key: 0,
        icon_or_monitor: 0,
        process: 0,
    };
    // SAFETY: every pointer is to a NUL-terminated UTF-16 string that outlives the call
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return None;
    }
    // SAFETY: with SEE_MASK_NOCLOSEPROCESS a non-zero `process` is a handle this process owns
    Some((info.process != 0).then(|| unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(info.process as _) }))
}

/// Whether `process` ended within `limit`.
fn ended_within(process: &std::os::windows::io::OwnedHandle, limit: Duration) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    let ms = u32::try_from(limit.as_millis()).unwrap_or(u32::MAX - 1).min(u32::MAX - 1);
    // SAFETY: the handle is owned and open for the call
    unsafe { windows::Win32::System::Threading::WaitForSingleObject(HANDLE(process.as_raw_handle()), ms) == WAIT_OBJECT_0 }
}

/// The exit code of a process that has ended, when the handle may be asked for it.
fn exit_code(process: &std::os::windows::io::OwnedHandle) -> Option<u32> {
    use std::os::windows::io::AsRawHandle;
    let mut code = 0u32;
    // SAFETY: the handle is owned and open for the call
    unsafe { windows::Win32::System::Threading::GetExitCodeProcess(windows::Win32::Foundation::HANDLE(process.as_raw_handle()), &mut code) }.ok()?;
    // STILL_ACTIVE: not an exit code
    (code != 259).then_some(code)
}

/// How the Setup that was started ended: whether within the limit, and its exit code where
/// its handle allows reading one (an elevated process's handle may not).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SetupEnd {
    pub ended: bool,
    pub code: Option<u32>,
}

/// What the hidden, waiting Sprawl does when Setup has ended.
#[derive(Debug, PartialEq)]
pub enum AfterSetup {
    /// Setup finished (or nothing says it didn't): the new Sprawl is up, this copy goes.
    Exit,
    /// Setup ended with this exit code, not 0: nothing new was started and Setup said nothing
    /// (it runs with its message boxes off), so this copy comes back and says so.
    ComeBack(u32),
}

pub fn after_setup(end: SetupEnd) -> AfterSetup {
    match end {
        SetupEnd { ended: true, code: Some(code) } if code != 0 => AfterSetup::ComeBack(code),
        _ => AfterSetup::Exit,
    }
}

/// Keep `held` (the checked Setup and its folder's pin) until `process`, the Setup that was
/// started from it, has ended or `limit` has passed; then let go of it and run `then` (the
/// app: exit, or come back when Setup failed). On a thread of its own, so the window's thread
/// is never the one waiting. The thread's answer is how Setup ended.
pub fn close_when_ended(process: std::os::windows::io::OwnedHandle, held: HeldSetup, limit: Duration, then: impl FnOnce(SetupEnd) + Send + 'static) -> std::thread::JoinHandle<SetupEnd> {
    std::thread::spawn(move || {
        let ended = ended_within(&process, limit);
        let end = SetupEnd { ended, code: if ended { exit_code(&process) } else { None } };
        drop(held);
        then(end);
        end
    })
}

#[cfg(test)]
#[path = "update_apply_tests.rs"]
mod tests;
