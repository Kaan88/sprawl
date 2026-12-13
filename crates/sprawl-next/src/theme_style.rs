//! Resolve saved Theme picks into the toolkit's drawing styles.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use mdshared_app::backdrop::Backdrop;
use mdshared_ui::anim::{Animator, Easing, Id, Motion, Snapshot};
use mdshared_ui::check::{TickShape, TickStyle, TickWell};
use mdshared_ui::controls::{ChoiceLook, surface::{Depth, Finish, MotionStyle, PressStyle, State, Surface}};
use mdshared_ui::gfx::{Along, Face, Painter, Rect, Rgb, mix, rgb};
use mdshared_ui::host::{Button, Event};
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
            press: PressStyle::LiftAndSink,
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
    static DRAW_ANIMATOR: RefCell<Option<Animator>> = const { RefCell::new(None) };
    static MOTION_FRAME: RefCell<Option<MotionFrame>> = const { RefCell::new(None) };
    static MOTION_GROUP: Cell<Option<Id>> = const { Cell::new(None) };
}

#[derive(Default)]
struct MotionFrame {
    bounds: Vec<(Id, Rect)>,
    retry: Vec<Rect>,
    faces: Vec<HitFace>,
    layers: Vec<(Rect, usize)>,
}

#[derive(Default)]
pub(crate) struct MotionRedraw {
    pending: Vec<(Id, Rect, Instant)>,
    retry: Vec<Rect>,
    issued: Vec<Rect>,
    faces: Vec<HitFace>,
    layers: Vec<(Rect, usize)>,
    press: Option<(Button, Id, Rect, Rect)>,
}

struct HitFace {
    id: Id,
    rest: Rect,
    lifted: Vec<Rect>,
}

fn outside(rect: Rect, damage: Rect) -> impl Iterator<Item = Rect> {
    let cut = crate::within(rect, damage);
    let pieces = if cut.w > 0.0 && cut.h > 0.0 {
        [
            Rect::new(rect.x, rect.y, rect.w, cut.y - rect.y),
            Rect::new(rect.x, cut.bottom(), rect.w, rect.bottom() - cut.bottom()),
            Rect::new(rect.x, cut.y, cut.x - rect.x, cut.h),
            Rect::new(cut.right(), cut.y, rect.right() - cut.right(), cut.h),
        ]
    } else {
        [rect, Rect::default(), Rect::default(), Rect::default()]
    };
    pieces.into_iter().filter(|r| r.w > 0.0 && r.h > 0.0)
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
}

fn surface_damage(r: Rect, finish: Finish, depth: Depth, filled: bool) -> Rect {
    Surface { fill: filled.then_some([0; 3]), depth, finish, ..Default::default() }.damage(r)
}

impl MotionRedraw {
    pub fn begin(&self) {
        MOTION_FRAME.set(Some(MotionFrame::default()));
    }

    pub fn finish(&mut self, anim: &Animator, damage: Rect, window: Rect, now: Instant) -> Option<Instant> {
        let frame = MOTION_FRAME.take().expect("theme frame");
        let mut previous = std::mem::take(&mut self.pending);
        for &(id, deadline) in anim.group_deadlines() {
            let Some(rect) = frame.bounds.iter().filter(|(key, _)| *key == id).map(|&(_, r)| r).reduce(union) else { continue };
            let old = previous.iter().position(|(key, _, _)| *key == id).map(|i| previous.swap_remove(i));
            let (rect, at) = match old {
                Some((_, old, at)) if !crate::holds(damage, old) => (union(old, rect), at.min(deadline)),
                _ => (rect, deadline),
            };
            self.pending.push((id, rect, at));
        }
        // A control can settle while an unrelated region is being painted.
        self.retry.retain(|&r| !crate::holds(damage, r));
        self.retry.extend(frame.retry);
        self.retry.extend(previous.into_iter().filter_map(|(_, r, _)| (!crate::holds(damage, r)).then_some(r)));
        self.issued = self.issued.drain(..).flat_map(|r| outside(crate::within(r, window), damage)).collect();

        let mut old_faces: Vec<_> = self.faces.drain(..).filter(|face| !face.lifted.is_empty()).collect();
        self.faces = frame.faces.into_iter().map(|mut face| {
            // Only the pixels outside this frame's damage can still show the old lift.
            if let Some(old) = old_faces.iter().position(|old| old.id == face.id && old.rest == face.rest) {
                let lifted = old_faces.swap_remove(old).lifted;
                face.lifted.extend(lifted.into_iter().flat_map(|r| outside(r, damage)));
            }
            face
        }).collect();
        self.layers = frame.layers;
        self.deadline(now)
    }

    pub fn deadline(&self, now: Instant) -> Option<Instant> {
        self.pending.iter().map(|&(_, _, at)| at).chain((!self.retry.is_empty()).then_some(now)).min()
    }

    pub fn intersects(&self, area: Rect) -> bool {
        self.pending.iter().map(|&(_, r, _)| r).chain(self.issued.iter().copied()).any(|r| {
            let overlap = crate::within(r, area);
            overlap.w > 0.0 && overlap.h > 0.0
        })
    }

    pub fn mark_issued(&mut self, area: Rect) {
        if !self.issued.contains(&area) {
            self.issued.push(area);
        }
    }

    pub fn due(&mut self, now: Instant) -> Vec<Rect> {
        let mut damage = std::mem::take(&mut self.retry);
        self.pending.retain(|&(_, r, at)| {
            if at > now { return true; }
            damage.push(r);
            false
        });
        for &r in &damage { self.mark_issued(r); }
        damage
    }

    /// The nominal targets get first refusal, so a lift never steals an adjacent control's hit.
    pub fn input(&mut self, mut event: Event) -> Event {
        let (down, up) = match event {
            Event::Press { button, .. } => (Some(button), None),
            Event::Release { button, .. } => (None, Some(button)),
            Event::PressLost { .. } | Event::Focus(false) | Event::Scale(_) | Event::Resize { .. } => {
                self.press = None;
                return event;
            }
            _ => (None, None),
        };
        let (x, y) = match &mut event {
            Event::PointerMove { x, y } | Event::Press { x, y, .. } | Event::Release { x, y, .. } => (x, y),
            _ => return event,
        };
        let first = self.layers.iter().rev().find(|(r, _)| r.contains(*x, *y)).map_or(0, |&(_, first)| first);
        let faces = &self.faces[first..];
        let covers = |rest: Rect, shown: Rect| {
            shown.contains(*x, *y)
                && !faces.iter().any(|other| other.rest.contains(*x, *y) && !crate::holds(other.rest, rest))
        };
        let held = self.press.filter(|(button, id, rest, shown)| {
            down.is_none() && up.is_none_or(|up| up == *button) && covers(*rest, *shown)
                && faces.iter().any(|face| face.id == *id && face.rest == *rest)
        });
        let target = held.map(|(_, id, rest, shown)| (id, rest, shown)).or_else(|| {
            faces.iter().rev().find_map(|face| face.lifted.iter().copied()
                .find(|&shown| covers(face.rest, shown)).map(|shown| (face.id, face.rest, shown)))
        });
        if let Some(button) = down {
            self.press = target.map(|(id, rest, shown)| (button, id, rest, shown));
        }
        if self.press.is_some_and(|(button, ..)| up == Some(button)) {
            self.press = None;
        }
        if let Some((_, rest, _)) = target {
            *y = rest.y;
        }
        event
    }
}

pub(crate) struct MotionArea(Option<Id>);

impl Drop for MotionArea {
    fn drop(&mut self) {
        MOTION_GROUP.set(self.0);
        with_anim(|anim| if let Some(anim) = anim {
            if let Some(id) = self.0 { anim.group(id); } else { anim.ungroup(); }
        });
    }
}

pub(crate) fn motion_area(r: Rect, id: impl mdshared_ui::anim::AsId) -> MotionArea {
    let id = id.as_id();
    MOTION_FRAME.with_borrow_mut(|frame| if let Some(frame) = frame {
        frame.bounds.push((id, r));
    });
    let previous = MOTION_GROUP.replace(Some(id));
    with_anim(|anim| if let Some(anim) = anim { anim.group(id); });
    MotionArea(previous)
}

fn motion_retry(r: Rect) {
    MOTION_FRAME.with_borrow_mut(|frame| if let Some(frame) = frame { frame.retry.push(r); });
}

