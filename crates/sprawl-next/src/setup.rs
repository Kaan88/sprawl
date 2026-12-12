//! The first-run setup and the offer a successful scan can show before setup has been offered.

use mdshared_ui::controls::button::{self, Kind};
use mdshared_ui::gfx::{rgb, Face, Painter, Rect, Wrap};
use mdshared_ui::host::{Button, Cx, Event};
use mdshared_ui::keys::KeyName;
use mdshared_ui::press::Armed;
use mdshared_ui::settings::{Outcome, Row, Slot as ControlSlot, Value};
use sprawl_shell::prefs::WIZARD;
use sprawl_shell::wizard_logic;

use crate::page::{Page, View};
use crate::settings_data::{Draft, Env, SaveAttempt, WriteError, WIZARD_DONE, WIZARD_PROVIDER};
use crate::settings_rows::{self, Built, Slot};
use crate::{settings_host, view_of, Msg, Next, Settings};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Back,
    Next,
    Skip,
}

#[derive(Default)]
struct Buttons {
    hits: Vec<(Rect, Action)>,
    hover: Option<Action>,
    focus: Option<Action>,
    armed: Armed<Action>,
}

impl Buttons {
    fn pointer(&mut self, event: &Event) -> (bool, Option<Action>) {
        let hit = |x, y| self.hits.iter().find(|(rect, _)| rect.contains(x, y)).map(|(_, action)| *action);
        match *event {
            Event::PointerMove { x, y } => self.hover = hit(x, y),
            Event::PointerLeave => self.hover = None,
            Event::Press { x, y, button: Button::Left, .. } => {
                self.focus = None;
                if let Some(hit) = hit(x, y) {
                    self.armed.press(hit);
                    return (true, None);
                }
            }
            Event::Release { x, y, button: Button::Left } if self.armed.held().is_some() => {
                return (true, self.armed.release(hit(x, y).as_ref()));
            }
            _ => {}
        }
        (false, None)
    }

    fn paint(&mut self, p: &mut Painter, page: &Page, at: Rect, labels: &[(Action, &str)], enabled: bool) {
        self.hits.clear();
        let mut x = at.right();
        for &(action, label) in labels.iter().rev() {
            let kind = if action == Action::Next { Kind::Primary } else { Kind::Secondary };
            let width = button::width(p, label, kind);
            x -= width;
            let rect = Rect::new(x, at.y, width, at.h);
            button::draw(p, &page.pal, rect, label, kind, button::Look {
                disabled: !enabled,
                hovered: self.hover == Some(action),
                pressed: self.hover == Some(action) && self.armed.held() == Some(&action),
                focused: self.focus == Some(action),
                high_contrast: page.high_contrast,
                ..button::Look::default()
            });
            if enabled {
                self.hits.push((rect, action));
            }
            x -= 8.0;
        }
        self.hits.reverse();
    }

    fn tab(&mut self, backwards: bool) -> bool {
        let mut hits = self.hits.iter().map(|(_, action)| *action).collect::<Vec<_>>();
        if backwards {
            hits.reverse();
        }
        self.focus = match self.focus {
            Some(action) => hits.iter().position(|&a| a == action).and_then(|i| hits.get(i + 1)).copied(),
            None => hits.first().copied(),
        };
        self.focus.is_some()
    }

    fn cancel(&mut self) {
        self.armed.cancel();
        self.hover = None;
    }
}

pub(crate) struct Wizard {
    draft: Draft,
    step: usize,
    drive_page: usize,
    rows: Built,
    buttons: Buttons,
    note: Option<String>,
    /// If the settings writer is still busy, only its reply may finish this attempt.
    saving: Option<Completion>,
}

#[derive(Clone, Copy)]
struct Completion {
    from_offer: bool,
    explorer: Option<bool>,
}

impl Wizard {
    fn new(draft: Draft) -> Self {
        let rows = settings_rows::build_setup(&draft, 0, 0);
        Self { draft, step: 0, drive_page: 0, rows, buttons: Buttons::default(), note: None, saving: None }
    }

