//! The Settings page's model: the draft the page edits, Save and Cancel, Reset, Find, and what
//! the page shows that is not a setting (the drives, the keep list, the backups).
//!
//! Sprawl holds a draft: every change is in `values` and nothing is written until Save, which
//! stages the changed settings through the shared code (`sprawl_shell::wizard_logic::stage_pref`,
//! as the WinUI front end's `wizard_finish` does) and writes them through Sprawl's own settings
//! code, which writes those keys only and keeps every other key as the file has it. Where the
//! file is, or that none is written at all, is the page's [`Store`]: a picture or a test never
//! has the user's own. The user's own is written by the window's one settings writer, in turn
//! with the menus' writes ([`Writer`]), and the draft then takes the settings as written.
//!
//! The draft's settings are a snapshot with nothing staged ([`snapshot`]): a Save writes the
//! keys changed in the draft and nothing another copy of the settings had waiting, and a Save
//! with nothing changed writes nothing at all.
//!
//! No drawing here, and nothing of the toolkit: the page ([`crate::settings_page`]) builds its rows
//! from this and reads the draft back.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};

use sprawl_advisor::config::{AiConfig, Provider};
use sprawl_advisor::history::Counted;
use sprawl_shell::history_disk::{HistoryDisk, Job, Worker};
use sprawl_shell::prefs::{self, Kind, Pref, Sec, PREFS};
use sprawl_shell::settings::{HistoryChoice, Settings};
use sprawl_shell::theme_options::{self, Opt, Picks, OPTS, THEME_GROUPS};
use sprawl_shell::wizard_logic::{self, PrefChoices, SettingGroup, SettingsHit};

/// Where Save writes.
#[derive(Clone, Debug, PartialEq)]
pub enum Store {
    /// The user's own settings file, through the window's settings writer ([`Draft::writer`]).
    Real,
    /// A file of `<root>/Sprawl/settings.ini` form, for tests.
    File(PathBuf),
    /// Nowhere: a picture. Save says so and keeps the draft.
    Never,
}

/// What the page shows that Sprawl's settings file does not hold. The window's host fills what
/// it reads (the drives, the AI provider, the administrator switches); what it does not read is
/// None, and the page says "Not available here" rather than a count or "Nothing yet" it does
/// not know. [`Env::demo`] fills it all with stand-ins for pictures and tests.
#[derive(Clone, Default)]
pub struct Env {
    /// The fixed drives Search may read: the root (`D:\`) and the volume's name.
    pub drives: Vec<(String, String)>,
    /// The Advisor's keep list.
    pub kept: Option<Vec<String>>,
    /// The registry backups Sprawl wrote, as Settings lists them (newest first), read when the
    /// page opened and again after a Put back.
    pub backups: Option<Vec<sprawl_advisor::regclean::BackupInfo>>,
    /// How many recent searches are kept (the pinned ones aside), as read when the page opened
    /// and after its Clear; None in a run that reads none of the user's data.
    pub recent: Option<usize>,
    /// What History holds, for a picture or a test that has no snapshots folder: a stand-in
    /// count (`Counted::stand_in`), which no Clear can match. The window counts its own
    /// ([`Draft::history`]).
    pub history: Option<Counted>,
    /// The AI request log's size, and how many folder labels the AI gave.
    pub log: String,
    pub labels: String,
    pub(crate) ai_log: Option<crate::settings_ai_data::LogIo>,
    /// Sprawl runs as administrator.
    pub elevated: bool,
    /// The five permissions as their store (HKLM, `sprawl_shell::admin_store`) holds them, read
    /// when the page opened; empty when they were not read (a picture: shown off).
    pub admin: Vec<(&'static str, bool)>,
    /// What reads and writes those permissions on Save: [`AdminIo::NONE`] (touches nothing) but
    /// in the window `main` makes.
    pub admin_io: AdminIo,
    /// "Scan with Sprawl" is in Explorer's menu now (as read when the page opened, and after a
    /// Save changed it).
    pub explorer: bool,
    pub explorer_busy: bool,
    pub explorer_unavailable: bool,
    /// What adds, removes and reads that entry: [`MenuIo::NONE`] (touches nothing) but in the
    /// window `main` makes.
    pub menu: MenuIo,
    /// The task registration result shared with startup and the Settings writer.
    pub(crate) alert_task: crate::alert_task::Task,
    /// The legacy memory preference, used when settings.ini has no community choice.
    pub community: Option<bool>,
    pub community_loading: bool,
    pub community_status: String,
    /// The AI provider as saved.
    pub ai: AiConfig,
    pub(crate) ai_io: Option<crate::settings_ai::Io>,
}

/// `n` registry backups for a picture or a test, newest first: fixture files in no real folder,
/// of the registry parts Sprawl knows. The second is an older Sprawl's full snapshot, the third's
/// record never completed (listed with no Put back), the rest each say how many values went.
pub fn demo_backups(n: usize) -> Vec<sprawl_advisor::regclean::BackupInfo> {
    use sprawl_advisor::regclean::{BackupInfo, BackupRecord};
    const PARTS: [(&str, &str); 6] = [
        ("registry.explorer/typedpaths", "Typed paths in the address bar"),
        ("registry.explorer/runmru", "Run box history"),
        ("registry.explorer/wordwheel", "Explorer search box history"),
        ("registry.explorer/recentdocs", "Recent documents"),
        ("registry.explorer/opensave", "Open and Save dialog recent files"),
        ("registry.explorer/lastvisited", "Open and Save dialog recent folders"),
    ];
    // 3 Dec 2026, 09:00 UTC, and a day before each
    let newest = 1_796_288_400u64;
    (0..n)
        .map(|i| {
            let (part, title) = PARTS[i % PARTS.len()];
            let when = newest - i as u64 * 86_400;
            let record = match i {
                1 => BackupRecord::Snapshot,
                2 => BackupRecord::Pending,
                _ => BackupRecord::Removed((0..(i + 2)).collect()),
            };
            let path = PathBuf::from(format!(r"C:\Fixture\registry-backups\sprawl-reg-{when}-{i:04x}.json"));
            BackupInfo { path, part: part.into(), title: title.into(), when, values: 4 + i, record }
        })
        .collect()
}

impl Env {
    /// Stand-ins for a picture or a test: no real drive, path, name or file.
    pub fn demo() -> Env {
        Env {
            drives: vec![("D:\\".into(), "Data".into()), ("E:\\".into(), "Archive".into())],
            kept: Some(vec!["D:\\Photos".into(), "C:\\Work\\Tax".into()]),
            backups: Some(demo_backups(1)),
            recent: Some(12),
            history: Some(Counted::stand_in(38, 412 << 20, vec![PathBuf::from("C:\\Work"), PathBuf::from("D:\\Photos"), PathBuf::from("E:\\Archive")], Vec::new())),
            log: "214 KiB".into(),
            labels: "31 folder labels".into(),
            ai_log: None,
            elevated: false,
            admin: Vec::new(),
            admin_io: AdminIo::NONE,
            explorer: false,
            explorer_busy: false,
            explorer_unavailable: false,
            menu: MenuIo::NONE,
            alert_task: crate::alert_task::Task::default(),
            community: Some(false),
            community_loading: false,
            community_status: String::new(),
            ai: AiConfig { provider: Provider::ClaudeCode, model: "claude-sonnet".into(), ..AiConfig::default() },
            ai_io: None,
        }
    }
}

/// The administrator permissions' store (`sprawl_shell::admin_store`, under HKLM, which only an
/// elevated Sprawl can write), behind a seam so that no test or picture writes it.
#[derive(Clone, Copy)]
pub struct AdminIo {
    /// Whether the permission is on.
    pub get: fn(&str) -> bool,
    /// Turns it on or off; why not when it could not.
    pub set: fn(&str, bool) -> Result<(), String>,
}

fn reads_off(_: &str) -> bool {
    false
}

fn changes_none(_: &str, _: bool) -> Result<(), String> {
    Err("this run does not change it".into())
}

impl AdminIo {
    pub const SYSTEM: AdminIo = AdminIo { get: sprawl_shell::admin_store::get, set: sprawl_shell::admin_store::set };
    pub const NONE: AdminIo = AdminIo { get: reads_off, set: changes_none };
}

impl Default for AdminIo {
    fn default() -> AdminIo {
        AdminIo::NONE
    }
}

/// Permissions changed in Settings only while Sprawl runs as administrator.
pub const ADMIN_LIVE: [&str; 4] = ["adminShellMenu", crate::settings_ai::CLI_ADMIN_KEY, "adminUserTools", crate::mcp_bridge::DISK_PERMISSION];

/// The elevated uninstaller handoff permission is shown with its saved value.
pub const ADMIN_LATER: [&str; 1] = ["adminHandOff"];

/// Why a permission whose feature returns in 2.1 is fixed.
pub const RETURNS_IN_2_1: &str = sprawl_shell::later::PERMISSIONS;

/// Why a permission this build acts on is fixed when Sprawl is not elevated.
pub const ADMIN_ONLY: &str = "Changed only while Sprawl runs as administrator";

/// "Scan with Sprawl" in Explorer's menu, behind a seam so that no test or picture writes the
/// registry: [`MenuIo::SYSTEM`] is the shared code's (`sprawl_shell::explorer_menu`, the user's
/// own keys), [`MenuIo::NONE`] adds and removes nothing and reads the entry as not there.
#[derive(Clone, Copy)]
pub struct MenuIo {
    /// Adds (true) or removes the entry; whether it was done.
    pub set: fn(bool) -> bool,
    /// The start's move of the old name's entry over to Sprawl's.
    pub migrate: fn(),
    /// Whether the entry is there.
    pub installed: fn() -> MenuRead,
}

fn changes_nothing(_: bool) -> bool {
    false
}

fn moves_nothing() {}

pub(crate) use sprawl_shell::explorer_menu::MenuRead;

fn not_there() -> MenuRead {
    MenuRead::Ready(false)
}

impl MenuIo {
    pub const SYSTEM: MenuIo = MenuIo {
        set: sprawl_shell::explorer_menu::set,
        migrate: sprawl_shell::explorer_menu::migrate,
        installed: sprawl_shell::explorer_menu::try_installed,
    };
    pub const NONE: MenuIo = MenuIo { set: changes_nothing, migrate: moves_nothing, installed: not_there };
}

impl Default for MenuIo {
    fn default() -> MenuIo {
        MenuIo::NONE
    }
}

/// What Save says in a run that writes no settings (a picture).
const NEVER_SAVES: &str = "This run does not save settings.";

/// What a Save says when the menu could not be changed (1.0.16's words).
pub const MENU_NOT_CHANGED: &str = "couldn't change Explorer's menu";
pub(crate) const MENU_BUSY: &str = "Explorer's menu is being updated. Try again when it finishes.";
pub(crate) const MENU_UNAVAILABLE: &str = "Sprawl couldn't read Explorer's menu.";

/// A setting that cannot be saved as it stands: the section and group to show it in, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Invalid {
    pub key: &'static str,
    pub sec: usize,
    pub group: usize,
    pub message: String,
}

/// How a Save reaches the settings file when the window has a settings writer: the staged
/// settings are written in their turn with the window's other writes, and the settings as
/// written come back (a list another window changed meanwhile holds both windows' items), or
/// why they were not.
pub type Writer = Box<dyn FnMut(Settings, SaveAttempt) -> Result<WrittenSettings, WriteError>>;

pub struct WrittenSettings {
    pub settings: Settings,
    pub alert_warning: Option<&'static str>,
    pub admin: Vec<AdminSaved>,
}

pub struct AdminSaved {
    key: &'static str,
    submitted: bool,
    actual: bool,
    error: Option<String>,
}

#[derive(Debug)]
pub enum WriteError {
    Failed(String),
    Waiting(String),
}

