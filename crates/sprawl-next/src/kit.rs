//! The drawing helpers the Advisor page and the clean-up's sheet and bar share: the Cleaners
//! page's own (`cleaners_draw`'s `D`), over any kind of hit. The Cleaners page keeps its copy,
//! so its pictures stay exactly as they are.

use crate::theme_style::{self, DrawTheme};
use crate::theme_style::check::{self, Tick};
use crate::theme_style::button::{self, Kind};
use mdshared_ui::controls::checkbox::State as TickState;
use mdshared_ui::gfx::{Face, Painter, Rect, Rgb};
use mdshared_ui::theme::Palette;

use crate::cleaners_draw::Tones;

/// What a draw needs besides the page: the painter, the colours and the hits made so far.
pub struct Kit<'a, 'p, H> {
    pub p: &'a mut Painter<'p>,
    pub pal: Palette,
    pub t: Tones,
    pub hc: bool,
    pub hits: Vec<(Rect, H)>,
    pub hover: Option<H>,
    pub held: Option<H>,
}

impl<H: Clone + PartialEq + std::fmt::Debug> Kit<'_, '_, H> {
    pub fn look(&self, hit: &H, disabled: bool) -> button::Look {
        let hovered = self.hover.as_ref() == Some(hit);
        button::Look { hovered, pressed: hovered && self.held.as_ref() == Some(hit), disabled, high_contrast: self.hc, ..button::Look::default() }
    }

    pub fn button_w(&mut self, label: &str, icon: Option<&str>, kind: Kind) -> f32 {
        match icon {
            Some(_) => button::width_with_icon(self.p, label, kind),
            None => button::width(self.p, label, kind),
        }
    }

    pub fn button(&mut self, r: Rect, label: &str, icon: Option<&'static str>, kind: Kind, hit: H, disabled: bool) {
        let look = self.look(&hit, disabled);
        let pal = self.pal;
        button::draw_icon_named(self.p, &pal, r, icon, label, kind, look, theme_style::hit_id(&hit));
        if !disabled {
            self.hits.push((r, hit));
        }
    }

    /// A button `h` high ending at `right`: its rectangle; `right` moves past it.
    #[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
    pub fn button_left_of(&mut self, right: &mut f32, cy: f32, h: f32, label: &str, icon: Option<&'static str>, kind: Kind, hit: H, disabled: bool) -> Rect {
        let w = self.button_w(label, icon, kind);
        let r = Rect::new(*right - w, cy - h / 2.0, w, h);
        self.button(r, label, icon, kind, hit, disabled);
        *right = r.x - 8.0;
        r
    }

    /// A button laid from the left edge rightwards; `left` moves past it.
    #[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
    pub fn button_right_of(&mut self, left: &mut f32, cy: f32, h: f32, label: &str, icon: Option<&'static str>, kind: Kind, hit: H, disabled: bool) -> Rect {
        let w = self.button_w(label, icon, kind);
        let r = Rect::new(*left, cy - h / 2.0, w, h);
        self.button(r, label, icon, kind, hit, disabled);
        *left = r.right() + 6.0;
        r
    }

    /// The hits made since `from` cut to `view`: a row scrolled out of sight takes no press.
    pub fn clip_hits(&mut self, from: usize, view: Rect) {
        let tail: Vec<(Rect, H)> = self.hits.drain(from..).collect();
        for (r, h) in tail {
            let (x0, y0) = (r.x.max(view.x), r.y.max(view.y));
            let (x1, y1) = (r.right().min(view.right()), r.bottom().min(view.bottom()));
            if x1 > x0 && y1 > y0 {
                self.hits.push((Rect::new(x0, y0, x1 - x0, y1 - y0), h));
            }
        }
    }

    pub fn hline(&mut self, x: f32, y: f32, w: f32) {
        self.p.fill(Rect::new(x, y, w.max(0.0), 1.0), self.t.line);
    }

    pub fn vline(&mut self, x: f32, y: f32, h: f32) {
        self.p.fill(Rect::new(x, y, 1.0, h.max(0.0)), self.t.line);
    }

    pub fn dot(&mut self, cx: f32, cy: f32, c: Rgb) {
        self.p.rbox(Rect::new(cx - 4.5, cy - 4.5, 9.0, 9.0), 4.5, c);
    }

    /// The mockup's small label: semibold, upper case, quiet.
    pub fn lab(&mut self, x: f32, cy: f32, text: &str, w: f32) {
        let t3 = self.t.t3;
        self.p.theme_text(Face::Semibold, 11.5, x, cy, &text.to_uppercase(), t3, w);
    }

    /// An outlined tag in `c`, at `x`: its width.
    pub fn tag(&mut self, x: f32, cy: f32, text: &str, c: Rgb) -> f32 {
        let w = self.p.theme_measure(Face::Ui, 11.5, text) + 14.0;
        let r = Rect::new(x, cy - 9.5, w, 19.0);
        self.p.outline(r, 9.5, c);
        self.p.theme_text(Face::Ui, 11.5, x + 7.0, cy, text, c, w);
        w
    }

    pub fn tag_w(&mut self, text: &str) -> f32 {
        self.p.theme_measure(Face::Ui, 11.5, text) + 14.0
    }

