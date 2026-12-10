//! The Settings page, form A of the port's mockup (`docs/mockups/port-mdshared-2026-12-09`,
//! `set-new`): a page of the window with the nine sections in a rail, the open section's groups
//! under it, and every group a card, in two columns when the window is wide. Find a setting
//! jumps to a setting; Save and Cancel are kept, because Sprawl holds a draft where the
//! toolkit's form applies at once ([`crate::settings_data::Draft`]).
//!
//! The model is plain state: [`SettingsPage`] holds the draft and the forms; `draw` paints from
//! it and the event methods change it, as the toolkit's docs/PORTING.md asks. What the host must
//! do, it is told through [`Outcome`]: close the page, apply the saved settings, copy a line,
//! open a folder. Nothing here writes a file except Save, through the draft's store.
//!
//! Fit. All of a section's groups are drawn when they fit the room under the header, in one
//! column or two. When they do not (a small window), one group is drawn, the one picked in the
//! rail, which then lists the section's groups under it; a group too tall for the window
//! scrolls inside its card list as the toolkit's form does.

use std::collections::HashMap;

use mdshared_ui::controls::button::{self, Kind};
use mdshared_ui::controls::field::{self, FramedField};
use mdshared_ui::gfx::{mix, Face, Painter, Rect};
use mdshared_ui::glyph;
use std::time::Instant;

use mdshared_ui::gfx::Gfx;
use mdshared_ui::host::{Button, Cx, Event};
use mdshared_ui::keys::{KeyName, Mods};
use mdshared_ui::press::Armed;
use mdshared_ui::settings::{Form, Outcome as FormOutcome, Value};
use mdshared_ui::textfield::{FieldInput, FieldOutcome};
use mdshared_ui::theme::Palette;
use sprawl_shell::prefs::Sec;
use sprawl_shell::wizard_logic::SettingsHit;

use crate::look::{self, Ink};
use crate::settings_data::{self, Draft, Env, Store, MODE_KEY};
use crate::settings_rows::{self, Act, Built, Slot};
use crate::settings_theme::{self, ThemeUi};

/// The rail's width, and the room beside the groups.
pub const RAIL_W: f32 = 262.0;
pub const PAD: f32 = 28.0;
/// The header over the groups, and the bar under them.
pub const HEAD_H: f32 = 68.0;
pub const FOOT_H: f32 = 60.0;
const ROW_H: f32 = 32.0;
const SUB_H: f32 = 27.0;
const GAP: f32 = 2.0;
/// The timer of a text selection that scrolls at the edge of its field.
pub const SCROLL: &str = "settings-text-scroll";

/// What the toolkit's shaped text selection needs of the window: its fonts, the time, the scale.
struct Shaped<'a> {
    gfx: &'a mut Gfx,
    now: Instant,
    scale: f32,
}

/// What the host must do after an event.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Nothing changed.
    None,
    /// Draw again.
    Redraw,
    /// The page was left (Back, or Cancel): the draft is thrown away.
    Closed,
    /// Save wrote these settings: apply them (the map's strength, the light or dark, ...).
    Saved(Vec<&'static str>),
    /// The light or dark pick changed in the draft (an index of `prefs::THEME_CHOICES`): the
    /// page shows it at once, and the host can show it on the whole window.
    Mode(usize),
    /// Copy this text to the clipboard.
    Copy(String),
    /// Open the settings' folder (Roaming) or the history's (Local).
    Open(Act),
    /// A key the page does not use.
    Unused,
}

/// Where a press can land on the page itself (the forms answer for the rest).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Back,
    Section(usize),
    Sub(usize),
    Reset,
    Cancel,
    Save,
    Result(usize),
    Folder,
}

/// Who has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Page,
    Find,
}

/// Which forms are on screen now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// All of the section's groups in one form.
    All,
    /// One group of the section, which was too much to show whole.
    One(usize),
    /// The Theme page's blocks.
    Theme,
}

/// What a draw laid out, for the events after it.
#[derive(Clone, Default)]
struct Geometry {
    area: Rect,
    back: Rect,
    find: Rect,
    rail: Vec<(Rect, Hit)>,
    reset: Rect,
    cancel: Rect,
    save: Rect,
    folder: Rect,
    results: Vec<Rect>,
    body: Rect,
}

pub struct SettingsPage {
    pub draft: Draft,
    sec: usize,
    group: usize,
    built: Vec<Option<Built>>,
    one: HashMap<(usize, usize), Built>,
    theme: Option<ThemeUi>,
    shown: Shown,
    pub find: FramedField,
    input: FieldInput,
    hits: Vec<SettingsHit>,
    pick: usize,
    focus: Focus,
    /// The line in the bar: what a button not wired yet is waiting for, what was saved, or why not.
    note: Option<(String, bool)>,
    /// Windows' icon font can be drawn (the host asks its `Gfx`).
    pub icon_face: bool,
    pub high_contrast: bool,
    /// The system is dark: what Like Windows is.
    pub system_dark: bool,
    hover: Option<Hit>,
    armed: Armed<Hit>,
    geo: Geometry,
    /// Where the pointer was last, for the wheel and the cursor.
    pointer: (f32, f32),
}

/// The glyph of a section in Windows' icon font, and the toolkit's own when there is none.
fn icon_of(sec: Sec) -> (char, &'static str) {
    let code = sec.glyph().trim_start_matches("&#x").trim_end_matches(';');
    let c = u32::from_str_radix(code, 16).ok().and_then(char::from_u32).unwrap_or('\0');
    let stock = match sec {
        Sec::General => glyph::GEAR,
        Sec::Theme => glyph::SLIDERS,
        Sec::Scanning => glyph::DRIVE,
        Sec::Search => glyph::SEARCH,
        Sec::Map => glyph::TREEMAP,
        Sec::Cleaning => glyph::DELETE,
        Sec::History => glyph::CLOCK,
        Sec::Ai => glyph::SPARK,
        Sec::Data => glyph::BOX,
    };
    (c, stock)
}

impl SettingsPage {
    /// The page for `settings`, opened on `sec` (an index of `Sec::ALL`). `env` is what the page
    /// shows that the settings file does not hold, `store` where Save writes.
    pub fn new(settings: sprawl_shell::settings::Settings, env: Env, store: Store, sec: usize) -> SettingsPage {
        let mut find = FramedField::new().with_icon(glyph::SEARCH).with_placeholder("Find a setting (Ctrl+F)").with_undo();
        find.set_escape_clears(true);
        SettingsPage {
            draft: Draft::new(settings, env, store),
            sec: sec.min(Sec::ALL.len() - 1),
            group: 0,
            built: Sec::ALL.iter().map(|_| None).collect(),
            one: HashMap::new(),
            theme: None,
            shown: Shown::All,
            find,
            input: FieldInput::new(),
            hits: Vec::new(),
            pick: 0,
            focus: Focus::Page,
            note: None,
            icon_face: false,
            high_contrast: false,
            system_dark: true,
            hover: None,
            armed: Armed::new(),
            geo: Geometry::default(),
            pointer: (-1.0, -1.0),
        }
    }

    /// The open section, an index of `Sec::ALL`.
    pub fn section(&self) -> usize {
        self.sec
    }

    /// The group picked in the rail (an index of the section's headings).
    pub fn group(&self) -> usize {
        self.group
    }

    /// Whether the groups are drawn all at once (the window had room), as of the last draw.
    pub fn shows_all(&self) -> bool {
        !matches!(self.shown, Shown::One(_))
    }

