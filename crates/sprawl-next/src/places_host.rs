use super::*;
use super::tests::{answer, dispatching, fixture_inventory};

const DRIVE: &str = r"Q:\";
const PICKED: &str = r"R:\";

enum Step {
    SmokePicker,
    SelectedSpace,
    ReadDrive,
    Reassigned,
    Done,
}

struct PlacesHost {
    next: Next,
    searches: std::sync::mpsc::Receiver<SearchJob>,
    _drive: sprawl_core::local::OwnedDir,
    scan: sprawl_core::local::OwnedDir,
    startup: sprawl_core::local::OwnedDir,
    step: Step,
    old_row: Option<Target>,
}

impl PlacesHost {
    fn discover(&mut self, cx: &mut Cx<'_, Msg>, serial: u32) {
        let (w, h) = cx.size();
        let scope = self.next.page.lay(w, h).scope;
        self.next.open_scope_menu(scope, move || {
            (fixture_inventory(&[(DRIVE, serial), (PICKED, 70)]), Some((DRIVE.into(), (100, 40))))
        });
    }

    fn loaded_drive(&mut self, cx: &mut Cx<'_, Msg>) {
        let n = &mut self.next;
        assert!(answer(n, &self.searches));
        assert_eq!(n.page.hits.rows.len(), 1, "the host timer collected the drive read");
        let stamp = drives::VolumeStamp { root: DRIVE.into(), identity: Some((1, "fixture".into())) };
        let tree = Arc::new(sprawl_core::scan_auto(self.scan.path(), &Progress::new()).unwrap());
        let mut scan = find::of_scan(tree.clone());
        scan.volume = Some(stamp.clone());
        n.page.tree = Some(tree);
        n.scan_volume = Some(stamp.clone());
        App::message(n, cx, Msg::ScanPlace(n.place_seq, scan));
        let mut startup = find::scan(self.startup.path(), &[]).unwrap();
        startup.volume = Some(stamp);
        App::message(n, cx, Msg::Place("startup fixture".into(), Ok(startup)));
        assert!(answer(n, &self.searches));
        assert_eq!(n.page.hits.rows.len(), 3);
        let row = n.page.hits.rows.iter().position(|&row| n.page.hits.item(row).unwrap().0.scan).unwrap();
        n.search_row_menu(row, 20.0, 20.0, false);
        self.old_row = Some(n.page.row_menu.as_ref().unwrap().target.clone());
        self.step = Step::Reassigned;
        self.discover(cx, 2);
    }

    fn after_reassignment(&mut self, cx: &mut Cx<'_, Msg>) {
        let n = &mut self.next;
        assert!(n.page.tree.is_none(), "the live tree is from the replaced volume");
        assert!(!n.page.places.iter().any(|p| p.volume.is_some()), "the startup index is from the replaced volume");
        assert!(matches!(n.resolve_row(RowCmd::Open, self.old_row.take().unwrap()), RowRun::Nothing));
        assert!(n.page.more.drives_on().contains(DRIVE));
        let tree = Arc::new(sprawl_core::scan_auto(self.scan.path(), &Progress::new()).unwrap());
        n.page.tree = Some(tree.clone());
        App::message(n, cx, Msg::ScanPlace(n.place_seq, find::of_scan(tree)));
        let q = "ext:bin dc:>=2000-01-01";
        n.set_box(q, q.len());
        let job = self.searches.try_iter().last().expect("date query queued");
        let gen = n.gen;
        App::message(n, cx, Msg::Place("fresh startup fixture".into(), find::scan(self.startup.path(), &[])));
        assert_eq!(n.gen, gen, "a successful startup read must leave the date query running");
        assert!(self.searches.try_recv().is_err());
        App::message(n, cx, Msg::Hits(Hits { gen, place_gen: job.place_gen, query: job.text, dates: job.dates, ..Hits::default() }));
        assert!(n.page.live());
        App::message(n, cx, Msg::Place("missing startup fixture".into(), Err("fixture missing".into())));
        assert_eq!(n.gen, gen, "a failed startup read must leave the settled date answer alone");
        assert!(self.searches.try_recv().is_err() && n.page.live());
        self.allocated(cx);
        self.step = Step::Done;
        println!("hidden host routes passed");
        cx.exit();
    }

