//! The Theme page of Settings (the mockup's `set-new:theme`): a preview of the page's controls,
//! the presets as pictures, and all 21 options in the groups Colour, Shape, Feel and Text and
//! space, each a labelled dropdown row in a card.
//!
//! What can be drawn. The options that make colours (Light or dark, Accent and its strength,
//! Surfaces, Contrast, Risk colours, Folder icons) are live: the page and the preview take the
//! pick at once, and a Save writes the `look.<option>` keys the WinUI front end reads. The
//! presets, Copy theme, Paste theme, Back to Sprawl's own and the Windows colour dialog work on
//! all 21 options. The looks the toolkit cannot draw yet (see [`UNAVAILABLE`]: shapes, press
//! feedback, bars, selection, text and space, the backdrop) are shown with the value picked,
//! fixed, each row saying why in one line, so that nothing is imitated that the page could not
//! draw.

use mdshared_ui::controls::button::{self, Kind};
use mdshared_ui::controls::checkbox::{self, State as TickState};
use mdshared_ui::controls::chip::{self, Chip};
use mdshared_ui::controls::field::{self, FramedField};
use mdshared_ui::controls::ChoiceLook;
use mdshared_ui::gfx::{rgb, Face, Painter, Rect, Rgb};
use mdshared_ui::glyph;
use mdshared_ui::theme::Palette;
use sprawl_shell::theme_options::PRESETS;

use crate::look::Ink;
use crate::settings_data::Draft;
use crate::settings_rows::{self, Built};

/// The options whose look this front end cannot draw yet, and why in one short line, as the row
/// says it when the option is fixed. Everything else on the page is live. What each one needs is
/// in the batch's report (the toolkit's missing look, or this window's wiring).
pub const UNAVAILABLE: [(&str, &str); 14] = [
    ("backdrop", "Not drawn yet: needs the live window"),
    ("corners", "Not drawn yet: no corner sizes"),
    ("chips", "Not drawn yet: no chip shapes here"),
    ("tabs", "Not drawn yet: underline tabs only"),
    ("controls", "Not drawn yet: no control shapes here"),
    ("ticks", "Not drawn yet: no round ticks here"),
    ("bars", "Not drawn yet: no gradient or thin bar"),
    ("selection", "Not drawn yet: no accent bar"),
    ("press", "Not drawn yet: no control uses it"),
    ("motion", "Not drawn yet: goes with press feedback"),
    ("finish", "Not drawn yet: no lit edges or glow"),
    ("smalltext", "Not drawn yet: no explanation style"),
    ("text", "Not drawn yet: no page text size"),
    ("density", "Not drawn yet: no table row height"),
];

/// How many of the page's options are live.
pub fn drawn_count() -> usize {
    sprawl_shell::theme_options::OPTS.len() - UNAVAILABLE.len()
}

/// Why option `key` is fixed (its look is not drawn yet), or None when it is live.
pub fn unavailable(key: &str) -> Option<&'static str> {
    UNAVAILABLE.iter().find(|(k, _)| *k == key).map(|(_, why)| *why)
}

/// What a press on the Preset block can land on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeHit {
    /// A preset's picture, by its index of `PRESETS`.
    Preset(usize),
    Copy,
    Paste,
    /// Choose or edit the custom accent colour: the Windows colour dialog.
    Colour,
}

/// What the page tells the block about the pointer, to draw its buttons lit and pressed.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pointer {
    pub hover: Option<ThemeHit>,
    pub pressed: Option<ThemeHit>,
}

/// The groups the rail lists under Theme.
pub const GROUP_NAMES: [&str; 5] = ["Preset", "Colour", "Shape", "Feel", "Text and space"];
/// What the page's subtitle counts: Preview, Preset and the four option groups.
pub const GROUPS: usize = 6;

