//! The three header cards between the menu bar and the tab row, as the port mockup's `t1` has
//! them: the picker card (Select:, the drive drop-down, Scan, the status line and its bar), the
//! facts card (what was scanned, how much, the volume it is on) and the brand card.
//!
//! The words and numbers are the WinUI front end's own (`state.rs`, `update_header`): the same
//! status lines, the same facts line, the same drive line and the same picker's words; the bar
//! runs with no end while a scan reads and stands full once it has ended, as its ProgressBar
//! does. The scan itself runs from `main.rs`, which owns the workers: this module holds what
//! the cards show and draws them. Where each control was drawn last is kept on the [`Header`]
//! (`picker_at`, `scan_at`, `rescan_at`), as the page keeps the tabs' rectangles, so the caller
//! can hit-test without a painter. Nothing here asks the system anything while drawing: the
//! drives and a volume's free space are read by the caller and handed in.
//!
//! Details opens the coverage recorded for the published scan.

use crate::theme_style::DrawTheme;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use mdshared_ui::anim::Animator;
use crate::theme_style::button::{self, Kind};
use mdshared_ui::dropdown::{self, Dropdown};
use mdshared_ui::gfx::{Face, Painter, Rect, Rgb};
use mdshared_ui::glyph;
use mdshared_ui::slider::{draw_progress_indeterminate_at, draw_progress_with, ProgressLook, PROGRESS_RUN};
use mdshared_ui::theme::Palette;
use sprawl_core::{Progress, ScanMethod, Tree, MULTIPLE, ROOT};
use sprawl_shell::commands_logic::{drive_label, method_label};
use sprawl_shell::coverage::{self, Coverage, Seen};
use sprawl_shell::drives::{picker_name, Drive};
use sprawl_shell::format::{plural, thousands};

use crate::look::Ink;
use crate::page::{icon, Hover};

/// The row's height: 5 px of air over cards 89 high, as the mockup's header has.
pub const ROW_H: f32 = 94.0;
/// A card's height, the mockup's.
pub const CARD_H: f32 = 89.0;
/// The air at the window's sides, and between the cards.
const MARGIN: f32 = 20.0;
const GAP: f32 = 10.0;
/// The two fixed cards' widths; the facts card takes what is left.
const SELECT_W: f32 = 380.0;
const BRAND_W: f32 = 205.0;
/// The picker card's controls, as the mockup draws them.
const SCAN_W: f32 = 78.0;
const CTL_H: f32 = 30.0;
/// A card's inner air: 10 px up and down, 12 px at the sides (the mockup's card padding).
const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 10.0;
/// The room between a facts line's parts, and between a label and its text (the mockup's 14).
const SPREAD: f32 = 14.0;
/// The facts card's lines: 12 px text on 16 px lines, 5 px apart.
const LINE_H: f32 = 16.0;
const LINE_GAP: f32 = 5.0;
/// The words under the picker before anything has been asked, as the WinUI front end's.
pub const READY: &str = "Ready. Pick a drive or folder and press Scan.";

/// The line under the picker when no scan runs: words, or the filter box's view on screen, whose
/// size is written when the line is drawn, in the unit Options > Sizes in has then.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Text(String),
    /// The WinUI front end's "Filter "<pattern>": N files, <size>".
    Filter { pattern: String, files: u64, bytes: u64 },
}

impl Status {
    pub fn text(&self) -> String {
        match self {
            Status::Text(t) => t.clone(),
            Status::Filter { pattern, files, bytes } => format!("Filter \"{pattern}\": {}, {}", plural(*files, "file"), crate::listing::size(*bytes)),
        }
    }
}

impl From<String> for Status {
    fn from(t: String) -> Status {
        Status::Text(t)
    }
}

impl From<&str> for Status {
    fn from(t: &str) -> Status {
        Status::Text(t.to_string())
    }
}

/// A scan that is running: what it reads, its progress, and when it began.
pub struct Job {
    pub subject: PathBuf,
    pub progress: Arc<Progress>,
    pub started: Instant,
}

/// The scan the facts card shows: what was read, how, how long it took, and what it holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Scanned {
    pub root: PathBuf,
    pub method: ScanMethod,
    pub secs: f64,
    /// The root's own totals: the files' bytes, the files and the folders, and the entries
    /// that could not be read.
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
    pub errors: u64,
}

