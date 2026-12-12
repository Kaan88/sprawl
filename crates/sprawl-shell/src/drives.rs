//! The system's drives and a volume's free space: the drive picker's list, the header's drive
//! line, and the low-space check's roots.
//!
//! Moved from the WinUI front end's `win32.rs`, which now takes them from here. Nothing is
//! cached: each call asks Windows, so a drive plugged in since the last ask is in the list.
//! (A disconnected network drive can make `drives` take a moment; the callers that run before
//! a window shows call it on a thread of their own.)

use std::path::Path;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn QueryDosDeviceW(device: *const u16, target: *mut u16, max: u32) -> u32;
    fn GetVolumeInformationW(root: *const u16, name: *mut u16, name_len: u32, serial: *mut u32, max: *mut u32, flags: *mut u32, fs: *mut u16, fs_len: u32) -> i32;
    fn GetDiskFreeSpaceExW(root: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
}

/// One drive letter with its label, like "[C:] Local Disk".
#[derive(Clone)]
pub struct Drive {
    pub root: String,
    pub label: String,
    /// GetDriveType: 2 removable, 3 fixed, 4 network, 5 optical.
    pub kind: u32,
}

/// The picker's words for `d`: "[C:] Local Disk".
pub fn picker_name(d: &Drive) -> String {
    format!("[{}] {}", d.root.trim_end_matches('\\'), d.label)
}

/// The volume serial and current DOS mapping of a local drive.
type VolumeIdentity = (u32, String);
pub type LocalVolumes = std::collections::BTreeMap<String, Option<VolumeIdentity>>;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct VolumeStamp {
    pub root: String,
    pub identity: Option<VolumeIdentity>,
    /// Exact UNC target recorded for a mapped drive letter.
    pub network: Option<Vec<u16>>,
}

impl VolumeStamp {
    pub fn matches(&self, local: &LocalVolumes) -> bool {
        self.identity.is_some() && local.get(&self.root) == Some(&self.identity)
    }

    pub fn confirmed(&self) -> bool {
        self.identity.is_some() || self.network.is_some()
    }
}

/// The normalized drive-letter root, even if the drive is currently unavailable.
pub fn drive_root(path: &Path) -> Option<String> {
    use std::path::{Component, Prefix};
    let absolute;
    let path = if path.is_absolute() {
        path
    } else {
        absolute = std::path::absolute(path).ok()?;
        &absolute
    };
    let Component::Prefix(prefix) = path.components().next()? else { return None };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else { return None };
    Some(format!("{}:\\", char::from(letter.to_ascii_uppercase())))
}

/// Identity of the local drive letter used by a live reading.
pub fn volume_stamp(path: &Path) -> Option<VolumeStamp> {
    volume_stamp_with(path, |name| unsafe { GetDriveTypeW(name.as_ptr()) }, local_identity)
}

/// Check each target drive once against the stamp from the read that supplied it.
pub fn verify_scan_volumes<'a>(
    stamps: &[VolumeStamp],
    paths: impl IntoIterator<Item = &'a Path>,
    mut probe: impl FnMut(&Path) -> Option<VolumeStamp>,
) -> Result<(), String> {
    let mut checked = std::collections::BTreeSet::new();
    for path in paths {
        let root = drive_root(path).ok_or("This item has no recorded local drive. Scan again before making changes.")?;
        if !checked.insert(root.clone()) {
            continue;
        }
        let expected = stamps.iter().find(|s| s.root == root && s.identity.is_some() && s.network.is_none())
            .ok_or_else(|| format!("The scan has no recorded volume identity for {root}. Scan it again before making changes."))?;
        if probe(Path::new(&root)).as_ref() != Some(expected) {
            return Err(format!("The drive {root} has changed. Scan it again before making changes."));
        }
    }
    Ok(())
}

fn local_identity(root: &str, name: &[u16]) -> Option<VolumeIdentity> {
    let mut serial = 0;
    let ok = unsafe { GetVolumeInformationW(name.as_ptr(), std::ptr::null_mut(), 0, &mut serial, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0) };
    (ok != 0).then(|| identity(root, serial)).flatten()
}

/// A live stamp only if the path resolves to the volume mounted at its drive letter.
pub fn resolved_volume_stamp(path: &Path) -> Option<VolumeStamp> {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_READ_ATTRIBUTES};
    let mut options = OpenOptions::new();
    options.access_mode(FILE_READ_ATTRIBUTES.0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_NO_RECALL.0);
    resolved_volume_stamp_with(path, |path| sprawl_core::local::volume_path(&options.open(path).ok()?).ok(), volume_stamp)
}

