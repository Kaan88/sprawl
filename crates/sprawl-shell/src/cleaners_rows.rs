//! The Cleaners tab's rows and its rules for ticks, shared by the front ends: the applications
//! and their parts as listed for a report, what an application's tick takes, a part's size as
//! it really is, the application being open, and the ticks the tab remembers. Moved from the
//! WinUI crate's `cleaners.rs`: the items that were free already are unchanged but for
//! visibility and imports; those that were `State` methods take what they read of the state as
//! arguments, with their bodies otherwise unchanged. Nothing here deletes.

use std::collections::{BTreeMap, HashMap, HashSet};

use sprawl_advisor::cleaners::{Class, Closed, Presence, GROUPS, SHAPE};
use sprawl_advisor::memory::Memory;
use sprawl_advisor::{Finding, Risk, Source};

use crate::advisor_report::Report;
use crate::cleaners_logic::group_of;
use crate::cleanup_logic::{key, untickable};

/// Bulk choices must use the actual finding's raised risk and current gates, not catalogue risk.
pub fn auto_finding(f: &Finding, counted: bool, quiet: bool) -> bool {
    matches!(f.risk, Risk::Green | Risk::Amber) && !f.other_account() && !quiet && !f.privacy()
        && crate::cleanup_logic::counts_as_space(f) && untickable(f, counted).is_none()
        && crate::cleanup_logic::held_in_app(f).is_none()
}

pub fn auto_takes(r: &Report, i: usize) -> bool {
    auto_finding(&r.findings[i], r.counted[i], r.quiet.contains(&key(&r.findings[i].path)))
}

/// What an application's box takes, both as the box is drawn and as a press on it ticks:
/// the user's press, so the user's own files too (Orange: the review asks "my own files"), but
/// never a privacy part (ticked one by one), another account's files, or what can't be ticked.
/// The box was drawn from the part's risk while the press took only Green and Amber findings, so
/// an Amber part over the user's own folder (a cleaner for a project in Documents) showed a box
/// that a press left empty.
pub fn box_finding(f: &Finding, counted: bool, quiet: bool) -> bool {
    f.risk <= Risk::Orange && !f.other_account() && !quiet && !f.privacy()
        && untickable(f, counted).is_none() && crate::cleanup_logic::held_in_app(f).is_none()
}

pub fn box_takes(r: &Report, i: usize) -> bool {
    box_finding(&r.findings[i], r.counted[i], r.quiet.contains(&key(&r.findings[i].path)))
}

/// Report generations of the tab's own reads: apart from the scans' own.
pub const OWN_GEN: u64 = 1 << 62;

/// What a failed own read drops besides the report: the ticks, a review and a single pick made
/// in an earlier own read. A scan's ticks stay.
pub fn own_failed_drops(c: &mut crate::cleanup_logic::Cleanup) {
    if c.ticked_for().is_some_and(|g| g >= OWN_GEN) {
        c.forget_ticks();
    }
}

/// One cleaner as listed.
pub struct ClRow {
    pub id: String,
    pub name: String,
    pub group: &'static str,
    /// Index into the report's catalogue (None: the "found by shape" list).
    pub def: Option<usize>,
    pub presence: Presence,
    pub parts: Vec<PartRow>,
}

pub struct PartRow {
    pub key: String,
    pub title: String,
    pub risk: Risk,
    pub class: Class,
    pub closed: Closed,
    pub cost: String,
    pub why: String,
    pub info: bool,
    /// It clears a folder (so "keep the last N days" applies).
    pub clears: bool,
    pub keep_days: Option<u32>,
    /// The findings that are this part (indices into the report).
    pub findings: Vec<usize>,
}

impl PartRow {
    pub fn bytes(&self, r: &Report) -> u64 {
        self.findings.iter().filter(|&&i| r.counted[i]).map(|&i| r.findings[i].bytes).sum()
    }

    /// The findings that can be ticked.
    pub fn tickable<'a>(&'a self, r: &'a Report) -> impl Iterator<Item = usize> + 'a {
        self.findings.iter().copied().filter(move |&i| untickable(&r.findings[i], r.counted[i]).is_none())
    }
}

