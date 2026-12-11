//! The colours the Theme page's options make, described once for both front ends: the surface
//! families, the accent and its strength, contrast, the colour-blind safe risks, folder icons
//! and the see-through ground of Mica and Acrylic. The WinUI front end writes the result into
//! its token table (`tokens.rs`); the new front end builds its toolkit palette from it. The
//! values are the Ink look's own, as `tokens.rs` writes them (a test there holds the two
//! together), and the colours are `0xAARRGGBB` numbers.

use std::collections::HashMap;

// ------------------------------------------------------------------ colour arithmetic

/// One channel of a colour: 16 red, 8 green, 0 blue.
pub fn channel(c: u32, shift: u32) -> u32 {
    c >> shift & 0xFF
}

/// A colour's WCAG relative luminance, from its red, green and blue (alpha ignored: every text
/// colour this reads is opaque).
pub fn luminance(c: u32) -> f64 {
    let linear = |shift: u32| {
        let v = channel(c, shift) as f64 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
}

/// The contrast between two colours as WCAG writes it: 1 at the same colour, 21 at black and
/// white.
pub fn ratio(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

/// `a` moved `p` per cent of the way to `b`, channel by channel, keeping `a`'s alpha. Whole per
/// cents on purpose: the selected row's 26 is the arithmetic the table has always used.
pub fn mix(a: u32, b: u32, p: u32) -> u32 {
    let at = |shift: u32| (channel(a, shift) * (100 - p) + channel(b, shift) * p + 50) / 100;
    (a & 0xFF00_0000) | (at(16) << 16) | (at(8) << 8) | at(0)
}

/// A hairline's alpha multiplied, capped so a firmer line stays a line.
pub fn firmer(c: u32, factor: f64, cap: u32) -> u32 {
    let a = ((c >> 24) as f64 * factor).round().min(cap as f64) as u32;
    (a << 24) | (c & 0x00FF_FFFF)
}

/// A colour's hue in degrees, and its saturation and lightness (0..1).
pub fn hsl(c: u32) -> (f64, f64, f64) {
    let (r, g, b) = (channel(c, 16) as f64 / 255.0, channel(c, 8) as f64 / 255.0, channel(c, 0) as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, s, l)
}

/// The colour a hue, saturation and lightness are drawn as, with `alpha`.
pub fn from_hsl(h: f64, s: f64, l: f64, alpha: u32) -> u32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let at = |v: f64| ((v + l - c / 2.0) * 255.0).round().clamp(0.0, 255.0) as u32;
    (alpha << 24) | (at(r) << 16) | (at(g) << 8) | at(b)
}

/// Black or white, whichever reads better on `fill`: the one rule every accent is held to, so
/// no pick can make a button's text unreadable.
pub fn on_accent(fill: u32) -> u32 {
    if ratio(0xFF00_0000, fill) >= ratio(0xFFFF_FFFF, fill) {
        0xFF00_0000
    } else {
        0xFFFF_FFFF
    }
}

/// The accent as text on the page: `fill` when it already reaches 4.5:1 against the card,
/// otherwise its HSL lightness stepped a little at a time towards the page's end (lighter on the
/// dark page, darker on the light) until it does.
pub fn accent_text(fill: u32, card: u32, light: bool) -> u32 {
    reach(fill, card, light, 4.5)
}

/// How vivid a colour is: its largest channel less its smallest.
pub fn chroma(c: u32) -> u32 {
    let ch = [(c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF];
    ch.iter().max().unwrap_or(&0) - ch.iter().min().unwrap_or(&0)
}

/// The most vivid shade among `shades` that still reaches 3:1 against `card` while black or white
/// text on it reaches 4.5:1, or None. The shade furthest from the card would be the palette's
/// darkest on the light page and its palest on the dark one: further, but no stronger to the eye.
pub fn stronger_shade(shades: &[u32], card: u32) -> Option<u32> {
    shades.iter().copied().filter(|&c| ratio(on_accent(c), c) >= 4.5 && ratio(c, card) >= 3.0).max_by_key(|&c| chroma(c))
}

/// `fill`, its HSL lightness stepped a little at a time towards the page's end until it reaches
/// `least`:1 against `card`.
pub fn reach(fill: u32, card: u32, light: bool, least: f64) -> u32 {
    let (h, s, mut l) = hsl(fill);
    let mut c = fill;
    for _ in 0..=100 {
        if ratio(c, card) >= least {
            return c;
        }
        l = if light { (l - 0.01).max(0.0) } else { (l + 0.01).min(1.0) };
        c = from_hsl(h, s, l, fill >> 24);
    }
    c
}

// ------------------------------------------------------------------ Windows' accent

/// Windows' own blue, for a PC that gives no palette.
pub const DEFAULT_PALETTE: [[u8; 3]; 7] = [[0x99, 0xEB, 0xFF], [0x4C, 0xC2, 0xFF], [0x00, 0x91, 0xF8], [0x00, 0x78, 0xD4], [0x00, 0x67, 0xC0], [0x00, 0x3E, 0x92], [0x00, 0x1A, 0x68]];

/// The accent Windows is set to: its fill for the page in use, and the seven shades of its
/// palette (lightest first) that Accent strength picks among.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Windows {
    pub fill: u32,
    pub shades: [u32; 7],
}

impl Windows {
    /// From the palette Windows keeps (Light3, Light2, Light1, the accent, Dark1, Dark2, Dark3), or
    /// Windows' own blue when there is none: dark pages fill with Light2, light pages Dark1.
    pub fn of(palette: Option<[[u8; 3]; 7]>, light: bool) -> Windows {
        let p = palette.unwrap_or(DEFAULT_PALETTE);
        let opaque = |c: [u8; 3]| 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
        Windows { fill: opaque(p[if light { 4 } else { 1 }]), shades: std::array::from_fn(|i| opaque(p[i])) }
    }
}

/// Windows' accent palette as the registry keeps it (Settings > Personalisation > Colours),
/// lightest first; None where it is not there. Read only.
pub fn read_palette() -> Option<[[u8; 3]; 7]> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY};
    let mut buf = [0u8; 32];
    let mut n = buf.len() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent"),
            &HSTRING::from("AccentPalette"),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut n),
        )
    };
    (r == ERROR_SUCCESS && n >= 28).then(|| std::array::from_fn(|i| [buf[i * 4], buf[i * 4 + 1], buf[i * 4 + 2]]))
}

