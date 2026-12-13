//! The activity pill beside the tabs and the list under it (1.0.16's `busy_poll` and
//! `busy_list`): one line for what runs now, "+n" for how many more, and a flyout, "Running
//! now", with each job and the tab that owns it; a press on a row opens that tab.
//!
//! What runs is read from the window's state each frame and handed to [`Activity::poll`] as a
//! [`Running`]; the jobs, their words and the rule that a job under 0.4 s is never listed are
//! `sprawl_shell::jobs`, shared with the WinUI front end. Nothing here starts or stops a job:
//! the pill and its list only show, and a row only switches tabs.

use crate::theme_style::DrawTheme;
use std::time::Instant;

use mdshared_ui::flyout::{Flyout, Outcome, Side};
use mdshared_ui::gfx::{mix, Face, Painter, Rect};
use mdshared_ui::submenu::RootAlign;
use mdshared_ui::theme::Palette;
use sprawl_shell::jobs::{jobs, summary, Job, Running, Tracker};
use sprawl_shell::navigation::tab_name;

use crate::look::Ink;

/// The pill's width and height beside the filter box: 1.0.16's `Width="260" Height="32"`.
pub const PILL_W: f32 = 260.0;
pub const PILL_H: f32 = 32.0;
/// The air between the pill and the filter box (1.0.16's right margin, 352, less the box's 340).
const GAP: f32 = 12.0;
/// The least the pill is drawn at in a narrow window; below it there is no room beside the tabs.
/// Under [`PILL_TEXT_W`] it is only the spinner and how many more jobs run, which is all that
/// fits between the tabs and the filter box at the window's least width.
const PILL_MIN_W: f32 = 44.0;
const PILL_TEXT_W: f32 = 120.0;
/// The list's width: 1.0.16's `MinWidth="320" MaxWidth="520"`.
const LIST_MIN_W: f32 = 320.0;
const LIST_MAX_W: f32 = 520.0;
/// A row of the list: 12 px type between 5 px of air, and 2 px between rows; its title line.
const ROW_H: f32 = 30.0;
const ROW_GAP: f32 = 2.0;
const TITLE_H: f32 = 20.0;
/// The air inside a row, and between its two texts.
const ROW_PAD: f32 = 10.0;
const ROW_SPREAD: f32 = 16.0;

/// The tab a job's command opens, by its place in [`crate::page::TABS`].
pub fn tab_index(command: &str) -> Option<usize> {
    Some(match command {
        "TabTree" => crate::page::TREE_TAB,
        "TabFiles" => crate::page::FILES_TAB,
        "TabAdvisor" => crate::page::ADVISOR_TAB,
        "TabCleaners" => crate::page::CLEANERS_TAB,
        "TabSearch" => crate::page::SEARCH_TAB,
        _ => return None,
    })
}

/// What a key did to the open list.
#[derive(Debug, PartialEq)]
pub enum Key {
    /// Not the list's.
    Unused,
    /// The list was closed (Escape).
    Closed,
    /// The highlight moved.
    Moved,
    /// The row was chosen: open this tab.
    Go(usize),
}

#[derive(Default)]
pub struct Activity {
    tracker: Tracker,
    /// The list is open under the pill.
    pub open: bool,
    /// Where the pill was drawn last (empty when it is not shown).
    pub pill: Rect,
    /// The list's card as last placed, and each row where it was drawn.
    card: Option<Flyout>,
    rows: Vec<Rect>,
    /// The row the keyboard is on.
    pub cursor: Option<usize>,
}

impl Activity {
    /// The jobs running at `now`, as the state says: true when what the pill shows changed.
    pub fn poll(&mut self, running: &Running, now: Instant) -> bool {
        let changed = self.tracker.poll(jobs(running), now);
        if self.tracker.listed().is_empty() {
            // the list goes with the last job (1.0.16 hides its flyout)
            self.close();
        } else if changed {
            self.cursor = self.cursor.filter(|&c| c < self.tracker.listed().len());
        }
        changed
    }

    /// The jobs the pill lists, the one the user waits on most first.
    #[cfg(test)]
    pub fn listed(&self) -> &[Job] {
        self.tracker.listed()
    }

    /// When a job running now is old enough to be listed (the window wakes then).
    pub fn next_due(&self) -> Option<Instant> {
        self.tracker.next_due()
    }

    /// The pill is shown: something is listed.
    pub fn shown(&self) -> bool {
        !self.tracker.listed().is_empty()
    }

