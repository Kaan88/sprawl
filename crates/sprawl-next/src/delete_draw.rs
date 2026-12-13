//! The manual Delete's drawing: the card at the bottom right while a check or a Delete runs
//! (1.0.16's `DeleteCard`: its title, bar, line, Stop and its note), and the sheet over the
//! window for its question and its messages (1.0.16's `ask.rs` card: a title, the words that
//! scroll past 420 px, the action's button in the warning colour when it deletes for good or
//! warns, and No; or OK alone). Where each button was drawn is kept for the events
//! ([`SheetUi`](crate::deleting::SheetUi)).

use crate::theme_style::DrawTheme;
use std::time::Instant;

use crate::theme_style::button::{self, Kind};
use mdshared_ui::gfx::{rgb, Face, Painter, Rect, Wrap};
use mdshared_ui::scroll::{self, BarPointer};
use mdshared_ui::theme::Palette;
use mdshared_ui::viewport::Viewport;

use crate::deleting::{Btn, Deleting, Modal};
use crate::look::Ink;

/// The card: 400 wide, 20 from the window's right and 36 from its bottom (over the footer).
const CARD_W: f32 = 400.0;
const CARD_RIGHT: f32 = 20.0;
const CARD_BOTTOM: f32 = 36.0;
/// The question's card: 380 to 560 wide, 24 from the window's edges; its words scroll past 420.
const SHEET_MIN: f32 = 380.0;
const SHEET_MAX: f32 = 560.0;
const SHEET_MARGIN: f32 = 24.0;
const BODY_MAX: f32 = 420.0;
const BODY_SIZE: f32 = 13.0;
const BODY_LINE: f32 = 18.0;

/// The card's note (1.0.16's, the same during the check).
/// The card's place in a window `w` by `h`, its last line `note` measured with `p`.
pub fn card_rect(p: &mut Painter, w: f32, h: f32, note: &str) -> Rect {
    let note = p.paragraph_height_wrapped(Face::Ui, 12.0, CARD_W - 28.0, note, Wrap::Words);
    let height = 10.0 + 20.0 + 8.0 + 6.0 + 8.0 + 30.0 + 8.0 + note + 10.0;
    Rect::new(w - CARD_RIGHT - CARD_W, h - CARD_BOTTOM - height, CARD_W, height)
}

/// The card's state for the events: where Stop was drawn, the pointer over it, a press held on it.
#[derive(Default)]
pub struct CardUi {
    pub card: Rect,
    pub stop: Rect,
    pub hover: bool,
    pub armed: bool,
}

impl CardUi {
    pub fn press_stop(&mut self, x: f32, y: f32) {
        self.armed = self.stop.contains(x, y);
    }

    pub fn release_stop(&mut self, x: f32, y: f32) -> bool {
        std::mem::take(&mut self.armed) && self.stop.contains(x, y)
    }
}

