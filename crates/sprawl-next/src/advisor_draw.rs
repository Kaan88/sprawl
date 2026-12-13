//! The Advisor page's layout and drawing (`advisor_page` holds the state). One function, [`draw`],
//! lays the page out in the pane and paints it as the port's mockup `adv-new` shows it: the
//! summary with its one total, bar and legend; the rail; the list with its groups; the pane with
//! Details and Ask the AI; and the bar with its three steps. The review sheet, the running state
//! and the result are the shared flow's (`flow_draw`), as on the Cleaners tab.
//!
//! The measures are the mockup's and the Cleaners page's (`cleaners_draw`): a 300 px rail of
//! 29 px rows, a 396 px pane, 40 px heads, 34 px group headings, 42 px rows, a 62 px bar.

use crate::theme_style::DrawTheme;
use mdshared_ui::controls::button::Kind;
use mdshared_ui::controls::checkbox::State as TickState;
use crate::theme_style::field;
use mdshared_ui::controls::stackbar::{self, Part as BarPart, StackLook};
use mdshared_ui::gfx::{mix, Face, Painter, Rect, Rgb};
use mdshared_ui::glyph;
use mdshared_ui::scroll;
use mdshared_ui::segments::{self, Segment};
use mdshared_ui::theme::Palette;
use sprawl_advisor::{Remedy, Source};
use sprawl_shell::advisor_findings::{risk_label, risk_words_for};
use sprawl_shell::cleanup_logic::{goes_to_bin, key, outcome, Fate};

use crate::advisor_page::{AdvisorPage, Entry, Geo, Group, Hit, Row};
use crate::ask_ai::Hit as AiHit;
use sprawl_shell::advisor_logic::Only;
use crate::kit::whole_sentences;
use crate::cleaners_draw::{tones, BAR_H, HEAD_H, RAIL_W, SIDE_W, SUMMARY_H};
use crate::flow_draw::{self, risk_colour, RunView};
use crate::kit::Kit;
use crate::listing::size;
use crate::tabs::Frame;

const GROUP_H: f32 = 34.0;
const ROW_H: f32 = 42.0;
const RAIL_ROW: f32 = 29.0;

type K<'a, 'p> = Kit<'a, 'p, Hit>;

/// Lays the page out in `pane` and paints it. A scroll offset left past the end by a change of
/// content or of the window's size is brought back before anything is hit: the page is then
/// drawn again over the window's card.
pub fn draw(pg: &mut AdvisorPage, p: &mut Painter, pane: Rect, f: &Frame) {
    pg.note_after_result();
    draw_once(pg, p, pane, f);
    if let Some(open) = pg.open_after_draw.take() {
        pg.act(&open);
        draw_once(pg, p, pane, f);
    }
    let geo = &pg.geo;
    let clamp = |off: &mut f32, content: f32, view: f32| {
        let most = (content - view).max(0.0);
        if *off > most || *off < 0.0 {
            *off = off.clamp(0.0, most);
            true
        } else {
            false
        }
    };
    let (lc, lh, sc, sh, rc, rh, shc, shh) = (geo.list_content, geo.list.h, geo.side_content, geo.side.h, geo.rail_content, geo.rail.h, geo.sheet_content, geo.sheet_list.h);
    let mut again = clamp(&mut pg.list_scroll, lc, lh);
    again |= clamp(&mut pg.side_scroll, sc, sh);
    again |= clamp(&mut pg.rail_scroll, rc, rh);
    again |= clamp(&mut pg.cl.borrow_mut().flow.sheet_scroll, shc, shh);
    if again {
        p.theme_frame(pane, 8.0, f.ink.card, f.pal.line);
        draw_once(pg, p, pane, f);
    }
}

fn draw_once(pg: &mut AdvisorPage, p: &mut Painter, pane: Rect, f: &Frame) {
    pg.sync_dropdowns();
    let pal = *f.pal;
    let t = tones(&pal, f.ink, f.high_contrast);
    let mut k = Kit { p, pal, t, hc: f.high_contrast, hits: Vec::new(), hover: pg.hover.clone(), held: pg.held().cloned() };
    let mut geo = Geo { gen: pg.report.as_ref().map(|r| r.tree), ..Geo::default() };
    let summary = Rect::new(pane.x, pane.y, pane.w, SUMMARY_H);
    let bar = Rect::new(pane.x, pane.bottom() - BAR_H, pane.w, BAR_H);
    let body = Rect::new(pane.x, summary.bottom(), pane.w, (bar.y - summary.bottom()).max(0.0));
    let rail = Rect::new(body.x, body.y, RAIL_W.min(body.w * 0.3), body.h);
    let side = Rect::new(body.right() - SIDE_W.min(body.w * 0.34), body.y, SIDE_W.min(body.w * 0.34), body.h);
    let list = Rect::new(rail.right(), body.y, (side.x - rail.right()).max(0.0), body.h);

    let cl = pg.cl.clone();
    let cl = cl.borrow();
    let running = cl.cleanup.running().map(RunView::of).or_else(|| pg.demo_run.clone());
    let done = cl.cleanup.done().is_some();
    summary_bar(pg, &mut k, summary, done, &mut geo);
    k.hline(pane.x + 1.0, summary.bottom() - 1.0, pane.w - 2.0);
    rail_draw(pg, &mut k, rail, &mut geo);
    k.vline(rail.right() - 1.0, rail.y, rail.h);
    list_draw(pg, &mut k, list, &mut geo);
    // the list is dimmed while the clean-up runs
    if running.is_some() {
        let ground = k.pal.pane;
        k.p.rbox_a(list, 0.0, ground, 0.45);
    }
    k.vline(side.x, side.y, side.h);
    // the run and the result in the pane, under its head (Details stays the tab on show)
    // the pane scrolls (Put back and Check again are always reachable), with what the flow said
    // last at its top
    let view = Rect::new(side.x + 1.0, side.y + HEAD_H, side.w - 1.0, (side.h - HEAD_H).max(0.0));
    // what a press on a disabled control said (why), over what the flow said last
    let said = flow_draw::said_with(pg.note.as_deref(), cl.flow.said.as_deref());
    let said = said.as_deref();
    let flow_content = if let Some(run) = &running {
        side_head(pg, &mut k, side, false);
        let old = k.p.clip(view);
        let c = flow_draw::run_pane(&mut k, view, run, cl.flow.started_at, said, pg.side_scroll);
        k.p.restore(old);
        flow_draw::run_bar(&mut k, bar, run, cl.flow.stop_pressed);
        Some(c)
    } else if let Some(d) = cl.cleanup.done() {
        side_head(pg, &mut k, side, false);
        let old = k.p.clip(view);
        let mut c = flow_draw::done_pane(&mut k, view, d, &cl.flow.lines, cl.flow.started_at, cl.flow.ended_at, said, pg.note_below.as_deref(), pg.side_scroll);
        if cl.policy.profile {
            let first = k.hits.len();
            crate::ask_ai_draw::button(&mut k, view.x + 12.0, view.y + c - pg.side_scroll, view.w - 26.0, "Find more with AI", AiHit::More);
            k.clip_hits(first, view);
            c += 36.0;
        }
        k.p.restore(old);
        flow_draw::done_bar(&mut k, bar, d, cl.flow.free_after);
        Some(c)
    } else {
        None
    };
    if let Some(c) = flow_content {
        geo.side = view;
        geo.side_content = c;
        if let Some((track, thumb)) = scroll::scrollbar(Rect::new(view.right() - 10.0, view.y, 10.0, view.h), c, view.h, pg.side_scroll) {
            scroll::draw_scrollbar(k.p, &pal, track, thumb, k.hover == Some(Hit::SideBar));
            geo.side_bar = Some((track, thumb));
            k.hits.push((track, Hit::SideBar));
        }
    } else {
        side_draw(pg, &mut k, side, &mut geo, f.view.caret_on && f.focused);
        pick_bar(pg, &mut k, bar, &mut geo, cl.flow.said.as_deref());
    }
    // the goal box, with its own text and caret
    let goal = geo.goal;
    if goal.w > 0.0 {
        let look = field::Look { focused: pg.goal_focused, high_contrast: k.hc, ..field::Look::default() };
        let gpal = Palette { field: f.ink.ground, ..pal };
        field::draw(k.p, &gpal, goal, &mut pg.goal, look, f.view.caret_on && pg.goal_focused);
        k.hits.push((goal, Hit::Goal));
    }
    // Remembered's preference box, in the list, under its scroll
    let pref = geo.pref;
    if pref.w > 0.0 && pref.bottom() > geo.list.y && pref.y < geo.list.bottom() {
        let old = k.p.clip(geo.list);
        let look = field::Look { focused: pg.pref_focused, high_contrast: k.hc, ..field::Look::default() };
        let gpal = Palette { field: f.ink.ground, ..pal };
        field::draw(k.p, &gpal, pref, &mut pg.pref, look, f.view.caret_on && pg.pref_focused);
        k.p.restore(old);
    } else {
        geo.pref = Rect::default();
    }
    // the review, as a sheet over the page
    let sheet_open = cl.cleanup.is_reviewing() && cl.flow.origin == Some(crate::clean_flow::Origin::Advisor) && cl.cleanup.running().is_none();
    if sheet_open {
        if let Some(a) = pg.active() {
            let review = crate::clean_flow::review(&cl.cleanup, &a, &cl.memory, cl.recycle_on, cl.procs.as_ref().map(|(_, p)| p), std::time::SystemTime::now(), &cl.flow.privacy_shown);
            let shown = |s: &str| shown_text(pg, s);
            let scan_again = !cl.flow.file_op && pg.review_scan_root().is_some();
            let sg = flow_draw::sheet(&mut k, pane, &review, &cl.cleanup, cl.recycle_on, cl.flow.sheet_scroll, cl.flow.free, &cl.flow.drive, cl.flow.said.as_deref(), &shown, scan_again);
            geo.sheet_list = sg.view;
            geo.sheet_content = sg.content;
            geo.sheet_bar = sg.bar;
            geo.sheet_gen = Some(cl.flow.sheet_gen);
        }
    }
    geo.hits = k.hits;
    drop(cl);
    // an open list follows its field (the window was resized under it)
    pg.sort_dd.set_field(geo.sort_field);
    pg.show_dd.set_field(geo.show_field);
    pg.more_dd.set_field(geo.more_field);
    pg.geo = geo;
}

