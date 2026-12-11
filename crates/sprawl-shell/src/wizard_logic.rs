//! Setup and Settings rules shared by the front ends.

use std::collections::{BTreeSet, HashMap};

use sprawl_advisor::config::{AiConfig, Provider};

pub const LIST_ROWS: usize = 4;

pub fn page_range(n: usize, page: usize) -> (std::ops::Range<usize>, usize) {
    let start = page.min(n.saturating_sub(1) / LIST_ROWS) * LIST_ROWS;
    (start..(start + LIST_ROWS).min(n), n.div_ceil(LIST_ROWS).max(1))
}

pub type SettingsHit = (usize, usize, &'static str, String);
pub type SettingGroup = (&'static str, &'static [&'static str]);

/// Settings page selection and the draft data used to navigate it.
#[derive(Default)]
pub struct PrefPage {
    /// The Settings section shown.
    sec: usize,
    group: usize,
    list_page: usize,
    /// The draft values as they were when the overlay opened.
    orig: HashMap<&'static str, String>,
    /// The settings on the page shown, read back into the draft before it changes.
    shown: Vec<&'static str>,
    /// The fixed drives offered for Search, in the order shown.
    drives: Vec<(usize, String)>,
    find_hits: Vec<SettingsHit>,
}

impl PrefPage {
    pub fn section(&self) -> usize {
        self.sec
    }

    pub fn group(&self) -> usize {
        self.group
    }

    pub fn list_page(&self) -> usize {
        self.list_page
    }

    pub fn original_values(&self) -> &HashMap<&'static str, String> {
        &self.orig
    }

    pub fn shown(&self) -> &[&'static str] {
        &self.shown
    }

    pub fn drives(&self) -> &[(usize, String)] {
        &self.drives
    }

    pub fn find_hits(&self) -> &[SettingsHit] {
        &self.find_hits
    }

    /// Select a section and group together and start their list at its first page.
    pub fn select(&mut self, sec: usize, group: usize) {
        self.sec = sec;
        self.select_group(group);
    }

    /// Select a group in the current section and reset pagination for that group's list.
    pub fn select_group(&mut self, group: usize) {
        self.group = group;
        self.list_page = 0;
    }

    /// Reveal a setting with an error while preserving the current list page.
    pub fn select_error(&mut self, sec: usize, group: usize) {
        self.sec = sec;
        self.group = group;
    }

    /// Advance the list page in the selected group. Rendering clamps it to the list length.
    pub fn next_list_page(&mut self) {
        self.list_page += 1;
    }

    /// Go back within the selected list, keeping the page at zero if it is already first.
    pub fn previous_list_page(&mut self) {
        self.list_page = self.list_page.saturating_sub(1);
    }

    /// Capture the opening values for comparison with the draft on Save.
    pub fn begin_draft(&mut self, draft: &HashMap<&'static str, String>) {
        self.orig = draft.clone();
    }

    /// Add the loaded AI web lookup value to the baseline before setting the draft value.
    pub fn record_ai_web_lookup(&mut self, value: String) {
        self.orig.insert("aiWebLookup", value);
    }

    /// Track the keys for the page being rendered so the adapter harvests those same controls.
    pub fn record_rendered_keys(&mut self, keys: Vec<&'static str>) {
        self.shown = keys;
    }

    /// Keep the original drive indices so render and harvest agree on each toggle ID.
    pub fn record_drive_rows(&mut self, drives: &[String], range: &std::ops::Range<usize>) {
        self.drives = drives.iter().enumerate().skip(range.start).take(range.len()).map(|(i, d)| (i, d.clone())).collect();
    }

    /// Replace the hits in display order so a pick resolves to the matching setting.
    pub fn record_find_results(&mut self, hits: Vec<SettingsHit>) {
        self.find_hits = hits;
    }

    pub fn group_index(&self, groups: &[SettingGroup]) -> usize {
        self.group.min(groups.len().saturating_sub(1))
    }

    pub fn group_keys(&self, groups: &[SettingGroup]) -> Vec<&'static str> {
        groups.get(self.group_index(groups)).map_or_else(Vec::new, |g| g.1.to_vec())
    }
}

/// What Clear History says when it is done: how many went, how many are left, and where the
/// ones are that it left alone because it can't tell whose they are.
pub fn clear_note(cleared: std::io::Result<sprawl_advisor::history::Cleared>) -> String {
    let c = match cleared {
        Ok(c) => c,
        Err(e) => return format!("No snapshots were cleared: {e}"),
    };
    let mut note = format!("Deleted {} of History.", crate::format::plural(c.deleted as u64, "snapshot"));
    if c.left == 0 {
        return note;
    }
    let unknown: usize = c.unknown.iter().map(|(_, n)| n).sum();
    let in_use = c.left.saturating_sub(unknown + c.newer + c.held);
    if in_use > 0 {
        note += &format!(" Could not clear {in_use}: in use, or needed by one that is. Try again when no scan is running.");
    }
    // saved (or rewritten by thinning) after the count the confirmation showed, and the counted
    // ones they are built on: never deleted
    if c.newer > 0 {
        let snapshots = |n: usize| if n == 1 { "1 snapshot".to_string() } else { format!("{n} snapshots") };
        let built_on = match c.held {
            0 => String::new(),
            n => format!(" and {} {} built on", snapshots(n), if c.newer == 1 { "it is" } else { "they are" }),
        };
        note += &format!(
            " Kept {} saved or changed after History was counted{built_on}; press Clear again for {}.",
            snapshots(c.newer),
            if c.newer + c.held == 1 { "it" } else { "them" },
        );
    }
    if let Some(left) = unknown_note(&c.unknown) {
        note += &format!(" Left alone: {left}");
    }
    note
}

/// The snapshot files in folders History can't tell the scanned folder of, and where they are:
/// "2 snapshot files in C:\..., a folder History can't tell ... Delete it yourself if it holds
/// only old snapshots." None when there are none. Clear never deletes them.
pub fn unknown_note(unknown: &[(std::path::PathBuf, usize)]) -> Option<String> {
    let files: usize = unknown.iter().map(|(_, n)| n).sum();
    if files == 0 {
        return None;
    }
    let folders: Vec<String> = unknown.iter().map(|(p, _)| p.display().to_string()).collect();
    Some(format!(
        "{files} snapshot {} in {}, {} History can't tell the scanned folder of (root.txt is missing or names another folder). Delete {} yourself if {} only old snapshots.",
        if files == 1 { "file" } else { "files" },
        folders.join(" and "),
        if folders.len() == 1 { "a folder" } else { "folders" },
        if folders.len() == 1 { "it" } else { "them" },
        if folders.len() == 1 { "it holds" } else { "they hold" },
    ))
}

/// Review round 2, R2-3: Clear History names the folder it left alone.
#[test]
fn clear_history_names_what_it_left() {
    use sprawl_advisor::history::Cleared;
    assert_eq!(clear_note(Ok(Cleared { deleted: 12, left: 0, unknown: Vec::new(), newer: 0, held: 0 })), "Deleted 12 snapshots of History.");
    let busy = clear_note(Ok(Cleared { deleted: 1, left: 3, unknown: Vec::new(), newer: 0, held: 0 }));
    assert_eq!(busy, "Deleted 1 snapshot of History. Could not clear 3: in use, or needed by one that is. Try again when no scan is running.");
    let folder = std::path::PathBuf::from(r"C:\Users\me\AppData\Local\Sprawl\history\0123456789abcdef");
    let stray = clear_note(Ok(Cleared { deleted: 4, left: 2, unknown: vec![(folder.clone(), 2)], newer: 0, held: 0 }));
    assert!(stray.starts_with("Deleted 4 snapshots of History. Left alone: 2 snapshot files in ") && stray.contains(&folder.display().to_string()), "{stray}");
    assert!(!stray.contains("Could not clear"), "nothing else was left: {stray}");
    let both = clear_note(Ok(Cleared { deleted: 0, left: 5, unknown: vec![(folder.clone(), 1)], newer: 0, held: 0 }));
    assert!(both.contains("Could not clear 4:") && both.contains("Left alone: 1 snapshot file in "), "{both}");
    // the port's Clear deletes what its count showed: one saved since is kept, and said
    let newer = clear_note(Ok(Cleared { deleted: 3, left: 2, unknown: Vec::new(), newer: 2, held: 0 }));
    assert_eq!(newer, "Deleted 3 snapshots of History. Kept 2 snapshots saved or changed after History was counted; press Clear again for them.");
    let all = clear_note(Ok(Cleared { deleted: 0, left: 4, unknown: vec![(folder, 1)], newer: 1, held: 0 }));
    assert!(all.contains("Could not clear 2:") && all.contains("Kept 1 snapshot saved or changed after") && all.contains("Left alone: 1 snapshot file"), "{all}");
    // a counted snapshot a newer one is built on is kept with it, never "in use"
    let held = clear_note(Ok(Cleared { deleted: 2, left: 3, unknown: Vec::new(), newer: 1, held: 2 }));
    assert_eq!(held, "Deleted 2 snapshots of History. Kept 1 snapshot saved or changed after History was counted and 2 snapshots it is built on; press Clear again for them.");
    let two = clear_note(Ok(Cleared { deleted: 2, left: 3, unknown: Vec::new(), newer: 2, held: 1 }));
    assert_eq!(two, "Deleted 2 snapshots of History. Kept 2 snapshots saved or changed after History was counted and 1 snapshot they are built on; press Clear again for them.");
    assert!(clear_note(Err(std::io::Error::other("History is busy; try again shortly."))).starts_with("No snapshots were cleared: History is busy"));
}

type SearchRow = (usize, &'static str, &'static str, &'static str, &'static str, &'static [SettingGroup]);

/// The settings `query` finds (every word in a setting's name, help, group or section),
/// those with the words in their name first: (section, group, key, "Name · Section > Group").
/// Only settings on a page are offered.
pub fn find_settings(query: &str, rows: impl IntoIterator<Item = SearchRow>) -> Vec<SettingsHit> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(bool, usize, usize, &'static str, String)> = Vec::new();
    for (si, key, label, help, section, groups) in rows {
        let Some(gi) = groups.iter().position(|g| g.1.contains(&key)) else { continue };
        let group = groups[gi].0;
        let name = if label.is_empty() { group } else { label };
        let hay = format!("{name} {} {group} {}", help, section).to_lowercase();
        if !words.iter().all(|w| hay.contains(w.as_str())) || hits.iter().any(|h| h.3 == key) {
            continue;
        }
        let in_name = words.iter().all(|w| name.to_lowercase().contains(w.as_str()));
        let home = if groups.len() > 1 { format!("{} > {group}", section) } else { section.to_string() };
        hits.push((!in_name, si, gi, key, format!("{name}  \u{00B7}  {home}")));
    }
    hits.sort_by_key(|h| h.0);
    hits.truncate(12);
    hits.into_iter().map(|(_, s, g, k, w)| (s, g, k, w)).collect()
}

pub fn page_navigation(range: &std::ops::Range<usize>, pages: usize) -> [(&'static str, &'static str, bool); 2] {
    let page = range.start / LIST_ROWS;
    [("Prev", "Previous", page > 0), ("Next", "Next", page + 1 < pages)]
}

/// Check a newly picked Program folder the way a scan opens one: a plain local folder, held
/// while checked, returned in its long, canonical spelling. Existing entries are never read
/// again here, so a disconnected drive keeps the spelling it was saved with.
pub fn checked_program_folder(path: &std::path::Path, key: impl Fn(&std::path::Path) -> String) -> Result<std::path::PathBuf, String> {
    if !sprawl_advisor::program_folders::storable(path) {
        return Err("A folder name with ';' can't be stored here: semicolons separate the folders. Rename it or choose another folder.".into());
    }
    if path.parent().is_none() {
        return Err("A drive itself can't be a program folder. Choose a folder on it.".into());
    }
    let held = sprawl_core::local::directory(path).map_err(|e| format!("That folder can't be used ({e}). Choose a plain local folder."))?;
    let path = held.path.clone();
    if path.parent().is_none() {
        return Err("A drive itself can't be a program folder. Choose a folder on it.".into());
    }
    if let Some(home) = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from) {
        let home = sprawl_core::canonical_root(&home);
        if key(&path).trim_end_matches('\\') == key(&home).trim_end_matches('\\') {
            return Err("Your user profile folder itself can't be a program folder. Choose a folder inside it.".into());
        }
    }
    sprawl_advisor::program_folders::validate_library(&path)?;
    Ok(path)
}

pub fn card_size(settings: bool, win_w: f64, win_h: f64) -> (f64, f64) {
    const MARGIN: f64 = 24.0;
    let (w, h) = if settings { (940.0, 680.0) } else { (640.0, 610.0) };
    let cap = |want: f64, win: f64| if win > 0.0 { want.min((win - 2.0 * MARGIN).max(240.0)) } else { want };
    (cap(w, win_w), cap(h, win_h))
}

pub fn on(v: &str) -> &'static str {
    if v == "1" {
        "True"
    } else {
        "False"
    }
}