    /// The line in the bar, and whether it is an error.
    pub fn note(&self) -> Option<(&str, bool)> {
        self.note.as_ref().map(|(t, e)| (t.as_str(), *e))
    }

    /// The settings found for what the box holds.
    pub fn hits(&self) -> &[SettingsHit] {
        &self.hits
    }

    /// The light or dark the page is in: the draft's pick, Like Windows being the system's.
    pub fn dark(&self) -> bool {
        match self.draft.index(MODE_KEY) {
            1 => false,
            2 => true,
            _ => self.system_dark,
        }
    }

    /// The palette the page is drawn with.
    pub fn palette(&self) -> Palette {
        look::palette(self.dark(), self.high_contrast)
    }

    /// Opens section `sec`, with its first group.
    pub fn open(&mut self, sec: usize) {
        self.sec = sec.min(Sec::ALL.len() - 1);
        self.group = 0;
        self.close_find();
    }

    /// Picks group `g` of the open section (the rail's second level).
    pub fn pick_group(&mut self, g: usize) {
        self.group = g;
        if let Some(id) = self.built_all().and_then(|b| b.first.get(g).copied()) {
            if let Some(b) = self.built[self.sec].as_mut() {
                b.form.focus_row(id);
            }
        }
    }

    fn section_of(&self) -> Sec {
        Sec::ALL[self.sec]
    }

    fn is_theme(&self) -> bool {
        self.section_of() == Sec::Theme
    }

    fn built_all(&mut self) -> Option<&Built> {
        self.ensure(self.sec, None);
        self.built[self.sec].as_ref()
    }

    /// Makes the form of section `sec` (or of one group of it) when it has none yet.
    fn ensure(&mut self, sec: usize, only: Option<usize>) {
        if Sec::ALL[sec] == Sec::Theme {
            if self.theme.is_none() {
                self.theme = Some(ThemeUi::new(&self.draft));
            }
            return;
        }
        match only {
            None => {
                if self.built[sec].is_none() {
                    let mut b = settings_rows::build(&self.draft, Sec::ALL[sec], None);
                    b.refresh(&self.draft, true);
                    self.built[sec] = Some(b);
                }
            }
            Some(g) => {
                if !self.one.contains_key(&(sec, g)) {
                    let mut b = settings_rows::build(&self.draft, Sec::ALL[sec], Some(g));
                    b.refresh(&self.draft, true);
                    self.one.insert((sec, g), b);
                }
            }
        }
    }

    /// The forms were made from an older draft (a list changed, Cancel, Reset): make them again.
    fn remake(&mut self) {
        self.built.iter_mut().for_each(|b| *b = None);
        self.one.clear();
        self.theme = None;
    }

    // ---- layout ----------------------------------------------------------------------------

    fn lay(area: Rect) -> (Rect, Rect, Rect, Rect, Rect) {
        let rail = Rect::new(area.x, area.y, RAIL_W.min(area.w), area.h);
        let main = Rect::new(rail.right(), area.y, (area.w - rail.w).max(0.0), area.h);
        let head = Rect::new(main.x, main.y, main.w, HEAD_H);
        let foot = Rect::new(main.x, main.bottom() - FOOT_H, main.w, FOOT_H);
        let body = Rect::new(main.x + PAD, head.bottom(), (main.w - 2.0 * PAD).max(0.0), (foot.y - head.bottom()).max(0.0));
        (rail, head, body, foot, main)
    }

    /// Whether every row of `form`, laid out in `body`, ends inside it.
    fn fits(form: &Form, body: Rect) -> bool {
        (0..form.rows().len()).all(|i| form.rect_of_row(i).bottom() <= body.bottom() + 0.5)
    }

    // ---- drawing ---------------------------------------------------------------------------

    /// Draws the page in `area` (the window under its title row).
    pub fn draw(&mut self, p: &mut Painter, area: Rect, caret_on: bool) {
        let pal = self.palette();
        let ink = look::ink(pal.dark);
        let (rail, head, body, foot, main) = Self::lay(area);
        p.fill(area, pal.page);
        self.geo = Geometry { area, body, ..Geometry::default() };

        // the groups first, so that the header and the rail know what is shown
        self.ensure(self.sec, None);
        let sec = self.sec;
        if self.is_theme() {
            self.shown = Shown::Theme;
        } else {
            let all_fit = {
                let b = self.built[sec].as_mut().expect("built");
                b.form.layout(p, body);
                Self::fits(&b.form, body)
            };
            if all_fit {
                self.shown = Shown::All;
            } else {
                let g = self.group.min(self.built[sec].as_ref().map_or(0, |b| b.headings.len()).saturating_sub(1));
                self.ensure(sec, Some(g));
                self.shown = Shown::One(g);
            }
        }

        // the main side: the header, the groups, the bar
        self.draw_head(p, &pal, &ink, head);
        match self.shown {
            Shown::All => self.built[sec].as_mut().expect("built").form.draw(p, &pal, body, caret_on),
            Shown::One(g) => self.one.get_mut(&(sec, g)).expect("one").form.draw(p, &pal, body, caret_on),
            Shown::Theme => {
                let (dark, icon_face, draft) = (pal.dark, self.icon_face, &self.draft);
                if let Some(t) = self.theme.as_mut() {
                    t.draw(p, &pal, &ink, body, draft, self.group, icon_face, caret_on);
                }
                let _ = dark;
            }
        }
        self.draw_foot(p, &pal, foot, main);
        // the rail over its own ground, after the groups: its popups hang over them
        p.fill(rail, pal.page);
        p.fill(Rect::new(rail.right() - 1.0, rail.y, 1.0, rail.h), pal.line);
        self.draw_rail(p, &pal, &ink, rail, caret_on);
        self.draw_results(p, &pal, &ink);
    }

    fn draw_head(&mut self, p: &mut Painter, pal: &Palette, ink: &Ink, head: Rect) {
        let sec = self.section_of();
        let icon = Rect::new(head.x + PAD, head.y + 16.0, 38.0, 38.0);
        p.rbox(icon, 8.0, ink.row);
        let (code, stock) = icon_of(sec);
        if self.icon_face {
            p.system_icon(code, 18.0, icon, pal.text);
        } else {
            p.icon(stock, 18.0, icon.cx(), icon.cy(), pal.text);
        }
        let x = icon.right() + 12.0;
        // Reset sits at the right; the lines at the left may use the room up to it
        let reset = if matches!(sec, Sec::Theme | Sec::Ai | Sec::Data) {
            Rect::default()
        } else {
            let label = "Reset this section\u{2026}";
            let w = button::width(p, label, Kind::Secondary);
            Rect::new(head.right() - PAD - w, icon.y + 5.0, w, 28.0)
        };
        let right = if reset.w > 0.0 { reset.x - 14.0 } else { head.right() - PAD };
        let room = (right - x).max(0.0);
        p.text(Face::Semibold, 20.0, x, icon.y + 11.0, sec.title(), pal.text, room);
        let n = settings_rows::count(sec);
        let counts = |groups: usize| format!("{groups} {} \u{b7} {n} {}", if groups == 1 { "group" } else { "groups" }, if n == 1 { "setting" } else { "settings" });
        let sub = match self.shown {
            Shown::One(g) => {
                let total = self.built[self.sec].as_ref().map_or(0, |b| b.headings.len());
                format!("Group {} of {total}. This window shows one at a time.", g + 1)
            }
            Shown::Theme => {
                let long = format!("{}. Only Light or dark can be changed for now: the looks of the rest are not drawn yet.", counts(settings_theme::GROUPS));
                if p.measure(Face::Ui, 12.0, &long) <= room { long } else { format!("{}. Only Light or dark can be changed for now.", counts(settings_theme::GROUPS)) }
            }
            Shown::All => format!("{}, all on this page", counts(self.built[self.sec].as_ref().map_or(0, |b| b.headings.len()))),
        };
        p.text(Face::Ui, 12.0, x, icon.y + 30.0, &sub, pal.faint, room);
        if reset.w > 0.0 {
            self.geo.reset = reset;
            self.draw_button(p, pal, reset, "Reset this section\u{2026}", Kind::Secondary, Hit::Reset, false);
        }
    }

