//! The GUI side of the authenticated per-user MCP pipe. Only this module hands the shared
//! MCP dispatcher the current scan, published advice and memory, or permission to read disk.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime};

use sprawl_advisor::facts::Facts;
use sprawl_advisor::mcp::{answer_bridge_cancellable, bridge_request_options, bridge_work, BridgeKind, Workers};
use sprawl_advisor::mcp_cancel::Cancel;
use sprawl_advisor::mcp_scan::{Index, GATHERING_FACTS, PREPARATION_FAILED};
use sprawl_advisor::memory::Memory;
use sprawl_advisor::pipe::Server;
use sprawl_core::Tree;
use sprawl_shell::advisor_report::Report;

pub(crate) const DISK_PERMISSION: &str = "adminMcpDisk";
pub(crate) const PIPE_BUSY: &str = "Sprawl couldn't release its connection to Claude Code. Try again.";

/// The whole scan underlying the map and the window state that chooses what to publish.
pub(crate) struct Display<'a> {
    pub tree: Option<&'a Arc<Tree>>,
    pub began: Option<SystemTime>,
    pub scanning: bool,
    pub filtered: bool,
    pub cleaners: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReportStamp {
    pub generation: u64,
    pub advisor: u64,
    pub cleaners: u64,
}

struct Published {
    stamp: ReportStamp,
    text: String,
    found: Vec<sprawl_advisor::Finding>,
    facts: Arc<Facts>,
}

#[derive(Default)]
struct Shared {
    tree: Weak<Tree>,
    map_tree: Weak<Tree>,
    revision: u64,
    scan_before: Option<SystemTime>,
    report: Option<Arc<Published>>,
    memory: Arc<Memory>,
    filters: Vec<(u64, Weak<Tree>, PendingFilter)>,
    filter_blocked: bool,
    scanning: bool,
}

struct PendingFilter {
    text: String,
    cancel: Arc<Cancel>,
    until: Instant,
}

fn same_tree(weak: &Weak<Tree>, tree: Option<&Arc<Tree>>) -> bool {
    match (weak.upgrade(), tree) {
        (Some(a), Some(b)) => Arc::ptr_eq(&a, b),
        (None, None) => true,
        _ => false,
    }
}

impl Shared {
    fn tree(&mut self, tree: Option<&Arc<Tree>>, before: Option<SystemTime>, map: Option<&Arc<Tree>>) -> bool {
        let time = before.filter(|_| tree.is_some());
        let changed = !same_tree(&self.tree, tree) || self.scan_before != time;
        self.map_tree = map.map(Arc::downgrade).unwrap_or_default();
        if changed {
            self.revision = self.revision.wrapping_add(1);
            self.tree = tree.map(Arc::downgrade).unwrap_or_default();
            self.scan_before = time;
            self.report = None;
            self.filters.clear();
        }
        changed
    }

    fn queue_filter(&mut self, revision: u64, tree: Option<&Arc<Tree>>, filter: PendingFilter) -> bool {
        if self.revision != revision || !same_tree(&self.tree, tree) || !same_tree(&self.map_tree, tree) {
            return false;
        }
        self.filters.push((revision, tree.map(Arc::downgrade).unwrap_or_default(), filter));
        true
    }

    fn take_filters(&mut self, map: Option<&Arc<Tree>>) -> Vec<String> {
        let filters = std::mem::take(&mut self.filters);
        if self.filter_blocked { return Vec::new(); }
        filters.into_iter().filter_map(|(revision, tree, filter)|
            (revision == self.revision && same_tree(&tree, map) &&
                !filter.cancel.stopped() && Instant::now() < filter.until).then_some(filter.text)).collect()
    }
}

/// The data stays with the window when it gives up the pipe while Setup runs.
pub(crate) struct Bridge {
    state: Arc<Mutex<Shared>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    memory_stamp: Option<(u64, u64)>,
    runtime: Arc<Runtime>,
    listener: Option<Server>,
    cleaner_figures: (u64, u64),
    cleaner_ticks: std::collections::HashSet<String>,
    cleaner_revision: u64,
}

