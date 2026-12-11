//! The Advisor list's controls and cards that batch 8 adds (`advisor_draw` has the page): Sort
//! and Show, Find duplicate files with what it says, Compare options with the plans, the Growth
//! part's card and what the scan can't see. Heights are worked out from the widths and the text,
//! never from what a press did, so a press moves nothing above the pointer.

use mdshared_ui::controls::button::Kind;
use mdshared_ui::gfx::{mix, Face, Rect};
use sprawl_shell::advisor_logic::{Only, Sort};

use crate::advisor_page::{AdvisorPage, Hit};
use crate::kit::Kit;
use crate::listing::size;

type K<'a, 'p> = Kit<'a, 'p, Hit>;

const CHIP_H: f32 = 22.0;
const LABEL_W: f32 = 38.0;

/// One chip of a row of choices: the pill, lit when it is the choice.
fn chip(k: &mut K, r: Rect, label: &str, on: bool, hit: Hit) {
    let (t, hover) = (k.t, k.hover.as_ref() == Some(&hit));
    let accent = k.pal.accent;
    if on {
        let fill = mix(k.pal.pane, accent, 0.2);
        k.p.rbox(r, r.h / 2.0, fill);
        k.p.outline(r, r.h / 2.0, accent);
    } else {
        if hover {
            let h = k.pal.hover;
            k.p.rbox(r, r.h / 2.0, h);
        }
        k.p.outline(r, r.h / 2.0, t.line);
    }
    k.p.text(if on { Face::Semibold } else { Face::Ui }, 12.5, r.x + 11.0, r.cy(), label, if on { t.t0 } else { t.t2 }, r.w);
    k.hits.push((r, hit));
}

/// A named row of chips, wrapped to the room: the row's height.
fn chips(k: &mut K, view: Rect, y: f32, name: &str, items: &[(String, bool, Hit)]) -> f32 {
    let x0 = view.x + 12.0 + LABEL_W;
    let right = view.right() - 12.0;
    let t3 = k.t.t3;
    k.p.text(Face::Ui, 12.0, view.x + 12.0, y + CHIP_H / 2.0, name, t3, LABEL_W);
    let (mut x, mut row) = (x0, 0.0f32);
    for (label, on, hit) in items {
        let w = k.p.measure(if *on { Face::Semibold } else { Face::Ui }, 12.5, label) + 22.0;
        if x + w > right && x > x0 {
            x = x0;
            row += CHIP_H + 4.0;
        }
        chip(k, Rect::new(x, y + row, w, CHIP_H), label, *on, hit.clone());
        x += w + 6.0;
    }
    row + CHIP_H + 4.0
}

