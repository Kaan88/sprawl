use std::{cmp::Ordering, collections::{BTreeMap, HashMap, HashSet}, ffi::{OsStr, OsString}, os::windows::ffi::{OsStrExt, OsStringExt}, path::{Path, PathBuf}};

use sprawl_shell::{clipboard::copy_search_paths, drives::{drive_root, VolumeStamp}, shellmenu::Shown};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RowPath {
    path: PathBuf,
    volume: Option<VolumeStamp>,
}

pub(crate) const ROW_DRIVE_CHANGED: &str = "The drive has changed. Scan it again before acting on this row.";
pub(crate) const ROW_VOLUME_UNRECORDED: &str = "This row has no recorded volume identity. Scan its drive first.";

pub(crate) type CopyCheck<'a> = dyn FnMut() -> Result<(), String> + 'a;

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
        self.volume.as_ref().is_some_and(|stamp| stamp.network.is_none())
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
            // These row actions use local volume identities. File copy also checks mappings.
            match target.volume.as_ref().filter(|stamp| stamp.network.is_none()) {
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

/// Check every origin against its drive's observation, including duplicate paths.
/// The second round checks the same roots immediately before publishing.
pub(crate) fn copy_rows_with(
    rows: impl IntoIterator<Item = RowPath>,
    mut probe: impl FnMut(&Path) -> Option<VolumeStamp>,
    copy: impl FnOnce(&[PathBuf], &mut CopyCheck<'_>) -> Result<bool, String>,
) -> Result<(usize, bool), String> {
    let mut observed = HashMap::new();
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    for row in rows {
        let expected = row.volume.as_ref().filter(|stamp| stamp.confirmed())
            .ok_or(ROW_VOLUME_UNRECORDED)?;
        let root = drive_root(&row.path).ok_or(ROW_VOLUME_UNRECORDED)?;
        if root != expected.root {
            return Err(ROW_DRIVE_CHANGED.into());
        }
        let current = observed.entry(root).or_insert_with_key(|root| probe(Path::new(root)));
        if current.as_ref() != Some(expected) {
            return Err(ROW_DRIVE_CHANGED.into());
        }
        let path = match &expected.network {
            Some(target) => mapped_copy_path(&row.path, target)?,
            None => row.path,
        };
        if seen.insert(path.as_os_str().to_os_string()) {
            paths.push(path);
        }
    }
    copy_search_paths(&paths, |paths| copy(paths, &mut || {
        for (root, stamp) in &observed {
            if probe(Path::new(root)).as_ref() != stamp.as_ref() {
                return Err(ROW_DRIVE_CHANGED.into());
            }
        }
        Ok(())
    }))
}

/// Build the Explorer path from the verified mapping and the components below its drive root.
fn mapped_copy_path(path: &Path, target: &[u16]) -> Result<PathBuf, String> {
    use std::path::Component;

    let unresolved = "Sprawl couldn't resolve a path on its mapped drive. Scan the folder again.";
    let absolute;
    let path = if path.is_absolute() {
        path
    } else {
        absolute = std::path::absolute(path).map_err(|_| unresolved)?;
        &absolute
    };
    let mut unc = target.to_vec();
    for part in path.components().skip(2) {
        let Component::Normal(name) = part else { return Err(unresolved.into()) };
        if unc.last() != Some(&u16::from(b'\\')) {
            unc.push(u16::from(b'\\'));
        }
        unc.extend(name.encode_wide());
    }
    Ok(OsString::from_wide(&unc).into())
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
    use std::cell::Cell;

    fn stamp(serial: u32) -> VolumeStamp {
        VolumeStamp { root: r"D:\".into(), identity: Some((serial, "disk".into())), network: None }
    }

    #[test]
    fn exact_duplicates_collapse_and_case_distinct_paths_remain() {
        let paths = [PathBuf::from(r"D:\Report.txt"), PathBuf::from(r"D:\report.txt")];
        let rows = [&paths[0], &paths[1], &paths[0]].map(|p| RowPath::new(p.clone(), Some(stamp(1))));
        assert_eq!(copy_rows_with(rows, |_| Some(stamp(1)), |got, check| {
            check()?;
            assert_eq!(got, paths);
            Ok(true)
        }), Ok((2, true)));
    }

    #[test]
    fn many_rows_probe_a_root_once_per_round_and_conflicting_origins_refuse() {
        let rows = || (0..2048).map(|i| RowPath::new(format!(r"D:\report-{i}.txt").into(), Some(stamp(1))));
        let calls = Cell::new(0);
        let probe = |root: &Path| {
            assert_eq!(root, Path::new(r"D:\"));
            calls.set(calls.get() + 1);
            Some(stamp(1))
        };
        assert_eq!(copy_rows_with(rows(), probe, |paths, check| {
            assert_eq!(paths.len(), 2048);
            assert_eq!(calls.get(), 1, "one initial observation");
            check()?;
            assert_eq!(calls.get(), 2, "one pre-publish check");
            Ok(true)
        }), Ok((2048, true)));

        calls.set(0);
        let conflicting = RowPath::new(r"D:\report-0.txt".into(), Some(stamp(2)));
        assert_eq!(copy_rows_with(rows().chain([conflicting]), probe, |_, _| panic!("conflicting origin")),
            Err(ROW_DRIVE_CHANGED.into()));
        assert_eq!(calls.get(), 1, "a conflict needs no extra query");
    }

    #[test]
    fn drive_replaced_after_the_first_observation_refuses_at_publish() {
        let mut observations = [Some(stamp(1)), Some(stamp(2))].into_iter();
        let rows = [RowPath::new(r"D:\report.txt".into(), Some(stamp(1)))];
        let result = copy_rows_with(rows, |_| observations.next().unwrap(), |_, check| {
            check()?;
            panic!("published after replacement")
        });
        assert_eq!(result, Err(ROW_DRIVE_CHANGED.into()));
    }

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
