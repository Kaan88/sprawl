use super::*;

fn help_menu_command(n: &mut Next, last: bool) -> Cmd {
    assert!(n.page.strip.open_menu(2));
    if last {
        n.page.strip.key(&KeyName::End, Mods::default());
    }
    let menu_strip::Outcome::Chosen(cmd) = n.page.strip.key(&KeyName::Enter, Mods::default()) else {
        panic!("Help did not offer the command");
    };
    cmd
}

#[test]
fn about_is_a_hidden_view_and_does_not_replace_the_last_tab() {
    let mut n = next();
    n.show_tab_at(Instant::now(), page::FILES_TAB);
    let cmd = help_menu_command(&mut n, true);
    assert_eq!(cmd, Cmd::About);
    assert!(n.help_command(Instant::now(), cmd));
    assert_eq!(n.page.tab, page::ABOUT_TAB);
    assert_eq!(n.page.settings.get("lastTab"), Some("TabFiles"));
    paint_once(&mut n);
    assert_eq!(n.page.tab_rects.len(), page::TABS.len());
    n.show_tab_at(Instant::now(), page::TREE_TAB);
    assert_eq!(n.page.tab, page::TREE_TAB);
}

#[test]
fn f1_and_help_open_the_same_card_and_escape_dismisses_it() {
    let mut n = next();
    let menu = help_menu_command(&mut n, false);
    let keyboard = window_shortcut(&key(KeyName::F(1), false, false)).unwrap().0;
    assert_eq!(menu, keyboard);
    assert!(n.help_command(Instant::now(), keyboard));
    assert!(n.popup_open());
    assert!(matches!(n.page.help_card.as_ref().map(|c| &c.content), Some(help::Content::Shortcuts)));
    assert!(!n.page.help_card.as_mut().unwrap().event(&Event::Press { x: 1.0, y: 1.0, button: Button::Left, clicks: 1 }));
    assert!(n.page.help_card.as_mut().unwrap().event(&key(KeyName::Escape, false, false)));
}

fn finish_scan(n: &mut Next, subject: &str, method: sprawl_core::ScanMethod, cancelled: bool, fail: bool) {
    let progress = Progress::new();
    progress.note_root(Path::new(subject), Some(false));
    if cancelled {
        progress.cancel();
    }
    n.page.header.job = Some(Job { subject: PathBuf::from(subject), progress: progress.clone(), started: Instant::now() });
    n.skipping(n.scan_gen, progress, vec![PathBuf::from(subject).join("Skip")]);
    let mut tree = fixture_tree(subject, "one.txt");
    tree.method = method;
    let result = if fail { Err(std::io::Error::other("fixture failed")) } else { Ok(tree) };
    n.scanned(n.scan_gen, ScanAnswer { root: None, volume: None, combined_volumes: Vec::new(), confirmed: Default::default(), observed: Instant::now(), result }, &mut |_| {});
}

fn details_rows(n: &mut Next) -> Vec<(&'static str, String)> {
    n.coverage_details();
    let Some(help::Content::Coverage(rows)) = n.page.help_card.take().map(|card| card.content) else {
        panic!("Details should open the scan coverage card");
    };
    rows
}