/// Before reviewing a wipe, the opened row must agree with its scan branch and with the
/// drive letter. After capture, both handles must also agree with the exact approved GUID.
pub fn wipe_volume_stamp(path: &Path, branch: u64, expected: Option<&Path>) -> Option<VolumeStamp> {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_READ_ATTRIBUTES};

    let mut options = OpenOptions::new();
    options.access_mode(FILE_READ_ATTRIBUTES.0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_NO_RECALL.0);
    wipe_volume_stamp_with(path, branch, expected, volume_stamp, |path| {
        let handle = options.open(path).ok()?;
        Some((sprawl_core::local::volume_path(&handle).ok()?, sprawl_core::local::volume_id(&handle)?, sprawl_core::local::identity(&handle).ok()?.0))
    })
}

fn wipe_volume_stamp_with(
    path: &Path, branch: u64, expected: Option<&Path>,
    mut stamp: impl FnMut(&Path) -> Option<VolumeStamp>,
    mut open: impl FnMut(&Path) -> Option<(std::path::PathBuf, u64, u32)>,
) -> Option<VolumeStamp> {
    fn guid(path: &Path) -> Option<&str> { path.components().next()?.as_os_str().to_str() }
    let before = stamp(path)?;
    let serial = before.identity.as_ref()?.0;
    let root = drive_root(path)?;
    let (drive, drive_id, drive_serial) = open(Path::new(&root))?;
    let (row, row_id, row_serial) = open(path)?;
    let actual = guid(&drive)?;
    if !actual.eq_ignore_ascii_case(guid(&row)?) || drive_id != branch || row_id != branch
        || drive_serial != serial || row_serial != serial
        || expected.is_some_and(|wanted| !guid(wanted).is_some_and(|wanted| actual.eq_ignore_ascii_case(wanted))) {
        return None;
    }
    (stamp(path).as_ref() == Some(&before)).then_some(before)
}

fn resolved_volume_stamp_with(
    path: &Path,
    volume_path: impl Fn(&Path) -> Option<std::path::PathBuf>,
    stamp: impl FnOnce(&Path) -> Option<VolumeStamp>,
) -> Option<VolumeStamp> {
    let root = drive_root(path)?;
    let drive = volume_path(Path::new(&root))?;
    let target = volume_path(path)?;
    // Volume GUIDs also detect junctions and mounted folders on another disk.
    if drive.components().next()? != target.components().next()? {
        return None;
    }
    stamp(path)
}

fn local_drive(kind: u32) -> bool {
    matches!(kind, 2 | 3 | 5 | 6)
}

fn volume_stamp_with(path: &Path, kind: impl FnOnce(&[u16]) -> u32, identify: impl FnOnce(&str, &[u16]) -> Option<VolumeIdentity>) -> Option<VolumeStamp> {
    let root = drive_root(path)?;
    let name = wide(&root);
    if !local_drive(kind(&name)) { return None; }
    let identity = identify(&root, &name);
    Some(VolumeStamp { root, identity, network: None })
}

/// Identity for a scan that may use a mapped network letter. Local volume
/// identification also serves these scans. Direct UNC paths have no drive letter.
pub fn scan_stamp(path: &Path) -> Option<VolumeStamp> {
    scan_stamp_with(path, |name| unsafe { GetDriveTypeW(name.as_ptr()) }, local_identity, mapped_target)
}

fn scan_stamp_with(
    path: &Path,
    kind: impl FnOnce(&[u16]) -> u32,
    local: impl FnOnce(&str, &[u16]) -> Option<VolumeIdentity>,
    mapping: impl FnOnce(&str) -> Option<Vec<u16>>,
) -> Option<VolumeStamp> {
    let root = drive_root(path)?;
    let name = wide(&root);
    match kind(&name) {
        4 => {
            let network = mapping(root.trim_end_matches('\\'))?;
            Some(VolumeStamp { root, identity: None, network: Some(network) })
        }
        kind if local_drive(kind) => {
            let identity = local(&root, &name);
            Some(VolumeStamp { root, identity, network: None })
        }
        _ => None,
    }
}

#[link(name = "mpr")]
extern "system" {
    fn WNetGetConnectionW(local: *const u16, remote: *mut u16, len: *mut u32) -> u32;
}

