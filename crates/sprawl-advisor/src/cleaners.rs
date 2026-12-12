//! Cleaners: a BleachBit-like list of applications, each with parts that can be cleaned.
//!
//! A cleaner lives in a rule pack beside the rules. Its parts are rules with a few more fields,
//! so there is one matching engine and one clean-up path: a part's matches are findings, ticked,
//! reviewed and removed like any other. A cleaner can also group rules of its pack by id.
//!
//! ```toml
//! [[cleaner]]
//! id = "app.discord"
//! name = "Discord"
//! group = "Chat"                      # Browsers | Chat | Games | Media | Developer tools | Windows | Other
//! present = ['%APPDATA%\discord']     # listed when one of these is in the scan (or on disk)
//! running = ["Discord.exe"]           # process names that mean the app is open
//! rules = ["some.rule"]               # rules of this pack shown as parts
//!
//!   [[cleaner.part]]
//!   id = "cache"
//!   title = "Cache"
//!   class = "space"                   # space | privacy (privacy: Sprawl's own cleaners only)
//!   risk = "green"
//!   paths = ['%APPDATA%\discord\Cache', '%APPDATA%\discord\Code Cache']
//!   action = "clear"                  # clear (default for a folder) | remove | match
//!   keep_days = 0                     # for clear: leave what changed in the last N days
//!   closed = "warn"                   # must | warn | no: what an open app means for this part
//!   cost = "Images and pages load again the first time."
//!   why = "Copies of things Discord downloaded. It fetches them again."
//! ```

use serde::{Deserialize, Serialize};

use crate::finding::{Remedy, Risk};
use crate::rules::{Act, Kind, Rule, RulePack};

/// Space cleaning removes copies; privacy cleaning removes the only record of something.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Class {
    #[default]
    Space,
    Privacy,
}

/// What it means for a part when its application is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Closed {
    /// It can't be cleaned while the app is open.
    Must,
    /// Files the app holds are skipped; the review says so.
    #[default]
    Warn,
    /// The app being open doesn't matter.
    No,
}

pub const GROUPS: &[&str] = &["Browsers", "Chat", "Games", "Media", "Developer tools", "Windows", "Other"];

/// The smallest part a cleaner shows (the Findings list keeps its own, larger thresholds).
pub const PART_MIN: u64 = 1 << 20;

/// The smallest part listed now: [`PART_MIN`], or more if the user raised it.
pub fn part_min() -> u64 {
    crate::tuning::get(&crate::tuning::PART_MIN_KB) << 10
}

fn other() -> String {
    "Other".into()
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Cleaner {
    pub id: String,
    pub name: String,
    #[serde(default = "other")]
    pub group: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub present: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running: Vec<String>,
    /// Rules of the same pack, shown as parts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
    #[serde(default, rename = "part", skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "is_space")]
    pub class: Class,
    pub risk: Risk,
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "is_dir_kind")]
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Act>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_days: Option<u32>,
    #[serde(default)]
    pub closed: Closed,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cost: String,
    pub why: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub admin: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_bytes: Option<u64>,
}

fn is_space(c: &Class) -> bool {
    *c == Class::Space
}

fn is_dir_kind(k: &Kind) -> bool {
    *k == Kind::Dir
}

/// The rule id of a part.
pub fn part_rule_id(cleaner: &str, part: &str) -> String {
    format!("{cleaner}/{part}")
}

fn plain_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 60 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

impl Part {
    /// The rule that finds this part.
    pub fn rule(&self, cleaner: &Cleaner) -> Rule {
        // named after its application, so the review and the log say whose cache it is
        let title = format!("{}: {}", cleaner.name, self.title);
        let mut r = Rule::new(&part_rule_id(&cleaner.id, &self.id), &title, self.paths.clone(), self.risk, Remedy::Delete, &self.why);
        r.owner = Some(cleaner.name.clone());
        r.kind = self.kind;
        // keep_days says clear
        r.action = self.action.or(self.keep_days.map(|_| Act::Clear));
        r.pattern = self.pattern.clone();
        r.keep_days = self.keep_days;
        r.admin = self.admin;
        r.min_bytes = Some(self.min_bytes.unwrap_or_else(part_min));
        r.cost = (!self.cost.is_empty()).then(|| self.cost.clone());
        r
    }
}

