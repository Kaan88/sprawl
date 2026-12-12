//! The check run by the user's alert task.

use std::collections::BTreeMap;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use sprawl_advisor::{facts::Facts, history};
use sprawl_core::local::{Disposition, Kind, READ_DATA};
use sprawl_shell::{drives, format::plural, prefs, settings::Settings};

const DAY: u64 = 24 * 3600;
const QUIET_SECS: u64 = 7 * DAY;
// A check runs every four hours, so allow the daily scan with a little time to spare.
const DAILY_SECS: u64 = 20 * 3600;
const GB: u64 = 1 << 30;
const STATE_FILE: &str = "alerts.ini";
const MAX_LINES: usize = 4;
type State = BTreeMap<String, u64>;

#[derive(Default)]
struct CheckState {
    saved: State,
    on_post: State,
}

impl CheckState {
    fn settle(&mut self, posted: bool) {
        if posted {
            self.saved.append(&mut self.on_post);
        } else {
            self.on_post.clear();
        }
    }
}

#[derive(Default)]
struct Notice {
    title: String,
    lines: Vec<String>,
    open: PathBuf,
}

fn secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn parse_state(text: &str) -> State {
    text.lines().filter_map(|line| line.rsplit_once('='))
        .filter_map(|(key, value)| Some((key.trim().to_owned(), value.trim().parse().ok()?)))
        .collect()
}

fn state_text(state: &State) -> String {
    state.iter().map(|(key, value)| format!("{key}={value}\r\n")).collect()
}

fn threshold(settings: &Settings, key: &str, choices: &[u64]) -> u64 {
    let index = settings.num(key).unwrap_or(1.0) as usize;
    choices[index.min(choices.len() - 1)] * GB
}

fn gb(bytes: u64) -> String {
    let size = bytes as f64 / GB as f64;
    if size >= 100.0 { format!("{size:.0} GiB") } else { format!("{size:.1} GiB") }
}

fn enabled(settings: &Settings, test_as: Option<&str>) -> (bool, bool) {
    let low = test_as.is_some_and(|mode| mode != "grow") || settings.bool("alertLow") == Some(true);
    let growth = test_as.is_some() || settings.bool("alertGrowth") == Some(true);
    (low, growth)
}

fn low_space(roots: Vec<String>, space: impl Fn(&Path) -> Option<(u64, u64)>, limit: u64, state: &mut CheckState, now: u64) -> Notice {
    let mut warnings = Vec::new();
    for root in roots {
        let Some((total, free)) = space(Path::new(&root)) else { continue };
        if free >= limit {
            state.saved.remove(&root);
            continue;
        }
        if state.saved.get(&root).is_some_and(|&last| now.saturating_sub(last) < QUIET_SECS) {
            continue;
        }
        state.on_post.insert(root.clone(), now);
        warnings.push((root, free, total));
    }
    warnings.sort_by_key(|(_, free, _)| *free);
    let Some((fullest, ..)) = warnings.first() else { return Notice::default() };
    let title = if warnings.len() == 1 {
        format!("Drive {} is nearly full", fullest.trim_end_matches('\\'))
    } else {
        "Drives are nearly full".into()
    };
    let lines = warnings.iter().take(MAX_LINES).map(|(root, free, total)| {
        format!("{} has {} free of {}.", root.trim_end_matches('\\'), gb(*free), gb(*total))
    }).collect();
    Notice { title, lines, open: fullest.into() }
}

/// Settle cooldowns as soon as the host registers the notice, before it waits for a click.
/// A refused notice still saves observations such as a recovered drive or a daily scan attempt.
fn present(notice: Notice, notify: impl FnOnce(&str, &str, &mut dyn FnMut()) -> bool, settle: impl FnOnce(bool), open: impl FnOnce(&Path)) {
    if notice.lines.is_empty() {
        settle(false);
        return;
    }
    let lines = &notice.lines[..notice.lines.len().min(MAX_LINES)];
    let body = format!("{}\nClick to see what takes the space.", lines.join("\n"));
    let mut settle = Some(settle);
    let clicked = notify(&notice.title, &body, &mut || {
        if let Some(settle) = settle.take() {
            settle(true);
        }
    });
    if let Some(settle) = settle {
        settle(false);
    }
    if clicked {
        open(&notice.open);
    }
}

