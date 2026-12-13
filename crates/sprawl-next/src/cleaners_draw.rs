//! The Cleaners page's layout and drawing (`cleaners_page` holds the state). One function,
//! [`draw`], lays the page out in the pane and paints it, as the port's mockup `cl-new` shows
//! it: the summary bar with the kinds' stacked bar, the rail, the list, the details pane and the
//! shared bar. Where things went is recorded in the page's [`Geo`] for the events.
//!
//! The measures are the mockup's (`docs/mockups/port-mdshared-2026-12-09`, `screens-redesign.js`
//! and `mock.css`): a 300 px rail of 29 px rows, a 396 px details pane, 40 px list and pane
//! heads, 30 px kind heads, 40 px application rows, 36 px part rows and a 62 px bar. A part's
//! line that doesn't fit beside its title goes under it, wrapped, and the row grows. The texts
//! about risk and the wording of actions are 1.0.16's.
//!
//! Nothing here reads a file or walks a tree: what costs that (the folders no cleaner knows,
//! the AI's proposals matched, the AI's config, the community's fetch, a part's biggest files)
//! was worked out with the read or when it was asked for.

use crate::theme_style::DrawTheme;
use crate::theme_style::check::{self, Tick};
use crate::theme_style::button::{self, Kind};
use mdshared_ui::controls::checkbox::State as TickState;
use crate::theme_style::field;
use mdshared_ui::controls::stackbar::{self, Part as BarPart, StackLook};
use mdshared_ui::gfx::{mix, rgb, Face, Painter, Rect, Rgb};
use mdshared_ui::glyph;
use mdshared_ui::scroll;
use mdshared_ui::segments::{self, Segment};
use mdshared_ui::theme::Palette;
use sprawl_advisor::cleaners::{Class, Closed, GROUPS};
use sprawl_advisor::{Risk, Source};
use sprawl_shell::cleaners_logic::{OwnFailed, PV_HELD, PV_NONE, PV_SUB};
use sprawl_shell::cleanup_logic::key;

use crate::cleaners_page::{is_registry_row, joined, CleanersPage, Entry, Geo, Hit, Piece, Sel, TagTone, Tone};
use crate::cleaners_page::{WHY_BUSY, WHY_COUNTING, WHY_NOTHING_TICKED, WHY_NOT_READ, WHY_NO_USUAL};
use crate::listing::size;
use crate::look::Ink;
use crate::tabs::{Body, Frame};

pub const SUMMARY_H: f32 = 94.0;
pub const RAIL_W: f32 = 300.0;
pub const SIDE_W: f32 = 396.0;
pub const BAR_H: f32 = 62.0;
pub const HEAD_H: f32 = 40.0;
const KIND_H: f32 = 30.0;
const APP_H: f32 = 40.0;
pub const PART_H: f32 = 36.0;
const RAIL_ROW: f32 = 29.0;
const LAB: f32 = 11.5;
/// What Check again says in a run that reads none of the user's folders.
pub const WHY_SEALED: &str = "This run of Sprawl (a test, a picture or a timed run) reads none of your folders.";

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
}

