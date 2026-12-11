//! Menu items and buttons, routed here by their x:Name.

use std::collections::HashSet;
use std::path::PathBuf;

use sprawl_core::ROOT;

use crate::bindings::Microsoft::UI::Xaml::Controls::Primitives::Selector;
use crate::bindings::Microsoft::UI::Xaml::Controls::{ColumnDefinition, RowDefinition};
use crate::bindings::Microsoft::UI::Xaml::{FocusState, GridLength, GridUnitType, UIElement, Visibility};
use crate::commands_logic::{self, admin_restart_refusal, requested_scan, ADMIN_ARGS_MAX, ANTIALIAS, SCAN_COMMANDS, SORT_PREFIX, SORT_REVERSE, TOGGLES, UNITS};
use crate::format::{stamp, user_dir};
use crate::state::{find, text, State, Units, View};

/// Kept free inside that for ` --ticks-left <n>`, which is added after the last tick.
const TICKS_LEFT_ROOM: usize = 32;
use crate::state::Source;
use crate::{dialogs, paint, win32};

impl State {
    // ------------------------------------------------------------ commands

    pub(crate) fn set_view(&mut self, v: View) {
        let t0 = std::time::Instant::now();
        self.set_view_inner(v);
        crate::state::timing(&format!("set_view {v:?}"), t0);
    }

    fn set_view_inner(&mut self, v: View) {
        // the picks belong to the list they were made on
        let changed = self.view != v;
        if changed {
            self.cancel_delete_check();
            self.marked.clear();
        }
        self.view = v;
        self.search.tile = None;
        // the welcome page is drawn again for this view on the next frame
        if self.tree.is_none() && self.job.is_none() {
            self.welcome = None;
        }
        let vis = |b: bool| if b { Visibility::Visible } else { Visibility::Collapsed };
        if let Ok(a) = find::<UIElement>(&self.root, "AboutPanel") {
            let _ = a.SetVisibility(vis(v == View::About));
        }
        if let Ok(a) = find::<UIElement>(&self.root, "AdvisorPanel") {
            let _ = a.SetVisibility(vis(v == View::Advisor));
        }
        let table = matches!(v, View::Tree | View::Files | View::Search);
        for (name, on) in [("TreeScroll", table), ("TreeHeader", table), ("SearchBar", v == View::Search), ("SearchMore", false), ("SearchEmpty", false), ("SearchSuggest", false)] {
            if let Ok(e) = find::<UIElement>(&self.root, name) {
                let _ = e.SetVisibility(vis(on));
            }
        }
        self.paint_tabs();
        // left Remembered for the main window: a check its approvals owe runs now
        self.recheck_if_owed();
        // the Advisor and Search take the whole width; the types pane comes back as the user left it
        let types = !matches!(v, View::Advisor | View::Search) && crate::menubar::checked(&self.root, "oTypes").unwrap_or(true);
        // Search has its own box: the Filter box beside it would be a second one
        if let Ok(e) = find::<UIElement>(&self.root, "FilterBox") {
            let _ = e.SetVisibility(vis(v != View::Search));
        }
        if let Ok(e) = find::<UIElement>(&self.root, "TypesPanel") {
            let _ = e.SetVisibility(vis(types));
        }
        if let Ok(c) = find::<ColumnDefinition>(&self.root, "TypesCol") {
            let _ = c.SetWidth(GridLength { Value: if types { 1.0 } else { 0.0 }, GridUnitType: GridUnitType::Star });
        }
        // and the whole height: the map folds away while the Advisor or Cleaners is open
        self.map_room();
        if self.welcome == Some(true) {
            crate::welcome::tree_hint_shown(self, matches!(v, View::Tree | View::Files));
        }
        if table {
            self.refresh_rows();
            if changed {
                // a result list that arrived while another tab was open: picks not on it go
                self.prune_marked();
                self.show_selection();
            }
        }
        if v == View::Advisor {
            self.render_advisor();
        }
        self.map.drawn_once = false;
    }

    /// The map and its bar: shown when the Treemap option is on, folded away while the Advisor
    /// or Cleaners tab is open (their lists take the height).
    pub(crate) fn map_room(&self) {
        let map_on = crate::menubar::checked(&self.root, "oTreemap").unwrap_or(true);
        // in Search the map shows only on request (its Map button): the results take the room
        let room = commands_logic::map_room(self.view == View::Advisor, self.view == View::Search, self.search.map, || self.welcome_page());
        let shown = map_on && room;
        // the bar (the map's modes) stays when only the map is switched off, as before
        for (n, on) in [("MapBorder", shown), ("MapPath", map_on && room), ("MapBar", room)] {
            if let Ok(e) = find::<UIElement>(&self.root, n) {
                let _ = e.SetVisibility(if on { Visibility::Visible } else { Visibility::Collapsed });
            }
        }
        if let Ok(r) = find::<RowDefinition>(&self.root, "MapRow") {
            let share = crate::look::map_share(self.view == View::Search, self.win_h);
            let _ = r.SetHeight(GridLength { Value: if shown { share } else { 0.0 }, GridUnitType: GridUnitType::Star });
        }
    }

    /// The lit tab: Cleaners is the Advisor showing only its Cleaners section.
    pub(crate) fn paint_tabs(&self) {
        let v = self.view;
        let cl = self.cleaners_tab();
        let mut lit = None;
        for (name, me) in [("TabTree", View::Tree), ("TabFiles", View::Files), ("TabSearch", View::Search), ("TabAdvisor", View::Advisor), ("TabCleaners", View::Advisor), ("TabAbout", View::About)] {
            let on = me == v && (me != View::Advisor || (name == "TabCleaners") == cl);
            crate::look::paint_nav(&self.root, name, on);
            if on {
                lit = Some(name);
            }
        }
        // the one line under the row slides to the lit tab
        crate::tabline::select(&self.root, &crate::tabline::MAIN, lit);
        self.tab_counts();
    }

    /// The counts on the Advisor and Cleaners tabs: the findings listed, and the cleaners with
    /// something to clean. Hidden with no report, or nothing to count. The findings are always
    /// the scan's: on the Cleaners tab `advice()` may be that tab's own read of the cleaners'
    /// folders, which has none, and the Advisor count would vanish (shifting the tabs after it).
    pub(crate) fn tab_counts(&self) {
        use crate::bindings::Microsoft::UI::Xaml::{UIElement, Visibility};
        let scan = if self.job.is_some() || self.tree.is_none() { None } else { self.advisor.report.as_ref().filter(|r| r.tree == self.tree_gen) };
        let findings = match scan {
            Some(r) if !self.advisor.running => (0..r.findings.len()).filter(|&i| r.in_findings_list(i) && !r.findings[i].in_active_project()).count(),
            _ => 0,
        };
        let cleaners = match self.advice() {
            Some(r) if !self.advisor.running => self.cleaner_layout(r).iter().filter(|c| c.parts.iter().any(|p| p.bytes(r) > 0)).count(),
            _ => 0,
        };
        for (name, n) in [("TabAdvisorCount", findings), ("TabCleanersCount", cleaners)] {
            crate::state::text(&self.root, &format!("{name}Text"), &n.to_string());
            if let Ok(e) = crate::state::find::<UIElement>(&self.root, name) {
                let _ = e.SetVisibility(if n > 0 { Visibility::Visible } else { Visibility::Collapsed });
            }
        }
    }

    pub(crate) fn selected_path(&self) -> Option<PathBuf> {
        Some(self.tree.as_ref()?.path_of(self.selected?))
    }

    /// The row the row menu is on: the scan's selected row, or in Search the row from another
    /// drive or a saved scan that was right-clicked.
    fn menu_primary_path(&self) -> Option<PathBuf> {
        if self.view == View::Search {
            if let Some((k, id)) = self.search.more.sel {
                if let Some((ix, i)) = self.search.more.item(k, id) {
                    return Some(ix.path_of(i));
                }
            }
        }
        self.selected_path()
    }

