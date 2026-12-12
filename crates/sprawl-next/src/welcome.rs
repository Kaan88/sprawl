//! The workspace shown on the table tabs before the first scan.

use crate::theme_style::DrawTheme;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::theme_style::button::{self, Kind};
use mdshared_ui::gfx::{Face, Painter, Rect, Rgb, Wrap};
use mdshared_ui::glyph;
use mdshared_ui::host::KeyPress;
use mdshared_ui::keys::KeyName;
use mdshared_ui::theme::Palette;
use sprawl_shell::drives::{Drive, DriveInventory, LocalVolumes};
use sprawl_shell::welcome as facts;

use crate::look::Ink;
use crate::page::Hover;

const CARD_W: f32 = 248.0;
const CARD_H: f32 = 88.0;
const GAP: f32 = 10.0;
const RECENT_H: f32 = 22.0;
const PAD: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Drive(usize),
    Folder,
    Recent(usize),
    RestartAdmin,
    Earlier,
    More,
}

pub enum KeyAction {
    Move,
    Activate(Action),
}

pub struct DriveCard {
    pub drive: Drive,
    pub space: Option<(u64, u64)>,
    pub last: Option<facts::Recent>,
}

#[derive(Default)]
pub struct Welcome {
    pub drives: Vec<DriveCard>,
    pub recent: Vec<facts::Recent>,
    hits: Vec<(Action, Rect)>,
    pane: Option<Rect>,
    first: usize,
    local: LocalVolumes,
    pub focused: Option<Action>,
    show_admin: bool,
}

#[derive(Clone, Copy)]
enum Row {
    Cards(usize),
    Recent(usize),
    Admin,
}

impl Row {
    fn height(self) -> f32 {
        match self {
            Row::Cards(_) => CARD_H + GAP,
            Row::Recent(0) => RECENT_H + 19.0,
            Row::Recent(_) => RECENT_H,
            Row::Admin => 60.0,
        }
    }
}

impl Welcome {
    pub(crate) fn set_admin_prompt(&mut self, can_restart: bool, elevated: bool) {
        self.show_admin = can_restart && !elevated;
    }

    pub(crate) fn refresh_inventory(&mut self, mut welcome: Self) {
        welcome.show_admin = self.show_admin;
        if self.focused == Some(Action::RestartAdmin) {
            welcome.focused = self.focused;
        }
        *self = welcome;
    }

    pub fn load(inventory: DriveInventory) -> Self {
        Self::load_with(inventory, &facts::recent(), sprawl_shell::drives::disk_space, |p| sprawl_core::local::directory(p).is_ok())
    }

    pub fn load_with(inventory: DriveInventory, recent: &[facts::Recent], mut space: impl FnMut(&Path) -> Option<(u64, u64)>, mut directory: impl FnMut(&Path) -> bool) -> Self {
        let recent_folders = facts::recent_folders(recent, |p| facts::fixed_recent(p, &inventory.drives) && directory(p)).cloned().collect();
        Self {
            drives: inventory.drives.into_iter().take(facts::MAX_DRIVES).map(|drive| {
                let space = facts::drive_space(&drive, &mut space);
                let last = facts::drive_last(&drive, recent).cloned();
                DriveCard { drive, space, last }
            }).collect(),
            recent: recent_folders,
            local: inventory.local,
            ..Self::default()
        }
    }

