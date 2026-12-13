//! The clean-up flow's drawing, the same on the Advisor and the Cleaners tab: the review as a
//! sheet over the page (the mockup's `adv-new:review`), the bar's running and result states and
//! the pane's per-item progress and "What was removed" (`adv-new:run`, `adv-new:done`).
//!
//! The sheet draws exactly what [`clean_flow::review`] worked out (1.0.16's review: its groups
//! and their words, every item, the totals, what is held back and why, the privacy parts, the
//! warnings, the boxes and the red button's words). Each page maps [`FlowHit`] into its own hits.

use crate::theme_style::DrawTheme;
use mdshared_ui::controls::button::Kind;
use crate::theme_style::checkbox::{self, State as TickState};
use mdshared_ui::controls::stackbar::{self, Part as BarPart, StackLook};
use mdshared_ui::gfx::{mix, Face, Rect, Rgb};
use mdshared_ui::glyph;
use mdshared_ui::overlay;
use mdshared_ui::scroll;
use sprawl_advisor::Risk;
use sprawl_shell::cleanup_logic::{Cleanup, Done, Fate, Running, PV_OK, PV_REG_REVIEW, PV_REVIEW_HEAD};

use crate::clean_flow::{ItemLine, Mark, Review};
use crate::kit::Kit;
use crate::listing::size;

/// Where a press on the flow's pieces lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowHit {
    /// The sheet's Back.
    Back,
    /// The sheet's red (or accent) button: the clean-up starts.
    Run,
    OwnOk,
    PrivacyOk,
    /// "Check again": the running programs read again.
    CheckAgain,
    CheckPrivacyAgain,
    /// The Advisor review's disk scan.
    ScanAgain,
    /// The sheet's card (a press there is the sheet's) and its list's scroll bar.
    Card,
    SheetBar,
    /// The bar's Stop after this item.
    Stop,
    /// The result's Done, See what was removed and Copy summary.
    Dismiss,
    Log,
    Copy,
    /// The result's Put back of a registry part (its values written back from its backup), by
    /// the record's identity ([`clean_flow::reg_id`](crate::clean_flow::reg_id)).
    RegBack(u64),
    /// The result's Check again, for a privacy set held because its browser was open: the
    /// running programs read again and the review opened again.
    PrivacyAgain,
}

/// The sheet's list rows, and what holds them.
const GROUP_H: f32 = 32.0;
const ROW_H: f32 = 40.0;

/// A risk's dot.
pub fn risk_colour(t: &crate::cleaners_draw::Tones, r: Risk) -> Rgb {
    match r {
        Risk::Green => t.good,
        Risk::Amber => t.warn,
        Risk::Orange => t.alert,
        Risk::Red => t.fail,
    }
}

/// The three steps, Pick, Review and Clean, from `x` on the line `cy`: `now` is the step the
/// flow is at (those before it are done). `names`: every step's name, else only the current
/// one's. The x after them.
pub fn steps<H: Clone + PartialEq + std::fmt::Debug>(k: &mut Kit<H>, mut x: f32, cy: f32, now: usize, names: bool) -> f32 {
    let t = k.t;
    let labels = ["Pick", "Review", "Clean"];
    for (i, name) in labels.iter().enumerate() {
        let circle = Rect::new(x, cy - 10.0, 20.0, 20.0);
        if i < now {
            k.p.rbox(circle, 10.0, t.good);
            k.p.icon(glyph::CHECK, 12.0, circle.cx(), circle.cy(), mdshared_ui::gfx::rgb(0x06130C));
        } else if i == now {
            let (accent, on) = (k.pal.accent, k.pal.on_accent);
            k.p.rbox(circle, 10.0, accent);
            k.p.theme_text_center(Face::Semibold, 11.0, circle, &(i + 1).to_string(), on);
        } else {
            k.p.outline(circle, 10.0, t.t3);
            k.p.theme_text_center(Face::Semibold, 11.0, circle, &(i + 1).to_string(), t.t3);
        }
        x = circle.right() + 7.0;
        if i == now || names {
            let tw = k.p.theme_text(if i == now { Face::Semibold } else { Face::Ui }, 12.5, x, cy, name, if i == now { t.t0 } else { t.t3 }, 80.0);
            x += tw + 7.0;
        }
        if i < 2 {
            k.p.fill(Rect::new(x, cy - 0.5, 16.0, 1.0), mix(t.rowopen, t.t3, 0.6));
            x += 16.0 + 7.0;
        }
    }
    x
}

/// The width [`steps`] takes.
pub fn steps_w<H: Clone + PartialEq + std::fmt::Debug>(k: &mut Kit<H>, now: usize, names: bool) -> f32 {
    let labels = ["Pick", "Review", "Clean"];
    let mut w = 0.0;
    for (i, name) in labels.iter().enumerate() {
        w += 27.0;
        if i == now || names {
            w += k.p.theme_measure(if i == now { Face::Semibold } else { Face::Ui }, 12.5, name) + 7.0;
        }
        if i < 2 {
            w += 23.0;
        }
    }
    w
}

// ---- the bar while it runs, and its result ------------------------------------------------

/// What the bar and the pane show of a running clean-up: its headline (1.0.16's) and each item's
/// line. Made from the [`Running`] clean-up; a picture's run makes one by hand.
#[derive(Clone, Debug, Default)]
pub struct RunView {
    pub headline: String,
    pub items: Vec<ItemLine>,
}

impl RunView {
    pub fn of(run: &Running) -> RunView {
        RunView { headline: run.headline(&size), items: run.items().iter().map(crate::clean_flow::item_line).collect() }
    }
}

