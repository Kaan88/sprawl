//! Registration of the same limited, per-account alert task as 1.0.16.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sprawl_core::local::{Disposition, Kind, READ_DATA};
use sprawl_install::{recovery, setup};
use sprawl_shell::settings::{self, Settings};

const NO_WINDOW: u32 = 0x0800_0000;
const COMMAND_WAIT: Duration = Duration::from_secs(4);
const KILL_WAIT: Duration = Duration::from_millis(100);
// Give one writer time for the initial command and one reconciliation.
const LOCK_WAIT: Duration = Duration::from_secs(9);
const REGISTER_FAILED: &str = "Windows couldn't schedule the alert task. Sprawl will try again next launch.";
const REMOVE_FAILED: &str = "Windows couldn't remove the alert task. The check exits while both alerts are off.";
const OTHER_ACCOUNT: &str = "Sprawl is running as another Windows account. Reopen it normally to change the alert task.";
const UNKNOWN_ACCOUNT: &str = "Sprawl couldn't verify the signed-in Windows account. Reopen it normally to change the alert task.";

pub(crate) fn changes_task(key: &str) -> bool {
    matches!(key, "alertLow" | "alertGrowth")
}

fn wanted(settings: &Settings) -> bool {
    ["alertLow", "alertGrowth"].iter().any(|key| settings.bool(key) == Some(true))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    Startup,
    Save,
}

#[derive(Clone, Copy)]
struct UpdateResult {
    on: bool,
    warning: Option<&'static str>,
}

impl UpdateResult {
    fn finished(on: bool, accepted: bool) -> Self {
        Self { on, warning: (!accepted).then_some(if on { REGISTER_FAILED } else { REMOVE_FAILED }) }
    }
}

type Update = dyn Fn(Request, bool) -> Option<UpdateResult> + Send + Sync;

struct Scheduler {
    update: Box<Update>,
    read: Box<dyn Fn() -> io::Result<bool> + Send + Sync>,
    turn: Mutex<()>,
    last: Mutex<Option<UpdateResult>>,
}

/// Each real window has a scheduler shared by startup, its Settings writer and Settings UI.
/// A test or diagnostic run starts with no scheduler.
#[derive(Clone, Default)]
pub(crate) struct Task(Option<Arc<Scheduler>>);

impl Task {
    fn new(read: impl Fn() -> io::Result<bool> + Send + Sync + 'static, update: impl Fn(Request, bool) -> Option<UpdateResult> + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(Scheduler { update: Box::new(update), read: Box::new(read), turn: Mutex::new(()), last: Mutex::new(None) })))
    }

    pub(crate) fn system() -> Self {
        Self::new(read_wanted, update_system)
    }

    #[cfg(test)]
    pub(crate) fn fixture(run: impl Fn(bool) -> bool + Send + Sync + 'static) -> Self {
        Self::new(|| Ok(false), move |_, on| Some(UpdateResult::finished(on, run(on))))
    }

    pub(crate) fn renew(&self, settings: &Settings) {
        if wanted(settings) {
            self.apply(Request::Startup, true);
        }
    }

    pub(crate) fn saved(&self, settings: &Settings, keys: impl IntoIterator<Item = &'static str>) -> Option<&'static str> {
        if keys.into_iter().any(changes_task) {
            return self.apply(Request::Save, wanted(settings)).and_then(|result| result.warning);
        }
        None
    }

    fn apply(&self, request: Request, on: bool) -> Option<UpdateResult> {
        let scheduler = self.0.as_ref()?;
        let _turn = scheduler.turn.lock().unwrap();
        let result = (scheduler.update)(request, on)?;
        *scheduler.last.lock().unwrap() = Some(result);
        Some(result)
    }

    pub(crate) fn status(&self) -> Option<&'static str> {
        let scheduler = self.0.as_ref()?;
        let Ok(on) = (scheduler.read)() else { return Some("Sprawl couldn't read the saved alert settings.") };
        self.status_for_switches(on)
    }

