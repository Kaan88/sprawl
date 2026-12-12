//! What the Advisor remembers, drawn (`advisor_page::remembered` changes it): Remembered's cards
//! in 1.0.16's order (`memory_cards`): what was learned on this PC with Forget learning, the
//! findings hidden by the user's choices with Undo, the rule files not used, proposed rules,
//! the preferences and folder labels with the box to remember one; then the
//! folders Sprawl compressed (`advisor_draw`'s list). Also the details' decisions on a finding
//! (Keep it, Not now, I still use this, Manage this Steam library myself) and the findings'
//! "Not recommended again" fold. Heights come from the widths and the text, never from a press.

use crate::theme_style::DrawTheme;
use mdshared_ui::controls::button::Kind;
use mdshared_ui::gfx::{Face, Rect};
use mdshared_ui::glyph;
use sprawl_shell::remembered as rem;

use crate::advisor_draw::{row_draw, shown_text};
use crate::advisor_page::{AdvisorPage, Geo, Hit};
use crate::kit::Kit;

type K<'a, 'p> = Kit<'a, 'p, Hit>;

const FOLD_H: f32 = 34.0;
const LINE_H: f32 = 40.0;
const BOX_H: f32 = 30.0;

/// A fold's heading: its arrow and words; a press opens or closes it.
fn fold(k: &mut K, view: Rect, y: f32, text: &str, open: bool, hit: Hit) -> f32 {
    let t = k.t;
    let r = Rect::new(view.x, y, view.w, FOLD_H);
    k.p.fill(r, t.rowopen);
    if k.hover.as_ref() == Some(&hit) {
        let hover = k.pal.hover;
        k.p.fill(r, hover);
    }
    k.hline(view.x, r.bottom() - 1.0, view.w);
    let cy = r.cy();
    k.p.icon(if open { glyph::DOWN } else { glyph::RIGHT }, 12.0, view.x + 18.0, cy, t.t3);
    k.p.theme_text(Face::Semibold, 13.0, view.x + 34.0, cy, text, t.t0, view.w - 46.0);
    k.hits.push((r, hit));
    r.bottom()
}

/// A line of words with a button at its right (1.0.16's `row_with_button`): the words wrap, so
/// the line is as tall as they need.
fn line_with_button(k: &mut K, view: Rect, y: f32, text: &str, label: &str, hit: Hit, why: Option<&str>) -> f32 {
    let t = k.t;
    let x = view.x + 24.0;
    let bw = k.button_w(label, None, Kind::Secondary);
    let room = (view.right() - 14.0 - bw - 10.0 - x).max(1.0);
    let h = k.fitted_h(Face::Ui, 12.5, room, 17.0, text);
    let r = Rect::new(view.x, y, view.w, (h + 16.0).max(LINE_H));
    k.fitted(Face::Ui, 12.5, x, r.y + (r.h - h) / 2.0, room, 17.0, text, t.t1);
    let mut right = view.right() - 14.0;
    let br = k.button_left_of(&mut right, r.cy(), 26.0, label, None, Kind::Secondary, hit, why.is_some());
    if let Some(why) = why {
        k.hits.push((br, Hit::Why(why.into())));
    }
    k.hline(view.x + 12.0, r.bottom() - 1.0, view.w - 24.0);
    r.bottom()
}

/// Words under a heading, in the list's grey.
fn words(k: &mut K, view: Rect, y: f32, text: &str) -> f32 {
    let t3 = k.t.t3;
    let h = k.para(Face::Ui, 12.0, view.x + 12.0, y + 8.0, view.w - 24.0, text, t3);
    y + h + 14.0
}

