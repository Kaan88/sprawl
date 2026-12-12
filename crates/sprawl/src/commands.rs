//! Menu items and buttons, routed here by their x:Name.

use std::collections::HashSet;
use std::path::PathBuf;

use sprawl_core::ROOT;

use crate::bindings::Microsoft::UI::Xaml::Controls::Primitives::Selector;
use crate::bindings::Microsoft::UI::Xaml::Controls::{ColumnDefinition, RowDefinition};
use crate::bindings::Microsoft::UI::Xaml::{FocusState, GridLength, GridUnitType, UIElement, Visibility};
use crate::commands_logic::{self, admin_restart_refusal, requested_scan, ANTIALIAS, SCAN_COMMANDS, SORT_PREFIX, SORT_REVERSE, TOGGLES, UNITS};
use crate::format::{stamp, user_dir};
use crate::state::{find, text, State, Units, View};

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
            "mSelectFolder" | "mSelectMultiple" => {
                let multi = name == "mSelectMultiple";
                match dialogs::pick_folders(self.hwnd, multi) {
                    Ok(paths) if multi && !paths.is_empty() => self.start(Source::Folders(paths)),
                    Ok(mut paths) => {
                        if let Some(path) = paths.pop() {
                            self.start_scan(path);
                        }
                    }
                    Err(e) => self.tell("Select folders", &format!("Couldn't open the folder picker ({e}).")),
                }
            }
            "mSelectCsv" => match dialogs::pick_csv(self.hwnd) {
                Ok(Some(p)) => self.start(Source::Csv(p)),
                Ok(None) => {}
                Err(e) => self.tell("Open CSV", &format!("Couldn't open the CSV picker ({e}).")),
            },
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
                // each root the scan really had (a scan of several folders is named after the
                // literal "Multiple", which the new copy would then try to scan: Fable P3-9), and
                // from the Advisor its ticks: the shared code builds the line
                let roots = sprawl_shell::elevate::restart_roots(self.coverage.as_ref().map(|c| &c.roots[..]), self.tree.as_deref());
                let ticked: Option<Vec<String>> = (self.view == View::Advisor).then(|| self.advisor.cleanup.ticked().iter().cloned().collect());
                let arg = match sprawl_shell::elevate::restart_args(&roots, ticked.as_deref()) {
                    Ok(arg) => arg,
                    Err(why) => {
                        text(&self.root, "FootLeft", why);
                        return;
                    }
                };
                match sprawl_shell::elevate::route(sprawl_core::is_elevated(), sprawl_install::machine::may_elevate()) {
                    sprawl_shell::elevate::Route::Already => text(&self.root, "FootLeft", sprawl_shell::elevate::ALREADY),
                    sprawl_shell::elevate::Route::NotAllowed => self.offer_all_users(),
                    sprawl_shell::elevate::Route::Launch if dialogs::restart_elevated(self.hwnd, &arg) => std::process::exit(0),
                    sprawl_shell::elevate::Route::Launch => text(&self.root, "FootLeft", sprawl_shell::elevate::DIDNT),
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
            return Some(manual_delete::BUSY.into());
        }
        // one Delete at a time: a hand-picked one may be checking before its question
        if self.advisor.delete_check.is_some() {
            return Some(manual_delete::CHECKING.into());
        }
        // a dc:/da: search holds each match's folder open while it reads its time
        if self.search.reading_times() {
            return Some(manual_delete::READING_TIMES.into());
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
        manual_delete::node_refusal(t, n, path, named_ok, self.full_tree.is_some())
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
            let (none, stale) = manual_delete::pick_words(files);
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
        match manual_delete::tree_pick(&self.marked, self.selected) {
            manual_delete::TreePick::Many => self.delete_many(permanent),
            manual_delete::TreePick::One(n) => self.delete_single(n, permanent, Picked::ByHand),
            manual_delete::TreePick::Nothing => {
                if self.view == View::Search {
                    text(&self.root, "SearchInfo", manual_delete::pick_words(false).0);
                }
            }
        }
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
        let size = |b: u64| self.size(b);
        let q = manual_delete::question_one(self.tree.as_ref().unwrap(), n, permanent, picked, &size);
        let gen = self.tree_gen;
        let (warned, unnamed) = (q.warned.clone(), q.unnamed.clone());
        let ask = CheckAsk { q, then: Box::new(move |s, mut take| {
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
        if let Some(stop) = self.advisor.delete_stop.clone().filter(|_| self.advisor.deleting.is_some() && self.advisor.cleanup.running().is_none()) {
            if self.advisor.close_after_delete { return; }
            let (title, words, button) = manual_delete::close_question(self.advisor.delete_total.1);
            self.ask(
                title,
                &words,
                button,
                false,
                move |s| {
                    if accept_delete_close(s.advisor.delete_stop.as_ref(), &stop, &mut s.advisor.close_after_delete) {
                        crate::state::text(&s.root, "FootLeft", "Stopping the Delete, then closing...");
                    }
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
            let (text, danger) = ask.q.shown(None);
            let then = ask.then;
            self.ask(ask.q.title, &text, ask.q.yes, danger, move |s| then(s, Take::default()));
            return;
        }
        self.start_check(ask, None);
    }

    /// Run the check for `ask`; `prior` is what an earlier check of it found (the question was
    /// open a long time: see [`State::delete_question`]).
    fn start_check(&mut self, ask: CheckAsk, prior: Option<sprawl_advisor::clean::Surprises>) {
        self.cancel_delete_check();
        let spare = manual_delete::check_spare(self.active_began(), self.advisor.memory.kept_paths(), self.active_tree().map(sprawl_advisor::clean::seen_in), ask.q.warned.clone());
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let (flag, paths) = (stop.clone(), ask.q.paths.clone());
        // what the question before couldn't read: the check notes which of it it reads itself
        let watch: Vec<PathBuf> = prior.as_ref().map(|p| p.unseen.clone()).unwrap_or_default();
        std::thread::spawn(move || {
            // the Keep list as the Delete's worker reads it (with what another window kept, each
            // entry resolved), so the entries a yes waives are named as the worker names them
            let found = manual_delete::check(&paths, spare, &flag, &watch, &manual_delete::Live);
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
        crate::state::text(&self.root, "DeleteTitle", manual_delete::CHECK_TITLE);
        crate::state::text(&self.root, "DeleteSub", manual_delete::CHECK_SUB);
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
                    crate::state::text(&self.root, "FootLeft", manual_delete::SCAN_CHANGED_CHECKING);
                    return;
                }
                match after_check(found, c.prior) {
                    AfterCheck::Refused(why) => self.tell("Not deleted", &manual_delete::check_refused(&why)),
                    AfterCheck::Go(take) => (c.ask.then)(self, take),
                    AfterCheck::Ask(found) => self.delete_question(c.ask, found, c.started),
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.advisor.delete_check = None;
                self.check_card(false);
                crate::state::text(&self.root, "FootLeft", manual_delete::CHECK_LOST);
            }
        }
    }

    /// The question, with what the check found at its top. A yes more than a minute after the
    /// check began (`checked`) checks again first, and asks again if more turned up meanwhile.
    fn delete_question(&mut self, ask: CheckAsk, found: sprawl_advisor::clean::Surprises, checked: std::time::Instant) {
        let (text, danger) = ask.q.shown(Some(&found));
        let (title, yes) = (ask.q.title, ask.q.yes);
        self.ask(title, &text, yes, danger, move |s| {
            // counted from when the check began: what it saw is that old
            if checked.elapsed() > manual_delete::RECHECK_AFTER {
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
            self.tell("Not deleted", &format!("{}\n\n{}", manual_delete::SCAN_CHANGED_ONE, path.display()));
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
        let size = |b: u64| self.size(b);
        let q = manual_delete::question_many(&t, &nodes, permanent, picked_by, &size);
        let gen = self.tree_gen;
        let picked: Vec<(usize, std::path::PathBuf)> = nodes.iter().map(|&n| (n, t.path_of(n))).collect();
        let (warned, unnamed) = (q.warned.clone(), q.unnamed.clone());
        let ask = CheckAsk { q, then: Box::new(move |s, mut take| {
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
        if self.advisor.deleting.is_some() { return; }
        // what was kept and skipped when the user said yes; each item adds what is kept and
        // skipped by then (a folder skipped in Settings meanwhile is never deleted)
        let confirmed = self.advisor.memory.kept_paths();
        let skipped_at_confirmation = sprawl_advisor::exclusions::configured();
        let (total, more) = (basis.total, basis.more);
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.advisor.close_after_delete = false;
        self.advisor.delete_stop = Some(stop.clone());
        let at = std::time::Instant::now();
        self.own_deletes.add(paths.iter().map(|p| p.to_string_lossy().into_owned()), at);
        self.marked.clear();
        let (tx, rx) = std::sync::mpsc::channel();
        self.advisor.deleting = Some(rx);
        self.advisor.delete_total = (total, if permanent { DeleteVerb::Forever } else { DeleteVerb::Recycle }, paths.len());
        crate::state::text(&self.root, "FootLeft", manual_delete::foot_start(permanent));
        self.delete_card(Some(0));
        std::thread::spawn(move || {
            // the shared worker (sprawl-shell's manual_delete::run): each item through the
            // clean-up's handle-based walker, its checks read again just before it goes
            let progress = tx.clone();
            let f = manual_delete::run(paths, permanent, basis, confirmed, skipped_at_confirmation, &stop, &manual_delete::Live, &mut |n| {
                let _ = progress.send(DelMsg::Progress(n));
            });
            if more {
                let _ = tx.send(DelMsg::Touched(f.touched));
            }
            if f.took_new > 0 {
                let _ = tx.send(DelMsg::TookNew(f.took_new, f.late));
            }
            let _ = tx.send(DelMsg::Done(f.results, f.notes, Vec::new(), None));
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
                    crate::state::text(&self.root, "FootLeft", &manual_delete::foot_progress(self.advisor.delete_total.1, &self.size(bytes)));
                    self.delete_card(Some(bytes));
                }
                DelMsg::Touched(paths) => self.more_forget_deleted(&paths),
                DelMsg::TookNew(n, late) => {
                    self.advisor.delete_took_new += n;
                    self.advisor.delete_took_late = late;
                }
                DelMsg::Done(results, notes, damaged, stopped) => {
                    finished = true;
                    self.delete_card(None);
                    self.advisor.deleting = None;
                    self.advisor.delete_stop = None;
                    let close = std::mem::take(&mut self.advisor.close_after_delete);
                    if close && self.advisor.delete_total.1 != DeleteVerb::Overwrite { return self.exit_now(); }
                    let took = std::mem::take(&mut self.advisor.delete_took_new);
                    let late = late_text(&std::mem::take(&mut self.advisor.delete_took_late));
                    crate::state::text(&self.root, "FootLeft", &manual_delete::foot_done(took));
                    let overwrite = self.advisor.delete_total.1 == DeleteVerb::Overwrite;
                    self.apply_scan_observations(results, overwrite);
                    // files that took some of the overwrite are the first thing to say, and the
                    // list is never cut: each one is a file the user must know about
                    let report = if overwrite {
                        manual_delete::overwrite_end_message(damaged, notes, stopped.as_deref())
                    } else {
                        manual_delete::end_message(damaged, notes, &late)
                    };
                    if let Some((title, body)) = report {
                        if overwrite {
                            self.tell_overwrite_report(title, &body, close);
                        } else {
                            self.tell(title, &body);
                        }
                    } else if close {
                        return self.exit_now();
                    }
                }
            }
        }
        if gone && !finished {
            self.delete_card(None);
            self.advisor.deleting = None;
            self.advisor.delete_stop = None;
            let close = std::mem::take(&mut self.advisor.close_after_delete);
            if self.advisor.delete_total.1 == DeleteVerb::Overwrite {
                let words = "Some files may have been partly overwritten. Scan again to see what is there now.";
                self.tell_overwrite_report("Overwrite stopped unexpectedly", words, close);
                return;
            }
            if close { return self.exit_now(); }
            crate::state::text(&self.root, "FootLeft", manual_delete::STOPPED_UNEXPECTEDLY);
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
        let stopping = self.advisor.delete_stop.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed));
        if !stopping {
            crate::state::text(&self.root, "DeleteTitle", &manual_delete::card_title(kind, count));
        }
        let size = |b: u64| self.size(b);
        let (sub, share) = manual_delete::card_sub(done, total, &size);
        crate::state::text(&self.root, "DeleteSub", &sub);
        if let Ok(bar) = crate::state::find::<FrameworkElement>(&self.root, "DeleteBar") {
            let _ = bar.SetWidth(372.0 * share);
        }
        let _ = card.SetVisibility(Visibility::Visible);
    }
}

/// The manual Delete's policy, words and worker, shared with the port (sprawl-shell's
/// `manual_delete`): every Delete in this front end goes by that one copy.
pub(crate) use sprawl_shell::manual_delete::{self, after_check, late_text, path_refusal, spared_path_note, take_of, AfterCheck, DeleteBasis, DeleteVerb, Late, Picked, Take, Warned};
#[cfg(test)]
pub(crate) use sprawl_shell::manual_delete::path_refusal_by;

/// What a hand-picked Delete's question is made of, kept while its check runs.
pub(crate) struct CheckAsk {
    /// The question's words, warnings and what it asks about (sprawl-shell's
    /// `manual_delete::question_one` and `question_many`).
    pub q: manual_delete::Question,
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

/// From the thread of a Delete: bytes so far, then each path as it is now.
pub(crate) enum DelMsg {
    Progress(u64),
    /// A Delete of Search rows from other drives or saved scans (there is no scan tree to read
    /// the paths back into): the paths it went through, to see which are gone.
    Touched(Vec<PathBuf>),
    /// Items new or changed since the scan that went with a hand-picked Delete, and those of
    /// them its question didn't list.
    TookNew(u64, Late),
    Done(Vec<(PathBuf, Option<sprawl_core::Tree>)>, Vec<String>, Vec<String>, Option<PathBuf>),
}

fn accept_delete_close(
    active: Option<&std::sync::Arc<std::sync::atomic::AtomicBool>>,
    reviewed: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    close: &mut bool,
) -> bool {
    if !active.is_some_and(|current| std::sync::Arc::ptr_eq(current, reviewed)) {
        return false;
    }
    reviewed.store(true, std::sync::atomic::Ordering::Relaxed);
    *close = true;
    true
}

/// Put `sub` (a fresh scan of node `n`'s path) in place of what the tree had below `n`: the old
/// branch is taken out, the new one added at the end, and the totals of every parent follow.
pub(crate) fn replace_branch(t: &mut sprawl_core::Tree, n: usize, sub: &sprawl_core::Tree, mut alloc: Option<&mut Vec<u64>>) {
    sprawl_shell::tree_edit::detach_many(t, t.nodes[n].children.clone(), alloc.as_deref_mut().map(Vec::as_mut_slice));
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
    sprawl_shell::tree_edit::detach_many(t, gone, Some(alloc));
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
        self.apply_scan_observations(now, false);
    }

    fn apply_scan_observations(&mut self, now: Vec<(PathBuf, Option<sprawl_core::Tree>)>, exact: bool) {
        if self.tree.is_none() || now.is_empty() {
            return;
        }
        // the tree is edited in place below: Tree View's rows are put in order again
        self.order_gen += 1;
        let filtered = self.full_tree.is_some();
        let find: fn(&sprawl_core::Tree, &std::path::Path) -> Option<usize> =
            if exact { sprawl_advisor::history::find_path } else { sprawl_advisor::find_path };
        let mut changed = false;
        for batch in now.chunk_by(|(_, a), (_, b)| a.is_none() == b.is_none()) {
            if batch[0].1.is_none() {
                let paths = || batch.iter().map(|(p, _)| p.as_path());
                if let Some(full) = self.full_tree.as_mut().map(std::sync::Arc::make_mut) {
                    let (nodes, _) = sprawl_shell::tree_edit::gone_nodes(full, paths(), exact);
                    changed |= !nodes.is_empty();
                    let alloc = self.full_parts.as_mut().map(|p| p.alloc.as_mut_slice());
                    sprawl_shell::tree_edit::detach_many(full, nodes, alloc);
                }
                let t = std::sync::Arc::make_mut(self.tree.as_mut().unwrap());
                let (nodes, _) = sprawl_shell::tree_edit::gone_nodes(t, paths(), exact);
                changed |= !filtered && !nodes.is_empty();
                sprawl_shell::tree_edit::detach_many(t, nodes, Some(&mut self.alloc));
                continue;
            }
            for (path, sub) in batch {
                let sub = sub.as_ref().unwrap();
                let t = std::sync::Arc::make_mut(self.tree.as_mut().unwrap());
                if let Some(full) = self.full_tree.as_mut().map(std::sync::Arc::make_mut) {
                    if let Some(k) = find(full, path).filter(|&k| k != ROOT) {
                        changed = true;
                        replace_branch(full, k, sub, self.full_parts.as_mut().map(|p| &mut p.alloc));
                    }
                    if let Some(k) = find(t, path).filter(|&k| k != ROOT) {
                        forget_missing(t, k, sub, &mut self.alloc);
                    }
                } else if let Some(k) = find(t, path) {
                    changed = true;
                    replace_branch(t, k, sub, Some(&mut self.alloc));
                }
            }
        }
        if filtered {
            self.marked.retain(|&n| alive(self.tree.as_ref().unwrap(), n));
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

    #[test]
    fn late_stop_and_close_consent_cannot_arm_the_next_delete() {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        let reviewed = Arc::new(AtomicBool::new(false));
        let next = Arc::new(AtomicBool::new(false));
        let mut requested = false;
        assert!(!accept_delete_close(None, &reviewed, &mut requested));
        assert!(!accept_delete_close(Some(&next), &reviewed, &mut requested));
        assert!(!requested && !next.load(Ordering::Relaxed));
        assert!(accept_delete_close(Some(&reviewed), &reviewed, &mut requested));
        assert!(requested && reviewed.load(Ordering::Relaxed));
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
        assert!(delete.contains("manual_delete::TreePick::Many => self.delete_many(permanent),"), "Tree, several");
        assert!(after(commands, "fn delete_many(&mut self, permanent: bool) {", 200).contains("self.delete_nodes(nodes, permanent, Picked::ByHand)"));
        assert!(delete.contains("manual_delete::TreePick::One(n) => self.delete_single(n, permanent, Picked::ByHand),"), "Tree, one");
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
        let mut base = std::env::temp_dir().join(format!("sprawl-forget-{}", std::process::id()));
        let _cleanup = crate::TestCleanup::isolate(&mut base);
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
        let mut base = std::env::temp_dir().join(format!("sprawl-splice-{}", std::process::id()));
        let _cleanup = crate::TestCleanup::isolate(&mut base);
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
        sprawl_shell::tree_edit::detach_many(&mut t, vec![o], Some(&mut alloc));
        assert_eq!(t.nodes[ROOT].size, 10);
        assert!(!alive(&t, o) && alive(&t, a));
        let _ = std::fs::remove_dir_all(&base);
    }
}