    pub fn close(&mut self) {
        self.open = false;
        self.card = None;
        self.rows.clear();
        self.cursor = None;
    }

    /// The pill was pressed: the list opens, or closes.
    pub fn toggle(&mut self) {
        if self.open {
            self.close();
        } else if self.shown() {
            self.open = true;
        }
    }

    /// The pill's place beside the tab row: right of the tabs (`tabs_right`) and left of the filter
    /// box (`filter`), 260 wide as 1.0.16's, narrower in a narrow window. None with no room.
    pub fn pill_rect(filter: Rect, tabs_right: f32) -> Option<Rect> {
        let right = filter.x - GAP;
        let w = PILL_W.min(right - tabs_right - GAP);
        (w >= PILL_MIN_W).then(|| Rect::new(right - w, filter.cy() - PILL_H / 2.0, w, PILL_H))
    }

    /// Draws the pill in `r` (the lit chip's wash, a spinner, the first job, how many more) and
    /// remembers where it is. `hovered` and `pressed` are the pointer's.
    #[allow(clippy::too_many_arguments)] // drawing call: a place, a look and the pointer
    pub fn paint_pill(&mut self, p: &mut Painter, pal: &Palette, ink: &Ink, high_contrast: bool, r: Rect, hovered: bool, pressed: bool, now: Instant) {
        let (line, more) = summary(self.tracker.listed());
        if line.is_empty() {
            self.pill = Rect::default();
            return;
        }
        self.pill = r;
        let (fill, edge) = if high_contrast { (pal.field, pal.text) } else { (ink.wash, ink.wash) };
        let fill = if pressed { mix(fill, pal.text, 0.12) } else if hovered || self.open { mix(fill, pal.text, 0.06) } else { fill };
        p.frame(r, 6.0, fill, edge);
        let cy = r.cy();
        static ZERO: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        let phase = crate::theme_style::Style::current().moves().then(|| {
            let ms = now.saturating_duration_since(*ZERO.get_or_init(Instant::now)).as_millis();
            ((ms % 1000) as f32 / 1000.0, (ms % 1600) as f32 / 1600.0)
        });
        mdshared_ui::slider::draw_spinner_at(p, pal, r.x + ROW_PAD + 7.0, cy, 6.5, phase);
        let mut right = r.right() - ROW_PAD;
        if !more.is_empty() {
            right -= p.theme_text_right(Face::Semibold, 12.0, right, cy, &more, pal.text) + 8.0;
        }
        // too narrow for the job's words: the spinner and the count, and the list says the rest
        if r.w >= PILL_TEXT_W {
            let x = r.x + ROW_PAD + 14.0 + 8.0;
            p.theme_text(Face::Ui, 12.0, x, cy, &line, pal.text, (right - x).max(0.0));
        }
    }

    /// The list under the pill, drawn over everything else: a card with "Running now" and a row
    /// for each job, the job's words at the left and its tab at the right. `hovered` is the row
    /// under the pointer.
    pub fn paint_list(&mut self, p: &mut Painter, pal: &Palette, high_contrast: bool, window: Rect, hovered: Option<usize>) {
        if !self.open || self.tracker.listed().is_empty() || self.pill.w <= 0.0 {
            self.card = None;
            self.rows.clear();
            return;
        }
        let listed = self.tracker.listed();
        // wide enough for the longest row, in 1.0.16's bounds
        let tab_w = |p: &mut Painter, j: &Job| p.theme_measure(Face::Ui, 12.0, &tab_text(j));
        let want = listed.iter().map(|j| 2.0 * ROW_PAD + p.theme_measure(Face::Ui, 12.0, &j.what) + ROW_SPREAD + tab_w(p, j)).fold(0.0, f32::max);
        let w = want.clamp(LIST_MIN_W, LIST_MAX_W);
        let h = TITLE_H + listed.len() as f32 * ROW_H + listed.len().saturating_sub(1) as f32 * ROW_GAP;
        let mut card = Flyout::new(self.pill, (w, h)).side(Side::Below).align(RootAlign::Right);
        card.place_in(window);
        let inner = card.content_rect();
        self.rows.clear();
        use crate::theme_style::{self, Style};
        use mdshared_ui::anim::Id;
        theme_style::panel(p, card.rect().inset(-24.0), Id::new("Activity panel"), |p| {
            theme_style::card(p, pal, card.rect(), 8.0, pal.popup, pal.popup_line);
            p.theme_text(Face::Ui, 12.0, inner.x + ROW_PAD, inner.y + TITLE_H / 2.0 - 2.0, "Running now", pal.faint, inner.w - 2.0 * ROW_PAD);
            let mut y = inner.y + TITLE_H;
            for (i, j) in listed.iter().enumerate() {
                let row = Rect::new(inner.x, y, inner.w, ROW_H);
                let selected = self.cursor == Some(i);
                Style::current().table_row(p, pal, row, Id::new(("Activity row", j.key)),
                    mdshared_ui::table::RowState { selected, hovered: hovered == Some(i), pressed: false, high_contrast });
                let (primary, secondary) = if high_contrast && selected { (pal.on_accent, pal.on_accent) } else { (pal.text, pal.faint) };
                let tab = tab_text(j);
                let tab_w = p.theme_text_right(Face::Ui, 12.0, row.right() - ROW_PAD, row.cy(), &tab, secondary);
                p.theme_text(Face::Ui, 12.0, row.x + ROW_PAD, row.cy(), &j.what, primary, (row.w - 2.0 * ROW_PAD - ROW_SPREAD - tab_w).max(0.0));
                self.rows.push(row);
                y += ROW_H + ROW_GAP;
            }
        });
        self.card = Some(card);
    }

