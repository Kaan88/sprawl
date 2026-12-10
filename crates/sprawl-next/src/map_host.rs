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

use crate::map::{BarItem, HistPart, MapCmd, MapHover, Show};
use crate::menus::Cmd;
use crate::page::{self, View};
use crate::rowmenu::{Surface, Target};
use crate::{Msg, Next};

impl Next {
    pub(crate) fn create_map_layer(&mut self, cx: &mut Cx<'_, Msg>) {
        match cx.create_layer() {
            Ok(layer) => {
                self.page.map.layer = Some(layer);
                cx.request_redraw_all();
            }
            Err(e) => {
                eprintln!("map layer: {e}");
                cx.timer_at("map-layer", cx.now() + Duration::from_secs(1));
            }
        }
    }

    /// The node the views have picked (the shown tab's primary row, else Tree View's), lit on
    /// the map.
    fn map_selected(&mut self) -> Option<usize> {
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
    pub(crate) fn map_frame(&mut self, cx: &mut Cx<'_, Msg>, p: &Painter, view: &View) -> Option<(Rect, bool)> {
        let started = Instant::now();
        let slot = self.page.map_slot(view);
        let selected = self.map_selected();
        let free = self.map_free();
        let tree = self.page.shown_tree().cloned();
        let m = &mut self.page.map;
        m.sync(tree.as_ref(), self.page.header.job.as_ref(), selected, free);
        let dt = self.map_dt.elapsed().as_secs_f32().min(0.05);
        self.map_dt = Instant::now();
        let hud = m.hud_step(self.page.header.job.as_ref(), dt);
        if let Some(said) = m.hist_tick() {
            self.page.said = Some(said);
        }
        let Some(slot) = slot else {
            m.presented = None;
            return None;
        };
        let m = &mut self.page.map;
        let busy = m.update(slot.w, slot.h);
        let updated = started.elapsed();
        let covered = menu_needs_picture(self.page.menu_bounds(), slot);
        let m = &mut self.page.map;
        let now = cx.now();
        let mut layer = !covered && !cx.frosted() && m.layer.is_some()
            && m.layer_retry.is_none_or(|at| at <= now);
        if layer && m.layer_retry.take().is_some() && m.layer.is_some_and(|id| cx.layer_target(id).is_err()) {
            let _ = cx.rebuild_layers();
            layer = false;
            m.layer_retry = Some(now + Duration::from_millis(500));
        }
        let px = device_size(p, slot);
        let read_back = !layer && (busy || m.show == Show::Layer || m.picture.is_none() || !m.drawn_once
            || m.gpu_size != Some((px, cx.scale())) || m.presented != Some(slot));
        m.draw_frame(slot, px, cx.scale(), busy, read_back);
        if let Some(times) = &mut m.times {
            times.push((updated.as_secs_f64() * 1000.0, (started.elapsed() - updated).as_secs_f64() * 1000.0));
        }
        let active = busy || hud || self.page.header.job.is_some() || (!m.drawn_once && !m.waiting() && m.gpu_retry.is_none());
        if wake_map(cx.anim(), now, active, m.hist.as_ref().and_then(|h| h.playback_deadline()), m.gpu_retry) {
            cx.animating(map_room(&self.page.lay(view.w, view.h)));
        }
        Some((slot, layer))
    }

    /// Draws the frame: the page under the map, the map's 3D frame (the layer placed in the
    /// slot over the map's ground, or the read-back picture), then everything over it.
    pub(crate) fn map_paint(&mut self, cx: &mut Cx<'_, Msg>, p: &mut Painter, view: &View, map: Option<(Rect, bool)>) {
        self.page.paint_base(p, view, Some(cx.anim()));
        let m = &mut self.page.map;
        m.show = Show::Picture;
        if let Some((slot, try_layer)) = map {
            if let Some(layer) = m.layer.filter(|_| try_layer && m.frame_slot == Some(slot)) {
                let ground = crate::map_draw::ground(&self.page.pal);
                m.show = layer_show(m.attach(cx), || cx.place_layer(p, layer, slot, ground).is_ok());
                if m.show == Show::Picture {
                    m.layers_rebuilt();
                    m.layer_retry = Some(cx.now() + Duration::from_millis(500));
                    m.draw_frame(slot, device_size(p, slot), cx.scale(), true, true);
                }
            }
            if let Some(at) = m.layer_retry.filter(|at| *at > cx.now()) {
                cx.animating(map_room(&self.page.lay(view.w, view.h)));
                cx.anim().wake_at(at);
            }
        }
        if self.page.map.show == Show::Picture {
            if let Some(layer) = self.page.map.layer {
                let _ = cx.hide_layer(layer);
            }
            self.page.paint_map_picture(p, view);
        }
        self.page.paint_over(p, view);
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
            MapHover::Bar(BarItem::Tweaks) => {
                self.page.said = Some("Tweaks (the treemap's settings) is not available here yet.".into());
                return;
            }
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
                // the Advisor's Growth: its tab (the Advisor's page comes with the port's Part 4)
                self.show_tab_at(now, 2);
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
        let span = Rect::new(track.x, track.y, track.w, 22.0);
        let slider = mdshared_ui::slider::Slider::new(0.0, n as f32, 0.0).step(1.0);
        let v = slider.value_at(span, x, span.cy()).round().clamp(0.0, n as f32) as usize;
        if Some(v) != m.hist.as_ref().map(|h| h.position()) {
            m.hist_seek(v);
        }
    }

    pub(crate) fn map_event_to_host(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        let (taken, redraw) = self.map_event(&crate::view_of(cx), cx.now(), event);
        match redraw {
            Redraw::All => cx.request_redraw_all(),
            Redraw::Room(r) => cx.request_redraw(r),
            Redraw::Nothing => {}
        }
        if taken && matches!(event, Event::PointerMove { .. }) {
            cx.set_cursor(Cursor::Default);
        }
        taken
    }

    /// The pointer over the map's room (the bar, the map, the History panel): true when the
    /// event was the map's.
    pub(crate) fn map_event(&mut self, view: &View, now: Instant, event: &Event) -> (bool, Redraw) {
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
                } else if before == Some(MapHover::Map) {
                    m.leave();
                    changed = true;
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
                            m.zoom_at(x - slot.x, y - slot.y);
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
                                self.map_reveal(view, now, n);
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

    /// A click on node `n` of the map: the node becomes Tree View's row, its folders opened, and
    /// Tree View is shown (1.0.16's `reveal`).
    fn map_reveal(&mut self, view: &View, now: Instant, n: usize) {
        let done = self.carry_row(view, n);
        if done.preparing {
            self.page.said = Some(format!("{} is still preparing its list: try again once it is shown.", page::TABS[page::TREE_TAB]));
        }
        if self.page.tab != page::TREE_TAB {
            self.show_tab_at(now, page::TREE_TAB);
        }
        self.page.focus = crate::page::Focus::Rows;
    }

    /// The views' row menu for node `n`, at `(x, y)`: the tile's menu acts on the tile alone.
    fn map_row_menu(&mut self, n: usize, x: f32, y: f32) {
        let Some(t) = self.page.map.tree() else { return };
        let path = t.path_of(n);
        let target = Target { surface: Surface::Tree, paths: vec![path], picked: 1, on_scan: true };
        self.open_row_menu(target, x, y, false);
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
        m.draw_frame(slot, px, scale, true, true);
        let msg = match m.picture.clone() {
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

fn wake_map(anim: &mut mdshared_ui::anim::Animator, now: Instant, active: bool, history: Option<Instant>, gpu_retry: Option<Instant>) -> bool {
    let at = active.then(|| now + Duration::from_millis(16)).into_iter().chain(history).chain(gpu_retry).min();
    if let Some(at) = at {
        anim.wake_at(at);
    }
    at.is_some()
}

fn layer_show(attached: bool, place: impl FnOnce() -> bool) -> Show {
    if attached && place() { Show::Layer } else { Show::Picture }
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

    #[test]
    fn hovering_the_map_draws_its_room_again_not_the_window() {
        let room = Rect::new(20.0, 540.0, 1320.0, 290.0);
        assert_eq!(hover_redraw(true, false, room), Redraw::Room(room));
        assert_eq!(hover_redraw(false, false, room), Redraw::Nothing);
        // a row or a button hovered before the pointer came onto the map is drawn plain again
        assert_eq!(hover_redraw(false, true, room), Redraw::All);
        assert_eq!(hover_redraw(true, true, room), Redraw::All);
    }
}
