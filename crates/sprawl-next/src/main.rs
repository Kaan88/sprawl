//! Sprawl on the mdshared-ui toolkit: the port's front end (docs/plans/plan-port-mdshared.md).
//! The window is built round the pages: the title row, the menu bar with every command of the
//! WinUI front end, the three header cards with the drive picker and Scan, the tab row with the
//! filter box, the footer and the row menu. Every page is built: Search, Tree View, File View,
//! the Advisor and Cleaners. The opening tab and the destination after a scan are chosen in
//! Settings.
//! With no folder it opens on the tab chosen in Settings (Tree View shows the Welcome workspace).
//! Folders are scanned, several together in one tree, and open Tree View. With --query,
//! --seconds or --time-first-paint the folders are Search's places instead, read and not scanned.
//!
//! ```text
//! sprawl      [<folder>...]                    open the window and scan the folders (together)
//! sprawl      --query <text> [<folder>...]     open Search, with the folders as places
//! sprawl      --time-first-paint [<folder>...] prints the time from the process's creation to
//!                                              the first frame on screen, and exits
//! sprawl      --screenshot <out.png> [<folder>...] [--query <text>] [--dark | --light]
//!             [--scale <n>] [--size <w>x<h>] [--tab <n>] [--menu <title>[:<downs>]] [--search-map]
//!             [--by-pointer] [--columns-menu] [--hide <column>] [--scan <folder>]
//!             [--filter <text>] [--no-header] [--drive-list] [--row-menu <row>]
//!             [--welcome-fixture]              (sample drive and recent-folder cards)
//!             [--pick <row>] [--focus filter]
//!             [--help-list] [--suggest] [--chip-menu <n>] [--saved-menu] [--scope-menu]
//!             [--scope-drives <roots>] [--reading-dates]
//!             [--recent <a|b>] [--pinned <a|b>]   (Search: the help list, the suggestions,
//!                                              a chip's menu, the saved searches' menu, the
//!                                              "Search in" menu, and the history they show)
//!             [--about | --shortcuts | --coverage] [--settings <section> [--group <n>] [--find <text>]]
//!             [--look <copied theme>]          (applies its appearance to the offscreen run)
//!             [--put-back ask|refused|result|long]  (Settings > Cleaning's registry Put back)
//!             [--cleaners <step>...]           (with --tab 3: see CleanersPage::picture_steps)
//!             [--advisor <step>...]            (with --tab 2: see AdvisorPage::picture_steps)
//!                                              draws the window into a picture, with no window
//! sprawl      --seconds <n>                    closes itself after n seconds (a smoke run,
//!                                              which writes no settings)
//! ```
//!
//! `MDSHARED_BACKGROUND=1` keeps the window behind the others and never gives it the keyboard,
//! for runs nobody watches. Search can read saved scans when there is no scan on screen.
//! For Search pictures, positional folders remain explicit fixture places.
//!
//! The model is plain state ([`page::Page`]); `draw` paints from it and `event` changes it, as
//! the toolkit's docs/PORTING.md asks. Workers (a scan, reading a place, one search, the filter,
//! the drives, the settings writer, a CSV export, a dialog) reach the loop only through the host's
//! proxy. The drive picker fills after the first frame. Welcome facts and requested scans
//! are read on workers so the window can draw while those reads run.
//!
//! What it writes: settings of its own in Sprawl's settings file (the window's place
//! `nextWindow`, the columns of Search, Tree View and File View `nextSearchColumns`,
//! `nextTreeColumns`, `nextFileColumns`) and the two switches it
//! shares with the WinUI front end (`oHeader`, `oAuto`), through Sprawl's own settings code,
//! which keeps every other line; a CSV export when asked; and, on its Save, the Settings page's
//! keys, through the page's draft's store. A `--screenshot`, `--time-first-paint` or `--seconds`
//! run writes no settings (pictures of Settings use the store that never writes), and a
//! `--screenshot` or `--seconds` with no value is refused rather than opening a window that would.
//!
//! What deletes: the clean-up the Advisor and Cleaners share (`clean_flow`), started by the
//! review sheet's red button after 1.0.16's gates; the manual Delete of rows of the scan on
//! screen (`deleting`, 1.0.16's checks through `sprawl_shell::manual_delete`); and the
//! Advisor's Uncompress and the result's Put back, which undo a compress or a registry part;
//! each after its own question. A clean-up that runs keeps the window awake, brings the scan up
//! to date when it ends, and a close is asked about first (stopped after the item in hand, then
//! the window closes). Updates (`updates`, `update_steps`) replace the program's own files, as
//! 1.0.16's did.
//!
//! Advisor and Cleaners AI are pending for 2.1.

#![cfg_attr(not(test), windows_subsystem = "windows")]

#[cfg(test)]
pub(crate) enum TestCleanup { Dir(std::path::PathBuf), Owned(sprawl_core::local::OwnedDir) }

#[cfg(test)]
impl TestCleanup {
    pub(crate) fn isolate(path: &mut std::path::PathBuf) -> Self {
        let name = path.file_name().expect("fixture name").to_os_string();
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-test").unwrap();
        *path = owned.path().join(name);
        Self::Owned(owned)
    }
}

#[cfg(test)]
impl Drop for TestCleanup {
    fn drop(&mut self) {
        match self {
            Self::Owned(owned) => { let _ = owned.path(); }
            Self::Dir(path) => { let _ = std::fs::remove_dir_all(path); }
        }
    }
}

#[cfg(test)]
mod wording_tests;
mod activity;
#[cfg(test)]
mod activity_tests;
mod advisor_draw;
mod ask_ai;
mod ask_ai_draw;
mod ai_proposals;
mod advisor_more_draw;
mod advisor_remembered_draw;
mod advisor_page;
mod advisor_uninstall;
mod alert;
mod alert_notice;
mod alert_task;
mod clean_flow;
mod cleaners_draw;
mod cleaners_page;
mod community_downloads;
mod clock;
mod delete_draw;
mod delete_host;
mod search_delete;
mod deleting;
pub(crate) mod file_view;
pub(crate) mod find;
mod flow_draw;
pub(crate) mod header;
mod kit;
mod help;
pub(crate) mod listing;
pub(crate) mod look;
mod theme_style;
mod map;
mod map_draw;
mod map_bench;
mod map_host;
mod map_shot;
mod mcp_setup;
mod mcp_bridge;
mod update_bar;
mod update_steps;
mod updates;
#[cfg(test)]
mod updates_tests;
#[cfg(test)]
mod update_steps_tests;
pub(crate) mod menus;
mod mutation_reread;
mod overwriting;
pub(crate) mod page;
mod question;
mod row_action;
mod search_explorer;
mod search_rename;
pub(crate) mod rowmenu;
pub(crate) mod search_ui;
mod table_keys;
pub(crate) mod tabs;
pub(crate) mod tree_view;
pub(crate) mod views_body;
// The Settings page's model and forms have items only its tests and the hosting's later
// steps use.
#[allow(dead_code)]
pub(crate) mod settings_data;
mod settings_host;
mod settings_ai;
mod settings_ai_data;
mod setup;
#[allow(dead_code)]
pub(crate) mod settings_page;
#[allow(dead_code)]
pub(crate) mod settings_rows;
#[allow(dead_code)]
pub(crate) mod settings_theme;
mod welcome;
mod winicon;
mod wiping;

use std::path::{Path, PathBuf};
use sprawl_shell::search_logic::{MAX_EXPLORE_PICKS, MAX_OPEN};
use search_explorer::explore_rows_with;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use mdshared_ui::chrome::{self, WinButton};
use mdshared_ui::cursor::Cursor;
use mdshared_ui::dropdown::Outcome as Pick;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use mdshared_ui::host::{self, App, Button, Config, Cx, Event, Presented, Proxy};
use mdshared_ui::keys::{KeyName, Mods};
use mdshared_ui::menu::Menu;
use mdshared_ui::menu_strip;
use mdshared_ui::rows::Nav;
use mdshared_ui::scroll::BarPointer;
use mdshared_ui::table::{self, ColumnChoice, HeaderHit, HeaderRelease};
use mdshared_ui::textfield::FieldOutcome;
use mdshared_ui::viewport::Viewport;
use mdshared_ui::window_state::Saver;
use mdshared_ui::{platform, press, segments, submenu, window};
use sprawl_core::{Progress, Tree, ROOT};
use sprawl_shell::commands_logic::{self, requested_scan};
use sprawl_shell::drives::{self, Drive};
use sprawl_shell::format::{stamp, user_dir};
use sprawl_shell::history_logic::ScanSnapshot;
use sprawl_shell::settings::{HistoryChoice, Settings};
use sprawl_shell::shellmenu::{self, Shown};
use sprawl_shell::tables_logic::{filter_step, FilterStep};

use find::{Hits, Pending, Place};
use sprawl_shell::{search_places, search_query, search_reads};
use header::{Job, Scanned};
use menus::Cmd;
use page::{caption, Focus, Hover, Page, View};
use row_action::{RowPath, RowUse, with_verified};
use rowmenu::{RowCmd, RowMenu, Surface, Target};
use tabs::{Done, Frame, Picture, Took, ViewCmd};

/// The settings key of the window's place, as the toolkit's `window_state` writes it. A key
/// of this front end's own: the WinUI front end's `window` holds another form.
const PLACE_KEY: &str = "nextWindow";
/// How long the tab row's line slides, with room to spare (the toolkit's move is 167 ms).
/// How long the filter box waits after a keystroke before it filters.
const FILTER_WAIT: Duration = Duration::from_millis(250);
/// The Windows menu's switch as administrator, and its name (the WinUI front end's admin.rs).
const SHELL_MENU_KEY: &str = "adminShellMenu";
const SHELL_MENU_WHAT: &str = "The Windows menu";
/// The footer's tip after a folder walk, the WinUI front end's.
const ADMIN_TIP: &str = "Tip: Options > Restart as Administrator reads the MFT directly, which is much faster on big drives.";

/// Only one of Sprawl's file or folder pickers can be open at a time ([`DialogTurn`]).
static DIALOG: AtomicBool = AtomicBool::new(false);

/// The turn to open a dialog: taken while none is open (this window's own, or one of the
/// toolkit's), given back when dropped.
struct DialogTurn;

impl DialogTurn {
    fn take() -> Option<DialogTurn> {
        if platform::dialog_open() || DIALOG.swap(true, Ordering::SeqCst) {
            return None;
        }
        Some(DialogTurn)
    }
}

impl Drop for DialogTurn {
    fn drop(&mut self) {
        DIALOG.store(false, Ordering::SeqCst);
    }
}

/// The window owns the turn until it consumes the worker's reply.
struct PendingPicker {
    _turn: DialogTurn,
    close: Option<PickerClose>,
}

/// Preserve the strongest close request if several arrive while a picker is pending.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum PickerClose {
    Request,
    Quit,
    Exit,
}

pub(crate) enum PickerAnswer {
    Uninstaller(u64, Result<Option<PathBuf>, String>),
    Source(u64, Result<Option<Source>, String>),
}

struct ScanAnswer {
    root: Option<String>,
    volume: Option<drives::VolumeStamp>,
    combined_volumes: Vec<drives::VolumeStamp>,
    confirmed: std::collections::BTreeMap<String, Instant>,
    observed: Instant,
    result: std::io::Result<Tree>,
}

enum SearchEffect {
    Title(String),
    MeasureSpace(PathBuf, u64),
    DiscoverDrives,
    LoadWelcome(Instant, drives::DriveInventory),
    ConfirmScanVolume(u64, String),
    StartScan(Source),
    /// The scan's generation, and what to save of it.
    SaveSnapshot(u64, ScanSnapshot),
    Mode(usize),
}

/// One search for the worker, bound to its place snapshot and cancellation flag.
struct SearchJob {
    places: Vec<Arc<Place>>,
    text: String,
    dates: sprawl_core::query::ReadDates,
    sort: (find::By, bool),
    gen: u64,
    /// The page's places' generation the places are of.
    place_gen: u64,
    cancel: Arc<AtomicBool>,
}

/// Where a worker posts a message for the window's thread: the host's proxy, or in a test a
/// channel the test reads.
#[derive(Clone)]
enum Poster {
    Host(Proxy<Msg>),
    #[cfg(test)]
    Test(std::sync::mpsc::Sender<Msg>),
}

impl Poster {
    fn send(&self, m: Msg) {
        match self {
            Poster::Host(proxy) => {
                proxy.send(m);
            }
            #[cfg(test)]
            Poster::Test(tx) => {
                let _ = tx.send(m);
            }
        }
    }
}

/// What a worker thread tells the loop.
pub(crate) enum Msg {
    /// The system's light or dark setting may have changed (the settings portal on Linux).
    Theme,
    /// The MCP worker queued a filter for the scan displayed on the map.
    McpFilters,
    /// A place is being read: its name meanwhile.
    Reading(String),
    /// A place was read, or could not be: its name while reading, and the result.
    Place(String, Result<Place, String>),
    /// Every startup place has sent its result. Rename history can now be retired.
    StartupPlacesFinished,
    /// A search's answer.
    Hits(Hits),
    /// The worker exited, possibly with a search still awaiting its answer.
    SearchWorkerExited(u64),
    /// The view on screen read as a place for Search (its names, sizes and times): the reading
    /// numbered `.0`.
    ScanPlace(u64, Place),
    /// A folder picked in Windows' dialog for the Where chip's "Inside a folder...".
    Folder(Option<PathBuf>),
    /// The drives, and the free space of the first one's volume.
    Drives(Instant, drives::DriveInventory, DriveSpace),
    Welcome(Instant, welcome::Welcome),
    /// "Keep a history of searches" was written into the settings file (by the menu, a Settings
    /// Save, a Save at the close prompt), whenever that was: what the file now says, or why the
    /// menu's write failed.
    HistoryLanded(Result<HistoryWrite, String>),
    HistoryRecovered(Result<(), String>),
    WipeRecovered(sprawl_shell::wiping_logic::WipeLeftovers),
    SettingsSaveFailed(settings_data::SaveAttempt, String),
    SettingsSavedLate(settings_data::SaveAttempt, Settings, Option<u64>),
    SetupChoices(u64, setup::ProfileChoices),
    AlertStatus(u64, &'static str),
    SettingsCommunityChoice(u64, Option<bool>),
    SearchScopeLanded(u64, Result<ScopeWrite, String>),
    SavedScanList(u64, Vec<sprawl_advisor::history::Entry>),
    /// Scan number `gen` reports on this progress from now on: one made with the folders it
    /// skips, read on its worker.
    Skipping(u64, Arc<Progress>, Vec<PathBuf>),
    CsvSaved(u64, SystemTime),
    /// Scan number `gen` ended: its tree, or why there is none.
    Scanned(u64, ScanAnswer),
    ScanVolumeConfirmed(u64, Instant, Option<drives::VolumeStamp>),
    /// The filter box's view of the scan: its pattern, the tree it was made from, the result.
    Filtered(String, Arc<Tree>, Tree),
    /// A file or folder picker and its native modal loop have finished.
    PickerDone(PickerAnswer),
    /// A worker's status line or refusal (such as a CSV export's result).
    Said(Result<String, String>),
    /// The free space of the volume `subject` is on, read on a worker for the header's request
    /// number `asked`: (total, free) bytes.
    Space(PathBuf, u64, Option<(u64, u64)>),
    /// "Scan here", scan request `ask`: the folder of the row it was asked on, worked out on a
    /// worker; an error when it changed or is gone.
    ScanHere(u64, Result<RowPath, String>),
    /// A worker finished the scan the views show (nothing to carry: the views take it from
    /// their cache when they are drawn).
    Prepared,
    HistoryReady,
    /// Settings' History on disk worker is done (a count, or a clear and the count after it).
    HistoryDisk,
    SettingsAi,
    /// The folder watcher saw changes (sent once until they are taken: [`Next::drain_changes`]).
    Changed,
    /// What the History writer said, and the generation of the scan it saved.
    SnapshotWarning(u64, String),
    /// A look for a newer release answered.
    Update(updates::Answer),
}

/// The search worker's next job: it waits for one, and of those that came meanwhile takes only
/// the newest; `Some` unless that one was cancelled already. Err when the window is gone.
fn next_job(rx: &std::sync::mpsc::Receiver<SearchJob>) -> Result<Option<SearchJob>, std::sync::mpsc::RecvError> {
    let mut job = rx.recv()?;
    while let Ok(newer) = rx.try_recv() {
        job = newer;
    }
    Ok((!job.cancel.load(Ordering::Relaxed)).then_some(job))
}

fn discover_search_drives() -> (drives::DriveInventory, DriveSpace) {
    let list = drives::inventory();
    let space = list.drives.first().and_then(|d| sprawl_shell::welcome::drive_space(d, drives::disk_space).map(|space| (d.root.clone(), space)));
    (list, space)
}

/// The search worker: it takes each newest job ([`next_job`]) and gives `answer` the answers of
/// those not cancelled on the way, until the window is gone.
fn search_worker(rx: std::sync::mpsc::Receiver<SearchJob>, run: impl Fn(&SearchJob) -> Option<Hits>, answer: impl Fn(Hits)) {
    while let Ok(next) = next_job(&rx) {
        if let Some(hits) = next.as_ref().and_then(&run) {
            answer(hits);
        }
    }
}

struct SearchWorkerExit {
    worker: u64,
    post: Poster,
}

impl Drop for SearchWorkerExit {
    fn drop(&mut self) {
        self.post.send(Msg::SearchWorkerExited(self.worker));
    }
}

/// One search, as the worker runs it: the answer, stamped with the places' generation it was
/// searched in; None when a newer search began on the way.
fn run_job(job: &SearchJob) -> Option<Hits> {
    let hits = find::search(&job.places, &job.text, job.dates, job.sort, job.gen, &*job.cancel)?;
    Some(Hits { place_gen: job.place_gen, ..hits })
}

/// What a chosen row of the row menu comes to ([`Next::resolve_row`]): what is done outside the
/// window, with the paths it is done on.
#[derive(Debug, PartialEq)]
enum RowRun {
    /// Nothing (what the footer says, if anything, is said already).
    Nothing,
    /// Search's Open: each result opened.
    Open(Vec<RowPath>),
    /// A view's Open: its row opened.
    OpenOne(RowPath),
    Explore(Vec<RowPath>),
    ScanHere(RowPath),
    CommandPrompt(RowPath),
    Copy(Vec<PathBuf>),
    /// A command of a view's body, on tab `.0`.
    View(usize, ViewCmd),
    Windows { path: RowPath, on_scan: bool, picked: usize },
    MapHere(usize),
    RevealTree(usize),
}

/// What the window does after a key on the Search page.
#[derive(Debug, PartialEq, Eq)]
enum KeyAct {
    /// Not the page's key.
    Unused,
    Done,
    /// The row menu.
    Menu,
    /// Open the results.
    Open,
    /// Copy the results as files.
    CopyFiles,
    /// Rename one Search result.
    Rename,
    /// Reveal the focused result in Tree View or Explorer.
    Reveal,
}

/// What a secondary press on a Search result opens ([`Next::search_menu`]).
#[derive(Debug, PartialEq)]
enum SearchMenu {
    /// Explorer's own menu for the result's path, with the count of results picked.
    Windows(Target),
    /// The row menu, on these results.
    Rows(Target),
}

/// What a scan reads.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Source {
    Folder(PathBuf),
    Welcome(sprawl_shell::welcome::ScanTarget),
    Folders(Vec<PathBuf>),
    RowFolder(RowPath),
    Csv(PathBuf),
}

impl Source {
    fn from_picks(mut paths: Vec<PathBuf>) -> Option<Self> {
        match paths.len() {
            0 => None,
            1 => paths.pop().map(Self::Folder),
            _ => Some(Self::Folders(paths)),
        }
    }
}

/// What Restart as Administrator asks of the system, behind a seam so that no test starts a
/// process or shows the UAC prompt: whether Sprawl is elevated, whether this copy may be started
/// elevated, and the launch (`runas` with these arguments, owned by this window; true when it
/// started).
#[derive(Clone, Copy)]
pub(crate) struct ElevateIo {
    pub is_elevated: fn() -> bool,
    pub may_elevate: fn() -> bool,
    pub launch: fn(isize, &str) -> bool,
}

fn not_elevated() -> bool {
    false
}

fn launches_nothing(_: isize, _: &str) -> bool {
    false
}

impl ElevateIo {
    const SYSTEM: ElevateIo = ElevateIo { is_elevated: sprawl_core::is_elevated, may_elevate: sprawl_shell::elevate::may_elevate, launch: sprawl_shell::elevate::restart_elevated };
    /// Not elevated, may not elevate, starts nothing.
    const NONE: ElevateIo = ElevateIo { is_elevated: not_elevated, may_elevate: not_elevated, launch: launches_nothing };
}

/// The start-up moments `--time-first-paint` prints, each when it happened.
#[derive(Default)]
struct Marks {
    main: Option<Instant>,
    window: Option<Instant>,
    drawn: Option<Instant>,
    presented_hidden: Option<Instant>,
    /// The steps between `main` and the window, and inside the window's start, in order.
    steps: Vec<(&'static str, Instant)>,
}

impl Marks {
    fn step(&mut self, what: &'static str) {
        self.steps.push((what, Instant::now()));
    }
}

struct Next {
    page: Page,
    /// The Cleaners tab was told a manual Delete runs (`delete_host::delete_settle`).
    delete_file_op: bool,
    proxy: Option<Proxy<Msg>>,
    /// The settings file being read, on a thread started first thing in `main` so the read
    /// runs beside the making of the window; taken when the window exists.
    settings: Option<std::thread::JoinHandle<Settings>>,
    /// Loads the program folders the Advisor's compression rule reads
    /// (`sprawl_advisor::program_folders::load`; a test's recorder in tests).
    program_folders: fn(&str),
    query_given: bool,
    /// The folders given on the command line, read once the window exists.
    folders: Vec<PathBuf>,
    /// The newest search asked for, and its cancel flag.
    gen: u64,
    cancel: Arc<AtomicBool>,
    /// A key changed the box and its search waits for typing to pause (the "search" timer); a
    /// search run meanwhile takes its place.
    typing: bool,
    /// Where a worker posts to the window's thread (made at start; a test's channel in a test).
    post: Option<Poster>,
    /// The view on screen is being read as Search's "this scan": what the places hold of the
    /// scan is the old view's, so nothing is searched until the reading comes.
    scan_pending: bool,
    scope_saving: bool,
    scope_attempt: u64,
    scope_applied: Option<u64>,
    search_reads_due: Option<Instant>,
    saved_scan_request: u64,
    saved_live_roots: Vec<String>,
    bar: BarPointer,
    /// A left press on the table's header is held: the moves and the release are the table's.
    header_down: bool,
    /// The window's place, saved once it has been still for a moment.
    place: Saver,
    /// Whether this run may write settings: not a timing run (`--time-first-paint`, `--seconds`).
    saves: bool,
    /// Whether this run may read the user's own files (the folders Settings > Scanning skips,
    /// in `settings.ini`): not a timing run, whose policy is sealed (`run_policy`).
    profile: bool,
    /// The live pipe in an interactive window.
    mcp: Option<mcp_bridge::Bridge>,
    /// The one filter worker owns its input until it replies. The field holds the latest request.
    filter_job: Option<(String, Arc<Tree>)>,
    /// When the tab was last changed: the line under the tabs slides for a moment after.
    theme_anim: mdshared_ui::anim::Animator,
    theme_redraw: theme_style::MotionRedraw,
    last_tab: LastTab,
    pending_tree_reveal: Option<(Arc<Tree>, usize)>,
    pending_map_reveal: Option<(Instant, rowmenu::MapTile)>,
    map_press_due: Option<Instant>,
    /// The caret's blink time, read from the system at start.
    blink: Option<Duration>,
    /// Where the pointer was last, for the wheel and the menus.
    pointer: (f32, f32),
    /// The modifiers held now (Shift+right-click, Shift for Explorer's extended verbs).
    mods: Mods,
    /// `--time-first-paint`: print the first frame's time and close.
    time: bool,
    marks: Marks,
    /// `--seconds N`: when the window closes itself.
    seconds: Option<u64>,
    /// While a menu is open: the page's stamp (`Page::under_stamp`) when the menus took their
    /// blurred copy of it, and whether a frame wide enough for a new copy was asked for.
    under: Option<u64>,
    under_asked: bool,
    /// The drives have been asked for (once the first frame is on screen).
    drives_asked: bool,
    /// Help > Check for Updates and the automatic look: its worker's state and what is offered.
    updater: updates::Updater,
    /// Settings' registry backups read again after a Put back restored (1.0.16 reads them
    /// again): `regclean::backups`, a test's stand-in in a test.
    read_backups: fn() -> Vec<sprawl_advisor::regclean::BackupInfo>,
    drive_request_pending: bool,
    local_inventory: drives::LocalVolumes,
    /// Only a complete inventory makes an unlisted letter unavailable at this time.
    inventory_at: Option<Instant>,
    /// A completed scan can update its own letter without establishing anything about the rest.
    volume_observations: std::collections::BTreeMap<String, Instant>,
    awaiting_scan_volume: Option<(ScanAnswer, drives::VolumeStamp)>,
    #[cfg(test)]
    saved_fixture: Option<PathBuf>,
    #[cfg(test)]
    drive_fixtures: std::collections::HashMap<String, PathBuf>,
    /// The Settings page while it is open (built when opened, dropped when left), the title the
    /// window had, and the light or dark pick in force (an index of `THEME_CHOICES`).
    settings_open: Option<Box<settings_page::SettingsPage>>,
    setup_offered: bool,
    setup_offer: Option<setup::Offer>,
    setup_wizard: Option<Box<setup::Wizard>>,
    setup_read_id: u64,
    setup_close_requested: bool,
    setup_close_warning: Option<String>,
    settings_alert_read_id: u64,
    /// Identifies the open draft when background work returns to Settings.
    settings_page_id: u64,
    picker: Option<PendingPicker>,
    /// What the Theme page asks of the system: the text clipboard and the Windows colour dialog.
    theme_io: settings_host::ThemeIo,
    ai_io: Option<settings_ai::Io>,
    /// Restart as Administrator's questions to the system and its launch: the system's only in the
    /// window `main` makes for a real run; every other `Next` (tests, pictures, timed runs) has
    /// the one that starts nothing.
    elevate: ElevateIo,
    /// The administrator permissions' store, which Settings' Save writes: likewise.
    admin_io: settings_data::AdminIo,
    /// A restart as administrator from the Advisor (`--advisor`): the ticks it carried over
    /// (`--tick`) and how many it could not (`--ticks-left`).
    advisor_restart: Option<(std::collections::HashSet<String>, usize)>,
    /// "Scan with Sprawl" in Explorer: the registry's only in the window `main` makes; every
    /// other `Next` (tests, pictures) has the one that touches nothing.
    explorer_menu: settings_data::MenuIo,
    explorer_menu_migration_pending: bool,
    explorer_menu_pending: bool,
    explorer_menu_retry_armed: bool,
    alert_task: alert_task::Task,
    title_before: Option<String>,
    mode: usize,
    /// The newest scan started, and the one asked for while another was stopping.
    scan_gen: u64,
    scan_skips: Vec<PathBuf>,
    csv_saved: Option<SystemTime>,
    /// The newest reading of the scan on screen as a place for Search: an older one that comes
    /// late is dropped.
    place_seq: u64,
    /// Where the saved and recent searches are written.
    history_store: search_ui::HistoryStore,
    place_latest: Arc<std::sync::atomic::AtomicU64>,
    /// Where searches are sent: the search worker's queue (made when first needed; a test puts
    /// its own here and runs the jobs itself).
    search_tx: Option<std::sync::mpsc::Sender<SearchJob>>,
    search_worker_id: u64,
    search_sent: Option<u64>,
    pending: Option<Source>,
    /// The newest scan request ([`ask_scan`](Self::ask_scan)): an answer worked out on a worker
    /// for an older one (a folder looked up, a dialog) starts nothing.
    scan_ask: u64,
    /// The status line of the last scan that came on screen ("Scan complete in ..."), said again
    /// when its whole is shown again after a filter.
    scan_line: Option<String>,
    /// The CSV export being written, if one is: one at a time, and waited for at close.
    export: Option<std::thread::JoinHandle<()>>,
    /// The History saves still running: the close waits for them a while.
    snapshot_saves: Vec<std::thread::JoinHandle<()>>,
    /// How long the close waits for them.
    snapshot_wait: Duration,
    /// The Clear History workers of Settings pages since left: the close waits for them too.
    history_clears: Vec<std::thread::JoinHandle<()>>,
    /// How long the close waits for them, after the saves' wait: a deadline of its own.
    clear_wait: Duration,
    /// What Settings' History on disk worker calls when it is done (the window's proxy).
    history_disk_wake: Option<Arc<dyn Fn() + Send + Sync>>,
    /// The thread that writes the settings, once one was written.
    writer: Option<SettingsWriter>,
    settings_applied: std::collections::HashMap<&'static str, u64>,
    /// When the map last moved on (its animation's clock).
    map_dt: Instant,
    /// The map's composition layer was asked for (once).
    map_layer_tried: bool,
    /// `--map-times`: the map's measuring run.
    bench: Option<Box<map_bench::Bench>>,
    /// Worker wakes deliver results promptly, with their redraws paced separately.
    prepared_draw_at: Instant,
    progress_timer_armed: bool,
    /// The folder watcher behind Live Change Pulses: the folder, the scan it was started for, and
    /// the watcher. It only reads, and ends with the window (or when the scan is replaced).
    watching: Option<(PathBuf, u64, sprawl_shell::watch::Watcher)>,
    /// How many changes it has seen since the scan, whether a [`Msg::Changed`] is on its way
    /// (the watcher wakes the window once per batch), and when the changes were last taken.
    changes: u64,
    changes_asked: Arc<AtomicBool>,
    changes_at: Option<Instant>,
    /// The folder and scan a watcher could not be started for: not tried again until either
    /// changes (a folder that cannot be opened stays so, and trying costs the window each frame).
    watch_failed: Option<(PathBuf, u64)>,
    /// What Sprawl itself is deleting: not a change from outside.
    own_deletes: sprawl_shell::watch::Own,
    /// The Search sort asked for last (the search's number): a sort runs as a search here.
    sort_gen: Option<u64>,
}

/// What the open activity list did with an event.
#[derive(Debug, PartialEq)]
enum ActivityOut {
    Unused,
    Used,
    /// A press away from the list: it closed, and the press goes no further (the window forgets
    /// the click, as it does for its menus).
    Swallowed,
    Go(usize),
}

/// The least time between two takings of the folder watcher's changes (the map pulses once for
/// each file or folder changed, however often it changed meanwhile).
const CHANGES_EVERY: Duration = Duration::from_millis(100);

/// When the changes are taken again: after a pause if the last taking hit its cap (more may
/// wait), never otherwise (the next batch's wake asks).
fn changes_rearm(more: bool, now: Instant) -> Option<Instant> {
    more.then(|| now + CHANGES_EVERY)
}

/// A request to the settings writer.
enum SettingsJob {
    Set(&'static str, String),
    SaveTab,
    /// Answer on this once everything asked for before is written: whether it all was (the
    /// failures since the preceding flush).
    Flush(Answer),
    /// A write of its own (the Settings page's Save), run in its turn: everything asked for
    /// before it is written first, and nothing asked for after it is written before it. It
    /// answers its asker itself.
    Write(Box<dyn FnOnce() -> Option<String> + Send>),
    /// The menu's own history write and its clear, run together in order.
    SetHistory(HistoryChoice, u64, Option<PathBuf>, Option<Poster>),
    SetSearchScope(ScopeEdit, Poster),
}

struct ScopeEdit {
    attempt: u64,
    root: String,
    on: bool,
    fixed: Vec<String>,
}

#[derive(Debug)]
pub(crate) struct ScopeWrite {
    revision: u64,
    lists: (String, String),
}

/// A saved setting and the result of clearing recent searches on its writer thread.
pub(crate) struct HistoryWrite {
    keep: bool,
    cleared: Option<Result<Option<search_query::History>, String>>,
    sequence: Option<u64>,
}

impl HistoryWrite {
    fn landed(keep: bool, path: Option<&Path>) -> Self {
        let cleared = path.filter(|_| !keep).map(search_ui::clear_history_if_off);
        let keep = keep || matches!(cleared, Some(Ok(None)));
        Self { keep, cleared, sequence: None }
    }

    fn from_write(written: &Settings, requested_keep: bool, path: Option<&Path>, sequence: u64) -> Self {
        let keep = sprawl_shell::search_logic::search_keeps_history(written);
        // Only an opt-out requests a clear. An opt-in refused by the settings write reports
        // the stored value, including when both choices had the same timestamp.
        let path = path.filter(|_| !requested_keep);
        let mut landed = Self::landed(keep, path);
        landed.sequence = Some(sequence);
        landed
    }

    fn error(&self) -> Option<String> {
        self.cleared.as_ref().and_then(|result| result.as_ref().err()).cloned()
    }
}

/// How the settings writer writes a batch of keys.
type SaveBatch = dyn FnMut(&[(&'static str, String)], Option<HistoryChoice>) -> Result<Settings, String>;

/// An unsaved tab choice, shared with the writer. A write in flight can only acknowledge the
/// revision it started with, because the user may have switched tabs while the file was locked.
#[derive(Clone, Default)]
struct LastTab(Arc<std::sync::Mutex<TabRevision>>);

#[derive(Clone, Copy, Default)]
struct TabRevision {
    number: u64,
    id: Option<&'static str>,
}

impl LastTab {
    fn remember(&self, tab: &'static str) {
        let mut pending = self.0.lock().unwrap();
        *pending = TabRevision { number: pending.number + 1, id: Some(tab) };
    }

    fn pending(&self) -> bool {
        self.0.lock().unwrap().id.is_some()
    }

    fn save<T, E>(&self, write: impl FnOnce(Option<&'static str>) -> Result<T, E>) -> Result<T, E> {
        let revision = *self.0.lock().unwrap();
        let result = write(revision.id);
        if result.is_ok() && revision.id.is_some() {
            let mut pending = self.0.lock().unwrap();
            if pending.number == revision.number {
                pending.id = None;
            }
        }
        result
    }
}

type TabTracker = std::sync::OnceLock<LastTab>;

fn save_with_tab<T, E>(tracker: &TabTracker, write: impl FnOnce(Option<&'static str>) -> Result<T, E>) -> Result<T, E> {
    match tracker.get() {
        Some(tab) => tab.save(write),
        None => write(None),
    }
}

/// Writes the accumulated settings. A close may also ask for the tab on its own.
fn write_batch(save: &mut SaveBatch, report: &dyn Fn(String), tracker: &TabTracker, batch: &mut Vec<(&'static str, String)>, failed: &mut Vec<String>, save_tab: bool) {
    if !batch.is_empty() || save_tab {
        let result = save_with_tab(tracker, |tab| {
            if let Some(tab) = tab {
                batch.push(("lastTab", tab.to_owned()));
            }
            if batch.is_empty() { Ok(()) } else { save(batch, None).map(|_| ()) }
        });
        if let Err(why) = result {
            report(why.clone());
            failed.push(why);
        }
        batch.clear();
    }
}

/// Where a flush of the settings writer is answered.
type DriveSpace = Option<(String, (u64, u64))>;

type Answer = std::sync::mpsc::Sender<Result<(), String>>;

/// The one thread that writes this window's settings, in the order they were asked for. What
/// has queued up while it wrote is written together, a key's newest value winning, through
/// `save`; what `save` says went wrong goes to `report` (the footer), and to the next flush.
/// The Settings page's Save is written by it too ([`write_now`](Self::write_now)), in its turn.
#[derive(Clone)]
struct SettingsWriter {
    scope_revision: Arc<std::sync::atomic::AtomicU64>,
    tracker: Arc<TabTracker>,
    tx: std::sync::mpsc::Sender<SettingsJob>,
}

impl SettingsWriter {
    fn spawn(save: impl FnMut(&[(&'static str, String)], Option<HistoryChoice>) -> Result<Settings, String> + Send + 'static, report: impl Fn(String) + Send + 'static) -> SettingsWriter {
        #[cfg(not(test))]
        let scope = |edit: ScopeEdit| Settings::edit_search_drive(&edit.root, edit.on, &edit.fixed).map_err(|e| e.to_string());
        #[cfg(test)]
        let scope = |_: ScopeEdit| Err("settings tests must install a fixture scope writer".into());
        Self::spawn_with_scope(save, scope, report)
    }

    fn spawn_with_scope(
        mut save: impl FnMut(&[(&'static str, String)], Option<HistoryChoice>) -> Result<Settings, String> + Send + 'static,
        save_scope: impl Fn(ScopeEdit) -> Result<(String, String), String> + Send + 'static,
        report: impl Fn(String) + Send + 'static,
    ) -> SettingsWriter {
        let scope_revision = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let revision = scope_revision.clone();
        let tracker = Arc::new(TabTracker::new());
        let tracked = tracker.clone();
        let (tx, rx) = std::sync::mpsc::channel::<SettingsJob>();
        std::thread::spawn(move || {
            let mut failed = Vec::new();
            while let Ok(first) = rx.recv() {
                let (mut batch, mut done): (Vec<(&'static str, String)>, Vec<Answer>) = (Vec::new(), Vec::new());
                for job in std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok())) {
                    match job {
                        SettingsJob::Set(key, value) => match batch.iter_mut().find(|(k, _)| *k == key) {
                            Some(kept) => kept.1 = value,
                            None => batch.push((key, value)),
                        },
                        SettingsJob::SaveTab => write_batch(&mut save, &report, &tracked, &mut batch, &mut failed, true),
                        SettingsJob::Flush(answer) => done.push(answer),
                        SettingsJob::Write(job) => {
                            write_batch(&mut save, &report, &tracked, &mut batch, &mut failed, false);
                            if let Some(why) = job() {
                                failed.push(why);
                            }
                        }
                        SettingsJob::SetHistory(choice, sequence, path, post) => {
                            write_batch(&mut save, &report, &tracked, &mut batch, &mut failed, false);
                            let landed = save_with_tab(&tracked, |tab| {
                                save(tab.map(|id| ("lastTab", id.to_owned())).as_slice(), Some(choice))
                            })
                                .map(|written| HistoryWrite::from_write(&written, choice.keep, path.as_deref(), sequence));
                            let failure = match &landed {
                                Ok(landed) => landed.error(),
                                Err(why) => Some(why.clone()),
                            };
                            failed.extend(failure);
                            if let Some(post) = post {
                                post.send(Msg::HistoryLanded(landed));
                            }
                        }
                        SettingsJob::SetSearchScope(edit, post) => {
                            write_batch(&mut save, &report, &tracked, &mut batch, &mut failed, false);
                            let attempt = edit.attempt;
                            let result = save_scope(edit).map(|lists| ScopeWrite {
                                revision: revision.fetch_add(1, Ordering::SeqCst) + 1,
                                lists,
                            });
                            if result.is_ok() {
                                write_batch(&mut save, &report, &tracked, &mut batch, &mut failed, true);
                            }
                            failed.extend(result.as_ref().err().cloned());
                            post.send(Msg::SearchScopeLanded(attempt, result));
                        }
                    }
                }
                write_batch(&mut save, &report, &tracked, &mut batch, &mut failed, false);
                if !done.is_empty() {
                    let answer = if failed.is_empty() { Ok(()) } else { Err(failed.join("\n\n")) };
                    failed.clear();
                    for to in done {
                        let _ = to.send(answer.clone());
                    }
                }
            }
        });
        SettingsWriter { tx, scope_revision, tracker }
    }

    fn track_tab(&self, tab: &LastTab) {
        self.tracker.get_or_init(|| tab.clone());
    }

    fn save_tab(&self) {
        let _ = self.tx.send(SettingsJob::SaveTab);
    }

    /// `key` is to be `value`.
    fn set(&self, key: &'static str, value: String) {
        let _ = self.tx.send(SettingsJob::Set(key, value));
    }

    fn set_search_scope(&self, edit: ScopeEdit, post: Poster) {
        if let Err(std::sync::mpsc::SendError(SettingsJob::SetSearchScope(edit, post))) =
            self.tx.send(SettingsJob::SetSearchScope(edit, post))
        {
            post.send(Msg::SearchScopeLanded(edit.attempt, Err("Sprawl's settings writer stopped.".into())));
        }
    }

    fn set_history(&self, choice: HistoryChoice, path: Option<PathBuf>, post: Option<Poster>) {
        let sequence = settings_data::next_save_sequence();
        if let Err(std::sync::mpsc::SendError(SettingsJob::SetHistory(_, _, _, Some(post)))) =
            self.tx.send(SettingsJob::SetHistory(choice, sequence, path, post))
        {
            post.send(Msg::HistoryLanded(Err("Sprawl's settings writer stopped, so the setting wasn't saved.".into())));
        }
    }

    fn recover_history(&self, path: PathBuf, post: Poster) {
        let reply = post.clone();
        let job = move || {
            let result = search_ui::clear_history_if_off(&path).map(|_| ());
            let error = result.as_ref().err().cloned();
            reply.send(Msg::HistoryRecovered(result));
            error
        };
        if self.tx.send(SettingsJob::Write(Box::new(job))).is_err() {
            post.send(Msg::HistoryRecovered(Err("Sprawl's settings writer stopped before clearing recent searches.".into())));
        }
    }

    /// Waits until everything asked for before is written, at most `most`. Err says what was
    /// not: a save that failed since the last flush, a writer that did not answer in time.
    fn flush(&self, most: Duration) -> Result<(), String> {
        let (answer, done) = std::sync::mpsc::channel();
        let unsaved = || "Sprawl's settings writer stopped, so the last setting changes weren't saved.".to_string();
        self.tx.send(SettingsJob::Flush(answer)).map_err(|_| unsaved())?;
        match done.recv_timeout(most) {
            Ok(answer) => answer,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(format!("Saving the settings took longer than {} seconds, so the last changes may not have been saved.", most.as_secs())),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(unsaved()),
        }
    }

    /// Writes the staged keys and handles any history clear before returning the Save result.
    /// A failed Save whose caller stopped waiting is posted and kept for the close note.
    fn write_now(&self, draft: (Settings, settings_data::SaveAttempt), save: impl FnOnce(&mut Settings) -> std::io::Result<()> + Send + 'static, most: Duration, post: Option<Poster>, history_path: Option<PathBuf>, alert_task: alert_task::Task) -> Result<settings_data::WrittenSettings, settings_data::WriteError> {
        use settings_data::WriteError;
        let (answer, done) = std::sync::mpsc::sync_channel(0);
        let revision = self.scope_revision.clone();
        let tracker = self.tracker.clone();
        let job = move || {
            let (mut staged, mut attempt) = draft;
            let stamp = sprawl_shell::settings::SEARCH_HISTORY_AT;
            let requested_keep = staged.bool("searchHistory").filter(|_| staged.has_pending_key(stamp));
            let scope_changed = ["searchDrivesOn", "searchDrivesOff", "oSearchDrives"].iter().any(|key| staged.has_pending_key(key));
            let written = if attempt.has_file_edits() {
                save_with_tab(&tracker, |tab| {
                    if let Some(tab) = tab {
                        staged.set("lastTab", tab);
                    }
                    attempt.write(&mut staged, save)
                })
            } else { Ok(()) }.map(|()| staged).map_err(|e| settings_save_failed(&e));
            let scope = (written.is_ok() && scope_changed).then(|| revision.fetch_add(1, Ordering::SeqCst) + 1);
            let mut failed = None;
            if let (Ok(s), Some(keep)) = (&written, requested_keep) {
                let landed = HistoryWrite::from_write(s, keep, history_path.as_deref(), attempt.sequence);
                failed = landed.error();
                if let Some(post) = &post {
                    post.send(Msg::HistoryLanded(Ok(landed)));
                }
            }
            let written = written.map(|settings| {
                let alert_warning = alert_task.saved(&settings, attempt.keys());
                settings_data::WrittenSettings { settings, alert_warning, admin: attempt.apply_admin() }
            });
            if let Err(std::sync::mpsc::SendError(late)) = answer.send(written) {
                match late {
                    Ok(written) => {
                        if let Some(post) = &post {
                            attempt.alert_warning = written.alert_warning;
                            attempt.admin_saved = written.admin;
                            post.send(Msg::SettingsSavedLate(attempt, written.settings, scope));
                        }
                    }
                    Err(why) => {
                        if let Some(post) = &post {
                            post.send(Msg::SettingsSaveFailed(attempt, why.clone()));
                        }
                        failed = Some(why);
                    }
                }
            }
            failed
        };
        let stopped = || "Sprawl's settings writer stopped, so the settings weren't saved.".to_string();
        self.tx.send(SettingsJob::Write(Box::new(job))).map_err(|_| WriteError::Failed(stopped()))?;
        match done.recv_timeout(most) {
            Ok(answer) => answer.map_err(WriteError::Failed),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(WriteError::Waiting(format!("{SAVE_WAIT_TIMEOUT} {} seconds, so they may not have been saved: press Save again.", most.as_secs()))),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(WriteError::Failed(stopped())),
        }
    }
}

/// The settings writer's `save`: the keys written into Sprawl's settings file through Sprawl's
/// own settings code, which reads the file again under its lock and changes only these keys.
/// A file that cannot be read is left alone, and said so. The file's `settingsSchema` is not
/// stamped from here: this front end does not run the WinUI front end's Search-drive migration,
/// which a stamp would tell it had been done (`Settings::save_unstamped`).
#[cfg(not(test))]
fn save_settings_file(batch: &[(&'static str, String)], history: Option<HistoryChoice>) -> Result<Settings, String> {
    save_settings_with(batch, history, Settings::load(), Settings::save_unstamped)
}

/// [`save_settings_file`] with the settings as read (`s`) and the save given (the user's file;
/// a test's temp file).
fn save_settings_with(batch: &[(&'static str, String)], history: Option<HistoryChoice>, mut s: Settings, save: impl FnOnce(&mut Settings) -> std::io::Result<()>) -> Result<Settings, String> {
    if let Some(why) = s.unreadable() {
        return Err(format!("Settings couldn't be read ({why}), so this change wasn't saved."));
    }
    // a file the readers would refuse is never written (every copy's save checks, the WinUI
    // front end's too: asking changes nothing)
    s.check_writes();
    for (key, value) in batch {
        s.set(key, value.clone());
    }
    if let Some(choice) = history {
        s.stage_search_history(choice);
    }
    save(&mut s).map_err(|e| settings_save_failed(&e))?;
    Ok(s)
}

/// What a failed settings save says: its checks' refusal as it is (a sentence of its own),
/// anything else after "Couldn't save the settings".
fn settings_save_failed(e: &std::io::Error) -> String {
    sprawl_shell::settings::save_error_words("Couldn't save the settings", e)
}

/// How long a Save waits for the writer before reporting that it is still in flight.
const SETTINGS_FLUSH: Duration = Duration::from_secs(5);
pub(crate) const SAVE_WAIT_TIMEOUT: &str = "Saving the settings took longer than";
/// Closing also waits for the history lock after the settings lock (each can take 3 s).
const SETTINGS_CLOSE_WAIT: Duration = Duration::from_secs(8);
const SEARCH_TIMER: &str = "search";
/// How long closing waits for a CSV export still being written.
const EXPORT_WAIT: Duration = Duration::from_secs(10);

/// A clean-up's rescans, made for the scan that began at `ran_on`, go into the scan on screen
/// (begun at `now`) only when it is that scan.
fn rescans_for(ran_on: Option<u64>, now: u64) -> bool {
    now != 0 && ran_on == Some(now)
}

/// Whether `job` finished within `most` (checked every few milliseconds).
fn finished_within(job: &std::thread::JoinHandle<()>, most: Duration) -> bool {
    let until = Instant::now() + most;
    while !job.is_finished() {
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// What the History writer said, as the footer shows it: a save failing for a scan that is no
/// longer the one on screen (`current` false) names it "an earlier scan". The retention warning
/// is about no one scan and passes through.
fn snapshot_said(current: bool, said: String) -> String {
    if current { said } else { said.replacen("couldn't save this scan", "couldn't save an earlier scan", 1) }
}

/// What closing has to tell before the window goes: the settings not saved (`flushed`), a CSV
/// export cut off (`export_done` false), a History save still running (`save_done` false). None
/// when all is well.
fn close_note(flushed: Result<(), String>, export_done: bool, save_done: bool) -> Option<String> {
    let mut lines = Vec::new();
    if let Err(why) = flushed {
        lines.push(why);
    }
    if !export_done {
        lines.push("A CSV export was still being written and was cut off: the file in Documents may be incomplete.".to_string());
    }
    if !save_done {
        lines.push("History was still saving the last scan; it may not have been kept.".to_string());
    }
    (!lines.is_empty()).then(|| lines.join("\n\n"))
}

/// Writes `tree` in WizTree's CSV format into a new file in `dir`, named as the WinUI front end
/// names its export ("Sprawl export <stamp>.csv"). An existing file is never opened for writing:
/// the file is made with `create_new`, and when the name is taken (an export in the same
/// minute) " (2)", " (3)" and so on are added. The path written, or the one that failed.
fn export_new(dir: &Path, stamp: &str, tree: &Tree) -> (PathBuf, std::io::Result<()>) {
    for n in 1..=1000 {
        let name = if n == 1 { format!("Sprawl export {stamp}.csv") } else { format!("Sprawl export {stamp} ({n}).csv") };
        let path = dir.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => {
                let mut w = std::io::BufWriter::new(f);
                let res = sprawl_core::export_csv(tree, &mut w).and_then(|()| std::io::Write::flush(&mut w));
                return (path, res);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return (path, Err(e)),
        }
    }
    let path = dir.join(format!("Sprawl export {stamp}.csv"));
    (path, Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "a thousand exports of this minute are there already")))
}

/// The folder a scan command reads, worked out as the WinUI front end's `command` does:
/// "scan this again" on the facts card (`ScanAgain`) is F5's `mScan`, the folder on screen;
/// the Scan button and a drive picked read the picker's drive.
fn scan_target(command: &str, current: Option<PathBuf>, picked: Option<&String>) -> Option<PathBuf> {
    let command = if command == "ScanAgain" { "mScan" } else { command };
    requested_scan(command, current, picked)
}

/// The status line once the filter box's view of the scan is on screen, the WinUI front end's
/// (its size written when it is drawn, so it follows Options > Sizes in).
fn filter_note(pattern: &str, tree: &Tree) -> header::Status {
    header::Status::Filter { pattern: pattern.to_string(), files: tree.nodes[ROOT].files, bytes: tree.nodes[ROOT].size }
}

impl Next {
    /// The window's shortcut `event` is, unless a box's edit menu is open: the menu is a popup,
    /// and the keys are its own while it is (the boxes get the event next, in `event`).
    fn shortcut(&self, event: &Event) -> Option<(Cmd, bool)> {
        // a box's edit menu, or the manual Delete's sheet (which takes every event first): the
        // keys are theirs
        if self.page.input.menu_open() || self.page.filter_input.menu_open() || self.page.deleting.modal() || self.page.rename.is_some() {
            return None;
        }
        // Delete and Shift+Delete are a box's own editing keys while it has the keyboard: the
        // window's boxes, or the shown page's (the Cleaners and Advisor goal boxes)
        window_shortcut(event).filter(|(cmd, _)| !matches!(cmd, Cmd::Delete(_)) || !(self.typing_box() || self.page_box_has_keyboard()))
    }
}

/// The menu bar's command for a key that is one of its shortcuts, and whether the key is the
/// system repeating it. Each is the window's before a box's: the boxes' own editing keys are
/// Ctrl+A, C, X, V, Z and Y, and the only shortcut among those as a box reads them (it does
/// not look at Shift for Copy) is Ctrl+Shift+C, Copy file and size info.
fn window_shortcut(event: &Event) -> Option<(Cmd, bool)> {
    let Event::Key(k) = event else { return None };
    menus::shortcut(k.name.as_ref()?, k.mods).map(|cmd| (cmd, k.repeat))
}

/// The read of `source`, for a worker to run. The folders not to read come from `skips` (the
/// list Settings, Scanning keeps, which reads the settings file and asks for the mapped drives: on the
/// worker, before the walk, never on the window's thread). `shown` is the progress the window
/// shows and stops: with no folders to skip the read reports on it; with some it reports on
/// one of its own made with them, as the WinUI front end makes it (`Progress::with_exclusions`),
/// which is handed to `swap` before the walk. A Stop on `shown` while the list was read stops
/// the read before the walk, and one that comes as the new progress is handed over stops that.
fn spawn_scan_read(post: Poster, gen: u64, folder: Option<PathBuf>, read: impl FnOnce() -> std::io::Result<Tree> + Send + 'static, stamp: impl FnMut() -> Option<drives::VolumeStamp> + Send + 'static) {
    std::thread::spawn(move || post.send(Msg::Scanned(gen, scan_with_volume(folder.as_deref(), read, stamp))));
}

fn scan_with_volume(folder: Option<&Path>, read: impl FnOnce() -> std::io::Result<Tree>, mut stamp: impl FnMut() -> Option<drives::VolumeStamp>) -> ScanAnswer {
    let before = stamp();
    let result = read();
    let observed = Instant::now();
    let after = stamp();
    let unchanged = before == after || result.as_ref().is_err_and(welcome_target_unavailable);
    let root = folder.and_then(drives::drive_root);
    if unchanged { return ScanAnswer { root, volume: after, combined_volumes: Vec::new(), confirmed: Default::default(), observed, result }; }
    ScanAnswer { root, volume: after, combined_volumes: Vec::new(), confirmed: Default::default(), observed, result: Err(std::io::Error::other("The drive changed during the scan")) }
}

fn scan_with_combined_volumes(paths: &[PathBuf], read: impl FnOnce() -> std::io::Result<Tree>, mut probe: impl FnMut(&Path) -> Option<drives::VolumeStamp>) -> ScanAnswer {
    let roots: std::collections::BTreeSet<_> = paths.iter().filter_map(|path| drives::drive_root(path)).collect();
    let mut stamps = || roots.iter().map(|root| probe(Path::new(root)).unwrap_or_else(|| drives::VolumeStamp {
        root: root.clone(), identity: None, network: None,
    })).collect::<Vec<_>>();
    let before = stamps();
    let result = read();
    let observed = Instant::now();
    let after = stamps();
    let result = if before == after { result } else { Err(std::io::Error::other("The drive changed during the scan")) };
    ScanAnswer { root: None, volume: None, combined_volumes: after, confirmed: Default::default(), observed, result }
}

fn welcome_target_unavailable(error: &std::io::Error) -> bool {
    error.get_ref().is_some_and(|why| why.is::<sprawl_shell::welcome::Unavailable>())
}

fn scan_is_elevated() -> bool {
    #[cfg(test)]
    { true }
    #[cfg(not(test))]
    { sprawl_core::is_elevated() }
}

fn scan_folder(path: &Path, progress: &Progress) -> std::io::Result<Tree> {
    #[cfg(test)]
    { sprawl_core::walk::inventory(path, progress) }
    #[cfg(not(test))]
    { sprawl_core::scan_auto(path, progress) }
}

fn scan_reader(source: Source, skips: impl FnOnce() -> Vec<PathBuf> + Send, shown: Arc<Progress>, swap: impl FnOnce(Arc<Progress>, Vec<PathBuf>) + Send) -> impl FnOnce() -> std::io::Result<Tree> + Send {
    scan_reader_with(source, skips, shown, swap, drives::volume_stamp, scan_folder)
}

fn scan_reader_with(
    source: Source,
    skips: impl FnOnce() -> Vec<PathBuf> + Send,
    shown: Arc<Progress>,
    swap: impl FnOnce(Arc<Progress>, Vec<PathBuf>) + Send,
    probe: impl FnMut(&Path) -> Option<drives::VolumeStamp> + Send,
    scan: impl FnOnce(&Path, &Progress) -> std::io::Result<Tree> + Send,
) -> impl FnOnce() -> std::io::Result<Tree> + Send {
    move || {
        let skips = skips();
        let stopped = || std::io::Error::new(std::io::ErrorKind::Interrupted, "stopped");
        if shown.is_cancelled() {
            return Err(stopped());
        }
        let progress = if skips.is_empty() {
            shown
        } else {
            let own = Progress::with_exclusions(&skips);
            swap(own.clone(), skips);
            if shown.is_cancelled() {
                own.cancel();
            }
            own
        };
        match &source {
            Source::Folder(p) => scan(p, &progress),
            Source::Welcome(target) => {
                let _directory = target.verify(probe, sprawl_core::local::directory)?;
                scan(&target.path, &progress)
            }
            Source::Folders(paths) => {
                #[cfg(test)]
                { sprawl_core::scan_many_inventory(paths, &progress) }
                #[cfg(not(test))]
                { sprawl_core::scan_many(paths, &progress) }
            }
            Source::RowFolder(row) => with_verified(row, &[], RowUse::Verified, probe, |p, _| scan(p, &progress)).map_err(std::io::Error::other)?,
            Source::Csv(p) => sprawl_core::load_csv(p, &progress),
        }
    }
}

impl Next {
    /// The window's state before it opens: `page` as made, the settings being read on
    /// `settings`, the folders to read, and whether this is a timing run (`time`, or a close
    /// after `seconds`), which writes no settings.
    fn new(page: Page, settings: Option<std::thread::JoinHandle<Settings>>, folders: Vec<PathBuf>, time: bool, seconds: Option<u64>, marks: Marks) -> Next {
        Next {
            page,
            delete_file_op: false,
            proxy: None,
            settings,
            program_folders: sprawl_advisor::program_folders::load,
            folders,
            query_given: false,
            gen: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            typing: false,
            post: None,
            scan_pending: false,
            scope_saving: false,
            scope_attempt: 0,
            scope_applied: None,
            search_reads_due: None,
            saved_scan_request: 0,
            saved_live_roots: Vec::new(),
            bar: BarPointer::new(),
            header_down: false,
            place: Saver::new(),
            saves: !time && seconds.is_none(),
            profile: !time && seconds.is_none(),
            theme_anim: mdshared_ui::anim::Animator::new(),
            theme_redraw: theme_style::MotionRedraw::default(),
            last_tab: LastTab::default(),
            pending_tree_reveal: None,
            pending_map_reveal: None,
            map_press_due: None,
            blink: None,
            pointer: (-1.0, -1.0),
            mods: Mods::default(),
            time,
            marks,
            seconds,
            under: None,
            under_asked: false,
            drives_asked: false,
            updater: updates::Updater::default(),
            read_backups: sprawl_advisor::regclean::backups,
            drive_request_pending: false,
            local_inventory: Default::default(),
            inventory_at: None,
            volume_observations: Default::default(),
            awaiting_scan_volume: None,
            #[cfg(test)]
            saved_fixture: None,
            #[cfg(test)]
            drive_fixtures: Default::default(),
            settings_open: None,
            setup_offered: false,
            setup_offer: None,
            setup_wizard: None,
            setup_read_id: 0,
            setup_close_requested: false,
            setup_close_warning: None,
            settings_alert_read_id: 0,
            settings_page_id: 0,
            picker: None,
            theme_io: settings_host::ThemeIo::SYSTEM,
            ai_io: None,
            mcp: None,
            filter_job: None,
            elevate: ElevateIo::NONE,
            admin_io: settings_data::AdminIo::NONE,
            advisor_restart: None,
            explorer_menu: settings_data::MenuIo::NONE,
            explorer_menu_migration_pending: false,
            explorer_menu_pending: false,
            explorer_menu_retry_armed: false,
            alert_task: alert_task::Task::default(),
            title_before: None,
            mode: 0,
            scan_gen: 0,
            scan_skips: Vec::new(),
            csv_saved: None,
            place_seq: 0,
            history_store: match search_query::history_path().filter(|_| !time && seconds.is_none()) {
                Some(path) => search_ui::HistoryStore::Disk(path),
                None => search_ui::HistoryStore::Memory(Vec::new()),
            },
            place_latest: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            search_tx: None,
            search_worker_id: 0,
            search_sent: None,
            pending: None,
            scan_ask: 0,
            scan_line: None,
            export: None,
            snapshot_saves: Vec::new(),
            snapshot_wait: EXPORT_WAIT,
            history_clears: Vec::new(),
            clear_wait: EXPORT_WAIT,
            history_disk_wake: None,
            writer: None,
            settings_applied: Default::default(),
            map_dt: Instant::now(),
            map_layer_tried: false,
            bench: None,
            prepared_draw_at: Instant::now(),
            progress_timer_armed: false,
            watching: None,
            changes: 0,
            changes_asked: Arc::new(AtomicBool::new(false)),
            watch_failed: None,
            changes_at: None,
            own_deletes: Default::default(),
            sort_gen: None,
        }
    }

    /// The tree File > Export CSV writes: the scan as the views show it (the filter's view while
    /// a filter is on), as the WinUI front end exports the tree it shows. None with no scan on
    /// screen (nothing is done, as there); Err while the filter box's text is still being
    /// worked out, so what is written is never a view the box no longer asks for.
    fn export_scope(&self) -> Result<Option<Arc<Tree>>, &'static str> {
        if self.page.deleting.wipe.is_some() {
            return Err(wiping::EXPORT_BUSY);
        }
        if self.export_running() {
            return Err("Export CSV: the last export is still being written.");
        }
        if self.page.tree.is_none() {
            return Ok(None);
        }
        let shown = self.page.filtered.as_ref().map_or("", |(f, _)| f.as_str());
        if self.page.filtering.is_some() || self.page.filter.text().trim() != shown {
            return Err("Export CSV: the filter is still being worked out; export once its view is on screen.");
        }
        Ok(self.page.shown_tree().cloned())
    }

    /// What lights up or takes a press at `(x, y)`.
    fn target(&self, w: f32, h: f32, x: f32, y: f32) -> Option<Hover> {
        if !chrome::NATIVE_FRAME {
            for b in [WinButton::Close, WinButton::Max, WinButton::Min] {
                if caption(w, b).contains(x, y) {
                    return Some(Hover::Caption(b));
                }
            }
        }
        let l = self.page.lay(w, h);
        // the list of what runs is a popup over the page: its rows, then its card (which lights
        // nothing under it); the pill beside the tabs
        let activity = &self.page.activity;
        if activity.open {
            if let Some(i) = activity.row_at(x, y) {
                return Some(Hover::ActivityRow(i));
            }
            if activity.card_holds(x, y) {
                return None;
            }
        }
        if activity.pill.contains(x, y) {
            return Some(Hover::Activity);
        }
        if self.page.show_header {
            if let Some(t) = self.page.header.target(x, y) {
                return Some(t);
            }
        }
        if let Some(i) = segments::selector_at(&self.page.tab_rects, x, y) {
            return Some(Hover::Tab(i));
        }
        if self.page.welcome_shown() && l.pane.contains(x, y) {
            return self.page.welcome.target(l.pane, x, y).map(Hover::Welcome);
        }
        if !self.page.on_search() {
            return self.page.filter.clear_rect(l.filter).is_some_and(|r| r.contains(x, y)).then_some(Hover::FilterClear);
        }
        let ui = &self.page.ui;
        // the suggestions float over the rest
        if let Some(i) = ui.suggest_rows.iter().position(|r| r.contains(x, y)) {
            return Some(Hover::Suggest(i));
        }
        if self.page.field.clear_rect(l.field).is_some_and(|r| r.contains(x, y)) {
            return Some(Hover::Clear);
        }
        if let Some(i) = ui.strip_buttons.iter().position(|(r, _)| r.contains(x, y)) {
            return Some(Hover::StripButton(i));
        }
        for (rect, hover) in [(l.help, Hover::Help), (l.recent, Hover::Recent), (l.use_filter, Hover::UseFilter), (l.map_button, Hover::MapBtn), (l.delete, Hover::DeleteBtn), (l.scope, Hover::Scope)] {
            if rect.contains(x, y) {
                return Some(hover);
            }
        }
        if let Some(k) = ui.chips.iter().position(|r| r.contains(x, y)) {
            return Some(Hover::Chip(k));
        }
        if ui.filter_chip.is_some_and(|r| r.contains(x, y)) {
            return Some(Hover::FilterChip);
        }
        if let Some(hit) = self.page.table.hit(l.header, x, y) {
            return Some(Hover::Header(hit));
        }
        if self.page.help_shown() {
            return ui.examples.iter().position(|(r, _)| r.contains(x, y)).map(Hover::Example);
        }
        self.page.rows(l.rows).row_at(l.rows, x, y).map(Hover::Row)
    }

    /// Dispatch the current query on the single Search worker.
    fn search(&mut self) {
        self.typing = false;
        self.invalidate_search();
        let text = self.page.ui.reads.plain.clone();
        let dates = self.page.ui.reads.dates;
        let place_gen = self.page.place_gen;
        if (self.scan_pending || self.scope_saving) && !self.page.field.text().trim().is_empty() {
            return;
        }
        if self.page.places.is_empty() || text.trim().is_empty() || self.page.ui.reads.error.is_some() {
            let error = self.page.ui.reads.error.clone();
            self.page.set_hits(Hits { gen: self.gen, place_gen, query: text, dates, error, ..Hits::default() }, self.gen);
            return;
        }
        if !search_reads::dated_may_read(&dates, self.file_operation_running()) {
            self.page.dated_wait = true;
            return;
        }
        let job = SearchJob { places: self.page.places.clone(), text, dates, sort: self.page.sort(), gen: self.gen, place_gen, cancel: self.cancel.clone() };
        if self.search_tx.is_none() {
            self.start_search_worker(run_job);
        }
        if let Some(tx) = &self.search_tx {
            match tx.send(job) {
                Ok(()) => {
                    self.search_sent = Some(self.gen);
                    self.page.date_reading = !dates.is_empty();
                }
                Err(_) => {
                    self.search_tx = None;
                    self.search_stopped();
                }
            }
        }
    }

    /// Build a fresh place snapshot after a shared read or a scope change. Published rows keep
    /// their old Arc snapshot until the worker answers for this new generation.
    fn sync_search_places(&mut self) {
        self.track_saved_live_root();
        self.page.places.retain(|p| p.slot.is_none());
        self.page.places.extend(self.page.more.slots().iter().enumerate().filter_map(|(k, p)| {
            p.as_ref().map(|p| {
                let mut place = Place::of_slot(k, p);
                place.read_since = self.page.more.read_started(k);
                place.read_gaps = self.page.more.read_gaps(k);
                place.gone = self.page.more.gone_ranges().iter().filter_map(|(slot, range)| (*slot == k).then_some(range.clone())).collect();
                Arc::new(place)
            })
        }));
        self.page.rereads.retire_rename_indexes();
        self.page.touch();
    }

    fn track_saved_live_root(&mut self) {
        let roots = search_places::current_roots(self.page.tree.as_deref());
        if self.saved_live_roots != roots {
            self.saved_live_roots = roots;
            self.refresh_saved_scans();
        }
    }

    fn refresh_saved_scans(&mut self) {
        self.saved_scan_request += 1;
        self.page.more.reset_saved_scans();
    }

    fn other_search_places_changed(&mut self) {
        self.sync_search_places();
        if self.page.ui.reads.dates.is_empty() {
            self.page.places_changed();
            self.search();
        }
    }

    fn forget_gone_search_results(&mut self, gone: &[find::Gone]) {
        let mut changed = false;
        for place in self.page.places.iter_mut().filter(|p| !p.scan) {
            let ix = place.ix.clone();
            for range in gone.iter().filter(|g| Arc::ptr_eq(&g.ix, &ix)).flat_map(|g| &g.ranges) {
                if place.gone.contains(range) { continue; }
                if let Some(slot) = place.slot {
                    let _ = self.page.more.record_gone(slot, range.clone());
                }
                Arc::make_mut(place).gone.push(range.clone());
                changed = true;
            }
        }
        if changed {
            self.page.places_changed();
            self.search();
        }
    }

    fn open_scope_menu(&mut self, scope: Rect, discover: impl FnOnce() -> (drives::DriveInventory, DriveSpace) + Send + 'static) {
        self.request_search_drive_inventory(discover);
        self.open_search_places();
        self.page.ui.menu = Some((search_ui::Anchor::Scope, self.page.scope_menu(scope)));
    }

    fn request_search_drive_inventory(&mut self, discover: impl FnOnce() -> (drives::DriveInventory, DriveSpace) + Send + 'static) {
        let Some(post) = self.post.clone().filter(|_| !self.drive_request_pending) else { return };
        self.drive_request_pending = true;
        std::thread::spawn(move || {
            let observed = Instant::now();
            let (list, space) = discover();
            post.send(Msg::Drives(observed, list, space));
        });
    }

    fn accept_search_drive_inventory(&mut self, observed: Instant, inventory: drives::DriveInventory, space: DriveSpace, scope: Rect, effect: &mut impl FnMut(SearchEffect)) {
        self.drive_request_pending = false;
        if self.inventory_at.into_iter().chain(self.volume_observations.values().copied()).any(|at| observed < at) {
            effect(SearchEffect::DiscoverDrives);
            return;
        }
        self.inventory_at = Some(observed);
        let changed: Vec<_> = self.local_inventory.iter().filter(|(root, before)| {
            before.is_none() || inventory.local.get(*root) != Some(*before)
        }).map(|(root, _)| root.clone()).collect();
        self.local_inventory = inventory.local;
        self.volume_observations.clear();
        let local = &self.local_inventory;
        let old_count = self.page.places.len();
        self.page.places.retain(|p| p.volume.as_ref().is_none_or(|volume| volume.network.is_some() || (p.scan && volume.identity.is_none()) || volume.matches(local)));
        let places_removed = old_count != self.page.places.len();
        let scan_replaced = self.page.scan_volumes.single.iter().chain(&self.page.scan_volumes.combined).any(|volume| volume.identity.is_some() && !volume.matches(local));
        if scan_replaced {
            self.clear_live_scan();
            self.page.header.status = "The drive changed. Scan it again to see its files.".into();
            effect(SearchEffect::Title(self.title_for(None)));
        }
        for root in &changed {
            let _ = self.page.more.drop_drive(root);
        }
        if self.saves {
            effect(SearchEffect::LoadWelcome(observed, drives::DriveInventory { drives: inventory.drives.clone(), local: self.local_inventory.clone() }));
        }
        self.page.header.set_drives(inventory.drives, space);
        if let Some(root) = self.page.header.selected.clone().filter(|p| self.page.header.scanned.is_none() && self.page.header.space.is_none()
            && self.page.header.drives.iter().any(|d| matches!(d.kind, 2 | 3) && Path::new(&d.root) == p)) {
            effect(self.measure_space(root));
        }
        if let Some(sp) = self.settings_open.as_mut() {
            sp.set_drives(settings_host::fixed(&self.page));
        }
        if let Some(wizard) = &mut self.setup_wizard {
            wizard.set_drives(settings_host::fixed(&self.page));
        }
        if scan_replaced { self.tree_changed(); }
        let (on, _) = self.page.settings.search_drive_lists(&self.page.fixed_search_drives());
        if &on != self.page.more.drives_on() {
            self.search_settings_changed();
        } else if !scan_replaced && (places_removed || !changed.is_empty()) {
            if places_removed { self.refresh_saved_scans(); }
            self.other_search_places_changed();
        }
        if self.page.on_search() {
            self.open_search_places();
            if matches!(self.page.ui.menu, Some((search_ui::Anchor::Scope, _))) {
                self.page.ui.menu = Some((search_ui::Anchor::Scope, self.page.scope_menu(scope)));
            }
        }
    }

    fn start_search_drive(&mut self, root: String) {
        #[cfg(test)]
        if let Some(path) = self.drive_fixtures.get(&root) {
            let path = path.clone();
            let identity = self.local_inventory.get(&root).cloned().flatten();
            let stamp = drives::VolumeStamp { root: root.clone(), identity, network: None };
            self.page.more.read_drive_using(root, Vec::new, move |_| Some(stamp.clone()), move |progress| sprawl_core::walk::inventory(&path, progress));
        }
        #[cfg(not(test))]
        self.page.more.read_drive(root);
    }

    fn saved_scan_limit(&self) -> usize {
        let k = &sprawl_advisor::tuning::SEARCH_SNAPSHOTS;
        self.page.settings.num(k.key).unwrap_or(k.default as f64).clamp(k.floor as f64, k.max as f64) as usize
    }

    fn open_search_places(&mut self) {
        let fixed = self.page.fixed_search_drives();
        let snapshots = self.page.settings.bool("snapshots");
        self.page.more.initialize_scope(|| self.page.settings.search_drive_lists(&fixed));
        // Pictures and timed runs use only their explicit fixtures.
        let Some(post) = self.post.clone().filter(|_| self.saves) else { return };
        self.track_saved_live_root();
        let offered = search_places::offered_drives_for_roots(fixed, &self.saved_live_roots);
        for root in self.page.more.drives_to_read(&offered, None) {
            self.start_search_drive(root);
        }
        let count = self.saved_scan_limit();
        if self.page.more.try_saved_scans(snapshots, count) {
            let request = self.saved_scan_request;
            #[cfg(test)]
            let fixture = self.saved_fixture.clone();
            std::thread::spawn(move || {
                #[cfg(test)]
                let base = fixture;
                #[cfg(not(test))]
                let base = sprawl_advisor::history::base_dir();
                let entries = base.map(|p| sprawl_advisor::history::list(&p)).unwrap_or_default();
                post.send(Msg::SavedScanList(request, entries));
            });
        }
    }

    fn take_saved_scan_list(&mut self, request: u64, entries: Vec<sprawl_advisor::history::Entry>) {
        self.track_saved_live_root();
        if request == self.saved_scan_request {
            let count = self.saved_scan_limit();
            let startup: Vec<_> = self.page.places.iter().filter(|p| !p.scan && p.slot.is_none() && p.saved.is_none())
                .map(|p| search_places::norm(&p.root)).collect();
            let newest = search_places::saved_scans_with(entries, None, self.page.more.drives_on(), count, |root| {
                !search_places::overlaps_roots(root, &self.saved_live_roots) && !search_places::overlaps_roots(root, &startup)
            });
            self.page.more.read_saved(newest);
        } else if self.page.on_search() {
            self.open_search_places();
        }
    }

    fn set_search_drive(&mut self, root: String, on: bool) {
        if self.scope_saving || !self.page.offered_drives().contains(&root) {
            return;
        }
        if let Some(post) = self.post.clone().filter(|_| self.saves) {
            self.scope_attempt += 1;
            let edit = ScopeEdit {
                attempt: self.scope_attempt,
                on,
                root,
                fixed: self.page.fixed_search_drives(),
            };
            self.scope_saving = true;
            self.invalidate_search();
            self.settings_writer().set_search_scope(edit, post);
        } else if self.seconds.is_none() && !self.time {
            let (on, off) = self.page.more.drive_choice(root, on);
            let join = |set: std::collections::BTreeSet<String>| set.into_iter().collect::<Vec<_>>().join(",");
            self.apply_scope_lists(join(on), join(off));
        }
    }

    fn search_scope_landed(&mut self, attempt: u64, result: Result<ScopeWrite, String>) {
        if attempt != self.scope_attempt {
            return;
        }
        match result {
            Ok(write) => {
                self.scope_saving = false;
                if !self.apply_scope_write(write) && self.scope_applied == self.scope_revision() {
                    self.search();
                }
            }
            Err(why) => {
                if self.scope_saving {
                    self.scope_saving = false;
                    self.search();
                    self.page.said = Some(format!("Couldn't save Search scope: {why}"));
                }
            }
        }
    }

    fn scope_revision(&self) -> Option<u64> {
        self.writer.as_ref().map(|writer| writer.scope_revision.load(Ordering::SeqCst))
    }

    fn apply_scope_write(&mut self, write: ScopeWrite) -> bool {
        if self.scope_revision() == Some(write.revision) {
            self.scope_applied = Some(write.revision);
            self.apply_scope_lists(write.lists.0, write.lists.1);
            true
        } else {
            false
        }
    }

    fn apply_scope_lists(&mut self, on: String, off: String) {
        self.page.settings.remember("searchDrivesOn", on);
        self.page.settings.remember("searchDrivesOff", off);
        self.page.settings.remember("oSearchDrives", "0");
        self.search_settings_changed();
    }

    fn search_settings_changed(&mut self) {
        self.saved_scan_request += 1;
        let (on, off) = self.page.settings.search_drive_lists(&self.page.fixed_search_drives());
        self.page.more.mark_scope_remembered();
        if self.page.more.reconcile(on, off) {
            self.sync_search_places();
            self.page.places_changed();
            self.search();
        }
        if self.page.on_search() {
            self.open_search_places();
        }
    }

    fn poll_search_reads(&mut self) {
        let mut changed = false;
        let mut i = 0;
        while i < self.page.more.pending_reads() {
            if self.page.more.poll_reading(i) {
                changed = true;
            } else {
                i += 1;
            }
        }
        if changed {
            self.other_search_places_changed();
        }
        if self.page.dated_wait && !self.file_operation_running() {
            self.search();
        }
        self.page.touch();
    }

    fn watch_search_reads(&mut self, cx: &mut Cx<'_, Msg>) {
        self.arm_search_reads(cx.now(), |due| cx.timer_at("search-reads", due));
    }

    fn arm_search_reads(&mut self, now: Instant, arm: impl FnOnce(Instant)) {
        if self.search_reads_due.is_none() && (self.page.more.is_reading() || self.page.dated_wait) {
            let due = now + Duration::from_millis(150);
            self.search_reads_due = Some(due);
            arm(due);
        }
    }

    fn dispatch_search_timer(&mut self, name: &str, now: Instant, arm: impl FnOnce(Instant)) -> bool {
        if name == "search-reads" {
            return self.search_reads_timer(name, now, arm);
        }
        if self.search_timer(name) {
            self.arm_search_reads(now, arm);
            return true;
        }
        false
    }

    fn search_reads_timer(&mut self, name: &str, now: Instant, arm: impl FnOnce(Instant)) -> bool {
        if name != "search-reads" {
            return false;
        }
        self.search_reads_due = None;
        self.poll_search_reads();
        self.arm_search_reads(now, arm);
        true
    }

    fn file_operation_running(&self) -> bool {
        self.page.deleting.is_running() || self.export_running()
    }

    fn export_running(&self) -> bool {
        self.export.as_ref().is_some_and(|export| !export.is_finished())
    }

    /// The answer on screen is not the one to act on from now: a newer search is to come (the
    /// search on its way is cancelled and its answer will be dropped), and the page says so.
    fn invalidate_search(&mut self) {
        self.gen += 1;
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.page.invalidate();
        self.cancel_changed_search_delete();
    }

    /// The one thread that searches, made when first asked: a search sent while it runs one waits,
    /// and of those that wait only the newest is run (a cancelled one is not).
    fn start_search_worker(&mut self, run: impl Fn(&SearchJob) -> Option<Hits> + Send + 'static) {
        let Some(post) = self.post.clone() else { return };
        self.search_worker_id += 1;
        let worker = self.search_worker_id;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _exit = SearchWorkerExit { worker, post: post.clone() };
            search_worker(rx, run, |hits| post.send(Msg::Hits(hits)));
        });
        self.search_tx = Some(tx);
    }

    fn search_worker_exited(&mut self, worker: u64) {
        if worker != self.search_worker_id {
            return;
        }
        self.search_tx = None;
        if self.search_sent.take() == Some(self.gen) && self.page.searching {
            self.search_stopped();
        }
    }

    fn search_stopped(&mut self) {
        self.page.set_hits(Hits {
            gen: self.gen,
            place_gen: self.page.place_gen,
            query: self.page.ui.reads.plain.clone(),
            dates: self.page.ui.reads.dates,
            error: Some("Search stopped. Change the query to try again.".into()),
            ..Hits::default()
        }, self.gen);
    }

    /// The box's text changed (typed, or written by a chip, an example or a saved search): the
    /// reads its words ask for are taken again, the suggestions for the word at the caret made,
    /// and the search run.
    fn box_changed(&mut self) {
        self.box_read();
        self.search();
    }

    /// A key changed the box at `now`: what the box holds is read and suggested for at once, and
    /// the search waits for typing to pause (`TYPING_PAUSE_MS`, as in the WinUI front end): when
    /// the "search" timer is due, or None when the search ran at once. The rows on screen are the
    /// last answer's and say so ("Searching...") from this moment, and act on nothing.
    fn box_typed(&mut self, now: Instant) -> Option<Instant> {
        self.box_read();
        if self.page.field.text().trim().is_empty() || self.page.places.is_empty() {
            self.search();
            return None;
        }
        // an answer on its way is of an older word: it is dropped
        self.invalidate_search();
        self.typing = true;
        Some(now + Duration::from_millis(sprawl_shell::search_logic::TYPING_PAUSE_MS as u64))
    }

    /// Route the Search field's edit outcome to the host's debounce timer.
    fn search_field_edited(&mut self, out: FieldOutcome, now: Instant, register: impl FnOnce(&'static str, Instant)) -> bool {
        if out != FieldOutcome::Edited {
            return false;
        }
        if let Some(due) = self.box_typed(now) {
            register(SEARCH_TIMER, due);
        }
        true
    }

    /// Route the host timer back to Search. An immediate search may have consumed the edit.
    fn search_timer(&mut self, name: &str) -> bool {
        if name != SEARCH_TIMER {
            return false;
        }
        if std::mem::take(&mut self.typing) {
            self.search();
        }
        true
    }

    /// The part of a box change that is not the search.
    fn box_read(&mut self) {
        self.page.said = None;
        self.read_box();
        self.suggest_again();
        self.page.touch();
    }

    /// The suggestions for the word at the caret, made again (the box changed, or the scan's
    /// extensions came).
    fn suggest_again(&mut self) {
        let text = self.page.field.text().to_string();
        let caret = self.page.field.field().caret().0;
        let exts = self.page.suggest_exts();
        let suggest = search_query::suggest(&text, caret, &exts);
        let ui = &mut self.page.ui;
        if suggest != ui.suggest {
            ui.suggest = suggest;
            ui.highlight = None;
        }
        self.page.touch();
    }

    /// The box's words are read for the dates they ask for and for what cannot be used.
    fn read_box(&mut self) {
        let text = self.page.field.text().to_string();
        let ui = &mut self.page.ui;
        ui.reads = sprawl_shell::search_reads::reads_for(&text, std::time::SystemTime::now(), self.page.tree.as_deref(), &ui.reads);
    }

    /// Puts `text` in the box with the caret at byte `at`, gives it the keyboard and searches.
    fn set_box(&mut self, text: &str, at: usize) {
        let field = self.page.field.field_mut();
        field.set_text(text);
        let behind = text.get(at.min(text.len())..).map_or(0, |t| t.chars().count());
        for _ in 0..behind {
            field.key(mdshared_ui::textfield::EditKey::Left, false, false);
        }
        self.page.focus = Focus::Field;
        self.box_changed();
    }

    /// Option `i` of chip `k` was chosen: its word goes into the box in place of the chip's.
    fn chip_pick(&mut self, k: usize, i: usize) {
        let text = self.page.field.text().to_string();
        let today = search_query::today();
        match search_ui::apply_pick(&text, k, i, &today) {
            Some((t, at)) => self.set_box(&t, at),
            None if search_ui::asks_folder(k, i, &today) => {
                let Some(proxy) = self.proxy.clone() else { return };
                let Some(turn) = DialogTurn::take() else { return };
                std::thread::spawn(move || {
                    let dir = platform::pick_folder(None);
                    drop(turn);
                    proxy.send(Msg::Folder(dir));
                });
            }
            None => {}
        }
    }

    /// The saved and recent searches: read from their file when first needed in a window that
    /// keeps them, empty and in memory in a run that writes nothing (a test, `--seconds`).
    fn history(&mut self) -> &mut search_query::History {
        let store = &self.history_store;
        self.page.ui.history.get_or_insert_with(|| store.load().unwrap_or_default())
    }

    /// `change` made to the saved and recent searches as they are kept now (their file read
    /// again, so what another window wrote meanwhile stays) and kept; this window's copy is then
    /// what was kept. What could not be kept is said, and the copy stays as it was (false).
    fn history_change(&mut self, change: impl FnOnce(&mut search_query::History)) -> bool {
        let cache = self.history().clone();
        match self.history_store.update(&cache, change) {
            Ok(h) => {
                self.page.ui.history = Some(h);
                true
            }
            Err(why) => {
                self.page.said = Some(why);
                false
            }
        }
    }

    /// The recent searches go, the pinned ones stay.
    fn clear_recent(&mut self) {
        self.history_change(|h| h.recent.clear());
    }

    /// Queue the menu setting and clear together. A timing run only uses its in-memory history.
    fn set_keep_history(&mut self, keep: bool) {
        if !self.saves {
            self.history_landed(Ok(HistoryWrite::landed(keep, None)));
            return;
        }
        let path = self.history_store.disk_path().map(Path::to_path_buf);
        let post = self.post.clone();
        let file = path.as_ref().map(|path| path.with_file_name("settings.ini"));
        let choice = HistoryChoice::capture(keep, settings_data::history_choice_time(), file.as_deref());
        self.settings_writer().set_history(choice, path, post);
    }

    /// Reflect a completed history write in the window, including any clear error.
    fn history_landed(&mut self, landed: Result<HistoryWrite, String>) {
        match landed {
            Ok(HistoryWrite { keep, cleared, sequence }) => {
                if let Some(sequence) = sequence {
                    let applied = self.settings_applied.entry("searchHistory").or_default();
                    if *applied > sequence {
                        if let Some(Err(why)) = cleared {
                            self.show_worker_warning(why);
                        }
                        return;
                    }
                    *applied = sequence;
                }
                self.page.settings.remember("searchHistory", if keep { "1" } else { "0" });
                match cleared {
                    Some(Ok(Some(history))) => self.page.ui.history = Some(history),
                    Some(Err(why)) => self.show_worker_warning(why),
                    None if !keep && self.history_store.disk_path().is_none() => self.clear_recent(),
                    Some(Ok(None)) | None => {}
                }
            }
            Err(why) => self.show_worker_warning(why),
        }
        self.page.touch();
    }

    /// Schedule any unfinished opt-out once the window has presented its first visible frame.
    fn recover_history_on_startup(&mut self) {
        if self.saves && !sprawl_shell::search_logic::search_keeps_history(&self.page.settings) {
            if let (Some(path), Some(post)) = (self.history_store.disk_path(), self.post.clone()) {
                let path = path.to_path_buf();
                self.settings_writer().recover_history(path, post);
            }
        }
    }

    fn show_worker_warning(&mut self, why: String) {
        if let Some(sp) = self.settings_open.as_mut() {
            sp.say(&why, true);
        } else {
            self.page.said = Some(why);
        }
    }

    /// A row of the saved and recent searches' menu.
    fn saved_pick(&mut self, act: search_ui::Saved) {
        use search_ui::Saved;
        match act {
            Saved::Use(q) => {
                let at = q.len();
                self.set_box(&q, at);
            }
            Saved::Pin(q) => {
                self.history_change(|h| h.pin(&q));
            }
            Saved::Unpin(q) => {
                self.history_change(|h| h.unpin(&q));
            }
            Saved::Clear => self.clear_recent(),
            Saved::Keep(keep) => self.set_keep_history(keep),
        }
    }

    /// Enter in the box, or a result opened: the search is used, so it goes first among the
    /// recent ones, unless the history is off or a word is not understood.
    fn note_search(&mut self) {
        let reads = &self.page.ui.reads;
        if !sprawl_core::query::Query::parse(&reads.plain).errors().is_empty() || reads.error.is_some() {
            return;
        }
        let q = self.page.field.text().to_string();
        let cache = self.history().clone();
        match self.history_store.note(&cache, &self.page.settings, &q) {
            Ok(history) => self.page.ui.history = Some(history),
            Err(why) => self.page.said = Some(why),
        }
    }

    /// "Use as filter": the box's one pattern becomes the filter and Tree View's neighbour, File
    /// View, shows it; or the line says why it cannot.
    fn use_as_filter(&mut self, now: Instant) {
        match sprawl_shell::search_logic::filter_word(self.page.field.text()) {
            Err(why) => self.page.said = Some(why),
            Ok(word) => {
                self.page.filter.field_mut().set_text(&word);
                self.apply_filter(false);
                self.show_tab_at(now, page::FILES_TAB);
            }
        }
    }

    /// The Filter chip's cross: the filter is taken off.
    fn take_filter_off(&mut self) {
        self.page.filter.field_mut().set_text("");
        self.apply_filter(false);
    }

    /// A button of the Search row or a chip was pressed and let go on itself.
    fn fire_search(&mut self, now: Instant, hover: Hover, l: &page::Lay) {
        self.page.ui.close_menu();
        let text = self.page.field.text().to_string();
        match hover {
            Hover::Chip(k) => {
                let lit = search_query::lit(&text)[k].is_some();
                if lit {
                    if let Some((t, at)) = search_ui::take_off(&text, k) {
                        self.set_box(&t, at);
                    }
                } else if let Some(at) = self.page.ui.chips.get(k).copied() {
                    self.page.ui.menu = search_ui::chip_menu(k, &search_query::today(), at, page::menu_look()).map(|m| (search_ui::Anchor::Chip(k), m));
                }
            }
            Hover::FilterChip => self.take_filter_off(),
            Hover::Help => {
                self.page.ui.help = !self.page.ui.help;
                self.page.ui.help_scroll = 0.0;
                self.page.focus = Focus::Field;
            }
            Hover::Recent => {
                let keep_on = self.history_store.keeps_history(&self.page.settings);
                // as kept now: another window may have changed it
                if let Some(h) = self.history_store.load() {
                    self.page.ui.history = Some(h);
                }
                let h = self.history().clone();
                self.page.ui.menu = Some((search_ui::Anchor::Saved, search_ui::saved_menu(&h, &text, keep_on, l.recent, page::menu_look())));
            }
            Hover::UseFilter => self.use_as_filter(now),
            Hover::MapBtn => {
                self.pending_map_reveal = None;
                self.page.search_map = !self.page.search_map;
                self.page.said = None;
            }
            // the same Delete as the key and the menu (to the Recycle Bin), on the picked results
            Hover::DeleteBtn => self.delete_command(false),
            Hover::Scope => {
                self.open_scope_menu(l.scope, discover_search_drives);
            }
            Hover::StripButton(i) => {
                if let Some((_, drive)) = self.page.ui.strip_buttons.get(i) {
                    let root = drive.clone();
                    if self.saves && self.page.more.drives_on().contains(&root) && self.page.offered_drives().contains(&root) {
                        self.start_search_drive(root);
                    }
                }
            }
            Hover::Example(i) => {
                if let Some(&(_, e)) = self.page.ui.examples.get(i) {
                    let (t, at) = search_query::append(&text, e);
                    self.page.ui.help = false;
                    self.set_box(&t, at);
                }
            }
            Hover::Suggest(i) => self.take_suggestion(i),
            _ => {}
        }
        self.page.touch();
    }

    /// Suggestion `i` replaces the word it was made for.
    fn take_suggestion(&mut self, i: usize) {
        let text = self.page.field.text().to_string();
        let Some(s) = self.page.ui.suggest.take() else { return };
        self.page.ui.highlight = None;
        if let Some((t, at)) = search_query::take(&text, &s, i) {
            self.set_box(&t, at);
        }
    }

    /// Gives the open Search menu (a chip's options, the saved searches, "Search in") an event;
    /// true when it took it. While it is open it is a popup: the pointer and the keys are its.
    fn search_popup_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        if !self.page.on_search() {
            return false;
        }
        let Some((_, menu)) = &mut self.page.ui.menu else { return false };
        let mut chosen = None;
        match event {
            Event::PointerMove { x, y } => {
                self.pointer = (*x, *y);
                let _ = menu.route_pointer(*x, *y);
                cx.set_cursor(Cursor::Default);
            }
            Event::Press { x, y, button: Button::Left, .. } => match menu.click(*x, *y) {
                submenu::Outcome::Chosen(c) => chosen = Some(c),
                submenu::Outcome::Outside | submenu::Outcome::Close => {
                    self.page.ui.close_menu();
                    cx.forget_click();
                }
                _ => {}
            },
            Event::Press { .. } => {
                self.page.ui.close_menu();
            }
            Event::Release { .. } | Event::Text(_) | Event::MenuKey { .. } => {}
            Event::Wheel { dy, .. } => {
                let _ = menu.route_wheel(self.pointer.0, self.pointer.1, *dy);
            }
            Event::Key(k) => match k.name {
                Some(KeyName::Escape) => {
                    self.page.ui.close_menu();
                }
                Some(KeyName::Up) => menu.step(false),
                Some(KeyName::Down) => menu.step(true),
                Some(KeyName::Enter | KeyName::Space) if !k.repeat => chosen = menu.chosen(),
                _ => {}
            },
            _ => return false,
        }
        if let Some(c) = chosen {
            self.page.ui.close_menu();
            match c {
                search_ui::Pop::Chip(k, i) => self.chip_pick(k, i),
                search_ui::Pop::Saved(act) => self.saved_pick(act),
                search_ui::Pop::Drive(root, on) => self.set_search_drive(root, on),
                search_ui::Pop::Nothing => {}
            }
            self.watch_search_reads(cx);
        }
        self.page.touch();
        cx.request_redraw_all();
        true
    }

    /// A key in the search box while suggestions may show: Up, Down, Enter, Tab and Esc may be
    /// theirs (`search_query::box_key`, as the WinUI front end's). True when the list took it.
    fn suggest_key(&mut self, name: KeyName, l: &page::Lay) -> bool {
        use search_query::BoxKey;
        let code = match name {
            KeyName::Enter => 13,
            KeyName::Down => 40,
            KeyName::Up => 38,
            KeyName::Tab => 9,
            KeyName::Escape => 27,
            _ => return false,
        };
        // the keys reach only the suggestions the list has room to show
        let open = self.page.ui.suggest.as_ref().map_or(0, |s| s.items.len().min(page::suggest_room(l)));
        match search_query::box_key(code, open, self.page.ui.highlight) {
            BoxKey::Highlight(h) => self.page.ui.highlight = h,
            BoxKey::Take(i) => self.take_suggestion(i),
            BoxKey::Close => {
                self.page.ui.suggest = None;
                self.page.ui.highlight = None;
            }
            BoxKey::Results => {
                // Enter or Down with none lit: the list closes, the search is used, and the box's own key goes on
                self.page.ui.suggest = None;
                self.page.ui.highlight = None;
                self.note_search();
                return false;
            }
            BoxKey::Pass => return false,
        }
        self.page.touch();
        true
    }

    /// Lets go of every held press without acting: the window lost the keyboard in the middle
    /// of it, or the scale changed, and no release is coming. Everything the page holds that
    /// can hold a press is in the list; the table is called by hand, as the toolkit says.
    fn let_go(&mut self, cx: &mut Cx<'_, Msg>) {
        self.let_go_presses();
        cx.request_redraw_all();
    }

    /// [`let_go`](Self::let_go) without the redraw: the shown tab's body lets go of its own
    /// presses too (a scroll bar's drag, a title or an edge of its table held).
    fn let_go_presses(&mut self) {
        if let Some(wizard) = &mut self.setup_wizard {
            wizard.cancel_press();
        }
        if let Some(offer) = &mut self.setup_offer {
            offer.cancel_press();
        }
        let p = &mut self.page;
        press::let_go_all(&mut [&mut p.field, &mut p.input, &mut p.filter, &mut p.filter_input, &mut p.header.drive, &mut self.bar, &mut p.armed]);
        p.table.cancel();
        p.map.cancel_gesture();
        if let Some(card) = &mut p.help_card {
            card.cancel_press();
        }
        if let Some(rename) = &mut p.rename {
            rename.release_presses();
        }
        if let Some(m) = p.deleting.modals.front_mut() {
            m.ui().armed = None;
        }
        p.delete_card.armed = false;
        p.delete_bar.cancel();
        if let Some(bar) = &mut p.update_bar {
            bar.cancel_press();
        }
        self.pending_map_reveal = None;
        self.map_press_due = None;
        self.header_down = false;
        if let Some(body) = p.slots.get_mut(p.tab).and_then(|s| s.body()) {
            body.let_go();
        }
    }

    fn record_pointer(&mut self, event: &Event) {
        if let Event::PointerMove { x, y } = *event {
            self.pointer = (x, y);
        }
    }

    /// The scroll bar's view of the rows, and its bars, for the toolkit's bar pointer.
    fn bars(&self, area: Rect) -> (Viewport, mdshared_ui::scroll::Bars) {
        // the help list over the results has its own bar; the results' is not there to drag
        let rows = if self.page.on_search() && self.page.help_shown() { self.page.help_rows(area) } else { self.page.rows(area) };
        let mut vp = Viewport::new((0.0, f64::from(rows.content())), (0.0, f64::from(rows.view)));
        vp.offset.1 = f64::from(rows.scroll);
        (vp, (rows.thumb(area), None))
    }

    /// The scroll bar moved the list to `to`: the help list's, or the results'.
    fn bar_scrolled(&mut self, to: f32) {
        if self.page.on_search() && self.page.help_shown() {
            self.page.ui.help_scroll = to;
        } else {
            self.page.scroll = to;
        }
    }

    /// Windows said its colours or theme changed: its accent palette is read again.
    fn accent_changed(&mut self) {
        if look::refresh_windows_palette() {
            self.page.refresh_colors();
        }
    }

    fn theme(&mut self, cx: &mut Cx<'_, Msg>, dark: bool) {
        // a Light or Dark pick holds against the system's changes
        let dark = if self.mode == 0 { dark } else { self.mode == 2 };
        let hc = cx.high_contrast();
        if dark != self.page.dark || hc != self.page.high_contrast {
            self.page.set_theme(dark, hc);
            cx.set_dark(dark);
            cx.request_redraw_all();
        }
    }

    /// The results table's columns changed (a width, the sort, the order, a hidden one): saved.
    /// Kept in the page's copy too, as the views' columns are: a Settings Save later puts back
    /// the window's copy of the keys it did not write, which is then this layout.
    fn save_table(&mut self) {
        self.keep(page::TABLE_KEY, self.page.table.to_setting());
    }

    /// Writes `key` into the settings file, through the window's one writer (made the first time
    /// it is needed). Nothing in a timing run.
    fn write_setting(&mut self, key: &'static str, value: String) {
        if key == "searchHistory" {
            self.set_keep_history(value == "1");
            return;
        }
        self.settings_applied.insert(key, settings_data::next_save_sequence());
        if !self.saves {
            return;
        }
        self.settings_writer().set(key, value);
    }

    /// The window's one settings writer, made the first time it is needed.
    #[cfg(test)]
    fn settings_writer(&mut self) -> &SettingsWriter {
        let writer = self.writer.as_ref().expect("settings tests must install a fixture writer before writing");
        writer.track_tab(&self.last_tab);
        writer
    }

    #[cfg(not(test))]
    fn settings_writer(&mut self) -> &SettingsWriter {
        let proxy = self.proxy.clone();
        let writer = self.writer.get_or_insert_with(|| {
            SettingsWriter::spawn(save_settings_file, move |why| {
                if let Some(proxy) = &proxy {
                    proxy.send(Msg::Said(Err(why)));
                }
            })
        });
        writer.track_tab(&self.last_tab);
        writer
    }

    /// How the Settings page's Save writes the user's settings: through the window's one writer,
    /// in its turn, so a change a menu asked for before the Save is written before it and can
    /// never land after it and undo it. Unstamped, as every save of this front end. None in a
    /// run that writes no settings.
    pub(crate) fn draft_writer(&mut self) -> Option<settings_data::Writer> {
        self.draft_writer_with(Settings::save_unstamped, SETTINGS_FLUSH)
    }

    /// [`draft_writer`](Self::draft_writer) with the save given (a test's temp file).
    fn draft_writer_with(&mut self, save: impl Fn(&mut Settings) -> std::io::Result<()> + Clone + Send + 'static, most: Duration) -> Option<settings_data::Writer> {
        if !self.saves {
            return None;
        }
        let writer = self.settings_writer().clone();
        let post = self.post.clone();
        let path = self.history_store.disk_path().map(Path::to_path_buf);
        let alert_task = self.alert_task.clone();
        Some(Box::new(move |staged, attempt| writer.write_now((staged, attempt), save.clone(), most, post.clone(), path.clone(), alert_task.clone())))
    }

    /// Closes the window, the place it has now saved first. A scan still reading is stopped.
    /// What an update step asked of the window: close it (the new Sprawl was started, or the
    /// update handed to a copy without administrator rights), hide it while Setup runs (its
    /// place and the settings kept first, as 1.0.16 keeps them), show it again when Setup
    /// failed, or finish closing once Setup has started the new Sprawl. True when the window is
    /// closing.
    fn update_effect(&mut self, cx: &mut Cx<'_, Msg>, effect: update_steps::Effect) -> bool {
        use update_steps::Effect;
        match effect {
            Effect::None => false,
            Effect::Quit => {
                self.quit_window(cx);
                true
            }
            Effect::Hide => {
                let place = self.saves.then(|| self.place.capture_now(cx.window())).flatten();
                self.update_saves_before(&Effect::Hide, place);
                cx.hide_window();
                false
            }
            Effect::Show => {
                cx.show_window();
                self.resume_mcp();
                false
            }
            Effect::Exit => {
                // everything was kept when the window hid: Setup has started the new Sprawl, so
                // this copy only exits (1.0.16 exits there), writing nothing over the new one's
                self.update_saves_before(&Effect::Exit, None);
                self.exit_window(cx);
                true
            }
        }
    }

    /// What is kept before an update step's effect: before the window hides for Setup, every
    /// save a close makes (its place, the settings, an export, history saves, the memory), as
    /// 1.0.16 keeps them then; before the exit that follows a Setup that ended well, nothing.
    pub(crate) fn update_saves_before(&mut self, effect: &update_steps::Effect, place: Option<String>) {
        if *effect == update_steps::Effect::Hide {
            self.save_before_leaving(place, SETTINGS_FLUSH, |_| {});
        }
    }

    fn quit_window(&mut self, cx: &mut Cx<'_, Msg>) {
        if self.defer_picker_close(PickerClose::Quit) {
            return;
        }
        // a clean-up running is asked about first, as the WinUI front end asks: stopped after
        // the item in hand, the window closes when it has (see `background`)
        // the question is modal to this window
        let owner = winicon::hwnd(cx.window());
        let mut ask = |title: &str, text: &str, button: &str| advisor_page::ask_dialog(owner, title, text, button);
        // a manual Delete running is asked about the same way (1.0.16's `ask_close`)
        if self.delete_hold_close(&mut ask) {
            cx.request_redraw_all();
            return;
        }
        if self.page.slots.iter_mut().any(|s| s.hold_close(&mut ask)) {
            // what a body that kept the window open says goes in the footer, whatever tab is on
            self.take_said();
            cx.request_redraw_all();
            return;
        }
        let place = self.saves.then(|| self.place.capture_now(cx.window())).flatten();
        self.quit(place, SETTINGS_FLUSH, |note| {
            if let Some(note) = note {
                rfd::MessageDialog::new().set_level(rfd::MessageLevel::Warning).set_title("Sprawl").set_description(note).set_buttons(rfd::MessageButtons::Ok).show();
            }
            cx.exit();
        });
    }

    fn exit_window(&mut self, cx: &mut Cx<'_, Msg>) {
        if !self.defer_picker_close(PickerClose::Exit) {
            cx.exit();
        }
    }

    fn quit(&mut self, place: Option<String>, memory_limit: Duration, finish: impl FnOnce(Option<String>)) {
        self.pause_mcp();
        self.mcp = None;
        self.save_before_leaving(place, memory_limit, finish);
    }

    fn pause_mcp(&mut self) -> bool {
        self.mcp.as_mut().is_none_or(mcp_bridge::Bridge::stop)
    }

    fn resume_mcp(&mut self) {
        if let Some(bridge) = &mut self.mcp { bridge.start(); }
    }

    fn save_before_leaving(&mut self, place: Option<String>, memory_limit: Duration, finish: impl FnOnce(Option<String>)) {
        if let Some(job) = &self.page.header.job {
            job.progress.cancel();
        }
        if let Some(value) = place {
            self.write_setting(PLACE_KEY, value);
        }
        if self.saves && self.last_tab.pending() {
            self.settings_writer().save_tab();
        }
        // every setting asked for is written before the window goes, and a CSV export being
        // written is finished, each waited for a while; what was not is said before the window
        // goes (the footer goes with it)
        finish(self.finish_quit(memory_limit));
    }

    fn finish_quit(&mut self, memory_limit: Duration) -> Option<String> {
        let flushed = self.writer.as_ref().map_or(Ok(()), |w| w.flush(SETTINGS_CLOSE_WAIT));
        let export_done = self.export.take().is_none_or(|export| finished_within(&export, EXPORT_WAIT));
        let until = Instant::now() + self.snapshot_wait;
        // all against the one deadline: once it has passed, the rest are only looked at
        let save_done = std::mem::take(&mut self.snapshot_saves).iter()
            .all(|job| finished_within(job, until.saturating_duration_since(Instant::now())));
        // a Clear History still deleting: its store keeps every chain readable if it is cut off
        self.keep_history_clears();
        let clear_until = Instant::now() + self.clear_wait;
        let clear_done = std::mem::take(&mut self.history_clears).iter()
            .all(|job| finished_within(job, clear_until.saturating_duration_since(Instant::now())));
        let cleared = (!clear_done).then(|| "Clear History was still deleting snapshots; some may be left.".to_string());
        let memory = self.page.slots.get_mut(page::CLEANERS_TAB).and_then(|slot| slot.body())
            .and_then(|body| body.flush_memory(memory_limit).err());
        let lines: Vec<_> = [close_note(flushed, export_done, save_done), cleared, memory, self.setup_close_warning.take()].into_iter().flatten().collect();
        (!lines.is_empty()).then(|| lines.join("\n\n"))
    }

    /// The Settings page's History on disk workers, kept by the window (the page may go first).
    pub(crate) fn keep_history_clears(&mut self) {
        if let Some(sp) = self.settings_open.as_mut() {
            // a count is not waited for: it deletes nothing
            self.history_clears.extend(std::mem::take(&mut sp.draft.history.clears));
        }
        self.history_clears.retain(|j| !j.is_finished());
    }

    /// `why` while a clean-up or an uncompress runs (no scan starts, no Windows menu opens),
    /// else None.
    fn file_op_refusal(&self, why: &'static str) -> Option<&'static str> {
        (self.delete_file_op || self.page.deleting.is_running() || self.page.slots.iter().any(|s| s.file_op_running())).then_some(why)
    }

    /// Between events (a worker's wake): each body's clean-up progress and end taken in, the
    /// scan brought up to date with what a clean-up removed, and the window closed when a
    /// clean-up asked to stop for a close has stopped.
    fn background(&mut self, cx: &mut Cx<'_, Msg>) {
        let (close, overwrite) = self.take_background(Some(cx));
        if let Some(change) = overwrite {
            self.reread_after_mutation(cx, change.scan, change.targets, &change.areas, change.uncertain);
        }
        self.settle_background(close, |next, out| next.settings_outcome(cx, out));
    }

    /// Refresh Settings after worker changes and review any request to finish closing.
    fn settle_background(&mut self, close: bool, effect: impl FnOnce(&mut Self, settings_page::Outcome)) {
        if !close && self.settings_open.is_some() {
            let status = self.community_status();
            if let (Some(sp), Some(status)) = (&mut self.settings_open, status) {
                sp.refresh_community_status(status);
            }
        }
        self.close_after_operation(close, effect);
    }

    /// Poll file workers and apply cleanup observations. Return a request to finish closing
    /// and any overwrite changes that need freshness rereads first.
    fn take_background(&mut self, cx: Option<&mut Cx<'_, Msg>>) -> (bool, Option<overwriting::Change>) {
        let mut rescans = Vec::new();
        // the manual Delete's check and run first (its rescans go in as it ends)
        let (mut close, overwrite) = self.delete_background(cx);
        for slot in &mut self.page.slots {
            let b = slot.background();
            // what a clean-up changed goes into the scan it ran on only: one that replaced it
            // has its own reading of those folders
            if rescans_for(b.rescans_scan, self.page.scan_id) {
                rescans.extend(b.rescans);
            }
            close |= b.close;
        }
        // a close a body called off (an Uncompress that failed meanwhile): said whichever tab
        // is shown
        if self.take_said() {
            close = false;
        }
        if !rescans.is_empty() {
            // A clean-up's observation supersedes any shell rereads still in flight.
            self.page.rereads.supersede(Instant::now());
            self.apply_rescans(&rescans);
        }
        (close, overwrite)
    }

    /// What the bodies ask the window to say ([`tabs::Body::take_said`]), in the footer, which
    /// every tab shows. True when one said something.
    fn take_said(&mut self) -> bool {
        let mut said = false;
        for slot in &mut self.page.slots {
            if let Some(s) = slot.take_said() {
                self.page.said = Some(s);
                said = true;
            }
        }
        said
    }

    /// After a clean-up: each path it took as it is now (read again, or None when gone) goes
    /// into the whole scan (the WinUI front end's `apply_rescans`); the views and the Advisor
    /// get the new scan, and a filter on is made again from it.
    fn apply_rescans(&mut self, rescans: &[(PathBuf, Option<sprawl_core::Tree>)]) {
        let Some(whole) = self.page.tree.as_ref() else { return };
        let mut t = (**whole).clone();
        if !sprawl_shell::tree_edit::apply_rescans(&mut t, rescans) {
            return;
        }
        self.publish_rescanned_tree(t);
    }

    fn publish_rescanned_tree(&mut self, t: Tree) {
        self.page.tree = Some(Arc::new(t));
        self.page.rereads.unpublished_patch = true;
        if self.page.filtered.is_some() || self.page.filtering.is_some() {
            self.scan_pending = true;
            self.page.places_changed();
            self.invalidate_search();
            self.apply_filter(true);
        } else {
            self.tree_changed();
            self.facts_follow_view();
        }
    }

    /// Shows tab `i`.
    fn show_tab(&mut self, cx: &mut Cx<'_, Msg>, i: usize) {
        self.show_tab_at(cx.now(), i);
        if self.page.on_search() {
            self.open_search_places();
            self.watch_search_reads(cx);
        }
    }

    fn configure_benchmark(&mut self, folder: PathBuf, out: PathBuf) {
        self.saves = false;
        self.profile = false;
        self.history_store = search_ui::HistoryStore::Memory(Vec::new());
        self.page.map.history_source = map::HistorySource::Fixture(None);
        self.bench = Some(Box::new(map_bench::Bench::new(folder, out)));
    }

    fn set_launch_query(&mut self, query: Option<&str>) {
        self.query_given = query.is_some();
        if let Some(query) = query {
            self.page.field.field_mut().set_text(query);
            self.page.ui.reads = sprawl_shell::search_reads::reads_for(query, SystemTime::now(), None, &Default::default());
        }
    }

    fn apply_startup_settings(&mut self, settings: &Settings, now: Instant) -> Option<Source> {
        self.page.apply_settings(settings);
        let live = self.profile && self.saves && !self.time && self.bench.is_none();
        self.page.welcome.set_admin_prompt(live, live && (self.elevate.is_elevated)());
        // Move the old name's entry and refresh preview paths before reading the tick.
        self.explorer_menu_migration_pending = true;
        self.read_explorer_menu();
        // "Always run as administrator" is on but this copy may not elevate: why, and the offer to
        // install for all users, at start (1.0.16's `ADMIN_REFUSED`)
        if settings.bool("oAlwaysAdmin") == Some(true) && !(self.elevate.is_elevated)() && !(self.elevate.may_elevate)() {
            self.show_help_card(help::Content::AllUsers);
        }
        if self.bench.is_some() {
            return self.bench_begin(now).map(Source::Folder);
        }
        // a timing run, a query and a run that closes by itself search the given places; the
        // folders of any other run are scanned (several together, in one tree) and open Tree View
        let search_places = self.time || self.seconds.is_some() || self.query_given;
        let folder = !search_places && !self.folders.is_empty();
        let tab = if search_places {
            page::SEARCH_TAB
        } else {
            let choice = sprawl_shell::navigation::start_choice(settings.num("startTab"));
            // a restart as administrator from the Advisor opens it again, with the ticks it
            // carried waiting for the new scan's first report (1.0.16: only with a folder)
            let restart = folder.then(|| self.advisor_restart.take()).flatten();
            let advisor_restart = restart.is_some();
            if let Some((ticks, left)) = restart {
                if let Some(body) = self.page.slots.get_mut(page::ADVISOR_TAB).and_then(|s| s.body()) {
                    body.carry_over(ticks, left);
                }
            }
            let id = sprawl_shell::navigation::start_tab(choice, settings.get("lastTab"), folder, advisor_restart);
            sprawl_shell::navigation::START_TABS.iter().position(|&tab| tab == id).unwrap_or(page::TREE_TAB)
        };
        self.show_tab_at(now, tab);
        self.remember_tab();
        if folder { Source::from_picks(std::mem::take(&mut self.folders)) } else { None }
    }

    /// A `--map-times` run's start, at `now`: Tree View shown (the map lies under its panes, and
    /// the window opens on Search) and the map's frames timed. The folder to scan, when it is one.
    fn bench_begin(&mut self, now: Instant) -> Option<PathBuf> {
        let folder = self.bench.as_ref()?.folder();
        self.show_tab_at(now, page::TREE_TAB);
        self.page.map.shown = true;
        self.page.map.times = Some(Vec::new());
        Some(folder)
    }

    /// [`show_tab`](Self::show_tab) at `now`.
    fn show_tab_at(&mut self, _now: Instant, i: usize) {
        if i <= page::ABOUT_TAB && i != self.page.tab {
            // a Delete's check before its question is for the picks of the tab left
            self.delete_cancel_check();
            // the picks made on the tab go with it (a lost keyboard only lets go of presses)
            if let Some(body) = self.page.slots.get_mut(self.page.tab).and_then(|s| s.body()) {
                body.leave();
            }
            self.pending_tree_reveal = None;
            self.pending_map_reveal = None;
            self.map_press_due = None;
            self.page.tab = i;
            self.page.welcome.focused = None;
            if i == page::ABOUT_TAB {
                self.page.about_scroll = help::Scroll::default();
            }
            self.remember_tab();
            self.page.col_menu = None;
            self.page.row_menu = None;
            self.page.ui.close_menu();
            self.page.map.menu = None;
            self.page.hover = None;
            // the boxes' edit menus close too: one left open would take the keys over the new tab
            self.page.input.close_menu();
            self.page.filter_input.close_menu();
            // a tab with a table of its own has the keyboard on it at once; Search's box takes
            // it back, and the filter box keeps it while it is being typed in
            // (a filter box is not on Search: its tab never keeps the focus there)
            if self.page.focus != Focus::Filter || i == page::SEARCH_TAB {
                let table = self.page.slots.get(i).is_some_and(|s| s.is_built());
                self.page.focus = if table { Focus::Rows } else { Focus::Field };
            }
        }
    }

    fn remember_tab(&mut self) {
        if let Some(&id) = sprawl_shell::navigation::START_TABS.get(self.page.tab) {
            if self.page.settings.get("lastTab") != Some(id) {
                self.page.settings.remember("lastTab", id);
                self.last_tab.remember(id);
            }
        }
    }

    /// The window's title follows the scan on screen, as the WinUI front end's `scan_title`.
    fn set_title(&mut self, cx: &mut Cx<'_, Msg>, root: Option<&Path>) {
        cx.set_title(&self.title_for(root));
    }

    fn title_for(&mut self, root: Option<&Path>) -> String {
        if let Some(root) = root {
            self.page.title = format!("[{}]  -  Sprawl", root.display());
            format!("[{}] - Sprawl", root.display())
        } else {
            self.page.title = page::TITLE.into();
            page::TITLE.into()
        }
    }

    /// Starts reading `source`. A scan already reading is stopped first, and this one starts
    /// when it has (the WinUI front end's `pending_scan`).
    fn start_scan(&mut self, cx: &mut Cx<'_, Msg>, source: Source) {
        if let Some(subject) = self.begin_scan(source) {
            self.set_title(cx, Some(&subject));
        }
    }

    /// [`start_scan`](Self::start_scan) but the window's title: the scan's subject when one
    /// started.
    fn begin_scan(&mut self, source: Source) -> Option<PathBuf> {
        // a new scan would replace the tree a clean-up is checking and reading again (1.0.16's
        // `start`)
        if let Some(why) = self.file_op_refusal(advisor_page::WHY_SCAN_BUSY) {
            self.page.said = Some(why.into());
            return None;
        }
        if let Some(job) = &self.page.header.job {
            job.progress.cancel();
            self.pending = Some(source);
            self.page.header.status = "Stopping the previous scan before switching source...".into();
            return None;
        }
        let proxy = self.proxy.clone()?;
        self.page.rereads.supersede(Instant::now());
        self.scan_gen += 1;
        self.scan_skips.clear();
        self.csv_saved = None;
        let gen = self.scan_gen;
        let subject = match &source {
            Source::Folder(p) | Source::Csv(p) => p.clone(),
            Source::Welcome(target) => target.path.clone(),
            Source::RowFolder(row) => row.named_path().to_path_buf(),
            Source::Folders(_) => PathBuf::from(sprawl_core::MULTIPLE),
        };
        // the folders Settings > Scanning says to skip, read as the WinUI front end's
        // start_scan reads them, each time a scan starts: on the worker, before the walk
        let progress = Progress::new();
        let swapping = proxy.clone();
        let volume_path = (!matches!(source, Source::Csv(_) | Source::Folders(_))).then(|| subject.clone());
        let drive = volume_path.as_deref().and_then(map::scan_drive);
        let known_space = drive.as_deref().and_then(|root| self.known_scan_space(root));
        self.page.map.scan_started(drive.as_deref().map(Path::new), known_space, drives::disk_space);
        let csv_path = matches!(source, Source::Csv(_)).then(|| subject.clone());
        let combined = if let Source::Folders(paths) = &source { Some(paths.clone()) } else { None };
        let read = self.scan_worker(source, progress.clone(), move |own, skips| {
            swapping.send(Msg::Skipping(gen, own, skips));
        });
        let report = proxy.clone();
        let read = move || {
            let result = read();
            if let Some(saved) = csv_path.filter(|_| result.is_ok()).and_then(|p| std::fs::metadata(p).ok()?.modified().ok()) {
                report.send(Msg::CsvSaved(gen, saved));
            }
            result
        };
        // the read's completion is stamped with the volume it was read from (Search places; a
        // mapped network letter too); the window's title is set by `start_scan`, which has the
        // context
        if let Some(paths) = combined {
            std::thread::spawn(move || proxy.send(Msg::Scanned(gen, scan_with_combined_volumes(&paths, read, drives::scan_stamp))));
        } else {
            spawn_scan_read(Poster::Host(proxy), gen, volume_path.clone(), read, move || volume_path.as_deref().and_then(drives::scan_stamp));
        }
        self.page.header.job = Some(Job { subject: subject.clone(), progress, started: Instant::now() });
        self.page.said = None;
        Some(subject)
    }

    fn scan_worker<S: FnOnce(Arc<Progress>, Vec<PathBuf>) + Send>(&self, source: Source, progress: Arc<Progress>, swap: S) -> impl FnOnce() -> std::io::Result<Tree> + Send + use<S> {
        self.scan_worker_with(source, progress, swap, sprawl_advisor::exclusions::configured)
    }

    fn scan_worker_with<S: FnOnce(Arc<Progress>, Vec<PathBuf>) + Send, E: FnOnce() -> Vec<PathBuf> + Send>(&self, source: Source, progress: Arc<Progress>, swap: S, exclusions: E) -> impl FnOnce() -> std::io::Result<Tree> + Send + use<S, E> {
        // a benchmark, or a run sealed from the user's profile (`--seconds`, `--time-first-paint`),
        // reads no settings file: nothing is skipped
        let sealed = self.bench.is_some() || !self.profile;
        scan_reader(source, move || if sealed { Vec::new() } else { exclusions() }, progress, swap)
    }

    /// A scan is asked for: its request number. Whatever was asked before and is still being
    /// worked out (a folder looked up for "Scan here", a dialog) is stale from now on.
    fn ask_scan(&mut self) -> u64 {
        self.scan_ask += 1;
        self.scan_ask
    }

    /// Whether the answer to scan request `ask` may start a scan: no newer request, nor Stop,
    /// came since it was asked.
    fn scan_answer(&self, ask: u64) -> bool {
        ask == self.scan_ask
    }

    fn scan_here_answer(&mut self, ask: u64, folder: Result<RowPath, String>) -> Option<RowPath> {
        if !self.scan_answer(ask) {
            return None;
        }
        match folder {
            Ok(row) => Some(row),
            Err(why) => {
                self.refuse(why);
                None
            }
        }
    }

    /// File > Stop Scan, Esc, and Stop: the scan reading is told to stop, and a scan asked for
    /// and still being worked out will not start.
    fn stop_scan(&mut self) {
        self.ask_scan();
        self.pending = None;
        if let Some(job) = &self.page.header.job {
            job.progress.cancel();
            self.page.header.status = "Stopping...".into();
        }
    }

    /// Scan `gen` reports on `own` from now on (its folders to skip were read): the header
    /// follows it and Stop reaches it. A Stop pressed meanwhile is passed on.
    fn skipping(&mut self, gen: u64, own: Arc<Progress>, skips: Vec<PathBuf>) {
        if gen != self.scan_gen {
            return;
        }
        if let Some(job) = &mut self.page.header.job {
            if job.progress.is_cancelled() {
                own.cancel();
            }
            job.progress = own;
            self.scan_skips = skips;
        }
    }

    /// A scan ended: the tree goes on screen and the cards say how it went, or the scan on
    /// screen stays and the status line says why there is no new one.
    /// What runs now, as the window's state says: the activity pill's input. Reads nothing from
    /// disk and starts or stops nothing.
    fn running(&self) -> sprawl_shell::jobs::Running {
        let page = &self.page;
        let mut r = sprawl_shell::jobs::Running {
            scan: page.header.job.as_ref().map(|j| j.subject.file_name().map_or_else(|| j.subject.display().to_string(), |n| n.to_string_lossy().into_owned())),
            filtering: page.filtering.is_some(),
            // a sort of the results is a search here: the last sort asked for, still running
            sorting: page.searching && self.sort_gen == Some(self.gen),
            names: self.scan_pending,
            drives: page.more.reading_now().into_iter().chain(page.reading.iter().cloned()).collect(),
            ..Default::default()
        };
        for tab in [page::ADVISOR_TAB, page::CLEANERS_TAB] {
            if let Some(slot) = page.slots.get(tab) {
                slot.jobs(&mut r);
            }
        }
        r
    }

    /// The activity pill reads what runs now. True when what it shows changed.
    fn activity_poll(&mut self, now: Instant) -> bool {
        let running = self.running();
        self.page.activity.poll(&running, now)
    }

    fn poll_activity_damage(&mut self, now: Instant, l: &page::Lay, active: bool) -> impl Iterator<Item = Rect> + use<> {
        let was_open = self.page.activity.open;
        let old_pill = self.page.activity.pill;
        let old_list = self.page.activity.list_damage();
        if !self.activity_poll(now) {
            return [None; 5].into_iter().flatten();
        }
        let new_pill = self.page.activity_pill_rect(l).filter(|_| self.page.activity.shown());
        // With the last popup gone, the focused field can draw its caret again and the setup
        // offer can reappear. A steady caret will not schedule a frame of its own.
        let (field, offer) = if was_open && !self.popup_open() {
            let field = if !active {
                None
            } else if self.typing_box() {
                Some(self.main_box_rect(l))
            } else {
                self.body_box(false)
            };
            let offer = self.setup_offer.as_ref().filter(|_| self.settings_refused().is_none())
                .map(|offer| offer.paint_bounds(l.title.w, l.foot.bottom()));
            (field, offer)
        } else {
            (None, None)
        };
        [Some(old_pill).filter(|r| r.w > 0.0), new_pill.filter(|r| *r != old_pill), old_list, field, offer].into_iter().flatten()
    }

    fn clear_caption_hover(&mut self, event: &Event, w: f32) -> Option<Hover> {
        let left_caption = match *event {
            Event::Focus(false) | Event::PointerLeave => true,
            Event::PointerMove { x, y } => !Rect::new(0.0, 0.0, w, chrome::TITLE_H).contains(x, y),
            _ => false,
        };
        self.page.hover.take_if(|hover| left_caption && matches!(hover, Hover::Caption(_)))
    }

    fn set_hover(&mut self, cx: &mut Cx<'_, Msg>, hover: Option<Hover>) {
        let before = std::mem::replace(&mut self.page.hover, hover);
        self.redraw_hover(cx, before);
    }

    fn redraw_hover(&self, cx: &mut Cx<'_, Msg>, before: Option<Hover>) {
        let after = self.page.hover;
        if before == after {
            return;
        }
        if let Some(buttons) = caption_hover_damage(cx.size().0, [before, after]) {
            for button in buttons.into_iter().flatten() {
                cx.request_redraw(button);
            }
        } else {
            cx.request_redraw_all();
        }
    }

    /// Starts, restarts or ends the folder watcher so it matches the window: Live Change Pulses
    /// is on, a scan of a folder (not a CSV) is on screen and none is running. The watcher only
    /// reads the folder's changes, and it ends when it is dropped (the scan replaced, the switch
    /// off, the window closed).
    fn watch_sync(&mut self) {
        let want = self.page.tree.as_ref()
            // the map-measuring run has no use for it, and nothing in it may change meanwhile
            .filter(|_| self.page.header.job.is_none() && self.bench.is_none())
            .filter(|_| self.page.settings.bool("oPulses").unwrap_or(true))
            .and_then(|t| sprawl_shell::watch::watchable(t))
            .map(|root| (root, self.page.scan_id));
        if want.is_none() || self.watch_failed != want {
            // a failure is forgotten once the scan or the folder is another
            self.watch_failed = None;
        }
        if self.watching.as_ref().map(|(r, id, _)| (r.clone(), *id)) == want || (want.is_some() && want == self.watch_failed) {
            self.drop_own_when_unwatched();
            return;
        }
        self.watching = None;
        self.changes = 0;
        let Some((root, id)) = want else { return self.drop_own_when_unwatched() };
        let wake = self.post.clone().map(|post| {
            let asked = self.changes_asked.clone();
            Arc::new(move || {
                if !asked.swap(true, Ordering::SeqCst) {
                    post.send(Msg::Changed);
                }
            }) as sprawl_shell::watch::Wake
        });
        self.watching = sprawl_shell::watch::Watcher::start_with(&root, wake).map(|w| (root.clone(), id, w));
        if self.watching.is_none() {
            self.watch_failed = Some((root, id));
        }
        self.drop_own_when_unwatched();
    }

    /// With nothing watched there are no changes to tell from Sprawl's own deletes, so what the
    /// tabs hand over about them is let go (it would only pile up).
    fn drop_own_when_unwatched(&mut self) {
        if self.watching.is_some() {
            return;
        }
        for tab in [page::ADVISOR_TAB, page::CLEANERS_TAB] {
            if let Some(body) = self.page.slots.get_mut(tab).and_then(|s| s.body()) {
                drop(body.take_own_deletes());
            }
        }
        self.own_deletes = Default::default();
    }

    /// Pulses the map where files changed since the last taking, as 1.0.16's `drain_changes`:
    /// at most 400 different paths a time, none that Sprawl's own clean-up is deleting, none
    /// while the map shows a scan's live picture. The footer counts them.
    ///
    /// True when more may still wait (the cap was reached): the caller takes again soon.
    fn drain_changes(&mut self, now: Instant) -> bool {
        self.changes_at = Some(now);
        let Some((root, _, w)) = &self.watching else { return false };
        let (seen, more) = sprawl_shell::watch::drain_more(&w.rx);
        let root = root.clone();
        // what did not fit the watcher's queue is counted only, and only below
        let lost = w.dropped();
        // what Sprawl's own clean-ups are deleting aren't changes from outside
        for tab in [page::ADVISOR_TAB, page::CLEANERS_TAB] {
            if let Some(body) = self.page.slots.get_mut(tab).and_then(|s| s.body()) {
                for (paths, at) in body.take_own_deletes() {
                    self.own_deletes.add(paths, at);
                }
            }
        }
        let running = self.running().cleanup.is_some();
        self.own_deletes.retain(running, now);
        // an overflow cannot be told from Sprawl's own deletes (a clean-up of thousands of files),
        // so it is counted only when none are pending, and let go otherwise
        if !running && self.own_deletes.is_empty() {
            self.changes += lost;
        }
        let seen = self.own_deletes.from_outside(&root, seen);
        if seen.is_empty() || self.page.map.live.is_some() {
            return more;
        }
        let Some(tree) = self.page.map.tree().cloned() else { return more };
        for p in &seen {
            let n = sprawl_shell::watch::find(&tree, p);
            self.page.map.pulse(&tree, n);
        }
        self.changes += seen.len() as u64;
        self.page.said = Some(sprawl_shell::watch::changes_line(self.changes));
        more
    }

    fn scanned(&mut self, gen: u64, answer: ScanAnswer, effect: &mut impl FnMut(SearchEffect)) {
        if gen != self.scan_gen { return; }
        let Some(job) = self.page.header.job.as_ref() else { return };
        if answer.result.is_ok() && self.pending.is_none() && !job.progress.is_cancelled() {
            let unconfirmed = answer.volume.iter().chain(&answer.combined_volumes).find(|stamp| {
                let observed = answer.confirmed.get(&stamp.root).copied().unwrap_or(answer.observed);
                stamp.identity.is_some() && self.scan_observation_is_stale(stamp, observed)
            });
            if let Some(stamp) = unconfirmed {
                let stamp = stamp.clone();
                effect(SearchEffect::ConfirmScanVolume(gen, stamp.root.clone()));
                self.awaiting_scan_volume = Some((answer, stamp));
                return;
            }
        }
        self.awaiting_scan_volume = None;
        let job = self.page.header.job.take().unwrap();
        self.page.header.ended = true;
        let secs = job.started.elapsed().as_secs_f64();
        let ScanAnswer { root, volume, combined_volumes, confirmed, observed, result } = answer;
        let unstamped_root = root.map(|root| drives::VolumeStamp { root, identity: None, network: None });
        // Local drive inventory cannot confirm a network mapping. The scan worker checked
        // the UNC target around the read, and file copy rechecks it against that evidence.
        let mut current = true;
        for stamp in volume.as_ref().or(unstamped_root.as_ref()).into_iter().chain(combined_volumes.iter().filter(|s| s.identity.is_some())) {
            if stamp.network.is_none() {
                current &= self.observe_scan_volume(stamp, confirmed.get(&stamp.root).copied().unwrap_or(observed), effect);
            }
        }
        if let Some(source) = self.pending.take() {
            effect(SearchEffect::StartScan(source));
            return;
        }
        // A newer inventory cannot confirm or disprove a successful read with an unknown stamp.
        let readable = current || result.is_ok() && volume.as_ref().is_some_and(|stamp| stamp.identity.is_none());
        let result = if !readable {
            Err(std::io::Error::other("The drive changed during the scan"))
        } else if job.progress.is_cancelled() {
            Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "stopped"))
        } else { result };
        match result {
            Ok(tree) => {
                self.page.scan_volumes.single = volume;
                self.page.scan_volumes.combined = combined_volumes;
                let csv = tree.method == sprawl_core::ScanMethod::Csv;
                let root = if csv { tree.root_path.clone() } else { job.subject.clone() };
                let line = format!("Scan complete in {:.2} seconds ({})", secs, commands_logic::method_label(tree.method));
                self.page.header.status = line.clone().into();
                self.scan_line = Some(line);
                let hd = &mut self.page.header;
                hd.scanned = Some(Scanned::of(&tree, root.clone(), secs));
                let now = SystemTime::now();
                let began = now.checked_sub(job.started.elapsed()).unwrap_or(now);
                let when = if csv { self.csv_saved.map_or(began, |saved| saved.min(began)) } else { now };
                let skips = if csv { Vec::new() } else { std::mem::take(&mut self.scan_skips) };
                hd.set_scan_coverage(&tree, &job.progress, scan_is_elevated(), when, skips);
                // a CSV names any path it likes: a network one is not asked for its free space
                let remote = root.to_string_lossy().starts_with(r"\\");
                hd.space = None;
                if root != Path::new(sprawl_core::MULTIPLE) && !(csv && remote) {
                    effect(self.measure_space(root.clone()));
                }
                if let Some(tip) = scan_tip(tree.method, scan_is_elevated) {
                    self.page.said = Some(tip);
                }
                // when the scan began (a CSV: when its file was written, if earlier): a
                // clean-up leaves anything newer alone (the WinUI front end's `scan_began`)
                let taken = SystemTime::now();
                let began = taken.checked_sub(job.started.elapsed()).unwrap_or(taken);
                self.page.began = Some(if csv { std::fs::metadata(&job.subject).and_then(|m| m.modified()).map_or(began, |t| t.min(began)) } else { began });
                let tree = Arc::new(tree);
                let keep = self.saves && self.page.settings.bool("snapshots") == Some(true);
                if let Some(snapshot) = ScanSnapshot::new(&tree, taken, keep) {
                    effect(SearchEffect::SaveSnapshot(gen, snapshot));
                }
                self.page.map.taken = taken;
                self.page.tree = Some(tree);
                self.page.rereads.scan_replaced(&search_places::current_roots(self.page.tree.as_deref()), job.started);
                self.setup_after_scan();
                self.page.scan_id = gen;
                self.page.filtered = None;
                self.page.filtering = None;
                // with text in the filter box the views wait for its view of the new scan,
                // which is made right away; the whole scan is never shown under it
                self.page.held = !self.page.filter.text().trim().is_empty();
                effect(SearchEffect::Title(self.title_for(Some(&root))));
                self.tree_changed();
                if self.page.held {
                    self.apply_filter(true);
                }
                if sprawl_shell::navigation::open_advisor_after_scan(self.page.settings.num("afterScan"), job.progress.is_cancelled(), self.bench.is_some() || self.time || self.seconds.is_some()) {
                    self.show_tab_at(Instant::now(), page::ADVISOR_TAB);
                }
            }
            Err(e) => {
                if welcome_target_unavailable(&e) {
                    // An inventory already on its way might describe the device just refused.
                    self.inventory_at = Some(Instant::now());
                    self.page.said = Some(e.to_string());
                    effect(SearchEffect::DiscoverDrives);
                }
                let mut msg = if welcome_target_unavailable(&e) { e.to_string() } else if e.kind() == std::io::ErrorKind::Interrupted { "Scan stopped.".to_string() } else { format!("Scan failed: {e}") };
                let previous = self.page.header.scanned.as_ref().map(|s| s.root.clone());
                match previous {
                    Some(root) => {
                        msg += &format!(" Showing previous scan: {}.", root.display());
                        self.page.header.status = msg.into();
                        effect(SearchEffect::Title(self.title_for(Some(&root))));
                    }
                    None => {
                        self.page.header.status = msg.into();
                        effect(SearchEffect::Title(self.title_for(None)));
                    }
                }
            }
        }
    }

    /// The views' tree was replaced: every built body is told, and Search's answer, searched in
    /// the old one, is not acted on from now.
    fn clear_live_scan(&mut self) {
        self.page.rereads.scan_replaced(&[], Instant::now());
        self.page.scan_volumes.single = None;
        self.page.scan_volumes.combined.clear();
        self.page.tree = None;
        self.page.filtered = None;
        self.page.held = false;
        self.page.filtering = None;
        self.page.header.scanned = None;
        self.page.header.coverage = None;
        // a Details card open over the scan shows what is gone
        if matches!(self.page.help_card.as_ref().map(|card| &card.content), Some(help::Content::Coverage(_))) {
            self.page.help_card = None;
        }
        self.page.header.space = None;
        self.page.header.ask_space();
        self.scan_line = None;
    }

    fn scan_observation_is_stale(&self, stamp: &drives::VolumeStamp, observed: Instant) -> bool {
        !stamp.matches(&self.local_inventory) && (self.inventory_at.is_some_and(|time| observed < time) ||
            self.volume_observations.get(&stamp.root).is_some_and(|&time| observed < time))
    }

    fn confirm_scan_volume(&mut self, gen: u64, observed: Instant, stamp: Option<drives::VolumeStamp>, effect: &mut impl FnMut(SearchEffect)) {
        if gen != self.scan_gen { return; }
        let Some((mut answer, expected)) = self.awaiting_scan_volume.take() else { return };
        if stamp.as_ref() != Some(&expected) {
            let changed = stamp.filter(|s| s.root == expected.root).unwrap_or_else(|| drives::VolumeStamp { root: expected.root.clone(), identity: None, network: None });
            if let Some(slot) = answer.volume.iter_mut().chain(&mut answer.combined_volumes).find(|s| s.root == expected.root) {
                *slot = changed;
            }
            answer.result = Err(std::io::Error::other("The drive changed during the scan"));
            effect(SearchEffect::DiscoverDrives);
        }
        answer.confirmed.insert(expected.root, observed);
        self.scanned(gen, answer, effect);
    }

    fn observe_scan_volume(&mut self, stamp: &drives::VolumeStamp, observed: Instant, effect: &mut impl FnMut(SearchEffect)) -> bool {
        if self.scan_observation_is_stale(stamp, observed) { return false; }
        let known = stamp.matches(&self.local_inventory);
        self.volume_observations.entry(stamp.root.clone()).and_modify(|time| *time = (*time).max(observed)).or_insert(observed);
        if known { return true; }
        self.local_inventory.insert(stamp.root.clone(), stamp.identity.clone());
        let _ = self.page.more.drop_drive(&stamp.root);
        let before = self.page.places.len();
        self.page.places.retain(|p| p.volume.as_ref().is_none_or(|old| old.root != stamp.root || (stamp.identity.is_some() && old == stamp)));
        if self.page.scan_volumes.single.iter().chain(&self.page.scan_volumes.combined).any(|old| old.root == stamp.root && (old != stamp || stamp.identity.is_none())) {
            self.clear_live_scan();
            self.tree_changed();
        } else {
            if before != self.page.places.len() { self.refresh_saved_scans(); }
            self.other_search_places_changed();
        }
        effect(SearchEffect::DiscoverDrives);
        true
    }

    fn tree_changed(&mut self) {
        let patched = std::mem::take(&mut self.page.rereads.unpublished_patch);
        self.clear_mutation_wait_note();
        self.page.publish_tree(patched);
        self.read_scan_place();
    }

    fn dispatch_search_message(&mut self, view: &View, message: Msg, mut effect: impl FnMut(SearchEffect)) -> Option<Msg> {
        let message = self.search_message(view, message, |_, mode| effect(SearchEffect::Mode(mode)))?;
        match message {
            Msg::Reading(label) => {
                self.page.reading.push(label);
            }
            Msg::Place(label, result) => {
                if let Some(at) = self.page.reading.iter().position(|r| *r == label) {
                    self.page.reading.remove(at);
                }
                match result {
                    Ok(place) if self.page.rereads.read_precedes_rename(&place) => {
                        self.page.failed.push((label, "This folder changed while it was being read. Scan it again to see the current results.".into()));
                    }
                    Ok(place) if place.volume.as_ref().is_some_and(|stamp| {
                        stamp.network.is_none()
                            && (self.inventory_at.is_some() || self.local_inventory.contains_key(&stamp.root))
                            && !stamp.matches(&self.local_inventory)
                    }) => {
                        self.page.failed.push((label, "The drive changed while reading this folder.".into()));
                    }
                    Ok(place) => {
                        self.page.places.push(Arc::new(place));
                        self.refresh_saved_scans();
                        self.sync_search_places();
                        if self.page.on_search() { self.open_search_places(); }
                        if self.page.ui.reads.dates.is_empty() { self.page.places_changed(); }
                    }
                    Err(why) => self.page.failed.push((label, why)),
                }
                // what is typed already is searched in the place that has just come
                if self.page.ui.reads.dates.is_empty() {
                    self.read_box();
                    self.search();
                }
            }
            Msg::StartupPlacesFinished => self.page.rereads.startup_reads_finished(),
            Msg::Hits(hits) => {
                if !self.page.set_hits(hits, self.gen) {
                    return None;
                }
                self.page.rereads.retire_rename_indexes();
            }
            Msg::Folder(Some(dir)) => {
                let text = self.page.field.text().to_string();
                let (t, at) = search_ui::apply_folder(&text, &dir.display().to_string());
                self.set_box(&t, at);
            }
            Msg::Folder(None) => {}
            Msg::Drives(observed, list, space) => self.accept_search_drive_inventory(observed, list, space, self.page.lay(view.w, view.h).scope, &mut effect),
            Msg::Skipping(gen, own, skips) => self.skipping(gen, own, skips),
            Msg::CsvSaved(gen, saved) => {
                if gen == self.scan_gen { self.csv_saved = Some(saved); }
            }
            Msg::Scanned(gen, answer) => self.scanned(gen, answer, &mut effect),
            Msg::ScanVolumeConfirmed(gen, observed, stamp) => self.confirm_scan_volume(gen, observed, stamp, &mut effect),
            Msg::Filtered(pattern, base, tree) => self.filtered(pattern, base, tree),
            Msg::Said(note) => self.worker_note(note),
            Msg::Space(subject, asked, space) => { self.page.header.set_space(&subject, asked, space); }
            Msg::SnapshotWarning(gen, said) => self.page.said = Some(snapshot_said(gen == self.scan_gen, said)),
            // a worker's wake: a Tree View reveal waiting for its view finished here, then
            // handed back for the bodies' background (a clean-up's end, a waiting close), which
            // needs the window's context
            Msg::Prepared => {
                self.finish_tree_reveal(view);
                return Some(Msg::Prepared);
            }
            Msg::HistoryReady => {}
            Msg::HistoryDisk => {
                if let Some(sp) = self.settings_open.as_mut() {
                    sp.history_poll();
                }
            }
            Msg::SettingsAi => {
                if let Some(sp) = self.settings_open.as_mut() {
                    sp.ai_poll();
                }
            }
            other => return Some(other),
        }
        None
    }

    fn search_message(&mut self, view: &View, message: Msg, mode: impl FnOnce(&mut Self, usize)) -> Option<Msg> {
        match message {
            Msg::ScanPlace(seq, place) => self.take_scan_place(view.active, seq, place),
            Msg::SearchWorkerExited(worker) => self.search_worker_exited(worker),
            Msg::HistoryLanded(landed) => self.history_landed(landed),
            Msg::HistoryRecovered(Ok(_)) => self.page.ui.history = None,
            Msg::HistoryRecovered(Err(why)) => self.page.said = Some(why),
            Msg::WipeRecovered(found) => self.wipe_recovered(found),
            Msg::SettingsSaveFailed(attempt, why) => {
                if !self.late_setup_failed(&attempt, &why) {
                    if let Some(sp) = self.settings_open.as_mut() {
                        sp.draft.save_finished(&attempt);
                    }
                    self.show_worker_warning(why);
                }
            }
            Msg::SettingsSavedLate(attempt, written, scope) => {
                if !self.late_setup_saved(view, &attempt, &written, scope) {
                    if let Some(saved_mode) = self.late_settings_saved(view, attempt, &written, scope) {
                        mode(self, saved_mode);
                    }
                }
            }
            Msg::SearchScopeLanded(attempt, landed) => self.search_scope_landed(attempt, landed),
            Msg::SavedScanList(request, entries) => self.take_saved_scan_list(request, entries),
            other => return Some(other),
        }
        None
    }

    /// The reading numbered `seq` of the view on screen came: it is searched as "this scan",
    /// in place of the last, unless a newer reading was asked for meanwhile. The suggestions for a
    /// word being typed are made again with its extensions.
    fn take_scan_place(&mut self, active: bool, seq: u64, place: Place) {
        if seq != self.place_seq {
            return;
        }
        self.scan_pending = false;
        self.page.places.retain(|p| !p.scan);
        self.page.places.insert(0, Arc::new(place));
        self.sync_search_places();
        self.page.places_changed();
        self.read_box();
        // the suggestions for a word being typed take its extensions
        if active && self.page.focus == Focus::Field && self.settings_open.is_none() && self.typing_box() {
            self.suggest_again();
        }
        self.search();
        if self.page.on_search() {
            self.open_search_places();
        }
    }

    /// The view on screen (the scan, or the filter's view of it) is read as "this scan" for
    /// Search, on another thread, as the WinUI front end searches the filtered view while a
    /// filter is on. While a new scan waits for the filter's view of it nothing of the scan is
    /// searched. From this moment the answer on screen is of the places as they were: it says
    /// "Searching..." and acts on nothing, and an answer still on its way is dropped.
    fn read_scan_place(&mut self) {
        self.place_seq += 1;
        self.place_latest.store(self.place_seq, Ordering::Relaxed);
        self.page.places_changed();
        self.invalidate_search();
        let Some(tree) = self.page.shown_tree().cloned() else {
            self.page.places.retain(|p| !p.scan);
            self.scan_pending = self.page.held;
            if self.scan_pending {
                self.sync_search_places();
                if self.page.on_search() { self.open_search_places(); }
                return;
            }
            self.sync_search_places();
            self.read_box();
            self.search();
            if self.page.on_search() { self.open_search_places(); }
            return;
        };
        self.scan_pending = true;
        let (Some(post), seq) = (self.post.clone(), self.place_seq) else { return };
        let latest = self.place_latest.clone();
        let volume = self.page.scan_volumes.single.clone();
        let roots = search_places::current_roots(self.page.tree.as_deref());
        std::thread::spawn(move || {
            // a reading that a newer one has overtaken is not made, nor finished
            let wanted = || latest.load(Ordering::Relaxed) == seq;
            if let Some(mut place) = find::of_scan_with_roots(tree, roots, wanted).filter(|_| wanted()) {
                place.volume = volume;
                post.send(Msg::ScanPlace(seq, place));
            }
        });
    }

    /// The filter box's text is applied to the scan on screen, on another thread: the views
    /// then show the files that match and the folders that hold them (the WinUI front end's
    /// `filter_again`). `again`: the scan under it changed, so the same pattern is made anew.
    fn apply_filter(&mut self, again: bool) {
        let pattern = self.page.filter.text().trim().to_string();
        let shown = self.page.filtered.as_ref().map(|(f, _)| f.as_str());
        let busy = self.page.filtering.as_deref();
        let again = again || (self.page.rereads.unpublished_patch && busy != Some(pattern.as_str()));
        match filter_step(&pattern, shown, busy, again) {
            FilterStep::Nothing if pattern.is_empty() => {
                // a filter being made or a new scan held for one the box no longer asks for:
                // the whole scan is shown, and the status line says so again
                let was_filtering = self.page.filtering.take().is_some();
                if std::mem::take(&mut self.page.held) || self.page.rereads.unpublished_patch {
                    self.tree_changed();
                    self.facts_follow_view();
                    self.scan_status();
                } else if was_filtering {
                    self.scan_status();
                }
            }
            FilterStep::Nothing => {
                // the box asks again for the view on screen (typed on and back while another
                // was made): the status line says what is shown
                if let Some(note) = self.page.filtered.as_ref().filter(|(f, _)| *f == pattern && self.page.filtering.is_none()).map(|(f, t)| filter_note(f, t)) {
                    self.view_status(note);
                }
            }
            FilterStep::Unfilter => {
                self.page.filtering = None;
                self.page.filtered = None;
                self.page.held = false;
                self.tree_changed();
                self.facts_follow_view();
                self.scan_status();
            }
            FilterStep::Filter => {
                let Some(base) = self.page.tree.clone() else { return };
                self.view_status(format!("Filtering by \"{pattern}\"...").into());
                self.page.filtering = Some(pattern.clone());
                if let Some(post) = self.post.clone().filter(|_| self.filter_job.is_none()) {
                    self.filter_job = Some((pattern.clone(), base.clone()));
                    std::thread::spawn(move || {
                        let tree = sprawl_core::filter_tree(&base, &pattern);
                        post.send(Msg::Filtered(pattern, base, tree));
                    });
                }
            }
        }
    }

    fn publish_mcp(&mut self) {
        let filter_blocked = self.page.deleting.modal() || self.page.slots.iter().any(tabs::Slot::sheet_open);
        let Some(bridge) = &mut self.mcp else { return };
        bridge.block_filters(filter_blocked);
        let display = mcp_bridge::Display {
            tree: self.page.tree.as_ref(),
            began: self.page.began,
            scanning: self.page.header.job.is_some(),
            filtered: self.page.filter_on(),
            cleaners: self.page.tab == page::CLEANERS_TAB,
        };
        if let Some(advisor) = self.page.slots[page::ADVISOR_TAB].body() {
            advisor.publish_mcp(bridge, &display);
        }
    }

    fn take_mcp_filter(&mut self) -> bool {
        self.publish_mcp();
        let Some(bridge) = &self.mcp else { return false };
        let Some(filter) = bridge.take_filters(self.page.tree.as_ref()).pop() else { return false };
        self.page.filter.field_mut().set_text(&filter);
        self.page.said = None;
        self.page.touch();
        true
    }

    /// A filtered view is ready. It goes on screen only when it is still what the box asks for
    /// and of the scan on screen; else the one the box asks for now is made (the views keep
    /// what they show meanwhile, and the status line says it is filtering).
    fn filtered(&mut self, pattern: String, base: Arc<Tree>, tree: Tree) {
        if let Some((asked, source)) = &self.filter_job {
            if *asked != pattern || !Arc::ptr_eq(source, &base) { return; }
            self.filter_job = None;
            if self.page.filtering.as_ref().is_some_and(|wanted| *wanted != pattern) {
                self.page.filtering = None;
                return self.apply_filter(true);
            }
        }
        if self.page.filtering.as_deref() != Some(pattern.as_str()) {
            return;
        }
        self.page.filtering = None;
        if !self.page.tree.as_ref().is_some_and(|t| Arc::ptr_eq(t, &base)) {
            return self.apply_filter(true);
        }
        if self.page.filter.text().trim() != pattern {
            // typed on while it was made: an older view is not put up
            return self.apply_filter(false);
        }
        self.view_status(filter_note(&pattern, &tree));
        self.page.filtered = Some((pattern, Arc::new(tree)));
        self.page.held = false;
        self.tree_changed();
        self.facts_follow_view();
    }

    /// The status line says `status` of the view on screen, unless a scan is reading or being
    /// stopped: its own line ("Scanning...", "Stopping...") stays, and its end sets the next.
    fn view_status(&mut self, status: header::Status) {
        if self.page.header.job.is_none() {
            self.page.header.status = status;
        }
    }

    /// The whole scan is on screen again (no filter): the status line is the scan's own again.
    fn scan_status(&mut self) {
        if let Some(line) = self.scan_line.clone() {
            self.view_status(line.into());
        }
    }

    /// The facts card's figures are the view's on screen, as the WinUI front end's header reads
    /// the tree it shows: the filter's view while a filter shows, else the whole scan. (Its name,
    /// time and method stay the scan's.)
    fn facts_follow_view(&mut self) {
        let Some(t) = self.page.shown_tree().cloned() else { return };
        if let Some(s) = &mut self.page.header.scanned {
            let n = &t.nodes[ROOT];
            (s.bytes, s.files, s.folders, s.errors) = (n.size, n.files, n.folders, t.errors);
        }
    }

    /// The scan Scan (or F5, or "scan this again") asks for: `command` as the WinUI front end
    /// names it.
    fn scan_command(&mut self, cx: &mut Cx<'_, Msg>, command: &str) {
        self.ask_scan();
        let current = commands_logic::current_scan(self.page.tree.as_deref());
        let picked = self.page.header.picked_root();
        if let Some(path) = scan_target(command, current, picked.as_ref()) {
            self.start_scan(cx, Source::Folder(path));
        }
    }

    fn review_scan_matches(&self, scan_id: u64, root: &Path) -> bool {
        self.page.scan_id == scan_id && self.page.header.job.is_none() && !self.page.filter_on()
            && commands_logic::current_scan(self.page.tree.as_deref()).as_deref() == Some(root)
    }

    /// The paths File > Copy Path copies: on the Search page the picked results (or the
    /// keyboard's row), at most `most`; on another tab its view's primary row alone, as the
    /// WinUI front end's `menu_paths` and `menu_primary_path` take `selected_path` off Search.
    fn copy_command_paths(&self, most: usize) -> Vec<PathBuf> {
        if self.page.on_search() {
            self.page.target_paths(most)
        } else {
            self.page.slots.get(self.page.tab).and_then(|s| s.primary_path()).into_iter().take(most).collect()
        }
    }

    fn view_row_path(&self, path: PathBuf) -> RowPath {
        let stamp = if self.page.scan_volumes.combined.is_empty() {
            self.page.scan_volumes.single.clone()
        } else {
            drives::drive_root(&path).and_then(|root| self.page.scan_volumes.combined.iter().find(|stamp| stamp.root == root).cloned())
        };
        // A combined scan's root is a label. It has no on-disk row to act on.
        let stamp = if path == Path::new(sprawl_core::MULTIPLE)
            && self.page.tree.as_ref().is_some_and(|tree| tree.nodes[ROOT].name == sprawl_core::MULTIPLE)
        {
            Some(drives::VolumeStamp { root: sprawl_core::MULTIPLE.into(), identity: None, network: None })
        } else { stamp };
        RowPath::new(path, stamp)
    }

    fn view_target(&self, surface: Surface, paths: Vec<PathBuf>, picked: usize, on_scan: bool) -> Target {
        let paths = paths.into_iter().map(|path| self.view_row_path(path)).collect();
        Target { surface, paths, picked, on_scan, search: None, tile: None }
    }

    fn view_windows_action(&self, path: PathBuf, on_scan: bool, picked: usize) -> RowRun {
        RowRun::Windows { path: self.view_row_path(path), on_scan, picked }
    }

    fn resolve_file_row(&mut self, cmd: Cmd) -> RowRun {
        let row_cmd = match cmd {
            Cmd::Explore => RowCmd::Explore,
            Cmd::CommandPrompt => RowCmd::CommandPrompt,
            _ => unreachable!("only row actions from the File menu"),
        };
        if self.page.on_search() {
            if let Some(target) = self.open_targets() {
                return self.resolve_row(row_cmd, target);
            }
        } else if let Some(path) = self.page.slots.get(self.page.tab).and_then(|s| s.primary_path()) {
            let surface = if self.page.tab == page::FILES_TAB { Surface::Files } else { Surface::Tree };
            let target = self.view_target(surface, vec![path], 1, true);
            return self.resolve_row(row_cmd, target);
        }
        let action = if cmd == Cmd::Explore { "Explore Folder" } else { "Command Prompt Here" };
        self.page.said = Some(format!("{action}: pick {} first.", self.row_word()));
        RowRun::Nothing
    }

    fn file_copy_path(&mut self, copy: impl FnOnce(&[PathBuf]) -> String) {
        let rows = self.page.target_row_count();
        if !sprawl_shell::search_logic::can_copy(rows) {
            self.refuse(commands_logic::copy_limit_note(rows, sprawl_shell::search_logic::MAX_COPY));
            return;
        }
        let paths = self.copy_command_paths(sprawl_shell::search_logic::MAX_COPY);
        if paths.is_empty() {
            self.refuse(format!("Copy Path: pick {} first.", self.row_word()));
        } else {
            self.page.said = Some(copy(&paths));
        }
    }

    fn search_copy_files(
        &mut self,
        probe: impl FnMut(&Path) -> Option<drives::VolumeStamp>,
        copy: impl FnOnce(&[PathBuf], &mut row_action::CopyCheck<'_>) -> Result<bool, String>,
    ) {
        self.page.said = Some(sprawl_shell::clipboard::copy_search_files(self.page.target_row_count(), || {
            let rows = self.page.target_rows().into_iter().filter_map(|row| self.search_row_path(row));
            row_action::copy_rows_with(rows, probe, copy)
        }));
    }

    fn export_file_types(&mut self, documents: &Path, stamp: &str) {
        if self.page.deleting.wipe.is_some() {
            self.refuse(wiping::EXPORT_BUSY);
            return;
        }
        let Some(tree) = self.page.shown_tree() else { return };
        let rows = self.page.scan_cache.borrow_mut().export_type_rows(tree);
        self.page.said = Some(commands_logic::save_types(documents, stamp, &rows));
    }

    /// What the rows of the page shown are called in a note: Search's results, a view's rows.
    fn row_word(&self) -> &'static str {
        if self.page.on_search() {
            "a result"
        } else {
            "a row"
        }
    }

    /// A switch of the Options menu turned over: kept, saved, and the window drawn for it.
    fn switch(&mut self, key: &'static str, on: bool) {
        self.page.set_switch(key, on);
        self.write_setting(key, if on { "1" } else { "0" }.into());
    }

    /// Options > Restart as Administrator (and the Advisor's button), as 1.0.16's `mAdmin`: not
    /// while a file operation runs; the new copy gets the scan's own roots and, from the Advisor,
    /// its ticks; then already elevated, a copy that may not elevate, or the UAC prompt (`owner`
    /// its window). True when the elevated copy started: this window then closes.
    fn restart_admin(&mut self, owner: isize) -> bool {
        if self.page.deleting.wipe.is_some() {
            self.refuse(wiping::RESTART_BUSY);
            return false;
        }
        if let Some(why) = self.page.slots.iter().find_map(|s| s.restart_refusal()) {
            self.refuse(why);
            return false;
        }
        let coverage = self.page.header.coverage.as_ref().map(|(c, _)| &c.roots[..]);
        let roots = sprawl_shell::elevate::restart_roots(coverage, self.page.tree.as_deref());
        // a Delete of the window's own (Tree View, File View, the Advisor's direct one)
        if self.page.deleting.is_running() {
            if let Some(why) = sprawl_shell::elevate::admin_restart_refusal(false, true, false, false) {
                self.refuse(why);
                return false;
            }
        }
        let ticks = if self.page.tab == page::ADVISOR_TAB { self.page.slots.get_mut(page::ADVISOR_TAB).and_then(|s| s.body()).and_then(|b| b.restart_ticks()) } else { None };
        let args = match sprawl_shell::elevate::restart_args(&roots, ticks.as_deref()) {
            Ok(args) => args,
            Err(why) => {
                self.refuse(why);
                return false;
            }
        };
        match sprawl_shell::elevate::route((self.elevate.is_elevated)(), (self.elevate.may_elevate)()) {
            sprawl_shell::elevate::Route::Already => self.page.said = Some(sprawl_shell::elevate::ALREADY.into()),
            // why, and 1.0.16's offer to install for all users
            sprawl_shell::elevate::Route::NotAllowed => self.show_help_card(help::Content::AllUsers),
            sprawl_shell::elevate::Route::Launch => {
                if !self.pause_mcp() {
                    self.resume_mcp();
                    self.refuse(mcp_bridge::PIPE_BUSY);
                    return false;
                }
                if (self.elevate.launch)(owner, &args) {
                    return true;
                }
                self.resume_mcp();
                self.page.said = Some(sprawl_shell::elevate::DIDNT.into());
            }
        }
        false
    }

    /// Options > Always Run as Administrator: the setting the next start reads (it says nothing,
    /// as 1.0.16's switch said nothing).
    fn toggle_always_admin(&mut self) {
        let on = self.page.settings.bool("oAlwaysAdmin") != Some(true);
        self.page.set_map_switch("oAlwaysAdmin", if on { "1" } else { "0" });
        self.write_setting("oAlwaysAdmin", if on { "1" } else { "0" }.into());
    }

    /// Options > Add "Scan with Sprawl" to Explorer: the entry added or removed, and what 1.0.16
    /// said of it in the footer. The tick is then what the registry has.
    fn toggle_explorer_menu(&mut self) {
        let installed = match self.read_explorer_menu() {
            settings_data::MenuRead::Ready(installed) => installed,
            state => {
                let why = if state == settings_data::MenuRead::Busy { settings_data::MENU_BUSY } else { settings_data::MENU_UNAVAILABLE };
                self.page.said = Some(why.into());
                return;
            }
        };
        let on = !installed;
        self.page.said = Some(explorer_menu_said((self.explorer_menu.set)(on), on).into());
        self.read_explorer_menu();
    }

    pub(crate) fn read_explorer_menu(&mut self) -> settings_data::MenuRead {
        let installed = if self.explorer_menu_migration_pending {
            let result = (self.explorer_menu.migrate)();
            self.explorer_menu_migration_pending = result == settings_data::MenuRead::Busy;
            result
        } else {
            (self.explorer_menu.installed)()
        };
        self.explorer_menu_pending = installed == settings_data::MenuRead::Busy;
        if let Some(on) = installed.value() {
            self.page.set_explorer_menu(on);
        }
        if !self.explorer_menu_pending {
            if let Some(wizard) = &mut self.setup_wizard {
                wizard.refresh_explorer_menu(installed);
            }
            if let Some(settings) = &mut self.settings_open {
                settings.refresh_explorer_menu(installed);
            }
        }
        installed
    }

    fn choose_units(&mut self, name: &'static str) {
        self.page.set_units(name);
        self.write_setting("units", name.into());
    }

    fn refuses_bench_command(&self, cmd: Cmd) -> bool {
        self.bench.is_some() && matches!(cmd, Cmd::ExportCsv | Cmd::ExportTypes | Cmd::SaveMap | Cmd::NewInstance | Cmd::SelectFolder | Cmd::SelectMultiple | Cmd::OpenCsv | Cmd::Explore | Cmd::CommandPrompt | Cmd::RestartAdmin)
    }

    /// Runs a command of the menu bar (or its shortcut).
    fn help_command(&mut self, now: Instant, cmd: Cmd) -> bool {
        match cmd {
            Cmd::About => self.show_tab_at(now, page::ABOUT_TAB),
            Cmd::Shortcuts => self.show_help_card(help::Content::Shortcuts),
            _ => return false,
        }
        true
    }

    /// An event for the card shown (help, shortcuts, coverage, the all-users offer), which takes
    /// it: a dismissal closes the card, and the offer's Install for all users then runs (1.0.16's
    /// `install_for_all_users`).
    pub(crate) fn help_card_event(&mut self, event: &Event) {
        let Some(card) = &mut self.page.help_card else { return };
        if card.event(event) {
            let install = card.install_chosen;
            self.page.help_card = None;
            if install {
                self.install_for_all_users();
            }
        }
    }

    fn show_help_card(&mut self, content: help::Content) {
        self.let_go_presses();
        self.page.hover = None;
        self.page.help_card = Some(help::Card::new(content));
    }

    fn coverage_details(&mut self) {
        let filter = self.page.filtered.as_ref().map_or("", |(pattern, _)| pattern.as_str());
        if let Some(rows) = self.page.header.coverage_rows(filter) {
            self.show_help_card(help::Content::Coverage(rows));
        }
    }

    fn run(&mut self, cx: &mut Cx<'_, Msg>, cmd: Cmd) {
        if self.dispatch_options(&view_of(cx), cmd) {
            cx.request_redraw_all();
            return;
        }
        self.page.said = None;
        if self.refuses_bench_command(cmd) {
            self.page.said = Some("That command is unavailable during --map-times.".into());
            cx.request_redraw_all();
            return;
        }
        if let Some(section) = settings_host::command_section(cmd) {
            self.open_settings(cx, section);
            return;
        }
        if self.help_command(cx.now(), cmd) {
            cx.request_redraw_all();
            return;
        }
        match cmd {
            Cmd::Off | Cmd::About | Cmd::Shortcuts | Cmd::Settings | Cmd::Tweaks => {}
            Cmd::SetupWizard => { self.open_setup(); }
            Cmd::CheckUpdates => self.update_look(true),
            Cmd::UpdatesAuto => self.update_switch(),
            Cmd::ScanAgain => self.scan_command(cx, "mScan"),
            Cmd::SelectFolder | Cmd::SelectMultiple => {
                let owner = winicon::hwnd(cx.window());
                self.pick_source("folder", move || {
                    let owner = owner.ok_or("the scan window is unavailable")?;
                    sprawl_shell::dialogs::pick_folders(owner, cmd == Cmd::SelectMultiple)
                        .map(Source::from_picks).map_err(|e| e.to_string())
                });
            }
            // one file, as the WinUI front end's pick_csv: the toolkit's picker takes several
            Cmd::OpenCsv => self.pick_source("CSV", || Ok(rfd::FileDialog::new().add_filter("CSV files", &["csv"]).add_filter("All files", &["*"]).pick_file().map(Source::Csv))),
            Cmd::StopScan => self.stop_scan(),
            Cmd::NewInstance => {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).spawn();
                }
            }
            Cmd::SearchNames => {
                self.show_tab(cx, page::SEARCH_TAB);
                self.page.focus = Focus::Field;
                self.page.field.field_mut().select_all();
            }
            Cmd::Filter => self.focus_filter(cx.now()),
            Cmd::Explore | Cmd::CommandPrompt => {
                let action = self.resolve_file_row(cmd);
                self.run_row_action(cx, action);
            }
            Cmd::CopyPath => self.file_copy_path(copy_paths),
            Cmd::ExportTypes => self.export_file_types(&user_dir("Documents"), &stamp()),
            Cmd::ExportCsv => {
                // WizTree's format, so the file loads back here or in WizTree; as the WinUI
                // front end, nothing with no scan on screen. One export at a time, into a file
                // of its own (never over an earlier one), waited for at close.
                match self.export_scope() {
                    Ok(Some(tree)) => {
                        if let Some(proxy) = self.proxy.clone() {
                            self.export = Some(std::thread::spawn(move || {
                                let (path, res) = export_new(&user_dir("Documents"), &stamp(), &tree);
                                let failed = res.is_err();
                                let line = commands_logic::save_result(&path, res);
                                proxy.send(Msg::Said(if failed { Err(line) } else { Ok(line) }));
                            }));
                            if self.page.searching && !self.page.ui.reads.dates.is_empty() {
                                self.search();
                                self.watch_search_reads(cx);
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(why) => self.refuse(why),
                }
            }
            Cmd::Exit => return self.quit_window(cx),
            Cmd::MapSwitch(_) | Cmd::Antialias(_) | Cmd::ZoomIn | Cmd::ZoomOut | Cmd::SaveMap => self.map_command(cmd),
            Cmd::ShowHeader => {
                let on = !self.page.show_header;
                self.switch("oHeader", on);
                self.page.header.drive.close();
            }
            Cmd::AutoScan => {
                let on = !self.page.header.auto_scan;
                self.switch("oAuto", on);
            }
            Cmd::RestartAdmin => {
                let owner = winicon::hwnd(cx.window()).unwrap_or(0);
                if self.restart_admin(owner) {
                    return self.quit_window(cx);
                }
            }
            Cmd::AlwaysAdmin => self.toggle_always_admin(),
            Cmd::ExplorerMenu => self.toggle_explorer_menu(),
            Cmd::Sort(_) | Cmd::Reverse | Cmd::SortTitle(_) => unreachable!("handled by dispatch_options"),
            Cmd::View(ViewCmd::CopyInfo) => self.copy_info(&view_of(cx), platform::set_clipboard_text),
            // folding and the parent are Tree View's, whichever tab is shown
            Cmd::View(v) => self.tree_command(&view_of(cx), cx.now(), v),
            Cmd::ShowTypes => {
                let on = !self.page.settings.bool("oTypes").unwrap_or(true);
                self.switch("oTypes", on);
                for tab in [page::TREE_TAB, page::FILES_TAB] {
                    self.view_command(&view_of(cx), tab, ViewCmd::Layout);
                }
            }
            Cmd::Units(name) => self.choose_units(name),
            Cmd::Tab(i) => self.show_tab(cx, i),
            Cmd::Delete(permanent) => self.delete_command(permanent),
            Cmd::WipeFree => self.wipe_command(),
        }
        cx.request_redraw_all();
    }

    /// Start the modal loop on a worker. Keep the owner window and the turn until the reply
    /// reaches the UI thread, even if Settings is left in the meantime.
    fn start_picker<F>(&mut self, prepare: impl FnOnce(&mut Self) -> F) -> Result<(), String>
    where
        F: FnOnce() -> PickerAnswer + Send + 'static,
    {
        let post = self.post.clone().ok_or("the window's event loop is unavailable")?;
        let turn = DialogTurn::take().ok_or("close the open file dialog and try again")?;
        let show = prepare(self);
        std::thread::Builder::new().spawn(move || post.send(Msg::PickerDone(show()))).map_err(|e| e.to_string())?;
        self.picker = Some(PendingPicker { _turn: turn, close: None });
        Ok(())
    }

    fn defer_picker_close(&mut self, close: PickerClose) -> bool {
        let Some(picker) = &mut self.picker else { return false };
        picker.close = picker.close.max(Some(close));
        true
    }

    fn take_picker_answer(&mut self, answer: PickerAnswer) -> (Option<PickerClose>, Option<Source>) {
        let Some(picker) = self.picker.take() else { return (None, None) };
        let source = match answer {
            PickerAnswer::Uninstaller(id, picked) => {
                self.take_settings_uninstaller(id, picked);
                None
            }
            PickerAnswer::Source(ask, picked) if picker.close.is_none() && self.scan_answer(ask) => match picked {
                Ok(source) => source,
                Err(why) => {
                    self.show_worker_warning(why);
                    None
                }
            },
            PickerAnswer::Source(..) => None,
        };
        (picker.close, source)
    }

    /// Scan the selection while it is still the newest request.
    fn pick_source(&mut self, kind: &'static str, show: impl FnOnce() -> Result<Option<Source>, String> + Send + 'static) {
        let warning = move |why| format!("Couldn't open the {kind} picker ({why}).");
        if let Err(why) = self.start_picker(|app| {
            let ask = app.ask_scan();
            move || PickerAnswer::Source(ask, show().map_err(warning))
        }) {
            self.refuse(warning(why));
        }
    }

    /// A key on the Search page (the box, the results). What the window does with it besides
    /// the page's own state: nothing, redraw, the row menu, or open the results.
    fn search_key(&mut self, name: KeyName, mods: Mods, repeat: bool, l: &page::Lay) -> KeyAct {
        // with the help list over the results, they are not there to act on
        let help = self.page.help_shown();
        if help && self.page.focus == Focus::Rows {
            self.page.focus = Focus::Field;
        }
        // Ctrl+C, as the F1 card lists it (Ctrl+Shift+C is the menu's Copy file and size info)
        use table_keys::Action;
        let action = table_keys::key(&name, mods);
        if self.page.focus == Focus::Rows && action == Some(Action::CopyFiles) && !mods.shift && !mods.alt {
            return if repeat { KeyAct::Done } else { KeyAct::CopyFiles };
        }
        if self.page.focus == Focus::Rows && action == Some(Action::Rename) {
            return if repeat { KeyAct::Done } else { KeyAct::Rename };
        }
        let rows = self.page.live() && !self.page.hits.rows.is_empty();
        if !rows && self.page.focus == Focus::Rows && name != KeyName::Escape {
            return KeyAct::Unused;
        }
        match (self.page.focus, action) {
            // Enter uses the search: it goes first among the recent ones, and the results have the keyboard
            (Focus::Field, Some(Action::Enter)) if !repeat => {
                self.note_search();
                if rows {
                    self.page.focus = Focus::Rows;
                    if self.page.cursor.is_none() {
                        self.page.nav(l.rows, Nav::Home);
                    }
                }
            }
            (Focus::Rows, Some(Action::Menu)) => return KeyAct::Menu,
            (Focus::Field, Some(Action::Move(Nav::Down) | Action::Extend(Nav::Down) | Action::Tab)) if rows => {
                self.page.focus = Focus::Rows;
                if self.page.cursor.is_none() {
                    self.page.nav(l.rows, Nav::Home);
                }
            }
            (Focus::Rows, Some(Action::Escape | Action::Tab)) => self.page.focus = Focus::Field,
            (Focus::Rows, Some(Action::Move(Nav::Up) | Action::Extend(Nav::Up))) if self.page.cursor == Some(0) => self.page.focus = Focus::Field,
            (Focus::Rows, Some(Action::Move(nav) | Action::Extend(nav))) => self.page.nav(l.rows, nav),
            // Enter on the results opens them; Ctrl+Enter shows the result in the tree
            (Focus::Rows, Some(Action::Enter)) if !repeat && mods.ctrl => return KeyAct::Reveal,
            (Focus::Rows, Some(Action::Enter)) if !repeat => return KeyAct::Open,
            (Focus::Rows, Some(Action::TogglePick)) if !repeat => {
                // picks only on rows that are the answer to act on
                if let Some(c) = self.page.cursor.filter(|_| self.page.live()) {
                    self.page.toggle_pick(c);
                }
            }
            _ => return KeyAct::Unused,
        }
        KeyAct::Done
    }

    /// A left press on result `i` (`on_tick`: on its check box), `clicks` presses in a row. Ctrl
    /// adds or takes away the row, Shift picks the run from the keyboard's row, a plain press is
    /// that row alone, and a second press on the same result of the same answer opens (true).
    fn press_result(&mut self, i: usize, on_tick: bool, clicks: u32) -> bool {
        // rows that are not the answer to act on (a search or a change of the places pending,
        // the help list over them) take no press
        if !self.page.live() {
            return false;
        }
        self.page.focus = Focus::Rows;
        // twice is a double press only on the same result of the same answer
        let here = self.page.hits.rows.get(i).map(|&row| (row, self.page.hits.gen));
        let double = clicks == 2 && here.is_some() && here == self.page.last_press;
        self.page.last_press = here;
        let from = self.page.cursor;
        let pick = table_keys::pick(self.mods.ctrl, self.mods.shift);
        if on_tick {
            self.page.cursor = Some(i);
            self.page.toggle_pick(i);
        } else if pick == table_keys::Pick::Range && !double {
            self.page.pick_run(from.unwrap_or(i), i);
            self.page.cursor = Some(i);
        } else if pick == table_keys::Pick::Toggle && !double {
            self.page.cursor = Some(i);
            self.page.toggle_pick(i);
        } else {
            self.page.clear_picks();
            self.page.cursor = Some(i);
            return double;
        }
        false
    }

    /// Filter...: the filter box has the keyboard. Search has no filter box, so the command goes
    /// to File View's, as in the WinUI front end; a hidden box is never given the keyboard.
    fn focus_filter(&mut self, now: Instant) {
        if self.page.on_search() {
            self.show_tab_at(now, page::FILES_TAB);
        }
        self.page.focus_filter_box();
        self.page.filter.field_mut().select_all();
    }

    /// Esc closes the help list over the results, before the box's own Esc clears its words.
    fn close_help_on_esc(&mut self, name: Option<&KeyName>, repeat: bool) -> bool {
        if name != Some(&KeyName::Escape) || !self.page.ui.help || repeat {
            return false;
        }
        self.page.ui.help = false;
        self.page.focus = Focus::Field;
        self.page.touch();
        true
    }

    /// What Open acts on: the picked results (or the keyboard's row) as the row menu's target;
    /// None when no row is to be acted on. Its limit is checked when it runs, on the rows' count
    /// ([`resolve_row`](Self::resolve_row)), as for the row menu's Open.
    fn open_targets(&mut self) -> Option<Target> {
        let rows = self.page.target_rows();
        (!rows.is_empty()).then(|| self.page.search_target(rows))
    }

    /// Enter, or a double press, on the results: the picked results (or the keyboard's row) are
    /// opened, as the row menu's Open does.
    fn open_search_rows(&mut self, cx: &mut Cx<'_, Msg>) {
        if let Some(target) = self.open_targets() {
            self.run_row(cx, RowCmd::Open, target);
        }
    }

    fn resolve_search_reveal(&mut self) -> RowRun {
        self.page.said = None;
        if !self.page.live() { return RowRun::Nothing; }
        let Some(&row) = self.page.cursor.and_then(|i| self.page.hits.rows.get(i)) else { return RowRun::Nothing };
        if let Some(node) = self.page.search_node(row) {
            self.note_search();
            RowRun::RevealTree(node)
        } else {
            self.search_row_path(row).map_or(RowRun::Nothing, |path| RowRun::Explore(vec![path]))
        }
    }

    /// What a chosen row of the row menu comes to on what it was opened for: the paths it acts
    /// on, made now that the command and its limit are known, or nothing (said why). A menu on
    /// Search results acts only while their answer is the one on screen and to be acted on; Open
    /// takes at most ten results, counted as rows, and notes the search as the WinUI front end does.
    fn resolve_row(&mut self, cmd: RowCmd, target: Target) -> RowRun {
        self.page.said = None;
        if let Some(tile) = &target.tile {
            if !tile.still_shown(self.page.shown_tree()) {
                self.page.said = Some("The scan changed since that menu was opened, so nothing was done.".into());
                return RowRun::Nothing;
            }
            if matches!(cmd, RowCmd::InTree | RowCmd::MapHere) {
                return self.node_navigation(cmd, tile.node);
            }
        }
        let paths = if let Some(s) = &target.search {
            let same = (s.gen, s.place_gen) == (self.page.hits.gen, self.page.place_gen);
            if !same || !self.page.live() {
                self.page.said = Some("The results changed since that menu was opened, so nothing was done.".into());
                return RowRun::Nothing;
            }
            if matches!(cmd, RowCmd::InTree | RowCmd::MapHere) {
                let Some(node) = s.primary.and_then(|row| self.page.search_node(row)) else { return RowRun::Nothing };
                return self.node_navigation(cmd, node);
            }
            if cmd == RowCmd::Explore && s.rows.len() > MAX_EXPLORE_PICKS {
                self.page.said = Some(commands_logic::explore_picks_limit_note(s.rows.len(), MAX_OPEN));
                return RowRun::Nothing;
            }
            if cmd == RowCmd::CopyPath {
                if !sprawl_shell::search_logic::can_copy(s.rows.len()) {
                    self.page.said = Some(commands_logic::copy_limit_note(s.rows.len(), sprawl_shell::search_logic::MAX_COPY));
                    return RowRun::Nothing;
                }
                let paths = self.page.paths_of(&s.rows, sprawl_shell::search_logic::MAX_COPY);
                return if paths.is_empty() { RowRun::Nothing } else { RowRun::Copy(paths) };
            }
            if cmd == RowCmd::Open && s.rows.len() > MAX_OPEN {
                self.page.said = Some(commands_logic::open_limit_note(s.rows.len(), MAX_OPEN));
                return RowRun::Nothing;
            }
            let paths = s.rows.iter().filter_map(|&row| self.search_row_path(row));
            match cmd {
                RowCmd::Open | RowCmd::Explore => paths.collect(),
                _ => paths.take(1).collect(),
            }
        } else {
            target.paths
        };
        match cmd {
            // destructive commands are handled by the manual Delete route in `run_row`
            RowCmd::Delete(_) | RowCmd::Overwrite => RowRun::Nothing,
            RowCmd::ExpandAll => RowRun::View(page::TREE_TAB, ViewCmd::ExpandAll),
            RowCmd::CopyInfo => RowRun::View(if target.surface == Surface::Files { page::FILES_TAB } else { page::TREE_TAB }, ViewCmd::CopyInfo),
            _ if paths.is_empty() => RowRun::Nothing,
            RowCmd::CopyPath => RowRun::Copy(paths.iter().map(|p| p.named_path().to_path_buf()).collect()),
            RowCmd::Open if target.search.is_some() => {
                self.note_search();
                RowRun::Open(paths)
            }
            RowCmd::Open => RowRun::OpenOne(paths.into_iter().next().unwrap()),
            RowCmd::Explore => RowRun::Explore(paths),
            RowCmd::ScanHere => RowRun::ScanHere(paths.into_iter().next().unwrap()),
            RowCmd::CommandPrompt => RowRun::CommandPrompt(paths.into_iter().next().unwrap()),
            RowCmd::Windows => RowRun::Windows { path: paths.into_iter().next().unwrap(), on_scan: target.on_scan, picked: target.picked },
            RowCmd::InTree | RowCmd::MapHere => {
                let node = self.page.map.tree().and_then(|tree| sprawl_advisor::find_path(tree, paths[0].named_path()));
                node.map_or(RowRun::Nothing, |n| self.node_navigation(cmd, n))
            }
        }
    }

    fn node_navigation(&mut self, cmd: RowCmd, node: usize) -> RowRun {
        if cmd == RowCmd::InTree {
            self.note_search();
            RowRun::RevealTree(node)
        } else {
            RowRun::MapHere(node)
        }
    }

    fn search_row_path(&self, row: (u32, u32)) -> Option<RowPath> {
        let (place, id) = self.page.hits.item(row)?;
        let path = place.ix.path_of(id);
        Some(if place.scan && !self.page.scan_volumes.combined.is_empty() { self.view_row_path(path) } else { RowPath::new(path, place.volume.clone()) })
    }

    fn run_row(&mut self, cx: &mut Cx<'_, Msg>, cmd: RowCmd, target: Target) {
        if self.bench.is_some() && matches!(cmd, RowCmd::Open | RowCmd::Explore | RowCmd::Windows | RowCmd::CommandPrompt) {
            self.refuse("That command is unavailable during --map-times.");
            cx.request_redraw_all();
            return;
        }
        match cmd {
            RowCmd::Delete(permanent) => self.delete_row_menu(permanent, target),
            RowCmd::Overwrite => self.overwrite_row_menu(target),
            _ => {
                let action = self.resolve_row(cmd, target);
                self.run_row_action(cx, action);
            }
        }
        cx.request_redraw_all();
    }

    /// The row menu's Delete and Delete Permanently, on what the menu was opened on: a map tile
    /// alone, Search's results while their answer is the one on screen, a view's picks.
    fn delete_row_menu(&mut self, permanent: bool, target: Target) {
        self.page.said = None;
        if let Some(tile) = &target.tile {
            return self.delete_tile(tile, permanent);
        }
        if let Some(s) = &target.search {
            if s.primary.is_some_and(|row| !s.rows.contains(&row)) {
                self.page.deleting.notice("Not deleted", "The keyboard is on a result outside the picks. Move to a picked result, or press Delete to act on the picks.");
                return;
            }
            self.delete_search_rows(s, permanent);
            return self.delete_settle();
        }
        self.delete_command(permanent);
    }

    fn run_row_action(&mut self, cx: &mut Cx<'_, Msg>, action: RowRun) {
        match action {
            RowRun::Nothing => {}
            RowRun::Open(paths) => self.open_paths(paths),
            RowRun::OpenOne(row) => self.open_paths(vec![row]),
            RowRun::Explore(rows) => self.explore_paths(rows),
            RowRun::ScanHere(row) => {
                if let Some(proxy) = self.proxy.clone() {
                    let ask = self.ask_scan();
                    std::thread::spawn(move || {
                        proxy.send(Msg::ScanHere(ask, row.scan_folder_with(drives::volume_stamp, folder_to_scan)));
                    });
                }
            }
            RowRun::CommandPrompt(row) => self.command_prompt(row),
            RowRun::Copy(paths) => self.page.said = Some(copy_paths(&paths)),
            RowRun::View(tab, v) => { self.view_command(&view_of(cx), tab, v); }
            RowRun::Windows { path, on_scan, picked } => self.windows_menu(cx, &path, on_scan, picked),
            RowRun::MapHere(node) => { self.page.map.show_here(node); }
            RowRun::RevealTree(node) => self.map_reveal(&view_of(cx), cx.now(), node),
        }
    }

    /// Why the Windows menu is refused for `path` (`picked` rows, `on_scan`: of the scan on
    /// screen): several rows, a network path, a row of a scan still reading (the WinUI front
    /// end's `shell_menu`); None when it may open.
    fn windows_refusal(&self, path: &Path, on_scan: bool, picked: usize) -> Option<String> {
        if on_scan && self.page.header.job.is_some() {
            return Some("A scan is running: the Windows menu for its rows is back when it has finished.".into());
        }
        if let Some(why) = shellmenu::unavailable(picked) {
            return Some(format!("Windows menu: {why}"));
        }
        if sprawl_core::local::lexical(path).is_err() {
            return Some("Windows menu: not for network folders, which Sprawl shows read only. Open the folder in Explorer instead.".into());
        }
        None
    }

    /// "Windows menu...": Explorer's own menu for one row, at the pointer. What it does is not
    /// checked by Sprawl; refused as [`windows_refusal`](Self::windows_refusal) says, and as
    /// administrator unless allowed.
    fn windows_menu(&mut self, cx: &mut Cx<'_, Msg>, row: &RowPath, on_scan: bool, picked: usize) {
        if self.bench.is_some() {
            self.refuse("That command is unavailable during --map-times.");
            cx.request_redraw_all();
            return;
        }
        // the Advisor's busy refusal first, then Search's own (several rows, a network path,
        // a scan still reading); the row's identity and drive are checked again right before
        // the shell acts, below
        if !self.windows_menu_may(row.named_path(), on_scan, picked) {
            return;
        }
        let Some(owner) = winicon::hwnd(cx.window()) else { return };
        let allowed = sprawl_shell::admin_store::get(SHELL_MENU_KEY);
        // the menu runs its own loop until it closes: no press of this window is held after it
        self.let_go(cx);
        let shift = self.mods.shift;
        let scan = self.page.scan_id;
        let shown = row.show_windows_with(drives::volume_stamp, |path, recheck| {
            shellmenu::show_with_recheck(owner, path, allowed, SHELL_MENU_WHAT, || shift, recheck)
        });
        match shown {
            Ok(Shown::Closed) => {}
            Ok(Shown::Ran(verb)) => self.reread_after_shell_verb(cx, scan, row, on_scan, &verb),
            Err(why) => self.page.said = Some(format!("Windows menu: {why}")),
        }
    }

    /// [`windows_menu`](Self::windows_menu)'s refusals, each said: true when the menu may open.
    fn windows_menu_may(&mut self, path: &Path, on_scan: bool, picked: usize) -> bool {
        // a delete from that menu in the middle of a clean-up would change the tree it is
        // checking (1.0.16's `shell_menu`)
        if let Some(why) = self.file_op_refusal(advisor_page::WHY_MENU_BUSY) {
            self.page.said = Some(why.into());
            return false;
        }
        // then Search's own refusals: several rows, a network path, a scan still reading
        if let Some(why) = self.windows_refusal(path, on_scan, picked) {
            self.page.said = Some(why);
            return false;
        }
        true
    }

    /// Opens the row menu for Search result `i`, at `(x, y)`: on every picked result when `i`
    /// is one of them, else on `i` alone, which the keyboard's row moves to and the other picks
    /// are let go (the WinUI front end's `menu_pick`).
    fn search_row_menu(&mut self, i: usize, x: f32, y: f32, by_key: bool) {
        if let Some(SearchMenu::Rows(target)) = self.search_menu(i, false, by_key) {
            self.open_row_menu(target, x, y, by_key);
        }
    }

    /// A secondary press (or the menu key) on Search result `i`: the picks are made as the
    /// WinUI front end's `row_menu` makes them (`menu_keeps_picks`: a row among the picks keeps
    /// them, another is picked alone, and the keyboard goes to it), then counted. Shift+right-click
    /// with at most one result picked is Explorer's own menu for the row; else the row menu, where
    /// the Windows menu is off for several. None when there is no such result.
    fn search_menu(&mut self, i: usize, shift: bool, by_key: bool) -> Option<SearchMenu> {
        let &row = self.page.hits.rows.get(i)?;
        // rows that are not the answer to act on are not acted on
        if !self.page.live() {
            return None;
        }
        if !by_key && !self.page.picks.contains(&row) {
            self.page.clear_picks();
        }
        self.page.cursor = Some(i);
        self.page.focus = Focus::Rows;
        // the picks, or with none the keyboard's row (`search_delete::count`), counted as rows
        let rows = self.page.target_rows();
        if shift && !by_key && rows.len() == 1 {
            return Some(SearchMenu::Windows(self.page.search_target(rows)));
        }
        // whether they come from the scan on screen (which a command's after-warning and a
        // running scan's refusal are about) is read from the rows' own places
        Some(SearchMenu::Rows(self.page.search_target(rows)))
    }

    /// Opens the row menu on `target` at `(x, y)`.
    fn open_row_menu(&mut self, target: Target, x: f32, y: f32, by_key: bool) {
        self.page.table.cancel();
        self.header_down = false;
        self.page.hover = None;
        self.page.col_menu = None;
        let allowed = !sprawl_core::elevation().unwrap_or(true) || sprawl_shell::admin_store::get(SHELL_MENU_KEY);
        if let Some(note) = target.search_footer() {
            self.page.said = Some(note);
        }
        let mut m = RowMenu::new(target, x, y, page::menu_look(), self.page.icon_face, allowed);
        if by_key {
            m.menu.step(true);
        }
        self.page.row_menu = Some(m);
    }

    /// Gives the open row menu an event; true when it took it. While it is open it is a popup.
    fn row_menu_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        let Some(m) = &mut self.page.row_menu else { return false };
        let menu = &mut m.menu;
        let mut chosen = None;
        match event {
            Event::PointerMove { x, y } => {
                self.pointer = (*x, *y);
                let _ = menu.route_pointer(*x, *y);
                cx.set_cursor(Cursor::Default);
            }
            Event::Press { x, y, button: Button::Left, .. } => match menu.click(*x, *y) {
                submenu::Outcome::Chosen(c) => chosen = Some(c),
                submenu::Outcome::Outside | submenu::Outcome::Close => {
                    self.page.row_menu = None;
                    cx.forget_click();
                }
                _ => {}
            },
            Event::Press { .. } => self.page.row_menu = None,
            Event::Release { .. } | Event::Text(_) | Event::MenuKey { .. } => {}
            Event::Wheel { dy, .. } => {
                let _ = menu.route_wheel(self.pointer.0, self.pointer.1, *dy);
            }
            Event::Key(k) => match k.name {
                Some(KeyName::Escape) => self.page.row_menu = None,
                Some(KeyName::Up) => menu.step(false),
                Some(KeyName::Down) => menu.step(true),
                Some(KeyName::Enter | KeyName::Space) if !k.repeat => chosen = menu.chosen(),
                _ => {}
            },
            _ => return false,
        }
        if let Some(cmd) = chosen {
            if let Some(m) = self.page.row_menu.take() {
                self.run_row(cx, cmd, m.target);
            }
        }
        cx.request_redraw_all();
        true
    }

    /// Gives the drive picker's open list an event; true when it took it.
    fn drive_list_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        let field = self.page.header.picker_at;
        let drive = &mut self.page.header.drive;
        if !drive.is_open() {
            return false;
        }
        let out = match event {
            Event::PointerMove { x, y } => {
                self.pointer = (*x, *y);
                cx.set_cursor(Cursor::Default);
                if drive.pointer(*x, *y) {
                    cx.request_redraw_all();
                }
                return true;
            }
            Event::Press { x, y, .. } => drive.press(field, *x, *y),
            Event::Release { x, y, button: Button::Left } => drive.release(field, *x, *y),
            Event::Wheel { dy, .. } => {
                if drive.wheel(self.pointer.0, self.pointer.1, *dy) {
                    cx.request_redraw_all();
                }
                return true;
            }
            Event::Key(k) => match &k.name {
                Some(name) => drive.key(field, name, k.mods),
                None => return true,
            },
            Event::Text(_) | Event::MenuKey { .. } | Event::Release { .. } => return true,
            _ => return false,
        };
        if out == Pick::Closed {
            cx.forget_click();
        }
        self.picked(cx, out);
        cx.request_redraw_all();
        true
    }

    /// The drive picker said `out`: a new drive is scanned at once when Options says so, and
    /// with nothing scanned the facts card names it (the WinUI front end's `ScanSelectedDrive`).
    fn picked(&mut self, cx: &mut Cx<'_, Msg>, out: Pick) {
        if let Pick::Changed(_) = out {
            if self.page.header.auto_scan {
                self.scan_command(cx, "ScanSelectedDrive");
            } else if self.page.header.scanned.is_none() {
                let root = self.page.header.picked_root().map(PathBuf::from);
                self.page.header.space = None;
                self.page.header.selected = root.clone();
                if let Some(root) = root {
                    self.ask_space(root);
                }
            }
        }
    }

    fn strip_key(&mut self, view: &View, key: &host::KeyPress) -> menu_strip::Outcome<Cmd> {
        let Some(name) = key.name.as_ref() else {
            return if self.page.strip.is_active() { menu_strip::Outcome::Nothing } else { menu_strip::Outcome::Ignored };
        };
        // Keep the toolkit's F10 navigation unless the idle bar can yield it to a visible map.
        if !self.page.strip.is_active() && menus::shortcut(name, key.mods) == Some(Cmd::ZoomIn)
            && self.page.map_slot(view).is_some() && self.page.map.tree().is_some()
            && !self.page.map.waiting() && self.page.header.job.is_none()
        {
            return menu_strip::Outcome::Ignored;
        }
        self.page.strip.key(name, key.mods)
    }

    /// Gives the menu bar an event; true when the event was the bar's and goes no further.
    fn strip_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        let strip = &mut self.page.strip;
        let out = match event {
            Event::PointerMove { x, y } => {
                let o = strip.route_pointer(*x, *y, cx.now());
                if let Some(due) = strip.deadline() {
                    cx.wake_at(due);
                }
                if o.changed {
                    cx.request_redraw_all();
                }
                if o.over {
                    // nothing under the bar or its open menu is lit
                    cx.set_cursor(Cursor::Default);
                    if self.page.hover.take().is_some() {
                        cx.request_redraw_all();
                    }
                }
                return o.over;
            }
            Event::PointerLeave => {
                if strip.pointer_left() {
                    cx.request_redraw_all();
                }
                return false;
            }
            Event::Press { x, y, button: Button::Left, .. } => strip.press(*x, *y),
            Event::Press { .. } if strip.open().is_some() => {
                strip.close();
                cx.request_redraw_all();
                return true;
            }
            Event::Wheel { dy, .. } => {
                let o = strip.route_wheel(self.pointer.0, self.pointer.1, *dy);
                if o.changed {
                    cx.request_redraw_all();
                }
                return o.over;
            }
            // every change of the modifiers: this is how the bar hears of Alt
            Event::Modifiers(mods) => strip.modifiers(*mods),
            Event::Key(k) if k.name.is_none() => return strip.is_active(),
            Event::Key(k) => self.strip_key(&view_of(cx), k),
            Event::Wake(now) => {
                if strip.tick(*now) {
                    cx.request_redraw_all();
                }
                if let Some(due) = strip.deadline() {
                    cx.wake_at(due);
                }
                return false;
            }
            // typing goes nowhere while the bar has the keyboard
            Event::Text(_) | Event::Preedit(_) | Event::MenuKey { .. } => return strip.is_active(),
            _ => return false,
        };
        if let Some(due) = self.page.strip.deadline() {
            cx.wake_at(due);
        }
        match out {
            menu_strip::Outcome::Ignored => return false,
            menu_strip::Outcome::Chosen(cmd) => self.run(cx, cmd),
            menu_strip::Outcome::Outside => cx.forget_click(),
            _ => {}
        }
        cx.request_redraw_all();
        true
    }

    /// Opens the header's menu of columns at `(x, y)`.
    fn open_columns(&mut self, cx: &mut Cx<'_, Msg>, x: f32, y: f32) {
        self.page.table.cancel();
        self.header_down = false;
        self.page.hover = None;
        self.page.row_menu = None;
        self.page.col_menu = Some(Menu::new(self.page.table.column_menu("Reset columns", |c| c), x, y, false).with_look(page::menu_look()));
        cx.request_redraw_all();
    }

    /// A row of the columns' menu was chosen.
    fn choose_column(&mut self, choice: ColumnChoice) {
        self.page.col_menu = None;
        if self.page.table.apply_choice(choice) {
            let sort = self.page.sort();
            let hidden = page::search_columns_hidden(&self.page.table);
            self.page.apply_search_column_visibility(&hidden);
            if self.page.sort() != sort { self.search(); }
            self.settings_applied.insert("searchColumns", settings_data::next_save_sequence());
            self.keep("searchColsHidden", hidden);
            self.save_table();
        }
    }

    /// Gives the open menu of columns an event; true when it took it. While it is open it is
    /// a popup: it gets the pointer and the keys first, and nothing under it is lit.
    fn columns_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        let Some(menu) = &mut self.page.col_menu else { return false };
        match event {
            Event::PointerMove { x, y } => {
                self.pointer = (*x, *y);
                let _ = menu.route_pointer(*x, *y);
                cx.set_cursor(Cursor::Default);
            }
            Event::Press { x, y, button: Button::Left, .. } => match menu.click(*x, *y) {
                submenu::Outcome::Chosen(choice) => self.choose_column(choice),
                submenu::Outcome::Outside | submenu::Outcome::Close => {
                    self.page.col_menu = None;
                    cx.forget_click();
                }
                _ => {}
            },
            Event::Press { .. } => self.page.col_menu = None,
            Event::Release { .. } | Event::Text(_) | Event::MenuKey { .. } => {}
            Event::Wheel { dy, .. } => {
                let _ = menu.route_wheel(self.pointer.0, self.pointer.1, *dy);
            }
            Event::Key(k) => match k.name {
                Some(KeyName::Escape) => self.page.col_menu = None,
                Some(KeyName::Up) => menu.step(false),
                Some(KeyName::Down) => menu.step(true),
                Some(KeyName::Enter | KeyName::Space) if !k.repeat => {
                    if let Some(choice) = menu.chosen() {
                        self.choose_column(choice);
                    }
                }
                _ => {}
            },
            _ => return false,
        }
        cx.request_redraw_all();
        true
    }

    /// Runs `cmd` on the body of `tab`, which the window's colours and tree are given to; the
    /// window is `view` (its size, whether it has the keyboard).
    fn body_command(&mut self, view: &View, tab: usize, cmd: ViewCmd) -> Option<Done> {
        let l = self.page.lay(view.w, view.h);
        let page = &mut self.page;
        let tree = page.shown_tree().cloned();
        let (whole, began, scan_id, scanning, filtered) = (page.tree.clone(), page.began, page.scan_id, page.header.job.is_some(), page.filter_on());
        let body = page.slots.get_mut(tab).and_then(|s| s.body())?;
        let f = Frame { view, pal: &page.pal, ink: &page.ink, high_contrast: page.high_contrast, icon_face: page.icon_face, tree: tree.as_ref(), focused: false, whole: whole.as_ref(), began, volumes: page.scan_volumes.as_slice(), scan_id, scanning, filtered };
        Some(body.command(cmd, l.pane, &f))
    }

    /// A command of the views' rows, and what the body made of it: text for the clipboard, a
    /// setting to keep, or a note that the view's rows are still being prepared (the command is
    /// not run then, and not dropped without a word). None when the tab has no view.
    fn view_command(&mut self, view: &View, tab: usize, cmd: ViewCmd) -> Option<Done> {
        let mut done = self.body_command(view, tab, cmd)?;
        if done.preparing {
            self.refuse(preparing_note(tab));
        }
        if let Some((text, said)) = done.copy.take() {
            self.page.said = Some(if platform::set_clipboard_text(&text) { said } else { "Couldn't put the rows on the clipboard.".into() });
        }
        if let Some((key, line)) = done.save.take() {
            self.keep(key, line);
        }
        Some(done)
    }

    /// File > Copy file and size info: the displayed rows of the scan in the current tab.
    fn copy_info(&mut self, view: &View, copy: impl FnOnce(&str) -> bool) {
        let tab = self.page.tab;
        if self.page.on_search() {
            self.copy_search_info(copy);
        } else if self.page.slots.get(tab).is_some_and(|s| s.has_table()) {
            self.view_command(view, tab, ViewCmd::CopyInfo);
        } else {
            self.refuse(COPY_INFO_REFUSAL);
        }
    }

    fn copy_search_info(&mut self, copy: impl FnOnce(&str) -> bool) {
        if !self.page.live() {
            self.page.said = Some(if self.page.help_shown() {
                "Show the Search results before copying file and size info."
            } else {
                "Wait for Search to show the current results before copying file and size info."
            }.into());
            return;
        }
        let Some(tree) = self.page.shown_tree() else { return };
        let rows = self.page.hits.rows.iter().filter_map(|&row| {
            let (place, id) = self.page.hits.item(row)?;
            let nodes = place.nodes.as_ref().filter(|n| place.scan && Arc::ptr_eq(&n.tree, tree))?;
            nodes.of.get(id as usize).map(|&node| node as usize)
        });
        let text = commands_logic::copy_info(tree, rows, listing::size);
        self.page.said = Some(if copy(&text) {
            "Copied the visible rows to the clipboard".into()
        } else {
            "Couldn't put the rows on the clipboard.".into()
        });
    }

    fn worker_note(&mut self, note: Result<String, String>) {
        match note {
            Ok(text) => self.page.said = Some(text),
            Err(reason) => self.refuse(reason),
        }
    }

    fn refuse(&mut self, reason: impl Into<String>) {
        let reason = reason.into();
        if let Some(body) = self.page.slots.get_mut(self.page.tab).and_then(|slot| slot.body()) {
            body.show_refusal(&reason);
        }
        self.page.said = Some(reason);
    }

    /// File > Reset tree expansion, Expand All, Select Parent and Reselect Child (and the row
    /// menu's Expand All) are Tree View's, whichever tab is shown. From File View the row the
    /// user had there is carried over first ([`carry_row`](Self::carry_row)), so the command acts
    /// on it and not on a row Tree View had picked out of sight; a carry that fails stops the
    /// command. Select Parent and Reselect Child then show Tree View, only when they moved
    /// (`reveal` of the WinUI front end, which shows it): one with nothing to do leaves the tab
    /// and its picks as they are. Expand All on a file does nothing, as there.
    fn tree_command(&mut self, view: &View, now: Instant, v: ViewCmd) {
        let from = self.page.tab;
        // a tab with a table of the scan's files carries its row over; one with none (Search,
        // Cleaners) leaves Tree View's own
        if from != page::TREE_TAB && matches!(v, ViewCmd::SelectParent | ViewCmd::ExpandAll) && self.page.slots.get(from).is_some_and(|s| s.has_table()) {
            let node = self.page.slots.get_mut(from).and_then(|s| s.body()).and_then(|b| b.primary_node());
            let Some(node) = node else {
                // no row on that tab: nothing to act on
                return;
            };
            if v == ViewCmd::ExpandAll && !self.page.shown_tree().is_some_and(|t| t.nodes.get(node).is_some_and(|n| n.is_dir)) {
                return;
            }
            let carried = self.carry_row(view, node);
            if carried.preparing {
                self.refuse(preparing_note(page::TREE_TAB));
            }
            if !carried.redraw {
                return;
            }
        }
        let moved = self.view_command(view, page::TREE_TAB, v).is_some_and(|d| d.redraw);
        if moved && from != page::TREE_TAB && matches!(v, ViewCmd::SelectParent | ViewCmd::ReselectChild) {
            self.show_tab_at(now, page::TREE_TAB);
        }
    }

    fn reveal_tree_node(&mut self, view: &View, node: usize) {
        self.pending_tree_reveal = None;
        if self.carry_row(view, node).preparing {
            self.pending_tree_reveal = self.page.shown_tree().cloned().map(|tree| (tree, node));
        }
        self.page.focus = Focus::Rows;
    }

    fn finish_tree_reveal(&mut self, view: &View) {
        if let Some((tree, node)) = self.pending_tree_reveal.take() {
            if self.page.shown_tree().is_some_and(|shown| Arc::ptr_eq(shown, &tree)) {
                self.reveal_tree_node(view, node);
            }
        }
    }

    /// Node `node` (the row the user had on another tab) becomes the row Tree View is on: what
    /// Tree View's body made of it ([`tabs::Body::carry`]).
    fn carry_row(&mut self, view: &View, node: usize) -> Done {
        let l = self.page.lay(view.w, view.h);
        let page = &mut self.page;
        let tree = page.shown_tree().cloned();
        let (whole, began, scan_id, scanning, filtered) = (page.tree.clone(), page.began, page.scan_id, page.header.job.is_some(), page.filter_on());
        let Some(body) = page.slots.get_mut(page::TREE_TAB).and_then(|s| s.body()) else { return Done { refused: true, ..Done::default() } };
        let f = Frame { view, pal: &page.pal, ink: &page.ink, high_contrast: page.high_contrast, icon_face: page.icon_face, tree: tree.as_ref(), focused: false, whole: whole.as_ref(), began, volumes: page.scan_volumes.as_slice(), scan_id, scanning, filtered };
        body.carry(node, l.pane, &f)
    }

    /// Options > Sort by on a view's table: a column the table does not show says so, as the
    /// WinUI front end's `sort_refusal` does.
    fn dispatch_options(&mut self, view: &View, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Sort(column) => self.sort_column(view, column),
            Cmd::Reverse if !self.page.on_search() => self.sort_view(view, ViewCmd::Reverse, "Reverse Order"),
            Cmd::Reverse => {
                self.page.said = None;
                self.page.sort_reverse();
                self.search();
                self.save_table();
            }
            // the Search table has no such column (its tab's refusal, as the WinUI front end's)
            Cmd::SortTitle(title) if !self.page.on_search() => self.sort_view(view, ViewCmd::Sort(title), title),
            Cmd::SortTitle(title) => self.page.said = Some(commands_logic::sort_refusal(page::TABS.get(self.page.tab).copied().unwrap_or(""), title)),
            _ => return false,
        }
        true
    }

    fn sort_column(&mut self, view: &View, column: u32) {
        if self.page.on_search() {
            self.page.said = None;
            if self.page.sort_by(column) {
                self.search();
                self.save_table();
            }
        } else if let Some(title) = menus::sort_title(column) {
            self.sort_view(view, ViewCmd::Sort(title), title);
        }
    }

    fn sort_view(&mut self, view: &View, cmd: ViewCmd, title: &str) {
        let tab = self.page.tab;
        let done = self.view_command(view, tab, cmd);
        if done.as_ref().is_none_or(|d| d.refused) {
            let name = if self.page.slots.get(tab).is_some_and(|s| s.is_built()) { page::TABS[tab] } else { "" };
            self.refuse(commands_logic::sort_refusal(name, title));
        } else if done.is_some_and(|d| !d.preparing) {
            self.page.said = None;
        }
    }

    /// Keeps a setting of this front end's own: in the page's copy (recorded, never staged
    /// there), and in the file through the settings writer.
    fn keep(&mut self, key: &'static str, line: String) {
        self.page.settings.remember(key, line.clone());
        self.write_setting(key, line);
    }

    /// Gives the shown body's open popup (the columns' menu) an event; true when it took it.
    fn body_menu_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        if !self.page.slots.get(self.page.tab).is_some_and(|s| s.menu_open()) {
            return false;
        }
        let (w, h) = cx.size();
        let view = View { w, h, active: cx.focused(), maximized: cx.maximized(), caret_on: false, bar_active: false };
        self.body_event(cx, event, &view)
    }

    /// The shown tab's page has a text box with the keyboard (the Cleaners goal box): its
    /// frame. None on Search, while a popup is open, or while the window's own boxes or the
    /// menu bar have the keyboard.
    fn body_box(&mut self, popup: bool) -> Option<Rect> {
        if self.page.on_search() || popup || self.page.focus != Focus::Rows || self.page.strip.is_active() {
            return None;
        }
        self.page.slots.get_mut(self.page.tab).and_then(|s| s.body()).and_then(|b| b.typing())
    }

    /// The shown tab's page has a text box with the keyboard, under the same conditions as
    /// `body_box` (the page has the keyboard, no popup is open).
    fn page_box_has_keyboard(&self) -> bool {
        let p = &self.page;
        !p.on_search() && !self.popup_open() && p.focus == Focus::Rows && !p.strip.is_active()
            && p.slots.get(p.tab).and_then(|s| s.body_ref()).is_some_and(|b| b.box_has_keyboard())
    }

    /// Where the input method's window goes for the shown page's box.
    fn body_ime(&mut self) -> Option<Rect> {
        self.page.slots.get_mut(self.page.tab).and_then(|s| s.body()).and_then(|b| b.ime_rect())
    }

    fn body_caret(&mut self, anim: &mut mdshared_ui::anim::Animator, popup: bool, active: bool) -> Option<(Rect, bool)> {
        let rect = self.body_box(popup)?;
        let blink = self.blink;
        let body = self.page.slots.get_mut(self.page.tab)?.body()?;
        Some((rect, body.caret(anim, blink, active)))
    }

    /// The tab's page whose timer `name` is (the Cleaners goal box's edge scroll), by tab.
    fn timer_owner(&mut self, name: &str) -> Option<usize> {
        self.page.slots.iter_mut().position(|s| s.body().is_some_and(|b| b.owns_timer(name)))
    }

    /// A timer of a tab's page: given to the page whose it is. True when one took it.
    fn body_timer(&mut self, cx: &mut Cx<'_, Msg>, name: &str) -> bool {
        if !self.dispatch_body_timer(name, cx.now(), |body| { body.timer(cx, name); }) {
            return false;
        }
        cx.request_redraw_all();
        true
    }

    fn dispatch_body_timer(&mut self, name: &str, now: Instant, native: impl FnOnce(&mut dyn tabs::Body)) -> bool {
        let Some(tab) = self.timer_owner(name) else { return false };
        if let Some(body) = self.page.slots.get_mut(tab).and_then(|s| s.body()) {
            if !body.wake_timer(name, now) {
                native(body);
            }
        }
        true
    }

    fn register_body_timer(&mut self, register: impl FnOnce(&str, Instant)) {
        if let Some((name, at)) = self.page.slots.get_mut(self.page.tab).and_then(|slot| slot.body()).and_then(|body| body.redraw_timer()) {
            register(name, at);
        }
    }

    fn place_event(&mut self, event: &Event, now: Instant, register: impl FnOnce(&str, Instant)) -> bool {
        match event {
            Event::Resize { .. } => {
                if let Some(body) = self.page.slots.get_mut(self.page.tab).and_then(|slot| slot.body()) {
                    body.viewport_changed();
                }
            }
            Event::Moved { .. } => {}
            _ => return false,
        }
        register("place", self.place.changed(now));
        true
    }

    /// Gives the shown tab's built body an event; true when it took it.
    fn body_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event, view: &View) -> bool {
        let l = self.page.lay(view.w, view.h);
        let focused = view.active && !self.page.strip.is_active() && self.page.focus == Focus::Rows;
        let page = &mut self.page;
        let tree = page.shown_tree().cloned();
        let (whole, began, scan_id, scanning, filtered) = (page.tree.clone(), page.began, page.scan_id, page.header.job.is_some(), page.filter_on());
        let Some(body) = page.slots.get_mut(page.tab).and_then(|s| s.body()) else { return false };
        let f = Frame { view, pal: &page.pal, ink: &page.ink, high_contrast: page.high_contrast, icon_face: page.icon_face, tree: tree.as_ref(), focused, whole: whole.as_ref(), began, volumes: page.scan_volumes.as_slice(), scan_id, scanning, filtered };
        match body.event(cx, event, l.pane, &f) {
            Took::Unused => false,
            Took::Used => {
                if matches!(event, Event::Press { .. }) {
                    self.page.focus = Focus::Rows;
                }
                // the pointer is over the body: nothing of the window's is lit
                if matches!(event, Event::PointerMove { .. }) && self.page.hover.take().is_some() {
                    cx.request_redraw_all();
                }
                true
            }
            Took::Saved(key, line) => {
                self.keep(key, line);
                cx.request_redraw_all();
                true
            }
            Took::Tab(i) => {
                self.show_tab(cx, i);
                cx.request_redraw_all();
                true
            }
            Took::RestartAdmin => {
                self.run(cx, Cmd::RestartAdmin);
                true
            }
            Took::Delete { node, path } => {
                self.delete_advisor(node, &path);
                cx.request_redraw_all();
                true
            }
            Took::ScanAgain { scan_id, root } => {
                if self.review_scan_matches(scan_id, &root) {
                    self.ask_scan();
                    self.start_scan(cx, Source::Folder(root));
                    if self.page.header.job.is_some() {
                        self.page.said = Some("Review selection cleared. Choose what to clean after the scan.".into());
                    }
                } else {
                    self.refuse("The review's scan has changed. Pick items from the current scan.");
                }
                cx.request_redraw_all();
                true
            }
            Took::Map(ask) => {
                self.map_ask(&view_of(cx), cx.now(), ask);
                cx.request_redraw_all();
                true
            }
            Took::AiSetup => {
                self.open_settings(cx, sprawl_shell::prefs::Sec::Ai);
                true
            }
            Took::AiReview { cleaners } => {
                let tab = if cleaners { page::CLEANERS_TAB } else { page::ADVISOR_TAB };
                self.show_tab(cx, tab);
                if let Some(body) = self.page.slots[tab].body() { body.show_ai_proposals(); }
                cx.request_redraw_all();
                true
            }
            Took::AiFilter(filter) => {
                if self.page.tree.is_none() || self.page.header.job.is_some() {
                    self.page.said = Some("Scan a drive or folder before applying a map filter.".into());
                } else {
                    match if filter.is_empty() { Ok(filter) } else { sprawl_shell::search_logic::filter_word(&filter) } {
                        Ok(pattern) => {
                            self.page.filter.field_mut().set_text(&pattern);
                            self.apply_filter(false);
                            self.show_tab(cx, page::TREE_TAB);
                        }
                        Err(why) => self.page.said = Some(why),
                    }
                }
                cx.request_redraw_all();
                true
            }
            Took::RowMenu { surface, paths, picked, on_scan, x, y, by_key } => {
                self.page.focus = Focus::Rows;
                self.open_row_menu(self.view_target(surface, paths, picked, on_scan), x, y, by_key);
                cx.request_redraw_all();
                true
            }
            Took::WindowsMenu { path, on_scan, picked } => {
                let action = self.view_windows_action(path, on_scan, picked);
                self.run_row_action(cx, action);
                cx.request_redraw_all();
                true
            }
        }
    }
}

/// The window as the views' commands see it: its size and whether it has the keyboard.
pub(crate) fn view_of(cx: &Cx<'_, Msg>) -> View {
    let (w, h) = cx.size();
    View { w, h, active: cx.focused(), maximized: cx.maximized(), caret_on: false, bar_active: false }
}

/// What the footer says when a command reaches a view whose rows are still being prepared.
fn preparing_note(tab: usize) -> String {
    format!("{} is still preparing its list: try again once it is shown.", page::TABS[tab])
}

/// Explorer, which opens a folder in a window and a file with its default program.
fn explorer() -> PathBuf {
    std::env::var_os("SystemRoot").map(|w| PathBuf::from(w).join("explorer.exe")).unwrap_or_else(|| "explorer.exe".into())
}

impl Next {
    /// Open on results: Explorer opens each (the WinUI front end's `search_open`); one that is
    /// gone is said so. On a worker, since a path may be on a sleeping disk or a share.
    fn open_paths(&self, paths: Vec<RowPath>) {
        let Some(proxy) = self.proxy.clone() else { return };
        std::thread::spawn(move || {
            let said = open_rows_with(&paths, row_action::path_aliases, drives::volume_stamp,
                |p| std::fs::metadata(p).ok().map(|m| m.is_dir()),
                drives::resolved_volume_stamp,
                |p| std::process::Command::new(explorer()).arg(p).spawn().map(|_| ()));
            if let Some(said) = said {
                proxy.send(Msg::Said(said));
            }
        });
    }

    fn explore_paths(&mut self, rows: Vec<RowPath>) {
        if self.bench.is_some() {
            self.refuse("That command is unavailable during --map-times.");
            return;
        }
        let Some(proxy) = self.proxy.clone() else { return };
        std::thread::spawn(move || {
            if let Some(note) = explore_rows_with(&rows, drives::volume_stamp,
                |p| std::fs::metadata(p).ok().map(|m| m.is_dir()),
                |p| sprawl_core::local::directory(p).ok(),
                row_action::path_aliases,
                drives::resolved_volume_stamp,
                |window, check| sprawl_shell::explorer::reveal_window_with(window, check),
            ) {
                proxy.send(Msg::Said(note));
            }
        });
    }

    /// Start a console in the row's folder. The worker checks the drive when it runs.
    fn command_prompt(&self, row: RowPath) {
        let Some(proxy) = self.proxy.clone() else { return };
        std::thread::spawn(move || {
            let result = command_prompt_with(&row, drives::volume_stamp, Path::is_dir, |folder| {
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new("cmd.exe").arg("/K").current_dir(folder).creation_flags(0x10).spawn();
            });
            if let Err(why) = result { proxy.send(Msg::Said(Err(why))); }
        });
    }

    /// The free space of `subject`'s volume, asked on a worker (the disk may be asleep or a
    /// share slow to answer); the facts card shows it if it still names `subject` then.
    fn measure_space(&mut self, subject: PathBuf) -> SearchEffect {
        SearchEffect::MeasureSpace(subject, self.page.header.ask_space())
    }

    fn ask_space(&mut self, subject: PathBuf) {
        let asked = self.page.header.ask_space();
        self.fetch_space(subject, asked);
    }

    fn fetch_space(&self, subject: PathBuf, asked: u64) {
        let Some(proxy) = self.proxy.clone() else { return };
        std::thread::spawn(move || {
            let space = drives::disk_space(&subject);
            proxy.send(Msg::Space(subject, asked, space));
        });
    }

    fn known_scan_space(&self, root: &str) -> Option<(u64, u64)> {
        let hd = &self.page.header;
        hd.space.filter(|_| hd.subject().and_then(map::scan_drive).as_deref() == Some(root)).or_else(|| {
            self.page.welcome.drives.iter().find(|card| card.drive.root == root).and_then(|card| card.space)
        })
    }
}

/// Open each distinct path at most once, checking every selected row that supplies it.
fn open_rows_with(
    rows: &[RowPath],
    aliases: impl FnMut(&Path) -> row_action::PathAliases,
    mut probe: impl FnMut(&Path) -> Option<drives::VolumeStamp>,
    mut is_folder: impl FnMut(&Path) -> Option<bool>,
    mut resolved_probe: impl FnMut(&Path) -> Option<drives::VolumeStamp>,
    mut launch: impl FnMut(&Path) -> std::io::Result<()>,
) -> Option<Result<String, String>> {
    let mut said = None;
    let mut refused = None;
    for group in row_action::group_paths(rows, RowPath::named_path, aliases).into_iter().take(MAX_OPEN) {
        let (row, duplicates) = (group[0], &group[1..]);
        let result = (|| {
            with_verified(row, duplicates, RowUse::Open, &mut probe, |_, _| ())?;
            let path = row.named_path();
            let Some(folder) = is_folder(path) else {
                return Err(format!("{} isn't there any more. Scan again to update the results.", path.display()));
            };
            with_verified(row, duplicates, RowUse::Open, &mut probe, |_, _| ())?;
            for origin in duplicates.iter().copied().chain(std::iter::once(row)) {
                with_verified(origin, &[], RowUse::Open, &mut resolved_probe, |_, _| ())?;
                if !origin.has_volume() {
                    // Unstamped rows can still open. A local drive must resolve to its own volume.
                    if let Some(current) = probe(origin.named_path()) {
                        RowPath::new(origin.named_path().to_path_buf(), Some(current)).verify(&mut resolved_probe)?;
                    }
                }
            }
            launch(path).map_err(|err| format!("Couldn't open {}: {err}", path.display()))?;
            Ok(format!("{} {}", if folder { "Opened" } else { "Opening" }, path.display()))
        })();
        match result {
            Ok(note) => said = Some(note),
            Err(why) => { refused.get_or_insert(why); }
        }
    }
    refused.map(Err).or_else(|| said.map(Ok))
}

fn command_prompt_with(
    row: &RowPath,
    probe: impl FnMut(&Path) -> Option<drives::VolumeStamp>,
    is_dir: impl FnOnce(&Path) -> bool,
    launch: impl FnOnce(&Path),
) -> Result<(), String> {
    with_verified(row, &[], RowUse::Verified, probe, |path, recheck| {
        let folder = if is_dir(path) { path } else { path.parent().unwrap_or(path) };
        recheck()?;
        launch(folder);
        Ok(())
    })?
}

/// The folder "Scan here" reads for this row, or None when it is gone.
fn folder_to_scan(path: &Path) -> Option<PathBuf> {
    let folder = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
    folder.exists().then(|| folder.to_path_buf())
}

/// `paths` on the clipboard, one a line; what the footer says about it.
fn copy_paths(paths: &[PathBuf]) -> String {
    let text = paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\r\n");
    if !platform::set_clipboard_text(&text) {
        "Couldn't put the path on the clipboard.".into()
    } else if paths.len() == 1 {
        "Copied the path.".into()
    } else {
        format!("Copied {} paths.", paths.len())
    }
}

#[cfg(test)]
trait PageDrawHost {
    fn animation(&mut self) -> Option<&mut mdshared_ui::anim::Animator>;
    fn ime_focus(&mut self, rect: Option<Rect>);
}

impl Next {
    fn start(&mut self, now: Instant, finish: impl FnOnce(&mut Self, Settings, Option<Source>)) {
        let settings = self.settings.take().and_then(|reading| reading.join().ok()).unwrap_or_default();
        // once, before any rule runs (a scan may start next): the compression rule reads this
        // snapshot of the program folders, never the file (1.0.16's `main`)
        settings_host::apply_program_folders(&settings, self.program_folders);
        let startup_scan = self.apply_startup_settings(&settings, now);
        finish(self, settings, startup_scan);
    }

    fn event(&mut self, event: Event, map_layer: map::MapLayer, dispatch: impl FnOnce(&mut Self, Event, bool, bool)) {
        self.record_pointer(&event);
        let rebuilt = event == Event::LayersRebuilt;
        let resized = matches!(event, Event::Resize { .. } | Event::Scale(_));
        let mut create = rebuilt && self.page.map.layers_rebuilt(map_layer);
        if resized {
            self.page.map.rearm_retries();
            create |= self.map_layer_tried && self.page.map.layer.is_none();
        }
        dispatch(self, event, rebuilt, create);
    }

    fn finish_window_start(&mut self, cx: &mut Cx<'_, Msg>, settings: Settings, startup_scan: Option<Source>) {
        if self.ai_io.is_some() {
            sprawl_advisor::ELEVATED_CLAUDE_CODE.store((self.admin_io.get)(settings_ai::CLI_ADMIN_KEY), Ordering::Relaxed);
        }
        sprawl_shell::format::DECIMAL.store(settings.bool("decimal") == Some(true), Ordering::Relaxed);
        self.mode = settings_host::saved_mode(&settings);
        settings_host::apply_tuning(&settings);
        if self.mode != 0 {
            self.theme(cx, settings_host::dark_in(self.mode, self.page.dark));
        }
        self.marks.step("settings taken");
        if let Some(saved) = settings.get(PLACE_KEY) {
            cx.restore_place(saved);
            self.place = Saver::new().with_saved(saved);
        }
        self.marks.step("place restored");
        let proxy = cx.proxy();
        let _ = wiping::start_recovery(
            self.saves && !clean_flow::process_sealed(),
            sprawl_advisor::overwrite::sweep_wipe_mounts_report,
            wiping::inspect_leftovers,
            move |found| { proxy.send(Msg::WipeRecovered(found)); },
        );
        // The list of saved scans and every place are read on other threads: the box is on
        // screen and takes typing first, and the results fill in when they are read.
        if self.page.on_search() {
            self.open_search_places();
            self.watch_search_reads(cx);
        }
        let proxy = cx.proxy();
        self.read_startup_places(move |msg| proxy.send(msg));
        let proxy = cx.proxy();
        platform::watch_system_dark(move || {
            proxy.send(Msg::Theme);
        });
        if let Some(s) = self.seconds {
            cx.timer_at("close", cx.now() + Duration::from_secs(s));
        }
        if let Some(source) = startup_scan {
            if self.bench.is_some() {
                cx.timer_at("bench-deadline", cx.now() + map_bench::DEADLINE);
            }
            self.start_scan(cx, source);
        }
    }

    /// Row `i` of the activity list was chosen: the list closes and the job's tab opens. Nothing
    /// else happens: the list never stops or starts a job.
    fn activity_go(&mut self, cx: &mut Cx<'_, Msg>, i: usize) {
        if let Some(tab) = self.page.activity.tab_of(i) {
            self.page.activity.close();
            self.go_tab(cx, tab);
        }
    }

    /// Shows tab `i` as a press on its title does.
    fn go_tab(&mut self, cx: &mut Cx<'_, Msg>, i: usize) {
        self.show_tab(cx, i);
        if i == page::SEARCH_TAB {
            self.page.focus = Focus::Field;
        }
    }

    /// The pill, pressed and let go on: opens (or closes) the list.
    fn fire_pill(&mut self) {
        self.page.activity.toggle();
    }

    /// The open activity list is a popup: it takes the pointer over its card and the keys, and a
    /// press away from it closes it and goes no further. The pill's own press and
    /// release are the page's ([`Hover::Activity`]).
    fn activity_input(&mut self, w: f32, h: f32, event: &Event) -> ActivityOut {
        if !self.page.activity.open {
            return ActivityOut::Unused;
        }
        match event {
            Event::Key(k) if !k.repeat || matches!(k.name, Some(KeyName::Up | KeyName::Down)) => {
                match k.name.as_ref().map(|n| self.page.activity.key(n)) {
                    Some(activity::Key::Closed | activity::Key::Moved) => ActivityOut::Used,
                    Some(activity::Key::Go(tab)) => ActivityOut::Go(tab),
                    _ => ActivityOut::Unused,
                }
            }
            Event::PointerMove { x, y } if self.page.activity.card_holds(*x, *y) => {
                self.pointer = (*x, *y);
                self.page.hover = self.target(w, h, *x, *y);
                ActivityOut::Used
            }
            Event::Press { x, y, button: Button::Left, .. } => match self.page.activity.press_outcome(*x, *y) {
                mdshared_ui::flyout::Outcome::Inside => {
                    if let Some(i) = self.page.activity.row_at(*x, *y) {
                        self.page.armed.press(Hover::ActivityRow(i));
                    }
                    ActivityOut::Used
                }
                mdshared_ui::flyout::Outcome::Outside => {
                    self.page.activity.close();
                    ActivityOut::Swallowed
                }
                _ => ActivityOut::Unused,
            },
            Event::Release { x, y, button: Button::Left } if matches!(self.page.armed.held(), Some(Hover::ActivityRow(_))) => {
                let over = self.target(w, h, *x, *y);
                match self.page.armed.release(over.as_ref()) {
                    Some(Hover::ActivityRow(i)) => match self.page.activity.tab_of(i) {
                        Some(tab) => {
                            self.page.activity.close();
                            ActivityOut::Go(tab)
                        }
                        None => ActivityOut::Used,
                    },
                    _ => ActivityOut::Used,
                }
            }
            _ => ActivityOut::Unused,
        }
    }

    /// The folders still in `self.folders` after the start-up routing (a timing run, a query, a
    /// run that closes by itself) are Search's places: each is read on its own thread.
    /// A scan run has already taken its folders, so it reads none.
    fn read_startup_places(&mut self, send: impl Fn(Msg) -> bool + Clone + Send + 'static) {
        if self.bench.is_some() || self.folders.is_empty() {
            return;
        }
        let (folders, profile) = (std::mem::take(&mut self.folders), self.saves);
        self.page.rereads.startup_reads_started();
        std::thread::spawn(move || {
            std::thread::scope(|scope| {
                let mut workers = Vec::new();
                for Pending { label, read } in find::pending(&folders, profile) {
                    if !send(Msg::Reading(label.clone())) {
                        break;
                    }
                    let send = send.clone();
                    workers.push(scope.spawn(move || {
                        send(Msg::Place(label, read()));
                    }));
                }
                for worker in workers { let _ = worker.join(); }
            });
            send(Msg::StartupPlacesFinished);
        });
    }

    fn activate_welcome(&mut self, cx: &mut Cx<'_, Msg>, pane: Rect, action: welcome::Action) {
        self.page.welcome.focused = Some(action);
        match action {
            welcome::Action::Folder => self.run(cx, Cmd::SelectFolder),
            welcome::Action::RestartAdmin => self.run(cx, Cmd::RestartAdmin),
            welcome::Action::Earlier | welcome::Action::More => {
                self.page.welcome.scroll(pane, action == welcome::Action::More);
                self.page.hover = None;
            }
            _ => if let Some(target) = self.page.welcome.scan_target(action) {
                self.ask_scan();
                self.start_scan(cx, Source::Welcome(target));
            },
        }
    }

    /// The Welcome cards' keys (Tab, Enter, Space); the filter box has them while it has the keyboard.
    fn welcome_key(&mut self, pane: Rect, key: &mdshared_ui::host::KeyPress) -> Option<welcome::KeyAction> {
        if self.page.focus == Focus::Filter {
            return None;
        }
        self.page.welcome.key(pane, key)
    }

    fn window_event(&mut self, cx: &mut Cx<'_, Msg>, event: Event) {
        let event = self.theme_redraw.input(event);
        let _theme = self.page.theme_style().scope();
        let (w, h) = cx.size();
        let l = self.page.lay(w, h);
        if matches!(event, Event::Resize { .. } | Event::Scale(_)) {
            self.page.header.details_at = Rect::default();
        }
        if let Event::Modifiers(m) = &event {
            self.mods = *m;
        }
        // Deactivation or a body taking the pointer can bypass the regular hover handler.
        if let Some(before) = self.clear_caption_hover(&event, w) {
            self.redraw_hover(cx, Some(before));
        }
        // a press the window lost is let go of, everywhere, before anything else
        if press::is_lost(&event) {
            self.let_go(cx);
            self.settings_lost(cx, &event);
            self.search_window_event(&event, &l);
            if matches!(event, Event::Scale(_)) {
                self.page.map.invalidate_picks();
            }
            return;
        }
        if self.search_window_event(&event, &l) {
            cx.request_redraw_all();
        }
        // the window's place is saved once it has been still for a moment
        if self.place_event(&event, cx.now(), |name, at| cx.timer_at(name, at)) && matches!(event, Event::Moved { .. }) {
            return;
        }
        // The file-operation sheet stays in front of Settings and help, and the wipe's Stop
        // remains available while using them.
        if (self.settings_open.is_none() || self.page.deleting.wipe.is_some() || self.page.deleting.modal()) && self.delete_event(cx, &event) {
            return;
        }
        // the Settings page, when open, has every event but the title row's
        if self.settings_event(cx, &event) {
            return;
        }
        if self.setup_event(cx, &event) {
            return;
        }
        if self.page.help_card.is_some() {
            match event {
                Event::CloseRequested => return self.close_window(cx),
                Event::Theme { .. } | Event::Contrast(_) | Event::Resize { .. } => {}
                _ => {
                    self.help_card_event(&event);
                    cx.request_redraw_all();
                    return;
                }
            }
        }
        if self.rename_event(cx, &event) {
            return;
        }
        // the update bar, when no popup is over it
        self.updater.owner = winicon::hwnd(cx.window());
        if self.update_bar_event(&event) {
            if let Some(effect) = self.updater.pending.take() {
                self.update_effect(cx, effect);
            }
            cx.request_redraw_all();
            return;
        }
        // the popups first: the list of what runs, the menus of columns and rows, the picker's
        // list, then the bar
        match self.activity_input(w, h, &event) {
            ActivityOut::Unused => {}
            ActivityOut::Used => {
                cx.request_redraw_all();
                return;
            }
            ActivityOut::Swallowed => {
                // the press that closed the list is not also a press on what was under it
                cx.forget_click();
                cx.request_redraw_all();
                return;
            }
            ActivityOut::Go(tab) => {
                self.go_tab(cx, tab);
                cx.request_redraw_all();
                return;
            }
        }
        if self.columns_event(cx, &event) || self.search_popup_event(cx, &event) || self.body_menu_event(cx, &event) || self.row_menu_event(cx, &event) || self.map_menu_event(cx, &event) || self.drive_list_event(cx, &event) || self.strip_event(cx, &event) {
            return;
        }
        // the menu bar's shortcuts, which work with its menus closed, before the boxes and the
        // tab's page (a box would take Ctrl+Shift+C as its own Copy), but after a box's open
        // edit menu, which is a popup and takes the keys first
        if let Some((cmd, repeat)) = self.shortcut(&event) {
            if !repeat {
                self.run(cx, cmd);
            }
            return;
        }
        // Esc cancels a Delete's check before its question (1.0.16's `stop_scan`)
        if delete_host::is_escape(&event) && self.delete_cancel_check() {
            cx.request_redraw_all();
            return;
        }
        if let Event::Key(key) = &event {
            if self.page.welcome_shown() {
                if let Some(action) = self.welcome_key(l.pane, key) {
                    self.page.focus = Focus::Rows;
                    if let welcome::KeyAction::Activate(action) = action { self.activate_welcome(cx, l.pane, action); }
                    cx.request_redraw_all();
                    return;
                }
            }
        }
        // the filter box, on every tab: it answers its own presses, keys, menu and input method
        let filter_focused = self.page.focus == Focus::Filter;
        let out = if self.page.on_search() { FieldOutcome::Unused } else { self.page.filter.on_event(cx, &mut self.page.filter_input, l.filter, filter_focused, &event) };
        if out != FieldOutcome::Unused {
            // its caret, selection, input method or menu may have changed
            self.page.touch();
        }
        match out {
            FieldOutcome::Unused => {}
            FieldOutcome::Focus => {
                self.page.focus_filter_box();
                cx.request_redraw_all();
                return;
            }
            FieldOutcome::Edited => {
                self.page.said = None;
                cx.timer_at("filter", cx.now() + FILTER_WAIT);
                cx.request_redraw_all();
                return;
            }
            _ => return,
        }
        if self.page.tab == page::ABOUT_TAB && (l.pane.contains(self.pointer.0, self.pointer.1) || matches!(event, Event::Key(_))) && self.page.about_scroll.event(&event) {
            cx.request_redraw_all();
            return;
        }
        // The filter's open menu can cover the map and has already received the event.
        if self.map_event_to_host(cx, &event) {
            return;
        }
        if self.page.on_search() {
            // Esc closes the help list before the box's own Esc clears its words
            if let Event::Key(k) = &event {
                if self.close_help_on_esc(k.name.as_ref(), k.repeat) {
                    cx.request_redraw_all();
                    return;
                }
            }
            // the suggestions under the box may take Up, Down, Enter, Tab and Esc first
            if let Event::Key(k) = &event {
                if self.page.focus == Focus::Field && !k.repeat {
                    if let Some(name) = k.name.clone() {
                        if self.suggest_key(name, &l) {
                            cx.request_redraw_all();
                            return;
                        }
                    }
                }
            }
            // the search box: it answers its own presses, keys, menu and input method
            let focused = self.page.focus == Focus::Field;
            let out = self.page.field.on_event(cx, &mut self.page.input, l.field, focused, &event);
            if out != FieldOutcome::Unused {
                self.page.touch();
            }
            if self.search_field_edited(out, cx.now(), |name, due| cx.timer_at(name, due)) {
                cx.request_redraw_all();
                return;
            }
            match out {
                FieldOutcome::Unused => {}
                FieldOutcome::Focus => {
                    self.page.focus = Focus::Field;
                    cx.request_redraw_all();
                    return;
                }
                _ => return,
            }
            // then the results' scroll bar
            let (mut vp, bars) = self.bars(l.rows);
            let out = self.bar.input_event(cx, &mut vp, bars, &event);
            if out.scrolled {
                self.bar_scrolled(vp.offset.1 as f32);
            }
            if out.over {
                if self.page.hover.take().is_some() {
                    cx.request_redraw_all();
                }
                return;
            }
        } else if !self.page.welcome_shown() && (!matches!(event, Event::Key(_)) || self.page.focus == Focus::Rows) {
            // the tab's own page, when it has one; the window's chrome keeps its presses
            let over_chrome = match &event {
                Event::Press { x, y, .. } | Event::PointerMove { x, y } => !l.pane.contains(*x, *y),
                _ => false,
            };
            if !over_chrome {
                let view = View { w, h, active: cx.focused(), maximized: cx.maximized(), caret_on: false, bar_active: false };
                if self.body_event(cx, &event, &view) {
                    return;
                }
            }
        }
        match event {
            Event::PointerMove { x, y } => {
                if self.header_down {
                    // an edge being dragged, or a title on its way to another place
                    if self.page.table.drag_to(l.header, x, y) {
                        cx.request_redraw_all();
                    }
                    return;
                }
                let t = self.target(w, h, x, y);
                let in_text = if self.page.on_search() { self.page.field.text_rect(l.field).contains(x, y) } else { self.page.filter.text_rect(l.filter).contains(x, y) };
                cx.set_cursor(match t {
                    Some(Hover::Header(HeaderHit::Edge(_))) => Cursor::ResizeEw,
                    None | Some(Hover::Row(_)) if in_text => Cursor::Text,
                    _ => Cursor::Default,
                });
                self.set_hover(cx, t);
            }
            Event::PointerLeave => self.set_hover(cx, None),
            Event::Press { x, y, button: Button::Left, clicks } => {
                let t = self.target(w, h, x, y);
                // a press anywhere but on the suggestions puts them away
                if self.page.ui.suggest.is_some() && !matches!(t, Some(Hover::Suggest(_))) {
                    self.page.ui.suggest = None;
                    self.page.ui.highlight = None;
                    self.page.touch();
                }
                match t {
                    Some(Hover::Caption(_) | Hover::Tab(_) | Hover::Scan | Hover::Rescan | Hover::Coverage | Hover::Activity | Hover::ActivityRow(_) | Hover::Welcome(_)) => {
                        self.page.armed.press(t.unwrap_or(Hover::Clear));
                    }
                    Some(h @ (Hover::Chip(_) | Hover::FilterChip | Hover::Help | Hover::Recent | Hover::UseFilter | Hover::MapBtn | Hover::DeleteBtn | Hover::Scope | Hover::Example(_) | Hover::Suggest(_) | Hover::StripButton(_))) => {
                        self.page.armed.press(h);
                    }
                    Some(Hover::Drive) => {
                        let out = self.page.header.drive.press(self.page.header.picker_at, x, y);
                        self.picked(cx, out);
                    }
                    Some(Hover::Header(_)) => self.press_header(&l, x, y),
                    Some(Hover::Row(i)) => {
                        self.page.armed.press(Hover::Row(i));
                        let row = self.page.rows(l.rows).rect(l.rows, i);
                        if self.press_result(i, self.page.table.column_at(row, x) == Some(0), clicks) {
                            self.open_search_rows(cx);
                        }
                    }
                    Some(Hover::Clear | Hover::FilterClear) => {}
                    None if y < chrome::TITLE_H => {
                        if clicks == 2 {
                            cx.title_double_click();
                        } else {
                            cx.drag_window();
                        }
                        return;
                    }
                    None => {}
                }
                cx.request_redraw_all();
            }
            // a secondary press: the header's menu of columns, or a result's row menu (with
            // Shift held, Explorer's own menu at once)
            Event::Press { x, y, button: Button::Right, .. } => match self.target(w, h, x, y) {
                Some(Hover::Header(_)) => self.open_columns(cx, x, y),
                Some(Hover::Row(i)) if self.mods.shift => {
                    match self.search_menu(i, true, false) {
                        Some(SearchMenu::Windows(target)) => self.run_row(cx, RowCmd::Windows, target),
                        Some(SearchMenu::Rows(target)) => self.open_row_menu(target, x, y, false),
                        None => {}
                    }
                    cx.request_redraw_all();
                }
                Some(Hover::Row(i)) => {
                    self.search_row_menu(i, x, y, false);
                    cx.request_redraw_all();
                }
                _ => {}
            },
            Event::Release { x, y, button: Button::Left } => {
                if std::mem::take(&mut self.header_down) {
                    match self.page.table.release_at(l.header, x, y) {
                        HeaderRelease::Click(k) => {
                            if self.page.table.toggle_sort(k).is_some() {
                                self.search();
                                self.sort_gen = self.page.searching.then_some(self.gen);
                                self.save_table();
                            }
                        }
                        HeaderRelease::Resized(_) | HeaderRelease::Moved(_) => self.save_table(),
                        _ => {}
                    }
                    cx.request_redraw_all();
                    return;
                }
                if self.page.header.drive.pressed() {
                    let out = self.page.header.drive.release(self.page.header.picker_at, x, y);
                    self.picked(cx, out);
                    cx.request_redraw_all();
                    return;
                }
                let over = self.target(w, h, x, y);
                let Some(fired) = self.page.armed.release(over.as_ref()) else {
                    cx.request_redraw_all();
                    return;
                };
                match fired {
                    Hover::Caption(WinButton::Close) => return self.close_window(cx),
                    Hover::Caption(WinButton::Max) => cx.toggle_maximize(),
                    Hover::Caption(WinButton::Min) => cx.minimize(),
                    Hover::Tab(i) => {
                        self.show_tab(cx, i);
                        if i == page::SEARCH_TAB {
                            self.page.focus = Focus::Field;
                        }
                    }
                    // Scan scans what the picker says; while a scan reads, it is Stop
                    Hover::Scan if self.page.header.job.is_some() => self.stop_scan(),
                    Hover::Scan => self.scan_command(cx, "ScanButton"),
                    Hover::Rescan => self.scan_command(cx, "ScanAgain"),
                    Hover::Coverage => self.coverage_details(),
                    Hover::Activity => self.fire_pill(),
                    Hover::ActivityRow(i) => self.activity_go(cx, i),
                    Hover::Welcome(action) => self.activate_welcome(cx, l.pane, action),
                    h @ (Hover::Chip(_) | Hover::FilterChip | Hover::Help | Hover::Recent | Hover::UseFilter | Hover::MapBtn | Hover::DeleteBtn | Hover::Scope | Hover::Example(_) | Hover::Suggest(_) | Hover::StripButton(_)) => {
                        self.fire_search(cx.now(), h, &l);
                        self.watch_search_reads(cx);
                    }
                    _ => {}
                }
                cx.request_redraw_all();
            }
            Event::Wheel { dy, .. } if self.page.welcome_shown() && l.pane.contains(self.pointer.0, self.pointer.1) => {
                if dy != 0.0 && self.page.welcome.scroll(l.pane, dy < 0.0) {
                    self.page.armed.cancel();
                    self.page.hover = None;
                    cx.request_redraw_all();
                }
            }
            Event::Wheel { dy, .. } => {
                if self.page.on_search() && l.note.contains(self.pointer.0, self.pointer.1) {
                    if self.page.scroll_strip(dy) {
                        self.page.touch();
                        cx.request_redraw_all();
                    }
                } else if self.page.on_search() && self.page.help_shown() && l.rows.contains(self.pointer.0, self.pointer.1) {
                    let rows = mdshared_ui::rows::Rows::new(page::HELP_ROW, l.rows.h, self.page.ui.help_rows);
                    let to = rows.clamp_scroll(self.page.ui.help_scroll - dy);
                    if to != self.page.ui.help_scroll {
                        self.page.ui.help_scroll = to;
                        cx.request_redraw_all();
                    }
                } else if self.page.on_search() && l.rows.contains(self.pointer.0, self.pointer.1) {
                    let rows = self.page.rows(l.rows);
                    let to = rows.clamp_scroll(rows.scroll - dy);
                    if to != self.page.scroll {
                        self.page.scroll = to;
                        self.page.hover = self.target(w, h, self.pointer.0, self.pointer.1);
                        cx.request_redraw_all();
                    }
                }
            }
            // the Menu key or Shift+F10 on the results: the keyboard's row's menu, or with no
            // row the columns' menu
            Event::MenuKey { .. } if self.page.on_search() && self.page.focus == Focus::Rows && !self.page.help_shown() => self.menu_key(cx, &l),
            Event::Key(k) => {
                let Some(name) = k.name else { return };
                // Esc stops a scan when nothing on the page took it
                if name == KeyName::Escape && self.page.header.job.is_some() && !k.repeat {
                    self.stop_scan();
                    cx.request_redraw_all();
                    return;
                }
                if self.page.focus == Focus::Filter {
                    // Esc, Enter and Tab leave the filter box for the page
                    if matches!(name, KeyName::Escape | KeyName::Enter | KeyName::Tab) {
                        self.page.focus = if self.page.on_search() { Focus::Field } else { Focus::Rows };
                        cx.request_redraw_all();
                    }
                    return;
                }
                if !self.page.on_search() {
                    return;
                }
                match self.search_key(name, k.mods, k.repeat, &l) {
                    KeyAct::Unused => return,
                    KeyAct::Done => {}
                    KeyAct::Menu => return self.menu_key(cx, &l),
                    KeyAct::Open => self.open_search_rows(cx),
                    KeyAct::Rename => {
                        self.rename_command();
                        if self.page.rename.is_some() || self.page.deleting.modal() { cx.forget_click(); }
                    }
                    KeyAct::CopyFiles => self.search_copy_files(drives::scan_stamp, |paths, recheck| {
                        let Some(owner) = winicon::hwnd(cx.window()) else { return Ok(false) };
                        sprawl_shell::clipboard::copy_files_checked(owner, paths, recheck)
                    }),
                    KeyAct::Reveal => {
                        let action = self.resolve_search_reveal();
                        self.run_row_action(cx, action);
                    }
                }
                cx.request_redraw_all();
            }
            Event::Theme { dark } => {
                self.accent_changed();
                self.theme(cx, dark)
            }
            Event::Focus(true) if look::refresh_windows_palette() => {
                // the accent was changed in Windows' own Settings while this window was behind
                self.page.refresh_colors();
                cx.request_redraw_all();
            }
            Event::Contrast(_) => {
                self.accent_changed();
                let hc = cx.high_contrast();
                self.page.set_theme(self.page.dark, hc);
                cx.request_redraw_all();
            }
            Event::Focus(true) => cx.request_redraw_all(),
            Event::CloseRequested => self.close_window(cx),
            _ => {}
        }
    }
}

impl App for Next {
    type Message = Msg;

    fn start(&mut self, cx: &mut Cx<'_, Msg>) {
        self.marks.window = Some(Instant::now());
        self.proxy = Some(cx.proxy());
        self.post = Some(Poster::Host(cx.proxy()));
        let proxy = cx.proxy();
        self.page.map.history_wake = Some(Arc::new(move || { proxy.send(Msg::HistoryReady); }));
        let proxy = cx.proxy();
        self.history_disk_wake = Some(Arc::new(move || { proxy.send(Msg::HistoryDisk); }));
        // the views' scans are made on workers, which wake the window when one is ready
        let proxy = cx.proxy();
        views_body::wake_with(move || {
            proxy.send(Msg::Prepared);
        });
        // a count of what the "up to" items would free wakes it too: its figures are taken in
        // on the wake (the Advisor's poll), not at the next press or move
        sprawl_shell::cleanup_logic::wake_counts_with(views_body::wake);
        if self.profile {
            let proxy = cx.proxy();
            let mut bridge = mcp_bridge::Bridge::new(move || { proxy.send(Msg::McpFilters); });
            bridge.start();
            self.mcp = Some(bridge);
        }
        winicon::set(cx.window());
        self.marks.step("window icon set");
        // the map's device and shaders are made on a thread of their own meanwhile
        sprawl_map::gpu::prewarm();
        self.page.icon_face = cx.gfx().is_some_and(|g| g.has_system_icon(page::icon::SEARCH));
        self.marks.step("icon font asked");
        if cx.high_contrast() {
            self.page.set_theme(self.page.dark, true);
        }
        self.blink = platform::caret_blink_time();
        Next::start(self, cx.now(), |app, settings, folder| app.finish_window_start(cx, settings, folder));
    }

    fn event(&mut self, cx: &mut Cx<'_, Msg>, event: Event) {
        let map_layer = if event == Event::LayersRebuilt {
            map_host::MapFrameHost::map_layer(cx, &self.page.map)
        } else {
            map::MapLayer::Absent
        };
        Next::event(self, event, map_layer, |app, event, rebuilt, create| {
            if rebuilt {
                cx.request_redraw_all();
            }
            if create {
                cx.timer_at("map-layer", cx.now());
            }
            app.window_event(cx, event);
            app.watch_search_delete(cx);
        });
        self.publish_mcp();
    }

    fn message(&mut self, cx: &mut Cx<'_, Msg>, message: Msg) {
        if matches!(message, Msg::Changed) {
            // the watcher's batch is taken after a short wait, so a busy drive does not draw the
            // window again for each batch
            let due = self.changes_at.map_or(cx.now(), |at| (at + CHANGES_EVERY).max(cx.now()));
            cx.timer_at("changes", due);
            return;
        }
        let prepared = matches!(message, Msg::Prepared);
        if prepared {
            views_body::begin_wake();
        }
        let mut effects = Vec::new();
        let message = self.dispatch_search_message(&view_of(cx), message, |effect| effects.push(effect));
        for effect in effects {
            match effect {
                SearchEffect::Title(title) => cx.set_title(&title),
                SearchEffect::MeasureSpace(root, asked) => self.fetch_space(root, asked),
                SearchEffect::DiscoverDrives => self.request_search_drive_inventory(discover_search_drives),
                SearchEffect::LoadWelcome(observed, inventory) => {
                    let proxy = cx.proxy();
                    std::thread::spawn(move || proxy.send(Msg::Welcome(observed, welcome::Welcome::load(inventory))));
                }
                SearchEffect::ConfirmScanVolume(gen, root) => {
                    if let Some(post) = self.post.clone() {
                        std::thread::spawn(move || {
                            let stamp = drives::volume_stamp(Path::new(&root));
                            let observed = Instant::now();
                            post.send(Msg::ScanVolumeConfirmed(gen, observed, stamp));
                        });
                    }
                }
                SearchEffect::StartScan(source) => self.start_scan(cx, source),
                SearchEffect::SaveSnapshot(gen, snapshot) => {
                    if let Some(post) = self.post.clone() {
                        let job = snapshot.spawn(move |said| post.send(Msg::SnapshotWarning(gen, said)));
                        // the close waits for the saves still running; finished ones are let go
                        self.snapshot_saves.retain(|job| !job.is_finished());
                        self.snapshot_saves.push(job);
                    }
                }
                SearchEffect::Mode(mode) => self.set_mode(cx, mode),
            }
        }
        if let Some(message) = message {
            match message {
                Msg::Theme => self.theme(cx, platform::system_is_dark()),
                Msg::SetupChoices(id, choices) => self.take_setup_choices(id, choices),
                Msg::AlertStatus(id, status) => self.take_settings_alert_status(id, status),
                Msg::SettingsCommunityChoice(id, choice) => self.take_settings_community_choice(id, choice),
                Msg::PickerDone(answer) => {
                    let (close, source) = self.take_picker_answer(answer);
                    match close {
                        Some(PickerClose::Request) => return self.close_window(cx),
                        Some(PickerClose::Quit) => return self.quit_window(cx),
                        Some(PickerClose::Exit) => return self.exit_window(cx),
                        None => {}
                    }
                    if let Some(source) = source {
                        self.start_scan(cx, source);
                    }
                }
                Msg::Welcome(observed, welcome) if self.inventory_at == Some(observed) => {
                    if matches!(self.page.armed.held(), Some(Hover::Welcome(_))) { self.page.armed.cancel(); }
                    self.page.welcome.refresh_inventory(welcome);
                }
                Msg::Welcome(..) => return,
                Msg::Prepared => self.background(cx),
                Msg::McpFilters => {
                    if self.take_mcp_filter() {
                        self.apply_filter(false);
                    }
                }
                Msg::Update(answer) => {
                    self.updater.owner = winicon::hwnd(cx.window());
                    let effect = self.update_answer(answer);
                    if self.update_effect(cx, effect) {
                        return;
                    }
                }
                Msg::ScanHere(ask, folder) => {
                    if let Some(folder) = self.scan_here_answer(ask, folder) {
                        self.show_tab(cx, 0);
                        self.start_scan(cx, Source::RowFolder(folder));
                    }
                }
                _ => unreachable!("handled by dispatch_search_message"),
            }
        }
        if self.take_setup_close() {
            self.close_window(cx);
            return;
        }
        self.watch_search_reads(cx);
        self.watch_sync();
        self.publish_mcp();
        if prepared {
            cx.timer_at("prepared-draw", self.prepared_draw_at);
        } else {
            cx.request_redraw_all();
        }
    }

    fn timer_fired(&mut self, cx: &mut Cx<'_, Msg>, name: &str) {
        if name == "theme-motion" {
            for rect in self.theme_redraw.due(cx.now()) {
                cx.request_redraw(rect);
            }
            if let Some(at) = self.theme_redraw.deadline(cx.now()) {
                cx.timer_at(name, at);
            }
            return;
        }
        if name == "explorer-menu" {
            self.explorer_menu_retry_armed = false;
            self.read_explorer_menu();
            cx.request_redraw_all();
            return;
        }
        if name == "changes" {
            self.changes_asked.store(false, Ordering::SeqCst);
            let more = self.drain_changes(cx.now());
            if let Some(at) = changes_rearm(more, cx.now()) {
                cx.timer_at("changes", at);
            }
            cx.request_redraw_all();
            return;
        }
        if name == "update" {
            self.update_tick(cx.now(), |at| cx.timer_at("update", at));
            cx.request_redraw_all();
            return;
        }
        if name == "activity" {
            // a job reached the age at which the pill lists it
            let (w, h) = cx.size();
            let l = self.page.lay(w, h);
            for rect in self.poll_activity_damage(cx.now(), &l, cx.focused()) {
                if self.settings_open.is_none() {
                    cx.request_redraw(rect);
                }
            }
            if let Some(due) = self.page.activity.next_due() {
                cx.timer_at("activity", due);
            }
            return;
        }
        if let Some(redraw) = self.map_timer(&view_of(cx), cx.now(), name) {
            if redraw {
                cx.request_redraw_all();
            }
            return;
        }
        match name {
            "prepared-draw" => {
                self.prepared_draw_at = cx.now() + Duration::from_millis(33);
                cx.request_redraw_all();
                return;
            }
            "job-progress" => {
                self.progress_timer_armed = false;
                if self.settings_open.is_none() {
                    if self.page.header.job.is_some() && self.page.show_header {
                        let (w, h) = cx.size();
                        cx.request_redraw(header::cards(self.page.lay(w, h).cards).select);
                    }
                    if self.page.activity.shown() && self.page.theme_style().moves() {
                        cx.request_redraw(self.page.activity.pill);
                    }
                }
                return;
            }
            deleting::PROGRESS_TIMER => {
                if self.page.deleting.poll_progress(cx.now()) {
                    self.delete_settle();
                    cx.request_redraw_all();
                }
                self.watch_delete_progress(cx);
                return;
            }
            "close" => return self.close_window(cx),
            search_rename::FIELD_TIMER => {
                if let Some(rename) = &mut self.page.rename {
                    rename.timer(cx);
                }
                return;
            }
            search_delete::TIMER => {
                self.background(cx);
                self.watch_search_delete(cx);
                cx.request_redraw_all();
                return;
            }
            mutation_reread::TIMER => {
                self.poll_mutation_rereads(cx);
                cx.request_redraw_all();
                return;
            }
            "bench" | "bench-deadline" => return self.bench_timer(cx, name),
            "map-layer" => return self.create_map_layer(cx),
            "place" => {
                if let Some(value) = self.place.capture(cx.now(), cx.window()).filter(|_| self.saves) {
                    self.write_setting(PLACE_KEY, value);
                }
                return;
            }
            _ if self.settings_timer(cx, name) => return,
            _ if self.dispatch_search_timer(name, cx.now(), |due| cx.timer_at("search-reads", due)) => {
                cx.request_redraw_all();
                return;
            }
            _ if self.body_timer(cx, name) => return,
            "filter" => {
                self.apply_filter(false);
                cx.request_redraw_all();
                return;
            }
            _ => {}
        }
        let (w, h) = cx.size();
        let l = self.page.lay(w, h);
        let filter = self.page.filter.on_timer(cx, &mut self.page.filter_input, l.filter, name);
        let field = self.page.field.on_timer(cx, &mut self.page.input, l.field, name);
        if filter != FieldOutcome::Unused || field != FieldOutcome::Unused {
            // a drag's edge scroll moved a box's text
            self.page.touch();
        }
        let (mut vp, bars) = self.bars(l.rows);
        if self.bar.on_timer(cx, &mut vp, bars, name).scrolled {
            self.bar_scrolled(vp.offset.1 as f32);
        }
    }

    fn draw(&mut self, cx: &mut Cx<'_, Msg>, p: &mut Painter, damage: Rect) {
        if self.explorer_menu_pending && !self.explorer_menu_retry_armed {
            self.explorer_menu_retry_armed = true;
            cx.timer_at("explorer-menu", cx.now() + Duration::from_millis(300));
        }
        if let Some(b) = &mut self.bench {
            b.draw_start = Some(Instant::now());
        }
        let (w, h) = cx.size();
        let active = cx.focused();
        let style = self.page.theme_style();
        let _theme = style.scope();
        let draw_style = self.settings_open.as_deref().map_or(style, settings_page::SettingsPage::theme_style);
        draw_style.apply_motion_policy(&mut self.theme_anim);
        self.theme_anim.begin_frame(cx.now());
        self.theme_redraw.begin();
        let pal = self.page.pal;
        let material = mdshared_ui::theme::Palette { pane: pal.page, bar: pal.page, ..pal };
        cx.set_backdrop(style.backdrop, &material);
        cx.anim().set_policy(if self.page.looks.name("motion") == "none" {
            mdshared_ui::anim::Policy::Never
        } else {
            mdshared_ui::anim::Policy::System
        });
        let window = Rect::new(0.0, 0.0, w, h);
        self.watch_delete_progress(cx);
        self.watch_sync();
        let l = self.page.lay(w, h);
        let activity_damage = self.poll_activity_damage(cx.now(), &l, active);
        let popup = self.popup_open();
        let focused = self.typing_box() && active;
        let (body_box, caret_on) = self.frame_caret(cx.anim(), active);
        let view = View { w, h, active, maximized: cx.maximized(), caret_on, bar_active: self.bar.active().0 };
        if let Some(sp) = self.settings_open.as_mut() {
            // the Settings page fills the window under the title row
            let view = View { caret_on: active, bar_active: false, ..view };
            settings_host::paint_with_background(&self.page, sp, p, &view, Some(&mut self.theme_anim),
                |p| frost_ground(cx, p, &view, pal.page));
            let ime = sp.ime_rect();
            let modal = {
                let _motion = theme_style::motion_scope(Some(&mut self.theme_anim));
                self.page.paint_settings_file_operation(p, &view, cx.now())
            };
            cx.set_ime_focus(if modal { None } else { ime });
            self.snap_button(cx, w);
            self.marks.drawn.get_or_insert_with(Instant::now);
            self.schedule_theme_frame(cx, damage);
            return;
        }
        // the map moved on and its 3D frame drawn, before the menus' copy is looked at: a new
        // frame of it under an open menu is a change of what is under the menu
        self.page.place_menus(p, &view);
        let map = self.map_frame(cx, p, &view);
        // The menus are frosted: each keeps a blurred copy of the page under it, taken when it
        // opens. When this frame draws the page under an open menu with anything changed, the
        // menus are told first, and take a new copy. The copy is read from the frame, which
        // outside this frame's damage still holds the last frame's menu: a frame whose damage
        // does not hold the menus and the blur's reach round them (the caret's blink, the
        // tabs' line) leaves the copy as it is and asks for one that does.
        let reach = self.page.menu_bounds().map(|b| within(b.inset(-page::GLASS_REACH), Rect::new(0.0, 0.0, w, h)));
        match reach {
            Some(reach) => {
                let stamp = self.page.under_stamp(&view);
                let affected = within(reach, damage);
                if affected.w > 0.0 && affected.h > 0.0
                    && (self.under_asked || self.theme_redraw.intersects(affected) || self.under != Some(stamp))
                {
                    if holds(damage, reach) || self.under_asked {
                        self.page.under_changed();
                        (self.under, self.under_asked) = (Some(stamp), false);
                    } else {
                        cx.request_redraw(reach);
                        self.under_asked = true;
                    }
                }
            }
            None => (self.under, self.under_asked) = (None, false),
        }
        let activity = &self.page.activity;
        let old_bounds = [Some(activity.pill), activity.list_damage()];
        self.map_paint(cx, p, &view, map);
        let activity = &self.page.activity;
        let new_bounds = [Some(activity.pill), activity.list_damage()];
        // Painting measures the tabs and the flyout. A partial frame can discover a different
        // size or position, so also repaint any old or new pixels outside this frame's clip.
        for rect in activity_damage.chain(old_bounds.into_iter().zip(new_bounds)
            .filter(|(old, new)| old != new).flat_map(|(old, new)| [old, new].into_iter().flatten()))
        {
            let rect = within(rect, window);
            if rect.w > 0.0 && rect.h > 0.0 && within(rect, damage) != rect {
                cx.request_redraw(rect);
            }
        }
        self.publish_mcp();
        let show_offer = self.setup_wizard.is_none() && !popup && self.settings_refused().is_none();
        {
            let _motion = theme_style::motion_scope(Some(&mut self.theme_anim));
            if let Some(wizard) = &mut self.setup_wizard {
                if !self.page.deleting.overwrite_report_pending() {
                    wizard.paint(p, &self.page, &view);
                }
            } else if show_offer {
                if let Some(offer) = &mut self.setup_offer {
                    offer.paint(p, &self.page, &view);
                }
            }
        }
        if focused {
            // the caret's blink redraws its box only
            cx.animating(self.main_box_rect(&l));
        }
        if let Some(r) = self.page.rename.as_ref().and_then(search_rename::Dialog::ime_rect).filter(|_| active) {
            cx.animating(r);
        }
        if let Some(r) = body_box.filter(|_| active) {
            cx.animating(r);
        }
        self.register_body_timer(|name, at| cx.timer_at(name, at));
        self.update_tick(cx.now(), |at| cx.timer_at("update", at));
        // The scan status and activity pill repaint on their own cadence. Adding them to the
        // map's animation damage joins the top and bottom of the window into one large redraw.
        let scan_status = self.page.header.job.is_some() && self.page.show_header;
        let activity_pill = self.page.activity.shown() && self.page.activity.pill.w > 0.0 && style.moves();
        if (scan_status || activity_pill) && !self.progress_timer_armed {
            self.progress_timer_armed = true;
            cx.timer_at("job-progress", cx.now() + Duration::from_millis(67));
        }
        if let Some(due) = self.page.activity.next_due() {
            cx.timer_at("activity", due);
        }
        self.schedule_theme_frame(cx, damage);
        cx.set_ime_focus(self.main_ime_rect(&view, &l, body_box.is_some()));
        self.snap_button(cx, w);
        self.marks.drawn.get_or_insert_with(Instant::now);
    }

    fn presented(&mut self, cx: &mut Cx<'_, Msg>, report: &Presented) {
        let target = map_host::MapFrameHost::map_layer(cx, &self.page.map);
        let composed = report.ok && cx.last_layer_frame().is_some_and(|layer| layer.frame == report.frame && layer.committed);
        if self.map_presented(cx.now(), target, composed) {
            cx.request_redraw_all();
        }
        if report.ok {
            if self.bench.is_some() {
                self.bench_presented(cx);
            }
            if report.on_screen && self.page.map.layer.is_none() && !self.map_layer_tried {
                // Make the composition layer once the first frame is up.
                self.map_layer_tried = true;
                self.create_map_layer(cx);
            }
        }
        let drives_asked = self.drives_asked;
        Next::presented(self, FramePresentation::from(report), discover_search_drives, |next, at| next.finish_first_paint(cx, at));
        if !drives_asked && self.drives_asked && self.setup_on_first_frame() {
            cx.request_redraw_all();
        }
    }
}

/// Paint the frosted backdrop before the page and its content fade.
fn frost_ground(cx: &mut Cx<'_, Msg>, p: &mut Painter, view: &View, ground: mdshared_ui::gfx::Rgb) {
    if cx.frosted() {
        let window = Rect::new(0.0, 0.0, view.w, view.h);
        p.fill(window, ground);
        cx.frost(p, window);
    }
}

/// The fields of the host's report the application uses, without a window or its context.
struct FramePresentation {
    ok: bool,
    on_screen: bool,
    at: Instant,
}

impl From<&Presented> for FramePresentation {
    fn from(report: &Presented) -> Self {
        Self { ok: report.ok, on_screen: report.on_screen, at: report.at }
    }
}

impl Next {
    fn presented(&mut self, report: FramePresentation, discover: impl FnOnce() -> (drives::DriveInventory, DriveSpace) + Send + 'static, finish_timing: impl FnOnce(&mut Self, Instant)) {
        if !report.ok {
            return;
        }
        if report.on_screen && !self.drives_asked && !self.time && self.bench.is_none() {
            self.drives_asked = true;
            self.recover_history_on_startup();
            // The drive picker's list, read once the first frame is up: asking every drive
            // for its label can wake a sleeping disk, and the window need not wait for it.
            self.request_search_drive_inventory(discover);
        }
        if !self.time {
            return;
        }
        if !report.on_screen {
            // the first frame goes to the window while it is still hidden
            self.marks.presented_hidden.get_or_insert(report.at);
            return;
        }
        finish_timing(self, report.at);
    }

    fn finish_first_paint(&mut self, cx: &mut Cx<'_, Msg>, presented_at: Instant) {
        // The first frame the system took for a window that is shown: it holds the search box,
        // as every frame does. Timed from the process's creation as Windows recorded it.
        let m = &self.marks;
        let at = |t: Option<Instant>| t.map_or_else(|| "?".to_string(), |t| format!("{:.1}", clock::ms(t)));
        println!("first paint: {:.1} ms", clock::ms(presented_at));
        println!(
            "  from the process's creation{}: main entered {} ms, window made {} ms, first frame drawn {} ms, presented to the hidden window {} ms, shown and presented {:.1} ms",
            if clock::known() { "" } else { " (NOT KNOWN: counted from main instead)" },
            at(m.main),
            at(m.window),
            at(m.drawn),
            at(m.presented_hidden),
            clock::ms(presented_at),
        );
        let steps: Vec<String> = m.steps.iter().map(|(what, t)| format!("{what} {:.1}", clock::ms(*t))).collect();
        println!("  steps: {}", steps.join(", "));
        println!("  background {}, scale {}, size {:?}, window has the keyboard {}, icon font {}", cx.background(), cx.scale(), cx.size(), cx.focused(), self.page.icon_face);
        self.time = false;
        self.exit_window(cx);
    }

    /// A popup is open over the page (the bar's menus, the columns' menu, the row menu, a body's
    /// menu, the drive picker's list, a Search menu): the boxes do not have the keyboard meanwhile.
    fn popup_open(&self) -> bool {
        let p = &self.page;
        self.setup_wizard.is_some() || p.help_card.is_some() || p.rename.is_some() || p.deleting.modal() || p.activity.open || p.strip.is_active() || p.col_menu.is_some() || p.row_menu.is_some() || p.slots.get(p.tab).is_some_and(|s| s.menu_open()) || p.header.drive.is_open() || p.ui.menu_open() || p.map.menu.is_some()
    }

    /// The box that has the keyboard and takes typing: the search box on its page, or the filter
    /// box on any, while no popup is open.
    fn typing_box(&self) -> bool {
        let popup = self.popup_open();
        match self.page.focus {
            Focus::Field => self.page.on_search() && !popup,
            Focus::Filter => !popup,
            Focus::Rows => false,
        }
    }

    fn main_box_rect(&self, l: &page::Lay) -> Rect {
        match self.page.focus {
            Focus::Filter => l.filter,
            _ => l.field,
        }
    }

    fn frame_caret(&mut self, anim: &mut mdshared_ui::anim::Animator, active: bool) -> (Option<Rect>, bool) {
        if let Some(dialog) = &mut self.page.rename {
            return (None, dialog.blink_caret(anim, self.blink, active));
        }
        if let Some((rect, on)) = self.body_caret(anim, self.popup_open(), active) {
            return (Some(rect), on);
        }
        let focused = self.typing_box() && active;
        let (field, name) = if self.page.focus == Focus::Filter {
            (&mut self.page.filter, "filter")
        } else {
            (&mut self.page.field, "search")
        };
        (None, field.field_mut().blink_caret(anim, name, self.blink, focused))
    }

    fn schedule_theme_frame(&mut self, cx: &mut Cx<'_, Msg>, damage: Rect) {
        self.theme_anim.end_frame();
        let (w, h) = cx.size();
        let window = Rect::new(0.0, 0.0, w, h);
        if let Some(at) = self.theme_redraw.finish(&self.theme_anim, damage, window, cx.now()) {
            cx.timer_at("theme-motion", at);
        } else {
            cx.cancel_timer("theme-motion");
        }
    }

    #[cfg(test)]
    fn draw_main_page(&mut self, p: &mut Painter, view: &View, l: &page::Lay, host: &mut impl PageDrawHost) {
        self.page.paint(p, view, host.animation());
        host.ime_focus(self.main_ime_rect(view, l, false));
    }

    fn main_ime_rect(&mut self, view: &View, l: &page::Lay, body_box: bool) -> Option<Rect> {
        if !view.active || self.page.help_card.is_some() {
            return None;
        }
        if let Some(rename) = &self.page.rename {
            return rename.ime_rect();
        }
        if body_box { self.body_ime() } else { self.ime_rect(l) }
    }

    fn search_window_event(&mut self, event: &Event, l: &page::Lay) -> bool {
        match event {
            Event::Focus(false) => {
                self.lost_keyboard();
                true
            }
            Event::Resize { .. } => self.resized(l),
            _ => false,
        }
    }

    /// Where the input method's candidate window goes: by the text of the box that takes typing
    /// (the framed field gives no caret rectangle to place it exactly); None while no box does
    /// or a box's edit menu is open.
    fn ime_rect(&self, l: &page::Lay) -> Option<Rect> {
        let menu_open = self.page.input.menu_open() || self.page.filter_input.menu_open();
        let text_rect = if self.page.focus == Focus::Filter { self.page.filter.text_rect(l.filter) } else { self.page.field.text_rect(l.field) };
        (self.typing_box() && !menu_open).then_some(text_rect)
    }

    /// The window lost the keyboard (Alt+Tab): the release of Alt never comes, and the menus and
    /// the suggestions under the box close.
    fn lost_keyboard(&mut self) {
        self.page.strip.close();
        self.page.col_menu = None;
        self.page.row_menu = None;
        self.page.ui.close_menu();
        self.page.ui.suggest = None;
        self.page.ui.suggest_rows.clear();
        self.page.ui.highlight = None;
        self.page.header.drive.close();
        self.page.map.menu = None;
        if let Some(body) = self.page.slots.get_mut(self.page.tab).and_then(|s| s.body()) {
            body.hide();
        }
        self.page.touch();
    }

    /// The window was resized to the layout `l`: a menu of the Search page hangs from a button
    /// that moves with the size, and closes; the suggestions are laid out again under the box, and
    /// the one lit stays lit only while there is room to show it. Whether anything changed.
    fn resized(&mut self, l: &page::Lay) -> bool {
        let closed = self.page.ui.close_menu();
        let room = page::suggest_room(l);
        let lit = self.page.ui.highlight.take_if(|h| *h >= room).is_some();
        closed || lit
    }

    /// A left press on the results' header at `(x, y)`: the tick for every row (only while the
    /// rows are the answer to act on), or an edge or a title taken to be dragged.
    fn press_header(&mut self, l: &page::Lay, x: f32, y: f32) {
        if table::header_check_hit(&self.page.table, l.header, 0, x, y) {
            if self.page.live() {
                self.page.toggle_all();
            }
        } else if self.page.table.press_movable(l.header, x, y).is_some() {
            self.header_down = true;
        }
    }

    /// Windows 11's snap layouts over the maximize button, clear of the resize band.
    fn snap_button(&self, cx: &mut Cx<'_, Msg>, w: f32) {
        if !chrome::NATIVE_FRAME {
            let mut max = caption(w, WinButton::Max);
            if !cx.maximized() {
                max.y += window::EDGE;
                max.h -= window::EDGE;
            }
            cx.set_maximize_button(Some(max));
        }
    }

    /// The Menu key or Shift+F10 on the results: the keyboard's row's menu under the row, or
    /// with no row the columns' menu.
    fn menu_key(&mut self, cx: &mut Cx<'_, Msg>, l: &page::Lay) {
        match self.page.cursor {
            Some(i) => {
                let r = self.page.rows(l.rows).rect(l.rows, i);
                self.search_row_menu(i, r.x + 40.0, r.bottom(), true);
                cx.request_redraw_all();
            }
            None => self.open_columns(cx, l.header.x + 40.0, l.header.bottom()),
        }
    }
}

/// The old and new caption backgrounds, or none if a different control also changed hover.
fn caption_hover_damage(w: f32, hovers: [Option<Hover>; 2]) -> Option<[Option<Rect>; 2]> {
    let [before, after] = hovers.map(|hover| match hover {
        Some(Hover::Caption(button)) => Some(Some(caption(w, button))),
        None => Some(None),
        Some(_) => None,
    });
    Some([before?, after?])
}

/// The part of `r` inside `area`.
fn within(r: Rect, area: Rect) -> Rect {
    let (x, y) = (r.x.max(area.x), r.y.max(area.y));
    Rect::new(x, y, (r.right().min(area.right()) - x).max(0.0), (r.bottom().min(area.bottom()) - y).max(0.0))
}

/// Whether `outer` holds all of `inner`, to half a pixel.
fn holds(outer: Rect, inner: Rect) -> bool {
    outer.x <= inner.x + 0.5 && outer.y <= inner.y + 0.5 && outer.right() >= inner.right() - 0.5 && outer.bottom() >= inner.bottom() - 0.5
}

/// What the command line asked for.
#[derive(Default)]
pub(crate) struct Args {
    folders: Vec<PathBuf>,
    /// A restart as administrator from the Advisor (1.0.16's bare `--advisor`, in a run that is no
    /// picture: a picture's `--advisor <step>` is its own), the ticks it carried (each `--tick
    /// <path>`) and how many it could not (`--ticks-left <n>`); and the copy "Always run as
    /// administrator" started (`--elevated-restart`), which never restarts again.
    advisor_restart: bool,
    /// Started by Setup when it finished (`--from-setup`): an elevated start opens again as the
    /// user.
    from_setup: bool,
    /// Pictures only: the "Install Sprawl for all users?" card open (`--all-users`).
    all_users: bool,
    ticks: Vec<PathBuf>,
    ticks_left: usize,
    elevated_restart: bool,
    time: bool,
    seconds: Option<u64>,
    shot: Option<PathBuf>,
    query: Option<String>,
    dark: Option<bool>,
    scale: f32,
    size: (f32, f32),
    /// Pictures only: the tab shown, a menu of the bar open (its title, and how many rows
    /// down the keyboard went before Right), the columns' menu open, columns hidden.
    tab: Option<usize>,
    about: bool,
    shortcuts: bool,
    /// `--update-offer`: the update bar, with release notes made up for the picture;
    /// `--update-state <downloading|setup|waiting|failed|setup-failed>`: what its line says.
    update_offer: bool,
    update_state: Option<String>,
    /// `--resume-update <version>`: an elevated copy handed this version over to install.
    resume: Option<String>,
    coverage: bool,
    menu: Option<(String, usize)>,
    /// Pictures only: the menu is opened by a press on its title, as the pointer opens it (no
    /// access keys underlined), in place of the keyboard's way.
    by_pointer: bool,
    columns_menu: bool,
    hide: Vec<String>,
    /// Pictures only: a folder scanned as the scan on screen (the header's facts, the title),
    /// the filter box's text (applied to that scan), the header hidden, the drive picker's list
    /// open, the row menu open on a result, results picked, and the filter box focused.
    scan: Option<PathBuf>,
    filter: String,
    no_header: bool,
    drive_list: bool,
    welcome_fixture: bool,
    welcome_focus: bool,
    row_menu: Option<usize>,
    focus_filter: bool,
    /// Pictures of Search: the help list open, the suggestions under the box, the history's
    /// recent and pinned searches, a chip's menu (its number in the row), the saved searches' menu
    /// and the "Search in" menu open.
    help: bool,
    suggest: bool,
    recent: Vec<String>,
    pinned: Vec<String>,
    chip_menu: Option<usize>,
    saved_menu: bool,
    scope_menu: bool,
    scope_drives: String,
    reading_dates: bool,
    /// Pictures of Tree View and File View (`--tab 0` and `--tab 1`, over `--scan`): the scanned
    /// folder shown as another path, the levels of the tree opened, the rows picked (a click and
    /// Ctrl+clicks, then a Shift+click run; on Search, the results ticked), the titles clicked,
    /// the columns brought back, and the file type picked. `--row-menu` is a row of the view.
    shown_as: Option<PathBuf>,
    expand: usize,
    picks: Vec<usize>,
    run: Option<(usize, usize)>,
    sorts: Vec<usize>,
    show: Vec<String>,
    ext: Option<String>,
    /// Pictures only: the Settings page's section, the group picked in its rail, and a Find
    /// text (`--settings <section> [--group <n>] [--find <text>]`).
    settings: Option<String>,
    group: usize,
    find: String,
    /// Pictures of the map (`--map <view>`, `--paint <colour>`, `--hover <x>,<y>`, `--history
    /// <n>`, `--map-menu more|paint`, `--scanning`), on Tree View or File View over `--scan`.
    map: map_shot::MapShot,
    search_map: bool,
    history_root: Option<PathBuf>,
    /// `--map-times <folder> <out-dir>`: the map's measuring run in the window.
    map_times: Option<(PathBuf, PathBuf)>,
    /// Pictures only: the Cleaners page's steps (`--cleaners <step>`, repeatable).
    cleaners: Vec<String>,
    /// Pictures only: a copied theme's line pasted into the Settings page's draft (`--look`).
    look: Option<String>,
    /// Pictures only: the Settings option whose dropdown is open (`--open <key>`).
    open: Option<String>,
    /// Pictures only: Settings' registry Put back of the first backup listed (`--put-back
    /// ask|refused|result|long`): its question open, the bar's refusal while a clean-up runs,
    /// or what it says after (`long`: one that left values as they were).
    put_back: Option<String>,
    /// Pictures only: the Advisor page's steps (`--advisor <step>`, repeatable).
    advisor: Vec<String>,
    /// Pictures only: the manual Delete's card, question or message (`--delete <step>`; see
    /// `Deleting::picture`).
    delete: Option<String>,
    /// Pictures only: the Advisor's report made on a tab that shows the map (`--advised`), so
    /// the Risk and Owner colours have a report to colour from.
    advised: bool,
    /// Pictures only: what runs, for the activity pill (`--activity <jobs>`, a comma-separated
    /// list of `scan=<name>`, `filter`, `sort`, `names`, `drives=<a;b>`, `cleaners`, `fetch`,
    /// `preview`, `check`, `ai`, `dupes`, `cleanup=<TabAdvisor|TabCleaners>`), and its list open.
    activity: Option<sprawl_shell::jobs::Running>,
    activity_open: bool,
}

impl Args {
    fn search_picture(&self) -> bool {
        self.scan.is_some() || self.query.as_deref().is_some_and(|q| !q.is_empty()) || self.help || self.suggest || self.chip_menu.is_some()
            || self.saved_menu || self.scope_menu || !self.scope_drives.is_empty() || self.reading_dates
            || !self.recent.is_empty() || !self.pinned.is_empty() || self.columns_menu || self.row_menu.is_some()
            || !self.hide.is_empty() || self.drive_list
    }
}

/// The command line, or why it cannot be run: a `--screenshot` with no picture to write, or a
/// `--seconds` with no number, would otherwise open a window that writes the user's settings.
fn args() -> Result<Args, String> {
    args_from(legacy_command_line().into_iter())
}

fn args_from(it: impl Iterator<Item = std::ffi::OsString>) -> Result<Args, String> {
    let given: Vec<std::ffi::OsString> = it.collect();
    // a picture's flags are its own (its `--advisor <step>`); 1.0.16's restart flags are not one
    let picture = given.iter().any(|x| x == "--screenshot");
    let mut it = given.into_iter();
    let mut a = Args { scale: 1.0, size: page::SIZE, ..Args::default() };
    while let Some(x) = it.next() {
        let mut text = || it.next().map(|v| v.to_string_lossy().into_owned()).unwrap_or_default();
        match x.to_str() {
            Some("--time-first-paint") => a.time = true,
            Some(sprawl_shell::elevate::ADVISOR_ARG) if !picture => a.advisor_restart = true,
            Some(sprawl_shell::elevate::TICK_ARG) => a.ticks.extend(it.next().map(PathBuf::from)),
            Some(sprawl_shell::elevate::TICKS_LEFT_ARG) => a.ticks_left = text().parse().unwrap_or(0),
            Some(sprawl_shell::elevate::ELEVATED_RESTART_ARG) => a.elevated_restart = true,
            Some(sprawl_install::lifecycle::FROM_SETUP_ARG) => a.from_setup = true,
            Some("--all-users") => a.all_users = true,
            Some("--seconds") => a.seconds = Some(text().parse().map_err(|_| "--seconds needs the number of seconds to stay open".to_string())?),
            Some("--screenshot") => {
                let out = it.next().filter(|v| !v.to_string_lossy().starts_with("--"));
                a.shot = Some(out.map(PathBuf::from).ok_or("--screenshot needs the path of the picture to write")?);
            }
            Some("--query") => a.query = Some(text()),
            Some("--dark") => a.dark = Some(true),
            Some("--light") => a.dark = Some(false),
            Some("--scale") => a.scale = text().parse().ok().filter(|s: &f32| s.is_finite() && *s >= 0.5 && *s <= 4.0).unwrap_or(1.0),
            Some("--size") => {
                let v = text();
                if let Some((w, h)) = v.split_once('x').and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))) {
                    if w >= page::MIN_SIZE.0 && h >= page::MIN_SIZE.1 && w <= 8000.0 && h <= 8000.0 {
                        a.size = (w, h);
                    }
                }
            }
            Some("--about") => a.about = true,
            Some("--shortcuts") => a.shortcuts = true,
            Some("--update-offer") => a.update_offer = true,
            Some("--update-state") => a.update_state = Some(text()),
            Some(apply_arg) if apply_arg == sprawl_shell::update_apply::RESUME_ARG => a.resume = Some(text()),
            Some("--coverage") => a.coverage = true,
            Some("--tab") => a.tab = text().parse().ok().filter(|t| *t < page::TABS.len()),
            Some("--menu") => {
                let v = text();
                let (title, downs) = v.split_once(':').unwrap_or((&v, "0"));
                a.menu = Some((title.to_string(), downs.parse().unwrap_or(0)));
            }
            Some("--by-pointer") => a.by_pointer = true,
            Some("--columns-menu") => a.columns_menu = true,
            Some("--hide") => a.hide.push(text()),
            Some("--scan") => a.scan = it.next().map(PathBuf::from),
            Some("--filter") => a.filter = text(),
            Some("--no-header") => a.no_header = true,
            Some("--drive-list") => a.drive_list = true,
            Some("--welcome-fixture") => a.welcome_fixture = true,
            Some("--welcome-focus") => a.welcome_focus = true,
            Some("--row-menu") => a.row_menu = text().parse().ok(),
            Some("--focus") => a.focus_filter = text() == "filter",
            Some("--help-list") => a.help = true,
            Some("--suggest") => a.suggest = true,
            Some("--recent") => a.recent.extend(text().split('|').map(str::to_string)),
            Some("--pinned") => a.pinned.extend(text().split('|').map(str::to_string)),
            Some("--chip-menu") => a.chip_menu = text().parse().ok(),
            Some("--saved-menu") => a.saved_menu = true,
            Some("--scope-menu") => a.scope_menu = true,
            Some("--scope-drives") => a.scope_drives = text(),
            Some("--reading-dates") => a.reading_dates = true,
            Some("--show") => a.show.push(text()),
            Some("--as") => a.shown_as = Some(PathBuf::from(text())),
            Some("--expand") => a.expand = text().parse().unwrap_or(0),
            Some("--pick") => a.picks.extend(text().split(',').filter_map(|v| v.parse::<usize>().ok())),
            Some("--pick-run") => a.run = text().split_once('-').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))),
            Some("--sort") => a.sorts.extend(text().parse::<usize>().ok()),
            Some("--select-type") => a.ext = Some(text()),
            Some("--settings") => a.settings = Some(text()),
            Some("--group") => a.group = text().parse().unwrap_or(0),
            Some("--find") => a.find = text(),
            Some("--map") => a.map.view = Some(text()),
            Some("--search-map") => a.search_map = true,
            Some("--paint") => a.map.paint = Some(text()),
            Some("--hover") => a.map.hover = text().split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))),
            Some("--history") => a.map.history = text().parse().ok(),
            Some("--history-root") => a.history_root = Some(PathBuf::from(it.next().ok_or("--history-root needs a snapshot directory")?)),
            Some("--map-menu") => a.map.menu = Some(text()),
            Some("--scanning") => a.map.scanning = true,
            Some("--map-times") => {
                let folder = it.next().map(PathBuf::from).ok_or("--map-times needs a folder and a folder for its results")?;
                let out = it.next().map(PathBuf::from).ok_or("--map-times needs a folder for its results")?;
                a.map_times = Some((folder, out));
            }
            Some("--cleaners") => a.cleaners.push(text()),
            Some("--look") => a.look = Some(text()),
            Some("--open") => a.open = Some(text()),
            Some("--put-back") => a.put_back = Some(text()),
            Some("--advisor") => a.advisor.push(text()),
            Some("--delete") => a.delete = Some(text()),
            Some("--advised") => a.advised = true,
            Some("--activity") => a.activity = Some(picture_running(&text())?),
            Some("--activity-open") => a.activity_open = true,
            // a folder or drive; Explorer's "Scan with Sprawl" gives a drive's root as `C:"`
            _ => a.folders.push(PathBuf::from(sprawl_shell::explorer_menu::folder_arg(x))),
        }
    }
    Ok(a)
}

/// The release notes the `--update-offer` picture shows (Markdown, as a release's body is).
const UPDATE_OFFER_NOTES: &str = "- **Sprawl 2.0** runs on a new window toolkit\n- Search, Advisor and Cleaners keep their rules\n- Faster first paint\n- `Settings` has every section on one page\n\n## Fixes\n- The map keeps its place after a rescan\n- Cleaners lists what a clean-up would free before it runs\n- Recent searches stay on this PC";

/// What the update bar's line says in a picture of its state (1.0.16's words for each step), and
/// whether it is a failure (the warning colour) rather than something under way.
fn update_picture_status(state: Option<&str>) -> Result<(String, bool), String> {
    use sprawl_shell::update_apply as apply;
    Ok(match state {
        None | Some("ready") => (String::new(), false),
        Some("downloading") => ("Downloading 1 of 1: sprawl.exe (14.2 MB)".into(), false),
        Some("setup") => ("Downloading Setup (9.6 MB)...".into(), false),
        Some("waiting") => (apply::WAITING_FOR_ADMIN.into(), false),
        Some("failed") => (apply::failed_words("sprawl.exe didn't download intact; nothing was changed"), true),
        Some("setup-failed") => (apply::setup_failed_words(2), true),
        Some(other) => return Err(format!("--update-state {other}: one of ready, downloading, setup, waiting, failed, setup-failed")),
    })
}

/// The jobs a picture shows in the activity pill: `scan=Games,filter,drives=E:;F:,cleanup=TabCleaners`.
fn picture_running(spec: &str) -> Result<sprawl_shell::jobs::Running, String> {
    let mut r = sprawl_shell::jobs::Running::default();
    for part in spec.split(',').filter(|p| !p.is_empty()) {
        let (what, arg) = part.split_once('=').unwrap_or((part, ""));
        match what {
            "scan" => r.scan = Some(arg.to_string()),
            "filter" => r.filtering = true,
            "sort" => r.sorting = true,
            "names" => r.names = true,
            "drives" => r.drives = arg.split(';').map(str::to_string).collect(),
            "cleaners" => r.cleaners_read = true,
            "fetch" => r.fetch = true,
            "preview" => r.preview = true,
            "check" => r.check = true,
            "ai" => r.ai = true,
            "dupes" => r.dupes = true,
            "cleanup" => r.cleanup = Some(match arg {
                "TabCleaners" => "TabCleaners",
                _ => "TabAdvisor",
            }),
            other => return Err(format!("--activity: no job {other}")),
        }
    }
    Ok(r)
}

/// The box's words searched now, for a picture: the reads taken and the answer, as
/// [`Next::box_changed`] and [`Next::search`] make them.
fn picture_search(page: &mut Page) {
    let text = page.field.text().to_string();
    page.ui.reads = sprawl_shell::search_reads::reads_for(&text, std::time::SystemTime::now(), page.tree.as_deref(), &page.ui.reads);
    let reads = &page.ui.reads;
    let hits = if page.places.is_empty() || reads.plain.trim().is_empty() || reads.error.is_some() {
        Hits { query: reads.plain.clone(), dates: reads.dates, ..Hits::default() }
    } else {
        find::search(&page.places, &reads.plain, reads.dates, page.sort(), 1, &AtomicBool::new(false)).unwrap_or_default()
    };
    page.set_hits(Hits { gen: 1, place_gen: page.place_gen, ..hits }, 1);
}

fn scan_tip(method: sprawl_core::ScanMethod, elevated: impl FnOnce() -> bool) -> Option<String> {
    (method == sprawl_core::ScanMethod::Walk && !elevated()).then(|| ADMIN_TIP.into())
}

fn finish_screenshot_scan(page: &mut Page, tree: &Tree) {
    page.said = scan_tip(tree.method, || false);
    page.title = format!("[{}]  -  Sprawl", tree.root_path.display());
}

/// `--screenshot`: the window drawn into a bitmap and written as a PNG, with no window.
/// The folders given are read and the query searched before the picture is drawn, on this
/// thread. Nothing of the user's is read or written: no settings, no saved scans, no drives
/// (the picker lists the scanned folder's own drive, named plainly).
fn screenshot(a: &Args, out: &std::path::Path) -> Result<(), String> {
    seal_diagnostic_profile();
    let dark = a.dark.unwrap_or(true);
    let mut gfx = Gfx::new();
    let mut page = Page::with_policy(dark, false, &Settings::default(), gfx.has_system_icon(page::icon::SEARCH), run_policy(a));
    page.map.history_source = map::HistorySource::Fixture(a.history_root.clone());
    if let Some(section) = &a.settings {
        return settings_picture(a, section, &mut page, &mut gfx, out);
    }
    // a copied theme's line (`--look`): the colours the page is drawn in, as a pasted theme gives them
    if let Some((picks, mode)) = a.look.as_deref().and_then(sprawl_shell::theme_options::parse_line) {
        page.set_looks(picks);
        if let Some(m) = mode.filter(|m| *m != 0) {
            page.set_theme(m == 2, false);
        }
    }
    if a.about {
        page.tab = page::ABOUT_TAB;
    } else if let Some(tab) = a.tab {
        page.tab = tab;
    } else if a.welcome_fixture || !a.search_picture() {
        page.tab = page::TREE_TAB;
    }
    if a.welcome_fixture {
        page.welcome = welcome::fixture();
        if a.welcome_focus { page.welcome.focused = Some(welcome::Action::Folder); }
        let first = &page.welcome.drives[0];
        let space = first.space.map(|space| (first.drive.root.clone(), space));
        let drives = page.welcome.drives.iter().map(|c| Drive { root: c.drive.root.clone(), label: c.drive.label.clone(), kind: c.drive.kind }).collect();
        page.header.set_drives(drives, space);
    }
    page.show_header = !a.no_header;
    page.search_map = a.search_map;
    if page.on_search() {
        for title in &a.hide {
            let k = page.table.columns().iter().position(|c| c.title.eq_ignore_ascii_case(title)).ok_or_else(|| format!("no column {title}"))?;
            page.table.set_shown(k, false);
        }
        for &k in &a.sorts {
            let column = page.table.columns().get(k).ok_or_else(|| format!("no column {k}"))?.id;
            page.sort_by(column);
        }
    }
    let positional_scan = a.scan.is_none() && !page.on_search();
    for f in a.folders.iter().filter(|_| !positional_scan) {
        match find::scan(f, &[]) {
            Ok(place) => page.places.push(Arc::new(place)),
            Err(why) => page.failed.push((f.display().to_string(), why)),
        }
    }
    if let Some(query) = &a.query {
        page.field.field_mut().set_text(query);
    }
    if let Some(folder) = a.scan.as_ref().or_else(|| if positional_scan { a.folders.first() } else { None }) {
        let started = Instant::now();
        let combined = positional_scan && a.folders.len() > 1;
        let progress = Progress::new();
        let result = if combined {
            sprawl_core::scan_many_inventory(&a.folders, &progress)
        } else if positional_scan && folder.is_file() && folder.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
            sprawl_core::load_csv(folder, &progress)
        } else {
            sprawl_core::walk::inventory(folder, &progress)
        };
        let mut tree = result.map_err(|e| format!("{}: {e}", folder.display()))?;
        let secs = started.elapsed().as_secs_f64();
        // `--as`: the folder shown as another path, so no real path is on the picture
        let shown = if combined { tree.root_path.clone() } else { a.shown_as.clone().unwrap_or_else(|| tree.root_path.clone()) };
        tree.root_path = shown.clone();
        if combined {
            if let Some(parent) = &a.shown_as {
                for child in tree.nodes[ROOT].children.clone() {
                    let name = &mut tree.nodes[child].name;
                    if let Some(leaf) = Path::new(name).file_name() {
                        *name = parent.join(leaf).display().to_string();
                    }
                }
            }
        }
        let folder = &shown;
        let hd = &mut page.header;
        let root_text = folder.display().to_string();
        let letter = root_text.get(..3).filter(|r| r.ends_with(":\\")).unwrap_or(r"X:\").to_string();
        hd.set_drives(vec![Drive { root: letter, label: "Local Disk".into(), kind: 3 }], None);
        hd.status = format!("Scan complete in {:.2} seconds ({})", secs, commands_logic::method_label(tree.method)).into();
        hd.scanned = Some(Scanned::of(&tree, folder.clone(), secs));
        hd.set_scan_coverage(&tree, &progress, false, SystemTime::now(), Vec::new());
        hd.ended = true;
        finish_screenshot_scan(&mut page, &tree);
        let tree = Arc::new(tree);
        if !a.filter.is_empty() {
            let filtered = sprawl_core::filter_tree(&tree, a.filter.trim());
            page.header.status = filter_note(a.filter.trim(), &filtered);
            if let Some(s) = &mut page.header.scanned {
                let n = &filtered.nodes[ROOT];
                (s.bytes, s.files, s.folders, s.errors) = (n.size, n.files, n.folders, filtered.errors);
            }
            page.filtered = Some((a.filter.trim().to_string(), Arc::new(filtered)));
        }
        page.began = Some(std::time::SystemTime::now() - started.elapsed());
        // the scan is a place of Search, as the window makes it when a scan ends
        page.tree = Some(tree);
        page.tree_changed();
        page.places.retain(|p| !p.scan);
        if let Some(shown) = page.shown_tree() {
            let roots = search_places::current_roots(page.tree.as_deref());
            if let Some(place) = find::of_scan_with_roots(shown.clone(), roots, || true) {
                page.places.insert(0, Arc::new(place));
            }
        }
    }
    if !a.filter.is_empty() {
        page.filter.field_mut().set_text(&a.filter);
    }
    if !a.scope_drives.is_empty() {
        // For pictures only. The same scope menu receives these fixed-drive entries without
        // enumerating volumes or reading anything from their paths.
        let mut list = std::mem::take(&mut page.header.drives);
        for root in search_places::set_list(&a.scope_drives) {
            if !list.iter().any(|d| d.root == root) {
                list.push(Drive { root, label: "Local Disk".into(), kind: 3 });
            }
        }
        let space = page.header.picked_root().zip(page.header.space);
        page.header.set_drives(list, space);
    }
    // For the reading picture, the host has dispatched a real query but has yet to
    // consume the worker's answer. Other pictures draw the settled result.
    if a.reading_dates {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = Next::new(page, None, Vec::new(), true, None, Marks::default());
        app.search_tx = Some(tx);
        app.box_changed();
        if !app.page.date_reading {
            return Err("--reading-dates needs a live scan and a valid dc: or da: query".into());
        }
        page = app.page;
        app.search_tx.take();
        std::thread::spawn(move || search_worker(rx, run_job, |_| {}));
    } else if a.query.as_deref().is_some_and(|query| !query.is_empty()) {
        picture_search(&mut page);
    }
    if page.on_search() {
        for &i in &a.picks {
            page.toggle_pick(i);
        }
        if a.help {
            page.ui.help = true;
        }
        if !a.recent.is_empty() || !a.pinned.is_empty() {
            page.ui.history = Some(search_query::History { recent: a.recent.clone(), pinned: a.pinned.clone() });
        }
        let caret = page.field.field().caret().0;
        page.ui.suggest = search_query::suggest(page.field.text(), caret, &page.suggest_exts()).filter(|_| a.suggest);
    }
    if a.focus_filter {
        page.focus_filter_box();
    }
    // the activity pill with what the picture says runs (listed, as after 0.4 s), its list open
    if let Some(running) = &a.activity {
        let now = Instant::now();
        page.activity.poll(running, now);
        page.activity.poll(running, now + Duration::from_secs(1));
        if a.activity_open {
            page.activity.toggle();
        }
    }
    let (w, h) = a.size;
    let view = View { w, h, active: true, maximized: false, caret_on: true, bar_active: false };
    let mut bmp = mdshared_text::Bitmap::new((w * a.scale).round() as u32, (h * a.scale).round() as u32);
    let mut p = Painter::new(&mut bmp, &mut gfx, a.scale);
    // drawn once so the bar, the header and the rows know their places, then the menu asked
    // for is opened as the keyboard or a press would open it, and the picture drawn
    page.paint(&mut p, &view, None);
    if let Some((title, downs)) = &a.menu {
        let at = ["file", "options", "help"].iter().position(|t| t.eq_ignore_ascii_case(title)).ok_or_else(|| format!("no menu {title}"))?;
        if a.by_pointer {
            let title = page.strip.title_rect(at);
            let _ = page.strip.press(title.cx(), title.cy());
        } else {
            page.strip.open_menu(at);
        }
        for _ in 0..*downs {
            page.strip.key(&KeyName::Down, Mods::default());
        }
        if *downs > 0 {
            page.strip.key(&KeyName::Right, Mods::default());
        }
    }
    // the Advisor's report on the scan, made on this thread, when the picture asks for it on a
    // tab that has the map
    if a.advised {
        let l = page.lay(w, h);
        let tree = page.shown_tree().cloned();
        let (pal, ink, high_contrast, icon_face) = (page.pal, page.ink, page.high_contrast, page.icon_face);
        let whole = page.tree.clone();
        let f = Frame { view: &view, pal: &pal, ink: &ink, high_contrast, icon_face, tree: tree.as_ref(), focused: false, whole: whole.as_ref(), began: page.began, volumes: page.scan_volumes.as_slice(), scan_id: page.scan_id, scanning: false, filtered: page.filter_on() };
        let pic = Picture { advisor: a.advisor.clone(), history: a.history_root.clone(), ..Picture::default() };
        if let Some(body) = page.slots.get_mut(page::ADVISOR_TAB).and_then(|s| s.body()) {
            body.picture(&pic, l.pane, &f)?;
        }
    }
    // the map, when the tab shows one: set up as the flags ask, its frame drawn and read back
    if page.map_slot(&view).is_some() {
        map_shot::prepare(&mut page, &a.map, &view, a.scale, a.scan.as_deref())?;
    } else if a.map.wanted() {
        return Err("the map needs --scan <folder> and either --tab 0, --tab 1, or --search-map".into());
    }
    let l = page.lay(w, h);
    // a tab with a view in it: set up as the flags ask, over its own layout (drawn above)
    let mut view_row_menu = None;
    if !page.on_search() && page.slots.get(page.tab).is_some_and(|s| s.is_built()) {
        let pic = Picture { expand: a.expand, picks: a.picks.clone(), run: a.run, sorts: a.sorts.clone(), show: a.show.clone(), hide: a.hide.clone(), ext: a.ext.clone(), columns_menu: a.columns_menu, row_menu: a.row_menu, cleaners: a.cleaners.clone(), advisor: a.advisor.clone(), history: a.history_root.clone() };
        let tree = page.shown_tree().cloned();
        let (pal, ink, high_contrast, icon_face) = (page.pal, page.ink, page.high_contrast, page.icon_face);
        let whole = page.tree.clone();
        let f = Frame { view: &view, pal: &pal, ink: &ink, high_contrast, icon_face, tree: tree.as_ref(), focused: true, whole: whole.as_ref(), began: page.began, volumes: page.scan_volumes.as_slice(), scan_id: page.scan_id, scanning: false, filtered: page.filter_on() };
        if let Some(body) = page.slots.get_mut(page.tab).and_then(|s| s.body()) {
            view_row_menu = body.picture(&pic, l.pane, &f)?;
        }
        page.focus = Focus::Rows;
    }
    if let Some(Took::RowMenu { surface, paths, picked, on_scan, x, y, .. }) = view_row_menu {
        let paths = paths.into_iter().map(|path| RowPath::new(path, None)).collect();
        let mut m = RowMenu::new(Target { surface, paths, picked, on_scan, search: None, tile: None }, x, y, page::menu_look(), page.icon_face, true);
        for _ in 0..4 {
            m.menu.step(true);
        }
        page.row_menu = Some(m);
    }
    if a.columns_menu && page.on_search() {
        let at = page.table.cell(l.header, 2);
        let mut menu = Menu::new(page.table.column_menu("Reset columns", |c| c), at.cx(), l.header.bottom(), false).with_look(page::menu_look());
        menu.step(true);
        page.col_menu = Some(menu);
    }
    if page.on_search() {
        if let Some(k) = a.chip_menu {
            let at = page.ui.chips.get(k).copied().ok_or_else(|| format!("no chip {k}"))?;
            page.ui.menu = search_ui::chip_menu(k, &search_query::today(), at, page::menu_look()).map(|m| (search_ui::Anchor::Chip(k), m));
        }
        if a.saved_menu {
            let h = page.ui.history.clone().unwrap_or_default();
            page.ui.menu = Some((search_ui::Anchor::Saved, search_ui::saved_menu(&h, page.field.text(), true, l.recent, page::menu_look())));
        }
        if a.scope_menu {
            page.ui.menu = Some((search_ui::Anchor::Scope, page.scope_menu(l.scope)));
        }
    }
    if a.drive_list {
        let field = page.header.picker_at;
        let _ = page.header.drive.press(field, field.cx(), field.cy());
        let _ = page.header.drive.release(field, field.cx(), field.cy());
    }
    if let Some(i) = a.row_menu.filter(|_| page.on_search()) {
        // as a right-click on the row's name would open it, the pointer then on its fourth row
        let Some(&row) = page.hits.rows.get(i) else { return Err(format!("no result {i}")) };
        if !page.picks.contains(&row) {
            page.clear_picks();
        }
        page.cursor = Some(i);
        page.focus = Focus::Rows;
        let r = page.rows(l.rows).rect(l.rows, i);
        let target = page.search_target(page.target_rows());
        page.said = target.search_footer();
        let mut m = RowMenu::new(target, r.x + 150.0, r.cy(), page::menu_look(), page.icon_face, true);
        for _ in 0..4 {
            m.menu.step(true);
        }
        page.row_menu = Some(m);
    }
    if a.update_offer {
        let (status, warn) = update_picture_status(a.update_state.as_deref())?;
        let mut bar = update_bar::UpdateBar::new(
            "2.0.1",
            sprawl_shell::update_logic::offer_title("2.0.1"),
            sprawl_shell::update_logic::offer_sub(sprawl_shell::update_logic::current()),
            sprawl_shell::update_logic::plain(UPDATE_OFFER_NOTES),
            String::new(),
        );
        bar.set_status(&status, warn);
        page.update_bar = Some(bar);
    }
    if a.shortcuts {
        page.help_card = Some(help::Card::new(help::Content::Shortcuts));
    } else if a.all_users {
        page.help_card = Some(help::Card::new(help::Content::AllUsers));
    } else if a.coverage {
        let filter = page.filtered.as_ref().map_or("", |(pattern, _)| pattern.as_str());
        let rows = page.header.coverage_rows(filter).ok_or("--coverage needs --scan <folder>")?;
        page.help_card = Some(help::Card::new(help::Content::Coverage(rows)));
    }
    if let Some(step) = &a.delete {
        let scene = crate::deleting::Scene { shown: page.shown_tree().cloned(), whole: page.tree.clone(), filtered: page.filter_on(), began: page.began, kept: Vec::new(), busy: None, scan_id: page.scan_id, volumes: page.scan_volumes.as_slice().to_vec() };
        page.deleting.picture(&scene, step)?;
        // the sheet is drawn once to lay itself out, then the picture
        page.paint(&mut p, &view, None);
    }
    page.paint(&mut p, &view, None);
    bmp.write_png(out).map_err(|e| format!("{}: {e}", out.display()))
}

/// `--screenshot` with `--settings`: the window with the Settings page open, as Options >
/// Settings... shows it. Its store is the one that never writes, and its drives and lists are
/// [`settings_data::Env::demo`]'s (ten drives with `<section>+drives`): nothing of the user's is
/// read or written.
pub(crate) fn settings_picture(a: &Args, section: &str, page: &mut Page, gfx: &mut Gfx, out: &std::path::Path) -> Result<(), String> {
    let (plain, history) = settings_host::history_step(section);
    let (id, shown, env) = settings_host::picture_section(plain);
    let sec = sprawl_shell::prefs::Sec::by_id(id).ok_or_else(|| format!("no section {section}"))?;
    let at = sprawl_shell::prefs::Sec::ALL.iter().position(|s| *s == sec).unwrap_or(0);
    let mut sp = settings_host::build(shown, env, settings_host::store_for(false), at, page, page.dark);
    if let Some(step) = history {
        settings_host::picture_history(&mut sp, step);
    }
    sp.group = a.group;
    if !a.find.is_empty() {
        sp.find_text(&a.find);
    }
    if let Some(line) = &a.look {
        sp.paste_theme(Some(line));
        page.set_looks(sp.draft.picks().clone());
    }
    page.title = settings_host::TITLE.into();
    let (w, h) = a.size;
    let view = View { w, h, active: true, maximized: false, caret_on: true, bar_active: false };
    let mut bmp = mdshared_text::Bitmap::new((w * a.scale).round() as u32, (h * a.scale).round() as u32);
    let mut p = Painter::new(&mut bmp, gfx, a.scale);
    // drawn once so every part knows its place, then the picture
    for _ in 0..2 {
        settings_host::paint(page, &mut sp, &mut p, &view, None);
    }
    if let Some(key) = &a.open {
        if !sp.open_dropdown(key) {
            return Err(format!("no dropdown {key} on the page shown"));
        }
        settings_host::paint(page, &mut sp, &mut p, &view, None);
    }
    if let Some(step) = &a.put_back {
        settings_put_back_step(&mut sp, step)?;
        settings_host::paint(page, &mut sp, &mut p, &view, None);
    }
    bmp.write_png(out).map_err(|e| format!("{}: {e}", out.display()))
}

/// A picture's Settings Put back of the first backup listed (`--put-back <step>`): its question
/// open (`ask`), refused while a clean-up runs (`refused`), or answered with what a Put back says
/// after (`result`; `long`, one that left values as they were). Nothing is put back: the
/// answers are made of the shared words.
fn settings_put_back_step(sp: &mut settings_page::SettingsPage, step: &str) -> Result<(), String> {
    use sprawl_advisor::regclean::Restored;
    use sprawl_shell::reg_backups::{refusal, Answer, Busy};
    let title = sp.draft.env.backups.as_ref().and_then(|l| l.first()).map(|b| b.title.clone()).ok_or("no backups listed")?;
    let restored = match step {
        "ask" => {
            sp.ask_put_back(0, None);
            return Ok(());
        }
        "refused" => {
            sp.ask_put_back(0, refusal(Busy { cleanup: true, ..Busy::default() }));
            return Ok(());
        }
        "result" => Restored { written: 2, ..Restored::default() },
        "long" => Restored { written: 3, conflicts: (1..=9).map(|i| format!("TypedPaths\\url{i}")).collect(), not_removed: 2, ..Restored::default() },
        other => return Err(format!("no Put back step {other}")),
    };
    let said = restored.words(&title);
    sp.put_back_answered(Answer { said, restored: Some(restored) }, None);
    Ok(())
}

fn seal_diagnostic_profile() {
    sprawl_shell::settings::READ_ONLY.store(true, Ordering::Relaxed);
    sprawl_advisor::set_read_only(true);
}

/// What the footer says after Options > Add "Scan with Sprawl" to Explorer (1.0.16's words):
/// whether it was `done`, and whether it was to add (`on`) or remove.
fn explorer_menu_said(done: bool, on: bool) -> &'static str {
    match (done, on) {
        (true, true) => "Added \"Scan with Sprawl\" to the right-click menu of folders and drives.",
        (true, false) => "Removed \"Scan with Sprawl\" from Explorer.",
        (false, _) => "Couldn't change Explorer's menu.",
    }
}

/// What File > Copy file and size info says on a tab with no table of the scan's files.
const COPY_INFO_REFUSAL: &str = "Copy file and size info: open Tree View, File View or Search first.";

/// A picture or timed run is sealed. An interactive run can use its own profile.
fn run_policy(a: &Args) -> cleaners_page::Policy {
    cleaners_page::Policy::for_run(a.shot.is_some(), a.time || a.seconds.is_some() || a.map_times.is_some())
}

fn startup_settings(policy: cleaners_page::Policy, load: impl FnOnce() -> Settings + Send + 'static) -> Option<std::thread::JoinHandle<Settings>> {
    policy.profile.then(|| std::thread::spawn(load))
}

/// The machine for the installed copy's start steps (`sprawl_install::lifecycle`), with
/// "Scan with Sprawl" through its shared code.
fn machine() -> sprawl_install::lifecycle::Machine {
    sprawl_install::lifecycle::Machine { explorer_menu_installed: sprawl_shell::explorer_menu::installed, set_explorer_menu: sprawl_shell::explorer_menu::set }
}

/// The installed copy's steps before the window, as 1.0.16's `launch` ran them (a real run
/// only): the per-user copy opens the copy in Program Files instead (never an update's hand-off,
/// `resume`); after Setup an elevated start opens again as the user (unless "Always run as
/// administrator" is on). True when this copy ends here.
fn installed_copy_steps(sys: &mut impl sprawl_install::lifecycle::System, given: &[std::ffi::OsString], resume: bool, from_setup: bool, always_admin: impl FnOnce() -> bool) -> bool {
    if sprawl_install::lifecycle::redirect_to_all_users(sys, false, resume, given) {
        return true;
    }
    // the setting is read only for a start Setup made
    from_setup && sprawl_install::lifecycle::drop_admin_after_setup(sys, false, true, always_admin())
}

/// 1.0.16's `restart_elevated_first`: with "Always run as administrator" on, this copy not
/// elevated and allowed to be, and no hand-off or earlier restart (`elevated_restart`) on the
/// command line, the per-user copy is removed first (from Program Files) and the elevated copy
/// is started with this copy's arguments. True when it started.
fn always_admin_restart_first(elevated_restart: bool) -> bool {
    let given: Vec<String> = std::env::args_os().skip(1).map(|x| x.to_string_lossy().into_owned()).collect();
    let hand_off = given.iter().any(|x| x == "--resume-update" || x == "--remove-per-user");
    // the setting is read only after the checks that need no file
    if !sprawl_shell::elevate::always_admin_restart(false, hand_off, elevated_restart, sprawl_core::is_elevated(), sprawl_shell::elevate::may_elevate(), true) {
        return false;
    }
    if Settings::load().bool("oAlwaysAdmin") != Some(true) {
        return false;
    }
    let Some(line) = sprawl_shell::elevate::always_admin_args(&given) else { return false };
    // installed for all users now: the per-user copy is removed by this copy, as the user, before
    // the restart (the elevated copy may run as another administrator account, whose profile
    // doesn't hold it)
    sprawl_shell::explorer_menu::with_install_cleanup(|| sprawl_install::lifecycle::remove_per_user_before_restart(&mut machine()));
    sprawl_shell::elevate::restart_elevated_apart(line)
}

/// 1.0.16's start between the command line and the window, in its order (`main`): the folders
/// of DiskTree (Sprawl's name before 0.1.0) become Sprawl's first, since the settings the
/// restart and the installed copy's steps read are in the folders they move to; then "Always
/// run as administrator"'s restart; then a panic's note (`sprawl_shell::crash_log`). A run
/// without its profile (a timed run) moves nothing and never restarts. True when this copy ends
/// here (it restarted elevated).
fn profile_start(profile: bool, migrate: impl FnOnce(), restart: impl FnOnce() -> bool, crash_note: impl FnOnce()) -> bool {
    if profile {
        migrate();
        if restart() {
            return true;
        }
    }
    crash_note();
    false
}

/// 1.0.16's command line, before anything else starts (`sprawl_shell::legacy_args`): the
/// scheduled alert task's `--check` and an MCP client's `--mcp` never open a window; Settings >
/// Apps' `--uninstall [/S]` is the shared uninstall, and `--remove-per-user` the helper an
/// elevated copy starts as the user (`run_install_route`). What opens the window is given to the
/// window's parser as it came.
fn legacy_command_line() -> Vec<std::ffi::OsString> {
    use sprawl_shell::legacy_args::Route;

    let given: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let route = sprawl_shell::legacy_args::route(&given);
    let run = || run_install_route(&route, &mut machine(), sprawl_install::setup::uninstall);
    let exit = if matches!(route, sprawl_shell::legacy_args::Route::RemovePerUser) {
        sprawl_shell::explorer_menu::with_install_cleanup(run).unwrap_or(Some(1))
    } else {
        run()
    };
    if let Some(code) = exit {
        std::process::exit(code);
    }
    match route {
        Route::Mcp => {
            let args: Vec<_> = given.iter().map(|a| a.to_string_lossy().into_owned()).collect();
            sprawl_advisor::mcp::main(&args, || {
                settings_host::apply_program_folders(&Settings::load(), sprawl_advisor::program_folders::load);
            });
            std::process::exit(0);
        }
        Route::Check => {
            alert::check();
            std::process::exit(0);
        }
        Route::MigrateAlertTask => std::process::exit(0),
        Route::Open(rest) => rest,
        Route::Uninstall { .. } | Route::RemovePerUser => unreachable!("handled by run_install_route"),
    }
}

/// The installed copy's two routes, run: `--uninstall [/S]` (`uninstall(quiet)`) and the
/// `--remove-per-user` helper (only from Program Files, only unelevated). Some(exit code) when
/// this run ends here.
fn run_install_route(route: &sprawl_shell::legacy_args::Route, sys: &mut impl sprawl_install::lifecycle::System, uninstall: impl FnOnce(bool)) -> Option<i32> {
    match route {
        sprawl_shell::legacy_args::Route::Uninstall { silent } => {
            uninstall(*silent);
            Some(0)
        }
        sprawl_shell::legacy_args::Route::RemovePerUser => {
            sprawl_install::lifecycle::remove_per_user_helper(sys, false);
            Some(0)
        }
        _ => None,
    }
}

fn main() {
    let main = Instant::now();
    clock::born();
    let a = match args() {
        Ok(a) => a,
        Err(why) => {
            eprintln!("sprawl: {why}");
            std::process::exit(2);
        }
    };
    if let Some(out) = &a.shot {
        if let Err(e) = screenshot(&a, out) {
            eprintln!("sprawl: {e}");
            std::process::exit(1);
        }
        return;
    }
    let policy = run_policy(&a);
    if !policy.profile {
        seal_diagnostic_profile();
    }
    // DiskTree's folders become Sprawl's; "Always run as administrator" asks for the elevated
    // copy (the UAC prompt shows) before the window, and this copy quits (declined, it goes on
    // without administrator rights; never for a timed run, nor a copy that restart started);
    // then a panic leaves its note in crash.log
    if profile_start(policy.profile, sprawl_advisor::config::migrate_old_folders, || always_admin_restart_first(a.elevated_restart), sprawl_shell::crash_log::install) {
        std::process::exit(0);
    }
    let mut removal = None;
    let mut alert_task = alert_task::Task::default();
    if policy.profile {
        let given: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        if installed_copy_steps(&mut machine(), &given, a.resume.is_some(), a.from_setup, || Settings::load().bool("oAlwaysAdmin") == Some(true)) {
            std::process::exit(0);
        }
        // from Program Files: the per-user copy goes, as the user, on a thread of its own (its
        // uninstaller is waited for up to a minute, which 1.0.16 did before its window); joined
        // when the window has closed, so "Scan with Sprawl" is always put back
        alert_task = alert_task::Task::system();
        let renew = alert_task.clone();
        removal = Some(std::thread::spawn(move || {
            if sprawl_core::is_elevated() {
                // The unelevated helper takes the lock in the account whose menu it restores.
                sprawl_install::lifecycle::remove_per_user_at_start(&mut machine(), false);
            } else {
                sprawl_shell::explorer_menu::with_install_cleanup(|| {
                    sprawl_shell::explorer_menu::migrate_port();
                    sprawl_install::lifecycle::remove_per_user_at_start(&mut machine(), false);
                });
            }
            // The old copy's uninstaller can remove the task. Renew it for this copy afterward.
            renew.renew(&Settings::load());
        }));
    }
    // The settings (one small file) are read on another thread while the window is made: the
    // window's place, the table's columns and the menus' ticks need them before the first
    // frame, and the read costs a few milliseconds the window need not wait for.
    let reading = startup_settings(policy, Settings::load);
    let mut marks = Marks { main: Some(main), ..Marks::default() };
    marks.step("arguments read");
    let dark = platform::system_is_dark();
    marks.step("theme asked");
    let mut page = Page::with_policy(dark, false, &Settings::default(), false, policy);
    if !policy.profile {
        page.map.history_source = map::HistorySource::Fixture(None);
    }
    marks.step("page made");
    let mut app = Next::new(page, reading, a.folders, a.time, a.seconds, marks);
    app.alert_task = alert_task;
    // the one window that may restart elevated and write the administrator permissions (a timed
    // run keeps the seams that do nothing)
    if policy.profile {
        sprawl_advisor::use_offline_check(|| Settings::load().offline());
        sprawl_advisor::config::record_key_host();
        sprawl_advisor::llm::use_saved_api_keys_only();
        app.ai_io = Some(settings_ai::Io::SYSTEM);
        if let Ok(exe) = std::env::current_exe() {
            sprawl_advisor::llm::set_mcp_exe(exe);
        }
        app.elevate = ElevateIo::SYSTEM;
        app.updater.network_settings = Some(Arc::new(Settings::load));
        app.admin_io = settings_data::AdminIo::SYSTEM;
    }
    if a.advisor_restart {
        app.advisor_restart = Some((sprawl_shell::elevate::carried_ticks(&a.ticks), a.ticks_left));
    }
    // an elevated copy handed its update over: taken only when this copy is not elevated
    match sprawl_shell::update_apply::resume_request(a.resume, sprawl_core::elevation().ok(), sprawl_shell::update_logic::current()) {
        Some(Ok(version)) => app.updater.resume = Some(version),
        Some(Err(why)) => app.updater.resume_error = Some(why),
        None => {}
    }
    // the one window that may add, remove and move "Scan with Sprawl" (a timed run is sealed:
    // the shared code then touches nothing)
    app.explorer_menu = settings_data::MenuIo::SYSTEM;
    // Searched as soon as a place is read. An explicit empty query also opens Search.
    app.set_launch_query(a.query.as_deref());
    if let Some((folder, out)) = a.map_times {
        app.configure_benchmark(folder, out);
    }
    // `dark` is kept by the host through the system's settings changes (the toolkit's W14)
    // the map's 3D frame is shown by a composition layer in its slot (toolkit's J1 layers)
    let config = Config::new(page::TITLE).size(page::SIZE.0, page::SIZE.1).min_size(page::MIN_SIZE.0, page::MIN_SIZE.1).app_id("Sprawl").dark(dark).background_from_env().layers(true);
    let run = host::run(config, app);
    // the per-user copy's removal finishes, the window already gone (nobody waits visibly)
    if let Some(removal) = removal {
        let _ = removal.join();
    }
    if let Err(e) = run {
        eprintln!("sprawl: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use crate::row_action::{ROW_DRIVE_CHANGED, ROW_VOLUME_UNRECORDED};
    mod admin_restart;
    mod batch2;
    mod explorer_menu;
    mod help_nav;
    mod all_users_install;
    mod install_lifecycle;
    mod history_walk;
    use super::*;
    use crate::listing::tests::tree_of;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The window's state as `main` makes it, with no window: no proxy, so no worker starts.
    fn next() -> Next {
        Next::new(Page::new(true, false, &Settings::default(), false), None, Vec::new(), true, None, Marks::default())
    }

    /// A folder of its own in the temp folder, removed when dropped.
    fn temp(tag: &str) -> sprawl_core::local::OwnedDir {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/search-places-test-fixtures");
        std::fs::create_dir_all(&base).unwrap();
        sprawl_core::local::OwnedDir::create_in(&base, &format!("sprawl-next-{tag}")).unwrap()
    }

    #[test]
    fn an_export_never_writes_over_a_file_and_takes_the_next_free_name() {
        let dir = temp("export");
        let tree = tree_of(&[("a.bin", 0, 10, false)]);
        let earlier = dir.path().join("Sprawl export 2026-12-10 10.15.csv");
        std::fs::write(&earlier, b"an earlier export").unwrap();
        let (path, res) = export_new(dir.path(), "2026-12-10 10.15", &tree);
        res.unwrap();
        assert_eq!(path, dir.path().join("Sprawl export 2026-12-10 10.15 (2).csv"));
        assert_eq!(std::fs::read(&earlier).unwrap(), b"an earlier export", "the earlier file is untouched");
        let (third, res) = export_new(dir.path(), "2026-12-10 10.15", &tree);
        res.unwrap();
        assert_eq!(third, dir.path().join("Sprawl export 2026-12-10 10.15 (3).csv"));
        // what was written loads back as the tree it was made from
        let back = sprawl_core::load_csv(&path, &Progress::new()).unwrap();
        assert_eq!(back.nodes[ROOT].size, 10);
        // the first name is the WinUI front end's own
        let (first, _) = export_new(dir.path(), "2026-12-10 10.16", &tree);
        assert_eq!(first.file_name().unwrap(), "Sprawl export 2026-12-10 10.16.csv");
    }

    #[test]
    fn export_writes_the_tree_the_views_show_and_waits_for_a_filter_being_worked_out() {
        let mut n = next();
        assert!(matches!(n.export_scope(), Ok(None)), "nothing with no scan on screen");
        let whole = Arc::new(tree_of(&[("a.mp4", 0, 10, false), ("b.txt", 0, 20, false)]));
        n.page.tree = Some(whole.clone());
        assert!(n.export_scope().unwrap().is_some_and(|t| Arc::ptr_eq(&t, &whole)));
        // typed in the filter box, not yet applied: refused
        n.page.filter.field_mut().set_text("*.mp4");
        assert!(n.export_scope().is_err());
        n.page.filtering = Some("*.mp4".into());
        assert!(n.export_scope().is_err(), "being made");
        n.page.filtering = None;
        let filtered = Arc::new(sprawl_core::filter_tree(&whole, "*.mp4"));
        n.page.filtered = Some(("*.mp4".into(), filtered.clone()));
        let scope = n.export_scope().unwrap().unwrap();
        assert!(Arc::ptr_eq(&scope, &filtered), "the filter's view, as the WinUI front end exports its shown tree");
        assert_eq!(scope.nodes[ROOT].size, 10);
    }

    #[test]
    fn file_types_export_writes_the_visible_scan_once_at_the_release_name() {
        let dir = temp("export-types");
        let stamp = "2026-12-10 10.15";
        let path = dir.path().join("Sprawl file types 2026-12-10 10.15.csv");
        let mut n = next();
        n.export_file_types(dir.path(), stamp);
        assert!(!path.exists());

        let mut whole = tree_of(&[("a.mp4", 0, 10, false), ("b.txt", 0, 20, false)]);
        whole.nodes[2].allocated = 512;
        n.page.filtered = Some(("*.txt".into(), Arc::new(sprawl_core::filter_tree(&whole, "*.txt"))));
        n.page.tree = Some(Arc::new(whole));
        n.export_file_types(dir.path(), stamp);
        let csv = "Extension,File Type,Percent,Size,Allocated,Files\r\n\"txt\",\"Text Document\",100.0,20,512,1\r\n";
        assert_eq!(std::fs::read(&path).unwrap(), csv.as_bytes());
        assert_eq!(n.page.said, Some(format!("Saved {}", path.display())));

        std::fs::write(&path, "existing file").unwrap();
        n.export_file_types(dir.path(), stamp);
        assert_eq!(std::fs::read(&path).unwrap(), b"existing file");
        assert!(n.page.said.as_deref().unwrap().starts_with("Couldn't save: "));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn scan_this_again_reads_the_folder_on_screen_not_the_picked_drive() {
        let (shown, drive) = (PathBuf::from(r"D:\Projects"), r"C:\".to_string());
        // what the facts card's button and F5 send, mapped as the WinUI front end maps them
        assert_eq!(scan_target("ScanAgain", Some(shown.clone()), Some(&drive)), Some(shown.clone()));
        assert_eq!(scan_target("ScanAgain", Some(shown.clone()), Some(&drive)), requested_scan("mScan", Some(shown.clone()), Some(&drive)));
        assert_eq!(scan_target("mScan", Some(shown.clone()), Some(&drive)), Some(shown.clone()));
        // the Scan button and a drive picked read the picker's drive
        for command in ["ScanButton", "ScanSelectedDrive"] {
            assert_eq!(scan_target(command, Some(shown.clone()), Some(&drive)), Some(PathBuf::from(r"C:\")));
        }
        // the facts card offers it with a scan on screen; with none it falls back as F5 does
        assert_eq!(scan_target("ScanAgain", None, Some(&drive)), Some(PathBuf::from(r"C:\")));
        assert!(commands_logic::SCAN_COMMANDS.contains(&"ScanAgain"));
    }

    #[test]
    fn advisor_review_rescan_is_bound_to_the_current_unfiltered_scan() {
        let mut n = next();
        let tree = Arc::new(tree_of(&[("a.bin", 0, 10, false)]));
        let root = tree.path_of(ROOT);
        n.page.tree = Some(tree.clone());
        n.page.scan_id = 41;
        assert!(n.review_scan_matches(41, &root));
        assert!(!n.review_scan_matches(40, &root));
        assert!(!n.review_scan_matches(41, &root.join("elsewhere")));
        n.page.filtered = Some(("*.bin".into(), tree));
        assert!(!n.review_scan_matches(41, &root));
    }

    /// A view whose keyboard's row is at `path`.
    struct OnRow(Option<PathBuf>);
    impl tabs::Body for OnRow {
        fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
        fn primary_path(&self) -> Option<PathBuf> {
            self.0.clone()
        }
    }

    /// `--map-times` measures the map, which only Tree View and File View show: its run starts
    /// on Tree View, not on Search where the window opens, or it waits for a map never drawn.
    #[test]
    fn a_measuring_run_starts_on_tree_view_with_the_maps_frames_timed() {
        let mut n = next();
        let mut settings = Settings::default();
        settings.remember("oTreemap", "0");
        n.settings = Some(std::thread::spawn(move || settings));
        n.start(Instant::now(), |_, _, folder| assert!(folder.is_none()));
        assert_eq!(n.page.tab, page::SEARCH_TAB);
        assert!(!n.page.map.shown);
        let out = temp("bench-begin");
        let fixture = temp("bench-scan");
        let folder = fixture.path().to_path_buf();
        let excluded = folder.join("skip-me");
        std::fs::create_dir(&excluded).unwrap();
        std::fs::write(excluded.join("measured.bin"), b"benchmark fixture").unwrap();
        // a window opened to be used skips what Settings > Scanning names; this timing run
        // (`--time-first-paint`) is sealed, and reads no settings (round 5 #6)
        let live = Next::new(Page::new(true, false, &Settings::default(), false), None, Vec::new(), false, None, Marks::default());
        let skipped = excluded.clone();
        let read = live.scan_worker_with(Source::Folder(folder.clone()), Progress::new(), |_, _| {}, move || vec![skipped]);
        assert_eq!(read().unwrap().nodes[ROOT].files, 0);
        let skipped = excluded.clone();
        let read = n.scan_worker_with(Source::Folder(folder.clone()), Progress::new(), |_, _| {}, move || vec![skipped]);
        assert_eq!(read().unwrap().nodes[ROOT].files, 1);
        n.configure_benchmark(folder.clone(), out.path().to_path_buf());
        let mut settings = Settings::default();
        settings.remember("oTreemap", "0");
        n.settings = Some(std::thread::spawn(move || settings));
        n.start(Instant::now(), |n, _, start| {
            assert_eq!(start, Some(Source::Folder(folder.clone())));
            let scan = n.scan_worker_with(start.unwrap(), Progress::new(), |_, _| {}, move || vec![excluded]);
            let tree = scan().unwrap();
            assert_eq!(tree.nodes[ROOT].files, 1);
        });
        assert_eq!(n.page.tab, page::TREE_TAB);
        assert!(n.page.map.shown);
        assert_eq!(n.page.map.times, Some(Vec::new()));
    }

    #[test]
    fn finished_walk_screenshots_include_the_same_tip_as_the_window() {
        let mut page = next().page;
        let mut tree = tree_of(&[]);
        tree.method = sprawl_core::ScanMethod::Walk;
        finish_screenshot_scan(&mut page, &tree);
        assert_eq!(page.said.as_deref(), Some(ADMIN_TIP));
        assert_eq!(page.said, scan_tip(tree.method, || false));
        assert_eq!(scan_tip(tree.method, || true), None);
    }

    #[test]
    fn measuring_refuses_profile_writes_and_does_not_open_real_history() {
        let mut n = Next::new(Page::new(true, false, &Settings::default(), false), None, Vec::new(), false, None, Marks::default());
        assert!(n.profile, "standalone --map-times starts from an otherwise interactive window");
        let out = temp("bench-profile");
        n.configure_benchmark(PathBuf::from(r"C:\fixture\map"), out.path().to_path_buf());
        let args = args_from(["--map-times", "fixture", "results"].into_iter().map(std::ffi::OsString::from)).unwrap();
        let policy = run_policy(&args);
        assert_eq!(policy, cleaners_page::Policy::SEALED);
        assert!(startup_settings(policy, || panic!("benchmark opened settings")).is_none());
        assert!(!n.saves && !n.profile, "the benchmark cannot start the live bridge");
        assert!(n.page.map.history_base().is_none());
        assert!(n.refuses_bench_command(Cmd::ExportCsv));
        assert!(n.refuses_bench_command(Cmd::SaveMap));
        assert!(!n.refuses_bench_command(Cmd::Exit));
    }

    pub(crate) fn history_fixture() -> sprawl_core::local::OwnedDir {
        let base = temp("map-history");
        let tree = tree_of(&[("one.bin", 0, 300, false), ("two.txt", 0, 600, false)]);
        let taken = std::time::SystemTime::now() - Duration::from_secs(3600);
        sprawl_advisor::history::prepare(&tree, taken, true).save(base.path(), 1 << 24).unwrap();
        base
    }

    #[test]
    fn map_history_fetches_with_the_applied_filter() {
        let mut n = next();
        let base = history_fixture();
        let tree = Arc::new(tree_of(&[("one.bin", 0, 500, false)]));
        n.page.filtered = Some(("*.bin".into(), tree));
        n.page.tree_changed();
        let m = &mut n.page.map;
        m.history_source = map::HistorySource::Fixture(Some(base.path().to_path_buf()));
        let (tx, rx) = std::sync::mpsc::channel();
        m.history_wake = Some(Arc::new(move || { let _ = tx.send(()); }));
        assert!(m.hist_toggle(false).is_none());
        m.hist_seek(0);
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        m.hist_tick();
        assert_eq!(m.hist.as_ref().unwrap().hist_view().0.unwrap()[0], 300);
        m.hist_seek(1);
        assert!(m.hist_text.info.starts_with(&format!("+{}", sprawl_shell::format::size(200))), "{}", m.hist_text.info);
    }

    #[test]
    fn the_file_menus_row_commands_take_the_shown_views_primary_row() {
        let mut n = next();
        let row = PathBuf::from(r"C:\fixture\docs");
        n.page.slots[page::TREE_TAB] = tabs::Slot::built(OnRow(Some(row.clone())));
        n.page.slots[page::FILES_TAB] = tabs::Slot::built(OnRow(None));
        n.page.tab = page::TREE_TAB;
        assert_eq!(n.copy_command_paths(MAX_OPEN), std::slice::from_ref(&row));
        assert_eq!(n.copy_command_paths(1), [row]);
        n.page.tab = page::FILES_TAB;
        assert!(n.copy_command_paths(MAX_OPEN).is_empty(), "no row, nothing");
        n.page.tab = 2;
        assert!(n.copy_command_paths(MAX_OPEN).is_empty(), "a tab with no page");
        n.page.tab = page::SEARCH_TAB;
        assert!(n.copy_command_paths(MAX_OPEN).is_empty(), "Search's own: no result picked");
    }

    fn key(name: KeyName, ctrl: bool, shift: bool) -> Event {
        Event::Key(mdshared_ui::host::KeyPress { name: Some(name), mods: Mods { ctrl, shift, ..Mods::default() }, text: None, repeat: false })
    }

    #[test]
    fn ctrl_shift_c_is_the_windows_even_with_a_box_focused_and_a_boxs_own_keys_stay_its_own() {
        // a box would take it: the toolkit's field reads Ctrl+Shift+C as its own Copy
        let mut field = mdshared_ui::textfield::TextField::new();
        assert_eq!(field.handle_key(&KeyName::Char('c'), Mods { ctrl: true, shift: true, ..Mods::default() }, None, false), Some(false));
        // so the window looks first
        assert_eq!(window_shortcut(&key(KeyName::Char('c'), true, true)), Some((Cmd::View(ViewCmd::CopyInfo), false)));
        for (c, shift) in [('a', false), ('c', false), ('x', false), ('v', false), ('z', false), ('z', true), ('y', false)] {
            assert_eq!(window_shortcut(&key(KeyName::Char(c), true, shift)), None, "Ctrl+{}{c} is the box's", if shift { "Shift+" } else { "" });
        }
        assert_eq!(window_shortcut(&key(KeyName::F(5), false, false)), Some((Cmd::ScanAgain, false)));
        assert_eq!(window_shortcut(&key(KeyName::Char('f'), true, true)), Some((Cmd::Filter, false)));
        assert_eq!(window_shortcut(&key(KeyName::Escape, false, false)), None, "Esc is the page's");
        assert_eq!(window_shortcut(&Event::Text("c".into())), None);
    }

    #[test]
    fn a_boxs_open_edit_menu_takes_the_keys_before_the_windows_shortcuts_and_closes_with_the_tab() {
        let mut n = next();
        let ctrl_shift_c = key(KeyName::Char('c'), true, true);
        // with the box focused and no menu open, the window's (what `event` asks first)
        n.page.focus = Focus::Field;
        assert_eq!(n.shortcut(&ctrl_shift_c), Some((Cmd::View(ViewCmd::CopyInfo), false)));
        // a right-click on each box opens its edit menu: the keys are the menu's
        let mut gfx = Gfx::new();
        let l = n.page.lay(WINDOW.w, WINDOW.h);
        for filter in [false, true] {
            let p = &mut n.page;
            let (field, input, r) = if filter { (&mut p.filter, &mut p.filter_input, l.filter) } else { (&mut p.field, &mut p.input, l.field) };
            let area = field.input_area(r, 1.0);
            let opened = input.secondary_press(field.field_mut(), &mut gfx, area, (r.cx(), r.cy()), Instant::now());
            assert!(input.menu_open(), "{opened:?}");
            assert_eq!(n.shortcut(&ctrl_shift_c), None, "the edit menu takes it first");
            assert_eq!(n.shortcut(&key(KeyName::F(5), false, false)), None);
            // another tab: the menu closes, and the shortcuts are the window's again
            n.show_tab_at(Instant::now(), page::TREE_TAB);
            assert!(!n.page.input.menu_open() && !n.page.filter_input.menu_open());
            assert_eq!(n.shortcut(&ctrl_shift_c), Some((Cmd::View(ViewCmd::CopyInfo), false)));
            n.show_tab_at(Instant::now(), page::SEARCH_TAB);
        }
    }

    #[test]
    fn a_filter_view_goes_up_only_while_the_box_asks_for_it_and_a_new_scan_waits_for_its_own() {
        let mut n = next();
        let one = Arc::new(tree_of(&[("a.mp4", 0, 10, false), ("b.txt", 0, 20, false), ("c.mp4", 0, 40, false)]));
        n.page.tree = Some(one.clone());
        n.page.filter.field_mut().set_text("*.mp4");
        n.apply_filter(false);
        assert_eq!(n.page.filtering.as_deref(), Some("*.mp4"));
        assert!(n.page.header.status.text().starts_with("Filtering by"));
        // typed on while it was made (the box's wait not over yet): the older view is not put
        // up, the new one is asked for
        n.page.filter.field_mut().set_text("a.*");
        n.filtered("*.mp4".into(), one.clone(), sprawl_core::filter_tree(&one, "*.mp4"));
        assert!(n.page.filtered.is_none(), "not put up");
        assert_eq!(n.page.filtering.as_deref(), Some("a.*"), "the box's own is being made");
        assert!(n.page.shown_tree().is_some_and(|t| Arc::ptr_eq(t, &one)), "the views keep what they showed");
        n.filtered("a.*".into(), one.clone(), sprawl_core::filter_tree(&one, "a.*"));
        assert_eq!(n.page.filtered.as_ref().map(|(f, _)| f.as_str()), Some("a.*"));
        assert!(n.page.header.status.text().starts_with("Filter \"a.*\": 1 file, "));
        // a new scan with text in the box: nothing shown until its own view is made
        let two = Arc::new(tree_of(&[("a.mp4", 0, 70, false), ("z.txt", 0, 5, false)]));
        n.page.tree = Some(two.clone());
        n.page.filtered = None;
        n.page.held = true;
        n.page.tree_changed();
        n.apply_filter(true);
        assert!(n.page.shown_tree().is_none(), "the whole new scan is not shown under the box");
        assert!(n.page.header.status.text().starts_with("Filtering by"));
        // a result made from the old scan is made again for the new one
        n.page.filtering = Some("a.*".into());
        n.filtered("a.*".into(), one.clone(), sprawl_core::filter_tree(&one, "a.*"));
        assert!(n.page.shown_tree().is_none() && n.page.filtering.as_deref() == Some("a.*"));
        n.filtered("a.*".into(), two.clone(), sprawl_core::filter_tree(&two, "a.*"));
        assert_eq!(n.page.shown_tree().map(|t| t.nodes[ROOT].size), Some(70));
        // the box emptied while a new scan waits: the whole scan is shown
        n.page.held = true;
        n.page.filtered = None;
        n.page.filter.field_mut().set_text("");
        n.apply_filter(false);
        assert!(!n.page.held && n.page.shown_tree().is_some_and(|t| Arc::ptr_eq(t, &two)));
    }

    #[test]
    fn the_status_line_and_the_facts_follow_the_view_on_screen_and_a_stop_comes_first() {
        let mut n = next();
        let whole = Arc::new(tree_of(&[("a.mp4", 0, 10, false), ("b.txt", 0, 20, false), ("c.mp4", 0, 40, false)]));
        n.page.tree = Some(whole.clone());
        n.scan_line = Some("Scan complete in 0.10 seconds (Folder walk)".into());
        n.page.header.status = "Scan complete in 0.10 seconds (Folder walk)".into();
        n.page.header.scanned = Some(Scanned::of(&whole, PathBuf::from(r"C:\fixture"), 0.1));
        let status = |n: &Next| n.page.header.status_line(Instant::now());
        let facts = |n: &Next| n.page.header.scanned.as_ref().map(|s| (s.bytes, s.files));
        // a filter on: its note, and the facts card's figures are the filter's view's
        n.page.filter.field_mut().set_text("*.mp4");
        n.apply_filter(false);
        n.filtered("*.mp4".into(), whole.clone(), sprawl_core::filter_tree(&whole, "*.mp4"));
        assert!(status(&n).starts_with("Filter \"*.mp4\": 2 files, "));
        assert_eq!(facts(&n), Some((50, 2)));
        // the filter cleared: the scan's own line and figures again
        n.page.filter.field_mut().set_text("");
        n.apply_filter(false);
        assert_eq!(status(&n), "Scan complete in 0.10 seconds (Folder walk)");
        assert_eq!(facts(&n), Some((70, 3)));
        // cleared while it was still being made: "Filtering by" does not stay
        n.page.filter.field_mut().set_text("b.*");
        n.apply_filter(false);
        assert!(status(&n).starts_with("Filtering by"));
        n.page.filter.field_mut().set_text("");
        n.apply_filter(false);
        assert_eq!(status(&n), "Scan complete in 0.10 seconds (Folder walk)");
        // a scan being stopped: a filter that lands meanwhile leaves "Stopping..."
        n.page.filter.field_mut().set_text("*.mp4");
        n.apply_filter(false);
        n.page.header.job = Some(Job { subject: PathBuf::from(r"C:\other"), progress: Progress::new(), started: Instant::now() });
        n.stop_scan();
        n.filtered("*.mp4".into(), whole.clone(), sprawl_core::filter_tree(&whole, "*.mp4"));
        assert_eq!(status(&n), "Stopping...");
        // the note's size follows Sizes in, as it is drawn
        n.page.header.job = None;
        n.page.header.status = filter_note("*.mp4", &sprawl_core::filter_tree(&whole, "*.mp4"));
        let before = status(&n);
        n.page.set_units("uB");
        assert_ne!(status(&n), before);
        assert!(status(&n).ends_with("2 files, 50"), "{}", status(&n));
    }

    #[test]
    fn settings_are_written_by_one_writer_in_order_the_newest_value_winning_and_flushed() {
        use std::collections::BTreeMap;
        use std::sync::Mutex;
        // the file as the writer leaves it, and each write it made; nothing of the user's
        let file: Arc<Mutex<BTreeMap<&'static str, String>>> = Arc::default();
        let writes: Arc<Mutex<Vec<usize>>> = Arc::default();
        let said: Arc<Mutex<Vec<String>>> = Arc::default();
        let (f, w, s) = (file.clone(), writes.clone(), said.clone());
        let writer = SettingsWriter::spawn(
            move |batch, _| {
                // a slow disk: what is asked for meanwhile queues up behind this write
                std::thread::sleep(Duration::from_millis(30));
                w.lock().unwrap().push(batch.len());
                if batch.iter().any(|(k, _)| *k == "bad") {
                    return Err("Couldn't save the settings: denied".into());
                }
                f.lock().unwrap().extend(batch.iter().cloned());
                Ok(Settings::default())
            },
            move |why| s.lock().unwrap().push(why),
        );
        for v in 0..20 {
            writer.set("nextWindow", format!("place {v}"));
            writer.set(page::TABLE_KEY, format!("columns {v}"));
        }
        writer.set("units", "uGB".into());
        assert_eq!(writer.flush(Duration::from_secs(5)), Ok(()), "flushed at close");
        let file_now = file.lock().unwrap().clone();
        assert_eq!(file_now.get("nextWindow").map(String::as_str), Some("place 19"), "the newest value wins");
        assert_eq!(file_now.get(page::TABLE_KEY).map(String::as_str), Some("columns 19"));
        assert_eq!(file_now.get("units").map(String::as_str), Some("uGB"));
        assert!(writes.lock().unwrap().len() < 41, "what queued up was written together: {:?}", writes.lock().unwrap());
        // a save failing at close: the flush says so (and the footer was told), and the window's
        // close says it before the window goes
        writer.set("bad", "1".into());
        let flushed = writer.flush(Duration::from_secs(5));
        assert_eq!(flushed, Err("Couldn't save the settings: denied".to_string()));
        assert_eq!(*said.lock().unwrap(), ["Couldn't save the settings: denied"], "an error is said, not dropped");
        assert_eq!(close_note(flushed, true, true).as_deref(), Some("Couldn't save the settings: denied"));
        // told once: the next flush with nothing failing since is clean
        assert_eq!(writer.flush(Duration::from_secs(5)), Ok(()));
        // a timing run writes nothing, and makes no writer
        let mut n = next();
        n.write_setting("units", "uGB".into());
        assert!(n.writer.is_none());
        // what the window keeps is recorded in its copy, which stages nothing to write back
        n.keep("nextTreeColumns", "a line".into());
        assert_eq!(n.page.settings.get("nextTreeColumns"), Some("a line"));
        assert!(!n.page.settings.has_pending());
    }

    #[test]
    fn closing_waits_a_while_for_the_settings_and_an_export_and_says_what_it_did_not_get() {
        // a writer that does not answer in time (its save held by the test)
        let (hold, held) = std::sync::mpsc::channel::<()>();
        let writer = SettingsWriter::spawn(
            move |_, _| {
                let _ = held.recv();
                Ok(Settings::default())
            },
            |_| {},
        );
        writer.set("units", "uGB".into());
        let flushed = writer.flush(Duration::from_millis(50));
        assert!(flushed.as_ref().is_err_and(|why| why.contains("took longer")), "{flushed:?}");
        hold.send(()).unwrap();
        // an export still being written when the wait is over
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let export = std::thread::spawn(move || {
            let _ = wait.recv();
        });
        assert!(!finished_within(&export, Duration::from_millis(30)));
        let note = close_note(flushed, false, true).unwrap();
        assert!(note.contains("took longer") && note.contains("CSV export"), "{note}");
        release.send(()).unwrap();
        assert!(finished_within(&export, Duration::from_secs(5)));
        assert_eq!(close_note(Ok(()), true, true), None, "nothing to say");
    }

    /// A timed run and a picture's run never write settings, and a `--screenshot` or a
    /// `--seconds` missing its value is refused instead of opening a window that would.
    #[test]
    fn timed_and_picture_runs_write_no_settings_and_a_missing_value_is_refused() {
        let line = |words: &[&str]| args_from(words.iter().map(std::ffi::OsString::from));
        let timed = line(&["--seconds", "3"]).unwrap();
        assert_eq!(timed.seconds, Some(3));
        let n = Next::new(Page::new(true, false, &Settings::default(), false), None, Vec::new(), timed.time, timed.seconds, Marks::default());
        assert!(!n.saves, "a timed run writes nothing");
        // Round 5 #6: and its scans read no settings.ini: Select folder in a `--seconds`
        // window skips nothing the user's settings name
        let fixture = temp("timed-scan");
        let skip = fixture.path().join("skip-me");
        std::fs::create_dir(&skip).unwrap();
        std::fs::write(skip.join("kept.bin"), b"timed fixture").unwrap();
        let read = n.scan_worker_with(Source::Folder(fixture.path().to_path_buf()), Progress::new(), |_, _| {}, move || vec![skip]);
        assert_eq!(read().unwrap().nodes[ROOT].files, 1, "the profile's exclusions were not read");
        let mut n = n;
        n.write_setting("units", "uGB".into());
        assert!(n.writer.is_none() && n.draft_writer().is_none(), "and has no writer, nor a Save");
        assert_eq!(settings_host::store_for(n.saves), settings_data::Store::Never);
        // a window that is neither may write
        assert!(Next::new(Page::new(true, false, &Settings::default(), false), None, Vec::new(), false, None, Marks::default()).saves);
        // a picture: drawn and never a window
        assert_eq!(line(&["--screenshot", "out.png", "--dark"]).unwrap().shot, Some(PathBuf::from("out.png")));
        // the pictures of Search's controls
        let search = line(&["--screenshot", "s.png", "--query", "a ext:", "--suggest", "--help-list", "--chip-menu", "2", "--saved-menu", "--scope-menu", "--recent", "x|y", "--pinned", "z"]).unwrap();
        assert!(search.suggest && search.help && search.saved_menu && search.scope_menu);
        assert_eq!((search.chip_menu, search.recent, search.pinned), (Some(2), vec!["x".to_string(), "y".to_string()], vec!["z".to_string()]));
        for bad in [&["--screenshot"][..], &["--screenshot", "--dark"], &["--seconds"], &["--seconds", "soon"], &["D:\\a", "--screenshot"]] {
            assert!(line(bad).is_err(), "{bad:?}");
        }
    }

    /// The window's writer over a temp file (never the user's), as the window makes its own:
    /// each batch through `save_settings_with`. Its first write waits for `gate`, so what is asked
    /// for meanwhile queues up behind it.
    fn writer_over(file: &Path, gate: Option<std::sync::mpsc::Receiver<()>>) -> SettingsWriter {
        let (file, mut gate) = (file.to_path_buf(), gate);
        let scope_file = file.clone();
        SettingsWriter::spawn_with_scope(
            move |batch, history| {
                if let Some(g) = gate.take() {
                    let _ = g.recv();
                }
                save_settings_with(batch, history, Settings::load_from(&file), |s| s.save_unstamped_to(&file))
            },
            move |edit| Settings::edit_search_drive_at(&scope_file, &edit.root, edit.on, &edit.fixed).map_err(|e| e.to_string()),
            |_| {},
        )
    }

    fn settings_over(n: &mut Next, file: &Path) -> Box<settings_page::SettingsPage> {
        settings_over_within(n, file, SETTINGS_FLUSH, None)
    }

    #[test]
    fn a_late_file_save_lands_its_mcp_permission_in_the_registry_store() {
        static PERMISSION: AtomicBool = AtomicBool::new(false);
        PERMISSION.store(false, Ordering::SeqCst);
        let (mut n, _dir, file, inbox) = writing_window("mcp-admin-late", None);
        let (release, gate) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(25), Some(gate));
        sp.draft.env.elevated = true;
        sp.draft.env.admin_io = settings_data::AdminIo {
            get: |_| PERMISSION.load(Ordering::SeqCst),
            set: |key, on| {
                assert_eq!(key, mcp_bridge::DISK_PERMISSION);
                PERMISSION.store(on, Ordering::SeqCst);
                Ok(())
            },
        };
        sp.draft.set("oTreemap", "0");
        sp.draft.set(mcp_bridge::DISK_PERMISSION, "1");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        assert!(!PERMISSION.load(Ordering::SeqCst));
        let _ = release.send(());
        let Msg::SettingsSavedLate(attempt, written, scope) = inbox.recv_timeout(SETTINGS_FLUSH).unwrap() else {
            panic!("expected a late Settings save");
        };
        n.settings_open = Some(sp);
        n.late_settings_saved(&WINDOW, attempt, &written, scope);
        assert!(PERMISSION.load(Ordering::SeqCst));
        assert!(!n.settings_open.as_ref().unwrap().draft.dirty());
        assert!(!std::fs::read_to_string(file).unwrap().contains(mcp_bridge::DISK_PERMISSION));
    }

    #[test]
    fn a_committed_close_removes_the_bridge_before_finishing() {
        let mut n = next();
        n.mcp = Some(mcp_bridge::Bridge::new(|| {}));
        let finished = std::cell::Cell::new(false);
        n.quit(None, Duration::ZERO, |_| finished.set(true));
        assert!(finished.get());
        assert!(n.mcp.is_none());
    }

    #[test]
    fn the_filter_worker_only_takes_the_latest_pattern_after_the_running_one() {
        let mut n = next();
        let (post, replies) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(post));
        n.page.tree = Some(Arc::new(tree_of(&[("a.bin", 0, 10, false), ("c.txt", 0, 20, false)])));
        for pattern in ["a*", "b*", "c*"] {
            n.page.filter.field_mut().set_text(pattern);
            n.apply_filter(false);
        }
        assert_eq!(n.filter_job.as_ref().unwrap().0, "a*");
        let Msg::Filtered(pattern, base, result) = replies.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!("expected the running filter");
        };
        assert_eq!(pattern, "a*");
        n.filtered(pattern, base, result);
        let Msg::Filtered(pattern, base, result) = replies.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!("expected the latest filter");
        };
        assert_eq!(pattern, "c*");
        n.filtered(pattern, base, result);
        assert_eq!(n.page.filtered.as_ref().unwrap().0, "c*");
    }

    /// [`settings_over`], its Save waiting at most `most` for the writer, and its write held
    /// until `gate` opens (a slow disk).
    fn settings_over_within(n: &mut Next, file: &Path, most: Duration, gate: Option<std::sync::mpsc::Receiver<()>>) -> Box<settings_page::SettingsPage> {
        let mut sp = settings_host::build(n.page.settings.clone(), settings_data::Env::demo(), settings_data::Store::File(file.to_path_buf()), 0, &n.page, true);
        sp.draft.env.alert_task = n.alert_task.clone();
        let p = file.to_path_buf();
        let gate = Arc::new(std::sync::Mutex::new(gate));
        sp.draft.writer = n.draft_writer_with(
            move |s: &mut Settings| {
                if let Some(g) = gate.lock().unwrap().take() {
                    let _ = g.recv();
                }
                s.save_unstamped_to(&p)
            },
            most,
        );
        assert!(sp.draft.writer.is_some());
        sp
    }

    #[test]
    fn alert_settings_save_updates_the_task_after_persistence_and_reports_failure() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-alert-settings").unwrap();
        let file = dir.path().join("Sprawl").join("settings.ini");
        let mut n = next();
        n.saves = true;
        n.writer = Some(writer_over(&file, None));
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = calls.clone();
        let saved_file = file.clone();
        n.alert_task = alert_task::Task::fixture(move |requested| {
            let saved = Settings::load_from(&saved_file);
            let enabled = saved.bool("alertLow") == Some(true) || saved.bool("alertGrowth") == Some(true);
            assert_eq!(requested, enabled, "the saved switches are already on disk");
            captured.lock().unwrap().push(requested);
            requested
        });
        let mut sp = settings_over(&mut n, &file);
        sp.draft.set("alertLow", "1");
        sp.draft.cancel();
        assert!(calls.lock().unwrap().is_empty());

        sp.draft.set("alertLow", "1");
        sp.draft.set("alertGrowth", "1");
        sp.draft.set("alertFreeGb", "2");
        sp.draft.set("alertGrowGb", "3");
        sp.draft.set("snapshots", "1");
        sp.draft.set("alertDailyScan", "1");
        assert!(matches!(sp.save(), settings_page::Outcome::Saved(_)));
        assert_eq!(*calls.lock().unwrap(), [true]);
        let saved = Settings::load_from(&file);
        assert_eq!(saved.num("alertFreeGb"), Some(2.0));
        assert_eq!(saved.num("alertGrowGb"), Some(3.0));
        assert_eq!(saved.bool("alertDailyScan"), Some(true));

        sp.draft.set("alertGrowGb", "1");
        assert!(matches!(sp.save(), settings_page::Outcome::Saved(_)));
        assert_eq!(*calls.lock().unwrap(), [true], "threshold-only changes use the existing task");

        sp.draft.set("alertLow", "0");
        assert!(matches!(sp.save(), settings_page::Outcome::Saved(_)));
        sp.draft.set("alertGrowth", "0");
        assert!(matches!(sp.save(), settings_page::Outcome::Saved(_)));
        assert_eq!(*calls.lock().unwrap(), [true, true, false]);
        assert_eq!(Settings::load_from(&file).bool("alertGrowth"), Some(false));
        assert!(sp.note().is_some_and(|(note, bad)| bad && note.contains("Windows couldn't remove the alert task")));

        sp.draft.writer = n.draft_writer_with(|_| Err(std::io::Error::other("fixture write failed")), SETTINGS_FLUSH);
        sp.draft.set("alertGrowth", "1");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        assert_eq!(*calls.lock().unwrap(), [true, true, false]);
        assert_eq!(Settings::load_from(&file).bool("alertGrowth"), Some(false));
    }

    #[test]
    fn alert_settings_apply_the_task_after_a_late_save() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-alert-late-save").unwrap();
        let file = dir.path().join("Sprawl").join("settings.ini");
        let mut n = next();
        n.saves = true;
        n.writer = Some(writer_over(&file, None));
        let (post, inbox) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(post));
        let (scheduled, calls) = std::sync::mpsc::channel();
        n.alert_task = alert_task::Task::fixture(move |on| {
            scheduled.send(on).unwrap();
            false
        });
        let (open, gate) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(30), Some(gate));
        sp.draft.set("alertGrowth", "1");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        assert!(calls.try_recv().is_err());
        open.send(()).unwrap();
        assert!(calls.recv_timeout(SETTINGS_FLUSH).unwrap());
        let Msg::SettingsSavedLate(attempt, written, _) = inbox.recv_timeout(SETTINGS_FLUSH).unwrap() else {
            panic!("expected the late settings save");
        };
        sp.late_saved(attempt, &written, false);
        assert_eq!(Settings::load_from(&file).bool("alertGrowth"), Some(true));
        assert!(sp.note().is_some_and(|(note, bad)| bad && note.contains("Windows couldn't schedule the alert task")));
    }

    #[test]
    fn save_and_close_keeps_the_window_open_to_show_an_alert_task_warning() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-alert-close").unwrap();
        let file = dir.path().join("Sprawl").join("settings.ini");
        let mut n = next();
        n.saves = true;
        n.writer = Some(writer_over(&file, None));
        n.alert_task = alert_task::Task::fixture(|_| false);
        let mut sp = settings_over(&mut n, &file);
        sp.draft.set("alertLow", "1");
        assert_eq!(sp.ask_close(), settings_page::Outcome::Redraw);
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        assert_eq!(sp.key(&KeyName::Char('s'), ctrl, None), settings_page::Outcome::Saved(vec!["alertLow"]));
        assert!(!sp.draft.dirty());
        assert!(sp.note().is_some_and(|(note, bad)| bad && note.contains("Windows couldn't schedule the alert task")));
        assert_eq!(Settings::load_from(&file).bool("alertLow"), Some(true));
        assert_eq!(sp.ask_close(), settings_page::Outcome::Quit, "the user can close once the warning is visible");
    }

    /// Options > Sizes in GB is still waiting in the window's writer when Settings' Save of KB is
    /// pressed: the menu's write goes first and the Save's last, so the file ends in KB, and the
    /// draft and the window take the file as written.
    #[test]
    fn a_menu_write_queued_before_a_settings_save_is_written_first_and_cannot_undo_it() {
        let dir = temp("save-order");
        let file = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&file, b"units=uMB\r\nkeepMe=1\r\n", false).unwrap();
        let mut n = next();
        n.saves = true;
        let (open, gate) = std::sync::mpsc::channel();
        n.writer = Some(writer_over(&file, Some(gate)));
        // the menu: Options > Sizes in > GB, its write held in the writer
        n.page.set_units("uGB");
        n.write_setting("units", "uGB".into());
        // Settings opened meanwhile (the file still says MB), KB picked, Save pressed
        let mut sp = settings_over(&mut n, &file);
        assert_eq!(sp.draft.get("units"), "3", "MB, as the file has it");
        sp.draft.set("units", "2");
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            open.send(()).unwrap();
        });
        let out = sp.save();
        assert_eq!(out, settings_page::Outcome::Saved(vec!["units"]));
        release.join().unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("units=uKB\r\n") && text.contains("keepMe=1\r\n"), "the Save's value is the last written: {text}");
        assert_eq!(n.writer.as_ref().unwrap().flush(Duration::from_secs(5)), Ok(()));
        assert!(std::fs::read_to_string(&file).unwrap().contains("units=uKB\r\n"), "and nothing lands after it");
        // the draft is the file as written, nothing left to save; the window takes the unit
        assert_eq!(sp.draft.settings.get("units"), Some("uKB"));
        assert!(!sp.draft.dirty());
        n.settings_open = Some(sp);
        n.route_settings_outcome(&WINDOW, out, |_, effect| assert_eq!(effect, settings_page::Outcome::Mode(0)));
        assert_eq!(n.page.settings.get("units"), Some("uKB"));
        assert_eq!(listing::units(), 2, "KB on screen");
    }

    /// The window asked to close with a change not saved, and Ctrl+S pressed at its prompt: the
    /// change goes through the window's writer, after a menu's write still waiting there, and
    /// the window then closes (the page says Quit).
    #[test]
    fn ctrl_s_at_the_close_prompt_saves_through_the_writer_and_closes() {
        let dir = temp("close-save");
        let file = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&file, b"keepMe=1\r\n", false).unwrap();
        let mut n = next();
        n.saves = true;
        n.writer = Some(writer_over(&file, None));
        n.page.set_switch("oHeader", false);
        n.write_setting("oHeader", "0".into());
        let mut sp = settings_over(&mut n, &file);
        sp.draft.set("oAuto", "0");
        assert_eq!(sp.ask_close(), settings_page::Outcome::Redraw);
        assert!(sp.closing());
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        let out = sp.key(&KeyName::Char('s'), ctrl, None);
        assert!(!sp.closing() && !sp.draft.dirty());
        n.settings_open = Some(sp);
        n.route_settings_outcome(&WINDOW, out, |n, effect| {
            assert_eq!(effect, settings_page::Outcome::Quit);
            assert_eq!(n.page.settings.get("oAuto"), Some("0"));
            assert_eq!(n.finish_quit(SETTINGS_FLUSH), None);
        });
        let disk = Settings::load_from(&file);
        assert_eq!((disk.get("oAuto"), disk.get("oHeader"), disk.get("keepMe")), (Some("0"), Some("0"), Some("1")));
    }

    #[test]
    fn discarding_settings_during_a_pending_save_closes_the_draft_once() {
        use settings_page::Outcome;

        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-discard-pending-save").unwrap();
        let file = dir.path().join("Sprawl").join("settings.ini");
        let mut n = next();
        n.saves = true;
        n.writer = Some(writer_over(&file, None));
        let (posted, inbox) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(posted));
        let (release, gate) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(25), Some(gate));
        sp.draft.set("oHeader", "0");
        assert_eq!(sp.save(), Outcome::Redraw, "the gated save is still outstanding");
        sp.draft.set("decimal", "1");
        assert_eq!(sp.ask_close(), Outcome::Redraw);
        n.settings_open = Some(sp);

        // An operation can delay quitting the window. Its next close attempt skips Settings.
        n.route_settings_outcome(&WINDOW, Outcome::DiscardAndQuit, |n, effect| {
            assert_eq!(effect, Outcome::DiscardAndQuit);
            assert!(n.settings_open.is_none());
            n.close_after_operation(true, |_, effect| assert_eq!(effect, Outcome::Quit));
        });
        release.send(()).unwrap();
        let Msg::SettingsSavedLate(attempt, written, scope) = inbox.recv_timeout(SETTINGS_FLUSH).unwrap() else {
            panic!("expected the save that was submitted before Discard");
        };
        n.late_settings_saved(&WINDOW, attempt, &written, scope);
        let saved = Settings::load_from(&file);
        assert_eq!(saved.get("oHeader"), Some("0"));
        assert_ne!(saved.get("decimal"), Some("1"));
        assert!(!n.page.show_header);
        assert!(n.settings_open.is_none());
    }

    #[test]
    fn discarding_settings_restores_the_saved_appearance_before_quit_is_offered() {
        use settings_page::Outcome;
        use sprawl_shell::theme_options::Picks;

        let mut n = next();
        n.page.settings.remember(settings_data::MODE_KEY, "2");
        let saved = Picks::from_settings(|k| n.page.settings.get(k));
        let (preview, _) = sprawl_shell::theme_options::preset(1).unwrap();
        assert_ne!(preview, saved);
        let mut sp = settings_host::build(n.page.settings.clone(), settings_data::Env::demo(), settings_data::Store::Never, 0, &n.page, true);
        sp.draft.set(settings_data::MODE_KEY, "1");
        assert_eq!(sp.ask_close(), Outcome::Redraw);
        n.settings_open = Some(sp);
        n.page.set_looks(preview);
        n.mode = 1;
        n.route_settings_outcome(&WINDOW, Outcome::DiscardAndQuit, |n, effect| {
            assert_eq!(effect, Outcome::DiscardAndQuit);
            assert_eq!(n.mode, 2);
            assert_eq!(n.page.looks, saved);
            // The user declines the operation's close prompt and stays in the window.
        });
        assert!(n.settings_open.is_none());
        assert_eq!(n.page.looks, saved);
    }

    #[test]
    fn a_history_switched_off_and_saved_at_the_close_prompt_clears_the_recent_searches() {
        let (mut n, _dir, file, _inbox) = writing_window("close-history", None);
        let mut sp = settings_over(&mut n, &file);
        sp.draft.set("searchHistory", "0");
        assert_eq!(sp.ask_close(), settings_page::Outcome::Redraw);
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        let out = sp.key(&KeyName::Char('s'), ctrl, None);
        n.settings_open = Some(sp);
        n.route_settings_outcome(&WINDOW, out, |n, effect| {
            assert_eq!(effect, settings_page::Outcome::Quit);
            assert_eq!(n.page.settings.get("searchHistory"), Some("0"));
            assert_eq!(n.finish_quit(SETTINGS_FLUSH), None);
        });
        let disk = search_query::history_load_at(&file.with_file_name("searches.txt"));
        assert!(disk.recent.is_empty());
        assert_eq!(disk.pinned, ["pinned one"]);
    }

    /// A save the writer could not make comes back to the page as why, and the draft is kept.
    #[test]
    fn a_settings_save_the_writer_could_not_make_keeps_the_draft() {
        let dir = temp("save-refused");
        let file = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&file, b"this line is not a setting\r\n", false).unwrap();
        let mut n = next();
        n.saves = true;
        n.writer = Some(writer_over(&file, None));
        let mut sp = settings_over(&mut n, &file);
        sp.draft.set("decimal", "1");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        assert!(sp.note().is_some_and(|(why, bad)| bad && why.starts_with("Couldn't save the settings")), "{:?}", sp.note());
        assert!(sp.draft.dirty());
        assert_eq!(std::fs::read(&file).unwrap(), b"this line is not a setting\r\n");
        // a run that writes no settings gives the page no writer
        n.saves = false;
        assert!(n.draft_writer().is_none());
    }

    thread_local! {
        // What this test's window handed to `program_folders` (see `folders_loaded`).
        static FOLDERS_LOADED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn folders_loaded(text: &str) {
        FOLDERS_LOADED.with(|l| l.borrow_mut().push(text.to_string()));
    }

    /// 1.0.16 loads the program folders the compression rule reads once at start, before any
    /// rule runs, and again after a Save that changed them; the port did neither.
    #[test]
    fn the_program_folders_are_loaded_at_start_and_after_a_save_that_changes_them() {
        let mut n = next();
        n.program_folders = folders_loaded;
        let mut settings = Settings::default();
        settings.remember("programFolders", r"D:\Games\Library");
        n.settings = Some(std::thread::spawn(move || settings));
        n.start(Instant::now(), |_, _, _| {
            FOLDERS_LOADED.with(|l| assert_eq!(*l.borrow(), [r"D:\Games\Library"], "loaded before the start's scan can begin"));
        });
        FOLDERS_LOADED.with(|l| l.borrow_mut().clear());
        let dir = temp("program-folders-save");
        let file = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&file, b"programFolders=D:\\Games\\Library; E:\\Steam\r\n", false).unwrap();
        let mut n = Next::new(Page::new(true, false, &Settings::load_from(&file), false), None, Vec::new(), true, None, Marks::default());
        n.program_folders = folders_loaded;
        // the Advisor's report, which holds the clean-ups' shared state
        let shared = Rc::new(RefCell::new(cleaners_page::CleanersPage::with_policy(cleaners_page::Policy::SEALED)));
        let mut advisor = crate::advisor_page::AdvisorPage::new(shared.clone());
        advisor.picture = true;
        let scan = crate::clean_flow::tests::tree();
        let mut bridge = mcp_bridge::Bridge::new(|| {});
        tabs::Body::publish_mcp(&mut advisor, &mut bridge, &mcp_bridge::Display {
            tree: Some(&scan), began: Some(SystemTime::now()), scanning: false, filtered: false, cleaners: false,
        });
        assert!(advisor.poll_analysis());
        n.page.slots[page::ADVISOR_TAB] = tabs::Slot::built(advisor);
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(crate::advisor_page::CleanersTab(shared.clone()));
        n.saves = true;
        n.writer = Some(writer_over(&file, None));
        // a Save of something else leaves them as they are
        let mut sp = settings_over(&mut n, &file);
        sp.draft.set("oHeader", "0");
        let out = sp.save();
        n.settings_open = Some(sp);
        n.route_settings_outcome(&WINDOW, out, |_, _| {});
        FOLDERS_LOADED.with(|l| assert!(l.borrow().is_empty(), "{:?}", l.borrow()));
        let report_on_screen = |n: &Next| n.page.slots[page::ADVISOR_TAB].body_ref().and_then(|body| body.map_advice()).is_some();
        assert!(report_on_screen(&n), "the report stands after an unrelated save");
        // E:\Steam removed from Settings > Scanning's list (its Remove leaves the rest), then
        // Save: the list is loaded as saved, and the Advisor's report is made again
        let mut sp = settings_over(&mut n, &file);
        sp.draft.set("programFolders", r"D:\Games\Library");
        let out = sp.save();
        assert_eq!(out, settings_page::Outcome::Saved(vec!["programFolders"]));
        n.settings_open = Some(sp);
        n.route_settings_outcome(&WINDOW, out, |_, _| {});
        FOLDERS_LOADED.with(|l| assert_eq!(*l.borrow(), [r"D:\Games\Library"]));
        assert!(!report_on_screen(&n), "the old report is withdrawn before the replacement lands");
        assert_eq!(n.writer.as_ref().unwrap().flush(Duration::from_secs(5)), Ok(()));
    }

    /// The results table's columns changed (a column resized, one hidden from its menu) and kept
    /// through `save_table`; a Settings Save of an unrelated setting then leaves the table as
    /// it is.
    #[test]
    fn a_table_change_then_an_unrelated_settings_save_keeps_the_table_as_it_is() {
        let dir = temp("table-save");
        let file = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&file, b"keepMe=1\r\n", false).unwrap();
        // the window as it opened over a saved layout
        let mut start = Settings::default();
        let opened = Page::new(true, false, &Settings::default(), false).table.to_setting();
        start.remember(page::TABLE_KEY, &opened);
        let mut n = Next::new(Page::new(true, false, &start, false), None, Vec::new(), true, None, Marks::default());
        n.saves = true;
        n.writer = Some(writer_over(&file, None));
        // the Folder column resized, as a drag of its edge ends, and the Modified column hidden
        // from the columns' menu: each kept, as the window keeps them
        let folder = n.page.table.columns().iter().position(|c| c.title == "Folder").unwrap();
        n.page.table.set_width(folder, 300.0);
        n.save_table();
        let k = n.page.table.columns().iter().position(|c| c.title == "Modified").unwrap();
        n.page.table.set_shown(k, false);
        n.save_table();
        let changed = n.page.table.to_setting();
        assert_ne!(changed, opened);
        assert_eq!(n.page.settings.get(page::TABLE_KEY), Some(changed.as_str()), "the window's copy has the new layout");
        // Settings, the header switched off and saved
        let mut sp = settings_over(&mut n, &file);
        sp.draft.set("oHeader", "0");
        let out = sp.save();
        assert_eq!(out, settings_page::Outcome::Saved(vec!["oHeader"]));
        n.settings_open = Some(sp);
        n.route_settings_outcome(&WINDOW, out, |_, effect| assert_eq!(effect, settings_page::Outcome::Mode(0)));
        assert_eq!(n.page.table.to_setting(), changed, "the table is as it was left");
        assert_eq!(n.page.settings.get(page::TABLE_KEY), Some(changed.as_str()));
        assert_eq!(n.page.settings.get("oHeader"), Some("0"));
        assert!(!n.page.show_header, "the saved key is applied");
        // and the file has both
        assert_eq!(n.writer.as_ref().unwrap().flush(Duration::from_secs(5)), Ok(()));
        let disk = Settings::load_from(&file);
        assert_eq!((disk.get(page::TABLE_KEY), disk.get("oHeader")), (Some(changed.as_str()), Some("0")));
    }

    #[test]
    fn the_settings_save_writes_its_keys_unstamped_through_save_unstamped_on_a_temp_file() {
        let dir = temp("settings");
        let p = dir.path().join("Sprawl").join("settings.ini");
        let batch = [("nextWindow", "placed".to_string()), (page::TABLE_KEY, "columns".to_string())];
        save_settings_with(&batch, None, Settings::default(), |s| s.save_unstamped_to(&p)).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("nextWindow=placed\r\n") && text.contains("nextSearchColumns=columns\r\n"), "{text}");
        assert!(!text.contains("settingsSchema"), "not stamped: {text}");
        // what the save says went wrong is the footer's line
        let failed = save_settings_with(&batch, None, Settings::default(), |_| Err(std::io::Error::other("denied")));
        assert_eq!(failed.err().as_deref(), Some("Couldn't save the settings: denied"));
    }

    /// A save its own checks refuse (a file bigger than Sprawl reads back) says the check's
    /// sentence as it is, not wrapped in "Couldn't save the settings: ...".
    #[test]
    fn a_save_the_checks_refuse_says_why_in_its_own_sentence() {
        let dir = temp("settings-refused");
        let p = dir.path().join("Sprawl").join("settings.ini");
        let batch = [("nextWindow", "x".repeat(2 << 20))];
        let failed = save_settings_with(&batch, None, Settings::default(), |s| s.save_unstamped_to(&p));
        assert_eq!(failed.err().as_deref(), Some("The settings would be bigger than the 1 MiB Sprawl can read, so they weren't saved."));
        assert!(!p.exists(), "nothing written");
    }

    #[test]
    fn scan_here_reads_a_rows_folder_or_a_files_own_and_nothing_that_is_gone() {
        let dir = two_folders();
        let keep = dir.path().join("keep");
        assert_eq!(folder_to_scan(&keep), Some(keep.clone()));
        assert_eq!(folder_to_scan(&keep.join("keep.bin")), Some(keep.clone()));
        assert_eq!(folder_to_scan(&dir.path().join("gone").join("x.bin")), None);
        let row = RowPath::new(dir.path().join("gone"), None);
        let said = open_rows_with(&[row], |_| row_action::PathAliases::default(), |_| None, |p| std::fs::metadata(p).ok().map(|m| m.is_dir()), |_| None, |_| panic!("gone"));
        assert!(said.unwrap().unwrap_err().contains("isn't there any more"));
    }

    /// The window over a folder of three files, read as a place for Search, and the results of
    /// a search for them (biggest first: c.bin, b.bin, a.bin).
    fn searched() -> (Next, sprawl_core::local::OwnedDir) {
        let dir = temp("search-picks");
        for (name, n) in [("a.bin", 10), ("b.bin", 20), ("c.bin", 30)] {
            std::fs::write(dir.path().join(name), vec![b'x'; n]).unwrap();
        }
        let mut n = next();
        n.page.places.push(Arc::new(find::scan(dir.path(), &[]).unwrap()));
        n.page.field.field_mut().set_text(".bin");
        n.read_box();
        let hits = find::search(&n.page.places, ".bin", Default::default(), n.page.sort(), 1, &AtomicBool::new(false)).unwrap();
        assert!(n.page.set_hits(hits, 1));
        assert_eq!(n.page.hits.rows.len(), 3);
        (n, dir)
    }

    /// The window over a folder read as a place, the way the Search tests below want it.
    fn with_place(tag: &str) -> (Next, sprawl_core::local::OwnedDir) {
        let dir = temp(tag);
        std::fs::create_dir_all(dir.path().join("photos")).unwrap();
        for (name, n) in [("report-1.txt", 300), ("report-2.txt", 800), ("photos\\img.jpg", 5000)] {
            std::fs::write(dir.path().join(name.replace('\\', "/")), vec![b'x'; n]).unwrap();
        }
        let mut n = next();
        n.page.places.push(Arc::new(find::scan(dir.path(), &[]).unwrap()));
        n.page.ui.history = Some(search_query::History::default());
        (n, dir)
    }

    /// A box of the Search page typed into, as `box_changed` does for a key.
    fn type_in(n: &mut Next, text: &str) {
        n.page.field.field_mut().set_text(text);
        n.box_changed();
    }

    /// Settings' Clear recent searches now, as 1.0.16's: the row counts the recent searches as
    /// their file holds them when the page opens; in a run that writes nothing the press is
    /// refused and nothing changes; else they go from the file and from the Search tab's copy
    /// (the pinned ones stay), so a search used afterwards brings no old one back.
    #[test]
    fn settings_clears_the_recent_searches_of_the_file_and_of_the_search_tab() {
        let (mut n, _dir, file, _inbox) = writing_window("settings-recent", None);
        let path = file.with_file_name("searches.txt");
        assert_eq!(n.history().recent, ["r1", "r2"], "the Search tab has read them");
        // a picture's page writes nothing (and reads no settings file of the user's)
        n.saves = false;
        assert!(n.open_settings_section(sprawl_shell::prefs::Sec::Search, true, |_| settings_data::Env::default()));
        assert_eq!(n.settings_open.as_ref().unwrap().draft.env.recent, Some(2));
        n.route_settings_outcome(&WINDOW, settings_page::Outcome::ClearRecent, |_, effect| assert_eq!(effect, settings_page::Outcome::Redraw));
        assert_eq!(n.settings_open.as_ref().unwrap().note(), Some((sprawl_shell::reg_backups::WRITES_NOTHING, true)));
        assert_eq!(search_query::history_load_at(&path).recent, ["r1", "r2"]);
        assert_eq!(n.history().recent.len(), 2);
        // a window that writes: cleared, pinned ones kept, in the file and in the window's copy
        n.saves = true;
        n.route_settings_outcome(&WINDOW, settings_page::Outcome::ClearRecent, |_, effect| assert_eq!(effect, settings_page::Outcome::Redraw));
        let disk = search_query::history_load_at(&path);
        assert_eq!((disk.recent.len(), disk.pinned.clone()), (0, vec!["pinned one".to_string()]));
        assert!(n.history().recent.is_empty(), "the Search tab's copy too");
        let sp = n.settings_open.as_ref().unwrap();
        assert_eq!((sp.draft.env.recent, sp.note()), (Some(0), Some((settings_page::RECENT_CLEARED, false))));
        assert_eq!(n.recent_count(), 0);
        // a search used afterwards is the only recent one
        n.settings_open = None;
        type_in(&mut n, "after the clear");
        let l = n.page.lay(WINDOW.w, WINDOW.h);
        n.search_key(KeyName::Enter, Mods::default(), false, &l);
        let disk = search_query::history_load_at(&path);
        assert_eq!((disk.recent, disk.pinned), (vec!["after the clear".to_string()], vec!["pinned one".to_string()]));
    }

    /// The Treemap section's settings, saved, reach the map at once, as 1.0.16's Save applies
    /// them: a switch as its menu command does (and Options ticks it), a tuning read again. After
    /// Restore preference defaults and Save, the map and the menu agree, and the menu's next
    /// press switches from there.
    #[test]
    fn the_treemaps_settings_saved_apply_to_the_map_and_its_menu_at_once() {
        let dir = temp("settings-map");
        let file = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&file, b"keepMe=1\r\noTilt=0\r\n", false).unwrap();
        let mut start = Settings::default();
        start.remember("oTilt", "0");
        let mut n = Next::new(Page::new(true, false, &start, false), None, Vec::new(), true, None, Marks::default());
        n.saves = true;
        n.writer = Some(writer_over(&file, None));
        assert!(!n.page.map.scene.tilt_on);
        let palette = sprawl_map::paint::palette();
        let mut sp = settings_over(&mut n, &file);
        sp.draft.set("palette", "2");
        sp.draft.set("oNames", "0");
        sp.draft.set("lift", "150");
        let out = sp.save();
        assert!(matches!(out, settings_page::Outcome::Saved(_)), "{:?}", sp.note());
        n.settings_open = Some(sp);
        n.route_settings_outcome(&WINDOW, out, |_, _| {});
        assert_eq!(sprawl_map::paint::palette(), 2);
        assert!(!n.page.map.show_labels);
        assert!((n.page.map.scene.lift_scale - 1.5).abs() < 1e-6);
        // Restore preference defaults, then Save: the map and the menus' ticks agree
        let mut sp = settings_over(&mut n, &file);
        let _ = sp.restore_defaults();
        let out = sp.save();
        assert!(matches!(out, settings_page::Outcome::Saved(_)), "{:?}", sp.note());
        n.settings_open = Some(sp);
        n.route_settings_outcome(&WINDOW, out, |_, _| {});
        sprawl_map::paint::set_palette(palette);
        assert!(n.page.map.scene.tilt_on && n.page.map.show_labels);
        assert!((n.page.map.scene.lift_scale - 1.0).abs() < 1e-6);
        assert_eq!((n.page.settings.bool("oTilt"), n.page.settings.bool("oNames")), (Some(true), Some(true)), "Options ticks them");
        // the menu's first press after it switches 3D off
        n.settings_open = None;
        n.map_command(crate::menus::Cmd::MapSwitch("oTilt"));
        assert!(!n.page.map.scene.tilt_on);
        assert_eq!(n.page.settings.bool("oTilt"), Some(false));
    }

    /// Settings > General > Show treemap, saved, shows or hides the map as Options > Show > Map
    /// (F9) does, and Options ticks it.
    #[test]
    fn show_treemap_saved_in_settings_acts_as_the_menus_map_switch() {
        let dir = temp("settings-treemap");
        let file = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&file, b"keepMe=1\r\n", false).unwrap();
        let mut n = next();
        n.saves = true;
        n.writer = Some(writer_over(&file, None));
        assert!(n.page.map.shown);
        for (on, shown) in [("0", false), ("1", true)] {
            let mut sp = settings_over(&mut n, &file);
            sp.draft.set("oTreemap", on);
            let out = sp.save();
            assert_eq!(out, settings_page::Outcome::Saved(vec!["oTreemap"]));
            n.settings_open = Some(sp);
            n.route_settings_outcome(&WINDOW, out, |_, _| {});
            assert_eq!(n.page.map.shown, shown, "{on}");
            assert_eq!(n.page.settings.bool("oTreemap"), Some(shown));
            assert_eq!(Settings::load_from(&file).bool("oTreemap"), Some(shown));
        }
    }

    #[test]
    fn a_chips_option_writes_its_words_into_the_box_and_the_chip_lights_from_them() {
        let (mut n, _dir) = with_place("chips");
        type_in(&mut n, "report");
        // Size is the third chip; its fifth option is "over 1 GB"
        n.chip_pick(2, 4);
        assert_eq!(n.page.field.text(), "report size:>1gb");
        assert_eq!(search_query::lit(n.page.field.text())[2].as_deref(), Some("over 1 GB"));
        assert_eq!(n.page.ui.reads.plain, "report size:>1gb", "the reads are of the new words");
        assert_eq!(n.page.focus, Focus::Field);
        // a lit chip's press takes its words out
        let l = n.page.lay(page::SIZE.0, page::SIZE.1);
        n.page.ui.chips = vec![Rect::new(0.0, 0.0, 10.0, 10.0); 6];
        n.fire_search(Instant::now(), Hover::Chip(2), &l);
        assert_eq!(n.page.field.text().trim(), "report");
        // an unlit chip's press opens its menu, hanging from the chip
        n.fire_search(Instant::now(), Hover::Chip(0), &l);
        assert!(matches!(n.page.ui.menu, Some((search_ui::Anchor::Chip(0), _))));
        // a prompt leaves the caret after its keyword, for the value
        n.chip_pick(1, 7);
        assert!(n.page.field.text().ends_with("ext:"), "{:?}", n.page.field.text());
        assert_eq!(n.page.field.field().caret().0, n.page.field.text().len());
    }

    #[test]
    fn the_buttons_of_the_row_do_what_the_winui_front_end_does_and_delete_asks_for_picks() {
        let (mut n, _dir) = with_place("buttons");
        let l = n.page.lay(page::SIZE.0, page::SIZE.1);
        // "?" toggles the help list
        n.fire_search(Instant::now(), Hover::Help, &l);
        assert!(n.page.ui.help && n.page.help_shown());
        n.fire_search(Instant::now(), Hover::Help, &l);
        assert!(!n.page.ui.help);
        // Delete with nothing picked says to pick first (1.0.16's `say_pick`)
        n.fire_search(Instant::now(), Hover::DeleteBtn, &l);
        assert_eq!(n.page.said.as_deref(), Some(sprawl_shell::manual_delete::pick_words(false).0));
        // Use as filter: one pattern goes to the filter box and File View comes up; a search that
        // is more than a pattern says why not
        type_in(&mut n, "report 2024");
        n.fire_search(Instant::now(), Hover::UseFilter, &l);
        assert!(n.page.said.as_deref().is_some_and(|s| s.contains("one pattern")), "{:?}", n.page.said);
        assert!(n.page.filter.text().is_empty() && n.page.on_search());
        type_in(&mut n, "*.iso");
        n.fire_search(Instant::now(), Hover::UseFilter, &l);
        assert_eq!(n.page.filter.text(), "*.iso");
        assert_eq!(n.page.tab, page::FILES_TAB);
        // the saved searches' menu opens with what the history holds
        n.show_tab_at(Instant::now(), page::SEARCH_TAB);
        n.page.ui.history = Some(search_query::History { recent: vec!["old query".into()], pinned: vec![] });
        n.fire_search(Instant::now(), Hover::Recent, &l);
        let Some((search_ui::Anchor::Saved, menu)) = &n.page.ui.menu else { panic!("the saved searches' menu") };
        assert!(menu.items.iter().any(|i| i.label == "old query"));
        // leaving the tab closes it
        n.show_tab_at(Instant::now(), page::FILES_TAB);
        assert!(n.page.ui.menu.is_none());
    }

    #[test]
    fn the_box_reads_its_dates_and_a_word_not_understood_and_the_help_gives_its_examples_to_the_box() {
        let (mut n, _dir) = with_place("reads");
        type_in(&mut n, "report dm:2026-13");
        let (hint, bad) = sprawl_shell::search_logic::search_hint(&n.page.ui.reads);
        assert!(bad && hint.contains("can't be understood"), "{hint}");
        assert_eq!(n.page.count_line(), ("Nothing searched: a word can't be understood (see below the box)".into(), true));
        // dc: and da: are the front end's reads of the disk: said, not searched
        type_in(&mut n, "report dc:2026");
        assert!(!n.page.ui.reads.dates.is_empty());
        assert_eq!(n.page.ui.reads.plain.trim(), "report");
        // an example from the help is added to what is typed, and the help closes
        type_in(&mut n, "report");
        n.page.ui.help = true;
        n.page.ui.examples = vec![(Rect::new(0.0, 0.0, 10.0, 10.0), "ext:jpg;png")];
        n.fire_search(Instant::now(), Hover::Example(0), &n.page.lay(page::SIZE.0, page::SIZE.1));
        assert_eq!(n.page.field.text(), "report ext:jpg;png");
        assert!(!n.page.ui.help);
    }

    #[test]
    fn the_scan_on_screen_is_a_place_of_search_that_follows_the_filter_and_a_late_reading_is_dropped() {
        let (mut n, _dir) = with_place("scan-place");
        let scan = Arc::new(tree_of(&[("a.bin", 0, 10, false)]));
        n.page.tree = Some(scan.clone());
        n.page.places.insert(0, Arc::new(find::of_scan(scan.clone())));
        assert!(n.page.places[0].scan && !n.page.places[1].scan);
        // a new scan waiting for the filter's view of it: none of the scan is searched meanwhile,
        // and the folder read at start still is
        n.page.held = true;
        n.tree_changed();
        assert_eq!(n.page.places.iter().filter(|p| p.scan).count(), 0);
        assert_eq!(n.page.places.len(), 1);
        // a reading that comes after a newer one was asked for changes nothing; the newest is taken
        n.page.held = false;
        let (old, newest) = (n.place_seq, n.place_seq + 1);
        n.place_seq = newest;
        n.take_scan_place(true, old, find::of_scan(scan.clone()));
        assert_eq!(n.page.places.iter().filter(|p| p.scan).count(), 0);
        n.take_scan_place(true, newest, find::of_scan(scan.clone()));
        assert!(n.page.places[0].scan && n.page.places.len() == 2);
        n.take_scan_place(true, newest, find::of_scan(scan));
        assert_eq!(n.page.places.len(), 2, "a new reading replaces the last, never adds");
    }

    #[test]
    fn suggestions_come_while_a_keyword_is_typed_and_tab_takes_one() {
        let (mut n, _dir) = with_place("suggest");
        let l = n.page.lay(page::SIZE.0, page::SIZE.1);
        type_in(&mut n, "report ext:");
        let shown = n.page.ui.suggest.as_ref().map(|s| s.items.len()).unwrap_or(0);
        assert!(shown > 0, "ext: offers the families");
        assert!(n.suggest_key(KeyName::Up, &l) && n.page.ui.highlight.is_some(), "Up goes into the list; Down with none lit is the results'");
        assert!(n.suggest_key(KeyName::Tab, &l));
        assert!(n.page.ui.suggest.is_none() || n.page.field.text() != "report ext:", "{:?}", n.page.field.text());
        assert!(n.page.field.text().starts_with("report ext:") && n.page.field.text().len() > "report ext:".len());
        // Esc closes a list that is showing; with none the box keeps the key
        type_in(&mut n, "x ext:");
        assert!(n.suggest_key(KeyName::Escape, &l) && n.page.ui.suggest.is_none());
        assert!(!n.suggest_key(KeyName::Escape, &l));
        // Enter with nothing highlighted is the box's: it goes to the results
        type_in(&mut n, "x ext:");
        assert!(!n.suggest_key(KeyName::Enter, &l));
    }

    #[test]
    fn the_controls_are_found_where_they_were_drawn() {
        let (mut n, _dir) = with_place("targets");
        type_in(&mut n, "report");
        let (w, h) = page::SIZE;
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(w as u32, h as u32);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        let v = View { w, h, active: true, maximized: false, caret_on: true, bar_active: false };
        n.page.paint(&mut p, &v, None);
        let l = n.page.lay(w, h);
        assert_eq!(n.page.ui.chips.len(), 6);
        for (k, r) in n.page.ui.chips.clone().into_iter().enumerate() {
            assert_eq!(n.target(w, h, r.cx(), r.cy()), Some(Hover::Chip(k)));
        }
        for (r, hover) in [(l.help, Hover::Help), (l.recent, Hover::Recent), (l.use_filter, Hover::UseFilter), (l.map_button, Hover::MapBtn), (l.delete, Hover::DeleteBtn), (l.scope, Hover::Scope)] {
            assert_eq!(n.target(w, h, r.cx(), r.cy()), Some(hover));
        }
        // the filter chip shows while the filter box holds a pattern, and the box itself is not on this tab
        assert!(n.page.ui.filter_chip.is_none());
        n.page.filter.field_mut().set_text("*.log");
        n.page.paint(&mut p, &v, None);
        let r = n.page.ui.filter_chip.expect("the Filter chip");
        assert_eq!(n.target(w, h, r.cx(), r.cy()), Some(Hover::FilterChip));
        assert_ne!(n.target(w, h, l.filter.cx(), l.filter.cy()), Some(Hover::FilterClear));
        n.take_filter_off();
        assert!(n.page.filter.text().is_empty());
        // the help list's examples are targets while the box is empty
        type_in(&mut n, "");
        n.page.paint(&mut p, &v, None);
        let (r, _) = n.page.ui.examples[0];
        assert_eq!(n.target(w, h, r.cx(), r.cy()), Some(Hover::Example(0)));
    }


    // ---- the outside review's cases (PR 21): each is a test that fails without its fix

    /// A folder of files (names may hold `/`), sizes given.
    fn folder_of(tag: &str, files: &[(&str, usize)]) -> sprawl_core::local::OwnedDir {
        let dir = temp(tag);
        for (name, n) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, vec![b'x'; *n]).unwrap();
        }
        dir
    }

    fn scan_place_of(dir: &Path) -> Place {
        find::of_scan(Arc::new(sprawl_core::walk::inventory(dir, &Progress::new()).unwrap()))
    }

    fn shared_place_of(dir: &Path, saved: bool) -> Place {
        let p = find::scan(dir, &[]).unwrap();
        let now = std::time::SystemTime::now();
        Place::of_slot(0, &search_places::Place {
            volume: None,
            ix: p.ix,
            as_of: saved.then_some(now),
            read_at: now,
            errors: p.errors,
            drive: (!saved).then(|| r"Q:\".into()),
        })
    }

    /// The window with a search worker that is a queue the test runs by hand, so `search()` really
    /// dispatches.
    pub(super) fn dispatching() -> (Next, std::sync::mpsc::Receiver<SearchJob>) {
        let mut n = next();
        let (tx, rx) = std::sync::mpsc::channel();
        n.search_tx = Some(tx);
        (n, rx)
    }

    /// Runs the newest job asked for, as the worker runs it, and gives its answer to the page as
    /// the window does (`Msg::Hits`).
    pub(super) fn answer(n: &mut Next, rx: &std::sync::mpsc::Receiver<SearchJob>) -> bool {
        let job = rx.try_iter().last().expect("a search was asked for");
        let hits = run_job(&job).expect("not cancelled");
        n.page.set_hits(hits, n.gen)
    }

    fn name_of(n: &Next, row: (u32, u32)) -> String {
        let (p, id) = n.page.hits.item(row).expect("the row's place");
        p.ix.name(id)
    }

    pub(super) fn fixture_inventory(roots: &[(&str, u32)]) -> drives::DriveInventory {
        drives::DriveInventory {
            drives: roots.iter().map(|(root, _)| Drive { root: (*root).into(), label: "Fixture".into(), kind: 3 }).collect(),
            local: roots.iter().map(|(root, serial)| ((*root).into(), Some((*serial, "fixture".into())))).collect(),
        }
    }

    fn discover_fixture(n: &mut Next, messages: &std::sync::mpsc::Receiver<Msg>, roots: &[(&str, u32)]) {
        let fixture = fixture_inventory(roots);
        let scope = n.page.lay(WINDOW.w, WINDOW.h).scope;
        n.open_scope_menu(scope, || (fixture, None));
        let message @ Msg::Drives(..) = messages.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!("expected discovery from the worker");
        };
        assert!(n.dispatch_search_message(&WINDOW, message, |_| {}).is_none());
    }

    fn drive_timer(n: &mut Next, now: Instant) {
        assert!(n.dispatch_search_timer("search-reads", now, |_| {}));
    }

    fn collect_place_reads(n: &mut Next) {
        let until = Instant::now() + Duration::from_secs(10);
        while n.page.more.is_reading() {
            assert!(Instant::now() < until, "timed out reading the fixture");
            drive_timer(n, Instant::now());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn scope_choice(n: &Next, root: &str) -> (String, bool) {
        let scope = n.page.lay(WINDOW.w, WINDOW.h).scope;
        let menu = n.page.scope_menu(scope);
        menu.items.iter().find_map(|item| match &item.id {
            search_ui::Pop::Drive(d, on) if d == root => Some((d.clone(), *on)),
            _ => None,
        }).expect("fixed drive in scope menu")
    }

    fn pick_scope_drive(n: &mut Next, root: &str) {
        let (root, on) = scope_choice(n, root);
        n.set_search_drive(root, on);
    }

    fn scope_window(file: &Path) -> (Next, std::sync::mpsc::Receiver<Msg>) {
        let mut n = next();
        let (posted, messages) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(posted));
        n.writer = Some(writer_over(file, None));
        n.saves = true;
        n.time = false;
        n.page.settings = Settings::load_from(file);
        (n, messages)
    }

    #[test]
    fn test_targets_and_settings_writer_are_window_free() {
        let manifest = include_str!("../Cargo.toml");
        assert!(!manifest.lines().any(|line| line.trim() == "harness = false"));
        let mut n = next();
        n.saves = true;
        let blocked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| { let _ = n.settings_writer(); }));
        assert!(blocked.is_err(), "a fixture writer must be installed before writing");
        assert!(n.writer.is_none());
    }

    #[test]
    fn an_open_scope_menu_keeps_the_drive_choice_it_displayed() {
        let dir = temp("scope-choice");
        let file = dir.path().join("Sprawl/settings.ini");
        sprawl_advisor::write_local(&file, b"searchDrivesOn=\r\n", false).unwrap();
        let (mut n, messages) = scope_window(&file);
        let (mut other, other_messages) = scope_window(&file);
        discover_fixture(&mut n, &messages, &[(r"Q:\", 1)]);
        discover_fixture(&mut other, &other_messages, &[(r"Q:\", 1)]);
        let (root, on) = scope_choice(&n, r"Q:\");
        assert!(on);
        pick_scope_drive(&mut other, r"Q:\");
        deliver_settings_message(&mut other, &other_messages);
        n.page.settings.remember("searchDrivesOn", &root);
        n.search_settings_changed();
        assert!(n.page.more.drives_on().contains(&root), "the in-memory state changed while the menu choice was outstanding");
        n.set_search_drive(root, on);
        deliver_settings_message(&mut n, &messages);
        assert_eq!(Settings::load_from(&file).get("searchDrivesOn"), Some(r"Q:\"));
    }

    fn fixture_tree(root: &str, name: &str) -> Tree {
        let mut tree = tree_of(&[(name, 0, 10, false)]);
        tree.root_path = PathBuf::from(root);
        tree
    }

    #[test]
    fn history_queues_only_accepted_opted_in_scans_even_with_a_display_filter() {
        #[derive(Clone, Copy)]
        enum Completion { Accepted, Stopped, Superseded, Failed, Stale }
        use Completion::*;
        let run = |saves, enabled, method, completion| {
            let mut n = next();
            n.saves = saves;
            if enabled {
                n.page.settings.remember("snapshots", "1");
            }
            n.page.filter.field_mut().set_text("*.log");
            let subject = PathBuf::from(r"C:\HistoryFixture");
            let progress = Progress::new();
            if matches!(completion, Stopped) { progress.cancel(); }
            n.page.header.job = Some(Job { subject: subject.clone(), progress, started: Instant::now() });
            if matches!(completion, Superseded) { n.pending = Some(Source::Folder(subject.clone())); }
            let mut tree = fixture_tree(subject.to_str().unwrap(), "hidden-by-filter.bin");
            tree.method = method;
            let result = if matches!(completion, Failed) { Err(std::io::Error::other("fixture read failure")) } else { Ok(tree) };
            let answer = ScanAnswer { root: None, volume: None, combined_volumes: Vec::new(), confirmed: Default::default(), observed: Instant::now(), result };
            let mut saves = 0;
            let gen = n.scan_gen + u64::from(matches!(completion, Stale));
            let before = SystemTime::now();
            assert!(n.dispatch_search_message(&WINDOW, Msg::Scanned(gen, answer), |effect| {
                if matches!(effect, SearchEffect::SaveSnapshot(..)) { saves += 1; }
            }).is_none());
            if saves > 0 {
                let tree = n.page.tree.as_ref().unwrap();
                assert_eq!(tree.nodes[1].name, "hidden-by-filter.bin");
                assert!(n.page.held && n.page.filtered.is_none());
                assert!((before..=SystemTime::now()).contains(&n.page.map.taken));
            }
            saves
        };
        use sprawl_core::ScanMethod::{Csv, Walk};
        assert_eq!(run(true, true, Walk, Accepted), 1);
        assert_eq!(run(true, false, Walk, Accepted), 0);
        assert_eq!(run(false, true, Walk, Accepted), 0);
        assert_eq!(run(true, true, Csv, Accepted), 0);
        for completion in [Stopped, Superseded, Failed, Stale] {
            assert_eq!(run(true, true, Walk, completion), 0);
        }
    }

    #[test]
    fn history_write_and_retention_warnings_are_shown_in_the_footer() {
        let mut n = next();
        // a big scan on screen: its "N items | size" is at the footer's right, taking room
        let mut big = fixture_tree(r"D:\Big", "big.bin");
        big.nodes[ROOT].files = 12_345_678;
        big.nodes[ROOT].size = 987_654_321_098;
        n.page.tree = Some(Arc::new(big));
        let right = {
            let root = &n.page.shown_tree().unwrap().nodes[ROOT];
            format!("{} items  |  {}", sprawl_shell::format::thousands(root.items()), listing::size(root.size))
        };
        for (kind, warning) in [
            ("write", "History couldn't save this scan: Access is denied."),
            ("retention", "History retention couldn't rewrite 1800000000.18d04-0-18f010886314120c.full.dtsn; the snapshots it is built on were kept (Access is denied. (os error 5))."),
        ] {
            let gen = n.scan_gen;
            assert!(n.dispatch_search_message(&WINDOW, Msg::SnapshotWarning(gen, warning.into()), |_| {}).is_none());
            assert_eq!(n.page.said.as_deref(), Some(warning));
            let (w, h) = page::MIN_SIZE;
            let view = View { w, h, active: true, maximized: false, caret_on: false, bar_active: false };
            let mut gfx = Gfx::new();
            let picture_dir = std::env::var_os("SPRAWL_HISTORY_PICTURES").map(PathBuf::from);
            for (theme, dark) in [("dark", true), ("light", false)] {
                n.page.set_theme(dark, false);
                for scale in [1.0, 1.5] {
                    let mut bmp = mdshared_text::Bitmap::new((w * scale).round() as u32, (h * scale).round() as u32);
                    let mut p = Painter::new(&mut bmp, &mut gfx, scale);
                    let room = n.page.lay(w, h).foot.w - 72.0 - p.measure(mdshared_ui::gfx::Face::Ui, 12.0, &right);
                    // the cause comes last and may be clipped; what was kept must show whole
                    let must = warning.split_once(" (").map_or(warning, |(kept, _)| kept);
                    assert!(p.measure(mdshared_ui::gfx::Face::Ui, 12.0, must) <= room, "{kind} warning is clipped by the right-hand text");
                    n.page.paint(&mut p, &view, None);
                    if let Some(dir) = &picture_dir {
                        bmp.write_png(&dir.join(format!("next-footer-{kind}-{theme}-{scale}.png"))).unwrap();
                    }
                }
            }
        }
    }

    #[test]
    fn a_history_warning_for_an_earlier_scan_does_not_name_the_one_on_screen() {
        let mut n = next();
        n.scan_gen = 5;
        let write = "History couldn't save this scan: Access is denied.";
        let retention = "History retention couldn't rewrite a.dtsn; the snapshots it is built on were kept (denied).";
        for (gen, said, shown) in [
            (5, write, write),
            (4, write, "History couldn't save an earlier scan: Access is denied."),
            (4, retention, retention),
        ] {
            assert!(n.dispatch_search_message(&WINDOW, Msg::SnapshotWarning(gen, said.into()), |_| {}).is_none());
            assert_eq!(n.page.said.as_deref(), Some(shown));
        }
    }

    #[test]
    fn closing_waits_for_a_history_save_still_running_and_says_when_it_did_not_finish() {
        let mut n = next();
        n.snapshot_wait = Duration::from_millis(60);
        let (release, wait) = std::sync::mpsc::channel::<()>();
        n.snapshot_saves.push(std::thread::spawn(move || { let _ = wait.recv(); }));
        let note = n.finish_quit(SETTINGS_FLUSH);
        assert_eq!(note.as_deref(), Some("History was still saving the last scan; it may not have been kept."));
        // a save that finishes within the wait is waited for, and nothing is said
        let (done, ready) = std::sync::mpsc::channel::<()>();
        n.snapshot_wait = Duration::from_secs(5);
        n.snapshot_saves.push(std::thread::spawn(move || { let _ = ready.recv_timeout(Duration::from_secs(5)); }));
        done.send(()).unwrap();
        assert_eq!(n.finish_quit(SETTINGS_FLUSH), None);
        release.send(()).unwrap();
    }

    /// A Clear History still running at the close is waited for on a deadline of its own (a
    /// save that used up its wait does not shorten it), and said when it didn't finish; a count
    /// (which deletes nothing) is never waited for or taken for a clear.
    #[test]
    fn closing_waits_for_a_clear_on_its_own_deadline_and_never_for_a_count() {
        use std::sync::mpsc::channel;
        let mut n = next();
        n.snapshot_wait = Duration::from_millis(40);
        n.clear_wait = Duration::from_secs(5);
        let (release_save, save_waits) = channel::<()>();
        n.snapshot_saves.push(std::thread::spawn(move || { let _ = save_waits.recv(); }));
        // the clear ends after the saves' deadline, inside its own
        n.history_clears.push(std::thread::spawn(|| std::thread::sleep(Duration::from_millis(150))));
        assert_eq!(n.finish_quit(SETTINGS_FLUSH).as_deref(), Some("History was still saving the last scan; it may not have been kept."));
        release_save.send(()).unwrap();
        // one that runs past its own wait is said
        n.clear_wait = Duration::from_millis(40);
        let (release_clear, clear_waits) = channel::<()>();
        n.history_clears.push(std::thread::spawn(move || { let _ = clear_waits.recv(); }));
        assert_eq!(n.finish_quit(SETTINGS_FLUSH).as_deref(), Some("Clear History was still deleting snapshots; some may be left."));
        release_clear.send(()).unwrap();
        // a slow count on the open Settings page is not waited for, and nothing is said
        let mut sp = settings_host::build(n.page.settings.clone(), settings_data::Env::demo(), settings_data::Store::Never, 0, &n.page, true);
        let (release_count, count_waits) = channel::<()>();
        sp.draft.history.counts.push(std::thread::spawn(move || { let _ = count_waits.recv(); }));
        n.settings_open = Some(sp);
        n.clear_wait = Duration::from_secs(5);
        let started = Instant::now();
        assert_eq!(n.finish_quit(SETTINGS_FLUSH), None);
        assert!(started.elapsed() < Duration::from_secs(2), "the count was not waited for");
        release_count.send(()).unwrap();
    }

    #[test]
    fn a_rescan_of_a_reassigned_letter_supersedes_stale_inventory_and_rows() {
        let (mut n, answers) = dispatching();
        let (sender, messages) = std::sync::mpsc::channel();
        let post = Poster::Test(sender);
        n.post = Some(post.clone());
        let mut effects = Vec::new();
        let old_inventory = Instant::now();
        let drive = r"D:\";
        assert!(n.dispatch_search_message(&WINDOW, Msg::Drives(old_inventory, fixture_inventory(&[(drive, 1)]), None), |e| effects.push(e)).is_none());
        let publish = |n: &mut Next, serial, drive: &str, name, effects: &mut Vec<_>| {
            n.scan_gen += 1;
            let folder = format!("{drive}Live");
            n.page.header.job = Some(Job { subject: PathBuf::from(&folder), progress: Progress::new(), started: Instant::now() });
            let tree = fixture_tree(&folder, name);
            let stamp = drives::VolumeStamp { root: drive.into(), identity: Some((serial, "fixture".into())), network: None };
            spawn_scan_read(post.clone(), n.scan_gen, Some(PathBuf::from(folder)), move || Ok(tree), move || Some(stamp.clone()));
            let scanned = messages.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(matches!(scanned, Msg::Scanned(..)));
            let newer = match serial {
                3 => Some((r"D:\", 2)),
                5 => Some((r"F:\", 4)),
                _ => None,
            };
            if let Some(known) = newer {
                let newer = Msg::Drives(Instant::now(), fixture_inventory(&[known]), None);
                assert!(n.dispatch_search_message(&WINDOW, newer, |_| {}).is_none());
            }
            assert!(n.dispatch_search_message(&WINDOW, scanned, |e| effects.push(e)).is_none());
        };
        let index = |n: &mut Next| {
            let indexed = messages.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(matches!(indexed, Msg::ScanPlace(..)));
            assert!(n.dispatch_search_message(&WINDOW, indexed, |_| {}).is_none());
            let place = n.page.places.iter().find(|p| p.scan).unwrap();
            assert_eq!(place.volume.as_ref(), n.page.scan_volumes.single.as_ref(), "the published index inherits the worker stamp");
        };
        publish(&mut n, 1, drive, "disk-a.bin", &mut effects);
        index(&mut n);
        let mut startup = find::of_scan(Arc::new(fixture_tree(r"D:\Startup", "old-startup.bin")));
        startup.scan = false;
        startup.volume = n.page.scan_volumes.single.clone();
        assert!(n.dispatch_search_message(&WINDOW, Msg::Place("startup fixture".into(), Ok(startup)), |_| {}).is_none());
        n.set_box("ext:bin", 7);
        assert!(answer(&mut n, &answers));
        assert_eq!(n.page.hits.rows.len(), 2);
        let old_row = n.page.hits.rows.iter().position(|&row| name_of(&n, row) == "disk-a.bin").unwrap();
        n.search_row_menu(old_row, 20.0, 20.0, false);
        let old = n.page.row_menu.as_ref().unwrap().target.clone();
        effects.clear();
        publish(&mut n, 2, drive, "disk-b.bin", &mut effects);
        assert!(effects.iter().any(|e| matches!(e, SearchEffect::DiscoverDrives)));
        assert!(!n.page.live());
        assert!(matches!(n.resolve_row(RowCmd::Open, old), RowRun::Nothing));
        assert_eq!(n.page.scan_volumes.single.as_ref().and_then(|s| s.identity.as_ref()).map(|id| id.0), Some(2));
        assert!(!n.page.places.iter().any(|p| !p.scan && p.volume.is_some()), "the startup index belongs to disk A");
        index(&mut n);
        assert!(answer(&mut n, &answers));
        assert_eq!(name_of(&n, n.page.hits.rows[0]), "disk-b.bin");
        let older_reply = Msg::Drives(old_inventory, fixture_inventory(&[(drive, 1)]), None);
        assert!(n.dispatch_search_message(&WINDOW, older_reply, |_| {}).is_none());
        assert!(n.page.live(), "an older inventory cannot take disk B away");
        effects.clear();
        publish(&mut n, 3, r"E:\", "new-drive.bin", &mut effects);
        assert!(effects.iter().any(|e| matches!(e, SearchEffect::ConfirmScanVolume(_, root) if root == r"E:\")));
        assert!(n.awaiting_scan_volume.is_some());
        assert!(messages.try_recv().is_err(), "the unconfirmed scan has not started indexing");
        assert_eq!(name_of(&n, n.page.hits.rows[0]), "disk-b.bin");
        let confirmed = drives::VolumeStamp { root: r"E:\".into(), identity: Some((3, "fixture".into())), network: None };
        let reply = Msg::ScanVolumeConfirmed(n.scan_gen, Instant::now(), Some(confirmed));
        assert!(n.dispatch_search_message(&WINDOW, reply, |_| {}).is_none());
        index(&mut n);
        assert!(answer(&mut n, &answers));
        assert_eq!(name_of(&n, n.page.hits.rows[0]), "new-drive.bin");
        effects.clear();
        publish(&mut n, 4, r"F:\", "attached-after-inventory.bin", &mut effects);
        assert!(!effects.iter().any(|e| matches!(e, SearchEffect::ConfirmScanVolume(..))));
        index(&mut n);
        assert!(answer(&mut n, &answers));
        assert_eq!(name_of(&n, n.page.hits.rows[0]), "attached-after-inventory.bin");
        publish(&mut n, 5, r"G:\", "unconfirmed.bin", &mut effects);
        assert!(n.awaiting_scan_volume.is_some());
        let different = drives::VolumeStamp { root: r"G:\".into(), identity: Some((6, "fixture".into())), network: None };
        let reply = Msg::ScanVolumeConfirmed(n.scan_gen, Instant::now(), Some(different));
        assert!(n.dispatch_search_message(&WINDOW, reply, |_| {}).is_none());
        assert!(n.awaiting_scan_volume.is_none());
        assert_eq!(n.page.tree.as_ref().unwrap().root_path, Path::new(r"F:\Live"));
        assert!(messages.try_recv().is_err(), "a different identity cannot publish the old index");
    }

    #[test]
    fn a_rescan_retires_the_rows_of_a_missing_or_now_removable_drive() {
        for removable in [false, true] {
            let (mut n, answers) = dispatching();
            let (send, messages) = std::sync::mpsc::channel();
            n.post = Some(Poster::Test(send.clone()));
            let folder = PathBuf::from(r"D:\Live");
            let stamp = drives::VolumeStamp { root: r"D:\".into(), identity: Some((1, "fixture".into())), network: None };
            let prepare = |n: &mut Next| {
                n.scan_gen += 1;
                n.page.header.job = Some(Job { subject: folder.clone(), progress: Progress::new(), started: Instant::now() });
                n.scan_gen
            };
            let gen = prepare(&mut n);
            spawn_scan_read(Poster::Test(send.clone()), gen, Some(folder.clone()),
                || Ok(fixture_tree(r"D:\Live", "old.bin")), move || Some(stamp.clone()));
            for _ in 0..2 {
                let message = messages.recv_timeout(Duration::from_secs(5)).unwrap();
                assert!(n.dispatch_search_message(&WINDOW, message, |_| {}).is_none());
            }
            n.set_box("ext:bin", 7);
            assert!(answer(&mut n, &answers));
            let old = n.page.search_target(n.page.hits.rows.clone());
            let gen = prepare(&mut n);
            spawn_scan_read(Poster::Test(send), gen, Some(folder.clone()), move || {
                if removable { Ok(fixture_tree(r"D:\Live", "removable.bin")) }
                else { Err(std::io::Error::other("fixture drive unplugged")) }
            }, move || removable.then(|| disk_stamp(2)));
            let failed = messages.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(n.dispatch_search_message(&WINDOW, failed, |_| {}).is_none());
            assert!(matches!(n.resolve_row(RowCmd::Open, old), RowRun::Nothing));
            if removable {
                assert!(!n.page.live(), "the old fixed-volume rows are inert while the new index is built");
                let indexed = messages.recv_timeout(Duration::from_secs(5)).unwrap();
                assert!(n.dispatch_search_message(&WINDOW, indexed, |_| {}).is_none());
                assert!(answer(&mut n, &answers));
                assert_eq!(name_of(&n, n.page.hits.rows[0]), "removable.bin");
                let (place, _) = n.page.hits.item(n.page.hits.rows[0]).unwrap();
                assert_eq!(place.volume, Some(disk_stamp(2)));
            } else {
                assert!(n.page.tree.is_none(), "a failed read cannot keep the unplugged tree");
            }
        }
    }

    #[test]
    fn observing_a_single_drive_does_not_disqualify_another_startup_drive() {
        let (mut n, _answers) = dispatching();
        let (send, messages) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(send.clone()));
        let stamp = drives::VolumeStamp { root: r"D:\".into(), identity: Some((1, "fixture".into())), network: None };
        let folder = PathBuf::from(r"D:\Live");
        n.scan_gen += 1;
        n.page.header.job = Some(Job { subject: folder.clone(), progress: Progress::new(), started: Instant::now() });
        spawn_scan_read(Poster::Test(send), n.scan_gen, Some(folder), || Ok(fixture_tree(r"D:\Live", "live.bin")),
            move || Some(stamp.clone()));
        for _ in 0..2 {
            let message = messages.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(n.dispatch_search_message(&WINDOW, message, |_| {}).is_none());
        }
        let mut startup = find::of_scan(Arc::new(fixture_tree(r"C:\Startup", "startup.bin")));
        startup.scan = false;
        startup.volume = Some(drives::VolumeStamp { root: r"C:\".into(), identity: Some((2, "fixture".into())), network: None });
        assert!(n.dispatch_search_message(&WINDOW, Msg::Place("startup fixture".into(), Ok(startup)), |_| {}).is_none());
        assert!(n.page.places.iter().any(|p| p.root == Path::new(r"C:\Startup")));
        assert!(n.dispatch_search_message(&WINDOW, Msg::Drives(Instant::now(), fixture_inventory(&[(r"D:\", 1)]), None),
            |_| {}).is_none());
        assert!(!n.page.places.iter().any(|p| p.root == Path::new(r"C:\Startup")),
            "a full inventory can establish absence");
    }

    #[test]
    fn options_sort_clears_a_previous_refusal_on_success() {
        struct SortBody;
        impl tabs::Body for SortBody {
            fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
            fn command(&mut self, cmd: ViewCmd, _: Rect, _: &Frame) -> Done {
                Done { refused: !matches!(cmd, ViewCmd::Sort("Name")), ..Done::default() }
            }
        }
        let mut n = next();
        n.page.tab = page::SEARCH_TAB;
        assert!(n.dispatch_options(&WINDOW, Cmd::Sort(menus::COL_SIZE)));
        let sorted_gen = n.gen;
        assert!(n.dispatch_options(&WINDOW, Cmd::SortTitle("Items")));
        assert!(n.page.said.is_some());
        assert!(n.dispatch_options(&WINDOW, Cmd::Sort(menus::COL_SIZE)));
        assert_eq!(n.gen, sorted_gen, "choosing the active sort does not requery");
        assert!(n.page.said.is_none());
        n.page.tab = page::TREE_TAB;
        n.page.slots[page::TREE_TAB] = tabs::Slot::built(SortBody);
        assert!(n.dispatch_options(&WINDOW, Cmd::SortTitle("Items")));
        assert!(n.page.said.is_some());
        assert!(n.dispatch_options(&WINDOW, Cmd::Sort(menus::COL_NAME)));
        assert!(n.page.said.is_none());
    }

    #[test]
    fn inventory_refresh_requests_space_for_the_selected_drive() {
        let mut n = next();
        let roots = [(r"Q:\", 1), (r"R:\", 2)];
        let measured = || Some((roots[0].0.into(), (100, 40)));
        assert!(n.dispatch_search_message(&WINDOW, Msg::Drives(Instant::now(), fixture_inventory(&roots), measured()), |_| {}).is_none());
        assert!(n.page.header.drive.select(1));
        let mut measurement = None;
        assert!(n.dispatch_search_message(&WINDOW, Msg::Drives(Instant::now(), fixture_inventory(&roots), measured()), |e| {
            if let SearchEffect::MeasureSpace(root, asked) = e { measurement = Some((root, asked)); }
        }).is_none());
        let (root, asked) = measurement.expect("the selected drive needs a follow-up measurement");
        assert_eq!(root, Path::new(roots[1].0));
        assert_eq!(n.page.header.space, None);
        assert!(n.dispatch_search_message(&WINDOW, Msg::Space(root, asked, Some((200, 70))), |_| {}).is_none());
        assert_eq!(n.page.header.space, Some((200, 70)));
    }

    #[test]
    fn an_old_dropdown_acknowledgment_cannot_replace_a_settings_save() {
        let folder = temp("scope-old-ack");
        let file = folder.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&file, b"searchDrivesOn=\r\n", false).unwrap();
        let (mut n, messages) = scope_window(&file);
        discover_fixture(&mut n, &messages, &[(r"D:\", 1), (r"E:\", 2)]);
        pick_scope_drive(&mut n, r"D:\");
        let old = messages.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(old, Msg::SearchScopeLanded(_, Ok(_))));
        let mut sp = settings_over(&mut n, &file);
        sp.draft.set("searchDrivesOn", r"E:\");
        let saved = sp.save();
        assert!(matches!(saved, settings_page::Outcome::Saved(_)));
        n.settings_open = Some(sp);
        n.route_settings_outcome(&WINDOW, saved, |_, _| {});
        let generation = n.page.place_gen;
        assert!(n.search_message(&WINDOW, old, |_, _| {}).is_none());
        assert_eq!(n.page.settings.get("searchDrivesOn"), Some(r"E:\"));
        assert_eq!(n.page.more.on_list(), ["E:"]);
        assert_eq!(n.page.place_gen, generation);
    }

    #[test]
    fn stale_windows_commit_one_drive_choice_each() {
        let folder = temp("scope-two-windows");
        let file = folder.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&file, b"searchDrivesOn=\r\n", false).unwrap();
        let (mut a, a_inbox) = scope_window(&file);
        let (mut b, b_inbox) = scope_window(&file);
        let fixed = [(r"D:\", 1), (r"E:\", 2)];
        discover_fixture(&mut a, &a_inbox, &fixed);
        discover_fixture(&mut b, &b_inbox, &fixed);
        pick_scope_drive(&mut a, r"E:\");
        deliver_settings_message(&mut a, &a_inbox);
        pick_scope_drive(&mut b, r"D:\");
        deliver_settings_message(&mut b, &b_inbox);
        assert_eq!(b.page.more.on_list(), ["D:", "E:"]);
        assert_eq!(Settings::load_from(&file).get("searchDrivesOn"), Some(r"D:\,E:\"));
    }

    #[test]
    fn unstamped_winui_scope_is_used_after_discovery_and_written_on_the_first_edit() {
        let folder = temp("scope-winui");
        let file = folder.path().join("Sprawl").join("settings.ini");
        let old = b"oSearchDrives=1\r\nsearchDrivesOff=D:\\\r\n";
        sprawl_advisor::write_local(&file, old, false).unwrap();
        let (mut n, messages) = scope_window(&file);
        discover_fixture(&mut n, &messages, &[(r"D:\", 1), (r"E:\", 2), (r"F:\", 3)]);
        assert_eq!(n.page.more.on_list(), ["E:", "F:"]);
        assert_eq!(std::fs::read(&file).unwrap(), old);
        pick_scope_drive(&mut n, r"F:\");
        deliver_settings_message(&mut n, &messages);
        let saved = Settings::load_from(&file);
        assert_eq!(saved.get("searchDrivesOn"), Some(r"E:\"));
        assert_eq!(saved.get("searchDrivesOff"), Some(r"D:\,F:\"));
        assert_eq!(saved.bool("oSearchDrives"), Some(false));
        assert!(saved.get("settingsSchema").is_none());
    }

    #[test]
    fn late_settings_scope_cannot_release_the_queued_dropdown() {
        let folder = temp("queued-dropdown");
        let file = folder.path().join("Sprawl/settings.ini");
        sprawl_advisor::write_local(&file, b"searchDrivesOn=\r\n", false).unwrap();
        let (mut n, messages) = scope_window(&file);
        discover_fixture(&mut n, &messages, &[(r"D:\", 1), (r"E:\", 2)]);
        let (search, answers) = std::sync::mpsc::channel();
        n.search_tx = Some(search);
        let fixture = folder_of("queued-dropdown-scan", &[("live.bin", 10)]);
        n.page.places.push(Arc::new(scan_place_of(fixture.path())));
        n.set_box("ext:bin", 7);
        assert!(answer(&mut n, &answers));
        let (finish_save, save_gate) = std::sync::mpsc::channel();
        let (finish_dropdown, dropdown_gate) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(30), Some(save_gate));
        sp.draft.set("searchDrivesOn", r"E:\");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        n.settings_open = Some(sp);
        n.writer.as_ref().unwrap().tx.send(SettingsJob::Write(Box::new(move || {
            let _ = dropdown_gate.recv();
            None
        }))).ok().unwrap();
        pick_scope_drive(&mut n, r"D:\");
        finish_save.send(()).unwrap();
        deliver_settings_message(&mut n, &messages);
        assert!(n.scope_saving);
        assert!(answers.try_recv().is_err() && !n.page.live());
        finish_dropdown.send(()).unwrap();
        deliver_settings_message(&mut n, &messages);
        assert!(!n.scope_saving && answer(&mut n, &answers));
        assert_eq!(n.page.more.on_list(), ["D:", "E:"]);
    }

    #[test]
    fn late_snapshot_opt_out_drops_the_saved_search_rows() {
        let folder = temp("late-snapshot-optout");
        let file = folder.path().join("Sprawl/settings.ini");
        sprawl_advisor::write_local(&file, b"snapshots=1\r\n", false).unwrap();
        let (mut n, messages) = scope_window(&file);
        let (search, answers) = std::sync::mpsc::channel();
        n.search_tx = Some(search);
        let dir = folder_of("late-snapshot-tree", &[("snapshot.bin", 15)]);
        let history = folder_of("late-snapshot-history", &[]);
        let tree = sprawl_core::walk::inventory(dir.path(), &Progress::new()).unwrap();
        sprawl_advisor::history::prepare(&tree, std::time::SystemTime::now(), true).save(history.path(), 1 << 20).unwrap();
        n.saved_fixture = Some(history.path().into());
        n.set_box("ext:bin", 7);
        n.open_search_places();
        deliver_settings_message(&mut n, &messages);
        collect_place_reads(&mut n);
        assert!(answer(&mut n, &answers));
        assert_eq!(n.page.hits.rows.len(), 1);
        let (resume, wait) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(30), Some(wait));
        sp.draft.set("snapshots", "0");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        n.settings_open = Some(sp);
        resume.send(()).unwrap();
        deliver_settings_message(&mut n, &messages);
        assert_eq!(n.page.settings.bool("snapshots"), Some(false));
        assert!(n.page.live() && n.page.hits.rows.is_empty() && !n.page.more.has_places());
    }

    #[test]
    fn legacy_settings_drive_edit_keeps_another_writers_removal() {
        let folder = temp("legacy-settings-drive-delta");
        let file = folder.path().join("Sprawl/settings.ini");
        sprawl_advisor::write_local(&file, b"oSearchDrives=1\r\n", false).unwrap();
        let (mut a, a_inbox) = scope_window(&file);
        let (mut b, b_inbox) = scope_window(&file);
        let fixed = [(r"C:\", 1), (r"D:\", 2), (r"E:\", 3)];
        discover_fixture(&mut a, &a_inbox, &fixed);
        discover_fixture(&mut b, &b_inbox, &fixed);
        let (resume, gate) = std::sync::mpsc::channel();
        let mut settings = settings_over_within(&mut a, &file, Duration::from_millis(30), Some(gate));
        settings.set_drives(settings_host::fixed(&a.page));
        assert_eq!(settings.draft.get("searchDrivesOn"), r"C:\,D:\,E:\");
        settings.draft.set("searchDrivesOn", r"C:\,E:\");
        assert_eq!(settings.save(), settings_page::Outcome::Redraw);
        a.settings_open = Some(settings);
        pick_scope_drive(&mut b, r"E:\");
        deliver_settings_message(&mut b, &b_inbox);
        resume.send(()).unwrap();
        deliver_settings_message(&mut a, &a_inbox);
        assert_eq!(a.page.more.on_list(), ["C:"]);
        assert_eq!(Settings::load_from(&file).get("searchDrivesOn"), Some(r"C:\"));
        assert_eq!(Settings::load_from(&file).get("searchDrivesOff"), Some(r"D:\,E:\"));
    }

    #[test]
    fn a_held_scan_never_republishes_a_cached_drive_row_for_an_excluded_file() {
        let drive = folder_of("held-drive", &[("branch/hidden.bin", 30), ("branch/visible.bin", 10), ("other.bin", 5)]);
        let scan = Arc::new(sprawl_core::walk::inventory(&drive.path().join("branch"), &Progress::new()).unwrap());
        let (mut n, rx) = dispatching();
        let cached = find::scan(drive.path(), &[]).unwrap();
        n.page.more.push_place_for_test(Arc::new(search_places::Place { volume: None, ix: cached.ix, as_of: None, read_at: std::time::SystemTime::now(), errors: 0, drive: Some(r"Q:\".into()) }));
        n.sync_search_places();
        n.set_box("ext:bin", 7);
        assert!(answer(&mut n, &rx));
        let hidden = n.page.hits.rows.iter().position(|&r| name_of(&n, r) == "hidden.bin").unwrap();
        n.search_row_menu(hidden, 20.0, 20.0, false);
        let target = n.page.row_menu.as_ref().unwrap().target.clone();
        n.page.tree = Some(scan.clone());
        n.page.held = true;
        n.tree_changed();
        assert!(n.page.searching && !n.page.live() && rx.try_recv().is_err());
        assert_eq!(n.resolve_row(RowCmd::Open, target), RowRun::Nothing);
        let (posted, messages) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(posted));
        let pattern = "visible.bin";
        n.page.filter.field_mut().set_text(pattern);
        n.page.filtering = Some(pattern.into());
        n.filtered(pattern.into(), scan.clone(), sprawl_core::filter_tree(&scan, pattern));
        assert!(n.page.searching && !n.page.live() && rx.try_recv().is_err());
        let reading = messages.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(reading, Msg::ScanPlace(..)));
        assert!(n.search_message(&WINDOW, reading, |_, _| {}).is_none());
        assert!(answer(&mut n, &rx));
        let names: Vec<_> = n.page.hits.rows.iter().map(|&r| name_of(&n, r)).collect();
        assert_eq!(names, ["visible.bin", "other.bin"]);
    }

    #[test]
    fn search_read_timer_keeps_the_first_deadline() {
        let (mut n, _) = dispatching();
        let (_complete, pending) = std::sync::mpsc::channel();
        n.page.more.queue_read_for_test("pending".into(), None, None, pending);
        let now = Instant::now();
        let mut armed = Vec::new();
        n.arm_search_reads(now, |due| armed.push(due));
        n.arm_search_reads(now + Duration::from_millis(100), |due| armed.push(due));
        assert_eq!(armed, [now + Duration::from_millis(150)]);
        assert!(n.search_reads_timer("search-reads", armed[0], |due| armed.push(due)));
        assert_eq!(armed[1], now + Duration::from_millis(300));
    }

    #[test]
    fn drive_reads_join_and_leave_the_same_answer_generation() {
        let (mut n, rx) = dispatching();
        n.time = false;
        n.saves = true;
        n.page.settings.remember("searchDrivesOn", "Q:\\");
        n.page.settings.remember("snapshots", "0");
        let (post, messages) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(post));
        let live = folder_of("place-live", &[("live.bin", 10)]);
        n.page.places.push(Arc::new(scan_place_of(live.path())));
        let outside = folder_of("place-drive", &[("drive.bin", 20)]);
        let replacement = folder_of("place-reassigned", &[("replacement.bin", 40)]);
        let root = r"Q:\".to_string();
        n.drive_fixtures.insert(root.clone(), outside.path().into());
        n.set_box("ext:bin", 7);
        assert!(answer(&mut n, &rx));
        let before = n.page.place_gen;
        discover_fixture(&mut n, &messages, &[(&root, 1)]);
        assert!(n.page.more.is_reading());
        collect_place_reads(&mut n);
        assert!(n.page.place_gen > before && !n.page.live());
        assert!(answer(&mut n, &rx));
        let row = n.page.hits.rows[0];
        assert_eq!(name_of(&n, row), "drive.bin");
        let (place, _) = n.page.hits.item(row).unwrap();
        assert_eq!(place.volume.as_ref().and_then(|stamp| stamp.identity.as_ref()).map(|id| id.0), Some(1));
        assert!(!n.page.rows_on_scan(&[row]));
        n.search_row_menu(0, 20.0, 20.0, false);
        let target = n.page.row_menu.as_ref().unwrap().target.clone();
        let obsolete = run_job(&SearchJob {
            places: n.page.places.clone(), text: "ext:bin".into(), dates: Default::default(),
            sort: n.page.sort(), gen: n.gen + 1, place_gen: n.page.place_gen,
            cancel: Arc::new(AtomicBool::new(false)),
        }).unwrap();

        let (late, pending) = std::sync::mpsc::channel();
        let progress = Progress::new();
        n.page.more.queue_read_for_test(root.clone(), Some(root.clone()), Some(progress.clone()), pending);
        n.drive_fixtures.insert(root.clone(), replacement.path().into());
        discover_fixture(&mut n, &messages, &[(&root, 2)]);
        assert!(progress.is_cancelled());
        assert!(late.send(Err("completed after removal".into())).is_err());
        assert!(n.page.row_menu.is_none());
        assert!(!n.page.set_hits(Hits { gen: n.gen, ..obsolete }, n.gen));
        assert!(matches!(n.resolve_row(RowCmd::Open, target), RowRun::Nothing));
        collect_place_reads(&mut n);
        assert!(answer(&mut n, &rx));
        assert_eq!(name_of(&n, n.page.hits.rows[0]), "replacement.bin");
        discover_fixture(&mut n, &messages, &[]);
        assert!(n.page.more.drives_on().contains(&root));
        assert!(!n.page.live());
        assert!(answer(&mut n, &rx));
        assert_eq!(n.page.hits.rows.len(), 1);
        assert_eq!(name_of(&n, n.page.hits.rows[0]), "live.bin");
    }

    #[test]
    fn search_strip_lists_excluded_drives_and_routes_retry_from_the_painted_button() {
        let (mut n, rx) = dispatching();
        n.saves = true;
        n.page.settings.remember("searchDrivesOn", r"Q:\");
        n.page.settings.remember("snapshots", "0");
        let fixture = folder_of("retry-drive", &[("retry.bin", 10)]);
        let root = r"Q:\";
        n.drive_fixtures.insert(root.into(), fixture.path().join("missing"));
        let (post, messages) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(post));
        n.set_box("ext:bin", 7);
        discover_fixture(&mut n, &messages, &[(root, 1), (r"R:\", 2)]);
        collect_place_reads(&mut n);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(WINDOW.w as u32, WINDOW.h as u32);
        n.page.paint(&mut Painter::new(&mut bmp, &mut gfx, 1.0), &WINDOW, None);
        let [(button, retry)] = n.page.ui.strip_buttons.as_slice() else { panic!("expected one painted retry button") };
        assert_eq!(retry, root);
        let lay = n.page.lay(WINDOW.w, WINDOW.h);
        let y = (button.bottom() as usize + 2)..((button.bottom() + button.h) as usize);
        assert!(y.into_iter().any(|y| {
            let line = &bmp.pixels[(y * bmp.width as usize * 4)..][..bmp.width as usize * 4];
            let start = (lay.note.x as usize + 15) * 4;
            line[start..start + 400].as_chunks::<4>().0.iter().any(|pixel| pixel != &line[start - 4..start])
        }), "the not-included line has visible ink below the error");
        let hover = n.target(WINDOW.w, WINDOW.h, button.cx(), button.cy()).unwrap();
        assert_eq!(hover, Hover::StripButton(0));
        n.drive_fixtures.insert(root.into(), fixture.path().into());
        n.fire_search(Instant::now(), hover, &lay);
        assert!(n.page.more.is_reading(), "the painted retry button started a new read");
        collect_place_reads(&mut n);
        assert!(answer(&mut n, &rx));
        assert_eq!(name_of(&n, n.page.hits.rows[0]), "retry.bin");
    }

    #[test]
    fn changing_search_scope_blocks_commands_until_the_settings_write_lands() {
        let (mut n, rx) = dispatching();
        n.time = false;
        n.saves = true;
        let live = folder_of("scope-save-rows", &[("live.bin", 10)]);
        let folder = temp("scope-save-settings");
        let file = folder.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&file, b"units=uMB\r\n", false).unwrap();
        let (release, gate) = std::sync::mpsc::channel();
        let (post, messages) = std::sync::mpsc::channel();
        let writer = writer_over(&file, None);
        writer.tx.send(SettingsJob::Write(Box::new(move || { let _ = gate.recv(); None }))).ok().unwrap();
        n.writer = Some(writer);
        n.post = Some(Poster::Test(post));
        let root = r"Q:\".to_string();
        n.page.header.set_drives(vec![Drive { root: root.clone(), label: "Fixture".into(), kind: 3 }], None);
        n.page.places.push(Arc::new(scan_place_of(live.path())));
        n.set_box("ext:bin", 7);
        assert!(answer(&mut n, &rx));
        pick_scope_drive(&mut n, &root);
        assert!(!n.page.live() && n.open_targets().is_none());
        n.search();
        assert!(rx.try_recv().is_err(), "scope is still being saved");
        release.send(()).unwrap();
        let Msg::SearchScopeLanded(attempt, landed) = messages.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!("expected the settings result")
        };
        assert!(landed.is_ok(), "{landed:?}");
        assert_eq!(Settings::load_from(&file).get("searchDrivesOn"), Some(root.as_str()));
        assert_eq!(Settings::load_from(&file).get("searchDrivesOff"), Some(""));
        // Apply the acknowledged setting without probing the fictitious volume.
        n.saves = false;
        assert!(n.search_message(&WINDOW, Msg::SearchScopeLanded(attempt, landed), |_, _| {}).is_none());
        assert!(n.page.more.drives_on().contains(&root));
        assert!(answer(&mut n, &rx));
        assert!(n.page.live());
    }

    fn saved_fixture_set(entries: &[(&str, &str, u64)]) -> sprawl_core::local::OwnedDir {
        let history = temp("saved-list-fixture");
        for &(root, file, seconds) in entries {
            let tree = fixture_tree(root, file);
            let stamp = std::time::UNIX_EPOCH + Duration::from_secs(1_750_000_000 + seconds);
            sprawl_advisor::history::prepare(&tree, stamp, true).save(history.path(), 1 << 20).unwrap();
        }
        history
    }

    fn collect_saved_list(n: &mut Next, messages: &std::sync::mpsc::Receiver<Msg>) {
        let list = messages.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(list, Msg::SavedScanList(..)));
        assert!(n.dispatch_search_message(&WINDOW, list, |_| {}).is_none());
        collect_place_reads(n);
    }

    #[test]
    fn saved_list_uses_the_only_slot_for_an_eligible_snapshot() {
        let history = saved_fixture_set(&[(r"D:\Work\Snapshot", "hidden.bin", 2), (r"E:\Archive", "archive.bin", 1)]);
        let (mut n, answers) = dispatching();
        let (post, messages) = std::sync::mpsc::channel();
        n.saves = true;
        n.saved_fixture = Some(history.path().into());
        n.page.settings.remember("snapshots", "1");
        n.page.settings.remember("searchSnapshots", "1");
        n.post = Some(Poster::Test(post));
        let mut startup = find::of_scan(Arc::new(fixture_tree(r"D:\Work", "startup.bin")));
        startup.scan = false;
        let msg = Msg::Place("fixture startup".into(), Ok(startup));
        assert!(n.dispatch_search_message(&WINDOW, msg, |_| {}).is_none());
        n.set_box("ext:bin", 7);
        collect_saved_list(&mut n, &messages);
        assert!(answer(&mut n, &answers));
        let saved: Vec<_> = n.page.hits.rows.iter().filter_map(|&row| {
            let (p, id) = n.page.hits.item(row).unwrap();
            p.saved.map(|_| p.ix.name(id))
        }).collect();
        assert_eq!(saved, ["archive.bin"]);
    }

    #[test]
    fn the_saved_cap_leaves_room_for_the_uncovered_archive() {
        let history = saved_fixture_set(&[(r"D:\Work", "work.bin", 3), (r"D:\Work\Client", "client.bin", 2), (r"E:\Archive", "archive.bin", 1)]);
        let (mut n, answers) = dispatching();
        let (post, messages) = std::sync::mpsc::channel();
        n.saves = true;
        n.saved_fixture = Some(history.path().into());
        n.page.settings.remember("snapshots", "1");
        n.page.settings.remember("searchSnapshots", "2");
        n.post = Some(Poster::Test(post));
        n.set_box("ext:bin", 7);
        n.open_search_places();
        collect_saved_list(&mut n, &messages);
        assert!(answer(&mut n, &answers));
        let names: Vec<_> = n.page.hits.rows.iter().map(|&row| name_of(&n, row)).collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"work.bin".to_owned()));
        assert!(names.contains(&"archive.bin".to_owned()));
    }

    #[test]
    fn the_saved_loader_reserves_the_live_root_while_filtering() {
        let history = saved_fixture_set(&[(r"D:\Live", "covered.bin", 2), (r"E:\Archive", "archive.bin", 1)]);
        let (mut n, _) = dispatching();
        let (post, messages) = std::sync::mpsc::channel();
        n.saves = true;
        n.saved_fixture = Some(history.path().into());
        n.page.settings.remember("snapshots", "1");
        n.page.settings.remember("searchSnapshots", "1");
        n.post = Some(Poster::Test(post));
        n.page.tree = Some(Arc::new(fixture_tree(r"D:\Live", "live.bin")));
        n.page.held = true;
        assert!(n.page.shown_tree().is_none());
        n.open_search_places();
        collect_saved_list(&mut n, &messages);
        assert_eq!(n.page.more.slots().iter().flatten().next().unwrap().ix.root_path(), Path::new(r"E:\Archive"));
    }

    #[test]
    fn moving_the_live_root_restores_saved_scans_without_a_scope_edit() {
        let history = saved_fixture_set(&[(r"D:\LiveA", "saved-a.bin", 2)]);
        let (mut n, answers) = dispatching();
        let (post, messages) = std::sync::mpsc::channel();
        n.saves = true;
        n.saved_fixture = Some(history.path().into());
        n.page.settings.remember("snapshots", "1");
        n.page.settings.remember("searchSnapshots", "1");
        n.post = Some(Poster::Test(post));
        n.set_box("ext:bin", 7);
        let show = |n: &mut Next, root, file| {
            let tree = Arc::new(fixture_tree(root, file));
            n.page.tree = Some(tree.clone());
            assert!(n.dispatch_search_message(&WINDOW, Msg::ScanPlace(n.place_seq, find::of_scan(tree)), |_| {}).is_none());
        };
        show(&mut n, r"D:\LiveA", "live-a.bin");
        collect_saved_list(&mut n, &messages);
        assert!(answer(&mut n, &answers));
        assert_eq!(n.page.hits.rows.len(), 1);
        show(&mut n, r"E:\LiveB", "live-b.bin");
        collect_saved_list(&mut n, &messages);
        assert!(answer(&mut n, &answers));
        assert!(n.page.hits.rows.iter().any(|&row| name_of(&n, row) == "saved-a.bin"));
        assert!(n.page.hits.rows.iter().any(|&row| name_of(&n, row) == "live-b.bin"));
    }

    #[test]
    fn saving_only_search_snapshots_reconciles_the_live_saved_scope() {
        let history = saved_fixture_set(&[(r"E:\Archive", "saved.bin", 1)]);
        let profile = temp("saved-cap-setting");
        let file = profile.path().join("Sprawl/settings.ini");
        sprawl_advisor::write_local(&file, b"snapshots=1\r\nsearchSnapshots=1\r\n", false).unwrap();
        let (mut n, messages) = scope_window(&file);
        let (search, answers) = std::sync::mpsc::channel();
        n.search_tx = Some(search);
        n.saved_fixture = Some(history.path().into());
        n.set_box("ext:bin", 7);
        n.open_search_places();
        collect_saved_list(&mut n, &messages);
        assert!(answer(&mut n, &answers));
        assert_eq!(n.page.hits.rows.len(), 1);
        let (resume, gate) = std::sync::mpsc::channel();
        let mut settings = settings_over_within(&mut n, &file, Duration::from_millis(30), Some(gate));
        settings.draft.set("searchSnapshots", "0");
        assert_eq!(settings.save(), settings_page::Outcome::Redraw);
        n.settings_open = Some(settings);
        resume.send(()).unwrap();
        let landed = messages.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(n.dispatch_search_message(&WINDOW, landed, |_| {}).is_none());
        assert_eq!(n.page.settings.bool("snapshots"), Some(true));
        assert_eq!(n.page.settings.num("searchSnapshots"), Some(0.0));
        assert!(n.page.live() && n.page.hits.rows.is_empty() && !n.page.more.has_places());
    }

    #[test]
    fn saved_scans_load_from_a_fixture_and_a_live_scan_supersedes_them() {
        let dir = folder_of("saved-place-tree", &[("snapshot.bin", 15)]);
        let history = folder_of("saved-place-history", &[]);
        let tree = Arc::new(sprawl_core::walk::inventory(dir.path(), &Progress::new()).unwrap());
        let now = std::time::SystemTime::now();
        sprawl_advisor::history::prepare(&tree, now, true).save(history.path(), 1 << 20).unwrap();
        let (mut n, rx) = dispatching();
        n.set_box(".bin", 4);
        n.saves = true;
        n.page.settings.remember("snapshots", "1");
        n.saved_fixture = Some(history.path().into());
        let (post, messages) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(post));
        n.open_search_places();
        let old = messages.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(old, Msg::SavedScanList(..)));
        n.search_settings_changed();
        assert!(n.search_message(&WINDOW, old, |_, _| {}).is_none());
        assert!(!n.page.more.is_reading());
        let current = messages.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(current, Msg::SavedScanList(..)));
        assert!(n.search_message(&WINDOW, current, |_, _| {}).is_none());
        assert!(n.page.more.is_reading());
        collect_place_reads(&mut n);
        assert!(answer(&mut n, &rx));
        let (source, _) = n.page.hits.item(n.page.hits.rows[0]).unwrap();
        assert!(source.saved.is_some());
        n.page.tree = Some(tree.clone());
        n.tree_changed();
        let current = messages.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(current, Msg::ScanPlace(..)));
        assert!(n.search_message(&WINDOW, current, |_, _| {}).is_none());
        assert!(!n.page.more.has_places());
        assert!(answer(&mut n, &rx));
        assert!(n.page.rows_on_scan(&n.page.hits.rows));
        assert_eq!(n.page.hits.rows.len(), 1);
    }

    #[test]
    fn dated_searches_wait_and_read_only_the_live_matches() {
        let dir = folder_of("date-place", &[("present.bin", 10), ("missing.bin", 20)]);
        let other = folder_of("date-other", &[("other.bin", 30)]);
        let tree = Arc::new(sprawl_core::walk::inventory(dir.path(), &Progress::new()).unwrap());
        std::fs::remove_file(dir.path().join("missing.bin")).unwrap();
        let (mut n, rx) = dispatching();
        n.page.tree = Some(tree.clone());
        n.page.places.push(Arc::new(find::of_scan(tree)));
        n.page.places.push(Arc::new(find::scan(other.path(), &[]).unwrap()));
        let (finish, wait) = std::sync::mpsc::channel::<()>();
        n.export = Some(std::thread::spawn(move || { let _ = wait.recv(); }));
        let q = "ext:bin dc:>=2000-01-01";
        n.set_box(q, q.len());
        assert!(n.page.dated_wait && !n.page.live());
        assert_eq!(n.page.count_line().0, search_reads::DATED_WAIT_NOTE);
        n.poll_search_reads();
        assert!(rx.try_recv().is_err());
        finish.send(()).unwrap();
        n.export.take().unwrap().join().unwrap();
        n.poll_search_reads();
        assert_eq!(n.page.count_line().0, search_reads::READING_NOTE);
        assert!(answer(&mut n, &rx));
        assert_eq!(n.page.hits.rows.len(), 1);
        assert_eq!(name_of(&n, n.page.hits.rows[0]), "present.bin");
        assert_eq!(n.page.ui.reads.unknown, 1);
        assert!(n.page.count_line().0.contains("no time to read"));
        assert!(n.page.count_line().0.contains("only this scan"));
    }

    struct FixtureAccess {
        kept: bool,
        reads: usize,
    }

    impl search_reads::AccessTimes for FixtureAccess {
        fn kept(&self) -> bool { self.kept }
        fn reads_drive(&mut self, _: &Path) -> bool { self.kept }
        fn of(&mut self, _: &Path) -> sprawl_advisor::used::LastOpened {
            use sprawl_advisor::used::LastOpened;
            if !self.kept {
                return LastOpened::Unknown;
            }
            self.reads += 1;
            LastOpened::At(std::time::UNIX_EPOCH + Duration::from_secs(1_600_000_000), true)
        }
        fn notes(&self, _: usize) -> Vec<String> { vec!["Fixture last-access updates are off".into()] }
    }

    #[test]
    fn external_reads_never_repeat_a_date_query_with_access_updates_on_or_off() {
        let live = folder_of("date-access-live", &[("present.bin", 10)]);
        let other = folder_of("date-access-drive", &[("other.bin", 20)]);
        let tree = Arc::new(sprawl_core::walk::inventory(live.path(), &Progress::new()).unwrap());
        for kept in [true, false] {
            let (mut n, rx) = dispatching();
            n.page.tree = Some(tree.clone());
            n.page.places.push(Arc::new(find::of_scan(tree.clone())));
            let landed = |n: &mut Next, root: &str| {
                let (send, receive) = std::sync::mpsc::channel();
                n.page.more.queue_read_for_test(root.into(), Some(root.into()), None, receive);
                send.send(Ok(search_places::Place {
                    volume: None,
                    ix: find::scan(other.path(), &[]).unwrap().ix,
                    as_of: None, read_at: std::time::SystemTime::now(), errors: 0, drive: Some(root.into()),
                })).ok().unwrap();
                drive_timer(n, Instant::now());
            };
            let query = "ext:bin da:>=2000-01-01";
            n.set_box(query, query.len());
            let job = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let gen = n.gen;
            landed(&mut n, r"Q:\");
            let startup = find::scan(other.path(), &[]);
            assert!(n.dispatch_search_message(&WINDOW, Msg::Place("startup fixture".into(), startup), |_| {}).is_none());
            assert_eq!(n.gen, gen);
            assert!(rx.try_recv().is_err());
            let mut access = FixtureAccess { kept, reads: 0 };
            let mut hits = find::search_using(&job.places, &job.text, job.dates, job.sort, job.gen, &*job.cancel, Some(&mut access)).unwrap();
            hits.place_gen = job.place_gen;
            assert_eq!(hits.rows.len(), usize::from(kept));
            assert_eq!(hits.said.as_ref().map_or(0, |said| said.unknown), usize::from(!kept));
            assert_eq!(access.reads, usize::from(kept));
            assert!(n.page.set_hits(hits, gen));
            landed(&mut n, r"R:\");
            assert!(n.dispatch_search_message(&WINDOW, Msg::Place("missing fixture".into(), Err("fixture".into())), |_| {}).is_none());
            assert_eq!(n.gen, gen);
            assert!(n.page.live());
            assert!(rx.try_recv().is_err());
        }
    }

    fn options_allocated(n: &mut Next) {
        assert!(n.page.strip.open_menu(1));
        for key in [KeyName::Down, KeyName::Down, KeyName::Down, KeyName::Down, KeyName::Right, KeyName::Down, KeyName::Down] {
            let _ = n.page.strip.key(&key, Mods::default());
        }
        let menu_strip::Outcome::Chosen(Cmd::Sort(column)) = n.page.strip.key(&KeyName::Enter, Mods::default()) else {
            panic!("expected Options > Sort by > Allocated");
        };
        assert_eq!(column, menus::COL_ALLOC);
        assert!(n.dispatch_options(&WINDOW, Cmd::Sort(column)));
    }

    #[test]
    fn allocated_orders_live_rows_by_their_allocation_and_compact_rows_by_size() {
        let dir = folder_of("allocated-place", &[("large-logical.bin", 30), ("large-allocation.bin", 10)]);
        let other = folder_of("allocated-other", &[("compact.bin", 20)]);
        let third = folder_of("allocated-third", &[("smaller-compact.bin", 15)]);
        let mut tree = sprawl_core::walk::inventory(dir.path(), &Progress::new()).unwrap();
        for node in &mut tree.nodes {
            node.allocated = if node.name.as_str() == "large-allocation.bin" { 40 } else { 5 };
        }
        let (mut n, rx) = dispatching();
        let settings = temp("allocated-command");
        let file = settings.path().join("Sprawl/settings.ini");
        n.writer = Some(writer_over(&file, None));
        n.saves = true;
        n.page.places.push(Arc::new(find::of_scan(Arc::new(tree))));
        n.page.places.push(Arc::new(find::scan(other.path(), &[]).unwrap()));
        n.page.places.push(Arc::new(find::scan(third.path(), &[]).unwrap()));
        options_allocated(&mut n);
        assert_eq!(n.writer.as_ref().unwrap().flush(SETTINGS_FLUSH), Ok(()));
        assert_eq!(Settings::load_from(&file).get(page::TABLE_KEY), Some(n.page.table.to_setting().as_str()));
        n.set_box("ext:bin", 7);
        assert!(answer(&mut n, &rx));
        let names: Vec<_> = n.page.hits.rows.iter().map(|&r| name_of(&n, r)).collect();
        assert_eq!(names, ["large-allocation.bin", "compact.bin", "smaller-compact.bin", "large-logical.bin"]);
        let alloc: Vec<_> = n.page.hits.rows.iter().map(|&r| {
            let (p, id) = n.page.hits.item(r).unwrap();
            p.alloc(id)
        }).collect();
        assert_eq!(alloc, [Some(40), None, None, Some(5)]);

        struct Sorted(std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>);
        impl tabs::Body for Sorted {
            fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
            fn command(&mut self, cmd: ViewCmd, _: Rect, _: &Frame) -> Done {
                if let ViewCmd::Sort(title) = cmd {
                    self.0.borrow_mut().push(title);
                }
                Done::default()
            }
        }
        for tab in [page::TREE_TAB, page::FILES_TAB] {
            let titles = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            n.page.slots[tab] = tabs::Slot::built(Sorted(titles.clone()));
            n.page.tab = tab;
            options_allocated(&mut n);
            assert_eq!(*titles.borrow(), ["Allocated"]);
        }
    }

    #[test]
    fn rows_stay_bound_to_the_places_they_were_found_in_when_the_scan_is_replaced() {
        let big = folder_of("bound-a", &[("report-1.txt", 10), ("report-2.txt", 20), ("report-3.txt", 30), ("report-4.txt", 40)]);
        let small = folder_of("bound-b", &[("z.bin", 5)]);
        let (mut n, rx) = dispatching();
        n.page.places.push(Arc::new(scan_place_of(big.path())));
        type_in(&mut n, "report");
        assert!(answer(&mut n, &rx));
        let names = |n: &Next| n.page.hits.rows.iter().map(|&r| name_of(n, r)).collect::<Vec<_>>();
        assert_eq!(names(&n), ["report-4.txt", "report-3.txt", "report-2.txt", "report-1.txt"]);
        n.page.toggle_pick(0);
        n.page.toggle_pick(3);
        // a smaller scan takes the place of the big one (a late reading); the new search is not answered yet
        n.place_seq += 1;
        let seq = n.place_seq;
        n.take_scan_place(true, seq, scan_place_of(small.path()));
        assert_eq!(n.page.places.len(), 1);
        // the rows on screen are still the big scan's: they resolve in the places they were found in
        assert_eq!(names(&n), ["report-4.txt", "report-3.txt", "report-2.txt", "report-1.txt"]);
        // and when the page's places change under an answer still taken as current, picks and paths
        // still are its own
        n.page.searching = false;
        n.page.hits.query = n.page.ui.reads.plain.clone();
        n.page.hits.place_gen = n.page.place_gen;
        n.page.places.clear();
        let paths = n.page.target_paths(10);
        assert_eq!(paths.len(), 2, "{paths:?}");
        assert!(paths.iter().all(|p| p.starts_with(big.path())));
        // painting with fewer places than the rows were found in draws every row, from its own places
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(page::SIZE.0 as u32, page::SIZE.1 as u32);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        n.page.paint(&mut p, &View { w: page::SIZE.0, h: page::SIZE.1, active: true, maximized: false, caret_on: true, bar_active: false }, None);
        assert_eq!(n.page.drawn_rows, 4, "no row left out");
    }

    /// Paints the page once at the window's first size (the table's columns, the chips and the
    /// help list are placed as they are drawn).
    fn paint_once(n: &mut Next) {
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(page::SIZE.0 as u32, page::SIZE.1 as u32);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        n.page.paint(&mut p, &WINDOW, None);
    }

    #[test]
    fn density_keeps_the_scrolled_selection_and_painted_hits_in_search() {
        let names: Vec<_> = (0..64).map(|i| format!("file-{i:02}.bin")).collect();
        let items: Vec<_> = names.iter().enumerate().map(|(i, name)| (name.as_str(), ROOT, i as u64 + 1, false)).collect();
        let tree = Arc::new(tree_of(&items));
        let (mut n, rx) = dispatching();
        n.page.tab = page::SEARCH_TAB;
        n.page.places.push(Arc::new(find::of_scan(tree)));
        type_in(&mut n, ".bin");
        assert!(answer(&mut n, &rx));
        assert_eq!(n.page.hits.rows.len(), 64);

        let scrolled_rows = 12.25;
        let picked_row = 21;
        let picked = n.page.hits.rows[picked_row];
        n.page.scroll = scrolled_rows * page::ROW_H;
        n.press_result(picked_row, false, 1);
        let mut picks = n.page.looks.clone();
        assert!(picks.set("density", "roomy"));
        n.page.set_looks(picks);
        assert_eq!(n.page.cursor.map(|row| n.page.hits.rows[row]), Some(picked));
        assert_eq!(n.page.scroll, scrolled_rows * 36.0);

        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bitmap = mdshared_text::Bitmap::new(WINDOW.w as u32, WINDOW.h as u32);
        n.page.paint(&mut Painter::new(&mut bitmap, &mut gfx, 1.0), &WINDOW, None);
        let rows = n.page.lay(WINDOW.w, WINDOW.h).rows;
        let cy = rows.y + (picked_row as f32 - scrolled_rows + 0.5) * 36.0;
        let at = (cy as usize * bitmap.width as usize + (rows.x + 5.0) as usize) * 4;
        let [r, g, b] = n.page.pal.on;
        assert_eq!(&bitmap.pixels[at..at + 4], &[b, g, r, 255], "the selected result is painted here");

        for (y, expected) in [(cy + 36.0, picked_row + 1), (cy, picked_row)] {
            let Some(Hover::Row(row)) = n.target(WINDOW.w, WINDOW.h, rows.cx(), y) else {
                panic!("no result under the pointer at {y}");
            };
            assert_eq!(row, expected);
            n.press_result(row, false, 1);
            assert_eq!(n.page.cursor, Some(expected));
        }
    }

    #[test]
    fn a_pending_search_says_so_and_nothing_acts_on_the_rows_of_the_last_one() {
        let dir = folder_of("pending", &[("a.bin", 10), ("b.bin", 20), ("c.bin", 30)]);
        let (mut n, rx) = dispatching();
        n.page.places.push(Arc::new(scan_place_of(dir.path())));
        type_in(&mut n, ".bin");
        assert!(answer(&mut n, &rx));
        assert_eq!(n.page.count_line().0, "3 files, 60 bytes");
        assert!(n.page.actionable() && n.page.target_paths(10).is_empty());
        // a row menu opened on a result, then typing on
        n.search_row_menu(0, 10.0, 10.0, false);
        let stale = n.page.row_menu.as_ref().map(|m| m.target.clone()).expect("the row menu");
        assert_eq!(n.page.target_paths(10).len(), 1);
        type_in(&mut n, ".bi");
        assert!(n.page.row_menu.is_none(), "a new search closes a menu on the old rows");
        // the old rows stay shown, say "Searching..." whatever their totals were, and act on nothing
        assert_eq!(n.page.count_line(), ("Searching...".to_string(), false));
        assert!(!n.page.actionable() && n.page.target_paths(10).is_empty() && n.copy_command_paths(10).is_empty());
        assert!(n.search_menu(0, false, false).is_none(), "no row menu on rows of an older search");
        assert!(n.open_targets().is_none());
        assert_eq!(n.resolve_row(RowCmd::CopyPath, stale.clone()), RowRun::Nothing, "the menu's command, chosen late, does nothing");
        assert!(n.page.said.as_deref().is_some_and(|s| s.contains("changed")), "{:?}", n.page.said);
        // presses, Space and the header's tick on the old rows change nothing while it is pending
        paint_once(&mut n);
        let cursor = n.page.cursor;
        assert!(!n.press_result(1, false, 2), "no open");
        n.press_result(2, true, 1);
        n.mods.ctrl = true;
        n.press_result(1, false, 1);
        n.mods = Mods::default();
        n.page.focus = Focus::Rows;
        let l = n.page.lay(WINDOW.w, WINDOW.h);
        n.search_key(KeyName::Space, Mods::default(), false, &l);
        let tick = n.page.table.cell(l.header, 0);
        n.press_header(&l, tick.cx(), tick.cy());
        assert!(n.page.picks.is_empty() && n.page.cursor == cursor, "{:?} {:?}", n.page.picks, n.page.cursor);
        // the old answer arriving late is dropped, the new one is taken
        let late = find::search(&n.page.places, ".bin", Default::default(), n.page.sort(), n.gen - 1, &AtomicBool::new(false)).unwrap();
        assert!(!n.page.set_hits(late, n.gen));
        assert!(!n.page.actionable(), "the dropped answer changed nothing");
        assert!(answer(&mut n, &rx));
        assert!(n.page.actionable());
        n.page.toggle_pick(0);
        assert_eq!(n.resolve_row(RowCmd::CopyPath, stale), RowRun::Nothing, "a menu of an older answer does nothing on the new one");
        // an older answer's error is not shown over "Searching..."
        type_in(&mut n, "a dc:2026");
        assert!(n.page.hits.error.is_some());
        n.page.field.field_mut().set_text("a.bin");
        assert!(n.box_typed(Instant::now()).is_some());
        assert_eq!(n.page.count_line(), ("Searching...".to_string(), false));
    }

    /// A new scan, or a filter, changes what Search's "this scan" is: from that moment the answer
    /// on screen acts on nothing (picks, the row menu, the File menu), a search asked for meanwhile
    /// waits for the scan's new reading, an answer from before is dropped, and the new reading's
    /// answer is the one acted on.
    #[test]
    fn a_new_scan_or_filter_makes_the_answer_on_screen_inert_until_the_new_one_is_in() {
        let dir = folder_of("inert", &[("a.bin", 10), ("b.bin", 20), ("c.txt", 30)]);
        let other = folder_of("inert-new", &[("z.bin", 5)]);
        let (mut n, rx) = dispatching();
        let tree = Arc::new(sprawl_core::walk::inventory(dir.path(), &Progress::new()).unwrap());
        n.page.tree = Some(tree.clone());
        n.page.places.push(Arc::new(find::of_scan(tree.clone())));
        type_in(&mut n, ".bin");
        assert!(answer(&mut n, &rx));
        assert_eq!(n.page.hits.rows.len(), 2);
        let then = (n.gen, n.page.place_gen);
        // b.bin picked, its menu open
        let b = n.page.hits.rows.iter().position(|&r| name_of(&n, r) == "b.bin").unwrap();
        n.page.toggle_pick(b);
        n.search_row_menu(b, 10.0, 10.0, false);
        let stale = n.page.row_menu.as_ref().map(|m| m.target.clone()).expect("the row menu");
        for change in ["filter", "scan"] {
            if change == "filter" {
                // a filter that leaves b.bin out goes on screen
                n.page.filter.field_mut().set_text("a.*");
                n.apply_filter(false);
                n.filtered("a.*".into(), tree.clone(), sprawl_core::filter_tree(&tree, "a.*"));
            } else {
                // a new scan replaces it
                n.page.tree = Some(Arc::new(sprawl_core::walk::inventory(other.path(), &Progress::new()).unwrap()));
                n.page.filtered = None;
                n.page.filter.field_mut().set_text("");
                n.tree_changed();
            }
            assert!(n.page.row_menu.is_none(), "{change}: the menu closed");
            assert!(!n.page.actionable() && n.page.target_paths(10).is_empty() && n.copy_command_paths(10).is_empty(), "{change}: nothing acts");
            assert!(n.search_menu(b, false, false).is_none() && n.open_targets().is_none());
            assert_eq!(n.resolve_row(RowCmd::CopyPath, stale.clone()), RowRun::Nothing);
            assert_eq!(n.page.count_line().0, "Searching...");
            // typed meanwhile: nothing is searched in the old view
            type_in(&mut n, ".bi");
            assert!(rx.try_iter().next().is_none(), "{change}: no search of the old view");
            // an answer from before the change comes late: dropped
            let late = find::search(&n.page.places, ".bin", Default::default(), n.page.sort(), then.0, &AtomicBool::new(false)).unwrap();
            assert!(!n.page.set_hits(Hits { place_gen: then.1, ..late }, n.gen));
            // and one stamped with the newest search but searched in the old places: dropped too
            let stale_places = find::search(&n.page.places, ".bi", Default::default(), n.page.sort(), n.gen, &AtomicBool::new(false)).unwrap();
            assert!(!n.page.set_hits(Hits { place_gen: then.1, ..stale_places }, n.gen), "{change}: of other places");
            // the scan's new reading comes: searched, and that answer acts
            let shown = n.page.shown_tree().cloned().unwrap();
            let seq = n.place_seq;
            n.take_scan_place(true, seq, find::of_scan(shown));
            assert!(answer(&mut n, &rx));
            assert!(n.page.actionable());
            let names: Vec<String> = n.page.hits.rows.iter().map(|&r| name_of(&n, r)).collect();
            assert_eq!(names, if change == "filter" { vec!["a.bin".to_string()] } else { vec!["z.bin".to_string()] });
        }
    }

    #[test]
    fn a_scan_and_a_folder_read_at_start_over_the_same_root_are_counted_once_and_a_filtered_scan_stays_filtered() {
        let dir = folder_of("overlap", &[("a.txt", 100), ("b.txt", 200), ("sub/c.txt", 300)]);
        let scan = sprawl_core::walk::inventory(dir.path(), &Progress::new()).unwrap();
        let live = Arc::new(find::of_scan(Arc::new(scan.clone())));
        let startup = Arc::new(find::scan(dir.path(), &[]).unwrap());
        let cancel = AtomicBool::new(false);
        let sort = (find::By::Size, true);
        let hits = find::search(&[live.clone(), startup.clone()], "txt", Default::default(), sort, 1, &cancel).unwrap();
        assert_eq!((hits.files, hits.rows.len()), (3, 3), "no file twice");
        let paths: Vec<_> = hits.rows.iter().map(|&r| hits.item(r).map(|(p, id)| p.ix.path_of(id)).unwrap()).collect();
        assert_eq!(paths.iter().collect::<std::collections::HashSet<_>>().len(), 3);
        // the scan filtered to one file: what the filter left out does not come back through the startup place
        let filtered = Arc::new(find::of_scan(Arc::new(sprawl_core::filter_tree(&scan, "a.txt"))));
        let hits = find::search(&[filtered, startup.clone()], "txt", Default::default(), sort, 2, &cancel).unwrap();
        assert_eq!(hits.files, 1, "{:?}", hits.rows.iter().map(|&r| hits.item(r).map(|(p, id)| p.ix.name(id))).collect::<Vec<_>>());
        // a saved scan of the scan's folder, or round it, is left out whole
        let saved = Arc::new(Place { saved: Some(std::time::SystemTime::now()), ..find::scan(dir.path(), &[]).unwrap() });
        let hits = find::search(&[live.clone(), saved], "txt", Default::default(), sort, 3, &cancel).unwrap();
        assert_eq!(hits.files, 3);
        // a place beside the scan (another folder) still adds its own
        let other = folder_of("overlap-b", &[("d.txt", 7)]);
        let hits = find::search(&[live, Arc::new(find::scan(other.path(), &[]).unwrap())], "txt", Default::default(), sort, 4, &cancel).unwrap();
        assert_eq!(hits.files, 4);
        // Duplicate startup roots are searched once. Path resolution still defends against
        // two rows carrying the same path.
        let (mut n, rx) = dispatching();
        n.page.places = vec![Arc::new(find::scan(dir.path(), &[]).unwrap()), Arc::new(find::scan(dir.path(), &[]).unwrap())];
        type_in(&mut n, "a.txt");
        assert!(answer(&mut n, &rx));
        assert_eq!(n.page.hits.rows.len(), 1);
        let (_, id) = n.page.hits.rows[0];
        n.page.hits.places.push(n.page.places[1].clone());
        n.page.hits.rows.push((1, id));
        n.page.toggle_all();
        assert_eq!(n.page.target_paths(10).len(), 1, "one path for the two");
    }

    #[test]
    fn the_cap_is_on_the_other_places_and_the_wording_says_so() {
        let many: Vec<(String, usize)> = (0..1_100).map(|i| (format!("f{i:04}.dat"), 1)).collect();
        let files: Vec<(&str, usize)> = many.iter().map(|(n, s)| (n.as_str(), *s)).collect();
        let dir = folder_of("capped", &files);
        let scan_dir = folder_of("capped-scan", &[("f-scan.dat", 9)]);
        let was = sprawl_advisor::tuning::get(&sprawl_advisor::tuning::SEARCH_MAX_HITS);
        sprawl_advisor::tuning::set(&sprawl_advisor::tuning::SEARCH_MAX_HITS, 1_000);
        let places = [Arc::new(scan_place_of(scan_dir.path())), Arc::new(find::scan(dir.path(), &[]).unwrap())];
        let hits = find::search(&places, ".dat", Default::default(), (find::By::Size, true), 1, &AtomicBool::new(false)).unwrap();
        sprawl_advisor::tuning::set(&sprawl_advisor::tuning::SEARCH_MAX_HITS, was);
        assert_eq!(hits.matches(), 1_101);
        assert_eq!(hits.rows.len(), 1_001, "the scan's match and the first thousand of the others");
        assert_eq!(hits.capped, Some((1_000, 1_100)));
        let mut n = next();
        n.page.places = places.to_vec();
        n.page.field.field_mut().set_text(".dat");
        n.read_box();
        n.page.set_hits(hits, 1);
        n.gen = 1;
        let line = n.page.count_line().0;
        assert!(line.contains("showing the first 1,000 of 1,100 in the other places") && !line.contains("drives"), "{line}");
        // the footer: what was found and listed (not "the first"), and the items of the places searched
        assert_eq!(n.page.search_footer(), format!("1,101 found, 1,001 listed  |  {} items searched", sprawl_shell::format::thousands(places.iter().map(|p| p.items()).sum())));
    }

    /// The footer counts the items of the places searched (not one the overlap rules left out),
    /// and a no-match message offers no drive to add, which this preview cannot.
    #[test]
    fn the_footer_counts_what_was_searched_and_nothing_offers_a_drive_this_preview_cannot_add() {
        let dir = folder_of("footer", &[("a.txt", 100), ("sub/b.txt", 200), ("sub/c.txt", 300)]);
        let (mut n, rx) = dispatching();
        let live = Arc::new(scan_place_of(dir.path()));
        n.page.places = vec![live.clone(), Arc::new(find::scan(&dir.path().join("sub"), &[]).unwrap())];
        type_in(&mut n, "txt");
        assert!(answer(&mut n, &rx));
        assert_eq!(n.page.search_footer(), format!("3 found  |  {} items searched", live.items()));
        // the scan alone, and nothing matches
        n.page.places = vec![live.clone()];
        n.page.places_changed();
        type_in(&mut n, "nothing-like-this");
        assert!(answer(&mut n, &rx));
        let none = n.page.none_text().expect("a complete search has a no-match headline");
        assert!(none.starts_with("No") || none.contains("nothing-like-this"), "{none}");
        assert!(!none.contains("add a drive"), "{none}");
    }

    fn deliver_settings_message(n: &mut Next, inbox: &std::sync::mpsc::Receiver<Msg>) {
        let message = inbox.recv_timeout(Duration::from_secs(5)).expect("settings completion");
        assert!(n.search_message(&WINDOW, message, |_, _| {}).is_none());
    }

    /// A window that writes its settings into `file` (made with `keepMe=1`), through a writer
    /// whose first write waits for the gate given, and posts to the channel returned.
    fn writing_window(tag: &str, gate: Option<std::sync::mpsc::Receiver<()>>) -> (Next, sprawl_core::local::OwnedDir, PathBuf, std::sync::mpsc::Receiver<Msg>) {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().join("target/round12/fixtures");
        std::fs::create_dir_all(&target).unwrap();
        let dir = sprawl_core::local::OwnedDir::create_in(&target, tag).unwrap();
        let file = dir.path().join("Sprawl").join("settings.ini");
        sprawl_advisor::write_local(&file, b"keepMe=1\r\n", false).unwrap();
        let mut n = next();
        n.saves = true;
        let (posted, inbox) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(posted));
        n.writer = Some(writer_over(&file, gate));
        let path = file.with_file_name("searches.txt");
        search_query::history_update_at(&path, |h| {
            h.pin("pinned one");
            h.note("r2");
            h.note("r1");
        }).unwrap();
        n.history_store = search_ui::HistoryStore::Disk(path);
        (n, dir, file, inbox)
    }

    #[test]
    fn startup_reports_both_leftovers_and_remembers_scratch_until_it_is_gone() {
        use sprawl_shell::wiping_logic::{wipe_scratch, WipeLeftovers};
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-next-wipe-recovery").unwrap();
        let file = dir.path().join("Sprawl").join("settings.ini");
        let mut n = next();
        n.saves = true;
        n.writer = Some(writer_over(&file, None));
        let scratch = dir.path().join("EFSTMPWP");
        std::fs::create_dir(&scratch).unwrap();
        let work = scratch.join("fixture");
        std::fs::write(&work, b"small scratch fixture").unwrap();
        let disk = dir.path().join("ext4.vhdx");
        let send = |n: &mut Next, roots, shrink| {
            let found = WipeLeftovers { scratch: wipe_scratch(roots), shrink, shrink_record: None, mounts: Vec::new() };
            assert!(n.dispatch_search_message(&WINDOW, Msg::WipeRecovered(found), |_| {}).is_none());
        };
        let roots = [dir.path().to_path_buf()];
        send(&mut n, &roots, vec![disk]);
        assert!(matches!(n.page.deleting.modals.get(1), Some(deleting::Modal::Recovery { title: "A virtual disk may still be attached", text, .. })
            if text.contains("ext4.vhdx") && text.contains("Detach VHD")));
        assert!(matches!(n.page.deleting.modals.front(), Some(deleting::Modal::Recovery { title: "A free-space wipe left its temporary files", text, .. })
            if text.contains("almost full") && text.contains("EFSTMPWP")));
        n.writer.as_ref().unwrap().flush(Duration::from_secs(5)).unwrap();
        assert!(Settings::load_from(&file).get("wipeLeftTold").is_none());
        n.answer_delete_sheet(deleting::Btn::No, false, |_, _| panic!("Esc closed the window"));
        n.answer_delete_sheet(deleting::Btn::No, true, |_, _| panic!("OK closed the window"));
        assert!(!n.page.deleting.modal() && work.is_file());

        send(&mut n, &roots, Vec::new());
        assert_eq!(n.page.deleting.modals.len(), 1);
        n.answer_delete_sheet(deleting::Btn::No, true, |_, _| panic!("OK closed the window"));
        n.writer.as_ref().unwrap().flush(Duration::from_secs(5)).unwrap();
        let saved = Settings::load_from(&file);
        assert!(saved.get("wipeLeftTold").is_some_and(|s| s.len() == 49));
        n.page.settings = saved;
        send(&mut n, &roots, Vec::new());
        assert!(!n.page.deleting.modal());

        // A fresh folder at the same letter and name is news without an intervening absent check.
        std::fs::rename(&scratch, dir.path().join("older-fixture")).unwrap();
        std::fs::create_dir(&scratch).unwrap();
        send(&mut n, &roots, Vec::new());
        assert_eq!(n.page.deleting.modals.len(), 1);
        n.answer_delete_sheet(deleting::Btn::No, true, |_, _| panic!("OK closed the window"));
        std::fs::remove_dir(&scratch).unwrap();
        send(&mut n, &roots, Vec::new());
        n.writer.as_ref().unwrap().flush(Duration::from_secs(5)).unwrap();
        assert!(!n.page.deleting.modal());
        assert_eq!(Settings::load_from(&file).get("wipeLeftTold").unwrap_or_default(), "");
    }

    #[test]
    fn automatic_wipe_close_and_result_close_both_review_unsaved_settings() {
        for note in [None, Some("Private mount needs review")] {
            let mut n = next();
            let mut settings = settings_host::build(Settings::default(), settings_data::Env::demo(), settings_data::Store::Never, 0, &n.page, true);
            settings.draft.set("oHeader", "0");
            assert!(settings.draft.dirty());
            n.settings_open = Some(settings);
            let (tx, result) = std::sync::mpsc::channel();
            let outcome = sprawl_advisor::clean::Outcome { notes: note.map(str::to_owned).into_iter().collect(), ..Default::default() };
            tx.send(sprawl_advisor::overwrite::Wiped { outcome, ok: true, left_before_start: false, scratch_left: None }).unwrap();
            n.page.deleting.wipe = Some(wiping::Run { letter: "E:".into(), stop: Arc::default(), close_after: true, result, cleanup: Default::default(), pending: None, mount_cleanup: Default::default() });
            let mut asked = false;
            let mut review = |_: &mut Next, out| {
                assert_eq!(out, settings_page::Outcome::Redraw);
                asked = true;
            };
            let (close, overwrite) = n.take_background(None);
            assert!(overwrite.is_none());
            if note.is_some() {
                n.settle_background(close, |_, _| panic!("closed before the wipe result was read"));
                n.answer_delete_sheet(deleting::Btn::Yes, true, &mut review);
            } else {
                n.settle_background(close, &mut review);
            }
            assert!(asked);
            let settings = n.settings_open.as_ref().unwrap();
            assert!(settings.closing() && settings.draft.dirty());
        }
    }

    #[test]
    fn switching_recent_searches_off_clears_them_keeps_the_pins_and_only_once_the_write_landed() {
        // a run that writes no settings: at once
        let mut n = next();
        *n.history() = search_query::History { pinned: vec!["pinned one".into()], recent: vec!["r1".into(), "r2".into()] };
        n.saved_pick(search_ui::Saved::Keep(false));
        assert_eq!((n.history().recent.len(), n.history().pinned.clone()), (0, vec!["pinned one".to_string()]));
        assert_eq!(n.page.settings.get("searchHistory"), Some("0"));
        // the menu, in a window whose disk is slow: nothing changes until the write has landed,
        // however long it takes, and then the window takes it
        let (open, gate) = std::sync::mpsc::channel();
        let (mut n, _dir, file, inbox) = writing_window("history-menu", Some(gate));
        n.saved_pick(search_ui::Saved::Keep(false));
        assert_eq!(n.history().recent.len(), 2, "not before the write landed");
        assert_ne!(n.page.settings.get("searchHistory"), Some("0"));
        assert!(inbox.recv_timeout(Duration::from_millis(100)).is_err(), "still being written");
        open.send(()).unwrap();
        deliver_settings_message(&mut n, &inbox);
        assert_eq!((n.history().recent.len(), n.history().pinned.clone()), (0, vec!["pinned one".to_string()]));
        assert_eq!(n.page.settings.get("searchHistory"), Some("0"));
        assert!(std::fs::read_to_string(&file).unwrap().contains("searchHistory=0\r\n"));
        // an earlier write of another setting failed: the switch's own write landed, so it is taken
        let mut n = next();
        n.saves = true;
        let (posted, inbox) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(posted));
        n.writer = Some(SettingsWriter::spawn(|batch, history| {
            if batch.iter().any(|(k, _)| *k == "bad") { return Err("denied".into()); }
            let mut settings = Settings::default();
            if let Some(choice) = history { settings.stage_search_history(choice); }
            Ok(settings)
        }, |_| {}));
        *n.history() = search_query::History { pinned: vec![], recent: vec!["r1".into()] };
        n.write_setting("bad", "1".into());
        n.set_keep_history(false);
        deliver_settings_message(&mut n, &inbox);
        assert_eq!(n.page.settings.get("searchHistory"), Some("0"), "its own result, independent of the earlier failure");
        assert!(n.history().recent.is_empty());
        // its write fails: nothing changes, and it is said
        let mut n = next();
        n.saves = true;
        let (posted, inbox) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(posted));
        n.writer = Some(SettingsWriter::spawn(|_, _| Err("disk full".to_string()), |_| {}));
        *n.history() = search_query::History { pinned: vec![], recent: vec!["r1".into()] };
        n.set_keep_history(false);
        deliver_settings_message(&mut n, &inbox);
        assert_eq!(n.history().recent, ["r1"], "not cleared");
        assert!(n.page.said.as_deref().is_some_and(|s| s.contains("disk full")), "{:?}", n.page.said);
        assert_ne!(n.page.settings.get("searchHistory"), Some("0"));
    }

    /// Settings' Save with "Keep a history of searches" off: taken by the window at once when it
    /// is written in time (`take_saved`, what `settings_outcome` runs for Saved), and taken when
    /// it lands when the Save stopped waiting for it first.
    #[test]
    fn a_settings_save_of_the_history_off_clears_the_recent_searches_when_it_lands_even_late() {
        let (mut n, _dir, file, inbox) = writing_window("history-save", None);
        let mut sp = settings_over(&mut n, &file);
        sp.draft.set("searchHistory", "0");
        let out = sp.save();
        n.settings_open = Some(sp);
        n.route_settings_outcome(&WINDOW, out, |_, effect| assert_eq!(effect, settings_page::Outcome::Mode(0)));
        assert_eq!(n.page.settings.get("searchHistory"), Some("0"));
        deliver_settings_message(&mut n, &inbox);
        assert_eq!((n.history().recent.len(), n.history().pinned.len()), (0, 1));
        // a disk slower than the Save waits: the page says it may not be saved, nothing is
        // cleared; when it lands, the window takes it
        let (open, gate) = std::sync::mpsc::channel();
        let (mut n, _dir, file, inbox) = writing_window("history-save-late", None);
        let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(50), Some(gate));
        sp.draft.set("searchHistory", "0");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw, "the wait ran out");
        assert!(sp.note().is_some_and(|(why, bad)| bad && why.contains("took longer")), "{:?}", sp.note());
        assert_eq!(n.history().recent.len(), 2);
        open.send(()).unwrap();
        deliver_settings_message(&mut n, &inbox);
        assert_eq!((n.history().recent.len(), n.history().pinned.len()), (0, 1));
        assert_eq!(n.page.settings.get("searchHistory"), Some("0"));
    }

    fn pause_after_history_opt_out(a: &mut Next, file: &Path) -> std::sync::mpsc::Sender<()> {
        let (written, off_landed) = std::sync::mpsc::channel();
        let (resume, wait) = std::sync::mpsc::channel();
        let ini = file.to_path_buf();
        a.writer = Some(SettingsWriter::spawn(move |batch, history| {
            let settings = save_settings_with(batch, history, Settings::load_from(&ini), |s| s.save_unstamped_to(&ini))?;
            written.send(()).unwrap();
            wait.recv().unwrap();
            Ok(settings)
        }, |_| {}));
        a.set_keep_history(false);
        off_landed.recv_timeout(Duration::from_secs(5)).expect("A wrote the opt-out");
        resume
    }

    fn another_history_window(file: &Path) -> (Next, std::sync::mpsc::Receiver<Msg>) {
        let mut n = next();
        n.saves = true;
        n.writer = Some(writer_over(file, None));
        n.history_store = search_ui::HistoryStore::Disk(file.with_file_name("searches.txt"));
        let (post, inbox) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(post));
        (n, inbox)
    }

    fn turn_history_on_then_off(b: &mut Next, inbox: &std::sync::mpsc::Receiver<Msg>, file: &Path) {
        for keep in [true, false] {
            b.saved_pick(search_ui::Saved::Keep(keep));
            deliver_settings_message(b, inbox);
            assert_eq!(Settings::load_from(file).bool("searchHistory"), Some(keep));
        }
    }

    fn assert_latest_opt_out(a: &Next, b: &mut Next, file: &Path) {
        type_in(b, "query after the last opt-out");
        let l = b.page.lay(WINDOW.w, WINDOW.h);
        b.search_key(KeyName::Enter, Mods::default(), false, &l);
        let history = search_query::history_load_at(&file.with_file_name("searches.txt"));
        assert!(history.recent.is_empty(), "a search after the last opt-out was recorded: {:?}", history.recent);
        assert_eq!(history.pinned, ["pinned one"]);
        let disk = Settings::load_from(file);
        assert_eq!(disk.bool("searchHistory"), Some(false));
        assert!(disk.get(sprawl_shell::settings::SEARCH_HISTORY_AT).unwrap().parse::<u128>().is_ok());
        assert_eq!(a.page.settings.bool("searchHistory"), Some(false), "A learned the stored value");
    }

    fn submit_history_at(n: &mut Next, file: &Path, keep: bool, at: u128) {
        let choice = HistoryChoice::capture(keep, at, Some(file));
        let path = n.history_store.disk_path().map(Path::to_path_buf);
        let post = n.post.clone();
        n.settings_writer().set_history(choice, path, post);
    }

    #[test]
    fn a_fresh_history_opt_out_lands_after_clock_rollback() {
        let (mut a, _dir, file, a_inbox) = writing_window("history-clock-rollback", None);
        let (mut b, b_inbox) = another_history_window(&file);
        submit_history_at(&mut a, &file, true, 200);
        deliver_settings_message(&mut a, &a_inbox);
        assert_eq!(Settings::load_from(&file).bool("searchHistory"), Some(true));

        submit_history_at(&mut b, &file, false, 100);
        deliver_settings_message(&mut b, &b_inbox);
        assert_eq!(b.page.settings.bool("searchHistory"), Some(false));
        assert_eq!(Settings::load_from(&file).get("searchHistory"), Some("0"));
        assert!(search_query::history_load_at(&file.with_file_name("searches.txt")).recent.is_empty());
    }

    #[test]
    fn equal_history_choice_timestamps_favor_off() {
        let (mut a, _dir, file, a_inbox) = writing_window("history-equal-stamps", None);
        let (mut b, b_inbox) = another_history_window(&file);
        submit_history_at(&mut a, &file, true, 200);
        deliver_settings_message(&mut a, &a_inbox);
        assert_eq!(Settings::load_from(&file).bool("searchHistory"), Some(true));
        submit_history_at(&mut b, &file, false, 200);
        deliver_settings_message(&mut b, &b_inbox);
        assert_eq!(Settings::load_from(&file).bool("searchHistory"), Some(false));

        // The revision has not changed since capturing this enable. The tie alone refuses it.
        submit_history_at(&mut a, &file, true, 200);
        deliver_settings_message(&mut a, &a_inbox);
        assert_latest_opt_out(&a, &mut b, &file);
    }

    #[test]
    fn legacy_history_opt_out_blocks_a_delayed_port_enable_even_with_identical_bytes() {
        let (mut a, _dir, file, a_inbox) = writing_window("history-legacy-opt-out", None);
        let (mut b, b_inbox) = another_history_window(&file);
        let mut legacy = Settings::load_from(&file);
        legacy.set_bool("searchHistory", false);
        legacy.save_to(&file).unwrap();
        submit_history_at(&mut b, &file, false, 1);
        deliver_settings_message(&mut b, &b_inbox);
        a.page.settings = Settings::load_from(&file);
        let before = std::fs::read(&file).unwrap();

        let (resume, gate) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut a, &file, Duration::from_millis(30), Some(gate));
        sp.draft.set("searchHistory", "1");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        assert!(sp.note().is_some_and(|(why, _)| why.starts_with(SAVE_WAIT_TIMEOUT)));
        a.settings_open = Some(sp);

        // The WinUI Search menu stages the boolean and calls Settings::save; it leaves the
        // port's companion stamp alone. save_to uses that same write for the fixture file.
        let mut legacy = Settings::load_from(&file);
        for keep in [true, false] {
            legacy.set_bool("searchHistory", keep);
            legacy.save_to(&file).unwrap();
            assert_eq!(Settings::load_from(&file).bool("searchHistory"), Some(keep));
        }
        assert_eq!(std::fs::read(&file).unwrap(), before, "the old writer restored the same bytes");

        resume.send(()).unwrap();
        deliver_settings_message(&mut a, &a_inbox);
        deliver_settings_message(&mut a, &a_inbox);
        assert_latest_opt_out(&a, &mut b, &file);
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert_eq!(a.settings_open.as_ref().unwrap().draft.get("searchHistory"), "0");
    }

    #[test]
    fn a_units_save_retries_history_without_renewing_the_old_enable() {
        let (mut a, _dir, file, a_inbox) = writing_window("history-units-retry", None);
        let (mut b, b_inbox) = another_history_window(&file);
        b.saved_pick(search_ui::Saved::Keep(false));
        deliver_settings_message(&mut b, &b_inbox);
        a.page.settings = Settings::load_from(&file);

        let (resume, gate) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut a, &file, Duration::from_millis(30), Some(gate));
        sp.draft.set("searchHistory", "1");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        assert!(sp.note().is_some_and(|(why, _)| why.starts_with(SAVE_WAIT_TIMEOUT)));

        turn_history_on_then_off(&mut b, &b_inbox, &file);
        let opt_out = Settings::load_from(&file);
        sp.draft.set("decimal", "1");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        assert!(sp.note().is_some_and(|(why, _)| why.starts_with(SAVE_WAIT_TIMEOUT)));
        resume.send(()).unwrap();
        assert_eq!(a.writer.as_ref().unwrap().flush(SETTINGS_FLUSH), Ok(()));

        // Route both history outcomes. The separate Settings completions would also change
        // the global formatter used by other tests.
        for _ in 0..2 {
            deliver_settings_message(&mut a, &a_inbox);
            let done = a_inbox.recv_timeout(Duration::from_secs(5)).expect("late Settings Save");
            assert!(matches!(done, Msg::SettingsSavedLate(..)));
        }
        assert_latest_opt_out(&a, &mut b, &file);
        let disk = Settings::load_from(&file);
        assert_eq!(disk.get(sprawl_shell::settings::SEARCH_HISTORY_AT), opt_out.get(sprawl_shell::settings::SEARCH_HISTORY_AT));
        assert_eq!(disk.bool("decimal"), Some(true), "the separate units setting was written");
    }

    fn retry_history_after_a_failed_save(late: bool) {
        use std::os::windows::fs::OpenOptionsExt;

        let (mut a, _dir, file, a_inbox) = writing_window("history-failed-save", None);
        let (mut b, b_inbox) = another_history_window(&file);
        b.saved_pick(search_ui::Saved::Keep(false));
        deliver_settings_message(&mut b, &b_inbox);
        a.page.settings = Settings::load_from(&file);

        let (resume, gate) = std::sync::mpsc::channel();
        let mut sp = if late {
            settings_over_within(&mut a, &file, Duration::from_millis(30), Some(gate))
        } else {
            settings_over(&mut a, &file)
        };
        // An exclusive open blocks the real settings write. The directory metadata lookup
        // can still capture the original history choice.
        let busy = std::fs::OpenOptions::new().write(true).share_mode(0).open(&file).unwrap();
        sp.draft.set("searchHistory", "1");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        if late {
            assert!(sp.note().is_some_and(|(why, bad)| bad && why.starts_with(SAVE_WAIT_TIMEOUT)));
            a.settings_open = Some(sp);
            resume.send(()).unwrap();
            let failed = a_inbox.recv_timeout(Duration::from_secs(5)).expect("late Save failure");
            assert!(matches!(failed, Msg::SettingsSaveFailed(..)));
            assert!(a.search_message(&WINDOW, failed, |_, _| {}).is_none());
            sp = a.settings_open.take().unwrap();
        }
        assert!(sp.note().is_some_and(|(why, bad)| bad && why.starts_with("Couldn't save the settings")));
        assert!(sp.draft.dirty());
        assert_eq!(sp.draft.get("searchHistory"), "1");
        drop(busy);

        turn_history_on_then_off(&mut b, &b_inbox, &file);
        let opt_out = Settings::load_from(&file);
        let ini = file.clone();
        sp.draft.writer = a.draft_writer_with(move |s| s.save_unstamped_to(&ini), SETTINGS_FLUSH);
        sp.draft.set("decimal", "1");
        let out = sp.save();
        assert!(matches!(out, settings_page::Outcome::Saved(ref keys) if keys.contains(&"decimal")), "{out:?}");
        deliver_settings_message(&mut a, &a_inbox);
        assert_latest_opt_out(&a, &mut b, &file);
        let disk = Settings::load_from(&file);
        assert_eq!(disk.get(sprawl_shell::settings::SEARCH_HISTORY_AT), opt_out.get(sprawl_shell::settings::SEARCH_HISTORY_AT));
        assert_eq!(disk.bool("decimal"), Some(true), "the unrelated units change still landed");
        assert_eq!(sp.draft.get("searchHistory"), "0");
    }

    #[test]
    fn a_timely_failed_save_does_not_renew_a_history_enable() {
        retry_history_after_a_failed_save(false);
    }

    #[test]
    fn a_late_failed_save_does_not_renew_a_history_enable() {
        retry_history_after_a_failed_save(true);
    }

    #[test]
    fn a_timed_out_history_save_cannot_override_another_windows_later_choice() {
        let (mut a, _dir, file, a_inbox) = writing_window("history-slow-settings", None);
        let (mut b, b_inbox) = another_history_window(&file);
        b.saved_pick(search_ui::Saved::Keep(false));
        deliver_settings_message(&mut b, &b_inbox);
        a.page.settings = Settings::load_from(&file);

        let (resume, gate) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut a, &file, Duration::from_millis(30), Some(gate));
        sp.draft.set("searchHistory", "1");
        sp.draft.set("oAuto", "0");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        assert!(sp.note().is_some_and(|(why, _)| why.starts_with(SAVE_WAIT_TIMEOUT)));
        a.settings_open = Some(sp);

        turn_history_on_then_off(&mut b, &b_inbox, &file);
        resume.send(()).unwrap();
        deliver_settings_message(&mut a, &a_inbox);
        deliver_settings_message(&mut a, &a_inbox);
        assert_latest_opt_out(&a, &mut b, &file);
        assert_eq!(Settings::load_from(&file).bool("oAuto"), Some(false), "an unrelated staged key still landed");
        assert_eq!(a.settings_open.as_ref().unwrap().draft.get("searchHistory"), "0");
        assert!(!a.settings_open.as_ref().unwrap().draft.dirty());
    }

    #[test]
    fn a_delayed_history_menu_choice_cannot_override_another_windows_later_choice() {
        let (resume, gate) = std::sync::mpsc::channel();
        let (mut a, _dir, file, a_inbox) = writing_window("history-slow-menu", Some(gate));
        let (mut b, b_inbox) = another_history_window(&file);
        b.saved_pick(search_ui::Saved::Keep(false));
        deliver_settings_message(&mut b, &b_inbox);

        a.saved_pick(search_ui::Saved::Keep(true));
        turn_history_on_then_off(&mut b, &b_inbox, &file);
        resume.send(()).unwrap();
        deliver_settings_message(&mut a, &a_inbox);
        assert_latest_opt_out(&a, &mut b, &file);
    }

    #[test]
    fn a_delayed_history_options_switch_cannot_override_another_windows_later_choice() {
        let (resume, gate) = std::sync::mpsc::channel();
        let (mut a, _dir, file, a_inbox) = writing_window("history-slow-options", Some(gate));
        let (mut b, b_inbox) = another_history_window(&file);
        b.switch("searchHistory", false);
        deliver_settings_message(&mut b, &b_inbox);

        a.switch("searchHistory", true);
        turn_history_on_then_off(&mut b, &b_inbox, &file);
        resume.send(()).unwrap();
        deliver_settings_message(&mut a, &a_inbox);
        assert_latest_opt_out(&a, &mut b, &file);
    }

    #[test]
    fn a_delayed_opt_out_clear_preserves_a_query_recorded_after_reenable() {
        let (mut a, _dir, file, a_inbox) = writing_window("delayed-opt-out", None);
        let resume = pause_after_history_opt_out(&mut a, &file);
        assert_eq!(Settings::load_from(&file).bool("searchHistory"), Some(false));

        let mut b = next();
        b.saves = true;
        b.writer = Some(writer_over(&file, None));
        let path = file.with_file_name("searches.txt");
        b.history_store = search_ui::HistoryStore::Disk(path.clone());
        let (post, b_inbox) = std::sync::mpsc::channel();
        b.post = Some(Poster::Test(post));
        b.set_keep_history(true);
        deliver_settings_message(&mut b, &b_inbox);
        type_in(&mut b, "query after re-enable");
        let l = b.page.lay(WINDOW.w, WINDOW.h);
        b.search_key(KeyName::Enter, Mods::default(), false, &l);
        let before = std::fs::read(&path).unwrap();

        resume.send(()).unwrap();
        deliver_settings_message(&mut a, &a_inbox);
        assert_eq!(a.writer.as_ref().unwrap().flush(SETTINGS_FLUSH), Ok(()));
        assert_eq!(Settings::load_from(&file).bool("searchHistory"), Some(true));
        let history = search_query::history_load_at(&path);
        assert_eq!(history.recent.first().map(String::as_str), Some("query after re-enable"));
        assert_eq!(history.pinned, ["pinned one"]);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(a.page.settings.bool("searchHistory"), Some(true), "the clear reported the preference it observed");

        a.page.settings.remember("searchHistory", "0");
        a.fire_search(Instant::now(), Hover::Recent, &l);
        let (_, menu) = a.page.ui.menu.as_ref().unwrap();
        let keep = menu.items.iter().find(|item| matches!(item.id, search_ui::Pop::Saved(search_ui::Saved::Keep(_)))).unwrap();
        assert!(keep.checked, "opening the menu read B's stored preference");
    }

    #[test]
    fn an_open_history_menu_keeps_the_value_the_user_chose() {
        for keep_on in [false, true] {
            let (mut a, _dir, file, inbox) = writing_window("menu-history-value", None);
            let mut ini = Settings::load_from(&file);
            ini.set_bool("searchHistory", keep_on);
            ini.save_unstamped_to(&file).unwrap();
            let l = a.page.lay(WINDOW.w, WINDOW.h);
            a.fire_search(Instant::now(), Hover::Recent, &l);
            let (_, menu) = a.page.ui.menu.as_ref().unwrap();
            let item = menu.items.iter().find(|item| matches!(item.id, search_ui::Pop::Saved(search_ui::Saved::Keep(_)))).unwrap();
            assert_eq!(item.checked, keep_on);
            let search_ui::Pop::Saved(action) = item.id.clone() else { panic!("history item") };

            let mut b = next();
            b.saves = true;
            b.writer = Some(writer_over(&file, None));
            b.history_store = search_ui::HistoryStore::Disk(file.with_file_name("searches.txt"));
            b.set_keep_history(!keep_on);
            assert_eq!(b.writer.as_ref().unwrap().flush(SETTINGS_FLUSH), Ok(()));
            assert_eq!(Settings::load_from(&file).bool("searchHistory"), Some(!keep_on));

            a.saved_pick(action);
            deliver_settings_message(&mut a, &inbox);
            assert_eq!(Settings::load_from(&file).bool("searchHistory"), Some(!keep_on));
        }
    }

    #[test]
    fn a_superseded_opt_out_does_not_read_unavailable_history() {
        let (mut a, _dir, file, inbox) = writing_window("skip-unavailable-history", None);
        let path = file.with_file_name("searches.txt");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        let resume = pause_after_history_opt_out(&mut a, &file);
        let mut b = next();
        b.saves = true;
        b.writer = Some(writer_over(&file, None));
        b.history_store = search_ui::HistoryStore::Disk(path.clone());
        b.set_keep_history(true);
        assert_eq!(b.writer.as_ref().unwrap().flush(SETTINGS_FLUSH), Ok(()));

        resume.send(()).unwrap();
        deliver_settings_message(&mut a, &inbox);
        assert_eq!(a.writer.as_ref().unwrap().flush(SETTINGS_FLUSH), Ok(()));
        assert!(a.page.said.is_none(), "{:?}", a.page.said);
        assert!(path.is_dir());
    }

    #[test]
    fn presented_recovers_history_once_after_a_successful_visible_frame() {
        let (resume, gate) = std::sync::mpsc::channel();
        let (mut n, _dir, file, inbox) = writing_window("startup-recovery", Some(gate));
        let path = file.with_file_name("searches.txt");
        let mut settings = Settings::load_from(&file);
        settings.set_bool("searchHistory", false);
        settings.save_unstamped_to(&file).unwrap();
        n.page.settings = Settings::load_from(&file);
        n.time = false;

        let present = |n: &mut Next, ok, on_screen| {
            n.presented(FramePresentation { ok, on_screen, at: Instant::now() }, || (fixture_inventory(&[]), None), |_, _| {
                panic!("startup recovery is independent of first-paint timing");
            });
        };
        present(&mut n, false, true);
        present(&mut n, true, false);
        assert!(!n.drives_asked);
        assert_eq!(n.writer.as_ref().unwrap().flush(SETTINGS_FLUSH), Ok(()));
        assert_eq!(search_query::history_load_at(&path).recent, ["r1", "r2"]);
        n.writer.as_ref().unwrap().set("oAuto", "0".into());
        present(&mut n, true, true);
        assert!(n.drives_asked);
        present(&mut n, true, true);
        assert_eq!(search_query::history_load_at(&path).recent, ["r1", "r2"], "the first frame did not wait for the writer");
        resume.send(()).unwrap();
        assert_eq!(n.writer.as_ref().unwrap().flush(SETTINGS_FLUSH), Ok(()));
        let history = search_query::history_load_at(&path);
        assert!(history.recent.is_empty(), "startup cleared recents before UI delivery");
        assert_eq!(history.pinned, ["pinned one"]);
        for _ in 0..2 {
            let message = inbox.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(n.dispatch_search_message(&WINDOW, message, |_| {}).is_none());
        }
        assert!(n.page.said.is_none());
        assert!(inbox.try_recv().is_err(), "later frames do not enqueue another recovery");

        let blocked = path.with_file_name("blocked-history");
        std::fs::create_dir(&blocked).unwrap();
        n.history_store = search_ui::HistoryStore::Disk(blocked);
        n.drives_asked = false;
        present(&mut n, true, true);
        for _ in 0..2 {
            let message = inbox.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(n.dispatch_search_message(&WINDOW, message, |_| {}).is_none());
        }
        assert!(n.page.said.as_deref().is_some_and(|why| why.contains("recent searches")));
    }

    #[test]
    fn a_second_save_rewrites_timed_out_keys_even_at_the_original_value() {
        let (mut n, _dir, file, inbox) = writing_window("retry-save", None);
        let mut initial = Settings::load_from(&file);
        initial.set_bool("searchHistory", false);
        initial.set("scanExclude", r"D:\Old");
        initial.save_unstamped_to(&file).unwrap();
        let (resume, gate) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(30), Some(gate));
        sp.draft.set("searchHistory", "1");
        sp.draft.set("scanExclude", r"D:\Old;D:\First");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        assert!(sp.note().is_some_and(|(why, bad)| bad && why.starts_with(SAVE_WAIT_TIMEOUT)));

        sp.draft.set("searchHistory", "0");
        sp.draft.set("scanExclude", r"D:\Old");
        let close_before_retry = sp.ask_close();
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        let retry_waited = sp.note().is_some_and(|(why, bad)| bad && why.starts_with(SAVE_WAIT_TIMEOUT));
        let close_while_waiting = sp.ask_close();
        n.settings_open = Some(sp);

        let other = writer_over(&file, None);
        other.set("scanExclude", r"D:\Old;D:\Other".into());
        assert_eq!(other.flush(SETTINGS_FLUSH), Ok(()));
        resume.send(()).unwrap();
        assert_eq!(n.writer.as_ref().unwrap().flush(SETTINGS_CLOSE_WAIT), Ok(()));
        let disk = Settings::load_from(&file);
        assert_eq!(disk.bool("searchHistory"), Some(false));
        assert_eq!(disk.get("scanExclude"), Some(r"D:\Old;D:\Other"), "the retry undoes its own first edit and preserves the other writer's addition");
        assert_eq!(close_before_retry, settings_page::Outcome::Redraw);
        assert_eq!(close_while_waiting, settings_page::Outcome::Redraw);
        assert!(retry_waited);
        for _ in 0..4 {
            deliver_settings_message(&mut n, &inbox);
        }
        let close = n.settings_open.as_mut().unwrap().ask_close();
        n.route_settings_outcome(&WINDOW, close, |n, out| {
            assert_eq!(out, settings_page::Outcome::Quit);
            assert_eq!(n.finish_quit(SETTINGS_FLUSH), None);
        });
    }

    // Other tests read the global formatter while painting. Run these writer checks alone.
    fn run_formatter_test_in_child(test: &str) -> bool {
        const CHILD: &str = "SPRAWL_FORMAT_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            return false;
        }
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test])
            .env(CHILD, "1")
            .output().unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(result.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}", String::from_utf8_lossy(&result.stderr));
        true
    }

    #[test]
    fn a_late_save_cannot_undo_an_options_units_choice() {
        if run_formatter_test_in_child("tests::a_late_save_cannot_undo_an_options_units_choice") {
            return;
        }
        let (mut n, _dir, file, inbox) = writing_window("late-save-options-units", None);
        let (resume, gate) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(30), Some(gate));
        sp.draft.set("units", "2");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        assert!(sp.note().is_some_and(|(why, _)| why.starts_with(SAVE_WAIT_TIMEOUT)));

        n.choose_units("uGB");
        resume.send(()).unwrap();
        deliver_settings_message(&mut n, &inbox);
        assert_eq!(n.writer.as_ref().unwrap().flush(SETTINGS_FLUSH), Ok(()));
        assert_eq!(Settings::load_from(&file).get("units"), Some("uGB"));
        assert_eq!(n.page.settings.get("units"), Some("uGB"));
        assert_eq!(listing::units(), 4);
    }

    thread_local! {
        /// What the fake clipboard holds and what the fake colour dialog was asked and answers.
        static CLIPBOARD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
        static DIALOG_ASKED: std::cell::RefCell<Vec<(isize, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
        static DIALOG_GIVES: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    }

    /// The Theme page's clipboard and colour dialog, never the system's.
    fn fake_theme_io() -> settings_host::ThemeIo {
        settings_host::ThemeIo {
            copy: |t| { CLIPBOARD.with(|c| *c.borrow_mut() = Some(t.to_string())); true },
            paste: || CLIPBOARD.with(|c| c.borrow().clone()),
            colour: |owner, from| { DIALOG_ASKED.with(|a| a.borrow_mut().push((owner, from))); DIALOG_GIVES.with(|g| g.get()) },
        }
    }

    #[test]
    fn settings_copies_the_claude_code_command_and_reports_clipboard_failure() {
        let (mut n, _dir, file, _inbox) = writing_window("mcp-copy", None);
        n.theme_io = fake_theme_io();
        n.settings_open = Some(settings_over(&mut n, &file));
        assert_eq!(n.theme_io_effect(settings_page::Outcome::CopyMcpSetup, 0), settings_page::Outcome::Redraw);
        assert_eq!(CLIPBOARD.with(|c| c.borrow().clone()), Some(mcp_setup::setup_command()));
        assert_eq!(n.settings_open.as_ref().unwrap().note(), Some(("Copied the Claude Code setup command.", false)));
        n.theme_io.copy = |_| false;
        assert_eq!(n.theme_io_effect(settings_page::Outcome::CopyMcpSetup, 0), settings_page::Outcome::Redraw);
        assert_eq!(n.settings_open.as_ref().unwrap().note(), Some(("Couldn't put the setup command on the clipboard.", true)));
    }

    #[test]
    fn the_theme_buttons_reach_the_clipboard_and_the_colour_dialog_only_through_the_seam() {
        let (mut n, _dir, file, _inbox) = writing_window("theme-io", None);
        n.theme_io = fake_theme_io();
        n.settings_open = Some(settings_over(&mut n, &file));
        // Copy theme: the page's line is on the clipboard and the bar says so
        let line = n.settings_open.as_ref().unwrap().draft.theme_line();
        assert_eq!(n.theme_io_effect(settings_page::Outcome::CopyTheme(line.clone()), 7), settings_page::Outcome::Redraw);
        assert_eq!(CLIPBOARD.with(|c| c.borrow().clone()), Some(line));
        assert_eq!(n.settings_open.as_ref().unwrap().note(), Some((sprawl_shell::theme_options::NOTE_COPIED, false)));
        // Paste theme: what the clipboard holds, taken as a theme
        CLIPBOARD.with(|c| *c.borrow_mut() = Some("accent=violet;surfaces=slate;mode=dark".into()));
        assert_eq!(n.theme_io_effect(settings_page::Outcome::PasteTheme, 7), settings_page::Outcome::Mode(2));
        let draft = &n.settings_open.as_ref().unwrap().draft;
        assert_eq!((draft.picks().name("accent"), draft.picks().name("surfaces"), draft.get(settings_data::MODE_KEY)), ("violet", "slate", "2"));
        // text that is no theme changes nothing
        CLIPBOARD.with(|c| *c.borrow_mut() = Some("not a theme".into()));
        assert_eq!(n.theme_io_effect(settings_page::Outcome::PasteTheme, 7), settings_page::Outcome::Redraw);
        assert_eq!(n.settings_open.as_ref().unwrap().draft.picks().name("accent"), "violet");
        // the colour dialog: asked with the window and the colour it starts at; cancelled, nothing changes
        DIALOG_GIVES.with(|g| g.set(None));
        assert_eq!(n.theme_io_effect(settings_page::Outcome::PickColour(0x0078D4), 9), settings_page::Outcome::Redraw);
        assert_eq!(n.settings_open.as_ref().unwrap().draft.picks().name("accent"), "violet");
        DIALOG_GIVES.with(|g| g.set(Some(0x12AB9F)));
        assert_eq!(n.theme_io_effect(settings_page::Outcome::PickColour(0x0078D4), 9), settings_page::Outcome::Redraw);
        assert_eq!(n.settings_open.as_ref().unwrap().draft.picks().name("accent"), "#12ab9f");
        assert_eq!(DIALOG_ASKED.with(|a| a.borrow().clone()), [(9, 0x0078D4), (9, 0x0078D4)]);
        // none of it reached the user's settings: the draft holds it until Save
        assert!(!std::fs::read_to_string(&file).unwrap().contains("look."));
    }

    /// A theme picked in Settings shows on the whole window at once, Cancel takes it back, and a
    /// Save keeps it in the window's own copy of the settings.
    #[test]
    fn a_theme_pick_shows_on_the_window_cancel_takes_it_back_and_save_keeps_it() {
        let (mut n, _dir, file, _inbox) = writing_window("theme-live", None);
        let own = n.page.pal;
        let mut sp = settings_over(&mut n, &file);
        sp.draft.pick_look("surfaces", 3);
        sp.draft.set_accent_colour(0x12AB9F);
        n.settings_open = Some(sp);
        n.page.set_looks(n.settings_open.as_ref().unwrap().draft.picks().clone());
        assert_eq!(n.page.pal.page, mdshared_ui::gfx::rgb(0x000000));
        assert_ne!(n.page.pal.accent, own.accent);
        // Cancel: the saved look is back
        n.page.set_looks(sprawl_shell::theme_options::Picks::from_settings(|k| n.page.settings.get(k)));
        assert_eq!(n.page.pal, own);
        // Save: the window's copy holds the keys and its palette is made from them
        let sp = n.settings_open.as_mut().unwrap();
        let out = sp.save();
        assert_eq!(out, settings_page::Outcome::Saved(vec!["look"]));
        n.route_settings_outcome(&WINDOW, out, |n, effect| {
            assert_eq!(effect, settings_page::Outcome::Mode(0));
            assert_eq!(n.page.settings.get("look.surfaces"), Some("black"));
            assert_eq!(n.page.settings.get("look.accent"), Some("#12ab9f"));
            assert_eq!(n.page.looks.name("surfaces"), "black");
            assert_eq!(n.page.pal.page, mdshared_ui::gfx::rgb(0x000000));
        });
    }

    #[test]
    fn a_reopened_theme_draft_follows_a_late_save_until_the_user_edits_that_theme() {
        for edited in [false, true] {
            let (mut n, _dir, file, inbox) = writing_window("theme-reopened", None);
            let (resume, gate) = std::sync::mpsc::channel();
            let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(30), Some(gate));
            sp.draft.set(settings_data::MODE_KEY, "1");
            assert_eq!(sp.save(), settings_page::Outcome::Redraw);
            assert!(sp.note().is_some_and(|(why, _)| why.starts_with(SAVE_WAIT_TIMEOUT)));
            let out = sp.cancel();
            n.settings_open = Some(sp);
            n.route_settings_outcome(&WINDOW, out, |n, out| {
                assert_eq!(out, settings_page::Outcome::Closed);
                n.settings_open = None;
            });

            let show_mode = |n: &mut Next, mode| {
                n.mode = mode;
                n.page.set_theme(mode == 2, false);
            };
            let mut reopened = settings_over(&mut n, &file);
            assert_eq!(reopened.draft.index(settings_data::MODE_KEY), 0);
            assert!(!reopened.draft.dirty());
            if edited {
                reopened.draft.set(settings_data::MODE_KEY, "2");
                n.route_settings_outcome(&WINDOW, settings_page::Outcome::Mode(2), |n, out| {
                    assert_eq!(out, settings_page::Outcome::Mode(2));
                    show_mode(n, 2);
                });
            }
            n.settings_open = Some(reopened);

            resume.send(()).unwrap();
            let done = inbox.recv_timeout(Duration::from_secs(5)).expect("late Save finished");
            assert!(n.search_message(&WINDOW, done, show_mode).is_none());
            assert_eq!(Settings::load_from(&file).get(settings_data::MODE_KEY), Some("1"));
            let expected_mode = if edited { 2 } else { 1 };
            assert_eq!((n.mode, n.page.dark), (expected_mode, edited), "visible mode of the reopened page");
            let draft = &mut n.settings_open.as_mut().unwrap().draft;
            assert_eq!(draft.index(settings_data::MODE_KEY), expected_mode);
            assert_eq!(draft.dirty(), edited);
            draft.set(settings_data::MODE_KEY, "1");
            assert!(!draft.dirty(), "Light is the reopened draft's baseline");
        }
    }

    #[test]
    fn a_late_theme_save_updates_the_baseline_but_keeps_the_new_preview() {
        let (mut n, _dir, file, inbox) = writing_window("late-theme-preview", None);
        let (resume, gate) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(30), Some(gate));
        sp.draft.set(settings_data::MODE_KEY, "1");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        assert!(sp.note().is_some_and(|(why, _)| why.starts_with(SAVE_WAIT_TIMEOUT)));
        sp.draft.set(settings_data::MODE_KEY, "2");
        n.settings_open = Some(sp);
        let show_mode = |n: &mut Next, mode| {
            n.mode = mode;
            n.page.set_theme(mode == 2, false);
        };
        n.route_settings_outcome(&WINDOW, settings_page::Outcome::Mode(2), |n, out| {
            let settings_page::Outcome::Mode(mode) = out else { panic!("theme preview") };
            show_mode(n, mode);
        });
        assert_eq!((n.mode, n.page.dark), (2, true));

        resume.send(()).unwrap();
        let done = inbox.recv_timeout(Duration::from_secs(5)).expect("late Save finished");
        assert!(n.search_message(&WINDOW, done, show_mode).is_none());
        assert_eq!(Settings::load_from(&file).get(settings_data::MODE_KEY), Some("1"));
        assert_eq!(n.page.settings.get(settings_data::MODE_KEY), Some("1"));
        assert_eq!((n.mode, n.page.dark), (2, true), "the Dark preview stayed visible");
        let draft = &mut n.settings_open.as_mut().unwrap().draft;
        assert_eq!(draft.index(settings_data::MODE_KEY), 2);
        assert!(draft.dirty());
        draft.set(settings_data::MODE_KEY, "1");
        assert!(!draft.dirty(), "Light is the saved baseline");
    }

    #[test]
    fn a_late_save_of_an_unrelated_key_keeps_the_open_theme_preview() {
        let (mut n, _dir, file, inbox) = writing_window("late-save-theme", None);
        let (resume, gate) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(30), Some(gate));
        sp.draft.set("oAuto", "0");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        assert!(sp.note().is_some_and(|(why, _)| why.starts_with(SAVE_WAIT_TIMEOUT)));
        sp.draft.set(settings_data::MODE_KEY, "2");
        n.settings_open = Some(sp);
        let show_mode = |n: &mut Next, mode| {
            n.mode = mode;
            n.page.set_theme(mode == 2, false);
        };
        n.route_settings_outcome(&WINDOW, settings_page::Outcome::Mode(2), |n, out| {
            let settings_page::Outcome::Mode(mode) = out else { panic!("theme preview") };
            show_mode(n, mode);
        });

        resume.send(()).unwrap();
        let done = inbox.recv_timeout(Duration::from_secs(5)).expect("late Save finished");
        assert!(n.search_message(&WINDOW, done, show_mode).is_none());
        assert_eq!(n.page.settings.bool("oAuto"), Some(false), "the saved key still applies");
        assert_eq!(n.mode, 2);
        assert!(n.page.dark);
        let sp = n.settings_open.as_ref().unwrap();
        assert_eq!(sp.draft.index(settings_data::MODE_KEY), 2);
        assert!(sp.draft.dirty());
    }

    #[test]
    fn a_late_save_updates_window_units_and_a_newer_save_wins() {
        if run_formatter_test_in_child("tests::a_late_save_updates_window_units_and_a_newer_save_wins") {
            return;
        }
        let (mut n, _dir, file, inbox) = writing_window("late-window-units", None);
        let (resume, gate) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(30), Some(gate));
        sp.draft.set("decimal", "1");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        n.settings_open = Some(sp);
        resume.send(()).unwrap();

        sprawl_shell::format::DECIMAL.store(false, Ordering::Relaxed);
        deliver_settings_message(&mut n, &inbox);
        assert_eq!(n.page.settings.bool("decimal"), Some(true));
        assert_eq!(sprawl_shell::format::size(1000), "1.0 KB");

        let (resume, gate) = std::sync::mpsc::channel();
        let mut older = settings_over_within(&mut n, &file, Duration::from_millis(30), Some(gate));
        older.draft.set("oAuto", "0");
        assert_eq!(older.save(), settings_page::Outcome::Redraw);
        resume.send(()).unwrap();
        let old_done = inbox.recv_timeout(Duration::from_secs(5)).expect("older Save finished");
        assert!(matches!(old_done, Msg::SettingsSavedLate(..)));

        let mut latest = settings_over(&mut n, &file);
        latest.draft.set("oAuto", "1");
        let out = latest.save();
        n.settings_open = Some(latest);
        n.route_settings_outcome(&WINDOW, out, |_, effect| assert_eq!(effect, settings_page::Outcome::Mode(0)));
        assert!(n.search_message(&WINDOW, old_done, |_, _| {}).is_none());
        assert_eq!(n.page.settings.bool("oAuto"), Some(true), "the older message cannot undo a newer Save");
    }

    #[test]
    fn a_late_save_rebases_the_open_draft_and_preserves_edits_since_submission() {
        let (mut n, _dir, file, inbox) = writing_window("late-save-draft", None);
        let (resume, wait) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(100), Some(wait));
        sp.draft.set("searchHistory", "0");
        assert_eq!(sp.save(), settings_page::Outcome::Redraw);
        assert!(sp.note().is_some_and(|(why, bad)| bad && why.contains("took longer")));
        sp.draft.set("oAuto", "0");
        n.settings_open = Some(sp);

        resume.send(()).unwrap();
        deliver_settings_message(&mut n, &inbox);
        deliver_settings_message(&mut n, &inbox);
        assert_eq!(Settings::load_from(&file).bool("searchHistory"), Some(false));

        let ini = file.clone();
        let writer = n.draft_writer_with(move |s| s.save_unstamped_to(&ini), SETTINGS_FLUSH);
        let sp = n.settings_open.as_mut().unwrap();
        sp.draft.writer = writer;
        assert_eq!(sp.draft.get("oAuto"), "0", "edits after submission survived");
        sp.draft.set("searchHistory", "1");
        let out = sp.save();
        assert!(matches!(out, settings_page::Outcome::Saved(ref keys) if keys.contains(&"searchHistory") && keys.contains(&"oAuto")), "{out:?}: {:?}", sp.note());
        n.route_settings_outcome(&WINDOW, out, |_, effect| assert_eq!(effect, settings_page::Outcome::Mode(0)));
        let disk = Settings::load_from(&file);
        assert_eq!(disk.bool("searchHistory"), Some(true));
        assert_eq!(disk.bool("oAuto"), Some(false));
    }

    #[test]
    fn history_off_clears_disk_from_another_window_and_blocks_its_next_note() {
        let (mut a, _dir, file, inbox) = writing_window("history-opt-out-two", None);
        let path = file.with_file_name("searches.txt");
        a.page.ui.history = Some(search_query::History::default());
        let mut b = next();
        b.history_store = search_ui::HistoryStore::Disk(path.clone());
        let l = b.page.lay(WINDOW.w, WINDOW.h);
        type_in(&mut b, "from the other window");
        b.search_key(KeyName::Enter, Mods::default(), false, &l);
        assert_eq!(search_query::history_load_at(&path).recent.first().unwrap(), "from the other window");

        a.saved_pick(search_ui::Saved::Keep(false));
        let landed = inbox.recv_timeout(Duration::from_secs(5)).expect("history write completed");
        assert!(search_query::history_load_at(&path).recent.is_empty(), "the writer cleared disk before UI delivery");
        assert!(a.search_message(&WINDOW, landed, |_, _| {}).is_none());
        assert_eq!(a.history().pinned, ["pinned one"]);
        assert_eq!(b.history().recent.first().unwrap(), "from the other window");

        type_in(&mut b, "after opt-out");
        b.search_key(KeyName::Enter, Mods::default(), false, &l);
        assert!(search_query::history_load_at(&path).recent.is_empty());
        assert!(b.history().recent.is_empty());
    }

    #[test]
    fn saving_an_unrelated_setting_from_an_older_draft_does_not_turn_history_back_on() {
        let (mut n, _dir, file, inbox) = writing_window("history-old-draft", None);
        let mut sp = settings_over(&mut n, &file);
        assert!(sprawl_shell::search_logic::search_keeps_history(&sp.draft.settings));

        n.saved_pick(search_ui::Saved::Keep(false));
        deliver_settings_message(&mut n, &inbox);
        sp.draft.set("oHeader", "0");
        let out = sp.save();
        n.settings_open = Some(sp);
        n.route_settings_outcome(&WINDOW, out, |_, effect| assert_eq!(effect, settings_page::Outcome::Mode(0)));

        assert!(inbox.try_recv().is_err(), "an unrelated Save sent a history completion");
        assert_eq!(n.page.settings.get("searchHistory"), Some("0"));
        assert_eq!(Settings::load_from(&file).get("searchHistory"), Some("0"));
        assert!(!n.page.show_header);
    }

    #[test]
    fn closing_during_the_menu_opt_out_flushes_the_clear_and_reports_a_clear_failure() {
        for broken in [false, true] {
            let (open, gate) = std::sync::mpsc::channel();
            let (mut n, _dir, file, inbox) = writing_window("history-close-in-flight", Some(gate));
            let history = if broken {
                let bad = file.with_file_name("blocked-history");
                std::fs::create_dir(&bad).unwrap();
                n.history_store = search_ui::HistoryStore::Disk(bad.clone());
                bad
            } else {
                file.with_file_name("searches.txt")
            };
            n.saved_pick(search_ui::Saved::Keep(false));
            assert_ne!(Settings::load_from(&file).get("searchHistory"), Some("0"));
            n.route_settings_outcome(&WINDOW, settings_page::Outcome::Quit, |n, effect| {
                assert_eq!(effect, settings_page::Outcome::Quit);
                open.send(()).unwrap();
                let note = n.finish_quit(SETTINGS_FLUSH);
                if broken {
                    assert!(note.is_some_and(|why| why.contains("recent searches")));
                } else {
                    assert_eq!(note, None);
                    let disk = search_query::history_load_at(&history);
                    assert!(disk.recent.is_empty());
                    assert_eq!(disk.pinned, ["pinned one"]);
                }
            });
            assert_eq!(Settings::load_from(&file).get("searchHistory"), Some("0"));
            assert!(matches!(inbox.try_recv(), Ok(Msg::HistoryLanded(_))), "completion was still queued when closing");
        }
    }

    #[test]
    fn a_late_save_failure_reaches_settings_and_the_close_note() {
        let (mut n, _dir, file, inbox) = writing_window("late-save-failure", None);
        let (open, gate) = std::sync::mpsc::channel();
        let mut sp = settings_over_within(&mut n, &file, Duration::from_millis(30), Some(gate));
        sp.draft.set("oHeader", "0");
        let out = sp.save();
        assert!(sp.note().is_some_and(|(why, _)| why.contains("took longer")));
        n.settings_open = Some(sp);
        n.route_settings_outcome(&WINDOW, out, |_, effect| assert_eq!(effect, settings_page::Outcome::Redraw));
        std::fs::write(&file, "malformed settings").unwrap();
        open.send(()).unwrap();

        deliver_settings_message(&mut n, &inbox);
        let sp = n.settings_open.as_ref().unwrap();
        assert!(sp.note().is_some_and(|(why, bad)| bad && why.contains("malformed line")));
        assert!(sp.draft.dirty());
        assert!(n.finish_quit(SETTINGS_FLUSH).is_some_and(|why| why.contains("malformed line")));
    }

    /// Two windows over one history file: each change is made to the file as it is then, so one
    /// window's clear and the other's pin both stay; a history that cannot be kept is said.
    #[test]
    fn each_windows_history_change_is_made_to_the_file_as_it_is_and_a_failure_is_said() {
        let dir = temp("history-two");
        let path = dir.path().join("Sprawl").join("searches.txt");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        let window = || {
            let mut n = next();
            n.history_store = search_ui::HistoryStore::Disk(path.clone());
            n
        };
        let (mut a, mut b) = (window(), window());
        a.page.field.field_mut().set_text("old one");
        a.read_box();
        a.note_search();
        a.saved_pick(search_ui::Saved::Pin("kept pin".into()));
        // B reads the file now, and keeps that copy
        assert_eq!(b.history().recent, ["old one"]);
        // A clears the recent searches; B, from its older copy, pins another: both stay
        a.saved_pick(search_ui::Saved::Clear);
        b.saved_pick(search_ui::Saved::Pin("b's pin".into()));
        let file = search_query::history_load_at(&path);
        assert!(file.recent.is_empty(), "A's clear stays: {file:?}");
        assert_eq!(file.pinned, ["kept pin", "b's pin"]);
        assert_eq!(*b.history(), file, "B's copy is what was kept");
        // a history whose file cannot be read (a folder in its place): said, and the copy kept
        let mut c = next();
        c.history_store = search_ui::HistoryStore::Disk(dir.path().to_path_buf());
        c.saved_pick(search_ui::Saved::Pin("x".into()));
        assert!(c.page.said.as_deref().is_some_and(|s| s.contains("recent searches")), "{:?}", c.page.said);
        assert!(c.history().pinned.is_empty());
    }

    #[test]
    fn history_goes_through_a_store_that_is_memory_in_a_run_that_writes_nothing() {
        let mut n = next();
        assert!(matches!(n.history_store, search_ui::HistoryStore::Memory(_)), "a test never writes the user's history");
        let window = Next::new(Page::new(true, false, &Settings::default(), false), None, Vec::new(), false, None, Marks::default());
        assert!(matches!(window.history_store, search_ui::HistoryStore::Disk(_)));
        n.saved_pick(search_ui::Saved::Pin("p".into()));
        n.page.field.field_mut().set_text("x");
        n.read_box();
        n.note_search();
        n.saved_pick(search_ui::Saved::Clear);
        let search_ui::HistoryStore::Memory(log) = &n.history_store else { unreachable!() };
        assert_eq!(log.len(), 3, "every change was kept, in memory");
        assert_eq!(log[1].recent, ["x"]);
        assert!(log[2].recent.is_empty() && log[2].pinned == ["p"]);
    }

    fn disk_stamp(serial: u32) -> drives::VolumeStamp {
        drives::VolumeStamp { root: r"D:\".into(), identity: Some((serial, "fixture".into())), network: None }
    }

    fn stamped_search() -> Next {
        let (mut n, answers) = dispatching();
        let mut place = find::of_scan(Arc::new(fixture_tree(r"D:\Work", "report.pdf")));
        place.volume = Some(disk_stamp(1));
        n.page.places.push(Arc::new(place));
        n.set_box("ext:pdf", 7);
        assert!(answer(&mut n, &answers));
        n.page.cursor = Some(0);
        n
    }

    #[test]
    fn on_scan_search_navigation_reveals_the_primary_row_and_expands_its_ancestors() {
        let (mut n, answers) = dispatching();
        let tree = fixture();
        let (cache, _) = with_views(&mut n, &tree, true);
        n.page.places.push(Arc::new(find::of_scan(tree)));
        n.set_box("ext:bin", 7);
        assert!(answer(&mut n, &answers));
        let i = n.page.hits.rows.iter().position(|&row| n.page.search_node(row) == Some(4)).unwrap();
        let target = n.search_menu(i, false, false).unwrap();
        let SearchMenu::Rows(target) = target else { panic!("row menu") };
        let menu = RowMenu::new(target.clone(), 0.0, 0.0, page::menu_look(), false, true);
        assert!(menu.menu.items.iter().any(|row| row.id == RowCmd::InTree && row.enabled));
        assert_eq!(n.resolve_row(RowCmd::InTree, target), RowRun::RevealTree(4));
        let layout = n.page.lay(WINDOW.w, WINDOW.h);
        assert_eq!(n.search_key(KeyName::Enter, Mods { ctrl: true, ..Mods::default() }, false, &layout), KeyAct::Reveal);
        let RowRun::RevealTree(node) = n.resolve_search_reveal() else { panic!("Tree View reveal") };
        n.map_reveal(&WINDOW, Instant::now(), node);
        assert_eq!(n.page.tab, page::TREE_TAB);
        cache.borrow_mut().run_queued();
        n.finish_tree_reveal(&WINDOW);
        assert_eq!(body(&mut n, page::TREE_TAB).primary_node(), Some(4));
        let (rows, _) = n.body_command(&WINDOW, page::TREE_TAB, ViewCmd::CopyInfo).unwrap().copy.unwrap();
        assert!(rows.contains("sub") && rows.contains("big.bin"), "{rows}");
    }

    /// Fable on PR 24: a worker's wake (`Msg::Prepared`) finishes a Tree View reveal waiting for
    /// its view, and is handed back all the same, so the bodies' background (a clean-up's end, a
    /// waiting "Stop and close") still runs on it.
    #[test]
    fn a_prepared_wake_finishes_a_waiting_reveal_and_is_handed_back() {
        let mut n = next();
        let tree = fixture();
        let (cache, _) = with_views(&mut n, &tree, true);
        n.map_reveal(&WINDOW, Instant::now(), 4);
        assert!(n.pending_tree_reveal.is_some(), "the reveal waits for Tree View's view");
        cache.borrow_mut().run_queued();
        let back = n.dispatch_search_message(&WINDOW, Msg::Prepared, |_| {});
        assert!(matches!(back, Some(Msg::Prepared)), "handed back for the bodies' background");
        assert!(n.pending_tree_reveal.is_none());
        assert_eq!(body(&mut n, page::TREE_TAB).primary_node(), Some(4), "the waiting reveal finished");
    }

    #[test]
    fn pending_tree_reveal_drops_an_index_reused_by_a_replacement_scan() {
        let mut n = next();
        let first = fixture();
        let (cache, _) = with_views(&mut n, &first, true);
        n.map_reveal(&WINDOW, Instant::now(), 4);
        assert!(n.pending_tree_reveal.is_some());

        let mut replacement = (*first).clone();
        replacement.nodes[4].name = "different.bin".into();
        n.page.tree = Some(Arc::new(replacement));
        n.page.tree_changed();
        prepare(&mut n, &cache, &[page::TREE_TAB]);
        n.finish_tree_reveal(&WINDOW);
        assert!(n.pending_tree_reveal.is_none());
        assert_ne!(body(&mut n, page::TREE_TAB).primary_node(), Some(4));
    }

    fn check_alias_orders(explore: bool) {
        use row_action::PathAliases;

        let first = Path::new(r"D:\Work\Docs.txt");
        let second = Path::new(r"D:\Work\docs.txt");
        for (case_sensitive, same_identity) in [(false, false), (true, true), (true, false)] {
            let aliases = |path: &Path| {
                let file = case_sensitive.then(|| ("fixture-volume".into(), 1, if same_identity || path == first { 10 } else { 11 }));
                let insensitive_parent = (!case_sensitive).then(|| first.parent().unwrap().to_path_buf());
                PathAliases { file, insensitive_parent }
            };
            for paths in [[first, second], [second, first]] {
                for refusal in [None, Some("recorded"), Some("effective")] {
                    let rows: Vec<_> = paths.iter().map(|&p| {
                        let serial = if refusal == Some("recorded") && p == first { 2 } else { 1 };
                        RowPath::new(p.to_path_buf(), Some(disk_stamp(serial)))
                    }).collect();
                    let checked = std::cell::RefCell::new(Vec::new());
                    let mut launched = Vec::new();
                    let resolved = |path: &Path| {
                        checked.borrow_mut().push(path.to_path_buf());
                        (refusal != Some("effective") || path != first).then(|| disk_stamp(1))
                    };
                    let metadata = |p: &Path| Some(p.extension().is_none());
                    let note = if explore {
                        explore_rows_with(&rows, |_| Some(disk_stamp(1)), metadata, |_| None::<()>, aliases, resolved,
                            |window, check| {
                                check(&window.folder)?;
                                for file in &window.files { check(file)?; }
                                launched.extend(window.files.iter().cloned());
                                Ok(true)
                            })
                    } else {
                        open_rows_with(&rows, aliases, |_| Some(disk_stamp(1)), metadata, resolved, |path| {
                            launched.push(path.to_path_buf());
                            Ok(())
                        })
                    };
                    let one_target = !case_sensitive || same_identity;
                    let expected: Vec<_> = match (one_target, refusal) {
                        (true, Some(_)) => Vec::new(),
                        (true, None) => vec![paths[0].to_path_buf()],
                        (false, Some(_)) => vec![second.to_path_buf()],
                        (false, None) => paths.iter().map(|p| p.to_path_buf()).collect(),
                    };
                    assert_eq!(launched, expected, "case_sensitive={case_sensitive}, same_identity={same_identity}, paths={paths:?}, refusal={refusal:?}");
                    let checked = checked.into_inner();
                    assert!(launched.iter().all(|path| checked.iter().any(|seen| seen.as_os_str() == path.as_os_str())));
                    if refusal.is_some() {
                        assert_eq!(note, Some(Err(ROW_DRIVE_CHANGED.into())));
                    }
                }
            }
        }
    }

    #[test]
    fn open_aliases_check_every_origin_in_both_orders_and_keep_distinct_case_names() {
        check_alias_orders(false);
    }

    #[test]
    fn explorer_aliases_check_every_origin_in_both_orders_and_keep_distinct_case_names() {
        check_alias_orders(true);
    }

    #[test]
    fn search_and_map_open_refuse_a_late_redirect_to_another_volume() {
        let mut n = stamped_search();
        let target = n.open_targets().unwrap();
        let RowRun::Open(search) = n.resolve_row(RowCmd::Open, target) else { panic!("Search Open") };

        let tree = Arc::new(fixture_tree(r"D:\Work", "report.pdf"));
        n.page.tree = Some(tree);
        n.page.tree_changed();
        n.page.scan_volumes.single = Some(disk_stamp(1));
        let target = n.map_row_target(1).unwrap();
        let RowRun::OpenOne(tile) = n.resolve_row(RowCmd::Open, target) else { panic!("tile Open") };
        let unstamped = RowPath::new(tile.named_path().into(), None);
        for rows in [search, vec![tile], vec![unstamped]] {
            let redirected = std::cell::Cell::new(false);
            let note = open_rows_with(&rows, |_| row_action::PathAliases::default(), |_| Some(disk_stamp(1)), |_| {
                redirected.set(true);
                Some(true)
            }, |_| (!redirected.get()).then(|| disk_stamp(1)), |_| panic!("a target on another volume reached Explorer"));
            assert_eq!(note, Some(Err(ROW_DRIVE_CHANGED.into())));
        }
    }

    #[test]
    fn off_scan_menu_explains_both_disabled_commands_and_saved_explorer_routes_refuse() {
        let (mut n, answers) = dispatching();
        let mut saved = find::of_scan(Arc::new(fixture_tree(r"D:\Work", "saved.pdf")));
        saved.scan = false;
        saved.saved = Some(std::time::SystemTime::now());
        n.page.places.push(Arc::new(saved));
        n.set_box("ext:pdf", 7);
        assert!(answer(&mut n, &answers));
        let Some(SearchMenu::Rows(target)) = n.search_menu(0, false, false) else { panic!("saved row menu") };

        n.open_row_menu(target.clone(), 10.0, 10.0, false);
        assert_eq!(n.page.said.as_deref(), Some("Only a result of the scan on screen is in the tree. Only a result of the scan on screen is on the treemap."));
        for action in [n.resolve_search_reveal(), n.resolve_row(RowCmd::Explore, target)] {
            let RowRun::Explore(rows) = action else { panic!("Explorer route") };
            assert_eq!(explore_rows_with(&rows, |_| panic!("unstamped"), |_| panic!("unstamped"),
                |_| None::<()>, |_| row_action::PathAliases::default(), |_| panic!("unstamped"), |_, _| panic!("unstamped")), Some(Err(ROW_VOLUME_UNRECORDED.into())));
        }
    }

    #[test]
    fn an_other_place_menu_leaves_its_footer_explanations_visible() {
        let (mut n, answers) = dispatching();
        let mut place = find::of_scan(Arc::new(fixture_tree(r"D:\Else", "other.pdf")));
        place.scan = false;
        n.page.places.push(Arc::new(place));
        n.set_box("ext:pdf", 7);
        assert!(answer(&mut n, &answers));
        let Some(SearchMenu::Rows(target)) = n.search_menu(0, false, false) else { panic!("other-place menu") };
        let view = View { w: 1000.0, h: 680.0, ..WINDOW };
        let foot = n.page.lay(view.w, view.h).foot;
        n.open_row_menu(target, 170.0, foot.y - 30.0, false);
        let mut bmp = mdshared_text::Bitmap::new(1500, 1020);
        let mut gfx = Gfx::new();
        let mut painter = Painter::new(&mut bmp, &mut gfx, 1.5);
        n.page.paint(&mut painter, &view, None);
        let menu = &n.page.row_menu.as_ref().unwrap().menu;
        assert!(menu.rect().bottom() <= foot.y, "the menu covers the footer: {:?}", menu.rect());
    }

    #[test]
    fn another_places_ctrl_enter_explores_the_focused_row_and_disables_scan_navigation() {
        let (mut n, answers) = dispatching();
        let mut other = find::of_scan(Arc::new(fixture_tree(r"D:\Work", "report.pdf")));
        other.scan = false;
        other.volume = Some(disk_stamp(1));
        let mut more = find::of_scan(Arc::new(fixture_tree(r"D:\More", "larger.pdf")));
        more.scan = false;
        more.volume = Some(disk_stamp(1));
        n.page.places.extend([Arc::new(other), Arc::new(more)]);
        n.set_box("ext:pdf", 7);
        assert!(answer(&mut n, &answers));
        n.page.toggle_all();
        let i = n.page.hits.rows.iter().position(|&row| name_of(&n, row) == "report.pdf").unwrap();
        let Some(SearchMenu::Rows(target)) = n.search_menu(i, false, false) else { panic!("row menu") };
        assert_eq!(target.picked, 2);
        let menu = RowMenu::new(target.clone(), 0.0, 0.0, page::menu_look(), false, true);
        for cmd in [RowCmd::InTree, RowCmd::MapHere] {
            assert!(menu.menu.items.iter().any(|row| row.id == cmd && !row.enabled));
            assert_eq!(n.resolve_row(cmd, target.clone()), RowRun::Nothing);
        }
        let action = n.resolve_search_reveal();
        assert_eq!(action, RowRun::Explore(vec![RowPath::new(r"D:\Work\report.pdf".into(), Some(disk_stamp(1)))]));
        refuses_swapped_row_action(action);
        n.set_box("different", 9);
        assert_eq!(n.resolve_search_reveal(), RowRun::Nothing);
    }

    #[test]
    fn search_map_toggle_lights_matches_and_map_here_uses_the_primary_result() {
        let (mut n, answers) = dispatching();
        let tree = fixture();
        with_views(&mut n, &tree, true);
        n.page.places.push(Arc::new(find::of_scan(tree)));
        n.set_box("ext:bin", 7);
        assert!(answer(&mut n, &answers));
        let Some(SearchMenu::Rows(target)) = n.search_menu(0, false, false) else { panic!("row menu") };
        let menu = RowMenu::new(target.clone(), 0.0, 0.0, page::menu_look(), false, true);
        assert!(menu.menu.items.iter().any(|row| row.id == RowCmd::MapHere && row.enabled));
        let RowRun::MapHere(node) = n.resolve_row(RowCmd::MapHere, target) else { panic!("map result") };
        assert!(n.page.map.show_here(node));
        assert_eq!(n.page.map.root, 3, "the file’s folder");
        assert_eq!(n.page.map_room(), page::MapRoom::None, "Show on Treemap preserves the Map toggle");
        let layout = n.page.lay(WINDOW.w, 700.0);
        n.fire_search(Instant::now(), Hover::MapBtn, &layout);
        assert_eq!(n.page.map_room(), page::MapRoom::Map);
        let lens = n.page.search_map_lens().unwrap();
        assert_eq!(lens[4], sprawl_shell::search_logic::LENS_MATCH);
        assert_eq!(lens[2], 0);
        assert!(n.page.lay(WINDOW.w, 700.0).rows.h > n.page.lay(WINDOW.w, 700.0).map.h);
        n.page.map.shown = false;
        assert_eq!(n.page.map_room(), page::MapRoom::Bar);
        n.fire_search(Instant::now(), Hover::MapBtn, &layout);
        assert_eq!(n.page.map_room(), page::MapRoom::None);
        assert!(n.page.search_map_lens().is_none());
    }

    #[test]
    fn search_refuses_too_many_explorer_picks_before_resolving_any_path() {
        let mut n = stamped_search();
        let mut target = n.open_targets().unwrap();
        let count = MAX_EXPLORE_PICKS + 1;
        target.search.as_mut().unwrap().rows = vec![(0, u32::MAX); count];
        assert_eq!(n.resolve_row(RowCmd::Explore, target), RowRun::Nothing);
        assert_eq!(n.page.said, Some(commands_logic::explore_picks_limit_note(count, MAX_OPEN)));
    }

    fn search_actions(n: &mut Next) -> (Vec<RowPath>, RowPath) {
        let t = n.open_targets().unwrap();
        let RowRun::Open(open) = n.resolve_row(RowCmd::Open, t) else { panic!("Open") };
        let Some(SearchMenu::Windows(t)) = n.search_menu(0, true, false) else { panic!("Shift-right-click") };
        let RowRun::Windows { path, .. } = n.resolve_row(RowCmd::Windows, t) else { panic!("Windows menu") };
        (open, path)
    }

    fn check_search_actions(open: &[RowPath], windows: &RowPath, serial: Option<u32>) {
        let probe = |_: &Path| serial.map(disk_stamp);
        let launched = std::cell::Cell::new(false);
        let said = open_rows_with(open, |_| row_action::PathAliases::default(), probe, |_| Some(false), probe, |_| { launched.set(true); Ok(()) }).unwrap();
        let shown = std::cell::Cell::new(false);
        let result = windows.show_windows_with(probe, |_, _| {
            shown.set(true);
            Ok(Shown::Closed)
        });
        if serial == Some(1) {
            assert!(launched.get() && shown.get());
            assert_eq!(result, Ok(Shown::Closed));
        } else {
            assert!(!launched.get() && !shown.get());
            assert_eq!(said, Err(ROW_DRIVE_CHANGED.into()));
            assert_eq!(result, Err(ROW_DRIVE_CHANGED.into()));
        }
    }

    fn refuses_swapped_row_action(action: RowRun) {
        let probe = |_: &Path| Some(disk_stamp(2));
        let note = match action {
            RowRun::Open(rows) => open_rows_with(&rows, |_| row_action::PathAliases::default(), probe, |_| panic!("stale metadata"), |_| panic!("stale target"), |_| panic!("stale Open")).and_then(Result::err),
            RowRun::OpenOne(row) => open_rows_with(&[row], |_| row_action::PathAliases::default(), probe, |_| panic!("stale metadata"), |_| panic!("stale target"), |_| panic!("stale Open One")).and_then(Result::err),
            RowRun::Explore(rows) => explore_rows_with(&rows, probe, |_| panic!("stale metadata"),
                |_| None::<()>, |_| row_action::PathAliases::default(), |_| panic!("stale resolution"), |_, _| panic!("stale reveal")).and_then(Result::err),
            RowRun::CommandPrompt(row) => command_prompt_with(&row, probe, |_| panic!("stale folder"), |_| panic!("stale prompt")).err(),
            RowRun::ScanHere(row) => row.scan_folder_with(probe, |_| panic!("stale scan folder")).err(),
            RowRun::Windows { path, .. } => path.show_windows_with(probe, |_, _| panic!("stale shell menu")).err(),
            other => panic!("expected a row action, got {other:?}"),
        };
        assert_eq!(note.as_deref(), Some(ROW_DRIVE_CHANGED));
    }

    #[test]
    fn all_search_row_menu_routes_refuse_a_swapped_drive() {
        let mut n = stamped_search();
        for cmd in [RowCmd::Open, RowCmd::Explore, RowCmd::CommandPrompt, RowCmd::ScanHere, RowCmd::Windows] {
            let Some(SearchMenu::Rows(target)) = n.search_menu(0, false, false) else { panic!("row menu") };
            refuses_swapped_row_action(n.resolve_row(cmd, target));
        }
        let target = n.open_targets().unwrap();
        refuses_swapped_row_action(n.resolve_row(RowCmd::Open, target));
        let Some(SearchMenu::Windows(target)) = n.search_menu(0, true, false) else { panic!("shift menu") };
        refuses_swapped_row_action(n.resolve_row(RowCmd::Windows, target));
        let target = n.open_targets().unwrap();
        assert_eq!(n.resolve_row(RowCmd::CopyPath, target), RowRun::Copy(vec![PathBuf::from(r"D:\Work\report.pdf")]));
    }

    #[test]
    fn view_rows_and_file_menu_shortcuts_refuse_a_swapped_drive() {
        let mut n = stamped_search();
        for on_search in [true, false] {
            if !on_search {
                n.page.tab = page::TREE_TAB;
                n.page.scan_volumes.single = Some(disk_stamp(1));
                n.page.slots[page::TREE_TAB] = tabs::Slot::built(OnRow(Some(r"D:\Work\report.pdf".into())));
                for cmd in [RowCmd::Open, RowCmd::Explore, RowCmd::CommandPrompt, RowCmd::Windows] {
                    let target = n.view_target(Surface::Tree, vec![r"D:\Work\report.pdf".into()], 1, true);
                    refuses_swapped_row_action(n.resolve_row(cmd, target));
                }
            }
            if !on_search {
                refuses_swapped_row_action(n.view_windows_action(PathBuf::from(r"D:\Work\report.pdf"), true, 1));
            }
            for (cmd, key) in [(Cmd::Explore, 'e'), (Cmd::CommandPrompt, 'p')] {
                refuses_swapped_row_action(n.resolve_file_row(cmd));
                let event = self::key(KeyName::Char(key), true, false);
                let (shortcut, _) = n.shortcut(&event).unwrap();
                assert_eq!(shortcut, cmd);
                refuses_swapped_row_action(n.resolve_file_row(shortcut));
            }
        }
    }

    #[test]
    fn scan_this_folder_checks_again_on_the_deferred_worker() {
        let mut n = stamped_search();
        let target = n.open_targets().unwrap();
        let RowRun::ScanHere(row) = n.resolve_row(RowCmd::ScanHere, target) else { panic!("scan here") };
        let folder = row.scan_folder_with(|_| Some(disk_stamp(1)), |path| path.parent().map(Path::to_path_buf)).unwrap();
        assert_eq!(folder.named_path(), Path::new(r"D:\Work"));
        let scan = scan_reader_with(Source::RowFolder(folder), Vec::new, Progress::new(), |_, _| {},
            |_| Some(disk_stamp(2)), |_, _| panic!("deferred scan touched the replacement"));
        assert_eq!(std::thread::spawn(scan).join().unwrap().err().unwrap().to_string(), ROW_DRIVE_CHANGED);
    }

    #[test]
    fn a_successful_scan_with_unknown_identity_stays_viewable_after_inventory() {
        for inventory_first in [false, true] {
            let (mut n, answers) = dispatching();
            let (send, messages) = std::sync::mpsc::channel();
            n.post = Some(Poster::Test(send.clone()));
            let folder = PathBuf::from(r"D:\Work");
            n.scan_gen += 1;
            n.page.header.job = Some(Job { subject: folder.clone(), progress: Progress::new(), started: Instant::now() });
            let stamp = drives::VolumeStamp { root: r"D:\".into(), identity: None, network: None };
            spawn_scan_read(Poster::Test(send), n.scan_gen, Some(folder), || Ok(fixture_tree(r"D:\Work", "report.pdf")), move || Some(stamp.clone()));
            let scanned = messages.recv_timeout(Duration::from_secs(5)).unwrap();
            let deliver_inventory = |n: &mut Next| {
                let inventory = Msg::Drives(Instant::now(), fixture_inventory(&[(r"D:\", 1)]), None);
                assert!(n.dispatch_search_message(&WINDOW, inventory, |_| {}).is_none());
            };
            if inventory_first { deliver_inventory(&mut n); }
            assert!(n.dispatch_search_message(&WINDOW, scanned, |_| {}).is_none());
            let indexed = messages.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(matches!(indexed, Msg::ScanPlace(..)));
            assert!(n.dispatch_search_message(&WINDOW, indexed, |_| {}).is_none());
            if !inventory_first { deliver_inventory(&mut n); }
            assert!(n.page.tree.is_some(), "inventory cannot disprove an identity that was never known");
            assert!(n.page.header.scanned.is_some());
            n.set_box("ext:pdf", 7);
            assert!(answer(&mut n, &answers));
            assert_eq!(name_of(&n, n.page.hits.rows[0]), "report.pdf");
            let Some(SearchMenu::Windows(target)) = n.search_menu(0, true, false) else { panic!("windows menu") };
            let RowRun::Windows { path, .. } = n.resolve_row(RowCmd::Windows, target) else { panic!("windows action") };
            let result = path.show_windows_with(|_| Some(disk_stamp(1)), |_, _| panic!("unknown identity"));
            assert_eq!(result, Err(ROW_VOLUME_UNRECORDED.into()));
        }
    }

    #[test]
    fn a_fixed_swap_before_discovery_refuses_open_and_shift_right_click() {
        let mut n = stamped_search();
        let (open, windows) = search_actions(&mut n);
        assert!(n.page.live(), "no discovery has invalidated the displayed rows");
        check_search_actions(&open, &windows, Some(2));
        check_search_actions(&open, &windows, None);
        check_search_actions(&open, &windows, Some(1));
        let Some(SearchMenu::Rows(t)) = n.search_menu(0, false, false) else { panic!("row menu") };
        let RowRun::Windows { path, .. } = n.resolve_row(RowCmd::Windows, t) else { panic!("Windows menu") };
        check_search_actions(&open, &path, Some(2));
    }

    #[test]
    fn delayed_removable_actions_refuse_a_replacement_after_a_failed_rescan() {
        let mut n = stamped_search();
        n.page.tree = Some(Arc::new(fixture_tree(r"D:\Work", "report.pdf")));
        n.page.scan_volumes.single = Some(disk_stamp(1));
        let (open, windows) = search_actions(&mut n);
        n.scan_gen += 1;
        let folder = PathBuf::from(r"D:\Work");
        n.page.header.job = Some(Job { subject: folder.clone(), progress: Progress::new(), started: Instant::now() });
        let (send, messages) = std::sync::mpsc::channel();
        spawn_scan_read(Poster::Test(send), n.scan_gen, Some(folder), || Err(std::io::Error::other("unplugged")), || None);
        assert!(n.dispatch_search_message(&WINDOW, messages.recv_timeout(Duration::from_secs(5)).unwrap(), |_| {}).is_none());
        assert!(n.page.tree.is_none());
        check_search_actions(&open, &windows, Some(2));
        check_search_actions(&open, &windows, Some(1));
    }

    #[test]
    fn the_windows_menu_rechecks_after_the_user_chooses_a_verb() {
        let mut n = stamped_search();
        let (_, windows) = search_actions(&mut n);
        let serial = std::cell::Cell::new(1);
        let invoked = std::cell::Cell::new(false);
        let result = windows.show_windows_with(|_| Some(disk_stamp(serial.get())), |_, recheck| {
            serial.set(2);
            recheck()?;
            invoked.set(true);
            Ok(Shown::Closed)
        });
        assert_eq!(result, Err(ROW_DRIVE_CHANGED.into()));
        assert!(!invoked.get());
    }

    #[test]
    fn reveal_checks_all_selected_origins_in_either_sort_order() {
        let (mut n, answers) = dispatching();
        let mut csv = tree_of(&[(r"D:\Work", 0, 0, true), ("report.pdf", 1, 1, false)]);
        csv.root_path = sprawl_core::MULTIPLE.into();
        csv.method = sprawl_core::ScanMethod::Csv;
        let mut csv = find::of_scan(Arc::new(csv));
        csv.volume = Some(disk_stamp(1));
        let mut current = tree_of(&[
            ("report.pdf", 0, 20, false), ("1.pdf", 0, 2, false), ("2.pdf", 0, 3, false),
            ("3.pdf", 0, 4, false), ("4.pdf", 0, 5, false), ("5.pdf", 0, 6, false),
            ("6.pdf", 0, 7, false), ("7.pdf", 0, 8, false), ("8.pdf", 0, 9, false),
            ("9.pdf", 0, 10, false), ("10.pdf", 0, 11, false),
        ]);
        current.root_path = r"D:\Work".into();
        let mut current = find::of_scan(Arc::new(current));
        current.scan = false;
        current.volume = Some(disk_stamp(2));
        n.page.places.extend([Arc::new(csv), Arc::new(current)]);
        n.set_box("ext:pdf", 7);
        let report = Path::new(r"D:\Work\report.pdf");
        for (first_serial, last_serial) in [(2, 1), (1, 2)] {
            assert!(answer(&mut n, &answers));
            assert_eq!(n.page.hits.rows.len(), 12);
            for (row, serial) in [(n.page.hits.rows[0], first_serial), (*n.page.hits.rows.last().unwrap(), last_serial)] {
                let (place, id) = n.page.hits.item(row).unwrap();
                assert_eq!(place.ix.path_of(id), report);
                assert_eq!(place.volume, Some(disk_stamp(serial)));
            }
            n.page.toggle_all();
            let Some(SearchMenu::Rows(target)) = n.search_menu(0, false, false) else { panic!("row menu") };
            let (shortcut, _) = n.shortcut(&key(KeyName::Char('e'), true, false)).unwrap();
            let expected: std::collections::HashSet<_> = (1..=10).map(|i| report.with_file_name(format!("{i}.pdf"))).collect();
            for action in [n.resolve_row(RowCmd::Explore, target), n.resolve_file_row(shortcut)] {
                let RowRun::Explore(rows) = action else { panic!("Reveal action") };
                let mut revealed = std::collections::HashSet::new();
                let note = explore_rows_with(&rows, |_| Some(disk_stamp(2)), |path| Some(path.extension().is_none()),
                    |_| None::<()>, |_| row_action::PathAliases::default(), |_| Some(disk_stamp(2)), |window, check| {
                        check(&window.folder)?;
                        for file in &window.files {
                            check(file)?;
                            revealed.insert(file.clone());
                        }
                        Ok(true)
                    });
                assert_eq!(note, Some(Err(ROW_DRIVE_CHANGED.into())));
                assert_eq!(revealed, expected, "a stale origin blocks its path in either order");
            }
            n.page.sort_reverse();
            n.search();
        }
    }

    #[test]
    fn an_unstamped_duplicate_does_not_bypass_the_stamped_rows_open_check() {
        let mut n = stamped_search();
        let (mut open, _) = search_actions(&mut n);
        open.insert(0, RowPath::new(open[0].named_path().to_path_buf(), None));
        let said = open_rows_with(&open, |_| row_action::PathAliases::default(), |_| Some(disk_stamp(2)), |_| Some(false), |_| Some(disk_stamp(2)), |_| panic!("stale duplicate"));
        assert_eq!(said, Some(Err(ROW_DRIVE_CHANGED.into())));
    }

    #[test]
    fn an_unstamped_result_can_open_an_existing_path_but_cannot_show_shell_verbs() {
        let row = RowPath::new(PathBuf::from(r"D:\Work\saved.pdf"), None);
        let opened = std::cell::Cell::new(false);
        let said = open_rows_with(std::slice::from_ref(&row), |_| row_action::PathAliases::default(), |_| None,
            |_| Some(false), |_| panic!("no recorded drive"), |_| { opened.set(true); Ok(()) });
        assert!(opened.get() && said.unwrap().unwrap().starts_with("Opening"));
        let missing = open_rows_with(std::slice::from_ref(&row), |_| row_action::PathAliases::default(), |_| None,
            |_| None, |_| panic!("missing resolved path"), |_| panic!("missing path"));
        assert!(missing.unwrap().unwrap_err().contains("isn't there any more"));
        let result = row.show_windows_with(|_| panic!("no recorded drive"), |_, _| panic!("no shell menu"));
        assert_eq!(result, Err(ROW_VOLUME_UNRECORDED.into()));
    }

    #[test]
    fn the_windows_menu_and_the_row_menu_know_which_results_are_of_the_scan_on_screen() {
        let live = folder_of("onscan-a", &[("one.bin", 10)]);
        let other = folder_of("onscan-b", &[("two.bin", 20)]);
        let (mut n, rx) = dispatching();
        n.page.places = vec![Arc::new(scan_place_of(live.path())), Arc::new(find::scan(other.path(), &[]).unwrap())];
        type_in(&mut n, ".bin");
        assert!(answer(&mut n, &rx));
        let at = |n: &Next, name: &str| n.page.hits.rows.iter().position(|&r| name_of(n, r) == name).unwrap();
        let (i_live, i_other) = (at(&n, "one.bin"), at(&n, "two.bin"));
        assert!(matches!(n.search_menu(i_live, true, false), Some(SearchMenu::Windows(t)) if t.picked == 1 && t.on_scan));
        assert!(matches!(n.search_menu(i_other, true, false), Some(SearchMenu::Windows(t)) if t.picked == 1 && !t.on_scan));
        // the row menu's Windows menu... gets the row's origin where it runs
        let Some(SearchMenu::Rows(t)) = n.search_menu(i_live, false, false) else { panic!("rows") };
        assert!(t.on_scan);
        let RowRun::Windows { path, on_scan, picked } = n.resolve_row(RowCmd::Windows, t) else { panic!("the Windows menu") };
        assert_eq!((path.named_path(), on_scan, picked), (live.path().join("one.bin").as_path(), true, 1));
        // so a running scan refuses it for the scan's rows, not for another place's
        n.page.header.job = Some(Job { subject: live.path().to_path_buf(), progress: Progress::new(), started: Instant::now() });
        assert!(n.windows_refusal(&live.path().join("one.bin"), on_scan, 1).is_some_and(|w| w.contains("scan is running")));
        let Some(SearchMenu::Rows(t)) = n.search_menu(i_other, false, false) else { panic!("rows") };
        let RowRun::Windows { path, on_scan, .. } = n.resolve_row(RowCmd::Windows, t) else { panic!("the Windows menu") };
        assert!(!on_scan && n.windows_refusal(path.named_path(), on_scan, 1).is_none());
        n.page.header.job = None;
        // both picked: not all of the scan, and two rows
        n.page.toggle_all();
        let Some(SearchMenu::Rows(t)) = n.search_menu(i_live, false, false) else { panic!("rows") };
        assert!(!t.on_scan && t.picked == 2);
        // the open target says the same, and a greyed row's reason is said when the menu opens
        let t = n.open_targets().unwrap();
        assert!(!t.on_scan);
        n.open_row_menu(t, 10.0, 10.0, false);
        assert!(n.page.said.as_deref().is_some_and(|s| s.contains(sprawl_shell::search_logic::OTHER_TREE_NOTE)), "{:?}", n.page.said);
        // Open from the row menu uses the search: noted among the recent ones, as Enter notes it
        n.page.row_menu = None;
        n.page.clear_picks();
        let Some(SearchMenu::Rows(t)) = n.search_menu(i_live, false, false) else { panic!("rows") };
        assert_eq!(n.resolve_row(RowCmd::Open, t), RowRun::Open(vec![RowPath::new(live.path().join("one.bin"), None)]));
        let search_ui::HistoryStore::Memory(log) = &n.history_store else { unreachable!() };
        assert_eq!(log.last().map(|h| h.recent.clone()), Some(vec![".bin".to_string()]));
    }

    /// Two rows of one file are two picks: the Windows menu is off for them, and Open's limit of
    /// ten counts rows, from the menu as from Enter.
    #[test]
    fn the_row_menu_counts_rows_not_paths_for_the_windows_menu_and_opens_limit() {
        let files: Vec<(String, usize)> = (0..6).map(|i| (format!("d{i}.bin"), 10 + i)).collect();
        let parts: Vec<(&str, usize)> = files.iter().map(|(n, s)| (n.as_str(), *s)).collect();
        let dir = folder_of("rows-paths", &parts);
        let (mut n, rx) = dispatching();
        // Simulate two result origins for each path to exercise limits even when path
        // resolution would take fewer paths than there are rows.
        n.page.places = vec![Arc::new(find::scan(dir.path(), &[]).unwrap())];
        let duplicate = |hits: &mut Hits| {
            hits.places.push(hits.places[0].clone());
            hits.rows.extend(hits.rows.clone().into_iter().map(|(_, id)| (1, id)));
        };
        type_in(&mut n, "d0.bin");
        assert!(answer(&mut n, &rx));
        duplicate(&mut n.page.hits);
        assert_eq!(n.page.hits.rows.len(), 2);
        n.page.toggle_all();
        let Some(SearchMenu::Rows(t)) = n.search_menu(0, false, false) else { panic!("rows") };
        assert_eq!(t.picked, 2);
        let menu = RowMenu::new(t, 10.0, 10.0, page::menu_look(), false, true);
        assert!(menu.menu.items.iter().any(|i| i.label == "Windows menu..." && !i.enabled), "two rows: one row at a time");
        // eleven rows of six files: Open from the menu is refused as Enter refuses it
        type_in(&mut n, ".bin");
        assert!(answer(&mut n, &rx));
        duplicate(&mut n.page.hits);
        assert_eq!(n.page.hits.rows.len(), 12);
        for i in 0..11 {
            n.page.toggle_pick(i);
        }
        let t = n.open_targets().expect("the picks");
        assert_eq!(n.resolve_row(RowCmd::Open, t), RowRun::Nothing);
        assert!(n.page.said.as_deref().is_some_and(|s| s.contains("10")), "{:?}", n.page.said);
        let Some(SearchMenu::Rows(t)) = n.search_menu(0, false, false) else { panic!("rows") };
        assert_eq!(n.resolve_row(RowCmd::Open, t), RowRun::Nothing, "from the menu too");
        // Copy Path takes every path, each once
        let Some(SearchMenu::Rows(t)) = n.search_menu(0, false, false) else { panic!("rows") };
        let RowRun::Copy(paths) = n.resolve_row(RowCmd::CopyPath, t) else { panic!("copy") };
        assert_eq!(paths.len(), 6);
    }

    #[test]
    fn the_help_list_has_the_keyboard_and_the_bar_while_it_is_over_the_results() {
        let dir = folder_of("help", &[("a.bin", 10), ("b.bin", 20)]);
        let (mut n, rx) = dispatching();
        n.page.places.push(Arc::new(scan_place_of(dir.path())));
        type_in(&mut n, ".bin");
        assert!(answer(&mut n, &rx));
        let l = n.page.lay(page::SIZE.0, page::SIZE.1);
        n.page.ui.help = true;
        n.page.ui.help_rows = 40;
        // Enter does not take the keyboard to rows that are hidden, and a row focus is given back to the box
        assert_eq!(n.search_key(KeyName::Enter, Mods::default(), false, &l), KeyAct::Done);
        assert_eq!(n.page.focus, Focus::Field);
        n.page.focus = Focus::Rows;
        assert_eq!(n.search_key(KeyName::Enter, Mods::default(), false, &l), KeyAct::Done, "the box's Enter, not Open");
        assert_eq!(n.page.focus, Focus::Field, "and not the hidden rows");
        assert_eq!(n.search_key(KeyName::Space, Mods::default(), false, &l), KeyAct::Unused);
        assert!(n.page.picks.is_empty() && n.page.cursor.is_none());
        // the bar moves the help list, not the results
        n.bar_scrolled(75.0);
        assert_eq!((n.page.ui.help_scroll, n.page.scroll), (75.0, 0.0));
        // the File menu's commands and the header's tick do not reach the hidden rows
        n.page.cursor = Some(0);
        assert!(n.copy_command_paths(10).is_empty(), "no path from a hidden row");
        paint_once(&mut n);
        let tick = n.page.table.cell(l.header, 0);
        n.press_header(&l, tick.cx(), tick.cy());
        assert!(n.page.picks.is_empty(), "the tick for every row does not tick hidden ones");
        n.page.cursor = None;
        // Esc closes the help first, and leaves the words in the box
        assert!(n.close_help_on_esc(Some(&KeyName::Escape), false));
        assert!(!n.page.ui.help && n.page.field.text() == ".bin");
        assert!(!n.close_help_on_esc(Some(&KeyName::Escape), false), "with no help, the box's own Esc");
        n.bar_scrolled(12.0);
        assert_eq!(n.page.scroll, 12.0);
    }

    #[test]
    fn filter_on_search_goes_to_file_views_filter_and_a_hidden_box_never_has_the_keyboard() {
        let mut n = next();
        assert!(n.page.on_search());
        n.focus_filter(Instant::now());
        assert_eq!((n.page.tab, n.page.focus), (page::FILES_TAB, Focus::Filter));
        // back on Search: the keyboard is the search box's
        n.show_tab_at(Instant::now(), page::SEARCH_TAB);
        assert_eq!(n.page.focus, Focus::Field);
    }

    #[test]
    fn a_double_press_is_two_presses_on_the_same_result_of_the_same_answer_and_ctrl_and_shift_pick() {
        let dir = folder_of("dbl", &[("a.bin", 10), ("b.bin", 20), ("c.bin", 30), ("d.bin", 40)]);
        let (mut n, rx) = dispatching();
        n.page.places.push(Arc::new(scan_place_of(dir.path())));
        type_in(&mut n, ".bin");
        assert!(answer(&mut n, &rx));
        assert!(!n.press_result(0, false, 1));
        assert!(n.press_result(0, false, 2), "twice on one result opens");
        assert!(!n.press_result(1, false, 1));
        assert!(!n.press_result(2, false, 2), "the second press is on another result");
        // a new answer in between: the same place in the list is not the same result
        assert!(!n.press_result(1, false, 1));
        type_in(&mut n, ".bin ");
        assert!(answer(&mut n, &rx));
        assert!(!n.press_result(1, false, 2));
        // Ctrl adds and takes away, Shift picks the run, a plain press is one row alone, the tick toggles
        n.mods.ctrl = true;
        n.press_result(0, false, 1);
        n.press_result(2, false, 1);
        assert_eq!(n.page.picks.len(), 2);
        n.press_result(2, false, 1);
        assert_eq!(n.page.picks.len(), 1);
        n.page.cursor = Some(0);
        n.mods = Mods { shift: true, ..Mods::default() };
        n.press_result(3, false, 1);
        assert_eq!((n.page.picks.len(), n.page.cursor), (4, Some(3)), "from the keyboard's row (0) to 3");
        n.mods = Mods::default();
        n.press_result(1, true, 1);
        assert_eq!(n.page.picks.len(), 3);
        n.press_result(2, false, 1);
        assert!(n.page.picks.is_empty() && n.page.cursor == Some(2));
        // the keyboard: Down from the box, Space picks the keyboard's row, distinct rows
        n.page.focus = Focus::Field;
        let l = n.page.lay(page::SIZE.0, page::SIZE.1);
        n.page.cursor = None;
        assert_eq!(n.search_key(KeyName::Down, Mods::default(), false, &l), KeyAct::Done);
        assert_eq!((n.page.focus, n.page.cursor), (Focus::Rows, Some(0)));
        n.search_key(KeyName::Down, Mods::default(), false, &l);
        n.search_key(KeyName::Space, Mods::default(), false, &l);
        assert_eq!(n.page.picks.len(), 1);
        assert!(n.page.picks.contains(&n.page.hits.rows[1]));
        assert_eq!(n.search_key(KeyName::Enter, Mods::default(), false, &l), KeyAct::Open);
    }

    #[test]
    fn copy_path_limits_search_rows_before_resolving_either_commands_paths() {
        let (mut n, dir) = searched();
        let limit = sprawl_shell::search_logic::MAX_COPY;
        // Distinct result rows for one path. The number of resolved paths is one at any size.
        let (_, id) = n.page.hits.rows[0];
        let place = Arc::new(shared_place_of(dir.path(), true));
        n.page.hits.places = vec![place; limit + 1];
        n.page.hits.rows = (0..=limit as u32).map(|k| (k, id)).collect();
        n.page.toggle_all();

        let expected = commands_logic::copy_limit_note(limit + 1, limit);
        n.file_copy_path(|_| panic!("the oversized selection reached the clipboard"));
        assert_eq!(n.page.said.as_deref(), Some(expected.as_str()));
        let target = n.page.search_target(n.page.target_rows());
        assert_eq!(n.resolve_row(RowCmd::CopyPath, target), RowRun::Nothing);
        assert_eq!(n.page.said.as_deref(), Some(expected.as_str()));

        n.page.toggle_pick(limit);
        n.file_copy_path(|paths| {
            assert_eq!(paths.len(), 1);
            "copied".into()
        });
        assert_eq!(n.page.said.as_deref(), Some("copied"));
    }

    #[test]
    fn ctrl_c_copies_files_only_when_the_search_rows_have_the_keyboard() {
        let mut n = stamped_search();
        let l = n.page.lay(WINDOW.w, WINDOW.h);
        let mods = Mods { ctrl: true, ..Mods::default() };
        n.page.focus = Focus::Field;
        assert_eq!(n.search_key(KeyName::Char('c'), mods, false, &l), KeyAct::Unused);
        n.page.focus = Focus::Rows;
        assert_eq!(n.search_key(KeyName::Char('c'), Mods { shift: true, ..mods }, false, &l), KeyAct::Unused);
        assert_eq!(n.search_key(KeyName::Char('c'), mods, false, &l), KeyAct::CopyFiles);
        n.search_copy_files(|_| Some(disk_stamp(1)), |paths, recheck| {
            recheck()?;
            assert_eq!(paths, [PathBuf::from(r"D:\Work\report.pdf")]);
            Ok(true)
        });
        assert_eq!(n.page.said.as_deref(), Some("1 copied as a file: Paste in Explorer to copy it."));
    }

    #[test]
    fn search_file_copy_checks_every_origin_before_using_the_clipboard() {
        let mut n = stamped_search();
        let (_, id) = n.page.hits.rows[0];
        let mut other = find::of_scan(Arc::new(fixture_tree(r"D:\Work", "report.pdf")));
        other.scan = false;
        other.volume = Some(disk_stamp(2));
        n.page.hits.places.push(Arc::new(other));
        n.page.hits.rows.push((1, id));
        n.page.toggle_all();

        n.search_copy_files(|_| Some(disk_stamp(1)), |_, _| panic!("copied a path from a swapped drive"));
        assert_eq!(n.page.said.as_deref(), Some(ROW_DRIVE_CHANGED));

        let saved = Arc::get_mut(&mut n.page.hits.places[1]).unwrap();
        saved.saved = Some(std::time::SystemTime::UNIX_EPOCH);
        saved.volume = None;
        n.search_copy_files(|_| Some(disk_stamp(1)), |_, _| panic!("copied an unverified saved scan"));
        assert_eq!(n.page.said.as_deref(), Some(ROW_VOLUME_UNRECORDED));

        Arc::get_mut(&mut n.page.hits.places[1]).unwrap().volume = Some(disk_stamp(1));
        n.search_copy_files(|_| Some(disk_stamp(1)), |paths, recheck| {
            recheck()?;
            assert_eq!(paths, [PathBuf::from(r"D:\Work\report.pdf")], "the duplicate is copied once after both origins pass");
            Ok(false)
        });
        assert!(n.page.said.as_deref().unwrap().starts_with("Couldn't put the results on the clipboard"));
    }

    #[test]
    fn search_copy_info_writes_all_listed_on_scan_rows_in_order() {
        let mut n = next();
        n.page.field.field_mut().set_text("ext:bin");
        n.read_box();
        n.page.hits.query = n.page.ui.reads.plain.clone();
        assert!(n.page.live());
        let mut tree = tree_of(&[("a.bin", 0, 12, false), ("b.bin", 0, 34, false)]);
        tree.nodes[1].allocated = 512;
        tree.nodes[2].allocated = 1024;
        let tree = Arc::new(tree);
        let scan = find::of_scan(tree.clone());
        let item = |name| (1..scan.ix.len() as u32).find(|&id| scan.ix.name(id) == name).unwrap();
        let (a, b) = (item("a.bin"), item("b.bin"));
        let mut other = find::of_scan(tree.clone());
        other.scan = false;
        n.page.tree = Some(tree);
        n.page.hits.places = vec![Arc::new(scan), Arc::new(other)];
        n.page.hits.rows = vec![(0, b), (1, a), (0, a)];
        n.page.toggle_pick(2);

        let size = listing::size;
        let want = format!("Name\tSize\tAllocated\tItems\tFiles\r\nC:\\fixture\\b.bin\t{}\t{}\t1\t1\r\nC:\\fixture\\a.bin\t{}\t{}\t1\t1\r\n",
            size(34), size(1024), size(12), size(512));
        n.copy_info(&WINDOW, |s| {
            assert_eq!(s, want);
            true
        });
        assert_eq!(n.page.said.as_deref(), Some("Copied the visible rows to the clipboard"));
    }

    #[test]
    fn mapped_search_copy_requires_the_scan_mapping_and_refuses_a_remap() {
        let mapping = |target: &str| drives::VolumeStamp {
            root: r"Z:\".into(), identity: None, network: Some(target.encode_utf16().collect()),
        };
        let first = mapping(r"\\host\original\team");
        let other = mapping(r"\\host\replacement");
        let folder = Path::new(r"Z:\Work");
        let tree = || Ok(fixture_tree(r"Z:\Work", "report.pdf"));
        let mut changed = [Some(first.clone()), Some(other.clone())].into_iter();
        let aborted = scan_with_volume(Some(folder), tree, || changed.next().unwrap());
        assert!(aborted.result.is_err(), "the mapping changed while scanning");

        let (mut n, answers) = dispatching();
        let (sender, messages) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(sender));
        n.page.header.job = Some(Job { subject: folder.into(), progress: Progress::new(), started: Instant::now() });
        let scanned = scan_with_volume(Some(folder), tree, || Some(first.clone()));
        n.scanned(n.scan_gen, scanned, &mut |effect| {
            assert!(!matches!(effect, SearchEffect::DiscoverDrives | SearchEffect::ConfirmScanVolume(..)));
        });
        let indexed = messages.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(indexed, Msg::ScanPlace(..)));
        n.dispatch_search_message(&WINDOW, indexed, |_| {});
        n.dispatch_search_message(&WINDOW, Msg::Drives(Instant::now(), fixture_inventory(&[]), None), |_| {});
        n.set_box("ext:pdf", 7);
        assert!(answer(&mut n, &answers));
        n.page.cursor = Some(0);

        n.search_copy_files(|_| Some(first.clone()), |paths, recheck| {
            recheck()?;
            assert_eq!(paths, [PathBuf::from(r"\\host\original\team\Work\report.pdf")]);
            Ok(true)
        });
        assert!(n.page.said.as_deref().unwrap().contains("Paste in Explorer"));
        n.search_copy_files(|_| Some(other.clone()), |_, _| panic!("published a remapped drive"));
        assert_eq!(n.page.said.as_deref(), Some(ROW_DRIVE_CHANGED));
        n.page.hits.places[0] = Arc::new(find::of_scan(n.page.tree.clone().unwrap()));
        n.search_copy_files(|_| Some(first.clone()), |_, _| panic!("published a drive with no scan-time identity"));
        assert_eq!(n.page.said.as_deref(), Some(ROW_VOLUME_UNRECORDED));
    }

    #[test]
    fn mapped_startup_place_survives_an_early_local_drive_inventory() {
        let (mut n, answers) = dispatching();
        n.dispatch_search_message(&WINDOW, Msg::Drives(Instant::now(), fixture_inventory(&[(r"D:\", 1)]), None), |_| {});
        assert!(n.inventory_at.is_some());
        let stamp = drives::VolumeStamp {
            root: r"Z:\".into(), identity: None, network: Some(r"\\host\share".encode_utf16().collect()),
        };
        let mut place = find::of_scan(Arc::new(fixture_tree(r"Z:\Startup", "report.pdf")));
        place.scan = false;
        place.volume = Some(stamp.clone());
        n.dispatch_search_message(&WINDOW, Msg::Place("mapped startup".into(), Ok(place)), |_| {});
        assert!(n.page.failed.is_empty());
        n.set_box("ext:pdf", 7);
        assert!(answer(&mut n, &answers));
        n.page.cursor = Some(0);
        n.search_copy_files(|_| Some(stamp.clone()), |paths, check| {
            check()?;
            assert_eq!(paths, [PathBuf::from(r"\\host\share\Startup\report.pdf")]);
            Ok(true)
        });
        assert!(n.page.said.as_deref().unwrap().contains("Paste in Explorer"));
    }

    #[test]
    fn search_copy_info_refuses_hidden_pending_and_superseded_results() {
        let mut n = stamped_search();
        n.page.tree = n.page.hits.places[0].nodes.as_ref().map(|n| n.tree.clone());
        n.page.ui.help = true;
        n.copy_info(&WINDOW, |_| panic!("help hides the results"));
        assert!(n.page.said.as_deref().unwrap().starts_with("Show the Search results"));
        n.page.ui.help = false;
        n.page.searching = true;
        n.copy_info(&WINDOW, |_| panic!("the query or sort is pending"));
        assert!(n.page.said.as_deref().unwrap().contains("current results"));
        n.page.searching = false;
        n.page.place_gen += 1;
        n.copy_info(&WINDOW, |_| panic!("the places have superseded the answer"));
        assert!(n.page.said.as_deref().unwrap().contains("current results"));
    }

    #[test]
    fn search_copy_info_includes_listed_rows_beyond_the_file_copy_limit() {
        let mut n = stamped_search();
        n.page.tree = n.page.hits.places[0].nodes.as_ref().map(|n| n.tree.clone());
        let count = sprawl_shell::search_logic::MAX_COPY + 1;
        n.page.hits.rows = vec![n.page.hits.rows[0]; count];
        n.copy_info(&WINDOW, |text| {
            assert_eq!(text.lines().skip(1).count(), count);
            assert!(text.lines().last().unwrap().starts_with("D:\\Work\\report.pdf\t"));
            true
        });
        assert_eq!(n.page.said.as_deref(), Some("Copied the visible rows to the clipboard"));
    }

    #[test]
    fn pending_results_do_not_take_focus_or_move_the_keyboard_row() {
        let (mut n, _dir) = searched();
        let l = n.page.lay(WINDOW.w, WINDOW.h);
        n.invalidate_search();
        n.page.focus = Focus::Field;
        n.page.cursor = None;
        for key in [KeyName::Enter, KeyName::Down, KeyName::Tab] {
            n.search_key(key, Mods::default(), false, &l);
            assert_eq!((n.page.focus, n.page.cursor), (Focus::Field, None));
        }

        n.page.focus = Focus::Rows;
        n.page.cursor = Some(0);
        for key in [KeyName::Enter, KeyName::Down, KeyName::Tab] {
            assert_eq!(n.search_key(key, Mods::default(), false, &l), KeyAct::Unused);
            assert_eq!((n.page.focus, n.page.cursor), (Focus::Rows, Some(0)));
        }
    }

    #[test]
    fn a_worker_that_panics_after_receiving_a_job_settles_search_and_is_replaced() {
        let dir = folder_of("worker-panics", &[("a.bin", 10)]);
        let mut n = next();
        let (post, inbox) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(post));
        n.page.places.push(Arc::new(scan_place_of(dir.path())));
        n.start_search_worker(|job| panic!("test worker accepted search {}", job.gen));
        type_in(&mut n, "a");
        assert!(n.page.searching, "the job made it into the worker's queue");
        let exit = inbox.recv_timeout(Duration::from_secs(5)).expect("worker exit notification");
        assert!(matches!(exit, Msg::SearchWorkerExited(_)));
        assert!(n.search_message(&WINDOW, exit, |_, _| {}).is_none());
        assert!(!n.page.searching);
        assert!(n.page.hits.error.as_deref().is_some_and(|why| why.contains("Search stopped")));
        assert!(n.search_tx.is_none());

        type_in(&mut n, "a.bin");
        let Msg::Hits(hits) = inbox.recv_timeout(Duration::from_secs(5)).expect("replacement worker result") else {
            panic!("expected a search result");
        };
        assert!(n.page.set_hits(hits, n.gen));
        assert_eq!(n.page.hits.files, 1);
        assert!(n.page.hits.error.is_none());
    }

    #[test]
    fn a_disconnected_search_worker_settles_the_answer_with_an_error() {
        let dir = folder_of("worker-stopped", &[("a.bin", 10)]);
        for place in [
            scan_place_of(dir.path()),
            shared_place_of(dir.path(), false),
            shared_place_of(dir.path(), true),
        ] {
            let (mut n, rx) = dispatching();
            n.page.places.push(Arc::new(place));
            drop(rx);
            type_in(&mut n, "a");
            assert!(!n.page.searching);
            assert!(n.page.hits.error.as_deref().is_some_and(|why| why.contains("Search stopped")));
            assert!(n.page.hits.rows.is_empty());
            assert!(n.search_tx.is_none());
        }
    }

    #[test]
    fn typing_waits_50_ms_and_a_search_run_meanwhile_takes_its_place() {
        let dir = folder_of("typing", &[("a.bin", 10)]);
        let (mut n, rx) = dispatching();
        n.page.places.push(Arc::new(scan_place_of(dir.path())));
        let t0 = Instant::now();
        let mut timer = None;
        for (i, text) in ["a", "a.", "a.b"].into_iter().enumerate() {
            n.page.field.field_mut().set_text(text);
            let at = t0 + Duration::from_millis(i as u64);
            assert!(n.search_field_edited(FieldOutcome::Edited, at, |name, due| timer = Some((name, due))));
            assert_eq!(timer, Some(("search", at + Duration::from_millis(50))));
        }
        assert!(rx.try_recv().is_err(), "no search ran while typing went on");
        assert!(n.page.searching);
        assert!(!n.search_timer("other"));
        assert!(n.search_timer(timer.take().unwrap().0));
        assert_eq!(rx.try_iter().count(), 1, "one search after the pause");

        n.page.field.field_mut().set_text("a.bi");
        assert!(n.search_field_edited(FieldOutcome::Edited, t0, |name, due| timer = Some((name, due))));
        n.chip_pick(0, 0);
        assert!(n.search_timer(timer.unwrap().0));
        assert_eq!(rx.try_iter().count(), 1, "the timer found the search done");
        // the help list is made once
        assert!(std::ptr::eq(page::help_list(), page::help_list()));
    }

    #[test]
    fn the_search_worker_answers_the_newest_job_and_none_that_was_cancelled() {
        let dir = folder_of("worker", &[("a.bin", 10), ("b.bin", 20)]);
        let place = Arc::new(find::scan(dir.path(), &[]).unwrap());
        let job = |gen: u64, cancelled: bool| SearchJob { places: vec![place.clone()], text: ".bin".into(), dates: Default::default(), sort: (find::By::Size, true), gen, place_gen: 7, cancel: Arc::new(AtomicBool::new(cancelled)) };
        let (tx, rx) = std::sync::mpsc::channel();
        for g in 1..=3 {
            tx.send(job(g, false)).unwrap();
        }
        // the worker starts with three waiting, as when typing outran it
        let (to, answers) = std::sync::mpsc::channel::<Hits>();
        let worker = std::thread::spawn(move || {
            search_worker(rx, run_job, move |h| {
                to.send(h).unwrap();
            })
        });
        let first = answers.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((first.gen, first.place_gen, first.files), (3, 7, 2), "the newest, stamped with its places");
        // one cancelled before the worker took it, then one that is not
        tx.send(job(4, true)).unwrap();
        tx.send(job(5, false)).unwrap();
        drop(tx);
        worker.join().unwrap();
        let rest: Vec<u64> = answers.try_iter().map(|h| h.gen).collect();
        assert_eq!(rest, [5]);
        // and next_job alone: the newest of what has queued, None for a cancelled one
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(job(8, false)).unwrap();
        tx.send(job(9, true)).unwrap();
        assert!(next_job(&rx).unwrap().is_none(), "the newest was cancelled");
        drop(tx);
        assert!(next_job(&rx).is_err());
    }

    #[test]
    fn long_chips_stay_left_of_search_in_and_a_long_word_is_cut() {
        // the widths alone
        let wanted = [(60.0, false), (300.0, true), (300.0, true), (80.0, false), (90.0, false), (70.0, false)];
        let fit = page::fit_chips(&wanted, 700.0, 0);
        assert!(fit.iter().sum::<f32>() + 5.0 * 6.0 <= 700.0 + 0.01, "{fit:?}");
        assert!(fit.iter().zip(&wanted).all(|(f, w)| *f <= w.0 && *f >= 60.0_f32.min(w.0)));
        assert!(page::fit_chips(&wanted, 2_000.0, 0) == wanted.iter().map(|w| w.0).collect::<Vec<_>>());
        // drawn: two very long words at the smallest window, and at 1.5
        let (mut n, _dir) = with_place("chips-long");
        let long = format!("ext:{} path:{}", "a;".repeat(60), "x".repeat(200));
        type_in(&mut n, &long);
        for (w, h, scale) in [page::MIN_SIZE.0, page::MIN_SIZE.1, 1.0].chunks(3).map(|c| (c[0], c[1], c[2])).chain([(page::MIN_SIZE.0, page::MIN_SIZE.1, 1.5)]) {
            let mut gfx = mdshared_ui::gfx::Gfx::new();
            let mut bmp = mdshared_text::Bitmap::new((w * scale) as u32, (h * scale) as u32);
            let mut p = Painter::new(&mut bmp, &mut gfx, scale);
            let v = View { w, h, active: true, maximized: false, caret_on: true, bar_active: false };
            n.page.paint(&mut p, &v, None);
            let l = n.page.lay(w, h);
            let last = n.page.ui.chips.last().unwrap();
            assert!(last.right() <= l.scope.x - 8.0 + 0.5, "chips under Search in at {w}x{h} x{scale}: {:?} {:?}", last, l.scope);
            assert!(n.page.ui.chips.iter().all(|r| r.w <= page::CHIP_MAX + 0.5));
            // each chip is found where it is drawn: no chip's rectangle is on another's
            for (a, b) in n.page.ui.chips.iter().zip(n.page.ui.chips.iter().skip(1)) {
                assert!(a.right() <= b.x + 0.01);
            }
        }
    }

    #[test]
    fn suggestions_know_the_scans_extensions_close_on_enter_and_fit_the_window() {
        // the scan has seven types of its own, so ext: offers more than the smallest window shows
        let dir = folder_of("suggest-ext", &[("a.zzq", 500), ("b.txt", 10), ("c.qa1", 9), ("d.qa2", 8), ("e.qa3", 7), ("f.qa4", 6), ("g.qa5", 5)]);
        let (mut n, _rx) = dispatching();
        let l = n.page.lay(page::SIZE.0, page::SIZE.1);
        // typed before the scan's reading came: the families only; when it comes, its own types too
        type_in(&mut n, "report ext:z");
        let items = |n: &Next| n.page.ui.suggest.as_ref().map(|s| s.items.iter().map(|i| i.1.clone()).collect::<Vec<_>>()).unwrap_or_default();
        assert!(!items(&n).iter().any(|w| w.contains("zzq")));
        n.page.tree = Some(Arc::new(sprawl_core::walk::inventory(dir.path(), &Progress::new()).unwrap()));
        n.tree_changed();
        let seq = n.place_seq;
        n.take_scan_place(true, seq, scan_place_of(dir.path()));
        assert_eq!(n.page.suggest_exts().first().map(String::as_str), Some("zzq"), "biggest first");
        assert!(items(&n).iter().any(|w| w.contains("zzq")), "{:?}", items(&n));
        // Enter with none lit: the list closes and the search is noted (the box's own Enter goes on)
        n.page.field.field_mut().set_text("report ext:");
        n.box_changed();
        assert!(n.page.ui.suggest.is_some());
        assert!(!n.suggest_key(KeyName::Enter, &l));
        assert!(n.page.ui.suggest.is_none());
        let search_ui::HistoryStore::Memory(log) = &n.history_store else { unreachable!() };
        assert_eq!(log.last().map(|h| h.recent.clone()), Some(vec!["report ext:".to_string()]));
        // at the smallest window there is room for fewer than are offered: the list shows those
        // that fit, and the keys reach no further
        n.page.field.field_mut().set_text("a ext:");
        n.box_changed();
        let (w, h) = page::MIN_SIZE;
        let small = n.page.lay(w, h);
        let room = page::suggest_room(&small);
        let offered = n.page.ui.suggest.as_ref().map_or(0, |s| s.items.len());
        assert!(offered > room, "{offered} offered, room for {room}");
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(w as u32, h as u32);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        n.page.paint(&mut p, &View { w, h, active: true, maximized: false, caret_on: true, bar_active: false }, None);
        assert_eq!(n.page.ui.suggest_rows.len(), room);
        assert!(n.page.ui.suggest_rows.iter().all(|r| r.bottom() <= small.foot.y), "inside the window");
        // Up from the box goes to the last one shown; Down stops there
        assert!(n.suggest_key(KeyName::Up, &small));
        assert_eq!(n.page.ui.highlight, Some(room - 1));
        for _ in 0..offered + 2 {
            assert!(n.suggest_key(KeyName::Down, &small));
            assert_eq!(n.page.ui.highlight, Some(room - 1), "no further than shown");
        }
        // made bigger then smaller: the one lit stays only while it is shown
        n.page.ui.highlight = Some(offered - 1);
        assert!(n.resized(&small));
        assert_eq!(n.page.ui.highlight, None);
        // the window loses the keyboard: the list goes
        n.lost_keyboard();
        assert!(n.page.ui.suggest.is_none());
    }

    #[derive(Default)]
    struct DrawEffects {
        ime: Vec<Option<Rect>>,
    }

    impl PageDrawHost for DrawEffects {
        fn animation(&mut self) -> Option<&mut mdshared_ui::anim::Animator> {
            None
        }

        fn ime_focus(&mut self, rect: Option<Rect>) {
            self.ime.push(rect);
        }
    }

    fn draw_in_test(n: &mut Next, view: &View) -> DrawEffects {
        let l = n.page.lay(view.w, view.h);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(view.w as u32, view.h as u32);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        let mut effects = DrawEffects::default();
        n.draw_main_page(&mut p, view, &l, &mut effects);
        effects
    }

    #[test]
    fn search_draw_sends_ime_focus_and_popups_close_on_host_focus_loss_and_resize() {
        let mut n = next();
        let l = n.page.lay(WINDOW.w, WINDOW.h);
        let by_the_box = Some(n.page.field.text_rect(l.field));
        assert_eq!(draw_in_test(&mut n, &WINDOW).ime, [by_the_box]);

        n.fire_search(Instant::now(), Hover::Scope, &l);
        assert!(n.page.ui.menu_open());
        assert_eq!(draw_in_test(&mut n, &WINDOW).ime, [None]);
        assert!(n.search_window_event(&Event::Focus(false), &l));
        assert!(!n.page.ui.menu_open());
        assert_eq!(draw_in_test(&mut n, &View { active: false, ..WINDOW }).ime, [None]);
        assert_eq!(draw_in_test(&mut n, &WINDOW).ime, [by_the_box]);

        n.fire_search(Instant::now(), Hover::Recent, &l);
        assert!(n.page.ui.menu_open());
        let event = Event::Resize { w: WINDOW.w, h: WINDOW.h };
        assert!(n.search_window_event(&event, &l));
        assert!(!n.page.ui.menu_open());
        assert!(!n.search_window_event(&event, &l));
    }

    #[test]
    fn an_inactive_window_does_not_reopen_or_draw_search_suggestions() {
        let dir = folder_of("suggest-inactive", &[("a.zzz", 10)]);
        let (mut n, _rx) = dispatching();
        type_in(&mut n, "ext:");
        let l = n.page.lay(WINDOW.w, WINDOW.h);
        n.search_window_event(&Event::Focus(false), &l);
        let seq = n.place_seq;
        assert!(n.search_message(&View { active: false, ..WINDOW }, Msg::ScanPlace(seq, scan_place_of(dir.path())), |_, _| {}).is_none());
        assert!(n.page.ui.suggest.is_none(), "the late scan reopened suggestions");

        assert!(n.search_message(&WINDOW, Msg::ScanPlace(seq, scan_place_of(dir.path())), |_, _| {}).is_none());
        assert!(n.page.ui.suggest.is_some());
        draw_in_test(&mut n, &WINDOW);
        assert!(!n.page.ui.suggest_rows.is_empty(), "suggestions are drawn while the window has focus");
        draw_in_test(&mut n, &View { active: false, ..WINDOW });
        assert!(n.page.ui.suggest_rows.is_empty(), "drawing the inactive window exposed suggestions");
    }

    #[test]
    fn an_incomplete_extension_query_has_no_no_match_panel() {
        let dir = folder_of("incomplete-extension", &[("a.bin", 10)]);
        let (mut n, rx) = dispatching();
        n.page.places.push(Arc::new(scan_place_of(dir.path())));
        type_in(&mut n, "ext:");
        assert!(answer(&mut n, &rx));
        assert!(n.page.none_text().is_none(), "{:?}", n.page.none_text());

        type_in(&mut n, "ext:zzzz");
        assert!(answer(&mut n, &rx));
        let none = n.page.none_text().expect("a complete query gets a no-match panel");
        assert!(none.contains("ext:zzzz") && none.contains("in this scan"), "{none}");
    }

    #[test]
    fn no_match_headline_names_only_the_places_the_job_searched() {
        let live = folder_of("headline-live", &[("sub/a.bin", 10)]);
        let skipped = live.path().join("sub");
        let other = folder_of("headline-other", &[("b.bin", 10)]);
        let (mut n, rx) = dispatching();
        n.page.places = vec![
            Arc::new(shared_place_of(&skipped, true)),
            Arc::new(scan_place_of(live.path())),
            Arc::new(shared_place_of(other.path(), false)),
        ];
        n.page.places_changed();
        type_in(&mut n, "a-name-that-isnt-in-the-fixtures");
        assert!(answer(&mut n, &rx));
        let none = n.page.none_text().expect("a complete search has a no-match headline");
        assert!(none.contains("this scan"), "{none}");
        assert!(none.contains(other.path().to_str().unwrap()), "{none}");
        assert!(!none.contains(skipped.to_str().unwrap()), "{none}");
    }

    #[test]
    fn search_shift_right_click_takes_the_menus_picks_and_counts_them_as_the_winui_front_end() {
        let (mut n, dir) = searched();
        let path = |n: &Next, i: usize| {
            let (k, id) = n.page.hits.rows[i];
            n.page.places[k as usize].ix.path_of(id)
        };
        assert_eq!(path(&n, 0), dir.path().join("c.bin"));
        // two results picked, Shift+right-click on the second of them (not the first pick): the
        // row menu on both, where the Windows menu is off for several
        n.page.toggle_pick(1);
        n.page.toggle_pick(2);
        let Some(SearchMenu::Rows(t)) = n.search_menu(2, true, false) else { panic!("the row menu") };
        assert_eq!(t.picked, 2);
        assert_eq!(n.page.paths_of(&t.search.expect("results").rows, 10), [path(&n, 1), path(&n, 2)]);
        assert_eq!(n.page.cursor, Some(2));
        // on a result that is not picked: it alone, and Explorer's menu for it with a count of one
        assert_eq!(n.search_menu(0, true, false), Some(SearchMenu::Windows(n.page.search_target(vec![n.page.hits.rows[0]]))));
        assert!(n.page.picks.is_empty() && n.page.cursor == Some(0));
        // one result picked, Shift+right-click on it: Explorer's menu
        n.page.toggle_pick(1);
        assert_eq!(n.search_menu(1, true, false), Some(SearchMenu::Windows(n.page.search_target(vec![n.page.hits.rows[1]]))));
        // the menu key never opens Explorer's menu, nor does a plain right-click
        assert!(matches!(n.search_menu(1, true, true), Some(SearchMenu::Rows(_))));
        assert!(matches!(n.search_menu(1, false, false), Some(SearchMenu::Rows(ref t)) if t.picked == 1));
        assert_eq!(n.search_menu(9, true, false), None);
    }

    #[test]
    fn an_answer_worked_out_on_a_worker_starts_a_scan_only_while_its_request_is_the_newest() {
        let mut n = next();
        // two "Scan here" lookups (or a dialog and a lookup) answering in reverse order: the
        // newer starts its scan, the older one, arriving last, starts nothing
        let older = n.ask_scan();
        let newer = n.ask_scan();
        assert!(n.scan_answer(newer));
        assert!(!n.scan_answer(older));
        // Stop pressed while one was being worked out: its answer starts nothing
        let ask = n.ask_scan();
        n.stop_scan();
        assert!(!n.scan_answer(ask), "Stop came between the request and its answer");
        // and one asked after the Stop is answered as usual
        let ask = n.ask_scan();
        assert!(n.scan_answer(ask));
    }

    // These tests share the process-wide dialog turn.
    static PICKER_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn picker_turn_is_held_while_the_reply_is_queued() {
        let _serial = PICKER_TESTS.lock().unwrap();
        let mut n = next();
        let (posted, inbox) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(posted));
        assert!(n.open_settings_section(sprawl_shell::prefs::Sec::Cleaning, true, |_| settings_data::Env::demo()));
        let id = n.settings_page_id;
        n.start_picker(|_| move || PickerAnswer::Uninstaller(id, Ok(Some(r"C:\first.exe".into())))).unwrap();

        let Msg::PickerDone(answer) = inbox.recv_timeout(Duration::from_secs(5)).unwrap() else { panic!("expected the picker reply") };
        assert!(DialogTurn::take().is_none(), "scan pickers share the turn");
        assert!(n.start_picker(|_| move || PickerAnswer::Uninstaller(id, Ok(None))).is_err());
        assert_eq!(n.take_picker_answer(answer), (None, None));
        assert_eq!(n.settings_open.as_ref().unwrap().value("uninstaller"), r"C:\first.exe");

        n.start_picker(|_| move || PickerAnswer::Uninstaller(id, Ok(Some(r"C:\second.exe".into())))).unwrap();
        let Msg::PickerDone(answer) = inbox.recv_timeout(Duration::from_secs(5)).unwrap() else { panic!("expected the second picker reply") };
        assert_eq!(n.take_picker_answer(answer), (None, None));
        assert_eq!(n.settings_open.as_ref().unwrap().value("uninstaller"), r"C:\second.exe");
    }

    #[test]
    fn picker_defers_window_close_and_discards_a_selection_for_a_closed_settings_page() {
        use settings_page::Outcome;
        let _serial = PICKER_TESTS.lock().unwrap();
        let mut n = next();
        let (posted, inbox) = std::sync::mpsc::channel();
        let (release, gate) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(posted));
        assert!(n.open_settings_section(sprawl_shell::prefs::Sec::Cleaning, true, |_| settings_data::Env::demo()));
        let id = n.settings_page_id;
        n.start_picker(|_| move || {
            gate.recv().unwrap();
            PickerAnswer::Uninstaller(id, Ok(Some(r"C:\stale.exe".into())))
        }).unwrap();
        n.close_after_operation(true, |_, _| panic!("the native picker can still use the owner"));
        n.route_settings_outcome(&WINDOW, Outcome::Closed, |_, _| {});
        assert!(n.open_settings_section(sprawl_shell::prefs::Sec::Cleaning, true, |_| settings_data::Env::demo()));

        release.send(()).unwrap();
        let Msg::PickerDone(answer) = inbox.recv_timeout(Duration::from_secs(5)).unwrap() else { panic!("expected the picker reply") };
        assert_eq!(n.take_picker_answer(answer), (Some(PickerClose::Request), None));
        assert_eq!(n.settings_open.as_ref().unwrap().value("uninstaller"), "");
        n.close_after_operation(true, |_, out| assert_eq!(out, Outcome::Quit));
    }

    #[test]
    fn folder_picker_errors_are_visible_only_for_the_current_scan_request() {
        let _serial = PICKER_TESTS.lock().unwrap();
        let mut n = next();
        let (posted, inbox) = std::sync::mpsc::channel();
        n.post = Some(Poster::Test(posted));

        n.pick_source("folder", || Err("access denied".into()));
        let Msg::PickerDone(answer) = inbox.recv_timeout(Duration::from_secs(5)).unwrap() else { panic!("expected the folder picker reply") };
        assert_eq!(n.take_picker_answer(answer), (None, None));
        assert_eq!(n.page.said.as_deref(), Some("Couldn't open the folder picker (access denied)."));

        n.page.said = None;
        n.pick_source("folder", || Err("old error".into()));
        n.stop_scan();
        let Msg::PickerDone(answer) = inbox.recv_timeout(Duration::from_secs(5)).unwrap() else { panic!("expected the stale picker reply") };
        assert_eq!(n.take_picker_answer(answer), (None, None));
        assert_eq!(n.page.said, None);
    }

    /// The window's size as the views' commands see it in these tests.
    const WINDOW: View = View { w: 1360.0, h: 860.0, active: true, maximized: false, caret_on: false, bar_active: false };

    /// 1 docs/ (2 a.txt, 3 sub/ (4 big.bin)), 5 media/ (6 v.mp4, 7 w.mp4), 8 c.txt.
    fn fixture() -> Arc<Tree> {
        Arc::new(tree_of(&[("docs", 0, 0, true), ("a.txt", 1, 10, false), ("sub", 1, 0, true), ("big.bin", 3, 500, false), ("media", 0, 0, true), ("v.mp4", 5, 300, false), ("w.mp4", 5, 100, false), ("c.txt", 0, 5, false)]))
    }

    /// Tree View and File View over `tree`, each with a cache whose jobs wait for the test (one
    /// cache for both, or one each), not yet prepared.
    fn with_views(n: &mut Next, tree: &Arc<Tree>, shared: bool) -> (Rc<RefCell<views_body::ScanCache>>, Rc<RefCell<views_body::ScanCache>>) {
        let (a, b) = if shared {
            let c = views_body::ScanCache::queued();
            (c.clone(), c)
        } else {
            (views_body::ScanCache::queued(), views_body::ScanCache::queued())
        };
        n.page.slots[page::TREE_TAB] = tabs::Slot::built(views_body::tree(&Settings::default(), a.clone()));
        n.page.slots[page::FILES_TAB] = tabs::Slot::built(views_body::files(&Settings::default(), b.clone()));
        n.page.tree = Some(tree.clone());
        n.page.tree_changed();
        (a, b)
    }

    /// The views of `tabs` made ready: their jobs run, their scans taken.
    fn prepare(n: &mut Next, cache: &Rc<RefCell<views_body::ScanCache>>, tabs: &[usize]) {
        for &tab in tabs {
            n.view_command(&WINDOW, tab, ViewCmd::Layout);
        }
        cache.borrow_mut().run_queued();
        for &tab in tabs {
            n.view_command(&WINDOW, tab, ViewCmd::Layout);
        }
    }

    fn body(n: &mut Next, tab: usize) -> &mut dyn tabs::Body {
        n.page.slots[tab].body().unwrap()
    }

    /// Picks File View's rows `rows` (a click, then Ctrl+clicks), as a picture's run does.
    fn pick_files(n: &mut Next, rows: &[usize]) {
        let l = n.page.lay(WINDOW.w, WINDOW.h);
        let tree = n.page.shown_tree().cloned();
        let (pal, ink) = (n.page.pal, n.page.ink);
        let f = Frame { view: &WINDOW, pal: &pal, ink: &ink, high_contrast: false, icon_face: false, tree: tree.as_ref(), focused: true, whole: None, began: None, volumes: &[], scan_id: 0, scanning: false, filtered: false };
        let pic = Picture { picks: rows.to_vec(), ..Picture::default() };
        body(n, page::FILES_TAB).picture(&pic, l.pane, &f).unwrap();
    }

    #[test]
    fn a_views_command_before_its_rows_are_prepared_is_said_not_dropped() {
        let mut n = next();
        let a = fixture();
        let (cache, _) = with_views(&mut n, &a, true);
        n.page.tab = page::TREE_TAB;
        n.tree_command(&WINDOW, Instant::now(), ViewCmd::ExpandAll);
        assert_eq!(n.page.said.as_deref(), Some(preparing_note(page::TREE_TAB).as_str()));
        n.page.said = None;
        let done = n.view_command(&WINDOW, page::FILES_TAB, ViewCmd::CopyInfo).unwrap();
        assert!(done.preparing && done.copy.is_none());
        assert_eq!(n.page.said.as_deref(), Some(preparing_note(page::FILES_TAB).as_str()));
        // a sort is kept for the rows to come, and nothing is said against it
        n.page.said = None;
        n.page.tab = page::FILES_TAB;
        n.sort_view(&WINDOW, ViewCmd::Sort("Name"), "Name");
        assert_eq!(n.page.said, None);
        prepare(&mut n, &cache, &[page::TREE_TAB]);
        n.page.tab = page::TREE_TAB;
        n.tree_command(&WINDOW, Instant::now(), ViewCmd::ExpandAll);
        assert_eq!(n.page.said, None, "run once the rows are there");
    }

    #[test]
    fn a_command_carried_from_file_view_moves_tree_view_only_when_it_can_and_matches_the_winui_front_end() {
        let a = fixture();
        let now = Instant::now();
        // files biggest first: big.bin 4, v.mp4 6, w.mp4 7, a.txt 2, c.txt 8
        // Select Parent from File View: the file's folder in Tree View, which is shown
        let mut n = next();
        let (cache, _) = with_views(&mut n, &a, true);
        prepare(&mut n, &cache, &[page::TREE_TAB, page::FILES_TAB]);
        n.page.tab = page::FILES_TAB;
        pick_files(&mut n, &[0]);
        n.tree_command(&WINDOW, now, ViewCmd::SelectParent);
        assert_eq!(n.page.tab, page::TREE_TAB);
        assert_eq!(body(&mut n, page::TREE_TAB).primary_node(), Some(3), "big.bin's folder, sub");
        // Shift+F6 from File View with nothing to go back to: the tab and its picks stay
        let mut n = next();
        let (cache, _) = with_views(&mut n, &a, true);
        prepare(&mut n, &cache, &[page::TREE_TAB, page::FILES_TAB]);
        n.page.tab = page::FILES_TAB;
        pick_files(&mut n, &[0, 1]);
        n.tree_command(&WINDOW, now, ViewCmd::ReselectChild);
        assert_eq!(n.page.tab, page::FILES_TAB, "no tab change");
        assert_eq!(body(&mut n, page::FILES_TAB).targets().picked_count, 2, "the marks kept");
        // Expand All on a file (the WinUI front end does nothing): Tree View is left as it was
        n.tree_command(&WINDOW, now, ViewCmd::ExpandAll);
        assert_eq!(body(&mut n, page::TREE_TAB).primary_node(), Some(ROOT), "not carried to the file, its folders not opened");
        assert_eq!(n.page.tab, page::FILES_TAB);
        // a carry Tree View cannot take (its rows not prepared yet): nothing runs on its old row
        let mut n = next();
        let (_, files) = with_views(&mut n, &a, false);
        prepare(&mut n, &files, &[page::FILES_TAB]);
        n.page.tab = page::FILES_TAB;
        pick_files(&mut n, &[0]);
        n.tree_command(&WINDOW, now, ViewCmd::SelectParent);
        assert_eq!(n.page.tab, page::FILES_TAB);
        assert_eq!(n.page.said.as_deref(), Some(preparing_note(page::TREE_TAB).as_str()));
        assert_eq!(body(&mut n, page::TREE_TAB).primary_node(), None, "Tree View was not moved");
    }

    /// A body that calls a close off once, saying why (an Advisor whose Uncompress failed).
    struct CalledOff(Option<String>);
    impl tabs::Body for CalledOff {
        fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
        fn take_said(&mut self) -> Option<String> {
            self.0.take()
        }
    }

    /// Round 6 #8: what a body says when it calls a close off reaches the window's footer
    /// whichever tab is shown.
    #[test]
    fn a_close_a_body_called_off_is_said_whichever_tab_is_shown() {
        let mut n = next();
        n.page.tab = page::SEARCH_TAB;
        n.page.slots[page::FILES_TAB] = tabs::Slot::built(CalledOff(Some("Uncompress didn't finish: the drive is full.".into())));
        assert!(!n.take_background(None).0);
        assert_eq!(n.page.said.as_deref(), Some("Uncompress didn't finish: the drive is full."));
    }

    /// A body that counts the presses it was told to let go of.
    struct Holding(Rc<RefCell<usize>>);
    impl tabs::Body for Holding {
        fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
        fn let_go(&mut self) {
            *self.0.borrow_mut() += 1;
        }
    }

    #[test]
    fn every_lost_press_reaches_the_shown_views_body() {
        // the events the window lets go of every press for (`event` calls `let_go` on each)
        for e in [Event::PressLost { button: Button::Left }, Event::Focus(false), Event::Scale(1.5)] {
            assert!(press::is_lost(&e), "{e:?}");
        }
        let mut n = next();
        let count = Rc::new(RefCell::new(0));
        n.page.slots[page::FILES_TAB] = tabs::Slot::built(Holding(count.clone()));
        n.page.tab = page::FILES_TAB;
        n.let_go_presses();
        assert_eq!(*count.borrow(), 1, "the body's bars and table let go");
        n.page.tab = page::TREE_TAB;
        n.let_go_presses();
        assert_eq!(*count.borrow(), 1, "a body not shown holds no press");
    }

    /// A folder with `keep\a.bin` (100 bytes) and `skip\b.bin` (5000 bytes).
    fn two_folders() -> sprawl_core::local::OwnedDir {
        let dir = temp("skips");
        for (sub, n) in [("keep", 100), ("skip", 5000)] {
            std::fs::create_dir(dir.path().join(sub)).unwrap();
            std::fs::write(dir.path().join(sub).join(format!("{sub}.bin")), vec![b'x'; n]).unwrap();
        }
        dir
    }

    #[test]
    fn the_folders_settings_says_to_skip_are_not_read_by_a_scan_nor_by_a_folder_read_at_start() {
        let dir = two_folders();
        // the list as Settings > Scanning keeps it, parsed by the WinUI front end's own code
        let skips = sprawl_advisor::exclusions::parse(&dir.path().join("skip").display().to_string()).unwrap();
        // the list is read on the worker (the closure), and the read reports on a progress made
        // with it, handed over before the walk
        let shown = Progress::new();
        let (tx, rx) = std::sync::mpsc::channel();
        let list = skips.clone();
        let read = scan_reader(Source::Folder(dir.path().to_path_buf()), move || list, shown.clone(), move |own, _| tx.send(own).unwrap());
        let tree = read().unwrap();
        let own = rx.try_recv().expect("handed over");
        assert!(own.excludes(&dir.path().join("skip").join("skip.bin")) && !Arc::ptr_eq(&own, &shown));
        assert!(!tree.nodes.iter().any(|n| n.name == "skip.bin"), "nothing under the skipped folder");
        assert_eq!(tree.nodes[ROOT].size, 100);
        // with no list, both are read, on the progress shown
        let read = scan_reader(Source::Folder(dir.path().to_path_buf()), Vec::new, shown.clone(), |_, _| panic!("nothing to hand over"));
        assert_eq!(read().unwrap().nodes[ROOT].size, 5100);
        assert!(shown.items() > 0);
        // Stop pressed while the list was being read: no walk
        let stopped = Progress::new();
        let s = stopped.clone();
        let read = scan_reader(Source::Folder(dir.path().to_path_buf()), move || {
            s.cancel();
            Vec::new()
        }, stopped, |_, _| {});
        assert_eq!(read().unwrap_err().kind(), std::io::ErrorKind::Interrupted);
        // Stop pressed as the new progress was handed over: the window passes it on
        let mut n = next();
        n.scan_gen = 3;
        let shown = Progress::new();
        n.page.header.job = Some(Job { subject: dir.path().to_path_buf(), progress: shown.clone(), started: Instant::now() });
        shown.cancel();
        let own = Progress::new();
        n.skipping(2, own.clone(), Vec::new());
        assert!(Arc::ptr_eq(&n.page.header.job.as_ref().unwrap().progress, &shown), "an older scan's is ignored");
        n.skipping(3, own.clone(), Vec::new());
        assert!(own.is_cancelled() && Arc::ptr_eq(&n.page.header.job.as_ref().unwrap().progress, &own));
        // a folder given at start, for Search
        let place = find::scan(dir.path(), &skips).unwrap();
        assert!(place.ix.len() > 1 && (0..place.ix.len() as u32).all(|id| place.ix.name(id) != "skip.bin"));
    }

    /// Delete and Shift+Delete are the Cleaners and Advisor goal boxes' own while one has the
    /// keyboard: never the manual Delete's (1.0.16 took them from the window's boxes only).
    #[test]
    fn the_delete_key_is_a_page_goal_boxs_while_it_has_the_keyboard() {
        let key = |shift: bool| Event::Key(mdshared_ui::host::KeyPress { name: Some(KeyName::Delete), mods: mdshared_ui::keys::Mods { shift, ..Default::default() }, text: None, repeat: false });
        // the Cleaners goal box
        let mut n = next();
        let mut pg = cleaners(false);
        let _ = cleaners_page::tests::draw_for(&mut pg, WINDOW.w, WINDOW.h);
        pg.goal_focused = true;
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(pg);
        n.show_tab_at(Instant::now(), page::CLEANERS_TAB);
        assert_eq!(n.page.focus, Focus::Rows);
        assert_eq!(n.shortcut(&key(false)), None, "the Cleaners goal box's own Delete");
        assert_eq!(n.shortcut(&key(true)), None);
        // the Advisor's "Free at least" box
        let mut n = next();
        let shared = std::rc::Rc::new(std::cell::RefCell::new(cleaners_page::CleanersPage::new()));
        let mut adv = crate::advisor_page::AdvisorPage::new(shared);
        adv.goal_focused = true;
        n.page.slots[page::ADVISOR_TAB] = tabs::Slot::built(adv);
        n.show_tab_at(Instant::now(), page::ADVISOR_TAB);
        assert_eq!(n.page.focus, Focus::Rows);
        assert_eq!(n.shortcut(&key(false)), None, "the Advisor goal box's own Delete");
        assert_eq!(n.shortcut(&key(true)), None);
        // Remembered's preference box likewise
        let mut adv = crate::advisor_page::AdvisorPage::new(std::rc::Rc::new(std::cell::RefCell::new(cleaners_page::CleanersPage::new())));
        adv.pref_focused = true;
        n.page.slots[page::ADVISOR_TAB] = tabs::Slot::built(adv);
        assert_eq!(n.shortcut(&key(false)), None, "the preference box's own Delete");
        // with the box let go, the keys are the window's again
        let mut adv = crate::advisor_page::AdvisorPage::new(std::rc::Rc::new(std::cell::RefCell::new(cleaners_page::CleanersPage::new())));
        adv.goal_focused = false;
        n.page.slots[page::ADVISOR_TAB] = tabs::Slot::built(adv);
        assert_eq!(n.shortcut(&key(false)), Some((Cmd::Delete(false), false)));
    }

    /// A Cleaners page of the tests' own, with a read taken (its reader answers on the
    /// caller's thread), or with the read started and its answer waiting.
    fn cleaners(started: bool) -> cleaners_page::CleanersPage {
        let mut pg = cleaners_page::CleanersPage::new().wired(Some(cleaners_page::tests::ok_reader()), None, None);
        pg.inline = true;
        pg.start_read();
        if !started {
            pg.poll();
        }
        pg
    }

    #[test]
    fn the_cleaners_goal_box_has_its_caret_input_method_timer_and_menu_through_the_window() {
        let mut n = next();
        let mut pg = cleaners(false);
        // drawn once, so the box has its place; the box pressed has the keyboard
        let _ = cleaners_page::tests::draw_for(&mut pg, WINDOW.w, WINDOW.h);
        let goal = pg.geo.goal;
        assert!(goal.w > 0.0);
        pg.goal_focused = true;
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(pg);
        n.show_tab_at(Instant::now(), page::CLEANERS_TAB);
        assert_eq!(n.page.focus, Focus::Rows, "the tab's page has the keyboard");
        // the window keeps its caret blinking there, and its input method by its text
        let mut anim = mdshared_ui::anim::Animator::new();
        assert_eq!(n.body_caret(&mut anim, false, true), Some((goal, true)));
        assert_eq!(n.body_caret(&mut anim, false, false), Some((goal, false)));
        let ime = n.body_ime().expect("the input method by the box");
        assert!(goal.x <= ime.x && ime.right() <= goal.right(), "{ime:?} in {goal:?}");
        // its edge-scroll timer is the page's
        assert_eq!(n.timer_owner(cleaners_page::GOAL_TIMER), Some(page::CLEANERS_TAB));
        assert_eq!(n.timer_owner("filter"), None);
        // the filter box takes the keyboard, or a popup opens: not the page's box then
        n.page.focus = Focus::Filter;
        assert_eq!(n.body_box(false), None);
        n.page.focus = Focus::Rows;
        assert_eq!(n.body_box(true), None);
        // a right-click opens its edit menu: a popup of the page's, which the window draws and
        // gives every event to first; the input method waits while it is open
        let mut gfx = Gfx::new();
        let mut pg = cleaners(false);
        let _ = cleaners_page::tests::draw_for(&mut pg, WINDOW.w, WINDOW.h);
        pg.goal_focused = true;
        pg.right_click_goal(&mut gfx);
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(pg);
        assert!(n.page.slots[page::CLEANERS_TAB].menu_open());
        assert!(n.page.slots[page::CLEANERS_TAB].menu_bounds().is_none(), "the open menu has no placement yet");
        let mut bmp = mdshared_text::Bitmap::new(WINDOW.w as u32, WINDOW.h as u32);
        n.page.paint(&mut Painter::new(&mut bmp, &mut gfx, 1.0), &WINDOW, None);
        let bounds = n.page.slots[page::CLEANERS_TAB].menu_bounds().expect("the host painted and placed the menu");
        assert!(bounds.w > 40.0 && bounds.h > 40.0 && bounds.y < goal.y && bounds.right() <= WINDOW.w, "{bounds:?}");
        assert_eq!(n.body_caret(&mut anim, true, true), None);
        assert_eq!(n.body_ime(), None);
        // another tab: the menu closes
        n.show_tab_at(Instant::now(), page::TREE_TAB);
        assert!(!n.page.slots[page::CLEANERS_TAB].menu_open());
    }

    #[test]
    fn the_file_commands_on_a_tab_with_no_table_say_so_or_act_on_tree_view() {
        let mut n = next();
        n.page.tab = page::CLEANERS_TAB;
        n.copy_info(&WINDOW, |_| panic!("Cleaners has no scan table"));
        assert_eq!(n.page.said.as_deref(), Some(COPY_INFO_REFUSAL));
        // Select Parent from Cleaners acts on Tree View's own row, as from Search
        let a = fixture();
        let (cache, _) = with_views(&mut n, &a, true);
        prepare(&mut n, &cache, &[page::TREE_TAB, page::FILES_TAB]);
        let carried = n.carry_row(&WINDOW, 4);
        assert!(carried.redraw, "Tree View on big.bin");
        n.page.tab = page::CLEANERS_TAB;
        n.tree_command(&WINDOW, Instant::now(), ViewCmd::SelectParent);
        assert_eq!(body(&mut n, page::TREE_TAB).primary_node(), Some(3), "big.bin's folder");
        assert_eq!(n.page.tab, page::TREE_TAB, "shown");
    }

    #[test]
    fn the_tabs_count_takes_a_read_that_came_back_while_its_tab_was_away() {
        let mut n = next();
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(cleaners(true));
        assert_eq!(n.page.tab, page::SEARCH_TAB);
        let mut gfx = Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(WINDOW.w as u32, WINDOW.h as u32);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        n.page.paint(&mut p, &WINDOW, None);
        assert_eq!(n.page.counts[page::CLEANERS_TAB], Some(4));
    }

    #[test]
    fn a_picture_and_a_timed_run_read_none_of_the_users_and_a_window_its_own() {
        let line = |words: &[&str]| args_from(words.iter().map(std::ffi::OsString::from)).unwrap();
        assert_eq!(run_policy(&line(&["--screenshot", "out.png"])), cleaners_page::Policy::SEALED);
        assert_eq!(run_policy(&line(&["--seconds", "3"])), cleaners_page::Policy::SEALED);
        assert_eq!(run_policy(&line(&["--time-first-paint"])), cleaners_page::Policy::SEALED);
        assert_eq!(run_policy(&line(&[])), cleaners_page::Policy::LIVE);
        for a in [line(&["--seconds", "3"]), line(&["--time-first-paint"])] {
            let policy = run_policy(&a);
            assert!(startup_settings(policy, || panic!("sealed startup opened settings")).is_none());
            assert!(find::pending(&[], policy.profile).is_empty());
        }
        assert!(startup_settings(cleaners_page::Policy::LIVE, Settings::default).unwrap().join().is_ok());
    }

    #[test]
    fn window_close_drains_the_latest_cleaners_memory_and_combines_failures() {
        let (pg, saved) = cleaners_page::tests::queued_saves_for_close();
        let mut n = next();
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(pg);
        let writer = SettingsWriter::spawn(|_, _| Err("Couldn't save the settings: denied".into()), |_| {});
        writer.set(PLACE_KEY, "test".into());
        n.writer = Some(writer);
        let mut finished = false;
        n.quit(None, Duration::from_secs(5), |note| {
            let note = note.unwrap();
            assert!(note.contains("Couldn't save the settings: denied"));
            assert!(note.contains("Couldn't save what the Advisor remembers: test failure"));
            let saved = saved.lock().unwrap();
            assert_eq!(saved.len(), 2);
            assert_eq!(saved[1].0.cleaner_ticks, ["app.discord/cache", "app.firefox/startup"]);
            assert_eq!(saved[1].1.cleaner_ticks, ["app.discord/cache"]);
            finished = true;
        });
        assert!(finished);
    }

    #[test]
    fn window_close_reports_expiry_of_the_memory_deadline() {
        let (pg, release) = cleaners_page::tests::blocked_save_for_close();
        let mut n = next();
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(pg);
        n.quit(None, Duration::ZERO, |note| {
            assert!(note.unwrap().contains("The last changes may be unsaved."));
        });
        release.send(()).unwrap();
        n.quit(None, Duration::from_secs(5), |note| assert!(note.is_none()));
    }

    #[test]
    fn the_host_dispatches_the_idle_cleaners_refresh_timer() {
        let now = Instant::now();
        let (pg, ran) = cleaners_page::tests::process_timer_page(now);
        let mut n = next();
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(pg);
        n.page.tab = page::CLEANERS_TAB;
        let mut registered = None;
        n.register_body_timer(|name, at| registered = Some((name.to_owned(), at)));
        let (timer, deadline) = registered.expect("the host registered the Cleaners timer");
        assert_eq!(timer, "cleaners-processes");
        assert!(deadline > now);
        assert!(n.dispatch_body_timer(&timer, deadline, |_| panic!("process timer took the native field route")));
        ran.recv_timeout(Duration::from_secs(2)).unwrap();
    }

    // Shares the real Cleaners page with assertions while delivering the host's body calls.
    struct RoutedCleaners(Rc<RefCell<cleaners_page::CleanersPage>>);

    impl tabs::Body for RoutedCleaners {
        fn paint(&mut self, p: &mut Painter, pane: Rect, f: &Frame) {
            tabs::Body::paint(&mut *self.0.borrow_mut(), p, pane, f);
        }
        fn hides_footer(&self) -> bool { true }
        fn leave(&mut self) { tabs::Body::leave(&mut *self.0.borrow_mut()); }
        fn viewport_changed(&mut self) { tabs::Body::viewport_changed(&mut *self.0.borrow_mut()); }
        fn show_said(&mut self, said: Option<&str>) { tabs::Body::show_said(&mut *self.0.borrow_mut(), said); }
        fn show_refusal(&mut self, reason: &str) { tabs::Body::show_refusal(&mut *self.0.borrow_mut(), reason); }
    }

    #[test]
    fn cleaners_checkbox_works_on_the_first_frame_after_a_tab_switch() {
        use mdshared_ui::anim::{Animator, Clock, ManualClock};

        let run = |motion| {
            let pg = Rc::new(RefCell::new(cleaners_page::tests::page()));
            let mut n = next();
            let mut looks = n.page.looks.clone();
            assert!(looks.set("motion", motion));
            n.page.set_looks(looks);
            n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(RoutedCleaners(pg.clone()));
            let mut bmp = mdshared_text::Bitmap::new(WINDOW.w as u32, WINDOW.h as u32);
            let mut gfx = mdshared_ui::gfx::Gfx::new();
            let clock = ManualClock::new();
            let mut anim = Animator::new();
            n.page.theme_style().apply_motion_policy(&mut anim);
            for (ms, tab) in [(0, page::TREE_TAB), (1, page::CLEANERS_TAB)] {
                clock.set(Duration::from_millis(ms));
                n.show_tab_at(clock.now(), tab);
                anim.begin_frame(clock.now());
                n.page.paint_base(&mut Painter::new(&mut bmp, &mut gfx, 1.0), &WINDOW, Some(&mut anim));
                anim.end_frame();
            }
            let mut pg = pg.borrow_mut();
            let (tick, _) = pg.geo.hits.iter().find(|(_, hit)| matches!(hit, cleaners_page::Hit::AppTick(key) if key == "app.chrome"))
                .expect("the first frame lays out the Chrome checkbox");
            let tick = *tick;
            let (x, y) = (tick.cx(), tick.cy());
            assert!(pg.handle(&Event::Press { x, y, button: Button::Left, clicks: 1 }).2);
            assert!(pg.handle(&Event::Release { x, y, button: Button::Left }).2);
            let ticked = pg.ticked_keys();
            assert!(!ticked.is_empty(), "the click selects Chrome's findings");
            (tick, ticked)
        };
        assert_eq!(run("lively"), run("none"));
    }

    #[test]
    fn the_host_resize_and_tab_return_refuse_a_fresh_click_before_repaint() {
        for resize in [true, false] {
            use cleaners_page::Hit;
            let pg = Rc::new(RefCell::new(cleaners_page::tests::page()));
            let mut n = next();
            n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(RoutedCleaners(pg.clone()));
            let now = Instant::now();
            n.show_tab_at(now, page::CLEANERS_TAB);
            let geometry = cleaners_page::tests::draw_for(&mut pg.borrow_mut(), WINDOW.w, WINDOW.h);
            let tick = geometry.hits.iter().find(|(_, h)| *h == Hit::AppTick("app.chrome".into())).unwrap().0;
            if resize {
                let mut registered = None;
                assert!(n.place_event(&Event::Resize { w: 900.0, h: 560.0 }, now, |name, at| registered = Some((name.to_owned(), at))));
                let (name, at) = registered.expect("resize registered the window-place timer");
                assert_eq!(name, "place");
                assert!(at > now);
            } else {
                n.show_tab_at(now, page::TREE_TAB);
                n.show_tab_at(now, page::CLEANERS_TAB);
            }
            let mut pg = pg.borrow_mut();
            let (x, y) = (tick.cx(), tick.cy());
            pg.handle(&Event::Press { x, y, button: Button::Left, clicks: 1 });
            pg.handle(&Event::Release { x, y, button: Button::Left });
            assert!(pg.ticked_keys().is_empty(), "stale tick, resize={resize}");
        }
    }

    #[test]
    fn an_open_batch_preserves_failures_and_still_tries_every_path() {
        let paths = [PathBuf::from("one"), PathBuf::from("two"), PathBuf::from("three")];
        for failed in [Some(0), Some(1), Some(2), None] {
            let mut called = Vec::new();
            let rows = paths.iter().map(|p| RowPath::new(p.clone(), None)).collect::<Vec<_>>();
            let result = open_rows_with(&rows, |_| row_action::PathAliases::default(), |_| None, |_| Some(false), |_| None, |path| {
                called.push(path.to_path_buf());
                if failed == Some(called.len() - 1) { Err(std::io::Error::other("open failed")) } else { Ok(()) }
            });
            assert_eq!(called, paths);
            let expected = failed.map_or(Ok("Opening three".into()), |i| Err(format!("Couldn't open {}: open failed", paths[i].display())));
            assert_eq!(result, Some(expected));
        }
        assert!(open_rows_with(&[], |_| row_action::PathAliases::default(), |_| None, |_| panic!("no metadata"), |_| None, |_| panic!("nothing to open")).is_none());
    }

    #[test]
    fn an_explorer_spawn_error_reaches_the_mandatory_cleaners_slot() {
        let dir = two_folders();
        let path = dir.path().join("keep");
        let pg = Rc::new(RefCell::new(cleaners_page::tests::page()));
        let mut n = next();
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(RoutedCleaners(pg.clone()));
        n.page.tab = page::CLEANERS_TAB;
        pg.borrow_mut().act(&cleaners_page::Hit::Why("An older Cleaners note.".into()));
        let row = RowPath::new(path.clone(), None);
        let result = open_rows_with(&[row], |_| row_action::PathAliases::default(), |_| None, |p| std::fs::metadata(p).ok().map(|m| m.is_dir()), |_| None, |attempt| {
            assert_eq!(attempt, path);
            Err(std::io::Error::other("fixture Explorer failure"))
        });
        n.worker_note(result.unwrap());
        assert!(pg.borrow().bar_pieces().first().is_some_and(|p|
            p.keep && p.text.contains("fixture Explorer failure")));
    }

    #[test]
    fn delayed_worker_errors_take_the_cleaners_warning_slot() {
        let dir = two_folders();
        let pg = Rc::new(RefCell::new(cleaners_page::tests::page()));
        let mut n = next();
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(RoutedCleaners(pg.clone()));
        n.page.tab = page::CLEANERS_TAB;
        pg.borrow_mut().act(&cleaners_page::Hit::Why("An older Cleaners note.".into()));
        let row = RowPath::new(dir.path().join("gone"), None);
        let gone = open_rows_with(&[row], |_| row_action::PathAliases::default(), |_| None, |p| std::fs::metadata(p).ok().map(|m| m.is_dir()), |_| None, |_| panic!("gone")).unwrap().unwrap_err();
        n.worker_note(Err(gone.clone()));
        assert!(pg.borrow().bar_pieces().first().is_some_and(|p| p.keep && p.text == gone));
        n.worker_note(Err("Couldn't save the settings: denied".into()));
        assert!(pg.borrow().bar_pieces().first().is_some_and(|p| p.keep && p.text == "Couldn't save the settings: denied"));
    }

    #[test]
    fn a_delayed_scan_here_refusal_replaces_the_older_cleaners_note() {
        let pg = Rc::new(RefCell::new(cleaners_page::tests::page()));
        let mut n = next();
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(RoutedCleaners(pg.clone()));
        n.page.tab = page::CLEANERS_TAB;
        let stale = n.ask_scan();
        let current = n.ask_scan();
        pg.borrow_mut().act(&cleaners_page::Hit::Why("An older Cleaners note.".into()));
        assert!(n.scan_here_answer(stale, Err("That folder is gone.".into())).is_none());
        assert!(pg.borrow().bar_pieces().iter().any(|p| p.text == "An older Cleaners note."));
        assert!(n.scan_here_answer(current, Err("That folder is gone.".into())).is_none());
        assert!(pg.borrow().bar_pieces().first().is_some_and(|p| p.keep && p.text == "That folder is gone."));
    }

    #[test]
    fn the_newest_window_refusal_is_mandatory_in_the_cleaners_bar() {
        use cleaners_page::Hit;
        struct PreparingTree;
        impl tabs::Body for PreparingTree {
            fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
            fn command(&mut self, _: ViewCmd, _: Rect, _: &Frame) -> Done {
                Done { preparing: true, ..Done::default() }
            }
        }
        let pg = Rc::new(RefCell::new(cleaners_page::tests::page()));
        let mut n = next();
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(RoutedCleaners(pg.clone()));
        n.page.slots[page::TREE_TAB] = tabs::Slot::built(PreparingTree);
        n.page.tab = page::CLEANERS_TAB;
        pg.borrow_mut().act(&Hit::PartTick("app.chrome/cache".into()));
        pg.borrow_mut().act(&Hit::Why("An older Cleaners note.".into()));
        n.tree_command(&WINDOW, Instant::now(), ViewCmd::ExpandAll);
        let waiting = preparing_note(page::TREE_TAB);
        assert!(pg.borrow().bar_pieces().first().is_some_and(|p| p.keep && p.text == waiting));
        n.copy_info(&WINDOW, |_| panic!("Cleaners has no scan table"));
        let mut gfx = Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(900, 560);
        let view = View { w: 900.0, h: 560.0, ..WINDOW };
        n.page.paint(&mut Painter::new(&mut bmp, &mut gfx, 1.0), &view, None);
        let pg = pg.borrow();
        let pieces = pg.bar_pieces();
        assert!(pieces[0].keep && pieces[0].text == COPY_INFO_REFUSAL);
        assert!(pg.geo.bar_message.0.starts_with(COPY_INFO_REFUSAL));
        assert!(pg.geo.bar_message.0.contains("takes time to get back"));
        assert!(!pg.geo.bar_message.0.contains("older Cleaners"));
        assert!(!pg.geo.bar_message.0.contains(&waiting));
    }

    #[test]
    fn a_scan_held_for_its_filtered_view_is_not_advised_on() {
        let mut n = next();
        // the Advisor of a picture's run (its report made on the window's thread, sealed)
        let mut adv = crate::advisor_page::AdvisorPage::new(std::rc::Rc::new(std::cell::RefCell::new(cleaners_page::CleanersPage::new())));
        adv.picture = true;
        n.page.slots[2] = tabs::Slot::built(adv);
        n.page.tab = 2;
        n.page.tree = Some(crate::clean_flow::tests::tree());
        n.page.began = Some(std::time::SystemTime::now());
        // a new scan held for the filter box's view of it: no view on screen yet
        n.page.held = true;
        let mut gfx = Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(WINDOW.w as u32, WINDOW.h as u32);
        for _ in 0..2 {
            n.page.paint(&mut Painter::new(&mut bmp, &mut gfx, 1.0), &WINDOW, None);
        }
        assert_eq!(n.page.counts[2], None, "no advice under a filter, even before its view is there");
        // the filter cleared: the same scan is looked at
        n.page.held = false;
        for _ in 0..2 {
            n.page.paint(&mut Painter::new(&mut bmp, &mut gfx, 1.0), &WINDOW, None);
        }
        assert!(n.page.counts[2].is_some());
    }

    #[test]
    fn the_first_filter_on_a_scan_counts_as_filtered_until_its_view_lands() {
        let mut n = next();
        let mut adv = crate::advisor_page::AdvisorPage::new(std::rc::Rc::new(std::cell::RefCell::new(cleaners_page::CleanersPage::new())));
        adv.picture = true;
        n.page.slots[2] = tabs::Slot::built(adv);
        n.page.tab = 2;
        let whole = crate::clean_flow::tests::tree();
        n.page.tree = Some(whole.clone());
        n.page.began = Some(std::time::SystemTime::now());
        let mut gfx = Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(WINDOW.w as u32, WINDOW.h as u32);
        // a filter typed on the scan on screen, before the Advisor looked at it: its view is
        // being made, and the views keep the whole scan meanwhile
        n.page.filter.field_mut().set_text("*.mp4");
        n.apply_filter(false);
        assert!(n.page.filtered.is_none() && n.page.filtering.is_some());
        assert!(n.page.shown_tree().is_some_and(|t| Arc::ptr_eq(t, &whole)));
        // the Advisor shown meanwhile: no advice made of the whole scan under the filter
        for _ in 0..2 {
            n.page.paint(&mut Painter::new(&mut bmp, &mut gfx, 1.0), &WINDOW, None);
        }
        assert_eq!(n.page.counts[2], None, "no advice while the filter is being made");
        // its view lands: still filtered
        n.filtered("*.mp4".into(), whole.clone(), sprawl_core::filter_tree(&whole, "*.mp4"));
        n.page.paint(&mut Painter::new(&mut bmp, &mut gfx, 1.0), &WINDOW, None);
        assert_eq!(n.page.counts[2], None);
        // the box emptied: the whole scan is advised on again
        n.page.filter.field_mut().set_text("");
        n.apply_filter(false);
        for _ in 0..2 {
            n.page.paint(&mut Painter::new(&mut bmp, &mut gfx, 1.0), &WINDOW, None);
        }
        assert!(n.page.counts[2].is_some());
    }

    #[test]
    fn window_close_waits_for_the_advisors_memory_saves_through_the_cleaners_tab() {
        // an uncompress's save in flight and a stopped clean-up's queued behind it, each slow
        let (adv, tab, saved) = crate::advisor_page::tests::closing_with_saves_in_flight();
        let mut n = next();
        n.page.slots[2] = tabs::Slot::built(adv);
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(tab);
        let mut said = Some(Some("not called".to_string()));
        n.quit(None, Duration::from_secs(5), |note| said = Some(note));
        assert_eq!(said, Some(None), "both saves landed, nothing to say");
        let saved = saved.lock().unwrap();
        let last = &saved.last().expect("the memory was written before the window went").0;
        assert!(last.compressed.is_empty(), "the uncompress's change is in what was saved last");
        assert_eq!(saved.len(), 2, "and the clean-up's, queued behind it, was written too");
    }

    /// A body for the window's tests: a review sheet open, or a clean-up running, as asked.
    struct Busy {
        sheet: bool,
        running: bool,
    }

    impl tabs::Body for Busy {
        fn paint(&mut self, _: &mut Painter, _: Rect, _: &tabs::Frame) {}
        fn file_op_running(&self) -> bool {
            self.running
        }
        fn sheet_open(&self) -> bool {
            self.sheet
        }
    }

    /// Settings' Keep list is the Advisor's memory's, read when Settings opens; an Add there is
    /// written before the page says so, and from then on the window's Delete takes it into
    /// what it keeps (as a clean-up does: both read the Keep list as it is now).
    #[test]
    fn a_keep_added_in_settings_is_written_at_once_and_the_delete_keeps_it() {
        let mut d = std::env::temp_dir().join(format!("sprawl-next-keep-settings-{}", std::process::id()));
        let _cleanup = crate::TestCleanup::isolate(&mut d);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Photos")).unwrap();
        let saved: std::sync::Arc<std::sync::Mutex<Vec<sprawl_advisor::memory::Memory>>> = Default::default();
        let s = saved.clone();
        let sink: cleaners_page::Sink = std::sync::Arc::new(move |mine: &sprawl_advisor::memory::Memory, _: &sprawl_advisor::memory::Memory| {
            s.lock().unwrap().push(mine.clone());
            Ok(mine.clone())
        });
        let mut cl = cleaners_page::CleanersPage::with_policy(cleaners_page::Policy { persist: true, profile: true }).wired(None, Some(sink), None).unread();
        cl.take_memory(Some(Ok(sprawl_advisor::memory::Memory::fresh())));
        let shared = std::rc::Rc::new(std::cell::RefCell::new(cl));
        let mut n = next();
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(crate::advisor_page::CleanersTab(shared.clone()));
        // the window's own: what Settings shows of the Keep list is read from the memory
        assert!(n.open_settings_section(sprawl_shell::prefs::Sec::Cleaning, true, |_| settings_data::Env::default()));
        assert_eq!(n.settings_open.as_ref().unwrap().draft.env.kept, Some(Vec::new()));
        let typed = d.join("Photos").display().to_string();
        n.route_settings_outcome(&WINDOW, settings_page::Outcome::Keep(tabs::KeepEdit::Add(typed)), |_, effect| assert_eq!(effect, settings_page::Outcome::Redraw));
        let kept = sprawl_advisor::memory::keep_path(&d.join("Photos")).unwrap();
        assert_eq!(saved.lock().unwrap().last().map(|m| m.kept_paths()), Some(vec![kept.clone()]), "written before the page says so");
        let sp = n.settings_open.as_ref().unwrap();
        assert_eq!(sp.draft.env.kept, Some(vec![kept.display().to_string()]));
        assert_eq!(sp.note().map(|(t, bad)| (t.to_string(), bad)), Some((format!("Added {} to the Keep list.", kept.display()), false)));
        assert_eq!(n.delete_scene().kept, vec![kept.clone()], "the window's Delete keeps it from now on");
        // Remove: off at once, and said
        n.route_settings_outcome(&WINDOW, settings_page::Outcome::Keep(tabs::KeepEdit::Remove(kept.clone())), |_, _| {});
        assert_eq!(saved.lock().unwrap().last().map(|m| m.kept_paths().len()), Some(0));
        assert_eq!(n.settings_open.as_ref().unwrap().draft.env.kept, Some(Vec::new()));
        let _ = std::fs::remove_dir_all(&d);
    }

    thread_local! {
        /// What Settings' Put back handed the restore: the file, the part, the record.
        static PUT_BACK_SEEN: RefCell<Vec<(PathBuf, Option<String>, sprawl_advisor::regclean::BackupRecord)>> = const { RefCell::new(Vec::new()) };
    }

    fn put_back_seeing(path: &Path, part: Option<&str>, shown: &sprawl_advisor::regclean::BackupRecord) -> Result<sprawl_advisor::regclean::Restored, String> {
        PUT_BACK_SEEN.with(|s| s.borrow_mut().push((path.to_path_buf(), part.map(str::to_string), shown.clone())));
        Ok(sprawl_advisor::regclean::Restored { written: 2, ..Default::default() })
    }

    /// The window with Settings open on Cleaning over six stand-in registry backups, and the
    /// Advisor and Cleaners tabs over one shared Cleaners page of a run that writes (`writes`),
    /// whose Put back restores through a stand-in that writes nothing.
    fn put_back_window(writes: bool) -> (Next, Rc<RefCell<cleaners_page::CleanersPage>>) {
        let mut n = next();
        let policy = if writes { cleaners_page::Policy { persist: true, profile: false } } else { cleaners_page::Policy::SEALED };
        let shared = Rc::new(RefCell::new(cleaners_page::CleanersPage::with_policy(policy)));
        shared.borrow_mut().flow.restore_with = Some(put_back_seeing);
        n.read_backups = || settings_data::demo_backups(2);
        n.page.slots[2] = tabs::Slot::built(crate::advisor_page::AdvisorPage::new(shared.clone()));
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(crate::advisor_page::CleanersTab(shared.clone()));
        let env = || {
            let mut e = settings_data::Env::demo();
            e.backups = Some(settings_data::demo_backups(6));
            e
        };
        assert!(n.open_settings_section(sprawl_shell::prefs::Sec::Cleaning, true, |_| env()));
        PUT_BACK_SEEN.with(|s| s.borrow_mut().clear());
        (n, shared)
    }

    fn route(n: &mut Next, out: settings_page::Outcome) {
        n.route_settings_outcome(&WINDOW, out, |_, effect| assert_eq!(effect, settings_page::Outcome::Redraw));
    }

    fn put_back_note(n: &Next) -> Option<String> {
        n.settings_open.as_ref().and_then(|sp| sp.note().map(|(t, _)| t.to_string()))
    }

    /// 1.0.16 refuses Put back in a run that writes nothing (its screenshot mode), and so does a
    /// picture's or a timed run here: no question, no restore.
    #[test]
    fn settings_put_back_writes_nothing_in_a_run_that_writes_nothing() {
        let (mut n, _) = put_back_window(false);
        route(&mut n, settings_page::Outcome::AskPutBack(0));
        assert_eq!(put_back_note(&n).as_deref(), Some(sprawl_shell::reg_backups::WRITES_NOTHING));
        assert!(n.settings_open.as_ref().unwrap().asking().is_none());
        let offer = sprawl_shell::reg_backups::offer(Some(&settings_data::demo_backups(1)), 0, None).unwrap();
        route(&mut n, settings_page::Outcome::PutBack(offer));
        assert_eq!(put_back_note(&n).as_deref(), Some(sprawl_shell::reg_backups::WRITES_NOTHING));
        assert!(PUT_BACK_SEEN.with(|s| s.borrow().is_empty()), "nothing restored");
    }

    /// The shared Cleaners page refuses on its own too: a sealed run's restores nothing, whoever
    /// asks it.
    #[test]
    fn a_sealed_cleaners_page_puts_nothing_back_from_settings() {
        let mut cl = cleaners_page::CleanersPage::with_policy(cleaners_page::Policy::SEALED);
        cl.flow.restore_with = Some(put_back_seeing);
        PUT_BACK_SEEN.with(|s| s.borrow_mut().clear());
        let offer = sprawl_shell::reg_backups::offer(Some(&settings_data::demo_backups(1)), 0, None).unwrap();
        let answer = cl.settings_put_back(&offer, None);
        assert_eq!((answer.said.as_str(), answer.restored), (sprawl_shell::reg_backups::WRITES_NOTHING, None));
        assert!(PUT_BACK_SEEN.with(|s| s.borrow().is_empty()) && !cl.flow.remake_advisor);
    }

    /// The press is refused while a scan or another file operation runs (1.0.16's
    /// `registry_put_back_refusal`), and the answer is asked again: something that started while
    /// the question was open refuses it too, and nothing is restored.
    #[test]
    fn settings_put_back_is_refused_while_anything_runs() {
        let (mut n, shared) = put_back_window(true);
        n.page.header.job = Some(Job { subject: PathBuf::from(r"C:\Fixture"), progress: Progress::new(), started: Instant::now() });
        route(&mut n, settings_page::Outcome::AskPutBack(0));
        assert_eq!(put_back_note(&n).as_deref(), Some("A scan is running. Put back can wait until it ends."));
        assert!(n.settings_open.as_ref().unwrap().asking().is_none());
        n.page.header.job = None;
        n.updater.applying = true;
        route(&mut n, settings_page::Outcome::AskPutBack(0));
        assert_eq!(put_back_note(&n).as_deref(), Some("An update is being applied. Put back can wait until it ends."));
        assert!(n.settings_open.as_ref().unwrap().asking().is_none());
        n.updater.applying = false;
        route(&mut n, settings_page::Outcome::AskPutBack(0));
        assert!(n.settings_open.as_ref().unwrap().asking().is_some(), "nothing runs: the question");
        // an uncompress started while it was open
        shared.borrow_mut().flow.file_op = true;
        let offer = sprawl_shell::reg_backups::offer(Some(&settings_data::demo_backups(1)), 0, None).unwrap();
        route(&mut n, settings_page::Outcome::PutBack(offer));
        assert_eq!(put_back_note(&n).as_deref(), Some("Another file operation is running. Put back can wait until it ends."));
        assert!(PUT_BACK_SEEN.with(|s| s.borrow().is_empty()), "nothing restored");
        assert_eq!(listed(&n), 6, "nothing ran: the list the page had stays");
        assert!(!shared.borrow().flow.remake_advisor && !shared.borrow().flow.remake_cleaners);
    }

    /// The answer Put back goes through the Cleaners tab's shared restore (the result's Put
    /// back's own), with the file the question named in Sprawl's backup folder, its part and the
    /// record it counted; what it did is said, and both tabs read the registry again.
    #[test]
    fn settings_put_back_restores_the_backup_asked_about_through_the_shared_restore() {
        let (mut n, shared) = put_back_window(true);
        let first = settings_data::demo_backups(1).remove(0);
        let offer = sprawl_shell::reg_backups::offer(Some(std::slice::from_ref(&first)), 0, None).unwrap();
        route(&mut n, settings_page::Outcome::PutBack(offer));
        let seen = PUT_BACK_SEEN.with(|s| std::mem::take(&mut *s.borrow_mut()));
        let dir = sprawl_advisor::regclean::backup_dir().unwrap();
        assert_eq!(seen, vec![(dir.join(first.path.file_name().unwrap()), Some(first.part.clone()), first.record.clone())]);
        assert_eq!(put_back_note(&n).as_deref(), Some("Put back 2 values in Typed paths in the address bar. Values written since stay."));
        assert!(shared.borrow().flow.remake_advisor && shared.borrow().flow.remake_cleaners);
        assert_eq!(listed(&n), 2, "the restore ran: the list is the one read again");
    }

    /// What the window's Put back says names a few changed lists and counts the rest, so the
    /// bar shows all of it, to its last sentence.
    #[test]
    fn settings_put_back_names_a_few_changed_lists() {
        fn many_lists(_: &Path, _: Option<&str>, _: &sprawl_advisor::regclean::BackupRecord) -> Result<sprawl_advisor::regclean::Restored, String> {
            Ok(sprawl_advisor::regclean::Restored { written: 1, lists_changed: (0..9).map(|i| format!(r"Software\X\RecentDocs\.e{i}")).collect(), ..Default::default() })
        }
        let (mut n, shared) = put_back_window(true);
        shared.borrow_mut().flow.restore_with = Some(many_lists);
        let offer = sprawl_shell::reg_backups::offer(Some(&settings_data::demo_backups(1)), 0, None).unwrap();
        route(&mut n, settings_page::Outcome::PutBack(offer));
        let said = put_back_note(&n).unwrap();
        assert!(said.contains("(.e0, .e1, .e2 and 6 more)."), "{said}");
        assert!(said.ends_with("so its Put back is still offered."));
    }

    fn listed(n: &Next) -> usize {
        n.settings_open.as_ref().and_then(|sp| sp.draft.env.backups.as_ref()).map_or(0, Vec::len)
    }

    #[test]
    fn settings_dont_open_over_a_review_sheet() {
        let mut n = next();
        n.page.tab = 2;
        n.page.slots[2] = tabs::Slot::built(Busy { sheet: true, running: false });
        assert!(!n.open_settings_section(sprawl_shell::prefs::Sec::General, true, |_| settings_data::Env::demo()) && n.settings_open.is_none());
        assert_eq!(n.page.said.as_deref(), Some(settings_host::SETTINGS_OVER_REVIEW));
        // the sheet closed: Settings opens
        n.page.slots[2] = tabs::Slot::built(Busy { sheet: false, running: false });
        assert!(n.open_settings_section(sprawl_shell::prefs::Sec::General, true, |_| settings_data::Env::demo()) && n.settings_open.is_some());
    }

    #[test]
    fn no_scan_and_no_windows_menu_while_a_clean_up_or_an_uncompress_runs() {
        let mut n = next();
        let folder = std::env::temp_dir();
        assert!(n.windows_menu_may(&folder, false, 1), "nothing runs: the menu may open");
        // the real pages say a clean-up runs whichever tab shows
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(Busy { sheet: false, running: true });
        // a scan isn't started, nor queued behind one reading
        assert_eq!(n.begin_scan(Source::Folder(folder.clone())), None);
        assert!(n.page.header.job.is_none() && n.pending.is_none());
        assert_eq!(n.page.said.as_deref(), Some("A file operation is running: scan again when it has finished."));
        assert!(!n.windows_menu_may(&folder, false, 1));
        assert_eq!(n.page.said.as_deref(), Some("A clean-up or file operation is running: the Windows menu is back when it has finished."));
    }

    #[test]
    fn a_clean_ups_rescans_go_only_into_the_scan_it_ran_on() {
        // a clean-up that ran on scan 5 took a.bin; what it changed comes in between events
        let shared = std::rc::Rc::new(std::cell::RefCell::new(cleaners_page::CleanersPage::new()));
        let mut n = next();
        n.page.slots[2] = tabs::Slot::built(crate::advisor_page::AdvisorPage::new(shared.clone()));
        let t = tree_of(&[("a.bin", 0, 10, false), ("b.bin", 0, 20, false)]);
        let gone = t.root_path.join("a.bin");
        let began = std::time::SystemTime::now();
        let ran = |n: &mut Next, scan: u64| {
            n.page.tree = Some(Arc::new(t.clone()));
            n.page.began = Some(began);
            n.page.scan_id = scan;
            let mut cl = shared.borrow_mut();
            cl.flow.run_scan = Some(5);
            cl.flow.rescans = vec![(gone.clone(), None)];
            drop(cl);
            assert!(!n.take_background(None).0);
            n.page.tree.as_ref().unwrap().nodes[0].size
        };
        assert_eq!(ran(&mut n, 5), 20, "into the scan it ran on");
        // another scan that began at the same moment (a CSV's file time can make two equal):
        // it keeps its own reading
        assert_eq!(ran(&mut n, 6), 30);
        assert_eq!(ran(&mut n, 0), 30, "nor into no scan");
    }
}
