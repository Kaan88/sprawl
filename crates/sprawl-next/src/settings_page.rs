//! The Settings page, form A of the port's mockup (`docs/mockups/port-mdshared-2026-12-09`,
//! `set-new`): a page of the window with the nine sections in a rail, the open section's groups
//! under it, and every group a card, in two columns when the window is wide. Find a setting
//! jumps to a setting; Save and Cancel are kept, because Sprawl holds a draft where the
//! toolkit's form applies at once ([`crate::settings_data::Draft`]).
//!
//! The model is plain state: [`SettingsPage`] holds the draft and the forms; `draw` paints from
//! it and the event methods change it, as the toolkit's docs/PORTING.md asks. What the host must
//! do, it is told through [`Outcome`]: close the page, apply the saved settings, open a folder,
//! close the window. Nothing here writes a file except Save, through the draft's store.
//!
//! Fit. All of a section's groups are drawn when they fit the room under the header, in one
//! column or two. When they do not (a small window), one group is drawn, the one picked in the
//! rail, which then lists the section's groups under it; a group too tall for the window
//! scrolls inside its card list as the toolkit's form does.
//!
//! One source of values. The forms are kept between frames (the whole section's, a group's,
//! the Theme page's four), and each holds its rows' values. The draft is what they show: a
//! change made in one form counts as an edit of the draft, and a form that has not taken the
//! edits since it was last shown takes the draft's values before it is drawn again.
//!
//! Events. On the Theme page several forms are drawn at once: the pointer goes to the form it
//! is over (or the one with a dropdown open, or the one a press went to until its release), the
//! keyboard to the one last pressed.

use crate::theme_style::DrawTheme;
use std::collections::HashMap;

use crate::theme_style::button::{self, Kind};
use crate::theme_style::field::{self, FramedField};
use mdshared_ui::gfx::{Face, Painter, Rect, Rgb};
use mdshared_ui::glyph;
use std::time::Instant;

use mdshared_ui::gfx::Gfx;
use mdshared_ui::host::{Button, Cx, Event};
use mdshared_ui::keys::{KeyName, Mods};
use mdshared_ui::press::Armed;
use mdshared_ui::settings::{ControlPress, Form, Outcome as FormOutcome, Slot as CtlSlot, Value};
use mdshared_ui::textfield::{FieldInput, FieldOutcome};
use mdshared_ui::theme::Palette;
use sprawl_shell::prefs::Sec;
use sprawl_shell::reg_backups::{self, Answer, Offer};
use sprawl_shell::wizard_logic::SettingsHit;

use crate::look::{self, Ink};
use crate::settings_ai::Action as AiAction;
use crate::settings_data::{self, Draft, Env, Store, MODE_KEY};
use crate::settings_rows::{self, Act, Built, Slot};
use crate::settings_theme::{self, ThemeHit, ThemeUi};

#[cfg(test)]
#[path = "settings_page_ai_tests.rs"]
mod ai_tests;

/// The rail's width, and the room beside the groups.
pub const RAIL_W: f32 = 262.0;
pub const PAD: f32 = 28.0;
/// The header over the groups, and the bar under them.
pub const HEAD_H: f32 = 68.0;
pub const FOOT_H: f32 = 60.0;
/// The most lines the bar's note takes.
pub const FOOT_LINES: usize = 3;
const ROW_H: f32 = 32.0;
const SUB_H: f32 = 27.0;
const GAP: f32 = 2.0;
/// The timer of a text selection that scrolls at the edge of its field.
pub const SCROLL: &str = "settings-text-scroll";
/// The timer of the Find box (its held keys and menu).
pub const FIND_TIMER: &str = "settings-find";

/// What the bar says after Clear recent searches now.
pub const RECENT_CLEARED: &str = "Recent searches cleared. Pinned searches stay.";
/// What the bar says after Restore preference defaults (1.0.16's words, in this page's voice),
/// and the sentence added when Sprawl is not elevated.
pub const RESTORED: &str = "Preference defaults are staged. Press Save to keep them, or Cancel to discard them.";
pub const RESTORED_ADMIN: &str = " Administrator permissions are unchanged unless Sprawl runs as administrator.";

/// What the toolkit's shaped text selection needs of the window: its fonts, the time, the scale.
struct Shaped<'a> {
    gfx: &'a mut Gfx,
    now: Instant,
    scale: f32,
}

/// What the host must do after an event.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Nothing changed.
    None,
    /// Draw again.
    Redraw,
    /// The page was left (Back, or Cancel): the draft is thrown away.
    Closed,
    /// Save wrote these settings: apply them (the map's strength, the light or dark, ...).
    Saved(Vec<&'static str>),
    /// The light or dark pick changed in the draft (an index of `prefs::THEME_CHOICES`): the
    /// page shows it at once, and the host can show it on the whole window.
    Mode(usize),
    /// Open the settings' folder (Roaming) or the history's (Local).
    Open(Act),
    AiData(crate::settings_ai_data::Action),
    /// Copy theme: put this line on the clipboard (the window does, then [`SettingsPage::say`]s).
    CopyTheme(String),
    /// Put the Claude Code setup command on the clipboard.
    CopyMcpSetup,
    /// Paste theme: the window reads the clipboard and gives its text to
    /// [`SettingsPage::paste_theme`] (None: it had none).
    PasteTheme,
    /// The Windows colour dialog is wanted, starting at this colour (`0xRRGGBB`): the window
    /// shows it and gives the colour to [`SettingsPage::set_accent_colour`] if one was chosen.
    PickColour(u32),
    BrowseUninstaller,
    /// Put back was pressed on registry backup `i` of the page's list: the window says what
    /// else runs ([`reg_backups::refusal`]) to [`SettingsPage::ask_put_back`], which asks the
    /// question or says why not.
    AskPutBack(usize),
    /// The question was answered Put back, on its button as drawn: the window puts this backup
    /// back ([`reg_backups::put_back`], with what runs now) and gives the answer to
    /// [`SettingsPage::put_back_answered`].
    PutBack(Offer),
    /// Close the window: nothing is left unsaved that the user did not choose to leave.
    Quit,
    /// Discard the draft and close Settings before asking the window to quit.
    DiscardAndQuit,
    /// The Keep list's Add (of the typed path) or Remove (of the row's path): the window saves
    /// it at once and gives the page what it says and the list as it is now
    /// ([`SettingsPage::keep_done`]).
    Keep(crate::tabs::KeepEdit),
    /// Clear recent searches now: the window clears Search's recent searches at once (the
    /// pinned ones stay) and gives the page what it did ([`SettingsPage::recent_cleared`]).
    ClearRecent,
    /// A key the page does not use.
    Unused,
}

/// Where a press can land on the page itself (the forms answer for the rest).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Back,
    Section(usize),
    Sub(usize),
    Reset,
    Cancel,
    Save,
    Result(usize),
    Folder,
    /// The window is closing with changes not saved: save and close, close without them, stay.
    CloseSave,
    Discard,
    Stay,
    /// A preset's picture, or Copy theme, Paste theme, Back to Sprawl's own or the custom colour.
    Theme(ThemeHit),
    /// The Put back question's buttons: Put back, and No.
    AskYes,
    AskNo,
}

/// The question before a registry Put back, as 1.0.16 asks it (`ask.rs`): a card over the page,
/// No the safe answer (the keyboard starts on it; Esc and Enter on it say no), and a press
/// outside the card does nothing.
#[derive(Clone, Debug)]
struct Asking {
    offer: Offer,
    /// The keyboard is on Put back.
    on_yes: bool,
    /// Which question this is: its buttons take a press only once this one was drawn.
    gen: u64,
    /// The rest of the click sequence that opened it (a double-click's second press) is
    /// swallowed, until a single click.
    swallow: bool,
}

/// Who has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Page,
    Find,
}

/// Which forms are on screen now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// All of the section's groups in one form.
    All,
    /// One group of the section, which was too much to show whole.
    One(usize),
    /// The Theme page's blocks: all of them (true), or one group at a time.
    Theme(bool),
}

/// What a draw laid out, for the events after it.
#[derive(Clone, Default)]
struct Geometry {
    area: Rect,
    back: Rect,
    find: Rect,
    rail: Vec<(Rect, Hit)>,
    /// How many section rows were drawn with a chevron (they promise sub-entries).
    chevrons: usize,
    reset: Rect,
    cancel: Rect,
    save: Rect,
    close_save: Rect,
    discard: Rect,
    stay: Rect,
    folder: Rect,
    results: Vec<Rect>,
    /// "No setting matches." was listed under the Find box.
    no_match: bool,
    body: Rect,
    /// The bar's note as last drawn: the lines drawn, and the lines it wrapped to.
    foot_lines: (usize, usize),
    /// The Put back question as drawn: its generation, its card and its buttons.
    ask_gen: Option<u64>,
    ask_card: Rect,
    ask_yes: Rect,
    ask_no: Rect,
}

/// A form's answer to an event, with what its rows stand for and which form it was.
struct Routed {
    o: FormOutcome,
    slots: Vec<Slot>,
    press: Option<ControlPress>,
    /// The Theme page's form, by its index there (None: the section's one form).
    which: Option<usize>,
}

pub struct SettingsPage {
    pub draft: Draft,
    navigation: crate::theme_style::Navigation<(usize, Option<usize>)>,
    sec: usize,
    pub(crate) group: usize,
    built: Vec<Option<Built>>,
    one: HashMap<(usize, usize), Built>,
    theme: Option<ThemeUi>,
    shown: Shown,
    pub find: FramedField,
    input: FieldInput,
    hits: Vec<SettingsHit>,
    pick: usize,
    focus: Focus,
    /// The line in the bar: what a button not wired yet is waiting for, what was saved, or why not.
    note: Option<(String, bool)>,
    alert_status: Option<String>,
    /// Windows' icon font can be drawn (the host asks its `Gfx`).
    pub icon_face: bool,
    pub high_contrast: bool,
    /// The system is dark: what Like Windows is.
    pub system_dark: bool,
    hover: Option<Hit>,
    armed: Armed<Hit>,
    geo: Geometry,
    /// Where the pointer was last, for the wheel and the cursor.
    pointer: (f32, f32),
    /// The page of a long list shown (the program folders, the drives): one for both, as in the
    /// WinUI front end, back to the first whenever another section or group is picked.
    list_page: usize,
    /// How many edits the draft has had: a form that took fewer takes the draft's values
    /// before it is shown.
    edits: u64,
    /// The setting Find went to, to put the keyboard on in the form the next frame shows.
    reveal: Option<&'static str>,
    /// The window is closing and the draft has changes: the bar asks what to do with them.
    closing: bool,
    /// The keys a Save made while the window was closing wrote: the window applies what they
    /// change before it goes (the recent searches of a history switched off).
    pub saved_on_close: Vec<&'static str>,
    /// Where the input method's window goes, as last drawn: by the box that has the keyboard.
    ime: Option<Rect>,
    /// A press went to a form and its release has not come: the form holds it (a slider's
    /// thumb, a text selection), and the pointer leaving the window does not move it.
    held: bool,
    /// The key being handled is a held key's repeat: it never presses Clear History.
    key_repeat: bool,
    /// A Keep list edit was just made: the rest of its click sequence (a double-click's second
    /// press) is swallowed, until a single click, so it can't press the row that moved under it.
    keep_swallow: bool,
    /// The Put back question, while it is open: nothing else on the page takes the pointer or
    /// the keys.
    asking: Option<Asking>,
    /// How many questions were asked, for each one's generation.
    asked: u64,
    pub(crate) ai_wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

/// The glyph of a section in Windows' icon font, and the toolkit's own when there is none.
fn icon_of(sec: Sec) -> (char, &'static str) {
    let code = sec.glyph().trim_start_matches("&#x").trim_end_matches(';');
    let c = u32::from_str_radix(code, 16).ok().and_then(char::from_u32).unwrap_or('\0');
    let stock = match sec {
        Sec::General => glyph::GEAR,
        Sec::Theme => glyph::SLIDERS,
        Sec::Scanning => glyph::DRIVE,
        Sec::Search => glyph::SEARCH,
        Sec::Map => glyph::TREEMAP,
        Sec::Cleaning => glyph::DELETE,
        Sec::History => glyph::CLOCK,
        Sec::Ai => glyph::SPARK,
        Sec::Data => glyph::BOX,
    };
    (c, stock)
}

/// A setting's name, as its row (or the Theme page's option) gives it, for the bar.
fn name_of(key: &str) -> &str {
    sprawl_shell::prefs::get(key).map(|p| p.label).or_else(|| sprawl_shell::theme_options::opt(key).map(|o| o.label)).unwrap_or(key)
}

/// Save is Ctrl+S alone: Ctrl+Shift+S is the window's shortcut that opens this page.
fn is_save_key(key: &KeyName, mods: Mods) -> bool {
    mods.ctrl && !mods.shift && !mods.alt && !mods.control && matches!(key, KeyName::Char('s' | 'S'))
}

impl SettingsPage {
    pub(crate) fn refresh_explorer_menu(&mut self, state: crate::settings_data::MenuRead) {
        if self.draft.env.explorer_busy || self.draft.env.explorer_unavailable {
            self.draft.take_explorer_snapshot(state, true);
            self.remake();
        }
    }
    /// The page for `settings`, opened on `sec` (an index of `Sec::ALL`). `env` is what the page
    /// shows that the settings file does not hold, `store` where Save writes. `settings` are
    /// what Save writes over: a [`settings_data::snapshot`] of the store.
    pub fn new(settings: sprawl_shell::settings::Settings, env: Env, store: Store, sec: usize) -> SettingsPage {
        let mut find = FramedField::new().with_icon(glyph::SEARCH).with_placeholder("Find a setting (Ctrl+F)").with_undo();
        find.set_escape_clears(true);
        SettingsPage {
            draft: Draft::new(settings, env, store),
            navigation: crate::theme_style::Navigation::new("Settings content"),
            sec: sec.min(Sec::ALL.len() - 1),
            group: 0,
            built: Sec::ALL.iter().map(|_| None).collect(),
            one: HashMap::new(),
            theme: None,
            shown: Shown::All,
            find,
            input: FieldInput::new().timer_name(FIND_TIMER),
            hits: Vec::new(),
            pick: 0,
            focus: Focus::Page,
            note: None,
            alert_status: None,
            icon_face: false,
            high_contrast: false,
            system_dark: true,
            hover: None,
            armed: Armed::new(),
            geo: Geometry::default(),
            pointer: (-1.0, -1.0),
            list_page: 0,
            edits: 0,
            reveal: None,
            closing: false,
            saved_on_close: Vec::new(),
            ime: None,
            held: false,
            key_repeat: false,
            keep_swallow: false,
            asking: None,
            asked: 0,
            ai_wake: None,
        }
    }

    /// The open section, an index of `Sec::ALL`.
    pub fn section(&self) -> usize {
        self.sec
    }

    /// The group picked in the rail (an index of the section's headings).
    pub fn group(&self) -> usize {
        self.group
    }

    /// Whether the groups are drawn all at once (the window had room), as of the last draw.
    pub fn shows_all(&self) -> bool {
        self.one_group().is_none()
    }

    /// The group shown alone, when the window shows one at a time (a section's, or the Theme
    /// page's: 0 is the preview and the presets), as of the last draw.
    fn one_group(&self) -> Option<usize> {
        match self.shown {
            Shown::One(g) => Some(g),
            Shown::Theme(false) => Some(self.group.min(settings_theme::GROUP_NAMES.len() - 1)),
            _ => None,
        }
    }

    /// The line in the bar, and whether it is an error.
    pub fn note(&self) -> Option<(&str, bool)> {
        self.note.as_ref().map(|(t, e)| (t.as_str(), *e))
    }

    /// The settings found for what the box holds.
    pub fn hits(&self) -> &[SettingsHit] {
        &self.hits
    }

    /// Whether the bar asks what to do with the changes before the window closes.
    pub fn closing(&self) -> bool {
        self.closing
    }

    /// Where the input method's window goes, as last drawn: by the text box that has the
    /// keyboard (the Find box, or a text row), none while a menu is open or no box has it.
    pub fn ime_rect(&self) -> Option<Rect> {
        self.ime
    }

    /// The light or dark the page is in: the draft's pick, Like Windows being the system's.
    pub fn dark(&self) -> bool {
        match self.draft.index(MODE_KEY) {
            1 => false,
            2 => true,
            _ => self.system_dark,
        }
    }

    /// The palette the page is drawn with.
    pub fn palette(&self) -> Palette {
        self.colors().0
    }

    /// The palette and Ink the page is drawn with: the draft's picks, shown at once.
    pub fn colors(&self) -> (Palette, look::Ink) {
        look::colors_in(self.draft.picks(), self.dark(), self.high_contrast)
    }

    /// Says something under the bar (an answer to Open), in the quiet or the warning ink.
    pub fn say(&mut self, text: &str, bad: bool) {
        self.note = Some((text.to_string(), bad));
    }

    pub fn ai_data_done(&mut self, result: Result<String, String>, log: String, labels: Option<String>) {
        self.draft.env.log = log;
        if let Some(labels) = labels { self.draft.env.labels = labels; }
        match result {
            Ok(text) => self.say(&text, false),
            Err(why) => self.say(&why, true),
        }
        self.remake();
    }

    /// The window's answer to a Keep list edit ([`Outcome::Keep`]): what it says (`changed`:
    /// the edit was made and saved; else it is said as a problem), and the Keep list as it is
    /// now (None: it couldn't be read). The rows are made again (the typed path goes with them).
    pub fn keep_done(&mut self, said: &str, changed: bool, kept: Option<Vec<String>>) {
        self.draft.env.kept = kept;
        let n = self.draft.env.kept.as_ref().map_or(0, Vec::len);
        let (_, pages) = sprawl_shell::wizard_logic::page_range(n, self.list_page);
        self.list_page = self.list_page.min(pages.saturating_sub(1));
        self.note = Some((said.to_string(), !changed));
        // the rows moved: the rest of the double-click that made the edit is not a press on
        // the row now under it (the next Keep's Remove)
        self.keep_swallow = true;
        self.remake();
    }

    /// The window's answer to Clear recent searches now ([`Outcome::ClearRecent`]): how many
    /// recent searches are kept now, or why they could not be cleared.
    pub fn recent_cleared(&mut self, done: Result<usize, String>) {
        match done {
            Ok(n) => {
                self.draft.env.recent = Some(n);
                self.note = Some((RECENT_CLEARED.into(), false));
            }
            Err(why) => self.note = Some((why, true)),
        }
        self.remake();
        self.reveal = Some("recentSearches");
    }

    /// Opens section `sec`, with its first group.
    pub fn open(&mut self, sec: usize) {
        // the Put back question stays over the section it was asked on (the window's shortcut
        // to Treemap comes here too)
        if self.asking.is_some() {
            return;
        }
        self.disarm();
        self.sec = sec.min(Sec::ALL.len() - 1);
        if self.section_of() == Sec::Ai { self.refresh_ai_offline(); }
        self.group = 0;
        self.first_page();
        self.close_find();
    }

    /// Picks group `g` of the open section (the rail's second level).
    pub fn pick_group(&mut self, g: usize) {
        self.disarm();
        self.group = g;
        self.first_page();
        if let Some(id) = self.built_all().and_then(|b| b.first.get(g).copied()) {
            if let Some(b) = self.built[self.sec].as_mut() {
                b.form.focus_row(id);
            }
        }
    }

    /// A long list's first page: the forms made for another page are made again (a form keeps
    /// the page it was made with).
    fn first_page(&mut self) {
        if self.list_page != 0 {
            self.list_page = 0;
            self.remake();
        }
    }

    /// The fixed drives came (they are read after the window's first frame): the forms that
    /// list them, Search's, are made again, and no other.
    pub fn set_drives(&mut self, drives: Vec<(String, String)>) {
        if self.draft.env.drives != drives {
            self.draft.set_drives(drives);
            let search = Sec::ALL.iter().position(|s| *s == Sec::Search).unwrap_or(0);
            self.built[search] = None;
            self.one.retain(|(sec, _), _| *sec != search);
        }
    }

    pub(crate) fn section_of(&self) -> Sec {
        Sec::ALL[self.sec]
    }

    fn is_theme(&self) -> bool {
        self.section_of() == Sec::Theme
    }

    fn built_all(&mut self) -> Option<&Built> {
        self.ensure(self.sec, None);
        self.built[self.sec].as_ref()
    }

    /// Makes the form of section `sec` (or of one group of it) when it has none yet.
    fn ensure(&mut self, sec: usize, only: Option<usize>) {
        let edits = self.edits;
        if Sec::ALL[sec] == Sec::Ai {
            if let Err(why) = self.draft.ai.load_codex_cache(self.ai_wake.clone()) {
                self.say(why, true);
            }
        }
        if Sec::ALL[sec] == Sec::Theme {
            if self.theme.is_none() {
                let mut t = ThemeUi::new(&self.draft);
                t.sync(&self.draft, edits);
                self.theme = Some(t);
            }
            return;
        }
        // History on disk is counted, on a worker, when its section is first made
        if Sec::ALL[sec] == Sec::History {
            self.draft.history.count_if_needed();
        }
        let make = |d: &Draft, page: usize| {
            let mut b = settings_rows::build(d, Sec::ALL[sec], only, page);
            b.refresh(d, true);
            if Sec::ALL[sec] == Sec::History {
                if let Some(status) = self.alert_status.as_deref() {
                    b.set_alert_status(status);
                }
            }
            b.synced = edits;
            b
        };
        match only {
            None => {
                if self.built[sec].is_none() {
                    self.built[sec] = Some(make(&self.draft, self.list_page));
                }
            }
            Some(g) => {
                if !self.one.contains_key(&(sec, g)) {
                    let b = make(&self.draft, self.list_page);
                    self.one.insert((sec, g), b);
                }
            }
        }
    }

    /// Clear History's first press is forgotten (another press, another section or group), as
    /// 1.0.16 forgets it.
    fn disarm(&mut self) {
        if self.draft.history.disk.disarm() {
            self.remake();
        }
    }

    /// History on disk's worker is done: true when the page shows something new (the count, or
    /// what the clear said).
    pub fn history_poll(&mut self) -> bool {
        let changed = self.draft.history.disk.poll();
        if changed {
            self.remake();
        }
        changed
    }

    /// Another window may have saved alert switches since these forms were built.
    pub(crate) fn take_alert_status(&mut self, status: &str) {
        self.alert_status = Some(status.into());
        let history = crate::settings_host::section_index(Sec::History);
        if let Some(form) = self.built[history].as_mut() {
            form.set_alert_status(status);
        }
        for ((sec, _), form) in &mut self.one {
            if *sec == history {
                form.set_alert_status(status);
            }
        }
    }

    pub(crate) fn ai_poll(&mut self) {
        let note = self.draft.ai.poll();
        let cache = self.draft.ai.poll_codex_cache();
        if matches!(cache, Some(false)) { self.say("Couldn't read the Codex model list.", true); }
        if let Some(fresh) = self.draft.ai.poll_offline() {
            if let Some(fresh) = fresh {
                self.draft.take_ai_offline(&fresh);
            } else {
                self.draft.ai_saved_offline = true;
                self.say("Couldn't read Work offline. Try reopening Settings.", true);
            }
            self.edits += 1;
            self.refresh_shown();
        }
        if note.is_some() || cache == Some(true) {
            if let Some(note) = note { self.note = Some(note); }
            self.update_ai_rows();
        }
    }

    fn update_ai_rows(&mut self) {
        let sec = crate::settings_host::section_index(Sec::Ai);
        let draft = &self.draft;
        let update = |old: &mut Built| {
            let mut fresh = settings_rows::build(draft, Sec::Ai, old.only, self.list_page);
            std::mem::swap(old, &mut fresh);
            old.keep_form(draft, fresh.form);
        };
        if let Some(built) = self.built[sec].as_mut() { update(built); }
        for ((section, _), built) in &mut self.one {
            if *section == sec { update(built); }
        }
    }

    fn carry_ai_text(&mut self, previous: Shown) {
        if self.section_of() != Sec::Ai || self.focus != Focus::Page { return; }
        let to_wide = match (previous, self.shown) {
            (Shown::One(0), Shown::All) => true,
            (Shown::All, Shown::One(0)) => false,
            _ => return,
        };
        let (Some(wide), Some(narrow)) = (self.built[self.sec].as_mut(), self.one.get_mut(&(self.sec, 0))) else { return; };
        let (old, new) = if to_wide { (narrow, wide) } else { (wide, narrow) };
        if Self::focused_ai_text(old) {
            let mut fresh = settings_rows::build(&self.draft, Sec::Ai, old.only, self.list_page);
            fresh.refresh(&self.draft, true);
            let form = std::mem::replace(&mut old.form, fresh.form);
            new.keep_form(&self.draft, form);
        }
    }

    fn focused_ai_text(rows: &Built) -> bool {
        use crate::settings_ai::Field;
        let focused = rows.form.focus_id().and_then(|id| rows.slot(id));
        matches!(focused, Some(Slot::Ai(Field::Address | Field::Name | Field::Key | Field::Model)))
    }

    fn remake_ai(&mut self) {
        let sec = crate::settings_host::section_index(Sec::Ai);
        self.built[sec] = None;
        self.one.retain(|(section, _), _| *section != sec);
    }

    /// The shown text field keeps its caret. Other layouts pick up the edit when shown.
    fn forget_other_ai_forms(&mut self) {
        let sec = self.sec;
        if self.shown == Shown::All {
            self.one.retain(|(section, _), _| *section != sec);
        } else {
            self.built[sec] = None;
            self.one.retain(|(section, group), _| *section != sec || self.shown == Shown::One(*group));
        }
    }

    pub(crate) fn saved_alert_settings(&mut self) {
        self.alert_status = None;
        self.remake();
    }

    pub(crate) fn refresh_community_status(&mut self, status: String) {
        if self.draft.env.community_status != status {
            for form in self.built.iter_mut().flatten().chain(self.one.values_mut()) {
                form.set_community_status(&status);
            }
            self.draft.env.community_status = status;
        }
    }

    pub(crate) fn take_community_fallback(&mut self, choice: Option<bool>) {
        self.draft.take_community_fallback(choice);
        let ai = crate::settings_host::section_index(Sec::Ai);
        self.built[ai] = None;
        self.one.retain(|(sec, _), _| *sec != ai);
    }

    pub(crate) fn take_keep_list(&mut self, kept: Vec<String>) {
        self.draft.env.kept = Some(kept);
        let cleaning = crate::settings_host::section_index(Sec::Cleaning);
        self.built[cleaning] = None;
        self.one.retain(|(sec, _), _| *sec != cleaning);
    }

    /// The forms were made from an older draft (a list changed, Cancel, Reset, Save): make them
    /// again.
    fn remake(&mut self) {
        self.built.iter_mut().for_each(|b| *b = None);
        self.one.clear();
        self.theme = None;
    }

    /// Brings the forms on screen to the draft's values when they have not taken its last edits
    /// (made in another form of the page: the whole section's and a group's hold their own).
    fn sync_shown(&mut self) {
        let (edits, sec) = (self.edits, self.sec);
        let d = &self.draft;
        match self.shown {
            Shown::All => {
                if let Some(b) = self.built[sec].as_mut().filter(|b| b.synced != edits) {
                    b.refresh(d, true);
                    b.synced = edits;
                }
            }
            Shown::One(g) => {
                if let Some(b) = self.one.get_mut(&(sec, g)).filter(|b| b.synced != edits) {
                    b.refresh(d, true);
                    b.synced = edits;
                }
            }
            Shown::Theme(_) => {
                if let Some(t) = self.theme.as_mut() {
                    t.sync(d, edits);
                }
            }
        }
    }

    // ---- layout ----------------------------------------------------------------------------

    fn lay(area: Rect) -> (Rect, Rect, Rect, Rect, Rect) {
        let rail = Rect::new(area.x, area.y, RAIL_W.min(area.w), area.h);
        let main = Rect::new(rail.right(), area.y, (area.w - rail.w).max(0.0), area.h);
        let head = Rect::new(main.x, main.y, main.w, HEAD_H);
        let foot = Rect::new(main.x, main.bottom() - FOOT_H, main.w, FOOT_H);
        let body = Rect::new(main.x + PAD, head.bottom(), (main.w - 2.0 * PAD).max(0.0), (foot.y - head.bottom()).max(0.0));
        (rail, head, body, foot, main)
    }