    /// Where the list is, for the menus' under-copy and the map's layer (empty when it is closed).
    pub fn bounds(&self) -> Option<Rect> {
        self.card.map(|c| c.rect())
    }

    /// The list's painted rectangle, including the toolkit popup shadow (14 px, 3 px down).
    pub fn list_damage(&self) -> Option<Rect> {
        self.bounds().map(|r| Rect::new(r.x - 14.0, r.y - 11.0, r.w + 28.0, r.h + 28.0))
    }

    /// The row under `(x, y)` in the list as last drawn.
    pub fn row_at(&self, x: f32, y: f32) -> Option<usize> {
        self.rows.iter().position(|r| r.contains(x, y))
    }

    /// The list's card holds `(x, y)`.
    pub fn card_holds(&self, x: f32, y: f32) -> bool {
        self.card.is_some_and(|c| c.contains(x, y))
    }

    /// A press at `(x, y)` while the list is open: on its card, on the pill (which closes it on
    /// its release), or away from both, which closes it.
    pub fn press_outcome(&self, x: f32, y: f32) -> Outcome {
        match &self.card {
            Some(card) => card.pointer_down(x, y),
            None => Outcome::Outside,
        }
    }

    /// The tab command of row `i` of the list.
    pub fn tab_of(&self, i: usize) -> Option<usize> {
        self.tracker.listed().get(i).and_then(|j| tab_index(j.tab))
    }

    /// A key while the list is open: Escape closes it, Up and Down move the highlight, Enter
    /// and Space choose the row.
    pub fn key(&mut self, name: &mdshared_ui::keys::KeyName) -> Key {
        use mdshared_ui::keys::KeyName;
        if !self.open {
            return Key::Unused;
        }
        let n = self.tracker.listed().len();
        match name {
            KeyName::Escape => {
                self.close();
                Key::Closed
            }
            KeyName::Down if n > 0 => {
                self.cursor = Some(self.cursor.map_or(0, |c| (c + 1).min(n - 1)));
                Key::Moved
            }
            KeyName::Up if n > 0 => {
                self.cursor = Some(self.cursor.map_or(n - 1, |c| c.saturating_sub(1)));
                Key::Moved
            }
            KeyName::Enter | KeyName::Space => match self.cursor.and_then(|c| self.tab_of(c)) {
                Some(tab) => {
                    self.close();
                    Key::Go(tab)
                }
                None => Key::Unused,
            },
            _ => Key::Unused,
        }
    }
}

