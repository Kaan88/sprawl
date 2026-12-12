//! Registration of the same limited, per-account alert task as 1.0.16.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sprawl_core::local::{Disposition, Kind, READ_DATA};
use sprawl_install::{recovery, setup};
use sprawl_shell::settings::{self, Settings};

const NO_WINDOW: u32 = 0x0800_0000;
const REGISTER_FAILED: &str = "Windows couldn't schedule the alert task. Sprawl will try again next launch.";
const REMOVE_FAILED: &str = "Windows couldn't remove the alert task. The check exits while both alerts are off.";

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
    accepted: bool,
}

type Update = dyn Fn(Request, bool) -> Option<UpdateResult> + Send + Sync;

struct Scheduler {
    update: Box<Update>,
    last: Mutex<Option<UpdateResult>>,
}

/// Each real window has a scheduler shared by startup, its Settings writer and Settings UI.
/// A test or diagnostic run starts with no scheduler.
#[derive(Clone, Default)]
pub(crate) struct Task(Option<Arc<Scheduler>>);

impl Task {
    fn new(update: impl Fn(Request, bool) -> Option<UpdateResult> + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(Scheduler { update: Box::new(update), last: Mutex::new(None) })))
    }

    pub(crate) fn system() -> Self {
        Self::new(update_system)
    }

    #[cfg(test)]
    pub(crate) fn fixture(run: impl Fn(bool) -> bool + Send + Sync + 'static) -> Self {
        Self::new(move |_, on| Some(UpdateResult { on, accepted: run(on) }))
    }

    pub(crate) fn renew(&self, settings: &Settings) {
        if wanted(settings) {
            self.apply(Request::Startup, true);
        }
    }

    pub(crate) fn saved(&self, settings: &Settings, keys: impl IntoIterator<Item = &'static str>) {
        if keys.into_iter().any(changes_task) {
            self.apply(Request::Save, wanted(settings));
        }
    }

    fn apply(&self, request: Request, on: bool) {
        let Some(scheduler) = &self.0 else { return };
        let mut last = scheduler.last.lock().unwrap();
        if let Some(result) = (scheduler.update)(request, on) {
            *last = Some(result);
        }
    }

    fn result(&self, on: bool) -> Option<UpdateResult> {
        let result = (*self.0.as_ref()?.last.try_lock().ok()?)?;
        (result.on == on).then_some(result)
    }

    pub(crate) fn warning(&self, settings: &Settings) -> Option<&'static str> {
        let result = self.result(wanted(settings))?;
        (!result.accepted).then_some(if result.on { REGISTER_FAILED } else { REMOVE_FAILED })
    }

    pub(crate) fn status(&self, settings: &Settings) -> Option<&'static str> {
        self.0.as_ref()?;
        let on = wanted(settings);
        Some(match (on, self.result(on)) {
            (true, Some(UpdateResult { accepted: true, .. })) => "The Windows alert task is scheduled.",
            (true, Some(_)) => REGISTER_FAILED,
            (true, None) => "Sprawl hasn't confirmed the Windows alert task yet.",
            (false, Some(UpdateResult { accepted: false, .. })) => REMOVE_FAILED,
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
    Command::new(system.join("schtasks.exe")).current_dir(&system).creation_flags(NO_WINDOW)
        .stdout(Stdio::null()).stderr(Stdio::null()).args(schtasks_args(on, &task, &exe))
        .status().is_ok_and(|status| status.success())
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
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).ok_or_else(|| io::Error::other("No local app data folder"))?;
        let _turn = task_lock(&local, Duration::from_secs(3))?;
        let current = Settings::load();
        if let Some(why) = current.unreadable() {
            return Err(io::Error::other(why.to_string()));
        }
        let on = wanted(&current);
        if request == Request::Startup && !on {
            return Ok(None);
        }
        Ok(Some(UpdateResult { on, accepted: schedule(on) }))
    })
}

fn guarded_update(recovery: bool, read_only: bool, on: bool, update: impl FnOnce() -> io::Result<Option<UpdateResult>>) -> Option<UpdateResult> {
    let failed = Some(UpdateResult { on, accepted: false });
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
        let task = Task::new(move |request, on| {
            captured.lock().unwrap().push((request, on));
            Some(UpdateResult { on, accepted: false })
        });
        let mut settings = Settings::default();
        task.renew(&settings);
        assert!(operations.lock().unwrap().is_empty());

        settings.set_bool("alertLow", true);
        task.renew(&settings);
        assert_eq!(task.status(&settings), Some(REGISTER_FAILED));
        task.saved(&settings, ["alertFreeGb", "alertGrowGb", "alertDailyScan"]);

        settings.set_bool("alertLow", false);
        settings.set_bool("alertGrowth", true);
        task.saved(&settings, ["alertLow", "alertGrowth"]);
        settings.set_bool("alertGrowth", false);
        task.saved(&settings, ["alertGrowth"]);
        assert_eq!(task.warning(&settings), Some(REMOVE_FAILED));
        assert_eq!(*operations.lock().unwrap(), [
            (Request::Startup, true), (Request::Save, true), (Request::Save, false),
        ]);
    }

    #[test]
    fn recovery_and_diagnostics_never_invoke_the_scheduler() {
        let touch_windows = || panic!("the scheduler must not run");
        assert!(guarded_update(false, true, true, touch_windows).is_none());
        assert!(guarded_update(true, false, true, touch_windows).is_some_and(|r| !r.accepted));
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
}
