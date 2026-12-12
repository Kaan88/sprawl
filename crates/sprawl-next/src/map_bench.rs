//! `--map-times <folder> <out-dir>`: the map's frame times in the window, for the port's
//! measurements. The window opens as always (behind the others with `MDSHARED_BACKGROUND=1`)
//! and writes no settings; the folder is scanned, and once the map has settled it is measured
//! in four phases:
//!
//! - idle: two seconds with nothing asked of the window (how many frames it draws);
//! - idle frames: 120 frames of the map's room drawn again with nothing in it changed;
//! - hovering: 300 frames, the pointer moved across the map one step each frame;
//! - rescan: the folder scanned again, every frame from the scan's start until the map has
//!   settled on the new tree (the live map, the scan panel, the finish wave).
//!
//! Each frame's work is timed on the loop's thread from the start of `App::draw` to
//! `App::presented` (the map's update and its Direct3D frame, the toolkit's drawing, the
//! present and the layers' work), with the time between frames. The window is captured with
//! `PrintWindow` (`PW_RENDERFULLCONTENT`, which takes the composition layer too) at rest and
//! while hovering, into `<out-dir>`, and the table is written there (`map-times.txt`) and on
//! the standard output. Then the window closes.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use mdshared_ui::gfx::Rect;
use mdshared_ui::host::{Cx, Event};

use crate::{Msg, Next, Source};

/// A run that has not ended by then stops (a frame that never came, a scan that never ended).
pub const DEADLINE: Duration = Duration::from_secs(180);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    /// The first scan is read and the map drawn.
    Load,
    /// The finish wave plays out.
    Settle,
    Idle,
    IdleFrames,
    Hover,
    Rescan,
    Done,
}

/// One frame: its work, the time since the frame before, the map's update and its Direct3D
/// frame (ms).
#[derive(Clone, Copy, Default)]
struct Sample {
    work: f64,
    interval: f64,
    update: f64,
    render: f64,
}

pub struct Bench {
    folder: PathBuf,
    out: PathBuf,
    phase: Phase,
    since: Instant,
    count: u32,
    pub draw_start: Option<Instant>,
    last_present: Option<Instant>,
    samples: Vec<Sample>,
    lines: Vec<String>,
    /// Frames presented during the idle phase.
    idle_frames: u32,
    /// The rescan has ended (its tree is on screen) at this time.
    rescan_ended: Option<Instant>,
    /// When the run began, and when each phase began since then (the table's first line).
    began: Instant,
    timeline: Vec<(Phase, f64)>,
}

impl Bench {
    pub fn new(folder: PathBuf, out: PathBuf) -> Bench {
        let _ = std::fs::create_dir_all(&out);
        Bench { folder, out, phase: Phase::Load, since: Instant::now(), count: 0, draw_start: None, last_present: None, samples: Vec::new(), lines: Vec::new(), idle_frames: 0, rescan_ended: None, began: Instant::now(), timeline: Vec::new() }
    }

    pub fn folder(&self) -> PathBuf {
        self.folder.clone()
    }

    fn enter(&mut self, phase: Phase) {
        self.timeline.push((phase, self.began.elapsed().as_secs_f64()));
        self.phase = phase;
        self.since = Instant::now();
        self.count = 0;
        self.samples.clear();
        self.last_present = None;
    }

    fn summary(&mut self, name: &str) {
        let n = self.samples.len();
        if n == 0 {
            self.lines.push(format!("{name}: no frames"));
            return;
        }
        let stat = |mut v: Vec<f64>| -> (f64, f64, f64, f64) {
            v.sort_by(|a, b| a.total_cmp(b));
            let pick = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
            let mean = v.iter().sum::<f64>() / v.len() as f64;
            (pick(0.5), pick(0.95), *v.last().unwrap(), mean)
        };
        let (w50, w95, wmax, wmean) = stat(self.samples.iter().map(|s| s.work).collect());
        let (i50, i95, _, _) = stat(self.samples.iter().skip(1).map(|s| s.interval).collect::<Vec<_>>().into_iter().chain(std::iter::once(0.0)).collect());
        let (u50, _, _, _) = stat(self.samples.iter().map(|s| s.update).collect());
        let (r50, r95, _, _) = stat(self.samples.iter().map(|s| s.render).collect());
        let secs = self.since.elapsed().as_secs_f64();
        self.lines.push(format!(
            "{name}: {n} frames in {secs:.2} s ({:.1} a second) | work median {w50:.2} ms, p95 {w95:.2}, max {wmax:.2}, mean {wmean:.2} | between frames median {i50:.2} ms, p95 {i95:.2} | map update median {u50:.2} ms | Direct3D frame median {r50:.2} ms, p95 {r95:.2}",
            n as f64 / secs
        ));
    }