/// Draws what the Delete has on screen: the card, then the sheet on top (over everything).
#[allow(clippy::too_many_arguments)]
pub fn paint(d: &mut Deleting, ui: &mut CardUi, bar: &BarPointer, p: &mut Painter, window: Rect, pal: &Palette, ink: &Ink, high_contrast: bool, now: Instant) {
    ui.card = Rect::default();
    ui.stop = Rect::default();
    if let Some((title, sub, share)) = d.card_words() {
        let note = d.card_note();
        let r = card_rect(p, window.w, window.h, note);
        ui.card = r;
        let entrance = crate::theme_style::PanelEntrance::begin(p, r.inset(-28.0), mdshared_ui::anim::Id::new("Overwrite progress"));
        p.shadow(r, 8.0, pal.dark);
        p.theme_frame(r, 8.0, pal.popup, ink.alert);
        let x = r.x + 14.0;
        let inner = r.w - 28.0;
        let mut y = r.y + 10.0;
        p.theme_text(Face::Semibold, 14.0, x, y + 10.0, &title, pal.text, inner);
        y += 20.0 + 8.0;
        let track = Rect::new(x, y, 372.0_f32.min(inner), 6.0);
        p.rbox(track, 3.0, pal.press);
        if share > 0.0 {
            p.rbox(Rect::new(track.x, track.y, (track.w * share as f32).max(6.0), 6.0), 3.0, ink.alert);
        }
        y += 6.0 + 8.0;
        let stop_w = p.theme_measure(Face::Ui, button::TEXT, "Stop") + 2.0 * button::PAD;
        ui.stop = Rect::new(r.right() - 14.0 - stop_w, y, stop_w, 30.0);
        p.theme_text(Face::Ui, 12.0, x, y + 15.0, &sub, pal.muted, (inner - stop_w - 12.0).max(1.0));
        let clip = p.clip(ui.stop);
        button::draw(p, pal, ui.stop, "Stop", Kind::Secondary, button::Look { hovered: ui.hover, pressed: ui.hover && ui.armed, high_contrast, ..button::Look::default() });
        p.restore(clip);
        y += 30.0 + 8.0;
        p.paragraph_wrapped(Face::Ui, 12.0, x, y, inner, note, pal.muted, Wrap::Words);
        entrance.finish(p);
    }
    let Some(m) = d.modals.front_mut() else { return };
    let (title, text, yes, danger) = match m {
        Modal::Notice { title, text, .. } => (title.clone(), text.clone(), None, false),
        Modal::Recovery { title, text, .. } => (title.to_string(), text.clone(), None, false),
        Modal::Confirm { ask, text, danger, .. } => (ask.q.title.to_string(), text.clone(), Some(ask.q.yes), *danger),
        Modal::Other { review, .. } => {
            let (title, yes) = sprawl_shell::manual_delete::title_yes(review.permanent);
            (title.into(), review.text.clone(), Some(yes), review.permanent)
        }
        Modal::Overwrite { text, .. } => (crate::overwriting::TITLE.to_string(), text.clone(), Some(crate::overwriting::YES), true),
        Modal::ConfirmWipe { approval, .. } => (approval.title(), approval.question.clone(), Some(crate::wiping::BUTTON), true),
        Modal::WipeResult { title, text, close, .. } => (title.to_string(), text.clone(), close.then_some(crate::wiping::CLOSE_BUTTON), false),
    };
    let ui = m.ui();
    sheet(p, window, pal, ink, high_contrast, &title, &text, yes, danger, ui, bar);
    // Record the first paint for the confirm button's double-click guard.
    ui.opened.get_or_insert(now);
}

/// The height of `text` in the sheet's words, `w` wide: each line a paragraph, 2 apart, an
/// empty line one line high.
fn body_height(p: &mut Painter, text: &str, w: f32) -> f32 {
    text.split('\n').map(|l| if l.is_empty() { BODY_LINE } else { p.paragraph_height_wrapped(Face::Ui, BODY_SIZE, w, l, Wrap::Anywhere).max(BODY_LINE) } + 2.0).sum()
}