/// The cleaners to list for report `r`, in order: by group, then the biggest first. Cleaners
/// whose application isn't on this PC are left out.
pub fn cleaner_layout(r: &Report) -> Vec<ClRow> {
    let mut by_rule: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, f) in r.findings.iter().enumerate() {
        if let Source::Rule(id) = &f.source {
            by_rule.entry(id.as_str()).or_default().push(i);
        }
    }
    let mut rows: Vec<ClRow> = Vec::new();
    for (k, d) in r.catalogue.iter().enumerate() {
        // the privacy cleaners have a group of their own (privacy_group), never these rows
        if sprawl_advisor::privacy::is_privacy_id(&d.id) || sprawl_advisor::rules::reserved_id(&d.id) {
            continue;
        }
        let presence = r.presence.get(k).cloned().unwrap_or(Presence::Absent);
        if presence == Presence::Absent {
            continue;
        }
        // thousands come from the community files: only those with something here
        if sprawl_advisor::community::is_community(&d.id) && !d.parts.iter().any(|p| by_rule.contains_key(p.rule.as_str())) {
            continue;
        }
        let parts = d
            .parts
            .iter()
            .map(|p| PartRow {
                key: p.rule.clone(),
                title: p.title.clone(),
                risk: p.risk,
                class: p.class,
                closed: p.closed,
                cost: p.cost.clone(),
                why: p.why.clone(),
                info: p.info,
                clears: p.clears,
                keep_days: p.keep_days,
                findings: by_rule.get(p.rule.as_str()).cloned().unwrap_or_default(),
            })
            .collect();
        rows.push(ClRow { id: d.id.clone(), name: d.name.clone(), group: group_of(&d.group), def: Some(k), presence, parts });
    }
    // caches of programs no cleaner knows, one part each
    let shape: Vec<PartRow> = by_rule
        .get(SHAPE)
        .into_iter()
        .flatten()
        .map(|&i| {
            let f = &r.findings[i];
            PartRow {
                key: part_key(SHAPE, &f.path).into_owned(),
                title: f.title.clone(),
                risk: f.risk,
                class: Class::Space,
                closed: Closed::Warn,
                cost: "The program downloads or makes these again; it may be slower once.".into(),
                why: f.evidence.first().cloned().unwrap_or_default(),
                info: false,
                clears: true,
                keep_days: None,
                findings: vec![i],
            }
        })
        .collect();
    if !shape.is_empty() {
        rows.push(ClRow { id: SHAPE.into(), name: "Other apps (found by shape)".into(), group: "Other", def: None, presence: Presence::InScan, parts: shape });
    }
    // caches of programs built on Chromium, known by their folder
    let chromium: Vec<PartRow> = by_rule
        .get(sprawl_advisor::chromium::ID)
        .into_iter()
        .flatten()
        .map(|&i| {
            let f = &r.findings[i];
            PartRow {
                key: part_key(sprawl_advisor::chromium::ID, &f.path).into_owned(),
                title: f.title.clone(),
                risk: f.risk,
                class: Class::Space,
                closed: Closed::Warn,
                cost: "The program downloads or makes these again; it may be slower once.".into(),
                why: f.evidence.first().cloned().unwrap_or_default(),
                info: false,
                clears: true,
                keep_days: None,
                findings: vec![i],
            }
        })
        .collect();
    if !chromium.is_empty() {
        rows.push(ClRow { id: sprawl_advisor::chromium::ID.into(), name: "Apps built on Chromium (recognised)".into(), group: "Other", def: None, presence: Presence::InScan, parts: chromium });
    }
    let size = |c: &ClRow| -> u64 { c.parts.iter().map(|p| p.bytes(r)).sum() };
    rows.sort_by_key(|c| (GROUPS.iter().position(|g| *g == c.group).unwrap_or(GROUPS.len()), c.id == SHAPE, std::cmp::Reverse(size(c))));
    rows
}

/// A part's size as it really is, and whether all of it is exact: each counted finding's
/// figure as `size` gives it, the one figure every display shows
/// ([`crate::cleanup_logic::Cleanup::review_size`]: counted in the selection as it is now,
/// else the scan's, "up to" where a count may differ).
pub fn part_true(r: &Report, p: &PartRow, size: impl Fn(&sprawl_advisor::Finding) -> (u64, bool)) -> (u64, bool) {
    let mut all = true;
    let bytes = p
        .findings
        .iter()
        .filter(|&&i| r.counted[i])
        .map(|&i| {
            let (b, up_to) = size(&r.findings[i]);
            all &= !up_to;
            b
        })
        .sum();
    (bytes, all)
}

