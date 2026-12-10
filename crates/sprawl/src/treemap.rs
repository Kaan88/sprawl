//! The treemap panel: keeps the GPU renderer and the scene in step with the window, lays out
//! the scanned tree (or the live picture while a scan runs) and handles the mouse over it.

use std::time::Instant;

use sprawl_core::ROOT;
use windows_core::Interface;

use crate::bindings::Microsoft::UI::Xaml::Controls::{ScrollViewer, SwapChainPanel};
use crate::bindings::Microsoft::UI::Xaml::FrameworkElement;
use crate::gpu::{Frame, Gpu};
use crate::scene::{ext_key, Mode, Scene, CITY_DEPTH, FREE};
use crate::state::{find, text, State, View};
use crate::paint;

/// The XAML panel's own interface, for handing it the map's swap chain.
#[windows_core::interface("63aad0b8-7c24-40ff-85a8-640d944cc325")]
unsafe trait ISwapChainPanelNative: windows_core::IUnknown {
    fn SetSwapChain(&self, swapchain: *mut std::ffi::c_void) -> windows_core::HRESULT;
}

/// The renderer (sprawl-map's) with its swap chain handed to the XAML panel.
fn gpu_on_panel(panel: &windows_core::IUnknown, w: f32, h: f32, scale: (f32, f32)) -> Result<Gpu, String> {
    let gpu = Gpu::new(w, h, scale)?;
    unsafe {
        let native: ISwapChainPanelNative = windows_core::Interface::cast(panel).map_err(|e| format!("ISwapChainPanelNative: {e}"))?;
        native.SetSwapChain(windows::core::Interface::as_raw(gpu.swap_chain())).ok().map_err(|e| format!("SetSwapChain: {e}"))?;
    }
    Ok(gpu)
}

/// While a scan runs the map shows the root's top-level entries growing as they are found.
pub(crate) use sprawl_map::tiles::LiveMap;

pub(crate) struct MapView {
    pub(crate) panel: SwapChainPanel,
    pub(crate) gpu: Option<Gpu>,
    pub(crate) gpu_error: Option<String>,
    pub(crate) scene: Scene,
    pub(crate) dirty: bool,
    pub(crate) dims: (f32, f32, f32, f32),
    pub(crate) last: Instant,
    pub(crate) drawn_once: bool,
    pub(crate) live: Option<LiveMap>,
    pub(crate) by_alloc: bool,
    pub(crate) show_labels: bool,
    pub(crate) show_free: bool,
    /// Free bytes of the scanned drive, when a whole drive was scanned.
    pub(crate) free: Option<u64>,
    pub(crate) cushion_strength: f32,
    pub(crate) mirror: bool,
    /// How far the pointer moved with the middle or right button down since it was pressed
    /// (a right click that barely moved opens the menu).
    pub(crate) drag_dist: f64,
    /// Antialiasing samples per pixel for the 3D views (1 = off).
    pub(crate) aa: u32,
    pub(crate) last_pointer: (f64, f64),
    pub(crate) galaxy: crate::galaxy::Galaxy,
    pub(crate) capture: Option<std::path::PathBuf>,
    /// The other views (rings, flame stack, ...), when one is on.
    pub(crate) views: crate::views::Views,
    /// Resizes of the swap chain that failed in a row (after a few, the GPU side is made again).
    pub(crate) resize_fails: u32,
    /// Since when the map has wanted to draw and the swap chain has had no frame free.
    pub(crate) stalled: Option<Instant>,
}

impl MapView {
    pub(crate) fn new(panel: SwapChainPanel) -> Self {
        MapView {
            panel,
            gpu: None,
            gpu_error: None,
            scene: Scene::default(),
            dirty: true,
            dims: (0.0, 0.0, 1.0, 1.0),
            last: Instant::now(),
            drawn_once: false,
            live: None,
            by_alloc: false,
            show_labels: true,
            show_free: false,
            free: None,
            cushion_strength: 1.0,
            mirror: true,
            drag_dist: 0.0,
            aa: 4,
            last_pointer: (0.0, 0.0),
            galaxy: crate::galaxy::Galaxy::default(),
            capture: None,
            views: crate::views::Views::default(),
            resize_fails: 0,
            stalled: None,
        }
    }
}

