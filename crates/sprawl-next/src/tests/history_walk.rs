use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    On,
    Off,
    Save,
    Fail,
    Wait,
    Finish,
    FinishFailed,
    Units,
    MenuOn,
    MenuOff,
    LegacyToggle,
}

impl Action {
    const ALL: [Self; 11] = [
        Self::On, Self::Off, Self::Save, Self::Fail, Self::Wait, Self::Finish,
        Self::FinishFailed, Self::Units, Self::MenuOn, Self::MenuOff, Self::LegacyToggle,
    ];

    fn available(self, waiting: bool) -> bool {
        match self {
            Self::Finish | Self::FinishFailed => waiting,
            Self::Save | Self::Fail | Self::Wait | Self::Units => !waiting,
            _ => true,
        }
    }
}

// Use action numbers for intent order and count file replacements independently of the
// timestamps, revisions, dirty flags and completion messages used by the production code.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Edit {
    keep: bool,
    step: usize,
    revision: usize,
}

#[derive(Default)]
struct Expected {
    keep: bool,
    control: bool,
    stamp: usize,
    revision: usize,
    edit: Option<Edit>,
}

impl Expected {
    fn edit(&mut self, keep: bool, step: usize) {
        if self.control != keep {
            self.control = keep;
            self.edit = Some(Edit { keep, step, revision: self.revision });
        }
    }

    fn menu(&mut self, keep: bool, step: usize) {
        self.keep = keep;
        self.stamp = step;
        self.revision += 1;
    }

    fn written(&mut self, edit: Option<Edit>, units: bool) {
        let applied = edit.is_some_and(|edit| {
            !edit.keep || (edit.step > self.stamp && (self.keep || edit.revision == self.revision))
        });
        if applied {
            let edit = edit.unwrap();
            self.keep = edit.keep;
            self.stamp = edit.step;
        }
        if applied || units {
            self.revision += 1;
        }
        if edit.is_some() && self.edit == edit {
            self.edit = None;
            self.control = self.keep;
        }
    }
}

fn block_write(file: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).share_mode(0).open(file).unwrap()
}

fn legacy_toggle(file: &Path) {
    let mut legacy = Settings::load_from(file);
    let keep = sprawl_shell::search_logic::search_keeps_history(&legacy);
    legacy.set_bool("searchHistory", !keep);
    legacy.save_to(file).unwrap();
}

fn check_step(
    windows: &mut Windows,
    sp: &settings_page::SettingsPage,
    expected: &Expected,
    sequence: &[Action],
) {
    // Draft-only edits and failed writes leave the saved choice in force. Once Off is
    // saved, probe both windows after every action, including while another write waits.
    if !expected.keep {
        let history = windows.file.with_file_name("searches.txt");
        for (window, tag) in [(&mut windows.a, "a"), (&mut windows.b, "b")] {
            let query = format!("walk probe {tag} {}", sequence.len());
            type_in(window, &query);
            let lay = window.page.lay(WINDOW.w, WINDOW.h);
            window.search_key(KeyName::Enter, Mods::default(), false, &lay);
            assert!(!search_query::history_load_at(&history).recent.contains(&query), "window {tag} recorded a query after {sequence:?}");
        }
    }
    assert_eq!(Settings::load_from(&windows.file).bool("searchHistory"), Some(expected.keep), "disk after {sequence:?}");
    assert_eq!(sp.draft.on("searchHistory"), expected.control, "draft after {sequence:?}");
}

struct Windows {
    a: Next,
    b: Next,
    _dir: sprawl_core::local::OwnedDir,
    file: PathBuf,
    a_inbox: std::sync::mpsc::Receiver<Msg>,
    b_inbox: std::sync::mpsc::Receiver<Msg>,
}

impl Windows {
    fn new() -> Self {
        let (a, dir, file, a_inbox) = writing_window("history-walk", None);
        let (b, b_inbox) = another_history_window(&file);
        Self { a, b, _dir: dir, file, a_inbox, b_inbox }
    }
}

fn run_sequence(windows: &mut Windows, sequence: &[Action]) -> bool {
    replay_sequence(windows, sequence, Check::EveryStep)
}

#[derive(Clone, Copy)]
enum Check {
    EveryStep,
    LastStep,
}

