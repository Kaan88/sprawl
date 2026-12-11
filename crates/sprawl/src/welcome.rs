//! What the window shows before anything is scanned: the drives, with how full they are and
//! when each was last scanned, the folders scanned recently, and a way to pick a folder.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sprawl_shell::welcome;

use windows_core::Interface;

use crate::bindings::Microsoft::UI::Xaml::Controls::Border;
use crate::bindings::Microsoft::UI::Xaml::Controls::Primitives::ButtonBase;
use crate::bindings::Microsoft::UI::Xaml::{FrameworkElement, UIElement, Visibility};
use crate::state::{find, keep, load, with, State};
use crate::ui;

/// The welcome page: the whole workspace (tables, map bar and map) until something is scanned.
pub(crate) fn xaml() -> &'static str {
    r##"<Border x:Name="Welcome" Grid.Row="4" Grid.RowSpan="3" Margin="12,0,12,0" CornerRadius="{$rc8}" BorderBrush="{$line1}" BorderThickness="1" Background="{$surface2}" Visibility="Collapsed"/>"##
}

pub(crate) fn tree_hint() -> &'static str {
    r##"<TextBlock x:Name="TreeHint" Grid.Row="2" Visibility="Collapsed" IsHitTestVisible="False" HorizontalAlignment="Center" VerticalAlignment="Center" TextAlignment="Center" FontSize="{$fs13}" Foreground="{$faint}" Text="Folders show up here, biggest first.&#x0a;Click one to find it on the map below."/>"##
}

/// "Folders show up here" under the welcome page; never over Search's results.
pub(crate) fn tree_hint_shown(st: &State, on: bool) {
    if let Ok(e) = find::<UIElement>(&st.root, "TreeHint") {
        let _ = e.SetVisibility(if on { Visibility::Visible } else { Visibility::Collapsed });
    }
}

pub(crate) fn types_hint() -> &'static str {
    r##"<TextBlock x:Name="TypesHint" Grid.Row="1" Visibility="Collapsed" IsHitTestVisible="False" HorizontalAlignment="Center" VerticalAlignment="Center" TextAlignment="Center" FontSize="{$fs13}" Foreground="{$faint}" Text="File types show up here.&#x0a;Click one to light up its files."/>"##
}

impl State {
    /// The welcome takes the workspace: nothing scanned, and a table view open.
    pub(crate) fn welcome_page(&self) -> bool {
        self.welcome == Some(true) && matches!(self.view, crate::state::View::Tree | crate::state::View::Files)
    }

    /// Shows the welcome while nothing is scanned or scanning, and hides it after.
    pub(crate) fn welcome_frame(&mut self) {
        let want = self.tree.is_none() && self.job.is_none();
        if self.welcome == Some(want) {
            return;
        }
        self.welcome = Some(want);
        if want {
            self.welcome_build();
            // the header's usage bar is sized before the layout knows its width: size it again
            if let Some(d) = self.drives.first().cloned() {
                self.update_header(std::path::Path::new(&d));
            }
        }
        // over the tables (Tree and File view): the Advisor, Search and About keep their pages
        let page = want && self.welcome_page();
        for (n, on) in [("Welcome", page), ("Panes", !page)] {
            if let Ok(e) = find::<UIElement>(&self.root, n) {
                let _ = e.SetVisibility(if on { Visibility::Visible } else { Visibility::Collapsed });
            }
        }
        // the map bar and the map wait for a scan too
        self.map_room();
    }