impl Scanned {
    /// The facts of `tree`, read in `secs` seconds and shown under the name `root` (the folder
    /// asked for; a CSV names its own).
    pub fn of(tree: &Tree, root: PathBuf, secs: f64) -> Scanned {
        let n = &tree.nodes[ROOT];
        Scanned { root, method: tree.method, secs, bytes: n.size, files: n.files, folders: n.folders, errors: tree.errors }
    }

    /// The facts line's parts, as the WinUI front end's `ScanInfo` says them (it puts them in
    /// one line with " · " between; the mockup spaces them with a faint dot), the size in the
    /// unit Options > Sizes in chose, as there.
    pub fn parts(&self) -> Vec<String> {
        self.parts_with(crate::listing::size)
    }

    /// [`parts`](Self::parts) with sizes written by `size`.
    pub fn parts_with(&self, size: impl Fn(u64) -> String) -> Vec<String> {
        // a CSV wasn't read from the disk: it has no scan time to show
        let when = if self.secs > 0.0 && self.method != ScanMethod::Csv {
            format!("read in {:.2} s ({})", self.secs, method_label(self.method))
        } else {
            method_label(self.method).to_string()
        };
        vec![size(self.bytes), format!("{}, {}", plural(self.files, "file"), plural(self.folders, "folder")), format!("{} unreadable", thousands(self.errors)), when]
    }
}

/// What the cards hold.
pub struct Header {
    /// The drives, read on a thread once the first frame is up: the picker is empty until then.
    pub drives: Vec<Drive>,
    pub drive: Dropdown<usize>,
    /// The scan running, if one is.
    pub job: Option<Job>,
    /// The line under the picker when no scan runs: the last thing that happened.
    pub status: Status,
    /// A scan has ended (done, stopped or failed): the bar stands full, as the WinUI front
    /// end's does. Before the first, the track is empty.
    pub ended: bool,
    /// The scan the facts card shows, when one is on screen.
    pub scanned: Option<Scanned>,
    pub coverage: Option<(Coverage, SystemTime)>,
    pub details_at: Rect,
    /// What the facts card names when nothing is scanned: the picker's drive ("Selected:").
    pub selected: Option<PathBuf>,
    /// (total, free) bytes of the volume the facts card names, read when that changed.
    pub space: Option<(u64, u64)>,
    /// The newest request for `space` ([`ask_space`](Self::ask_space)): an older answer, even
    /// for the same subject (a scan of the same folder again), is not kept.
    space_asked: u64,
    /// "Scan as Soon as a Drive Is Picked": a drive chosen while this is on scans at once.
    pub auto_scan: bool,
    /// Where the controls were drawn last, for the hit tests.
    pub picker_at: Rect,
    pub scan_at: Rect,
    pub rescan_at: Rect,
}

impl Header {
    /// As the window opens: the WinUI front end's status line, an empty bar, nothing scanned.
    pub fn new(auto_scan: bool) -> Header {
        Header {
            drives: Vec::new(),
            drive: Dropdown::new(Vec::<(usize, String)>::new(), 0),
            job: None,
            status: READY.into(),
            ended: false,
            scanned: None,
            coverage: None,
            details_at: Rect::default(),
            selected: None,
            space: None,
            space_asked: 0,
            auto_scan,
            picker_at: Rect::default(),
            scan_at: Rect::default(),
            rescan_at: Rect::default(),
        }
    }

    /// The root of the drive the picker shows.
    pub fn picked_root(&self) -> Option<String> {
        self.drive.selected().and_then(|i| self.drives.get(i)).map(|d| d.root.clone())
    }

    /// The drives were read: the picker lists them as the WinUI front end's DriveBox does, the
    /// first chosen (or the one chosen before, when it is still there), and with nothing
    /// scanned the facts card names it, with `space` its volume's numbers.
    pub fn set_drives(&mut self, drives: Vec<Drive>, space: Option<(String, (u64, u64))>) {
        let before = self.picked_root();
        let at = before.and_then(|r| drives.iter().position(|d| d.root == r)).unwrap_or(0);
        self.drive = Dropdown::new(drives.iter().enumerate().map(|(i, d)| (i, picker_name(d))).collect::<Vec<_>>(), at);
        self.drives = drives;
        if self.scanned.is_none() {
            self.selected = self.picked_root().map(PathBuf::from);
            self.ask_space();
            self.space = space.and_then(|(root, space)| (self.selected.as_deref() == Some(Path::new(&root))).then_some(space));
        }
    }

