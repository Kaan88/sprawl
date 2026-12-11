//! Windows file-list clipboard support for both front ends.

use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

use crate::{format::thousands, search_logic::{can_copy, MAX_COPY}};

/// Count the results before calling the path resolver. A refused result leaves the
/// clipboard alone, as does an empty selection.
pub fn copy_search_files(
    count: usize,
    resolve_and_copy: impl FnOnce() -> Result<(usize, bool), String>,
) -> String {
    if !can_copy(count) {
        return format!("{} results are picked. Ctrl+C copies up to {} at a time; pick fewer.", thousands(count as u64), thousands(MAX_COPY as u64));
    }
    let (n, copied) = match resolve_and_copy() {
        Ok(result) => result,
        Err(why) => return why,
    };
    if n == 0 {
        "Pick the results to copy first.".into()
    } else if copied {
        format!("{} copied as {}: Paste in Explorer to copy {}.", thousands(n as u64), if n == 1 { "a file" } else { "files" }, if n == 1 { "it" } else { "them" })
    } else {
        "Couldn't put the results on the clipboard (another program has it, or there isn't enough memory). If the clipboard had been emptied, what was on it is gone.".into()
    }
}

pub fn copy_search_paths(
    paths: &[PathBuf],
    copy: impl FnOnce(&[PathBuf]) -> Result<bool, String>,
) -> Result<(usize, bool), String> {
    if paths.iter().any(|p| p.as_os_str().encode_wide().any(|unit| unit == 0xfffd)) {
        return Err("Nothing was copied. Sprawl couldn't verify a name shown with �. Deselect results with � in their path and try again.".into());
    }
    Ok((paths.len(), !paths.is_empty() && copy(paths)?))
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
pub fn hdrop_bytes(paths: &[PathBuf]) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    for field in [20u32, 0, 0, 0, 1] {
        bytes.extend_from_slice(&field.to_le_bytes());
    }
    for path in paths {
        for unit in path.as_os_str().encode_wide() {
            if unit == 0 { return None; }
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&0u16.to_le_bytes());
    }
    bytes.extend_from_slice(&0u16.to_le_bytes());
    Some(bytes)
}

/// Put a CF_HDROP copy list on the clipboard. Allocate before opening it, and transfer
/// ownership to Windows only if SetClipboardData succeeds.
pub fn copy_files(owner: isize, paths: &[PathBuf]) -> bool {
    copy_files_checked(owner, paths, || Ok(())).unwrap_or(false)
}

/// Recheck the sources once the clipboard payload is ready to publish.
pub fn copy_files_checked(owner: isize, paths: &[PathBuf], check: impl FnOnce() -> Result<(), String>) -> Result<bool, String> {
    write_files(paths, check, || unsafe { OpenClipboard(owner) != 0 })
}

fn write_files(paths: &[PathBuf], check: impl FnOnce() -> Result<(), String>, open: impl FnOnce() -> bool) -> Result<bool, String> {
    let Some(bytes) = hdrop_bytes(paths) else { return Ok(false) };
    unsafe {
        let mem = GlobalAlloc(0x0002 | 0x0040, bytes.len()); // GMEM_MOVEABLE | GMEM_ZEROINIT
        if mem == 0 {
            return Ok(false);
        }
        let dst = GlobalLock(mem);
        if dst.is_null() {
            GlobalFree(mem);
            return Ok(false);
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        GlobalUnlock(mem);
        if let Err(why) = check() {
            GlobalFree(mem);
            return Err(why);
        }
        if !open() {
            GlobalFree(mem);
            return Ok(false);
        }
        let ok = EmptyClipboard() != 0 && SetClipboardData(15, mem) != 0; // CF_HDROP
        if !ok {
            GlobalFree(mem);
        }
        CloseClipboard();
        Ok(ok)
    }
}

#[test]
fn hdrop_preserves_the_exact_header_and_wide_path_bytes() {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};

    let raw = OsString::from_wide(&[0x0044, 0x003a, 0x005c, 0xd800]);
    assert_eq!(hdrop_bytes(&[r"C:\é😀 x".into(), raw.into()]).unwrap(), [
        20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0,
        0x43, 0, 0x3a, 0, 0x5c, 0, 0xe9, 0, 0x3d, 0xd8, 0, 0xde, 0x20, 0, 0x78, 0, 0, 0,
        0x44, 0, 0x3a, 0, 0x5c, 0, 0, 0xd8, 0, 0, 0, 0,
    ]);
}

#[test]
fn search_file_copy_caps_before_resolving_paths() {
    let note = copy_search_files(100_001, || panic!("resolved paths above the cap"));
    assert_eq!(note, "100,001 results are picked. Ctrl+C copies up to 100,000 at a time; pick fewer.");

    let path = PathBuf::from(r"C:\file.txt");
    let note = copy_search_files(100_000, || copy_search_paths(std::slice::from_ref(&path), |files| {
        assert_eq!(files, std::slice::from_ref(&path));
        Ok(true)
    }));
    assert_eq!(note, "1 copied as a file: Paste in Explorer to copy it.");
    assert_eq!(copy_search_files(0, || copy_search_paths(&[], |_| panic!("empty copy"))), "Pick the results to copy first.");
}

#[test]
fn an_interior_nul_refuses_the_entire_drop_list_before_writing() {
    let paths = [r"C:\good.txt".into(), "C:\\bad\0name.txt".into()];
    assert_eq!(write_files(&paths, || panic!("invalid payload was prepared"), || panic!("the clipboard open was reached")), Ok(false));
}

#[test]
fn the_writer_checks_again_before_opening_the_clipboard() {
    let paths = [r"C:\good.txt".into()];
    let checked = std::cell::Cell::new(false);
    assert_eq!(write_files(&paths, || {
        checked.set(true);
        Ok(())
    }, || {
        assert!(checked.get(), "the writer opened before checking");
        false
    }), Ok(false));
    assert_eq!(write_files(&paths, || Err("Drive changed".into()), || {
        panic!("refusal reached OpenClipboard")
    }), Err("Drive changed".into()));
}

#[test]
fn a_replacement_character_refuses_the_entire_search_copy() {
    let paths = [r"C:\good.txt".into(), r"C:\folder�\other.txt".into()];
    let note = copy_search_files(paths.len(), || copy_search_paths(&paths, |_| {
        panic!("a path with a lossy name reached the clipboard")
    }));
    assert_eq!(note, "Nothing was copied. Sprawl couldn't verify a name shown with �. Deselect results with � in their path and try again.");
}