    fn welcome_build(&mut self) {
        let recent = welcome::recent();
        let now = SystemTime::now();
        let drives = crate::win32::drives();
        let mut x = format!(r##"<ScrollViewer {} HorizontalScrollBarVisibility="Disabled"><StackPanel Spacing="18" Padding="28,24,28,24" MaxWidth="1100" HorizontalAlignment="Left">"##, ui::NS);
        x += r##"<StackPanel Spacing="4"><TextBlock Text="Where did the space go?" FontSize="{$fs24}" FontWeight="SemiBold"/><TextBlock Text="Pick a drive or a folder: Sprawl shows what uses the space, as a tree, a table of file types and a map you can fly through." FontSize="{$fs13}" Foreground="{$text2}" TextWrapping="Wrap"/></StackPanel>"##;

        // the drives, as cards
        x += r##"<VariableSizedWrapGrid Orientation="Horizontal" ItemWidth="260" ItemHeight="128">"##;
        for (i, d) in drives.iter().enumerate().take(welcome::MAX_DRIVES) {
            let space = welcome::drive_space(d, crate::win32::disk_space);
            let (total, free) = space.unwrap_or_default();
            let (pct, rgb) = welcome::usage(total, free);
            let colour = format!("#FF{rgb:06X}");
            let last = welcome::last_text(welcome::drive_last(d, &recent), now, |bytes| self.size(bytes));
            let name = welcome::drive_name(d);
            x += &format!(
                r##"<Button x:Name="WelD{i}" Margin="0,0,12,12" Padding="16,12" HorizontalAlignment="Stretch" VerticalAlignment="Stretch" HorizontalContentAlignment="Stretch" VerticalContentAlignment="Top" CornerRadius="{{$rc10}}" Background="{{$hover}}" BorderBrush="{{$line2}}" ToolTipService.ToolTip="Scan {root}">
<StackPanel Spacing="6">
<StackPanel Orientation="Horizontal" Spacing="10"><FontIcon Glyph="&#xEDA2;" FontSize="{{$fs18}}" Foreground="{colour}"/><TextBlock Text="{name}" FontSize="{{$fs15}}" FontWeight="SemiBold" TextTrimming="CharacterEllipsis" MaxWidth="180"/></StackPanel>
<Grid Height="6" CornerRadius="{{$rc3}}" Background="{{$pressed}}"><Border HorizontalAlignment="Left" Width="{w:.0}" CornerRadius="{{$rc3}}" Background="{colour}"/></Grid>
<TextBlock FontSize="{{$fs12}}" Foreground="{{$text1}}" Text="{space}"/>
<TextBlock FontSize="{{$fs12}}" Foreground="{{$text3}}" Text="{last}" TextTrimming="CharacterEllipsis"/>
</StackPanel></Button>"##,
                root = ui::esc(&d.root),
                name = ui::esc(&name),
                w = (pct * 226.0).max(6.0),
                space = welcome::space_text(d, space, |bytes| self.size(bytes)),
                last = ui::esc(&last),
            );
        }
        x += r##"<Button x:Name="WelFolder" Margin="0,0,12,12" Padding="16,12" HorizontalAlignment="Stretch" VerticalAlignment="Stretch" HorizontalContentAlignment="Left" VerticalContentAlignment="Top" CornerRadius="{$rc10}" Background="Transparent" BorderBrush="{$edge}" BorderThickness="1">
<StackPanel Spacing="6"><StackPanel Orientation="Horizontal" Spacing="10"><FontIcon Glyph="&#xE8B7;" FontSize="{$fs18}" Foreground="{$text2}"/><TextBlock Text="A folder..." FontSize="{$fs15}" FontWeight="SemiBold"/></StackPanel>
<TextBlock FontSize="{$fs12}" Foreground="{$text3}" TextWrapping="Wrap" Text="Any folder, or several at once (Shift+F3). A WizTree or Sprawl CSV opens with Ctrl+O."/></StackPanel></Button>"##;
        x += "</VariableSizedWrapGrid>";

        // folders scanned before (drives are on their cards)
        // only local folders are checked for still being there (a network path could hang)
        let folders: Vec<_> = welcome::recent_folders(&recent, |p: &Path| welcome::fixed_recent(p, &drives) && sprawl_core::local::directory(p).is_ok()).collect();
        self.welcome_recent = folders.iter().map(|(r, _, _)| r.clone()).collect();
        if !folders.is_empty() {
            x += r##"<StackPanel Spacing="2"><TextBlock Text="Scanned before" FontSize="{$fs13}" FontWeight="SemiBold" Margin="0,0,0,4"/>"##;
            for (i, (r, t, b)) in folders.iter().enumerate() {
                x += &format!(
                    r##"<Button x:Name="WelR{i}" Padding="10,5" HorizontalAlignment="Left" Background="Transparent" BorderThickness="0" CornerRadius="{{$rc5}}"><StackPanel Orientation="Horizontal" Spacing="12"><FontIcon Glyph="&#xE8B7;" FontSize="{{$fs13}}" Foreground="{{$text3}}"/><TextBlock Text="{}" FontSize="{{$fs12}}" Width="520" TextTrimming="CharacterEllipsis"/><TextBlock Text="{}" FontSize="{{$fs12}}" Width="80" TextAlignment="Right" Foreground="{{$text1}}"/><TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$text3}}"/></StackPanel></Button>"##,
                    ui::esc(&r.display().to_string()),
                    self.size(*b),
                    welcome::ago(*t, now)
                );
            }
            x += "</StackPanel>";
        }

        // the fast path, when it isn't on yet
        if !sprawl_core::is_elevated() {
            x += r##"<StackPanel Orientation="Horizontal" Spacing="10"><FontIcon Glyph="&#xE945;" FontSize="{$fs14}" Foreground="#FFE8A33D"/><TextBlock VerticalAlignment="Center" FontSize="{$fs12}" Foreground="{$text2}" TextWrapping="Wrap" MaxWidth="640" Text="As administrator, Sprawl reads a whole NTFS drive's file table directly: a full drive in seconds instead of minutes."/><Button x:Name="WelAdmin" Content="Restart as administrator"/></StackPanel>"##;
        }
        x += "</StackPanel></ScrollViewer>";

        let Ok(host) = find::<Border>(&self.root, "Welcome") else { return };
        let Ok(el) = load::<UIElement>(&x) else {
            eprintln!("welcome failed to load");
            return;
        };
        let _ = host.SetChild(&el);
        let Ok(fe) = el.cast::<FrameworkElement>() else { return };
        let mut names: Vec<String> = (0..drives.len().min(welcome::MAX_DRIVES)).map(|i| format!("WelD{i}")).collect();
        names.extend((0..folders.len()).map(|i| format!("WelR{i}")));
        names.extend(["WelFolder".to_string(), "WelAdmin".to_string()]);
        self.welcome_drives = drives.into_iter().map(|d| d.root).collect();
        for n in names {
            if let Ok(b) = find::<ButtonBase>(&fe, &n) {
                if let Ok(t) = b.Click(move |_, _| {
                    let n = n.clone();
                    with(move |s| s.welcome_command(&n));
                }) {
                    keep(t);
                }
            }
        }
    }

    fn welcome_command(&mut self, name: &str) {
        if let Some(i) = name.strip_prefix("WelD").and_then(|i| i.parse::<usize>().ok()) {
            if let Some(d) = self.welcome_drives.get(i).cloned() {
                self.start_scan(PathBuf::from(d));
            }
        } else if let Some(i) = name.strip_prefix("WelR").and_then(|i| i.parse::<usize>().ok()) {
            if let Some(r) = self.welcome_recent.get(i).cloned() {
                self.start_scan(r);
            }
        } else if name == "WelFolder" {
            self.command("mSelectFolder");
        } else if name == "WelAdmin" {
            self.command("mAdmin");
        }
    }
}