/// The controls at the top of the list: Sort and Show, Find duplicate files (and what it says),
/// Compare options with its plans. The next y.
pub fn controls(pg: &AdvisorPage, k: &mut K, view: Rect, mut y: f32) -> f32 {
    let t = k.t;
    y += 6.0;
    let r = pg.report.as_ref();
    let compressed = pg.cl.borrow().memory.compressed.len();
    // nothing found, nothing compressed: no Sort or Show for an empty list
    let any = r.is_some_and(|r| !r.findings.is_empty()) || compressed > 0 || pg.only == Only::Compressed;
    if any {
        let sorts = [("Recommended", Sort::Recommended), ("Size", Sort::Size), ("Risk", Sort::Risk), ("Owner", Sort::Owner)];
        let items: Vec<_> = sorts.iter().map(|&(l, s)| (l.to_string(), pg.sort == s, Hit::Sort(s))).collect();
        y += chips(k, view, y, "Sort", &items);
        let mut shows = vec![("All".to_string(), Only::All), ("Can clean now".into(), Only::Runnable), ("My own files".into(), Only::Decide)];
        // only once Sprawl has compressed something
        if compressed > 0 || pg.only == Only::Compressed {
            shows.push((format!("Compressed ({compressed})"), Only::Compressed));
        }
        let items: Vec<_> = shows.into_iter().map(|(l, o)| (l, pg.only == o, Hit::Show(o))).collect();
        y += chips(k, view, y, "Show", &items);
    }
    // the duplicate search, and the plans for a goal
    let x0 = view.x + 12.0;
    let right = view.right() - 12.0;
    let mut x = x0;
    let find_label = if pg.dupes.is_some() { "Stop" } else { "Find duplicate files" };
    let find_hit = if pg.dupes.is_some() { Hit::StopDupes } else { Hit::FindDupes };
    let fw = k.button_w(find_label, None, Kind::Secondary);
    let cw = k.button_w("Compare options", None, Kind::Secondary);
    let find = Rect::new(x, y, fw, 26.0);
    k.button(find, find_label, None, Kind::Secondary, find_hit, r.is_none() || pg.blocked.is_some() || pg.analysing());
    x += fw + 8.0;
    if x + cw > right {
        x = x0;
        y += 26.0 + 4.0;
    }
    k.button(Rect::new(x, y, cw, 26.0), "Compare options", None, Kind::Secondary, Hit::CompareOptions, r.is_none());
    y += 26.0 + 6.0;
    // what the search says: its progress, then what it found. The slot keeps two lines once it
    // has been used, so the rows under it don't move when it changes.
    let said = match (&pg.dupes, &pg.dupes_note) {
        (Some(d), _) => Some(d.status.clone()),
        (None, Some(n)) => Some(n.clone()),
        _ => None,
    };
    if let Some(text) = said {
        let w = view.w - 24.0;
        let h = k.p.paragraph_height(Face::Ui, 12.0, w, &text).max(2.0 * 17.0);
        k.para(Face::Ui, 12.0, x0, y, w, &text, t.t3);
        y += h + 6.0;
    }
    if pg.goal_options {
        y = options_card(pg, k, view, y);
    }
    k.hline(view.x, y, view.w);
    y + 1.0
}