    /// Whether every row of `form`, laid out in `body`, ends inside it.
    fn fits(form: &Form, body: Rect) -> bool {
        (0..form.rows().len()).all(|i| form.rect_of_row(i).bottom() <= body.bottom() + 0.5)
    }

    // ---- drawing ---------------------------------------------------------------------------

    /// Draws the page in `area` (the window under its title row).
    #[cfg(test)]
    pub fn draw(&mut self, p: &mut Painter, area: Rect, caret_on: bool) {
        self.draw_animated(p, area, caret_on, None, |_| {});
    }

    pub(crate) fn theme_style(&self) -> crate::theme_style::Style {
        crate::theme_style::Style::from_picks(self.draft.picks(), self.high_contrast, mdshared_ui::platform::motion_reduced())
    }

    fn layout_content(&mut self, p: &mut Painter, pal: &Palette, body: Rect) {
        // the groups first, so that the header and the rail know what is shown
        let previous = self.shown;
        self.ensure(self.sec, None);
        let sec = self.sec;
        if self.is_theme() {
            let wide = self.theme.as_mut().is_some_and(|t| t.wide(p, pal, body));
            self.shown = Shown::Theme(wide);
        } else {
            self.shown = Shown::All;
            self.sync_shown();
            let all_fit = {
                let b = self.built[sec].as_mut().expect("built");
                b.layout(p, pal, body);
                Self::fits(&b.form, body)
            };
            if !all_fit {
                if self.section_of() == Sec::Ai && previous == Shown::All && self.focus == Focus::Page
                    && self.reveal.is_none() && self.built[sec].as_ref().is_some_and(Self::focused_ai_text) {
                    self.group = 0;
                }
                let g = self.group.min(self.built[sec].as_ref().map_or(0, |b| b.headings.len()).saturating_sub(1));
                self.ensure(sec, Some(g));
                self.shown = Shown::One(g);
            }
        }
        self.sync_shown();
        self.carry_ai_text(previous);
        if let Some(key) = self.reveal.take() {
            // a row shown fixed takes no keyboard: the bar says why it is fixed
            if let Some(why) = self.reveal_in_shown(key) {
                self.note = Some((format!("{}: {why}.", name_of(key)), false));
            }
        }
    }

    fn navigation_style(&mut self, mut theme: crate::theme_style::Style) -> crate::theme_style::Style {
        let menu_open = self.find_shown(|b| b.form.popup_open().then_some(())).is_some();
        if menu_open || matches!(self.section_of(), Sec::Data | Sec::History) {
            theme.motion = mdshared_ui::controls::surface::MotionStyle::None;
        }
        theme
    }

    fn navigation_rect(area: Rect, head: Rect, body: Rect) -> Rect {
        crate::within(Rect::new(head.x, head.y, head.w, body.bottom() - head.y), area)
    }

    pub(crate) fn draw_animated(&mut self, p: &mut Painter, area: Rect, caret_on: bool,
        anim: Option<&mut mdshared_ui::anim::Animator>, background: impl FnOnce(&mut Painter),
    ) {
        let (pal, ink) = self.colors();
        let theme = self.theme_style();
        let _theme = theme.scope();
        let _motion = crate::theme_style::motion_scope(anim);
        let (rail, head, body, foot, main) = Self::lay(area);
        self.geo = Geometry { area, body, ..Geometry::default() };
        self.layout_content(p, &pal, body);

        // the main side: the header, the groups, the bar
        let sec = self.sec;
        let section = Self::navigation_rect(area, head, body);
        // A root dropdown is drawn with its form, so its entrance needs the displayed
        // pixels before either the opaque fill or the host's Acrylic clear.
        self.each_shown(|b| b.prepare_dropdown(p));
        background(p);
        let navigation_theme = self.navigation_style(theme);
        if p.frost_key().is_none() { p.fill(area, pal.page); }
        let shown = (sec, self.one_group());
        let fade = self.navigation.begin_content(p, section, shown, navigation_theme);
        self.draw_head(p, &pal, &ink, head);
        match self.shown {
            Shown::All => self.built[sec].as_mut().expect("built").draw_animated(p, &pal, body, caret_on, mdshared_ui::anim::Id::new(("Settings", sec))),
            Shown::One(g) => self.one.get_mut(&(sec, g)).expect("one").draw_animated(p, &pal, body, caret_on, mdshared_ui::anim::Id::new(("Settings", sec, g))),
            Shown::Theme(_) => {
                let (icon_face, draft) = (self.icon_face, &self.draft);
                let theme_hit = |h: Option<Hit>| match h {
                    Some(Hit::Theme(t)) => Some(t),
                    _ => None,
                };
                let pointer = settings_theme::Pointer { hover: theme_hit(self.hover), pressed: theme_hit(self.armed.held().copied()) };
                if let Some(t) = self.theme.as_mut() {
                    t.draw(p, &pal, &ink, body, draft, self.group, icon_face, caret_on, pointer);
                }
            }
        }
        if let Some(fade) = fade { fade.finish(p); }
        self.draw_foot(p, &pal, foot, main);
        // the rail over its own ground, after the groups: its popups hang over them
        if p.frost_key().is_none() { p.fill(rail, pal.page); }
        p.fill(Rect::new(rail.right() - 1.0, rail.y, 1.0, rail.h), pal.line);
        self.draw_rail(p, &pal, &ink, rail, caret_on);
        self.draw_results(p, &pal, &ink);
        // the Find box's edit menu (right-click, Shift+F10) over everything
        crate::theme_style::field_menus(p, &pal, &mut self.input, area, mdshared_ui::anim::Id::new("Find settings edit menu"));
        // the Put back question over all of it
        self.draw_ask(p, &pal, area);
        self.ime = if self.asking.is_some() { None } else { self.ime_place() };
    }

    /// The Put back question: the page dimmed, and a card with its title, its question and its
    /// buttons, Put back and No, the keyboard's ring on the one it is on.
    fn draw_ask(&mut self, p: &mut Painter, pal: &Palette, area: Rect) {
        use mdshared_ui::overlay::{dialog_button_w, draw_dialog_card, DIALOG_FOOTER, DIALOG_PAD};
        let Some(a) = self.asking.as_ref() else { return };
        crate::theme_style::input_layer(area);
        p.fill_a(area, [0, 0, 0], if pal.dark { 0.45 } else { 0.28 });
        // 1.0.16's card: at least 380 wide, at most 560
        let cw = 520.0f32.min(area.w - 48.0).max(380.0f32.min(area.w));
        let inner = cw - 2.0 * DIALOG_PAD;
        let title_h = p.paragraph_height(Face::Semibold, 17.0, inner, reg_backups::QUESTION_TITLE);
        let text_h = p.paragraph_height(Face::Ui, 13.0, inner, &a.offer.question);
        let ch = DIALOG_PAD + title_h + 14.0 + text_h + DIALOG_PAD + DIALOG_FOOTER;
        let card = Rect::new((area.x + (area.w - cw) / 2.0).round(), (area.y + (area.h - ch) / 2.0).max(area.y).round(), cw.round(), ch.round());
        let footer = draw_dialog_card(p, pal, card);
        let x = card.x + DIALOG_PAD;
        let mut y = card.y + DIALOG_PAD;
        y += p.paragraph(Face::Semibold, 17.0, x, y, inner, reg_backups::QUESTION_TITLE, pal.text) + 14.0;
        p.paragraph(Face::Ui, 13.0, x, y, inner, &a.offer.question, pal.text);
        let by = footer.y + (footer.h - 32.0) / 2.0;
        let no_w = dialog_button_w(p, "No");
        let yes_w = dialog_button_w(p, reg_backups::PUT_BACK);
        let no = Rect::new(card.right() - DIALOG_PAD - no_w, by, no_w, 32.0);
        let yes = Rect::new(no.x - 8.0 - yes_w, by, yes_w, 32.0);
        for (r, label, kind, hit, focused) in [(yes, reg_backups::PUT_BACK, Kind::Primary, Hit::AskYes, a.on_yes), (no, "No", Kind::Secondary, Hit::AskNo, !a.on_yes)] {
            let look = button::Look { hovered: self.hover == Some(hit), pressed: self.armed.shows_pressed(&hit, self.hover.as_ref()), focused, high_contrast: self.high_contrast, ..button::Look::default() };
            button::draw_named(p, pal, r, label, kind, look, crate::theme_style::hit_id(&hit));
        }
        self.geo.ask_gen = Some(a.gen);
        self.geo.ask_card = card;
        self.geo.ask_yes = yes;
        self.geo.ask_no = no;
    }

    /// Where the input method's window goes now.
    fn ime_place(&mut self) -> Option<Rect> {
        match self.focus {
            Focus::Find => (!self.input.menu_open()).then(|| self.find.text_rect(self.geo.find)),
            Focus::Page => {
                let b = self.target(None).map(|(b, _)| b)?;
                if b.form.popup_open() {
                    return None;
                }
                let id = b.form.focused_text_id()?;
                let i = b.form.rows().iter().position(|r| r.id() == Some(id))?;
                Some(b.form.control_rect(i))
            }
        }
    }

    /// Puts the keyboard on setting `key` in the form on screen (Find went to it). A row shown
    /// fixed takes no keyboard (the toolkit's form refuses it): why it is fixed, then.
    fn reveal_in_shown(&mut self, key: &str) -> Option<String> {
        let focus = |b: &mut Built| {
            let id = b.id_of(key)?;
            if b.form.focus_row(id) { None } else { b.form.disabled_reason(id).map(str::to_string) }
        };
        match self.shown {
            Shown::All => self.built[self.sec].as_mut().and_then(focus),
            Shown::One(g) => self.one.get_mut(&(self.sec, g)).and_then(focus),
            Shown::Theme(_) => self.theme.as_mut().and_then(|t| t.reveal(key)),
        }
    }

    fn reset_label(&self) -> &'static str {
        // the Theme page's reset is its own: Sprawl's picks, Like Windows, no set of the user's own
        if self.is_theme() {
            return "Back to Sprawl's own";
        }
        if self.section_of() == Sec::Ai && self.shown == Shown::All {
            return "Reset offline and downloads…";
        }
        if matches!(self.shown, Shown::One(_)) { "Reset this group\u{2026}" } else { "Reset this section\u{2026}" }
    }

