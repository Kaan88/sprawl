//! Community cleaners: winapp2.ini and BleachBit's CleanerML, downloaded from their GitHub
//! repositories (never bundled with Sprawl, so their licences stay with their files) and turned
//! into Sprawl's own cleaner format entry by entry.
//!
//! Only what Sprawl's format can say survives: folders under the fixed `%VAR%` list, file
//! patterns, the process check. Registry keys, excludes, database edits, files of a folder's top
//! level only, and anything the never-list or the local-pack checks refuse are left out, each with
//! a reason the user can read. What is kept stays untrusted for good: at least amber, never
//! ticked by Sprawl, never privacy, and unusable until the user turns each cleaner on (the app
//! keeps that choice only while the cleaner's definition is unchanged).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::cleaners::{Cleaner, Closed, Part};
use crate::finding::Risk;
use crate::rules::{Act, Kind, RulePack};

pub const WINAPP2_URL: &str = "https://raw.githubusercontent.com/MoscaDotTo/Winapp2/master/Winapp2.ini";
pub const CLEANERML_LIST: &str = "https://api.github.com/repos/bleachbit/cleanerml/contents/release";
const CLEANERML_RAW: &str = "https://raw.githubusercontent.com/bleachbit/cleanerml/master/release/";
pub const WINAPP2: &str = "winapp2.";
pub const BLEACHBIT: &str = "bleachbit.";
/// How often the files are fetched again by themselves.
pub const EVERY: u64 = 7 * 86_400;
const MAX_INI: usize = 8 << 20;
const MAX_XML: usize = 512 << 10;
const MAX_FILES: usize = 200;
const MAX_PACK: usize = 16 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pack {
    Winapp2,
    Bleachbit,
}

impl Pack {
    pub const ALL: [Self; 2] = [Self::Winapp2, Self::Bleachbit];

    pub fn name(self) -> &'static str {
        match self {
            Self::Winapp2 => "winapp2.ini",
            Self::Bleachbit => "BleachBit CleanerML",
        }
    }

    pub fn prefix(self) -> &'static str {
        match self {
            Self::Winapp2 => WINAPP2,
            Self::Bleachbit => BLEACHBIT,
        }
    }

    pub fn owns(self, id: &str) -> bool {
        id.get(..self.prefix().len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(self.prefix()))
    }

    fn file(self) -> &'static str {
        match self {
            Self::Winapp2 => "winapp2.toml",
            Self::Bleachbit => "bleachbit.toml",
        }
    }
}

/// Whether a cleaner or rule id comes from a community file.
pub fn is_community(id: &str) -> bool {
    Pack::ALL.into_iter().any(|pack| pack.owns(id))
}