#[allow(clippy::too_many_arguments)]
fn sheet(p: &mut Painter, window: Rect, pal: &Palette, ink: &Ink, high_contrast: bool, title: &str, text: &str, yes: Option<&str>, danger: bool, ui: &mut crate::deleting::SheetUi, bar: &BarPointer) {
    let width = SHEET_MAX.min(window.w - 2.0 * SHEET_MARGIN).max(SHEET_MIN.min(window.w - 2.0 * SHEET_MARGIN)).max(1.0);
    let inner = width - 44.0;
    let body_w = inner - 16.0;
    let title_h = p.paragraph_height_wrapped(Face::Semibold, 17.0, inner, title, Wrap::Anywhere).max(22.0);
    let height = body_height(p, text, body_w);
    // the card's room: its padding (18 above and below), the title, two gaps of 14 and the buttons
    let chrome = 18.0 + title_h + 14.0 + 14.0 + button::HEIGHT + 18.0;
    let visible = height.min(BODY_MAX).min((window.h - 2.0 * SHEET_MARGIN - chrome).max(BODY_LINE));
    let card = Rect::new(window.cx() - width / 2.0, window.cy() - (visible + chrome) / 2.0, width, visible + chrome);
    p.fill_a_over_chrome(window, if pal.dark { rgb(0x000000) } else { rgb(0x18263C) }, 0.48);
    let id = mdshared_ui::anim::Id::new("Delete sheet");
    if ui.opened.is_none() { crate::theme_style::Style::current().entrance(id, false); }
    let entrance = crate::theme_style::PanelEntrance::begin(p, card.inset(-28.0), id);
    p.shadow(card, 10.0, pal.dark);
    let edge = if high_contrast { pal.line } else if danger { ink.fail } else { ink.link };
    p.theme_frame(card, 10.0, pal.popup, edge);
    let x = card.x + 22.0;
    let mut y = card.y + 18.0;
    p.paragraph_wrapped(Face::Semibold, 17.0, x, y, inner, title, pal.text, Wrap::Anywhere);
    y += title_h + 14.0;
    let area = Rect::new(x, y, inner, visible);
    ui.visible = visible;
    ui.max_scroll = (height - visible).max(0.0);
    ui.scroll = ui.scroll.clamp(0.0, ui.max_scroll);
    ui.body = area;
    if let Some((track, thumb)) = scroll::scrollbar(area, height, visible, ui.scroll) {
        scroll::draw_scrollbar(p, pal, track, thumb, bar.active().0);
    }
    let clip = p.clip(area);
    let mut ly = area.y - ui.scroll;
    for line in text.split('\n') {
        let h = if line.is_empty() { BODY_LINE } else { p.paragraph_wrapped(Face::Ui, BODY_SIZE, x, ly, body_w, line, pal.text, Wrap::Anywhere).max(BODY_LINE) };
        ly += h + 2.0;
    }
    p.restore(clip);
    // the buttons, at the right: the action's and No, or OK alone; 8 apart
    let by = area.bottom() + 14.0;
    let mut right = card.right() - 22.0;
    let no_label = if yes.is_some() { "No" } else { "OK" };
    let no_w = (p.theme_measure(Face::Ui, button::TEXT, no_label) + 2.0 * button::PAD).max(74.0);
    ui.no = Rect::new(right - no_w, by, no_w, button::HEIGHT);
    right = ui.no.x - 8.0;
    let look = |b: Btn, kb: bool| button::Look {
        hovered: ui.hover == Some(b),
        pressed: ui.hover == Some(b) && ui.armed == Some(b),
        focused: kb,
        high_contrast,
        ..button::Look::default()
    };
    match yes {
        Some(label) => {
            let w = (p.theme_measure(Face::Ui, button::TEXT, label) + 2.0 * button::PAD).max(74.0);
            ui.yes = Rect::new(right - w, by, w, button::HEIGHT);
            button::draw(p, pal, ui.yes, label, if danger { Kind::Destructive } else { Kind::Primary }, look(Btn::Yes, ui.on_yes));
            button::draw(p, pal, ui.no, "No", Kind::Secondary, look(Btn::No, !ui.on_yes));
        }
        None => {
            ui.yes = Rect::default();
            button::draw(p, pal, ui.no, "OK", Kind::Primary, look(Btn::No, true));
        }
    }
    ui.card = card;
    entrance.finish_confirm(p, card, &ui.confirm);
}

