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

use crate::advisor_findings::{fixture_privacy_rows, privacy_rows, PrivRow};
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
    analyse_in(tree, gen, memory, privacy_on, measured_at, None, stop, &Machine)
}

/// [`analyse`] for a run that reads none of the user's (a picture's, a timed run's): the scan
/// and `packs` only (the built-in rules, a picture's expanded to its fixture). No installed
/// programs or usage history, no rule packs of the user's or the community's, no privacy parts
/// or registry lists, presence from the scan alone.
pub fn analyse_sealed(tree: &Arc<Tree>, gen: u64, memory: &Memory, measured_at: u64, packs: Vec<RulePack>, stop: impl Fn() -> bool + Send + Clone + 'static) -> (Report, Arc<Facts>) {
    analyse_in(tree, gen, memory, false, measured_at, None, stop, &Sealed(packs))
}

/// The sources of [`analyse_sealed`].
struct Sealed(Vec<RulePack>);

impl LiveSources for Sealed {
    fn inputs(&self, _tree: &Tree, _memory: &Memory) -> (Facts, RuleInputs) {
        (Facts::from_apps(Vec::new()), (self.0.clone(), Vec::new()))
    }

    fn presence(&self, tree: &Tree, catalogue: &[sprawl_advisor::cleaners::CleanerDef], findings: &[Finding]) -> Vec<sprawl_advisor::cleaners::Presence> {
        crate::cleaners_logic::presences_in(tree, catalogue, findings, |tree, def, found| {
            // the packs as supplied (a picture's already expanded to its fixture)
            use sprawl_advisor::cleaners::{fixture_presence, Presence};
            if fixture_presence(tree, def, found) { Presence::InScan } else { Presence::Absent }
        })
    }

    fn registry_counts(&self) -> std::collections::HashMap<String, usize> {
        Default::default()
    }

    fn advise(&self, tree: &Tree, packs: &[RulePack], facts: &Facts, _privacy: bool, stop: impl Fn() -> bool + Send + Clone + 'static) -> sprawl_advisor::Advice {
        // never the privacy parts (they read the profile's browsers and the registry's lists),
        // nor the scanning exclusions, the compression probe or the fixed drives
        sprawl_advisor::advise_report_sealed(tree, packs, facts, stop)
    }

    fn unexplained(&self, tree: &Tree, facts: &Facts, findings: &[Finding], labels: &[sprawl_advisor::memory::Label]) -> Vec<usize> {
        sprawl_advisor::llm::report::unexplained_sealed(tree, facts, findings, labels)
    }
}

pub struct FixtureAnalysis {
    pub drive: PathBuf,
    pub home: PathBuf,
    pub places: sprawl_advisor::privacy::Places,
    pub packs: Vec<RulePack>,
    /// Whether owner tools are eligible in this fixture's selection UI.
    pub owner_tools: bool,
}

pub fn analyse_fixture(tree: &Arc<Tree>, gen: u64, memory: &Memory, privacy_on: bool, measured_at: u64, fixture: &FixtureAnalysis) -> (Report, Arc<Facts>) {
    analyse_in(tree, gen, memory, privacy_on, measured_at, Some(fixture), || false, &Machine)
}

type RuleInputs = (Vec<RulePack>, Vec<(PathBuf, String)>);

trait LiveSources {
    fn inputs(&self, tree: &Tree, memory: &Memory) -> (Facts, RuleInputs);
    fn presence(&self, tree: &Tree, catalogue: &[sprawl_advisor::cleaners::CleanerDef], findings: &[Finding]) -> Vec<sprawl_advisor::cleaners::Presence>;
    fn registry_counts(&self) -> std::collections::HashMap<String, usize>;
    fn advise(&self, tree: &Tree, packs: &[RulePack], facts: &Facts, privacy: bool, stop: impl Fn() -> bool + Send + Clone + 'static) -> sprawl_advisor::Advice;
    /// The folders no finding explains.
    fn unexplained(&self, tree: &Tree, facts: &Facts, findings: &[Finding], labels: &[sprawl_advisor::memory::Label]) -> Vec<usize>;
}

struct Machine;

impl LiveSources for Machine {
    fn inputs(&self, tree: &Tree, memory: &Memory) -> (Facts, RuleInputs) {
        let mut facts = Facts::gather();
        facts.attach_usage(tree);
        (facts, live_packs(memory))
    }