    pub(crate) fn command(&mut self, name: &str) {
        // a question is open: menu items and shortcuts behind it don't act (the window close
        // still reaches ask_close, which asks only once)
        if self.dialogs.open() {
            return;
        }
        // dev: each command once in the timing log, for the screenshot runs that drive the menus
        crate::state::timing(&format!("command {name}"), std::time::Instant::now());
        let has_tree = self.tree.is_some();
        match name {
            // while scanning the button is Stop
            "ScanButton" if self.job.is_some() => self.stop_scan(),
            "CoverageDetails" => self.coverage_details(),
            "SearchMapBtn" => {
                self.search.map = !self.search.map;
                self.search.tile = None;
                self.map_room();
            }
            // F5, File > Scan and Scan again on the Scanned line: the folder on screen again (the
            // button scans what the box says)
            s if SCAN_COMMANDS.contains(&s) => {
                let idx = find::<Selector>(&self.root, "DriveBox").and_then(|c| c.SelectedIndex()).unwrap_or(0);
                let current = commands_logic::current_scan(self.tree.as_deref());
                let command = if name == "ScanAgain" { "mScan" } else { name };
                if let Some(path) = requested_scan(command, current, self.drives.get(idx.max(0) as usize)) {
                    self.start_scan(path);
                }
            }
            "mSelectFolder" => {
                if let Some(p) = dialogs::pick_folders(self.hwnd, false).pop() {
                    self.start_scan(p);
                }
            }
            "mSelectMultiple" => {
                let v = dialogs::pick_folders(self.hwnd, true);
                if !v.is_empty() {
                    self.start(Source::Folders(v));
                }
            }
            "mSelectCsv" => {
                if let Some(p) = dialogs::pick_csv(self.hwnd) {
                    self.start(Source::Csv(p));
                }
            }
            "mStop" => self.stop_scan(),
            "mReselectChild" if has_tree => {
                if let Some(c) = self.child_stack.pop().filter(|&c| c < self.tree.as_ref().unwrap().nodes.len()) {
                    self.reveal(c);
                }
            }
            // Options > Sort by: the table on screen, as a click on that header would
            s if s.starts_with(SORT_PREFIX) => {
                let title = commands_logic::sort_title(s);
                let done = if s == SORT_REVERSE { self.sort_reverse() } else { self.sort_by_title(title) };
                if !done {
                    let tab = match self.view {
                        View::Tree => "Tree View",
                        View::Files => "File View",
                        View::Search => "Search",
                        _ => "",
                    };
                    let why = commands_logic::sort_refusal(tab, title);
                    text(&self.root, "FootLeft", &why);
                }
            }
            "mFilter" => {
                if let Ok(b) = find::<UIElement>(&self.root, "FilterBox") {
                    let _ = b.Focus(FocusState::Programmatic);
                }
            }
            "mWizard" => {
                self.wizard_all = false;
                self.wizard_open();
            }
            "mSettings" => self.settings_open(),
            "mAbout" => self.command("TabAbout"),
            "mUpdate" => self.update_check(true),
            "UpdateNow" | "UpdateLater" | "UpdateSkip" => self.update_command(name),
            "DeleteStop" => {
                self.cancel_delete_check();
                if let Some(stop) = &self.advisor.delete_stop {
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                    text(&self.root, "DeleteTitle", if self.advisor.wiping.is_some() { "Stopping cipher..." } else { "Stopping after the item it is on..." });
                }
            }
            "mShortcuts" => {
                let body = crate::ui::shortcuts_xaml();
                self.tell_rich("Keyboard shortcuts", body);
            }
            "ModeHist" | "mHistory" => self.hist_toggle(),
            "mTweaks" | "MapTweaks" => {
                self.settings_open_at("map");
            }
            "mAdmin" if admin_restart_refusal(self.advisor.cleanup.running().is_some(), self.advisor.deleting.is_some(), self.advisor.uncompress.is_some(), self.advisor.wiping.is_some()).is_some() => {
                let why = admin_restart_refusal(self.advisor.cleanup.running().is_some(), self.advisor.deleting.is_some(), self.advisor.uncompress.is_some(), self.advisor.wiping.is_some()).unwrap_or_default();
                text(&self.root, "FootLeft", why);
            }
            "mAdmin" => {
                // each root the scan really had: a scan of several folders is named after the
                // literal "Multiple", which the new copy would then try to scan (Fable P3-9)
                let roots: Vec<PathBuf> = match self.coverage.as_ref() {
                    Some(c) if !c.roots.is_empty() => c.roots.clone(),
                    _ => self
                        .tree
                        .as_ref()
                        .filter(|t| t.method != sprawl_core::ScanMethod::Csv && t.nodes[ROOT].name != sprawl_core::MULTIPLE)
                        .map(|t| vec![t.root_path.clone()])
                        .unwrap_or_default(),
                };
                let mut arg = roots.iter().map(|r| dialogs::quote(r)).collect::<Vec<_>>().join(" ");
                // Windows stops at 32,767 characters, and over that ShellExecuteW fails and
                // nothing at all happens. The folders themselves are the scan: too many of them
                // is said, never quietly dropped.
                if arg.len() > ADMIN_ARGS_MAX {
                    text(&self.root, "FootLeft", "This scan has too many folders to hand to a new copy. Scan fewer at once, or start Sprawl as administrator yourself.");
                    return;
                }
                // from the Advisor: the new copy opens it again with the same ticks. Those that
                // don't fit are counted and said there instead.
                if self.view == View::Advisor && !arg.is_empty() {
                    arg += " --advisor";
                    let ticked = self.advisor.cleanup.ticked();
                    let room = ADMIN_ARGS_MAX - TICKS_LEFT_ROOM;
                    let mut carried = 0;
                    for k in ticked.iter().take(500) {
                        let one = format!(" --tick {}", dialogs::quote(std::path::Path::new(k.as_str())));
                        if arg.len() + one.len() > room {
                            break;
                        }
                        arg += &one;
                        carried += 1;
                    }
                    let left = ticked.len() - carried;
                    if left > 0 {
                        arg += &format!(" {} {left}", crate::TICKS_LEFT_ARG);
                    }
                }
                if sprawl_core::is_elevated() {
                    text(&self.root, "FootLeft", "Sprawl is already running as administrator.");
                } else if !sprawl_install::machine::may_elevate() {
                    self.offer_all_users();
                } else if dialogs::restart_elevated(self.hwnd, &arg) {
                    std::process::exit(0);
                } else {
                    text(&self.root, "FootLeft", "Sprawl didn't restart as administrator.");
                }
            }
            "oExplorer" => {
                let on = crate::menubar::checked(&self.root, name).unwrap_or(false);
                let msg = match (dialogs::set_explorer_menu(on), on) {
                    (true, true) => "Added \"Scan with Sprawl\" to the right-click menu of folders and drives.",
                    (true, false) => "Removed \"Scan with Sprawl\" from Explorer.",
                    (false, _) => "Couldn't change Explorer's menu.",
                };
                text(&self.root, "FootLeft", msg);
            }
            "oAlwaysAdmin" => {}
            "mNewInstance" => {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).spawn();
                }
            }
            "mReset" if has_tree => {
                self.expanded = HashSet::from([ROOT]);
                self.refresh_rows();
                // Tree View: picks folded away are picks no more (Del and the count go by rows)
                if self.view == View::Tree {
                    crate::tables::keep_picks_on_rows(&mut self.marked, &self.rows);
                    self.show_selection();
                }
            }
            "mExpandAll" if has_tree => {
                let t = self.tree.as_ref().unwrap();
                commands_logic::expand_all(t, self.selected, &mut self.expanded);
                self.refresh_rows();
            }
            "mParent" if has_tree => {
                if let Some(p) = self.selected.and_then(|s| self.tree.as_ref().unwrap().nodes[s].parent) {
                    if let Some(s) = self.selected {
                        self.child_stack.push(s);
                    }
                    self.reveal(p);
                }
            }
            "mZoomIn" if has_tree => {
                let t = self.tree.as_ref().unwrap();
                self.map_root = commands_logic::map_folder(t, self.selected.unwrap_or(ROOT));
                self.render_map();
            }
            "mZoomOut" if has_tree => {
                if let Some(p) = self.tree.as_ref().unwrap().nodes[self.map_root].parent {
                    self.map_root = p;
                    self.render_map();
                }
            }
            "mSavePng" if has_tree => {
                // The next frame is read back from the GPU and written as a PNG.
                self.map.capture = Some(user_dir("Pictures").join(format!("Sprawl treemap {}.png", stamp())));
            }
            "mOpen" => {
                // in Search: every picked result opens (a file with its program, a folder in
                // Explorer), up to a limit: each starts a program or a window
                // (counted before any path is built: Ctrl+A may have picked a million rows)
                let count = self.menu_target_count();
                let paths = if self.view == View::Search && !crate::search::can_open(count) { Vec::new() } else { self.menu_paths() };
                if self.view == View::Search && !crate::search::can_open(count) {
                    text(&self.root, "SearchInfo", &commands_logic::open_limit_note(count, crate::search::MAX_OPEN));
                } else if self.view == View::Search {
                    for p in paths {
                        self.search_open(&p);
                    }
                } else if let Some(p) = paths.first() {
                    let _ = std::process::Command::new("explorer.exe").arg(p).spawn();
                }
            }
            "mInTree" if self.view == View::Search => {
                if let Some(n) = self.selected {
                    self.search_reveal(n);
                }
            }
            "mMapHere" if has_tree => {
                if let Some(n) = self.selected {
                    let t = self.tree.as_ref().unwrap();
                    self.map_root = commands_logic::map_folder(t, n);
                    self.render_map();
                }
            }
            "mExplore" => {
                // every picked result: one folder's files together in one window, one window for
                // each folder; up to the same limit, since each is a window of its own
                // far too many to look at one by one: refused before any path is built or the disk read
                let count = self.menu_target_count();
                if count > sprawl_shell::search_logic::MAX_EXPLORE_PICKS {
                    text(&self.root, "SearchInfo", &commands_logic::explore_picks_limit_note(count, crate::search::MAX_OPEN));
                    return;
                }
                let picked = self.menu_paths();
                // a result that is gone (a saved scan's, or deleted since) shows its nearest folder
                let (paths, gone, nowhere) = crate::search::nearest_existing(&picked, |p| p.exists());
                let windows = crate::win32::reveal_windows(&paths, crate::search::MAX_OPEN);
                if !crate::search::can_open(windows) {
                    text(&self.root, "SearchInfo", &commands_logic::explore_folders_limit_note(picked.len(), crate::search::MAX_OPEN));
                    return;
                }
                if paths.len() > 1 {
                    crate::win32::reveal_all(&paths, crate::search::MAX_OPEN);
                } else if let Some(p) = paths.first() {
                    crate::win32::reveal(p);
                }
                if self.view == View::Search && (gone > 0 || nowhere > 0) {
                    text(&self.root, "SearchInfo", &crate::search::gone_note(picked.len(), gone, nowhere));
                }
            }
            "mScanHere" => {
                if let Some(p) = self.menu_primary_path() {
                    let folder = if p.is_dir() { p } else { p.parent().map(|d| d.to_path_buf()).unwrap_or(p) };
                    if folder.exists() {
                        self.set_view(View::Tree);
                        self.start_scan(folder);
                    } else {
                        text(&self.root, "SearchInfo", "That folder is gone.");
                    }
                }
            }
            "mCmd" => {
                if let Some(mut p) = self.menu_primary_path() {
                    if !p.is_dir() {
                        p.pop();
                    }
                    use std::os::windows::process::CommandExt;
                    let _ = std::process::Command::new("cmd.exe").arg("/K").current_dir(p).creation_flags(0x10).spawn();
                }
            }
            "mCopyPath" => {
                // in Search: every picked row, in the order shown, up to a limit (counted before
                // any path is built: Ctrl+A may have picked millions of rows)
                let count = self.menu_target_count();
                if !crate::search::can_copy(count) {
                    text(&self.root, "SearchInfo", &commands_logic::copy_limit_note(count, crate::search::MAX_COPY));
                    return;
                }
                let paths = self.menu_paths();
                if paths.len() > 1 {
                    let all = commands_logic::copy_paths(&paths);
                    win32::copy_text(self.hwnd, &all.join("\r\n"));
                    text(&self.root, "SearchInfo", &commands_logic::paths_copied_note(all.len()));
                } else if let Some(p) = paths.first() {
                    win32::copy_text(self.hwnd, &p.display().to_string());
                }
            }
            "mCopyInfo" if has_tree => {
                let t = self.tree.as_ref().unwrap();
                let s = commands_logic::copy_info(t, self.rows.iter().filter(|r| self.scan_row(r)).map(|r| r.0), |n| self.size(n));
                win32::copy_text(self.hwnd, &s);
                text(&self.root, "FootLeft", "Copied the visible rows to the clipboard");
            }
            // only from the tables: the Advisor removes things only through its own review
            "mShell" => {
                if self.view == View::Search && self.search.more.sel.is_some() {
                    if let Some((k, id)) = self.search.more.sel {
                        self.more_command('W', k, id);
                    }
                } else if let Some(p) = self.selected_path() {
                    self.shell_menu(p, true);
                }
            }
            "mDelete" | "mDeleteForever" if matches!(self.view, View::Tree | View::Files | View::Search) => self.delete(name == "mDeleteForever"),
            "mDelete" | "mDeleteForever" => text(&self.root, "FootLeft", "Delete works in Tree View, File View and Search (on rows of this scan)"),
            "mOverwrite" => self.overwrite_ask(),
            "mWipeFree" => self.wipe_free_ask(),
            "mExportCsv" if has_tree => {
                // WizTree's format, so the file loads back here or in WizTree.
                let path = user_dir("Documents").join(format!("Sprawl export {}.csv", stamp()));
                let res = std::fs::File::create(&path).and_then(|f| {
                    let mut w = std::io::BufWriter::new(f);
                    sprawl_core::export_csv(self.tree.as_ref().unwrap(), &mut w)?;
                    std::io::Write::flush(&mut w)
                });
                let msg = commands_logic::save_result(&path, res);
                text(&self.root, "FootLeft", &msg);
            }
            "mExportTypes" if has_tree => {
                let msg = commands_logic::save_types(&user_dir("Documents"), &stamp(), &self.exts);
                text(&self.root, "FootLeft", &msg);
            }
            "mExit" => {
                if self.advisor.cleanup.running().is_some() || self.advisor.deleting.is_some() {
                    return self.ask_close();
                }
                self.exit_now();
            }
            "uDyn" | "uB" | "uKB" | "uMB" | "uGB" | "uTB" => {
                self.units = match name {
                    "uB" => Units::Bytes,
                    "uKB" => Units::KB,
                    "uMB" => Units::MB,
                    "uGB" => Units::GB,
                    "uTB" => Units::TB,
                    _ => Units::Dynamic,
                };
                if has_tree {
                    self.refresh_rows();
                    self.refresh_exts();
                    let p = self.tree.as_ref().unwrap().root_path.clone();
                    self.update_header(&p);
                }
            }
            "oHeader" | "oTypes" | "oTreemap" => {
                let on = crate::menubar::checked(&self.root, name).unwrap_or(true);
                let vis = if on { Visibility::Visible } else { Visibility::Collapsed };
                if name == "oTreemap" && !on {
                    // a tile right-clicked on the map goes with the map
                    self.search.tile = None;
                }
                match name {
                    "oHeader" => {
                        if let Ok(e) = find::<UIElement>(&self.root, "Header") {
                            let _ = e.SetVisibility(vis);
                        }
                    }
                    "oTypes" => {
                        // not beside the Advisor or Search (they take the width): it shows when the tree does
                        let on = on && !matches!(self.view, View::Advisor | View::Search);
                        let vis = if on { Visibility::Visible } else { Visibility::Collapsed };
                        if let Ok(e) = find::<UIElement>(&self.root, "TypesPanel") {
                            let _ = e.SetVisibility(vis);
                        }
                        if let Ok(c) = find::<ColumnDefinition>(&self.root, "TypesCol") {
                            let _ = c.SetWidth(GridLength { Value: if on { 1.0 } else { 0.0 }, GridUnitType: GridUnitType::Star });
                        }
                    }
                    _ => self.map_room(),
                }
            }
            "oAlloc" | "oCushion" | "oNames" | "oTilt" | "oFree" | "oMirror" => {
                let on = crate::menubar::checked(&self.root, name).unwrap_or(true);
                match name {
                    "oAlloc" => self.map.by_alloc = on,
                    "oFree" => self.map.show_free = on,
                    "oMirror" => {
                        self.map.mirror = on;
                        self.map.scene.mirror = on;
                    }
                    "oCushion" => self.map.scene.cushion = if on { self.map.cushion_strength } else { 0.0 },
                    "oNames" => self.map.show_labels = on,
                    _ => self.map.scene.tilt_on = on,
                }
                self.render_map();
            }
            a if ANTIALIAS.contains(&a) => {
                self.map.aa = commands_logic::antialias_samples(name);
                if let Some(g) = &mut self.map.gpu {
                    if let Err(e) = g.set_samples(self.map.aa) {
                        eprintln!("antialiasing: {e}");
                    }
                }
                self.render_map();
                self.settings.set("aa", name);
                self.persist_settings();
            }
            "oPulses" => {
                self.pulses_on = crate::menubar::checked(&self.root, name).unwrap_or(true);
                self.watch();
            }
            v if v.starts_with("View") && crate::views::ALL.iter().any(|a| a.1 == v) => {
                let k = crate::views::ALL.iter().find(|a| a.1 == v).map(|a| a.0);
                self.set_view_kind(k);
            }
            p if p.starts_with("Paint") && crate::views::PAINTS.iter().any(|a| a.1 == p) => {
                if let Some(x) = crate::views::PAINTS.iter().find(|a| a.1 == p) {
                    self.set_paint(x.0);
                }
            }
            "ViewOnly" => self.views_only_toggle(),
            "SetupYes" | "SetupNo" => {
                if let Ok(e) = find::<UIElement>(&self.root, "SetupOffer") {
                    let _ = e.SetVisibility(crate::bindings::Microsoft::UI::Xaml::Visibility::Collapsed);
                }
                if name == "SetupYes" {
                    self.wizard_all = false;
                    self.wizard_open();
                } else {
                    self.settings.set_bool("wizard_done", true);
                    self.persist_settings();
                    text(&self.root, "FootLeft", "You can set things up any time under Options > Settings.");
                }
            }
            "ModeMap" | "ModeCity" | "ModeGalaxy" => {
                let mode = match name {
                    "ModeCity" => crate::scene::Mode::City,
                    "ModeGalaxy" => crate::scene::Mode::Galaxy,
                    _ => crate::scene::Mode::Map,
                };
                self.set_mode(mode);
                self.settings.set("view", name);
                self.persist_settings();
            }
            "TabTree" => self.set_view(View::Tree),
            "TabFiles" => self.set_view(View::Files),
            "TabSearch" | "mSearch" => self.search_focus(),
            "SearchToFilter" => self.search_to_filter(),
            // the same Delete as the key and the menu (to the Recycle Bin), on the picked results
            "SearchDelete" => self.delete(false),
            d if d.len() == 4 && d.starts_with("SxD") => self.more_drive(d.chars().nth(3).unwrap_or('C')),
            "TabAdvisor" => {
                self.set_cleaners_tab(false);
                self.set_view(View::Advisor);
            }
            "TabCleaners" => {
                self.set_cleaners_tab(true);
                self.set_view(View::Advisor);
                // no scan that covers the cleaners: the tab reads their folders itself
                if self.own_active() && self.advisor.cl.own_reading.is_none() {
                    self.own_on_open();
                    self.render_advisor();
                }
            }
            "TabAbout" => self.set_view(View::About),
            _ => {}
        }
        if TOGGLES.contains(&name) {
            if let Ok(on) = crate::menubar::checked(&self.root, name) {
                self.settings.set_bool(name, on);
                self.persist_settings();
            }
        } else if UNITS.contains(&name) {
            self.settings.set("units", name);
            self.persist_settings();
        }
    }

    // ------------------------------------------------------------ settings

    pub(crate) fn persist_settings(&mut self) {
        if crate::settings::read_only() { return; }
        if let Err(e) = self.settings.save() {
            eprintln!("Couldn't save Settings: {e}");
            text(&self.root, "FootLeft", &format!("Couldn't save Settings: {e}"));
        }
    }

    /// Put the saved options back (at start-up).
    pub(crate) fn apply_settings(&mut self) {
        crate::format::DECIMAL.store(self.settings.bool("decimal") == Some(true), std::sync::atomic::Ordering::Relaxed);
        // Work offline, and the thresholds (each held at its floor and ceiling)
        sprawl_advisor::OFFLINE.store(self.settings.offline(), std::sync::atomic::Ordering::Relaxed);
        if let Some(why) = self.settings.unreadable() {
            text(&self.root, "FootLeft", &format!("Settings couldn't be read ({why}): Sprawl uses its defaults and works offline until settings.ini is put right."));
        }
        // the administrator switches, as their store says now
        self.admin_flags();
        for k in sprawl_advisor::tuning::ALL {
            if let Some(v) = self.settings.num(k.key).filter(|v| v.is_finite() && *v >= 0.0) {
                sprawl_advisor::tuning::set(k, v as u64);
            }
        }
        // "Search every drive when Search opens" (before 0.2.6) became the drives ticked in
        // Settings > Search: on, it ticks every fixed drive not turned off, once
        if !crate::settings::read_only() && self.settings.migrate_search(State::fixed_drives_pub) {
            self.persist_settings();
        }
        let s = &self.settings;
        let lift = s.num("lift").unwrap_or(1.0) as f32;
        let cushion = s.num("cushion").unwrap_or(1.0) as f32;
        let tilt = s.num("tilt").unwrap_or(0.44) as f32;
        // never chosen in Sprawl: Windows' "Animation effects" decides
        let animate = s.bool("animate").unwrap_or_else(crate::win32::animations_on);
        let palette = s.num("palette").unwrap_or(0.0) as usize;
        let units = s.get("units").map(str::to_string);
        let toggles: Vec<(&str, bool)> = TOGGLES.iter().filter_map(|&t| Some((t, s.bool(t)?))).collect();
        self.map.scene.lift_scale = lift;
        self.map.cushion_strength = cushion;
        self.map.scene.cushion = cushion;
        self.map.scene.tilt_amount = tilt;
        self.map.scene.animate = animate;
        paint::set_palette(palette);
        for (t, on) in toggles {
            if let Ok(was) = crate::menubar::checked(&self.root, t) {
                if was != on {
                    let _ = crate::menubar::set_checked(&self.root, t, on);
                    self.command(t);
                }
            }
        }
        if let Some(u) = units.filter(|u| UNITS.contains(&u.as_str())) {
            let _ = crate::menubar::set_checked(&self.root, &u, true);
            self.command(&u);
        }
        if let Some(a) = self.settings.get("aa").map(str::to_string).filter(|a| ANTIALIAS.contains(&a.as_str())) {
            let _ = crate::menubar::set_checked(&self.root, &a, true);
            self.command(&a);
        }
        // only a view name: the settings file must never be able to run another command
        if let Some(v) = self.settings.get("view").filter(|v| matches!(*v, "ModeMap" | "ModeCity" | "ModeGalaxy") || crate::views::ALL.iter().any(|a| a.1 == *v)).map(str::to_string) {
            self.command(&v);
        }
        if let Some(p) = self.settings.get("paint").filter(|p| crate::views::PAINTS.iter().any(|a| a.1 == *p)).map(str::to_string) {
            self.command(&p);
        }
        if crate::menubar::checked(&self.root, "oExplorer").is_ok() {
            dialogs::migrate_explorer_menu();
            let _ = crate::menubar::set_checked(&self.root, "oExplorer", dialogs::explorer_menu_installed());
        }
    }

    pub(crate) fn apply_map_setting(&mut self, name: &str, v: f64) {
        match name {
            "lift" => self.map.scene.lift_scale = (v / 100.0) as f32,
            "cushion" => {
                self.map.cushion_strength = (v / 100.0) as f32;
                let on = crate::menubar::checked(&self.root, "oCushion").unwrap_or(true);
                self.map.scene.cushion = if on { self.map.cushion_strength } else { 0.0 };
            }
            "tilt" => self.map.scene.tilt_amount = (v / 100.0 * 0.8) as f32,
            "animate" => self.map.scene.animate = v > 0.5,
            "palette" => {
                paint::set_palette(v as usize);
                // Colours are baked into the tiles and the tables.
                self.map.scene.clear();
                self.refresh_rows();
                self.refresh_exts();
            }
            _ => return,
        }
        self.render_map();
    }

    /// Why no Delete may start now, if so: another job, a read-only run, a clean-up or other
    /// file operation. Shared by the scan's rows and the Search tab's other-drive rows.
    pub(crate) fn delete_busy_refusal(&self) -> Option<String> {
        if crate::settings::READ_ONLY.load(std::sync::atomic::Ordering::Relaxed) || self.job.is_some()
            || self.advisor.cleanup.running().is_some() || self.advisor.file_op() || self.update.applying
            || self.advisor.reading() || !self.shell_rescans.is_empty() {
            return Some("Deletion waits until scanning, Check again and other file operations finish; screenshot runs cannot delete.".into());
        }
        // one Delete at a time: a hand-picked one may be checking before its question
        if self.advisor.delete_check.is_some() {
            return Some("Sprawl is still checking what is in the last Delete you picked. Wait for its question, or press Esc to cancel it.".into());
        }
        // a dc:/da: search holds each match's folder open while it reads its time
        if self.search.reading_times() {
            return Some("Deletion waits until Search has read the times its dc: or da: word asks for, as it holds those folders open meanwhile.".into());
        }
        None
    }

    /// Why the selected item may not be deleted from here, if it may not: everything on the
    /// never-list refused (Overwrite goes by this).
    pub(crate) fn delete_refusal(&self, n: usize, path: &std::path::Path) -> Option<String> {
        self.delete_refusal_with(n, path, false)
    }

    /// [`State::delete_refusal`]; with `named_ok` (a Delete the user picked by hand from the scan)
    /// what is on the never-list only by its name, outside AppData, is not refused: the question
    /// warns about it instead ([`named_warning`]).
    pub(crate) fn delete_refusal_with(&self, n: usize, path: &std::path::Path, named_ok: bool) -> Option<String> {
        if let Some(why) = self.delete_busy_refusal() {
            return Some(why);
        }
        let t = self.tree.as_ref()?;
        if t.method == sprawl_core::ScanMethod::Csv {
            return Some("This view was loaded from a CSV file, so it may not match the disk. Scan the folder to delete from it.".into());
        }
        if t.nodes[ROOT].name == sprawl_core::MULTIPLE && t.nodes[n].parent == Some(ROOT) {
            return Some("That is one of the scanned folders itself.".into());
        }
        if self.full_tree.is_some() && t.nodes[n].is_dir {
            return Some("A filter is on, so this folder holds more than you can see. Clear the filter to delete a whole folder.".into());
        }
        if let Some(why) = path_refusal_with(path, named_ok) {
            return Some(why);
        }
        let never = sprawl_advisor::safety::Never::default_list();
        let inside = never.hits_inside(t, n).into_iter().map(|(k, p)| (t.path_of(k).display().to_string(), p));
        if let Some((at, p)) = inside.into_iter().find(|(at, _)| !named_ok || never.in_app_data(at)) {
            let app = if named_ok { ", and in AppData, where an app may be using it" } else { "" };
            return Some(format!("This folder holds\n{at}\n\nwhich is protected ({p}{app}). Delete the things around it one by one instead."));
        }
        match std::fs::symlink_metadata(path) {
            Ok(m) if m.is_dir() == t.nodes[n].is_dir => None,
            // a junction or folder link: deleting it removes the link, not what it points to
            Ok(m) if m.file_type().is_symlink() && t.nodes[n].is_reparse_point() => None,
            Ok(_) => Some("It changed since the scan (a file became a folder or the other way round). Scan again first.".into()),
            Err(_) => Some("It's no longer there. Scan again to refresh.".into()),
        }
    }

    /// The picked rows (Ctrl/Shift) as top-most nodes: one inside another goes with it.
    pub(crate) fn picked_nodes(&self) -> Vec<usize> {
        let mut all: std::collections::BTreeSet<usize> = self.marked.clone();
        // only a row the table lists (File View: a file) joins the picks
        all.extend(crate::search::picked_selected(&self.marked, self.selected_listed()));
        self.topmost(all)
    }

    /// Tree View's targets ([`tree_targets`]) as top-most nodes: what Overwrite and delete takes
    /// there, as Delete does.
    pub(crate) fn tree_targets_top(&self) -> Vec<usize> {
        self.topmost(tree_targets(&self.marked, self.selected, self.selected_listed()))
    }

    /// [`State::scan_targets`] as top-most nodes: what Delete, Overwrite and the row menu's count
    /// go by in Search and File View.
    pub(crate) fn scan_targets_top(&self) -> Vec<usize> {
        self.topmost(self.scan_targets().into_iter().collect())
    }

    /// `all` as top-most nodes of this scan (ROOT and numbers past the tree dropped).
    fn topmost(&self, mut all: std::collections::BTreeSet<usize>) -> Vec<usize> {
        let Some(t) = &self.tree else { return Vec::new() };
        all.remove(&ROOT);
        all.iter()
            .copied()
            .filter(|&n| n < t.nodes.len())
            .filter(|&n| {
                let mut p = t.nodes[n].parent;
                while let Some(q) = p {
                    if all.contains(&q) {
                        return false;
                    }
                    p = t.nodes[q].parent;
                }
                true
            })
            .collect()
    }

    pub(crate) fn delete(&mut self, permanent: bool) {
        // Search: rows from other drives or saved scans, deleted by path (search_delete.rs)
        if self.view == View::Search && (self.search.more.sel.is_some() || !self.search.more.picks.is_empty()) {
            return self.delete_more(permanent);
        }
        // Search: only what is listed and picked (or the map's tile the menu was opened on);
        // anything else left in `marked`/`selected` (an earlier list, a folder picked in Tree
        // View, a rescan) is never deleted from here
        // File View goes by the files listed the same way
        if matches!(self.view, View::Search | View::Files) {
            let files = self.view == View::Files;
            let (none, stale) = if files {
                ("Pick the files to delete first (Ctrl+click or Shift+click for several).", "Some of what is picked is not a file in this list, so nothing was deleted. Pick the files to delete again.")
            } else {
                ("Pick the results to delete first (Ctrl+click or Shift+click for several).", "The results changed since they were picked, so nothing was deleted. Pick the ones to delete again.")
            };
            if self.scan_targets().is_empty() {
                self.say_pick(none);
                return;
            }
            if self.scan_picks_hidden() {
                self.say_pick(stale);
                return;
            }
            // exactly the listed targets, whatever a stale `selected` still holds
            let nodes = self.scan_targets_top();
            match nodes.as_slice() {
                [] => self.say_pick(none),
                [n] => self.delete_single(*n, permanent, Picked::ByHand),
                _ => self.delete_nodes(nodes, permanent, Picked::ByHand),
            }
            return;
        }
        if self.marked.len() > 1 || (self.marked.len() == 1 && self.selected.is_some_and(|s| !self.marked.contains(&s))) {
            return self.delete_many(permanent);
        }
        let Some(n) = self.selected.filter(|&n| n != ROOT) else {
            if self.view == View::Search {
                text(&self.root, "SearchInfo", "Pick the results to delete first (Ctrl+click or Shift+click for several).");
            }
            return;
        };
        self.delete_single(n, permanent, Picked::ByHand);
    }

    /// A "pick first" note: in Search its own line, in File View a dialog (it has no such line).
    fn say_pick(&mut self, why: &str) {
        if self.view == View::Search {
            text(&self.root, "SearchInfo", why);
        } else {
            self.tell("Not deleted", why);
        }
    }

    /// Delete one node of the scan: checked, then one confirm naming its path. [`Picked`] says
    /// whether what is protected only by its name is warned about or refused.
    pub(crate) fn delete_single(&mut self, n: usize, permanent: bool, picked: Picked) {
        let by_hand = picked == Picked::ByHand;
        let Some(path) = self.tree.as_ref().filter(|t| n < t.nodes.len()).map(|t| t.path_of(n)) else { return };
        if let Some(why) = self.delete_refusal_with(n, &path, by_hand) {
            self.tell("Not deleted", &why);
            return;
        }
        let (warning, warned, unnamed) = if by_hand { named_warning_left(self.tree.as_ref().unwrap(), &[n], &sprawl_advisor::safety::Never::default_list()) } else { (String::new(), None, Vec::new()) };
        let node = &self.tree.as_ref().unwrap().nodes[n];
        let what = match (node.is_dir, permanent) {
            (true, true) => format!("Delete this folder permanently? It can't be brought back.\n\n{} files in {} folders, {}", node.files, node.folders, self.size(node.size)),
            (true, false) => format!("Move this folder to the Recycle Bin?\n\n{} files in {} folders, {}", node.files, node.folders, self.size(node.size)),
            (false, true) => format!("Delete this file permanently? It can't be brought back.\n\n{}", self.size(node.size)),
            (false, false) => format!("Move this file to the Recycle Bin?\n\n{}", self.size(node.size)),
        };
        let (title, yes) = if permanent { ("Delete permanently?", "Delete for good") } else { ("Move to the Recycle Bin?", "Move to the Recycle Bin") };
        let gen = self.tree_gen;
        let left = left_alone(picked, warned.is_some());
        let text = format!("{what}\n\n{}\n\n{left}", path.display());
        let danger = permanent || warned.is_some();
        let ask = CheckAsk { paths: vec![path.clone()], title, yes, warning, text, danger, warned: warned.clone(), then: Box::new(move |s, mut take| {
            // what the warning didn't name stays, whatever else would grant it
            take.unnamed = unnamed;
            s.delete_one(n, path, permanent, gen, picked, warned, take)
        }) };
        self.ask_after_check(picked, ask);
    }

    /// The window's place and size, for next time.
    pub(crate) fn save_window_place(&mut self) {
        if let Some(p) = win32::window_place(self.hwnd) {
            self.settings.set("window", p);
            self.persist_settings();
        }
    }

    pub(crate) fn exit_now(&mut self) {
        self.save_window_place();
        // "Close anyway" during a clean-up: a copy being replaced by a link has no name of its
        // own for an instant. Let that instant finish, so nothing is left under its
        // .sprawl-original name with nothing to put it back (Fable P3-5).
        sprawl_advisor::clean::wait_for_publish(std::time::Duration::from_secs(2));
        std::process::exit(0);
    }

    /// Closing while a clean-up runs asks first (what is gone stays gone; the rest is left as it
    /// was). Asked once: a second close while the question is open doesn't ask again.
    pub(crate) fn ask_close(&mut self) {
        if self.dialogs.open() {
            return;
        }
        if self.advisor.wiping.is_some() {
            if self.advisor.close_after_wipe { return; }
            self.ask(
                "Close Sprawl?",
                "Windows' cipher is still wiping the drive's free space.\n\nSprawl stops it, then closes. The rest of the free space is not overwritten. A cipher stopped part way can leave its temporary files on the drive (a folder named EFSTMPWP at its top), taking up the free space it had got through: if it does, Sprawl says so before it closes.",
                "Stop and close",
                false,
                |s| {
                    if let Some(stop) = &s.advisor.delete_stop { stop.store(true, std::sync::atomic::Ordering::Relaxed); }
                    s.advisor.close_after_wipe = true;
                    crate::state::text(&s.root, "FootLeft", "Stopping cipher, then closing...");
                },
            );
            return;
        }
        if self.advisor.deleting.is_some() && self.advisor.cleanup.running().is_none() {
            if self.advisor.close_after_delete { return; }
            let (what, stays) = match self.advisor.delete_total.1 {
                DeleteVerb::Overwrite => ("An Overwrite and delete is still running.", "What is already overwritten and deleted stays so; the rest is left as it was."),
                DeleteVerb::Forever => ("A Delete is still running.", "What is already gone stays gone; the rest is left as it was."),
                DeleteVerb::Recycle => ("A Delete is still running.", "What has already gone to the Recycle Bin stays there; the rest is left as it was."),
            };
            self.ask(
                "Close Sprawl?",
                &format!("{what}\n\nSprawl stops it after the item it is on, then closes. {stays}"),
                "Stop and close",
                false,
                |s| {
                    if let Some(stop) = &s.advisor.delete_stop { stop.store(true, std::sync::atomic::Ordering::Relaxed); }
                    s.advisor.close_after_delete = true;
                    crate::state::text(&s.root, "FootLeft", "Stopping the Delete, then closing...");
                },
            );
            return;
        }
        // first: stop after the item in hand (a link half made, a disk mid-shrink, a compress
        // not yet recorded would be left so), then close; asked again, close at once
        if self.advisor.close_after_cleanup {
            self.ask(
                "Close Sprawl now?",
                "The clean-up is still finishing the item it is on. Closing now can leave that item part done (a virtual disk still attached, a file under its .sprawl-original name).",
                "Close anyway",
                true,
                |s| s.exit_now(),
            );
            return;
        }
        self.ask(
            "Close Sprawl?",
            "A clean-up is still running.\n\nSprawl stops it after the item it is on, then closes. What is already deleted stays deleted; the rest is left as it was.",
            "Stop and close",
            false,
            |s| {
                if let Some(r) = s.advisor.cleanup.running_mut() {
                    r.request_stop();
                }
                s.advisor.close_after_cleanup = true;
                crate::state::text(&s.root, "FootLeft", "Stopping the clean-up after this item, then closing...");
            },
        );
    }

    /// Ask about a Delete. Picked by hand, first look (on another thread, "Checking..." on the
    /// Delete's card meanwhile) at what is there now that the Delete would otherwise leave
    /// alone: items new or changed since the scan, items on the Keep list, picked items that
    /// aren't the ones scanned, new or changed items protected by name. They are put at the top
    /// of the question, and a yes takes them too ([`Take`]). Anything else is asked at once and
    /// takes nothing more.
    fn ask_after_check(&mut self, picked: Picked, ask: CheckAsk) {
        if picked == Picked::Strict {
            let text = format!("{}{}", ask.warning, ask.text);
            let then = ask.then;
            self.ask(ask.title, &text, ask.yes, ask.danger, move |s| then(s, Take::default()));
            return;
        }
        self.start_check(ask, None);
    }

    /// Run the check for `ask`; `prior` is what an earlier check of it found (the question was
    /// open a long time: see [`State::delete_question`]).
    fn start_check(&mut self, ask: CheckAsk, prior: Option<sprawl_advisor::clean::Surprises>) {
        self.cancel_delete_check();
        let spare = sprawl_advisor::clean::Spare {
            since: Some(self.active_began()),
            keep: self.advisor.memory.kept_paths(),
            seen: self.active_tree().map(sprawl_advisor::clean::seen_in),
            warned: ask.warned.clone(),
            take_new: false,
            take_root_replaced: None,
            asked: None,
            plan_roots: None,
        };
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let (flag, paths) = (stop.clone(), ask.paths.clone());
        // what the question before couldn't read: the check notes which of it it reads itself
        let watch: Vec<PathBuf> = prior.as_ref().map(|p| p.unseen.clone()).unwrap_or_default();
        std::thread::spawn(move || {
            // the Keep list as the Delete's worker reads it (with what another window kept, each
            // entry resolved), so the entries a yes waives are named as the worker names them
            let mut spare = spare;
            let found = sprawl_advisor::memory::refresh_keeps(&mut spare.keep).and_then(|()| sprawl_advisor::clean::surprises_watching(&paths, &spare, 5, &flag, &watch));
            let _ = tx.send(found);
        });
        self.advisor.delete_check = Some(DeleteCheck { rx, stop, gen: self.tree_gen, ask, prior, started: std::time::Instant::now() });
        self.check_card(true);
    }

    /// Stop a running check, if any: nothing is asked or deleted (Esc, Stop, another view).
    pub(crate) fn cancel_delete_check(&mut self) {
        if let Some(c) = self.advisor.delete_check.take() {
            c.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            self.check_card(false);
        }
    }

    /// The Delete's card while a check runs (its Stop cancels the check), or hidden.
    fn check_card(&self, on: bool) {
        use crate::bindings::Microsoft::UI::Xaml::FrameworkElement;
        // the card is a running Delete's or wipe's then
        if self.advisor.deleting.is_some() || self.advisor.wiping.is_some() {
            return;
        }
        let Ok(card) = crate::state::find::<UIElement>(&self.root, "DeleteCard") else { return };
        if !on {
            let _ = card.SetVisibility(Visibility::Collapsed);
            return;
        }
        crate::state::text(&self.root, "DeleteTitle", "Checking what is in there now...");
        crate::state::text(&self.root, "DeleteSub", "Nothing is deleted yet. Stop or Esc cancels.");
        if let Ok(bar) = crate::state::find::<FrameworkElement>(&self.root, "DeleteBar") {
            let _ = bar.SetWidth(0.0);
        }
        let _ = card.SetVisibility(Visibility::Visible);
    }

    /// Each frame: a hand-picked Delete's check, asked about once it is done.
    pub(crate) fn delete_check_poll(&mut self) {
        let Some(c) = &self.advisor.delete_check else { return };
        match c.rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Ok(found) => {
                let c = self.advisor.delete_check.take().unwrap();
                self.check_card(false);
                if c.gen != self.tree_gen {
                    crate::state::text(&self.root, "FootLeft", "The scan changed while Sprawl was checking, so nothing was deleted.");
                    return;
                }
                match after_check(found, c.prior) {
                    AfterCheck::Refused(why) => self.tell("Not deleted", &format!("Sprawl couldn't check what is in there now, so nothing was deleted.\n\n{why}.")),
                    AfterCheck::Go(take) => (c.ask.then)(self, take),
                    AfterCheck::Ask(found) => self.delete_question(c.ask, found, c.started),
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.advisor.delete_check = None;
                self.check_card(false);
                crate::state::text(&self.root, "FootLeft", "Couldn't check what is in there now, so nothing was deleted.");
            }
        }
    }

    /// The question, with what the check found at its top. A yes more than a minute after the
    /// check began (`checked`) checks again first, and asks again if more turned up meanwhile.
    fn delete_question(&mut self, ask: CheckAsk, found: sprawl_advisor::clean::Surprises, checked: std::time::Instant) {
        let extra = surprise_warning(&found);
        let danger = ask.danger || !extra.is_empty();
        let text = format!("{extra}{}{}", ask.warning, ask.text);
        let (title, yes) = (ask.title, ask.yes);
        self.ask(title, &text, yes, danger, move |s| {
            // counted from when the check began: what it saw is that old
            if checked.elapsed() > std::time::Duration::from_secs(60) {
                s.start_check(ask, Some(found));
            } else {
                (ask.then)(s, take_of(&found));
            }
        });
    }

    /// The scan the question was about is still the one on screen, with `n` still at `path`.
    /// Anything else (a rescan, a filter, another delete while the question was open) and
    /// nothing is deleted.
    pub(crate) fn still_same(&self, gen: u64, n: usize, path: &std::path::Path) -> bool {
        self.tree_gen == gen && self.tree.as_ref().is_some_and(|t| n < t.nodes.len() && n != ROOT && t.path_of(n) == path)
    }

    /// "Yes" to deleting `n`: checked again, then deleted.
    fn delete_one(&mut self, n: usize, path: std::path::PathBuf, permanent: bool, gen: u64, picked: Picked, warned: Warned, take: Take) {
        let by_hand = picked == Picked::ByHand;
        if !self.still_same(gen, n, &path) {
            self.tell("Not deleted", &format!("The scan changed while the question was open, so nothing was deleted.\n\n{}", path.display()));
            return;
        }
        if let Some(why) = self.delete_refusal_with(n, &path, by_hand) {
            self.tell("Not deleted", &why);
            return;
        }
        self.manual_delete_paths(vec![path], permanent, warned, take);
    }

    /// Delete with several rows picked: every one is checked first, then one confirm for all.
    fn delete_many(&mut self, permanent: bool) {
        let nodes = self.picked_nodes();
        self.delete_nodes(nodes, permanent, Picked::ByHand);
    }

    /// Several nodes of the scan; [`Picked`] as in [`State::delete_single`].
    fn delete_nodes(&mut self, nodes: Vec<usize>, permanent: bool, picked_by: Picked) {
        let by_hand = picked_by == Picked::ByHand;
        let Some(t) = self.tree.clone() else { return };
        if nodes.is_empty() {
            return;
        }
        for &n in &nodes {
            let path = t.path_of(n);
            if let Some(why) = self.delete_refusal_with(n, &path, by_hand) {
                self.tell("Not deleted", &format!("{why}\n\n{}\n\nNothing was deleted.", path.display()));
                return;
            }
        }
        let total: u64 = nodes.iter().map(|&n| t.nodes[n].size).sum();
        let list: String = nodes.iter().take(12).map(|&n| format!("{}\n", t.path_of(n).display())).collect();
        let more = if nodes.len() > 12 { format!("...and {} more\n", nodes.len() - 12) } else { String::new() };
        let what = if permanent {
            format!("Delete these {} items permanently? They can't be brought back.\n\n{}", nodes.len(), self.size(total))
        } else {
            format!("Move these {} items to the Recycle Bin?\n\n{}", nodes.len(), self.size(total))
        };
        let (title, yes) = if permanent { ("Delete permanently?", "Delete for good") } else { ("Move to the Recycle Bin?", "Move to the Recycle Bin") };
        let gen = self.tree_gen;
        let picked: Vec<(usize, std::path::PathBuf)> = nodes.iter().map(|&n| (n, t.path_of(n))).collect();
        let (warning, warned, unnamed) = if by_hand { named_warning_left(&t, &nodes, &sprawl_advisor::safety::Never::default_list()) } else { (String::new(), None, Vec::new()) };
        let text = format!("{what}\n\n{list}{more}\n{}", left_alone(picked_by, warned.is_some()));
        let danger = permanent || warned.is_some();
        let paths: Vec<PathBuf> = picked.iter().map(|(_, p)| p.clone()).collect();
        let ask = CheckAsk { paths, title, yes, warning, text, danger, warned: warned.clone(), then: Box::new(move |s, mut take| {
            // what the warning didn't name stays, whatever else would grant it
            take.unnamed = unnamed;
            s.delete_many_now(picked, permanent, gen, picked_by, warned, take)
        }) };
        self.ask_after_check(picked_by, ask);
    }

    /// "Yes" to deleting several: every one checked again (the same scan, each still where it
    /// was, each still allowed) before any goes, then deleted.
    fn delete_many_now(&mut self, picked: Vec<(usize, std::path::PathBuf)>, permanent: bool, gen: u64, picked_by: Picked, warned: Warned, take: Take) {
        let by_hand = picked_by == Picked::ByHand;
        for (n, path) in &picked {
            if !self.still_same(gen, *n, path) {
                self.tell("Not deleted", "The scan changed while the question was open, so nothing was deleted.");
                return;
            }
            if let Some(why) = self.delete_refusal_with(*n, path, by_hand) {
                self.tell("Not deleted", &format!("{why}\n\n{}\n\nNothing was deleted.", path.display()));
                return;
            }
        }
        self.manual_delete_paths(picked.into_iter().map(|(_, p)| p).collect(), permanent, warned, take);
    }

    /// Tree deletion uses the same handle-based walker as clean-up. It never asks the shell
    /// to recursively remove a stale pathname, and it always rescans partial outcomes. It runs
    /// on its own thread (1.0 ran it on the window's, which froze on a big folder).
    fn manual_delete_paths(&mut self, paths: Vec<PathBuf>, permanent: bool, warned: Warned, take: Take) {
        // what the scan says they hold, for the card's bar
        let total: u64 = self.active_tree().map_or(0, |t| paths.iter().filter_map(|p| sprawl_advisor::find_path(&t, p)).map(|n| t.nodes[n].size).sum());
        let basis = DeleteBasis {
            since: self.active_began(),
            seen: self.active_tree().map(sprawl_advisor::clean::seen_in),
            total,
            precheck: None,
            more: false,
            warned,
            take,
        };
        self.manual_delete_with(paths, permanent, basis);
    }

    /// [`State::manual_delete_paths`] on a given footing. The Search tab's rows from other
    /// drives and saved scans have no scan node: they come with `since` (when their fresh
    /// check began, so anything created or changed after it stays), no `seen`, and a
    /// `precheck` the worker runs on each path immediately before that item goes.
    pub(crate) fn manual_delete_with(&mut self, paths: Vec<PathBuf>, permanent: bool, basis: DeleteBasis) {
        use sprawl_advisor::clean::{self, Action, Spare};
        if self.advisor.deleting.is_some() { return; }
        // what was kept and skipped when the user said yes; each item adds what is kept and
        // skipped by then (a folder skipped in Settings meanwhile is never deleted)
        let confirmed = self.advisor.memory.kept_paths();
        let skipped_at_confirmation = sprawl_advisor::exclusions::configured();
        let DeleteBasis { since, seen, total, precheck, more, warned, take } = basis;
        // what the question listed by name goes too
        let warned = if take.warn_more.is_empty() { warned } else { Some(sprawl_advisor::clean::warned_set(warned.iter().flat_map(|w| w.iter().cloned()).chain(take.warn_more.iter().cloned()))) };
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.advisor.delete_stop = Some(stop.clone());
        let at = std::time::Instant::now();
        self.own_deletes.extend(paths.iter().map(|p| (p.to_string_lossy().trim_end_matches(std::path::MAIN_SEPARATOR).to_lowercase(), at)));
        self.marked.clear();
        let (tx, rx) = std::sync::mpsc::channel();
        self.advisor.deleting = Some(rx);
        self.advisor.delete_total = (total, if permanent { DeleteVerb::Forever } else { DeleteVerb::Recycle }, paths.len());
        crate::state::text(&self.root, "FootLeft", if permanent { "Deleting..." } else { "Moving to the Recycle Bin..." });
        self.delete_card(Some(0));
        std::thread::spawn(move || {
            let (mut results, mut notes) = (Vec::new(), Vec::new());
            let (mut before, mut last) = (0u64, std::time::Instant::now());
            // every Keep seen during this Delete keeps counting, even if a later read of the
            // list no longer has it
            let mut kept_seen = confirmed;
            let mut touched: Vec<PathBuf> = Vec::new();
            let (mut took_new, mut unasked, mut unasked_paths, mut untracked) = (0u64, 0u64, Vec::new(), false);
            let mut ctx = sprawl_advisor::clean::RunCtx::hand_picked();
            // what the question listed, to tell apart what appears after it
            let asked = take.asked.as_ref().filter(|_| take.new).map(|a| std::sync::Arc::new(sprawl_advisor::clean::Asked::new(a.iter().cloned(), take.kept.clone())));
            for path in paths {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    notes.push(format!("{}: not deleted, the Delete was stopped", path.display()));
                    continue;
                }
                let skipped = sprawl_advisor::exclusions::configured();
                if sprawl_advisor::exclusions::intersects(&path, &skipped) {
                    notes.push(format!("{}: not deleted, it contains or is inside a folder now skipped in Settings > Scanning", path.display()));
                    continue;
                }
                // a Keep added after the confirmation must still count: when the list can't be
                // read now, nothing more is deleted (an empty list would mean "nothing kept")
                if let Err(e) = sprawl_advisor::memory::refresh_keeps(&mut kept_seen) {
                    notes.push(format!("{}: not deleted, {e}", path.display()));
                    continue;
                }
                // Keeps the user was shown and went past go; one added since still keeps
                let mut keep = keeps_after(&kept_seen, &take);
                keep.extend(skipped);
                keep.extend(skipped_at_confirmation.iter().cloned());
                // the last look at this very item, immediately before it goes (Search rows
                // from other drives: still there, same kind, no link, not protected, a file
                // still the size and date the result showed)
                if let Some(why) = precheck.as_ref().and_then(|check| check(&path)) {
                    notes.push(format!("{}: not deleted, {why}", path.display()));
                    continue;
                }
                let take_root_replaced = replaced_root(&take, &path);
                let spare = Spare { since: Some(since), keep, seen: seen.clone(), warned: warned.clone(), take_new: take.new, take_root_replaced, asked: asked.clone(), plan_roots: None };
                let mut bin = (!permanent).then(|| sprawl_advisor::recycle::bin_for(&path));
                let outcome = clean::run_ctx(&path, &Action::Remove, &spare, bin.as_mut(), &stop, &mut ctx, &mut |n| {
                    if last.elapsed().as_millis() >= 200 {
                        last = std::time::Instant::now();
                        let _ = tx.send(DelMsg::Progress(before + n));
                    }
                });
                before += outcome.freed + outcome.recycled;
                notes.extend(outcome.problems.iter().cloned());
                if let Some(keep) = &outcome.first_kept_path {
                    if take.unseen.contains(keep) {
                        notes.push(format!("{} couldn't be read when Sprawl checked before asking, so it was left as it is.", keep.display()));
                    } else {
                        notes.push(spared_path_note(keep, &kept_seen));
                    }
                }
                took_new += outcome.took_new;
                unasked += outcome.unasked;
                untracked |= outcome.untracked;
                unasked_paths.extend(outcome.unasked_paths.iter().cloned());
                if let Some(why) = left_note(&outcome) {
                    notes.push(format!("{}: {why}", path.display()));
                }
                if more {
                    // not in the scan on screen: nothing to read back into it
                    touched.push(path);
                } else if let Some(now) = crate::shellmenu::read_now(&path) { results.push((path, now)); }
                else { notes.push(format!("{} could not be read again; scan again to refresh it", path.display())); }
            }
            if more {
                let _ = tx.send(DelMsg::Touched(touched));
            }
            if took_new > 0 {
                unasked_paths.truncate(10);
                let _ = tx.send(DelMsg::TookNew(took_new, Late { count: unasked, paths: unasked_paths, untracked }));
            }
            let _ = tx.send(DelMsg::Done(results, notes, Vec::new()));
        });
    }

    /// Each frame: a Delete from the tree running on its own thread.
    pub(crate) fn delete_poll(&mut self) {
        let Some(rx) = &self.advisor.deleting else { return };
        let mut msgs = Vec::new();
        let gone = loop {
            match rx.try_recv() {
                Ok(m) => msgs.push(m),
                Err(std::sync::mpsc::TryRecvError::Empty) => break false,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break true,
            }
        };
        let mut finished = false;
        for m in msgs {
            match m {
                DelMsg::Progress(bytes) => {
                    let verb = match self.advisor.delete_total.1 {
                        DeleteVerb::Recycle => "Moving to the Recycle Bin",
                        DeleteVerb::Forever => "Deleting",
                        DeleteVerb::Overwrite => "Overwriting and deleting",
                    };
                    crate::state::text(&self.root, "FootLeft", &format!("{verb}... {} so far", self.size(bytes)));
                    self.delete_card(Some(bytes));
                }
                DelMsg::Touched(paths) => self.more_forget_deleted(&paths),
                DelMsg::TookNew(n, late) => {
                    self.advisor.delete_took_new += n;
                    self.advisor.delete_took_late = late;
                }
                DelMsg::Done(results, notes, damaged) => {
                    finished = true;
                    self.delete_card(None);
                    self.advisor.deleting = None;
                    self.advisor.delete_stop = None;
                    if self.advisor.close_after_delete { return self.exit_now(); }
                    let took = std::mem::take(&mut self.advisor.delete_took_new);
                    let late = late_text(&std::mem::take(&mut self.advisor.delete_took_late));
                    let foot = if took > 0 { format!("Done. {} also went: created or changed after the scan.", items(took)) } else { String::new() };
                    crate::state::text(&self.root, "FootLeft", &foot);
                    self.apply_rescans(results);
                    // files that took some of the overwrite are the first thing to say, and the
                    // list is never cut: each one is a file the user must know about
                    if !damaged.is_empty() {
                        let mut body = damaged.join("\n");
                        if !notes.is_empty() {
                            body.push_str("\n\nLeft as they were:\n");
                            body.push_str(&notes_text(notes));
                        }
                        self.tell("Some files were damaged", &body);
                    } else if !notes.is_empty() {
                        let body = if late.is_empty() { notes_text(notes) } else { format!("{}\n\n{late}", notes_text(notes)) };
                        self.tell("Some items were left alone", &body);
                    } else if !late.is_empty() {
                        self.tell("Deleted, with items that appeared meanwhile", &late);
                    }
                }
            }
        }
        if gone && !finished {
            self.delete_card(None);
            self.advisor.deleting = None;
            self.advisor.delete_stop = None;
            if self.advisor.close_after_delete { return self.exit_now(); }
            crate::state::text(&self.root, "FootLeft", "The delete stopped unexpectedly. Scan again to see what is there now.");
        }
    }
}

