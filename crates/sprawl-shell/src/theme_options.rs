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