fn mapped_target(letter: &str) -> Option<Vec<u16>> {
    let local = wide(letter);
    let mut buf = vec![0; 1024];
    let mut len = buf.len() as u32;
    // ERROR_MORE_DATA supplies the required length, including the terminating NUL.
    let mut status = unsafe { WNetGetConnectionW(local.as_ptr(), buf.as_mut_ptr(), &mut len) };
    if status == 234 && (1025..=32768).contains(&len) {
        buf.resize(len as usize, 0);
        status = unsafe { WNetGetConnectionW(local.as_ptr(), buf.as_mut_ptr(), &mut len) };
    }
    if status != 0 { return None; }
    buf.truncate(buf.iter().position(|&unit| unit == 0)?);
    let slash = u16::from(b'\\');
    (buf.len() > 2 && buf.starts_with(&[slash, slash])
        && !matches!(buf[2], 0x002e | 0x003f)).then_some(buf)
}

fn identity(root: &str, serial: u32) -> Option<VolumeIdentity> {
    let letter = wide(root.trim_end_matches('\\'));
    let mut device = [0u16; 1024];
    let mapped = unsafe { QueryDosDeviceW(letter.as_ptr(), device.as_mut_ptr(), device.len() as u32) };
    (mapped != 0).then(|| (serial, from_wide(&device)))
}

pub struct DriveInventory {
    pub drives: Vec<Drive>,
    pub local: LocalVolumes,
}

pub fn drives() -> Vec<Drive> {
    inventory().drives
}

pub fn inventory() -> DriveInventory {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    let mut local = LocalVolumes::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let w = wide(&root);
        let kind = unsafe { GetDriveTypeW(w.as_ptr()) };
        let mut name = [0u16; 261];
        let mut serial = 0;
        let ok = if local_drive(kind) {
            unsafe { GetVolumeInformationW(w.as_ptr(), name.as_mut_ptr(), 261, &mut serial, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0) }
        } else { 0 };
        let mut label = if ok != 0 { from_wide(&name) } else { String::new() };
        if label.is_empty() {
            label = match kind {
                2 => "Removable Disk",
                4 => "Network Drive",
                5 => "CD Drive",
                _ => "Local Disk",
            }
            .to_string();
        }
        if local_drive(kind) {
            local.insert(root.clone(), (ok != 0).then(|| identity(&root, serial)).flatten());
        }
        out.push(Drive { root, label, kind });
    }
    DriveInventory { drives: out, local }
}

/// The fixed drives' roots (`C:\` style), by kind alone: nothing else is asked of any drive.
pub fn fixed_drives() -> Vec<String> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u32).filter(|i| mask & (1 << i) != 0).map(|i| format!("{}:\\", (b'A' + i as u8) as char))
        .filter(|root| unsafe { GetDriveTypeW(wide(root).as_ptr()) } == 3).collect()
}

