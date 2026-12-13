use crate::theme_style::DrawTheme;
use mdshared_ui::controls::button::Kind;
use crate::theme_style::field::{self, Look};
use mdshared_ui::gfx::{Face, Rect};

use crate::ask_ai::{Hit, Pane};
use crate::kit::Kit;

pub const REPLY_CHECK: &str = "Verify this AI reply before cleaning.";

pub fn button<H: Clone + PartialEq + std::fmt::Debug + From<Hit>>(k: &mut Kit<H>, x: f32, y: f32, w: f32, label: &str, hit: Hit) {
    let width = k.button_w(label, None, Kind::Secondary).min(w);
    k.button(Rect::new(x, y, width, 26.0), label, None, Kind::Secondary, hit.into(), false);
}

#[allow(clippy::too_many_arguments)]
pub fn pane<H: Clone + PartialEq + std::fmt::Debug + From<Hit>>(k: &mut Kit<H>, view: Rect, mut y: f32, ai: &mut Pane,
    examples: &[&str], caret_on: bool, more: bool, available: bool, pending: (usize, usize), saved_more: Option<&str>) -> f32 {
    let x = view.x + 12.0;
    let w = (view.w - 26.0).max(1.0);
    ai.rect = Rect::default();
    if !available {
        return y + k.para_whole(Face::Ui, 12.5, x, y, w, "AI is unavailable in this run.", k.t.t2);
    }

    let input = Rect::new(x, y, w, 29.0);
    if input.y >= view.y && input.bottom() <= view.bottom() {
        ai.rect = input;
        field::draw(k.p, &k.pal, input, &mut ai.field, Look {
            focused: ai.focused, high_contrast: k.hc, ..Look::default()
        }, caret_on && ai.focused);
    }
    y += 36.0;
    let mut left = x;
    let (label, hit) = if ai.status.is_some() { ("Stop", Hit::Stop) } else { ("Ask", Hit::Send) };
    k.button_right_of(&mut left, y + 13.0, 26.0, label, None, Kind::Secondary, hit.into(), false);
    if !ai.log.is_empty() || ai.status.is_some() {
        k.button_right_of(&mut left, y + 13.0, 26.0, "New chat", None, Kind::Secondary, Hit::Clear.into(), false);
    }
    k.button_right_of(&mut left, y + 13.0, 26.0, "Set up AI", None, Kind::Secondary, Hit::Setup.into(), false);
    y += 34.0;
    if ai.status.is_none() && more {
        button(k, x, y, w, "Find more with AI", Hit::More);
        y += 34.0;
    }
    if let Some(saved) = saved_more {
        y += k.para_whole(Face::Ui, 12.5, x, y, w, saved, k.t.t1) + 10.0;
    }

    if let Some((id, query, _)) = &ai.consent {
        y += k.para_whole(Face::Ui, 12.5, x, y, w, &format!("Allow a DuckDuckGo search for “{query}”?"), k.t.t0) + 5.0;
        let actions = [("Allow once", Hit::AllowOnce(*id)), ("Allow for this session", Hit::AllowSession(*id)), ("Don't search", Hit::Deny(*id))];
        for (label, hit) in actions {
            button(k, x, y, w, label, hit);
            y += 30.0;
        }
    }
    if let Some(line) = &ai.status {
        y += k.para_whole(Face::Ui, 12.0, x, y, w, line, k.t.t3) + 6.0;
    }
    if let Some(text) = &ai.partial {
        y += k.para_whole(Face::Ui, 12.5, x, y, w, text, k.t.t1) + 8.0;
    }
    if let Some(filter) = &ai.filter {
        let label = if filter.is_empty() { "Clear the map filter".into() } else { format!("Apply filter {filter}") };
        button(k, x, y, w, &label, Hit::ApplyFilter(filter.clone()));
        y += 32.0;
    }
    if let Some(s) = &ai.suggestion {
        y += k.para_whole(Face::Ui, 12.5, x, y, w, &s.why, k.t.t1) + 4.0;
        for (part, reason) in &s.reasons {
            y += k.para_whole(Face::Ui, 12.0, x, y, w, &format!("{part} · {reason}"), k.t.t2) + 4.0;
        }
        button(k, x, y, w, "Tick suggestions for review", Hit::TickSuggested);
        y += 30.0;
        button(k, x, y, w, "Dismiss suggestions", Hit::DismissSuggested);
        y += 32.0;
    }
    for note in &ai.proposal_notes {
        y += k.para_whole(Face::Ui, 12.0, x, y, w, note, k.t.t2) + 5.0;
    }
    for (count, word, hit) in [(pending.0, "rule", Hit::ReviewRules), (pending.1, "cleaner", Hit::ReviewCleaners)] {
        if count > 0 {
            let label = format!("Review {}", sprawl_shell::format::plural(count as u64, word));
            button(k, x, y, w, &label, hit);
            y += 32.0;
        }
    }
    if !ai.log.is_empty() {
        for (user, text) in ai.log.iter().rev() {
            let who = if *user { "You" } else { "AI" };
            k.p.theme_text(Face::Semibold, 12.5, x, y + 8.0, who, k.t.t2, w);
            y += 18.0 + k.para_whole(Face::Ui, 12.5, x, y + 18.0, w, text, k.t.t1) + 10.0;
        }
    } else if ai.status.is_none() {
        for &example in examples {
            button(k, x, y, w, example, Hit::Example(example.into()));
            y += 30.0;
        }
    }
    y
}