/// A second check can leave while this one holds the profile's state, even during a light scan.
fn check_lock(local: &Path) -> io::Result<File> {
    let dir = sprawl_advisor::held_dir(&local.join("Sprawl"))?;
    dir.open_in(".alert-check.lock", READ_DATA, 0, Disposition::OpenOrCreate, Kind::File, true)
}

pub(crate) fn check() {
    let settings = Settings::load();
    // The release's diagnostic override ignores thresholds and cooldowns without saving them.
    let test_as = std::env::var("SPRAWL_ALERT_TEST").ok();
    let (low_on, growth_on) = enabled(&settings, test_as.as_deref());
    if !(low_on || growth_on) {
        return;
    }
    let test = test_as.is_some();
    let profile_state = if test {
        None
    } else {
        let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else { return };
        let Ok(turn) = check_lock(&local) else { return };
        Some((local, turn))
    };
    let saved = profile_state.as_ref().and_then(|(path, _)| {
        let bytes = sprawl_core::local::read_checked(path, &["Sprawl"], STATE_FILE, 4 << 20).ok()??;
        String::from_utf8(bytes).ok().map(|text| parse_state(&text))
    }).unwrap_or_default();
    let mut state = CheckState { saved, on_post: State::new() };
    let now = secs(SystemTime::now());
    let mut notice = Notice::default();
    if low_on {
        let limit = if test { u64::MAX } else { threshold(&settings, "alertFreeGb", &prefs::ALERT_GB) };
        notice = low_space(drives::fixed_drives(), drives::disk_space, limit, &mut state, now);
    }
    if let Some(base) = growth_on.then(history::base_dir).flatten() {
        daily_scan(&settings, &mut state.saved, now, test, || {
            if let Some(profile) = std::env::var_os("USERPROFILE") {
                save_light_scan(&base, Path::new(&profile), BackgroundPriority::begin, scan_profile, history::Retention::read, SystemTime::now);
            }
        });
        let limit = if test { 0 } else { threshold(&settings, "alertGrowGb", &prefs::GROW_GB) };
        add_growth(&mut notice, recent_growth(&base, &mut state, now, limit, test));
    }
    if test && std::env::var_os("SPRAWL_ALERT_DRY").is_some() {
        let target = notice.open.clone();
        present(notice, |title, body, _| {
            println!("{title}\n{body}\nopens: {}", target.display());
            false
        }, |_| {}, |_| {});
        return;
    }
    present(notice, crate::alert_notice::show, move |posted| {
        if let Some((local, _turn)) = profile_state {
            state.settle(posted);
            let _ = sprawl_advisor::write_local(&local.join("Sprawl").join(STATE_FILE), state_text(&state.saved).as_bytes(), true);
        }
    }, |target| {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).arg(target).spawn();
        }
    });
}

/// A due scan counts as an attempt even if the profile is unavailable or the scan fails.
fn daily_scan(settings: &Settings, state: &mut State, now: u64, test: bool, scan: impl FnOnce()) {
    if test || settings.bool("alertDailyScan") != Some(true) || settings.bool("snapshots") != Some(true) {
        return;
    }
    if now.saturating_sub(state.get("scan").copied().unwrap_or(0)) >= DAILY_SECS {
        state.insert("scan".into(), now);
        scan();
    }
}

struct BackgroundPriority(bool);

impl BackgroundPriority {
    fn begin() -> Self {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, PROCESS_MODE_BACKGROUND_BEGIN};
        Self(unsafe { SetPriorityClass(GetCurrentProcess(), PROCESS_MODE_BACKGROUND_BEGIN) } != 0)
    }
}

impl Drop for BackgroundPriority {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, PROCESS_MODE_BACKGROUND_END};
        if self.0 {
            unsafe { SetPriorityClass(GetCurrentProcess(), PROCESS_MODE_BACKGROUND_END) };
        }
    }
}

fn scan_profile(profile: &Path) -> io::Result<sprawl_core::Tree> {
    sprawl_core::walk::inventory_with(profile, &sprawl_advisor::exclusions::progress(), 2)
}

