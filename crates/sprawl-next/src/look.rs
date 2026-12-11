//! Sprawl's Ink surfaces as a toolkit palette, dark and light.
//!
//! The values are the Ink look's own (`crates/sprawl/src/tokens.rs`, `ink` and `TOKENS`) and the
//! accent the port's mockup draws with. The toolkit's palette has one colour per role and no
//! translucent ones, so Ink's see-through lines and washes are mixed here over the surface they
//! lie on. What the toolkit's tokens cannot say yet (the soft finish's lit top edges, the
//! shadows' own colour, the corner sizes) is left to the toolkit's defaults until the port's
//! look step (plan Part 2 step 4).

use mdshared_ui::gfx::{mix, rgb, Rgb};
use mdshared_ui::theme::{Palette, DARK, LIGHT};
use mdshared_ui::tokens;
use sprawl_shell::theme_colours::{self, Windows};
use sprawl_shell::theme_options::Picks;

/// The window's own ground, a card on it, and a row or field inside a card.
#[derive(Clone, Copy)]
pub struct Ink {
    pub ground: Rgb,
    pub card: Rgb,
    pub row: Rgb,
    /// Every other row of a table, mixed over the card.
    pub stripe: Rgb,
    /// The firmer edge (`line2`), mixed over the card.
    pub edge: Rgb,
    /// The brightest text: a table row's name.
    pub text0: Rgb,
    /// A lit filter chip's wash: the accent, faintly, over the card.
    pub wash: Rgb,
    /// A link, and an icon that acts as one ("scan this again").
    pub link: Rgb,
    pub contrast_link: Option<Rgb>,
    /// An open row (a step above a row).
    pub rowopen: Rgb,
    /// Good, an orange warning and a failure, as text and marks on the card.
    pub good: Rgb,
    pub alert: Rgb,
    pub fail: Rgb,
    /// The marks of the four risks, safest first (they change with Risk colours).
    pub risks: [Rgb; 4],
    /// The accent as text on the card: the fill, moved until it reads (a fill may not).
    pub accent_text: Rgb,
}

/// The Ink surfaces the palette has no field for.
pub fn ink(dark: bool) -> Ink {
    if dark {
        let card = rgb(0x191C26);
        Ink { ground: rgb(0x11131A), card, row: rgb(0x212533), stripe: mix(card, rgb(0xFFFFFF), 0.022), edge: mix(card, rgb(0xA0B4FF), 0.22), text0: rgb(0xFFFFFF), wash: mix(card, rgb(0x93C5C9), 0.15), link: rgb(0x8FB4FF), contrast_link: None, rowopen: rgb(0x262B3B), good: rgb(0x4CC38A), alert: rgb(0xFF7A45), fail: rgb(0xFF6B6B), risks: [rgb(0x4CC38A), rgb(0xF5B342), rgb(0xFF7A45), rgb(0xE5484D)], accent_text: rgb(0x93C5C9) }
    } else {
        let card = rgb(0xF6F7FC);
        Ink { ground: rgb(0xE9ECF4), card, row: rgb(0xFFFFFF), stripe: mix(card, rgb(0x1B2A60), 0.025), edge: mix(card, rgb(0x1B2A60), 0.26), text0: rgb(0x0B0E16), wash: mix(card, rgb(0x2C7C84), 0.13), link: rgb(0x0040C2), contrast_link: None, rowopen: rgb(0xEEF1FA), good: rgb(0x2B8A5C), alert: rgb(0xC23700), fail: rgb(0xC20000), risks: [rgb(0x4CC38A), rgb(0xF5B342), rgb(0xFF7A45), rgb(0xE5484D)], accent_text: rgb(0x2C7C84) }
    }
}

pub fn page_colors(dark: bool, high_contrast: bool) -> (Palette, Ink) {
    if high_contrast {
        contrast_colors(dark, mdshared_ui::platform::system_contrast_colors().as_ref())
    } else {
        (palette(dark, false), ink(dark))
    }
}

/// The toolkit palette omits the system hyperlink color, so keep that color beside it.
pub(crate) fn contrast_colors(dark: bool, colors: Option<&tokens::SystemColors>) -> (Palette, Ink) {
    let pal = tokens::Tokens::high_contrast_with(colors, dark).palette;
    let mut ink = ink(dark);
    ink.contrast_link = colors.map(|c| c.hot_light)
        .filter(|&link| mdshared_ui::cover::contrast(pal.popup, link) >= 4.5);
    (pal, ink)
}

/// How many file types get their own colour; the rest are grey, as the WinUI front end's
/// `paint::COUNT` has it.
pub const COLOUR_COUNT: usize = 20;