pub(crate) const WIZARD_DONE: &str = "wizard_done";
pub(crate) const WIZARD_PROVIDER: &str = "wizardAiProvider";
const PROVIDER_IDS: [&str; 5] = ["off", "anthropic", "claude-code", "codex", "open-ai"];

pub(crate) fn read_community_choice() -> Option<bool> {
    sprawl_advisor::memory::Memory::load_app().ok().map(|memory| !memory.community_off)
}

pub(crate) fn saved_provider(settings: &Settings) -> Option<Provider> {
    let id = settings.get(WIZARD_PROVIDER)?;
    PROVIDER_IDS.iter().position(|&known| known == id).map(|index| Provider::ALL[index])
}

/// Time of a submitted history choice, comparable across windows.
pub(crate) fn history_choice_time() -> u128 {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use std::time::{SystemTime, UNIX_EPOCH};

    // Use the wall clock across windows, and distinguish choices within one clock tick
    // in this process.
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let now = u64::try_from(now).unwrap_or(u64::MAX);
    let advance = |last: u64| now.max(last.saturating_add(1));
    let last = LAST.try_update(Relaxed, Relaxed, |last| Some(advance(last))).unwrap();
    advance(last).into()
}

/// Options and the Settings draft share the window's order of writes.
pub(crate) fn next_save_sequence() -> u64 {
    static SAVE_SEQUENCE: AtomicU64 = AtomicU64::new(1);
    SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
}

#[derive(Default)]
struct SaveDraft {
    // Values this draft asked to write successfully, before merging other windows' list edits.
    written: Mutex<HashMap<&'static str, String>>,
}

/// Identifies the submitting draft and the values it asked this Save to write.
pub struct SaveAttempt {
    draft: Arc<SaveDraft>,
    pub sequence: u64,
    pub alert_warning: Option<&'static str>,
    pub admin_saved: Vec<AdminSaved>,
    admin: Vec<(&'static Pref, bool)>,
    admin_io: AdminIo,
    values: Vec<(&'static str, String)>,
    retries: Vec<&'static str>,
    history: Option<HistoryChoice>,
}

impl SaveAttempt {
    pub fn keys(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.values.iter().map(|&(key, _)| key).chain(self.admin.iter().map(|(p, _)| p.key))
    }

    pub fn has_file_edits(&self) -> bool {
        !self.values.is_empty()
    }

    pub fn apply_admin(&self) -> Vec<AdminSaved> {
        self.admin.iter().map(|&(p, submitted)| {
            let error = (self.admin_io.set)(p.key, submitted).err()
                .map(|why| format!("{} is unchanged ({why})", p.label.to_lowercase()));
            AdminSaved { key: p.key, submitted, actual: (self.admin_io.get)(p.key), error }
        }).collect()
    }

    pub fn write(&self, staged: &mut Settings, save: impl FnOnce(&mut Settings) -> std::io::Result<()>) -> std::io::Result<()> {
        let mut previous = self.draft.written.lock().unwrap();
        for &key in &self.retries {
            for &stored in stored_keys(key) {
                if let Some(base) = previous.get(stored) {
                    staged.rebase_staged_list(stored, base);
                }
            }
        }
        let intent: Vec<_> = self.keys().flat_map(stored_keys).copied()
            .filter(|key| staged.has_pending_key(key))
            .map(|key| (key, staged.get(key).map(str::to_owned)))
            .collect();
        save(staged)?;
        for (key, value) in intent {
            if let Some(value) = value {
                previous.insert(key, value);
            } else {
                previous.remove(key);
            }
        }
        Ok(())
    }
}

/// The draft, and what it was when the page opened.
pub struct Draft {
    /// Sprawl's settings as read (and as last saved); Save stages into a copy.
    pub settings: Settings,
    pub env: Env,
    pub store: Store,
    pub(crate) ai: crate::settings_ai::Editor,
    pub(crate) ai_saved_offline: bool,
    /// The window's settings writer, which Save writes through. The user's own file
    /// ([`Store::Real`]) is written through it only; a test's file is written directly without one.
    pub writer: Option<Writer>,
    pub(crate) setup: bool,
    values: HashMap<&'static str, String>,
    orig: HashMap<&'static str, String>,
    identity: Arc<SaveDraft>,
    sequence: u64,
    saved_at: HashMap<&'static str, u64>,
    outstanding: HashMap<&'static str, u64>,
    /// The user's history edit, kept until the writer applies or refuses this choice.
    history_edit: Option<HistoryChoice>,
    explorer_reset_while_busy: bool,
    community_reset_while_loading: bool,
    /// The Theme page's picks (the 20 options besides Light or dark), as the draft has them and as
    /// the settings had them; and the user's own set (Custom), kept apart so that a preset tried
    /// and left does not lose it.
    looks: Picks,
    looks_orig: Picks,
    custom: Option<(Picks, usize)>,
    custom_orig: Option<(Picks, usize)>,
    /// Settings > History > History on disk: the count and Clear's two presses (shared with
    /// the WinUI front end). Not a setting: Clear acts at once, on a worker.
    pub history: HistoryLink,
    /// What the last Save could not apply (Explorer's menu, a permission the store refused), in
    /// 1.0.16's words; empty after a Save that applied everything.
    pub unapplied: Vec<String>,
    pub(crate) alert_warning: Option<&'static str>,
}

/// Where History on disk counts and clears, and how its worker tells the window it is done.
pub struct HistoryLink {
    pub disk: HistoryDisk,
    /// The snapshots folder (`history::base_dir`); None in a picture or a timed run, which
    /// show [`Env::history`] and never count or clear.
    pub base: Option<PathBuf>,
    /// Runs on the worker when its result is in: the window polls the page.
    pub wake: Option<Arc<dyn Fn() + Send + Sync>>,
    /// The Clear workers started: the window waits for them before it closes (not for a count).
    pub clears: Vec<std::thread::JoinHandle<()>>,
    /// The count workers started, kept apart so a slow count is never taken for a clear.
    pub counts: Vec<std::thread::JoinHandle<()>>,
    /// A second press this soon after Clear armed is the same click: Windows' double-click time.
    pub gap: Duration,
}

impl Default for HistoryLink {
    fn default() -> HistoryLink {
        HistoryLink {
            disk: HistoryDisk::default(),
            base: None,
            wake: None,
            clears: Vec::new(),
            counts: Vec::new(),
            gap: sprawl_shell::history_disk::double_click_gap(),
        }
    }
}

impl HistoryLink {
    fn wake(&self) -> impl FnOnce() + Send + 'static {
        let wake = self.wake.clone();
        move || {
            if let Some(w) = wake {
                w();
            }
        }
    }

    fn keep(&mut self, worker: Option<Worker>) {
        self.clears.retain(|j| !j.is_finished());
        self.counts.retain(|j| !j.is_finished());
        match worker {
            Some(Worker { job: Job::Clear, handle }) => self.clears.push(handle),
            Some(Worker { handle, .. }) => self.counts.push(handle),
            None => {}
        }
    }

    /// Counts History when the row is shown and nothing was counted yet.
    pub fn count_if_needed(&mut self) {
        if self.base.is_some() && self.disk.counted.is_none() && !self.disk.busy() {
            let wake = self.wake();
            let worker = self.disk.count(self.base.clone(), wake);
            self.keep(worker);
        }
    }

    /// A press of Clear (`repeat`: a held key's repeat): counts again and arms, or clears what
    /// that count showed ([`HistoryDisk::press`]). With no snapshots folder (a picture, a timed
    /// run) it is refused at once, as 1.0.16's screenshot mode refuses it, and says so.
    pub fn press(&mut self, repeat: bool) -> Option<String> {
        if self.base.is_none() {
            self.disk.disarm();
            return (!repeat).then(|| "Clear can't run: Sprawl has no snapshots folder here, so there is nothing to clear.".into());
        }
        let wake = self.wake();
        let worker = self.disk.press(self.base.clone(), Instant::now(), self.gap, repeat, wake);
        self.keep(worker);
        None
    }
}

/// The pseudo-setting a Save of the Theme page's picks is named by: the `look.<option>` keys of
/// [`LOOK_STORED`] are what it writes.
pub const LOOK_KEY: &str = "look";

/// The keys of the settings file the Theme page's picks are kept in: one for each option and the
/// user's own set.
pub const LOOK_STORED: [&str; 21] = [
    "look.accent", "look.surfaces", "look.contrast", "look.folders", "look.corners", "look.motion", "look.bars",
    "look.smalltext", "look.ticks", "look.text", "look.backdrop", "look.strength", "look.risks", "look.chips",
    "look.tabs", "look.controls", "look.selection", "look.press", "look.finish", "look.density", "look.custom",
];

/// The user's own set as the settings keep it (`look.custom`, a copied theme's line): the picks
/// and the light or dark choice.
pub fn read_custom(s: &Settings) -> Option<(Picks, usize)> {
    let (picks, mode) = theme_options::parse_line(s.get("look.custom")?)?;
    Some((picks, mode.unwrap_or(0)))
}

/// The light or dark choice kept under `theme`.
pub const MODE_KEY: &str = "theme";

/// The index of `THEME_CHOICES` saved in `s`: 0, Like Windows, when there is none or it is not
/// one of the three (as the window reads it at start).
pub fn saved_mode(s: &Settings) -> usize {
    s.get(MODE_KEY).and_then(|v| v.parse::<usize>().ok()).filter(|m| *m < prefs::THEME_CHOICES.len()).unwrap_or(0)
}

/// What Save may write over: the settings of `store` as the file holds them now, with nothing
/// staged. A copy kept by the window may have writes of its own waiting; a draft made from it
/// would write them again with its own Save. The store that never writes keeps `fallback`.
pub fn snapshot(store: &Store, fallback: &Settings) -> Settings {
    match store {
        Store::Real => Settings::load(),
        Store::File(path) => Settings::load_from(path),
        Store::Never => fallback.clone(),
    }
}

/// The keys of the settings file a change of setting `key` writes (`stage_pref`).
pub fn stored_keys(key: &'static str) -> &'static [&'static str] {
    if is_admin(key) { return &[]; }
    match key {
        "ai" => &[],
        WIZARD_DONE => &[WIZARD_DONE],
        WIZARD_PROVIDER => &[WIZARD_PROVIDER],
        "searchColumns" => &["searchColsHidden"],
        "searchDrivesOn" => &["searchDrivesOn", "searchDrivesOff", "oSearchDrives"],
        "units" => &["units"],
        "aa" => &["aa"],
        "animate" => &["animate"],
        "lift" => &["lift"],
        "cushion" => &["cushion"],
        "tilt" => &["tilt"],
        "snapshot_cap_mb" => &["snapshot_cap_mb"],
        LOOK_KEY => &LOOK_STORED,
        // kept in their store under HKLM, never in the settings file
        k if is_admin(k) => &[],
        _ => match PREFS.iter().find(|p| p.key == key) {
            Some(p) => std::slice::from_ref(&p.key),
            None => &[],
        },
    }
}

/// A number typed in a box rather than stepped: one whose range is too wide for a stepper's
/// single steps (the WinUI front end types every number).
pub fn typed(k: &sprawl_advisor::tuning::Knob) -> bool {
    k.max.saturating_sub(k.floor) > 1000
}

fn on(b: bool) -> String {
    if b { "1" } else { "0" }.to_string()
}

/// The value of `p` as the draft holds it, read from the settings (and what the page was told
/// of the rest): "1"/"0" for a switch, the index of a choice, a number, text.
pub fn initial(settings: &Settings, env: &Env, p: &Pref) -> Option<String> {
    let num = |k: &str, d: f64, max: f64| settings.num(k).unwrap_or(d).clamp(0.0, max).to_string();
    Some(match p.key {
        "units" => settings.get("units").and_then(|u| prefs::UNIT_ITEMS.iter().position(|x| *x == u)).unwrap_or(0).to_string(),
        "aa" => settings.get("aa").and_then(|a| prefs::AA_ITEMS.iter().position(|x| *x == a)).unwrap_or(2).to_string(),
        "palette" => num("palette", 0.0, (prefs::PALETTES.len() - 1) as f64),
        "animate" => wizard_logic::map_animation_choice(settings.bool("animate")).to_string(),
        "lift" => settings.num("lift").map_or(100.0, |v| v * 100.0).round().to_string(),
        "cushion" => settings.num("cushion").map_or(100.0, |v| v * 100.0).round().to_string(),
        "tilt" => settings.num("tilt").map_or(55.0, |v| v / 0.008).round().to_string(),
        "aiWebLookup" => on(env.ai.web_lookup),
        "afterScan" => num("afterScan", 0.0, 1.0),
        "theme" => saved_mode(settings).to_string(),
        "alertFreeGb" | "alertGrowGb" => num(p.key, 1.0, 3.0),
        "startTab" => num("startTab", 0.0, (prefs::OPEN_ON.len() - 1) as f64),
        "snapshot_cap_mb" => {
            let cap = settings.num("snapshot_cap_mb").unwrap_or(1024.0) as u32;
            prefs::CAPS_MB.iter().position(|&c| c == cap).unwrap_or(1).to_string()
        }
        "uninstaller" | "scanExclude" | "programFolders" => settings.get(p.key).unwrap_or("").to_string(),
        "searchDrivesOn" if !settings.legacy_search_drives() => settings.get(p.key).unwrap_or("").to_string(),
        "searchDrivesOn" => {
            let fixed: Vec<_> = env.drives.iter().map(|(root, _)| root.clone()).collect();
            settings.search_drive_lists(&fixed).0.into_iter().collect::<Vec<_>>().join(",")
        }
        "searchColumns" => settings.get("searchColsHidden").unwrap_or("").to_string(),
        crate::community_downloads::SETTING => on(crate::community_downloads::Preferences::read(settings).choice.or(env.community) == Some(true)),
        "oExplorer" => on(env.explorer),
        // the five live in a store only an administrator can write: as it was read
        k if is_admin(k) => on(env.admin.iter().any(|(a, v)| *a == k && *v)),
        _ => match &p.kind {
            Kind::Number(knob, _) => knob.clamp(settings.num(p.key).map_or(knob.default, |v| v as u64)).to_string(),
            Kind::Switch(d) => on(settings.bool(p.key).unwrap_or(*d)),
            _ => return p.default_value(),
        },
    })
}

/// The five permissions: kept in the store only an administrator can write
/// (`sprawl_shell::admin_store`), not in the settings file. (Always run as administrator is an
/// ordinary setting of the file.)
pub const ADMIN: [&str; 5] = ["adminShellMenu", "adminHandOff", "adminClaudeCode", "adminUserTools", crate::mcp_bridge::DISK_PERMISSION];

pub fn is_admin(key: &str) -> bool {
    ADMIN.contains(&key)
}

/// Settings the draft holds but Save does not write, shown fixed with their saved state:
/// - controls for community cleaners and the uninstaller;
/// - administrator permissions whose features return in 2.1 ([`ADMIN_LATER`]);
/// - the results table's columns: the table keeps its own (`page::TABLE_KEY`), shown and hidden
///   from its column menu, and 1.0.16's `searchColsHidden` is left as it is.
pub fn not_wired(key: &str) -> bool {
    ADMIN_LATER.contains(&key)
        || key == "uninstaller"
        || key == "searchColumns"
}

/// Settings 2.0 does not show at all; their rows return in Sprawl 2.1. Search columns: the
/// results table keeps its own columns, shown and hidden from its column menu (a right-click on
/// its titles), and 1.0.16's `searchColsHidden` is left as it is.
pub fn left_out(key: &str) -> bool {
    key == "searchColumns"
}

pub(crate) fn setup_only(key: &str) -> bool {
    matches!(key, "aiWebLookup" | "communityFetch")
}

/// Why a setting is fixed, in the words its row gives.
pub fn not_wired_reason(key: &str) -> &'static str {
    match key {
        k if ADMIN_LATER.contains(&k) => RETURNS_IN_2_1,
        "uninstaller" => sprawl_shell::later::UNINSTALLER,
        _ => RETURNS_IN_2_1,
    }
}

impl Draft {
    /// A draft of `settings`, as they are now. They are what Save writes over: give a
    /// [`snapshot`] of the store, which has nothing staged.
    pub fn new(settings: Settings, mut env: Env, store: Store) -> Draft {
        let ai = crate::settings_ai::Editor::new(&settings, &env.ai, env.ai_io.filter(|_| store != Store::Never));
        let ai_saved_offline = settings.offline();
        env.ai = ai.config.clone();
        let values = Self::read(&settings, &env);
        let looks = Picks::from_settings(|k| settings.get(k));
        let custom = read_custom(&settings);
        let history = HistoryLink { disk: HistoryDisk::showing(env.history.clone()), ..Default::default() };
        Draft {
            settings, env, store, ai, ai_saved_offline, writer: None, setup: false, orig: values.clone(), values, identity: Arc::default(), sequence: 0, saved_at: HashMap::new(), outstanding: HashMap::new(), history_edit: None,
            looks_orig: looks.clone(), looks, custom_orig: custom.clone(), custom, unapplied: Vec::new(), alert_warning: None,
            history, explorer_reset_while_busy: false, community_reset_while_loading: false,
        }
    }

