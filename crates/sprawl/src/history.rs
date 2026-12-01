//! Scan history on the map: saving a snapshot after each scan, and the History panel whose
//! slider steps through earlier snapshots. Tiles take the size they had then and are coloured
//! by what changed since the snapshot before (red grew, blue shrank, cyan new). At "Now" the
//! colours show what changed since the previous scan. Play steps through them all.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use sprawl_advisor::history::{self, Entry};
use sprawl_core::{local_time, Tree, ROOT};

use crate::bindings::Microsoft::UI::Xaml::Controls::Primitives::RangeBase;
use crate::bindings::Microsoft::UI::Xaml::{UIElement, Visibility};
use crate::state::{find, text, State};

const STEP: Duration = Duration::from_millis(1400);

pub(crate) struct Hist {
    pub entries: Vec<Entry>,
    /// 0..entries.len(); entries.len() is "now".
    pub pos: usize,
    cache: HashMap<usize, Snap>,
    /// Sizes shown (None: as scanned) and the baseline the colours compare against.
    pub display: Option<Rc<Vec<u64>>>,
    pub base: Option<Rc<Vec<u64>>>,
    /// Their real old sizes where those differ from the map's (see [`Snap::real`]).
    display_real: Option<Rc<HashMap<usize, u64>>>,
    base_real: Option<Rc<HashMap<usize, u64>>>,
    /// Snapshots taken off the slider because they couldn't be read (said in the panel).
    unreadable: usize,
    pub playing: bool,
    next: Instant,
    /// `State::tree_gen` it was opened for.
    gen: u64,
    /// Snapshots being read and laid over the tree on a worker: (index, sizes) as each is done,
    /// `None` for one whose chain can't be read. Reading one is seconds on a big drive, which
    /// froze the window on every slider step.
    job: Option<std::sync::mpsc::Receiver<(usize, Option<(history::Then, bool)>)>>,
    /// The position on screen (`pos` may be ahead of it while its snapshot is read).
    shown: Option<usize>,
}

/// One snapshot held against the tree on screen.
#[derive(Clone)]
struct Snap {
    /// Each node's size then, made of its parts still here: what the map lays out.
    laid: Rc<Vec<u64>>,
    /// Folders whose real size then differs from `laid` (they held things that are gone now):
    /// their real size, for the words. The rest are as laid.
    real: Rc<HashMap<usize, u64>>,
    /// A folders-only snapshot that the filter on screen couldn't be applied to.
    unfiltered: bool,
}

/// A save that failed on its worker, for the next frame to say (Astra R10).
static SAVE_FAILED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// How many snapshots' sizes are kept (each is 8 bytes a node: about 25 MB for a full C:).
const KEEP: usize = 6;

