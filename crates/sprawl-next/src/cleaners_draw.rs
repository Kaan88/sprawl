//! The Cleaners page's layout and drawing (`cleaners_page` holds the state). One function,
//! [`draw`], lays the page out in the pane and paints it, as the port's mockup `cl-new` shows
//! it: the summary bar with the kinds' stacked bar, the rail, the list, the details pane and the
//! shared bar. Where things went is recorded in the page's [`Geo`] for the events.
//!
//! The measures are the mockup's (`docs/mockups/port-mdshared-2026-12-09`, `screens-redesign.js`
//! and `mock.css`): a 300 px rail of 29 px rows, a 396 px details pane, 40 px list and pane
//! heads, 30 px kind heads, 40 px application rows, 36 px part rows and a 62 px bar. The texts
//! about risk and the wording of actions are 1.0.16's.

use mdshared_ui::check::{self, Tick};
use mdshared_ui::controls::button::{self, Kind};
use mdshared_ui::controls::checkbox::State as TickState;
use mdshared_ui::controls::field;
use mdshared_ui::controls::stackbar::{self, Part as BarPart, StackLook};
use mdshared_ui::gfx::{mix, rgb, Face, Painter, Rect, Rgb};
use mdshared_ui::glyph;
use mdshared_ui::scroll;
use mdshared_ui::segments::{self, Segment};
use mdshared_ui::theme::Palette;
use mdshared_ui::toggle::{self, Toggle};
use sprawl_advisor::cleaners::{Class, Closed, GROUPS};
use sprawl_advisor::config::{AiConfig, Provider};
use sprawl_advisor::{Risk, Source};
use sprawl_shell::advisor_findings::risk_label;
use sprawl_shell::cleaners_logic::{OwnFailed, PV_HELD, PV_NONE, PV_SUB};
use sprawl_shell::cleanup_logic::key;

use crate::cleaners_page::{is_registry_row, CleanersPage, Entry, Geo, Hit, Sel};
use crate::listing::size;
use crate::look::Ink;
use crate::tabs::Frame;

pub const SUMMARY_H: f32 = 94.0;
pub const RAIL_W: f32 = 300.0;
pub const SIDE_W: f32 = 396.0;
pub const BAR_H: f32 = 62.0;
pub const HEAD_H: f32 = 40.0;
const KIND_H: f32 = 30.0;
const APP_H: f32 = 40.0;
const PART_H: f32 = 36.0;
const RAIL_ROW: f32 = 29.0;
const LAB: f32 = 11.5;

/// The mockup's colours for what the palette has no role for.
#[derive(Clone, Copy)]
pub struct Tones {
    pub rowopen: Rgb,
    pub line: Rgb,
    pub edge: Rgb,
    pub t0: Rgb,
    pub t1: Rgb,
    pub t2: Rgb,
    pub t3: Rgb,
    pub link: Rgb,
    pub good: Rgb,
    pub warn: Rgb,
    pub alert: Rgb,
    pub fail: Rgb,
    pub privacy: Rgb,
    pub sel: Rgb,
}

pub fn tones(pal: &Palette, ink: &Ink, high_contrast: bool) -> Tones {
    let dark = pal.dark;
    let mut t = Tones {
        rowopen: if dark { rgb(0x262B3B) } else { rgb(0xEEF1FA) },
        line: pal.line,
        edge: ink.edge,
        t0: ink.text0,
        t1: pal.text,
        t2: pal.muted,
        t3: pal.faint,
        link: ink.link,
        good: if dark { rgb(0x4CC38A) } else { rgb(0x2B8A5C) },
        warn: pal.warn,
        alert: if dark { rgb(0xFF7A45) } else { rgb(0xC23700) },
        fail: if dark { rgb(0xFF6B6B) } else { rgb(0xC20000) },
        privacy: rgb(0xB58CFF),
        sel: pal.on,
    };
    if high_contrast {
        // the system's own colours: text for every mark, the page for the washes
        t = Tones { rowopen: pal.pane, line: pal.text, edge: pal.text, t0: pal.text, t1: pal.text, t2: pal.text, t3: pal.text, link: pal.accent, good: pal.text, warn: pal.text, alert: pal.text, fail: pal.text, privacy: pal.text, sel: pal.on };
    }
    t
}

/// A kind's colour in the stacked bar (the mockup's).
pub fn kind_colour(kind: &str) -> Rgb {
    match kind {
        "Developer tools" => rgb(0x7A6FE8),
        "Browsers" => rgb(0x1E8FE0),
        "Chat" => rgb(0x19B8A6),
        "Windows" => rgb(0x2FB344),
        "Games" => rgb(0xD4D41A),
        "Media" => rgb(0xE01FA8),
        _ => rgb(0x8A8F9C),
    }
}

/// A risk's dot.
fn risk_colour(t: &Tones, r: Risk) -> Rgb {
    match r {
        Risk::Green => t.good,
        Risk::Amber => t.warn,
        Risk::Orange => t.alert,
        Risk::Red => t.fail,
    }
}

/// What a draw needs besides the page: the painter, the colours and the hits made so far.
struct D<'a, 'p> {
    p: &'a mut Painter<'p>,
    /// The rail's row height: 29, closer when the rail is short for its rows.
    rail_row: f32,
    pal: Palette,
    t: Tones,
    hc: bool,
    hits: Vec<(Rect, Hit)>,
    hover: Option<Hit>,
    held: Option<Hit>,
}

impl D<'_, '_> {
    fn look(&self, hit: &Hit, disabled: bool) -> button::Look {
        let hovered = self.hover.as_ref() == Some(hit);
        button::Look { hovered, pressed: hovered && self.held.as_ref() == Some(hit), disabled, high_contrast: self.hc, ..button::Look::default() }
    }

    /// A button `h` high ending at `right` (or starting at `left`): its rectangle.
    fn button_w(&mut self, label: &str, icon: Option<&str>, kind: Kind) -> f32 {
        match icon {
            Some(_) => button::width_with_icon(self.p, label, kind),
            None => button::width(self.p, label, kind),
        }
    }

    fn button(&mut self, r: Rect, label: &str, icon: Option<&'static str>, kind: Kind, hit: Hit, disabled: bool) {
        let look = self.look(&hit, disabled);
        let pal = self.pal;
        match icon {
            Some(g) => button::draw_with_icon(self.p, &pal, r, Some(g), label, kind, look),
            None => button::draw(self.p, &pal, r, label, kind, look),
        }
        self.hits.push((r, hit));
    }

    /// A button laid from the right edge leftwards: its rectangle; `right` moves past it.
    #[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
    fn button_left_of(&mut self, right: &mut f32, cy: f32, h: f32, label: &str, icon: Option<&'static str>, kind: Kind, hit: Hit, disabled: bool) -> Rect {
        let w = self.button_w(label, icon, kind);
        let r = Rect::new(*right - w, cy - h / 2.0, w, h);
        self.button(r, label, icon, kind, hit, disabled);
        *right = r.x - 8.0;
        r
    }

    /// A button laid from the left edge rightwards; `left` moves past it.
    #[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
    fn button_right_of(&mut self, left: &mut f32, cy: f32, h: f32, label: &str, icon: Option<&'static str>, kind: Kind, hit: Hit, disabled: bool) -> Rect {
        let w = self.button_w(label, icon, kind);
        let r = Rect::new(*left, cy - h / 2.0, w, h);
        self.button(r, label, icon, kind, hit, disabled);
        *left = r.right() + 6.0;
        r
    }

    /// The hits made since `from` cut to `view`: a row scrolled out of sight takes no press.
    fn clip_hits(&mut self, from: usize, view: Rect) {
        let tail: Vec<(Rect, Hit)> = self.hits.drain(from..).collect();
        for (r, h) in tail {
            let (x0, y0) = (r.x.max(view.x), r.y.max(view.y));
            let (x1, y1) = (r.right().min(view.right()), r.bottom().min(view.bottom()));
            if x1 > x0 && y1 > y0 {
                self.hits.push((Rect::new(x0, y0, x1 - x0, y1 - y0), h));
            }
        }
    }

    fn hline(&mut self, x: f32, y: f32, w: f32) {
        self.p.fill(Rect::new(x, y, w.max(0.0), 1.0), self.t.line);
    }

    fn vline(&mut self, x: f32, y: f32, h: f32) {
        self.p.fill(Rect::new(x, y, 1.0, h.max(0.0)), self.t.line);
    }

    fn dot(&mut self, cx: f32, cy: f32, c: Rgb) {
        self.p.rbox(Rect::new(cx - 4.5, cy - 4.5, 9.0, 9.0), 4.5, c);
    }

    /// The mockup's small label: semibold, upper case, quiet.
    fn lab(&mut self, x: f32, cy: f32, text: &str, w: f32) {
        let t3 = self.t.t3;
        self.p.text(Face::Semibold, LAB, x, cy, &text.to_uppercase(), t3, w);
    }

    /// An outlined tag in `c`, at `x`: its width.
    fn tag(&mut self, x: f32, cy: f32, text: &str, c: Rgb) -> f32 {
        let w = self.p.measure(Face::Ui, 11.5, text) + 14.0;
        let r = Rect::new(x, cy - 9.5, w, 19.0);
        self.p.outline(r, 9.5, c);
        self.p.text(Face::Ui, 11.5, x + 7.0, cy, text, c, w);
        w
    }

    fn tick(&mut self, cx: f32, cy: f32, state: TickState, hit: Hit, enabled: bool) {
        let r = Rect::new((cx - 8.5).round(), (cy - 8.5).round(), 17.0, 17.0);
        let pal = self.pal;
        let tick = if enabled { Tick::new(state == TickState::Checked) } else { Tick::disabled(state == TickState::Checked) };
        check::draw_tick_state(self.p, &pal, r, state, tick);
        if enabled {
            self.hits.push((r.inset(-5.0), hit));
        }
    }

