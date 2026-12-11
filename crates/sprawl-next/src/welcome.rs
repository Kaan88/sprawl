//! The workspace shown on the table tabs before the first scan.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use mdshared_ui::gfx::{Face, Painter, Rect, Rgb};
use mdshared_ui::glyph;
use mdshared_ui::theme::Palette;
use sprawl_shell::drives::{self, Drive};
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
    Earlier,
    More,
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
}

#[derive(Clone, Copy)]
enum Row {
    Cards(usize),
    Recent(usize),
}

impl Row {
    fn height(self) -> f32 {
        match self {
            Row::Cards(_) => CARD_H + GAP,
            Row::Recent(0) => RECENT_H + 19.0,
            Row::Recent(_) => RECENT_H,
        }
    }
}

impl Welcome {
    pub fn load() -> Self {
        let recent = facts::recent();
        Self {
            drives: drives::drives().into_iter().take(facts::MAX_DRIVES).map(|drive| {
                let space = facts::drive_space(&drive, drives::disk_space);
                let last = facts::drive_last(&drive, &recent).cloned();
                DriveCard { drive, space, last }
            }).collect(),
            recent: facts::recent_folders(&recent, Path::exists).cloned().collect(),
            ..Self::default()
        }
    }

    pub fn target(&self, pane: Rect, x: f32, y: f32) -> Option<Action> {
        if self.pane != Some(pane) {
            return None;
        }
        self.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(a, _)| *a)
    }

    pub fn path(&self, action: Action) -> Option<PathBuf> {
        match action {
            Action::Drive(i) => self.drives.get(i).map(|d| PathBuf::from(&d.drive.root)),
            Action::Recent(i) => self.recent.get(i).map(|(p, _, _)| p.clone()),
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
        true
    }

    pub fn paint(&mut self, p: &mut Painter, pane: Rect, pal: &Palette, ink: &Ink, hover: Option<Hover>, pressed: Option<Hover>) {
        self.hits.clear();
        self.pane = Some(pane);
        let left = pane.x + PAD;
        let width = (pane.w - 2.0 * PAD).min(1100.0);
        let top = pane.y + if pane.h < 350.0 { 12.0 } else { 22.0 };
        let bottom = pane.bottom() - 10.0;
        p.text(Face::Semibold, 24.0, left, top + 15.0, "Where did the space go?", ink.text0, width);
        p.text(Face::Ui, 13.0, left, top + 43.0, "Pick a drive or a folder: Sprawl shows what uses the space, as a tree, a table of file types and a map you can fly through.", pal.muted, width);

        let cols = ((width + GAP) / (CARD_W + GAP)).floor().max(1.0) as usize;
        let cards = self.drives.len() + 1;
        let rows: Vec<_> = (0..cards.div_ceil(cols)).map(Row::Cards)
            .chain((0..self.recent.len()).map(Row::Recent)).collect();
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
                        p.frame(rect, 8.0, fill(action, base, pal, hover, pressed), pal.line);
                        paint_card(p, rect, driving, now, pal, ink);
                    }
                }
                Row::Recent(i) => {
                    if i == 0 {
                        p.text(Face::Semibold, 13.0, left, y + 11.0, "Scanned before", ink.text0, width);
                    }
                    let rect = Rect::new(left, y + if i == 0 { 19.0 } else { 0.0 }, width.min(780.0), RECENT_H);
                    let action = Action::Recent(i);
                    self.hits.push((action, rect));
                    p.rbox(rect, 5.0, fill(action, ink.card, pal, hover, pressed));
                    let (path, at, bytes) = &self.recent[i];
                    let label = path.display().to_string();
                    let path_w = rect.w - 234.0;
                    p.icon(glyph::FOLDER, 14.0, rect.x + 14.0, rect.cy(), pal.muted);
                    p.text(Face::Ui, 12.0, rect.x + 28.0, rect.cy(), &label, ink.text0, path_w);
                    p.text(Face::Ui, 12.0, rect.x + 40.0 + path_w, rect.cy(), &crate::listing::size(*bytes), pal.muted, 82.0);
                    p.text(Face::Ui, 12.0, rect.right() - 106.0, rect.cy(), &facts::ago(*at, now), pal.muted, 102.0);
                }
            }
            y += row.height();
        }
        for (visible, action, x, label) in [(self.first > 0, Action::Earlier, left, "Previous"), (more, Action::More, left + 88.0, "More")] {
            if visible {
                let rect = Rect::new(x, bottom - 24.0, 80.0, 24.0);
                self.hits.push((action, rect));
                p.frame(rect, 5.0, fill(action, ink.ground, pal, hover, pressed), pal.line);
                p.text_center(Face::Ui, 12.0, rect, label, ink.text0);
            }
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
        p.text(Face::Semibold, 15.0, x + 25.0, y + 19.0, &name, ink.text0, width - 25.0);
        p.rbox(Rect::new(x, y + 34.0, width, 6.0), 3.0, pal.line);
        p.rbox(Rect::new(x, y + 34.0, (fraction as f32 * width).max(6.0), 6.0), 3.0, color);
        p.text(Face::Ui, 12.0, x, y + 55.0, &space, ink.text0, width);
        p.text(Face::Ui, 12.0, x, y + 74.0, &last, pal.muted, width);
    } else {
        p.icon(glyph::FOLDER, 16.0, x + 9.0, y + 19.0, pal.muted);
        p.text(Face::Semibold, 15.0, x + 25.0, y + 19.0, "A folder...", ink.text0, width - 25.0);
        for (i, line) in ["Any folder, or several at once (Shift+F3).", "A WizTree or Sprawl CSV opens", "with Ctrl+O."].into_iter().enumerate() {
            p.text(Face::Ui, 12.0, x, y + 42.0 + i as f32 * 16.0, line, pal.muted, width);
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
