//! About and the two informational cards in the main window.

use mdshared_text::image::Image;
use mdshared_ui::controls::button::{self, Kind};
use mdshared_ui::gfx::{Face, Painter, Rect, Wrap};
use mdshared_ui::host::{Button, Event};
use mdshared_ui::keys::KeyName;
use mdshared_ui::press::Armed;
use mdshared_ui::theme::Palette;

use crate::look::Ink;
use crate::menus::{self, Cmd};

type Row = (&'static str, &'static str);
type Group = (&'static str, Vec<Row>);

const TABLES: &[Row] = &[
    ("Up+Down", "Move through the rows"),
    ("Page Up+Page Down", "A page at a time"),
    ("Home+End", "First or last row"),
    ("Ctrl+click", "Pick several"),
    ("Shift+click", "Pick a range"),
    ("type a name", "Jump to it"),
];
const MAP: &[Row] = &[
    ("click", "Select"),
    ("double-click", "Go into a folder"),
    ("wheel", "Zoom in and out"),
    ("right-drag", "Pan"),
];

fn shortcut_columns() -> [Vec<Group>; 2] {
    let (tabs, mut commands): (Vec<_>, Vec<_>) = menus::shortcuts().partition(|(cmd, _, _)| {
        matches!(cmd, Cmd::Tab(_) | Cmd::SearchNames)
    });
    let remaining = commands.split_off(commands.len().div_ceil(2));
    let rows = |entries: Vec<(Cmd, &'static str, &'static str)>| {
        entries.into_iter().map(|(cmd, keys, label)| (keys, if cmd == Cmd::SearchNames { "Search" } else { label })).collect()
    };
    [
        vec![("Tabs", rows(tabs)), ("Commands", rows(commands))],
        vec![("Commands, continued", rows(remaining)), ("Lists and tables", TABLES.to_vec()), ("Treemap", MAP.to_vec())],
    ]
}

#[derive(Debug, PartialEq)]
pub enum Content {
    Shortcuts,
    Coverage(Vec<(&'static str, String)>),
}

pub struct Card {
    pub content: Content,
    ok: Rect,
    scroll: Scroll,
    armed: Armed<()>,
    hover: bool,
}

impl Card {
    pub fn new(content: Content) -> Card {
        Card { content, ok: Rect::default(), scroll: Scroll::default(), armed: Armed::new(), hover: false }
    }

    pub fn cancel_press(&mut self) {
        self.armed.cancel();
        self.hover = false;
    }

    /// Whether the card was dismissed. All its events are consumed by the caller.
    pub fn event(&mut self, event: &Event) -> bool {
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
        let (title, width) = match &self.content {
            Content::Shortcuts => ("Keyboard shortcuts", 940.0_f32),
            Content::Coverage(_) => ("What this scan covers", 666.0),
        };
        let width = width.min(window.w - 48.0);
        let body_w = width - 44.0;
        let mut body = CardBody { p, pal, ink, draw: false };
        let height = body.layout(&self.content, Rect::new(0.0, 0.0, body_w, 0.0));
        let visible = height.min((window.h - 146.0).max(1.0)).min(720.0);
        let card = Rect::new(window.cx() - width / 2.0, window.cy() - (visible + 98.0) / 2.0, width, visible + 98.0);
        body.p.fill_a_over_chrome(window, if pal.dark { mdshared_ui::gfx::rgb(0x000000) } else { mdshared_ui::gfx::rgb(0x18263C) }, 0.48);
        body.p.shadow(card, 10.0, pal.dark);
        body.p.frame(card, 10.0, pal.popup, if high_contrast { pal.line } else { ink.link });
        let x = card.x + 22.0;
        body.p.text(Face::Semibold, 17.0, x, card.y + 28.0, title, pal.text, body_w);
        let area = Rect::new(x, card.y + 49.0, body_w, visible);
        self.scroll.layout(height, visible);
        self.scroll.paint_indicator(body.p, area, pal);
        let clip = body.p.clip(area);
        body.draw = true;
        body.layout(&self.content, Rect::new(x, area.y - self.scroll.top, body_w, height));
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
    ink: &'a Ink,
    draw: bool,
}

impl CardBody<'_, '_> {
    fn layout(&mut self, content: &Content, area: Rect) -> f32 {
        match content {
            Content::Coverage(rows) => {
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
            Content::Shortcuts => {
                let col = (area.w - 36.0) / 2.0;
                shortcut_columns().into_iter().enumerate().map(|(i, groups)| {
                    let x = area.x + i as f32 * (col + 36.0);
                    let mut y = area.y;
                    for (title, rows) in groups {
                        if self.draw {
                            self.p.text(Face::Semibold, 12.0, x, y + 8.0, title, self.ink.link, col);
                        }
                        y += 21.0;
                        for (keys, label) in rows {
                            let h = self.paragraph(x + 146.0, y + 2.0, col - 146.0, label).max(16.0) + 4.0;
                            if self.draw {
                                self.keycaps(x, y + 1.0, keys);
                            }
                            y += h;
                        }
                        y += 9.0;
                    }
                    y - area.y
                }).fold(0.0, f32::max)
            }
        }
    }

    fn paragraph(&mut self, x: f32, y: f32, width: f32, text: &str) -> f32 {
        if self.draw {
            self.p.paragraph_wrapped(Face::Ui, 13.0, x, y, width, text, self.pal.text, Wrap::Anywhere)
        } else {
            self.p.paragraph_height_wrapped(Face::Ui, 13.0, width, text, Wrap::Anywhere)
        }
    }

    fn keycaps(&mut self, mut x: f32, y: f32, keys: &str) {
        for part in keys.split('+') {
            let part = if part == "Delete" { "Del" } else { part };
            let w = (self.p.measure(Face::Semibold, 11.0, part) + 12.0).max(22.0);
            let cap = Rect::new(x, y, w, 18.0);
            self.p.frame(cap, 4.0, self.pal.field, self.pal.line);
            self.p.text_center(Face::Semibold, 11.0, cap, part, self.pal.text);
            x += w + 3.0;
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

    fn paint_indicator(&self, p: &mut Painter, view: Rect, pal: &Palette) {
        if self.max > 0.0 {
            let height = (view.h * view.h / (self.max + view.h)).max(18.0).min(view.h);
            let y = view.y + (view.h - height) * self.top / self.max;
            p.rbox(Rect::new(view.right() + 8.0, y, 4.0, height), 2.0, pal.thumb);
        }
    }

    pub fn event(&mut self, event: &Event) -> bool {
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

pub fn about(p: &mut Painter, pane: Rect, pal: &Palette, logo: Option<&Image>, scroll: &mut Scroll) {
    let visible = pane.inset(20.0);
    let width = (visible.w - 4.0).min(640.0);
    let x = visible.x + 4.0;
    let height = 90.0 + sprawl_shell::help::ABOUT.iter().map(|text| {
        p.paragraph_height(Face::Ui, 14.0, width, text) + 10.0
    }).sum::<f32>();
    scroll.layout(height, visible.h);
    let clip = p.clip(visible);
    let y = visible.y + 4.0 - scroll.top;
    if let Some(logo) = logo {
        p.image(&logo.rgba, logo.width, logo.height, Rect::new(x, y, 64.0, 64.0), 0.0, 1.0);
    }
    p.text(Face::Semibold, 30.0, x + 82.0, y + 23.0, "Sprawl", pal.text, width - 82.0);
    let version = concat!("Version ", env!("CARGO_PKG_VERSION"), " · Disk space analyser");
    p.text(Face::Ui, 13.0, x + 82.0, y + 49.0, version, pal.muted, width - 82.0);
    let mut y = y + 80.0;
    for (i, text) in sprawl_shell::help::ABOUT.iter().enumerate() {
        y += p.paragraph(Face::Ui, 14.0, x, y, width, text, if i == 0 { pal.text } else { pal.muted }) + 10.0;
    }
    p.restore(clip);
}
