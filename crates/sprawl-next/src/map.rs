//! The map under the pane, as the WinUI front end's (`crates/sprawl/src/treemap.rs`, `ui.rs`'s
//! MapBar and MapBorder): the map bar (Treemap, City, Galaxy, More views, Colour, Tweaks, the
//! path in the middle, History at the right), and the map itself in all of 1.0.16's 20 views,
//! with the folder names, the view's caption, the key, the scan panel while a scan runs, the
//! History panel and a tooltip for what the pointer is on.
//!
//! The map's rules are sprawl-map's (the scene, the galaxy, the views, the colours, the scan
//! panel's model); this file keeps them in step with the window and the scan on screen. The 3D
//! frame is drawn by sprawl-map's Direct3D renderer into a composition swap chain that the
//! toolkit's composition layer shows in the map's slot ([`Show::Layer`]): nothing is copied,
//! and everything the toolkit draws over the slot (the names, the panels, the tooltip, a menu)
//! is shown above it with its true alpha. When a frosted menu lies over the map its blurred
//! copy must be of the map, so for as long as one does, and for a picture's run, each frame is
//! read back and drawn into the window's own pixels instead ([`Show::Picture`], the toolkit's
//! `live_picture`); the layer is hidden meanwhile.
//!
//! Deliberately not here: anything that deletes or opens a clean-up from the map (the row menu
//! a tile opens is the views' own, with its delete rows greyed), the Search page's map (its Map button stays
//! greyed) and the live change pulses (a file watcher, not in the port yet).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Component, Path, Prefix};
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime};

use mdshared_ui::gfx::Rect;
use mdshared_ui::submenu::{Cascade, Node};
use mdshared_ui::menu::Item;
use sprawl_core::{Tree, ROOT};
use sprawl_map::galaxy::Galaxy;
use sprawl_map::gpu::{Frame, Gpu, Label};
use sprawl_map::hud::{Hud, Live};
use sprawl_map::scene::{Mode, Scene, FREE};
use sprawl_map::tiles::{self, LiveMap};
use sprawl_map::views::{self, FrameIn, Kind, Paint, Views, ALL, GROUPS, PAINTS};
use sprawl_shell::advisor_report::{map_inputs, MapInputs, Report};
use sprawl_shell::history_logic::{self, Hist};
use sprawl_shell::settings::Settings;

use crate::listing::{self, Scan};
use crate::views_body::ScanCache;

/// The map bar's height with its margins (1.0.16's: 6 px above and below a 26 px row).
pub const BAR_H: f32 = 38.0;
/// A bar item's height.
pub const ITEM_H: f32 = 26.0;
/// The map's corner radius and the inset of its slot inside its one-pixel line.
pub const CORNER: f32 = 8.0;

/// An item of the map bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum BarItem {
    Treemap,
    City,
    Galaxy,
    More,
    /// Waffle's "Showing:" switch.
    Only,
    Paint,
    Tweaks,
    History,
}

/// A part of the History panel that answers the pointer.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum HistPart {
    Close,
    Play,
    Slider,
    Growth,
}

/// What the pointer is on, in the map's room.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum MapHover {
    Bar(BarItem),
    Hist(HistPart),
    HistoryPanel,
    /// The map itself.
    Map,
}

/// A row of the map bar's menus.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MapCmd {
    /// A group's name: a row that is off.
    Off,
    View(Kind),
    Paint(Paint),
}

/// How the 3D frame reaches the window this frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Show {
    /// The composition layer shows the swap chain in the map's slot.
    Layer,
    /// The frame read back from the graphics card, drawn into the window's pixels.
    Picture,
}

/// The History panel's words, as the WinUI front end's HistWhen, HistInfo and HistGrew.
#[derive(Default, Clone)]
pub struct HistText {
    pub when: String,
    pub info: String,
    pub grew: String,
}

/// The map's state: its scene, galaxy and views, the scan it shows, the renderer and the
/// pointer.
#[derive(Default)]
pub enum HistorySource {
    #[default]
    Profile,
    Fixture(Option<std::path::PathBuf>),
}

/// At most three consecutive failures before waiting for an external recovery event.
#[derive(Default)]
pub struct Retry {
    failures: u8,
    due: Option<Instant>,
}

impl Retry {
    pub fn fail(&mut self, now: Instant, delay: Duration) {
        self.failures = self.failures.saturating_add(1);
        self.due = (!self.exhausted()).then_some(now + delay);
    }

    pub fn consume_due(&mut self, now: Instant) -> bool {
        if self.due.is_some_and(|at| at <= now) {
            self.due = None;
            return true;
        }
        false
    }

