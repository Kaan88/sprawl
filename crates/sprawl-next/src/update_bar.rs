//! The update bar: what a signed newer release says (its title, what the user has, its notes)
//! and three buttons, in the corner above the footer as the WinUI front end's update card.
//!
//! Update and restart applies it (`update_steps`), and the line under the notes says what that
//! is doing or why it didn't work (1.0.16's `UpdateStatus`, in the warning colour). As in
//! 1.0.16 the buttons stay as they are while it runs: a second press does nothing. Later hides
//! the bar (an update already under way goes on); Skip this version hides it and the window
//! remembers the version.

use crate::theme_style::DrawTheme;
use crate::theme_style::button::{self, Kind};
use mdshared_ui::gfx::{Face, Painter, Rect, Wrap};
use mdshared_ui::host::{Button, Event};
use mdshared_ui::press::Armed;
use mdshared_ui::scroll::{self, BarPointer};
use mdshared_ui::theme::Palette;
use mdshared_ui::viewport::Viewport;
use std::time::Instant;

use crate::help::Scroll;
use crate::look::Ink;

/// The bar's width, as the WinUI card's.
const WIDTH: f32 = 400.0;
/// Its distance from the window's right edge, and from the footer.
const RIGHT: f32 = 20.0;
const ABOVE_FOOT: f32 = 8.0;
const PAD_X: f32 = 14.0;
const PAD_Y: f32 = 10.0;
/// The notes show this tall at most, then scroll (the WinUI card's ScrollViewer).
const NOTES_MAX: f32 = 300.0;
const BUTTON_H: f32 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Btn {
    Now,
    Later,
    Skip,
}

/// What an event did to the bar.
#[derive(Debug, PartialEq, Eq)]
pub enum Out {
    /// Not the bar's: the page takes it.
    Unused,
    /// The bar took it (a press, a move or the wheel over it).
    Used,
    Later,
    Skip,
    /// Update and restart was pressed.
    Now,
}

pub struct UpdateBar {
    pub version: String,
    title: String,
    sub: String,
    notes: String,
    status: String,
    /// The line says a failure or a refusal (the warning colour), not what is under way.
    status_warn: bool,
    rect: Rect,
    buttons: [Rect; 3],
    notes_area: Rect,
    scroll: Scroll,
    bar: BarPointer,
    armed: Armed<Btn>,
    hover: Option<Btn>,
    /// A left press that began on the bar is held: its moves and its release are the bar's.
    /// A press that began elsewhere (a scroll bar's thumb under the bar's corner) is the page's
    /// until it is let go, wherever it goes.
    own_press: bool,
    foreign_press: bool,
    confirm: crate::theme_style::ConfirmArm,
}

impl UpdateBar {
    pub fn new(version: &str, title: String, sub: String, notes: String, status: String) -> UpdateBar {
        UpdateBar {
            version: version.to_string(),
            title,
            sub,
            notes,
            status,
            status_warn: true,
            rect: Rect::default(),
            buttons: [Rect::default(); 3],
            notes_area: Rect::default(),
            scroll: Scroll::default(),
            bar: BarPointer::new(),
            armed: Armed::new(),
            hover: None,
            own_press: false,
            foreign_press: false,
            confirm: Default::default(),
        }
    }

    /// Where the bar was drawn last (empty before its first frame).
    #[cfg(test)]
    pub fn rect(&self) -> Rect {
        self.rect
    }

    #[cfg(test)]
    pub fn button(&self, which: Btn) -> Rect {
        self.buttons[which as usize]
    }

    #[cfg(test)]
    pub fn says(&self) -> &str {
        &self.status
    }

    /// The line under the notes ("" for none): why applying didn't work or won't start
    /// (`warn`: the warning colour, as 1.0.16's `UpdateStatus`), or what is under way (the
    /// secondary text colour, so a download in progress doesn't read as a failure).
    pub fn set_status(&mut self, status: &str, warn: bool) {
        self.status = status.to_string();
        self.status_warn = warn;
    }

    #[cfg(test)]
    pub fn says_warning(&self) -> bool {
        self.status_warn
    }

    #[cfg(test)]
    pub fn notes_top(&self) -> f32 {
        self.scroll.top()
    }

    pub fn cancel_press(&mut self) {
        self.armed.cancel();
        self.bar.cancel();
        self.hover = None;
        self.own_press = false;
        self.foreign_press = false;
    }

    fn scrollbar(&self) -> Option<(Rect, Rect)> {
        scroll::scrollbar(self.notes_area, self.scroll.height(), self.scroll.visible(), self.scroll.top())
    }

    fn button_at(&self, x: f32, y: f32) -> Option<Btn> {
        [Btn::Now, Btn::Later, Btn::Skip].into_iter().find(|b| self.buttons[*b as usize].contains(x, y))
    }