/// Catalogue parts share a rule id. A discovered cache has a part of its own per path.
pub(crate) fn part_key<'a>(rule: &'a str, path: &std::path::Path) -> std::borrow::Cow<'a, str> {
    if rule == SHAPE || rule == sprawl_advisor::chromium::ID {
        key(path).into()
    } else {
        rule.into()
    }
}

/// The user's retention choice for this part, bounded below by the definition's own value.
pub fn part_days(p: &PartRow, chosen: &BTreeMap<String, u32>) -> u32 {
    let def = p.keep_days.unwrap_or(0);
    chosen.get(&p.key).copied().unwrap_or(def).max(def)
}

/// The application of `f`'s cleaner part when it is open (or when that can't be told and the
/// part must have it closed), with what that means for the part. `now`: the programs running,
/// as last read (None: unknown).
pub fn app_open(r: &Report, f: &Finding, now: Option<&HashSet<String>>) -> Option<(String, Closed)> {
    let Source::Rule(id) = &f.source else { return None };
    let (d, p) = sprawl_advisor::cleaners::part_of(&r.catalogue, id)?;
    if d.running.is_empty() || p.closed == Closed::No {
        return None;
    }
    open_as(sprawl_advisor::procs::any_running(&d.running, now), p.closed).map(|c| (d.name.clone(), c))
}

/// The paths "Tick my usual ones" would tick, of those not ticked already.
pub fn usual_keys(r: &Report, memory: &Memory, ticked: &HashSet<String>) -> Vec<String> {
    usual_keys_in(r, memory, ticked, |i| auto_takes(r, i))
}

pub fn usual_keys_in(r: &Report, memory: &Memory, ticked: &HashSet<String>, auto_takes: impl Fn(usize) -> bool) -> Vec<String> {
    let usual = &memory.usual;
    if usual.is_empty() {
        return Vec::new();
    }
    r.findings
        .iter()
        .enumerate()
        .filter(|(i, f)| auto_takes(*i) && matches!(&f.source, Source::Rule(id) if usual.contains(id)
            && sprawl_advisor::cleaners::selection_fingerprint(&r.catalogue, id).is_some_and(|fp| memory.usual_definitions.get(id) == Some(&fp))))
        .map(|(_, f)| key(&f.path))
        .filter(|k| !ticked.contains(k))
        .collect()
}

/// The ticks the Cleaners tab puts back when it opens: the user's own from last time, for parts
/// whose definition is still the one they were ticked for, of what Sprawl would tick itself.
pub fn remembered_keys(r: &Report, rows: &[ClRow], memory: &Memory) -> Vec<String> {
    remembered_keys_in(r, rows, memory, |i| auto_takes(r, i))
}

pub fn remembered_keys_in(r: &Report, rows: &[ClRow], memory: &Memory, auto_takes: impl Fn(usize) -> bool) -> Vec<String> {
    let want = &memory.cleaner_ticks;
    rows.iter().flat_map(|c| c.parts.iter()).filter(|p| want.contains(&p.key)
        && sprawl_advisor::cleaners::selection_fingerprint(&r.catalogue, &p.key).is_some_and(|fp| memory.cleaner_tick_definitions.get(&p.key) == Some(&fp)))
        .flat_map(|p| p.findings.iter().copied().filter(|&i| auto_takes(i)).map(|i| key(&r.findings[i].path))).collect()
}

/// What the Cleaners tab remembers after the user changed a tick: the parts of this report
/// ticked whole now, with the parts remembered before that aren't in it, and the definition
/// each was ticked for. None: nothing changed from what `memory` holds.
pub fn ticks_to_remember(r: &Report, rows: &[ClRow], ticked: &HashSet<String>, memory: &Memory) -> Option<(Vec<String>, BTreeMap<String, String>)> {
    ticks_to_remember_in(r, rows, ticked, memory, |i| untickable(&r.findings[i], r.counted[i]).is_none())
}