    pub fn deadline(&self) -> Option<Instant> { self.due }
    pub fn exhausted(&self) -> bool { self.failures >= 3 }
    pub fn ready(&self) -> bool { !self.exhausted() && self.due.is_none() }
    pub fn reset(&mut self) { *self = Self::default(); }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MapLayer {
    Absent,
    Down,
    Ready(u64),
}

/// The Advisor's report as the map takes it, for the tree the map shows: what lights the Risk
/// colour (the treemap's lens, the views' risk) and the Owner colour, and what the views show
/// of what can be won back. Made again when the report or the tree changes.
pub struct MapAdvice {
    /// The tree, the report and its lens by identity: what this was made from.
    id: (usize, u64, usize, usize),
    /// Counts the reports taken (the views' cache is of one of them).
    pub rev: u64,
    pub inputs: MapInputs,
    /// The report's lens when something in the tree is lit by it (the treemap darkens the rest).
    pub lens: Option<Arc<Vec<u8>>>,
    /// What grew, as the Growth colour lights it (the same Arc each frame).
    pub growth_lens: Option<Arc<Vec<u8>>>,
}

pub struct MapView {
    pub scene: Scene,
    pub galaxy: Galaxy,
    pub views: Views,
    /// While a scan runs: its top-level entries growing as they are found.
    pub live: Option<LiveMap>,
    /// The Advisor's report for the tree on show, when there is one (Risk and Owner colours).
    pub advice: Option<MapAdvice>,
    advice_rev: u64,
    /// The scan panel's model, and what it showed last (its picture of the block map).
    pub hud: Hud,
    pub hud_opacity: f32,
    scan_space: Option<mpsc::Receiver<Option<(u64, u64)>>>,
    pub hud_shown: Option<HudShown>,
    pub hud_pic: Option<Vec<u8>>,
    /// The History panel, while open, and its words.
    pub hist: Option<Hist>,
    pub hist_text: HistText,
    pub history_deadline: Option<Instant>,
    pub filter: String,
    pub history_source: HistorySource,
    pub history_wake: Option<Arc<dyn Fn() + Send + Sync>>,
    /// The tree the map was laid out for, with its generation (bumped for each new tree).
    tree: Option<Arc<Tree>>,
    pub gen: u64,
    /// When the tree on screen was scanned (History compares with the scans before).
    pub taken: SystemTime,
    /// The tree's prepared scan (allocated sizes, file types and their colours), shared with
    /// the views' tables.
    pub scan: Option<Arc<Scan>>,
    cache: Rc<RefCell<ScanCache>>,
    /// The folder the map shows.
    pub root: usize,
    /// The node the views have picked (Tree View's row), lit on the map.
    pub selected: Option<usize>,
    /// The tree's files as they were laid out: a new layout is needed.
    pub dirty: bool,
    /// The renderer has drawn since the map last changed.
    pub drawn_once: bool,
    /// The slot's size in DIPs and the scale it was last drawn at.
    pub gpu_size: Option<((u32, u32), f32)>,
    pub gpu_retry: Retry,
    pub layer_retry: Retry,
    pub layer_create_retry: Retry,
    pub placed_generation: Option<u64>,
    requested_gpu_size: Option<((u32, u32), f32)>,
    // the switches of Options > Map and Options > Show
    pub shown: bool,
    pub by_alloc: bool,
    pub show_labels: bool,
    pub show_free: bool,
    pub mirror: bool,
    pub cushion_strength: f32,
    pub aa: u32,
    /// Free bytes of the scanned drive, when a whole drive was scanned.
    pub free: Option<u64>,
    // the renderer
    gpu: Option<Gpu>,
    pub gpu_error: Option<String>,
    stalled: Option<Instant>,
    /// The composition layer, and the target generation the swap chain is attached to.
    pub layer: Option<mdshared_ui::host::layers::LayerId>,
    attached: Option<u64>,
    /// The last frame read back (premultiplied BGRA, the slot's size in device px).
    pub picture: Option<(u32, u32, Vec<u8>)>,
    /// How the frame reached the window last.
    pub show: Show,
    /// The folder names of this frame (DIPs of the slot).
    pub labels: Vec<Label>,
    // the pointer
    pub hover: Option<MapHover>,
    pub armed: mdshared_ui::press::Armed<MapHover>,
    /// What the pointer is on in the map, and where (window px), for the tooltip.
    pub tip: Option<(usize, f32, f32)>,
    /// A shape of a view that is no node (a file type's bar): its words, where.
    pub tip_text: Option<(String, f32, f32)>,
    /// The bar's line: the root's path, or what the pointer is on.
    pub path_line: String,
    pub last_pointer: (f32, f32),
    pub drag_dist: f32,
    /// A button held over the map: rotating (left) or panning (middle or right).
    pub held: Option<mdshared_ui::host::Button>,
    pub double_click: bool,
    /// The slot of the last successful draw, invalidated before geometry changes.
    pub presented: Option<Rect>,
    /// A previously presented swap-chain frame can remain visible while DXGI is busy.
    pub frame_slot: Option<Rect>,
    /// The bar's menu while open (More views or Colour).
    pub menu: Option<(BarItem, Cascade<MapCmd>)>,
    /// The bar's items where they were drawn last.
    pub bar_rects: Vec<(BarItem, Rect)>,
    /// The History panel's parts where they were drawn last.
    pub hist_rects: Vec<(HistPart, Rect)>,
    pub hist_panel: Option<Rect>,
    /// The History slider's track, while dragged.
    pub sliding: bool,
    last: Instant,
    /// When the live picture last took the scan's top-level sizes.
    last_live: Instant,
    /// Counts the frames drawn (each one a new picture under the menus' frosted copy).
    pub frames: u64,
    /// The frame's work, for `--map-times` (ms): the scene's update and the renderer's.
    pub times: Option<Vec<(f64, f64)>>,
}

/// The scan panel's words this frame (sprawl-map's `Shown` without its picture).
#[derive(Clone, Default)]
pub struct HudShown {
    pub pct: String,
    pub files: String,
    pub folders: String,
    pub bytes: String,
    pub rate: String,
    pub method: String,
    pub lanes: Vec<Option<sprawl_map::hud::LaneShown>>,
}

impl MapView {
    pub fn new(cache: Rc<RefCell<ScanCache>>) -> MapView {
        MapView {
            scene: Scene::default(),
            galaxy: Galaxy::default(),
            views: Views::default(),
            advice: None,
            advice_rev: 0,
            live: None,
            hud: Hud::default(),
            hud_opacity: 0.0,
            scan_space: None,
            hud_shown: None,
            hud_pic: None,
            hist: None,
            hist_text: HistText::default(),
            history_deadline: None,
            filter: String::new(),
            history_source: HistorySource::Profile,
            history_wake: None,
            tree: None,
            gen: 0,
            taken: SystemTime::now(),
            scan: None,
            cache,
            root: ROOT,
            selected: None,
            dirty: true,
            drawn_once: false,
            gpu_size: None,
            gpu_retry: Retry::default(),
            layer_retry: Retry::default(),
            layer_create_retry: Retry::default(),
            placed_generation: None,
            requested_gpu_size: None,
            shown: true,
            by_alloc: false,
            show_labels: true,
            show_free: false,
            mirror: true,
            cushion_strength: 1.0,
            aa: 4,
            free: None,
            gpu: None,
            gpu_error: None,
            stalled: None,
            layer: None,
            attached: None,
            picture: None,
            show: Show::Picture,
            labels: Vec::new(),
            hover: None,
            armed: mdshared_ui::press::Armed::new(),
            tip: None,
            tip_text: None,
            path_line: String::new(),
            last_pointer: (0.0, 0.0),
            drag_dist: 0.0,
            held: None,
            double_click: false,
            presented: None,
            frame_slot: None,
            menu: None,
            bar_rects: Vec::new(),
            hist_rects: Vec::new(),
            hist_panel: None,
            sliding: false,
            last: Instant::now(),
            last_live: Instant::now(),
            frames: 0,
            times: None,
        }
    }

    /// The settings file was read: Options > Show > Map, Options > Map's switches and
    /// antialiasing, the Theme page's map tunings (lift, cushion, tilt, animation, palette),
    /// and the view and colour switch last left (the WinUI front end's keys and defaults).
    pub fn apply_settings(&mut self, s: &Settings) {
        self.shown = s.bool("oTreemap").unwrap_or(true);
        self.scene.tilt_on = s.bool("oTilt").unwrap_or(true);
        self.show_labels = s.bool("oNames").unwrap_or(true);
        self.by_alloc = s.bool("oAlloc").unwrap_or(false);
        self.show_free = s.bool("oFree").unwrap_or(false);
        self.mirror = s.bool("oMirror").unwrap_or(true);
        self.scene.mirror = self.mirror;
        self.aa = sprawl_shell::commands_logic::antialias_samples(s.get("aa").unwrap_or("aaMedium"));
        self.scene.lift_scale = s.num("lift").unwrap_or(1.0) as f32;
        self.cushion_strength = s.num("cushion").unwrap_or(1.0) as f32;
        self.scene.cushion = if s.bool("oCushion").unwrap_or(true) { self.cushion_strength } else { 0.0 };
        self.scene.tilt_amount = s.num("tilt").unwrap_or(0.44) as f32;
        // never chosen in Sprawl: Windows' "Animation effects" decides
        self.scene.animate = s.bool("animate").unwrap_or_else(|| !mdshared_ui::platform::motion_reduced());
        sprawl_map::paint::set_palette(s.num("palette").unwrap_or(0.0) as usize);
        if let Some(v) = s.get("view") {
            match v {
                "ModeCity" => self.scene.mode = Mode::City,
                "ModeGalaxy" => self.scene.mode = Mode::Galaxy,
                "ModeMap" => self.scene.mode = Mode::Map,
                cmd => self.views.kind = ALL.iter().find(|a| a.1 == cmd).map(|a| a.0),
            }
        }
        if let Some(p) = s.get("paint").and_then(|v| PAINTS.iter().find(|x| x.1 == v)) {
            self.views.paint = p.0;
        }
        if let Some(g) = &mut self.gpu {
            let _ = g.set_samples(self.aa);
        }
        self.dirty = true;
        self.drawn_once = false;
    }

    /// The map's tunings a Settings Save wrote (`palette`, `lift`, `cushion`, `tilt`, `animate`),
    /// read from `s` as [`apply_settings`](Self::apply_settings) reads them, and drawn again (1.0.16's
    /// `pref_apply`). The view, its colour switch and Show treemap are left as they are.
    pub fn apply_tunings(&mut self, s: &Settings) {
        self.scene.lift_scale = s.num("lift").unwrap_or(1.0) as f32;
        self.cushion_strength = s.num("cushion").unwrap_or(1.0) as f32;
        self.scene.cushion = if s.bool("oCushion").unwrap_or(true) { self.cushion_strength } else { 0.0 };
        self.scene.tilt_amount = s.num("tilt").unwrap_or(0.44) as f32;
        self.scene.animate = s.bool("animate").unwrap_or_else(|| !mdshared_ui::platform::motion_reduced());
        sprawl_map::paint::set_palette(s.num("palette").unwrap_or(0.0) as usize);
        self.render();
    }

    /// One of Options > Map's switches changed (`oTilt`, `oNames`, `oAlloc`, `oCushion`,
    /// `oFree`, `oMirror`) or antialiasing (`aaOff` ... `aaHigh`), as the WinUI front end's
    /// command does.
    pub fn switch(&mut self, key: &str, on: bool) {
        match key {
            "oAlloc" => self.by_alloc = on,
            "oFree" => self.show_free = on,
            "oMirror" => {
                self.mirror = on;
                self.scene.mirror = on;
            }
            "oCushion" => self.scene.cushion = if on { self.cushion_strength } else { 0.0 },
            "oNames" => self.show_labels = on,
            "oTilt" => self.scene.tilt_on = on,
            "oTreemap" => self.shown = on,
            aa if aa.starts_with("aa") => {
                self.aa = sprawl_shell::commands_logic::antialias_samples(aa);
                if let Some(g) = &mut self.gpu {
                    if let Err(e) = g.set_samples(self.aa) {
                        eprintln!("antialiasing: {e}");
                    }
                }
            }
            _ => return,
        }
        self.render();
    }

