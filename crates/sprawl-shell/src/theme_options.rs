//! The Theme page's options, described once for both front ends: the 21 options with their
//! choices, the groups they sit in, and the presets as the options each one sets. The WinUI
//! front end builds its `Look` from these names (`themepage.rs`); the new front end shows them.

/// One option on the page: its key in a copied theme, its label, and its choices as (name in a
/// copied theme, words on the page), in the order the dropdown lists them. `mode` (light or dark) is not in
/// `Look`: it is the Theme setting that was there before this page.
pub struct Opt {
    pub key: &'static str,
    pub label: &'static str,
    pub group: usize,
    pub choices: &'static [(&'static str, &'static str)],
}

pub const GROUPS: [&str; 5] = ["Colour", "Shape", "Feel", "Text and space", "Custom accent"];
pub const CUSTOM_ACCENT_GROUP: usize = 4;
/// The dropdowns sit in two columns, as the mockup's grid does.
pub const COLUMNS: usize = 2;

/// Only options that exist are here; each group fits at most four rows of two controls.
pub const OPTS: [Opt; 21] = [
    Opt { key: "mode", label: "Light or dark", group: 0, choices: &[("like", "Like Windows"), ("light", "Light"), ("dark", "Dark")] },
    Opt { key: "accent", label: "Accent", group: 0, choices: &[("windows", "Windows accent"), ("azure", "Azure"), ("iris", "Iris"), ("violet", "Violet"), ("sunset", "Sunset"), ("custom", "Custom colour")] },
    Opt { key: "strength", label: "Accent strength", group: 0, choices: &[("aswindows", "As Windows gives it"), ("stronger", "Stronger")] },
    Opt { key: "surfaces", label: "Surfaces", group: 0, choices: &[("ink", "Ink"), ("graphite", "Graphite"), ("tinted", "Tinted"), ("black", "Black"), ("slate", "Slate"), ("warmgrey", "Warm grey")] },
    Opt { key: "backdrop", label: "Backdrop", group: 0, choices: &[("solid", "Solid"), ("mica", "Mica"), ("acrylic", "Acrylic")] },
    Opt { key: "contrast", label: "Contrast", group: 0, choices: &[("normal", "Normal"), ("strong", "Strong")] },
    Opt { key: "risks", label: "Risk colours", group: 0, choices: &[("standard", "Standard"), ("safe", "Colour-blind safe")] },
    Opt { key: "folders", label: "Folder icons", group: 0, choices: &[("classic", "Classic yellow"), ("accent", "Accent"), ("grey", "Grey")] },
    Opt { key: "corners", label: "Corners", group: 1, choices: &[("four8", "4 / 8"), ("six10", "6 / 10"), ("eight14", "8 / 14"), ("pills", "Pills"), ("square", "Square")] },
    Opt { key: "chips", label: "Chips", group: 1, choices: &[("pills", "Pills"), ("soft", "Soft pills"), ("rect", "Rectangles")] },
    Opt { key: "tabs", label: "Tabs", group: 1, choices: &[("underline", "Underline"), ("pills", "Pills")] },
    Opt { key: "controls", label: "Controls", group: 1, choices: &[("outlined", "Outlined"), ("soft", "Soft filled"), ("stock", "Windows stock")] },
    Opt { key: "ticks", label: "Tick boxes", group: 1, choices: &[("square", "Square"), ("round", "Round")] },
    Opt { key: "bars", label: "Bars", group: 1, choices: &[("solid", "Solid"), ("gradient", "Gradient"), ("thin", "Thin line")] },
    Opt { key: "selection", label: "Selection", group: 1, choices: &[("fill", "Fill"), ("bar", "Accent bar"), ("both", "Both")] },
    Opt { key: "press", label: "Press feedback", group: 2, choices: &[("liftsink", "Lift and sink"), ("pressin", "Press-in"), ("fade", "Clear fade"), ("faint", "Faint")] },
    Opt { key: "motion", label: "Motion", group: 2, choices: &[("subtle", "Subtle"), ("lively", "Lively"), ("none", "None")] },
    Opt { key: "finish", label: "Finish", group: 2, choices: &[("soft", "Soft depth"), ("flat", "Flat")] },
    Opt { key: "smalltext", label: "Small text", group: 3, choices: &[("leadwords", "13 px, lead words"), ("plain", "13 px"), ("grey12", "12 px, grey")] },
    Opt { key: "text", label: "Text size", group: 3, choices: &[("aswritten", "100%"), ("110", "110%"), ("125", "125%")] },
    Opt { key: "density", label: "Table density", group: 3, choices: &[("compact", "Compact"), ("comfortable", "Comfortable"), ("roomy", "Roomy")] },
];

