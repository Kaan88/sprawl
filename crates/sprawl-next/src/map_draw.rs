//! The map's drawing: the bar, the map's frame and ground, and what lies over the 3D frame
//! (the names, the view's caption, the key, the scan panel, the History panel, the tooltip),
//! as 1.0.16 draws them (`crates/sprawl/src/ui.rs`, `hud.rs`, `history.rs`, `views/mod.rs`'s
//! key). Everything over the frame is drawn with the painter the map's slot was placed with,
//! so over the composition layer it shows with its true alpha.

use crate::theme_style::DrawTheme;
use mdshared_ui::gfx::{mix, rgb, Face, Painter, Path, Rect, Rgb, Shade};
use mdshared_ui::glyph;
use mdshared_ui::theme::Palette;
use sprawl_core::ROOT;
use sprawl_map::views::Paint;

use crate::look::Ink;
use crate::map::{BarItem, HistPart, MapHover, MapView, CORNER, HIST_W, HUD_W, ITEM_H};

/// The icons of the bar and the panels (Segoe Fluent Icons, 1.0.16's).
mod icon {
    pub const TREEMAP: char = '\u{F0E2}';
    pub const CITY: char = '\u{E80F}';
    pub const GALAXY: char = '\u{E7FC}';
    pub const MORE: char = '\u{E8A9}';
    pub const TWEAKS: char = '\u{E790}';
    pub const HISTORY: char = '\u{E81C}';
    pub const CHEVRON: char = '\u{E70D}';
    pub const CLOSE: char = '\u{E711}';
    pub const PLAY: char = '\u{E768}';
    pub const PAUSE: char = '\u{E769}';
}

/// What the map is drawn with.
pub struct Skin<'a> {
    pub pal: &'a Palette,
    pub ink: &'a Ink,
    pub high_contrast: bool,
    /// Windows' icon font is there (else the toolkit's drawn glyphs).
    pub icon_face: bool,
}

impl Skin<'_> {
    fn icon(&self, p: &mut Painter, code: char, stock: &str, size: f32, r: Rect, c: Rgb) {
        if self.icon_face {
            p.system_icon(code, size, r, c);
        } else {
            p.icon(stock, size, r.cx(), r.cy(), c);
        }
    }

    /// The map bar's group (1.0.16's `{$hover}` behind the modes).
    fn group(&self) -> Rgb {
        mix(self.ink.card, self.pal.text, if self.pal.dark { 0.10 } else { 0.08 })
    }

    /// An item at rest (1.0.16's `{$panel}`).
    fn item(&self) -> Rgb {
        if self.pal.dark {
            mix(self.ink.ground, self.ink.card, 1.6)
        } else {
            self.ink.row
        }
    }

    /// The firmer edge (`{$line2}`).
    fn line2(&self) -> Rgb {
        self.ink.edge
    }
}

/// v1.0.16 clears its premultiplied swap chain to transparent black. WinUI 3 supplies
/// a black or white backing for the panel, ahead of the MapBorder's themed XAML wash.
pub fn ground(dark: bool) -> Rgb {
    if dark { rgb(0x000000) } else { rgb(0xFFFFFF) }
}

/// The map key's box, at 0xB3 of opaque: 1.0.16's `#B314161E`, which its light theme turns
/// around (`theme::flip`) to a light grey, so the key's dark text reads on the light page.
fn key_ground(dark: bool) -> Rgb {
    if dark { rgb(0x14161E) } else { rgb(0xE1E3EB) }
}

/// The History key's "unchanged" swatch: 1.0.16's `#3A3F4C`, a muted grey its light theme turns
/// around (`theme::flip`, the lightness inverted) to `#B3B8C5`.
fn unchanged_swatch(dark: bool) -> Rgb {
    if dark { rgb(0x3A3F4C) } else { rgb(0xB3B8C5) }
}

/// The bar's items in order, and what each says.
fn bar_items(m: &MapView) -> Vec<(BarItem, char, &'static str, String, bool)> {
    let mut v = vec![
        (BarItem::Treemap, icon::TREEMAP, glyph::TREEMAP, "Treemap".to_string(), false),
        (BarItem::City, icon::CITY, glyph::FOLDER, "City".to_string(), false),
        (BarItem::Galaxy, icon::GALAXY, glyph::SPARK, "Galaxy".to_string(), false),
        (BarItem::More, icon::MORE, glyph::TREEMAP, m.more_label().to_string(), true),
    ];
    if m.views.kind == Some(sprawl_map::views::Kind::Waffle) {
        v.push((BarItem::Only, '\0', "", if m.views.waffle_only { "Showing: what can go" } else { "Showing: everything" }.to_string(), false));
    }
    v.push((BarItem::Paint, '\0', "", m.paint_label(), true));
    if m.tweaks_apply() {
        v.push((BarItem::Tweaks, icon::TWEAKS, glyph::SLIDERS, "Tweaks".to_string(), false));
    }
    v
}

impl MapView {
    /// Whether a bar item is lit (the mode or view on, History open).
    fn lit(&self, item: BarItem) -> bool {
        let none = self.views.kind.is_none();
        match item {
            BarItem::Treemap => none && self.scene.mode == sprawl_map::scene::Mode::Map,
            BarItem::City => none && self.scene.mode == sprawl_map::scene::Mode::City,
            BarItem::Galaxy => none && self.scene.mode == sprawl_map::scene::Mode::Galaxy,
            BarItem::More => !none,
            BarItem::History => self.hist.is_some(),
            _ => false,
        }
    }