    /// A number that changes whenever the map would draw anything else: a new frame, what the
    /// pointer is on, the bar's and the panels' words (for the frosted menus' copy of what is
    /// under them).
    pub fn stamp(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.frames, self.shown, &self.path_line, self.tip.map(|t| (t.0, t.1.to_bits(), t.2.to_bits())), self.tip_text.as_ref().map(|t| t.0.clone())).hash(&mut h);
        (self.hover, self.armed.held().copied(), &self.hist_text.when, &self.hist_text.info, &self.hist_text.grew, self.hist.as_ref().map(|h| (h.position(), h.is_playing()))).hash(&mut h);
        (self.hud_opacity.to_bits(), self.hud_shown.as_ref().map(|s| (s.files.clone(), s.pct.clone())), self.scene.mode as u8, self.views.kind, self.views.paint, self.views.waffle_only).hash(&mut h);
        h.finish()
    }

    /// Ask for a new layout on the next frame (tree, root, units or options changed).
    pub fn render(&mut self) {
        self.dirty = true;
        self.drawn_once = false;
    }

    /// The galaxy replaces the treemap once a scan has finished.
    pub fn galaxy_on(&self) -> bool {
        self.scene.mode == Mode::Galaxy && self.live.is_none() && self.tree.is_some()
    }

    /// One of the other views is on, over a finished scan.
    pub fn views_on(&self) -> bool {
        self.views.kind.is_some() && self.tree.is_some() && self.live.is_none()
    }

    /// The tree the map shows.
    pub fn tree(&self) -> Option<&Arc<Tree>> {
        self.tree.as_ref()
    }

    /// The tile (or star) showing `node`, or the nearest one above it, pulses: a file under it
    /// changed. Only the pulse is drawn; nothing about the tree changes.
    pub fn pulse(&mut self, tree: &Tree, node: usize) {
        if node >= tree.nodes.len() {
            return;
        }
        self.scene.pulse(tree, node);
        self.galaxy.pulse(tree, node);
        self.drawn_once = false;
    }

    /// The map's sizes: allocated when Options > Map > Allocated Size is on and known.
    fn size_of(&self, n: usize) -> u64 {
        let Some(t) = &self.tree else { return 0 };
        match &self.scan {
            Some(s) if self.by_alloc && s.alloc.len() == t.nodes.len() => s.alloc[n],
            _ => t.nodes[n].size,
        }
    }

    /// "name\ (size)", as the WinUI front end's names on the map.
    pub fn name_of(&self, n: usize) -> String {
        let Some(t) = &self.tree else { return String::new() };
        let slash = if t.nodes[n].is_dir { "\\" } else { "" };
        format!("{}{slash} ({})", t.nodes[n].name, listing::size(self.size_of(n)))
    }

    /// Start this scan with any space we already know. The receiver belongs to this scan, so
    /// replacing it also drops any answer still in flight for the previous scan.
    pub fn scan_started(&mut self, drive: Option<&Path>, known: Option<(u64, u64)>, query: impl FnOnce(&Path) -> Option<(u64, u64)> + Send + 'static) {
        self.live = None;
        self.hud.reset(known.map_or(0, |(total, free)| total.saturating_sub(free)));
        self.hud_opacity = 0.0;
        self.scan_space = drive.filter(|_| known.is_none()).and_then(|drive| {
            let drive = drive.to_path_buf();
            let (tx, rx) = mpsc::channel();
            std::thread::Builder::new().spawn(move || {
                let _ = tx.send(query(&drive));
            }).ok()?;
            Some(rx)
        });
    }