    /// A row's ground: lit when picked or under the pointer.
    fn row_ground(&mut self, r: Rect, picked: bool, hit: &Hit) {
        if picked {
            let (sel, edge) = (self.t.sel, self.t.edge);
            self.p.fill(r, sel);
            self.p.outline(r, 0.0, edge);
        } else if self.hover.as_ref() == Some(hit) {
            let hover = self.pal.hover;
            self.p.fill(r, hover);
        }
    }

    /// Wrapped text: the height it took.
    #[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
    fn para(&mut self, face: Face, sz: f32, x: f32, y: f32, w: f32, text: &str, c: Rgb) -> f32 {
        self.p.paragraph(face, sz, x, y, w.max(1.0), text, c)
    }
}

/// Lays the page out in `pane` and paints it.
pub fn draw(pg: &mut CleanersPage, p: &mut Painter, pane: Rect, f: &Frame) {
    if std::mem::take(&mut pg.reveal) {
        // the part shown in the details, in view: the list's rows have fixed heights
        let view_h = (pane.h - SUMMARY_H - BAR_H - HEAD_H).max(0.0);
        if let Some(top) = sel_offset(pg) {
            if top < pg.list_scroll || top + PART_H > pg.list_scroll + view_h {
                pg.list_scroll = (top + PART_H + 2.0 * APP_H - view_h).max(0.0);
            }
        }
    }
    let pal = *f.pal;
    let t = tones(&pal, f.ink, f.high_contrast);
    let mut d = D { p, pal, t, rail_row: RAIL_ROW, hc: f.high_contrast, hits: Vec::new(), hover: pg.hover.clone(), held: pg.held().cloned() };
    let mut geo = Geo::default();

    let summary = Rect::new(pane.x, pane.y, pane.w, SUMMARY_H);
    let bar = Rect::new(pane.x, pane.bottom() - BAR_H, pane.w, BAR_H);
    let body = Rect::new(pane.x, summary.bottom(), pane.w, (bar.y - summary.bottom()).max(0.0));
    let rail = Rect::new(body.x, body.y, RAIL_W.min(body.w * 0.3), body.h);
    let side = Rect::new(body.right() - SIDE_W.min(body.w * 0.34), body.y, SIDE_W.min(body.w * 0.34), body.h);
    let list = Rect::new(rail.right(), body.y, (side.x - rail.right()).max(0.0), body.h);

    // while a clean-up runs or its result shows, the bar and the pane are the flow's
    let flow_busy = pg.cleanup.running().is_some() || pg.cleanup.done().is_some();
    summary_bar(pg, &mut d, summary);
    d.hline(pane.x + 1.0, summary.bottom() - 1.0, pane.w - 2.0);
    rail_draw(pg, &mut d, rail, &mut geo);
    d.vline(rail.right() - 1.0, rail.y, rail.h);
    list_draw(pg, &mut d, list, &mut geo);
    d.vline(side.x, side.y, side.h);
    if !flow_busy {
        side_draw(pg, &mut d, side, &mut geo, f.icon_face);
        shared_bar(pg, &mut d, bar, &mut geo);
    }
    // the goal box, with its own text and caret
    let goal = geo.goal;
    if goal.w > 0.0 {
        let look = field::Look { focused: pg.goal_focused, high_contrast: d.hc, ..field::Look::default() };
        let gpal = Palette { field: f.ink.ground, ..pal };
        field::draw(d.p, &gpal, goal, &mut pg.goal, look, f.view.caret_on && pg.goal_focused);
        d.hits.push((goal, Hit::Goal));
    }
    let D { p, hits, hover, held, .. } = d;
    geo.hits = hits;
    // the clean-up flow's pieces: the run and the result in the bar and the pane, the review
    // as a sheet over the page (the same as the Advisor's)
    if flow_busy || pg.sheet_open() {
        let mut k = crate::kit::Kit { p, pal, t, hc: f.high_contrast, hits: std::mem::take(&mut geo.hits), hover, held };
        if let Some(run) = pg.cleanup.running().map(crate::flow_draw::RunView::of) {
            let view = Rect::new(side.x + 1.0, side.y, side.w - 1.0, side.h);
            let old = k.p.clip(view);
            crate::flow_draw::run_pane(&mut k, view, &run, pg.flow.started_at);
            k.p.restore(old);
            crate::flow_draw::run_bar(&mut k, bar, &run, pg.flow.stop_pressed);
        } else if let Some(done) = pg.cleanup.done() {
            let view = Rect::new(side.x + 1.0, side.y, side.w - 1.0, side.h);
            let old = k.p.clip(view);
            crate::flow_draw::done_pane(&mut k, view, done, &pg.flow.lines, pg.flow.started_at, pg.flow.ended_at);
            k.p.restore(old);
            crate::flow_draw::done_bar(&mut k, bar, done, pg.flow.free_after);
        }
        if pg.sheet_open() {
            if let Some(a) = pg.active() {
                let review = crate::clean_flow::review(&pg.cleanup, &a, &pg.memory, pg.recycle_on, pg.procs.as_ref(), std::time::SystemTime::now());
                let shown = |s: &str| pg.shown_text(s);
                let (_, list, content) = crate::flow_draw::sheet(&mut k, pane, &review, &pg.cleanup, pg.recycle_on, pg.flow.sheet_scroll, pg.flow.free, &pg.flow.drive, pg.flow.said.as_deref(), &shown);
                geo.sheet_list = list;
                geo.sheet_content = content;
            }
        }
        geo.hits = k.hits;
    }
    pg.geo = geo;
}

/// Where the part shown in the details is in the list's content, laid out as `apps_list` lays
/// it out.
fn sel_offset(pg: &CleanersPage) -> Option<f32> {
    let Some(Sel::Part(k)) = &pg.sel else { return None };
    let mut y = 0.0;
    let mut last = "";
    for ci in pg.shown_rows() {
        let c = &pg.rows[ci];
        if c.group != last {
            last = c.group;
            y += KIND_H;
        }
        y += APP_H;
        if pg.open.contains(&c.id) {
            for p in &c.parts {
                if p.key == *k {
                    return Some(y);
                }
                y += PART_H;
            }
        }
    }
    None
}

// ---- the summary -------------------------------------------------------------------------

fn summary_bar(pg: &CleanersPage, d: &mut D, r: Rect) {
    let x = r.x + 16.0;
    let right = r.right() - 16.0;
    let cy = r.y + 26.0;
    let t = d.t;
    // Check again, at the right
    let mut at = right;
    let reading = pg.reading();
    d.button_left_of(&mut at, cy, 28.0, "Check again", Some(glyph::RELOAD), Kind::Secondary, Hit::Check, reading.is_some());
    let Some(_) = pg.report() else {
        let msg = match reading {
            Some(n) => format!("Reading the folders the cleaners look at... {} items", sprawl_shell::format::thousands(n)),
            None => match pg.own_failed {
                Some(OwnFailed::NoFolders) => "None of the folders the cleaners look at is on this PC: there is nothing for them to clean.".into(),
                Some(OwnFailed::Unreadable) => "The folders the cleaners look at couldn't be read. Press Check to try again.".into(),
                None => "Press Check to read the folders the cleaners look at.".into(),
            },
        };
        d.p.text(Face::Ui, 15.0, x, cy, &msg, t.t2, at - x - 12.0);
        if reading.is_some() {
            let phase = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()) % 1600) as f32 / 1600.0;
            let pal = d.pal;
            mdshared_ui::slider::draw_progress_indeterminate_at(d.p, &pal, Rect::new(x, r.y + 48.0, right - x, 6.0), Some(phase));
        }
        return;
    };
    let (total, apps) = pg.total();
    let head = if total > 0 { size(total) } else { "Nothing to clean".into() };
    let w = d.p.text(Face::Semibold, 20.0, x, cy, &head, t.t0, at - x);
    if total > 0 {
        let rest = format!("in {apps} {} caches, logs and crash reports", if apps == 1 { "application's" } else { "applications'" });
        d.p.text(Face::Ui, 15.0, x + w + 10.0, cy + 1.0, &rest, t.t2, (at - x - w - 10.0).max(0.0));
    }
    // the status line and its Details, right-aligned before Check again
    let (line, details) = pg.status();
    let link = "Details";
    let lw = if details.is_empty() { 0.0 } else { d.p.measure(Face::Ui, 12.0, link) };
    let room = (at - 8.0 - lw - 10.0 - (x + w + 380.0)).max(60.0);
    let shown = d.p.elide(Face::Ui, 12.0, &line, room);
    let sw = d.p.measure(Face::Ui, 12.0, &shown);
    let lx = at - 8.0 - lw;
    d.p.text(Face::Ui, 12.0, lx - (if lw > 0.0 { 8.0 } else { 0.0 }) - sw, cy, &shown, t.t3, sw + 1.0);
    if lw > 0.0 {
        let hot = d.hover == Some(Hit::StatusDetails);
        d.p.text(Face::Ui, 12.0, lx, cy, link, if hot { t.t0 } else { t.link }, lw + 1.0);
        d.hits.push((Rect::new(lx - 2.0, cy - 10.0, lw + 4.0, 20.0), Hit::StatusDetails));
    }
    // the kinds, biggest first
    let mut kinds: Vec<(usize, u64)> = pg.kinds().into_iter().filter(|k| k.2 > 0).map(|k| (k.0, k.2)).collect();
    kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
    let values: Vec<String> = kinds.iter().map(|k| size(k.1)).collect();
    let parts: Vec<BarPart> = kinds.iter().zip(&values).map(|(k, v)| BarPart::new(k.1 as f32, kind_colour(GROUPS[k.0]), GROUPS[k.0], v)).collect();
    let pal = d.pal;
    let bar = Rect::new(x, r.y + 48.0, right - x, 12.0);
    stackbar::draw_with(d.p, &pal, bar, &parts, &StackLook::default().high_contrast(d.hc).track(t.line));
    let legend = stackbar::legend(d.p, Rect::new(x, r.y + 67.0, right - x, 16.0), None, &parts);
    stackbar::draw_legend(d.p, &pal, &legend, None, &parts, d.hc);
}