    fn draw_head(&mut self, p: &mut Painter, pal: &Palette, ink: &Ink, head: Rect) {
        let sec = self.section_of();
        let icon = Rect::new(head.x + PAD, head.y + 16.0, 38.0, 38.0);
        p.rbox(icon, 8.0, ink.row);
        let (code, stock) = icon_of(sec);
        if self.icon_face {
            p.system_icon(code, 18.0, icon, pal.text);
        } else {
            p.icon(stock, 18.0, icon.cx(), icon.cy(), pal.text);
        }
        let x = icon.right() + 12.0;
        // Reset sits at the right; the lines at the left may use the room up to it
        let label = self.reset_label();
        let reset = if sec == Sec::Data || (sec == Sec::Ai && self.shown == Shown::One(0)) {
            Rect::default()
        } else {
            let w = button::width(p, label, Kind::Secondary);
            Rect::new(head.right() - PAD - w, icon.y + 5.0, w, 28.0)
        };
        let right = if reset.w > 0.0 { reset.x - 14.0 } else { head.right() - PAD };
        let room = (right - x).max(0.0);
        p.theme_text(Face::Semibold, 20.0, x, icon.y + 11.0, sec.title(), pal.text, room);
        let n = settings_rows::count(sec);
        let counts = |groups: usize| format!("{groups} {} \u{b7} {n} {}", if groups == 1 { "group" } else { "groups" }, if n == 1 { "setting" } else { "settings" });
        let sub = match self.shown {
            Shown::One(g) => {
                let total = self.built[self.sec].as_ref().map_or(0, |b| b.headings.len());
                format!("Group {} of {total}. This window shows one at a time.", g + 1)
            }
            Shown::Theme(false) => {
                let g = self.one_group().unwrap_or(0);
                format!("Group {} of {}", g + 1, settings_theme::GROUP_NAMES.len())
            }
            Shown::Theme(true) => counts(settings_theme::GROUPS),
            Shown::All => format!("{}, all on this page", counts(self.built[self.sec].as_ref().map_or(0, |b| b.headings.len()))),
        };
        p.theme_text(Face::Ui, 12.0, x, icon.y + 30.0, &sub, pal.faint, room);
        if reset.w > 0.0 {
            self.geo.reset = reset;
            self.draw_button(p, pal, reset, label, Kind::Secondary, Hit::Reset, false);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_button(&self, p: &mut Painter, pal: &Palette, r: Rect, label: &str, kind: Kind, hit: Hit, disabled: bool) {
        let look = button::Look { hovered: self.hover == Some(hit), pressed: self.armed.shows_pressed(&hit, self.hover.as_ref()), disabled, high_contrast: self.high_contrast, ..button::Look::default() };
        button::draw_named(p, pal, r, label, kind, look, crate::theme_style::hit_id(&hit));
    }

    fn draw_foot(&mut self, p: &mut Painter, pal: &Palette, foot: Rect, main: Rect) {
        p.fill(Rect::new(foot.x, foot.y, foot.w, 1.0), pal.line);
        let _ = main;
        let y = foot.cy() - 16.0;
        let (left, right) = if self.closing {
            // the window is closing: what to do with the changes, and the question
            let stay = Rect::new(foot.x + PAD, y, 96.0, 32.0);
            let save_w = button::width(p, "Save and close", Kind::Primary).max(120.0);
            let close_save = Rect::new(foot.right() - PAD - save_w, y, save_w, 32.0);
            let discard_w = button::width(p, "Close without saving", Kind::Secondary);
            let discard = Rect::new(close_save.x - 8.0 - discard_w, y, discard_w, 32.0);
            self.geo.stay = stay;
            self.geo.close_save = close_save;
            self.geo.discard = discard;
            self.draw_button(p, pal, stay, "Stay", Kind::Secondary, Hit::Stay, false);
            self.draw_button(p, pal, discard, "Close without saving", Kind::Secondary, Hit::Discard, false);
            self.draw_button(p, pal, close_save, "Save and close", Kind::Primary, Hit::CloseSave, false);
            (stay, discard)
        } else {
            let cancel = Rect::new(foot.x + PAD, y, 96.0, 32.0);
            let save = Rect::new(foot.right() - PAD - 120.0, y, 120.0, 32.0);
            self.geo.cancel = cancel;
            self.geo.save = save;
            self.draw_button(p, pal, cancel, "Cancel", Kind::Secondary, Hit::Cancel, false);
            self.draw_button(p, pal, save, "Save", Kind::Primary, Hit::Save, false);
            (cancel, save)
        };
        let (long, bad) = match (&self.note, self.closing) {
            (_, true) => ("Sprawl is closing and some changes are not saved.".to_string(), true),
            (Some((t, bad)), _) => (t.clone(), *bad),
            (None, _) => ("Changes apply when you press Save.".to_string(), false),
        };
        // the line that fits: the short form of the standing one, or a note over two lines
        let room = (right.x - left.right() - 28.0).max(0.0);
        let text = if self.note.is_none() && !self.closing && p.theme_measure(Face::Ui, 12.0, &long) > room { "Changes apply when you press Save.".to_string() } else { long };
        let lines = crate::settings_theme::wrap(p, Face::Ui, 12.0, room, &text);
        let ink = if bad { pal.warn } else { pal.muted };
        // three lines at most (what a Put back says of the values it left can take three)
        let n = lines.len().min(FOOT_LINES);
        // what was drawn of the note, and all it wrapped to
        self.geo.foot_lines = (n, lines.len());
        for (i, line) in lines.iter().take(FOOT_LINES).enumerate() {
            let w = p.theme_measure(Face::Ui, 12.0, line).min(room);
            let y = foot.cy() + (i as f32 - (n as f32 - 1.0) / 2.0) * 16.0;
            p.theme_text(Face::Ui, 12.0, right.x - 14.0 - w, y, line, ink, room);
        }
    }

    fn draw_rail(&mut self, p: &mut Painter, pal: &Palette, ink: &Ink, rail: Rect, caret_on: bool) {
        let x = rail.x + 14.0;
        let w = rail.w - 28.0;
        // a short window gets a closer rail, so that the nine sections and the open one's groups
        // all show: rows of 28 and 24 px with no gap, the version line left out if it will not fit
        // the groups are listed only when the window shows one at a time: the same decision
        // this frame's layout made, so that the rail and the body never disagree
        let groups = if self.one_group().is_some() { self.group_names() } else { Vec::new() };
        let tall = 8.0 + 34.0 + 10.0 + field::HEIGHT + 12.0 + 9.0 * (ROW_H + GAP) + groups.len() as f32 * (SUB_H + GAP) + 52.0;
        let compact = tall > rail.h;
        let (row_h, sub_h, gap) = if compact { (28.0, 24.0, 0.0) } else { (ROW_H, SUB_H, GAP) };
        let back_h = if compact { 30.0 } else { 34.0 };
        // Back to Sprawl
        let back = Rect::new(x, rail.y + if compact { 4.0 } else { 8.0 }, 150.0, back_h);
        self.geo.back = back;
        let look = button::Look { hovered: self.hover == Some(Hit::Back), pressed: self.armed.shows_pressed(&Hit::Back, self.hover.as_ref()), high_contrast: self.high_contrast, ..button::Look::default() };
        button::draw_with_icon(p, pal, back, Some(glyph::BACK), "Back to Sprawl", Kind::Subtle, look);
        // Find a setting
        let find = Rect::new(x, back.bottom() + if compact { 6.0 } else { 10.0 }, w, field::HEIGHT);
        self.geo.find = find;
        let flook = field::Look { focused: self.focus == Focus::Find, hovered_clear: false, pressed_clear: false, high_contrast: self.high_contrast, ..field::Look::default() };
        field::draw(p, pal, find, &mut self.find, flook, caret_on && self.focus == Focus::Find);
        // the sections, the open one with its groups under it
        let mut y = find.bottom() + if compact { 6.0 } else { 12.0 };
        self.geo.rail.clear();
        for (i, sec) in Sec::ALL.iter().enumerate() {
            let row = Rect::new(rail.x + 14.0 - 4.0, y, w + 8.0, row_h);
            let open = i == self.sec;
            let alone = self.one_group();
            let id = mdshared_ui::anim::Id::new(("Settings section", i));
            let _area = crate::theme_style::motion_area(row.inset(-6.0), id);
            let shown = self.rail_face(p, pal, row, Hit::Section(i), id, open, ink.row);
            let mark = crate::theme_style::Style::current().amount(id.with("marker"), open && alone.is_none());
            if mark > 0.0 {
                p.rbox_a(Rect::new(shown.x, shown.y + 8.0, 3.0, shown.h - 16.0), 1.5, pal.accent, mark);
            }
            let (code, stock) = icon_of(*sec);
            let ic = Rect::new(shown.x + 10.0, shown.y, 16.0, shown.h);
            if self.icon_face {
                p.system_icon(code, 16.0, ic, pal.text);
            } else {
                p.icon(stock, 16.0, ic.cx(), ic.cy(), pal.text);
            }
            let face = if open && alone.is_some() { Face::Semibold } else { Face::Ui };
            p.theme_text(face, 13.5, ic.right() + 11.0, shown.cy(), sec.title(), pal.text, shown.w - 60.0);
            // the chevron promises sub-entries: only where opening the section would list some
            let listed = if *sec == Sec::Theme { settings_theme::GROUP_NAMES.len() } else { settings_data::groups(*sec).len() };
            if !open && alone.is_some() && listed > 1 {
                self.geo.chevrons += 1;
                p.icon(glyph::RIGHT, 10.0, shown.right() - 14.0, shown.cy(), pal.faint);
            }
            self.geo.rail.push((row, Hit::Section(i)));
            y = row.bottom() + gap;
            if open {
                for (g, name) in groups.iter().enumerate() {
                    let sub = Rect::new(row.x, y, row.w, sub_h);
                    let on = alone == Some(g);
                    let id = mdshared_ui::anim::Id::new(("Settings group", i, g));
                    let _area = crate::theme_style::motion_area(sub.inset(-6.0), id);
                    let shown = self.rail_face(p, pal, sub, Hit::Sub(g), id, on, pal.hover);
                    p.theme_text(Face::Ui, 12.5, shown.x + 37.0, shown.cy(), name, if on { ink.text0 } else { pal.muted }, shown.w - 44.0);
                    self.geo.rail.push((sub, Hit::Sub(g)));
                    y = sub.bottom() + gap;
                }
            }
        }
        // the version and the folder of the settings file, when there is room under the rows
        let foot = Rect::new(x, rail.bottom() - 52.0, w, 40.0);
        if foot.y < y {
            self.geo.folder = Rect::default();
            return;
        }
        p.theme_text(Face::Ui, 12.0, foot.x, foot.y + 8.0, &format!("Sprawl {}", env!("CARGO_PKG_VERSION")), pal.faint, w);
        p.theme_text(Face::Ui, 12.0, foot.x, foot.y + 28.0, "Settings file:", pal.faint, w);
        let lead = p.theme_measure(Face::Ui, 12.0, "Settings file: ");
        let link = Rect::new(foot.x + lead, foot.y + 18.0, (w - lead).max(0.0), 20.0);
        self.geo.folder = link;
        let hot = self.hover == Some(Hit::Folder);
        p.theme_text(Face::Ui, 12.0, link.x, foot.y + 28.0, "open its folder", if hot { pal.text } else { ink.accent_text }, link.w);
    }

    fn rail_face(&self, p: &mut Painter, pal: &Palette, row: Rect, hit: Hit, id: mdshared_ui::anim::Id, selected: bool, fill: Rgb) -> Rect {
        let style = crate::theme_style::Style::current();
        let selected = style.amount(id.with("selected"), selected);
        let hovered = self.hover == Some(hit);
        let pressed = self.armed.shows_pressed(&hit, self.hover.as_ref());
        let radius = style.control_radius(6.0);
        if self.high_contrast {
            if selected > 0.0 || hovered { p.rbox(row, radius, if pressed { pal.press } else if hovered { pal.hover } else { fill }); }
            crate::theme_style::button_face(p, id, row, row);
            return row;
        }
        let pose = style.pose(id, hovered, pressed, false).unwrap_or_default();
        if selected > 0.0 { p.rbox_a(pose.rect(row), radius, fill, selected); }
        let shown = mdshared_ui::controls::surface::Surface { radius, ..Default::default() }.draw(p, pal, row, pose);
        crate::theme_style::button_face(p, id, row, shown);
        shown
    }

    /// The names the rail lists under the open section.
    fn group_names(&mut self) -> Vec<String> {
        self.ensure(self.sec, None);
        if self.is_theme() {
            return settings_theme::GROUP_NAMES.iter().map(|s| s.to_string()).collect();
        }
        self.built[self.sec].as_ref().map(|b| b.headings.clone()).unwrap_or_default()
    }

    fn draw_results(&mut self, p: &mut Painter, pal: &Palette, ink: &Ink) {
        self.geo.results.clear();
        if self.focus != Focus::Find {
            return;
        }
        use crate::theme_style::{self, Style};
        use mdshared_ui::anim::Id;
        let id = Id::new("Find settings results");
        let find = self.geo.find;
        if self.hits.is_empty() {
            // something typed that names nothing says so, as the WinUI front end's list does
            if self.find.text().trim().is_empty() {
                return;
            }
            let said = "No setting matches.";
            let w = (p.theme_measure(Face::Ui, 13.0, said) + 40.0).max(300.0).min(self.geo.area.w - find.x - 8.0);
            let card = Rect::new(find.x, find.bottom() + 4.0, w, 38.0);
            theme_style::panel(p, card.inset(-28.0), id, |p| {
                theme_style::card(p, pal, card, 8.0, pal.popup, pal.popup_line);
                p.theme_text(Face::Ui, 13.0, card.x + 14.0, card.cy(), said, pal.muted, card.w - 28.0);
            });
            self.geo.no_match = true;
            return;
        }
        let longest = self.hits.iter().map(|h| p.theme_measure(Face::Ui, 13.0, &h.3)).fold(0.0, f32::max);
        let w = (longest + 40.0).max(300.0).min(self.geo.area.w - find.x - 8.0);
        let card = Rect::new(find.x, find.bottom() + 4.0, w, 8.0 + 30.0 * self.hits.len() as f32);
        theme_style::panel(p, card.inset(-28.0), id, |p| {
            theme_style::card(p, pal, card, 8.0, pal.popup, pal.popup_line);
            let style = Style::current();
            for (i, hit) in self.hits.iter().enumerate() {
                let row = Rect::new(card.x + 4.0, card.y + 4.0 + 30.0 * i as f32, card.w - 8.0, 30.0);
                let target = Hit::Result(i);
                let selected = i == self.pick;
                let clip = p.clip(row);
                style.table_row(p, pal, row, id.with((hit.0, hit.1, hit.2)), mdshared_ui::table::RowState {
                    selected, hovered: self.hover == Some(target), pressed: self.armed.shows_pressed(&target, self.hover.as_ref()),
                    high_contrast: self.high_contrast,
                });
                let text = if self.high_contrast && selected { pal.on_accent } else { ink.text0 };
                p.theme_text(Face::Ui, 13.0, row.x + 10.0, row.cy(), &hit.3, text, row.w - 20.0);
                p.restore(clip);
                self.geo.results.push(row);
            }
        });
    }

    // ---- the forms an event goes to --------------------------------------------------------

    /// The form an event goes to, and which of the Theme page's it is: the one form of a
    /// section; on the Theme page the one `at` is over (a key's, `None`: the one with the
    /// keyboard), see [`ThemeUi::target`].
    fn target(&mut self, at: Option<(f32, f32)>) -> Option<(&mut Built, Option<usize>)> {
        match self.shown {
            Shown::All => self.built[self.sec].as_mut().map(|b| (b, None)),
            Shown::One(g) => self.one.get_mut(&(self.sec, g)).map(|b| (b, None)),
            Shown::Theme(_) => {
                let t = self.theme.as_mut()?;
                let i = t.target(at)?;
                Some((t.form_at(i), Some(i)))
            }
        }
    }

    /// Gives an event to the form it goes to (`at` as for [`target`](Self::target)).
    fn route(&mut self, at: Option<(f32, f32)>, f: impl FnOnce(&mut Built) -> FormOutcome) -> Option<Routed> {
        let (b, which) = self.target(at)?;
        let o = f(b);
        Some(Routed { o, slots: b.slots.clone(), press: b.form.take_control_press(), which })
    }

    /// Runs `f` on each form on screen, until one answers.
    fn find_shown<R>(&mut self, mut f: impl FnMut(&mut Built) -> Option<R>) -> Option<R> {
        match self.shown {
            Shown::All => self.built[self.sec].as_mut().and_then(&mut f),
            Shown::One(g) => self.one.get_mut(&(self.sec, g)).and_then(&mut f),
            Shown::Theme(_) => self.theme.as_mut().and_then(|t| t.each(&mut f)),
        }
    }

    /// Runs `f` on every form on screen.
    fn each_shown(&mut self, mut f: impl FnMut(&mut Built)) {
        let _ = self.find_shown(|b| {
            f(b);
            None::<()>
        });
    }

    /// Brings the shown forms' disabled marks to what the draft allows.
    fn refresh_shown(&mut self) {
        let d = &self.draft;
        match self.shown {
            Shown::All => {
                if let Some(b) = self.built[self.sec].as_mut() {
                    b.refresh(d, false);
                }
            }
            Shown::One(g) => {
                if let Some(b) = self.one.get_mut(&(self.sec, g)) {
                    b.refresh(d, false);
                }
            }
            Shown::Theme(_) => {
                if let Some(t) = self.theme.as_mut() {
                    t.refresh(d);
                }
            }
        }
    }

    /// The form a change came from has the draft's values: it made the last edit.
    fn mark_synced(&mut self, which: Option<usize>) {
        let edits = self.edits;
        match (self.shown, which) {
            (Shown::All, _) => {
                if let Some(b) = self.built[self.sec].as_mut() {
                    b.synced = edits;
                }
            }
            (Shown::One(g), _) => {
                if let Some(b) = self.one.get_mut(&(self.sec, g)) {
                    b.synced = edits;
                }
            }
            (Shown::Theme(_), Some(i)) => {
                if let Some(t) = self.theme.as_mut() {
                    t.form_at(i).synced = edits;
                }
            }
            (Shown::Theme(_), None) => {}
        }
    }

    // ---- events ----------------------------------------------------------------------------

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        let g = &self.geo;
        if let Some(a) = &self.asking {
            // only this question's buttons, once it was drawn; nothing under the card
            if g.ask_gen != Some(a.gen) {
                return None;
            }
            return [(g.ask_yes, Hit::AskYes), (g.ask_no, Hit::AskNo)].into_iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| h);
        }
        if self.focus == Focus::Find {
            if let Some(i) = g.results.iter().position(|r| r.contains(x, y)) {
                return Some(Hit::Result(i));
            }
        }
        if g.back.contains(x, y) {
            return Some(Hit::Back);
        }
        if self.closing {
            for (r, hit) in [(g.stay, Hit::Stay), (g.discard, Hit::Discard), (g.close_save, Hit::CloseSave)] {
                if r.contains(x, y) {
                    return Some(hit);
                }
            }
        } else {
            if g.cancel.contains(x, y) {
                return Some(Hit::Cancel);
            }
            if g.save.contains(x, y) {
                return Some(Hit::Save);
            }
        }
        if g.reset.w > 0.0 && g.reset.contains(x, y) {
            return Some(Hit::Reset);
        }
        if let (true, Some(t)) = (self.is_theme(), self.theme.as_ref()) {
            if let Some(h) = t.hit_at(x, y).filter(|_| g.body.contains(x, y)) {
                return Some(Hit::Theme(h));
            }
        }
        if g.folder.contains(x, y) {
            return Some(Hit::Folder);
        }
        g.rail.iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h)
    }

    /// The pointer moved. (A window passes its `Gfx` too, through [`event`](Self::event): the
    /// toolkit's form then selects text by the shaped glyphs.)
    pub fn pointer_move(&mut self, x: f32, y: f32) -> Outcome {
        self.pointer_move_in(x, y, Mods::default(), None)
    }

    fn pointer_move_in(&mut self, x: f32, y: f32, mods: Mods, mut shaped: Option<Shaped<'_>>) -> Outcome {
        let hit = self.hit_at(x, y);
        let mut redraw = std::mem::replace(&mut self.hover, hit) != hit;
        if self.asking.is_some() {
            return if redraw { Outcome::Redraw } else { Outcome::None };
        }
        let mut out = Outcome::None;
        // on the Theme page the forms the pointer is not over lose their hover
        if let (Shown::Theme(_), Some(t)) = (self.shown, self.theme.as_mut()) {
            let to = t.target(Some((x, y)));
            for i in t.shown() {
                if Some(i) != to {
                    redraw |= t.form_at(i).form.pointer(-1.0, -1.0) != FormOutcome::None;
                }
            }
        }
        let moved = self.route(Some((x, y)), |b| match shaped.as_mut() {
            Some(s) => b.form.pointer_motion((x, y), mods, s.now, s.gfx),
            None => b.form.pointer(x, y),
        });
        if let Some(r) = moved {
            redraw |= r.o != FormOutcome::None;
            out = self.after(r);
        }
        if out == Outcome::None && redraw { Outcome::Redraw } else { out }
    }

    /// The pointer left the window: what it lit is let go of. A press a form holds is left as
    /// it is (a slider's thumb is not dragged to the edge): its release, or the press lost,
    /// ends it.
    pub fn pointer_leave(&mut self) -> Outcome {
        let mut redraw = self.hover.take().is_some();
        if !self.held {
            // with nothing held, a move off every row only takes the hover away
            self.each_shown(|b| {
                redraw |= b.form.pointer(-1.0, -1.0) != FormOutcome::None;
            });
        }
        if redraw { Outcome::Redraw } else { Outcome::None }
    }

    /// A press of the primary button.
    pub fn press(&mut self, x: f32, y: f32, mods: Mods, clicks: u32) -> Outcome {
        self.press_in(x, y, mods, clicks, None)
    }

    fn press_in(&mut self, x: f32, y: f32, mods: Mods, clicks: u32, mut shaped: Option<Shaped<'_>>) -> Outcome {
        if let Some(a) = self.asking.as_mut() {
            // the rest of the click sequence that opened the question is swallowed; a single
            // click ends it. A press on the card's buttons arms them, and nothing else is pressed
            let swallowing = a.swallow;
            if clicks < 2 {
                a.swallow = false;
            }
            if clicks >= 2 && swallowing {
                return Outcome::None;
            }
            return match self.hit_at(x, y) {
                Some(hit) => {
                    self.armed.press(hit);
                    Outcome::Redraw
                }
                None => Outcome::None,
            };
        }
        let swallowing = self.keep_swallow;
        if clicks < 2 {
            self.keep_swallow = false;
        }
        if clicks >= 2 && swallowing {
            return Outcome::None;
        }
        if self.focus == Focus::Find && !self.geo.find.contains(x, y) && self.hit_at(x, y).is_none_or(|h| !matches!(h, Hit::Result(_))) {
            self.close_find();
        }
        if self.geo.find.contains(x, y) {
            self.focus = Focus::Find;
            return Outcome::Redraw;
        }
        if let Some(hit) = self.hit_at(x, y) {
            self.armed.press(hit);
            return Outcome::Redraw;
        }
        self.focus = Focus::Page;
        let clicks = clicks.min(3) as u8;
        let pressed = self.route(Some((x, y)), |b| match shaped.as_mut() {
            Some(s) => b.form.pointer_press((x, y), mods, clicks, s.now, s.gfx, s.scale),
            None => b.form.press(x, y, mods, clicks),
        });
        match pressed {
            Some(r) => {
                self.held = true;
                if let (Some(i), Some(t)) = (r.which, self.theme.as_mut()) {
                    t.press(i);
                }
                self.after(r)
            }
            None => Outcome::None,
        }
    }

    /// The button went up.
    pub fn release(&mut self, x: f32, y: f32) -> Outcome {
        self.release_in(x, y, None)
    }

    fn release_in(&mut self, x: f32, y: f32, mut shaped: Option<Shaped<'_>>) -> Outcome {
        self.held = false;
        let over = self.hit_at(x, y);
        if let Some(hit) = self.armed.release(over.as_ref()) {
            return self.hit_done(hit);
        }
        if self.asking.is_some() {
            return Outcome::None;
        }
        let released = self.route(Some((x, y)), |b| match shaped.as_mut() {
            Some(s) => b.form.pointer_release((x, y), s.now, s.gfx),
            None => b.form.release(x, y),
        });
        if let Some(t) = self.theme.as_mut() {
            t.release();
        }
        match released {
            Some(r) => self.after(r),
            None => Outcome::None,
        }
    }

    /// A press the window lost (the keyboard went to another window, the press was taken).
    /// What a form says it changed as it lets go (a slider's last value) goes to the draft, as
    /// any change of a form does.
    pub fn cancel_press(&mut self) -> Outcome {
        let was = self.armed.cancel();
        self.held = false;
        let mut answers: Vec<Routed> = Vec::new();
        let mut let_go = |b: &mut Built, which: Option<usize>| {
            let o = b.form.cancel();
            b.form.cancel_text_pointer();
            answers.push(Routed { o, slots: b.slots.clone(), press: None, which });
        };
        match self.shown {
            Shown::Theme(_) => {
                if let Some(t) = self.theme.as_mut() {
                    for i in t.shown() {
                        let_go(t.form_at(i), Some(i));
                    }
                }
            }
            _ => {
                if let Some((b, _)) = self.target(None) {
                    let_go(b, None);
                }
            }
        }
        if let Some(t) = self.theme.as_mut() {
            t.release();
        }
        let mut out = if was { Outcome::Redraw } else { Outcome::None };
        for r in answers {
            match self.after(r) {
                Outcome::None | Outcome::Unused => {}
                Outcome::Redraw => {
                    if out == Outcome::None {
                        out = Outcome::Redraw;
                    }
                }
                other => out = other,
            }
        }
        out
    }

    /// The wheel over the page, `dy` as the host gives it: positive when the content should
    /// move down (the wheel turned away from the user, to go up).
    pub fn wheel(&mut self, x: f32, y: f32, dy: f32) -> Outcome {
        if self.asking.is_some() {
            return Outcome::None;
        }
        // the form's wheel takes `dy` positive towards the end
        let moved = self.target(Some((x, y))).is_some_and(|(b, _)| b.form.wheel(x, y, -dy));
        if moved { Outcome::Redraw } else { Outcome::None }
    }

    fn hit_done(&mut self, hit: Hit) -> Outcome {
        // a press of the bar, the rail or a result forgets Clear History's first press
        self.disarm();
        match hit {
            Hit::Back => {
                if self.draft.dirty() {
                    self.note = Some(("There are changes not saved yet: press Save to keep them, or Cancel to leave without them.".into(), true));
                    Outcome::Redraw
                } else {
                    Outcome::Closed
                }
            }
            Hit::Cancel => self.cancel(),
            Hit::Save => self.save(),
            Hit::Reset => self.reset_section(),
            Hit::Section(i) => {
                self.open(i);
                Outcome::Redraw
            }
            Hit::Sub(g) => {
                self.pick_group(g);
                Outcome::Redraw
            }
            Hit::Result(i) => self.go(i),
            Hit::Folder => Outcome::Open(Act::OpenRoaming),
            Hit::CloseSave => {
                self.closing = false;
                match self.save() {
                    Outcome::Saved(keys) if self.draft.alert_warning.is_none() && !self.draft.ai_dirty() => {
                        self.saved_on_close = keys;
                        Outcome::Quit
                    }
                    // Keep the window open for the task warning or a failed save.
                    other => other,
                }
            }
            Hit::Discard => {
                self.closing = false;
                Outcome::DiscardAndQuit
            }
            Hit::Stay => self.stay(),
            Hit::Theme(ThemeHit::Preset(i)) => self.pick_preset(i),
            Hit::Theme(ThemeHit::Copy) => self.copy_theme(),
            Hit::Theme(ThemeHit::Paste) => Outcome::PasteTheme,
            Hit::Theme(ThemeHit::Colour) => Outcome::PickColour(self.draft.picks().custom_accent().unwrap_or(0x0078D4)),
            Hit::AskYes => self.answer(true),
            Hit::AskNo => self.answer(false),
        }
    }

    // ---- registry Put back -------------------------------------------------------------------

    /// Put back pressed on backup `i` of the page's list, with `busy` what else runs now
    /// ([`reg_backups::refusal`], or why this run writes nothing): the question, or the bar says
    /// why not (the backup is not in the list, something runs, its record never completed).
    pub fn ask_put_back(&mut self, i: usize, busy: Option<&str>) -> Outcome {
        match reg_backups::offer(self.draft.env.backups.as_deref(), i, busy) {
            Ok(offer) => {
                self.asked += 1;
                self.asking = Some(Asking { offer, on_yes: false, gen: self.asked, swallow: true });
                self.hover = None;
                self.armed.cancel();
                self.focus = Focus::Page;
            }
            Err(why) => self.note = Some((why, true)),
        }
        Outcome::Redraw
    }

    /// The question's answer: Put back hands the backup asked about to the window; No closes it.
    fn answer(&mut self, yes: bool) -> Outcome {
        let Some(a) = self.asking.take() else { return Outcome::None };
        self.hover = None;
        if yes { Outcome::PutBack(a.offer) } else { Outcome::Redraw }
    }

    /// The question open: its words, for tests and pictures.
    pub fn asking(&self) -> Option<&str> {
        self.asking.as_ref().map(|a| a.offer.question.as_str())
    }

    /// What a Put back did: said in the bar, as a warning when nothing reached the registry. When
    /// the restore ran, the list is `fresh` (read again, as 1.0.16 reads it again; None keeps
    /// the one the page has) and its rows are made again.
    pub fn put_back_answered(&mut self, answer: Answer, fresh: Option<Vec<sprawl_advisor::regclean::BackupInfo>>) -> Outcome {
        self.note = Some((answer.said, answer.restored.is_none()));
        if let (Some(_), Some(list)) = (answer.restored, fresh) {
            self.draft.env.backups = Some(list);
            self.remake();
        }
        Outcome::Redraw
    }

    /// A key while the question is open: Esc says no, Enter and Space answer the button the
    /// keyboard is on (No at first), Tab and the arrows move between the two; nothing else.
    fn ask_key(&mut self, key: &KeyName) -> Outcome {
        let Some(a) = self.asking.as_mut() else { return Outcome::None };
        match key {
            KeyName::Escape => self.answer(false),
            KeyName::Enter | KeyName::Space => {
                let yes = a.on_yes;
                self.answer(yes)
            }
            KeyName::Tab | KeyName::Left | KeyName::Right => {
                a.on_yes = !a.on_yes;
                Outcome::Redraw
            }
            _ => Outcome::None,
        }
    }

    // ---- the Theme page's buttons ------------------------------------------------------------

    /// The draft's picks changed otherwise than by a form: the page shows them at once.
    fn looks_changed(&mut self) {
        self.edits += 1;
        self.remake();
    }

    /// A preset's picture: the preset's picks (and its light or dark), or for Custom the user's own.
    pub fn pick_preset(&mut self, i: usize) -> Outcome {
        self.draft.apply_preset(i);
        self.looks_changed();
        self.note = None;
        Outcome::Mode(self.draft.index(MODE_KEY))
    }

    /// Copy theme: the line the window puts on the clipboard.
    pub fn copy_theme(&mut self) -> Outcome {
        Outcome::CopyTheme(self.draft.theme_line())
    }

    /// Paste theme: `text` is what the clipboard held. Only the options and values this version
    /// knows are taken; anything else changes nothing and the bar says so.
    pub fn paste_theme(&mut self, text: Option<&str>) -> Outcome {
        if text.is_some_and(|t| self.draft.paste_theme(t)) {
            self.looks_changed();
            self.note = Some((sprawl_shell::theme_options::NOTE_PASTED.into(), false));
            return Outcome::Mode(self.draft.index(MODE_KEY));
        }
        self.note = Some((sprawl_shell::theme_options::NOTE_NOT_A_THEME.into(), false));
        Outcome::Redraw
    }

    /// Back to Sprawl's own (and the Theme section's Reset): every pick Sprawl's own, the 2.1
    /// options too, Like Windows, and no set of the user's own, as 1.0.16's `theme_reset`. Only
    pub fn back_to_own(&mut self) -> Outcome {
        self.draft.back_to_own();
        self.looks_changed();
        self.note = Some((sprawl_shell::theme_options::NOTE_BACK.into(), false));
        Outcome::Mode(self.draft.index(MODE_KEY))
    }

    /// The colour the dialog gave: the custom accent.
    pub fn set_accent_colour(&mut self, rgb: u32) -> Outcome {
        self.draft.set_accent_colour(rgb);
        self.looks_changed();
        Outcome::Redraw
    }

    /// Stage the selected executable or show a warning if the picker failed.
    pub fn uninstaller_browsed(&mut self, picked: Result<Option<std::path::PathBuf>, String>) {
        match picked {
            Ok(Some(path)) => {
                self.draft.set("uninstaller", path.to_string_lossy().into_owned());
                self.note = None;
                self.edits += 1;
            }
            Ok(None) => {}
            Err(why) => self.say(&format!("Couldn't open the uninstaller picker ({why})."), true),
        }
    }

    /// Where Copy theme, Paste theme, Back to Sprawl's own or a preset's picture was drawn.
    pub fn theme_rect(&self, hit: ThemeHit) -> Rect {
        self.theme.as_ref().map(|t| t.rect_of(hit)).unwrap_or_default()
    }

    /// The window was asked to close (its Close button, Alt+F4, the taskbar): with nothing
    /// changed it closes; with changes the bar asks to save them, close without them, or stay.
    pub fn ask_close(&mut self) -> Outcome {
        // a Put back question open is answered No: nothing is put back on the way out
        self.asking = None;
        if !self.draft.dirty() {
            return Outcome::Quit;
        }
        self.closing = true;
        self.note = None;
        Outcome::Redraw
    }

    /// Stay: the window does not close, and the draft is as it was.
    fn stay(&mut self) -> Outcome {
        self.closing = false;
        Outcome::Redraw
    }

    /// A key as the window gives it: a held key's repeats answer no question (the Enter that
    /// opened one, held, neither says no nor puts back).
    pub fn key_press(&mut self, k: &mdshared_ui::host::KeyPress) -> Outcome {
        if k.repeat && self.asking.is_some() {
            return Outcome::None;
        }
        match &k.name {
            Some(name) => self.key_held(name, k.mods, k.text.as_deref(), k.repeat),
            None => Outcome::Unused,
        }
    }

    /// A key, `repeat` when it is a held key's repeat (which never presses Clear History).
    pub fn key_held(&mut self, key: &KeyName, mods: Mods, typed: Option<&str>, repeat: bool) -> Outcome {
        self.key_repeat = repeat;
        let out = self.key(key, mods, typed);
        self.key_repeat = false;
        out
    }

    /// A key. `typed` is the text it produced.
    pub fn key(&mut self, key: &KeyName, mods: Mods, typed: Option<&str>) -> Outcome {
        if self.asking.is_some() {
            return self.ask_key(key);
        }
        if self.closing && *key == KeyName::Escape {
            return self.stay();
        }
        if mods.ctrl && matches!(key, KeyName::Char('f' | 'F')) {
            self.focus = Focus::Find;
            self.find.field_mut().select_all();
            return Outcome::Redraw;
        }
        if is_save_key(key, mods) {
            // while the window is closing, Save is the prompt's own: save, then close
            return if self.closing { self.hit_done(Hit::CloseSave) } else { self.save() };
        }
        if self.focus == Focus::Find {
            return self.find_key(key);
        }
        match self.route(None, |b| b.form.key(key, mods, typed)) {
            Some(Routed { o: FormOutcome::Unused, .. }) | None => Outcome::Unused,
            Some(r) => self.after(r),
        }
    }

    /// A key in the Find box's result list (the box takes its own text through `event`).
    fn find_key(&mut self, key: &KeyName) -> Outcome {
        match key {
            KeyName::Down if !self.hits.is_empty() => {
                self.pick = (self.pick + 1) % self.hits.len();
                Outcome::Redraw
            }
            KeyName::Up if !self.hits.is_empty() => {
                self.pick = (self.pick + self.hits.len() - 1) % self.hits.len();
                Outcome::Redraw
            }
            KeyName::Enter if !self.hits.is_empty() => self.go(self.pick),
            KeyName::Escape => {
                self.close_find();
                Outcome::Redraw
            }
            _ => Outcome::None,
        }
    }

    /// The host's event, for the Find box (its own keys, menu and input method) and the rest.
    /// Pass the window's pointer, key, text, wheel and focus events; call [`timer`](Self::timer)
    /// for the timers this asks for, and set the cursor with [`cursor`](Self::cursor).
    pub fn event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> Outcome {
        // the Find box has its own events while it has the keyboard, and a press on it (of any
        // button: the first right-click opens its edit menu) when it has not
        let asking = self.asking.is_some();
        let on_box = !asking && matches!(event, Event::Press { x, y, .. } if self.geo.find.contains(*x, *y));
        if (self.focus == Focus::Find && !asking) || on_box {
            let before = self.find.text().to_string();
            let find = self.geo.find;
            let focused = self.focus == Focus::Find;
            match self.find.on_event(cx, &mut self.input, find, focused, event) {
                FieldOutcome::Unused => {}
                FieldOutcome::Focus => {
                    self.focus = Focus::Find;
                    return Outcome::Redraw;
                }
                FieldOutcome::Edited => {
                    self.found(&before);
                    return Outcome::Redraw;
                }
                _ => return Outcome::Redraw,
            }
        }
        let (now, scale, mods) = (cx.now(), cx.scale(), cx.mods());
        let out = match event {
            Event::PointerMove { x, y } => {
                self.pointer = (*x, *y);
                let shaped = cx.gfx().map(|gfx| Shaped { gfx, now, scale });
                self.pointer_move_in(*x, *y, mods, shaped)
            }
            Event::PointerLeave => self.pointer_leave(),
            Event::Press { x, y, clicks, button: Button::Left } => {
                self.pointer = (*x, *y);
                let shaped = cx.gfx().map(|gfx| Shaped { gfx, now, scale });
                self.press_in(*x, *y, mods, *clicks, shaped)
            }
            Event::Release { x, y, button: Button::Left } => {
                let shaped = cx.gfx().map(|gfx| Shaped { gfx, now, scale });
                self.release_in(*x, *y, shaped)
            }
            Event::Wheel { dy, .. } => {
                let (x, y) = self.pointer;
                self.wheel(x, y, *dy)
            }
            Event::Key(k) => self.key_press(k),
            // a question open takes no text
            Event::Text(_) | Event::Preedit(_) | Event::ImeDisabled if asking => Outcome::None,
            // text an input method committed, and what it is composing
            Event::Text(text) if self.focus == Focus::Page => self.key(&KeyName::Char('\0'), Mods::default(), Some(text)),
            Event::Preedit(pre) if self.focus == Focus::Page => {
                if let Some((b, _)) = self.target(None) {
                    b.form.set_preedit(pre.clone());
                }
                Outcome::Redraw
            }
            // the input method stopped: what it was composing goes, not typed
            Event::ImeDisabled if self.focus == Focus::Page => {
                if let Some((b, _)) = self.target(None) {
                    b.form.set_preedit(None);
                }
                Outcome::Redraw
            }
            Event::PressLost { .. } | Event::Focus(false) | Event::Scale(_) => self.cancel_press(),
            _ => Outcome::None,
        };
        self.wake(cx);
        out
    }

    /// A press the window lost, or the keyboard gone to another window: everything held is let
    /// go of (the host sees these before any other event, so they come here on their own).
    pub fn lost<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> Outcome {
        if self.focus == Focus::Find {
            let find = self.geo.find;
            let _ = self.find.on_event(cx, &mut self.input, find, true, event);
        }
        let out = self.cancel_press();
        self.wake(cx);
        out
    }

    /// What the form needs of the window after an event: the cursor over what the pointer is
    /// on, the timer of a text selection scrolling at an edge, the input method's place.
    fn wake<M: 'static>(&mut self, cx: &mut Cx<'_, M>) {
        let (x, y) = self.pointer;
        let cursor = if self.hit_at(x, y).is_some() { None } else { self.target(Some((x, y))).and_then(|(b, _)| b.form.pointer_cursor_at(x, y)) };
        cx.set_cursor(cursor.unwrap_or_default());
        let deadline = self.find_shown(|b| b.form.text_scroll_deadline());
        match deadline {
            Some(at) => cx.timer_at(SCROLL, at),
            None => {
                cx.cancel_timer(SCROLL);
            }
        }
    }

    /// Whether `name` is a timer of the page's.
    pub fn owns_timer(&self, name: &str) -> bool {
        name == SCROLL || name == self.input.timer()
    }

    /// A timer the page asked for fired: a text selection scrolling at an edge, or the Find
    /// box's own.
    pub fn timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) -> Outcome {
        if name == self.input.timer() {
            let find = self.geo.find;
            let out = self.find.on_timer(cx, &mut self.input, find, name);
            return if out.redraw() { Outcome::Redraw } else { Outcome::None };
        }
        if name != SCROLL {
            return Outcome::None;
        }
        let now = cx.now();
        let moved = cx.gfx().and_then(|gfx| self.find_shown(|b| b.form.tick_text_scroll(now, gfx).then_some(())));
        self.wake(cx);
        if moved.is_some() { Outcome::Redraw } else { Outcome::None }
    }

    // ---- find ------------------------------------------------------------------------------

    /// What the box holds changed: find the settings it names. One the page does not show (the
    /// AI's web lookup, with no provider chosen) is not offered.
    pub fn found(&mut self, _before: &str) {
        self.disarm();
        let ai_off = self.draft.ai.config.provider == sprawl_advisor::config::Provider::Off;
        self.hits = settings_data::find(self.find.text()).into_iter().filter(|h| !(ai_off && h.2 == "aiWebLookup")).collect();
        self.pick = 0;
    }

    /// Types `text` into the Find box, as a picture or a test does (no window, no event).
    pub fn find_text(&mut self, text: &str) {
        self.focus = Focus::Find;
        self.find.field_mut().set_text(text);
        self.found("");
    }

    fn close_find(&mut self) {
        self.focus = Focus::Page;
        self.hits.clear();
        self.find.field_mut().set_text("");
    }

    /// Goes to hit `i`: opens its section and group, and the keyboard goes to its row in the
    /// form the next frame shows (the whole section's, or the group's in a small window).
    pub fn go(&mut self, i: usize) -> Outcome {
        let Some((sec, group, key, _)) = self.hits.get(i).cloned() else { return Outcome::None };
        self.close_find();
        self.open(sec);
        self.group = group;
        self.ensure(sec, None);
        if !self.is_theme() {
            if let Some(b) = self.built[sec].as_ref() {
                // the group is the heading the row is under (a section whose headings are not
                // its groups, Data, or in another order, the Treemap)
                match b.id_of(key) {
                    Some(id) => self.group = b.heading_of(id),
                    None => {
                        let name = settings_data::groups(Sec::ALL[sec]).get(group).map_or("", |g| g.0);
                        if let Some(g) = b.headings.iter().position(|h| h == name) {
                            self.group = g;
                        }
                    }
                }
            }
        }
        self.reveal = Some(key);
        Outcome::Redraw
    }

    // ---- what a form's answer means --------------------------------------------------------

    fn after(&mut self, r: Routed) -> Outcome {
        let Routed { o, slots, press, which } = r;
        match o {
            FormOutcome::None => Outcome::None,
            FormOutcome::Redraw => Outcome::Redraw,
            FormOutcome::Unused => Outcome::Unused,
            FormOutcome::Closed => Outcome::Unused,
            FormOutcome::Changed { id, value } => {
                let out = self.changed(slots.get(id as usize - 1), value);
                self.mark_synced(which);
                out
            }
            FormOutcome::Action(id) if matches!(slots.get(id as usize - 1), Some(Slot::KeepAdd)) => {
                // the path typed in the row, as the form has it
                let typed = match self.find_shown(|b| b.form.value(id)) {
                    Some(Value::Text(t)) => t,
                    _ => String::new(),
                };
                self.note = None;
                Outcome::Keep(crate::tabs::KeepEdit::Add(typed))
            }
            FormOutcome::Action(id) => self.pressed(slots.get(id as usize - 1), press),
        }
    }

    fn changed(&mut self, slot: Option<&Slot>, value: Value) -> Outcome {
        let Some(slot) = slot else { return Outcome::Redraw };
        self.note = None;
        self.disarm();
        if let Slot::Ai(field) = slot {
            let typing = matches!(value, Value::Text(_));
            if self.draft.ai.change(*field, value) {
                if typing {
                    self.update_ai_rows();
                } else {
                    self.remake_ai();
                    self.reveal = Some(field.key());
                }
            } else {
                self.forget_other_ai_forms();
                self.refresh_shown();
            }
            return Outcome::Redraw;
        }
        let text = match &value {
            Value::Bool(b) => if *b { "1" } else { "0" }.to_string(),
            Value::Choice(i) => i.to_string(),
            Value::Number(n) => n.to_string(),
            Value::Text(t) => t.clone(),
        };
        let mut out = Outcome::Redraw;
        match slot {
            Slot::Pref(key) => {
                self.draft.set(key, text);
                self.edits += 1;
                if *key == "offline" && self.draft.on("offline") {
                    self.draft.ai.cancel_request();
                }
                if *key == MODE_KEY {
                    self.draft.mode_picked();
                    out = Outcome::Mode(self.draft.index(MODE_KEY));
                }
            }
            Slot::Look(key) => {
                let i: usize = text.parse().unwrap_or(0);
                let custom = sprawl_shell::theme_options::opt(key).is_some_and(|o| *key == "accent" && o.choices.get(i).is_some_and(|c| c.0 == "custom"));
                if custom {
                    // the colour dialog decides: the pick is made when it gives a colour, and
                    // the dropdown goes back to what is picked until then
                    self.remake();
                    return Outcome::PickColour(self.draft.picks().custom_accent().unwrap_or(0x0078D4));
                }
                if self.draft.pick_look(key, i) {
                    self.edits += 1;
                    self.remake();
                }
            }
            Slot::Drive(_) | Slot::SearchColumn(_) => {
                if let Some((key, v)) = settings_rows::list_after(&self.draft, slot, matches!(value, Value::Bool(true))) {
                    self.draft.set(key, v);
                    self.edits += 1;
                }
            }
            _ => {}
        }
        // the rows that depend on this one (Work offline, Keep scan history, growth alerts)
        self.refresh_shown();
        out
    }

    fn pressed(&mut self, slot: Option<&Slot>, press: Option<ControlPress>) -> Outcome {
        let Some(slot) = slot else { return Outcome::Redraw };
        // Clear History is armed by its first press only until anything else is pressed
        if *slot != Slot::Act(Act::HistoryClear) {
            self.disarm();
        }
        match slot {
            Slot::Act(Act::Ai(action)) => self.ai_action(*action),
            Slot::Item(key, i) => {
                let mut paths = sprawl_advisor::program_folders::parse(self.draft.get(key)).unwrap_or_default();
                if *i < paths.len() {
                    let removed = paths.remove(*i);
                    self.draft.set("programFolders", sprawl_advisor::program_folders::value(&paths));
                    self.edits += 1;
                    // the last page may have gone with it
                    let (_, pages) = sprawl_shell::wizard_logic::page_range(paths.len(), self.list_page);
                    self.list_page = self.list_page.min(pages - 1);
                    self.note = Some((format!("{} removed. Press Save to keep that.", removed.display()), false));
                    self.remake();
                }
                Outcome::Redraw
            }
            Slot::Pages(list) => {
                // the pill is Previous, the button Next
                if press.is_some_and(|p| p.slot == CtlSlot::Pill) {
                    self.list_page = self.list_page.saturating_sub(1);
                } else {
                    let n = match *list {
                        "searchDrivesOn" => self.draft.env.drives.len(),
                        "neverTouch" => self.draft.env.kept.as_ref().map_or(0, Vec::len),
                        "registryBackups" => self.draft.env.backups.as_ref().map_or(0, Vec::len),
                        _ => sprawl_advisor::program_folders::parse(self.draft.get("programFolders")).map_or(0, |p| p.len()),
                    };
                    let (_, pages) = sprawl_shell::wizard_logic::page_range(n, self.list_page);
                    self.list_page = (self.list_page + 1).min(pages.saturating_sub(1));
                }
                self.remake();
                Outcome::Redraw
            }
            Slot::Act(a @ (Act::OpenRoaming | Act::OpenLocal | Act::OpenBrowserBackups)) => Outcome::Open(*a),
            Slot::Act(Act::AiData(action)) => {
                if self.draft.env.ai_log.is_none() || self.draft.store == Store::Never {
                    self.say(crate::settings_ai_data::UNAVAILABLE, false);
                    Outcome::Redraw
                } else {
                    Outcome::AiData(*action)
                }
            }
            Slot::Act(Act::ClearRecent) => {
                self.note = None;
                Outcome::ClearRecent
            }
            Slot::Act(Act::RestoreDefaults) => self.restore_defaults(),
            Slot::Act(Act::CopyMcpSetup) => Outcome::CopyMcpSetup,
            Slot::Backup(i) => Outcome::AskPutBack(*i),
            Slot::Act(Act::HistoryClear) => {
                self.note = None;
                if let Some(said) = self.draft.history.press(self.key_repeat) {
                    self.note = Some((said, false));
                }
                // the button's words change (and the confirmation shows): the keyboard stays on it
                self.remake();
                self.reveal = Some("historyDisk");
                Outcome::Redraw
            }
            Slot::KeepItem(path) => {
                self.note = None;
                Outcome::Keep(crate::tabs::KeepEdit::Remove(std::path::PathBuf::from(path)))
            }
            Slot::Act(Act::NotWired(why)) => {
                self.note = Some((settings_rows::unwired_reason(why).into(), false));
                Outcome::Redraw
            }
            Slot::Pref("uninstaller") => Outcome::BrowseUninstaller,
            _ => Outcome::Redraw,
        }
    }

    fn ai_action(&mut self, action: AiAction) -> Outcome {
        let request = matches!(action, AiAction::Detect | AiAction::Test | AiAction::UseDetected);
        let draft = &mut self.draft;
        let offline = draft.on("offline");
        let refused = if request {
            draft.ai.request_refusal(&draft.store, draft.ai_saved_offline, offline)
        } else {
            draft.ai.unavailable(&draft.store)
        };
        if let Some(why) = refused {
            self.note = Some((why.into(), true));
            return Outcome::Redraw;
        }
        self.note = match action {
            AiAction::Detect | AiAction::Test => Some(match draft.ai.start(action, &draft.store, &draft.settings, self.ai_wake.clone()) {
                Ok(note) => (note.into(), false),
                Err(why) => (why, true),
            }),
            AiAction::UseDetected => { draft.ai.use_detected(); None }
            AiAction::Forget => { draft.ai.forget_key(); None }
            AiAction::Remove => { draft.ai.remove_provider(); None }
        };
        self.remake_ai();
        Outcome::Redraw
    }

    pub(crate) fn refresh_ai_offline(&mut self) {
        self.draft.ai.reload_codex_cache();
        let refresh = self.draft.ai.refresh_offline(self.draft.store.clone(), self.draft.settings.clone(), self.ai_wake.clone());
        if let Err(why) = refresh {
            self.draft.ai_saved_offline = true;
            self.refresh_shown();
            self.say(why, true);
        }
    }

    // ---- the bar and the header ------------------------------------------------------------

    /// Cancel: the draft is as it was, and the page is left.
    pub fn cancel(&mut self) -> Outcome {
        self.draft.cancel();
        self.remake();
        self.note = None;
        Outcome::Closed
    }

    /// Save: the changed settings are written through the store. A setting that cannot be saved
    /// is shown, in its group, with why; the draft is kept. After a save the forms show the
    /// settings as written (a list another window changed meanwhile holds both windows' items).
    pub fn save(&mut self) -> Outcome {
        self.disarm();
        if let Some(bad) = self.draft.invalid() {
            self.open(bad.sec);
            self.group = bad.group;
            self.reveal = Some(bad.key);
            self.note = Some((bad.message, true));
            return Outcome::Redraw;
        }
        if self.draft.changed().iter().any(|p| p.key == "offline") {
            self.draft.ai.cancel_offline_refresh();
        }
        match self.draft.save() {
            Ok(keys) if keys.is_empty() => {
                self.note = Some(("Nothing to save: no setting was changed.".into(), false));
                Outcome::Redraw
            }
            Ok(keys) => {
                self.remake();
                let (mut note, mut bad) = if self.draft.unapplied.is_empty() {
                    (format!("Saved {}.", sprawl_shell::format::plural(keys.len() as u64, "setting")), false)
                } else {
                    // 1.0.16's words for what was saved but not applied
                    (format!("Not all settings could be applied: {}.", self.draft.unapplied.join("; ")), true)
                };
                if let Some(warning) = self.draft.alert_warning {
                    note.push(' ');
                    note.push_str(warning);
                    bad = true;
                }
                self.note = Some((note, bad));
                Outcome::Saved(keys)
            }
            Err(why) => {
                self.note = Some((why, true));
                Outcome::Redraw
            }
        }
    }

    pub(crate) fn late_saved(&mut self, attempt: crate::settings_data::SaveAttempt, written: &sprawl_shell::settings::Settings, follow_theme: bool) {
        if attempt.keys().any(|key| key == "offline") {
            self.draft.ai.cancel_offline_refresh();
        }
        let alert_warning = attempt.alert_warning;
        if let Some(latest) = self.draft.late_saved(attempt, written, follow_theme) {
            self.edits += 1;
            if latest && self.note().is_some_and(|(why, bad)| bad && why.starts_with(crate::SAVE_WAIT_TIMEOUT)) {
                if !self.draft.unapplied.is_empty() {
                    let mut message = format!("Not all settings could be applied. {}.", self.draft.unapplied.join(". "));
                    if let Some(warning) = alert_warning {
                        message.push(' ');
                        message.push_str(warning);
                    }
                    self.say(&message, true);
                } else if let Some(warning) = alert_warning {
                    self.say(&format!("Settings saved. {warning}"), true);
                } else {
                    self.say("Settings saved.", false);
                }
            }
        }
    }

    /// Reset: the defaults of the settings on screen are staged in the draft: every group of the
    /// section when all are shown, the one group when the window shows one, as the WinUI front
    /// end's Reset this section resets the group it shows.
    pub fn reset_section(&mut self) -> Outcome {
        if self.is_theme() {
            return self.back_to_own();
        }
        let sec = self.section_of();
        let only = match self.shown {
            Shown::One(g) => self.built[self.sec].as_ref().and_then(|b| b.headings.get(g).cloned()),
            Shown::All if sec == Sec::Ai => Some("Offline and downloads".into()),
            _ => None,
        };
        let keys = settings_rows::reset_keys(sec, only.as_deref());
        self.draft.reset(&keys);
        self.edits += 1;
        self.remake();
        let what = only.unwrap_or_else(|| sec.title().to_string());
        self.note = Some((format!("{what} is back to its defaults. Press Save to keep that."), false));
        Outcome::Redraw
    }

    /// Restore preference defaults, as 1.0.16's `PfB_resetAll` does it: every preference's
    /// default and the Theme page's own staged in the draft, not asked first; Save writes them,
    /// Cancel keeps the preferences ([`Draft::restore_all`](settings_data::Draft::restore_all)).
    /// The light or dark goes back to Like Windows on screen at once, as a Theme pick does.
    pub fn restore_defaults(&mut self) -> Outcome {
        self.draft.restore_all();
        self.looks_changed();
        let admin = if self.draft.env.elevated { "" } else { RESTORED_ADMIN };
        self.note = Some((format!("{RESTORED}{admin}"), false));
        self.reveal = Some(settings_data::RECOVERY);
        Outcome::Mode(self.draft.index(MODE_KEY))
    }

    /// Opens the dropdown of setting or Theme option `key` as a click on it would (a picture's
    /// step); false when it is not on screen. Light or dark is `mode`.
    pub fn open_dropdown(&mut self, key: &str) -> bool {
        let key = if key == "mode" { MODE_KEY } else { key };
        let at = self.find_shown(|b| {
            let id = b.id_of(key).or_else(|| b.look_id(key))?;
            let i = b.form.rows().iter().position(|r| r.id() == Some(id))?;
            Some(b.form.control_rect(i))
        });
        let Some(at) = at else { return false };
        self.pointer_move(at.cx(), at.cy());
        self.press(at.cx(), at.cy(), Mods::default(), 1);
        self.release(at.cx(), at.cy());
        true
    }

    /// The row's value in the draft of the page, for tests and the host: a switch as `on`.
    pub fn value(&self, key: &str) -> &str {
        self.draft.get(key)
    }

    /// The rail's rows as last drawn: their rectangles and what each opens.
    pub fn rail_rects(&self) -> Vec<Rect> {
        self.geo.rail.iter().map(|(r, _)| *r).collect()
    }

    /// The rail row of section `i`, as last drawn.
    pub fn section_rect(&self, i: usize) -> Rect {
        self.geo.rail.iter().find(|(_, h)| *h == Hit::Section(i)).map(|(r, _)| *r).unwrap_or_default()
    }

    /// The rail row of group `g` of the open section, as last drawn.
    pub fn group_rect(&self, g: usize) -> Rect {
        self.geo.rail.iter().find(|(_, h)| *h == Hit::Sub(g)).map(|(r, _)| *r).unwrap_or_default()
    }

    /// The rectangle of the button that does `what` (`save`, `cancel`, `reset`, `back`, and
    /// while closing `stay`, `discard`, `close-save`), as last drawn.
    pub fn button_rect(&self, what: &str) -> Rect {
        match what {
            "save" => self.geo.save,
            "cancel" => self.geo.cancel,
            "reset" => self.geo.reset,
            "back" => self.geo.back,
            "stay" => self.geo.stay,
            "discard" => self.geo.discard,
            "close-save" => self.geo.close_save,
            "put-back" => self.geo.ask_yes,
            "no" => self.geo.ask_no,
            "ask-card" => self.geo.ask_card,
            _ => Rect::default(),
        }
    }

    /// Whether the first row of a form could not be shown without scrolling, as last drawn: the
    /// forms on screen scroll.
    pub fn scrolls(&mut self) -> bool {
        let body = self.geo.body;
        self.find_shown(|b| (!Self::fits(&b.form, body)).then_some(())).is_some()
    }

    /// The form of the key `key` is in, for tests: its rectangle as last drawn.
    pub fn row_rect(&mut self, key: &str) -> Option<Rect> {
        self.find_shown(|b| {
            let id = b.id_of(key)?;
            b.form.rows().iter().position(|r| r.id() == Some(id)).map(|i| b.form.rect_of_row(i))
        })
    }

    /// Where the page's shown rows end, the lowest bottom of any, as last drawn.
    pub fn content_bottom(&mut self) -> f32 {
        let mut bottom = 0.0f32;
        self.each_shown(|b| {
            bottom = (0..b.form.rows().len()).map(|i| b.form.rect_of_row(i).bottom()).fold(bottom, f32::max);
        });
        bottom
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_data::tests::scratch;
    use mdshared_ui::gfx::Gfx;
    use sprawl_shell::settings::Settings;

    #[test]
    fn live_alert_status_survives_opening_and_rebuilding_history_forms() {
        let history = crate::settings_host::section_index(Sec::History);
        let env = Env { alert_task: crate::alert_task::Task::fixture(|_| true), ..Env::demo() };
        let mut page = SettingsPage::new(Settings::default(), env, Store::Never, 0);
        page.take_alert_status("Windows couldn't schedule the alert task.");
        page.open(history);
        page.ensure(history, None);
        assert_eq!(page.built[history].as_ref().unwrap().group_description("Low space"), Some("Windows couldn't schedule the alert task."));
        page.open(0);
        page.take_alert_status("The alert task is scheduled.");
        page.remake();
        page.open(history);
        let group = crate::settings_data::place("alertLow").unwrap().1;
        page.ensure(history, Some(group));
        assert_eq!(page.one[&(history, group)].group_description("Low space"), Some("The alert task is scheduled."));
    }

    /// The page, over a settings file of its own, drawn once into a bitmap of `size` at `scale`.
    struct Rig {
        page: SettingsPage,
        gfx: Gfx,
        size: (f32, f32),
        scale: f32,
        root: Option<std::path::PathBuf>,
        _cleanup: crate::TestCleanup,
    }

    impl Rig {
        fn new(size: (f32, f32), scale: f32, dark: bool) -> Rig {
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let (root, file, cleanup) = scratch(&format!("page-{n}-{}-{}-{}", size.0, scale, dark));
            std::fs::write(&file, "settingsSchema=1\r\nkeepMe=1\r\n").unwrap();
            let mut page = SettingsPage::new(Settings::load_from(&file), Env::demo(), Store::File(file), 0);
            page.system_dark = dark;
            let gfx = Gfx::new();
            Rig { page, gfx, size, scale, root: Some(root), _cleanup: cleanup }
        }

        /// The window under its title row, as the window draws the page.
        fn area(&self) -> Rect {
            let title = mdshared_ui::chrome::TITLE_H;
            Rect::new(0.0, title, self.size.0, self.size.1 - title)
        }

        fn file(&self) -> std::path::PathBuf {
            let Store::File(file) = self.page.draft.store.clone() else { unreachable!() };
            file
        }

        fn draw(&mut self) {
            let (w, h) = self.size;
            let area = self.area();
            let mut bmp = mdshared_text::Bitmap::new((w * self.scale) as u32, (h * self.scale) as u32);
            let mut p = Painter::new(&mut bmp, &mut self.gfx, self.scale);
            self.page.draw(&mut p, area, false);
            self.page.draw(&mut p, area, false);
        }

        fn click(&mut self, at: Rect) -> Outcome {
            self.page.pointer_move(at.cx(), at.cy());
            self.page.press(at.cx(), at.cy(), Mods::default(), 1);
            let out = self.page.release(at.cx(), at.cy());
            self.draw();
            out
        }

        /// The switch of a row (at its right end).
        fn toggle(&mut self, key: &str) -> Outcome {
            let row = self.page.row_rect(key).expect("the row is on screen");
            self.click(Rect::new(row.right() - 40.0, row.y, 30.0, row.h))
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            if let Some(root) = self.root.take() {
                let _ = std::fs::remove_dir_all(root);
            }
        }
    }

    fn open(r: &mut Rig, sec: Sec) {
        r.page.open(Sec::ALL.iter().position(|s| *s == sec).unwrap());
        r.draw();
    }

    #[test]
    fn acrylic_motion_dropdown_preserves_the_displayed_form_on_its_first_frame() {
        use mdshared_ui::anim::{Animator, Clock, ManualClock, Snapshot};
        use mdshared_ui::frost::{Key, MARK, mark};
        use std::time::Duration;

        let mut r = Rig::new((1100.0, 710.0), 1.0, false);
        assert!(r.page.draft.pick_look("backdrop", 2));
        assert!(r.page.draft.pick_look("motion", 1));
        let style = r.page.theme_style();
        if !style.moves() { return; }
        r.page.open(crate::settings_host::section_index(Sec::Theme));
        r.page.pick_group(3);

        let page = crate::page::Page::new(false, false, &Settings::default(), false);
        let view = crate::page::View { w: r.size.0, h: r.size.1, active: true, maximized: false, caret_on: false, bar_active: false };
        let window = Rect::new(0.0, 0.0, view.w, view.h);
        let ground = page.pal.page;
        let clock = ManualClock::new();
        let mut anim = Animator::new();
        style.apply_motion_policy(&mut anim);
        anim.set_max_step(Duration::from_secs(1));
        let mut bmp = mdshared_text::Bitmap::new(view.w as u32, view.h as u32);
        let mut draw = |r: &mut Rig, ms| {
            clock.set(Duration::from_millis(ms));
            anim.begin_frame(clock.now());
            let mut p = Painter::new(&mut bmp, &mut r.gfx, 1.0);
            p.set_frost_key(Some(Key::new(ground, 64)));
            crate::settings_host::paint_with_background(&page, &mut r.page, &mut p, &view, Some(&mut anim), |p| {
                p.fill(window, ground);
                let rect = p.dev_rect(window);
                mark(p.bmp, rect);
            });
            anim.end_frame();
            bmp.clone()
        };
        let closed = draw(&mut r, 0);
        assert!(r.page.open_dropdown("motion"));
        let first = draw(&mut r, 1);
        let bounds = r.page.find_shown(|b| b.root_dropdown_bounds()).expect("Motion's dropdown was placed");
        let bounds = crate::within(bounds, window);
        let (x0, y0, x1, y1) = (bounds.x.round() as i32, bounds.y.round() as i32, bounds.right().round() as i32, bounds.bottom().round() as i32);
        let take = |bmp| Snapshot::take(bmp, x0, y0, x1, y1);
        assert!((y0..y1).any(|y| (x0..x1).any(|x| closed.pixels[(y as usize * closed.width as usize + x as usize) * 4 + 3] != MARK)),
            "the menu's footprint covers painted form pixels");
        assert!(take(&first) == take(&closed), "the first frame preserves the form under the dropdown");
        let middle = draw(&mut r, 85);
        let settled = draw(&mut r, 341);
        assert!(take(&middle) != take(&first) && take(&middle) != take(&settled), "the menu fades over the retained form");
    }

    #[test]
    fn settings_heading_shows_the_new_section_on_its_first_frame() {
        use mdshared_ui::anim::{Animator, Clock, ManualClock};
        use std::time::Duration;

        let mut r = Rig::new((1100.0, 710.0), 1.0, false);
        assert!(r.page.draft.pick_look("motion", 1));
        let style = r.page.theme_style();
        if style.motion == mdshared_ui::controls::surface::MotionStyle::None { return; }
        let clock = ManualClock::new();
        let mut anim = Animator::new();
        style.apply_motion_policy(&mut anim);
        anim.set_max_step(Duration::from_secs(1));
        let mut bmp = mdshared_text::Bitmap::new(1100, 710);
        let area = r.area();
        let (_, head, _, _, _) = SettingsPage::lay(area);
        let mut draw = |r: &mut Rig, ms, name| {
            clock.set(Duration::from_millis(ms));
            anim.begin_frame(clock.now());
            let mut p = Painter::new(&mut bmp, &mut r.gfx, 1.0);
            r.page.draw_animated(&mut p, area, false, Some(&mut anim), |_| {});
            anim.end_frame();
            if let Some(dir) = std::env::var_os("SPRAWL_THEME_FRAME_DIR") {
                bmp.write_png(&std::path::PathBuf::from(dir).join(name)).unwrap();
            }
            bmp.clone()
        };
        r.page.open(crate::settings_host::section_index(Sec::Theme));
        let theme = draw(&mut r, 0, "settings-theme-before.png");
        r.page.open(crate::settings_host::section_index(Sec::Scanning));
        let first = draw(&mut r, 1, "settings-scanning-first.png");
        let middle = draw(&mut r, 61, "settings-scanning-60ms.png");
        let scanning = draw(&mut r, 221, "settings-scanning-settled.png");
        let [red, green, blue] = r.page.palette().page;
        let ground = [blue, green, red];
        let mut changed = 0;
        for y in head.y as usize..head.bottom() as usize {
            for x in head.x as usize..head.right() as usize {
                let at = (y * first.width as usize + x) * 4;
                for (channel, bg) in ground.into_iter().enumerate() {
                    let i = at + channel;
                    let target = f32::from(scanning.pixels[i]);
                    let expected = f32::from(bg) + (target - f32::from(bg)) * 0.64;
                    assert!((f32::from(first.pixels[i]) - expected).abs() <= 2.0, "heading pixel {x},{y}");
                    changed += usize::from(first.pixels[i] != theme.pixels[i]);
                }
            }
        }
        assert!(changed > 0);
        assert!(middle.pixels != first.pixels && middle.pixels != scanning.pixels);
    }

    #[test]
    fn settings_remove_accepts_click_and_enter_on_the_first_frame_of_a_switch() {
        use crate::tabs::KeepEdit;
        use mdshared_ui::anim::{Animator, Clock, ManualClock};
        use std::time::Duration;

        let run = |motion, keyboard| {
            let mut r = Rig::new((1360.0, 860.0), 1.0, true);
            assert!(r.page.draft.pick_look("motion", motion));
            let clock = ManualClock::new();
            let mut anim = Animator::new();
            r.page.theme_style().apply_motion_policy(&mut anim);
            let mut bmp = mdshared_text::Bitmap::new(1360, 860);
            let area = r.area();
            let path = "D:\\Photos";
            for (ms, sec) in [(0, Sec::Cleaning), (1, Sec::Scanning), (2, Sec::Cleaning)] {
                r.page.open(crate::settings_host::section_index(sec));
                clock.set(Duration::from_millis(ms));
                anim.begin_frame(clock.now());
                let mut p = Painter::new(&mut bmp, &mut r.gfx, 1.0);
                r.page.draw_animated(&mut p, area, false, Some(&mut anim), |_| {});
                anim.end_frame();
                if ms == 0 && keyboard {
                    let focused = r.page.find_shown(|b| {
                        let id = b.slots.iter().position(|s| *s == Slot::KeepItem(path.into()))? as u32 + 1;
                        b.form.focus_row(id);
                        Some(())
                    });
                    assert!(focused.is_some());
                }
            }
            let at = keep_remove_button(&mut r.page, path).expect("Remove is on the first frame");
            let outcome = if keyboard {
                r.page.key_press(&mdshared_ui::host::KeyPress { name: Some(KeyName::Enter),
                    mods: Mods::default(), text: None, repeat: false })
            } else {
                press_at(&mut r, at, 1)
            };
            assert_eq!(outcome, Outcome::Keep(KeepEdit::Remove(path.into())));
            at
        };
        for keyboard in [false, true] {
            assert_eq!(run(1, keyboard), run(2, keyboard), "Lively and None use the same hit rectangle");
        }
    }

    /// History on disk's row as the form has it: the button's words (empty while a worker runs:
    /// its pill is there instead; None for the row with no button), and the paragraph under it,
    /// as one text and as the lines it wrapped into.
    struct HistoryRow {
        button: Option<String>,
        help: String,
        text: String,
        lines: Vec<String>,
        /// How many rows stand between the row and the next heading: the paragraph alone.
        under: usize,
    }

    fn history_row(p: &mut SettingsPage) -> HistoryRow {
        use mdshared_ui::settings::Row;
        let mut found = None;
        p.each_shown(|b| {
            let rows = b.form.rows();
            let Some(at) = rows.iter().position(|r| matches!(r, Row::Action { label, .. } | Row::Text { label, .. } if label == "History on disk")) else { return };
            let (button, help) = match &rows[at] {
                Row::Action { button, .. } => (Some(button.clone()), String::new()),
                Row::Text { help, .. } => (None, help.clone()),
                _ => unreachable!(),
            };
            let under = rows[at + 1..].iter().take_while(|r| !matches!(r, Row::Header(_)))
                .filter(|row| row.id().is_some_and(|id| b.slot(id).is_some())).count();
            let id = rows[at + 1].id().expect("the paragraph follows the row");
            let (text, lines) = b.paragraph_content(id).expect("wrapped help");
            found = Some(HistoryRow { button, help, text: text.to_string(), lines: lines.to_vec(), under });
        });
        found.expect("the History on disk row is shown")
    }

    /// The page's History on disk workers, waited for and taken in.
    fn history_done(r: &mut Rig) {
        let h = &mut r.page.draft.history;
        for job in std::mem::take(&mut h.counts).into_iter().chain(std::mem::take(&mut h.clears)) {
            job.join().unwrap();
        }
        assert!(r.page.history_poll());
        r.draw();
    }

    const HELP: &str = "Clear deletes every saved snapshot; scans you make later are kept again if history is on.";

    /// A store of the test's own with scans of `names` saved, and the page on it.
    fn history_rig(names: &[&str]) -> (Rig, std::path::PathBuf, std::path::PathBuf) {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        let root = r.root.clone().unwrap();
        let base = root.join("Local").join("Sprawl").join("snapshots");
        for name in names {
            save_scan(&root, &base, name, 600);
        }
        r.page.draft.history = crate::settings_data::HistoryLink { base: Some(base.clone()), ..Default::default() };
        (r, root, base)
    }

    /// The scanned folders History holds, as the store spells them.
    fn scanned(base: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut roots: Vec<_> = sprawl_advisor::history::list(base).into_iter().map(|e| e.root).collect();
        roots.sort();
        roots.dedup();
        roots
    }

    /// Saves a scan of folder `name` under `root`; the folder as the scan spells it (the long
    /// form, where a CI runner's TEMP is an 8.3 short path).
    fn save_scan(root: &std::path::Path, base: &std::path::Path, name: &str, ago: u64) -> std::path::PathBuf {
        let data = root.join(name);
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("f.bin"), name.as_bytes()).unwrap();
        let tree = sprawl_core::scan(&data, |_| {}).unwrap();
        sprawl_advisor::history::prepare(&tree, std::time::SystemTime::now() - std::time::Duration::from_secs(ago), false).save(base, u64::MAX).unwrap();
        tree.root_path
    }

    fn clear_button(r: &mut Rig) -> Rect {
        let row = r.page.row_rect("historyDisk").unwrap();
        Rect::new(row.right() - 60.0, row.y, 40.0, row.h)
    }

    /// Settings > History > History on disk on a store of the test's own: counted when the
    /// section opens; the first press of Clear counts again and arms on that count, so the
    /// confirmation includes what was saved since; anything else pressed forgets it; the second
    /// press deletes what was confirmed, says so and counts again. The help line is always
    /// there, the rest under it in the same block; with nothing to clear, what History holds
    /// stays under the label.
    #[test]
    fn clear_history_counts_again_asks_twice_says_what_goes_and_clears_it() {
        let (mut r, root, base) = history_rig(&["a", "b"]);
        r.page.draft.history.gap = std::time::Duration::ZERO;
        open(&mut r, Sec::History);
        assert_eq!(history_row(&mut r.page).button, None, "no button while History is being counted");
        history_done(&mut r);
        let row = history_row(&mut r.page);
        assert_eq!((row.button.as_deref(), row.text.as_str(), row.under), (Some("Clear"), HELP, 1));
        // saved after the section counted: the first press counts again
        let c = save_scan(&root, &base, "c", 300);
        let button = clear_button(&mut r);
        r.click(button);
        assert!(r.page.draft.history.disk.arming());
        assert_eq!(history_row(&mut r.page).button.as_deref(), Some(""), "Counting... in the button's place, not pressable");
        history_done(&mut r);
        let row = history_row(&mut r.page);
        assert_eq!(row.button.as_deref(), Some("Press again to delete them all"));
        let (help, confirm) = row.text.split_once('\n').unwrap();
        assert_eq!(help, HELP, "the help line stays");
        let roots = scanned(&base);
        assert_eq!(roots.len(), 3);
        assert!(roots.contains(&c), "the folders as the scans spell them");
        let folders = format!("{}, {} and {}", roots[0].display(), roots[1].display(), roots[2].display());
        assert!(confirm.starts_with("Deletes 3 snapshots, ") && confirm.ends_with(&format!("They are the History of {folders}.")), "{confirm}");
        assert_eq!(row.under, 1, "one block under the row");
        // another press forgets it
        r.toggle("snapshots");
        let row = history_row(&mut r.page);
        assert_eq!((row.button.as_deref(), row.text.as_str()), (Some("Clear"), HELP), "forgotten");
        assert_eq!(sprawl_advisor::history::list(&base).len(), 3, "nothing deleted");
        // twice: cleared, said, and counted again
        let button = clear_button(&mut r);
        r.click(button);
        history_done(&mut r);
        r.click(button);
        assert!(r.page.draft.history.disk.clearing());
        assert_eq!(history_row(&mut r.page).button.as_deref(), Some(""), "Clearing... in the button's place; the label is not greyed");
        history_done(&mut r);
        assert!(sprawl_advisor::history::list(&base).is_empty());
        let row = history_row(&mut r.page);
        assert_eq!(row.button, None, "nothing left to clear");
        assert_eq!(row.help, "0 snapshots, 0 bytes", "what History holds, under the label as before");
        assert_eq!(row.text, format!("{HELP}\nDeleted 3 snapshots of History."));
    }

    /// History holds only files in a folder it can't place: no Clear (it would delete none),
    /// and the block says where they are.
    #[test]
    fn only_files_history_cannot_place_show_no_clear_and_say_where() {
        let (mut r, root, base) = history_rig(&[]);
        let stray = base.join("0123456789abcdef");
        std::fs::create_dir_all(&stray).unwrap();
        std::fs::write(stray.join("root.txt"), root.join("elsewhere").display().to_string()).unwrap();
        std::fs::write(stray.join("1700000000.fo.dtsn"), b"whose?").unwrap();
        open(&mut r, Sec::History);
        history_done(&mut r);
        let row = history_row(&mut r.page);
        assert_eq!(row.button, None, "nothing Clear would delete");
        assert!(row.help.starts_with("1 snapshot"), "{}", row.help);
        let (help, note) = row.text.split_once('\n').unwrap();
        assert_eq!(help, HELP);
        assert!(note.starts_with("Nothing to clear: 1 snapshot file in ") && note.contains("0123456789abcdef"), "{note}");
        assert_eq!(row.under, 1, "one block under the row");
    }

    /// Every press that 1.0.16 lets forget Clear's first press forgets it here: a setting, Save
    /// (its button and Ctrl+S), Reset, Cancel, Back, typing in Find, another section or group.
    #[test]
    fn every_other_press_forgets_clear_historys_first_press() {
        use sprawl_advisor::history::Counted;
        use sprawl_shell::history_disk::HistoryDisk;
        let ctrl_s = |p: &mut SettingsPage| { p.key(&KeyName::Char('s'), Mods { ctrl: true, ..Mods::default() }, None); };
        type Press<'a> = (&'a str, &'a dyn Fn(&mut Rig));
        let presses: [Press; 10] = [
            ("a setting", &|r| { r.toggle("snapshots"); }),
            ("Save", &|r| { r.page.hit_done(Hit::Save); }),
            ("Ctrl+S", &|r| ctrl_s(&mut r.page)),
            ("Reset", &|r| { r.page.hit_done(Hit::Reset); }),
            ("Cancel", &|r| { r.page.hit_done(Hit::Cancel); }),
            ("Back to Sprawl", &|r| { r.page.hit_done(Hit::Back); }),
            ("typing in Find", &|r| r.page.find_text("snap")),
            ("another section", &|r| { r.page.hit_done(Hit::Section(0)); }),
            ("another group", &|r| { r.page.hit_done(Hit::Sub(1)); }),
            ("Save while nothing changed", &|r| { r.page.save(); }),
        ];
        for (what, press) in presses {
            let mut r = Rig::new((1360.0, 860.0), 1.0, true);
            open(&mut r, Sec::History);
            r.page.draft.history.disk = HistoryDisk::picture_armed(Counted::stand_in(2, 20, vec![std::path::PathBuf::from(r"D:\Data")], Vec::new()));
            r.page.remake();
            r.draw();
            assert_eq!(history_row(&mut r.page).button.as_deref(), Some("Press again to delete them all"));
            press(&mut r);
            assert!(!r.page.draft.history.disk.armed(), "{what} forgets the first press");
        }
    }

    /// The second click of a double-click, and a held key's repeat, never clear; a press after
    /// the double-click time does.
    #[test]
    fn a_double_click_or_a_held_enter_does_not_clear_history() {
        let (mut r, _, base) = history_rig(&["a"]);
        r.page.draft.history.gap = std::time::Duration::from_secs(30);
        open(&mut r, Sec::History);
        history_done(&mut r);
        let button = clear_button(&mut r);
        r.click(button);
        history_done(&mut r);
        assert!(r.page.draft.history.disk.armed());
        r.click(button);
        assert!(r.page.draft.history.clears.is_empty() && r.page.draft.history.disk.armed(), "the double-click's second click is ignored");
        // the keyboard on the button: a held Enter's repeat is ignored, a fresh press (once the
        // double-click time is over) clears
        let id = r.page.built[r.page.sec].as_ref().unwrap().id_of("historyDisk").unwrap();
        r.page.built[r.page.sec].as_mut().unwrap().form.focus_row(id);
        r.page.draft.history.gap = std::time::Duration::ZERO;
        r.page.key_held(&KeyName::Enter, Mods::default(), None, true);
        assert!(r.page.draft.history.clears.is_empty() && r.page.draft.history.disk.armed(), "a held key's repeat is ignored");
        r.draw();
        r.page.built[r.page.sec].as_mut().unwrap().form.focus_row(id);
        r.page.key_held(&KeyName::Enter, Mods::default(), None, false);
        assert!(r.page.draft.history.disk.clearing(), "a fresh Enter clears");
        history_done(&mut r);
        assert!(sprawl_advisor::history::list(&base).is_empty());
    }

    /// Every state of History on disk at the first window size and the smallest, in both looks
    /// and scales: the explanation is one block that wraps into its card (no line of it wider
    /// than the card, no line between its lines), and the section needs no scrollbar.
    #[test]
    fn every_history_on_disk_state_fits_its_card_without_a_scrollbar() {
        for size in [(1360.0, 860.0), crate::page::MIN_SIZE] {
            for dark in [true, false] {
                for scale in [1.0, 1.5] {
                    for step in crate::settings_host::HISTORY_STEPS.iter().copied().chain([""]) {
                        let mut r = Rig::new(size, scale, dark);
                        crate::settings_host::picture_history(&mut r.page, step);
                        open(&mut r, Sec::History);
                        r.draw();
                        let row = history_row(&mut r.page);
                        assert_eq!(row.under, 1, "{step} {size:?}: one block under the row");
                        assert!(!row.lines.is_empty() && row.lines.len() >= row.text.lines().count(), "{step}: {:?}", row.lines);
                        let squeeze = |t: &str| t.split_whitespace().collect::<String>();
                        assert_eq!(squeeze(&row.lines.join(" ")), squeeze(&row.text), "{step}: every word shown");
                        let room = r.page.row_rect("historyDisk").unwrap().w - 28.0;
                        let mut gfx = Gfx::new();
                        let mut bmp = mdshared_text::Bitmap::new(8, 8);
                        let mut p = Painter::new(&mut bmp, &mut gfx, scale);
                        for l in &row.lines {
                            assert!(p.measure(Face::Ui, 12.0, l) <= room + 0.5, "{step} {size:?} {scale}: {l:?} is cut");
                        }
                        assert!(!r.page.scrolls(), "{step} {size:?} {dark} {scale} has a scrollbar");
                    }
                }
            }
        }
    }

    /// A picture's page has no snapshots folder: its first press of Clear is refused, says so,
    /// and nothing is counted or deleted.
    #[test]
    fn a_pictures_clear_history_is_refused_at_the_first_press() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, false);
        open(&mut r, Sec::History);
        assert_eq!(history_row(&mut r.page).button.as_deref(), Some("Clear"));
        assert!(r.page.draft.history.counts.is_empty(), "nothing to count");
        r.page.pressed(Some(&Slot::Act(Act::HistoryClear)), None);
        r.draw();
        assert_eq!(history_row(&mut r.page).button.as_deref(), Some("Clear"), "not armed");
        assert!(r.page.draft.history.counts.is_empty() && r.page.draft.history.clears.is_empty() && !r.page.draft.history.disk.armed());
        assert_eq!(r.page.note.as_ref().map(|n| n.0.as_str()), Some("Clear can't run: Sprawl has no snapshots folder here, so there is nothing to clear."));
    }

    #[test]
    fn all_nine_sections_fit_at_the_first_window_size_with_no_scrollbar_in_both_looks_and_scales() {
        for dark in [true, false] {
            for scale in [1.0, 1.5] {
                let mut r = Rig::new((1360.0, 860.0), scale, dark);
                for (i, sec) in Sec::ALL.iter().enumerate() {
                    r.page.open(i);
                    r.draw();
                    assert!(r.page.shows_all(), "{sec:?} shows every group at once ({dark}, {scale})");
                    assert!(!r.page.scrolls(), "{sec:?} has no scrollbar ({dark}, {scale})");
                    let body = r.page.geo.body;
                    assert!(r.page.content_bottom() <= body.bottom() + 0.5, "{sec:?} ends at {} of {}", r.page.content_bottom(), body.bottom());
                }
            }
        }
    }

    #[test]
    fn at_the_smallest_window_every_group_of_every_section_is_shown_without_a_scrollbar() {
        let size = crate::page::MIN_SIZE;
        let mut too_tall = Vec::new();
        for scale in [1.0, 1.5] {
            let mut r = Rig::new(size, scale, true);
            for (i, sec) in Sec::ALL.iter().enumerate() {
                r.page.open(i);
                r.draw();
                let groups = r.page.group_names().len();
                for g in 0..groups {
                    r.page.group = g;
                    r.draw();
                    if r.page.scrolls() {
                        too_tall.push(format!("{sec:?} group {g} at {scale}"));
                    }
                }
            }
        }
        assert!(too_tall.is_empty(), "scroll at the smallest window: {too_tall:?}");
    }

    #[test]
    fn a_window_too_small_for_a_section_shows_one_group_and_the_rail_picks_the_next() {
        let mut r = Rig::new(crate::page::MIN_SIZE, 1.0, true);
        open(&mut r, Sec::Cleaning);
        assert!(!r.page.shows_all());
        assert_eq!(r.page.group(), 0);
        // the rail's rows: the nine sections, then under the open one its six groups
        assert_eq!(r.page.rail_rects().len(), 9 + 6);
        let keep = r.page.group_rect(1);
        r.click(keep);
        assert_eq!(r.page.group(), 1);
        let at = (r.page.section(), r.page.group());
        assert!(matches!(r.page.one[&at].form.rows().first(), Some(mdshared_ui::settings::Row::Header(h)) if h == "Keep list"), "the Keep list is the group on screen");
        assert!(r.page.row_rect("recycleOwn").is_none(), "and Cleanup choices is not");
    }

    #[test]
    fn a_click_on_the_rail_opens_the_section() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.draw();
        let search = r.page.section_rect(Sec::ALL.iter().position(|s| *s == Sec::Search).unwrap());
        r.click(search);
        assert_eq!(Sec::ALL[r.page.section()], Sec::Search);
        assert!(r.page.row_rect("searchHistory").is_some());
        assert!(r.page.row_rect("decimal").is_none(), "General's rows are gone");
    }

    #[test]
    fn a_change_is_a_draft_until_save_and_cancel_throws_it_away() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::General);
        assert_eq!(r.page.value("decimal"), "0");
        r.toggle("decimal");
        assert_eq!(r.page.value("decimal"), "1", "the switch is in the draft");
        assert!(r.page.draft.dirty());
        let Store::File(file) = r.page.draft.store.clone() else { unreachable!() };
        assert!(!std::fs::read_to_string(&file).unwrap().contains("decimal"), "nothing is written before Save");
        // Cancel: the draft is as it was, and the page is left
        let cancel = r.page.button_rect("cancel");
        assert_eq!(r.click(cancel), Outcome::Closed);
        assert_eq!(r.page.value("decimal"), "0");
        assert!(!r.page.draft.dirty());
        // again, and Save
        open(&mut r, Sec::General);
        r.toggle("decimal");
        let save = r.page.button_rect("save");
        assert_eq!(r.click(save), Outcome::Saved(vec!["decimal"]));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("decimal=1") && text.contains("keepMe=1"), "{text}");
        assert!(!r.page.draft.dirty());
        assert_eq!(r.page.note().map(|n| n.0), Some("Saved 1 setting."));
        // Back with a change not saved stays, and says so
        r.toggle("decimal");
        let back = r.page.button_rect("back");
        assert_eq!(r.click(back), Outcome::Redraw);
        assert!(r.page.note().is_some_and(|(t, bad)| bad && t.contains("not saved")));
    }

    #[test]
    fn a_value_that_cannot_be_saved_is_shown_in_its_group_and_nothing_is_written() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.page.draft.set("tuneLaterDays", "9999");
        r.draw();
        let out = r.page.save();
        assert_eq!(out, Outcome::Redraw);
        assert_eq!(Sec::ALL[r.page.section()], Sec::Cleaning, "the page went to the setting");
        assert!(r.page.note().is_some_and(|(t, bad)| bad && t.contains("whole number from 1 to 365")));
        let Store::File(file) = r.page.draft.store.clone() else { unreachable!() };
        assert!(!std::fs::read_to_string(&file).unwrap().contains("tuneLaterDays"));
    }

    #[test]
    fn reset_this_section_stages_its_defaults_and_save_keeps_them() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        std::fs::write(r.file(), "settingsSchema=1\r\noHeader=0\r\ndecimal=1\r\n").unwrap();
        r.page = SettingsPage::new(Settings::load_from(&r.file()), Env::demo(), Store::File(r.file()), 0);
        open(&mut r, Sec::General);
        assert_eq!((r.page.value("oHeader"), r.page.value("decimal")), ("0", "1"));
        let reset = r.page.button_rect("reset");
        r.click(reset);
        assert_eq!((r.page.value("oHeader"), r.page.value("decimal")), ("1", "0"));
        assert!(!std::fs::read_to_string(r.file()).unwrap().contains("decimal=0"), "staged, not written");
        let save = r.page.button_rect("save");
        assert_eq!(r.click(save), Outcome::Saved(vec!["decimal", "oHeader"]));
        let text = std::fs::read_to_string(r.file()).unwrap();
        assert!(text.contains("oHeader=1") && text.contains("decimal=0"), "{text}");
    }

    /// In a window that shows one group at a time, Reset resets that group, as the WinUI front
    /// end's Reset this section does (Astra R04).
    #[test]
    fn reset_in_a_small_window_resets_the_group_on_screen_only() {
        let mut r = Rig::new(crate::page::MIN_SIZE, 1.0, true);
        r.page.draft.set("recycleOwn", "0");
        r.page.draft.set("tuneLaterDays", "45");
        open(&mut r, Sec::Cleaning);
        assert!(!r.page.shows_all() && r.page.group() == 0);
        assert!(r.page.row_rect("recycleOwn").is_some(), "Cleanup choices is on screen");
        let reset = r.page.button_rect("reset");
        r.click(reset);
        assert_eq!(r.page.value("recycleOwn"), "1", "the group on screen is reset");
        assert_eq!(r.page.value("tuneLaterDays"), "45", "Advisor rules, not on screen, is not");
        assert!(r.page.note().is_some_and(|(t, _)| t.starts_with("Cleanup choices is back")));
    }

    /// The button of row `key` in the section on screen, as drawn.
    fn button_of(r: &mut Rig, key: &str) -> Rect {
        let b = r.page.built[r.page.section()].as_ref().expect("the section is built");
        let id = b.id_of(key).expect("the row is in the section");
        let i = b.form.rows().iter().position(|row| row.id() == Some(id)).unwrap();
        let at = b.form.control_rect(i);
        assert!(at.w > 0.0, "{key}: its button is drawn");
        at
    }

    /// Restore preference defaults, as 1.0.16's `PfB_resetAll`: not asked first, every
    /// preference's default and the Theme page's own staged (the light or dark shown at once),
    /// the administrator switches left as they are unless Sprawl is elevated. Save writes them,
    /// and keeps the program folders and every key the page does not know.
    #[test]
    fn restore_preference_defaults_stages_every_default_and_save_keeps_the_rest() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        std::fs::write(r.file(), "settingsSchema=1\r\nkeepMe=1\r\noHeader=0\r\ndecimal=1\r\ntuneLaterDays=45\r\ntheme=2\r\noTreemap=0\r\nprogramFolders=D:\\Programs\r\nalertLow=1\r\n").unwrap();
        let mut env = Env::demo();
        env.admin = vec![("adminShellMenu", true)];
        r.page = SettingsPage::new(Settings::load_from(&r.file()), env, Store::File(r.file()), 0);
        r.page.draft.apply_preset(1);
        assert_ne!(*r.page.draft.picks(), sprawl_shell::theme_options::Picks::default());
        open(&mut r, Sec::Data);
        let restore = button_of(&mut r, settings_data::RECOVERY);
        assert_eq!(r.click(restore), Outcome::Mode(0), "Like Windows, shown at once");
        assert!(r.page.asking().is_none(), "nothing is asked, as in 1.0.16");
        assert_eq!(r.page.note(), Some((format!("{RESTORED}{RESTORED_ADMIN}").as_str(), false)));
        let v = |k| r.page.value(k).to_string();
        assert_eq!((v("oHeader"), v("decimal"), v("tuneLaterDays"), v("theme"), v("oTreemap")), ("1".into(), "0".into(), "30".into(), "0".into(), "1".into()));
        assert_eq!(v("programFolders"), "D:\\Programs", "not a preference");
        assert_eq!(v("adminShellMenu"), "1", "not elevated: unchanged");
        assert_eq!(v("alertLow"), "0", "restored to the alert default");
        assert_eq!(*r.page.draft.picks(), sprawl_shell::theme_options::Picks::default());
        assert!(r.page.draft.custom().is_none());
        assert!(!std::fs::read_to_string(r.file()).unwrap().contains("decimal=0"), "staged, not written");
        let Outcome::Saved(keys) = r.page.save() else { panic!("saved: {:?}", r.page.note()) };
        assert!(keys.contains(&"oHeader") && keys.contains(&"decimal") && keys.contains(&"oTreemap"), "{keys:?}");
        let saved = Settings::load_from(&r.file());
        assert_eq!((saved.get("keepMe"), saved.get("programFolders")), (Some("1"), Some("D:\\Programs")), "kept");
        assert_eq!((saved.bool("oHeader"), saved.bool("decimal"), saved.bool("oTreemap")), (Some(true), Some(false), Some(true)));
        assert_eq!(saved.num("tuneLaterDays"), Some(30.0));
        // elevated, the administrator switches go back to their defaults too, and nothing more
        // is said of them
        let mut env = Env::demo();
        env.elevated = true;
        env.admin = vec![("adminShellMenu", true)];
        r.page = SettingsPage::new(Settings::load_from(&r.file()), env, Store::File(r.file()), 0);
        assert_eq!(r.page.restore_defaults(), Outcome::Mode(0));
        assert_eq!(r.page.value("adminShellMenu"), "0");
        assert_eq!(r.page.note(), Some((RESTORED, false)));
        // Cancel keeps the preferences
        let _ = r.page.cancel();
        assert_eq!(r.page.value("adminShellMenu"), "1");
    }

    /// Back to Sprawl's own and the Theme section's Reset are a full reset: a 2.1 option set to
    /// something else goes back too, and Sprawl's preset is the one lit.
    #[test]
    fn back_to_sprawls_own_resets_the_2_1_theme_options_too() {
        let own = sprawl_shell::theme_options::Picks::default();
        for reset in [SettingsPage::back_to_own as fn(&mut SettingsPage) -> Outcome, SettingsPage::reset_section] {
            let mut r = Rig::new((1360.0, 860.0), 1.0, true);
            std::fs::write(r.file(), "settingsSchema=1\r\nlook.corners=pills\r\n").unwrap();
            r.page = SettingsPage::new(Settings::load_from(&r.file()), Env::demo(), Store::File(r.file()), 0);
            open(&mut r, Sec::Theme);
            assert_ne!(r.page.draft.preset(), 0, "pills: not Sprawl's own");
            assert_eq!(reset(&mut r.page), Outcome::Mode(0));
            assert_eq!(r.page.draft.picks().name("corners"), own.name("corners"));
            assert_eq!(*r.page.draft.picks(), own);
            assert_eq!(r.page.draft.preset(), 0, "Sprawl's preset lit");
        }
    }

    #[test]
    fn restore_resets_saved_and_draft_theme_options() {
        use sprawl_shell::theme_options::{OPTS, Picks, index_of};
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        let mut ini = String::from("settingsSchema=1\r\ntheme=2\r\n");
        for option in OPTS.iter().filter(|o| o.key != "mode") {
            let changed = (index_of(option, None) + 1) % option.choices.len();
            ini.push_str(&format!("look.{}={}\r\n", option.key, option.choices[changed].0));
        }
        std::fs::write(r.file(), ini).unwrap();
        r.page = SettingsPage::new(Settings::load_from(&r.file()), Env::demo(), Store::File(r.file()), 0);
        let own = Picks::default();
        assert!(r.page.draft.pick_look("motion", 2));
        assert_eq!(r.page.restore_defaults(), Outcome::Mode(0));
        assert_eq!(r.page.draft.picks(), &own);
        let Outcome::Saved(_) = r.page.save() else { panic!("saved: {:?}", r.page.note()) };
        let saved = Settings::load_from(&r.file());
        assert_eq!(Picks::from_settings(|key| saved.get(key)), own);
        assert_eq!(saved.get("theme"), Some("0"));
    }

    /// Clear recent searches now asks the window to clear them, and shows what it did: the
    /// count under the label, and the bar's line (or why not, as a problem).
    #[test]
    fn clear_recent_searches_asks_the_window_and_shows_what_it_did() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::Search);
        let clear = button_of(&mut r, "recentSearches");
        assert_eq!(r.click(clear), Outcome::ClearRecent);
        r.page.recent_cleared(Ok(0));
        assert_eq!(r.page.draft.env.recent, Some(0));
        assert_eq!(r.page.note(), Some((RECENT_CLEARED, false)));
        assert!(!r.page.draft.dirty(), "nothing for Save: it acted at once");
        r.page.recent_cleared(Err(sprawl_shell::reg_backups::WRITES_NOTHING.into()));
        assert_eq!(r.page.note(), Some((sprawl_shell::reg_backups::WRITES_NOTHING, true)));
        assert_eq!(r.page.draft.env.recent, Some(0), "the count stays as it was");
    }

    #[test]
    fn find_a_setting_names_it_and_jumps_to_its_row() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::General);
        r.page.find_text("recycle bin");
        assert_eq!(r.page.hits()[0].2, "recycleOwn");
        r.draw();
        assert!(r.page.geo.results.len() == r.page.hits().len() && !r.page.geo.results.is_empty(), "the results are listed");
        // a click on the first result opens Cleaning and puts the keyboard on the row
        let first = r.page.geo.results[0];
        r.click(first);
        assert_eq!(Sec::ALL[r.page.section()], Sec::Cleaning);
        assert!(r.page.hits().is_empty() && r.page.find.text().is_empty(), "the box is clear again");
        let at = r.page.built[r.page.section()].as_ref().unwrap();
        let id = at.id_of("recycleOwn").unwrap();
        assert_eq!(at.form.focus_id(), Some(id));
        // the Theme page's options are found as well
        r.page.find_text("corners");
        r.page.key(&KeyName::Enter, Mods::default(), None);
        assert_eq!(Sec::ALL[r.page.section()], Sec::Theme);
        // and Ctrl+F puts the keyboard in the box
        r.page.key(&KeyName::Char('f'), Mods { ctrl: true, ..Mods::default() }, None);
        assert_eq!(r.page.focus, Focus::Find);
    }

    /// The Theme page draws four forms side by side: a click goes to the form it lands on, so
    /// Light or dark (in Colour, not the first form drawn) opens and takes a pick.
    #[test]
    fn the_light_or_dark_pick_is_made_on_the_wide_theme_page_and_shows_at_once() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::Theme);
        assert!(r.page.dark());
        assert_eq!(r.page.theme.as_ref().unwrap().shown().len(), 4, "the wide layout: all four forms");
        // the Mode dropdown, clicked: its menu opens
        let at = r.page.row_rect(MODE_KEY).expect("Light or dark is on screen");
        let control = {
            let t = r.page.theme.as_mut().unwrap();
            t.each(&mut |b: &mut Built| {
                let id = b.id_of(MODE_KEY)?;
                let i = b.form.rows().iter().position(|row| row.id() == Some(id))?;
                Some(b.form.control_rect(i))
            })
            .unwrap()
        };
        assert!(at.contains(control.cx(), control.cy()));
        r.click(control);
        let open_in = r.page.theme.as_mut().unwrap().each(&mut |b: &mut Built| (b.id_of(MODE_KEY).is_some() && b.form.popup_open()).then_some(()));
        assert!(open_in.is_some(), "the menu of Light or dark is open");
        // Down to Light, Enter: the draft and the page take it at once
        assert_eq!(r.page.key(&KeyName::Down, Mods::default(), None), Outcome::Redraw);
        let out = r.page.key(&KeyName::Enter, Mods::default(), None);
        assert_eq!(out, Outcome::Mode(1));
        assert_eq!(r.page.draft.get(MODE_KEY), "1");
        assert!(!r.page.dark(), "Light is the page's own pick");
        r.page.draft.set(MODE_KEY, "0");
        r.page.system_dark = false;
        assert!(!r.page.dark(), "Like Windows follows the system");
        r.page.draft.set(MODE_KEY, "1");
        r.draw();
        assert_eq!(r.page.draft.changed().iter().map(|p| p.key).collect::<Vec<_>>(), [MODE_KEY]);
    }

    /// Clicks the dropdown of Theme option `key`, moves down `downs` choices and presses Enter.
    fn pick_look(r: &mut Rig, key: &str, downs: usize) -> Outcome {
        let control = r
            .page
            .theme
            .as_mut()
            .unwrap()
            .each(&mut |b: &mut Built| {
                let id = b.look_id(key)?;
                let i = b.form.rows().iter().position(|row| row.id() == Some(id))?;
                Some(b.form.control_rect(i))
            })
            .expect("the option is on screen");
        r.click(control);
        for _ in 0..downs {
            r.page.key(&KeyName::Down, Mods::default(), None);
        }
        let out = r.page.key(&KeyName::Enter, Mods::default(), None);
        r.draw();
        out
    }

    /// The options that make colours are live: the pick shows at once in the page's own colours,
    /// and Save writes the keys the WinUI front end reads.
    #[test]
    fn a_colour_option_picked_shows_at_once_and_saves_as_a_look_key() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::Theme);
        let was = r.page.palette();
        // Surfaces: Tinted, Down to Black
        assert_eq!(pick_look(&mut r, "surfaces", 1), Outcome::Redraw);
        assert_eq!(r.page.draft.picks().name("surfaces"), "black");
        let now = r.page.palette();
        assert_eq!(now.page, mdshared_ui::gfx::rgb(0x000000), "a black page");
        assert_ne!(now.page, was.page);
        // Accent: Windows accent, Down to Azure
        assert_eq!(pick_look(&mut r, "accent", 1), Outcome::Redraw);
        assert_eq!(r.page.draft.picks().name("accent"), "azure");
        assert_ne!(r.page.palette().accent, now.accent);
        // the settings file holds nothing until Save
        assert!(!std::fs::read_to_string(r.file()).unwrap().contains("look."));
        let save = r.page.button_rect("save");
        assert_eq!(r.click(save), Outcome::Saved(vec!["look"]));
        let text = std::fs::read_to_string(r.file()).unwrap();
        assert!(text.contains("look.surfaces=black") && text.contains("look.accent=azure") && text.contains("keepMe=1"), "{text}");
        assert!(!text.contains("look.corners"), "an option that did not change is not written: {text}");
        // a page opened again over the file shows the pick
        let again = SettingsPage::new(Settings::load_from(&r.file()), Env::demo(), Store::File(r.file()), 0);
        assert_eq!(again.draft.picks().name("surfaces"), "black");
    }

    /// The control of Theme option `key` as last drawn.
    fn look_control(r: &mut Rig, key: &str) -> Rect {
        r.page
            .theme
            .as_mut()
            .unwrap()
            .each(&mut |b: &mut Built| {
                let id = if key == "mode" { b.id_of(MODE_KEY) } else { b.look_id(key) }?;
                let i = b.form.rows().iter().position(|row| row.id() == Some(id))?;
                Some(b.form.control_rect(i))
            })
            .expect("the option is on screen")
    }

    /// The page as drawn now, in a bitmap.
    fn pixels(r: &mut Rig) -> mdshared_text::Bitmap {
        let (w, h) = r.size;
        let area = r.area();
        let mut bmp = mdshared_text::Bitmap::new((w * r.scale) as u32, (h * r.scale) as u32);
        let mut p = Painter::new(&mut bmp, &mut r.gfx, r.scale);
        r.page.draw(&mut p, area, false);
        bmp
    }

    fn pixel(bmp: &mdshared_text::Bitmap, x: f32, y: f32) -> [u8; 3] {
        let i = (y as usize * bmp.width as usize + x as usize) * 4;
        [bmp.pixels[i + 2], bmp.pixels[i + 1], bmp.pixels[i]]
    }

    /// A dropdown open in the Colour card hangs over the Shape card under it, whole and framed,
    /// and the pointer's events go to it, not to the card below.
    #[test]
    fn a_dropdown_open_in_the_wide_layout_hangs_over_the_card_below_it() {
        for key in ["folders", "surfaces", "risks"] {
            let mut r = Rig::new((1360.0, 860.0), 1.0, true);
            open(&mut r, Sec::Theme);
            let control = look_control(&mut r, key);
            let shape = look_control(&mut r, "corners");
            r.click(control);
            let n = sprawl_shell::theme_options::opt(key).unwrap().choices.len();
            let t = r.page.theme.as_ref().unwrap();
            assert!(t.shown().len() == 4 && r.page.theme.as_ref().unwrap().shown().len() == 4);
            let bmp = pixels(&mut r);
            let popup = r.page.palette().popup;
            // the list's right-hand end of every item, one at a time down the list, is the popup's
            // own colour (the items are 28 px high from 4 px under the control), also where
            // it is over the Shape card
            let x = control.right() - 14.0;
            let card = look::ink(true).card;
            let card = r.page.colors().1.card.max(card).min(r.page.colors().1.card);
            let mut over_shape = 0;
            let mut on_popup = 0;
            for k in 0..n {
                let y = control.bottom() + 4.0 + 28.0 * (k as f32 + 0.5);
                let at = pixel(&bmp, x, y);
                assert_ne!(at, card, "{key}: item {k} at y {y} is not under the Shape card");
                on_popup += usize::from(at == popup);
                if y > shape.y - 6.0 {
                    over_shape += 1;
                }
            }
            assert!(on_popup >= n - 2, "{key}: the list is drawn on the popup ({on_popup} of {n} items)");
            if key == "folders" {
                assert!(over_shape > 0, "{key}: the list reaches over the Shape card");
            }
            // events: a press over the list, even over the Shape card, goes to the form that is open
            let y = control.bottom() + 4.0 + 28.0 * (n as f32 - 0.5);
            let to = r.page.theme.as_ref().unwrap().target(Some((x, y)));
            let own = r.page.theme.as_ref().unwrap().target(Some((control.cx(), control.cy())));
            assert!(to.is_some() && to == own, "{key}: a press on the last item goes to the open form");
        }
    }

    /// Light or dark picked on the Theme page is part of the user's own set (Custom), as in the
    /// WinUI front end: Custom comes back with the light page picked last.
    #[test]
    fn light_or_dark_picked_is_kept_in_the_users_own_set() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        std::fs::write(r.file(), "settingsSchema=1\r\ntheme=2\r\nlook.surfaces=slate\r\nlook.custom=surfaces=slate;mode=dark\r\n").unwrap();
        r.page = SettingsPage::new(Settings::load_from(&r.file()), Env::demo(), Store::File(r.file()), 0);
        open(&mut r, Sec::Theme);
        assert_eq!(r.page.draft.custom().map(|c| c.1), Some(2));
        // Light or dark: Dark, Up to Light
        let mode = look_control(&mut r, "mode");
        r.click(mode);
        r.page.key(&KeyName::Up, Mods::default(), None);
        assert_eq!(r.page.key(&KeyName::Enter, Mods::default(), None), Outcome::Mode(1));
        r.draw();
        assert_eq!(r.page.draft.custom().map(|c| (c.0.name("surfaces").to_string(), c.1)), Some(("slate".to_string(), 1)));
        // Midnight, then Custom: slate and light again, and the Custom picture is a light one
        let midnight = r.page.theme_rect(ThemeHit::Preset(2));
        assert_eq!(r.click(midnight), Outcome::Mode(2));
        let custom = r.page.theme_rect(ThemeHit::Preset(4));
        assert_eq!(r.click(custom), Outcome::Mode(1));
        assert_eq!((r.page.draft.picks().name("surfaces"), r.page.draft.get(MODE_KEY)), ("slate", "1"));
        assert!(settings_theme::picture(&r.page.draft, 4, false).2, "the Custom picture is light");
        // Save keeps it: look.custom says light
        let save = r.page.button_rect("save");
        r.click(save);
        let text = std::fs::read_to_string(r.file()).unwrap();
        assert!(text.contains("look.custom=") && text.contains("mode=light"), "{text}");
    }

    #[test]
    fn every_theme_option_is_enabled_and_focusable() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::Theme);
        for o in sprawl_shell::theme_options::OPTS.iter() {
            let (reason, enabled) = r
                .page
                .theme
                .as_mut()
                .unwrap()
                .each(&mut |b: &mut Built| {
                    let id = if o.key == "mode" { b.id_of(MODE_KEY) } else { b.look_id(o.key) }?;
                    Some((b.form.disabled_reason(id).map(str::to_string), b.form.focus_row(id)))
                })
                .unwrap_or_else(|| panic!("{} is on the page", o.key));
            assert_eq!((reason, enabled), (None, true), "{}", o.key);
        }
    }

    #[test]
    fn theme_dropdown_picks_preview_and_survive_save_and_reopen() {
        use sprawl_shell::theme_options::Picks;
        let mut r = Rig::new((1480.0, 960.0), 1.0, true);
        open(&mut r, Sec::Theme);
        let before = pixels(&mut r);
        let changes = [
            ("backdrop", "mica"), ("corners", "eight14"), ("chips", "soft"),
            ("tabs", "pills"), ("controls", "soft"), ("ticks", "round"),
            ("bars", "gradient"), ("selection", "both"), ("press", "pressin"),
            ("motion", "lively"), ("finish", "soft"), ("smalltext", "leadwords"),
            ("text", "125"), ("density", "roomy"),
        ];
        for (key, choice) in changes {
            let opt = sprawl_shell::theme_options::opt(key).unwrap();
            let target = opt.choices.iter().position(|entry| entry.0 == choice).unwrap();
            let current = r.page.draft.look(opt);
            let control = look_control(&mut r, key);
            r.click(control);
            let arrow = if current < target { KeyName::Down } else { KeyName::Up };
            for _ in 0..current.abs_diff(target) { r.page.key(&arrow, Mods::default(), None); }
            assert_eq!(r.page.key(&KeyName::Enter, Mods::default(), None), Outcome::Redraw, "{key}");
            r.draw();
            assert_eq!(r.page.draft.picks().name(key), choice, "{key} previews in the draft");
        }
        assert_ne!(before.pixels, pixels(&mut r).pixels);
        let before_save = Settings::load_from(&r.file());
        assert_eq!(Picks::from_settings(|key| before_save.get(key)), Picks::default());
        let draft = r.page.draft.picks().clone();
        let Outcome::Saved(_) = r.page.save() else { panic!("save: {:?}", r.page.note()) };
        let saved = Settings::load_from(&r.file());
        let page = crate::page::Page::new(true, false, &saved, false);
        assert_eq!(page.looks, draft);
        assert_eq!(page.rows(Rect::new(0.0, 0.0, 500.0, 300.0)).row_h, 45.0);
        assert_eq!(page.theme_style().tab_style().shape, mdshared_ui::segments::TabShape::Pills);
    }

    #[test]
    fn a_preset_picture_sets_its_picks_and_its_light_or_dark() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::Theme);
        // Midnight: a black page, an iris accent, dark
        let midnight = r.page.theme_rect(ThemeHit::Preset(2));
        assert!(midnight.w > 0.0 && midnight.h > 0.0, "the picture is drawn");
        assert_eq!(r.click(midnight), Outcome::Mode(2));
        assert_eq!((r.page.draft.picks().name("surfaces"), r.page.draft.picks().name("accent"), r.page.draft.preset()), ("black", "iris", 2));
        assert_eq!(r.page.palette().page, mdshared_ui::gfx::rgb(0x000000));
        assert!(r.page.draft.dirty());
        // Paper is light; the picture of the one picked is outlined (the preset the picks make)
        let paper = r.page.theme_rect(ThemeHit::Preset(3));
        assert_eq!(r.click(paper), Outcome::Mode(1));
        assert_eq!((r.page.draft.get(MODE_KEY), r.page.draft.preset()), ("1", 3));
        assert!(!r.page.dark());
        // Back to Sprawl's own
        let back = r.page.button_rect("reset");
        assert!(back.w > 0.0, "the page's reset is Back to Sprawl's own");
        assert_eq!(r.click(back), Outcome::Mode(0));
        assert_eq!((r.page.draft.picks(), r.page.draft.preset(), r.page.note().map(|n| n.0)), (&sprawl_shell::theme_options::Picks::default(), 0, Some(sprawl_shell::theme_options::NOTE_BACK)));
        assert!(!r.page.draft.dirty(), "Sprawl's own is what the settings held");
    }

    #[test]
    fn copy_and_paste_theme_go_through_the_window_and_say_what_they_did() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::Theme);
        let copy = r.page.theme_rect(ThemeHit::Copy);
        assert_eq!(r.click(copy), Outcome::CopyTheme(r.page.draft.theme_line()));
        let paste = r.page.theme_rect(ThemeHit::Paste);
        assert_eq!(r.click(paste), Outcome::PasteTheme);
        // the window gives the page the clipboard's text
        assert_eq!(r.page.paste_theme(Some("accent=violet;surfaces=slate;mode=light")), Outcome::Mode(1));
        assert_eq!((r.page.draft.picks().name("accent"), r.page.draft.picks().name("surfaces"), r.page.draft.get(MODE_KEY)), ("violet", "slate", "1"));
        assert_eq!(r.page.note().map(|n| n.0), Some(sprawl_shell::theme_options::NOTE_PASTED));
        // text that is not a theme, or no text at all, changes nothing
        assert_eq!(r.page.paste_theme(Some("hello")), Outcome::Redraw);
        assert_eq!(r.page.note().map(|n| n.0), Some(sprawl_shell::theme_options::NOTE_NOT_A_THEME));
        assert_eq!(r.page.paste_theme(None), Outcome::Redraw);
        assert_eq!(r.page.draft.picks().name("accent"), "violet");
    }

    #[test]
    fn the_custom_colour_is_asked_of_the_windows_dialog_and_taken_only_when_it_gives_one() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::Theme);
        // the button under the presets asks for the dialog, starting at Windows' blue
        let button = r.page.theme_rect(ThemeHit::Colour);
        assert!(button.w > 0.0, "the button is drawn");
        assert_eq!(r.click(button), Outcome::PickColour(0x0078D4));
        assert!(!r.page.draft.dirty(), "nothing is taken until the dialog gives a colour");
        // the accent dropdown's Custom colour asks as well, and changes nothing yet
        assert_eq!(pick_look(&mut r, "accent", 5), Outcome::PickColour(0x0078D4));
        assert_eq!(r.page.draft.picks().name("accent"), "windows");
        // a colour chosen: it is the accent, in the draft and on the page
        assert_eq!(r.page.set_accent_colour(0x12AB9F), Outcome::Redraw);
        r.draw();
        assert_eq!(r.page.draft.picks().name("accent"), "#12ab9f");
        assert_eq!(r.page.palette().accent, mdshared_ui::gfx::rgb(0x12AB9F));
        // the dialog now starts at it
        assert_eq!(pick_look(&mut r, "accent", 0), Outcome::Redraw, "the dropdown is open at Custom colour: Enter keeps it");
    }

    /// Settings > Scanning keeps Always run as administrator editable. Changing any of the
    /// five permissions requires an elevated window.
    #[test]
    fn all_five_administrator_permissions_are_editable_only_while_elevated() {
        let why = |r: &mut Rig, key: &str| r.page.find_shown(|b| b.id_of(key).map(|id| b.form.disabled_reason(id).map(str::to_string))).unwrap_or_else(|| panic!("{key} is shown"));
        for elevated in [false, true] {
            let mut r = Rig::new((1360.0, 860.0), 1.0, true);
            r.page.draft.env.elevated = elevated;
            open(&mut r, Sec::Scanning);
            assert_eq!(why(&mut r, "oAlwaysAdmin"), None);
            for key in crate::settings_data::ADMIN {
                assert_eq!(why(&mut r, key), (!elevated).then(|| crate::settings_data::ADMIN_ONLY.to_string()), "{key}");
            }
        }
        // the store refused a change: the page says so in 1.0.16's words
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.page.draft.env.elevated = true;
        open(&mut r, Sec::Scanning);
        r.toggle("adminShellMenu");
        assert_eq!(r.page.value("adminShellMenu"), "1");
        let save = r.page.button_rect("save");
        assert_eq!(r.click(save), Outcome::Saved(vec!["adminShellMenu"]));
        assert_eq!(r.page.note(), Some(("Not all settings could be applied: the windows menu (as administrator) is unchanged (this run does not change it).", true)));
        assert_eq!(r.page.value("adminShellMenu"), "0", "the switch shows what the store holds");
    }

    #[test]
    fn uninstaller_browse_stages_the_path_and_save_validates_it() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.page.draft.env.elevated = true;
        open(&mut r, Sec::Cleaning);
        let row = r.page.row_rect("uninstaller").unwrap();
        let (x, y) = (row.right() - 46.0, row.cy());
        let now = Instant::now();
        let scale = r.scale;
        r.page.press_in(x, y, Mods::default(), 1, Some(Shaped { gfx: &mut r.gfx, now, scale }));
        assert_eq!(r.page.release_in(x, y, Some(Shaped { gfx: &mut r.gfx, now, scale })), Outcome::BrowseUninstaller);
        r.page.uninstaller_browsed(Ok(None));
        assert_eq!(r.page.note(), None);
        assert!(!r.page.draft.dirty());

        r.page.uninstaller_browsed(Err("access denied".into()));
        assert_eq!(r.page.note(), Some(("Couldn't open the uninstaller picker (access denied).", true)));
        assert!(!r.page.draft.dirty());

        let path = r.root.as_ref().unwrap().join("My uninstaller.EXE");
        r.page.uninstaller_browsed(Ok(Some(path.clone())));
        assert_eq!(r.page.note(), None);
        assert_eq!(r.page.save(), Outcome::Redraw, "a missing executable cannot be saved");
        assert_eq!(Settings::load_from(&r.file()).get("uninstaller"), None);

        std::fs::write(&path, b"fixture only").unwrap();
        r.page.draft.set("uninstaller", format!("  \"{}\"  ", path.display()));
        assert_eq!(r.page.save(), Outcome::Saved(vec!["uninstaller"]));
        assert_eq!(Settings::load_from(&r.file()).get("uninstaller"), path.to_str());

        r.page.restore_defaults();
        assert_eq!(r.page.value("uninstaller"), "");
    }

    /// "Add Scan with Sprawl to Explorer" is a live switch: Save adds the entry (through the
    /// window's seam, a fake here) and nothing of it goes into the file; when it cannot be
    /// changed the page says so in 1.0.16's words and the switch shows the registry's state.
    #[test]
    fn the_explorer_switch_is_live_and_save_changes_the_menu() {
        use crate::settings_data::menu_fake;
        for (dark, scale) in [(true, 1.0), (false, 1.5)] {
            menu_fake::reset(false, true);
            let mut r = Rig::new((1360.0, 860.0), scale, dark);
            r.page.draft.env.menu = menu_fake::IO;
            open(&mut r, Sec::Scanning);
            let why = r.page.find_shown(|b| b.id_of("oExplorer").map(|id| b.form.disabled_reason(id).map(str::to_string)));
            assert_eq!(why, Some(None), "the row is shown and not greyed");
            let before = std::fs::read(r.file()).unwrap();
            r.toggle("oExplorer");
            assert_eq!(r.page.value("oExplorer"), "1");
            assert!(menu_fake::calls().is_empty(), "nothing changes before Save");
            let save = r.page.button_rect("save");
            assert_eq!(r.click(save), Outcome::Saved(vec!["oExplorer"]));
            assert_eq!(menu_fake::calls(), ["set true", "installed"]);
            assert_eq!(r.page.note(), Some(("Saved 1 setting.", false)));
            assert_eq!(std::fs::read(r.file()).unwrap(), before, "the settings file is not written");
            // removing it fails: said, and the switch is back to what the registry has
            menu_fake::works(false);
            r.toggle("oExplorer");
            assert_eq!(r.page.value("oExplorer"), "0");
            assert_eq!(r.click(save), Outcome::Saved(vec!["oExplorer"]));
            assert_eq!(r.page.note(), Some(("Not all settings could be applied: couldn't change Explorer's menu.", true)));
            assert_eq!(r.page.value("oExplorer"), "1");
            assert!(!r.page.draft.dirty());
        }
    }

    #[test]
    fn a_program_folder_removed_is_a_draft_change_and_a_button_not_wired_says_so() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.page.draft.set("programFolders", "C:\\Windows;C:\\Windows\\System32");
        r.page.remake();
        open(&mut r, Sec::Scanning);
        // the first button of the list's rows is a Remove
        let rows = r.page.built[r.page.section()].as_ref().unwrap();
        let id = rows.slots.iter().position(|s| matches!(s, Slot::Item(..))).map(|i| i as u32 + 1).expect("the list has rows");
        let i = rows.form.rows().iter().position(|r| r.id() == Some(id)).unwrap();
        let at = rows.form.control_rect(i);
        assert!(at.w > 0.0, "its Remove button is drawn");
        r.click(at);
        assert_eq!(r.page.draft.get("programFolders"), "C:\\Windows\\System32", "the first folder is gone from the draft");
        assert!(r.page.draft.dirty());
        assert!(!std::fs::read_to_string(r.file()).unwrap().contains("programFolders"), "and only from the draft");
        // Add folder returns in 2.1: its row is greyed with that, and a press that got through
        // says so and changes nothing
        let rows = r.page.built[r.page.section()].as_ref().unwrap();
        let add = rows.id_of("programFolders").unwrap();
        assert!(matches!(rows.slot(add), Some(Slot::Act(Act::NotWired(_)))));
        assert_eq!(rows.form.disabled_reason(add), Some(sprawl_shell::later::PROGRAM_FOLDERS));
        let draft = r.page.draft.get("programFolders").to_string();
        let out = r.page.pressed(Some(&Slot::Act(Act::NotWired("PfB_progAdd"))), None);
        assert_eq!(out, Outcome::Redraw);
        assert!(r.page.note().is_some_and(|(t, _)| t == sprawl_shell::later::PROGRAM_FOLDERS));
        assert_eq!(r.page.draft.get("programFolders"), draft);
    }

    #[test]
    fn the_page_never_writes_the_users_settings_in_a_picture_or_a_test() {
        // a picture's page has no store, and Save says so
        let mut page = SettingsPage::new(Settings::default(), Env::demo(), Store::Never, 0);
        page.draft.set("decimal", "1");
        assert_eq!(page.save(), Outcome::Redraw);
        assert!(page.note().is_some_and(|(_, bad)| bad));
        assert!(page.draft.dirty(), "the draft is kept");
    }

    /// Closing the window with a change not saved asks: Stay keeps the page, Close without
    /// saving leaves the file alone, Save and close writes the change.
    #[test]
    fn closing_the_window_with_changes_asks_to_save_discard_or_stay() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::General);
        assert_eq!(r.page.ask_close(), Outcome::Quit, "nothing changed: the window closes");
        r.toggle("decimal");
        assert_eq!(r.page.ask_close(), Outcome::Redraw);
        assert!(r.page.closing());
        r.draw();
        // Stay, by its button and by Escape
        let stay = r.page.button_rect("stay");
        assert_eq!(r.click(stay), Outcome::Redraw);
        assert!(!r.page.closing() && r.page.draft.dirty());
        r.page.ask_close();
        assert_eq!(r.page.key(&KeyName::Escape, Mods::default(), None), Outcome::Redraw);
        assert!(!r.page.closing());
        // Close without saving: the window closes and nothing is written
        r.page.ask_close();
        r.draw();
        let discard = r.page.button_rect("discard");
        assert_eq!(r.click(discard), Outcome::DiscardAndQuit);
        assert!(!std::fs::read_to_string(r.file()).unwrap().contains("decimal"));
        // Save and close: written, then the window closes
        assert_eq!(r.page.ask_close(), Outcome::Redraw);
        r.draw();
        let save = r.page.button_rect("close-save");
        assert_eq!(r.click(save), Outcome::Quit);
        assert!(std::fs::read_to_string(r.file()).unwrap().contains("decimal=1"));
        // a change that cannot be saved stays open, with why
        r.page.draft.set("tuneLaterDays", "9999");
        r.page.ask_close();
        r.draw();
        let save = r.page.button_rect("close-save");
        assert_eq!(r.click(save), Outcome::Redraw);
        assert!(!r.page.closing() && r.page.note().is_some_and(|(_, bad)| bad));
    }

    /// Ctrl+S while the window asks about the changes not saved is the prompt's Save and close:
    /// the changes are written and the window closes; with a value that cannot be saved the
    /// prompt goes, the window stays, and the bar says why (not that Sprawl is closing).
    #[test]
    fn ctrl_s_during_the_close_prompt_saves_and_closes() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::General);
        r.toggle("decimal");
        assert_eq!(r.page.ask_close(), Outcome::Redraw);
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        assert_eq!(r.page.key(&KeyName::Char('s'), ctrl, None), Outcome::Quit);
        assert!(!r.page.closing());
        assert!(std::fs::read_to_string(r.file()).unwrap().contains("decimal=1"));
        // a value that cannot be saved: the window stays, and the bar has why
        r.page.draft.set("tuneLaterDays", "9999");
        r.page.ask_close();
        assert_eq!(r.page.key(&KeyName::Char('s'), ctrl, None), Outcome::Redraw);
        assert!(!r.page.closing(), "the prompt is gone");
        assert!(r.page.note().is_some_and(|(t, bad)| bad && t.contains("whole number")));
        r.draw();
        assert!(r.page.button_rect("save").w > 0.0, "the bar's own buttons are back");
    }

    /// Ctrl+S saves; Ctrl+Shift+S is the window's shortcut that opens Settings, and does
    /// nothing while it is open.
    #[test]
    fn ctrl_shift_s_while_open_does_not_save() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::General);
        r.toggle("decimal");
        let shift = Mods { ctrl: true, shift: true, ..Mods::default() };
        assert_eq!(r.page.key(&KeyName::Char('S'), shift, None), Outcome::Unused);
        assert!(r.page.draft.dirty());
        assert!(!std::fs::read_to_string(r.file()).unwrap().contains("decimal"));
        let alt = Mods { ctrl: true, alt: true, ..Mods::default() };
        assert_ne!(r.page.key(&KeyName::Char('s'), alt, None), Outcome::Saved(vec!["decimal"]));
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        assert_eq!(r.page.key(&KeyName::Char('s'), ctrl, None), Outcome::Saved(vec!["decimal"]));
    }

    /// A change made in the one-group form of a small window shows in the whole section's form
    /// when the window grows, and the other way.
    #[test]
    fn a_change_shows_in_the_other_layout_after_a_resize() {
        let mut r = Rig::new(crate::page::MIN_SIZE, 1.0, true);
        open(&mut r, Sec::Cleaning);
        assert!(!r.page.shows_all());
        // the wide form exists already, made before the edit
        assert!(r.page.built[r.page.section()].is_some());
        r.toggle("recycleOwn");
        assert_eq!(r.page.value("recycleOwn"), "0");
        let shown = |r: &mut Rig| {
            let id = r.page.find_shown(|b| b.id_of("recycleOwn")).unwrap();
            r.page.find_shown(|b| b.form.value(id))
        };
        r.size = (1360.0, 860.0);
        r.draw();
        assert!(r.page.shows_all());
        assert_eq!(shown(&mut r), Some(Value::Bool(false)), "the wide form shows the edit");
        r.toggle("recycleOwn");
        r.size = crate::page::MIN_SIZE;
        r.draw();
        assert!(!r.page.shows_all());
        assert_eq!(shown(&mut r), Some(Value::Bool(true)), "and the small one the wide one's");
        // a setting another depends on: its row's enabled state follows too
        open(&mut r, Sec::History);
        r.page.draft.set("alertGrowth", "1");
        r.page.edits += 1;
        r.page.draft.set("snapshots", "1");
        r.page.edits += 1;
        r.size = (1360.0, 860.0);
        r.draw();
        let reason = r.page.find_shown(|b| b.id_of("alertDailyScan").map(|id| b.form.disabled_reason(id).map(str::to_string)));
        assert_eq!(reason, Some(None), "daily scan is enabled with growth alerts and History");
    }

    /// Find through its box: Ctrl+F gives it the keyboard, a word that names no setting says
    /// so, and Enter on a hit goes to the setting's row in the form on screen.
    #[test]
    fn find_through_the_box_says_when_nothing_matches_and_goes_to_the_row_on_screen() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::General);
        r.page.key(&KeyName::Char('f'), Mods { ctrl: true, ..Mods::default() }, None);
        assert_eq!(r.page.focus, Focus::Find);
        r.page.find_text("zzzz");
        r.draw();
        assert!(r.page.hits().is_empty() && r.page.geo.no_match, "No setting matches. is listed");
        assert!(r.page.ime_rect().is_some(), "the input method goes by the box");
        // a list built by its own code: the keyboard goes to its own row, not its group's first
        r.page.find_text("program folders");
        assert_eq!(r.page.hits()[0].2, "programFolders");
        r.page.key(&KeyName::Enter, Mods::default(), None);
        r.draw();
        // its Add folder button is fixed until it is wired, so the keyboard cannot rest on it, but
        // the page went to the group that holds it
        assert!(r.page.row_rect("programFolders").is_some());
        let at = r.page.built[r.page.section()].as_ref().unwrap();
        assert_ne!(at.id_of("programFolders"), at.id_of("scanExclude"));
        // Light or dark, on the Theme page
        r.page.find_text("light or dark");
        r.page.key(&KeyName::Enter, Mods::default(), None);
        r.draw();
        assert_eq!(Sec::ALL[r.page.section()], Sec::Theme);
        let focused = r.page.theme.as_mut().unwrap().each(&mut |b: &mut Built| b.id_of(MODE_KEY).map(|id| b.form.focus_id() == Some(id)));
        assert_eq!(focused, Some(true));
        // in a window that shows one group, the group's own form gets the keyboard
        let mut small = Rig::new(crate::page::MIN_SIZE, 1.0, true);
        small.draw();
        small.page.find_text("not now");
        assert_eq!(small.page.hits()[0].2, "tuneLaterDays");
        small.page.key(&KeyName::Enter, Mods::default(), None);
        small.draw();
        assert!(!small.page.shows_all());
        let g = small.page.group();
        let one = &small.page.one[&(small.page.section(), g)];
        assert_eq!(one.form.focus_id(), one.id_of("tuneLaterDays"), "the group on screen has it");
        assert!(one.headings[g] == "Advisor rules");
        // Restore preference defaults is found, in Data's Recovery
        small.page.find_text("restore preference");
        small.page.key(&KeyName::Enter, Mods::default(), None);
        small.draw();
        assert_eq!(Sec::ALL[small.page.section()], Sec::Data);
    }

    /// Find lands somewhere for every hit: a button of a section (Open Local data) gets the
    /// keyboard, as does a Theme option. A setting the
    /// page does not show (web lookup with no AI provider) is not offered.
    #[test]
    fn find_goes_to_buttons_and_theme_options_and_offers_no_hidden_row() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::General);
        r.page.find_text("open local data");
        r.page.key(&KeyName::Enter, Mods::default(), None);
        r.draw();
        assert_eq!(Sec::ALL[r.page.section()], Sec::Data);
        let at = r.page.built[r.page.section()].as_ref().unwrap();
        assert_eq!(at.form.focus_id(), at.id_of(settings_data::OPEN_LOCAL));
        assert_ne!(at.id_of(settings_data::OPEN_LOCAL), at.id_of(settings_data::OPEN_ROAMING));
        // The startup choice takes focus like any editable setting.
        r.page.find_text("open sprawl on");
        assert_eq!(r.page.hits()[0].2, "startTab");
        r.page.key(&KeyName::Enter, Mods::default(), None);
        r.draw();
        let at = r.page.built[r.page.section()].as_ref().unwrap();
        assert_eq!(at.form.focus_id(), at.id_of("startTab"));
        assert!(r.page.note().is_none());
        // A Theme option takes focus on its own form.
        r.page.find_text("corners");
        r.page.key(&KeyName::Enter, Mods::default(), None);
        r.draw();
        assert_eq!(Sec::ALL[r.page.section()], Sec::Theme);
        let focused = r.page.theme.as_mut().unwrap().each(&mut |b| b.look_id("corners").map(|id| b.form.focus_id() == Some(id)));
        assert_eq!(focused, Some(true));
        assert!(r.page.note().is_none());
        // the web lookup is found with a provider, and not without
        r.page.find_text("search the web");
        assert!(r.page.hits().iter().any(|h| h.2 == "aiWebLookup"));
        r.page.draft.ai.config.provider = sprawl_advisor::config::Provider::Off;
        r.page.find_text("search the web");
        assert!(r.page.hits().iter().all(|h| h.2 != "aiWebLookup"));
    }

    /// The host's wheel is positive when the content should move down (the wheel turned up);
    /// a turn towards the user scrolls a tall form towards its end.
    #[test]
    fn the_wheel_scrolls_a_form_the_way_it_turns() {
        let mut r = Rig::new((900.0, 420.0), 1.0, true);
        open(&mut r, Sec::Scanning);
        r.page.group = 2;
        r.draw();
        assert!(r.page.scrolls(), "Administrator permissions does not fit 420 px");
        let body = r.page.geo.body;
        let scroll = |r: &mut Rig| r.page.find_shown(|b| Some(b.form.scroll())).unwrap();
        assert_eq!(scroll(&mut r), 0.0);
        assert_eq!(r.page.wheel(body.cx(), body.cy(), -60.0), Outcome::Redraw);
        assert!(scroll(&mut r) > 0.0, "towards the end");
        r.page.wheel(body.cx(), body.cy(), 600.0);
        assert_eq!(scroll(&mut r), 0.0, "and back to the top");
    }

    #[test]
    fn drives_that_come_after_the_page_opened_are_listed() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.page.draft.env.drives.clear();
        open(&mut r, Sec::Search);
        let drives = |r: &mut Rig| r.page.find_shown(|b| Some(b.slots.iter().filter(|s| matches!(s, Slot::Drive(_))).count())).unwrap();
        assert_eq!(drives(&mut r), 0);
        r.page.set_drives(vec![("F:\\".into(), "Media".into())]);
        r.draw();
        assert_eq!(drives(&mut r), 1);
    }

    /// A wide range is typed (every value reachable, as in the WinUI front end); a narrow one
    /// and the map's sliders step by one.
    #[test]
    fn numbers_are_typed_or_stepped_by_one() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::Cleaning);
        let id = r.page.find_shown(|b| b.id_of("tunePartMinKb")).unwrap();
        let value = r.page.find_shown(|b| b.form.value(id));
        assert_eq!(value, Some(Value::Text("1024".into())), "typed: a text row");
        // a value typed between the old steps is kept as typed
        r.page.draft.set("tunePartMinKb", "1500");
        let save = r.page.button_rect("save");
        r.click(save);
        assert!(std::fs::read_to_string(r.file()).unwrap().contains("tunePartMinKb=1500"));
        // a narrow one steps by one
        let later = r.page.find_shown(|b| b.id_of("tuneLaterDays")).unwrap();
        let i = r.page.find_shown(|b| b.form.rows().iter().position(|row| row.id() == Some(later))).unwrap();
        let plus = r.page.find_shown(|b| Some(b.form.stepper_parts(i).2)).unwrap();
        r.click(plus);
        assert_eq!(r.page.value("tuneLaterDays"), "31");
        open(&mut r, Sec::Map);
        let tilt = r.page.find_shown(|b| b.id_of("tilt")).unwrap();
        let row = r.page.find_shown(|b| b.form.rows().iter().find(|row| row.id() == Some(tilt)).cloned()).unwrap();
        assert!(matches!(row, mdshared_ui::settings::Row::Number { step: 1, .. }), "{row:?}");
    }

    /// The AI's web lookup is hidden with no provider. Copy setup command works either way.
    #[test]
    fn what_the_preview_cannot_do_is_shown_so() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::Ai);
        let mcp = r.page.find_shown(|b| b.id_of("mcp").map(|id| (b.slot(id).cloned(), b.form.disabled_reason(id).is_none()))).unwrap();
        assert_eq!(mcp, (Some(Slot::Act(Act::CopyMcpSetup)), true));
        assert_eq!(r.page.pressed(mcp.0.as_ref(), None), Outcome::CopyMcpSetup);
        assert!(r.page.row_rect("aiWebLookup").is_some(), "a provider is chosen in the demo");
        let mut env = Env::demo();
        env.ai.provider = sprawl_advisor::config::Provider::Off;
        r.page = SettingsPage::new(Settings::default(), env, Store::Never, 0);
        open(&mut r, Sec::Ai);
        assert!(r.page.row_rect("aiWebLookup").is_none(), "hidden with no provider, as in the WinUI front end");
        // Show treemap and the Search column switches are available.
        open(&mut r, Sec::General);
        let why = r.page.find_shown(|b| b.id_of("oTreemap").map(|id| b.form.disabled_reason(id).map(str::to_string))).unwrap();
        assert_eq!(why, None);
        open(&mut r, Sec::Search);
        assert!(r.page.row_rect("searchColumns").is_some());
        assert!(r.page.row_rect("searchMaxHits").is_some());
        let labels = r.page.find_shown(|b| Some(b.form.rows().iter().filter_map(|row| match row {
            mdshared_ui::settings::Row::Toggle { label, .. } => Some(label.clone()),
            _ => None,
        }).collect::<Vec<_>>())).unwrap();
        assert!(["Size", "Allocated", "Modified", "Folder"].iter().all(|label| labels.iter().any(|l| l == label)), "{labels:?}");
        assert_eq!(settings_rows::count(Sec::Search), 6);
    }

    #[test]
    fn the_alert_rows_are_editable_and_keep_their_saved_values() {
        let mut stored = Settings::default();
        stored.set("alertLow", "1");
        stored.set("alertGrowth", "1");
        stored.set("alertFreeGb", "2");
        stored.set("alertGrowGb", "3");
        stored.set("alertDailyScan", "1");
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.page = SettingsPage::new(stored, Env::demo(), Store::Never, 0);
        open(&mut r, Sec::History);
        r.draw();
        for key in ["alertLow", "alertFreeGb", "alertGrowth", "alertGrowGb"] {
            let why = r.page.find_shown(|b| b.id_of(key).map(|id| b.form.disabled_reason(id).map(str::to_string)));
            assert_eq!(why, Some(None), "{key}");
        }
        let why = r.page.find_shown(|b| b.id_of("alertDailyScan").map(|id| b.form.disabled_reason(id).map(str::to_string)));
        assert_eq!(why, Some(Some("Needs growth alerts and scan history".into())));
        assert_eq!(r.page.draft.get("alertLow"), "1");
        assert_eq!(r.page.draft.get("alertFreeGb"), "2");
        assert_eq!(r.page.draft.get("alertGrowGb"), "3");
        assert_eq!(r.page.draft.get("alertDailyScan"), "1");
        assert_eq!(r.page.draft.get("alertGrowth"), "1");
        assert_eq!(r.page.edits, 0, "showing the rows changes nothing");
    }

    /// Pictures and diagnostic runs cannot use AI settings. Community controls and the log
    /// actions have their own availability.
    #[test]
    fn the_ai_section_shows_community_controls_and_explains_unavailable_actions() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        let mut env = Env::demo();
        env.community_status = "winapp2.ini · 1 cleaner".into();
        r.page = SettingsPage::new(Settings::default(), env, Store::Never, 0);
        open(&mut r, Sec::Ai);
        let why = r.page.find_shown(|b| b.id_of("aiWebLookup").map(|id| b.form.disabled_reason(id).map(str::to_string)));
        assert_eq!(why, Some(Some("AI settings are unavailable in this run.".into())), "aiWebLookup");
        for key in ["communityFetch", "tuneCommunityDays"] {
            let why = r.page.find_shown(|b| b.id_of(key).map(|id| b.form.disabled_reason(id).map(str::to_string)));
            assert_eq!(why, Some(None), "{key}");
        }
        assert_eq!(r.page.find_shown(|b| b.group_description("Offline and downloads").map(str::to_string)), Some("winapp2.ini · 1 cleaner".into()));
        // The log's Open and Clear, and forgetting the AI's folder labels.
        let acts = r.page.find_shown(|b| {
            let mut got = Vec::new();
            for (i, slot) in b.slots.iter().enumerate() {
                if let Slot::Act(Act::AiData(action)) = slot {
                    got.push((*action, b.form.disabled_reason(i as u32 + 1).map(str::to_string)));
                }
            }
            Some(got)
        }).unwrap();
        assert_eq!(acts.len(), 3, "{acts:?}");
        for (what, why) in &acts {
            assert_eq!(why.as_deref(), Some(crate::settings_ai_data::UNAVAILABLE), "{what:?}");
        }
        // nowhere is the user sent to "Sprawl" to change a setting
        for sec in Sec::ALL {
            for env in [Env::demo(), Env::default()] {
                r.page = SettingsPage::new(Settings::default(), env, Store::Never, 0);
                open(&mut r, sec);
                let reasons = r.page.find_shown(|b| Some((1..=b.slots.len() as u32).filter_map(|id| b.form.disabled_reason(id).map(str::to_string)).collect::<Vec<_>>())).unwrap();
                for why in reasons {
                    assert!(!why.contains("in Sprawl") || why.contains("Sprawl 2."), "{sec:?}: {why}");
                }
            }
        }
        for p in sprawl_shell::prefs::PREFS {
            assert!(!crate::settings_data::not_wired_reason(p.key).contains(&["change it in", " Sprawl"].concat()), "{}", p.key);
        }
    }

    #[test]
    fn download_status_refresh_preserves_a_keep_path_in_progress() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.page = SettingsPage::new(Settings::default(), Env::demo(), Store::Never, 0);
        open(&mut r, Sec::Cleaning);
        let typed = Value::Text(r"C:\Work\Unfinished".into());
        let id = r.page.find_shown(|b| {
            let id = b.slots.iter().position(|slot| *slot == Slot::KeepAdd)? as u32 + 1;
            b.form.set_value(id, typed.clone());
            Some(id)
        }).unwrap();
        r.page.refresh_community_status("Download finished.".into());
        assert_eq!(r.page.find_shown(|b| b.form.value(id)), Some(typed));
        open(&mut r, Sec::Ai);
        r.page.refresh_community_status("Fetching again.".into());
        assert_eq!(r.page.find_shown(|b| b.group_description("Offline and downloads").map(str::to_string)), Some("Fetching again.".into()));
    }

    /// No internal name ever reaches the user: walking every section (with the lists read and
    /// not read), every button that is not wired is fixed with a plain reason, no reason holds
    /// an internal name, and pressing an unwired row changes nothing and says the one wording.
    #[test]
    fn every_unwired_button_is_fixed_with_a_plain_reason_and_no_internal_name_shows() {
        let internal = |t: &str| t.contains("PfB_") || t.starts_with("Wiz") || t.contains("::") || t.contains("memory.") || t.contains("sprawl_advisor");
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        let mut seen = 0;
        for sec in Sec::ALL {
            for env in [Env::demo(), Env::default()] {
                r.page = SettingsPage::new(Settings::default(), env, Store::Never, 0);
                open(&mut r, sec);
                let rows = r.page.find_shown(|b| {
                    let mut got = Vec::new();
                    for (i, slot) in b.slots.iter().enumerate() {
                        let id = i as u32 + 1;
                        got.push((matches!(slot, Slot::Act(Act::NotWired(_))), b.form.disabled_reason(id).map(str::to_string)));
                    }
                    Some(got)
                }).unwrap();
                for (unwired, why) in rows {
                    if unwired {
                        seen += 1;
                        assert!(why.is_some(), "{sec:?}: an unwired button is pressable");
                    }
                    if let Some(why) = why {
                        assert!(!internal(&why) && !why.is_empty(), "{sec:?}: {why}");
                    }
                }
            }
        }
        assert!(seen > 0, "checked the remaining unwired buttons");
        // a press on one that still got through says its row's reason and changes nothing
        let draft = r.page.draft.get("programFolders").to_string();
        let what = "PfB_progAdd: the folder dialog and checked_program_folder";
        let _ = r.page.pressed(Some(&Slot::Act(Act::NotWired(what))), None);
        assert_eq!(r.page.note(), Some((sprawl_shell::later::PROGRAM_FOLDERS, false)));
        assert_eq!(r.page.draft.get("programFolders"), draft);
    }

    #[test]
    fn ai_data_actions_route_while_working_offline() {
        use crate::settings_ai_data::{Action, LogIo};
        let mut settings = Settings::default();
        settings.set_bool("offline", true);
        let env = Env { ai_log: Some(LogIo::FIXTURE), ..Env::default() };
        let mut p = SettingsPage::new(settings, env, Store::File("fixture.ini".into()), 0);
        for action in [Action::OpenLog, Action::ClearLog, Action::Forget] {
            assert_eq!(p.pressed(Some(&Slot::Act(Act::AiData(action))), None), Outcome::AiData(action));
        }
    }

    /// A long list of program folders is shown a page at a time, and the pages turn.
    #[test]
    fn a_long_program_folder_list_is_paged_and_fits_the_smallest_window() {
        let folders: Vec<String> = (1..=9).map(|i| format!("D:\\Programs\\Suite {i}\\Applications and their tools")).collect();
        for scale in [1.0, 1.5] {
            let mut r = Rig::new(crate::page::MIN_SIZE, scale, true);
            r.page.draft.set("programFolders", folders.join(";"));
            r.page.remake();
            open(&mut r, Sec::Scanning);
            assert!(!r.page.scrolls(), "the Folders group fits ({scale})");
            let items = |r: &mut Rig| r.page.find_shown(|b| Some(b.slots.iter().filter_map(|s| if let Slot::Item(_, i) = s { Some(*i) } else { None }).collect::<Vec<_>>())).unwrap();
            assert_eq!(items(&mut r), [0, 1, 2, 3]);
            let pages = r.page.find_shown(|b| b.slots.iter().position(|s| *s == Slot::Pages("programFolders"))).map(|i| i as u32 + 1).unwrap();
            let i = r.page.find_shown(|b| b.form.rows().iter().position(|row| row.id() == Some(pages))).unwrap();
            let next = r.page.find_shown(|b| Some(b.form.slot_rect(i, mdshared_ui::settings::Slot::Button))).unwrap();
            r.click(next);
            assert_eq!(items(&mut r), [4, 5, 6, 7]);
            assert!(!r.page.scrolls());
        }
    }

    /// A slider's thumb held when the pointer leaves the window stays where it was dragged to
    /// (it is not dragged to the start); the press lost then ends the drag, and the draft has
    /// what the slider shows.
    #[test]
    fn a_held_slider_is_not_moved_by_the_pointer_leaving_and_its_last_value_is_kept() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::Map);
        let id = r.page.find_shown(|b| b.id_of("lift")).unwrap();
        let i = r.page.find_shown(|b| b.form.rows().iter().position(|row| row.id() == Some(id))).unwrap();
        let track = r.page.find_shown(|b| Some(b.form.slider_rect(i))).unwrap();
        assert!(track.w > 0.0, "lift is a slider");
        // pressed on the track at three quarters, held, moved a little left
        let (x, y) = (track.x + track.w * 0.75, track.cy());
        r.page.pointer_move(x, y);
        r.page.press(x, y, Mods::default(), 1);
        r.page.pointer_move(x - 10.0, y);
        let dragged = r.page.value("lift").to_string();
        assert!(dragged.parse::<i32>().unwrap() > 0, "{dragged}");
        // the pointer leaves the window with the thumb in hand
        r.page.pointer_leave();
        assert_eq!(r.page.value("lift"), dragged, "not dragged to the start");
        assert_eq!(r.page.find_shown(|b| b.form.value(id)), Some(Value::Number(dragged.parse().unwrap())), "on screen either");
        // the press is lost (the keyboard went to another window): the drag ends, and the
        // draft is what the slider shows
        r.page.cancel_press();
        let shown = r.page.find_shown(|b| b.form.value(id));
        assert_eq!(shown, Some(Value::Number(dragged.parse().unwrap())));
        assert_eq!(r.page.value("lift"), dragged);
        // with nothing held, leaving only takes the hover away
        r.page.pointer_move(x, y);
        r.page.pointer_leave();
        assert_eq!(r.page.value("lift"), dragged);
    }

    /// The Keep list's Remove and Add go to the window at once, never through Save: Remove with
    /// the path its row shows, Add with the path typed (typing is no change to save); the
    /// window's answer is said, and the list shown is the one it gives.
    #[test]
    fn the_keep_lists_add_and_remove_go_to_the_window_at_once() {
        use crate::tabs::KeepEdit;
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.page = SettingsPage::new(Settings::default(), Env::demo(), Store::Never, 0);
        open(&mut r, Sec::Cleaning);
        let slots = r.page.find_shown(|b| Some(b.slots.clone())).unwrap();
        let id_of = |slot: &Slot| slots.iter().position(|s| s == slot).map(|i| i as u32 + 1).unwrap();
        let routed = |o: FormOutcome| Routed { o, slots: slots.clone(), press: None, which: None };
        let photos = id_of(&Slot::KeepItem("D:\\Photos".into()));
        assert_eq!(r.page.after(routed(FormOutcome::Action(photos))), Outcome::Keep(KeepEdit::Remove("D:\\Photos".into())));
        let add = id_of(&Slot::KeepAdd);
        let typed = Value::Text("E:\\Keep me".into());
        r.page.after(routed(FormOutcome::Changed { id: add, value: typed.clone() }));
        assert_eq!(r.page.edits, 0, "typing a path is nothing to save");
        r.page.find_shown(|b| Some(b.form.set_value(add, typed.clone())));
        assert_eq!(r.page.after(routed(FormOutcome::Action(add))), Outcome::Keep(KeepEdit::Add("E:\\Keep me".into())));
        r.page.keep_done("Added E:\\Keep me to the Keep list.", true, Some(vec!["D:\\Photos".into(), "C:\\Work\\Tax".into(), "E:\\Keep me".into()]));
        assert_eq!(r.page.note, Some(("Added E:\\Keep me to the Keep list.".into(), false)));
        r.draw();
        let shown = r.page.find_shown(|b| Some(b.slots.clone())).unwrap();
        assert!(shown.contains(&Slot::KeepItem("E:\\Keep me".into())));
        r.page.keep_done("Couldn't save the Keep list. Nothing was removed.", false, Some(vec![]));
        assert_eq!(r.page.note.as_ref().map(|n| n.1), Some(true), "said as a problem");
        assert_eq!(r.page.edits, 0);
    }

    /// What the window does not read (the backups and Keep list) says so.
    #[test]
    fn what_the_window_does_not_read_says_not_available_here() {
        let notes = |page: &mut SettingsPage| page.find_shown(|b| Some(b.form.rows().iter().filter_map(|r| match r {
            mdshared_ui::settings::Row::Toggle { label, .. } => Some(label.clone()),
            _ => None,
        }).collect::<Vec<_>>())).unwrap();
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.page = SettingsPage::new(Settings::default(), Env::default(), Store::Never, 0);
        open(&mut r, Sec::Cleaning);
        let shown = notes(&mut r.page);
        assert!(shown.iter().any(|l| l == "Couldn't read the Keep list."), "a Keep list not read says so: {shown:?}");
        assert!(shown.iter().any(|l| l == settings_rows::BACKUPS_NOT_READ), "the backups say none were read: {shown:?}");
        assert!(!shown.iter().any(|l| l.starts_with("Nothing yet") || l.starts_with("No backups yet")), "{shown:?}");
        // with the lists read (the stand-ins), they are shown as they are
        r.page = SettingsPage::new(Settings::default(), Env::demo(), Store::Never, 0);
        open(&mut r, Sec::Cleaning);
        assert!(notes(&mut r.page).iter().all(|l| l != settings_rows::NOT_READ && l != settings_rows::BACKUPS_NOT_READ && l != "Couldn't read the Keep list."));
    }

    #[test]
    fn search_column_rows_fit_the_smallest_window() {
        for scale in [1.0, 1.5] {
            let mut r = Rig::new(crate::page::MIN_SIZE, scale, true);
            open(&mut r, Sec::Search);
            r.page.group = 2;
            r.draw();
            assert!(r.page.row_rect("searchColumns").is_some());
            assert!(!r.page.scrolls(), "Search results rows fit at scale {scale}");
        }
    }

    /// Ten fixed drives at the smallest window: Search's drive rows come a page at a time, so its
    /// group fits, their pages turn, and Save persists the selected fixed drives.
    #[test]
    fn ten_drives_are_paged_and_fit_the_smallest_window() {
        for scale in [1.0, 1.5] {
            let mut r = Rig::new(crate::page::MIN_SIZE, scale, true);
            r.page.draft.env.drives = (0..10).map(|i| (format!("{}:\\", (b'D' + i) as char), format!("Disk {i}"))).collect();
            r.page.remake();
            open(&mut r, Sec::Search);
            assert!(!r.page.scrolls(), "the drives' group fits ({scale})");
            let drives = |r: &mut Rig| r.page.find_shown(|b| Some(b.slots.iter().filter_map(|s| if let Slot::Drive(d) = s { Some(d.clone()) } else { None }).collect::<Vec<_>>())).unwrap();
            assert_eq!(drives(&mut r), ["D:\\", "E:\\", "F:\\", "G:\\"]);
            let why = r.page.find_shown(|b| b.slots.iter().position(|s| matches!(s, Slot::Drive(_))).and_then(|i| b.form.disabled_reason(i as u32 + 1).map(str::to_string)));
            assert!(why.is_none());
            let pages = r.page.find_shown(|b| b.slots.iter().position(|s| *s == Slot::Pages("searchDrivesOn"))).map(|i| i as u32 + 1).unwrap();
            let i = r.page.find_shown(|b| b.form.rows().iter().position(|row| row.id() == Some(pages))).unwrap();
            let next = r.page.find_shown(|b| Some(b.form.slot_rect(i, mdshared_ui::settings::Slot::Button))).unwrap();
            r.click(next);
            assert_eq!(drives(&mut r), ["H:\\", "I:\\", "J:\\", "K:\\"]);
            assert!(!r.page.scrolls());
            let id = r.page.find_shown(|b| b.slots.iter().position(|s| matches!(s, Slot::Drive(root) if root == r"H:\"))).unwrap() as u32 + 1;
            let switch = r.page.find_shown(|b| {
                let row = b.form.rows().iter().position(|row| row.id() == Some(id))?;
                Some(b.form.control_rect(row))
            }).unwrap();
            r.click(switch);
            assert!(matches!(r.page.save(), Outcome::Saved(keys) if keys.contains(&"searchDrivesOn")));
            assert_eq!(sprawl_shell::settings::Settings::load_from(&r.file()).get("searchDrivesOn"), Some(r"H:\"));
        }
    }

    /// A list's page is back to the first when the page goes to another section and comes back,
    /// in the forms kept as well as in the count.
    #[test]
    fn a_list_turned_to_its_second_page_shows_its_first_after_another_section() {
        let folders: Vec<String> = (1..=9).map(|i| format!("D:\\Programs\\Suite {i}")).collect();
        let mut r = Rig::new(crate::page::MIN_SIZE, 1.0, true);
        r.page.draft.set("programFolders", folders.join(";"));
        r.page.remake();
        open(&mut r, Sec::Scanning);
        let items = |r: &mut Rig| r.page.find_shown(|b| Some(b.slots.iter().filter_map(|s| if let Slot::Item(_, i) = s { Some(*i) } else { None }).collect::<Vec<_>>())).unwrap();
        let pages = r.page.find_shown(|b| b.slots.iter().position(|s| *s == Slot::Pages("programFolders"))).map(|i| i as u32 + 1).unwrap();
        let i = r.page.find_shown(|b| b.form.rows().iter().position(|row| row.id() == Some(pages))).unwrap();
        let next = r.page.find_shown(|b| Some(b.form.slot_rect(i, mdshared_ui::settings::Slot::Button))).unwrap();
        r.click(next);
        assert_eq!(items(&mut r), [4, 5, 6, 7]);
        open(&mut r, Sec::General);
        open(&mut r, Sec::Scanning);
        assert_eq!(items(&mut r), [0, 1, 2, 3], "the first page again");
        // and by the rail's group
        r.click(next);
        assert_eq!(items(&mut r), [4, 5, 6, 7]);
        r.page.pick_group(0);
        r.draw();
        assert_eq!(items(&mut r), [0, 1, 2, 3]);
    }

    /// Drives that come late remake Search's forms only: another section's form, with its
    /// focus and scroll, is kept.
    #[test]
    fn late_drives_remake_only_the_search_forms() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::General);
        open(&mut r, Sec::Search);
        let general = Sec::ALL.iter().position(|s| *s == Sec::General).unwrap();
        let search = r.page.section();
        assert!(r.page.built[general].is_some() && r.page.built[search].is_some());
        r.page.set_drives(vec![("F:\\".into(), "Media".into())]);
        assert!(r.page.built[general].is_some(), "General's form is kept");
        assert!(r.page.built[search].is_none(), "Search's is made again");
    }

    /// The Theme page picks the layout its preview fits: at 1200 px the columns would be too
    /// narrow for the preview's side by side controls, so one group is shown at a time.
    #[test]
    fn the_theme_page_fits_at_every_width() {
        for (size, scale) in [((1360.0, 860.0), 1.0), ((1200.0, 860.0), 1.0), ((1200.0, 860.0), 1.5), (crate::page::MIN_SIZE, 1.5)] {
            let mut r = Rig::new(size, scale, true);
            open(&mut r, Sec::Theme);
            for g in 0..settings_theme::GROUP_NAMES.len() {
                r.page.group = g;
                r.draw();
                let body = r.page.geo.body;
                let bottom = r.page.theme.as_ref().unwrap().bottom();
                assert!(bottom <= body.bottom() + 0.5, "{size:?} at {scale}, group {g}: {bottom} of {}", body.bottom());
                assert!(r.page.content_bottom() <= body.bottom() + 0.5);
            }
        }
    }

    /// One draw, not the rig's two: the rail must be right in the first frame after a change.
    fn draw_once(r: &mut Rig) {
        let (w, h) = r.size;
        let area = r.area();
        let mut bmp = mdshared_text::Bitmap::new((w * r.scale) as u32, (h * r.scale) as u32);
        let mut p = Painter::new(&mut bmp, &mut r.gfx, r.scale);
        r.page.draw(&mut p, area, false);
    }

    fn subs(r: &SettingsPage) -> usize {
        r.geo.rail.iter().filter(|(_, h)| matches!(h, Hit::Sub(_))).count()
    }

    #[test]
    fn the_rail_lists_sections_only_when_every_group_is_on_the_page() {
        for sec in [Sec::History, Sec::Cleaning, Sec::General] {
            let mut r = Rig::new((1360.0, 860.0), 1.0, true);
            open(&mut r, sec);
            assert!(r.page.shows_all());
            assert_eq!(subs(&r.page), 0, "{sec:?}: no sub-entries when all is on one page");
            assert_eq!(r.page.rail_rects().len(), 9);
            assert_eq!(r.page.group_rect(1), Rect::default());
        }
        let mut t = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut t, Sec::Theme);
        assert_eq!(subs(&t.page), 0, "the wide Theme page lists no groups either");
    }

    #[test]
    fn the_rail_lists_the_groups_when_the_window_shows_one_at_a_time() {
        for sec in [Sec::History, Sec::Cleaning, Sec::Theme] {
            let mut r = Rig::new(crate::page::MIN_SIZE, 1.0, true);
            open(&mut r, sec);
            assert!(!r.page.shows_all(), "{sec:?}");
            let n = r.page.group_names().len();
            assert!(n > 1);
            assert_eq!(subs(&r.page), n, "{sec:?}: one sub-entry per group");
            assert_eq!(r.page.rail_rects().len(), 9 + n);
        }
    }

    #[test]
    fn a_resize_across_the_threshold_changes_the_rail_in_the_same_frame() {
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        open(&mut r, Sec::History);
        let n = r.page.group_names().len();
        r.size = crate::page::MIN_SIZE;
        draw_once(&mut r);
        assert!(!r.page.shows_all());
        assert_eq!(subs(&r.page), n, "narrow: the first frame already lists the groups");
        r.size = (1360.0, 860.0);
        draw_once(&mut r);
        assert!(r.page.shows_all());
        assert_eq!(subs(&r.page), 0, "wide: the first frame already has none");
        // a section switch in the narrow window: the new section's groups at once
        r.size = crate::page::MIN_SIZE;
        draw_once(&mut r);
        r.page.open(Sec::ALL.iter().position(|s| *s == Sec::Cleaning).unwrap());
        draw_once(&mut r);
        assert_eq!(subs(&r.page), r.page.group_names().len());
    }

    #[test]
    fn the_rail_has_only_what_is_shown_and_the_group_survives_a_wide_spell() {
        let mut r = Rig::new(crate::page::MIN_SIZE, 1.0, true);
        open(&mut r, Sec::Cleaning);
        let keep = r.page.group_rect(1);
        r.click(keep);
        assert_eq!(r.page.group(), 1);
        r.size = (1360.0, 860.0);
        r.draw();
        assert!(r.page.shows_all());
        // every rail row is a section; a click on one of them goes to it, none lands on a group
        assert!(r.page.geo.rail.iter().all(|(_, h)| matches!(h, Hit::Section(_))));
        assert_eq!(r.page.group(), 1, "the remembered group stays");
        r.size = crate::page::MIN_SIZE;
        draw_once(&mut r);
        assert_eq!(r.page.group(), 1);
        assert!(r.page.one.contains_key(&(r.page.section(), 1)), "and is the one shown again");
        assert_eq!(r.page.rail_rects().len(), 9 + r.page.group_names().len());
        // the rows of the rail stay below one another with nothing hidden under another
        let rects = r.page.rail_rects();
        assert!(rects.windows(2).all(|w| w[1].y >= w[0].bottom() - 0.5), "rail rows do not overlap");
    }

    #[test]
    fn a_find_hit_reaches_its_setting_with_the_rail_with_or_without_groups() {
        for (size, all) in [((1360.0, 860.0), true), (crate::page::MIN_SIZE, false)] {
            let mut r = Rig::new(size, 1.0, true);
            open(&mut r, Sec::General);
            r.page.find_text("recycle bin");
            assert_eq!(r.page.hits()[0].2, "recycleOwn");
            r.page.key(&KeyName::Down, Mods::default(), None);
            r.page.key(&KeyName::Up, Mods::default(), None);
            r.page.key(&KeyName::Enter, Mods::default(), None);
            r.draw();
            assert_eq!(Sec::ALL[r.page.section()], Sec::Cleaning);
            assert_eq!(r.page.shows_all(), all);
            assert_eq!(subs(&r.page) > 0, !all);
            let b = r.page.find_shown(|b| Some((b.form.focus_id(), b.id_of("recycleOwn")))).unwrap();
            assert!(b.1.is_some() && b.0 == b.1, "the keyboard is on the setting ({size:?})");
            if !all {
                let g = r.page.group();
                assert!(r.page.group_rect(g).h > 0.0, "the group the hit went to is in the rail");
            }
        }
    }

    #[test]
    fn section_chevrons_show_only_where_opening_would_list_groups() {
        let wide = (1360.0, 860.0);
        for sec in [Sec::History, Sec::Search, Sec::Theme, Sec::Data] {
            let mut r = Rig::new(wide, 1.0, true);
            open(&mut r, sec);
            assert_eq!(r.page.geo.chevrons, 0, "{sec:?}: no chevron in the wide rail");
        }
        for sec in [Sec::History, Sec::Cleaning, Sec::Theme] {
            let mut r = Rig::new(crate::page::MIN_SIZE, 1.0, true);
            open(&mut r, sec);
            // every other section but Data (one group) and AI-style single-group ones has one
            let multi = Sec::ALL.iter().enumerate().filter(|(i, s)| *i != r.page.section() && (**s == Sec::Theme || settings_data::groups(**s).len() > 1)).count();
            assert_eq!(r.page.geo.chevrons, multi, "{sec:?}: narrow chevrons");
            assert!(multi > 0);
        }
        // the same frame as the sub-entries: a resize flips them with the list
        let mut r = Rig::new(wide, 1.0, true);
        open(&mut r, Sec::History);
        r.size = crate::page::MIN_SIZE;
        draw_once(&mut r);
        assert!(r.page.geo.chevrons > 0);
        r.size = wide;
        draw_once(&mut r);
        assert_eq!(r.page.geo.chevrons, 0);
    }

    // ---- registry backups --------------------------------------------------------------------

    /// A page listing `n` stand-in registry backups (`demo_backups`), drawn on Cleaning.
    fn backups_rig(n: usize, scale: f32, dark: bool) -> Rig {
        let mut r = Rig::new((1360.0, 860.0), scale, dark);
        r.page.draft.env.backups = Some(settings_data::demo_backups(n));
        r.page.remake();
        open(&mut r, Sec::Cleaning);
        r
    }

    /// The Keep list's Remove buttons, its Add and the backups' Put back end where the page's
    /// other buttons end (the action row's own button: no room left for an overflow button).
    #[test]
    fn the_keep_lists_and_backups_buttons_line_up() {
        for scale in [1.0, 1.5] {
            let mut r = Rig::new((1360.0, 860.0), scale, true);
            r.page = SettingsPage::new(Settings::default(), Env::demo(), Store::Never, 0);
            r.page.draft.env.backups = Some(settings_data::demo_backups(2));
            r.page.remake();
            open(&mut r, Sec::Cleaning);
            r.draw();
            let remove = keep_remove_button(&mut r.page, "D:\\Photos").unwrap();
            let add = r.page.find_shown(|b| {
                let id = b.slots.iter().position(|s| *s == Slot::KeepAdd)? as u32 + 1;
                let at = b.form.rows().iter().position(|r| r.id() == Some(id))?;
                Some(b.form.slot_rect(at, CtlSlot::Button)).filter(|r| r.w > 0.0)
            }).expect("Add is drawn");
            let put_back = put_back_button(&mut r.page, 0).expect("Put back is drawn");
            assert!((remove.right() - add.right()).abs() < 1.0, "Remove {remove:?} and Add {add:?} ({scale})");
            assert!((put_back.right() - add.right()).abs() < 1.0, "Put back {put_back:?} and Add {add:?} ({scale})");
        }
    }

    /// The Next of every paged list (Keep list, backups, program folders, drives) ends where
    /// that list's own buttons end, at scales 1 and 1.5; the last page has Previous only, and
    /// Previous turns back.
    #[test]
    fn the_paged_lists_next_lines_up_with_their_buttons() {
        let next_of = |page: &mut SettingsPage, list: &'static str| page.find_shown(|b| {
            let id = b.slots.iter().position(|s| *s == Slot::Pages(list))? as u32 + 1;
            let at = b.form.rows().iter().position(|r| r.id() == Some(id))?;
            Some((b.form.slot_rect(at, CtlSlot::Button), b.form.slot_rect(at, CtlSlot::Pill)))
        });
        let kept: Vec<String> = (1..=6).map(|i| format!("D:\\Kept {i}")).collect();
        let folders: Vec<String> = (1..=6).map(|i| format!("D:\\Programs\\Suite {i}")).collect();
        for scale in [1.0, 1.5] {
            // Cleaning: the Keep list against its Add, the backups against their Put back (one
            // long list at a time, so each group shows)
            let cleaning = |kept: Vec<String>, backups: usize| {
                let mut r = Rig::new((1360.0, 860.0), scale, true);
                r.page = SettingsPage::new(Settings::default(), Env::demo(), Store::Never, 0);
                r.page.draft.env.kept = Some(kept);
                r.page.draft.env.backups = Some(settings_data::demo_backups(backups));
                r.page.remake();
                open(&mut r, Sec::Cleaning);
                r.draw();
                r
            };
            let mut r = cleaning(kept.clone(), 2);
            let add = r.page.find_shown(|b| {
                let id = b.slots.iter().position(|s| *s == Slot::KeepAdd)? as u32 + 1;
                let at = b.form.rows().iter().position(|r| r.id() == Some(id))?;
                Some(b.form.slot_rect(at, CtlSlot::Button)).filter(|r| r.w > 0.0)
            }).expect("Add is drawn");
            let (next, back) = next_of(&mut r.page, "neverTouch").expect("the Keep list is paged");
            assert!(next.w > 0.0 && back.w == 0.0, "Next only on the first page ({scale})");
            assert!((next.right() - add.right()).abs() < 1.0, "Keep list: Next {next:?} ends where Add {add:?} does ({scale})");
            let mut r = cleaning(Vec::new(), 6);
            let put_back = put_back_button(&mut r.page, 0).expect("Put back is drawn");
            let (next, back) = next_of(&mut r.page, "registryBackups").expect("the backups are paged");
            assert!(next.w > 0.0 && back.w == 0.0, "Next only on the first page ({scale})");
            assert!((next.right() - put_back.right()).abs() < 1.0, "backups: Next {next:?} ends where Put back {put_back:?} does ({scale})");
            // the backups' last page: Previous only, and it turns back
            let (next, _) = next_of(&mut r.page, "registryBackups").unwrap();
            r.click(next);
            let (next, back) = next_of(&mut r.page, "registryBackups").unwrap();
            assert!(next.w == 0.0 && back.w > 0.0, "the last page has Previous only ({scale})");
            r.click(back);
            assert!(put_back_button(&mut r.page, 0).is_some(), "back on the first page ({scale})");
            // Scanning: the program folders, against their Remove
            let mut r = Rig::new((1360.0, 860.0), scale, true);
            r.page.draft.set("programFolders", folders.join(";"));
            r.page.remake();
            open(&mut r, Sec::Scanning);
            r.draw();
            let remove = r.page.find_shown(|b| {
                let id = b.slots.iter().position(|s| matches!(s, Slot::Item("programFolders", 0)))? as u32 + 1;
                let at = b.form.rows().iter().position(|r| r.id() == Some(id))?;
                drawn_button(b, at)
            }).expect("Remove is drawn");
            let (next, _) = next_of(&mut r.page, "programFolders").unwrap();
            assert!((next.right() - remove.right()).abs() < 1.0, "programFolders: Next {next:?} ends where Remove {remove:?} does ({scale})");
            // Search: the drives, against their switches
            let mut r = Rig::new((1360.0, 860.0), scale, true);
            r.page.draft.env.drives = (0..10u8).map(|i| (format!("{}:\\", (b'D' + i) as char), format!("Disk {}", i + 1))).collect();
            r.page.remake();
            open(&mut r, Sec::Search);
            r.draw();
            let switch = r.page.find_shown(|b| {
                let id = b.slots.iter().position(|s| matches!(s, Slot::Drive(_)))? as u32 + 1;
                let at = b.form.rows().iter().position(|r| r.id() == Some(id))?;
                Some(b.form.control_rect(at)).filter(|r| r.w > 0.0)
            }).expect("a drive's switch is drawn");
            let (next, _) = next_of(&mut r.page, "searchDrivesOn").unwrap();
            assert!((next.right() - switch.right()).abs() < 1.0, "searchDrivesOn: Next {next:?} ends where the switch {switch:?} does ({scale})");
        }
    }

    /// The slots of the rows on screen, in order.
    fn shown_slots(page: &mut SettingsPage) -> Vec<Slot> {
        page.find_shown(|b| Some(b.form.rows().iter().filter_map(|r| r.id()).map(|id| b.slot(id).cloned().unwrap()).collect())).unwrap()
    }

    /// The Put back button of backup `i` as drawn: None when its row has none on screen.
    /// Where the Remove of the Keep row for `path` is drawn.
    fn keep_remove_button(page: &mut SettingsPage, path: &str) -> Option<Rect> {
        page.find_shown(|b| {
            let id = b.slots.iter().position(|s| *s == Slot::KeepItem(path.into()))? as u32 + 1;
            let at = b.form.rows().iter().position(|r| r.id() == Some(id))?;
            drawn_button(b, at)
        })
    }

    /// A double-click on a Keep's Remove removes that Keep only: the rows move up when it goes,
    /// and the second press, which lands on the next Keep's Remove, is swallowed; a single click
    /// after it presses again.
    #[test]
    fn a_double_click_on_remove_removes_one_keep() {
        use crate::tabs::KeepEdit;
        let mut r = Rig::new((1360.0, 860.0), 1.0, true);
        r.page = SettingsPage::new(Settings::default(), Env::demo(), Store::Never, 0);
        open(&mut r, Sec::Cleaning);
        r.draw();
        let first = keep_remove_button(&mut r.page, "D:\\Photos").expect("the first Keep's Remove is drawn");
        assert_eq!(press_at(&mut r, first, 1), Outcome::Keep(KeepEdit::Remove("D:\\Photos".into())));
        r.page.keep_done("D:\\Photos removed from the Keep list.", true, Some(vec!["C:\\Work\\Tax".into()]));
        r.draw();
        let moved = keep_remove_button(&mut r.page, "C:\\Work\\Tax").unwrap();
        assert!(moved.contains(first.cx(), first.cy()), "the next Keep's Remove is where the first was");
        assert_eq!(press_at(&mut r, first, 2), Outcome::None, "the double-click's second press");
        assert_eq!(press_at(&mut r, first, 3), Outcome::None, "nor a third");
        // a single click is the user's again
        assert_eq!(press_at(&mut r, first, 1), Outcome::Keep(KeepEdit::Remove("C:\\Work\\Tax".into())));
    }

    fn put_back_button(page: &mut SettingsPage, i: usize) -> Option<Rect> {
        page.find_shown(|b| {
            let id = b.slots.iter().position(|s| *s == Slot::Backup(i))? as u32 + 1;
            let at = b.form.rows().iter().position(|r| r.id() == Some(id))?;
            drawn_button(b, at)
        })
    }

    /// Where row `at`'s button is drawn: its trailing controls' button when it has them, else
    /// the action row's own.
    fn drawn_button(b: &Built, at: usize) -> Option<Rect> {
        Some(b.form.slot_rect(at, CtlSlot::Button)).filter(|r| r.w > 0.0).or(Some(b.form.control_rect(at))).filter(|r| r.w > 0.0)
    }

    fn press_at(r: &mut Rig, at: Rect, clicks: u32) -> Outcome {
        r.page.pointer_move(at.cx(), at.cy());
        r.page.press(at.cx(), at.cy(), Mods::default(), clicks);
        r.page.release(at.cx(), at.cy())
    }

    /// 1.0.16's list: four at a time with Previous and Next, newest first, each with when it was
    /// written and its values under its title, and Put back only where its record completed.
    #[test]
    fn registry_backups_are_listed_a_page_at_a_time_with_put_back_only_where_offered() {
        let mut r = backups_rig(6, 1.0, true);
        let on = |slots: &[Slot]| slots.iter().filter_map(|s| match s { Slot::Backup(i) => Some(*i), _ => None }).collect::<Vec<_>>();
        let slots = shown_slots(&mut r.page);
        assert_eq!(on(&slots), [0, 1, 3], "the third's record never completed: listed with nothing to press");
        assert!(slots.contains(&Slot::Pages("registryBackups")) && slots.contains(&Slot::Act(Act::OpenBrowserBackups)));
        assert!(put_back_button(&mut r.page, 0).is_some() && put_back_button(&mut r.page, 2).is_none());
        let titles: Vec<String> = r.page.find_shown(|b| Some(b.form.rows().iter().filter_map(|row| match row {
            mdshared_ui::settings::Row::Action { label, .. } | mdshared_ui::settings::Row::Text { label, .. } => Some(label.clone()),
            _ => None,
        }).collect())).unwrap();
        assert!(titles.contains(&"Explorer search box history".to_string()), "the pending one is listed: {titles:?}");
        assert!(!titles.contains(&"Open and Save dialog recent folders".to_string()), "the sixth is on the next page");
        // the next page: the last two
        let pages = r.page.find_shown(|b| {
            let id = b.slots.iter().position(|s| *s == Slot::Pages("registryBackups"))? as u32 + 1;
            let at = b.form.rows().iter().position(|row| row.id() == Some(id))?;
            Some(b.form.slot_rect(at, CtlSlot::Button))
        }).unwrap();
        r.click(pages);
        assert_eq!(on(&shown_slots(&mut r.page)), [4, 5]);
        assert!(!r.page.scrolls(), "the list fits as the other lists do");
        // no backups yet, and none read
        let mut r = backups_rig(0, 1.0, true);
        assert!(shown_slots(&mut r.page).iter().all(|s| !matches!(s, Slot::Backup(_))));
        assert_eq!(r.page.find_shown(|b| b.id_of("registryBackups").and_then(|id| b.form.rows().iter().find(|row| row.id() == Some(id)).and_then(|row| match row { mdshared_ui::settings::Row::Toggle { label, .. } => Some(label.clone()), _ => None }))).as_deref(), Some("No backups yet."));
    }

    /// A press on Put back asks the window what runs; the question opens only for a backup the
    /// page listed, while nothing runs, with a record that completed. Otherwise the bar says why.
    #[test]
    fn put_back_asks_the_question_or_says_why_not() {
        let mut r = backups_rig(6, 1.0, true);
        let b0 = put_back_button(&mut r.page, 0).unwrap();
        assert_eq!(press_at(&mut r, b0, 1), Outcome::AskPutBack(0), "the press asks the window, and puts nothing back");
        assert!(r.page.asking().is_none(), "the page waits for the window's answer");
        let busy = reg_backups::refusal(reg_backups::Busy { scan: true, ..Default::default() });
        r.page.ask_put_back(0, busy);
        assert_eq!(r.page.note(), Some(("A scan is running. Put back can wait until it ends.", true)));
        assert!(r.page.asking().is_none());
        r.page.ask_put_back(2, None);
        assert_eq!(r.page.note().map(|n| n.0), Some(sprawl_advisor::regclean::PENDING_WORDS));
        r.page.ask_put_back(9, None);
        assert_eq!(r.page.note().map(|n| n.0), Some(reg_backups::GONE));
        assert!(r.page.asking().is_none());
        r.page.ask_put_back(1, None);
        assert!(r.page.asking().is_some_and(|q| q.starts_with("This backup is from an older Sprawl and is a full snapshot of Run box history")));
    }

    /// The question is a card over the page: only a press on its Put back as drawn answers it,
    /// never the rest of the double-click that opened it, and nothing under it is reached.
    #[test]
    fn only_a_press_on_the_drawn_question_puts_back() {
        let mut r = backups_rig(6, 1.0, true);
        let save = r.page.button_rect("save");
        r.page.ask_put_back(0, None);
        // not drawn yet: its buttons are nowhere
        assert_eq!(r.page.hit_at(save.cx(), save.cy()), None);
        r.draw();
        let (yes, no, card) = (r.page.button_rect("put-back"), r.page.button_rect("no"), r.page.button_rect("ask-card"));
        assert!(yes.w > 0.0 && card.contains(yes.cx(), yes.cy()) && card.contains(no.cx(), no.cy()));
        // the second press of the double-click that opened it is swallowed
        assert_eq!(press_at(&mut r, yes, 2), Outcome::None);
        assert!(r.page.asking().is_some());
        // a press on the page under it does nothing: Save is not pressed, the form takes nothing
        assert_eq!(press_at(&mut r, save, 1), Outcome::None);
        assert_eq!(r.page.wheel(save.cx(), 400.0, -3.0), Outcome::None);
        assert!(r.page.asking().is_some() && r.page.note().is_none());
        // a press that leaves the button before it is let go does nothing
        r.page.press(yes.cx(), yes.cy(), Mods::default(), 1);
        assert_eq!(r.page.release(card.x + 4.0, card.y + 4.0), Outcome::None);
        assert!(r.page.asking().is_some());
        // No closes it, and puts nothing back
        assert_eq!(press_at(&mut r, no, 1), Outcome::Redraw);
        assert!(r.page.asking().is_none());
        // asked again: until this question is drawn, the last one's buttons are not its own
        r.page.ask_put_back(0, None);
        assert_eq!(press_at(&mut r, yes, 1), Outcome::None, "a press where the last card's Put back was");
        assert!(r.page.asking().is_some());
        // nor does the window's shortcut change the section under it
        let sec = r.page.section();
        r.page.open(0);
        assert_eq!(r.page.section(), sec);
        // drawn: a press on its Put back hands the backup asked about to the window
        r.draw();
        let yes = r.page.button_rect("put-back");
        match press_at(&mut r, yes, 1) {
            Outcome::PutBack(o) => {
                let first = &settings_data::demo_backups(1)[0];
                assert_eq!(o.name, first.path.file_name().unwrap().to_string_lossy());
                assert_eq!((o.part.as_str(), &o.record), (first.part.as_str(), &first.record));
            }
            other => panic!("{other:?}"),
        }
        assert!(r.page.asking().is_none());
    }

    #[test]
    fn put_back_paints_instantly() {
        let mut r = backups_rig(6, 1.0, true);
        r.page.ask_put_back(0, None);
        let area = r.area();
        let (pal, _) = r.page.colors();
        crate::theme_style::tests::assert_instant_card("put-back-first", (r.size.0 as u32, r.size.1 as u32), |p, _| {
            r.page.draw_ask(p, &pal, area);
            let g = &r.page.geo;
            assert!(g.ask_yes.w > 0.0 && g.ask_card.contains(g.ask_yes.cx(), g.ask_yes.cy()));
            (g.ask_card, g.ask_yes, g.ask_no)
        });
    }

    /// The keys, as 1.0.16's question takes them: No has the keyboard, Enter on it and Esc say
    /// no; Tab to Put back and Enter puts back. A closing window answers No.
    #[test]
    fn the_question_starts_on_no() {
        let mut r = backups_rig(6, 1.0, true);
        let k = |r: &mut Rig, key: KeyName| r.page.key(&key, Mods::default(), None);
        r.page.ask_put_back(0, None);
        assert_eq!(k(&mut r, KeyName::Enter), Outcome::Redraw);
        assert!(r.page.asking().is_none(), "Enter on No");
        r.page.ask_put_back(0, None);
        assert_eq!(k(&mut r, KeyName::Char('s')), Outcome::None, "nothing under the question takes a key");
        assert_eq!(r.page.key(&KeyName::Char('s'), Mods { ctrl: true, ..Mods::default() }, None), Outcome::None, "not even Save");
        assert_eq!(k(&mut r, KeyName::Escape), Outcome::Redraw);
        assert!(r.page.asking().is_none());
        // a held key's repeats answer nothing: the Enter that opened it, held, nor one on Put back
        r.page.ask_put_back(0, None);
        let held = |name| mdshared_ui::host::KeyPress { name: Some(name), mods: Mods::default(), text: None, repeat: true };
        assert_eq!(r.page.key_press(&held(KeyName::Enter)), Outcome::None);
        assert!(r.page.asking().is_some(), "a repeat of the Enter that opened it says no nothing");
        k(&mut r, KeyName::Tab);
        assert_eq!(r.page.key_press(&held(KeyName::Space)), Outcome::None);
        assert!(r.page.asking().is_some());
        assert!(matches!(k(&mut r, KeyName::Space), Outcome::PutBack(_)));
        r.page.ask_put_back(0, None);
        assert_eq!(r.page.ask_close(), Outcome::Quit, "nothing changed: the window closes");
        assert!(r.page.asking().is_none());
    }

    /// What a Put back did is said in the bar, a refusal in the warning ink; when the restore
    /// ran the list is the one read again. The longest result fits the bar in three lines.
    #[test]
    fn a_put_back_says_what_it_did_and_the_list_is_read_again() {
        use sprawl_advisor::regclean::Restored;
        for scale in [1.0, 1.5] {
            let mut r = backups_rig(6, scale, true);
            r.page.put_back_answered(Answer { said: "A clean-up is running. Put back can wait until it ends.".into(), restored: None }, Some(Vec::new()));
            assert_eq!(r.page.note().map(|n| n.1), Some(true));
            assert_eq!(r.page.draft.env.backups.as_ref().map(Vec::len), Some(6), "nothing ran: the list stays");
            // the longest a Put back says, named as the port names it
            let lists = Restored { written: 4, lists_changed: [".txt", ".pdf", ".docx", ".xlsx", ".png", ".jpg", ".zip", "Folder", "RecentDocs"].iter().map(|k| format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\RecentDocs\{k}")).collect(), not_removed: 2, ..Restored::default() };
            let lists = lists.words_naming("Recent documents", reg_backups::LISTS_NAMED);
            // the worst the port can be told: values written over since come only in a key with no
            // list order (TypedPaths: `typed`, with two-digit names here), a changed order only in
            // the keyed parts, so the two never meet; many long list names on the longest title
            let typed = Restored { written: 3, conflicts: (10..=19).map(|i| format!("TypedPaths\\url{i}")).collect(), not_removed: 12, ..Restored::default() }.words_naming("Typed paths in the address bar", reg_backups::LISTS_NAMED);
            let worst = Restored { written: 3, lists_changed: (0..12).map(|i| format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\ComDlg32\OpenSavePidlMRU\.extension-name-{i}")).collect(), not_removed: 12, ..Restored::default() };
            let worst = worst.words_naming("Open and Save dialog recent folders", reg_backups::LISTS_NAMED);
            assert!(worst.ends_with("so its Put back is still offered."));
            let done = Restored { written: 3, ..Restored::default() };
            r.page.put_back_answered(Answer { said: typed.clone(), restored: Some(done) }, Some(settings_data::demo_backups(1)));
            assert_eq!(r.page.note(), Some((typed.as_str(), false)));
            r.draw();
            assert_eq!(shown_slots(&mut r.page).iter().filter(|s| matches!(s, Slot::Backup(_))).count(), 1, "the list read again is shown");
            // as drawn: every line of the longest, in three
            for said in [&typed, &lists, &worst] {
                r.page.say(said, false);
                r.draw();
                let (drawn, wrapped) = r.page.geo.foot_lines;
                assert_eq!(drawn, wrapped, "scale {scale}: every line is drawn: {said}");
                assert!(drawn <= FOOT_LINES);
            }
            r.page.say(&typed, false);
            r.draw();
            assert_eq!(r.page.geo.foot_lines, (3, 3), "scale {scale}: the longest takes the three lines");
        }
    }

    #[test]
    fn the_browser_backup_folder_is_opened_by_the_window() {
        let mut r = backups_rig(1, 1.0, true);
        let at = r.page.find_shown(|b| {
            let id = b.slots.iter().position(|s| *s == Slot::Act(Act::OpenBrowserBackups))? as u32 + 1;
            let i = b.form.rows().iter().position(|row| row.id() == Some(id))?;
            Some(b.form.control_rect(i))
        }).unwrap();
        assert_eq!(r.click(at), Outcome::Open(Act::OpenBrowserBackups));
    }
}