/// The plans that would free the goal that was compared, as alternatives (1.0.16's words).
fn options_card(pg: &AdvisorPage, k: &mut K, view: Rect, y: f32) -> f32 {
    let t = k.t;
    let x = view.x + 12.0;
    let w = view.w - 24.0;
    if pg.goal_changed() {
        let h = k.p.paragraph_height(Face::Ui, 12.0, w, crate::advisor_page::GOAL_CHANGED);
        k.para(Face::Ui, 12.0, x, y, w, crate::advisor_page::GOAL_CHANGED, t.warn);
        return y + h + 10.0;
    }
    let Some((need, plans)) = pg.plans() else { return y };
    // the height first, then the wash behind it, then the text
    let cl = pg.cl.borrow();
    let lines = |k: &mut K, face: Face, sz: f32, w: f32, text: &str| k.p.paragraph_height(face, sz, w, text);
    let inner = w - 20.0;
    let layout = |k: &mut K, draw: bool, top: f32| -> f32 {
        let mut y = top + 10.0;
        let tx = x + 10.0;
        let head = format!("Options to free {}", size(need));
        if draw {
            k.p.text(Face::Semibold, 14.0, tx, y + 9.0, &head, t.t0, inner - 70.0);
        }
        y += 22.0;
        let intro = "Lowest cost first. These are alternatives: do not add their totals together. Nothing runs until you choose items and confirm the review.";
        let h = lines(k, Face::Ui, 12.0, inner, intro);
        if draw {
            k.para(Face::Ui, 12.0, tx, y, inner, intro, t.t2);
        }
        y += h + 8.0;
        for option in plans.iter() {
            let remaining = need.saturating_sub(option.bytes);
            let outcome = if remaining == 0 {
                if option.estimated { "could cover the goal (estimate)" } else { "covers the goal" }.to_string()
            } else {
                format!("{} still needed", size(remaining))
            };
            let title = format!("{}: {}{} ({})", option.title, if option.estimated { "up to " } else { "" }, size(option.bytes), outcome);
            let h = lines(k, Face::Semibold, 13.0, inner, &title);
            if draw {
                k.para(Face::Semibold, 13.0, tx, y, inner, &title, t.t0);
            }
            y += h + 2.0;
            let h = lines(k, Face::Ui, 12.0, inner, option.cost);
            if draw {
                k.para(Face::Ui, 12.0, tx, y, inner, option.cost, t.t2);
            }
            y += h + 4.0;
            for &i in option.findings.iter().take(6) {
                let Some(f) = pg.report.as_ref().and_then(|r| r.findings.get(i)) else { continue };
                let (bytes, est) = cl.cleanup.review_size(f);
                let line = format!("{}: {}{}", crate::advisor_draw::shown_text(pg, &f.title), if est { "up to " } else { "" }, size(bytes));
                let h = lines(k, Face::Ui, 12.0, inner - 10.0, &line);
                if draw {
                    k.para(Face::Ui, 12.0, tx + 10.0, y, inner - 10.0, &line, t.t2);
                }
                y += h + 2.0;
            }
            if option.findings.len() > 6 {
                let line = format!("And {} more; the review lists every item.", option.findings.len() - 6);
                let h = lines(k, Face::Ui, 12.0, inner, &line);
                if draw {
                    k.para(Face::Ui, 12.0, tx, y, inner, &line, t.t3);
                }
                y += h + 2.0;
            }
            for m in &option.moves {
                let line = format!(
                    "{} \u{2192} {}: {} on the source disk; destination needs {}. Planned free space: {} before, {} after this move.",
                    m.game.name,
                    m.destination,
                    size(m.game.bytes),
                    size(m.game.destination_need),
                    size(m.free_before),
                    size(m.free_after)
                );
                let h = lines(k, Face::Ui, 12.0, inner - 10.0, &line);
                if draw {
                    k.para(Face::Ui, 12.0, tx + 10.0, y, inner - 10.0, &line, t.t2);
                }
                y += h + 2.0;
                let path = crate::advisor_draw::shown_text(pg, &m.game.path.display().to_string());
                let h = k.p.paragraph_height_wrapped(Face::Mono, 11.0, inner - 10.0, &path, mdshared_ui::gfx::Wrap::Anywhere);
                if draw {
                    k.para_whole(Face::Mono, 11.0, tx + 10.0, y, inner - 10.0, &path, t.t3);
                }
                y += h + 4.0;
            }
            if !option.moves.is_empty() {
                let line = "Steam > Settings > Storage: add a library on the destination drive, select the named games, then Move. Recheck free space in Steam first; other programs may have used it. Steam performs the move; Sprawl never moves game files itself.";
                let h = lines(k, Face::Ui, 12.0, inner, line);
                if draw {
                    k.para(Face::Ui, 12.0, tx, y, inner, line, t.warn);
                }
                y += h + 4.0;
            }
            if !option.findings.is_empty() {
                let label = if option.moves.is_empty() { "Tick this option for review" } else { "Tick its cleanup part for review" };
                let frozen = pg.frozen().is_some();
                if draw {
                    let bw = k.button_w(label, None, Kind::Secondary);
                    let r = Rect::new(tx, y, bw, 28.0);
                    k.button(r, label, None, Kind::Secondary, Hit::GoalOption(option.kind), frozen);
                    if let Some(why) = pg.frozen() {
                        k.hits.push((r, Hit::Why(why.into())));
                    }
                }
                y += 28.0 + 4.0;
            }
            y += 6.0;
        }
        if let Some(r) = pg.report.as_ref() {
            for f in r.findings.iter().filter(|f| matches!(&f.source, sprawl_advisor::Source::Rule(id) if id == "remedy.move-known-folder")).take(4) {
                let line = format!("{}: {}", f.title, f.evidence.join(" "));
                let h = lines(k, Face::Ui, 12.0, inner, &line);
                if draw {
                    k.para(Face::Ui, 12.0, tx, y, inner, &line, t.t2);
                }
                y += h + 4.0;
            }
        }
        let foot = "Game moves are offered only for registered Steam installs with enough room on another fixed drive. Other launchers and folders need their owner's supported workflow. Estimates and disk space can change; check the final review and the destination.";
        let h = lines(k, Face::Ui, 11.0, inner, foot);
        if draw {
            k.para(Face::Ui, 11.0, tx, y, inner, foot, t.t3);
        }
        y + h + 12.0 - top
    };
    let h = layout(k, false, y);
    k.wash(Rect::new(view.x + 6.0, y, view.w - 12.0, h), k.pal.accent, 0.1);
    let hide_w = k.button_w("Hide", None, Kind::Subtle);
    let hide = Rect::new(view.right() - 12.0 - 10.0 - hide_w, y + 6.0, hide_w, 26.0);
    layout(k, true, y);
    k.button(hide, "Hide", None, Kind::Subtle, Hit::GoalHide, false);
    y + h + 8.0
}