/// dev: `SPRAWL_MAP_SCALE=1.5` pictures the map as a display at 150 % would: its panel is drawn
/// 1.5 times as big (a ScaleTransform, ui.rs) and laid out at 1/1.5 of its room (`frame`), so
/// it still fills the room and XAML itself reports a composition scale of 1.5 for the swap chain
/// to follow. (`SPRAWL_SCALE` magnifies the whole page instead, and the map is then out of the
/// picture.)
pub(crate) fn map_scale_override() -> Option<f64> {
    thread_local! {
        static K: Option<f64> = std::env::var("SPRAWL_MAP_SCALE").ok().and_then(|v| v.parse::<f64>().ok()).filter(|k| *k >= 0.5 && (*k - 1.0).abs() > 1e-3);
    }
    K.with(|k| *k)
}


impl State {
    /// Ask for a new layout on the next frame (tree, root, units or options changed).
    pub(crate) fn render_map(&mut self) {
        self.map.dirty = true;
        if let Some(t) = &self.tree {
            text(&self.root, "MapPath", &format!("{}", t.path_of(self.map_root).display()));
        }
    }

    /// The galaxy replaces the treemap once a scan has finished.
    pub(crate) fn galaxy_on(&self) -> bool {
        self.map.scene.mode == Mode::Galaxy && self.map.live.is_none() && self.tree.is_some()
    }

    fn relayout(&mut self) {
        // History panel: sizes as they were then, colours by what changed since the snapshot before.
        let (hist_display, hist_base) = self.hist_view().unwrap_or((None, None));
        let galaxy = self.galaxy_on();
        let m = &mut self.map;
        let free = if m.show_free && self.map_root == ROOT { m.free } else { None };
        // the layout's rules are sprawl-map's
        sprawl_map::tiles::relayout(
            &mut m.scene,
            &mut m.galaxy,
            sprawl_map::tiles::Input {
                galaxy,
                tree: self.tree.as_deref(),
                live: m.live.as_ref(),
                root: self.map_root,
                alloc: &self.alloc,
                by_alloc: m.by_alloc,
                colours: &self.colours,
                free,
                hist_display: hist_display.as_deref().map(Vec::as_slice),
                hist_base: hist_base.as_deref().map(Vec::as_slice),
            },
        );
        m.dirty = false;
    }