/// The colour for the `i`th biggest file type: the Classic palette of the WinUI front end's
/// `paint.rs`, which the map's step of the port brings over whole (its four other palettes and
/// the setting that picks between them are the map's to keep). Everything past the last one,
/// and a type with no colour of its own, is the grey the WinUI front end draws.
pub fn ext_colour(i: usize) -> Rgb {
    const CLASSIC: [Rgb; COLOUR_COUNT] = [
        rgb(0xEB7D14), rgb(0x2DAF41), rgb(0xC3CD19), rgb(0xCD2D96), rgb(0x1991EB),
        rgb(0x9641D7), rgb(0x7D73F5), rgb(0xE12DCD), rgb(0xEB1923), rgb(0x87A52D),
        rgb(0x19CDAF), rgb(0xA05F23), rgb(0x3C46E1), rgb(0xF5B92D), rgb(0x238282),
        rgb(0xCD699B), rgb(0x69CDF5), rgb(0xAFAF41), rgb(0xF55F5F), rgb(0x5F9141),
    ];
    const GREY: Rgb = rgb(0x696970);
    CLASSIC.get(i).copied().unwrap_or(GREY)
}

/// [`ext_colour`] for a type the scan gave no colour (past the first [`COLOUR_COUNT`]).
pub fn ext_grey() -> Rgb {
    rgb(0x696970)
}

/// The palette every toolkit drawing takes: Ink's surfaces and texts, the mockup's accent made
/// legible by the toolkit ([`tokens::accented`]). Under a Windows contrast theme the system's
/// own colours are used instead, as the toolkit does for every application.
pub fn palette(dark: bool, high_contrast: bool) -> Palette {
    if high_contrast {
        return tokens::Tokens::from_system(false).palette;
    }
    let i = ink(dark);
    let base = if dark {
        Palette {
            page: i.ground,
            title: i.ground,
            bar: i.card,
            pane: i.card,
            text: rgb(0xEEF1F8),
            muted: rgb(0xB9C2D6),
            faint: rgb(0x8791A8),
            hover: mix(i.card, rgb(0xFFFFFF), 0.08),
            press: mix(i.card, rgb(0xFFFFFF), 0.16),
            line: mix(i.card, rgb(0xA0B4FF), 0.12),
            field: i.ground,
            popup: rgb(0x1E2230),
            popup_line: mix(rgb(0x1E2230), rgb(0xA0B4FF), 0.22),
            thumb: rgb(0x8791A8),
            warn: rgb(0xF5B342),
            warn_bg: mix(i.card, rgb(0xF5B342), 0.08),
            ..DARK
        }
    } else {
        Palette {
            page: i.ground,
            title: i.ground,
            bar: i.card,
            pane: i.card,
            text: rgb(0x141824),
            muted: rgb(0x3A4258),
            faint: rgb(0x5B647A),
            hover: mix(i.card, rgb(0x1B2A60), 0.07),
            press: mix(i.card, rgb(0x1B2A60), 0.14),
            line: mix(i.card, rgb(0x1B2A60), 0.14),
            field: i.row,
            popup: rgb(0xFFFFFF),
            popup_line: mix(rgb(0xFFFFFF), rgb(0x1B2A60), 0.26),
            thumb: rgb(0x5B647A),
            warn: rgb(0xB8780A),
            warn_bg: mix(i.card, rgb(0xF5B342), 0.08),
            ..LIGHT
        }
    };
    let mut pal = tokens::accented(&base, if dark { rgb(0x93C5C9) } else { rgb(0x2C7C84) });
    // the selected row is the mockup's own blue, not a tint of the accent
    pal.on = if dark { rgb(0x1B3A5C) } else { rgb(0xC4DDF5) };
    pal
}

type Palette7 = Option<[[u8; 3]; 7]>;

thread_local! {
    /// Windows' accent palette as last read: the registry is not asked at every frame.
    static WINDOWS_PALETTE: std::cell::RefCell<Option<Palette7>> = const { std::cell::RefCell::new(None) };
    /// A test's stand-in for the registry's palette: a test never reads the machine's.
    #[cfg(test)]
    static FAKE_SYSTEM_PALETTE: std::cell::Cell<Palette7> = const { std::cell::Cell::new(None) };
}

/// What the system gives now (the registry's palette; in a test, the stand-in).
fn read_system_palette() -> Palette7 {
    #[cfg(test)]
    {
        FAKE_SYSTEM_PALETTE.with(|f| f.get())
    }
    #[cfg(not(test))]
    {
        theme_colours::read_palette()
    }
}

/// Windows' accent palette (Settings > Personalisation > Colours), lightest first, or None where
/// there is none: read once and kept until [`refresh_windows_palette`] (the window calls it when
/// Windows says its colours or theme changed, or the window is entered again).
pub fn windows_palette() -> Palette7 {
    WINDOWS_PALETTE.with(|c| *c.borrow_mut().get_or_insert_with(read_system_palette))
}