impl Bridge {
    pub(crate) fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            state: Arc::new(Mutex::new(Shared::default())), wake: Arc::new(wake), memory_stamp: None,
            runtime: Arc::new(Runtime::new()), listener: None,
            cleaner_figures: (0, 0), cleaner_ticks: Default::default(), cleaner_revision: 0,
        }
    }

    pub(crate) fn stop(&mut self) -> bool {
        let stopped = self.listener.as_mut().is_none_or(|listener| listener.stop(Duration::from_secs(2)));
        self.state.lock().unwrap_or_else(|e| e.into_inner()).filters.clear();
        stopped
    }

    /// Only the first window can own the protected per-user pipe.
    pub(crate) fn start(&mut self) {
        if self.listener.as_ref().is_some_and(|listener| !listener.stopping()) {
            return;
        }
        let request = self.request_handler();
        self.listener = Some(Server::start(self.listener.take(), request, |e| {
            if let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("Sprawl")) {
                let msg = format!("The MCP bridge couldn't start in this window ({e}). Another Sprawl window or another program may hold the pipe.\n");
                let _ = sprawl_advisor::write_local(&dir.join("bridge.log"), msg.as_bytes(), true);
            }
        }));
    }

    fn request_handler(&self) -> impl FnMut(&str, bool, &Arc<AtomicBool>) -> String + Send + 'static {
        let (runtime, state, wake) = (self.runtime.clone(), self.state.clone(), self.wake.clone());
        move |line, elevated, stop| runtime.request(&state, &wake, line, elevated, stop)
    }

    pub(crate) fn cleaners_revision(&mut self, cleanup: &sprawl_shell::cleanup_logic::Cleanup, recycle: bool, memory: u64) -> u64 {
        let figures = (cleanup.figures_key(recycle), memory);
        let ticks = cleanup.ticked();
        if self.cleaner_figures != figures || self.cleaner_ticks != *ticks {
            self.cleaner_figures = figures;
            self.cleaner_ticks.clone_from(ticks);
            self.cleaner_revision = self.cleaner_revision.wrapping_add(1);
        }
        self.cleaner_revision
    }

    pub(crate) fn publish(
        &mut self, display: &Display<'_>, tree: Option<&Arc<Tree>>, began: Option<SystemTime>,
        report: Option<(&Report, ReportStamp)>, cleaners_text: impl FnOnce(&Report) -> String,
        memory: Option<(&Memory, (u64, u64))>,
    ) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.tree(tree, began, display.tree);
        state.scanning = display.scanning;
        let old_stamp = state.report.as_ref().map(|r| r.stamp);
        let new_stamp = report.map(|(_, stamp)| stamp);
        let memory = memory.filter(|(_, stamp)| self.memory_stamp != Some(*stamp));
        if old_stamp == new_stamp && memory.is_none() {
            return;
        }
        // Prepare copies outside the lock. A query takes a complete report and memory snapshot.
        drop(state);
        let report = (old_stamp != new_stamp).then(|| report.map(|(r, stamp)| {
            let on_map = tree.zip(display.tree).is_some_and(|(a, b)| Arc::ptr_eq(a, b));
            let source = if display.cleaners && !on_map {
                "(From Cleaners' own read. The map shows a different scan.)\n\n"
            } else { "" };
            let findings = if r.findings.is_empty() { String::new() } else { sprawl_advisor::mcp::findings_list(&r.findings) };
            let text = format!("{source}{findings}{}{source}{}", sprawl_advisor::mcp::CLEANERS_MARK, cleaners_text(r));
            Arc::new(Published { stamp, text, found: r.findings.clone(), facts: r.facts.clone() })
        }));
        let memory = memory.map(|(value, stamp)| {
            self.memory_stamp = Some(stamp);
            Arc::new(value.clone())
        });
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(report) = report {
            state.report = report;
        }
        if let Some(memory) = memory {
            state.memory = memory;
        }
    }

    /// Recheck the UI's actual scan before delivering a filter to its field.
    pub(crate) fn take_filters(&self, map: Option<&Arc<Tree>>) -> Vec<String> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).take_filters(map)
    }

    pub(crate) fn block_filters(&self, blocked: bool) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.filter_blocked = blocked;
        if blocked { state.filters.clear(); }
    }
}

fn disk_allowed(client_elevated: bool, elevation: impl FnOnce() -> std::io::Result<bool>, allowed: impl FnOnce() -> bool) -> bool {
    client_elevated || matches!(elevation(), Ok(false)) || allowed()
}

fn error(text: &str) -> String {
    serde_json::json!({"ok": false, "text": text}).to_string()
}