pub const PRESETS: [&str; 5] = ["Sprawl", "Windows", "Midnight", "Paper", "Custom"];
/// The index of Custom in [`PRESETS`].
pub const CUSTOM: usize = 4;

/// The option named `key`.
pub fn opt(key: &str) -> Option<&'static Opt> {
    OPTS.iter().find(|o| o.key == key)
}

/// What preset `i` sets over Sprawl's own look, as `key=value` options, and the light or dark
/// choice it sets (an index of `prefs::THEME_CHOICES`; None: leaves it as it is). Custom (the
/// last) has none: it is the user's own. Midnight and Paper keep the corners, small text and chips
/// they had before the default look moved (4 / 8, lead words, pills).
pub fn preset_over(i: usize) -> Option<(&'static str, Option<usize>)> {
    Some(match i {
        0 => ("", Some(0)),
        1 => ("surfaces=graphite;motion=none;smalltext=plain;backdrop=mica;chips=rect;controls=stock;selection=both;press=fade;finish=flat;corners=four8", None),
        2 => ("surfaces=black;accent=iris;strength=stronger;finish=soft;corners=four8;smalltext=leadwords;chips=pills", Some(2)),
        3 => ("surfaces=graphite;motion=none;finish=flat;press=faint;corners=four8;smalltext=leadwords;chips=pills", Some(1)),
        _ => return None,
    })
}

/// The groups of the Theme section as the new Settings page and its Find list them: the presets
/// first, then the options by group (`GROUPS`, less Custom accent, which has no row of its own).
pub const THEME_GROUPS: &[(&str, &[&str])] = &[
    ("Preset", &["preset"]),
    ("Colour", &["mode", "accent", "strength", "surfaces", "backdrop", "contrast", "risks", "folders"]),
    ("Shape", &["corners", "chips", "tabs", "controls", "ticks", "bars", "selection"]),
    ("Feel", &["press", "motion", "finish"]),
    ("Text and space", &["smalltext", "text", "density"]),
];

/// Sprawl's own look in this version, as the options it sets (`Look::default()` of the WinUI
/// front end, which holds a test that says so).
pub const DEFAULTS: &str = "accent=windows;strength=aswindows;surfaces=tinted;backdrop=solid;contrast=normal;risks=standard;folders=classic;corners=six10;chips=rect;tabs=underline;controls=outlined;ticks=square;bars=solid;selection=fill;press=liftsink;motion=subtle;finish=flat;smalltext=grey12;text=aswritten;density=compact";

/// The name Sprawl's own look has for option `key` (`mode` has none: Like Windows is its first).
pub fn default_name(key: &str) -> Option<&'static str> {
    DEFAULTS.split(';').filter_map(|p| p.split_once('=')).find(|(k, _)| *k == key).map(|(_, v)| v)
}

/// The choice of `o` that `name` (as kept in the settings' `look.<option>`) is; a missing or
/// unknown name is Sprawl's own. A custom accent is kept as its colour, `#rrggbb`, and is the
/// Custom colour choice; the word `custom` itself names no colour and is Sprawl's own (as the
/// WinUI front end's `Accent::from_name` reads them).
pub fn index_of(o: &Opt, name: Option<&str>) -> usize {
    let own = || default_name(o.key).and_then(|d| o.choices.iter().position(|c| c.0 == d)).unwrap_or(0);
    if o.key == "accent" {
        if name.is_some_and(is_colour) {
            return o.choices.iter().position(|c| c.0 == "custom").unwrap_or_else(own);
        }
        if name == Some("custom") {
            return own();
        }
    }
    name.and_then(|n| o.choices.iter().position(|c| c.0 == n)).unwrap_or_else(own)
}

