use super::*;

#[test]
fn positional_and_picker_paths_share_one_scan_and_one_combined_header() {
    let fixture = temp("multi-folder");
    let one = fixture.path().join("one");
    let two = fixture.path().join("two");
    let skip = two.join("skip");
    std::fs::create_dir(&one).unwrap();
    std::fs::create_dir_all(&skip).unwrap();
    std::fs::write(one.join("first.txt"), b"123").unwrap();
    std::fs::write(two.join("second.txt"), b"4567").unwrap();
    std::fs::write(skip.join("ignored.txt"), b"ignored").unwrap();

    let positional = args_from([one.as_os_str().to_owned(), two.as_os_str().to_owned()].into_iter()).unwrap();
    assert!(!positional.search_picture());
    for flag in ["--help-list", "--columns-menu", "--drive-list"] {
        assert!(args_from([flag.into()].into_iter()).unwrap().search_picture());
    }
    let source = Source::from_picks(positional.folders).unwrap();
    assert_eq!(source, Source::Folders(vec![one.clone(), two.clone()]));
    assert_eq!(Source::from_picks(Vec::new()), None);
    assert_eq!(Source::from_picks(vec![one.clone()]), Some(Source::Folder(one.clone())));
    let progress = Progress::new();
    let tree = scan_reader(source, || vec![skip], progress.clone(), |_| {})().unwrap();
    assert_eq!(tree.root_path, Path::new(sprawl_core::MULTIPLE));
    let root = &tree.nodes[ROOT];
    assert_eq!((root.files, root.size), (2, 7));
    let child_paths: Vec<_> = root.children.iter().map(|&child| tree.path_of(child)).collect();
    assert_eq!(child_paths, [two, one]);

    let mut n = next();
    n.page.tab = page::TREE_TAB;
    n.scan_gen = 1;
    n.page.header.job = Some(Job { subject: tree.root_path.clone(), progress, started: Instant::now() });
    assert!(!n.page.welcome_shown());
    n.scanned(1, ScanAnswer { root: None, volume: None, combined_volumes: Vec::new(), observed: Instant::now(), result: Ok(tree) }, &mut |effect| {
        assert!(!matches!(effect, SearchEffect::MeasureSpace(..)));
    });
    let facts = n.page.header.scanned.as_ref().unwrap();
    assert_eq!((facts.root.as_path(), facts.files, facts.bytes), (Path::new(sprawl_core::MULTIPLE), 2, 7));
    assert_eq!(n.page.title, "[Multiple]  -  Sprawl");
    assert!(n.page.header.space.is_none());
    assert!(!n.page.header.rescan_shown());
    assert!(!n.page.welcome_shown());
    assert_eq!(commands_logic::current_scan(n.page.tree.as_deref()), None);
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
        assert_eq!(n.page.welcome.path(action).as_deref(), Some(Path::new(r"C:\")));
        assert_eq!(n.target(w, h, pane.x + 560.0, y), Some(Hover::Welcome(welcome::Action::Folder)));
        let recent = n.target(w, h, pane.x + 50.0, y + 86.0);
        assert_eq!(recent, Some(Hover::Welcome(welcome::Action::Recent(0))));
        let Some(Hover::Welcome(action)) = recent else { unreachable!() };
        assert_eq!(n.page.welcome.path(action).as_deref(), Some(Path::new(r"C:\Projects")));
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
    n.combined_volumes = answer.combined_volumes;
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