    /// Keeps the map in step with the window: the tree on screen (`tree`, the filter's view
    /// when one is on), the scan reading (`job`), the views' picked row. A new tree starts the
    /// map at its root, its folders opening out of the live picture.
    pub fn sync(&mut self, tree: Option<&Arc<Tree>>, job: Option<&crate::header::Job>, selected: Option<usize>, free: Option<u64>) {
        if job.is_none() {
            self.scan_space = None;
        } else if let Some(rx) = &self.scan_space {
            match rx.try_recv() {
                Ok(space) => {
                    self.hud.expected_bytes = space.map_or(0, |(total, free)| total.saturating_sub(free));
                    self.scan_space = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.scan_space = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        // a scan reading: the live picture of its top-level entries
        match (job, &mut self.live) {
            (Some(job), Some(live)) => {
                let now = Live::of(&job.progress);
                if !now.top.is_empty() && self.last_live.elapsed().as_millis() > 120 {
                    live.update(&now.top);
                    self.last_live = Instant::now();
                    self.dirty = true;
                }
            }
            (Some(_), None) => {
                self.scene.clear();
                self.live = Some(LiveMap::new());
                self.hist_close();
                self.dirty = true;
            }
            (None, _) => {}
        }
        self.tree_changed(tree, job.is_some());
        if job.is_none() && self.live.is_some() {
            // a scan stopped with the old tree kept: the live picture goes
            self.live = None;
            self.scene.clear();
            self.render();
        }
        // the prepared scan (its colours), made for the views' tables on a worker
        if self.scan.is_none() {
            if let Some(t) = &self.tree {
                self.scan = self.cache.borrow_mut().scan_for(t);
                if self.scan.is_some() {
                    self.render();
                }
            }
        }
        if self.selected != selected {
            self.selected = selected;
        }
        if self.free != free {
            self.free = free;
            if self.show_free {
                self.render();
            }
        }
        if self.path_line.is_empty() || self.hover != Some(MapHover::Map) {
            self.path_line = self.root_line();
        }
    }

    pub fn tree_changed(&mut self, tree: Option<&Arc<Tree>>, scanning: bool) {
        let same = match (tree, &self.tree) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let live = if scanning { None } else { self.live.take() };
            match (tree, live.filter(|l| !l.index.is_empty())) {
                // Let the live boxes open up into the real folders.
                (Some(t), Some(live)) => {
                    let real: HashMap<&str, usize> = t.nodes[ROOT].children.iter().map(|&c| (t.nodes[c].name.as_str(), c)).collect();
                    let lt = &live.tree;
                    self.scene.rekey(&|old| if old == ROOT { Some(ROOT) } else { real.get(lt.nodes[old].name.as_str()).copied() });
                    self.scene.start_wave();
                }
                _ => self.scene.clear(),
            }
            self.tree = tree.cloned();
            self.gen += 1;
            self.root = ROOT;
            self.selected = None;
            self.scan = None;
            self.hist_close();
            self.views.shown = None;
            self.views.lens_focus = None;
            self.views.out.clear();
            self.galaxy.clear();
            self.invalidate_picks();
            self.render();
        }
    }

    pub fn cancel_gesture(&mut self) {
        self.armed.cancel();
        self.held = None;
        self.double_click = false;
        self.sliding = false;
    }

    pub fn invalidate_picks(&mut self) {
        self.presented = None;
        self.frame_slot = None;
        self.picture = None;
        self.labels.clear();
        self.cancel_gesture();
        self.hover = None;
        self.leave();
    }

    /// The bar's line at rest: the root's path.
    pub fn root_line(&self) -> String {
        match &self.tree {
            Some(t) if self.live.is_none() => t.path_of(self.root).display().to_string(),
            _ => String::new(),
        }
    }

    /// The scan is not ready for the map (its colours are being worked out): nothing is drawn.
    pub fn waiting(&self) -> bool {
        self.live.is_none() && self.tree.is_some() && self.scan.is_none()
    }

    fn relayout(&mut self) {
        // History panel: sizes as they were then, colours by what changed since the snapshot before.
        let (hist_display, hist_base) = self.hist.as_ref().map(Hist::hist_view).unwrap_or((None, None));
        let galaxy = self.galaxy_on();
        let empty = HashMap::new();
        let (alloc, colours): (&[u64], &HashMap<String, usize>) = match &self.scan {
            Some(s) => (&s.alloc, &s.colours),
            None => (&[], &empty),
        };
        let free = if self.show_free && self.root == ROOT { self.free } else { None };
        tiles::relayout(
            &mut self.scene,
            &mut self.galaxy,
            tiles::Input {
                galaxy,
                tree: if self.live.is_some() { None } else { self.tree.as_deref() },
                live: self.live.as_ref(),
                root: self.root,
                alloc,
                by_alloc: self.by_alloc,
                colours,
                free,
                hist_display: hist_display.as_deref().map(Vec::as_slice),
                hist_base: hist_base.as_deref().map(Vec::as_slice),
            },
        );
        self.dirty = false;
    }

    /// The Advisor's report for the tree on show (the one the Advisor tab made it from), or none.
    /// A report of another tree (a filter's view, a newer scan) lights nothing: its node numbers
    /// mean nothing here. Changes nothing but what the map is drawn from.
    pub fn set_advice(&mut self, a: Option<(&Arc<Tree>, &Report)>) {
        let a = a.filter(|(t, _)| self.tree.as_ref().is_some_and(|mine| Arc::ptr_eq(mine, t)));
        let Some((t, r)) = a else {
            if self.advice.take().is_some() {
                self.drawn_once = false;
            }
            return;
        };
        // growth arrives after the report: its arrival makes the inputs again
        let id = (Arc::as_ptr(t) as usize, r.tree, Arc::as_ptr(&r.lens) as usize, r.growth.as_ref().map_or(0, |g| 1 + g.grew.len()));
        if self.advice.as_ref().is_some_and(|c| c.id == id) {
            return;
        }
        self.advice_rev += 1;
        let inputs = map_inputs(t, r);
        let lens = inputs.risk.iter().any(|&c| c > 0).then(|| r.lens.clone());
        let growth_lens = (!inputs.growth.is_empty()).then(|| Arc::new(inputs.growth.clone()));
        self.advice = Some(MapAdvice { id, rev: self.advice_rev, inputs, lens, growth_lens });
        self.drawn_once = false;
    }

    /// The treemap's lens from the colour switch: Risk lights what the Advisor found and darkens
    /// the rest, on every tab that shows the map, but not over a scan's live picture (its node
    /// numbers are its own). None when nothing is lit.
    pub fn paint_lens(&self) -> Option<Arc<Vec<u8>>> {
        if self.live.is_some() {
            return None;
        }
        match self.views.paint {
            Paint::Risk => self.advice.as_ref()?.lens.clone(),
            // what grew lights, the rest darkens (1.0.16 colours the treemap by it on every tab)
            Paint::Growth => self.advice.as_ref()?.growth_lens.clone(),
            _ => None,
        }
    }

    /// The colours, reclaimable bytes and risk of every node for the views: the Advisor's report
    /// when there is one for this tree (Risk and Owner colours, what can go), else only the
    /// file types'.
    fn views_cache(&mut self) {
        let Some(t) = self.tree.clone() else { return };
        let paint = self.views.paint;
        let report = self.advice.as_ref().map(|a| a.rev);
        if self.views.cache_holds(self.gen, paint, report) {
            return;
        }
        let empty = HashMap::new();
        let colours = self.scan.as_ref().map_or(&empty, |s| &s.colours);
        let none = MapInputs::default();
        let inputs = self.advice.as_ref().map_or(&none, |a| &a.inputs);
        let growth = (!inputs.growth.is_empty()).then_some(&inputs.growth[..]);
        let out = views::node_colours(&t, paint, &inputs.risk, growth, &inputs.owners, colours);
        self.views.set_cache(self.gen, paint, report, out, inputs.reclaim.clone(), inputs.risk.clone());
    }

    /// Moves the map on to this frame: the layout when it changed, the animation, the view's
    /// shapes, the names. `w` by `h` DIPs is the slot. True while it moves.
    pub fn update(&mut self, w: f32, h: f32, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f32();
        self.last = now;
        self.update_map(w, h, elapsed.min(0.05), elapsed)
    }

    /// [`update`](Self::update) by `dt` seconds (a picture's run plays the motion out by steps).
    pub fn update_by(&mut self, w: f32, h: f32, dt: f32) -> bool {
        self.update_map(w, h, dt, dt)
    }

    fn update_map(&mut self, w: f32, h: f32, dt: f32, elapsed: f32) -> bool {
        if (w, h) != (self.scene.w, self.scene.h) {
            self.invalidate_picks();
            self.scene.w = w;
            self.scene.h = h;
            self.dirty = true;
            self.drawn_once = false;
        }
        if self.waiting() {
            return false;
        }
        if self.dirty {
            self.relayout();
            self.drawn_once = false;
        }
        self.scene.selected = self.selected;
        self.scene.highlight_ext = None;
        self.scene.shrink = None;
        // A selected folder lights up its whole block on the map.
        if self.live.is_none() {
            if let Some(t) = &self.tree {
                let folder = self.selected.filter(|&n| n != self.root && t.nodes.get(n).is_some_and(|n| n.is_dir));
                self.scene.set_hover_folder(t, folder);
            }
        }
        let busy = if self.views_on() {
            self.views_frame()
        } else if self.galaxy_on() {
            self.galaxy.w = self.scene.w;
            self.galaxy.h = self.scene.h;
            self.galaxy.animate = self.scene.animate;
            self.galaxy.selected = self.selected;
            self.galaxy.update(dt)
        } else {
            self.scene.update_with_elapsed(dt, elapsed)
        };
        self.labels = if !self.show_labels {
            Vec::new()
        } else if self.views_on() {
            self.views.out.labels.iter().map(|l| Label { x: l.x, y: l.y, max_w: l.max_w, text: l.text.clone(), strong: l.strong }).collect()
        } else {
            let tree = self.tree.clone();
            let text = |n: usize| self.name_of(n);
            match (self.scene.mode, self.live.is_none(), tree.as_deref()) {
                (Mode::City, true, Some(tree)) => city_labels(self.scene.city_labels(tree, &text), self.scene.h),
                _ => tiles::labels(&self.scene, &self.galaxy, self.galaxy_on(), tree.as_deref(), self.live.as_ref(), &text),
            }
        };
        busy
    }

    /// Build this frame of the view on; true while it moves.
    fn views_frame(&mut self) -> bool {
        let Some(kind) = self.views.kind else { return false };
        self.views_cache();
        if matches!(kind, Kind::Tideline | Kind::TreeRings | Kind::Isobars | Kind::Rose) {
            let base = self.history_base();
            self.views.load_current_history(self.gen, self.tree.clone(), self.taken, base, self.history_wake.clone());
        }
        let Some(t) = self.tree.clone() else { return false };
        let by_alloc = self.by_alloc && self.scan.as_ref().is_some_and(|s| s.alloc.len() == t.nodes.len());
        let alloc: &[u64] = self.scan.as_ref().map_or(&[], |s| &s.alloc);
        let size = |n: usize| if by_alloc { alloc[n] } else { t.nodes[n].size };
        let fmt = |v: u64| listing::size(v);
        let empty = HashMap::new();
        let colours = self.scan.as_ref().map_or(&empty, |s| &s.colours);
        let ext_colour = |e: &str| colours.get(e).map(|&k| views::palette(k)).unwrap_or([0.45, 0.45, 0.48]);
        let f = FrameIn {
            tree: &t,
            gen: self.gen,
            root: self.root,
            animate: self.scene.animate,
            selected: self.selected,
            show_labels: self.show_labels,
            drawn_once: self.drawn_once,
            size: &size,
            fmt: &fmt,
            ext_colour: &ext_colour,
            w: self.scene.w,
            h: self.scene.h,
        };
        self.views.frame_paced(kind, f)
    }

    /// Draw-time scan data, with presence and pulse sampled by the window theme animator.
    pub fn hud_step(&mut self, job: Option<&crate::header::Job>, dt: f32, opacity: f32, pulse: Option<f32>) {
        self.hud_opacity = opacity;
        if let Some(job) = job {
            let s = self.hud.sample(dt, &Live::of(&job.progress), &|_| HUD_W - 28.0, pulse);
            if s.bitmap.is_some() {
                self.hud_pic = s.bitmap;
            }
            self.hud_shown = Some(HudShown { pct: s.pct, files: s.files, folders: s.folders, bytes: s.bytes, rate: s.rate, method: s.method, lanes: s.lanes });
        } else if opacity <= 0.0 {
            self.hud_pic = None;
            self.hud_shown = None;
        }
    }

    // ------------------------------------------------------------------ the renderer

    pub fn prepare_gpu(&mut self, px: (u32, u32), scale: f32, now: Instant) {
        self.gpu_retry.consume_due(now);
        if self.requested_gpu_size != Some((px, scale)) {
            self.requested_gpu_size = Some((px, scale));
            self.gpu_retry.reset();
            self.picture = None;
        }
    }

    /// The budget resets only when the entire frame succeeds.
    fn gpu_ready(&mut self, px: (u32, u32), scale: f32) -> bool {
        if !self.gpu_retry.ready() {
            return false;
        }
        if self.gpu_size == Some((px, scale)) && self.gpu.is_some() {
            return true;
        }
        self.drawn_once = false;
        self.frame_slot = None;
        if let Some(g) = &mut self.gpu {
            if let Err(e) = g.resize_pixels(px, (scale, scale)) {
                let recreate = g.lost() || self.gpu_retry.failures > 0;
                self.gpu_failed(e, Duration::from_millis(100));
                if recreate {
                    self.drop_gpu();
                }
                return false;
            }
        } else {
            match Gpu::new_pixels(px, (scale, scale)) {
                Ok(mut g) => {
                    g.pixel_for_pixel();
                    if let Err(e) = g.set_samples(self.aa) {
                        // The previous targets still work after a failed AA allocation.
                        eprintln!("antialiasing: {e}");
                    }
                    self.gpu = Some(g);
                    self.attached = None;
                }
                Err(e) => {
                    self.gpu_failed(e, Duration::from_secs(1));
                    return false;
                }
            }
        }
        self.gpu_size = Some((px, scale));
        true
    }

    fn gpu_failed(&mut self, error: String, delay: Duration) {
        eprintln!("map renderer: {error}");
        self.frame_slot = None;
        self.presented = None;
        self.gpu_error = Some(error);
        self.gpu_retry.fail(Instant::now(), delay);
    }

    fn drop_gpu(&mut self) {
        self.gpu = None;
        self.attached = None;
        self.gpu_size = None;
        self.drawn_once = false;
        self.presented = None;
        self.frame_slot = None;
    }

    /// Hands the swap chain to the composition layer's visual when it is not on the layer's
    /// current target (a new swap chain, a rebuilt layer). True when it is shown there.
    pub fn attach(&mut self, cx: &mut mdshared_ui::host::Cx<'_, crate::Msg>) -> bool {
        let (Some(layer), Some(g)) = (self.layer, &self.gpu) else { return false };
        let Ok(target) = cx.layer_target(layer) else { return false };
        if self.attached == Some(target.generation) {
            return true;
        }
        use windows::core::Interface;
        use windows::Win32::Graphics::DirectComposition::IDCompositionVisual;
        // SAFETY: the host lends a live IDCompositionVisual2* (an IDCompositionVisual) until the
        // layer is removed or LayersRebuilt arrives; it is borrowed for this call and cloned.
        let visual = unsafe { IDCompositionVisual::from_raw_borrowed(&target.visual) }.cloned();
        let Some(visual) = visual else { return false };
        // SAFETY: SetContent takes the swap chain (a COM object this map owns) as the visual's content.
        let set = unsafe { visual.SetContent(g.swap_chain()) };
        match set.and_then(|()| cx.commit_layers().map_err(|e| windows::core::Error::new(windows::core::HRESULT(-1), e.to_string()))) {
            Ok(()) => {
                self.attached = Some(target.generation);
                true
            }
            Err(e) => {
                eprintln!("map layer: {e}");
                false
            }
        }
    }

    /// The layers were made again (a lost device of the host's): the swap chain goes on the new
    /// target at the next frame.
    pub(crate) fn layers_rebuilt(&mut self, target: MapLayer) -> bool {
        self.attached = None;
        match target {
            MapLayer::Absent => {
                self.layer_create_retry.reset();
                true
            }
            // A usable target lets the renderer try again. Automatic rebuilds can follow
            // failed composition, so only a composed frame clears that separate budget.
            MapLayer::Ready(_) => {
                self.gpu_retry.reset();
                false
            }
            MapLayer::Down => false,
        }
    }

    pub fn rearm_retries(&mut self) {
        self.layer_retry.reset();
        self.layer_create_retry.reset();
        self.gpu_retry.reset();
    }

    pub fn layer_failed(&mut self, now: Instant) {
        self.attached = None;
        self.layer_retry.fail(now, Duration::from_millis(500));
    }

    /// Draws the 3D frame if it moved or was never drawn, into the swap chain (and reads it
    /// back for a picture when `read_back`). `w` by `h` DIPs at `scale` is the slot. Answers
    /// whether a frame was drawn.
    pub fn draw_frame(&mut self, slot: Rect, px: (u32, u32), scale: f32, busy: bool, read_back: bool) -> bool {
        self.prepare_gpu(px, scale, Instant::now());
        if self.waiting() || slot.w < 8.0 || slot.h < 8.0 {
            self.presented = None;
            self.frame_slot = None;
            return false;
        }
        if !self.gpu_ready(px, scale) {
            self.presented = None;
            return false;
        }
        if !(busy || !self.drawn_once || read_back) {
            self.presented = Some(slot);
            self.frame_slot = Some(slot);
            return false;
        }
        self.presented = None;
        self.drawn_once = false;
        let now = Instant::now();
        let g = self.gpu.as_ref().unwrap();
        // The swap chain's waitable object says a frame is free. A frame slot that never comes
        // back would stop the map for good: after a quarter second without one it is drawn
        // anyway (Present then waits a frame at most).
        let ready = g.ready();
        let stalled = if ready { None } else { Some(*self.stalled.get_or_insert(now)) };
        self.stalled = stalled;
        let overdue = stalled.is_some_and(|t| now - t >= std::time::Duration::from_millis(250));
        if overdue {
            self.stalled = None;
        }
        if !(ready || read_back || overdue) {
            return false;
        }
        let views = self.views_on();
        let galaxy = self.galaxy_on();
        let (vp, eye) = if views { (self.views.vp, self.views.eye) } else if galaxy { (self.galaxy.vp, self.galaxy.eye) } else { (self.scene.vp, self.scene.eye) };
        let flat = views && !self.views.kind.is_some_and(|k| k.is_3d());
        let mirror = self.mirror && self.scene.tilt_on && !galaxy && !views;
        let frame = Frame {
            vp,
            eye,
            light: tiles::LIGHT,
            size: [self.scene.w, self.scene.h],
            cushion: self.scene.cushion,
            time: tiles::frame_time(),
            mirror,
            floor: mirror.then(|| tiles::floor(self.scene.mode, self.scene.w, self.scene.h)),
            instances: if galaxy || views { &[] } else { &self.scene.instances },
            stars: if galaxy && !views { &self.galaxy.instances } else { &[] },
            right: self.galaxy.right,
            up: self.galaxy.up,
            // the names are the toolkit's, drawn over the frame
            labels: &[],
            mesh: if views { &self.views.out.tris } else { &[] },
            lines: if views { &self.views.out.lines } else { &[] },
            mesh_2d: flat,
        };
        let g = self.gpu.as_mut().unwrap();
        g.want_capture = read_back;
        if let Err(e) = g.render_checked(&frame) {
            let lost = g.lost();
            self.gpu_failed(e, Duration::from_millis(100));
            if lost {
                self.drop_gpu();
            }
            return false;
        }
        if read_back {
            let Some(capture) = g.captured.take() else {
                self.gpu_failed("No map picture was captured".into(), Duration::from_millis(100));
                return false;
            };
            self.picture = Some(capture);
        }
        self.gpu_retry.reset();
        self.gpu_error = None;
        self.frames += 1;
        self.drawn_once = true;
        self.presented = Some(slot);
        self.frame_slot = Some(slot);
        true
    }

    // ------------------------------------------------------------------ the pointer

    /// The node at `(x, y)` of the slot (DIPs), never one the tree does not have.
    pub fn node_at(&self, x: f32, y: f32) -> Option<usize> {
        if self.live.is_some() || self.presented.is_none() {
            return None;
        }
        let len = self.tree.as_ref().map_or(0, |t| t.nodes.len());
        let n = if self.views_on() {
            self.views.out.pick(x, y)
        } else if self.galaxy_on() {
            self.galaxy.pick(x, y)
        } else {
            self.scene.hit_displayed(x, y).filter(|&n| n != FREE)
        };
        n.filter(|&n| n < len)
    }

    /// The pointer moved over the map to `(x, y)` of the slot. `rotate`: the left button held
    /// (turns the city, the galaxy and the 3D views); `pan`: the middle or right button held
    /// (drags the view). Answers whether anything shown changed.
    pub fn hover_at(&mut self, x: f32, y: f32, rotate: bool, pan: bool) -> bool {
        let (dx, dy) = self.track_pointer(x, y, rotate || pan);
        if self.presented.is_none() {
            return false;
        }
        if rotate && self.scene.mode == Mode::City {
            self.scene.drag(dx, dy);
        }
        let before = (self.tip.map(|t| t.0), self.tip_text.as_ref().map(|t| t.0.clone()), self.path_line.clone());
        if self.views_on() {
            if rotate {
                self.views.turn(dx, dy);
            }
            let n = self.views.out.pick(x, y).filter(|&n| self.tree.as_ref().is_some_and(|t| n < t.nodes.len()));
            if n.is_none() {
                if let Some(tip) = self.views.out.tip_at(x, y).map(str::to_string) {
                    self.views.hover = None;
                    self.tip = None;
                    self.path_line = tip.clone();
                    self.tip_text = Some((tip, x, y));
                    return true;
                }
            }
            self.tip_text = None;
            self.views.hover = n;
            self.path_line = match n {
                Some(n) => {
                    let t = self.tree.as_ref().unwrap();
                    let fmt = |b: u64| listing::size(b);
                    let extra = self.views.out_note(n, t, &fmt);
                    format!("{}   ({}){extra}", t.path_of(n).display(), listing::size(t.nodes[n].size))
                }
                None => self.root_line(),
            };
            self.tip = n.map(|n| (n, x, y));
            return rotate || before != (self.tip.map(|t| t.0), None, self.path_line.clone()) || self.tip.is_some();
        }
        if pan && !self.galaxy_on() {
            self.scene.pan(x, y, dx, dy);
        }
        if self.galaxy_on() {
            if rotate {
                self.galaxy.drag(dx, dy);
            }
            if pan {
                self.galaxy.pan(x, y, dx, dy);
            }
            let n = self.galaxy.pick(x, y).filter(|&n| self.tree.as_ref().is_some_and(|t| n < t.nodes.len()));
            self.galaxy.hover = n;
            if let Some(t) = &self.tree {
                self.path_line = match n {
                    Some(n) => {
                        let kind = if t.nodes[n].is_dir { "" } else { "   planet" };
                        format!("{}   ({}){kind}", t.path_of(n).display(), listing::size(t.nodes[n].size))
                    }
                    None => t.path_of(self.root).display().to_string(),
                };
            }
            self.tip = n.map(|n| (n, x, y));
            self.tip_text = None;
            return true;
        }
        let n = self.scene.pointer_displayed(x, y);
        self.tip_text = None;
        if self.live.is_some() {
            self.tip = None;
            return before.0.is_some();
        }
        if n == Some(FREE) {
            let free = self.free.unwrap_or(0);
            self.path_line = format!("Free space   ({})", listing::size(free));
            self.tip = None;
            self.tip_text = Some((self.path_line.clone(), x, y));
            return true;
        }
        let n = n.filter(|&n| self.tree.as_ref().is_some_and(|t| n < t.nodes.len()));
        if let (Some(t), Some(n)) = (&self.tree, n) {
            self.path_line = format!("{}   ({})", t.path_of(n).display(), listing::size(t.nodes[n].size));
        } else {
            self.path_line = self.root_line();
        }
        self.tip = n.map(|n| (n, x, y));
        // the tiles lift under the pointer: the scene moves
        true
    }

    /// The pointer left the map.
    pub fn leave(&mut self) {
        self.scene.leave();
        self.galaxy.hover = None;
        self.views.hover = None;
        self.tip = None;
        self.tip_text = None;
        self.path_line = self.root_line();
    }

    pub fn track_pointer(&mut self, x: f32, y: f32, held: bool) -> (f32, f32) {
        let (px, py) = std::mem::replace(&mut self.last_pointer, (x, y));
        let (dx, dy) = (x - px, y - py);
        if held {
            self.drag_dist += dx.hypot(dy);
        }
        (dx, dy)
    }

    /// A button went down on the map.
    pub fn press_at(&mut self, x: f32, y: f32) {
        self.last_pointer = (x, y);
        self.drag_dist = 0.0;
    }

    /// Double-click at `(x, y)` of the slot: zoom into the folder one level below the map's root
    /// (Lens re-centres instead). True when the map changed.
    pub fn zoom_at(&mut self, x: f32, y: f32) -> bool {
        if self.views_on() {
            let picked = if self.views.kind == Some(Kind::Lens) { self.node_at(x, y) } else { None };
            if self.views.double(picked) {
                return true;
            }
        }
        let Some(n) = self.node_at(x, y) else { return false };
        self.scene.reset_view();
        self.galaxy.reset_view();
        let Some(t) = self.tree.clone() else { return false };
        if self.views_on() {
            // the root itself (a centre, a base bar) goes up; anything else is gone into
            let target = if n == self.root { t.nodes[n].parent } else if t.nodes[n].is_dir { Some(n) } else { t.nodes[n].parent };
            return self.set_root(target);
        }
        if self.galaxy_on() {
            // fly into the star's folder (a planet's folder for a file)
            let target = if t.nodes[n].is_dir { Some(n) } else { t.nodes[n].parent };
            return self.set_root(target);
        }
        let mut c = n;
        while let Some(p) = t.nodes[c].parent {
            if p == self.root {
                break;
            }
            c = p;
        }
        if t.nodes[c].is_dir && c != self.root {
            return self.set_root(Some(c));
        }
        false
    }

    fn set_root(&mut self, to: Option<usize>) -> bool {
        match to.filter(|&f| f != self.root) {
            Some(f) => {
                self.root = f;
                self.invalidate_picks();
                self.render();
                true
            }
            None => false,
        }
    }

    /// File > Zoom in Treemap: into the folder of the picked row (or the root).
    pub fn zoom_in(&mut self) -> bool {
        let Some(t) = self.tree.clone() else { return false };
        let to = sprawl_shell::commands_logic::map_folder(&t, self.selected.unwrap_or(ROOT));
        self.root = to;
        self.invalidate_picks();
        self.render();
        true
    }

    /// File > Zoom out Treemap: up a folder.
    pub fn zoom_out(&mut self) -> bool {
        let parent = self.tree.as_ref().and_then(|t| t.nodes[self.root].parent);
        self.set_root(parent)
    }

    /// The row menu's Show on Treemap: the map's root becomes the row's folder.
    pub fn show_here(&mut self, n: usize) -> bool {
        let Some(t) = self.tree.clone() else { return false };
        if n >= t.nodes.len() {
            return false;
        }
        self.root = sprawl_shell::commands_logic::map_folder(&t, n);
        self.invalidate_picks();
        self.scene.reset_view();
        self.galaxy.reset_view();
        self.render();
        true
    }

    /// Mouse wheel over the map: the camera zooms; past the whole map it goes up a folder, and
    /// in it into the folder under the pointer.
    pub fn wheel_at(&mut self, x: f32, y: f32, delta: i32) -> bool {
        if self.views_on() {
            if self.views.wheel(delta) {
                return true;
            }
            return if delta > 0 { self.zoom_at(x, y) } else { self.zoom_out() };
        }
        if self.galaxy_on() {
            self.galaxy.zoom(x, y, delta);
            return true;
        }
        if self.scene.view_zoom(x, y, delta) {
            return true;
        }
        let moved = if delta > 0 { self.zoom_at(x, y) } else { self.zoom_out() };
        self.scene.reset_view();
        moved
    }

    // ------------------------------------------------------------------ the bar

    /// Switch between the treemap, the city and the galaxy (a view off).
    pub fn set_mode(&mut self, mode: Mode) {
        let was_view = self.views.kind.is_some();
        if was_view {
            self.set_view(None);
        }
        if self.scene.mode == mode && !was_view {
            return;
        }
        self.scene.mode = mode;
        self.scene.reset_view();
        self.galaxy.reset_view();
        // Tiles change shape (folders become buildings), so start the layout afresh.
        self.scene.clear();
        self.invalidate_picks();
        self.render();
    }

    /// Switch to view `k` (None: back to the treemap, city or galaxy).
    pub fn set_view(&mut self, k: Option<Kind>) {
        self.views.kind = k;
        self.views.hover = None;
        self.views.shown = None;
        self.views.cam = views::Cam::default();
        if k.is_some() {
            // the history plays on the treemap
            self.hist_close();
        }
        self.invalidate_picks();
        self.render();
    }

    /// The colour switch.
    pub fn set_paint(&mut self, p: Paint) {
        self.views.paint = p;
        self.render();
    }

    /// Waffle's "only what can go" switch.
    pub fn only_toggle(&mut self) {
        self.views.waffle_only = !self.views.waffle_only;
        self.render();
    }

    /// The setting key and value the bar's last switch keeps (`view`, `paint`).
    pub fn view_setting(&self) -> (&'static str, &'static str) {
        match self.views.kind {
            Some(k) => ("view", ALL.iter().find(|a| a.0 == k).map_or("ModeMap", |a| a.1)),
            None => (
                "view",
                match self.scene.mode {
                    Mode::Map => "ModeMap",
                    Mode::City => "ModeCity",
                    Mode::Galaxy => "ModeGalaxy",
                },
            ),
        }
    }

    pub fn paint_setting(&self) -> &'static str {
        PAINTS.iter().find(|x| x.0 == self.views.paint).map_or("PaintTypes", |x| x.1)
    }

    /// Colours and Tweaks act on the treemap alone.
    pub fn tweaks_apply(&self) -> bool {
        self.scene.mode == Mode::Map && self.views.kind.is_none()
    }

    /// The More views menu, as 1.0.16's: a group's name, its views ("Rings: one ring per folder
    /// level"), and the last group in a submenu.
    pub fn more_menu(anchor: Rect, look: mdshared_ui::menu::Look) -> Cascade<MapCmd> {
        let view = |k: Kind| Item::new(MapCmd::View(k), format!("{}: {}", k.name(), k.short()));
        let mut nodes = Vec::new();
        for (g, (group, kinds)) in GROUPS.iter().enumerate() {
            if g + 1 == GROUPS.len() {
                let item = Item::new(MapCmd::Off, *group).sep();
                nodes.push(Node::submenu(item, kinds.iter().map(|&k| Node::new(view(k))).collect()));
            } else {
                // the group's name: a row that is off
                let mut head = Item::new(MapCmd::Off, *group).enabled(false);
                if g > 0 {
                    head = head.sep();
                }
                nodes.push(Node::new(head));
                nodes.extend(kinds.iter().map(|&k| Node::new(view(k))));
            }
        }
        Cascade::new(nodes, anchor).with_look(look)
    }

    /// The Colour menu: Types, Risk, Owner, Growth, the one in force ticked.
    pub fn colour_menu(&self, anchor: Rect, look: mdshared_ui::menu::Look) -> Cascade<MapCmd> {
        let nodes = PAINTS.iter().map(|&(p, _, name)| Node::new(Item::new(MapCmd::Paint(p), name).checked(p == self.views.paint))).collect();
        Cascade::new(nodes, anchor).with_look(look)
    }

    /// Opens the bar's menu for `item` (More views, Colour) under its button, as drawn last.
    pub fn open_menu(&mut self, item: BarItem, look: mdshared_ui::menu::Look, high_contrast: bool) -> bool {
        let Some(&(_, r)) = self.bar_rects.iter().find(|(i, _)| *i == item) else { return false };
        let menu = match item {
            BarItem::More => MapView::more_menu(r, look),
            BarItem::Paint => self.colour_menu(r, look),
            _ => return false,
        };
        self.tip = None;
        self.menu = Some((item, menu.high_contrast(high_contrast)));
        true
    }

    /// [`open_menu`](Self::open_menu) for a picture: the menu as the pointer leaves it, with
    /// its first choice lit.
    pub fn open_menu_for_picture(&mut self, item: BarItem, look: mdshared_ui::menu::Look) {
        if self.open_menu(item, look, false) {
            if let Some((_, m)) = &mut self.menu {
                let _ = m.key(&mdshared_ui::keys::KeyName::Down);
            }
        }
    }

    /// What More views says: "More views", or the view on.
    pub fn more_label(&self) -> &'static str {
        self.views.kind.map_or("More views", |k| k.name())
    }

