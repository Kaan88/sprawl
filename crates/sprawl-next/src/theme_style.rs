//! Resolve saved Theme picks into the toolkit's drawing styles.

use std::cell::Cell;

use mdshared_app::backdrop::Backdrop;
use mdshared_ui::anim::{Animator, Id};
use mdshared_ui::check::{TickShape, TickStyle, TickWell};
use mdshared_ui::controls::{ChoiceLook, surface::{Depth, Finish, MotionStyle, PressStyle, State, Surface}};
use mdshared_ui::gfx::{Along, Face, Painter, Rect, Rgb, mix, rgb};
use mdshared_ui::segments::{TabShape, TabStyle};
use mdshared_ui::theme::Palette;
use sprawl_shell::theme_options::Picks;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Corners {
    #[default]
    Default,
    FourEight,
    EightFourteen,
    Pills,
    Square,
}

impl Corners {
    fn bar(self, original: f32) -> f32 {
        match self {
            Self::Default => original,
            Self::FourEight => 2.0,
            Self::EightFourteen => 4.0,
            Self::Pills => 3.0,
            Self::Square => 0.0,
        }
    }

    fn control(self) -> Option<f32> {
        match self {
            Self::Default => None,
            Self::FourEight => Some(4.0),
            Self::EightFourteen => Some(8.0),
            Self::Pills => Some(12.0),
            Self::Square => Some(0.0),
        }
    }

    fn card(self, original: f32) -> f32 {
        match self {
            Self::Default => original,
            Self::FourEight => 8.0,
            Self::EightFourteen => 14.0,
            Self::Pills => 16.0,
            Self::Square => 0.0,
        }
    }

