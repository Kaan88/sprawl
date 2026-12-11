//! The coverage card, using the coverage layout and dismissal behavior from PR 30.

use mdshared_ui::controls::button::{self, Kind};
use mdshared_ui::gfx::{Face, Painter, Rect, Wrap};
use mdshared_ui::host::{Button, Cx, Event};
use mdshared_ui::keys::KeyName;
use mdshared_ui::press::Armed;
use mdshared_ui::scroll::{self, BarPointer};
use mdshared_ui::theme::Palette;
use mdshared_ui::viewport::Viewport;

use crate::look::Ink;

type Rows = Vec<(&'static str, String)>;

pub struct Card {
    pub rows: Rows,
    ok: Rect,
    scroll: Scroll,
    scroll_area: Rect,
    bar: BarPointer,
    armed: Armed<()>,
    hover: bool,
}

impl Card {
    pub fn new(rows: Rows) -> Card {
        Card { rows, ok: Rect::default(), scroll: Scroll::default(), scroll_area: Rect::default(), bar: BarPointer::new(), armed: Armed::new(), hover: false }
    }

    pub fn cancel_press(&mut self) {
        self.armed.cancel();
        self.bar.cancel();
        self.hover = false;
    }

    fn scrollbar(&self) -> Option<(Rect, Rect)> {
        scroll::scrollbar(self.scroll_area, self.scroll.max + self.scroll.visible, self.scroll.visible, self.scroll.top)
    }

    /// Whether the card was dismissed. All its events are consumed by the caller.
    pub fn event(&mut self, cx: &mut Cx<'_, crate::Msg>, event: &Event) -> bool {
        let bars = (self.scrollbar(), None);
        let mut viewport = Viewport::new((0.0, f64::from(self.scroll.visible + self.scroll.max)), (0.0, f64::from(self.scroll.visible)));
        viewport.offset.1 = f64::from(self.scroll.top);
        let outcome = self.bar.input_event(cx, &mut viewport, bars, event);
        self.scroll.top = viewport.offset.1 as f32;
        if outcome.taken() {
            self.hover = false;
            return false;
        }
        match event {
            Event::Key(key) if !key.repeat && matches!(key.name, Some(KeyName::Enter | KeyName::Escape | KeyName::Space)) => return true,
            Event::PointerMove { x, y } => self.hover = self.ok.contains(*x, *y),
            Event::PointerLeave => self.hover = false,
            Event::Press { x, y, button: Button::Left, .. } if self.ok.contains(*x, *y) => { self.armed.press(()); }
            Event::Release { x, y, button: Button::Left } => {
                return self.armed.release(self.ok.contains(*x, *y).then_some(&())).is_some();
            }
            _ => { self.scroll.event(event); }
        }
        false
    }

    pub fn paint(&mut self, p: &mut Painter, window: Rect, pal: &Palette, ink: &Ink, high_contrast: bool) {
        let title = "What this scan covers";
        let width = 666.0_f32.min(window.w - 48.0);
        let body_w = width - 44.0;
        let mut body = CardBody { p, pal, draw: false };
        let height = body.layout(&self.rows, Rect::new(0.0, 0.0, body_w, 0.0));
        let visible = height.min((window.h - 146.0).max(1.0)).min(720.0);
        let card = Rect::new(window.cx() - width / 2.0, window.cy() - (visible + 98.0) / 2.0, width, visible + 98.0);
        body.p.fill_a_over_chrome(window, if pal.dark { mdshared_ui::gfx::rgb(0x000000) } else { mdshared_ui::gfx::rgb(0x18263C) }, 0.48);
        body.p.shadow(card, 10.0, pal.dark);
        body.p.frame(card, 10.0, pal.popup, if high_contrast { pal.line } else { ink.link });
        let x = card.x + 22.0;
        body.p.text(Face::Semibold, 17.0, x, card.y + 28.0, title, pal.text, body_w);
        let area = Rect::new(x, card.y + 49.0, body_w, visible);
        self.scroll.layout(height, visible);
        self.scroll_area = Rect::new(area.x, area.y, area.w + 16.0, area.h);
        if let Some((track, thumb)) = self.scrollbar() {
            scroll::draw_scrollbar(body.p, pal, track, thumb, self.bar.active().0);
        }
        let clip = body.p.clip(area);
        body.draw = true;
        body.layout(&self.rows, Rect::new(x, area.y - self.scroll.top, body_w, height));
        body.p.restore(clip);
        self.ok = Rect::new(card.right() - 96.0, area.bottom() + 11.0, 74.0, 30.0);
        button::draw(body.p, pal, self.ok, "OK", Kind::Primary, button::Look {
            hovered: self.hover,
            pressed: self.hover && self.armed.held().is_some(),
            focused: true,
            high_contrast,
            ..button::Look::default()
        });
    }
}

struct CardBody<'a, 'p> {
    p: &'a mut Painter<'p>,
    pal: &'a Palette,
    draw: bool,
}

impl CardBody<'_, '_> {
    fn layout(&mut self, rows: &Rows, area: Rect) -> f32 {
        let mut y = area.y;
        for (label, text) in rows {
            if self.draw {
                self.p.text(Face::Ui, 12.0, area.x, y + 8.0, label, self.pal.muted, 92.0);
            }
            for line in text.split('\n') {
                y += self.paragraph(area.x + 106.0, y, area.w - 106.0, line);
            }
            y += 8.0;
        }
        y - area.y
    }

    fn paragraph(&mut self, x: f32, y: f32, width: f32, text: &str) -> f32 {
        if self.draw {
            self.p.paragraph_wrapped(Face::Ui, 13.0, x, y, width, text, self.pal.text, Wrap::Anywhere)
        } else {
            self.p.paragraph_height_wrapped(Face::Ui, 13.0, width, text, Wrap::Anywhere)
        }
    }


}

#[derive(Default)]
pub struct Scroll {
    top: f32,
    max: f32,
    visible: f32,
}

impl Scroll {
    fn layout(&mut self, height: f32, visible: f32) {
        self.visible = visible;
        self.max = (height - visible).max(0.0);
        self.top = self.top.min(self.max);
    }

    fn event(&mut self, event: &Event) -> bool {
        let delta = match event {
            Event::Wheel { dy, .. } => -*dy,
            Event::Key(k) => match k.name {
                Some(KeyName::Up) => -24.0,
                Some(KeyName::Down) => 24.0,
                Some(KeyName::PageUp) => -self.visible,
                Some(KeyName::PageDown) => self.visible,
                Some(KeyName::Home) => -self.max,
                Some(KeyName::End) => self.max,
                _ => return false,
            },
            _ => return false,
        };
        self.top = (self.top + delta).clamp(0.0, self.max);
        true
    }
}