pub fn choice_number(s: &str, min: u64, max: u64) -> Option<u64> {
    let v = s.trim();
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) { return None; }
    v.parse().ok().filter(|n| (min..=max).contains(n))
}

pub fn switch_draft(draft: &HashMap<&'static str, String>, key: &str) -> bool {
    draft.get(key).is_some_and(|v| v == "1")
}

pub fn request_allowed(draft_offline: bool, saved_offline: bool) -> bool {
    !draft_offline && !saved_offline
}

pub fn ai_needs_save(edited: bool, old_web: bool, web: bool, secret: &str) -> bool {
    edited || old_web != web || !secret.trim().is_empty()
}

pub fn uninstaller_path(value: &str) -> Result<Option<std::path::PathBuf>, String> {
    let v = value.trim().trim_matches('"');
    if v.is_empty() { return Ok(None); }
    let path = std::path::PathBuf::from(v);
    if path.is_absolute() && path.extension().is_some_and(|s| s.eq_ignore_ascii_case("exe")) && path.is_file() {
        Ok(Some(path))
    } else {
        Err("Choose an existing .exe file or leave Uninstaller empty.".into())
    }
}

pub fn map_animation_choice(saved: Option<bool>) -> usize {
    match saved { None => 0, Some(true) => 1, Some(false) => 2 }
}