/// Cleaners as published by the app. Read the report and cached counts only.
pub(crate) fn cleaners_text(tree: &Arc<Tree>, r: &Report, cl: &crate::cleaners_page::CleanersPage) -> String {
    use std::fmt::Write;
    use sprawl_advisor::cleaners::{Class, Presence};
    use sprawl_shell::cleanup_logic::key;
    use sprawl_shell::cleaners_rows::{cleaner_layout, part_true};
    use sprawl_shell::format::plural;
    use crate::listing::size;

    let empty = sprawl_shell::cleanup_logic::Cleanup::default();
    let cleanup = if cl.cleanup.bound_to(Some(tree.clone()), Some((&r.findings, &r.privacy, &r.catalogue))) {
        &cl.cleanup
    } else {
        &empty
    };
    let mut text = String::new();
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    for cleaner in cleaner_layout(r).into_iter().filter(|c| c.presence == Presence::InScan) {
        let parts: Vec<_> = cleaner.parts.iter().filter(|p| p.bytes(r) > 0).map(|p| {
            let (bytes, counted) = part_true(r, p, |f| cleanup.review_size(f, cl.recycle_on));
            (p, bytes, counted)
        }).collect();
        if parts.is_empty() {
            continue;
        }
        let total = parts.iter().map(|(_, bytes, _)| bytes).sum();
        let _ = writeln!(text, "## {} ({})", cleaner.name, size(total));
        for (p, bytes, counted) in parts {
            let ticked = p.findings.iter().any(|&i| cleanup.ticked().contains(&key(&r.findings[i].path)));
            let amount = if counted { format!("{} would go now (counted)", size(bytes)) }
                else { format!("up to {} (the actual size may be much less)", size(bytes)) };
            let kind = if p.info { "tip: Sprawl doesn't clean it".to_string() }
                else if p.class == Class::Privacy { "privacy: never suggest".to_string() }
                else { format!("{:?}", p.risk) };
            let _ = write!(text, "- {}: {amount} [{kind}] [id: {}]{}", p.title, p.key, if ticked { " (ticked)" } else { "" });
            if let Some((bytes, when)) = cl.memory.freed.get(&p.key) {
                let days = now.saturating_sub(*when) / 86_400;
                let _ = write!(text, ", freed {} when cleaned {} ago", size(*bytes), plural(days, "day"));
            }
            if !p.cost.is_empty() {
                let _ = write!(text, ". If it goes: {}", p.cost);
            }
            text.push('\n');
        }
    }
    if text.is_empty() {
        text = "No cleaner has anything here now.\n".into();
    }
    if !cl.memory.declined_parts.is_empty() {
        let _ = writeln!(text, "\nThe user turned these down before; don't suggest them: {}", cl.memory.declined_parts.join(", "));
    }
    text + "\nRead-only: the user ticks parts in Sprawl's Cleaners tab and presses Clean up. Suggest from the counted sizes.\n"
}

/// These limits and scan IDs belong to the window, across listener handoffs.
struct Runtime {
    facts: Arc<Mutex<FactsCache>>,
    workers: Workers,
    controls: Workers,
    preparers: Workers,
    index: Arc<Index>,
}

impl Runtime {
    fn new() -> Self {
        let preparers = Workers::new(2);
        Self {
            facts: Arc::default(), workers: Workers::new(4), controls: Workers::new(2),
            index: Arc::new(Index::for_app(false).with_facts_workers(preparers.clone())), preparers,
        }
    }

    fn request(&self, state: &Arc<Mutex<Shared>>, wake: &Arc<dyn Fn() + Send + Sync>, line: &str, client_elevated: bool, stop: &Arc<AtomicBool>) -> String {
        let received = Instant::now();
        let (cancel, kind, wait) = match bridge_request_options(line) {
            Ok(req) => req,
            Err(e) => return error(&e),
        };
        cancel.stop_with(stop.clone());
        let until = received + wait;
        let (line, index, facts, preparers) = (line.to_string(), self.index.clone(), self.facts.clone(), self.preparers.clone());
        let (state, wake) = (state.clone(), wake.clone());
        let pool = if kind == BridgeKind::ScanControl { &self.controls } else { &self.workers };
        bridge_work(pool, cancel, until,
            move || disk_allowed(client_elevated, sprawl_core::elevation, || sprawl_shell::admin_store::get(DISK_PERMISSION)),
            move |disk, work| {
                let view = (kind == BridgeKind::Query).then(|| View::current(&state));
                let cached = match &view {
                    Some(view) if disk && view.report.is_none() => match FactsCache::reserve(&facts, view.tree.as_ref()) {
                        Ok(Some(FactsPrep::Ready(facts))) => Some(facts),
                        Ok(Some(FactsPrep::Gather(job))) => {
                            if let Err(e) = preparers.spawn(move || job.gather(&state)) { return error(&e); }
                            return error(GATHERING_FACTS);
                        }
                        Ok(None) => None,
                        Err(e) => return error(e),
                    },
                    _ => None,
                };
                answer(&state, &line, disk, view, &index, cached, work, until, &*wake)
            }).unwrap_or_else(|e| error(&e))
    }
}

#[derive(Default)]
struct FactsCache {
    ready: Option<(Weak<Tree>, GatheredFacts)>,
    gathering: Vec<Weak<Tree>>,
}

type GatheredFacts = Result<Arc<Facts>, &'static str>;