/// Reads the system's palette again; whether it differs from the one kept.
pub fn refresh_windows_palette() -> bool {
    let now = read_system_palette();
    WINDOWS_PALETTE.with(|c| c.borrow_mut().replace(now) != Some(now))
}

/// The page's palette and Ink for `picks` in the dark or the light page, drawn from the colours
/// the options make (`sprawl_shell::theme_colours`, the same the WinUI front end writes into its
/// tokens). Under a Windows contrast theme the system's own colours are used, as for everything.
pub fn colors_in(picks: &Picks, dark: bool, high_contrast: bool) -> (Palette, Ink) {
    colors_with(picks, dark, high_contrast, windows_palette())
}

/// [`colors_in`] with the Windows accent palette given.
pub fn colors_with(picks: &Picks, dark: bool, high_contrast: bool, windows: Option<[[u8; 3]; 7]>) -> (Palette, Ink) {
    if high_contrast {
        return page_colors(dark, true);
    }
    let light = !dark;
    let t = theme_colours::colours(&picks.colour_picks(), light, &Windows::of(windows, light));
    let c = |name: &str| rgb(t[name] & 0x00FF_FFFF);
    let alpha = |name: &str| (t[name] >> 24) as f32 / 255.0;
    let (card, ground) = (c("card"), c("ground"));
    // the hairlines are the page's lines, faintly, over what they lie on
    let over = |under: Rgb, name: &str| mix(under, c(name), alpha(name));
    let line_wash = if dark { rgb(0xFFFFFF) } else { c("line1") };
    // fills are the accent as 1.0.16 draws them, with black or white on them; the accent as text
    // is its own colour (`accenttext`), in Ink
    let fill = t["accent"];
    let accent = rgb(fill & 0x00FF_FFFF);
    let base = if dark { DARK } else { LIGHT };
    let warn = c("warn");
    let mut pal = Palette {
        page: ground,
        title: ground,
        bar: card,
        pane: card,
        text: c("text1"),
        muted: c("text2"),
        faint: c("text3"),
        hover: mix(card, line_wash, if dark { 0.08 } else { 0.07 }),
        press: mix(card, line_wash, if dark { 0.16 } else { 0.14 }),
        line: over(card, "line1"),
        field: if dark { ground } else { c("row") },
        popup: c("popup"),
        popup_line: over(c("popup"), "line2"),
        folder: c("folder"),
        thumb: c("text3"),
        warn,
        warn_bg: mix(card, warn, 0.08),
        accent,
        on_accent: rgb(theme_colours::on_accent(fill) & 0x00FF_FFFF),
        on: c("selected"),
        ..base
    };
    // the toolkit's own choice of the text selection, from the accent
    pal.selection = tokens::accented(&Palette { accent: base.accent, ..pal }, accent).selection;
    let ink = Ink {
        ground,
        card,
        row: c("row"),
        stripe: mix(card, line_wash, if dark { 0.022 } else { 0.025 }),
        edge: over(card, "line2"),
        text0: c("text0"),
        wash: mix(card, c("accent"), if dark { 0.15 } else { 0.13 }),
        link: if dark { rgb(0x8FB4FF) } else { rgb(0x0040C2) },
        contrast_link: None,
        rowopen: c("rowopen"),
        good: c("good"),
        alert: c("alert"),
        fail: c("fail"),
        risks: [c("riskgreen"), c("riskamber"), c("riskorange"), c("riskred")],
        accent_text: c("accenttext"),
    };
    (pal, ink)
}

#[cfg(test)]
mod picks_tests {
    use super::*;

    fn colors(kv: &str, dark: bool) -> (Palette, Ink) {
        let (picks, _) = sprawl_shell::theme_options::parse_line(kv).unwrap_or_default_picks();
        colors_with(&picks, dark, false, None)
    }

    trait OrDefault {
        fn unwrap_or_default_picks(self) -> (Picks, Option<usize>);
    }

    impl OrDefault for Option<(Picks, Option<usize>)> {
        fn unwrap_or_default_picks(self) -> (Picks, Option<usize>) {
            self.unwrap_or_else(|| (Picks::default(), None))
        }
    }

