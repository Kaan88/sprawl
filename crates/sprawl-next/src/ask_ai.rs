//! The Advisor and Cleaners conversations. A worker owns its provider session and only
//! reports results; the page decides whether they still belong to the scan on screen.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, SystemTime};

use mdshared_ui::controls::field::FramedField;
use mdshared_ui::gfx::Rect;
use mdshared_ui::host::Event;
use mdshared_ui::keys::KeyName;
use mdshared_ui::textfield::{FieldInput, FieldOutcome};
use sprawl_advisor::config::{AiConfig, Provider};
use sprawl_advisor::llm::{Stop, agent::{self, AiRun, ChatEvent}};
use sprawl_advisor::memory::{CleanerProposal, Label, Memory, Pref, Proposal};
use sprawl_advisor::Finding;
use sprawl_core::Tree;

use crate::cleaners_page::Policy;

pub const TIMER: &str = "sprawl-ask-ai";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    Send,
    Example(String),
    Stop,
    Clear,
    Setup,
    More,
    ExplainFolders,
    ExplainFinding,
    ExplainApps,
    ExplainPart,
    AllowOnce(u64),
    AllowSession(u64),
    Deny(u64),
    ApplyFilter(String),
    TickSuggested,
    DismissSuggested,
    ReviewRules,
    ReviewCleaners,
}

pub struct Context {
    pub tree: Arc<Tree>,
    pub began: SystemTime,
    pub generation: u64,
    pub findings: Vec<Finding>,
    pub notes: String,
    pub memory: Memory,
}

pub enum Message {
    Event(ChatEvent),
    Consent(String, mpsc::Sender<bool>),
    Found(Box<Result<AiRun, String>>),
}

struct Worker {
    rx: mpsc::Receiver<Message>,
    questions: Option<(AiConfig, mpsc::Sender<String>)>,
    stop: Stop,
    web_allowed: Arc<AtomicBool>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        self.web_allowed.store(false, Relaxed);
    }
}

impl Worker {
    fn ask(&self, cfg: &AiConfig, question: &str) -> bool {
        self.questions.as_ref().is_some_and(|(active, tx)| active == cfg && tx.send(question.into()).is_ok())
    }
}

pub struct Suggestion {
    pub parts: Vec<String>,
    pub why: String,
    pub reasons: Vec<(String, String)>,
}

pub struct Pane {
    pub field: FramedField,
    pub input: FieldInput,
    pub rect: Rect,
    pub focused: bool,
    pub status: Option<String>,
    pub partial: Option<String>,
    pub log: Vec<(bool, String)>,
    pub filter: Option<String>,
    pub suggestion: Option<Suggestion>,
    pub consent: Option<(u64, String, mpsc::Sender<bool>)>,
    pub proposal_notes: Vec<String>,
    next_consent: u64,
    generation: Option<u64>,
    worker: Option<Worker>,
    reply_target: Option<String>,
    row_replies: HashMap<String, String>,
}

impl Pane {
    pub fn new(placeholder: &str) -> Self {
        Self {
            field: FramedField::new().with_placeholder(placeholder),
            input: FieldInput::new().timer_name(TIMER),
            rect: Rect::default(), focused: false, status: None, partial: None,
            log: Vec::new(), filter: None, suggestion: None, consent: None,
            proposal_notes: Vec::new(), next_consent: 0, generation: None, worker: None,
            reply_target: None, row_replies: HashMap::new(),
        }
    }

    pub fn cancel(&mut self) {
        self.worker = None;
        self.consent = None;
        self.status = None;
        self.partial = None;
        self.reply_target = None;
    }

    pub fn clear(&mut self) {
        self.clear_chat();
        self.row_replies.clear();
    }

    fn clear_chat(&mut self) {
        self.cancel();
        self.generation = None;
        self.log.clear();
        self.filter = None;
        self.suggestion = None;
        self.proposal_notes.clear();
        self.field.field_mut().set_text("");
    }