/// A row's tab, as 1.0.16 writes it: the name and an arrow.
pub fn tab_text(j: &Job) -> String {
    format!("{}  \u{203a}", tab_name(j.tab))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn clean_up() -> Running {
        Running { cleanup: Some("TabCleaners"), check: true, ..Running::default() }
    }

    #[test]
    fn a_job_older_than_four_tenths_of_a_second_is_listed_with_its_tab() {
        let t0 = Instant::now();
        let mut a = Activity::default();
        let scan = Running { scan: Some("Games".into()), ..Running::default() };
        assert!(!a.poll(&scan, t0) && !a.shown(), "a job that has just begun is not listed");
        assert_eq!(a.next_due(), Some(t0 + Duration::from_millis(400)));
        assert!(a.poll(&scan, t0 + Duration::from_millis(400)) && a.shown());
        assert_eq!(a.listed()[0].what, "Scanning Games");
        assert_eq!(a.tab_of(0), Some(crate::page::TREE_TAB));
        // the scan ends: nothing is listed
        assert!(a.poll(&Running::default(), t0 + Duration::from_secs(1)));
        assert!(!a.shown());
    }

    #[test]
    fn every_job_opens_a_tab_that_exists() {
        for (cmd, tab) in [("TabTree", 0), ("TabFiles", 1), ("TabAdvisor", 2), ("TabCleaners", 3), ("TabSearch", 4)] {
            assert_eq!(tab_index(cmd), Some(tab));
            assert_eq!(crate::page::TABS[tab], tab_name(cmd));
        }
        assert_eq!(tab_index("TabAbout"), None);
        let every = Running {
            scan: Some("x".into()),
            filtering: true,
            sorting: true,
            names: true,
            drives: vec!["data".into()],
            cleaners_read: true,
            fetch: true,
            preview: true,
            check: true,
            ai: true,
            dupes: true,
            cleanup: Some("TabAdvisor"),
        };
        assert!(jobs(&every).iter().all(|j| tab_index(j.tab).is_some()));
    }

    #[test]
    fn the_list_opens_on_the_pill_closes_on_escape_and_goes_with_the_last_job() {
        let t0 = Instant::now();
        let mut a = Activity::default();
        a.toggle();
        assert!(!a.open, "nothing to list: nothing opens");
        assert!(a.poll(&clean_up(), t0));
        a.toggle();
        assert!(a.open);
        a.toggle();
        assert!(!a.open);
        a.toggle();
        assert_eq!(a.key(&mdshared_ui::keys::KeyName::Escape), Key::Closed);
        assert!(!a.open);
        // the list goes when the last job does
        a.toggle();
        assert!(a.open);
        a.poll(&Running::default(), t0 + Duration::from_secs(1));
        assert!(!a.open && !a.shown());
    }

    #[test]
    fn the_keys_move_in_the_list_and_enter_opens_the_row_tab() {
        use mdshared_ui::keys::KeyName;
        let mut a = Activity::default();
        let t0 = Instant::now();
        a.poll(&clean_up(), t0);
        a.poll(&clean_up(), t0 + Duration::from_millis(400));
        assert_eq!(a.listed().len(), 2);
        assert_eq!(a.key(&KeyName::Down), Key::Unused, "closed: not the list's");
        a.toggle();
        assert_eq!(a.key(&KeyName::Enter), Key::Unused, "no row chosen yet");
        assert_eq!(a.key(&KeyName::Down), Key::Moved);
        assert_eq!(a.cursor, Some(0));
        assert_eq!(a.key(&KeyName::Down), Key::Moved);
        assert_eq!(a.key(&KeyName::Down), Key::Moved);
        assert_eq!(a.cursor, Some(1), "the last row is the end");
        assert_eq!(a.key(&KeyName::Up), Key::Moved);
        // the clean-up's tab is Cleaners, the check's the Advisor
        assert_eq!(a.key(&KeyName::Enter), Key::Go(crate::page::CLEANERS_TAB));
        assert!(!a.open);
    }

    #[test]
    fn the_pill_fits_between_the_tabs_and_the_filter_box() {
        let filter = Rect::new(900.0, 100.0, 340.0, 32.0);
        let r = Activity::pill_rect(filter, 600.0).unwrap();
        assert_eq!((r.w, r.h), (PILL_W, PILL_H));
        assert_eq!(r.right(), filter.x - GAP);
        assert_eq!(r.cy(), filter.cy());
        // a narrower room: the pill gives way, down to its least
        let r = Activity::pill_rect(filter, 700.0).unwrap();
        assert!(r.w < PILL_W && r.w >= PILL_MIN_W && r.x >= 700.0 + GAP - 0.01);
        // the window's least width: the spinner and the count still fit between tabs and box
        let r = Activity::pill_rect(Rect::new(540.0, 100.0, 340.0, 32.0), 466.0).unwrap();
        assert!(r.w >= PILL_MIN_W && r.w < PILL_TEXT_W && r.x >= 466.0 + GAP - 0.01, "{r:?}");
        assert!(Activity::pill_rect(filter, 860.0).is_none(), "no room at all: none");
    }
}
