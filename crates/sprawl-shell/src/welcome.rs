//! The drive and recent-scan facts shared by both Welcome pages.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::drives::{drive_root, Drive, LocalVolumes, VolumeStamp};

pub const MAX_DRIVES: usize = 12;
pub const MAX_FOLDERS: usize = 5;
pub type Recent = (PathBuf, SystemTime, u64);

pub fn recent() -> Vec<Recent> {
    sprawl_advisor::history::base_dir().map_or_else(Vec::new, |base| sprawl_advisor::history::last_scans(&base))
}

pub fn recent_folders(recent: &[Recent], mut exists: impl FnMut(&Path) -> bool) -> impl Iterator<Item = &Recent> {
    recent.iter().filter(move |(root, _, _)| {
        let path = root.to_string_lossy();
        path.len() > 3 && !path.starts_with(r"\\") && exists(root)
    }).take(MAX_FOLDERS)
}

/// Welcome can classify candidates from the drive list without opening any path.
pub fn fixed_recent(path: &Path, drives: &[Drive]) -> bool {
    path.is_absolute() && drive_root(path).is_some_and(|letter| drives.iter().any(|d| d.kind == 3 && d.root == letter))
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScanTarget {
    pub path: PathBuf,
    stamp: Option<VolumeStamp>,
    recent: bool,
}

#[derive(Debug)]
pub struct Unavailable(&'static str);

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.0) }
}

impl std::error::Error for Unavailable {}

impl ScanTarget {
    pub fn new(path: PathBuf, local: &LocalVolumes, recent: bool) -> Self {
        let stamp = drive_root(&path).and_then(|root| {
            let identity = local.get(&root)?.clone()?;
            Some(VolumeStamp { root, identity: Some(identity), network: None })
        });
        Self { path, stamp, recent }
    }

    /// Run on the scan worker. Keep a recently scanned folder pinned through the read.
    pub fn verify<T>(&self, probe: impl FnOnce(&Path) -> Option<VolumeStamp>, directory: impl FnOnce(&Path) -> std::io::Result<T>) -> std::io::Result<Option<T>> {
        let Some(expected) = &self.stamp else {
            return Err(std::io::Error::other(Unavailable("That drive could not be verified. Select the folder or drive again to scan it.")));
        };
        if probe(&self.path).as_ref() != Some(expected) {
            return Err(std::io::Error::other(Unavailable("The drive changed. Pick it again to scan it.")));
        }
        if self.recent {
            return directory(&self.path).map(Some).map_err(|_| std::io::Error::other(Unavailable("That folder is no longer available. Pick another folder to scan.")));
        }
        Ok(None)
    }
}

pub fn drive_last<'a>(drive: &Drive, recent: &'a [Recent]) -> Option<&'a Recent> {
    recent.iter().find(|(root, _, _)| root.to_str().is_some_and(|p| p.eq_ignore_ascii_case(&drive.root)))
}

pub fn drive_name(drive: &Drive) -> String {
    let letter = drive.root.trim_end_matches('\\');
    if drive.label.is_empty() { letter.into() } else { format!("{} ({letter})", drive.label) }
}

pub fn drive_space(drive: &Drive, read: impl FnOnce(&Path) -> Option<(u64, u64)>) -> Option<(u64, u64)> {
    if matches!(drive.kind, 2 | 3) { read(Path::new(&drive.root)) } else { None }
}

pub fn usage(total: u64, free: u64) -> (f64, u32) {
    let fraction = if total == 0 { 0.0 } else { total.saturating_sub(free) as f64 / total as f64 };
    let rgb = if fraction > 0.9 { 0xE5534B } else if fraction > 0.75 { 0xE8A33D } else { 0x4C8DF6 };
    (fraction, rgb)
}

pub fn space_text(drive: &Drive, space: Option<(u64, u64)>, size: impl Fn(u64) -> String) -> String {
    match space {
        Some((total, free)) if total > 0 => format!("{} free of {}", size(free), size(total)),
        _ if drive.kind == 4 => "Network drive".into(),
        _ => "Drive".into(),
    }
}

pub fn last_text(last: Option<&Recent>, now: SystemTime, size: impl Fn(u64) -> String) -> String {
    match last {
        Some((_, at, bytes)) => format!("Last scanned {}: {}", ago(*at, now), size(*bytes)),
        None => "Not scanned yet".into(),
    }
}

pub fn ago(at: SystemTime, now: SystemTime) -> String {
    let s = now.duration_since(at).map_or(0, |d| d.as_secs());
    match s {
        0..=5399 => "within the hour".into(),
        5400..=86_399 => format!("{} hours ago", (s + 1800) / 3600),
        86_400..=172_799 => "yesterday".into(),
        _ => format!("{} days ago", (s + 43_200) / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn recents_keep_five_existing_folders_and_skip_roots_and_unc_before_probing() {
        let mut recent = vec![
            (PathBuf::from(r"C:\"), UNIX_EPOCH, 1),
            (PathBuf::from(r"\\server\share"), UNIX_EPOCH, 2),
            (PathBuf::from(r"C:\gone"), UNIX_EPOCH, 3),
        ];
        recent.extend((0..6).map(|i| (PathBuf::from(format!(r"C:\folder{i}")), UNIX_EPOCH, i)));
        let mut probed = Vec::new();
        let selected: Vec<_> = recent_folders(&recent, |p| {
            probed.push(p.to_owned());
            p != Path::new(r"C:\gone")
        }).map(|(p, _, _)| p.clone()).collect();
        assert_eq!(selected, (0..5).map(|i| PathBuf::from(format!(r"C:\folder{i}"))).collect::<Vec<_>>());
        assert_eq!(probed, [&recent[2..3], &recent[3..8]].concat().into_iter().map(|r| r.0).collect::<Vec<_>>());
    }

    #[test]
    fn drive_cards_measure_only_fixed_or_removable_drives_and_match_root_history() {
        let mut drive = Drive { root: r"C:\".into(), label: "System".into(), kind: 3 };
        let now = UNIX_EPOCH + Duration::from_secs(90_000);
        let history = vec![(PathBuf::from(r"C:\folder"), now, 20), (PathBuf::from(r"c:\"), UNIX_EPOCH, 10)];
        assert_eq!(drive_name(&drive), "System (C:)");
        assert_eq!(last_text(drive_last(&drive, &history), now, |n| n.to_string()), "Last scanned yesterday: 10");
        assert_eq!(last_text(None, now, |n| n.to_string()), "Not scanned yet");
        let space = drive_space(&drive, |p| { assert_eq!(p, Path::new(r"C:\")); Some((100, 9)) });
        assert_eq!(space_text(&drive, space, |n| n.to_string()), "9 free of 100");
        assert_eq!(usage(100, 9), (0.91, 0xE5534B));
        assert_eq!(usage(100, 10), (0.9, 0xE8A33D));
        assert_eq!(usage(100, 25), (0.75, 0x4C8DF6));
        for kind in [4, 5] {
            drive.kind = kind;
            assert_eq!(drive_space(&drive, |_| panic!("slow drive queried")), None);
            assert_eq!(space_text(&drive, None, |n| n.to_string()), if kind == 4 { "Network drive" } else { "Drive" });
        }
    }
}