    pub(crate) fn for_setup(settings: Settings, env: Env, store: Store) -> Self {
        let mut draft = Self::new(settings, env, store);
        draft.setup = true;
        draft.reset_setup_choices();
        draft
    }

    pub(crate) fn load_setup_choices(&mut self, ai: AiConfig, community: Option<bool>) {
        self.env.ai = ai;
        self.env.community = community;
        self.reset_setup_choices();
    }

    pub(crate) fn take_community_fallback(&mut self, choice: Option<bool>) {
        use crate::community_downloads::{Preferences, SETTING};
        self.env.community_loading = false;
        self.env.community = choice;
        if Preferences::read(&self.settings).choice.is_none() {
            let shown = on(choice == Some(true));
            if self.values.get(SETTING) == self.orig.get(SETTING) && !self.community_reset_while_loading {
                self.values.insert(SETTING, shown.clone());
            }
            self.orig.insert(SETTING, shown);
        }
        self.community_reset_while_loading = false;
    }

    fn reset_setup_choices(&mut self) {
        let provider = saved_provider(&self.settings).unwrap_or(self.env.ai.provider);
        let index = Provider::ALL.iter().position(|&p| p == provider).unwrap_or(0);
        for (key, value) in [
            (WIZARD_PROVIDER, index.to_string()),
            ("aiWebLookup", on(self.settings.bool("aiWebLookup").unwrap_or(self.env.ai.web_lookup))),
            (crate::community_downloads::SETTING, on(crate::community_downloads::Preferences::read(&self.settings).choice.or(self.env.community) == Some(true))),
        ] {
            self.values.insert(key, value.clone());
            self.orig.insert(key, value);
        }
    }

    fn read(settings: &Settings, env: &Env) -> HashMap<&'static str, String> {
        PREFS.iter().filter_map(|p| Some((p.key, initial(settings, env, p)?))).collect()
    }

    /// Update the persisted network gate without discarding an offline switch that is
    /// staged in this window or a write that is awaiting the settings worker.
    pub(crate) fn take_ai_offline(&mut self, fresh: &Settings) {
        self.ai_saved_offline = fresh.offline();
        if fresh.unreadable().is_some() { return; }
        let key = "offline";
        let current = on(fresh.bool(key) == Some(true));
        if self.values.get(key) == self.orig.get(key) && !self.outstanding.contains_key(key) {
            self.values.insert(key, current.clone());
        }
        self.orig.insert(key, current);
        match fresh.get(key) {
            Some(value) => self.settings.remember(key, value),
            None => self.settings.forget(key),
        }
    }

    pub fn set_drives(&mut self, drives: Vec<(String, String)>) {
        self.env.drives = drives;
        let key = "searchDrivesOn";
        if self.values.get(key) == self.orig.get(key) && self.settings.legacy_search_drives() {
            let roots: Vec<_> = self.env.drives.iter().map(|(root, _)| root.clone()).collect();
            let on = self.settings.search_drive_lists(&roots).0.into_iter().collect::<Vec<_>>().join(",");
            self.values.insert(key, on.clone());
            self.orig.insert(key, on);
        }
    }

    pub fn get(&self, key: &str) -> &str {
        self.values.get(key).map_or("", String::as_str)
    }

    pub fn on(&self, key: &str) -> bool {
        wizard_logic::switch_draft(&self.values, key)
    }

    /// The choice or number as an index/count; 0 when it is not one.
    pub fn index(&self, key: &str) -> usize {
        self.get(key).parse().unwrap_or(0)
    }

    pub fn set(&mut self, key: &'static str, value: impl Into<String>) {
        let value = value.into();
        if key == "searchHistory" && self.get(key) != value {
            if self.setup && self.orig.get(key) == Some(&value) {
                self.history_edit = None;
            } else {
                self.edit_history(value == "1");
            }
        }
        self.values.insert(key, value);
    }

    fn edit_history(&mut self, keep: bool) {
        let at = history_choice_time();
        self.history_edit = Some(match &self.store {
            Store::Real => HistoryChoice::for_profile(keep, at),
            Store::File(file) => HistoryChoice::capture(keep, at, Some(file)),
            Store::Never => HistoryChoice::capture(keep, at, None),
        });
    }

