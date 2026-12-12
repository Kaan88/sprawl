use super::*;
use crate::settings_ai::{Field, Io};
use mdshared_ui::settings::Row;
use sprawl_advisor::config::{AiConfig, CredentialTarget, CustomAi, Detected, KeyFailures, Provider};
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
    refuse_forget: Option<CredentialTarget>,
    saves: usize,
    puts: usize,
    forgotten: Vec<CredentialTarget>,
    present: Vec<(CredentialTarget, String)>,
}

thread_local! {
    static FIXTURE: RefCell<Fixture> = RefCell::new(Fixture::default());
}

const IO: Io = Io {
    load: || FIXTURE.with_borrow(|f| {
        if f.corrupt { Err(std::io::Error::other("fixture corrupt")) } else { Ok(f.disk.clone()) }
    }),
    save: |store, edited, base, from_wizard, key, forget, _| FIXTURE.with_borrow_mut(|f| {
        let Store::File(file) = store else { panic!("expected an owned settings profile"); };
        let root = file.parent().unwrap().parent().unwrap();
        if f.refuse_save { return Err(std::io::Error::other("fixture save refused")); }
        edited.save_provider_fixture(root, base, from_wizard, key.is_some(), |saved| {
            f.saves += 1;
            f.disk = Some(saved.clone());
            let mut failures = KeyFailures::default();
            let put = key.map(|_| CredentialTarget::for_provider(saved.provider, &saved.base_url).unwrap());
            if let Some((key, target)) = key.zip(put.as_ref()) {
                f.puts += 1;
                if f.refuse_key {
                    failures.put = true;
                } else {
                    f.present.retain(|(c, _)| c != target);
                    f.present.push((target.clone(), key.to_string()));
                }
            }
            for target in forget.iter().filter(|target| Some(*target) != put.as_ref()) {
                f.forgotten.push(target.clone());
                if f.refuse_forget.as_ref() == Some(target) {
                    failures.forget.push(target.clone());
                } else {
                    f.present.retain(|(c, _)| c != target);
                }
            }
            (saved.clone(), failures)
        }).map(|(_, result)| result)
    }),
    key_saved: |provider, url| FIXTURE.with_borrow(|f| {
        let target = CredentialTarget::for_provider(provider, url);
        Ok(f.present.iter().any(|(c, _)| Some(c) == target.as_ref()))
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
    codex_cache: sprawl_advisor::llm::codex::ModelCache::default,
    test_cli: |ai, _| {
        assert_eq!(ai.provider, Provider::ClaudeCode);
        assert_eq!(ai.model, "claude-opus-5-5");
        Ok(())
    },
    offline: || false,
    spawn: Io::SYSTEM.spawn,
};

struct TestPage {
    page: SettingsPage,
    root: sprawl_core::local::OwnedDir,
}

impl TestPage {
    fn new(settings: &str, fixture: Fixture, io: Io) -> Self {
        let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        std::fs::create_dir_all(&target).unwrap();
        let root = sprawl_core::local::OwnedDir::create_in(&target, "sprawl-ai-settings").unwrap();
        let profile = root.path().join("Sprawl");
        std::fs::create_dir(&profile).unwrap();
        let file = profile.join("settings.ini");
        std::fs::write(&file, format!("settingsSchema=1\r\n{settings}")).unwrap();
        if let Some(cfg) = &fixture.disk {
            cfg.save_provider_fixture(root.path(), &AiConfig::default(), false, false, |_| ()).unwrap();
        }
        FIXTURE.with_borrow_mut(|f| *f = fixture);
        let page = SettingsPage::new(Settings::load_from(&file), Env { ai_io: Some(io), ..Env::default() }, Store::File(file), crate::settings_host::section_index(Sec::Ai));
        Self { page, root }
    }

    fn file(&self) -> std::path::PathBuf { self.root.path().join("Sprawl").join("settings.ini") }

    fn draw(&mut self) {
        self.draw_at(1360, 1000);
    }

    fn draw_at(&mut self, width: u32, height: u32) {
        let mut gfx = Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(width, height);
        let mut painter = Painter::new(&mut bmp, &mut gfx, 1.0);
        self.page.draw(&mut painter, Rect::new(0.0, 32.0, width as f32, height as f32 - 32.0), false);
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

    fn refresh_offline(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.page.ai_wake = Some(Arc::new(move || { let _ = tx.send(()); }));
        self.page.refresh_ai_offline();
        rx.recv_timeout(Duration::from_secs(3)).expect("offline read finished");
        self.page.ai_poll();
    }

    fn chosen(&self) -> &AiConfig { &self.page.draft.ai.config }

    fn publish(&self, edited: &AiConfig, base: &AiConfig, wizard: bool) {
        edited.save_provider_fixture(self.root.path(), base, wizard, false, |saved| {
            FIXTURE.with_borrow_mut(|f| f.disk = Some(saved.clone()));
        }).unwrap();
    }
}

fn saved(provider: Provider) -> AiConfig {
    AiConfig { provider, model: provider.default_model().into(), ..AiConfig::default() }
}

fn provider(name: &str) -> CustomAi {
    CustomAi { name: name.into(), base_url: URL.into(), model: "fixture-model".into() }
}

#[test]
fn credential_retry_keeps_concurrent_providers_and_retries_only_the_failed_put() {
    let old_url = "https://old.example.test/v1";
    let old = CredentialTarget::for_provider(Provider::OpenAi, old_url).unwrap();
    let base = AiConfig { provider: Provider::OpenAi, base_url: old_url.into(), ..AiConfig::default() };
    let mut r = TestPage::new("", Fixture {
        disk: Some(base.clone()), present: vec![(old.clone(), "old-key".into())], refuse_key: true, ..Fixture::default()
    }, IO);
    r.act(AiAction::Forget);
    r.input(Field::Address, URL);
    r.input(Field::Key, TEST_KEY);
    r.publish(&AiConfig { customs: vec![provider("First concurrent addition")], web_lookup: true, ..base.clone() }, &base, false);

    assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
    assert!(r.page.note().unwrap().1);
    assert!(r.page.draft.on("aiWebLookup"));
    let shown_after_partial_save = r.chosen().customs.clone();
    assert_eq!(r.page.draft.ai.typed(), TEST_KEY);
    let published = FIXTURE.with_borrow(|f| f.disk.clone().unwrap());
    let mut newer = published.clone();
    newer.customs.push(provider("Second concurrent addition"));
    r.publish(&newer, &published, false);
    FIXTURE.with_borrow_mut(|f| f.refuse_key = false);

    assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
    assert!(!r.page.draft.dirty());
    assert_eq!(r.chosen().customs, newer.customs);
    assert_eq!(shown_after_partial_save, [provider("First concurrent addition")]);
    FIXTURE.with_borrow(|f| {
        assert_eq!(f.forgotten, [old]);
        assert_eq!(f.puts, 2);
        assert_eq!(f.disk.as_ref().unwrap(), &newer);
    });
}

#[test]
fn credential_retry_does_not_rewrite_a_successful_put_when_forget_failed() {
    let old_url = "https://old.example.test/v1";
    let old = CredentialTarget::for_provider(Provider::OpenAi, old_url).unwrap();
    let mut r = TestPage::new("", Fixture {
        disk: Some(AiConfig { provider: Provider::OpenAi, base_url: old_url.into(), ..AiConfig::default() }),
        present: vec![(old.clone(), "old-key".into())], refuse_forget: Some(old.clone()), ..Fixture::default()
    }, IO);
    r.act(AiAction::Forget);
    r.input(Field::Address, URL);
    r.input(Field::Key, TEST_KEY);
    assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
    assert!(r.page.note().unwrap().1);
    assert!(r.page.draft.ai.typed().is_empty());
    FIXTURE.with_borrow_mut(|f| f.refuse_forget = None);
    assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
    FIXTURE.with_borrow(|f| {
        assert_eq!(f.forgotten, [old.clone(), old]);
        assert_eq!(f.puts, 1);
    });
}

#[test]
fn a_pending_rename_keeps_the_original_provider_selected_for_remove() {
    let mut cfg = saved(Provider::OpenAi);
    cfg.customs = vec![provider("A"), provider("B")];
    assert!(cfg.use_custom("A"));
    let mut r = TestPage::new("", Fixture { disk: Some(cfg), ..Fixture::default() }, IO);
    r.input(Field::Name, "B");
    r.page.remake_ai();
    r.draw();
    let pick = r.page.find_shown(|b| b.form.value(b.id_of(Field::Saved.key())?));
    assert_eq!(pick, Some(Value::Choice(1)));
    r.act(AiAction::Remove);
    assert_eq!(r.chosen().customs, [provider("B")]);
}

#[test]
fn the_wizard_seed_is_the_base_for_an_explicit_off_choice_against_a_first_save() {
    let mut r = TestPage::new("wizardAiProvider=open-ai\r\n", Fixture::default(), IO);
    let seed = r.chosen().clone();
    r.edit(Field::Provider, Value::Choice(0));
    r.publish(&AiConfig { customs: vec![provider("Other window")], ..seed.clone() }, &seed, true);
    assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
    assert_eq!(r.chosen().provider, Provider::Off);
    assert_eq!(r.chosen().customs, [provider("Other window")]);
}

#[test]
fn each_pending_forget_keeps_its_own_credential_target() {
    let other_url = "https://models.example.test:8443/v1";
    let first = CredentialTarget::for_provider(Provider::OpenAi, URL).unwrap();
    let other = CredentialTarget::for_provider(Provider::OpenAi, other_url).unwrap();
    let mut r = TestPage::new("", Fixture {
        disk: Some(AiConfig { provider: Provider::OpenAi, base_url: URL.into(), ..AiConfig::default() }),
        present: vec![(first, "first-key".into()), (other, "other-key".into())], ..Fixture::default()
    }, IO);
    r.act(AiAction::Forget);
    r.input(Field::Address, other_url);
    r.act(AiAction::Forget);
    r.input(Field::Address, URL);
    assert!(r.page.draft.ai.forgetting());
    assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
    assert!(FIXTURE.with_borrow(|f| f.present.is_empty()));
}

#[test]
fn models_with_identical_effort_levels_show_their_own_saved_selection() {
    let mut cfg = saved(Provider::Anthropic);
    cfg.efforts.insert("claude-opus-5-5".into(), "low".into());
    cfg.efforts.insert("claude-sonnet-5-5".into(), "high".into());
    let mut r = TestPage::new("", Fixture { disk: Some(cfg), ..Fixture::default() }, IO);
    r.draw();
    let effort = |page: &mut SettingsPage| page.find_shown(|b| b.form.value(b.id_of(Field::Effort.key())?));
    assert_eq!(effort(&mut r.page), Some(Value::Choice(1)));
    r.input(Field::Model, "claude-sonnet-5-5");
    assert_eq!(effort(&mut r.page), Some(Value::Choice(3)));
}

#[test]
fn typing_through_an_effort_row_change_keeps_the_caret_and_selection() {
    let mut r = TestPage::new("", Fixture { disk: Some(saved(Provider::Anthropic)), ..Fixture::default() }, IO);
    r.draw();
    r.page.find_shown(|b| b.id_of(Field::Model.key()).map(|id| assert!(b.form.focus_row(id)))).unwrap();
    assert_eq!(r.page.key(&KeyName::Home, Mods::default(), None), Outcome::Redraw);
    r.page.key(&KeyName::Char('\0'), Mods::default(), Some("X"));
    r.draw();
    assert_eq!(r.chosen().model, "Xclaude-opus-5-5");
    r.page.key(&KeyName::Right, Mods { shift: true, ..Mods::default() }, None);
    r.page.update_ai_rows();
    r.draw();
    r.page.key(&KeyName::Char('\0'), Mods::default(), Some("Y"));
    assert_eq!(r.chosen().model, "XYlaude-opus-5-5");
}

#[test]
fn bringing_an_old_settings_window_forward_reloads_the_offline_switch() {
    let mut r = TestPage::new("offline=1\r\n", Fixture::default(), IO);
    r.act(AiAction::Detect);
    assert_eq!(r.page.note(), Some((sprawl_advisor::OFFLINE_MSG, true)));
    std::fs::write(r.file(), "settingsSchema=1\r\noffline=0\r\n").unwrap();
    r.refresh_offline();
    assert!(!r.page.draft.on("offline"));
    r.run(AiAction::Detect);
    assert!(r.page.draft.ai.detected.is_some());
    r.page.changed(Some(&Slot::Pref("offline")), Value::Bool(true));
    r.refresh_offline();
    assert!(r.page.draft.on("offline"), "a staged switch survives a refresh");
}

#[test]
fn an_offline_change_after_refresh_is_persisted_in_both_directions() {
    for chosen in [false, true] {
        let mut r = TestPage::new(&format!("offline={}\r\n", u8::from(chosen)), Fixture::default(), IO);
        std::fs::write(r.file(), format!("settingsSchema=1\r\noffline={}\r\n", u8::from(!chosen))).unwrap();
        r.refresh_offline();
        assert_eq!(r.page.draft.on("offline"), !chosen);
        r.page.changed(Some(&Slot::Pref("offline")), Value::Bool(chosen));
        assert_eq!(r.page.save(), Outcome::Saved(vec!["offline"]));
        let disk = Settings::load_from(&r.file());
        assert_eq!(disk.bool("offline"), Some(chosen));
        assert_eq!(disk.offline(), chosen);
    }
}

#[test]
fn a_credential_only_retry_leaves_concurrent_named_provider_edits_and_deletions_alone() {
    for removed in [false, true] {
        let mut base = saved(Provider::OpenAi);
        base.customs.push(provider("Named provider"));
        assert!(base.use_custom("Named provider"));
        let mut r = TestPage::new("", Fixture { disk: Some(base.clone()), refuse_key: true, ..Fixture::default() }, IO);
        r.input(Field::Key, TEST_KEY);

        let mut another_window = base.clone();
        if removed {
            another_window.customs.clear();
        } else {
            another_window.customs[0].model = "revised-model".into();
        }
        r.publish(&another_window, &base, false);
        assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
        assert_eq!(r.chosen().customs, another_window.customs);
        assert_eq!(r.page.draft.ai.typed(), TEST_KEY);

        FIXTURE.with_borrow_mut(|f| f.refuse_key = false);
        assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]));
        FIXTURE.with_borrow(|f| assert_eq!(f.disk.as_ref().unwrap().customs, another_window.customs));
    }
}

