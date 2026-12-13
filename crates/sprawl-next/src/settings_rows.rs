//! The rows of each Settings section, built from the shared descriptions (`sprawl_shell::prefs`)
//! and the draft ([`crate::settings_data`]) as the toolkit's `settings::Form` takes them: every
//! group a heading and a card, every setting a row with its control at the right.
//!
//! A row's `id` is its place in [`Built::slots`] plus one; the slot says what the row is and what
//! a change or a press of it means. Marks (a dropdown, a slider, a note, a disabled row, a button
//! in the row) are put on the form by id after it is made, and again when it is remade.

use crate::theme_style::DrawTheme;
use mdshared_ui::gfx::{Face, Painter, Rect, Wrap};
use mdshared_ui::theme::Palette;
use mdshared_ui::settings::{Form, FieldSuffix, Row, RowControls, Style, Value};
use sprawl_advisor::{config::Provider, llm::models};
use sprawl_shell::prefs::{self, Kind, Pref, Sec};
use sprawl_shell::wizard_logic;

use crate::settings_data::{not_wired, not_wired_reason, typed, Draft, OPEN_LOCAL, OPEN_ROAMING, RECOVERY, RECOVERY_HELP};
use crate::settings_ai::{Action as AiAction, Field as AiField};

/// What a row says of what a run that reads none of the user's data did not read (the recent
/// searches, History on disk): never a count or a "Nothing yet" it does not know.
pub const NOT_READ: &str = "This run reads none of your data.";

/// The registry backups in a run that reads none of the user's data (a picture's, a timed run).
pub const BACKUPS_NOT_READ: &str = "This run reads none of your data, so it lists no backups.";
const AI_ACTION_SLOT: usize = AiField::Effort as usize + 1;
const AI_RISK_SLOT: usize = AI_ACTION_SLOT + AiAction::Remove as usize + 1;

/// What a button in a row does. `NotWired` ones are shown, as the mockup has them, and do
/// nothing yet: the page says which function of the WinUI front end each one is waiting for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Opens the folder holding the settings (Roaming), or the scan history and logs (Local).
    OpenRoaming,
    OpenLocal,
    /// History on disk's Clear: the first press arms it, the second clears what the count
    /// showed (`sprawl_shell::history_disk`).
    HistoryClear,
    /// Opens the folder the browser clean-ups copy a database to before they edit it
    /// (`sprawl_shell::reg_backups::browser_backup_folder`).
    OpenBrowserBackups,
    /// Clear recent searches now (1.0.16's `PfB_recentClear`): the window clears them at once,
    /// pinned ones stay.
    ClearRecent,
    /// Restore preference defaults (1.0.16's `PfB_resetAll`): staged in the draft, as a Reset is.
    RestoreDefaults,
    Ai(AiAction),
    AiData(crate::settings_ai_data::Action),
    /// Copy the command that adds Sprawl to Claude Code.
    CopyMcpSetup,
    /// Nothing yet; the text is the WinUI function that does it, and [`unwired_reason`] what
    /// the row says.
    NotWired(&'static str),
}

/// What the row of a button that is not wired says, by the WinUI function it waits for.
pub fn unwired_reason(why: &str) -> &'static str {
    match why.split(':').next().unwrap_or(why) {
        "PfB_progAdd" => sprawl_shell::later::PROGRAM_FOLDERS,
        _ => crate::settings_data::RETURNS_LATER,
    }
}