/// The sheet's scroll bar, for its pointer: the bars and a viewport over the body as drawn.
pub fn sheet_bars(ui: &crate::deleting::SheetUi) -> (scroll::Bars, Viewport) {
    let content = ui.visible + ui.max_scroll;
    let mut vp = Viewport::new((0.0, f64::from(content)), (0.0, f64::from(ui.visible)));
    vp.offset.1 = f64::from(ui.scroll);
    ((scroll::scrollbar(ui.body, content, ui.visible, ui.scroll), None), vp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deleting::SheetUi;
    use crate::theme_style::{self, Style};
    use mdshared_ui::anim::{Animator, Clock, ManualClock};
    use mdshared_ui::gfx::Gfx;
    use mdshared_ui::keys::KeyName;
    use sprawl_shell::theme_options::Picks;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    fn lively() -> Style {
        let mut picks = Picks::default();
        assert!(picks.set("motion", "lively"));
        Style::from_picks(&picks, false, false)
    }

    fn save(name: &str, bitmap: &mdshared_text::Bitmap) {
        if let Some(dir) = std::env::var_os("SPRAWL_THEME_FRAME_DIR") {
            bitmap.write_png(&std::path::PathBuf::from(dir).join(name)).unwrap();
        }
    }

    #[test]
    fn overwrite_stop_uses_its_final_top_edge_from_the_first_frame() {
        let mut d = Deleting::default();
        d.pretend_running();
        d.run.as_mut().unwrap().verb = sprawl_shell::manual_delete::DeleteVerb::Overwrite;
        let mut ui = CardUi::default();
        let clock = ManualClock::new();
        let mut anim = Animator::new();
        lively().apply_motion_policy(&mut anim);
        let _style = lively().scope();
        let mut gfx = Gfx::new();
        let mut bitmap = mdshared_text::Bitmap::new(690, 370);
        let window = Rect::new(0.0, 0.0, 690.0, 370.0);
        let (pal, ink) = (crate::look::palette(false, false), crate::look::ink(false));
        let bar = BarPointer::default();
        let mut draw = |d: &mut Deleting, ui: &mut CardUi, ms, file| {
            clock.set(Duration::from_millis(ms));
            anim.begin_frame(clock.now());
            {
                let _motion = theme_style::motion_scope(Some(&mut anim));
                let mut p = Painter::new(&mut bitmap, &mut gfx, 1.0);
                p.fill(window, pal.page);
                paint(d, ui, &bar, &mut p, window, &pal, &ink, false, clock.now());
            }
            anim.end_frame();
            save(file, &bitmap);
        };
        draw(&mut d, &mut ui, 0, "overwrite-stop-first.png");
        let stop = ui.stop;
        let (x, y) = (stop.cx(), stop.y + 0.5);
        assert!(!ui.release_stop(x, y));
        ui.press_stop(x, y);
        draw(&mut d, &mut ui, 48, "overwrite-stop-48ms.png");
        assert_eq!(stop, ui.stop);
        assert!(ui.release_stop(x, y));
        d.stop();
        assert!(d.run.as_ref().unwrap().stop.load(Ordering::Relaxed));
    }

    #[test]
    fn delete_no_works_on_the_first_paint_but_yes_requires_a_new_press_when_opaque() {
        let clock = ManualClock::new();
        let mut anim = Animator::new();
        lively().apply_motion_policy(&mut anim);
        anim.set_max_step(Duration::from_secs(1));
        let _style = lively().scope();
        let mut gfx = Gfx::new();
        let mut bitmap = mdshared_text::Bitmap::new(690, 370);
        let window = Rect::new(0.0, 0.0, 690.0, 370.0);
        let (pal, ink) = (crate::look::palette(false, false), crate::look::ink(false));
        let mut ui = SheetUi::new();
        let delay = Duration::from_millis(100);
        let mut draw = |ui: &mut SheetUi, ms, file| {
            clock.set(Duration::from_millis(ms));
            anim.begin_frame(clock.now());
            {
                let _motion = theme_style::motion_scope(Some(&mut anim));
                let mut p = Painter::new(&mut bitmap, &mut gfx, 1.0);
                p.fill(window, pal.page);
                sheet(&mut p, window, &pal, &ink, false, "Delete permanently?", "This file cannot be restored.",
                    Some("Delete"), true, ui, &BarPointer::default());
                ui.opened.get_or_insert(clock.now());
            }
            anim.end_frame();
            save(file, &bitmap);
            clock.now()
        };
        let first = draw(&mut ui, 0, "delete-confirm-first.png");
        let (yes, no) = (ui.yes, ui.no);
        assert_eq!(ui.release(yes.cx(), yes.cy()), None);
        assert_eq!(ui.press(no.cx(), no.y + 0.5, 1, first, delay), Some(Btn::No));
        assert_eq!(ui.release(no.cx(), no.y + 0.5), Some(Btn::No));
        let during = draw(&mut ui, 125, "delete-confirm-125ms.png");
        assert_eq!((yes, no), (ui.yes, ui.no));
        assert!(ui.settled(during, delay));
        assert_eq!(ui.key(&KeyName::Enter, false, true, during, delay), Some(Btn::No));
        let before = draw(&mut ui, 320, "delete-confirm-before-arming.png");
        assert_eq!(ui.press(yes.cx(), yes.cy(), 1, before, delay), None);
        assert!(ui.swallow);
        let opaque = draw(&mut ui, 341, "delete-confirm-settled.png");
        assert_eq!(ui.release(yes.cx(), yes.cy()), None, "release on the now-visible button cannot arm it");
        assert_eq!(ui.press(yes.cx(), yes.cy(), 2, opaque, delay), None);
        assert_eq!(ui.release(yes.cx(), yes.cy()), None);
        assert!(ui.swallow);
        assert_eq!(ui.press(yes.cx(), yes.cy(), 1, opaque, delay), Some(Btn::Yes));
        assert_eq!(ui.release(yes.cx(), yes.cy()), Some(Btn::Yes));
    }
}