/// What a Reset button resets.
#[derive(Debug, PartialEq)]
pub struct ResetPlan<'a> {
    /// The settings whose defaults are staged (None: all of them).
    pub keys: Option<&'a [&'static str]>,
    /// The Theme page's picks too.
    pub theme: bool,
    /// The AI provider (back to none, the typed key dropped).
    pub provider: bool,
    /// Administrator switches are among them (said: unchanged unless elevated).
    pub admin: bool,
}

/// "Restore preference defaults" resets everything; "Reset this section" only the rows on
/// screen (Astra R04). The provider is reset only when its own row is among them: the review
/// found Reset on another AI group (Offline and downloads) turned the AI off on Save.
pub fn reset_plan<'a>(name: &str, shown: &'a [&'static str], is_admin: impl Fn(&str) -> bool) -> ResetPlan<'a> {
    let all = name == "PfB_resetAll";
    ResetPlan {
        keys: (!all).then_some(shown),
        theme: all,
        provider: all || shown.contains(&"ai"),
        admin: all || shown.iter().any(|k| is_admin(k)),
    }
}

/// Stage the defaults: of the rows in `keys` (the group on screen), or of every setting.
pub fn reset_draft<P>(draft: &mut HashMap<&'static str, String>, keys: Option<&[&'static str]>, elevated: bool, prefs: impl IntoIterator<Item = (&'static str, P)>, is_admin: impl Fn(&str) -> bool, default_value: impl Fn(P) -> Option<String>) {
    for (key, p) in prefs.into_iter().filter(|(key, _)| keys.is_none_or(|k| k.contains(key)) && (elevated || !is_admin(key))) {
        if let Some(v) = default_value(p) {
            draft.insert(key, v);
        } else if matches!(key, "searchDrivesOn" | "searchColumns") {
            draft.insert(key, String::new());
        }
    }
}

/// Translate the validated draft to the same persistent keys as the contextual controls.
pub fn stage_pref(s: &mut crate::settings::Settings, key: &str, v: &str, choices: PrefChoices, other: impl FnOnce(&mut crate::settings::Settings)) {
    let idx = |n: usize| v.parse::<usize>().unwrap_or(0).min(n.saturating_sub(1));
    match key {
        "units" => s.set("units", choices.units[idx(choices.units.len())]),
        "aa" => s.set("aa", choices.aa[idx(choices.aa.len())]),
        "animate" if v == "0" => s.remove("animate"),
        "animate" => s.set_bool("animate", v == "1"),
        "lift" | "cushion" | "tilt" => s.set(key, v.parse::<f32>().unwrap_or(0.0) * if key == "tilt" { 0.008 } else { 0.01 }),
        "snapshot_cap_mb" => s.set(key, choices.caps[idx(choices.caps.len())]),
        "uninstaller" => s.set(key, v.trim().trim_matches('"')),
        "scanExclude" | "programFolders" | "palette" | "theme" | "afterScan" | "startTab" | "alertFreeGb" | "alertGrowGb" => s.set(key, v.trim()),
        "searchColumns" => s.set("searchColsHidden", v),
        "searchDrivesOn" => { s.set(key, v); s.set("searchDrivesOff", ""); s.set_bool("oSearchDrives", false); }
        "aiWebLookup" | "oExplorer" | "communityFetch" => {}
        _ => other(s),
    }
}

pub struct PrefChoices {
    pub units: &'static [&'static str],
    pub aa: &'static [&'static str],
    pub caps: &'static [u32],
}