pub fn tones(pal: &Palette, ink: &Ink, high_contrast: bool) -> Tones {
    let mut t = Tones {
        rowopen: ink.rowopen,
        line: pal.line,
        edge: ink.edge,
        t0: ink.text0,
        t1: pal.text,
        t2: pal.muted,
        t3: pal.faint,
        link: ink.link,
        good: ink.good,
        warn: pal.warn,
        alert: ink.alert,
        fail: ink.fail,
        privacy: rgb(0xB58CFF),
    };
    if high_contrast {
        // the system's own colours: text for every mark, the page for the washes
        t = Tones { rowopen: pal.pane, line: pal.text, edge: pal.text, t0: pal.text, t1: pal.text, t2: pal.text, t3: pal.text, link: pal.accent, good: pal.text, warn: pal.text, alert: pal.text, fail: pal.text, privacy: pal.text };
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

fn tone_colour(t: &Tones, tone: Tone) -> Rgb {
    match tone {
        Tone::Warn | Tone::Note => t.warn,
        Tone::Said => t.t2,
        Tone::Quiet => t.t3,
    }
}

fn tag_colour(t: &Tones, tone: &TagTone) -> Rgb {
    match tone {
        TagTone::Muted => t.t2,
        TagTone::Link => t.link,
        TagTone::Risk(r) => risk_colour(t, *r),
        TagTone::Alert => t.alert,
    }
}

/// Of `pieces`, those shown in `room` on one line: the last that may be cut go first, never a
/// warning (`keep`). False when the mandatory pieces need a wider layout.
pub fn fit_pieces(measure: &mut dyn FnMut(&str) -> f32, pieces: &[Piece], room: f32) -> (Vec<Piece>, bool) {
    let mut shown = pieces.to_vec();
    loop {
        if measure(&joined(&shown)) <= room {
            return (shown, true);
        }
        match shown.iter().rposition(|p| !p.keep) {
            Some(i) => {
                shown.remove(i);
            }
            None => return (shown, false),
        }
    }
}

/// What a draw needs besides the page: the painter, the colours and the hits made so far.
struct D<'a, 'p> {
    #[cfg(test)]
    rendered_sizes: Vec<(&'static str, String)>,
    #[cfg(test)]
    legend: Vec<Rect>,
    p: &'a mut Painter<'p>,
    /// The rail's row height: 29, closer when the rail is short for its rows.
    rail_row: f32,
    pal: Palette,
    t: Tones,
    hc: bool,
    hits: Vec<(Rect, Hit)>,
    hover: Option<Hit>,
    held: Option<Hit>,
    /// Where the part shown in the details was drawn in the list's content, and its height.
    sel_top: Option<(f32, f32)>,
    subs: Vec<(String, String)>,
}

impl D<'_, '_> {
    fn look(&self, hit: &Hit, disabled: bool) -> button::Look {
        let hovered = self.hover.as_ref() == Some(hit);
        button::Look { hovered, pressed: hovered && self.held.as_ref() == Some(hit), disabled, high_contrast: self.hc, ..button::Look::default() }
    }

    fn button_w(&mut self, label: &str, icon: Option<&str>, kind: Kind) -> f32 {
        match icon {
            Some(_) => button::width_with_icon(self.p, label, kind),
            None => button::width(self.p, label, kind),
        }
    }

    /// A button in `r`. `why_not`: it can't be used now, and why: drawn disabled, and a press
    /// on it only says why.
    #[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
    fn button(&mut self, r: Rect, label: &str, icon: Option<&'static str>, kind: Kind, hit: Hit, why_not: Option<&str>) {
        let look = self.look(&hit, why_not.is_some());
        let pal = self.pal;
        button::draw_icon_named(self.p, &pal, r, icon, label, kind, look, crate::theme_style::hit_id(&hit));
        self.hits.push((r, why_not.map_or(hit, |w| Hit::Why(w.to_string()))));
    }

    /// A button laid from the right edge leftwards: its rectangle; `right` moves past it.
    #[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
    fn button_left_of(&mut self, right: &mut f32, cy: f32, h: f32, label: &str, icon: Option<&'static str>, kind: Kind, hit: Hit, why_not: Option<&str>) -> Rect {
        let w = self.button_w(label, icon, kind);
        let r = Rect::new(*right - w, cy - h / 2.0, w, h);
        self.button(r, label, icon, kind, hit, why_not);
        *right = r.x - 8.0;
        r
    }

    /// A button laid from `left` rightwards, on the next line down when it would pass `edge`
    /// (`x0` starts a line, `top` is the line's top, both moved).
    #[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
    fn button_flow(&mut self, left: &mut f32, top: &mut f32, x0: f32, edge: f32, h: f32, label: &str, icon: Option<&'static str>, kind: Kind, hit: Hit) -> Rect {
        let w = self.button_w(label, icon, kind);
        if *left > x0 && *left + w > edge {
            *left = x0;
            *top += h + 6.0;
        }
        let r = Rect::new(*left, *top, w, h);
        self.button(r, label, icon, kind, hit, None);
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
        self.p.theme_text(Face::Semibold, LAB, x, cy, &text.to_uppercase(), t3, w);
    }

    fn tag_w(&mut self, text: &str) -> f32 {
        self.p.theme_measure(Face::Ui, 11.5, text) + 14.0
    }

    /// An outlined tag in `c`, at `x`: its width.
    fn tag(&mut self, x: f32, cy: f32, text: &str, c: Rgb) -> f32 {
        let w = self.tag_w(text);
        let r = Rect::new(x, cy - 9.5, w, 19.0);
        self.p.outline(r, 9.5, c);
        self.p.theme_text(Face::Ui, 11.5, x + 7.0, cy, text, c, w);
        w
    }

    /// Tags from `x` across `w`, on as many lines as they need: the y under them.
    fn tags(&mut self, x: f32, y: f32, w: f32, tags: &[(String, TagTone)]) -> f32 {
        let t = self.t;
        let (mut tx, mut cy) = (x, y + 9.5);
        for (text, tone) in tags {
            let tw = self.tag_w(text);
            if tx > x && tx + tw > x + w {
                tx = x;
                cy += 19.0 + 6.0;
            }
            tx += self.tag(tx, cy, text, tag_colour(&t, tone)) + 6.0;
        }
        cy + 9.5
    }

    fn tick(&mut self, cx: f32, cy: f32, state: TickState, hit: Hit, enabled: bool) {
        let r = Rect::new((cx - 8.5).round(), (cy - 8.5).round(), 17.0, 17.0);
        let pal = self.pal;
        let tick = if enabled { Tick::new(state == TickState::Checked) } else { Tick::disabled(state == TickState::Checked) };
        let look = self.look(&hit, !enabled);
        check::draw_named(self.p, &pal, r, state, tick, mdshared_ui::controls::ChoiceLook {
            hovered: look.hovered, pressed: look.pressed, high_contrast: self.hc, ..Default::default()
        }, crate::theme_style::hit_id(&hit));
        if enabled {
            self.hits.push((r.inset(-5.0), hit));
        }
    }

    /// A tick, drawn disabled while the ticks are frozen (a clean-up or another file operation
    /// runs, `frozen` why): a press on it then says why.
    fn tick_unless_running(&mut self, cx: f32, cy: f32, state: TickState, hit: Hit, frozen: Option<&str>) {
        self.tick(cx, cy, state, hit, frozen.is_none());
        if let Some(why) = frozen {
            let r = Rect::new((cx - 8.5).round(), (cy - 8.5).round(), 17.0, 17.0);
            self.hits.push((r.inset(-5.0), Hit::Why(why.into())));
        }
    }

    /// A row's ground: lit when picked or under the pointer.
    fn row_ground(&mut self, r: Rect, picked: bool, hit: &Hit) {
        let look = self.look(hit, false);
        crate::theme_style::Style::current().table_row(self.p, &self.pal, r, crate::theme_style::hit_id(hit),
            mdshared_ui::table::RowState { selected: picked, hovered: look.hovered, pressed: look.pressed, high_contrast: self.hc });
    }

    /// Wrapped text: the height it took.
    #[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
    fn para(&mut self, face: Face, sz: f32, x: f32, y: f32, w: f32, text: &str, c: Rgb) -> f32 {
        self.p.paragraph(face, sz, x, y, w.max(1.0), text, c)
    }

    /// Pieces measured to fit on one line, each in its colour.
    fn pieces(&mut self, x: f32, cy: f32, pieces: &[Piece], room: f32) -> String {
        let t = self.t;
        let mut at = x;
        let mut so_far = String::new();
        for (i, piece) in pieces.iter().enumerate() {
            if i > 0 {
                let sep = if so_far.ends_with('.') { " " } else { " \u{b7} " };
                at += self.p.theme_text(Face::Ui, 12.0, at, cy, sep, t.t3, room);
                so_far += sep;
            }
            let text = crate::cleaners_page::piece_text(piece, i == 0);
            at += self.p.theme_text(Face::Ui, 12.0, at, cy, &text, tone_colour(&t, piece.tone), (x + room - at).max(0.0) + 1.0);
            so_far += &text;
        }
        so_far
    }
}

/// Where a row's line goes: beside its title on the row's one line, or under the title,
/// wrapped, the row grown to hold it.
struct RowLine {
    beside: bool,
    /// The row's height, and its first line's centre from the row's top.
    h: f32,
    cy: f32,
    x: f32,
    w: f32,
}

/// A row's line laid out: `title_x` and the title's drawn width `tw`, the size's right edge
/// `sx`, the row's right edge `right`.
fn row_line(d: &mut D, title_x: f32, tw: f32, sx: f32, right: f32, line: &str) -> RowLine {
    let x = (title_x + 160.0).max(title_x + tw + 10.0);
    let room = sx - 100.0 - x;
    if room > 0.0 && d.p.theme_measure(Face::Ui, 12.0, line) <= room {
        return RowLine { beside: true, h: PART_H, cy: PART_H / 2.0, x, w: room };
    }
    let w = (right - 12.0 - title_x).max(1.0);
    let h = d.p.paragraph_height(Face::Ui, 12.0, w, line);
    RowLine { beside: false, h: (30.0 + h + 8.0).max(PART_H), cy: 18.0, x: title_x, w }
}

/// Lays the page out in `pane` and paints it. A scroll offset left past the end by a change
/// of content or of the window's size is brought back, and a part picked for a picture brought
/// into view, before anything is hit: the page is then drawn again over the window's card.
pub fn draw(pg: &mut CleanersPage, p: &mut Painter, pane: Rect, f: &Frame) {
    let reveal = std::mem::take(&mut pg.reveal);
    draw_once(pg, p, pane, f);
    let geo = &pg.geo;
    let mut again = false;
    if reveal {
        if let Some((top, h)) = geo.rail_selection {
            if top < pg.rail_scroll || top + h > pg.rail_scroll + geo.rail.h {
                pg.rail_scroll = (top + h - geo.rail.h).max(0.0);
                again = true;
            }
        }
        // the part shown in the details, in view
        if let Some((top, h)) = geo.sel_top {
            let view_h = geo.list.h;
            if top < pg.list_scroll || top + h > pg.list_scroll + view_h {
                // a row or two after it, but never its own top out of view
                pg.list_scroll = (top + h + 2.0 * APP_H - view_h).min(top).max(0.0);
                again = true;
            }
        }
    }
    let clamp = |off: &mut f32, content: f32, view: f32| {
        let most = (content - view).max(0.0);
        if *off > most || *off < 0.0 {
            *off = off.clamp(0.0, most);
            true
        } else {
            false
        }
    };
    let (lc, lh, sc, sh, rc, rh) = (geo.list_content, geo.list.h, geo.side_content, geo.side.h, geo.rail_content, geo.rail.h);
    again |= clamp(&mut pg.list_scroll, lc, lh);
    again |= clamp(&mut pg.side_scroll, sc, sh);
    again |= clamp(&mut pg.rail_scroll, rc, rh);
    let (shc, shh) = (geo.sheet_content, geo.sheet_list.h);
    again |= clamp(&mut pg.flow.sheet_scroll, shc, shh);
    if again {
        p.theme_frame(pane, 8.0, f.ink.card, f.pal.line);
        draw_once(pg, p, pane, f);
    }
}

fn draw_once(pg: &mut CleanersPage, p: &mut Painter, pane: Rect, f: &Frame) {
    let pal = *f.pal;
    let t = tones(&pal, f.ink, f.high_contrast);
    let mut d = D {
        p, pal, t, rail_row: RAIL_ROW, hc: f.high_contrast, hits: Vec::new(), hover: pg.hover.clone(),
        held: pg.held().cloned(), sel_top: None, subs: Vec::new(),
        #[cfg(test)]
        rendered_sizes: Vec::new(),
        #[cfg(test)]
        legend: Vec::new(),
    };
    let mut geo = Geo { gen: pg.report().map(|r| r.tree), ..Geo::default() };

    // the summary takes the legend's real height: a narrow window wraps it
    let (kinds, values) = kind_values(pg);
    let parts: Vec<BarPart> = kinds.iter().zip(&values).map(|(k, v)| BarPart::new(k.1 as f32, kind_colour(GROUPS[k.0]), GROUPS[k.0], v)).collect();
    let legend_w = pane.w - 32.0;
    let legend_h = if parts.is_empty() || pg.report().is_none() { 16.0 } else { stackbar::legend(d.p, Rect::new(0.0, 0.0, legend_w, 16.0), None, &parts).height };
    // while a clean-up runs or its result shows, the bar and the pane are the flow's
    let flow_busy = pg.cleanup.running().is_some() || pg.cleanup.done().is_some();
    // and the summary keeps the height it had at the flow's first draw: a read made under the
    // result (at the run's end, after a Put back) can bring a kind more or one fewer, and the
    // legend's wrap would move every button in the result. The legend shows the lines that
    // fit; a new width lays it out again (the window moved everything anyway)
    let summary_h = match pg.summary_held {
        Some((w, h)) if flow_busy && w == legend_w => h,
        _ => SUMMARY_H.max(67.0 + legend_h + 11.0),
    };
    pg.summary_held = flow_busy.then_some((legend_w, summary_h));
    let summary = Rect::new(pane.x, pane.y, pane.w, summary_h);
    let bar = Rect::new(pane.x, pane.bottom() - BAR_H, pane.w, BAR_H);
    let bar_top = if flow_busy { bar.y } else { shared_bar(pg, &mut d, bar, &mut geo) };
    let body = Rect::new(pane.x, summary.bottom(), pane.w, (bar_top - summary.bottom()).max(0.0));
    let rail = Rect::new(body.x, body.y, RAIL_W.min(body.w * 0.3), body.h);
    let side = Rect::new(body.right() - SIDE_W.min(body.w * 0.34), body.y, SIDE_W.min(body.w * 0.34), body.h);
    let list = Rect::new(rail.right(), body.y, (side.x - rail.right()).max(0.0), body.h);

    summary_bar(pg, &mut d, summary, &parts, flow_busy);
    d.hline(pane.x + 1.0, summary.bottom() - 1.0, pane.w - 2.0);
    rail_draw(pg, &mut d, rail, &mut geo);
    d.vline(rail.right() - 1.0, rail.y, rail.h);
    list_draw(pg, &mut d, list, &mut geo);
    d.vline(side.x, side.y, side.h);
    if !flow_busy {
        side_draw(pg, &mut d, side, &mut geo, f.view.caret_on && f.focused);
    }
    // the goal box, with its own text and caret
    let goal = geo.goal;
    if goal.w > 0.0 {
        let focused = f.focused && pg.goal_focused && !pg.menu_open();
        #[cfg(test)]
        { geo.goal_has_keyboard = focused; }
        let look = field::Look { focused, high_contrast: d.hc, ..field::Look::default() };
        let gpal = Palette { field: f.ink.ground, ..pal };
        field::draw(d.p, &gpal, goal, &mut pg.goal, look, f.view.caret_on && focused);
        d.hits.push((goal, Hit::Goal));
    }
    #[cfg(test)]
    {
        geo.rendered_sizes = std::mem::take(&mut d.rendered_sizes);
        geo.legend = std::mem::take(&mut d.legend);
    }
    let D { p, hits, hover, held, sel_top, subs, .. } = d;
    geo.hits = hits;
    geo.sel_top = sel_top;
    geo.subs = subs;
    // the clean-up flow's pieces: the run and the result in the bar and the pane, the review
    // as a sheet over the page (the same as the Advisor's)
    if flow_busy || pg.sheet_open() {
        let mut k = crate::kit::Kit { p, pal, t, hc: f.high_contrast, hits: std::mem::take(&mut geo.hits), hover, held };
        // the run and the result in the pane, which scrolls (Put back and Check again are always
        // reachable), with what the flow said last at its top
        let view = Rect::new(side.x + 1.0, side.y, side.w - 1.0, side.h);
        // what a press on a disabled control said (why), over what the flow said last
        let said = crate::flow_draw::said_with(pg.note.as_deref(), pg.flow.said.as_deref());
        let said = said.as_deref();
        let content = if let Some(run) = pg.cleanup.running().map(crate::flow_draw::RunView::of) {
            let old = k.p.clip(view);
            let c = crate::flow_draw::run_pane(&mut k, view, &run, pg.flow.started_at, said, pg.side_scroll);
            k.p.restore(old);
            crate::flow_draw::run_bar(&mut k, bar, &run, pg.flow.stop_pressed);
            Some(c)
        } else if let Some(done) = pg.cleanup.done() {
            let old = k.p.clip(view);
            let mut c = crate::flow_draw::done_pane(&mut k, view, done, &pg.flow.lines, pg.flow.started_at, pg.flow.ended_at, said, pg.note_below.as_deref(), pg.side_scroll);
            if pg.policy.profile {
                let first = k.hits.len();
                crate::ask_ai_draw::button(&mut k, view.x + 12.0, view.y + c - pg.side_scroll, view.w - 26.0,
                    "Find more with AI", crate::ask_ai::Hit::More);
                k.clip_hits(first, view);
                c += 36.0;
            }
            k.p.restore(old);
            crate::flow_draw::done_bar(&mut k, bar, done, pg.flow.free_after);
            Some(c)
        } else {
            None
        };
        if let Some(c) = content {
            geo.side = view;
            geo.side_content = c;
            if let Some((track, thumb)) = scroll::scrollbar(Rect::new(view.right() - 10.0, view.y, 10.0, view.h), c, view.h, pg.side_scroll) {
                scroll::draw_scrollbar(k.p, &pal, track, thumb, k.hover == Some(Hit::SideBar));
                geo.side_bar = Some((track, thumb));
                k.hits.push((track, Hit::SideBar));
            }
        }
        if pg.sheet_open() {
            if let Some(a) = pg.active() {
                let procs = pg.procs.as_ref().map(|(_, p)| p);
                let review = crate::clean_flow::review(&pg.cleanup, &a, &pg.memory, pg.recycle_on, procs, std::time::SystemTime::now(), &pg.flow.privacy_shown);
                let shown = |s: &str| pg.shown_text(s);
                let sg = crate::flow_draw::sheet(&mut k, pane, &review, &pg.cleanup, pg.recycle_on, pg.flow.sheet_scroll, pg.flow.free, &pg.flow.drive, pg.flow.said.as_deref(), &shown, false, pg.flow.sheet_gen);
                geo.sheet_list = sg.view;
                geo.sheet_content = sg.content;
                geo.sheet_bar = sg.bar;
                geo.sheet_gen = Some(pg.flow.sheet_gen);
            }
        }
        geo.hits = k.hits;
    }
    pg.geo = geo;
}

/// The kinds with something, biggest first, and their sizes as text.
fn kind_values(pg: &CleanersPage) -> (Vec<(usize, u64)>, Vec<String>) {
    let mut kinds = pg.kinds();
    kinds.retain(|k| k.2 > 0);
    kinds.sort_by_key(|k| std::cmp::Reverse(k.2));
    let values = kinds.iter().map(|k| total_size(k.2, k.3)).collect();
    (kinds.into_iter().map(|(g, _, b, _)| (g, b)).collect(), values)
}

fn total_size(bytes: u64, estimated: bool) -> String {
    format!("{}{}", if estimated { "up to " } else { "" }, size(bytes))
}

// ---- the summary -------------------------------------------------------------------------

/// The summary in `r`: the headline, the status line, the kinds' bar and its legend. `held`:
/// `r` is the height held under a clean-up's run or result (`summary_held`).
fn summary_bar(pg: &CleanersPage, d: &mut D, r: Rect, parts: &[BarPart], held: bool) {
    let x = r.x + 16.0;
    let right = r.right() - 16.0;
    let cy = r.y + 26.0;
    let t = d.t;
    // Check again, at the right: it says why when it can't read now
    let mut at = right;
    let reading = pg.reading();
    let why = if !pg.reads() {
        Some(WHY_SEALED)
    } else if reading.is_some() {
        Some(WHY_BUSY)
    } else {
        pg.frozen()
    };
    d.button_left_of(&mut at, cy, 28.0, "Check again", Some(glyph::RELOAD), Kind::Secondary, Hit::Check, why);
    let (line, details) = pg.status();
    let link = "Details";
    let lw = if details.is_empty() { 0.0 } else { d.p.theme_measure(Face::Ui, 12.0, link) };
    let lx = at - 8.0 - lw;
    if lw > 0.0 {
        let hot = d.hover == Some(Hit::StatusDetails);
        d.p.theme_text(Face::Ui, 12.0, lx, cy, link, if hot { t.t0 } else { t.link }, lw + 1.0);
        d.hits.push((Rect::new(lx - 2.0, cy - 10.0, lw + 4.0, 20.0), Hit::StatusDetails));
    }
    let Some(_) = pg.report() else {
        let msg = match reading {
            Some(n) => format!("Reading the folders the cleaners look at... {}", sprawl_shell::format::plural(n, "item")),
            None if !pg.reads() => WHY_SEALED.into(),
            None => match pg.own_failed {
                Some(OwnFailed::NoFolders) => "None of the folders the cleaners look at is on this PC: there is nothing for them to clean.".into(),
                Some(OwnFailed::Unreadable) => "The folders the cleaners look at couldn't be read. Press Check to try again.".into(),
                None => "Press Check to read the folders the cleaners look at.".into(),
            },
        };
        d.p.theme_text(Face::Ui, 15.0, x, cy, &msg, t.t2, lx - x - 12.0);
        if reading.is_some() {
            let pal = d.pal;
            crate::theme_style::busy_bar(d.p, &pal, Rect::new(x, r.y + 48.0, right - x, 6.0), mdshared_ui::anim::Id::new("Cleaners read"));
        }
        return;
    };
    let (total, apps, estimated) = pg.total();
    let head = if total > 0 { total_size(total, estimated) } else { "Nothing to clean".into() };
    #[cfg(test)]
    d.rendered_sizes.push(("headline", head.clone()));
    let w = d.p.theme_text(Face::Semibold, 20.0, x, cy, &head, t.t0, at - x);
    if total > 0 {
        let rest = format!("in {apps} {} caches, logs and crash reports", if apps == 1 { "application's" } else { "applications'" });
        d.p.theme_text(Face::Ui, 15.0, x + w + 10.0, cy + 1.0, &rest, t.t2, (at - x - w - 10.0).max(0.0));
    }
    // the status line and its Details, right-aligned before Check again
    let room = (at - 8.0 - lw - 10.0 - (x + w + 380.0)).max(60.0);
    let shown = d.p.elide(Face::Ui, 12.0, &line, room);
    let sw = d.p.theme_measure(Face::Ui, 12.0, &shown);
    d.p.theme_text(Face::Ui, 12.0, lx - (if lw > 0.0 { 8.0 } else { 0.0 }) - sw, cy, &shown, t.t3, sw + 1.0);
    // the kinds, biggest first
    let pal = d.pal;
    let bar = Rect::new(x, r.y + 48.0, right - x, 12.0);
    stackbar::draw_with(d.p, &pal, bar, parts, &StackLook::default().high_contrast(d.hc).track(t.line));
    let mut legend = stackbar::legend(d.p, Rect::new(x, r.y + 67.0, right - x, 16.0), None, parts);
    // a summary held under a clean-up's result shows the legend's lines that fit, whole; one
    // that isn't held is as tall as its legend, and every line draws (a snapped line at a
    // fractional scale may end a hair past the unsnapped height: never cut for that)
    if held {
        for item in legend.items.iter_mut().filter(|i| i.bottom() > r.bottom() - 11.0 + 0.5) {
            *item = Rect::default();
        }
    }
    #[cfg(test)]
    { d.legend = legend.items.clone(); }
    stackbar::draw_legend(d.p, &pal, &legend, None, parts, d.hc);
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
            d.p.theme_text(Face::Semibold, 12.0, lx + 2.0, cy, s, t.t3, 14.0);
            lx += 14.0;
        }
    }
    lx += 9.0;
    let sw = 50.0f32.max(d.p.theme_measure(Face::Ui, 12.0, sz));
    let sx = r.right() - 10.0;
    d.p.theme_text_right(Face::Ui, 12.0, sx, cy, sz, t.t2);
    let cw = d.p.theme_measure(Face::Ui, 12.0, count);
    let cx = sx - sw - 8.0;
    d.p.theme_text_right(Face::Ui, 12.0, cx, cy, count, t.t3);
    let face = if pg.entry == e { Face::Semibold } else { Face::Ui };
    d.p.theme_text(face, 13.0, lx, cy, label, t.t1, (cx - cw - 6.0 - lx).max(0.0));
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
    let (total, _, estimated) = pg.total();
    let all_n = if have { pg.rows.len().to_string() } else { String::new() };
    let all_s = if have { total_size(total, estimated) } else { String::new() };
    #[cfg(test)]
    d.rendered_sizes.push(("rail all", all_s.clone()));
    y = rail_row(pg, d, x, y, w, Entry::All, Mark::Icon(glyph::OUTLINE), "All", &all_n, &all_s);
    for (g, n, b, estimated) in pg.kinds() {
        let value = total_size(b, estimated);
        #[cfg(test)]
        d.rendered_sizes.push(("rail kind", value.clone()));
        y = rail_row(pg, d, x, y, w, Entry::Kind(g), Mark::None, GROUPS[g], &n.to_string(), &value);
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
    let community = pg.community_rail_status();
    y = rail_row(pg, d, x, y, w, Entry::Community, Mark::Icon(glyph::GLOBE), "Community", &community.0, community.1);
    let proposals = pg.memory.cleaner_proposals.len();
    y = rail_row(pg, d, x, y, w, Entry::Proposed, Mark::Icon(glyph::SPARK), "Proposed by the AI", &proposals.to_string(), "proposed");
    let unknown = pg.unclaimed();
    let ub: u64 = unknown.iter().map(|u| u.1).sum();
    let (un, us) = if have { (unknown.len().to_string(), if ub > 0 { size(ub) } else { String::new() }) } else { (String::new(), String::new()) };
    y = rail_row(pg, d, x, y, w, Entry::Unknown, Mark::Text("?"), "Unknown applications", &un, &us);
    // a window too short for the rail scrolls it, with the toolkit's bar
    geo.rail = rail;
    geo.rail_content = y - y0 + 18.0;
    geo.rail_selection = d.hits[first_hit..].iter().find_map(|(r, hit)| {
        (*hit == Hit::Rail(pg.entry)).then_some((r.y - rail.y + pg.rail_scroll, r.h))
    });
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

fn list_head(d: &mut D, r: Rect, title: &str, right: f32) -> f32 {
    let t = d.t;
    d.p.theme_text(Face::Semibold, 14.0, r.x + 12.0, r.y + HEAD_H / 2.0, title, t.t0, (right - r.x - 12.0).max(0.0));
    d.hline(r.x, r.y + HEAD_H - 1.0, r.w);
    r.y + HEAD_H
}

fn kind_head(d: &mut D, x: f32, y: f32, w: f32, label: &str, right: &str) -> f32 {
    let t = d.t;
    let r = Rect::new(x, y, w, KIND_H);
    d.p.fill(r, t.rowopen);
    d.hline(x, r.bottom() - 1.0, w);
    d.lab(x + 12.0, r.cy(), label, w * 0.6);
    d.p.theme_text_right(Face::Semibold, 12.0, r.right() - 12.0, r.cy(), right, t.t1);
    r.bottom()
}

fn list_draw(pg: &CleanersPage, d: &mut D, list: Rect, geo: &mut Geo) {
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
    // the head's buttons
    let cy = list.y + HEAD_H / 2.0;
    let mut right = list.right() - 12.0;
    match pg.entry {
        Entry::All | Entry::Kind(_) => {
            // always in its place; with no usual ones left to tick (1.0.16 hid it then) it is
            // disabled, and says why
            let why = match pg.report() {
                _ if pg.frozen().is_some() => pg.frozen(),
                None => Some(WHY_NOT_READ),
                Some(_) if pg.usual_keys().is_empty() => Some(WHY_NO_USUAL),
                Some(_) => None,
            };
            d.button_left_of(&mut right, cy, 26.0, "Tick my usual ones", None, Kind::Secondary, Hit::Usual, why);
        }
        Entry::Community => {
            d.button_left_of(&mut right, cy, 26.0, "Fetch now", None, Kind::Secondary, Hit::FetchCommunity, pg.community_fetch_blocked());
        }
        _ => {}
    }
    let top = list_head(d, list, &title, right);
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
    if let Some((top, h)) = d.sel_top {
        d.sel_top = Some((top - y0, h));
    }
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
    d.p.restore(old);
}

/// The message a list shows when it has nothing (or nothing yet).
fn empty_line(d: &mut D, view: Rect, y: f32, text: &str) -> f32 {
    let t3 = d.t.t3;
    y + 12.0 + d.para(Face::Ui, 12.5, view.x + 12.0, y + 12.0, view.w - 24.0, text, t3) + 12.0
}

fn apps_list(pg: &CleanersPage, d: &mut D, view: Rect, mut y: f32) -> f32 {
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
    let kinds = pg.kinds();
    let mut last = "";
    for ci in shown {
        let c = &pg.rows[ci];
        if c.group != last {
            last = c.group;
            if let Some(&(_, _, b, estimated)) = kinds.iter().find(|k| GROUPS[k.0] == c.group) {
                let value = total_size(b, estimated);
                #[cfg(test)]
                d.rendered_sizes.push(("group", value.clone()));
                y = kind_head(d, x, y, w, c.group, &value);
            }
        }
        // the application's row: its chevron, tick, name, parts and size
        let row = Rect::new(x, y, w, APP_H);
        let open = pg.open.contains(&c.id);
        if row.bottom() > view.y && row.y < view.bottom() {
            app_row(pg, d, row, c, open);
        }
        y = row.bottom();
        if open {
            for part in &c.parts {
                y = part_row(pg, d, r, view, y, c, part);
            }
        }
    }
    y
}

fn app_row(pg: &CleanersPage, d: &mut D, row: Rect, c: &sprawl_shell::cleaners_rows::ClRow, open: bool) {
    let t = d.t;
    let x = row.x;
    let hit = Hit::App(c.id.clone());
    d.row_ground(row, false, &hit);
    d.hits.push((row, hit));
    let cy = row.cy();
    d.p.icon(if open { glyph::DOWN } else { glyph::RIGHT }, 12.0, x + 21.0, cy, t.t3);
    if let Some(state) = pg.app_state(c) {
        d.tick_unless_running(x + 47.0, cy, state, Hit::AppTick(c.id.clone()), pg.frozen());
    }
    let bytes = pg.app_bytes(c);
    let size_text = match bytes {
        0 => String::new(),
        b if pg.app_estimate(c) => format!("up to {}", size(b)),
        b => size(b),
    };
    let sx = row.right() - 12.0;
    let szw = d.p.theme_measure(Face::Ui, 13.0, &size_text);
    d.p.theme_text_right(Face::Ui, 13.0, sx, cy, &size_text, t.t1);
    let sub = pg.app_sub(c);
    let size_room = szw.max(56.0);
    let name_room = d.p.theme_measure(Face::Ui, 13.0, &c.name).clamp(80.0, 140.0);
    let sub_x = (sx - size_room - 10.0 - 150.0).max(x + 66.0 + name_room + 10.0);
    d.p.theme_text(Face::Ui, 12.0, sub_x, cy, &sub, t.t3, (sx - size_room - 10.0 - sub_x).max(0.0));
    let name_c = if bytes > 0 { t.t0 } else { t.t2 };
    d.p.theme_text(Face::Ui, 13.0, x + 66.0, cy, &c.name, name_c, (sub_x - 10.0 - x - 66.0).max(0.0));
    d.hline(x, row.bottom() - 1.0, row.w);
}

fn part_row(pg: &CleanersPage, d: &mut D, r: &sprawl_shell::advisor_report::Report, view: Rect, y: f32, c: &sprawl_shell::cleaners_rows::ClRow, p: &sprawl_shell::cleaners_rows::PartRow) -> f32 {
    let t = d.t;
    let x = view.x;
    let title_x = x + 91.0;
    let tw = d.p.theme_measure(Face::Ui, 13.0, &p.title).min(150.0);
    let sx = view.right() - 12.0;
    let pieces = pg.part_pieces(c, p);
    let line = joined(&pieces);
    let lay = row_line(d, title_x, tw, sx, view.right(), &line);
    let row = Rect::new(x, y, view.w, lay.h);
    let hit = Hit::Part(p.key.clone());
    let picked = pg.sel == Some(Sel::Part(p.key.clone()));
    if picked {
        d.sel_top = Some((y, lay.h));
    }
    if row.bottom() <= view.y || row.y >= view.bottom() {
        // Keep the laid-out description available when its row is scrolled away.
        d.subs.push((p.key.clone(), line));
        return row.bottom();
    }
    let bytes = p.bytes(r);
    let (true_bytes, counted) = pg.part_true(p);
    let size_text = match (bytes, counted) {
        (0, _) => "-".into(),
        (_, false) => format!("up to {}", size(true_bytes)),
        (_, true) => size(true_bytes),
    };
    d.row_ground(row, picked, &hit);
    d.hits.push((row, hit));
    let cy = row.y + lay.cy;
    match pg.part_state(p) {
        Some(on) => d.tick_unless_running(x + 53.0, cy, if on { TickState::Checked } else { TickState::Unchecked }, Hit::PartTick(p.key.clone()), pg.frozen()),
        None if bytes > 0 => {
            if let Some(why) = pg.part_why_not(p) {
                // locked: a press on the lock says why
                d.p.icon(glyph::LOCK, 13.0, x + 53.0, cy, t.t3);
                d.hits.push((Rect::new(x + 43.0, cy - 10.0, 20.0, 20.0), Hit::Why(why.to_string())));
            }
        }
        None => {}
    }
    let dot = if p.info { t.t3 } else if p.class == Class::Privacy { t.privacy } else { risk_colour(&t, pg.part_risk(p)) };
    d.dot(x + 76.0, cy, dot);
    d.p.theme_text_right(Face::Ui, 13.0, sx, cy, &size_text, if bytes > 0 { t.t1 } else { t.t3 });
    let title_room = if lay.beside { 150.0 } else { (sx - d.p.theme_measure(Face::Ui, 13.0, &size_text) - 12.0 - title_x).max(0.0) };
    d.p.theme_text(Face::Ui, 13.0, title_x, cy, &p.title, if bytes > 0 { t.t0 } else { t.t2 }, title_room);
    let drawn = if lay.beside {
        d.pieces(lay.x, cy, &pieces, lay.w)
    } else {
        let c = if pieces.iter().any(|p| p.tone == Tone::Warn) { t.warn } else { t.t3 };
        d.para(Face::Ui, 12.0, lay.x, row.y + 28.0, lay.w, &line, c);
        line
    };
    d.subs.push((p.key.clone(), drawn));
    d.hline(x, row.bottom() - 1.0, view.w);
    row.bottom()
}

/// The held privacy parts, and why each is held (1.0.16's list under the parts).
fn held_lines(pg: &CleanersPage, d: &mut D, view: Rect, mut y: f32, explorer: bool) -> f32 {
    let t = d.t;
    let Some(r) = pg.report() else { return y };
    let held: Vec<&(sprawl_advisor::Finding, String)> = r.privacy_held.iter().filter(|(f, _)| matches!(&f.source, Source::Rule(id) if sprawl_advisor::regclean::part(id).is_some()) == explorer).collect();
    if held.is_empty() {
        return y;
    }
    let x = view.x + 12.0;
    let w = view.w - 24.0;
    y += 10.0;
    y += d.para(Face::Ui, 12.0, x, y, w, &format!("{} {}:", held.len(), PV_HELD), t.t2) + 2.0;
    for (f, why) in held {
        let line = format!("{}: {why}", f.title);
        y += d.para(Face::Ui, 12.0, x + 12.0, y, w - 12.0, &line, t.t3) + 2.0;
        d.subs.push(("held".into(), line));
    }
    y + 8.0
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
        // what was held back is said before there being nothing
        y = held_lines(pg, d, view, y, explorer);
        return empty_line(d, view, y, PV_NONE);
    }
    for row in shown {
        let n = row.parts().len();
        y = kind_head(d, x, y, view.w, &row.label, &format!("{n} {}", if n == 1 { "part" } else { "parts" }));
        for &i in row.parts() {
            let f = &r.privacy[i];
            let k = key(&f.path);
            let (title, _, _) = privacy_words(f);
            let reg = match &f.source {
                Source::Rule(id) => sprawl_advisor::regclean::part(id),
                _ => None,
            };
            let right = match reg {
                Some(p) => {
                    let n = r.registry_counts.get(p.id).copied().unwrap_or(0);
                    if n == 1 { "1 value".to_string() } else { format!("{} values", sprawl_shell::format::thousands(n as u64)) }
                }
                None => size(f.bytes),
            };
            let title_x = x + 91.0;
            let tw = d.p.theme_measure(Face::Ui, 13.0, title).min(150.0);
            let sx = view.right() - 12.0;
            let pieces = pg.privacy_pieces(f);
            let line = joined(&pieces);
            let lay = row_line(d, title_x, tw, sx, view.right(), &line);
            let row_r = Rect::new(x, y, view.w, lay.h);
            let hit = Hit::Privacy(k.clone());
            let picked = pg.sel == Some(Sel::Privacy(k.clone()));
            if picked {
                d.sel_top = Some((y, lay.h));
            }
            if row_r.bottom() <= view.y || row_r.y >= view.bottom() {
                d.subs.push((k, line));
                y = row_r.bottom();
                continue;
            }
            d.row_ground(row_r, picked, &hit);
            d.hits.push((row_r, hit));
            let cy = row_r.y + lay.cy;
            let ticked = pg.cleanup.privacy_ticked().contains(&k);
            d.tick_unless_running(x + 53.0, cy, if ticked { TickState::Checked } else { TickState::Unchecked }, Hit::PrivacyTick(k.clone()), pg.frozen());
            d.dot(x + 76.0, cy, t.privacy);
            d.p.theme_text(Face::Ui, 13.0, title_x, cy, title, t.t0, 150.0);
            d.p.theme_text_right(Face::Ui, 13.0, sx, cy, &right, t.t1);
            let drawn = if lay.beside {
                d.pieces(lay.x, cy, &pieces, lay.w)
            } else {
                let c = if pieces.iter().any(|p| p.tone == Tone::Warn) { t.warn } else { t.t3 };
                d.para(Face::Ui, 12.0, lay.x, row_r.y + 28.0, lay.w, &line, c);
                line
            };
            d.subs.push((k, drawn));
            d.hline(x, row_r.bottom() - 1.0, view.w);
            y = row_r.bottom();
        }
    }
    held_lines(pg, d, view, y, explorer)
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
        d.p.theme_text(Face::Ui, 13.0, view.x + 20.0, row.cy(), &def.name, t.t0, view.w * 0.5);
        d.p.theme_text_right(Face::Ui, 12.0, row.right() - 12.0, row.cy(), &format!("{n} {}", if n == 1 { "part" } else { "parts" }), t.t3);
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
        d.p.theme_text(Face::Ui, 13.0, r.x + 12.0, r.cy(), label, t.t1, r.w * 0.6);
    } else {
        d.p.theme_text(Face::Ui, 13.0, r.x + 12.0, r.y + 15.0, label, t.t1, r.w * 0.6);
        d.p.theme_text(Face::Ui, 11.5, r.x + 12.0, r.y + 32.0, sub, t.t3, r.w * 0.6);
    }
    d.hline(r.x, r.bottom() - 1.0, r.w);
    r
}

fn community_list(pg: &CleanersPage, d: &mut D, view: Rect, mut y: f32) -> f32 {
    use crate::community_downloads as downloads;
    use sprawl_advisor::community::Pack;
    let t = d.t;
    let empty = sprawl_advisor::community::Status::default();
    let st = pg.downloads.status.as_ref().unwrap_or(&empty);
    let line = if pg.downloads.running() {
        downloads::FETCHING.into()
    } else {
        downloads::status_line(st)
    };
    let h = d.para(Face::Ui, 12.0, view.x + 12.0, y + 10.0, view.w - 24.0, &line, t.t2);
    y += h + 20.0;
    if let Some(error) = &pg.community_error {
        y += 6.0 + d.para(Face::Ui, 12.0, view.x + 12.0, y, view.w - 24.0, error, t.warn);
    }
    for s in st.sources.iter().filter(|s| !s.error.is_empty()) {
        let h = d.para(Face::Ui, 12.0, view.x + 12.0, y, view.w - 24.0, &format!("{} · {}", s.name, s.error), t.warn);
        y += h + 6.0;
    }
    let days = sprawl_shell::format::plural(pg.community_prefs.days, "day");
    let schedule = if pg.community_enabled() {
        format!("Sprawl checks once per session when you open Advisor or Cleaners. Downloads are due after {days}. Change the interval in Settings › AI › Offline and downloads.")
    } else {
        "Turn on Fetch community cleaners in Settings › AI › Offline and downloads.".into()
    };
    y += 10.0 + d.para(Face::Ui, 12.0, view.x + 12.0, y, view.w - 24.0, &schedule, t.t3);
    d.hline(view.x, y - 1.0, view.w);
    if !pg.community_enabled() { return y; }
    let can_edit = pg.frozen().or((!pg.policy.persist || !pg.memory_loaded()).then_some(downloads::UNAVAILABLE));
    for pack in Pack::ALL {
        let off = pg.memory.community_packs_off.contains(&pack);
        let state = if off { "Disabled" } else { "Enabled" };
        let sub = st.sources.iter().find(|s| s.name == pack.name()).map_or_else(|| state.to_string(), |s| format!("{state} · {}", s.licence));
        let row = setting_row(d, view, y, pack.name(), &sub);
        let mut right = row.right() - 12.0;
        d.button_left_of(&mut right, row.cy(), 26.0, if off { "Enable pack" } else { "Disable pack" }, None, Kind::Secondary, Hit::CommunityPack(pack), can_edit);
        y = row.bottom();
    }
    let left: usize = st.sources.iter().map(|s| s.left_out.len()).sum();
    if left > 0 {
        let r = setting_row(d, view, y, "Entries left out", "See why Sprawl skipped these entries");
        let label = format!("{} {}", if pg.left_shown { "Hide the" } else { "Show the" }, sprawl_shell::format::count(left as u64, "entry", "entries"));
        let mut right = r.right() - 12.0;
        d.button_left_of(&mut right, r.cy(), 26.0, &label, None, Kind::Secondary, Hit::LeftOut, None);
        y = r.bottom();
        if pg.left_shown {
            for l in st.sources.iter().flat_map(|s| s.left_out.iter()).take(400) {
                let h = d.para(Face::Ui, 12.0, view.x + 12.0, y + 4.0, view.w - 24.0, &format!("{}: {}", l.entry, l.why), t.t3);
                y += h + 4.0;
            }
            y += 8.0;
        }
    }
    let Some(defs) = &pg.community_defs else { return y };
    if defs.is_empty() { return y; }
    let intro = "Review a cleaner’s definition before turning it on. Community cleaners are at least amber. Remembered choices can tick a cleaner you’ve used before.";
    y += 16.0 + d.para(Face::Ui, 12.0, view.x + 12.0, y + 8.0, view.w - 24.0, intro, t.t2);
    for def in defs.iter().filter(|def| pg.community_pack_enabled(&def.id)) {
        let open = pg.community_definition.as_deref() == Some(&def.id);
        let row = Rect::new(view.x, y, view.w, 38.0);
        y = row.bottom();
        if row.y < view.bottom() && row.bottom() > view.y {
            let hit = Hit::CommunityDefinition(def.id.clone());
            d.row_ground(row, open, &hit);
            d.hits.push((row, hit));
            let state = if pg.community_uses(def) { "In use" } else { "Off" };
            d.p.icon(if open { glyph::DOWN } else { glyph::RIGHT }, 12.0, row.x + 21.0, row.cy(), t.t3);
            d.p.theme_text(Face::Ui, 13.0, row.x + 36.0, row.cy(), &def.name, t.t0, row.w - 110.0);
            d.p.theme_text_right(Face::Ui, 12.0, row.right() - 12.0, row.cy(), state, t.t3);
            d.hline(row.x, row.bottom() - 1.0, row.w);
        }
        if open {
            for line in def.text.lines() {
                y += d.para(Face::Mono, 11.5, view.x + 24.0, y, view.w - 48.0, line, t.t2);
            }
            let mut right = row.right() - 12.0;
            let label = if pg.community_uses(def) { "Stop using" } else { "Use this cleaner" };
            d.button_left_of(&mut right, y + 17.0, 26.0, label, None, Kind::Secondary, Hit::CommunityUse(def.id.clone()), can_edit);
            y += 36.0;
        }
    }
    y
}

fn proposed_list(pg: &CleanersPage, d: &mut D, view: Rect, mut y: f32) -> f32 {
    let t = d.t;
    let m = &pg.memory;
    let intro = "Approved cleaners appear in Cleaners after it checks again. To clean anything, tick it, review what will go, and confirm.";
    y += 10.0 + d.para(Face::Ui, 12.0, view.x + 12.0, y + 10.0, view.w - 24.0, intro, t.t2) + 10.0;
    d.hline(view.x, y - 1.0, view.w);
    if m.cleaner_proposals.is_empty() {
        return empty_line(d, view, y, "The AI has proposed no cleaner.");
    }
    for p in &m.cleaner_proposals {
        let c = &p.cleaner;
        // as matched with the read, not on this draw
        let now = match pg.own.as_ref().map(|_| pg.derived().proposals.get(&c.id).copied().flatten()) {
            Some(Some((0, _))) => "Matches nothing in this read now".to_string(),
            Some(Some((n, b))) => format!("Matches {} in {n} {} now", size(b), if n == 1 { "part" } else { "parts" }),
            _ => "Can't be matched against this read".to_string(),
        };
        let r = Rect::new(view.x, y, view.w, 40.0);
        let room = (r.right() - 12.0 - 8.0 - (r.x + 12.0)).max(0.0);
        let nw = d.p.theme_text(Face::Semibold, 13.0, r.x + 12.0, r.cy(), &c.name, t.t0, room * 0.5);
        d.p.theme_text(Face::Ui, 12.0, r.x + 24.0 + nw, r.cy(), &now, t.t3, (room - nw - 12.0).max(0.0));
        y = r.bottom();
        for part in &c.parts {
            d.dot(view.x + 30.0, y + 9.0, risk_colour(&t, part.risk));
            let h = d.para(Face::Ui, 12.0, view.x + 42.0, y, view.w - 54.0, &format!("{}: {}", part.title, part.why), t.t2);
            y += h + 2.0;
            let h = d.para(Face::Mono, 11.5, view.x + 42.0, y, view.w - 54.0, &part.paths.join("   "), t.t3);
            y += h + 6.0;
            if !part.cost.is_empty() {
                y += d.para(Face::Ui, 12.0, view.x + 42.0, y, view.w - 54.0, &part.cost, t.t2) + 4.0;
            }
            let behaviour = match part.closed {
                sprawl_advisor::cleaners::Closed::Must => "Close the application before cleaning.",
                sprawl_advisor::cleaners::Closed::Warn => "Files in use are skipped.",
                sprawl_advisor::cleaners::Closed::No => "",
            };
            if !behaviour.is_empty() {
                y += d.para(Face::Ui, 12.0, view.x + 42.0, y, view.w - 54.0, behaviour, t.t2) + 4.0;
            }
        }
        if !p.note.is_empty() {
            y += d.para(Face::Ui, 12.0, view.x + 12.0, y, view.w - 26.0, &p.note, t.t2) + 5.0;
        }
        let mut k = crate::kit::Kit { p: d.p, pal: d.pal, t: d.t, hc: d.hc, hits: Vec::new(), hover: d.hover.clone(), held: d.held.clone() };
        let disabled = pg.frozen().is_some() || pg.cleanup.is_reviewing() || !pg.policy.persist || !pg.policy.profile;
        y = crate::ai_proposals::buttons(&mut k, view, y + 4.0,
            crate::ai_proposals::Item::Cleaner(std::rc::Rc::new(p.clone())), disabled);
        d.hits.extend(k.hits);
        d.hline(view.x, y + 3.0, view.w);
        y += 6.0;
    }
    y
}

fn unknown_list(pg: &CleanersPage, d: &mut D, view: Rect, mut y: f32) -> f32 {
    let t = d.t;
    let list = pg.unclaimed();
    let intro = "These large AppData folders belong to applications that a cleaner hasn't identified. The AI can look at them and propose cleaners for you to review.";
    y += 10.0 + d.para(Face::Ui, 12.0, view.x + 12.0, y + 10.0, view.w - 24.0, intro, t.t2) + 10.0;
    d.hline(view.x, y - 1.0, view.w);
    if list.is_empty() {
        return empty_line(d, view, y, "Every big folder in your AppData has a cleaner, or none was read yet.");
    }
    if pg.policy.profile {
        let mut left = view.x + 12.0;
        d.button_flow(&mut left, &mut y, view.x + 12.0, view.right() - 12.0, 26.0, "Explain applications with AI",
            Some(glyph::SPARK), Kind::Secondary, crate::ask_ai::Hit::ExplainApps.into());
        y += 32.0;
    }
    for (path, bytes) in list {
        let r = Rect::new(view.x, y, view.w, PART_H);
        d.p.theme_text(Face::Mono, 12.0, r.x + 12.0, r.cy(), &pg.shown_text(&path.display().to_string()), t.t2, r.w - 130.0);
        d.p.theme_text_right(Face::Ui, 13.0, r.right() - 12.0, r.cy(), &size(*bytes), t.t1);
        d.hline(r.x, r.bottom() - 1.0, r.w);
        y = r.bottom();
    }
    y
}

// ---- the details pane --------------------------------------------------------------------

fn side_draw(pg: &mut CleanersPage, d: &mut D, side: Rect, geo: &mut Geo, caret_on: bool) {
    let old = d.p.clip(side);
    // The pane's head: Details and Ask the AI.
    let head_cy = side.y + HEAD_H / 2.0;
    let segs = [Segment::new("Details"), Segment::new("Ask the AI").with_icon(glyph::SPARK)];
    let sw = segments::underline_width(d.p, &segs);
    let sr = Rect::new(side.x + 12.0, head_cy - segments::SEGMENT_H / 2.0, sw, segments::SEGMENT_H);
    let tab_of = |hit: &Option<Hit>| match hit {
        Some(Hit::PaneDetails) => Some(0),
        Some(Hit::PaneAsk) => Some(1),
        _ => None,
    };
    let hovered = tab_of(&d.hover);
    let pal = d.pal;
    let state = segments::UnderlineState { selected: Some(usize::from(pg.ask)), hovered,
        pressed: tab_of(&d.held).filter(|held| Some(*held) == hovered), focused: None };
    let rects = crate::theme_style::Style::current().draw_tabs(d.p, &pal, sr, &segs, state, mdshared_ui::anim::Id::new("Cleaners detail tabs"));
    if let (Some(a), Some(b)) = (rects.first(), rects.get(1)) {
        d.hits.push((*a, Hit::PaneDetails));
        d.hits.push((*b, Hit::PaneAsk));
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
        _ if pg.ask => {
            let mut k = crate::kit::Kit { p: d.p, pal: d.pal, t: d.t, hc: d.hc, hits: Vec::new(), hover: d.hover.clone(), held: d.held.clone() };
            let pending = (pg.memory.proposals.len(), pg.memory.cleaner_proposals.len());
            let end = crate::ask_ai_draw::pane(&mut k, view, y0, &mut pg.ai, &sprawl_shell::advisor_logic::CL_EXAMPLES, caret_on, false, pg.policy.profile, pending, None);
            d.hits.extend(k.hits);
            end
        }
        Some(Sel::Part(_)) => match pg.sel_row() {
            Some((c, p)) => part_details(pg, d, x, y0, w, c, p),
            None => placeholder(d, view, y0),
        },
        Some(Sel::Privacy(k)) => match pg.privacy_by_key(k) {
            Some(i) => privacy_details(pg, d, x, y0, w, i),
            None => placeholder(d, view, y0),
        },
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
    d.button_left_of(&mut right, y + 12.0, 26.0, "Close", None, Kind::Secondary, Hit::PreviewClose, None);
    match &pg.preview {
        Some(PreviewRun::Done(items, keys)) => {
            let bytes: u64 = items.iter().filter_map(|it| it.got.as_ref()).map(|g| g.bytes).sum();
            let files: u64 = items.iter().filter_map(|it| it.got.as_ref()).map(|g| g.files).sum();
            let head = format!("{} {} would go, {}", thousands(files), if files == 1 { "file" } else { "files" }, size(bytes));
            y += d.para(Face::Semibold, 15.0, x, y, (right - x - 8.0).max(1.0), &head, t.t0).max(24.0) + 6.0;
            y += d.para(Face::Ui, 12.5, x, y, w, "Counted now by the clean-up's own tests: what is protected, kept by you, or new since the read stays. Nothing was deleted.", t.t2) + 6.0;
            if pg.preview_stale(items, keys) {
                y += d.para(Face::Ui, 12.5, x, y, w, crate::cleaners_page::PREVIEW_STALE, t.warn) + 6.0;
            }
            for it in items {
                let what = match &it.got {
                    Some(g) => format!("{}, {}", sprawl_shell::format::plural(g.files, "file"), size(g.bytes)),
                    None => "its program decides".into(),
                };
                let ww = d.p.theme_measure(Face::Ui, 12.5, &what);
                d.p.theme_text_right(Face::Ui, 12.5, x + w, y + 9.0, &what, t.t2);
                d.p.theme_text(Face::Ui, 12.5, x, y + 9.0, &pg.shown_text(&it.title), t.t1, (w - ww - 10.0).max(0.0));
                y += 21.0;
            }
            let mut biggest: Vec<&(std::path::PathBuf, u64)> = items.iter().filter_map(|it| it.got.as_ref()).flat_map(|g| g.biggest.iter()).collect();
            biggest.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
            if !biggest.is_empty() {
                y = details_lab(d, x, y, "The biggest of them");
            }
            for (path, b) in biggest.into_iter().take(PREVIEW_FILES) {
                let sz = size(*b);
                let sw = d.p.theme_measure(Face::Ui, 12.0, &sz);
                d.p.theme_text_right(Face::Ui, 12.0, x + w, y + 8.0, &sz, t.t2);
                d.p.theme_text(Face::Mono, 11.5, x, y + 8.0, &pg.shown_text(&path.display().to_string()), t.t2, (w - sw - 10.0).max(0.0));
                y += 18.0;
            }
            y
        }
        _ => {
            d.p.theme_text(Face::Semibold, 15.0, x, y + 12.0, "Counting what would go...", t.t0, (right - x - 8.0).max(1.0));
            y += 30.0;
            y + d.para(Face::Ui, 12.5, x, y, w, "Nothing is deleted: this only looks.", t.t2)
        }
    }
}

fn placeholder(d: &mut D, view: Rect, y0: f32) -> f32 {
    placeholder_text(d, view, y0, "Pick a part to see what it is, what cleaning it costs, where it is and whether its application is open. Nothing goes before you review it and confirm.")
}

fn placeholder_text(d: &mut D, view: Rect, y0: f32, text: &str) -> f32 {
    let t3 = d.t.t3;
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
    d.p.theme_text(Face::Ui, 12.5, x, y + 9.0, name, t3, 92.0);
    // a path breaks after a backslash, as the mockup's <wbr> lets it, else anywhere
    let text = if face == Face::Mono { text.replace('\\', "\\\u{200B}") } else { text.to_string() };
    let h = d.p.paragraph_wrapped(face, if face == Face::Mono { 12.0 } else { 12.5 }, x + 104.0, y, (w - 104.0).max(1.0), &text, c, mdshared_ui::gfx::Wrap::Anywhere);
    y + h.max(18.0) + 7.0
}

fn title_line(d: &mut D, x: f32, y: f32, w: f32, title: &str, right: &str) -> f32 {
    let t0 = d.t.t0;
    let rw = d.p.theme_measure(Face::Semibold, 15.0, right);
    d.p.theme_text_right(Face::Semibold, 15.0, x + w, y + 10.0, right, t0);
    let h = d.para(Face::Semibold, 15.0, x, y, (w - rw - 12.0).max(1.0), title, t0);
    y + h.max(20.0)
}

/// A link in a fact's right column after `tw` of text, or on the line under it when it
/// doesn't fit: the y under it.
#[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
fn fact_link(d: &mut D, x: f32, y: f32, w: f32, tw: f32, link: &str, hit: Hit) -> f32 {
    let t = d.t;
    let lw = d.p.theme_measure(Face::Ui, 12.5, link);
    let hot = d.hover.as_ref() == Some(&hit);
    let (lx, ly) = if x + 104.0 + tw + 8.0 + lw <= x + w { (x + 104.0 + tw + 8.0, y) } else { (x + 104.0, y + 18.0) };
    d.p.theme_text(Face::Ui, 12.5, lx, ly + 9.0, link, if hot { t.t0 } else { t.link }, lw + 1.0);
    d.hits.push((Rect::new(lx - 2.0, ly, lw + 4.0, 18.0), hit));
    ly + 25.0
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
    // the tags: its risk as checked, a tip or privacy, its application open
    y = d.tags(x, y + 6.0, w, &pg.part_tags(p)) + 2.0;
    y = details_lab(d, x, y, "What it is");
    y += d.para(Face::Ui, 12.5, x, y, w, if p.why.is_empty() { "No description." } else { &p.why }, t.t1);
    y = details_lab(d, x, y, "If it goes");
    let risk = pg.part_risk(p);
    let cost = if !p.cost.is_empty() {
        p.cost.as_str()
    } else if p.info {
        "Sprawl doesn't clean this itself: it is a tip."
    } else if risk == Risk::Green {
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
            d.p.theme_text(Face::Ui, 12.0, x + 104.0, y - 2.0, &line, t.t3, w - 104.0);
            y += 16.0;
        }
    }
    // the application being open
    let open = p.findings.first().and_then(|&i| pg.app_open(&r.findings[i]));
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
        let text = if days == 0 { "Everything in it goes.".to_string() } else { format!("What changed in the last {} stays.", sprawl_shell::format::plural(days as u64, "day")) };
        let tw = d.p.theme_text(Face::Ui, 12.5, x + 104.0, y + 9.0, &text, t.t1, w - 104.0);
        d.p.theme_text(Face::Ui, 12.5, x, y + 9.0, "Keeps", t.t3, 92.0);
        y = fact_link(d, x, y, w, tw, "Keep more days", Hit::KeepMore);
    }
    // where the cleaner comes from, and its definition
    if let Some(dd) = def {
        let from = if dd.builtin { "Sprawl's built-in cleaners".to_string() } else { dd.pack.clone() };
        let tw = d.p.theme_text(Face::Ui, 12.5, x + 104.0, y + 9.0, &from, t.t1, w - 104.0);
        d.p.theme_text(Face::Ui, 12.5, x, y + 9.0, "From", t.t3, 92.0);
        let showing = pg.definitions.contains(&c.id);
        y = fact_link(d, x, y, w, tw, if showing { "Hide the definition" } else { "Show the definition" }, Hit::Definition);
        if showing {
            let shade = mix(d.pal.pane, t.t0, 0.06);
            let h = d.p.paragraph_height(Face::Mono, 11.5, w - 20.0, &dd.text);
            d.p.rbox(Rect::new(x, y, w, h + 16.0), 5.0, shade);
            d.p.paragraph(Face::Mono, 11.5, x + 10.0, y + 8.0, w - 20.0, &dd.text, t.t1);
            y += h + 24.0;
        }
    }
    // the buttons, on as many lines as they need
    let showing_files = pg.files.as_deref() == Some(p.key.as_str());
    let (mut left, mut top) = (x, y + 4.0);
    let mut any = false;
    if bytes > 0 {
        let label = if showing_files { "Hide the folder's biggest files" } else { "Show the folder's biggest files" };
        d.button_flow(&mut left, &mut top, x, x + w, 30.0, label, Some(glyph::OUTLINE), Kind::Secondary, Hit::Files);
        any = true;
    }
    if !p.findings.is_empty() {
        d.button_flow(&mut left, &mut top, x, x + w, 30.0, "Show in Explorer", Some(glyph::OPEN_WITH), Kind::Secondary, Hit::Explorer);
        if pg.policy.profile && p.class == sprawl_advisor::cleaners::Class::Space {
            d.button_flow(&mut left, &mut top, x, x + w, 30.0, "Ask about this part", Some(glyph::SPARK), Kind::Secondary, crate::ask_ai::Hit::ExplainPart.into());
        }
        any = true;
    }
    y = if any { top + 30.0 + 6.0 } else { y + 4.0 };
    if let Some(reply) = pg.ai.row_reply(&p.key) {
        y = details_lab(d, x, y, "AI reply");
        y += d.p.paragraph(Face::Ui, 12.5, x, y, w, reply, t.t1) + 4.0;
        y += d.p.paragraph(Face::Ui, 12.0, x, y, w, crate::ask_ai_draw::REPLY_CHECK, t.t3) + 6.0;
    }
    if showing_files && bytes > 0 {
        y = biggest_files(pg, d, x, y + 6.0, w, p);
    }
    y
}

