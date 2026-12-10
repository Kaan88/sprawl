//! The Settings page's model: the draft the page edits, Save and Cancel, Reset, Find, and what
//! the page shows that is not a setting (the drives, the keep list, the backups).
//!
//! Sprawl holds a draft: every change is in `values` and nothing is written until Save, which
//! stages the changed settings through the shared code (`sprawl_shell::wizard_logic::stage_pref`,
//! as the WinUI front end's `wizard_finish` does) and writes them through Sprawl's own settings
//! code, which keeps every other line. Where the file is, or that none is written at all, is the
//! page's [`Store`]: a picture or a test never has the user's own.
//!
//! No drawing here, and nothing of the toolkit: the page ([`crate::settings_page`]) builds its rows
//! from this and reads the draft back.

use std::collections::HashMap;
use std::path::PathBuf;

use sprawl_advisor::config::{AiConfig, Provider};
use sprawl_shell::prefs::{self, Kind, Pref, Sec, PREFS};
use sprawl_shell::settings::Settings;
use sprawl_shell::theme_options::{self, Opt, OPTS, THEME_GROUPS};
use sprawl_shell::wizard_logic::{self, PrefChoices, SettingGroup, SettingsHit};

/// Where Save writes.
#[derive(Clone, Debug, PartialEq)]
pub enum Store {
    /// The user's own settings file, through `Settings::save`.
    Real,
    /// A file of `<root>/Sprawl/settings.ini` form, for tests.
    File(PathBuf),
    /// Nowhere: a picture. Save says so and keeps the draft.
    Never,
}

/// What the page shows that Sprawl's settings file does not hold. The window's host fills it
/// (the drives, the keep list); [`Env::demo`] fills it with stand-ins for pictures and tests.
#[derive(Clone, Default)]
pub struct Env {
    /// The fixed drives Search may read: the root (`D:\`) and the volume's name.
    pub drives: Vec<(String, String)>,
    /// The Advisor's keep list.
    pub kept: Vec<String>,
    /// The registry backups, one line each.
    pub backups: Vec<String>,
    /// How many recent searches are kept.
    pub recent: usize,
    /// What the saved scans take, said in words (`None`: not known yet).
    pub history: Option<String>,
    /// The AI request log's size, and how many folder labels the AI gave.
    pub log: String,
    pub labels: String,
    /// Sprawl runs as administrator: the five permissions can be changed.
    pub elevated: bool,
    /// Community cleaners are fetched.
    pub community: bool,
    /// The AI provider as saved.
    pub ai: AiConfig,
    /// A key is saved for the provider.
    pub has_key: bool,
    /// The line that adds Sprawl to the user's own Claude Code.
    pub mcp: String,
}

impl Env {
    /// Stand-ins for a picture or a test: no real drive, path, name or file.
    pub fn demo() -> Env {
        Env {
            drives: vec![("D:\\".into(), "Data".into()), ("E:\\".into(), "Archive".into())],
            kept: vec!["D:\\Photos".into(), "C:\\Work\\Tax".into()],
            backups: vec!["Explorer recent lists  \u{b7}  2 Dec 2026  \u{b7}  41 values".into()],
            recent: 12,
            history: Some("38 snapshots, 412 MiB".into()),
            log: "214 KiB".into(),
            labels: "31 folder labels".into(),
            elevated: false,
            community: false,
            ai: AiConfig { provider: Provider::ClaudeCode, model: "claude-sonnet".into(), ..AiConfig::default() },
            has_key: false,
            mcp: "claude mcp add sprawl -- sprawl.exe --mcp".into(),
        }
    }
}

/// A setting that cannot be saved as it stands: the section and group to show it in, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Invalid {
    pub key: &'static str,
    pub sec: usize,
    pub group: usize,
    pub message: String,
}

/// The draft, and what it was when the page opened.
pub struct Draft {
    /// Sprawl's settings as read (and as last saved); Save stages into a copy.
    pub settings: Settings,
    pub env: Env,
    pub store: Store,
    values: HashMap<&'static str, String>,
    orig: HashMap<&'static str, String>,
}