fn replay_sequence(windows: &mut Windows, sequence: &[Action], check: Check) -> bool {
    // Every replay starts from the same saved choice. Reuse the fixture and writer threads.
    sprawl_advisor::write_local(&windows.file, b"keepMe=1\r\nsearchHistory=0\r\n", true).unwrap();
    windows.a.page.settings = Settings::load_from(&windows.file);
    windows.b.page.settings = windows.a.page.settings.clone();
    let mut sp = settings_over(&mut windows.a, &windows.file);
    let mut expected = Expected::default();
    let mut waiting = None;

    for (index, action) in sequence.iter().enumerate() {
        let prefix = &sequence[..=index];
        let step = index + 1;
        match action {
            Action::On | Action::Off => {
                let keep = *action == Action::On;
                sp.draft.set("searchHistory", if keep { "1" } else { "0" });
                expected.edit(keep, step);
            }
            Action::Save | Action::Units | Action::Fail | Action::Wait => {
                let units = *action == Action::Units;
                if units {
                    sp.draft.set("decimal", if sp.draft.on("decimal") { "0" } else { "1" });
                }
                let ini = windows.file.clone();
                let (resume, gate) = std::sync::mpsc::channel();
                let gated = *action == Action::Wait;
                let gate = Arc::new(std::sync::Mutex::new(gated.then_some(gate)));
                let most = if gated { Duration::ZERO } else { SETTINGS_FLUSH };
                sp.draft.writer = windows.a.draft_writer_with(move |settings| {
                    if let Some(gate) = gate.lock().unwrap().take() {
                        let _ = gate.recv();
                    }
                    settings.save_unstamped_to(&ini)
                }, most);
                let busy = (*action == Action::Fail).then(|| block_write(&windows.file));
                let edit = expected.edit;
                let outcome = sp.save();
                drop(busy);
                if edit.is_none() && !units {
                    assert_eq!(outcome, settings_page::Outcome::Redraw, "{prefix:?}");
                    assert!(sp.note().is_some_and(|(why, bad)| !bad && why.starts_with("Nothing to save")), "{prefix:?}: {:?}", sp.note());
                } else if *action == Action::Fail {
                    assert!(sp.note().is_some_and(|(why, bad)| bad && why.starts_with("Couldn't save the settings")), "{prefix:?}: {:?}", sp.note());
                } else if gated {
                    assert!(sp.note().is_some_and(|(why, bad)| bad && why.starts_with(SAVE_WAIT_TIMEOUT)), "{prefix:?}: {:?}", sp.note());
                    waiting = Some((resume, edit));
                } else {
                    let settings_page::Outcome::Saved(keys) = outcome else { panic!("{prefix:?}: {outcome:?}") };
                    if keys.contains(&"searchHistory") {
                        deliver_settings_message(&mut windows.a, &windows.a_inbox);
                    }
                    expected.written(edit, units);
                }
            }
            Action::Finish | Action::FinishFailed => {
                if let Some((resume, edit)) = waiting.take() {
                    let failed = *action == Action::FinishFailed;
                    let busy = failed.then(|| block_write(&windows.file));
                    resume.send(()).unwrap();
                    windows.a.settings_open = Some(sp);
                    if !failed {
                        deliver_settings_message(&mut windows.a, &windows.a_inbox);
                        expected.written(edit, false);
                    }
                    let message = windows.a_inbox.recv_timeout(Duration::from_secs(5)).expect("late Save");
                    assert_eq!(matches!(message, Msg::SettingsSaveFailed(..)), failed, "{prefix:?}");
                    assert!(windows.a.search_message(&WINDOW, message, |_, _| {}).is_none());
                    sp = windows.a.settings_open.take().unwrap();
                    drop(busy);
                }
            }
            Action::MenuOn | Action::MenuOff => {
                let keep = *action == Action::MenuOn;
                windows.b.saved_pick(search_ui::Saved::Keep(keep));
                deliver_settings_message(&mut windows.b, &windows.b_inbox);
                expected.menu(keep, step);
            }
            Action::LegacyToggle => {
                legacy_toggle(&windows.file);
                expected.keep = !expected.keep;
                expected.revision += 1;
            }
        }
        if matches!(check, Check::EveryStep) || step == sequence.len() {
            check_step(windows, &sp, &expected, prefix);
        }
    }
    let still_waiting = waiting.is_some();
    // Tear down only after queued work has completed and dropped its file handles.
    if let Some((resume, _)) = waiting {
        resume.send(()).unwrap();
    }
    let _ = windows.a.writer.as_ref().unwrap().flush(SETTINGS_FLUSH);
    while windows.a_inbox.try_recv().is_ok() {}
    assert_eq!(windows.b.writer.as_ref().unwrap().flush(SETTINGS_FLUSH), Ok(()));
    still_waiting
}

