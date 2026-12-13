//! About and the two informational cards in the main window.

use crate::theme_style::DrawTheme;
use std::time::Instant;

use mdshared_text::image::Image;
use crate::theme_style::button::{self, Kind};
use mdshared_ui::gfx::{Face, Painter, Rect, Wrap};
use mdshared_ui::host::{Button, Event};
use mdshared_ui::keys::KeyName;
use mdshared_ui::press::Armed;
use mdshared_ui::scroll::{self, BarPointer};
use mdshared_ui::viewport::Viewport;
use mdshared_ui::theme::Palette;

use crate::look::Ink;
use crate::menus::{self, Cmd};

type Row = (&'static str, &'static str);
type Group = (&'static str, Vec<Row>);

const MAP: &[Row] = &[
    ("click", "Select"),
    ("double-click", "Go into a folder"),
    ("wheel", "Zoom in and out"),
    ("right-drag", "Pan"),
];

/// The Welcome workspace's keys: not menu commands, so not in `menus::shortcuts`.
pub(crate) const WELCOME: &[Row] = &[
    ("Tab", "Move between the Welcome cards"),
    ("Shift+Tab", "Move back between the Welcome cards"),
    ("Enter", "Open the focused Welcome item"),
    ("Space", "Open the focused Welcome item"),
];

fn shortcut_columns() -> [Vec<Group>; 2] {
    let (tabs, mut commands): (Vec<_>, Vec<_>) = menus::shortcuts().partition(|(cmd, _, _)| {
        matches!(cmd, Cmd::Tab(_) | Cmd::SearchNames)
    });
    let table: Vec<_> = crate::table_keys::descriptions().collect();
    let left = (commands.len() + table.len() + MAP.len() + WELCOME.len() + 1).saturating_sub(tabs.len()).div_ceil(2);
    let remaining = commands.split_off(left.min(commands.len()));
    let rows = |entries: Vec<(Cmd, &'static str, &'static str)>| {
        entries.into_iter().map(|(cmd, keys, label)| (keys, if cmd == Cmd::SearchNames { "Search" } else { label })).collect()
    };
    [
        vec![("Tabs", rows(tabs)), ("Commands", rows(commands))],
        vec![("Commands, continued", rows(remaining)), ("Lists and tables", table), ("Welcome", WELCOME.to_vec()), ("Treemap", MAP.to_vec())],
    ]
}

#[derive(Debug, PartialEq)]
pub enum Content {
    Shortcuts,
    Coverage(Vec<(&'static str, String)>),
    /// 1.0.16's "Install Sprawl for all users?" (`update.rs` `offer_all_users`), asked when a
    /// per-user copy is asked to run as administrator: Install for all users (the window then
    /// runs 1.0.16's `install_for_all_users`) or No, the default.
    AllUsers,
}

/// The offer's title and words, as 1.0.16's: why this copy won't elevate, then the offer.
pub const ALL_USERS_TITLE: &str = "Install Sprawl for all users?";
pub const ALL_USERS_OFFER: &str = "Install Sprawl for all users to run it as administrator. Sprawl downloads the latest Setup, checks it against the signed release, and runs it; Windows asks for administrator rights. Setup puts Sprawl in Program Files and removes this copy; your settings and scans stay.";
/// The offer's two buttons, as 1.0.16's question had them: the action, and No.
pub const ALL_USERS_BUTTON: &str = "Install for all users";
pub const ALL_USERS_NO: &str = "No";

pub struct Card {
    pub content: Content,
    ok: Rect,
    /// The all-users offer's Install for all users, as drawn, its hover and press.
    install: Rect,
    install_hover: bool,
    install_armed: Armed<()>,
    /// Install for all users was chosen (the card is then dismissed): the window installs.
    pub install_chosen: bool,
    scroll: Scroll,
    scroll_area: Rect,
    bar: BarPointer,
    armed: Armed<()>,
    hover: bool,
}

impl Card {
    pub fn new(content: Content) -> Card {
        Card { content, ok: Rect::default(), install: Rect::default(), install_hover: false, install_armed: Armed::new(), install_chosen: false, scroll: Scroll::default(), scroll_area: Rect::default(), bar: BarPointer::new(), armed: Armed::new(), hover: false }
    }

    pub fn cancel_press(&mut self) {
        self.armed.cancel();
        self.install_armed.cancel();
        self.install_hover = false;
        self.bar.cancel();
        self.hover = false;
    }

    /// Where the all-users offer's Install for all users and its No (OK on the other cards) were
    /// drawn.
    #[cfg(test)]
    pub fn buttons(&self) -> (Rect, Rect) {
        (self.install, self.ok)
    }

    /// The card's text is taller than it shows (it scrolls).
    #[cfg(test)]
    pub fn scrolls(&self) -> bool {
        self.scroll.max > 0.0
    }

    fn scrollbar(&self) -> Option<(Rect, Rect)> {
        scroll::scrollbar(self.scroll_area, self.scroll.max + self.scroll.visible, self.scroll.visible, self.scroll.top)
    }

    /// Whether the card was dismissed. All its events are consumed by the caller.
    pub fn event(&mut self, event: &Event) -> bool {
        let bars = (self.scrollbar(), None);
        let mut viewport = Viewport::new((0.0, f64::from(self.scroll.visible + self.scroll.max)), (0.0, f64::from(self.scroll.visible)));
        viewport.offset.1 = f64::from(self.scroll.top);
        let outcome = crate::listing::bar_pointer_event(&mut self.bar, &mut viewport, bars, event, Instant::now());
        self.scroll.top = viewport.offset.1 as f32;
        if outcome.taken() {
            self.hover = false;
            return false;
        }
        // only the all-users offer draws a second button (no other card sets its place)
        let install = self.install.w > 0.0;
        match event {
            // the keys answer the default: OK, or the offer's No
            Event::Key(key) if !key.repeat && matches!(key.name, Some(KeyName::Enter | KeyName::Escape | KeyName::Space)) => return true,
            Event::PointerMove { x, y } => {
                self.hover = self.ok.contains(*x, *y);
                self.install_hover = install && self.install.contains(*x, *y);
            }
            Event::PointerLeave => {
                self.hover = false;
                self.install_hover = false;
            }
            Event::Press { x, y, button: Button::Left, .. } if self.ok.contains(*x, *y) => { self.armed.press(()); }
            Event::Press { x, y, button: Button::Left, .. } if install && self.install.contains(*x, *y) => { self.install_armed.press(()); }
            Event::Release { x, y, button: Button::Left } => {
                if self.install_armed.release((install && self.install.contains(*x, *y)).then_some(&())).is_some() {
                    self.install_chosen = true;
                    return true;
                }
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
            Content::AllUsers => (ALL_USERS_TITLE, 560.0),
        };
        let width = width.min(window.w - 48.0);
        let body_w = width - 44.0;
        let mut body = CardBody { p, pal, ink, draw: false };
        let height = body.layout(&self.content, Rect::new(0.0, 0.0, body_w, 0.0));
        let visible = height.min((window.h - 146.0).max(1.0)).min(720.0);
        let card = Rect::new(window.cx() - width / 2.0, window.cy() - (visible + 98.0) / 2.0, width, visible + 98.0);
        body.p.fill_a_over_chrome(window, if pal.dark { mdshared_ui::gfx::rgb(0x000000) } else { mdshared_ui::gfx::rgb(0x18263C) }, 0.48);
        if self.content == Content::AllUsers {
            crate::theme_style::input_layer(window);
            self.draw_card(body.p, card, title, pal, ink, high_contrast, height, visible);
        } else {
            let id = mdshared_ui::anim::Id::new(("Help card", title));
            crate::theme_style::panel(body.p, card.inset(-24.0), id, |p| {
                self.draw_card(p, card, title, pal, ink, high_contrast, height, visible);
            });
        }
    }

    fn draw_card(&mut self, p: &mut Painter, card: Rect, title: &str, pal: &Palette, ink: &Ink, high_contrast: bool, height: f32, visible: f32) {
        let body_w = card.w - 44.0;
        let mut body = CardBody { p, pal, ink, draw: false };
        crate::theme_style::card(body.p, pal, card, 10.0, pal.popup, if high_contrast { pal.line } else { ink.link });
        let x = card.x + 22.0;
        body.p.theme_text(Face::Semibold, 17.0, x, card.y + 28.0, title, pal.text, body_w);
        let area = Rect::new(x, card.y + 49.0, body_w, visible);
        self.scroll.layout(height, visible);
        self.scroll_area = Rect::new(area.x, area.y, area.w + 16.0, area.h);
        if let Some((track, thumb)) = self.scrollbar() {
            scroll::draw_scrollbar(body.p, pal, track, thumb, self.bar.active().0);
        }
        let clip = body.p.clip(area);
        body.draw = true;
        body.layout(&self.content, Rect::new(x, area.y - self.scroll.top, body_w, height));
        body.p.restore(clip);
        self.ok = Rect::new(card.right() - 96.0, area.bottom() + 11.0, 74.0, 30.0);
        let offer = self.content == Content::AllUsers;
        if offer {
            // 1.0.16's question: the action, then No, the default (Enter, Esc)
            let w = button::width(body.p, ALL_USERS_BUTTON, Kind::Secondary);
            let install = Rect::new(self.ok.x - 10.0 - w, self.ok.y, w, 30.0);
            self.install = install;
            button::draw(body.p, pal, install, ALL_USERS_BUTTON, Kind::Secondary, button::Look {
                hovered: self.install_hover,
                pressed: self.install_hover && self.install_armed.held().is_some(),
                high_contrast,
                ..button::Look::default()
            });
        }
        let (label, kind) = if offer { (ALL_USERS_NO, Kind::Secondary) } else { ("OK", Kind::Primary) };
        button::draw(body.p, pal, self.ok, label, kind, button::Look {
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
                        self.p.theme_text(Face::Ui, 12.0, area.x, y + 8.0, label, self.pal.muted, 92.0);
                    }
                    for line in text.split('\n') {
                        y += self.paragraph(area.x + 106.0, y, area.w - 106.0, line);
                    }
                    y += 8.0;
                }
                y - area.y
            }
            Content::AllUsers => {
                let mut y = area.y;
                y += self.paragraph(area.x, y, area.w, sprawl_shell::elevate::WHY_NOT_ELEVATED) + 12.0;
                y += self.paragraph(area.x, y, area.w, ALL_USERS_OFFER);
                y - area.y
            }
            Content::Shortcuts => {
                let col = (area.w - 36.0) / 2.0;
                shortcut_columns().into_iter().enumerate().map(|(i, groups)| {
                    let x = area.x + i as f32 * (col + 36.0);
                    let mut y = area.y;
                    for (title, rows) in groups {
                        if self.draw {
                            self.p.theme_text(Face::Semibold, 12.0, x, y + 8.0, title, self.ink.link, col);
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
            let w = (self.p.theme_measure(Face::Semibold, 11.0, part) + 12.0).max(22.0);
            let cap = Rect::new(x, y, w, 18.0);
            self.p.theme_frame(cap, 4.0, self.pal.field, self.pal.line);
            self.p.theme_text_center(Face::Semibold, 11.0, cap, part, self.pal.text);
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
    /// The content's height and the part of it in view: for a scroll bar.
    pub fn height(&self) -> f32 {
        self.max + self.visible
    }

    pub fn visible(&self) -> f32 {
        self.visible
    }

    pub fn top(&self) -> f32 {
        self.top
    }

    pub fn set_top(&mut self, top: f32) {
        self.top = top.clamp(0.0, self.max);
    }

    pub(crate) fn layout(&mut self, height: f32, visible: f32) {
        self.visible = visible;
        self.max = (height - visible).max(0.0);
        self.top = self.top.min(self.max);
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
    p.theme_text(Face::Semibold, 30.0, x + 82.0, y + 23.0, "Sprawl", pal.text, width - 82.0);
    let version = concat!("Version ", env!("CARGO_PKG_VERSION"), " · Disk space analyser");
    p.theme_text(Face::Ui, 13.0, x + 82.0, y + 49.0, version, pal.muted, width - 82.0);
    let mut y = y + 80.0;
    for (i, text) in sprawl_shell::help::ABOUT.iter().enumerate() {
        y += p.paragraph(Face::Ui, 14.0, x, y, width, text, if i == 0 { pal.text } else { pal.muted }) + 10.0;
    }
    p.restore(clip);
}


#[cfg(test)]
mod tests {
    #[test]
    fn all_users_install_offer_paints_instantly() {
        crate::theme_style::tests::assert_instant_card("all-users-install-first", (900, 560), |p, window| {
            let (pal, ink) = (crate::look::palette(false, false), crate::look::ink(false));
            let mut card = super::Card::new(super::Content::AllUsers);
            card.paint(p, window, &pal, &ink, false);
            assert!(card.install.w > 0.0 && window.contains(card.install.cx(), card.install.cy()));
            (card.install, card.ok)
        });
    }

    use super::*;
    use crate::table_keys::{self, Action, Pick};
    use mdshared_ui::keys::Mods;
    use mdshared_ui::rows::Nav;

    #[test]
    fn the_f1_table_rows_match_the_dispatched_bindings() {
        let table = shortcut_columns().into_iter().flatten()
            .find_map(|(title, rows)| (title == "Lists and tables").then_some(rows)).unwrap();
        use KeyName as K;
        use Action::*;
        let keys = [
            ("Shift+navigation keys", "Extend the pick (Tree and File View)", vec![(K::Down, Extend(Nav::Down)), (K::Left, ExtendFold)], Mods { shift: true, ..Mods::default() }),
            ("Up+Down", "Move through the rows", vec![(K::Up, Move(Nav::Up)), (K::Down, Move(Nav::Down))], Mods::default()),
            ("Page Up+Page Down", "A page at a time", vec![(K::PageUp, Move(Nav::PageUp)), (K::PageDown, Move(Nav::PageDown))], Mods::default()),
            ("Home+End", "First or last row", vec![(K::Home, Move(Nav::Home)), (K::End, Move(Nav::End))], Mods::default()),
            ("Left+Right", "Fold or move between folders (Tree View)", vec![(K::Left, Fold), (K::Right, Fold)], Mods::default()),
            ("Enter", table_keys::ENTER, vec![(K::Enter, Enter)], Mods::default()),
            ("*", "Expand the picked branch (Tree View)", vec![(K::Char('*'), ExpandBranch)], Mods::default()),
            ("Ctrl+A", "Pick all rows (Tree and File View)", vec![(K::Char('a'), SelectAll)], Mods { ctrl: true, ..Mods::default() }),
            ("Ctrl+C", table_keys::COPY_FILES, vec![(K::Char('c'), CopyFiles)], Mods { ctrl: true, ..Mods::default() }),
            ("Esc", table_keys::ESC, vec![(K::Escape, Escape)], Mods::default()),
            ("Tab", "Move between the Search box and results", vec![(K::Tab, Tab)], Mods::default()),
            ("Space", "Toggle a pick (Search)", vec![(K::Space, TogglePick)], Mods::default()),
            ("Shift+F10", "Open the row menu (also Menu key)", vec![(K::F(10), Menu)], Mods { shift: true, ..Mods::default() }),
            ("type a name", "Jump to it (Tree and File View)", vec![(K::Char('z'), Find)], Mods::default()),
        ];
        for (hint, description, examples, mods) in keys {
            assert!(table.contains(&(hint, description)), "{hint}");
            for (key, action) in examples {
                assert_eq!(table_keys::key(&key, mods), Some(action), "{hint}");
            }
        }
        for (hint, description, ctrl, shift, pick) in [
            ("Ctrl+click", "Pick several", true, false, Pick::Toggle),
            ("Shift+click", "Pick a range", false, true, Pick::Range),
        ] {
            assert!(table.contains(&(hint, description)));
            assert_eq!(table_keys::pick(ctrl, shift), pick);
        }
        assert_eq!(table_keys::key(&K::F(10), Mods::default()), None);
        assert_eq!(table_keys::key(&K::Char('a'), Mods::default()), Some(Find));
    }

    /// The card is the one list of keys: the Advisor's and Cleaners' review Esc and goal-box
    /// Enter are on the lists' Esc and Enter rows (one row each), no key is in two of the lists'
    /// bindings, and the menus dispatch neither key (Esc goes to the focused control first).
    #[test]
    fn the_review_and_goal_keys_have_one_row_and_one_binding() {
        let table: Vec<_> = table_keys::descriptions().collect();
        for (i, (keys, _)) in table.iter().enumerate() {
            assert!(!table[..i].iter().any(|(k, _)| k == keys), "{keys} has two rows");
        }
        assert!(table.contains(&("Esc", table_keys::ESC)) && table_keys::ESC.contains("review"));
        assert!(table.contains(&("Enter", table_keys::ENTER)) && table_keys::ENTER.contains("goal box"));
        assert!(table_keys::each_key_bound_once());
        for mods in [Mods::default(), Mods { ctrl: true, ..Mods::default() }, Mods { shift: true, ..Mods::default() }] {
            assert_eq!(menus::shortcut(&KeyName::Escape, mods), None);
            assert_eq!(menus::shortcut(&KeyName::Enter, mods), None);
        }
    }

    /// Search's Ctrl+C (copy the picked results as files, PR 28) has its row on the card, in
    /// 1.0.16's words, and one binding: no other row of the card has the key, and no menu
    /// command dispatches it (the menu's Copy file and size info is Ctrl+Shift+C).
    #[test]
    fn search_ctrl_c_has_one_row_and_one_binding() {
        let rows: Vec<_> = shortcut_columns().into_iter().flatten().flat_map(|(_, rows)| rows).collect();
        let ctrl_c: Vec<_> = rows.iter().filter(|(keys, _)| *keys == "Ctrl+C").collect();
        assert_eq!(ctrl_c, [&("Ctrl+C", "Copy the picked results as files (Search)")]);
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        assert_eq!(table_keys::key(&KeyName::Char('c'), ctrl), Some(Action::CopyFiles));
        assert_eq!(table_keys::key(&KeyName::Char('c'), Mods::default()), Some(Action::Find), "a plain c still jumps to a name");
        assert_eq!(menus::shortcut(&KeyName::Char('c'), ctrl), None);
        assert!(table_keys::each_key_bound_once());
    }

    #[test]
    fn dragging_the_shortcuts_thumb_at_minimum_size_reveals_the_end() {
        let mut card = Card::new(Content::Shortcuts);
        let window = Rect::new(0.0, 0.0, 900.0, 560.0);
        let (pal, ink) = crate::look::page_colors(true, false);
        let mut bitmap = mdshared_text::Bitmap::new(900, 560);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut p = Painter::new(&mut bitmap, &mut gfx, 1.0);
        card.paint(&mut p, window, &pal, &ink, false);
        let (track, thumb) = card.scrollbar().expect("the small card scrolls");
        assert_eq!(card.scroll.top, 0.0);
        assert!(card.scroll.max > 0.0);
        let x = thumb.cx();
        assert!(!card.event(&Event::Press { x, y: thumb.cy(), button: Button::Left, clicks: 1 }));
        let bottom = track.bottom() - 1.0;
        assert!(!card.event(&Event::PointerMove { x, y: bottom }));
        assert!(!card.event(&Event::Release { x, y: bottom, button: Button::Left }));
        card.paint(&mut p, window, &pal, &ink, false);
        assert!((card.scroll.top - card.scroll.max).abs() < 0.1, "the last row is inside the painted viewport");
        assert!((card.scrollbar().unwrap().1.bottom() - track.bottom()).abs() < 0.1);
    }
}
