use std::{cmp::Ordering, collections::{BTreeMap, HashMap, HashSet}, ffi::{OsStr, OsString}, os::windows::ffi::{OsStrExt, OsStringExt}, path::{Path, PathBuf}};

use sprawl_shell::{clipboard::copy_search_paths, drives::{drive_root, VolumeStamp}, shellmenu::Shown};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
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
        // A UNC path means the same thing in every logon session, so it needs no stamp.
        if row.volume.is_none() && is_unc(&row.path) {
            if seen.insert(row.path.as_os_str().to_os_string()) {
                paths.push(row.path);
            }
            continue;
        }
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
        let path = match (&expected.network, expected.identity.as_ref()) {
            (Some(target), _) => mapped_copy_path(&row.path, target)?,
            (None, Some((_, device))) if device.starts_with(SUBST_DEVICE) => {
                let (target, root) = subst_target(device)?;
                // The target letter is read now and again right before the clipboard opens.
                let stamp = observed.entry(root.clone()).or_insert_with_key(|root| probe(Path::new(root)));
                if !stamp.as_ref().is_some_and(|s| s.root == root && s.network.is_none()
                    && s.identity.as_ref().is_some_and(|(_, d)| d.starts_with(LOCAL_DEVICE))) {
                    return Err(SUBST_REFUSED.into());
                }
                mapped_copy_path(&row.path, &target)?
            }
            (None, _) => row.path,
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

const SUBST_DEVICE: &str = r"\??\";
const LOCAL_DEVICE: &str = r"\Device\";
const SUBST_REFUSED: &str = "This drive letter is a subst alias that other sessions may not share. Copy from the real folder instead.";

fn is_unc(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)))
}

