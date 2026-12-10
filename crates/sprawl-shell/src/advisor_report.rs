//! The Advisor's report on one tree: what can be won back, with the facts, the cleaners and the
//! privacy parts, and the analysis that makes it off the UI thread. Moved from the WinUI crate's
//! `advisor.rs` so that both front ends make the same report (the port's Cleaners page reads its
//! cleaners' folders and analyses them with it); the bodies are unchanged but for visibility
//! and imports. Nothing here deletes.

use std::path::PathBuf;
use std::sync::Arc;

use sprawl_advisor::facts::Facts;
use sprawl_advisor::hidden::HiddenSpace;
use sprawl_advisor::memory::{self, Memory, Verdict};
use sprawl_advisor::{Finding, Remedy, RulePack, Source};
use sprawl_core::Tree;

use crate::advisor_findings::{privacy_rows, PrivRow};
use crate::advisor_logic::{inside_another, lens_code};

pub struct Report {
    pub facts: Arc<Facts>,
    /// `State::tree_gen` of the tree this was made from; stale once that changes.
    pub tree: u64,
    pub findings: Vec<Finding>,
    /// The node of each finding.
    pub nodes: Vec<Option<usize>>,
    /// Not inside another finding, so its bytes count toward the total.
    pub counted: Vec<bool>,
    pub held: Vec<(Finding, String)>,
    /// Hidden by the user's decisions ("Keep it", "Not now").
    pub kept: Vec<(Finding, Verdict)>,
    pub hidden: Option<HiddenSpace>,
    /// How this folder grew, from History's snapshots (arrives after the report).
    pub growth: Option<sprawl_advisor::growth::Growth>,
    /// Owning app of every node (index into `apps`).
    pub owners: Vec<Option<u32>>,
    pub apps: Vec<String>,
    /// How each app is uninstalled, when Sprawl can take the user there.
    pub uninstall: Vec<Option<sprawl_advisor::facts::Uninstall>>,
    /// What each app's hand-off to the user's own uninstaller says.
    pub handoff: Vec<Vec<String>>,
    pub games: Vec<sprawl_advisor::goal::Game>,
    pub unexplained: Vec<(PathBuf, u64)>,
    pub quiet: std::collections::HashSet<String>,
    pub refill_observations: Vec<sprawl_advisor::learning::Cleaned>,
    /// Risk code of every node inside a finding: 0 none, 1 green, 2 amber, 3 orange.
    pub lens: Arc<Vec<u8>>,
    /// Rule files of the user's own that didn't pass the checks, and why.
    pub refused: Vec<(PathBuf, String)>,
    /// The cleaners, and where each one's application is.
    pub catalogue: Vec<sprawl_advisor::cleaners::CleanerDef>,
    pub presence: Vec<sprawl_advisor::cleaners::Presence>,
    /// By rule id: the smallest finding the Findings list shows (smaller ones are in Cleaners only).
    pub list_min: std::collections::HashMap<String, u64>,
    /// Settings > Cleaning, "Show privacy cleaners", as it was for this report.
    pub privacy_on: bool,
    /// Privacy parts (cookies, history), checked: a list of their own, so no sum, tick, plan,
    /// script or suggestion made from `findings` ever takes one. Empty with the setting off.
    pub privacy: Vec<Finding>,
    pub privacy_held: Vec<(Finding, String)>,
    /// The Privacy group's rows: one per browser profile.
    pub privacy_rows: Vec<PrivRow>,
    /// How many values each registry part would remove, read once when the report was made
    /// (never on a render).
    pub registry_counts: std::collections::HashMap<String, usize>,
}


impl Report {
    /// Finding `i` is shown in the Findings list (not only in Cleaners).
    pub fn in_findings_list(&self, i: usize) -> bool {
        let f = &self.findings[i];
        if self.quiet.contains(&crate::cleanup_logic::key(&f.path)) { return false; }
        match &f.source {
            // community cleaners show in Cleaners only
            Source::Rule(id) if sprawl_advisor::community::is_community(id) => false,
            Source::Rule(id) => self.list_min.get(id).is_none_or(|m| f.bytes >= *m),
            Source::Model(_) => true,
        }
    }
}

/// Everything the advisor works out for one tree. Runs off the UI thread.
pub fn analyse(tree: &Arc<Tree>, gen: u64, memory: &Memory, privacy_on: bool, measured_at: u64, stop: impl Fn() -> bool + Send + Clone + 'static) -> (Report, Arc<Facts>) {
    analyse_in(tree, gen, memory, privacy_on, measured_at, false, stop)
}