pub(crate) fn xaml() -> &'static str {
    r##"
    <Border x:Name="HistPanel" HorizontalAlignment="Left" VerticalAlignment="Bottom" Margin="14" Width="440" CornerRadius="{$rc10}" Padding="16,12,16,12" BorderBrush="{$line2}" BorderThickness="1" Background="{$popup}" Visibility="Collapsed">
      <StackPanel Spacing="4">
        <Grid>
          <StackPanel Orientation="Horizontal" Spacing="8"><FontIcon Glyph="&#xE81C;" FontSize="{$fs14}" Foreground="{$link}"/><TextBlock Text="History" FontSize="{$fs13}" FontWeight="SemiBold" VerticalAlignment="Center"/></StackPanel>
          <Button x:Name="HistClose" AutomationProperties.Name="Close History" HorizontalAlignment="Right" Padding="6" Background="Transparent" BorderThickness="0"><FontIcon Glyph="&#xE711;" FontSize="{$fs12}"/></Button>
        </Grid>
        <TextBlock x:Name="HistWhen" Text="Now" FontSize="{$fs18}" FontWeight="SemiBold"/>
        <TextBlock x:Name="HistInfo" Text=" " FontSize="{$fs12}" Foreground="{$text2}" TextWrapping="Wrap"/>
        <Grid ColumnSpacing="10" Margin="0,4,0,0">
          <Grid.ColumnDefinitions><ColumnDefinition Width="Auto"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions>
          <Button x:Name="HistPlay" AutomationProperties.Name="Play the history" VerticalAlignment="Center" ToolTipService.ToolTip="Play through the history"><FontIcon x:Name="HistPlayIcon" Glyph="&#xE768;" FontSize="{$fs13}"/></Button>
          <Slider x:Name="HistSlider" Grid.Column="1" Minimum="0" Maximum="1" Value="1" StepFrequency="1" TickFrequency="1" TickPlacement="Outside" SnapsTo="Ticks" VerticalAlignment="Center"/>
        </Grid>
        <TextBlock x:Name="HistGrew" Text=" " FontSize="{$fs12}" Foreground="{$rest}" TextWrapping="Wrap"/>
        <HyperlinkButton x:Name="HistGrowth" Content="What grew, and when the drive fills: Advisor &gt; Growth" FontSize="{$fs12}" Padding="0"/>
        <StackPanel Orientation="Horizontal" Spacing="14" Margin="0,4,0,0">
          <StackPanel Orientation="Horizontal" Spacing="5"><Border Width="10" Height="10" CornerRadius="{$rc2}" Background="#FFFF5A45"/><TextBlock Text="grew" FontSize="{$fs12}" Foreground="{$label}"/></StackPanel>
          <StackPanel Orientation="Horizontal" Spacing="5"><Border Width="10" Height="10" CornerRadius="{$rc2}" Background="#FF4A8CFF"/><TextBlock Text="shrank" FontSize="{$fs12}" Foreground="{$label}"/></StackPanel>
          <StackPanel Orientation="Horizontal" Spacing="5"><Border Width="10" Height="10" CornerRadius="{$rc2}" Background="#FF2AD9FF"/><TextBlock Text="new" FontSize="{$fs12}" Foreground="{$label}"/></StackPanel>
          <StackPanel Orientation="Horizontal" Spacing="5"><Border Width="10" Height="10" CornerRadius="{$rc2}" Background="#FF3A3F4C"/><TextBlock Text="unchanged" FontSize="{$fs12}" Foreground="{$label}"/></StackPanel>
        </StackPanel>
      </StackPanel>
    </Border>"##
}

/// "+1.2 GB" / "−300 MB"
fn signed(v: i128) -> String {
    let s = crate::format::size(v.unsigned_abs() as u64);
    if v >= 0 {
        format!("+{s}")
    } else {
        format!("\u{2212}{s}")
    }
}

fn ago(t: SystemTime) -> String {
    let s = SystemTime::now().duration_since(t).map(|d| d.as_secs()).unwrap_or(0);
    match s {
        0..=89 => "just now".into(),
        90..=5399 => format!("{} minutes ago", (s + 30) / 60),
        5400..=129_599 => format!("{} hours ago", (s + 1800) / 3600),
        _ => format!("{} days ago", (s + 43_200) / 86_400),
    }
}

/// Colour for a tile that went from `then` to `now` bytes.
pub(crate) fn change_colour(then: u64, now: u64) -> [f32; 3] {
    if then == 0 && now > 0 {
        return [0.12, 0.80, 1.0];
    }
    if now == 0 && then > 0 {
        return [0.25, 0.35, 0.75];
    }
    let g = ((now.max(1) as f64) / (then.max(1) as f64)).ln();
    let t = (g.abs() / 4f64.ln()).min(1.0).sqrt() as f32;
    if g > 0.005 {
        [0.42 + 0.58 * t, 0.18 + 0.12 * t, 0.16 + 0.06 * t]
    } else if g < -0.005 {
        [0.14 + 0.06 * t, 0.24 + 0.24 * t, 0.48 + 0.52 * t]
    } else {
        [0.21, 0.23, 0.28]
    }
}

