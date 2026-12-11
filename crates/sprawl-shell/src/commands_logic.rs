//! Command data, table command rules and messages shared by the front ends.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use sprawl_core::{Tree, ROOT};

use crate::format::{file_type, thousands};
use crate::tables_logic::AsExtRow;

/// Options menu switches that are remembered between runs.
pub const TOGGLES: &[&str] = &["oAuto", "oHeader", "oTypes", "oTreemap", "oAlloc", "oNames", "oTilt", "oCushion", "oFree", "oMirror", "oPulses", "oAlwaysAdmin", "oUpdates"];
pub const UNITS: &[&str] = &["uDyn", "uB", "uKB", "uMB", "uGB", "uTB"];
/// Room for the arguments of a restart as administrator. Windows' whole command line stops at
/// 32,767 characters, the program's own path included.
pub const ADMIN_ARGS_MAX: usize = 30_000;

/// Why Restart as Administrator has to wait, when it does: the restart ends this copy at
/// once, and that must not be in the middle of something that changes files. A clean-up was
/// held already; a Delete or Overwrite from the tree, an uncompress and a free-space wipe were
/// not, and ended part way. A scan only reads, so it doesn't hold the restart (the restart is
/// what a scan that couldn't read everything asks for).
pub fn admin_restart_refusal(cleanup: bool, deleting: bool, uncompress: bool, wiping: bool) -> Option<&'static str> {
    if cleanup {
        Some("A clean-up is running: restart as administrator when it has finished.")
    } else if wiping {
        Some("A free-space wipe is running: restart as administrator when it has finished or been stopped.")
    } else if deleting {
        Some("A Delete is running: restart as administrator when it has finished.")
    } else if uncompress {
        Some("Compression is being undone: restart as administrator when it has finished.")
    } else {
        None
    }
}

/// Review P3-13: the restart waits for every file operation, not only a clean-up.
#[test]
fn restart_as_administrator_waits_for_file_operations() {
    assert_eq!(admin_restart_refusal(false, false, false, false), None, "idle, or only scanning");
    for (k, what) in ["clean-up", "Delete", "undone", "wipe"].iter().enumerate() {
        let why = admin_restart_refusal(k == 0, k == 1, k == 2, k == 3).unwrap();
        assert!(why.contains(what) && why.contains("restart as administrator when"), "{why}");
    }
}

/// F5 repeats the displayed root; the button and auto-scan picker use the chosen drive.
pub fn requested_scan(command: &str, current: Option<PathBuf>, selected: Option<&String>) -> Option<PathBuf> {
    if command == "mScan" { current.or_else(|| selected.map(PathBuf::from)) }
    else { selected.map(PathBuf::from) }
}

pub const SCAN_COMMANDS: &[&str] = &["mScan", "ScanButton", "ScanSelectedDrive", "ScanAgain"];
pub const SORT_PREFIX: &str = "mSort";
pub const SORT_REVERSE: &str = "mSortReverse";
pub const ANTIALIAS: &[&str] = &["aaOff", "aaLow", "aaMedium", "aaHigh"];

/// How a scan was read, as the header and the status line say it. Moved from the WinUI front
/// end's state.rs, which takes it from here.
pub fn method_label(m: sprawl_core::ScanMethod) -> &'static str {
    match m {
        sprawl_core::ScanMethod::Mft => "read from the MFT",
        sprawl_core::ScanMethod::Csv => "loaded from CSV",
        sprawl_core::ScanMethod::Walk => "folder walk",
    }
}

/// The header's name for the volume a path is on: "Drive C:", "Share:" for a network path,
/// "Drives:" for a scan of several folders.
pub fn drive_label(path: &std::path::Path) -> String {
    let s = path.to_string_lossy();
    let b = s.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        format!("Drive {}:", (b[0] as char).to_ascii_uppercase())
    } else if s.starts_with(r"\\") {
        "Share:".into()
    } else {
        "Drives:".into()
    }
}

/// The displayed root is available for a repeat scan if it came from one location on disk.
pub fn current_scan(tree: Option<&Tree>) -> Option<PathBuf> {
    tree.filter(|t| t.method != sprawl_core::ScanMethod::Csv && t.nodes[ROOT].name != sprawl_core::MULTIPLE).map(|t| t.path_of(ROOT))
}

pub fn sort_title(s: &str) -> &'static str {
    match s {
        "mSortName" => "Name",
        "mSortSize" => "Size",
        "mSortAlloc" => "Allocated",
        "mSortModified" => "Modified",
        "mSortItems" => "Items",
        "mSortFiles" => "Files",
        "mSortFolder" => "Folder",
        _ => "",
    }
}

pub fn sort_refusal(tab: &str, title: &str) -> String {
    if tab.is_empty() { "Sort by sorts the list in Tree View, File View or Search.".to_string() } else { format!("{tab} has no {title} column to sort by.") }
}

pub fn antialias_samples(name: &str) -> u32 {
    match name {
        "aaOff" => 1,
        "aaLow" => 2,
        "aaHigh" => 8,
        _ => 4,
    }
}