impl State {
    /// The Delete's card over the window: shown with `Some(bytes done)`, hidden with None.
    /// It doesn't block anything: the tree can be used meanwhile.
    pub(crate) fn delete_card(&self, done: Option<u64>) {
        use crate::bindings::Microsoft::UI::Xaml::FrameworkElement;
        let Ok(card) = crate::state::find::<UIElement>(&self.root, "DeleteCard") else { return };
        let Some(done) = done else {
            let _ = card.SetVisibility(Visibility::Collapsed);
            return;
        };
        let (total, kind, count) = self.advisor.delete_total;
        let verb = match kind {
            DeleteVerb::Recycle => "Moving to the Recycle Bin",
            DeleteVerb::Forever => "Deleting",
            DeleteVerb::Overwrite => "Overwriting and deleting",
        };
        let what = if count == 1 { "1 item".to_string() } else { format!("{count} items") };
        let stopping = self.advisor.delete_stop.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed));
        if !stopping {
            crate::state::text(&self.root, "DeleteTitle", &format!("{verb} {what}..."));
        }
        let sub = if total > 0 {
            format!("{} of {} ({}%)", self.size(done.min(total)), self.size(total), (done.min(total) as u128 * 100 / total as u128))
        } else {
            format!("{} so far", self.size(done))
        };
        crate::state::text(&self.root, "DeleteSub", &sub);
        if let Ok(bar) = crate::state::find::<FrameworkElement>(&self.root, "DeleteBar") {
            let share = if total > 0 { done.min(total) as f64 / total as f64 } else { 0.0 };
            let _ = bar.SetWidth(372.0 * share);
        }
        let _ = card.SetVisibility(Visibility::Visible);
    }
}