fn walk(windows: &mut Windows, prefix: &mut Vec<Action>, depth: usize, waiting: bool) -> usize {
    if prefix.len() == depth {
        return 0;
    }
    let mut checked = 0;
    for action in Action::ALL.into_iter().filter(|action| action.available(waiting)) {
        prefix.push(action);
        let waiting = run_sequence(windows, prefix);
        checked += 1 + walk(windows, prefix, depth, waiting);
        prefix.pop();
    }
    checked
}

#[test]
fn history_sequence_walk() {
    use Action::*;
    let start = Instant::now();
    let regressions: &[&[Action]] = &[
        &[On, Fail, MenuOn, Off, Units],
        &[On, Fail, Off, Units, On, Save],
        &[On, MenuOff, Save],
        &[On, Off, MenuOn, Save],
        &[On, Wait, FinishFailed, MenuOn, Off, Units],
        &[On, Wait, MenuOff, Off, On, Finish, Save],
        &[On, Wait, LegacyToggle, LegacyToggle, Finish],
        &[On, Fail, MenuOn, MenuOff, Units],
        &[On, Wait, FinishFailed, MenuOn, MenuOff, Units],
    ];
    let mut windows = Windows::new();
    for sequence in regressions {
        run_sequence(&mut windows, sequence);
    }
    let depth = 3;
    let count = walk(&mut windows, &mut Vec::new(), depth, false);
    eprintln!("checked {count} sequences through length {depth} and {} longer probes in {:.2?}", regressions.len(), start.elapsed());
}

fn walk_deep(
    windows: &mut Windows,
    sequence: &mut Vec<Action>,
    start: Instant,
    stop: &std::sync::atomic::AtomicBool,
) -> usize {
    use std::sync::atomic::Ordering::Relaxed;

    if stop.load(Relaxed) {
        return 0;
    }
    // Each proper prefix has already had its own check. Replay its actions for the new
    // prefix, then probe Search Enter and check the saved and draft values at the last step.
    let waiting = replay_sequence(windows, sequence, Check::LastStep);
    let mut checked = 1;
    if sequence.len() < 5 {
        for action in Action::ALL.into_iter().filter(|action| action.available(waiting)) {
            sequence.push(action);
            checked += walk_deep(windows, sequence, start, stop);
            sequence.pop();
        }
    }
    if sequence.len() == 2 && !stop.load(Relaxed) {
        eprintln!("checked {checked} sequences under {sequence:?} at {:.2?}", start.elapsed());
    }
    checked
}

#[test]
#[ignore = "exhaustive five-action walk over real settings files"]
fn history_sequence_walk_through_five_actions() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

    let start = Instant::now();
    let roots: Vec<_> = Action::ALL.into_iter().filter(|action| action.available(false)).collect();
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(6);
    let next_root = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let count = std::thread::scope(|threads| {
        let handles: Vec<_> = (0..workers).map(|_| threads.spawn(|| {
            let result = std::panic::catch_unwind(|| {
                let mut windows = Windows::new();
                let mut checked = 0;
                while let Some(&root) = roots.get(next_root.fetch_add(1, Relaxed)) {
                    checked += walk_deep(&mut windows, &mut vec![root], start, &stop);
                }
                checked
            });
            if result.is_err() {
                stop.store(true, Relaxed);
            }
            result
        })).collect();
        handles.into_iter().map(|worker| worker.join().unwrap().unwrap_or_else(|error| std::panic::resume_unwind(error))).sum::<usize>()
    });
    eprintln!("checked {count} sequences through length 5 in {:.2?}", start.elapsed());
}