/// What a row stands for.
#[derive(Clone, Debug, PartialEq)]
pub enum Slot {
    /// A setting of the draft, by key.
    Pref(&'static str),
    Ai(AiField),
    /// A fixed drive Search may read (its root, `D:\`).
    Drive(String),
    /// One optional Search results column.
    SearchColumn(usize),
    /// An entry of a list kept in the draft (`programFolders`), with its Remove button: its
    /// place in the whole list.
    Item(&'static str, usize),
    /// The row that pages a long list (`programFolders`, `searchDrivesOn`, `neverTouch`,
    /// `registryBackups`): Previous and Next.
    Pages(&'static str),
    /// A Keep of the Advisor's Keep list, by its path as the row shows it (Remove takes it off
    /// at once), and the row to type one to Add (at once).
    KeepItem(String),
    KeepAdd,
    /// A registry backup of the list the page holds ([`crate::settings_data::Env::backups`]), by
    /// its place in the whole list: its Put back asks first, and acts at once.
    Backup(usize),
    /// A button.
    Act(Act),
    /// An option of the Theme page, by its key.
    Look(&'static str),
    /// A line of text or a heading's helper: nothing to change.
    Plain,
}

/// A mark put on a row by id.
#[derive(Clone, Debug)]
enum Mark {
    Dropdown,
    Slider,
    Note,
    /// A row with nothing to press: its label, its line under it (or its value), and no
    /// control.
    Value,
    Child,
    Controls(RowControls),
    Suffix(FieldSuffix),
    Describe(String),
    /// Disabled, with this line in the place of its help.
    Disabled(String),
    /// A note that wraps into its card as one block.
    Paragraph(String),
}

const PARAGRAPH_LINE: f32 = 18.0;

#[derive(PartialEq)]
struct Paragraph {
    id: u32,
    lines: Vec<String>,
    reserved_rows: usize,
}

/// A section's form, and what its rows stand for.
pub struct Built {
    pub form: Form,
    pub slots: Vec<Slot>,
    /// The headings, in order: the groups the rail lists under the section.
    pub headings: Vec<String>,
    /// The id of the first row after each heading, to bring it into view.
    pub first: Vec<u32>,
    /// Which heading, when only one group is in the form.
    pub only: Option<usize>,
    /// The first row of each setting, a list's or a button's too (and `recovery`).
    keys: Vec<(&'static str, u32)>,
    /// The number rows typed in a box (their value is text).
    typed: Vec<u32>,
    /// The page's count of draft changes when this form last took the draft's values.
    pub synced: u64,
    marks: Vec<(u32, Mark)>,
    paragraphs: Vec<Paragraph>,
    form_style: Style,
    group_help: Vec<(String, String)>,
    drawn_at: Rect,
    root_dropdown: Option<RootDropdown>,
}

struct RootDropdown {
    row: u32,
    bounds: Rect,
    scale: f32,
    under: Option<mdshared_text::Bitmap>,
}

impl Built {
    /// The first row of setting `key` (the button or the first row of a list built by its own
    /// code), for Find to put the keyboard on it.
    pub fn id_of(&self, key: &str) -> Option<u32> {
        self.keys.iter().find(|(k, _)| *k == key).map(|(_, id)| *id).or_else(|| self.slots.iter().position(|s| matches!(s, Slot::Pref(k) if *k == key)).map(|i| i as u32 + 1))
    }

    /// The heading row `id` is under (an index of `headings`).
    pub fn heading_of(&self, id: u32) -> usize {
        self.first.iter().rposition(|f| *f <= id).unwrap_or(0)
    }

    /// The row of Theme option `key`.
    pub fn look_id(&self, key: &str) -> Option<u32> {
        self.slots.iter().position(|s| matches!(s, Slot::Look(k) if *k == key)).map(|i| i as u32 + 1)
    }

    pub fn slot(&self, id: u32) -> Option<&Slot> {
        self.slots.get(id as usize - 1)
    }
}

/// One line: the first sentence of a longer help text.
fn first_sentence(s: &str) -> String {
    let first = s.split_once(". ").map_or(s, |(a, _)| a);
    first.split_once("; ").map_or(first, |(a, _)| a).trim_end_matches('.').to_string()
}

/// The words under a switch or a choice, where the WinUI front end shows some (and the mockup).
fn help_of(p: &Pref) -> String {
    match p.key {
        "privacyCleaners" => "Cookies, history and Explorer's recent lists. Never ticked for you.".into(),
        "scanExclude" => "Full paths separated by semicolons".into(),
        "searchSnapshots" => "Search applies this change when the save completes".into(),
        "snapshots" => "After each scan Sprawl saves a snapshot on this PC only.".into(),
        "snapshot_cap_mb" => "Checked at each save; newest scans are kept.".into(),
        "tuneKeepFull" => p.help.into(),
        "alertLow" => "Checks fixed drives every four hours and warns at most once a week per drive.".into(),
        "alertGrowth" => "Uses recent scans in History. Keep scan history to include new scans.".into(),
        "alertDailyScan" => "Saves folder sizes from your user folder at low priority.".into(),
        "startTab" | "oAlwaysAdmin" | "offline" | "searchHistory" => first_sentence(p.help),
        crate::mcp_bridge::DISK_PERMISSION => "Lets programs on your account ask Sprawl to read folders that only an administrator can read.".into(),
        _ => String::new(),
    }
}

#[cfg(test)]
#[test]
fn alert_rows_explain_what_the_checks_read() {
    let help = |key| help_of(sprawl_shell::prefs::PREFS.iter().find(|p| p.key == key).unwrap());
    assert!(help("alertLow").contains("fixed drives"));
    assert!(help("alertGrowth").contains("recent scans in History"));
    assert!(help("alertDailyScan").contains("at low priority"));
}

#[cfg(test)]
#[test]
fn settings_shows_setup_ai_choices_and_allows_editing_community_downloads() {
    use crate::settings_data::{Env, Store, WIZARD_PROVIDER};
    use sprawl_shell::settings::Settings;
    let mut settings = Settings::default();
    settings.remember(WIZARD_PROVIDER, "open-ai");
    settings.remember("aiWebLookup", "1");
    settings.remember("communityFetch", "1");
    let draft = Draft::new(settings, Env::default(), Store::Never);
    let mut rows = build(&draft, Sec::Ai, None, 0);
    rows.refresh(&draft, true);
    assert_eq!(rows.form.value(rows.id_of("ai").unwrap()), Some(Value::Choice(4)));
    let web = rows.id_of("aiWebLookup").unwrap();
    assert_eq!(rows.form.value(web), Some(Value::Bool(true)));
    assert!(rows.form.disabled_reason(web).is_some());
    let community = rows.id_of("communityFetch").unwrap();
    assert_eq!(rows.form.value(community), Some(Value::Bool(true)));
    assert_eq!(rows.form.disabled_reason(community), None);
}

#[cfg(test)]
#[test]
fn the_wizard_renders_the_full_privacy_recycle_bin_and_network_disclosures() {
    let d = Draft::for_setup(Default::default(), Default::default(), crate::settings_data::Store::Never);
    let painted_text = |section| {
        build_setup(&d, section, 0).form.rows().iter().filter_map(|row| match row {
            Row::Toggle { label, .. } => Some(label.clone()),
            _ => None,
        }).collect::<Vec<_>>()
    };
    let cleaning = painted_text(5);
    for key in ["privacyCleaners", "recycleOwn"] {
        assert!(cleaning.iter().any(|label| label == prefs::get(key).unwrap().help));
    }
    assert!(painted_text(1).iter().any(|label| label.contains("may read small text files") && label.contains("request log")));
    assert!(painted_text(0).iter().any(|label| label.contains("Ctrl+Shift+S") && label.contains("nothing else that sends data")));
}

#[cfg(test)]
#[test]
fn saved_scan_controls_describe_saving_and_retention() {
    let help = |key| help_of(sprawl_shell::prefs::PREFS.iter().find(|p| p.key == key).unwrap());
    assert_eq!(help("searchSnapshots"), "Search applies this change when the save completes");
    assert_eq!(help("snapshots"), "After each scan Sprawl saves a snapshot on this PC only.");
    assert_eq!(help("snapshot_cap_mb"), "Checked at each save; newest scans are kept.");
    assert_eq!(help("tuneKeepFull"), "Older ones keep only folder totals.");
}

struct Rows<'a> {
    d: &'a Draft,
    rows: Vec<Row>,
    slots: Vec<Slot>,
    marks: Vec<(u32, Mark)>,
    headings: Vec<String>,
    first: Vec<u32>,
    group_help: Vec<(String, String)>,
    /// A heading was just pushed: the next row is the group's first.
    fresh: bool,
    /// The setting whose first row comes next, and the first rows recorded.
    key: Option<&'static str>,
    keys: Vec<(&'static str, u32)>,
    typed: Vec<u32>,
    /// The page of a long list shown (`programFolders`).
    list_page: usize,
}

impl<'a> Rows<'a> {
    fn new(d: &'a Draft, list_page: usize) -> Rows<'a> {
        Rows { d, rows: Vec::new(), slots: Vec::new(), marks: Vec::new(), headings: Vec::new(), first: Vec::new(), group_help: Vec::new(), fresh: false, key: None, keys: Vec::new(), typed: Vec::new(), list_page }
    }
}

impl<'a> Rows<'a> {
    fn header(&mut self, text: &str) {
        self.rows.push(Row::header(text));
        self.headings.push(text.to_string());
        self.fresh = true;
    }

    /// Adds a row for `slot`, whose id the closure is given; returns the id.
    fn add(&mut self, slot: Slot, make: impl FnOnce(u32) -> Row) -> u32 {
        let id = self.slots.len() as u32 + 1;
        self.slots.push(slot);
        self.push_row(id, make);
        id
    }

    fn push_row(&mut self, id: u32, make: impl FnOnce(u32) -> Row) {
        self.rows.push(make(id));
        if std::mem::take(&mut self.fresh) {
            self.first.push(id);
        }
        if let Some(key) = self.key.take() {
            self.keys.push((key, id));
        }
    }

    fn mark(&mut self, id: u32, m: Mark) {
        self.marks.push((id, m));
    }

    fn describe(&mut self, heading: &str, text: &str) {
        self.group_help.push((heading.to_string(), text.to_string()));
    }

    /// A line of plain information: one row for each sentence, as a note is one line.
    fn note(&mut self, text: &str) {
        for sentence in text.split_inclusive(". ") {
            let id = self.add(Slot::Plain, |id| Row::toggle(id, sentence.trim(), false));
            self.mark(id, Mark::Note);
        }
    }

    /// Plain information under the row before it, as one block that wraps into its card (a
    /// `\n` starts a line): the toolkit's paragraph, with no line above it or inside it.
    fn paragraph(&mut self, text: &str) -> u32 {
        let id = self.add(Slot::Plain, |id| Row::toggle(id, text, false));
        self.mark(id, Mark::Paragraph(text.into()));
        id
    }

    /// A button row: the label, a button at the right, perhaps a line under the label.
    fn action(&mut self, act: Act, label: &str, button: &str, help: &str) -> u32 {
        let id = self.add(Slot::Act(act), |id| Row::action(id, label, button));
        if !help.is_empty() {
            self.mark(id, Mark::Describe(help.to_string()));
        }
        id
    }

    // Reserve ids for optional AI rows so changing their visibility preserves the
    // identity of the other controls, including text fields with active selections.
    fn ai_row(&mut self, base: usize, slot: Slot, make: impl FnOnce(u32) -> Row) -> u32 {
        let offset = match slot {
            Slot::Ai(field) => field as usize,
            Slot::Act(Act::Ai(action)) => AI_ACTION_SLOT + action as usize,
            Slot::Plain => AI_RISK_SLOT,
            _ => unreachable!("provider editor slot"),
        };
        self.slots[base + offset] = slot;
        let id = (base + offset + 1) as u32;
        self.push_row(id, make);
        id
    }

    fn ai_choice(&mut self, base: usize, field: AiField, label: &str, labels: &[&str], at: usize) {
        self.key = Some(field.key());
        let id = self.ai_row(base, Slot::Ai(field), |id| Row::choice(id, label, labels, at));
        self.mark(id, Mark::Dropdown);
    }

    fn ai_text(&mut self, base: usize, field: AiField, label: &str, value: &str, hint: &str) {
        self.key = Some(field.key());
        self.ai_row(base, Slot::Ai(field), |id| {
            let row = Row::text(id, label, value).placeholder(hint);
            if field == AiField::Key { row.secret() } else { row }
        });
    }

    fn ai_action(&mut self, base: usize, action: AiAction, label: &str, button: &str, hint: &str) {
        let id = self.ai_row(base, Slot::Act(Act::Ai(action)), |id| Row::action(id, label, button));
        if !hint.is_empty() { self.mark(id, Mark::Describe(hint.into())); }
    }

    fn ai(&mut self) {
        let base = self.slots.len();
        self.slots.resize(base + AI_RISK_SLOT + 1, Slot::Plain);
        let editor = &self.d.ai;
        let ai = &editor.config;
        let fields = wizard_logic::provider_fields(ai.provider);
        let labels: Vec<_> = Provider::ALL.iter().map(|p| p.label()).collect();
        let at = Provider::ALL.iter().position(|p| *p == ai.provider).unwrap_or(0);
        self.ai_choice(base, AiField::Provider, "Provider", &labels, at);
        if !ai.customs.is_empty() {
            let mut names = vec!["Choose a saved provider…"];
            names.extend(ai.customs.iter().map(|entry| entry.name.as_str()));
            let at = editor.saved_provider_pick();
            self.ai_choice(base, AiField::Saved, "Saved providers", &names, at);
        }
        if fields.url {
            let presets = models::preset_names();
            let names: Vec<_> = presets.iter().map(String::as_str).collect();
            self.ai_choice(base, AiField::Service, "Service", &names, models::preset_index(&ai.base_url));
            self.ai_text(base, AiField::Address, "Server address", &ai.base_url, "https://api.openai.com/v1");
            self.ai_text(base, AiField::Name, "Name for this provider", &ai.custom, "Optional");
        }
        if fields.key {
            let hint = if editor.key_read_failed { "Couldn't check the saved API key" } else { wizard_logic::key_hint(editor.forgetting(), editor.has_key) };
            self.ai_text(base, AiField::Key, "API key", editor.typed(), hint);
        }
        if fields.model {
            let hint = if ai.provider == Provider::OpenAi { "Enter a model name" } else { "Provider default" };
            self.ai_text(base, AiField::Model, "Model", &ai.model, hint);
            let choices = editor.model_choices();
            if !choices.is_empty() {
                let mut labels = vec!["Choose a model…"];
                labels.extend(choices.iter().map(String::as_str));
                self.ai_choice(base, AiField::ModelList, "Available models", &labels, editor.model_pick());
            }
            let levels = editor.effort_levels();
            if !levels.is_empty() {
                let default = wizard_logic::effort_default(ai.provider, &levels);
                let mut labels = vec![default.as_str()];
                labels.extend(levels.iter().map(String::as_str));
                let at = wizard_logic::effort_pick(&levels, ai.efforts.get(ai.model.trim()));
                self.ai_choice(base, AiField::Effort, "Reasoning effort", &labels, at);
            }
        }
        if fields.codex_risk {
            let id = self.ai_row(base, Slot::Plain, |id| Row::toggle(id, sprawl_advisor::llm::codex::RISK, false));
            self.mark(id, Mark::Paragraph(sprawl_advisor::llm::codex::RISK.into()));
        }
        if fields.model {
            let help = if fields.load_models { "Checks the server and loads its list of models." } else { "Sends a short test message using your sign-in." };
            self.ai_action(base, AiAction::Test, "Check the AI connection", "Test connection", help);
        }
        if fields.key && editor.has_key && !editor.forgetting() {
            self.ai_action(base, AiAction::Forget, "Forget the saved API key", "Forget key", "The key is removed when you save.");
        }
        if fields.url && editor.has_saved_provider() {
            self.ai_action(base, AiAction::Remove, "Remove this saved provider", "Remove", "The provider is removed when you save.");
        }
        self.ai_action(base, AiAction::Detect, "Find providers on this PC", "Detect local providers", "");
        if editor.detected.as_ref().is_some_and(|found| found.suggest().provider != Provider::Off) {
            self.ai_action(base, AiAction::UseDetected, "Use the suggested provider", "Use detected provider", "");
        }
    }

    /// The words of a setting's row: its name, without what its group already says.
    fn label_of(p: &Pref) -> String {
        let label = p.label.trim_end_matches(" (as administrator)");
        match label.split_once(": ") {
            Some(("Duplicates", rest)) => {
                let mut c = rest.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            }
            _ => label.to_string(),
        }
    }

    /// The row of a setting of the draft by its kind.
    fn pref(&mut self, p: &'static Pref) {
        let v = self.d.get(p.key).to_string();
        let help = if self.d.setup { String::new() } else { help_of(p) };
        let label = Self::label_of(p);
        let label = label.as_str();
        let id = match &p.kind {
            Kind::Switch(_) => self.add(Slot::Pref(p.key), |id| Row::toggle(id, label, v == "1").help(help)),
            // a wide range is typed, as the WinUI front end types every number, so that every
            // value in it is reachable (Save says when the text is not one); a narrow one steps
            // by one
            Kind::Number(k, unit) if typed(k) => {
                let label = format!("{label} ({unit})");
                let id = self.add(Slot::Pref(p.key), |id| Row::text(id, label, v.clone()).placeholder(format!("{} to {}", k.floor, k.max)).help(help));
                self.typed.push(id);
                id
            }
            Kind::Number(k, unit) => {
                let (lo, hi) = (k.floor as i32, k.max.min(i32::MAX as u64) as i32);
                let value = v.parse().unwrap_or(k.default as i32);
                self.add(Slot::Pref(p.key), |id| Row::number(id, label, value, lo, hi).unit(*unit).help(help))
            }
            Kind::Choice(items, _) => {
                let id = self.add(Slot::Pref(p.key), |id| Row::choice(id, label, items, v.parse().unwrap_or(0)).help(help));
                self.mark(id, Mark::Dropdown);
                id
            }
            Kind::Text(ph) => self.add(Slot::Pref(p.key), |id| Row::text(id, label, v.clone()).placeholder(*ph).help(help)),
            Kind::Range(max, start) => {
                let value = v.parse().unwrap_or(*start as i32);
                let id = self.add(Slot::Pref(p.key), |id| Row::number(id, label, value, 0, *max as i32).unit("%"));
                self.mark(id, Mark::Slider);
                id
            }
            Kind::Custom => return,
        };
        if matches!(p.key, "adminShellMenu" | "adminHandOff" | "adminClaudeCode" | "adminUserTools" | "adminMcpDisk") {
            self.mark(id, Mark::Child);
        }
        if p.key == "uninstaller" {
            // Browse picks the file with the system's dialog, which a picture and a test do not
            // open; the page tells the host to (Outcome::BrowseUninstaller) when the button is pressed.
            self.mark(id, Mark::Suffix(FieldSuffix::new().button("Browse\u{2026}")));
        }
    }

    /// The row that turns the pages of list `list` (`what` names its items), when it has more
    /// than one: which are shown, and Previous and Next.
    fn pages(&mut self, list: &'static str, what: &str, range: std::ops::Range<usize>, n: usize, pages: usize) {
        if pages > 1 {
            let said = format!("{what} {} to {} of {n}", range.start + 1, range.end);
            let id = self.add(Slot::Pages(list), |id| Row::action(id, said, "Next"));
            let back = if range.start > 0 { "Previous" } else { "" };
            let next = if range.end < n { "Next" } else { "" };
            // Next ends where the list's own buttons end (Remove, Put back, Add): the toolkit holds
            // an empty overflow slot right of a Controls button, except in a row with a dropdown
            // label, whose button sits at the row's edge. No menu is given, so no dropdown is
            // drawn and none is a Tab stop. (2.1: a toolkit `RowControls` option for this.)
            self.mark(id, Mark::Controls(RowControls::new().pill(back).pill_pressable(true).button(next).dropdown_label("")));
        }
    }

    /// The rows of a setting built by its own code.
    fn custom(&mut self, p: &'static Pref) {
        // the draft outlives this builder: its lists are read while rows are added
        let d = self.d;
        let env = &d.env;
        match p.key {
            "programFolders" => {
                let paths = sprawl_advisor::program_folders::parse(self.d.get("programFolders")).unwrap_or_default();
                // Sprawl 2.1 (wizard.rs `PfB_progAdd`): Add folder opens the system's folder dialog
                // and checks the pick with `wizard_logic::checked_program_folder`.
                let help = if paths.is_empty() { "Nothing added yet. Program Files is always checked." } else { "Program Files is always checked." };
                self.action(Act::NotWired("PfB_progAdd: the folder dialog and checked_program_folder"), p.label, "Add folder\u{2026}", help);
                // a page of them at a time, as the WinUI front end shows them (`page_range`)
                let (range, pages) = wizard_logic::page_range(paths.len(), self.list_page);
                for (i, path) in paths.iter().enumerate().skip(range.start).take(range.len()) {
                    let text = path.display().to_string();
                    // the action row's own button, so it lines up with the other buttons'
                    // right edge (a Controls mark leaves room for an overflow button)
                    self.add(Slot::Item("programFolders", i), |id| Row::action(id, text, "Remove"));
                }
                self.pages("programFolders", "Folders", range, paths.len(), pages);
            }
            "searchDrivesOn" => {
                let on: Vec<String> = self.d.get("searchDrivesOn").split(',').map(|s| s.trim().to_lowercase()).collect();
                if env.drives.is_empty() {
                    self.note("No fixed drive found.");
                }
                // a page of them at a time, as the WinUI front end shows them (ten drives would
                // not fit a small window)
                let (range, pages) = wizard_logic::page_range(env.drives.len(), self.list_page);
                for (root, name) in &env.drives[range.clone()] {
                    let drive = root.trim_end_matches('\\').to_string();
                    let label = if name.is_empty() { format!("Also read drive {drive}") } else { format!("Also read drive {drive} ({name})") };
                    let value = on.contains(&root.to_lowercase());
                    self.add(Slot::Drive(root.clone()), |id| Row::toggle(id, label, value));
                }
                self.pages("searchDrivesOn", "Drives", range, env.drives.len(), pages);
            }
            "searchColumns" => {
                self.note("Search columns. Name is always shown.");
                let hidden = sprawl_shell::search_logic::hidden_from(d.get("searchColumns"));
                for (i, label) in [(1, "Size"), (2, "Allocated"), (3, "Modified"), (4, "Folder")] {
                    self.add(Slot::SearchColumn(i), |id| Row::toggle(id, label, hidden & (1 << i) == 0));
                }
            }
            "recentSearches" => {
                // 1.0.16's `PfB_recentClear`: the recent searches go, the pinned ones stay
                let said = match env.recent {
                    Some(0) => "None kept".to_string(),
                    Some(n) => format!("{} kept", sprawl_shell::format::thousands(n as u64)),
                    None => NOT_READ.to_string(),
                };
                self.action(Act::ClearRecent, p.label, "Clear recent searches now", &said);
            }
            "neverTouch" => {
                // Add and Remove act at once on the Advisor's memory, saved at once (1.0.16's
                // `PfB_keepAdd` and `PfB_unkeep`): a Keep staged behind Save could let a
                // clean-up take it meanwhile
                let Some(kept) = env.kept.clone() else {
                    self.note("Couldn't read the Keep list.");
                    return;
                };
                if kept.is_empty() {
                    self.note(sprawl_shell::remembered::KEEP_EMPTY);
                }
                // a page of them at a time, as the WinUI front end shows them (`page_range`)
                let (range, pages) = wizard_logic::page_range(kept.len(), self.list_page);
                for path in &kept[range.clone()] {
                    // the action row's own button: its right edge is Add's
                    self.add(Slot::KeepItem(path.clone()), |id| Row::action(id, path.clone(), "Remove"));
                }
                let id = self.add(Slot::KeepAdd, |id| Row::text(id, "Keep another path", "").placeholder(sprawl_shell::remembered::KEEP_PLACEHOLDER));
                self.mark(id, Mark::Suffix(FieldSuffix::new().button("Add")));
                self.note(sprawl_shell::remembered::KEEP_AT_ONCE);
                self.pages("neverTouch", "Keeps", range, kept.len(), pages);
            }
            "registryBackups" => {
                use sprawl_shell::reg_backups;
                let list = env.backups.as_deref().unwrap_or_default();
                match &env.backups {
                    None => self.note(BACKUPS_NOT_READ),
                    Some(b) if b.is_empty() => self.note(reg_backups::NONE_YET),
                    Some(_) => {}
                }
                // a page of them at a time, as 1.0.16 shows them (`page_range`): the part's
                // title, when it was written and its values under it, and Put back at the right,
                // only where the backup's record completed (`put_back_offered`)
                let (range, pages) = wizard_logic::page_range(list.len(), self.list_page);
                for (i, bk) in list.iter().enumerate().skip(range.start).take(range.len()) {
                    // a stamp too far out is left out, as 1.0.16 leaves it out
                    let Some(line) = reg_backups::line(bk) else { continue };
                    if sprawl_advisor::regclean::put_back_offered(bk) {
                        let id = self.add(Slot::Backup(i), |id| Row::action(id, bk.title.clone(), reg_backups::PUT_BACK));
                        // the action row's own button, lined up with the rows' other buttons
                        self.mark(id, Mark::Describe(line));
                    } else {
                        // a record that never completed: listed, with nothing to press
                        let id = self.add(Slot::Plain, |id| Row::text(id, bk.title.clone(), "").help(line));
                        self.mark(id, Mark::Value);
                    }
                }
                self.pages("registryBackups", "Backups", range, list.len(), pages);
                self.action(Act::OpenBrowserBackups, "Browser database backups", reg_backups::OPEN_BROWSER_BACKUPS, "");
            }
            "historyDisk" => {
                // 1.0.16's row (wizard.rs `historyDisk`): what History holds, and Clear, which
                // asks twice; the second press clears what the count on screen showed
                let h = &d.history;
                let disk = &h.disk;
                let summary = if h.base.is_none() && disk.counted.is_none() {
                    NOT_READ.to_string()
                } else {
                    wizard_logic::history_disk_summary(&disk.summary(), crate::listing::size)
                };
                // the label and what History holds under it stay put in every state; at the right,
                // Clear, or while a worker runs what it is doing (no button: nothing to press)
                let working = if disk.clearing() {
                    Some("Clearing\u{2026}")
                } else if disk.arming() {
                    Some("Counting\u{2026}")
                } else {
                    None
                };
                if let Some(working) = working {
                    let id = self.action(Act::HistoryClear, p.label, "", &summary);
                    self.mark(id, Mark::Controls(RowControls::new().pill(working).pill_pressable(false)));
                } else if disk.can_clear() || disk.armed() {
                    self.action(Act::HistoryClear, p.label, if disk.armed() { "Press again to delete them all" } else { "Clear" }, &summary);
                } else {
                    let id = self.add(Slot::Plain, |id| Row::text(id, p.label, "").help(summary));
                    self.mark(id, Mark::Value);
                }
                // under it, one block: 1.0.16's help always; once Clear is pressed, what the next
                // press deletes; once it cleared, what it did
                let mut text = p.help.to_string();
                match (&disk.note, disk.armed(), &disk.counted) {
                    (_, true, Some(Ok(counted))) => text += &format!("\n{}", sprawl_shell::history_disk::confirm_note(counted, crate::listing::size)),
                    (Some(note), _, _) => text += &format!("\n{note}"),
                    // no Clear: what History holds is only in folders it can't place
                    _ => if let Some(note) = disk.only_unknown().and_then(wizard_logic::unknown_note) {
                        text += &format!("\nNothing to clear: {note}");
                    },
                }
                self.paragraph(&text);
            }
            "ai" => self.ai(),
            "aiLog" => {
                use crate::settings_ai_data::Action;
                let open = self.action(Act::AiData(Action::OpenLog), p.label, "Open", &env.log);
                let clear = self.action(Act::AiData(Action::ClearLog), "Clear the request log", "Clear", "");
                let forget = self.action(Act::AiData(Action::Forget), "Folder labels and pending proposals", "Forget what the AI said", &env.labels);
                if env.ai_log.is_none() || self.d.store == crate::settings_data::Store::Never {
                    for id in [open, clear, forget] {
                        self.mark(id, Mark::Disabled(crate::settings_ai_data::UNAVAILABLE.into()));
                    }
                }
            }
            "mcp" => {
                self.action(Act::CopyMcpSetup, p.label, "Copy setup command", p.help);
                self.paragraph(&crate::mcp_setup::setup_command());
            }
            "dataFolder" => {
                self.header("Your data");
                // each button is a row Find goes to (the first is the setting's own)
                let roaming = self.action(Act::OpenRoaming, "Settings, rules and what the Advisor remembers", "Open Roaming data", "%APPDATA%\\Sprawl");
                self.keys.push((OPEN_ROAMING, roaming));
                self.key = Some(OPEN_LOCAL);
                self.action(Act::OpenLocal, "Scan history, logs and caches", "Open Local data", "%LOCALAPPDATA%\\Sprawl");
                self.header("Recovery");
                self.key = Some(RECOVERY);
                // 1.0.16's `PfB_resetAll`: every preference's default staged, and the Theme page's
                // (`Draft::restore_all`)
                self.action(Act::RestoreDefaults, "Put every preference back to its default", "Restore preference defaults\u{2026}", "");
                self.describe("Recovery", RECOVERY_HELP);
            }
            _ => {}
        }
    }
}

/// Every group of section `sec` as rows: a heading, then the rows of its settings. A long list
/// shows its page `list_page`.
pub fn build(d: &Draft, sec: Sec, only: Option<usize>, list_page: usize) -> Built {
    let mut r = Rows::new(d, list_page);
    // the mockup lists the Treemap's Tile details before its Motion and 3D
    let mut groups: Vec<&(&str, &[&str])> = sec.groups().iter().collect();
    if sec == Sec::Map {
        groups.swap(1, 2);
    }
    for (name, keys) in groups.into_iter() {
        if *name != "Data and recovery" {
            r.header(name);
        }
        for key in *keys {
            let Some(p) = prefs::get(key).filter(|p| !crate::settings_data::left_out(p.key)) else { continue };
            match *key {
                // the five permissions sit under the switch they depend on, after the warning
                "adminShellMenu" => {
                    r.note("These permissions let other programs act with administrator rights or ask Sprawl to read folders with those rights. Leave them off unless you trust everything installed for your account.");
                    r.key = Some(key);
                    r.pref(p);
                }
                // the web lookup shows once a provider is chosen (`wizard_provider_rows`)
                "aiWebLookup" => {
                    if d.ai.config.provider != Provider::Off {
                        r.key = Some(key);
                        r.pref(p);
                    }
                    r.note("AI is optional. The provider receives file and folder paths and may read small text files. It cannot approve a cleanup.");
                }
                _ if matches!(p.kind, Kind::Custom) => {
                    r.key = Some(key);
                    r.custom(p);
                }
                _ => {
                    r.key = Some(key);
                    r.pref(p);
                }
            }
            r.key = None;
        }
        // Put back acts at once (after its question), unlike the settings Save keeps
        if *name == "Privacy and backups" {
            r.describe(name, "Put back asks first, then takes effect at once.");
        }
        if *name == "Offline and downloads" {
            r.describe(name, &d.env.community_status);
        }
        if *name == "Low space" || (*name == "Folder growth" && only.is_some()) {
            if let Some(status) = d.env.alert_task.status_from_settings(&d.settings) {
                r.describe(name, status);
            }
        }
    }
    finish(r, only, true, sec != Sec::Ai)
}

pub(crate) fn build_setup(d: &Draft, step: usize, list_page: usize) -> Built {
    use crate::settings_data::WIZARD_PROVIDER;
    let mut rows = Rows::new(d, list_page);
    let (title, _, subtitle, keys) = prefs::WIZARD[step];
    rows.header(if step == 0 { "Welcome to Sprawl" } else { title });
    rows.paragraph(subtitle);
    if step == 0 {
        rows.paragraph("A few choices before you start, all optional, and each one is in Settings (Ctrl+Shift+S) too. Once setup is finished or skipped, Sprawl looks on GitHub for a newer version (Network turns that off); nothing else that sends data is on unless you choose it. Recent searches are kept on this PC; Scanning and search turns that off.");
        for (title, _, subtitle, _) in &prefs::WIZARD[1..] {
            rows.paragraph(&format!("{title} · {subtitle}"));
        }
    }
    for &key in keys {
        if key == "aiWebLookup" && d.index(WIZARD_PROVIDER) == 0 {
            continue;
        }
        rows.key = Some(key);
        let pref = prefs::get(key).expect("wizard preference");
        match key {
            "ai" => {
                let labels: Vec<_> = Provider::ALL.iter().map(|p| p.label()).collect();
                let id = rows.add(Slot::Pref(WIZARD_PROVIDER), |id| Row::choice(id, "Provider", &labels, d.index(WIZARD_PROVIDER)));
                rows.mark(id, Mark::Dropdown);
                rows.paragraph("AI is optional. The provider receives file and folder paths and may read small text files. It cannot approve a cleanup. See Logs and integrations for the request log.");
                rows.paragraph("Manage API keys and test connections in Settings.");
                if wizard_logic::provider_at(d.index(WIZARD_PROVIDER)) == Provider::Codex {
                    rows.paragraph(sprawl_advisor::llm::codex::RISK);
                }
            }
            "searchDrivesOn" => {
                if !d.env.drives.is_empty() {
                    let count = sprawl_shell::format::plural(d.env.drives.len() as u64, "fixed drive");
                    rows.key = None;
                    rows.paragraph(&format!("{count} available for Search"));
                    rows.key = Some(key);
                }
                rows.custom(pref);
            }
            _ => rows.setup_pref(pref),
        }
        rows.key = None;
    }
    if keys.contains(&"snapshots") {
        rows.header("Disk space alerts");
        if let Some(status) = d.env.alert_task.status_from_settings(&d.settings) {
            rows.paragraph(status);
        }
        for key in ["alertLow", "alertFreeGb", "alertGrowth", "alertGrowGb", "alertDailyScan"] {
            rows.setup_pref(prefs::get(key).expect("alert preference"));
        }
    }
    let mut built = finish(rows, None, false, false);
    built.refresh(d, false);
    built
}

impl Rows<'_> {
    fn setup_pref(&mut self, pref: &'static Pref) {
        self.pref(pref);
        if !pref.help.is_empty() {
            self.paragraph(pref.help);
        }
    }
}

/// The Theme page's group `g` (an index of `THEME_GROUPS`, 1 to 4) as a form of its own: its
/// options as labelled dropdowns. Light or dark is the draft's `theme`; the others are the
/// draft's picks.
pub fn build_theme(d: &Draft, g: usize) -> Built {
    use sprawl_shell::theme_options::{opt, THEME_GROUPS};
    let mut r = Rows::new(d, 0);
    let (name, keys) = THEME_GROUPS[g];
    r.header(name);
    for key in keys {
        let Some(o) = opt(key) else { continue };
        let labels: Vec<&str> = o.choices.iter().map(|c| c.1).collect();
        let (slot, at) = if o.key == "mode" { (Slot::Pref(MODE), d.index(MODE)) } else { (Slot::Look(o.key), d.look(o)) };
        let id = r.add(slot, |id| Row::choice(id, o.label, &labels, at));
        r.mark(id, Mark::Dropdown);
    }
    let mut b = finish(r, None, false, true);
    b.refresh(d, true);
    b
}

use crate::settings_data::MODE_KEY as MODE;

/// Makes the form: all of the rows, or only the group `only` (an index of the headings).
fn finish(r: Rows, only: Option<usize>, two: bool, even: bool) -> Built {
    let Rows { rows, slots, marks, headings, first, group_help, keys, typed, .. } = r;
    let rows = match only {
        Some(g) if g < headings.len() => {
            let at = |h: usize| rows.iter().enumerate().filter(|(_, r)| matches!(r, Row::Header(_))).nth(h).map(|(i, _)| i);
            let (from, to) = (at(g).unwrap_or(0), at(g + 1).unwrap_or(rows.len()));
            rows[from..to].to_vec()
        }
        _ => rows,
    };
    let mut form = Form::new("", rows).inline(4000.0);
    let mut style = Style::CLASSIC;
    if two {
        form = form.with_two_columns();
    }
    // one column is as dense as two: 38 px rows, and 40 with a line under the name, so that a
    // small window shows a group whole
    style.row_pad_y = Some(5.0);
    style.row_pad_y_help = Some(3.0);
    // the dropdowns of a page are one width, as the mockup draws them (the AI provider's long
    // names are not cut: that page leaves them as long as they are)
    if even {
        style.dropdown_width = Some(212.0);
    }
    form = form.style(style);
    let mut b = Built { form, slots, headings, first, only, keys, typed, synced: 0, marks, paragraphs: Vec::new(), form_style: style, group_help, drawn_at: Rect::default(), root_dropdown: None };
    b.apply();
    b.unfocus();
    b
}

impl Built {
    #[cfg(test)]
    pub(super) fn root_dropdown_bounds(&self) -> Option<Rect> {
        self.root_dropdown.as_ref().map(|root| root.bounds)
    }

    /// The toolkit paints a flat form's root menu in its form pass. Capture the previously
    /// presented backing at the menu's normal placement, before clearing the Settings page.
    pub(crate) fn prepare_dropdown(&mut self, p: &mut Painter) {
        use mdshared_ui::menu::{Item, Menu};

        let row = self.form.popup_open().then(|| self.form.focus_id()).flatten();
        let Some((i, Row::Choice { id, options, value, .. })) = self.form.rows().iter().enumerate()
            .find(|(_, setting)| row.is_some() && setting.id() == row)
        else {
            self.root_dropdown = None;
            return;
        };
        if self.drawn_at.w <= 0.0 { return; }
        let (id, options, value) = (*id, options.clone(), *value);
        self.form.layout(p, self.drawn_at);
        if self.form.is_segmented(i) { return; }
        let control = self.form.control_rect(i);
        let items = options.into_iter().enumerate().map(|(i, label)| Item::new(i, label).checked(i == value)).collect();
        let mut menu = Menu::new(items, control.right(), control.bottom() + 4.0, true);
        menu.place_in(p, self.drawn_at);
        let bounds = menu.drawn_bounds();
        if self.root_dropdown.as_ref().is_some_and(|root| root.row == id) {
            if let Some(root) = self.root_dropdown.as_mut() {
                if root.bounds != bounds || root.scale != p.scale {
                    root.under = None;
                    root.bounds = bounds;
                    root.scale = p.scale;
                }
            }
        } else {
            let under = crate::theme_style::Style::current().moves().then(|| p.bmp.clone());
            self.root_dropdown = Some(RootDropdown { row: id, bounds, scale: p.scale, under });
        }
    }

    /// The pinned toolkit has single-line notes. Use inert rows to reserve room for the
    /// wrapped paragraph while the form keeps the interactive rows and their IDs.
    pub fn layout(&mut self, p: &mut Painter, pal: &Palette, r: Rect) {
        let style = crate::theme_style::Style::current();
        self.form.set_style(style.form(self.form_style, pal));
        self.form.layout(p, r);
        let paragraphs: Vec<_> = self.marks.iter().filter_map(|(id, mark)| {
            let Mark::Paragraph(text) = mark else { return None };
            let row = self.form.rows().iter().position(|row| row.id() == Some(*id))?;
            let slot = self.form.rect_of_row(row);
            let width = (slot.w - 28.0).max(1.0);
            let size = style.note_size() * style.text_scale;
            let lines = text.lines().flat_map(|line| {
                let lines = p.paragraph_lines_wrapped(Face::Ui, size, width, line, pal.muted, Wrap::Anywhere);
                lines.into_iter().map(|part| line[part.range].trim().to_string())
            }).collect::<Vec<_>>();
            let need = PARAGRAPH_LINE * style.text_scale * lines.len() as f32;
            let reserved_rows = (need / slot.h.max(1.0)).ceil().max(1.0) as usize;
            Some(Paragraph { id: *id, lines, reserved_rows })
        }).collect();
        if paragraphs != self.paragraphs {
            let mut extra = u32::MAX;
            let mut synthetic = Vec::new();
            let mut rows = Vec::new();
            for row in self.form.rows() {
                if row.id().is_some_and(|id| id > self.slots.len() as u32) { continue; }
                if let Some(block) = paragraphs.iter().find(|block| Some(block.id) == row.id()) {
                    rows.push(Row::toggle(block.id, "", false));
                    for _ in 1..block.reserved_rows {
                        rows.push(Row::toggle(extra, "", false));
                        synthetic.push(extra);
                        extra -= 1;
                    }
                } else {
                    rows.push(row.clone());
                }
            }
            self.form.set_rows(rows);
            for id in synthetic { self.form.show_as_note(id); }
            self.paragraphs = paragraphs;
            self.form.layout(p, r);
        }
    }

    pub fn draw_animated(&mut self, p: &mut Painter, pal: &Palette, r: Rect, caret_on: bool, id: mdshared_ui::anim::Id) {
        use crate::theme_style::{self, Style as ThemeStyle};

        self.layout(p, pal, r);
        let style = ThemeStyle::current();
        let entrance = id.with("root dropdown");
        let mut blend = None;
        if let Some(root) = &mut self.root_dropdown {
            theme_style::input_layer(root.bounds);
            if let Some(under) = &root.under {
                if self.drawn_at == r && under.width == p.bmp.width && under.height == p.bmp.height && p.origin() == (0, 0) {
                    let _area = theme_style::motion_area(root.bounds, entrance);
                    let opacity = style.entrance(entrance, true);
                    if opacity < 1.0 {
                        let outer = p.clip(root.bounds);
                        let (x0, y0, x1, y1) = p.clip(root.bounds);
                        p.restore(outer);
                        blend = Some((mdshared_ui::anim::Snapshot::take(under, x0, y0, x1, y1), opacity));
                    }
                }
                if blend.is_none() { root.under = None; }
            }
        } else {
            style.entrance(entrance, false);
        }
        self.drawn_at = r;
        style.draw_form(&mut self.form, p, pal, r, caret_on, id);
        if let Some((under, opacity)) = blend {
            p.fade(&under, opacity);
        }
        if self.form.popup_open() { return; }
        let card = self.form_style.card_fill.unwrap_or(if pal.dark { pal.bar } else { pal.field });
        let clip = p.clip(r);
        for block in &self.paragraphs {
            let Some(at) = self.form.rows().iter().position(|row| row.id() == Some(block.id)) else { continue };
            let first = self.form.rect_of_row(at);
            let last = self.form.rect_of_row(at + block.reserved_rows - 1);
            if last.bottom() <= r.y || first.y >= r.bottom() { continue; }
            p.fill(Rect::new(first.x, first.y, first.w, last.bottom() - first.y), card);
            let line_h = PARAGRAPH_LINE * style.text_scale;
            let cy = (first.y + last.bottom() - (block.lines.len() as f32 - 1.0) * line_h) / 2.0;
            for (i, line) in block.lines.iter().enumerate() {
                p.theme_note(pal, first.x + 14.0, cy + i as f32 * line_h, line, pal.muted, first.w - 28.0);
            }
        }
        if style.filled_switches() {
            // The form keeps the switch's hit rectangle, focus and input.
            self.draw_filled_switches(p, pal, r, card, id);
        }
        p.restore(clip);
    }

    fn draw_filled_switches(&self, p: &mut Painter, pal: &Palette, r: Rect, card: mdshared_ui::gfx::Rgb, base: mdshared_ui::anim::Id) {
        let style = crate::theme_style::Style::current();
        for (i, row) in self.form.rows().iter().enumerate() {
            let Row::Toggle { id, value, .. } = row else { continue };
            if self.slot(*id).is_none_or(|slot| matches!(slot, Slot::Plain)) || self.form.disabled_reason(*id).is_some() { continue; }
            let control = self.form.control_rect(i);
            if control.w <= 0.0 || control.bottom() <= r.y || control.y >= r.bottom() { continue; }
            let id = base.with(*id);
            let _area = crate::theme_style::motion_area(control.inset(-4.0), id);
            p.fill(control, card);
            crate::theme_style::with_anim(|anim| style.draw_switch(
                p, pal, control, *value, mdshared_ui::toggle::Look::default(), anim.map(|a| (a, id))));
        }
    }

    #[cfg(test)]
    pub(crate) fn paragraph_content(&self, id: u32) -> Option<(&str, &[String])> {
        let text = self.marks.iter().find_map(|(key, mark)| match mark {
            Mark::Paragraph(text) if *key == id => Some(text.as_str()),
            _ => None,
        })?;
        let lines = self.paragraphs.iter().find(|block| block.id == id).map_or(&[][..], |block| block.lines.as_slice());
        Some((text, lines))
    }

    pub(crate) fn keep_form(&mut self, draft: &Draft, mut before: Form) {
        before.set_rows(self.form.rows().to_vec());
        self.form = before;
        self.paragraphs.clear();
        self.apply();
        self.refresh(draft, true);
    }

    pub(crate) fn set_community_status(&mut self, status: &str) {
        for (heading, text) in self.group_help.iter_mut().filter(|(heading, _)| heading == "Offline and downloads") {
            status.clone_into(text);
            self.form.describe_group(heading, status);
        }
    }

    #[cfg(test)]
    pub(crate) fn group_description(&self, heading: &str) -> Option<&str> {
        self.group_help.iter().find(|(name, _)| name == heading).map(|(_, text)| text.as_str())
    }

    pub(crate) fn set_alert_status(&mut self, status: &str) {
        for (group, text) in self.group_help.iter_mut().filter(|(name, _)| matches!(name.as_str(), "Low space" | "Folder growth")) {
            status.clone_into(text);
            self.form.describe_group(group, text.clone());
        }
    }

    /// A form opens with the keyboard on its first control, which would show a text field as
    /// being typed in. The page opens with it nowhere: the first control is disabled for a
    /// moment (the keyboard leaves a row that stops being a control) and enabled again.
    fn unfocus(&mut self) {
        if let Some(id) = self.form.rows().iter().find_map(|r| r.id()) {
            self.form.set_disabled(id, Some("-".into()));
            self.form.set_disabled(id, None);
        }
    }

    /// Puts the marks on the form.
    fn apply(&mut self) {
        let f = &mut self.form;
        for (id, m) in &self.marks {
            match m {
                Mark::Dropdown => {
                    f.show_as_dropdown(*id);
                }
                Mark::Slider => {
                    f.show_as_slider(*id);
                }
                Mark::Note => {
                    f.show_as_note(*id);
                }
                Mark::Value => {
                    f.show_as_value(*id);
                }
                Mark::Child => {
                    f.show_as_child(*id);
                }
                Mark::Controls(c) => {
                    f.show_with_controls(*id, c.clone());
                }
                Mark::Suffix(s) => {
                    f.show_with_suffix(*id, s.clone());
                }
                Mark::Describe(t) => {
                    f.describe_action(*id, t.clone());
                }
                Mark::Disabled(why) => {
                    f.set_disabled(*id, Some(why.clone()));
                }
                Mark::Paragraph(_) => {
                    f.show_as_note(*id);
                }
            }
        }
        for (h, t) in &self.group_help {
            f.describe_group(h, t.clone());
        }
    }

    /// Brings every row to what the draft holds, and each row's disabled mark to what the draft
    /// and the page allow (Work offline, Keep scan history, the settings not wired yet).
    pub fn refresh(&mut self, d: &Draft, values: bool) {
        let offline = d.on("offline");
        let ai_fixed = d.ai.unavailable(&d.store);
        let ai_refusal = d.ai.request_refusal(&d.store, d.ai_saved_offline, offline);
        if let Some(id) = self.id_of("offline") { self.form.set_value(id, Value::Bool(offline)); }
        for (i, slot) in self.slots.clone().iter().enumerate() {
            let id = i as u32 + 1;
            if let Slot::Look(key) = slot {
                if let (true, Some(o)) = (values, sprawl_shell::theme_options::opt(key)) {
                    self.form.set_value(id, Value::Choice(d.look(o)));
                }
                continue;
            }
            let Slot::Pref(key) = slot else {
                let reason = match slot {
                    Slot::Ai(AiField::ModelList) => {
                        self.form.set_value(id, Value::Choice(d.ai.model_pick()));
                        ai_fixed
                    }
                    Slot::Ai(AiField::Effort) => {
                        let saved = d.ai.config.efforts.get(d.ai.config.model.trim());
                        self.form.set_value(id, Value::Choice(wizard_logic::effort_pick(&d.ai.effort_levels(), saved)));
                        ai_fixed
                    }
                    Slot::Ai(_) | Slot::Act(Act::Ai(AiAction::Forget | AiAction::Remove)) => ai_fixed,
                    Slot::Act(Act::Ai(_)) => ai_refusal.or_else(|| d.ai.running().then_some("An AI check is running")),
                    Slot::Act(Act::NotWired(why)) => Some(unwired_reason(why)),
                    _ => continue,
                };
                self.form.set_disabled(id, reason.map(String::from));
                continue;
            };
            let Some(p) = prefs::get(key) else { continue };
            let v = d.get(key);
            let value = match &p.kind {
                Kind::Number(..) if self.typed.contains(&id) => Some(Value::Text(v.to_string())),
                Kind::Switch(_) => Some(Value::Bool(v == "1")),
                Kind::Choice(..) => Some(Value::Choice(v.parse().unwrap_or(0))),
                Kind::Number(..) | Kind::Range(..) => v.parse().ok().map(Value::Number),
                Kind::Text(_) => Some(Value::Text(v.to_string())),
                Kind::Custom => None,
            };
            if let (true, Some(value)) = (values, value) {
                self.form.set_value(id, value);
            }
            let reason = if *key == "oExplorer" && d.env.explorer_busy {
                Some(crate::settings_data::MENU_BUSY)
            } else if *key == "oExplorer" && d.env.explorer_unavailable {
                Some(crate::settings_data::MENU_UNAVAILABLE)
            } else if *key == crate::community_downloads::SETTING && d.env.community_loading {
                Some("Reading your community cleaner preference.")
            } else if not_wired(key) && !(d.setup && crate::settings_data::setup_only(key)) {
                Some(not_wired_reason(key))
            } else if crate::settings_data::is_admin(key) && !d.env.elevated {
                // greyed unless elevated: the store they are kept in takes no other writer
                Some(crate::settings_data::ADMIN_ONLY)
            } else if *key == "aiWebLookup" && !d.setup {
                ai_refusal
            } else if offline && matches!(*key, "oUpdates" | "communityFetch" | "aiWebLookup") {
                Some("Work offline is on")
            } else if *key == "alertDailyScan" && !(d.on("alertGrowth") && d.on("snapshots")) {
                Some("Needs growth alerts and scan history")
            } else {
                None
            };
            self.form.set_disabled(id, reason.map(String::from));
        }
        if !values {
            return;
        }
        // the drives follow the list the draft keeps
        let on: Vec<String> = d.get("searchDrivesOn").split(',').map(|s| s.trim().to_lowercase()).collect();
        for (i, slot) in self.slots.iter().enumerate() {
            match slot {
                Slot::Drive(root) => { self.form.set_value(i as u32 + 1, Value::Bool(on.contains(&root.to_lowercase()))); }
                Slot::SearchColumn(column) => { self.form.set_value(i as u32 + 1, Value::Bool(sprawl_shell::search_logic::hidden_from(d.get("searchColumns")) & (1 << column) == 0)); }
                _ => {},
            }
        }
    }
}

/// The new `searchDrivesOn` value after `slot` was switched to `on`.
pub fn list_after(d: &Draft, slot: &Slot, on: bool) -> Option<(&'static str, String)> {
    match slot {
        Slot::SearchColumn(i) => {
            let hidden = sprawl_shell::search_logic::hidden_from(d.get("searchColumns"));
            let hidden = if on { hidden & !(1 << i) } else { hidden | (1 << i) };
            Some(("searchColumns", sprawl_shell::search_logic::hidden_to(hidden)))
        }
        Slot::Drive(root) => {
            let changes = [(root, on)];
            Some(("searchDrivesOn", wizard_logic::search_drives_draft(Some(&d.get("searchDrivesOn").to_string()), changes)))
        }
        _ => None,
    }
}

/// How many settings section `sec` shows: the ones the groups list (less those 2.0 leaves out),
/// or the Theme page's options.
pub fn count(sec: Sec) -> usize {
    if sec == Sec::Theme {
        sprawl_shell::theme_options::OPTS.len()
    } else {
        sec.groups().iter().flat_map(|g| g.1.iter()).filter(|k| !crate::settings_data::left_out(k)).count()
    }
}

/// The keys a Reset of section `sec` stages the defaults of: of the group on screen when one
/// group is (`only`, its heading), as the WinUI front end's Reset does, else of every group on
/// screen.
pub fn reset_keys(sec: Sec, only: Option<&str>) -> Vec<&'static str> {
    let groups = sec.groups();
    match only {
        Some(name) => groups.iter().find(|g| g.0 == name).map_or_else(Vec::new, |g| g.1.to_vec()),
        None => groups.iter().flat_map(|g| g.1.iter().copied()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_data::{Env, Store};
    use sprawl_shell::settings::Settings;

    #[test]
    fn lively_root_dropdown_fades_in_place_above_its_form() {
        use mdshared_ui::anim::{Animator, Clock, Id, ManualClock, Snapshot};
        use mdshared_ui::{gfx::Gfx, keys::{KeyName, Mods}, theme::LIGHT};
        use std::time::Duration;

        let d = Draft::new(Settings::default(), Env::demo(), Store::Never);
        let mut b = build_theme(&d, 3);
        let id = b.look_id("motion").expect("Feel contains Motion");
        let window = Rect::new(0.0, 0.0, 840.0, 600.0);
        let body = window.inset(18.0);
        let mut bmp = mdshared_text::Bitmap::new(840, 600);
        let mut gfx = Gfx::new();
        let mut picks = sprawl_shell::theme_options::Picks::default();
        assert!(picks.set("motion", "lively"));
        let style = crate::theme_style::Style::from_picks(&picks, false, false);
        let clock = ManualClock::new();
        let mut anim = Animator::new();
        style.apply_motion_policy(&mut anim);
        anim.set_max_step(Duration::from_secs(1));
        let _style = style.scope();
        b.form.focus_row(id);
        let mut frame = |b: &mut Built, ms| {
            clock.set(Duration::from_millis(ms));
            anim.begin_frame(clock.now());
            {
                let _motion = crate::theme_style::motion_scope(Some(&mut anim));
                let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
                b.prepare_dropdown(&mut p);
                p.fill(window, LIGHT.page);
                b.draw_animated(&mut p, &LIGHT, body, false, Id::new("test Feel"));
            }
            anim.end_frame();
            bmp.clone()
        };
        let closed = frame(&mut b, 0);
        b.form.key(&KeyName::Enter, Mods::default(), None);
        assert!(b.form.popup_open());
        let first = frame(&mut b, 1);
        let r = b.root_dropdown.as_ref().unwrap().bounds;
        let take = |bmp: &mdshared_text::Bitmap| Snapshot::take(bmp, r.x.round() as i32, r.y.round() as i32,
            r.right().round() as i32, r.bottom().round() as i32);
        let mid = frame(&mut b, 90);
        let settled = frame(&mut b, 341);
        assert!(take(&closed) == take(&first), "opening starts over the last painted backing");
        assert!(take(&mid) != take(&first) && take(&mid) != take(&settled), "the menu's full frame fades, including its shadow");
        assert_eq!(b.root_dropdown.as_ref().unwrap().bounds, r);
    }

    /// Section `sec`'s form as the page shows it: built, and its disabled marks put on.
    fn section(env: Env, sec: Sec) -> Built {
        let d = Draft::new(Settings::default(), env, Store::Never);
        let mut b = build(&d, sec, None, 0);
        b.refresh(&d, false);
        b
    }

    fn described(b: &Built, id: u32) -> Option<&str> {
        b.marks.iter().find_map(|(at, m)| match m {
            Mark::Describe(t) if *at == id => Some(t.as_str()),
            _ => None,
        })
    }

    /// Clear recent searches now is a button that acts (1.0.16's `PfB_recentClear`), with how
    /// many are kept under its label, or that this run read none.
    #[test]
    fn the_recent_searches_row_counts_them_and_its_button_clears_them() {
        for (recent, said) in [(Some(12), "12 kept"), (Some(1), "1 kept"), (Some(0), "None kept"), (None, NOT_READ)] {
            let env = Env { recent, ..Env::demo() };
            let b = section(env, Sec::Search);
            let id = b.id_of("recentSearches").unwrap();
            assert_eq!(b.slot(id), Some(&Slot::Act(Act::ClearRecent)));
            assert_eq!(described(&b, id), Some(said));
            assert_eq!(b.form.disabled_reason(id), None, "pressable");
        }
    }

    /// Restore preference defaults is a button that acts, with what it keeps under Recovery;
    /// Add folder is greyed with when it returns.
    #[test]
    fn restore_acts_and_add_folder_says_it_returns_in_2_1() {
        let b = section(Env::demo(), Sec::Data);
        let id = b.id_of(RECOVERY).unwrap();
        assert_eq!(b.slot(id), Some(&Slot::Act(Act::RestoreDefaults)));
        assert_eq!(b.form.disabled_reason(id), None);
        assert!(b.group_help.iter().any(|(h, t)| h == "Recovery" && t == RECOVERY_HELP));
        let b = section(Env::demo(), Sec::Scanning);
        let id = b.id_of("programFolders").unwrap();
        assert_eq!(b.form.disabled_reason(id), Some(sprawl_shell::later::PROGRAM_FOLDERS));
        assert_eq!(unwired_reason("PfB_progAdd: the folder dialog and checked_program_folder"), sprawl_shell::later::PROGRAM_FOLDERS);
    }
}

#[cfg(test)]
#[test]
fn search_column_switches_follow_the_draft() {
    let mut d = Draft::new(Default::default(), Default::default(), crate::settings_data::Store::Never);
    for i in 1..=4 {
        let (key, value) = list_after(&d, &Slot::SearchColumn(i), false).unwrap();
        d.set(key, value);
    }
    assert_eq!(d.get("searchColumns"), "size,alloc,modified,folder");
    let mut rows = build(&d, Sec::Search, None, 0);
    rows.refresh(&d, true);
    for (index, slot) in rows.slots.iter().enumerate() {
        if matches!(slot, Slot::SearchColumn(_)) {
            assert_eq!(rows.form.value(index as u32 + 1), Some(Value::Bool(false)));
        }
    }
    let (key, value) = list_after(&d, &Slot::SearchColumn(2), true).unwrap();
    d.set(key, value);
    assert_eq!(d.get("searchColumns"), "size,modified,folder");
    d.restore_all();
    rows.refresh(&d, true);
    for (index, slot) in rows.slots.iter().enumerate() {
        if matches!(slot, Slot::SearchColumn(_)) {
            assert_eq!(rows.form.value(index as u32 + 1), Some(Value::Bool(true)));
        }
    }
}