    pub fn tick(&mut self, cx: f32, cy: f32, state: TickState, hit: H, enabled: bool) {
        let r = Rect::new((cx - 8.5).round(), (cy - 8.5).round(), 17.0, 17.0);
        let pal = self.pal;
        let tick = if enabled { Tick::new(state == TickState::Checked) } else { Tick::disabled(state == TickState::Checked) };
        let look = self.look(&hit, !enabled);
        check::draw_named(self.p, &pal, r, state, tick, mdshared_ui::controls::ChoiceLook {
            hovered: look.hovered, pressed: look.pressed, high_contrast: self.hc, ..Default::default()
        }, theme_style::hit_id(&hit));
        if enabled {
            self.hits.push((r.inset(-5.0), hit));
        }
    }

    /// A row's ground: lit when picked or under the pointer.
    pub fn row_ground(&mut self, r: Rect, picked: bool, hit: &H) {
        let look = self.look(hit, false);
        theme_style::Style::current().table_row(self.p, &self.pal, r, theme_style::hit_id(hit),
            mdshared_ui::table::RowState { selected: picked, hovered: look.hovered, pressed: look.pressed, high_contrast: self.hc });
    }

    /// Wrapped text: the height it took.
    #[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
    pub fn para(&mut self, face: Face, sz: f32, x: f32, y: f32, w: f32, text: &str, c: Rgb) -> f32 {
        self.p.paragraph(face, sz, x, y, w.max(1.0), text, c)
    }

    /// Wrapped text that names what is acted on: between words, and inside a word too long for
    /// the column (a path), so its end is never hidden. The height it took.
    #[allow(clippy::too_many_arguments)] // drawing call: a place, a text and its look
    pub fn para_whole(&mut self, face: Face, sz: f32, x: f32, y: f32, w: f32, text: &str, c: Rgb) -> f32 {
        self.p.paragraph_wrapped(face, sz, x, y, w.max(1.0), text, c, mdshared_ui::gfx::Wrap::Anywhere)
    }

    /// The height [`para_whole`](Self::para_whole) takes for `text` in `w`.
    pub fn para_whole_h(&mut self, face: Face, sz: f32, w: f32, text: &str) -> f32 {
        self.p.paragraph_height_wrapped(face, sz, w.max(1.0), text, mdshared_ui::gfx::Wrap::Anywhere)
    }

    /// The height [`fitted`](Self::fitted) takes for `text` in `w`: `line` when it fits on one
    /// line, else the lines it wraps to (inside a long word too: a path is never cut).
    pub fn fitted_h(&mut self, face: Face, sz: f32, w: f32, line: f32, text: &str) -> f32 {
        if self.p.theme_measure(face, sz, text) <= w {
            line
        } else {
            self.p.paragraph_height_wrapped(face, sz, w.max(1.0), text, mdshared_ui::gfx::Wrap::Anywhere).max(line)
        }
    }

    /// Text that names what is acted on, from `top` in `w`: on one line `line` high, centred
    /// as a one-line text is, when it fits; else wrapped, inside a long word too, never cut
    /// short. Its height ([`fitted_h`](Self::fitted_h)).
    #[allow(clippy::too_many_arguments)] // drawing call: a place, a text and its look
    pub fn fitted(&mut self, face: Face, sz: f32, x: f32, top: f32, w: f32, line: f32, text: &str, c: Rgb) -> f32 {
        if self.p.theme_measure(face, sz, text) <= w {
            self.p.theme_text(face, sz, x, top + line / 2.0, text, c, w);
            line
        } else {
            self.p.paragraph_wrapped(face, sz, x, top, w.max(1.0), text, c, mdshared_ui::gfx::Wrap::Anywhere).max(line)
        }
    }

    /// A wash: a tinted, rounded ground behind a note (the mockup's `.wash`).
    pub fn wash(&mut self, r: Rect, c: Rgb, amount: f32) {
        let ground = mdshared_ui::gfx::mix(self.pal.pane, c, amount);
        self.p.rbox(r, 6.0, ground);
    }

    /// The toolkit's spinner on a quiet ring: the busy mark of a running item (the mockup's
    /// `.ring`), turning by the clock while it is drawn.
    pub fn ring(&mut self, cx: f32, cy: f32) {
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let phase = ((ms % 1000) as f32 / 1000.0, (ms % 1600) as f32 / 1600.0);
        let line = self.t.line;
        self.p.ring(cx, cy, 6.5, 2.0, line, 1.0);
        let pal = self.pal;
        mdshared_ui::slider::draw_spinner_at(self.p, &pal, cx, cy, 6.5, Some(phase));
    }
}

/// As many whole sentences (or pieces of the short phrase) of `text` as fit in `room` on one line, the last ones left out
/// first, so a line in a short room says less rather than stops in a word; the first sentence
/// alone is shortened when even it does not fit.
pub fn whole_sentences(p: &mut Painter, text: &str, room: f32) -> String {
    if p.theme_measure(Face::Ui, 12.0, text) <= room {
        return text.to_string();
    }
    // sentences, or the short phrase's pieces ("deleted for good \u{b7} ...")
    let sep = if text.contains(". ") { ". " } else { " \u{b7} " };
    let parts: Vec<&str> = text.split_inclusive(sep).collect();
    for n in (1..parts.len()).rev() {
        let head = parts[..n].concat();
        let head = head.trim_end().trim_end_matches('\u{b7}').trim_end();
        if p.theme_measure(Face::Ui, 12.0, head) <= room {
            return head.to_string();
        }
    }
    p.elide(Face::Ui, 12.0, text, room)
}