    /// Draws the map bar in `r` (its 6 px margins included). `path` shows the line in the
    /// middle (Options > Show > Map on).
    pub fn paint_bar(&mut self, p: &mut Painter, s: &Skin, r: Rect, path: bool) {
        let pal = s.pal;
        let row = Rect::new(r.x + 1.0, r.y + 6.0, r.w - 2.0, ITEM_H);
        let items = bar_items(self);
        // each item's width: its padding, icon, words and chevron
        let widths: Vec<f32> = items
            .iter()
            .map(|(_, code, _, label, drop)| {
                let text = p.theme_measure(Face::Ui, 12.0, label);
                let icon = if *code != '\0' { 12.0 + 6.0 } else { 0.0 };
                if *drop {
                    10.0 + icon + text + 8.0 + 12.0 + 4.0
                } else {
                    9.0 + icon + text + 9.0
                }
            })
            .collect();
        let total: f32 = widths.iter().sum::<f32>() + 4.0 * (widths.len() as f32 - 1.0) + 4.0;
        let group = Rect::new(row.x, row.y, total, ITEM_H);
        p.rbox(group, 7.0, s.group());
        self.bar_rects.clear();
        let mut x = group.x + 2.0;
        for ((item, code, stock, label, drop), w) in items.into_iter().zip(widths) {
            let b = Rect::new(x, group.y + 2.0, w, ITEM_H - 4.0);
            self.paint_item(p, s, b, item, code, stock, &label, drop);
            self.bar_rects.push((item, b));
            x += w + 4.0;
        }
        // History at the right
        let hw = 9.0 + 12.0 + 6.0 + p.theme_measure(Face::Ui, 12.0, "History") + 9.0;
        let hb = Rect::new(row.right() - hw, row.y + 2.0, hw, ITEM_H - 4.0);
        self.paint_item(p, s, hb, BarItem::History, icon::HISTORY, glyph::CLOCK, "History", false);
        self.bar_rects.push((BarItem::History, hb));
        if path {
            // the path, in the middle of the room between the group and History
            let room = Rect::new(group.right() + 12.0, row.y, (hb.x - 12.0 - group.right() - 12.0).max(0.0), ITEM_H);
            let w = p.theme_measure(Face::Ui, 12.0, &self.path_line).min(room.w);
            p.theme_text(Face::Ui, 12.0, room.x + (room.w - w) / 2.0, room.cy(), &self.path_line, pal.muted, room.w);
        }
    }

    #[allow(clippy::too_many_arguments)] // one bar item: its place, its icon, its words, whether it drops
    fn paint_item(&self, p: &mut Painter, s: &Skin, b: Rect, item: BarItem, code: char, stock: &str, label: &str, drop: bool) {
        let pal = s.pal;
        let lit = self.lit(item);
        let hovered = self.hover == Some(MapHover::Bar(item));
        let pressed = self.armed.shows_pressed(&MapHover::Bar(item), self.hover.as_ref());
        let style = crate::theme_style::Style::current();
        let id = mdshared_ui::anim::Id::new(("Map toolbar", item));
        let _area = crate::theme_style::motion_area(b.inset(-8.0), id);
        let selected = style.amount(id.with("selected"), lit);
        let (fill, pose) = if s.high_contrast {
            let fill = if lit { pal.accent } else if pressed { pal.press } else if hovered { pal.hover } else { s.item() };
            (fill, Default::default())
        } else {
            (mix(s.item(), pal.accent, selected), style.pose(id, hovered, pressed, false).unwrap_or_default())
        };
        let rest = b;
        let b = mdshared_ui::controls::surface::Surface {
            radius: style.control_radius(4.0), fill: Some(fill), edge: s.high_contrast.then_some(pal.line), ..Default::default()
        }.draw(p, pal, b, pose);
        crate::theme_style::button_face(p, id, rest, b);
        let on_accent = if s.high_contrast { lit } else {
            mdshared_ui::cover::contrast(fill, pal.on_accent) > mdshared_ui::cover::contrast(fill, pal.text)
        };
        let ink = if on_accent {
            pal.on_accent
        } else {
            pal.text
        };
        let scale = pose.scale();
        let mut x = b.x + if drop { 10.0 * scale } else { 9.0 * scale };
        if code != '\0' {
            s.icon(p, code, stock, 12.0 * scale, Rect::new(x, b.y, 12.0 * scale, b.h), ink);
            x += 18.0 * scale;
        }
        let tw = p.theme_measure(Face::Ui, 12.0 * scale, label);
        p.theme_text(Face::Ui, 12.0 * scale, x, b.cy(), label, ink, tw + 1.0);
        if drop {
            s.icon(p, icon::CHEVRON, glyph::DOWN, 8.0 * scale, Rect::new(b.right() - 16.0 * scale, b.y, 12.0 * scale, b.h), ink);
        }
    }

    /// The map's line and ground under the frame: everything drawn before the slot is placed.
    /// `r` is the map's box, its line included.
    pub fn paint_under(&self, p: &mut Painter, s: &Skin, r: Rect) {
        p.rbox(r, CORNER, s.pal.line);
        p.rbox(r.inset(1.0), CORNER - 1.0, ground(s.pal.dark));
    }

    /// Over the placed slot: the rounded corners and the line again (the slot is square; the
    /// content is cut to it), so the frame shows inside 1.0.16's rounded box.
    pub fn paint_corners(&self, p: &mut Painter, s: &Skin, r: Rect, page: Rgb) {
        let rad = CORNER;
        // each corner: the square less the quarter disc, in the page's colour
        let k = 0.552_284_8 * rad;
        let corners = [
            (r.x, r.y, 1.0, 1.0),
            (r.right(), r.y, -1.0, 1.0),
            (r.x, r.bottom(), 1.0, -1.0),
            (r.right(), r.bottom(), -1.0, -1.0),
        ];
        for (cx, cy, sx, sy) in corners {
            let path = Path::new()
                .move_to(cx, cy)
                .line_to(cx + sx * rad, cy)
                .curve_to((cx + sx * (rad - k), cy), (cx, cy + sy * (rad - k)), cx, cy + sy * rad)
                .close();
            p.fill_path(&path, page, 1.0);
        }
        p.outline(r, rad, s.pal.line);
    }

