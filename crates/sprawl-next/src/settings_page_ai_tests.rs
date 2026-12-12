use super::*;
use crate::settings_ai::{Field, Io};
use mdshared_ui::settings::Row;
use sprawl_advisor::config::{AiConfig, CredentialTarget, CustomAi, Detected, Provider};
use sprawl_shell::settings::Settings;
use std::{cell::RefCell, sync::{Arc, mpsc}, time::Duration};

const TEST_KEY: &str = "fixture-secret-23a";
const URL: &str = "https://models.example.test/v1";

#[derive(Default)]
struct Fixture {
    disk: Option<AiConfig>,
    corrupt: bool,
    refuse_save: bool,
    refuse_key: bool,
    saves: usize,
    present: Vec<(CredentialTarget, String)>,
}

thread_local! {
    static FIXTURE: RefCell<Fixture> = RefCell::new(Fixture::default());
}

const IO: Io = Io {
    load: || FIXTURE.with_borrow(|f| {
        if f.corrupt { Err(std::io::Error::other("fixture corrupt")) } else { Ok(f.disk.clone()) }
    }),
    save: |edited, base, key, forget| FIXTURE.with_borrow_mut(|f| {
        assert_eq!(&f.disk.clone().unwrap_or_default(), base);
        if f.refuse_save { return Err(std::io::Error::other("fixture save refused")); }
        f.saves += 1;
        f.disk = Some(edited.clone());
        if f.refuse_key && key.is_some() { return Ok((edited.clone(), vec!["couldn't store the API key"])); }
        if let Some(target) = forget { f.present.retain(|(c, _)| c != target); }
        if let Some(key) = key {
            let target = CredentialTarget::for_provider(edited.provider, &edited.base_url).unwrap();
            f.present.retain(|(c, _)| *c != target);
            f.present.push((target, key.to_string()));
        }
        Ok((edited.clone(), Vec::new()))
    }),
    key_saved: |provider, url| FIXTURE.with_borrow(|f| {
        let target = CredentialTarget::for_provider(provider, url);
        f.present.iter().any(|(c, _)| Some(c) == target.as_ref())
    }),
    probe: || Detected { ollama: true, codex: Some("fixture-codex.exe".into()), ..Detected::default() },
    list: |provider, url, key| {
        assert_eq!((provider, url, key), (Provider::OpenAi, URL, Some(TEST_KEY)));
        Ok(vec!["first-model".into(), "second-model".into()])
    },
    local_models: |provider| match provider {
        Provider::ClaudeCode => vec!["claude-opus-5-5".into()],
        Provider::Codex => vec!["fixture-codex".into()],
        _ => Vec::new(),
    },
    test_cli: |ai, _| {
        assert_eq!(ai.provider, Provider::ClaudeCode);
        assert_eq!(ai.model, "claude-opus-5-5");
        Ok(())
    },
    offline: || false,
};

struct TestPage {
    page: SettingsPage,
    root: sprawl_core::local::OwnedDir,
}

impl TestPage {
    fn new(settings: &str, fixture: Fixture, io: Io) -> Self {
        FIXTURE.with_borrow_mut(|f| *f = fixture);
        let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        std::fs::create_dir_all(&target).unwrap();
        let root = sprawl_core::local::OwnedDir::create_in(&target, "sprawl-ai-settings").unwrap();
        let profile = root.path().join("Sprawl");
        std::fs::create_dir(&profile).unwrap();
        let file = profile.join("settings.ini");
        std::fs::write(&file, format!("settingsSchema=1\r\n{settings}")).unwrap();
        let page = SettingsPage::new(Settings::load_from(&file), Env { ai_io: Some(io), ..Env::default() }, Store::File(file), crate::settings_host::section_index(Sec::Ai));
        Self { page, root }
    }

    fn file(&self) -> std::path::PathBuf { self.root.path().join("Sprawl").join("settings.ini") }