enum FactsPrep { Ready(Arc<Facts>), Gather(FactsJob) }

impl FactsCache {
    fn reserve(cache: &Arc<Mutex<Self>>, tree: Option<&Arc<Tree>>) -> Result<Option<FactsPrep>, &'static str> {
        let Some(tree) = tree else { return Ok(None); };
        let mut state = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, result)) = state.ready.as_ref().filter(|(weak, _)| same_tree(weak, Some(tree))) {
            return result.clone().map(|facts| Some(FactsPrep::Ready(facts)));
        }
        let weak = Arc::downgrade(tree);
        if state.gathering.iter().any(|pending| pending.ptr_eq(&weak)) {
            return Err(GATHERING_FACTS);
        }
        state.gathering.push(weak);
        Ok(Some(FactsPrep::Gather(FactsJob { tree: tree.clone(), cache: cache.clone() })))
    }
}

struct FactsJob { tree: Arc<Tree>, cache: Arc<Mutex<FactsCache>> }

impl FactsJob {
    fn gather(self, state: &Mutex<Shared>) {
        self.gather_with(state, |tree| {
            let mut facts = Facts::gather();
            facts.attach_usage(tree);
            facts
        });
    }

    fn gather_with(self, view: &Mutex<Shared>, gather: impl FnOnce(&Tree) -> Facts) {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| gather(&self.tree)))
            .map(Arc::new).map_err(|_| PREPARATION_FAILED);
        // An old worker must not evict the current tree's facts (or error) on late completion.
        let view = view.lock().unwrap_or_else(|e| e.into_inner());
        if same_tree(&view.tree, Some(&self.tree)) {
            self.cache.lock().unwrap_or_else(|e| e.into_inner()).ready = Some((Arc::downgrade(&self.tree), result));
        }
    }
}

impl Drop for FactsJob {
    fn drop(&mut self) {
        let weak = Arc::downgrade(&self.tree);
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).gathering.retain(|pending| !pending.ptr_eq(&weak));
    }
}

struct View {
    tree: Option<Arc<Tree>>,
    revision: u64,
    scan_before: Option<SystemTime>,
    report: Option<Arc<Published>>,
    memory: Arc<Memory>,
}

impl View {
    fn current(state: &Mutex<Shared>) -> Self {
        let s = state.lock().unwrap_or_else(|e| e.into_inner());
        Self { tree: s.tree.upgrade(), revision: s.revision, scan_before: s.scan_before,
            report: s.report.clone(), memory: s.memory.clone() }
    }
}

#[allow(clippy::too_many_arguments)]
fn answer(state: &Mutex<Shared>, line: &str, disk: bool, view: Option<View>, index: &Index, cached: Option<Arc<Facts>>, cancel: Arc<Cancel>, until: Instant, wake: &dyn Fn()) -> String {
    let Some(View { tree, revision, scan_before, report, memory }) = view else {
        let scanning = state.lock().unwrap_or_else(|e| e.into_inner()).scanning;
        // Diagnostic runs never start a bridge. The shared index still checks the History
        // preference when deciding whether to save a background scan.
        index.set_app_state(scanning, true);
        return answer_bridge_cancellable(line, None, None, None, &Memory::default(), "", None, index, disk, &mut |_| {}, cancel, until);
    };
    let report_facts = report.as_ref().map(|r| r.facts.as_ref());
    let scoped;
    let facts = if disk {
        report_facts.or(cached.as_deref())
    } else {
        scoped = report_facts.zip(tree.as_deref()).map(|(f, t)| f.scoped_to(t));
        scoped.as_ref()
    };
    let (text, found) = report.as_ref().map_or(("", None), |r| (r.text.as_str(), Some(r.found.as_slice())));
    let mut wanted = None;
    let out = answer_bridge_cancellable(line, tree.as_deref(), scan_before, facts, &memory, text, found, index, disk, &mut |x| wanted = Some(x), cancel.clone(), until);
    if let Some(filter) = wanted {
        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
        if cancel.stopped() { return error("Sprawl cancelled the request."); }
        if Instant::now() >= until { return error("Sprawl's window ran out of time answering. Try again."); }
        if s.filter_blocked { return error("Close the review in Sprawl before applying a filter."); }
        if !s.queue_filter(revision, tree.as_ref(), PendingFilter { text: filter, cancel, until }) {
            return error("The requested scan differs from the scan displayed on the map.");
        }
        drop(s);
        wake();
    }
    out
}

#[cfg(test)]
mod context_tests {
    use super::*;
    use serde_json::{json, Value};
    use std::time::Duration;