/// Remembered's cards, from `y` in the list's `view`; where the preference box is goes to
/// `geo`. The folders Sprawl compressed follow (the caller's).
pub fn remembered(pg: &AdvisorPage, k: &mut K, view: Rect, mut y: f32, geo: &mut Geo) -> f32 {
    let t = k.t;
    let cl = pg.cl.borrow();
    let m = &cl.memory;
    // a change refused, said on the button: a run that writes nothing, or a clean-up running
    let frozen = pg.frozen();
    // what was learned on this PC
    if let Some(text) = rem::learned(m) {
        let x = view.x + 12.0;
        k.p.theme_text(Face::Semibold, 13.0, x, y + 18.0, rem::LEARNED_TITLE, t.t0, view.w - 24.0);
        y += 30.0;
        y += k.para(Face::Ui, 12.0, x, y, view.w - 24.0, &text, t.t2) + 8.0;
        let mut left = x;
        let br = k.button_right_of(&mut left, y + 15.0, 28.0, "Forget learning", None, Kind::Secondary, Hit::ForgetLearning, frozen.is_some());
        if let Some(why) = frozen {
            k.hits.push((br, Hit::Why(why.into())));
        }
        y += 30.0 + 10.0;
        k.hline(view.x, y - 1.0, view.w);
    }
    // the findings hidden by the user's choices, each with Undo
    let kept = pg.kept_rows();
    if !kept.is_empty() {
        y = fold(k, view, y, &rem::hidden_line(kept.len(), pg.show_kept), pg.show_kept, Hit::KeptShow);
        if pg.show_kept {
            for (key, text, _) in &kept {
                y = line_with_button(k, view, y, &shown_text(pg, text), "Undo", Hit::Undo(key.clone()), frozen);
            }
        }
    }
    // the rule files of the user's own that didn't pass the checks
    if let Some(r) = pg.report.as_ref().filter(|r| !r.refused.is_empty()) {
        let x = view.x + 12.0;
        k.p.theme_text(Face::Semibold, 13.0, x, y + 18.0, "Rule files not used", t.warn, view.w - 24.0);
        y += 30.0;
        y += k.para(Face::Ui, 12.0, x, y, view.w - 24.0, "These files in your rules folder didn't pass Sprawl's checks, so nothing in them is offered. Fix or remove them.", t.t3) + 6.0;
        for (file, why) in &r.refused {
            let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let text = format!("{name}  {}", sprawl_advisor::facts::clean_text_to(why, 600));
            y += k.para(Face::Ui, 12.0, x, y, view.w - 24.0, &text, t.t2) + 4.0;
        }
        y += 8.0;
        k.hline(view.x, y - 1.0, view.w);
    }
    if !m.proposals.is_empty() {
        y = words(k, view, y, "Rules the AI proposes. Approved rules are used when Sprawl checks the scan again. Cleaning still requires your review and confirmation.");
        let x = view.x + 12.0;
        let w = view.w - 26.0;
        let disabled = frozen.is_some() || !cl.policy.persist || !cl.policy.profile || cl.cleanup.is_reviewing();
        for p in &m.proposals {
            let risk = sprawl_shell::advisor_findings::risk_label(p.risk);
            let remedy = match p.remedy {
                sprawl_advisor::Remedy::Info => "Explain",
                sprawl_advisor::Remedy::Delete => "Delete",
                sprawl_advisor::Remedy::Uninstall => "Suggest uninstalling",
                _ => "Other action",
            };
            y += k.para_whole(Face::Semibold, 13.0, x, y, w, &p.title, t.t0) + 4.0;
            let minimum = p.min_bytes.map_or_else(String::new, |n| format!(" · From {}", crate::listing::size(n)));
            y += k.para_whole(Face::Ui, 12.0, x, y, w, &format!("{remedy} · {risk}{minimum}"), t.t2) + 4.0;
            y += k.para_whole(Face::Ui, 12.5, x, y, w, &p.why, t.t1) + 4.0;
            for path in &p.paths {
                y += k.para_whole(Face::Mono, 11.5, x, y, w, path, t.t2) + 3.0;
            }
            let item = crate::ai_proposals::Item::Rule(std::rc::Rc::new(p.clone()));
            y = crate::ai_proposals::buttons(k, view, y + 4.0, item, disabled);
            k.hline(view.x, y, view.w);
            y += 8.0;
        }
    }
    if !m.cleaner_proposals.is_empty() {
        let n = sprawl_shell::format::plural(m.cleaner_proposals.len() as u64, "proposed cleaner");
        y = line_with_button(k, view, y, &n, "Review in Cleaners", crate::ask_ai::Hit::ReviewCleaners.into(), None);
        k.hline(view.x, y - 1.0, view.w);
    }
    let command = format!("Use Sprawl from your own Claude Code\n{}", crate::mcp_setup::setup_command());
    y = line_with_button(k, view, y, &command, "Copy setup command", Hit::CopyMcpSetup, None);
    // the preferences and folder labels, and the box to remember one
    y = fold(k, view, y, &rem::remembers_line(m, pg.show_memory), pg.show_memory, Hit::MemShow);
    if pg.show_memory {
        let x = view.x + 24.0;
        let bw = k.button_w("Remember", None, Kind::Secondary);
        let box_w = (view.right() - 14.0 - bw - 8.0 - x).clamp(1.0, 360.0);
        let r = Rect::new(x, y + 8.0, box_w, BOX_H);
        geo.pref = r;
        k.hits.push((r, Hit::Pref));
        let mut left = r.right() + 8.0;
        let br = k.button_right_of(&mut left, r.cy(), 28.0, "Remember", None, Kind::Secondary, Hit::PrefAdd, frozen.is_some());
        if let Some(why) = frozen {
            k.hits.push((br, Hit::Why(why.into())));
        }
        y = r.bottom() + 8.0;
        k.hline(view.x + 12.0, y - 1.0, view.w - 24.0);
        for (i, p) in m.prefs.iter().enumerate() {
            y = line_with_button(k, view, y, &rem::pref_row(p), "Forget", Hit::ForgetPref(i, p.text.clone()), frozen);
        }
        for (i, l) in m.labels.iter().enumerate() {
            y = line_with_button(k, view, y, &shown_text(pg, &rem::label_row(l)), "Forget", Hit::ForgetLabel(i, l.pattern.clone()), frozen);
        }
    }
    y
}