    /// Called once per composition frame.
    pub(crate) fn frame(&mut self) {
        let now = Instant::now();
        // dev (SPRAWL_TIMING): frames that took long, and long gaps between frames (layout,
        // a handler on the UI thread)
        struct Slow(Instant);
        impl Drop for Slow {
            fn drop(&mut self) {
                if self.0.elapsed().as_millis() >= 16 {
                    crate::state::timing("slow frame", self.0);
                }
            }
        }
        let _slow = Slow(now);
        // dev (SPRAWL_TIMING): where a long frame's time went (bench.rs)
        let mut split = crate::bench::Split::new();
        self.search_focus_frame();
        if (now - self.map.last).as_millis() >= 50 {
            crate::state::timing("gap before frame", self.map.last);
        }
        let dt = (now - self.map.last).as_secs_f32().min(0.05);
        self.map.last = now;

        // a theme change makes the page again; the rest of this frame waits for the next
        if self.restyle_frame() {
            return;
        }
        // a menu, flyout or dropdown list just opened: its shadow, before it is first drawn
        if let Ok(root) = self.root.cast::<crate::bindings::Microsoft::UI::Xaml::UIElement>() {
            crate::shade::track_scale(&root);
            crate::shade::popups(&root);
        }
        crate::bench::Split::at(&mut split, "shade");
        self.poll();
        crate::bench::Split::at(&mut split, "poll");
        self.dialog_frame();
        self.wizard_frame();
        self.ranks_poll(false);
        crate::bench::Split::at(&mut split, "dialog+ranks");
        self.busy_poll();
        crate::bench::Split::at(&mut split, "busy_poll");
        self.welcome_frame();
        crate::bench::Split::at(&mut split, "welcome");
        self.hud_frame(dt);
        crate::bench::Split::at(&mut split, "hud");
        if self.filter_pending.is_some_and(|t| t.elapsed().as_millis() > 350) {
            self.apply_filter();
        }

        // Track the panel's size and DPI.
        let p = &self.map.panel;
        let fe: FrameworkElement = match p.cast() {
            Ok(f) => f,
            Err(_) => return,
        };
        if let Some(k) = map_scale_override() {
            if let Ok(b) = crate::state::find::<FrameworkElement>(&self.root, "MapBorder") {
                // inside the border's 1-DIP line
                let (bw, bh) = (b.ActualWidth().unwrap_or(0.0) - 2.0, b.ActualHeight().unwrap_or(0.0) - 2.0);
                // (Width is NaN until set)
                let off = |now: f64, want: f64| !((now - want).abs() <= 0.01);
                if bw > 0.0 && bh > 0.0 && (off(fe.Width().unwrap_or(0.0), bw / k) || off(fe.Height().unwrap_or(0.0), bh / k)) {
                    let _ = fe.SetWidth(bw / k);
                    let _ = fe.SetHeight(bh / k);
                }
            }
        }
        let w = fe.ActualWidth().unwrap_or(0.0) as f32;
        let h = fe.ActualHeight().unwrap_or(0.0) as f32;
        let sx = p.CompositionScaleX().unwrap_or(1.0);
        let sy = p.CompositionScaleY().unwrap_or(1.0);
        if w < 8.0 || h < 8.0 {
            self.shot_tick();
            return;
        }
        if (w, h, sx, sy) != self.map.dims {
            crate::state::timing(&format!("map panel {w}x{h} at {sx}x{sy}"), now);
            self.map.dims = (w, h, sx, sy);
            self.map.scene.w = w;
            self.map.scene.h = h;
            // laid out again and drawn: a swap chain resized and not presented shows nothing new
            self.map.dirty = true;
            match &mut self.map.gpu {
                Some(g) => match g.resize(w, h, (sx, sy)) {
                    Ok(()) => {
                        self.map.resize_fails = 0;
                        crate::state::timing(&format!("map swap chain {:?}", g.swap_size()), now);
                    }
                    Err(e) => {
                        // the swap chain kept its old size: the map would fill only that much of
                        // the panel until the window changed size again. Tried again next frame;
                        // after a few tries, or with the GPU lost, it is all made again.
                        eprintln!("resize: {e}");
                        crate::state::timing(&format!("map resize failed: {e}"), now);
                        self.map.resize_fails += 1;
                        self.map.dims = (0.0, 0.0, 1.0, 1.0);
                        if self.map.resize_fails >= 3 || g.lost() {
                            self.map.gpu = None;
                            self.map.resize_fails = 0;
                        }
                    }
                },
                None if self.map.gpu_error.is_none() => {
                    let made = p.cast::<windows_core::IUnknown>().map_err(|e| e.to_string()).and_then(|u| gpu_on_panel(&u, w, h, (sx, sy)));
                    match made {
                        Ok(mut g) => {
                            if let Err(e) = g.set_samples(self.map.aa) {
                                eprintln!("antialiasing: {e}");
                            }
                            crate::state::timing(&format!("map swap chain made {:?}", g.swap_size()), now);
                            self.map.gpu = Some(g)
                        }
                        Err(e) => {
                            eprintln!("GPU treemap unavailable: {e}");
                            text(&self.root, "FootLeft", &format!("The 3D treemap could not start: {e}"));
                            self.map.gpu_error = Some(e);
                        }
                    }
                }
                None => {}
            }
        }
        crate::bench::Split::at(&mut split, "panel size");
        if self.map.dirty {
            self.relayout();
            self.map.drawn_once = false;
            if crate::bench::on() {
                crate::bench::line(&format!("bench map relayout: {} rects", self.map.scene.rect_count()));
            }
        }
        crate::bench::Split::at(&mut split, "map relayout");
        self.map.scene.selected = self.selected;
        self.map.scene.highlight_ext = self.ext_selected.as_deref().map(ext_key);
        let preview: Option<std::sync::Arc<Vec<u8>>> = self.cleaner_preview();
        self.map.scene.shrink = None;
        // the colour switch: Risk and Growth light the map on every tab (not the live picture of a
        // scan: its node numbers are its own)
        let paint = self.map.views.paint;
        if paint == crate::views::Paint::Growth && self.advice().is_some_and(|r| self.advisor.growth_lens.as_ref().is_none_or(|(g, _)| *g != r.tree)) {
            self.build_growth_lens();
        }
        self.map.scene.lens = if let Some(p) = preview {
            Some((p, true))
        } else if self.view == crate::state::View::Search && self.map.live.is_none() && self.search.results_gen == self.tree_gen && self.search.lens.is_some() {
            self.search.lens.clone().map(|l| (l, true))
        } else if self.map.live.is_some() {
            None
        } else {
            match paint {
                crate::views::Paint::Risk => self.advice().map(|r| (r.lens.clone(), true)),
                crate::views::Paint::Growth => self.advisor.growth_lens.as_ref().filter(|(g, _)| self.advice().is_some_and(|r| r.tree == *g)).map(|(_, l)| (l.clone(), true)),
                _ => None,
            }
            // nothing lit: no darkened map
            .filter(|(l, _)| l.iter().any(|&c| c > 0))
        };
        crate::bench::Split::at(&mut split, "map lens");
        self.update_map_key();
        crate::bench::Split::at(&mut split, "map key");
        // A selected folder lights up its whole block on the map.
        if self.map.live.is_none() {
            if let Some(t) = &self.tree {
                let folder = self.selected.filter(|&n| n != self.map_root && t.nodes.get(n).is_some_and(|n| n.is_dir));
                self.map.scene.set_hover_folder(t, folder);
            }
        }
        crate::bench::Split::at(&mut split, "hover folder");
        self.drain_changes();
        self.hist_tick();
        crate::bench::Split::at(&mut split, "changes+history");
        let galaxy = self.galaxy_on();
        let views = self.views_on();
        let busy = if views {
            self.views_frame()
        } else if galaxy {
            let m = &mut self.map;
            m.galaxy.w = m.scene.w;
            m.galaxy.h = m.scene.h;
            m.galaxy.animate = m.scene.animate;
            m.galaxy.selected = self.selected;
            m.galaxy.update(dt)
        } else {
            let moving = self.map.scene.update(dt);
            let (lights, _) = self.map.scene.city_lights(now);
            moving || lights
        };
        crate::bench::Split::at(&mut split, if busy { "map animate (moving)" } else { "map animate (settled)" });
        let want_capture = self.map.capture.is_some();
        if busy || !self.map.drawn_once || want_capture {
            if let Some(g) = &self.map.gpu {
                // The swap chain's waitable object says a frame is free. A frame slot that never
                // comes back (a Present not made after the wait, or one the swap chain dropped
                // in a resize) would stop the map for good, showing its last frame at its old
                // size: after a quarter second without one it is drawn anyway (Present then waits
                // a frame at most).
                let ready = g.ready();
                let stalled = if ready { None } else { Some(*self.map.stalled.get_or_insert(now)) };
                self.map.stalled = stalled;
                let overdue = stalled.is_some_and(|t| now - t >= std::time::Duration::from_millis(250));
                if overdue {
                    crate::state::timing("map drawn without a free frame", now);
                    self.map.stalled = None;
                }
                if ready || want_capture || overdue {
                    let labels = if self.map.show_labels && !views { self.map_labels(galaxy) } else { Vec::new() };
                    crate::bench::Split::at(&mut split, "map labels");
                    let m = &mut self.map;
                    let (vp, eye) = if views { (m.views.vp, m.views.eye) } else if galaxy { (m.galaxy.vp, m.galaxy.eye) } else { (m.scene.vp, m.scene.eye) };
                    let flat = views && !m.views.kind.is_some_and(|k| k.is_3d());
                    let frame = Frame {
                        vp,
                        eye,
                        light: sprawl_map::tiles::LIGHT,
                        size: [m.scene.w, m.scene.h],
                        cushion: m.scene.cushion,
                        time: sprawl_map::tiles::frame_time(),
                        mirror: m.mirror && m.scene.tilt_on && !galaxy && !views,
                        floor: (m.mirror && m.scene.tilt_on && !galaxy && !views).then(|| sprawl_map::tiles::floor(m.scene.mode, m.scene.w, m.scene.h)),
                        instances: if galaxy || views { &[] } else { &m.scene.instances },
                        stars: if galaxy && !views { &m.galaxy.instances } else { &[] },
                        right: m.galaxy.right,
                        up: m.galaxy.up,
                        labels: if views { if m.show_labels { &m.views.out.labels } else { &[] } } else { &labels },
                        mesh: if views { &m.views.out.tris } else { &[] },
                        lines: if views { &m.views.out.lines } else { &[] },
                        mesh_2d: flat,
                    };
                    let g = m.gpu.as_mut().unwrap();
                    g.want_capture = want_capture;
                    let mut lost = false;
                    if let Err(e) = g.render(&frame) {
                        eprintln!("render: {e}");
                        lost = g.lost();
                    } else if crate::bench::on() {
                        static FIRST: std::sync::Once = std::sync::Once::new();
                        FIRST.call_once(|| crate::bench::mark("map first presented"));
                    }
                    m.drawn_once = !lost;
                    crate::bench::Split::at(&mut split, "map draw (GPU)");
                    if let Some(path) = m.capture.take() {
                        let msg = match g.captured.take() {
                            Some((cw, ch, mut px)) => {
                                for q in px.chunks_exact_mut(4) {
                                    q.swap(0, 2);
                                    q[3] = 255;
                                }
                                match sprawl_advisor::write_local(&path, &paint::png(cw, ch, &px), false) {
                                    Ok(()) => format!("Saved the treemap picture to {}", path.display()),
                                    Err(e) => format!("Couldn't save the picture: {e}"),
                                }
                            }
                            None => "Couldn't read the treemap picture back from the GPU".to_string(),
                        };
                        text(&self.root, "FootLeft", &msg);
                    }
                    if lost {
                        // made again on the next frame, at the panel's size then
                        self.map.gpu = None;
                        self.map.dims = (0.0, 0.0, 1.0, 1.0);
                    }
                }
            }
        }
        crate::bench::Split::at(&mut split, "map draw wait");
        self.shot_tick();
        crate::bench::Split::at(&mut split, "dev step");
    }