    /// The settings that differ from when the draft was made, in the settings' order.
    pub fn changed(&self) -> Vec<&'static Pref> {
        PREFS.iter().filter(|p| match p.key {
            "aiWebLookup" if !self.setup => false,
            "searchHistory" => self.history_edit.is_some(),
            "oExplorer" => self.explorer_change().is_some(),
            key => self.values.get(key).is_some_and(|value| {
                self.outstanding.contains_key(key) || self.orig.get(key) != Some(value)
            }),
        }).collect()
    }

    /// Whether anything differs.
    pub fn dirty(&self) -> bool {
        !self.changed().is_empty() || self.look_dirty() || self.ai_dirty()
    }

    pub(crate) fn ai_dirty(&self) -> bool {
        !self.setup && self.ai.io.is_some() && self.ai.dirty(&self.env.ai, self.on("aiWebLookup"))
    }

    /// Whether the Theme page's picks (or the user's own set) differ from the settings'.
    pub fn look_dirty(&self) -> bool {
        self.looks != self.looks_orig || self.custom != self.custom_orig
    }

    /// Cancel: the draft is what it was.
    pub fn cancel(&mut self) {
        self.ai.cancel(&self.env.ai);
        self.values = self.orig.clone();
        self.history_edit = None;
        self.explorer_reset_while_busy = false;
        self.community_reset_while_loading = false;
        self.looks = self.looks_orig.clone();
        self.custom = self.custom_orig.clone();
    }

    /// The first changed setting that cannot be saved, with where it is.
    pub fn invalid(&self) -> Option<Invalid> {
        for p in self.changed() {
            let v = self.get(p.key);
            let number = || match p.kind {
                Kind::Number(k, unit) => wizard_logic::number_error(v, k.floor, k.max, p.label, unit),
                _ => None,
            };
            if let Some(message) = wizard_logic::preference_error(p.key, v, number) {
                let (sec, group) = place(p.key).unwrap_or((0, 0));
                return Some(Invalid { key: p.key, sec, group, message });
            }
        }
        if self.ai_dirty() {
            let why = self.ai.unavailable(&self.store).map(str::to_owned)
                .or_else(|| self.ai.prepare(self.on("aiWebLookup")).err());
            if let Some(message) = why {
                let (sec, group) = place("ai").unwrap_or((0, 0));
                return Some(Invalid { key: "ai", sec, group, message });
            }
        }
        None
    }

    /// Save: the changed settings staged into a copy of the settings and written through the
    /// store; nothing at all when no setting changed. On success the copy, as written (a list
    /// another window changed meanwhile holds both windows' items), is what the settings are,
    /// and the draft is read again from it: that is the new baseline. Returns the settings
    /// written, or why nothing was (the draft is kept).
    ///
    /// "Scan with Sprawl" in Explorer and the administrator permissions are not in the file: as
    /// 1.0.16's Save does, each is changed after the file was written (not when that failed), and
    /// its switch then shows what the registry or the store holds. What could not be changed is
    /// in [`unapplied`](Self::unapplied).
    pub fn save(&mut self) -> Result<Vec<&'static str>, String> {
        self.save_changes(None).map_err(|e| match e {
            WriteError::Failed(why) | WriteError::Waiting(why) => why,
        })
    }

    pub(crate) fn save_setup(&mut self, finish: bool) -> Result<Vec<&'static str>, WriteError> {
        self.save_changes(Some(finish))
    }

    pub(crate) fn explorer_change(&self) -> Option<bool> {
        (self.explorer_reset_while_busy || self.values.get("oExplorer") != self.orig.get("oExplorer")).then(|| self.on("oExplorer"))
    }

    pub(crate) fn apply_explorer(&mut self, want: bool) {
        if !(self.env.menu.set)(want) {
            self.unapplied.push(MENU_NOT_CHANGED.into());
        }
        self.take_explorer_snapshot((self.env.menu.installed)(), false);
    }

    pub(crate) fn take_explorer_snapshot(&mut self, state: MenuRead, preserve_edit: bool) {
        let keep = preserve_edit && self.explorer_change().is_some();
        self.env.explorer_busy = state == MenuRead::Busy;
        self.env.explorer_unavailable = state == MenuRead::Unavailable;
        if let MenuRead::Ready(installed) = state {
            self.env.explorer = installed;
            let shown = on(installed);
            if !keep {
                self.values.insert("oExplorer", shown.clone());
            }
            self.orig.insert("oExplorer", shown);
        }
        if !self.env.explorer_busy {
            self.explorer_reset_while_busy = false;
        }
    }

    fn save_changes(&mut self, setup: Option<bool>) -> Result<Vec<&'static str>, WriteError> {
        self.unapplied.clear();
        self.alert_warning = None;
        if self.community_reset_while_loading {
            return Err(WriteError::Failed("Sprawl is still reading your community cleaner preference. Try Save again in a moment.".into()));
        }
        let keep_choices = setup != Some(false);
        if let Some(bad) = keep_choices.then(|| self.invalid()).flatten() {
            return Err(WriteError::Failed(bad.message));
        }
        let (admin, mut changed): (Vec<&'static Pref>, Vec<&'static Pref>) = self.changed().into_iter()
            .filter(|p| keep_choices && (!not_wired(p.key) || (self.setup && setup_only(p.key))))
            .partition(|p| is_admin(p.key));
        let menu = changed.iter().position(|p| p.key == "oExplorer").map(|i| changed.remove(i)).map(|p| self.on(p.key));
        if menu.is_some() && (self.env.explorer_busy || self.env.explorer_unavailable) {
            let why = if self.env.explorer_busy { MENU_BUSY } else { MENU_UNAVAILABLE };
            return Err(WriteError::Failed(why.into()));
        }
        let looks = keep_choices && self.look_dirty();
        let web = self.on("aiWebLookup");
        let ai = self.ai_dirty().then(|| self.ai.prepare(web)).transpose().map_err(WriteError::Failed)?;
        if setup.is_none() && changed.is_empty() && !looks && admin.is_empty() && menu.is_none() && ai.is_none() {
            return Ok(Vec::new());
        }
        if self.store == Store::Never {
            return Err(WriteError::Failed(NEVER_SAVES.into()));
        }
        // what the draft asks of each, before the file's write reads the draft again
        let admin: Vec<(&'static Pref, bool)> = admin.into_iter().map(|p| (p, self.on(p.key))).collect();
        let mut saved = if changed.is_empty() && !looks && admin.is_empty() && setup.is_none() { Vec::new() }
            else { self.save_file(changed, looks, admin, setup)? };
        if let Some(want) = menu {
            self.apply_explorer(want);
            saved.push("oExplorer");
        }
        if let Some(edit) = ai {
            // Regular settings are written first, as in WinUI. The checked AI save
            // runs credential operations only after its file is saved under the lock.
            let problem = match self.ai.save(&self.store, &edit) {
                Ok((config, issues)) => {
                    self.env.ai = config;
                    self.orig.insert("aiWebLookup", on(self.env.ai.web_lookup));
                    self.values.insert("aiWebLookup", on(self.env.ai.web_lookup));
                    saved.push("ai");
                    if issues.is_empty() {
                        None
                    } else {
                        Some(issues.join("; "))
                    }
                }
                Err(why) => {
                    self.values.insert("aiWebLookup", on(web));
                    Some(why)
                }
            };
            if let Some(problem) = problem {
                if saved.is_empty() {
                    return Err(WriteError::Failed(problem));
                }
                self.unapplied.push(problem);
            }
        }
        Ok(saved)
    }

    /// The file's part of [`save`](Self::save): the settings `changed` (and the Theme page's
    /// picks when `looks`) staged and written through the store.
    fn save_file(&mut self, changed: Vec<&'static Pref>, looks: bool, admin: Vec<(&'static Pref, bool)>, setup: Option<bool>) -> Result<Vec<&'static str>, WriteError> {
        let mut staged = self.settings.clone();
        // a file the readers would refuse (a merged list of folders to skip over their limit, a
        // file over the size read) is not written: the save fails and the draft is kept
        staged.check_writes();
        let history = self.history_edit.filter(|_| setup != Some(false));
        if let Some(choice) = history {
            staged.stage_search_history(choice);
        }
        if looks {
            self.stage_looks(&mut staged);
        }
        let mut setup_values = Vec::new();
        if setup.is_some() {
            staged.set_bool(WIZARD_DONE, true);
            setup_values.push((WIZARD_DONE, "1".into()));
            if setup == Some(true) && self.values.get(WIZARD_PROVIDER) != self.orig.get(WIZARD_PROVIDER) {
                let id = PROVIDER_IDS[self.index(WIZARD_PROVIDER).min(PROVIDER_IDS.len() - 1)];
                staged.set(WIZARD_PROVIDER, id);
                setup_values.push((WIZARD_PROVIDER, id.into()));
            }
        }
        for p in changed.iter().filter(|p| p.key != "searchHistory") {
            let choices = PrefChoices { units: &prefs::UNIT_ITEMS, aa: &prefs::AA_ITEMS, caps: &prefs::CAPS_MB };
            let v = self.get(p.key).to_string();
            if p.key == crate::community_downloads::SETTING || (self.setup && p.key == "aiWebLookup") {
                // The WinUI Settings writer puts this in Advisor memory. The port and its
                // first-run setup use settings.ini, including an explicit off for upgrades.
                staged.stage(p.key, v);
                continue;
            }
            if p.key == "searchDrivesOn" {
                let fixed = self.env.drives.iter().map(|(root, _)| root.clone()).collect();
                staged.stage_search_drives(&self.orig[p.key], v, fixed);
                continue;
            }
            wizard_logic::stage_pref(&mut staged, p.key, &v, choices, |s| match p.kind {
                Kind::Switch(_) => s.set_bool(p.key, v == "1"),
                Kind::Number(k, _) => s.set(p.key, wizard_logic::choice_number(&v, k.floor, k.max).unwrap_or(k.default)),
                _ => {}
            });
            if self.outstanding.contains_key(p.key) {
                for &key in stored_keys(p.key) {
                    if staged.has_pending_key(key) {
                        continue;
                    }
                    match staged.get(key).map(str::to_owned) {
                        Some(value) => staged.stage(key, value),
                        None => staged.remove(key),
                    }
                }
            }
        }
        self.sequence = next_save_sequence();
        let setup_keys: Vec<_> = setup_values.iter().map(|(key, _)| *key).collect();
        let admin_keys: Vec<_> = admin.iter().map(|(p, _)| p.key).collect();
        let attempt = SaveAttempt {
            draft: self.identity.clone(),
            sequence: self.sequence,
            alert_warning: None,
            admin_saved: Vec::new(), admin, admin_io: self.env.admin_io,
            values: changed.iter().map(|p| (p.key, self.get(p.key).to_string())).chain(looks.then(|| (LOOK_KEY, theme_options::line(&self.looks, 0)))).chain(setup_values).collect(),
            retries: changed.iter().filter(|p| self.outstanding.contains_key(p.key)).map(|p| p.key).collect(),
            history,
        };
        let written = match (&self.store, self.writer.as_mut()) {
            (Store::Never, _) => return Err(WriteError::Failed(NEVER_SAVES.into())),
            // in its turn with the window's other writes (unstamped there, as every save of this
            // front end: the WinUI one's legacy migration still runs)
            (_, Some(write)) => match write(staged, attempt) {
                Ok(written) => written,
                Err(WriteError::Failed(why)) => return Err(WriteError::Failed(why)),
                Err(WriteError::Waiting(why)) => {
                    self.outstanding.extend(changed.iter().filter(|p| p.key != "searchHistory").map(|p| (p.key, self.sequence)));
                    self.outstanding.extend(admin_keys.iter().map(|&key| (key, self.sequence)));
                    return Err(WriteError::Waiting(why));
                }
            },
            (Store::Real, None) => return Err(WriteError::Failed("Couldn't save the settings: this window has no settings writer.".into())),
            (Store::File(path), None) => {
                // a refusal by the save's own checks is a sentence of its own, said as it is
                if attempt.has_file_edits() {
                    staged.save_to(path).map_err(|e| WriteError::Failed(sprawl_shell::settings::save_error_words("Couldn't save the settings", &e)))?;
                }
                WrittenSettings { settings: staged, alert_warning: None, admin: attempt.apply_admin() }
            }
        };
        self.apply_admin_results(written.admin, self.sequence, true);
        self.settings = written.settings;
        self.ai_saved_offline = self.settings.offline();
        self.alert_warning = written.alert_warning;
        self.values = Self::read(&self.settings, &self.env);
        self.orig = self.values.clone();
        self.looks = Picks::from_settings(|k| self.settings.get(k));
        self.looks_orig = self.looks.clone();
        self.custom = read_custom(&self.settings);
        self.custom_orig = self.custom.clone();
        self.saved_at.extend(changed.iter().map(|p| (p.key, self.sequence)));
        if looks {
            self.saved_at.insert(LOOK_KEY, self.sequence);
        }
        for p in &changed {
            self.outstanding.remove(p.key);
        }
        for key in &admin_keys { self.outstanding.remove(key); }
        self.history_edit = None;
        Ok(changed.into_iter().map(|p| p.key).chain(looks.then_some(LOOK_KEY)).chain(admin_keys).chain(setup_keys).collect())
    }

    fn apply_admin_results(&mut self, results: Vec<AdminSaved>, sequence: u64, same_draft: bool) -> bool {
        let mut applied = false;
        for result in results {
            let key = result.key;
            if self.saved_at(key) >= sequence { continue; }
            let edited = if same_draft { self.on(key) != result.submitted } else { self.values.get(key) != self.orig.get(key) };
            self.env.admin.retain(|(k, _)| *k != key);
            self.env.admin.push((key, result.actual));
            let actual = on(result.actual);
            if !edited { self.values.insert(key, actual.clone()); }
            self.orig.insert(key, actual);
            self.saved_at.insert(key, sequence);
            if sequence == self.sequence {
                self.unapplied.extend(result.error);
            }
            applied = true;
        }
        applied
    }

    /// The picks that changed, and the user's own set if it did, put in the settings to write:
    /// one `look.<option>` key each, as the WinUI front end's Save writes them.
    fn stage_looks(&self, staged: &mut Settings) {
        for k in theme_options::KV_ORDER {
            if self.looks.name(k) != self.looks_orig.name(k) {
                staged.set(&format!("look.{k}"), self.looks.name(k));
            }
        }
        if self.custom != self.custom_orig {
            staged.set("look.custom", self.custom.as_ref().map(|(p, m)| theme_options::line(p, *m)).unwrap_or_default());
        }
    }

    pub fn saved_at(&self, key: &str) -> u64 {
        self.saved_at.get(key).copied().unwrap_or_default()
    }

    pub(crate) fn save_sequence(&self) -> u64 {
        self.sequence
    }

    pub fn save_finished(&mut self, attempt: &SaveAttempt) {
        if Arc::ptr_eq(&self.identity, &attempt.draft) {
            for key in attempt.keys() {
                if self.outstanding.get(key) == Some(&attempt.sequence) {
                    self.outstanding.remove(key);
                }
            }
        }
    }

    /// A late Save from the previous draft changes the reopened draft's theme baseline.
    /// Keep a theme the user picked in the reopened draft.
    fn follow_saved_theme(&mut self, written: &Settings) {
        let edited = self.values.get(MODE_KEY) != self.orig.get(MODE_KEY) || self.outstanding.contains_key(MODE_KEY);
        match written.get(MODE_KEY) {
            Some(mode) => self.settings.remember(MODE_KEY, mode),
            None => self.settings.forget(MODE_KEY),
        }
        let value = saved_mode(written).to_string();
        if !edited {
            self.values.insert(MODE_KEY, value.clone());
        }
        self.orig.insert(MODE_KEY, value);
    }

    /// Apply a late completion to its own draft. Keep edits made after submission and
    /// skip keys already confirmed by a newer Save. Returns whether this is the latest attempt.
    pub fn late_saved(&mut self, mut attempt: SaveAttempt, written: &Settings, follow_theme: bool) -> Option<bool> {
        let same = Arc::ptr_eq(&self.identity, &attempt.draft);
        self.save_finished(&attempt);
        let admin = self.apply_admin_results(std::mem::take(&mut attempt.admin_saved), attempt.sequence, same);
        if !same {
            if follow_theme {
                self.follow_saved_theme(written);
                return Some(false);
            }
            return admin.then_some(false);
        }
        if attempt.history == self.history_edit {
            self.history_edit = None;
        }
        let mut saved = Self::read(written, &self.env);
        let mut applied = admin;
        for (key, submitted) in attempt.values {
            if self.saved_at.get(key).is_some_and(|&at| at >= attempt.sequence) {
                continue;
            }
            for &stored in stored_keys(key) {
                match written.get(stored) {
                    Some(value) => self.settings.remember(stored, value),
                    None => self.settings.forget(stored),
                }
            }
            if key == "offline" { self.ai_saved_offline = written.offline(); }
            if key == LOOK_KEY {
                // the Theme page's picks: the settings now hold what was submitted, which is the
                // baseline; what was picked since stays an edit
                let edited = theme_options::line(&self.looks, 0) != submitted;
                let picks = Picks::from_settings(|k| written.get(k));
                let custom = read_custom(written);
                if !edited {
                    self.looks = picks.clone();
                    self.custom = custom.clone();
                }
                self.looks_orig = picks;
                self.custom_orig = custom;
                self.saved_at.insert(key, attempt.sequence);
                applied = true;
                continue;
            }
            let edited = if key == "searchHistory" { self.history_edit.is_some() } else { self.get(key) != submitted };
            match saved.remove(key) {
                Some(value) => {
                    if !edited {
                        self.values.insert(key, value.clone());
                    }
                    self.orig.insert(key, value);
                }
                None => {
                    if !edited {
                        self.values.remove(key);
                    }
                    self.orig.remove(key);
                }
            }
            self.saved_at.insert(key, attempt.sequence);
            applied = true;
        }
        applied.then_some(attempt.sequence == self.sequence)
    }

    /// Reset: the defaults of `keys` (those on screen) staged in the draft, as the WinUI front end's
    /// `reset_draft` does. The administrator switches only when elevated; the settings shown
    /// fixed not at all (their rows would show a value Save does not write).
    pub fn reset(&mut self, keys: &[&'static str]) {
        let ai_available = self.ai.unavailable(&self.store).is_none();
        let keys: Vec<&'static str> = keys.iter().copied().filter(|k| !not_wired(k) && (ai_available || *k != "aiWebLookup")).collect();
        self.explorer_reset_while_busy |= self.env.explorer_busy && keys.contains(&"oExplorer");
        self.community_reset_while_loading |= self.env.community_loading && keys.contains(&crate::community_downloads::SETTING);
        let plan = wizard_logic::reset_plan("section", &keys, is_admin);
        if plan.provider && ai_available {
            self.ai.reset();
        }
        let elevated = self.env.elevated;
        let prefs = PREFS.iter().map(|p| (p.key, p));
        let kept_history = self.on("searchHistory");
        wizard_logic::reset_draft(&mut self.values, plan.keys, elevated, prefs, is_admin, |p| p.default_value());
        let keep = self.on("searchHistory");
        if keep != kept_history {
            self.edit_history(keep);
        }
    }

    /// Restore preference defaults (1.0.16's `PfB_resetAll`): the defaults of every setting staged
    /// in the draft, the administrator switches only when elevated, and the Theme page back to
    /// Sprawl's own except for its deferred options ([`Draft::restore_theme`]). The active AI
    /// provider is set to Off. Saved servers, credentials, scan history, saved searches,
    /// the Keep list and Advisor memory are independent of this reset.
    pub fn restore_all(&mut self) {
        let keys: Vec<&'static str> = PREFS.iter().map(|p| p.key).collect();
        self.reset(&keys);
        self.restore_theme();
    }

    /// The choice picked for Theme page option `o` (not `mode`), as the settings keep it.
    pub fn look(&self, o: &Opt) -> usize {
        self.looks.index(o)
    }

    /// The picks the draft has.
    pub fn picks(&self) -> &Picks {
        &self.looks
    }

    /// The user's own set (Custom): its picks and light or dark choice.
    pub fn custom(&self) -> Option<&(Picks, usize)> {
        self.custom.as_ref()
    }

    /// The preset the draft's picks and light or dark make.
    pub fn preset(&self) -> usize {
        theme_options::which(&self.looks, self.index(MODE_KEY))
    }

    /// The user's own set is what is picked now: any pick of the page is it (Custom).
    fn own(&mut self) {
        self.custom = Some((self.looks.clone(), self.index(MODE_KEY)));
    }

    /// Light or dark was picked on the Theme page: it is part of the user's own set (Custom), as
    /// any pick of the page is.
    pub fn mode_picked(&mut self) {
        self.own();
    }

    /// A dropdown's pick: option `key` set to choice `i`. Picking Custom colour keeps the colour
    /// there is (the native picker changes it: [`set_accent_colour`](Self::set_accent_colour)).
    /// False when nothing changed.
    pub fn pick_look(&mut self, key: &str, i: usize) -> bool {
        let Some(o) = theme_options::opt(key) else { return false };
        if self.looks.index(o) == i {
            return false;
        }
        self.looks = self.looks.with_pick(key, i);
        self.own();
        true
    }

    /// The custom accent colour (`0xRRGGBB`) picked in the colour dialog.
    pub fn set_accent_colour(&mut self, rgb: u32) {
        self.looks.set("accent", &format!("#{:06x}", rgb & 0x00FF_FFFF));
        self.own();
    }

    /// A preset (an index of `PRESETS`): its picks, and its light or dark if it sets one. Custom
    /// brings back the user's own set, or makes what is picked now it.
    pub fn apply_preset(&mut self, i: usize) {
        match theme_options::preset(i) {
            Some((picks, mode)) => {
                self.looks = picks;
                if let Some(m) = mode {
                    self.set(MODE_KEY, m.to_string());
                }
            }
            None => match self.custom.clone() {
                Some((picks, mode)) => {
                    self.looks = picks;
                    self.set(MODE_KEY, mode.to_string());
                }
                None => self.own(),
            },
        }
    }

    /// The theme as one line, for Copy theme: the same line the WinUI front end writes.
    pub fn theme_line(&self) -> String {
        theme_options::line(&self.looks, self.index(MODE_KEY))
    }

    /// Paste theme: only the options and values this version knows are taken, and the light or
    /// dark if the line has it. False when the text is not a copied theme (nothing changed).
    pub fn paste_theme(&mut self, text: &str) -> bool {
        let Some((picks, mode)) = theme_options::parse_line(text.trim()) else { return false };
        self.looks = picks;
        if let Some(m) = mode {
            self.set(MODE_KEY, m.to_string());
        }
        self.own();
        true
    }

    /// The Theme part of Restore preference defaults (only that): Back to Sprawl's own for the
    /// live options, light or dark and the user's own set; the options that return in 2.1
    /// ([`crate::settings_theme::UNAVAILABLE`]) keep their saved picks, as Restore's note and the
    /// CHANGELOG say of every 2.1 setting. The Theme page's own Back to Sprawl's own and its
    /// Reset are [`Draft::back_to_own`], a full reset (1.0.16's `theme_reset`).
    pub fn restore_theme(&mut self) {
        let kept: Vec<(&str, String)> = crate::settings_theme::UNAVAILABLE.iter().map(|(k, _)| (*k, self.looks_orig.name(k).to_string())).collect();
        self.back_to_own();
        for (k, saved) in kept {
            self.looks.set(k, &saved);
        }
    }

    /// Back to Sprawl's own look: its picks, Like Windows, and no set of the user's own.
    pub fn back_to_own(&mut self) {
        self.looks = Picks::default();
        self.set(MODE_KEY, "0");
        self.custom = None;
    }
}