#[test]
fn details_links_to_coverage_of_the_published_scan() {
    let mut n = next();
    n.coverage_details();
    assert!(n.page.help_card.is_none());
    let subject = r"C:\Fixture";
    finish_scan(&mut n, subject, sprawl_core::ScanMethod::Walk, false, false);
    finish_scan(&mut n, r"D:\Failed", sprawl_core::ScanMethod::Walk, false, true);
    paint_once(&mut n);
    let at = n.page.header.details_at;
    assert_eq!(n.target(WINDOW.w, WINDOW.h, at.cx(), at.cy()), Some(Hover::Coverage));
    n.page.filter.field_mut().set_text(" *.txt ");
    n.apply_filter(false);
    let pending = details_rows(&mut n);
    assert_eq!(pending[0], ("Scanned", subject.into()));
    assert!(pending.iter().any(|(label, words)| *label == "Skipped" && words.contains(r"C:\Fixture\Skip")));
    assert!(!pending.iter().any(|(label, _)| *label == "Filter"), "typed text has not been published");

    let base = n.page.tree.clone().unwrap();
    n.filtered("*.txt".into(), base.clone(), sprawl_core::filter_tree(&base, "*.txt"));
    n.page.filter.field_mut().set_text(" *.pdf ");
    n.apply_filter(false);
    let published = details_rows(&mut n);
    let filter = published.iter().find(|(label, _)| *label == "Filter").unwrap();
    assert!(filter.1.contains("\"*.txt\""));
    assert!(!filter.1.contains("*.pdf"));

    n.page.help_card = None;
    let saved = SystemTime::UNIX_EPOCH + Duration::from_secs(20_000);
    n.csv_saved = Some(saved);
    finish_scan(&mut n, subject, sprawl_core::ScanMethod::Csv, false, false);
    n.coverage_details();
    let Some(help::Content::Coverage(rows)) = n.page.help_card.as_ref().map(|c| &c.content) else {
        panic!("A CSV import should have a coverage card");
    };
    assert_eq!(rows[0].0, "How");
    assert!(rows[0].1.starts_with("Loaded from a CSV"));
    assert_eq!(rows[1].1, format!("File saved {}", sprawl_shell::format::fmt_time(saved)));
    assert!(!rows.iter().any(|(label, _)| matches!(*label, "Skipped" | "Unreadable")));
}

#[test]
fn relative_scan_details_use_the_resolved_root_and_its_exclusions() {
    let dir = sprawl_core::local::OwnedDir::create_in(Path::new("."), "relative-coverage").unwrap();
    let relative = PathBuf::from(dir.path().file_name().unwrap());
    let skip = std::path::absolute(relative.join("Skip")).unwrap();
    std::fs::create_dir(&skip).unwrap();
    std::fs::write(skip.join("excluded.txt"), b"excluded").unwrap();
    std::fs::write(relative.join("listed.txt"), b"listed").unwrap();
    let progress = Progress::with_exclusions(std::slice::from_ref(&skip));
    let tree = sprawl_core::walk::inventory(&relative, &progress).unwrap();
    assert!(tree.root_path.is_absolute());
    assert!(!tree.nodes.iter().any(|node| node.name == "excluded.txt"));

    let mut n = next();
    n.page.header.job = Some(Job { subject: relative, progress: progress.clone(), started: Instant::now() });
    n.skipping(n.scan_gen, progress, vec![skip.clone()]);
    let expected = tree.root_path.display().to_string();
    n.scanned(n.scan_gen, ScanAnswer { root: None, volume: None, combined_volumes: Vec::new(), confirmed: Default::default(), observed: Instant::now(), result: Ok(tree) }, &mut |_| {});
    let rows = details_rows(&mut n);
    assert_eq!(rows[0], ("Scanned", expected));
    assert!(rows.iter().any(|(label, words)| *label == "Skipped" && words.contains(skip.to_string_lossy().as_ref())));
}

#[test]
fn map_tweaks_and_ctrl_t_route_to_treemap_settings() {
    use sprawl_shell::prefs::Sec;

    let mut n = next();
    n.show_tab_at(Instant::now(), page::TREE_TAB);
    finish_scan(&mut n, r"C:\Fixture", sprawl_core::ScanMethod::Walk, false, false);
    paint_once(&mut n);
    let (_, r) = n.page.map.bar_rects.iter().find(|(item, _)| *item == map::BarItem::Tweaks).unwrap();
    let (x, y) = (r.cx(), r.cy());
    let now = Instant::now();
    assert!(n.map_event(&WINDOW, now, &Event::Press { x, y, button: Button::Left, clicks: 1 }, Duration::from_millis(500)).0);
    assert_eq!(n.map_event(&WINDOW, now, &Event::Release { x, y, button: Button::Left }, Duration::from_millis(500)), (true, map_host::Redraw::Tweaks));
    let cmd = window_shortcut(&key(KeyName::Char('t'), true, false)).unwrap().0;
    assert_eq!(cmd, Cmd::Tweaks);
    let section = settings_host::command_section(cmd).unwrap();
    assert_eq!(section, Sec::Map);
    assert!(n.open_settings_section(Sec::General, true, |_| settings_data::Env::demo()));
    n.settings_open.as_mut().unwrap().draft.set("startTab", "2");
    assert!(n.settings_key(&key(KeyName::Char('t'), true, false)));
    let sp = n.settings_open.as_ref().unwrap();
    assert_eq!(Sec::ALL[sp.section()], Sec::Map);
    assert_eq!(sp.draft.get("startTab"), "2");
    assert_eq!(n.page.tab, page::TREE_TAB);
}