// ---- the rail ----------------------------------------------------------------------------

/// What a rail row shows at its left.
enum Mark {
    None,
    Icon(&'static str),
    Dot(Rgb),
    Text(&'static str),
}

#[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
fn rail_row(pg: &CleanersPage, d: &mut D, x: f32, y: f32, w: f32, e: Entry, mark: Mark, label: &str, count: &str, sz: &str) -> f32 {
    let r = Rect::new(x, y, w, d.rail_row);
    let hit = Hit::Rail(e);
    let t = d.t;
    if pg.entry == e {
        d.p.rbox(r, 6.0, t.rowopen);
        let accent = d.pal.accent;
        d.p.rbox(Rect::new(r.x, r.y + 8.0, 3.0, r.h - 16.0), 1.5, accent);
    } else if d.hover.as_ref() == Some(&hit) {
        let hover = d.pal.hover;
        d.p.rbox(r, 6.0, hover);
    }
    let mut lx = r.x + 10.0;
    let cy = r.cy();
    match mark {
        Mark::None => lx += 9.0,
        Mark::Dot(c) => {
            d.dot(lx + 4.5, cy, c);
            lx += 9.0;
        }
        Mark::Icon(g) => {
            d.p.icon(g, 14.0, lx + 7.0, cy, t.t3);
            lx += 14.0;
        }
        Mark::Text(s) => {
            d.p.text(Face::Semibold, 12.0, lx + 2.0, cy, s, t.t3, 14.0);
            lx += 14.0;
        }
    }
    lx += 9.0;
    let sw = 50.0f32.max(d.p.measure(Face::Ui, 12.0, sz));
    let sx = r.right() - 10.0;
    d.p.text_right(Face::Ui, 12.0, sx, cy, sz, t.t2);
    let cw = d.p.measure(Face::Ui, 12.0, count);
    let cx = sx - sw - 8.0;
    d.p.text_right(Face::Ui, 12.0, cx, cy, count, t.t3);
    let face = if pg.entry == e { Face::Semibold } else { Face::Ui };
    d.p.text(face, 13.0, lx, cy, label, t.t1, (cx - cw - 6.0 - lx).max(0.0));
    d.hits.push((r, hit));
    r.bottom() + 2.0
}

fn rail_draw(pg: &CleanersPage, d: &mut D, rail: Rect, geo: &mut Geo) {
    let x = rail.x + 8.0;
    let w = rail.w - 16.0;
    let old = d.p.clip(rail);
    // the rows close up when the rail is short for them, as the mockup's do (to 22 px)
    let rows = 1 + pg.kinds().len() + if pg.privacy_on { 2 } else { 0 } + 4;
    let labels = if pg.privacy_on { 3.0 } else { 2.0 };
    let fixed = 10.0 + 20.0 + (labels - 1.0) * 28.0 + rows as f32 * 2.0 + 8.0;
    d.rail_row = ((rail.h - fixed) / rows as f32).clamp(22.0, RAIL_ROW).floor();
    let y0 = rail.y + 10.0 - pg.rail_scroll;
    let mut y = y0;
    let first_hit = d.hits.len();
    let lab = |d: &mut D, y: &mut f32, text: &str, top: f32| {
        *y += top;
        d.lab(x + 10.0, *y + 7.0, text, w - 20.0);
        *y += 14.0 + 4.0;
    };
    lab(d, &mut y, "Applications", 2.0);
    let have = pg.report().is_some();
    let (total, _) = pg.total();
    let all_n = if have { pg.rows.len().to_string() } else { String::new() };
    let all_s = if have { size(total) } else { String::new() };
    y = rail_row(pg, d, x, y, w, Entry::All, Mark::Icon(glyph::OUTLINE), "All", &all_n, &all_s);
    for (g, n, b) in pg.kinds() {
        y = rail_row(pg, d, x, y, w, Entry::Kind(g), Mark::None, GROUPS[g], &n.to_string(), &size(b));
    }
    // the privacy cleaners: shown only while Settings turns them on
    if pg.privacy_on {
        lab(d, &mut y, "Privacy", 10.0);
        let (browsers, lists) = pg.privacy_counts();
        let pr = d.t.privacy;
        let (bn, ln) = if have { (browsers.to_string(), lists.to_string()) } else { (String::new(), String::new()) };
        y = rail_row(pg, d, x, y, w, Entry::Browsers, Mark::Dot(pr), "Browser history and cookies", &bn, if browsers == 1 { "profile" } else { "profiles" });
        y = rail_row(pg, d, x, y, w, Entry::Explorer, Mark::Dot(pr), "Explorer's recent lists", &ln, if lists == 1 { "list" } else { "lists" });
    }
    lab(d, &mut y, "Where cleaners come from", 10.0);
    let builtin = if have { pg.builtin().len().to_string() } else { String::new() };
    y = rail_row(pg, d, x, y, w, Entry::BuiltIn, Mark::Icon(glyph::SHIELD), "Built in", &builtin, "");
    let community = if pg.memory.community_off { ("".to_string(), "Off".to_string()) } else { (pg.community_listed().to_string(), "listed".to_string()) };
    y = rail_row(pg, d, x, y, w, Entry::Community, Mark::Icon(glyph::GLOBE), "Community", &community.0, &community.1);
    let proposals = pg.memory.cleaner_proposals.len();
    y = rail_row(pg, d, x, y, w, Entry::Proposed, Mark::Icon(glyph::SPARK), "Proposed by the AI", &proposals.to_string(), "to approve");
    let unknown = pg.unclaimed();
    let ub: u64 = unknown.iter().map(|u| u.1).sum();
    let (un, us) = if have { (unknown.len().to_string(), if ub > 0 { size(ub) } else { String::new() }) } else { (String::new(), String::new()) };
    y = rail_row(pg, d, x, y, w, Entry::Unknown, Mark::Text("?"), "Unknown applications", &un, &us);
    // a window too short for the rail scrolls it, with the toolkit's bar
    geo.rail = rail;
    geo.rail_content = y - y0 + 18.0;
    d.clip_hits(first_hit, rail);
    if let Some((track, thumb)) = scroll::scrollbar(Rect::new(rail.right() - 10.0, rail.y, 10.0, rail.h), geo.rail_content, rail.h, pg.rail_scroll) {
        let pal = d.pal;
        scroll::draw_scrollbar(d.p, &pal, track, thumb, d.hover == Some(Hit::RailBar));
        geo.rail_bar = Some((track, thumb));
        d.hits.push((track, Hit::RailBar));
    }
    d.p.restore(old);
}

// ---- the list ----------------------------------------------------------------------------

fn list_head(d: &mut D, r: Rect, title: &str) -> f32 {
    let t = d.t;
    d.p.text(Face::Semibold, 14.0, r.x + 12.0, r.y + HEAD_H / 2.0, title, t.t0, r.w * 0.5);
    d.hline(r.x, r.y + HEAD_H - 1.0, r.w);
    r.y + HEAD_H
}

fn kind_head(d: &mut D, x: f32, y: f32, w: f32, label: &str, right: &str) -> f32 {
    let t = d.t;
    let r = Rect::new(x, y, w, KIND_H);
    d.p.fill(r, t.rowopen);
    d.hline(x, r.bottom() - 1.0, w);
    d.lab(x + 12.0, r.cy(), label, w * 0.6);
    d.p.text_right(Face::Semibold, 12.0, r.right() - 12.0, r.cy(), right, t.t1);
    r.bottom()
}

fn list_draw(pg: &CleanersPage, d: &mut D, list: Rect, geo: &mut Geo) {
    let t = d.t;
    let old = d.p.clip(list);
    let title = match pg.entry {
        Entry::All => "All applications".to_string(),
        Entry::Kind(g) => GROUPS.get(g).copied().unwrap_or("Other").to_string(),
        Entry::Browsers => "Browser history and cookies".into(),
        Entry::Explorer => "Explorer's recent lists".into(),
        Entry::BuiltIn => "Built-in cleaners".into(),
        Entry::Community => "Community cleaners".into(),
        Entry::Proposed => "Cleaners the AI proposes".into(),
        Entry::Unknown => "Unknown applications".into(),
    };
    let top = list_head(d, list, &title);
    // the head's buttons
    let cy = list.y + HEAD_H / 2.0;
    let mut right = list.right() - 12.0;
    match pg.entry {
        Entry::All | Entry::Kind(_) => {
            // always in its place; with no usual ones left to tick (1.0.16 hid it then) it is
            // disabled
            let usual = pg.report().map(|r| sprawl_shell::cleaners_rows::usual_keys(r, &pg.memory, pg.cleanup.ticked())).is_some_and(|k| !k.is_empty());
            d.button_left_of(&mut right, cy, 26.0, "Tick my usual ones", None, Kind::Secondary, Hit::Usual, !usual);
        }
        Entry::Community => {
            d.button_left_of(&mut right, cy, 26.0, "Fetch now", None, Kind::Secondary, Hit::Fetch, pg.memory.community_off || sprawl_advisor::offline());
        }
        _ => {}
    }
    let view = Rect::new(list.x, top, list.w, (list.bottom() - top).max(0.0));
    geo.list = view;
    let inner = d.p.clip(view);
    let y0 = view.y - pg.list_scroll;
    let first_hit = d.hits.len();
    let end = match pg.entry {
        Entry::All | Entry::Kind(_) => apps_list(pg, d, view, y0),
        Entry::Browsers | Entry::Explorer => privacy_list(pg, d, view, y0),
        Entry::BuiltIn => builtin_list(pg, d, view, y0),
        Entry::Community => community_list(pg, d, view, y0),
        Entry::Proposed => proposed_list(pg, d, view, y0),
        Entry::Unknown => unknown_list(pg, d, view, y0),
    };
    d.p.restore(inner);
    d.clip_hits(first_hit, view);
    geo.list_content = end - y0;
    // a list longer than its room scrolls, with the toolkit's bar
    if let Some((track, thumb)) = scroll::scrollbar(Rect::new(view.right() - 10.0, view.y, 10.0, view.h), geo.list_content, view.h, pg.list_scroll) {
        let pal = d.pal;
        scroll::draw_scrollbar(d.p, &pal, track, thumb, d.hover == Some(Hit::ListBar));
        geo.list_bar = Some((track, thumb));
        d.hits.push((track, Hit::ListBar));
    }
    let _ = t;
    d.p.restore(old);
}

/// The message a list shows when it has nothing (or nothing yet).
fn empty_line(d: &mut D, view: Rect, y: f32, text: &str) -> f32 {
    let t3 = d.t.t3;
    y + 12.0 + d.para(Face::Ui, 12.5, view.x + 12.0, y + 12.0, view.w - 24.0, text, t3) + 12.0
}

fn apps_list(pg: &CleanersPage, d: &mut D, view: Rect, mut y: f32) -> f32 {
    let t = d.t;
    let Some(r) = pg.report() else {
        let text = if pg.reading().is_some() { "The applications and their parts show here when the read is done." } else { "Nothing read yet." };
        return empty_line(d, view, y, text);
    };
    let shown = pg.shown_rows();
    if shown.is_empty() {
        return empty_line(d, view, y, "No application Sprawl knows is here.");
    }
    let w = view.w;
    let x = view.x;
    let mut last = "";
    for ci in shown {
        let c = &pg.rows[ci];
        if c.group != last {
            last = c.group;
            let b: u64 = pg.rows.iter().filter(|o| o.group == c.group).map(|o| pg.app_bytes(o)).sum();
            y = kind_head(d, x, y, w, c.group, &size(b));
        }
        // the application's row: its chevron, tick, name, parts and size
        let row = Rect::new(x, y, w, APP_H);
        let open = pg.open.contains(&c.id);
        let hit = Hit::App(ci);
        d.row_ground(row, false, &hit);
        d.hits.push((row, hit));
        let cy = row.cy();
        d.p.icon(if open { glyph::DOWN } else { glyph::RIGHT }, 12.0, x + 21.0, cy, t.t3);
        if let Some(state) = pg.app_state(c) {
            d.tick(x + 47.0, cy, state, Hit::AppTick(ci), true);
        }
        let bytes = pg.app_bytes(c);
        let size_text = if bytes > 0 { size(bytes) } else { String::new() };
        let sx = row.right() - 12.0;
        d.p.text_right(Face::Ui, 13.0, sx, cy, &size_text, t.t1);
        let sub = pg.app_sub(c);
        let sub_x = sx - 90.0 - 10.0 - 150.0;
        let sub_x = sub_x.max(x + 66.0 + 80.0);
        d.p.text(Face::Ui, 12.0, sub_x, cy, &sub, t.t3, (sx - 90.0 - 10.0 - sub_x).max(0.0));
        let name_c = if bytes > 0 { t.t0 } else { t.t2 };
        d.p.text(Face::Ui, 13.0, x + 66.0, cy, &c.name, name_c, (sub_x - 10.0 - x - 66.0).max(0.0));
        d.hline(x, row.bottom() - 1.0, w);
        y = row.bottom();
        if open {
            for (pi, part) in c.parts.iter().enumerate() {
                y = part_row(pg, d, r, view, y, ci, pi, c, part);
            }
        }
    }
    y
}

#[allow(clippy::too_many_arguments)]
fn part_row(pg: &CleanersPage, d: &mut D, r: &sprawl_shell::advisor_report::Report, view: Rect, y: f32, ci: usize, pi: usize, c: &sprawl_shell::cleaners_rows::ClRow, p: &sprawl_shell::cleaners_rows::PartRow) -> f32 {
    let t = d.t;
    let x = view.x;
    let row = Rect::new(x, y, view.w, PART_H);
    let hit = Hit::Part(ci, pi);
    let picked = pg.sel == Some(Sel::Part(p.key.clone()));
    d.row_ground(row, picked, &hit);
    d.hits.push((row, hit));
    let cy = row.cy();
    let bytes = p.bytes(r);
    match pg.part_state(p) {
        Some(on) => d.tick(x + 53.0, cy, if on { TickState::Checked } else { TickState::Unchecked }, Hit::PartTick(ci, pi), true),
        None if bytes > 0 && pg.part_why_not(p).is_some() => d.p.icon(glyph::LOCK, 13.0, x + 53.0, cy, t.t3),
        None => {}
    }
    let dot = if p.info { t.t3 } else if p.class == Class::Privacy { t.privacy } else { risk_colour(&t, p.risk) };
    d.dot(x + 76.0, cy, dot);
    let (true_bytes, counted) = pg.part_true(p);
    let size_text = match (bytes, counted) {
        (0, _) => "-".into(),
        (_, false) => format!("up to {}", size(true_bytes)),
        (_, true) => size(true_bytes),
    };
    let sx = row.right() - 12.0;
    d.p.text_right(Face::Ui, 13.0, sx, cy, &size_text, if bytes > 0 { t.t1 } else { t.t3 });
    let title_x = x + 91.0;
    let tw = d.p.text(Face::Ui, 13.0, title_x, cy, &p.title, if bytes > 0 { t.t0 } else { t.t2 }, 150.0);
    let sub_x = (title_x + 160.0).max(title_x + tw + 10.0);
    let sub = pg.part_sub(c, p);
    // a part with a real cost says so while it is ticked (1.0.16's "Ticked: ...")
    let ticked_cost = pg.part_state(p) == Some(true) && !p.cost.is_empty() && p.risk >= Risk::Amber;
    let sub = if ticked_cost { format!("Ticked: {}", p.cost) } else { sub };
    d.p.text(Face::Ui, 12.0, sub_x, cy, &sub, if ticked_cost { t.warn } else { t.t3 }, (sx - 100.0 - sub_x).max(0.0));
    d.hline(x, row.bottom() - 1.0, view.w);
    row.bottom()
}

fn privacy_list(pg: &CleanersPage, d: &mut D, view: Rect, mut y: f32) -> f32 {
    let t = d.t;
    let x = view.x;
    // the warning leads, and nothing is ticked for the user (1.0.16's words)
    let wash = mix(d.pal.pane, t.warn, 0.14);
    let h = d.p.paragraph_height(Face::Ui, 12.0, view.w - 24.0 - 24.0, PV_SUB);
    let box_r = Rect::new(x + 12.0, y + 8.0, view.w - 24.0, h + 16.0);
    d.p.rbox(box_r, 6.0, wash);
    d.para(Face::Ui, 12.0, box_r.x + 12.0, box_r.y + 8.0, box_r.w - 24.0, PV_SUB, t.t1);
    y = box_r.bottom() + 8.0;
    let Some(r) = pg.report() else { return empty_line(d, view, y, "The privacy parts show here when the read is done.") };
    let explorer = pg.entry == Entry::Explorer;
    let shown: Vec<_> = r.privacy_rows.iter().filter(|row| is_registry_row(r, row) == explorer).collect();
    if shown.is_empty() {
        return empty_line(d, view, y, PV_NONE);
    }
    for row in shown {
        let n = row.parts().len();
        y = kind_head(d, x, y, view.w, &row.label, &format!("{n} {}", if n == 1 { "part" } else { "parts" }));
        for &i in row.parts() {
            let f = &r.privacy[i];
            let line = Rect::new(x, y, view.w, PART_H);
            let hit = Hit::Privacy(i);
            d.row_ground(line, pg.sel == Some(Sel::Privacy(i)), &hit);
            d.hits.push((line, hit));
            let cy = line.cy();
            let ticked = pg.cleanup.privacy_ticked().contains(&key(&f.path));
            d.tick(x + 53.0, cy, if ticked { TickState::Checked } else { TickState::Unchecked }, Hit::PrivacyTick(i), true);
            d.dot(x + 76.0, cy, t.privacy);
            let (title, _, _) = privacy_words(f);
            d.p.text(Face::Ui, 13.0, x + 91.0, cy, title, t.t0, 150.0);
            let reg = match &f.source {
                Source::Rule(id) => sprawl_advisor::regclean::part(id),
                _ => None,
            };
            let mut sub = "Privacy".to_string();
            if let Some(Some((app, _))) = Some(pg.app_open(f)) {
                sub += &format!(" · {app} is open: close it first");
            }
            let right = match reg {
                Some(p) => {
                    let n = r.registry_counts.get(p.id).copied().unwrap_or(0);
                    if n == 1 { "1 value".to_string() } else { format!("{} values", sprawl_shell::format::thousands(n as u64)) }
                }
                None => size(f.bytes),
            };
            let sx = line.right() - 12.0;
            d.p.text_right(Face::Ui, 13.0, sx, cy, &right, t.t1);
            d.p.text(Face::Ui, 12.0, x + 251.0, cy, &sub, if ticked { t.warn } else { t.t3 }, (sx - 100.0 - x - 251.0).max(0.0));
            d.hline(x, line.bottom() - 1.0, view.w);
            y = line.bottom();
        }
    }
    if !r.privacy_held.is_empty() {
        let text = format!("{} {}", r.privacy_held.len(), PV_HELD);
        d.p.text(Face::Ui, 12.0, x + 12.0, y + 14.0, &text, t.t3, view.w - 24.0);
        y += 26.0;
    }
    y
}

/// A privacy part's title, what it is and what it costs (1.0.16's words).
fn privacy_words(f: &sprawl_advisor::Finding) -> (&str, &'static str, &'static str) {
    let id = match &f.source {
        Source::Rule(id) => id.as_str(),
        _ => "",
    };
    if let Some(p) = sprawl_advisor::privacy::part(id) {
        return (p.title, p.why, p.cost);
    }
    if let Some(p) = sprawl_advisor::regclean::part(id) {
        return (f.title.as_str(), p.why, p.cost);
    }
    (f.title.as_str(), "", "")
}

fn builtin_list(pg: &CleanersPage, d: &mut D, view: Rect, mut y: f32) -> f32 {
    let t = d.t;
    let list = pg.builtin();
    if list.is_empty() {
        return empty_line(d, view, y, "The built-in cleaners show here when the read is done.");
    }
    let mut last = String::new();
    for def in list {
        let g = sprawl_shell::cleaners_logic::group_of(&def.group);
        if g != last {
            last = g.to_string();
            y = kind_head(d, view.x, y, view.w, g, "");
        }
        let row = Rect::new(view.x, y, view.w, PART_H);
        let n = def.parts.len();
        d.p.text(Face::Ui, 13.0, view.x + 20.0, row.cy(), &def.name, t.t0, view.w * 0.5);
        d.p.text_right(Face::Ui, 12.0, row.right() - 12.0, row.cy(), &format!("{n} {}", if n == 1 { "part" } else { "parts" }), t.t3);
        d.hline(view.x, row.bottom() - 1.0, view.w);
        y = row.bottom();
    }
    y
}

/// A settings-like row: its label and line under it, and its control at the right.
fn setting_row(d: &mut D, view: Rect, y: f32, label: &str, sub: &str) -> Rect {
    let t = d.t;
    let h = if sub.is_empty() { 44.0 } else { 46.0 };
    let r = Rect::new(view.x, y, view.w, h);
    if sub.is_empty() {
        d.p.text(Face::Ui, 13.0, r.x + 12.0, r.cy(), label, t.t1, r.w * 0.6);
    } else {
        d.p.text(Face::Ui, 13.0, r.x + 12.0, r.y + 15.0, label, t.t1, r.w * 0.6);
        d.p.text(Face::Ui, 11.5, r.x + 12.0, r.y + 32.0, sub, t.t3, r.w * 0.6);
    }
    d.hline(r.x, r.bottom() - 1.0, r.w);
    r
}

fn community_list(pg: &CleanersPage, d: &mut D, view: Rect, mut y: f32) -> f32 {
    let t = d.t;
    let off = pg.memory.community_off;
    let st = sprawl_advisor::community::status();
    let days = sprawl_advisor::tuning::get(&sprawl_advisor::tuning::COMMUNITY_DAYS);
    // 1.0.16's line about where they come from
    let line = if off {
        "Off: winapp2.ini and BleachBit's cleaners are neither fetched nor shown.".to_string()
    } else if st.fetched == 0 {
        format!("Community cleaners are fetched from GitHub every {days} days when due.")
    } else {
        let srcs: Vec<String> = st.sources.iter().map(|s| format!("{}: {} cleaners ({})", s.name, s.imported, s.licence)).collect();
        format!("{}. Fetched {}. Each is checked like your own rules, at least amber, and does nothing until you turn it on.", srcs.join(", "), sprawl_shell::format::fmt_time(std::time::UNIX_EPOCH + std::time::Duration::from_secs(st.fetched)))
    };
    let h = d.para(Face::Ui, 12.0, view.x + 12.0, y + 10.0, view.w - 24.0, &line, t.t2);
    y += h + 20.0;
    for s in st.sources.iter().filter(|s| !s.error.is_empty()) {
        let h = d.para(Face::Ui, 12.0, view.x + 12.0, y, view.w - 24.0, &format!("{}: {}", s.name, s.error), t.warn);
        y += h + 6.0;
    }
    d.hline(view.x, y - 1.0, view.w);
    // the switch, as Settings has it
    let r = setting_row(d, view, y, "Fetch community cleaners", "Also in Settings > AI and connections > Offline and downloads");
    let sw = Rect::new(r.right() - 12.0 - toggle::TOGGLE_W, r.cy() - toggle::TOGGLE_H / 2.0, toggle::TOGGLE_W, toggle::TOGGLE_H);
    let pal = d.pal;
    let hovered = d.hover == Some(Hit::CommunitySwitch);
    toggle::draw_toggle(d.p, &pal, sw, &Toggle::new(!off), toggle::Look { hovered, pressed: false, focused: false, disabled: false });
    d.hits.push((sw, Hit::CommunitySwitch));
    y = r.bottom();
    let r = setting_row(d, view, y, "Fetch every", "");
    d.p.text_right(Face::Ui, 13.0, r.right() - 12.0, r.cy(), &format!("{days} days"), t.t1);
    y = r.bottom();
    let left: usize = st.sources.iter().map(|s| s.left_out.len()).sum();
    if left > 0 && !off {
        let r = setting_row(d, view, y, "Entries left out", "Cleaners Sprawl refuses: they touch folders on the never list");
        let label = format!("{} {} entries", if pg.left_shown { "Hide the" } else { "Show the" }, sprawl_shell::format::thousands(left as u64));
        let mut right = r.right() - 12.0;
        d.button_left_of(&mut right, r.cy(), 26.0, &label, None, Kind::Secondary, Hit::LeftOut, false);
        y = r.bottom();
        if pg.left_shown {
            for l in st.sources.iter().flat_map(|s| s.left_out.iter()).take(400) {
                let h = d.para(Face::Ui, 12.0, view.x + 12.0, y + 4.0, view.w - 24.0, &format!("{}: {}", l.entry, l.why), t.t3);
                y += h + 4.0;
            }
            y += 8.0;
        }
    }
    y
}

fn proposed_list(pg: &CleanersPage, d: &mut D, view: Rect, mut y: f32) -> f32 {
    let t = d.t;
    let m = &pg.memory;
    let intro = "Approved cleaners join your own rules and show in Cleaners. Their parts are at least amber, never run as administrator, and nothing is cleaned until you tick it, review it and confirm.";
    y += 10.0 + d.para(Face::Ui, 12.0, view.x + 12.0, y + 10.0, view.w - 24.0, intro, t.t2) + 10.0;
    d.hline(view.x, y - 1.0, view.w);
    if m.cleaner_proposals.is_empty() {
        return empty_line(d, view, y, "The AI has proposed no cleaner.");
    }
    for p in &m.cleaner_proposals {
        let c = &p.cleaner;
        let now = match pg.own.as_ref().and_then(|o| sprawl_advisor::cleaners::match_now(&o.tree, c).ok()) {
            Some((0, _)) => "Matches nothing in this read now".to_string(),
            Some((n, b)) => format!("Matches {} in {n} {} now", size(b), if n == 1 { "part" } else { "parts" }),
            None => "Can't be matched against this read".to_string(),
        };
        let r = Rect::new(view.x, y, view.w, 40.0);
        let nw = d.p.text(Face::Semibold, 13.0, r.x + 12.0, r.cy(), &c.name, t.t0, r.w * 0.4);
        d.p.text(Face::Ui, 12.0, r.x + 24.0 + nw, r.cy(), &now, t.t3, r.w * 0.4);
        let mut right = r.right() - 12.0;
        d.button_left_of(&mut right, r.cy(), 26.0, "Dismiss", None, Kind::Secondary, Hit::Approve, false);
        d.button_left_of(&mut right, r.cy(), 26.0, "Approve", None, Kind::Secondary, Hit::Approve, false);
        y = r.bottom();
        for part in &c.parts {
            d.dot(view.x + 30.0, y + 9.0, risk_colour(&t, part.risk));
            let h = d.para(Face::Ui, 12.0, view.x + 42.0, y, view.w - 54.0, &format!("{}: {}", part.title, part.why), t.t2);
            y += h + 2.0;
            let h = d.para(Face::Mono, 11.5, view.x + 42.0, y, view.w - 54.0, &part.paths.join("   "), t.t3);
            y += h + 6.0;
        }
        d.hline(view.x, y + 3.0, view.w);
        y += 6.0;
    }
    y
}

fn unknown_list(pg: &CleanersPage, d: &mut D, view: Rect, mut y: f32) -> f32 {
    let t = d.t;
    let list = pg.unclaimed();
    let ai = AiConfig::load().provider != Provider::Off;
    let intro = if ai {
        "Big folders of programs in your AppData that no cleaner knows. The AI can look inside them in one go and propose cleaners; a second opinion checks each one, and you approve it before it is used."
    } else {
        "Big folders of programs in your AppData that no cleaner knows. With AI set up, it can look inside and propose a cleaner for you to approve."
    };
    y += 10.0 + d.para(Face::Ui, 12.0, view.x + 12.0, y + 10.0, view.w - 24.0, intro, t.t2) + 10.0;
    d.hline(view.x, y - 1.0, view.w);
    if list.is_empty() {
        return empty_line(d, view, y, "Every big folder in your AppData has a cleaner, or none was read yet.");
    }
    for (path, bytes) in &list {
        let r = Rect::new(view.x, y, view.w, PART_H);
        d.p.text(Face::Mono, 12.0, r.x + 12.0, r.cy(), &pg.shown_text(&path.display().to_string()), t.t2, r.w - 130.0);
        d.p.text_right(Face::Ui, 13.0, r.right() - 12.0, r.cy(), &size(*bytes), t.t1);
        d.hline(r.x, r.bottom() - 1.0, r.w);
        y = r.bottom();
    }
    if ai {
        let label = if list.len() == 1 { "Ask the AI to look".to_string() } else { format!("Ask the AI about all {}", list.len()) };
        let mut left = view.x + 12.0;
        d.button_right_of(&mut left, y + 22.0, 28.0, &label, Some(glyph::SPARK), Kind::Secondary, Hit::AskUnknown, false);
        y += 44.0;
    }
    y
}

// ---- the details pane --------------------------------------------------------------------

fn side_draw(pg: &CleanersPage, d: &mut D, side: Rect, geo: &mut Geo, _icon_face: bool) {
    let t = d.t;
    let old = d.p.clip(side);
    // the pane's head: Details and Ask the AI, and who answers
    let head_cy = side.y + HEAD_H / 2.0;
    let segs = [Segment::new("Details"), Segment::new("Ask the AI").with_icon(glyph::SPARK)];
    let sw = segments::bar_width_with(d.p, &segs);
    let sr = Rect::new(side.x + 12.0, head_cy - segments::SEGMENT_H / 2.0, sw, segments::SEGMENT_H);
    let hovered = if d.hover == Some(Hit::AskTab) { Some(1) } else { None };
    let pal = d.pal;
    let rects = segments::draw_selector_with(d.p, &pal, sr, &segs, Some(0), hovered);
    if let Some(ask) = rects.get(1) {
        d.hits.push((*ask, Hit::AskTab));
    }
    let provider = AiConfig::load().provider;
    if provider != Provider::Off {
        d.p.text_right(Face::Ui, 12.0, side.right() - 12.0, head_cy, provider.label(), t.t3);
    }
    d.hline(side.x, side.y + HEAD_H - 1.0, side.w);
    let view = Rect::new(side.x + 1.0, side.y + HEAD_H, side.w - 1.0, (side.h - HEAD_H).max(0.0));
    geo.side = view;
    let inner = d.p.clip(view);
    let first_hit = d.hits.len();
    let x = view.x + 14.0;
    let w = view.w - 28.0;
    let y0 = view.y + 12.0 - pg.side_scroll;
    let end = match &pg.sel {
        Some(Sel::Part(_)) => match pg.sel_row() {
            Some((c, p)) => part_details(pg, d, x, y0, w, c, p),
            None => placeholder(d, view, y0),
        },
        Some(Sel::Privacy(i)) => privacy_details(pg, d, x, y0, w, *i),
        Some(Sel::Status) => status_details(pg, d, x, y0, w),
        Some(Sel::Preview) => preview_details(pg, d, x, y0, w),
        None => placeholder(d, view, y0),
    };
    d.p.restore(inner);
    d.clip_hits(first_hit, view);
    geo.side_content = end - y0 + 24.0;
    if let Some((track, thumb)) = scroll::scrollbar(Rect::new(view.right() - 10.0, view.y, 10.0, view.h), geo.side_content, view.h, pg.side_scroll) {
        scroll::draw_scrollbar(d.p, &pal, track, thumb, d.hover == Some(Hit::SideBar));
        geo.side_bar = Some((track, thumb));
        d.hits.push((track, Hit::SideBar));
    }
    d.p.restore(old);
}

/// What Preview counted: the files that would go, each part's, and the biggest of them
/// (1.0.16's `preview_xaml`). Nothing was deleted.
fn preview_details(pg: &CleanersPage, d: &mut D, x: f32, mut y: f32, w: f32) -> f32 {
    use sprawl_shell::cleaners_logic::{PreviewRun, PREVIEW_FILES};
    let t = d.t;
    let thousands = sprawl_shell::format::thousands;
    let mut right = x + w;
    d.button_left_of(&mut right, y + 12.0, 26.0, "Close", None, Kind::Secondary, Hit::PreviewClose, false);
    match &pg.preview {
        Some(PreviewRun::Done(items, keys)) => {
            let bytes: u64 = items.iter().filter_map(|it| it.got.as_ref()).map(|g| g.bytes).sum();
            let files: u64 = items.iter().filter_map(|it| it.got.as_ref()).map(|g| g.files).sum();
            let head = format!("{} {} would go, {}", thousands(files), if files == 1 { "file" } else { "files" }, size(bytes));
            y += d.para(Face::Semibold, 15.0, x, y, (right - x - 8.0).max(1.0), &head, t.t0).max(24.0) + 6.0;
            y += d.para(Face::Ui, 12.5, x, y, w, "Counted now by the clean-up's own tests: what is protected, kept by you, or new since the read stays. Nothing was deleted.", t.t2) + 6.0;
            if pg.ticked_keys() != *keys {
                y += d.para(Face::Ui, 12.5, x, y, w, "The ticks changed since: preview again for these numbers.", t.warn) + 6.0;
            }
            for it in items {
                let what = match &it.got {
                    Some(g) => format!("{} files, {}", thousands(g.files), size(g.bytes)),
                    None => "its program decides".into(),
                };
                let ww = d.p.measure(Face::Ui, 12.5, &what);
                d.p.text_right(Face::Ui, 12.5, x + w, y + 9.0, &what, t.t2);
                d.p.text(Face::Ui, 12.5, x, y + 9.0, &pg.shown_text(&it.title), t.t1, (w - ww - 10.0).max(0.0));
                y += 21.0;
            }
            let mut biggest: Vec<&(std::path::PathBuf, u64)> = items.iter().filter_map(|it| it.got.as_ref()).flat_map(|g| g.biggest.iter()).collect();
            biggest.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
            if !biggest.is_empty() {
                y = details_lab(d, x, y, "The biggest of them");
            }
            for (path, b) in biggest.into_iter().take(PREVIEW_FILES) {
                let sz = size(*b);
                let sw = d.p.measure(Face::Ui, 12.0, &sz);
                d.p.text_right(Face::Ui, 12.0, x + w, y + 8.0, &sz, t.t2);
                d.p.text(Face::Mono, 11.5, x, y + 8.0, &pg.shown_text(&path.display().to_string()), t.t2, (w - sw - 10.0).max(0.0));
                y += 18.0;
            }
            y
        }
        _ => {
            d.p.text(Face::Semibold, 15.0, x, y + 12.0, "Counting what would go...", t.t0, (right - x - 8.0).max(1.0));
            y += 30.0;
            y + d.para(Face::Ui, 12.5, x, y, w, "Nothing is deleted: this only looks.", t.t2)
        }
    }
}

fn placeholder(d: &mut D, view: Rect, y0: f32) -> f32 {
    let t3 = d.t.t3;
    let text = "Pick a part to see what it is, what cleaning it costs, where it is and whether its application is open. Nothing goes before you review it and confirm.";
    let w = (view.w - 60.0).max(1.0);
    let y = y0 + 48.0;
    let h = d.p.paragraph_height(Face::Ui, 12.5, w, text);
    d.para(Face::Ui, 12.5, view.x + 30.0, y, w, text, t3);
    y + h
}

/// The details' small heading, its gap above: the y under it.
fn details_lab(d: &mut D, x: f32, y: f32, text: &str) -> f32 {
    d.lab(x, y + 12.0 + 7.0, text, 300.0);
    y + 12.0 + 14.0 + 5.0
}

/// One fact: its name in the left column, its text wrapped in the right; the y under it.
#[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
fn fact(d: &mut D, x: f32, y: f32, w: f32, name: &str, text: &str, face: Face, c: Rgb) -> f32 {
    let t3 = d.t.t3;
    d.p.text(Face::Ui, 12.5, x, y + 9.0, name, t3, 92.0);
    // a path breaks after a backslash, as the mockup's <wbr> lets it, else anywhere
    let text = if face == Face::Mono { text.replace('\\', "\\\u{200B}") } else { text.to_string() };
    let h = d.p.paragraph_wrapped(face, if face == Face::Mono { 12.0 } else { 12.5 }, x + 104.0, y, (w - 104.0).max(1.0), &text, c, mdshared_ui::gfx::Wrap::Anywhere);
    y + h.max(18.0) + 7.0
}

fn title_line(d: &mut D, x: f32, y: f32, w: f32, title: &str, right: &str) -> f32 {
    let t0 = d.t.t0;
    let rw = d.p.measure(Face::Semibold, 15.0, right);
    d.p.text_right(Face::Semibold, 15.0, x + w, y + 10.0, right, t0);
    let h = d.para(Face::Semibold, 15.0, x, y, (w - rw - 12.0).max(1.0), title, t0);
    y + h.max(20.0)
}

#[allow(clippy::too_many_arguments)]
fn part_details(pg: &CleanersPage, d: &mut D, x: f32, mut y: f32, w: f32, c: &sprawl_shell::cleaners_rows::ClRow, p: &sprawl_shell::cleaners_rows::PartRow) -> f32 {
    let t = d.t;
    let Some(r) = pg.report() else { return y };
    let bytes = p.bytes(r);
    let right = match pg.part_true(p) {
        _ if bytes == 0 => "-".to_string(),
        (v, false) => format!("up to {}", size(v)),
        (v, true) => size(v),
    };
    y = title_line(d, x, y, w, &format!("{} · {}", c.name, p.title), &right);
    // the tags: its risk, a tip or privacy, its application open
    let mut tx = x;
    let ty = y + 6.0 + 9.5;
    if p.info {
        tx += d.tag(tx, ty, "Tip", t.t2) + 6.0;
    } else if p.class == Class::Privacy {
        tx += d.tag(tx, ty, "Privacy", t.link) + 6.0;
    } else {
        tx += d.tag(tx, ty, risk_label(p.risk), risk_colour(&t, p.risk)) + 6.0;
        // what its risk says of it: safe parts come back by themselves
        if p.risk == Risk::Green {
            tx += d.tag(tx, ty, crate::cleaners_page::COMES_BACK_TAG, t.t2) + 6.0;
        }
    }
    let open = p.findings.first().and_then(|&i| pg.app_open(&r.findings[i]));
    if let Some((app, _)) = &open {
        d.tag(tx, ty, &format!("{app} is open"), t.alert);
    }
    y += 6.0 + 19.0 + 2.0;
    y = details_lab(d, x, y, "What it is");
    y += d.para(Face::Ui, 12.5, x, y, w, if p.why.is_empty() { "No description." } else { &p.why }, t.t1);
    y = details_lab(d, x, y, "If it goes");
    let cost = if !p.cost.is_empty() {
        p.cost.as_str()
    } else if p.info {
        "Sprawl doesn't clean this itself: it is a tip."
    } else if p.risk == Risk::Green {
        "Nothing you'd notice: the application makes it again when it needs it."
    } else {
        // never a reassurance that wasn't written for it
        "Its definition doesn't say. Read what it is above before ticking it."
    };
    y += d.para(Face::Ui, 12.5, x, y, w, cost, t.t1);
    y = details_lab(d, x, y, "Facts");
    // where
    if pg.part_left_out(c, p) {
        let drive = sprawl_shell::cleaners_logic::sys_drive();
        y = fact(d, x, y, w, "Where", &format!("In a large Windows folder the quick read leaves out. Its size, and the way to clean it, show after a scan of {drive}."), Face::Ui, t.t1);
    } else if p.findings.is_empty() {
        y = fact(d, x, y, w, "Where", "Nothing of it here now.", Face::Ui, t.t1);
    } else {
        let first = pg.shown_text(&r.findings[p.findings[0]].path.display().to_string());
        y = fact(d, x, y, w, "Where", &first, Face::Mono, t.t1);
        let more = p.findings.len() - 1;
        if more > 0 {
            let line = if more == 1 { "and 1 more place".to_string() } else { format!("and {more} more places") };
            d.p.text(Face::Ui, 12.0, x + 104.0, y - 2.0, &line, t.t3, w - 104.0);
            y += 16.0;
        }
    }
    // the application being open
    let def = c.def.map(|k| &r.catalogue[k]);
    let (in_use, colour) = match (&open, def) {
        (Some((app, Closed::Must)), _) => (format!("{app} is open, or that can't be told: close it first. This can't be cleaned while it runs."), t.warn),
        (Some((app, _)), _) => (format!("{app} is open: files it is using are skipped."), t.warn),
        (None, Some(dd)) if !dd.running.is_empty() && p.closed != Closed::No => (format!("{} isn't open.", dd.name), t.t1),
        _ => ("Can be cleaned while the application runs; files in use are skipped.".to_string(), t.t1),
    };
    y = fact(d, x, y, w, "In use", &in_use, Face::Ui, colour);
    // what it keeps
    if p.clears && !p.info {
        let days = pg.part_days(p);
        let text = if days == 0 { "Everything in it goes.".to_string() } else { format!("What changed in the last {days} days stays.") };
        let tw = d.p.text(Face::Ui, 12.5, x + 104.0, y + 9.0, &text, t.t1, w - 104.0);
        let link = "Keep more days";
        let lw = d.p.measure(Face::Ui, 12.5, link);
        let lx = x + 104.0 + tw + 8.0;
        let hot = d.hover == Some(Hit::KeepMore);
        d.p.text(Face::Ui, 12.5, x, y + 9.0, "Keeps", t.t3, 92.0);
        if lx + lw <= x + w {
            d.p.text(Face::Ui, 12.5, lx, y + 9.0, link, if hot { t.t0 } else { t.link }, lw + 1.0);
            d.hits.push((Rect::new(lx - 2.0, y, lw + 4.0, 18.0), Hit::KeepMore));
            y += 25.0;
        } else {
            d.p.text(Face::Ui, 12.5, x + 104.0, y + 27.0, link, if hot { t.t0 } else { t.link }, lw + 1.0);
            d.hits.push((Rect::new(x + 102.0, y + 18.0, lw + 4.0, 18.0), Hit::KeepMore));
            y += 43.0;
        }
    }
    // where the cleaner comes from, and its definition
    if let Some(dd) = def {
        let from = if dd.builtin { "Sprawl's built-in cleaners".to_string() } else { dd.pack.clone() };
        let tw = d.p.text(Face::Ui, 12.5, x + 104.0, y + 9.0, &from, t.t1, w - 104.0);
        d.p.text(Face::Ui, 12.5, x, y + 9.0, "From", t.t3, 92.0);
        let showing = pg.definitions.contains(&c.id);
        let link = if showing { "Hide the definition" } else { "Show the definition" };
        let lw = d.p.measure(Face::Ui, 12.5, link);
        let hot = d.hover == Some(Hit::Definition);
        let (lx, ly) = if x + 104.0 + tw + 8.0 + lw <= x + w { (x + 104.0 + tw + 8.0, y) } else { (x + 104.0, y + 18.0) };
        d.p.text(Face::Ui, 12.5, lx, ly + 9.0, link, if hot { t.t0 } else { t.link }, lw + 1.0);
        d.hits.push((Rect::new(lx - 2.0, ly, lw + 4.0, 18.0), Hit::Definition));
        y = ly + 25.0;
        if showing {
            let shade = mix(d.pal.pane, t.t0, 0.06);
            let h = d.p.paragraph_height(Face::Mono, 11.5, w - 20.0, &dd.text);
            d.p.rbox(Rect::new(x, y, w, h + 16.0), 5.0, shade);
            d.p.paragraph(Face::Mono, 11.5, x + 10.0, y + 8.0, w - 20.0, &dd.text, t.t1);
            y += h + 24.0;
        }
    }
    // the buttons
    y += 4.0;
    let mut left = x;
    let cy = y + 15.0;
    if bytes > 0 {
        let label = if pg.files.as_deref() == Some(p.key.as_str()) { "Hide the biggest files" } else { "Show the biggest files" };
        d.button_right_of(&mut left, cy, 30.0, label, Some(glyph::OUTLINE), Kind::Secondary, Hit::Files, false);
    }
    if !p.findings.is_empty() {
        d.button_right_of(&mut left, cy, 30.0, "Show in Explorer", Some(glyph::OPEN_WITH), Kind::Secondary, Hit::Explorer, false);
    }
    y += 36.0;
    let mut left = x;
    d.button_right_of(&mut left, y + 13.0, 26.0, "Ask the AI: what happens if I clean this?", Some(glyph::SPARK), Kind::Subtle, Hit::AskPart, false);
    y += 30.0;
    if pg.files.as_deref() == Some(p.key.as_str()) && bytes > 0 {
        y = biggest_files(pg, d, x, y + 6.0, w, p);
    }
    y
}

/// The biggest files a part would remove, and where they are (1.0.16's `part_files`).
fn biggest_files(pg: &CleanersPage, d: &mut D, x: f32, mut y: f32, w: f32, p: &sprawl_shell::cleaners_rows::PartRow) -> f32 {
    let t = d.t;
    let Some(o) = pg.own.as_ref() else { return y };
    let (tree, r) = (&o.tree, &o.report);
    let mut files: Vec<usize> = Vec::new();
    let mut count = 0u64;
    for &i in &p.findings {
        let Some(n) = r.nodes.get(i).copied().flatten() else { continue };
        let mut stack = vec![n];
        while let Some(k) = stack.pop() {
            let node = &tree.nodes[k];
            if node.is_dir {
                stack.extend_from_slice(&node.children);
            } else {
                count += 1;
                files.push(k);
            }
        }
    }
    files.sort_by_key(|&k| std::cmp::Reverse(tree.nodes[k].size));
    y = details_lab(d, x, y, &format!("{} files, the biggest", sprawl_shell::format::thousands(count)));
    for &k in files.iter().take(12) {
        let node = &tree.nodes[k];
        d.p.text(Face::Mono, 12.0, x, y + 9.0, &node.name, t.t2, w - 90.0);
        d.p.text_right(Face::Ui, 12.0, x + w, y + 9.0, &size(node.size), t.t2);
        y += 20.0;
    }
    y
}

fn privacy_details(pg: &CleanersPage, d: &mut D, x: f32, mut y: f32, w: f32, i: usize) -> f32 {
    let t = d.t;
    let Some(r) = pg.report() else { return y };
    let Some(f) = r.privacy.get(i) else { return y };
    let row = r.privacy_rows.iter().find(|row| row.parts().contains(&i));
    let (title, why, cost) = privacy_words(f);
    let right = match &f.source {
        Source::Rule(id) => match sprawl_advisor::regclean::part(id) {
            Some(p) => {
                let n = r.registry_counts.get(p.id).copied().unwrap_or(0);
                if n == 1 { "1 value".to_string() } else { format!("{} values", sprawl_shell::format::thousands(n as u64)) }
            }
            None => size(f.bytes),
        },
        _ => size(f.bytes),
    };
    let head = match row {
        Some(row) => format!("{} · {title}", row.label),
        None => title.to_string(),
    };
    y = title_line(d, x, y, w, &head, &right);
    let ty = y + 6.0 + 9.5;
    let mut tx = x;
    tx += d.tag(tx, ty, "Privacy", t.link) + 6.0;
    tx += d.tag(tx, ty, risk_label(f.risk), risk_colour(&t, f.risk)) + 6.0;
    let open = pg.app_open(f);
    if let Some((app, _)) = &open {
        d.tag(tx, ty, &format!("{app} is open"), t.alert);
    }
    y += 6.0 + 19.0 + 2.0;
    y = details_lab(d, x, y, "What it is");
    y += d.para(Face::Ui, 12.5, x, y, w, if why.is_empty() { "No description." } else { why }, t.t1);
    y = details_lab(d, x, y, "If it goes");
    y += d.para(Face::Ui, 12.5, x, y, w, if cost.is_empty() { "Its definition doesn't say." } else { cost }, t.t1);
    y = details_lab(d, x, y, "Facts");
    y = fact(d, x, y, w, "Where", &pg.shown_text(&f.path.display().to_string()), Face::Mono, t.t1);
    let in_use = match &open {
        Some((app, _)) => (format!("{app} is open, or that can't be told: close it first."), t.warn),
        None => ("Not open.".to_string(), t.good),
    };
    y = fact(d, x, y, w, "In use", &in_use.0, Face::Ui, in_use.1);
    y + 6.0
}

fn status_details(pg: &CleanersPage, d: &mut D, x: f32, mut y: f32, w: f32) -> f32 {
    let t = d.t;
    let (_, rows) = pg.status();
    y = title_line(d, x, y, w, "What was read for this list", "");
    for (label, text) in rows {
        y = details_lab(d, x, y, label);
        y += d.para(Face::Ui, 12.5, x, y, w, &pg.shown_text(&text), t.t1);
    }
    y
}

// ---- the shared bar ----------------------------------------------------------------------

/// What of the shared bar is drawn in a window of this width: the steps' names, the steps at
/// all, the goal's lead-in, and the size on Tick the safe ones go first, in that order, so the
/// count of what is ticked keeps its room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarFit {
    pub step_names: bool,
    pub steps: bool,
    pub lead: bool,
    pub safe_size: bool,
}

/// The least room the count of what is ticked keeps, and the most it asks for its line.
pub const TITLE_ROOM: f32 = 170.0;
pub const TITLE_MOST: f32 = 360.0;

/// `title_w`: what the count and its line under it take (kept between [`TITLE_ROOM`] and
/// [`TITLE_MOST`]).
pub fn bar_fit(avail: f32, steps_w: f32, steps_short: f32, right_w: f32, lead_w: f32, size_w: f32, title_w: f32) -> BarFit {
    let title = title_w.clamp(TITLE_ROOM, TITLE_MOST);
    let fits = |f: &BarFit| {
        let steps = if !f.steps { 0.0 } else if f.step_names { steps_w } else { steps_short };
        let right = right_w + if f.lead { lead_w } else { 0.0 } + if f.safe_size { size_w } else { 0.0 };
        steps + title + right <= avail
    };
    let mut f = BarFit { step_names: true, steps: true, lead: true, safe_size: true };
    for step in 0..4 {
        if fits(&f) {
            break;
        }
        match step {
            0 => f.step_names = false,
            1 => f.lead = false,
            2 => f.safe_size = false,
            _ => f.steps = false,
        }
    }
    if !fits(&f) {
        f.steps = false;
    }
    f
}

fn shared_bar(pg: &CleanersPage, d: &mut D, bar: Rect, geo: &mut Geo) {
    let t = d.t;
    let ground = Rect::new(bar.x + 1.0, bar.y, bar.w - 2.0, bar.h - 1.0);
    d.p.fill(ground, t.rowopen);
    d.hline(bar.x, bar.y, bar.w);
    let cy = bar.cy();
    let (picked, privacy, bytes, up_to, _) = pg.ticked_sum();
    let none = picked == 0 && privacy == 0;
    let have = pg.report().is_some();
    let (_, safe_bytes) = pg.safe();
    // what each piece takes, to know what fits
    let names = ["Pick", "Review", "Clean"];
    let name_w: Vec<f32> = names.iter().enumerate().map(|(i, n)| d.p.measure(if i == 0 { Face::Semibold } else { Face::Ui }, 12.5, n)).collect();
    let steps_w = 3.0 * 27.0 + name_w.iter().map(|w| w + 7.0).sum::<f32>() + 2.0 * 23.0 + 14.0;
    let steps_short = 3.0 * 27.0 + name_w[0] + 7.0 + 2.0 * 23.0 + 14.0;
    let bw = |d: &mut D, l: &str, k: Kind| d.button_w(l, None, k);
    let safe_short = "Tick the safe ones".to_string();
    let safe_long = if safe_bytes > 0 { format!("{safe_short} \u{b7} {}", size(safe_bytes)) } else { safe_short.clone() };
    let lead = "Free at least";
    let gb_w = d.p.measure(Face::Ui, 12.0, "GB");
    let lead_w = d.p.measure(Face::Ui, 12.0, lead) + 10.0;
    let n_parts = pg.ticked_parts();
    let review = match n_parts {
        0 => "Review\u{2026}".to_string(),
        1 => "Review 1 part\u{2026}".to_string(),
        n => format!("Review {n} parts\u{2026}"),
    };
    let right_w = bw(d, &review, Kind::Primary) + 20.0 + bw(d, "Preview", Kind::Secondary) + 8.0 + bw(d, "Tick", Kind::Secondary) + 8.0 + gb_w + 8.0 + 64.0 + 8.0 + 20.0
        + if none { 0.0 } else { bw(d, "Untick all", Kind::Subtle) + 8.0 }
        + bw(d, &safe_short, Kind::Secondary) + 8.0;
    let size_w = bw(d, &safe_long, Kind::Secondary) - bw(d, &safe_short, Kind::Secondary);
    // the mockup's count: the parts ticked, and what they free
    let title = match (n_parts, picked) {
        (0, _) => "Nothing ticked".to_string(),
        (n, 0) => format!("{n} ticked"),
        (n, _) => format!("{n} ticked \u{b7} {}{}", if up_to { "up to " } else { "" }, size(bytes)),
    };
    let sub = match (&pg.note, &pg.window_note) {
        (Some(n), _) | (None, Some(n)) => n.clone(),
        _ if !none => pg.ticked_phrase(),
        _ => NOTHING_TICKED.to_string(),
    };
    // the line asks for its first sentence's room
    let first = sub.split_inclusive(". ").next().unwrap_or("").trim_end().to_string();
    let title_w = d.p.measure(Face::Semibold, 15.0, &title).max(d.p.measure(Face::Ui, 12.0, &first)) + 8.0;
    let fit = bar_fit(bar.w - 32.0, steps_w, steps_short, right_w, lead_w, size_w, title_w);
    let mut x = bar.x + 16.0;
    // the three steps: Pick now
    if fit.steps {
        for (i, name) in names.iter().enumerate() {
            let now = i == 0;
            let circle = Rect::new(x, cy - 10.0, 20.0, 20.0);
            if now {
                let accent = d.pal.accent;
                let on = d.pal.on_accent;
                d.p.rbox(circle, 10.0, accent);
                d.p.text_center(Face::Semibold, 11.0, circle, "1", on);
            } else {
                d.p.outline(circle, 10.0, t.t3);
                d.p.text_center(Face::Semibold, 11.0, circle, &(i + 1).to_string(), t.t3);
            }
            x = circle.right() + 7.0;
            if now || fit.step_names {
                let tw = d.p.text(if now { Face::Semibold } else { Face::Ui }, 12.5, x, cy, name, if now { t.t0 } else { t.t3 }, 80.0);
                x += tw + 7.0;
            }
            if i < 2 {
                d.p.fill(Rect::new(x, cy - 0.5, 16.0, 1.0), mix(ground_of(&t), t.t3, 0.6));
                x += 16.0 + 7.0;
            }
        }
        d.vline(x + 4.0, bar.y + 14.0, bar.h - 28.0);
        x += 14.0;
    }
    // from the right: Review, Preview, the goal, Untick all, Tick the safe ones
    let mut right = bar.right() - 16.0;
    d.button_left_of(&mut right, cy, 34.0, &review, None, Kind::Primary, Hit::Review, none);
    d.vline(right - 2.0, bar.y + 16.0, bar.h - 32.0);
    right -= 12.0;
    let counting = matches!(pg.preview, Some(sprawl_shell::cleaners_logic::PreviewRun::Counting(_)));
    d.button_left_of(&mut right, cy, 30.0, "Preview", None, Kind::Secondary, Hit::Preview, picked == 0 || counting);
    d.button_left_of(&mut right, cy, 30.0, "Tick", None, Kind::Secondary, Hit::GoalTick, !have);
    d.p.text(Face::Ui, 12.0, right - gb_w, cy, "GB", t.t2, gb_w + 1.0);
    right -= gb_w + 8.0;
    let goal = Rect::new(right - 64.0, cy - 15.0, 64.0, 30.0);
    geo.goal = goal;
    right = goal.x - 8.0;
    if fit.lead {
        let lw = lead_w - 10.0;
        d.p.text(Face::Ui, 12.0, right - lw, cy, lead, t.t2, lw + 1.0);
        right -= lead_w;
    }
    d.vline(right, bar.y + 16.0, bar.h - 32.0);
    right -= 10.0;
    if !none {
        d.button_left_of(&mut right, cy, 30.0, "Untick all", None, Kind::Subtle, Hit::Untick, false);
    }
    let safe_label = if fit.safe_size { safe_long } else { safe_short };
    d.button_left_of(&mut right, cy, 30.0, &safe_label, None, Kind::Secondary, Hit::TickSafe, !have);
    // what is ticked, in the room left
    let room = (right - 8.0 - x).max(0.0);
    d.p.text(Face::Semibold, 15.0, x, cy - 9.0, &title, t.t0, room);
    // with too little room the way to tick goes, and the promise stays
    let sub = if sub == NOTHING_TICKED && d.p.measure(Face::Ui, 12.0, NOTHING_TICKED) > room { NOTHING_TICKED.split_once(". ").map_or(NOTHING_TICKED, |(_, b)| b).to_string() } else { sub };
    let sub = whole_sentences(d.p, &sub, room);
    let sub_c = if pg.note.is_some() { t.warn } else if pg.window_note.is_some() { t.t2 } else { t.t3 };
    d.p.text(Face::Ui, 12.0, x, cy + 10.0, &sub, sub_c, room);
}

/// The bar's line with nothing ticked (the mockup's).
const NOTHING_TICKED: &str = "Tick what should go. Nothing is removed before you review it and confirm.";

/// As many whole sentences (or pieces of the short phrase) of `text` as fit in `room` on one line, the last ones left out
/// first, so a line in a short room says less rather than stops in a word; the first sentence
/// alone is shortened when even it does not fit.
pub fn whole_sentences(p: &mut Painter, text: &str, room: f32) -> String {
    if p.measure(Face::Ui, 12.0, text) <= room {
        return text.to_string();
    }
    // sentences, or the short phrase's pieces ("deleted for good \u{b7} ...")
    let sep = if text.contains(". ") { ". " } else { " \u{b7} " };
    let parts: Vec<&str> = text.split_inclusive(sep).collect();
    for n in (1..parts.len()).rev() {
        let head = parts[..n].concat();
        let head = head.trim_end().trim_end_matches('\u{b7}').trim_end();
        if p.measure(Face::Ui, 12.0, head) <= room {
            return head.to_string();
        }
    }
    p.elide(Face::Ui, 12.0, text, room)
}

fn ground_of(t: &Tones) -> Rgb {
    t.rowopen
}
