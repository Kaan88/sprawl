//! Group selected items in Explorer and open one window for each folder.

use std::collections::BTreeMap;
use std::os::windows::{ffi::OsStrExt, process::CommandExt};
use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFindLastID, ILFree, SHOpenFolderAndSelectItems};
use windows::core::PCWSTR;

#[derive(Debug, PartialEq, Eq)]
pub struct Window {
    pub folder: PathBuf,
    pub files: Vec<PathBuf>,
}

/// Stops as soon as the window limit is exceeded. A chosen folder and its files share a window.
pub fn group_windows(paths: impl IntoIterator<Item = (PathBuf, bool)>, limit: usize) -> Option<Vec<Window>> {
    let mut folders = BTreeMap::new();
    for (path, is_dir) in paths {
        if is_dir {
            folders.entry(path).or_insert_with(Vec::new);
        } else if let Some(parent) = path.parent() {
            folders.entry(parent.to_path_buf()).or_default().push(path);
        }
        if folders.len() > limit {
            return None;
        }
    }
    Some(folders.into_iter().map(|(folder, files)| Window { folder, files }).collect())
}

pub fn reveal_windows(paths: &[PathBuf], limit: usize) -> usize {
    group_windows(paths.iter().map(|p| (p.clone(), p.is_dir())), limit).map_or(limit.saturating_add(1), |w| w.len())
}

pub fn reveal_all(paths: &[PathBuf], limit: usize) -> bool {
    let Some(windows) = group_windows(paths.iter().map(|p| (p.clone(), p.is_dir())), limit) else { return false };
    let mut shown = false;
    for window in &windows {
        shown |= reveal_window_with(window, |_| Ok(())).unwrap_or(false);
    }
    shown
}

pub fn reveal(path: &Path) -> bool {
    reveal_path(path, &mut |_| Ok(()), &mut WindowsShell).unwrap_or(false)
}

/// Checks paths before creating shell items and again before asking Explorer to select them.
pub fn reveal_window_with(window: &Window, check: impl FnMut(&Path) -> Result<(), String>) -> Result<bool, String> {
    reveal_window_using(window, check, &mut WindowsShell)
}

type PathCheck<'a> = dyn FnMut(&Path) -> Result<(), String> + 'a;

trait Shell {
    fn is_dir(&mut self, path: &Path) -> bool;
    fn open_folder(&mut self, path: &Path) -> bool;
    fn select_file(&mut self, path: &Path, check: &mut PathCheck<'_>) -> Result<bool, String>;
    fn select_group(&mut self, window: &Window, check: &mut PathCheck<'_>) -> Result<bool, String>;
}

fn reveal_window_using(window: &Window, mut check: impl FnMut(&Path) -> Result<(), String>, shell: &mut impl Shell) -> Result<bool, String> {
    if window.files.is_empty() {
        check(&window.folder)?;
        return Ok(shell.open_folder(&window.folder));
    }
    if shell.select_group(window, &mut check)? {
        return Ok(true);
    }
    // The first item may have become a folder since the group was planned.
    reveal_path(&window.files[0], &mut |path| {
        check(&window.folder)?;
        check(path)
    }, shell)
}

fn reveal_path(path: &Path, check: &mut PathCheck<'_>, shell: &mut impl Shell) -> Result<bool, String> {
    check(path)?;
    if shell.is_dir(path) {
        check(path)?;
        Ok(shell.open_folder(path))
    } else {
        shell.select_file(path, check)
    }
}

struct WindowsShell;

impl Shell for WindowsShell {
    fn is_dir(&mut self, path: &Path) -> bool {
        path.is_dir()
    }

    fn open_folder(&mut self, path: &Path) -> bool {
        explorer().arg(path).spawn().is_ok()
    }

    fn select_file(&mut self, path: &Path, check: &mut PathCheck<'_>) -> Result<bool, String> {
        show_file(path, check)
    }

    fn select_group(&mut self, window: &Window, check: &mut PathCheck<'_>) -> Result<bool, String> {
        let _com = Apartment::enter();
        let folder = Pidl::of(&window.folder, check)?;
        let files = window.files.iter().map(|p| Pidl::of(p, check)).collect::<Result<Vec<_>, _>>()?;
        // Explorer expects selected child items relative to the absolute folder PIDL.
        let children: Vec<_> = files.iter().filter(|id| !id.0.is_null())
            .map(|id| unsafe { ILFindLastID(id.0) as *const _ }).collect();
        check(&window.folder)?;
        for path in &window.files {
            check(path)?;
        }
        Ok(!folder.0.is_null() && !children.is_empty()
            && unsafe { SHOpenFolderAndSelectItems(folder.0, Some(&children), 0).is_ok() })
    }
}

type ItemId = windows::Win32::UI::Shell::Common::ITEMIDLIST;

struct Pidl(*mut ItemId);

impl Pidl {
    fn of(path: &Path, check: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Self, String> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        check(path)?;
        Ok(Self(unsafe { ILCreateFromPathW(PCWSTR(wide.as_ptr())) }))
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ILFree(Some(self.0)) };
        }
    }
}

struct Apartment(bool);