pub fn ticks_to_remember_in(r: &Report, rows: &[ClRow], ticked: &HashSet<String>, memory: &Memory, tickable: impl Fn(usize) -> bool) -> Option<(Vec<String>, BTreeMap<String, String>)> {
    // the parts of this report as ticked now; remembered parts not here stay remembered
    let here: HashSet<&str> = rows.iter().flat_map(|c| c.parts.iter()).filter(|p| p.findings.iter().copied().any(&tickable)).map(|p| p.key.as_str()).collect();
    let mut now: Vec<String> = memory.cleaner_ticks.iter().filter(|k| !here.contains(k.as_str())).cloned().collect();
    now.extend(
        rows.iter()
            .flat_map(|c| c.parts.iter())
            .filter(|p| {
                let mut eligible = p.findings.iter().copied().filter(|&i| tickable(i)).peekable();
                eligible.peek().is_some() && eligible.all(|i| ticked.contains(&key(&r.findings[i].path)))
            })
            .map(|p| p.key.clone()),
    );
    now.sort();
    now.dedup();
    // Only explicit choices made for definitions present now receive a new binding.
    let mut definitions = memory.cleaner_tick_definitions.clone();
    definitions.retain(|id, _| now.contains(id));
    for id in now.iter().filter(|id| here.contains(id.as_str())) {
        if let Some(fp) = sprawl_advisor::cleaners::selection_fingerprint(&r.catalogue, id) { definitions.insert(id.clone(), fp); }
    }
    (now != memory.cleaner_ticks || definitions != memory.cleaner_tick_definitions).then_some((now, definitions))
}

/// Whether "Tick enough for N GB" may pick `f`: not what can't be undone, nor git's removals.
pub fn goal_may_pick(f: &Finding) -> bool {
    !crate::advisor_findings::gone_for_good(f) && !matches!(&f.source, Source::Rule(id) if id == sprawl_advisor::devgit::WORKTREE || id == sprawl_advisor::devgit::CLONE)
}

/// The goal box's text as bytes: "20", "20 GB", "2,5" (two and a half), "1,000" (a thousand).
/// None for anything else, nothing, or a goal of a million GB or more.
pub fn goal_bytes(text: &str) -> Option<u64> {
    let t = text.trim().trim_end_matches(['G', 'g', 'B', 'b', ' ']).replace(' ', "");
    // "1,000" is a thousand; "2,5" is two and a half
    let t = match t.split_once(',') {
        Some((_, after)) if t.contains('.') || (after.len() == 3 && !after.contains(',')) => t.replace(',', ""),
        _ => t.replace(',', "."),
    };
    let gb: f64 = t.parse().ok()?;
    (gb > 0.0 && gb < 1e6).then_some((gb * (1u64 << 30) as f64) as u64)
}

/// What an application's own tick takes: its parts that free space and are safe or amber.
/// Privacy parts and the user's own files are ticked one by one.
pub fn app_tick_takes(p: &PartRow) -> bool {
    !p.info && p.class == Class::Space && p.risk <= Risk::Amber
}

/// What an application counts as for a part that wants it `closed`, given whether its programs
/// are running (`None`: Windows couldn't say): open as `closed` when running, open as `Must`
/// when that can't be told and the part must have it closed, otherwise not open.
pub fn open_as(running: Option<bool>, closed: Closed) -> Option<Closed> {
    match running {
        Some(true) => Some(closed),
        None if closed == Closed::Must => Some(Closed::Must),
        _ => None,
    }
}

#[cfg(test)]
mod open_as_tests {
    use sprawl_advisor::cleaners::Closed;

    #[test]
    fn an_app_that_cant_be_told_counts_as_open_only_for_a_part_that_must_have_it_closed() {
        assert_eq!(super::open_as(None, Closed::Must), Some(Closed::Must));
        assert_eq!(super::open_as(None, Closed::Warn), None);
        assert_eq!(super::open_as(Some(true), Closed::Must), Some(Closed::Must));
        assert_eq!(super::open_as(Some(true), Closed::Warn), Some(Closed::Warn));
        assert_eq!(super::open_as(Some(false), Closed::Must), None);
        assert_eq!(super::open_as(Some(false), Closed::Warn), None);
    }
}

#[cfg(test)]
mod own_failed_tests {
    use super::*;

    #[test]
    fn a_failed_read_drops_the_old_reads_ticks_only() {
        let mut c = crate::cleanup_logic::Cleanup::default();
        c.no_ticks(OWN_GEN + 3);
        c.toggle("c:/x".into());
        c.begin_review();
        c.toggle_privacy("c:/y".into());
        own_failed_drops(&mut c);
        assert!(c.ticked().is_empty() && c.ticked_for().is_none() && !c.is_reviewing() && c.privacy_ticked().is_empty());
        // a scan's ticks aren't the tab's own read's
        let mut c = crate::cleanup_logic::Cleanup::default();
        c.no_ticks(7);
        c.toggle("c:/x".into());
        own_failed_drops(&mut c);
        assert_eq!(c.ticked().len(), 1);
    }
}