/// The picture of preset `i`: the page and the accent it makes, and whether the lines on it are
/// dark. A preset that sets no light or dark is shown in the one the page has; Custom is the
/// user's own set, or what is picked now.
pub(crate) fn picture(d: &Draft, i: usize, dark_now: bool) -> (Rgb, Rgb, bool) {
    let now = d.index(crate::settings_data::MODE_KEY);
    let (picks, mode) = match sprawl_shell::theme_options::preset(i) {
        Some(set) => set,
        None => d.custom().map(|(p, m)| (p.clone(), Some(*m))).unwrap_or_else(|| (d.picks().clone(), None)),
    };
    let dark = match mode.unwrap_or(now) {
        1 => false,
        2 => true,
        _ => dark_now,
    };
    let (pal, _) = crate::look::colors_in(&picks, dark, false);
    (pal.page, pal.accent, !dark)
}

const HEADING_H: f32 = 25.0;
const GAP: f32 = 14.0;
const COLUMN_GAP: f32 = 22.0;
/// The room two columns need (two 420 px columns and the gap, as the toolkit's form).
const WIDE: f32 = 862.0;
const PREVIEW_H: f32 = 150.0;
/// A preview narrower than this puts its controls under the sample, 120 px lower.
const NARROW: f32 = 470.0;
const PRESET_H: f32 = 137.0;

/// The height of the preview's card at width `w`.
fn preview_h(w: f32) -> f32 {
    if w < NARROW { PREVIEW_H + 120.0 } else { PREVIEW_H }
}

/// What the page holds between one frame and the next.
pub struct ThemeUi {
    /// The forms of Colour, Shape, Feel and Text and space, in that order.
    forms: Vec<Built>,
    /// Which of them the last frame drew, and where (so events reach only those).
    shown: Vec<(usize, Rect)>,
    /// The form a press went to, which has the pointer until the release.
    owner: Option<usize>,
    /// The form the keyboard is in: the one last pressed, or shown a setting by Find.
    focus: Option<usize>,
    /// The field the preview draws (its placeholder is the one the mockup shows).
    field: FramedField,
    /// Where the last frame's blocks ended, the lowest of them.
    bottom: f32,
    /// What the last frame drew that a press can land on.
    hits: Vec<(Rect, ThemeHit)>,
    /// The form with a dropdown open, as placed this frame: drawn after every other block, so its
    /// list hangs over the card below it instead of under it.
    late: Option<(usize, Rect)>,
}