    pub fn target(&self, pane: Rect, x: f32, y: f32) -> Option<Action> {
        if self.pane != Some(pane) {
            return None;
        }
        self.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(a, _)| *a)
    }

    fn path(&self, action: Action) -> Option<PathBuf> {
        match action {
            Action::Drive(i) => self.drives.get(i).map(|d| PathBuf::from(&d.drive.root)),
            Action::Recent(i) => self.recent.get(i).map(|(p, _, _)| p.clone()),
            _ => None,
        }
    }

    pub fn scan_target(&self, action: Action) -> Option<facts::ScanTarget> {
        Some(facts::ScanTarget::new(self.path(action)?, &self.local, matches!(action, Action::Recent(_))))
    }

    pub fn key(&mut self, pane: Rect, key: &KeyPress) -> Option<KeyAction> {
        if self.pane != Some(pane) || self.hits.is_empty() || key.mods.ctrl || key.mods.alt {
            return None;
        }
        match key.name {
            Some(KeyName::Tab) => {
                if !key.repeat {
                    let here = self.hits.iter().position(|(action, _)| Some(*action) == self.focused);
                    let len = self.hits.len();
                    let at = match (here, key.mods.shift) {
                        (Some(i), true) => (i + len - 1) % len,
                        (Some(i), false) => (i + 1) % len,
                        (None, true) => len - 1,
                        (None, false) => 0,
                    };
                    self.focused = Some(self.hits[at].0);
                }
                Some(KeyAction::Move)
            }
            Some(KeyName::Enter | KeyName::Space) if !key.mods.shift => {
                let action = self.focused.filter(|a| self.hits.iter().any(|(shown, _)| shown == a))?;
                Some(if key.repeat { KeyAction::Move } else { KeyAction::Activate(action) })
            }
            _ => None,
        }
    }

    pub fn scroll(&mut self, pane: Rect, forward: bool) -> bool {
        if self.pane != Some(pane) {
            return false;
        }
        let button = if forward { Action::More } else { Action::Earlier };
        if !self.hits.iter().any(|(a, _)| *a == button) {
            return false;
        }
        self.first = if forward { self.first + 1 } else { self.first - 1 };
        self.hits.clear();
        self.focused = None;
        true
    }

    pub fn paint(&mut self, p: &mut Painter, pane: Rect, pal: &Palette, ink: &Ink, hover: Option<Hover>, pressed: Option<Hover>) {
        self.hits.clear();
        self.pane = Some(pane);
        let left = pane.x + PAD;
        let width = (pane.w - 2.0 * PAD).min(1100.0);
        let top = pane.y + if pane.h < 350.0 { 12.0 } else { 22.0 };
        let bottom = pane.bottom() - 10.0;
        p.theme_text(Face::Semibold, 24.0, left, top + 15.0, "Where did the space go?", ink.text0, width);
        p.theme_text(Face::Ui, 13.0, left, top + 43.0, "Pick a drive or a folder: Sprawl shows what uses the space, as a tree, a table of file types and a map you can fly through.", pal.muted, width);

        let cols = ((width + GAP) / (CARD_W + GAP)).floor().max(1.0) as usize;
        let cards = self.drives.len() + 1;
        let rows: Vec<_> = (0..cards.div_ceil(cols)).map(Row::Cards)
            .chain((0..self.recent.len()).map(Row::Recent)).chain(self.show_admin.then_some(Row::Admin)).collect();
        let mut y = top + if pane.h < 350.0 { 55.0 } else { 63.0 };
        let total: f32 = rows.iter().map(|r| r.height()).sum();
        let scrolls = y + total > bottom;
        let row_end = if scrolls { bottom - 28.0 } else { self.first = 0; bottom };
        self.first = self.first.min(rows.len() - 1);
        let mut more = false;
        let now = SystemTime::now();
        for row in rows.iter().skip(self.first).copied() {
            if y + row.height() > row_end {
                more = true;
                break;
            }
            match row {
                Row::Cards(j) => {
                    for i in j * cols..((j + 1) * cols).min(cards) {
                        let rect = Rect::new(left + (i % cols) as f32 * (CARD_W + GAP), y, CARD_W, CARD_H);
                        let action = if i == self.drives.len() { Action::Folder } else { Action::Drive(i) };
                        self.hits.push((action, rect));
                        let driving = self.drives.get(i);
                        let base = if driving.is_some() { ink.ground } else { ink.card };
                        p.theme_frame(rect, 8.0, fill(action, base, pal, hover, pressed), self.outline(action, ink, pal));
                        paint_card(p, rect, driving, now, pal, ink);
                    }
                }
                Row::Recent(i) => {
                    if i == 0 {
                        p.theme_text(Face::Semibold, 13.0, left, y + 11.0, "Scanned before", ink.text0, width);
                    }
                    let rect = Rect::new(left, y + if i == 0 { 19.0 } else { 0.0 }, width.min(780.0), RECENT_H);
                    let action = Action::Recent(i);
                    self.hits.push((action, rect));
                    let color = fill(action, ink.card, pal, hover, pressed);
                    if self.focused == Some(action) { p.theme_frame(rect, 5.0, color, ink.link); } else { p.rbox(rect, 5.0, color); }
                    let (path, at, bytes) = &self.recent[i];
                    let label = path.display().to_string();
                    let path_w = rect.w - 234.0;
                    p.icon(glyph::FOLDER, 14.0, rect.x + 14.0, rect.cy(), pal.muted);
                    p.theme_text(Face::Ui, 12.0, rect.x + 28.0, rect.cy(), &label, ink.text0, path_w);
                    p.theme_text(Face::Ui, 12.0, rect.x + 40.0 + path_w, rect.cy(), &crate::listing::size(*bytes), pal.muted, 82.0);
                    p.theme_text(Face::Ui, 12.0, rect.right() - 106.0, rect.cy(), &facts::ago(*at, now), pal.muted, 102.0);
                }
                Row::Admin => {
                    let action = Action::RestartAdmin;
                    let label = "Restart as administrator";
                    let button_w = button::width(p, label, Kind::Secondary);
                    let rect = Rect::new(left + width.min(780.0) - button_w, y + 12.0, button_w, 30.0);
                    p.paragraph_wrapped(Face::Ui, 12.0, left, y + 10.0, rect.x - left - 12.0,
                        "As administrator, Sprawl reads a whole NTFS drive's file table directly: a full drive in seconds instead of minutes.", pal.muted, Wrap::Anywhere);
                    button::draw(p, pal, rect, label, Kind::Secondary, button::Look {
                        focused: self.focused == Some(action), hovered: hover == Some(Hover::Welcome(action)), pressed: pressed == Some(Hover::Welcome(action)),
                        ..button::Look::default()
                    });
                    self.hits.push((action, rect));
                }
            }
            y += row.height();
        }
        for (visible, action, x, label) in [(self.first > 0, Action::Earlier, left, "Previous"), (more, Action::More, left + 88.0, "More")] {
            if visible {
                let rect = Rect::new(x, bottom - 24.0, 80.0, 24.0);
                self.hits.push((action, rect));
                p.theme_frame(rect, 5.0, fill(action, ink.ground, pal, hover, pressed), self.outline(action, ink, pal));
                p.theme_text_center(Face::Ui, 12.0, rect, label, ink.text0);
            }
        }
    }
    fn outline(&self, action: Action, ink: &Ink, pal: &Palette) -> Rgb {
        if self.focused == Some(action) { ink.link } else { pal.line }
    }
}