    fn draw(&mut self) {
        let mut gfx = Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(1360, 1000);
        let mut painter = Painter::new(&mut bmp, &mut gfx, 1.0);
        self.page.draw(&mut painter, Rect::new(0.0, 32.0, 1360.0, 968.0), false);
    }

    fn edit(&mut self, field: Field, value: Value) {
        assert_eq!(self.page.changed(Some(&Slot::Ai(field)), value), Outcome::Redraw);
    }

    fn input(&mut self, field: Field, text: &str) {
        self.edit(field, Value::Text(text.into()));
    }

    fn act(&mut self, action: AiAction) {
        assert_eq!(self.page.pressed(Some(&Slot::Act(Act::Ai(action))), None), Outcome::Redraw);
    }

    fn run(&mut self, action: AiAction) {
        let (tx, rx) = mpsc::channel();
        self.page.ai_wake = Some(Arc::new(move || { let _ = tx.send(()); }));
        self.act(action);
        rx.recv_timeout(Duration::from_secs(3)).expect("fake AI worker finished");
        self.page.ai_poll();
    }

    fn chosen(&self) -> &AiConfig { &self.page.draft.ai.config }
}

fn saved(provider: Provider) -> AiConfig {
    AiConfig { provider, model: provider.default_model().into(), ..AiConfig::default() }
}

#[test]
fn batch_ten_choices_seed_a_missing_file_and_a_saved_config_has_precedence() {
    for (id, provider) in [
        ("off", Provider::Off), ("anthropic", Provider::Anthropic), ("claude-code", Provider::ClaudeCode),
        ("codex", Provider::Codex), ("open-ai", Provider::OpenAi),
    ] {
        let mut r = TestPage::new(&format!("wizard_done=1\r\nwizardAiProvider={id}\r\naiWebLookup=1\r\n"), Fixture::default(), IO);
        assert_eq!(r.chosen().provider, provider);
        assert_eq!(r.chosen().model, provider.default_model());
        assert!(r.page.draft.on("aiWebLookup"));
        assert!(!r.page.draft.dirty());
        assert_eq!(r.page.save(), Outcome::Redraw);
        assert_eq!(FIXTURE.with_borrow(|f| f.saves), 0);
    }
    let r = TestPage::new("wizardAiProvider=anthropic\r\naiWebLookup=1\r\n", Fixture { disk: Some(saved(Provider::Off)), ..Fixture::default() }, IO);
    assert_eq!(r.chosen().provider, Provider::Off);
    assert!(!r.page.draft.on("aiWebLookup"));
}

#[test]
fn a_provider_can_be_named_renamed_selected_and_removed_with_save_and_cancel() {
    let mut r = TestPage::new("", Fixture::default(), IO);
    r.edit(Field::Provider, Value::Choice(4));
    r.edit(Field::Service, Value::Choice(9));
    assert_eq!(r.chosen().base_url, "http://localhost:11434/v1");
    r.input(Field::Name, "  Local AI  ");
    r.input(Field::Model, "local-model");
    assert_eq!(FIXTURE.with_borrow(|f| f.saves), 0);
    assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
    let custom = CustomAi { name: "Local AI".into(), base_url: "http://localhost:11434/v1".into(), model: "local-model".into() };
    assert_eq!(r.chosen().customs, [custom]);
    r.edit(Field::Provider, Value::Choice(0));
    r.edit(Field::Saved, Value::Choice(1));
    assert_eq!((r.chosen().provider, r.chosen().model.as_str()), (Provider::OpenAi, "local-model"));
    r.input(Field::Name, "My local model");
    assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
    assert_eq!(r.chosen().customs.len(), 1);
    assert_eq!(r.chosen().customs[0].name, "My local model");
    r.act(AiAction::Remove);
    assert!(r.chosen().customs.is_empty());
    assert_eq!(r.page.cancel(), Outcome::Closed);
    assert_eq!(r.chosen().customs.len(), 1);
    r.act(AiAction::Remove);
    assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
    assert!(FIXTURE.with_borrow(|f| f.disk.as_ref().unwrap().customs.is_empty()));
}