/// The `X:\...` target of a subst device string `\??\X:\...`, and its drive root `X:\`.
fn subst_target(device: &str) -> Result<(Vec<u16>, String), String> {
    let target = device.strip_prefix(SUBST_DEVICE).unwrap_or(device);
    let bytes = target.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes.get(2).is_some_and(|&b| b != b'\\') {
        return Err(SUBST_REFUSED.into());
    }
    let root = format!("{}:\\", char::from(bytes[0].to_ascii_uppercase()));
    Ok((target.encode_utf16().collect(), root))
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

    fn subst_stamp(device: &str) -> VolumeStamp {
        VolumeStamp { root: r"S:\".into(), identity: Some((5, device.into())), network: None }
    }

    fn local_stamp(root: &str) -> VolumeStamp {
        VolumeStamp { root: root.into(), identity: Some((9, r"\Device\HarddiskVolume3".into())), network: None }
    }

    #[test]
    fn subst_letters_copy_as_their_local_target() {
        let rows = || [RowPath::new(r"S:\a\report.pdf".into(), Some(subst_stamp(r"\??\D:\Projects")))];
        let probe = |root: &Path| Some(if root == Path::new(r"S:\") { subst_stamp(r"\??\D:\Projects") } else { local_stamp(r"D:\") });
        assert_eq!(copy_rows_with(rows(), probe, |got, check| {
            check()?;
            assert_eq!(got, [PathBuf::from(r"D:\Projects\a\report.pdf")]);
            Ok(true)
        }), Ok((1, true)));
        let at_root = [RowPath::new(r"S:\a.txt".into(), Some(subst_stamp(r"\??\D:\")))];
        let root_probe = |root: &Path| Some(if root == Path::new(r"S:\") { subst_stamp(r"\??\D:\") } else { local_stamp(r"D:\") });
        assert_eq!(copy_rows_with(at_root, root_probe, |got, _| {
            assert_eq!(got, [PathBuf::from(r"D:\a.txt")]);
            Ok(true)
        }), Ok((1, true)));
    }

    #[test]
    fn subst_targets_that_are_not_plain_local_volumes_refuse() {
        let row = |device: &str| [RowPath::new(r"S:\a.txt".into(), Some(subst_stamp(device)))];
        for device in [r"\??\UNC\host\share", r"\??\Volume{1}\", r"\??\D:x", r"\??\"] {
            let probe = |root: &Path| (root == Path::new(r"S:\")).then(|| subst_stamp(device));
            assert_eq!(copy_rows_with(row(device), probe, |_, _| panic!("refused")), Err(SUBST_REFUSED.into()), "{device}");
        }
        let device = r"\??\D:\Projects";
        // The target letter is itself a subst, a network letter (no local stamp), or not there.
        let chained = |root: &Path| Some(if root == Path::new(r"S:\") { subst_stamp(device) } else { VolumeStamp { root: r"D:\".into(), identity: Some((1, r"\??\E:\".into())), network: None } });
        assert_eq!(copy_rows_with(row(device), chained, |_, _| panic!("refused")), Err(SUBST_REFUSED.into()));
        let missing = |root: &Path| (root == Path::new(r"S:\")).then(|| subst_stamp(device));
        assert_eq!(copy_rows_with(row(device), missing, |_, _| panic!("refused")), Err(SUBST_REFUSED.into()));
    }

    #[test]
    fn a_subst_target_that_changes_before_publish_refuses() {
        let device = r"\??\D:\Projects";
        let rows = [RowPath::new(r"S:\a.txt".into(), Some(subst_stamp(device)))];
        let mut target_reads = 0;
        let probe = |root: &Path| {
            if root == Path::new(r"S:\") { return Some(subst_stamp(device)); }
            target_reads += 1;
            Some(VolumeStamp { root: r"D:\".into(), identity: Some((target_reads, r"\Device\HarddiskVolume3".into())), network: None })
        };
        assert_eq!(copy_rows_with(rows, probe, |_, check| { check()?; panic!("published") }), Err(ROW_DRIVE_CHANGED.into()));
    }

    #[test]
    fn unc_rows_copy_as_they_are_without_a_stamp() {
        let rows = [r"\\host\share\x\a.txt", r"\\?\UNC\host\share\b.txt", r"\\host\share\x\a.txt"]
            .map(|p| RowPath::new(p.into(), None));
        assert_eq!(copy_rows_with(rows, |_| panic!("no drive to probe"), |got, check| {
            check()?;
            assert_eq!(got, [PathBuf::from(r"\\host\share\x\a.txt"), PathBuf::from(r"\\?\UNC\host\share\b.txt")]);
            Ok(true)
        }), Ok((2, true)));
        let plain = [RowPath::new(r"D:\a.txt".into(), None)];
        assert_eq!(copy_rows_with(plain, |_| None, |_, _| panic!("refused")), Err(ROW_VOLUME_UNRECORDED.into()));
    }

    fn unc(target: &str, path: &str) -> Result<String, String> {
        // Compared as text: PathBuf equality would hide a doubled separator.
        mapped_copy_path(Path::new(path), &target.encode_utf16().collect::<Vec<_>>()).map(|p| p.to_string_lossy().into_owned())
    }

    #[test]
    fn mapped_copy_paths_handle_relative_verbatim_and_trailing_slash_targets() {
        assert_eq!(unc(r"\\h\s\", r"Z:\a\b.txt"), Ok(r"\\h\s\a\b.txt".to_string()));
        assert_eq!(unc(r"\\h\s", r"\\?\Z:\a\b.txt"), Ok(r"\\h\s\a\b.txt".to_string()));
        assert_eq!(unc(r"\\h\s", r"Z:\"), Ok(r"\\h\s".to_string()));
        // A relative row path resolves against the current directory's drive.
        let cwd = std::env::current_dir().unwrap();
        let below = std::path::absolute("rel.txt").unwrap();
        let expected: Vec<_> = below.components().skip(2).collect();
        let got = unc(r"\\h\s", "rel.txt").unwrap();
        assert_eq!(PathBuf::from(got), PathBuf::from(r"\\h\s").join(expected.iter().collect::<PathBuf>()), "{cwd:?}");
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