/// Check a pack's cleaners and turn their parts into rules (`RulePack::parse` calls this).
pub(crate) fn expand(pack: &RulePack) -> Result<Vec<Rule>, String> {
    let mut out: Vec<Rule> = Vec::new();
    let mut ids = std::collections::HashSet::new();
    let rule_ids: std::collections::HashSet<&str> = pack.rules.iter().map(|r| r.id.as_str()).collect();
    let mut grouped = std::collections::HashSet::new();
    for c in &pack.cleaners {
        if !plain_id(&c.id) || !ids.insert(c.id.to_lowercase()) {
            return Err(format!("cleaner id \"{}\" is empty, not plain, or used twice", c.id));
        }
        if c.name.trim().is_empty() || c.name.len() > 60 {
            return Err(format!("cleaner {} needs a name (60 characters at most)", c.id));
        }
        if !GROUPS.contains(&c.group.as_str()) {
            return Err(format!("cleaner {}: group must be one of {}", c.id, GROUPS.join(", ")));
        }
        if c.parts.is_empty() && c.rules.is_empty() {
            return Err(format!("cleaner {} has no parts", c.id));
        }
        if c.parts.len() + c.rules.len() > 40 || c.present.len() > 8 || c.running.len() > 8 {
            return Err(format!("cleaner {}: at most 40 parts, 8 present paths and 8 process names", c.id));
        }
        // a process name, not a path or a pattern
        if c.running.iter().any(|p| p.is_empty() || p.len() > 64 || p.contains(['\\', '/', '*', '?', ':']) || !p.to_lowercase().ends_with(".exe")) {
            return Err(format!("cleaner {}: running names a program file, like Discord.exe", c.id));
        }
        for r in &c.rules {
            if !rule_ids.contains(r.as_str()) {
                return Err(format!("cleaner {} groups rule {r}, which isn't in this pack", c.id));
            }
            if !grouped.insert(r.clone()) {
                return Err(format!("rule {r} is in two cleaners"));
            }
        }
        let mut parts = std::collections::HashSet::new();
        for p in &c.parts {
            if !plain_id(&p.id) || p.id.contains('.') || !parts.insert(p.id.to_lowercase()) {
                return Err(format!("cleaner {}: part id \"{}\" is empty, not plain, or used twice", c.id, p.id));
            }
            if p.title.trim().is_empty() || p.why.trim().is_empty() {
                return Err(format!("cleaner {}: part {} needs a title and a why", c.id, p.id));
            }
            if p.risk == Risk::Red {
                return Err(format!("cleaner {}: part {} is red; a part is something that can go", c.id, p.id));
            }
            // privacy parts are compiled into Sprawl (crate::privacy), in no pack: not a file on
            // disk, not an import, not a model's proposal, not the built-in TOML either
            if p.class == Class::Privacy {
                return Err(format!("cleaner {}: part {} is class privacy; privacy cleaners come only built into Sprawl, never from a rule pack", c.id, p.id));
            }
            // "only with the app closed" needs a program to look for: without one nothing is checked
            if p.closed == Closed::Must && c.running.is_empty() {
                return Err(format!("cleaner {}: part {} says closed = \"must\" but the cleaner names no program in running", c.id, p.id));
            }
            if p.action == Some(Act::Remove) && p.keep_days.is_some() {
                return Err(format!("cleaner {}: part {}: keep_days is only for clear", c.id, p.id));
            }
            let r = p.rule(c);
            if rule_ids.contains(r.id.as_str()) {
                return Err(format!("part {} has the id of a rule", r.id));
            }
            r.check()?;
            out.push(r);
        }
    }
    Ok(out)
}

/// One cleaner as the Cleaners section shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct CleanerDef {
    pub id: String,
    pub name: String,
    pub group: String,
    pub present: Vec<String>,
    pub running: Vec<String>,
    /// From the build (not a file on disk).
    pub builtin: bool,
    pub pack: String,
    pub parts: Vec<PartDef>,
    /// The definition as written (TOML), for "Show the definition".
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PartDef {
    /// The rule whose findings are this part's.
    pub rule: String,
    pub title: String,
    pub class: Class,
    pub risk: Risk,
    pub closed: Closed,
    pub cost: String,
    pub why: String,
    /// The definition's "keep the last N days" (a clear only).
    pub keep_days: Option<u32>,
    pub clears: bool,
    /// A tip only: nothing to tick.
    pub info: bool,
    /// The paths it looks at.
    pub paths: Vec<String>,
}

/// Remembered choices apply only to the exact cleaner semantics and provenance reviewed.
pub fn selection_fingerprint(definitions: &[CleanerDef], part: &str) -> Option<String> {
    let (definition, _) = part_of(definitions, part)?;
    Some(crate::community::fingerprint(&format!("{definition:?}")))
}

/// What cleaner `c` finds in `tree` now: (parts with something, bytes). For an AI's proposal:
/// it must match something in the scan, and the card says how much.
pub fn match_now(tree: &sprawl_core::Tree, c: &Cleaner) -> Result<(usize, u64), String> {
    let mut pack = RulePack::empty("check");
    pack.cleaners.push(c.clone());
    let pack = RulePack::parse(&toml::to_string(&pack).map_err(|e| e.to_string())?)?;
    let found = crate::rules::run(tree, std::slice::from_ref(&pack));
    let mut parts = std::collections::HashSet::new();
    let mut bytes = 0;
    for f in &found {
        if let crate::Source::Rule(id) = &f.source {
            parts.insert(id.clone());
            bytes += f.bytes;
        }
    }
    Ok((parts.len(), bytes))
}

/// Folders no cleaner looks into, directly in %LOCALAPPDATA% and %APPDATA%, of `min` bytes or
/// more, the biggest first: where the AI could be asked for a cleaner.
pub fn unclaimed(tree: &sprawl_core::Tree, catalogue: &[CleanerDef], min: u64) -> Vec<(std::path::PathBuf, u64)> {
    let roots: Vec<String> = ["%LOCALAPPDATA%", "%APPDATA%"].iter().map(|v| crate::rules::expand(v)).filter(|r| !r.contains('%')).collect();
    unclaimed_in(tree, catalogue, min, &roots)
}

pub fn unclaimed_in(tree: &sprawl_core::Tree, catalogue: &[CleanerDef], min: u64, roots: &[String]) -> Vec<(std::path::PathBuf, u64)> {
    unclaimed_with(tree, catalogue, min, roots, crate::rules::expand)
}

pub fn unclaimed_fixture(tree: &sprawl_core::Tree, catalogue: &[CleanerDef], min: u64, roots: &[String]) -> Vec<(std::path::PathBuf, u64)> {
    unclaimed_with(tree, catalogue, min, roots, str::to_owned)
}

