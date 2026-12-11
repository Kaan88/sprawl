use std::{cmp::Ordering, collections::BTreeMap, ffi::{OsStr, OsString}, os::windows::ffi::OsStrExt, path::{Path, PathBuf}};

use sprawl_shell::{drives::VolumeStamp, shellmenu::Shown};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RowPath {
    path: PathBuf,
    volume: Option<VolumeStamp>,
}

pub(crate) const ROW_DRIVE_CHANGED: &str = "The drive has changed. Scan it again before acting on this row.";
pub(crate) const ROW_VOLUME_UNRECORDED: &str = "This row has no recorded volume identity. Scan its drive first.";

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum RowUse {
    Open,
    Verified,
}

impl RowPath {
    pub(crate) fn new(path: PathBuf, volume: Option<VolumeStamp>) -> Self {
        Self { path, volume }
    }

    /// The path for Copy Path, display and scan bookkeeping.
    pub(crate) fn named_path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn has_volume(&self) -> bool {
        self.volume.is_some()
    }

    /// A derived path keeps the row's recorded volume.
    pub(crate) fn at(&self, path: &Path) -> Self {
        Self::new(path.to_path_buf(), self.volume.clone())
    }

    pub(crate) fn verify(&self, probe: impl FnMut(&Path) -> Option<VolumeStamp>) -> Result<(), String> {
        with_verified(self, &[], RowUse::Verified, probe, |_, _| ())
    }

    pub(crate) fn scan_folder_with(
        &self,
        probe: impl FnMut(&Path) -> Option<VolumeStamp>,
        folder: impl FnOnce(&Path) -> Option<PathBuf>,
    ) -> Result<Self, String> {
        with_verified(self, &[], RowUse::Verified, probe, |path, _| {
            folder(path).map(|path| Self::new(path, self.volume.clone())).ok_or_else(|| "That folder is gone.".into())
        })?
    }

    pub(crate) fn show_windows_with(
        &self,
        probe: impl FnMut(&Path) -> Option<VolumeStamp>,
        show: impl FnOnce(&Path, &mut dyn FnMut() -> Result<(), String>) -> Result<Shown, String>,
    ) -> Result<Shown, String> {
        with_verified(self, &[], RowUse::Verified, probe, show)?
    }
}

/// Rows of the same path share one action. Every origin must allow that action.
pub(crate) fn with_verified<T>(
    row: &RowPath,
    duplicates: &[&RowPath],
    use_: RowUse,
    mut probe: impl FnMut(&Path) -> Option<VolumeStamp>,
    action: impl FnOnce(&Path, &mut dyn FnMut() -> Result<(), String>) -> T,
) -> Result<T, String> {
    let mut recheck = || {
        for target in std::iter::once(row).chain(duplicates.iter().copied()) {
            match &target.volume {
                Some(stamp) if stamp.identity.is_some() => {
                    if probe(&target.path).as_ref() != Some(stamp) {
                        return Err(ROW_DRIVE_CHANGED.into());
                    }
                }
                None if use_ == RowUse::Open => {}
                _ => return Err(ROW_VOLUME_UNRECORDED.into()),
            }
        }
        Ok(())
    };
    recheck()?;
    Ok(action(&row.path, &mut recheck))
}

/// Evidence Windows supplies about a name. Without it, only identical spellings coalesce.
#[derive(Default)]
pub(crate) struct PathAliases {
    pub(crate) file: Option<(OsString, u64, u128)>,
    pub(crate) insensitive_parent: Option<PathBuf>,
}