// ---- Growth -------------------------------------------------------------------------------------

const NOT_YET: &str = "Growth rates and 'full in N days' need scans of this folder at least a day apart. Scans closer together still show in History and Tideline.";

/// A row of small buttons from `x`, wrapped to `right`: the next y.
fn links(k: &mut K, view: Rect, mut y: f32, items: &[(&str, Hit)]) -> f32 {
    let (x0, right) = (view.x + 12.0, view.right() - 12.0);
    let mut x = x0;
    for (label, hit) in items {
        let w = k.button_w(label, None, Kind::Secondary);
        if x + w > right && x > x0 {
            x = x0;
            y += 28.0 + 6.0;
        }
        k.button(Rect::new(x, y, w, 28.0), label, None, Kind::Secondary, hit.clone(), false);
        x += w + 8.0;
    }
    y + 28.0 + 8.0
}

/// 1.0.16's Growth part (`growth_card`): how the folder grew since the scan before, how soon the
/// drive fills at that rate, the folders that grew with a Show for each, and the links to
/// History, Tideline and the map's colour.
pub fn growth(pg: &AdvisorPage, k: &mut K, view: Rect, mut y: f32) -> f32 {
    use sprawl_advisor::growth::signed;
    let t = k.t;
    let (x, w) = (view.x + 12.0, view.w - 24.0);
    y += 10.0;
    let (Some(r), Some(tree)) = (pg.report.as_ref(), pg.analysed.as_ref()) else { return y };
    let g = r.growth.as_ref();
    let mut head = String::new();
    if let Some(g) = g {
        if let Some(since) = g.since {
            head += &format!("{} since {}", signed(g.change), sprawl_advisor::facts::month_year(since));
            if g.gone > 0 {
                head += &format!(" ({} was in things no longer here)", size(g.gone));
            }
        }
        if let Some(rate) = g.per_day {
            head += &format!("{}about {} a day", if head.is_empty() { "" } else { ", " }, signed(rate as i64));
        }
    }
    let Some(g) = g.filter(|_| !head.is_empty()) else {
        // no earlier scan of this folder to compare with (or it is still being read)
        let text = if pg.growth_pending() { "Reading History..." } else { NOT_YET };
        let h = k.p.paragraph_height(Face::Ui, 12.0, w, text);
        k.para(Face::Ui, 12.0, x, y, w, text, t.t3);
        y += h + 10.0;
        return links(k, view, y, &[("Play it in History", Hit::GrowthHistory), ("See it as Tideline", Hit::GrowthTide)]);
    };
    let full = g.full_in_days.map(|d| {
        if d < 30.0 {
            (t.alert, format!("At this rate the drive is full in about {d:.0} days."))
        } else if d < 365.0 {
            (t.warn, format!("At this rate the drive is full in about {:.0} weeks.", d / 7.0))
        } else {
            (t.t3, "At this rate the drive has room for over a year.".to_string())
        }
    });
    let title = format!("Growth: {head}");
    let h = k.p.paragraph_height(Face::Semibold, 13.0, w, &title);
    k.para(Face::Semibold, 13.0, x, y, w, &title, t.t0);
    y += h + 8.0;
    y = links(k, view, y, &[("Colour the map by growth", Hit::GrowthPaint), ("Play it in History", Hit::GrowthHistory), ("See it as Tideline", Hit::GrowthTide)]);
    if let Some((c, text)) = full {
        let h = k.p.paragraph_height(Face::Ui, 12.0, w, &text);
        k.para(Face::Ui, 12.0, x, y, w, &text, c);
        y += h + 8.0;
    }
    for gr in g.grew.iter().filter(|gr| gr.node < tree.nodes.len()) {
        let show_w = k.button_w("Show", None, Kind::Secondary);
        let delta = signed(gr.delta);
        let dw = k.p.measure(Face::Ui, 12.0, &delta);
        let room = (w - show_w - dw - 24.0).max(40.0);
        let path = crate::advisor_draw::shown_text(pg, &tree.path_of(gr.node).display().to_string());
        let why = gr.why.join("; ");
        let ph = k.p.paragraph_height_wrapped(Face::Ui, 12.0, room, &path, mdshared_ui::gfx::Wrap::Anywhere);
        let wh = if why.is_empty() { 0.0 } else { k.p.paragraph_height(Face::Ui, 12.0, room, &why) };
        let h = (ph + wh + 10.0).max(34.0);
        k.para_whole(Face::Ui, 12.0, x, y + 5.0, room, &path, t.t1);
        if !why.is_empty() {
            k.para(Face::Ui, 12.0, x, y + 5.0 + ph, room, &why, t.t3);
        }
        k.p.text_right(Face::Ui, 12.0, x + w - show_w - 10.0, y + h / 2.0, &delta, t.warn);
        k.button(Rect::new(x + w - show_w, y + (h - 28.0) / 2.0, show_w, 28.0), "Show", None, Kind::Secondary, Hit::GrowthShow(gr.node), false);
        k.hline(view.x, y + h, view.w);
        y += h + 1.0;
    }
    y + 8.0
}