impl Apartment {
    fn enter() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn show_file(path: &Path, check: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<bool, String> {
    let _com = Apartment::enter();
    let item = Pidl::of(path, check)?;
    if !item.0.is_null() {
        check(path)?;
        if unsafe { SHOpenFolderAndSelectItems(item.0, None, 0).is_ok() } {
            return Ok(true);
        }
    }
    let arg = select_arg(path);
    check(path)?;
    Ok(explorer().raw_arg(arg).spawn().is_ok())
}

/// The Explorer command line that shows `path` selected: `/select,"C:\a b\c.txt"`.
///
/// Explorer parses this line itself rather than argv, and it splits the path at the first
/// space unless the quotes start right after the comma. Rust's `arg` quotes the whole
/// switch instead (`"/select,C:\a b\c.txt"`), which Explorer reads as far as
/// `C:\a` — a path that isn't there — and then opens Documents.
fn select_arg(path: &Path) -> String {
    format!("/select,\"{}\"", path.display())
}

fn explorer() -> std::process::Command {
    let exe = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("explorer.exe")).unwrap_or_else(|| PathBuf::from("explorer.exe"));
    std::process::Command::new(exe)
}

#[cfg(test)]
mod tests {
    use super::{group_windows, reveal_windows, select_arg};
    use std::path::Path;

    fn unquoted(arg: &str) -> &str {
        arg.strip_prefix("/select,\"").and_then(|a| a.strip_suffix('"')).expect("the switch, then one quoted path")
    }

    #[test]
    fn the_windows_reveal_all_opens_are_counted() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let mut base = std::env::temp_dir().join(format!("sprawl-reveal-{}-{nanos}", std::process::id()));
        let _cleanup_base = crate::TestCleanup::isolate(&mut base);
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let (a1, a2, b1) = (a.join("one.txt"), a.join("two.txt"), b.join("three.txt"));
        for f in [&a1, &a2, &b1] {
            std::fs::write(f, b"x").unwrap();
        }
        let p = |f: &Path| f.to_path_buf();
        // one folder's files: one window; two folders: two
        assert_eq!(reveal_windows(&[p(&a1), p(&a2)], 10), 1);
        assert_eq!(reveal_windows(&[p(&a1), p(&b1)], 10), 2);
        // a picked folder is a window of its own; with its picked files shown in it, one
        assert_eq!(reveal_windows(&[p(&a), p(&b1)], 10), 2);
        assert_eq!(reveal_windows(&[p(&a), p(&a1)], 10), 1);
        assert_eq!(reveal_windows(&[], 10), 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A huge pick is not asked of the disk path by path: counting stops once past the limit.
    #[test]
    fn counting_windows_stops_past_the_limit() {
        let paths: Vec<std::path::PathBuf> = (0..1000).map(|i| std::path::PathBuf::from(format!(r"Z:/d{i}/file.txt"))).collect();
        let asked = std::cell::Cell::new(0usize);
        let n = group_windows(paths.iter().cloned().map(|p| {
            asked.set(asked.get() + 1);
            (p, false)
        }), 10);
        assert!(n.is_none(), "more than the limit");
        assert_eq!(asked.get(), 11, "the rest were never read");
        assert_eq!(group_windows(paths[..3].iter().cloned().map(|p| (p, false)), 10).unwrap().len(), 3);
    }

    #[test]
    fn select_arg_quotes_the_path_after_the_comma() {
        // the reported case: the old `arg(format!("/select,{}", …))` let Rust quote the
        // whole switch, and Explorer stopped at "Downloads" and opened Documents
        let p = Path::new(r"C:\Users\Someone\Downloads Archive\Old Files\Scripts and tools\tray tool.py");
        let arg = select_arg(p);
        assert_eq!(arg, r#"/select,"C:\Users\Someone\Downloads Archive\Old Files\Scripts and tools\tray tool.py""#);
        assert_eq!(unquoted(&arg), p.display().to_string());
        assert!(!arg.contains("\"/select"), "the switch itself is never quoted");
    }

    #[test]
    fn select_arg_keeps_commas_ampersands_hashes_and_unicode_inside_the_quotes() {
        for p in [r"C:\a, b\c, d.txt", r"C:\x&y\a & b #1.txt", r"C:\Ölçüm\şğü ı İ.txt", r"C:\plain\file.py", r"C:\"] {
            let arg = select_arg(Path::new(p));
            assert_eq!(arg, format!("/select,\"{p}\""));
            assert_eq!(unquoted(&arg), p);
        }
    }

    #[test]
    fn shell_group_failure_opens_a_new_folder_after_rechecking_both_paths() {
        use super::{reveal_window_using, PathCheck, Shell, Window};
        use std::cell::Cell;

        struct RejectGroup<'a> {
            checked: &'a Cell<u32>,
            opens: Vec<std::path::PathBuf>,
        }

        impl Shell for RejectGroup<'_> {
            fn is_dir(&mut self, _: &Path) -> bool {
                true
            }

            fn open_folder(&mut self, path: &Path) -> bool {
                assert_eq!(self.checked.get(), 4);
                self.opens.push(path.to_path_buf());
                true
            }

            fn select_file(&mut self, _: &Path, _: &mut PathCheck<'_>) -> Result<bool, String> {
                panic!("the first item is now a directory");
            }

            fn select_group(&mut self, _: &Window, _: &mut PathCheck<'_>) -> Result<bool, String> {
                Ok(false)
            }
        }

        let window = Window { folder: r"D:\docs".into(), files: vec![r"D:\docs\first".into(), r"D:\docs\second".into()] };
        let checked = Cell::new(0);
        let mut shell = RejectGroup { checked: &checked, opens: Vec::new() };
        for fail_at in [Some(3), Some(4), None] {
            checked.set(0);
            let result = reveal_window_using(&window, |path| {
                let check = checked.get() + 1;
                checked.set(check);
                assert_eq!(path, if check % 2 == 1 { &window.folder } else { &window.files[0] });
                if fail_at == Some(check) { Err("changed before handoff".into()) } else { Ok(()) }
            }, &mut shell);
            if fail_at.is_some() {
                assert_eq!(result, Err("changed before handoff".into()));
                assert!(shell.opens.is_empty());
            } else {
                assert_eq!(result, Ok(true));
                assert_eq!(shell.opens, window.files[..1]);
            }
        }
    }
}