#[test]
fn welcome_offers_the_administrator_restart_to_mouse_and_keyboard_only_when_eligible() {
    use mdshared_ui::gfx::Gfx;
    let mut pg = Welcome::default();
    let (pal, ink) = crate::look::page_colors(true, false);
    let mut gfx = Gfx::new();
    let mut bitmap = mdshared_text::Bitmap::new(900, 500);
    let mut painter = Painter::new(&mut bitmap, &mut gfx, 1.0);
    let pane = Rect::new(0.0, 0.0, 900.0, 500.0);
    let key = |name| KeyPress { name: Some(name), mods: Default::default(), text: None, repeat: false };
    for (can_restart, elevated) in [(false, false), (true, true), (true, false)] {
        pg.set_admin_prompt(can_restart, elevated);
        pg.paint(&mut painter, pane, &pal, &ink, None, None);
        let admin = pg.hits.iter().find_map(|&(action, rect)| (action == Action::RestartAdmin).then_some(rect));
        assert_eq!(admin.is_some(), can_restart && !elevated);
        if let Some(rect) = admin {
            assert_eq!(pg.target(pane, rect.cx(), rect.cy()), Some(Action::RestartAdmin));
            assert!(matches!(pg.key(pane, &key(KeyName::Tab)), Some(KeyAction::Move)));
            assert!(matches!(pg.key(pane, &key(KeyName::Tab)), Some(KeyAction::Move)));
            assert!(matches!(pg.key(pane, &key(KeyName::Enter)), Some(KeyAction::Activate(Action::RestartAdmin))));
        }
    }
}