    fn map_labels(&self, galaxy: bool) -> Vec<crate::gpu::Label> {
        let m = &self.map;
        let t = self.tree.as_deref();
        let by_alloc = t.is_some_and(|t| m.by_alloc && self.alloc.len() == t.nodes.len());
        let text = |n: usize| {
            let t = t.unwrap();
            let v = if by_alloc { self.alloc[n] } else { t.nodes[n].size };
            let slash = if t.nodes[n].is_dir { "\\" } else { "" };
            format!("{}{slash} ({})", t.nodes[n].name, self.size(v))
        };
        sprawl_map::tiles::labels(&m.scene, &m.galaxy, galaxy, t, m.live.as_ref(), &text)
    }

    // ------------------------------------------------------------ pointer

    /// The pointer moved over the map. `rotate`: left button held (turns the city and galaxy);
    /// `pan`: middle or right button held (drags the view).
    pub(crate) fn map_hover(&mut self, x: f64, y: f64, rotate: bool, pan: bool) {
        if self.shot.is_some() && std::env::var_os("SPRAWL_SWITCH").is_none() {
            return;
        }
        let (px, py) = self.map.last_pointer;
        self.map.last_pointer = (x, y);
        let (dx, dy) = ((x - px) as f32, (y - py) as f32);
        if pan {
            self.map.drag_dist += (dx * dx + dy * dy).sqrt() as f64;
        }
        if rotate && self.map.scene.mode == Mode::City {
            self.map.scene.drag(dx, dy);
        }
        if self.views_on() {
            return self.views_hover(x, y, rotate, dx, dy);
        }
        if pan && !self.galaxy_on() {
            self.map.scene.pan(x as f32, y as f32, dx, dy);
        }
        if self.galaxy_on() {
            if rotate {
                self.map.galaxy.drag(dx, dy);
            }
            if pan {
                self.map.galaxy.pan(x as f32, y as f32, dx, dy);
            }
            let n = self.map.galaxy.pick(x as f32, y as f32);
            if n == self.map.galaxy.hover {
                return;
            }
            self.map.galaxy.hover = n;
            if let Some(t) = &self.tree {
                let line = match n {
                    Some(n) => {
                        let kind = if t.nodes[n].is_dir { "" } else { "   planet" };
                        format!("{}   ({}){kind}", t.path_of(n).display(), self.size(t.nodes[n].size))
                    }
                    None => format!("{}", t.path_of(self.map_root).display()),
                };
                text(&self.root, "MapPath", &line);
            }
            return;
        }
        let before = self.map.scene.hover_leaf;
        let n = self.map.scene.pointer(x as f32, y as f32);
        if n == before {
            return;
        }
        if self.map.live.is_some() {
            return;
        }
        if n == Some(FREE) {
            let free = self.map.free.unwrap_or(0);
            text(&self.root, "MapPath", &format!("Free space   ({})", self.size(free)));
            return;
        }
        if let (Some(t), Some(n)) = (&self.tree, n.filter(|&n| n != FREE)) {
            let v = t.nodes[n].size;
            text(&self.root, "MapPath", &format!("{}   ({})", t.path_of(n).display(), self.size(v)));
        }
    }

