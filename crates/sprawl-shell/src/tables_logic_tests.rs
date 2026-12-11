use super::*;
use sprawl_core::Node;

    /// File View's header clicks timed on History's newest full scan (B5, next-round.md): each
    /// column, both ways, as `header_clicked` sorts them. Ignored (needs a saved scan, and a
    /// release build to mean anything):
    ///
    ///     cargo test --release -p sprawl-shell bench_files_sort -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_files_sort() {
        let base = sprawl_advisor::history::base_dir().expect("history folder");
        let list = sprawl_advisor::history::list(&base);
        let e = list.iter().rev().find(|e| e.full).expect("a full scan in History");
        let t0 = std::time::Instant::now();
        let tree = sprawl_advisor::history::load(e).expect("load");
        println!("loaded {} nodes in {:.0} ms", tree.nodes.len(), t0.elapsed().as_secs_f64() * 1000.0);
        let p = prepare(tree, Sorts { tree: (2, true), files: (1, true), exts: (4, true) }, 20);
        let t1 = std::time::Instant::now();
        let ranks = std::sync::Arc::new(Ranks::of(&p.tree));
        println!("name and folder places made in {:.0} ms (on a worker after the tree shows, once per tree)", t1.elapsed().as_secs_f64() * 1000.0);
        let p = Prepared { ranks, ..p };
        println!("{} files", p.files.len());
        for (c, col) in FILES.iter().enumerate() {
            for desc in [true, false] {
                let mut v = p.files.clone();
                let t = std::time::Instant::now();
                sort_file_list(&p.tree, &p.alloc, &p.ranks, (c, desc), &mut v);
                let took = t.elapsed().as_secs_f64() * 1000.0;
                // in the order the old comparison gives (one comparison per row)
                assert!(in_old_order(&p.tree, &p.alloc, c, desc, &v), "{} desc={desc}", col.title);
                println!("sort by {:<10} {}: {took:>8.0} ms", col.title, if desc { "desc" } else { "asc " });
            }
        }
    }

    /// Names compare as their lowercase forms do, non-ASCII ones too: the scan's sort, other
    /// drives' sort and the seam between them agree.
    #[test]
    fn names_compare_as_lowercase() {
        let names = ["Äpfel", "apfel", "Zebra", "éclair", "Eclair", "ÉCOLE", "b", "Ω", "ω1", "_x", "Ab"];
        for a in names {
            for b in names {
                assert_eq!(super::cmp_names(a, b), a.to_lowercase().cmp(&b.to_lowercase()), "{a} vs {b}");
            }
        }
    }

    /// C:\T with folders b, A, a b, a (and a\x), each holding a file or two.
    fn sample() -> Tree {
        let mut nodes = vec![Node { name: r"C:\T".into(), is_dir: true, ..Default::default() }];
        let mut add = |name: &str, dir: bool, parent: usize, size: u64| {
            let i = nodes.len();
            nodes.push(Node { name: name.into(), is_dir: dir, size, allocated: size, files: u64::from(!dir), parent: Some(parent), ..Default::default() });
            nodes[parent].children.push(i);
            i
        };
        let b = add("b", true, 0, 0);
        let big_a = add("A", true, 0, 0);
        let ab = add("a b", true, 0, 0);
        let a = add("a", true, 0, 0);
        let x = add("x", true, a, 0);
        add("z.log", false, b, 5);
        add("y.txt", false, big_a, 700);
        add("m.log", false, ab, 30);
        add("k.dll", false, a, 1);
        add("j.log", false, x, 90);
        add("i.TXT", false, big_a, 2);
        let mut t = Tree { volumes: Vec::new(), root_path: r"C:\T".into(), nodes, errors: 0, method: Default::default() };
        t.compute_totals();
        t
    }

    /// `v` is in the order the old comparison (`cmp_nodes`, then the name) gives: every row
    /// compares not after the next one.
    pub(super) fn in_old_order(t: &Tree, alloc: &[u64], c: usize, desc: bool, v: &[usize]) -> bool {
        let key = FILES[c].key;
        let cmp = |a: usize, b: usize| {
            let o = if key == Key::Name { cmp_names(&t.nodes[a].name, &t.nodes[b].name) } else { cmp_nodes(t, alloc, key, a, b) };
            if desc { o.reverse() } else { o }
        };
        v.windows(2).all(|w| cmp(w[0], w[1]) != Ordering::Greater)
    }

    #[test]
    fn file_view_sorts_by_ranks_as_it_compared() {
        // ties on purpose: names that differ only in case, equal sizes, the same folder name
        // in two places, a file name that is also a folder name
        let mut nodes = vec![Node { name: r"C:\T".into(), is_dir: true, ..Default::default() }];
        let mut add = |name: &str, dir: bool, parent: usize, size: u64, secs: u64| {
            let i = nodes.len();
            let modified = Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs));
            nodes.push(Node { name: name.into(), is_dir: dir, size, allocated: size.div_ceil(4096) * 4096, files: u64::from(!dir), parent: Some(parent), modified, ..Default::default() });
            nodes[parent].children.push(i);
            i
        };
        let a = add("a", true, 0, 0, 0);
        let big_a = add("A b", true, 0, 0, 0);
        let sub = add("x", true, a, 0, 0);
        let sub2 = add("X", true, big_a, 0, 0);
        let names = ["k.dll", "K.dll", "x", "Äpfel.txt", "apfel.txt", "z", "b.log", "B.LOG", "é.txt", "e.txt"];
        let mut k = 0;
        for (j, p) in [0, a, big_a, sub, sub2].into_iter().enumerate() {
            for n in names {
                k += 1;
                add(n, false, p, (k % 4) * 1000 + j as u64, k % 3);
            }
        }
        let mut t = Tree { volumes: Vec::new(), root_path: r"C:\T".into(), nodes, errors: 0, method: Default::default() };
        t.compute_totals();
        let alloc: Vec<u64> = t.nodes.iter().map(|n| n.allocated).collect();
        let ranks = Ranks::of(&t);
        assert!(ranks.fits(&t));
        let files: Vec<usize> = (0..t.nodes.len()).filter(|&i| !t.nodes[i].is_dir).collect();
        for c in 0..FILES.len() {
            for desc in [false, true] {
                let mut fast = files.clone();
                sort_file_list(&t, &alloc, &ranks, (c, desc), &mut fast);
                assert!(in_old_order(&t, &alloc, c, desc, &fast), "{} desc={desc}", FILES[c].title);
                let mut slow = files.clone();
                sort_file_list(&t, &alloc, &Ranks::default(), (c, desc), &mut slow);
                assert!(in_old_order(&t, &alloc, c, desc, &slow));
                let mut fs = fast.clone();
                fs.sort_unstable();
                assert_eq!(fs, files, "every file once");
                // the same column clicked again: turned around, exactly the other way's sort
                let mut turned = fast.clone();
                if reverse_file_list(&t, &alloc, &ranks, c, &mut turned) {
                    let mut sorted = files.clone();
                    sort_file_list(&t, &alloc, &ranks, (c, !desc), &mut sorted);
                    assert_eq!(turned, sorted, "{} turned from desc={desc}", FILES[c].title);
                }
            }
        }
        // a tree with nodes the places weren't made for: not trusted
        assert!(!Ranks::default().fits(&t));
    }

    #[test]
    fn a_folder_sort_by_ranks_is_the_folder_sort() {
        let t = sample();
        let files: Vec<usize> = (0..t.nodes.len()).filter(|&i| !t.nodes[i].is_dir).collect();
        let ranks = sprawl_core::search::folder_ranks(&t);
        for desc in [false, true] {
            // the old way: two paths built for every comparison
            let mut old = files.clone();
            old.sort_by(|&a, &b| {
                let o = cmp_two(&t, &[], a, &t, &[], b, Key::Folder);
                if desc { o.reverse() } else { o }
            });
            let mut keyed = files.clone();
            sort_nodes(&t, &[], Key::Folder, desc, &mut keyed, &[]);
            let mut ranked = files.clone();
            sort_nodes(&t, &[], Key::Folder, desc, &mut ranked, &ranks);
            assert_eq!(keyed, old, "keyed, desc {desc}");
            assert_eq!(ranked, old, "ranked, desc {desc}");
        }
    }

    #[test]
    fn hidden_columns_have_no_width_and_the_others_take_the_room() {
        let all = shown_cols(FILES_LIKE, 0);
        assert_eq!(all.iter().map(|c| c.width).collect::<Vec<_>>(), FILES_LIKE.iter().map(|c| c.width).collect::<Vec<_>>());
        // Size (1) and Folder (4) hidden; bit 0 (Name) is ignored
        let some = shown_cols(FILES_LIKE, 0b10011);
        assert_eq!(some.iter().map(|c| c.width).collect::<Vec<_>>(), [-3.0, 0.0, 92.0, 130.0, 0.0]);
        // a click goes to a column that is shown: Name takes everything the fixed ones leave
        assert_eq!(col_at(&some, 1000.0, 10.0), Some(0));
        assert_eq!(col_at(&some, 1000.0, 700.0), Some(0), "Name is 3* of what 92+130 leave");
        assert_eq!(col_at(&some, 1000.0, 800.0), Some(2));
        assert_eq!(col_at(&some, 1000.0, 900.0), Some(3));
        assert_eq!(col_at(&some, 1000.0, 999.0), Some(3));
    }

    #[test]
    fn the_scans_name_sort_puts_folders_first_both_ways() {
        let t = sample();
        let all: Vec<usize> = (1..t.nodes.len()).collect();
        assert!(all.iter().any(|&i| t.nodes[i].is_dir) && all.iter().any(|&i| !t.nodes[i].is_dir));
        for desc in [false, true] {
            let mut v = all.clone();
            sort_nodes(&t, &[], Key::Name, desc, &mut v, &[]);
            let dirs = v.iter().take_while(|&&i| t.nodes[i].is_dir).count();
            assert_eq!(dirs, all.iter().filter(|&&i| t.nodes[i].is_dir).count(), "every folder above every file (desc {desc})");
            let names = |r: &[usize]| -> Vec<String> { r.iter().map(|&i| t.nodes[i].name.to_lowercase()).collect() };
            let (mut d, mut f) = (names(&v[..dirs]), names(&v[dirs..]));
            let (gd, gf) = (d.clone(), f.clone());
            d.sort();
            f.sort();
            if desc {
                d.reverse();
                f.reverse();
            }
            assert_eq!((gd, gf), (d, f), "each group in name order (desc {desc})");
        }
    }

    #[test]
    fn a_prepared_tree_is_what_the_window_worked_out() {
        let t = sample();
        let sorts = Sorts { tree: (1, true), files: (1, true), exts: (4, true) };
        let p = prepare(t.clone(), sorts, 20);
        let p = Prepared { tree: p.tree.clone(), ..p };
        // every file, biggest first
        let names: Vec<&str> = p.files.iter().map(|&i| p.tree.nodes[i].name.as_str()).collect();
        assert_eq!(names, ["y.txt", "j.log", "m.log", "z.log", "i.TXT", "k.dll"]);
        // children by size, biggest first
        let kids: Vec<&str> = p.tree.nodes[ROOT].children.iter().map(|&i| p.tree.nodes[i].name.as_str()).collect();
        assert_eq!(kids, ["A", "a", "a b", "b"]);
        // the file types and their colours (by size: txt, log, dll)
        let rows = ext_rows(&t, &p.alloc);
        assert_eq!(p.exts.len(), rows.len());
        assert_eq!(p.colours.get("txt"), Some(&0));
        assert_eq!(p.colours.get("log"), Some(&1));
        assert_eq!(p.alloc.len(), p.tree.nodes.len());
    }

    #[test]
    fn the_filter_box_and_what_is_on_screen() {
        use FilterStep::*;
        // shown already, or being made: nothing
        assert_eq!(filter_step("*.dll", Some("*.dll"), None, false), Nothing);
        assert_eq!(filter_step("*.dll", None, Some("*.dll"), false), Nothing);
        // the review's case: a filter on, the box cleared, the tree changed meanwhile (the
        // pattern applied was forgotten): the full tree comes back, it doesn't stay filtered
        assert_eq!(filter_step("", Some("*.dll"), None, true), Unfilter);
        assert_eq!(filter_step("", Some(""), None, false), Unfilter);
        assert_eq!(filter_step("", None, None, true), Nothing);
        // the tree under a filter changed: made again, same pattern or not
        assert_eq!(filter_step("*.dll", Some("*.dll"), None, true), Filter);
        assert_eq!(filter_step("*.dll", Some("*.dll"), Some("*.dll"), true), Filter);
        // typed on
        assert_eq!(filter_step("*.exe", Some("*.dll"), Some("*.dll"), false), Filter);
    }

    /// Proposal 1: the File Types pane's fixed columns always fit, so no number is cut.
    #[test]
    fn the_types_pane_drops_columns_before_cutting_one() {
        let fixed = |cols: &[Col]| cols.iter().filter(|c| c.width > 0.0).map(|c| c.width).sum::<f64>();
        for w in [300.0, 380.0, 408.0, 439.0, 440.0, 480.0, 519.0, 520.0, 700.0] {
            let cols = ext_cols_of(ext_mode_for(w));
            // room left for the flexible column, at least 40
            assert!(fixed(cols) + 40.0 <= w || w < 386.0, "{w}: {}", fixed(cols));
            assert_eq!(cols.len(), EXTS.len(), "same columns, so sorting by index holds");
        }
        assert_eq!(ext_mode_for(0.0), 0, "not measured yet");
        // review: sorted by Allocated, then Allocated is left out: by Size
        assert_eq!(EXTS[4].title, "Size");
        assert_eq!(ext_sort_for(1, (5, true)), (4, true));
        assert_eq!(ext_sort_for(2, (2, false)), (4, true), "File Type left out too");
        assert_eq!(ext_sort_for(1, (6, false)), (6, false), "Files stays");
        assert_eq!(ext_sort_for(0, (5, false)), (5, false));
        assert_eq!(ext_mode_for(408.0), 2, "1280 wide");
        assert_eq!(ext_mode_for(480.0), 1);
        assert_eq!(ext_cols_of(1)[5].width, 0.0, "Allocated goes first");
        assert_eq!((ext_cols_of(2)[1].width, ext_cols_of(2)[2].width), (-1.0, 0.0), "then File Type, and Extension flexes");
    }

    /// Proposal 2: the name gets 3 parts of the room, the folder 2.
    #[test]
    fn the_name_gets_the_room() {
        assert_eq!(FILES[0].width, -3.0);
        assert_eq!(FILES[4].width, -2.0);
        // 1000 wide: 1000 - 314 fixed - 40 = 646 left, 2 of 5 for the folder, 6.5 a character
        assert_eq!(folder_chars(1000.0), (646.0 * 2.0 / 5.0 / 6.5) as usize);
    }

    /// Astra R03: Options > Sort by finds the column on every tab, and not a hidden one.
    #[test]
    fn sort_by_names_its_column() {
        assert_eq!(sort_col_for(TREE, "Name"), Some(0), "Folder is the tree's name column");
        assert_eq!(sort_col_for(TREE, "Folder"), None, "review P3-8: Sort by > Folder isn't Sort by > Name in Tree View");
        assert_eq!(sort_col_for(TREE_NARROW, "Folder"), None);
        assert_eq!(sort_col_for(TREE, "Size"), Some(2), "Size, not % of Parent");
        assert_eq!(sort_col_for(TREE, "Modified"), None);
        assert_eq!(sort_col_for(TREE_NARROW, "Files"), None, "hidden in a narrow tree");
        assert_eq!(sort_col_for(FILES, "Modified"), Some(3));
        assert_eq!(sort_col_for(FILES, "Folder"), Some(4));
        assert_eq!(sort_col_for(&shown_cols(FILES_LIKE, 0b01000), "Modified"), None, "hidden in Search");
    }

    #[test]
    fn header_hit_test() {
        // fixed 118+92+92+84+84+150 = 620; a 1000 wide header leaves 380 for the name column
        assert_eq!(col_at(TREE, 1000.0, 10.0), Some(0));
        assert_eq!(col_at(TREE, 1000.0, 379.0), Some(0));
        assert_eq!(col_at(TREE, 1000.0, 381.0), Some(1));
        assert_eq!(col_at(TREE, 1000.0, 849.0), Some(5));
        assert_eq!(col_at(TREE, 1000.0, 999.0), Some(6));
        assert_eq!(col_at(TREE, 1000.0, 1001.0), None);
    }

    #[test]
    fn names_compare_without_case() {
        assert_eq!(cmp_names("apple", "Banana"), Ordering::Less);
        assert_eq!(cmp_names("ABC", "abc"), Ordering::Equal);
    }