    fn finish(&self) {
        let when: Vec<String> = self.timeline.iter().map(|(p, t)| format!("{p:?} {t:.2} s")).collect();
        let text = format!("phases began: {}\n", when.join(", ")) + &self.lines.join("\n");
        println!("{text}");
        let _ = std::fs::write(self.out.join("map-times.txt"), text + "\n");
    }
}

impl Next {
    /// After each frame of a `--map-times` run: the frame timed, and the run moved on.
    pub(crate) fn bench_presented(&mut self, cx: &mut Cx<'_, Msg>) {
        let Some(mut b) = self.bench.take() else { return };
        let now = Instant::now();
        let measuring = matches!(b.phase, Phase::IdleFrames | Phase::Hover | Phase::Rescan);
        if let Some(start) = b.draw_start.take() {
            if b.phase == Phase::Idle {
                b.idle_frames += 1;
            }
            if measuring {
                let (update, render) = self.page.map.times.as_mut().and_then(|t| t.pop()).unwrap_or((0.0, 0.0));
                let interval = b.last_present.map_or(0.0, |l| (now - l).as_secs_f64() * 1000.0);
                b.samples.push(Sample { work: (now - start).as_secs_f64() * 1000.0, interval, update, render });
                b.last_present = Some(now);
            }
        }
        if let Some(t) = &mut self.page.map.times {
            t.clear();
        }
        let (w, h) = cx.size();
        let l = self.page.lay(w, h);
        let room = Rect::new(l.map_bar.x, l.map_bar.y, l.map_bar.w, l.map_bar.h + l.map.h);
        match b.phase {
            Phase::Load => {
                let ready = self.page.tree.is_some() && self.page.header.job.is_none() && self.page.map.drawn_once && !self.page.map.waiting();
                if ready {
                    b.enter(Phase::Settle);
                }
                cx.request_redraw(room);
            }
            Phase::Settle => {
                if b.since.elapsed() > Duration::from_secs(4) {
                    capture(cx, &b.out.join("window-treemap.png"));
                    b.enter(Phase::Idle);
                    b.idle_frames = 0;
                    cx.timer_at("bench", cx.now() + Duration::from_secs(2));
                } else {
                    // frames until the four seconds are up, though the map may be still by then
                    cx.request_redraw(room);
                }
            }
            Phase::Idle => {}
            Phase::IdleFrames => {
                b.count += 1;
                if b.count >= 120 {
                    b.summary("idle frames (the map's room drawn again, nothing changed)");
                    b.enter(Phase::Hover);
                }
                cx.request_redraw(room);
            }
            Phase::Hover => {
                b.count += 1;
                let slot = l.map.inset(1.0);
                // across the map and back, slowly, through its middle
                let t = (b.count as f32 / 150.0) % 2.0;
                let f = if t < 1.0 { t } else { 2.0 - t };
                let x = slot.x + slot.w * (0.05 + 0.9 * f);
                let y = slot.y + slot.h * (0.45 + 0.1 * (b.count as f32 * 0.05).sin());
                self.pointer = (x, y);
                self.map_event_to_host(cx, &Event::PointerMove { x, y });
                cx.request_redraw(room);
                if b.count == 150 {
                    capture(cx, &b.out.join("window-hover.png"));
                }
                if b.count >= 300 {
                    b.summary("hovering (the pointer moved over the map every frame)");
                    self.map_event_to_host(cx, &Event::PointerLeave);
                    b.enter(Phase::Rescan);
                    b.rescan_ended = None;
                    let folder = b.folder();
                    self.start_scan(cx, Source::Folder(folder));
                }
            }
            Phase::Rescan => {
                if self.page.header.job.is_none() && b.rescan_ended.is_none() {
                    b.rescan_ended = Some(now);
                }
                let settled = b.rescan_ended.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) && self.page.map.drawn_once;
                if settled {
                    let scan = b.rescan_ended.map_or(0.0, |t| (t - b.since).as_secs_f64());
                    b.summary(&format!("rescan (from Scan until the map settled; the scan itself {scan:.2} s)"));
                    capture(cx, &b.out.join("window-after-rescan.png"));
                    b.enter(Phase::Done);
                    b.finish();
                    self.exit_window(cx);
                } else {
                    cx.request_redraw(room);
                }
            }
            Phase::Done => {}
        }
        self.bench = Some(b);
    }

    /// The idle phase's two seconds are over, or the run's deadline ([`DEADLINE`]) has come
    /// before it ended: what was measured is written, with the phase it stopped in.
    pub(crate) fn bench_timer(&mut self, cx: &mut Cx<'_, Msg>, name: &str) {
        let Some(b) = &mut self.bench else { return };
        if name == "bench-deadline" {
            if b.phase != Phase::Done {
                let phase = b.phase;
                let m = &self.page.map;
                let state = format!("a tree {}, a scan running {}, the map drawn {}, waiting {}, a layer {}", self.page.tree.is_some(), self.page.header.job.is_some(), m.drawn_once, m.waiting(), m.layer.is_some());
                b.lines.push(format!("stopped: the run was still in {phase:?} after {} s ({state})", DEADLINE.as_secs()));
                b.finish();
                b.phase = Phase::Done;
                self.exit_window(cx);
            }
            return;
        }
        if b.phase == Phase::Idle {
            let n = b.idle_frames;
            let secs = b.since.elapsed().as_secs_f64();
            b.lines.push(format!("idle: {n} frames drawn in {secs:.2} s with nothing asked of the window"));
            b.enter(Phase::IdleFrames);
            cx.request_redraw_all();
        }
    }
}