/// The light or dark choice kept under `theme`.
pub const MODE_KEY: &str = "theme";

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
        "theme" => num("theme", 0.0, (prefs::THEME_CHOICES.len() - 1) as f64),
        "alertFreeGb" | "alertGrowGb" => num(p.key, 1.0, 3.0),
        "startTab" => num("startTab", 0.0, (prefs::OPEN_ON.len() - 1) as f64),
        "snapshot_cap_mb" => {
            let cap = settings.num("snapshot_cap_mb").unwrap_or(1024.0) as u32;
            prefs::CAPS_MB.iter().position(|&c| c == cap).unwrap_or(1).to_string()
        }
        "uninstaller" | "scanExclude" | "programFolders" | "searchDrivesOn" => settings.get(p.key).unwrap_or("").to_string(),
        "searchColumns" => settings.get("searchColsHidden").unwrap_or("").to_string(),
        "communityFetch" => on(env.community),
        // the administrator switches live in a store only an administrator can write; the new
        // front end does not read it yet, so they show off
        k if is_admin(k) => "0".to_string(),
        _ => match &p.kind {
            Kind::Number(knob, _) => knob.clamp(settings.num(p.key).map_or(knob.default, |v| v as u64)).to_string(),
            Kind::Switch(d) => on(settings.bool(p.key).unwrap_or(*d)),
            _ => return p.default_value(),
        },
    })
}

/// The five permissions and Always run as administrator: kept in the administrator-only store.
pub fn is_admin(key: &str) -> bool {
    matches!(key, "oAlwaysAdmin" | "adminShellMenu" | "adminHandOff" | "adminClaudeCode" | "adminUserTools" | "adminMcpDisk")
}

/// Settings the draft holds but Save does not write: they are staged by other code in the WinUI
/// front end (the AI step, the Advisor's memory, Explorer's menu, the administrator store), none
/// of which the page is wired to yet. The page shows them fixed.
pub fn not_wired(key: &str) -> bool {
    is_admin(key) || matches!(key, "aiWebLookup" | "communityFetch" | "oExplorer" | "ai" | "mcp")
}

impl Draft {
    /// A draft of `settings`, as they are now.
    pub fn new(settings: Settings, env: Env, store: Store) -> Draft {
        let values: HashMap<&'static str, String> = PREFS.iter().filter_map(|p| Some((p.key, initial(&settings, &env, p)?))).collect();
        Draft { settings, env, store, orig: values.clone(), values }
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
        self.values.insert(key, value.into());
    }

    /// The settings that differ from when the draft was made, in the settings' order.
    pub fn changed(&self) -> Vec<&'static Pref> {
        wizard_logic::changed_preferences(&self.values, &self.orig, PREFS.iter().map(|p| (p.key, p))).into_iter().map(|(p, _)| p).collect()
    }

    /// Whether anything differs.
    pub fn dirty(&self) -> bool {
        !self.changed().is_empty()
    }

    /// Cancel: the draft is what it was.
    pub fn cancel(&mut self) {
        self.values = self.orig.clone();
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
        None
    }

    /// Save: the changed settings staged into a copy of the settings and written through the
    /// store; on success the copy is what the settings are and the draft is the new baseline.
    /// Returns the keys written, or why nothing was (the draft is kept).
    pub fn save(&mut self) -> Result<Vec<&'static str>, String> {
        if let Some(bad) = self.invalid() {
            return Err(bad.message);
        }
        let changed: Vec<&'static Pref> = self.changed().into_iter().filter(|p| !not_wired(p.key)).collect();
        let mut staged = self.settings.clone();
        for p in &changed {
            let choices = PrefChoices { units: &prefs::UNIT_ITEMS, aa: &prefs::AA_ITEMS, caps: &prefs::CAPS_MB };
            let v = self.get(p.key).to_string();
            wizard_logic::stage_pref(&mut staged, p.key, &v, choices, |s| match p.kind {
                Kind::Switch(_) => s.set_bool(p.key, v == "1"),
                Kind::Number(k, _) => s.set(p.key, wizard_logic::choice_number(&v, k.floor, k.max).unwrap_or(k.default)),
                _ => {}
            });
        }
        match &self.store {
            Store::Real => staged.save().map_err(|e| format!("Couldn't save the settings: {e}"))?,
            Store::File(path) => staged.save_to(path).map_err(|e| format!("Couldn't save the settings: {e}"))?,
            Store::Never => return Err("This run does not save settings.".into()),
        }
        self.settings = staged;
        self.orig = self.values.clone();
        Ok(changed.into_iter().map(|p| p.key).collect())
    }

    /// Reset: the defaults of `keys` (those on screen) staged in the draft, as the WinUI front end's
    /// `reset_draft` does. The administrator switches only when elevated.
    pub fn reset(&mut self, keys: &[&'static str]) {
        let plan = wizard_logic::reset_plan("section", keys, is_admin);
        let elevated = self.env.elevated;
        let prefs = PREFS.iter().map(|p| (p.key, p));
        wizard_logic::reset_draft(&mut self.values, plan.keys, elevated, prefs, is_admin, |p| p.default_value());
    }

    /// The choice picked for Theme page option `o` (not `mode`), as the settings keep it.
    pub fn look(&self, o: &Opt) -> usize {
        theme_options::index_of(o, self.settings.get(&format!("look.{}", o.key)))
    }

    /// The preset the settings' look and the draft's light or dark make.
    pub fn preset(&self) -> usize {
        theme_options::preset_of(|k| OPTS.iter().find(|o| o.key == k).map_or(0, |o| self.look(o)), self.index(MODE_KEY))
    }
}