impl State {
    /// After a scan: encode its snapshots on this thread (fast) and write them on another.
    pub(crate) fn save_snapshot(&mut self) {
        if self.shot.is_some() || self.settings.bool("snapshots") != Some(true) {
            return;
        }
        let Some(t) = &self.tree else { return };
        if t.method == sprawl_core::ScanMethod::Csv || t.nodes[ROOT].name == sprawl_core::MULTIPLE || self.full_tree.is_some() {
            return;
        }
        let Some(base) = history::base_dir() else { return };
        // encoded on the worker too: a big scan takes seconds to encode
        let (t, taken) = (t.clone(), self.scan_taken);
        std::thread::spawn(move || {
            let pending = history::prepare(&t, taken, true);
            drop(t);
            let policy = history::Retention::load();
            if !policy.enabled { return; }
            // The save has released History's store lock before any diagnostic is written.
            let said = match pending.save_retained(&base, policy) {
                Ok(report) => report.warning(),
                Err(e) => Some(format!("History couldn't save this scan: {e}")),
            };
            if let Some(said) = said {
                eprintln!("snapshot: {said}");
                *SAVE_FAILED.lock().unwrap_or_else(|e| e.into_inner()) = Some(said);
            }
        });
    }

    pub(crate) fn hist_toggle(&mut self) {
        if self.hist.is_some() {
            self.hist_close();
            return;
        }
        // the history plays on the treemap
        if self.map.views.kind.is_some() {
            self.set_view_kind(None);
            self.command("ModeMap");
        }
        let Some(t) = &self.tree else {
            text(&self.root, "FootLeft", "Scan something first: the history shows how it changed between scans.");
            return;
        };
        let Some(base) = history::base_dir() else { return };
        let me = self.scan_taken - Duration::from_secs(2);
        let entries: Vec<Entry> = history::covering(&base, &t.path_of(ROOT)).into_iter().filter(|e| e.taken < me).collect();
        if entries.is_empty() {
            let off = self.settings.bool("snapshots") != Some(true);
            text(
                &self.root,
                "FootLeft",
                if off {
                    "Scan history is off (Options > Settings > History)."
                } else {
                    "No earlier scans of this folder yet. Each scan is saved, so the next one can be compared with this one."
                },
            );
            return;
        }
        let n = entries.len();
        self.hist = Some(Hist { entries, pos: n, cache: HashMap::new(), display: None, base: None, display_real: None, base_real: None, unreadable: 0, playing: false, next: Instant::now(), gen: self.tree_gen, job: None, shown: None });
        if let Ok(s) = find::<RangeBase>(&self.root, "HistSlider") {
            let _ = s.SetMaximum(n as f64);
            let _ = s.SetValue(n as f64);
        }
        if let Ok(p) = find::<UIElement>(&self.root, "HistPanel") {
            let _ = p.SetVisibility(Visibility::Visible);
        }
        self.hist_seek(n);
    }

    pub(crate) fn hist_close(&mut self) {
        if self.hist.take().is_some() {
            if let Ok(p) = find::<UIElement>(&self.root, "HistPanel") {
                let _ = p.SetVisibility(Visibility::Collapsed);
            }
            self.render_map();
        }
    }

    /// The snapshots position `pos` needs (its own, and the one before for the colours), and
    /// while playing the next one too, so the step after is ready when it is due.
    fn hist_needs(h: &Hist, pos: usize) -> Vec<usize> {
        let n = h.entries.len();
        let mut v = Vec::new();
        if pos < n {
            v.push(pos);
        }
        if pos > 0 && pos - 1 < n {
            v.push(pos - 1);
        }
        if h.playing && pos + 1 < n {
            v.push(pos + 1);
        }
        v
    }