/// What a Delete leaves alone because of when and what the scan (or fresh check) saw, and what
/// it runs just before each item. See [`State::manual_delete_with`].
pub(crate) struct DeleteBasis {
    /// Anything created or changed after this stays.
    pub since: std::time::SystemTime,
    /// What the scan saw at a path (None: nothing is known).
    pub seen: Option<sprawl_advisor::clean::Seen>,
    /// What the items hold, for the card's bar.
    pub total: u64,
    /// Run in the worker immediately before each item: `Some(why)` leaves that item alone.
    pub precheck: Option<std::sync::Arc<dyn Fn(&std::path::Path) -> Option<String> + Send + Sync>>,
    /// Rows from other drives or saved scans: the paths are reported with `DelMsg::Touched`
    /// instead of being read back into the scan on screen.
    pub more: bool,
    /// A Delete picked by hand from the scan, confirmed past a warning: the items the warning
    /// named go too ([`sprawl_advisor::clean::Spare::warned`]). None for the Advisor and for
    /// Search's rows from other drives and saved scans.
    pub warned: Warned,
    /// A Delete picked by hand and confirmed past [`surprise_warning`]: what goes too.
    pub take: Take,
}

/// What a hand-picked Delete takes that a Delete otherwise leaves alone, once the user said yes
/// knowing it: anything new or changed since the scan inside the picked items (`new`, see
/// [`sprawl_advisor::clean::Spare::take_new`]), the kept items listed (`kept`) and the Keep
/// entries the check found covering or inside them (`waived`: those entries, and no Keep added
/// since), the picked items that aren't the ones scanned (`replaced`), and the
/// name-protected items the check found besides those the warning named (`warn_more`).
/// `asked`: every new item the check counted, to tell later which went without being in the
/// question (None: too many to keep). `unseen`: what the check couldn't open or list whole,
/// which the Delete leaves as it is ([`keeps_after`]). `keeps_unshown`: the Keep entries past
/// those the question listed, which the Delete keeps whatever the Keep list says by then
/// ([`keeps_after`]). Nothing for every other Delete.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Take {
    pub new: bool,
    pub kept: Vec<PathBuf>,
    pub waived: Vec<PathBuf>,
    pub replaced: Vec<sprawl_advisor::clean::Replaced>,
    pub warn_more: Vec<PathBuf>,
    pub asked: Option<Vec<PathBuf>>,
    pub unseen: Vec<PathBuf>,
    pub keeps_unshown: Vec<PathBuf>,
    /// The name-protected items the warning didn't name ([`named_warning_left`]): kept by the
    /// Delete ([`keeps_after`]), whatever else would grant them.
    pub unnamed: Vec<PathBuf>,
    /// The changed name-protected items the question said stay ([`Surprises::named_more`]):
    /// kept by the Delete ([`keeps_after`]), above any grant made at the scan or before.
    ///
    /// [`Surprises::named_more`]: sprawl_advisor::clean::Surprises::named_more
    pub named_more: Vec<PathBuf>,
}

/// What a hand-picked Delete's question is made of, kept while its check runs.
pub(crate) struct CheckAsk {
    pub paths: Vec<PathBuf>,
    pub title: &'static str,
    pub yes: &'static str,
    /// The name-protected warning ([`named_warning`]), and the rest of the question.
    pub warning: String,
    pub text: String,
    pub danger: bool,
    pub warned: Warned,
    pub then: Box<dyn FnOnce(&mut State, Take)>,
}

/// A hand-picked Delete's look at what is there now, before its question (see
/// [`State::ask_after_check`]): for the scan `gen`; `prior` what an earlier look found.
pub(crate) struct DeleteCheck {
    /// What the check found, or why it couldn't look.
    pub rx: std::sync::mpsc::Receiver<Result<sprawl_advisor::clean::Surprises, String>>,
    pub stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub gen: u64,
    pub ask: CheckAsk,
    pub prior: Option<sprawl_advisor::clean::Surprises>,
    /// When the check began (see [`State::delete_question`]).
    pub started: std::time::Instant,
}

/// What a yes to the question built from `found` takes: exactly what that question shows (the
/// Keep entries it lists, every one, are what it waives; what it names as readable now is
/// all it releases, the rest of what an earlier question promised staying in `unseen`). The one
/// place a [`Take`] that takes anything is made.
fn take_of(found: &sprawl_advisor::clean::Surprises) -> Take {
    Take { new: true, kept: found.kept_all.clone(), waived: found.keeps.clone(), replaced: found.replaced.clone(), warn_more: found.warn_more.clone(), asked: found.all_new.clone(), unseen: found.unseen.clone(), keeps_unshown: found.keeps_unshown.clone(), unnamed: Vec::new(), named_more: found.named_more.clone() }
}

/// What follows a hand-picked Delete's check.
enum AfterCheck {
    /// It couldn't look (see [`sprawl_advisor::clean::surprises`]): nothing is deleted, and
    /// the user is told why.
    Refused(String),
    /// The question, with what it found.
    Ask(sprawl_advisor::clean::Surprises),
    /// A re-check found nothing the question didn't say: the yes stands, taking this.
    Go(Take),
}