    /// Sprawl's own look is Ink with a breath of Windows' blue: the accent is Windows' (here its
    /// own blue, no palette) and the surfaces are Ink's, mixed a little towards it.
    #[test]
    fn sprawls_own_look_draws_from_the_shared_colours() {
        let own = Picks::default();
        for dark in [true, false] {
            let (pal, ink) = colors_with(&own, dark, false, None);
            let t = theme_colours::colours(&own.colour_picks(), !dark, &Windows::of(None, !dark));
            assert_eq!(pal.page, rgb(t["ground"] & 0xFFFFFF), "dark={dark}");
            assert_eq!(ink.card, rgb(t["card"] & 0xFFFFFF));
            assert_eq!(pal.on, rgb(t["selected"] & 0xFFFFFF), "the selected row is the accent a quarter into the card");
            assert_eq!(pal.dark, dark);
        }
        let (dark, _) = colors_with(&own, true, false, None);
        assert_eq!(dark.accent, rgb(0x4CC2FF), "Windows' own blue on a dark page");
    }

    #[test]
    fn each_colour_option_changes_what_is_drawn() {
        let (own, own_ink) = colors("", true);
        for (kv, what) in [
            ("surfaces=black", "page"),
            ("surfaces=slate", "card"),
            ("accent=iris", "accent"),
            ("accent=#12ab9f", "accent"),
            ("strength=stronger;accent=iris", "accent"),
            ("contrast=strong", "faint"),
            ("risks=safe", "risk"),
            ("folders=grey", "folder"),
        ] {
            let (pal, ink) = colors(kv, true);
            let changed = match what {
                "page" => pal.page != own.page,
                "card" => ink.card != own_ink.card,
                "accent" => pal.accent != own.accent,
                "faint" => pal.faint != own.faint,
                "risk" => ink.risks != own_ink.risks,
                _ => pal.folder != own.folder,
            };
            assert!(changed, "{kv} changes the {what}");
        }
        assert_eq!(colors("accent=#12ab9f", true).0.accent, rgb(0x12AB9F));
        assert_eq!(colors("accent=#12ab9f", true).0.on_accent, rgb(0x000000), "black on a light accent");
    }

    #[test]
    fn the_windows_accent_is_the_one_the_palette_gives() {
        let own = Picks::default();
        let mine = [[1, 2, 3], [0xA0, 0xC0, 0xFF], [7, 8, 9], [10, 11, 12], [0x10, 0x30, 0x70], [16, 17, 18], [19, 20, 21]];
        assert_eq!(colors_with(&own, true, false, Some(mine)).0.accent, rgb(0xA0C0FF), "Light2 on a dark page");
        assert_eq!(colors_with(&own, false, false, Some(mine)).0.accent, rgb(0x103070), "Dark1 on a light page");
    }

    /// A light accent on a light page is drawn as 1.0.16 draws it: the fill as picked with black on
    /// it, and only text in the accent moved until it reads.
    #[test]
    fn an_accent_fill_is_the_colour_picked_and_only_its_text_is_moved() {
        let (pal, ink) = colors("accent=#12ab9f", false);
        assert_eq!((pal.accent, pal.on_accent), (rgb(0x12AB9F), rgb(0x000000)));
        assert_ne!(ink.accent_text, rgb(0x12AB9F), "as text on a light card it is darker, to read");
        assert!(mdshared_ui::cover::contrast(ink.accent_text, ink.card) >= 4.5);
    }

    #[test]
    fn the_windows_palette_is_read_once_and_again_when_windows_says_it_changed() {
        let blue = [[0, 0, 0], [0xA0, 0xC0, 0xFF], [0; 3], [0; 3], [0x10, 0x30, 0x70], [0; 3], [0; 3]];
        let green = [[0, 0, 0], [0xA0, 0xFF, 0xC0], [0; 3], [0; 3], [0x10, 0x70, 0x30], [0; 3], [0; 3]];
        FAKE_SYSTEM_PALETTE.with(|f| f.set(Some(blue)));
        refresh_windows_palette();
        let own = Picks::default();
        assert_eq!(colors_in(&own, true, false).0.accent, rgb(0xA0C0FF));
        // Windows changes its accent: nothing is read until it is said
        FAKE_SYSTEM_PALETTE.with(|f| f.set(Some(green)));
        assert_eq!(colors_in(&own, true, false).0.accent, rgb(0xA0C0FF), "kept, not read at every frame");
        assert!(refresh_windows_palette(), "the refresh sees the change");
        assert_eq!(colors_in(&own, true, false).0.accent, rgb(0xA0FFC0));
        assert!(!refresh_windows_palette(), "and no change the next time");
        FAKE_SYSTEM_PALETTE.with(|f| f.set(None));
        refresh_windows_palette();
    }

    #[test]
    fn a_contrast_theme_keeps_the_systems_colours_whatever_is_picked() {
        let mut picks = Picks::default();
        picks.set("surfaces", "black");
        let (hc, _) = colors_with(&picks, true, true, None);
        assert_eq!(hc, page_colors(true, true).0);
    }
}