/// The section (an index of `Sec::ALL`) and group (an index of its groups) holding setting `key`.
/// Light or dark is `theme` in the settings and `mode` among the Theme page's options; Restore
/// preference defaults (`recovery`) is in the group of the data folders.
pub fn place(key: &str) -> Option<(usize, usize)> {
    let key = match key {
        MODE_KEY => "mode",
        RECOVERY | OPEN_ROAMING | OPEN_LOCAL => "dataFolder",
        k => k,
    };
    Sec::ALL.iter().enumerate().find_map(|(si, s)| groups(*s).iter().position(|g| g.1.contains(&key)).map(|gi| (si, gi)))
}

/// Find's name for Restore preference defaults, which is a button of the Data section.
pub const RECOVERY: &str = "recovery";

/// What Restore preference defaults leaves as it is ([`Draft::restore_all`]).
macro_rules! recovery_help {
    () => {
        "Keeps scan history, saved searches, the Keep list, program folders and the Advisor's memory."
    };
}

/// The line under Recovery's heading.
pub const RECOVERY_HELP: &str = recovery_help!();
/// Find's names for the Data section's two buttons that open the data folders.
pub const OPEN_ROAMING: &str = "openRoaming";
pub const OPEN_LOCAL: &str = "openLocal";

/// A section's groups as the page shows them: Sprawl's, and for Theme the presets and the options.
pub fn groups(sec: Sec) -> &'static [SettingGroup] {
    if sec == Sec::Theme { THEME_GROUPS } else { sec.groups() }
}

