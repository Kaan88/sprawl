//! "Windows menu..." for a row of the scan: the gate around it, and the reread afterwards.
//!
//! Explorer's own menu itself is `sprawl_shell::shellmenu`, moved there so the new front end
//! shows the same menu; this file is what the WinUI front end adds around it: the checks that
//! speak in the foot (a clean-up running, a scan running, several rows picked, a network
//! folder), and the reread of the row's folder once the menu's command has finished, since
//! what is done through that menu bypasses Sprawl's checks.

use std::path::{Path, PathBuf};

use sprawl_shell::shellmenu::{self, Shown};

// advisor.rs and search_rename.rs name this through the module, as they did before the move.
pub(crate) use sprawl_shell::shellmenu::rescan_target;

/// What is at `p` now, for `apply_rescans`: Some(None) when it is gone, None when it can't be read.
pub(crate) fn read_now(p: &Path) -> Option<Option<sprawl_core::Tree>> {
    match sprawl_core::local::scope(p) {
        Ok(_pinned) => crate::cleanup::rescan(p).ok().map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}

impl crate::state::State {
    /// "Windows menu..." for `path`. `in_scan`: a row of the scan on screen, read again afterwards.
    pub(crate) fn shell_menu(&mut self, path: PathBuf, in_scan: bool) {
        // a delete from that menu in the middle of a clean-up would change the tree it is checking
        if self.advisor.cleanup.running().is_some() || self.advisor.file_op() {
            crate::state::text(&self.root, "FootLeft", "A clean-up or file operation is running: the Windows menu is back when it has finished.");
            return;
        }
        // nor during a scan: the reread afterwards would be made for the old tree but arrive
        // when the new one is on screen
        if in_scan && self.job.is_some() {
            crate::state::text(&self.root, "FootLeft", "A scan is running: the Windows menu for its rows is back when it has finished.");
            return;
        }
        let picked = if in_scan { self.picked_nodes().len() } else { 1 };
        if let Some(why) = shellmenu::unavailable(picked) {
            crate::state::text(&self.root, "FootLeft", &format!("Windows menu: {why}"));
            return;
        }
        // a network share is shown read only; the Windows menu could change it (delete, rename)
        if sprawl_core::local::lexical(&path).is_err() {
            crate::state::text(&self.root, "FootLeft", "Windows menu: not for network folders, which Sprawl shows read only. Open the folder in Explorer instead.");
            return;
        }
        if let Err(why) = self.admin_allows(&crate::admin::SHELL_MENU) {
            crate::state::text(&self.root, "FootLeft", &format!("Windows menu: {why}"));
            return;
        }
        // the switch itself, checked again inside show() against the elevation it finds there
        let allowed = self.admin_on(&crate::admin::SHELL_MENU);
        // Shift is read where it was before the menu moved to sprawl-shell: as the menu is filled
        match shellmenu::show(self.hwnd, &path, allowed, crate::admin::SHELL_MENU.what, || crate::win32::ctrl_shift_down().1) {
            Ok(Shown::Closed) => {}
            Ok(Shown::Ran(verb)) => {
                let Some(root) = self.tree.as_ref().map(|t| t.path_of(sprawl_core::ROOT)).filter(|_| in_scan) else { return };
                let target = shellmenu::rescan_target(&path, &root);
                let what = if verb.is_empty() { "That".to_string() } else { format!("\u{201c}{verb}\u{201d}") };
                crate::state::text(&self.root, "FootLeft", &format!("{what} ran outside Sprawl's checks; reading {} again...", target.display()));
                // the menu's command may still be working (a copy, a delete with its own progress):
                // read now and once more a little later
                let (tx, rx) = std::sync::mpsc::channel();
                // (rereads still coming from an earlier command or a Search rename are kept: each
                // has its own, and Delete waits until all are done)
                self.shell_rescans.push(rx);
                std::thread::spawn(move || {
                    for wait in [1500, 8000] {
                        std::thread::sleep(std::time::Duration::from_millis(wait));
                        if let Some(now) = read_now(&target) {
                            if tx.send((target.clone(), now)).is_err() {
                                return;
                            }
                        }
                    }
                });
            }
            Err(e) => crate::state::text(&self.root, "FootLeft", &format!("Windows menu: {e}")),
        }
    }

    /// A rescan after the Windows menu, when one has come in. When both reads are done (the
    /// thread has gone) it is over, and Delete, which waits for it, works again.
    pub(crate) fn drain_shell_rescans(&mut self) {
        let got = drain_receivers(&mut self.shell_rescans);
        if !got.is_empty() {
            self.apply_rescans(got);
        }
    }
}

/// What has come in on each receiver; one whose sender has gone (its thread is done) is dropped.
fn drain_receivers<T>(all: &mut Vec<std::sync::mpsc::Receiver<T>>) -> Vec<T> {
    let mut got = Vec::new();
    all.retain(|rx| loop {
        match rx.try_recv() {
            Ok(r) => got.push(r),
            Err(std::sync::mpsc::TryRecvError::Empty) => break true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => break false,
        }
    });
    got
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_second_reread_does_not_replace_the_first() {
        use std::sync::mpsc::channel;
        let (tx1, rx1) = channel();
        let (tx2, rx2) = channel();
        let mut all = vec![rx1, rx2];
        tx1.send(1).unwrap();
        tx2.send(2).unwrap();
        assert_eq!(super::drain_receivers(&mut all), vec![1, 2]);
        assert_eq!(all.len(), 2, "both threads are still running");
        drop(tx1);
        tx2.send(3).unwrap();
        assert_eq!(super::drain_receivers(&mut all), vec![3]);
        assert_eq!(all.len(), 1, "the finished one is dropped, the other is kept");
        drop(tx2);
        assert!(super::drain_receivers(&mut all).is_empty());
        assert!(all.is_empty());
    }
}