    fn allocated(&mut self, cx: &mut Cx<'_, Msg>) {
        use std::{cell::RefCell, rc::Rc};
        struct Sorts(Rc<RefCell<Vec<&'static str>>>);
        impl tabs::Body for Sorts {
            fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
            fn command(&mut self, cmd: ViewCmd, _: Rect, _: &Frame) -> Done {
                if let ViewCmd::Sort(title) = cmd { self.0.borrow_mut().push(title); }
                Done::default()
            }
        }
        let n = &mut self.next;
        for tab in [page::SEARCH_TAB, page::TREE_TAB, page::FILES_TAB] {
            let received = Rc::new(RefCell::new(Vec::new()));
            if tab != page::SEARCH_TAB {
                n.page.slots[tab] = tabs::Slot::built(Sorts(received.clone()));
            }
            n.page.tab = tab;
            assert!(n.page.strip.open_menu(1));
            for key in [KeyName::Down, KeyName::Down, KeyName::Down, KeyName::Down, KeyName::Right, KeyName::Down, KeyName::Down] {
                let _ = n.page.strip.key(&key, Mods::default());
            }
            let menu_strip::Outcome::Chosen(cmd) = n.page.strip.key(&KeyName::Enter, Mods::default()) else {
                panic!("Options did not dispatch Allocated");
            };
            n.run(cx, cmd);
            if tab == page::SEARCH_TAB {
                assert!(matches!(n.page.sort().0, find::By::Allocated));
                assert!(answer(n, &self.searches));
            } else {
                assert_eq!(*received.borrow(), ["Allocated"]);
            }
        }
    }
}

impl App for PlacesHost {
    type Message = Msg;

    fn start(&mut self, cx: &mut Cx<'_, Msg>) {
        cx.hide_window();
        assert!(cx.hidden());
        self.next.post = Some(Poster::Host(cx.proxy()));
        self.next.presented(FramePresentation { ok: true, on_screen: true, at: cx.now() }, || {
            (fixture_inventory(&[(DRIVE, 1), (PICKED, 70)]), Some((DRIVE.into(), (100, 40))))
        }, |_, _| panic!("smoke run started paint timing"));
        cx.timer_at("host-test-timeout", cx.now() + Duration::from_secs(8));
    }

    fn event(&mut self, _: &mut Cx<'_, Msg>, _: Event) {}
    fn draw(&mut self, _: &mut Cx<'_, Msg>, _: &mut Painter, _: Rect) {}

    fn message(&mut self, cx: &mut Cx<'_, Msg>, message: Msg) {
        assert!(cx.hidden());
        let discovery = matches!(message, Msg::Drives(..));
        App::message(&mut self.next, cx, message);
        if !discovery { return; }
        match self.step {
            Step::SmokePicker => {
                assert_eq!(self.next.page.header.picked_root().as_deref(), Some(DRIVE));
                assert!(!self.next.page.more.is_reading());
                assert!(self.next.page.header.drive.select(1));
                self.step = Step::SelectedSpace;
                self.discover(cx, 1);
            }
            Step::SelectedSpace => {
                assert_eq!(self.next.page.header.picked_root().as_deref(), Some(PICKED));
                assert_eq!(self.next.page.header.space, None, "the sample belongs to a different drive");
                self.next.saves = true;
                self.next.seconds = None;
                self.next.set_box("ext:bin", 7);
                self.step = Step::ReadDrive;
                self.discover(cx, 1);
            }
            Step::Reassigned => self.after_reassignment(cx),
            _ => {}
        }
    }

    fn timer_fired(&mut self, cx: &mut Cx<'_, Msg>, name: &str) {
        assert_ne!(name, "host-test-timeout", "timed out awaiting the discovery or read timer");
        assert!(cx.hidden());
        App::timer_fired(&mut self.next, cx, name);
        if name == "search-reads" && matches!(self.step, Step::ReadDrive) && !self.next.page.more.is_reading() {
            self.loaded_drive(cx);
        }
    }
}

pub(crate) fn run() {
    let (mut next, searches) = dispatching();
    next.saves = false;
    next.time = false;
    next.seconds = Some(1);
    next.page.settings.remember("searchDrivesOn", DRIVE);
    next.page.settings.remember("snapshots", "0");
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/search-places-review2/fixtures");
    std::fs::create_dir_all(&target).unwrap();
    let fixture = |name, file| {
        let dir = sprawl_core::local::OwnedDir::create_in(&target, name).unwrap();
        std::fs::write(dir.path().join(file), b"host fixture").unwrap();
        dir
    };
    let drive = fixture("host-read-drive", "drive.bin");
    next.drive_fixtures.insert(DRIVE.into(), drive.path().into());
    let app = PlacesHost {
        next, searches, _drive: drive,
        scan: fixture("host-live-scan", "scan.bin"),
        startup: fixture("host-startup", "startup.bin"),
        step: Step::SmokePicker, old_row: None,
    };
    host::run(Config::new("Sprawl hidden Search test").background(true), app).unwrap();
}
