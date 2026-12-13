//! The Settings page as a full page of the window, as WinUI's Settings is in 1.0.16: the title
//! row stays, and the page fills the rest (no menu bar, header or tabs). Opened from Options >
//! Settings... or Ctrl+Shift+S; Back and Cancel return to the tab that was shown, which was
//! never touched.
//!
//! The page is built when it is opened and dropped when it is left: nothing here runs, and no
//! Settings page exists, before then. What the page asks of the window comes back as an
//! [`Outcome`], which [`Next::settings_outcome`] answers:
//!
//! - `Saved`: the keys the page saved (written by the window's one settings writer, in turn
//!   with the menus' writes: [`Next::draft_writer`]) become the window's, and only those, and
//!   only what they change is applied (`Page::apply_saved`: the menus' ticks, the units, the
//!   header; the Search limits), and the light or dark is applied.
//! - `Mode`: the light or dark is shown at once; Cancel puts back the saved one. A known
//!   difference from the WinUI front end: there a pick on the Theme page also becomes its
//!   remembered Custom set (`theme_pick` in `themepage.rs`); here Save writes `theme` only, and
//!   the remembered Custom set stays as it was.
//! - `Open`: Roaming or Local data, or the browser backup folder, in Explorer (a folder only is
//!   opened; nothing deletes).
//! - `AskPutBack` and `PutBack`: a registry backup's Put back, as 1.0.16's Settings does it
//!   (`wizard.rs` `PfB_regBack`, `registry_put_back`): refused while a clean-up, another file
//!   operation or a scan runs, and in a run that writes nothing, else asked on a card the page
//!   draws; the answer Put back goes to the Cleaners tab's shared state, which restores through
//!   the result's Put back's own restore ([`Next::settings_put_back`]).
//! - `ClearRecent`: Search's recent searches are cleared at once, as 1.0.16's Settings does
//!   (`search_box.rs` `clear_recent_searches`): through the window's own copy and its file
//!   ([`Next::settings_clear_recent`]), so an open Search tab shows them gone and writes no old
//!   list back. Refused in a run that writes nothing.
//! - `Quit`: the window closes. Every way of closing it comes through [`Next::close_window`],
//!   which asks the page first: with changes not saved, the page asks to save, discard or stay.
//!
//! The store is chosen here: [`store_for`] gives the user's own file only to the real window;
//! a picture or a timing run gets the store that never writes, and tests give their own file.

use std::path::PathBuf;

use mdshared_ui::chrome;
use mdshared_ui::gfx::{Painter, Rect};
use mdshared_ui::host::{Button, Cx, Event};
use sprawl_shell::prefs::Sec;
use sprawl_shell::settings::Settings;

use crate::menus::Cmd;
use crate::page::{caption, Hover, Page, View};
use crate::settings_data::{self, Env, Store};
use crate::settings_page::{Outcome, SettingsPage, FIND_TIMER, SCROLL};
use crate::settings_rows::Act;
use super::{explorer, Msg, Next, PickerAnswer, PickerClose};
use mdshared_ui::chrome::WinButton;

pub fn command_section(cmd: Cmd) -> Option<Sec> {
    match cmd {
        Cmd::Settings => Some(Sec::General),
        Cmd::Tweaks => Some(Sec::Map),
        _ => None,
    }
}

pub(crate) fn section_index(section: Sec) -> usize {
    Sec::ALL.iter().position(|&s| s == section).unwrap_or(0)
}

/// The window's title while Settings is open.
/// What the Theme page asks of the system, behind a seam so that no test touches the real
/// clipboard or opens the colour dialog: put the line on the text clipboard, read it, and show
/// the Windows colour dialog (owner window, starting colour `0xRRGGBB`; None when cancelled).
#[derive(Clone, Copy)]
pub struct ThemeIo {
    pub copy: fn(&str) -> bool,
    pub paste: fn() -> Option<String>,
    pub colour: fn(isize, u32) -> Option<u32>,
}

impl ThemeIo {
    /// The system's own.
    pub const SYSTEM: ThemeIo = ThemeIo {
        copy: mdshared_ui::platform::set_clipboard_text,
        paste: mdshared_ui::platform::clipboard_text,
        colour: sprawl_shell::theme_colours::pick_colour,
    };
}

pub const TITLE: &str = "Settings  -  Sprawl";
/// What a press on Settings says while a review sheet is open.
pub const SETTINGS_OVER_REVIEW: &str = "Close the review first (Back): Settings can change what it shows.";

/// Where the page's Save writes: the user's own settings file only in a real window (one that
/// may write settings at all); never in a picture or a timing run.
pub fn store_for(saves: bool) -> Store {
    if saves { Store::Real } else { Store::Never }
}

/// The page, built for the window's look over the settings of `store` as they are now (with
/// nothing staged: [`settings_data::snapshot`]; the store that never writes shows `settings`).
/// `sec` is the section it opens on.
pub fn build(settings: Settings, env: Env, store: Store, sec: usize, page: &Page, system_dark: bool) -> Box<SettingsPage> {
    let settings = settings_data::snapshot(&store, &settings);
    let mut sp = SettingsPage::new(settings, env, store, sec);
    sp.icon_face = page.icon_face;
    sp.system_dark = system_dark;
    sp.high_contrast = page.high_contrast;
    Box::new(sp)
}

/// What the page shows of the system, from what the window already has (the fixed drives it
/// read on its thread after the first frame) and from the machine, read only: the five
/// administrator permissions. Explorer's menu is read
/// by the caller, through the window's [`MenuIo`](settings_data::MenuIo). A picture uses
/// [`Env::demo`] instead and never asks.
pub fn env_of(page: &Page) -> Env {
    let mut env = Env { drives: fixed(page), elevated: sprawl_core::is_elevated(), ..Env::default() };
    env.admin = settings_data::ADMIN.iter().map(|k| (*k, sprawl_shell::admin_store::get(k))).collect();
    // the registry backups, read once here as 1.0.16 reads them when the page shows them (never
    // in a run that reads none of the user's)
    env.backups = (!crate::clean_flow::process_sealed()).then(sprawl_advisor::regclean::backups);
    env
}

/// The fixed drives (type 3) of the picker's list, as the page lists them: root and label.
pub fn fixed(page: &Page) -> Vec<(String, String)> {
    page.header.drives.iter().filter(|d| d.kind == 3).map(|d| (d.root.clone(), d.label.clone())).collect()
}

/// The page drawn in the window under its title row.
pub fn paint(page: &Page, sp: &mut SettingsPage, p: &mut Painter, v: &View, anim: Option<&mut mdshared_ui::anim::Animator>) {
    paint_with_background(page, sp, p, v, anim, |_| {});
}