pub(crate) fn button_face(p: &mut Painter, id: Id, rest: Rect, shown: Rect) {
    if p.origin() != (0, 0) { return; }
    MOTION_FRAME.with_borrow_mut(|frame| if let Some(frame) = frame {
        let mut lift = Vec::new();
        if shown.y < rest.y {
            let (x0, y0, x1, y1) = p.clip(shown);
            p.restore((x0, y0, x1, y1));
            let (left, top, right, bottom) = p.dev_rect(shown);
            let scale = p.scale;
            let x = (x0.max(left) as f32 / scale).max(rest.x);
            let y = y0.max(top) as f32 / scale;
            let right = (x1.min(right) as f32 / scale).min(rest.right());
            let bottom = (y1.min(bottom) as f32 / scale).min(rest.y);
            if right > x && bottom > y { lift.push(Rect::new(x, y, right - x, bottom - y)); }
        }
        frame.faces.push(HitFace { id, rest, lifted: lift });
    });
}

pub(crate) fn input_layer(r: Rect) {
    MOTION_FRAME.with_borrow_mut(|frame| if let Some(frame) = frame {
        frame.layers.push((r, frame.faces.len()));
    });
}

/// Shares the frame clock with nested painters, including bodies reached through the tab
/// trait. Only leaf painters borrow it, and the window gets it back before ending the frame.
pub(crate) struct DrawingMotion<'a> {
    destination: Option<&'a mut Animator>,
    previous: Option<Animator>,
}

impl Drop for DrawingMotion<'_> {
    fn drop(&mut self) {
        if let Some(destination) = self.destination.take() {
            *destination = DRAW_ANIMATOR.replace(self.previous.take()).expect("drawing animator");
        }
    }
}

pub(crate) fn motion_scope(anim: Option<&mut Animator>) -> DrawingMotion<'_> {
    let Some(destination) = anim else {
        return DrawingMotion { destination: None, previous: None };
    };
    let previous = DRAW_ANIMATOR.replace(Some(std::mem::take(destination)));
    DrawingMotion { destination: Some(destination), previous }
}

pub(crate) fn with_anim<R>(draw: impl FnOnce(Option<&mut Animator>) -> R) -> R {
    DRAW_ANIMATOR.with_borrow_mut(|anim| draw(anim.as_mut()))
}

pub(crate) struct Navigation<K> {
    id: &'static str,
    shown: Option<K>,
    old: Option<Snapshot>,
    partial: Option<Snapshot>,
    settling: bool,
    motion: Motion,
    distance: f32,
}

pub(crate) enum NavigationFrame {
    Plain,
    Partial(Snapshot),
    Outgoing { background: Snapshot, fade: f32, clip: (i32, i32, i32, i32) },
    Incoming { background: Snapshot, opacity: f32, clip: (i32, i32, i32, i32), origin: (i32, i32) },
}

#[derive(Debug, PartialEq)]
pub(crate) enum NavigationInput {
    Pass,
    Ignore,
    ClearHover,
    Reveal { area: Rect, swallow: Option<Button> },
}

/// A page or overlay can change again before the button that revealed it comes up.
#[derive(Default)]
pub(crate) struct NavigationReleases(Vec<Button>);

impl NavigationReleases {
    pub fn swallow(&mut self, button: Button) {
        if !self.0.contains(&button) { self.0.push(button); }
    }

    pub fn filter(&mut self, event: &Event) -> bool {
        match *event {
            // A button can still come up after a focus loss. A new press of that button
            // starts a new sequence even if the old release never arrived.
            Event::Release { button, .. } | Event::Press { button, .. } => {
                let Some(index) = self.0.iter().position(|&held| held == button) else { return false };
                self.0.swap_remove(index);
                matches!(event, Event::Release { .. })
            }
            _ => false,
        }
    }
}

impl<K: Copy + Eq> Navigation<K> {
    pub fn new(id: &'static str) -> Self {
        Self { id, shown: None, old: None, partial: None, settling: false, motion: Motion::SNAP, distance: 0.0 }
    }

    pub fn awaiting_page(&self, destination: K) -> bool {
        self.shown.is_some_and(|old| old != destination)
    }

    pub fn input(&mut self, event: &Event, area: Rect, pointer: (f32, f32), destination: K, style: Style) -> NavigationInput {
        use NavigationInput::*;
        if area.w <= 0.0 || area.h <= 0.0 || style.motion == MotionStyle::None || style.high_contrast
            || !(self.settling || self.old.is_some() || self.awaiting_page(destination))
        {
            return Pass;
        }
        let swallow = match *event {
            Event::Press { x, y, button, .. } if area.contains(x, y) => Some(button),
            Event::Key(_) | Event::MenuKey { .. } | Event::Text(_) | Event::Preedit(_) => None,
            Event::PointerMove { x, y } if area.contains(x, y) => return ClearHover,
            Event::Release { x, y, .. } if area.contains(x, y) => return Ignore,
            Event::Wheel { .. } if area.contains(pointer.0, pointer.1) => return Ignore,
            _ => return Pass,
        };
        self.old = None;
        self.settling = true;
        Reveal { area, swallow }
    }

    /// Capture the outgoing pixels before clearing or painting the new background.
    pub fn paint_background(&mut self, p: &mut Painter, r: Rect, shown: K, style: Style,
        background: impl FnOnce(&mut Painter),
    ) {
        let _area = motion_area(r, self.id);
        let changed = self.shown.replace(shown).is_some_and(|old| old != shown);
        self.partial = None;
        with_anim(|anim| {
            let Some(anim) = anim else { self.old = None; self.settling = false; return };
            if r.w <= 0.0 || r.h <= 0.0 || style.motion == MotionStyle::None || style.high_contrast || !anim.animates() {
                self.old = None;
                self.settling = false;
                anim.forget(self.id);
                return;
            }
            let rect = p.dev_rect(r);
            if self.settling {
                anim.forget(self.id);
            } else if changed {
                let (x0, y0, x1, y1) = rect;
                self.old = Some(Snapshot::take(p.bmp, x0, y0, x1, y1));
                self.motion = Motion::tween(style.duration(), Easing::Linear);
                self.distance = if style.motion == MotionStyle::Lively { 16.0 } else { 5.0 };
                anim.set(self.id, 0.0);
            }
            if self.old.as_ref().is_some_and(|old| !old.fits(p.bmp) || old.rect() != rect) {
                self.old = None;
                anim.forget(self.id);
            }
            if self.settling || self.old.is_some() {
                let clip = p.clip(r);
                let covered = p.clip(r);
                p.restore(clip);
                if covered != rect {
                    // Keep an intervening partial repaint from mixing the two pages.
                    self.partial = Some(p.snapshot(r));
                    anim.keep(self.id);
                    motion_retry(r);
                } else {
                    self.settling = false;
                }
            }
        });
        background(p);
    }

    pub fn begin_content(&mut self, p: &mut Painter, r: Rect) -> NavigationFrame {
        if let Some(previous) = self.partial.take() {
            return NavigationFrame::Partial(previous);
        }
        if self.old.is_none() { return NavigationFrame::Plain; }
        let _area = motion_area(r, self.id);
        let t = with_anim(|anim| anim.map_or(1.0, |anim| anim.value(self.id, 1.0_f32, self.motion)));
        if t >= 1.0 {
            self.old = None;
            return NavigationFrame::Plain;
        }
        let clip = p.clip(r);
        let background = p.snapshot(r);
        const OUT: f32 = 1.0 / 3.0;
        if t < OUT {
            NavigationFrame::Outgoing { background, fade: Easing::OutCubic.at(t / OUT), clip }
        } else {
            let opacity = Easing::OutCubic.at((t - OUT) / (1.0 - OUT));
            let origin = p.offset(0.0, self.distance * (1.0 - opacity));
            NavigationFrame::Incoming { background, opacity, clip, origin }
        }
    }