    /// What the colour switch says.
    pub fn paint_label(&self) -> String {
        format!("Colour: {}", PAINTS.iter().find(|x| x.0 == self.views.paint).map_or("", |x| x.2))
    }

    // ------------------------------------------------------------------ History

    /// History in the bar: opens the panel at Now over the treemap, or closes it. `snapshots_off`
    /// is Settings > History's switch. Answers what the footer should say when nothing opens.
    pub fn hist_toggle(&mut self, snapshots_off: bool) -> Option<String> {
        if self.hist.is_some() {
            self.hist_close();
            return None;
        }
        // the history plays on the treemap
        if self.views.kind.is_some() {
            self.set_view(None);
            self.set_mode(Mode::Map);
        }
        let Some(t) = self.tree.clone() else {
            return Some("Scan something first: the history shows how it changed between scans.".into());
        };
        let base = self.history_base()?;
        let entries = history_logic::earlier_entries(&base, &t, self.taken);
        if entries.is_empty() {
            return Some(history_logic::no_earlier_scans(snapshots_off).into());
        }
        let n = entries.len();
        self.hist = Some(Hist::new(entries, self.gen));
        self.hist_seek(n);
        None
    }

    pub fn history_base(&self) -> Option<std::path::PathBuf> {
        match &self.history_source {
            HistorySource::Profile => sprawl_advisor::history::base_dir(),
            HistorySource::Fixture(dir) => dir.clone(),
        }
    }