impl Default for Windows {
    fn default() -> Windows {
        Windows::of(None, false)
    }
}

// ------------------------------------------------------------------ the colour dialog

/// The stock Windows colour dialog (`ChooseColorW`), starting at `initial_rgb` (`0xRRGGBB`); the
/// colour chosen, None when the user cancels. `owner` is the window's handle.
pub fn pick_colour(owner: isize, initial_rgb: u32) -> Option<u32> {
    #[repr(C)]
    struct ChooseColour {
        size: u32,
        owner: isize,
        instance: isize,
        result: u32,
        custom: *mut u32,
        flags: u32,
        data: isize,
        hook: usize,
        template: *const u16,
    }
    #[link(name = "comdlg32")]
    unsafe extern "system" {
        fn ChooseColorW(c: *mut ChooseColour) -> i32;
    }
    let swap = |c: u32| ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF);
    let mut custom = [0x00FF_FFFF; 16];
    let mut c = ChooseColour {
        size: std::mem::size_of::<ChooseColour>() as u32,
        owner,
        instance: 0,
        result: swap(initial_rgb),
        custom: custom.as_mut_ptr(),
        flags: 3,
        data: 0,
        hook: 0,
        template: std::ptr::null(),
    };
    (unsafe { ChooseColorW(&mut c) } != 0).then(|| swap(c.result))
}

// ------------------------------------------------------------------ the surface families

/// The colours a surfaces family writes down, before the ones derived from them: the page's
/// ground, the card above it, a row inside the card and a popup over it, the hairlines, and the
/// three text colours.
#[derive(Clone, Copy)]
pub struct Base {
    pub ground: u32,
    pub card: u32,
    pub row: u32,
    pub popup: u32,
    pub line1: u32,
    pub line2: u32,
    pub text1: u32,
    pub text2: u32,
    pub text3: u32,
}

/// Ink, as the tokens have always written it.
pub fn ink(light: bool) -> Base {
    Base {
        ground: if light { 0xFFE9_ECF4 } else { 0xFF11_131A },
        card: if light { 0xFFF6_F7FC } else { 0xFF19_1C26 },
        row: if light { 0xFFFF_FFFF } else { 0xFF21_2533 },
        popup: if light { 0xFFFF_FFFF } else { 0xFF1E_2230 },
        line1: if light { 0x261B_2A60 } else { 0x1FA0_B4FF },
        line2: if light { 0x401B_2A60 } else { 0x33A0_B4FF },
        text1: if light { 0xFF14_1824 } else { 0xFFEE_F1F8 },
        text2: if light { 0xFF3A_4258 } else { 0xFFB9_C2D6 },
        text3: if light { 0xFF5B_647A } else { 0xFF87_91A8 },
    }
}