/// The window's picture as the compositor shows it (`PrintWindow` with `PW_RENDERFULLCONTENT`,
/// the composition layer included), written as a PNG.
fn capture(cx: &Cx<'_, Msg>, out: &std::path::Path) {
    let Some(hwnd) = crate::winicon::hwnd(cx.window()) else { return };
    #[repr(C)]
    struct RectW {
        l: i32,
        t: i32,
        r: i32,
        b: i32,
    }
    #[repr(C)]
    struct Info {
        size: u32,
        w: i32,
        h: i32,
        planes: u16,
        bits: u16,
        compression: u32,
        image: u32,
        xppm: i32,
        yppm: i32,
        used: u32,
        important: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetClientRect(h: isize, r: *mut RectW) -> i32;
        fn GetDC(h: isize) -> isize;
        fn ReleaseDC(h: isize, dc: isize) -> i32;
        fn PrintWindow(h: isize, dc: isize, flags: u32) -> i32;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(dc: isize) -> isize;
        fn CreateCompatibleBitmap(dc: isize, w: i32, h: i32) -> isize;
        fn SelectObject(dc: isize, o: isize) -> isize;
        fn DeleteObject(o: isize) -> i32;
        fn DeleteDC(dc: isize) -> i32;
        fn GetDIBits(dc: isize, bmp: isize, start: u32, lines: u32, bits: *mut u8, info: *mut Info, usage: u32) -> i32;
    }
    // SAFETY: plain GDI calls on this process's own window and objects made here, each let go
    // of before the function returns.
    unsafe {
        let mut r = RectW { l: 0, t: 0, r: 0, b: 0 };
        GetClientRect(hwnd, &mut r);
        let (w, h) = (r.r - r.l, r.b - r.t);
        if w <= 0 || h <= 0 {
            return;
        }
        let screen = GetDC(0);
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(dc, bmp);
        // PW_CLIENTONLY | PW_RENDERFULLCONTENT
        let ok = PrintWindow(hwnd, dc, 1 | 2) != 0;
        SelectObject(dc, old);
        let mut info = Info { size: std::mem::size_of::<Info>() as u32, w, h: -h, planes: 1, bits: 32, compression: 0, image: 0, xppm: 0, yppm: 0, used: 0, important: 0 };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let got = GetDIBits(dc, bmp, 0, h as u32, px.as_mut_ptr(), &mut info, 0);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(0, screen);
        if !ok || got == 0 {
            return;
        }
        for q in px.as_chunks_mut::<4>().0 {
            q.swap(0, 2);
            q[3] = 255;
        }
        let _ = std::fs::write(out, sprawl_map::paint::png(w as u32, h as u32, &px));
    }
}