/// A text with paths in it as a picture shows it: the fixture's folder that stands for the
/// system drive (`SystemDrive` naming a folder) is written as `C:` (as the Cleaners page does).
pub fn shown_text(pg: &AdvisorPage, text: &str) -> String {
    match std::env::var("SystemDrive") {
        Ok(sys) if pg.picture && sys.len() > 2 => text.replace(&sys, "C:"),
        _ => text.to_string(),
    }
}

fn drive(pg: &AdvisorPage) -> String {
    pg.whole.as_ref().map(|t| shown_text(pg, &crate::clean_flow::drive_of(&t.root_path))).unwrap_or_default()
}

// ---- the summary -----------------------------------------------------------------------------

fn summary_bar(pg: &AdvisorPage, k: &mut K, r: Rect, done: bool, geo: &mut Geo) {
    let t = k.t;
    let x = r.x + 16.0;
    let right = r.right() - 16.0;
    let cy = r.y + 26.0;
    let mut at = right;
    // Check again: disabled, and saying why, while it can't look now
    let why = if let Some(why) = pg.frozen() {
        Some(why)
    } else if pg.blocked.is_some() {
        pg.blocked
    } else if pg.analysing() || pg.scanning || pg.whole.is_none() {
        Some("The Advisor looks at the scan once it is done.")
    } else {
        None
    };
    let cr = k.button_left_of(&mut at, cy, 28.0, "Check again", Some(glyph::RELOAD), Kind::Secondary, Hit::Check, why.is_some());
    if let Some(why) = why.filter(|_| pg.whole.is_some()) {
        k.hits.push((cr, Hit::Why(why.into())));
    }
    // More: Find duplicate files and Compare options, beside Check again
    at -= crate::advisor_more_draw::more(pg, k, at, cy, geo);
    if let Some(why) = pg.blocked {
        k.p.theme_text(Face::Ui, 15.0, x, cy, why, t.t2, at - x - 12.0);
        return;
    }
    if pg.report.is_none() {
        let msg = if pg.whole.is_none() {
            "Scan a drive or a folder: the Advisor looks at the scan on screen."
        } else if pg.scanning {
            "The Advisor looks at the scan once it is done."
        } else {
            "Looking at the scan..."
        };
        k.p.theme_text(Face::Ui, 15.0, x, cy, msg, t.t2, at - x - 12.0);
        if pg.analysing() {
            let phase = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()) % 1600) as f32 / 1600.0;
            let pal = k.pal;
            mdshared_ui::slider::draw_progress_indeterminate_at(k.p, &pal, Rect::new(x, r.y + 48.0, right - x, 6.0), Some(phase));
        }
        return;
    }
    let tot = pg.totals();
    let head = size(tot.can_clean());
    let w = k.p.theme_text(Face::Semibold, 20.0, x, cy, &head, t.t0, at - x);
    let rest = format!("can {}be cleaned from {}", if done { "still " } else { "" }, drive(pg));
    k.p.theme_text(Face::Ui, 15.0, x + w + 10.0, cy + 1.0, &rest, t.t2, (at - x - w - 10.0).max(0.0));
    if let Some(when) = pg.checked_at {
        let line = format!("Checked {}", crate::cleaners_page::minutes_ago(when));
        k.p.theme_text_right(Face::Ui, 12.0, at - 4.0, cy, &line, t.t3);
    }
    // one bar: what can be cleaned by what it costs, and what needs administrator as stripes
    let values = [size(tot.safe.1), size(tot.slow.1), size(tot.own.1), size(tot.admin.1)];
    let parts = [
        BarPart::new(tot.safe.1 as f32, t.good, "Safe to delete", &values[0]),
        BarPart::new(tot.slow.1 as f32, t.warn, "Takes time to get back", &values[1]),
        BarPart::new(tot.own.1 as f32, t.alert, "Your own files", &values[2]),
        BarPart::new(tot.admin.1 as f32, t.t3, "As administrator", &values[3]).hatched(),
    ];
    let live: Vec<BarPart> = parts.iter().copied().filter(|p| p.weight > 0.0).collect();
    let pal = k.pal;
    let bar = Rect::new(x, r.y + 46.0, right - x, 12.0);
    stackbar::draw_with(k.p, &pal, bar, &live, &StackLook::default().high_contrast(k.hc).track(t.line));
    // the legend, then what is counted elsewhere, named
    let ly = r.y + 75.0;
    let mut lx = x;
    for part in &live {
        let label = format!("{} ", part.label);
        if part.hatch {
            k.p.hatch(Rect::new(lx, ly - 4.5, 9.0, 9.0), 2.0, mdshared_ui::gfx::Hatch::new(t.t3).pitch(5.0).stroke(2.0));
        } else {
            k.dot(lx + 4.5, ly, part.fill);
        }
        lx += 15.0;
        lx += k.p.theme_text(Face::Ui, 12.0, lx, ly, &label, t.t2, 400.0);
        lx += k.p.theme_text(Face::Semibold, 12.0, lx, ly, part.value, t.t0, 200.0);
        if part.hatch {
            lx += k.p.theme_text(Face::Ui, 12.0, lx, ly, " more", t.t2, 100.0);
        }
        lx += 18.0;
    }
    let mut elsewhere = Vec::new();
    if tot.caches.1 > 0 {
        elsewhere.push(format!("application caches ({}, in Cleaners)", size(tot.caches.1)));
    }
    if tot.build.1 > 0 {
        elsewhere.push(format!("build outputs ({})", size(tot.build.1)));
    }
    if !elsewhere.is_empty() {
        let text = format!("Not counted here: {}", elsewhere.join(", "));
        let room = (right - lx).max(0.0);
        let shown = k.p.elide(Face::Ui, 12.0, &text, room);
        k.p.theme_text_right(Face::Ui, 12.0, right, ly, &shown, t.t3);
    }
}