#[test]
fn an_invalid_address_duplicate_name_or_corrupt_config_never_writes_a_key() {
    let config = AiConfig {
        provider: Provider::OpenAi,
        customs: vec![CustomAi { name: "Existing".into(), base_url: URL.into(), ..CustomAi::default() }],
        ..AiConfig::default()
    };
    let mut r = TestPage::new("", Fixture { disk: Some(config), ..Fixture::default() }, IO);
    r.input(Field::Address, "file:///invalid");
    r.input(Field::Key, TEST_KEY);
    assert_eq!(r.page.save(), Outcome::Redraw);
    assert!(r.page.note().unwrap().0.contains("valid server address"));
    r.input(Field::Address, URL);
    r.input(Field::Name, "existing");
    r.input(Field::Key, TEST_KEY);
    assert_eq!(r.page.save(), Outcome::Redraw);
    assert!(r.page.note().unwrap().0.contains("already has that name"));
    assert_eq!(FIXTURE.with_borrow(|f| f.saves), 0);
    let mut r = TestPage::new("wizardAiProvider=anthropic\r\n", Fixture { corrupt: true, ..Fixture::default() }, IO);
    assert_eq!(r.chosen().provider, Provider::Off);
    r.edit(Field::Provider, Value::Choice(1));
    r.input(Field::Key, TEST_KEY);
    assert_eq!(r.page.save(), Outcome::Redraw);
    assert!(r.page.note().unwrap().0.contains("Couldn't read the saved AI settings"));
    assert_eq!(FIXTURE.with_borrow(|f| f.saves), 0);
}

#[test]
fn the_masked_key_field_tests_before_save_without_putting_the_key_in_settings() {
    let mut r = TestPage::new("wizardAiProvider=open-ai\r\n", Fixture::default(), IO);
    r.input(Field::Address, URL);
    r.draw();
    r.page.find_shown(|b| {
        let id = b.id_of(Field::Key.key())?;
        assert!(b.form.rows().iter().any(|r| matches!(r, Row::Text { id: row_id, secret: true, .. } if *row_id == id)));
        assert!(b.form.focus_row(id));
        Some(())
    }).unwrap();
    assert_eq!(r.page.key(&KeyName::Char('\0'), Mods::default(), Some(TEST_KEY)), Outcome::Redraw);
    assert_eq!(r.page.draft.ai.typed(), TEST_KEY);
    r.run(AiAction::Test);
    assert_eq!(r.page.note(), Some(("Connection worked. Found 2 models.", false)));
    assert_eq!(r.page.draft.ai.model_choices(), ["first-model", "second-model"]);
    r.edit(Field::ModelList, Value::Choice(2));
    assert_eq!(r.chosen().model, "second-model");
    assert_eq!(FIXTURE.with_borrow(|f| f.saves), 0);
    r.page.changed(Some(&Slot::Pref("aiWebLookup")), Value::Bool(true));
    r.page.draft.set("decimal", "1");
    assert!(matches!(r.page.save(), Outcome::Saved(keys) if keys == ["decimal", "ai"]));
    let text = std::fs::read_to_string(r.file()).unwrap();
    assert!(text.contains("decimal=1"));
    assert!(!text.contains(TEST_KEY) && !text.contains("aiWebLookup") && !text.contains(URL));
    FIXTURE.with_borrow(|f| {
        assert_eq!(f.disk.as_ref().unwrap().model, "second-model");
        assert!(f.disk.as_ref().unwrap().web_lookup);
        assert_eq!(f.present[0].1, TEST_KEY);
    });
    assert!(r.page.draft.ai.typed().is_empty());
    assert!(r.page.draft.ai.has_key);
}