    pub(crate) fn status_from_settings(&self, settings: &Settings) -> Option<&'static str> {
        self.status_for_switches(wanted(settings))
    }

    fn status_for_switches(&self, on: bool) -> Option<&'static str> {
        let scheduler = self.0.as_ref()?;
        let result = scheduler.last.lock().unwrap().filter(|result| result.on == on);
        Some(match (on, result) {
            (_, Some(UpdateResult { warning: Some(warning), .. })) => warning,
            (true, Some(_)) => "This window last scheduled the Windows alert task.",
            (true, None) => "Sprawl hasn't confirmed the Windows alert task yet.",
            (false, _) => "Both saved alerts are off.",
        })
    }
}

fn schtasks_args(on: bool, task: &str, exe: &Path) -> Vec<OsString> {
    if on {
        let mut action = OsString::from("\"");
        action.push(exe);
        action.push("\" --check");
        let mut args: Vec<_> = ["/Create", "/TN", task, "/TR"].into_iter().map(OsString::from).collect();
        args.push(action);
        args.extend(["/SC", "HOURLY", "/MO", "4", "/RL", "LIMITED", "/F"].into_iter().map(OsString::from));
        args
    } else {
        ["/Delete", "/TN", task, "/F"].into_iter().map(OsString::from).collect()
    }
}

fn schedule(on: bool) -> bool {
    let (Ok(exe), Ok(task), Ok(system)) = (std::env::current_exe(), setup::alert_task_name(), setup::system_dir()) else {
        return false;
    };
    // Use the trusted copy of schtasks.exe. Rust preserves the quotes inside /TR.
    let child = Command::new(system.join("schtasks.exe")).current_dir(&system).creation_flags(NO_WINDOW)
        .stdout(Stdio::null()).stderr(Stdio::null()).args(schtasks_args(on, &task, &exe))
        .spawn();
    child.is_ok_and(|mut child| bounded_exit(&mut child, wait_child, |child| {
        let _ = child.kill();
    }))
}

fn wait_child(child: &mut Child, wait: Duration) -> Option<bool> {
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::WaitForSingleObject;

    let ready = unsafe { WaitForSingleObject(child.as_raw_handle(), wait.as_millis() as u32) == WAIT_OBJECT_0 };
    ready.then(|| child.try_wait().ok().flatten().is_some_and(|status| status.success()))
}

fn bounded_exit<C>(child: &mut C, wait: impl Fn(&mut C, Duration) -> Option<bool>, terminate: impl FnOnce(&mut C)) -> bool {
    if let Some(success) = wait(child, COMMAND_WAIT) {
        return success;
    }
    terminate(child);
    let _ = wait(child, KILL_WAIT);
    false
}

/// Serialize across windows before re-reading the saved switches, so an older startup or
/// Save cannot replace the task after a later Save has removed it (or vice versa).
fn task_lock(local: &Path, wait: Duration) -> io::Result<File> {
    let dir = sprawl_advisor::held_dir(&local.join("Sprawl"))?;
    let start = Instant::now();
    loop {
        match dir.open_in(".alert-task.lock", READ_DATA, 0, Disposition::OpenOrCreate, Kind::File, true) {
            Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) && start.elapsed() < wait => {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => return result,
        }
    }
}

fn update_system(request: Request, on: bool) -> Option<UpdateResult> {
    guarded_update(recovery::running_copy(), settings::read_only(), on, || {
        for_account(sprawl_core::identity::shell_is_this_account(), sprawl_core::elevation().unwrap_or(true), on, || {
            let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).ok_or_else(|| io::Error::other("No local app data folder"))?;
            let _turn = task_lock(&local, LOCK_WAIT)?;
            reconcile(request, read_wanted, schedule)
        })
    })
}

fn read_wanted() -> io::Result<bool> {
    let current = Settings::load();
    match current.unreadable() {
        Some(why) => Err(io::Error::other(why.to_string())),
        None => Ok(wanted(&current)),
    }
}

