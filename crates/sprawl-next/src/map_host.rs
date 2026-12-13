//! The window's side of the map (`map.rs`): each frame it keeps the map in step with the page
//! and draws its 3D frame, then places the composition layer or the read-back picture between
//! the page's two halves; it routes the pointer over the map's room and the bar's menus, and
//! runs the menu bar's map commands. A click on the map picks the node in Tree View (1.0.16's
//! `reveal`), a double-click or the wheel goes into a folder, a right-click opens the views' row
//! menu for the tile.

use std::time::{Duration, Instant};

use mdshared_ui::cursor::Cursor;
use mdshared_ui::gfx::{Painter, Rect};
use mdshared_ui::host::{Button, Cx, Event};
use mdshared_ui::submenu;
use sprawl_map::scene::Mode;

use crate::map::{BarItem, HistPart, MapCmd, MapHover, MapLayer, Show};
use crate::menus::Cmd;
use crate::page::{self, View};
use crate::rowmenu::{Surface, Target};
use crate::{Msg, Next};

pub(crate) trait MapFrameHost {
    fn now(&self) -> Instant;
    fn scale(&self) -> f32;
    fn frosted(&self) -> bool;
    fn map_layer(&self, map: &crate::map::MapView) -> MapLayer;
    fn rebuild_map_layers(&mut self) -> bool;
    fn draw_map(&mut self, map: &mut crate::map::MapView, slot: Rect, px: (u32, u32), busy: bool, read_back: bool);
    fn anim(&mut self) -> &mut mdshared_ui::anim::Animator;
    fn animating(&mut self, rect: Rect);
}

impl MapFrameHost for Cx<'_, Msg> {
    fn now(&self) -> Instant { Cx::now(self) }
    fn scale(&self) -> f32 { Cx::scale(self) }
    fn frosted(&self) -> bool { Cx::frosted(self) }
    fn map_layer(&self, map: &crate::map::MapView) -> MapLayer {
        map.layer.map_or(MapLayer::Absent, |id| self.layer_target(id).map_or(MapLayer::Down, |target| MapLayer::Ready(target.generation)))
    }
    fn rebuild_map_layers(&mut self) -> bool {
        match self.rebuild_layers() {
            Ok(()) => true,
            Err(e) => { eprintln!("map layers: {e}"); false }
        }
    }
    fn draw_map(&mut self, map: &mut crate::map::MapView, slot: Rect, px: (u32, u32), busy: bool, read_back: bool) {
        map.draw_frame(slot, px, self.scale(), busy, read_back);
    }
    fn anim(&mut self) -> &mut mdshared_ui::anim::Animator { Cx::anim(self) }
    fn animating(&mut self, rect: Rect) { Cx::animating(self, rect); }
}

impl Next {
    pub(crate) fn create_map_layer(&mut self, cx: &mut Cx<'_, Msg>) {
        let m = &mut self.page.map;
        let now = cx.now();
        m.layer_create_retry.consume_due(now);
        if m.layer.is_some() || !m.layer_create_retry.ready() {
            return;
        }
        match cx.create_layer() {
            Ok(layer) => {
                m.layer = Some(layer);
                m.layer_create_retry.reset();
                cx.request_redraw_all();
            }
            Err(e) => {
                eprintln!("map layer: {e}");
                m.layer_create_retry.fail(now, Duration::from_secs(1));
                if let Some(at) = m.layer_create_retry.deadline() {
                    cx.timer_at("map-layer", at);
                }
            }
        }
    }

    /// The node the views have picked (the shown tab's primary row, else Tree View's), lit on
    /// the map.
    fn map_selected(&mut self) -> Option<usize> {
        if self.page.on_search() {
            let row = *self.page.hits.rows.get(self.page.cursor?)?;
            return self.page.search_node(row);
        }
        let tab = self.page.tab;
        let shown = self.page.slots.get_mut(tab).and_then(|s| s.body()).and_then(|b| b.primary_node());
        shown.or_else(|| self.page.slots.get_mut(page::TREE_TAB).and_then(|s| s.body()).and_then(|b| b.primary_node()))
    }

    /// Free bytes of the scanned drive, when a whole drive is the scan on screen.
    fn map_free(&self) -> Option<u64> {
        let hd = &self.page.header;
        let root = hd.scanned.as_ref()?.root.display().to_string();
        let drive = root.len() <= 3 && root.as_bytes().get(1) == Some(&b':');
        drive.then_some(())?;
        hd.space.map(|(_, free)| free)
    }

    /// Before a frame is drawn: the map in step with the page, moved on, its 3D frame drawn.
    /// Answers the slot and how the frame reaches the window, None when no map is shown.
    pub(crate) fn map_frame(&mut self, cx: &mut impl MapFrameHost, p: &Painter, view: &View) -> Option<(Rect, bool)> {
        let started = Instant::now();
        let slot = self.page.map_slot(view);
        let selected = self.map_selected();
        let free = self.map_free();
        let lens = self.page.cleaners_map_lens().or_else(|| self.page.search_map_lens());
        let tree = self.page.shown_tree().cloned();
        let page = &mut self.page;
        let m = &mut page.map;
        m.sync(tree.as_ref(), page.header.job.as_ref(), selected, free);
        // the Advisor's report for this tree: the Risk and Owner colours
        m.set_advice(page.slots.get_mut(page::ADVISOR_TAB).and_then(|s| s.body()).and_then(|b| b.map_advice()));
        let lens = lens.or_else(|| m.paint_lens());
        let m = &mut self.page.map;
        let same_lens = match (&m.scene.lens, &lens) {
            (Some((old, _)), Some(new)) => std::sync::Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if !same_lens {
            m.scene.lens = lens.map(|lens| (lens, true));
            m.drawn_once = false;
        }
        let now = cx.now();
        let dt = now.saturating_duration_since(self.map_dt).as_secs_f32();
        self.map_dt = now;
        if let Some(said) = m.hist_tick_at(now) {
            self.page.said = Some(said);
        }
        m.gpu_retry.consume_due(now);
        m.layer_retry.consume_due(now);
        let Some(slot) = slot else {
            m.presented = None;
            return None;
        };
        let job = self.page.header.job.as_ref();
        let scanning = job.is_some();
        let fade = self.page.theme_style().fade();
        let opacity = self.theme_anim.presence("Map scan panel", job.is_some(), fade, fade);
        let pulse = (job.is_some() && self.theme_anim.animates()).then(|| {
            let phase = self.theme_anim.cycle("Map scan pulse", Duration::from_millis(450));
            (phase * std::f32::consts::PI).sin()
        });
        self.page.map.hud_step(job, dt, opacity, pulse);
        let scan_refresh = scanning || opacity > 0.0;
        let m = &mut self.page.map;
        let busy = m.update(slot.w, slot.h, now);
        let updated = started.elapsed();
        // the Delete's sheet covers everything, and its card the corner it is in
        let delete_card = (self.page.deleting.card() && self.page.delete_card.card.w > 0.0).then_some(self.page.delete_card.card);
        let covered = self.page.help_card.is_some() || self.page.deleting.modal() || menu_needs_picture(self.page.menu_bounds(), slot) || menu_needs_picture(delete_card, slot);
        let m = &mut self.page.map;
        let target = cx.map_layer(m);
        let mut layer = !covered && !cx.frosted() && !m.waiting() && target != MapLayer::Absent && m.layer_retry.ready();
        if layer && target == MapLayer::Down && !cx.rebuild_map_layers() {
            m.layer_failed(now);
            layer = false;
        }
        let (light_frame, lights) = if m.views_on() || m.galaxy_on() || !m.gpu_retry.ready() || m.waiting() {
            (false, None)
        } else {
            m.scene.city_lights(now)
        };
        let px = device_size(p, slot);
        let read_back = !layer && (busy || light_frame || m.show == Show::Layer || m.picture.is_none() || !m.drawn_once
            || m.gpu_size != Some((px, cx.scale())) || m.presented != Some(slot));
        cx.draw_map(m, slot, px, busy || light_frame, read_back);
        if let Some(times) = &mut m.times {
            times.push((updated.as_secs_f64() * 1000.0, (started.elapsed() - updated).as_secs_f64() * 1000.0));
        }
        if schedule_map(cx.anim(), now, m, busy, scan_refresh, lights) {
            cx.animating(map_room(&self.page.lay(view.w, view.h)));
        }
        Some((slot, layer))
    }

    /// Draws the frame: the page under the map, the map's 3D frame (the layer placed in the
    /// slot over the map's ground, or the read-back picture), then everything over it.
    pub(crate) fn map_paint(&mut self, cx: &mut Cx<'_, Msg>, p: &mut Painter, view: &View, map: Option<(Rect, bool)>) {
        let ground = self.page.pal.page;
        self.page.paint_base_with_background(p, view, Some(&mut self.theme_anim), |p| crate::frost_ground(cx, p, view, ground));
        // A Cleaners report can be replaced while its pane paints and close its file list.
        let current = self.page.map_slot(view);
        let map = if map.map(|(slot, _)| slot) == current {
            map
        } else {
            cx.request_redraw_all();
            None
        };
        let now = cx.now();
        let target = cx.map_layer(&self.page.map);
        self.paint_map_surface(p, view, map, now, target, |op, m, p| match op {
            SurfaceOp::Attach => m.attach(cx),
            SurfaceOp::Place(slot, ground) => m.layer.is_some_and(|layer| cx.place_layer(p, layer, slot, ground).is_ok()),
            SurfaceOp::Hide => {
                if let Some(layer) = m.layer {
                    let _ = cx.hide_layer(layer);
                }
                true
            }
            SurfaceOp::Capture(slot) => m.draw_frame(slot, device_size(p, slot), cx.scale(), true, true),
        });
        let m = &mut self.page.map;
        if map.is_some() && wake_map(cx.anim(), None, m.layer_retry.deadline(), m.gpu_retry.deadline()) {
            cx.animating(map_room(&self.page.lay(view.w, view.h)));
        }
        self.page.paint_over(p, view, Some(&mut self.theme_anim));
    }

    fn paint_map_surface(&mut self, p: &mut Painter, view: &View, map: Option<(Rect, bool)>, now: Instant, target: MapLayer, mut output: impl FnMut(SurfaceOp, &mut crate::map::MapView, &mut Painter) -> bool) {
        let m = &mut self.page.map;
        m.show = Show::Picture;
        m.placed_generation = None;
        let mut capture = None;
        if let Some((slot, true)) = map.filter(|(slot, _)| m.frame_slot == Some(*slot) && m.layer_retry.ready()) {
            if output(SurfaceOp::Attach, m, p) && output(SurfaceOp::Place(slot, crate::map_draw::ground(self.page.pal.dark)), m, p) {
                m.show = Show::Layer;
                if let MapLayer::Ready(generation) = target {
                    m.placed_generation = Some(generation);
                }
                return;
            }
            m.layer_failed(now);
            capture = Some(slot);
        }
        output(SurfaceOp::Hide, m, p);
        if let Some(slot) = capture {
            output(SurfaceOp::Capture(slot), m, p);
        }
        self.page.paint_map_picture(p, view);
    }

    /// Placement only queues composition. The toolkit reports the result after presenting.
    pub(crate) fn map_presented(&mut self, now: Instant, target: MapLayer, composed: bool) -> bool {
        let m = &mut self.page.map;
        let Some(placed) = m.placed_generation.take() else { return false };
        if target != MapLayer::Ready(placed) {
            m.layer_failed(now);
            return true;
        }
        if composed {
            m.layer_retry.reset();
        }
        false
    }

    /// The bar's open menu (More views, Colour) takes the events while open; true when it took one.
    pub(crate) fn map_menu_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        let Some((_, menu)) = &mut self.page.map.menu else { return false };
        let out = match event {
            Event::PointerMove { x, y } => {
                self.pointer = (*x, *y);
                if menu.pointer(*x, *y, cx.now()) {
                    cx.request_redraw_all();
                }
                if let Some(due) = menu.deadline() {
                    cx.wake_at(due);
                }
                cx.set_cursor(Cursor::Default);
                return true;
            }
            Event::Wake(now) => {
                if menu.tick(*now) {
                    cx.request_redraw_all();
                }
                if let Some(due) = menu.deadline() {
                    cx.wake_at(due);
                }
                return false;
            }
            Event::Press { x, y, button: Button::Left, .. } => menu.click(*x, *y),
            Event::Press { .. } => submenu::Outcome::Outside,
            Event::Wheel { dy, .. } => {
                let _ = menu.wheel(self.pointer.0, self.pointer.1, *dy);
                submenu::Outcome::Changed
            }
            Event::Key(k) => match &k.name {
                Some(name) => menu.key(name),
                None => submenu::Outcome::Nothing,
            },
            Event::Release { .. } | Event::Text(_) | Event::MenuKey { .. } => submenu::Outcome::Nothing,
            _ => return false,
        };
        match out {
            submenu::Outcome::Chosen(cmd) => {
                self.page.map.menu = None;
                self.map_cmd(cmd);
            }
            submenu::Outcome::Outside => {
                self.page.map.menu = None;
                cx.forget_click();
            }
            submenu::Outcome::Close => self.page.map.menu = None,
            _ => {}
        }
        cx.request_redraw_all();
        true
    }