    /// Switch between the treemap, the city and the galaxy.
    pub(crate) fn set_mode(&mut self, mode: Mode) {
        let was_view = self.map.views.kind.is_some();
        if was_view {
            self.set_view_kind(None);
        }
        if self.map.scene.mode == mode && !was_view {
            return;
        }
        self.map.scene.mode = mode;
        self.map.scene.reset_view();
        self.map.galaxy.reset_view();
        // Tiles change shape (folders become buildings), so start the layout afresh.
        self.map.scene.clear();
        self.render_map();
        for (name, m) in [("ModeMap", Mode::Map), ("ModeCity", Mode::City), ("ModeGalaxy", Mode::Galaxy)] {
            crate::look::paint(&self.root, name, crate::look::Pick::Mode, m == mode);
        }
        let _ = CITY_DEPTH;
        self.tweaks_room();
    }

    /// Colours and Tweaks act on the treemap alone.
    pub(crate) fn tweaks_apply(&self) -> bool {
        self.map.scene.mode == Mode::Map && self.map.views.kind.is_none()
    }

    /// Shows the Tweaks button with the treemap only, and closes the panel when another view is on.
    pub(crate) fn tweaks_room(&self) {
        use crate::bindings::Microsoft::UI::Xaml::{UIElement, Visibility};
        let on = self.tweaks_apply();
        if let Ok(b) = crate::state::find::<UIElement>(&self.root, "MapTweaks") {
            let _ = b.SetVisibility(if on { Visibility::Visible } else { Visibility::Collapsed });
        }
        if !on {
            if let Ok(p) = crate::state::find::<UIElement>(&self.root, "Tweaks") {
                let _ = p.SetVisibility(Visibility::Collapsed);
            }
        }
    }