/// (total, free) bytes of the volume holding `path`.
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    let s = path.display().to_string();
    let root = if s.len() >= 2 && s.as_bytes()[1] == b':' { format!("{}\\", &s[..2]) } else { s };
    let w = wide(&root);
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, &mut free) };
    (ok != 0).then_some((total, free))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wipe_volume_comparison_rejects_a_different_branch_or_a_raced_guid() {
        use std::path::PathBuf;
        let root = Path::new(r"E:\");
        let row = Path::new(r"E:\branch\row");
        let a = PathBuf::from(r"\\?\Volume{00000000-0000-0000-0000-000000000001}\");
        let b = PathBuf::from(r"\\?\Volume{00000000-0000-0000-0000-000000000002}\");
        let stamp = |_: &Path| Some(VolumeStamp { root: r"E:\".into(), identity: Some((22, "same letter".into())), network: None });
        let open = |path: &Path| {
            assert!(path == root || path == row);
            Some((if path == root { a.clone() } else { a.join(r"branch\row") }, 100, 22))
        };
        assert!(wipe_volume_stamp_with(row, 100, Some(&a), stamp, open).is_some());
        assert!(wipe_volume_stamp_with(row, 99, Some(&a), stamp, open).is_none(), "the recorded branch has a different serial");
        assert!(wipe_volume_stamp_with(row, 100, Some(&b), stamp, open).is_none(), "both handles must match the GUID from review");
        assert!(wipe_volume_stamp_with(row, 100, None, stamp, |path| {
            if path == row { Some((b.join("row"), 100, 22)) } else { open(path) }
        }).is_none(), "a mounted branch is not the drive at the letter");
    }

    #[test]
    fn local_volume_probes_include_removable_optical_and_ram_drives() {
        let path = Path::new(r"d:\Work");
        for kind in [2, 3, 5, 6] {
            let stamp = volume_stamp_with(path, |_| kind, |root, _| Some((7, root.into()))).unwrap();
            assert_eq!(stamp.root, r"D:\");
            assert_eq!(stamp.identity, Some((7, r"D:\".into())));
        }
        for kind in [0, 1, 4] {
            assert!(volume_stamp_with(path, |_| kind, |_, _| panic!("no local volume to identify")).is_none());
        }
    }

    #[test]
    fn scan_stamps_record_the_mapping_and_keep_local_identity() {
        let path = Path::new(r"z:\folder");
        let first: Vec<_> = r"\\host\share".encode_utf16().collect();
        let second: Vec<_> = r"\\host\other".encode_utf16().collect();
        let remote = |target: Vec<u16>| scan_stamp_with(path, |_| 4, |_, _| panic!("local query"), |letter| {
            assert_eq!(letter, "Z:");
            Some(target)
        }).unwrap();
        let stamp = remote(first.clone());
        assert_eq!(stamp.root, r"Z:\");
        assert_eq!(stamp.network, Some(first));
        assert_ne!(stamp, remote(second));
        assert!(scan_stamp_with(path, |_| 4, |_, _| panic!("local query"), |_| None).is_none());
        let local = VolumeStamp { root: r"Z:\".into(), identity: Some((7, "fixture".into())), network: None };
        assert_eq!(scan_stamp_with(path, |_| 3, |_, _| local.identity.clone(), |_| panic!("mapping query")), Some(local));
    }

    #[test]
    fn an_existing_local_path_resolves_to_its_recorded_drive() {
        let folder = std::env::temp_dir();
        let path = folder.join(format!("sprawl-volume-stamp-{}", std::process::id()));
        let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
        let stamp = volume_stamp(&path);
        let resolved = resolved_volume_stamp(&path);
        drop(file);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(resolved_volume_stamp(&path), None, "a vanished target has no resolved volume");
        assert!(stamp.as_ref().is_some_and(|s| s.identity.is_some()));
        assert_eq!(resolved, stamp);
    }

    #[test]
    fn a_named_drive_stamp_does_not_pass_when_the_target_resolves_to_another_volume() {
        let root = Path::new(r"D:\");
        let path = root.join("junction");
        let stamp = VolumeStamp { root: r"D:\".into(), identity: Some((1, "fixture".into())), network: None };
        let resolve = |p: &Path| Some(if p == root {
            r"\\?\Volume{00000000-0000-0000-0000-000000000001}\".into()
        } else {
            r"\\?\Volume{00000000-0000-0000-0000-000000000002}\folder".into()
        });
        assert_eq!(resolved_volume_stamp_with(&path, resolve, |_| Some(stamp)), None);
    }

    #[test]
    fn tests_that_contact_windows_volumes_are_opt_in() {
        let listed = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--list", "--ignored"]).output().unwrap();
        assert!(listed.status.success());
        let listed = String::from_utf8(listed.stdout).unwrap();
        assert!(listed.contains("the_pc_has_drives_and_each_is_named_as_the_picker_says_it: test"));
        assert!(listed.contains("a_volume_that_is_not_there_gives_no_numbers: test"));
    }

    #[test]
    #[ignore = "opt-in test of this Windows machine’s drive inventory"]
    fn the_pc_has_drives_and_each_is_named_as_the_picker_says_it() {
        let all = drives();
        assert!(!all.is_empty(), "a Windows PC has at least one drive");
        for d in &all {
            assert!(d.root.len() == 3 && d.root.ends_with(":\\"), "{}", d.root);
            assert!(!d.label.is_empty());
            assert_eq!(picker_name(d), format!("[{}] {}", d.root.trim_end_matches('\\'), d.label), "the picker's form, as 1.0.16's DriveBox shows it");
        }
    }

    #[test]
    #[ignore = "opt-in test of Windows volume queries"]
    fn a_volume_that_is_not_there_gives_no_numbers() {
        assert_eq!(disk_space(Path::new(r"?:\no-such-volume")), None);
    }
}