fn unclaimed_with(tree: &sprawl_core::Tree, catalogue: &[CleanerDef], min: u64, roots: &[String], resolve: impl Fn(&str) -> String) -> Vec<(std::path::PathBuf, u64)> {
    // Windows' own and Sprawl's, and folders of installed programs rather than their data
    const SKIP: &[&str] = &["microsoft", "packages", "programs", "temp", "sprawl", "comms", "connecteddevicesplatform", "d3dscache", "crashdumps", "publishers", "virtualstore"];
    let claims: Vec<String> = catalogue
        .iter()
        .flat_map(|d| d.parts.iter().flat_map(|p| p.paths.iter()).chain(d.present.iter()))
        .map(|p| resolve(p).to_lowercase())
        .collect();
    let mut out = Vec::new();
    for root in roots {
        let Some(n) = crate::find_path(tree, std::path::Path::new(root)) else { continue };
        let low = format!("{}\\", root.trim_end_matches('\\').to_lowercase());
        for &c in &tree.nodes[n].children {
            let node = &tree.nodes[c];
            let name = node.name.to_lowercase();
            if !node.is_dir || node.is_reparse_point() || node.size < min || SKIP.contains(&name.as_str()) {
                continue;
            }
            let claimed = claims.iter().any(|p| p.strip_prefix(&low).and_then(|rest| rest.split('\\').next()).is_some_and(|seg| crate::rules::seg_match(seg, &name)));
            if !claimed {
                out.push((std::path::PathBuf::from(format!("{low}{}", node.name)), node.size));
            }
        }
    }
    out.sort_by_key(|x| std::cmp::Reverse(x.1));
    out
}

/// The cleaner and part a rule's findings belong to.
pub fn part_of<'a>(catalogue: &'a [CleanerDef], rule: &str) -> Option<(&'a CleanerDef, &'a PartDef)> {
    catalogue.iter().find_map(|d| d.parts.iter().find(|p| p.rule == rule).map(|p| (d, p)))
}

/// The cleaners as text, for the read-only MCP tool: each application found, its parts and
/// sizes. `parts`: (cleaner name, part title, risk, bytes, paths).
/// A cleaner's parts for a model: (id, title, risk, bytes, paths, ticked).
pub type PartText = (String, String, Risk, u64, Vec<String>, bool);

pub fn as_text(rows: &[(String, Vec<PartText>)]) -> String {
    let mut s = String::new();
    for (name, parts) in rows {
        let total: u64 = parts.iter().map(|p| p.3).sum();
        s += &format!("## {name} ({})\n", sprawl_core::format_size(total));
        for (id, title, risk, bytes, paths, ticked) in parts {
            s += &format!("- {title}: {} [{risk:?}] [id: {id}]{}", sprawl_core::format_size(*bytes), if *ticked { " (ticked)" } else { "" });
            if !paths.is_empty() {
                s += &format!(" at {}", paths.join(", "));
            }
            s += "\n";
        }
    }
    if s.is_empty() {
        s = "No cleaner has anything in this scan.".into();
    }
    s + "\nRead-only: the user ticks parts in Sprawl's Advisor (Cleaners) and presses Clean up.\n"
}

/// The id of the "found by shape" cleaner, and of its findings' rule.
pub const SHAPE: &str = "shape.cache";

/// [`catalogue`], and with `privacy_cleaners` on (the setting [`crate::privacy::SETTING`], off by
/// default) the privacy cleaners after it. With it off, nothing about them is listed.
pub fn catalogue_with(packs: &[RulePack], privacy_cleaners: bool) -> Vec<CleanerDef> {
    let mut out = catalogue(packs);
    if privacy_cleaners {
        out.extend(crate::privacy::catalogue());
    }
    out
}

/// Every cleaner of `packs`, the built-in pack first. Local cleaners whose id is taken are left
/// out (a local pack can't stand in for a built-in cleaner). No privacy cleaner: no pack can
/// hold one (see [`catalogue_with`]).
pub fn catalogue(packs: &[RulePack]) -> Vec<CleanerDef> {
    let mut out: Vec<CleanerDef> = Vec::new();
    let ordered = packs.iter().filter(|p| p.trusted).chain(packs.iter().filter(|p| !p.trusted));
    for pack in ordered {
        for c in &pack.cleaners {
            if out.iter().any(|d| d.id.eq_ignore_ascii_case(&c.id)) {
                continue;
            }
            let mut parts: Vec<PartDef> = Vec::new();
            for id in &c.rules {
                let Some(r) = pack.rules.iter().find(|r| &r.id == id) else { continue };
                parts.push(PartDef {
                    rule: r.id.clone(),
                    title: r.title.clone(),
                    class: Class::Space,
                    risk: r.risk,
                    closed: Closed::Warn,
                    cost: r.cost.clone().unwrap_or_default(),
                    why: r.why.clone(),
                    keep_days: r.keep_days,
                    clears: r.action == Some(Act::Clear) || (r.action.is_none() && r.remedy == Remedy::Delete && r.kind != Kind::File),
                    info: !matches!(r.remedy, Remedy::Delete | Remedy::Command),
                    paths: r.paths.clone(),
                });
            }
            for p in &c.parts {
                let r = p.rule(c);
                parts.push(PartDef {
                    rule: r.id.clone(),
                    title: p.title.clone(),
                    class: p.class,
                    risk: p.risk,
                    closed: if p.class == Class::Privacy { Closed::Must } else { p.closed },
                    cost: p.cost.clone(),
                    why: p.why.clone(),
                    keep_days: p.keep_days,
                    clears: r.action.unwrap_or(if p.kind == Kind::File { Act::Remove } else { Act::Clear }) == Act::Clear,
                    info: false,
                    paths: p.paths.clone(),
                });
            }
            let mut text = toml::to_string(&Wrap { cleaner: vec![c.clone()] }).unwrap_or_default();
            // the rules it groups, written out too
            for id in &c.rules {
                if let Some(r) = pack.rules.iter().find(|r| &r.id == id) {
                    text += &toml::to_string(&RuleWrap { rule: vec![r.clone()] }).unwrap_or_default();
                }
            }
            out.push(CleanerDef {
                id: c.id.clone(),
                name: c.name.clone(),
                group: c.group.clone(),
                present: c.present.clone(),
                running: c.running.clone(),
                builtin: pack.trusted,
                pack: if pack.trusted { "Sprawl's built-in rules".into() } else { pack.pack.name.clone() },
                parts,
                text,
            });
        }
    }
    out
}