/// In Search the map shows only on request. The results take the room otherwise.
pub fn map_room(advisor: bool, search: bool, search_map: bool, welcome_page: impl FnOnce() -> bool) -> bool {
    !advisor && (!search || search_map) && !welcome_page()
}

/// The map takes less room below Search results in a short window.
pub fn map_share(search: bool, height: f64) -> f64 {
    if search && height > 0.0 && height < 800.0 { 0.6 } else { 1.25 }
}

pub fn expand_all(t: &Tree, selected: Option<usize>, expanded: &mut HashSet<usize>) {
    let base = selected.unwrap_or(ROOT);
    let mut stack = vec![base];
    while let Some(n) = stack.pop() {
        if t.nodes[n].is_dir {
            expanded.insert(n);
            stack.extend(&t.nodes[n].children);
        }
    }
}

pub fn map_folder(t: &Tree, n: usize) -> usize {
    if t.nodes[n].is_dir { n } else { t.nodes[n].parent.unwrap_or(ROOT) }
}

pub fn copy_info(t: &Tree, rows: impl IntoIterator<Item = usize>, size: impl Fn(u64) -> String) -> String {
    let mut s = String::from("Name\tSize\tAllocated\tItems\tFiles\r\n");
    for n in rows {
        let node = &t.nodes[n];
        s += &format!("{}\t{}\t{}\t{}\t{}\r\n", t.path_of(n).display(), size(node.size), size(node.allocated), node.items(), node.files);
    }
    s
}

pub fn copy_paths(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|p| p.display().to_string()).collect()
}

pub fn export_types(exts: &[impl AsExtRow]) -> String {
    let mut s = String::from("Extension,File Type,Percent,Size,Allocated,Files\r\n");
    for e in exts {
        let e = e.as_ext_row();
        s += &format!("\"{}\",\"{}\",{:.1},{},{},{}\r\n", e.ext, file_type(e.ext), e.percent, e.size, e.alloc, e.files);
    }
    s
}

/// Both front ends use the same timestamped name and refuse any existing destination.
pub fn save_types(dir: &Path, stamp: &str, exts: &[impl AsExtRow]) -> String {
    let path = dir.join(format!("Sprawl file types {stamp}.csv"));
    save_result(&path, sprawl_advisor::write_local(&path, export_types(exts).as_bytes(), false))
}

pub fn save_result(path: &Path, res: std::io::Result<()>) -> String {
    match res {
        Ok(()) => format!("Saved {}", path.display()),
        Err(e) => format!("Couldn't save: {e}"),
    }
}

pub fn open_limit_note(count: usize, limit: usize) -> String {
    format!("{} results are picked. Open works on up to {} at a time; pick fewer.", count, limit)
}

pub fn explore_picks_limit_note(count: usize, limit: usize) -> String {
    format!("{} results are picked. Show in Explorer opens a window for each folder, up to {} at a time; pick fewer.", count, limit)
}

pub fn explore_folders_limit_note(count: usize, limit: usize) -> String {
    format!("{} results are picked, in more than {} folders: Show in Explorer opens a window for each folder. Sprawl opens up to {} at a time; pick fewer.", count, limit, limit)
}

pub fn copy_limit_note(count: usize, limit: usize) -> String {
    format!("{} results are picked. Copy Path copies up to {} at a time; pick fewer.", thousands(count as u64), thousands(limit as u64))
}

pub fn paths_copied_note(count: usize) -> String {
    format!("{} paths copied.", count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_picker_scans_selected_drive_while_f5_repeats_displayed_root() {
        let old = PathBuf::from(r"D:\Old scan");
        let chosen = String::from(r"C:\");
        assert_eq!(requested_scan("ScanSelectedDrive", Some(old.clone()), Some(&chosen)), Some(PathBuf::from(&chosen)));
        assert_eq!(requested_scan("ScanButton", Some(old.clone()), Some(&chosen)), Some(PathBuf::from(&chosen)));
        assert_eq!(requested_scan("mScan", Some(old), Some(&chosen)), Some(PathBuf::from(r"D:\Old scan")));
        assert_eq!(requested_scan("mScan", None, Some(&chosen)), Some(PathBuf::from(&chosen)));
    }

    #[test]
    fn the_header_names_the_drive_a_scan_is_on_and_how_the_scan_was_read() {
        assert_eq!(drive_label(std::path::Path::new(r"c:\Users\x")), "Drive C:");
        assert_eq!(drive_label(std::path::Path::new(r"D:\")), "Drive D:");
        assert_eq!(drive_label(std::path::Path::new(r"\\server\share\x")), "Share:");
        assert_eq!(drive_label(std::path::Path::new(sprawl_core::MULTIPLE)), "Drives:");
        assert_eq!(method_label(sprawl_core::ScanMethod::Mft), "read from the MFT");
        assert_eq!(method_label(sprawl_core::ScanMethod::Csv), "loaded from CSV");
        assert_eq!(method_label(sprawl_core::ScanMethod::Walk), "folder walk");
    }
}