    fn presence(&self, tree: &Tree, catalogue: &[sprawl_advisor::cleaners::CleanerDef], findings: &[Finding]) -> Vec<sprawl_advisor::cleaners::Presence> {
        crate::cleaners_logic::presences(tree, catalogue, findings)
    }

    fn registry_counts(&self) -> std::collections::HashMap<String, usize> {
        sprawl_advisor::regclean::counts()
    }

    fn advise(&self, tree: &Tree, packs: &[RulePack], facts: &Facts, privacy: bool, stop: impl Fn() -> bool + Send + Clone + 'static) -> sprawl_advisor::Advice {
        sprawl_advisor::advise_report_until(tree, packs, facts, privacy, stop)
    }

    fn unexplained(&self, tree: &Tree, facts: &Facts, findings: &[Finding], labels: &[sprawl_advisor::memory::Label]) -> Vec<usize> {
        sprawl_advisor::llm::report::unexplained(tree, facts, findings, labels)
    }
}

fn live_packs(memory: &Memory) -> RuleInputs {
    // the built-in rules, then the user's own (approved proposals): never trusted
    let mut packs = vec![RulePack::builtin()];
    let (local, refused) = memory::load_packs();
    packs.extend(local);
    // community cleaners (winapp2.ini, BleachBit), converted when they were fetched
    if !memory.community_off {
        let mut taken: std::collections::HashSet<String> = packs.iter().flat_map(|p| p.all_rules().map(|r| r.id.to_lowercase()).chain(p.cleaners.iter().map(|c| format!("cleaner:{}", c.id.to_lowercase())))).collect();
        packs.extend(sprawl_advisor::community::load(&mut taken));
    }
    (packs, refused)
}

#[allow(clippy::too_many_arguments)]
fn analyse_in(tree: &Arc<Tree>, gen: u64, memory: &Memory, privacy_on: bool, measured_at: u64, fixture: Option<&FixtureAnalysis>, stop: impl Fn() -> bool + Send + Clone + 'static, live: &impl LiveSources) -> (Report, Arc<Facts>) {
    let (facts, (packs, refused)) = match fixture {
        Some(f) => (Facts::from_apps(Vec::new()), (f.packs.clone(), Vec::new())),
        None => live.inputs(tree, memory),
    };
    // privacy parts only with the setting on; off, nothing about them is read
    let active_packs = sprawl_advisor::community::for_analysis(&packs, &memory.community_on);
    let adv = match fixture {
        Some(f) => sprawl_advisor::advise_cleaners_fixture(tree, &active_packs, &facts, &f.drive, &f.home, &f.places, privacy_on),
        None => live.advise(tree, &active_packs, &facts, privacy_on, stop),
    };
    let (findings, held) = (adv.findings, adv.held);
    let (mut findings, kept) = memory.filter(findings);
    let refill_observations = memory.learning.refills(&findings, measured_at);
    let mut learned = memory.learning.clone();
    learned.mark_refills(&refill_observations);
    learned.apply(&mut findings);
    let quiet = findings.iter().filter(|f| learned.quiet_reason(f).is_some()).map(|f| crate::cleanup_logic::key(&f.path)).collect();
    let catalogue = if let Some(fixture) = fixture {
        let mut catalogue = sprawl_advisor::cleaners::catalogue(&packs);
        if privacy_on {
            catalogue.extend(sprawl_advisor::privacy::catalogue_for(&fixture.places));
        }
        catalogue
    } else {
        sprawl_advisor::cleaners::catalogue_with(&packs, privacy_on)
    };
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
            let retention = crate::cleaners_rows::part_key(id, &f.path);
            if let Some(&d) = memory.part_days.get(retention.as_ref()).filter(|&&d| d > *days) {
                let admin = f.admin;
                f.set_action(sprawl_advisor::clean::Action::Clear { days: d }, admin);
            }
        }
    }
    let presence = match fixture {
        Some(_) => crate::cleaners_logic::presences_in(tree, &catalogue, &findings, |tree, def, found| {
            use sprawl_advisor::cleaners::{fixture_presence, Presence};
            if fixture_presence(tree, def, found) { Presence::InScan } else { Presence::Absent }
        }),
        None => live.presence(tree, &catalogue, &findings),
    };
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
        unexplained: (if fixture.is_some() { Vec::new() } else { live.unexplained(tree, &facts, &findings, &memory.labels) }).into_iter().map(|n| (tree.path_of(n), tree.nodes[n].size))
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
        privacy_rows: match fixture {
            Some(f) => fixture_privacy_rows(&adv.privacy, &f.places),
            None => privacy_rows(&adv.privacy),
        },
        privacy: adv.privacy,
        privacy_held: adv.privacy_held.into_iter().map(|(f, why)| (f, why.to_string())).collect(),
        registry_counts: if privacy_on && fixture.is_none() { live.registry_counts() } else { Default::default() },
    };
    (r, facts)
}

