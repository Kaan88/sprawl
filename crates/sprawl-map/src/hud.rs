//! The scan panel over the map while a scan runs, without its window: a block map of how far
//! the read has got, live counters, a throughput sparkline and the biggest file types racing
//! each other. [`Hud::step`] moves it on by a frame and says what to show; the front end draws
//! it (XAML in the WinUI front end, the toolkit's painter in the port). Moved from the WinUI
//! front end's `hud.rs`, its rules unchanged.

use std::collections::VecDeque;

use sprawl_shell::format::{size, thousands};

use crate::paint;

/// What the scanner reports while it runs.
#[derive(Default, Clone)]
pub struct Live {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    /// 0..1 when the total is known (MFT read), else None.
    pub fraction: Option<f64>,
    /// Sizes so far of the scanned folder's direct children.
    pub top: Vec<(String, u64)>,
    /// (extension, bytes, files), biggest first.
    pub by_ext: Vec<(String, u64, u64)>,
    pub method: &'static str,
    pub phase: &'static str,
}

impl Live {
    /// What a scan's progress says now.
    pub fn of(progress: &sprawl_core::Progress) -> Live {
        let s = progress.snapshot();
        Live { files: s.files, folders: s.folders, bytes: s.bytes, fraction: s.fraction, top: s.top, by_ext: s.by_ext, method: s.method.label(), phase: s.phase }
    }
}

const CELLS_X: usize = 60;
const CELLS_Y: usize = 7;
/// The block map and sparkline's picture, in pixels (shown stretched to the panel's width and
/// 76 DIPs high).
pub const BMP_W: usize = 604;
pub const BMP_H: usize = 150;
pub const LANES: usize = 6;
/// A lane's height, DIPs: the race's lanes are this far apart.
pub const LANE_H: f32 = 22.0;

struct Lane {
    ext: Option<String>,
    y: f32,
    vel: f32,
    width: f32,
}

pub struct Hud {
    opacity: f32,
    cells: Vec<Option<(u8, u8, u8)>>,
    rates: VecDeque<f32>,
    last_items: u64,
    since_sample: f32,
    since_bitmap: f32,
    time: f32,
    lanes: Vec<Lane>,
    /// Used space of the volume, to estimate progress when the scanner can't tell.
    pub expected_bytes: u64,
}

impl Default for Hud {
    fn default() -> Self {
        Hud {
            opacity: 0.0,
            cells: vec![None; CELLS_X * CELLS_Y],
            rates: VecDeque::new(),
            last_items: 0,
            since_sample: 0.0,
            since_bitmap: 1.0,
            time: 0.0,
            lanes: (0..LANES).map(|_| Lane { ext: None, y: (LANES * 22) as f32, vel: 0.0, width: 0.0 }).collect(),
            expected_bytes: 0,
        }
    }
}

/// A lane of the race as it stands this frame.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneShown {
    /// Its top inside the race, DIPs.
    pub y: f32,
    /// Its bar's width, DIPs.
    pub width: f32,
    /// ".mp4", or "(none)".
    pub name: String,
    pub value: String,
    pub colour: (u8, u8, u8),
}

/// What the panel shows this frame, while a scan runs.
pub struct Shown {
    /// "62%".
    pub pct: String,
    pub files: String,
    pub folders: String,
    pub bytes: String,
    pub rate: String,
    /// "READING  ·  FILE TABLE".
    pub method: String,
    /// A new picture of the block map and the sparkline (premultiplied BGRA, [`BMP_W`] by
    /// [`BMP_H`]), at most 30 times a second; None: the last one stands.
    pub bitmap: Option<Vec<u8>>,
    /// Each lane, None when it has no type now (hidden).
    pub lanes: Vec<Option<LaneShown>>,
}

fn fill(px: &mut [u8], x0: i32, y0: i32, x1: i32, y1: i32, c: (u8, u8, u8), a: f32) {
    for y in y0.max(0)..y1.min(BMP_H as i32) {
        for x in x0.max(0)..x1.min(BMP_W as i32) {
            let i = (y as usize * BMP_W + x as usize) * 4;
            // premultiplied BGRA, blended over what's there
            let inv = 1.0 - a;
            px[i] = (c.2 as f32 * a + px[i] as f32 * inv) as u8;
            px[i + 1] = (c.1 as f32 * a + px[i + 1] as f32 * inv) as u8;
            px[i + 2] = (c.0 as f32 * a + px[i + 2] as f32 * inv) as u8;
            px[i + 3] = (255.0 * a + px[i + 3] as f32 * inv) as u8;
        }
    }
}

impl Hud {
    pub fn reset(&mut self, expected_bytes: u64) {
        *self = Hud { expected_bytes, ..Default::default() };
    }

    /// How much of the panel shows, 0 (hidden) to 1: it fades in when a scan starts and out
    /// when it ends.
    pub fn opacity(&self) -> f32 {
        self.opacity
    }