/// The bar's third step: the steps, the turning ring, the headline (1.0.16's), how far it is,
/// a bar of the items done, and Stop after this item.
pub fn run_bar<H: Clone + PartialEq + std::fmt::Debug + From<FlowHit>>(k: &mut Kit<H>, bar: Rect, run: &RunView, stop_pressed: bool) {
    let t = k.t;
    k.p.fill(Rect::new(bar.x + 1.0, bar.y, bar.w - 2.0, bar.h - 1.0), t.rowopen);
    k.hline(bar.x, bar.y, bar.w);
    let cy = bar.cy();
    let mut x = bar.x + 16.0;
    let names = bar.w > 980.0;
    x = steps(k, x, cy, 2, names);
    k.vline(x + 4.0, bar.y + 14.0, bar.h - 28.0);
    x += 20.0;
    k.ring(x + 7.5, cy, mdshared_ui::anim::Id::new("Cleanup run spinner"));
    x += 15.0 + 12.0;
    // Stop at the right, where Review was
    let mut right = bar.right() - 16.0;
    let label = if stop_pressed { "Stopping after this item..." } else { "Stop after this item" };
    k.button_left_of(&mut right, cy, 32.0, label, None, Kind::Secondary, H::from(FlowHit::Stop), stop_pressed);
    let items = &run.items;
    let done = items.iter().filter(|it| matches!(it.mark, Mark::Good | Mark::Warn)).count();
    // the items done, as a bar
    let dbar_w = (right - x - 340.0).clamp(0.0, 260.0);
    if dbar_w > 40.0 {
        let r = Rect::new(right - 8.0 - dbar_w, cy - 4.0, dbar_w, 8.0);
        k.p.rbox(r, 4.0, t.line);
        let f = if items.is_empty() { 0.0 } else { done as f32 / items.len() as f32 };
        if f > 0.0 {
            let accent = k.pal.accent;
            k.p.rbox(Rect::new(r.x, r.y, (r.w * f).max(8.0), r.h), 4.0, accent);
        }
        right = r.x - 16.0;
    }
    let room = (right - x).max(0.0);
    k.p.theme_text(Face::Semibold, 14.0, x, cy - 9.0, &run.headline, t.t0, room);
    let current = items.iter().find(|it| it.mark == Mark::Running).map(|it| format!("{}: {}", it.title, it.state));
    let mut sub = format!("{done} of {} done", items.len());
    if let Some(c) = current {
        sub += &format!(" \u{b7} {c}");
    }
    sub += " \u{b7} you can keep using Sprawl meanwhile";
    let sub = crate::kit::whole_sentences(k.p, &sub, room);
    k.p.theme_text(Face::Ui, 12.0, x, cy + 10.0, &sub, t.t3, room);
}

/// The result in the bar's place (1.0.16's result card's first lines): the headline, what
/// happened in plain words and the disk's free space, the record, and Done.
pub fn done_bar<H: Clone + PartialEq + std::fmt::Debug + From<FlowHit>>(k: &mut Kit<H>, bar: Rect, d: &Done, free_after: Option<u64>) {
    let t = k.t;
    let fine = d.fine();
    let tone = if fine { t.good } else { t.warn };
    let ground = mix(k.pal.pane, tone, 0.13);
    k.p.fill(Rect::new(bar.x + 1.0, bar.y, bar.w - 2.0, bar.h - 1.0), ground);
    k.hline(bar.x, bar.y, bar.w);
    let cy = bar.cy();
    let x = bar.x + 16.0;
    k.p.icon(if fine { glyph::CHECK } else { glyph::WARN }, 16.0, x + 8.0, cy, tone);
    let x = x + 16.0 + 14.0;
    let mut right = bar.right() - 16.0;
    let done_w = k.button_w("Done", None, Kind::Primary).max(84.0);
    let r = Rect::new(right - done_w, cy - 16.0, done_w, 32.0);
    k.button(r, "Done", None, Kind::Primary, H::from(FlowHit::Dismiss), false);
    right = r.x - 8.0;
    // the record of what went: its file, or the text to copy when it couldn't be saved
    match &d.log {
        Some(Ok(_)) => {
            k.button_left_of(&mut right, cy, 32.0, "See what was removed", None, Kind::Secondary, H::from(FlowHit::Log), false);
        }
        Some(Err(_)) => {
            k.button_left_of(&mut right, cy, 32.0, "Copy summary", Some(glyph::COPY), Kind::Secondary, H::from(FlowHit::Copy), false);
        }
        None => {}
    }
    let room = (right - 8.0 - x).max(0.0);
    let head = d.headline(&size);
    k.p.theme_text(Face::Semibold, 14.0, x, cy - 9.0, &head, t.t0, room);
    // 1.0.16's words
    let free = free_after.map_or(String::new(), |f| format!(" The disk now has {} free.", size(f)));
    let line = format!("{} The tree, the map and the findings are updated.{free}", sprawl_shell::cleanup_logic::done_words(d));
    let line = crate::kit::whole_sentences(k.p, &line, room);
    k.p.theme_text(Face::Ui, 12.0, x, cy + 10.0, &line, t.t2, room);
}

// ---- the pane while it runs, and its result ------------------------------------------------

fn clock(t: std::time::SystemTime) -> String {
    let s = sprawl_core::local_time(t);
    // "2026-12-10 14:02:11": the time of day
    s.rsplit(' ').next().unwrap_or(&s).to_string()
}

fn item_row<H: Clone + PartialEq + std::fmt::Debug>(k: &mut Kit<H>, x: f32, y: f32, w: f32, title: &str, mark: Mark, state: &str, i: usize) -> f32 {
    let t = k.t;
    let cy = y + 19.0;
    match mark {
        Mark::Waiting => {}
        Mark::Running => k.ring(x + 7.5, cy, mdshared_ui::anim::Id::new(("Cleanup run item", i))),
        Mark::Good => k.p.icon(glyph::CHECK, 14.0, x + 7.5, cy, t.good),
        Mark::Warn => k.p.icon(glyph::WARN, 14.0, x + 7.5, cy, t.warn),
    }
    let colour = match mark {
        Mark::Waiting => t.t3,
        Mark::Running => t.t1,
        Mark::Good => t.good,
        Mark::Warn => t.warn,
    };
    let sw = k.p.theme_measure(Face::Ui, 12.0, state).min(w * 0.55);
    let state = k.p.elide(Face::Ui, 12.0, state, sw + 1.0);
    k.p.theme_text_right(Face::Ui, 12.0, x + w, cy, &state, colour);
    k.p.theme_text(Face::Ui, 13.0, x + 26.0, cy, title, t.t0, (w - 26.0 - sw - 12.0).max(0.0));
    k.hline(x, y + 38.0, w);
    y + 38.0
}

/// What the flow said last (why nothing ran, a record or the clipboard that failed, what Put
/// back did, why Sprawl stayed open), at the top of the pane while it runs and after.
fn said_line<H: Clone + PartialEq + std::fmt::Debug>(k: &mut Kit<H>, x: f32, y: f32, w: f32, said: Option<&str>) -> f32 {
    let Some(text) = said else { return y };
    let t = k.t;
    let h = k.p.paragraph_height(Face::Ui, 12.0, w - 24.0, text);
    let warn = t.warn;
    k.wash(Rect::new(x, y, w, h + 14.0), warn, 0.14);
    k.para(Face::Ui, 12.0, x + 12.0, y + 7.0, w - 24.0, text, t.t1);
    y + h + 14.0 + 10.0
}

