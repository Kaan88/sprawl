//! The Windows file and folder pickers used by both front ends.

use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, FILEOPENDIALOGOPTIONS, IFileOpenDialog, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
    FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};

fn folder_title(multi: bool) -> &'static str {
    if multi { "Select folders or drives to scan together" } else { "Select a folder to scan" }
}

fn open_options(mut opts: FILEOPENDIALOGOPTIONS, folders: bool, multi: bool) -> FILEOPENDIALOGOPTIONS {
    opts |= FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
    opts |= if folders { FOS_PICKFOLDERS } else { FOS_FILEMUSTEXIST };
    if multi {
        opts |= FOS_ALLOWMULTISELECT;
    }
    opts
}

fn open_dialog(owner: isize, title: &str, folders: bool, multi: bool, csv: bool) -> Vec<PathBuf> {
    let run = || -> windows::core::Result<Vec<PathBuf>> {
        unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetOptions(open_options(d.GetOptions()?, folders, multi))?;
            d.SetTitle(&HSTRING::from(title))?;
            if csv {
                let specs = [
                    COMDLG_FILTERSPEC { pszName: w!("CSV files (WizTree or Sprawl export)"), pszSpec: w!("*.csv") },
                    COMDLG_FILTERSPEC { pszName: w!("All files"), pszSpec: w!("*.*") },
                ];
                d.SetFileTypes(&specs)?;
            }
            if d.Show(Some(HWND(owner as *mut _))).is_err() {
                return Ok(Vec::new()); // cancelled
            }
            let items = d.GetResults()?;
            let mut out = Vec::new();
            for i in 0..items.GetCount()? {
                let p = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                out.push(PathBuf::from(std::ffi::OsString::from_wide(p.as_wide())));
                CoTaskMemFree(Some(p.0 as *const _));
            }
            Ok(out)
        }
    };
    run().unwrap_or_else(|e| {
        eprintln!("dialog: {e}");
        Vec::new()
    })
}

/// Pick one folder, or several with `multi`.
pub fn pick_folders(owner: isize, multi: bool) -> Vec<PathBuf> {
    // WinUI already has an STA. The port calls this on its dedicated picker thread.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    if com.is_err() {
        return Vec::new();
    }
    let picked = open_dialog(owner, folder_title(multi), true, multi, false);
    unsafe { CoUninitialize() };
    picked
}

/// Pick one folder for a setting, with a title that names what it is for.
pub fn pick_setting_folder(owner: isize, title: &str) -> Option<PathBuf> {
    open_dialog(owner, title, true, false, false).into_iter().next()
}

pub fn pick_csv(owner: isize) -> Option<PathBuf> {
    open_dialog(owner, "Open a CSV file exported by WizTree or Sprawl", false, false, true).into_iter().next()
}

pub fn pick_uninstaller(owner: isize) -> Option<PathBuf> {
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    if com.is_err() {
        return None;
    }
    let picked = open_dialog(owner, "Choose an uninstaller executable (.exe)", false, false, false);
    unsafe { CoUninitialize() };
    picked.into_iter().next()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_pickers_use_the_release_titles_and_only_multi_allows_multiple_results() {
        assert_eq!(folder_title(false), "Select a folder to scan");
        assert_eq!(folder_title(true), "Select folders or drives to scan together");
        assert!(open_options(FOS_PATHMUSTEXIST, true, true).contains(FOS_ALLOWMULTISELECT | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST));
        assert!(!open_options(FOS_PATHMUSTEXIST, true, false).contains(FOS_ALLOWMULTISELECT));
        assert!(open_options(FOS_PATHMUSTEXIST, false, false).contains(FOS_FILEMUSTEXIST));
    }
}