#[derive(Serialize)]
struct Wrap {
    cleaner: Vec<Cleaner>,
}

#[derive(Serialize)]
struct RuleWrap {
    rule: Vec<Rule>,
}

/// Where a cleaner's application is, for this scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Presence {
    /// In the scan (one of its `present` paths, or something to clean).
    InScan,
    /// On this PC, outside the scan: the drive to scan.
    Elsewhere(std::path::PathBuf),
    Absent,
}

/// The folders to read for the cleaners when no scan covers them: the fixed start of every
/// path a cleaner part names (up to its first wildcard), with the profile's AppData (where the
/// Chromium recogniser and the guesses by shape look), each existing, none inside another.
/// Any account's folder (`Users\*`) is this user's: another account's isn't this tab's to
/// clean. Never a drive's root, nor a wildcard straight under a drive's folder
/// (`C:\Windows\*.log`): those are left to a scan of the drive. Where an application is
/// installed (`present`) isn't read: it only says the application is there.
pub fn scan_roots(catalogue: &[CleanerDef]) -> Vec<std::path::PathBuf> {
    let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let home = std::env::var("USERPROFILE").ok();
    let mut pats: Vec<String> = catalogue.iter().flat_map(|d| d.parts.iter().flat_map(|p| p.paths.iter().cloned())).collect();
    pats.extend(["%LOCALAPPDATA%", "%APPDATA%", r"%USERPROFILE%\AppData\LocalLow"].map(String::from));
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    for p in pats {
        let e = crate::rules::expand(&p);
        let mut e = match e.strip_prefix("?:") {
            Some(rest) => format!("{sys}{rest}"),
            None => e,
        };
        // any account's: this one's
        let users = format!(r"{}\users\*\", sys.to_lowercase());
        if e.to_lowercase().starts_with(&users) {
            let Some(h) = &home else { continue };
            e = format!(r"{}\{}", h.trim_end_matches('\\'), &e[users.len()..]);
        }
        if e.contains('%') {
            continue;
        }
        let segs: Vec<&str> = e.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
        let fixed: Vec<&str> = segs.iter().copied().take_while(|s| !s.contains(['*', '?'])).collect();
        // a drive and at least one folder; with a wildcard after it, two
        let wild = fixed.len() < segs.len();
        if fixed.len() < 2 + usize::from(wild) || !fixed[0].ends_with(':') {
            continue;
        }
        let path = std::path::PathBuf::from(format!("{}\\{}", fixed[0], fixed[1..].join("\\")));
        if path.is_dir() {
            // a part that is this whole folder: read its parent, since the safety checks never
            // offer a scan's own top folder; not when that is a drive's own folder (C:\Windows)
            // nor a profile's own folder (C:\Users\name): that would read Documents and all
            // the rest to open the tab; the part's folder is read, and held back as a scan's top
            let parent = path.parent().filter(|p| !wild && p.components().count() > 3 && !is_profile(p) && p.is_dir());
            roots.push(parent.map_or(path.clone(), |p| p.to_path_buf()));
        } else if let Some(parent) = path.parent().filter(|p| p.components().count() > 3 && !is_profile(p) && p.is_dir() && path.extension().is_some()) {
            // a file the part names: its folder, when that isn't a drive's own folder
            // (C:\Windows\MEMORY.DMP is left to a scan of the drive)
            roots.push(parent.to_path_buf());
        }
    }
    let low = |p: &std::path::Path| p.to_string_lossy().to_lowercase();
    roots.sort_by_key(|p| low(p));
    roots.dedup_by_key(|p| low(p));
    let all = roots.clone();
    roots.retain(|r| !all.iter().any(|o| o != r && low(r).starts_with(&format!("{}\\", low(o)))));
    roots
}

/// Large Windows folders the Cleaners tab's quick read leaves to a scan of the drive: reading
/// them makes the tab slow to open for what is a command to run anyway.
pub const HEAVY: &[&str] = &[r"%SystemRoot%\WinSxS", r"%SystemDrive%\Windows.old"];

/// The folders the Cleaners tab reads with no scan, and those it leaves out (`HEAVY`, and
/// anything inside them), for a scan of the drive.
pub fn quick_roots(catalogue: &[CleanerDef]) -> (Vec<std::path::PathBuf>, Vec<std::path::PathBuf>) {
    let heavy: Vec<String> = HEAVY.iter().map(|h| crate::rules::expand(h).trim_end_matches('\\').to_lowercase()).filter(|h| !h.contains('%')).collect();
    scan_roots(catalogue).into_iter().partition(|r| {
        let r = r.to_string_lossy().trim_end_matches('\\').to_lowercase();
        !heavy.iter().any(|h| r == *h || r.starts_with(&format!("{h}\\")) || h.starts_with(&format!("{r}\\")))
    })
}

/// Whether `path` (a part's path, as written) is in a folder `quick_roots` left out.
pub fn left_out(path: &str, out: &[std::path::PathBuf]) -> bool {
    left_out_with(path, out, crate::rules::expand)
}

fn left_out_with(path: &str, out: &[std::path::PathBuf], resolve: impl FnOnce(&str) -> String) -> bool {
    if out.is_empty() {
        return false;
    }
    let p = resolve(path).to_lowercase();
    out.iter().any(|o| {
        let o = o.to_string_lossy().trim_end_matches('\\').to_lowercase();
        p == o || p.starts_with(&format!("{o}\\"))
    })
}

/// A user's profile folder (`X:\Users\name`, or this user's %USERPROFILE% wherever it is).
fn is_profile(p: &std::path::Path) -> bool {
    let low = |p: &std::path::Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    if std::env::var_os("USERPROFILE").is_some_and(|h| low(std::path::Path::new(&h)) == low(p)) {
        return true;
    }
    p.parent().is_some_and(|u| u.components().count() == 3 && u.file_name().is_some_and(|n| n.eq_ignore_ascii_case("users")))
}

/// The scan contains an application path or a finding belonging to the cleaner.
fn presence_in_scan(tree: &sprawl_core::Tree, def: &CleanerDef, found: bool, pattern: fn(&str) -> crate::rules::Pattern) -> bool {
    found || (!def.present.is_empty() && !crate::rules::matching_nodes(tree,
        &def.present.iter().map(|p| pattern(p)).collect::<Vec<_>>()).is_empty())
}

/// In a fixture, match paths as supplied without expanding variables from the process.
pub fn fixture_presence(tree: &sprawl_core::Tree, def: &CleanerDef, found: bool) -> bool {
    presence_in_scan(tree, def, found, crate::rules::Pattern::expanded)
}

/// Check scan evidence, then look for built-in applications elsewhere on this PC.
pub fn presence(tree: &sprawl_core::Tree, def: &CleanerDef, found: bool) -> Presence {
    if presence_in_scan(tree, def, found, crate::rules::Pattern::new) {
        return Presence::InScan;
    }
    // Imported and proposed text can describe scan evidence, never initiate filesystem
    // probes merely to decide whether to display a cleaner.
    if !def.builtin { return Presence::Absent; }
    let excluded = crate::exclusions::configured();
    let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from);
    for p in &def.present {
        let e = crate::rules::expand(p);
        if e.contains(['*', '?', '%']) {
            continue;
        }
        let path = std::path::Path::new(&e);
        if crate::exclusions::intersects(path, &excluded) || crate::finding::other_account(path, home.as_deref()) { continue; }
        if let Ok(held) = sprawl_core::local::directory(path) {
            let path = &held.path;
            if let Some(std::path::Component::Prefix(pre)) = path.components().next() {
                return Presence::Elsewhere(std::path::PathBuf::from(format!("{}\\", pre.as_os_str().to_string_lossy())));
            }
        }
    }
    Presence::Absent
}