    /// A row of the bar's menus was chosen.
    fn map_cmd(&mut self, cmd: MapCmd) {
        let m = &mut self.page.map;
        match cmd {
            MapCmd::Off => return,
            MapCmd::View(k) => m.set_view(Some(k)),
            MapCmd::Paint(p) => {
                m.set_paint(p);
                let v = m.paint_setting();
                self.keep("paint", v.into());
                return;
            }
        }
        let (key, v) = self.page.map.view_setting();
        self.keep(key, v.into());
    }

    /// Opens the bar's menu for `item` under its button.
    fn map_open_menu(&mut self, item: BarItem) {
        self.page.col_menu = None;
        self.page.row_menu = None;
        self.page.hover = None;
        let hc = self.page.high_contrast;
        self.page.map.open_menu(item, page::menu_look(), hc);
    }

    /// A bar item or a History part was clicked.
    fn map_fire(&mut self, now: Instant, hit: MapHover) {
        let m = &mut self.page.map;
        match hit {
            MapHover::Bar(BarItem::Treemap) => m.set_mode(Mode::Map),
            MapHover::Bar(BarItem::City) => m.set_mode(Mode::City),
            MapHover::Bar(BarItem::Galaxy) => m.set_mode(Mode::Galaxy),
            MapHover::Bar(BarItem::Only) => {
                m.only_toggle();
                return;
            }
            MapHover::Bar(item @ (BarItem::More | BarItem::Paint)) => return self.map_open_menu(item),
            MapHover::Bar(BarItem::Tweaks) => return,
            MapHover::Bar(BarItem::History) => {
                let off = self.page.settings.bool("snapshots") != Some(true);
                if let Some(said) = m.hist_toggle(off) {
                    self.page.said = Some(said);
                }
                let (key, v) = self.page.map.view_setting();
                self.keep(key, v.into());
                return;
            }
            MapHover::Hist(HistPart::Close) => return m.hist_close(),
            MapHover::Hist(HistPart::Play) => return m.hist_play(),
            MapHover::Hist(HistPart::Growth) => {
                // the Advisor's Growth (1.0.16's HistGrowth: the Advisor tab, then its Growth part)
                self.show_tab_at(now, page::ADVISOR_TAB);
                if let Some(body) = self.page.slots.get_mut(page::ADVISOR_TAB).and_then(|s| s.body()) {
                    body.show_growth();
                }
                return;
            }
            MapHover::Hist(HistPart::Slider) | MapHover::HistoryPanel | MapHover::Map => return,
        }
        let (key, v) = self.page.map.view_setting();
        self.keep(key, v.into());
    }

    /// The History slider's position under `x`.
    fn map_slide(&mut self, x: f32) {
        let m = &mut self.page.map;
        let Some((_, n)) = m.hist_slider() else { return };
        let Some(&(_, track)) = m.hist_rects.iter().find(|(p, _)| *p == HistPart::Slider) else { return };
        let (first, last) = crate::map_draw::history_track_centers(track);
        let v = if first < last { (((x - first) / (last - first)).clamp(0.0, 1.0) * n as f32).round() as usize } else { 0 };
        if Some(v) != m.hist.as_ref().map(|h| h.position()) {
            m.hist_seek(v);
        }
    }

    pub(crate) fn map_event_to_host(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        let (taken, redraw) = self.map_input(&crate::view_of(cx), cx.now(), event,
            mdshared_ui::platform::double_click_time(), |name, due| cx.timer_at(name, due));
        match redraw {
            Redraw::All => cx.request_redraw_all(),
            Redraw::Tweaks => self.run(cx, Cmd::Tweaks),
            Redraw::Room(r) => cx.request_redraw(r),
            Redraw::Nothing => {}
        }
        if taken && matches!(event, Event::PointerMove { .. }) {
            cx.set_cursor(Cursor::Default);
        }
        taken
    }

    fn map_input(&mut self, view: &View, now: Instant, event: &Event, interval: Duration,
        mut arm: impl FnMut(&str, Instant),
    ) -> (bool, Redraw) {
        let before = self.pending_map_reveal.as_ref().map(|(due, _)| *due);
        let result = self.map_event(view, now, event, interval);
        if let Some((due, _)) = &self.pending_map_reveal {
            if Some(*due) != before {
                arm("map-reveal", *due);
            }
        }
        result
    }

    /// The pointer over the map's room (the bar, the map, the History panel): true when the
    /// event was the map's.
    pub(crate) fn map_event(&mut self, view: &View, now: Instant, event: &Event, interval: Duration) -> (bool, Redraw) {
        let previous = if matches!(event, Event::Press { .. }) { self.map_press_due.take() } else { None };
        let mut redraw = Redraw::Nothing;
        if self.page.filter_input.menu_open() || self.page.input.menu_open() {
            return (false, redraw);
        }
        let l = self.page.lay(view.w, view.h);
        if l.map_bar.h <= 0.0 {
            return (false, redraw);
        }
        let slot = l.map.inset(1.0);
        let m = &mut self.page.map;
        let taken = match *event {
            Event::PointerMove { x, y } => {
                if m.sliding {
                    self.map_slide(x);
                    redraw = Redraw::All;
                    return (true, redraw);
                }
                let hit = m.hit(x, y, slot);
                let held = m.held;
                if hit.is_none() && held.is_none() {
                    if m.hover.take().is_some() || m.tip.take().is_some() {
                        m.leave();
                        redraw = Redraw::All;
                    }
                    return (false, redraw);
                }
                let before = m.hover;
                m.hover = if held.is_some() { Some(MapHover::Map) } else { hit };
                let mut changed = before != m.hover;
                if m.hover == Some(MapHover::Map) && m.presented == Some(slot) {
                    let rotate = held == Some(Button::Left);
                    let pan = matches!(held, Some(Button::Right | Button::Middle));
                    changed |= m.hover_at(x - slot.x, y - slot.y, rotate, pan);
                } else {
                    if held.is_some() {
                        m.track_pointer(x - slot.x, y - slot.y, true);
                    }
                    if before == Some(MapHover::Map) {
                        m.leave();
                        changed = true;
                    }
                }
                let page_hover = self.page.hover.take().is_some();
                let body_hover = self.page.slots.get_mut(self.page.tab).and_then(|s| s.body())
                    .is_some_and(|body| body.pointer_leave());
                let room = map_room(&l);
                redraw = hover_redraw(changed, page_hover || body_hover, room);
                true
            }
            Event::PointerLeave => {
                if m.hover.take().is_some() {
                    m.leave();
                    redraw = Redraw::All;
                }
                false
            }
            Event::Press { x, y, button, clicks } => {
                if m.held.is_some() || m.sliding {
                    return (true, redraw);
                }
                let Some(hit) = m.hit(x, y, slot) else { return (false, redraw) };
                match hit {
                    MapHover::Map if m.presented == Some(slot) => {
                        let double_click = button == Button::Left && clicks == 2;
                        if double_click {
                            if self.pending_map_reveal.as_ref().is_some_and(|(due, _)| Some(*due) == previous) {
                                self.pending_map_reveal = None;
                            }
                            m.zoom_at(x - slot.x, y - slot.y);
                        }
                        if button == Button::Left {
                            self.map_press_due = Some(now + interval);
                        }
                        m.press_at(x - slot.x, y - slot.y);
                        m.held = Some(button);
                        m.double_click = double_click;
                        m.tip = None;
                    }
                    MapHover::Map | MapHover::HistoryPanel => {}
                    MapHover::Hist(HistPart::Slider) if button == Button::Left => {
                        m.sliding = true;
                        self.map_slide(x);
                    }
                    other if button == Button::Left => {
                        m.armed.press(other);
                    }
                    _ => {}
                }
                redraw = Redraw::All;
                true
            }
            Event::Release { x, y, button } => {
                if m.sliding && button == Button::Left {
                    m.sliding = false;
                    redraw = Redraw::All;
                    return (true, redraw);
                }
                if m.held == Some(button) {
                    m.held = None;
                    let double_click = std::mem::take(&mut m.double_click);
                    let over = (m.presented == Some(slot) && m.hit(x, y, slot) == Some(MapHover::Map))
                        .then(|| m.node_at(x - slot.x, y - slot.y)).flatten();
                    let (px, py) = m.last_pointer;
                    let still = !double_click && m.drag_dist + (x - slot.x - px).hypot(y - slot.y - py) <= 6.0;
                    match button {
                        // a click (not a drag) picks the node in Tree View
                        Button::Left if still && slot.contains(x, y) => {
                            if let Some(n) = over {
                                if self.page.on_search() {
                                    if let (Some(due), Some(tree)) = (self.map_press_due, self.page.map.tree().cloned()) {
                                        self.pending_map_reveal.get_or_insert((due, crate::rowmenu::MapTile { tree, node: n }));
                                    }
                                } else {
                                    self.map_reveal(view, now, n);
                                }
                            }
                        }
                        // a right click that barely moved opens the row menu for the tile
                        Button::Right if still && slot.contains(x, y) => {
                            if let Some(n) = over {
                                self.map_row_menu(n, x, y);
                            }
                        }
                        _ => {}
                    }
                    redraw = Redraw::All;
                    return (true, redraw);
                }
                let over = m.hit(x, y, slot);
                if button != Button::Left {
                    return (false, redraw);
                }
                if let Some(fired) = m.armed.release(over.as_ref()) {
                    if fired == MapHover::Bar(BarItem::Tweaks) {
                        return (true, Redraw::Tweaks);
                    }
                    self.map_fire(now, fired);
                    redraw = Redraw::All;
                    return (true, redraw);
                }
                false
            }
            Event::Wheel { dy, .. } => {
                let (px, py) = self.pointer;
                match m.hit(px, py, slot) {
                    None => return (false, redraw),
                    Some(MapHover::Map) if m.presented == Some(slot) => {}
                    Some(_) => return (true, redraw),
                }
                let delta = (dy * 120.0 / 40.0).round() as i32;
                if delta != 0 && m.wheel_at(px - slot.x, py - slot.y, delta) {
                    redraw = Redraw::All;
                }
                true
            }
            _ => false,
        };
        (taken, redraw)
    }