fn fill(action: Action, base: Rgb, pal: &Palette, hover: Option<Hover>, pressed: Option<Hover>) -> Rgb {
    let target = Some(Hover::Welcome(action));
    if pressed == target { pal.press } else if hover == target { pal.hover } else { base }
}

fn paint_card(p: &mut Painter, rect: Rect, drive: Option<&DriveCard>, now: SystemTime, pal: &Palette, ink: &Ink) {
    let x = rect.x + 14.0;
    let y = rect.y;
    let width = rect.w - 28.0;
    if let Some(card) = drive {
        let (total, free) = card.space.unwrap_or_default();
        let (fraction, rgb) = facts::usage(total, free);
        let color = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8];
        let name = facts::drive_name(&card.drive);
        let space = facts::space_text(&card.drive, card.space, crate::listing::size);
        let last = facts::last_text(card.last.as_ref(), now, crate::listing::size);
        p.icon(glyph::DRIVE, 16.0, x + 9.0, y + 19.0, color);
        p.theme_text(Face::Semibold, 15.0, x + 25.0, y + 19.0, &name, ink.text0, width - 25.0);
        p.rbox(Rect::new(x, y + 34.0, width, 6.0), 3.0, pal.line);
        p.rbox(Rect::new(x, y + 34.0, (fraction as f32 * width).max(6.0), 6.0), 3.0, color);
        p.theme_text(Face::Ui, 12.0, x, y + 55.0, &space, ink.text0, width);
        p.theme_text(Face::Ui, 12.0, x, y + 74.0, &last, pal.muted, width);
    } else {
        p.icon(glyph::FOLDER, 16.0, x + 9.0, y + 19.0, pal.muted);
        p.theme_text(Face::Semibold, 15.0, x + 25.0, y + 19.0, "A folder...", ink.text0, width - 25.0);
        for (i, line) in ["Any folder, or several at once (Shift+F3).", "A WizTree or Sprawl CSV opens", "with Ctrl+O."].into_iter().enumerate() {
            p.theme_text(Face::Ui, 12.0, x, y + 42.0 + i as f32 * 16.0, line, pal.muted, width);
        }
    }
}

pub fn fixture() -> Welcome {
    use std::time::Duration;
    let now = SystemTime::now();
    let then = now - Duration::from_secs(100_000);
    let gib = 1024 * 1024 * 1024;
    Welcome {
        drives: vec![
            DriveCard { drive: Drive { root: r"C:\".into(), label: "Windows".into(), kind: 3 }, space: Some((512 * gib, 96 * gib)), last: Some((r"C:\".into(), then, 416 * gib)) },
            DriveCard { drive: Drive { root: r"D:\".into(), label: "Data".into(), kind: 3 }, space: Some((1024 * gib, 620 * gib)), last: None },
        ],
        recent: vec![
            (r"C:\Projects".into(), now, 24 * gib),
            (r"D:\Backups".into(), then, 132 * gib),
            (r"C:\Users\Example\Pictures".into(), then, 2 * gib),
            (r"D:\Archive".into(), then, 15 * gib),
            (r"C:\Users\Example\Downloads".into(), then, gib),
        ],
        ..Welcome::default()
    }
}
