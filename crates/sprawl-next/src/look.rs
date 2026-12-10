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
}

/// The Ink surfaces the palette has no field for.
pub fn ink(dark: bool) -> Ink {
    if dark {
        let card = rgb(0x191C26);
        Ink { ground: rgb(0x11131A), card, row: rgb(0x212533), stripe: mix(card, rgb(0xFFFFFF), 0.022), edge: mix(card, rgb(0xA0B4FF), 0.22), text0: rgb(0xFFFFFF), wash: mix(card, rgb(0x93C5C9), 0.15), link: rgb(0x8FB4FF), contrast_link: None }
    } else {
        let card = rgb(0xF6F7FC);
        Ink { ground: rgb(0xE9ECF4), card, row: rgb(0xFFFFFF), stripe: mix(card, rgb(0x1B2A60), 0.025), edge: mix(card, rgb(0x1B2A60), 0.26), text0: rgb(0x0B0E16), wash: mix(card, rgb(0x2C7C84), 0.13), link: rgb(0x0040C2), contrast_link: None }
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
