//! The other views of the map panel (from the View Lab), as the WinUI front end shows them:
//! switching them, the map's key, and the pointer over them. The views themselves (what each
//! builds, the colours, hit testing) are sprawl-map's.

pub(crate) use sprawl_map::views::*;

use crate::state::{text, State};

impl State {
    /// One of the other views is on, over a finished scan.
    pub(crate) fn views_on(&self) -> bool {
        self.map.views.kind.is_some() && self.tree.is_some() && self.map.live.is_none()
    }

    /// Switch to view `k` (None: back to the treemap, city or galaxy buttons).
    pub(crate) fn set_view_kind(&mut self, k: Option<Kind>) {
        self.map.views.kind = k;
        self.map.views.hover = None;
        self.map.views.shown = None;
        self.map.views.cam = Cam::default();
        if k.is_some() {
            // the three buttons all look off while another view is on
            for name in ["ModeMap", "ModeCity", "ModeGalaxy"] {
                crate::look::paint(&self.root, name, crate::look::Pick::Mode, false);
            }
        }
        crate::look::paint(&self.root, "ViewMore", crate::look::Pick::Mode, k.is_some());
        text(&self.root, "ViewMoreText", k.map_or("More views", |k| k.name()));
        if let Ok(e) = crate::state::find::<crate::bindings::Microsoft::UI::Xaml::UIElement>(&self.root, "ViewOnly") {
            let _ = e.SetVisibility(if k == Some(Kind::Waffle) { crate::bindings::Microsoft::UI::Xaml::Visibility::Visible } else { crate::bindings::Microsoft::UI::Xaml::Visibility::Collapsed });
        }
        // the view's hint as a caption on the map, where it is looked at
        text(&self.root, "MapCaption", k.map_or("", |k| k.hint()));
        if let Ok(e) = crate::state::find::<crate::bindings::Microsoft::UI::Xaml::UIElement>(&self.root, "MapCaption") {
            let _ = e.SetVisibility(if k.is_some() { crate::bindings::Microsoft::UI::Xaml::Visibility::Visible } else { crate::bindings::Microsoft::UI::Xaml::Visibility::Collapsed });
        }
        // remembered for next time
        if let Some(k) = k {
            if let Some(cmd) = ALL.iter().find(|a| a.0 == k).map(|a| a.1) {
                self.settings.set("view", cmd);
                self.persist_settings();
            }
        }
        self.map.drawn_once = false;
        self.tweaks_room();
        self.render_map();
    }

    pub(crate) fn set_paint(&mut self, p: Paint) {
        self.map.views.paint = p;
        text(&self.root, "ViewPaintText", &format!("Colour: {}", PAINTS.iter().find(|x| x.0 == p).map_or("", |x| x.2)));
        if let Some(cmd) = PAINTS.iter().find(|x| x.0 == p).map(|x| x.1) {
            self.settings.set("paint", cmd);
            self.persist_settings();
        }
        self.map.drawn_once = false;
        self.render_map();
    }