fn for_account(shell_matches: Option<bool>, elevated: bool, on: bool, update: impl FnOnce() -> io::Result<Option<UpdateResult>>) -> io::Result<Option<UpdateResult>> {
    let warning = match shell_matches {
        Some(false) => Some(OTHER_ACCOUNT),
        None if elevated => Some(UNKNOWN_ACCOUNT),
        _ => None,
    };
    if let Some(warning) = warning {
        return Ok(Some(UpdateResult { on, warning: Some(warning) }));
    }
    update()
}

/// Hold the cross-window lock for both attempts. If the switches changed during the first
/// command, repair the task for the current intent. A subsequent writer can take the next turn.
fn reconcile(request: Request, read: impl Fn() -> io::Result<bool>, run: impl Fn(bool) -> bool) -> io::Result<Option<UpdateResult>> {
    let on = read()?;
    if request == Request::Startup && !on {
        return Ok(None);
    }
    let accepted = run(on);
    let latest = read()?;
    if latest == on {
        return Ok(Some(UpdateResult::finished(on, accepted)));
    }
    let accepted = run(latest);
    let current = read()?;
    Ok(Some(UpdateResult::finished(current, current == latest && accepted)))
}

fn guarded_update(recovery: bool, read_only: bool, on: bool, update: impl FnOnce() -> io::Result<Option<UpdateResult>>) -> Option<UpdateResult> {
    let failed = Some(UpdateResult::finished(on, false));
    if recovery {
        return failed;
    }
    if read_only {
        return None;
    }
    update().unwrap_or(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[test]
    fn scheduled_command_replaces_the_legacy_sid_task_and_launches_the_current_exe() {
        let task = setup::alert_task_name().unwrap();
        assert_eq!(task, format!("Sprawl low-space check {}", sprawl_core::identity::account_sid().unwrap()));
        let exe = Path::new(r"C:\Program Files\Sprawl\sprawl.exe");
        assert_eq!(schtasks_args(true, &task, exe), [
            "/Create", "/TN", &task, "/TR", r#""C:\Program Files\Sprawl\sprawl.exe" --check"#,
            "/SC", "HOURLY", "/MO", "4", "/RL", "LIMITED", "/F",
        ]);
        assert_eq!(schtasks_args(false, &task, exe), ["/Delete", "/TN", &task, "/F"]);
    }

    #[test]
    fn startup_renews_enabled_alerts_and_save_updates_only_when_a_switch_was_saved() {
        let operations = Arc::new(Mutex::new(Vec::new()));
        let captured = operations.clone();
        let task = Task::new(|| Ok(true), move |request, on| {
            captured.lock().unwrap().push((request, on));
            Some(UpdateResult::finished(on, false))
        });
        let mut settings = Settings::default();
        task.renew(&settings);
        assert!(operations.lock().unwrap().is_empty());

        settings.set_bool("alertLow", true);
        task.renew(&settings);
        assert_eq!(task.status(), Some(REGISTER_FAILED));
        task.saved(&settings, ["alertFreeGb", "alertGrowGb", "alertDailyScan"]);

        settings.set_bool("alertLow", false);
        settings.set_bool("alertGrowth", true);
        task.saved(&settings, ["alertLow", "alertGrowth"]);
        settings.set_bool("alertGrowth", false);
        assert_eq!(task.saved(&settings, ["alertGrowth"]), Some(REMOVE_FAILED));
        assert_eq!(*operations.lock().unwrap(), [
            (Request::Startup, true), (Request::Save, true), (Request::Save, false),
        ]);
    }

    #[test]
    fn recovery_and_diagnostics_never_invoke_the_scheduler() {
        let touch_windows = || panic!("the scheduler must not run");
        assert!(guarded_update(false, true, true, touch_windows).is_none());
        assert!(guarded_update(true, false, true, touch_windows).is_some_and(|r| r.warning == Some(REGISTER_FAILED)));
    }

    #[test]
    fn task_updates_take_exclusive_turns() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-task-lock").unwrap();
        let first = task_lock(dir.path(), Duration::ZERO).unwrap();
        let blocked = task_lock(dir.path(), Duration::ZERO).unwrap_err();
        assert_eq!(blocked.raw_os_error(), Some(32));
        drop(first);
        assert!(task_lock(dir.path(), Duration::ZERO).is_ok());
    }

    #[test]
    fn scheduler_command_times_out_and_termination_has_a_bounded_wait() {
        let mut calls = Vec::new();
        let exited = bounded_exit(&mut calls, |steps, wait| {
            steps.push(wait);
            None
        }, |steps| steps.push(Duration::ZERO));
        assert!(!exited);
        assert_eq!(calls, [Duration::from_secs(4), Duration::ZERO, Duration::from_millis(100)]);
        assert!(bounded_exit(&mut (), |_, _| Some(true), |_| panic!("exited already")));
    }

    #[test]
    fn a_task_command_reconciles_an_intent_saved_while_it_was_running() {
        let latest = Cell::new(true);
        let commands = RefCell::new(Vec::new());
        let result = reconcile(Request::Startup, || Ok(latest.get()), |on| {
            commands.borrow_mut().push(on);
            latest.set(false);
            !on // the initial command times out
        }).unwrap().unwrap();
        assert_eq!(commands.into_inner(), [true, false]);
        assert!(!result.on && result.warning.is_none());
    }

    #[test]
    fn task_status_refreshes_from_the_saved_switches_in_another_window() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

        let disk = Arc::new(AtomicBool::new(true));
        let reader = disk.clone();
        let task = Task::new(move || Ok(reader.load(Relaxed)), |_, on| Some(UpdateResult::finished(on, true)));
        let mut window = Settings::default();
        window.set_bool("alertLow", true);
        task.renew(&window);
        assert_eq!(task.status(), Some("This window last scheduled the Windows alert task."));
        disk.store(false, Relaxed);
        assert!(wanted(&window), "the open window still holds its older snapshot");
        assert_eq!(task.status(), Some("Both saved alerts are off."));
    }

    #[test]
    fn building_history_choices_uses_the_saved_snapshot_without_reading_the_profile() {
        use crate::settings_data::{Draft, Env, Store};
        let task = Task::new(|| panic!("History navigation must not read the profile"), |_, on| Some(UpdateResult::finished(on, true)));
        let mut settings = Settings::default();
        settings.set_bool("alertLow", true);
        let draft = Draft::for_setup(settings.clone(), Env { alert_task: task.clone(), ..Env::default() }, Store::Never);
        crate::settings_rows::build_setup(&draft, 4, 0);
        let draft = Draft::new(settings, Env { alert_task: task, ..Env::default() }, Store::Never);
        crate::settings_rows::build(&draft, sprawl_shell::prefs::Sec::History, None, 0);
    }

    #[test]
    fn save_returns_the_warning_for_the_actual_intent_instead_of_the_stale_draft() {
        let task = Task::new(|| Ok(true), |_, _| Some(UpdateResult::finished(true, false)));
        assert_eq!(task.saved(&Settings::default(), ["alertLow"]), Some(REGISTER_FAILED));
    }

    #[test]
    fn an_elevated_copy_under_another_account_only_reports_the_mismatch() {
        let touch_task = || panic!("the other account's task must not be changed");
        for on in [true, false] {
            let blocked = for_account(Some(false), true, on, touch_task).unwrap().unwrap();
            assert_eq!(blocked.warning, Some(OTHER_ACCOUNT));
        }
        assert_eq!(for_account(None, true, true, touch_task).unwrap().unwrap().warning, Some(UNKNOWN_ACCOUNT));
        assert!(for_account(Some(true), true, true, || Ok(None)).unwrap().is_none());
    }
}