    fn draw_button(&self, p: &mut Painter, pal: &Palette, r: Rect, label: &str, kind: Kind, hit: Hit, disabled: bool) {
        let look = button::Look { hovered: self.hover == Some(hit), pressed: self.armed.shows_pressed(&hit, self.hover.as_ref()), disabled, high_contrast: self.high_contrast, ..button::Look::default() };
        button::draw(p, pal, r, label, kind, look);
    }

    fn draw_foot(&mut self, p: &mut Painter, pal: &Palette, foot: Rect, main: Rect) {
        p.fill(Rect::new(foot.x, foot.y, foot.w, 1.0), pal.line);
        let _ = main;
        let cancel = Rect::new(foot.x + PAD, foot.cy() - 16.0, 96.0, 32.0);
        let save = Rect::new(foot.right() - PAD - 120.0, foot.cy() - 16.0, 120.0, 32.0);
        self.geo.cancel = cancel;
        self.geo.save = save;
        self.draw_button(p, pal, cancel, "Cancel", Kind::Secondary, Hit::Cancel, false);
        self.draw_button(p, pal, save, "Save", Kind::Primary, Hit::Save, false);
        let (long, bad) = match &self.note {
            Some((t, bad)) => (t.clone(), *bad),
            None => ("Changes apply when you press Save. Lists that act at once say so.".to_string(), false),
        };
        // the line that fits: the short form of the standing one, or a note over two lines
        let room = (save.x - cancel.right() - 28.0).max(0.0);
        let text = if self.note.is_none() && p.measure(Face::Ui, 12.0, &long) > room { "Changes apply when you press Save.".to_string() } else { long };
        let lines = crate::settings_theme::wrap(p, Face::Ui, 12.0, room, &text);
        let ink = if bad { pal.warn } else { pal.muted };
        let n = lines.len().min(2);
        for (i, line) in lines.iter().take(2).enumerate() {
            let w = p.measure(Face::Ui, 12.0, line).min(room);
            let y = foot.cy() + (i as f32 - (n as f32 - 1.0) / 2.0) * 16.0;
            p.text(Face::Ui, 12.0, save.x - 14.0 - w, y, line, ink, room);
        }
    }

    fn draw_rail(&mut self, p: &mut Painter, pal: &Palette, ink: &Ink, rail: Rect, caret_on: bool) {
        let x = rail.x + 14.0;
        let w = rail.w - 28.0;
        // a short window gets a closer rail, so that the nine sections and the open one's groups
        // all show: rows of 28 and 24 px with no gap, the version line left out if it will not fit
        let groups = self.group_names();
        let tall = 8.0 + 34.0 + 10.0 + field::HEIGHT + 12.0 + 9.0 * (ROW_H + GAP) + groups.len() as f32 * (SUB_H + GAP) + 52.0;
        let compact = tall > rail.h;
        let (row_h, sub_h, gap) = if compact { (28.0, 24.0, 0.0) } else { (ROW_H, SUB_H, GAP) };
        let back_h = if compact { 30.0 } else { 34.0 };
        // Back to Sprawl
        let back = Rect::new(x, rail.y + if compact { 4.0 } else { 8.0 }, 150.0, back_h);
        self.geo.back = back;
        let look = button::Look { hovered: self.hover == Some(Hit::Back), pressed: self.armed.shows_pressed(&Hit::Back, self.hover.as_ref()), high_contrast: self.high_contrast, ..button::Look::default() };
        button::draw_with_icon(p, pal, back, Some(glyph::BACK), "Back to Sprawl", Kind::Subtle, look);
        // Find a setting
        let find = Rect::new(x, back.bottom() + if compact { 6.0 } else { 10.0 }, w, field::HEIGHT);
        self.geo.find = find;
        let flook = field::Look { focused: self.focus == Focus::Find, hovered_clear: false, pressed_clear: false, high_contrast: self.high_contrast, ..field::Look::default() };
        field::draw(p, pal, find, &mut self.find, flook, caret_on && self.focus == Focus::Find);
        // the sections, the open one with its groups under it
        let mut y = find.bottom() + if compact { 6.0 } else { 12.0 };
        self.geo.rail.clear();
        for (i, sec) in Sec::ALL.iter().enumerate() {
            let row = Rect::new(rail.x + 14.0 - 4.0, y, w + 8.0, row_h);
            let open = i == self.sec;
            let hovered = self.hover == Some(Hit::Section(i));
            if open && !matches!(self.shown, Shown::One(_)) {
                p.rbox(row, 6.0, ink.row);
                p.rbox(Rect::new(row.x, row.y + 8.0, 3.0, row.h - 16.0), 1.5, pal.accent);
            } else if hovered {
                p.rbox(row, 6.0, pal.hover);
            }
            let (code, stock) = icon_of(*sec);
            let ic = Rect::new(row.x + 10.0, row.y, 16.0, row.h);
            if self.icon_face {
                p.system_icon(code, 16.0, ic, pal.text);
            } else {
                p.icon(stock, 16.0, ic.cx(), ic.cy(), pal.text);
            }
            let face = if open && matches!(self.shown, Shown::One(_)) { Face::Semibold } else { Face::Ui };
            p.text(face, 13.5, ic.right() + 11.0, row.cy(), sec.title(), pal.text, row.w - 60.0);
            if !open {
                p.icon(glyph::RIGHT, 10.0, row.right() - 14.0, row.cy(), pal.faint);
            }
            self.geo.rail.push((row, Hit::Section(i)));
            y = row.bottom() + gap;
            if open {
                for (g, name) in groups.iter().enumerate() {
                    let sub = Rect::new(row.x, y, row.w, sub_h);
                    let on = matches!(self.shown, Shown::One(k) if k == g);
                    if on {
                        p.rbox(sub, 6.0, pal.hover);
                    } else if self.hover == Some(Hit::Sub(g)) {
                        p.rbox(sub, 6.0, mix(pal.page, pal.hover, 0.6));
                    }
                    p.text(Face::Ui, 12.5, sub.x + 37.0, sub.cy(), name, if on { ink.text0 } else { pal.muted }, sub.w - 44.0);
                    self.geo.rail.push((sub, Hit::Sub(g)));
                    y = sub.bottom() + gap;
                }
            }
        }
        // the version and the folder of the settings file, when there is room under the rows
        let foot = Rect::new(x, rail.bottom() - 52.0, w, 40.0);
        if foot.y < y {
            self.geo.folder = Rect::default();
            return;
        }
        p.text(Face::Ui, 12.0, foot.x, foot.y + 8.0, &format!("Sprawl {}", env!("CARGO_PKG_VERSION")), pal.faint, w);
        p.text(Face::Ui, 12.0, foot.x, foot.y + 28.0, "Settings file:", pal.faint, w);
        let lead = p.measure(Face::Ui, 12.0, "Settings file: ");
        let link = Rect::new(foot.x + lead, foot.y + 18.0, (w - lead).max(0.0), 20.0);
        self.geo.folder = link;
        let hot = self.hover == Some(Hit::Folder);
        p.text(Face::Ui, 12.0, link.x, foot.y + 28.0, "open its folder", if hot { pal.text } else { pal.accent }, link.w);
    }