/// [`analyse`] for a run that may not read the machine's own (a picture of a fixture profile,
/// `sealed`): no installed programs are gathered and no registry list is read; what is in
/// `tree` is analysed as [`analyse`] does.
pub fn analyse_in(tree: &Arc<Tree>, gen: u64, memory: &Memory, privacy_on: bool, measured_at: u64, sealed: bool, stop: impl Fn() -> bool + Send + Clone + 'static) -> (Report, Arc<Facts>) {
    let mut facts = if sealed { Facts::from_apps(Vec::new()) } else { Facts::gather() };
    facts.attach_usage(tree);
    // the built-in rules, then the user's own (approved proposals): never trusted
    let mut packs = vec![RulePack::builtin()];
    let (local, refused) = memory::load_packs();
    packs.extend(local);
    // community cleaners (winapp2.ini, BleachBit), converted when they were fetched
    if !memory.community_off {
        let mut taken: std::collections::HashSet<String> = packs.iter().flat_map(|p| p.all_rules().map(|r| r.id.to_lowercase()).chain(p.cleaners.iter().map(|c| format!("cleaner:{}", c.id.to_lowercase())))).collect();
        packs.extend(sprawl_advisor::community::load(&mut taken));
    }
    // privacy parts only with the setting on; off, nothing about them is read
    let active_packs = sprawl_advisor::community::for_analysis(&packs, &memory.community_on);
    let adv = if sealed { sprawl_advisor::advise_report_sealed(tree, &active_packs, &facts, privacy_on, stop) } else { sprawl_advisor::advise_report_until(tree, &active_packs, &facts, privacy_on, stop) };
    let (findings, held) = (adv.findings, adv.held);
    let (mut findings, kept) = memory.filter(findings);
    let refill_observations = memory.learning.refills(&findings, measured_at);
    let mut learned = memory.learning.clone();
    learned.mark_refills(&refill_observations);
    learned.apply(&mut findings);
    let quiet = findings.iter().filter(|f| learned.quiet_reason(f).is_some()).map(|f| crate::cleanup_logic::key(&f.path)).collect();
    let catalogue = sprawl_advisor::cleaners::catalogue_with(&packs, privacy_on);
    // a community cleaner does nothing until the user turns it on, for the definition seen then
    let on: std::collections::HashSet<&str> = catalogue
        .iter()
        .filter(|d| sprawl_advisor::community::is_community(&d.id) && memory.community_on.get(&d.id).is_some_and(|f| *f == sprawl_advisor::community::fingerprint(&d.text)))
        .map(|d| d.id.as_str())
        .collect();
    for f in &mut findings {
        if let Source::Rule(id) = &f.source {
            if sprawl_advisor::community::is_community(id) && !on.contains(id.split('/').next().unwrap_or("")) {
                f.remedy = Remedy::Info;
                f.action = None;
                f.command = None;
            }
        }
    }
    // "keep the last N days" the user chose for a part: only ever more days than its own
    for f in &mut findings {
        if let (Source::Rule(id), Some(sprawl_advisor::clean::Action::Clear { days })) = (&f.source, &f.action) {
            if let Some(&d) = memory.part_days.get(id).filter(|&&d| d > *days) {
                let admin = f.admin;
                f.set_action(sprawl_advisor::clean::Action::Clear { days: d }, admin);
            }
        }
    }
    let presence = crate::cleaners_logic::presences(tree, &catalogue, &findings);
    let mut list_min = std::collections::HashMap::new();
    for f in &findings {
        if let Source::Rule(id) = &f.source {
            if !list_min.contains_key(id) {
                if let Some(m) = sprawl_advisor::cleaners::list_min(&packs, id) {
                    list_min.insert(id.clone(), m);
                }
            }
        }
    }
    let nodes: Vec<Option<usize>> = findings.iter().map(|f| sprawl_advisor::find_path(tree, &f.path)).collect();
    let mut lens = vec![0u8; tree.nodes.len()];
    // inside another finding: shown, but its bytes are already in that one's
    let counted: Vec<bool> = findings.iter().map(|f| !inside_another(&findings, f)).collect();
    for (f, n) in findings.iter().zip(&nodes) {
        let Some(n) = *n else { continue };
        let code = lens_code(f);
        let mut stack = vec![n];
        while let Some(k) = stack.pop() {
            lens[k] = lens[k].max(code);
            stack.extend_from_slice(&tree.nodes[k].children);
        }
    }
    let facts = Arc::new(facts);
    let r = Report {
        facts: facts.clone(),
        tree: gen,
        nodes,
        counted,
        held: held.into_iter().map(|(f, why)| (f, why.to_string())).collect(),
        kept,
        hidden: None,
        growth: None,
        owners: facts.owner_map(tree),
        apps: facts.apps.iter().map(|a| a.name.clone()).collect(),
        uninstall: facts.apps.iter().map(|a| a.uninstall()).collect(),
        handoff: facts.apps.iter().map(|a| a.handoff_args()).collect(),
        games: sprawl_advisor::goal::games(tree, &facts),
        unexplained: sprawl_advisor::llm::report::unexplained(tree, &facts, &findings, &memory.labels).into_iter().map(|n| (tree.path_of(n), tree.nodes[n].size))
            .filter(|(p, _)| memory.hides(p).is_none() && !memory.learning.managed_libraries.iter().any(|lib| sprawl_advisor::finding::within(p, lib))).collect(),
        quiet,
        refill_observations,
        lens: Arc::new(lens),
        refused,
        catalogue,
        presence,
        list_min,
        findings,
        privacy_on,
        privacy_rows: privacy_rows(&adv.privacy),
        privacy: adv.privacy,
        privacy_held: adv.privacy_held.into_iter().map(|(f, why)| (f, why.to_string())).collect(),
        registry_counts: if privacy_on && !sealed { sprawl_advisor::regclean::counts() } else { Default::default() },
    };
    (r, facts)
}