fn save_light_scan<G>(base: &Path, profile: &Path, background: impl FnOnce() -> G, scan: impl FnOnce(&Path) -> io::Result<sprawl_core::Tree>, read_policy: impl Fn() -> io::Result<history::Retention>, taken: impl FnOnce() -> SystemTime) {
    let _priority = background();
    let Ok(tree) = scan(profile) else { return };
    let Ok(policy) = read_policy() else { return };
    if policy.enabled {
        let still_on = || history::Retention::still_on(&read_policy);
        let _ = history::prepare(&tree, taken(), false).save_retained_while(base, policy, &still_on);
    }
}

struct Growth {
    root: PathBuf,
    folder: PathBuf,
    bytes: u64,
    days: u64,
}

fn recent_growth(base: &Path, state: &mut CheckState, now: u64, limit: u64, test: bool) -> Vec<Growth> {
    growth_from(base, &history::list(base), state, now, limit, test)
}

fn growth_from(base: &Path, entries: &[history::Entry], state: &mut CheckState, now: u64, limit: u64, test: bool) -> Vec<Growth> {
    let facts = Facts::default();
    let mut result = Vec::new();
    for (root, when, _) in history::last_scans(base) {
        let time = secs(when);
        let seen = format!("seen|{}", root.display());
        if !test && (state.saved.get(&seen) == Some(&time) || now.saturating_sub(time) > 2 * DAY) {
            continue;
        }
        let latest = entries.iter().filter(|e| e.root == root && secs(e.taken) == time).max_by_key(|e| e.full);
        let Some(entry) = latest else { continue };
        let Ok(tree) = history::load(entry) else { continue };
        let Some(growth) = sprawl_advisor::growth::growth(&tree, base, &facts, None, entry.taken) else { continue };
        let Some(since) = growth.since else { continue };
        let days = entry.taken.duration_since(since).map_or(1, |d| d.as_secs().div_ceil(DAY).max(1));
        let mut needs_post = false;
        for folder in growth.grew.iter().filter(|g| g.delta > 0 && g.delta as u64 >= limit) {
            let path = tree.path_of(folder.node);
            let key = format!("grew|{}", path.display());
            if !test && state.saved.get(&key).is_some_and(|&last| now.saturating_sub(last) < QUIET_SECS) {
                continue;
            }
            needs_post = true;
            if state.on_post.insert(key, now).is_some() && !test {
                continue;
            }
            result.push(Growth { root: root.clone(), folder: path, bytes: folder.delta as u64, days });
        }
        // A missing or unreadable snapshot or baseline leaves the root eligible for a retry.
        if needs_post {
            state.on_post.insert(seen, time);
        } else {
            state.saved.insert(seen, time);
        }
    }
    result.sort_by_key(|g| std::cmp::Reverse(g.bytes));
    result
}