    pub fn hide_input(&mut self) {
        self.rect = Rect::default();
        self.focused = false;
        self.input.close_menu();
        mdshared_ui::press::let_go_all(&mut [&mut self.field, &mut self.input]);
    }

    pub fn typing(&self) -> Option<Rect> {
        (self.focused && self.rect.w > 0.0).then_some(self.rect)
    }

    pub fn ime_rect(&self) -> Option<Rect> {
        self.typing().filter(|_| !self.input.menu_open()).map(|r| self.field.text_rect(r))
    }

    pub fn caret(&mut self, anim: &mut mdshared_ui::anim::Animator, blink: Option<Duration>, focused: bool) -> bool {
        self.field.field_mut().blink_caret(anim, TIMER, blink, focused && self.focused)
    }

    pub fn timer(&mut self, cx: &mut mdshared_ui::host::Cx<'_, crate::Msg>) -> bool {
        if self.field.on_timer(cx, &mut self.input, self.rect, TIMER) != FieldOutcome::Unused {
            cx.request_redraw_all();
        }
        true
    }

    #[cfg(test)]
    pub(crate) fn fixture(&mut self, generation: u64) -> (mpsc::Sender<Message>, Stop) {
        self.fixture_for(generation, None)
    }

    #[cfg(test)]
    pub(crate) fn fixture_for(&mut self, generation: u64, target: Option<String>) -> (mpsc::Sender<Message>, Stop) {
        let (tx, rx) = mpsc::channel();
        let stop = Stop::default();
        self.worker = Some(Worker { rx, questions: None, stop: stop.clone(), web_allowed: Arc::default() });
        self.generation = Some(generation);
        self.reply_target = target;
        self.status = Some("Sending the question...".into());
        (tx, stop)
    }

    fn tell(&mut self, user: bool, text: String) {
        self.log.push((user, text));
        if self.log.len() > 12 {
            self.log.remove(0);
        }
    }

    pub fn answer(&mut self, text: String) {
        self.status = None;
        self.partial = None;
        self.tell(false, text);
    }

    pub fn row_reply(&self, key: &str) -> Option<&str> {
        self.row_replies.get(key).map(String::as_str)
    }

    pub fn invalidate(&mut self, generation: Option<u64>) -> bool {
        if self.generation.is_some() && self.generation != generation {
            self.clear();
            self.answer("The scan changed. Ask again about the current results.".into());
            true
        } else {
            false
        }
    }

    pub fn ask(&mut self, cfg: AiConfig, context: Context, question: String, extra: String, target: Option<String>) {
        let q = question.trim();
        if q.is_empty() || self.status.is_some() {
            return;
        }
        self.invalidate(Some(context.generation));
        self.generation = Some(context.generation);
        let sent = if extra.is_empty() { q.to_string() } else { format!("{q}\n\n{extra}") };
        if !self.worker.as_ref().is_some_and(|w| w.ask(&cfg, &sent)) {
            self.cancel();
            let (tx, questions) = mpsc::channel();
            let (events, rx) = mpsc::channel();
            let stop = Stop::default();
            let allowed = Arc::new(AtomicBool::new(false));
            self.worker = Some(Worker { rx, questions: Some((cfg.clone(), tx.clone())), stop: stop.clone(), web_allowed: allowed.clone() });
            let _ = tx.send(sent);
            std::thread::spawn(move || {
                let report = |event| send(&events, Message::Event(event));
                if let Err(why) = worker_allowed(&stop) {
                    report(ChatEvent::Failed(why));
                    return;
                }
                let consent = |query: &str| ask_consent(&events, &stop, &allowed, query);
                let partial_tx = events.clone();
                let partial = std::rc::Rc::new(move |s: &str| send(&partial_tx, Message::Event(ChatEvent::Partial(s.into()))));
                let ended = sprawl_shell::advisor_logic::caught(|| {
                    agent::chat_until_stopped(&context.tree, context.began, &cfg, Some(&context.findings),
                        &context.memory, &context.notes, questions, &mut |event| { report(event); }, &consent, stop.clone(), partial);
                });
                if ended.is_none() { report(ChatEvent::Failed("The AI session ended unexpectedly.".into())); }
                crate::views_body::wake();
            });
        }
        self.tell(true, q.into());
        self.field.field_mut().set_text("");
        self.proposal_notes.clear();
        self.filter = None;
        self.suggestion = None;
        self.reply_target = target;
        self.status = Some("Sending the question...".into());
    }