    /// Start reading what `pos` needs and the cache lacks, unless a read is running (its end
    /// starts the next for wherever the slider is by then: a drag reads only where it stops).
    fn hist_fetch(&mut self) {
        let Some(t) = self.tree.clone() else { return };
        // a filtered tree is held against old snapshots filtered the same way: the words then
        // compare like with like (review of R02: a filtered root against the whole old one
        // read as everything else having gone)
        let filter = if self.full_tree.is_some() { self.filter.clone() } else { String::new() };
        let Some(h) = self.hist.as_mut() else { return };
        if h.job.is_some() {
            return;
        }
        let want: Vec<(usize, Entry)> = Self::hist_needs(h, h.pos).into_iter().filter(|i| !h.cache.contains_key(i)).map(|i| (i, h.entries[i].clone())).collect();
        if want.is_empty() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (i, e) in want {
                // a snapshot whose chain can't be read (a damaged file) is reported as none:
                // the slider leaves it out instead of showing a map of nothing
                let w = match history::load(&e) {
                    // the map's projection, and each folder's real size then
                    Ok(old) => {
                        let (then, filtered) = snap_against(&t, &old, &filter);
                        Some((history::Then { found: Vec::new(), ..then }, filtered))
                    }
                    Err(err) => {
                        eprintln!("history: {err}");
                        None
                    }
                };
                if tx.send((i, w)).is_err() {
                    return;
                }
            }
        });
        h.job = Some(rx);
    }

    /// Each frame: snapshots read on the worker go into the cache, and the position wanted is
    /// shown as soon as what it needs is there. A snapshot whose chain can't be read (a damaged
    /// file) is taken off the slider, with the deltas built on it, silently.
    fn hist_poll(&mut self) {
        let mut got: Vec<(usize, Option<(history::Then, bool)>)> = Vec::new();
        if let Some(h) = self.hist.as_mut() {
            if let Some(rx) = &h.job {
                loop {
                    match rx.try_recv() {
                        Ok(item) => got.push(item),
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            h.job = None;
                            break;
                        }
                    }
                }
            }
        }
        for (i, w) in got {
            match w {
                Some(w) => {
                    let Some(h) = self.hist.as_mut() else { return };
                    let (w, filtered) = w;
                    h.cache.insert(i, Snap { laid: Rc::new(w.laid), real: Rc::new(w.real), unfiltered: !filtered });
                    // keep the neighbours of where we are (what it needs is within one step)
                    let pos = h.pos;
                    while h.cache.len() > KEEP {
                        let Some(&far) = h.cache.keys().max_by_key(|&&k| k.abs_diff(pos)) else { break };
                        h.cache.remove(&far);
                    }
                }
                None => self.hist_drop(i),
            }
        }
        let Some(h) = self.hist.as_ref() else { return };
        let pos = h.pos;
        if h.shown != Some(pos) && Self::hist_needs(h, pos).iter().take(2).all(|i| h.cache.contains_key(i)) {
            self.hist_show(pos);
        }
        self.hist_fetch();
    }

    /// Leave a snapshot that couldn't be read off the slider, and the deltas built on it: the
    /// rest still plays, and the panel's line says how many were left out.
    fn hist_drop(&mut self, bad: usize) {
        let alive = {
            let Some(h) = self.hist.as_mut() else { return };
            if bad >= h.entries.len() { return; }
            let kill = history::dependents(&h.entries, bad);
            h.unreadable += kill.iter().filter(|&&k| k < h.entries.len()).count();
            for &k in kill.iter().rev() {
                if k < h.entries.len() {
                    h.entries.remove(k);
                }
            }
            // what the worker still holds is for positions that no longer exist
            h.job = None;
            h.cache.clear();
            h.shown = None;
            h.display = None;
            h.base = None;
            h.display_real = None;
            h.base_real = None;
            let n = h.entries.len();
            h.pos = h.pos.min(n);
            n
        };
        if alive == 0 {
            let lost = self.hist.as_ref().map_or(0, |h| h.unreadable);
            self.hist_close();
            text(&self.root, "FootLeft", &unreadable_line(lost, true));
            return;
        }
        let pos = self.hist.as_ref().map_or(0, |h| h.pos);
        if let Ok(s) = find::<RangeBase>(&self.root, "HistSlider") {
            let _ = s.SetMaximum(alive as f64);
            if s.Value().map(|v| v.round() as usize) != Ok(pos) {
                let _ = s.SetValue(pos as f64);
            }
        }
        self.hist_seek(pos);
    }

    /// Go to position `pos` (0..=entries, the last is now). Shown at once when its snapshots
    /// are read already; otherwise the map stays on the last one shown until they are.
    pub(crate) fn hist_seek(&mut self, pos: usize) {
        let Some(h) = &mut self.hist else { return };
        if self.tree.is_none() || self.tree_gen != h.gen {
            self.hist_close();
            return;
        }
        let n = h.entries.len();
        let pos = pos.min(n);
        h.pos = pos;
        let ready = Self::hist_needs(h, pos).iter().take(2).all(|i| h.cache.contains_key(i));
        if ready {
            self.hist_show(pos);
        } else {
            let when = format!("{} ({})", ago(h.entries[pos.min(n - 1)].taken), local_time(h.entries[pos.min(n - 1)].taken));
            text(&self.root, "HistWhen", &when);
            text(&self.root, "HistInfo", "Reading that scan from History...");
            if let Ok(s) = find::<RangeBase>(&self.root, "HistSlider") {
                if s.Value().map(|v| v.round() as usize) != Ok(pos) {
                    let _ = s.SetValue(pos as f64);
                }
            }
        }
        self.hist_fetch();
    }

    /// Show position `pos`, whose snapshots are in the cache.
    fn hist_show(&mut self, pos: usize) {
        let Some(h) = &mut self.hist else { return };
        let n = h.entries.len();
        let display_snap = if pos < n { h.cache.get(&pos).cloned() } else { None };
        let base_snap = if pos > 0 { h.cache.get(&(pos - 1)).cloned() } else { None };
        // a folders-only scan can't be filtered: said, not compared (review round 2)
        let light_at = if display_snap.as_ref().is_some_and(|s| s.unfiltered) {
            Some(pos)
        } else if base_snap.as_ref().is_some_and(|s| s.unfiltered) {
            pos.checked_sub(1)
        } else {
            None
        };
        let unfiltered = light_at.is_some();
        let light_when = light_at.and_then(|i| h.entries.get(i)).map(|e| local_time(e.taken));
        let display = display_snap.as_ref().map(|s| s.laid.clone());
        let base = base_snap.as_ref().map(|s| s.laid.clone());
        h.shown = Some(pos);
        crate::state::timing(&format!("History shows {pos} of {n}"), std::time::Instant::now());
        // the next step of a time-lapse counts from when this one is on screen
        h.next = Instant::now() + STEP;
        h.display = display.clone();
        h.base = base.clone();
        h.display_real = display_snap.map(|s| s.real);
        h.base_real = base_snap.as_ref().map(|s| s.real.clone());
        let unreadable = h.unreadable;
        let when = if pos == n { "Now".to_string() } else { format!("{} ({})", ago(h.entries[pos].taken), local_time(h.entries[pos].taken)) };
        let prev = (pos > 0).then(|| h.entries[pos - 1].taken);
        text(&self.root, "HistWhen", &when);
        if let Ok(s) = find::<RangeBase>(&self.root, "HistSlider") {
            if s.Value().map(|v| v.round() as usize) != Ok(pos) {
                let _ = s.SetValue(pos as f64); // ValueChanged sees pos unchanged and does nothing
            }
        }

        let t = self.tree.as_ref().unwrap();
        let h = self.hist.as_ref().unwrap();
        // the map's sizes, and the real ones for the words: a folder found by path weighed what
        // its snapshot says, whatever of it is gone now (Astra R02)
        let now_laid = |k: usize| display.as_ref().map_or(t.nodes[k].size, |d| d[k]);
        let now_real = |k: usize| h.display_real.as_ref().and_then(|r| r.get(&k).copied()).unwrap_or_else(|| now_laid(k));
        let base_real = |k: usize| base.as_ref().map_or(0, |b| h.base_real.as_ref().and_then(|r| r.get(&k).copied()).unwrap_or(b[k]));
        let mut info = match (&base, prev) {
            _ if unfiltered => unfiltered_line(light_when.as_deref().unwrap_or("")),
            (Some(b), Some(p)) => {
                let total = now_real(ROOT) as i128 - base_real(ROOT) as i128;
                let here = now_laid(ROOT) as i128 - b[ROOT] as i128;
                change_line(total, here, &ago(p), n)
            }
            _ => format!("The oldest snapshot. {} in all; move right or press play.", n),
        };
        if unreadable > 0 {
            info = format!("{info} {}", unreadable_line(unreadable, false));
        }
        text(&self.root, "HistInfo", &info);
        text(&self.root, "HistGrew", &base.as_ref().filter(|_| !unfiltered).map(|_| grew_most(t, self.map_root, &now_real, &base_real)).unwrap_or_default());
        self.render_map();
    }

    pub(crate) fn hist_play(&mut self) {
        let Some(h) = &mut self.hist else { return };
        h.playing = !h.playing;
        let restart = h.playing && h.pos >= h.entries.len();
        h.next = Instant::now() + STEP;
        let playing = h.playing;
        text(&self.root, "HistPlayIcon", "");
        if let Ok(i) = find::<crate::bindings::Microsoft::UI::Xaml::Controls::FontIcon>(&self.root, "HistPlayIcon") {
            let _ = i.SetGlyph(&(if playing { "\u{E769}" } else { "\u{E768}" }).into());
        }
        if restart {
            self.hist_set_slider(0);
        }
    }

    /// Go to `pos` from code (Play). Not through the slider's ValueChanged: from inside a
    /// handler or a frame that never arrives (the state is borrowed already), which is why Play
    /// moved one step and stopped.
    fn hist_set_slider(&mut self, pos: usize) {
        self.hist_seek(pos);
    }

    /// Called each frame: snapshots read meanwhile, and the time-lapse's next step once the
    /// one before has been on screen for a while.
    pub(crate) fn hist_tick(&mut self) {
        // a snapshot save that failed on its worker: said once, in the footer
        if let Some(said) = SAVE_FAILED.lock().unwrap_or_else(|e| e.into_inner()).take() {
            text(&self.root, "FootLeft", &said);
        }
        self.hist_poll();
        let Some(h) = &mut self.hist else { return };
        if !h.playing || h.shown != Some(h.pos) || Instant::now() < h.next {
            return;
        }
        h.next = Instant::now() + STEP;
        let next = h.pos + 1;
        let end = h.entries.len();
        if next >= end {
            h.playing = false;
            if let Ok(i) = find::<crate::bindings::Microsoft::UI::Xaml::Controls::FontIcon>(&self.root, "HistPlayIcon") {
                let _ = i.SetGlyph(&"\u{E768}".into());
            }
        }
        self.hist_set_slider(next.min(end));
    }

    /// Weight and colour overrides for the layout, when the panel is open.
    pub(crate) fn hist_view(&self) -> Option<(Option<Rc<Vec<u64>>>, Option<Rc<Vec<u64>>>)> {
        self.hist.as_ref().map(|h| (h.display.clone(), h.base.clone()))
    }
}