/// The lines `text` breaks into, none wider than `w` at `size`.
pub(crate) fn wrap(p: &mut Painter, face: Face, size: f32, w: f32, text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(last) if p.measure(face, size, &format!("{last} {word}")) <= w => {
                last.push(' ');
                last.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    lines
}

impl ThemeUi {
    pub fn new(d: &Draft) -> ThemeUi {
        let forms = (1..=4).map(|g| settings_rows::build_theme(d, g)).collect();
        let mut field = FramedField::new().with_placeholder("Search for a file");
        field.set_escape_clears(false);
        ThemeUi { forms, shown: Vec::new(), owner: None, focus: None, field, bottom: 0.0, hits: Vec::new(), late: None }
    }

    /// Runs `f` on each form the last frame drew, until one answers.
    pub fn each<R>(&mut self, f: &mut impl FnMut(&mut Built) -> Option<R>) -> Option<R> {
        let shown: Vec<usize> = self.shown.iter().map(|s| s.0).collect();
        shown.into_iter().find_map(|i| self.forms.get_mut(i).and_then(&mut *f))
    }

    /// What a press at `(x, y)` lands on in the preset block, as last drawn (nothing while a
    /// dropdown hangs open: it is over the block).
    pub fn hit_at(&self, x: f32, y: f32) -> Option<ThemeHit> {
        if self.shown.iter().any(|(i, _)| self.forms[*i].form.popup_open()) {
            return None;
        }
        self.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h)
    }

    /// Where `hit` was drawn, as last drawn.
    pub fn rect_of(&self, hit: ThemeHit) -> Rect {
        self.hits.iter().find(|(_, h)| *h == hit).map(|(r, _)| *r).unwrap_or_default()
    }

    /// Where the last frame's blocks ended (the preview, the presets, the forms).
    pub fn bottom(&self) -> f32 {
        self.bottom
    }

    /// The forms the last frame drew.
    pub fn shown(&self) -> Vec<usize> {
        self.shown.iter().map(|s| s.0).collect()
    }

    /// Form `i` (an index of Colour, Shape, Feel and Text and space).
    pub fn form_at(&mut self, i: usize) -> &mut Built {
        &mut self.forms[i]
    }

    /// The form an event goes to: the one with a dropdown open (it hangs over the others),
    /// else the one a press went to until its release, else the one under the pointer at `at`;
    /// a key (`at` None) goes to the form the keyboard is in.
    pub fn target(&self, at: Option<(f32, f32)>) -> Option<usize> {
        let shown = |i: &usize| self.shown.iter().any(|s| s.0 == *i);
        if let Some((i, _)) = self.shown.iter().find(|(i, _)| self.forms[*i].form.popup_open()) {
            return Some(*i);
        }
        if let Some(i) = self.owner.filter(shown) {
            return Some(i);
        }
        match at {
            Some((x, y)) => self.shown.iter().find(|(_, r)| r.contains(x, y)).map(|s| s.0),
            None => self.focus.filter(shown).or_else(|| self.shown.first().map(|s| s.0)),
        }
    }

    /// A press went to form `i`: it has the pointer until the release, and the keyboard.
    pub fn press(&mut self, i: usize) {
        self.owner = Some(i);
        self.focus = Some(i);
    }

    /// The button went up, or the press was lost.
    pub fn release(&mut self) {
        self.owner = None;
    }

    /// Brings the rows' disabled marks to what the draft allows.
    pub fn refresh(&mut self, d: &Draft) {
        for b in &mut self.forms {
            b.refresh(d, false);
        }
    }

    /// Brings the rows' values and marks to the draft, on the forms that have not taken its
    /// changes since `edits`.
    pub fn sync(&mut self, d: &Draft, edits: u64) {
        for b in &mut self.forms {
            if b.synced != edits {
                b.refresh(d, true);
                b.synced = edits;
            }
        }
    }

    /// Puts the keyboard on option `key` (a key of the Theme page, `theme` for Light or dark).
    /// An option shown fixed takes no keyboard: why it is fixed, then.
    pub fn reveal(&mut self, key: &str) -> Option<String> {
        let mut fixed = None;
        for (i, b) in self.forms.iter_mut().enumerate() {
            if let Some(id) = b.id_of(key).or_else(|| b.look_id(key)) {
                if b.form.focus_row(id) {
                    self.focus = Some(i);
                } else {
                    fixed = b.form.disabled_reason(id).map(str::to_string);
                }
            }
        }
        fixed
    }

    /// The height of form `i` at width `w`: its heading, its card and the room after.
    fn height(&mut self, p: &mut Painter, i: usize, w: f32) -> f32 {
        let f = &mut self.forms[i].form;
        f.layout(p, Rect::new(0.0, 0.0, w, 4000.0));
        (0..f.rows().len()).map(|r| f.rect_of_row(r).bottom()).fold(0.0, f32::max) + 1.0
    }

    /// Draws the page's blocks in `body`: in two columns when there is room for them and for
    /// all, else the group `group` of the rail (0 is the preview and the presets).
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, p: &mut Painter, pal: &Palette, ink: &Ink, body: Rect, d: &Draft, group: usize, icon_face: bool, caret_on: bool, pointer: Pointer) {
        self.hits.clear();
        self.late = None;
        let cw = ((body.w - COLUMN_GAP) / 2.0).floor();
        let wide = self.wide(p, body);
        self.shown.clear();
        if wide {
            let (a, b) = (Rect::new(body.x, body.y, cw, body.h), Rect::new(body.x + cw + COLUMN_GAP, body.y, cw, body.h));
            let mut y = a.y;
            y += self.preview(p, pal, ink, Rect::new(a.x, y, cw, 0.0), icon_face, caret_on) + GAP;
            y += self.presets(p, pal, ink, d, Rect::new(a.x, y, cw, 0.0), pointer) + GAP;
            for i in [2, 3] {
                y += self.form(p, pal, i, Rect::new(a.x, y, cw, body.bottom() - y), caret_on) + GAP;
            }
            let left = y - GAP;
            let mut y = b.y;
            for i in [0, 1] {
                y += self.form(p, pal, i, Rect::new(b.x, y, cw, body.bottom() - y), caret_on) + GAP;
            }
            self.bottom = left.max(y - GAP);
            self.draw_late(p, pal, caret_on);
            return;
        }
        // one group at a time, full width
        let w = body.w;
        self.bottom = match group {
            0 => {
                let used = self.preview(p, pal, ink, Rect::new(body.x, body.y, w, 0.0), icon_face, caret_on) + GAP;
                body.y + used + self.presets(p, pal, ink, d, Rect::new(body.x, body.y + used, w, 0.0), pointer)
            }
            g => {
                let i = [0, 0, 1, 2, 3][g.min(4)];
                body.y + self.form(p, pal, i, Rect::new(body.x, body.y, w, body.h), caret_on)
            }
        };
        self.draw_late(p, pal, caret_on);
    }

    /// Draws the form that has a dropdown open, now that every card is down.
    fn draw_late(&mut self, p: &mut Painter, pal: &Palette, caret_on: bool) {
        if let Some((i, r)) = self.late.take() {
            self.forms[i].form.draw(p, pal, r, caret_on);
        }
    }

    /// Whether every block fits `body` in two columns: the preview, the presets, Feel and Text
    /// and space in the first, Colour and Shape in the second. The preview is measured as it
    /// will be drawn there (taller in a narrow column).
    pub fn wide(&mut self, p: &mut Painter, body: Rect) -> bool {
        let cw = ((body.w - COLUMN_GAP) / 2.0).floor();
        let hs: Vec<f32> = (0..4).map(|i| self.height(p, i, cw.max(1.0))).collect();
        let left = HEADING_H + preview_h(cw) + GAP + HEADING_H + PRESET_H + GAP + hs[2] + GAP + hs[3];
        let right = hs[0] + GAP + hs[1];
        body.w >= WIDE && left.max(right) <= body.h
    }

    /// Draws form `i` where `r` says; the height its groups take.
    fn form(&mut self, p: &mut Painter, pal: &Palette, i: usize, r: Rect, caret_on: bool) -> f32 {
        let h = self.height(p, i, r.w);
        if self.forms[i].form.popup_open() {
            self.late = Some((i, r));
        } else {
            self.forms[i].form.draw(p, pal, r, caret_on);
        }
        self.shown.push((i, Rect::new(r.x, r.y, r.w, h.min(r.h))));
        h
    }

    /// A heading, as the form draws its own, with a line after it.
    fn heading(p: &mut Painter, pal: &Palette, r: Rect, title: &str, note: &str) {
        p.text(Face::Semibold, 14.0, r.x, r.y + 9.5, title, pal.text, r.w);
        if !note.is_empty() {
            let at = p.measure(Face::Semibold, 14.0, title) + 10.0;
            p.text(Face::Ui, 11.5, r.x + at, r.y + 10.0, note, pal.faint, (r.w - at).max(0.0));
        }
    }

    /// The preview: the page's own controls drawn as they are now. Returns the height used.
    fn preview(&mut self, p: &mut Painter, pal: &Palette, ink: &Ink, r: Rect, icon_face: bool, caret_on: bool) -> f32 {
        Self::heading(p, pal, r, "Preview", "each pick shows at once on the whole window");
        let narrow = r.w < NARROW;
        let card = Rect::new(r.x, r.y + HEADING_H, r.w, preview_h(r.w));
        p.frame(card, 8.0, ink.card, pal.line);
        let x = card.x + 14.0;
        let mut y = card.y + 14.0;
        let right_w = 250.0f32.min(card.w - 28.0);
        let left_w = if narrow { card.w - 28.0 } else { (card.w - 28.0 - right_w - 18.0).max(120.0) };
        // the folder, its name and its size
        let ic = Rect::new(x, y, 16.0, 20.0);
        if icon_face {
            p.system_icon('\u{E8B7}', 16.0, ic, pal.folder);
        } else {
            p.icon(glyph::FOLDER, 16.0, ic.cx(), ic.cy(), pal.folder);
        }
        p.text(Face::Semibold, 14.0, x + 24.0, y + 10.0, "Downloads", ink.text0, left_w);
        let name_w = p.measure(Face::Semibold, 14.0, "Downloads");
        p.text(Face::Ui, 14.0, x + 24.0 + name_w + 10.0, y + 10.0, "12.4 GB", ink.accent_text, left_w);
        y += 31.0;
        // how an explanation reads
        for line in wrap(p, Face::Ui, 12.0, left_w, "Installers you ran once. This is how an explanation reads.") {
            p.text(Face::Ui, 12.0, x, y + 7.0, &line, pal.faint, left_w);
            y += 16.0;
        }
        y += 6.0;
        // the chips
        let mut cx = x;
        for (label, on) in [("Folders", false), ("Files", true), ("Caches", false)] {
            let chip = Chip::new(label);
            let w = chip.width(p);
            let r = Rect::new(cx, y, w, chip::HEIGHT);
            if on {
                p.rbox(r, r.h / 2.0, ink.wash);
            }
            chip::draw(p, pal, r, &chip, ChoiceLook::default());
            if on {
                p.outline(r, r.h / 2.0, pal.accent);
            }
            cx = r.right() + 6.0;
        }
        y += chip::HEIGHT + 9.0;
        // the four risks and their words
        let marks = ink.risks;
        let mut dx = x;
        for c in marks {
            p.rbox(Rect::new(dx, y + 3.0, 9.0, 9.0), 4.5, c);
            dx += 18.0;
        }
        p.text(Face::Ui, 12.0, dx + 2.0, y + 7.5, "Safe, slow, yours, never", pal.faint, (left_w - (dx - x) - 2.0).max(0.0));
        // the right-hand controls
        let (rx, mut ry) = if narrow { (x, y + 28.0) } else { (card.right() - 14.0 - right_w, card.y + 14.0) };
        let scan = Rect::new(rx, ry, button::width(p, "Scan", Kind::Primary), 28.0);
        button::draw(p, pal, scan, "Scan", Kind::Primary, button::Look::default());
        let cancel = Rect::new(scan.right() + 6.0, ry, button::width(p, "Cancel", Kind::Secondary), 28.0);
        button::draw(p, pal, cancel, "Cancel", Kind::Secondary, button::Look::default());
        let keep = Rect::new(cancel.right() + 8.0, ry, (rx + right_w - cancel.right() - 8.0).max(0.0), 28.0);
        checkbox::draw(p, pal, keep, "Keep a copy", TickState::Checked, ChoiceLook::default());
        ry += 36.0;
        // a bar, 62 % full, washed so the figure on it reads
        let bar = Rect::new(rx, ry, right_w, 20.0);
        p.rbox(bar, 3.0, pal.line);
        p.rbox_a(Rect::new(bar.x, bar.y, (bar.w * 0.62).round(), bar.h), 3.0, pal.accent, 0.45);
        let figure = p.measure(Face::Ui, 12.0, "62.0 %");
        p.text(Face::Ui, 12.0, bar.right() - 6.0 - figure, bar.cy(), "62.0 %", ink.text0, 60.0);
        ry += 28.0;
        // a field
        let field = Rect::new(rx, ry, right_w, 26.0);
        let look = field::Look { focused: false, high_contrast: false, ..field::Look::default() };
        field::draw(p, pal, field, &mut self.field, look, caret_on && false);
        ry += 33.0;
        // a selected row
        let row = Rect::new(rx, ry, right_w, 24.0);
        p.rbox(row, 3.0, pal.on);
        p.text(Face::Ui, 12.0, row.x + 10.0, row.cy(), "Selected row", ink.text0, row.w - 20.0);
        HEADING_H + card.h
    }

    /// The presets as pictures, and the three buttons under them. Returns the height used.
    fn presets(&mut self, p: &mut Painter, pal: &Palette, ink: &Ink, d: &Draft, r: Rect, pointer: Pointer) -> f32 {
        Self::heading(p, pal, r, "Preset", "sets every option; the looks not drawn yet are kept in it");
        let card = Rect::new(r.x, r.y + HEADING_H, r.w, PRESET_H);
        p.frame(card, 8.0, ink.card, pal.line);
        let current = d.preset();
        let inner = Rect::new(card.x + 14.0, card.y + 12.0, card.w - 28.0, 54.0);
        let each = (inner.w - 8.0 * (PRESETS.len() as f32 - 1.0)) / PRESETS.len() as f32;
        for (i, name) in PRESETS.iter().enumerate() {
            let (ground, accent, dark_lines) = picture(d, i, pal.dark);
            let b = Rect::new(inner.x + i as f32 * (each + 8.0), inner.y, each, inner.h);
            self.hits.push((Rect::new(b.x, b.y, b.w, b.h + 5.0 + 16.0), ThemeHit::Preset(i)));
            let on = i == current;
            p.rbox(b, 6.0, ground);
            if on {
                p.outline(b, 6.0, pal.accent);
                p.outline(b.inset(1.0), 5.0, pal.accent);
            } else {
                let hot = pointer.hover == Some(ThemeHit::Preset(i));
                p.outline(b, 6.0, if hot { pal.accent } else { pal.popup_line });
            }
            let line = if dark_lines { rgb(0x3A3A3A) } else { rgb(0xE8E8E8) };
            p.rbox_a(Rect::new(b.x + 8.0, b.y + 8.0, b.w * 0.5 - 8.0, 5.0), 2.0, line, 0.8);
            p.rbox_a(Rect::new(b.x + 8.0, b.y + 18.0, b.w * 0.85 - 8.0, 5.0), 2.0, line, 0.35);
            p.rbox(Rect::new(b.x + 8.0, b.bottom() - 8.0 - 9.0, b.w * 0.38, 9.0), 3.0, accent);
            let label = Rect::new(b.x, b.bottom() + 5.0, b.w, 16.0);
            let face = if on { Face::Semibold } else { Face::Ui };
            let w = p.measure(face, 12.0, name).min(label.w);
            p.text(face, 12.0, label.cx() - w / 2.0, label.cy(), name, if on { ink.text0 } else { pal.muted }, label.w);
        }
        // Copy theme, Paste theme and the custom accent (Back to Sprawl's own is the page's reset)
        let y = inner.bottom() + 5.0 + 16.0 + 10.0;
        let mut x = inner.x;
        let look = |h: ThemeHit| button::Look { hovered: pointer.hover == Some(h), pressed: pointer.pressed == Some(h) && pointer.hover == Some(h), ..button::Look::default() };
        for (label, h) in [("Copy theme", ThemeHit::Copy), ("Paste theme", ThemeHit::Paste)] {
            let r = Rect::new(x, y, button::width(p, label, Kind::Secondary), 28.0);
            button::draw(p, pal, r, label, Kind::Secondary, look(h));
            self.hits.push((r, h));
            x = r.right() + 6.0;
        }
        // the custom accent: any colour of the Windows colour dialog; its colour in the words when they fit
        let room = inner.right() - x;
        let caption = match d.picks().custom_accent() {
            Some(rgb) => {
                let long = format!("Edit custom colour (#{rgb:06X})\u{2026}");
                if button::width(p, &long, Kind::Secondary) <= room { long } else { "Edit custom colour\u{2026}".to_string() }
            }
            None => "Choose custom colour\u{2026}".to_string(),
        };
        let r = Rect::new(x, y, button::width(p, &caption, Kind::Secondary).min(room), 28.0);
        button::draw(p, pal, r, &caption, Kind::Secondary, look(ThemeHit::Colour));
        self.hits.push((r, ThemeHit::Colour));
        HEADING_H + card.h
    }
}
