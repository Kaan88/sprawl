//! The glass overlay shown over the treemap while a scan runs: a block map of how far the read
//! has got, live counters, a throughput sparkline and the biggest file types racing each other.

use windows_core::{Interface, HSTRING};

use crate::bindings::Microsoft::UI::Xaml::Controls::{Border, Image, TextBlock};
use crate::bindings::Microsoft::UI::Xaml::Media::{Brush, ImageSource, SolidColorBrush};
use crate::bindings::Microsoft::UI::Xaml::{FrameworkElement, Thickness, UIElement, Visibility};
use crate::bindings::Windows::UI::Color;
use crate::state::{find, State};
use crate::app;

/// What the scanner reports while it runs (sprawl-map's).
pub(crate) use sprawl_map::hud::{Live, BMP_H, BMP_W, LANES};

/// The panel's model (sprawl-map's) and the XAML it is shown with.
#[derive(Default)]
pub(crate) struct Hud {
    model: sprawl_map::hud::Hud,
    elements: Option<Elements>,
}

struct Elements {
    hud: UIElement,
    image: Image,
    pct: TextBlock,
    files: TextBlock,
    folders: TextBlock,
    bytes: TextBlock,
    rate: TextBlock,
    method: TextBlock,
    lanes: Vec<(FrameworkElement, TextBlock, Border, TextBlock)>,
}

impl Hud {
    /// The page was made again (the theme changed): its controls are looked up again.
    pub(crate) fn restyle(&mut self) {
        self.elements = None;
    }

    pub(crate) fn reset(&mut self, expected_bytes: u64) {
        self.model.reset(expected_bytes);
    }
}

pub(crate) fn brush(c: (u8, u8, u8)) -> Option<Brush> {
    let b = SolidColorBrush::new().ok()?;
    b.SetColor(Color { A: 255, R: c.0, G: c.1, B: c.2 }).ok()?;
    b.cast().ok()
}

impl State {
    fn hud_elements(&mut self) -> bool {
        if self.hud.elements.is_some() {
            return true;
        }
        let r = &self.root;
        let els = (|| -> windows_core::Result<Elements> {
            let mut lanes = Vec::new();
            for k in 0..LANES {
                lanes.push((
                    find::<FrameworkElement>(r, &format!("Lane{k}"))?,
                    find::<TextBlock>(r, &format!("Lane{k}Name"))?,
                    find::<Border>(r, &format!("Lane{k}Bar"))?,
                    find::<TextBlock>(r, &format!("Lane{k}Val"))?,
                ));
            }
            Ok(Elements {
                hud: find(r, "Hud")?,
                image: find(r, "HudImage")?,
                pct: find(r, "HudPct")?,
                files: find(r, "HudFiles")?,
                folders: find(r, "HudFolders")?,
                bytes: find(r, "HudBytes")?,
                rate: find(r, "HudRate")?,
                method: find(r, "HudMethod")?,
                lanes,
            })
        })();
        match els {
            Ok(e) => {
                self.hud.elements = Some(e);
                true
            }
            Err(e) => {
                eprintln!("hud: {e:?}");
                false
            }
        }
    }

    pub(crate) fn hud_frame(&mut self, dt: f32) {
        if !self.hud_elements() {
            return;
        }
        let live = self.job.as_ref().map(|j| j.live());
        let h = &mut self.hud;
        let els = h.elements.as_ref().unwrap();
        // the bar's column is the lane's own width (sprawl-map's `Hud::step`)
        let room = |k: usize| els.lanes.get(k).and_then(|l| l.0.ActualWidth().ok()).map_or(0.0, |w| w as f32);
        let (fade, shown) = h.model.step(dt, live.as_ref(), &room);
        if fade {
            let o = h.model.opacity();
            let _ = els.hud.SetOpacity(o as f64);
            let _ = els.hud.SetVisibility(if o > 0.0 { Visibility::Visible } else { Visibility::Collapsed });
        }
        let Some(shown) = shown else { return };
        let set = |t: &TextBlock, s: String| {
            let _ = t.SetText(&HSTRING::from(s));
        };
        set(&els.pct, shown.pct);
        set(&els.files, shown.files);
        set(&els.folders, shown.folders);
        set(&els.bytes, shown.bytes);
        set(&els.rate, shown.rate);
        set(&els.method, shown.method);
        if let Some(px) = shown.bitmap {
            if let Ok(bmp) = app::bitmap(BMP_W, BMP_H, &px) {
                if let Ok(src) = bmp.cast::<ImageSource>() {
                    let _ = els.image.SetSource(&src);
                }
            }
        }
        for (k, lane) in shown.lanes.into_iter().enumerate() {
            let (fe, name, bar, val) = &els.lanes[k];
            let Some(lane) = lane else {
                let _ = fe.SetOpacity(0.0);
                continue;
            };
            let _ = fe.SetOpacity(1.0);
            let _ = fe.SetMargin(Thickness { Left: 0.0, Top: lane.y as f64, Right: 0.0, Bottom: 0.0 });
            let _ = name.SetText(&HSTRING::from(lane.name));
            let _ = val.SetText(&HSTRING::from(lane.value));
            let _ = bar.SetWidth(lane.width as f64);
            if let Some(b) = brush(lane.colour) {
                let _ = bar.SetBackground(&b);
            }
        }
    }
}