/// Neutral greys: hairlines are white on the dark page and black on the light one, and the text
/// runs from #F2F2F2 to #9A9A9A (from #1A1A1A to #616161).
pub fn graphite(light: bool) -> Base {
    Base {
        ground: if light { 0xFFF3_F3F3 } else { 0xFF1C_1C1C },
        card: if light { 0xFFFB_FBFB } else { 0xFF26_2626 },
        row: if light { 0xFFFF_FFFF } else { 0xFF2E_2E2E },
        popup: if light { 0xFFFF_FFFF } else { 0xFF2B_2B2B },
        line1: if light { 0x1A00_0000 } else { 0x1AFF_FFFF },
        line2: if light { 0x2900_0000 } else { 0x2EFF_FFFF },
        text1: if light { 0xFF1A_1A1A } else { 0xFFF2_F2F2 },
        text2: if light { 0xFF40_4040 } else { 0xFFC5_C5C5 },
        text3: if light { 0xFF61_6161 } else { 0xFF9A_9A9A },
    }
}

/// A family's colours for the page, or None for Ink, whose values are the table's own. A name
/// that is not a family is Sprawl's own (Tinted).
pub fn surfaces_base(surfaces: &str, light: bool, accent: u32) -> Option<Base> {
    Some(match surfaces {
        "ink" => return None,
        "graphite" => graphite(light),
        "black" => Base {
            ground: if light { 0xFFFF_FFFF } else { 0xFF00_0000 },
            card: if light { 0xFFFF_FFFF } else { 0xFF0D_0D0F },
            row: if light { 0xFFF5_F6F8 } else { 0xFF16_161A },
            popup: if light { 0xFFFF_FFFF } else { 0xFF14_1417 },
            ..graphite(light)
        },
        "slate" => Base {
            ground: if light { 0xFFDD_E3EE } else { 0xFF1B_2030 },
            card: if light { 0xFFED_F1F7 } else { 0xFF23_2A3D },
            row: if light { 0xFFFF_FFFF } else { 0xFF2C_3449 },
            popup: if light { 0xFFFF_FFFF } else { 0xFF28_3045 },
            ..ink(light)
        },
        "warmgrey" => Base {
            ground: if light { 0xFFEF_ECE8 } else { 0xFF1A_1816 },
            card: if light { 0xFFF8_F6F3 } else { 0xFF24_211E },
            row: if light { 0xFFFF_FFFF } else { 0xFF2D_2A26 },
            popup: if light { 0xFFFF_FFFF } else { 0xFF2A_2723 },
            line1: if light { 0x243A_2A1A } else { 0x1FFF_F0E0 },
            line2: if light { 0x3D3A_2A1A } else { 0x33FF_F0E0 },
            text1: if light { 0xFF1F_1A15 } else { 0xFFF3_EEE8 },
            text2: if light { 0xFF4A_4239 } else { 0xFFCF_C6BC },
            text3: if light { 0xFF6E_655B } else { 0xFFA3_9A90 },
        },
        _ => {
            // Tinted: Ink with a breath of the accent in each surface
            let b = ink(light);
            Base {
                ground: mix(b.ground, accent, 6),
                card: mix(b.card, accent, 6),
                row: mix(b.row, accent, 6),
                popup: mix(b.popup, accent, 6),
                ..b
            }
        }
    })
}

/// The card of a surfaces family before the accent is mixed in (Tinted starts from Ink's): the
/// colour the accent's strength is measured against.
pub fn plain_card(surfaces: &str, light: bool) -> u32 {
    match surfaces_base(surfaces, light, 0) {
        Some(b) if matches!(surfaces, "graphite" | "black" | "slate" | "warmgrey") => b.card,
        _ => ink(light).card,
    }
}

// ------------------------------------------------------------------ the options' colours

/// The choices that make colours, by the names they have in a copied theme. A name that means
/// nothing is Sprawl's own. A custom accent is `#rrggbb`.
#[derive(Clone, Copy, Debug)]
pub struct ColourPicks<'a> {
    pub accent: &'a str,
    pub strength: &'a str,
    pub surfaces: &'a str,
    pub contrast: &'a str,
    pub backdrop: &'a str,
    pub risks: &'a str,
    pub folders: &'a str,
}

