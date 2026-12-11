//! Explorer navigation for stamped rows. The work runs off the UI thread.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use sprawl_shell::{
    commands_logic, drives::{drive_root, VolumeStamp}, explorer::{self, Window},
    search_logic::{gone_note, nearest_existing_path, MAX_OPEN},
};

use crate::row_action::{with_verified, RowPath, RowUse, ROW_VOLUME_UNRECORDED};

/// Keep every origin of a duplicate until it has been checked. Group the surviving paths
/// by Explorer window, with the original drive stamp retained for derived folders.
pub(crate) fn explore_rows_with(
    rows: &[RowPath],
    mut probe: impl FnMut(&Path) -> Option<VolumeStamp>,
    mut metadata: impl FnMut(&Path) -> Option<bool>,
    mut resolved_probe: impl FnMut(&Path) -> Option<VolumeStamp>,
    mut reveal: impl FnMut(&Window, &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<bool, String>,
) -> Option<Result<String, String>> {
    let mut groups: Vec<Vec<&RowPath>> = Vec::new();
    let mut indices = HashMap::new();
    for row in rows {
        let index = *indices.entry(row.path_key()).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[index].push(row);
    }
    let total = groups.len();
    let mut refused = None;
    let mut gone = 0;
    let mut nowhere = 0;
    let mut paths = Vec::new();
    let mut seen = HashSet::new();
    let mut origins = HashMap::new();
    for group in groups {
        let row = group[0];
        let nearest = with_verified(row, &group[1..], RowUse::Verified, &mut probe, |path, _| {
            let root = drive_root(path);
            let mut is_dir = false;
            nearest_existing_path(path, |candidate| {
                if drive_root(candidate) != root {
                    return false;
                }
                match metadata(candidate) {
                    Some(folder) if folder || candidate == path => {
                        is_dir = folder;
                        true
                    }
                    _ => false,
                }
            }).map(|p| (p.to_path_buf(), is_dir))
        });
        let (path, is_dir) = match nearest {
            Ok(Some(found)) => found,
            Ok(None) => { nowhere += 1; continue; }
            Err(why) => { refused.get_or_insert(why); continue; }
        };
        gone += usize::from(path != row.named_path());
        let derived = row.at(&path);
        if seen.insert(derived.path_key()) {
            if !is_dir {
                if let Some(parent) = path.parent() {
                    origins.entry(parent.to_path_buf()).or_insert_with(|| row.at(parent));
                }
            }
            origins.insert(path.clone(), derived);
            paths.push((path, is_dir));
        }
    }
    let Some(windows) = explorer::group_windows(paths, MAX_OPEN) else {
        return Some(Err(commands_logic::explore_folders_limit_note(total, MAX_OPEN)));
    };
    for window in &windows {
        let result = reveal(window, &mut |path| {
            let row = origins.get(path).ok_or_else(|| ROW_VOLUME_UNRECORDED.to_string())?;
            row.verify(&mut probe)?;
            // The resolved stamp also rejects junctions and mounts on another disk.
            row.verify(&mut resolved_probe)
        });
        match result {
            Ok(true) => {}
            Ok(false) => { refused.get_or_insert_with(|| format!("Couldn't open {} in Explorer.", window.folder.display())); }
            Err(why) => { refused.get_or_insert(why); }
        }
    }
    refused.map(Err).or_else(|| (gone != 0 || nowhere != 0).then(|| Ok(gone_note(total, gone, nowhere))))
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, path::PathBuf};
    use crate::row_action::ROW_DRIVE_CHANGED;

    fn stamp(path: &Path, serial: u32) -> Option<VolumeStamp> {
        Some(VolumeStamp { root: drive_root(path)?, identity: Some((serial, "fixture".into())) })
    }

    fn row(path: &str) -> RowPath {
        let path = PathBuf::from(path);
        let volume = stamp(&path, 1);
        RowPath::new(path, volume)
    }

    fn same_disk(path: &Path) -> Option<VolumeStamp> {
        stamp(path, 1)
    }

    #[test]
    fn explorer_counts_parent_windows_and_refuses_the_entire_pick_above_ten() {
        let folder = row(r"D:\docs");
        let mut rows: Vec<_> = (0..15).map(|i| row(&format!(r"D:\docs\file{i}.txt"))).collect();
        rows.push(folder.clone());
        let metadata = |p: &Path| Some(p == folder.named_path());
        let mut launched = Vec::new();
        let result = explore_rows_with(&rows, |p| stamp(p, 1), metadata, same_disk, |window, check| {
            check(&window.folder)?;
            for file in &window.files { check(file)?; }
            launched.push((window.folder.clone(), window.files.len()));
            Ok(true)
        });
        assert_eq!(result, None);
        assert_eq!(launched, [(folder.named_path().to_path_buf(), 15)]);
        rows.extend((0..10).map(|i| row(&format!(r"D:\docs{i}\file.txt"))));
        assert_eq!(explore_rows_with(&rows, |p| stamp(p, 1), metadata, same_disk,
            |_, _| panic!("above the window cap")), Some(Err(commands_logic::explore_folders_limit_note(26, 10))));
    }

    #[test]
    fn explorer_opens_the_nearest_existing_folder_once_and_says_what_was_gone() {
        let folder = Path::new(r"D:\docs");
        let rows = [row(r"D:\docs\removed\a.txt"), row(r"D:\docs\removed\b.txt"), row(r"E:\offline\c.txt")];
        let mut shown = Vec::new();
        let result = explore_rows_with(&rows, |p| stamp(p, 1),
            |p| if p == folder { Some(true) } else if p == folder.join("removed") { Some(false) } else { None },
            same_disk, |window, check| {
                check(&window.folder)?;
                assert!(window.files.is_empty());
                shown.push(window.folder.clone());
                Ok(true)
            });
        assert_eq!(shown, [folder]);
        assert_eq!(result, Some(Ok("2 are gone now; their nearest folders are open. 1 paths are gone.".into())));
    }

    #[test]
    fn explorer_checks_a_fallback_when_the_drive_changes_after_planning() {
        let serial = Cell::new(1);
        let shown = Cell::new(false);
        let path = r"D:\docs\old\file.txt";
        let folder = Path::new(r"D:\docs");
        let result = explore_rows_with(&[row(path)], |p| stamp(p, serial.get()),
            |p| (p == folder).then_some(true), same_disk, |window, check| {
                assert_eq!(window.folder, folder);
                serial.set(2);
                check(&window.folder)?;
                shown.set(true);
                Ok(true)
            });
        assert_eq!(result, Some(Err(ROW_DRIVE_CHANGED.into())));
        assert!(!shown.get());
    }

    #[test]
    fn explorer_refuses_a_fallback_that_resolves_to_another_disk() {
        let folder = Path::new(r"D:\junction");
        let result = explore_rows_with(&[row(r"D:\junction\gone.txt")], |p| stamp(p, 1),
            |p| (p == folder).then_some(true), |_| stamp(Path::new(r"E:\elsewhere"), 1), |window, check| {
                assert_eq!(window.folder, folder);
                check(&window.folder)?;
                panic!("another disk reached Explorer")
            });
        assert_eq!(result, Some(Err(ROW_DRIVE_CHANGED.into())));
    }
}