    /// A button went down on the map.
    pub(crate) fn map_press(&mut self, x: f64, y: f64) {
        self.map.last_pointer = (x, y);
        self.map.drag_dist = 0.0;
    }

    /// Right click on the map (not a drag): the file menu for what is under the pointer.
    pub(crate) fn map_menu(&mut self, x: f64, y: f64) {
        if self.map.drag_dist > 6.0 {
            return;
        }
        let Some(n) = self.map_node_at(x, y) else { return };
        // the tile's menu acts on the tile, as a row's does on the row (tables.rs): never on rows
        // picked before elsewhere, nor on a row from another drive in Search
        self.menu_on_node(n);
        // in Search and File View the tile is a target of the menu though it may not be a row
        // (a folder in File View, a result's folder in Search)
        self.search.tile = if matches!(self.view, View::Search | View::Files) { Some(n) } else { None };
        if let Ok(target) = crate::state::find::<crate::bindings::Microsoft::UI::Xaml::UIElement>(&self.root, "MapPanel") {
            crate::menu::show_at("RowMenu", &target, crate::bindings::Windows::Foundation::Point { X: x as f32, Y: y as f32 }, false);
        }
    }

    pub(crate) fn map_leave(&mut self) {
        self.map.scene.leave();
        self.map.galaxy.hover = None;
        if let Some(t) = &self.tree {
            text(&self.root, "MapPath", &format!("{}", t.path_of(self.map_root).display()));
        }
    }