    pub(crate) fn map_timer(&mut self, view: &View, now: Instant, name: &str) -> Option<bool> {
        (name == "map-reveal").then(|| self.finish_map_reveal(view, now))
    }

    fn finish_map_reveal(&mut self, view: &View, now: Instant) -> bool {
        let Some((_, tile)) = self.pending_map_reveal.take_if(|(due, _)| *due <= now) else { return false };
        if self.page.on_search() && self.page.map_slot(view).is_some() && tile.still_shown(self.page.shown_tree()) {
            self.map_reveal(view, now, tile.node);
            true
        } else {
            false
        }
    }

    /// A click on node `n` of the map: the node becomes Tree View's row, its folders opened, and
    /// Tree View is shown (1.0.16's `reveal`).
    pub(crate) fn map_reveal(&mut self, view: &View, now: Instant, n: usize) {
        self.show_tab_at(now, page::TREE_TAB);
        self.reveal_tree_node(view, n);
    }

    /// What a body asks of the tree and the map (the Advisor's Show in Tree and Growth links):
    /// Tree View is shown first, as 1.0.16's `TabTree` does, then the map is set.
    pub(crate) fn map_ask(&mut self, view: &View, now: Instant, ask: crate::tabs::MapAsk) {
        use crate::tabs::MapAsk;
        match ask {
            MapAsk::Reveal(n) => self.map_reveal(view, now, n),
            MapAsk::PlayHistory => {
                self.show_tab_at(now, page::TREE_TAB);
                if self.page.map.hist.is_none() {
                    let off = self.page.settings.bool("snapshots") != Some(true);
                    if let Some(said) = self.page.map.hist_toggle(off) {
                        self.page.said = Some(said);
                        return;
                    }
                }
                if self.page.map.hist.as_ref().is_some_and(|h| !h.is_playing()) {
                    self.page.map.hist_play();
                }
            }
            MapAsk::Tideline => {
                self.show_tab_at(now, page::TREE_TAB);
                self.page.map.set_view(Some(sprawl_map::views::Kind::Tideline));
                let (key, v) = self.page.map.view_setting();
                self.keep(key, v.into());
            }
            MapAsk::PaintGrowth => {
                self.show_tab_at(now, page::TREE_TAB);
                self.page.map.set_paint(sprawl_map::views::Paint::Growth);
            }
        }
    }

    /// The views' row menu for node `n`, at `(x, y)`: the tile's menu acts on the tile alone.
    fn map_row_menu(&mut self, n: usize, x: f32, y: f32) {
        if let Some(target) = self.map_row_target(n) {
            self.open_row_menu(target, x, y, false);
        }
    }

    pub(crate) fn map_row_target(&self, n: usize) -> Option<Target> {
        let tree = self.page.map.tree()?;
        tree.nodes.get(n)?;
        let surface = match self.page.tab {
            page::TREE_TAB => Surface::Tree,
            page::FILES_TAB => Surface::Files,
            page::SEARCH_TAB => Surface::Search,
            _ => Surface::Other,
        };
        let mut target = self.view_target(surface, vec![tree.path_of(n)], 1, true);
        target.tile = Some(crate::rowmenu::MapTile { tree: tree.clone(), node: n });
        Some(target)
    }

    /// The menu bar's map commands: Options > Show > Map and Options > Map's switches, File >
    /// Zoom in, Zoom out and Save Treemap Image.
    pub(crate) fn map_command(&mut self, cmd: Cmd) {
        let m = &mut self.page.map;
        match cmd {
            Cmd::MapSwitch(key) => {
                let on = !self.page.settings.bool(key).unwrap_or(!matches!(key, "oAlloc" | "oFree"));
                m.switch(key, on);
                self.page.set_map_switch(key, if on { "1" } else { "0" });
                self.write_setting(key, if on { "1" } else { "0" }.into());
            }
            Cmd::Antialias(value) => {
                m.switch(value, true);
                self.page.set_map_switch("aa", value);
                self.write_setting("aa", value.into());
            }
            Cmd::ZoomIn => {
                m.zoom_in();
            }
            Cmd::ZoomOut => {
                m.zoom_out();
            }
            Cmd::SaveMap => self.map_save(),
            _ => {}
        }
    }

    /// File > Save Treemap Image: the map's frame read back and written as a PNG in Pictures
    /// ("Sprawl treemap <stamp>.png"), as 1.0.16 writes it. A picture's run writes nothing.
    fn map_save(&mut self) {
        if !self.saves {
            return;
        }
        let m = &mut self.page.map;
        let Some(slot) = m.presented else { return };
        let Some((px, scale)) = m.gpu_size else { return };
        if m.tree().is_none() {
            return;
        }
        let path = sprawl_shell::format::user_dir("Pictures").join(format!("Sprawl treemap {}.png", sprawl_shell::format::stamp()));
        let captured = m.draw_frame(slot, px, scale, true, true);
        let msg = match m.picture.clone().filter(|_| captured) {
            Some((cw, ch, mut px)) => {
                for q in px.as_chunks_mut::<4>().0 {
                    q.swap(0, 2);
                    q[3] = 255;
                }
                match sprawl_advisor::write_local(&path, &sprawl_map::paint::png(cw, ch, &px), false) {
                    Ok(()) => format!("Saved the treemap picture to {}", path.display()),
                    Err(e) => format!("Couldn't save the picture: {e}"),
                }
            }
            None => "Couldn't read the treemap picture back from the GPU".to_string(),
        };
        self.page.said = Some(msg);
    }
}

fn map_room(l: &page::Lay) -> Rect {
    Rect::new(l.map_bar.x, l.map_bar.y, l.map_bar.w, l.map_bar.h + l.map.h)
}

fn wake_map(anim: &mut mdshared_ui::anim::Animator, motion: Option<Instant>, history: Option<Instant>, gpu_retry: Option<Instant>) -> bool {
    let at = motion.into_iter().chain(history).chain(gpu_retry).min();
    if let Some(at) = at {
        anim.wake_at(at);
    }
    at.is_some()
}

fn schedule_map(anim: &mut mdshared_ui::anim::Animator, now: Instant, map: &crate::map::MapView, changed: bool, scanning: bool, lights: Option<Instant>) -> bool {
    let moving = if map.views_on() { map.views.moving } else { changed };
    let active = scanning || (map.gpu_retry.ready() && !map.waiting() && (moving || !map.drawn_once));
    let motion = active.then(|| now + Duration::from_millis(if scanning { 33 } else { 16 }));
    let history = map.hist.as_ref().and_then(|h| h.playback_deadline()).into_iter().chain(map.history_deadline).min();
    let retry = map.gpu_retry.deadline().into_iter().chain(lights).min();
    wake_map(anim, motion, history, retry)
}

enum SurfaceOp {
    Attach,
    Place(Rect, mdshared_ui::gfx::Rgb),
    Hide,
    Capture(Rect),
}

fn menu_needs_picture(bounds: Option<Rect>, slot: Rect) -> bool {
    bounds.is_some_and(|b| {
        if b.w <= 0.0 || b.h <= 0.0 {
            return true;
        }
        let b = b.inset(-page::GLASS_REACH);
        b.x < slot.right() && slot.x < b.right() && b.y < slot.bottom() && slot.y < b.bottom()
    })
}

pub(crate) fn device_size(p: &Painter, slot: Rect) -> (u32, u32) {
    let (x0, y0, x1, y1) = p.dev_rect(slot);
    ((x1 - x0).max(1) as u32, (y1 - y0).max(1) as u32)
}