/// The smallest finding of each grouped rule that the Findings list shows (its own threshold);
/// smaller ones show in Cleaners only.
pub fn list_min(packs: &[RulePack], rule: &str) -> Option<u64> {
    if rule == SHAPE || rule == crate::chromium::ID {
        return Some(crate::rules::default_min());
    }
    if rule.contains('/') {
        // a part: the Findings list shows it from the usual size
        return packs.iter().flat_map(|p| p.part_rules.iter()).find(|r| r.id == rule).map(|_| crate::rules::default_min());
    }
    let grouped = packs.iter().any(|p| p.cleaners.iter().any(|c| c.rules.iter().any(|r| r == rule)));
    if !grouped {
        return None;
    }
    packs.iter().flat_map(|p| p.rules.iter()).find(|r| r.id == rule).map(|r| r.min_bytes.unwrap_or_else(crate::rules::default_min))
}

/// Whether a rule is grouped into a cleaner (its findings are kept from [`PART_MIN`]).
pub(crate) fn grouped(pack: &RulePack, rule: &str) -> bool {
    pack.cleaners.iter().any(|c| c.rules.iter().any(|r| r == rule))
}

/// Folders called `Cache`, `Code Cache` or `GPUCache` directly inside an application's folder in
/// AppData that no rule or cleaner knows: "Other apps (found by shape)". Amber, never ticked by
/// Sprawl, named after the application's folder. `seen`: lower-case paths already found.
pub fn by_shape(tree: &sprawl_core::Tree, seen: &std::collections::HashSet<String>) -> Vec<crate::Finding> {
    let roots: Vec<_> = ["%LOCALAPPDATA%", "%APPDATA%"].iter().map(|p| crate::rules::expand(p))
        .filter(|p| !p.contains('%')).collect();
    by_shape_in(tree, seen, &roots)
}