    /// Everything over the frame inside the slot `slot` (window px): the names, the caption,
    /// the key, the scan panel, the History panel and the tooltip.
    pub fn paint_over(&mut self, p: &mut Painter, s: &Skin, slot: Rect) {
        let old = p.clip(slot);
        self.paint_labels(p, slot);
        if let Some(k) = self.views.kind.filter(|_| self.views_on()) {
            // the view's hint as a caption on the map, where it is looked at
            p.paragraph(Face::Ui, 12.0, slot.x + 14.0, slot.y + 10.0, (slot.w - 28.0).min(720.0), k.hint(), s.pal.text);
        }
        self.paint_key(p, s, slot);
        self.paint_hud(p, s, slot);
        self.paint_hist(p, s, slot);
        self.paint_tip(p, s, slot);
        if let Some(why) = self.gpu_error.as_ref().filter(|_| self.picture.is_none()) {
            let line = format!("The map renderer is unavailable: {why}");
            let box_ = Rect::new(slot.x + 12.0, slot.cy() - 13.0, slot.w - 24.0, 26.0);
            p.rbox(box_, 5.0, s.pal.popup);
            p.theme_text(Face::Ui, 13.0, box_.x + 8.0, box_.cy(), &line, s.pal.text, box_.w - 16.0);
        }
        p.restore(old);
    }

    /// The folder and file names, as 1.0.16's renderer drew them: a shadow at 60 % black one
    /// pixel down and right, then the name, the folders' semibold at 94 % white and the files'
    /// at 78 % of a pale blue, cut at their width.
    fn paint_labels(&self, p: &mut Painter, slot: Rect) {
        for l in &self.labels {
            let (face, size, colour, alpha) = if l.strong { (Face::Semibold, 11.5, rgb(0xFFFFFF), 0.94) } else { (Face::Ui, 10.5, rgb(0xDBE3F2), 0.78) };
            let x = slot.x + l.x;
            let y = slot.y + l.y;
            let cy = y + size * 0.67;
            for (dx, c, a) in [(1.0, rgb(0x000000), 0.6), (0.0, colour, alpha)] {
                let cut = Rect::new(x + dx, y + dx, l.max_w, 20.0);
                let old = p.clip(cut);
                let under = p.snapshot(cut);
                p.theme_text(face, size, x + dx, cy + dx, &l.text, c, f32::INFINITY);
                p.fade(&under, a);
                p.restore(old);
            }
        }
    }

    /// The key in the map's corner: what the colours mean now, or why there is nothing to show
    /// (1.0.16's `update_map_key`).
    fn paint_key(&self, p: &mut Painter, s: &Skin, slot: Rect) {
        let grey = [0.30, 0.33, 0.40];
        let to_rgb = |c: [f32; 3]| [(c[0].clamp(0.0, 1.0) * 255.0) as u8, (c[1].clamp(0.0, 1.0) * 255.0) as u8, (c[2].clamp(0.0, 1.0) * 255.0) as u8];
        enum Part {
            Swatch(Rgb, String),
            Note(String),
        }
        let mut parts = Vec::new();
        match self.views.paint {
            Paint::Types => {
                if let Some(scan) = &self.scan {
                    let mut top: Vec<_> = scan.exts.iter().collect();
                    top.sort_by_key(|e| std::cmp::Reverse(e.size));
                    for e in top.iter().take(6) {
                        let c = scan.colours.get(&e.ext).map(|&k| sprawl_map::views::palette(k)).unwrap_or(grey);
                        parts.push(Part::Swatch(to_rgb(c), if e.ext.is_empty() { "(none)".to_string() } else { format!(".{}", e.ext) }));
                    }
                }
            }
            Paint::Risk if self.advice.is_none() => parts.push(Part::Note("Risk needs the Advisor's check: open the Advisor tab.".into())),
            Paint::Risk if self.advice.as_ref().is_some_and(|a| a.lens.is_none()) => parts.push(Part::Note("Risk: nothing here can be cleaned, so nothing is lit.".into())),
            Paint::Risk => {
                for (code, label) in [(1u8, "Safe to delete"), (2, "Takes time to get back"), (3, "Your own files")] {
                    parts.push(Part::Swatch(to_rgb(sprawl_map::paint::lens_colour(code)), label.into()));
                }
                parts.push(Part::Swatch(to_rgb(grey), "Nothing found".into()));
            }
            Paint::Owner if !self.views_on() => parts.push(Part::Note("Owner colours show only in the More views (Rings, Suds and others).".into())),
            Paint::Owner if self.advice.is_none() => parts.push(Part::Note("Owner needs the Advisor's check: open the Advisor tab.".into())),
            Paint::Owner => {
                parts.push(Part::Note("One colour per app".into()));
                parts.push(Part::Swatch(to_rgb(grey), "No known owner".into()));
            }
            Paint::Growth if self.advice.as_ref().is_some_and(|a| !a.inputs.growth.is_empty()) => parts.push(Part::Note("Lit: what grew since the scan before".into())),
            Paint::Growth if self.advice.as_ref().is_some_and(|a| a.inputs.growth.is_empty()) => parts.push(Part::Note("Growth: nothing grew since the scan before.".into())),
            Paint::Growth => parts.push(Part::Note("Growth needs an earlier scan of this folder, a day or more ago. History plays what there is.".into())),
        }
        if parts.is_empty() || self.live.is_some() {
            return;
        }
        let mut w = 20.0;
        for (i, part) in parts.iter().enumerate() {
            w += if i > 0 { 12.0 } else { 0.0 };
            w += match part {
                Part::Swatch(_, t) => 10.0 + 5.0 + p.theme_measure(Face::Ui, 12.0, t),
                Part::Note(t) => p.theme_measure(Face::Ui, 12.0, t),
            };
        }
        let h = 26.0;
        let r = Rect::new(slot.x + 12.0, slot.bottom() - 12.0 - h, w.min(slot.w - 24.0), h);
        let (background, alpha, note) = if s.high_contrast {
            (s.pal.page, 1.0, s.pal.text)
        } else {
            (key_ground(s.pal.dark), 0xB3 as f32 / 255.0, s.pal.muted)
        };
        p.rbox_a(r, 6.0, background, alpha);
        let mut x = r.x + 10.0;
        // 1.0.16's {$text1} and {$text2}, which the palette's text and muted are in both themes
        for part in parts {
            match part {
                Part::Swatch(c, t) => {
                    p.rbox(Rect::new(x, r.cy() - 5.0, 10.0, 10.0), 2.0, c);
                    x += 15.0;
                    x += p.theme_text(Face::Ui, 12.0, x, r.cy(), &t, s.pal.text, r.right() - 10.0 - x) + 12.0;
                }
                Part::Note(t) => {
                    x += p.theme_text(Face::Ui, 12.0, x, r.cy(), &t, note, r.right() - 10.0 - x) + 12.0;
                }
            }
        }
    }

