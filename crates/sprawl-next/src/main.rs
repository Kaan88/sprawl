//! Sprawl on the mdshared-ui toolkit: the port's front end (docs/plans/plan-port-mdshared.md).
//! The window is built round the pages: the title row, the menu bar with every command of the
//! WinUI front end, the three header cards with the drive picker and Scan, the tab row with the
//! filter box, the footer and the row menu. Every page is built: Search, Tree View, File View,
//! the Advisor and Cleaners. It opens on Search.
//!
//! ```text
//! sprawl-next [<folder>...] [--query <text>]   the window; each folder is read and searched,
//!                                              with the box holding the text given
//! sprawl-next --time-first-paint [<folder>...] prints the time from the process's creation to
//!                                              the first frame on screen, and exits
//! sprawl-next --screenshot <out.png> [<folder>...] [--query <text>] [--dark | --light]
//!             [--scale <n>] [--size <w>x<h>] [--tab <n>] [--menu <title>[:<downs>]]
//!             [--by-pointer] [--columns-menu] [--hide <column>] [--scan <folder>]
//!             [--filter <text>] [--no-header] [--drive-list] [--row-menu <row>]
//!             [--pick <row>] [--focus filter]
//!             [--settings <section> [--group <n>] [--find <text>]]
//!             [--cleaners <step>...]           (with --tab 3: see CleanersPage::picture_steps)
//!             [--advisor <step>...]            (with --tab 2: see AdvisorPage::picture_steps)
//!                                              draws the window into a picture, with no window
//! sprawl-next --seconds <n>                    closes itself after n seconds (a smoke run,
//!                                              which writes no settings)
//! ```
//!
//! `MDSHARED_BACKGROUND=1` keeps the window behind the others and never gives it the keyboard,
//! for runs nobody watches. With no folder given, the newest saved scans are searched, as the
//! WinUI front end's Search tab does when no scan is on screen.
//!
//! The model is plain state ([`page::Page`]); `draw` paints from it and `event` changes it, as
//! the toolkit's docs/PORTING.md asks. Workers (a scan, reading a place, one search, the filter,
//! the drives, the settings writer, a CSV export, a dialog) reach the loop only through the host's
//! proxy. Nothing runs before the first frame but reading the settings file: the drives are
//! asked for once that frame is on screen, and a scan starts only when asked.
//!
//! What it writes: settings of its own in Sprawl's settings file (the window's place
//! `nextWindow`, the results table's columns `nextSearchColumns`) and the two switches it
//! shares with the WinUI front end (`oHeader`, `oAuto`), through Sprawl's own settings code,
//! which keeps every other line; a CSV export when asked; and, on its Save, the Settings page's
//! keys, through the page's draft's store. A `--screenshot`, `--time-first-paint` or `--seconds`
//! run writes no settings (pictures of Settings use the store that never writes), and a
//! `--screenshot` or `--seconds` with no value is refused rather than opening a window that would.
//!
//! What deletes: only the clean-up the Advisor and Cleaners share (`clean_flow`), started by the
//! review sheet's red button after 1.0.16's gates, and the Advisor's Uncompress and the result's
//! Put back, which undo a compress or a registry part; each after its own question. A clean-up
//! that runs keeps the window awake, brings the scan up to date when it ends, and a close is
//! asked about first (stopped after the item in hand, then the window closes).
//!
//! Deliberately not here: the Delete and Move commands, a wipe, updates, elevation (those menu
//! rows are greyed), and the map.

#![windows_subsystem = "windows"]

mod advisor_draw;
mod advisor_page;
mod clean_flow;
mod cleaners_draw;
mod cleaners_page;
mod clock;
mod file_view;
mod find;
mod flow_draw;
mod header;
mod kit;
mod listing;
mod look;
mod map;
mod map_draw;
mod map_bench;
mod map_host;
mod map_shot;
mod menus;
mod page;
mod question;
mod rowmenu;
mod tabs;
mod tree_view;
mod views_body;
// The Settings page's model and forms have items only its tests and the hosting's later
// steps use.
#[allow(dead_code)]
mod settings_data;
mod settings_host;
#[allow(dead_code)]
mod settings_page;
#[allow(dead_code)]
mod settings_rows;
#[allow(dead_code)]
mod settings_theme;
mod winicon;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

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
use sprawl_shell::settings::Settings;
use sprawl_shell::shellmenu::{self, Shown};
use sprawl_shell::tables_logic::{filter_step, FilterStep};

use find::{Hits, Pending, Place};
use header::{Job, Scanned};
use menus::Cmd;
use page::{caption, Focus, Hover, Page, View};
use rowmenu::{RowCmd, RowMenu, Surface, Target};
use tabs::{Done, Frame, Picture, Took, ViewCmd};

/// The settings key of the window's place, as the toolkit's `window_state` writes it. A key
/// of this front end's own: the WinUI front end's `window` holds another form.
const PLACE_KEY: &str = "nextWindow";
/// How long the tab row's line slides, with room to spare (the toolkit's move is 167 ms).
const TAB_SLIDE: Duration = Duration::from_millis(400);
/// How long the filter box waits after a keystroke before it filters.
const FILTER_WAIT: Duration = Duration::from_millis(250);
/// At most this many results open (Open) or show in Explorer at once, as the WinUI front end's.
const MAX_OPEN: usize = 10;
/// The Windows menu's switch as administrator, and its name (the WinUI front end's admin.rs).
const SHELL_MENU_KEY: &str = "adminShellMenu";
const SHELL_MENU_WHAT: &str = "The Windows menu";
/// The footer's tip after a folder walk, the WinUI front end's.
const ADMIN_TIP: &str = "Tip: Options > Restart as Administrator reads the MFT directly, which is much faster on big drives.";

/// One of Windows' dialogs that pick what to scan (Select Folder, Open CSV) is open: one at a
/// time, whichever it is ([`DialogTurn`]).
static DIALOG: AtomicBool = AtomicBool::new(false);

/// The turn to open a dialog: taken while none is open (this window's own, or one of the
/// toolkit's), given back when dropped, which the dialog's thread does when it closes.
struct DialogTurn;

impl DialogTurn {
    fn take() -> Option<DialogTurn> {
        (!platform::dialog_open() && !DIALOG.swap(true, Ordering::SeqCst)).then_some(DialogTurn)
    }
}

impl Drop for DialogTurn {
    fn drop(&mut self) {
        DIALOG.store(false, Ordering::SeqCst);
    }
}

/// What a worker thread tells the loop.
pub(crate) enum Msg {
    /// The system's light or dark setting may have changed (the settings portal on Linux).
    Theme,
    /// A place is being read: its name meanwhile.
    Reading(String),
    /// A place was read, or could not be: its name while reading, and the result.
    Place(String, Result<Place, String>),
    /// A search's answer.
    Hits(Hits),
    /// The drives, and the free space of the first one's volume.
    Drives(Vec<Drive>, Option<(u64, u64)>),
    /// Scan number `gen` reports on this progress from now on: one made with the folders it
    /// skips, read on its worker.
    Skipping(u64, Arc<Progress>),
    /// Scan number `gen` ended: its tree, or why there is none.
    Scanned(u64, std::io::Result<Tree>),
    /// The filter box's view of the scan: its pattern, the tree it was made from, the result.
    Filtered(String, Arc<Tree>, Tree),
    /// A folder (or a CSV file) was picked in Windows' dialog opened for scan request `ask`
    /// ([`Next::ask_scan`]); None when it was cancelled.
    Picked(u64, Option<Source>),
    /// A worker's status line or refusal (such as a CSV export's result).
    Said(Result<String, String>),
    /// The free space of the volume `subject` is on, read on a worker for the header's request
    /// number `asked`: (total, free) bytes.
    Space(PathBuf, u64, Option<(u64, u64)>),
    /// "Scan here", scan request `ask`: the folder of the row it was asked on, worked out on a
    /// worker; None when it is gone.
    ScanHere(u64, Option<PathBuf>),
    /// A worker finished the scan the views show (nothing to carry: the views take it from
    /// their cache when they are drawn).
    Prepared,
    HistoryReady,
}

/// What a secondary press on a Search result opens ([`Next::search_menu`]).
#[derive(Debug, PartialEq)]
enum SearchMenu {
    /// Explorer's own menu for the result's path, with the count of results picked.
    Windows(PathBuf, usize),
    /// The row menu, on these results.
    Rows(Target),
}

/// What a scan reads.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Source {
    Folder(PathBuf),
    Csv(PathBuf),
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
    proxy: Option<Proxy<Msg>>,
    /// The settings file being read, on a thread started first thing in `main` so the read
    /// runs beside the making of the window; taken when the window exists.
    settings: Option<std::thread::JoinHandle<Settings>>,
    /// The folders given on the command line, read once the window exists.
    folders: Vec<PathBuf>,
    /// The newest search asked for, and its cancel flag.
    gen: u64,
    cancel: Arc<AtomicBool>,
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
    /// When the tab was last changed: the line under the tabs slides for a moment after.
    tab_moved: Option<Instant>,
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
    /// The Settings page while it is open (built when opened, dropped when left), the title the
    /// window had, and the light or dark pick in force (an index of `THEME_CHOICES`).
    settings_open: Option<Box<settings_page::SettingsPage>>,
    title_before: Option<String>,
    mode: usize,
    /// The newest scan started, and the one asked for while another was stopping.
    scan_gen: u64,
    pending: Option<Source>,
    /// The newest scan request ([`ask_scan`](Self::ask_scan)): an answer worked out on a worker
    /// for an older one (a folder looked up, a dialog) starts nothing.
    scan_ask: u64,
    /// The status line of the last scan that came on screen ("Scan complete in ..."), said again
    /// when its whole is shown again after a filter.
    scan_line: Option<String>,
    /// The CSV export being written, if one is: one at a time, and waited for at close.
    export: Option<std::thread::JoinHandle<()>>,
    /// The thread that writes the settings, once one was written.
    writer: Option<SettingsWriter>,
    /// When the map last moved on (its animation's clock).
    map_dt: Instant,
    /// The map's composition layer was asked for (once).
    map_layer_tried: bool,
    /// `--map-times`: the map's measuring run.
    bench: Option<Box<map_bench::Bench>>,
}

