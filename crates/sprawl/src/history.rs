//! Scan history on the map: saving a snapshot after each scan, and the History panel whose
//! slider steps through earlier snapshots. Tiles take the size they had then and are coloured
//! by what changed since the snapshot before (red grew, blue shrank, cyan new). At "Now" the
//! colours show what changed since the previous scan. Play steps through them all.

use sprawl_advisor::history;
use sprawl_core::ROOT;

pub(crate) use crate::history_logic::{change_colour, Hist};
use crate::history_logic::{earlier_entries, unreadable_line, HistSizes};
#[cfg(test)]
use crate::history_logic::snap_against;

use crate::bindings::Microsoft::UI::Xaml::Controls::Primitives::RangeBase;
use crate::bindings::Microsoft::UI::Xaml::{UIElement, Visibility};
use crate::state::{find, text, State};

/// A save that failed on its worker, for the next frame to say (Astra R10).
static SAVE_FAILED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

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
        let entries = earlier_entries(&base, t, self.scan_taken);
        if entries.is_empty() {
            let off = self.settings.bool("snapshots") != Some(true);
            text(
                &self.root,
                "FootLeft",
                crate::history_logic::no_earlier_scans(off),
            );
            return;
        }
        let n = entries.len();
        self.hist = Some(Hist::new(entries, self.tree_gen));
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

    /// Start reading what `pos` needs and the cache lacks, unless a read is running (its end
    /// starts the next for wherever the slider is by then: a drag reads only where it stops).
    fn hist_fetch(&mut self) {
        let Some(t) = self.tree.clone() else { return };
        // a filtered tree is held against old snapshots filtered the same way: the words then
        // compare like with like (review of R02: a filtered root against the whole old one
        // read as everything else having gone)
        let filter = if self.full_tree.is_some() { self.filter.clone() } else { String::new() };
        let Some(h) = self.hist.as_mut() else { return };
        h.hist_fetch(t, filter);
    }

    /// Each frame: snapshots read on the worker go into the cache, and the position wanted is
    /// shown as soon as what it needs is there. A snapshot whose chain can't be read (a damaged
    /// file) is taken off the slider, with the deltas built on it, silently.
    fn hist_poll(&mut self) {
        let got = self.hist.as_mut().map_or_else(Vec::new, Hist::hist_receive);
        for (i, w) in got {
            match w {
                Some(w) => {
                    let Some(h) = self.hist.as_mut() else { return };
                    h.hist_cache(i, w);
                }
                None => self.hist_drop(i),
            }
        }
        let Some(h) = self.hist.as_ref() else { return };
        let pos = h.position();
        if h.shown_ready(pos) {
            self.hist_show(pos);
        }
        self.hist_fetch();
    }

    /// Leave a snapshot that couldn't be read off the slider, and the deltas built on it: the
    /// rest still plays, and the panel's line says how many were left out.
    fn hist_drop(&mut self, bad: usize) {
        let Some(h) = self.hist.as_mut() else { return };
        let Some(alive) = h.hist_drop(bad) else { return };
        if alive == 0 {
            let lost = self.hist.as_ref().map_or(0, Hist::unreadable_count);
            self.hist_close();
            text(&self.root, "FootLeft", &unreadable_line(lost, true));
            return;
        }
        let pos = self.hist.as_ref().map_or(0, Hist::position);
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
        if self.tree.is_none() || self.tree_gen != h.generation() {
            self.hist_close();
            return;
        }
        let (pos, ready) = h.hist_seek(pos);
        if ready {
            self.hist_show(pos);
        } else {
            let when = h.reading_when(pos);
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
        let (when, shown) = h.hist_show(pos, crate::state::timing);
        text(&self.root, "HistWhen", &when);
        if let Ok(s) = find::<RangeBase>(&self.root, "HistSlider") {
            if s.Value().map(|v| v.round() as usize) != Ok(pos) {
                let _ = s.SetValue(pos as f64); // ValueChanged sees pos unchanged and does nothing
            }
        }

        let t = self.tree.as_ref().unwrap();
        let h = self.hist.as_ref().unwrap();
        let grew = shown.details(t, h, self.map_root, |info| text(&self.root, "HistInfo", info));
        text(&self.root, "HistGrew", &grew);
        self.render_map();
    }

    pub(crate) fn hist_play(&mut self) {
        let Some(h) = &mut self.hist else { return };
        let (playing, restart) = h.hist_play();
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
        let Some((next, ended)) = h.hist_tick() else { return };
        if ended {
            if let Ok(i) = find::<crate::bindings::Microsoft::UI::Xaml::Controls::FontIcon>(&self.root, "HistPlayIcon") {
                let _ = i.SetGlyph(&"\u{E768}".into());
            }
        }
        self.hist_set_slider(next);
    }

    /// Weight and colour overrides for the layout, when the panel is open.
    pub(crate) fn hist_view(&self) -> Option<HistSizes> {
        self.hist.as_ref().map(Hist::hist_view)
    }
}

#[cfg(test)]
mod tests {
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
}