    /// The scan panel at the top right while a scan runs, fading in and out (1.0.16's Hud).
    fn paint_hud(&self, p: &mut Painter, s: &Skin, slot: Rect) {
        let o = self.hud_opacity;
        let Some(shown) = self.hud_shown.as_ref().filter(|_| o > 0.0) else { return };
        let pal = s.pal;
        let h = 12.0 + 16.0 + 8.0 + 76.0 + 8.0 + 2.0 * 39.0 + 6.0 + 8.0 + 134.0 + 12.0;
        let r = Rect::new(slot.right() - 14.0 - HUD_W, slot.y + 14.0, HUD_W, h);
        let under = p.snapshot(r.inset(-24.0));
        p.soft_shadow(r, 10.0, &Shade::POPUP, 1.0);
        p.theme_frame(r, 10.0, pal.popup, s.line2());
        let x = r.x + 14.0;
        let w = r.w - 28.0;
        let mut y = r.y + 12.0;
        // READING · FILE TABLE, and the percentage
        p.theme_text(Face::Semibold, 12.0, x, y + 8.0, &spaced(&shown.method), pal.faint, w - 60.0);
        p.theme_text_right(Face::Semibold, 12.0, x + w, y + 8.0, &shown.pct, pal.accent);
        y += 16.0 + 8.0;
        // the block map and the sparkline, stretched to the panel's width
        if let Some(px) = &self.hud_pic {
            let rgba = straight_rgba(px);
            p.image(&rgba, sprawl_map::hud::BMP_W as u32, sprawl_map::hud::BMP_H as u32, Rect::new(x, y, w, 76.0), 0.0, 1.0);
        }
        y += 76.0 + 8.0;
        let col = (w - 14.0) / 2.0;
        for (i, (label, value)) in [("Files", &shown.files), ("Folders", &shown.folders), ("Data found", &shown.bytes), ("Items / s", &shown.rate)].into_iter().enumerate() {
            let cx = x + (i % 2) as f32 * (col + 14.0);
            let cy = y + (i / 2) as f32 * (39.0 + 6.0);
            p.theme_text(Face::Ui, 12.0, cx, cy + 8.0, label, pal.faint, col);
            p.theme_text(Face::Semibold, 17.0, cx, cy + 16.0 + 11.5, value, pal.text, col);
        }
        y += 2.0 * 39.0 + 6.0 + 8.0;
        let lanes = Rect::new(x, y, w, 134.0);
        let old = p.clip(lanes);
        for lane in shown.lanes.iter().flatten() {
            let ly = lanes.y + lane.y;
            p.theme_text(Face::Ui, 12.0, x, ly + 10.0, &lane.name, pal.text, 56.0);
            let bar = Rect::new(x + 56.0 + 8.0, ly + 6.0, lane.width, 8.0);
            p.rbox(bar, 4.0, [lane.colour.0, lane.colour.1, lane.colour.2]);
            p.theme_text_right(Face::Ui, 12.0, x + w, ly + 10.0, &lane.value, pal.muted);
        }
        p.restore(old);
        if o < 1.0 {
            p.fade(&under, o);
        }
    }

    /// The History panel at the bottom left (1.0.16's HistPanel).
    fn paint_hist(&mut self, p: &mut Painter, s: &Skin, slot: Rect) {
        self.hist_rects.clear();
        self.hist_panel = None;
        let Some((pos, n)) = self.hist_slider() else { return };
        let w = HIST_W.min(slot.w - 28.0);
        let inner = w - 34.0;
        let info_h = measure_paragraph(p, 12.0, inner, &self.hist_text.info);
        let grew_h = if self.hist_text.grew.is_empty() { 16.0 } else { measure_paragraph(p, 12.0, inner, &self.hist_text.grew) };
        let h = 13.0 + 24.0 + 4.0 + 24.0 + 4.0 + info_h + 4.0 + 4.0 + 26.0 + 4.0 + grew_h + 4.0 + 18.0 + 4.0 + 4.0 + 16.0 + 13.0;
        let r = Rect::new(slot.x + 14.0, slot.bottom() - 14.0 - h, w, h);
        self.hist_panel = Some(r);
        crate::theme_style::panel(p, r.inset(-24.0), mdshared_ui::anim::Id::new("Map history panel"), |p| {
            self.draw_hist(p, s, r, inner, info_h, pos, n);
        });
    }