    pub(crate) fn map_node_at(&self, x: f64, y: f64) -> Option<usize> {
        if self.map.live.is_some() {
            return None;
        }
        let len = self.tree.as_ref().map_or(0, |t| t.nodes.len());
        if self.views_on() {
            return self.views_pick(x, y);
        }
        let n = if self.galaxy_on() { self.map.galaxy.pick(x as f32, y as f32) } else { self.map.scene.hit(x as f32, y as f32).filter(|&n| n != FREE) };
        // never hand out a node number the loaded tree doesn't have
        n.filter(|&n| n < len)
    }

    pub(crate) fn map_click(&mut self, x: f64, y: f64) {
        let Some(n) = self.map_node_at(x, y) else { return };
        // in the Advisor, a lit tile opens its finding there, staying on that tab
        if self.advisor_map_click(n) {
            return;
        }
        self.reveal(n);
    }

    /// Double-click: zoom into the folder one level below the current treemap root.
    pub(crate) fn map_zoom_at(&mut self, x: f64, y: f64) {
        if self.views_on() && self.views_double(x, y) {
            return;
        }
        let Some(n) = self.map_node_at(x, y) else { return };
        self.map.scene.reset_view();
        self.map.galaxy.reset_view();
        let Some(t) = &self.tree else { return };
        if self.views_on() {
            // the root itself (a centre, a base bar) goes up; anything else is gone into
            let target = if n == self.map_root { t.nodes[n].parent } else if t.nodes[n].is_dir { Some(n) } else { t.nodes[n].parent };
            if let Some(f) = target.filter(|&f| f != self.map_root) {
                self.map_root = f;
                self.render_map();
            }
            return;
        }
        if self.galaxy_on() {
            // fly into the star's folder (a planet's folder for a file)
            let target = if t.nodes[n].is_dir { Some(n) } else { t.nodes[n].parent };
            if let Some(f) = target.filter(|&f| f != self.map_root) {
                self.map_root = f;
                self.render_map();
            }
            return;
        }
        let mut c = n;
        while let Some(p) = t.nodes[c].parent {
            if p == self.map_root {
                break;
            }
            c = p;
        }
        if t.nodes[c].is_dir && c != self.map_root {
            self.map_root = c;
            self.render_map();
        }
    }

    /// Mouse wheel over the map: up zooms into the folder under the pointer, down zooms out.
    pub(crate) fn map_wheel(&mut self, x: f64, y: f64, delta: i32) {
        if self.views_on() {
            if self.views_wheel(delta) {
                return;
            }
            if delta > 0 {
                self.map_zoom_at(x, y);
            } else if let Some(p) = self.tree.as_ref().and_then(|t| t.nodes[self.map_root].parent) {
                self.map_root = p;
                self.render_map();
            }
            return;
        }
        if self.galaxy_on() {
            self.map.galaxy.zoom(x as f32, y as f32, delta);
            return;
        }
        // the wheel zooms the camera; past the whole map it goes up a folder
        if self.map.scene.view_zoom(x as f32, y as f32, delta) {
            return;
        }
        if delta > 0 {
            self.map_zoom_at(x, y);
        } else if let Some(p) = self.tree.as_ref().and_then(|t| t.nodes[self.map_root].parent) {
            self.map_root = p;
            self.render_map();
        }
        self.map.scene.reset_view();
    }

    /// Select a node and open every folder above it, then scroll it into view.
    pub(crate) fn reveal(&mut self, n: usize) {
        // a new pick from the map starts over
        self.marked.clear();
        let Some(t) = &self.tree else { return };
        let mut p = t.nodes[n].parent;
        while let Some(i) = p {
            self.expanded.insert(i);
            p = t.nodes[i].parent;
        }
        self.selected = Some(n);
        if self.view != View::Tree {
            self.set_view(View::Tree);
        }
        self.refresh_rows();
        self.show_selection();
        if let Some(k) = self.rows.iter().position(|r| r.0 == n) {
            if let Ok(sv) = find::<ScrollViewer>(&self.root, "TreeScroll") {
                let _ = sv.ChangeView(None, Some(self.rows_now(crate::tables::Which::Main).off_near(k, 5.0)), None);
            }
        }
    }
}