pub fn wizard_choices(choices: Option<Vec<String>>, current: &str) -> Option<Vec<String>> {
    let mut list = choices?;
    if current.is_empty() { list.insert(0, String::new()); }
    Some(list)
}

pub fn wizard_model(typed: String, pick: Option<i32>, choices: Option<Vec<String>>) -> String {
    match (pick, choices) {
        (Some(i), Some(list)) => usize::try_from(i).ok().and_then(|i| list.get(i).cloned()).unwrap_or(typed),
        _ => typed,
    }
}

pub type HistoryDiskSummary = Result<(usize, u64, usize), String>;

pub fn history_disk_summary(summary: &Option<HistoryDiskSummary>, size: impl Fn(u64) -> String) -> String {
    match summary {
        Some(Ok((n, bytes, 0))) => format!("{}, {}", crate::format::plural(*n as u64, "snapshot"), size(*bytes)),
        Some(Ok((n, bytes, busy))) => format!("{}, {} ({busy} in use right now)", crate::format::plural(*n as u64, "snapshot"), size(*bytes)),
        Some(Err(e)) => e.clone(),
        None => "Checking History...".into(),
    }
}

pub fn step_title(p: usize, pages: usize, title: &str) -> String {
    format!("Step {} of {pages}: {}", p + 1, title)
}