    pub(crate) fn set_drives(&mut self, drives: Vec<(String, String)>) {
        self.draft.set_drives(drives);
        if WIZARD[self.step].3.contains(&"searchDrivesOn") {
            let (_, pages) = wizard_logic::page_range(self.draft.env.drives.len(), self.drive_page);
            self.drive_page = self.drive_page.min(pages - 1);
            self.rebuild();
        }
    }

    fn rebuild(&mut self) {
        self.rows = settings_rows::build_setup(&self.draft, self.step, self.drive_page);
    }

    fn navigate(&mut self, action: Action) -> bool {
        let step = match action {
            Action::Back => self.step.saturating_sub(1),
            Action::Next if self.step + 1 < WIZARD.len() => self.step + 1,
            _ => return false,
        };
        self.step = step;
        self.drive_page = 0;
        self.buttons = Buttons::default();
        self.note = None;
        self.rebuild();
        true
    }

    fn change(&mut self, id: u32, value: Value) {
        let slot = self.rows.slots[id as usize - 1].clone();
        self.note = None;
        let text = match &value {
            Value::Bool(on) => if *on { "1" } else { "0" }.into(),
            Value::Choice(index) => index.to_string(),
            Value::Number(n) => n.to_string(),
            Value::Text(s) => s.clone(),
        };
        if let Slot::Pref(key) = slot {
            self.draft.set(key, text);
            if key == WIZARD_PROVIDER {
                self.rebuild();
                if let Some(id) = self.rows.id_of(key) {
                    self.rows.form.focus_row(id);
                }
            }
        } else if let Value::Bool(on) = value {
            if let Some((key, next)) = settings_rows::list_after(&self.draft, &slot, on) {
                self.draft.set(key, next);
            }
        }
        self.rows.refresh(&self.draft, false);
    }

    fn event(&mut self, event: &Event, mods: mdshared_ui::keys::Mods, pointer: (f32, f32)) -> Option<Action> {
        if self.saving.is_some() {
            return None;
        }
        let form = &mut self.rows.form;
        if !form.popup_open() {
            let (used, action) = self.buttons.pointer(event);
            if used {
                return action;
            }
        }
        let out = match event {
            Event::Key(key) => {
                let name = key.name.as_ref()?;
                let backwards = key.mods.shift;
                if name == &KeyName::Tab && self.buttons.focus.is_some() {
                    if !self.buttons.tab(backwards) {
                        let ids = form.rows().iter().filter_map(Row::id).collect::<Vec<_>>();
                        let mut order = ids.into_iter();
                        let moved = if backwards { order.rev().any(|id| form.focus_row(id)) } else { order.any(|id| form.focus_row(id)) };
                        if !moved {
                            self.buttons.tab(backwards);
                        }
                    }
                    return None;
                }
                if self.buttons.focus.is_some() && matches!(name, KeyName::Enter | KeyName::Space) {
                    return (!key.repeat).then_some(self.buttons.focus).flatten();
                }
                let out = form.key_with_repeat(name, key.mods, None, key.repeat);
                if out == Outcome::Unused || self.rows.slots.iter().all(|s| *s == Slot::Plain) {
                    match name {
                        KeyName::Escape if !key.repeat => return Some(Action::Skip),
                        KeyName::Enter if !key.repeat => return Some(Action::Next),
                        KeyName::Tab => { self.buttons.tab(backwards); }
                        _ => {}
                    }
                }
                out
            }
            Event::PointerMove { x, y } => form.pointer(*x, *y),
            Event::PointerLeave => form.pointer(-1.0, -1.0),
            Event::Press { x, y, button: Button::Left, clicks } => form.press(*x, *y, mods, (*clicks).min(3) as u8),
            Event::Release { x, y, button: Button::Left } => form.release(*x, *y),
            Event::Wheel { dy, .. } => { form.wheel(pointer.0, pointer.1, -*dy); Outcome::None }
            _ => Outcome::None,
        };
        match out {
            Outcome::Changed { id, value } => self.change(id, value),
            Outcome::Action(id) if matches!(self.rows.slots[id as usize - 1], Slot::Pages("searchDrivesOn")) => {
                let previous = self.rows.form.take_control_press().is_some_and(|press| press.slot == ControlSlot::Pill);
                let (_, pages) = wizard_logic::page_range(self.draft.env.drives.len(), self.drive_page);
                self.drive_page = if previous { self.drive_page.saturating_sub(1) } else { (self.drive_page + 1).min(pages - 1) };
                self.rebuild();
                if let Some(id) = self.rows.slots.iter().position(|s| matches!(s, Slot::Pages(_))) {
                    self.rows.form.focus_row(id as u32 + 1);
                }
            }
            _ => {}
        }
        None
    }