/// An entry, or a part of one, that wasn't taken over, and why.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LeftOut {
    pub entry: String,
    pub why: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SourceStatus {
    pub name: String,
    pub licence: String,
    pub url: String,
    pub imported: usize,
    #[serde(default)]
    pub left_out: Vec<LeftOut>,
    /// The last download's problem, if it had one (the earlier import is kept then).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// When the files were last fetched (seconds since 1970); 0: never.
    #[serde(default)]
    pub fetched: u64,
    #[serde(default, rename = "source")]
    pub sources: Vec<SourceStatus>,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Where the converted packs and the status are kept.
pub fn dir() -> Option<PathBuf> {
    crate::memory::dir().map(|d| d.join("community"))
}

pub fn status() -> Status {
    status_in(dir().as_deref())
}

pub fn status_in(dir: Option<&Path>) -> Status {
    dir.and_then(|d| std::fs::read_to_string(d.join("status.toml")).ok()).and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
}

/// Whether it is time to fetch the files again.
pub fn due(s: &Status) -> bool {
    due_at(s, now(), crate::tuning::get(&crate::tuning::COMMUNITY_DAYS))
}

pub fn due_at(s: &Status, now: u64, days: u64) -> bool {
    s.fetched == 0 || now.saturating_sub(s.fetched) >= days * 86_400
}

/// The converted packs, each checked whole as it is loaded (a file changed by hand that no
/// longer passes is left out). `taken`: the ids Sprawl's and the user's packs use.
pub fn load(taken: &mut HashSet<String>, disabled: &[Pack]) -> Vec<RulePack> {
    let Some(d) = dir() else { return Vec::new() };
    load_in(&d, taken, disabled)
}

/// The checked community definitions, including cleaners the user has yet to turn on.
pub fn catalogue(disabled: &[Pack]) -> Vec<crate::cleaners::CleanerDef> {
    crate::cleaners::catalogue(&load(&mut taken_ids(), disabled))
}

pub fn catalogue_in(dir: &Path, taken: &mut HashSet<String>) -> Vec<crate::cleaners::CleanerDef> {
    crate::cleaners::catalogue(&load_in(dir, taken, &[]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileRevision {
    id: Option<(u64, u128)>,
    len: u64,
    written_at: u64,
}

pub type PackRevision = [Option<FileRevision>; 2];

/// Atomic replacement changes the file identity even for equal-length catalogues.
pub fn pack_revision(dir: &Path) -> PackRevision {
    Pack::ALL.map(|pack| file_revision(&dir.join(pack.file())))
}

pub fn file_revision(path: &Path) -> Option<FileRevision> {
    use sprawl_core::local::{self, READ_DATA, SHARE_DELETE, SHARE_READ, SHARE_WRITE};
    let parent = path.parent()?;
    let root = local::directory(parent.parent()?).ok()?;
    let folder = root.open_dir_itself(parent.file_name()?.to_str()?, READ_DATA, SHARE_READ | SHARE_WRITE | SHARE_DELETE).ok()?;
    let meta = local::entry_metadata(&folder, path.file_name()?.to_str()?).ok()?;
    Some(FileRevision { id: meta.id, len: meta.len, written_at: meta.written_at })
}

fn load_in(d: &Path, taken: &mut HashSet<String>, disabled: &[Pack]) -> Vec<RulePack> {
    let never = crate::safety::Never::default_list();
    let mut out = Vec::new();
    for source in Pack::ALL.into_iter().filter(|p| !disabled.contains(p)) {
        let p = d.join(source.file());
        let prefix = source.prefix();
        let Ok(m) = std::fs::metadata(&p) else { continue };
        if !m.is_file() || m.len() > MAX_PACK as u64 {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        // against a copy: a check that fails part-way has already taken the ids it passed
        let mut t = taken.clone();
        match crate::memory::check_import_text(&text, prefix, &never, &mut t) {
            Ok(pack) => {
                *taken = t;
                out.push(pack);
            }
            // a file converted under older checks (a part a newer Sprawl refuses): its cleaners
            // one by one, as a fetch checks them, so one refused part doesn't take every other
            // community cleaner with it. Only cleaners are kept, each passing the checks whole.
            Err(_) => {
                // read without the parse's own checks: a newer refusal there would lose the pack
                let Ok(all) = toml::from_str::<RulePack>(text.trim_start_matches('\u{feff}')) else { continue };
                let mut pack = RulePack::empty(&all.pack.name);
                for c in all.cleaners {
                    let mut one = RulePack::empty(&all.pack.name);
                    one.cleaners.push(c.clone());
                    // its ids are taken only when it passes
                    let mut t = taken.clone();
                    let ok = toml::to_string(&one).map_err(|e| e.to_string()).and_then(|x| crate::memory::check_import_text(&x, prefix, &never, &mut t));
                    if let Ok(checked) = ok {
                        *taken = t;
                        pack.cleaners.extend(checked.cleaners);
                    }
                }
                if !pack.cleaners.is_empty() {
                    if let Ok(p) = toml::to_string(&pack).map_err(|e| e.to_string()).and_then(|t| RulePack::parse(&t)) {
                        out.push(RulePack { trusted: false, ..p });
                    }
                }
            }
        }
    }
    out
}

/// Bind approval to this exact definition. Legacy short fingerprints intentionally expire.
pub fn fingerprint(text: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("sha256:{:x}", Sha256::digest(text.as_bytes()))
}

/// Remove disabled community rules before matching and path deduplication. Their full
/// definitions remain in the UI catalogue so the user can review and enable them.
pub fn for_analysis(packs: &[RulePack], approvals: &std::collections::BTreeMap<String, String>) -> Vec<RulePack> {
    let catalogue = crate::cleaners::catalogue_with(packs, false);
    let on: HashSet<&str> = catalogue.iter().filter(|d| is_community(&d.id)
        && approvals.get(&d.id).is_some_and(|hash| *hash == fingerprint(&d.text))).map(|d| d.id.as_str()).collect();
    let allowed = |id: &str| !is_community(id) || on.contains(id.split('/').next().unwrap_or(""));
    packs.iter().cloned().map(|mut pack| {
        pack.rules.retain(|r| allowed(&r.id));
        pack.part_rules.retain(|r| allowed(&r.id));
        pack.cleaners.retain(|c| allowed(&c.id));
        pack
    }).collect()
}

// ------------------------------------------------------------------ fetching

fn fetch(url: &str, max: usize, get: &impl Fn(&str) -> Result<crate::llm::http::Response, String>) -> Result<String, String> {
    let r = get(url)?;
    if r.status != 200 {
        return Err(format!("{url} answered HTTP {}", r.status));
    }
    if r.body.len() > max {
        return Err(format!("{url} is bigger than expected"));
    }
    Ok(r.body)
}

/// Fetch both sources, convert them and keep the result. A source that can't be fetched keeps
/// its earlier import. Nothing about this PC is sent: two plain GETs of public files (and one
/// per CleanerML file).
pub fn update() -> Status {
    update_profile(None, || !crate::offline()).map_or_else(|_| status(), |update| update.status)
}

pub fn update_profile(days: Option<u64>, allowed: impl Fn() -> bool) -> Result<Update, String> {
    let dir = dir().ok_or("APPDATA is not set")?;
    update_with(&dir, days, taken_ids, allowed, get)
}

pub fn get(url: &str) -> Result<crate::llm::http::Response, String> {
    crate::llm::http::get(url, &[("User-Agent", "Sprawl".into()), ("Accept", "*/*".into())], Duration::from_secs(60))
}

/// Use the application's gate before each GET and again before publishing an answer.
pub fn update_with(d: &Path, days: Option<u64>, taken: impl FnOnce() -> HashSet<String>, allowed: impl Fn() -> bool, get: impl Fn(&str) -> Result<crate::llm::http::Response, String>) -> Result<Update, String> {
    let stopped = std::cell::Cell::new(false);
    let check = || {
        if stopped.get() || !allowed() {
            stopped.set(true);
            return Err("Community downloads are off.".to_string());
        }
        Ok(())
    };
    check()?;
    let dir = crate::store::ensure_dir(d).map_err(|e| e.to_string())?;
    // A single download owns the profile from the due check through publication. A second
    // window can neither start a duplicate nor publish an answer from an earlier fetch.
    let _lock = crate::store::try_lock(&dir.path).map_err(|e| {
        if matches!(e.raw_os_error(), Some(32 | 33)) { "Another Sprawl window is fetching community cleaners.".into() } else { e.to_string() }
    })?;
    check()?;
    let status = status_in(Some(&dir.path));
    if let Some(days) = days {
        let newest = Pack::ALL.into_iter().filter_map(|p| std::fs::metadata(dir.path.join(p.file())).ok()?.modified().ok())
            .filter_map(|time| time.duration_since(std::time::UNIX_EPOCH).ok()).map(|age| age.as_secs()).max().unwrap_or(0);
        if !due_at(&Status { fetched: status.fetched.max(newest), sources: Vec::new() }, now(), days) {
            return Ok(Update { status, ..Update::default() });
        }
    }
    let fetch = |url: &str, max| {
        check()?;
        fetch(url, max, &get)
    };
    let mut sources = Vec::new();
    let taken = taken();
    // winapp2.ini
    let mut s = SourceStatus {
        name: Pack::Winapp2.name().into(),
        licence: "CC BY-SA 4.0".into(),
        url: "https://github.com/MoscaDotTo/Winapp2".into(),
        ..Default::default()
    };
    let winapp2 = match fetch(WINAPP2_URL, MAX_INI) {
        Ok(text) => {
            let (cleaners, mut left) = convert_winapp2(&text);
            let (pack, more, n) = finish("winapp2.ini (CC BY-SA 4.0, github.com/MoscaDotTo/Winapp2)", WINAPP2, cleaners, &taken);
            left.extend(more);
            s.imported = n;
            s.left_out = left;
            Some(pack)
        }
        Err(e) => {
            s.error = e;
            None
        }
    };
    sources.push((Pack::Winapp2, s, winapp2));
    // BleachBit's CleanerML, the release folder
    let mut s = SourceStatus {
        name: Pack::Bleachbit.name().into(),
        licence: "GPL-3.0-or-later".into(),
        url: "https://github.com/bleachbit/cleanerml".into(),
        ..Default::default()
    };
    let bleachbit = match fetch_cleanerml(&fetch) {
        Ok((cleaners, mut left)) => {
            let (pack, more, n) = finish("BleachBit CleanerML (GPL-3.0-or-later, github.com/bleachbit/cleanerml)", BLEACHBIT, cleaners, &taken);
            left.extend(more);
            s.imported = n;
            s.left_out = left;
            Some(pack)
        }
        Err(e) => {
            s.error = e;
            None
        }
    };
    sources.push((Pack::Bleachbit, s, bleachbit));
    check()?;
    Ok(publish(&dir.path, status, sources))
}

#[derive(Default)]
pub struct Update {
    pub status: Status,
    pub packs_changed: bool,
    pub status_error: Option<String>,
}

fn publish(dir: &Path, old: Status, sources: Vec<(Pack, SourceStatus, Option<String>)>) -> Update {
    let mut packs_changed = false;
    let mut published = Vec::new();
    for (source, mut s, pack) in sources {
        if let Some(pack) = pack {
            let path = dir.join(source.file());
            if s.imported == 0 || pack.is_empty() {
                s.error = "The download contained no usable cleaners.".into();
            } else if pack.len() > MAX_PACK {
                s.error = "The converted catalogue is larger than 16 MiB.".into();
            } else if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == pack.len() as u64)
                && std::fs::read_to_string(&path).is_ok_and(|old| old == pack) {
                // An identical refresh keeps the checked catalogue and open review current.
            } else {
                match crate::memory::write_atomic(&path, &pack) {
                    Ok(()) => packs_changed = true,
                    Err(e) => s.error = e.to_string(),
                }
            }
        }
        if !s.error.is_empty() {
            s.imported = 0;
            s.left_out.clear();
            if let Some(previous) = old.sources.iter().find(|previous| previous.name == s.name) {
                s.imported = previous.imported;
                s.left_out.clone_from(&previous.left_out);
            }
        }
        published.push(s);
    }
    let status = Status { fetched: now(), sources: published };
    let status_error = toml::to_string(&status).map_err(|e| e.to_string())
        .and_then(|text| crate::memory::write_atomic(&dir.join("status.toml"), &text).map_err(|e| e.to_string())).err();
    Update { status, packs_changed, status_error }
}

fn fetch_cleanerml(fetch: &impl Fn(&str, usize) -> Result<String, String>) -> Result<(Vec<Cleaner>, Vec<LeftOut>), String> {
    let list: serde_json::Value = serde_json::from_str(&fetch(CLEANERML_LIST, 1 << 20)?).map_err(|e| format!("the CleanerML list: {e}"))?;
    let names: Vec<String> = list
        .as_array()
        .ok_or("the CleanerML list isn't a list")?
        .iter()
        .filter_map(|v| v["name"].as_str())
        // a plain file name: the address is Sprawl's own, never one from the answer
        .filter(|n| n.ends_with(".xml") && n.len() <= 80 && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
        .map(String::from)
        .collect();
    if names.is_empty() { return Err("no CleanerML file could be fetched".into()); }
    if names.len() > MAX_FILES { return Err("The CleanerML list has more files than Sprawl can check.".into()); }
    let mut cleaners = Vec::new();
    let mut left = Vec::new();
    for n in names {
        let text = fetch(&format!("{CLEANERML_RAW}{n}"), MAX_XML)?;
        let root = parse_xml(&text).map_err(|e| format!("Couldn't read {n} as XML. {e}"))?;
        if root.name != "cleaner" { return Err(format!("{n} does not contain a cleaner.")); }
        let (cleaner, skipped) = convert_cleanerml_root(&n, root);
        cleaners.extend(cleaner);
        left.extend(skipped);
    }
    Ok((cleaners, left))
}

/// The ids Sprawl's own and the user's packs use (community ids can't take them over).
pub fn taken_ids() -> HashSet<String> {
    let builtin = RulePack::builtin();
    let mut taken: HashSet<String> = builtin.all_rules().map(|r| r.id.to_lowercase()).collect();
    taken.extend(builtin.cleaners.iter().map(|c| format!("cleaner:{}", c.id.to_lowercase())));
    for p in crate::memory::local_packs() {
        taken.extend(p.all_rules().map(|r| r.id.to_lowercase()));
        taken.extend(p.cleaners.iter().map(|c| format!("cleaner:{}", c.id.to_lowercase())));
    }
    taken
}

/// Check each converted cleaner on its own (one that fails is left out with the reason) and
/// write the rest as one pack. Returns (the pack's text, what was left out, how many were kept).
fn finish(pack_name: &str, prefix: &str, cleaners: Vec<Cleaner>, taken: &HashSet<String>) -> (String, Vec<LeftOut>, usize) {
    let never = crate::safety::Never::default_list();
    let mut taken = taken.clone();
    let mut pack = RulePack::empty(pack_name);
    let mut left = Vec::new();
    for c in cleaners {
        let mut one = RulePack::empty(pack_name);
        one.cleaners.push(c.clone());
        let checked = toml::to_string(&one).map_err(|e| e.to_string()).and_then(|t| crate::memory::check_import_text(&t, prefix, &never, &mut taken));
        match checked {
            Ok(checked) => pack.cleaners.extend(checked.cleaners),
            Err(e) => left.push(LeftOut { entry: crate::facts::clean_text(&c.name), why: crate::facts::clean_text(&e) }),
        }
    }
    let n = pack.cleaners.len();
    (toml::to_string(&pack).unwrap_or_default(), left, n)
}

// ------------------------------------------------------------------ shared conversion

/// An id made of the letters and digits of `name`, with `prefix`, at most 60 characters.
fn slug(prefix: &str, name: &str, seen: &mut HashSet<String>) -> String {
    let mut s = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    let s: String = s.trim_end_matches('-').chars().take(50).collect();
    let base = format!("{prefix}{}", if s.is_empty() { "x" } else { &s });
    let mut id = base.clone();
    let mut n = 2;
    while !seen.insert(id.clone()) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// Words in an entry's name that say it is about what the user did, not about space. Those are
/// privacy cleaning, which comes only with Sprawl itself.
const PRIVATE: &[&str] = &[
    "history", "cookie", "autofill", "auto-fill", "session", "password", "recent", "mru", "login", "logon", "form data", "search", "typed", "bookmark",
    "jump list", "jumplist", "preference", "settings", "config", "saved", "favorites", "favourites", "credential", "token", "account", "chat", "message",
    "storage", "sync", "extension", "wallet", "certificate", "web app", "sandbox", "drm", "key", "signin", "sign-in", "privacy",
    "backup", "back-up", "autosave", "autoback", "save", "recover", "snapshot", "archive", "project", "document",
];

/// A path inside a browser profile (`User Data`, `Profiles`): the user's own; even its caches
/// are cleaned only by Sprawl's own cleaners.
fn in_profile(path: &str) -> bool {
    path.split('\\').any(|s| s.eq_ignore_ascii_case("User Data") || s.eq_ignore_ascii_case("Profiles"))
}

fn private_name(name: &str) -> bool {
    let l = name.to_lowercase();
    PRIVATE.iter().any(|w| l.contains(w))
}

/// A path with a source's variable turned into one of Sprawl's, or None when it uses one Sprawl's
/// rules can't name.
fn map_var(path: &str, vars: &[(&str, &str)]) -> Option<String> {
    let p = path.trim().replace('/', "\\");
    let p = p.trim_end_matches('\\');
    for (from, to) in vars {
        if p.get(..from.len()).is_some_and(|head| head.eq_ignore_ascii_case(from)) {
            let rest = &p[from.len()..];
            if rest.is_empty() || rest.starts_with('\\') {
                return Some(format!("{to}{rest}"));
            }
        }
    }
    None
}

fn part(id: String, title: String, risk: Risk, paths: Vec<String>, action: Act, pattern: Option<String>, kind: Kind, why: String) -> Part {
    Part {
        id,
        title: title.chars().take(80).collect(),
        class: Default::default(),
        risk,
        paths,
        kind,
        action: Some(action),
        pattern,
        keep_days: None,
        closed: Closed::Warn,
        cost: String::new(),
        why: why.chars().take(400).collect(),
        admin: false,
        min_bytes: None,
    }
}

fn last_name(path: &str) -> String {
    path.rsplit('\\').find(|s| !s.is_empty() && !s.contains(['*', '?'])).unwrap_or("Files").to_string()
}

// ------------------------------------------------------------------ winapp2.ini

const WINAPP2_VARS: &[(&str, &str)] = &[
    ("%LocalLowAppData%", "%USERPROFILE%\\AppData\\LocalLow"),
    ("%LocalAppData%", "%LOCALAPPDATA%"),
    ("%AppData%", "%APPDATA%"),
    ("%UserProfile%", "%USERPROFILE%"),
    ("%ProgramData%", "%ProgramData%"),
    ("%CommonAppData%", "%ProgramData%"),
    ("%SystemDrive%", "%SystemDrive%"),
    ("%Public%", "%PUBLIC%"),
    ("%Temp%", "%TEMP%"),
];

fn winapp2_group(section: &str, lang: &str) -> &'static str {
    let s = section.to_lowercase();
    if s.contains("browser") || s.contains("chrome") || s.contains("firefox") || s.contains("edge") || matches!(lang, "3026" | "3027" | "3029" | "3030") {
        "Browsers"
    } else if s == "games" {
        "Games"
    } else if lang == "3023" {
        "Media"
    } else if lang == "3025" {
        "Windows"
    } else {
        "Other"
    }
}

/// The values of key `k`, or of `k` with a number after it (FileKey1, FileKey2...).
fn ini_keys<'a>(keys: &'a [(String, String)], k: &'a str) -> impl Iterator<Item = &'a (String, String)> + 'a {
    keys.iter().filter(move |(n, _)| n.eq_ignore_ascii_case(k) || (n.len() > k.len() && n.is_char_boundary(k.len()) && n[..k.len()].eq_ignore_ascii_case(k) && n[k.len()..].chars().all(|c| c.is_ascii_digit())))
}

/// winapp2.ini as cleaners (unchecked yet), and the entries left out.
pub fn convert_winapp2(text: &str) -> (Vec<Cleaner>, Vec<LeftOut>) {
    let mut out = Vec::new();
    let mut left = Vec::new();
    let mut seen = HashSet::new();
    let mut entries: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for line in text.lines() {
        let l = line.trim().trim_start_matches('\u{feff}');
        if l.is_empty() || l.starts_with(';') {
            continue;
        }
        if let Some(name) = l.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            entries.push((name.trim().trim_end_matches('*').trim().to_string(), Vec::new()));
        } else if let (Some((k, v)), Some(e)) = (l.split_once('='), entries.last_mut()) {
            e.1.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    for (name, keys) in entries {
        let mut lo = |why: &str| left.push(LeftOut { entry: name.clone(), why: why.into() });
        if name.is_empty() {
            continue;
        }
        if private_name(&name) {
            lo("about what you did (history, sign-ins, settings): privacy cleaning comes only with Sprawl itself");
            continue;
        }
        if ini_keys(&keys, "ExcludeKey").next().is_some() {
            lo("it keeps some files inside (ExcludeKey), which Sprawl can't express");
            continue;
        }
        let files: Vec<&String> = ini_keys(&keys, "FileKey").map(|(_, v)| v).collect();
        if files.is_empty() {
            if ini_keys(&keys, "RegKey").next().is_some() {
                lo("it only changes the registry, which Sprawl doesn't do");
            }
            continue;
        }
        let warning: Option<String> = ini_keys(&keys, "Warning").map(|(_, v)| v.clone()).next();
        let risk = if warning.is_some() { Risk::Orange } else { Risk::Amber };
        let why = match &warning {
            Some(w) => format!("From winapp2.ini ({name}). Its warning: {w}"),
            None => format!("From winapp2.ini ({name})."),
        };
        let mut parts: Vec<Part> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        for f in files {
            let mut bits = f.split('|');
            let raw = bits.next().unwrap_or("");
            let patterns = bits.next().unwrap_or("*");
            let flags: Vec<String> = bits.map(|b| b.trim().to_uppercase()).collect();
            let Some(path) = map_var(raw, WINAPP2_VARS) else {
                notes.push(format!("{raw}: a folder Sprawl's rules can't name"));
                continue;
            };
            if in_profile(&path) {
                notes.push(format!("{raw}: inside a browser profile, which only Sprawl's own cleaners touch"));
                continue;
            }
            if private_name(&last_name(&path)) {
                notes.push(format!("{raw}: looks like your own data (backups, history, settings)"));
                continue;
            }
            for pat in patterns.split(';').map(str::trim).filter(|p| !p.is_empty()) {
                if pat.contains(['\\', '/']) {
                    notes.push(format!("{raw}|{pat}: a pattern with a folder in it"));
                    continue;
                }
                let all = pat == "*" || pat == "*.*";
                let (act, pattern) = if flags.iter().any(|f| f == "REMOVESELF") {
                    if all {
                        (Act::Remove, None)
                    } else {
                        (Act::Match, Some(pat.to_string()))
                    }
                } else if flags.iter().any(|f| f == "RECURSE") {
                    (Act::Match, Some(if all { "*".to_string() } else { pat.to_string() }))
                } else {
                    notes.push(format!("{raw}|{pat}: only the folder's own files, not its subfolders, which Sprawl can't express"));
                    continue;
                };
                let title = if all { last_name(&path) } else { format!("{} ({pat})", last_name(&path)) };
                parts.push(part(format!("k{}", parts.len() + 1), title, risk, vec![path.clone()], act, pattern, Kind::Dir, why.clone()));
            }
        }
        if parts.is_empty() {
            lo(&notes.first().cloned().unwrap_or_else(|| "nothing Sprawl can express".into()));
            continue;
        }
        if parts.len() > 40 {
            lo("more than 40 parts");
            continue;
        }
        for n in notes {
            left.push(LeftOut { entry: name.clone(), why: format!("part left out: {n}") });
        }
        let section = ini_keys(&keys, "Section").map(|(_, v)| v.as_str()).next().unwrap_or("");
        let lang = ini_keys(&keys, "LangSecRef").map(|(_, v)| v.as_str()).next().unwrap_or("");
        let present: Vec<String> = ini_keys(&keys, "DetectFile").filter_map(|(_, v)| map_var(v, WINAPP2_VARS)).take(8).collect();
        out.push(Cleaner {
            id: slug(WINAPP2, &name, &mut seen),
            name: name.chars().take(60).collect(),
            group: winapp2_group(section, lang).into(),
            present,
            running: Vec::new(),
            rules: Vec::new(),
            parts,
        });
    }
    (out, left)
}

// ------------------------------------------------------------------ CleanerML

/// One XML element: enough of XML for CleanerML (no namespaces, no DTD).
#[derive(Debug, Default)]
struct El {
    name: String,
    attrs: Vec<(String, String)>,
    kids: Vec<El>,
    text: String,
}

impl El {
    fn attr(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }
    fn kids<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a El> + 'a {
        self.kids.iter().filter(move |k| k.name == name)
    }
    fn kid_text(&self, name: &str) -> String {
        self.kids(name).next().map(|k| k.text.trim().to_string()).unwrap_or_default()
    }
    /// Meant for Windows (no `os`, or `windows`).
    fn windows(&self) -> bool {
        self.attr("os").is_none_or(|o| o.eq_ignore_ascii_case("windows"))
    }
}

fn unescape(s: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let end = rest[i..].find(';').ok_or("a broken entity")? + i;
        let ent = &rest[i + 1..end];
        let c = match ent {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ if ent.starts_with("#x") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32).ok_or("a broken entity")?,
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32).ok_or("a broken entity")?,
            _ => return Err(format!("an unknown entity &{ent};")),
        };
        out.push(c);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn parse_xml(s: &str) -> Result<El, String> {
    let s = s.trim_start_matches('\u{feff}');
    let mut stack: Vec<El> = vec![El::default()];
    let mut i = 0;
    let b = s.as_bytes();
    while i < s.len() {
        if b[i] != b'<' {
            let end = s[i..].find('<').map_or(s.len(), |j| i + j);
            let t = unescape(&s[i..end])?;
            stack.last_mut().ok_or("broken")?.text.push_str(&t);
            i = end;
            continue;
        }
        let r = &s[i..];
        if r.starts_with("<!--") {
            i += r.find("-->").ok_or("an unclosed comment")? + 3;
        } else if r.starts_with("<![CDATA[") {
            let end = r.find("]]>").ok_or("an unclosed CDATA")?;
            stack.last_mut().ok_or("broken")?.text.push_str(&r[9..end]);
            i += end + 3;
        } else if r.starts_with("<?") || r.starts_with("<!") {
            i += r.find('>').ok_or("an unclosed declaration")? + 1;
        } else if let Some(r) = r.strip_prefix("</") {
            let end = r.find('>').ok_or("an unclosed tag")?;
            let name = r[..end].trim();
            let el = stack.pop().ok_or("broken")?;
            if el.name != name || stack.is_empty() {
                return Err(format!("</{name}> doesn't close <{}>", el.name));
            }
            stack.last_mut().ok_or("broken")?.kids.push(el);
            i += end + 3;
        } else {
            // a start tag: the name, then attributes up to > or />
            let mut j = 1;
            let rb = r.as_bytes();
            while j < r.len() && !rb[j].is_ascii_whitespace() && rb[j] != b'>' && rb[j] != b'/' {
                j += 1;
            }
            let mut el = El { name: r[1..j].to_string(), ..Default::default() };
            if el.name.is_empty() {
                return Err("an empty tag".into());
            }
            loop {
                while j < r.len() && rb[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j >= r.len() {
                    return Err("an unclosed tag".into());
                }
                if r[j..].starts_with("/>") {
                    stack.last_mut().ok_or("broken")?.kids.push(el);
                    j += 2;
                    break;
                }
                if rb[j] == b'>' {
                    if stack.len() > 32 {
                        return Err("nested too deep".into());
                    }
                    stack.push(el);
                    j += 1;
                    break;
                }
                let eq = r[j..].find('=').ok_or("an attribute without a value")? + j;
                let name = r[j..eq].trim().to_string();
                let mut k = eq + 1;
                while k < r.len() && rb[k].is_ascii_whitespace() {
                    k += 1;
                }
                let q = *rb.get(k).ok_or("an unclosed tag")?;
                if q != b'"' && q != b'\'' {
                    return Err("an attribute value without quotes".into());
                }
                let close = r[k + 1..].find(q as char).ok_or("an unclosed attribute")? + k + 1;
                el.attrs.push((name, unescape(&r[k + 1..close])?));
                j = close + 1;
            }
            i += j;
        }
    }
    let mut root = stack.pop().ok_or("broken")?;
    if !stack.is_empty() {
        return Err("an unclosed element".into());
    }
    root.kids.pop().filter(|_| root.kids.is_empty()).ok_or_else(|| "not one root element".into())
}

const CLEANERML_VARS: &[(&str, &str)] = &[
    ("$localappdatalow", "%USERPROFILE%\\AppData\\LocalLow"),
    ("$localappdata", "%LOCALAPPDATA%"),
    ("$appdata", "%APPDATA%"),
    ("$userprofile", "%USERPROFILE%"),
    ("$programdata", "%ProgramData%"),
    ("$allusersprofile", "%ProgramData%"),
    ("$systemdrive", "%SystemDrive%"),
    ("$public", "%PUBLIC%"),
    ("$temp", "%TEMP%"),
    ("$tmp", "%TEMP%"),
    ("${localappdata}", "%LOCALAPPDATA%"),
    ("${appdata}", "%APPDATA%"),
    ("${userprofile}", "%USERPROFILE%"),
    ("%localappdata%", "%LOCALAPPDATA%"),
    ("%appdata%", "%APPDATA%"),
    ("%userprofile%", "%USERPROFILE%"),
    ("%programdata%", "%ProgramData%"),
    ("%temp%", "%TEMP%"),
];

/// One CleanerML file as a cleaner (unchecked yet), and what was left out.
pub fn convert_cleanerml(file: &str, text: &str) -> (Option<Cleaner>, Vec<LeftOut>) {
    let root = match parse_xml(text) {
        Ok(r) if r.name == "cleaner" => r,
        Ok(_) => return (None, vec![LeftOut { entry: file.into(), why: "not a cleaner".into() }]),
        Err(e) => return (None, vec![LeftOut { entry: file.into(), why: format!("doesn't read as XML: {e}") }]),
    };
    convert_cleanerml_root(file, root)
}

fn convert_cleanerml_root(file: &str, root: El) -> (Option<Cleaner>, Vec<LeftOut>) {
    let mut left = Vec::new();
    let name: String = root.kid_text("label").chars().take(60).collect();
    let name = if name.is_empty() { file.trim_end_matches(".xml").to_string() } else { name };
    if !root.windows() {
        // a cleaner for another system: nothing to say
        return (None, left);
    }
    let id_src = root.attr("id").unwrap_or(file.trim_end_matches(".xml"));
    // the variables, with their Windows values
    let vars: Vec<(String, Vec<String>)> = root.kids("var").filter_map(|v| Some((v.attr("name")?.to_string(), v.kids("value").filter(|x| x.windows()).map(|x| x.text.trim().to_string()).collect()))).collect();
    let running: Vec<String> = root
        .kids("running")
        .filter(|r| r.windows() && r.attr("type").is_none_or(|t| t == "exe"))
        .map(|r| r.text.trim().to_string())
        .filter(|r| r.to_lowercase().ends_with(".exe") && !r.contains(['\\', '/', '*', '?', ':']) && r.len() <= 64)
        .take(8)
        .collect();
    let mut parts: Vec<Part> = Vec::new();
    for opt in root.kids("option").filter(|o| o.windows()) {
        let label = opt.kid_text("label");
        let oid: String = opt.attr("id").unwrap_or("part").chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(30).collect();
        let what = format!("{name}: {label}");
        if private_name(&label) || private_name(&oid) {
            left.push(LeftOut { entry: what, why: "about what you did (history, sign-ins, settings): privacy cleaning comes only with Sprawl itself".into() });
            continue;
        }
        let warning = opt.kid_text("warning");
        let risk = if warning.is_empty() { Risk::Amber } else { Risk::Orange };
        let mut why = format!("From BleachBit's CleanerML ({name}). {}", opt.kid_text("description"));
        if !warning.is_empty() {
            why += &format!(" Its warning: {warning}");
        }
        // actions with the same effect share a part
        let mut groups: Vec<(Act, Option<String>, Kind, Vec<String>)> = Vec::new();
        for a in opt.kids("action").filter(|a| a.windows()) {
            let cmd = a.attr("command").unwrap_or("");
            if cmd != "delete" {
                left.push(LeftOut { entry: what.clone(), why: format!("a \"{cmd}\" action, which Sprawl doesn't do") });
                continue;
            }
            if a.attrs.iter().any(|(k, _)| matches!(k.as_str(), "regex" | "nregex" | "wholeregex" | "nwholeregex" | "type")) {
                left.push(LeftOut { entry: what.clone(), why: "a filter by regular expression or type, which Sprawl can't express".into() });
                continue;
            }
            let Some(raw) = a.attr("path") else { continue };
            // a path for another system
            if raw.starts_with('~') || raw.starts_with('/') {
                continue;
            }
            let search = a.attr("search").unwrap_or("file");
            // BleachBit reads `*` and `?` literally outside a glob; Sprawl would match with them
            if search != "glob" && raw.contains(['*', '?']) {
                left.push(LeftOut { entry: what.clone(), why: "a path with * or ? that BleachBit reads as a plain name".into() });
                continue;
            }
            let (act, pattern, kind) = match search {
                "walk.files" => (Act::Match, Some("*".to_string()), Kind::Dir),
                "walk.all" => (Act::Clear, None, Kind::Dir),
                "walk.top" => (Act::Remove, None, Kind::Dir),
                // BleachBit removes a file there, and a folder only when it is empty: never a
                // whole folder with what is in it
                "file" => (Act::Remove, None, Kind::File),
                "glob" if !raw.contains(['*', '?']) => (Act::Remove, None, Kind::File),
                other => {
                    left.push(LeftOut { entry: what.clone(), why: format!("a \"{other}\" search, which Sprawl can't match the same way") });
                    continue;
                }
            };
            // $$var$$ stands for each of its values
            let mut paths = vec![raw.to_string()];
            let mut too_many = false;
            for (n, vals) in &vars {
                let tag = format!("$${n}$$");
                // many-valued variables multiply: a hostile file could fill the memory, so the
                // count is checked before the paths are made
                let tagged = paths.iter().filter(|p| p.contains(&tag)).count();
                if (paths.len() - tagged).saturating_add(tagged.saturating_mul(vals.len())) > 64 {
                    too_many = true;
                    break;
                }
                paths = paths.into_iter().flat_map(|p| if p.contains(&tag) { vals.iter().map(|v| p.replace(&tag, v)).collect() } else { vec![p] }).collect();
            }
            if too_many {
                left.push(LeftOut { entry: what.clone(), why: "more than 64 folders from one action".into() });
                continue;
            }
            for p in paths {
                if p.contains("$$") {
                    continue;
                }
                let Some(mapped) = map_var(&p, CLEANERML_VARS) else {
                    left.push(LeftOut { entry: what.clone(), why: format!("{p}: a folder Sprawl's rules can't name") });
                    continue;
                };
                if in_profile(&mapped) {
                    left.push(LeftOut { entry: what.clone(), why: format!("{p}: inside a browser profile, which only Sprawl's own cleaners touch") });
                    continue;
                }
                if private_name(&last_name(&mapped)) {
                    left.push(LeftOut { entry: what.clone(), why: format!("{p}: looks like your own data (backups, history, settings)") });
                    continue;
                }
                match groups.iter_mut().find(|g| g.0 == act && g.1 == pattern && g.2 == kind && g.3.len() < 8) {
                    Some(g) => g.3.push(mapped),
                    None => groups.push((act, pattern.clone(), kind, vec![mapped])),
                }
            }
        }
        for (k, (act, pattern, kind, paths)) in groups.into_iter().enumerate() {
            let id = if k == 0 { oid.clone() } else { format!("{oid}-{}", k + 1) };
            let id = if id.is_empty() { format!("p{}", parts.len() + 1) } else { id };
            parts.push(part(id, if label.is_empty() { last_name(&paths[0]) } else { label.clone() }, risk, paths, act, pattern, kind, why.clone()));
        }
    }
    if parts.is_empty() {
        return (None, left);
    }
    parts.truncate(40);
    let mut seen = HashSet::new();
    let c = Cleaner { id: slug(BLEACHBIT, id_src, &mut seen), name, group: "Other".into(), present: Vec::new(), running, rules: Vec::new(), parts };
    (Some(c), left)
}

#[cfg(test)]
mod tests {
    #[test]
    fn approvals_use_sha256_and_expire_legacy_short_hashes() {
        assert_eq!(super::fingerprint("abc"), "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_ne!(super::fingerprint("abc"), super::fingerprint("abcd"));
        assert_ne!(super::fingerprint("abc"), "e71fa2190541574b");
        assert!(super::is_community("WINAPP2.changed/part"));
        assert!(super::is_community("BleachBit.changed"));
    }
    use super::*;

    fn env() {
        std::env::set_var("SystemDrive", "C:");
        std::env::set_var("SystemRoot", r"C:\Windows");
        std::env::set_var("ProgramData", r"C:\ProgramData");
    }

    /// Entries written for these tests in winapp2's format (not copied from the file).
    const INI: &str = "; a comment\r\n\
[Tool A Cache *]\r\nLangSecRef=3021\r\nDetectFile=%LocalAppData%\\ToolA\r\nFileKey1=%LocalAppData%\\ToolA\\Cache|*.*|REMOVESELF\r\nFileKey2=%LocalAppData%\\ToolA\\logs|*.log;*.txt|RECURSE\r\nFileKey3=%LocalAppData%\\ToolA|*.tmp\r\nFileKey4=%WinDir%\\ToolA|*.*|RECURSE\r\n\r\n\
[Tool B History *]\r\nFileKey1=%AppData%\\ToolB\\History|*.*|REMOVESELF\r\n\r\n\
[Tool C Registry *]\r\nRegKey1=HKCU\\Software\\ToolC\\MRU\r\n\r\n\
[Tool D Logs *]\r\nExcludeKey1=FILE|%AppData%\\ToolD\\|keep.log\r\nFileKey1=%AppData%\\ToolD|*.log|RECURSE\r\n\r\n\
[Tool E Temp *]\r\nSection=Games\r\nWarning=Saved replays live here too.\r\nFileKey1=%AppData%\\ToolE\\temp|*.*|RECURSE\r\n\r\n\
[Chromium Bits *]\r\nFileKey1=%LocalAppData%\\Chromium\\User Data\\*\\GPUCache|*.*|REMOVESELF\r\n\r\n\
[Bad Paths *]\r\nFileKey1=%UserProfile%\\Documents|*.*|RECURSE\r\nFileKey2=%LocalAppData%\\..\\..\\x|*.*|RECURSE\r\nFileKey3=%LocalAppData%\\Bad*|*.*|REMOVESELF\r\n";

    #[test]
    fn winapp2_converts_what_sprawl_can_say() {
        env();
        let (cleaners, left) = convert_winapp2(INI);
        let a = cleaners.iter().find(|c| c.name == "Tool A Cache").expect("Tool A");
        assert_eq!(a.id, "winapp2.tool-a-cache");
        assert_eq!(a.present, vec![r"%LOCALAPPDATA%\ToolA"]);
        assert_eq!(a.parts.len(), 3, "{:?}", a.parts);
        assert_eq!((a.parts[0].action, a.parts[0].pattern.as_deref()), (Some(Act::Remove), None));
        assert_eq!((a.parts[1].action, a.parts[1].pattern.as_deref()), (Some(Act::Match), Some("*.log")));
        assert_eq!(a.parts[2].pattern.as_deref(), Some("*.txt"));
        assert!(a.parts.iter().all(|p| p.risk == Risk::Amber));
        assert!(left.iter().any(|l| l.entry == "Tool A Cache" && l.why.contains("only the folder's own files")));
        assert!(left.iter().any(|l| l.entry == "Tool A Cache" && l.why.contains("%WinDir%")));
        assert!(left.iter().any(|l| l.entry == "Tool B History" && l.why.contains("privacy")));
        assert!(left.iter().any(|l| l.entry == "Tool C Registry" && l.why.contains("registry")));
        assert!(left.iter().any(|l| l.entry == "Tool D Logs" && l.why.contains("ExcludeKey")));
        assert!(left.iter().any(|l| l.entry == "Chromium Bits" && l.why.contains("browser profile")), "{left:?}");
        let e = cleaners.iter().find(|c| c.name == "Tool E Temp").unwrap();
        assert_eq!(e.group, "Games");
        assert_eq!(e.parts[0].risk, Risk::Orange, "a warning makes it orange");
        assert!(e.parts[0].why.contains("Saved replays"));
        // the checks take out what the converter let through
        let (text, more, n) = finish("x", WINAPP2, cleaners, &HashSet::new());
        assert_eq!(n, 2, "{more:?}");
        assert!(more.iter().any(|l| l.entry == "Bad Paths"), "{more:?}");
        let pack = crate::memory::check_import_text(&text, WINAPP2, &crate::safety::Never::default_list(), &mut HashSet::new()).unwrap();
        assert_eq!(pack.cleaners.len(), 2);
        assert!(pack.part_rules.iter().all(|r| r.id.starts_with(WINAPP2)));
    }

    /// A CleanerML file written for this test in BleachBit's format.
    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- a comment with <tags> -->
<cleaner id="toolx">
  <label>Tool &amp; X</label>
  <running type="exe" os="windows">ToolX.exe</running>
  <running type="exe" os="linux">toolx</running>
  <var name="base"><value os="windows">%LocalAppData%\ToolX</value><value os="linux">~/.toolx</value></var>
  <option id="cache">
    <label>Cache</label>
    <description>Pictures it downloads again</description>
    <action command="delete" search="walk.all" path="$$base$$\cache\"/>
    <action command="delete" search="walk.files" path="~/.toolx/cache/"/>
    <action command="delete" search="walk.all" path="$appdata\ToolX\cache"/>
  </option>
  <option id="logs">
    <label>Logs</label>
    <description>Old logs</description>
    <action command="delete" search="walk.files" path="$$base$$\logs"/>
    <action command="delete" search="glob" path="$$base$$\*.log"/>
    <action command="winreg" path="HKCU\Software\ToolX" name="Last"/>
  </option>
  <option id="history">
    <label>History</label>
    <description>What you opened</description>
    <action command="delete" search="file" path="$$base$$\history.db"/>
  </option>
</cleaner>"#;

    #[test]
    fn cleanerml_converts_what_sprawl_can_say() {
        env();
        let (c, left) = convert_cleanerml("toolx.xml", XML);
        let c = c.expect("a cleaner");
        assert_eq!(c.id, "bleachbit.toolx");
        assert_eq!(c.name, "Tool & X");
        assert_eq!(c.running, vec!["ToolX.exe"]);
        assert_eq!(c.parts.len(), 2, "{:?}", c.parts);
        assert_eq!(c.parts[0].action, Some(Act::Clear));
        assert_eq!(c.parts[0].paths, vec![r"%LOCALAPPDATA%\ToolX\cache", r"%APPDATA%\ToolX\cache"]);
        assert_eq!((c.parts[1].action, c.parts[1].pattern.as_deref()), (Some(Act::Match), Some("*")));
        assert!(left.iter().any(|l| l.why.contains("\"glob\"")), "{left:?}");
        assert!(left.iter().any(|l| l.why.contains("winreg")));
        assert!(left.iter().any(|l| l.entry.ends_with("History") && l.why.contains("privacy")));
        let (_, more, n) = finish("x", BLEACHBIT, vec![c], &HashSet::new());
        assert_eq!(n, 1, "{more:?}");
        // other systems, and broken files
        assert!(convert_cleanerml("l.xml", "<cleaner id='l' os='linux'><label>L</label></cleaner>").0.is_none());
        for bad in ["<cleaner>", "<cleaner id='x'><label>a</lab></cleaner>", "<a/><b/>", "<cleaner id='x'>&bogus;</cleaner>", "<cleaner id=x/>"] {
            let (c, l) = convert_cleanerml("b.xml", bad);
            assert!(c.is_none() && !l.is_empty(), "{bad}");
        }
    }

    #[test]
    fn injected_download_checks_both_sources_and_keeps_the_previous_pack_on_failure() {
        env();
        use crate::llm::http::Response;
        let scratch = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-community-test").unwrap();
        let dir = scratch.path().join("community");
        let response = |status, body: &str| Ok(Response { status, body: body.into(), retry_after: None });
        let seen = std::cell::RefCell::new(Vec::new());
        let get = |url: &str| {
            seen.borrow_mut().push(url.to_owned());
            match url {
                WINAPP2_URL => response(200, INI),
                CLEANERML_LIST => response(200, r#"[{"name":"toolx.xml","download_url":"https://example.com/tool.xml"},{"name":"../bad.xml"}]"#),
                "https://raw.githubusercontent.com/bleachbit/cleanerml/master/release/toolx.xml" => response(200, XML),
                _ => panic!("unexpected URL: {url}"),
            }
        };
        let first = update_with(&dir, None, HashSet::new, || true, get).unwrap().status;
        assert_eq!(seen.borrow().len(), 3);
        assert_eq!(status_in(Some(&dir)), first);
        assert!(first.fetched > 0);
        assert_eq!((first.sources[0].imported, first.sources[1].imported), (2, 1));
        assert!(first.sources[0].left_out.iter().any(|entry| entry.entry == "Bad Paths"));
        let packs = load_in(&dir, &mut HashSet::new(), &[]);
        assert_eq!(packs.len(), 2);
        assert!(packs.iter().all(|p| !p.trusted));
        let enabled = load_in(&dir, &mut HashSet::new(), &[Pack::Winapp2]);
        assert_eq!(enabled.len(), 1);
        assert_eq!(enabled[0].cleaners[0].id, "bleachbit.toolx");
        assert!(dir.join("winapp2.toml").is_file());
        let ini = std::fs::read(dir.join("winapp2.toml")).unwrap();
        let second = update_with(&dir, None, HashSet::new, || true, |url| if url == WINAPP2_URL { response(302, "redirect") } else { get(url) }).unwrap();
        assert!(!second.packs_changed, "a failed fetch and an identical pack do not invalidate a review");
        let second = second.status;
        assert!(second.sources[0].error.contains("HTTP 302"));
        assert_eq!(second.sources[0].imported, first.sources[0].imported);
        assert_eq!(second.sources[0].left_out, first.sources[0].left_out);
        assert_eq!(std::fs::read(dir.join("winapp2.toml")).unwrap(), ini);
        assert_eq!(status_in(Some(&dir)), second);
        assert!(fetch(WINAPP2_URL, 1, &|_| response(200, "too long")).unwrap_err().contains("bigger"));
    }

    #[test]
    fn cancelling_a_download_blocks_every_subsequent_get_and_preserves_the_catalogue() {
        let scratch = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-community-cancel").unwrap();
        let dir = scratch.path().join("community");
        let allowed = std::cell::Cell::new(true);
        let result = update_with(&dir, None, HashSet::new, || allowed.get(), |url| {
            assert_eq!(url, WINAPP2_URL);
            allowed.set(false);
            Ok(crate::llm::http::Response { status: 200, retry_after: None, body: INI.into() })
        });
        assert!(result.is_err());
        assert!(!dir.join("winapp2.toml").exists() && !dir.join("status.toml").exists());
        assert!(update_with(&dir, None, || panic!("blocked local pack read"), || false, |_| panic!("blocked network request")).is_err());
    }

    fn response(body: &str) -> Result<crate::llm::http::Response, String> {
        Ok(crate::llm::http::Response { status: 200, retry_after: None, body: body.into() })
    }

    #[test]
    fn one_profile_fetch_has_exclusive_ownership_and_rechecks_due_on_disk() {
        let scratch = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-community-serialized").unwrap();
        let dir = scratch.path().join("community");
        let first = update_with(&dir, None, HashSet::new, || true, |url| {
            if url == WINAPP2_URL {
                let second = update_with(&dir, None, || panic!("busy download consulted local rules"), || true, |_| panic!("overlapping network request"));
                assert!(second.err().unwrap().contains("Another Sprawl window"));
                response(INI)
            } else {
                response("[]")
            }
        }).unwrap();
        let second = update_with(&dir, Some(7), || panic!("up-to-date download consulted local rules"), || true, |_| panic!("duplicate automatic network request")).unwrap();
        assert_eq!(second.status, first.status);
        assert!(!second.packs_changed);
    }

    #[test]
    fn partial_cleanerml_and_empty_conversion_preserve_both_previous_packs() {
        let scratch = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-community-partial").unwrap();
        let dir = scratch.path().join("community");
        env();
        let get = |url: &str| match url {
            WINAPP2_URL => response(INI),
            CLEANERML_LIST => response(r#"[{"name":"good.xml"}]"#),
            _ => response(XML),
        };
        let first = update_with(&dir, None, HashSet::new, || true, get).unwrap();
        let revision = pack_revision(&dir);
        assert!(revision.iter().all(Option::is_some));
        for failure in [Err("missing CleanerML file".to_string()), response("<broken>")] {
            let next = update_with(&dir, None, HashSet::new, || true, |url| match url {
                WINAPP2_URL => response("[History]\nFileKey1=%LocalAppData%\\A\\History|*.*|RECURSE"),
                CLEANERML_LIST => response(r#"[{"name":"good.xml"},{"name":"broken.xml"}]"#),
                url if url.ends_with("broken.xml") => match &failure {
                    Ok(body) => response(&body.body),
                    Err(error) => Err(error.clone()),
                },
                _ => response(&XML.replace("Tool &amp; X", "New cleaner")),
            }).unwrap();
            assert!(!next.packs_changed);
            assert!(next.status.sources.iter().all(|source| !source.error.is_empty()));
            assert_eq!(next.status.sources[1].imported, first.status.sources[1].imported);
            assert_eq!(pack_revision(&dir), revision);
        }
    }

    #[test]
    fn publication_reports_changed_packs_even_when_status_cannot_be_saved() {
        let scratch = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-community-status").unwrap();
        std::fs::create_dir(scratch.path().join("status.toml")).unwrap();
        env();
        let update = update_with(scratch.path(), None, HashSet::new, || true, |url| response(if url == WINAPP2_URL { INI } else { "[]" })).unwrap();
        assert!(update.packs_changed && update.status_error.is_some());
        assert!(update.status.sources[0].imported > 0);
        assert!(scratch.path().join("winapp2.toml").is_file());
    }

    #[test]
    fn publication_refuses_a_pack_larger_than_the_loader_can_read() {
        let scratch = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-community-large").unwrap();
        let source = SourceStatus { name: Pack::Winapp2.name().into(), imported: 1, ..Default::default() };
        let path = scratch.path().join(Pack::Winapp2.file());
        std::fs::write(&path, "earlier pack").unwrap();
        let old = Status { sources: vec![source.clone()], ..Status::default() };
        let update = publish(scratch.path(), old, vec![(Pack::Winapp2, source, Some("a".repeat(MAX_PACK + 1)))]);
        assert!(!update.packs_changed);
        assert_eq!(std::fs::read_to_string(path).unwrap(), "earlier pack");
        assert!(update.status.sources[0].error.contains("16 MiB"));
    }

    #[test]
    fn a_failed_first_pack_write_reports_zero_imported() {
        let scratch = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-community-unwritable").unwrap();
        std::fs::create_dir(scratch.path().join(Pack::Winapp2.file())).unwrap();
        env();
        let update = update_with(scratch.path(), None, HashSet::new, || true, |url| response(if url == WINAPP2_URL { INI } else { "[]" })).unwrap();
        assert!(!update.packs_changed);
        assert!(!update.status.sources[0].error.is_empty());
        assert_eq!(update.status.sources[0].imported, 0);
    }

    #[test]
    fn an_injected_import_uses_only_the_supplied_reserved_ids() {
        let scratch = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-community-ids").unwrap();
        env();
        let taken = || ["cleaner:winapp2.tool-a-cache".into()].into_iter().collect();
        let update = update_with(scratch.path(), None, taken, || true, |url| response(if url == WINAPP2_URL { INI } else { "[]" })).unwrap();
        let packs = load_in(scratch.path(), &mut HashSet::new(), &[]);
        assert_eq!(update.status.sources[0].imported, 1);
        assert!(!packs[0].cleaners.iter().any(|cleaner| cleaner.id == "winapp2.tool-a-cache"));
    }

    #[test]
    fn download_interval_uses_the_last_attempt_and_the_configured_days() {
        assert!(due_at(&Status::default(), 1, 7));
        let status = Status { fetched: 1_000_000, ..Status::default() };
        assert!(!due_at(&status, status.fetched + 86_399, 1));
        assert!(due_at(&status, status.fetched + 86_400, 1));
        assert!(!due_at(&status, status.fetched + 86_400, 7));
    }

    /// A stored pack converted under older checks: a cleaner a newer Sprawl refuses is left out
    /// alone, the others still load.
    #[test]
    fn a_stored_pack_loses_only_its_refused_cleaner() {
        env();
        let mut d = std::env::temp_dir().join(format!("sprawl-comm-{}", std::process::id()));
        let _cleanup_d = crate::fixtures::Cleanup::isolate(&mut d);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let one = |id: &str, path: &str| format!("[[cleaner]]\nid = '{id}'\nname = 'A'\n[[cleaner.part]]\nid = 'k1'\ntitle = 'Cache'\nrisk = 'amber'\npaths = ['{path}']\nwhy = 'w'\n");
        let text = format!("[pack]\nname = 'x'\n{}{}", one("winapp2.ok", r"%LOCALAPPDATA%\A\Cache"), one("winapp2.bad", r"%USERPROFILE%\Documents\Work"));
        std::fs::write(d.join("winapp2.toml"), text).unwrap();
        let packs = load_in(&d, &mut HashSet::new(), &[]);
        let ids: Vec<&str> = packs.iter().flat_map(|p| p.cleaners.iter().map(|c| c.id.as_str())).collect();
        assert_eq!(ids, ["winapp2.ok"]);
        assert!(packs.iter().all(|p| !p.trusted && p.rules.is_empty() && !p.part_rules.is_empty()));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A pack that claims another source's prefix, a green part, a privacy part or a plain rule
    /// is refused whole when loaded.
    #[test]
    fn hand_edited_imports_are_refused() {
        env();
        let never = crate::safety::Never::default_list();
        let good = "[pack]\nname = 'x'\n[[cleaner]]\nid = 'winapp2.a'\nname = 'A'\n[[cleaner.part]]\nid = 'k1'\ntitle = 'Cache'\nrisk = 'amber'\npaths = ['%LOCALAPPDATA%\\A\\Cache']\nwhy = 'w'\n";
        assert!(crate::memory::check_import_text(good, WINAPP2, &never, &mut HashSet::new()).is_ok());
        for bad in [
            good.replace("winapp2.a", "bleachbit.a"),
            good.replace("'amber'", "'green'"),
            good.replace("why = 'w'", "why = 'w'\nclass = 'privacy'\nclosed = 'must'"),
            format!("{good}[[rule]]\nid = 'winapp2.r'\ntitle = 'R'\nwhy = 'w'\nrisk = 'amber'\nremedy = 'delete'\npaths = ['%LOCALAPPDATA%\\A\\B']\n"),
            // the user's own folders
            good.replace(r"%LOCALAPPDATA%\A\Cache", r"%USERPROFILE%\Documents\Work"),
            good.replace(r"%LOCALAPPDATA%\A\Cache", r"%USERPROFILE%\Pictures\2024"),
            good.replace(r"%LOCALAPPDATA%\A\Cache", r"%USERPROFILE%\D?cuments\Work\x"),
            good.replace(r"%LOCALAPPDATA%\A\Cache", r"%USERPROFILE%\Doc*\A\B"),
            good.replace(r"%LOCALAPPDATA%\A\Cache", r"C:\Users\**\Work\x"),
            // a part that runs as administrator
            good.replace("why = 'w'", "why = 'w'\nadmin = true"),
        ] {
            assert!(crate::memory::check_import_text(&bad, WINAPP2, &never, &mut HashSet::new()).is_err(), "{bad}");
        }
        // a local pack can't use a community prefix
        assert!(crate::memory::check_pack_text(good, &mut HashSet::new()).is_err());
    }

    #[test]
    fn display_text_is_scrubbed_and_inactive_imports_cannot_match() {
        let text = "[pack]\nname = 'Community'\n[[cleaner]]\nid = 'winapp2.test'\nname = 'A\u{202e} B'\n[[cleaner.part]]\nid = 'cache'\ntitle = 'Cache\u{2066}'\nrisk = 'amber'\npaths = ['C:\\SprawlFixture\\Product\\Cache']\nwhy = 'Evidence\u{202d}'\ncost = 'Rebuild\u{202c}'\n";
        let pack = crate::memory::check_import_text(text, WINAPP2, &crate::safety::Never::default_list(), &mut HashSet::new()).unwrap();
        assert_eq!(pack.cleaners[0].name, "A B");
        let part = &pack.cleaners[0].parts[0];
        assert_eq!((&*part.title, &*part.why, &*part.cost), ("Cache", "Evidence", "Rebuild"));
        assert_eq!(pack.part_rules[0].title, "A B: Cache");
        let tree = sprawl_core::Tree { volumes: Vec::new(), root_path: r"C:\SprawlFixture\Product\Cache".into(),
            nodes: vec![sprawl_core::Node { name: "Cache".into(), is_dir: true, size: 200 << 20, ..Default::default() }],
            errors: 0, method: sprawl_core::ScanMethod::Walk };
        let packs = vec![RulePack::builtin(), pack];
        let inactive = for_analysis(&packs, &Default::default());
        assert!(inactive[1].part_rules.is_empty());
        assert_eq!(inactive[0].rules.len(), packs[0].rules.len());
        assert!(!crate::rules::run(&tree, &inactive).iter().any(|f| matches!(&f.source, crate::Source::Rule(id) if is_community(id))));
        let def = crate::cleaners::catalogue_with(&packs, false).into_iter().find(|c| c.id == "winapp2.test").unwrap();
        let approvals = std::collections::BTreeMap::from([(def.id.clone(), fingerprint(&def.text))]);
        let active = for_analysis(&packs, &approvals);
        assert!(crate::rules::run(&tree, &active).iter().any(|f| matches!(&f.source, crate::Source::Rule(id) if id == "winapp2.test/cache")));
        let legacy = std::collections::BTreeMap::from([(def.id, "e71fa2190541574b".into())]);
        assert!(for_analysis(&packs, &legacy)[1].part_rules.is_empty());
    }
}