pub fn step_dots(p: usize, pages: usize) -> String {
    (0..pages).map(|i| if i == p { "●" } else { "○" }).collect::<Vec<_>>().join(" ")
}

pub fn step_action(p: usize, pages: usize) -> &'static str {
    if p + 1 == pages { "Finish" } else { "Next" }
}

pub fn step_back_enabled(p: usize) -> bool {
    p > 0
}

pub fn previous_step(page: usize) -> usize {
    page.saturating_sub(1)
}

pub fn has_next_step(page: usize, pages: usize) -> bool {
    page + 1 < pages
}

pub fn error_group(key: &str, groups: impl IntoIterator<Item = &'static [SettingGroup]>) -> Option<(usize, usize)> {
    for (sec, groups) in groups.into_iter().enumerate() {
        if let Some(group) = groups.iter().position(|g| g.1.contains(&key)) {
            return Some((sec, group));
        }
    }
    None
}

pub fn error_page(key: &str, pages: impl IntoIterator<Item = &'static [&'static str]>) -> Option<usize> {
    pages.into_iter().position(|keys| keys.contains(&key))
}

pub fn ai_name(name: &str) -> String {
    name.trim().chars().filter(|c| !c.is_control()).take(40).collect()
}

pub fn preference_error(key: &str, v: &str, number: impl FnOnce() -> Option<String>) -> Option<String> {
    match key {
        "scanExclude" => sprawl_advisor::exclusions::parse(v).err(),
        "programFolders" => sprawl_advisor::program_folders::parse(v).err(),
        "uninstaller" => uninstaller_path(v).err(),
        _ => number(),
    }
}