    fn tick(self) -> f32 {
        match self {
            Self::FourEight => 4.0,
            Self::Default => 5.0,
            Self::EightFourteen => 6.0,
            Self::Pills => 7.0,
            Self::Square => 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Chips {
    #[default]
    Rectangles,
    Pills,
    SoftPills,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Controls {
    #[default]
    Outlined,
    SoftFilled,
    Stock,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Bars {
    #[default]
    Solid,
    Gradient,
    Thin,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Selection {
    #[default]
    Fill,
    Bar,
    Both,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SmallText {
    #[default]
    Grey,
    Plain,
    LeadWords,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Style {
    pub backdrop: Backdrop,
    corners: Corners,
    chips: Chips,
    tabs: TabShape,
    controls: Controls,
    round_ticks: bool,
    bars: Bars,
    selection: Selection,
    press: PressStyle,
    pub motion: MotionStyle,
    finish: Finish,
    small_text: SmallText,
    pub text_scale: f32,
    row_base: f32,
    high_contrast: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            backdrop: Backdrop::Off,
            corners: Corners::Default,
            chips: Chips::Rectangles,
            tabs: TabShape::Underline,
            controls: Controls::Outlined,
            round_ticks: false,
            bars: Bars::Solid,
            selection: Selection::Fill,
            press: PressStyle::None,
            motion: MotionStyle::Subtle,
            finish: Finish::Flat,
            small_text: SmallText::Grey,
            text_scale: 1.0,
            row_base: 24.0,
            high_contrast: false,
        }
    }
}

thread_local! {
    static DRAW_STYLE: Cell<Style> = Cell::new(Style::default());
}

/// Sprawl's painting helpers share the style of the window or Settings draft being drawn.
/// Keeping it scoped also lets offscreen windows and tests draw different themes on one thread.
pub(crate) struct DrawingStyle(Style);

impl Drop for DrawingStyle {
    fn drop(&mut self) {
        DRAW_STYLE.set(self.0);
    }
}

impl Style {
    pub fn from_picks(picks: &Picks, high_contrast: bool, reduced_motion: bool) -> Self {
        use MotionStyle::{Lively, None, Subtle};
        let backdrop = match picks.name("backdrop") {
            "mica" => Backdrop::Mica,
            "acrylic" => Backdrop::Acrylic,
            _ => Backdrop::Off,
        };
        Self {
            backdrop: mdshared_ui::tokens::allowed_backdrop(backdrop, high_contrast),
            corners: match picks.name("corners") {
                "four8" => Corners::FourEight,
                "eight14" => Corners::EightFourteen,
                "pills" => Corners::Pills,
                "square" => Corners::Square,
                _ => Corners::Default,
            },
            chips: match picks.name("chips") {
                "pills" => Chips::Pills,
                "soft" => Chips::SoftPills,
                _ => Chips::Rectangles,
            },
            tabs: if picks.name("tabs") == "pills" { TabShape::Pills } else { TabShape::Underline },
            controls: match picks.name("controls") {
                "soft" => Controls::SoftFilled,
                "stock" => Controls::Stock,
                _ => Controls::Outlined,
            },
            round_ticks: picks.name("ticks") == "round",
            bars: match picks.name("bars") {
                "gradient" => Bars::Gradient,
                "thin" => Bars::Thin,
                _ => Bars::Solid,
            },
            selection: if high_contrast {
                Selection::Fill
            } else {
                match picks.name("selection") {
                    "bar" => Selection::Bar,
                    "both" => Selection::Both,
                    _ => Selection::Fill,
                }
            },
            press: match picks.name("press") {
                "pressin" => PressStyle::PressIn,
                "fade" => PressStyle::ClearFade,
                "faint" => PressStyle::Faint,
                // Keep the port's current pointer feedback for the owner's default.
                _ => PressStyle::None,
            },
            motion: if reduced_motion || picks.name("motion") == "none" {
                None
            } else if picks.name("motion") == "lively" {
                Lively
            } else {
                Subtle
            },
            finish: if !high_contrast && picks.name("finish") == "soft" { Finish::SoftDepth } else { Finish::Flat },
            small_text: match picks.name("smalltext") {
                "plain" => SmallText::Plain,
                "leadwords" => SmallText::LeadWords,
                _ => SmallText::Grey,
            },
            text_scale: match picks.name("text") {
                "110" => 1.10,
                "125" => 1.25,
                _ => 1.0,
            },
            row_base: match picks.name("density") {
                "comfortable" => 28.0,
                "roomy" => 32.0,
                _ => 24.0,
            },
            high_contrast,
        }
    }

    pub fn scope(self) -> DrawingStyle {
        DrawingStyle(DRAW_STYLE.replace(self))
    }

    pub fn current() -> Self {
        DRAW_STYLE.get()
    }

    pub fn control_radius(self, original: f32) -> f32 {
        self.corners.control().unwrap_or(original)
    }

    pub fn card_radius(self, original: f32) -> f32 {
        self.corners.card(original)
    }

    pub fn note_size(self) -> f32 {
        match self.small_text {
            SmallText::Grey => 12.0,
            SmallText::Plain | SmallText::LeadWords => 13.0,
        }
    }

    pub fn row_height(self, original: f32) -> f32 {
        // Search's existing compact rows are taller than the other tables.
        let base = self.row_base + (original - 24.0);
        (base * self.text_scale).ceil()
    }

    pub fn tab_style(self) -> TabStyle {
        if self.tabs == TabShape::Underline && self.corners == Corners::Default
            && self.press == PressStyle::None && self.finish == Finish::Flat && self.motion == MotionStyle::Subtle
        {
            return TabStyle::default();
        }
        TabStyle {
            shape: self.tabs,
            radius: self.corners.control(),
            press: self.styled_press(),
            motion: self.motion,
            finish: self.finish,
            high_contrast: self.high_contrast,
        }
    }

    fn styled_press(self) -> PressStyle {
        if self.high_contrast {
            PressStyle::None
        } else if self.press == PressStyle::None {
            PressStyle::LiftAndSink
        } else {
            self.press
        }
    }

    fn pose(self, hovered: bool, pressed: bool, primary: bool, anim: Option<(&mut Animator, Id)>) -> Option<mdshared_ui::controls::surface::Pose> {
        if self.high_contrast || (self.press == PressStyle::None && self.motion == MotionStyle::Subtle) {
            return None;
        }
        let state = if pressed { State::Pressed } else if hovered { State::Hovered } else { State::Rest };
        let press = self.styled_press();
        Some(match anim {
            Some((anim, id)) => press.animate(anim, id, state, self.motion, primary),
            None => press.pose(state, self.motion, primary),
        })
    }

    pub fn field(self) -> mdshared_ui::controls::field::FrameStyle {
        use mdshared_ui::controls::field::FrameStyle;
        match self.controls {
            Controls::SoftFilled => FrameStyle::SoftFilled(self.control_radius(6.0)),
            // Native WinUI templates need a WinUI field. Use the toolkit's standard field.
            Controls::Stock => FrameStyle::Toolkit,
            Controls::Outlined => match self.corners.control() {
                Some(radius) => FrameStyle::Outlined(radius),
                None => FrameStyle::Toolkit,
            },
        }
    }

    pub fn form(self, mut base: mdshared_ui::settings::Style, pal: &Palette) -> mdshared_ui::settings::Style {
        base.radius = self.card_radius(base.radius);
        if self.finish == Finish::SoftDepth {
            base.soft_shadow = Some(1.0);
        }
        if self.controls == Controls::SoftFilled && !self.high_contrast {
            let fill = mix(pal.pane, pal.text, 0.07);
            base.dropdown_colours = Some((fill, fill));
        }
        if self.controls == Controls::Stock && !self.high_contrast {
            let native = if pal.dark { mdshared_ui::theme::DARK } else { mdshared_ui::theme::LIGHT };
            base.dropdown_colours = Some((native.field, native.line));
        }
        base
    }

    pub fn popup(self, mut look: mdshared_ui::menu::Look) -> mdshared_ui::menu::Look {
        look.radius = self.control_radius(look.radius);
        look.hover_radius = self.control_radius(look.hover_radius);
        look.text *= self.text_scale;
        look.row = (look.row * self.text_scale).ceil();
        if self.finish == Finish::SoftDepth {
            look.soft_shadow = true;
            look.shadow_strength = 1.0;
        }
        look
    }

    pub fn field_palette(self, pal: Palette) -> Palette {
        if self.controls != Controls::Stock || self.high_contrast { return pal; }
        let standard = if pal.dark { mdshared_ui::theme::DARK } else { mdshared_ui::theme::LIGHT };
        Palette { field: standard.field, line: standard.line, hover: standard.hover, ..pal }
    }

    pub fn menu_travel(self, anim: Option<&mut Animator>, name: &'static str, open: bool) -> (f32, f32) {
        let Some(anim) = anim else { return (1.0, 1.0) };
        let id = Id::new(name);
        if !open || self.motion != MotionStyle::Lively {
            anim.forget(id.with("travel"));
            anim.forget(id.with("opacity"));
            return (1.0, 1.0);
        }
        (anim.value_from(id.with("travel"), 0.0, 1.0, self.motion.transition()),
         anim.value_from(id.with("opacity"), 0.0, 1.0, self.motion.fade()))
    }

    pub fn filled_switches(self) -> bool {
        self.controls == Controls::SoftFilled && !self.high_contrast
    }

    pub fn draw_switch(self, p: &mut Painter, pal: &Palette, r: Rect, on: bool, look: mdshared_ui::toggle::Look, anim: Option<(&mut Animator, Id)>) {
        use mdshared_ui::toggle::{Toggle, ToggleStyle, draw_toggle_styled};
        draw_toggle_styled(p, pal, r, &Toggle::new(on), look, ToggleStyle {
            filled: self.filled_switches(), finish: self.finish, motion: self.motion,
            press: self.styled_press(), high_contrast: self.high_contrast,
        }, anim);
    }

    fn tick(self, pressed: bool) -> TickStyle {
        let shape = if self.round_ticks {
            TickShape::Round
        } else if self.corners == Corners::Default && self.controls != Controls::SoftFilled
            && self.press == PressStyle::None && self.finish == Finish::Flat && self.motion == MotionStyle::Subtle
        {
            TickShape::Toolkit
        } else {
            TickShape::Square(self.corners.tick())
        };
        TickStyle {
            shape,
            well: if self.controls == Controls::SoftFilled { TickWell::SoftFilled } else { TickWell::Outlined },
            finish: self.finish,
            motion: self.motion,
            press: self.styled_press(),
            pressed,
            high_contrast: self.high_contrast,
        }
    }

    pub fn table_row(self, p: &mut Painter, pal: &Palette, r: Rect, state: mdshared_ui::table::RowState) {
        use mdshared_ui::table::{Selection as ToolkitSelection, draw_row_fill, draw_row_fill_rounded};
        if self.high_contrast || state.high_contrast || self.selection == Selection::Fill {
            draw_row_fill_rounded(p, pal, r, state, ToolkitSelection::Marked, self.control_radius(0.0));
        } else if state.selected {
            if self.selection_fill() { p.rbox(r, self.control_radius(0.0), pal.on); }
            self.selection_bar(p, pal, r, true);
        } else {
            draw_row_fill(p, pal, r, state, ToolkitSelection::Marked);
        }
    }

    pub fn selection_fill(self) -> bool {
        self.selection != Selection::Bar
    }

    pub fn selection_bar(self, p: &mut Painter, pal: &Palette, row: Rect, selected: bool) {
        if selected && self.selection != Selection::Fill {
            p.rbox(Rect::new(row.x + 1.0, row.y + 4.0, 3.0, (row.h - 8.0).max(0.0)), 1.5, pal.accent);
        }
    }

    pub fn progress(self, p: &mut Painter, pal: &Palette, r: Rect, fraction: f32, mut look: mdshared_ui::slider::ProgressLook, alpha: f32) {
        use mdshared_ui::slider::draw_progress_with;
        let radius = self.corners.bar(look.radius.unwrap_or(3.0));
        if self.corners != Corners::Default {
            look.radius = Some(radius);
        }
        if self.high_contrast || self.bars == Bars::Solid {
            draw_progress_with(p, pal, r, fraction, look);
            if self.finish == Finish::SoftDepth && fraction > 0.0 {
                let h = look.height.unwrap_or(r.h).min(r.h);
                let fill = Rect::new(r.x, r.cy() - h * 0.5, r.w * fraction.min(1.0), h);
                mdshared_ui::controls::surface::top_light(p, fill, radius, rgb(0xFFFFFF), 0.25);
            }
            return;
        }
        let bar = if self.bars == Bars::Thin && r.h > 4.0 {
            Rect::new(r.x, r.bottom() - 4.0, r.w, 4.0)
        } else {
            r
        };
        let fill = Rect::new(bar.x, bar.y, (bar.w * fraction.clamp(0.0, 1.0)).round(), bar.h);
        p.rbox(bar, radius, look.track.unwrap_or(pal.line));
        let accent = pal.accent;
        if self.bars == Bars::Gradient {
            p.gradient(fill, radius, accent, mix(accent, rgb(0xFFFFFF), 0.35), Along::X, alpha);
        } else {
            p.rbox_a(fill, radius, accent, alpha);
        }
        if self.finish == Finish::SoftDepth && fill.w > 0.0 {
            mdshared_ui::controls::surface::top_light(p, fill, radius, rgb(0xFFFFFF), 0.25);
        }
    }

    pub fn preview_progress(self, p: &mut Painter, pal: &Palette, bar: Rect) {
        if self.bars == Bars::Solid && self.corners == Corners::Default && self.finish == Finish::Flat {
            p.rbox(bar, 3.0, pal.line);
            p.rbox_a(Rect::new(bar.x, bar.y, (bar.w * 0.62).round(), bar.h), 3.0, pal.accent, 0.45);
        } else {
            let mut look = mdshared_ui::slider::ProgressLook::default();
            look.track = Some(pal.line);
            look.fill = Some(mix(pal.line, pal.accent, 0.45));
            look.min_fill = Some(0.0);
            self.progress(p, pal, bar, 0.62, look, 0.45);
        }
    }
}

pub(crate) mod button {
    pub use mdshared_ui::controls::button::*;

    use super::*;

    pub fn draw(p: &mut Painter, pal: &Palette, r: Rect, label: &str, kind: Kind, look: Look) {
        draw_live(p, pal, r, label, kind, look, None);
    }

    fn label_face(kind: Kind) -> Face {
        match kind {
            Kind::Primary | Kind::Destructive => Face::Semibold,
            _ => Face::Ui,
        }
    }

    pub fn width(p: &mut Painter, label: &str, kind: Kind) -> f32 {
        (p.theme_measure(label_face(kind), TEXT, label) + 2.0 * PAD).round()
    }

    pub fn draw_live(p: &mut Painter, pal: &Palette, r: Rect, label: &str, kind: Kind, look: Look, anim: Option<(&mut Animator, Id)>) {
        let style = Style::current();
        let feedback = style.pose(look.hovered, look.pressed, kind == Kind::Primary, anim);
        let appearance = SurfaceStyle { radius: style.corners.control(), finish: style.finish, feedback };
        if style.text_scale == 1.0 || label.is_empty() {
            draw_styled(p, pal, r, label, kind, look, appearance);
            return;
        }
        draw_styled(p, pal, r, "", kind, look, appearance);
        let pose = feedback.filter(|_| !look.disabled).unwrap_or_default();
        let posed = pose.rect(r);
        let clip = p.clip(posed);
        p.theme_text_center(label_face(kind), TEXT * pose.scale(), posed.inset(PAD / 2.0), label, label_ink(pal, kind, look));
        p.restore(clip);
    }
    fn label_ink(pal: &Palette, kind: Kind, look: Look) -> Rgb {
        if look.disabled { pal.faint }
        else if kind == Kind::Primary { pal.on_accent }
        else if kind == Kind::Destructive && !look.high_contrast {
            let white = rgb(0xFFFFFF);
            if mdshared_ui::cover::contrast(pal.danger, white) >= 4.5 { white } else { rgb(0) }
        }
        else { pal.text }
    }

    pub fn draw_with_icon(p: &mut Painter, pal: &Palette, r: Rect, icon: Option<&str>, label: &str, kind: Kind, look: Look) {
        let style = Style::current();
        let feedback = style.pose(look.hovered, look.pressed, kind == Kind::Primary, None);
        let appearance = SurfaceStyle { radius: style.corners.control(), finish: style.finish, feedback };
        if (appearance == SurfaceStyle::default() && style.text_scale == 1.0) || style.high_contrast {
            return mdshared_ui::controls::button::draw_with_icon(p, pal, r, icon, label, kind, look);
        }
        let Some(icon) = icon else { return draw(p, pal, r, label, kind, look) };
        draw_styled(p, pal, r, "", kind, look, appearance);
        let pose = feedback.filter(|_| !look.disabled).unwrap_or_default();
        let rect = pose.rect(r);
        let clip = p.clip(rect);
        let size = TEXT * pose.scale();
        let leading = size + LEADING_GAP;
        let width = p.theme_measure(label_face(kind), size, label).min((rect.w - leading - PAD).max(0.0));
        let x = rect.cx() - (leading + width) / 2.0;
        let ink = label_ink(pal, kind, look);
        p.icon(icon, size, x + size / 2.0, rect.cy(), ink);
        p.theme_text(label_face(kind), size, x + leading, rect.cy(), label, ink, width + 1.0);
        p.restore(clip);
    }
}

pub(crate) mod field {
    pub use mdshared_ui::controls::field::*;

    use super::*;

    pub fn draw(p: &mut Painter, pal: &Palette, r: Rect, edit: &mut FramedField, look: Look, caret_on: bool) {
        let style = Style::current();
        draw_styled(p, &style.field_palette(*pal), r, edit, look, caret_on, style.field(), false);
    }
}

pub(crate) mod checkbox {
    pub use mdshared_ui::controls::checkbox::*;

    use super::{ChoiceLook, Painter, Palette, Rect, Style};

    pub fn draw(p: &mut Painter, pal: &Palette, r: Rect, label: &str, state: State, look: ChoiceLook) {
        draw_styled(p, pal, r, label, state, look, Style::current().tick(look.pressed), None);
    }
}

pub(crate) mod check {
    pub use mdshared_ui::check::*;

    use super::*;

    pub fn draw_tick_state(p: &mut Painter, pal: &Palette, r: Rect, state: mdshared_ui::controls::checkbox::State, tick: Tick) {
        draw_tick_styled(p, pal, r, state, tick, Style::current().tick(false), None);
    }

    pub fn draw_animated(p: &mut Painter, pal: &Palette, r: Rect, tick: Tick, anim: Option<(&mut Animator, Id)>) {
        let state = if tick.on { mdshared_ui::controls::checkbox::State::Checked } else { mdshared_ui::controls::checkbox::State::Unchecked };
        draw_tick_styled(p, pal, r, state, tick, Style::current().tick(false), anim);
    }

}

pub(crate) fn chip_width(p: &mut Painter, chip: &mdshared_ui::controls::chip::Chip) -> f32 {
    let style = Style::current();
    let width = chip.width(p);
    if style.chips == Chips::Rectangles && style.corners == Corners::Default && style.finish == Finish::Flat && style.press == PressStyle::None && style.motion == MotionStyle::Subtle {
        width
    } else {
        width.max((p.measure(Face::Semibold, 13.0, chip.label()) + 21.0).ceil())
    }
}

/// Draws a choice chip, using the port's current face for the default picks.
pub(crate) fn choice_chip(
    p: &mut Painter, pal: &Palette, r: Rect, label: &str, look: ChoiceLook, selected: bool,
) -> bool {
    use mdshared_ui::controls::chip::{self, ChoiceStyle, Shape};
    let style = Style::current();
    let feedback = style.pose(look.hovered, look.pressed, false, None);
    if style.chips == Chips::Rectangles && style.corners == Corners::Default && style.finish == Finish::Flat && feedback.is_none() {
        return false;
    }
    let shape = match style.chips {
        Chips::Pills => Shape::Pill,
        Chips::SoftPills => Shape::SoftPill,
        Chips::Rectangles => Shape::Rectangle(style.control_radius(6.0)),
    };
    chip::draw_choice(p, pal, r, label, look, ChoiceStyle { shape, selected, finish: style.finish, feedback });
    true
}

/// Shared typography and card drawing for Sprawl-owned surfaces.
pub(crate) trait DrawTheme {
    fn theme_measure(&mut self, face: Face, size: f32, text: &str) -> f32;
    fn theme_text(&mut self, face: Face, size: f32, x: f32, y: f32, text: &str, ink: Rgb, width: f32) -> f32;
    fn theme_text_center(&mut self, face: Face, size: f32, r: Rect, text: &str, ink: Rgb);
    fn theme_text_right(&mut self, face: Face, size: f32, x: f32, y: f32, text: &str, ink: Rgb) -> f32;
    fn theme_frame(&mut self, r: Rect, radius: f32, fill: Rgb, stroke: Rgb);
    fn theme_note(&mut self, pal: &Palette, x: f32, y: f32, text: &str, ink: Rgb, width: f32);
}

impl DrawTheme for Painter<'_> {
    fn theme_measure(&mut self, face: Face, size: f32, text: &str) -> f32 {
        self.measure(face, size * Style::current().text_scale, text)
    }

    fn theme_text(&mut self, face: Face, size: f32, x: f32, y: f32, text: &str, ink: Rgb, width: f32) -> f32 {
        self.text(face, size * Style::current().text_scale, x, y, text, ink, width)
    }

    fn theme_text_center(&mut self, face: Face, size: f32, r: Rect, text: &str, ink: Rgb) {
        self.text_center(face, size * Style::current().text_scale, r, text, ink);
    }

    fn theme_text_right(&mut self, face: Face, size: f32, x: f32, y: f32, text: &str, ink: Rgb) -> f32 {
        self.text_right(face, size * Style::current().text_scale, x, y, text, ink)
    }

    fn theme_frame(&mut self, r: Rect, radius: f32, fill: Rgb, stroke: Rgb) {
        let style = Style::current();
        let radius = if radius == 0.0 { radius } else if radius <= 3.0 { style.corners.bar(radius) } else if radius <= 6.0 { style.control_radius(radius) } else { style.card_radius(radius) };
        self.frame(r, radius, fill, stroke);
    }

    fn theme_note(&mut self, pal: &Palette, x: f32, y: f32, text: &str, ink: Rgb, width: f32) {
        let style = Style::current();
        let size = style.note_size();
        if style.small_text == SmallText::Grey || style.high_contrast {
            self.theme_text(Face::Ui, size, x, y, text, ink, width);
            return;
        }
        let lead = [": ", ". "].iter().filter_map(|part| text.find(part).map(|at| at + 1)).min();
        if let Some(at) = lead.filter(|&at| style.small_text == SmallText::LeadWords && at <= 40 && at + 1 < text.len()) {
            let (lead, tail) = text.split_at(at);
            let lead_width = self.theme_measure(Face::Semibold, size, lead);
            self.theme_text(Face::Semibold, size, x, y, lead, pal.text, width);
            self.theme_text(Face::Ui, size, x + lead_width, y, tail, pal.muted, (width - lead_width).max(0.0));
        } else {
            self.theme_text(Face::Ui, size, x, y, text, pal.muted, width);
        }
    }
}

pub(crate) fn card(p: &mut Painter, pal: &Palette, r: Rect, radius: f32, fill: Rgb, stroke: Rgb) {
    let style = Style::current();
    let radius = style.card_radius(radius);
    if style.finish == Finish::Flat {
        p.frame(r, radius, fill, stroke);
    } else {
        Surface { radius, fill: Some(fill), edge: Some(stroke), finish: style.finish, depth: Depth::Card }
            .draw(p, pal, r, Default::default());
    }
}

/// Draw the pane's shadow only where the opaque card will leave it visible.
pub(crate) fn pane_shadow(p: &mut Painter, r: Rect, window: Rect, dark: bool) {
    let style = Style::current();
    let radius = style.card_radius(8.0);
    // Allow for the antialiased corners and rounding to device pixels.
    let inside = r.inset(radius + 2.0);
    if style.finish != Finish::Flat || inside.w <= 0.0 || inside.h <= 0.0 {
        p.shadow_with(r, radius, dark, 0.35);
    } else {
        for edge in [
            Rect::new(window.x, window.y, window.w, inside.y - window.y),
            Rect::new(window.x, inside.bottom(), window.w, window.bottom() - inside.bottom()),
            Rect::new(window.x, inside.y, inside.x - window.x, inside.h),
            Rect::new(inside.right(), inside.y, window.right() - inside.right(), inside.h),
        ] {
            let clip = p.clip(edge);
            p.shadow_with(r, radius, dark, 0.35);
            p.restore(clip);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_shadow_matches_a_full_shadow_behind_the_card() {
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let pal = mdshared_ui::theme::DARK;
        let _style = Style::from_picks(&Picks::default(), true, false).scope();
        let window = Rect::new(0.0, 0.0, 240.0, 180.0);
        let r = Rect::new(12.3, 24.6, 205.7, 139.0);
        for scale in [1.0, 1.25, 2.0] {
            let draw = |gfx: &mut mdshared_ui::gfx::Gfx, full| {
                let mut bitmap = mdshared_text::Bitmap::new((window.w * scale) as u32, (window.h * scale) as u32);
                let mut p = Painter::new(&mut bitmap, gfx, scale);
                p.fill(window, pal.page);
                if full {
                    p.shadow_with(r, 8.0, pal.dark, 0.35);
                } else {
                    pane_shadow(&mut p, r, window, pal.dark);
                }
                card(&mut p, &pal, r, 8.0, pal.pane, pal.line);
                bitmap.pixels
            };
            assert!(draw(&mut gfx, true) == draw(&mut gfx, false), "scale {scale}");
        }
    }

    #[test]
    fn small_text_uses_its_chosen_size_at_each_text_scale() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        use mdshared_ui::theme::LIGHT;

        let mut gfx = Gfx::new();
        let note = "Scan history is stored on this PC.";
        for (choice, size, ink) in [
            ("grey12", 12.0, LIGHT.faint),
            ("plain", 13.0, LIGHT.muted),
            ("leadwords", 13.0, LIGHT.muted),
        ] {
            for (text, scale) in [("aswritten", 1.0), ("110", 1.10), ("125", 1.25)] {
                let mut picks = Picks::default();
                assert!(picks.set("smalltext", choice));
                assert!(picks.set("text", text));
                let _style = Style::from_picks(&picks, false, false).scope();
                let mut actual = Bitmap::new(256, 32);
                let mut expected = Bitmap::new(256, 32);
                Painter::new(&mut actual, &mut gfx, 1.0)
                    .theme_note(&LIGHT, 4.0, 16.0, note, LIGHT.faint, 248.0);
                Painter::new(&mut expected, &mut gfx, 1.0)
                    .text(Face::Ui, size * scale, 4.0, 16.0, note, ink, 248.0);
                assert!(expected.pixels.iter().any(|&byte| byte != 0));
                assert!(actual.pixels == expected.pixels, "{choice} at {text}");
            }
        }
    }

    #[test]
    fn every_theme_choice_resolves_to_a_distinct_style() {
        use sprawl_shell::theme_options::opt;
        let keys = ["backdrop", "corners", "chips", "tabs", "controls", "ticks", "bars",
            "selection", "press", "motion", "finish", "smalltext", "text", "density"];
        let default = Picks::default();
        assert_eq!(Style::from_picks(&default, false, false), Style::default());
        for key in keys {
            let mut seen = Vec::new();
            for &(choice, _) in opt(key).unwrap().choices {
                let mut picks = default.clone();
                assert!(picks.set(key, choice));
                let style = Style::from_picks(&picks, false, false);
                assert!(!seen.contains(&style), "{key}={choice}");
                seen.push(style);
            }
        }
    }

    #[test]
    fn contrast_and_reduced_motion_override_decorative_effects() {
        let (picks, _) = sprawl_shell::theme_options::parse_line("backdrop=acrylic;motion=lively;selection=bar;finish=soft;controls=soft").unwrap();
        let style = Style::from_picks(&picks, true, true);
        assert_eq!(style.backdrop, Backdrop::Off);
        assert_eq!(style.motion, MotionStyle::None);
        assert_eq!(style.finish, Finish::Flat);
        assert!(style.selection_fill());
        assert!(!style.filled_switches());
    }
}