/// The folder's biggest files and how many it holds (1.0.16's `part_files`), as worked out
/// when they were asked for. They are what the folder holds now, not what a clean-up would
/// take (one that keeps the last days takes less).
fn biggest_files(pg: &CleanersPage, d: &mut D, x: f32, mut y: f32, w: f32, p: &sprawl_shell::cleaners_rows::PartRow) -> f32 {
    let t = d.t;
    let gen = pg.report().map(|r| r.tree);
    let Some((_, _, count, top)) = pg.files_list.as_ref().filter(|(k, g, _, _)| *k == p.key && Some(*g) == gen) else { return y };
    y = details_lab(d, x, y, &format!("The folder's biggest files ({} in all)", sprawl_shell::format::thousands(*count)));
    for (name, bytes) in top {
        d.p.theme_text(Face::Mono, 12.0, x, y + 9.0, name, t.t2, w - 90.0);
        d.p.theme_text_right(Face::Ui, 12.0, x + w, y + 9.0, &size(*bytes), t.t2);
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
    // privacy wording, never a space label
    y = d.tags(x, y + 6.0, w, &pg.privacy_tags(f)) + 2.0;
    y = details_lab(d, x, y, "What it is");
    y += d.para(Face::Ui, 12.5, x, y, w, if why.is_empty() { "No description." } else { why }, t.t1);
    y = details_lab(d, x, y, "If it goes");
    y += d.para(Face::Ui, 12.5, x, y, w, if cost.is_empty() { "Its definition doesn't say." } else { cost }, t.t1);
    y = details_lab(d, x, y, "Facts");
    y = fact(d, x, y, w, "Where", &pg.shown_text(&f.path.display().to_string()), Face::Mono, t.t1);
    let in_use = match pg.app_open(f) {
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
        y += d.p.paragraph_wrapped(Face::Ui, 12.5, x, y, w, &pg.shown_text(&text), t.t1, mdshared_ui::gfx::Wrap::Anywhere);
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

fn shared_bar(pg: &CleanersPage, d: &mut D, bar: Rect, geo: &mut Geo) -> f32 {
    let t = d.t;
    let ground = Rect::new(bar.x + 1.0, bar.y, bar.w - 2.0, bar.h - 1.0);
    d.p.fill(ground, t.rowopen);
    d.hline(bar.x, bar.y, bar.w);
    let cy = bar.cy();
    let (picked, privacy, bytes, up_to, _) = pg.ticked_sum();
    let none = picked == 0 && privacy == 0;
    let have = pg.report().is_some();
    let (_, safe_bytes, safe_up_to) = pg.safe();
    // what each piece takes, to know what fits
    let names = ["Pick", "Review", "Clean"];
    let name_w: Vec<f32> = names.iter().enumerate().map(|(i, n)| d.p.theme_measure(if i == 0 { Face::Semibold } else { Face::Ui }, 12.5, n)).collect();
    let steps_w = 3.0 * 27.0 + name_w.iter().map(|w| w + 7.0).sum::<f32>() + 2.0 * 23.0 + 14.0;
    let steps_short = 3.0 * 27.0 + name_w[0] + 7.0 + 2.0 * 23.0 + 14.0;
    let bw = |d: &mut D, l: &str, k: Kind| d.button_w(l, None, k);
    let safe_short = "Tick the safe ones".to_string();
    let safe_long = if safe_bytes > 0 { format!("{safe_short} \u{b7} {}{}", if safe_up_to { "up to " } else { "" }, size(safe_bytes)) } else { safe_short.clone() };
    let lead = "Free at least";
    let gb_w = d.p.theme_measure(Face::Ui, 12.0, "GB");
    let lead_w = d.p.theme_measure(Face::Ui, 12.0, lead) + 10.0;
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
    let pieces = pg.bar_pieces();
    // the line asks for the room of its warnings, and of its first piece
    let kept: Vec<Piece> = pieces.iter().filter(|p| p.keep).cloned().collect();
    let first = pieces.first().map_or(0.0, |p| d.p.theme_measure(Face::Ui, 12.0, &p.text));
    let title_w = d.p.theme_measure(Face::Semibold, 15.0, &title).max(d.p.theme_measure(Face::Ui, 12.0, &joined(&kept))).max(first) + 8.0;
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
                d.p.theme_text_center(Face::Semibold, 11.0, circle, "1", on);
            } else {
                d.p.outline(circle, 10.0, t.t3);
                d.p.theme_text_center(Face::Semibold, 11.0, circle, &(i + 1).to_string(), t.t3);
            }
            x = circle.right() + 7.0;
            if now || fit.step_names {
                let tw = d.p.theme_text(if now { Face::Semibold } else { Face::Ui }, 12.5, x, cy, name, if now { t.t0 } else { t.t3 }, 80.0);
                x += tw + 7.0;
            }
            if i < 2 {
                d.p.fill(Rect::new(x, cy - 0.5, 16.0, 1.0), mix(t.rowopen, t.t3, 0.6));
                x += 16.0 + 7.0;
            }
        }
        d.vline(x + 4.0, bar.y + 14.0, bar.h - 28.0);
        x += 14.0;
    }
    // from the right: Review, Preview, the goal, Untick all, Tick the safe ones
    let mut right = bar.right() - 16.0;
    d.button_left_of(&mut right, cy, 34.0, &review, None, Kind::Primary, Hit::Review, none.then_some(WHY_NOTHING_TICKED));
    d.vline(right - 2.0, bar.y + 16.0, bar.h - 32.0);
    right -= 12.0;
    let counting = matches!(pg.preview, Some(sprawl_shell::cleaners_logic::PreviewRun::Counting(_)));
    let preview_why = if counting { Some(WHY_COUNTING) } else if picked == 0 { Some(WHY_NOTHING_TICKED) } else { None };
    d.button_left_of(&mut right, cy, 30.0, "Preview", None, Kind::Secondary, Hit::Preview, preview_why);
    let not_read = (!have).then_some(WHY_NOT_READ);
    d.button_left_of(&mut right, cy, 30.0, "Tick", None, Kind::Secondary, Hit::GoalTick, not_read);
    d.p.theme_text(Face::Ui, 12.0, right - gb_w, cy, "GB", t.t2, gb_w + 1.0);
    right -= gb_w + 8.0;
    let goal = Rect::new(right - 64.0, cy - 15.0, 64.0, 30.0);
    geo.goal = goal;
    right = goal.x - 8.0;
    if fit.lead {
        let lw = lead_w - 10.0;
        d.p.theme_text(Face::Ui, 12.0, right - lw, cy, lead, t.t2, lw + 1.0);
        right -= lead_w;
    }
    d.vline(right, bar.y + 16.0, bar.h - 32.0);
    right -= 10.0;
    if !none {
        d.button_left_of(&mut right, cy, 30.0, "Untick all", None, Kind::Subtle, Hit::Untick, None);
    }
    let safe_label = if fit.safe_size { safe_long } else { safe_short };
    d.button_left_of(&mut right, cy, 30.0, &safe_label, None, Kind::Secondary, Hit::TickSafe, not_read);
    // what is ticked, in the room left; its warnings are never what is cut to fit
    let room = (right - 8.0 - x).max(0.0);
    d.p.theme_text(Face::Semibold, 15.0, x, cy - 9.0, &title, t.t0, room);
    let (shown, fits) = fit_pieces(&mut |s| d.p.theme_measure(Face::Ui, 12.0, s), &pieces, room);
    if fits {
        let _drawn = d.pieces(x, cy + 10.0, &shown, room);
        #[cfg(test)]
        { geo.bar_message = (_drawn, 0.0); }
        return bar.y;
    }
    // Give warnings and reasons the full width when the controls take their inline room.
    let width = (bar.w - 32.0).max(1.0);
    let wrap = mdshared_ui::gfx::Wrap::Anywhere;
    let text = joined(&shown);
    let height = d.p.paragraph_height_wrapped(Face::Ui, 12.0, width, &text, wrap);
    let extra = height + 12.0;
    let top = bar.y - extra;
    d.p.fill(Rect::new(ground.x, top, ground.w, extra + 1.0), t.rowopen);
    d.hline(bar.x, top, bar.w);
    let x = bar.x + 16.0;
    if d.p.theme_measure(Face::Ui, 12.0, &text) <= width {
        d.pieces(x, top + 6.0 + height / 2.0, &shown, width);
    } else {
        let ink = if shown.iter().any(|p| matches!(p.tone, Tone::Warn | Tone::Note)) { t.warn } else { t.t2 };
        d.p.paragraph_wrapped(Face::Ui, 12.0, x, top + 6.0, width, &text, ink, wrap);
    }
    #[cfg(test)]
    { geo.bar_message = (text, extra); }
    top
}