    /// The free space of a volume is asked for on a worker: the request's number, which its
    /// answer brings back to [`set_space`](Self::set_space).
    pub fn ask_space(&mut self) -> u64 {
        self.space_asked += 1;
        self.space_asked
    }

    /// The free space of `subject`'s volume came from a worker for request `asked`: kept when it
    /// is the newest request and the facts card still names `subject` (another scan or drive
    /// may have come meanwhile). False when it was not.
    pub fn set_space(&mut self, subject: &Path, asked: u64, space: Option<(u64, u64)>) -> bool {
        if asked != self.space_asked || self.subject() != Some(subject) {
            return false;
        }
        self.space = space;
        true
    }

    /// What the facts card names: the scan on screen, or the drive picked.
    pub fn subject(&self) -> Option<&Path> {
        self.scanned.as_ref().map(|s| s.root.as_path()).or(self.selected.as_deref())
    }

    pub fn set_scan_coverage(&mut self, tree: &Tree, progress: &Progress, elevated: bool, when: SystemTime, skips: Vec<PathBuf>) {
        let csv = tree.method == ScanMethod::Csv;
        let roots = if csv { Vec::new() } else { tree.component_roots() };
        let (network, unknown) = coverage::network_roots(&roots, &progress.roots());
        self.coverage = Some((Coverage { roots, skips, elevated, network, unknown }, when));
    }

    /// The published scan's coverage, with the filter and fixed drive list as shown now.
    pub fn coverage_rows(&self, filter: &str) -> Option<Vec<(&'static str, String)>> {
        let (coverage, when) = self.coverage.as_ref()?;
        let scan = self.scanned.as_ref()?;
        let drives: Vec<_> = self.drives.iter().filter(|d| d.kind == 3).map(|d| d.root.clone()).collect();
        Some(coverage::rows(coverage, &Seen {
            method: scan.method,
            errors: scan.errors,
            when: sprawl_shell::format::fmt_time(*when),
            secs: scan.secs,
            network: coverage.network,
            drives: &drives,
            filter,
        }))
    }

    /// The line under the picker: while a scan reads, how far it has got (as the WinUI front
    /// end's poll says it), else the last thing that happened.
    pub fn status_line(&self, now: Instant) -> String {
        match &self.job {
            // once told to stop, the status line says so ("Stopping...") until it has
            Some(j) if !j.progress.is_cancelled() => format!("Scanning... {} ({:.1} s)", plural(j.progress.items(), "item"), now.saturating_duration_since(j.started).as_secs_f64()),
            _ => self.status.text(),
        }
    }

    /// Whether "scan this again" is on the facts card now: something read from a folder or a
    /// drive is on screen, and nothing is reading (the WinUI front end's `scan_again_shown`).
    pub fn rescan_shown(&self) -> bool {
        match &self.scanned {
            Some(s) => self.job.is_none() && s.method != ScanMethod::Csv && s.root.to_string_lossy() != MULTIPLE,
            None => false,
        }
    }

    /// What lights up or takes a press at `(x, y)` in the cards.
    pub fn target(&self, x: f32, y: f32) -> Option<Hover> {
        if self.picker_at.contains(x, y) {
            Some(Hover::Drive)
        } else if self.scan_at.contains(x, y) {
            Some(Hover::Scan)
        } else if self.scanned.is_some() && self.coverage.is_some() && self.details_at.contains(x, y) {
            Some(Hover::Coverage)
        } else if self.rescan_shown() && self.rescan_at.contains(x, y) {
            Some(Hover::Rescan)
        } else {
            None
        }
    }

    /// Draws the three cards in the header's row. The picker's open list is drawn apart, over
    /// everything, by [`draw_list`](Self::draw_list).
    pub fn paint(&mut self, p: &mut Painter, row: Rect, look: &Look, anim: Option<&mut Animator>, logo: Option<&mdshared_text::image::Image>) {
        let c = cards(row);
        let (pal, ink) = (look.pal, look.ink);
        for card in [c.select, c.facts, c.brand] {
            p.shadow_with(card, 8.0, pal.dark, 0.35);
            crate::theme_style::card(p, &pal, card, 8.0, ink.card, pal.line);
        }
        self.paint_select(p, c.select, look, anim);
        self.paint_facts(p, c.facts, look);
        paint_brand(p, c.brand, &pal, &ink, logo);
    }