    pub(crate) fn paint(&mut self, p: &mut Painter, page: &Page, view: &View) {
        let window = Rect::new(0.0, 0.0, view.w, view.h);
        let w = window.w.min(724.0) - 32.0;
        let h = (window.h - 48.0).min(610.0);
        let card = Rect::new(window.cx() - w / 2.0, window.cy() - h / 2.0, w, h);
        p.fill_a_over_chrome(window, rgb(if page.dark { 0x000000 } else { 0x18263C }), 0.48);
        p.shadow(card, 10.0, page.dark);
        p.frame(card, 10.0, page.pal.popup, page.pal.line);
        let inner = card.inset(20.0);
        let title = format!("Step {} of {}", self.step + 1, WIZARD.len());
        p.text(Face::Semibold, 13.0, inner.x, inner.y + 8.0, &title, page.pal.text, inner.w);
        let mut top = inner.y + 25.0;
        if let Some(note) = &self.note {
            top += p.paragraph_wrapped(Face::Ui, 13.0, inner.x, top, inner.w, note, page.pal.text, Wrap::Anywhere) + 8.0;
        }
        let footer = Rect::new(inner.x, inner.bottom() - 28.0, inner.w, 30.0);
        let body = Rect::new(inner.x, top, inner.w, (footer.y - top - 10.0).max(1.0));
        let next = wizard_logic::step_action(self.step, WIZARD.len());
        let mut labels = vec![(Action::Skip, "Skip setup")];
        if wizard_logic::step_back_enabled(self.step) {
            labels.push((Action::Back, "Back"));
        }
        labels.push((Action::Next, next));
        self.buttons.paint(p, page, footer, &labels, self.saving.is_none());
        self.rows.form.draw(p, &page.pal, body, view.caret_on && self.buttons.focus.is_none());
    }

    pub(crate) fn cancel_press(&mut self) {
        self.buttons.cancel();
        if let Outcome::Changed { id, value } = self.rows.form.cancel() {
            self.change(id, value);
        }
    }
}

#[derive(Default)]
pub(crate) struct Offer {
    buttons: Buttons,
    tabbed: bool,
}

impl Offer {
    pub(crate) fn paint(&mut self, p: &mut Painter, page: &Page, view: &View) {
        let card = Rect::new(view.w - 393.0, view.h - 171.0, 372.0, 128.0);
        p.shadow(card, 8.0, page.dark);
        p.frame(card, 8.0, page.pal.popup, page.pal.line);
        let inner = card.inset(14.0);
        p.text(Face::Semibold, 14.0, inner.x, inner.y + 9.0, "Set up Sprawl?", page.pal.text, inner.w);
        p.paragraph_wrapped(Face::Ui, 13.0, inner.x, inner.y + 24.0, inner.w,
            "Set up AI, faster scans as administrator, and scan history. All are optional.", page.pal.muted, Wrap::Anywhere);
        let footer = Rect::new(inner.x, inner.bottom() - 27.0, inner.w, 28.0);
        self.buttons.paint(p, page, footer, &[(Action::Skip, "Not now"), (Action::Next, "Set up")], true);
    }

    pub(crate) fn cancel_press(&mut self) {
        self.buttons.cancel();
    }
}

impl Next {
    pub(crate) fn setup_done(&self) -> bool {
        self.page.settings.bool(WIZARD_DONE) == Some(true)
    }

    fn setup_available(&self) -> bool {
        self.profile && self.saves && !self.time && self.bench.is_none()
    }

    fn can_offer_setup(&self) -> bool {
        self.setup_available() && !self.setup_done() && !self.setup_offered
    }