/// `#` and six hex digits: a custom accent as the settings keep it.
fn is_colour(name: &str) -> bool {
    name.strip_prefix('#').is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Which preset the picks are: the first one they match, else Custom. `pick` gives the choice
/// picked for an option (not `mode`), `mode` the light or dark choice. Sprawl's own look is its
/// own in light or dark; Midnight and Paper are a light or dark of their own.
pub fn preset_of(pick: impl Fn(&str) -> usize, mode: usize) -> usize {
    (0..CUSTOM)
        .find(|&i| {
            let Some((over, m)) = preset_over(i) else { return false };
            let named: Vec<(&str, &str)> = over.split(';').filter_map(|p| p.split_once('=')).collect();
            let looks = OPTS.iter().filter(|o| o.key != "mode").all(|o| {
                let want = index_of(o, named.iter().find(|(k, _)| *k == o.key).map(|(_, v)| *v));
                pick(o.key) == want
            });
            looks && (i == 0 || m.is_none_or(|m| m == mode))
        })
        .unwrap_or(CUSTOM)
}

// ------------------------------------------------------------------ the picks, and a theme as a line

/// The options in the order a copied theme lists them (Light or dark, `mode`, comes last).
pub const KV_ORDER: [&str; 20] = [
    "accent", "surfaces", "contrast", "folders", "corners", "motion", "bars", "smalltext", "ticks", "text",
    "backdrop", "strength", "risks", "chips", "tabs", "controls", "selection", "press", "finish", "density",
];

/// What the line in the bar says after each button of the Theme page (the WinUI front end's words).
pub const NOTE_COPIED: &str = "Copied this theme. Paste it into Sprawl on another PC with Paste theme.";
pub const NOTE_PASTED: &str = "Pasted the theme; only the options Sprawl knows were taken. Press Save to use it.";
pub const NOTE_NOT_A_THEME: &str = "The clipboard doesn't hold a theme from Copy theme, so nothing changed.";
pub const NOTE_BACK: &str = "Back to Sprawl's own look. Press Save to keep that, or Cancel.";

/// A copied theme is outside text: longer than this it is not one.
pub const MAX_LINE: usize = 2000;

/// The choices picked for the 20 options that are not Light or dark, each by its name in a copied
/// theme (a custom accent is its colour, `#rrggbb`). The settings keep them one `look.<option>`
/// key each; a missing or unknown one is Sprawl's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picks {
    names: Vec<(&'static str, String)>,
}

impl Default for Picks {
    /// Sprawl's own look.
    fn default() -> Picks {
        Picks { names: KV_ORDER.iter().map(|k| (*k, default_name(k).unwrap_or_default().to_string())).collect() }
    }
}

/// Whether `v` is a name `o` can have: one of its choices (not the word `custom`), or a colour.
fn valid(o: &Opt, v: &str) -> bool {
    (o.key == "accent" && is_colour(v)) || o.choices.iter().any(|c| c.0 == v && v != "custom")
}

impl Picks {
    /// The name picked for option `key`.
    pub fn name(&self, key: &str) -> &str {
        self.names.iter().find(|(k, _)| *k == key).map_or("", |(_, v)| v.as_str())
    }

    /// Option `key` set to `name` (lower case for a colour); false (and nothing changed) when
    /// the option has no such choice.
    pub fn set(&mut self, key: &str, name: &str) -> bool {
        let name = if is_colour(name) { name.to_ascii_lowercase() } else { name.to_string() };
        let Some(o) = opt(key).filter(|o| valid(o, &name)) else { return false };
        match self.names.iter_mut().find(|(k, _)| *k == o.key) {
            Some(slot) => slot.1 = name,
            None => return false,
        }
        true
    }

    /// The picks the settings keep: `get` reads a settings key (`look.surfaces`).
    pub fn from_settings<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Picks {
        let mut p = Picks::default();
        for k in KV_ORDER {
            if let Some(v) = get(&format!("look.{k}")) {
                p.set(k, v.trim());
            }
        }
        p
    }

    /// The choice picked for `o` (an index of its choices); a custom accent is the Custom colour one.
    pub fn index(&self, o: &Opt) -> usize {
        index_of(o, Some(self.name(o.key)))
    }

    /// The picks with option `key` set to choice `i`. Picking Custom colour keeps the colour
    /// there is, else Windows' own blue.
    pub fn with_pick(&self, key: &str, i: usize) -> Picks {
        let mut p = self.clone();
        let Some(o) = opt(key) else { return p };
        let i = i.min(o.choices.len() - 1);
        if key == "accent" && o.choices[i].0 == "custom" {
            if p.custom_accent().is_none() {
                p.set("accent", "#0078d4");
            }
        } else {
            p.set(key, o.choices[i].0);
        }
        p
    }

    /// The colour of a custom accent, `0xRRGGBB`.
    pub fn custom_accent(&self) -> Option<u32> {
        let name = self.name("accent");
        is_colour(name).then(|| u32::from_str_radix(&name[1..], 16).ok()).flatten()
    }

    /// The picks as `key=value;...` in a copied theme's order, a custom accent as `#rrggbb`.
    pub fn to_kv(&self) -> String {
        KV_ORDER.iter().map(|k| format!("{k}={}", self.name(k))).collect::<Vec<_>>().join(";")
    }

    /// The options that make colours, as `theme_colours` takes them.
    pub fn colour_picks(&self) -> crate::theme_colours::ColourPicks<'_> {
        crate::theme_colours::ColourPicks {
            accent: self.name("accent"),
            strength: self.name("strength"),
            surfaces: self.name("surfaces"),
            contrast: self.name("contrast"),
            backdrop: self.name("backdrop"),
            risks: self.name("risks"),
            folders: self.name("folders"),
        }
    }

    /// The `look.<option>` settings these picks are: every option's key and name.
    pub fn settings(&self) -> impl Iterator<Item = (String, &str)> + '_ {
        self.names.iter().map(|(k, v)| (format!("look.{k}"), v.as_str()))
    }
}