/// A request to the settings writer.
enum SettingsJob {
    Set(&'static str, String),
    /// Answer on this once everything asked for before is written: whether it all was (the
    /// last failure since the flush before, when one was not).
    Flush(Answer),
    /// A write of its own (the Settings page's Save), run in its turn: everything asked for
    /// before it is written first, and nothing asked for after it is written before it. It
    /// answers its asker itself.
    Write(Box<dyn FnOnce() + Send>),
}

/// Where a flush of the settings writer is answered.
type Answer = std::sync::mpsc::Sender<Result<(), String>>;

/// The one thread that writes this window's settings, in the order they were asked for. What
/// has queued up while it wrote is written together, a key's newest value winning, through
/// `save`; what `save` says went wrong goes to `report` (the footer), and to the next flush.
/// The Settings page's Save is written by it too ([`write_now`](Self::write_now)), in its turn.
#[derive(Clone)]
struct SettingsWriter {
    tx: std::sync::mpsc::Sender<SettingsJob>,
}

impl SettingsWriter {
    fn spawn(mut save: impl FnMut(&[(&'static str, String)]) -> Result<(), String> + Send + 'static, report: impl Fn(String) + Send + 'static) -> SettingsWriter {
        let (tx, rx) = std::sync::mpsc::channel::<SettingsJob>();
        std::thread::spawn(move || {
            let mut failed: Option<String> = None;
            // writes what has gathered, if anything has: a failure is said and kept for the flush
            let mut write = |batch: &mut Vec<(&'static str, String)>, failed: &mut Option<String>| {
                if !batch.is_empty() {
                    if let Err(why) = save(batch) {
                        report(why.clone());
                        *failed = Some(why);
                    }
                    batch.clear();
                }
            };
            while let Ok(first) = rx.recv() {
                let (mut batch, mut done): (Vec<(&'static str, String)>, Vec<Answer>) = (Vec::new(), Vec::new());
                for job in std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok())) {
                    match job {
                        SettingsJob::Set(key, value) => match batch.iter_mut().find(|(k, _)| *k == key) {
                            Some(kept) => kept.1 = value,
                            None => batch.push((key, value)),
                        },
                        SettingsJob::Flush(answer) => done.push(answer),
                        SettingsJob::Write(job) => {
                            write(&mut batch, &mut failed);
                            job();
                        }
                    }
                }
                write(&mut batch, &mut failed);
                if !done.is_empty() {
                    let answer = failed.take().map_or(Ok(()), Err);
                    for to in done {
                        let _ = to.send(answer.clone());
                    }
                }
            }
        });
        SettingsWriter { tx }
    }

    /// `key` is to be `value`.
    fn set(&self, key: &'static str, value: String) {
        let _ = self.tx.send(SettingsJob::Set(key, value));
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

    /// Writes `staged` with `save`, in its turn after everything asked for before, and waits for
    /// it at most `most`: the settings as written (a list another window changed meanwhile
    /// holds both windows' items), or why they were not.
    fn write_now(&self, mut staged: Settings, save: impl FnOnce(&mut Settings) -> std::io::Result<()> + Send + 'static, most: Duration) -> Result<Settings, String> {
        let (answer, done) = std::sync::mpsc::channel();
        let job = move || {
            let _ = answer.send(save(&mut staged).map(|()| staged).map_err(|e| format!("Couldn't save the settings: {e}")));
        };
        let stopped = || "Sprawl's settings writer stopped, so the settings weren't saved.".to_string();
        self.tx.send(SettingsJob::Write(Box::new(job))).map_err(|_| stopped())?;
        match done.recv_timeout(most) {
            Ok(answer) => answer,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(format!("Saving the settings took longer than {} seconds, so they may not have been saved: press Save again.", most.as_secs())),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(stopped()),
        }
    }
}

/// The settings writer's `save`: the keys written into Sprawl's settings file through Sprawl's
/// own settings code, which reads the file again under its lock and changes only these keys.
/// A file that cannot be read is left alone, and said so. The file's `settingsSchema` is not
/// stamped from here: this front end does not run the WinUI front end's Search-drive migration,
/// which a stamp would tell it had been done (`Settings::save_unstamped`).
fn save_settings_file(batch: &[(&'static str, String)]) -> Result<(), String> {
    save_settings_with(batch, Settings::load(), Settings::save_unstamped)
}

/// [`save_settings_file`] with the settings as read (`s`) and the save given (the user's file;
/// a test's temp file).
fn save_settings_with(batch: &[(&'static str, String)], mut s: Settings, save: impl FnOnce(&mut Settings) -> std::io::Result<()>) -> Result<(), String> {
    if let Some(why) = s.unreadable() {
        return Err(format!("Settings couldn't be read ({why}), so this change wasn't saved."));
    }
    // a file the readers would refuse is never written (the WinUI front end's saves do not ask)
    s.check_writes();
    for (key, value) in batch {
        s.set(key, value.clone());
    }
    save(&mut s).map_err(|e| format!("Couldn't save the settings: {e}"))
}

/// How long closing waits for the settings to be written (the file's lock waits up to 3 s).
const SETTINGS_FLUSH: Duration = Duration::from_secs(5);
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

/// What closing has to tell before the window goes: the settings not saved (`flushed`), a CSV
/// export cut off (`export_done` false). None when all is well.
fn close_note(flushed: Result<(), String>, export_done: bool) -> Option<String> {
    let mut lines = Vec::new();
    if let Err(why) = flushed {
        lines.push(why);
    }
    if !export_done {
        lines.push("A CSV export was still being written and was cut off: the file in Documents may be incomplete.".to_string());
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
        if self.page.input.menu_open() || self.page.filter_input.menu_open() {
            return None;
        }
        window_shortcut(event)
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
fn scan_reader(source: Source, skips: impl FnOnce() -> Vec<PathBuf> + Send, shown: Arc<Progress>, swap: impl FnOnce(Arc<Progress>) + Send) -> impl FnOnce() -> std::io::Result<Tree> + Send {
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
            swap(own.clone());
            if shown.is_cancelled() {
                own.cancel();
            }
            own
        };
        match &source {
            Source::Folder(p) => sprawl_core::scan_auto(p, &progress),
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
            proxy: None,
            settings,
            folders,
            gen: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            bar: BarPointer::new(),
            header_down: false,
            place: Saver::new(),
            saves: !time && seconds.is_none(),
            profile: !time && seconds.is_none(),
            tab_moved: None,
            blink: None,
            pointer: (-1.0, -1.0),
            mods: Mods::default(),
            time,
            marks,
            seconds,
            under: None,
            under_asked: false,
            drives_asked: false,
            settings_open: None,
            title_before: None,
            mode: 0,
            scan_gen: 0,
            pending: None,
            scan_ask: 0,
            scan_line: None,
            export: None,
            writer: None,
            map_dt: Instant::now(),
            map_layer_tried: false,
            bench: None,
        }
    }

    /// The tree File > Export CSV writes: the scan as the views show it (the filter's view while
    /// a filter is on), as the WinUI front end exports the tree it shows. None with no scan on
    /// screen (nothing is done, as there); Err while the filter box's text is still being
    /// worked out, so what is written is never a view the box no longer asks for.
    fn export_scope(&self) -> Result<Option<Arc<Tree>>, &'static str> {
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
        if self.page.show_header {
            if let Some(t) = self.page.header.target(x, y) {
                return Some(t);
            }
        }
        if let Some(i) = segments::selector_at(&self.page.tab_rects, x, y) {
            return Some(Hover::Tab(i));
        }
        if self.page.filter.clear_rect(l.filter).is_some_and(|r| r.contains(x, y)) {
            return Some(Hover::FilterClear);
        }
        if !self.page.on_search() {
            return None;
        }
        if self.page.field.clear_rect(l.field).is_some_and(|r| r.contains(x, y)) {
            return Some(Hover::Clear);
        }
        if let Some(hit) = self.page.table.hit(l.header, x, y) {
            return Some(Hover::Header(hit));
        }
        self.page.rows(l.rows).row_at(l.rows, x, y).map(Hover::Row)
    }

    /// Starts the search for what the box holds now, on another thread, and cancels the one
    /// before. With nothing to search or an empty box the rows empty at once.
    fn search(&mut self) {
        self.gen += 1;
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        let text = self.page.field.text().to_string();
        let Some(proxy) = self.proxy.clone() else { return };
        if self.page.places.is_empty() || text.trim().is_empty() {
            self.page.set_hits(Hits { gen: self.gen, ..Hits::default() }, self.gen);
            return;
        }
        self.page.searching = true;
        let (places, sort, gen, cancel) = (self.page.places.clone(), self.page.sort(), self.gen, self.cancel.clone());
        std::thread::spawn(move || {
            if let Some(hits) = find::search(&places, &text, sort, gen, &cancel) {
                proxy.send(Msg::Hits(hits));
            }
        });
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
        let p = &mut self.page;
        press::let_go_all(&mut [&mut p.field, &mut p.input, &mut p.filter, &mut p.filter_input, &mut p.header.drive, &mut self.bar, &mut p.armed]);
        p.table.cancel();
        p.map.cancel_gesture();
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
        let rows = self.page.rows(area);
        let mut vp = Viewport::new((0.0, f64::from(rows.content())), (0.0, f64::from(rows.view)));
        vp.offset.1 = f64::from(rows.scroll);
        (vp, (rows.thumb(area), None))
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
        if !self.saves {
            return;
        }
        self.settings_writer().set(key, value);
    }

    /// The window's one settings writer, made the first time it is needed.
    fn settings_writer(&mut self) -> &SettingsWriter {
        let proxy = self.proxy.clone();
        self.writer.get_or_insert_with(|| {
            SettingsWriter::spawn(save_settings_file, move |why| {
                if let Some(proxy) = &proxy {
                    proxy.send(Msg::Said(Err(why)));
                }
            })
        })
    }

    /// How the Settings page's Save writes the user's settings: through the window's one writer,
    /// in its turn, so a change a menu asked for before the Save is written before it and can
    /// never land after it and undo it. Unstamped, as every save of this front end. None in a
    /// run that writes no settings.
    pub(crate) fn draft_writer(&mut self) -> Option<settings_data::Writer> {
        self.draft_writer_with(Settings::save_unstamped)
    }

    /// [`draft_writer`](Self::draft_writer) with the save given (a test's temp file).
    fn draft_writer_with(&mut self, save: impl Fn(&mut Settings) -> std::io::Result<()> + Clone + Send + 'static) -> Option<settings_data::Writer> {
        if !self.saves {
            return None;
        }
        let writer = self.settings_writer().clone();
        Some(Box::new(move |staged| writer.write_now(staged, save.clone(), SETTINGS_FLUSH)))
    }

    /// Closes the window, the place it has now saved first. A scan still reading is stopped.
    fn quit_window(&mut self, cx: &mut Cx<'_, Msg>) {
        // a clean-up running is asked about first, as the WinUI front end asks: stopped after
        // the item in hand, the window closes when it has (see `background`)
        // the question is modal to this window
        let owner = winicon::hwnd(cx.window());
        let mut ask = |title: &str, text: &str, button: &str| advisor_page::ask_dialog(owner, title, text, button);
        if self.page.slots.iter_mut().any(|s| s.hold_close(&mut ask)) {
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

    fn quit(&mut self, place: Option<String>, memory_limit: Duration, finish: impl FnOnce(Option<String>)) {
        if let Some(job) = &self.page.header.job {
            job.progress.cancel();
        }
        if let Some(value) = place {
            self.write_setting(PLACE_KEY, value);
        }
        // every setting asked for is written before the window goes, and a CSV export being
        // written is finished, each waited for a while; what was not is said before the window
        // goes (the footer goes with it)
        let flushed = self.writer.as_ref().map_or(Ok(()), |w| w.flush(SETTINGS_FLUSH));
        let export_done = self.export.take().is_none_or(|export| finished_within(&export, EXPORT_WAIT));
        let memory = self.page.slots.get_mut(page::CLEANERS_TAB).and_then(|s| s.body())
            .and_then(|body| body.flush_memory(memory_limit).err());
        let lines: Vec<_> = [close_note(flushed, export_done), memory].into_iter().flatten().collect();
        finish((!lines.is_empty()).then(|| lines.join("\n\n")));
    }

    /// `why` while a clean-up or an uncompress runs (no scan starts, no Windows menu opens),
    /// else None.
    fn file_op_refusal(&self, why: &'static str) -> Option<&'static str> {
        self.page.slots.iter().any(|s| s.file_op_running()).then_some(why)
    }

    /// Between events (a worker's wake): each body's clean-up progress and end taken in, the
    /// scan brought up to date with what a clean-up removed, and the window closed when a
    /// clean-up asked to stop for a close has stopped.
    fn background(&mut self, cx: &mut Cx<'_, Msg>) {
        if self.take_background() {
            self.quit_window(cx);
        }
    }

    /// [`background`](Self::background) up to the close: true when a clean-up asked to stop
    /// for a close has stopped.
    fn take_background(&mut self) -> bool {
        let mut rescans = Vec::new();
        let mut close = false;
        for slot in &mut self.page.slots {
            let b = slot.background();
            // what a clean-up changed goes into the scan it ran on only: one that replaced it
            // has its own reading of those folders
            if rescans_for(b.rescans_scan, self.page.scan_id) {
                rescans.extend(b.rescans);
            }
            close |= b.close;
        }
        if !rescans.is_empty() {
            self.apply_rescans(&rescans);
        }
        close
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
        self.page.tree = Some(Arc::new(t));
        if self.page.filtered.is_some() || self.page.filtering.is_some() {
            self.apply_filter(true);
        } else {
            self.tree_changed();
            self.facts_follow_view();
        }
    }

    /// Shows tab `i`.
    fn show_tab(&mut self, cx: &mut Cx<'_, Msg>, i: usize) {
        self.show_tab_at(cx.now(), i);
    }

    fn configure_benchmark(&mut self, folder: PathBuf, out: PathBuf) {
        self.saves = false;
        self.page.map.history_source = map::HistorySource::Fixture(None);
        self.bench = Some(Box::new(map_bench::Bench::new(folder, out)));
    }

    fn apply_startup_settings(&mut self, settings: &Settings, now: Instant) -> Option<PathBuf> {
        self.page.apply_settings(settings);
        self.bench_begin(now)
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
    fn show_tab_at(&mut self, now: Instant, i: usize) {
        if i < page::TABS.len() && i != self.page.tab {
            // the picks made on the tab go with it (a lost keyboard only lets go of presses)
            if let Some(body) = self.page.slots.get_mut(self.page.tab).and_then(|s| s.body()) {
                body.leave();
            }
            self.page.tab = i;
            self.page.col_menu = None;
            self.page.row_menu = None;
            self.page.hover = None;
            // the boxes' edit menus close too: one left open would take the keys over the new tab
            self.page.input.close_menu();
            self.page.filter_input.close_menu();
            // a tab with a table of its own has the keyboard on it at once; Search's box takes
            // it back, and the filter box keeps it while it is being typed in
            if self.page.focus != Focus::Filter {
                let table = self.page.slots.get(i).is_some_and(|s| s.is_built());
                self.page.focus = if table { Focus::Rows } else { Focus::Field };
            }
            self.tab_moved = Some(now);
        }
    }

    /// The window's title follows the scan on screen, as the WinUI front end's `scan_title`.
    fn set_title(&mut self, cx: &mut Cx<'_, Msg>, root: Option<&Path>) {
        match root {
            Some(r) => {
                self.page.title = format!("[{}]  -  Sprawl", r.display());
                cx.set_title(&format!("[{}] - Sprawl", r.display()));
            }
            None => {
                self.page.title = page::TITLE.into();
                cx.set_title(page::TITLE);
            }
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
        self.scan_gen += 1;
        let gen = self.scan_gen;
        let subject = match &source {
            Source::Folder(p) | Source::Csv(p) => p.clone(),
        };
        // the folders Settings > Scanning says to skip, read as the WinUI front end's
        // start_scan reads them, each time a scan starts: on the worker, before the walk
        let progress = Progress::new();
        let swapping = proxy.clone();
        let read = self.scan_worker(source, progress.clone(), move |own| {
            swapping.send(Msg::Skipping(gen, own));
        });
        std::thread::spawn(move || {
            proxy.send(Msg::Scanned(gen, read()));
        });
        self.page.header.job = Some(Job { subject: subject.clone(), progress, started: Instant::now() });
        self.page.said = None;
        Some(subject)
    }

    fn scan_worker<S: FnOnce(Arc<Progress>) + Send>(&self, source: Source, progress: Arc<Progress>, swap: S) -> impl FnOnce() -> std::io::Result<Tree> + Send + use<S> {
        self.scan_worker_with(source, progress, swap, sprawl_advisor::exclusions::configured)
    }

    fn scan_worker_with<S: FnOnce(Arc<Progress>) + Send, E: FnOnce() -> Vec<PathBuf> + Send>(&self, source: Source, progress: Arc<Progress>, swap: S, exclusions: E) -> impl FnOnce() -> std::io::Result<Tree> + Send + use<S, E> {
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

    fn scan_here_answer(&mut self, ask: u64, folder: Option<PathBuf>) -> Option<PathBuf> {
        if !self.scan_answer(ask) {
            return None;
        }
        if folder.is_none() {
            self.refuse("That folder is gone.");
        }
        folder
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
    fn skipping(&mut self, gen: u64, own: Arc<Progress>) {
        if gen != self.scan_gen {
            return;
        }
        if let Some(job) = &mut self.page.header.job {
            if job.progress.is_cancelled() {
                own.cancel();
            }
            job.progress = own;
        }
    }

    /// A scan ended: the tree goes on screen and the cards say how it went, or the scan on
    /// screen stays and the status line says why there is no new one.
    fn scanned(&mut self, cx: &mut Cx<'_, Msg>, gen: u64, result: std::io::Result<Tree>) {
        if gen != self.scan_gen {
            return;
        }
        let Some(job) = self.page.header.job.take() else { return };
        let hd = &mut self.page.header;
        hd.ended = true;
        let secs = job.started.elapsed().as_secs_f64();
        // a source picked while this one was stopping supersedes it
        if let Some(source) = self.pending.take() {
            return self.start_scan(cx, source);
        }
        // cancellation wins over a worker that finished meanwhile (the WinUI front end's
        // scan_result)
        let result = if job.progress.is_cancelled() { Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "stopped")) } else { result };
        match result {
            Ok(tree) => {
                let csv = tree.method == sprawl_core::ScanMethod::Csv;
                let root = if csv { tree.root_path.clone() } else { job.subject.clone() };
                let line = format!("Scan complete in {:.2} seconds ({})", secs, commands_logic::method_label(tree.method));
                hd.status = line.clone().into();
                self.scan_line = Some(line);
                let hd = &mut self.page.header;
                hd.scanned = Some(Scanned::of(&tree, root.clone(), secs));
                // a CSV names any path it likes: a network one is not asked for its free space
                let remote = root.to_string_lossy().starts_with(r"\\");
                hd.space = None;
                if !(csv && remote) {
                    self.ask_space(root.clone());
                }
                if let Some(tip) = scan_tip(tree.method, sprawl_core::is_elevated) {
                    self.page.said = Some(tip);
                }
                // when the scan began (a CSV: when its file was written, if earlier): a
                // clean-up leaves anything newer alone (the WinUI front end's `scan_began`)
                let taken = std::time::SystemTime::now();
                let began = taken.checked_sub(job.started.elapsed()).unwrap_or(taken);
                self.page.began = Some(if csv { std::fs::metadata(&job.subject).and_then(|m| m.modified()).map_or(began, |t| t.min(began)) } else { began });
                self.page.tree = Some(Arc::new(tree));
                self.page.scan_id = gen;
                self.page.filtered = None;
                self.page.filtering = None;
                // with text in the filter box the views wait for its view of the new scan,
                // which is made right away; the whole scan is never shown under it
                self.page.held = !self.page.filter.text().trim().is_empty();
                self.set_title(cx, Some(&root));
                self.tree_changed();
                if self.page.held {
                    self.apply_filter(true);
                }
            }
            Err(e) => {
                let mut msg = if e.kind() == std::io::ErrorKind::Interrupted { "Scan stopped.".to_string() } else { format!("Scan failed: {e}") };
                let previous = hd.scanned.as_ref().map(|s| s.root.clone());
                match previous {
                    Some(root) => {
                        msg += &format!(" Showing previous scan: {}.", root.display());
                        self.page.header.status = msg.into();
                        self.set_title(cx, Some(&root));
                    }
                    None => {
                        self.page.header.status = msg.into();
                        self.set_title(cx, None);
                    }
                }
            }
        }
    }

    /// The views' tree was replaced: every built body is told.
    fn tree_changed(&mut self) {
        self.page.tree_changed();
    }

    /// The filter box's text is applied to the scan on screen, on another thread: the views
    /// then show the files that match and the folders that hold them (the WinUI front end's
    /// `filter_again`). `again`: the scan under it changed, so the same pattern is made anew.
    fn apply_filter(&mut self, again: bool) {
        let pattern = self.page.filter.text().trim().to_string();
        let shown = self.page.filtered.as_ref().map(|(f, _)| f.as_str());
        match filter_step(&pattern, shown, self.page.filtering.as_deref(), again) {
            FilterStep::Nothing if pattern.is_empty() => {
                // a filter being made or a new scan held for one the box no longer asks for:
                // the whole scan is shown, and the status line says so again
                let was_filtering = self.page.filtering.take().is_some();
                if std::mem::take(&mut self.page.held) {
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
                if let Some(proxy) = self.proxy.clone() {
                    std::thread::spawn(move || {
                        let tree = sprawl_core::filter_tree(&base, &pattern);
                        proxy.send(Msg::Filtered(pattern, base, tree));
                    });
                }
            }
        }
    }

    /// A filtered view is ready. It goes on screen only when it is still what the box asks for
    /// and of the scan on screen; else the one the box asks for now is made (the views keep
    /// what they show meanwhile, and the status line says it is filtering).
    fn filtered(&mut self, pattern: String, base: Arc<Tree>, tree: Tree) {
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

    /// The paths a File menu command acts on: on the Search page the picked results (or the
    /// keyboard's row), at most `most`; on another tab its view's primary row alone, as the
    /// WinUI front end's `menu_paths` and `menu_primary_path` take `selected_path` off Search.
    fn command_paths(&self, most: usize) -> Vec<PathBuf> {
        if self.page.on_search() {
            self.page.target_paths(most)
        } else {
            self.page.slots.get(self.page.tab).and_then(|s| s.primary_path()).into_iter().take(most).collect()
        }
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

    fn refuses_bench_command(&self, cmd: Cmd) -> bool {
        self.bench.is_some() && matches!(cmd, Cmd::ExportCsv | Cmd::SaveMap | Cmd::NewInstance | Cmd::SelectFolder | Cmd::OpenCsv | Cmd::Explore | Cmd::CommandPrompt)
    }

    /// Runs a command of the menu bar (or its shortcut).
    fn run(&mut self, cx: &mut Cx<'_, Msg>, cmd: Cmd) {
        self.page.said = None;
        if self.refuses_bench_command(cmd) {
            self.page.said = Some("That command is unavailable during --map-times.".into());
            cx.request_redraw_all();
            return;
        }
        match cmd {
            Cmd::Off => {}
            Cmd::ScanAgain => self.scan_command(cx, "mScan"),
            Cmd::SelectFolder => self.pick_source(|| platform::pick_folder(None).map(Source::Folder)),
            // one file, as the WinUI front end's pick_csv: the toolkit's picker takes several
            Cmd::OpenCsv => self.pick_source(|| rfd::FileDialog::new().add_filter("CSV files", &["csv"]).add_filter("All files", &["*"]).pick_file().map(Source::Csv)),
            Cmd::StopScan => self.stop_scan(),
            Cmd::Settings => self.open_settings(cx),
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
            Cmd::Filter => {
                self.page.focus = Focus::Filter;
                self.page.filter.field_mut().select_all();
            }
            Cmd::Explore => {
                // as the WinUI front end: every picked result, up to ten windows
                let paths = self.command_paths(MAX_OPEN);
                if paths.is_empty() {
                    self.refuse(format!("Explore Folder: pick {} first.", self.row_word()));
                }
                for p in paths {
                    platform::reveal_in_file_manager(&p);
                }
            }
            Cmd::CommandPrompt => match self.command_paths(1).pop() {
                Some(p) => command_prompt(p),
                None => self.refuse(format!("Command Prompt Here: pick {} first.", self.row_word())),
            },
            Cmd::CopyPath => {
                let paths = self.command_paths(100_000);
                if paths.is_empty() {
                    self.refuse(format!("Copy Path: pick {} first.", self.row_word()));
                } else {
                    self.page.said = Some(copy_paths(&paths));
                }
            }
            Cmd::ExportCsv => {
                // WizTree's format, so the file loads back here or in WizTree; as the WinUI
                // front end, nothing with no scan on screen. One export at a time, into a file
                // of its own (never over an earlier one), waited for at close.
                if self.export.as_ref().is_some_and(|e| !e.is_finished()) {
                    self.refuse("Export CSV: the last export is still being written.");
                } else {
                    match self.export_scope() {
                        Ok(Some(tree)) => {
                            if let Some(proxy) = self.proxy.clone() {
                                self.export = Some(std::thread::spawn(move || {
                                    let (path, res) = export_new(&user_dir("Documents"), &stamp(), &tree);
                                    let failed = res.is_err();
                                    let line = commands_logic::save_result(&path, res);
                                    proxy.send(Msg::Said(if failed { Err(line) } else { Ok(line) }));
                                }));
                            }
                        }
                        Ok(None) => {}
                        Err(why) => self.refuse(why),
                    }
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
            Cmd::Sort(column) if !self.page.on_search() => {
                let title = match column {
                    menus::COL_NAME => "Name",
                    menus::COL_SIZE => "Size",
                    menus::COL_MODIFIED => "Modified",
                    _ => "Folder",
                };
                self.sort_view(&view_of(cx), ViewCmd::Sort(title), title);
            }
            Cmd::Sort(column) => {
                if self.page.sort_by(column) {
                    self.search();
                    self.save_table();
                }
            }
            Cmd::Reverse if !self.page.on_search() => self.sort_view(&view_of(cx), ViewCmd::Reverse, "Reverse Order"),
            Cmd::Reverse => {
                self.page.sort_reverse();
                self.search();
                self.save_table();
            }
            // the Search table has no such column (its tab's refusal, as the WinUI front end's)
            Cmd::SortTitle(title) if !self.page.on_search() => self.sort_view(&view_of(cx), ViewCmd::Sort(title), title),
            Cmd::SortTitle(title) => self.page.said = Some(commands_logic::sort_refusal(page::TABS[self.page.tab], title)),
            Cmd::View(ViewCmd::CopyInfo) => self.copy_info(&view_of(cx)),
            // folding and the parent are Tree View's, whichever tab is shown
            Cmd::View(v) => self.tree_command(&view_of(cx), cx.now(), v),
            Cmd::ShowTypes => {
                let on = !self.page.settings.bool("oTypes").unwrap_or(true);
                self.switch("oTypes", on);
                for tab in [page::TREE_TAB, page::FILES_TAB] {
                    self.view_command(&view_of(cx), tab, ViewCmd::Layout);
                }
            }
            Cmd::Units(name) => {
                self.page.set_units(name);
                self.write_setting("units", name.into());
            }
            Cmd::Tab(i) => self.show_tab(cx, i),
        }
        cx.request_redraw_all();
    }

    /// Opens Windows' dialog `show` on a worker, for a scan request: what is picked is scanned
    /// when it is still the newest request. Nothing while another such dialog is open.
    fn pick_source(&mut self, show: impl FnOnce() -> Option<Source> + Send + 'static) {
        let Some(proxy) = self.proxy.clone() else { return };
        let Some(turn) = DialogTurn::take() else { return };
        let ask = self.ask_scan();
        std::thread::spawn(move || {
            let picked = show();
            drop(turn);
            proxy.send(Msg::Picked(ask, picked));
        });
    }

    /// Runs a row of the row menu on what it was opened for.
    fn run_row(&mut self, cx: &mut Cx<'_, Msg>, cmd: RowCmd, target: Target) {
        self.page.said = None;
        if self.bench.is_some() && matches!(cmd, RowCmd::Open | RowCmd::Explore | RowCmd::Windows | RowCmd::CommandPrompt) {
            self.page.said = Some("That command is unavailable during --map-times.".into());
            return;
        }
        let first = target.paths.first().cloned();
        match cmd {
            RowCmd::Off => {}
            RowCmd::Open => {
                if target.surface == Surface::Search {
                    // every picked result: a file with its program, a folder in Explorer
                    if target.paths.len() > MAX_OPEN {
                        self.page.said = Some(commands_logic::open_limit_note(target.paths.len(), MAX_OPEN));
                    } else {
                        self.open_paths(target.paths.clone());
                    }
                } else if let Some(p) = first {
                    let _ = std::process::Command::new(explorer()).arg(p).spawn();
                }
            }
            RowCmd::Explore => {
                for p in target.paths.iter().take(MAX_OPEN) {
                    platform::reveal_in_file_manager(p);
                }
            }
            RowCmd::ScanHere => {
                // the disk is asked on a worker; the scan starts when it answers, unless another
                // was asked for or Stop pressed meanwhile
                if let (Some(p), Some(proxy)) = (first, self.proxy.clone()) {
                    let ask = self.ask_scan();
                    std::thread::spawn(move || {
                        proxy.send(Msg::ScanHere(ask, folder_to_scan(p)));
                    });
                }
            }
            RowCmd::CommandPrompt => {
                if let Some(p) = first {
                    command_prompt(p);
                }
            }
            RowCmd::CopyPath => self.page.said = Some(copy_paths(&target.paths)),
            // Tree View's: the row menu was opened on it, with the row it was opened on as the
            // keyboard's row
            RowCmd::ExpandAll => {
                self.view_command(&view_of(cx), page::TREE_TAB, ViewCmd::ExpandAll);
            }
            RowCmd::CopyInfo => {
                let tab = if target.surface == Surface::Files { page::FILES_TAB } else { page::TREE_TAB };
                self.view_command(&view_of(cx), tab, ViewCmd::CopyInfo);
            }
            RowCmd::Windows => {
                if let Some(p) = first {
                    self.windows_menu(cx, p, target.on_scan, target.picked);
                }
            }
            RowCmd::MapHere => {
                let node = first.and_then(|p| self.page.map.tree().and_then(|t| sprawl_advisor::find_path(t, &p)));
                if let Some(n) = node {
                    self.page.map.show_here(n);
                }
            }
        }
        cx.request_redraw_all();
    }

    /// "Windows menu...": Explorer's own menu for one row, at the pointer. What it does is not
    /// checked by Sprawl; refused for several rows, a network path, a row of a scan still
    /// reading, and as administrator unless allowed (the WinUI front end's `shell_menu`).
    fn windows_menu(&mut self, cx: &mut Cx<'_, Msg>, path: PathBuf, on_scan: bool, picked: usize) {
        if self.bench.is_some() {
            self.page.said = Some("That command is unavailable during --map-times.".into());
            cx.request_redraw_all();
            return;
        }
        if !self.windows_menu_may(&path, on_scan, picked) {
            return;
        }
        let Some(owner) = winicon::hwnd(cx.window()) else { return };
        let allowed = sprawl_shell::admin_store::get(SHELL_MENU_KEY);
        // the menu runs its own loop until it closes: no press of this window is held after it
        self.let_go(cx);
        let shift = self.mods.shift;
        match shellmenu::show(owner, &path, allowed, SHELL_MENU_WHAT, move || shift) {
            Ok(Shown::Closed) => {}
            Ok(Shown::Ran(verb)) => {
                if on_scan {
                    // the reread of the row's folder comes with the views that show the scan
                    let what = if verb.is_empty() { "That".to_string() } else { format!("\u{201c}{verb}\u{201d}") };
                    self.page.said = Some(format!("{what} ran outside Sprawl's checks; press F5 to read the scan again."));
                }
            }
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
        if on_scan && self.page.header.job.is_some() {
            self.page.said = Some("A scan is running: the Windows menu for its rows is back when it has finished.".into());
            return false;
        }
        if let Some(why) = shellmenu::unavailable(picked) {
            self.page.said = Some(format!("Windows menu: {why}"));
            return false;
        }
        if sprawl_core::local::lexical(path).is_err() {
            self.page.said = Some("Windows menu: not for network folders, which Sprawl shows read only. Open the folder in Explorer instead.".into());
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
        if !self.page.picks.contains(&row) {
            self.page.clear_picks();
        }
        self.page.cursor = Some(i);
        self.page.focus = Focus::Rows;
        // the picks, or with none the keyboard's row (`search_delete::count`)
        let picked = self.page.picks.len().max(1);
        if shift && !by_key && picked <= 1 {
            let (k, id) = row;
            let path = self.page.places.get(k as usize)?.ix.path_of(id);
            return Some(SearchMenu::Windows(path, picked));
        }
        let paths = self.page.target_paths(100_000);
        // a result comes from a saved scan or a folder read at start, never the scan on screen
        Some(SearchMenu::Rows(Target { surface: Surface::Search, picked: paths.len(), paths, on_scan: false }))
    }

    /// Opens the row menu on `target` at `(x, y)`.
    fn open_row_menu(&mut self, target: Target, x: f32, y: f32, by_key: bool) {
        self.page.table.cancel();
        self.header_down = false;
        self.page.hover = None;
        self.page.col_menu = None;
        let allowed = !sprawl_core::elevation().unwrap_or(true) || sprawl_shell::admin_store::get(SHELL_MENU_KEY);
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
            Event::Key(k) => match &k.name {
                Some(name) => strip.key(name, k.mods),
                None => return strip.is_active(),
            },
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
        if let Some(due) = strip.deadline() {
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
        let f = Frame { view, pal: &page.pal, ink: &page.ink, high_contrast: page.high_contrast, icon_face: page.icon_face, tree: tree.as_ref(), focused: false, whole: whole.as_ref(), began, scan_id, scanning, filtered };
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

    /// File > Copy file and size info: the rows on screen of the table shown; a tab with no
    /// table of the scan's files (Search, Cleaners) says so.
    fn copy_info(&mut self, view: &View) {
        let tab = self.page.tab;
        if self.page.slots.get(tab).is_some_and(|s| s.has_table()) {
            self.view_command(view, tab, ViewCmd::CopyInfo);
        } else {
            self.refuse(COPY_INFO_REFUSAL);
        }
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

    /// Node `node` (the row the user had on another tab) becomes the row Tree View is on: what
    /// Tree View's body made of it ([`tabs::Body::carry`]).
    fn carry_row(&mut self, view: &View, node: usize) -> Done {
        let l = self.page.lay(view.w, view.h);
        let page = &mut self.page;
        let tree = page.shown_tree().cloned();
        let (whole, began, scan_id, scanning, filtered) = (page.tree.clone(), page.began, page.scan_id, page.header.job.is_some(), page.filter_on());
        let Some(body) = page.slots.get_mut(page::TREE_TAB).and_then(|s| s.body()) else { return Done { refused: true, ..Done::default() } };
        let f = Frame { view, pal: &page.pal, ink: &page.ink, high_contrast: page.high_contrast, icon_face: page.icon_face, tree: tree.as_ref(), focused: false, whole: whole.as_ref(), began, scan_id, scanning, filtered };
        body.carry(node, l.pane, &f)
    }

    /// Options > Sort by on a view's table: a column the table does not show says so, as the
    /// WinUI front end's `sort_refusal` does.
    fn sort_view(&mut self, view: &View, cmd: ViewCmd, title: &str) {
        let tab = self.page.tab;
        if self.view_command(view, tab, cmd).is_none_or(|d| d.refused) {
            let name = if self.page.slots.get(tab).is_some_and(|s| s.is_built()) { page::TABS[tab] } else { "" };
            self.refuse(commands_logic::sort_refusal(name, title));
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
        let f = Frame { view, pal: &page.pal, ink: &page.ink, high_contrast: page.high_contrast, icon_face: page.icon_face, tree: tree.as_ref(), focused, whole: whole.as_ref(), began, scan_id, scanning, filtered };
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
            Took::RowMenu { surface, paths, picked, on_scan, x, y, by_key } => {
                self.page.focus = Focus::Rows;
                self.open_row_menu(Target { surface, paths, picked, on_scan }, x, y, by_key);
                cx.request_redraw_all();
                true
            }
            Took::WindowsMenu { path, on_scan, picked } => {
                self.windows_menu(cx, path, on_scan, picked);
                cx.request_redraw_all();
                true
            }
        }
    }
}

/// The window as the views' commands see it: its size and whether it has the keyboard.
fn view_of(cx: &Cx<'_, Msg>) -> View {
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
    fn open_paths(&self, paths: Vec<PathBuf>) {
        let Some(proxy) = self.proxy.clone() else { return };
        std::thread::spawn(move || {
            if let Some(said) = open_each(&paths, open_path) {
                proxy.send(Msg::Said(said));
            }
        });
    }

    /// The free space of `subject`'s volume, asked on a worker (the disk may be asleep or a
    /// share slow to answer); the facts card shows it if it still names `subject` then.
    fn ask_space(&mut self, subject: PathBuf) {
        let asked = self.page.header.ask_space();
        let Some(proxy) = self.proxy.clone() else { return };
        std::thread::spawn(move || {
            let space = drives::disk_space(&subject);
            proxy.send(Msg::Space(subject, asked, space));
        });
    }
}

fn open_each(paths: &[PathBuf], mut open: impl FnMut(&Path) -> Result<String, String>) -> Option<Result<String, String>> {
    paths.iter().map(|path| open(path))
        .reduce(|previous, next| if previous.is_err() { previous } else { next })
}

/// Opens `path` with Explorer; what the footer says about it.
fn open_path(path: &Path) -> Result<String, String> {
    open_path_with(path, |p| std::process::Command::new(explorer()).arg(p).spawn().map(|_| ()))
}

fn open_path_with(path: &Path, launch: impl FnOnce(&Path) -> std::io::Result<()>) -> Result<String, String> {
    let Ok(m) = std::fs::metadata(path) else {
        return Err(format!("{} isn't there any more. Scan again to update the results.", path.display()));
    };
    launch(path).map_err(|err| format!("Couldn't open {}: {err}", path.display()))?;
    Ok(format!("{} {}", if m.is_dir() { "Opened" } else { "Opening" }, path.display()))
}

/// The folder "Scan here" reads for the row at `p`: the row itself when it is a folder, else its
/// own folder. None when that is gone.
fn folder_to_scan(p: PathBuf) -> Option<PathBuf> {
    let folder = if p.is_dir() { p } else { p.parent().map(Path::to_path_buf).unwrap_or(p) };
    folder.exists().then_some(folder)
}

/// A command prompt in `p`'s folder (a file's own folder), in a console of its own. On a
/// worker: whether `p` is a folder is asked of the disk.
fn command_prompt(mut p: PathBuf) {
    std::thread::spawn(move || {
        if !p.is_dir() {
            p.pop();
        }
        use std::os::windows::process::CommandExt;
        // CREATE_NEW_CONSOLE: this program has none to share
        let _ = std::process::Command::new("cmd.exe").arg("/K").current_dir(p).creation_flags(0x10).spawn();
    });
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

impl Next {
    fn start(&mut self, now: Instant, finish: impl FnOnce(&mut Self, Settings, Option<PathBuf>)) {
        let settings = self.settings.take().and_then(|reading| reading.join().ok()).unwrap_or_default();
        let bench_folder = self.apply_startup_settings(&settings, now);
        finish(self, settings, bench_folder);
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

    fn finish_window_start(&mut self, cx: &mut Cx<'_, Msg>, settings: Settings, bench_folder: Option<PathBuf>) {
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
        // The list of saved scans and every place are read on other threads: the box is on
        // screen and takes typing first, and the results fill in when they are read.
        let (proxy, folders, profile) = (cx.proxy(), std::mem::take(&mut self.folders), self.saves);
        if self.bench.is_none() {
            std::thread::spawn(move || {
                for Pending { label, read } in find::pending(&folders, &settings, profile) {
                    if !proxy.send(Msg::Reading(label.clone())) {
                        return;
                    }
                    let proxy = proxy.clone();
                    std::thread::spawn(move || {
                        proxy.send(Msg::Place(label, read()));
                    });
                }
            });
        }
        let proxy = cx.proxy();
        platform::watch_system_dark(move || {
            proxy.send(Msg::Theme);
        });
        if let Some(s) = self.seconds {
            cx.timer_at("close", cx.now() + Duration::from_secs(s));
        }
        if let Some(folder) = bench_folder {
            cx.timer_at("bench-deadline", cx.now() + map_bench::DEADLINE);
            self.start_scan(cx, Source::Folder(folder));
        }
    }

    fn window_event(&mut self, cx: &mut Cx<'_, Msg>, event: Event) {
        let (w, h) = cx.size();
        let l = self.page.lay(w, h);
        if let Event::Modifiers(m) = &event {
            self.mods = *m;
        }
        // a press the window lost is let go of, everywhere, before anything else
        if press::is_lost(&event) {
            self.let_go(cx);
            self.settings_lost(cx, &event);
            if matches!(event, Event::Scale(_)) {
                self.page.map.invalidate_picks();
            }
            if event == Event::Focus(false) {
                // Alt+Tab took the keyboard: the release of Alt never comes, and menus close
                self.page.strip.close();
                self.page.col_menu = None;
                self.page.row_menu = None;
                self.page.header.drive.close();
                self.page.map.menu = None;
                if let Some(body) = self.page.slots.get_mut(self.page.tab).and_then(|s| s.body()) {
                    body.hide();
                }
            }
            return;
        }
        // the window's place is saved once it has been still for a moment
        if self.place_event(&event, cx.now(), |name, at| cx.timer_at(name, at)) && matches!(event, Event::Moved { .. }) {
            return;
        }
        // the Settings page, when open, has every event but the title row's
        if self.settings_event(cx, &event) {
            return;
        }
        // the popups first: the menus of columns and rows, the picker's list, then the bar
        if self.columns_event(cx, &event) || self.body_menu_event(cx, &event) || self.row_menu_event(cx, &event) || self.map_menu_event(cx, &event) || self.drive_list_event(cx, &event) || self.strip_event(cx, &event) {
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
        // the filter box, on every tab: it answers its own presses, keys, menu and input method
        let filter_focused = self.page.focus == Focus::Filter;
        let out = self.page.filter.on_event(cx, &mut self.page.filter_input, l.filter, filter_focused, &event);
        if out != FieldOutcome::Unused {
            // its caret, selection, input method or menu may have changed
            self.page.touch();
        }
        match out {
            FieldOutcome::Unused => {}
            FieldOutcome::Focus => {
                self.page.focus = Focus::Filter;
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
        // The filter's open menu can cover the map and has already received the event.
        if self.map_event_to_host(cx, &event) {
            return;
        }
        if self.page.on_search() {
            // the search box: it answers its own presses, keys, menu and input method
            let focused = self.page.focus == Focus::Field;
            let out = self.page.field.on_event(cx, &mut self.page.input, l.field, focused, &event);
            if out != FieldOutcome::Unused {
                self.page.touch();
            }
            match out {
                FieldOutcome::Unused => {}
                FieldOutcome::Focus => {
                    self.page.focus = Focus::Field;
                    cx.request_redraw_all();
                    return;
                }
                FieldOutcome::Edited => {
                    self.page.said = None;
                    self.search();
                    cx.request_redraw_all();
                    return;
                }
                _ => return,
            }
            // then the results' scroll bar
            let (mut vp, bars) = self.bars(l.rows);
            let out = self.bar.input_event(cx, &mut vp, bars, &event);
            if out.scrolled {
                self.page.scroll = vp.offset.1 as f32;
            }
            if out.over {
                if self.page.hover.take().is_some() {
                    cx.request_redraw_all();
                }
                return;
            }
        } else if !matches!(event, Event::Key(_)) || self.page.focus == Focus::Rows {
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
                let in_text = (self.page.on_search() && self.page.field.text_rect(l.field).contains(x, y)) || self.page.filter.text_rect(l.filter).contains(x, y);
                cx.set_cursor(match t {
                    Some(Hover::Header(HeaderHit::Edge(_))) => Cursor::ResizeEw,
                    None | Some(Hover::Row(_)) if in_text => Cursor::Text,
                    _ => Cursor::Default,
                });
                if t != self.page.hover {
                    self.page.hover = t;
                    cx.request_redraw_all();
                }
            }
            Event::PointerLeave => {
                if self.page.hover.take().is_some() {
                    cx.request_redraw_all();
                }
            }
            Event::Press { x, y, button: Button::Left, clicks } => {
                let t = self.target(w, h, x, y);
                match t {
                    Some(Hover::Caption(_) | Hover::Tab(_) | Hover::Scan | Hover::Rescan) => {
                        self.page.armed.press(t.unwrap_or(Hover::Clear));
                    }
                    Some(Hover::Drive) => {
                        let out = self.page.header.drive.press(self.page.header.picker_at, x, y);
                        self.picked(cx, out);
                    }
                    Some(Hover::Header(_)) => {
                        if table::header_check_hit(&self.page.table, l.header, 0, x, y) {
                            self.page.toggle_all();
                        } else if self.page.table.press_movable(l.header, x, y).is_some() {
                            self.header_down = true;
                        }
                    }
                    Some(Hover::Row(i)) => {
                        self.page.focus = Focus::Rows;
                        self.page.cursor = Some(i);
                        let row = self.page.rows(l.rows).rect(l.rows, i);
                        if self.page.table.column_at(row, x) == Some(0) {
                            self.page.toggle_pick(i);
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
                        Some(SearchMenu::Windows(path, picked)) => self.windows_menu(cx, path, false, picked),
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
                    _ => {}
                }
                cx.request_redraw_all();
            }
            Event::Wheel { dy, .. } => {
                if self.page.on_search() && l.rows.contains(self.pointer.0, self.pointer.1) {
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
            Event::MenuKey { .. } if self.page.on_search() && self.page.focus == Focus::Rows => self.menu_key(cx, &l),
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
                let rows = !self.page.hits.rows.is_empty();
                match (self.page.focus, name) {
                    (Focus::Rows, KeyName::F(10)) if k.mods.shift => return self.menu_key(cx, &l),
                    (Focus::Field, KeyName::Down | KeyName::Tab) if rows => {
                        self.page.focus = Focus::Rows;
                        if self.page.cursor.is_none() {
                            self.page.nav(l.rows, Nav::Home);
                        }
                    }
                    (Focus::Rows, KeyName::Escape | KeyName::Tab) => self.page.focus = Focus::Field,
                    (Focus::Rows, KeyName::Up) if self.page.cursor == Some(0) => self.page.focus = Focus::Field,
                    (Focus::Rows, KeyName::Up) => self.page.nav(l.rows, Nav::Up),
                    (Focus::Rows, KeyName::Down) => self.page.nav(l.rows, Nav::Down),
                    (Focus::Rows, KeyName::PageUp) => self.page.nav(l.rows, Nav::PageUp),
                    (Focus::Rows, KeyName::PageDown) => self.page.nav(l.rows, Nav::PageDown),
                    (Focus::Rows, KeyName::Home) => self.page.nav(l.rows, Nav::Home),
                    (Focus::Rows, KeyName::End) => self.page.nav(l.rows, Nav::End),
                    (Focus::Rows, KeyName::Space) if !k.repeat => {
                        if let Some(c) = self.page.cursor {
                            self.page.toggle_pick(c);
                        }
                    }
                    _ => return,
                }
                cx.request_redraw_all();
            }
            Event::Theme { dark } => self.theme(cx, dark),
            Event::Contrast(_) => {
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
        let proxy = cx.proxy();
        self.page.map.history_wake = Some(Arc::new(move || { proxy.send(Msg::HistoryReady); }));
        // the views' scans are made on workers, which wake the window when one is ready
        let proxy = cx.proxy();
        views_body::wake_with(move || {
            proxy.send(Msg::Prepared);
        });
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
        });
    }

    fn message(&mut self, cx: &mut Cx<'_, Msg>, message: Msg) {
        match message {
            Msg::Theme => {
                let dark = platform::system_is_dark();
                self.theme(cx, dark);
            }
            Msg::Reading(label) => {
                self.page.reading.push(label);
            }
            Msg::Place(label, result) => {
                if let Some(at) = self.page.reading.iter().position(|r| *r == label) {
                    self.page.reading.remove(at);
                }
                match result {
                    Ok(place) => self.page.places.push(Arc::new(place)),
                    Err(why) => self.page.failed.push((label, why)),
                }
                // what is typed already is searched in the place that has just come
                self.search();
            }
            Msg::Hits(hits) => {
                if !self.page.set_hits(hits, self.gen) {
                    return;
                }
            }
            Msg::Drives(list, space) => {
                self.page.header.set_drives(list, space);
                if let Some(sp) = self.settings_open.as_mut() {
                    sp.set_drives(settings_host::fixed(&self.page));
                }
            }
            Msg::Skipping(gen, own) => self.skipping(gen, own),
            Msg::Scanned(gen, result) => self.scanned(cx, gen, result),
            Msg::Filtered(pattern, base, tree) => self.filtered(pattern, base, tree),
            Msg::Picked(ask, Some(source)) if self.scan_answer(ask) => self.start_scan(cx, source),
            Msg::Picked(..) => return,
            Msg::Said(text) => self.worker_note(text),
            Msg::Space(subject, asked, space) => {
                if !self.page.header.set_space(&subject, asked, space) {
                    return;
                }
            }
            Msg::ScanHere(ask, folder) => {
                if let Some(folder) = self.scan_here_answer(ask, folder) {
                    self.show_tab(cx, 0);
                    self.start_scan(cx, Source::Folder(folder));
                }
            }
            Msg::Prepared => self.background(cx),
            Msg::HistoryReady => {}
        }
        cx.request_redraw_all();
    }

    fn timer_fired(&mut self, cx: &mut Cx<'_, Msg>, name: &str) {
        match name {
            "close" => return self.close_window(cx),
            "bench" | "bench-deadline" => return self.bench_timer(cx, name),
            "map-layer" => return self.create_map_layer(cx),
            "place" => {
                if let Some(value) = self.place.capture(cx.now(), cx.window()).filter(|_| self.saves) {
                    self.write_setting(PLACE_KEY, value);
                }
                return;
            }
            _ if self.settings_timer(cx, name) => return,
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
            self.page.scroll = vp.offset.1 as f32;
        }
    }

    fn draw(&mut self, cx: &mut Cx<'_, Msg>, p: &mut Painter, damage: Rect) {
        if let Some(b) = &mut self.bench {
            b.draw_start = Some(Instant::now());
        }
        let (w, h) = cx.size();
        let active = cx.focused();
        let l = self.page.lay(w, h);
        let popup = self.page.strip.is_active() || self.page.col_menu.is_some() || self.page.row_menu.is_some() || self.page.slots.get(self.page.tab).is_some_and(|s| s.menu_open()) || self.page.header.drive.is_open();
        // the box with the keyboard: the search box on its page, or the filter box on any
        let typing = match self.page.focus {
            Focus::Field => self.page.on_search() && !popup,
            Focus::Filter => !popup,
            Focus::Rows => false,
        };
        let focused = typing && active;
        // a box of the tab's page has the keyboard (the Cleaners goal box): its caret blinks
        let body_caret = self.body_caret(cx.anim(), popup, active);
        let body_box = body_caret.map(|(r, _)| r);
        let caret_on = if let Some((_, on)) = body_caret {
            on
        } else if self.page.focus == Focus::Filter {
            self.page.filter.field_mut().blink_caret(cx.anim(), "filter", self.blink, focused)
        } else {
            self.page.field.field_mut().blink_caret(cx.anim(), "search", self.blink, focused)
        };
        let view = View { w, h, active, maximized: cx.maximized(), caret_on, bar_active: self.bar.active().0 };
        if let Some(sp) = self.settings_open.as_mut() {
            // the Settings page fills the window under the title row
            let view = View { caret_on: active, bar_active: false, ..view };
            settings_host::paint(&self.page, sp, p, &view);
            cx.set_ime_focus(sp.ime_rect());
            self.snap_button(cx, w);
            self.marks.drawn.get_or_insert_with(Instant::now);
            return;
        }
        // the map moved on and its 3D frame drawn, before the menus' copy is looked at: a new
        // frame of it under an open menu is a change of what is under the menu
        self.page.place_menus(p, &view);
        let map = self.map_frame(cx, p, &view);
        let sliding = self.tab_moved.is_some_and(|at| cx.now().saturating_duration_since(at) < TAB_SLIDE);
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
                if sliding || self.under != Some(stamp) {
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
        self.map_paint(cx, p, &view, map);
        let ime_rect = match self.page.focus {
            Focus::Filter => l.filter,
            _ => l.field,
        };
        if focused {
            // the caret's blink redraws its box only
            cx.animating(ime_rect);
        }
        if let Some(r) = body_box.filter(|_| active) {
            cx.animating(r);
        }
        self.register_body_timer(|name, at| cx.timer_at(name, at));
        if self.page.header.job.is_some() && self.page.show_header {
            // the bar runs and the count of items read goes up while a scan reads
            cx.animating(header::cards(l.cards).select);
        }
        if sliding {
            // the line under the tabs is on its way to the tab just picked; an open menu over
            // it takes a new copy on each of those frames
            cx.animating(l.tabs);
            if let Some(reach) = reach {
                cx.animating(reach);
            }
        } else {
            self.tab_moved = None;
        }
        // The input method is allowed while a box has the keyboard, its candidate window by
        // the box's text. (The framed field gives no caret rectangle to place it exactly.)
        let menu_open = self.page.input.menu_open() || self.page.filter_input.menu_open();
        let ime = typing && !menu_open;
        let text_rect = if self.page.focus == Focus::Filter { self.page.filter.text_rect(l.filter) } else { self.page.field.text_rect(l.field) };
        let ime_at = match body_box {
            // the page's box, by its text (none while its edit menu is open)
            Some(_) => self.body_ime(),
            None => ime.then_some(text_rect),
        };
        cx.set_ime_focus(ime_at);
        self.snap_button(cx, w);
        self.marks.drawn.get_or_insert_with(Instant::now);
    }

    fn presented(&mut self, cx: &mut Cx<'_, Msg>, report: &Presented) {
        let target = map_host::MapFrameHost::map_layer(cx, &self.page.map);
        let composed = report.ok && cx.last_layer_frame().is_some_and(|layer| layer.frame == report.frame && layer.committed);
        if self.map_presented(cx.now(), target, composed) {
            cx.request_redraw_all();
        }
        if !report.ok {
            return;
        }
        if self.bench.is_some() {
            self.bench_presented(cx);
        }
        if report.on_screen && self.page.map.layer.is_none() && !self.map_layer_tried {
            // The map's composition layer: its devices take some milliseconds, made once the
            // first frame is up. Without one the map is drawn from frames read back.
            self.map_layer_tried = true;
            self.create_map_layer(cx);
        }
        if report.on_screen && !self.drives_asked && !self.time && self.bench.is_none() {
            // The drive picker's list, read once the first frame is up: asking every drive
            // for its label can wake a sleeping disk, and the window need not wait for it.
            self.drives_asked = true;
            if let Some(proxy) = self.proxy.clone() {
                std::thread::spawn(move || {
                    let list = drives::drives();
                    let space = list.first().and_then(|d| drives::disk_space(Path::new(&d.root)));
                    proxy.send(Msg::Drives(list, space));
                });
            }
        }
        if !self.time {
            return;
        }
        if !report.on_screen {
            // the first frame goes to the window while it is still hidden
            self.marks.presented_hidden.get_or_insert(report.at);
            return;
        }
        // The first frame the system took for a window that is shown: it holds the search box,
        // as every frame does. Timed from the process's creation as Windows recorded it.
        let m = &self.marks;
        let at = |t: Option<Instant>| t.map_or_else(|| "?".to_string(), |t| format!("{:.1}", clock::ms(t)));
        println!("first paint: {:.1} ms", clock::ms(report.at));
        println!(
            "  from the process's creation{}: main entered {} ms, window made {} ms, first frame drawn {} ms, presented to the hidden window {} ms, shown and presented {:.1} ms",
            if clock::known() { "" } else { " (NOT KNOWN: counted from main instead)" },
            at(m.main),
            at(m.window),
            at(m.drawn),
            at(m.presented_hidden),
            clock::ms(report.at),
        );
        let steps: Vec<String> = m.steps.iter().map(|(what, t)| format!("{what} {:.1}", clock::ms(*t))).collect();
        println!("  steps: {}", steps.join(", "));
        println!("  background {}, scale {}, size {:?}, window has the keyboard {}, icon font {}", cx.background(), cx.scale(), cx.size(), cx.focused(), self.page.icon_face);
        self.time = false;
        cx.exit();
    }
}

impl Next {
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
struct Args {
    folders: Vec<PathBuf>,
    time: bool,
    seconds: Option<u64>,
    shot: Option<PathBuf>,
    query: String,
    dark: Option<bool>,
    scale: f32,
    size: (f32, f32),
    /// Pictures only: the tab shown, a menu of the bar open (its title, and how many rows
    /// down the keyboard went before Right), the columns' menu open, columns hidden.
    tab: Option<usize>,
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
    row_menu: Option<usize>,
    focus_filter: bool,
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
    history_root: Option<PathBuf>,
    /// `--map-times <folder> <out-dir>`: the map's measuring run in the window.
    map_times: Option<(PathBuf, PathBuf)>,
    /// Pictures only: the Cleaners page's steps (`--cleaners <step>`, repeatable).
    cleaners: Vec<String>,
    /// Pictures only: the Advisor page's steps (`--advisor <step>`, repeatable).
    advisor: Vec<String>,
}

/// The command line, or why it cannot be run: a `--screenshot` with no picture to write, or a
/// `--seconds` with no number, would otherwise open a window that writes the user's settings.
fn args() -> Result<Args, String> {
    args_from(std::env::args_os().skip(1))
}

fn args_from(mut it: impl Iterator<Item = std::ffi::OsString>) -> Result<Args, String> {
    let mut a = Args { scale: 1.0, size: page::SIZE, ..Args::default() };
    while let Some(x) = it.next() {
        let mut text = || it.next().map(|v| v.to_string_lossy().into_owned()).unwrap_or_default();
        match x.to_str() {
            Some("--time-first-paint") => a.time = true,
            Some("--seconds") => a.seconds = Some(text().parse().map_err(|_| "--seconds needs the number of seconds to stay open".to_string())?),
            Some("--screenshot") => {
                let out = it.next().filter(|v| !v.to_string_lossy().starts_with("--"));
                a.shot = Some(out.map(PathBuf::from).ok_or("--screenshot needs the path of the picture to write")?);
            }
            Some("--query") => a.query = text(),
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
            Some("--row-menu") => a.row_menu = text().parse().ok(),
            Some("--focus") => a.focus_filter = text() == "filter",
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
            Some("--advisor") => a.advisor.push(text()),
            _ => a.folders.push(PathBuf::from(x)),
        }
    }
    Ok(a)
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
    if let Some(tab) = a.tab {
        page.tab = tab;
    }
    page.show_header = !a.no_header;
    if page.on_search() {
        for title in &a.hide {
            let k = page.table.columns().iter().position(|c| c.title.eq_ignore_ascii_case(title)).ok_or_else(|| format!("no column {title}"))?;
            page.table.set_shown(k, false);
        }
    }
    for f in &a.folders {
        match find::scan(f, &[]) {
            Ok(place) => page.places.push(Arc::new(place)),
            Err(why) => page.failed.push((f.display().to_string(), why)),
        }
    }
    if !a.query.is_empty() {
        page.field.field_mut().set_text(&a.query);
        if let Some(hits) = find::search(&page.places, &a.query, page.sort(), 1, &AtomicBool::new(false)) {
            page.set_hits(hits, 1);
        }
    }
    if page.on_search() {
        for &i in &a.picks {
            page.toggle_pick(i);
        }
    }
    if let Some(folder) = &a.scan {
        let started = Instant::now();
        let mut tree = sprawl_core::scan_auto(folder, &Progress::new()).map_err(|e| format!("{}: {e}", folder.display()))?;
        let secs = started.elapsed().as_secs_f64();
        // `--as`: the folder shown as another path, so no real path is on the picture
        let shown = a.shown_as.clone().unwrap_or_else(|| folder.clone());
        tree.root_path = shown.clone();
        let folder = &shown;
        let hd = &mut page.header;
        let root_text = folder.display().to_string();
        let letter = root_text.get(..3).filter(|r| r.ends_with(":\\")).unwrap_or(r"X:\").to_string();
        hd.set_drives(vec![Drive { root: letter, label: "Local Disk".into(), kind: 3 }], None);
        hd.status = format!("Scan complete in {:.2} seconds ({})", secs, commands_logic::method_label(tree.method)).into();
        hd.scanned = Some(Scanned::of(&tree, folder.clone(), secs));
        hd.space = drives::disk_space(a.scan.as_deref().unwrap_or(folder));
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
        page.tree = Some(tree);
        page.tree_changed();
    }
    if !a.filter.is_empty() {
        page.filter.field_mut().set_text(&a.filter);
    }
    if a.focus_filter {
        page.focus = Focus::Filter;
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
    // the map, when the tab shows one: set up as the flags ask, its frame drawn and read back
    if page.map_slot(&view).is_some() {
        map_shot::prepare(&mut page, &a.map, &view, a.scale, a.scan.as_deref())?;
    } else if a.map.wanted() {
        return Err("the map is on Tree View and File View over a scan: --tab 0 --scan <folder>".into());
    }
    let l = page.lay(w, h);
    // a tab with a view in it: set up as the flags ask, over its own layout (drawn above)
    let mut view_row_menu = None;
    if !page.on_search() && page.slots.get(page.tab).is_some_and(|s| s.is_built()) {
        let pic = Picture { expand: a.expand, picks: a.picks.clone(), run: a.run, sorts: a.sorts.clone(), show: a.show.clone(), hide: a.hide.clone(), ext: a.ext.clone(), columns_menu: a.columns_menu, row_menu: a.row_menu, cleaners: a.cleaners.clone(), advisor: a.advisor.clone() };
        let tree = page.shown_tree().cloned();
        let (pal, ink, high_contrast, icon_face) = (page.pal, page.ink, page.high_contrast, page.icon_face);
        let whole = page.tree.clone();
        let f = Frame { view: &view, pal: &pal, ink: &ink, high_contrast, icon_face, tree: tree.as_ref(), focused: true, whole: whole.as_ref(), began: page.began, scan_id: page.scan_id, scanning: false, filtered: page.filter_on() };
        if let Some(body) = page.slots.get_mut(page.tab).and_then(|s| s.body()) {
            view_row_menu = body.picture(&pic, l.pane, &f)?;
        }
        page.focus = Focus::Rows;
    }
    if let Some(Took::RowMenu { surface, paths, picked, on_scan, x, y, .. }) = view_row_menu {
        let mut m = RowMenu::new(Target { surface, paths, picked, on_scan }, x, y, page::menu_look(), page.icon_face, true);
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
        let paths = page.target_paths(100_000);
        let target = Target { surface: Surface::Search, picked: paths.len(), paths, on_scan: false };
        let mut m = RowMenu::new(target, r.x + 150.0, r.cy(), page::menu_look(), page.icon_face, true);
        for _ in 0..4 {
            m.menu.step(true);
        }
        page.row_menu = Some(m);
    }
    page.paint(&mut p, &view, None);
    bmp.write_png(out).map_err(|e| format!("{}: {e}", out.display()))
}

/// `--screenshot` with `--settings`: the window with the Settings page open, as Options >
/// Settings... shows it. Its store is the one that never writes, and its drives and lists are
/// [`settings_data::Env::demo`]'s (ten drives with `<section>+drives`): nothing of the user's is
/// read or written.
fn settings_picture(a: &Args, section: &str, page: &mut Page, gfx: &mut Gfx, out: &std::path::Path) -> Result<(), String> {
    let (id, shown, env) = settings_host::picture_section(section);
    let sec = sprawl_shell::prefs::Sec::by_id(id).ok_or_else(|| format!("no section {section}"))?;
    let at = sprawl_shell::prefs::Sec::ALL.iter().position(|s| *s == sec).unwrap_or(0);
    let mut sp = settings_host::build(shown, env, settings_host::store_for(false), at, page, page.dark);
    sp.group = a.group;
    if !a.find.is_empty() {
        sp.find_text(&a.find);
    }
    page.title = settings_host::TITLE.into();
    let (w, h) = a.size;
    let view = View { w, h, active: true, maximized: false, caret_on: true, bar_active: false };
    let mut bmp = mdshared_text::Bitmap::new((w * a.scale).round() as u32, (h * a.scale).round() as u32);
    let mut p = Painter::new(&mut bmp, gfx, a.scale);
    // drawn once so every part knows its place, then the picture
    for _ in 0..2 {
        settings_host::paint(page, &mut sp, &mut p, &view);
    }
    bmp.write_png(out).map_err(|e| format!("{}: {e}", out.display()))
}

fn seal_diagnostic_profile() {
    sprawl_shell::settings::READ_ONLY.store(true, Ordering::Relaxed);
    sprawl_advisor::set_read_only(true);
}

/// What File > Copy file and size info says on a tab with no table of the scan's files.
const COPY_INFO_REFUSAL: &str = "Copy file and size info: open Tree View or File View first.";

/// A picture or timed run is sealed. An interactive run can use its own profile.
fn run_policy(a: &Args) -> cleaners_page::Policy {
    cleaners_page::Policy::for_run(a.shot.is_some(), a.time || a.seconds.is_some() || a.map_times.is_some())
}

fn startup_settings(policy: cleaners_page::Policy, load: impl FnOnce() -> Settings + Send + 'static) -> Option<std::thread::JoinHandle<Settings>> {
    policy.profile.then(|| std::thread::spawn(load))
}

fn main() {
    let main = Instant::now();
    clock::born();
    let a = match args() {
        Ok(a) => a,
        Err(why) => {
            eprintln!("sprawl-next: {why}");
            std::process::exit(2);
        }
    };
    if let Some(out) = &a.shot {
        if let Err(e) = screenshot(&a, out) {
            eprintln!("sprawl-next: {e}");
            std::process::exit(1);
        }
        return;
    }
    let policy = run_policy(&a);
    if !policy.profile {
        seal_diagnostic_profile();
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
    if !a.query.is_empty() {
        // searched as soon as a place is read
        page.field.field_mut().set_text(&a.query);
    }
    let mut app = Next::new(page, reading, a.folders, a.time, a.seconds, marks);
    if let Some((folder, out)) = a.map_times {
        app.configure_benchmark(folder, out);
    }
    // `dark` is kept by the host through the system's settings changes (the toolkit's W14)
    // the map's 3D frame is shown by a composition layer in its slot (toolkit's J1 layers)
    let config = Config::new(page::TITLE).size(page::SIZE.0, page::SIZE.1).min_size(page::MIN_SIZE.0, page::MIN_SIZE.1).app_id("Sprawl").dark(dark).background_from_env().layers(true);
    if let Err(e) = host::run(config, app) {
        eprintln!("sprawl-next: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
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
        sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), &format!("sprawl-next-{tag}")).unwrap()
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
        let read = live.scan_worker_with(Source::Folder(folder.clone()), Progress::new(), |_| {}, move || vec![skipped]);
        assert_eq!(read().unwrap().nodes[ROOT].files, 0);
        let skipped = excluded.clone();
        let read = n.scan_worker_with(Source::Folder(folder.clone()), Progress::new(), |_| {}, move || vec![skipped]);
        assert_eq!(read().unwrap().nodes[ROOT].files, 1);
        n.configure_benchmark(folder.clone(), out.path().to_path_buf());
        let mut settings = Settings::default();
        settings.remember("oTreemap", "0");
        n.settings = Some(std::thread::spawn(move || settings));
        n.start(Instant::now(), |n, _, start| {
            assert_eq!(start.as_ref(), Some(&folder));
            let scan = n.scan_worker_with(Source::Folder(start.unwrap()), Progress::new(), |_| {}, move || vec![excluded]);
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
        let mut n = next();
        let out = temp("bench-profile");
        n.configure_benchmark(PathBuf::from(r"C:\fixture\map"), out.path().to_path_buf());
        let args = args_from(["--map-times", "fixture", "results"].into_iter().map(std::ffi::OsString::from)).unwrap();
        let policy = run_policy(&args);
        assert_eq!(policy, cleaners_page::Policy::SEALED);
        assert!(startup_settings(policy, || panic!("benchmark opened settings")).is_none());
        assert!(!n.saves);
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
        assert_eq!(n.command_paths(MAX_OPEN), std::slice::from_ref(&row));
        assert_eq!(n.command_paths(1), [row]);
        n.page.tab = page::FILES_TAB;
        assert!(n.command_paths(MAX_OPEN).is_empty(), "no row, nothing");
        n.page.tab = 2;
        assert!(n.command_paths(MAX_OPEN).is_empty(), "a tab with no page");
        n.page.tab = page::SEARCH_TAB;
        assert!(n.command_paths(MAX_OPEN).is_empty(), "Search's own: no result picked");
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
        assert!(n.page.header.status.text().starts_with("Filter \"a.*\": 1 files, "));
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
            move |batch| {
                // a slow disk: what is asked for meanwhile queues up behind this write
                std::thread::sleep(Duration::from_millis(30));
                w.lock().unwrap().push(batch.len());
                if batch.iter().any(|(k, _)| *k == "bad") {
                    return Err("Couldn't save the settings: denied".into());
                }
                f.lock().unwrap().extend(batch.iter().cloned());
                Ok(())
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
        assert_eq!(close_note(flushed, true).as_deref(), Some("Couldn't save the settings: denied"));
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
            move |_| {
                let _ = held.recv();
                Ok(())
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
        let note = close_note(flushed, false).unwrap();
        assert!(note.contains("took longer") && note.contains("CSV export"), "{note}");
        release.send(()).unwrap();
        assert!(finished_within(&export, Duration::from_secs(5)));
        assert_eq!(close_note(Ok(()), true), None, "nothing to say");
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
        let read = n.scan_worker_with(Source::Folder(fixture.path().to_path_buf()), Progress::new(), |_| {}, move || vec![skip]);
        assert_eq!(read().unwrap().nodes[ROOT].files, 1, "the profile's exclusions were not read");
        let mut n = n;
        n.write_setting("units", "uGB".into());
        assert!(n.writer.is_none() && n.draft_writer().is_none(), "and has no writer, nor a Save");
        assert_eq!(settings_host::store_for(n.saves), settings_data::Store::Never);
        // a window that is neither may write
        assert!(Next::new(Page::new(true, false, &Settings::default(), false), None, Vec::new(), false, None, Marks::default()).saves);
        // a picture: drawn and never a window
        assert_eq!(line(&["--screenshot", "out.png", "--dark"]).unwrap().shot, Some(PathBuf::from("out.png")));
        for bad in [&["--screenshot"][..], &["--screenshot", "--dark"], &["--seconds"], &["--seconds", "soon"], &["D:\\a", "--screenshot"]] {
            assert!(line(bad).is_err(), "{bad:?}");
        }
    }

    /// The window's writer over a temp file (never the user's), as the window makes its own:
    /// each batch through `save_settings_with`. Its first write waits for `gate`, so what is asked
    /// for meanwhile queues up behind it.
    fn writer_over(file: &Path, gate: Option<std::sync::mpsc::Receiver<()>>) -> SettingsWriter {
        let (file, mut gate) = (file.to_path_buf(), gate);
        SettingsWriter::spawn(
            move |batch| {
                if let Some(g) = gate.take() {
                    let _ = g.recv();
                }
                save_settings_with(batch, Settings::load_from(&file), |s| s.save_unstamped_to(&file))
            },
            |_| {},
        )
    }

    /// The Settings page as the window opens it, over `file`, its Save through the window's
    /// writer (`draft_writer`, with the temp file's save).
    fn settings_over(n: &mut Next, file: &Path) -> Box<settings_page::SettingsPage> {
        let mut sp = settings_host::build(n.page.settings.clone(), settings_data::Env::demo(), settings_data::Store::File(file.to_path_buf()), 0, &n.page, true);
        let p = file.to_path_buf();
        sp.draft.writer = n.draft_writer_with(move |s: &mut Settings| s.save_unstamped_to(&p));
        assert!(sp.draft.writer.is_some());
        sp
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
        assert_eq!(sp.save(), settings_page::Outcome::Saved(vec!["units"]));
        release.join().unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("units=uKB\r\n") && text.contains("keepMe=1\r\n"), "the Save's value is the last written: {text}");
        assert_eq!(n.writer.as_ref().unwrap().flush(Duration::from_secs(5)), Ok(()));
        assert!(std::fs::read_to_string(&file).unwrap().contains("units=uKB\r\n"), "and nothing lands after it");
        // the draft is the file as written, nothing left to save; the window takes the unit
        assert_eq!(sp.draft.settings.get("units"), Some("uKB"));
        assert!(!sp.draft.dirty());
        n.settings_open = Some(sp);
        assert_eq!(n.take_saved(&WINDOW, &["units"]), Some(0));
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
        sp.draft.set("decimal", "1");
        assert_eq!(sp.ask_close(), settings_page::Outcome::Redraw);
        assert!(sp.closing());
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        assert_eq!(sp.key(&KeyName::Char('s'), ctrl, None), settings_page::Outcome::Quit);
        assert!(!sp.closing() && !sp.draft.dirty());
        let disk = Settings::load_from(&file);
        assert_eq!((disk.get("decimal"), disk.get("oHeader"), disk.get("keepMe")), (Some("1"), Some("0"), Some("1")));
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
        assert_eq!(sp.save(), settings_page::Outcome::Saved(vec!["oHeader"]));
        n.settings_open = Some(sp);
        n.take_saved(&WINDOW, &["oHeader"]);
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
        save_settings_with(&batch, Settings::default(), |s| s.save_unstamped_to(&p)).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("nextWindow=placed\r\n") && text.contains("nextSearchColumns=columns\r\n"), "{text}");
        assert!(!text.contains("settingsSchema"), "not stamped: {text}");
        // what the save says went wrong is the footer's line
        let failed = save_settings_with(&batch, Settings::default(), |_| Err(std::io::Error::other("denied")));
        assert_eq!(failed, Err("Couldn't save the settings: denied".to_string()));
    }

    #[test]
    fn scan_here_reads_a_rows_folder_or_a_files_own_and_nothing_that_is_gone() {
        let dir = two_folders();
        let keep = dir.path().join("keep");
        assert_eq!(folder_to_scan(keep.clone()), Some(keep.clone()));
        assert_eq!(folder_to_scan(keep.join("keep.bin")), Some(keep.clone()));
        assert_eq!(folder_to_scan(dir.path().join("gone").join("x.bin")), None);
        assert!(open_path(&dir.path().join("gone")).unwrap_err().contains("isn't there any more"));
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
        let hits = find::search(&n.page.places, ".bin", n.page.sort(), 1, &AtomicBool::new(false)).unwrap();
        assert!(n.page.set_hits(hits, 1));
        assert_eq!(n.page.hits.rows.len(), 3);
        (n, dir)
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
        assert_eq!((t.picked, t.paths), (2, vec![path(&n, 1), path(&n, 2)]));
        assert_eq!(n.page.cursor, Some(2));
        // on a result that is not picked: it alone, and Explorer's menu for it with a count of one
        assert_eq!(n.search_menu(0, true, false), Some(SearchMenu::Windows(path(&n, 0), 1)));
        assert!(n.page.picks.is_empty() && n.page.cursor == Some(0));
        // one result picked, Shift+right-click on it: Explorer's menu
        n.page.toggle_pick(1);
        assert_eq!(n.search_menu(1, true, false), Some(SearchMenu::Windows(path(&n, 1), 1)));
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

    #[test]
    fn one_dialog_turn_serves_select_folder_and_open_csv() {
        let turn = DialogTurn::take().expect("no dialog open");
        assert!(DialogTurn::take().is_none(), "the other picker waits for the first to close");
        drop(turn);
        assert!(DialogTurn::take().is_some(), "given back when the dialog closed");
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
        let f = Frame { view: &WINDOW, pal: &pal, ink: &ink, high_contrast: false, icon_face: false, tree: tree.as_ref(), focused: true, whole: None, began: None, scan_id: 0, scanning: false, filtered: false };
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
        let read = scan_reader(Source::Folder(dir.path().to_path_buf()), move || list, shown.clone(), move |own| tx.send(own).unwrap());
        let tree = read().unwrap();
        let own = rx.try_recv().expect("handed over");
        assert!(own.excludes(&dir.path().join("skip").join("skip.bin")) && !Arc::ptr_eq(&own, &shown));
        assert!(!tree.nodes.iter().any(|n| n.name == "skip.bin"), "nothing under the skipped folder");
        assert_eq!(tree.nodes[ROOT].size, 100);
        // with no list, both are read, on the progress shown
        let read = scan_reader(Source::Folder(dir.path().to_path_buf()), Vec::new, shown.clone(), |_| panic!("nothing to hand over"));
        assert_eq!(read().unwrap().nodes[ROOT].size, 5100);
        assert!(shown.items() > 0);
        // Stop pressed while the list was being read: no walk
        let stopped = Progress::new();
        let s = stopped.clone();
        let read = scan_reader(Source::Folder(dir.path().to_path_buf()), move || {
            s.cancel();
            Vec::new()
        }, stopped, |_| {});
        assert_eq!(read().unwrap_err().kind(), std::io::ErrorKind::Interrupted);
        // Stop pressed as the new progress was handed over: the window passes it on
        let mut n = next();
        n.scan_gen = 3;
        let shown = Progress::new();
        n.page.header.job = Some(Job { subject: dir.path().to_path_buf(), progress: shown.clone(), started: Instant::now() });
        shown.cancel();
        let own = Progress::new();
        n.skipping(2, own.clone());
        assert!(Arc::ptr_eq(&n.page.header.job.as_ref().unwrap().progress, &shown), "an older scan's is ignored");
        n.skipping(3, own.clone());
        assert!(own.is_cancelled() && Arc::ptr_eq(&n.page.header.job.as_ref().unwrap().progress, &own));
        // a folder given at start, for Search
        let place = find::scan(dir.path(), &skips).unwrap();
        assert!(place.ix.len() > 1 && (0..place.ix.len() as u32).all(|id| place.ix.name(id) != "skip.bin"));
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
        n.copy_info(&WINDOW);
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
            assert!(find::pending_with(&[], policy.profile, || panic!("sealed startup looked for saved scans")).is_empty());
        }
        assert!(startup_settings(cleaners_page::Policy::LIVE, Settings::default).unwrap().join().is_ok());
    }

    #[test]
    fn window_close_drains_the_latest_cleaners_memory_and_combines_failures() {
        let (pg, saved) = cleaners_page::tests::queued_saves_for_close();
        let mut n = next();
        n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(pg);
        let writer = SettingsWriter::spawn(|_| Err("Couldn't save the settings: denied".into()), |_| {});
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
            let result = open_each(&paths, |path| {
                called.push(path.to_path_buf());
                if failed == Some(called.len() - 1) { Err("open failed".into()) } else { Ok(path.display().to_string()) }
            });
            assert_eq!(called, paths);
            assert_eq!(result, Some(failed.map_or(Ok("three".into()), |_| Err("open failed".into()))));
        }
        assert!(open_each(&[], |_| panic!("nothing to open")).is_none());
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
        let result = open_path_with(&path, |attempt| {
            assert_eq!(attempt, path);
            Err(std::io::Error::other("fixture Explorer failure"))
        });
        n.worker_note(result);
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
        let gone = open_path(&dir.path().join("gone")).unwrap_err();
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
        assert!(n.scan_here_answer(stale, None).is_none());
        assert!(pg.borrow().bar_pieces().iter().any(|p| p.text == "An older Cleaners note."));
        assert!(n.scan_here_answer(current, None).is_none());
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
        n.copy_info(&WINDOW);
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

    #[test]
    fn settings_dont_open_over_a_review_sheet() {
        let mut n = next();
        n.page.tab = 2;
        n.page.slots[2] = tabs::Slot::built(Busy { sheet: true, running: false });
        assert!(!n.open_settings_page() && n.settings_open.is_none());
        assert_eq!(n.page.said.as_deref(), Some(settings_host::SETTINGS_OVER_REVIEW));
        // the sheet closed: Settings opens
        n.page.slots[2] = tabs::Slot::built(Busy { sheet: false, running: false });
        assert!(n.open_settings_page() && n.settings_open.is_some());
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
            assert!(!n.take_background());
            n.page.tree.as_ref().unwrap().nodes[0].size
        };
        assert_eq!(ran(&mut n, 5), 20, "into the scan it ran on");
        // another scan that began at the same moment (a CSV's file time can make two equal):
        // it keeps its own reading
        assert_eq!(ran(&mut n, 6), 30);
        assert_eq!(ran(&mut n, 0), 30, "nor into no scan");
    }
}