/// What follows the check that found `found`; `prior` is what the question already said, for
/// a re-check after a yes. A refusal stops the Delete, first check or re-check alike: a yes
/// takes new items the question didn't list, so it is never built from a check that didn't look.
fn after_check(found: Result<sprawl_advisor::clean::Surprises, String>, prior: Option<sprawl_advisor::clean::Surprises>) -> AfterCheck {
    let mut found = match found {
        Ok(f) => f,
        Err(why) => return AfterCheck::Refused(why),
    };
    let Some(prior) = prior else { return AfterCheck::Ask(found) };
    // what the question said it would leave (`prior.unseen`) stays left until a question that
    // names it as readable is answered yes. Readable means this check opened or listed that
    // very path (`found.readable`), never that it didn't come up: one it didn't reach (inside a
    // folder kept or unreadable now) stays promised. A re-check that reads some asks again,
    // naming them (`readable_now`, up to RELEASES_SHOWN; the rest stay promised, and the
    // question says so); a re-check that sees what the question saw doesn't ask again.
    use sprawl_advisor::clean::RELEASES_SHOWN;
    // every promise is carried by its exact path: one found unseen again under another spelling
    // doesn't stand in for it; read is a grant: the very path, exactly as the question had it,
    // or it stays promised
    let now: std::collections::HashSet<&std::path::Path> = found.unseen.iter().map(PathBuf::as_path).collect();
    let read: std::collections::HashSet<&std::path::Path> = found.readable.iter().map(PathBuf::as_path).collect();
    let (mut named, mut more, mut still) = (Vec::new(), 0u64, Vec::new());
    for p in &prior.unseen {
        if now.contains(p.as_path()) {
            continue;
        }
        let read_now = read.contains(p.as_path());
        if read_now && named.len() < RELEASES_SHOWN {
            named.push(p.clone());
        } else {
            more += u64::from(read_now);
            still.push(p.clone());
        }
    }
    found.unseen.extend(still);
    (found.readable_now, found.readable_more) = (named, more);
    // the Keep entries an earlier question promised not to go past stay promised, whatever the
    // list says now (another window may have taken one off it), until a question that names
    // one is answered yes
    let carried: Vec<PathBuf> = prior.keeps_unshown.iter().filter(|k| !found.keeps_unshown.contains(k) && !found.keeps.contains(k)).cloned().collect();
    found.keeps_unshown.extend(carried);
    found.keeps_more = found.keeps_unshown.len() as u64;
    // so do the changed name-protected items an earlier question said stay, unless this one
    // names them
    let carried: Vec<PathBuf> = prior.named_more.iter().filter(|p| !found.named_more.contains(p) && !found.named.contains(p)).cloned().collect();
    found.named_count += carried.len() as u64;
    found.named_more.extend(carried);
    // asked again only when there is more than the question said; the yes stands then, and
    // takes what that question showed
    if found.readable_now.is_empty() && !found_more(&prior, &found) {
        AfterCheck::Go(take_of(&prior))
    } else {
        AfterCheck::Ask(found)
    }
}

/// A later check found something the earlier question didn't say. When either found too many
/// items to compare by path, it counts as more: the question is asked again.
///
/// Paths are compared exactly: `a` found after the question named `A` is something the
/// question didn't say (another item, in a case-sensitive folder), so it asks again.
fn found_more(before: &sprawl_advisor::clean::Surprises, now: &sprawl_advisor::clean::Surprises) -> bool {
    let (Some(a), Some(b)) = (&before.all_new, &now.all_new) else { return true };
    fn set(v: &[PathBuf]) -> std::collections::HashSet<&std::path::Path> {
        v.iter().map(PathBuf::as_path).collect()
    }
    let more = |was: &std::collections::HashSet<&std::path::Path>, is: &[PathBuf]| is.iter().any(|p| !was.contains(p.as_path()));
    more(&set(a), b)
        || more(&set(&before.kept_all), &now.kept_all)
        || more(&set(&before.keeps), &now.keeps)
        || now.keeps_more > before.keeps_more
        || now.replaced.iter().any(|r| !before.replaced.contains(r))
        || more(&set(&before.warn_more), &now.warn_more)
        || more(&set(&before.unseen), &now.unseen)
}

/// The item the question said is at `path` instead of the one scanned, which a yes takes there
/// (its id and volume, which the walker matches too): only for the very path the question
/// named, exactly. Another spelling (`a` for `A`) isn't it, even a hard link to the same file.
fn replaced_root(take: &Take, path: &std::path::Path) -> Option<(u64, Option<u64>)> {
    take.replaced.iter().find(|r| r.path == path).map(|r| (r.id, r.volume))
}

/// The Keep list for a Delete that took `take`: the entries the question went past
/// (`take.waived`, the check's own entries, matched exactly as the question showed them: an
/// entry that differs even in case keeps, as a case-sensitive folder would need) are dropped;
/// every other keeps, one added after the question too, even where it covers an
/// item the question listed. What the check couldn't see keeps too: a yes takes new items, and
/// the question couldn't list any in there. So do the Keep entries past those the question
/// listed (`take.keeps_unshown`), even if another window has taken one off the list since.
pub(crate) fn keeps_after(kept: &[PathBuf], take: &Take) -> Vec<PathBuf> {
    // a grant: exact, never folded
    let waived: std::collections::HashSet<&std::path::Path> = take.waived.iter().map(PathBuf::as_path).collect();
    let mut out: Vec<PathBuf> = kept.iter().filter(|k| !waived.contains(k.as_path())).cloned().collect();
    out.extend(take.unseen.iter().cloned());
    out.extend(take.keeps_unshown.iter().cloned());
    out.extend(take.unnamed.iter().cloned());
    out.extend(take.named_more.iter().cloned());
    out
}

/// New items a hand-picked Delete took that its question didn't list: how many, the first ten,
/// and whether some couldn't be told apart (the check found too many to remember).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Late {
    pub count: u64,
    pub paths: Vec<PathBuf>,
    pub untracked: bool,
}

/// What the end of a Delete says about [`Late`] items; empty when there are none.
fn late_text(l: &Late) -> String {
    let mut out = String::new();
    if l.count > 0 {
        out.push_str("These appeared after Sprawl checked, so the question didn't list them. They were deleted too:\n");
        out.push_str(&few_of(&l.paths, l.count, 10));
    }
    if l.untracked {
        if !out.is_empty() { out.push('\n'); }
        out.push_str("More items appeared than Sprawl could track, so it can't say which of those deleted were in the question.\n");
    }
    out
}

/// How a Delete of the scan's nodes came about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Picked {
    /// The user picked it by hand in Tree, File View or Search (the scan's own rows): what is
    /// protected only by its name, outside AppData, is warned about rather than refused.
    ByHand,
    /// Anything else (the Advisor's suggestion): everything on the never-list is refused.
    Strict,
}

/// See [`DeleteBasis::warned`].
pub(crate) type Warned = Option<std::sync::Arc<Vec<PathBuf>>>;

/// What a Delete from the tree does, for the card's words.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum DeleteVerb {
    #[default]
    Recycle,
    Forever,
    /// Overwrite each file once, then delete it (F9).
    Overwrite,
}

/// From the thread of a Delete: bytes so far, then each path as it is now.
pub(crate) enum DelMsg {
    Progress(u64),
    /// A Delete of Search rows from other drives or saved scans (there is no scan tree to read
    /// the paths back into): the paths it went through, to see which are gone.
    Touched(Vec<PathBuf>),
    /// Items new or changed since the scan that went with a hand-picked Delete, and those of
    /// them its question didn't list.
    TookNew(u64, Late),
    Done(Vec<(PathBuf, Option<sprawl_core::Tree>)>, Vec<String>, Vec<String>),
}

/// What a card says about the items left alone: the first twelve, and how many more there were.
fn notes_text(notes: Vec<String>) -> String {
    let shown: Vec<String> = notes.iter().take(12).cloned().collect();
    let more = notes.len().saturating_sub(shown.len());
    let mut text = shown.join("\n");
    if more > 0 {
        text.push_str(&format!("\n...and {more} more"));
    }
    text
}

/// "1 item", "3 items".
fn items(n: u64) -> String {
    if n == 1 { "1 item".into() } else { format!("{n} items") }
}

/// The question's last line: what the Delete still leaves alone.
fn left_alone(picked: Picked, warned: bool) -> &'static str {
    match (picked, warned) {
        (Picked::ByHand, _) => "Files another program has open, and protected places such as Windows' own folders, are left alone; every file is checked just before it changes.",
        (Picked::Strict, true) => "New and kept items are left alone; every file is checked just before it changes.",
        (Picked::Strict, false) => "New, kept and protected items are left alone; every file is checked just before it changes.",
    }
}

/// Up to five paths, then how many more.
fn few(paths: &[PathBuf], count: u64) -> String {
    few_of(paths, count, 5)
}

/// Up to `at_most` paths, then how many more of `count`.
fn few_of(paths: &[PathBuf], count: u64, at_most: usize) -> String {
    let mut s: String = paths.iter().take(at_most).map(|p| format!("{}\n", p.display())).collect();
    let shown = paths.len().min(at_most) as u64;
    if count > shown {
        s.push_str(&format!("...and {} more\n", count - shown));
    }
    s
}

/// The top of a hand-picked Delete's question when it would otherwise skip something: what is
/// new or changed since the scan, and what is on the Keep list, said plainly with the paths.
/// Empty when there is neither.
pub(crate) fn surprise_warning(s: &sprawl_advisor::clean::Surprises) -> String {
    let mut out = String::new();
    for r in &s.replaced {
        out.push_str(&format!("This is not the folder that was scanned: another disk or folder is at {} now. Sizes shown are from the scan, not what is there. Everything in it will be deleted. Scan again first if you're not sure.\n\n", r.path.display()));
    }
    if s.new_count > 0 {
        let (were, they) = if s.new_count == 1 { ("was", "It'll") } else { ("were", "They'll") };
        out.push_str(&format!("{} in here {were} created or changed after the scan, so not in what you see (a build or an app is probably still writing here). {they} be deleted too:\n{}\n", items(s.new_count), few(&s.new, s.new_count)));
    }
    if s.kept_count > 0 && s.keeps_unshown.is_empty() {
        let (is, they) = if s.kept_count == 1 { ("is", "It'll") } else { ("are", "They'll") };
        out.push_str(&format!("{} in here {is} on your Keep list, which Sprawl normally leaves alone. {they} be deleted too:\n{}\n", items(s.kept_count), few(&s.kept, s.kept_count)));
    } else if s.kept_count > 0 {
        // Keep entries past those listed aren't gone past: what they cover (or hold) stays, so
        // only the rest is said to go
        let covered = |k: &PathBuf| s.keeps_unshown.iter().any(|u| sprawl_advisor::clean::path_within(k, u) || sprawl_advisor::clean::path_within(u, k));
        let going: Vec<PathBuf> = s.kept_all.iter().filter(|k| !covered(k)).cloned().collect();
        let n = going.len() as u64;
        if n > 0 {
            let (is, they) = if n == 1 { ("is", "It'll") } else { ("are", "They'll") };
            out.push_str(&format!("{} in here {is} on your Keep list, which Sprawl normally leaves alone. {they} be deleted too:\n{}\n", items(n), few(&going, n)));
        }
        let stay = s.kept_count.saturating_sub(n);
        if stay > 0 {
            let (stays, them) = if stay == 1 { ("stays", "it") } else { ("stay", "them") };
            out.push_str(&format!("{} on your Keep list in here {stays}, whole or in part: Keep entries this question doesn't list cover {them}.\n\n", items(stay)));
        }
    }
    // every Keep entry a yes goes past, by name: a yes waives these and no others
    if !s.keeps.is_empty() {
        let (one, these) = if s.keeps.len() == 1 { ("This entry", "it") } else { ("These entries", "them") };
        out.push_str(&format!("{one} of your Keep list would be gone past for this Delete (the list itself keeps {these}):\n{}", few_of(&s.keeps, s.keeps.len() as u64, s.keeps.len())));
        if s.keeps_more > 0 {
            out.push_str(&format!("{} more {} of your Keep list in here aren't gone past: what they keep stays.\n", s.keeps_more, if s.keeps_more == 1 { "entry" } else { "entries" }));
        }
        out.push('\n');
    }
    if !s.unseen.is_empty() {
        let n = s.unseen.len() as u64;
        let (they, it) = if n == 1 { ("it", "It") } else { ("them", "They") };
        out.push_str(&format!("{} in here couldn't be read, so Sprawl can't say what is in {they}. {it} will be left as {}:\n{}\n", items(n), if n == 1 { "it is" } else { "they are" }, few(&s.unseen, n)));
    }
    if !s.readable_now.is_empty() {
        let n = s.readable_now.len() as u64;
        let (they, them, it) = if n == 1 { ("it was", "it", "It'll") } else { ("they were", "them", "They'll") };
        out.push_str(&format!("{} in here couldn't be read when Sprawl asked before, so {they} to be left. Sprawl can read {them} now. {it} be deleted too:\n{}", items(n), few_of(&s.readable_now, n, s.readable_now.len())));
        if s.readable_more > 0 {
            out.push_str(&format!("{} more that couldn't be read before can be now, but aren't named here, so they're still left as they are.\n", items(s.readable_more)));
        }
        out.push('\n');
    }
    if s.named_count > 0 {
        // only those named go; the rest stay protected, and the question says so
        let n = s.named.len() as u64;
        let (were, they) = if n == 1 { ("was", "It'll") } else { ("were", "They'll") };
        out.push_str(&format!("{} in here {were} changed after the scan, and {} protected by name (a password vault, saved passwords, mail, a disk image and the like). {they} be deleted too:\n{}", items(n), if n == 1 { "is" } else { "are" }, few_of(&s.named, n, s.named.len())));
        let more = s.named_count.saturating_sub(n);
        if more > 0 {
            out.push_str(&format!("{} more like these {}: Sprawl leaves {} alone.\n", items(more), if more == 1 { "stays" } else { "stay" }, if more == 1 { "it" } else { "them" }));
        }
        out.push('\n');
    }
    out
}

/// Why a Delete left part of an item, in plain words; None when nothing was left that way
/// (problems such as a file in use come with their own reasons).
fn left_note(o: &sprawl_advisor::clean::Outcome) -> Option<String> {
    let mut parts = Vec::new();
    if o.kept_new > 0 {
        parts.push(format!("{} created or changed after the scan (scan again to see them)", items(o.kept_new)));
    }
    if o.kept_chosen > 0 {
        parts.push(format!("{} on your Keep list or in a folder skipped in Settings", items(o.kept_chosen)));
    }
    if o.kept_protected > 0 {
        parts.push(format!("{} Sprawl protects (passwords, mail, disk images and the like)", items(o.kept_protected)));
    }
    (!parts.is_empty()).then(|| format!("left alone: {}", parts.join("; ")))
}

/// The delete and overwrite workers put Keeps and scan exclusions in the same Spare.
pub(crate) fn spared_path_note(path: &std::path::Path, kept: &[PathBuf]) -> String {
    if kept.iter().any(|k| k == path) {
        format!("{}.", sprawl_advisor::memory::keep_reason(path))
    } else {
        format!("{} is skipped in Settings > Scanning > Folders to skip.", path.display())
    }
}

/// Why `path` may not be deleted whatever it is: inside a folder skipped in Settings >
/// Scanning, written in a way Sprawl won't touch, or on the never-list (or above an entry of
/// it). The one list every Delete goes by: the scan's rows, and the Search tab's other-drive
/// rows at the question and again in the worker just before each item.
pub(crate) fn path_refusal(path: &std::path::Path) -> Option<String> {
    path_refusal_with(path, false)
}

/// [`path_refusal`]; with `named_ok` (a Delete picked by hand from the scan, which warns instead)
/// an entry that only names an item found anywhere ([`sprawl_advisor::safety::found_by_name`])
/// doesn't refuse, unless the path is in AppData ([`sprawl_advisor::safety::Never::place_hit`]).
pub(crate) fn path_refusal_with(path: &std::path::Path, named_ok: bool) -> Option<String> {
    path_refusal_by(path, sprawl_advisor::exclusions::configured, |s| {
        let never = sprawl_advisor::safety::Never::default_list();
        if !never.complete() { return Err(()); }
        Ok(if named_ok { never.place_hit(s) } else { never.hit(s) }.map(str::to_owned))
    })
}

pub(crate) fn path_refusal_by(
    path: &std::path::Path,
    exclusions: impl FnOnce() -> Vec<std::path::PathBuf>,
    protected: impl FnOnce(&str) -> Result<Option<String>, ()>,
) -> Option<String> {
    if sprawl_advisor::exclusions::intersects(path, &exclusions()) {
        return Some("This path contains or is inside a folder excluded in Settings > Scanning.".into());
    }
    let s = path.display().to_string();
    let bad_seg = s.split('\\').skip(1).any(|g| g == "." || g == ".." || g.ends_with('.') || g.ends_with(' '));
    if !path.is_absolute() || s.contains(['*', '?']) || bad_seg {
        return Some(format!("Sprawl won't delete a path written like this:\n{s}"));
    }
    match protected(&s) {
        Err(()) => Some("Sprawl couldn't work out where Windows keeps its own folders, so it won't delete anything.".into()),
        Ok(Some(p)) => Some(format!("{s}\n\nis protected (it matches {p}). Deleting it could break Windows, an app or your profile.")),
        Ok(None) => None,
    }
}
/// How many name-protected items a Delete's warning names one by one ([`named_warning`]).
pub(crate) const NAMED_SHOWN: usize = 20;

/// The warning put at the top of a hand-picked Delete's question when what goes is, or holds,
/// items on the never-list only by their name: up to [`NAMED_SHOWN`] (path and entry), then how
/// many more stay; and exactly the items it names, for the worker ([`DeleteBasis::warned`]).
/// Every item it doesn't name stays protected: so one that holds an unnamed one, or lies inside
/// one, isn't named either (it would take it, or never be reached). Empty and None when there
/// are none.
pub(crate) fn named_warning(t: &sprawl_core::Tree, nodes: &[usize], never: &sprawl_advisor::safety::Never) -> (String, Warned) {
    let (w, warned, _) = named_warning_left(t, nodes, never);
    (w, warned)
}

/// [`named_warning`], and the name-protected items it didn't name: what the Delete keeps
/// whatever else would grant them ([`Take::unnamed`]).
pub(crate) fn named_warning_left(t: &sprawl_core::Tree, nodes: &[usize], never: &sprawl_advisor::safety::Never) -> (String, Warned, Vec<PathBuf>) {
    let mut hits: Vec<(String, String)> = Vec::new();
    for &n in nodes {
        let path = t.path_of(n).display().to_string();
        if let Some(p) = never.all_hits(&path).into_iter().find(|h| sprawl_advisor::safety::found_by_name(h)) {
            hits.push((path, p.to_string()));
        }
        hits.extend(never.hits_inside(t, n).into_iter().map(|(k, p)| (t.path_of(k).display().to_string(), p.to_string())));
    }
    if hits.is_empty() {
        return (String::new(), None, Vec::new());
    }
    hits.sort();
    hits.dedup();
    // the first ones are named; one that holds an item not named, or lies inside one, isn't
    // named either, until none does: what the worker may take is exactly what is named
    let mut shown: Vec<(String, String)> = hits.iter().take(NAMED_SHOWN).cloned().collect();
    let mut left: Vec<PathBuf> = hits.iter().skip(NAMED_SHOWN).map(|(at, _)| PathBuf::from(at)).collect();
    loop {
        let (keep, out): (Vec<_>, Vec<_>) = shown.into_iter().partition(|(at, _)| {
            let at = std::path::Path::new(at);
            !left.iter().any(|o| sprawl_advisor::clean::within_ascii(o, at) || sprawl_advisor::clean::within_ascii(at, o))
        });
        shown = keep;
        if out.is_empty() {
            break;
        }
        left.extend(out.into_iter().map(|(at, _)| PathBuf::from(at)));
    }
    let warned = sprawl_advisor::clean::warned_set(shown.iter().map(|(at, _)| PathBuf::from(at)));
    let list: String = shown.iter().map(|(at, p)| format!("{at}  ({p})\n")).collect();
    let more = match left.len() {
        0 => String::new(),
        1 => "...and 1 more like these, which stays: Sprawl leaves it, and what is in it, alone\n".to_string(),
        n => format!("...and {n} more like these, which stay: Sprawl leaves them, and what is in them, alone\n"),
    };
    (format!("Careful: this looks like saved passwords, cookies, site storage, chat data, a password vault, mail, a wallet or a disk image:\n{list}{more}\nGo ahead only if you don't need it (a test or leftover browser profile, say). Sprawl would normally leave these alone.\n\n"), Some(warned), left)
}