    pub fn hist_close(&mut self) {
        self.history_deadline = None;
        if self.hist.take().is_some() {
            self.sliding = false;
            self.render();
        }
    }

    /// Go to position `pos` (0..=entries, the last is now). Shown at once when its snapshots
    /// are read already; otherwise the map stays on the last one shown until they are.
    pub fn hist_seek(&mut self, pos: usize) {
        let Some(h) = &mut self.hist else { return };
        if self.tree.is_none() || self.gen != h.generation() {
            self.hist_close();
            return;
        }
        let (pos, ready) = h.hist_seek(pos);
        if ready {
            self.hist_show(pos);
        } else {
            self.hist_text.when = h.reading_when(pos);
            self.hist_text.info = "Reading that scan from History...".into();
        }
        self.hist_fetch();
    }

    fn hist_fetch(&mut self) {
        let Some(t) = self.tree.clone() else { return };
        let Some(h) = self.hist.as_mut() else { return };
        if h.hist_fetch_with_wake(t, self.filter.clone(), self.history_wake.clone()) {
            self.history_deadline = Some(Instant::now() + Duration::from_secs(30));
        }
    }

    fn hist_show(&mut self, pos: usize) {
        let Some(h) = &mut self.hist else { return };
        let (when, shown) = h.hist_show(pos, |_, _| {});
        self.hist_text.when = when;
        let t = self.tree.clone().unwrap();
        let h = self.hist.as_ref().unwrap();
        let mut info = String::new();
        let grew = shown.details(&t, h, self.root, |i| info = i.to_string());
        self.hist_text.info = info;
        self.hist_text.grew = grew;
        self.render();
    }