    /// The bar's say in `event`, the pointer being at `pointer` (the wheel carries no place).
    pub fn event(&mut self, event: &Event, pointer: (f32, f32)) -> Out {
        if self.rect.w <= 0.0 {
            return Out::Unused;
        }
        if let Event::Press { x, y, button: Button::Left, .. } = event {
            if self.button_at(*x, *y) == Some(Btn::Now) && !self.confirm.allows(false) {
                return Out::Used;
            }
        }
        let bars = (self.scrollbar(), None);
        let mut viewport = Viewport::new((0.0, f64::from(self.scroll.height())), (0.0, f64::from(self.scroll.visible())));
        viewport.offset.1 = f64::from(self.scroll.top());
        let outcome = crate::listing::bar_pointer_event(&mut self.bar, &mut viewport, bars, event, Instant::now());
        self.scroll.set_top(viewport.offset.1 as f32);
        if outcome.taken() {
            self.hover = None;
            return Out::Used;
        }
        match event {
            Event::PointerMove { x, y } => {
                if self.foreign_press {
                    self.hover = None;
                    return Out::Unused;
                }
                self.hover = self.button_at(*x, *y);
                if self.rect.contains(*x, *y) || self.own_press { Out::Used } else { Out::Unused }
            }
            Event::PointerLeave => {
                self.hover = None;
                Out::Unused
            }
            Event::Press { x, y, button: Button::Left, .. } => {
                if !self.rect.contains(*x, *y) {
                    self.foreign_press = true;
                    return Out::Unused;
                }
                self.own_press = true;
                self.armed.cancel();
                if let Some(b) = self.button_at(*x, *y) {
                    self.armed.press(b);
                }
                Out::Used
            }
            Event::Press { x, y, .. } if self.rect.contains(*x, *y) => Out::Used,
            Event::Release { button: Button::Left, .. } if self.foreign_press => {
                self.foreign_press = false;
                Out::Unused
            }
            Event::Release { x, y, button: Button::Left } if self.own_press => {
                self.own_press = false;
                let over = self.button_at(*x, *y);
                match self.armed.release(over.as_ref()) {
                    Some(Btn::Later) => Out::Later,
                    Some(Btn::Skip) => Out::Skip,
                    Some(Btn::Now) => Out::Now,
                    _ => Out::Used,
                }
            }
            Event::Wheel { .. } if self.rect.contains(pointer.0, pointer.1) => {
                self.scroll.event(event);
                Out::Used
            }
            _ => Out::Unused,
        }
    }