/// A tick, drawn disabled while the ticks are frozen (a clean-up or another file operation
/// runs, `frozen` why): a press on it then says why.
fn tick_or_why(k: &mut K, cx: f32, cy: f32, state: TickState, hit: Hit, frozen: Option<&str>) {
    k.tick(cx, cy, state, hit, frozen.is_none());
    if let Some(why) = frozen {
        k.hits.push((Rect::new(cx - 13.5, cy - 13.5, 27.0, 27.0), Hit::Why(why.into())));
    }
}

// ---- the rail ---------------------------------------------------------------------------------

enum Mark {
    None,
    Icon(&'static str),
    Dot(Rgb),
}

#[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
fn rail_row(pg: &AdvisorPage, k: &mut K, x: f32, y: f32, w: f32, e: Entry, mark: Mark, label: &str, count: &str, sz: &str, row_h: f32) -> f32 {
    let r = Rect::new(x, y, w, row_h);
    let hit = Hit::Rail(e);
    let t = k.t;
    if pg.entry == e {
        k.p.rbox(r, 6.0, t.rowopen);
        let accent = k.pal.accent;
        k.p.rbox(Rect::new(r.x, r.y + 8.0, 3.0, r.h - 16.0), 1.5, accent);
    } else if k.hover.as_ref() == Some(&hit) {
        let hover = k.pal.hover;
        k.p.rbox(r, 6.0, hover);
    }
    let mut lx = r.x + 10.0;
    let cy = r.cy();
    match mark {
        Mark::None => lx += 9.0,
        Mark::Dot(c) => {
            k.dot(lx + 4.5, cy, c);
            lx += 9.0;
        }
        Mark::Icon(g) => {
            k.p.icon(g, 14.0, lx + 7.0, cy, t.t3);
            lx += 14.0;
        }
    }
    lx += 9.0;
    let sw = 58.0f32.max(k.p.theme_measure(Face::Ui, 12.0, sz));
    let sx = r.right() - 10.0;
    k.p.theme_text_right(Face::Ui, 12.0, sx, cy, sz, t.t2);
    let cw = k.p.theme_measure(Face::Ui, 12.0, count);
    let cx = sx - sw - 8.0;
    k.p.theme_text_right(Face::Ui, 12.0, cx, cy, count, t.t3);
    let face = if pg.entry == e { Face::Semibold } else { Face::Ui };
    k.p.theme_text(face, 13.0, lx, cy, label, t.t1, (cx - cw - 6.0 - lx).max(0.0));
    k.hits.push((r, hit));
    r.bottom() + 2.0
}

fn rail_draw(pg: &AdvisorPage, k: &mut K, rail: Rect, geo: &mut Geo) {
    let x = rail.x + 8.0;
    let w = rail.w - 16.0;
    let old = k.p.clip(rail);
    // the rows close up when the rail is short for them, as the Cleaners page's do
    let rows = 15.0;
    let fixed = 10.0 + 3.0 * 22.0 + 2.0 * 10.0 + 9.0 + rows * 2.0 + 8.0;
    let row_h = ((rail.h - fixed) / rows).clamp(22.0, RAIL_ROW).floor();
    let y0 = rail.y + 10.0 - pg.rail_scroll;
    let mut y = y0;
    let first_hit = k.hits.len();
    let lab = |k: &mut K, y: &mut f32, text: &str, top: f32| {
        *y += top;
        k.lab(x + 10.0, *y + 7.0, text, w - 20.0);
        *y += 14.0 + 4.0;
    };
    let have = pg.report.is_some();
    let tot = pg.totals();
    let t = k.t;
    let n = |v: (usize, u64)| if have { v.0.to_string() } else { String::new() };
    let s = |v: (usize, u64)| if have && v.1 > 0 { size(v.1) } else { String::new() };
    lab(k, &mut y, "Sprawl can clean", 2.0);
    let all = (tot.safe.0 + tot.slow.0 + tot.own.0, tot.can_clean());
    y = rail_row(pg, k, x, y, w, Entry::All, Mark::Icon(glyph::OUTLINE), "Everything", &n(all), &s(all), row_h);
    y = rail_row(pg, k, x, y, w, Entry::Group(Group::Safe), Mark::Dot(t.good), Group::Safe.rail(), &n(tot.safe), &s(tot.safe), row_h);
    y = rail_row(pg, k, x, y, w, Entry::Group(Group::Slow), Mark::Dot(t.warn), Group::Slow.rail(), &n(tot.slow), &s(tot.slow), row_h);
    y = rail_row(pg, k, x, y, w, Entry::Group(Group::Own), Mark::Dot(t.alert), Group::Own.rail(), &n(tot.own), &s(tot.own), row_h);
    y = rail_row(pg, k, x, y, w, Entry::Group(Group::Admin), Mark::Icon(glyph::LOCK), Group::Admin.rail(), &n(tot.admin), &s(tot.admin), row_h);
    y = rail_row(pg, k, x, y, w, Entry::Group(Group::Left), Mark::Icon(glyph::FOLDER), Group::Left.rail(), &n(tot.left), &s(tot.left), row_h);
    y = rail_row(pg, k, x, y, w, Entry::Group(Group::Build), Mark::Icon(glyph::BOX), Group::Build.rail(), &n(tot.build), &s(tot.build), row_h);
    y = rail_row(pg, k, x, y, w, Entry::Caches, Mark::Icon(glyph::OPEN), "Application caches", &n(tot.caches), &s(tot.caches), row_h);
    lab(k, &mut y, "Do it yourself", 10.0);
    y = rail_row(pg, k, x, y, w, Entry::Group(Group::Uninstall), Mark::Icon(glyph::DOWNLOAD), Group::Uninstall.rail(), &n(tot.uninstall), &s(tot.uninstall), row_h);
    y = rail_row(pg, k, x, y, w, Entry::Group(Group::Howto), Mark::Icon(glyph::KEYBOARD), Group::Howto.rail(), &n(tot.howto), &s(tot.howto), row_h);
    lab(k, &mut y, "Worth knowing", 10.0);
    y = rail_row(pg, k, x, y, w, Entry::Group(Group::Know), Mark::Icon(glyph::INFO), Group::Know.rail(), &n(tot.know), &s(tot.know), row_h);
    y = rail_row(pg, k, x, y, w, Entry::Group(Group::Unseen), Mark::Icon(glyph::VIEW), Group::Unseen.rail(), "", "", row_h);
    let held = if have { tot.held.to_string() } else { String::new() };
    y = rail_row(pg, k, x, y, w, Entry::Group(Group::Held), Mark::Icon(glyph::SHIELD), Group::Held.rail(), &held, "", row_h);
    y += 6.0;
    k.hline(x + 6.0, y, w - 12.0);
    y += 9.0;
    y = rail_row(pg, k, x, y, w, Entry::Growth, Mark::Icon(glyph::RECENT), "Growth", "", "", row_h);
    y = rail_row(pg, k, x, y, w, Entry::Remembered, Mark::Icon(glyph::CLOCK), "Remembered", "", "", row_h);
    let _ = Mark::None;
    geo.rail = rail;
    geo.rail_content = y - y0 + 18.0;
    k.clip_hits(first_hit, rail);
    if let Some((track, thumb)) = scroll::scrollbar(Rect::new(rail.right() - 10.0, rail.y, 10.0, rail.h), geo.rail_content, rail.h, pg.rail_scroll) {
        let pal = k.pal;
        scroll::draw_scrollbar(k.p, &pal, track, thumb, k.hover == Some(Hit::RailBar));
        geo.rail_bar = Some((track, thumb));
        k.hits.push((track, Hit::RailBar));
    }
    k.p.restore(old);
}

// ---- the list ---------------------------------------------------------------------------------

fn list_draw(pg: &AdvisorPage, k: &mut K, list: Rect, geo: &mut Geo) {
    let t = k.t;
    let old = k.p.clip(list);
    let title = match pg.entry {
        Entry::All => "Everything Sprawl can clean",
        Entry::Group(Group::Uninstall) => Group::Uninstall.title(),
        Entry::Group(Group::Know) => Group::Know.title(),
        Entry::Group(g) => g.title(),
        Entry::Caches => "Application caches",
        Entry::Growth => "Growth",
        Entry::Remembered => "Remembered",
    };
    // the findings' lists have Sort, Show and More in their header, where the title was
    if matches!(pg.entry, Entry::All | Entry::Group(_)) && pg.report.is_some() && pg.blocked.is_none() {
        crate::advisor_more_draw::head(pg, k, Rect::new(list.x, list.y, list.w, HEAD_H), geo);
    } else {
        k.p.theme_text(Face::Semibold, 14.0, list.x + 12.0, list.y + HEAD_H / 2.0, title, t.t0, list.w - 24.0);
    }
    k.hline(list.x, list.y + HEAD_H - 1.0, list.w);
    let top = list.y + HEAD_H;
    let view = Rect::new(list.x, top, list.w, (list.bottom() - top).max(0.0));
    geo.list = view;
    let inner = k.p.clip(view);
    let y0 = view.y - pg.list_scroll;
    let first_hit = k.hits.len();
    let mut y = y0;
    let note = |k: &mut K, y: f32, text: &str| -> f32 {
        let t3 = k.t.t3;
        let h = k.p.paragraph_height(Face::Ui, 12.0, view.w - 24.0, text);
        k.para(Face::Ui, 12.0, view.x + 12.0, y + 8.0, view.w - 24.0, text, t3);
        k.hline(view.x, y + h + 15.0, view.w);
        y + h + 16.0
    };
    if pg.entry == Entry::Remembered {
        y = crate::advisor_remembered_draw::remembered(pg, k, view, y, geo);
        y = note(k, y, crate::advisor_page::COMPRESSED_HEAD);
        y = compressed_list(pg, k, view, y);
    } else if let Some(why) = pg.blocked {
        y = note(k, y, why);
    } else if pg.report.is_none() {
        y = note(k, y, if pg.whole.is_none() { "Nothing to look at yet: scan a drive or a folder." } else { "The findings come once the scan is looked at." });
    } else {
        match pg.entry {
            Entry::Group(Group::Uninstall) | Entry::Group(Group::Howto) => y = note(k, y, "Each finding explains what you can do and how much space it could free. A tip about a folder can be ticked with a second click on its box."),
            Entry::Group(Group::Know) => y = note(k, y, "Nothing to do here, or nothing safe to do. Listed so the space is accounted for."),
            Entry::Growth => y = crate::advisor_more_draw::growth(pg, k, view, y),
            Entry::Caches => y = note(k, y, "Application caches are ticked on the Cleaners tab."),
            _ => {}
        }
        let findings_list = matches!(pg.entry, Entry::All | Entry::Group(_));
        if findings_list {
            y = crate::advisor_more_draw::notes(pg, k, view, y);
        }
        let explains = matches!(pg.entry, Entry::All | Entry::Group(Group::Know)) && pg.only != Only::Compressed;
        if let Some(report) = pg.report.as_ref().filter(|_| explains) {
            let cl = pg.cl.borrow();
            let named = sprawl_advisor::memory::Named::new(&cl.memory.labels);
            let unknown: Vec<_> = report.unexplained.iter().filter(|(path, _)| !named.names(path)).take(5).collect();
            if !unknown.is_empty() {
                y = note(k, y, "Folders the rules haven't explained");
                for (path, bytes) in unknown {
                    y += k.para(Face::Mono, 12.0, view.x + 12.0, y, view.w - 24.0,
                        &format!("{} · {}", path.display(), size(*bytes)), t.t2) + 4.0;
                }
                crate::ask_ai_draw::button(k, view.x + 12.0, y, view.w - 24.0, "Explain folders with AI", AiHit::ExplainFolders);
                y += 34.0;
            }
        }
        // "Compressed" shows the folders Sprawl compressed in place of the findings
        let sections = if pg.only == Only::Compressed && findings_list { Vec::new() } else { pg.shown_sections() };
        if pg.only == Only::Compressed && findings_list {
            y = compressed_list(pg, k, view, y);
        } else if sections.is_empty() && findings_list {
            y = note(k, y, "Nothing here in this scan.");
        }
        for s in &sections {
            y = group_head(pg, k, view, y, s);
            if pg.folded.contains(&s.group) {
                continue;
            }
            if s.group == Group::Unseen {
                y = crate::advisor_more_draw::unseen(pg, k, view, y);
                continue;
            }
            // only the rows in view are drawn (each is a row high); the rest are counted past
            // without being looked at
            let (first, end) = rows_in_view(s.rows.len(), y, view);
            let mut at = y + first as f32 * ROW_H;
            for row in &s.rows[first..end] {
                #[cfg(test)]
                ROWS_SEEN.with(|n| n.set(n.get() + 1));
                at = row_draw(pg, k, view, at, *row, s.group);
            }
            y += s.rows.len() as f32 * ROW_H;
        }
        // the caches are the Cleaners tab's: a heading that opens it
        if pg.entry == Entry::All && !matches!(pg.only, Only::Decide | Only::Compressed) {
            let tot = pg.totals();
            if tot.caches.0 > 0 {
                let r = Rect::new(view.x, y, view.w, GROUP_H);
                let hit = Hit::Rail(Entry::Caches);
                k.p.fill(r, t.rowopen);
                if k.hover.as_ref() == Some(&hit) {
                    let hover = k.pal.hover;
                    k.p.fill(r, hover);
                }
                k.hline(view.x, r.bottom() - 1.0, view.w);
                let cy = r.cy();
                k.p.icon(glyph::OPEN, 13.0, view.x + 20.0, cy, t.link);
                let nw = k.p.theme_text(Face::Semibold, 13.0, view.x + 34.0, cy, "Application caches", t.t0, view.w * 0.5);
                let cnt = format!("{}", tot.caches.0);
                let cw = k.p.theme_text(Face::Ui, 13.0, view.x + 34.0 + nw + 8.0, cy, &cnt, t.t3, 60.0);
                let sz = size(tot.caches.1);
                let szw = k.p.theme_measure(Face::Semibold, 13.0, &sz);
                k.p.theme_text_right(Face::Semibold, 13.0, view.right() - 14.0, cy, &sz, t.t0);
                let hx = view.x + 34.0 + nw + 8.0 + cw + 12.0;
                k.p.theme_text(Face::Ui, 12.0, hx, cy, "opens the Cleaners tab", t.t3, (view.right() - 14.0 - szw - 12.0 - hx).max(0.0));
                k.hits.push((r, hit));
                y = r.bottom();
            }
        }
        // what learning keeps out of automatic choices, under the findings
        if pg.entry == Entry::All && pg.only != Only::Compressed {
            y = crate::advisor_remembered_draw::quiet(pg, k, view, y);
        }
    }
    k.p.restore(inner);
    k.clip_hits(first_hit, view);
    geo.list_content = y - y0;
    if let Some((track, thumb)) = scroll::scrollbar(Rect::new(view.right() - 10.0, view.y, 10.0, view.h), geo.list_content, view.h, pg.list_scroll) {
        let pal = k.pal;
        scroll::draw_scrollbar(k.p, &pal, track, thumb, k.hover == Some(Hit::ListBar));
        geo.list_bar = Some((track, thumb));
        k.hits.push((track, Hit::ListBar));
    }
    k.p.restore(old);
}

/// Remembered's folders Sprawl compressed (1.0.16's `compressed_list`): each with when, how
/// and what it saved, and Uncompress (or Forget, when the folder is gone); what a running
/// uncompress says under them.
fn compressed_list(pg: &AdvisorPage, k: &mut K, view: Rect, mut y: f32) -> f32 {
    let t = k.t;
    let cl = pg.cl.borrow();
    let list = &cl.memory.compressed;
    if list.is_empty() {
        k.p.theme_text(Face::Ui, 13.0, view.x + 12.0, y + 20.0, "Nothing compressed by Sprawl.", t.t2, view.w - 24.0);
        k.hline(view.x, y + 39.0, view.w);
        return y + 40.0;
    }
    let busy = cl.cleanup.running().is_some() || cl.flow.file_op || pg.uncompress.is_some() || pg.scanning;
    let sealed = pg.sealed();
    for c in list.iter().rev() {
        // gone only when Windows says it is not there (access denied is not "gone")
        let gone = crate::advisor_page::folder_gone(&c.path);
        let (label, hit) = if gone { ("Forget", Hit::Forget(c.path.clone())) } else { ("Uncompress", Hit::Uncompress(c.path.clone())) };
        // the folder's path names what Forget or Uncompress acts on: wrapped, never cut, so the
        // row is as tall as it needs
        let x = view.x + 12.0;
        let room = (view.right() - 14.0 - k.button_w(label, None, Kind::Secondary) - 8.0 - x).max(0.0);
        let path = shown_text(pg, &c.path);
        let path_h = k.fitted_h(Face::Ui, 13.0, room, 18.0, &path);
        let r = Rect::new(view.x, y, view.w, (path_h + 24.0).max(ROW_H));
        let cy = r.cy();
        let mut right = view.right() - 14.0;
        let why = if sealed {
            Some(crate::advisor_page::WHY_SEALED_WRITES)
        } else if (!gone && busy) || (gone && pg.uncompress.is_some()) {
            Some("Another file operation is running: wait until it has finished.")
        } else {
            None
        };
        let br = k.button_left_of(&mut right, cy, 28.0, label, None, Kind::Secondary, hit, why.is_some());
        if let Some(why) = why {
            k.hits.push((br, Hit::Why(why.into())));
        }
        let top = r.y + (r.h - path_h - 17.0) / 2.0;
        k.fitted(Face::Ui, 13.0, x, top, room, 18.0, &path, t.t0);
        let when = sprawl_core::local_time(std::time::UNIX_EPOCH + std::time::Duration::from_secs(c.when));
        let state = if gone { " \u{b7} the folder is gone" } else { "" };
        let sub = format!("{} on {} \u{b7} saved {} of {}{state}", c.alg.to_uppercase(), when, size(c.saved), size(c.size));
        k.p.theme_text(Face::Ui, 12.0, x, top + path_h + 8.0, &sub, t.t3, room);
        k.hline(view.x, r.bottom() - 1.0, view.w);
        y = r.bottom();
    }
    if let Some(u) = &pg.uncompress {
        let h = k.para(Face::Ui, 12.0, view.x + 12.0, y + 8.0, view.w - 24.0, &u.status, t.link);
        y += h + 16.0;
    }
    y
}

fn group_dot(t: &crate::cleaners_draw::Tones, g: Group) -> Option<Rgb> {
    match g {
        Group::Safe => Some(t.good),
        Group::Slow | Group::Admin | Group::Left => Some(t.warn),
        Group::Own => Some(t.alert),
        _ => None,
    }
}

fn group_head(pg: &AdvisorPage, k: &mut K, view: Rect, y: f32, s: &crate::advisor_page::Section) -> f32 {
    let t = k.t;
    let r = Rect::new(view.x, y, view.w, GROUP_H);
    k.p.fill(r, t.rowopen);
    k.hline(view.x, r.bottom() - 1.0, view.w);
    let cy = r.cy();
    let folded = pg.folded.contains(&s.group);
    let mut x = view.x + 12.0;
    let fold = Hit::Fold(s.group);
    k.p.icon(if folded { glyph::RIGHT } else { glyph::DOWN }, 12.0, x + 6.0, cy, if k.hover.as_ref() == Some(&fold) { t.t0 } else { t.t3 });
    k.hits.push((Rect::new(view.x, r.y, 30.0, r.h), fold));
    x += 12.0 + 10.0;
    match pg.group_state(s) {
        Some(state) => {
            // the members it shows now are the ones its press ticks
            tick_or_why(k, x + 8.5, cy, state, Hit::GroupTick(s.group, pg.group_members(s)), pg.frozen());
            x += 17.0 + 10.0;
        }
        None if s.group == Group::Admin => {
            k.p.icon(glyph::LOCK, 13.0, x + 8.5, cy, t.t3);
            x += 17.0 + 10.0;
        }
        None => {}
    }
    if let Some(c) = group_dot(&t, s.group) {
        k.dot(x + 4.5, cy, c);
        x += 9.0 + 10.0;
    }
    let bytes = pg.group_bytes(s);
    let sz = if s.group == Group::Held || bytes == 0 { String::new() } else if matches!(s.group, Group::Uninstall | Group::Howto) { format!("about {}", size(bytes)) } else { size(bytes) };
    let szw = k.p.theme_measure(Face::Semibold, 13.0, &sz);
    k.p.theme_text_right(Face::Semibold, 13.0, view.right() - 14.0, cy, &sz, t.t0);
    let mut right = view.right() - 14.0 - szw - 14.0;
    // what needs administrator: 1.0.16's Restart as administrator, beside the group it unlocks
    if s.group == Group::Admin && !sprawl_core::is_elevated() {
        k.button_left_of(&mut right, cy, 26.0, "Restart as administrator", None, Kind::Secondary, Hit::RestartAdmin, false);
        right -= 6.0;
    }
    let nw = k.p.theme_text(Face::Semibold, 13.0, x, cy, s.group.title(), t.t0, (right - x).max(0.0));
    x += nw + 8.0;
    let n = if s.group == Group::Unseen { String::new() } else { s.rows.len().to_string() };
    x += k.p.theme_text(Face::Ui, 13.0, x, cy, &n, t.t3, (right - x).max(0.0)) + 12.0;
    let bin_on = pg.cl.borrow().recycle_on;
    k.p.theme_text(Face::Ui, 12.0, x, cy, s.group.hint(bin_on), t.t3, (right - x).max(0.0));
    r.bottom()
}

/// What a row's tag says: what the clean-up does to it (the review's groups), else its remedy.
fn row_tag(f: &sprawl_advisor::Finding, bin_on: bool, tickable: bool) -> &'static str {
    // what Sprawl would clean (an administrator's too) says what the clean-up does to it
    if !tickable && f.group() != sprawl_advisor::finding::Group::Clean {
        return sprawl_shell::advisor_findings::remedy_label(f.remedy);
    }
    match outcome(f, bin_on) {
        Fate::Gone => "Delete",
        Fate::Bin => "To the bin",
        Fate::Tool => "Run a command",
        Fate::Link => "Link",
        Fate::Compress => "Compress",
        Fate::Shrink => "Shrink",
    }
}