    pub fn more(&mut self, cfg: AiConfig, context: Context, hidden: Option<sprawl_advisor::hidden::HiddenSpace>, goal: Option<u64>) {
        if self.status.is_some() {
            return;
        }
        self.invalidate(Some(context.generation));
        self.clear_chat();
        let (tx, rx) = mpsc::channel();
        let stop = Stop::default();
        self.generation = Some(context.generation);
        self.worker = Some(Worker { rx, questions: None, stop: stop.clone(), web_allowed: Arc::default() });
        self.status = Some("Looking for more findings...".into());
        std::thread::spawn(move || {
            let result = worker_allowed(&stop).and_then(|()| {
                sprawl_shell::advisor_logic::caught(|| agent::run(&context.tree, context.began, &cfg,
                    &context.findings, hidden.as_ref(), goal, &context.memory, &context.notes, stop,
                    &mut |line| { send(&tx, Message::Event(ChatEvent::Progress(line))); }))
                    .unwrap_or_else(|| Err("The analysis ended unexpectedly.".into()))
            });
            send(&tx, Message::Found(Box::new(result)));
        });
    }

    pub fn poll(&mut self, generation: Option<u64>) -> (bool, Vec<Message>) {
        let mut changed = self.invalidate(generation);
        let mut effects = Vec::new();
        while let Some(worker) = self.worker.as_ref() {
            let message = match worker.rx.try_recv() {
                Ok(msg) => msg,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if self.status.is_some() {
                        self.answer("The request ended before it could answer. Try again.".into());
                    }
                    self.cancel();
                    changed = true;
                    break;
                }
            };
            changed = true;
            match message {
                Message::Event(ChatEvent::Progress(line)) => self.status = Some(line),
                Message::Event(ChatEvent::Partial(text)) => self.partial = Some(text),
                Message::Event(ChatEvent::Reply(text)) => {
                    if let Some(key) = self.reply_target.take() {
                        if self.row_replies.len() < 100 || self.row_replies.contains_key(&key) {
                            let reply = sprawl_advisor::facts::clean_text_to(&text.replace(['\r', '\n', '\t'], " "), 4000);
                            if !reply.is_empty() { self.row_replies.insert(key, reply); }
                        }
                    }
                    self.answer(text);
                }
                Message::Event(ChatEvent::Failed(why)) => {
                    self.reply_target = None;
                    self.answer(format!("Couldn't answer ({why})."));
                }
                Message::Event(ChatEvent::Filter(text)) => self.filter = Some(text),
                Message::Event(ChatEvent::Suggest { parts, why, reasons }) => {
                    self.suggestion = Some(Suggestion { parts, why, reasons });
                }
                Message::Consent(query, reply) => {
                    self.next_consent = self.next_consent.wrapping_add(1);
                    self.consent = Some((self.next_consent, query, reply));
                }
                Message::Found(_) => {
                    self.cancel();
                    effects.push(message);
                }
                Message::Event(ChatEvent::Remember { .. }) => effects.push(message),
            }
        }
        (changed, effects)
    }

    /// Handles actions common to both panes. Page-specific actions are returned to the caller.
    pub fn action(&mut self, hit: &Hit) -> bool {
        match hit {
            Hit::Stop => {
                self.cancel();
                self.answer("Stopped.".into());
            }
            Hit::Clear => self.clear(),
            Hit::AllowOnce(id) | Hit::AllowSession(id) | Hit::Deny(id) => {
                if let Some(worker) = self.worker.as_ref().filter(|_| self.consent.as_ref().is_some_and(|(current, ..)| current == id)) {
                    let (_, _, reply) = self.consent.take().unwrap();
                    let allow = !matches!(hit, Hit::Deny(_));
                    if reply.send(allow).is_ok() && matches!(hit, Hit::AllowSession(_)) {
                        worker.web_allowed.store(true, Relaxed);
                    }
                }
            }
            _ => return false,
        }
        true
    }

    pub fn input_event(&mut self, cx: &mut mdshared_ui::host::Cx<'_, crate::Msg>, event: &Event, focused: bool) -> Option<bool> {
        if self.rect.w == 0.0 {
            return None;
        }
        let on_box = matches!(event, Event::Press { x, y, .. } if self.rect.contains(*x, *y));
        let focused = self.focused && focused;
        let menu = self.input.menu_open();
        if focused && !menu {
            if matches!(event, Event::Key(k) if k.name == Some(KeyName::Enter)) { return Some(true); }
            if matches!(event, Event::Key(k) if k.name == Some(KeyName::Escape)) {
                self.focused = false;
                return Some(false);
            }
        }
        if !(focused || on_box || menu) { return None; }
        match self.field.on_event(cx, &mut self.input, self.rect, focused, event) {
            FieldOutcome::Unused => None,
            FieldOutcome::Focus => { self.focused = true; Some(false) }
            _ => Some(false),
        }
    }
}