fn add_growth(notice: &mut Notice, growth: Vec<Growth>) {
    let Some(largest) = growth.first() else { return };
    if notice.lines.is_empty() {
        notice.title = if growth.len() == 1 { "A folder grew fast".into() } else { "Folders grew fast".into() };
        notice.open = largest.root.clone();
    }
    notice.lines.extend(growth.iter().map(|g| {
        format!("{} grew {} in {}.", g.folder.display(), gb(g.bytes), plural(g.days, "day"))
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::tests::tree_of;
    use sprawl_core::local::OwnedDir;
    use std::time::Duration;

    #[test]
    fn cooldown_survives_upgrade_and_clears_on_recovery() {
        let mut state = CheckState { saved: parse_state("C:\\=1000\r\nseen|C:\\A=B=500\r\nbad=other\r\n"), ..CheckState::default() };
        let roots = || vec![r"C:\".into()];
        let below = |_: &Path| Some((100 * GB, 3 * GB));
        assert!(low_space(roots(), below, 10 * GB, &mut state, 1000 + QUIET_SECS - 1).lines.is_empty());
        assert_eq!(low_space(roots(), below, 10 * GB, &mut state, 1000 + QUIET_SECS).lines.len(), 1);
        state.settle(true);
        assert!(low_space(roots(), |_| None, 10 * GB, &mut state, 1000 + QUIET_SECS + 1).lines.is_empty());
        assert!(state.saved.contains_key(r"C:\"), "an unavailable drive is still on cooldown");
        low_space(roots(), |_| Some((100 * GB, 10 * GB)), 10 * GB, &mut state, 1000 + QUIET_SECS + 2);
        assert_eq!(low_space(roots(), below, 10 * GB, &mut state, 1000 + QUIET_SECS + 3).lines.len(), 1);
        state.settle(true);
        assert_eq!(parse_state(&state_text(&state.saved)), state.saved);
        assert_eq!(state.saved[r"seen|C:\A=B"], 500);
    }

    #[test]
    fn notice_shows_the_fullest_drive_first_even_when_it_was_fifth_and_click_opens_it() {
        for clicked in [false, true] {
            let roots = ('C'..='G').map(|drive| format!("{drive}:\\")).collect();
            let mut state = CheckState::default();
            let notice = low_space(roots, |root| {
                Some((100 * GB, if root == Path::new(r"G:\") { GB } else { 2 * GB }))
            }, 5 * GB, &mut state, 1000);
            let mut opened = None;
            present(notice, |title, body, posted| {
                assert_eq!(title, "Drives are nearly full");
                assert!(body.starts_with("G: has 1.0 GiB free of 100 GiB."));
                assert_eq!(body.lines().count(), 5);
                assert!(!body.contains("F:"));
                posted();
                clicked
            }, |posted| state.settle(posted), |target| opened = Some(target.to_owned()));
            assert_eq!(opened, clicked.then(|| PathBuf::from(r"G:\")));
            assert_eq!(state.saved.len(), 5);
        }
        present(Notice::default(), |_, _, _| panic!("no notice"), |posted| assert!(!posted), |_| panic!("no target"));
    }

    #[test]
    fn overlapping_checks_cannot_take_the_same_profile_state() {
        let dir = OwnedDir::create_in(&std::env::temp_dir(), "sprawl-check-lock").unwrap();
        let first = check_lock(dir.path()).unwrap();
        assert_eq!(check_lock(dir.path()).unwrap_err().raw_os_error(), Some(32));
        drop(first);
        assert!(check_lock(dir.path()).is_ok());
    }

    #[test]
    fn failed_notification_preserves_recoveries_but_leaves_drive_and_growth_alerts_retryable() {
        let mut state = CheckState::default();
        state.saved.insert(r"C:\".into(), 42);
        state.saved.insert("scan".into(), 42);
        let roots = || vec![r"C:\".into(), r"D:\".into()];
        let space = |path: &Path| Some((100 * GB, if path == Path::new(r"C:\") { 20 * GB } else { GB }));
        let mut notice = low_space(roots(), space, 10 * GB, &mut state, 100);
        let seen = r"seen|C:\profile";
        let grew = r"grew|C:\profile\Work";
        state.on_post.extend([(seen.into(), 98), (grew.into(), 100)]);
        notice.lines.push("Work grew.".into());
        present(notice, |_, _, _| false, |posted| state.settle(posted), |_| panic!("no click"));
        assert_eq!(state.saved, State::from([("scan".into(), 42)]));

        let notice = low_space(roots(), space, 10 * GB, &mut state, 101);
        assert_eq!(notice.lines.len(), 1);
        state.on_post.extend([(seen.into(), 98), (grew.into(), 101)]);
        present(notice, |_, _, posted| {
            posted();
            false
        }, |posted| state.settle(posted), |_| panic!("no click"));
        assert_eq!(state.saved[r"D:\"], 101);
        assert_eq!(state.saved[seen], 98);
        assert_eq!(state.saved[grew], 101);
        assert!(low_space(roots(), space, 10 * GB, &mut state, 102).lines.is_empty());
    }

    #[test]
    fn low_space_threshold_defaults_and_clamps_like_the_release() {
        let mut settings = Settings::default();
        assert_eq!(threshold(&settings, "alertFreeGb", &prefs::ALERT_GB), 10 * GB);
        settings.set("alertFreeGb", "99");
        assert_eq!(threshold(&settings, "alertFreeGb", &prefs::ALERT_GB), prefs::ALERT_GB[3] * GB);
    }

    #[test]
    fn saved_switches_control_each_alert_and_the_diagnostic_can_select_growth() {
        let mut settings = Settings::default();
        assert_eq!(enabled(&settings, None), (false, false));
        assert_eq!(enabled(&settings, Some("grow")), (false, true));
        assert_eq!(enabled(&settings, Some("1")), (true, true));
        settings.set_bool("alertLow", true);
        assert_eq!(enabled(&settings, None), (true, false));
        settings.set_bool("alertGrowth", true);
        assert_eq!(enabled(&settings, None), (true, true));
    }

    #[test]
    fn daily_scan_requires_opt_in_and_history_and_records_attempts_twenty_hours_apart() {
        let mut settings = Settings::default();
        let mut state = State::new();
        let now = 100 * DAY;
        let skip = || panic!("daily scan should be off");
        daily_scan(&settings, &mut state, now, false, skip);
        settings.set_bool("alertDailyScan", true);
        daily_scan(&settings, &mut state, now, false, skip);
        settings.set_bool("snapshots", true);
        daily_scan(&settings, &mut state, now, true, skip);
        assert!(state.is_empty());
        let mut scans = 0;
        daily_scan(&settings, &mut state, now, false, || scans += 1);
        assert_eq!(state["scan"], now);
        daily_scan(&settings, &mut state, now + DAILY_SECS - 1, false, skip);
        daily_scan(&settings, &mut state, now + DAILY_SECS, false, || scans += 1);
        assert_eq!(scans, 2);
    }

    #[test]
    fn daily_scan_saves_only_folders_and_rechecks_the_saved_retention_policy() {
        let dir = OwnedDir::create_in(&std::env::temp_dir(), "sprawl-light-alert").unwrap();
        let base = dir.path().join("snapshots");
        let profile = dir.path().join("profile");
        let taken = UNIX_EPOCH + Duration::from_secs(100 * DAY);
        let scan = |path: &Path| {
            assert_eq!(path, profile);
            let mut tree = tree_of(&[("Work", 0, 0, true), ("file.bin", 1, 7, false)]);
            tree.root_path = path.to_owned();
            Ok(tree)
        };
        let off = || Ok(history::Retention::parse(|_| None));
        let on = || Ok(history::Retention::parse(|key| (key == "snapshots").then_some("1")));
        save_light_scan(&base, &profile, || (), scan, off, || taken);
        assert!(history::list(&base).is_empty());
        let read = std::cell::Cell::new(false);
        save_light_scan(&base, &profile, || (), scan, || if read.replace(true) { off() } else { on() }, || taken);
        assert!(history::list(&base).is_empty(), "History turned off before publishing");
        save_light_scan(&base, &profile, || (), scan, on, || taken);
        let saved = history::list(&base);
        assert_eq!(saved.len(), 1);
        assert!(!saved[0].full);
        assert_eq!(saved[0].root, profile);
        let tree = history::load(&saved[0]).unwrap();
        assert_eq!(tree.nodes[1].name, "Work");
        assert_eq!(tree.nodes[1].size, 7);
        assert!(tree.nodes.iter().all(|node| node.is_dir || node.name == sprawl_advisor::snapshot::FILES_HERE));
    }

    #[test]
    fn daily_scan_stays_at_background_priority_through_history_publication() {
        struct Restore<'a>(&'a Path);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                assert_eq!(history::list(self.0).len(), 1, "priority restored after History is written");
            }
        }

        let dir = OwnedDir::create_in(&std::env::temp_dir(), "sprawl-background-scan").unwrap();
        let base = dir.path().join("snapshots");
        let profile = dir.path().join("profile");
        let started = std::cell::Cell::new(false);
        save_light_scan(&base, &profile, || {
            started.set(true);
            Restore(&base)
        }, |path| {
            assert!(started.get());
            let mut tree = tree_of(&[]);
            tree.root_path = path.to_owned();
            Ok(tree)
        }, || Ok(history::Retention::parse(|key| (key == "snapshots").then_some("1"))), SystemTime::now);
    }

    #[test]
    fn growth_compares_recent_history_and_names_a_folder_once_per_week() {
        let dir = OwnedDir::create_in(&std::env::temp_dir(), "sprawl-growth-alert").unwrap();
        let base = dir.path().join("snapshots");
        let taken = 100 * DAY;
        let save = |day, bigger, smaller| {
            let tree = tree_of(&[("Work", 0, 0, true), ("file", 1, bigger, false),
                ("Pictures", 0, 0, true), ("photo", 3, smaller, false)]);
            history::prepare(&tree, UNIX_EPOCH + Duration::from_secs(day), true).save(&base, GB).unwrap();
        };
        save(taken - DAY, GB, GB);
        save(taken, 9 * GB, 4 * GB);
        assert!(recent_growth(&base, &mut CheckState::default(), taken + 2 * DAY + 1, GB, false).is_empty());
        assert!(recent_growth(&base, &mut CheckState::default(), taken, 9 * GB, false).is_empty());
        let mut state = CheckState::default();
        let growth = recent_growth(&base, &mut state, taken, 3 * GB, false);
        assert_eq!(growth.iter().map(|g| g.bytes).collect::<Vec<_>>(), [8 * GB, 3 * GB]);
        assert_eq!(growth[0].folder, Path::new(r"C:\fixture\Work"));
        state.settle(true);
        assert!(recent_growth(&base, &mut state, taken, 3 * GB, false).is_empty(), "same scan");
        save(taken + DAY, 20 * GB, 10 * GB);
        assert!(recent_growth(&base, &mut state, taken + DAY, 3 * GB, false).is_empty(), "new scan, same folders");
        save(taken + QUIET_SECS, 33 * GB, 20 * GB);
        assert_eq!(recent_growth(&base, &mut state, taken + QUIET_SECS, 3 * GB, false).len(), 2);
    }

    #[test]
    fn growth_retries_a_latest_snapshot_missing_from_the_list_or_temporarily_unreadable() {
        let dir = OwnedDir::create_in(&std::env::temp_dir(), "sprawl-growth-retry").unwrap();
        let base = dir.path().join("snapshots");
        let taken = 100 * DAY;
        let save = |time, bytes| {
            let tree = tree_of(&[("Work", 0, 0, true), ("file", 1, bytes, false)]);
            history::prepare(&tree, UNIX_EPOCH + Duration::from_secs(time), true).save(&base, GB).unwrap();
        };
        save(taken - DAY, GB);
        let stale = history::list(&base);
        save(taken, 9 * GB);
        let mut state = CheckState::default();
        assert!(growth_from(&base, &stale, &mut state, taken, GB, false).is_empty());
        assert!(state.saved.is_empty() && state.on_post.is_empty());

        let latest = history::list(&base).into_iter().find(|e| e.full && secs(e.taken) == taken).unwrap();
        let bytes = std::fs::read(&latest.file).unwrap();
        std::fs::write(&latest.file, b"unreadable snapshot").unwrap();
        assert!(recent_growth(&base, &mut state, taken, GB, false).is_empty());
        assert!(state.saved.is_empty() && state.on_post.is_empty());
        std::fs::write(&latest.file, bytes).unwrap();
        assert_eq!(recent_growth(&base, &mut state, taken, GB, false).len(), 1);
        state.settle(false);
        assert_eq!(recent_growth(&base, &mut state, taken, GB, false).len(), 1, "failed post leaves this scan eligible");
    }

    #[test]
    fn growth_click_opens_the_scan_root_unless_a_drive_also_warned() {
        let growth = || vec![Growth {
            root: r"C:\Users\me".into(), folder: r"C:\Users\me\Work".into(), bytes: 5 * GB, days: 1,
        }];
        let mut notice = Notice::default();
        add_growth(&mut notice, growth());
        present(notice, |title, body, posted| {
            assert_eq!(title, "A folder grew fast");
            assert!(body.contains("Work grew 5.0 GiB in 1 day."));
            posted();
            true
        }, |_| {}, |target| assert_eq!(target, Path::new(r"C:\Users\me")));
        let mut notice = low_space(vec![r"D:\".into()], |_| Some((100 * GB, GB)), 5 * GB, &mut CheckState::default(), DAY);
        add_growth(&mut notice, growth());
        present(notice, |title, body, posted| {
            assert_eq!(title, "Drive D: is nearly full");
            assert!(body.lines().next().unwrap().starts_with("D:"));
            assert!(body.contains("Work grew"));
            posted();
            true
        }, |_| {}, |target| assert_eq!(target, Path::new(r"D:\")));
    }
}