    /// Each frame: snapshots read meanwhile, and the time-lapse's next step. True while the
    /// panel waits for something or plays (the window keeps drawing).
    pub fn hist_tick(&mut self) -> Option<String> {
        self.hist_tick_at(Instant::now())
    }

    pub(crate) fn hist_tick_at(&mut self, now: Instant) -> Option<String> {
        let h = self.hist.as_mut()?;
        let got = h.hist_receive();
        if !h.is_reading() {
            self.history_deadline = None;
        }
        if let Err(said) = self.hist_apply_batch(got) {
            return Some(said);
        }
        let h = self.hist.as_ref()?;
        let pos = h.position();
        if h.shown_ready(pos) {
            self.hist_show(pos);
        }
        if self.history_deadline.is_some_and(|at| at <= now) {
            self.hist_close();
            return Some("History timed out reading a snapshot. Open History to retry.".into());
        }
        self.hist_fetch();
        let h = self.hist.as_mut()?;
        if let Some((next, _ended)) = h.hist_tick() {
            self.hist_seek(next);
        }
        None
    }

    fn hist_apply_batch(&mut self, got: Vec<history_logic::SnapshotRead>) -> Result<(), String> {
        for (i, w) in got {
            match w {
                Some(w) => {
                    if let Some(h) = &mut self.hist {
                        h.hist_cache(i, w);
                    }
                }
                None => {
                    let Some(h) = &mut self.hist else { break };
                    let Some(alive) = h.hist_drop(i) else { continue };
                    if alive == 0 {
                        let lost = h.unreadable_count();
                        self.hist_close();
                        return Err(history_logic::unreadable_line(lost, true));
                    }
                    let pos = h.position();
                    self.hist_seek(pos);
                    // hist_drop invalidated every remaining index from this worker.
                    break;
                }
            }
        }
        Ok(())
    }