    pub(crate) fn setup_after_scan(&mut self) {
        if self.can_offer_setup() {
            self.setup_offered = true;
            self.setup_offer = Some(Offer::default());
        }
    }

    pub(crate) fn setup_on_first_frame(&mut self) -> bool {
        self.can_offer_setup() && self.open_setup()
    }

    pub(crate) fn open_setup(&mut self) -> bool {
        if !self.setup_available() || self.setup_wizard.is_some() || self.settings_open.is_some() || self.settings_refused().is_some() {
            return false;
        }
        let env = Env {
            drives: settings_host::fixed(&self.page),
            menu: self.explorer_menu,
            explorer: (self.explorer_menu.installed)(),
            ai: sprawl_advisor::config::AiConfig::load_checked().unwrap_or_default(),
            community: sprawl_advisor::memory::Memory::load_app().ok().map(|memory| !memory.community_off),
            ..Env::default()
        };
        self.begin_setup(env);
        true
    }

    fn begin_setup(&mut self, env: Env) {
        self.let_go_presses();
        self.page.strip.close();
        self.page.col_menu = None;
        self.page.row_menu = None;
        self.page.header.drive.close();
        self.setup_offered = true;
        self.setup_offer = None;
        let mut draft = Draft::for_setup(self.page.settings.clone(), env, settings_host::store_for(self.saves));
        draft.writer = self.draft_writer();
        self.setup_wizard = Some(Box::new(Wizard::new(draft)));
    }