    fn draw_hist(&mut self, p: &mut Painter, s: &Skin, r: Rect, inner: f32, info_h: f32, pos: usize, n: usize) {
        let pal = s.pal;
        crate::theme_style::card(p, pal, r, 10.0, pal.popup, s.line2());
        let x = r.x + 17.0;
        let mut y = r.y + 13.0;
        let link_color = if s.high_contrast { s.ink.contrast_link.unwrap_or(pal.text) } else { s.ink.link };
        // the title and the close button
        s.icon(p, icon::HISTORY, glyph::CLOCK, 14.0, Rect::new(x, y, 16.0, 24.0), link_color);
        p.theme_text(Face::Semibold, 13.0, x + 24.0, y + 12.0, "History", pal.text, 200.0);
        let close = Rect::new(r.right() - 17.0 - 24.0, y, 24.0, 24.0);
        if self.hover == Some(MapHover::Hist(HistPart::Close)) {
            p.rbox(close, 4.0, mix(pal.popup, pal.text, 0.08));
        }
        s.icon(p, icon::CLOSE, glyph::CLOSE, 12.0, close, pal.text);
        self.hist_rects.push((HistPart::Close, close));
        y += 24.0 + 4.0;
        p.theme_text(Face::Semibold, 18.0, x, y + 12.0, &self.hist_text.when, pal.text, inner);
        y += 24.0 + 4.0;
        p.paragraph(Face::Ui, 12.0, x, y, inner, &self.hist_text.info, pal.muted);
        y += info_h + 4.0 + 4.0;
        // Play and the slider, a tick for each scan
        let play = Rect::new(x, y, 36.0, 26.0);
        let lit = self.hover == Some(MapHover::Hist(HistPart::Play));
        let (surface, foreground) = match (s.high_contrast, lit) {
            (true, true) => (pal.text, pal.popup),
            (true, false) => (pal.popup, pal.text),
            (false, true) => (mix(s.item(), pal.text, 0.06), pal.text),
            (false, false) => (s.item(), pal.text),
        };
        p.theme_frame(play, 4.0, surface, pal.line);
        let playing = self.hist.as_ref().is_some_and(|h| h.is_playing());
        s.icon(p, if playing { icon::PAUSE } else { icon::PLAY }, if playing { glyph::PAUSE } else { glyph::PLAY }, 13.0, play, foreground);
        self.hist_rects.push((HistPart::Play, play));
        let track = Rect::new(play.right() + 10.0, y, inner - play.w - 10.0, play.h);
        let (first, last) = history_track_centers(track);
        let thumb_x = first + (last - first) * pos as f32 / n.max(1) as f32;
        let cy = track.cy();
        let rail = Rect::new(track.x, cy - 2.0, track.w, 4.0);
        // WinUI maps AccentFillColorDefaultBrush to Sprawl's accent and uses a separate
        // neutral brush for the unfilled track.
        let (fill, unfilled) = match (s.high_contrast, pal.dark) {
            (true, _) => (pal.accent, pal.line),
            (false, true) => (rgb(0x97C8CE), rgb(0x9C9FA5)),
            (false, false) => (rgb(0x376372), rgb(0x868889)),
        };
        p.rbox(rail, 2.0, unfilled);
        p.rbox(Rect::new(rail.x, rail.y, thumb_x - rail.x, rail.h), 2.0, fill);
        for k in 0..=n {
            let tx = first + (last - first) * k as f32 / n.max(1) as f32;
            for dy in [-10.0, 7.0] {
                p.fill(Rect::new(tx.floor(), cy + dy, 1.0, 3.0), pal.faint);
            }
        }
        let thumb = Rect::new(thumb_x - 10.0, cy - 10.0, 20.0, 20.0);
        p.rbox(thumb, 10.0, mix(pal.popup, pal.text, 0.18));
        let dot = if self.sliding { 4.0 } else if self.hover == Some(MapHover::Hist(HistPart::Slider)) { 6.0 } else { 5.0 };
        p.rbox(thumb.inset(10.0 - dot), dot, fill);
        self.hist_rects.push((HistPart::Slider, track));
        y += play.h + 4.0;
        if self.hist_text.grew.is_empty() {
            y += 16.0;
        } else {
            y += p.paragraph(Face::Ui, 12.0, x, y, inner, &self.hist_text.grew, pal.muted);
        }
        y += 4.0;
        // the link to the Advisor's Growth
        let link = "What grew, and when the drive fills: Advisor > Growth";
        let lw = p.theme_measure(Face::Ui, 12.0, link);
        let lr = Rect::new(x, y, lw, 18.0);
        let lit = self.hover == Some(MapHover::Hist(HistPart::Growth));
        p.theme_text(Face::Ui, 12.0, x, lr.cy(), link, link_color, inner);
        if lit {
            p.fill(Rect::new(x, lr.cy() + 7.0, lw, 1.0), link_color);
        }
        self.hist_rects.push((HistPart::Growth, lr));
        y += 18.0 + 4.0 + 4.0;
        // grew, shrank, new, unchanged
        let mut lx = x;
        for (c, t) in [(rgb(0xFF5A45), "grew"), (rgb(0x4A8CFF), "shrank"), (rgb(0x2AD9FF), "new"), (unchanged_swatch(pal.dark), "unchanged")] {
            let swatch = Rect::new(lx, y + 3.0, 10.0, 10.0);
            p.rbox(swatch, 2.0, c);
            if s.high_contrast && mdshared_ui::cover::contrast(c, pal.popup) < 3.0 {
                p.outline(swatch, 2.0, pal.text);
            }
            lx += 15.0;
            lx += p.theme_text(Face::Ui, 12.0, lx, y + 8.0, t, pal.muted, 200.0) + 14.0;
        }
    }