    fn tree() -> Arc<Tree> { Arc::new(Tree { volumes: Vec::new(), root_path: r"C:\Data".into(), nodes: vec![sprawl_core::Node { is_dir: true, ..Default::default() }], errors: 0, method: sprawl_core::ScanMethod::Walk }) }

    impl From<&str> for PendingFilter {
        fn from(text: &str) -> Self {
            Self { text: text.into(), cancel: Arc::default(), until: Instant::now() + Duration::from_secs(10) }
        }
    }

    #[test]
    fn a_hidden_report_cannot_use_the_other_trees_ticks() {
        use crate::clean_flow::tests::{finding, report};
        use sprawl_advisor::{clean::Action, finding::{Risk, Source}};
        use sprawl_shell::cleanup_logic::{key, SelectionContext};
        let source = tree();
        let other = tree();
        let mut f = finding("cache", Risk::Green, Action::Clear { days: 0 });
        f.source = Source::Rule(sprawl_advisor::chromium::ID.into());
        let report = report(vec![f], vec![]);
        let mut cl = crate::cleaners_page::CleanersPage::with_policy(crate::cleaners_page::Policy::SEALED);
        let context = |source| SelectionContext::new(source, report.findings.clone(), report.privacy.clone(), report.catalogue.clone());
        cl.cleanup.accept_context(Some(context(&other)));
        cl.cleanup.toggle(key(&report.findings[0].path));
        let text = cleaners_text(&source, &report, &cl);
        assert!(text.contains("cache") && !text.contains("(ticked)"), "{text}");
        cl.cleanup.accept_context(Some(context(&source)));
        assert!(cleaners_text(&source, &report, &cl).contains("(ticked)"));
    }

    #[test]
    fn replacement_listener_shares_the_query_budget() {
        let bridge = Bridge::new(|| {});
        let mut first = bridge.request_handler();
        let mut restarted = bridge.request_handler();
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        for _ in 0..4 {
            let gate = gate.clone();
            bridge.runtime.workers.spawn(move || { let _ = gate.lock().unwrap().recv(); }).unwrap();
        }
        let request = json!({"tool": "findings", "input": {}}).to_string();
        let stopping = Arc::new(AtomicBool::new(false));
        let refused = first(&request, true, &stopping);
        assert!(refused.contains("busy"), "{refused}");
        assert_eq!(restarted(&request, true, &stopping), refused);
        drop(release);
        assert!(Arc::strong_count(&bridge.runtime) >= 3, "both listeners hold the same index and slots");
    }

    #[test]
    fn cancellation_and_expiry_after_queueing_are_checked_by_the_ui() {
        let t = tree();
        let mut state = Shared::default();
        state.tree(Some(&t), None, Some(&t));
        let cancelled = PendingFilter::from("cancelled");
        let cancel = cancelled.cancel.clone();
        assert!(state.queue_filter(state.revision, Some(&t), cancelled));
        cancel.stop();
        let expired = PendingFilter { until: Instant::now(), ..PendingFilter::from("expired") };
        assert!(state.queue_filter(state.revision, Some(&t), expired));
        assert!(state.queue_filter(state.revision, Some(&t), "valid".into()));
        assert_eq!(state.take_filters(Some(&t)), ["valid"]);
    }