    /// The picker's open list, over everything in `window`.
    pub fn draw_list(&mut self, p: &mut Painter, pal: &Palette, window: Rect, travel: f32, opacity: f32) {
        dropdown::draw_dropdown_menu_styled(p, pal, &mut self.drive, window, travel, opacity);
    }

    /// The picker card: Select:, the drive drop-down, Scan (or Stop), the status line and its bar.
    fn paint_select(&mut self, p: &mut Painter, card: Rect, look: &Look, mut anim: Option<&mut Animator>) {
        let pal = &look.pal;
        let content = content_of(card);
        let row = Rect::new(content.x, content.y, content.w, CTL_H);
        let label_w = p.theme_measure(Face::Ui, 14.0, "Select:");
        p.theme_text(Face::Ui, 14.0, row.x, row.cy(), "Select:", pal.muted, label_w + 2.0);
        // the drop-down fills the room between the label and the button, 8 px from each
        self.scan_at = Rect::new(row.right() - SCAN_W, row.y, SCAN_W, CTL_H);
        let pick_x = row.x + label_w + 8.0;
        self.picker_at = Rect::new(pick_x, row.y, (self.scan_at.x - 8.0 - pick_x).max(0.0), CTL_H);
        let dlook = dropdown::Look { hovered: look.hover == Some(Hover::Drive), focused: false, disabled: self.drives.is_empty() };
        let style = crate::theme_style::Style::current();
        dropdown::draw_dropdown_styled(p, &style.field_palette(*pal), self.picker_at, &self.drive, dlook, style.field(), look.high_contrast);
        // Scan, or Stop while a scan runs: the WinUI front end's one button, its word and icon
        // changing (Stop is a plain button in the mockup)
        let scanning = self.job.is_some();
        let blook = button::Look { hovered: look.hover == Some(Hover::Scan), pressed: look.pressed == Some(Hover::Scan), high_contrast: look.high_contrast, ..button::Look::default() };
        let (word, code, stock) = if scanning { ("Stop", '\u{E71A}', glyph::CLOSE) } else { ("Scan", icon::SEARCH, glyph::SEARCH) };
        let kind = if scanning { Kind::Secondary } else { Kind::Primary };
        if !look.icon_face {
            button::draw_with_icon(p, pal, self.scan_at, Some(stock), word, kind, blook);
        } else {
            // the button is drawn bare, and the system's icon and the word are put in it as
            // the button puts its own (13 px icon, 6 px apart, as the WinUI button's)
            button::draw_live(p, pal, self.scan_at, "", kind, blook, anim.as_deref_mut().map(|a| (a, mdshared_ui::anim::Id::new("scan button"))));
            let w = p.theme_measure(if scanning { Face::Ui } else { Face::Semibold }, 13.0, word);
            let fill = if scanning { pal.text } else { pal.on_accent };
            let x = self.scan_at.x + (self.scan_at.w - 13.0 - 6.0 - w) / 2.0;
            p.system_icon(code, 13.0, Rect::new(x, self.scan_at.y, 13.0, self.scan_at.h), fill);
            p.theme_text(if scanning { Face::Ui } else { Face::Semibold }, 13.0, x + 19.0, self.scan_at.cy(), word, fill, w + 1.0);
        }
        // the status line 10 px under the row, and the 3 px bar 7 px under that
        let line = Rect::new(content.x, row.bottom() + 10.0, content.w, LINE_H);
        p.theme_note(pal, line.x, line.cy(), &self.status_line(look.now), pal.muted, line.w);
        let bar = Rect::new(content.x, line.bottom() + 7.0, content.w, 3.0);
        let thin = bar_look(3.0, 3.0, pal, look.high_contrast);
        if let Some(job) = &self.job {
            let phase = match anim {
                Some(anim) if anim.animates() => Some(look.now.saturating_duration_since(job.started).as_secs_f32() / PROGRESS_RUN.as_secs_f32()),
                Some(_) => None,
                None => Some(0.4),
            };
            draw_progress_indeterminate_at(p, pal, bar, phase);
        } else {
            draw_progress_with(p, pal, bar, if self.ended { 1.0 } else { 0.0 }, thin);
        }
    }