#[test]
fn save_uses_the_cli_test_validator_and_openai_names_its_model_requirement() {
    for (provider, invalid) in [(Provider::ClaudeCode, "name_with_underscore"), (Provider::Codex, "--flag")] {
        let mut r = TestPage::new("", Fixture { disk: Some(saved(provider)), ..Fixture::default() }, IO);
        r.input(Field::Model, invalid);
        assert_eq!(r.page.save(), Outcome::Redraw);
        assert!(r.page.note().is_some_and(|(note, bad)| bad && note.contains("model name")));
        assert_eq!(FIXTURE.with_borrow(|f| f.saves), 0);
    }
    let mut r = TestPage::new("", Fixture { disk: Some(saved(Provider::OpenAi)), ..Fixture::default() }, IO);
    r.draw();
    let hint = r.page.find_shown(|b| {
        let model = b.id_of(Field::Model.key())?;
        b.form.rows().iter().find_map(|r| match r {
            Row::Text { id, placeholder, .. } if *id == model => Some(placeholder.clone()),
            _ => None,
        })
    });
    assert_eq!(hint, Some("Enter a model name".into()));
    r.input(Field::Address, URL);
    assert_eq!(r.page.save(), Outcome::Saved(vec!["ai"]), "a server and key can be set up before choosing the model");
}