/// What the map takes from a report, by node of the tree it was made from (both front ends'
/// map colours): the risk code of each node, the bytes each node's folders can win back, and
/// the app that owns each node. A part whose length is not the tree's is empty (a report of
/// another tree lights nothing).
#[derive(Default, Debug, Clone, PartialEq)]
pub struct MapInputs {
    /// 0 none, 1 green, 2 amber, 3 orange: [`Report::lens`].
    pub risk: Vec<u8>,
    /// What a clean-up of the findings counted under each node would free (a delete or a
    /// command: tips remove nothing), summed up the tree; empty when no node is lit.
    pub reclaim: Vec<u64>,
    /// The owning app of each node (an index into [`Report::apps`]).
    pub owners: Vec<Option<u32>>,
    /// A code per node for what grew since the scan before (10 to 14, [`crate::advisor_follow::growth_lens`]);
    /// empty when nothing grew or the report has no growth yet.
    pub growth: Vec<u8>,
}

/// [`MapInputs`] of `r` over `t` (1.0.16's `views_cache`).
pub fn map_inputs(t: &Tree, r: &Report) -> MapInputs {
    let n = t.nodes.len();
    let risk: Vec<u8> = if r.lens.len() == n { r.lens.to_vec() } else { Vec::new() };
    let mut reclaim = vec![0u64; if risk.is_empty() { 0 } else { n }];
    if !reclaim.is_empty() {
        for (i, f) in r.findings.iter().enumerate() {
            if !r.counted.get(i).copied().unwrap_or(false) || !matches!(f.remedy, Remedy::Delete | Remedy::Command) {
                continue;
            }
            let Some(k) = r.nodes.get(i).copied().flatten().filter(|&k| k < n) else { continue };
            let mut p = Some(k);
            while let Some(q) = p {
                reclaim[q] = reclaim[q].saturating_add(f.bytes);
                p = t.nodes[q].parent;
            }
        }
    }
    let owners = if r.owners.len() == n { r.owners.clone() } else { Vec::new() };
    let growth = r.growth.as_ref().map(|g| crate::advisor_follow::growth_lens(t, g)).filter(|l| l.iter().any(|&c| c > 0)).unwrap_or_default();
    MapInputs { risk, reclaim, owners, growth }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprawl_advisor::cleaners::{CleanerDef, Presence};

    struct NoLiveSources;

    impl LiveSources for NoLiveSources {
        fn inputs(&self, _: &Tree, _: &Memory) -> (Facts, RuleInputs) {
            panic!("opened installed applications, usage history or ambient rule packs");
        }
        fn presence(&self, _: &Tree, _: &[CleanerDef], _: &[Finding]) -> Vec<Presence> {
            panic!("probed live application presence");
        }
        fn registry_counts(&self) -> std::collections::HashMap<String, usize> {
            panic!("opened registry counts");
        }
        fn advise(&self, _: &Tree, _: &[RulePack], _: &Facts, _: bool, _: impl Fn() -> bool + Send + Clone + 'static) -> sprawl_advisor::Advice {
            panic!("opened live analysis sources, including the registry's fixed lists");
        }
        fn unexplained(&self, _: &Tree, _: &Facts, _: &[Finding], _: &[sprawl_advisor::memory::Label]) -> Vec<usize> {
            panic!("read the settings for the unexplained folders");
        }
    }

    /// A picture's or a timed run's analysis reads none of the machine beyond the scan and the
    /// packs it is handed: no scanning exclusions, compression probe or fixed drives.
    #[test]
    fn a_sealed_analysis_asks_for_no_live_read() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sealed-live").unwrap();
        std::fs::create_dir_all(dir.path().join("Cache")).unwrap();
        std::fs::File::create(dir.path().join(r"Cache\data")).unwrap().set_len(1 << 20).unwrap();
        let tree = Arc::new(sprawl_core::scan(dir.path(), |_| {}).unwrap());
        let (_, seen) = sprawl_advisor::live::watch(|| analyse_sealed(&tree, 1, &Memory::fresh(), 0, vec![RulePack::builtin()], || false));
        assert!(seen.is_empty(), "{seen:?}");
    }

    #[test]
    fn fixture_system_folders_hold_generic_cache_rules() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sealed-system").unwrap();
        let drive = dir.path();
        let home = drive.join(r"Users\Ada");
        let protected = [drive.join(r"Windows\Cache"), drive.join(r"Program Files\Cache"),
            drive.join(r"ProgramData\Microsoft\Cache"), drive.join(r"System Volume Information\Cache")];
        let ordinary = drive.join(r"Sample\Cache");
        for cache in protected.iter().chain(std::iter::once(&ordinary)) {
            std::fs::create_dir_all(cache).unwrap();
            std::fs::File::create(cache.join("data")).unwrap().set_len(1 << 20).unwrap();
        }
        let paths = protected.iter().chain(std::iter::once(&ordinary))
            .map(|path| format!("'{}'", path.display())).collect::<Vec<_>>().join(", ");
        let pack = RulePack::parse(&format!("[pack]\nname = 'fixture'\n[[cleaner]]\nid = 'fixture.system'\nname = 'Sample'\n[[cleaner.part]]\nid = 'cache'\ntitle = 'Cache'\nrisk = 'green'\npaths = [{paths}]\nwhy = 'fixture'\n")).unwrap();
        let tree = Arc::new(sprawl_core::scan(drive, |_| {}).unwrap());
        let fixture = FixtureAnalysis {
            drive: dir.path().to_path_buf(),
            packs: vec![pack],
            owner_tools: false,
            places: sprawl_advisor::privacy::Places { local: home.join("Local"), roaming: home.join("Roaming") },
            home,
        };
        let (report, _) = analyse_in(&tree, 1, &Memory::fresh(), false, 0, Some(&fixture), || false, &NoLiveSources);
        assert!(report.findings.iter().any(|f| f.path == ordinary));
        for path in protected {
            assert!(report.held.iter().any(|(f, _)| f.path == path), "generic cache under {} should be held", path.display());
        }
    }

    #[test]
    fn the_map_takes_risk_reclaim_and_owners_from_the_report_by_node() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "map-inputs").unwrap();
        let drive = dir.path();
        let cache = drive.join(r"Sample\Cache");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::File::create(cache.join("data")).unwrap().set_len(1 << 20).unwrap();
        std::fs::create_dir_all(drive.join("Other")).unwrap();
        std::fs::File::create(drive.join(r"Other\mine.txt")).unwrap().set_len(10).unwrap();
        let pack = RulePack::parse(&format!("[pack]\nname = 'fixture'\n[[cleaner]]\nid = 'fixture.sample'\nname = 'Sample'\n[[cleaner.part]]\nid = 'cache'\ntitle = 'Cache'\nrisk = 'green'\npaths = ['{}']\nwhy = 'fixture'\n", cache.display())).unwrap();
        let tree = Arc::new(sprawl_core::scan(drive, |_| {}).unwrap());
        let fixture = FixtureAnalysis {
            drive: drive.to_path_buf(),
            packs: vec![pack],
            owner_tools: false,
            places: sprawl_advisor::privacy::Places { local: drive.join("Local"), roaming: drive.join("Roaming") },
            home: drive.join("Home"),
        };
        let (report, _) = analyse_in(&tree, 1, &Memory::fresh(), false, 0, Some(&fixture), || false, &NoLiveSources);
        let i = report.findings.iter().position(|f| f.path == cache).expect("the cache is a finding");
        let node = report.nodes[i].expect("it is in the scan");
        let m = map_inputs(&tree, &report);
        assert_eq!(m.risk.len(), tree.nodes.len());
        assert!(m.risk[node] > 0, "the finding's own node is lit");
        assert_eq!(m.risk[tree.nodes.iter().position(|x| x.name == "Other").unwrap()], 0, "what is not in a finding is not");
        // what it can free is counted at the finding and in every folder above it
        let mut at = Some(node);
        while let Some(k) = at {
            assert!(m.reclaim[k] >= report.findings[i].bytes, "{}", tree.nodes[k].name);
            at = tree.nodes[k].parent;
        }
        assert_eq!(m.reclaim[tree.nodes.iter().position(|x| x.name == "Other").unwrap()], 0);
        // a report of another tree (its node numbers mean nothing here) gives the map nothing
        let other = sprawl_core::scan(&drive.join("Other"), |_| {}).unwrap();
        assert!(other.nodes.len() != tree.nodes.len());
        assert_eq!(map_inputs(&other, &report), MapInputs::default());
    }

    #[test]
    fn fixture_analysis_uses_supplied_packs_and_presence_without_any_live_source() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sealed-report").unwrap();
        let home = dir.path().to_path_buf();
        // A literal percent-delimited segment must stay part of a fixture path, even if
        // the process also defines a variable by that name.
        let present = home.join("Sample %APPDATA%");
        let local = home.join("Local %APPDATA%");
        let catalogue_cache = present.join("Cache");
        let shape_cache = local.join(r"Uncatalogued\Cache");
        let protected_cache = local.join(r"1Password\Cache");
        for cache in [&catalogue_cache, &shape_cache, &protected_cache] {
            std::fs::create_dir_all(cache).unwrap();
            std::fs::File::create(cache.join("data")).unwrap().set_len(1 << 20).unwrap();
        }
        let pack = RulePack::parse(&format!("[pack]\nname = 'fixture'\n[[cleaner]]\nid = 'fixture.present'\nname = 'Sample'\npresent = ['{}']\n[[cleaner.part]]\nid = 'cache'\ntitle = 'Cache'\nrisk = 'green'\npaths = ['{}\\Cache', '{}']\nwhy = 'fixture'\n", present.display(), present.display(), protected_cache.display())).unwrap();
        let tree = Arc::new(sprawl_core::scan(&home, |_| {}).unwrap());
        let fixture = FixtureAnalysis {
            drive: dir.path().to_path_buf(),
            packs: vec![pack],
            owner_tools: false,
            places: sprawl_advisor::privacy::Places { local, roaming: home.join("Roaming") },
            home,
        };
        let (report, _) = analyse_in(&tree, 1, &Memory::fresh(), true, 0, Some(&fixture), || false, &NoLiveSources);
        let i = report.catalogue.iter().position(|d| d.id == "fixture.present").unwrap();
        assert_eq!(report.presence[i], Presence::InScan);
        assert!(report.registry_counts.is_empty());
        assert!(report.findings.iter().any(|f| f.path == catalogue_cache), "literal rule path");
        assert!(report.findings.iter().any(|f| f.path == shape_cache), "literal shape root");
        assert!(report.held.iter().any(|(f, _)| f.path == protected_cache), "protected in supplied LocalAppData");
    }
}