/// The settings `query` finds: every word in a setting's name, help, group or section; the
/// ones with the words in their name first (at most twelve). Each is (section, group, key, "Name
/// · Section > Group"), where the Theme page's options are found as well.
pub fn find(query: &str) -> Vec<SettingsHit> {
    #[allow(clippy::type_complexity)]
    let mut rows: Vec<(usize, &'static str, &'static str, &'static str, &'static str, &'static [SettingGroup])> = Vec::new();
    for p in PREFS.iter().filter(|p| p.sec != Sec::Theme && !left_out(p.key)) {
        if let Some(si) = Sec::ALL.iter().position(|s| *s == p.sec) {
            rows.push((si, p.key, p.label, p.help, p.sec.title(), p.sec.groups()));
        }
    }
    if let Some(data) = Sec::ALL.iter().position(|s| *s == Sec::Data) {
        // the buttons' own group, for Find: Data has one group, with the folders and these
        const DATA: &[SettingGroup] = &[("Data and recovery", &["dataFolder", OPEN_ROAMING, OPEN_LOCAL, RECOVERY])];
        rows.push((data, OPEN_ROAMING, "Open Roaming data", "Settings, rules and what the Advisor remembers: the folder %APPDATA%\\Sprawl", Sec::Data.title(), DATA));
        rows.push((data, OPEN_LOCAL, "Open Local data", "Scan history, logs and caches: the folder %LOCALAPPDATA%\\Sprawl", Sec::Data.title(), DATA));
        rows.push((data, RECOVERY, "Restore preference defaults", concat!("Recovery: put every preference back to its default. ", recovery_help!()), Sec::Data.title(), DATA));
    }
    let theme = Sec::ALL.iter().position(|s| *s == Sec::Theme).unwrap_or(1);
    rows.push((theme, "preset", "Preset", "Sprawl, Windows, Midnight, Paper or Custom: a set of picks for every option below", Sec::Theme.title(), THEME_GROUPS));
    for (o, help) in OPTS.iter().zip(theme_helps()) {
        rows.push((theme, o.key, o.label, help.as_str(), Sec::Theme.title(), THEME_GROUPS));
    }
    // Light or dark is found as `mode`, its option, and is the setting `theme`
    let mut hits = wizard_logic::find_settings(query, rows);
    for h in &mut hits {
        if h.2 == "mode" {
            h.2 = MODE_KEY;
        }
    }
    hits
}

/// What Find reads as the help of each Theme option: its choices' words (Mica finds
/// Backdrop), and for Light or dark the help of its setting as well.
fn theme_helps() -> &'static [String] {
    static HELPS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    HELPS.get_or_init(|| {
        OPTS.iter()
            .map(|o| {
                let words = o.choices.iter().map(|c| c.1).collect::<Vec<_>>().join(", ");
                if o.key == "mode" { format!("{} {words}", prefs::get(MODE_KEY).map_or("", |p| p.help)) } else { words }
            })
            .collect()
    })
}

/// A "Scan with Sprawl" entry kept in this thread only, for tests: whether it is there, whether
/// adding and removing work, and every call made, in order. Never the registry.
#[cfg(test)]
pub(crate) mod menu_fake {
    use super::{MenuIo, MenuRead};
    use std::cell::{Cell, RefCell};