    /// The facts card: what was scanned and how much, and the volume's own numbers.
    fn paint_facts(&mut self, p: &mut Painter, card: Rect, look: &Look) {
        self.details_at = Rect::default();
        let (pal, ink) = (&look.pal, &look.ink);
        let content = Rect::new(card.x + PAD_X, card.y, (card.w - 2.0 * PAD_X).max(0.0), card.h);
        let scanned = self.scanned.as_ref();
        let subject = self.subject().map(|s| s.display().to_string()).unwrap_or_else(|| "-".into());
        let label = if scanned.is_some() { "Scanned:" } else { "Selected:" };
        let dlabel = self.subject().map(drive_label).unwrap_or_else(|| "Drive:".into());
        if let Some(s) = scanned.filter(|s| s.root == Path::new(MULTIPLE)) {
            let parts = s.parts();
            let details_w = p.theme_measure(Face::Ui, 12.0, "Details");
            let x = content.x + p.theme_measure(Face::Ui, 12.0, label) + SPREAD;
            if dotted_width(p, &parts) + details_w + SPREAD > content.right() - x {
                // Small windows can keep all the combined totals by using the volume's room.
                p.theme_text(Face::Ui, 12.0, content.x, content.y + 15.0, label, pal.faint, x - content.x);
                p.theme_text(Face::Semibold, 12.0, x, content.y + 15.0, &subject, ink.text0, content.right() - x - details_w - SPREAD);
                self.paint_details(p, content.right() - details_w - 3.0, content.y + 15.0, details_w, look);
                p.theme_text(Face::Ui, 12.0, content.x, content.y + 35.0, &parts[..2].join("  ·  "), pal.muted, content.w);
                p.theme_text(Face::Ui, 12.0, content.x, content.y + 52.0, &parts[2..].join("  ·  "), pal.muted, content.w);
                p.theme_text(Face::Ui, 12.0, content.x, content.y + 72.0, "Drives:  -", pal.faint, content.w);
                self.rescan_at = Rect::default();
                return;
            }
        }
        if scanned.is_none() {
            if let Some((total, free)) = self.space {
                let parts = drive_parts(total, free, crate::listing::size);
                let label_w = p.theme_measure(Face::Ui, 12.0, label).max(p.theme_measure(Face::Ui, 12.0, &dlabel));
                let x = content.x + label_w + SPREAD;
                if dotted_width(p, &parts) > content.right() - x {
                    p.theme_text(Face::Ui, 12.0, content.x, content.y + 14.0, label, pal.faint, label_w + 1.0);
                    p.theme_text(Face::Semibold, 12.0, x, content.y + 14.0, &subject, ink.text0, content.right() - x);
                    p.theme_text(Face::Ui, 12.0, x, content.y + 29.0, "Not scanned yet", pal.muted, content.right() - x);
                    p.theme_text(Face::Ui, 12.0, content.x, content.y + 44.0, &dlabel, pal.faint, label_w + 1.0);
                    for (i, part) in parts.iter().enumerate() {
                        p.theme_text(Face::Ui, 12.0, x, content.y + 44.0 + i as f32 * 15.0, part, pal.muted, content.right() - x);
                    }
                    self.rescan_at = Rect::default();
                    return;
                }
            }
        }
        // three lines, the grid's first column as wide as its widest label, centred in the card
        let top = content.y + (content.h - 3.0 * LINE_H - 2.0 * LINE_GAP) / 2.0;
        let label_w = p.theme_measure(Face::Ui, 12.0, label).max(p.theme_measure(Face::Ui, 12.0, &dlabel));
        let x = content.x + label_w + SPREAD;
        let room = (content.right() - x).max(0.0);
        let cy = |k: f32| top + k * (LINE_H + LINE_GAP) + LINE_H / 2.0;
        p.theme_text(Face::Ui, 12.0, content.x, cy(0.0), label, pal.faint, label_w + 1.0);
        p.theme_text(Face::Semibold, 12.0, x, cy(0.0), &subject, ink.text0, room);
        // the facts, then Details and "scan this again": the facts give way, never those two
        let mut tail = 0.0;
        let details_w = p.theme_measure(Face::Ui, 12.0, "Details");
        if scanned.is_some() {
            tail += SPREAD + details_w;
        }
        if self.rescan_shown() {
            tail += SPREAD + 16.0;
        }
        match scanned {
            Some(s) => {
                let used = dotted(p, x, cy(1.0), &s.parts(), pal.muted, pal.faint, (room - tail).max(0.0));
                let dx = x + used + SPREAD;
                self.paint_details(p, dx, cy(1.0), details_w, look);
                self.rescan_at = Rect::new(dx + details_w + SPREAD - 4.0, cy(1.0) - 12.0, 24.0, 24.0);
                if self.rescan_shown() {
                    if look.hover == Some(Hover::Rescan) {
                        p.rbox(self.rescan_at, 4.0, if look.pressed == Some(Hover::Rescan) { pal.press } else { pal.hover });
                    }
                    if look.icon_face {
                        p.system_icon('\u{E72C}', 12.0, self.rescan_at, ink.link);
                    } else {
                        p.icon(glyph::RELOAD, 12.0, self.rescan_at.cx(), self.rescan_at.cy(), ink.link);
                    }
                }
            }
            None => {
                p.theme_text(Face::Ui, 12.0, x, cy(1.0), "Not scanned yet", pal.muted, room);
                self.rescan_at = Rect::default();
                self.details_at = Rect::default();
            }
        }
        // the drive line, and the used space's bar in the room left
        p.theme_text(Face::Ui, 12.0, content.x, cy(2.0), &dlabel, pal.faint, label_w + 1.0);
        match self.space {
            Some((total, free)) => {
                let used = total.saturating_sub(free);
                let parts = drive_parts(total, free, crate::listing::size);
                let w = dotted(p, x, cy(2.0), &parts, pal.muted, pal.faint, room);
                let bar_x = x + w + SPREAD;
                if content.right() - bar_x > 24.0 {
                    let bar = Rect::new(bar_x, cy(2.0) - 4.0, content.right() - bar_x, 8.0);
                    // the WinUI front end's bar holds at least 14 px of fill when anything is used
                    let f = if total == 0 { 0.0 } else { (used as f64 / total as f64) as f32 };
                    crate::theme_style::Style::current().progress(p, pal, bar, f, bar_look(8.0, 14.0, pal, look.high_contrast), 1.0);
                }
            }
            None => {
                p.theme_text(Face::Ui, 12.0, x, cy(2.0), "-", pal.muted, room);
            }
        }
    }
    fn paint_details(&mut self, p: &mut Painter, x: f32, y: f32, width: f32, look: &Look) {
        self.details_at = Rect::new(x - 3.0, y - 10.0, width + 6.0, 20.0);
        if look.hover == Some(Hover::Coverage) {
            let fill = if look.pressed == Some(Hover::Coverage) { look.pal.press } else { look.pal.hover };
            p.rbox(self.details_at, 4.0, fill);
        }
        let color = if self.coverage.is_some() { look.ink.link } else { look.pal.faint };
        p.theme_text(Face::Ui, 12.0, x, y, "Details", color, width + 1.0);
    }
}

