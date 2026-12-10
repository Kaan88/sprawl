//! A Windows host regression run. The toolkit creates the HWND hidden and the probe keeps it hidden.

use std::cell::Cell;
use std::rc::Rc;

use super::*;

struct Probe {
    next: Next,
    passed: Rc<Cell<bool>>,
}

impl App for Probe {
    type Message = Msg;

    fn start(&mut self, cx: &mut Cx<'_, Msg>) {
        cx.hide_window();
        assert!(cx.hidden(), "the probe must never reveal its window");
        self.next.start(cx);
        assert_eq!(self.next.page.tab, page::TREE_TAB);
        assert!(self.next.page.map.shown, "App::start must show the map after reading oTreemap=0");
        assert!(self.next.page.map.times.is_some());
        cx.timer_at("probe-timeout", cx.now() + Duration::from_secs(10));
    }

    fn event(&mut self, _: &mut Cx<'_, Msg>, _: Event) {}

    fn draw(&mut self, _: &mut Cx<'_, Msg>, _: &mut Painter, _: Rect) {}

    fn message(&mut self, cx: &mut Cx<'_, Msg>, msg: Msg) {
        if !matches!(msg, Msg::Scanned(..)) {
            return;
        }
        self.next.message(cx, msg);
        let tree = self.next.page.tree.as_ref().expect("benchmark startup must begin its scan").clone();
        assert!(tree.nodes.iter().any(|n| n.name == "included.bin"), "the benchmark must scan the directory excluded by the mock profile");

        let map = &mut self.next.page.map;
        map.scan = listing::Scan::from_arc_while(tree, (1, true), || true).map(Arc::new);
        map.set_mode(sprawl_map::scene::Mode::Galaxy);
        map.scene.animate = false;
        let view = view_of(cx);
        let slot = self.next.page.map_slot(&view).expect("map slot after benchmark scan");
        let map = &mut self.next.page.map;
        map.update_by(slot.w, slot.h, 0.05);
        map.presented = Some(slot);
        let before = map.galaxy.vp;
        let (x, y) = (slot.cx() + 24.0, slot.cy() - 12.0);
        self.next.event(cx, Event::PointerMove { x, y });
        self.next.event(cx, Event::Wheel { dx: 0.0, dy: 40.0, precise: false });
        let map = &mut self.next.page.map;
        map.update_by(slot.w, slot.h, 0.05);
        assert_ne!(map.galaxy.vp, before, "the real event route must zoom at the new pointer");
        assert_eq!(self.next.pointer, (x, y));
        self.passed.set(true);
        cx.exit();
    }

    fn timer_fired(&mut self, cx: &mut Cx<'_, Msg>, _: &str) {
        cx.exit();
    }
}

pub(super) fn run() -> Result<(), Box<dyn std::error::Error>> {
    let round = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/round2").canonicalize()?;
    let profile = PathBuf::from(std::env::var_os("APPDATA").ok_or("missing probe profile")?).canonicalize()?;
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("missing probe local profile")?).canonicalize()?;
    if !profile.starts_with(&round) || !local.starts_with(&round) {
        return Err("the host probe needs scratch APPDATA and LOCALAPPDATA beneath target/round2".into());
    }
    let scratch = sprawl_core::local::OwnedDir::create_in(&round, "host-probe")?;
    let root = scratch.path().join("scan");
    let ignored = root.join("normally-skipped");
    std::fs::create_dir_all(&ignored)?;
    std::fs::write(ignored.join("included.bin"), [42_u8; 16])?;
    let settings_dir = profile.join("Sprawl").canonicalize()?;
    if !settings_dir.starts_with(&profile) {
        return Err("the probe settings directory must be inside the scratch profile".into());
    }
    let settings_file = settings_dir.join("settings.ini");
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&settings_file)?;
    use std::io::Write;
    writeln!(file, "oTreemap=0\nscanExclude={}", ignored.display())?;
    drop(file);
    // The fixture intentionally supplies saved settings to exercise the App::start branch.
    // Normal --map-times startup passes no settings reader.
    seal_diagnostic_profile();
    let reading = std::thread::spawn(move || Settings::load_from(&settings_file));
    let page = Page::new(true, false, &Settings::default(), false);
    let mut next = Next::new(page, Some(reading), Vec::new(), true, None, Marks::default());
    next.configure_benchmark(root, scratch.path().join("benchmark"));
    let passed = Rc::new(Cell::new(false));
    host::run(Config::new("Sprawl map host probe").size(page::SIZE.0, page::SIZE.1).background(true),
        Probe { next, passed: passed.clone() })?;
    if !passed.get() {
        return Err("the hidden host probe did not finish".into());
    }
    eprintln!("hidden host probe passed: startup, scan exclusions and pointer/wheel dispatch");
    Ok(())
}