#[test]
fn f10_enters_the_bar_except_when_an_idle_bar_can_yield_to_a_visible_map() {
    let mut n = next();
    n.show_tab_at(Instant::now(), page::TREE_TAB);
    let Event::Key(f10) = key(KeyName::F(10), false, false) else { unreachable!() };
    assert!(matches!(n.strip_key(&WINDOW, &f10), menu_strip::Outcome::Changed));
    assert!(n.page.strip.is_active(), "empty Tree View enters the bar");
    n.page.strip.close();

    finish_scan(&mut n, r"C:\Fixture", sprawl_core::ScanMethod::Walk, false, false);
    let tree = n.page.tree.clone().unwrap();
    n.page.map.scan = Some(Arc::new(listing::Scan::from_arc(tree, (1, true))));
    assert!(n.page.map_slot(&WINDOW).is_some());
    assert!(matches!(n.strip_key(&WINDOW, &f10), menu_strip::Outcome::Ignored));
    assert_eq!(menus::shortcut(f10.name.as_ref().unwrap(), f10.mods), Some(Cmd::ZoomIn));

    assert!(n.page.strip.open_menu(0));
    assert!(matches!(n.strip_key(&WINDOW, &f10), menu_strip::Outcome::Left));
    assert!(!n.page.strip.is_active(), "an open menu still keeps F10");

    n.page.map.shown = false;
    assert!(matches!(n.strip_key(&WINDOW, &f10), menu_strip::Outcome::Changed));
    n.page.strip.close();
    n.page.map.shown = true;
    n.show_tab_at(Instant::now(), page::SEARCH_TAB);
    assert!(matches!(n.strip_key(&WINDOW, &f10), menu_strip::Outcome::Changed));
    assert!(n.page.strip.is_active(), "Search without a map enters the bar");
}

#[test]
fn the_next_units_write_saves_the_tab_and_a_later_window_keeps_its_tab() {
    let dir = temp("two-last-tabs");
    let ini = dir.path().join("Sprawl/settings.ini");
    let window = || {
        let mut n = next();
        n.saves = true;
        n.writer = Some(writer_over(&ini, None));
        n
    };
    let mut a = window();
    let mut b = window();
    let now = Instant::now();
    a.show_tab_at(now, page::FILES_TAB);
    a.choose_units("uGB");
    a.writer.as_ref().unwrap().flush(SETTINGS_FLUSH).unwrap();
    assert_eq!(Settings::load_from(&ini).get("lastTab"), Some("TabFiles"));
    assert_eq!(Settings::load_from(&ini).get("units"), Some("uGB"));
    b.show_tab_at(now, page::CLEANERS_TAB);
    b.quit(None, SETTINGS_FLUSH, |note| assert!(note.is_none()));
    a.quit(Some("older window place".into()), SETTINGS_FLUSH, |note| assert!(note.is_none()));
    assert_eq!(Settings::load_from(&ini).get("lastTab"), Some("TabCleaners"));
    assert!(!a.last_tab.pending());
}