/// The pane while the clean-up runs: each item's state, in 1.0.16's words, scrolled by
/// `scroll`. The content's height (the page scrolls it).
pub fn run_pane<H: Clone + PartialEq + std::fmt::Debug>(k: &mut Kit<H>, area: Rect, run: &RunView, started: Option<std::time::SystemTime>, said: Option<&str>, scroll: f32) -> f32 {
    let t = k.t;
    let (x, w) = (area.x + 14.0, area.w - 28.0);
    let y0 = area.y + 12.0 - scroll;
    let mut y = said_line(k, x, y0, w, said);
    k.p.theme_text(Face::Semibold, 15.0, x, y + 9.0, "Cleaning up", t.t0, w);
    y += 22.0;
    let n = run.items.len();
    let when = started.map_or(String::new(), |s| format!(" \u{b7} started {}", clock(s)));
    k.p.theme_text(Face::Ui, 12.5, x, y + 8.0, &format!("{} {}{when}", n, if n == 1 { "item" } else { "items" }), t.t3, w);
    y += 26.0;
    for (i, l) in run.items.iter().enumerate() {
        if y + 38.0 > area.y && y < area.bottom() {
            y = item_row(k, x, y, w, &l.title, l.mark, &l.state, i);
        } else {
            y += 38.0;
        }
    }
    y += 12.0;
    y += k.para(Face::Ui, 12.0, x, y, w, "Stop ends it after the item it is on. What is already removed stays removed.", t.t3);
    y - y0 + 24.0
}

/// The pane after the clean-up: what was removed by what happened to it, what was left alone
/// and why, and how to keep it from coming back (1.0.16's result card, whole), scrolled by
/// `scroll` so Put back and Check again are always reachable. The content's height.
///
/// `said` shows above the rows (what a press said), `below` under the registry rows: what the
/// page was told without a press while the result showed (an Uncompress that ended, a command
/// the window refused), which must move no Put back.
#[allow(clippy::too_many_arguments)] // drawing call: the result and where it is drawn
pub fn done_pane<H: Clone + PartialEq + std::fmt::Debug + From<FlowHit>>(k: &mut Kit<H>, area: Rect, d: &Done, lines: &[ItemLine], started: Option<std::time::SystemTime>, ended: Option<std::time::SystemTime>, said: Option<&str>, below: Option<&str>, scroll: f32) -> f32 {
    let first = k.hits.len();
    let y0 = area.y + 12.0 - scroll;
    let y = done_pane_in(k, area, y0, d, lines, started, ended, said, below);
    // a button scrolled out of the pane takes no press
    k.clip_hits(first, area);
    y - y0 + 24.0
}

#[allow(clippy::too_many_arguments)] // drawing call: the result and where it is drawn
fn done_pane_in<H: Clone + PartialEq + std::fmt::Debug + From<FlowHit>>(k: &mut Kit<H>, area: Rect, y0: f32, d: &Done, lines: &[ItemLine], started: Option<std::time::SystemTime>, ended: Option<std::time::SystemTime>, said: Option<&str>, below: Option<&str>) -> f32 {
    let t = k.t;
    let (x, w) = (area.x + 14.0, area.w - 28.0);
    let mut y = said_line(k, x, y0, w, said);
    k.p.theme_text(Face::Semibold, 15.0, x, y + 9.0, "What was removed", t.t0, w);
    y += 22.0;
    if let Some(e) = ended {
        let took = started.and_then(|s| e.duration_since(s).ok()).map_or(String::new(), |d| {
            let s = d.as_secs();
            if s >= 60 { format!(" \u{b7} {} min {} s", s / 60, s % 60) } else { format!(" \u{b7} {s} s") }
        });
        k.p.theme_text(Face::Ui, 12.5, x, y + 8.0, &format!("Finished {}{took}", clock(e)), t.t3, w);
        y += 26.0;
    }
    // by what happened to the items: the review's own groups
    let mut rows: Vec<(String, String, bool)> = Vec::new();
    for fate in [Fate::Gone, Fate::Tool, Fate::Bin, Fate::Link, Fate::Compress, Fate::Shrink] {
        let of: Vec<&ItemLine> = lines.iter().filter(|l| !l.privacy && l.fate == fate && (l.freed > 0 || l.recycled > 0)).collect();
        if of.is_empty() {
            continue;
        }
        let bytes: u64 = of.iter().map(|l| if fate == Fate::Bin { l.recycled } else { l.freed }).sum();
        let n = if of.len() == 1 { "1 item".to_string() } else { format!("{} items", of.len()) };
        rows.push((fate.heading().to_string(), format!("{n} \u{b7} {}", size(bytes)), false));
    }
    if d.privacy_items + d.registry_items > 0 {
        rows.push(("Privacy items".into(), sprawl_shell::cleanup_logic::privacy_count(d.privacy_items + d.registry_items), false));
    }
    if let Some(left) = d.left_alone() {
        rows.push(("Left alone".into(), left, true));
    }
    for (name, value, warn) in &rows {
        let c = if *warn { t.warn } else { t.t1 };
        k.p.theme_text(Face::Ui, 12.5, x, y + 9.0, name, c, w * 0.5);
        let vw = k.p.theme_measure(Face::Ui, 12.5, value).min(w * 0.5);
        let value = k.p.elide(Face::Ui, 12.5, value, vw + 1.0);
        k.p.theme_text_right(Face::Ui, 12.5, x + w, y + 9.0, &value, if *warn { t.warn } else { t.t1 });
        y += 21.0;
    }
    if rows.is_empty() {
        y += k.para(Face::Ui, 12.5, x, y, w, &sprawl_shell::cleanup_logic::done_words(d), t.t2) + 4.0;
    }
    y += 6.0;
    // what couldn't go, and why (1.0.16's words)
    if !d.problems.is_empty() {
        let mut text = "Some things couldn't go (in use, no access, or no room in the Recycle Bin): they stay as they were.".to_string();
        for p in d.problems.iter().take(8) {
            text += &format!("\n{p}");
        }
        let h = k.p.paragraph_height(Face::Ui, 12.0, w - 24.0, &text);
        let warn = t.warn;
        k.wash(Rect::new(x, y, w, h + 16.0), warn, 0.14);
        k.para(Face::Ui, 12.0, x + 12.0, y + 8.0, w - 24.0, &text, t.t1);
        y += h + 16.0 + 10.0;
    }
    if let Some(keep) = &d.first_kept_path {
        y += k.para(Face::Ui, 12.0, x, y, w, &format!("{}.", sprawl_advisor::memory::keep_reason(keep)), t.t2) + 6.0;
    }
    if let Some(Err(e)) = &d.log {
        y += k.para(Face::Ui, 12.0, x, y, w, &format!("The clean-up finished, but its record couldn't be saved ({e}). Copy summary keeps what it removed."), t.warn) + 6.0;
    }
    // a privacy set held because its browser was open leads somewhere: close it, Check again
    if !d.privacy_open.is_empty() {
        let bw = k.button_w("Check again", None, Kind::Secondary);
        let text = sprawl_shell::cleanup_logic::close_then(&d.privacy_open);
        let tw = (w - bw - 10.0).max(1.0);
        let th = k.p.paragraph_height(Face::Ui, 12.0, tw, &text);
        let h = th.max(28.0);
        k.para(Face::Ui, 12.0, x, y + (h - th) / 2.0, tw, &text, t.warn);
        let mut right = x + w;
        k.button_left_of(&mut right, y + h / 2.0, 28.0, "Check again", None, Kind::Secondary, H::from(FlowHit::PrivacyAgain), false);
        y += h + 8.0;
    }
    // the registry parts that went, each with Put back (from the backup written first)
    if !d.registry.is_empty() {
        y += k.para(Face::Ui, 12.0, x, y, w, "Registry entries removed. Each part's values were copied to a backup first: Put back writes the removed values back; values written since stay.", t.t2) + 6.0;
        for r in &d.registry {
            let cy = y + 15.0;
            let mut right = x + w;
            if d.put_back(r) {
                // put back: the row stays, its button replaced by a plain line of the button's
                // width that takes no press, so nothing moves under the pointer
                let bw = k.button_w("Put back", None, Kind::Secondary);
                let lw = k.p.theme_measure(Face::Ui, 12.0, "Put back");
                k.p.theme_text_right(Face::Ui, 12.0, right - (bw - lw) / 2.0, cy, "Put back", t.t2);
                right -= bw + 8.0;
            } else {
                k.button_left_of(&mut right, cy, 28.0, "Put back", None, Kind::Secondary, H::from(FlowHit::RegBack(crate::clean_flow::reg_id(r))), false);
            }
            let n = if r.removed == 1 { "1 value".to_string() } else { format!("{} values", r.removed) };
            let nw = k.p.theme_measure(Face::Ui, 12.0, &n);
            k.p.theme_text_right(Face::Ui, 12.0, right, cy, &n, t.t2);
            // the part's title names what Put back writes: wrapped, never cut
            let th = k.fitted(Face::Ui, 12.0, x, y + 6.0, (right - nw - 10.0 - x).max(0.0), 18.0, &r.title, t.t1);
            y += (th + 16.0).max(34.0);
        }
        // what each Put back said, under the rows: it only ever adds below them, so no Put back
        // button moves (above them it would push every row down)
        for said in &d.registry_said {
            y += k.para(Face::Ui, 12.0, x, y + 2.0, w, said, t.t2) + 6.0;
        }
        y += 4.0;
    }
    // what came without a press while the result showed: under the rows, so it appears and
    // goes without moving a Put back (nothing under it takes a press)
    y = said_line(k, x, y, w, below);
    if !d.output.is_empty() {
        let text = d.output.join("\n");
        let h = k.p.paragraph_height(Face::Mono, 12.0, w - 20.0, &text);
        let shade = t.rowopen;
        k.p.rbox(Rect::new(x, y, w, h + 14.0), 5.0, shade);
        k.para(Face::Mono, 12.0, x + 10.0, y + 7.0, w - 20.0, &text, t.t1);
        y += h + 14.0 + 8.0;
    }
    if !d.prevention.is_empty() {
        k.lab(x, y + 8.0, "Keep it from coming back", w);
        y += 20.0;
        for tip in d.prevention.iter().take(5) {
            y += k.para(Face::Ui, 12.5, x, y, w, &format!("\u{2022} {tip}"), t.t2) + 3.0;
        }
    }
    y
}

