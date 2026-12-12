//! The Windows file and folder pickers used by both front ends.

use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows::core::{w, HRESULT, HSTRING, Result};
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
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

struct Sta;

impl Sta {
    fn initialize() -> Result<Self> {
        // S_OK and S_FALSE both need a matching CoUninitialize on this thread.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.ok()?;
        Ok(Self)
    }
}

impl Drop for Sta {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn accepted(show: Result<()>) -> Result<bool> {
    match show {
        Ok(()) => Ok(true),
        Err(e) if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => Ok(false),
        Err(e) => Err(e),
    }
}

fn open_dialog(owner: isize, title: &str, folders: bool, multi: bool, csv: bool) -> Result<Vec<PathBuf>> {
    let _sta = Sta::initialize()?;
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
        if !accepted(d.Show(Some(HWND(owner as *mut _))))? {
            return Ok(Vec::new());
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
}

/// Pick one folder, or several with `multi`. An empty selection means the picker was cancelled.
pub fn pick_folders(owner: isize, multi: bool) -> Result<Vec<PathBuf>> {
    open_dialog(owner, folder_title(multi), true, multi, false)
}

/// Pick one folder for a setting, with a title that names what it is for.
pub fn pick_setting_folder(owner: isize, title: &str) -> Result<Option<PathBuf>> {
    Ok(open_dialog(owner, title, true, false, false)?.into_iter().next())
}

pub fn pick_csv(owner: isize) -> Result<Option<PathBuf>> {
    Ok(open_dialog(owner, "Open a CSV file exported by WizTree or Sprawl", false, false, true)?.into_iter().next())
}

pub fn pick_uninstaller(owner: isize) -> Result<Option<PathBuf>> {
    Ok(open_dialog(owner, "Choose an uninstaller executable (.exe)", false, false, false)?.into_iter().next())
}


#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Error;
    use windows::Win32::Foundation::{E_FAIL, RPC_E_CHANGED_MODE};
    use windows::Win32::System::Com::COINIT_MULTITHREADED;

    #[test]
    fn scan_pickers_use_the_release_titles_and_only_multi_allows_multiple_results() {
        assert_eq!(folder_title(false), "Select a folder to scan");
        assert_eq!(folder_title(true), "Select folders or drives to scan together");
        assert!(open_options(FOS_PATHMUSTEXIST, true, true).contains(FOS_ALLOWMULTISELECT | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST));
        assert!(!open_options(FOS_PATHMUSTEXIST, true, false).contains(FOS_ALLOWMULTISELECT));
        assert!(open_options(FOS_PATHMUSTEXIST, false, false).contains(FOS_FILEMUSTEXIST));
    }

    #[test]
    fn show_distinguishes_cancellation_from_failure() {
        assert!(accepted(Ok(())).unwrap());
        assert!(!accepted(Err(Error::from_hresult(HRESULT::from_win32(ERROR_CANCELLED.0)))).unwrap());
        assert_eq!(accepted(Err(Error::from_hresult(E_FAIL))).unwrap_err().code(), E_FAIL);
    }

    #[test]
    fn sta_initialization_accepts_an_existing_sta_and_balances_both_calls() {
        std::thread::spawn(|| {
            let first = Sta::initialize().unwrap();
            let second = Sta::initialize().unwrap();
            drop(second);
            assert_eq!(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }, RPC_E_CHANGED_MODE);
            drop(first);
            let mta = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            assert!(mta.is_ok(), "STA references should have been released: {mta:?}");
            assert_eq!(Sta::initialize().err().unwrap().code(), RPC_E_CHANGED_MODE);
            assert_eq!(pick_folders(0, false).unwrap_err().code(), RPC_E_CHANGED_MODE);
            unsafe { CoUninitialize() };
        }).join().unwrap();
    }
}