// ---- the space the scan can't see ---------------------------------------------------------------

/// What the Not seen by the scan group says: what the drive uses that no folder the scan read
/// accounts for, and what usually explains it (1.0.16's card).
pub fn unseen(pg: &AdvisorPage, k: &mut K, view: Rect, mut y: f32) -> f32 {
    let t = k.t;
    let (x, w) = (view.x + 12.0, view.w - 24.0);
    y += 8.0;
    let h = pg.report.as_ref().and_then(|r| r.hidden.as_ref());
    let Some(h) = h else {
        let text = if pg.extras_pending() { crate::advisor_page::UNSEEN_WORKING } else { crate::advisor_page::UNSEEN_NOT_DRIVE };
        let ph = k.p.paragraph_height(Face::Ui, 12.0, w, text);
        k.para(Face::Ui, 12.0, x, y, w, text, t.t3);
        k.hline(view.x, y + ph + 8.0, view.w);
        return y + ph + 9.0;
    };
    let head = if h.notable {
        format!("{} used on the drive that the scan can't see", size(h.gap.unsigned_abs()))
    } else {
        format!("Nothing notable: the drive and the scan differ by {}", size(h.gap.unsigned_abs()))
    };
    let hh = k.p.paragraph_height(Face::Semibold, 13.0, w, &head);
    k.para(Face::Semibold, 13.0, x, y, w, &head, t.t0);
    y += hh + 6.0;
    if h.notable {
        for p in &h.parts {
            let size_text = p.bytes.map(|b| format!(" ({})", size(b))).unwrap_or_default();
            let line = format!("{}{size_text}: {}", p.label, p.note);
            let ph = k.p.paragraph_height(Face::Ui, 12.0, w, &line);
            k.para(Face::Ui, 12.0, x, y, w, &line, t.t2);
            y += ph + 6.0;
        }
    }
    k.hline(view.x, y + 2.0, view.w);
    y + 3.0
}