/// The section (an index of `Sec::ALL`) and group (an index of its groups) holding setting `key`.
pub fn place(key: &str) -> Option<(usize, usize)> {
    Sec::ALL.iter().enumerate().find_map(|(si, s)| groups(*s).iter().position(|g| g.1.contains(&key)).map(|gi| (si, gi)))
}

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
    for p in PREFS.iter().filter(|p| p.sec != Sec::Theme) {
        if let Some(si) = Sec::ALL.iter().position(|s| *s == p.sec) {
            rows.push((si, p.key, p.label, p.help, p.sec.title(), p.sec.groups()));
        }
    }
    let theme = Sec::ALL.iter().position(|s| *s == Sec::Theme).unwrap_or(1);
    rows.push((theme, "preset", "Preset", "Sprawl, Windows, Midnight, Paper or Custom: a set of picks for every option below", Sec::Theme.title(), THEME_GROUPS));
    for o in OPTS.iter() {
        rows.push((theme, o.key, o.label, "", Sec::Theme.title(), THEME_GROUPS));
    }
    wizard_logic::find_settings(query, rows)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A settings file of its own in a folder of its own: never the user's.
    pub(crate) fn scratch(name: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("sprawl-next-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Sprawl")).unwrap();
        (root.clone(), root.join("Sprawl").join("settings.ini"))
    }

    fn draft(store: Store) -> Draft {
        Draft::new(Settings::default(), Env::demo(), store)
    }

    #[test]
    fn a_new_draft_holds_the_defaults_and_nothing_differs() {
        let d = draft(Store::Never);
        for p in PREFS.iter().filter(|p| p.sec != Sec::Theme || p.key == "theme") {
            if let Some(want) = p.default_value() {
                if matches!(p.key, "aiWebLookup" | "communityFetch") {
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
    fn save_writes_the_changed_settings_through_the_store_and_keeps_every_other_line() {
        let (root, file) = scratch("save");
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
        for line in ["keepMe=yes", "decimal=1", "units=uGB", "tuneLaterDays=45", "theme=2"] {
            assert!(text.lines().any(|l| l == line), "{line} in {text}");
        }
        // the map's strength is kept as the fraction the shared code gives (a float, 1.2 about)
        assert!(text.lines().any(|l| l.starts_with("lift=1.1") || l.starts_with("lift=1.2")), "{text}");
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
        let (root, file) = scratch("bad");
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
        let (root, file) = scratch("unwired");
        let mut d = Draft::new(Settings::load_from(&file), Env::demo(), Store::File(file.clone()));
        d.set("oAlwaysAdmin", "1");
        d.set("aiWebLookup", "1");
        d.set("decimal", "1");
        assert_eq!(d.save().unwrap(), ["decimal"]);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("oAlwaysAdmin") && !text.contains("aiWebLookup"), "{text}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reset_stages_the_defaults_of_the_keys_it_is_given_only() {
        let mut d = draft(Store::Never);
        d.set("decimal", "1");
        d.set("tuneLaterDays", "45");
        d.set("oAlwaysAdmin", "1");
        d.reset(&["decimal", "oAlwaysAdmin"]);
        assert_eq!(d.get("decimal"), "0");
        assert_eq!(d.get("tuneLaterDays"), "45", "another group is left alone");
        assert_eq!(d.get("oAlwaysAdmin"), "1", "an administrator switch is reset only when elevated");
        d.env.elevated = true;
        d.reset(&["oAlwaysAdmin"]);
        assert_eq!(d.get("oAlwaysAdmin"), "0");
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
        // every setting a hit can name is on a page
        for q in ["a", "e", "size", "ai", "days"] {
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