pub fn provider_at(index: usize) -> Provider {
    Provider::ALL[index.min(Provider::ALL.len() - 1)]
}

pub struct ProviderFields {
    pub key: bool,
    pub url: bool,
    pub load_models: bool,
    pub codex_risk: bool,
    pub model: bool,
}

pub fn provider_fields(p: Provider) -> ProviderFields {
    ProviderFields {
        key: p.needs_key(),
        url: p == Provider::OpenAi,
        load_models: matches!(p, Provider::OpenAi | Provider::Anthropic),
        codex_risk: p == Provider::Codex,
        model: p != Provider::Off,
    }
}

// an empty model, or another provider's default, becomes this provider's default
pub fn use_default_model(p: Provider, m: &str) -> bool {
    p != Provider::Off && (m.is_empty() || Provider::ALL.iter().any(|q| q.default_model() == m))
}

pub fn key_hint(forget: bool, has: bool) -> &'static str {
    if forget { "Key will be removed on Save" } else if has { "Saved key; leave empty to keep it" } else { "Paste an API key" }
}

pub fn effort_default(provider: Provider, levels: &[String]) -> String {
    sprawl_advisor::llm::effort::sprawl_default(provider, levels)
        .map_or_else(|| "Default (provider)".to_string(), |d| format!("Default ({d})"))
}

pub fn effort_pick(levels: &[String], saved: Option<&String>) -> usize {
    saved.and_then(|v| levels.iter().position(|l| l == v)).map_or(0, |i| i + 1)
}