/// The drive line's parts, as the WinUI front end's `DriveText` says them: the volume's size,
/// what is used and what is free, sizes written by `size` (the unit Options > Sizes in chose).
pub fn drive_parts(total: u64, free: u64, size: impl Fn(u64) -> String) -> [String; 3] {
    let used = total.saturating_sub(free);
    let pct = |v: u64| if total == 0 { 0.0 } else { v as f64 * 100.0 / total as f64 };
    [size(total), format!("{} used ({:.1}%)", size(used), pct(used)), format!("{} free ({:.1}%)", size(free), pct(free))]
}

/// What the cards are drawn with: the colours, what the pointer is on and holds, and the time.
pub struct Look {
    pub pal: Palette,
    pub ink: Ink,
    pub high_contrast: bool,
    pub icon_face: bool,
    pub hover: Option<Hover>,
    /// The control a held left press went down on, while the pointer is still over it.
    pub pressed: Option<Hover>,
    pub now: Instant,
}

fn dotted_width(p: &mut Painter, parts: &[String]) -> f32 {
    let gap = 2.0 * SPREAD + p.theme_measure(Face::Ui, 12.0, "·");
    parts.iter().map(|part| p.theme_measure(Face::Ui, 12.0, part)).sum::<f32>() + parts.len().saturating_sub(1) as f32 * gap
}