/// The painter still contains the displayed Settings frame when this starts.
pub(crate) fn paint_with_background(page: &Page, sp: &mut SettingsPage, p: &mut Painter, v: &View,
    anim: Option<&mut mdshared_ui::anim::Animator>, background: impl FnOnce(&mut Painter),
) {
    sp.high_contrast = page.high_contrast;
    let ground = sp.palette().page;
    sp.draw_animated(p, Rect::new(0.0, chrome::TITLE_H, v.w, v.h - chrome::TITLE_H), v.caret_on, anim, |p| {
        background(p);
        if p.frost_key().is_none() { p.fill(Rect::new(0.0, 0.0, v.w, chrome::TITLE_H), ground); }
        page.paint_title(p, v);
    });
}

/// The index of `THEME_CHOICES` saved in `s` (0, Like Windows, when none).
pub fn saved_mode(s: &Settings) -> usize {
    settings_data::saved_mode(s)
}

/// The Advisor's and Search's limits (`sprawl_advisor::tuning`) as `s` keeps them, each held at
/// its floor and ceiling: at start and after a Save, as the WinUI front end's `apply_settings`
/// does. Search reads two of them (`find.rs`).
pub fn apply_tuning(s: &Settings) {
    for k in sprawl_advisor::tuning::ALL {
        if let Some(v) = s.num(k.key).filter(|v| v.is_finite() && *v >= 0.0) {
            sprawl_advisor::tuning::set(k, v as u64);
        }
    }
}

/// The program folders the Advisor's compression rule reads (`sprawl_advisor::program_folders`),
/// as `s` keeps them, through `load`: at start, before any rule runs, and after a Save that
/// changed them (an Add or a Remove in Settings > Scanning), as 1.0.16's `main` and its Save did.
pub fn apply_program_folders(s: &Settings, load: fn(&str)) {
    load(s.get(sprawl_advisor::program_folders::SETTING).unwrap_or(""));
}