    #[test]
    fn a_review_opened_after_the_request_protects_the_window_from_mcp_filters() {
        use crate::{page::Page, tabs::{Body, Frame, Slot}, Marks, Next, Settings};
        struct Review;
        impl Body for Review {
            fn paint(&mut self, _: &mut mdshared_ui::gfx::Painter, _: mdshared_ui::gfx::Rect, _: &Frame<'_>) {}
            fn sheet_open(&self) -> bool { true }
        }
        let page = Page::new(true, false, &Settings::default(), false);
        let mut next = Next::new(page, None, Vec::new(), false, None, Marks::default());
        next.mcp = Some(Bridge::new(|| {}));
        let mut t = (*tree()).clone();
        t.method = sprawl_core::ScanMethod::Csv;
        next.page.tree = Some(Arc::new(t));
        next.publish_mcp();
        let filter = json!({"filter": "*.rs"});
        assert_eq!(ask(next.mcp.as_ref().unwrap(), false, "set_filter", filter.clone())["ok"], true);
        next.page.slots[crate::page::TREE_TAB] = Slot::built(Review);
        assert!(!next.take_mcp_filter());
        assert!(next.page.filter.text().is_empty());
        let answer = ask(next.mcp.as_ref().unwrap(), false, "set_filter", filter);
        assert_eq!(answer["ok"], false);
        assert!(answer["text"].as_str().unwrap().contains("Close the review"));
    }

    #[test]
    fn cosmetic_advisor_changes_reuse_the_report_and_memory_publication() {
        use crate::advisor_page::{AdvisorPage, Entry, Hit};
        use crate::cleaners_page::{CleanersPage, Policy};
        use crate::tabs::Body;
        use std::{cell::RefCell, rc::Rc};
        let cl = Rc::new(RefCell::new(CleanersPage::with_policy(Policy::SEALED)));
        let mut pg = AdvisorPage::new(cl.clone());
        pg.picture = true;
        let t = tree();
        let display = Display { tree: Some(&t), began: Some(SystemTime::now()), scanning: false, filtered: false, cleaners: false };
        let mut bridge = Bridge::new(|| {});
        pg.publish_mcp(&mut bridge, &display);
        assert!(pg.poll_analysis());
        pg.publish_mcp(&mut bridge, &display);
        let before = View::current(&bridge.state);
        pg.act(&Hit::Rail(Entry::Remembered));
        pg.publish_mcp(&mut bridge, &display);
        let after = View::current(&bridge.state);
        assert!(Arc::ptr_eq(before.report.as_ref().unwrap(), after.report.as_ref().unwrap()));
        assert!(Arc::ptr_eq(&before.memory, &after.memory));
        cl.borrow_mut().cleanup.toggle("new path".into());
        pg.publish_mcp(&mut bridge, &display);
        assert!(!Arc::ptr_eq(after.report.as_ref().unwrap(), View::current(&bridge.state).report.as_ref().unwrap()));
    }

    fn ask(bridge: &Bridge, disk: bool, tool: &str, input: Value) -> Value {
        let line = json!({"tool": tool, "input": input}).to_string();
        let (cancel, kind, wait) = bridge_request_options(&line).unwrap();
        serde_json::from_str(&answer(
            &bridge.state, &line, disk, (kind == BridgeKind::Query).then(|| View::current(&bridge.state)),
            &Index::for_app(false), None, cancel, Instant::now() + wait, &*bridge.wake,
        )).unwrap()
    }

    #[test]
    fn permission_is_checked_live_and_unknown_elevation_fails_closed() {
        let elevation = || Err(std::io::Error::other("no token"));
        assert!(disk_allowed(true, || panic!("no need to query app elevation"), || panic!("no need to read the switch")));
        assert!(disk_allowed(false, || Ok(false), || panic!("no need to read the switch")));
        assert!(!disk_allowed(false, elevation, || false));
        assert!(disk_allowed(false, elevation, || true));
        let switch = std::cell::Cell::new(false);
        assert!(!disk_allowed(false, || Ok(true), || switch.get()));
        switch.set(true);
        assert!(disk_allowed(false, || Ok(true), || switch.get()));
        switch.set(false);
        assert!(!disk_allowed(false, || Ok(true), || switch.get()));
    }

    #[test]
    fn restricted_requests_only_use_the_published_scan_report_and_memory() {
        use crate::clean_flow::tests::{finding, report};
        use sprawl_advisor::clean::Action;
        use sprawl_advisor::finding::Risk;
        use sprawl_advisor::memory::{From, Label};

        let mut bridge = Bridge::new(|| {});
        let t = tree();
        let began = Some(SystemTime::now());
        let display = Display { tree: Some(&t), began, scanning: false, filtered: false, cleaners: false };
        bridge.publish(&display, Some(&t), began, None, |_| unreachable!(), None);
        let request = |tool| ask(&bridge, false, tool, json!({}));
        assert_eq!(request("scan_report")["ok"], false);
        assert!(request("findings")["text"].as_str().unwrap().contains("still looking"));
        assert_eq!(ask(&bridge, false, "list_children", json!({"path": t.root_path}))["ok"], true);

        let mut f = finding("Fixture finding", Risk::Green, Action::Remove);
        f.path = t.root_path.clone();
        let report = report(vec![f], vec![]);
        let mut memory = Memory::fresh();
        memory.labels.push(Label { pattern: r"C:\Data".into(), label: "My working files".into(), from: From::You });
        let stamp = ReportStamp { generation: report.tree, advisor: 1, cleaners: 0 };
        bridge.publish(&display, Some(&t), began, Some((&report, stamp)), |_| "Fixture cleaner".into(), Some((&memory, (1, 0))));
        let request = |tool| ask(&bridge, false, tool, json!({}));
        assert!(request("findings")["text"].as_str().unwrap().contains("Fixture finding"));
        assert!(request("cleaners")["text"].as_str().unwrap().contains("Fixture cleaner"));
        assert!(request("scan_report")["text"].as_str().unwrap().contains("Fixture finding"));
        assert_eq!(View::current(&bridge.state).memory.labels, memory.labels);
        for tool in ["growth", "read_manifest"] {
            assert_eq!(request(tool)["text"], sprawl_advisor::mcp::ELEVATED_ONLY);
        }
        assert_eq!(ask(&bridge, false, "largest", json!({"path": r"Q:\Elsewhere"}))["text"], sprawl_advisor::mcp::ELEVATED_ONLY);
        for tool in ["remember", "propose_rule", "report_finding", "delete", "web_lookup"] {
            let line = json!({"tool": tool, "input": {}}).to_string();
            assert!(bridge_request_options(&line).is_err(), "{tool}");
        }
    }

    #[test]
    fn queued_filter_reaches_the_windows_field_only_for_its_current_scan() {
        use crate::{cleaners_page::Policy, page::Page, Next, Marks, Settings};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let wakes = Arc::new(AtomicUsize::new(0));
        let wake = wakes.clone();
        let bridge = Bridge::new(move || { wake.fetch_add(1, Ordering::Relaxed); });
        let page = Page::with_policy(true, false, &Settings::default(), false, Policy::SEALED);
        let mut next = Next::new(page, None, Vec::new(), false, None, Marks::default());
        next.mcp = Some(bridge);
        let mut t = (*tree()).clone();
        t.method = sprawl_core::ScanMethod::Csv; // fixture: no analysis worker required
        next.page.tree = Some(Arc::new(t));
        next.page.began = Some(SystemTime::now());
        next.publish_mcp();
        for filter in ["*.txt", "*.rs"] {
            assert_eq!(ask(next.mcp.as_ref().unwrap(), false, "set_filter", json!({"filter": filter}))["ok"], true);
        }
        assert_eq!(wakes.load(Ordering::Relaxed), 2);
        assert!(next.take_mcp_filter());
        assert_eq!(next.page.filter.text(), "*.rs");
        next.apply_filter(false);
        assert_eq!(next.page.filtering.as_deref(), Some("*.rs"));

        assert_eq!(ask(next.mcp.as_ref().unwrap(), false, "set_filter", json!({"filter": "*.csv"}))["ok"], true);
        next.page.tree = None;
        assert!(!next.take_mcp_filter());
        assert_eq!(next.page.filter.text(), "*.rs");
    }

    #[test]
    fn expired_and_cancelled_filters_are_never_delivered() {
        let bridge = Bridge::new(|| panic!("an expired request woke the window"));
        let t = tree();
        let began = Some(SystemTime::now());
        let display = Display { tree: Some(&t), began, scanning: false, filtered: false, cleaners: false };
        bridge.state.lock().unwrap().tree(Some(&t), began, display.tree);
        let line = json!({"tool": "set_filter", "input": {"filter": "*"}}).to_string();
        let cancel = Arc::new(Cancel::default());
        let call = |until| {
            let view = View::current(&bridge.state);
            answer(&bridge.state, &line, false, Some(view), &Index::for_app(false), None, cancel.clone(), until, &*bridge.wake)
        };
        assert!(call(Instant::now()).contains("ran out of time"));
        cancel.stop();
        assert!(call(Instant::now() + Duration::from_secs(1)).contains("cancelled"));
        assert!(bridge.take_filters(Some(&t)).is_empty());
    }

    #[test]
    fn a_cleaners_read_answers_with_its_own_root_and_cannot_filter_the_map() {
        let mut bridge = Bridge::new(|| panic!("a filter for the Cleaners read woke the UI"));
        let map = tree();
        let mut own = (*map).clone();
        own.root_path = r"C:\Cleaners".into();
        let own = Arc::new(own);
        let began = Some(SystemTime::now());
        let display = Display { tree: Some(&map), began, scanning: false, filtered: false, cleaners: true };
        let report = crate::clean_flow::tests::report(vec![], vec![]);
        let stamp = ReportStamp { generation: report.tree, advisor: 0, cleaners: 1 };
        bridge.publish(&display, Some(&own), began, Some((&report, stamp)), |_| "Fixture cleaner".into(), None);
        let reply = ask(&bridge, false, "scan_report", json!({}));
        assert!(reply["text"].as_str().unwrap().starts_with(r"# Scan of C:\Cleaners"));
        let reply = ask(&bridge, false, "cleaners", json!({}));
        assert!(reply["text"].as_str().unwrap().starts_with("(From Cleaners' own read"));
        let reply = ask(&bridge, false, "set_filter", json!({"filter": "*"}));
        assert_eq!(reply["ok"], false);
        assert!(bridge.take_filters(Some(&map)).is_empty());
    }

    #[test]
    fn a_scan_requested_through_the_bridge_waits_for_the_windows_scan() {
        let mut bridge = Bridge::new(|| {});
        let display = Display { tree: None, began: None, scanning: true, filtered: false, cleaners: false };
        bridge.publish(&display, None, None, None, |_| unreachable!(), None);
        let reply = answer(
            &bridge.state, &json!({"tool": "scan_path", "input": {"path": r"Q:\Fixture"}}).to_string(),
            true, None, &Index::for_app(false), None, Arc::new(Cancel::default()),
            Instant::now() + Duration::from_secs(1), &*bridge.wake,
        );
        assert!(reply.contains("Sprawl is scanning on its screen right now"), "{reply}");
    }

    #[test]
    fn facts_reservation_is_single_flight_per_tree_and_clears_on_exit() {
        let cache = Arc::new(Mutex::new(FactsCache::default()));
        let (a, b) = (tree(), tree());
        let first = FactsCache::reserve(&cache, Some(&a)).unwrap();
        assert!(matches!(first.as_ref(), Some(FactsPrep::Gather(_))));
        for _ in 0..6 {
            assert!(matches!(FactsCache::reserve(&cache, Some(&a)), Err(GATHERING_FACTS)));
        }
        let other = FactsCache::reserve(&cache, Some(&b)).unwrap();
        assert!(matches!(other.as_ref(), Some(FactsPrep::Gather(_))), "same path isn't the same tree");
        drop(first);
        assert!(matches!(FactsCache::reserve(&cache, Some(&a)), Ok(Some(FactsPrep::Gather(_)))));
        assert!(matches!(FactsCache::reserve(&cache, Some(&b)), Err(GATHERING_FACTS)));
        drop(other);
        assert!(FactsCache::reserve(&cache, None).unwrap().is_none());
    }

    #[test]
    fn displayed_facts_panic_is_cached_only_for_the_current_tree() {
        let cache = Arc::new(Mutex::new(FactsCache::default()));
        let view = Arc::new(Mutex::new(Shared::default()));
        let (a, b, c) = (tree(), tree(), tree());
        let now = std::time::SystemTime::now();
        let show = |tree| { view.lock().unwrap().tree(Some(tree), Some(now), Some(tree)); };
        let reserve = |tree| {
            let Some(FactsPrep::Gather(job)) = FactsCache::reserve(&cache, Some(tree)).unwrap() else { panic!("expected a new gather"); };
            job
        };
        show(&a);
        let job = reserve(&a);
        let worker_view = view.clone();
        std::thread::spawn(move || job.gather_with(&worker_view, |_| panic!("injected facts panic"))).join().unwrap();
        for _ in 0..4 {
            assert!(matches!(FactsCache::reserve(&cache, Some(&a)), Err(PREPARATION_FAILED)));
        }
        show(&b);
        let old_job = reserve(&b);
        show(&c);
        reserve(&c).gather_with(&view, |_| Facts::default());
        old_job.gather_with(&view, |_| panic!("a stale worker panicked"));
        assert!(matches!(FactsCache::reserve(&cache, Some(&c)), Ok(Some(FactsPrep::Ready(_)))));
    }

    #[test]
    fn switching_source_drops_reports_and_filters() {
        let (a, b) = (tree(), tree());
        let now = std::time::SystemTime::now();
        let mut shared = Shared::default();
        assert!(shared.tree(Some(&a), Some(now), Some(&a)));
        shared.report = Some(Arc::new(Published {
            stamp: ReportStamp { generation: 1, advisor: 0, cleaners: 0 },
            text: "report for A".into(), found: Vec::new(), facts: Arc::new(Facts::default()),
        }));
        let revision = shared.revision;
        assert!(shared.queue_filter(revision, Some(&a), "*.txt".into()));
        assert!(shared.tree(Some(&b), Some(now), Some(&a)));
        assert!(shared.report.is_none());
        assert!(shared.take_filters(Some(&a)).is_empty());
        assert!(!shared.queue_filter(revision, Some(&a), "old response".into()));
        assert!(!shared.queue_filter(shared.revision, Some(&b), "own-read filter".into()));
        assert!(!same_tree(&Arc::downgrade(&a), Some(&b)), "equal root spellings do not identify a tree");
    }

    #[test]
    fn filters_are_rechecked_at_ui_delivery() {
        let (a, b) = (tree(), tree());
        let mut shared = Shared::default();
        shared.tree(Some(&a), Some(SystemTime::now()), Some(&a));
        assert!(shared.queue_filter(shared.revision, Some(&a), "*.txt".into()));
        assert!(shared.take_filters(Some(&b)).is_empty());
        assert!(shared.queue_filter(shared.revision, Some(&a), "*.rs".into()));
        assert_eq!(shared.take_filters(Some(&a)), vec!["*.rs"]);
        let weak = Arc::downgrade(&a);
        drop(a);
        assert!(!same_tree(&weak, Some(&b)), "an expired cache identity cannot match a new allocation");
    }
}