    /// Draws the bar in the corner of `window`, its bottom above `foot`.
    /// `top` and `bottom` are the room it may use: above the footer and, where the map shows,
    /// above the map's room (a map under the bar would be a read-back picture).
    #[allow(clippy::too_many_arguments)]
    pub fn paint(&mut self, p: &mut Painter, window: Rect, top: f32, bottom: f32, pal: &Palette, ink: &Ink, high_contrast: bool) {
        let width = WIDTH.min(window.w - 2.0 * RIGHT).max(120.0);
        let inner_w = width - 2.0 * PAD_X;
        let notes_h = p.paragraph_height_wrapped(Face::Ui, 12.0, inner_w - 14.0, &self.notes, Wrap::Anywhere);
        let status_h = if self.status.is_empty() { 0.0 } else { p.paragraph_height_wrapped(Face::Ui, 12.0, inner_w, &self.status, Wrap::Anywhere) + 6.0 };
        let fixed = PAD_Y + 20.0 + 6.0 + 16.0 + 6.0 + 6.0 + status_h + BUTTON_H + PAD_Y;
        // the room caps the notes, so a short one scrolls them
        let room = (bottom - ABOVE_FOOT - top - fixed).max(40.0);
        let visible = notes_h.min(NOTES_MAX).min(room);
        let height = fixed + visible;
        let card = Rect::new(window.right() - RIGHT - width, bottom - ABOVE_FOOT - height, width, height);
        self.rect = card;
        let entrance = crate::theme_style::PanelEntrance::begin(p, card.inset(-28.0), mdshared_ui::anim::Id::new("Update offer"));
        p.shadow(card, 8.0, pal.dark);
        p.theme_frame(card, 8.0, pal.popup, if high_contrast { pal.line } else { ink.link });
        let x = card.x + PAD_X;
        let mut y = card.y + PAD_Y;
        p.theme_text(Face::Semibold, 14.0, x, y + 10.0, &self.title, pal.text, inner_w);
        y += 20.0 + 6.0;
        p.theme_text(Face::Ui, 12.0, x, y + 8.0, &self.sub, pal.faint, inner_w);
        y += 16.0 + 6.0;
        self.notes_area = Rect::new(x, y, inner_w, visible);
        self.scroll.layout(notes_h, visible);
        if let Some((track, thumb)) = self.scrollbar() {
            scroll::draw_scrollbar(p, pal, track, thumb, self.bar.active().0);
        }
        let clip = p.clip(self.notes_area);
        p.paragraph_wrapped(Face::Ui, 12.0, x, y - self.scroll.top(), inner_w - 14.0, &self.notes, pal.text, Wrap::Anywhere);
        p.restore(clip);
        y += visible + 6.0;
        if !self.status.is_empty() {
            let h = p.paragraph_wrapped(Face::Ui, 12.0, x, y, inner_w, &self.status, if self.status_warn { pal.warn } else { pal.faint }, Wrap::Anywhere);
            y += h + 6.0;
        }
        let mut bx = x;
        for (b, label, kind) in [(Btn::Now, "Update and restart", Kind::Primary), (Btn::Later, "Later", Kind::Secondary), (Btn::Skip, "Skip this version", Kind::Secondary)] {
            let w = (p.theme_measure(Face::Ui, 13.0, label) + 28.0).max(64.0);
            let r = Rect::new(bx, y, w, BUTTON_H);
            self.buttons[b as usize] = r;
            let hovered = self.hover == Some(b);
            button::draw_named(p, pal, r, label, kind, button::Look {
                hovered,
                pressed: hovered && self.armed.held() == Some(&b),
                high_contrast,
                ..button::Look::default()
            }, crate::theme_style::hit_id(&b));
            bx += w + 8.0;
        }
        entrance.finish_confirm(p, card, &self.confirm);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme_style::{self, Style};
    use mdshared_ui::anim::{Animator, Clock, ManualClock};
    use mdshared_ui::gfx::Gfx;
    use std::time::Duration;

    #[test]
    fn restart_arms_only_after_an_opaque_paint_that_covers_the_offer() {
        let window = Rect::new(0.0, 0.0, 900.0, 560.0);
        let map_only = Rect::new(0.0, 0.0, 300.0, 200.0);
        let (pal, ink) = (crate::look::palette(false, false), crate::look::ink(false));
        for motion in ["lively", "none"] {
            let mut picks = sprawl_shell::theme_options::Picks::default();
            assert!(picks.set("motion", motion));
            let style = Style::from_picks(&picks, false, false);
            let _style = style.scope();
            let mut bar = UpdateBar::new("2.1.1", "Sprawl 2.1.1 is ready".into(), "You have 2.1.0".into(), "Release notes".into(), String::new());
            let mut anim = Animator::new();
            style.apply_motion_policy(&mut anim);
            anim.set_max_step(Duration::from_secs(1));
            let clock = ManualClock::new();
            let mut gfx = Gfx::new();
            let mut bitmap = mdshared_text::Bitmap::new(900, 560);
            let mut draw = |bar: &mut UpdateBar, ms, clip, name: Option<&str>| {
                clock.set(Duration::from_millis(ms));
                anim.begin_frame(clock.now());
                {
                    let _motion = theme_style::motion_scope(Some(&mut anim));
                    let mut p = Painter::new(&mut bitmap, &mut gfx, 1.0);
                    p.clip(clip);
                    p.fill(window, pal.page);
                    bar.paint(&mut p, window, 40.0, 530.0, &pal, &ink, false);
                }
                let wake = anim.end_frame();
                if let Some((dir, name)) = std::env::var_os("SPRAWL_THEME_FRAME_DIR").zip(name) {
                    bitmap.write_png(&std::path::PathBuf::from(dir).join(name)).unwrap();
                }
                wake
            };
            if motion == "lively" {
                draw(&mut bar, 0, window, None);
                draw(&mut bar, 80, window, Some("update-offer-80ms.png"));
            }
            assert!(draw(&mut bar, 341, map_only, None).is_some());
            assert!(draw(&mut bar, 370, map_only, (motion == "lively").then_some("update-offer-partial-only.png")).is_some());
            assert!(!bar.confirm.allows(false));
            let now = bar.button(Btn::Now);
            let pointer = (now.cx(), now.cy());
            let press = Event::Press { x: pointer.0, y: pointer.1, button: Button::Left, clicks: 1 };
            let release = Event::Release { x: pointer.0, y: pointer.1, button: Button::Left };
            assert_eq!(bar.event(&press, pointer), Out::Used);
            assert!(!bar.own_press && bar.armed.held().is_none());
            assert!(draw(&mut bar, 371, window, Some(if motion == "lively" { "update-offer-settled.png" } else { "update-offer-motion-none.png" })).is_none());
            assert!(bar.confirm.allows(false));
            assert_ne!(bar.event(&release, pointer), Out::Now);
            assert_eq!(bar.event(&press, pointer), Out::Used);
            assert_eq!(bar.event(&release, pointer), Out::Now);
        }
    }
}