/// Draws `parts` from `x` on the line through `cy`, `SPREAD` apart with a faint dot between
/// each two, in at most `room`. A part that does not fit is cut short with an ellipsis and
/// ends the line. Returns the width drawn.
fn dotted(p: &mut Painter, x: f32, cy: f32, parts: &[String], ink: Rgb, dot: Rgb, room: f32) -> f32 {
    let dot_w = p.theme_measure(Face::Ui, 12.0, "\u{b7}");
    let mut at = 0.0;
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            if at + SPREAD + dot_w + SPREAD >= room {
                break;
            }
            p.theme_text(Face::Ui, 12.0, x + at + SPREAD, cy, "\u{b7}", dot, dot_w + 1.0);
            at += SPREAD + dot_w + SPREAD;
        }
        let w = p.theme_measure(Face::Ui, 12.0, part);
        let left = (room - at).max(0.0);
        p.theme_text(Face::Ui, 12.0, x + at, cy, part, ink, left);
        if w > left {
            return room;
        }
        at += w;
    }
    at
}

/// A bar `height` thick with round ends, at least `min_fill` filled when anything is, on the
/// quiet line colour.
fn bar_look(height: f32, min_fill: f32, pal: &Palette, high_contrast: bool) -> ProgressLook {
    let mut look = ProgressLook::default();
    look.height = Some(height);
    look.radius = Some(height / 2.0);
    look.min_fill = Some(min_fill);
    look.track = Some(pal.line);
    look.high_contrast = high_contrast;
    look
}

/// A card's content rectangle: its inner air taken off.
fn content_of(card: Rect) -> Rect {
    Rect::new(card.x + PAD_X, card.y + PAD_Y, (card.w - 2.0 * PAD_X).max(0.0), (card.h - 2.0 * PAD_Y).max(0.0))
}

/// The three cards' places in the header's row.
pub struct Cards {
    pub select: Rect,
    pub facts: Rect,
    pub brand: Rect,
}

/// Where the three cards sit in `row` (the layout's `cards`): the fixed ones at the ends, the
/// facts card between.
pub fn cards(row: Rect) -> Cards {
    let y = row.y + 5.0;
    let select = Rect::new(row.x + MARGIN, y, SELECT_W, CARD_H);
    let brand = Rect::new(row.right() - MARGIN - BRAND_W, y, BRAND_W, CARD_H);
    let facts_x = select.right() + GAP;
    let facts = Rect::new(facts_x, y, (brand.x - GAP - facts_x).max(0.0), CARD_H);
    Cards { select, facts, brand }
}