impl Default for ColourPicks<'static> {
    /// Sprawl's own look.
    fn default() -> Self {
        ColourPicks { accent: "windows", strength: "aswindows", surfaces: "tinted", contrast: "normal", backdrop: "solid", risks: "standard", folders: "classic" }
    }
}

/// The colour of a custom accent, `#rrggbb`.
pub fn custom_accent(name: &str) -> Option<u32> {
    let h = name.strip_prefix('#')?;
    (h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u32::from_str_radix(h, 16).ok()).flatten()
}

/// The accent as it is given, with no strength.
fn plain_fill(accent: &str, light: bool, w: &Windows) -> u32 {
    match accent {
        "azure" => if light { 0xFF00_5FB8 } else { 0xFF60_CDFF },
        "iris" => if light { 0xFF4F_46E5 } else { 0xFFA5_B4FC },
        "violet" => if light { 0xFF7C_3AED } else { 0xFFC4_A5FF },
        "sunset" => if light { 0xFFC2_410C } else { 0xFFFF_B38A },
        other => match custom_accent(other) {
            Some(rgb) => 0xFF00_0000 | rgb,
            None => w.fill,
        },
    }
}

/// The accent's fill on the page: as given, or with Stronger's shade.
pub fn accent_fill(accent: &str, light: bool, strength: &str, card: u32, w: &Windows) -> u32 {
    let fill = plain_fill(accent, light, w);
    if strength != "stronger" {
        return fill;
    }
    // Stronger: Windows' own takes the most vivid shade of its palette that still stands out
    // from the card (3:1, as a control's edge must) with its text reading; a preset moves a step
    // more saturated and further from the card (lighter on the dark page, darker on the light)
    let windows = !matches!(accent, "azure" | "iris" | "violet" | "sunset") && custom_accent(accent).is_none();
    if windows {
        return stronger_shade(&w.shades, card).filter(|&c| chroma(c) >= chroma(fill)).unwrap_or(fill);
    }
    let (h, s, l) = hsl(fill);
    let l = if light { (l - 0.08).max(0.15) } else { (l + 0.08).min(0.85) };
    from_hsl(h, (s + 0.12).min(1.0), l, 0xFF)
}

/// The Ink look's own value of every colour a pick of this module may change (its table's
/// written values, `tokens.rs`'s `TOKENS`), dark or light.
pub fn ink_defaults(light: bool) -> HashMap<&'static str, u32> {
    let b = ink(light);
    let pick = |dark: u32, lit: u32| if light { lit } else { dark };
    HashMap::from([
        ("ground", b.ground),
        ("card", b.card),
        ("row", b.row),
        ("popup", b.popup),
        ("menu", b.popup),
        ("panel", b.popup),
        ("rowopen", pick(0xFF26_2B3B, 0xFFEE_F1FA)),
        ("line1", b.line1),
        ("line2", b.line2),
        ("edge", b.line2),
        ("text0", pick(0xFFFF_FFFF, 0xFF0B_0E16)),
        ("text1", b.text1),
        ("text2", b.text2),
        ("text3", b.text3),
        ("rest", b.text1),
        ("label", pick(0xFF9A_A3B8, 0xFF4A_536A)),
        ("faint", pick(0xFF70_7A90, 0xFF7F_889C)),
        ("folder", pick(0xFFFF_C83D, 0xFFC2_8B00)),
        ("warn", pick(0xFFF5_B342, 0xFFB8_780A)),
        ("good", pick(0xFF4C_C38A, 0xFF31_9163)),
        ("warnmark", 0xFFF5_B342),
        ("goodmark", 0xFF4C_C38A),
        ("warnwash", 0x14F5_B342),
        ("warnline", 0x55F5_B342),
        ("goodwash", 0x144C_C38A),
        ("goodline", 0x554C_C38A),
        ("warnquiet", pick(0xFFB9_A36A, 0xFF84_703E)),
        ("alert", pick(0xFFFF_7A45, 0xFFC2_3700)),
        ("alertmark", 0xFFFF_7A45),
        ("alertline", 0x55FF_7A45),
        ("alertquiet", pick(0xFFFF_9A70, 0xFFC2_3900)),
        ("fail", pick(0xFFFF_6B6B, 0xFFC2_0000)),
        ("riskgreen", 0xFF4C_C38A),
        ("riskamber", 0xFFF5_B342),
        ("riskorange", 0xFFFF_7A45),
        ("riskred", 0xFFE5_484D),
    ])
}