/// The findings' "Not recommended again" fold, when learning keeps any out (1.0.16's
/// `AdvQuiet`): its words, and its rows when open.
pub fn quiet(pg: &AdvisorPage, k: &mut K, view: Rect, mut y: f32) -> f32 {
    let Some(r) = pg.report.as_ref() else { return y };
    if r.quiet.is_empty() {
        return y;
    }
    y = fold(k, view, y, &rem::quiet_line(r.quiet.len(), pg.show_quiet), pg.show_quiet, Hit::QuietShow);
    y = words(k, view, y, rem::QUIET_NOTE);
    k.hline(view.x, y - 1.0, view.w);
    if pg.show_quiet {
        for (row, group) in pg.quiet_shown() {
            y = row_draw(pg, k, view, y, row, group);
        }
    }
    y
}

/// The details' decisions on the picked finding (1.0.16's second row of buttons): Keep it, Not
/// now, I still use this, and, under a Steam library, Manage this Steam library myself. They
/// wrap when the pane is narrow. While a clean-up runs a press says why.
pub fn decisions(pg: &AdvisorPage, k: &mut K, x: f32, mut y: f32, w: f32, f: &sprawl_advisor::Finding) -> f32 {
    let frozen = pg.frozen();
    let mut items: Vec<(&str, Hit)> = vec![("Keep it", Hit::Keep), ("Not now", Hit::Later), ("I still use this", Hit::StillUse)];
    if sprawl_advisor::learning::steam_library(&f.path).is_some() {
        items.push(("Manage this Steam library myself", Hit::ManageLibrary));
    }
    let mut left = x;
    for (label, hit) in items {
        let bw = k.button_w(label, None, Kind::Secondary);
        if left + bw > x + w && left > x {
            left = x;
            y += 30.0 + 8.0;
        }
        let br = k.button_right_of(&mut left, y + 15.0, 30.0, label, None, Kind::Secondary, hit, frozen.is_some());
        if let Some(why) = frozen {
            k.hits.push((br, Hit::Why(why.into())));
        }
    }
    y + 30.0
}