pub(crate) fn path_aliases(path: &Path) -> PathAliases {
    use std::{fs::OpenOptions, os::windows::{fs::OpenOptionsExt, io::AsRawHandle}};
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{FileCaseSensitiveInfo, GetFileInformationByHandleEx, FILE_CASE_SENSITIVE_INFO,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_READ_ATTRIBUTES},
    };

    let mut options = OpenOptions::new();
    options.access_mode(FILE_READ_ATTRIBUTES.0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_NO_RECALL.0);
    let file = options.open(path).ok().and_then(|file| {
        let (serial, id) = sprawl_core::local::full_identity(&file).ok().or_else(|| {
            sprawl_core::local::identity(&file).ok().map(|(serial, id)| (u64::from(serial), u128::from(id)))
        })?;
        let name = sprawl_core::local::volume_path(&file).or_else(|_| sprawl_core::local::final_path(&file)).ok()?;
        let std::path::Component::Prefix(volume) = name.components().next()? else { return None };
        Some((volume.as_os_str().to_owned(), serial, id))
    });
    let insensitive_parent = path.parent().and_then(|parent| {
        let parent = options.open(parent).ok()?;
        let mut info = FILE_CASE_SENSITIVE_INFO::default();
        // Ask the actual parent directory, which may have its own case-sensitivity setting.
        unsafe {
            GetFileInformationByHandleEx(HANDLE(parent.as_raw_handle()), FileCaseSensitiveInfo,
                (&mut info as *mut FILE_CASE_SENSITIVE_INFO).cast(), std::mem::size_of_val(&info) as u32)
        }.ok()?;
        if info.Flags != 0 {
            return None;
        }
        sprawl_core::local::volume_path(&parent).or_else(|_| sprawl_core::local::final_path(&parent)).ok()
    });
    PathAliases { file, insensitive_parent }
}

struct OrdinalName(Vec<u16>);

impl Ord for OrdinalName {
    fn cmp(&self, other: &Self) -> Ordering {
        use windows::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN};
        match unsafe { CompareStringOrdinal(&self.0, &other.0, true) } {
            CSTR_LESS_THAN => Ordering::Less,
            CSTR_EQUAL => Ordering::Equal,
            CSTR_GREATER_THAN => Ordering::Greater,
            _ => self.0.cmp(&other.0),
        }
    }
}

impl PartialOrd for OrdinalName {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
}

impl PartialEq for OrdinalName {
    fn eq(&self, other: &Self) -> bool { self.cmp(other) == Ordering::Equal }
}

impl Eq for OrdinalName {}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum AliasKey<'a> {
    Exact(&'a OsStr),
    File(OsString, u64, u128),
    Insensitive(PathBuf, OrdinalName),
}

/// Collect every origin before probing its recorded volume. A refused origin still belongs to
/// its aliases. Identity and case equivalence can also link groups transitively.
pub(crate) fn group_paths<T>(
    items: &[T],
    path: impl Fn(&T) -> &Path,
    mut aliases: impl FnMut(&Path) -> PathAliases,
) -> Vec<Vec<&T>> {
    let mut roots: Vec<_> = (0..items.len()).collect();
    let mut keys = BTreeMap::new();
    for (i, item) in items.iter().enumerate() {
        let path = path(item);
        let alias = aliases(path);
        let file = alias.file.map(|(volume, serial, id)| AliasKey::File(volume, serial, id));
        let insensitive = alias.insensitive_parent.zip(path.file_name())
            .map(|(parent, name)| AliasKey::Insensitive(parent, OrdinalName(name.encode_wide().collect())));
        for key in [Some(AliasKey::Exact(path.as_os_str())), file, insensitive].into_iter().flatten() {
            if let Some(previous) = keys.insert(key, i) {
                let a = group_root(&mut roots, previous);
                let b = group_root(&mut roots, i);
                roots[a.max(b)] = a.min(b);
            }
        }
    }
    let mut groups: Vec<Vec<&T>> = (0..items.len()).map(|_| Vec::new()).collect();
    for (i, item) in items.iter().enumerate() {
        groups[group_root(&mut roots, i)].push(item);
    }
    groups.into_iter().filter(|g| !g.is_empty()).collect()
}

fn group_root(roots: &mut [usize], mut i: usize) -> usize {
    while roots[i] != i {
        roots[i] = roots[roots[i]];
        i = roots[i];
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_finds_hard_links_and_case_aliases_in_a_local_fixture() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-aliases").unwrap();
        let original = dir.path().join("Docs.txt");
        let linked = dir.path().join("separate-link.txt");
        std::fs::write(&original, b"fixture").unwrap();
        std::fs::hard_link(&original, &linked).unwrap();

        let hard_links = [original, linked];
        assert_eq!(group_paths(&hard_links, PathBuf::as_path, path_aliases).len(), 1);
        let missing = [dir.path().join("Unseen.txt"), dir.path().join("unseen.txt")];
        assert_eq!(group_paths(&missing, PathBuf::as_path, path_aliases).len(), 1);
    }
}
