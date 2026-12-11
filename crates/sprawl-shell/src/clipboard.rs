//! Windows file-list clipboard support for both front ends.

use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

use crate::{format::thousands, search_logic::{can_copy, MAX_COPY}};

/// Count the results before calling the path resolver. A refused result leaves the
/// clipboard alone, as does an empty selection.
pub fn copy_search_files(
    count: usize,
    paths: impl FnOnce() -> Result<Vec<PathBuf>, String>,
    copy: impl FnOnce(&[PathBuf]) -> bool,
) -> String {
    if !can_copy(count) {
        return format!("{} results are picked. Ctrl+C copies up to {} at a time; pick fewer.", thousands(count as u64), thousands(MAX_COPY as u64));
    }
    let paths = match paths() {
        Ok(paths) => paths,
        Err(why) => return why,
    };
    let n = paths.len();
    if n == 0 {
        "Pick the results to copy first.".into()
    } else if copy(&paths) {
        format!("{} copied as {}: Paste in Explorer to copy {}.", thousands(n as u64), if n == 1 { "a file" } else { "files" }, if n == 1 { "it" } else { "them" })
    } else {
        "Couldn't put the results on the clipboard (another program has it, or there isn't enough memory). If the clipboard had been emptied, what was on it is gone.".into()
    }
}

#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(owner: isize) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, mem: isize) -> isize;
    fn CloseClipboard() -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalAlloc(flags: u32, bytes: usize) -> isize;
    fn GlobalLock(mem: isize) -> *mut u8;
    fn GlobalUnlock(mem: isize) -> i32;
    fn GlobalFree(mem: isize) -> isize;
}

/// DROPFILES: a 20-byte header followed by NUL-ended UTF-16 paths and a final NUL.
pub fn hdrop_bytes(paths: &[PathBuf]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for field in [20u32, 0, 0, 0, 1] {
        bytes.extend_from_slice(&field.to_le_bytes());
    }
    for path in paths {
        for unit in path.as_os_str().encode_wide().chain(std::iter::once(0)) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes
}

/// Put a CF_HDROP copy list on the clipboard. Allocate before opening it, and transfer
/// ownership to Windows only if SetClipboardData succeeds.
pub fn copy_files(owner: isize, paths: &[PathBuf]) -> bool {
    let bytes = hdrop_bytes(paths);
    unsafe {
        let mem = GlobalAlloc(0x0002 | 0x0040, bytes.len()); // GMEM_MOVEABLE | GMEM_ZEROINIT
        if mem == 0 {
            return false;
        }
        let dst = GlobalLock(mem);
        if dst.is_null() {
            GlobalFree(mem);
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        GlobalUnlock(mem);
        if OpenClipboard(owner) == 0 {
            GlobalFree(mem);
            return false;
        }
        let ok = EmptyClipboard() != 0 && SetClipboardData(15, mem) != 0; // CF_HDROP
        if !ok {
            GlobalFree(mem);
        }
        CloseClipboard();
        ok
    }
}

#[test]
fn hdrop_preserves_the_exact_header_and_wide_path_bytes() {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};

    let raw = OsString::from_wide(&[0x0044, 0x003a, 0x005c, 0xd800]);
    assert_eq!(hdrop_bytes(&[r"C:\é😀 x".into(), raw.into()]), [
        20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0,
        0x43, 0, 0x3a, 0, 0x5c, 0, 0xe9, 0, 0x3d, 0xd8, 0, 0xde, 0x20, 0, 0x78, 0, 0, 0,
        0x44, 0, 0x3a, 0, 0x5c, 0, 0, 0xd8, 0, 0, 0, 0,
    ]);
}

#[test]
fn search_file_copy_caps_before_resolving_paths() {
    let note = copy_search_files(100_001, || panic!("resolved paths above the cap"), |_| panic!("wrote to clipboard"));
    assert_eq!(note, "100,001 results are picked. Ctrl+C copies up to 100,000 at a time; pick fewer.");

    let path = PathBuf::from(r"C:\file.txt");
    let note = copy_search_files(100_000, || Ok(vec![path.clone()]), |files| {
        assert_eq!(files, std::slice::from_ref(&path));
        true
    });
    assert_eq!(note, "1 copied as a file: Paste in Explorer to copy it.");
    assert_eq!(copy_search_files(0, || Ok(Vec::new()), |_| panic!("empty copy")), "Pick the results to copy first.");
}