/// What the running pane and the result say at their top: why the page's last press did
/// nothing (a disabled control's reason), then what the flow said last.
pub fn said_with(note: Option<&str>, said: Option<&str>) -> Option<String> {
    match (note, said) {
        (Some(n), Some(s)) => Some(format!("{n}\n{s}")),
        (Some(n), None) => Some(n.to_string()),
        (None, s) => s.map(str::to_string),
    }
}

/// The box under a result's rows, told `new` without a press while the result shows: `new` is
/// added after what the box says (unless it says that last already), so the box never gets
/// shorter. Shorter, it could pull the rows down under a resting pointer when the pane is
/// scrolled to its end (round 2 of PR 34).
pub fn below_with(old: Option<String>, new: &str) -> String {
    match old {
        Some(o) if o == new || o.ends_with(&format!("\n{new}")) => o,
        Some(o) => format!("{o}\n{new}"),
        None => new.to_string(),
    }
}

// ---- the review sheet -------------------------------------------------------------------------

/// What the sheet's list holds, row by row, so its height is known before it is drawn.
enum Line {
    /// A group's heading: its name (1.0.16's), its count, its size; the first one deletes for good.
    Group(String, String, String, bool),
    /// A row: its index in `picked`.
    Item(usize),
    HeldHead(String),
    Held(usize),
    KeptHead(String),
    Kept(String),
}

fn sheet_lines(r: &Review) -> Vec<Line> {
    let mut out = Vec::new();
    for (fate, heading, idx) in &r.groups {
        // "Deleted for good · 2 items · 1.2 GB": the name, the count and the size apart
        let mut parts = heading.split(" \u{b7} ");
        let name = parts.next().unwrap_or("").to_string();
        let count = parts.next().unwrap_or("").to_string();
        let total = parts.next().unwrap_or("").to_string();
        out.push(Line::Group(name, count, total, *fate == Fate::Gone));
        out.extend(idx.iter().map(|&i| Line::Item(i)));
    }
    if !r.held.is_empty() {
        out.push(Line::HeldHead(format!("Held back, not run \u{b7} {}", if r.held.len() == 1 { "1 item".to_string() } else { format!("{} items", r.held.len()) })));
        out.extend((0..r.held.len()).map(Line::Held));
    }
    if !r.kept.is_empty() {
        out.push(Line::KeptHead("Kept, because you chose to keep them:".into()));
        out.extend(r.kept.iter().take(6).map(|k| Line::Kept(k.display().to_string())));
        if r.kept.len() > 6 {
            out.push(Line::Kept(format!("and {} more", r.kept.len() - 6)));
        }
    }
    out
}

/// A tool's command is shown whole (R7): what runs is never cut short.
fn wraps(f: &sprawl_advisor::Finding) -> bool {
    matches!(sprawl_advisor::clean::action(f), Some((sprawl_advisor::clean::Action::Tool { .. }, _)))
}

/// The height of a review row's words under its title, in `w`: a tool's command and its scope
/// whole, wrapped between words and inside a long path too, so a path's end is never hidden;
/// other rows' words fitted.
fn row_words_h<H: Clone + PartialEq + std::fmt::Debug>(k: &mut Kit<H>, f: &sprawl_advisor::Finding, w: f32, words: &str) -> f32 {
    if wraps(f) {
        k.para_whole_h(Face::Ui, 12.0, w, words)
    } else {
        k.fitted_h(Face::Ui, 12.0, w, 16.0, words)
    }
}