pub fn changed_preferences<P>(draft: &HashMap<&'static str, String>, orig: &HashMap<&'static str, String>, prefs: impl IntoIterator<Item = (&'static str, P)>) -> Vec<(P, String)> {
    prefs
        .into_iter()
        .filter(|(key, _)| *key != "aiWebLookup")
        .filter_map(|(key, p)| {
            let v = draft.get(key)?;
            (orig.get(key) != Some(v)).then(|| (p, v.clone()))
        })
        .collect()
}

pub fn number_error(v: &str, floor: u64, max: u64, label: &str, unit: &str) -> Option<String> {
    if choice_number(v, floor, max).is_none() {
        Some(format!("{}: enter a whole number from {} to {} {unit}.", label, floor, max))
    } else {
        None
    }
}

pub fn ai_address_error(ai: &AiConfig) -> Option<String> {
    if ai.provider == Provider::OpenAi && !ai.base_url.is_empty() && sprawl_advisor::llm::agent::host_of(&ai.base_url).is_none() {
        return Some("Enter a valid server address, or choose a service from the dropdown.".into());
    }
    None
}

pub fn search_drives_draft<'a>(draft: Option<&String>, changes: impl IntoIterator<Item = (&'a String, bool)>) -> String {
    let mut on: BTreeSet<_> = draft.into_iter().flat_map(|s| s.split(',')).map(str::trim).filter(|d| !d.is_empty()).map(str::to_ascii_uppercase).collect();
    for (d, value) in changes {
        if value { on.insert(d.clone()); } else { on.remove(d); }
    }
    on.into_iter().collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::{card_size, PrefPage};

    #[test]
    fn normal_navigation_resets_the_list_page() {
        let mut page = PrefPage::default();
        page.next_list_page();
        page.select(2, 1);
        assert_eq!((page.section(), page.group(), page.list_page()), (2, 1, 0));

        page.next_list_page();
        page.select_group(3);
        assert_eq!((page.section(), page.group(), page.list_page()), (2, 3, 0));
    }

    #[test]
    fn validation_navigation_preserves_the_list_page() {
        let mut page = PrefPage::default();
        page.select(2, 1);
        page.next_list_page();
        page.select_error(4, 3);
        assert_eq!((page.section(), page.group(), page.list_page()), (4, 3, 1));
    }

    #[test]
    fn numeric_edits_reject_punctuation_overflow_and_out_of_range_input() {
        use super::choice_number as read;
        assert_eq!(read(" 15 ", 1, 30), Some(15));
        for invalid in ["1.5", "1,5", "1e1", "-1", " ", "0", "31", "18446744073709551616"] {
            assert_eq!(read(invalid, 1, 30), None, "{invalid}");
        }
    }

    #[test]
    fn unrelated_settings_do_not_write_ai_but_key_and_web_changes_do() {
        use super::ai_needs_save as needs;
        assert!(!needs(false, false, false, " "));
        assert!(!needs(false, true, true, ""));
        assert!(needs(true, false, false, ""));
        assert!(needs(false, false, true, ""));
        assert!(needs(false, false, false, "fixture key"));
    }

    #[test]
    fn either_saved_or_draft_offline_blocks_a_request() {
        use super::request_allowed as allowed;
        assert!(allowed(false, false));
        assert!(!allowed(true, false));
        assert!(!allowed(false, true));
        assert!(!allowed(true, true));
    }

    #[test]
    fn the_last_keep_page_still_contains_every_entry() {
        let n = 213;
        let (first, pages) = super::page_range(n, 0);
        assert!(pages > 1 && first.start == 0);
        let all: Vec<_> = (0..pages).flat_map(|i| super::page_range(n, i).0).collect();
        assert_eq!(all, (0..n).collect::<Vec<_>>());
        assert_eq!(super::page_range(n, pages).0.end, n);
    }

    #[test]
    fn the_card_keeps_its_size_with_room_and_shrinks_without() {
        assert_eq!(card_size(true, 1680.0, 1080.0), (940.0, 680.0));
        assert_eq!(card_size(false, 1680.0, 1080.0), (640.0, 610.0));
        assert_eq!(card_size(true, 0.0, 0.0), (940.0, 680.0));
        assert_eq!(card_size(true, 1000.0, 560.0), (940.0, 512.0));
        assert_eq!(card_size(true, 760.0, 520.0), (712.0, 472.0));
        assert_eq!(card_size(false, 500.0, 300.0), (452.0, 252.0));
        assert_eq!(card_size(true, 100.0, 100.0), (240.0, 240.0));
    }
}