    /// Moves the panel on by `dt` seconds. `live` is the scan's report (None: no scan runs);
    /// `room(k)` the width of lane `k`'s row in DIPs (0 when not known). Answers whether the
    /// opacity moved or is above 0 (the front end sets it), and what to show while a scan runs.
    pub fn step(&mut self, dt: f32, live: Option<&Live>, room: &dyn Fn(usize) -> f32) -> (bool, Option<Shown>) {
        let target = if live.is_some() { 1.0 } else { 0.0 };
        self.time += dt;
        let before = self.opacity;
        self.opacity += (target - self.opacity) * (dt * 6.0).min(1.0);
        if (self.opacity - target).abs() < 0.01 {
            self.opacity = target;
        }
        let fade = self.opacity != before || self.opacity > 0.0;
        let pulse = (self.time * 14.0).sin().abs();
        (fade, live.map(|live| self.sample(dt, live, room, Some(pulse))))
    }

    /// Updates the scan data. The front end supplies an animated pulse amount or None for a
    /// stationary panel. Counters and the throughput samples follow the scan in either mode.
    pub fn sample(&mut self, dt: f32, live: &Live, room: &dyn Fn(usize) -> f32, pulse: Option<f32>) -> Shown {
        let h = self;
        // progress estimate
        let fraction = live.fraction.unwrap_or_else(|| {
            if h.expected_bytes > 0 {
                (live.bytes as f64 / h.expected_bytes as f64).min(0.99)
            } else {
                1.0 - (-(live.files as f64) / 250_000.0).exp()
            }
        });
        let items = live.files + live.folders;
        h.since_sample += dt;
        if h.since_sample >= 0.1 {
            let rate = (items.saturating_sub(h.last_items)) as f32 / h.since_sample;
            h.rates.push_back(rate);
            if h.rates.len() > 90 {
                h.rates.pop_front();
            }
            h.last_items = items;
            h.since_sample = 0.0;
        }
        let pct = format!("{:.0}%", fraction * 100.0);
        let files = thousands(live.files);
        let folders = thousands(live.folders);
        let bytes = size(live.bytes);
        let rate = thousands(h.rates.back().copied().unwrap_or(0.0) as u64);
        let method = if live.phase.is_empty() { live.method.to_uppercase() } else { format!("{}  ·  {}", live.method.to_uppercase(), live.phase.to_uppercase()) };

        // colour of the cells read since the last frame: the biggest file type right now
        let lead = live.by_ext.first().map(|_| paint::colour(0)).unwrap_or((76, 194, 255));
        let done = ((fraction * (CELLS_X * CELLS_Y) as f64) as usize).min(CELLS_X * CELLS_Y);
        let rank_colour = |k: usize| paint::colour(k);
        for i in 0..done {
            if h.cells[i].is_none() {
                // pick a type weighted by size so the map's colours mirror what's being found
                let total: u64 = live.by_ext.iter().take(12).map(|e| e.1).sum::<u64>().max(1);
                let mut t = ((i as u64).wrapping_mul(2654435761) % 1000) * total / 1000;
                let mut col = lead;
                for (k, e) in live.by_ext.iter().take(12).enumerate() {
                    if t < e.1 {
                        col = rank_colour(k);
                        break;
                    }
                    t -= e.1;
                }
                h.cells[i] = Some(col);
            }
        }

        h.since_bitmap += dt;
        let mut bitmap = None;
        if pulse.is_none() || h.since_bitmap >= 1.0 / 30.0 {
            h.since_bitmap = 0.0;
            let mut px = vec![0u8; BMP_W * BMP_H * 4];
            let map_h = 84.0;
            let (cw, ch) = (BMP_W as f32 / CELLS_X as f32, map_h / CELLS_Y as f32);
            for i in 0..CELLS_X * CELLS_Y {
                let (x, y) = ((i % CELLS_X) as f32 * cw, (i / CELLS_X) as f32 * ch);
                let (c, a) = match h.cells[i] {
                    Some(c) => (c, 0.9),
                    None if i == done => ((255, 255, 255), 0.45 + 0.45 * pulse.unwrap_or(0.5)),
                    None => ((255, 255, 255), 0.07),
                };
                fill(&mut px, (x + 1.0) as i32, (y + 1.0) as i32, (x + cw - 1.0) as i32, (y + ch - 1.0) as i32, c, a);
            }
            // sparkline
            let top = map_h + 14.0;
            let sh = BMP_H as f32 - top - 2.0;
            let max = h.rates.iter().copied().fold(1.0f32, f32::max) * 1.15;
            let n = h.rates.len();
            if n > 1 {
                let pts: Vec<(f32, f32)> =
                    h.rates.iter().enumerate().map(|(i, &v)| (i as f32 / 89.0 * BMP_W as f32, top + sh - v / max * sh)).collect();
                for x in 0..BMP_W {
                    let fx = x as f32 / BMP_W as f32 * 89.0;
                    let k = fx.floor() as usize;
                    if k + 1 >= n {
                        break;
                    }
                    let t = fx - k as f32;
                    let y = pts[k].1 + (pts[k + 1].1 - pts[k].1) * t;
                    for yy in (y as i32)..(top + sh) as i32 {
                        let a = 0.32 * (1.0 - (yy as f32 - y) / sh).max(0.0);
                        fill(&mut px, x as i32, yy, x as i32 + 1, yy + 1, (76, 194, 255), a);
                    }
                    fill(&mut px, x as i32, y as i32 - 1, x as i32 + 1, y as i32 + 2, (120, 214, 255), 1.0);
                }
                let (lx, ly) = pts[n - 1];
                fill(&mut px, lx as i32 - 3, ly as i32 - 3, lx as i32 + 3, ly as i32 + 3, (255, 255, 255), 1.0);
            }
            bitmap = Some(px);
        }

        // file-type race
        let top: Vec<&(String, u64, u64)> = live.by_ext.iter().take(LANES).collect();
        let max = top.first().map(|e| e.1).unwrap_or(1).max(1);
        // keep lanes with their extension where possible
        for lane in h.lanes.iter_mut() {
            if lane.ext.as_ref().is_some_and(|x| !top.iter().any(|e| &e.0 == x)) {
                lane.ext = None;
            }
        }
        for e in &top {
            if !h.lanes.iter().any(|l| l.ext.as_ref() == Some(&e.0)) {
                if let Some(free) = h.lanes.iter_mut().find(|l| l.ext.is_none()) {
                    free.ext = Some(e.0.clone());
                    free.y = (LANES * 22) as f32;
                    free.width = 0.0;
                }
            }
        }
        let mut lanes = Vec::with_capacity(LANES);
        let step = dt.min(0.05);
        for (k, lane) in h.lanes.iter_mut().enumerate() {
            let Some(ext) = lane.ext.clone() else {
                lanes.push(None);
                continue;
            };
            let rank = top.iter().position(|e| e.0 == ext).unwrap_or(LANES);
            let e = top[rank.min(top.len() - 1)];
            let ty = rank as f32 * 22.0;
            // the bar's column (the lane less the 56 px name, the 70 px value and two 8 px
            // gaps): a fixed 170 px was wider than a narrow panel's column, which cut the
            // biggest bar's rounded end off square
            let room = room(k) - 56.0 - 70.0 - 16.0;
            let room = if room > 0.0 { room.min(170.0) } else { 170.0 };
            let tw = (e.1 as f32 / max as f32) * room;
            if pulse.is_some() {
                lane.vel += ((ty - lane.y) * 160.0 - lane.vel * 18.0) * step;
                lane.y += lane.vel * step;
                lane.width += (tw - lane.width) * (step * 8.0).min(1.0);
            } else {
                lane.y = ty;
                lane.vel = 0.0;
                lane.width = tw;
            }
            let name = if ext == "(none)" { "(none)".to_string() } else { format!(".{ext}") };
            lanes.push(Some(LaneShown { y: lane.y, width: lane.width.max(2.0), name, value: size(e.1), colour: rank_colour(rank) }));
        }
        Shown { pct, files, folders, bytes, rate, method, bitmap, lanes }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_static_sample_stops_the_pulse_and_snaps_the_file_types_into_place() {
        let mut h = Hud::default();
        let live = Live {
            fraction: Some(0.2),
            by_ext: vec![("mp4".into(), 900_000, 3), ("dll".into(), 450_000, 9)],
            ..Default::default()
        };
        let room = |_| 312.0;
        let animated = h.sample(0.04, &live, &room, Some(1.0));
        let first = h.sample(0.0, &live, &room, None);
        let later = h.sample(0.04, &live, &room, None);
        let positions = |shown: &Shown| shown.lanes.iter().flatten().map(|lane| (lane.y, lane.width)).collect::<Vec<_>>();
        assert_ne!(positions(&animated), positions(&first));
        assert_eq!(positions(&first), [(0.0, 170.0), (22.0, 85.0)]);
        assert_eq!(positions(&later), positions(&first));
        assert_ne!(animated.bitmap, first.bitmap);
        assert_eq!(first.bitmap, later.bitmap);
    }

    #[test]
    fn the_panel_fades_in_with_a_scan_and_out_after_it() {
        let mut h = Hud::default();
        let live = Live { files: 1000, folders: 10, bytes: 1 << 20, by_ext: vec![("mp4".into(), 900_000, 3), ("dll".into(), 100_000, 9)], method: "Reading", ..Default::default() };
        let mut shown = None;
        for _ in 0..60 {
            shown = h.step(1.0 / 60.0, Some(&live), &|_| 300.0).1;
        }
        assert_eq!(h.opacity(), 1.0);
        let s = shown.unwrap();
        assert_eq!((s.files.as_str(), s.folders.as_str(), s.method.as_str()), ("1,000", "10", "READING"));
        let lanes: Vec<&LaneShown> = s.lanes.iter().flatten().collect();
        assert_eq!(lanes.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), [".mp4", ".dll"]);
        assert!(lanes[0].width > lanes[1].width, "the bigger type's bar is the longer");
        for _ in 0..60 {
            h.step(1.0 / 60.0, None, &|_| 300.0);
        }
        assert_eq!(h.opacity(), 0.0);
    }
}