/// `cur` (the tree on screen, filtered by `filter` when that isn't empty) against the old
/// snapshot `old`, filtered by the same pattern first, so the totals and what is gone are of
/// what the filter lets through then and now.
///
/// A folders-only snapshot names no files, so a filter can't be applied to it (filtering it
/// would drop every folder's file total and read as all of it new): the second value is then
/// false, and the map lays the tree out as it is now, unchanged, instead of comparing.
fn snap_against(cur: &Tree, old: &Tree, filter: &str) -> (history::Then, bool) {
    if filter.trim().is_empty() {
        (history::then(cur, old), true)
    } else if history::folders_only(old) {
        let laid: Vec<u64> = cur.nodes.iter().map(|n| n.size).collect();
        (history::Then { laid, ..Default::default() }, false)
    } else {
        (history::then(cur, &sprawl_core::filter_tree(old, filter.trim())), true)
    }
}

/// The panel's line: the real change, and when part of it is in things not in the tree now
/// (removed, moved out of view, renamed), how much is in what is still here and how much in those.
fn change_line(total: i128, here: i128, ago: &str, n: usize) -> String {
    let all = format!(" \u{00B7} {} snapshot{} in all", n, if n == 1 { "" } else { "s" });
    let gone = total - here;
    if gone == 0 {
        return format!("{} since the scan {ago}{all}", signed(total));
    }
    format!("{} since the scan {ago}: {} in what is here now, {} in things no longer here{all}", signed(total), signed(here), signed(gone))
}