/// What a privacy part says under what it removes: how many values a registry part would
/// remove; or, held back, that its values (a registry part) or its files couldn't be read.
pub fn privacy_note(p: &crate::clean_flow::PrivacyRow) -> Option<String> {
    match p.values {
        Some(1) => Some("1 value would be removed, after it is copied to a backup.".to_string()),
        Some(n) => Some(format!("{n} values would be removed, after they are copied to a backup.")),
        None if p.held && p.registry => Some("Its values couldn't be read now: it will be held back.".to_string()),
        // held with a plain reason (a browser that didn't close cleanly): said as it is
        None if p.held => Some(match &p.held_why {
            Some(why) => format!("{why}. It will be held back."),
            None => "Its files couldn't be read now: it will be held back.".to_string(),
        }),
        None => None,
    }
}

/// A line under a privacy part's files: a sentence, or a path (drawn as the files' own lines
/// are, whole and broken only where it must be).
#[derive(Clone, Debug, PartialEq)]
pub enum More {
    Words(String),
    Path(String),
}

/// What a privacy part's row says under its files: the line naming a database's side files,
/// each side file with its length, and how many rows would go (PR 27's confirmation).
pub fn privacy_more(p: &crate::clean_flow::PrivacyRow) -> Vec<More> {
    let mut out = Vec::new();
    if !p.held && !p.sides.is_empty() {
        out.push(More::Words(sprawl_shell::cleanup_logic::side_files_words(p.sides.len())));
        out.extend(p.sides.iter().map(|(path, b)| More::Path(format!("{} ({})", path.display(), size(*b)))));
    }
    if p.rows > 0 && !p.held {
        out.push(More::Words(format!("{}, in one transaction: all of them or none. The file may not get smaller.", sprawl_advisor::privacy::rows_words(p.rows))));
    }
    out
}

/// Where the sheet was drawn: the view that scrolls (everything between the title and
/// the buttons), how tall that content is, its scroll bar (track, thumb), and the red button.
#[derive(Clone, Copy, Debug, Default)]
pub struct SheetGeo {
    pub view: Rect,
    pub content: f32,
    pub bar: Option<(Rect, Rect)>,
    pub run: Rect,
}

/// The sheet's card for a page's pane `area`: centred over the page above its bar, so the
/// sheet's buttons are never where the bar's Review was (a double-click can't reach both).
pub fn sheet_card(area: Rect) -> Rect {
    let room = Rect::new(area.x, area.y, area.w, (area.h - crate::cleaners_draw::BAR_H).max(260.0).min(area.h));
    let cw = 900.0f32.min(area.w - 40.0).max(320.0);
    let ch = 700.0f32.min(room.h - 24.0).max(260.0);
    overlay::sheet_card(room, cw, ch)
}