#[test]
fn typed_keys_are_discarded_on_provider_or_address_changes_and_forget_is_host_bound() {
    let first = CredentialTarget::for_provider(Provider::OpenAi, URL).unwrap();
    let other_url = "https://models.example.test:8443/v1";
    let other = CredentialTarget::for_provider(Provider::OpenAi, other_url).unwrap();
    let config = AiConfig { provider: Provider::OpenAi, base_url: URL.into(), ..AiConfig::default() };
    let mut r = TestPage::new("", Fixture {
        disk: Some(config),
        present: vec![(first.clone(), "saved-key".into()), (other.clone(), "other-key".into())],
        ..Fixture::default()
    }, IO);
    r.input(Field::Key, TEST_KEY);
    r.edit(Field::Provider, Value::Choice(1));
    assert!(r.page.draft.ai.typed().is_empty());
    r.edit(Field::Provider, Value::Choice(4));
    r.input(Field::Key, TEST_KEY);
    r.input(Field::Address, other_url);
    assert!(r.page.draft.ai.typed().is_empty());
    r.input(Field::Address, URL);
    r.act(AiAction::Forget);
    assert!(r.page.draft.ai.forgetting());
    r.input(Field::Address, other_url);
    assert!(!r.page.draft.ai.forgetting());
    assert!(r.page.draft.ai.has_key);
    assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
    assert_eq!(FIXTURE.with_borrow(|f| f.present.clone()), [(other, "other-key".into())]);
    r.input(Field::Address, URL);
    assert!(!r.page.draft.ai.has_key);
}

#[test]
fn detection_offers_the_local_suggestion_and_cli_test_and_effort_use_the_selected_model() {
    let mut r = TestPage::new("", Fixture::default(), IO);
    r.run(AiAction::Detect);
    assert_eq!(r.page.note(), Some(("Found on this PC: Codex, Ollama (port 11434)", false)));
    assert_eq!(r.chosen().provider, Provider::Off);
    r.act(AiAction::UseDetected);
    assert_eq!(r.chosen().base_url, "http://localhost:11434/v1");
    r.edit(Field::Provider, Value::Choice(2));
    r.edit(Field::ModelList, Value::Choice(1));
    r.edit(Field::Effort, Value::Choice(3));
    r.run(AiAction::Test);
    assert_eq!(r.page.note(), Some(("Connection worked.", false)));
    assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
    assert_eq!(r.chosen().efforts.get("claude-opus-5-5").map(String::as_str), Some("high"));
}

#[test]
fn saved_draft_global_and_worker_time_offline_gates_cover_every_request_action() {
    let no_calls = Io {
        probe: || panic!("offline detection must never start"),
        list: |_, _, _| panic!("offline HTTP must never start"),
        test_cli: |_, _| panic!("offline CLI must never start"),
        ..IO
    };
    for (saved_offline, draft, global) in [(false, true, false), (true, false, false), (false, false, true)] {
        let mut r = TestPage::new(if saved_offline { "offline=1\r\n" } else { "" }, Fixture { disk: Some(saved(Provider::OpenAi)), ..Fixture::default() },
            Io { offline: if global { || true } else { || false }, ..no_calls });
        r.page.changed(Some(&Slot::Pref("offline")), Value::Bool(draft));
        for action in [AiAction::Detect, AiAction::Test, AiAction::UseDetected] {
            r.act(action);
            assert_eq!(r.page.note(), Some((sprawl_advisor::OFFLINE_MSG, true)));
            assert!(!r.page.draft.ai.running());
        }
    }
    for provider in [Provider::OpenAi, Provider::ClaudeCode] {
        let mut r = TestPage::new("", Fixture { disk: Some(saved(provider)), ..Fixture::default() }, no_calls);
        // Another window saved Work offline after this draft opened.
        std::fs::write(r.file(), "settingsSchema=1\r\noffline=1\r\n").unwrap();
        for action in [AiAction::Detect, AiAction::Test] {
            r.run(action);
            assert_eq!(r.page.note(), Some((sprawl_advisor::OFFLINE_MSG, true)));
        }
    }
}