/// The panel's line for a filter on screen and a folders-only scan of `when`.
fn unfiltered_line(when: &str) -> String {
    format!("History kept only folder totals for the scan of {when}, so the filter can't be applied to it. Clear the filter to compare.")
}

/// "2 snapshots couldn't be read and were left out." (`none_left`: History had nothing else).
fn unreadable_line(n: usize, none_left: bool) -> String {
    let (count, verb) = if n == 1 { ("1 snapshot".to_string(), "was") } else { (format!("{n} snapshots"), "were") };
    if none_left {
        format!("History couldn't read its earlier scans of this folder ({count} {verb} damaged or in use).")
    } else {
        format!("{count} couldn't be read and {verb} left out.")
    }
}

/// Follow the growth down from `root` while one folder holds most of it. Sizes are real: a
/// folder's old size includes what it held then that is gone now.
fn grew_most(t: &Tree, root: usize, now: &dyn Fn(usize) -> u64, base: &dyn Fn(usize) -> u64) -> String {
    let delta = |k: usize| now(k) as i128 - base(k) as i128;
    let total = delta(root);
    if total <= 0 {
        let shrank: i128 = -total;
        return if shrank > 0 { format!("Shrank overall by {}", crate::format::size(shrank as u64)) } else { "No change in size".into() };
    }
    let mut n = root;
    loop {
        let best = t.nodes[n].children.iter().copied().filter(|&c| t.nodes[c].is_dir).max_by_key(|&c| delta(c));
        match best {
            Some(c) if delta(c) * 10 >= delta(n) * 6 && delta(c) > 0 => n = c,
            _ => break,
        }
    }
    if n == root {
        return format!("Grew {} spread over many folders", signed(total));
    }
    let rel = t.path_of(n);
    let base_path = t.path_of(root);
    let shown = rel.strip_prefix(&base_path).map(|p| p.display().to_string()).unwrap_or_else(|_| rel.display().to_string());
    format!("Grew most: {} ({} of {})", shown, signed(delta(n)), signed(total))
}