    /// The tooltip for the tile, star or shape under the pointer: its name, then its size, its
    /// type and when it changed (the port's mockup), beside the pointer.
    fn paint_tip(&self, p: &mut Painter, s: &Skin, slot: Rect) {
        if self.held.is_some() || self.menu.is_some() {
            return;
        }
        let pal = s.pal;
        let (title, detail, at) = match (&self.tip, &self.tip_text) {
            (Some((n, x, y)), _) => {
                let Some(t) = self.tree() else { return };
                let Some(node) = t.nodes.get(*n) else { return };
                let name = if *n == ROOT { t.path_of(ROOT).display().to_string() } else { node.name.clone() };
                let size = listing_size(self, *n);
                let kind = if node.is_dir {
                    format!("folder, {}", sprawl_shell::format::plural(node.items(), "item"))
                } else {
                    let ext = node.extension();
                    if ext.is_empty() { "file".to_string() } else { format!("{} file", ext.to_uppercase()) }
                };
                let when = node.modified.map(|m| format!("  \u{b7}  changed {}", sprawl_shell::format::fmt_time(m))).unwrap_or_default();
                (name, format!("{size}  \u{b7}  {kind}{when}"), (*x, *y))
            }
            (None, Some((text, x, y))) => (text.clone(), String::new(), (*x, *y)),
            _ => return,
        };
        let tw = p.theme_measure(Face::Semibold, 12.5, &title).max(if detail.is_empty() { 0.0 } else { p.theme_measure(Face::Ui, 12.0, &detail) });
        let w = (tw + 20.0).min(slot.w - 16.0);
        let h = if detail.is_empty() { 28.0 } else { 46.0 };
        let mut x = slot.x + at.0 + 14.0;
        let mut y = slot.y + at.1 + 20.0;
        if x + w > slot.right() - 8.0 {
            x = (slot.x + at.0 - 14.0 - w).max(slot.x + 8.0);
        }
        if y + h > slot.bottom() - 8.0 {
            y = (slot.y + at.1 - 12.0 - h).max(slot.y + 8.0);
        }
        let r = Rect::new(x, y, w, h);
        let id = mdshared_ui::anim::Id::new(("Map tooltip", &title));
        crate::theme_style::panel(p, r.inset(-28.0), id, |p| {
            p.soft_shadow(r, 6.0, &Shade::POPUP, 1.0);
            p.theme_frame(r, 6.0, pal.popup, pal.popup_line);
            p.theme_text(Face::Semibold, 12.5, r.x + 10.0, r.y + 14.0, &title, pal.text, r.w - 20.0);
            if !detail.is_empty() {
                p.theme_text(Face::Ui, 12.0, r.x + 10.0, r.y + 32.0, &detail, pal.muted, r.w - 20.0);
            }
        });
    }

    /// Draws the bar's open menu, over everything else.
    pub fn paint_menu(&mut self, p: &mut Painter, pal: &Palette, area: Rect) {
        if let Some((_, menu)) = &mut self.menu {
            crate::theme_style::cascade(p, pal, menu, area, mdshared_ui::anim::Id::new("Map menu"));
        }
    }

    /// The hit test of the map's room: the bar's items, the History panel's parts, the map.
    pub fn hit(&self, x: f32, y: f32, map: Rect) -> Option<MapHover> {
        if let Some((item, _)) = self.bar_rects.iter().find(|(_, r)| r.contains(x, y)) {
            return Some(MapHover::Bar(*item));
        }
        if self.hist.is_some() && map.contains(x, y) && self.hist_panel.is_some_and(|r| r.contains(x, y)) {
            return Some(self.hist_rects.iter().find(|(_, r)| r.contains(x, y))
                .map_or(MapHover::HistoryPanel, |(part, _)| MapHover::Hist(*part)));
        }
        map.contains(x, y).then_some(MapHover::Map)
    }
}

/// "READING  ·  FILE TABLE" with 1.0.16's letter spacing (60/1000 em): a thin space between
/// the letters.
fn spaced(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && c != ' ' {
            out.push('\u{200A}');
        }
        out.push(c);
    }
    out
}

/// A premultiplied BGRA picture as straight RGBA, for the painter's smooth scaling.
fn straight_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bgra.len());
    for px in bgra.as_chunks::<4>().0 {
        let a = px[3];
        let un = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8 };
        out.extend_from_slice(&[un(px[2]), un(px[1]), un(px[0]), a]);
    }
    out
}

/// The height a paragraph of `text` takes in a column `w` wide.
fn measure_paragraph(p: &mut Painter, size: f32, w: f32, text: &str) -> f32 {
    if text.is_empty() {
        return 16.0;
    }
    p.paragraph_height(Face::Ui, size, w, text)
}

fn listing_size(m: &MapView, n: usize) -> String {
    let t = m.tree().unwrap();
    crate::listing::size(t.nodes[n].size)
}