/// The colour-blind safe risks (Okabe and Ito: blue, orange, vermillion and reddish purple), each
/// moved until its text reads on the card at 4.5:1 and its mark at 3:1. They replace the greens,
/// ambers, oranges and reds of the cautions and the marks. The words never change; only colour.
fn safe_risks(t: &mut HashMap<&'static str, u32>, light: bool, card: u32) {
    // the row is a step lighter than the card on the dark page and the other way on the light:
    // each colour is moved against it too, so it reads on both
    let row = t["row"];
    let fit = |c: u32, least: f64| reach(reach(c, card, light, least), row, light, least);
    // the dark page starts from sky blue: the blue itself is too dark there to be moved far
    let blue = if light { 0xFF00_72B2 } else { 0xFF56_B4E9 };
    let (orange, vermillion, purple, failed) = (0xFFE6_9F00, 0xFFD5_5E00, 0xFFCC_79A7, 0xFFD5_3F00);
    let wash = |c: u32, a: u32| (c & 0x00FF_FFFF) | (a << 24);
    for (text, mark, line, tint, base) in [
        ("good", "goodmark", "goodline", Some("goodwash"), blue),
        ("warn", "warnmark", "warnline", Some("warnwash"), orange),
        ("alert", "alertmark", "alertline", None, vermillion),
    ] {
        let fill = fit(base, 3.0);
        t.insert(text, fit(base, 4.5));
        t.insert(mark, fill);
        t.insert(line, wash(fill, 0x55));
        if let Some(tint) = tint {
            t.insert(tint, wash(fill, 0x14));
        }
    }
    // the quieter ones: the caution a step towards the page's own text
    let text2 = t["text2"];
    for (quiet, from) in [("warnquiet", "warn"), ("alertquiet", "alert")] {
        let c = fit(mix(t[from], text2, 35), 4.5);
        t.insert(quiet, c);
    }
    t.insert("fail", fit(failed, 4.5));
    let (green, amber, orange_mark) = (t["goodmark"], t["warnmark"], t["alertmark"]);
    t.insert("riskgreen", green);
    t.insert("riskamber", amber);
    t.insert("riskorange", orange_mark);
    t.insert("riskred", fit(purple, 3.0));
}

