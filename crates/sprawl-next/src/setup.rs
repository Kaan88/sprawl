//! The first-run setup and the offer a successful scan can show before setup has been offered.

use crate::theme_style::DrawTheme;
use crate::theme_style::button::{self, Kind};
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
    Dismiss,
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
            button::draw_named(p, &page.pal, rect, label, kind, button::Look {
                disabled: !enabled,
                hovered: self.hover == Some(action),
                pressed: self.hover == Some(action) && self.armed.held() == Some(&action),
                focused: self.focus == Some(action),
                high_contrast: page.high_contrast,
                ..button::Look::default()
            }, crate::theme_style::hit_id(&action));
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
    save_failed: bool,
    loading: Option<u64>,
    /// If the settings writer is still busy, only its reply may finish this attempt.
    saving: Option<(u64, Completion)>,
}

#[derive(Clone, Copy)]
struct Completion {
    from_offer: bool,
    explorer: Option<bool>,
}

impl Wizard {
    fn new(draft: Draft) -> Self {
        let rows = settings_rows::build_setup(&draft, 0, 0);
        Self { draft, step: 0, drive_page: 0, rows, buttons: Buttons::default(), note: None, save_failed: false, loading: None, saving: None }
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

    pub(crate) fn refresh_explorer_menu(&mut self, state: crate::settings_data::MenuRead) {
        if self.draft.env.explorer_busy || self.draft.env.explorer_unavailable {
            self.draft.take_explorer_snapshot(state, true);
            self.rows.refresh(&self.draft, true);
        }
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

    fn save_failed(&mut self, why: String) {
        self.save_failed = true;
        self.note = Some(why);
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
                if let Some(action) = self.buttons.focus {
                    return match name {
                        KeyName::Enter | KeyName::Space if !key.repeat => Some(action),
                        KeyName::Escape if !key.repeat => Some(if self.save_failed { Action::Dismiss } else { Action::Skip }),
                        _ => None,
                    };
                }
                let out = form.key_with_repeat(name, key.mods, None, key.repeat);
                if out == Outcome::Unused || self.rows.slots.iter().all(|s| *s == Slot::Plain) {
                    match name {
                        KeyName::Escape if !key.repeat => return Some(if self.save_failed { Action::Dismiss } else { Action::Skip }),
                        KeyName::Enter if !key.repeat && self.loading.is_none() => return Some(Action::Next),
                        KeyName::Tab if self.buttons.tab(backwards) => {
                            if let Some(id) = form.focus_id() {
                                // Inline forms leave focus on their last row at a Tab boundary.
                                // Use the same inert-row focus reset as the Settings forms.
                                form.set_disabled(id, Some("Focus moved to the wizard buttons".into()));
                                form.set_disabled(id, None);
                            }
                        }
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
        let title_h = mdshared_ui::chrome::TITLE_H;
        let window = Rect::new(0.0, title_h, view.w, view.h - title_h);
        let w = window.w.min(724.0) - 32.0;
        let h = (window.h - 48.0).min(610.0);
        let card = Rect::new(window.cx() - w / 2.0, window.cy() - h / 2.0, w, h);
        crate::theme_style::input_layer(window);
        p.fill_a_over_chrome(window, rgb(if page.dark { 0x000000 } else { 0x18263C }), 0.48);
        p.shadow(card, 10.0, page.dark);
        p.theme_frame(card, 10.0, page.pal.popup, page.pal.line);
        let inner = card.inset(20.0);
        let title = format!("Step {} of {}", self.step + 1, WIZARD.len());
        p.theme_text(Face::Semibold, 13.0, inner.x, inner.y + 8.0, &title, page.pal.text, inner.w);
        let mut top = inner.y + 25.0;
        if let Some(note) = self.note.as_deref().or(self.loading.map(|_| "Reading your saved choices...")) {
            top += p.paragraph_wrapped(Face::Ui, 13.0, inner.x, top, inner.w, note, page.pal.text, Wrap::Anywhere) + 8.0;
        }
        let footer = Rect::new(inner.x, inner.bottom() - 28.0, inner.w, 30.0);
        let body = Rect::new(inner.x, top, inner.w, (footer.y - top - 10.0).max(1.0));
        let next = wizard_logic::step_action(self.step, WIZARD.len());
        let mut labels = vec![(Action::Skip, "Skip setup")];
        if self.save_failed {
            labels.insert(0, (Action::Dismiss, "Continue without saving"));
        }
        if wizard_logic::step_back_enabled(self.step) {
            labels.push((Action::Back, "Back"));
        }
        if self.loading.is_none() {
            labels.push((Action::Next, next));
        }
        self.buttons.paint(p, page, footer, &labels, self.saving.is_none());
        self.rows.draw_animated(p, &page.pal, body, view.caret_on && self.buttons.focus.is_none(), mdshared_ui::anim::Id::new("Setup form"));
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
    card: Rect,
    pressed: Option<Button>,
    saving: Option<u64>,
    note: Option<String>,
    save_failed: bool,
}

impl Offer {
    fn card_rect(&self, w: f32, h: f32) -> Rect {
        let height = if self.note.is_some() { 178.0 } else { 128.0 };
        Rect::new(w - 393.0, h - height - 43.0, 372.0, height)
    }

    pub(crate) fn paint_bounds(&self, w: f32, h: f32) -> Rect {
        let r = self.card_rect(w, h);
        // The toolkit popup shadow extends 14 px, shifted 3 px down.
        Rect::new(r.x - 14.0, r.y - 11.0, r.w + 28.0, r.h + 28.0)
    }

    pub(crate) fn paint(&mut self, p: &mut Painter, page: &Page, view: &View) {
        let card = self.card_rect(view.w, view.h);
        crate::theme_style::input_layer(card);
        self.card = card;
        p.shadow(card, 8.0, page.dark);
        p.theme_frame(card, 8.0, page.pal.popup, page.pal.line);
        let inner = card.inset(14.0);
        p.theme_text(Face::Semibold, 14.0, inner.x, inner.y + 9.0, "Set up Sprawl?", page.pal.text, inner.w);
        p.paragraph_wrapped(Face::Ui, 13.0, inner.x, inner.y + 24.0, inner.w,
            self.note.as_deref().unwrap_or("An AI to explain unknown folders, faster scans as administrator, and history to see what grows. All optional."), page.pal.muted, Wrap::Anywhere);
        let footer = Rect::new(inner.x, inner.bottom() - 27.0, inner.w, 28.0);
        let mut labels = vec![(Action::Skip, "Not now"), (Action::Next, "Set up")];
        if self.save_failed {
            labels.insert(0, (Action::Dismiss, "Continue without saving"));
        }
        self.buttons.paint(p, page, footer, &labels, self.saving.is_none());
    }

    pub(crate) fn cancel_press(&mut self) {
        self.buttons.cancel();
        self.pressed = None;
    }

    fn event(&mut self, event: &Event) -> (bool, Option<Action>) {
        match event {
            Event::Key(key) if self.saving.is_none() && !key.repeat && !key.mods.ctrl && !key.mods.alt => match key.name {
                Some(KeyName::Tab) => return (self.buttons.tab(key.mods.shift), None),
                Some(KeyName::Enter | KeyName::Space) if self.buttons.focus.is_some() => return (true, self.buttons.focus),
                Some(KeyName::Escape) if self.buttons.focus.is_some() => {
                    return (true, Some(if self.save_failed { Action::Dismiss } else { Action::Skip }));
                }
                _ => {}
            },
            Event::Press { x, y, button, .. } if self.card.contains(*x, *y) => {
                self.pressed = Some(*button);
                let _ = self.buttons.pointer(event);
                return (true, None);
            }
            Event::Release { button, .. } if self.pressed == Some(*button) => {
                self.pressed = None;
                let (_, action) = self.buttons.pointer(event);
                return (true, action.filter(|_| self.saving.is_none()));
            }
            _ => {}
        }
        self.buttons.pointer(event)
    }
}

pub(crate) struct ProfileChoices {
    ai: sprawl_advisor::config::AiConfig,
    community: Option<bool>,
}

impl ProfileChoices {
    fn read() -> Self {
        Self {
            ai: sprawl_advisor::config::AiConfig::load_checked().unwrap_or_default(),
            community: crate::settings_data::read_community_choice(),
        }
    }
}

impl Next {
    pub(crate) fn setup_done(&self) -> bool {
        self.page.settings.bool(WIZARD_DONE) == Some(true)
    }

    pub(crate) fn setup_save_pending(&self) -> bool {
        self.setup_wizard.as_ref().is_some_and(|wizard| wizard.saving.is_some())
            || self.setup_offer.as_ref().is_some_and(|offer| offer.saving.is_some())
    }

    pub(crate) fn hold_setup_close(&mut self) -> bool {
        if self.setup_save_pending() {
            self.setup_close_requested = true;
            return true;
        }
        false
    }

    pub(crate) fn take_setup_close(&mut self) -> bool {
        !self.setup_save_pending() && std::mem::take(&mut self.setup_close_requested)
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
        if !self.setup_available() || self.setup_save_pending() || self.setup_wizard.is_some() || self.settings_open.is_some() || self.settings_refused().is_some() {
            return false;
        }
        let explorer = self.read_explorer_menu();
        let env = Env {
            drives: settings_host::fixed(&self.page),
            menu: self.explorer_menu,
            explorer: explorer.value().unwrap_or(self.page.explorer_menu),
            explorer_busy: explorer == crate::settings_data::MenuRead::Busy,
            explorer_unavailable: explorer == crate::settings_data::MenuRead::Unavailable,
            alert_task: self.alert_task.clone(),
            ..Env::default()
        };
        self.begin_setup(env);
        self.read_setup_choices(ProfileChoices::read);
        true
    }

    fn read_setup_choices(&mut self, read: impl FnOnce() -> ProfileChoices + Send + 'static) {
        let Some(post) = self.post.clone() else { return };
        let Some(wizard) = &mut self.setup_wizard else { return };
        self.setup_read_id += 1;
        let id = self.setup_read_id;
        wizard.loading = Some(id);
        std::thread::spawn(move || post.send(Msg::SetupChoices(id, read())));
    }

    pub(crate) fn take_setup_choices(&mut self, id: u64, choices: ProfileChoices) {
        let Some(wizard) = self.setup_wizard.as_mut().filter(|wizard| wizard.loading == Some(id)) else { return };
        wizard.loading = None;
        wizard.draft.load_setup_choices(choices.ai, choices.community);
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
        if self.setup_wizard.is_some() {
            if self.modal_caption_event(cx, event) {
                return true;
            }
            let wizard = self.setup_wizard.as_mut().expect("wizard owns the modal input");
            match event {
                Event::CloseRequested => self.close_window(cx),
                Event::Theme { .. } | Event::Contrast(_) | Event::Resize { .. } => return false,
                _ => {
                    if let Some(action) = wizard.event(event, self.mods, self.pointer) {
                        self.setup_action(&view_of(cx), action, cx.now(), |due| cx.timer_at("search-reads", due));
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
        let focused = offer.buttons.focus;
        let (used, action) = offer.event(event);
        if used || hovered != offer.buttons.hover || focused != offer.buttons.focus {
            cx.request_redraw_all();
        }
        match action {
            Some(Action::Next) => { self.open_setup(); }
            Some(Action::Skip) => {
                let mut draft = Draft::for_setup(self.page.settings.clone(), Env::default(), settings_host::store_for(self.saves));
                draft.writer = self.draft_writer();
                self.skip_offer(&view_of(cx), draft);
            }
            Some(Action::Dismiss) => self.dismiss_setup(),
            _ => {}
        }
        used
    }

    fn setup_action(&mut self, view: &View, action: Action, now: std::time::Instant, arm: impl FnOnce(std::time::Instant)) {
        if action == Action::Dismiss {
            self.dismiss_setup();
        } else if self.setup_wizard.as_mut().is_some_and(|wizard| !wizard.navigate(action)) {
            self.commit_setup(view, action == Action::Next, false);
            if self.setup_wizard.is_none() {
                self.arm_search_reads(now, arm);
            }
        }
    }

    fn commit_setup(&mut self, view: &View, finish: bool, from_offer: bool) {
        if self.setup_save_pending() {
            return;
        }
        let Some(wizard) = &mut self.setup_wizard else { return };
        let completion = Completion { from_offer, explorer: finish.then(|| wizard.draft.explorer_change()).flatten() };
        match wizard.draft.save_setup(finish) {
            Ok(keys) => {
                let settings = wizard.draft.settings.clone();
                let sequence = wizard.draft.save_sequence();
                self.setup_saved(view, &settings, &keys, sequence, completion);
            }
            Err(WriteError::Waiting(_)) => {
                wizard.saving = Some((wizard.draft.save_sequence(), completion));
                wizard.note = Some("Sprawl is still saving your settings.".into());
            }
            Err(WriteError::Failed(why)) => wizard.save_failed(why),
        }
    }

    fn skip_offer(&mut self, view: &View, mut draft: Draft) {
        if self.setup_save_pending() {
            return;
        }
        match draft.save_setup(false) {
            Ok(keys) => self.setup_saved(view, &draft.settings, &keys, draft.save_sequence(), Completion { from_offer: true, explorer: None }),
            Err(WriteError::Waiting(_)) => {
                if let Some(offer) = &mut self.setup_offer {
                    offer.saving = Some(draft.save_sequence());
                    offer.note = Some("Sprawl is still saving your settings.".into());
                }
            }
            Err(WriteError::Failed(why)) => self.offer_save_failed(why),
        }
    }

    fn offer_save_failed(&mut self, why: String) {
        if let Some(offer) = &mut self.setup_offer {
            offer.save_failed = true;
            offer.saving = None;
            offer.note = Some(why);
        }
    }

    fn dismiss_setup(&mut self) {
        self.setup_wizard = None;
        self.setup_offer = None;
        self.page.said = Some(if self.setup_done() {
            "You can reopen Setup Wizard from Options."
        } else {
            "Setup will be offered the next time you start Sprawl."
        }.into());
    }

    fn setup_saved(&mut self, view: &View, settings: &Settings, keys: &[&'static str], sequence: u64, completion: Completion) {
        let wizard = self.setup_wizard.take();
        self.setup_offer = None;
        self.settings_applied.extend(keys.iter().map(|&key| (key, sequence)));
        if keys.contains(&"searchDrivesOn") {
            self.scope_applied = self.scope_revision();
        }
        self.apply_saved_settings(view, settings, keys);
        if let Some(wizard) = wizard.filter(|_| !completion.from_offer) {
            if completion.explorer.is_some() {
                self.page.set_explorer_menu(wizard.draft.env.explorer);
                self.explorer_menu_pending |= wizard.draft.env.explorer_busy;
            }
            let notes: Vec<_> = wizard.draft.unapplied.iter().map(String::as_str).chain(wizard.draft.alert_warning).collect();
            if !notes.is_empty() {
                let warning = notes.join(". ");
                if self.setup_close_requested {
                    self.setup_close_warning = Some(warning.clone());
                }
                self.page.said = Some(warning);
            }
        }
        if completion.from_offer {
            self.page.said = Some("You can set things up any time under Options > Setup Wizard.".into());
        }
    }

    pub(crate) fn late_setup_saved(&mut self, view: &View, attempt: &SaveAttempt, written: &Settings, scope: Option<u64>) -> bool {
        if !attempt.keys().any(|key| key == WIZARD_DONE) {
            return false;
        }
        if self.setup_offer.as_ref().is_some_and(|offer| offer.saving == Some(attempt.sequence)) {
            self.setup_saved(view, written, &[WIZARD_DONE], attempt.sequence, Completion { from_offer: true, explorer: None });
            return true;
        }
        if let Some(wizard) = self.setup_wizard.as_mut().filter(|wizard| wizard.saving.is_some_and(|(sequence, _)| sequence == attempt.sequence)) {
            let (_, completion) = wizard.saving.take().expect("matching wizard save");
            wizard.draft.alert_warning = attempt.alert_warning;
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
        if let Some(wizard) = self.setup_wizard.as_mut().filter(|wizard| wizard.saving.is_some_and(|(sequence, _)| sequence == attempt.sequence)) {
            wizard.draft.save_finished(attempt);
            wizard.saving = None;
            wizard.save_failed(why.into());
        } else if self.setup_offer.as_ref().is_some_and(|offer| offer.saving == Some(attempt.sequence)) {
            self.offer_save_failed(why.into());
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
    fn setup_offer_and_wizard_confirmations_paint_instantly() {
        use crate::theme_style::tests::assert_instant_card;

        let next = window(Settings::default());
        assert_instant_card("setup-offer-first", (900, 560), |p, _| {
            let mut offer = Offer::default();
            offer.paint(p, &next.page, &VIEW);
            assert!(offer.buttons.hits.iter().any(|(_, action)| *action == Action::Next));
            (offer.card, offer.buttons.hits)
        });
        for (name, step) in [("setup-wizard-first", 0), ("setup-wizard-confirm-first", WIZARD.len() - 1)] {
            assert_instant_card(name, (900, 560), |p, _| {
                let mut wizard = Wizard::new(Draft::for_setup(Settings::default(), Env::default(), Store::Never));
                wizard.step = step;
                wizard.rebuild();
                wizard.paint(p, &next.page, &VIEW);
                assert!(wizard.buttons.hits.iter().any(|(_, action)| *action == Action::Next));
                wizard.buttons.hits
            });
        }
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
        let draft = Draft::for_setup(Settings::default(), Env::default(), Store::File(path.clone()));
        window.skip_offer(&VIEW, draft);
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
        assert!(window.hold_setup_close());
        assert!(!window.take_setup_close());
        assert!(!window.setup_done() && menu_fake::calls().is_empty());
        let (mut settings, attempt) = rx.try_recv().unwrap();
        settings.save_to(&path).unwrap();
        assert!(window.late_setup_saved(&VIEW, &attempt, &settings, None));
        assert!(window.setup_done() && window.setup_wizard.is_none());
        assert!(window.take_setup_close());
        assert!(!window.take_setup_close());
        assert_eq!(menu_fake::calls(), ["set true", "installed"]);
    }

    #[test]
    fn delayed_not_now_and_finish_only_accept_their_own_success_or_failure() {
        for not_now_saved in [false, true] {
            for finish_saved in [false, true] {
                let dir = temp();
                let path = dir.path().join("Sprawl/settings.ini");
                let mut n = window(Settings::default());
                n.setup_after_scan();
                let mut draft = Draft::for_setup(Settings::default(), Env::default(), Store::File(path.clone()));
                let (tx, rx) = std::sync::mpsc::channel();
                draft.writer = Some(Box::new(move |settings, attempt| {
                    tx.send((settings, attempt)).unwrap();
                    Err(WriteError::Waiting("Still saving.".into()))
                }));
                n.skip_offer(&VIEW, draft);
                let (mut not_now, mut first) = rx.recv().unwrap();
                assert!(!n.open_setup(), "Options cannot open a new wizard during Not now");
                let first_sequence = first.sequence;
                first.sequence += 1;
                assert!(n.late_setup_saved(&VIEW, &first, &not_now, None));
                assert!(n.late_setup_failed(&first, "unrelated failure"));
                assert_eq!(n.setup_offer.as_ref().unwrap().saving, Some(first_sequence));
                first.sequence = first_sequence;
                if not_now_saved {
                    not_now.save_to(&path).unwrap();
                    n.late_setup_saved(&VIEW, &first, &not_now, None);
                } else {
                    n.late_setup_failed(&first, "Not now failed");
                }
                assert_eq!(n.setup_done(), not_now_saved);
                assert!(n.open_setup());
                let wizard = fixture(&mut n, &path);
                wizard.draft.set("oExplorer", "1");
                let (tx, rx) = std::sync::mpsc::channel();
                wizard.draft.writer = Some(Box::new(move |settings, attempt| {
                    tx.send((settings, attempt)).unwrap();
                    Err(WriteError::Waiting("Still saving.".into()))
                }));
                n.commit_setup(&VIEW, true, false);
                let (mut finish, second) = rx.recv().unwrap();
                n.late_setup_saved(&VIEW, &first, &not_now, None);
                n.late_setup_failed(&first, "old failure");
                assert_eq!(n.setup_wizard.as_ref().unwrap().saving.unwrap().0, second.sequence);
                assert!(menu_fake::calls().is_empty());
                if finish_saved {
                    finish.save_to(&path).unwrap();
                    n.late_setup_saved(&VIEW, &second, &finish, None);
                    assert!(n.setup_wizard.is_none() && n.setup_done());
                    assert_eq!(menu_fake::calls(), ["set true", "installed"]);
                } else {
                    n.late_setup_failed(&second, "Finish failed");
                    let wizard = n.setup_wizard.as_ref().unwrap();
                    assert_eq!(wizard.note.as_deref(), Some("Finish failed"));
                    assert!(wizard.saving.is_none() && wizard.draft.on("oExplorer"));
                    assert!(menu_fake::calls().is_empty());
                }
            }
        }
    }

    #[test]
    fn a_queued_close_carries_late_alert_and_explorer_warnings_into_the_exit_note() {
        let dir = temp();
        let path = dir.path().join("Sprawl/settings.ini");
        let mut n = window(Settings::default());
        let wizard = fixture(&mut n, &path);
        wizard.draft.set("oExplorer", "1");
        let (tx, rx) = std::sync::mpsc::channel();
        wizard.draft.writer = Some(Box::new(move |settings, attempt| {
            tx.send((settings, attempt)).unwrap();
            Err(WriteError::Waiting("Still saving.".into()))
        }));
        n.commit_setup(&VIEW, true, false);
        assert!(n.hold_setup_close());
        menu_fake::works(false);
        let (mut written, mut attempt) = rx.recv().unwrap();
        written.save_to(&path).unwrap();
        attempt.alert_warning = Some("Windows couldn't schedule the alert task.");
        n.late_setup_saved(&VIEW, &attempt, &written, None);
        assert!(n.take_setup_close());
        let note = n.finish_quit(std::time::Duration::from_secs(1)).unwrap();
        assert!(note.contains("couldn't change Explorer's menu") && note.contains("couldn't schedule the alert task"));
    }

    #[test]
    fn explorer_keeps_its_stable_tick_and_unlocks_the_wizard_row_after_cleanup() {
        let mut n = window(Settings::default());
        n.explorer_menu = menu_fake::IO;
        menu_fake::reset(true, true);
        n.read_explorer_menu();
        menu_fake::busy(true);
        assert!(n.open_setup());
        let wizard = n.setup_wizard.as_mut().unwrap();
        wizard.step = 3;
        wizard.rebuild();
        assert!(wizard.draft.on("oExplorer"));
        let id = wizard.rows.id_of("oExplorer").unwrap();
        assert_eq!(wizard.rows.form.disabled_reason(id), Some(crate::settings_data::MENU_BUSY));
        assert!(n.page.explorer_menu);
        menu_fake::busy(false);
        n.read_explorer_menu();
        let wizard = n.setup_wizard.as_ref().unwrap();
        assert_eq!(wizard.rows.form.disabled_reason(id), None);
        assert!(wizard.draft.on("oExplorer"));
    }

    #[test]
    fn explorer_permanent_read_failure_stops_retrying_and_explains_the_disabled_row() {
        let mut n = window(Settings::default());
        n.explorer_menu = menu_fake::IO;
        menu_fake::reset(true, true);
        n.read_explorer_menu();
        menu_fake::busy(true);
        assert!(n.open_setup());
        assert!(n.explorer_menu_pending);
        menu_fake::unavailable();
        n.read_explorer_menu();
        assert!(!n.explorer_menu_pending);
        let wizard = n.setup_wizard.as_mut().unwrap();
        wizard.step = 3;
        wizard.rebuild();
        let id = wizard.rows.id_of("oExplorer").unwrap();
        assert_eq!(wizard.rows.form.disabled_reason(id), Some(crate::settings_data::MENU_UNAVAILABLE));
        assert!(n.page.explorer_menu);
    }

    #[test]
    fn failed_setup_can_be_dismissed_for_the_session_without_releasing_updates() {
        for finish in [true, false] {
            let dir = temp();
            let path = dir.path().join("Sprawl/settings.ini");
            let mut n = window(Settings::default());
            let wizard = fixture(&mut n, &path);
            wizard.draft.writer = Some(Box::new(|_, _| Err(WriteError::Failed("Profile refused the write.".into()))));
            n.commit_setup(&VIEW, finish, false);
            let wizard = n.setup_wizard.as_mut().unwrap();
            assert_eq!(wizard.event(&key(KeyName::Escape), Mods::default(), (0.0, 0.0)), Some(Action::Dismiss));
            n.setup_action(&VIEW, Action::Dismiss, std::time::Instant::now(), |_| panic!("no search armed"));
            assert!(n.setup_wizard.is_none() && !n.setup_on_first_frame() && !n.setup_done() && !n.update_auto());
            assert!(!path.exists());
        }
    }

    #[test]
    fn failed_not_now_leaves_the_offer_and_set_up_uses_the_real_explorer_state() {
        let mut n = window(Settings::default());
        n.setup_after_scan();
        let mut draft = Draft::for_setup(Settings::default(), Env::default(), Store::Real);
        draft.writer = Some(Box::new(|_, _| Err(WriteError::Failed("Profile refused the write.".into()))));
        n.skip_offer(&VIEW, draft);
        assert!(n.setup_wizard.is_none() && n.setup_offer.as_ref().unwrap().save_failed);
        menu_fake::reset(true, true);
        n.explorer_menu = menu_fake::IO;
        assert!(n.open_setup());
        assert!(n.setup_wizard.as_ref().unwrap().draft.on("oExplorer"));
        assert_eq!(menu_fake::calls(), ["installed"]);
    }

    #[test]
    fn arrows_cannot_edit_a_retained_form_row_while_the_footer_owns_focus() {
        let n = window(Settings::default());
        let mut wizard = Wizard::new(Draft::for_setup(Settings::default(), Env::default(), Store::Never));
        wizard.step = 3;
        wizard.rebuild();
        paint(&mut wizard, &n.page);
        let id = wizard.rows.id_of("oAlwaysAdmin").unwrap();
        assert!(wizard.rows.form.focus_row(id));
        wizard.rows.form.key(&KeyName::Char('q'), Mods::default(), None);
        let mut tab = key(KeyName::Tab);
        if let Event::Key(k) = &mut tab { k.mods.shift = true; }
        wizard.event(&tab, Mods::default(), (0.0, 0.0));
        assert_eq!(wizard.buttons.focus, Some(Action::Next));
        assert!(wizard.rows.form.focus_id().is_none());
        wizard.event(&key(KeyName::Right), Mods::default(), (0.0, 0.0));
        assert!(!wizard.draft.on("oAlwaysAdmin"));
    }

    #[test]
    fn finishing_setup_arms_the_search_read_timer() {
        let dir = temp();
        let path = dir.path().join("Sprawl/settings.ini");
        let mut n = window(Settings::default());
        let (post, _messages) = std::sync::mpsc::channel();
        n.post = Some(crate::Poster::Test(post));
        n.page.tab = crate::page::SEARCH_TAB;
        n.page.header.set_drives(vec![sprawl_shell::drives::Drive { root: r"D:\".into(), label: "Fixture".into(), kind: 3 }], None);
        n.drive_fixtures.insert(r"D:\".into(), dir.path().into());
        let wizard = fixture(&mut n, &path);
        wizard.step = WIZARD.len() - 1;
        wizard.draft.set("searchDrivesOn", r"D:\");
        let now = std::time::Instant::now();
        let mut due = None;
        n.setup_action(&VIEW, Action::Next, now, |at| due = Some(at));
        assert!(n.setup_done());
        assert!(n.page.more.is_reading());
        assert_eq!(due, Some(now + std::time::Duration::from_millis(150)));
    }

    #[test]
    fn the_wizard_caption_accepts_close_on_release_without_skipping_setup() {
        use crate::settings_host::ModalCaption;
        let mut n = window(Settings::default());
        assert!(n.open_setup());
        let x = crate::page::caption(VIEW.w, crate::WinButton::Close).cx();
        let y = 10.0;
        assert_eq!(n.modal_caption_input(VIEW.w, &Event::Press { x, y, button: Button::Left, clicks: 1 }), Some(ModalCaption::Redraw));
        assert_eq!(n.modal_caption_input(VIEW.w, &Event::Release { x, y, button: Button::Left }), Some(ModalCaption::Close));
        assert!(!n.setup_done());
    }

    fn offer_fixture() -> Offer {
        Offer { card: Rect::new(100.0, 100.0, 350.0, 170.0), buttons: Buttons {
            hits: vec![(Rect::new(200.0, 220.0, 80.0, 28.0), Action::Skip), (Rect::new(288.0, 220.0, 80.0, 28.0), Action::Next)],
            ..Buttons::default()
        }, ..Offer::default() }
    }

    #[test]
    fn the_offer_owns_background_clicks_and_their_release() {
        let mut offer = offer_fixture();
        for button in [Button::Left, Button::Right] {
            assert_eq!(offer.event(&Event::Press { x: 120.0, y: 120.0, button, clicks: 1 }), (true, None));
            assert_eq!(offer.event(&Event::Release { x: 50.0, y: 120.0, button }), (true, None));
            assert_eq!(offer.event(&Event::Press { x: 50.0, y: 120.0, button, clicks: 1 }), (false, None));
            assert_eq!(offer.event(&Event::Release { x: 120.0, y: 120.0, button }), (false, None));
        }
    }

    #[test]
    fn tab_can_leave_and_reenter_the_first_scan_offer() {
        let mut offer = offer_fixture();
        let tab = key(KeyName::Tab);
        for focus in [Some(Action::Skip), Some(Action::Next), None, Some(Action::Skip)] {
            assert_eq!(offer.event(&tab).0, focus.is_some());
            assert_eq!(offer.buttons.focus, focus);
        }
    }

    #[test]
    fn profile_choices_load_off_the_window_thread_and_old_replies_are_ignored() {
        let mut n = window(Settings::default());
        let (sender, inbox) = std::sync::mpsc::channel();
        n.post = Some(crate::Poster::Test(sender));
        n.begin_setup(Env::default());
        let (release, worker) = std::sync::mpsc::channel();
        n.read_setup_choices(move || {
            worker.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            ProfileChoices { ai: sprawl_advisor::config::AiConfig { provider: sprawl_advisor::config::Provider::Codex, ..Default::default() }, community: Some(true) }
        });
        let wizard = n.setup_wizard.as_mut().unwrap();
        assert!(wizard.loading.is_some());
        assert_eq!(wizard.event(&key(KeyName::Enter), Mods::default(), (0.0, 0.0)), None);
        release.send(()).unwrap();
        let Msg::SetupChoices(id, choices) = inbox.recv_timeout(std::time::Duration::from_secs(5)).unwrap() else { panic!("wizard choices") };
        n.take_setup_choices(id - 1, ProfileChoices { ai: Default::default(), community: Some(false) });
        assert_eq!(n.setup_wizard.as_ref().unwrap().loading, Some(id));
        n.take_setup_choices(id, choices);
        let wizard = n.setup_wizard.as_ref().unwrap();
        assert!(wizard.loading.is_none() && wizard.draft.on("communityFetch"));
        assert_eq!(wizard_logic::provider_at(wizard.draft.index(WIZARD_PROVIDER)), sprawl_advisor::config::Provider::Codex);
    }

    #[test]
    fn finish_uses_the_reviewed_alert_scheduler_after_writing_the_profile() {
        let dir = temp();
        let path = dir.path().join("Sprawl/settings.ini");
        let mut n = window(Settings::default());
        let (reply, calls) = std::sync::mpsc::channel();
        let saved = path.clone();
        n.alert_task = crate::alert_task::Task::fixture(move |on| {
            assert_eq!(Settings::load_from(&saved).bool("alertLow"), Some(true));
            reply.send(on).unwrap();
            false
        });
        let actual = path.clone();
        let writer = n.draft_writer_with(move |settings| settings.save_unstamped_to(&actual), std::time::Duration::from_secs(5));
        let wizard = fixture(&mut n, &path);
        wizard.draft.writer = writer;
        wizard.draft.set("alertLow", "1");
        assert!(calls.try_recv().is_err());
        n.commit_setup(&VIEW, true, false);
        assert_eq!(calls.try_recv(), Ok(true));
        assert!(n.setup_done());
        assert!(n.page.said.as_deref().unwrap().contains("couldn't schedule"));
    }
}
