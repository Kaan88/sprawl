use std::path::{Path, PathBuf};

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

    pub(crate) fn path_key(&self) -> String {
        self.path.to_string_lossy().to_lowercase()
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