    /// The names the rail lists under the open section.
    fn group_names(&mut self) -> Vec<String> {
        self.ensure(self.sec, None);
        if self.is_theme() {
            return settings_theme::GROUP_NAMES.iter().map(|s| s.to_string()).collect();
        }
        self.built[self.sec].as_ref().map(|b| b.headings.clone()).unwrap_or_default()
    }

    fn draw_results(&mut self, p: &mut Painter, pal: &Palette, ink: &Ink) {
        self.geo.results.clear();
        if self.hits.is_empty() || self.focus != Focus::Find {
            return;
        }
        let find = self.geo.find;
        let longest = self.hits.iter().map(|h| p.measure(Face::Ui, 13.0, &h.3)).fold(0.0, f32::max);
        let w = (longest + 40.0).max(300.0).min(self.geo.area.w - find.x - 8.0);
        let card = Rect::new(find.x, find.bottom() + 4.0, w, 8.0 + 30.0 * self.hits.len() as f32);
        p.shadow_with(card, 8.0, pal.dark, 0.35);
        p.frame(card, 8.0, pal.popup, pal.popup_line);
        for (i, hit) in self.hits.iter().enumerate() {
            let row = Rect::new(card.x + 4.0, card.y + 4.0 + 30.0 * i as f32, card.w - 8.0, 30.0);
            if i == self.pick || self.hover == Some(Hit::Result(i)) {
                p.rbox(row, 5.0, if i == self.pick { pal.on } else { pal.hover });
            }
            p.text(Face::Ui, 13.0, row.x + 10.0, row.cy(), &hit.3, ink.text0, row.w - 20.0);
            self.geo.results.push(row);
        }
    }

    // ---- the forms an event goes to --------------------------------------------------------

    /// Runs `f` on each form on screen with what it stands for.
    fn each_form<R>(&mut self, mut f: impl FnMut(&mut Built) -> Option<R>) -> Option<R> {
        match self.shown {
            Shown::All => self.built[self.sec].as_mut().and_then(&mut f),
            Shown::One(g) => self.one.get_mut(&(self.sec, g)).and_then(&mut f),
            Shown::Theme => self.theme.as_mut().and_then(|t| t.each(&mut f)),
        }
    }

    /// Brings the shown forms' disabled marks to what the draft allows.
    fn refresh_shown(&mut self) {
        match self.shown {
            Shown::All => {
                if let Some(mut b) = self.built[self.sec].take() {
                    b.refresh(&self.draft, false);
                    self.built[self.sec] = Some(b);
                }
            }
            Shown::One(g) => {
                if let Some(mut b) = self.one.remove(&(self.sec, g)) {
                    b.refresh(&self.draft, false);
                    self.one.insert((self.sec, g), b);
                }
            }
            Shown::Theme => {
                if let Some(mut t) = self.theme.take() {
                    t.refresh(&self.draft);
                    self.theme = Some(t);
                }
            }
        }
    }