#[cfg(test)]
thread_local! {
    /// How many rows were drawn (the tests count them).
    pub static ROWS_DRAWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many rows the list looked at to draw them.
    pub static ROWS_SEEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Of `n` rows a row high from `top`, those any part of which is in `view`: [first, end).
fn rows_in_view(n: usize, top: f32, view: Rect) -> (usize, usize) {
    let first = ((view.y - top) / ROW_H - 1.0).ceil().max(0.0) as usize;
    let end = (((view.bottom() - top) / ROW_H).floor() + 1.0).max(0.0) as usize;
    (first.min(n), end.clamp(first.min(n), n))
}

/// The bar's figures for the ticks: how many, what they free (and whether "up to"), and what
/// of it goes for good. With nothing ticked the findings aren't looked at (`ticked` isn't
/// called).
fn pick_sums(c: &sprawl_shell::cleanup_logic::Cleanup, bin_on: bool, ticked: impl FnOnce() -> Vec<(usize, sprawl_advisor::Finding)>) -> (usize, u64, bool, u64) {
    if c.ticked().is_empty() {
        return (0, 0, false, 0);
    }
    let picked = ticked();
    let bytes: u64 = picked.iter().map(|(_, f)| c.review_size(f, bin_on).0).sum();
    let up_to = picked.iter().any(|(_, f)| c.review_size(f, bin_on).1);
    let gone: u64 = picked.iter().filter(|(_, f)| !goes_to_bin(f, bin_on)).map(|(_, f)| c.review_size(f, bin_on).0).sum();
    (picked.len(), bytes, up_to, gone)
}

pub(crate) fn row_draw(pg: &AdvisorPage, k: &mut K, view: Rect, y: f32, row: Row, group: Group) -> f32 {
    #[cfg(test)]
    ROWS_DRAWN.with(|n| n.set(n.get() + 1));
    let t = k.t;
    let Some(r) = pg.report.as_ref() else { return y };
    let rr = Rect::new(view.x, y, view.w, ROW_H);
    let Some(pick) = pg.pick_of(row) else { return y };
    let picked = pg.sel.as_ref() == Some(&pick);
    let hit = Hit::Row(pick);
    k.row_ground(rr, picked, &hit);
    k.hits.push((rr, hit));
    k.hline(view.x, rr.bottom() - 1.0, view.w);
    let cy = rr.cy();
    let mut x = view.x + 12.0 + 22.0;
    let (f, why) = match row {
        Row::Finding(i) => (&r.findings[i], None),
        Row::Held(i) => (&r.held[i].0, Some(r.held[i].1.as_str())),
    };
    let bin_on = pg.cl.borrow().recycle_on;
    // the tick, or a lock where Sprawl doesn't clean it here
    let tickable = matches!(row, Row::Finding(i) if pg.tickable(i));
    // a lock in a group whose rows are ticked says why
    let lock = match row {
        Row::Finding(i) if group.tickable() || group == Group::Admin => pg.lock_reason(i),
        _ => None,
    };
    if let (Row::Finding(i), true) = (row, tickable) {
        let state = if pg.is_ticked(i) { TickState::Checked } else { TickState::Unchecked };
        tick_or_why(k, x + 8.5, cy, state, Hit::Tick(key(&f.path)), pg.frozen());
    } else if let (Row::Finding(i), true) = (row, matches!(row, Row::Finding(i) if pg.may_tick_anyway(i))) {
        // a row Sprawl doesn't tick, theirs to tick on a second click (R7c): dimmed, and lit
        // once the first click has said why
        let hit = Hit::TickAnyway(key(&f.path));
        let armed = pg.armed_row().as_deref() == Some(key(&f.path).as_str());
        match pg.frozen() {
            Some(why) => {
                k.tick(x + 8.5, cy, TickState::Unchecked, hit, false);
                k.hits.push((Rect::new(x, cy - 11.0, 17.0, 22.0), Hit::Why(why.into())));
            }
            None if armed => k.tick(x + 8.5, cy, TickState::Unchecked, hit, true),
            None => {
                k.tick(x + 8.5, cy, TickState::Unchecked, hit.clone(), false);
                k.hits.push((Rect::new(x - 5.0, cy - 13.0, 27.0, 26.0), hit));
            }
        }
        let _ = i;
    } else {
        k.p.icon(glyph::LOCK, 12.0, x + 8.5, cy, t.t3);
        if let Some(why) = &lock {
            k.hits.push((Rect::new(x, cy - 11.0, 17.0, 22.0), Hit::Why(why.clone())));
        }
    }
    x += 17.0 + 10.0;
    let dot = if matches!(group, Group::Uninstall | Group::Howto | Group::Unseen) { t.t3 } else { risk_colour(&t, f.risk) };
    k.dot(x + 4.5, cy, dot);
    x += 9.0 + 10.0;
    // the size and the tag at the right
    let (bytes, up_to) = match row {
        Row::Finding(i) => pg.row_size(i),
        Row::Held(_) => (f.bytes, false),
    };
    let sz = match (bytes, up_to, group) {
        (0, _, _) => String::new(),
        (b, _, Group::Uninstall | Group::Howto) => format!("about {}", size(b)),
        (b, true, _) => format!("up to {}", size(b)),
        (b, false, _) => size(b),
    };
    let sx = view.right() - 14.0;
    k.p.theme_text_right(Face::Ui, 13.0, sx, cy, &sz, t.t0);
    let tag = if why.is_some() { "Held back" } else { row_tag(f, bin_on, tickable) };
    let tw = k.tag_w(tag);
    let tx = sx - 100.0 - tw;
    k.tag(tx, cy, tag, t.t2);
    let room = (tx - 10.0 - x).max(0.0);
    let title_w = k.p.theme_text(Face::Ui, 13.0, x, cy - 8.0, &shown_text(pg, &f.title), t.t0, room);
    if matches!(f.source, Source::Model(_)) && title_w + 40.0 < room {
        let link = t.link;
        k.tag(x + title_w + 8.0, cy - 8.0, "AI", link);
    }
    let second = matches!(row, Row::Finding(i) if pg.may_tick_anyway(i));
    let armed_here = second && pg.armed_row().as_deref() == Some(key(&f.path).as_str());
    let owner = match (why, &lock) {
        _ if armed_here => "Not ticked for you: click the box again to tick it anyway".to_string(),
        _ if second => "Not ticked for you: click the box twice to tick it anyway".to_string(),
        (Some(why), _) => format!("Not offered: {why}"),
        (None, Some(lock)) => format!("Locked: {lock}"),
        (None, None) => f.owner.clone().unwrap_or_else(|| risk_label(f.risk).to_string()),
    };
    let sub = shown_text(pg, &format!("{owner} \u{b7} {}", f.path.display()));
    k.p.theme_text(Face::Ui, 12.0, x, cy + 9.0, &sub, t.t3, room);
    rr.bottom()
}

// ---- the pane -----------------------------------------------------------------------------------

/// The pane's head: Details and Ask the AI, and the AI's provider. `live`: its tabs take presses
/// (not while a clean-up runs or its result shows, when the pane is the flow's).
fn side_head(pg: &AdvisorPage, k: &mut K, side: Rect, live: bool) {
    let old = k.p.clip(side);
    let head_cy = side.y + HEAD_H / 2.0;
    let segs = [Segment::new("Details"), Segment::new("Ask the AI").with_icon(glyph::SPARK)];
    let sw = segments::bar_width_with(k.p, &segs);
    let sr = Rect::new(side.x + 12.0, head_cy - segments::SEGMENT_H / 2.0, sw, segments::SEGMENT_H);
    let tab_of = |hit: &Option<Hit>| match hit {
        Some(Hit::PaneDetails) => Some(0),
        Some(Hit::PaneAsk) => Some(1),
        _ => None,
    };
    let hovered = tab_of(&k.hover).filter(|_| live);
    let pal = k.pal;
    let state = segments::UnderlineState { selected: Some(usize::from(pg.ask && live)), hovered,
        pressed: tab_of(&k.held).filter(|held| Some(*held) == hovered), focused: None };
    let rects = crate::theme_style::Style::current().draw_tabs(k.p, &pal, sr, &segs, state, mdshared_ui::anim::Id::new("Advisor detail tabs"));
    if let (Some(a), Some(b), true) = (rects.first(), rects.get(1), live) {
        k.hits.push((*a, Hit::PaneDetails));
        k.hits.push((*b, Hit::PaneAsk));
    }
    k.hline(side.x, side.y + HEAD_H - 1.0, side.w);
    k.p.restore(old);
}

fn side_draw(pg: &mut AdvisorPage, k: &mut K, side: Rect, geo: &mut Geo, caret_on: bool) {
    side_head(pg, k, side, true);
    let pal = k.pal;
    let old = k.p.clip(side);
    let view = Rect::new(side.x + 1.0, side.y + HEAD_H, side.w - 1.0, (side.h - HEAD_H).max(0.0));
    geo.side = view;
    let inner = k.p.clip(view);
    let first_hit = k.hits.len();
    let x = view.x + 14.0;
    let w = view.w - 28.0;
    let y0 = view.y + 12.0 - pg.side_scroll;
    let end = if pg.ask {
        let cl = pg.cl.borrow();
        let pending = (cl.memory.proposals.len(), cl.memory.cleaner_proposals.len());
        crate::ask_ai_draw::pane(k, view, y0, &mut pg.ai, &sprawl_shell::advisor_logic::EXAMPLES, caret_on, true, cl.policy.profile, pending, pg.saved_more.as_deref())
    } else if let Some((f, why)) = pg.sel_finding() {
        details(pg, k, x, y0, w, f, why)
    } else {
        placeholder(k, view, y0, "Pick a finding to see what happens to it, why Sprawl suggests it and where it is. Nothing goes before you review it and confirm.")
    };
    k.p.restore(inner);
    k.clip_hits(first_hit, view);
    geo.side_content = end - y0 + 24.0;
    if let Some((track, thumb)) = scroll::scrollbar(Rect::new(view.right() - 10.0, view.y, 10.0, view.h), geo.side_content, view.h, pg.side_scroll) {
        scroll::draw_scrollbar(k.p, &pal, track, thumb, k.hover == Some(Hit::SideBar));
        geo.side_bar = Some((track, thumb));
        k.hits.push((track, Hit::SideBar));
    }
    k.p.restore(old);
}

fn placeholder(k: &mut K, view: Rect, y0: f32, text: &str) -> f32 {
    let t3 = k.t.t3;
    let w = (view.w - 60.0).max(1.0);
    let y = y0 + 48.0;
    let h = k.p.paragraph_height(Face::Ui, 12.5, w, text);
    k.para(Face::Ui, 12.5, view.x + 30.0, y, w, text, t3);
    y + h
}

fn lab_at(k: &mut K, x: f32, y: f32, text: &str) -> f32 {
    k.lab(x, y + 12.0 + 7.0, text, 300.0);
    y + 12.0 + 14.0 + 5.0
}

#[allow(clippy::too_many_arguments)] // drawing call: a place, a label and its look
fn fact(k: &mut K, x: f32, y: f32, w: f32, name: &str, text: &str, face: Face, c: Rgb) -> f32 {
    let t3 = k.t.t3;
    k.p.theme_text(Face::Ui, 12.5, x, y + 9.0, name, t3, 92.0);
    let text = if face == Face::Mono { text.replace('\\', "\\\u{200B}") } else { text.to_string() };
    let h = k.p.paragraph_wrapped(face, if face == Face::Mono { 12.0 } else { 12.5 }, x + 104.0, y, (w - 104.0).max(1.0), &text, c, mdshared_ui::gfx::Wrap::Anywhere);
    y + h.max(18.0) + 7.0
}

fn details(pg: &AdvisorPage, k: &mut K, x: f32, mut y: f32, w: f32, f: &sprawl_advisor::Finding, why: Option<&str>) -> f32 {
    let t = k.t;
    let Some(r) = pg.report.as_ref() else { return y };
    let idx = r.findings.iter().position(|g| std::ptr::eq(g, f));
    let (bytes, up_to) = idx.map_or((f.bytes, false), |i| pg.row_size(i));
    // a win known only afterwards (a disk shrunk) shows no number
    let right = match (bytes, up_to) {
        (0, _) => String::new(),
        (b, true) => format!("up to {}", size(b)),
        (b, false) => size(b),
    };
    let t0 = t.t0;
    let rw = k.p.theme_measure(Face::Semibold, 15.0, &right);
    k.p.theme_text_right(Face::Semibold, 15.0, x + w, y + 10.0, &right, t0);
    y += k.para(Face::Semibold, 15.0, x, y, (w - rw - 12.0).max(1.0), &shown_text(pg, &f.title), t0).max(20.0);
    // the tags: its risk, what is done to it, its application open
    let bin_on = pg.cl.borrow().recycle_on;
    let tickable = idx.is_some_and(|i| pg.tickable(i));
    let mut tx = x;
    let ty = y + 6.0 + 9.5;
    match why {
        Some(_) => tx += k.tag(tx, ty, "Held back", t.fail) + 6.0,
        None if matches!(f.remedy, Remedy::Info | Remedy::Move | Remedy::Uninstall) => tx += k.tag(tx, ty, "You do this", t.t2) + 6.0,
        None => tx += k.tag(tx, ty, risk_label(f.risk), risk_colour(&t, f.risk)) + 6.0,
    }
    tx += k.tag(tx, ty, row_tag(f, bin_on, tickable), t.t2) + 6.0;
    if let Some(a) = pg.active() {
        let cl = pg.cl.borrow();
        if let Some((app, _)) = crate::clean_flow::app_open(&a, cl.procs.as_ref().map(|(_, p)| p), f) {
            k.tag(tx, ty, &format!("{app} is open"), t.alert);
        }
    }
    y += 6.0 + 19.0 + 2.0;
    // a first click on a box Sprawl doesn't tick says why, and what a second one does
    if idx.is_some_and(|i| pg.may_tick_anyway(i)) && pg.armed_row().as_deref() == Some(key(&f.path).as_str()) {
        let words = AdvisorPage::tick_anyway_words(f, f.leftover() && f.remedy == Remedy::Info);
        y += k.para(Face::Ui, 12.5, x, y + 4.0, w, &shown_text(pg, &words), t.warn) + 10.0;
    }
    if let Some(why) = why {
        y = lab_at(k, x, y, "Why it is not offered");
        y += k.para(Face::Ui, 12.5, x, y, w, &shown_text(pg, why), t.t1);
    } else {
        y = lab_at(k, x, y, "What happens");
        let what = if tickable {
            match outcome(f, bin_on) {
                Fate::Bin if goes_to_bin(f, bin_on) => "It goes to the Recycle Bin: Explorer can put it back, and its space is freed when the bin is emptied.".to_string(),
                _ => risk_words_for(f).to_string(),
            }
        } else {
            risk_words_for(f).to_string()
        };
        y += k.para(Face::Ui, 12.5, x, y, w, &what, t.t1);
    }
    if !f.evidence.is_empty() {
        y = lab_at(k, x, y, "Why Sprawl suggests it");
        for e in f.evidence.iter().take(6) {
            y += k.para(Face::Ui, 12.5, x, y, w, &shown_text(pg, &format!("\u{2022} {e}")), t.t2) + 2.0;
        }
    }
    y = lab_at(k, x, y, "Facts");
    y = fact(k, x, y, w, "Where", &shown_text(pg, &f.path.display().to_string()), Face::Mono, t.t1);
    if let Some(owner) = &f.owner {
        y = fact(k, x, y, w, "Owner", owner, Face::Ui, t.t1);
    }
    let modified = idx.and_then(|i| r.nodes.get(i).copied().flatten()).and_then(|n| pg.analysed.as_ref().and_then(|tr| tr.nodes.get(n)).and_then(|node| node.modified));
    if let Some(m) = modified {
        y = fact(k, x, y, w, "Last change", &sprawl_core::local_time(m), Face::Ui, t.t1);
    }
    if pg.show_command {
        if let Some(c) = &f.command {
            y = fact(k, x, y, w, "Command", &shown_text(pg, c), Face::Mono, t.t1);
        }
    }
    // the actions, by weight: clean just this, then where it is; each row wraps when the pane
    // is narrow, so no button is cut
    y += 6.0;
    let frozen = pg.frozen();
    let node = idx.is_some_and(|i| r.nodes.get(i).copied().flatten().is_some_and(|n| pg.analysed.as_ref().is_some_and(|t| n < t.nodes.len())));
    let mut places: Vec<(String, Option<&'static str>, Kind, Hit, bool)> = Vec::new();
    if tickable {
        let label = match outcome(f, bin_on) {
            Fate::Compress => "Compress just this\u{2026}",
            Fate::Shrink => "Shrink just this\u{2026}",
            _ => "Clean up just this\u{2026}",
        };
        places.push((label.into(), None, Kind::Secondary, Hit::CleanOne, true));
    }
    // a finding whose remedy doesn't run: Delete, through the tree's checks and question
    // (1.0.16's "Delete...", to the Recycle Bin)
    if why.is_none() && pg.direct_delete_target().is_some() {
        places.push(("Delete\u{2026}".into(), Some(glyph::DELETE), Kind::Secondary, Hit::Delete, false));
    }
    places.push(("Show in Explorer".into(), Some(glyph::OPEN), Kind::Secondary, Hit::Explorer, false));
    if pg.cl.borrow().policy.profile {
        places.push(("Ask about this finding".into(), Some(glyph::SPARK), Kind::Secondary, AiHit::ExplainFinding.into(), false));
    }
    if node {
        places.push(("Show in Tree".into(), Some(glyph::OUTLINE), Kind::Secondary, Hit::ShowInTree, false));
    }
    if f.command.is_some() && why.is_none() {
        places.push((if pg.show_command { "Hide the command" } else { "Show the command" }.into(), Some(glyph::CODE), Kind::Subtle, Hit::ShowCommand, false));
    }
    if let (Some(pick), Some(handoff)) = (&pg.sel, pg.uninstall_action()) {
        places.push((handoff.label(), None, Kind::Secondary, Hit::Uninstall(pick.clone(), handoff), false));
    }
    let mut left = x;
    for (label, icon, kind, hit, gated) in places {
        let bw = k.button_w(&label, icon, kind);
        if left + bw > x + w && left > x {
            left = x;
            y += 30.0 + 8.0;
        }
        let h = if kind == Kind::Secondary { 30.0 } else { 28.0 };
        let br = k.button_right_of(&mut left, y + 15.0, h, &label, icon, kind, hit, gated && frozen.is_some());
        if let (Some(why), true) = (frozen, gated) {
            k.hits.push((br, Hit::Why(why.into())));
        }
    }
    y += 30.0;
    if let Some(reply) = pg.ai.row_reply(&sprawl_shell::cleanup_logic::key(&f.path)) {
        y = lab_at(k, x, y, "AI reply");
        y += k.para_whole(Face::Ui, 12.5, x, y, w, reply, t.t1) + 4.0;
        y += k.para_whole(Face::Ui, 12.0, x, y, w, crate::ask_ai_draw::REPLY_CHECK, t.t3);
    }
    // the decisions on a finding (not on what the checks held back): a row of their own
    if why.is_none() && idx.is_some() {
        return crate::advisor_remembered_draw::decisions(pg, k, x, y + 8.0, w, f);
    }
    y
}

// ---- the bar, Pick --------------------------------------------------------------------------------

fn pick_bar(pg: &AdvisorPage, k: &mut K, bar: Rect, geo: &mut Geo, said: Option<&str>) {
    let t = k.t;
    k.p.fill(Rect::new(bar.x + 1.0, bar.y, bar.w - 2.0, bar.h - 1.0), t.rowopen);
    k.hline(bar.x, bar.y, bar.w);
    let cy = bar.cy();
    let have = pg.report.is_some();
    let cl = pg.cl.borrow();
    let (picked, bytes, up_to, gone) = match pg.active() {
        Some(a) => pick_sums(&cl.cleanup, cl.recycle_on, || crate::clean_flow::ticked(&cl.cleanup, &a)),
        None => (0, 0, false, 0),
    };
    drop(cl);
    let none = picked == 0;
    let safe_bytes = pg.safe_bytes();
    let names_w = flow_draw::steps_w(k, 0, true);
    let short_w = flow_draw::steps_w(k, 0, false);
    let review = match picked {
        0 => "Review\u{2026}".to_string(),
        1 => "Review 1 item\u{2026}".to_string(),
        n => format!("Review {n} items\u{2026}"),
    };
    let safe_short = "Tick the safe ones".to_string();
    let safe_long = if safe_bytes > 0 { format!("{safe_short} \u{b7} {}", size(safe_bytes)) } else { safe_short.clone() };
    let lead = "Free at least";
    let gb_w = k.p.theme_measure(Face::Ui, 12.0, "GB");
    let lead_w = k.p.theme_measure(Face::Ui, 12.0, lead) + 10.0;
    let bw = |k: &mut K, l: &str, kind: Kind| k.button_w(l, None, kind);
    let right_w = bw(k, &review, Kind::Primary) + 20.0 + bw(k, "Tick", Kind::Secondary) + 8.0 + gb_w + 8.0 + 64.0 + 8.0 + 20.0
        + if none { 0.0 } else { bw(k, "Untick all", Kind::Subtle) + 8.0 }
        + bw(k, &safe_short, Kind::Secondary) + 8.0;
    let size_w = bw(k, &safe_long, Kind::Secondary) - bw(k, &safe_short, Kind::Secondary);
    let title = if none { "Nothing ticked".to_string() } else { format!("{picked} ticked \u{b7} {}{}", if up_to { "up to " } else { "" }, size(bytes)) };
    let sub = match (said, &pg.note, &pg.window_note) {
        (Some(n), _, _) => n.to_string(),
        (None, Some(n), _) | (None, None, Some(n)) => n.clone(),
        _ if none => "Tick what should go. Nothing is removed before you review it and confirm.".to_string(),
        // everything to the bin: nothing is freed before it is emptied
        _ if gone == 0 => format!("frees {} once the Recycle Bin is emptied", size(bytes)),
        _ if gone < bytes => format!("frees {}{} now, {} more once the bin is emptied", if up_to { "up to " } else { "" }, size(gone), size(bytes - gone)),
        _ => format!("frees {}{}", if up_to { "up to " } else { "" }, size(bytes)),
    };
    let first = sub.split_inclusive(". ").next().unwrap_or("").trim_end().to_string();
    let title_w = k.p.theme_measure(Face::Semibold, 15.0, &title).max(k.p.theme_measure(Face::Ui, 12.0, &first)) + 8.0;
    let fit = crate::cleaners_draw::bar_fit(bar.w - 32.0, names_w + 14.0, short_w + 14.0, right_w, lead_w, size_w, title_w);
    let mut x = bar.x + 16.0;
    if fit.steps {
        x = flow_draw::steps(k, x, cy, 0, fit.step_names);
        k.vline(x + 4.0, bar.y + 14.0, bar.h - 28.0);
        x += 14.0;
    }
    let mut right = bar.right() - 16.0;
    let rr = k.button_left_of(&mut right, cy, 34.0, &review, None, Kind::Primary, Hit::Review, none);
    if none && have {
        k.hits.push((rr, Hit::Why(crate::cleaners_page::WHY_NOTHING_TICKED.into())));
    }
    k.vline(right - 2.0, bar.y + 16.0, bar.h - 32.0);
    right -= 12.0;
    k.button_left_of(&mut right, cy, 30.0, "Tick", None, Kind::Secondary, Hit::GoalTick, !have);
    k.p.theme_text(Face::Ui, 12.0, right - gb_w, cy, "GB", t.t2, gb_w + 1.0);
    right -= gb_w + 8.0;
    let goal = Rect::new(right - 64.0, cy - 15.0, 64.0, 30.0);
    geo.goal = goal;
    right = goal.x - 8.0;
    if fit.lead {
        let lw = lead_w - 10.0;
        k.p.theme_text(Face::Ui, 12.0, right - lw, cy, lead, t.t2, lw + 1.0);
        right -= lead_w;
    }
    k.vline(right, bar.y + 16.0, bar.h - 32.0);
    right -= 10.0;
    if !none {
        k.button_left_of(&mut right, cy, 30.0, "Untick all", None, Kind::Subtle, Hit::Untick, false);
    }
    let safe_label = if fit.safe_size { safe_long } else { safe_short };
    k.button_left_of(&mut right, cy, 30.0, &safe_label, None, Kind::Secondary, Hit::TickSafe, !have);
    let room = (right - 8.0 - x).max(0.0);
    k.p.theme_text(Face::Semibold, 15.0, x, cy - 9.0, &title, t.t0, room);
    let sub = whole_sentences(k.p, &sub, room);
    let sub_c = if said.is_some() || pg.note.is_some() { t.warn } else if pg.window_note.is_some() { t.t2 } else { t.t3 };
    k.p.theme_text(Face::Ui, 12.0, x, cy + 10.0, &sub, sub_c, room);
    let _ = mix;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With nothing ticked the bar's figures are none, and the findings aren't looked at.
    #[test]
    fn the_bar_looks_at_no_finding_when_nothing_is_ticked() {
        let c = sprawl_shell::cleanup_logic::Cleanup::default();
        assert_eq!(pick_sums(&c, true, || panic!("looked at the findings with nothing ticked")), (0, 0, false, 0));
    }

    /// The rows in view of a list, by arithmetic: every row any part of which shows, and no other.
    #[test]
    fn the_rows_in_view_are_those_that_show() {
        let view = Rect::new(0.0, 100.0, 300.0, 200.0);
        // a row shows when any of it is in view (as the list drew them one by one before)
        let shows = |i: usize, top: f32| !(top + i as f32 * ROW_H + ROW_H < view.y || top + i as f32 * ROW_H > view.bottom());
        for top in [-5000.0, -37.5, 0.0, 99.0, 100.0, 141.0, 300.0, 301.0, 9000.0] {
            for n in [0, 1, 3, 500] {
                let (first, end) = rows_in_view(n, top, view);
                let want: Vec<usize> = (0..n).filter(|&i| shows(i, top)).collect();
                assert_eq!((first..end).collect::<Vec<_>>(), want, "top {top}, {n} rows");
            }
        }
    }
}