/// Take node `n` out of the tree after it was deleted: its totals come off every parent and the
/// whole branch is emptied so file-type totals forget it.
fn detach(t: &mut sprawl_core::Tree, n: usize, mut alloc: Option<&mut Vec<u64>>) {
    let (size, files, folders, is_dir) = (t.nodes[n].size, t.nodes[n].files, t.nodes[n].folders, t.nodes[n].is_dir);
    let own_alloc = alloc.as_ref().map_or(t.nodes[n].allocated, |a| a[n]);
    let parent = t.nodes[n].parent;
    if let Some(p) = parent {
        t.nodes[p].children.retain(|&c| c != n);
    }
    let mut p = parent;
    while let Some(i) = p {
        let node = &mut t.nodes[i];
        node.size = node.size.saturating_sub(size);
        node.files = node.files.saturating_sub(files);
        node.folders = node.folders.saturating_sub(folders + u64::from(is_dir));
        node.allocated = node.allocated.saturating_sub(own_alloc);
        if let Some(a) = alloc.as_deref_mut() {
            a[i] = a[i].saturating_sub(own_alloc);
        }
        p = node.parent;
    }
    let mut stack = vec![n];
    while let Some(i) = stack.pop() {
        stack.extend(t.nodes[i].children.clone());
        t.nodes[i].is_dir = true;
        t.nodes[i].size = 0;
        t.nodes[i].allocated = 0;
        t.nodes[i].children.clear();
        if let Some(a) = alloc.as_deref_mut() {
            a[i] = 0;
        }
    }
}

/// Put `sub` (a fresh scan of node `n`'s path) in place of what the tree had below `n`: the old
/// branch is taken out, the new one added at the end, and the totals of every parent follow.
pub(crate) fn replace_branch(t: &mut sprawl_core::Tree, n: usize, sub: &sprawl_core::Tree, mut alloc: Option<&mut Vec<u64>>) {
    for c in t.nodes[n].children.clone() {
        detach(t, c, alloc.as_deref_mut());
    }
    let new = &sub.nodes[sprawl_core::ROOT];
    // what is left on n now (its own size, for a file) against what the scan found
    let old_alloc = alloc.as_ref().map_or(t.nodes[n].allocated, |a| a[n]);
    let d_size = new.size as i128 - t.nodes[n].size as i128;
    let d_alloc = new.allocated as i128 - old_alloc as i128;
    let d_files = new.files as i128 - t.nodes[n].files as i128;
    let d_folders = new.folders as i128 - t.nodes[n].folders as i128;
    let add = |v: u64, d: i128| (v as i128 + d).max(0) as u64;
    let mut p = Some(n);
    while let Some(i) = p {
        let node = &mut t.nodes[i];
        node.size = add(node.size, d_size);
        node.allocated = add(node.allocated, d_alloc);
        node.files = add(node.files, d_files);
        node.folders = add(node.folders, d_folders);
        if let Some(a) = alloc.as_deref_mut() {
            a[i] = add(a[i], d_alloc);
        }
        p = node.parent;
    }
    t.nodes[n].is_dir = new.is_dir;
    t.nodes[n].modified = new.modified;
    t.nodes[n].attributes = new.attributes;
    // and which file or folder it now is: a folder deleted and made again has a new id, and
    // the stale one would refuse every clean-up here until the next whole scan (Fable core
    // P3-8). An id from a rescan's folder walk and one from an MFT scan are the same number
    // (`Spare::is_new` already compares tree ids against handle ids), so this holds either way.
    t.nodes[n].id = new.id;
    // the scan's nodes after its root, renumbered to follow the tree's own
    let base = t.nodes.len();
    let map = |i: usize| if i == sprawl_core::ROOT { n } else { base + i - 1 };
    for node in &sub.nodes[1..] {
        let mut k = node.clone();
        k.parent = k.parent.map(map);
        k.children = k.children.iter().map(|&c| map(c)).collect();
        if let Some(a) = alloc.as_deref_mut() {
            a.push(k.allocated);
        }
        t.nodes.push(k);
    }
    t.nodes[n].children = new.children.iter().map(|&c| map(c)).collect();
    // the fresh ids are on the volume the rescan found, not the one the old scan was on
    let at = t.path_of(n);
    t.replace_volumes(&at, &sub.volumes);
}

/// In a filtered view, the files below `k` that a fresh scan of it (`sub`) no longer has are
/// taken out, so the rows don't show what a clean-up removed.
fn forget_missing(t: &mut sprawl_core::Tree, k: usize, sub: &sprawl_core::Tree, alloc: &mut Vec<u64>) {
    // every path below the fresh scan's root, relative to it, in lower case
    let mut there = std::collections::HashSet::new();
    let mut stack = vec![(ROOT, String::new())];
    while let Some((i, rel)) = stack.pop() {
        for &c in &sub.nodes[i].children {
            let r = format!("{rel}\\{}", sub.nodes[c].name.to_lowercase());
            stack.push((c, r.clone()));
            there.insert(r);
        }
    }
    let mut gone = Vec::new();
    let mut stack = vec![(k, String::new())];
    while let Some((i, rel)) = stack.pop() {
        for &c in &t.nodes[i].children {
            let r = format!("{rel}\\{}", t.nodes[c].name.to_lowercase());
            if !there.contains(&r) {
                gone.push(c);
            } else {
                stack.push((c, r));
            }
        }
    }
    for g in gone {
        detach(t, g, Some(alloc));
    }
}

/// Still in the tree: every step up is among its parent's children (a detached branch isn't).
/// The selected node after a rescan: in Search and File View one that is gone is dropped (its
/// folder is not a row there, and may be a map tile right-clicked earlier); elsewhere it moves up
/// to its nearest folder still there.
pub(crate) fn selected_after_rescan(view: View, selected: Option<usize>, alive: impl Fn(usize) -> bool, up: impl Fn(usize) -> usize) -> Option<usize> {
    if matches!(view, View::Search | View::Files) {
        selected.filter(|&n| alive(n))
    } else {
        selected.map(up)
    }
}

pub(crate) fn alive(t: &sprawl_core::Tree, mut n: usize) -> bool {
    while let Some(p) = t.nodes.get(n).and_then(|x| x.parent) {
        if !t.nodes[p].children.contains(&n) {
            return false;
        }
        n = p;
    }
    n == sprawl_core::ROOT
}

impl State {
    /// After a clean-up: each path as it is now (a fresh scan of it, or None when it is gone) goes
    /// into the tree, and the tables, the map and the findings follow.
    pub(crate) fn apply_rescans(&mut self, now: Vec<(PathBuf, Option<sprawl_core::Tree>)>) {
        if self.tree.is_none() || now.is_empty() {
            return;
        }
        // the tree is edited in place below: Tree View's rows are put in order again
        self.order_gen += 1;
        let filtered = self.full_tree.is_some();
        let mut changed = false;
        for (path, sub) in &now {
            if let Some(full) = self.full_tree.as_mut().map(std::sync::Arc::make_mut) {
                let alloc = self.full_parts.as_mut().map(|p| &mut p.alloc);
                if let Some(k) = sprawl_advisor::find_path(full, path).filter(|&k| k != ROOT) {
                    changed = true;
                    match sub {
                        Some(s) => replace_branch(full, k, s, alloc),
                        None => detach(full, k, alloc),
                    }
                }
            }
            if filtered {
                // the filtered view on screen loses what is gone at once; it is made again
                // from the full tree below
                let t = std::sync::Arc::make_mut(self.tree.as_mut().unwrap());
                if let Some(k) = sprawl_advisor::find_path(t, path).filter(|&k| k != ROOT) {
                    match sub {
                        None => detach(t, k, Some(&mut self.alloc)),
                        Some(s) => forget_missing(t, k, s, &mut self.alloc),
                    }
                }
                // the filtered view is made again below, and `set_tree` clears the picks then;
                // until it arrives they would be indices of detached nodes (Fable P3-6)
                let live: Vec<usize> = self.marked.iter().copied().filter(|&n| alive(self.tree.as_ref().unwrap(), n)).collect();
                self.marked = live.into_iter().collect();
                continue;
            }
            let t = std::sync::Arc::make_mut(self.tree.as_mut().unwrap());
            if let Some(k) = sprawl_advisor::find_path(t, path) {
                changed = true;
                match sub {
                    Some(s) => replace_branch(t, k, s, Some(&mut self.alloc)),
                    None if k != ROOT => detach(t, k, Some(&mut self.alloc)),
                    None => {}
                }
            }
        }
        if !changed {
            return;
        }
        if filtered {
            // the full tree's parts follow it; the filtered view is made again from it
            if let (Some(full), Some(p)) = (self.full_tree.as_mut().map(std::sync::Arc::make_mut), self.full_parts.as_mut()) {
                p.redo(full);
            }
            self.tree_gen += 1;
            self.files.retain(|&f| !self.tree.as_ref().unwrap().nodes[f].is_dir);
            self.rebuild_exts();
            self.sort_exts();
            self.refresh_rows();
            self.refresh_exts();
            self.render_map();
            self.filter_again(true);
            return;
        }
        self.sort_tree();
        let t = self.tree.as_ref().unwrap();
        // what was selected or zoomed into may be gone: its nearest part still there
        let up = |mut n: usize| {
            while !alive(t, n) {
                n = t.nodes[n].parent.unwrap_or(ROOT);
            }
            n
        };
        // in Search and File View a selected node that is gone is dropped: moved up to its
        // folder it would be a node the list does not show (or the map's tile right-clicked
        // before), and Delete would ask about the whole folder
        self.selected = selected_after_rescan(self.view, self.selected, |n| alive(t, n), up);
        self.map_root = up(self.map_root);
        self.expanded.retain(|&n| alive(t, n));
        // rows picked with Ctrl or Shift are indices too: a detached one would still be
        // counted (0 bytes) and shown in a later Delete (Fable P3-6)
        self.marked.retain(|&n| alive(t, n));
        let files = sprawl_core::largest_files(t, usize::MAX);
        let root = t.path_of(ROOT);
        self.files = files;
        self.tree_gen += 1;
        self.hist_close();
        self.sort_files();
        self.rebuild_exts();
        self.sort_exts();
        self.refresh_rows();
        self.refresh_exts();
        self.render_map();
        self.update_header(&root);
        self.advisor_start();
    }
}