    pub fn finish_content(&self, p: &mut Painter, frame: NavigationFrame) {
        match frame {
            NavigationFrame::Plain => {}
            NavigationFrame::Partial(previous) => previous.restore(p.bmp),
            NavigationFrame::Outgoing { background, fade, clip } => {
                background.restore(p.bmp);
                if let Some(old) = &self.old { p.fade(old, fade); }
                p.restore(clip);
            }
            NavigationFrame::Incoming { background, opacity, clip, origin } => {
                p.restore_offset(origin);
                p.fade(&background, opacity);
                p.restore(clip);
            }
        }
    }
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
                _ => PressStyle::LiftAndSink,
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
        TabStyle {
            shape: self.tabs,
            radius: self.corners.control(),
            press: self.styled_press(),
            motion: if self.high_contrast { MotionStyle::None } else { self.motion },
            finish: self.finish,
            high_contrast: self.high_contrast,
        }
    }

    pub fn draw_tabs(self, p: &mut Painter, pal: &Palette, r: Rect, tabs: &[mdshared_ui::segments::Segment],
        state: mdshared_ui::segments::UnderlineState, id: Id,
    ) -> Vec<Rect> {
        use mdshared_ui::segments::draw_tabs_styled;
        let style = self.tab_style();
        let _area = motion_area(mdshared_ui::segments::styled_tabs_damage(r, style), id);
        let fading = if style.shape == TabShape::Pills && style.motion != MotionStyle::None {
            (0..tabs.len()).filter_map(|i| {
                let selected = state.selected == Some(i);
                let coverage = self.amount(id.with(("pill selection", i)), selected);
                (coverage != f32::from(selected)).then_some((i, coverage))
            }).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let rects = with_anim(|mut anim| {
            let mut base = state;
            if fading.iter().any(|&(i, _)| state.selected == Some(i)) {
                base.selected = None;
            }
            let rects = draw_tabs_styled(p, pal, r, tabs, base, style, anim.as_deref_mut().map(|a| (a, id)));
            for (i, coverage) in fading {
                let Some(rect) = rects.get(i).filter(|r| r.w > 0.0 && coverage > 0.0) else { continue };
                let room = mdshared_ui::segments::styled_tabs_damage(*rect, style);
                let clip = p.clip(room);
                let under = p.snapshot(room);
                draw_tabs_styled(p, pal, r, tabs, mdshared_ui::segments::UnderlineState { selected: Some(i), ..state },
                    style, anim.as_deref_mut().map(|a| (a, id)));
                p.fade(&under, coverage);
                p.restore(clip);
            }
            rects
        });
        for (i, &rect) in rects.iter().enumerate() {
            button_face(p, id.with(i), rect, rect);
        }
        rects
    }

    fn styled_press(self) -> PressStyle {
        if self.high_contrast {
            PressStyle::None
        } else {
            self.press
        }
    }

    pub(crate) fn pose(self, id: Id, hovered: bool, pressed: bool, primary: bool) -> Option<mdshared_ui::controls::surface::Pose> {
        if self.high_contrast {
            return None;
        }
        let state = if pressed { State::Pressed } else if hovered { State::Hovered } else { State::Rest };
        let press = self.styled_press();
        Some(with_anim(|anim| match anim {
            Some(anim) => press.animate(anim, id, state, self.motion, primary),
            None => press.pose(state, self.motion, primary),
        }))
    }

    /// The resolved style already accounts for Windows Animation effects. The animator
    /// policy also snaps an existing track whose target has stayed the same.
    pub(crate) fn apply_motion_policy(self, anim: &mut Animator) {
        use mdshared_ui::anim::Policy;
        if self.motion == MotionStyle::None {
            anim.set_policy(Policy::Never);
            anim.finish_all();
        } else {
            anim.set_policy(Policy::Always);
        }
    }

    pub(crate) fn moves(self) -> bool { self.motion != MotionStyle::None }

    fn duration(self) -> Duration {
        match self.motion {
            MotionStyle::None => Duration::ZERO,
            MotionStyle::Subtle => Duration::from_millis(160),
            MotionStyle::Lively => Duration::from_millis(340),
        }
    }

    pub(crate) fn fade(self) -> Motion {
        if self.high_contrast { Motion::SNAP } else { self.motion.fade() }
    }

    fn pointer_wash(self, pal: &Palette, id: Id, hovered: bool, pressed: bool) -> (Rgb, f32) {
        let hover = self.amount(id.with("hover"), hovered || pressed);
        let down = self.amount(id.with("press"), pressed);
        let strength = match self.press {
            PressStyle::Faint => 0.38,
            PressStyle::PressIn => 0.95,
            PressStyle::ClearFade => 0.85,
            _ => 0.72,
        };
        (mix(pal.hover, pal.press, down), hover * strength)
    }

    pub fn amount(self, id: Id, active: bool) -> f32 {
        with_anim(|anim| anim.map_or(f32::from(active), |anim| anim.toggle(id, active, self.fade())))
    }

    pub fn entrance(self, id: Id, open: bool) -> f32 {
        with_anim(|anim| {
            let Some(anim) = anim else { return 1.0 };
            let opacity = id.with("opacity");
            if !open {
                anim.forget(opacity);
                return 1.0;
            }
            if self.high_contrast || self.motion == MotionStyle::None || !anim.animates() {
                anim.set(opacity, 1.0);
                return 1.0;
            }
            anim.value_from(opacity, 0.0, 1.0, self.fade())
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
        self.popup_finish(look)
    }

    fn popup_finish(self, mut look: mdshared_ui::menu::Look) -> mdshared_ui::menu::Look {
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

    pub fn draw_form(self, form: &mut mdshared_ui::settings::Form, p: &mut Painter, pal: &Palette, r: Rect, caret: bool, id: Id) {
        let _area = motion_area(r.inset(-10.0), id);
        form.set_high_contrast(self.high_contrast);
        with_anim(|anim| match anim {
            Some(anim) if self.motion != MotionStyle::None => form.draw_animated(p, pal, r, caret, anim, id),
            _ => form.draw(p, pal, r, caret),
        });
    }

    fn tick(self, pressed: bool) -> TickStyle {
        let shape = if self.round_ticks {
            TickShape::Round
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

    pub fn table_row(self, p: &mut Painter, pal: &Palette, r: Rect, id: Id, state: mdshared_ui::table::RowState) {
        let _area = motion_area(r.inset(-3.0), id);
        button_face(p, id, r, r);
        use mdshared_ui::table::{Selection as ToolkitSelection, draw_row_fill_rounded};
        if self.high_contrast || state.high_contrast {
            draw_row_fill_rounded(p, pal, r, state, ToolkitSelection::Marked, self.control_radius(0.0));
            return;
        }
        let selected = self.amount(id.with("selection"), state.selected);
        let radius = self.control_radius(0.0);
        if self.selection_fill() && selected > 0.0 {
            p.rbox_a(r, radius, pal.on, selected);
        }
        let (ink, opacity) = self.pointer_wash(pal, id, state.hovered, state.pressed);
        let pose = self.pose(id.with("feedback"), state.hovered, state.pressed, false).unwrap_or_default();
        if opacity > 0.0 {
            // Keep text and hit targets stationary in a table. Only the pointer wash moves.
            let wash = pose.rect(r).inset(1.0);
            p.rbox_a(wash, radius, ink, opacity);
        }
        if selected > 0.0 && self.selection != Selection::Fill {
            p.rbox_a(Rect::new(r.x + 1.0, r.y + 4.0, 3.0, (r.h - 8.0).max(0.0)), 1.5, pal.accent, selected);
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

/// A functional busy mark shares the frame clock with the controls. The toolkit's
/// static marks communicate busy state without registering any redraw under reduced motion.
pub(crate) fn busy_bar(p: &mut Painter, pal: &Palette, r: Rect, id: Id) {
    let _area = motion_area(r, id);
    with_anim(|anim| match anim {
        Some(anim) if Style::current().motion != MotionStyle::None => {
            mdshared_ui::slider::draw_progress_indeterminate(p, pal, anim, id, r);
        }
        _ => mdshared_ui::slider::draw_progress_indeterminate_at(p, pal, r, None),
    });
}

pub(crate) fn busy_spinner(p: &mut Painter, pal: &Palette, cx: f32, cy: f32, r: f32, id: Id) {
    let _area = motion_area(Rect::new(cx - r - 2.0, cy - r - 2.0, 2.0 * r + 4.0, 2.0 * r + 4.0), id);
    with_anim(|anim| match anim {
        Some(anim) if Style::current().motion != MotionStyle::None => {
            mdshared_ui::slider::draw_spinner(p, pal, anim, id, cx, cy, r);
        }
        _ => mdshared_ui::slider::draw_spinner_at(p, pal, cx, cy, r, None),
    });
}

pub(crate) mod dropdown {
    pub use mdshared_ui::dropdown::{Dropdown, Look};

    use super::*;

    pub fn draw<T>(p: &mut Painter, pal: &Palette, r: Rect, dropdown: &Dropdown<T>, look: Look, id: Id) {
        let style = Style::current();
        if style.high_contrast || look.disabled {
            button_face(p, id, r, r);
            mdshared_ui::dropdown::draw_dropdown_styled(p, pal, r, dropdown, look, style.field(), style.high_contrast);
            return;
        }
        let _area = motion_area(surface_damage(r, style.finish, Depth::Control, true), id);
        let pal = style.field_palette(*pal);
        let pressed = (look.hovered && dropdown.pressed()) || dropdown.is_open();
        let feedback = style.pose(id, look.hovered, pressed, false).unwrap_or_default();
        let posed = feedback.rect(r);
        button_face(p, id, r, posed);
        let (ink, opacity) = style.pointer_wash(&pal, id, look.hovered, pressed);
        // The toolkit's styled field draws its own label, arrow and outline. Supply the
        // sampled face colors and rectangle while keeping its hit box in the caller.
        let fill = mix(pal.field, ink, opacity);
        let colours = Palette { field: fill, hover: fill, press: fill, ..pal };
        let radius = style.control_radius(6.0);
        if style.finish == Finish::SoftDepth {
            Surface { radius, fill: Some(fill), edge: None, finish: style.finish, depth: Depth::Control }
                .draw(p, &pal, r, feedback);
        }
        mdshared_ui::dropdown::draw_dropdown_styled(p, &colours, posed, dropdown,
            Look { hovered: false, ..look }, style.field(), false);
        if style.finish == Finish::SoftDepth {
            mdshared_ui::controls::surface::top_light(p, posed, radius, rgb(0xFFFFFF), if pal.dark { 0.28 } else { 0.60 });
        }
    }

    pub fn draw_menu<T: Clone>(p: &mut Painter, pal: &Palette, dropdown: &mut Dropdown<T>, area: Rect, id: Id) {
        let style = Style::current();
        if let Some(menu) = dropdown.menu_mut() {
            super::menu(p, pal, menu, area, id.with("menu"));
        } else {
            style.entrance(id.with("menu"), false);
        }
    }
}

/// Popup entrance and hover use the Theme curves. The toolkit still lays out and draws the
/// menu, including rich rows, scrolling and keyboard highlights.
pub(crate) fn menu<T: Clone>(p: &mut Painter, pal: &Palette, menu: &mut mdshared_ui::menu::Menu<T>, area: Rect, id: Id) {
    menu_with(p, pal, menu, area, id, |_, _| {});
}

pub(crate) fn menu_with<T: Clone>(p: &mut Painter, pal: &Palette, menu: &mut mdshared_ui::menu::Menu<T>, area: Rect, id: Id,
    extra: impl FnOnce(&mut Painter, &mdshared_ui::menu::Menu<T>),
) {
    let style = Style::current();
    menu.set_look(style.popup_finish(menu.look()));
    menu.set_high_contrast(style.high_contrast);
    menu.place_in(p, area);
    panel(p, menu.drawn_bounds(), id, |p| {
        let hover = menu.hover;
        let fading = if style.motion == MotionStyle::None || style.high_contrast {
            Vec::new()
        } else {
            with_anim(|anim| {
                let Some(anim) = anim else { return Vec::new() };
                menu.items.iter().enumerate().filter_map(|(i, item)| {
                    let on = item.enabled && hover == Some(i);
                    let amount = anim.toggle(id.with(("item", i, &item.label)), on, style.fade());
                    (amount != f32::from(on)).then_some((i, amount))
                }).collect::<Vec<_>>()
            })
        };
        if fading.is_empty() {
            menu.draw_in(p, pal, area);
        } else {
            // Draw the settled rows in one pass. For the rows changing highlight, blend
            // the actual highlighted toolkit row into its unhighlighted pixels in place.
            if fading.iter().any(|(i, _)| Some(*i) == hover) {
                menu.hover = None;
            }
            menu.draw_in(p, pal, area);
            for (i, amount) in fading {
                let row = menu.row_rect(i);
                if amount <= 0.0 || row.h <= 0.0 { continue; }
                let clip = p.clip(row);
                let under = p.snapshot(row);
                menu.hover = Some(i);
                menu.draw_in(p, pal, area);
                p.fade(&under, amount);
                p.restore(clip);
            }
            menu.hover = hover;
        }
        extra(p, menu);
        if style.finish == Finish::SoftDepth {
            mdshared_ui::controls::surface::top_light(p, menu.rect(), menu.look().radius, rgb(0xFFFFFF), if pal.dark { 0.30 } else { 0.60 });
        }
    });
}

/// A panel with app-owned drawing and input. Keep its final layout throughout the reveal.
pub(crate) fn panel(p: &mut Painter, bounds: Rect, id: Id, draw: impl FnOnce(&mut Painter)) {
    let entrance = PanelEntrance::begin(p, bounds, id);
    draw(p);
    entrance.finish(p);
}

/// Also usable when the painter belongs to a drawing kit taken by several helpers.
pub(crate) struct PanelEntrance {
    _area: MotionArea,
    under: Option<mdshared_ui::anim::Snapshot>,
    opacity: f32,
}

impl PanelEntrance {
    pub fn begin(p: &mut Painter, bounds: Rect, id: Id) -> Self {
        // Popups keep their drawn positions aligned with pointer and accessibility bounds.
        input_layer(bounds);
        let area = motion_area(bounds, id);
        let opacity = Style::current().entrance(id, true);
        Self { _area: area, under: (opacity < 1.0).then(|| p.snapshot(bounds)), opacity }
    }

    pub fn finish(self, p: &mut Painter) {
        if let Some(under) = self.under {
            p.fade(&under, self.opacity);
        }
    }
}

pub(crate) fn cascade<T: Clone>(p: &mut Painter, pal: &Palette, menu: &mut mdshared_ui::submenu::Cascade<T>, area: Rect, id: Id) {
    menu.place_in(p, area);
    panel(p, menu.presence_bounds(), id, |p| menu.draw_in(p, pal, area));
}

pub(crate) fn field_menus(p: &mut Painter, pal: &Palette, input: &mut mdshared_ui::textfield::FieldInput, area: Rect, id: Id) {
    if let Some(menu) = input.menu_mut() {
        cascade(p, pal, menu, area, id.with("context"));
    }
    if let Some(menu) = input.edit_menu_mut() {
        cascade(p, pal, menu, area, id.with("edit"));
    }
}

pub(crate) fn strip_menus<T: Clone>(p: &mut Painter, pal: &Palette, strip: &mut mdshared_ui::menu_strip::MenuStrip<T>, area: Rect) {
    let Some(title) = strip.open() else { return };
    let tab = strip.tab_rect(title);
    let Some(cascade) = strip.cascade_mut() else { return };
    cascade.place_in(p, area);
    let r = cascade.presence_bounds();
    let (x, y) = (r.x.min(tab.x), r.y.min(tab.y));
    let bounds = Rect::new(x, y, r.right().max(tab.right()) - x, r.bottom().max(tab.bottom()) - y);
    panel(p, bounds, Id::new(("Menu bar", title)), |p| mdshared_ui::menu_strip::draw_menus(p, pal, strip, area));
}

pub(crate) mod button {
    pub use mdshared_ui::controls::button::*;

    use super::*;

    #[track_caller]
    pub fn draw(p: &mut Painter, pal: &Palette, r: Rect, label: &str, kind: Kind, look: Look) {
        draw_named(p, pal, r, label, kind, look, Id::new((std::panic::Location::caller(), label)));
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

    /// Draw the button and return the pose for any caller-drawn content (for example a system icon).
    pub fn draw_named(p: &mut Painter, pal: &Palette, r: Rect, label: &str, kind: Kind, look: Look, id: Id) -> mdshared_ui::controls::surface::Pose {
        let style = Style::current();
        let _area = motion_area(damage(r, style, kind), id);
        let state = look.surface_state();
        let feedback = style.pose(id, state == State::Hovered, state == State::Pressed, kind == Kind::Primary);
        let appearance = SurfaceStyle { radius: style.corners.control(), finish: style.finish, feedback };
        let pose = feedback.filter(|_| !look.disabled && !look.high_contrast).unwrap_or_default();
        button_face(p, id, r, pose.rect(r));
        if style.text_scale == 1.0 || label.is_empty() {
            draw_styled(p, pal, r, label, kind, look, appearance);
            return pose;
        }
        draw_styled(p, pal, r, "", kind, look, appearance);
        let posed = pose.rect(r);
        let clip = p.clip(posed);
        p.theme_text_center(label_face(kind), TEXT * pose.scale(), posed.inset(PAD / 2.0), label, label_ink(pal, kind, look));
        p.restore(clip);
        pose
    }

    pub(super) fn damage(r: Rect, style: Style, kind: Kind) -> Rect {
        let depth = if kind == Kind::Primary { Depth::Primary } else { Depth::Control };
        union(surface_damage(r, style.finish, depth, kind != Kind::Subtle), r.inset(-6.0))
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

    #[track_caller]
    pub fn draw_with_icon(p: &mut Painter, pal: &Palette, r: Rect, icon: Option<&str>, label: &str, kind: Kind, look: Look) {
        draw_icon_named(p, pal, r, icon, label, kind, look, Id::new((std::panic::Location::caller(), label)));
    }

    pub fn draw_icon_named(p: &mut Painter, pal: &Palette, r: Rect, icon: Option<&str>, label: &str, kind: Kind, look: Look, id: Id) {
        let style = Style::current();
        if style.high_contrast || look.high_contrast {
            return mdshared_ui::controls::button::draw_with_icon(p, pal, r, icon, label, kind, look);
        }
        let Some(icon) = icon else { draw_named(p, pal, r, label, kind, look, id); return };
        let pose = draw_named(p, pal, r, "", kind, look, id);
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

    use super::{ChoiceLook, Id, Painter, Palette, Rect, Style, button_face, motion_area, with_anim};

    #[track_caller]
    pub fn draw(p: &mut Painter, pal: &Palette, r: Rect, label: &str, state: State, look: ChoiceLook) {
        let id = Id::new((std::panic::Location::caller(), label));
        let _area = motion_area(r.inset(-4.0), id);
        let style = Style::current();
        let feedback = style.pose(id, look.hovered && !look.disabled, look.pressed && !look.disabled, false).unwrap_or_default();
        let posed = feedback.rect(r);
        button_face(p, id, r, posed);
        let (ink, opacity) = style.pointer_wash(pal, id, look.hovered && !look.disabled, look.pressed && !look.disabled);
        if !style.high_contrast && opacity > 0.0 { p.rbox_a(posed, 5.0, ink, opacity); }
        let look = if style.high_contrast { look } else { ChoiceLook { hovered: false, pressed: false, ..look } };
        with_anim(|anim| draw_styled(p, pal, posed, label, state, look, style.tick(false), anim.map(|a| (a, id))));
    }
}

pub(crate) mod check {
    pub use mdshared_ui::check::*;

    use super::*;

    pub fn draw_named(p: &mut Painter, pal: &Palette, r: Rect, state: mdshared_ui::controls::checkbox::State, tick: Tick, look: ChoiceLook, id: Id) {
        let _area = motion_area(r.inset(-4.0), id);
        let style = Style::current();
        let posed = style.pose(id.with("pointer"), tick.enabled && look.hovered, tick.enabled && look.pressed, false)
            .unwrap_or_default().rect(r);
        button_face(p, id, r, posed);
        if !style.high_contrast {
            let (ink, opacity) = style.pointer_wash(pal, id, tick.enabled && look.hovered, tick.enabled && look.pressed);
            if opacity > 0.0 { p.rbox_a(posed, style.control_radius(5.0), ink, opacity); }
        }
        with_anim(|anim| draw_tick_styled(p, pal, posed, state, tick, style.tick(false), anim.map(|a| (a, id))));
    }

}

pub(crate) fn chip_width(p: &mut Painter, chip: &mdshared_ui::controls::chip::Chip) -> f32 {
    chip.width(p).max((p.theme_measure(Face::Semibold, 13.0, chip.label()) + 21.0).ceil())
}

/// Draws the chip's face, label and affordance in the same animated rectangle.
pub(crate) fn choice_chip(
    p: &mut Painter, pal: &Palette, r: Rect, chip: &mdshared_ui::controls::chip::Chip,
    look: ChoiceLook, selected: bool, arrow: bool, id: Id,
) {
    let style = Style::current();
    let _area = motion_area(surface_damage(r, style.finish, Depth::Control, true), id);
    let feedback = style.pose(id, look.hovered && !look.disabled, look.pressed && !look.disabled, false).unwrap_or_default();
    let selection = style.amount(id.with("selected"), selected);
    let radius = match style.chips {
        Chips::Pills => r.h / 2.0,
        Chips::SoftPills => 10.0,
        Chips::Rectangles => style.control_radius(6.0),
    };
    let wash = if style.high_contrast { pal.on } else { mix(pal.field, pal.accent, 0.23) };
    let fill = if style.high_contrast && look.pressed { pal.press }
        else if style.high_contrast && look.hovered { pal.hover }
        else { mix(pal.field, wash, selection) };
    let posed = Surface { radius, fill: Some(fill), edge: Some(mix(pal.popup_line, pal.accent, selection)),
        finish: style.finish, depth: Depth::Control }.draw(p, pal, r, feedback);
    button_face(p, id, r, posed);
    let clip = p.clip(posed);
    let remove = chip.remove_rect(posed);
    let mark = if let Some(remove) = remove {
        Some((mdshared_ui::glyph::CLOSE, remove.cx()))
    } else if arrow {
        Some((mdshared_ui::glyph::DOWN, posed.right() - 14.0))
    } else { None };
    let ink = if look.disabled { pal.faint } else if style.high_contrast && selected { pal.on_accent } else { pal.text };
    let label = Rect::new(posed.x + 8.0, posed.y, (posed.w - if mark.is_some() { 29.0 } else { 16.0 }).max(0.0), posed.h);
    p.theme_text_center(if selected { Face::Semibold } else { Face::Ui }, 13.0 * feedback.scale(), label, chip.label(), ink);
    if let Some((icon, x)) = mark {
        p.icon(icon, 10.0 * feedback.scale(), x, posed.cy(), ink);
    }
    p.restore(clip);
}

pub(crate) fn hit_id<H: std::fmt::Debug>(hit: &H) -> Id {
    Id::new((std::any::type_name::<H>(), format_args!("{hit:?}").to_string()))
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
pub(crate) mod tests {
    use super::*;
    use mdshared_text::Bitmap;
    use mdshared_ui::anim::{Clock, ManualClock, Policy};
    use mdshared_ui::gfx::Gfx;
    use mdshared_ui::theme::LIGHT;

    fn style(motion: &str, press: &str, finish: &str, reduced: bool) -> Style {
        let mut picks = Picks::default();
        assert!(picks.set("motion", motion));
        assert!(picks.set("press", press));
        assert!(picks.set("finish", finish));
        Style::from_picks(&picks, false, reduced)
    }

    fn save_frame(name: &str, bitmap: &Bitmap) {
        if let Some(dir) = std::env::var_os("SPRAWL_THEME_FRAME_DIR") {
            bitmap.write_png(&std::path::PathBuf::from(dir).join(format!("{name}.png"))).unwrap();
        }
    }

    #[test]
    fn motion_damage_preserves_local_deadlines_across_map_only_frames() {
        let clock = ManualClock::new();
        let start = clock.now();
        let button = Rect::new(100.0, 60.0, 80.0, 28.0);
        let style = style("lively", "liftsink", "soft", false);
        let area = button::damage(button, style, button::Kind::Primary);
        let map = Rect::new(0.0, 300.0, 900.0, 260.0);
        let window = Rect::new(0.0, 0.0, 900.0, 560.0);
        let id = Id::new("theme damage test");
        let mut anim = Animator::new();
        anim.set_policy(Policy::Always);
        anim.set_max_step(Duration::from_secs(1));
        let _style = style.scope();
        let mut redraw = MotionRedraw::default();
        let mut bmp = Bitmap::new(900, 560);
        let mut gfx = Gfx::new();
        let mut frame = |redraw: &mut MotionRedraw, ms, hovered, damage| {
            clock.set(Duration::from_millis(ms));
            anim.begin_frame(clock.now());
            redraw.begin();
            {
                let _motion = motion_scope(Some(&mut anim));
                button::draw_named(&mut Painter::new(&mut bmp, &mut gfx, 1.0), &LIGHT, button, "Scan",
                    button::Kind::Primary, button::Look { hovered, ..Default::default() }, id);
            }
            anim.end_frame();
            redraw.finish(&anim, damage, window, clock.now())
        };
        assert_eq!(frame(&mut redraw, 0, false, window), None);
        let due = frame(&mut redraw, 1, true, window).expect("hover animates");
        assert_eq!(frame(&mut redraw, 5, true, map), Some(due), "map paint must not postpone the button");
        assert_eq!(redraw.due(due), [area]);
        assert!(redraw.intersects(area), "the glass check sees damage issued by the timer");
        assert!(!redraw.intersects(map));
        assert!(frame(&mut redraw, 30, true, area).is_some());
        assert_eq!(frame(&mut redraw, 340, true, map), Some(start + Duration::from_millis(340)));
        assert_eq!(redraw.due(start + Duration::from_millis(340)), [area]);
        assert!(redraw.intersects(area), "the last animation frame also invalidates glass");
        assert_eq!(frame(&mut redraw, 341, true, area), None);
        assert!(!redraw.intersects(area));
    }

    #[test]
    fn lifted_edge_keeps_its_press_when_the_face_sinks_but_yields_to_its_neighbor() {
        use mdshared_ui::host::{Button, Event};
        let rename = Rect::new(100.0, 40.0, 80.0, 28.0);
        let cancel = Rect::new(180.0, 40.0, 80.0, 28.0);
        let upper = Rect::new(100.0, 20.0, 80.0, 19.0);
        let style = style("lively", "liftsink", "flat", false);
        let shown = style.styled_press().pose(State::Hovered, style.motion, true).rect(rename);
        let mut input = MotionRedraw { faces: vec![
            HitFace { id: Id::new("Rename"), rest: rename, lifted: vec![Rect::new(rename.x, shown.y, rename.w, rename.y - shown.y)] },
            HitFace { id: Id::new("Cancel"), rest: cancel, lifted: vec![] },
            HitFace { id: Id::new("Above"), rest: upper, lifted: vec![] },
        ], ..Default::default() };
        let press = |x, y| Event::Press { x, y, button: Button::Left, clicks: 1 };
        let point = |event| match event {
            Event::Press { x, y, .. } | Event::Release { x, y, .. } => (x, y),
            _ => unreachable!(),
        };
        assert_eq!(point(input.input(press(rename.cx(), 38.5))), (rename.cx(), 38.5), "the upper control owns its nominal hit");
        assert_eq!(point(input.input(press(rename.cx(), 39.5))), (rename.cx(), rename.y));
        input.faces[0].lifted.clear();
        assert_eq!(point(input.input(Event::Release { x: rename.cx(), y: 39.5, button: Button::Left })), (rename.cx(), rename.y));
        assert_eq!(point(input.input(press(cancel.x, cancel.y))), (cancel.x, cancel.y));
    }

    #[test]
    fn lifted_target_uses_the_paint_clip_and_keeps_only_unrepainted_pixels() {
        let window = Rect::new(0.0, 0.0, 120.0, 100.0);
        let stop = Rect::new(24.0, 40.0, 72.0, 28.0);
        let raised = Rect::new(stop.x, stop.y - 2.0, stop.w, stop.h);
        let left = Rect::new(0.0, 0.0, stop.cx(), window.h);
        let mut bmp = Bitmap::new(120, 100);
        let mut gfx = Gfx::new();
        let mut input = MotionRedraw::default();
        let mut paint = |input: &mut MotionRedraw, damage, clip| {
            input.begin();
            let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
            p.clip(damage);
            p.clip(clip);
            button_face(&mut p, Id::new("Stop"), stop, raised);
            input.finish(&Animator::new(), damage, window, Instant::now());
        };
        let hover = |input: &mut MotionRedraw, x| input.input(Event::PointerMove { x, y: 39.0 });
        paint(&mut input, window, stop);
        assert_eq!(hover(&mut input, 50.0), Event::PointerMove { x: 50.0, y: 39.0 });
        paint(&mut input, window, window);
        assert_eq!(hover(&mut input, 50.0), Event::PointerMove { x: 50.0, y: 40.0 });
        paint(&mut input, left, stop);
        assert_eq!(hover(&mut input, 50.0), Event::PointerMove { x: 50.0, y: 39.0 });
        assert_eq!(hover(&mut input, 70.0), Event::PointerMove { x: 70.0, y: 40.0 });
    }

    #[test]
    fn navigation_ignores_hover_and_wheel_and_a_click_reveals_without_acting() {
        let light = style("lively", "liftsink", "flat", false);
        let area = Rect::new(20.0, 20.0, 100.0, 80.0);
        let point = (30.0, 40.0);
        let mut nav = Navigation::new("pointer navigation");
        nav.shown = Some(0);
        let hover = Event::PointerMove { x: point.0, y: point.1 };
        let wheel = Event::Wheel { dx: 0.0, dy: -120.0, precise: false };
        let press = Event::Press { x: point.0, y: point.1, button: Button::Left, clicks: 1 };
        let release = Event::Release { x: 0.0, y: 0.0, button: Button::Left };
        assert_eq!(nav.input(&hover, area, point, 1, light), NavigationInput::ClearHover);
        assert_eq!(nav.input(&wheel, area, point, 1, light), NavigationInput::Ignore);
        assert_eq!(nav.input(&wheel, area, (0.0, 0.0), 1, light), NavigationInput::Pass);
        assert_eq!(nav.input(&press, area, point, 1, light), NavigationInput::Reveal { area, swallow: Some(Button::Left) });
        let mut releases = NavigationReleases::default();
        releases.swallow(Button::Left);
        assert!(!releases.filter(&Event::Release { x: point.0, y: point.1, button: Button::Right }));
        assert!(!releases.filter(&Event::PressLost { button: Button::Left }));
        assert!(releases.filter(&release), "the matching release is consumed even outside the page");
        assert!(!releases.filter(&release));
        releases.swallow(Button::Left);
        assert!(!releases.filter(&press));
        assert!(!releases.filter(&release), "a new press owns its own release");
        assert!(nav.settling);
    }

    #[test]
    fn navigation_key_keeps_its_payload_and_the_next_frame_shows_the_page_at_rest() {
        use mdshared_ui::host::KeyPress;
        use mdshared_ui::keys::KeyName;
        let lively = style("lively", "liftsink", "flat", false);
        let none = style("none", "liftsink", "flat", false);
        let area = Rect::new(0.0, 0.0, 100.0, 80.0);
        let pointer = (40.0, 40.0);
        let key = Event::Key(KeyPress { name: Some(KeyName::Char('a')), mods: Default::default(), text: Some("a".into()), repeat: false });
        let mut nav = Navigation::new("key navigation");
        let mut bmp = Bitmap::new(100, 80);
        let mut gfx = Gfx::new();
        let mut anim = Animator::new();
        anim.set_policy(Policy::Always);
        let clock = ManualClock::new();
        let mut draw = |nav: &mut Navigation<usize>, page, ms| {
            clock.set(Duration::from_millis(ms));
            anim.begin_frame(clock.now());
            let frame = {
                let _scope = motion_scope(Some(&mut anim));
                let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
                nav.paint_background(&mut p, area, page, lively, |p| p.fill(area, LIGHT.page));
                let frame = nav.begin_content(&mut p, area);
                let stage = match frame {
                    NavigationFrame::Plain => "rest",
                    NavigationFrame::Outgoing { .. } => "outgoing",
                    _ => "other",
                };
                nav.finish_content(&mut p, frame);
                stage
            };
            anim.end_frame();
            frame
        };
        assert_eq!(draw(&mut nav, 0, 0), "rest");
        assert_eq!(nav.input(&key, area, pointer, 1, none), NavigationInput::Pass);
        assert_eq!(draw(&mut nav, 1, 1), "outgoing");
        let hover = Event::PointerMove { x: pointer.0, y: pointer.1 };
        assert_eq!(nav.input(&hover, area, pointer, 1, lively), NavigationInput::ClearHover);
        let deliver = match nav.input(&key, area, pointer, 1, lively) {
            NavigationInput::Reveal { area: reveal, swallow: None } if reveal == area => &key,
            decision => panic!("key must be delivered after revealing the page: {decision:?}"),
        };
        assert!(matches!(deliver, Event::Key(k) if k.text.as_deref() == Some("a")));
        assert_eq!(draw(&mut nav, 1, 2), "rest");
        assert_eq!(nav.input(&key, area, pointer, 1, lively), NavigationInput::Pass);
        assert_eq!(nav.input(&hover, area, pointer, 1, lively), NavigationInput::Pass);
        assert_eq!(draw(&mut nav, 2, 3), "outgoing");
        let click = Event::Press { x: pointer.0, y: pointer.1, button: Button::Left, clicks: 1 };
        assert_eq!(nav.input(&click, area, pointer, 2, lively), NavigationInput::Reveal { area, swallow: Some(Button::Left) });
        assert_eq!(draw(&mut nav, 2, 4), "rest");
        assert_eq!(nav.input(&click, area, pointer, 2, lively), NavigationInput::Pass);
    }

    /// A fresh animator on each paint makes this check sensitive to entrance travel and opacity.
    pub(crate) fn assert_instant_card<G: std::fmt::Debug + PartialEq>(
        name: &str, (w, h): (u32, u32), mut draw: impl FnMut(&mut Painter, Rect) -> G,
    ) {
        let mut gfx = Gfx::new();
        let clock = ManualClock::new();
        let mut frame = |motion| {
            let style = style(motion, "liftsink", "flat", false);
            let _style = style.scope();
            let mut anim = Animator::new();
            style.apply_motion_policy(&mut anim);
            anim.begin_frame(clock.now());
            let mut bitmap = Bitmap::new(w, h);
            let geometry = {
                let _motion = motion_scope(Some(&mut anim));
                let mut p = Painter::new(&mut bitmap, &mut gfx, 1.0);
                let window = Rect::new(0.0, 0.0, w as f32, h as f32);
                p.fill(window, rgb(0x243346));
                draw(&mut p, window)
            };
            (bitmap, geometry)
        };
        let (reference, final_geometry) = frame("none");
        let (lively, first_geometry) = frame("lively");
        assert_eq!(first_geometry, final_geometry, "{name} moved on its first frame");
        assert!(lively.pixels == reference.pixels, "{name} differs from the instant paint");
        assert!(lively.pixels.chunks_exact(4).any(|p| p[..3] != lively.pixels[..3]), "{name} painted no card");
        save_frame(name, &lively);
    }

    #[test]
    fn popup_fade_uses_the_chosen_duration_and_goes_idle() {
        for (choice, reduced, duration) in [
            ("none", false, 0), ("subtle", false, 160), ("lively", false, 340), ("lively", true, 0),
        ] {
            let style = style(choice, "liftsink", "flat", reduced);
            assert_eq!(style.duration(), Duration::from_millis(duration));
            let clock = ManualClock::new();
            let mut anim = Animator::new();
            anim.set_policy(Policy::Always);
            anim.set_max_step(Duration::from_secs(1));
            let id = Id::new("menu open");
            let mut frame = |ms| {
                clock.set(Duration::from_millis(ms));
                anim.begin_frame(clock.now());
                let pose = {
                    let _scope = motion_scope(Some(&mut anim));
                    style.entrance(id, true)
                };
                (pose, anim.end_frame())
            };
            let (first, deadline) = frame(0);
            if duration == 0 {
                assert_eq!(first, 1.0);
                assert!(deadline.is_none());
            } else {
                assert_eq!(first, 0.0);
                assert!(deadline.is_some());
                let (opacity, deadline) = frame(duration / 2);
                assert!(opacity > 0.0 && opacity < 1.0);
                assert!(deadline.is_some());
                assert!(frame(duration - 1).1.is_some());
                assert_eq!(frame(duration), (1.0, None));
                assert_eq!(frame(duration + 100), (1.0, None));
            }
        }
    }

    #[test]
    fn disabling_motion_midflight_settles_the_same_target_and_stops_busy_marks() {
        let animated = style("lively", "liftsink", "flat", false);
        for instant in [style("none", "liftsink", "flat", false), style("lively", "liftsink", "flat", true)] {
            let clock = ManualClock::new();
            let mut anim = Animator::new();
            let mut gfx = Gfx::new();
            let mut bmp = Bitmap::new(180, 48);
            let selected = Id::new("select a row");
            let popup = Id::new("keep this popup open");
            let mut draw = |at, style: Style, active| {
                clock.set(Duration::from_millis(at));
                style.apply_motion_policy(&mut anim);
                anim.begin_frame(clock.now());
                let (amount, entrance) = {
                    let _style = style.scope();
                    let _motion = motion_scope(Some(&mut anim));
                    let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
                    p.fill(Rect::new(0.0, 0.0, 180.0, 48.0), LIGHT.page);
                    busy_bar(&mut p, &LIGHT, Rect::new(34.0, 20.0, 120.0, 6.0), Id::new("busy bar"));
                    busy_spinner(&mut p, &LIGHT, 16.0, 23.0, 6.5, Id::new("busy spinner"));
                    (style.amount(selected, active), style.entrance(popup, active))
                };
                (amount, anim.end_frame(), bmp.pixels.clone(), entrance)
            };
            assert_eq!(draw(0, animated, false).0, 0.0);
            assert_eq!(draw(1, animated, true).0, 0.0);
            let (amount, deadline, _, opacity) = draw(41, animated, true);
            assert!(amount > 0.0 && amount < 1.0 && deadline.is_some());
            assert!(opacity > 0.0 && opacity < 1.0);
            let (amount, deadline, still, entrance) = draw(42, instant, true);
            assert_eq!((amount, deadline), (1.0, None));
            assert_eq!(entrance, 1.0);
            assert_eq!(draw(92, instant, true), (1.0, None, still, 1.0));
            let (amount, _, _, entrance) = draw(93, animated, true);
            assert_eq!((amount, entrance), (1.0, 1.0));
        }
    }

    #[test]
    fn acrylic_switch_keeps_the_outgoing_frame_before_the_background_clear() {
        use mdshared_ui::frost::{Key, mark};
        let clock = ManualClock::new();
        let mut anim = Animator::new();
        anim.set_policy(Policy::Always);
        anim.set_max_step(Duration::from_secs(1));
        let mut nav = Navigation::new("Acrylic page");
        let mut gfx = Gfx::new();
        let mut bmp = Bitmap::new(320, 128);
        let style = style("subtle", "liftsink", "flat", false);
        let ground = rgb(0xF0F0F0);
        let window = Rect::new(0.0, 0.0, 320.0, 128.0);
        let area = window.inset(12.0);
        let mut draw = |at, changed| {
            clock.set(Duration::from_millis(at));
            anim.begin_frame(clock.now());
            {
                let _motion = motion_scope(Some(&mut anim));
                let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
                p.set_frost_key(Some(Key::new(ground, 64)));
                nav.paint_background(&mut p, area, changed, style, |p| {
                    p.fill(window, ground);
                    let rect = p.dev_rect(window);
                    mark(p.bmp, rect);
                });
                let frame = nav.begin_content(&mut p, area);
                let (label, ink) = if changed { ("New page", rgb(0x0844FF)) } else { ("Outgoing page", rgb(0xFF1218)) };
                p.text(Face::Semibold, 18.0, 36.0, 56.0, label, ink, 250.0);
                nav.finish_content(&mut p, frame);
            }
            let _ = anim.end_frame();
            bmp.clone()
        };
        let before = draw(0, false);
        let first = draw(1, true);
        let middle = draw(24, true);
        let incoming = draw(109, true);
        let settled = draw(161, true);
        assert_eq!(first.pixels, before.pixels);
        assert!(middle.pixels != before.pixels && middle.pixels != settled.pixels);
        save_frame("acrylic-before", &before);
        // Allow for color fringes from subpixel text rasterization.
        let has_red = |bmp: &Bitmap| bmp.pixels.chunks_exact(4).any(|px| i16::from(px[2]) - i16::from(px[0]) > 24);
        let has_blue = |bmp: &Bitmap| bmp.pixels.chunks_exact(4).any(|px| i16::from(px[0]) - i16::from(px[2]) > 24);
        save_frame("acrylic-outgoing-23ms", &middle);
        save_frame("acrylic-incoming-108ms", &incoming);
        save_frame("acrylic-settled", &settled);
        assert!(has_red(&middle) && !has_blue(&middle), "outgoing color: red {}, blue {}", has_red(&middle), has_blue(&middle));
        assert!(has_blue(&incoming) && !has_red(&incoming), "incoming color: red {}, blue {}", has_red(&incoming), has_blue(&incoming));
    }

    #[test]
    fn offscreen_press_styles_and_finish_have_distinct_pixels() {
        let mut gfx = Gfx::new();
        let mut pressed = Vec::new();
        let area = Rect::new(0.0, 0.0, 380.0, 124.0);
        let button = Rect::new(40.0, 34.0, 135.0, 44.0);
        let id = Id::new("specimen button");
        for press in ["liftsink", "pressin", "fade", "faint"] {
            let style = style("lively", press, "soft", false);
            let clock = ManualClock::new();
            let mut anim = Animator::new();
            style.apply_motion_policy(&mut anim);
            anim.set_max_step(Duration::from_secs(1));
            let mut draw = |at, hovered, down| {
                clock.set(Duration::from_millis(at));
                anim.begin_frame(clock.now());
                let mut bmp = Bitmap::new(380, 124);
                {
                    let _style = style.scope();
                    let _motion = motion_scope(Some(&mut anim));
                    let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
                    p.fill(area, LIGHT.page);
                    button::draw_named(&mut p, &LIGHT, button, "Press feedback", button::Kind::Secondary,
                        button::Look { hovered, pressed: down, ..Default::default() }, id);
                }
                (bmp, anim.end_frame())
            };
            let (rest, _) = draw(0, false, false);
            let _ = draw(1, true, false);
            let (hover_mid, hovering) = draw(37, true, false);
            let (hover, _) = draw(350, true, false);
            let _ = draw(351, true, true);
            let (press_mid, pressing) = draw(387, true, true);
            let (end, idle) = draw(700, true, true);
            assert!(idle.is_none());
            assert!(rest.pixels != hover.pixels && hover.pixels != end.pixels, "{press}");
            if press == "faint" {
                // Faint is the immediate wash specified in v1.0.16.
                assert!(hovering.is_none() && pressing.is_none());
                assert_eq!(hover_mid.pixels, hover.pixels);
                assert_eq!(press_mid.pixels, end.pixels);
            } else {
                assert!(hovering.is_some() && pressing.is_some());
                assert!(hover_mid.pixels != rest.pixels && hover_mid.pixels != hover.pixels, "{press} hover");
                assert!(press_mid.pixels != hover.pixels && press_mid.pixels != end.pixels, "{press} press");
            }
            save_frame(&format!("press-{press}-hover-36ms"), &hover_mid);
            save_frame(&format!("press-{press}-down-36ms"), &press_mid);
            save_frame(&format!("press-{press}"), &end);
            assert!(!pressed.iter().any(|pixels| *pixels == end.pixels), "{press}");
            pressed.push(end.pixels);
        }
        let mut resting = Vec::new();
        for finish in ["flat", "soft"] {
            let _style = style("none", "liftsink", finish, false).scope();
            let mut bmp = Bitmap::new(380, 124);
            let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
            p.fill(area, LIGHT.page);
            card(&mut p, &LIGHT, Rect::new(20.0, 14.0, 334.0, 90.0), 8.0, LIGHT.pane, LIGHT.line);
            button::draw_named(&mut p, &LIGHT, button, "Scan", button::Kind::Primary, Default::default(), id);
            save_frame(&format!("finish-{finish}"), &bmp);
            resting.push(bmp.pixels);
        }
        assert_ne!(resting[0], resting[1]);
    }

    #[test]
    fn offscreen_frames_show_controls_and_navigation_in_flight() {
        use mdshared_ui::controls::checkbox::State as TickState;
        use mdshared_ui::menu::{Item, Menu};
        use mdshared_ui::segments::{Segment, UnderlineState};
        use mdshared_ui::table::RowState;
        let clock = ManualClock::new();
        let mut anim = Animator::new();
        anim.set_policy(Policy::Always);
        anim.set_max_step(Duration::from_secs(1));
        let mut gfx = Gfx::new();
        let mut bmp = Bitmap::new(620, 330);
        let pal = LIGHT;
        let _style = style("lively", "liftsink", "soft", false).scope();
        let id = Id::new("offscreen controls");
        let mut nav = Navigation::new("offscreen navigation");
        let mut menu = Menu::new(vec![Item::new(0, "File Name"), Item::new(1, "Modified"), Item::new(2, "Size")], 397.0, 129.0, false);
        let window = Rect::new(0.0, 0.0, 620.0, 330.0);
        let page = Rect::new(20.0, 173.0, 345.0, 128.0);
        let mut draw = |ms, changed: bool, highlight| {
            clock.set(Duration::from_millis(ms));
            anim.begin_frame(clock.now());
            {
                let _motion = motion_scope(Some(&mut anim));
                let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
                let style = Style::current();
                nav.paint_background(&mut p, page, changed, style, |p| p.fill(window, pal.page));
                style.draw_tabs(&mut p, &pal, Rect::new(24.0, 18.0, 355.0, 42.0),
                    &[Segment::new("Tree View"), Segment::new("Search")],
                    UnderlineState { selected: Some(usize::from(changed)), ..Default::default() }, id.with("tabs"));
                button::draw_icon_named(&mut p, &pal, Rect::new(24.0, 71.0, 98.0, 32.0), Some(mdshared_ui::glyph::SEARCH),
                    "Scan", button::Kind::Primary, button::Look { hovered: changed, ..Default::default() }, id.with("button"));
                choice_chip(&mut p, &pal, Rect::new(144.0, 73.0, 100.0, 28.0), &mdshared_ui::controls::chip::Chip::new("Type"),
                    ChoiceLook::default(), changed, true, id.with("chip"));
                with_anim(|anim| style.draw_switch(&mut p, &pal, Rect::new(265.0, 76.0, 43.0, 22.0), changed,
                    mdshared_ui::toggle::Look::default(), anim.map(|a| (a, id.with("switch")))));
                let row = Rect::new(24.0, 120.0, 341.0, 34.0);
                style.table_row(&mut p, &pal, row, id.with("row"), RowState { selected: changed, ..Default::default() });
                check::draw_named(&mut p, &pal, Rect::new(33.0, 127.0, 18.0, 18.0),
                    if changed { TickState::Checked } else { TickState::Unchecked }, check::Tick::new(changed), ChoiceLook::default(), id.with("tick"));
                p.text(Face::Ui, 13.0, 62.0, row.cy(), "Downloads", pal.text, row.w);
                card(&mut p, &pal, page, 8.0, pal.field, pal.line);
                let navigation = nav.begin_content(&mut p, page);
                p.text(Face::Semibold, 21.0, 42.0, 214.0, if changed { "Search results" } else { "Tree View" }, pal.text, 300.0);
                nav.finish_content(&mut p, navigation);
                if changed {
                    menu.hover = highlight;
                    super::menu(&mut p, &pal, &mut menu, window, id.with("menu"));
                }
            }
            let deadline = anim.end_frame();
            (bmp.clone(), deadline)
        };
        let (before, idle) = draw(0, false, None);
        assert!(idle.is_none());
        assert!(draw(1, true, None).1.is_some());
        let (mid, running) = draw(81, true, None);
        let (incoming, _) = draw(181, true, None);
        let (after, idle) = draw(341, true, None);
        assert!(running.is_some() && idle.is_none());
        let pixels_in = |bmp: &Bitmap, (x, y, w, h): (usize, usize, usize, usize)| {
            let stride = bmp.width as usize * 4;
            (y..y + h).flat_map(|y| bmp.pixels[y * stride + x * 4..y * stride + (x + w) * 4].iter().copied()).collect::<Vec<_>>()
        };
        for (widget, rect) in [
            ("tab underline", (38, 48, 160, 9)), ("chip selection", (144, 73, 100, 28)),
            ("Scan hover", (20, 66, 108, 44)),
            ("toggle", (264, 74, 46, 26)), ("tick box", (33, 127, 18, 18)),
            ("row selection", (175, 120, 185, 32)), ("page", (40, 185, 250, 67)),
            ("menu opening", (400, 130, 173, 102)),
        ] {
            let sampled = pixels_in(&mid, rect);
            assert!(sampled != pixels_in(&before, rect) && sampled != pixels_in(&after, rect), "{widget}");
        }
        for (name, bmp) in [("controls-before", &before), ("controls-80ms", &mid), ("controls-settled", &after)] {
            save_frame(name, bmp);
        }
        save_frame("controls-page-incoming-180ms", &incoming);
        assert!(draw(350, true, Some(1)).1.is_some());
        let (hover_mid, _) = draw(430, true, Some(1));
        let (hover_end, idle) = draw(690, true, Some(1));
        assert!(idle.is_none());
        let menu_row = (400, 171, 173, 23);
        let sampled = pixels_in(&hover_mid, menu_row);
        assert!(sampled != pixels_in(&after, menu_row) && sampled != pixels_in(&hover_end, menu_row));
        save_frame("menu-hover-80ms", &hover_mid);
        save_frame("menu-hover-settled", &hover_end);
    }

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