    /// The key in the map's corner: what the colours mean now, or why there is nothing to show.
    pub(crate) fn update_map_key(&mut self) {
        let hex = |c: [f32; 3]| format!("#FF{:02X}{:02X}{:02X}", (c[0].clamp(0.0, 1.0) * 255.0) as u8, (c[1].clamp(0.0, 1.0) * 255.0) as u8, (c[2].clamp(0.0, 1.0) * 255.0) as u8);
        let swatch = |c: [f32; 3], label: &str| {
            format!(
                r##"<StackPanel Orientation="Horizontal" Spacing="5"><Rectangle Width="10" Height="10" RadiusX="2" RadiusY="2" Fill="{}" VerticalAlignment="Center"/><TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$text1}}"/></StackPanel>"##,
                hex(c),
                crate::ui::esc(label)
            )
        };
        let note = |t: &str| format!(r##"<TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$text2}}"/>"##, crate::ui::esc(t));
        let grey = [0.30, 0.33, 0.40];
        let paint = self.map.views.paint;
        let report = self.advice().is_some();
        let body = match paint {
            Paint::Types => {
                let mut top: Vec<&crate::state::ExtRow> = self.exts.iter().collect();
                top.sort_by_key(|e| std::cmp::Reverse(e.size));
                top.iter().take(6).map(|e| swatch(self.colours.get(&e.ext).map(|&k| palette(k)).unwrap_or(grey), &if e.ext.is_empty() { "(none)".to_string() } else { format!(".{}", e.ext) })).collect::<String>()
            }
            Paint::Risk if !report => note("Risk needs the Advisor's check: open the Advisor tab."),
            Paint::Risk if self.advice().is_some_and(|r| !r.lens.iter().any(|&c| c > 0)) => note("Risk: nothing here can be cleaned, so nothing is lit."),
            Paint::Risk => [(1u8, "Safe to delete"), (2, "Takes time to get back"), (3, "Your own files")].iter().map(|(c, l)| swatch(crate::advisor::lens_colour(*c), l)).collect::<String>() + &swatch(grey, "Nothing found"),
            Paint::Owner if !self.views_on() => note("Owner colours show only in the More views (Rings, Suds and others)."),
            Paint::Owner if !report => note("Owner needs the Advisor's check: open the Advisor tab."),
            Paint::Owner => note("One colour per app") + &swatch(grey, "No known owner"),
            Paint::Growth if !report || self.advice().is_some_and(|r| r.growth.is_none()) => note("Growth needs an earlier scan of this folder, a day or more ago. History plays what there is."),
            Paint::Growth if self.advisor.growth_lens.as_ref().is_none_or(|(_, l)| !l.iter().any(|&c| c > 0)) => note("Growth: nothing grew since the scan before."),
            Paint::Growth => note("Lit: what grew since the scan before. More in Advisor > Growth."),
        };
        let xaml = format!(r##"<StackPanel {} Orientation="Horizontal" Spacing="12">{body}</StackPanel>"##, crate::ui::NS);
        if self.map.views.key_shown == xaml {
            return;
        }
        let Ok(host) = crate::state::find::<crate::bindings::Microsoft::UI::Xaml::Controls::Border>(&self.root, "MapKey") else { return };
        if let Ok(el) = crate::state::load::<crate::bindings::Microsoft::UI::Xaml::UIElement>(&xaml) {
            let _ = host.SetChild(&el);
            self.map.views.key_shown = xaml;
        }
    }

    /// The colours, reclaimable bytes and risk of every node, worked out again when the tree, the
    /// colour switch or the Advisor's report changed.
    fn views_cache(&mut self) {
        let Some(t) = self.tree.clone() else { return };
        let paint = self.map.views.paint;
        let report_gen = self.advice().map(|r| r.tree);
        if self.map.views.cache_holds(self.tree_gen, paint, report_gen) {
            return;
        }
        let n = t.nodes.len();
        // lens codes from the report: risk of each node, and the growth codes
        let risk: Vec<u8> = self.advice().filter(|r| r.lens.len() == n).map(|r| r.lens.to_vec()).unwrap_or_default();
        let growth: Option<std::sync::Arc<Vec<u8>>> = self.advisor.growth_lens.as_ref().filter(|(g, l)| *g == self.tree_gen && l.len() == n).map(|(_, l)| l.clone());
        let mut reclaim = vec![0u64; if risk.is_empty() { 0 } else { n }];
        if let Some(r) = self.advice() {
            if !reclaim.is_empty() {
                for (i, f) in r.findings.iter().enumerate() {
                    if !r.counted.get(i).copied().unwrap_or(false) || !matches!(f.remedy, sprawl_advisor::Remedy::Delete | sprawl_advisor::Remedy::Command) {
                        continue;
                    }
                    let Some(k) = r.nodes.get(i).copied().flatten() else { continue };
                    let mut p = Some(k);
                    while let Some(q) = p {
                        reclaim[q] = reclaim[q].saturating_add(f.bytes);
                        p = t.nodes[q].parent;
                    }
                }
            }
        }
        let owners: Vec<Option<u32>> = self.advice().filter(|r| r.owners.len() == n).map(|r| r.owners.clone()).unwrap_or_default();
        // the colours themselves: sprawl-map's, without a window
        let out = sprawl_map::views::node_colours(&t, paint, &risk, growth.as_ref().map(|g| g.as_slice()), &owners, &self.colours);
        self.map.views.set_cache(self.tree_gen, paint, report_gen, out, reclaim, risk);
    }

    /// Earlier scans of this folder, as sizes of this tree's nodes then (oldest first), loaded
    /// on another thread (a whole drive's snapshot takes a while).
    fn views_history(&mut self) {
        self.map.views.load_history(self.tree_gen, self.tree.clone(), self.scan_taken);
    }

    /// Build this frame of the view on; true while it moves.
    pub(crate) fn views_frame(&mut self) -> bool {
        let Some(kind) = self.map.views.kind else { return false };
        self.views_cache();
        if matches!(kind, Kind::Tideline | Kind::TreeRings | Kind::Isobars | Kind::Rose) {
            self.views_history();
        }
        let Some(t) = self.tree.clone() else { return false };
        let by_alloc = self.map.by_alloc && self.alloc.len() == t.nodes.len();
        let alloc = &self.alloc;
        let size = |n: usize| if by_alloc { alloc[n] } else { t.nodes[n].size };
        let units = self.units;
        let fmt = |v: u64| crate::state::size_with(units, v);
        let colours = &self.colours;
        let ext_colour = |e: &str| colours.get(e).map(|&k| palette(k)).unwrap_or([0.45, 0.45, 0.48]);
        let f = FrameIn {
            tree: &t,
            gen: self.tree_gen,
            root: self.map_root,
            animate: self.map.scene.animate,
            selected: self.selected,
            show_labels: self.map.show_labels,
            drawn_once: self.map.drawn_once,
            size: &size,
            fmt: &fmt,
            ext_colour: &ext_colour,
            w: self.map.scene.w,
            h: self.map.scene.h,
        };
        self.map.views.frame(kind, f)
    }

    pub(crate) fn views_hover(&mut self, x: f64, y: f64, rotate: bool, dx: f32, dy: f32) {
        let v = &mut self.map.views;
        if rotate {
            v.turn(dx, dy);
        }
        let n = v.out.pick(x as f32, y as f32);
        if n.is_none() {
            if let Some(tip) = v.out.tip_at(x as f32, y as f32).map(str::to_string) {
                v.hover = None;
                text(&self.root, "MapPath", &tip);
                return;
            }
        }
        if n == v.hover {
            return;
        }
        v.hover = n;
        if let Some(t) = &self.tree {
            let line = match n.filter(|&n| n < t.nodes.len()) {
                Some(n) => {
                    let extra = self.map.views.out_note(n, t, &|b| self.size(b));
                    format!("{}   ({}){extra}", t.path_of(n).display(), self.size(t.nodes[n].size))
                }
                None => t.path_of(self.map_root).display().to_string(),
            };
            text(&self.root, "MapPath", &line);
        }
    }

    pub(crate) fn views_pick(&self, x: f64, y: f64) -> Option<usize> {
        let len = self.tree.as_ref().map_or(0, |t| t.nodes.len());
        self.map.views.out.pick(x as f32, y as f32).filter(|&n| n < len)
    }

    /// One rule in every view: a click selects (the tree follows), a double-click goes in, the
    /// wheel zooms. Lens goes in by re-centring on what was double-clicked. True when handled.
    /// One rule in every view: a click selects (the tree follows), a double-click goes in, the
    /// wheel zooms. Lens goes in by re-centring on what was double-clicked. True when handled.
    pub(crate) fn views_double(&mut self, x: f64, y: f64) -> bool {
        let picked = if self.map.views.kind == Some(Kind::Lens) { self.views_pick(x, y) } else { None };
        self.map.views.double(picked)
    }

    pub(crate) fn views_only_toggle(&mut self) {
        self.map.views.waffle_only = !self.map.views.waffle_only;
        text(&self.root, "ViewOnlyText", if self.map.views.waffle_only { "Showing: what can go" } else { "Showing: everything" });
        self.map.drawn_once = false;
        self.render_map();
    }

    /// The wheel over a 3D view comes closer; elsewhere it goes up or into folders.
    /// The wheel over a 3D view comes closer; elsewhere it goes up or into folders.
    pub(crate) fn views_wheel(&mut self, delta: i32) -> bool {
        self.map.views.wheel(delta)
    }
}