pub(crate) fn history_track_centers(track: Rect) -> (f32, f32) {
    let inset = 9.0_f32.min(track.w * 0.5);
    (track.x + inset, track.right() - inset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mdshared_text::Bitmap;

    const SLOT: Rect = Rect::new(20.0, 20.0, 520.0, 360.0);

    fn map() -> MapView {
        MapView::new(Default::default())
    }

    fn draw(background: Rgb, paint: impl FnOnce(&mut Painter)) -> Bitmap {
        let mut bmp = Bitmap::new(560, 410);
        bmp.clear(background);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        paint(&mut Painter::new(&mut bmp, &mut gfx, 1.0));
        bmp
    }

    fn pixel(bmp: &Bitmap, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * bmp.width + x) * 4) as usize;
        [bmp.pixels[i+2], bmp.pixels[i+1], bmp.pixels[i], bmp.pixels[i+3]]
    }

    fn opaque(c: Rgb) -> [u8; 4] {
        [c[0], c[1], c[2], 255]
    }

    #[test]
    fn the_ground_matches_the_winui_panel_backing() {
        let view = crate::page::View { w: 1360.0, h: 860.0, active: true, maximized: false, caret_on: false, bar_active: false };
        for dark in [true, false] {
            let mut page = crate::page::Page::new(dark, false, &Default::default(), false);
            page.tab = crate::page::TREE_TAB;
            page.tree = Some(std::sync::Arc::new(crate::listing::tests::tree_of(&[])));
            page.tree_changed();
            let slot = page.map_slot(&view).unwrap();
            let mut gfx = mdshared_ui::gfx::Gfx::new();
            let mut bmp = Bitmap::new(view.w as u32, view.h as u32);
            let expected = if dark { [0, 0, 0, 255] } else { [255; 4] };
            for picture in [false, true] {
                // The base is used before opening a layer. In picture mode a transparent
                // captured frame must leave exactly the same ground underneath.
                if picture {
                    page.map.picture = Some((1, 1, vec![0; 4]));
                }
                // A ready fixture allows paint_map_picture to draw.
                page.map.scan = Some(std::sync::Arc::new(crate::listing::Scan::from_tree(crate::listing::tests::tree_of(&[]))));
                let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
                if picture {
                    page.paint(&mut p, &view, None);
                } else {
                    page.paint_base(&mut p, &view, None);
                }
                assert_eq!(pixel(&bmp, slot.cx() as u32, slot.cy() as u32), expected);
            }
        }
    }

    #[test]
    fn history_places_ticks_above_and_below_the_centered_track() {
        let pal = crate::look::palette(true, false);
        let ink = crate::look::ink(true);
        let skin = Skin { pal: &pal, ink: &ink, high_contrast: false, icon_face: false };
        let mut map = map();
        let base = crate::tests::history_fixture();
        let tree = crate::listing::tests::tree_of(&[]);
        let mut entries = sprawl_shell::history_logic::earlier_entries(base.path(), &tree, std::time::SystemTime::now());
        entries.push(entries[0].clone());
        map.hist = Some(sprawl_shell::history_logic::Hist::new(entries, 0));
        let bmp = draw(pal.page, |p| map.paint_hist(p, &skin, SLOT));
        let rect = |part| map.hist_rects.iter().find(|(p, _)| *p == part).unwrap().1;
        let (play, track) = (rect(HistPart::Play), rect(HistPart::Slider));
        assert_eq!(play.x, map.hist_panel.unwrap().x + 17.0);
        assert_eq!((play.w, play.h), (36.0, 26.0));
        assert_eq!(track.x - play.right(), 10.0);
        assert_eq!(track.cy(), play.cy());
        let (first, last) = history_track_centers(track);
        let x = ((first + last) / 2.0).floor() as u32;
        let cy = track.cy() as u32;
        assert_eq!(pixel(&bmp, x, cy - 9), opaque(pal.faint));
        assert_eq!(pixel(&bmp, x, cy + 8), opaque(pal.faint));
        assert_ne!(pixel(&bmp, x, cy), opaque(pal.popup));
    }

    fn history_part(map: &MapView, part: HistPart) -> Rect {
        map.hist_rects.iter().find(|(p, _)| *p == part).unwrap().1
    }

    #[test]
    fn history_slider_paints_the_fill_thumb_and_unfilled_rail() {
        let base = crate::tests::history_fixture();
        let tree = crate::listing::tests::tree_of(&[]);
        let mut entries = sprawl_shell::history_logic::earlier_entries(base.path(), &tree, std::time::SystemTime::now());
        entries.push(entries[0].clone());
        let contrast = mdshared_ui::tokens::Tokens::high_contrast_with(None, true).palette;
        for (pal, high_contrast, fill, unfilled) in [
            (crate::look::palette(true, false), false, rgb(0x97C8CE), rgb(0x9C9FA5)),
            (crate::look::palette(false, false), false, rgb(0x376372), rgb(0x868889)),
            (contrast, true, contrast.accent, contrast.line),
        ] {
            let ink = crate::look::ink(pal.dark);
            let skin = Skin { pal: &pal, ink: &ink, high_contrast, icon_face: false };
            let mut map = map();
            let mut history = sprawl_shell::history_logic::Hist::new(entries.clone(), 0);
            history.hist_seek(1);
            map.hist = Some(history);
            let bmp = draw(pal.page, |p| map.paint_hist(p, &skin, SLOT));
            let track = history_part(&map, HistPart::Slider);
            let cy = track.cy() as u32;
            assert_eq!(pixel(&bmp, track.x as u32 + 30, cy), opaque(fill), "filled rail");
            assert_eq!(pixel(&bmp, track.cx() as u32, cy), opaque(fill), "thumb dot");
            assert_eq!(pixel(&bmp, track.right() as u32 - 30, cy), opaque(unfilled), "unfilled rail");
        }
    }

    fn contrast_fixture() -> mdshared_ui::tokens::SystemColors {
        let window = rgb(0x8FB4FF);
        mdshared_ui::tokens::SystemColors {
            window, window_text: rgb(0x0B1020),
            highlight: window, highlight_text: rgb(0x0B1020),
            hot_light: rgb(0x35004E), gray_text: rgb(0x323C52),
            button_face: window, button_text: rgb(0x0B1020),
        }
    }

    #[test]
    fn history_play_and_pause_use_legible_contrast_pairs() {
        let (pal, ink) = crate::look::contrast_colors(true, Some(&contrast_fixture()));
        let skin = Skin { pal: &pal, ink: &ink, high_contrast: true, icon_face: false };
        let mut map = map();
        map.hist = Some(sprawl_shell::history_logic::Hist::new(Vec::new(), 0));
        for playing in [false, true] {
            if playing {
                map.hist.as_mut().unwrap().hist_play();
            }
            for hot in [false, true] {
                map.hover = hot.then_some(MapHover::Hist(HistPart::Play));
                let bmp = draw(pal.page, |p| map.paint_hist(p, &skin, SLOT));
                let r = history_part(&map, HistPart::Play);
                let surface = if hot { pal.text } else { pal.popup };
                assert_eq!(pixel(&bmp, r.x as u32 + 5, r.cy() as u32), opaque(surface), "button surface");
                let glyph = (r.cy() as u32 - 6..r.cy() as u32 + 6)
                    .flat_map(|y| (r.cx() as u32 - 6..r.cx() as u32 + 6).map(move |x| (x, y)))
                    .map(|(x, y)| pixel(&bmp, x, y));
                assert!(glyph.into_iter().any(|[r, g, b, _]| mdshared_ui::cover::contrast([r, g, b], surface) >= 4.5),
                    "the {} glyph must be legible (hovered: {hot})", if playing { "Pause" } else { "Play" });
            }
        }
    }

    #[test]
    fn history_growth_link_uses_hotlight_or_window_text() {
        let colors = contrast_fixture();
        let invalid_link = mdshared_ui::tokens::SystemColors { hot_light: colors.window, ..colors };
        for (colors, expected) in [
            (Some(&colors), Some(colors.hot_light)),
            (Some(&invalid_link), None),
            (None, None),
        ] {
            let (pal, ink) = crate::look::contrast_colors(true, colors);
            if colors.is_some() {
                assert_eq!(pal.popup, pal.accent, "the selection colour disappears on the panel");
            }
            let expected = expected.unwrap_or(pal.text);
            let skin = Skin { pal: &pal, ink: &ink, high_contrast: true, icon_face: false };
            let mut map = map();
            map.hist = Some(sprawl_shell::history_logic::Hist::new(Vec::new(), 0));
            map.hover = Some(MapHover::Hist(HistPart::Growth));
            let bmp = draw(pal.page, |p| map.paint_hist(p, &skin, SLOT));
            let link = history_part(&map, HistPart::Growth);
            assert_eq!(pixel(&bmp, link.x as u32 + 8, (link.cy() + 7.0) as u32), opaque(expected), "link underline");
            let glyphs = (link.y as u32..(link.cy() + 6.0) as u32)
                .flat_map(|y| (link.x as u32..link.right() as u32).map(move |x| (x, y)));
            assert!(glyphs.into_iter().any(|(x, y)| pixel(&bmp, x, y) != opaque(pal.popup)), "link text is visible");
        }
    }

    #[test]
    fn the_unchanged_swatch_is_turned_around_in_light() {
        for (dark, swatch) in [(true, rgb(0x3A3F4C)), (false, rgb(0xB3B8C5))] {
            let pal = crate::look::palette(dark, false);
            let ink = crate::look::ink(dark);
            let skin = Skin { pal: &pal, ink: &ink, high_contrast: false, icon_face: false };
            let mut map = map();
            map.hist = Some(sprawl_shell::history_logic::Hist::new(Vec::new(), 0));
            let bmp = draw(pal.page, |p| map.paint_hist(p, &skin, SLOT));
            let color = [swatch[2], swatch[1], swatch[0], 255];
            assert!(bmp.pixels.as_chunks::<4>().0.contains(&color));
        }
    }

    #[test]
    fn the_keys_box_is_turned_around_in_light_under_text_that_reads() {
        for (dark, fill) in [(true, rgb(0x14161E)), (false, rgb(0xE1E3EB))] {
            let pal = crate::look::palette(dark, false);
            let ink = crate::look::ink(dark);
            let skin = Skin { pal: &pal, ink: &ink, high_contrast: false, icon_face: false };
            let mut map = map();
            map.set_paint(Paint::Risk);
            for background in [ground(dark), rgb(0x089356)] {
                let bmp = draw(background, |p| map.paint_over(p, &skin, SLOT));
                let actual = pixel(&bmp, 44, (SLOT.bottom() - 34.0) as u32);
                let expected = opaque(mix(background, fill, 0xB3 as f32 / 255.0));
                for (a, b) in actual.into_iter().zip(expected) {
                    assert!(a.abs_diff(b) <= 1, "{actual:?} vs {expected:?}");
                }
                assert!(mdshared_ui::cover::contrast(pal.muted, [actual[0], actual[1], actual[2]]) > 4.5);
                let note = [pal.muted[2], pal.muted[1], pal.muted[0], 255];
                assert!(bmp.pixels.as_chunks::<4>().0.contains(&note));
            }
        }
    }

    #[test]
    fn high_contrast_key_uses_the_opaque_system_pair() {
        let colors = mdshared_ui::tokens::SystemColors {
            window: rgb(0x310033), window_text: rgb(0xECFF00),
            highlight: rgb(0x00EEAA), highlight_text: rgb(0x240024),
            hot_light: rgb(0x00FFFF), gray_text: rgb(0xA2A2A2),
            button_face: rgb(0x3A3F4C), button_text: rgb(0xFFFFFF),
        };
        let pal = mdshared_ui::tokens::Tokens::from_system_colors(&colors).palette;
        let ink = crate::look::ink(pal.dark);
        let skin = Skin { pal: &pal, ink: &ink, high_contrast: true, icon_face: false };
        let mut map = map();
        map.set_paint(Paint::Risk);
        let bmp = draw(rgb(0xFFFFFF), |p| map.paint_over(p, &skin, SLOT));
        assert_eq!(pixel(&bmp, 44, (SLOT.bottom() - 34.0) as u32), opaque(colors.window));
        let text = [colors.window_text[2], colors.window_text[1], colors.window_text[0], 255];
        assert!(bmp.pixels.as_chunks::<4>().0.contains(&text));

        let same = unchanged_swatch(pal.dark);
        let pal = Palette { popup: same, ..pal };
        let skin = Skin { pal: &pal, ..skin };
        map.hist = Some(sprawl_shell::history_logic::Hist::new(Vec::new(), 0));
        let mut start = 0.0;
        let bmp = draw(pal.page, |p| {
            start = ["grew", "shrank", "new"].iter().map(|t| 29.0 + p.theme_measure(Face::Ui, 12.0, t)).sum();
            map.paint_hist(p, &skin, SLOT);
        });
        let (_, link) = map.hist_rects.iter().find(|(part, _)| *part == HistPart::Growth).unwrap();
        let (x, y) = ((link.x + start + 5.0).floor() as u32, (link.y + 29.0).round() as u32);
        assert_eq!(pixel(&bmp, x, y + 5), opaque(same));
        assert!((y.saturating_sub(1)..=y+1).any(|y| pixel(&bmp, x, y) == opaque(pal.text)), "the unchanged swatch needs a contrasting top edge");
    }
}