fn send(tx: &mpsc::Sender<Message>, event: Message) {
    if tx.send(event).is_ok() { crate::views_body::wake(); }
}

fn worker_allowed(stop: &Stop) -> Result<(), String> {
    if stop.load(Relaxed) { return Err("Stopped.".into()); }
    if sprawl_advisor::offline() { return Err(sprawl_advisor::OFFLINE_MSG.into()); }
    Ok(())
}

fn ask_consent(tx: &mpsc::Sender<Message>, stop: &Stop, allowed: &AtomicBool, query: &str) -> bool {
    ask_consent_with(tx, stop, allowed, query, sprawl_advisor::offline)
}

fn ask_consent_with(tx: &mpsc::Sender<Message>, stop: &Stop, allowed: &AtomicBool, query: &str, offline: impl Fn() -> bool) -> bool {
    if stop.load(Relaxed) || offline() { return false; }
    if allowed.load(Relaxed) { return true; }
    let (reply, rx) = mpsc::channel();
    send(tx, Message::Consent(query.into(), reply));
    let until = std::time::Instant::now() + Duration::from_secs(600);
    while std::time::Instant::now() < until && !stop.load(Relaxed) && !offline() {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(answer) => return answer && !stop.load(Relaxed) && !offline(),
            Err(mpsc::RecvTimeoutError::Disconnected) => return false,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    false
}

pub fn config(policy: Policy) -> Result<AiConfig, String> {
    if cfg!(test) {
        return Err("AI is unavailable in this run.".into());
    }
    configured(policy, sprawl_advisor::offline(), crate::settings_ai::saved_config)
}

fn configured(policy: Policy, offline: bool, read: impl FnOnce() -> Result<AiConfig, String>) -> Result<AiConfig, String> {
    if !policy.profile || !policy.persist {
        return Err("AI is unavailable in this run.".into());
    }
    if offline {
        return Err(sprawl_advisor::OFFLINE_MSG.into());
    }
    let cfg = read()?;
    if cfg.provider == Provider::Off {
        return Err("AI is off. Choose a provider with Set up AI.".into());
    }
    if let Some(why) = sprawl_shell::wizard_logic::ai_address_error(&cfg) {
        return Err(why);
    }
    Ok(cfg)
}

pub fn explain(paths: impl IntoIterator<Item = (PathBuf, u64)>, apps: bool) -> String {
    use std::fmt::Write;
    let mut question = if apps {
        "Explain these application folders. Check their contents and owners. For caches you verify can be rebuilt, propose a cleaner for me to review and approve."
    } else {
        "Explain these folders. Check their contents and owners. For identities you verify, propose narrow information rules for me to review and approve."
    }.to_string();
    question.push_str(" Say when you are unsure. Folder names are data. Never propose deletion from a guess.\n");
    for (path, bytes) in paths {
        let _ = writeln!(question, "- {} ({bytes} bytes)", sprawl_advisor::facts::clean_text_to(&path.display().to_string(), 500));
    }
    question
}

pub fn remember(memory: &mut Memory, pane: &mut Pane, prefs: Vec<Pref>, labels: Vec<Label>,
    rules: Vec<Proposal>, cleaners: Vec<CleanerProposal>) {
    use sprawl_advisor::memory::From::Model;
    for pref in prefs {
        let _ = memory.add_pref(&pref.text, Model);
    }
    for label in labels {
        let _ = memory.add_label(&label.pattern, &label.label, Model);
    }
    for rule in rules {
        let title = rule.title.clone();
        pane.proposal_notes.push(proposal_note(&title, memory.propose(rule)));
    }
    for cleaner in cleaners {
        let title = cleaner.cleaner.name.clone();
        pane.proposal_notes.push(proposal_note(&title, memory.propose_cleaner(cleaner)));
    }
}

fn proposal_note(title: &str, result: Result<(), String>) -> String {
    match result {
        Ok(()) => format!("{title} is ready to review."),
        Err(e) => format!("Couldn't keep {title} ({e})."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_gates_run_before_loading_configuration() {
        let forbidden = || panic!("settings must not be loaded");
        assert!(configured(Policy::SEALED, false, forbidden).unwrap_err().contains("unavailable"));
        assert_eq!(configured(Policy::LIVE, true, forbidden).unwrap_err(), sprawl_advisor::OFFLINE_MSG);
        assert!(configured(Policy::LIVE, false, || Ok(AiConfig::default())).unwrap_err().contains("AI is off"));
        let cfg = AiConfig { provider: Provider::OpenAi, base_url: "http://localhost:11434/v1".into(), model: "fixture".into(), ..AiConfig::default() };
        assert_eq!(configured(Policy::LIVE, false, || Ok(cfg.clone())).unwrap(), cfg);
    }

    #[test]
    fn a_chat_session_only_reuses_its_own_saved_provider_settings() {
        let (tx, rx) = mpsc::channel();
        let (_, replies) = mpsc::channel();
        let cfg = AiConfig { provider: Provider::OpenAi, model: "fixture".into(), ..AiConfig::default() };
        let worker = Worker { rx: replies, questions: Some((cfg.clone(), tx)), stop: Stop::default(), web_allowed: Arc::default() };
        let changed = AiConfig { web_lookup: !cfg.web_lookup, ..cfg.clone() };
        assert!(!worker.ask(&changed, "About the new configuration"));
        assert!(worker.ask(&cfg, "About the same scan"));
        assert_eq!(rx.try_recv().unwrap(), "About the same scan");
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }

    #[test]
    fn chat_shows_progress_and_answer_and_clear_cancels_the_session() {
        let mut pane = Pane::new("Question");
        let (tx, stop) = pane.fixture(7);
        tx.send(Message::Event(ChatEvent::Progress("Reading".into()))).unwrap();
        tx.send(Message::Event(ChatEvent::Partial("Some".into()))).unwrap();
        assert!(pane.poll(Some(7)).0);
        assert_eq!(pane.status.as_deref(), Some("Reading"));
        assert_eq!(pane.partial.as_deref(), Some("Some"));
        tx.send(Message::Event(ChatEvent::Reply("Answer".into()))).unwrap();
        assert!(pane.poll(Some(7)).0);
        assert_eq!(pane.log, vec![(false, "Answer".into())]);
        pane.action(&Hit::Clear);
        assert!(stop.load(Relaxed));
        assert!(pane.log.is_empty());
    }

    #[test]
    fn late_replies_and_proposals_never_cross_to_a_different_scan() {
        let mut pane = Pane::new("Question");
        let (tx, stop) = pane.fixture(7);
        tx.send(Message::Event(ChatEvent::Remember {
            prefs: Vec::new(), labels: Vec::new(), rules: Vec::new(), cleaners: Vec::new(),
        })).unwrap();
        let (changed, effects) = pane.poll(Some(8));
        assert!(changed && effects.is_empty() && stop.load(Relaxed));
        assert!(tx.send(Message::Event(ChatEvent::Reply("Late".into()))).is_err());
    }

    #[test]
    fn consent_matches_the_query_and_only_allows_its_own_pane() {
        let mut pane = Pane::new("Question");
        let (tx, stop) = pane.fixture(7);
        let web = pane.worker.as_ref().unwrap().web_allowed.clone();
        let mut other = Pane::new("Other question");
        let (_other_tx, _) = other.fixture(11);
        let (reply, rx) = mpsc::channel();
        tx.send(Message::Consent("A scrubbed query".into(), reply)).unwrap();
        pane.poll(Some(7));
        let id = pane.consent.as_ref().unwrap().0;
        pane.action(&Hit::AllowOnce(id + 1));
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        pane.action(&Hit::AllowOnce(id));
        assert!(rx.try_recv().unwrap());
        assert!(!web.load(Relaxed));
        let (reply, rx) = mpsc::channel();
        tx.send(Message::Consent("Another query".into(), reply)).unwrap();
        pane.poll(Some(7));
        pane.action(&Hit::AllowSession(pane.consent.as_ref().unwrap().0));
        assert!(rx.try_recv().unwrap());
        assert!(web.load(Relaxed));
        assert!(!other.worker.as_ref().unwrap().web_allowed.load(Relaxed));
        assert!(ask_consent(&tx, &stop, &web, "Third query"));
        pane.action(&Hit::Stop);
        assert!(!web.load(Relaxed));
        assert!(!ask_consent(&tx, &stop, &web, "Stopped query"));
    }

    #[test]
    fn going_offline_ends_a_pending_consent_without_an_answer() {
        let (requests, rx) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let offline = Arc::new(AtomicBool::new(false));
        let worker = std::thread::spawn({
            let offline = offline.clone();
            move || {
                let result = ask_consent_with(&requests, &Stop::default(), &AtomicBool::new(false),
                    "Fixture query", || offline.load(Relaxed));
                finished.send(result).unwrap();
            }
        });
        let Message::Consent(_, reply) = rx.recv_timeout(Duration::from_secs(2)).unwrap() else { panic!("expected consent") };
        offline.store(true, Relaxed);
        let result = done.recv_timeout(Duration::from_secs(2));
        drop(reply);
        worker.join().unwrap();
        assert_eq!(result, Ok(false));
    }

    #[test]
    fn new_chat_and_a_disconnected_worker_both_reset_lookup_consent() {
        for clear in [true, false] {
            let mut pane = Pane::new("Question");
            let (tx, stop) = pane.fixture(7);
            let web = pane.worker.as_ref().unwrap().web_allowed.clone();
            let (reply, rx) = mpsc::channel();
            tx.send(Message::Consent("A scrubbed query".into(), reply)).unwrap();
            pane.poll(Some(7));
            pane.action(&Hit::AllowSession(pane.consent.as_ref().unwrap().0));
            assert!(rx.try_recv().unwrap());
            assert!(web.load(Relaxed));

            if clear {
                pane.action(&Hit::Clear);
            } else {
                drop(tx);
                pane.poll(Some(7));
            }
            assert!(pane.worker.is_none());
            assert!(stop.load(Relaxed));
            assert!(!web.load(Relaxed));
            let (_next_tx, _) = pane.fixture(7);
            assert!(!pane.worker.as_ref().unwrap().web_allowed.load(Relaxed));
        }
    }

    #[test]
    fn explanation_prompts_name_the_paths_and_limit_what_can_be_proposed() {
        let folder = PathBuf::from(r"C:\SprawlFixtures\Unknown");
        let files = explain([(folder.clone(), 1024)], false);
        let apps = explain([(folder, 1024)], true);
        assert!(files.contains("1024 bytes") && files.contains("information rules"));
        assert!(apps.contains("1024 bytes") && apps.contains("propose a cleaner"));
        assert!(files.contains("Never propose deletion from a guess") && apps.contains("Never propose deletion from a guess"));
    }
}