/// The sheet over `area` (the page): the scrim, the card with the review, and its buttons.
/// Everything between the title and the buttons scrolls as one (the list, the privacy parts,
/// the warnings and the boxes), so nothing runs under the buttons or out of the card; a press
/// outside the view is never one of its boxes. `shown`: a text with paths as the page shows it
/// (a picture's fixture as C:).
#[allow(clippy::too_many_arguments)] // drawing call: the review and where it is drawn
pub fn sheet<H: Clone + PartialEq + std::fmt::Debug + From<FlowHit>>(k: &mut Kit<H>, area: Rect, r: &Review, c: &Cleanup, bin_on: bool, scroll_y: f32, free: Option<(u64, u64)>, drive: &str, said: Option<&str>, shown: &dyn Fn(&str) -> String, scan_again: bool, generation: u64) -> SheetGeo {
    let t = k.t;
    let pal = k.pal;
    overlay::draw_scrim(k.p, &pal, area, 8.0, 1.0);
    let card = sheet_card(area);
    let id = mdshared_ui::anim::Id::new(("Cleanup review", std::any::type_name::<H>(), generation));
    let entrance = crate::theme_style::PanelEntrance::begin(k.p, card.inset(-28.0), id);
    k.p.shadow_with(card, 10.0, pal.dark, 0.35);
    k.p.theme_frame(card, 10.0, if pal.dark { mix(pal.pane, mdshared_ui::gfx::rgb(0xFFFFFF), 0.04) } else { pal.pane }, t.edge);
    // a press anywhere on the page is the sheet's; nothing reaches the page under it
    k.hits.push((area, H::from(FlowHit::Card)));
    let old = k.p.clip(card);
    let (x, w) = (card.x + 22.0, card.w - 44.0);
    // the title and the steps
    let y = card.y + 16.0;
    let sw = steps_w(k, 1, true);
    steps(k, card.right() - 22.0 - sw, y + 12.0, 1, true);
    k.p.theme_text(Face::Semibold, 17.0, x, y + 12.0, &r.title, t.t0, (w - sw - 16.0).max(0.0));
    let top = y + 24.0 + 10.0;
    // the buttons, and what the last press said over them, stay; the rest scrolls between. A
    // longer message (a refusal naming every item held back) goes at the end of what scrolls,
    // so it never takes the room the review needs
    let (said, long_said) = match said {
        Some(s) if k.p.theme_measure(Face::Ui, 12.0, s) > w => (None, Some(s)),
        s => (s, None),
    };
    let said_h = said.map_or(0.0, |s| k.p.paragraph_height(Face::Ui, 12.0, w, s) + 6.0);
    let foot_h = 58.0 + said_h;
    let view = Rect::new(card.x + 1.0, top, card.w - 2.0, (card.bottom() - foot_h - top).max(0.0));
    k.hline(card.x + 1.0, view.y, card.w - 2.0);
    k.hline(card.x + 1.0, view.bottom(), card.w - 2.0);
    let inner = Rect::new(view.x, view.y + 1.0, view.w, (view.h - 2.0).max(0.0));
    let clip = k.p.clip(inner);
    let first = k.hits.len();
    let y0 = inner.y + 10.0 - scroll_y;
    let mut y = y0;
    // free space now and after: what the bin holds is freed only once it is emptied
    let gone: u64 = r.picked.iter().filter(|(_, f)| !sprawl_shell::cleanup_logic::goes_to_bin(f, bin_on)).map(|(_, f)| c.review_size(f, bin_on).0).sum();
    let binned: u64 = r.bytes.saturating_sub(gone);
    if let Some((total, free_now)) = free.filter(|_| !r.picked.is_empty()) {
        let now_t = format!("Free on {drive} now ");
        let now_v = size(free_now);
        let after = if binned > 0 {
            format!("after {}, and {} once the Recycle Bin is emptied", size(free_now + gone), size(free_now + gone + binned))
        } else {
            format!("after {}{}", if r.up_to { "up to " } else { "about " }, size(free_now + gone))
        };
        let cy = y + 8.0;
        let mut lx = x;
        lx += k.p.theme_text(Face::Ui, 12.0, lx, cy, &now_t, t.t2, w);
        lx += k.p.theme_text(Face::Semibold, 12.0, lx, cy, &now_v, t.t0, w) + 12.0;
        let aw = k.p.theme_measure(Face::Ui, 12.0, &after);
        let bar_w = (x + w - aw - 12.0 - lx).max(0.0);
        if bar_w > 60.0 && total > 0 {
            let used = total.saturating_sub(free_now);
            let parts = [BarPart::new(used as f32, t.t3, "Used", ""), BarPart::new(gone as f32, t.good, "Freed now", ""), BarPart::new(binned as f32, t.t3, "Once the bin is emptied", "").hatched()];
            stackbar::draw_with(k.p, &pal, Rect::new(lx, cy - 5.0, bar_w, 10.0), &parts, &StackLook::default().high_contrast(k.hc).track(t.line).whole(total as f32));
            lx += bar_w + 12.0;
        }
        k.p.theme_text(Face::Ui, 12.0, lx, cy, &after, t.t2, (x + w - lx).max(0.0));
        y += 22.0;
    }
    // 1.0.16's lead line (what is deleted without the Recycle Bin) and how the run goes about it
    if !r.lead.is_empty() {
        y += k.para(Face::Semibold, 13.0, x, y + 2.0, w, &r.lead, t.warn) + 4.0;
    }
    if !r.method.is_empty() {
        y += k.para(Face::Ui, 12.0, x, y + 2.0, w, &r.method, t.t2) + 2.0;
    }
    y += 8.0;
    // the list: groups, rows, what is held back, what is kept
    let lines = sheet_lines(r);
    if !lines.is_empty() {
        let list_top = y;
        let row = Rect::new(x + 1.0, y + 1.0, w - 2.0, 0.0);
        let mut ly = row.y;
        for line in &lines {
            ly = sheet_line(k, row, ly, line, r, c, bin_on, shown);
        }
        k.p.outline(Rect::new(x, list_top, w, ly + 1.0 - list_top), 8.0, t.line);
        y = ly + 1.0 + 10.0;
    }
    // the privacy parts, the warnings and the boxes, under the list
    y += below_list(k, x, w, r, c, true, y);
    if let Some(text) = long_said {
        y += k.para(Face::Ui, 12.0, x, y + 4.0, w, text, t.warn) + 8.0;
    }
    let content = y - y0 + 10.0;
    k.p.restore(clip);
    k.clip_hits(first, inner);
    let mut geo = SheetGeo { view: inner, content, bar: None, run: Rect::default() };
    if let Some((track, thumb)) = scroll::scrollbar(Rect::new(inner.right() - 10.0, inner.y, 10.0, inner.h), content, inner.h, scroll_y) {
        scroll::draw_scrollbar(k.p, &pal, track, thumb, k.hover.as_ref() == Some(&H::from(FlowHit::SheetBar)));
        k.hits.push((track, H::from(FlowHit::SheetBar)));
        geo.bar = Some((track, thumb));
    }
    if let Some(text) = said {
        k.para(Face::Ui, 12.0, x, card.bottom() - foot_h + 8.0, w, text, t.warn);
    }
    // Back, the promise, and the button that names what it does
    let fy = card.bottom() - 30.0;
    let mut left = x;
    let back_w = k.button_w("Back", None, Kind::Secondary).max(90.0);
    let br = Rect::new(left, fy - 16.0, back_w, 32.0);
    k.button(br, "Back", None, Kind::Secondary, H::from(FlowHit::Back), false);
    left = br.right() + 12.0;
    if scan_again {
        k.button_right_of(&mut left, fy, 32.0, "Scan again", None, Kind::Secondary, H::from(FlowHit::ScanAgain), false);
    }
    let mut right = x + w;
    let kind = if r.danger { Kind::Destructive } else { Kind::Primary };
    let before_run = k.hits.len();
    geo.run = k.button_left_of(&mut right, fy, 36.0, &r.button, None, kind, H::from(FlowHit::Run), !r.can_run);
    if !entrance.opaque() {
        k.hits.truncate(before_run);
    }
    let promise = "Nothing has been removed yet.";
    let pw = k.p.theme_measure(Face::Ui, 12.0, promise);
    if right - 8.0 - pw > left {
        k.p.theme_text(Face::Ui, 12.0, right - 4.0 - pw, fy, promise, t.t3, pw + 1.0);
    }
    k.p.restore(old);
    entrance.finish(k.p);
    // what this sheet shows of each database edit is what a yes runs, now that it is drawn:
    // shown with rows, those rows are its ceiling; shown as held back, it stays (WinUI notes
    // them as its confirmation is built and publishes them once it is on screen)
    for (f, preview) in &r.edits {
        c.note_edit_review(f, preview.as_ref());
    }
    c.shown_edit_reviews();
    geo
}