#[test]
fn an_explicit_empty_query_with_a_folder_keeps_the_search_route() {
    let mut n = next();
    n.time = false;
    let args = args_from(["--query", "", "fixture"].into_iter().map(std::ffi::OsString::from)).unwrap();
    n.folders = args.folders;
    n.set_launch_query(args.query.as_deref());
    assert!(n.apply_startup_settings(&Settings::default(), Instant::now()).is_none());
    assert_eq!(n.folders, [PathBuf::from("fixture")]);
    assert_eq!(n.page.tab, page::SEARCH_TAB);
    assert!(n.page.field.text().is_empty());
}

#[test]
fn startup_uses_saved_choices_and_restores_the_last_tab_written_at_close() {
    let mut n = next();
    n.time = false;
    let now = Instant::now();
    let mut settings = Settings::default();
    n.apply_startup_settings(&settings, now);
    assert_eq!(n.page.tab, page::TREE_TAB);
    for (i, title) in page::TABS.iter().enumerate() {
        settings.set("startTab", (i + 1).to_string());
        assert!(n.apply_startup_settings(&settings, now).is_none());
        assert_eq!(n.page.tab, i, "{title}");
    }

    let dir = temp("last-tab");
    let ini = dir.path().join("Sprawl/settings.ini");
    n.writer = Some(writer_over(&ini, None));
    n.saves = true;
    n.show_tab_at(now, page::FILES_TAB);
    n.show_tab_at(now, page::ABOUT_TAB);
    n.quit(None, SETTINGS_FLUSH, |note| assert!(note.is_none()));
    let mut saved = Settings::load_from(&ini);
    assert_eq!(saved.get("lastTab"), Some("TabFiles"));
    saved.set("startTab", "0");
    let mut reopened = next();
    reopened.time = false;
    reopened.apply_startup_settings(&saved, now);
    assert_eq!(reopened.page.tab, page::FILES_TAB);

    reopened.folders.push(dir.path().to_path_buf());
    assert_eq!(reopened.apply_startup_settings(&saved, now), Some(Source::Folder(dir.path().to_path_buf())));
    assert_eq!(reopened.page.tab, page::TREE_TAB);
}

#[test]
fn after_scan_applies_the_saved_choice_only_to_successful_scans() {
    let dir = temp("after-scan");
    let ini = dir.path().join("Sprawl/settings.ini");
    let mut n = next();
    n.time = false;
    n.show_tab_at(Instant::now(), page::FILES_TAB);
    finish_scan(&mut n, r"C:\Fixture", sprawl_core::ScanMethod::Walk, false, false);
    assert_eq!(n.page.tab, page::FILES_TAB);
    n.saves = true;
    n.writer = Some(writer_over(&ini, None));
    let mut sp = settings_over(&mut n, &ini);
    sp.draft.set("afterScan", "1");
    sp.draft.set("startTab", "3");
    let settings_page::Outcome::Saved(keys) = sp.save() else { panic!("navigation choices must save") };
    n.settings_open = Some(sp);
    n.take_saved(&WINDOW, &keys);
    assert_eq!(Settings::load_from(&ini).num("afterScan"), Some(1.0));
    assert_eq!(Settings::load_from(&ini).num("startTab"), Some(3.0));
    assert_eq!(n.page.tab, page::FILES_TAB);
    finish_scan(&mut n, r"C:\Fixture", sprawl_core::ScanMethod::Walk, true, false);
    finish_scan(&mut n, r"C:\Fixture", sprawl_core::ScanMethod::Walk, false, true);
    assert_eq!(n.page.tab, page::FILES_TAB);
    finish_scan(&mut n, r"C:\Fixture", sprawl_core::ScanMethod::Walk, false, false);
    assert_eq!(n.page.tab, page::ADVISOR_TAB);
    n.show_tab_at(Instant::now(), page::FILES_TAB);
    n.time = true;
    finish_scan(&mut n, r"C:\Fixture", sprawl_core::ScanMethod::Walk, false, false);
    assert_eq!(n.page.tab, page::FILES_TAB, "timed runs keep the view under measurement");
}