/// A theme as one line, Light or dark (`mode`, an index of `OPTS[0]`'s choices) last:
/// `accent=iris;...;mode=dark`. WinUI's Copy theme writes the same.
pub fn line(picks: &Picks, mode: usize) -> String {
    format!("{};mode={}", picks.to_kv(), OPTS[0].choices[mode.min(OPTS[0].choices.len() - 1)].0)
}

/// How many parts of `s` are a known option with a known value.
fn known(s: &str) -> usize {
    s.split(';').filter_map(|p| p.split_once('=')).filter(|(k, v)| {
        let (k, v) = (k.trim(), v.trim());
        opt(k).is_some_and(|o| valid(o, v))
    }).count()
}

/// A line as Copy theme wrote it, or outside text claiming to be one: only known options with
/// known values are taken (the rest are Sprawl's own), and the light or dark choice if it has
/// one. None when it is too long or nothing in it is known.
pub fn parse_line(s: &str) -> Option<(Picks, Option<usize>)> {
    if s.len() > MAX_LINE || known(s) == 0 {
        return None;
    }
    let mut picks = Picks::default();
    let mut mode = None;
    for (k, v) in s.split(';').filter_map(|p| p.split_once('=')) {
        let (k, v) = (k.trim(), v.trim());
        if k == "mode" {
            // the first `mode=` that names one, as the WinUI front end's `parse_line` takes it
            mode = mode.or_else(|| OPTS[0].choices.iter().position(|c| c.0 == v));
        } else {
            picks.set(k, v);
        }
    }
    Some((picks, mode))
}

/// The picks of preset `i` and the light or dark choice it sets (None: leaves it as it is).
/// Custom has none: it is the user's own.
pub fn preset(i: usize) -> Option<(Picks, Option<usize>)> {
    let (over, mode) = preset_over(i)?;
    let mut picks = Picks::default();
    for (k, v) in over.split(';').filter_map(|p| p.split_once('=')) {
        picks.set(k, v);
    }
    Some((picks, mode))
}

