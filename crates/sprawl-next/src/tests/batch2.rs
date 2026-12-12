use super::*;

#[test]
fn positional_startup_scans_all_disjoint_folders_and_publishes_the_combined_header() {
    let fixture = temp("multi-folder");
    let one = fixture.path().join("one");
    let nested = one.join("nested");
    let two = fixture.path().join("two");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::create_dir(&two).unwrap();
    std::fs::write(one.join("first.txt"), b"123").unwrap();
    std::fs::write(nested.join("nested.txt"), b"abcd").unwrap();
    std::fs::write(two.join("second.txt"), b"45678").unwrap();
    let allocated: u64 = [&one, &two].into_iter().map(|p| {
        sprawl_core::walk::inventory(p, &Progress::new()).unwrap().nodes[ROOT].allocated
    }).sum();
    assert!(allocated > 0);

    for selected in [vec![one.clone(), nested.clone(), two.clone(), one.clone()], vec![nested.clone(), two.clone(), one.clone(), one.clone()]] {
        let positional = args_from(selected.into_iter().map(PathBuf::into_os_string)).unwrap();
        let mut n = next();
        n.time = false;
        n.folders = positional.folders;
        let mut settings = Settings::default();
        settings.set("startTab", "5");
        n.settings = Some(std::thread::spawn(move || settings));

        n.start(Instant::now(), |n, _, source| {
            let source = source.expect("startup should dispatch a scan");
            assert_eq!(n.page.tab, page::TREE_TAB);
            assert!(n.folders.is_empty());
            let progress = Progress::new();
            let tree = scan_reader(source, Vec::new, progress.clone(), |_, _| {})().unwrap();
            assert_eq!(tree.root_path, Path::new(sprawl_core::MULTIPLE));
            assert_eq!((tree.nodes[ROOT].files, tree.nodes[ROOT].allocated), (3, allocated));
            let mut roots = tree.component_roots();
            roots.sort();
            assert_eq!(roots, [one.clone(), two.clone()]);
            publish_combined(n, tree, progress);
            let facts = n.page.header.scanned.as_ref().unwrap();
            assert_eq!((facts.root.as_path(), facts.files, facts.bytes), (Path::new(sprawl_core::MULTIPLE), 3, 12));
            assert_eq!(n.page.title, "[Multiple]  -  Sprawl");
            assert!(n.page.header.space.is_none());
            assert!(!n.page.header.rescan_shown());
            assert!(!n.page.welcome_shown());
        });
    }
}

fn publish_combined(n: &mut Next, tree: Tree, progress: Arc<Progress>) {
    n.scan_gen += 1;
    n.page.header.job = Some(Job { subject: tree.root_path.clone(), progress, started: Instant::now() });
    n.scanned(n.scan_gen, ScanAnswer {
        root: None, volume: None, combined_volumes: Vec::new(), confirmed: Default::default(), observed: Instant::now(), result: Ok(tree),
    }, &mut |effect| assert!(!matches!(effect, SearchEffect::MeasureSpace(..))));
}

#[test]
fn plain_startup_uses_the_setting_then_last_tab_and_keeps_search_picture_flags() {
    for (choice, last, expected) in [("2", "TabSearch", page::FILES_TAB), ("0", "TabCleaners", page::CLEANERS_TAB), ("0", "TabAbout", page::TREE_TAB)] {
        let mut n = next();
        n.time = false;
        let mut settings = Settings::default();
        settings.set("startTab", choice);
        settings.set("lastTab", last);
        n.settings = Some(std::thread::spawn(move || settings));
        n.start(Instant::now(), |n, _, source| {
            assert_eq!(n.page.tab, expected);
            assert!(source.is_none());
        });
    }
    assert!(!args_from(["one".into(), "two".into()].into_iter()).unwrap().search_picture());
    for flag in ["--help-list", "--columns-menu", "--drive-list"] {
        assert!(args_from([flag.into()].into_iter()).unwrap().search_picture());
    }
    assert_eq!(Source::from_picks(Vec::new()), None);
    assert_eq!(Source::from_picks(vec![PathBuf::from("one")]), Some(Source::Folder(PathBuf::from("one"))));
}

