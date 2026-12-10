//! The window's side of the map (`map.rs`): each frame it keeps the map in step with the page
//! and draws its 3D frame, then places the composition layer or the read-back picture between
//! the page's two halves; it routes the pointer over the map's room and the bar's menus, and
//! runs the menu bar's map commands. A click on the map picks the node in Tree View (1.0.16's
//! `reveal`), a double-click or the wheel goes into a folder, a right-click opens the views' row
//! menu for the tile.

use std::time::Instant;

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
    pub(crate) fn map_frame(&mut self, cx: &mut Cx<'_, Msg>, view: &View) -> Option<(Rect, Show)> {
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
            if let Some(layer) = self.page.map.layer {
                let _ = cx.hide_layer(layer);
            }
            return None;
        };
        let m = &mut self.page.map;
        let busy = m.update(slot.w, slot.h);
        let updated = started.elapsed();
        // a frosted menu over the map needs the map's pixels for its blurred copy: the frame is
        // read back while one lies over it (and when there is no layer at all)
        let covered = self.page.menu_bounds().is_some_and(|b| b.x < slot.right() && slot.x < b.right() && b.y < slot.bottom() && slot.y < b.bottom());
        let m = &mut self.page.map;
        let show = if covered || m.layer.is_none() { Show::Picture } else { Show::Layer };
        let switched = show != m.show;
        m.show = show;
        let read_back = show == Show::Picture && (busy || switched || m.picture.is_none() || !m.drawn_once);
        m.draw_frame(slot.w, slot.h, cx.scale(), busy, read_back);
        if show == Show::Layer {
            m.attach(cx);
        }
        if let Some(times) = &mut m.times {
            times.push((updated.as_secs_f64() * 1000.0, (started.elapsed() - updated).as_secs_f64() * 1000.0));
        }
        let playing = m.hist.as_ref().is_some_and(|h| h.is_playing()) || m.hist.is_some() && m.hist_text.info.starts_with("Reading");
        if busy || hud || playing || self.page.header.job.is_some() || !m.drawn_once {
            let l = self.page.lay(view.w, view.h);
            cx.animating(Rect::new(l.map_bar.x, l.map_bar.y, l.map_bar.w, l.map_bar.h + l.map.h));
        }
        Some((slot, show))
    }

    /// Draws the frame: the page under the map, the map's 3D frame (the layer placed in the
    /// slot over the map's ground, or the read-back picture), then everything over it.
    pub(crate) fn map_paint(&mut self, cx: &mut Cx<'_, Msg>, p: &mut Painter, view: &View, map: Option<(Rect, Show)>) {
        self.page.paint_base(p, view, Some(cx.anim()));
        let layer = self.page.map.layer;
        match map {
            Some((slot, Show::Layer)) if !self.page.map.waiting() && self.page.map.gpu_error.is_none() => {
                let ground = crate::map_draw::ground(&self.page.pal);
                if let Some(layer) = layer {
                    if let Err(e) = cx.place_layer(p, layer, slot, ground) {
                        eprintln!("map layer: {e}");
                    }
                }
            }
            Some((_, Show::Picture)) => {
                if let Some(layer) = layer {
                    let _ = cx.hide_layer(layer);
                }
                self.page.paint_map_picture(p, view);
            }
            _ => {
                if let Some(layer) = layer {
                    let _ = cx.hide_layer(layer);
                }
            }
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
    fn map_fire(&mut self, cx: &mut Cx<'_, Msg>, hit: MapHover) {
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
                self.show_tab(cx, 2);
                return;
            }
            MapHover::Hist(HistPart::Slider) | MapHover::Map => return,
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

    /// The pointer over the map's room (the bar, the map, the History panel): true when the
    /// event was the map's.
    pub(crate) fn map_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        let (w, h) = cx.size();
        let l = self.page.lay(w, h);
        if l.map_bar.h <= 0.0 {
            return false;
        }
        let slot = l.map.inset(1.0);
        let m = &mut self.page.map;
        match *event {
            Event::PointerMove { x, y } => {
                if m.sliding {
                    self.map_slide(x);
                    cx.request_redraw_all();
                    return true;
                }
                let hit = m.hit(x, y, slot);
                let held = m.held;
                if hit.is_none() && held.is_none() {
                    if m.hover.take().is_some() || m.tip.take().is_some() {
                        m.leave();
                        cx.request_redraw_all();
                    }
                    return false;
                }
                let before = m.hover;
                m.hover = if held.is_some() { Some(MapHover::Map) } else { hit };
                let mut changed = before != m.hover;
                if m.hover == Some(MapHover::Map) {
                    let rotate = held == Some(Button::Left);
                    let pan = matches!(held, Some(Button::Right | Button::Middle));
                    changed |= m.hover_at(x - slot.x, y - slot.y, rotate, pan);
                } else if before == Some(MapHover::Map) {
                    m.leave();
                    changed = true;
                }
                cx.set_cursor(Cursor::Default);
                let page_hover = self.page.hover.take().is_some();
                let room = Rect::new(l.map_bar.x, l.map_bar.y, l.map_bar.w, l.map_bar.h + l.map.h);
                match hover_redraw(changed, page_hover, room) {
                    Redraw::All => cx.request_redraw_all(),
                    Redraw::Room(r) => cx.request_redraw(r),
                    Redraw::Nothing => {}
                }
                true
            }
            Event::PointerLeave => {
                if m.hover.take().is_some() {
                    m.leave();
                    cx.request_redraw_all();
                }
                false
            }
            Event::Press { x, y, button, clicks } => {
                let Some(hit) = m.hit(x, y, slot) else { return false };
                match hit {
                    MapHover::Map => {
                        m.press_at(x - slot.x, y - slot.y);
                        m.held = Some(button);
                        if button == Button::Left && clicks == 2 {
                            m.zoom_at(x - slot.x, y - slot.y);
                            let (key, v) = m.view_setting();
                            let _ = (key, v);
                        }
                        m.tip = None;
                    }
                    MapHover::Hist(HistPart::Slider) if button == Button::Left => {
                        m.sliding = true;
                        self.map_slide(x);
                    }
                    other if button == Button::Left => {
                        m.armed.press(other);
                    }
                    _ => {}
                }
                cx.request_redraw_all();
                true
            }
            Event::Release { x, y, .. } => {
                if m.sliding {
                    m.sliding = false;
                    cx.request_redraw_all();
                    return true;
                }
                if let Some(held) = m.held.take() {
                    let over = m.node_at(x - slot.x, y - slot.y);
                    let still = m.drag_dist <= 6.0;
                    match held {
                        // a click (not a drag) picks the node in Tree View
                        Button::Left if still && slot.contains(x, y) => {
                            if let Some(n) = over {
                                self.map_reveal(cx, n);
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
                    cx.request_redraw_all();
                    return true;
                }
                let over = m.hit(x, y, slot);
                if let Some(fired) = m.armed.release(over.as_ref()) {
                    self.map_fire(cx, fired);
                    cx.request_redraw_all();
                    return true;
                }
                false
            }
            Event::Wheel { dy, .. } => {
                let (px, py) = self.pointer;
                if !slot.contains(px, py) {
                    return false;
                }
                let delta = (dy * 120.0 / 40.0).round() as i32;
                if delta != 0 && m.wheel_at(px - slot.x, py - slot.y, delta) {
                    cx.request_redraw_all();
                }
                true
            }
            Event::LayersRebuilt => {
                m.layers_rebuilt();
                cx.request_redraw_all();
                false
            }
            _ => false,
        }
    }

    /// A click on node `n` of the map: the node becomes Tree View's row, its folders opened, and
    /// Tree View is shown (1.0.16's `reveal`).
    fn map_reveal(&mut self, cx: &mut Cx<'_, Msg>, n: usize) {
        let view = crate::view_of(cx);
        let done = self.carry_row(&view, n);
        if done.preparing {
            self.page.said = Some(format!("{} is still preparing its list: try again once it is shown.", page::TABS[page::TREE_TAB]));
        }
        if self.page.tab != page::TREE_TAB {
            self.show_tab_at(cx.now(), page::TREE_TAB);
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
        let (w, h, scale) = m.dims;
        if m.tree().is_none() || w < 8.0 {
            return;
        }
        let path = sprawl_shell::format::user_dir("Pictures").join(format!("Sprawl treemap {}.png", sprawl_shell::format::stamp()));
        m.draw_frame(w, h, scale, true, true);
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