/// `s` with the keys of the settings in `saved` as `from` has them: what the window takes of a
/// Save, and nothing else of the page's copy (another key, the results table's columns say,
/// may have moved on in the window since the page opened).
pub fn with_saved(s: &Settings, from: &Settings, saved: &[&'static str]) -> Settings {
    let mut s = s.clone();
    // the window's copy is only read from: the file was written by the draft's own save
    for k in saved.iter().flat_map(|k| settings_data::stored_keys(k)) {
        match from.get(k) {
            Some(v) => s.remember(k, v),
            None => s.forget(k),
        }
    }
    s
}

/// A picture's section (`--settings <id>`): its id, the settings shown and what the page is
/// told of the system ([`Env::demo`]'s stand-ins). `treemap` is `map`; `<id>+folders` lists nine
/// program folders, `<id>+drives` ten fixed drives, `<id>+backups` six registry backups
/// (stand-ins), to see the lists paged, and `<id>+elevated` the page as Sprawl running as
/// administrator shows it (either suffix may follow the other).
pub fn picture_section(section: &str) -> (&str, Settings, Env) {
    let (mut section, mut elevated, mut backups) = (section, false, false);
    loop {
        // `<id>+elevated`: as Sprawl running as administrator shows it (stand-ins: nothing is asked)
        if let Some(id) = section.strip_suffix("+elevated") {
            (section, elevated) = (id, true);
        } else if let Some(id) = section.strip_suffix("+backups") {
            (section, backups) = (id, true);
        } else {
            break;
        }
    }
    let (id, folders, drives) = match (section.strip_suffix("+folders"), section.strip_suffix("+drives")) {
        (Some(id), _) => (id, true, false),
        (_, Some(id)) => (id, false, true),
        _ => (section, false, false),
    };
    let id = if id.eq_ignore_ascii_case("treemap") { "map" } else { id };
    let mut s = Settings::default();
    if folders {
        let list: Vec<String> = (1..=9).map(|i| format!("D:\\Programs\\Suite {i}\\Applications and their tools")).collect();
        s.set("programFolders", list.join(";"));
    }
    let mut env = Env::demo();
    if elevated {
        env.elevated = true;
        env.admin = vec![("adminShellMenu", true), ("adminClaudeCode", true)];
    }
    if drives {
        env.drives = (0..10u8).map(|i| (format!("{}:\\", (b'D' + i) as char), format!("Disk {}", i + 1))).collect();
    }
    if backups {
        env.backups = Some(settings_data::demo_backups(6));
    }
    (id, s, env)
}

/// A picture's History on disk step, after the section's id (`history+armed`): the id without
/// it, and the step.
pub fn history_step(section: &str) -> (&str, Option<&str>) {
    for step in HISTORY_STEPS {
        if let Some(id) = section.strip_suffix(&format!("+{step}")) {
            return (id, Some(step));
        }
    }
    (section, None)
}

/// History on disk as a picture shows it: Clear pressed once (`armed`, `armed-left` with files
/// Clear leaves alone), clearing, what a clear said (`cleared`, `left`), nothing saved (`empty`),
/// only files in a folder History can't place (`strays`).
/// Stand-ins only: the picture's page has no snapshots folder, and nothing runs.
pub const HISTORY_STEPS: [&str; 7] = ["armed-left", "armed", "clearing", "cleared", "left", "empty", "strays"];

pub fn picture_history(sp: &mut SettingsPage, step: &str) {
    use sprawl_advisor::history::{Cleared, Counted};
    use sprawl_shell::history_disk::HistoryDisk;
    let stray = PathBuf::from(r"C:\Users\Example\AppData\Local\Sprawl\snapshots\0123456789abcdef");
    let folders = || ["C:\\Work", "D:\\Photos", "E:\\Archive", "D:\\Music"].iter().map(PathBuf::from).collect::<Vec<_>>();
    let disk = &mut sp.draft.history.disk;
    match step {
        "armed" => *disk = HistoryDisk::picture_armed(Counted::stand_in(38, 412 << 20, folders(), Vec::new())),
        "armed-left" => *disk = HistoryDisk::picture_armed(Counted::stand_in(35, 380 << 20, folders(), vec![(stray, 3)])),
        "clearing" => *disk = HistoryDisk::picture_clearing(Counted::stand_in(38, 412 << 20, folders(), Vec::new())),
        "cleared" => {
            *disk = HistoryDisk::showing(Some(Counted::default()));
            disk.note = Some(sprawl_shell::wizard_logic::clear_note(Ok(Cleared { deleted: 38, left: 0, unknown: Vec::new(), newer: 0, held: 0 })));
        }
        "left" => {
            // every kind of leftover at once: in use, saved since with a base it needs, and in a
            // folder History can't place (the longest note, with a whole path)
            *disk = HistoryDisk::showing(Some(Counted::stand_in(4, 24 << 20, vec![PathBuf::from("D:\\Photos")], vec![(stray.clone(), 2)])));
            disk.note = Some(sprawl_shell::wizard_logic::clear_note(Ok(Cleared { deleted: 35, left: 6, unknown: vec![(stray, 2)], newer: 1, held: 1 })));
        }
        "empty" => *disk = HistoryDisk::showing(Some(Counted::default())),
        // only files in a folder History can't place: no Clear, and where they are
        "strays" => *disk = HistoryDisk::showing(Some(Counted::stand_in(0, 0, Vec::new(), vec![(stray, 2)]))),
        _ => {}
    }
}

/// Whether the window is dark in `mode` when the system is `system`.
pub fn dark_in(mode: usize, system: bool) -> bool {
    match mode {
        1 => false,
        2 => true,
        _ => system,
    }
}

/// The caption button at `(x, y)` of a window `w` wide.
fn caption_at(w: f32, x: f32, y: f32) -> Option<WinButton> {
    if chrome::NATIVE_FRAME {
        return None;
    }
    [WinButton::Close, WinButton::Max, WinButton::Min].into_iter().find(|b| caption(w, *b).contains(x, y))
}

/// What "Open browser backup folder" says: nothing when `open` (Explorer) took the folder, why
/// not otherwise: there is no such folder yet, or Explorer didn't start.
pub fn browser_backups_said(folder: Result<PathBuf, &str>, open: impl FnOnce(&std::path::Path) -> std::io::Result<()>) -> Option<String> {
    match folder {
        Ok(dir) => open(&dir).err().map(|e| format!("Couldn't open Explorer: {e}")),
        Err(why) => Some(why.to_string()),
    }
}

fn folder(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(|a| PathBuf::from(a).join("Sprawl")).filter(|p| p.is_dir())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ModalCaption {
    Redraw,
    Drag,
    Close,
    Maximize,
    Minimize,
}

impl Next {
    /// The caption belongs to the window even while Settings or setup owns content input.
    pub(crate) fn modal_caption_input(&mut self, width: f32, event: &Event) -> Option<ModalCaption> {
        let at = |x, y| caption_at(width, x, y).map(Hover::Caption);
        match *event {
            Event::PointerMove { x, y } if y < chrome::TITLE_H => {
                self.page.hover = at(x, y);
                Some(ModalCaption::Redraw)
            }
            Event::Press { x, y, button: Button::Left, clicks } if y < chrome::TITLE_H => {
                if let Some(over) = at(x, y) {
                    self.page.armed.press(over);
                    Some(ModalCaption::Redraw)
                } else {
                    Some(if clicks == 2 { ModalCaption::Maximize } else { ModalCaption::Drag })
                }
            }
            Event::Release { x, y, button: Button::Left } if matches!(self.page.armed.held(), Some(Hover::Caption(_))) => {
                Some(match self.page.armed.release(at(x, y).as_ref()) {
                    Some(Hover::Caption(WinButton::Close)) => ModalCaption::Close,
                    Some(Hover::Caption(WinButton::Max)) => ModalCaption::Maximize,
                    Some(Hover::Caption(WinButton::Min)) => ModalCaption::Minimize,
                    _ => ModalCaption::Redraw,
                })
            }
            Event::PointerMove { .. } | Event::PointerLeave => {
                self.page.hover = None;
                None
            }
            _ => None,
        }
    }

    pub(crate) fn modal_caption_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        let before = self.page.hover;
        let effect = self.modal_caption_input(cx.size().0, event);
        if matches!(event, Event::PointerMove { .. } | Event::PointerLeave) {
            self.redraw_hover(cx, before);
            return effect.is_some();
        }
        let Some(effect) = effect else { return false };
        match effect {
            ModalCaption::Close => self.close_window(cx),
            ModalCaption::Maximize => cx.toggle_maximize(),
            ModalCaption::Minimize => cx.minimize(),
            ModalCaption::Drag => cx.drag_window(),
            ModalCaption::Redraw => {}
        }
        cx.request_redraw_all();
        true
    }

    /// Opens Settings on General or the requested section. An open draft stays staged.
    pub(crate) fn open_settings(&mut self, cx: &mut Cx<'_, Msg>, section: Sec) {
        let opened = self.open_settings_section(section, platform_dark(), env_of);
        if opened {
            cx.set_title("Settings - Sprawl");
        }
        self.refresh_settings_alert_status();
        cx.request_redraw_all();
    }

    fn refresh_settings_alert_status(&mut self) {
        let Some(sp) = self.settings_open.as_ref().filter(|sp| sp.section_of() == Sec::History) else { return };
        let Some(post) = self.post.clone() else { return };
        let task = sp.draft.env.alert_task.clone();
        self.settings_alert_read_id += 1;
        let id = self.settings_alert_read_id;
        std::thread::spawn(move || {
            if let Some(status) = task.status() {
                post.send(Msg::AlertStatus(id, status));
            }
        });
    }

    pub(crate) fn take_settings_alert_status(&mut self, id: u64, status: &str) {
        if let Some(sp) = self.settings_open.as_mut().filter(|_| id == self.settings_alert_read_id) {
            sp.take_alert_status(status);
        }
    }

    fn read_settings_community_choice(&mut self, read: impl FnOnce() -> Option<bool> + Send + 'static) {
        let Some(post) = self.post.clone() else { return };
        let Some(sp) = self.settings_open.as_mut() else { return };
        if sp.draft.env.community.is_some() || crate::community_downloads::Preferences::read(&sp.draft.settings).choice.is_some() {
            return;
        }
        let id = self.settings_page_id;
        sp.draft.env.community_loading = true;
        std::thread::spawn(move || post.send(Msg::SettingsCommunityChoice(id, read())));
    }

    pub(crate) fn take_settings_community_choice(&mut self, id: u64, choice: Option<bool>) {
        if let Some(sp) = self.settings_open.as_mut().filter(|_| id == self.settings_page_id) {
            sp.take_community_fallback(choice);
        }
    }

    fn browse_uninstaller(&mut self, owner: Option<isize>) -> Result<(), String> {
        let owner = owner.ok_or("the Settings window is unavailable")?;
        let id = self.settings_page_id;
        self.start_picker(|_| move || {
            let picked = sprawl_shell::dialogs::pick_uninstaller(owner).map_err(|e| e.to_string());
            PickerAnswer::Uninstaller(id, picked)
        })
    }

    pub(crate) fn take_settings_uninstaller(&mut self, id: u64, picked: Result<Option<PathBuf>, String>) {
        if let Some(sp) = self.settings_open.as_mut().filter(|_| id == self.settings_page_id) {
            sp.uninstaller_browsed(picked);
        }
    }

    /// [`open_settings`](Self::open_settings) but the window's title and redraw: true when the
    /// page opened (an open page goes to the section asked for instead).
    pub(crate) fn open_settings_section(&mut self, section: Sec, system_dark: bool, env: impl FnOnce(&Page) -> Env) -> bool {
        let sec = section_index(section);
        if let Some(sp) = &mut self.settings_open {
            if !sp.closing() {
                sp.open(sec);
            }
            self.load_settings_keep_list();
            return false;
        }
        // not over a review: a setting saved there (the Recycle Bin) would change what its
        // consents were given for
        if let Some(why) = self.settings_refused() {
            self.page.said = Some(why.into());
            return false;
        }
        // whatever popup was open is closed; the tab under keeps all it had
        self.page.strip.close();
        self.page.col_menu = None;
        self.page.row_menu = None;
        self.page.hover = None;
        self.page.header.drive.close();
        if let Some(body) = self.page.slots.get_mut(self.page.tab).and_then(|s| s.body()) {
            body.hide();
        }
        let mut env = env(&self.page);
        env.ai_io = env.ai_io.or(self.ai_io);
        if self.ai_io.is_some() {
            env.ai_log = Some(crate::settings_ai_data::LogIo::SYSTEM);
        }
        if let Some(log) = env.ai_log {
            env.log = log.describe();
            env.labels = self.ai_notes_line();
        }
        // the Keep list as the Advisor's memory has it (read now, when no read has: 1.0.16's
        // `memory_ready`); a picture's stand-ins stay
        if env.kept.is_none() {
            env.kept = self.keep_list();
        }
        if let Some(status) = self.community_status() {
            env.community_status = status;
        }
        // how many recent searches are kept, as their file holds them now (a picture's stand-in
        // stays)
        if env.recent.is_none() {
            env.recent = Some(self.recent_count());
        }
        // Save writes the administrator permissions through the window's own store (the
        // system's only in the window `main` makes)
        env.admin_io = self.admin_io;
        // "Scan with Sprawl" is read, and Save adds or removes it, through the window's own seam
        // (the registry's only in the window `main` makes)
        env.menu = self.explorer_menu;
        let explorer = self.read_explorer_menu();
        env.explorer = explorer.value().unwrap_or(self.page.explorer_menu);
        env.explorer_busy = explorer == settings_data::MenuRead::Busy;
        env.explorer_unavailable = explorer == settings_data::MenuRead::Unavailable;
        env.alert_task = self.alert_task.clone();
        let mut sp = build(self.page.settings.clone(), env, store_for(self.saves), sec, &self.page, system_dark);
        // Save writes through the window's one settings writer, after what the menus asked for
        sp.draft.writer = self.draft_writer();
        // History on disk counts and clears the window's own History (never in a picture or a
        // timed run: those show `Env::history`, and never count or clear)
        if self.saves {
            sp.draft.history.base = sprawl_advisor::history::base_dir();
            sp.draft.history.wake = self.history_disk_wake.clone();
        }
        if let Some(proxy) = self.proxy.clone() {
            sp.ai_wake = Some(std::sync::Arc::new(move || { proxy.send(Msg::SettingsAi); }));
        }
        self.settings_open = Some(sp);
        self.load_settings_keep_list();
        self.settings_alert_read_id += 1;
        self.settings_page_id += 1;
        if self.saves {
            self.read_settings_community_choice(settings_data::read_community_choice);
        }
        self.title_before = Some(std::mem::replace(&mut self.page.title, TITLE.into()));
        true
    }

    /// Why Settings doesn't open now: a review sheet is open on the tab shown.
    pub(crate) fn settings_refused(&self) -> Option<&'static str> {
        self.page.slots.get(self.page.tab).is_some_and(|s| s.sheet_open()).then_some(SETTINGS_OVER_REVIEW)
    }

    /// Leave the Settings page and restore the saved appearance.
    fn leave_settings(&mut self) {
        // a Clear History still running goes on; the window waits for it at its close
        self.keep_history_clears();
        self.settings_open = None;
        if let Some(t) = self.title_before.take() {
            self.page.title = t;
        }
        self.page.set_looks(sprawl_shell::theme_options::Picks::from_settings(|k| self.page.settings.get(k)));
        self.mode = saved_mode(&self.page.settings);
    }

    fn show_settings_closed(&mut self, cx: &mut Cx<'_, Msg>) {
        cx.cancel_timer(SCROLL);
        cx.cancel_timer(FIND_TIMER);
        let root = self.page.tree.as_ref().map(|t| t.root_path.clone());
        self.set_title(cx, root.as_deref());
        self.set_mode(cx, self.mode);
        cx.request_redraw_all();
    }

    /// The light or dark of `THEME_CHOICES` index `mode` shown on the window.
    pub(crate) fn set_mode(&mut self, cx: &mut Cx<'_, Msg>, mode: usize) {
        self.mode = mode;
        let dark = dark_in(mode, platform_dark());
        self.theme(cx, dark);
        if let Some(sp) = self.settings_open.as_mut() {
            sp.system_dark = platform_dark();
        }
    }

    /// Closes the window: every way of closing it while Settings is open asks the page first
    /// (the caption's Close, Alt+F4 and the taskbar's Close, a timed close), and a page with
    /// changes not saved asks to save them, close without them, or stay.
    pub(crate) fn close_window(&mut self, cx: &mut Cx<'_, Msg>) {
        self.close_after_operation(true, |next, out| next.settings_outcome(cx, out));
    }

    pub(crate) fn close_after_operation(&mut self, requested: bool, effect: impl FnOnce(&mut Self, Outcome)) {
        if !requested {
            return;
        }
        if self.defer_picker_close(PickerClose::Request) {
            return;
        }
        if self.page.deleting.defer_close_for_overwrite_report() {
            effect(self, Outcome::Redraw);
            return;
        }
        if self.hold_setup_close() {
            return;
        }
        let out = match self.settings_open.as_mut() {
            Some(sp) => sp.ask_close(),
            None => Outcome::Quit,
        };
        effect(self, out);
    }

    /// What the page asked of the window.
    pub(crate) fn settings_outcome(&mut self, cx: &mut Cx<'_, Msg>, out: Outcome) {
        let view = crate::view_of(cx);
        self.route_settings_outcome(&view, out, |next, out| next.settings_effect(cx, out));
    }

    pub(crate) fn route_settings_outcome(&mut self, view: &View, out: Outcome, effect: impl FnOnce(&mut Self, Outcome)) {
        let out = match out {
            Outcome::Keep(edit) => {
                self.settings_keep(&edit);
                Outcome::Redraw
            }
            Outcome::Quit => {
                self.quit_saved(view);
                Outcome::Quit
            }
            Outcome::Closed | Outcome::DiscardAndQuit => {
                self.leave_settings();
                out
            }
            Outcome::Saved(keys) => self.take_saved(view, &keys).map_or(Outcome::Redraw, Outcome::Mode),
            Outcome::AskPutBack(i) => {
                let busy = self.put_back_refusal();
                self.settings_open.as_mut().map_or(Outcome::None, |sp| sp.ask_put_back(i, busy))
            }
            Outcome::PutBack(offer) => self.settings_put_back(&offer),
            Outcome::ClearRecent => self.settings_clear_recent(),
            Outcome::AiData(action) => self.settings_ai_data(action),
            other => other,
        };
        effect(self, out);
    }

    /// The Advisor's Keep list, from the Cleaners tab's memory, as Settings lists it.
    fn keep_list(&mut self) -> Option<Vec<String>> {
        let body = self.page.slots.get_mut(crate::page::CLEANERS_TAB).and_then(|s| s.body())?;
        body.keep_list().map(|k| k.iter().map(|p| p.display().to_string()).collect())
    }

    fn ai_notes_line(&mut self) -> String {
        self.page.slots[crate::page::CLEANERS_TAB].body().and_then(|b| b.ai_notes()).map_or_else(
            || "Couldn't read the saved AI labels and proposals.".into(),
            |n| sprawl_shell::format::plural(n as u64, "saved AI item"),
        )
    }

    fn settings_ai_data(&mut self, action: crate::settings_ai_data::Action) -> Outcome {
        use crate::settings_ai_data::{Action, UNAVAILABLE};
        let Some(log) = self.settings_open.as_ref().and_then(|sp| {
            if sp.draft.store == Store::Never { None } else { sp.draft.env.ai_log }
        }) else { return Outcome::None };
        let mut labels = None;
        let result = match action {
            Action::OpenLog => log.open(),
            Action::ClearLog => log.clear(),
            Action::Forget => {
                let result = self.page.slots[crate::page::CLEANERS_TAB].body().and_then(|b| b.forget_ai_notes())
                    .unwrap_or_else(|| Err(UNAVAILABLE.into()));
                if result.is_ok() {
                    for slot in &mut self.page.slots {
                        if let Some(body) = slot.body() { body.clear_ai_conversation(); }
                    }
                    labels = Some(self.ai_notes_line());
                }
                result.map(|n| format!("Forgot {}. Approved rules and cleaners stay.", sprawl_shell::format::plural(n as u64, "saved AI item")))
            }
        };
        if let Some(sp) = self.settings_open.as_mut() {
            sp.ai_data_done(result, log.describe(), labels);
        }
        Outcome::Redraw
    }

    fn load_settings_keep_list(&mut self) {
        if self.settings_open.as_ref().is_some_and(|sp| sp.section_of() == Sec::Cleaning && sp.draft.env.kept.is_none()) {
            if let Some(kept) = self.keep_list() {
                if let Some(sp) = &mut self.settings_open {
                    sp.take_keep_list(kept);
                }
            }
        }
    }

    pub(crate) fn community_status(&mut self) -> Option<String> {
        self.page.slots.get_mut(crate::page::CLEANERS_TAB)?.body()?.community_status()
    }

    /// Settings' Keep list Add or Remove: made and saved at once by the Cleaners tab's memory
    /// (the Advisor's), then said on the page with the list as it is now.
    pub(crate) fn settings_keep(&mut self, edit: &crate::tabs::KeepEdit) {
        let answer = self.page.slots.get_mut(crate::page::CLEANERS_TAB).and_then(|s| s.body()).and_then(|b| b.keep_edit(edit));
        let unsaved = match edit {
            crate::tabs::KeepEdit::Add(_) => sprawl_shell::remembered::KEEP_ADD_UNSAVED,
            crate::tabs::KeepEdit::Remove(_) => sprawl_shell::remembered::KEEP_REMOVE_UNSAVED,
        };
        let (said, changed) = answer.unwrap_or_else(|| (unsaved.to_string(), false));
        let kept = self.keep_list();
        if let Some(sp) = self.settings_open.as_mut() {
            sp.keep_done(&said, changed, kept);
        }
    }

    /// How many recent searches are kept now: their file read again (another window may have
    /// noted or cleared some), or in a run that keeps them in memory, the window's copy.
    pub(crate) fn recent_count(&mut self) -> usize {
        match self.history_store.load() {
            Some(h) => h.recent.len(),
            None => self.history().recent.len(),
        }
    }

    /// Settings' Clear recent searches now (1.0.16's `PfB_recentClear`): the recent searches go
    /// and the pinned ones stay, in the file (read again under its lock, so what another window
    /// pinned stays) and in this window's copy, which Search shows and writes from. Nothing in a
    /// run that writes nothing, as 1.0.16's screenshot mode. The page says what was done.
    pub(crate) fn settings_clear_recent(&mut self) -> Outcome {
        let done = if self.saves {
            let cache = self.history().clone();
            self.history_store.update(&cache, |h| h.recent.clear()).map(|h| {
                let left = h.recent.len();
                self.page.ui.history = Some(h);
                left
            })
        } else {
            Err(sprawl_shell::reg_backups::WRITES_NOTHING.to_string())
        };
        let Some(sp) = self.settings_open.as_mut() else { return Outcome::None };
        sp.recent_cleared(done);
        Outcome::Redraw
    }

    /// Why a registry backup is not put back now, if it isn't (1.0.16's read-only refusal, then
    /// `registry_put_back_refusal`): this run writes nothing, or a clean-up, another file
    /// operation (an uncompress, a manual Delete), a scan, or an update being applied runs.
    pub(crate) fn put_back_refusal(&self) -> Option<&'static str> {
        use sprawl_shell::reg_backups::{self, Busy};
        if !self.page.slots.iter().find_map(|s| s.registry_writes()).unwrap_or(false) {
            return Some(reg_backups::WRITES_NOTHING);
        }
        let mut busy = self.page.slots.iter().map(|s| s.put_back_busy()).fold(Busy::default(), |a, b| Busy { cleanup: a.cleanup || b.cleanup, file_op: a.file_op || b.file_op, ..a });
        busy.scan = self.page.header.job.is_some();
        busy.update = self.updater.applying;
        reg_backups::refusal(busy)
    }

    /// The Put back question answered Put back: what runs is asked again (something may have
    /// started while it was open), then the Cleaners tab's shared state puts the backup back;
    /// the page says what it did, with the list read again when the restore ran.
    pub(crate) fn settings_put_back(&mut self, offer: &sprawl_shell::reg_backups::Offer) -> Outcome {
        use sprawl_shell::reg_backups::{self, Answer};
        let busy = self.put_back_refusal();
        let answer = match busy {
            Some(why) => Answer { said: why.into(), restored: None },
            None => self.page.slots.iter_mut().find_map(|s| s.registry_put_back(offer, None)).unwrap_or(Answer { said: reg_backups::WRITES_NOTHING.into(), restored: None }),
        };
        // the list read again when the restore ran, as 1.0.16 does (a run that reads none of the
        // user's never gets here with a restore)
        let fresh = answer.restored.is_some().then(self.read_backups);
        self.settings_open.as_mut().map_or(Outcome::None, |sp| sp.put_back_answered(answer, fresh))
    }

    fn settings_effect(&mut self, cx: &mut Cx<'_, Msg>, out: Outcome) {
        match out {
            Outcome::None | Outcome::Unused => return,
            Outcome::Redraw => {}
            Outcome::Closed => return self.show_settings_closed(cx),
            Outcome::DiscardAndQuit => {
                self.show_settings_closed(cx);
                return self.quit_window(cx);
            }
            Outcome::Quit => return self.quit_window(cx),
            Outcome::Saved(_) | Outcome::Keep(_) | Outcome::AiData(_) => unreachable!("handled by route_settings_outcome"),
            Outcome::Mode(i) => self.set_mode(cx, i),
            Outcome::CopyTheme(_) | Outcome::CopyMcpSetup | Outcome::PasteTheme | Outcome::PickColour(_) => {
                if matches!(out, Outcome::PickColour(_)) {
                    // the dialog runs its own loop until it closes: no press of this window is held after it
                    self.let_go(cx);
                }
                let owner = crate::winicon::hwnd(cx.window()).unwrap_or(0);
                let next = self.theme_io_effect(out, owner);
                return self.settings_effect(cx, next);
            }
            Outcome::BrowseUninstaller => {
                self.let_go(cx);
                if let Err(why) = self.browse_uninstaller(crate::winicon::hwnd(cx.window())) {
                    self.take_settings_uninstaller(self.settings_page_id, Err(why));
                }
            }
            Outcome::AskPutBack(_) | Outcome::PutBack(_) | Outcome::ClearRecent => unreachable!("handled by route_settings_outcome"),
            Outcome::Open(Act::OpenBrowserBackups) => {
                let said = browser_backups_said(sprawl_shell::reg_backups::browser_backup_folder(), |dir| std::process::Command::new(explorer()).arg(dir).spawn().map(|_| ()));
                if let (Some(text), Some(sp)) = (said, self.settings_open.as_mut()) {
                    sp.say(&text, true);
                }
            }
            Outcome::Open(act) => {
                let var = if act == Act::OpenLocal { "LOCALAPPDATA" } else { "APPDATA" };
                let said = match folder(var) {
                    Some(dir) => match std::process::Command::new(explorer()).arg(&dir).spawn() {
                        Ok(_) => None,
                        Err(e) => Some(format!("Couldn't open Explorer: {e}")),
                    },
                    None => Some("That folder does not exist yet.".to_string()),
                };
                if let (Some(text), Some(sp)) = (said, self.settings_open.as_mut()) {
                    sp.say(&text, true);
                }
            }
        }
        // the picks tried on the page show on the whole window (Cancel takes them back)
        if let Some(picks) = self.settings_open.as_ref().map(|sp| sp.draft.picks().clone()) {
            self.page.set_looks(picks);
        }
        self.watch_search_reads(cx);
        cx.request_redraw_all();
    }

    /// What the Theme page asked of the system, done through [`ThemeIo`]: Copy theme puts the line
    /// on the clipboard, Paste theme gives the page the clipboard's text, and the colour dialog's
    /// colour (with `owner` as its window) is the custom accent. What the page does next.
    pub(crate) fn theme_io_effect(&mut self, out: Outcome, owner: isize) -> Outcome {
        let io = self.theme_io;
        let Some(sp) = self.settings_open.as_mut() else { return Outcome::None };
        match out {
            Outcome::CopyTheme(line) => {
                let ok = (io.copy)(&line);
                sp.say(if ok { sprawl_shell::theme_options::NOTE_COPIED } else { "Couldn't put the theme on the clipboard." }, !ok);
                Outcome::Redraw
            }
            Outcome::CopyMcpSetup => {
                match crate::mcp_setup::copy(io.copy) {
                    Ok(()) => sp.say("Copied the Claude Code setup command.", false),
                    Err(why) => sp.say(why, true),
                }
                Outcome::Redraw
            }
            Outcome::PasteTheme => sp.paste_theme((io.paste)().as_deref()),
            Outcome::PickColour(from) => match (io.colour)(owner, from) {
                Some(rgb) => sp.set_accent_colour(rgb),
                None => Outcome::Redraw,
            },
            other => other,
        }
    }

    /// The page said Quit: a Save made at its close prompt is applied first, as any Save is
    /// ([`take_saved`](Self::take_saved)), before the window goes.
    pub(crate) fn quit_saved(&mut self, view: &View) {
        let keys = self.settings_open.as_mut().map(|sp| std::mem::take(&mut sp.saved_on_close)).unwrap_or_default();
        if !keys.is_empty() {
            self.take_saved(view, &keys);
        }
    }

    /// What the window takes of a Save of settings `keys`: their values in its own copy, and
    /// only what they change applied (the numbers' style, the limits, the menus' ticks, the
    /// units, the panes). A File Types pane hidden gives up the keyboard, as the menu's switch
    /// has it do. The light or dark saved, to show; None with no page open.
    pub(crate) fn take_saved(&mut self, view: &View, keys: &[&'static str]) -> Option<usize> {
        // 1.0.16 applies the administrator switches at Save (`admin_flags`): a clean-up already
        // running holds tool commands back from now on, not only from its next review. Read from
        // the store as written (the store that does nothing reads off, the safe way)
        if keys.contains(&crate::clean_flow::USER_TOOLS_KEY) {
            sprawl_advisor::ELEVATED_USER_TOOLS.store((self.admin_io.get)(crate::clean_flow::USER_TOOLS_KEY), std::sync::atomic::Ordering::Relaxed);
        }
        if self.ai_io.is_some() && keys.contains(&crate::settings_ai::CLI_ADMIN_KEY) {
            sprawl_advisor::ELEVATED_CLAUDE_CODE.store((self.admin_io.get)(crate::settings_ai::CLI_ADMIN_KEY), std::sync::atomic::Ordering::Relaxed);
        }
        let sp = self.settings_open.as_ref()?;
        let written = sp.draft.settings.clone();
        // Explorer's menu is not in the file: Options ticks what the Save left in the registry
        if keys.contains(&"oExplorer") {
            let there = sp.draft.env.explorer;
            self.explorer_menu_pending |= sp.draft.env.explorer_busy;
            self.page.set_explorer_menu(there);
        }
        let sp = self.settings_open.as_ref()?;
        self.settings_applied.extend(keys.iter().map(|&key| (key, sp.draft.saved_at(key))));
        if keys.contains(&"searchDrivesOn") {
            self.scope_applied = self.scope_revision();
        }
        self.apply_saved_settings(view, &written, keys)
    }

    pub(crate) fn late_settings_saved(&mut self, view: &View, attempt: settings_data::SaveAttempt, written: &Settings, scope: Option<u64>) -> Option<usize> {
        let sequence = attempt.sequence;
        let scope_current = scope.is_some() && self.scope_revision() == scope;
        let keys: Vec<_> = attempt.keys().filter(|&key| {
            (key != "searchDrivesOn" || scope_current) && self.settings_applied.get(key).is_none_or(|&applied| applied < sequence)
        }).collect();
        if keys.contains(&"searchDrivesOn") {
            self.scope_applied = scope;
        }
        let theme = keys.contains(&settings_data::MODE_KEY);
        if keys.contains(&crate::clean_flow::USER_TOOLS_KEY) {
            sprawl_advisor::ELEVATED_USER_TOOLS.store((self.admin_io.get)(crate::clean_flow::USER_TOOLS_KEY), std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(sp) = self.settings_open.as_mut() {
            sp.late_saved(attempt, written, theme);
        }
        self.settings_applied.extend(keys.iter().map(|&key| (key, sequence)));
        let saved = self.apply_saved_settings(view, written, &keys);
        saved.filter(|_| theme).map(|mode| {
            self.settings_open.as_ref().map_or(mode, |sp| sp.draft.index(settings_data::MODE_KEY))
        })
    }

    pub(crate) fn apply_saved_settings(&mut self, view: &View, written: &Settings, keys: &[&'static str]) -> Option<usize> {
        if keys.is_empty() {
            return None;
        }
        let saved = with_saved(&self.page.settings, written, keys);
        if keys.iter().any(|&key| matches!(key, "ai" | "aiWebLookup" | "offline" | crate::settings_ai::CLI_ADMIN_KEY)) {
            for slot in &mut self.page.slots {
                if let Some(body) = slot.body() { body.ai_settings_changed(); }
            }
        }
        let stored: Vec<&str> = keys.iter().flat_map(|k| settings_data::stored_keys(k)).copied().collect();
        if stored.iter().any(|key| matches!(*key, "offline" | "oUpdates")) {
            self.reset_held_update_retry();
        }
        if stored.iter().any(|key| crate::alert_task::changes_task(key)) {
            self.settings_alert_read_id += 1;
            if let Some(sp) = self.settings_open.as_mut() {
                sp.saved_alert_settings();
            }
            self.refresh_settings_alert_status();
        }
        if stored.contains(&"decimal") {
            sprawl_shell::format::DECIMAL.store(saved.bool("decimal") == Some(true), std::sync::atomic::Ordering::Relaxed);
        }
        apply_tuning(&saved);
        if stored.contains(&sprawl_advisor::program_folders::SETTING) {
            apply_program_folders(&saved, self.program_folders);
            // the report was made with the old list (1.0.16 ran the Advisor again)
            let _ = self.page.slots.iter_mut().any(|s| s.program_folders_changed());
        }
        let search_sort = self.page.sort();
        self.page.apply_saved(&saved, &stored);
        if self.page.sort() != search_sort {
            self.search();
            self.save_table();
        }
        if stored.iter().any(|key| matches!(*key, "searchDrivesOn" | "searchDrivesOff" | "snapshots" | "searchSnapshots")) {
            self.search_settings_changed();
        }
        if stored.contains(&"oTypes") {
            for tab in [crate::page::TREE_TAB, crate::page::FILES_TAB] {
                self.view_command(view, tab, crate::tabs::ViewCmd::Layout);
            }
        }
        // the map's settings, as 1.0.16's Save applies them (`pref_apply`): Show treemap and
        // Options > Map's switches as their menu commands do, smoothing as its menu does, and the
        // tunings read again; the view, its colours and the rest stay as they are on screen
        for (key, on) in [("oTreemap", true), ("oTilt", true), ("oNames", true), ("oCushion", true), ("oMirror", true), ("oFree", false), ("oAlloc", false)] {
            if stored.contains(&key) {
                self.page.map.switch(key, saved.bool(key).unwrap_or(on));
            }
        }
        if stored.contains(&"aa") {
            self.page.map.switch(saved.get("aa").unwrap_or("aaMedium"), true);
        }
        if stored.iter().any(|key| matches!(*key, "palette" | "lift" | "cushion" | "tilt" | "animate")) {
            self.page.map.apply_tunings(&saved);
        }
        Some(saved_mode(&saved))
    }

    /// The Settings page's window-level shortcuts, before the focused setting takes keys.
    pub(crate) fn settings_key(&mut self, event: &Event) -> bool {
        let Some((Cmd::Tweaks, repeat)) = super::window_shortcut(event) else { return false };
        let Some(sp) = &mut self.settings_open else { return false };
        if !repeat && !sp.closing() {
            sp.open(section_index(Sec::Map));
        }
        true
    }

    /// While the page is open it has every event but the title row's: the caption buttons and
    /// the drag. True when the event was answered.
    pub(crate) fn settings_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        if self.settings_open.is_none() {
            return false;
        }
        if self.settings_key(event) {
            cx.request_redraw_all();
            return true;
        }
        if self.modal_caption_event(cx, event) {
            return true;
        }
        match event {
            // the system's light or dark and contrast, for the page's Like Windows (the window
            // takes them too)
            Event::Theme { dark } => {
                if let Some(sp) = self.settings_open.as_mut() {
                    sp.system_dark = *dark;
                }
                return false;
            }
            Event::Contrast(_) => {
                let hc = cx.high_contrast();
                if let Some(sp) = self.settings_open.as_mut() {
                    sp.high_contrast = hc;
                }
                return false;
            }
            Event::Focus(true) => {
                self.refresh_settings_alert_status();
                if let Some(sp) = self.settings_open.as_mut() {
                    sp.refresh_ai_offline();
                }
                return false;
            }
            Event::CloseRequested => {
                self.close_window(cx);
                return true;
            }
            _ => {}
        }
        let input = matches!(event, Event::PointerMove { .. } | Event::PointerLeave | Event::Press { .. } | Event::Release { .. } | Event::Wheel { .. } | Event::Key(_) | Event::Text(_) | Event::Preedit(_) | Event::ImeEnabled | Event::ImeDisabled | Event::MenuKey { .. });
        if !input {
            return false;
        }
        let Some(sp) = self.settings_open.as_mut() else { return false };
        let before = sp.section_of();
        let out = sp.event(cx, event);
        if before != sp.section_of() {
            self.load_settings_keep_list();
            self.refresh_settings_alert_status();
        }
        self.settings_outcome(cx, out);
        cx.request_redraw_all();
        true
    }

    /// A timer of the page's (its text selection scrolling at an edge, the Find box's own).
    pub(crate) fn settings_timer(&mut self, cx: &mut Cx<'_, Msg>, name: &str) -> bool {
        let Some(sp) = self.settings_open.as_mut().filter(|sp| sp.owns_timer(name)) else { return false };
        let out = sp.timer(cx, name);
        self.settings_outcome(cx, out);
        true
    }

    /// A press the window lost, or the keyboard gone to another window: the page lets go of
    /// what it held (the window's own handling sees these first and keeps them).
    pub(crate) fn settings_lost(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) {
        if let Some(sp) = self.settings_open.as_mut() {
            let out = sp.lost(cx, event);
            self.settings_outcome(cx, out);
        }
    }
}

fn platform_dark() -> bool {
    mdshared_ui::platform::system_is_dark()
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_data::tests::scratch;
    use crate::settings_page::Outcome;
    use crate::Args;

    #[test]
    fn settings_skips_the_legacy_community_read_with_a_saved_choice() {
        let (mut n, _, _, messages) = crate::updates_tests::window(Ok(None));
        n.saves = false;
        n.page.settings.remember("communityFetch", "0");
        assert!(n.open_settings_section(Sec::Ai, true, |_| Env::default()));
        n.read_settings_community_choice(|| panic!("the saved choice must skip the legacy read"));
        let sp = n.settings_open.as_ref().unwrap();
        assert!(!sp.draft.env.community_loading && !sp.draft.on("communityFetch"));
        assert!(messages.try_recv().is_err());
    }

    #[test]
    fn settings_reads_the_legacy_community_choice_on_a_worker_when_needed() {
        let (mut n, _, _, messages) = crate::updates_tests::window(Ok(None));
        n.saves = false;
        assert!(n.open_settings_section(Sec::Ai, true, |_| Env::default()));
        let ui = std::thread::current().id();
        n.read_settings_community_choice(move || {
            assert_ne!(std::thread::current().id(), ui);
            Some(true)
        });
        assert!(n.settings_open.as_ref().unwrap().draft.env.community_loading);
        let Msg::SettingsCommunityChoice(id, choice) = messages.recv_timeout(std::time::Duration::from_secs(5)).unwrap()
            else { panic!("no community choice") };
        n.take_settings_community_choice(id, choice);
        let sp = n.settings_open.as_ref().unwrap();
        assert!(sp.draft.on("communityFetch"));
        assert!(!sp.draft.env.community_loading && !sp.draft.dirty());
    }
    use mdshared_ui::gfx::Gfx;

    #[test]
    fn only_a_real_window_that_may_write_gets_the_users_file() {
        assert_eq!(store_for(true), Store::Real);
        assert_eq!(store_for(false), Store::Never, "a picture or a timing run");
    }

    #[test]
    fn a_picture_run_of_settings_writes_nothing() {
        let (root, ini, _cleanup) = scratch("host-picture");
        let png = root.join("settings.png");
        let mut gfx = Gfx::new();
        let mut page = Page::new(true, false, &Settings::default(), false);
        let a = Args { scale: 1.0, size: crate::page::SIZE, settings: Some("cleaning".into()), ..Args::default() };
        crate::settings_picture(&a, "cleaning", &mut page, &mut gfx, &png).unwrap();
        assert!(png.is_file());
        // the picture's page has the store that never writes: Save says so, the draft is kept
        let mut sp = build(Settings::default(), Env::demo(), store_for(false), 0, &page, true);
        assert_eq!(sp.draft.store, Store::Never);
        sp.draft.set("units", "3");
        assert_eq!(sp.save(), Outcome::Redraw);
        assert!(sp.note().is_some_and(|(_, bad)| bad), "Save is refused with a reason");
        assert!(sp.draft.dirty());
        // and the run's own folder holds no settings file, nor was any other made
        assert!(!ini.exists());
        assert_eq!(std::fs::read_dir(&root).unwrap().filter_map(Result::ok).count(), 2, "the picture and the empty Sprawl folder");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_page_over_a_file_saves_to_that_file_and_the_window_takes_the_keys() {
        let (root, ini, _cleanup) = scratch("host-file");
        std::fs::write(&ini, "settingsSchema=1\r\nkeepMe=1\r\n").unwrap();
        let page = Page::new(true, false, &Settings::default(), false);
        let mut sp = build(Settings::load_from(&ini), Env::demo(), Store::File(ini.clone()), 0, &page, true);
        // the draft keeps a choice as its place in the list: 3 is MB
        sp.draft.set("units", "3");
        assert_eq!(sp.save(), Outcome::Saved(vec!["units"]));
        let mut lines: Vec<String> = std::fs::read_to_string(&ini).unwrap().lines().map(str::to_string).collect();
        lines.sort();
        assert_eq!(lines, ["keepMe=1", "settingsSchema=1", "units=uMB"]);
        // what the window then reads: its page applies the saved key
        let mut page = page;
        page.apply_settings(&with_saved(&page.settings, &sp.draft.settings, &["units"]));
        assert_eq!(page.settings.get("units"), Some("uMB"));
        let _ = std::fs::remove_dir_all(root);
    }

    /// The window takes the keys a Save wrote, and only those: its own copy may have moved on
    /// since the page opened. (The results table's columns changed meanwhile, through the
    /// window's own `save_table`, are in `main.rs`'s
    /// `a_table_change_then_an_unrelated_settings_save_keeps_the_table_as_it_is`.)
    #[test]
    fn a_save_puts_back_nothing_but_its_own_keys() {
        let mut window = Settings::default();
        window.remember("oHeader", "0");
        window.remember("units", "uKB");
        let mut page_copy = Settings::default();
        page_copy.set("oHeader", "1");
        page_copy.set("units", "uKB");
        page_copy.set("decimal", "1");
        page_copy.set("searchDrivesOn", "D:\\");
        page_copy.set("searchDrivesOff", "");
        let after = with_saved(&window, &page_copy, &["decimal", "searchDrivesOn"]);
        assert_eq!(after.get("oHeader"), Some("0"), "a key the Save did not write is the window's");
        assert_eq!((after.get("decimal"), after.get("searchDrivesOn"), after.get("searchDrivesOff")), (Some("1"), Some("D:\\"), Some("")));
        // a key the save removed (Map animations back to Follow Windows) goes
        window.remember("animate", "1");
        assert_eq!(with_saved(&window, &page_copy, &["animate"]).get("animate"), None);
        assert!(!after.has_pending() && !with_saved(&window, &page_copy, &["animate"]).has_pending(), "the window's copy stages nothing");
    }

    #[test]
    fn the_limits_are_taken_from_the_settings() {
        use sprawl_advisor::tuning::{get, set, LATER_DAYS};
        let before = get(&LATER_DAYS);
        let mut s = Settings::default();
        s.set("tuneLaterDays", "45");
        apply_tuning(&s);
        assert_eq!(get(&LATER_DAYS), 45);
        set(&LATER_DAYS, before);
    }

    #[test]
    fn a_picture_can_show_a_long_program_folder_list() {
        let (id, s, _) = picture_section("scanning+folders");
        assert_eq!(id, "scanning");
        assert_eq!(s.get("programFolders").map(|v| v.split(';').count()), Some(9));
        assert_eq!(picture_section("treemap").0, "map");
        let (id, _, env) = picture_section("search+drives");
        assert_eq!((id, env.drives.len()), ("search", 10));
    }

    /// "Open browser backup folder": no folder yet is said in 1.0.16's words, Explorer not
    /// starting is said, and a folder Explorer took says nothing.
    #[test]
    fn the_browser_backup_folder_says_why_it_did_not_open() {
        let never = |_: &std::path::Path| -> std::io::Result<()> { panic!("no folder: Explorer is not started") };
        assert_eq!(browser_backups_said(Err(sprawl_shell::reg_backups::NO_FOLDER_YET), never).as_deref(), Some("That folder does not exist yet."));
        let dir = PathBuf::from(r"C:\Fixture\Local\Sprawl\backups\privacy");
        let mut opened = None;
        assert_eq!(browser_backups_said(Ok(dir.clone()), |d| {
            opened = Some(d.to_path_buf());
            Ok(())
        }), None);
        assert_eq!(opened, Some(dir.clone()));
        let failed = browser_backups_said(Ok(dir), |_| Err(std::io::Error::other("no explorer.exe")));
        assert_eq!(failed.as_deref(), Some("Couldn't open Explorer: no explorer.exe"));
    }

    #[test]
    fn the_pick_of_light_or_dark_is_read_from_the_settings() {
        let mut s = Settings::default();
        assert_eq!(saved_mode(&s), 0);
        s.set("theme", "2");
        assert_eq!(saved_mode(&s), 2);
        s.set("theme", "9");
        assert_eq!(saved_mode(&s), 0);
        assert!(dark_in(0, true) && !dark_in(0, false) && !dark_in(1, true) && dark_in(2, false));
    }
}