/// The colours the picks make on a page, dark or light: the Ink look's values, then whatever the
/// picks change: the surfaces family, the contrast, the accent (and the selected row and accent
/// text built from it), the see-through ground, the safe risks and the folder icons.
pub fn colours(p: &ColourPicks, light: bool, w: &Windows) -> HashMap<&'static str, u32> {
    let mut t = ink_defaults(light);
    let fill = accent_fill(p.accent, light, p.strength, plain_card(p.surfaces, light), w);

    if let Some(b) = surfaces_base(p.surfaces, light, fill) {
        let entries = [
            ("ground", b.ground),
            ("card", b.card),
            ("row", b.row),
            ("popup", b.popup),
            // the floating panels sit on the popup's colour; an open row is a step above the row
            ("panel", b.popup),
            ("rowopen", mix(b.row, b.text1, 6)),
            ("line1", b.line1),
            ("line2", b.line2),
            ("edge", b.line2),
            // the brightest text, and the two between the written three
            ("text0", if light { mix(b.text1, 0xFF00_0000, 40) } else { 0xFFFF_FFFF }),
            ("text1", b.text1),
            ("text2", b.text2),
            ("text3", b.text3),
            ("rest", b.text1),
            ("label", mix(b.text2, b.text3, 50)),
            ("faint", mix(b.text3, b.ground, 25)),
        ];
        for (name, c) in entries {
            t.insert(name, c);
        }
    }

    if p.contrast == "strong" {
        for name in ["line1", "line2", "edge"] {
            let c = firmer(t[name], 1.8, 0x66);
            t.insert(name, c);
        }
        let text2 = mix(t["text2"], t["text1"], 40);
        let text3 = mix(t["text3"], text2, 50);
        let label = mix(t["label"], text2, 40);
        let faint = mix(t["faint"], text2, 50);
        t.insert("text2", text2);
        t.insert("text3", text3);
        t.insert("label", label);
        t.insert("faint", faint);
    }

    // The selected row is the accent mixed a quarter into the card; a glyph on the accent is
    // black or white, whichever reads; accent text on the page is the fill, moved until it reads.
    let card = t["card"];
    // Mica and Acrylic: the ground lets the desktop show a little (the cards stay opaque)
    if matches!(p.backdrop, "mica" | "acrylic") {
        let alpha = if light { 0xD9 } else { 0xCC };
        let ground = t["ground"] & 0x00FF_FFFF | alpha << 24;
        t.insert("ground", ground);
    }
    if p.risks == "safe" {
        safe_risks(&mut t, light, card);
    }
    t.insert("accent", fill);
    t.insert("onaccent", on_accent(fill));
    t.insert("accenttext", accent_text(fill, card, light));
    t.insert("selected", mix(card, fill, 26));
    // the focus ring is the accent at 32%
    t.insert("ring", fill & 0x00FF_FFFF | 0x5200_0000);
    // Menus, dropdown lists and tooltips take a little of the page: on a light page the card's
    // colour, and on either a touch of the accent, so each look's menus are its own instead of
    // plain white or grey. Dialogs and floating panels keep the popup's own colour: a tint over
    // a whole dialog reads as a different page.
    let menu = mix(if light { card } else { t["popup"] }, fill, if light { 7 } else { 6 });
    t.insert("menu", menu);

    match p.folders {
        "accent" => {
            let text = t["accenttext"];
            t.insert("folder", text);
        }
        "grey" => {
            let text = t["text3"];
            t.insert("folder", text);
        }
        _ => {}
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sprawls_own_look_is_ink_with_a_breath_of_windows_blue() {
        let t = colours(&ColourPicks::default(), false, &Windows::default());
        assert_eq!(t["accent"], 0xFF4C_C2FF, "Windows' blue as a dark page's fill");
        assert_eq!(t["card"], mix(0xFF19_1C26, 0xFF4C_C2FF, 6));
        assert_eq!(t["text1"], 0xFFEE_F1F8);
        let l = colours(&ColourPicks::default(), true, &Windows::of(None, true));
        assert_eq!(l["accent"], 0xFF00_67C0);
    }

    #[test]
    fn ink_is_the_written_values_untouched() {
        let picks = ColourPicks { surfaces: "ink", ..ColourPicks::default() };
        for light in [false, true] {
            let t = colours(&picks, light, &Windows::default());
            let d = ink_defaults(light);
            for name in ["ground", "card", "row", "popup", "rowopen", "line1", "line2", "text1", "text2", "text3", "label", "faint", "folder", "warn"] {
                assert_eq!(t[name], d[name], "{name} light={light}");
            }
        }
    }

    #[test]
    fn every_option_that_makes_a_colour_changes_one() {
        let base = ColourPicks { surfaces: "ink", ..ColourPicks::default() };
        let w = Windows::default();
        let was = colours(&base, false, &w);
        for (name, picks, key) in [
            ("accent", ColourPicks { accent: "iris", ..base }, "accent"),
            ("custom accent", ColourPicks { accent: "#12ab9f", ..base }, "accent"),
            ("strength", ColourPicks { strength: "stronger", ..base }, "accent"),
            ("surfaces", ColourPicks { surfaces: "slate", ..base }, "card"),
            ("contrast", ColourPicks { contrast: "strong", ..base }, "text3"),
            ("risks", ColourPicks { risks: "safe", ..base }, "riskred"),
            ("folders", ColourPicks { folders: "grey", ..base }, "folder"),
            ("backdrop", ColourPicks { backdrop: "mica", ..base }, "ground"),
        ] {
            let now = colours(&picks, false, &w);
            assert_ne!(now[key], was[key], "{name} changes {key}");
        }
        assert_eq!(colours(&ColourPicks { accent: "#12ab9f", ..base }, false, &w)["accent"], 0xFF12_AB9F);
    }

    #[test]
    fn a_word_that_names_nothing_is_sprawls_own() {
        let junk = ColourPicks { accent: "wobbly", strength: "x", surfaces: "x", contrast: "x", backdrop: "x", risks: "x", folders: "x" };
        let a = colours(&junk, false, &Windows::default());
        let b = colours(&ColourPicks::default(), false, &Windows::default());
        assert_eq!(a, b);
    }

    #[test]
    fn windows_accent_comes_from_the_palette_or_is_windows_blue() {
        let p = [[1, 2, 3], [4, 5, 6], [7, 8, 9], [10, 11, 12], [13, 14, 15], [16, 17, 18], [19, 20, 21]];
        assert_eq!(Windows::of(Some(p), false).fill, 0xFF04_0506);
        assert_eq!(Windows::of(Some(p), true).fill, 0xFF0D_0E0F);
        assert_eq!(Windows::of(None, false).fill, 0xFF4C_C2FF);
    }
}