#[allow(clippy::too_many_arguments)] // drawing call: a line of the list and where it goes
fn sheet_line<H: Clone + PartialEq + std::fmt::Debug + From<FlowHit>>(k: &mut Kit<H>, view: Rect, y: f32, line: &Line, r: &Review, c: &Cleanup, bin_on: bool, shown: &dyn Fn(&str) -> String) -> f32 {
    let t = k.t;
    let (x, w) = (view.x, view.w);
    match line {
        Line::Group(name, count, total, gone) => {
            let row = Rect::new(x, y, w, GROUP_H);
            let ground = if *gone { mix(k.pal.pane, t.fail, 0.14) } else { t.rowopen };
            k.p.fill(row, ground);
            let cy = row.cy();
            let nw = k.p.theme_text(Face::Semibold, 12.5, x + 12.0, cy, name, if *gone { t.fail } else { t.t0 }, w * 0.7);
            k.p.theme_text(Face::Ui, 12.5, x + 12.0 + nw + 8.0, cy, count, t.t2, w * 0.3);
            k.p.theme_text_right(Face::Semibold, 12.5, x + w - 14.0, cy, total, t.t0);
            y + GROUP_H
        }
        Line::Item(i) => {
            let f = &r.picked[*i].1;
            let (words, right) = crate::clean_flow::review_row(c, f, bin_on);
            let words = shown(&words);
            let title = shown(&f.title);
            let rw = k.p.theme_measure(Face::Ui, 13.0, &right);
            let tw = (w - 12.0 - 22.0 - rw - 26.0).max(40.0);
            // the title and the path under it name what goes: wrapped when long, never cut
            let title_h = k.fitted_h(Face::Ui, 13.0, tw, 18.0, &title);
            let sub_h = row_words_h(k, f, tw, &words);
            let h = (ROW_H).max(10.0 + title_h + sub_h);
            let cy = y + h / 2.0;
            k.dot(x + 12.0 + 4.5, y + 15.0, risk_colour(&t, f.risk));
            let tx = x + 12.0 + 22.0;
            k.fitted(Face::Ui, 13.0, tx, y + 5.0, tw, 18.0, &title, t.t0);
            if wraps(f) {
                k.para_whole(Face::Ui, 12.0, tx, y + 5.0 + title_h, tw, &words, t.t3);
            } else {
                k.fitted(Face::Ui, 12.0, tx, y + 5.0 + title_h, tw, 16.0, &words, t.t3);
            }
            k.p.theme_text_right(Face::Ui, 13.0, x + w - 14.0, cy, &right, t.t0);
            k.hline(x, y + h - 1.0, w);
            y + h
        }
        Line::HeldHead(text) | Line::KeptHead(text) => {
            let row = Rect::new(x, y, w, GROUP_H);
            k.p.fill(row, t.rowopen);
            k.p.theme_text(Face::Semibold, 12.5, x + 12.0, row.cy(), text, t.t3, w - 24.0);
            y + GROUP_H
        }
        Line::Held(i) => {
            let (f, why) = &r.held[*i];
            let rw = k.p.theme_measure(Face::Ui, 13.0, "not run");
            let tw = (w - 12.0 - 22.0 - rw - 26.0).max(40.0);
            let why = shown(&format!("Held back: {why}"));
            let title = shown(&f.title);
            let title_h = k.fitted_h(Face::Ui, 13.0, tw, 18.0, &title);
            let sub_h = k.p.paragraph_height(Face::Ui, 12.0, tw, &why);
            let h = ROW_H.max(10.0 + title_h + sub_h);
            k.p.icon(glyph::WARN, 11.0, x + 12.0 + 5.0, y + 15.0, t.warn);
            let tx = x + 12.0 + 22.0;
            k.fitted(Face::Ui, 13.0, tx, y + 5.0, tw, 18.0, &title, t.t3);
            k.para(Face::Ui, 12.0, tx, y + 5.0 + title_h, tw, &why, t.warn);
            k.p.theme_text_right(Face::Ui, 13.0, x + w - 14.0, y + h / 2.0, "not run", t.t3);
            k.hline(x, y + h - 1.0, w);
            y + h
        }
        Line::Kept(path) => {
            let h = k.fitted(Face::Ui, 12.0, x + 22.0, y + 4.0, w - 34.0, 16.0, &shown(path), t.t3);
            y + (h + 8.0).max(24.0)
        }
    }
}