    thread_local! {
        static THERE: Cell<bool> = const { Cell::new(false) };
        static WORKS: Cell<bool> = const { Cell::new(true) };
        static BUSY: Cell<bool> = const { Cell::new(false) };
        static UNAVAILABLE: Cell<bool> = const { Cell::new(false) };
        static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn call(what: String) {
        CALLS.with(|c| c.borrow_mut().push(what));
    }

    fn set(on: bool) -> bool {
        call(format!("set {on}"));
        if WORKS.get() {
            THERE.set(on);
        }
        WORKS.get()
    }

    fn migrate() {
        call("migrate".into());
    }

    fn installed() -> MenuRead {
        call("installed".into());
        if UNAVAILABLE.get() { MenuRead::Unavailable }
        else if BUSY.get() { MenuRead::Busy }
        else { MenuRead::Ready(THERE.get()) }
    }

    pub const IO: MenuIo = MenuIo { set, migrate, installed };

    /// The entry there or not, adding and removing working or failing, no calls yet.
    pub fn reset(there: bool, works: bool) {
        THERE.set(there);
        WORKS.set(works);
        BUSY.set(false);
        UNAVAILABLE.set(false);
        CALLS.with(|c| c.borrow_mut().clear());
    }

    pub fn works(works: bool) {
        WORKS.set(works);
    }

    pub fn busy(busy: bool) {
        BUSY.set(busy);
    }

    pub fn unavailable() {
        UNAVAILABLE.set(true);
    }

    /// The calls made since the last look.
    pub fn calls() -> Vec<String> {
        CALLS.with(|c| std::mem::take(&mut *c.borrow_mut()))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A settings file of its own in a folder of its own: never the user's.
    pub(crate) fn scratch(name: &str) -> (PathBuf, PathBuf, crate::TestCleanup) {
        let mut root = std::env::temp_dir().join(format!("sprawl-next-{name}-{}", std::process::id()));
        let cleanup = crate::TestCleanup::isolate(&mut root);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Sprawl")).unwrap();
        (root.clone(), root.join("Sprawl").join("settings.ini"), cleanup)
    }

    fn draft(store: Store) -> Draft {
        Draft::new(Settings::default(), Env::demo(), store)
    }

    #[test]
    fn a_new_draft_holds_the_defaults_and_nothing_differs() {
        let d = draft(Store::Never);
        for p in PREFS.iter().filter(|p| p.sec != Sec::Theme || p.key == "theme") {
            if let Some(want) = p.default_value() {
                if p.key == "aiWebLookup" {
                    continue;
                }
                assert_eq!(d.get(p.key), want, "{}", p.key);
            }
        }
        assert!(!d.dirty());
        assert_eq!(d.preset(), 0, "Sprawl's own look");
    }

    #[test]
    fn a_change_is_in_the_draft_and_cancel_takes_it_back() {
        let mut d = draft(Store::Never);
        d.set("decimal", "1");
        d.set("tuneLaterDays", "45");
        assert!(d.dirty());
        assert_eq!(d.changed().iter().map(|p| p.key).collect::<Vec<_>>(), ["decimal", "tuneLaterDays"]);
        d.cancel();
        assert!(!d.dirty());
        assert_eq!(d.get("decimal"), "0");
    }

    #[test]
    fn community_download_preferences_use_the_setup_key_and_override_legacy_memory() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-community-settings").unwrap();
        let folder = dir.path().join("Sprawl");
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("settings.ini");
        let mut settings = Settings::default();
        settings.set_bool("communityFetch", true);
        settings.save_unstamped_to(&path).unwrap();
        let env = Env { community: Some(false), ..Env::default() };
        let mut draft = Draft::new(Settings::load_from(&path), env, Store::File(path.clone()));
        assert!(draft.on("communityFetch"), "read the first-run setup choice");
        draft.set("communityFetch", "0");
        draft.set("tuneCommunityDays", "21");
        assert!(draft.save().is_ok());
        let saved = Settings::load_from(&path);
        assert_eq!(saved.bool("communityFetch"), Some(false));
        assert_eq!(saved.num("tuneCommunityDays"), Some(21.0));
        let env = Env { community: Some(true), ..Env::default() };
        assert!(!Draft::new(saved, env.clone(), Store::Never).on("communityFetch"));
        assert!(Draft::new(Settings::default(), env, Store::Never).on("communityFetch"));
    }

    #[test]
    fn explorer_reset_during_cleanup_survives_the_next_snapshot() {
        let (_, path, _cleanup) = scratch("reset-explorer-busy");
        menu_fake::reset(true, true);
        menu_fake::busy(true);
        let env = Env { explorer_busy: true, menu: menu_fake::IO, ..Env::default() };
        let mut draft = Draft::new(Settings::default(), env, Store::File(path));
        draft.reset(&["oExplorer"]);
        assert!(draft.dirty());
        assert_eq!(draft.save().unwrap_err(), MENU_BUSY);
        menu_fake::busy(false);
        draft.take_explorer_snapshot((menu_fake::IO.installed)(), true);
        assert!(draft.env.explorer && !draft.on("oExplorer"));
        assert_eq!(draft.save().unwrap(), ["oExplorer"]);
        assert_eq!(menu_fake::calls(), ["installed", "set false", "installed"]);
    }

    #[test]
    fn save_writes_the_changed_settings_through_the_store_and_keeps_every_other_key() {
        let (root, file, _cleanup) = scratch("save");
        std::fs::write(&file, "keepMe=yes\r\nsettingsSchema=1\r\ndecimal=0\r\n").unwrap();
        let mut d = Draft::new(Settings::load_from(&file), Env::demo(), Store::File(file.clone()));
        d.set("decimal", "1");
        d.set("units", "4");
        d.set("tuneLaterDays", "45");
        d.set("lift", "120");
        d.set("theme", "2");
        let mut saved = d.save().unwrap();
        saved.sort_unstable();
        assert_eq!(saved, ["decimal", "lift", "theme", "tuneLaterDays", "units"]);
        assert!(!d.dirty(), "what was saved is the new baseline");
        let text = std::fs::read_to_string(&file).unwrap();
        // every line of the file: the keys it had, the five written, and nothing else
        let mut lines: Vec<&str> = text.lines().filter(|l| !l.starts_with("lift=")).collect();
        lines.sort_unstable();
        assert_eq!(lines, ["decimal=1", "keepMe=yes", "settingsSchema=1", "theme=2", "tuneLaterDays=45", "units=uGB"], "{text}");
        // the map's strength is kept as the fraction the shared code gives (a float, 1.2 about)
        assert_eq!(text.lines().filter(|l| l.starts_with("lift=")).count(), 1, "{text}");
        let lift: f64 = text.lines().find_map(|l| l.strip_prefix("lift=")).unwrap().parse().unwrap();
        assert!((lift - 1.2).abs() < 1e-4, "{text}");
        // what a second window reads back is the draft
        let again = Draft::new(Settings::load_from(&file), Env::demo(), Store::Never);
        assert_eq!((again.get("decimal"), again.get("units"), again.get("lift"), again.get("tuneLaterDays")), ("1", "4", "120", "45"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_save_with_no_store_or_a_bad_value_writes_nothing_and_keeps_the_draft() {
        let mut d = draft(Store::Never);
        d.set("decimal", "1");
        assert!(d.save().is_err());
        assert!(d.dirty(), "the draft is kept");
        let (root, file, _cleanup) = scratch("bad");
        let mut d = Draft::new(Settings::load_from(&file), Env::demo(), Store::File(file.clone()));
        d.set("tuneLaterDays", "9999");
        let bad = d.invalid().unwrap();
        assert_eq!(bad.key, "tuneLaterDays");
        assert_eq!(Sec::ALL[bad.sec], Sec::Cleaning);
        assert!(bad.message.contains("whole number from 1 to 365"), "{}", bad.message);
        assert!(d.save().is_err());
        assert!(!file.exists(), "nothing was written");
        d.set("tuneLaterDays", "30");
        d.set("scanExclude", "not a path");
        assert_eq!(d.invalid().unwrap().key, "scanExclude");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn settings_the_page_is_not_wired_to_are_not_written() {
        let (root, file, _cleanup) = scratch("unwired");
        let mut d = Draft::new(Settings::load_from(&file), Env::demo(), Store::File(file.clone()));
        d.set("adminHandOff", "1");
        d.set("decimal", "1");
        assert_eq!(d.save().unwrap(), ["decimal"]);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("adminHandOff"), "{text}");
        let _ = std::fs::remove_dir_all(root);
    }

    /// An administrator store kept in this thread only: what it holds, whether it takes writes,
    /// and every write asked for. Never the registry.
    mod admin_fake {
        use std::cell::RefCell;
        thread_local! {
            pub static HELD: RefCell<Vec<(String, bool)>> = const { RefCell::new(Vec::new()) };
            pub static REFUSE: RefCell<Option<String>> = const { RefCell::new(None) };
            pub static WRITES: RefCell<Vec<(String, bool)>> = const { RefCell::new(Vec::new()) };
        }
        pub fn get(k: &str) -> bool {
            HELD.with(|h| h.borrow().iter().any(|(n, v)| n == k && *v))
        }
        pub fn set(k: &str, on: bool) -> Result<(), String> {
            WRITES.with(|w| w.borrow_mut().push((k.to_string(), on)));
            if let Some(e) = REFUSE.with(|r| r.borrow().clone()) {
                return Err(e);
            }
            HELD.with(|h| {
                let mut h = h.borrow_mut();
                h.retain(|(n, _)| n != k);
                h.push((k.to_string(), on));
            });
            Ok(())
        }
        pub fn writes() -> Vec<(String, bool)> {
            WRITES.with(|w| std::mem::take(&mut *w.borrow_mut()))
        }
    }

    const ADMIN_FAKE: AdminIo = AdminIo { get: admin_fake::get, set: admin_fake::set };

    /// Always run as administrator is an ordinary setting of the file. Live permissions are
    /// written to their store after the file, and the switches show what the store holds.
    #[test]
    fn always_run_goes_to_the_file_and_the_live_permissions_to_their_store() {
        let (root, file, _cleanup) = scratch("admin-save");
        std::fs::write(&file, "settingsSchema=1\r\nkeepMe=1\r\n").unwrap();
        let env = Env { elevated: true, admin_io: ADMIN_FAKE, admin: vec![("adminClaudeCode", true)], ..Env::demo() };
        let mut d = Draft::new(Settings::load_from(&file), env, Store::File(file.clone()));
        assert_eq!(d.get("adminClaudeCode"), "1", "its saved value is shown");
        d.set("oAlwaysAdmin", "1");
        d.set("adminUserTools", "1");
        d.set("adminShellMenu", "1");
        d.set("adminClaudeCode", "0");
        d.set("adminMcpDisk", "1");
        let mut saved = d.save().unwrap();
        saved.sort();
        assert_eq!(saved, ["adminClaudeCode", "adminMcpDisk", "adminShellMenu", "adminUserTools", "oAlwaysAdmin"]);
        assert_eq!(admin_fake::writes(), [
            ("adminShellMenu".to_string(), true), ("adminClaudeCode".to_string(), false),
            ("adminUserTools".to_string(), true), ("adminMcpDisk".to_string(), true),
        ]);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("oAlwaysAdmin=1") && !text.contains("admin"), "{text}");
        assert!(d.unapplied.is_empty());
        assert_eq!((d.get("adminUserTools"), d.get("adminShellMenu")), ("1", "1"));
        // the store refuses: said in 1.0.16's words, and the switch shows what it holds
        admin_fake::REFUSE.with(|r| *r.borrow_mut() = Some("only Sprawl running as administrator can change this".into()));
        d.set("adminUserTools", "0");
        assert_eq!(d.save().unwrap(), ["adminUserTools"]);
        assert_eq!(d.unapplied, ["clean-up commands from your own folders (as administrator) is unchanged (only Sprawl running as administrator can change this)"]);
        assert_eq!(d.get("adminUserTools"), "1");
        assert!(!d.dirty());
        admin_fake::REFUSE.with(|r| *r.borrow_mut() = None);
        let _ = admin_fake::writes();
        // a picture's Save writes nothing anywhere
        let mut d = Draft::new(Settings::default(), Env { elevated: true, admin_io: ADMIN_FAKE, ..Env::demo() }, Store::Never);
        d.set("adminShellMenu", "1");
        assert!(d.save().is_err());
        assert!(admin_fake::writes().is_empty());
        // a Save whose file write failed stops before the store, as 1.0.16's did
        let mut d = Draft::new(Settings::default(), Env { elevated: true, admin_io: ADMIN_FAKE, ..Env::demo() }, Store::File(file.clone()));
        d.writer = Some(Box::new(|_, _| Err(WriteError::Failed("Couldn't save the settings: the disk is full".into()))));
        d.set("decimal", "1");
        d.set("adminShellMenu", "0");
        assert!(d.save().is_err());
        assert!(admin_fake::writes().is_empty());
        assert!(d.dirty());
        let _ = std::fs::remove_dir_all(root);
    }

    /// "Scan with Sprawl" is not in the settings file: Save adds or removes it after the file
    /// was written, as 1.0.16's does, and the switch then shows what the registry has.
    #[test]
    fn the_explorer_switch_is_applied_after_the_file_and_never_written_into_it() {
        let (root, file, _cleanup) = scratch("explorer-switch");
        std::fs::write(&file, "settingsSchema=1\r\nkeepMe=1\r\n").unwrap();
        menu_fake::reset(false, true);
        let env = Env { menu: menu_fake::IO, ..Env::demo() };
        let mut d = Draft::new(Settings::load_from(&file), env, Store::File(file.clone()));
        assert_eq!(d.get("oExplorer"), "0");
        d.set("oExplorer", "1");
        d.set("decimal", "1");
        assert_eq!(d.save().unwrap(), ["decimal", "oExplorer"]);
        assert_eq!(menu_fake::calls(), ["set true", "installed"]);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("decimal=1") && !text.contains("Explorer"), "{text}");
        assert!(d.env.explorer && d.get("oExplorer") == "1" && !d.dirty() && d.unapplied.is_empty());
        // the switch alone: nothing is written to the file at all
        let before = std::fs::read(&file).unwrap();
        d.set("oExplorer", "0");
        assert_eq!(d.save().unwrap(), ["oExplorer"]);
        assert_eq!(menu_fake::calls(), ["set false", "installed"]);
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert!(!d.env.explorer && !d.dirty());
        // it could not be added: said in 1.0.16's words, and the switch shows it is not there
        menu_fake::works(false);
        d.set("oExplorer", "1");
        assert_eq!(d.save().unwrap(), ["oExplorer"]);
        assert_eq!(d.unapplied, [MENU_NOT_CHANGED]);
        assert_eq!(menu_fake::calls(), ["set true", "installed"]);
        assert_eq!(MENU_NOT_CHANGED, "couldn't change Explorer's menu");
        assert_eq!(d.get("oExplorer"), "0");
        assert!(!d.dirty());
        // a Save that changes nothing does not touch it
        assert_eq!(d.save().unwrap(), Vec::<&str>::new());
        assert!(menu_fake::calls().is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    /// A Save that wrote nothing (a picture's, or one whose file write failed) leaves Explorer's
    /// menu alone, as 1.0.16 stopped before it when the settings could not be saved.
    #[test]
    fn a_save_that_writes_nothing_leaves_the_explorer_menu_alone() {
        menu_fake::reset(false, true);
        let env = Env { menu: menu_fake::IO, ..Env::demo() };
        let mut d = Draft::new(Settings::default(), env.clone(), Store::Never);
        d.set("oExplorer", "1");
        assert_eq!(d.save(), Err(NEVER_SAVES.to_string()));
        assert!(d.dirty());
        let (root, file, _cleanup) = scratch("explorer-failed");
        let mut d = Draft::new(Settings::default(), env, Store::File(file));
        d.writer = Some(Box::new(|_, _| Err(WriteError::Failed("Couldn't save the settings: the disk is full".into()))));
        d.set("decimal", "1");
        d.set("oExplorer", "1");
        assert!(d.save().is_err());
        assert!(d.dirty() && d.get("oExplorer") == "1", "the draft is kept");
        assert!(menu_fake::calls().is_empty(), "the registry was not asked");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reset_stages_the_defaults_of_the_keys_it_is_given_only() {
        let mut d = draft(Store::Never);
        d.set("decimal", "1");
        d.set("tuneLaterDays", "45");
        d.set("oAlwaysAdmin", "1");
        d.set("adminHandOff", "1");
        d.set("adminUserTools", "1");
        // not elevated: a permission this build acts on keeps its value (1.0.16's `reset_draft`)
        d.reset(&["decimal", "oAlwaysAdmin", "adminHandOff", "adminUserTools"]);
        assert_eq!(d.get("adminUserTools"), "1");
        d.env.elevated = true;
        d.reset(&["decimal", "oAlwaysAdmin", "adminHandOff", "adminUserTools"]);
        assert_eq!(d.get("decimal"), "0");
        assert_eq!(d.get("tuneLaterDays"), "45", "another group is left alone");
        assert_eq!((d.get("oAlwaysAdmin"), d.get("adminUserTools")), ("0", "0"), "live settings go back to their defaults");
        // a permission whose feature returns in 2.1 keeps the value it shows, even elevated
        assert_eq!(d.get("adminHandOff"), "1");
    }

    /// The settings a window holds may have writes waiting (a menu's tick, the table's columns):
    /// the page's draft starts from the file as it is, so its Save writes only its own changes,
    /// and a Save with none writes nothing at all.
    #[test]
    fn an_empty_save_after_a_menu_change_writes_nothing() {
        let (root, file, _cleanup) = scratch("empty-save");
        std::fs::write(&file, "settingsSchema=1\r\nunits=uMB\r\n").unwrap();
        let before = std::fs::read(&file).unwrap();
        let store = Store::File(file.clone());
        // the window's copy: Options > Sizes in changed, its write still to come
        let mut window = Settings::load_from(&file);
        window.set("units", "uGB");
        window.set("nextSearchColumns", "old layout");
        let mut d = Draft::new(snapshot(&store, &window), Env::demo(), store.clone());
        assert_eq!(d.get("units"), "3", "the file's unit");
        assert_eq!(d.save().unwrap(), Vec::<&str>::new());
        assert_eq!(std::fs::read(&file).unwrap(), before, "nothing was written");
        // and a change writes that change only
        d.set("decimal", "1");
        assert_eq!(d.save().unwrap(), ["decimal"]);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("units=uMB") && text.contains("decimal=1") && !text.contains("nextSearchColumns"), "{text}");
        let _ = std::fs::remove_dir_all(root);
    }

    /// Two windows' drafts change one list: each Save keeps the other's items (the shared
    /// writer merges them), and after a Save the draft is the list as written, so its next Save
    /// does not put its own older list back.
    #[test]
    fn two_drafts_then_a_second_save_keep_both_windows_list_items() {
        let (root, file, _cleanup) = scratch("two-drafts");
        std::fs::write(&file, "settingsSchema=1\r\nscanExclude=D:\\Old\r\n").unwrap();
        let store = Store::File(file.clone());
        let open = || Draft::new(snapshot(&store, &Settings::default()), Env::demo(), store.clone());
        let (mut one, mut two) = (open(), open());
        one.set("scanExclude", "D:\\Old;D:\\One");
        two.set("scanExclude", "D:\\Old;D:\\Two");
        one.save().unwrap();
        two.save().unwrap();
        let disk = || Settings::load_from(&file).get("scanExclude").unwrap_or("").to_string();
        assert_eq!(disk(), "D:\\Old;D:\\One;D:\\Two");
        assert_eq!(two.get("scanExclude"), disk(), "the draft is the list as written");
        assert!(!two.dirty());
        // second saves of other settings leave the merged list alone
        two.set("decimal", "1");
        assert_eq!(two.save().unwrap(), ["decimal"]);
        one.set("units", "4");
        assert_eq!(one.save().unwrap(), ["units"]);
        assert_eq!(disk(), "D:\\Old;D:\\One;D:\\Two");
        let _ = std::fs::remove_dir_all(root);
    }

    /// 99 folders to skip, and two windows' drafts that each add one: the second Save, whose
    /// list merged with the first's would hold 101 (which the scans' reader refuses, so every
    /// drive would count as skipped), fails with why; the file is as the first wrote it and the
    /// draft keeps its change.
    #[test]
    fn two_drafts_adding_to_99_folders_to_skip_the_second_save_fails_and_writes_nothing() {
        let (root, file, _cleanup) = scratch("exclude-limit");
        let list: Vec<String> = (1..=99).map(|i| format!("D:\\Skip {i}")).collect();
        std::fs::write(&file, format!("settingsSchema=1\r\nscanExclude={}\r\n", list.join(";"))).unwrap();
        let store = Store::File(file.clone());
        let open = || Draft::new(snapshot(&store, &Settings::default()), Env::demo(), store.clone());
        let (mut one, mut two) = (open(), open());
        one.set("scanExclude", format!("{};D:\\One", list.join(";")));
        two.set("scanExclude", format!("{};D:\\Two", list.join(";")));
        assert!(one.invalid().is_none() && two.invalid().is_none(), "each list alone has 100");
        one.save().unwrap();
        let written = std::fs::read(&file).unwrap();
        let why = two.save().unwrap_err();
        // the check's own sentence, as it is (not after "Couldn't save the settings:")
        assert!(why.starts_with("The folders to skip, with what another Sprawl window added meanwhile, can't be used") && why.contains("at most 100"), "{why}");
        assert_eq!(std::fs::read(&file).unwrap(), written, "the file is unchanged");
        assert!(two.dirty() && two.get("scanExclude").ends_with("D:\\Two"), "the draft is kept");
        let _ = std::fs::remove_dir_all(root);
    }

    /// A Save that cannot write keeps the draft, and the same draft saves once the file can be
    /// read again.
    #[test]
    fn a_failed_write_keeps_the_draft_and_a_retry_saves_it() {
        let (root, file, _cleanup) = scratch("retry");
        std::fs::write(&file, "settingsSchema=1\r\nthis line is not a setting\r\n").unwrap();
        let store = Store::File(file.clone());
        let mut d = Draft::new(snapshot(&store, &Settings::default()), Env::demo(), store);
        d.set("decimal", "1");
        let why = d.save().unwrap_err();
        assert!(why.starts_with("Couldn't save the settings"), "{why}");
        assert!(d.dirty() && d.get("decimal") == "1", "the draft is kept");
        assert!(std::fs::read_to_string(&file).unwrap().contains("this line is not a setting"), "the file is left as it was");
        std::fs::write(&file, "settingsSchema=1\r\nkeepMe=1\r\n").unwrap();
        assert_eq!(d.save().unwrap(), ["decimal"]);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("decimal=1") && text.contains("keepMe=1"), "{text}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn saved_state_is_shown_for_the_settings_this_page_does_not_change() {
        let mut s = Settings::default();
        s.set("oAlwaysAdmin", "1");
        s.set("theme", "9");
        let mut env = Env::demo();
        env.admin = vec![("adminClaudeCode", true), ("adminShellMenu", false)];
        env.explorer = true;
        let d = Draft::new(s, env, Store::Never);
        assert_eq!((d.get("oAlwaysAdmin"), d.get("adminClaudeCode"), d.get("adminShellMenu"), d.get("oExplorer")), ("1", "1", "0", "1"));
        // a light or dark the window does not know is Like Windows, as the window reads it
        assert_eq!(d.get("theme"), "0");
        assert_eq!(saved_mode(&d.settings), 0);
        for k in ["adminHandOff", "searchColumns"] {
            assert!(not_wired(k), "{k}");
        }
        for k in ["oAlwaysAdmin", "adminShellMenu", "adminClaudeCode", "adminUserTools", "adminMcpDisk", "oExplorer", "oTreemap", "searchDrivesOn"] {
            assert!(!not_wired(k), "{k} is saved by this page");
        }
        // every setting shown fixed says when it returns
        for p in PREFS.iter().filter(|p| not_wired(p.key)) {
            assert!(not_wired_reason(p.key).contains("Sprawl 2.1"), "{}", p.key);
        }
    }

    /// The Theme page's picks are the draft's own: a pick, a preset, Paste theme and Back to
    /// Sprawl's own are edits that Save writes as the WinUI front end's `look.<option>` keys
    /// (the changed ones, and the user's own set), and Cancel throws away.
    #[test]
    fn the_theme_picks_are_draft_edits_saved_as_the_winui_keys() {
        let (root, file, _cleanup) = scratch("looks");
        std::fs::write(&file, "settingsSchema=1\r\nkeepMe=1\r\nlook.corners=pills\r\n").unwrap();
        let mut d = Draft::new(Settings::load_from(&file), Env::demo(), Store::File(file.clone()));
        assert!(!d.dirty() && !d.look_dirty());
        assert_eq!(d.picks().name("corners"), "pills");
        let surfaces = theme_options::opt("surfaces").unwrap();
        assert!(d.pick_look("surfaces", 3));
        assert!(!d.pick_look("surfaces", 3), "the same pick changes nothing");
        assert_eq!((d.picks().name("surfaces"), d.look(surfaces), d.dirty()), ("black", 3, true));
        d.set_accent_colour(0x12AB9F);
        assert_eq!(d.picks().custom_accent(), Some(0x12AB9F));
        assert!(!std::fs::read_to_string(&file).unwrap().contains("look.surfaces"), "staged, not written");
        let keys = d.save().unwrap();
        assert_eq!(keys, [LOOK_KEY]);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("look.surfaces=black") && text.contains("look.accent=#12ab9f") && text.contains("keepMe=1"), "{text}");
        assert!(!text.contains("look.strength") && !text.contains("look.risks"), "only what changed: {text}");
        let (own, mode) = read_custom(&Settings::load_from(&file)).expect("the user's own set is kept");
        assert_eq!((own.name("surfaces"), mode), ("black", 0));
        assert!(!d.dirty(), "the draft is the new baseline");
        // Cancel takes back what was picked since
        d.pick_look("surfaces", 1);
        assert!(d.dirty());
        d.cancel();
        assert_eq!((d.picks().name("surfaces"), d.dirty()), ("black", false));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn presets_paste_and_back_to_own_are_edits_and_custom_comes_back() {
        let mut d = draft(Store::Never);
        d.apply_preset(2);
        assert_eq!((d.picks().name("surfaces"), d.picks().name("accent"), d.get(MODE_KEY), d.preset()), ("black", "iris", "2", 2));
        // Custom with nothing of the user's own makes what is picked now it
        d.apply_preset(4);
        assert_eq!(d.preset(), 2, "still Midnight's picks");
        assert!(d.custom().is_some());
        // a pick is the user's own set; a preset tried and left does not lose it
        d.pick_look("folders", 2);
        assert_eq!(d.preset(), 4);
        d.apply_preset(1);
        assert_eq!((d.picks().name("surfaces"), d.preset()), ("graphite", 1));
        d.apply_preset(4);
        assert_eq!((d.picks().name("folders"), d.picks().name("surfaces"), d.get(MODE_KEY)), ("grey", "black", "2"));
        // Paste theme: what Copy theme wrote comes back whole; outside text is not a theme
        let line = d.theme_line();
        d.back_to_own();
        assert_eq!((d.picks(), d.get(MODE_KEY), d.custom()), (&Picks::default(), "0", None));
        assert!(d.paste_theme(&format!("  {line}\r\n")));
        assert_eq!((d.picks().name("folders"), d.get(MODE_KEY)), ("grey", "2"));
        let before = d.picks().clone();
        assert!(!d.paste_theme("hello world") && !d.paste_theme(&"accent=iris;".repeat(500)));
        assert_eq!(d.picks(), &before, "nothing changed");
        // Restore's Theme part: Sprawl's own, but for what returns in 2.1 (none set here)
        d.restore_theme();
        assert_eq!((d.picks(), d.get(MODE_KEY), d.custom()), (&Picks::default(), "0", None));
    }

    /// The line Copy theme writes is the WinUI front end's: the same order and names.
    #[test]
    fn copy_theme_writes_the_line_the_winui_front_end_does() {
        let mut d = draft(Store::Never);
        d.paste_theme("accent=#12ab9f;surfaces=slate;ticks=round;mode=dark");
        assert_eq!(
            d.theme_line(),
            "accent=#12ab9f;surfaces=slate;contrast=normal;folders=classic;corners=six10;motion=subtle;bars=solid;smalltext=grey12;ticks=round;text=aswritten;backdrop=solid;strength=aswindows;risks=standard;chips=rect;tabs=underline;controls=outlined;selection=fill;press=liftsink;finish=flat;density=compact;mode=dark"
        );
    }

    /// A Save that came back late (the writer was busy) makes the picks the baseline when it
    /// lands, so the page is not left dirty; what was picked since stays an edit.
    #[test]
    fn a_late_theme_save_resets_the_look_baseline() {
        for picked_since in [false, true] {
            let (root, file, _cleanup) = scratch(&format!("late-look-{picked_since}"));
            std::fs::write(&file, "settingsSchema=1\r\n").unwrap();
            let mut d = Draft::new(Settings::load_from(&file), Env::demo(), Store::File(file.clone()));
            let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
            let keep = seen.clone();
            // the writer answers that it is waiting: the file is written later
            d.writer = Some(Box::new(move |staged, attempt| {
                *keep.lock().unwrap() = Some((staged, attempt));
                Err(WriteError::Waiting("busy".into()))
            }));
            d.pick_look("surfaces", 3);
            assert!(d.save().is_err() && d.dirty());
            if picked_since {
                d.pick_look("folders", 2);
            }
            let (written, attempt) = seen.lock().unwrap().take().unwrap();
            let applied = d.late_saved(attempt, &written, false);
            assert!(applied.is_some());
            assert_eq!((d.picks().name("surfaces"), d.look_dirty()), ("black", picked_since), "late save, picked since: {picked_since}");
            assert_eq!(d.picks().name("folders"), if picked_since { "grey" } else { "classic" });
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn a_save_writes_the_keys_the_shared_code_stages() {
        let (root, file, _cleanup) = scratch("stored");
        let mut d = Draft::new(Settings::load_from(&file), Env::demo(), Store::File(file.clone()));
        d.set("searchDrivesOn", "D:\\");
        d.set("searchMaxHits", "123457");
        assert_eq!(d.save().unwrap(), ["searchDrivesOn", "searchMaxHits"]);
        let saved = Settings::load_from(&file);
        assert_eq!(saved.get("searchMaxHits"), Some("123457"), "a typed number is kept as typed");
        assert_eq!(saved.get("searchDrivesOn"), Some(r"D:\"));
        assert_eq!(saved.get("searchDrivesOff"), Some(""));
        assert_eq!(saved.bool("oSearchDrives"), Some(false));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn find_names_the_setting_and_where_it_is_and_finds_the_theme_options() {
        let hits = find("recycle bin");
        assert_eq!(hits[0].2, "recycleOwn");
        assert!(hits[0].3.contains("Cleaning > Cleanup choices"), "{}", hits[0].3);
        let hits = find("corners");
        assert_eq!((hits[0].2, Sec::ALL[hits[0].0]), ("corners", Sec::Theme));
        assert_eq!(THEME_GROUPS[hits[0].1].0, "Shape");
        assert!(find("   ").is_empty());
        assert!(find("zzzzzz").is_empty());
        // Light or dark is the setting `theme`; an option is found by its choices' words; the
        // Restore button by its name
        assert_eq!(find("light or dark")[0].2, MODE_KEY);
        assert_eq!(find("personalisation")[0].2, MODE_KEY, "its setting's help");
        assert_eq!(find("mica")[0].2, "backdrop");
        let restore = find("restore preference defaults");
        assert_eq!((restore[0].2, Sec::ALL[restore[0].0]), (RECOVERY, Sec::Data));
        // the rows a list is made into, and the Data section's buttons
        assert!(find("search columns").iter().all(|h| h.2 != "searchColumns"), "not shown in 2.0: not found");
        assert_eq!(find("open local data")[0].2, OPEN_LOCAL);
        assert_eq!(find("open roaming")[0].2, OPEN_ROAMING);
        // every setting a hit can name is on a page
        for q in ["a", "e", "size", "ai", "days", "dark", "recovery", "open", "column"] {
            for (s, g, key, _) in find(q) {
                assert_eq!(place(key), Some((s, g)), "{key}");
            }
        }
    }

    #[test]
    fn every_setting_has_a_page_and_a_group_to_show_in() {
        for p in PREFS.iter().filter(|p| p.sec != Sec::Theme) {
            assert_eq!(place(p.key).map(|(s, _)| Sec::ALL[s]), Some(p.sec), "{}", p.key);
        }
    }
}