/// Which preset the picks are (the first one they match, else Custom).
pub fn which(picks: &Picks, mode: usize) -> usize {
    preset_of(|k| opt(k).map_or(0, |o| picks.index(o)), mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `DEFAULTS` in a copied theme's order.
    const DEFAULTS_ORDERED: &str = "accent=windows;surfaces=tinted;contrast=normal;folders=classic;corners=six10;motion=subtle;bars=solid;smalltext=grey12;ticks=square;text=aswritten;backdrop=solid;strength=aswindows;risks=standard;chips=rect;tabs=underline;controls=outlined;selection=fill;press=liftsink;finish=flat;density=compact";

    #[test]
    fn the_groups_hold_every_option_once() {
        let mut keys: Vec<&str> = THEME_GROUPS.iter().flat_map(|g| g.1.iter().copied()).filter(|k| *k != "preset").collect();
        for o in OPTS.iter() {
            let at = THEME_GROUPS.iter().position(|g| g.1.contains(&o.key)).unwrap_or_else(|| panic!("{}", o.key));
            assert_eq!(THEME_GROUPS[at].0, GROUPS[o.group], "{}", o.key);
            assert_eq!(keys.iter().filter(|k| **k == o.key).count(), 1, "{}", o.key);
        }
        keys.sort();
        assert_eq!(keys.len(), OPTS.len());
    }

    #[test]
    fn a_preset_is_known_by_its_picks() {
        let own = |k: &str| OPTS.iter().find(|o| o.key == k).map_or(0, |o| index_of(o, None));
        assert_eq!(preset_of(own, 0), 0);
        assert_eq!(preset_of(own, 2), 0, "Sprawl's own look is its own in dark too");
        let windows = |k: &str| OPTS.iter().find(|o| o.key == k).map_or(0, |o| {
            let (over, _) = preset_over(1).unwrap();
            index_of(o, over.split(';').filter_map(|p| p.split_once('=')).find(|(n, _)| *n == k).map(|(_, v)| v))
        });
        assert_eq!(preset_of(windows, 1), 1);
        assert_eq!(preset_of(windows, 2), 1, "Windows leaves light or dark alone");
        assert_eq!(preset_of(|k| if k == "ticks" { 1 } else { own(k) }, 0), CUSTOM);
    }

    #[test]
    fn picks_default_to_sprawls_own_and_keep_a_theme_as_a_line() {
        let own = Picks::default();
        assert_eq!(which(&own, 0), 0);
        assert_eq!(line(&own, 0), format!("{DEFAULTS_ORDERED};mode=like"));
        let mut p = own.clone();
        assert!(p.set("accent", "#12AB9F") && p.set("surfaces", "slate"));
        assert!(!p.set("surfaces", "wobbly") && !p.set("nothing", "x") && !p.set("accent", "custom"));
        assert_eq!(p.custom_accent(), Some(0x12AB9F));
        assert_eq!(p.index(opt("accent").unwrap()), 5, "a colour is the Custom colour choice");
        assert_eq!(parse_line(&line(&p, 2)), Some((p, Some(2))));
    }

    #[test]
    fn a_pasted_line_takes_only_what_it_knows() {
        let (p, mode) = parse_line("accent=iris;surfaces=black;mode=dark").unwrap();
        assert_eq!((p.name("accent"), p.name("surfaces"), mode), ("iris", "black", Some(2)));
        let (p, mode) = parse_line("evil=1;accent=<script>;corners=square;mode=sideways;;=;surfaces").unwrap();
        assert_eq!((p.name("accent"), p.name("corners"), mode), ("windows", "square", None));
        assert_eq!(parse_line("hello world"), None);
        assert_eq!(parse_line("accent=nothing;mode=never"), None);
        assert_eq!(parse_line("accent=custom"), None, "the word custom names no colour");
        assert_eq!(parse_line("accent=iris;mode=light;mode=dark").unwrap().1, Some(1), "the first mode is the one");
        assert_eq!(parse_line("accent=iris;mode=sideways;mode=dark;mode=light").unwrap().1, Some(2), "the first that names one");
        assert_eq!(parse_line(&"accent=iris;".repeat(500)), None, "far too long to be a theme");
    }

    #[test]
    fn picking_custom_colour_keeps_the_colour_there_is() {
        let o = opt("accent").unwrap();
        let custom = o.choices.iter().position(|c| c.0 == "custom").unwrap();
        let first = Picks::default().with_pick("accent", custom);
        assert_eq!(first.custom_accent(), Some(0x0078D4));
        let mut mine = Picks::default();
        mine.set("accent", "#102030");
        assert_eq!(mine.with_pick("accent", custom).custom_accent(), Some(0x102030));
        assert_eq!(mine.with_pick("accent", 2).name("accent"), "iris");
    }

    #[test]
    fn presets_are_picks() {
        assert_eq!(preset(0), Some((Picks::default(), Some(0))));
        let (w, m) = preset(1).unwrap();
        assert_eq!((w.name("surfaces"), w.name("backdrop"), w.name("chips"), m), ("graphite", "mica", "rect", None));
        let (mid, m) = preset(2).unwrap();
        assert_eq!((mid.name("surfaces"), mid.name("accent"), mid.name("strength"), m), ("black", "iris", "stronger", Some(2)));
        assert_eq!(preset(CUSTOM), None);
        assert_eq!(which(&w, 1), 1);
        assert_eq!(which(&w, 2), 1, "Windows leaves light or dark alone");
        assert_eq!(which(&mid, 1), CUSTOM, "Midnight is dark");
        assert_eq!(which(&mid, 2), 2);
        let (paper, _) = preset(3).unwrap();
        assert_eq!(which(&paper, 1), 3);
    }

    #[test]
    fn picks_read_the_settings_keys() {
        let kept = [("look.accent", "#12ab9f"), ("look.corners", "wobbly"), ("look.surfaces", "slate")];
        let p = Picks::from_settings(|k| kept.iter().find(|(n, _)| *n == k).map(|(_, v)| *v));
        assert_eq!((p.name("accent"), p.name("corners"), p.name("surfaces")), ("#12ab9f", "six10", "slate"));
        assert_eq!(p.settings().count(), 20);
    }
}