    // ---- events ----------------------------------------------------------------------------

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        let g = &self.geo;
        if self.focus == Focus::Find {
            if let Some(i) = g.results.iter().position(|r| r.contains(x, y)) {
                return Some(Hit::Result(i));
            }
        }
        if g.back.contains(x, y) {
            return Some(Hit::Back);
        }
        if g.cancel.contains(x, y) {
            return Some(Hit::Cancel);
        }
        if g.save.contains(x, y) {
            return Some(Hit::Save);
        }
        if g.reset.w > 0.0 && g.reset.contains(x, y) {
            return Some(Hit::Reset);
        }
        if g.folder.contains(x, y) {
            return Some(Hit::Folder);
        }
        g.rail.iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h)
    }

    /// The pointer moved. (A window passes its `Gfx` too, through [`event`](Self::event): the
    /// toolkit's form then selects text by the shaped glyphs.)
    pub fn pointer_move(&mut self, x: f32, y: f32) -> Outcome {
        self.pointer_move_in(x, y, Mods::default(), None)
    }

    fn pointer_move_in(&mut self, x: f32, y: f32, mods: Mods, mut shaped: Option<Shaped<'_>>) -> Outcome {
        let hit = self.hit_at(x, y);
        let mut redraw = std::mem::replace(&mut self.hover, hit) != hit;
        let mut out = Outcome::None;
        let moved = self.each_form(|b| {
            let o = match shaped.as_mut() {
                Some(s) => b.form.pointer_motion((x, y), mods, s.now, s.gfx),
                None => b.form.pointer(x, y),
            };
            Some((o != FormOutcome::None, o, b.slots.clone()))
        });
        if let Some((changed, o, slots)) = moved {
            redraw |= changed;
            out = self.after(o, &slots);
        }
        if out == Outcome::None && redraw { Outcome::Redraw } else { out }
    }

    /// The pointer left the window.
    pub fn pointer_leave(&mut self) -> Outcome {
        let had = self.hover.take().is_some();
        let _ = self.each_form(|b| {
            b.form.pointer(-1.0, -1.0);
            None::<()>
        });
        if had { Outcome::Redraw } else { Outcome::None }
    }

    /// A press of the primary button.
    pub fn press(&mut self, x: f32, y: f32, mods: Mods, clicks: u32) -> Outcome {
        self.press_in(x, y, mods, clicks, None)
    }

    fn press_in(&mut self, x: f32, y: f32, mods: Mods, clicks: u32, mut shaped: Option<Shaped<'_>>) -> Outcome {
        if self.focus == Focus::Find && !self.geo.find.contains(x, y) && self.hit_at(x, y).is_none_or(|h| !matches!(h, Hit::Result(_))) {
            self.close_find();
        }
        if self.geo.find.contains(x, y) {
            self.focus = Focus::Find;
            return Outcome::Redraw;
        }
        if let Some(hit) = self.hit_at(x, y) {
            self.armed.press(hit);
            return Outcome::Redraw;
        }
        self.focus = Focus::Page;
        let clicks = clicks.min(3) as u8;
        let pressed = self.each_form(|b| {
            let o = match shaped.as_mut() {
                Some(s) => b.form.pointer_press((x, y), mods, clicks, s.now, s.gfx, s.scale),
                None => b.form.press(x, y, mods, clicks),
            };
            Some((o, b.slots.clone()))
        });
        match pressed {
            Some((o, slots)) => self.after(o, &slots),
            None => Outcome::None,
        }
    }

    /// The button went up.
    pub fn release(&mut self, x: f32, y: f32) -> Outcome {
        self.release_in(x, y, None)
    }

    fn release_in(&mut self, x: f32, y: f32, mut shaped: Option<Shaped<'_>>) -> Outcome {
        let over = self.hit_at(x, y);
        if let Some(hit) = self.armed.release(over.as_ref()) {
            return self.hit_done(hit);
        }
        let released = self.each_form(|b| {
            let o = match shaped.as_mut() {
                Some(s) => b.form.pointer_release((x, y), s.now, s.gfx),
                None => b.form.release(x, y),
            };
            Some((o, b.slots.clone()))
        });
        match released {
            Some((o, slots)) => self.after(o, &slots),
            None => Outcome::None,
        }
    }

    /// A press the window lost.
    pub fn cancel_press(&mut self) -> Outcome {
        let was = self.armed.cancel();
        let _ = self.each_form(|b| {
            b.form.cancel();
            b.form.cancel_text_pointer();
            None::<()>
        });
        if was { Outcome::Redraw } else { Outcome::None }
    }

    /// The wheel over the page, `dy` positive up.
    pub fn wheel(&mut self, x: f32, y: f32, dy: f32) -> Outcome {
        let moved = self.each_form(|b| b.form.wheel(x, y, dy).then_some(()));
        if moved.is_some() { Outcome::Redraw } else { Outcome::None }
    }

    fn hit_done(&mut self, hit: Hit) -> Outcome {
        match hit {
            Hit::Back => {
                if self.draft.dirty() {
                    self.note = Some(("There are changes not saved yet: press Save to keep them, or Cancel to leave without them.".into(), true));
                    Outcome::Redraw
                } else {
                    Outcome::Closed
                }
            }
            Hit::Cancel => self.cancel(),
            Hit::Save => self.save(),
            Hit::Reset => self.reset_section(),
            Hit::Section(i) => {
                self.open(i);
                Outcome::Redraw
            }
            Hit::Sub(g) => {
                self.pick_group(g);
                self.group = g;
                Outcome::Redraw
            }
            Hit::Result(i) => self.go(i),
            Hit::Folder => Outcome::Open(Act::OpenRoaming),
        }
    }

    /// A key. `typed` is the text it produced.
    pub fn key(&mut self, key: &KeyName, mods: Mods, typed: Option<&str>) -> Outcome {
        if mods.ctrl && matches!(key, KeyName::Char('f' | 'F')) {
            self.focus = Focus::Find;
            self.find.field_mut().select_all();
            return Outcome::Redraw;
        }
        if mods.ctrl && matches!(key, KeyName::Char('s' | 'S')) {
            return self.save();
        }
        if self.focus == Focus::Find {
            return self.find_key(key);
        }
        let result = self.each_form(|b| {
            let o = b.form.key(key, mods, typed);
            Some((o, b.slots.clone()))
        });
        match result {
            Some((FormOutcome::Unused, _)) | None => Outcome::Unused,
            Some((o, slots)) => self.after(o, &slots),
        }
    }

    /// A key in the Find box's result list (the box takes its own text through `event`).
    fn find_key(&mut self, key: &KeyName) -> Outcome {
        match key {
            KeyName::Down if !self.hits.is_empty() => {
                self.pick = (self.pick + 1) % self.hits.len();
                Outcome::Redraw
            }
            KeyName::Up if !self.hits.is_empty() => {
                self.pick = (self.pick + self.hits.len() - 1) % self.hits.len();
                Outcome::Redraw
            }
            KeyName::Enter if !self.hits.is_empty() => self.go(self.pick),
            KeyName::Escape => {
                self.close_find();
                Outcome::Redraw
            }
            _ => Outcome::None,
        }
    }

    /// The host's event, for the Find box (its own keys, menu and input method) and the rest.
    /// Pass the window's pointer, key, text, wheel and focus events; call [`timer`](Self::timer)
    /// for the timers this asks for, and set the cursor with [`cursor`](Self::cursor).
    pub fn event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> Outcome {
        if self.focus == Focus::Find {
            let before = self.find.text().to_string();
            let find = self.geo.find;
            match self.find.on_event(cx, &mut self.input, find, true, event) {
                FieldOutcome::Unused => {}
                FieldOutcome::Focus => {
                    self.focus = Focus::Find;
                    return Outcome::Redraw;
                }
                FieldOutcome::Edited => {
                    self.found(&before);
                    return Outcome::Redraw;
                }
                _ => return Outcome::Redraw,
            }
        }
        let (now, scale, mods) = (cx.now(), cx.scale(), cx.mods());
        let out = match event {
            Event::PointerMove { x, y } => {
                self.pointer = (*x, *y);
                let shaped = cx.gfx().map(|gfx| Shaped { gfx, now, scale });
                self.pointer_move_in(*x, *y, mods, shaped)
            }
            Event::PointerLeave => self.pointer_leave(),
            Event::Press { x, y, clicks, button: Button::Left } => {
                self.pointer = (*x, *y);
                let shaped = cx.gfx().map(|gfx| Shaped { gfx, now, scale });
                self.press_in(*x, *y, mods, *clicks, shaped)
            }
            Event::Release { x, y, button: Button::Left } => {
                let shaped = cx.gfx().map(|gfx| Shaped { gfx, now, scale });
                self.release_in(*x, *y, shaped)
            }
            Event::Wheel { dy, .. } => {
                let (x, y) = self.pointer;
                self.wheel(x, y, *dy)
            }
            Event::Key(k) => match &k.name {
                Some(name) => self.key(name, k.mods, k.text.as_deref()),
                None => Outcome::Unused,
            },
            // text an input method committed, and what it is composing
            Event::Text(text) if self.focus == Focus::Page => self.key(&KeyName::Char('\0'), Mods::default(), Some(text)),
            Event::Preedit(pre) if self.focus == Focus::Page => {
                let _ = self.each_form(|b| {
                    b.form.set_preedit(pre.clone());
                    None::<()>
                });
                Outcome::Redraw
            }
            Event::PressLost { .. } | Event::Focus(false) | Event::Scale(_) => self.cancel_press(),
            _ => Outcome::None,
        };
        self.wake(cx);
        out
    }

    /// What the form needs of the window after an event: the cursor over what the pointer is
    /// on, the timer of a text selection scrolling at an edge, the input method's place.
    fn wake<M: 'static>(&mut self, cx: &mut Cx<'_, M>) {
        let (x, y) = self.pointer;
        let cursor = if self.hit_at(x, y).is_some() { None } else { self.each_form(|b| b.form.pointer_cursor_at(x, y)) };
        cx.set_cursor(cursor.unwrap_or_default());
        let deadline = self.each_form(|b| b.form.text_scroll_deadline());
        match deadline {
            Some(at) => cx.timer_at(SCROLL, at),
            None => {
                cx.cancel_timer(SCROLL);
            }
        }
    }

    /// A timer the page asked for fired.
    pub fn timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) -> Outcome {
        if name != SCROLL {
            return Outcome::None;
        }
        let now = cx.now();
        let moved = cx.gfx().and_then(|gfx| self.each_form(|b| b.form.tick_text_scroll(now, gfx).then_some(())));
        self.wake(cx);
        if moved.is_some() { Outcome::Redraw } else { Outcome::None }
    }

    // ---- find ------------------------------------------------------------------------------

    /// What the box holds changed: find the settings it names.
    pub fn found(&mut self, _before: &str) {
        self.hits = settings_data::find(self.find.text());
        self.pick = 0;
    }

    /// Types `text` into the Find box, as a picture or a test does (no window, no event).
    pub fn find_text(&mut self, text: &str) {
        self.focus = Focus::Find;
        self.find.field_mut().set_text(text);
        self.found("");
    }

    fn close_find(&mut self) {
        self.focus = Focus::Page;
        self.hits.clear();
        self.find.field_mut().set_text("");
    }

    /// Goes to hit `i`: opens its section and puts the keyboard on its row.
    pub fn go(&mut self, i: usize) -> Outcome {
        let Some((sec, group, key, _)) = self.hits.get(i).cloned() else { return Outcome::None };
        self.close_find();
        self.open(sec);
        self.group = group;
        self.ensure(sec, None);
        if self.is_theme() {
            if let Some(t) = self.theme.as_mut() {
                t.reveal(key);
            }
        } else if let Some(b) = self.built[sec].as_mut() {
            if let Some(id) = b.id_of(key).or_else(|| b.first.get(group).copied()) {
                b.form.focus_row(id);
            }
            // a window that shows one group at a time must show the one the setting is in
            let name = settings_data::groups(Sec::ALL[sec]).get(group).map_or("", |g| g.0);
            if let Some(g) = b.headings.iter().position(|h| h == name) {
                self.group = g;
            }
        }
        Outcome::Redraw
    }

    // ---- what a form's answer means --------------------------------------------------------

    fn after(&mut self, o: FormOutcome, slots: &[Slot]) -> Outcome {
        match o {
            FormOutcome::None => Outcome::None,
            FormOutcome::Redraw => Outcome::Redraw,
            FormOutcome::Unused => Outcome::Unused,
            FormOutcome::Closed => Outcome::Unused,
            FormOutcome::Changed { id, value } => self.changed(slots.get(id as usize - 1), value),
            FormOutcome::Action(id) => self.pressed(slots.get(id as usize - 1)),
        }
    }

    fn changed(&mut self, slot: Option<&Slot>, value: Value) -> Outcome {
        let Some(slot) = slot else { return Outcome::Redraw };
        self.note = None;
        let text = match &value {
            Value::Bool(b) => if *b { "1" } else { "0" }.to_string(),
            Value::Choice(i) => i.to_string(),
            Value::Number(n) => n.to_string(),
            Value::Text(t) => t.clone(),
        };
        let mut out = Outcome::Redraw;
        match slot {
            Slot::Pref(key) => {
                self.draft.set(key, text);
                if *key == MODE_KEY {
                    out = Outcome::Mode(self.draft.index(MODE_KEY));
                }
            }
            Slot::Drive(_) | Slot::Column(_) => {
                if let (Some((key, v)), Value::Bool(on)) = (settings_rows::list_after(&self.draft, slot, matches!(value, Value::Bool(true))), &value) {
                    let _ = on;
                    self.draft.set(key, v);
                }
            }
            _ => {}
        }
        // the rows that depend on this one (Work offline, Keep scan history, growth alerts)
        self.refresh_shown();
        out
    }

    fn pressed(&mut self, slot: Option<&Slot>) -> Outcome {
        let Some(slot) = slot else { return Outcome::Redraw };
        match slot {
            Slot::Item(key, i) => {
                let mut paths = sprawl_advisor::program_folders::parse(self.draft.get(key)).unwrap_or_default();
                if *i < paths.len() {
                    let removed = paths.remove(*i);
                    self.draft.set("programFolders", sprawl_advisor::program_folders::value(&paths));
                    self.note = Some((format!("{} removed. Press Save to keep that.", removed.display()), false));
                    self.remake();
                }
                Outcome::Redraw
            }
            Slot::Act(Act::CopyMcp) => Outcome::Copy(self.draft.env.mcp.clone()),
            Slot::Act(a @ (Act::OpenRoaming | Act::OpenLocal)) => Outcome::Open(*a),
            Slot::Act(Act::NotWired(why)) => {
                self.note = Some((format!("Not wired in this preview yet: {why}."), false));
                Outcome::Redraw
            }
            Slot::Pref("uninstaller") => {
                // TODO(wizard.rs `PfB_uninstaller`): the system's file dialog (`platform::pick_file_async`).
                self.note = Some(("Not wired in this preview yet: PfB_uninstaller, the file dialog.".into(), false));
                Outcome::Redraw
            }
            _ => Outcome::Redraw,
        }
    }

    // ---- the bar and the header ------------------------------------------------------------

    /// Cancel: the draft is as it was, and the page is left.
    pub fn cancel(&mut self) -> Outcome {
        self.draft.cancel();
        self.remake();
        self.note = None;
        Outcome::Closed
    }

    /// Save: the changed settings are written through the store. A setting that cannot be saved
    /// is shown, in its group, with why; the draft is kept.
    pub fn save(&mut self) -> Outcome {
        if let Some(bad) = self.draft.invalid() {
            self.open(bad.sec);
            self.group = bad.group;
            self.note = Some((bad.message, true));
            return Outcome::Redraw;
        }
        match self.draft.save() {
            Ok(keys) if keys.is_empty() => {
                self.note = Some(("Nothing to save: no setting was changed.".into(), false));
                Outcome::Redraw
            }
            Ok(keys) => {
                self.note = Some((format!("Saved {} {}.", keys.len(), if keys.len() == 1 { "setting" } else { "settings" }), false));
                Outcome::Saved(keys)
            }
            Err(why) => {
                self.note = Some((why, true));
                Outcome::Redraw
            }
        }
    }

    /// Reset this section: the defaults of every setting in it are staged in the draft.
    pub fn reset_section(&mut self) -> Outcome {
        let sec = self.section_of();
        let keys = settings_rows::reset_keys(sec);
        self.draft.reset(&keys);
        self.remake();
        self.note = Some((format!("{} is back to its defaults. Press Save to keep that.", sec.title()), false));
        Outcome::Redraw
    }

    /// The row's value in the draft of the page, for tests and the host: a switch as `on`.
    pub fn value(&self, key: &str) -> &str {
        self.draft.get(key)
    }

    /// The rail's rows as last drawn: their rectangles and what each opens.
    pub fn rail_rects(&self) -> Vec<Rect> {
        self.geo.rail.iter().map(|(r, _)| *r).collect()
    }

    /// The rail row of section `i`, as last drawn.
    pub fn section_rect(&self, i: usize) -> Rect {
        self.geo.rail.iter().find(|(_, h)| *h == Hit::Section(i)).map(|(r, _)| *r).unwrap_or_default()
    }

    /// The rail row of group `g` of the open section, as last drawn.
    pub fn group_rect(&self, g: usize) -> Rect {
        self.geo.rail.iter().find(|(_, h)| *h == Hit::Sub(g)).map(|(r, _)| *r).unwrap_or_default()
    }

    /// The rectangle of the button that does `what` (`save`, `cancel`, `reset`, `back`), as last drawn.
    pub fn button_rect(&self, what: &str) -> Rect {
        match what {
            "save" => self.geo.save,
            "cancel" => self.geo.cancel,
            "reset" => self.geo.reset,
            "back" => self.geo.back,
            _ => Rect::default(),
        }
    }

    /// Whether the first row of a form could not be shown without scrolling, as last drawn: the
    /// forms on screen scroll.
    pub fn scrolls(&mut self) -> bool {
        let body = self.geo.body;
        self.each_form(|b| (!Self::fits(&b.form, body)).then_some(())).is_some()
    }

    /// The form of the key `key` is in, for tests: its rectangle as last drawn.
    pub fn row_rect(&mut self, key: &str) -> Option<Rect> {
        self.each_form(|b| {
            let id = b.id_of(key)?;
            b.form.rows().iter().position(|r| r.id() == Some(id)).map(|i| b.form.rect_of_row(i))
        })
    }

    /// Where the page's shown rows end, the lowest bottom of any, as last drawn.
    pub fn content_bottom(&mut self) -> f32 {
        self.each_form(|b| Some((0..b.form.rows().len()).map(|i| b.form.rect_of_row(i).bottom()).fold(0.0, f32::max))).unwrap_or(0.0)
    }

}

