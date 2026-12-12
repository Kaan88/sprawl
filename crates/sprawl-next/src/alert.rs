//! The check run by the user's alert task.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use sprawl_shell::{drives, prefs, settings::Settings};

const QUIET_SECS: u64 = 7 * 24 * 3600;
const GB: u64 = 1 << 30;
const STATE_FILE: &str = "alerts.ini";
type State = BTreeMap<String, u64>;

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

fn low_space(roots: Vec<String>, space: impl Fn(&Path) -> Option<(u64, u64)>, limit: u64, state: &mut State, now: u64) -> Notice {
    let mut notice = Notice::default();
    let mut least_free = u64::MAX;
    for root in roots {
        let Some((total, free)) = space(Path::new(&root)) else { continue };
        if free >= limit {
            state.remove(&root);
            continue;
        }
        if state.get(&root).is_some_and(|&last| now.saturating_sub(last) < QUIET_SECS) {
            continue;
        }
        let drive = root.trim_end_matches('\\');
        if notice.lines.is_empty() {
            notice.title = format!("Drive {drive} is nearly full");
        }
        notice.lines.push(format!("{drive} has {} free of {}.", gb(free), gb(total)));
        if free < least_free {
            least_free = free;
            notice.open = PathBuf::from(&root);
        }
        state.insert(root, now);
    }
    if notice.lines.len() > 1 {
        notice.title = "Drives are nearly full".into();
    }
    notice
}

/// The real host and process launch are passed in so tests can exercise clicks safely.
fn present(notice: Notice, notify: impl FnOnce(&str, &str) -> bool, open: impl FnOnce(&Path)) {
    if notice.lines.is_empty() {
        return;
    }
    let lines = &notice.lines[..notice.lines.len().min(4)];
    let body = format!("{}\nClick to see what takes the space.", lines.join("\n"));
    if notify(&notice.title, &body) {
        open(&notice.open);
    }
}

pub(crate) fn check() {
    let settings = Settings::load();
    // The release's diagnostic override ignores thresholds and cooldowns without saving them.
    let test_as = std::env::var("SPRAWL_ALERT_TEST").ok();
    let low_on = test_as.as_deref().is_some_and(|v| v != "grow") || settings.bool("alertLow") == Some(true);
    if !low_on {
        return;
    }
    let local = test_as.is_none().then(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from)).flatten();
    let mut state = local.as_ref().and_then(|path| {
        let bytes = sprawl_core::local::read_checked(path, &["Sprawl"], STATE_FILE, 4 << 20).ok()??;
        String::from_utf8(bytes).ok().map(|text| parse_state(&text))
    }).unwrap_or_default();
    let now = secs(SystemTime::now());
    let limit = if test_as.is_some() { u64::MAX } else { threshold(&settings, "alertFreeGb", &prefs::ALERT_GB) };
    let notice = low_space(drives::fixed_drives(), drives::disk_space, limit, &mut state, now);
    if let Some(local) = local {
        let _ = sprawl_advisor::write_local(&local.join("Sprawl").join(STATE_FILE), state_text(&state).as_bytes(), true);
    }
    if test_as.is_some() && std::env::var_os("SPRAWL_ALERT_DRY").is_some() {
        let target = notice.open.clone();
        present(notice, |title, body| {
            println!("{title}\n{body}\nopens: {}", target.display());
            false
        }, |_| {});
        return;
    }
    present(notice, crate::alert_notice::show, |target| {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).arg(target).spawn();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooldown_survives_upgrade_and_clears_on_recovery() {
        let mut state = parse_state("C:\\=1000\r\nseen|C:\\A=B=500\r\nbad=other\r\n");
        let roots = || vec![r"C:\".into()];
        let below = |_: &Path| Some((100 * GB, 3 * GB));
        assert!(low_space(roots(), below, 10 * GB, &mut state, 1000 + QUIET_SECS - 1).lines.is_empty());
        assert_eq!(low_space(roots(), below, 10 * GB, &mut state, 1000 + QUIET_SECS).lines.len(), 1);
        assert!(low_space(roots(), |_| None, 10 * GB, &mut state, 1000 + QUIET_SECS + 1).lines.is_empty());
        assert!(state.contains_key(r"C:\"), "an unavailable drive is still on cooldown");
        low_space(roots(), |_| Some((100 * GB, 10 * GB)), 10 * GB, &mut state, 1000 + QUIET_SECS + 2);
        assert_eq!(low_space(roots(), below, 10 * GB, &mut state, 1000 + QUIET_SECS + 3).lines.len(), 1);
        assert_eq!(parse_state(&state_text(&state)), state);
        assert_eq!(state[r"seen|C:\A=B"], 500);
    }

    #[test]
    fn notice_lists_at_most_four_drives_and_only_a_click_opens_the_fullest() {
        for clicked in [false, true] {
            let roots = ('C'..='G').map(|drive| format!("{drive}:\\")).collect();
            let mut state = State::new();
            let notice = low_space(roots, |root| {
                Some((100 * GB, if root == Path::new(r"G:\") { GB } else { 2 * GB }))
            }, 5 * GB, &mut state, 1000);
            let mut opened = None;
            present(notice, |title, body| {
                assert_eq!(title, "Drives are nearly full");
                assert!(body.starts_with("C: has 2.0 GiB free of 100 GiB."));
                assert_eq!(body.lines().count(), 5);
                assert!(!body.contains("G:"));
                clicked
            }, |target| opened = Some(target.to_owned()));
            assert_eq!(opened, clicked.then(|| PathBuf::from(r"G:\")));
            assert_eq!(state.len(), 5);
        }
        present(Notice::default(), |_, _| panic!("no notice"), |_| panic!("no target"));
    }

    #[test]
    fn low_space_threshold_defaults_and_clamps_like_the_release() {
        let mut settings = Settings::default();
        assert_eq!(threshold(&settings, "alertFreeGb", &prefs::ALERT_GB), 10 * GB);
        settings.set("alertFreeGb", "99");
        assert_eq!(threshold(&settings, "alertFreeGb", &prefs::ALERT_GB), prefs::ALERT_GB[3] * GB);
    }
}