    /// Play: steps through the scans, from the first when at Now.
    pub fn hist_play(&mut self) {
        let Some(h) = &mut self.hist else { return };
        let (_, restart) = h.hist_play();
        if restart {
            self.hist_seek(0);
        }
    }

    /// Where the slider stands and its last position (Now): the earlier scans are positions
    /// 0 to n - 1.
    pub fn hist_slider(&self) -> Option<(usize, usize)> {
        let h = self.hist.as_ref()?;
        Some((h.position(), h.len()))
    }
}

/// The canonical letter of a whole-drive scan. This is purely lexical, even for an offline drive.
pub fn scan_drive(path: &Path) -> Option<String> {
    let mut parts = path.components();
    let Component::Prefix(prefix) = parts.next()? else { return None };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else { return None };
    matches!(parts.next(), None | Some(Component::RootDir)).then_some(())?;
    parts.next().is_none().then(|| format!("{}:\\", char::from(letter.to_ascii_uppercase())))
}

/// The scan panel's width (1.0.16's Hud: 336 DIPs).
pub const HUD_W: f32 = 336.0;
/// The History panel's width (1.0.16's: 440 DIPs).
pub const HIST_W: f32 = 440.0;

// Keep the reference's 16-DIP clearance. At fractional projected coordinates, give a
// district up to two DIPs to clear a near miss before dropping its name.
fn city_labels(labels: Vec<Label>, height: f32) -> Vec<Label> {
    let mut kept: Vec<Label> = Vec::new();
    for mut label in labels {
        let offsets: &[f32] = if label.strong { &[0.0, 0.5, -0.5, 1.0, -1.0, 2.0, -2.0] } else { &[0.0] };
        if let Some(y) = offsets.iter().map(|dy| label.y + dy).find(|&y| {
            (y == label.y || (y >= 0.0 && y + 16.0 <= height))
                && !kept.iter().any(|k| label.x < k.x + k.max_w && k.x < label.x + label.max_w && (y - k.y).abs() < 16.0)
        }) {
            label.y = y;
            kept.push(label);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header::Job;
    use crate::listing::tests::tree_of;

    fn drive_job() -> Job {
        Job { subject: r"X:\".into(), progress: sprawl_core::Progress::new(), started: Instant::now() }
    }

    #[test]
    fn sync_keeps_running_while_a_drive_space_query_waits_and_fails() {
        let mut map = MapView::new(Default::default());
        let job = drive_job();
        let ui_thread = std::thread::current().id();
        let (entered, started) = mpsc::channel();
        let (release, waiting) = mpsc::channel();
        let timeout = Duration::from_secs(5);
        map.scan_started(Some(&job.subject), None, move |path| {
            assert_ne!(std::thread::current().id(), ui_thread);
            assert_eq!(path, Path::new(r"X:\"));
            entered.send(()).unwrap();
            waiting.recv_timeout(timeout).unwrap();
            None
        });
        started.recv_timeout(timeout).unwrap();
        map.sync(None, Some(&job), None, None);
        assert!(map.live.is_some());
        assert_eq!(map.hud.expected_bytes, 0);
        assert!(map.scan_space.is_some());
        release.send(()).unwrap();
        let deadline = Instant::now() + timeout;
        while map.scan_space.is_some() {
            assert!(Instant::now() < deadline, "the failed space query was never retired");
            map.sync(None, Some(&job), None, None);
            std::thread::yield_now();
        }
        assert_eq!(map.hud.expected_bytes, 0);
    }

    #[test]
    fn a_late_space_result_cannot_reach_the_next_scan_of_the_same_drive() {
        let mut map = MapView::new(Default::default());
        let old = drive_job();
        let (old_result, old_rx) = mpsc::channel();
        map.scan_space = Some(old_rx);
        map.sync(None, Some(&old), None, None);
        map.hud_step(Some(&old), 0.1, 0.5, Some(0.5));

        let current = drive_job();
        map.scan_started(Some(&current.subject), Some((100, 20)), |_| panic!("space is already known"));
        assert!(old_result.send(Some((100, 50))).is_err());
        map.sync(None, Some(&current), None, None);
        assert_eq!(map.hud.expected_bytes, 80);
        assert_eq!(map.hud_opacity, 0.0);
        assert!(map.scan_space.is_none());
    }

    #[test]
    fn a_space_result_updates_the_live_hud_without_resetting_it() {
        let mut map = MapView::new(Default::default());
        let job = drive_job();
        let (result, rx) = mpsc::channel();
        map.scan_space = Some(rx);
        map.sync(None, Some(&job), None, None);
        map.hud_step(Some(&job), 0.1, 0.5, Some(0.5));
        let opacity = map.hud_opacity;
        result.send(Some((150, 30))).unwrap();
        map.sync(None, Some(&job), None, None);
        assert_eq!(map.hud.expected_bytes, 120);
        assert_eq!(map.hud_opacity, opacity);
    }

    #[test]
    fn old_history_indexes_are_discarded_after_renumbering() {
        let base = crate::tests::history_fixture();
        let mut map = MapView::new(Default::default());
        let tree = Arc::new(tree_of(&[("file.bin", 0, 15, false)]));
        map.tree_changed(Some(&tree), false);
        let mut entries = history_logic::earlier_entries(base.path(), &tree, map.taken);
        let entry = entries.pop().unwrap();
        let history = Hist::new(vec![entry.clone(), entry.clone(), entry], map.gen);
        map.hist = Some(history);
        let old = sprawl_advisor::history::Then { laid: vec![900; 2], ..Default::default() };
        map.hist_apply_batch(vec![(0, None), (1, Some((old, true)))]).unwrap();
        let h = map.hist.as_mut().unwrap();
        assert_eq!(h.len(), 2);
        h.hist_cache(0, (sprawl_advisor::history::Then { laid: vec![100; 2], ..Default::default() }, true));
        assert!(!h.hist_seek(1).1, "the old second result now refers to the wrong entry");
    }

    #[test]
    fn a_city_district_survives_a_near_overlap_without_reducing_clearance() {
        let label = |text: &str, x, y, strong| Label { text: text.into(), x, y, max_w: 142.0, strong };
        let labels = city_labels(vec![label("Music", 821.0, 194.3, true), label("Documents", 899.0, 210.0, true), label("Nested", 899.0, 211.0, false)], 258.0);
        assert_eq!(labels.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Music", "Documents"]);
        assert!(labels[1].y - labels[0].y >= 16.0);
    }

    #[test]
    fn expired_gpu_retry_is_consumed_while_the_tree_prepares() {
        let mut map = MapView::new(Default::default());
        let tree = Arc::new(tree_of(&[]));
        map.tree_changed(Some(&tree), false);
        map.prepare_gpu((100, 100), 1.0, Instant::now());
        let due = Instant::now() - Duration::from_secs(2);
        map.gpu_retry.fail(due, Duration::from_secs(1));
        assert!(map.waiting());
        assert!(!map.draw_frame(Rect::new(0.0, 0.0, 100.0, 100.0), (100, 100), 1.0, false, false));
        assert_eq!(map.gpu_retry.deadline(), None);
        for _ in 0..2 {
            map.gpu_retry.fail(due, Duration::from_secs(1));
        }
        assert!(map.gpu_retry.exhausted());
        assert_eq!(map.gpu_retry.deadline(), None);
        map.prepare_gpu((110, 100), 1.0, Instant::now());
        assert!(map.gpu_retry.ready(), "a size change re-arms recovery");
    }
}