pub(crate) fn by_shape_in(tree: &sprawl_core::Tree, seen: &std::collections::HashSet<String>, roots: &[String]) -> Vec<crate::Finding> {
    use crate::finding::{Action, Finding, Source};
    let names = ["Cache", "Code Cache", "GPUCache"];
    // a folder here that isn't an application's
    let skip = ["temp", "microsoft", "packages", "crashdumps", "programs", "google", "mozilla", "bravesoftware", "nvidia", "amd", "d3dscache", "npm-cache", "pip", "yarn", "pnpm"];
    let mut pats = Vec::new();
    for base in roots {
        for n in names {
            pats.push(crate::rules::Pattern::expanded(&format!(r"{base}\*\{n}")));
        }
    }
    let mut out = Vec::new();
    for n in crate::rules::matching_nodes(tree, &pats) {
        let node = &tree.nodes[n];
        if !node.is_dir || node.size < part_min() || node.is_reparse_point() {
            continue;
        }
        let path = tree.path_of(n);
        let key = path.to_string_lossy().to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        let Some(app) = node.parent.map(|p| tree.nodes[p].name.clone()) else { continue };
        if skip.contains(&app.to_lowercase().as_str()) || app.starts_with('.') {
            continue;
        }
        let mut f = Finding {
            path,
            owner: Some(app.clone()),
            bytes: node.size,
            risk: Risk::Amber,
            remedy: Remedy::Delete,
            command: None,
            title: format!("{app}: {}", node.name),
            evidence: vec![
                format!("A folder named {} directly inside {app}'s folder in AppData. Programs keep copies of downloaded things there and fetch them again.", node.name),
                "Found by its shape: Sprawl has no cleaner for this program, so check it yourself.".into(),
                format!("{} files in {} folders", node.files, node.folders),
            ],
            confidence: 0.7,
            source: Source::Rule(SHAPE.into()),
            allow_protected: false,
            trusted: true,
            builtin: true,
            on_path: true,
            action: None,
            admin: false,
            carved: Vec::new(),
            gain: None,
            forced_from: None,
        };
        f.set_action(Action::Clear { days: 0 }, false);
        out.push(f);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(cleaner: &str) -> Result<RulePack, String> {
        RulePack::parse(&format!("[pack]\nname = 'x'\n[[rule]]\nid = 'r.one'\ntitle = 'One'\nwhy = 'w'\nrisk = 'green'\nremedy = 'delete'\npaths = ['C:\\a\\b']\n{cleaner}\n"))
    }

    const GOOD: &str = "[[cleaner]]\nid = 'app.x'\nname = 'X'\ngroup = 'Chat'\nrunning = ['X.exe']\nrules = ['r.one']\n[[cleaner.part]]\nid = 'cache'\ntitle = 'Cache'\nrisk = 'green'\npaths = ['C:\\x\\Cache']\nwhy = 'copies'\ncost = 'Slower once.'\n[[cleaner.part]]\nid = 'logs'\ntitle = 'Logs'\nrisk = 'green'\npaths = ['C:\\x\\logs']\naction = 'match'\npattern = '*.log'\nwhy = 'logs'\n";

    /// The quick read leaves the large Windows folders out, and says which parts that touches.
    #[test]
    fn the_quick_read_leaves_the_large_windows_folders_out() {
        let packs = [crate::RulePack::builtin()];
        let (read, out) = quick_roots(&catalogue(&packs));
        let has = |v: &[std::path::PathBuf], end: &str| v.iter().any(|p| p.to_string_lossy().to_lowercase().ends_with(end));
        assert!(!has(&read, r"\winsxs") && !has(&read, r"\windows.old"), "{read:?}");
        if std::path::Path::new(&crate::rules::expand(r"%SystemRoot%\WinSxS")).is_dir() {
            assert!(has(&out, r"\winsxs"), "{out:?}");
            assert!(left_out(r"%SystemRoot%\WinSxS", &out));
        }
        // the small Windows places stay in it
        assert!(!left_out(r"%SystemRoot%\Temp", &out) && !left_out(r"%SystemRoot%\Minidump", &out));
        assert!(!left_out(r"%SystemRoot%\WinSxSFake", &out));
    }

    #[test]
    fn no_omitted_roots_need_no_path_expansion() {
        assert!(!left_out_with(r"%SystemRoot%\Cache", &[], |_| panic!("expanded a path with no omitted roots")));
    }

    #[test]
    fn scan_roots_are_the_fixed_starts_of_what_cleaners_name() {
        // not in %TEMP%: that is inside AppData, which is a root of its own
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("target").join(format!("sprawl-roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let base = std::path::PathBuf::from(std::fs::canonicalize(&base).unwrap().to_string_lossy().trim_start_matches(r"\\?\"));
        let _ = std::fs::remove_dir_all(&base);
        for d in [r"app\Cache", r"app\User Data\Default", r"other\logs", "alone"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        let b = base.display().to_string();
        let part = |paths: Vec<String>| PartDef { rule: "r".into(), title: "t".into(), class: Class::Space, risk: Risk::Green, closed: Closed::No, cost: String::new(), why: String::new(), keep_days: None, clears: true, info: false, paths };
        let def = CleanerDef {
            id: "x".into(),
            name: "X".into(),
            group: "Other".into(),
            present: vec![format!(r"{b}\alone")],
            running: vec![],
            builtin: true,
            pack: "p".into(),
            parts: vec![
                part(vec![format!(r"{b}\app\Cache"), format!(r"{b}\app\User Data\*\Cache")]),
                part(vec![format!(r"{b}\other\logs\*.log"), format!(r"{b}\missing\x"), r"?:\**\Thumbs.db".into(), r"%NOPE_NOT_SET%\x".into(), r"%SystemDrive%\Windows\*.log".into()]),
                // any account's folder: this user's
                part(vec![r"%SystemDrive%\Users\*\AppData\Local\sprawl-roots-test-none".into(), r"%SystemDrive%\Users\*\AppData\Local".into()]),
                // a folder straight inside the profile: never the whole profile
                part(vec![r"%USERPROFILE%\AppData".into()]),
            ],
            text: String::new(),
        };
        let roots = scan_roots(&[def]);
        let mine: Vec<String> = roots.iter().filter(|p| p.starts_with(&base)).map(|p| p.strip_prefix(&base).unwrap().display().to_string()).collect();
        // a part that is a whole folder (app\Cache): its parent is read, since a scan's own top
        // folder is never offered; the drive's root and unset names left out; missing ones dropped
        assert_eq!(mine, ["app", r"other\logs"], "{roots:?}");        // only where the application is: not read
        assert!(!roots.iter().any(|p| p.ends_with("alone")));
        assert!(!roots.iter().any(|p| p.components().count() < 3), "never a drive's root: {roots:?}");
        assert!(!roots.iter().any(|p| p.to_string_lossy().eq_ignore_ascii_case(r"C:\Windows")), "nor a wildcard straight under a drive's folder: {roots:?}");
        // a profile's AppData, whichever profile the tests run as (others change USERPROFILE)
        assert!(roots.iter().any(|p| p.ends_with("AppData") && p.to_string_lossy().to_lowercase().contains(r"\users\")), "{roots:?}");
        assert!(!roots.iter().any(|p| p.ends_with("Users")), "{roots:?}");
        assert!(!roots.iter().any(|p| is_profile(p)), "never a whole profile: {roots:?}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn cleaners_parse_into_rules() {
        let p = pack(GOOD).unwrap();
        assert_eq!(p.part_rules.len(), 2);
        assert_eq!(p.part_rules[0].id, "app.x/cache");
        assert_eq!(p.part_rules[0].min_bytes, Some(PART_MIN));
        assert_eq!(p.part_rules[1].action, Some(Act::Match));
        let c = catalogue(&[p.clone()]);
        assert_eq!(c[0].parts.len(), 3, "the grouped rule and two parts");
        assert_eq!(c[0].parts[0].rule, "r.one");
        assert!(c[0].text.contains("[[cleaner]]") && c[0].text.contains("[[rule]]"));
        // written back, it reads the same
        let again = RulePack::parse(&toml::to_string(&p).unwrap()).unwrap();
        assert_eq!(again.part_rules.len(), 2);
        assert_eq!(again.rules.len(), 1, "parts aren't written out as rules");
    }

    #[test]
    fn remembered_choices_expire_on_semantics_or_provenance_changes() {
        let original = catalogue(&[pack(GOOD).unwrap()]);
        let part = &original[0].parts[0].rule;
        let fingerprint = selection_fingerprint(&original, part).unwrap();
        assert_eq!(selection_fingerprint(&original.clone(), part).unwrap(), fingerprint);
        for field in 0..3 {
            let mut changed = original.clone();
            match field {
                0 => changed[0].parts[0].paths.push(r"C:\broader".into()),
                1 => changed[0].builtin = !changed[0].builtin,
                _ => changed[0].text.push_str("\n# revised definition"),
            }
            assert_ne!(selection_fingerprint(&changed, part).unwrap(), fingerprint);
        }
        assert_eq!(selection_fingerprint(&original, "missing"), None);
        let legacy: crate::memory::Memory = toml::from_str("usual = ['app.x/cache']\ncleaner_ticks = ['app.x/cache']").unwrap();
        assert!(legacy.usual_definitions.is_empty() && legacy.cleaner_tick_definitions.is_empty(), "legacy IDs alone cannot authorize restoration");
    }

    /// Every built-in part that deletes names a place the never-list allows (a part on it would
    /// only ever be held back), or exactly one of the cache carve-outs of its own cleaner, then
    /// clearing it with the browser closed.
    #[test]
    fn builtin_parts_are_outside_the_never_list() {
        std::env::set_var("SystemDrive", "C:");
        std::env::set_var("SystemRoot", r"C:\Windows");
        std::env::set_var("ProgramData", r"C:\ProgramData");
        let never = crate::safety::Never::default_list();
        let pack = RulePack::builtin();
        assert!(pack.cleaners.len() >= 12);
        let mut carved = 0;
        for c in &pack.cleaners {
            for part in &c.parts {
                let r = part.rule(c);
                for p in &r.paths {
                    // a profile as Chromium names one, for `Profile *`
                    let sample = crate::memory::sample_path(&p.replace(r"\Profile *\", r"\Profile 1\"));
                    assert!(!crate::rules::expand(p).contains('%'), "{p}");
                    if never.hit(&sample).is_none() {
                        continue;
                    }
                    let co = crate::safety::cache_carve_out(&sample).unwrap_or_else(|| panic!("{} {p} -> {sample} is on the never-list", r.id));
                    assert_eq!(co.cleaner, c.id, "{p}: another cleaner's carve-out");
                    assert_eq!(part.closed, Closed::Must, "{}: a carve-out part needs the browser closed", r.id);
                    assert_eq!(part.action, Some(Act::Clear), "{}: a carve-out is cleared, never removed", r.id);
                    assert!(part.class == Class::Space && part.risk >= Risk::Amber && part.keep_days.is_none(), "{}", r.id);
                    carved += 1;
                }
                assert!(r.command.is_none() && !r.allow_protected, "{}", r.id);
            }
        }
        assert_eq!(carved, 18, "Chrome, Edge and Brave: three caches, Default and Profile N");
        // every rule is in at most one cleaner, and the cleaners' text loads again
        for d in catalogue(&[pack.clone()]) {
            let text = format!("[pack]\nname = 'x'\n{}", d.text);
            assert!(RulePack::parse(&text).is_ok(), "{}: {text}", d.id);
        }
    }

    /// A cleaner on a real folder: its parts become findings with the right action and title,
    /// and the catalogue finds them by rule id.
    #[test]
    fn a_cleaner_finds_its_parts() {
        let (dir, _cleanup) = crate::fixtures::dir("sprawl-cl");
        std::fs::create_dir_all(dir.join("App").join("Cache")).unwrap();
        std::fs::create_dir_all(dir.join("App").join("logs")).unwrap();
        std::fs::write(dir.join("App").join("Cache").join("a.bin"), vec![1u8; 2 << 20]).unwrap();
        std::fs::write(dir.join("App").join("logs").join("old.log"), vec![1u8; 3 << 20]).unwrap();
        std::fs::write(dir.join("App").join("settings.json"), b"{}").unwrap();
        let tree = sprawl_core::scan(&dir, |_| {}).unwrap();
        let base = dir.display().to_string().replace('\'', "''");
        let text = format!(
            "[pack]\nname = 'x'\n[[cleaner]]\nid = 'app.t'\nname = 'Test app'\npresent = ['{base}\\App']\n[[cleaner.part]]\nid = 'cache'\ntitle = 'Cache'\nrisk = 'green'\npaths = ['{base}\\App\\Cache']\nwhy = 'w'\n[[cleaner.part]]\nid = 'logs'\ntitle = 'Logs'\nrisk = 'green'\npaths = ['{base}\\App\\logs']\naction = 'match'\npattern = '*.log'\nwhy = 'w'\n"
        );
        let mut pack = RulePack::parse(&text).unwrap();
        pack.trusted = true;
        let found = crate::rules::run(&tree, &[pack.clone()]);
        assert_eq!(found.len(), 2, "{found:?}");
        let cache = found.iter().find(|f| f.source == crate::Source::Rule("app.t/cache".into())).unwrap();
        assert_eq!(cache.title, "Test app: Cache");
        assert_eq!(cache.action, Some(crate::finding::Action::Clear { days: 0 }));
        let logs = found.iter().find(|f| f.source == crate::Source::Rule("app.t/logs".into())).unwrap();
        assert_eq!(logs.action, Some(crate::finding::Action::Match { pattern: "*.log".into() }));
        let cat = catalogue(&[pack]);
        assert_eq!(cat[0].parts.iter().map(|p| p.rule.as_str()).collect::<Vec<_>>(), ["app.t/cache", "app.t/logs"]);
        assert_eq!(presence(&tree, &cat[0], false), Presence::InScan);
        // found by shape: a Cache folder of an unknown program
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What the AI proposes is made plain and amber, and checked like a hand-made pack.
    #[test]
    fn ai_cleaners_are_checked() {
        let c: Cleaner = serde_json::from_value(serde_json::json!({
            "id": "Tool X!", "name": "Tool X", "group": "Other", "running": ["ToolX.exe"],
            "part": [{"id": "cache", "title": "Cache", "risk": "green", "paths": ["%LOCALAPPDATA%\\ToolX\\Cache"], "why": "copies"}]
        }))
        .unwrap();
        let mut m = crate::memory::Memory::default();
        m.propose_cleaner(crate::memory::CleanerProposal { cleaner: c.clone(), note: String::new() }).unwrap();
        let got = &m.cleaner_proposals[0].cleaner;
        assert_eq!(got.id, "local.ToolX");
        assert_eq!(got.parts[0].risk, Risk::Amber, "a proposal is at least amber");
        assert!(m.propose_cleaner(crate::memory::CleanerProposal { cleaner: c.clone(), note: String::new() }).is_err(), "the same id twice");
        let mut bad = c.clone();
        bad.id = "docs".into();
        bad.parts[0].paths = vec![r"%USERPROFILE%\Documents".into()];
        assert!(m.propose_cleaner(crate::memory::CleanerProposal { cleaner: bad, note: String::new() }).is_err(), "the never-list");
        let mut bad = c.clone();
        bad.id = "priv".into();
        bad.parts[0].class = Class::Privacy;
        bad.parts[0].closed = Closed::Must;
        assert!(m.propose_cleaner(crate::memory::CleanerProposal { cleaner: bad, note: String::new() }).is_err(), "privacy comes only with Sprawl");
        let mut bad = c;
        bad.id = "admin".into();
        bad.parts[0].admin = true;
        let mut m2 = crate::memory::Memory::default();
        m2.propose_cleaner(crate::memory::CleanerProposal { cleaner: bad, note: String::new() }).unwrap();
        assert!(!m2.cleaner_proposals[0].cleaner.parts[0].admin, "never as administrator");
    }

    #[test]
    fn must_be_closed_needs_a_program() {
        let must = GOOD.replacen("risk = 'green'\npaths = ['C:\\x\\Cache']", "risk = 'green'\nclosed = 'must'\npaths = ['C:\\x\\Cache']", 1);
        assert_ne!(must, GOOD);
        assert!(pack(&must).and_then(|p| expand(&p)).is_ok(), "with running = ['X.exe']");
        let none = must.replace("running = ['X.exe']\n", "");
        assert_ne!(none, must);
        let err = pack(&none).and_then(|p| expand(&p)).unwrap_err();
        assert!(err.contains("names no program"), "{err}");
    }

    #[test]
    fn unclaimed_folders_are_found() {
        let (dir, _cleanup) = crate::fixtures::dir("sprawl-uncl");
        for d in ["Known", "Unknown", "Microsoft", "Tiny"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        for d in ["Known", "Unknown", "Microsoft"] {
            std::fs::write(dir.join(d).join("a.bin"), vec![1u8; 2 << 20]).unwrap();
        }
        let tree = sprawl_core::scan(&dir, |_| {}).unwrap();
        let def = CleanerDef {
            id: "k".into(),
            name: "K".into(),
            group: "Other".into(),
            present: vec![format!("{}\\Kn*", dir.display())],
            running: vec![],
            builtin: true,
            pack: "x".into(),
            parts: vec![],
            text: String::new(),
        };
        let mut imported = def.clone();
        imported.builtin = false;
        imported.present = vec![dir.join("Known").display().to_string()];
        assert_eq!(presence(&tree, &imported, false), Presence::InScan, "untrusted presence can use existing scan evidence");
        let elsewhere = sprawl_core::scan(&dir.join("Tiny"), |_| {}).unwrap();
        assert_eq!(presence(&elsewhere, &imported, false), Presence::Absent, "untrusted presence never probes a real but unscanned directory");
        imported.present = vec![r"\\unreachable.invalid\share\app".into()];
        assert_eq!(presence(&elsewhere, &imported, false), Presence::Absent);
        let got = unclaimed_in(&tree, &[def], 1 << 20, &[dir.display().to_string()]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].0.ends_with("Unknown"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_cleaners_are_refused() {
        for bad in [
            GOOD.replace("group = 'Chat'", "group = 'Stuff'"),
            GOOD.replace("rules = ['r.one']", "rules = ['r.two']"),
            GOOD.replace("running = ['X.exe']", "running = ['C:\\\\x\\\\X.exe']"),
            GOOD.replace("id = 'logs'", "id = 'cache'"),
            GOOD.replace("risk = 'green'\npaths = ['C:\\x\\logs']", "risk = 'red'\npaths = ['C:\\x\\logs']"),
            GOOD.replace("pattern = '*.log'", "pattern = 'a\\\\*.log'"),
            GOOD.replace("why = 'logs'", "why = 'logs'\nclass = 'privacy'"),
            GOOD.replace("why = 'logs'", "why = 'logs'\ncommand = 'x'"),
            format!("{GOOD}[[cleaner]]\nid = 'app.x'\nname = 'Y'\nrules = []\n"),
        ] {
            assert!(pack(&bad).is_err(), "{bad}");
        }
    }
}