#[cfg(test)]
mod tests {
    use super::{change_line, grew_most, unreadable_line};
    use sprawl_core::{Node, Tree};

    /// root \ a (a\x), b
    fn tree() -> Tree {
        let node = |name: &str, parent: Option<usize>, children: Vec<usize>| Node { name: name.into(), is_dir: true, parent, children, ..Default::default() };
        Tree { volumes: Vec::new(), root_path: r"C:\Data".into(), nodes: vec![node("Data", None, vec![1, 2]), node("a", Some(0), vec![3]), node("b", Some(0), Vec::new()), node("x", Some(1), Vec::new())], errors: 0, method: sprawl_core::ScanMethod::Walk }
    }

    /// Astra R02: 200 GB removed and 10 GB grown is -190 GB, said with both parts.
    #[test]
    fn the_line_says_the_real_change_and_what_is_gone() {
        let gb = 1i128 << 30;
        let line = change_line(-190 * gb, 10 * gb, "1 day ago", 3);
        assert!(line.starts_with("\u{2212}190"), "{line}");
        assert!(line.contains("+10") && line.contains("in what is here now") && line.contains("\u{2212}200") && line.contains("no longer here"), "{line}");
        // nothing gone: the short line
        assert_eq!(change_line(5 * gb, 5 * gb, "1 day ago", 1), format!("+{} since the scan 1 day ago \u{00B7} 1 snapshot in all", crate::format::size(5 << 30)));
        assert!(unreadable_line(2, false).starts_with("2 snapshots couldn't be read"));
        assert!(unreadable_line(1, true).contains("1 snapshot was"));
    }