#[test]
fn welcome_replaces_only_empty_tree_and_file_views_and_dispatches_card_paths() {
    let mut n = next();
    n.page.welcome = welcome::fixture();
    let mut gfx = Gfx::new();
    let (w, h) = page::MIN_SIZE;
    let view = View { w, h, active: true, maximized: false, caret_on: false, bar_active: false };
    let mut bmp = mdshared_text::Bitmap::new(w as u32, h as u32);
    let mut painter = Painter::new(&mut bmp, &mut gfx, 1.0);
    for tab in [page::TREE_TAB, page::FILES_TAB] {
        n.page.tab = tab;
        assert!(n.page.welcome_shown());
        n.page.paint(&mut painter, &view, None);
        let pane = n.page.lay(w, h).pane;
        let y = pane.y + 110.0;
        let card = n.target(w, h, pane.x + 40.0, y);
        assert_eq!(card, Some(Hover::Welcome(welcome::Action::Drive(0))));
        assert_eq!(n.target(w + 100.0, h, pane.x + 40.0, y), None, "a resize needs a new card layout before clicks");
        let Some(Hover::Welcome(action)) = card else { unreachable!() };
        assert_eq!(n.page.welcome.scan_target(action).map(|target| target.path).as_deref(), Some(Path::new(r"C:\")));
        assert_eq!(n.target(w, h, pane.x + 560.0, y), Some(Hover::Welcome(welcome::Action::Folder)));
        let recent = n.target(w, h, pane.x + 50.0, y + 86.0);
        assert_eq!(recent, Some(Hover::Welcome(welcome::Action::Recent(0))));
        let Some(Hover::Welcome(action)) = recent else { unreachable!() };
        assert_eq!(n.page.welcome.scan_target(action).map(|target| target.path).as_deref(), Some(Path::new(r"C:\Projects")));
        assert_eq!(n.target(w, h, pane.x + 50.0, y + 86.0 + 4.0 * 22.0), Some(Hover::Welcome(welcome::Action::Recent(4))));
    }
    for tab in (0..page::TABS.len()).filter(|tab| !matches!(*tab, page::TREE_TAB | page::FILES_TAB)) {
        n.page.tab = tab;
        assert!(!n.page.welcome_shown());
    }
    n.page.tab = page::TREE_TAB;
    n.page.welcome = welcome::Welcome::default();
    n.page.paint(&mut painter, &view, None);
    let pane = n.page.lay(w, h).pane;
    assert_eq!(n.target(w, h, pane.x + 40.0, pane.y + 110.0), Some(Hover::Welcome(welcome::Action::Folder)));
    assert_eq!(n.target(w, h, pane.x + 40.0, pane.y + 196.0), None);
}

#[test]
fn each_combined_root_retains_its_drive_identity_and_a_swap_refuses_the_read() {
    let paths = [PathBuf::from(r"D:\Projects"), PathBuf::from(r"D:\Backups"), PathBuf::from(r"E:\Data")];
    let stamp = |root: &Path| drives::VolumeStamp {
        root: root.display().to_string(),
        identity: Some((1, root.display().to_string())),
        network: None,
    };
    let tree = || Ok(tree_of(&[("Multiple", 0, 0, true)]));
    let mut probed = Vec::new();
    let answer = scan_with_combined_volumes(&paths, tree, |root| {
        probed.push(root.to_owned());
        Some(stamp(root))
    });
    assert!(answer.result.is_ok());
    assert_eq!(probed.iter().map(PathBuf::as_path).collect::<Vec<_>>(), [Path::new(r"D:\"), Path::new(r"E:\")].repeat(2));
    let mut n = next();
    n.page.scan_volumes.combined = answer.combined_volumes;
    for path in &paths {
        let root = drives::drive_root(path).unwrap();
        let row = n.view_row_path(path.clone());
        assert!(with_verified(&row, &[], RowUse::Verified, |_| Some(stamp(Path::new(&root))), |_, _| ()).is_ok());
        assert!(with_verified(&row, &[], RowUse::Verified, |_| None, |_, _| ()).is_err());
    }

    let mut checks = 0;
    let swapped = scan_with_combined_volumes(&paths, tree, |root| {
        checks += 1;
        (checks != 4).then(|| stamp(root))
    });
    assert_eq!(swapped.result.unwrap_err().to_string(), "The drive changed during the scan");
}

#[test]
fn a_welcome_card_refuses_a_replaced_drive_and_a_recent_file() {
    let fixture = temp("welcome-target");
    let path = fixture.path().join("now-a-file");
    std::fs::write(&path, b"fixture").unwrap();
    let letter = drives::drive_root(&path).unwrap();
    let old = drives::VolumeStamp { root: letter.clone(), identity: Some((10, "old device".into())), network: None };
    let replacement = drives::VolumeStamp { root: letter.clone(), identity: Some((20, "new device".into())), network: None };
    let local = [(letter.clone(), old.identity.clone())].into_iter().collect();
    let target = sprawl_shell::welcome::ScanTarget::new(PathBuf::from(&letter), &local, false);
    let read = scan_reader_with(Source::Welcome(target), Vec::new, Progress::new(), |_, _| {}, |_| Some(replacement.clone()),
        |_, _| panic!("the replacement drive must not be read"));
    let error = read().unwrap_err();
    assert_eq!(error.to_string(), "The drive changed. Pick it again to scan it.");

    let mut n = next();
    n.scan_gen = 1;
    n.page.header.job = Some(Job { subject: PathBuf::from(&letter), progress: Progress::new(), started: Instant::now() });
    let before_swap = Instant::now();
    let mut refreshed = false;
    n.scanned(1, scan_with_volume(None, || Err(error), || None), &mut |effect| {
        refreshed |= matches!(effect, SearchEffect::DiscoverDrives);
    });
    assert!(refreshed);
    assert!(n.page.tree.is_none());
    let mut requested_newer = false;
    n.accept_search_drive_inventory(before_swap, fixture_inventory(&[(&letter, 10)]), None, Rect::default(), &mut |effect| {
        requested_newer |= matches!(effect, SearchEffect::DiscoverDrives);
    });
    assert!(requested_newer, "an in-flight inventory from before the refusal cannot restore the old card");

    let target = sprawl_shell::welcome::ScanTarget::new(path, &local, true);
    let read = scan_reader_with(Source::Welcome(target), Vec::new, Progress::new(), |_, _| {}, |_| Some(old.clone()),
        |_, _| panic!("a file cannot stand in for the recent folder"));
    assert_eq!(read().unwrap_err().to_string(), "That folder is no longer available. Pick another folder to scan.");
}

#[test]
fn welcome_only_probes_fixed_recent_directories_from_the_header_inventory() {
    let cards = [("C:\\", 3), ("N:\\", 4), ("O:\\", 5), ("R:\\", 2)];
    let inventory = drives::DriveInventory {
        drives: cards.into_iter().map(|(root, kind)| Drive { root: root.into(), label: String::new(), kind }).collect(),
        local: Default::default(),
    };
    let recent: Vec<_> = [r"C:\Work", r"N:\Backup", r"O:\Media", r"R:\Stick", r"\\host\share\Photos", r"Z:\Gone"].into_iter()
        .map(|path| (PathBuf::from(path), std::time::UNIX_EPOCH, 0)).collect();
    let mut directories = Vec::new();
    let mut spaces = Vec::new();
    let shown = welcome::Welcome::load_with(inventory, &recent, |root| { spaces.push(root.to_owned()); None }, |path| {
        directories.push(path.to_owned());
        true
    });
    assert_eq!(directories, [PathBuf::from(r"C:\Work")]);
    assert_eq!(spaces, [PathBuf::from(r"C:\"), PathBuf::from(r"R:\")]);
    assert_eq!(shown.recent.len(), 1);
    assert_eq!(shown.drives.len(), 4);
}

#[test]
fn welcome_uses_the_accepted_header_inventory_without_measuring_a_network_drive() {
    let mut n = next();
    n.saves = true;
    n.page.tab = page::TREE_TAB;
    let observed = Instant::now();
    let mut inventory = fixture_inventory(&[(r"C:\", 4)]);
    inventory.drives.insert(0, Drive { root: r"Z:\".into(), label: "Network".into(), kind: 4 });
    let mut welcome = None;
    n.accept_search_drive_inventory(observed, inventory, None, Rect::default(), &mut |effect| match effect {
        SearchEffect::LoadWelcome(at, inventory) => welcome = Some((at, inventory)),
        SearchEffect::MeasureSpace(..) => panic!("network volume must not be measured at startup"),
        _ => {}
    });
    let (at, input) = welcome.expect("the accepted inventory should supply Welcome");
    assert_eq!(at, observed);
    assert_eq!(input.drives.iter().map(|d| &d.root).collect::<Vec<_>>(), n.page.header.drives.iter().map(|d| &d.root).collect::<Vec<_>>());
    assert_eq!(input.local, n.local_inventory);
}

fn combined_fixture() -> Tree {
    let mut tree = tree_of(&[
        (r"C:\One", 0, 0, true), ("first.bin", 1, 10, false),
        (r"D:\Two", 0, 0, true), ("second.bin", 3, 20, false),
    ]);
    tree.root_path = sprawl_core::MULTIPLE.into();
    tree.nodes[ROOT].name = sprawl_core::MULTIPLE.into();
    tree
}

#[test]
fn filtered_combined_search_reserves_every_root_from_drives_and_saved_scans() {
    for filtered in [false, true] {
        let mut n = next();
        let tree = Arc::new(combined_fixture());
        n.page.tree = Some(tree.clone());
        if filtered {
            let shown = sprawl_core::filter_tree(&tree, "first.bin");
            assert_eq!(shown.component_roots(), [PathBuf::from(r"C:\One")]);
            n.page.filtered = Some(("first.bin".into(), Arc::new(shown)));
        }

        let (send, receive) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(send));
        n.read_scan_place();
        let Msg::ScanPlace(_, live) = receive.recv_timeout(Duration::from_secs(5)).unwrap() else { panic!("expected scan index") };
        let mut fresh = tree_of(&[(r"Two", 0, 0, true), ("second.bin", 1, 20, false), ("outside.bin", 0, 1, false)]);
        fresh.root_path = r"D:\".into();
        let mut fresh = find::of_scan(Arc::new(fresh));
        fresh.scan = false;
        let mut saved = find::of_scan(Arc::new(fixture_tree(r"D:\Two\Below", "archived.bin")));
        saved.scan = false;
        saved.saved = Some(std::time::UNIX_EPOCH);
        let result = find::search(&[Arc::new(live), Arc::new(fresh), Arc::new(saved)], ".bin", Default::default(),
            (find::By::Size, true), 1, &AtomicBool::new(false)).unwrap();
        assert_eq!(result.rows.len(), if filtered { 2 } else { 3 });
        assert_eq!(result.places.len(), 2, "the overlapping saved snapshot is skipped");
        assert_eq!(result.rows.iter().filter(|&&(place, id)| result.places[place as usize].ix.name(id) == "second.bin").count(),
            usize::from(!filtered));
    }
}

#[test]
fn combined_scan_confirms_each_disputed_local_drive_and_keeps_the_unconfirmed_mapping() {
    let paths = [PathBuf::from(r"C:\One"), PathBuf::from(r"D:\Two"), PathBuf::from(r"Z:\Mapped")];
    let local = |root: &Path| {
        (root != Path::new(r"Z:\")).then(|| drives::VolumeStamp {
            root: root.display().to_string(), identity: Some((1, "device".into())), network: None,
        })
    };
    for changed in [false, true] {
        let mut n = next();
        n.scan_gen = 1;
        let answer = scan_with_combined_volumes(&paths, || Ok(combined_fixture()), local);
        assert_eq!(answer.combined_volumes.len(), 3);
        assert!(answer.combined_volumes.iter().any(|stamp| stamp.root == r"Z:\" && stamp.identity.is_none()));
        let newer = answer.observed + Duration::from_millis(1);
        n.inventory_at = Some(newer);
        n.page.header.job = Some(Job { subject: sprawl_core::MULTIPLE.into(), progress: Progress::new(), started: Instant::now() });
        let mut requests = Vec::new();
        let mut effect = |effect| if let SearchEffect::ConfirmScanVolume(1, root) = effect { requests.push(root); };
        n.scanned(1, answer, &mut effect);
        assert!(n.page.tree.is_none());
        n.confirm_scan_volume(1, newer, local(Path::new(r"C:\")), &mut effect);
        assert!(n.page.tree.is_none());
        n.confirm_scan_volume(1, newer, (!changed).then(|| local(Path::new(r"D:\"))).flatten(), &mut effect);
        assert_eq!(requests, [r"C:\", r"D:\"]);
        assert_eq!(n.page.tree.is_some(), !changed);
        if !changed { assert_eq!(n.page.scan_volumes.combined.len(), 3); }
    }
}

#[test]
fn welcome_tabbing_and_activation_follow_the_painted_card_order() {
    let mut n = next();
    n.page.tab = page::TREE_TAB;
    n.page.welcome = welcome::fixture();
    let (w, h) = page::MIN_SIZE;
    let view = View { w, h, active: true, maximized: false, caret_on: false, bar_active: false };
    let mut bmp = mdshared_text::Bitmap::new(w as u32, h as u32);
    let mut gfx = Gfx::new();
    let mut painter = Painter::new(&mut bmp, &mut gfx, 1.0);
    n.page.paint(&mut painter, &view, None);
    let pane = n.page.lay(w, h).pane;
    let key = |name, shift| mdshared_ui::host::KeyPress { name: Some(name), mods: Mods { shift, ..Mods::default() }, text: None, repeat: false };

    for expected in [welcome::Action::Drive(0), welcome::Action::Drive(1), welcome::Action::Folder, welcome::Action::Recent(0)] {
        assert!(matches!(n.page.welcome.key(pane, &key(KeyName::Tab, false)), Some(welcome::KeyAction::Move)));
        assert_eq!(n.page.welcome.focused, Some(expected));
        for enter in [KeyName::Enter, KeyName::Space] {
            assert!(matches!(n.page.welcome.key(pane, &key(enter, false)), Some(welcome::KeyAction::Activate(action)) if action == expected));
        }
    }
    n.page.welcome.key(pane, &key(KeyName::Tab, true));
    assert_eq!(n.page.welcome.focused, Some(welcome::Action::Folder));
}

#[test]
fn a_focused_welcome_card_does_not_take_the_keys_of_the_filter_box() {
    let mut n = next();
    n.page.tab = page::TREE_TAB;
    n.page.welcome = welcome::fixture();
    let (w, h) = page::MIN_SIZE;
    let view = View { w, h, active: true, maximized: false, caret_on: false, bar_active: false };
    let mut bmp = mdshared_text::Bitmap::new(w as u32, h as u32);
    let mut gfx = Gfx::new();
    let mut painter = Painter::new(&mut bmp, &mut gfx, 1.0);
    n.page.paint(&mut painter, &view, None);
    let pane = n.page.lay(w, h).pane;
    let key = |name| mdshared_ui::host::KeyPress { name: Some(name), mods: Mods::default(), text: None, repeat: false };

    assert!(n.welcome_key(pane, &key(KeyName::Tab)).is_some());
    assert!(n.welcome_key(pane, &key(KeyName::Tab)).is_some());
    assert_eq!(n.page.welcome.focused, Some(welcome::Action::Drive(1)));
    // Ctrl+Shift+F: the card lets go, and Space and Enter are the box's
    n.focus_filter(Instant::now());
    assert_eq!(n.page.focus, Focus::Filter);
    assert_eq!(n.page.welcome.focused, None, "the box has the keyboard, not the card");
    for k in [KeyName::Space, KeyName::Enter] {
        assert!(n.welcome_key(pane, &key(k)).is_none());
    }
    // a card still focused while the box has the keyboard (any other route) is not activated either
    n.page.welcome.focused = Some(welcome::Action::Drive(0));
    for k in [KeyName::Space, KeyName::Enter, KeyName::Tab] {
        assert!(n.welcome_key(pane, &key(k)).is_none());
    }
    assert_eq!(n.page.welcome.focused, Some(welcome::Action::Drive(0)));
}

#[test]
fn combined_details_opens_the_same_coverage_after_a_wide_to_compact_resize() {
    let mut n = next();
    n.page.tab = page::TREE_TAB;
    publish_combined(&mut n, combined_fixture(), Progress::new());
    let mut gfx = Gfx::new();
    let mut previous: Option<(Rect, Vec<(&'static str, String)>)> = None;
    for (w, h) in [page::SIZE, page::MIN_SIZE] {
        let view = View { w, h, active: true, maximized: false, caret_on: false, bar_active: false };
        let mut bmp = mdshared_text::Bitmap::new(w as u32, h as u32);
        n.page.paint(&mut Painter::new(&mut bmp, &mut gfx, 1.0), &view, None);
        let details = n.page.header.details_at;
        assert_eq!(n.target(w, h, details.cx(), details.cy()), Some(Hover::Coverage));
        n.coverage_details();
        let Some(help::Content::Coverage(rows)) = n.page.help_card.take().map(|card| card.content) else { panic!("Details opens the coverage card") };
        let scanned = rows.iter().find(|(label, _)| *label == "Scanned").unwrap();
        assert_eq!(scanned.1, "C:\\One\nD:\\Two");
        if let Some((wide, first)) = previous.take() {
            assert_ne!((wide.x, wide.y), (details.x, details.y));
            assert_eq!((wide.w, wide.h), (details.w, details.h));
            assert_eq!(first, rows);
        } else {
            previous = Some((details, rows));
        }
    }
}

#[test]
fn the_shortcut_list_names_the_new_keys_once_and_binds_no_key_twice() {
    let rows: Vec<_> = menus::shortcuts().collect();
    assert!(rows.iter().any(|(cmd, keys, _)| *cmd == Cmd::SelectMultiple && *keys == "Shift+F3"));
    for (i, (_, keys, _)) in rows.iter().enumerate() {
        assert!(!rows[..i].iter().any(|(_, other, _)| other == keys), "{keys} is bound twice");
    }
    for (keys, _) in help::WELCOME {
        assert!(!rows.iter().any(|(_, other, _)| other == keys), "{keys} is a menu key too");
    }
}

fn startup_places_read(configure: impl FnOnce(&mut Next)) -> Vec<String> {
    let fixture = temp("startup-places");
    let folder = fixture.path().join("photos");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), b"abc").unwrap();
    let mut n = next();
    n.time = false;
    n.saves = false;
    n.folders = vec![folder.clone()];
    configure(&mut n);
    assert!(n.apply_startup_settings(&Settings::default(), Instant::now()).is_none(), "Search's places are not scanned");
    assert_eq!(n.page.tab, page::SEARCH_TAB);
    let (tx, rx) = std::sync::mpsc::channel();
    n.read_startup_places(move |msg| tx.send(msg).is_ok());
    let label = folder.display().to_string();
    let mut seen = Vec::new();
    while let Ok(msg) = rx.recv_timeout(Duration::from_secs(20)) {
        match msg {
            Msg::Reading(l) => seen.push(format!("reading {}", l == label)),
            Msg::Place(l, result) => {
                seen.push(format!("place {} {}", l == label, result.is_ok()));
                break;
            }
            _ => {}
        }
    }
    seen
}

#[test]
fn a_query_and_a_timed_run_read_the_given_folders_as_places() {
    let expected = ["reading true", "place true true"];
    assert_eq!(startup_places_read(|n| n.set_launch_query(Some("x"))), expected);
    assert_eq!(startup_places_read(|n| n.seconds = Some(5)), expected);
}

#[test]
fn a_scan_run_has_no_places_to_read() {
    let mut n = next();
    n.time = false;
    n.folders = vec![PathBuf::from("fixture")];
    assert!(n.apply_startup_settings(&Settings::default(), Instant::now()).is_some());
    let (tx, rx) = std::sync::mpsc::channel();
    n.read_startup_places(move |msg| tx.send(msg).is_ok());
    assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn clearing_the_scan_closes_a_coverage_card_and_leaves_other_cards() {
    let mut n = next();
    n.page.help_card = Some(help::Card::new(help::Content::Coverage(vec![("Scanned", "x".into())])));
    n.clear_live_scan();
    assert!(n.page.help_card.is_none());
    n.page.help_card = Some(help::Card::new(help::Content::Shortcuts));
    n.clear_live_scan();
    assert!(n.page.help_card.is_some());
}

#[test]
fn a_combined_scan_keeps_a_mapped_letters_network_target_and_refuses_a_remap() {
    let paths = [PathBuf::from(r"Y:\Share"), PathBuf::from(r"D:\Local")];
    let mapped = |target: &str| drives::VolumeStamp { root: r"Y:\".into(), identity: None, network: Some(target.encode_utf16().collect()) };
    let local = drives::VolumeStamp { root: r"D:\".into(), identity: Some((1, "device".into())), network: None };
    let probe = |target: &'static str| { let local = local.clone(); move |p: &Path| if p == Path::new(r"Y:\") { Some(mapped(target)) } else { Some(local.clone()) } };
    let ok = scan_with_combined_volumes(&paths, || Ok(tree_of(&[("Multiple", 0, 0, true)])), probe(r"\\server\a"));
    assert!(ok.result.is_ok());
    assert!(ok.combined_volumes.iter().any(|s| s.root == r"Y:\" && s.network.is_some()));
    let (first, second) = (probe(r"\\server\a"), probe(r"\\server\b"));
    let mut calls = 0;
    let bad = scan_with_combined_volumes(&paths, || Ok(tree_of(&[("Multiple", 0, 0, true)])), |p| { calls += 1; if calls <= 2 { first(p) } else { second(p) } });
    assert!(bad.result.is_err());
}

#[test]
fn a_combined_scan_queues_no_history_snapshot_and_a_single_folder_scan_does() {
    let saved = |tree: Tree, subject: &str| {
        let mut n = next();
        n.saves = true;
        n.page.settings.remember("snapshots", "1");
        n.page.header.job = Some(Job { subject: PathBuf::from(subject), progress: Progress::new(), started: Instant::now() });
        let answer = ScanAnswer { root: None, volume: None, combined_volumes: Vec::new(), confirmed: Default::default(), observed: Instant::now(), result: Ok(tree) };
        let mut saves = 0;
        let gen = n.scan_gen;
        n.dispatch_search_message(&WINDOW, Msg::Scanned(gen, answer), |effect| {
            if matches!(effect, SearchEffect::SaveSnapshot(..)) { saves += 1; }
        });
        assert!(n.page.tree.is_some());
        saves
    };
    assert_eq!(saved(combined_fixture(), sprawl_core::MULTIPLE), 0);
    assert_eq!(saved(tree_of(&[(r"C:\One", 0, 0, true), ("first.bin", 1, 10, false)]), r"C:\One"), 1);
}