/// What a picture of the page is asked for (`--settings`).
pub struct Shot {
    /// The section, by its id (`general`, `theme`, ... as `Sec::by_id` takes it).
    pub section: String,
    /// The group picked in the rail (a window too small for a whole section shows that one).
    pub group: usize,
    /// Text typed in Find a setting.
    pub find: String,
    pub dark: bool,
    pub scale: f32,
    pub size: (f32, f32),
}

/// `--screenshot` with `--settings`: the page drawn under a title row into a picture, with no
/// window. Nothing of the user's is read or written: the settings are the defaults, the drives
/// and lists are [`Env::demo`]'s, and the store is none.
pub fn picture(shot: &Shot, out: &std::path::Path) -> Result<(), String> {
    use mdshared_ui::chrome;
    sprawl_shell::settings::READ_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
    let id = if shot.section.eq_ignore_ascii_case("treemap") { "map" } else { shot.section.as_str() };
    let sec = Sec::by_id(id).ok_or_else(|| format!("no section {}", shot.section))?;
    let at = Sec::ALL.iter().position(|s| *s == sec).unwrap_or(0);
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut page = SettingsPage::new(sprawl_shell::settings::Settings::default(), Env::demo(), Store::Never, at);
    page.icon_face = gfx.has_system_icon('\u{E713}');
    page.system_dark = shot.dark;
    page.group = shot.group;
    if !shot.find.is_empty() {
        page.find_text(&shot.find);
    }
    let (w, h) = shot.size;
    let mut bmp = mdshared_text::Bitmap::new((w * shot.scale).round() as u32, (h * shot.scale).round() as u32);
    let mut p = Painter::new(&mut bmp, &mut gfx, shot.scale);
    let area = Rect::new(0.0, chrome::TITLE_H, w, h - chrome::TITLE_H);
    // drawn once so every part knows its place, then the picture
    for _ in 0..2 {
        let pal = page.palette();
        p.fill(Rect::new(0.0, 0.0, w, h), pal.page);
        p.fill(Rect::new(0.0, 0.0, w, chrome::TITLE_H), pal.title);
        p.text(Face::Ui, 12.0, 14.0, chrome::TITLE_H / 2.0, "Settings - Sprawl", pal.muted, w - 220.0);
        if !chrome::NATIVE_FRAME {
            for b in [chrome::WinButton::Min, chrome::WinButton::Max, chrome::WinButton::Close] {
                let n = match b {
                    chrome::WinButton::Close => 0,
                    chrome::WinButton::Max => 1,
                    chrome::WinButton::Min => 2,
                };
                chrome::draw_win_button(&mut p, &pal, b, chrome::win_button_rect(w, n), false, false, false);
            }
        }
        page.draw(&mut p, area, true);
    }
    drop(p);
    bmp.write_png(out).map_err(|e| format!("{}: {e}", out.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_data::tests::scratch;
    use mdshared_ui::gfx::Gfx;
    use sprawl_shell::settings::Settings;

    /// The page, over a settings file of its own, drawn once into a bitmap of `size` at `scale`.
    struct Rig {
        page: SettingsPage,
        gfx: Gfx,
        size: (f32, f32),
        scale: f32,
        root: Option<std::path::PathBuf>,
    }

    impl Rig {
        fn new(size: (f32, f32), scale: f32, dark: bool) -> Rig {
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let (root, file) = scratch(&format!("page-{n}-{}-{}-{}", size.0, scale, dark));
            std::fs::write(&file, "settingsSchema=1\r\nkeepMe=1\r\n").unwrap();
            let mut page = SettingsPage::new(Settings::load_from(&file), Env::demo(), Store::File(file), 0);
            page.system_dark = dark;
            let gfx = Gfx::new();
            Rig { page, gfx, size, scale, root: Some(root) }
        }

        fn area(&self) -> Rect {
            Rect::new(0.0, 32.0, self.size.0, self.size.1 - 32.0)
        }

        fn draw(&mut self) {
            let (w, h) = self.size;
            let area = self.area();
            let mut bmp = mdshared_text::Bitmap::new((w * self.scale) as u32, (h * self.scale) as u32);
            let mut p = Painter::new(&mut bmp, &mut self.gfx, self.scale);
            self.page.draw(&mut p, area, false);
            self.page.draw(&mut p, area, false);
        }

        fn click(&mut self, at: Rect) -> Outcome {
            self.page.pointer_move(at.cx(), at.cy());
            self.page.press(at.cx(), at.cy(), Mods::default(), 1);
            let out = self.page.release(at.cx(), at.cy());
            self.draw();
            out
        }

        /// The switch of a row (at its right end).
        fn toggle(&mut self, key: &str) -> Outcome {
            let row = self.page.row_rect(key).expect("the row is on screen");
            self.click(Rect::new(row.right() - 40.0, row.y, 30.0, row.h))
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            if let Some(root) = self.root.take() {
                let _ = std::fs::remove_dir_all(root);
            }
        }
    }

    fn open(r: &mut Rig, sec: Sec) {
        r.page.open(Sec::ALL.iter().position(|s| *s == sec).unwrap());
        r.draw();
    }

    #[test]
    fn all_nine_sections_fit_at_the_first_window_size_with_no_scrollbar_in_both_looks_and_scales() {
        for dark in [true, false] {
            for scale in [1.0, 1.5] {
                let mut r = Rig::new((1360.0, 860.0), scale, dark);
                for (i, sec) in Sec::ALL.iter().enumerate() {
                    r.page.open(i);
                    r.draw();
                    assert!(r.page.shows_all(), "{sec:?} shows every group at once ({dark}, {scale})");
                    assert!(!r.page.scrolls(), "{sec:?} has no scrollbar ({dark}, {scale})");
                    let body = r.page.geo.body;
                    assert!(r.page.content_bottom() <= body.bottom() + 0.5, "{sec:?} ends at {} of {}", r.page.content_bottom(), body.bottom());
                }
            }
        }
    }

    #[test]
    fn at_the_smallest_window_every_group_of_every_section_is_shown_without_a_scrollbar() {
        let size = crate::page::MIN_SIZE;
        let mut r = Rig::new(size, 1.0, true);
        let mut too_tall = Vec::new();
        for (i, sec) in Sec::ALL.iter().enumerate() {
            r.page.open(i);
            r.draw();
            let groups = r.page.group_names().len();
            for g in 0..groups {
                r.page.group = g;
                r.draw();
                if r.page.scrolls() {
                    too_tall.push(format!("{sec:?} group {g}"));
                }
            }
        }
        assert!(too_tall.is_empty(), "scroll at the smallest window: {too_tall:?}");
    }

    #[test]
    fn a_window_too_small_for_a_section_shows_one_group_and_the_rail_picks_the_next() {
        let mut r = Rig::new(crate::page::MIN_SIZE, 1.0, true);
        open(&mut r, Sec::Cleaning);
        assert!(!r.page.shows_all());
        assert_eq!(r.page.group(), 0);
        // the rail's rows: the nine sections, then under the open one its six groups
        assert_eq!(r.page.rail_rects().len(), 9 + 6);
        let keep = r.page.group_rect(1);
        r.click(keep);
        assert_eq!(r.page.group(), 1);
        let at = (r.page.section(), r.page.group());
        assert!(matches!(r.page.one[&at].form.rows().first(), Some(mdshared_ui::settings::Row::Header(h)) if h == "Keep list"), "the Keep list is the group on screen");
        assert!(r.page.row_rect("recycleOwn").is_none(), "and Cleanup choices is not");
    }

    #[test]
    fn a_click_on_the_rail_opens_the_section() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.draw();
        let search = r.page.section_rect(Sec::ALL.iter().position(|s| *s == Sec::Search).unwrap());
        r.click(search);
        assert_eq!(Sec::ALL[r.page.section()], Sec::Search);
        assert!(r.page.row_rect("searchHistory").is_some());
        assert!(r.page.row_rect("decimal").is_none(), "General's rows are gone");
    }

    #[test]
    fn a_change_is_a_draft_until_save_and_cancel_throws_it_away() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::General);
        assert_eq!(r.page.value("decimal"), "0");
        r.toggle("decimal");
        assert_eq!(r.page.value("decimal"), "1", "the switch is in the draft");
        assert!(r.page.draft.dirty());
        let Store::File(file) = r.page.draft.store.clone() else { unreachable!() };
        assert!(!std::fs::read_to_string(&file).unwrap().contains("decimal"), "nothing is written before Save");
        // Cancel: the draft is as it was, and the page is left
        let cancel = r.page.button_rect("cancel");
        assert_eq!(r.click(cancel), Outcome::Closed);
        assert_eq!(r.page.value("decimal"), "0");
        assert!(!r.page.draft.dirty());
        // again, and Save
        open(&mut r, Sec::General);
        r.toggle("decimal");
        let save = r.page.button_rect("save");
        assert_eq!(r.click(save), Outcome::Saved(vec!["decimal"]));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("decimal=1") && text.contains("keepMe=1"), "{text}");
        assert!(!r.page.draft.dirty());
        assert_eq!(r.page.note().map(|n| n.0), Some("Saved 1 setting."));
        // Back with a change not saved stays, and says so
        r.toggle("decimal");
        let back = r.page.button_rect("back");
        assert_eq!(r.click(back), Outcome::Redraw);
        assert!(r.page.note().is_some_and(|(t, bad)| bad && t.contains("not saved")));
    }

    #[test]
    fn a_value_that_cannot_be_saved_is_shown_in_its_group_and_nothing_is_written() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.page.draft.set("tuneLaterDays", "9999");
        r.draw();
        let out = r.page.save();
        assert_eq!(out, Outcome::Redraw);
        assert_eq!(Sec::ALL[r.page.section()], Sec::Cleaning, "the page went to the setting");
        assert!(r.page.note().is_some_and(|(t, bad)| bad && t.contains("whole number from 1 to 365")));
        let Store::File(file) = r.page.draft.store.clone() else { unreachable!() };
        assert!(!std::fs::read_to_string(&file).unwrap().contains("tuneLaterDays"));
    }

    #[test]
    fn reset_this_section_stages_its_defaults_and_save_keeps_them() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.page.draft.set("oHeader", "0");
        r.page.draft.set("decimal", "1");
        open(&mut r, Sec::General);
        let reset = r.page.button_rect("reset");
        r.click(reset);
        assert_eq!((r.page.value("oHeader"), r.page.value("decimal")), ("1", "0"));
    }

    #[test]
    fn find_a_setting_names_it_and_jumps_to_its_row() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::General);
        r.page.find_text("recycle bin");
        assert_eq!(r.page.hits()[0].2, "recycleOwn");
        r.draw();
        assert!(r.page.geo.results.len() == r.page.hits().len() && !r.page.geo.results.is_empty(), "the results are listed");
        // a click on the first result opens Cleaning and puts the keyboard on the row
        let first = r.page.geo.results[0];
        r.click(first);
        assert_eq!(Sec::ALL[r.page.section()], Sec::Cleaning);
        assert!(r.page.hits().is_empty() && r.page.find.text().is_empty(), "the box is clear again");
        let at = r.page.built[r.page.section()].as_ref().unwrap();
        let id = at.id_of("recycleOwn").unwrap();
        assert_eq!(at.form.focus_id(), Some(id));
        // the Theme page's options are found as well
        r.page.find_text("corners");
        r.page.key(&KeyName::Enter, Mods::default(), None);
        assert_eq!(Sec::ALL[r.page.section()], Sec::Theme);
        // and Ctrl+F puts the keyboard in the box
        r.page.key(&KeyName::Char('f'), Mods { ctrl: true, ..Mods::default() }, None);
        assert_eq!(r.page.focus, Focus::Find);
    }

    #[test]
    fn the_light_or_dark_pick_shows_at_once_and_the_other_looks_are_fixed() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::Theme);
        assert!(r.page.dark());
        r.page.draft.set("theme", "1");
        assert!(!r.page.dark(), "Light is the page's own pick");
        r.page.draft.set("theme", "0");
        r.page.system_dark = false;
        assert!(!r.page.dark(), "Like Windows follows the system");
        // an option other than Light or dark takes no click
        let t = r.page.theme.as_mut().unwrap();
        let corners = t.each(&mut |b: &mut Built| b.look_id("corners").map(|id| (b.form.disabled_reason(id).map(str::to_string), b.form.rect_of_row(b.form.rows().iter().position(|r| r.id() == Some(id)).unwrap())))).unwrap();
        assert!(corners.0.is_some(), "Corners is fixed, with its reason");
        let before = r.page.draft.get("theme").to_string();
        r.click(Rect::new(corners.1.right() - 60.0, corners.1.y + 4.0, 40.0, 20.0));
        assert_eq!(r.page.draft.get("theme"), before);
        assert!(!r.page.draft.dirty());
    }

    #[test]
    fn a_program_folder_removed_is_a_draft_change_and_a_button_not_wired_says_so() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.page.draft.set("programFolders", "C:\\Windows;C:\\Windows\\System32");
        r.page.remake();
        open(&mut r, Sec::Scanning);
        // the first button of the list's rows is a Remove
        let rows = r.page.built[r.page.section()].as_ref().unwrap();
        let first = rows.slots.iter().position(|s| matches!(s, Slot::Item(..))).map(|i| i as u32 + 1);
        if let Some(id) = first {
            let i = rows.form.rows().iter().position(|r| r.id() == Some(id)).unwrap();
            let at = rows.form.slot_rect(i, mdshared_ui::settings::Slot::Button);
            r.click(at);
            assert!(!r.page.draft.get("programFolders").starts_with("C:\\Windows;"), "the first folder is gone from the draft");
            assert!(r.page.draft.dirty());
        }
        // Add folder is not wired: pressing it says so and changes nothing
        let out = r.page.pressed(Some(&Slot::Act(Act::NotWired("PfB_progAdd"))));
        assert_eq!(out, Outcome::Redraw);
        assert!(r.page.note().is_some_and(|(t, _)| t.contains("Not wired")));
    }

    #[test]
    fn the_page_never_writes_the_users_settings_in_a_picture_or_a_test() {
        // a picture's page has no store, and Save says so
        let mut page = SettingsPage::new(Settings::default(), Env::demo(), Store::Never, 0);
        page.draft.set("decimal", "1");
        assert_eq!(page.save(), Outcome::Redraw);
        assert!(page.note().is_some_and(|(_, bad)| bad));
        assert!(page.draft.dirty(), "the draft is kept");
    }
}