/// What a pointer move over the map's room asks to be drawn again.
#[derive(Debug, PartialEq)]
pub(crate) enum Redraw {
    Nothing,
    /// The map's room: its bar (the hovered path), the map and the tooltip, which stays inside
    /// the map's slot.
    Room(Rect),
    All,
    Tweaks,
}

/// A pointer move over the map: when only the map's hover changed, its room is drawn again; the
/// whole window only when a hover elsewhere on the page was let go of too. Drawing the whole
/// window for every step of the pointer held the map to some 30 frames a second while hovering.
pub(crate) fn hover_redraw(changed: bool, page_hover: bool, room: Rect) -> Redraw {
    if page_hover {
        Redraw::All
    } else if changed {
        Redraw::Room(room)
    } else {
        Redraw::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{listing::{Scan, tests::tree_of}, page::{Page, FILES_TAB}};
    use std::sync::Arc;

    const VIEW: View = View { w: 1360.0, h: 860.0, active: true, maximized: false, caret_on: false, bar_active: false };

    fn map_window(mode: Mode) -> (Next, Rect) {
        let mut settings = sprawl_shell::settings::Settings::default();
        settings.remember("animate", "1");
        let mut page = Page::new(true, false, &settings, false);
        let tree = Arc::new(tree_of(&[("folder", 0, 0, true), ("one.bin", 1, 500, false), ("two.txt", 0, 100, false)]));
        page.tab = FILES_TAB;
        page.tree = Some(tree.clone());
        page.tree_changed();
        page.map.set_mode(mode);
        page.map.scene.animate = false;
        page.map.scan = Some(Arc::new(Scan::from_arc(tree, (1, true))));
        let slot = page.map_slot(&VIEW).unwrap();
        for _ in 0..10 {
            page.map.update_by(slot.w, slot.h, 0.05);
        }
        page.map.presented = Some(slot);
        (Next::new(page, None, Vec::new(), true, None, Default::default()), slot)
    }

    struct Headless {
        now: Instant,
        anim: mdshared_ui::anim::Animator,
        layer: MapLayer,
        read_back: bool,
        busy: bool,
    }

    impl Headless {
        fn new() -> Self {
            Self { now: Instant::now(), anim: mdshared_ui::anim::Animator::new(), layer: MapLayer::Absent, read_back: false, busy: false }
        }

        fn frame(&mut self, n: &mut Next) -> (Option<(Rect, bool)>, Option<Instant>) {
            let mut bmp = mdshared_text::Bitmap::new(1, 1);
            let mut gfx = mdshared_ui::gfx::Gfx::new();
            let p = Painter::new(&mut bmp, &mut gfx, 1.0);
            self.anim.begin_frame(self.now);
            let frame = n.map_frame(self, &p, &VIEW);
            (frame, self.anim.end_frame())
        }

        fn place(&mut self, n: &mut Next, frame: Option<(Rect, bool)>) {
            let mut bmp = mdshared_text::Bitmap::new(1, 1);
            let mut gfx = mdshared_ui::gfx::Gfx::new();
            let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
            n.paint_map_surface(&mut p, &VIEW, frame, self.now, self.layer, |_, _, _| true);
        }
    }

    impl MapFrameHost for Headless {
        fn now(&self) -> Instant { self.now }
        fn scale(&self) -> f32 { 1.0 }
        fn frosted(&self) -> bool { false }
        fn map_layer(&self, _: &crate::map::MapView) -> MapLayer { self.layer }
        fn rebuild_map_layers(&mut self) -> bool { false }
        fn draw_map(&mut self, m: &mut crate::map::MapView, slot: Rect, _: (u32, u32), busy: bool, read_back: bool) {
            self.read_back = read_back;
            self.busy = busy;
            if !m.gpu_retry.ready() {
                return;
            }
            m.drawn_once = true;
            m.frame_slot = Some(slot);
            m.presented = Some(slot);
            if read_back {
                m.picture = Some((1, 1, vec![0, 0, 0, 255]));
            }
        }
        fn anim(&mut self) -> &mut mdshared_ui::anim::Animator { &mut self.anim }
        fn animating(&mut self, _: Rect) {}
    }

    #[test]
    fn late_composition_failures_exhaust_the_budget_across_generations() {
        let (mut n, slot) = map_window(Mode::Map);
        let mut host = Headless::new();
        for generation in 1..=3 {
            host.layer = MapLayer::Ready(generation);
            let (frame, _) = host.frame(&mut n);
            assert_eq!(frame, Some((slot, true)));
            host.place(&mut n, frame);
            assert_eq!(n.page.map.show, Show::Layer);
            assert!(n.map_presented(host.now, MapLayer::Ready(generation + 1), true));
            host.now += Duration::from_secs(1);
        }
        assert!(n.page.map.layer_retry.exhausted());
        host.layer = MapLayer::Ready(4);
        let (frame, _) = host.frame(&mut n);
        assert_eq!(frame, Some((slot, false)));
        assert!(host.read_back && n.page.map.picture.is_some());

        n.page.map.rearm_retries();
        n.page.map.layer_failed(host.now);
        host.now += Duration::from_secs(1);
        let (frame, _) = host.frame(&mut n);
        host.place(&mut n, frame);
        assert!(!n.map_presented(host.now, host.layer, false));
        n.page.map.layer_failed(host.now);
        assert!(!n.page.map.layer_retry.exhausted());
        host.now += Duration::from_secs(1);
        let (frame, _) = host.frame(&mut n);
        host.place(&mut n, frame);
        assert!(!n.map_presented(host.now, host.layer, true));
        n.page.map.layer_failed(host.now);
        n.page.map.layer_failed(host.now);
        assert!(!n.page.map.layer_retry.exhausted());
    }

    #[test]
    fn layers_rebuilt_rearms_exhausted_creation_when_the_layer_is_absent() {
        let (mut n, _) = map_window(Mode::Map);
        let now = Instant::now();
        for _ in 0..3 {
            n.page.map.layer_create_retry.fail(now, Duration::from_secs(1));
        }
        assert!(n.page.map.layer_create_retry.exhausted());
        n.event(Event::LayersRebuilt, MapLayer::Absent, |n, _, redraw, create| {
            assert!(redraw && create);
            assert!(n.page.map.layer_create_retry.ready());
        });
    }

    #[test]
    fn a_confirmed_rebuild_rearms_rendering_without_forgiving_composition_failures() {
        let (mut n, slot) = map_window(Mode::Map);
        let mut host = Headless::new();
        let dispatch = |_: &mut Next, _: Event, redraw: bool, create: bool| assert!(redraw && !create);
        for _ in 0..3 {
            n.page.map.gpu_retry.fail(host.now, Duration::from_secs(1));
        }
        assert!(n.page.map.gpu_retry.exhausted());

        host.layer = MapLayer::Down;
        n.event(Event::LayersRebuilt, host.layer, dispatch);
        assert!(n.page.map.gpu_retry.exhausted(), "an unusable target cannot rearm rendering");
        host.layer = MapLayer::Ready(1);
        host.frame(&mut n);
        assert!(!n.page.map.drawn_once, "the exhausted renderer cannot draw before the rebuild event");

        for generation in 1..=3 {
            host.layer = MapLayer::Ready(generation);
            n.event(Event::LayersRebuilt, host.layer, dispatch);
            let (frame, _) = host.frame(&mut n);
            assert!(n.page.map.drawn_once, "a confirmed recovery must draw at the same size");
            assert_eq!(frame, Some((slot, true)));
            host.place(&mut n, frame);
            assert!(n.map_presented(host.now, MapLayer::Ready(generation + 1), true));
            host.now += Duration::from_secs(1);
        }
        host.layer = MapLayer::Ready(4);
        n.event(Event::LayersRebuilt, host.layer, dispatch);
        assert!(n.page.map.layer_retry.exhausted());
        assert_eq!(host.frame(&mut n).0, Some((slot, false)));
        assert!(host.read_back);
    }

    #[test]
    fn help_cards_draw_over_the_map_without_a_composition_layer() {
        let (mut n, slot) = map_window(Mode::Map);
        let mut host = Headless::new();
        host.layer = MapLayer::Ready(1);
        assert_eq!(host.frame(&mut n).0, Some((slot, true)));
        n.page.help_card = Some(crate::help::Card::new(crate::help::Content::Shortcuts));
        assert_eq!(host.frame(&mut n).0, Some((slot, false)));
        assert!(host.read_back);
        n.page.help_card = None;
        assert_eq!(host.frame(&mut n).0, Some((slot, true)));
    }

    #[test]
    fn a_waffle_without_reclaimable_cells_leaves_no_host_deadline() {
        let (mut n, _) = map_window(Mode::Map);
        n.page.map.scene.animate = true;
        n.page.map.set_view(Some(sprawl_map::views::Kind::Waffle));
        let mut host = Headless::new();
        assert!(host.frame(&mut n).1.is_some(), "the introduction schedules a frame");
        n.page.map.views.since = sprawl_map::views::time_now() - 1.0;
        for _ in 0..8 {
            if host.frame(&mut n).1.is_none() {
                assert!(!n.page.map.views.moving);
                return;
            }
            host.now += Duration::from_millis(16);
        }
        panic!("Waffle kept scheduling without reclaimable cells");
    }

    #[test]
    fn city_lights_schedule_the_next_host_frame_and_treemap_sleeps() {
        let (mut n, _) = map_window(Mode::City);
        n.page.map.scene.animate = true;
        let mut host = Headless::new();
        let mut idle_deadline = None;
        for _ in 0..240 {
            let (_, due) = host.frame(&mut n);
            if !host.busy {
                idle_deadline = due;
                break;
            }
            host.now += Duration::from_millis(16);
        }
        let due = idle_deadline.expect("settled City still schedules its lights");
        assert!(due > host.now && due <= host.now + Duration::from_millis(125));
        host.now = due;
        assert_eq!(host.frame(&mut n).1, Some(host.now + Duration::from_millis(125)));
        assert!(host.busy);
        n.page.map.set_mode(Mode::Map);
        n.page.map.scene.animate = false;
        for _ in 0..8 {
            if host.frame(&mut n).1.is_none() { return; }
            host.now += Duration::from_millis(16);
        }
        panic!("settled Treemap kept scheduling");
    }

    #[test]
    fn idle_city_wakes_advance_the_camera_as_far_as_continuous_frames() {
        let (mut idle, _) = map_window(Mode::City);
        let (mut continuous, _) = map_window(Mode::City);
        let mut host = Headless::new();
        let mut frequent = Headless::new();
        frequent.now = host.now;
        host.frame(&mut idle);
        frequent.frame(&mut continuous);
        idle.page.map.scene.animate = true;
        continuous.page.map.scene.animate = true;

        let mut wake = None;
        for _ in 0..240 {
            host.now += Duration::from_millis(10);
            frequent.now = host.now;
            frequent.frame(&mut continuous);
            let (_, due) = host.frame(&mut idle);
            if !host.busy {
                wake = due;
                break;
            }
        }
        host.now = wake.expect("a settled City has a scheduled lights frame");
        let mut previous = idle.page.map.scene.eye;
        for _ in 0..3 {
            while frequent.now < host.now {
                frequent.now = (frequent.now + Duration::from_millis(10)).min(host.now);
                frequent.frame(&mut continuous);
            }
            let (_, due) = host.frame(&mut idle);
            let eye = idle.page.map.scene.eye;
            assert_ne!(eye, previous, "the camera sways without input");
            for (a, b) in eye.into_iter().zip(continuous.page.map.scene.eye) {
                assert!((a - b).abs() < 0.02, "idle eye {eye:?} differs from continuous {:?}", continuous.page.map.scene.eye);
            }
            previous = eye;
            assert_eq!(due, Some(host.now + Duration::from_millis(125)));
            host.now = due.unwrap();
        }
    }

    #[test]
    fn a_history_result_finished_in_settings_survives_its_expired_deadline() {
        let (mut n, _) = map_window(Mode::Map);
        let base = crate::tests::history_fixture();
        let m = &mut n.page.map;
        m.history_source = crate::map::HistorySource::Fixture(Some(base.path().to_path_buf()));
        let (tx, rx) = std::sync::mpsc::channel();
        m.history_wake = Some(Arc::new(move || { let _ = tx.send(()); }));
        assert!(m.hist_toggle(false).is_none());
        m.hist_seek(0);
        let deadline = m.history_deadline.expect("snapshot read started");
        // Settings draws without map_frame. Wait for both the result and the finished-worker wake.
        for _ in 0..2 {
            rx.recv_timeout(Duration::from_secs(2)).unwrap();
        }
        let mut host = Headless::new();
        host.now = deadline + Duration::from_secs(1);
        host.frame(&mut n);
        let m = &n.page.map;
        assert!(n.page.said.is_none());
        assert!(m.hist.as_ref().unwrap().hist_view().0.is_some());
        assert_eq!(m.history_deadline, None);
    }

    #[test]
    fn overdue_history_with_a_worker_still_open_reports_a_timeout() {
        let (mut n, _) = map_window(Mode::Map);
        let base = crate::tests::history_fixture();
        let (ready, entered) = std::sync::mpsc::channel();
        let (release, resume) = std::sync::mpsc::channel::<()>();
        let resume = std::sync::Mutex::new(resume);
        let m = &mut n.page.map;
        m.history_source = crate::map::HistorySource::Fixture(Some(base.path().to_path_buf()));
        m.history_wake = Some(Arc::new(move || {
            let _ = ready.send(());
            let _ = resume.lock().unwrap().recv();
        }));
        assert!(m.hist_toggle(false).is_none());
        let due = m.history_deadline.unwrap();
        entered.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(m.hist_tick_at(due).unwrap().contains("timed out"));
        assert!(m.hist.is_none() && m.history_deadline.is_none());
        drop(release);
    }

    fn pointer_on_tile(n: &Next, slot: Rect) -> (f32, f32) {
        for y in (20..slot.h as i32 - 20).step_by(4) {
            for x in (20..slot.w as i32 - 20).step_by(4) {
                if n.page.map.node_at(x as f32, y as f32).is_some_and(|id| id > 0) {
                    return (slot.x + x as f32, slot.y + y as f32);
                }
            }
        }
        panic!("fixture must have a pickable tile");
    }

    fn event(n: &mut Next, event: Event) -> (bool, Redraw) {
        let mut result = (false, Redraw::Nothing);
        n.event(event, MapLayer::Absent, |n, event, _, _| result = n.map_input(&VIEW, Instant::now(), &event, Duration::from_millis(500), |_, _| {}));
        result
    }

    #[test]
    fn hovering_the_map_draws_its_room_again_not_the_window() {
        let (mut n, slot) = map_window(Mode::Map);
        let (x, y) = pointer_on_tile(&n, slot);
        let l = n.page.lay(VIEW.w, VIEW.h);
        let room = Rect::new(l.map_bar.x, l.map_bar.y, l.map_bar.w, l.map_bar.h + l.map.h);
        assert_eq!(event(&mut n, Event::PointerMove { x, y }), (true, Redraw::Room(room)));
        assert!(n.page.map.tip.is_some());
        assert_ne!(n.page.map.path_line, n.page.map.root_line());
        event(&mut n, Event::PointerMove { x: slot.x + 1.0, y: slot.y + 1.0 });
        assert_eq!(n.page.map.path_line, n.page.map.root_line());
    }

    #[test]
    fn entering_the_map_clears_the_previous_bodys_hover() {
        struct Hovered(std::rc::Rc<std::cell::Cell<bool>>);
        impl crate::tabs::Body for Hovered {
            fn paint(&mut self, _: &mut Painter, _: Rect, _: &crate::tabs::Frame) {}
            fn pointer_leave(&mut self) -> bool { self.0.replace(false) }
        }
        let (mut n, slot) = map_window(Mode::Map);
        let hovered = std::rc::Rc::new(std::cell::Cell::new(true));
        n.page.slots[FILES_TAB] = crate::tabs::Slot::built(Hovered(hovered.clone()));
        assert_eq!(event(&mut n, Event::PointerMove { x: slot.cx(), y: slot.cy() }), (true, Redraw::All));
        assert!(!hovered.get());
    }

    #[test]
    fn narrowing_the_tree_clears_galaxy_picks_before_any_draw() {
        let (mut n, slot) = map_window(Mode::Galaxy);
        let (x, y) = pointer_on_tile(&n, slot);
        event(&mut n, Event::PointerMove { x, y });
        assert!(n.page.map.tip.is_some_and(|tip| tip.0 > 0));
        n.page.filtered = Some(("*.missing".into(), Arc::new(tree_of(&[]))));
        n.page.tree_changed();
        assert!(n.page.map.presented.is_none());
        assert!(n.page.map.galaxy.hover.is_none());
        assert!(n.page.map.labels.is_empty());
        assert!(n.page.map.tip.is_none());
        event(&mut n, Event::PointerMove { x, y });
        assert_eq!(n.page.map.node_at(x - slot.x, y - slot.y), None);
        assert_eq!(n.page.map.path_line, n.page.map.root_line());
    }

    #[test]
    fn wheel_uses_the_last_move_over_the_slot() {
        let (mut n, slot) = map_window(Mode::Galaxy);
        let (mut expected, _) = map_window(Mode::Galaxy);
        let (x, y) = (slot.cx() + 20.0, slot.cy());
        event(&mut n, Event::PointerMove { x, y });
        assert_eq!(event(&mut n, Event::Wheel { dx: 0.0, dy: 40.0, precise: false }), (true, Redraw::All));
        expected.page.map.wheel_at(x - slot.x, y - slot.y, 120);
        n.page.map.update_by(slot.w, slot.h, 0.05);
        expected.page.map.update_by(slot.w, slot.h, 0.05);
        assert_eq!(n.page.map.galaxy.vp, expected.page.map.galaxy.vp);
    }

    fn search_map_window(mode: Mode) -> (Next, Rect) {
        let (mut n, _) = map_window(mode);
        n.page.tab = page::SEARCH_TAB;
        n.page.search_map = true;
        n.page.places.push(Arc::new(crate::find::of_scan(n.page.tree.clone().unwrap())));
        n.page.field.field_mut().set_text("two");
        crate::picture_search(&mut n.page);
        let slot = n.page.map_slot(&VIEW).unwrap();
        for _ in 0..10 {
            n.page.map.update_by(slot.w, slot.h, 0.05);
        }
        n.page.map.presented = Some(slot);
        (n, slot)
    }

    fn pointer_on_folder(n: &Next, slot: Rect) -> (f32, f32) {
        (0..slot.h as i32).step_by(4).find_map(|y| {
            (0..slot.w as i32).step_by(4).find_map(|x| {
                matches!(n.page.map.node_at(x as f32, y as f32), Some(1 | 2))
                    .then_some((slot.x + x as f32, slot.y + y as f32))
            })
        }).expect("folder tile")
    }

    #[test]
    fn search_map_tile_ignores_unrelated_picks_and_refuses_a_replaced_tree() {
        use crate::{RowCmd, RowRun};

        let (mut n, slot) = search_map_window(Mode::Galaxy);
        let mut other = tree_of(&[("two-other.txt", 0, 5, false)]);
        other.root_path = r"E:\Other".into();
        let mut other = crate::find::of_scan(Arc::new(other));
        other.scan = false;
        n.page.places.push(Arc::new(other));
        crate::picture_search(&mut n.page);
        assert_eq!(n.page.hits.rows.len(), 2);
        n.page.toggle_pick(0);
        n.page.toggle_pick(1);
        let (x, y) = pointer_on_folder(&n, slot);
        let tile = n.page.map.node_at(x - slot.x, y - slot.y).unwrap();
        event(&mut n, Event::Press { x, y, button: Button::Right, clicks: 1 });
        assert!(event(&mut n, Event::Release { x, y, button: Button::Right }).0);
        let target = n.page.row_menu.take().expect("tile menu").target;
        assert_eq!(target.surface, Surface::Search);
        assert!(target.on_scan && target.search.is_none());
        assert_eq!(target.picked, 1);
        assert_eq!(target.paths[0].named_path(), n.page.shown_tree().unwrap().path_of(tile));
        assert_eq!(n.page.picks.len(), 2);
        assert_eq!(n.resolve_row(RowCmd::InTree, target.clone()), RowRun::RevealTree(tile));

        let mut replacement = (**n.page.shown_tree().unwrap()).clone();
        replacement.nodes[tile].name = "replacement".into();
        n.page.tree = Some(Arc::new(replacement));
        n.page.tree_changed();
        for cmd in [RowCmd::InTree, RowCmd::MapHere, RowCmd::Open, RowCmd::Explore] {
            assert_eq!(n.resolve_row(cmd, target.clone()), RowRun::Nothing);
        }
    }

    #[test]
    fn search_map_navigation_uses_a_tile_node_even_when_path_lookup_is_ambiguous() {
        let (mut n, _) = search_map_window(Mode::Galaxy);
        let tree = Arc::new(tree_of(&[("Docs", 0, 5, true), ("docs", 0, 6, true)]));
        n.page.tree = Some(tree.clone());
        n.page.tree_changed();
        let lookup = sprawl_advisor::find_path(&tree, &tree.path_of(2)).unwrap();
        assert_ne!(lookup, 2, "the path lookup cannot distinguish case variants");
        let target = n.map_row_target(2).unwrap();
        assert_eq!(n.resolve_row(crate::RowCmd::MapHere, target), crate::RowRun::MapHere(2));
    }

    #[test]
    fn about_map_tile_does_not_offer_overwrite() {
        let (mut n, _) = search_map_window(Mode::Galaxy);
        n.page.tab = page::ABOUT_TAB;
        let target = n.map_row_target(1).unwrap();
        assert!(!target.surface.can_overwrite());
        n.overwrite_row_menu(target);
        assert!(!n.page.deleting.modal());
    }

    struct MapClicks {
        start: Instant,
        interval: Duration,
        clicks: mdshared_ui::clicks::ClickCounter<Button>,
        timer: Option<(String, Instant)>,
    }

    impl MapClicks {
        fn new() -> Self {
            Self { start: Instant::now(), interval: Duration::from_millis(500), clicks: Default::default(), timer: None }
        }

        fn input(&mut self, n: &mut Next, ms: u64, point: (f32, f32), press: bool) -> bool {
            let now = self.start + Duration::from_millis(ms);
            let (x, y) = point;
            let button = Button::Left;
            let event = if press {
                let clicks = self.clicks.press(now, point, button, self.interval, (2.0, 2.0));
                Event::Press { x, y, button, clicks }
            } else {
                Event::Release { x, y, button }
            };
            n.map_input(&VIEW, now, &event, self.interval, |name, due| self.timer = Some((name.into(), due))).0
        }

        fn deliver(&mut self, n: &mut Next, ms: u64) -> Option<bool> {
            let now = self.start + Duration::from_millis(ms);
            let (name, _) = self.timer.take_if(|(_, due)| *due <= now)?;
            n.map_timer(&VIEW, now, &name)
        }
    }

    #[test]
    fn two_complete_search_map_clicks_zoom_and_cancel_the_pending_reveal() {
        let (mut n, slot) = search_map_window(Mode::Galaxy);
        let point = pointer_on_folder(&n, slot);
        let mut clicks = MapClicks::new();
        for (ms, press) in [(0, true), (40, false), (150, true), (200, false)] {
            assert!(clicks.input(&mut n, ms, point, press));
            assert_eq!(n.page.tab, page::SEARCH_TAB);
            if ms == 40 {
                assert!(clicks.timer.is_some());
                assert_eq!(n.page.map.root, 0);
            }
        }
        assert_eq!(n.page.map.root, 1);
        assert_eq!(clicks.deliver(&mut n, 500), Some(false));
        assert_eq!(n.page.tab, page::SEARCH_TAB);
    }

    #[test]
    fn a_single_search_map_click_reveals_only_when_its_deadline_passes() {
        let (mut n, slot) = search_map_window(Mode::Galaxy);
        let point = pointer_on_folder(&n, slot);
        let mut clicks = MapClicks::new();
        assert!(clicks.input(&mut n, 0, point, true));
        assert!(clicks.input(&mut n, 400, point, false));
        assert_eq!(clicks.deliver(&mut n, 499), None);
        assert_eq!(n.page.tab, page::SEARCH_TAB);
        assert_eq!(clicks.deliver(&mut n, 500), Some(true));
        assert_eq!(n.page.tab, page::TREE_TAB);
    }

    #[test]
    fn a_press_at_650_ms_keeps_the_first_tile_when_timer_delivery_is_late() {
        let (mut n, slot) = search_map_window(Mode::Galaxy);
        let point = pointer_on_folder(&n, slot);
        let tile = n.page.map.node_at(point.0 - slot.x, point.1 - slot.y).unwrap();
        let mut clicks = MapClicks::new();
        assert!(clicks.input(&mut n, 0, point, true));
        assert!(clicks.input(&mut n, 400, point, false));
        // The event loop can deliver a press before it drains an already due timer.
        assert!(clicks.input(&mut n, 650, point, true));
        assert_eq!(clicks.deliver(&mut n, 650), Some(true));
        assert_eq!(n.page.tab, page::TREE_TAB);
        let shown = n.page.slots[page::TREE_TAB].body().and_then(|body| body.primary_node());
        let waiting = n.pending_tree_reveal.as_ref().map(|(_, node)| *node);
        assert_eq!(shown.or(waiting), Some(tile));
    }

    #[test]
    fn settled_search_map_redraws_when_new_matches_replace_or_clear_the_lens() {
        let (mut n, slot) = search_map_window(Mode::Map);
        let mut host = Headless::new();
        host.frame(&mut n);
        n.page.map.gpu_size = Some(((((slot.w).round() as u32), ((slot.h).round() as u32)), 1.0));
        n.page.map.show = Show::Picture;
        assert!(n.page.map.drawn_once);
        assert!(n.page.map.scene.lens.as_ref().unwrap().0[3] != 0);
        assert!(!n.page.map.scene.animate);

        host.frame(&mut n);
        assert!(!host.read_back, "the existing static frame is reused");
        for query in ["one", "unmatched"] {
            n.page.field.field_mut().set_text(query);
            crate::picture_search(&mut n.page);
            host.frame(&mut n);
            assert!(host.read_back, "one frame for {query}");
            host.frame(&mut n);
            assert!(!host.read_back, "settled after {query}");
        }
        assert!(n.page.map.scene.lens.is_none());
    }

    #[test]
    fn showing_a_cleaner_parts_files_lights_its_scan_and_opens_the_map() {
        use crate::advisor_page::CleanersTab;
        use crate::cleaners_page::{self, Hit};
        use std::{cell::RefCell, rc::Rc};

        let (mut n, _) = map_window(Mode::Map);
        let tree = n.page.tree.clone().unwrap();
        let mut cleaners = cleaners_page::tests::page();
        let mut own = cleaners.own.take().unwrap();
        let finding = own.report.findings.iter().position(|f|
            f.source == sprawl_advisor::Source::Rule("app.discord/cache".into())).unwrap();
        own.report.nodes[finding] = Some(1);
        cleaners.take(cleaners_page::tests::own_with(tree.clone(), own.report));
        let cleaners = Rc::new(RefCell::new(cleaners));
        n.page.slots[page::CLEANERS_TAB] = crate::tabs::Slot::built(CleanersTab(cleaners.clone()));
        n.page.tab = page::CLEANERS_TAB;
        let mut host = Headless::new();
        assert!(host.frame(&mut n).0.is_none());

        let part = Hit::Part("app.discord/cache".into());
        assert!(cleaners.borrow_mut().act(&part));
        assert!(cleaners.borrow_mut().act(&Hit::Files));
        assert!(host.frame(&mut n).0.is_some());
        for (w, h) in [(VIEW.w, VIEW.h), page::MIN_SIZE] {
            let layout = n.page.lay(w, h);
            assert_eq!(layout.pane.bottom(), layout.map_bar.y);
            assert!(layout.map.h > 2.0 && layout.map.bottom() <= h);
        }
        let lens = n.page.map.scene.lens.as_ref().unwrap().0.clone();
        let lit = sprawl_shell::search_logic::LENS_MATCH;
        assert_eq!(lens.as_slice(), &[0, lit, lit, 0]);
        host.frame(&mut n);
        assert!(Arc::ptr_eq(&lens, &n.page.map.scene.lens.as_ref().unwrap().0));

        n.page.map.shown = false;
        assert_eq!(n.page.map_room(), page::MapRoom::Bar);
        n.page.map.shown = true;
        n.page.tab = FILES_TAB;
        assert!(host.frame(&mut n).0.is_some());
        assert!(n.page.map.scene.lens.is_none());
        n.page.tab = page::CLEANERS_TAB;
        assert!(host.frame(&mut n).0.is_some());

        n.page.filtered = Some(("cache".into(), Arc::new((*tree).clone())));
        assert!(host.frame(&mut n).0.is_none());
        assert!(n.page.map.scene.lens.is_none());
        n.page.filtered = None;
        n.page.header.job = Some(crate::header::Job {
            subject: tree.root_path.clone(), progress: Arc::new(Default::default()), started: host.now,
        });
        assert!(host.frame(&mut n).0.is_none());
        assert!(n.page.map.scene.lens.is_none());
        n.page.header.job = None;
        n.page.tree = Some(Arc::new((*tree).clone()));
        assert!(host.frame(&mut n).0.is_none());
        assert!(n.page.map.scene.lens.is_none());

        n.page.tree = Some(tree);
        assert!(host.frame(&mut n).0.is_some());
        assert!(cleaners.borrow_mut().act(&Hit::Files));
        assert!(host.frame(&mut n).0.is_none());
        assert!(n.page.map.scene.lens.is_none());
    }

    #[test]
    fn a_map_tile_captures_its_scan_identity_for_external_row_actions() {
        use crate::{RowRun, RowCmd, explore_rows_with, row_action::ROW_DRIVE_CHANGED};
        use sprawl_shell::drives::{VolumeStamp, drive_root};

        let (mut n, _) = map_window(Mode::Galaxy);
        let path = n.page.map.tree().unwrap().path_of(2);
        let root = drive_root(&path).unwrap();
        let disk = |serial| VolumeStamp { root: root.clone(), identity: Some((serial, "fixture".into())), network: None };
        n.page.scan_volumes.single = Some(disk(1));
        let target = n.map_row_target(2).unwrap();
        n.page.scan_volumes.single = Some(disk(2));
        let RowRun::Explore(rows) = n.resolve_row(RowCmd::Explore, target.clone()) else { panic!("Show in Explorer") };
        let note = explore_rows_with(&rows, |_| Some(disk(2)), |_| panic!("replacement metadata"),
            |_| None::<()>, |_| crate::row_action::PathAliases::default(), |_| panic!("replacement resolution"), |_, _| panic!("replacement disk"));
        assert_eq!(note, Some(Err(ROW_DRIVE_CHANGED.into())));
        assert_eq!(n.resolve_row(RowCmd::MapHere, target), RowRun::MapHere(2));
    }

    #[test]
    fn a_left_drag_rotation_does_not_reveal_a_row() {
        let (mut n, slot) = map_window(Mode::Galaxy);
        let (x, y) = pointer_on_tile(&n, slot);
        event(&mut n, Event::Press { x, y, button: Button::Left, clicks: 1 });
        event(&mut n, Event::PointerMove { x: x + 10.0, y });
        event(&mut n, Event::PointerMove { x, y });
        assert!(event(&mut n, Event::Release { x, y, button: Button::Left }).0);
        assert_eq!(n.page.tab, FILES_TAB);
    }

    #[test]
    fn a_different_button_does_not_end_the_gesture() {
        let (mut n, slot) = map_window(Mode::Galaxy);
        let (x, y) = pointer_on_tile(&n, slot);
        event(&mut n, Event::Press { x, y, button: Button::Left, clicks: 1 });
        event(&mut n, Event::Release { x, y, button: Button::Right });
        assert_eq!(n.page.map.held, Some(Button::Left));
    }

    #[test]
    fn the_release_after_a_double_click_does_not_reveal_a_row() {
        let (mut n, slot) = map_window(Mode::Galaxy);
        let (x, y) = pointer_on_tile(&n, slot);
        event(&mut n, Event::Press { x, y, button: Button::Left, clicks: 2 });
        n.page.map.presented = Some(slot);
        assert!(event(&mut n, Event::Release { x, y, button: Button::Left }).0);
        assert_eq!(n.page.tab, FILES_TAB);
        // An ordinary click at the same geometry switches from File View to Tree View.
        assert!(n.page.map.node_at(x - slot.x, y - slot.y).is_some());
        event(&mut n, Event::Press { x, y, button: Button::Left, clicks: 1 });
        event(&mut n, Event::Release { x, y, button: Button::Left });
        assert_eq!(n.page.tab, page::TREE_TAB);
    }

    #[test]
    fn the_filters_open_edit_menu_reserves_map_input() {
        let (mut n, slot) = map_window(Mode::Map);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let filter = n.page.lay(VIEW.w, VIEW.h).filter;
        let area = n.page.filter.input_area(filter, 1.0);
        n.page.filter_input.secondary_press(n.page.filter.field_mut(), &mut gfx, area, (filter.cx(), filter.cy()), Instant::now());
        assert!(n.page.filter_input.menu_open());
        assert_eq!(event(&mut n, Event::Press { x: slot.cx(), y: slot.cy(), button: Button::Left, clicks: 1 }), (false, Redraw::Nothing));
        assert!(n.page.map.held.is_none());
    }

    #[test]
    fn history_panel_background_does_not_pass_clicks_through() {
        let (mut n, slot) = map_window(Mode::Map);
        let (x, y) = pointer_on_tile(&n, slot);
        n.page.map.hist = Some(sprawl_shell::history_logic::Hist::new(Vec::new(), n.page.map.gen));
        n.page.map.hist_panel = Some(Rect::new(x - 10.0, y - 10.0, 30.0, 30.0));
        event(&mut n, Event::Press { x, y, button: Button::Left, clicks: 1 });
        assert!(n.page.map.held.is_none());
        event(&mut n, Event::Release { x, y, button: Button::Left });
        assert_eq!(n.page.tab, FILES_TAB);
    }

    #[test]
    fn a_lost_press_cancels_the_map_bars_armed_control() {
        let (mut n, _) = map_window(Mode::Map);
        n.page.map.armed.press(MapHover::Bar(BarItem::History));
        n.let_go_presses();
        assert!(n.page.map.armed.held().is_none());
    }

    #[test]
    fn attachment_and_placement_failures_hide_capture_and_paint_until_retries_end() {
        for attach_ok in [false, true] {
            let (mut n, slot) = map_window(Mode::Map);
            n.page.map.frame_slot = Some(slot);
            let mut now = Instant::now();
            let mut gfx = mdshared_ui::gfx::Gfx::new();
            for attempt in 0..4 {
                let mut bmp = mdshared_text::Bitmap::new(VIEW.w as u32, VIEW.h as u32);
                let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
                let mut ops = Vec::new();
                n.page.map.layer_retry.consume_due(now);
                n.paint_map_surface(&mut p, &VIEW, Some((slot, true)), now, MapLayer::Ready(1), |op, m, _| match op {
                    SurfaceOp::Attach => { ops.push("attach"); attach_ok }
                    SurfaceOp::Place(_, ground) => {
                        assert_eq!(ground, [0, 0, 0]);
                        ops.push("place");
                        false
                    }
                    SurfaceOp::Hide => { ops.push("hide"); true }
                    SurfaceOp::Capture(_) => {
                        ops.push("capture");
                        let (w, h) = (slot.w.round() as u32, slot.h.round() as u32);
                        m.picture = Some((w, h, [17, 34, 51, 255].repeat((w * h) as usize)));
                        true
                    }
                });
                assert_eq!(n.page.map.show, Show::Picture);
                let i = ((slot.cy() as u32 * bmp.width + slot.cx() as u32) * 4) as usize;
                assert_eq!(&bmp.pixels[i..i + 4], &[17, 34, 51, 255]);
                let expected: &[&str] = if attempt == 3 { &["hide"] } else if attach_ok { &["attach", "place", "hide", "capture"] } else { &["attach", "hide", "capture"] };
                assert_eq!(ops, expected);
                now += Duration::from_secs(1);
            }
            assert!(n.page.map.layer_retry.deadline().is_none());
            n.page.map.rearm_retries();
            assert!(n.page.map.layer_retry.ready());
        }
    }

    #[test]
    fn menus_are_placed_before_the_blur_reaches_the_map() {
        let (mut n, slot) = map_window(Mode::Map);
        let y = slot.y - page::GLASS_REACH / 2.0;
        let items = n.page.table.column_menu("Reset columns", |choice| choice);
        n.page.col_menu = Some(mdshared_ui::menu::Menu::new(items, slot.x, y, false));
        assert!(menu_needs_picture(n.page.menu_bounds(), slot), "unknown placement uses picture mode");
        let mut bmp = mdshared_text::Bitmap::new(VIEW.w as u32, VIEW.h as u32);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        n.page.place_menus(&mut p, &VIEW);
        assert!(n.page.col_menu.as_ref().unwrap().rect().w > 0.0);
        let just_above = Rect::new(slot.x, slot.y - 16.0, 100.0, 10.0);
        assert!(menu_needs_picture(Some(just_above), slot));
        assert!(!menu_needs_picture(Some(Rect::new(slot.x, slot.y - 200.0, 100.0, 10.0)), slot));
    }

    #[test]
    fn device_size_rounds_each_edge_at_fractional_dpi() {
        let mut bmp = mdshared_text::Bitmap::new(1, 1);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let slot = Rect::new(21.0, 53.0, 101.0, 101.0);
        for (scale, size) in [(1.25, 127), (1.75, 177)] {
            let p = Painter::new(&mut bmp, &mut gfx, scale);
            assert_eq!(device_size(&p, slot), (size, size));
        }
    }

    #[test]
    fn history_worker_and_animator_advance_playback_without_input() {
        let (mut n, _) = map_window(Mode::Map);
        let base = crate::tests::history_fixture();
        let m = &mut n.page.map;
        m.history_source = crate::map::HistorySource::Fixture(Some(base.path().to_path_buf()));
        let (tx, rx) = std::sync::mpsc::channel();
        m.history_wake = Some(Arc::new(move || { let _ = tx.send(()); }));
        assert!(m.hist_toggle(false).is_none());
        m.hist_play();
        let mut host = Headless::new();
        for _ in 0..8 {
            host.now = Instant::now();
            let (_, due) = host.frame(&mut n);
            let m = &n.page.map;
            let history = m.hist.as_ref().unwrap();
            if !history.is_playing() {
                assert_eq!(history.position(), 1);
                for _ in 0..120 {
                    if host.frame(&mut n).1.is_none() { return; }
                    host.now += Duration::from_millis(16);
                }
                panic!("the host kept scheduling after playback ended");
            }
            match due {
                Some(at) if m.history_deadline == Some(at) => rx.recv_timeout(Duration::from_secs(2)).expect("snapshot worker must wake before the timeout"),
                Some(at) => std::thread::sleep(at.saturating_duration_since(Instant::now())),
                None => rx.recv_timeout(Duration::from_secs(2)).expect("snapshot worker must wake the loop"),
            }
        }
        panic!("playback remained on the snapshot");
    }

    #[test]
    fn a_settled_map_has_no_animator_deadline() {
        let (mut n, _) = map_window(Mode::Map);
        let mut host = Headless::new();
        assert_eq!(host.frame(&mut n).1, None);
        assert!(!host.busy);
    }

    #[test]
    fn a_resting_pointer_stops_scheduling_frames() {
        let (mut n, slot) = map_window(Mode::Map);
        let (x, y) = pointer_on_tile(&n, slot);
        n.page.map.scene.animate = true;
        event(&mut n, Event::PointerMove { x, y });
        let mut host = Headless::new();
        host.now += Duration::from_millis(16);
        for step in 0..240 {
            match host.frame(&mut n).1 {
                Some(at) => host.now = at,
                None => {
                    assert!(step > 0, "a fresh hover starts a spring");
                    assert!(n.page.map.tip.is_some());
                    return;
                }
            }
        }
        panic!("resting pointer kept the host awake");
    }

    #[test]
    fn rings_draws_its_last_sweep_frame_then_stops_scheduling() {
        let (mut n, _) = map_window(Mode::Map);
        n.page.map.scene.animate = true;
        n.page.map.set_view(Some(sprawl_map::views::Kind::Rings));
        let mut host = Headless::new();
        host.now = host.frame(&mut n).1.expect("the sweep schedules another frame");
        n.page.map.views.since = sprawl_map::views::time_now() - 0.8;
        assert_eq!(host.frame(&mut n).1, None);
        assert!(host.busy, "the completed sweep must still be drawn");
        assert_eq!(host.frame(&mut n).1, None);
        assert!(!host.busy);
    }

    #[test]
    fn lens_focus_is_cleared_when_the_node_numbers_change() {
        let (mut n, _) = map_window(Mode::Map);
        n.page.map.set_view(Some(sprawl_map::views::Kind::Lens));
        n.page.map.views.double(Some(2));
        n.page.filtered = Some(("*.txt".into(), Arc::new(tree_of(&[("other.txt", 0, 100, false)]))));
        n.page.tree_changed();
        assert_eq!(n.page.map.views.lens_focus, None);
    }

    #[test]
    fn a_drag_while_picks_are_unavailable_still_consumes_the_release() {
        let (mut n, slot) = map_window(Mode::Map);
        let (x, y) = pointer_on_tile(&n, slot);
        event(&mut n, Event::Press { x, y, button: Button::Left, clicks: 1 });
        n.page.map.presented = None;
        event(&mut n, Event::PointerMove { x: x + 24.0, y });
        event(&mut n, Event::PointerMove { x, y });
        n.page.map.presented = Some(slot);
        event(&mut n, Event::Release { x, y, button: Button::Left });
        assert_eq!(n.page.tab, FILES_TAB);
    }

    #[test]
    fn camera_motion_schedules_frames_until_it_settles() {
        let (mut n, slot) = map_window(Mode::Map);
        n.page.map.scene.animate = true;
        n.page.map.wheel_at(slot.w / 2.0, slot.h / 2.0, 120);
        let mut host = Headless::new();
        host.now += Duration::from_millis(16);
        for frame in 0..300 {
            let due = host.frame(&mut n).1;
            if !host.busy {
                assert!(frame > 0);
                assert_eq!(due, None);
                return;
            }
            host.now = due.expect("only the animator can schedule the next frame");
        }
        panic!("the camera did not settle");
    }

    // ---- the Advisor's report on the map: Risk and Owner colours ----------------------------

    /// A report of `map_window`'s tree (4 nodes: the root, a folder, one.bin in it, two.txt):
    /// one.bin is a finding, lit green, owned by app 0.
    fn advised(n: &Next) -> (Arc<sprawl_core::Tree>, sprawl_shell::advisor_report::Report) {
        use sprawl_advisor::{clean::Action, Risk};
        let tree = n.page.map.tree().cloned().unwrap();
        let mut r = crate::clean_flow::tests::report(vec![crate::clean_flow::tests::finding("cache", Risk::Green, Action::Clear { days: 0 })], vec![]);
        r.nodes = vec![Some(2)];
        r.lens = Arc::new(vec![0, 0, 1, 0]);
        r.owners = vec![None, None, Some(0), None];
        r.apps = vec!["Sample app".into()];
        (tree, r)
    }

    #[test]
    fn the_growth_colour_lights_what_grew_once_the_growth_arrives_and_not_before() {
        use sprawl_map::views::Paint;
        let (mut n, _) = map_window(Mode::Map);
        let (tree, mut r) = advised(&n);
        n.page.map.set_paint(Paint::Growth);
        n.page.map.set_advice(Some((&tree, &r)));
        assert!(n.page.map.paint_lens().is_none(), "no growth read yet: nothing is lit");
        // the growth arrives into the report on show: the inputs are made again
        r.growth = Some(sprawl_advisor::growth::Growth { grew: vec![sprawl_advisor::growth::Grower { node: 2, delta: 1 << 30, moved: 0, why: vec![] }], ..Default::default() });
        n.page.map.set_advice(Some((&tree, &r)));
        let lens = n.page.map.paint_lens().expect("Growth lights what grew");
        assert!(lens[2] >= 10 && lens[0] == 0);
        assert!(Arc::ptr_eq(&lens, &n.page.map.paint_lens().unwrap()), "the same lens each frame, or the map would redraw forever");
        n.page.map.set_paint(Paint::Risk);
        assert!(!Arc::ptr_eq(&n.page.map.paint_lens().unwrap(), &lens));
        n.page.map.live = Some(sprawl_map::tiles::LiveMap::default());
        n.page.map.set_paint(Paint::Growth);
        assert!(n.page.map.paint_lens().is_none(), "not over a scan's live picture");
    }

    #[test]
    fn the_risk_colour_lights_what_the_advisor_found_for_this_tree_only() {
        use sprawl_map::views::Paint;
        let (mut n, _) = map_window(Mode::Map);
        let (tree, r) = advised(&n);
        n.page.map.set_advice(Some((&tree, &r)));
        assert!(n.page.map.advice.is_some());
        assert!(n.page.map.paint_lens().is_none(), "the file types' colours light nothing");
        n.page.map.set_paint(Paint::Owner);
        assert!(n.page.map.paint_lens().is_none(), "nor does Owner on the treemap (1.0.16 colours it in the views only)");
        n.page.map.set_paint(Paint::Risk);
        let lens = n.page.map.paint_lens().expect("Risk lights what was found");
        assert!(Arc::ptr_eq(&lens, &r.lens));
        // a scan's live picture has node numbers of its own
        n.page.map.live = Some(sprawl_map::tiles::LiveMap::default());
        assert!(n.page.map.paint_lens().is_none());
        n.page.map.live = None;
        // nothing found: nothing is lit, and the treemap is not darkened
        let (_, mut none) = advised(&n);
        none.lens = Arc::new(vec![0; 4]);
        n.page.map.set_advice(Some((&tree, &none)));
        assert!(n.page.map.advice.is_some() && n.page.map.paint_lens().is_none());
        // a report of another tree (a filter's view, a newer scan) lights nothing
        n.page.map.set_advice(Some((&tree, &r)));
        let other = Arc::new(tree_of(&[("a", 0, 1, false), ("b", 0, 1, false), ("c", 0, 1, false)]));
        n.page.map.set_advice(Some((&other, &r)));
        assert!(n.page.map.advice.is_none() && n.page.map.paint_lens().is_none());
        n.page.map.set_advice(None);
        assert!(n.page.map.advice.is_none());
    }

    #[test]
    fn the_views_take_risk_owner_and_what_can_go_from_the_report() {
        use sprawl_map::views::{palette, Kind, Paint};
        let (mut n, slot) = map_window(Mode::Map);
        n.page.map.set_view(Some(Kind::Rings));
        let grey = [0.30, 0.33, 0.40];
        let frame = |n: &mut Next| {
            for _ in 0..2 {
                n.page.map.update_by(slot.w, slot.h, 0.05);
            }
        };
        // no report: Risk lights nothing (a file is grey), what can go is none
        n.page.map.set_paint(Paint::Risk);
        frame(&mut n);
        assert_eq!(n.page.map.views.cached(2), Some((grey, 0)));
        let (tree, r) = advised(&n);
        n.page.map.set_advice(Some((&tree, &r)));
        frame(&mut n);
        assert_eq!(n.page.map.views.cached(2).unwrap().0, sprawl_map::paint::lens_colour(1), "the finding is green");
        assert_eq!(n.page.map.views.cached(3).unwrap().0, grey, "a file the Advisor did not find is grey");
        // what can go: the finding's bytes, in it and in every folder above it
        let bytes = r.findings[0].bytes;
        assert_eq!([2, 1, 0].map(|k| n.page.map.views.cached(k).unwrap().1), [bytes; 3]);
        assert_eq!(n.page.map.views.cached(3).unwrap().1, 0);
        // Owner: one colour per app, a file of no app grey
        n.page.map.set_paint(Paint::Owner);
        frame(&mut n);
        assert_eq!(n.page.map.views.cached(2).unwrap().0, palette(3));
        assert_eq!(n.page.map.views.cached(3).unwrap().0, grey);
        // a newer report is taken in: the colours are worked out again
        let (_, mut newer) = advised(&n);
        newer.lens = Arc::new(vec![0, 0, 3, 0]);
        newer.owners = vec![None, None, Some(1), None];
        newer.apps.push("Another".into());
        n.page.map.set_advice(Some((&tree, &newer)));
        frame(&mut n);
        assert_eq!(n.page.map.views.cached(2).unwrap().0, palette(7 + 3));
        n.page.map.set_paint(Paint::Risk);
        frame(&mut n);
        assert_eq!(n.page.map.views.cached(2).unwrap().0, sprawl_map::paint::lens_colour(3));
        // the report goes: the colours go with it
        n.page.map.set_advice(None);
        frame(&mut n);
        assert_eq!(n.page.map.views.cached(2), Some((grey, 0)));
    }

    #[test]
    fn the_advisor_tabs_report_reaches_the_map_each_frame_and_only_for_the_tree_on_show() {
        use sprawl_map::views::Paint;
        struct Advice(Arc<sprawl_core::Tree>, sprawl_shell::advisor_report::Report);
        impl crate::tabs::Body for Advice {
            fn paint(&mut self, _: &mut Painter, _: Rect, _: &crate::tabs::Frame) {}
            fn map_advice(&self) -> Option<(&Arc<sprawl_core::Tree>, &sprawl_shell::advisor_report::Report)> {
                Some((&self.0, &self.1))
            }
        }
        let (mut n, _) = map_window(Mode::Map);
        let (tree, r) = advised(&n);
        let lens = r.lens.clone();
        n.page.slots[page::ADVISOR_TAB] = crate::tabs::Slot::built(Advice(tree, r));
        n.page.map.set_paint(Paint::Risk);
        let mut host = Headless::new();
        host.frame(&mut n);
        let (lit, _) = n.page.map.scene.lens.clone().expect("the treemap is lit by the report");
        assert!(Arc::ptr_eq(&lit, &lens));
        // Types again: the lens goes
        n.page.map.set_paint(Paint::Types);
        host.frame(&mut n);
        assert!(n.page.map.scene.lens.is_none());
        // the scan on show is replaced: the old report lights nothing of the new tree
        n.page.map.set_paint(Paint::Risk);
        let replaced = Arc::new(tree_of(&[("folder", 0, 0, true), ("one.bin", 1, 500, false), ("two.txt", 0, 100, false)]));
        n.page.tree = Some(replaced);
        n.page.tree_changed();
        host.frame(&mut n);
        assert!(n.page.map.advice.is_none() && n.page.map.scene.lens.is_none());
    }
}