/// The brand card: the mark, the name with its version, and what the program is.
fn paint_brand(p: &mut Painter, card: Rect, pal: &Palette, ink: &Ink, logo: Option<&mdshared_text::image::Image>) {
    let mark = Rect::new(card.x + 16.0, card.y + (card.h - 46.0) / 2.0, 46.0, 46.0);
    if let Some(img) = logo {
        p.image(&img.rgba, img.width, img.height, mark, 0.0, 1.0);
    }
    let x = mark.right() + 14.0;
    let room = (card.right() - PAD_X - x).max(0.0);
    // the name over what it is, the two lines 2 px apart and centred together on the mark
    let name_w = p.theme_measure(Face::Semibold, 17.0, "Sprawl");
    p.theme_text(Face::Semibold, 17.0, x, card.cy() - 9.0, "Sprawl", ink.text0, name_w + 1.0);
    p.theme_text(Face::Ui, 14.0, x + name_w + 5.0, card.cy() - 8.5, env!("CARGO_PKG_VERSION"), pal.faint, (room - name_w - 5.0).max(0.0));
    p.theme_text(Face::Ui, 12.0, x, card.cy() + 11.0, "Disk space analyser", pal.faint, room);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cards_keep_their_widths_and_the_facts_card_takes_the_rest() {
        for w in [crate::page::SIZE.0, crate::page::MIN_SIZE.0] {
            let c = cards(Rect::new(0.0, 80.0, w, ROW_H));
            assert_eq!((c.select.w, c.brand.w), (SELECT_W, BRAND_W));
            assert!((c.facts.x - c.select.right() - GAP).abs() < 0.01 && (c.brand.x - c.facts.right() - GAP).abs() < 0.01);
            assert!(c.facts.w >= 250.0, "the facts card has room at {w}");
            assert!((c.brand.right() - (w - MARGIN)).abs() < 0.01 && c.select.bottom() <= 80.0 + ROW_H);
        }
    }

    #[test]
    fn the_facts_line_and_the_rescan_follow_the_winui_front_end() {
        let s = Scanned { root: PathBuf::from(r"X:\"), method: ScanMethod::Walk, secs: 4.21, bytes: 0, files: 1_284_611, folders: 196_402, errors: 0 };
        assert_eq!(s.parts()[1..], ["1,284,611 files, 196,402 folders".to_string(), "0 unreadable".into(), "read in 4.21 s (folder walk)".into()]);
        let csv = Scanned { method: ScanMethod::Csv, ..s.clone() };
        assert_eq!(csv.parts()[3], "loaded from CSV", "a CSV has no scan time");
        let mut h = Header::new(true);
        assert!(!h.rescan_shown());
        h.scanned = Some(s.clone());
        assert!(h.rescan_shown());
        h.scanned = Some(csv);
        assert!(!h.rescan_shown(), "a CSV cannot be scanned again");
        h.scanned = Some(Scanned { root: PathBuf::from(MULTIPLE), ..s.clone() });
        assert!(!h.rescan_shown(), "nor several folders at once");
        h.scanned = Some(s);
        h.job = Some(Job { subject: PathBuf::from(r"X:\"), progress: Progress::new(), started: Instant::now() });
        assert!(!h.rescan_shown(), "not while a scan reads");
        assert!(h.status_line(Instant::now()).starts_with("Scanning... 0 items ("));
    }

    #[test]
    fn the_cards_write_sizes_in_the_unit_chosen_and_stop_is_said_while_a_scan_stops() {
        let unit = |v: u64| format!("{v} U");
        let s = Scanned { root: PathBuf::from(r"X:\"), method: ScanMethod::Walk, secs: 1.0, bytes: 4096, files: 1, folders: 0, errors: 0 };
        assert_eq!(s.parts_with(unit)[0], "4096 U");
        assert_eq!(drive_parts(1000, 250, unit), ["1000 U".to_string(), "750 U used (75.0%)".into(), "250 U free (25.0%)".into()]);
        let mut h = Header::new(false);
        h.job = Some(Job { subject: PathBuf::from(r"X:\"), progress: Progress::new(), started: Instant::now() });
        h.status = "Stopping...".into();
        assert!(h.status_line(Instant::now()).starts_with("Scanning..."));
        h.job.as_ref().unwrap().progress.cancel();
        assert_eq!(h.status_line(Instant::now()), "Stopping...", "not masked by the count");
    }

    #[test]
    fn free_space_read_on_a_worker_is_kept_only_for_what_the_card_still_names() {
        let mut h = Header::new(false);
        h.selected = Some(PathBuf::from(r"C:\"));
        let asked = h.ask_space();
        assert!(!h.set_space(Path::new(r"D:\"), asked, Some((100, 40))), "asked for a drive picked before");
        assert_eq!(h.space, None);
        assert!(h.set_space(Path::new(r"C:\"), asked, Some((100, 40))));
        assert_eq!(h.space, Some((100, 40)));
        // a scan on screen is what the card names now
        let s = Scanned { root: PathBuf::from(r"E:\Work"), method: ScanMethod::Walk, secs: 1.0, bytes: 0, files: 0, folders: 0, errors: 0 };
        h.scanned = Some(s);
        let asked = h.ask_space();
        assert!(!h.set_space(Path::new(r"C:\"), asked, Some((1, 1))));
        assert!(h.set_space(Path::new(r"E:\Work"), asked, None));
        assert_eq!(h.space, None);
        // the same folder scanned twice, its two answers coming in reverse order: the newer
        // stays, the older is dropped though it names the same volume
        let (first, second) = (h.ask_space(), h.ask_space());
        assert!(h.set_space(Path::new(r"E:\Work"), second, Some((100, 30))));
        assert!(!h.set_space(Path::new(r"E:\Work"), first, Some((100, 90))));
        assert_eq!(h.space, Some((100, 30)));
    }

    #[test]
    fn the_picker_keeps_its_drive_when_the_list_is_read_again() {
        let d = |r: &str| Drive { root: r.into(), label: "Local Disk".into(), kind: 3 };
        let mut h = Header::new(true);
        h.set_drives(vec![d(r"C:\"), d(r"X:\")], Some((r"C:\".into(), (100, 40))));
        assert_eq!(h.picked_root().as_deref(), Some(r"C:\"));
        assert_eq!(h.subject(), Some(Path::new(r"C:\")), "the first drive is named before a scan");
        assert_eq!(h.drive.selected_label(), "[C:] Local Disk");
        h.drive.select(1);
        h.set_drives(vec![d(r"A:\"), d(r"C:\"), d(r"X:\")], None);
        assert_eq!(h.picked_root().as_deref(), Some(r"X:\"));
    }
}