    pub(crate) fn setup_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        if let Some(wizard) = &mut self.setup_wizard {
            match event {
                Event::CloseRequested if wizard.saving.is_some() => return true,
                Event::CloseRequested => self.close_window(cx),
                Event::Theme { .. } | Event::Contrast(_) | Event::Resize { .. } => return false,
                _ => {
                    if let Some(action) = wizard.event(event, self.mods, self.pointer) {
                        if !wizard.navigate(action) {
                            self.commit_setup(&view_of(cx), action == Action::Next, false);
                        }
                    }
                    cx.request_redraw_all();
                }
            }
            return true;
        }
        if self.popup_open() || self.settings_open.is_some() || self.settings_refused().is_some() {
            return false;
        }
        let Some(offer) = &mut self.setup_offer else { return false };
        let hovered = offer.buttons.hover;
        let (used, action) = match event {
            Event::Key(key) if key.name == Some(KeyName::Tab) && !key.repeat && (!offer.tabbed || offer.buttons.focus.is_some()) => {
                offer.tabbed = true;
                let _ = offer.buttons.tab(key.mods.shift);
                (true, None)
            }
            Event::Key(key) if offer.buttons.focus.is_some() && !key.repeat && matches!(key.name, Some(KeyName::Enter | KeyName::Space | KeyName::Escape)) => {
                (true, if key.name == Some(KeyName::Escape) { Some(Action::Skip) } else { offer.buttons.focus })
            }
            _ => offer.buttons.pointer(event),
        };
        if used || hovered != offer.buttons.hover {
            cx.request_redraw_all();
        }
        match action {
            Some(Action::Next) => { self.open_setup(); }
            Some(Action::Skip) => {
                self.begin_setup(Env::default());
                self.commit_setup(&view_of(cx), false, true);
            }
            _ => {}
        }
        used
    }

    fn commit_setup(&mut self, view: &View, finish: bool, from_offer: bool) {
        let Some(wizard) = &mut self.setup_wizard else { return };
        let completion = Completion { from_offer, explorer: finish.then(|| wizard.draft.explorer_change()).flatten() };
        match wizard.draft.save_setup(finish) {
            Ok(keys) => {
                let settings = wizard.draft.settings.clone();
                let sequence = wizard.draft.save_sequence();
                self.setup_saved(view, &settings, &keys, sequence, completion);
            }
            Err(WriteError::Waiting(_)) => {
                wizard.saving = Some(completion);
                wizard.note = Some("Sprawl is still saving your settings.".into());
            }
            Err(WriteError::Failed(why)) => wizard.note = Some(why),
        }
    }

    fn setup_saved(&mut self, view: &View, settings: &Settings, keys: &[&'static str], sequence: u64, completion: Completion) {
        let wizard = self.setup_wizard.take().expect("setup save has a draft");
        self.settings_applied.extend(keys.iter().map(|&key| (key, sequence)));
        if keys.contains(&"searchDrivesOn") {
            self.scope_applied = self.scope_revision();
        }
        self.apply_saved_settings(view, settings, keys);
        if completion.explorer.is_some() {
            self.page.set_explorer_menu(wizard.draft.env.explorer);
        }
        if !wizard.draft.unapplied.is_empty() {
            self.page.said = Some(wizard.draft.unapplied.join(". "));
        } else if completion.from_offer {
            self.page.said = Some("You can set things up any time under Options > Setup Wizard.".into());
        }
    }

    pub(crate) fn late_setup_saved(&mut self, view: &View, attempt: &SaveAttempt, written: &Settings, scope: Option<u64>) -> bool {
        if !attempt.keys().any(|key| key == WIZARD_DONE) {
            return false;
        }
        if let Some((wizard, completion)) = self.setup_wizard.as_mut().and_then(|wizard| wizard.saving.take().map(|completion| (wizard, completion))) {
            if let Some(want) = completion.explorer {
                wizard.draft.apply_explorer(want);
            }
            let keys: Vec<_> = attempt.keys().filter(|&key| {
                (key != "searchDrivesOn" || scope.is_some() && self.scope_revision() == scope)
                    && self.settings_applied.get(key).is_none_or(|&sequence| sequence < attempt.sequence)
            }).collect();
            self.setup_saved(view, written, &keys, attempt.sequence, completion);
        }
        true
    }

    pub(crate) fn late_setup_failed(&mut self, attempt: &SaveAttempt, why: &str) -> bool {
        if !attempt.keys().any(|key| key == WIZARD_DONE) {
            return false;
        }
        if let Some(wizard) = &mut self.setup_wizard {
            wizard.draft.save_finished(attempt);
            wizard.saving = None;
            wizard.note = Some(why.into());
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_data::{menu_fake, Store};
    use crate::{menus::Cmd, Marks, SettingsWriter};
    use mdshared_ui::host::KeyPress;
    use mdshared_ui::keys::Mods;
    use std::path::Path;

    const VIEW: View = View { w: 900.0, h: 560.0, active: true, maximized: false, caret_on: false, bar_active: false };

    fn window(settings: Settings) -> Next {
        let mut window = Next::new(Page::new(true, false, &settings, false), None, Vec::new(), false, None, Marks::default());
        window.writer = Some(SettingsWriter::spawn(|_, _| panic!("test attempted to use the profile writer"), |_| {}));
        window
    }

    fn fixture<'a>(window: &'a mut Next, file: &Path) -> &'a mut Wizard {
        menu_fake::reset(false, true);
        let env = Env { menu: menu_fake::IO, community: Some(false), drives: vec![(r"D:\".into(), "Data".into())], ..Env::default() };
        window.begin_setup(env);
        let wizard = window.setup_wizard.as_deref_mut().unwrap();
        wizard.draft.writer = None;
        wizard.draft.store = Store::File(file.into());
        wizard
    }

    fn temp() -> sprawl_core::local::OwnedDir {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-setup").unwrap();
        std::fs::create_dir(dir.path().join("Sprawl")).unwrap();
        dir
    }

    fn key(name: KeyName) -> Event {
        Event::Key(KeyPress { name: Some(name), mods: Mods::default(), repeat: false, text: None })
    }

    fn paint(wizard: &mut Wizard, page: &Page) {
        let mut bitmap = mdshared_text::Bitmap::new(VIEW.w as u32, VIEW.h as u32);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut painter = Painter::new(&mut bitmap, &mut gfx, 1.0);
        wizard.paint(&mut painter, page, &VIEW);
    }

    #[test]
    fn first_start_opens_once_and_the_legacy_flag_only_allows_manual_reopening() {
        let mut fresh = window(Settings::default());
        assert!(fresh.setup_on_first_frame());
        assert_eq!(fresh.setup_wizard.as_ref().unwrap().step, 0);
        assert!(!fresh.setup_on_first_frame());
        fresh.setup_after_scan();
        assert!(fresh.setup_offer.is_none());

        let mut old = Settings::default();
        old.remember(WIZARD_DONE, "1");
        let mut upgraded = window(old);
        assert!(upgraded.setup_done());
        assert!(!upgraded.setup_on_first_frame());
        upgraded.setup_after_scan();
        assert!(upgraded.setup_offer.is_none());
        upgraded.page.strip.open_menu(1);
        upgraded.page.strip.key(&KeyName::End, Mods::default());
        assert!(matches!(upgraded.page.strip.key(&KeyName::Enter, Mods::default()), mdshared_ui::menu_strip::Outcome::Chosen(Cmd::SetupWizard)));
        assert!(upgraded.open_setup());
        assert!(upgraded.setup_done());
    }

    #[test]
    fn a_successful_scan_can_offer_setup_once_and_not_now_remembers() {
        let dir = temp();
        let path = dir.path().join("Sprawl/settings.ini");
        let mut window = window(Settings::default());
        window.setup_after_scan();
        assert!(window.setup_offer.is_some());
        assert!(!window.setup_on_first_frame());
        window.setup_after_scan();
        assert!(window.setup_offer.is_some());
        fixture(&mut window, &path);
        window.commit_setup(&VIEW, false, true);
        assert!(window.setup_done() && window.setup_offer.is_none() && window.setup_wizard.is_none());
        assert!(window.page.said.as_deref().unwrap().contains("Options > Setup Wizard"));
        assert_eq!(Settings::load_from(&path).bool(WIZARD_DONE), Some(true));
        window.setup_after_scan();
        assert!(window.setup_offer.is_none());
    }

    #[test]
    fn only_a_published_successful_scan_offers_setup() {
        use crate::{Job, Progress, ScanAnswer};
        use std::time::Instant;
        let dir = temp();
        let mut window = window(Settings::default());
        for (cancelled, failed) in [(true, false), (false, true), (false, false)] {
            window.scan_gen += 1;
            let progress = Progress::new();
            let result = if failed {
                Err(std::io::Error::other("fixture scan failed"))
            } else {
                sprawl_core::walk::inventory(dir.path(), &progress)
            };
            if cancelled {
                progress.cancel();
            }
            window.page.header.job = Some(Job { subject: dir.path().into(), progress, started: Instant::now() });
            window.scanned(window.scan_gen, ScanAnswer {
                root: None, volume: None, combined_volumes: Vec::new(), confirmed: Default::default(), observed: Instant::now(), result,
            }, &mut |_| {});
            assert_eq!(window.setup_offer.is_some(), !cancelled && !failed);
        }
    }

    #[test]
    fn timed_or_sealed_runs_do_not_offer_setup() {
        let mut window = window(Settings::default());
        window.time = true;
        assert!(!window.setup_on_first_frame());
        assert!(!window.open_setup());
        window.time = false;
        window.saves = false;
        window.setup_after_scan();
        assert!(window.setup_offer.is_none());
        assert!(!window.open_setup());
    }

    #[test]
    fn all_seven_steps_render_at_minimum_size_and_back_keeps_the_draft() {
        let dir = temp();
        let path = dir.path().join("Sprawl/settings.ini");
        let mut window = window(Settings::default());
        fixture(&mut window, &path);
        let wizard = window.setup_wizard.as_deref_mut().unwrap();
        let mut titles = Vec::new();
        for (step, (title, _, _, keys)) in WIZARD.iter().enumerate() {
            assert_eq!(wizard.step, step);
            paint(wizard, &window.page);
            titles.push(*title);
            for &key in keys.iter().filter(|&&k| k != "aiWebLookup") {
                assert!(wizard.rows.id_of(key).is_some(), "{key} on {title}");
            }
            let rect = wizard.buttons.hits.iter().find(|(_, action)| *action == Action::Next).unwrap().0;
            let (x, y) = (rect.cx(), rect.cy());
            assert_eq!(wizard.event(&Event::Press { x, y, button: Button::Left, clicks: 1 }, Mods::default(), (x, y)), None);
            assert_eq!(wizard.event(&Event::Release { x, y, button: Button::Left }, Mods::default(), (x, y)), Some(Action::Next));
            if *title == "Network" {
                let updates = wizard.rows.id_of("oUpdates").unwrap();
                wizard.change(updates, Value::Bool(false));
                assert!(wizard.navigate(Action::Back) && wizard.navigate(Action::Next));
                assert_eq!(wizard.rows.form.value(updates), Some(Value::Bool(false)));
            }
            assert_eq!(wizard.navigate(Action::Next), step < 6);
        }
        assert_eq!(titles, ["Welcome", "AI", "Network", "Scanning and search", "History", "Cleaning", "Look"]);
        assert!(!path.exists() && menu_fake::calls().is_empty());
        assert_eq!(wizard.event(&key(KeyName::Escape), Mods::default(), (0.0, 0.0)), Some(Action::Skip));
    }

    #[test]
    fn offline_and_alert_dependencies_follow_the_draft() {
        let mut wizard = Wizard::new(Draft::for_setup(Settings::default(), Env::default(), Store::Never));
        wizard.navigate(Action::Next);
        assert!(wizard.rows.id_of("aiWebLookup").is_none());
        wizard.change(wizard.rows.id_of(WIZARD_PROVIDER).unwrap(), Value::Choice(1));
        assert!(wizard.rows.id_of("aiWebLookup").is_some());
        wizard.navigate(Action::Next);
        wizard.change(wizard.rows.id_of("offline").unwrap(), Value::Bool(true));
        for key in ["oUpdates", "communityFetch"] {
            assert_eq!(wizard.rows.form.disabled_reason(wizard.rows.id_of(key).unwrap()), Some("Work offline is on"));
        }
        wizard.navigate(Action::Back);
        assert_eq!(wizard.rows.form.disabled_reason(wizard.rows.id_of("aiWebLookup").unwrap()), Some("Work offline is on"));
        while wizard.step < 4 { wizard.navigate(Action::Next); }
        let daily = wizard.rows.id_of("alertDailyScan").unwrap();
        assert!(wizard.rows.form.disabled_reason(daily).is_some());
        for key in ["alertGrowth", "snapshots"] {
            wizard.change(wizard.rows.id_of(key).unwrap(), Value::Bool(true));
        }
        assert!(wizard.rows.form.disabled_reason(daily).is_none());
    }

    #[test]
    fn finish_saves_the_choices_and_applies_explorer_through_the_reviewed_seam() {
        let dir = temp();
        let path = dir.path().join("Sprawl/settings.ini");
        std::fs::write(&path, "otherWindow=keep\r\n").unwrap();
        let mut window = window(Settings::default());
        let wizard = fixture(&mut window, &path);
        wizard.draft.set(WIZARD_PROVIDER, "1");
        for key in ["aiWebLookup", "communityFetch", "offline", "oAlwaysAdmin", "oExplorer", "snapshots", "alertLow", "alertGrowth", "alertDailyScan", "privacyCleaners"] {
            wizard.draft.set(key, "1");
        }
        wizard.draft.set("oUpdates", "0");
        wizard.draft.set("searchDrivesOn", "D:\\");
        wizard.draft.set("searchHistory", "0");
        wizard.draft.set("snapshot_cap_mb", "2");
        wizard.draft.set("alertFreeGb", "2");
        wizard.draft.set("alertGrowGb", "2");
        wizard.draft.set("recycleOwn", "0");
        wizard.draft.set("palette", "2");
        wizard.draft.set("animate", "2");
        assert!(menu_fake::calls().is_empty() && !window.setup_done());
        window.commit_setup(&VIEW, true, false);
        let saved = Settings::load_from(&path);
        assert!(window.setup_done() && window.setup_wizard.is_none());
        assert_eq!(saved.get(WIZARD_PROVIDER), Some("anthropic"));
        for key in ["aiWebLookup", "communityFetch", "offline", "oAlwaysAdmin", "snapshots", "alertLow", "alertGrowth", "alertDailyScan", "privacyCleaners", WIZARD_DONE] {
            assert_eq!(saved.bool(key), Some(true), "{key}");
        }
        for key in ["oUpdates", "searchHistory", "recycleOwn", "animate"] {
            assert_eq!(saved.bool(key), Some(false), "{key}");
        }
        for key in ["alertFreeGb", "alertGrowGb", "palette"] {
            assert_eq!(saved.get(key), Some("2"), "{key}");
        }
        assert_eq!(saved.get("searchDrivesOn"), Some("D:\\"));
        assert_eq!(saved.num("snapshot_cap_mb"), Some(f64::from(sprawl_shell::prefs::CAPS_MB[2])));
        assert_eq!(saved.get("otherWindow"), Some("keep"));
        assert_eq!(saved.get("oExplorer"), None);
        assert_eq!(menu_fake::calls(), ["set true", "installed"]);
        assert!(window.page.explorer_menu && window.page.settings.offline());
    }

    #[test]
    fn skip_discards_every_choice_and_only_saves_completion() {
        let dir = temp();
        let path = dir.path().join("Sprawl/settings.ini");
        let mut window = window(Settings::default());
        let wizard = fixture(&mut window, &path);
        for key in ["oExplorer", "oAlwaysAdmin", "offline", "alertLow", "communityFetch"] {
            wizard.draft.set(key, "1");
        }
        wizard.draft.set(WIZARD_PROVIDER, "1");
        wizard.draft.set("searchHistory", "0");
        window.commit_setup(&VIEW, false, false);
        let saved = Settings::load_from(&path);
        assert!(window.setup_done() && window.setup_wizard.is_none());
        for key in ["oExplorer", "oAlwaysAdmin", "offline", "alertLow", "communityFetch", "searchHistory", WIZARD_PROVIDER] {
            assert_eq!(saved.get(key), None, "{key}");
        }
        assert!(menu_fake::calls().is_empty());
    }

    #[test]
    fn failed_file_write_retains_the_draft_and_explorer_refusal_reports_the_actual_state() {
        let dir = temp();
        let path = dir.path().join("Sprawl/settings.ini");
        let mut window = window(Settings::default());
        let wizard = fixture(&mut window, &path);
        wizard.draft.set("oExplorer", "1");
        wizard.draft.writer = Some(Box::new(|_, _| Err(WriteError::Failed("Settings file is busy.".into()))));
        window.commit_setup(&VIEW, true, false);
        let wizard = window.setup_wizard.as_deref_mut().unwrap();
        assert_eq!(wizard.note.as_deref(), Some("Settings file is busy."));
        assert!(wizard.draft.on("oExplorer") && menu_fake::calls().is_empty() && !path.exists());
        wizard.draft.writer = None;
        menu_fake::works(false);
        window.commit_setup(&VIEW, true, false);
        assert!(window.setup_done() && !window.page.explorer_menu);
        assert!(window.page.said.as_deref().unwrap().contains("Explorer"));
        assert_eq!(menu_fake::calls(), ["set true", "installed"]);
    }

    #[test]
    fn a_late_write_applies_explorer_only_after_the_success_reply() {
        let dir = temp();
        let path = dir.path().join("Sprawl/settings.ini");
        let mut window = window(Settings::default());
        let wizard = fixture(&mut window, &path);
        wizard.draft.set("oExplorer", "1");
        let (tx, rx) = std::sync::mpsc::channel();
        wizard.draft.writer = Some(Box::new(move |settings, attempt| {
            tx.send((settings, attempt)).unwrap();
            Err(WriteError::Waiting("Still saving.".into()))
        }));
        window.commit_setup(&VIEW, true, false);
        assert!(window.setup_wizard.as_ref().unwrap().saving.is_some());
        assert!(!window.setup_done() && menu_fake::calls().is_empty());
        let (mut settings, attempt) = rx.try_recv().unwrap();
        settings.save_to(&path).unwrap();
        assert!(window.late_setup_saved(&VIEW, &attempt, &settings, None));
        assert!(window.setup_done() && window.setup_wizard.is_none());
        assert_eq!(menu_fake::calls(), ["set true", "installed"]);
    }
}