#[test]
fn narrowing_the_window_keeps_the_focused_provider_box_visible() {
    let mut r = TestPage::new("", Fixture { disk: Some(saved(Provider::Anthropic)), ..Fixture::default() }, IO);
    r.draw_at(1360, 1300);
    assert_eq!(r.page.shown, Shown::All);
    r.page.pick_group(2);
    r.page.find_shown(|b| b.id_of(Field::Model.key()).map(|id| assert!(b.form.focus_row(id)))).unwrap();
    r.draw_at(900, 560);
    assert_eq!(r.page.shown, Shown::One(0));
    assert!(r.page.find_shown(|b| Some(b.form.focus_id() == b.id_of(Field::Model.key()))).unwrap());
}

#[test]
fn refocusing_settings_refreshes_the_codex_catalog_on_a_worker() {
    use sprawl_advisor::llm::codex::ModelCache;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    static READS: AtomicUsize = AtomicUsize::new(0);
    let mut r = TestPage::new("", Fixture { disk: Some(saved(Provider::Codex)), ..Fixture::default() }, Io {
        codex_cache: || {
            assert!(FIXTURE.with_borrow(|f| f.disk.is_none()));
            let id = if READS.fetch_add(1, Relaxed) == 0 { "old-model" } else { "updated-model" };
            ModelCache::fixture(&format!(r#"{{"models":[{{"slug":"{id}","visibility":"list"}}]}}"#))
        },
        ..IO
    });
    let (tx, rx) = mpsc::channel();
    r.page.ai_wake = Some(Arc::new(move || { let _ = tx.send(()); }));
    r.draw();
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    r.page.ai_poll();
    assert_eq!(r.page.draft.ai.model_choices(), ["old-model"]);
    r.page.refresh_ai_offline();
    r.draw();
    for _ in 0..2 { rx.recv_timeout(Duration::from_secs(3)).unwrap(); }
    r.page.ai_poll();
    assert_eq!(r.page.draft.ai.model_choices(), ["updated-model"]);
    assert_eq!(READS.load(Relaxed), 2);
}

#[test]
fn focus_schedules_the_offline_read_and_applies_it_only_when_the_worker_returns() {
    type Work = Box<dyn FnOnce() + Send>;
    thread_local! { static HELD_WORK: RefCell<Option<Work>> = RefCell::new(None); }
    let mut r = TestPage::new("offline=1\r\n", Fixture::default(), Io {
        spawn: |work| { assert!(HELD_WORK.replace(Some(work)).is_none()); Ok(()) },
        ..IO
    });
    let (tx, rx) = mpsc::channel();
    r.page.ai_wake = Some(Arc::new(move || { let _ = tx.send(()); }));
    std::fs::write(r.file(), "settingsSchema=1\r\noffline=0\r\n").unwrap();
    r.page.refresh_ai_offline();
    r.page.ai_poll();
    assert!(r.page.draft.on("offline"));
    let worker = HELD_WORK.take().expect("focus queued a read");
    std::thread::spawn(worker).join().unwrap();
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    r.page.ai_poll();
    assert!(!r.page.draft.on("offline"));
}

#[test]
fn a_worker_start_failure_leaves_provider_checks_available_for_retry() {
    let mut r = TestPage::new("", Fixture::default(), Io {
        spawn: |_| Err(std::io::Error::from(std::io::ErrorKind::WouldBlock)),
        probe: || panic!("the worker could not start"),
        ..IO
    });
    r.act(AiAction::Detect);
    assert_eq!(r.page.note(), Some(("Couldn't start the AI check. Try again.", true)));
    assert!(!r.page.draft.ai.running());
    r.page.draft.ai.io = Some(IO);
    r.run(AiAction::Detect);
    assert!(r.page.draft.ai.detected.is_some());
}

#[test]
fn the_codex_catalog_is_loaded_once_on_a_worker_and_serves_model_edits() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use sprawl_advisor::llm::codex::ModelCache;
    static READS: AtomicUsize = AtomicUsize::new(0);
    let mut r = TestPage::new("", Fixture { disk: Some(saved(Provider::Codex)), ..Fixture::default() }, Io {
        local_models: |_| panic!("the window must not read the Codex files"),
        codex_cache: || {
            assert!(FIXTURE.with_borrow(|f| f.disk.is_none()), "expected a worker thread");
            READS.fetch_add(1, Relaxed);
            ModelCache::fixture(r#"{"models":[{"slug":"codex-a","visibility":"list","supported_reasoning_levels":[{"effort":"high"}]},{"slug":"codex-b","visibility":"list","supported_reasoning_levels":[{"effort":"low"}]}]}"#)
        },
        ..IO
    });
    assert_eq!(READS.load(Relaxed), 0);
    let (tx, rx) = mpsc::channel();
    r.page.ai_wake = Some(Arc::new(move || { let _ = tx.send(()); }));
    r.draw();
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    r.page.ai_poll();
    assert_eq!(r.page.draft.ai.model_choices(), ["codex-a", "codex-b"]);
    r.input(Field::Model, "codex-a");
    assert_eq!(r.page.draft.ai.effort_levels(), ["high"]);
    r.input(Field::Model, "codex-b");
    assert_eq!(r.page.draft.ai.effort_levels(), ["low"]);
    r.draw();
    assert_eq!(READS.load(Relaxed), 1);
}

#[test]
fn a_failed_repeat_connection_test_clears_the_old_model_list() {
    let cfg = AiConfig { provider: Provider::OpenAi, base_url: URL.into(), ..AiConfig::default() };
    let mut r = TestPage::new("", Fixture { disk: Some(cfg), ..Fixture::default() }, IO);
    r.input(Field::Key, TEST_KEY);
    r.run(AiAction::Test);
    assert!(!r.page.draft.ai.model_choices().is_empty());
    r.page.draft.ai.io = Some(Io { list: |_, _, _| Err("the key was refused".into()), ..IO });
    r.run(AiAction::Test);
    assert_eq!(r.page.note(), Some(("the key was refused", true)));
    assert!(r.page.draft.ai.model_choices().is_empty());
}

#[test]
fn a_panicking_worker_wakes_settings_and_allows_another_check() {
    let mut r = TestPage::new("", Fixture::default(), Io { probe: || panic!("fixture worker failure"), ..IO });
    r.run(AiAction::Detect);
    assert_eq!(r.page.note(), Some(("The check didn't finish. Try again.", true)));
    assert!(!r.page.draft.ai.running());
    r.page.draft.ai.io = Some(IO);
    r.run(AiAction::Detect);
    assert!(r.page.draft.ai.detected.is_some());
}

#[test]
fn reset_is_available_for_the_network_group_and_leaves_the_provider_alone() {
    let mut r = TestPage::new("offline=1\r\n", Fixture { disk: Some(saved(Provider::Anthropic)), ..Fixture::default() }, IO);
    r.draw_at(900, 560);
    assert_eq!(r.page.shown, Shown::One(0));
    assert_eq!(r.page.button_rect("reset").w, 0.0, "WinUI hides Reset on the provider group");
    r.page.pick_group(2);
    r.draw_at(900, 560);
    assert!(r.page.button_rect("reset").w > 0.0);
    assert_eq!(r.page.hit_done(Hit::Reset), Outcome::Redraw);
    assert!(!r.page.draft.on("offline"));
    assert_eq!(r.chosen().provider, Provider::Anthropic);
    r.page.cancel();
    r.draw_at(1360, 1300);
    assert_eq!(r.page.shown, Shown::All);
    assert!(r.page.button_rect("reset").w > 0.0);
    assert_eq!(r.page.hit_done(Hit::Reset), Outcome::Redraw);
    assert!(!r.page.draft.on("offline"));
    assert_eq!(r.chosen().provider, Provider::Anthropic);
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
    r.refresh_offline();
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
    assert_eq!(r.page.hit_done(Hit::CloseSave), Outcome::Saved(vec!["offline", "ai"]));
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