/// Under the list: the privacy parts (each with what it removes and its exact files), the scan's
/// age, what can't be brought back, the open applications, and the boxes. Drawn when `draw`, at
/// `y`; its height either way.
#[allow(clippy::too_many_arguments)] // drawing call: the review and where it is drawn
fn below_list<H: Clone + PartialEq + std::fmt::Debug + From<FlowHit>>(k: &mut Kit<H>, x: f32, w: f32, r: &Review, c: &Cleanup, draw: bool, y0: f32) -> f32 {
    let t = k.t;
    let mut y = y0;
    let para = |k: &mut Kit<H>, y: &mut f32, face: Face, sz: f32, indent: f32, text: &str, col: Rgb| {
        let h = if draw { k.para(face, sz, x + indent, *y, w - indent, text, col) } else { k.p.paragraph_height(face, sz, w - indent, text) };
        *y += h + 4.0;
    };
    // the privacy parts: deleted without the Recycle Bin, each whole or not at all
    if !r.privacy_rows.is_empty() {
        let top = y;
        y += 8.0;
        let inner = |k: &mut Kit<H>, y: &mut f32, sz: f32, indent: f32, text: &str, col: Rgb| {
            let h = if draw { k.para(Face::Ui, sz, x + 10.0 + indent, *y, w - 20.0 - indent, text, col) } else { k.p.paragraph_height(Face::Ui, sz, w - 20.0 - indent, text) };
            *y += h + 3.0;
        };
        inner(k, &mut y, 12.0, 0.0, PV_REVIEW_HEAD, t.t2);
        if r.privacy_rows.iter().any(|p| p.values.is_some()) {
            inner(k, &mut y, 12.0, 0.0, PV_REG_REVIEW, t.t2);
        }
        for p in &r.privacy_rows {
            let th = if draw {
                k.dot(x + 10.0 + 4.5, y + 9.0, risk_colour(&t, p.risk));
                k.fitted(Face::Ui, 13.0, x + 26.0, y, w - 36.0, 18.0, &p.title, t.t0)
            } else {
                k.fitted_h(Face::Ui, 13.0, w - 36.0, 18.0, &p.title)
            };
            y += th + 1.0;
            inner(k, &mut y, 12.0, 16.0, p.cost, t.warn);
            if let Some(note) = privacy_note(p) {
                inner(k, &mut y, 12.0, 16.0, &note, t.t3);
            }
            // its exact files: each path whole, wrapped when long
            for (path, b) in &p.files {
                let line = format!("{} ({})", path.display(), size(*b));
                let fh = if draw { k.fitted(Face::Ui, 12.0, x + 26.0, y, w - 36.0, 16.0, &line, t.t3) } else { k.fitted_h(Face::Ui, 12.0, w - 36.0, 16.0, &line) };
                y += fh + 1.0;
            }
            // a database's side files, each by name (a path as the files above), and its rows
            // (an "up to" ceiling)
            for line in privacy_more(p) {
                match line {
                    More::Words(text) => inner(k, &mut y, 12.0, 16.0, &text, t.t3),
                    More::Path(line) => {
                        let fh = if draw { k.fitted(Face::Ui, 12.0, x + 26.0, y, w - 36.0, 16.0, &line, t.t3) } else { k.fitted_h(Face::Ui, 12.0, w - 36.0, 16.0, &line) };
                        y += fh + 1.0;
                    }
                }
            }
        }
        inner(k, &mut y, 12.0, 0.0, sprawl_advisor::privacy::DELETED_NOTE, t.t3);
        if !r.privacy_open.is_empty() {
            let text = sprawl_shell::cleanup_logic::close_then(&r.privacy_open);
            let bw = k.button_w("Check again", None, Kind::Secondary);
            let tw = (w - 20.0 - bw - 10.0).max(1.0);
            let h = k.p.paragraph_height(Face::Ui, 12.0, tw, &text).max(28.0);
            if draw {
                let th = k.p.paragraph_height(Face::Ui, 12.0, tw, &text);
                k.para(Face::Ui, 12.0, x + 10.0, y + (h - th) / 2.0, tw, &text, t.warn);
                let mut right = x + w - 10.0;
                k.button_left_of(&mut right, y + h / 2.0, 26.0, "Check again", None, Kind::Secondary, H::from(FlowHit::CheckPrivacyAgain), false);
            }
            y += h + 3.0;
        }
        if draw {
            let cb = Rect::new(x + 10.0, y, w - 20.0, 26.0);
            let state = if c.privacy_ok() { TickState::Checked } else { TickState::Unchecked };
            let pal = k.pal;
            let rr = checkbox::rect(k.p, cb, PV_OK);
            checkbox::draw(k.p, &pal, rr, PV_OK, state, Default::default());
            k.hits.push((rr, H::from(FlowHit::PrivacyOk)));
        }
        y += 30.0;
        if draw {
            k.p.outline(Rect::new(x, top, w, y - top), 6.0, t.warn);
        }
        y += 8.0;
    }
    // everything changed since the scan began stays: an old scan leaves most of it
    if let Some(age) = &r.age {
        para(k, &mut y, Face::Ui, 12.0, 0.0, &format!("The scan is {age} old. What changed since it began is left alone, so this may free less than shown. Scan again first for a full clean-up."), t.warn);
    }
    for g in &r.gone_warnings {
        para(k, &mut y, Face::Ui, 12.0, 0.0, g, t.warn);
    }
    // an open application: a part that must have it closed stays, the rest skip what it holds
    if !r.must.is_empty() || !r.warn.is_empty() {
        let mut text = Vec::new();
        if !r.must.is_empty() {
            text.push(format!("{} {} open: close {} first, or its parts stay. Sprawl never closes a program.", r.must.join(", "), if r.must.len() == 1 { "is" } else { "are" }, if r.must.len() == 1 { "it" } else { "them" }));
        }
        if !r.warn.is_empty() {
            text.push(format!("{} {} open: files in use are skipped.", r.warn.join(", "), if r.warn.len() == 1 { "is" } else { "are" }));
        }
        let text = text.join(" ");
        let bw = k.button_w("Check again", None, Kind::Secondary);
        let h = k.p.paragraph_height(Face::Ui, 12.0, w - 24.0 - bw - 30.0, &text).max(28.0);
        if draw {
            let warn = t.warn;
            k.wash(Rect::new(x, y, w, h + 14.0), warn, 0.14);
            k.p.icon(glyph::WARN, 13.0, x + 16.0, y + 7.0 + h / 2.0, warn);
            let th = k.p.paragraph_height(Face::Ui, 12.0, w - 24.0 - bw - 30.0, &text);
            k.para(Face::Ui, 12.0, x + 30.0, y + 7.0 + (h - th) / 2.0, w - 24.0 - bw - 30.0, &text, t.t1);
            let mut right = x + w - 10.0;
            k.button_left_of(&mut right, y + 7.0 + h / 2.0, 26.0, "Check again", None, Kind::Secondary, H::from(FlowHit::CheckAgain), false);
        }
        y += h + 14.0 + 6.0;
    }
    if r.own {
        if draw {
            let cb = Rect::new(x, y, w, 26.0);
            let state = if c.own_ok() { TickState::Checked } else { TickState::Unchecked };
            let pal = k.pal;
            let rr = checkbox::rect(k.p, cb, r.own_words);
            checkbox::draw(k.p, &pal, rr, r.own_words, state, Default::default());
            k.hits.push((rr, H::from(FlowHit::OwnOk)));
        }
        y += 30.0;
    }
    y - y0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clean_flow::tests::finding;
    use mdshared_ui::gfx::Gfx;
    use sprawl_advisor::clean::Action;

    /// A tool's row in the review: its command's scope, a path longer than the row with no
    /// space in it, wraps inside the path (so its end shows), where a plain paragraph would run
    /// it off the row on one line.
    #[test]
    fn an_external_commands_scope_wraps_inside_a_long_path() {
        let mut gfx = Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(400, 300);
        let mut p = mdshared_ui::gfx::Painter::new(&mut bmp, &mut gfx, 1.0);
        let pal = crate::look::palette(true, false);
        let t = crate::cleaners_draw::tones(&pal, &crate::look::ink(true), false);
        let mut k: Kit<FlowHit> = Kit { p: &mut p, pal, t, hc: false, hits: Vec::new(), hover: None, held: None };
        let long = format!(r"C:\Users\Ada\{}\npm-cache\_cacache", "verylongfoldername".repeat(12));
        let tool = finding("npm", Risk::Green, Action::Tool { command: format!("npm cache clean --force --cache \"{long}\"") });
        let words = format!("Runs: npm cache clean in {long}");
        let w = 300.0;
        let line = k.p.paragraph_height(Face::Ui, 12.0, w, "x");
        let whole = row_words_h(&mut k, &tool, w, &words);
        assert!(whole > 3.0 * line, "the path wraps onto lines of its own: {whole} for lines of {line}");
        assert_eq!(whole, k.p.paragraph_height_wrapped(Face::Ui, 12.0, w, &words, mdshared_ui::gfx::Wrap::Anywhere));
        // what the words-only wrap would take: the path on one line, its end past the row
        assert!(k.p.paragraph_height(Face::Ui, 12.0, w, &words) < whole);
        assert!(k.p.theme_measure(Face::Ui, 12.0, &long) > w);
    }

    /// A registry part whose values the review couldn't read says its values couldn't be read,
    /// not files; a browser part's files; one it read says how many values go.
    #[test]
    fn a_held_registry_part_speaks_of_values() {
        use crate::clean_flow::tests::Bench;
        let mut b = Bench::new(vec![], vec![crate::clean_flow::tests::registry_finding(), crate::clean_flow::tests::privacy_finding()]);
        // neither read as the review opened: both held back
        let unread = crate::clean_flow::tests::Fake::default();
        *unread.values.borrow_mut() = None;
        *unread.preview.borrow_mut() = None;
        b.review_all_in(&unread);
        let a = b.active();
        let r = crate::clean_flow::review(&b.c, &a, &b.memory, true, None, std::time::SystemTime::now(), &b.shown);
        let notes: Vec<Option<String>> = r.privacy_rows.iter().map(privacy_note).collect();
        assert_eq!(notes, [Some("Its values couldn't be read now: it will be held back.".to_string()), Some("Its files couldn't be read now: it will be held back.".to_string())]);
        let mut b = Bench::new(vec![], vec![crate::clean_flow::tests::registry_finding()]);
        b.review_all();
        let a = b.active();
        let r = crate::clean_flow::review(&b.c, &a, &b.memory, true, None, std::time::SystemTime::now(), &b.shown);
        assert_eq!(privacy_note(&r.privacy_rows[0]).as_deref(), Some("2 values would be removed, after they are copied to a backup."));
    }
}