#[test]
fn connection_failure_and_an_unreadable_settings_file_have_clear_feedback() {
    let mut r = TestPage::new("", Fixture { disk: Some(saved(Provider::Anthropic)), ..Fixture::default() },
        Io { list: |_, _, _| Err("the key was refused".into()), ..IO });
    r.run(AiAction::Test);
    assert_eq!(r.page.note(), Some(("the key was refused", true)));
    std::fs::write(r.file(), "a line that is not a setting").unwrap();
    r.page.draft.settings = Settings::load_from(&r.file());
    r.act(AiAction::Test);
    assert_eq!(r.page.note(), Some((sprawl_advisor::OFFLINE_MSG, true)));
}

#[test]
fn changing_work_offline_updates_the_settings_controls_and_reenable_takes_a_save() {
    let mut r = TestPage::new("", Fixture { disk: Some(saved(Provider::OpenAi)), ..Fixture::default() }, IO);
    r.page.changed(Some(&Slot::Pref("offline")), Value::Bool(true));
    r.draw();
    r.page.find_shown(|b| {
        let test = b.slots.iter().position(|s| *s == Slot::Act(Act::Ai(AiAction::Test)))? as u32 + 1;
        assert_eq!(b.form.disabled_reason(test), Some(sprawl_advisor::OFFLINE_MSG));
        assert_eq!(b.form.disabled_reason(b.id_of("aiWebLookup")?), Some(sprawl_advisor::OFFLINE_MSG));
        assert_eq!(b.form.disabled_reason(b.id_of("oUpdates")?), Some("Work offline is on"));
        Some(())
    }).unwrap();
    assert_eq!(r.page.save(), Outcome::Saved(vec!["offline"]));
    r.page.changed(Some(&Slot::Pref("offline")), Value::Bool(false));
    r.act(AiAction::Detect);
    assert_eq!(r.page.note(), Some((sprawl_advisor::OFFLINE_MSG, true)));
    assert_eq!(r.page.save(), Outcome::Saved(vec!["offline"]));
    r.run(AiAction::Detect);
    assert!(r.page.draft.ai.detected.is_some());
}

#[test]
fn failed_saves_keep_pending_ai_edits_and_a_mixed_close_stays_open_for_a_retry() {
    let mut r = TestPage::new("wizardAiProvider=anthropic\r\n", Fixture::default(), IO);
    r.input(Field::Key, TEST_KEY);
    r.page.draft.set("offline", "1");
    r.page.draft.writer = Some(Box::new(|_, _| Err(settings_data::WriteError::Failed("settings file busy".into()))));
    assert_eq!(r.page.save(), Outcome::Redraw);
    assert_eq!(FIXTURE.with_borrow(|f| f.saves), 0);
    assert_eq!(r.page.draft.ai.typed(), TEST_KEY);
    r.page.draft.writer = None;
    FIXTURE.with_borrow_mut(|f| f.refuse_key = true);
    assert_eq!(r.page.ask_close(), Outcome::Redraw);
    assert_eq!(r.page.hit_done(Hit::CloseSave), Outcome::Saved(vec!["offline"]));
    assert!(r.page.note().unwrap().0.contains("couldn't store the API key"));
    assert!(r.page.draft.dirty());
    assert_eq!(r.page.draft.ai.typed(), TEST_KEY);
    assert!(Settings::load_from(&r.file()).offline());
    FIXTURE.with_borrow_mut(|f| f.refuse_key = false);
    assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
    assert!(!r.page.draft.dirty());
    assert!(!std::fs::read_to_string(r.file()).unwrap().contains(TEST_KEY));
}

#[test]
fn resetting_offline_and_downloads_preserves_the_provider_and_an_all_reset_turns_it_off() {
    let mut r = TestPage::new("", Fixture { disk: Some(saved(Provider::Anthropic)), ..Fixture::default() }, IO);
    r.input(Field::Key, TEST_KEY);
    r.page.draft.reset(&["offline", "oUpdates", "communityFetch", "tuneCommunityDays"]);
    assert_eq!(r.chosen().provider, Provider::Anthropic);
    assert_eq!(r.page.draft.ai.typed(), TEST_KEY);
    r.page.restore_defaults();
    assert_eq!(r.chosen().provider, Provider::Off);
    assert!(r.page.draft.ai.typed().is_empty());
}