    /// Review blocker: History on a filtered tree compares it with the old snapshot filtered the
    /// same way. Before, a `*.log` view against the whole old tree read as everything else gone.
    #[test]
    fn a_filtered_tree_is_held_against_a_filtered_snapshot() {
        let dir = std::env::temp_dir().join(format!("sprawl-hist-filter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        std::fs::create_dir_all(dir.join("big")).unwrap();
        std::fs::write(dir.join("logs").join("a.log"), vec![1u8; 5000]).unwrap();
        std::fs::write(dir.join("big").join("x.bin"), vec![1u8; 90_000]).unwrap();
        let old = sprawl_core::scan(&dir, |_| {}).unwrap();
        std::fs::write(dir.join("logs").join("b.log"), vec![1u8; 5000]).unwrap();
        let now = sprawl_core::scan(&dir, |_| {}).unwrap();
        let shown = sprawl_core::filter_tree(&now, "*.log");
        let (then, filtered) = super::snap_against(&shown, &old, "*.log");
        assert!(filtered);
        assert_eq!(then.total(), 5000, "the old *.log total, not the whole old folder");
        assert_eq!(then.gone(), 0, "nothing that matches was removed");
        let change = shown.nodes[sprawl_core::ROOT].size as i128 - then.total() as i128;
        assert_eq!(change, 5000);
        // unfiltered, the same as before
        assert_eq!(super::snap_against(&now, &old, "").0.total(), 95_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review round 2: a filter on a folders-only snapshot read History's saved file and found
    /// every `<files>` total dropped, so the old total was 0 and all of it looked new. That
    /// scan is said not to be filterable, and the map shows no change.
    #[test]
    fn a_folders_only_snapshot_is_not_filtered() {
        use sprawl_advisor::history;
        let dir = std::env::temp_dir().join(format!("sprawl-hist-light-filter-{}", std::process::id()));
        let (snaps, data) = (dir.join("snaps"), dir.join("data"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(data.join("logs")).unwrap();
        std::fs::write(data.join("logs").join("a.log"), vec![1u8; 5000]).unwrap();
        std::fs::write(data.join("x.bin"), vec![1u8; 9000]).unwrap();
        let old = sprawl_core::scan(&data, |_| {}).unwrap();
        history::prepare(&old, std::time::SystemTime::now() - std::time::Duration::from_secs(86_400), false).save(&snaps, 1 << 30).unwrap();
        let saved = history::load(&history::list(&snaps)[0]).unwrap();
        assert!(history::folders_only(&saved));
        std::fs::write(data.join("logs").join("b.log"), vec![1u8; 5000]).unwrap();
        let shown = sprawl_core::filter_tree(&sprawl_core::scan(&data, |_| {}).unwrap(), "*.log");
        let (then, filtered) = super::snap_against(&shown, &saved, "*.log");
        assert!(!filtered, "said, not compared");
        assert_eq!(then.laid[sprawl_core::ROOT], shown.nodes[sprawl_core::ROOT].size, "no change on the map, not all of it new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Per folder, the real old size: `a` lost 50 and `a\x` grew 20, so `a` shrank and the
    /// whole grew by `b`'s 30; a folder that grew while another shrank is still named.
    #[test]
    fn grew_most_uses_real_old_sizes() {
        let t = tree();
        let now = |k: usize| [130u64, 70, 60, 70][k];
        let then = |k: usize| [100u64, 100, 30, 50][k];
        assert_eq!(grew_most(&t, 0, &now, &then), format!("Grew most: b (+{} of +{})", crate::format::size(30), crate::format::size(30)));
        // b grew 60 while a lost 59 (review: it read "spread over many folders")
        let now = |k: usize| [101u64, 41, 60, 41][k];
        let then = |k: usize| [100u64, 100, 0, 100][k];
        assert!(grew_most(&t, 0, &now, &then).starts_with("Grew most: b"), "{}", grew_most(&t, 0, &now, &then));
    }
}