/// Tree View: what Delete and Overwrite and delete act on. With nothing marked, the selected node
/// (a map tile right-clicked among them, whether or not its row is on screen); otherwise the
/// marked rows and the keyboard's row when it is one of them and on screen (`selected_listed`).
pub(crate) fn tree_targets(marked: &std::collections::BTreeSet<usize>, selected: Option<usize>, selected_listed: Option<usize>) -> std::collections::BTreeSet<usize> {
    if marked.is_empty() {
        return selected.into_iter().collect();
    }
    let mut all = marked.clone();
    all.extend(crate::search::picked_selected(marked, selected_listed));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hand-picked Delete on a leftover test browser profile outside AppData (here in the
    /// repository's target folder): warned about (up to twenty items, then how many more stay),
    /// not refused. Overwrite and Search's Delete still refuse; a place on the never-list, and what
    /// is protected by name in AppData, is refused by every Delete.
    #[test]
    fn a_test_profile_is_warned_about_not_refused() {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        let base = repo.join("target").join(format!("sprawl-delete-warn-{}", std::process::id()));
        let never = sprawl_advisor::safety::Never::default_list();
        if never.in_app_data(&base.to_string_lossy()) {
            eprintln!("skipped: the checkout is inside AppData, and this test needs a folder outside it");
            return;
        }
        let _ = std::fs::remove_dir_all(&base);
        let prof = base.join("target").join("work-mux").join("resume-mse-chrome");
        std::fs::create_dir_all(prof.join("Default").join("Network")).unwrap();
        std::fs::write(prof.join("Default").join("Login Data"), b"x").unwrap();
        std::fs::write(prof.join("Default").join("Network").join("Cookies"), b"x").unwrap();
        for i in 0..6 {
            std::fs::write(prof.join(format!("disk{i}.vhdx")), b"x").unwrap();
        }
        let tb = base.join("Thunderbird").join("Profiles");
        std::fs::create_dir_all(&tb).unwrap();
        std::fs::write(tb.join("old.vhdx"), b"x").unwrap();
        std::fs::write(base.join("notes.txt"), b"x").unwrap();
        let tree = sprawl_core::scan(&base, |_| {}).unwrap();
        let n = sprawl_advisor::find_path(&tree, &prof).unwrap();
        // what Overwrite and every clean-up go by still finds it
        assert!(never.hit_inside(&tree, n).is_some());
        // the folder itself is no place on the never-list
        assert!(path_refusal_with(&prof, true).is_none());
        let (w, warned) = named_warning(&tree, &[n], &never);
        assert!(w.starts_with("Careful:") && w.contains("cookies, site storage, chat data"), "{w}");
        assert!(w.contains("Cookies") && w.contains("Login Data") && w.contains("disk5.vhdx") && !w.contains("...and"), "{w}");
        // all eight are named, and each is in the set the worker goes by
        let warned = warned.unwrap();
        assert_eq!(warned.len(), 8);
        let spare = sprawl_advisor::clean::Spare { warned: Some(warned), ..Default::default() };
        assert!(spare.was_warned(&prof.join("disk5.vhdx")) && !spare.was_warned(&prof.join("a-new.vhdx")));
        // one named item picked on its own: refused by the strict check, warned about by the tree's
        let disk = prof.join("disk0.vhdx");
        assert!(path_refusal(&disk).is_some() && path_refusal_with(&disk, true).is_none());
        let d = sprawl_advisor::find_path(&tree, &disk).unwrap();
        assert!(named_warning(&tree, &[d], &never).0.contains(r"?:\**\*.vhdx"));
        // a named folder holding more named items: it and what is inside are listed and counted
        let t = sprawl_advisor::find_path(&tree, &tb).unwrap();
        let (w, warned) = named_warning(&tree, &[t], &never);
        assert!(w.contains(r"?:\**\Thunderbird\Profiles") && w.contains("old.vhdx"), "{w}");
        assert_eq!(warned.unwrap().len(), 2);
        // nothing named: no warning
        let notes = sprawl_advisor::find_path(&tree, &base.join("notes.txt")).unwrap();
        assert_eq!(named_warning(&tree, &[notes], &never), (String::new(), None));
        // a place, or a name in AppData, is refused either way
        for p in [r"C:\Windows\System32", r"C:\Users\sam\AppData\Local\Google\Chrome\User Data\Default\Login Data", r"C:\Users\sam\AppData\Roaming\Telegram Desktop\tdata", r"C:\Users\sam\AppData\Roaming\SomeApp\Network\Cookies", r"C:\Users\sam\AppData\Local\Steam\htmlcache\Default\Login Data"] {
            let p = std::path::Path::new(p);
            assert!(path_refusal(p).is_some() && path_refusal_with(p, true).is_some(), "{}", p.display());
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 10 #5: the worker takes only the name-protected items the warning
    /// names. Past twenty, the rest stay protected and the question says so; a named folder
    /// that holds one not named isn't named either (it would take it), nor what is inside it.
    #[test]
    fn the_worker_takes_only_the_named_items_the_warning_names() {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        let base = repo.join("target").join(format!("sprawl-delete-named-{}", std::process::id()));
        let never = sprawl_advisor::safety::Never::default_list();
        if never.in_app_data(&base.to_string_lossy()) {
            eprintln!("skipped: the checkout is inside AppData, and this test needs a folder outside it");
            return;
        }
        let _ = std::fs::remove_dir_all(&base);
        let many = base.join("many");
        std::fs::create_dir_all(&many).unwrap();
        let disks: Vec<PathBuf> = (0..NAMED_SHOWN + 5).map(|i| many.join(format!("disk{i:02}.vhdx"))).collect();
        for d in &disks {
            std::fs::write(d, b"x").unwrap();
        }
        let tb = base.join("Thunderbird").join("Profiles");
        std::fs::create_dir_all(&tb).unwrap();
        for i in 0..NAMED_SHOWN {
            std::fs::write(tb.join(format!("a{i:02}.vhdx")), b"x").unwrap();
        }
        let tree = sprawl_core::scan(&base, |_| {}).unwrap();
        let n = sprawl_advisor::find_path(&tree, &many).unwrap();
        let (w, warned) = named_warning(&tree, &[n], &never);
        let warned = warned.unwrap();
        assert_eq!(warned.as_slice(), &disks[..NAMED_SHOWN], "exactly the ones named");
        assert!(w.contains("disk19.vhdx") && !w.contains("disk20.vhdx") && w.contains("...and 5 more like these, which stay"), "{w}");
        // the Delete, as its worker goes by the warning: the named ones go, the rest stay
        let spare = sprawl_advisor::clean::Spare { warned: Some(warned), ..Default::default() };
        let o = sprawl_advisor::clean::run(&many, &sprawl_advisor::clean::Action::Remove, &spare, &std::sync::atomic::AtomicBool::new(false), &mut |_| {});
        assert!(disks[..NAMED_SHOWN].iter().all(|d| !d.exists()), "{:?}", o.problems);
        assert!(disks[NAMED_SHOWN..].iter().all(|d| d.exists()), "the ones not named stay");
        // a named folder holding 20 named items: 21 in all, so the folder holds one not named;
        // neither it nor what is inside it is named, and all of it stays
        let t = sprawl_advisor::find_path(&tree, &tb).unwrap();
        let (w, warned) = named_warning(&tree, &[t], &never);
        assert!(warned.unwrap().is_empty() && w.contains("...and 21 more like these, which stay"), "{w}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 12 #2: the live overflow ("N more like these stay") is kept by the
    /// Delete, and carried across a re-ask until a question names it.
    #[test]
    fn the_live_overflow_is_kept_and_carried() {
        use sprawl_advisor::clean::Surprises;
        let six = PathBuf::from(r"D:\x\v5.kdbx");
        let named: Vec<PathBuf> = (0..5).map(|i| PathBuf::from(format!(r"D:\x\v{i}.kdbx"))).collect();
        let q = Surprises { all_new: Some(named.iter().chain([&six]).cloned().collect()), named: named.clone(), named_count: 6, named_more: vec![six.clone()], ..Default::default() };
        assert!(keeps_after(&[], &take_of(&q)).contains(&six));
        // a re-check that no longer finds it changed, and something new: still kept
        let r = Surprises { all_new: Some(named.iter().cloned().chain([PathBuf::from(r"D:\x\new")]).collect()), named: named.clone(), named_count: 5, ..Default::default() };
        match after_check(Ok(r), Some(q)) {
            AfterCheck::Ask(a) => assert!(a.named_more.contains(&six) && keeps_after(&[], &take_of(&a)).contains(&six), "{a:?}"),
            _ => panic!("something new: asked again"),
        }
    }

    /// Astra on PR 27, round 12 #1: picked items the warning didn't name are carried as
    /// explicit keeps. 25 files inside `Thunderbird\Profiles\work`: 20 named, the other five
    /// kept by the Delete whatever the Keep list says.
    #[test]
    fn picked_items_the_warning_did_not_name_are_kept() {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        let base = repo.join("target").join(format!("sprawl-delete-unnamed-{}", std::process::id()));
        let never = sprawl_advisor::safety::Never::default_list();
        if never.in_app_data(&base.to_string_lossy()) {
            eprintln!("skipped: the checkout is inside AppData, and this test needs a folder outside it");
            return;
        }
        let _ = std::fs::remove_dir_all(&base);
        let work = base.join("Portable").join("Thunderbird").join("Profiles").join("work");
        std::fs::create_dir_all(&work).unwrap();
        let files: Vec<PathBuf> = (0..25).map(|i| work.join(format!("note{i:02}.txt"))).collect();
        for f in &files {
            std::fs::write(f, b"x").unwrap();
        }
        let tree = sprawl_core::scan(&base, |_| {}).unwrap();
        let nodes: Vec<usize> = files.iter().map(|f| sprawl_advisor::find_path(&tree, f).unwrap()).collect();
        let (w, warned, unnamed) = named_warning_left(&tree, &nodes, &never);
        assert_eq!(warned.unwrap().as_slice(), &files[..NAMED_SHOWN]);
        assert_eq!(unnamed, files[NAMED_SHOWN..], "{w}");
        let take = Take { unnamed, ..Default::default() };
        let keep = keeps_after(&[], &take);
        assert!(files[NAMED_SHOWN..].iter().all(|f| keep.contains(f)), "kept by the Delete");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Which Deletes may warn instead of refusing: the ones the user picks by hand from the scan
    /// (Tree, File View, Search's rows of the scan, the Search tab's Delete button), not the
    /// Advisor's suggestion, and not Search's rows from other drives or saved scans.
    #[test]
    fn only_hand_picked_deletes_of_the_scan_may_warn() {
        let commands = include_str!("commands.rs");
        let advisor = include_str!("advisor.rs");
        let search_delete = include_str!("search_delete.rs");
        // `room` bytes from `what`, ending on a character boundary
        let after = |src: &'static str, what: &str, room: usize| -> &'static str {
            let at = src.find(what).unwrap_or_else(|| panic!("{what}"));
            let mut end = (at + room).min(src.len());
            while !src.is_char_boundary(end) {
                end += 1;
            }
            &src[at..end]
        };
        // State::delete: File View and Search's scan rows, then Tree's marked rows and its selection
        let delete = after(commands, "pub(crate) fn delete(&mut self, permanent: bool) {", 3000);
        let delete = &delete[..delete.find("fn say_pick").unwrap()];
        assert!(delete.contains("[n] => self.delete_single(*n, permanent, Picked::ByHand)"), "File View and Search, one");
        assert!(delete.contains("_ => self.delete_nodes(nodes, permanent, Picked::ByHand)"), "File View and Search, several");
        assert!(delete.contains("return self.delete_many(permanent);"), "Tree, several");
        assert!(after(commands, "fn delete_many(&mut self, permanent: bool) {", 200).contains("self.delete_nodes(nodes, permanent, Picked::ByHand)"));
        assert!(delete.contains("self.delete_single(n, permanent, Picked::ByHand);"), "Tree, one");
        assert!(after(commands, "\"SearchDelete\" =>", 60).contains("self.delete(false)"), "the Search tab's button");
        // Search's other drives first go by path, strictly
        assert!(delete.contains("return self.delete_more(permanent);"));
        assert!(search_delete.contains("more: true, warned: None }"));
        // the Advisor: strict
        assert!(after(advisor, "\"AdvDelete\" => {", 1500).contains("self.delete_single(n, false, crate::commands::Picked::Strict);"));
        // and nothing else passes ByHand, in any file of the app (tests left out)
        let mut by_hand = 0;
        let mut dirs = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(dir) = dirs.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let src = std::fs::read_to_string(&p).unwrap();
                    let code = src.find("mod tests {").map_or(src.as_str(), |at| &src[..at]);
                    let here = code.matches("Picked::ByHand)").count();
                    assert!(here == 0 || p.ends_with("commands.rs"), "{}", p.display());
                    by_hand += here;
                }
            }
        }
        assert_eq!(by_hand, 4);
    }

    /// picks-19: a map tile whose row is folded away is still what Overwrite and delete asks
    /// about when nothing is marked, as Delete does; with a row marked, only the marked row.
    #[test]
    fn tree_overwrite_takes_the_tile_when_nothing_is_marked() {
        use std::collections::BTreeSet;
        // tile 11 right-clicked: selected, but not a row on screen (selected_listed is None)
        assert_eq!(tree_targets(&BTreeSet::new(), Some(11), None), BTreeSet::from([11]));
        assert_eq!(tree_targets(&BTreeSet::new(), None, None), BTreeSet::new());
        // one row marked, the keyboard elsewhere: only the marked row
        assert_eq!(tree_targets(&BTreeSet::from([4]), Some(11), None), BTreeSet::from([4]));
        assert_eq!(tree_targets(&BTreeSet::from([4]), Some(6), Some(6)), BTreeSet::from([4]));
        // the keyboard's row among the picks joins once
        assert_eq!(tree_targets(&BTreeSet::from([4, 6]), Some(6), Some(6)), BTreeSet::from([4, 6]));
    }

    #[test]
    fn a_selected_node_gone_in_a_rescan_is_dropped_in_file_view() {
        // node 9 (a file) is gone; its folder 4 is still there
        let alive = |n: usize| n != 9;
        let up = |n: usize| if n == 9 { 4 } else { n };
        assert_eq!(selected_after_rescan(View::Files, Some(9), alive, up), None);
        assert_eq!(selected_after_rescan(View::Search, Some(9), alive, up), None);
        assert_eq!(selected_after_rescan(View::Tree, Some(9), alive, up), Some(4));
        assert_eq!(selected_after_rescan(View::Files, Some(3), alive, up), Some(3));
        // lifted to 4 in File View it would equal a tile right-clicked on folder 4 before, and
        // the next Delete would take the whole folder
        let rows = [(9, 0), (3, 0)];
        let none = std::collections::BTreeSet::new();
        assert_eq!(crate::search::scan_targets(&rows, &none, Some(4), Some(4)), [4]);
        assert!(crate::search::scan_targets(&rows, &none, selected_after_rescan(View::Files, Some(9), alive, up), Some(4)).is_empty());
    }

    #[test]
    fn a_filtered_view_forgets_what_a_clean_up_removed() {
        let base = std::env::temp_dir().join(format!("sprawl-forget-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("cache").join("sub")).unwrap();
        // temp_dir() can be an 8.3 short name (as on a runner) while a scan says every folder
        // the long way: look the branch up by the same spelling the scan gave it
        let base = sprawl_core::canonical_root(&base);
        std::fs::write(base.join("cache").join("a.dll"), vec![0u8; 100]).unwrap();
        std::fs::write(base.join("cache").join("sub").join("b.dll"), vec![0u8; 50]).unwrap();
        std::fs::write(base.join("cache").join("sub").join("c.dll"), vec![0u8; 20]).unwrap();
        let full = sprawl_core::scan(&base, |_| {}).unwrap();
        // the view on screen: filtered to *.dll
        let mut shown = sprawl_core::filter_tree(&full, "*.dll");
        let mut alloc: Vec<u64> = shown.nodes.iter().map(|n| n.allocated).collect();
        // the clean-up took b.dll; the folder is scanned again
        std::fs::remove_file(base.join("cache").join("sub").join("b.dll")).unwrap();
        let sub = sprawl_core::scan(&base.join("cache"), |_| {}).unwrap();
        let k = sprawl_advisor::find_path(&shown, &base.join("cache")).unwrap();
        forget_missing(&mut shown, k, &sub, &mut alloc);
        assert!(sprawl_advisor::find_path(&shown, &base.join("cache").join("sub").join("b.dll")).is_none());
        assert!(sprawl_advisor::find_path(&shown, &base.join("cache").join("sub").join("c.dll")).is_some());
        assert!(sprawl_advisor::find_path(&shown, &base.join("cache").join("a.dll")).is_some());
        assert_eq!(shown.nodes[ROOT].size, 120);
        assert_eq!(shown.nodes[ROOT].files, 2);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_branch_is_replaced_and_totals_follow() {
        let base = std::env::temp_dir().join(format!("sprawl-splice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("cache").join("sub")).unwrap();
        // temp_dir() can be an 8.3 short name (as on a runner) while a scan says every folder
        // the long way: look the branch up by the same spelling the scan gave it
        let base = sprawl_core::canonical_root(&base);
        std::fs::create_dir_all(base.join("other")).unwrap();
        std::fs::write(base.join("cache").join("a.bin"), vec![0u8; 1000]).unwrap();
        std::fs::write(base.join("cache").join("sub").join("b.bin"), vec![0u8; 500]).unwrap();
        std::fs::write(base.join("other").join("c.bin"), vec![0u8; 300]).unwrap();
        let mut t = sprawl_core::scan(&base, |_| {}).unwrap();
        let mut alloc: Vec<u64> = t.nodes.iter().map(|n| n.allocated).collect();
        assert_eq!(t.nodes[ROOT].size, 1800);
        // the cache is cleaned to one small file
        std::fs::remove_dir_all(base.join("cache").join("sub")).unwrap();
        std::fs::write(base.join("cache").join("a.bin"), vec![0u8; 10]).unwrap();
        let mut sub = sprawl_core::scan(&base.join("cache"), |_| {}).unwrap();
        let k = sprawl_advisor::find_path(&t, &base.join("cache")).unwrap();
        // the old scan's volume against the rescan's (a reassigned drive)
        t.volumes = vec![(base.clone(), 5)];
        sub.volumes = vec![(base.join("cache"), 7)];
        replace_branch(&mut t, k, &sub, Some(&mut alloc));
        assert_eq!(t.volume_of(&base.join("cache").join("a.bin")), Some(7));
        assert_eq!(t.volume_of(&base.join("other").join("c.bin")), Some(5));
        assert_eq!(t.nodes[ROOT].size, 310);
        assert_eq!(t.nodes[ROOT].files, 2);
        assert_eq!(t.nodes[k].folders, 0);
        assert_eq!(alloc.len(), t.nodes.len());
        let a = sprawl_advisor::find_path(&t, &base.join("cache").join("a.bin")).unwrap();
        assert_eq!((t.nodes[a].size, t.nodes[a].parent), (10, Some(k)));
        assert!(sprawl_advisor::find_path(&t, &base.join("cache").join("sub")).is_none());
        // and a path that is gone comes out
        let o = sprawl_advisor::find_path(&t, &base.join("other")).unwrap();
        detach(&mut t, o, Some(&mut alloc));
        assert_eq!(t.nodes[ROOT].size, 10);
        assert!(!alive(&t, o) && alive(&t, a));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The question lists what is new and what is kept, up to five each, then how many more.
    #[test]
    fn the_question_lists_new_and_kept_items() {
        let new: Vec<PathBuf> = (0..5).map(|i| PathBuf::from(format!(r"C:\w\target\n{i}"))).collect();
        let s = sprawl_advisor::clean::Surprises { new: new.clone(), new_count: 8, kept: vec![PathBuf::from(r"C:\w\target\k")], kept_count: 1, keeps: vec![PathBuf::from(r"C:\w\target\k")], ..Default::default() };
        let w = surprise_warning(&s);
        assert!(w.starts_with("8 items in here were created or changed after the scan"), "{w}");
        assert!(w.contains("They'll be deleted too:\n") && w.contains(r"C:\w\target\n4") && w.contains("...and 3 more"), "{w}");
        assert!(w.contains("1 item in here is on your Keep list") && w.contains(r"C:\w\target\k"), "{w}");
        assert_eq!(surprise_warning(&Default::default()), "");
        assert!(!left_alone(Picked::ByHand, false).contains("New"));
        assert!(left_alone(Picked::Strict, false).starts_with("New, kept"));
        let o = sprawl_advisor::clean::Outcome { kept_protected: 2, ..Default::default() };
        assert_eq!(left_note(&o).unwrap(), "left alone: 2 items Sprawl protects (passwords, mail, disk images and the like)");
        assert_eq!(left_note(&Default::default()), None);
    }

    /// A picked item that isn't the one scanned, and changed name-protected items, are said
    /// apart, at the very top for the first.
    #[test]
    fn the_question_says_when_the_item_is_not_the_scanned_one() {
        let s = sprawl_advisor::clean::Surprises { replaced: vec![sprawl_advisor::clean::Replaced { path: PathBuf::from(r"D:\x"), id: 1, volume: None }], named: vec![PathBuf::from(r"D:\x\a.kdbx")], named_count: 1, new_count: 2, new: vec![PathBuf::from(r"D:\x\n")], ..Default::default() };
        let w = surprise_warning(&s);
        assert!(w.starts_with(r"This is not the folder that was scanned: another disk or folder is at D:\x now."), "{w}");
        assert!(w.contains("1 item in here was changed after the scan, and is protected by name") && w.contains(r"D:\x\a.kdbx"), "{w}");
        assert!(w.contains("2 items in here were created or changed after the scan"), "{w}");
        // round 11 #2: more changed than the question names: only those named are said to go
        let more = sprawl_advisor::clean::Surprises { named: vec![PathBuf::from(r"D:\x\a.kdbx")], named_count: 3, ..Default::default() };
        let w = surprise_warning(&more);
        assert!(w.contains("1 item in here was changed after the scan") && w.contains("2 items more like these stay: Sprawl leaves them alone."), "{w}");
    }

    /// The worker's Keep list: the entries the check found for the kept items the question
    /// listed go, exactly as listed; others keep, one that differs only in case too.
    #[test]
    fn the_keeps_shown_are_dropped_and_no_others() {
        let waived = vec![PathBuf::from(r"C:\Build\Target\Keep"), PathBuf::from(r"C:\Build"), PathBuf::from(r"C:\Build\Target\Keep\deep")];
        let take = Take { kept: vec![PathBuf::from(r"C:\Build\Target\Keep")], waived, ..Default::default() };
        let kept = [PathBuf::from(r"c:\build\target\keep"), PathBuf::from(r"C:\Build"), PathBuf::from(r"C:\Build\Target\Keep\deep"), PathBuf::from(r"C:\Build\Target\Keeper"), PathBuf::from(r"D:\Other")];
        assert_eq!(keeps_after(&kept, &take), [PathBuf::from(r"c:\build\target\keep"), PathBuf::from(r"C:\Build\Target\Keeper"), PathBuf::from(r"D:\Other")]);
        assert_eq!(keeps_after(&kept, &Take::default()), kept);
        // ASCII folding only: a look-alike (a Kelvin sign for the K) is another name
        let kelvin = Take { kept: vec![PathBuf::from("C:\\\u{212A}eep")], waived: vec![PathBuf::from("C:\\\u{212A}eep")], ..Default::default() };
        assert_eq!(keeps_after(&[PathBuf::from(r"C:\keep")], &kelvin), [PathBuf::from(r"C:\keep")]);
        // what went without being in the question is said, and so is not being able to tell
        let late = Late { count: 12, paths: (0..10).map(|i| PathBuf::from(format!(r"C:\t\{i}"))).collect(), untracked: true };
        let t = late_text(&late);
        assert!(t.contains(r"C:\t\9") && t.contains("...and 2 more") && t.contains("More items appeared than Sprawl could track"), "{t}");
        assert_eq!(late_text(&Late::default()), "");
        // too many to compare by path: asked again
        assert!(found_more(&sprawl_advisor::clean::Surprises::default(), &sprawl_advisor::clean::Surprises::default()));
        let before = sprawl_advisor::clean::Surprises { all_new: Some(vec![PathBuf::from(r"C:\t\a")]), ..Default::default() };
        assert!(!found_more(&before, &before.clone()));
        assert!(found_more(&before, &sprawl_advisor::clean::Surprises { all_new: Some(vec![PathBuf::from(r"C:\t\b")]), ..Default::default() }));
    }

    /// Only a yes to the checked question takes anything: one place builds such a Take.
    #[test]
    fn a_take_that_takes_is_built_in_one_place() {
        let code = include_str!("commands.rs");
        let code = &code[..code.find("#[cfg(test)]").unwrap()];
        assert_eq!(code.matches("Take { new: true").count(), 1);
        assert_eq!(code.matches("take_of(").count(), 3, "defined, and used on a yes and on a quiet re-check");
    }

    /// Astra and Fable on PR 27, rounds 7 #1 and 8 #7: what a question said it would leave
    /// stays left through a quiet re-check. A re-check that can read it now asks again, once:
    /// the new question says it goes now, and a yes to it takes it; a re-check after that
    /// question that sees what it saw doesn't ask again.
    #[test]
    fn a_promise_to_leave_something_stands_through_a_re_check() {
        use sprawl_advisor::clean::Surprises;
        let dark = PathBuf::from(r"C:\t\dark");
        let asked = Surprises { all_new: Some(vec![]), unseen: vec![dark.clone()], ..Default::default() };
        // the re-check after a minute reads it (opens it itself)
        let readable = Surprises { all_new: Some(vec![]), readable: vec![dark.clone()], ..Default::default() };
        let again = match after_check(Ok(readable.clone()), Some(asked.clone())) {
            AfterCheck::Ask(again) => again,
            _ => panic!("a re-check that would release it must ask again"),
        };
        assert_eq!(again.readable_now, std::slice::from_ref(&dark), "the new question says it can be read now");
        assert!(surprise_warning(&again).contains("Sprawl can read it now. It'll be deleted too"), "{}", surprise_warning(&again));
        // a yes to that question, after another minute: the re-check sees what it saw
        match after_check(Ok(readable.clone()), Some(again.clone())) {
            AfterCheck::Go(t) => assert!(t.unseen.is_empty(), "the question that showed it readable was answered yes"),
            _ => panic!("nothing changed since the question: it isn't asked again"),
        }
        // unreadable again by then: asked again, and left
        match after_check(Ok(asked.clone()), Some(again)) {
            AfterCheck::Ask(a) => assert_eq!(a.unseen, std::slice::from_ref(&dark)),
            _ => panic!("a change: asked again"),
        }
        // still unreadable: the yes stands, and keeps it
        match after_check(Ok(asked.clone()), Some(asked)) {
            AfterCheck::Go(t) => assert!(t.unseen.contains(&dark) && keeps_after(&[], &t).contains(&dark)),
            _ => panic!("nothing more: the yes stands"),
        }
    }

    /// Astra on PR 27, round 8 #1: only the Keep entries the question saw are waived. It listed
    /// `P\one` as kept (by its own entry); after the yes another window keeps `P`: that entry
    /// keeps, `P\two` included, though it covers `P\one`. A re-check that finds the new entry
    /// asks again.
    #[test]
    fn a_keep_added_after_the_question_keeps() {
        use sprawl_advisor::clean::Surprises;
        let (p, one) = (PathBuf::from(r"C:\t\P"), PathBuf::from(r"C:\t\P\one"));
        let found = Surprises { all_new: Some(vec![]), kept: vec![one.clone()], kept_count: 1, keeps: vec![one.clone()], kept_all: vec![one.clone()], ..Default::default() };
        let take = take_of(&found);
        assert_eq!(keeps_after(&[one.clone(), p.clone()], &take), std::slice::from_ref(&p), "the entry seen goes, the one added since keeps");
        let spare = sprawl_advisor::clean::Spare { keep: keeps_after(&[one.clone(), p.clone()], &take), ..Default::default() };
        assert!(spare.keeps(&p.join("two")) && spare.keeps(&one), "P\\two stays, and so does P\\one under the new Keep");
        let again = Surprises { keeps: vec![one, p], ..found.clone() };
        assert!(found_more(&found, &again), "a re-check that finds the new entry asks again");
    }

    /// Astra on PR 27, round 9 #1 and #2: a yes takes exactly what its question showed. The
    /// Keep entries it lists are all it waives (a nested one found by a re-check is asked about,
    /// and a yes to the earlier question doesn't waive it); what it names as readable is all it
    /// releases (past the names, the rest stay and the question says so); and a path the
    /// re-check didn't open or list itself (inside a folder kept since) isn't readable.
    #[test]
    fn a_yes_takes_exactly_what_its_question_showed() {
        use sprawl_advisor::clean::{Surprises, RELEASES_SHOWN};
        let (one, deep) = (PathBuf::from(r"C:\t\P\one"), PathBuf::from(r"C:\t\P\one\deep"));
        let q = Surprises { all_new: Some(vec![]), kept: vec![one.clone()], kept_count: 1, keeps: vec![one.clone()], kept_all: vec![one.clone()], ..Default::default() };
        let w = surprise_warning(&q);
        assert!(w.contains("This entry of your Keep list would be gone past") && w.contains(r"C:\t\P\one"), "{w}");
        // another window keeps P\one\deep before the re-check: asked again, naming it
        let r = Surprises { keeps: vec![one.clone(), deep.clone()], ..q.clone() };
        match after_check(Ok(r), Some(q.clone())) {
            AfterCheck::Ask(a) => assert!(surprise_warning(&a).contains(r"C:\t\P\one\deep")),
            _ => panic!("a new entry: asked again"),
        }
        assert_eq!(keeps_after(&[one.clone(), deep.clone()], &take_of(&q)), std::slice::from_ref(&deep), "the yes to the first question waives only what it listed");
        // a quiet re-check: the yes takes what the question showed, not what the re-check found
        // (here less: another window took the entry on P\two off the list meanwhile)
        let two = PathBuf::from(r"C:\t\P\two");
        let shown = Surprises { kept: vec![one.clone(), two.clone()], kept_count: 2, keeps: vec![one.clone(), two.clone()], kept_all: vec![one.clone(), two.clone()], ..q.clone() };
        match after_check(Ok(q.clone()), Some(shown)) {
            AfterCheck::Go(t) => assert_eq!((t.waived, t.kept), (vec![one.clone(), two.clone()], vec![one.clone(), two])),
            _ => panic!("nothing more: the yes stands"),
        }
        // six more than the question can name could be read now: the rest stay, said so
        let dark: Vec<PathBuf> = (0..RELEASES_SHOWN + 6).map(|i| PathBuf::from(format!(r"C:\t\d{i}"))).collect();
        let asked = Surprises { all_new: Some(vec![]), unseen: dark.clone(), ..Default::default() };
        let again = match after_check(Ok(Surprises { all_new: Some(vec![]), readable: dark.clone(), ..Default::default() }), Some(asked.clone())) {
            AfterCheck::Ask(a) => a,
            _ => panic!("readable now: asked again"),
        };
        assert_eq!(again.readable_now, dark[..RELEASES_SHOWN]);
        assert_eq!((again.readable_more, again.unseen.clone()), (6, dark[RELEASES_SHOWN..].to_vec()), "the rest stay promised");
        let w = surprise_warning(&again);
        assert!(dark[..RELEASES_SHOWN].iter().all(|d| w.contains(&format!("{}\n", d.display()))) && w.contains("6 items more that couldn't be read before"), "every one released is named: {w}");
        let t = take_of(&again);
        assert!(dark[RELEASES_SHOWN..].iter().all(|d| keeps_after(&[], &t).contains(d)) && !t.unseen.contains(&dark[0]), "a yes releases the named ones only");
        // P kept since: the re-check never reached P\private, so it isn't readable, and stays
        let private = PathBuf::from(r"C:\t\P\private");
        let asked = Surprises { all_new: Some(vec![]), unseen: vec![private.clone()], ..Default::default() };
        let p = PathBuf::from(r"C:\t\P");
        let kept_since = Surprises { all_new: Some(vec![]), kept: vec![p.clone()], kept_count: 1, keeps: vec![p.clone()], kept_all: vec![p], ..Default::default() };
        match after_check(Ok(kept_since), Some(asked.clone())) {
            AfterCheck::Ask(a) => {
                assert!(a.readable_now.is_empty() && a.unseen.contains(&private), "still promised: {a:?}");
                assert!(!surprise_warning(&a).contains("can read"), "not named as readable");
            }
            _ => panic!("a new Keep entry: asked again"),
        }
        // not reached, nothing else changed: the yes stands and still leaves it
        match after_check(Ok(Surprises { all_new: Some(vec![]), ..Default::default() }), Some(asked)) {
            AfterCheck::Go(t) => assert!(t.unseen.contains(&private)),
            _ => panic!("nothing seen, nothing released: the yes stands"),
        }
    }

    /// Astra on PR 27, round 11 #6: the last folded comparisons are exact. A changed `a` after
    /// the question named `A` asks again; and the item the question said replaced `A` is taken
    /// at `A` only, never at `a` (a hard link there to the same file has its id and volume).
    #[test]
    fn a_question_about_a_is_not_about_lower_a() {
        use sprawl_advisor::clean::{Replaced, Surprises};
        let (upper, lower) = (PathBuf::from(r"C:\t\A"), PathBuf::from(r"C:\t\a"));
        let asked = Surprises { all_new: Some(vec![upper.clone()]), new_count: 1, new: vec![upper.clone()], ..Default::default() };
        let now = Surprises { all_new: Some(vec![lower.clone()]), new_count: 1, new: vec![lower.clone()], ..Default::default() };
        assert!(found_more(&asked, &now), "another spelling is something the question didn't say");
        assert!(matches!(after_check(Ok(now), Some(asked)), AfterCheck::Ask(_)));
        let take = Take { replaced: vec![Replaced { path: upper.clone(), id: 7, volume: Some(1) }], ..Default::default() };
        assert_eq!(replaced_root(&take, &upper), Some((7, Some(1))));
        assert_eq!(replaced_root(&take, &lower), None, "not the path the question named");
    }

    /// Astra on PR 27, round 11 #3: a new question keeps every earlier promise, by exact path,
    /// until a yes to a question that names it. 21 Keep entries (the 21st not gone past), the
    /// 21st taken off the list in another window, and an unrelated change asks again: what it
    /// kept still stays. And `A`, promised, through three questions where `a` turns up.
    #[test]
    fn a_new_question_keeps_every_earlier_promise() {
        use sprawl_advisor::clean::{Surprises, KEEPS_SHOWN};
        let kept: Vec<PathBuf> = (0..=KEEPS_SHOWN).map(|i| PathBuf::from(format!(r"C:\t\k{i:02}"))).collect();
        let first = Surprises { all_new: Some(vec![]), kept_count: kept.len() as u64, kept_all: kept.clone(), keeps: kept[..KEEPS_SHOWN].to_vec(), keeps_more: 1, keeps_unshown: kept[KEEPS_SHOWN..].to_vec(), ..Default::default() };
        // the re-check: the 21st entry is gone from the list, and something new turned up
        let last = &kept[KEEPS_SHOWN];
        let found = Surprises { all_new: Some(vec![PathBuf::from(r"C:\t\new")]), new_count: 1, kept_count: KEEPS_SHOWN as u64, kept_all: kept[..KEEPS_SHOWN].to_vec(), keeps: kept[..KEEPS_SHOWN].to_vec(), ..Default::default() };
        let again = match after_check(Ok(found), Some(first)) {
            AfterCheck::Ask(a) => a,
            _ => panic!("something new: asked again"),
        };
        let spare = sprawl_advisor::clean::Spare { keep: keeps_after(&kept[..KEEPS_SHOWN], &take_of(&again)), ..Default::default() };
        assert!(spare.keeps(&last.join("a.txt")), "still promised: {:?}", again.keeps_unshown);
        // `A` promised; a re-check finds `a` unseen instead (and something new); another reads `a`
        let (upper, lower) = (PathBuf::from(r"C:\t\A"), PathBuf::from(r"C:\t\a"));
        let q1 = Surprises { all_new: Some(vec![]), unseen: vec![upper.clone()], ..Default::default() };
        let q2 = match after_check(Ok(Surprises { all_new: Some(vec![PathBuf::from(r"C:\t\n1")]), unseen: vec![lower.clone()], ..Default::default() }), Some(q1)) {
            AfterCheck::Ask(a) => a,
            _ => panic!("asked again"),
        };
        assert!(q2.unseen.contains(&upper), "carried as itself: {:?}", q2.unseen);
        let q3 = match after_check(Ok(Surprises { all_new: Some(vec![PathBuf::from(r"C:\t\n1"), PathBuf::from(r"C:\t\n2")]), readable: vec![lower.clone()], ..Default::default() }), Some(q2)) {
            AfterCheck::Ask(a) => a,
            _ => panic!("asked again"),
        };
        assert!(q3.unseen.contains(&upper) && q3.readable_now.iter().all(|r| r != &upper), "still promised: {q3:?}");
        assert!(keeps_after(&[], &take_of(&q3)).contains(&upper));
    }

    /// Astra on PR 27, round 10 #6: what grants permission matches exactly as the question
    /// showed it. A Keep on `A` waived, a Keep on `a` (another item in a case-sensitive folder,
    /// or added since) holds; a watched `A` the re-check didn't open, while it opened `a`,
    /// stays promised. What protects stays folded: a Keep on `a` still keeps `A`.
    #[test]
    fn a_grant_matches_exactly_as_shown() {
        use sprawl_advisor::clean::Surprises;
        let (upper, lower) = (PathBuf::from(r"C:\t\A"), PathBuf::from(r"C:\t\a"));
        let take = Take { kept: vec![upper.clone()], waived: vec![upper.clone()], ..Default::default() };
        let keep = keeps_after(&[upper.clone(), lower.clone()], &take);
        assert_eq!(keep, std::slice::from_ref(&lower), "the waived entry goes; the other spelling holds");
        let spare = sprawl_advisor::clean::Spare { keep, ..Default::default() };
        assert!(spare.keeps(&lower) && spare.keeps(&upper), "and protects as the Keep list always did");
        // the question promised to leave `A`; the re-check opened `a`, not `A`
        let asked = Surprises { all_new: Some(vec![]), unseen: vec![upper.clone()], ..Default::default() };
        let found = Surprises { all_new: Some(vec![]), readable: vec![lower.clone()], ..Default::default() };
        match after_check(Ok(found), Some(asked)) {
            AfterCheck::Go(t) => assert!(t.unseen.contains(&upper) && keeps_after(&[], &t).contains(&upper), "still promised: {t:?}"),
            AfterCheck::Ask(a) => panic!("nothing released, nothing new: no question ({:?})", a.readable_now),
            AfterCheck::Refused(w) => panic!("{w}"),
        }
    }

    /// Astra and Fable on PR 27, round 9 (round 10 #4): Keep entries past the twenty the
    /// question lists aren't gone past. They are carried by path into the yes, so what they
    /// cover stays even if another window takes every entry off the list before the worker
    /// starts; and the question says only the kept items that go will be deleted.
    #[test]
    fn keep_entries_past_those_shown_keep_what_they_cover() {
        use sprawl_advisor::clean::{Surprises, KEEPS_SHOWN};
        let kept: Vec<PathBuf> = (0..KEEPS_SHOWN + 5).map(|i| PathBuf::from(format!(r"C:\t\k{i:02}"))).collect();
        let found = Surprises { all_new: Some(vec![]), kept: kept[..5].to_vec(), kept_count: kept.len() as u64, kept_all: kept.clone(), keeps: kept[..KEEPS_SHOWN].to_vec(), keeps_more: 5, keeps_unshown: kept[KEEPS_SHOWN..].to_vec(), ..Default::default() };
        let take = take_of(&found);
        // every entry taken off the list by another window before the worker starts
        let spare = sprawl_advisor::clean::Spare { keep: keeps_after(&[], &take), ..Default::default() };
        assert!(kept[KEEPS_SHOWN..].iter().all(|k| spare.keeps(&k.join("a.txt"))), "what the entries past those shown cover stays");
        assert!(kept[..KEEPS_SHOWN].iter().all(|k| !spare.keeps(k)), "those the question listed are gone past");
        let w = surprise_warning(&found);
        assert!(w.contains("20 items in here are on your Keep list, which Sprawl normally leaves alone. They'll be deleted too:"), "{w}");
        assert!(!w.contains("25 items") && w.contains("5 items on your Keep list in here stay, whole or in part"), "only what goes is said to go: {w}");
        // twenty or fewer entries: every kept item goes, as before
        let all = Surprises { keeps_more: 0, keeps_unshown: vec![], ..found };
        assert!(surprise_warning(&all).contains("25 items in here are on your Keep list"));
    }

    /// Astra on PR 27, round 6 #1: what the check couldn't see goes into the yes, which keeps
    /// it (and all in it) as the Keep list would; a re-check that can't see more asks again.
    #[test]
    fn what_the_check_could_not_see_is_kept() {
        use sprawl_advisor::clean::Surprises;
        let dark = PathBuf::from(r"C:\t\dark");
        let found = Surprises { all_new: Some(vec![]), unseen: vec![dark.clone()], ..Default::default() };
        let take = take_of(&found);
        assert_eq!(take.unseen, [dark.clone()]);
        assert!(keeps_after(&[PathBuf::from(r"D:\k")], &take).contains(&dark));
        let before = Surprises { all_new: Some(vec![]), ..Default::default() };
        assert!(found_more(&before, &found), "more it couldn't see: asked again");
        assert!(!found_more(&found, &found.clone()));
        assert!(surprise_warning(&found).contains("couldn't be read"), "the question says so");
    }

    /// Astra on PR 27, round 5 #1: a check that couldn't look stops the Delete, the first one
    /// and the re-check after a long-open question alike; one that looked goes on as before.
    #[test]
    fn a_refused_check_stops_the_delete() {
        use sprawl_advisor::clean::Surprises;
        let listed = Surprises { all_new: Some(vec![PathBuf::from(r"C:	")]), new_count: 1, ..Default::default() };
        let refused = || Err::<Surprises, String>("Windows wouldn't show cloud files as they are on this thread (error -1)".into());
        assert!(matches!(after_check(refused(), None), AfterCheck::Refused(w) if w.contains("cloud files")));
        assert!(matches!(after_check(refused(), Some(listed.clone())), AfterCheck::Refused(_)), "the re-check too");
        assert!(matches!(after_check(Ok(listed.clone()), None), AfterCheck::Ask(_)));
        assert!(matches!(after_check(Ok(listed.clone()), Some(listed.clone())), AfterCheck::Go(t) if t.new && t.asked == listed.all_new));
        let more = Surprises { all_new: Some(vec![PathBuf::from(r"C:	")]), ..Default::default() };
        assert!(matches!(after_check(Ok(more), Some(listed)), AfterCheck::Ask(_)));
    }
}
