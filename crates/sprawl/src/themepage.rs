//! The Theme page of Settings: a live sample, presets, and groups of labelled controls,
//! two to a row. A preset is only a set of option values; Custom is the
//! user's own picks, kept apart so a preset tried and left does not lose them. The options are
//! kept in `settings.ini` as one `look.<option>` key each (a missing key is Sprawl's own value),
//! read before any XAML loads, and applied live on Save through [`crate::restyle::apply_look`].
//! Copy theme and Paste theme use the same one-line text; a pasted line is outside text, so
//! only known options with known values are taken from it.

use windows_core::{Interface, HSTRING};

use crate::bindings::Microsoft::UI::Xaml::Controls::Primitives::Selector;
use crate::bindings::Microsoft::UI::Xaml::Controls::Border;
use crate::bindings::Microsoft::UI::Xaml::Markup::XamlReader;
use crate::bindings::Microsoft::UI::Xaml::{FrameworkElement, UIElement};
use crate::settings::Settings;
use crate::state::{find, keep, with, State};
use crate::tokens::{self, Bars, Controls, Finish, Look, SmallText, Tabs};
use sprawl_advisor::Risk;
use crate::ui;

pub(crate) use sprawl_shell::theme_options::{Opt, GROUPS, OPTS, PRESETS};
use sprawl_shell::theme_options::{opt, preset_over, COLUMNS, CUSTOM, CUSTOM_ACCENT_GROUP};

// ------------------------------------------------------------------ the options as values

/// The name of the choice `look` has for option `key` (not `mode`).
fn name_of(look: &Look, key: &str) -> Option<String> {
    look.to_kv().split(';').find_map(|p| p.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v.to_string()))
}

/// The index of the choice picked for `key`.
pub(crate) fn index(look: &Look, mode: usize, key: &str) -> usize {
    let Some(o) = opt(key) else { return 0 };
    if key == "mode" {
        return mode.min(o.choices.len() - 1);
    }
    let name = name_of(look, key).unwrap_or_default();
    if key == "accent" && matches!(look.accent, tokens::Accent::Custom(_)) {
        return o.choices.len() - 1;
    }
    o.choices.iter().position(|c| c.0 == name).unwrap_or(0)
}

/// `look` and `mode` with option `key` set to choice `i`.
pub(crate) fn with_pick(look: &Look, mode: usize, key: &str, i: usize) -> (Look, usize) {
    let Some(o) = opt(key) else { return (look.clone(), mode) };
    let i = i.min(o.choices.len() - 1);
    if key == "mode" {
        return (look.clone(), i);
    }
    if key == "accent" && o.choices[i].0 == "custom" {
        let mut next = look.clone();
        if !matches!(next.accent, tokens::Accent::Custom(_)) { next.accent = tokens::Accent::Custom(0x00_78D4); }
        return (next, mode);
    }
    (Look::from_kv(&format!("{};{key}={}", look.to_kv(), o.choices[i].0)), mode)
}

/// The values of preset `i`, and the light/dark choice it sets (None: leaves it as it is).
/// Custom (the last) has none: it is the user's own. What each sets is `theme_options::preset_over`.
pub(crate) fn preset(i: usize) -> Option<(Look, Option<usize>)> {
    let (over, mode) = preset_over(i)?;
    Some((overlaid(&Look::default(), over), mode))
}

/// Which preset the picks are: the first one they match, else Custom. Sprawl's own look is
/// Sprawl's own in light or dark; Midnight and Paper are a light or dark of their own.
pub(crate) fn which(look: &Look, mode: usize) -> usize {
    (0..CUSTOM).find(|&i| preset(i).is_some_and(|(l, m)| &l == look && (i == 0 || m.is_none_or(|m| m == mode)))).unwrap_or(CUSTOM)
}

// ------------------------------------------------------------------ a theme as one line

/// The options as one line, with the light/dark choice: `accent=iris;...;mode=dark`.
pub(crate) fn line(look: &Look, mode: usize) -> String {
    format!("{};mode={}", look.to_kv(), OPTS[0].choices[mode.min(2)].0)
}

/// How many parts of `s` are a known option with a known value.
fn known(s: &str) -> usize {
    s.split(';').filter_map(|p| p.split_once('=')).filter(|(k, v)| {
        let (k, v) = (k.trim(), v.trim());
        if k == "accent" && tokens::Accent::from_rgb(v).is_some() { return true; }
        opt(k).is_some_and(|o| o.choices.iter().any(|c| c.0 == v && v != "custom"))
    }).count()
}

/// A line as Copy theme wrote it, or outside text claiming to be one: only known options with
/// known values are taken, the rest is ignored. None when nothing in it is known.
pub(crate) fn parse_line(s: &str) -> Option<(Look, Option<usize>)> {
    if s.len() > 2000 || known(s) == 0 {
        return None;
    }
    let mode = s.split(';').filter_map(|p| p.split_once('=')).filter(|(k, _)| k.trim() == "mode").find_map(|(_, v)| OPTS[0].choices.iter().position(|c| c.0 == v.trim()));
    Some((Look::from_kv(s), mode))
}

// ------------------------------------------------------------------ settings.ini

/// The look kept in the settings: one `look.<option>` key each; a missing key (or one holding
/// anything unknown) is Sprawl's own value.
pub(crate) fn read(s: &Settings) -> Look {
    let mut line = String::new();
    for o in OPTS.iter().filter(|o| o.key != "mode") {
        if let Some(v) = s.get(&format!("look.{}", o.key)) {
            line += &format!("{}={v};", o.key);
        }
    }
    Look::from_kv(&line)
}

#[cfg(test)]
fn write(s: &mut Settings, look: &Look) {
    for o in OPTS.iter().filter(|o| o.key != "mode") {
        if let Some(v) = name_of(look, o.key) {
            s.set(&format!("look.{}", o.key), v);
        }
    }
}

/// The user's own picks, kept apart from the options in use.
pub(crate) fn read_custom(s: &Settings) -> Option<(Look, usize)> {
    let (look, mode) = parse_line(s.get("look.custom")?)?;
    Some((look, mode.unwrap_or(0)))
}

pub(crate) fn write_custom(s: &mut Settings, custom: Option<&(Look, usize)>) {
    s.set("look.custom", custom.map(|(l, m)| line(l, *m)).unwrap_or_default());
}

/// `look` with the options of a `key=value;key=value` line put over it (a dev override).
pub(crate) fn overlaid(look: &Look, over: &str) -> Look {
    Look::from_kv(&format!("{};{over}", look.to_kv()))
}

/// The look to start with: the settings', and over it `SPRAWL_LOOK` (a dev override for
/// screenshot runs, never written back).
pub(crate) fn startup_look(s: &Settings) -> Look {
    let look = read(s);
    if !crate::settings::read_only() { return look; }
    match std::env::var("SPRAWL_LOOK") {
        Ok(over) => overlaid(&look, &over),
        Err(_) => look,
    }
}

// ------------------------------------------------------------------ the sample

/// A small mock of the page under `look`, drawn with that look's own table of tokens (and the
/// light or dark page `mode` asks for), so each pick shows at once.
pub(crate) fn sample(look: &Look, mode: usize) -> String {
    let light = crate::theme::wanted_light(Some(&mode.to_string()));
    let t = tokens::table(look, light);
    let accent = t["accent"].clone();
    let bar_end = tokens::lighter(&format!("#{}", &accent[3..]));
    let (size, colour, lead) = match look.small_text {
        SmallText::LeadWords => (13.0, "text2", true),
        SmallText::Plain => (13.0, "text2", false),
        SmallText::Grey12 => (12.0, "text3", false),
    };
    let (size, colour) = (tokens::fs(size), tokens::refer(colour));
    let lead_style = if lead { r#" FontWeight="SemiBold" Foreground="{$text1}""# } else { "" };
    let chip = |text: &str, on: bool| {
        let (bg, fg) = if on { (tokens::refer("accent"), tokens::refer("onaccent")) } else { (tokens::refer("surface3"), tokens::refer("text2")) };
        format!(r##"<Border CornerRadius="{{$rcchip}}" Padding="10,2" Background="{bg}" BorderBrush="{{$line1}}" BorderThickness="1"><TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{fg}"/></Border>"##, ui::esc(text))
    };
    // the tick box as the app draws it (look.rs's tick_template): its corner, and the tick a stroke
    let tick_radius = crate::look::tick_corner(look);
    // a 190 px bar, 62 % full, as the tables draw it: washed, so the figure on it reads
    let w = 118;
    let (track, fill) = match look.bars {
        Bars::Thin => (
            r##"<Border CornerRadius="{$rc3}" Background="{$line1}" VerticalAlignment="Bottom" Height="4"/>"##.to_string(),
            format!(r##"<Border CornerRadius="{{$rc3}}" HorizontalAlignment="Left" Width="{w}" Background="{{$accent}}" Opacity="0.45" VerticalAlignment="Bottom" Height="4"/>"##),
        ),
        Bars::Gradient => (
            r##"<Border CornerRadius="{$rc3}" Background="{$line1}"/>"##.to_string(),
            format!(r##"<Border CornerRadius="{{$rc3}}" HorizontalAlignment="Left" Width="{w}" Opacity="0.45"><Border.Background><LinearGradientBrush StartPoint="0,0.5" EndPoint="1,0.5"><GradientStop Color="#{}" Offset="0"/><GradientStop Color="{bar_end}" Offset="1"/></LinearGradientBrush></Border.Background></Border>"##, &accent[3..]),
        ),
        Bars::Solid => (
            r##"<Border CornerRadius="{$rc3}" Background="{$line1}"/>"##.to_string(),
            format!(r##"<Border CornerRadius="{{$rc3}}" HorizontalAlignment="Left" Width="{w}" Background="{{$accent}}" Opacity="0.45"/>"##),
        ),
    };
    // the page tabs: the open one underlined, or a picked chip
    let tab = |text: &str, on: bool| {
        let (bg, fg) = if on && look.tabs == Tabs::Pills { (tokens::refer("accent"), tokens::refer("onaccent")) } else { ("Transparent".to_string(), tokens::refer(if on { "text1" } else { "text2" })) };
        let line = if on && look.tabs == Tabs::Underline { r##"<Border Height="3" CornerRadius="{$rc2}" Background="{$accent}" VerticalAlignment="Bottom" Margin="8,0"/>"## } else { "" };
        format!(r##"<Grid><Border CornerRadius="{{$rcchip}}" Padding="12,3" Background="{bg}"><TextBlock Text="{}" FontSize="{{$fs13}}" Foreground="{fg}"/></Border>{line}</Grid>"##, ui::esc(text))
    };
    // the four risks, each as the marks are drawn for this look
    let marks: String = [Risk::Green, Risk::Amber, Risk::Orange, Risk::Red].map(|r| crate::advisor::risk_mark_in(look.risks, r, 9, crate::advisor::MID)).concat();
    // a field, drawn as the Controls option has it: the page's ground in an outline, the row's
    // fill with none, or WinUI's own grey
    let (field_bg, field_line) = match look.controls {
        Controls::Outlined => (tokens::refer("ground"), tokens::refer("line2")),
        Controls::Soft => (tokens::refer("row"), "Transparent".to_string()),
        Controls::Stock => (tokens::refer("surface3"), tokens::refer("line1")),
    };
    // a selected row: the tint, the accent line, or both
    let (row_bg, row_bar) = (if look.selection.fill() { tokens::refer("selected") } else { "Transparent".to_string() }, if look.selection.bar() { r##"<Border Width="3" Margin="1,3,0,3" HorizontalAlignment="Left" CornerRadius="{$rc2}" Background="{$accent}"/>"## } else { "" });
    let xaml = format!(
        r##"<Border {ns} Background="{{$ground}}" CornerRadius="{{$rc10}}" BorderBrush="{{$line1}}" BorderThickness="1" Padding="10">
  <Border Background="{{$card}}" CornerRadius="{{$rc8}}" BorderBrush="{{$line1}}" BorderThickness="1" Padding="14,10">
    <Grid ColumnSpacing="16">
      <Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="190"/></Grid.ColumnDefinitions>
      <StackPanel Spacing="6">
        <StackPanel Orientation="Horizontal" Spacing="8">
          <FontIcon Glyph="&#xE8B7;" FontSize="{{$fs16}}" Foreground="{{$folder}}" VerticalAlignment="Center"/>
          <TextBlock Text="Downloads" FontSize="{{$fs14}}" FontWeight="SemiBold" Foreground="{{$text1}}"/>
          <TextBlock Text="12.4 GB" FontSize="{{$fs14}}" Foreground="{{$accenttext}}"/>
        </StackPanel>
        <TextBlock FontSize="{size}" Foreground="{colour}" TextWrapping="Wrap"><Run Text="Installers you ran once." {lead_style}/><Run Text=" This is how an explanation reads."/></TextBlock>
        <StackPanel Orientation="Horizontal" Spacing="6">{c1}{c2}{c3}</StackPanel>
        <StackPanel Orientation="Horizontal" Spacing="4">{t1}{t2}</StackPanel>
        <StackPanel Orientation="Horizontal" Spacing="12">{marks}<TextBlock Text="Safe, slow, yours, never" FontSize="{{$fs12}}" Foreground="{{$text3}}" VerticalAlignment="Center"/></StackPanel>
      </StackPanel>
      <StackPanel Grid.Column="1" Spacing="8">
        <StackPanel Orientation="Horizontal" Spacing="6">
          <Grid>{glow}<Border Padding="14,4" CornerRadius="{{$rc4}}" Background="{{$accent}}"><TextBlock Text="Scan" FontSize="{{$fs13}}" FontWeight="SemiBold" Foreground="{{$onaccent}}"/></Border>{lit}</Grid>
          <Border Padding="14,4" CornerRadius="{{$rc4}}" Background="{{$surface3}}" BorderBrush="{{$line2}}" BorderThickness="1"><TextBlock Text="Cancel" FontSize="{{$fs13}}" Foreground="{{$text1}}"/></Border>
        </StackPanel>
        <StackPanel Orientation="Horizontal" Spacing="8">
          <Border Width="18" Height="18" CornerRadius="{tick_radius}" Background="{{$accent}}"><Path Margin="3" Width="12" Height="12" Data="M2.5,6.2 L5,8.6 L9.6,3.6" Stroke="{{$onaccent}}" StrokeThickness="2.2" StrokeStartLineCap="Round" StrokeEndLineCap="Round" StrokeLineJoin="Round"/></Border>
          <TextBlock Text="Keep a copy" FontSize="{{$fs13}}" Foreground="{{$text1}}" VerticalAlignment="Center"/>
        </StackPanel>
        <Grid Width="190" Height="20" HorizontalAlignment="Left">{track}{fill}<TextBlock Text="62.0 %" FontSize="{{$fs12}}" Foreground="{{$text1}}" HorizontalAlignment="Right" VerticalAlignment="Center" Margin="0,0,6,0"/></Grid>
        <Border Width="190" HorizontalAlignment="Left" Padding="8,4" CornerRadius="{{$rc4}}" Background="{field_bg}" BorderBrush="{field_line}" BorderThickness="1"><TextBlock Text="Search for a file" FontSize="{{$fs13}}" Foreground="{{$text3}}"/></Border>
        <Grid Width="190" Height="24" HorizontalAlignment="Left"><Border Background="{row_bg}" CornerRadius="{{$rc2}}"/>{row_bar}<TextBlock Text="Selected row" FontSize="{{$fs12}}" Foreground="{{$text0}}" VerticalAlignment="Center" Margin="10,0,0,0"/></Grid>
      </StackPanel>
    </Grid>
  </Border>
</Border>"##,
        ns = ui::NS,
        c1 = chip("Folders", false),
        c2 = chip("Files", true),
        c3 = chip("Caches", false),
        t1 = tab("Tree View", true),
        t2 = tab("Advisor", false),
        // the main button's accent shadow: a real one, hung on by shade.rs once loaded
        glow = if look.finish == Finish::Soft { crate::look::shade_host("primary", &crate::tokens::rc(4.0)) } else { String::new() },
        lit = if look.finish == Finish::Soft { crate::look::top_light_xaml("hlpri", &crate::tokens::rc(4.0), true) } else { String::new() },
    );
    tokens::expand_in(&xaml, &t)
}

/// The sample, made into an element.
fn sample_element(look: &Look, mode: usize) -> Option<UIElement> {
    let el: UIElement = XamlReader::Load(&HSTRING::from(sample(look, mode))).ok()?.cast().ok()?;
    // its glow in the picked accent, and its shadows as strong as the picked light or dark has
    // them, not the look in use (the window takes the picks a frame later)
    let light = crate::theme::wanted_light(Some(&mode.to_string()));
    crate::shade::watch_with(&el, crate::shade::Tones::of(&tokens::table(look, light)));
    Some(el)
}

// ------------------------------------------------------------------ the page

/// What the page holds between one render and the next.
#[derive(Default)]
pub(crate) struct ThemeUi {
    /// The picks, as the page shows them (the options in use when Settings opened, changed).
    pub(crate) look: Look,
    /// Light or dark: an index of [`crate::theme::CHOICES`].
    pub(crate) mode: usize,
    /// The user's own set (Custom), kept when a preset is tried.
    pub(crate) custom: Option<(Look, usize)>,
    /// The options when Settings opened, and the custom set then, to tell what changed.
    pub(crate) orig: Look,
    orig_custom: Option<(Look, usize)>,
    /// The group shown.
    tab: usize,
}

fn button(name: &str, t: &str, primary: bool) -> String {
    let style = if primary { r#" Style="{StaticResource SprawlPrimary}""# } else { "" };
    format!(r##"<Button x:Name="{name}" Content="{}"{style}/>"##, ui::esc(t))
}

impl ThemeUi {
    /// The page's XAML, and the names of its buttons.
    pub(crate) fn page(&self) -> (String, Vec<String>) {
        let mut buttons = ["TmCopy", "TmPaste", "TmBack"].map(String::from).to_vec();
        let mut x = r##"<Border x:Name="TmSample"/>"##.to_string();
        x += &ui::note_text(r#"Margin="0,2,0,0""#, "Each pick shows at once on the whole window. Save keeps it; Cancel goes back.");
        x += &theme_dropdown("TmPreset", "Preset", &PRESETS, which(&self.look, self.mode));
        x += &format!(
            r##"<StackPanel Orientation="Horizontal" Spacing="6">{}{}{}</StackPanel>"##,
            button("TmCopy", "Copy theme", false),
            button("TmPaste", "Paste theme", false),
            button("TmBack", "Back to Sprawl's own", false)
        );
        x += &theme_dropdown("TmGroup", "Customise", &GROUPS, self.tab);
        let in_group: Vec<&Opt> = OPTS.iter().filter(|o| o.group == self.tab).collect();
        let custom_accent = self.tab == CUSTOM_ACCENT_GROUP;
        let cells = in_group.len() + usize::from(custom_accent);
        let rows = r##"<RowDefinition Height="Auto"/>"##.repeat(cells.div_ceil(COLUMNS));
        x += &format!(
            r##"<Grid x:Name="TmOptions" ColumnSpacing="16" RowSpacing="8" Margin="0,4,0,0"><Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions><Grid.RowDefinitions>{rows}</Grid.RowDefinitions>"##
        );
        for (n, o) in in_group.iter().enumerate() {
            let items: String = o.choices.iter().map(|(_, l)| format!(r##"<ComboBoxItem Content="{}"/>"##, ui::esc(l))).collect();
            x += &format!(
                // a labelled row: the name in a column of its own, the dropdown filling the rest
                r##"<Grid Grid.Row="{0}" Grid.Column="{1}" ColumnSpacing="8"><Grid.ColumnDefinitions><ColumnDefinition Width="102"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions><TextBlock x:Name="TmLabel_{3}" Text="{2}" FontSize="{{$fs12}}" Foreground="{{$label}}" VerticalAlignment="Center" TextWrapping="Wrap"/><ComboBox x:Name="TmPick_{3}" AutomationProperties.LabeledBy="{{Binding ElementName=TmLabel_{3}}}" Grid.Column="1" HorizontalAlignment="Stretch" MaxDropDownHeight="300" SelectedIndex="{4}">{items}</ComboBox></Grid>"##,
                n / COLUMNS,
                n % COLUMNS,
                ui::esc(o.label),
                o.key,
                index(&self.look, self.mode, o.key)
            );
        }
        if custom_accent {
            let caption = if let tokens::Accent::Custom(rgb) = self.look.accent { format!("Edit custom colour (#{rgb:06X})…") } else { "Choose custom colour…".into() };
            x += &format!(r##"<Grid Grid.Row="{}" Grid.Column="{}" HorizontalAlignment="Left">{}</Grid>"##,
                in_group.len() / COLUMNS, in_group.len() % COLUMNS, button("TmColour", &caption, false));
            buttons.push("TmColour".into());
        }
        x += "</Grid>";
        (x, buttons)
    }
}

impl State {
    /// Settings opened: the page starts from what is in use.
    pub(crate) fn theme_begin(&mut self) {
        let mode = self.prefs.draft.get("theme").and_then(|v| v.parse().ok()).unwrap_or(0usize).min(2);
        let custom = read_custom(&self.settings);
        let t = &mut self.prefs.theme;
        t.look = tokens::current();
        t.orig = t.look.clone();
        t.mode = mode;
        t.custom = custom.clone();
        t.orig_custom = custom;
        t.tab = 0;
    }

    /// Wire the page's dropdowns and draw its sample.
    pub(crate) fn theme_wire(&self, fe: &FrameworkElement) {
        for (name, action) in [("TmPreset", "TmPre"), ("TmGroup", "TmTab")] {
            if let Ok(s) = find::<Selector>(fe, name) {
                if let Ok(t) = s.SelectionChanged(move |sel, _| {
                    if let Some(i) = sel.as_ref().and_then(|o| o.cast::<Selector>().ok()).and_then(|s| s.SelectedIndex().ok()).and_then(|i| usize::try_from(i).ok()) {
                        with(move |st| { st.wizard_focus_control(name); st.prefs_button(&format!("{action}{i}")); });
                    }
                }) { keep(t); }
            }
        }
        for o in OPTS.iter() {
            let key = o.key;
            if let Ok(s) = find::<Selector>(fe, &format!("TmPick_{key}")) {
                if let Ok(tok) = s.SelectionChanged(move |sel, _| {
                    let i = sel.as_ref().and_then(|o| o.cast::<Selector>().ok()).and_then(|s| s.SelectedIndex().ok()).and_then(|i| usize::try_from(i).ok());
                    if let Some(i) = i {
                        with(move |st| st.theme_pick(key, i));
                    }
                }) {
                    keep(tok);
                }
            }
        }
        self.theme_refresh(fe);
    }

    /// The sample and the presets, made again for the picks (the dropdowns stay as they are).
    fn theme_refresh(&self, fe: &FrameworkElement) {
        let t = &self.prefs.theme;
        if let (Ok(host), Some(el)) = (find::<Border>(fe, "TmSample"), sample_element(&t.look, t.mode)) {
            let _ = host.SetChild(&el);
        }
    }

    /// A dropdown's pick: the picks change, and it is the user's own set now.
    fn theme_pick(&mut self, key: &str, i: usize) {
        self.wizard_focus_control(&format!("TmPick_{key}"));
        if key == "accent" && OPTS[1].choices.get(i).is_some_and(|c| c.0 == "custom") {
            self.theme_button("TmColour");
            self.prefs_render();
            return;
        }
        let t = &mut self.prefs.theme;
        if index(&t.look, t.mode, key) == i {
            return;
        }
        let (look, mode) = with_pick(&t.look, t.mode, key, i);
        t.look = look;
        t.mode = mode;
        t.custom = Some((t.look.clone(), t.mode));
        self.prefs.draft.insert("theme", self.prefs.theme.mode.to_string());
        if let Some(fe) = self.prefs.fe.clone() {
            self.theme_refresh(&fe);
        }
        self.theme_live();
    }

    /// The picks on the whole window at once, before Save (Cancel takes them back).
    fn theme_live(&self) {
        let t = &self.prefs.theme;
        crate::restyle::preview(t.look.clone(), t.mode);
    }

    /// Cancel: the look and the light or dark choice in use when Settings opened.
    pub(crate) fn theme_cancel(&mut self) {
        let orig = self.prefs.theme.orig.clone();
        crate::restyle::end_preview();
        if crate::tokens::current() != orig {
            crate::restyle::apply_look(orig);
        }
    }

    /// A button of the page; the page is made again after it.
    pub(crate) fn theme_button(&mut self, name: &str) {
        let t = &mut self.prefs.theme;
        match name {
            "TmCopy" => {
                let text = line(&t.look, t.mode);
                crate::win32::copy_text(self.hwnd, &text);
                self.prefs.note = Some("Copied this theme. Paste it into Sprawl on another PC with Paste theme.".into());
            }
            "TmPaste" => {
                let text = crate::win32::paste_text(self.hwnd).unwrap_or_default();
                match parse_line(text.trim()) {
                    Some((look, mode)) => {
                        let t = &mut self.prefs.theme;
                        t.look = look;
                        if let Some(m) = mode {
                            t.mode = m;
                        }
                        t.custom = Some((t.look.clone(), t.mode));
                        self.prefs.note = Some("Pasted the theme; only the options Sprawl knows were taken. Press Save to use it.".into());
                    }
                    None => self.prefs.note = Some("The clipboard doesn't hold a theme from Copy theme, so nothing changed.".into()),
                }
                self.prefs.draft.insert("theme", self.prefs.theme.mode.to_string());
            }
            "TmBack" => {
                t.look = Look::default();
                t.mode = 0;
                t.custom = None;
                self.prefs.draft.insert("theme", "0".into());
                self.prefs.note = Some("Back to Sprawl's own look. Press Save to keep that, or Cancel.".into());
            }
            "TmColour" => {
                let rgb = match t.look.accent { tokens::Accent::Custom(rgb) => rgb, _ => 0x0078D4 };
                let Some(rgb) = crate::dialogs::pick_colour(self.hwnd, rgb) else { return; };
                t.look.accent = tokens::Accent::Custom(rgb);
                t.custom = Some((t.look.clone(), t.mode));
            }
            n if n.starts_with("TmTab") => t.tab = n[5..].parse().unwrap_or(0).min(GROUPS.len() - 1),
            n if n.starts_with("TmPre") => {
                let i: usize = n[5..].parse().unwrap_or(0);
                if let Some((look, mode)) = preset(i) {
                    t.look = look;
                    if let Some(m) = mode {
                        t.mode = m;
                    }
                } else if let Some((look, mode)) = t.custom.clone() {
                    t.look = look;
                    t.mode = mode;
                } else {
                    // nothing of the user's own yet: what is picked now is it
                    t.custom = Some((t.look.clone(), t.mode));
                }
                self.prefs.draft.insert("theme", self.prefs.theme.mode.to_string());
            }
            _ => {}
        }
        if matches!(name, "TmPaste" | "TmBack" | "TmColour") || name.starts_with("TmPre") {
            self.theme_live();
        }
    }

    /// Reset everything: the picks are Sprawl's own too.
    pub(crate) fn theme_reset(&mut self) {
        let t = &mut self.prefs.theme;
        t.look = Look::default();
        t.mode = 0;
        t.custom = None;
        self.theme_live();
    }

    /// Save: the picks are kept in the settings, and a changed look is applied now. The light
    /// or dark choice is the `theme` setting, applied by the page's own path.
    pub(crate) fn theme_stage(&self, staged: &mut Settings) {
        let t = &self.prefs.theme;
        if t.custom != t.orig_custom { write_custom(staged, t.custom.as_ref()); }
        for o in OPTS.iter().filter(|o| o.key != "mode") {
            if let Some(v) = name_of(&t.look, o.key).filter(|v| name_of(&t.orig, o.key).as_ref() != Some(v)) {
                staged.set(&format!("look.{}", o.key), v);
            }
        }
    }

    pub(crate) fn theme_commit(&mut self) {
        // the light or dark choice is the saved setting again (it was tried while picking)
        crate::restyle::end_preview();
        let t = &self.prefs.theme;
        if t.look != t.orig {
            let look = t.look.clone();
            // already on screen when it was tried
            if crate::tokens::current() != look {
                crate::restyle::apply_look(look.clone());
            }
            self.prefs.theme.orig = look;
        }
        self.prefs.theme.orig_custom = self.prefs.theme.custom.clone();
    }

    /// dev: a step of a screenshot run that shows the page in a state (`ThemeMore`,
    /// `ThemeTab=1`, `ThemePre=2`, `ThemeDrop=accent` then `ThemeOpen=accent`).
    pub(crate) fn theme_dev(&mut self, step: &str) {
        let (cmd, arg) = step.split_once('=').unwrap_or((step, ""));
        match cmd {
            "ThemeMore" => {}
            "ThemeTab" => {
                self.prefs.theme.tab = arg.parse().unwrap_or(0).min(GROUPS.len() - 1);
            }
            "ThemePre" => self.theme_button(&format!("TmPre{arg}")),
            "ThemeDrop" => {
                if let Some(o) = opt(arg) {
                    self.prefs.theme.tab = o.group;
                }
            }
            // opened as a screen reader would, once the page above has been laid out
            "ThemeOpen" => {
                crate::win32::expand_dropdown(self.hwnd, &format!("TmPick_{arg}"));
                return;
            }
            _ => {}
        }
        self.prefs_render();
    }
}

fn theme_dropdown(name: &str, label: &str, items: &[&str], index: usize) -> String {
    let items: String = items.iter().map(|title| format!(r##"<ComboBoxItem Content="{}"/>"##, ui::esc(title))).collect();
    format!(r##"<Grid ColumnSpacing="8"><Grid.ColumnDefinitions><ColumnDefinition Width="102"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions><TextBlock x:Name="{name}_Label" Text="{label}" FontSize="{{$fs12}}" VerticalAlignment="Center"/><ComboBox x:Name="{name}" AutomationProperties.LabeledBy="{{Binding ElementName={name}_Label}}" Grid.Column="1" HorizontalAlignment="Stretch" SelectedIndex="{index}" MaxDropDownHeight="300">{items}</ComboBox></Grid>"##)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::Ticks;

    #[test]
    fn every_choice_round_trips() {
        for o in OPTS.iter() {
            for i in 0..o.choices.len() {
                let (look, mode) = with_pick(&Look::default(), 0, o.key, i);
                assert_eq!(index(&look, mode, o.key), i, "{} {i}", o.key);
                if o.key != "mode" {
                    let own = name_of(&Look::default(), o.key).unwrap();
                    assert_eq!(look == Look::default(), o.choices[i].0 == own, "the choice of {} that is Sprawl's own", o.key);
                }
            }
        }
        // the page's choices are the whole of each option: to_kv names nothing the page lacks
        let all = Look::default().to_kv();
        for part in all.split(';') {
            let (k, v) = part.split_once('=').unwrap();
            if let Some(o) = opt(k) {
                assert_eq!(o.choices.iter().filter(|c| c.0 == v).count(), 1, "{k}: the default is one of the choices");
            }
        }
    }

    #[test]
    fn customise_groups_use_at_most_four_rows_in_the_normal_card() {
        // Four rows were visible in the 940×680 Settings card. Count rendered rows,
        // including the picker button, rather than counting only dropdown options.
        assert_eq!(crate::wizard::card_size(true, 1680.0, 1080.0), (940.0, 680.0));
        let counts: Vec<_> = GROUPS.iter().enumerate().map(|(tab, group)| {
            let (x, buttons) = ThemeUi { tab, ..ThemeUi::default() }.page();
            let (_, options) = x.split_once(r#"<Grid x:Name="TmOptions""#).unwrap();
            let (definitions, controls) = options.split_once("</Grid.RowDefinitions>").unwrap();
            assert!(options.ends_with("</Grid>") && !x.contains("<ScrollViewer"), "{group}: no extra control below the grid or scrollbar");
            assert_eq!(controls.contains(r#"x:Name="TmColour""#), tab == CUSTOM_ACCENT_GROUP);
            assert_eq!(buttons.iter().any(|name| name == "TmColour"), tab == CUSTOM_ACCENT_GROUP);
            let rows = definitions.matches(r#"<RowDefinition Height="Auto"/>"#).count();
            assert!(rows <= 4, "{group}: {rows} rows exceeds the normal card budget");
            rows
        }).collect();
        assert_eq!(counts, [4, 4, 2, 2, 1]);
        let look = Look { accent: tokens::Accent::Custom(0x123456), ..Look::default() };
        let (x, _) = ThemeUi { look, tab: CUSTOM_ACCENT_GROUP, ..ThemeUi::default() }.page();
        assert!(x.contains("Edit custom colour (#123456)…"));
    }

    #[test]
    fn presets_are_only_option_values() {
        use tokens::{Accent, Motion, Surfaces};
        assert_eq!(preset(0), Some((Look::default(), Some(0))));
        let (w, m) = preset(1).unwrap();
        assert_eq!((w.surfaces, w.corners, w.motion, w.bars, w.small_text), (Surfaces::Graphite, tokens::Corners::Four8, Motion::None, Bars::Solid, SmallText::Plain));
        assert_eq!((w.accent, w.contrast, w.ticks), (Accent::Windows, tokens::Contrast::Normal, Ticks::Square));
        assert_eq!(m, None);
        // Windows: Mica, rectangles, WinUI's own fields, flat, a fade
        assert_eq!(
            (w.backdrop, w.chips, w.controls, w.finish, w.press, w.selection),
            (tokens::Backdrop::Mica, tokens::Chips::Rect, tokens::Controls::Stock, tokens::Finish::Flat, tokens::Press::Fade, tokens::Selection::Both)
        );
        let (mid, m) = preset(2).unwrap();
        assert_eq!((mid.surfaces, mid.accent, m), (Surfaces::Black, Accent::Iris, Some(2)));
        let (paper, m) = preset(3).unwrap();
        assert_eq!((paper.surfaces, paper.motion, m), (Surfaces::Graphite, Motion::None, Some(1)));
        assert_eq!((paper.finish, paper.press, mid.strength), (tokens::Finish::Flat, tokens::Press::Faint, tokens::Strength::Stronger));
        // Midnight and Paper are as they were before the default look moved: 4 / 8, lead words, pills; Midnight keeps Soft depth
        for p in [&mid, &paper] {
            assert_eq!((p.corners, p.small_text, p.chips), (tokens::Corners::Four8, SmallText::LeadWords, tokens::Chips::Pills));
        }
        assert_eq!(mid.finish, tokens::Finish::Soft);
        // no preset touches the risk colours
        for i in 0..CUSTOM {
            assert_eq!(preset(i).unwrap().0.risks, tokens::Risks::Standard, "preset {i}");
        }
        assert_eq!(preset(CUSTOM), None);
        // the picks name the preset they match; anything else is Custom
        assert_eq!(which(&Look::default(), 0), 0);
        assert_eq!(which(&Look::default(), 2), 0, "Sprawl's own look in dark is still Sprawl's own");
        assert_eq!(which(&w, 1), 1);
        assert_eq!(which(&w, 2), 1, "Windows leaves light or dark alone");
        assert_eq!(which(&mid, 2), 2);
        assert_eq!(which(&mid, 1), CUSTOM, "Midnight is dark");
        assert_eq!(which(&paper, 1), 3);
        assert_eq!(which(&Look { ticks: Ticks::Round, ..Look::default() }, 0), CUSTOM);
    }

    #[test]
    fn the_settings_round_trip() {
        let look = Look::from_kv("accent=sunset;surfaces=slate;contrast=strong;folders=grey;corners=pills;motion=lively;bars=thin;smalltext=grey12;ticks=round;backdrop=acrylic;strength=stronger;risks=safe;chips=soft;tabs=pills;controls=soft;selection=bar;press=pressin;finish=flat");
        let mut s = Settings::default();
        // a missing key is Sprawl's own
        assert_eq!(read(&s), Look::default());
        write(&mut s, &look);
        assert_eq!(s.get("look.surfaces"), Some("slate"));
        assert_eq!(s.get("look.smalltext"), Some("grey12"));
        assert_eq!((s.get("look.risks"), s.get("look.backdrop"), s.get("look.press")), (Some("safe"), Some("acrylic"), Some("pressin")));
        assert_eq!(read(&s), look);
        // one key missing or junk: only that option is Sprawl's own
        s.set("look.corners", "wobbly");
        let got = read(&s);
        assert_eq!(got.corners, Look::default().corners);
        assert_eq!(got.surfaces, tokens::Surfaces::Slate);
        // Custom is kept apart, with its light or dark choice
        write_custom(&mut s, Some(&(look.clone(), 2)));
        assert_eq!(read_custom(&s), Some((look, 2)));
        write_custom(&mut s, None);
        assert_eq!(read_custom(&s), None);
    }

    #[test]
    fn a_pasted_line_takes_only_what_it_knows() {
        let (look, mode) = parse_line("accent=iris;surfaces=black;mode=dark").unwrap();
        assert_eq!((look.accent, look.surfaces, mode), (tokens::Accent::Iris, tokens::Surfaces::Black, Some(2)));
        // junk keys and values are ignored, the known ones kept; the rest is Sprawl's own
        let (look, mode) = parse_line("evil=1;accent=<script>;corners=square;mode=sideways;;=;surfaces").unwrap();
        assert_eq!((look.accent, look.corners, mode), (tokens::Accent::Windows, tokens::Corners::Square, None));
        // text with nothing known in it is not a theme
        assert_eq!(parse_line("hello world"), None);
        assert_eq!(parse_line("accent=nothing;mode=never"), None);
        assert_eq!(parse_line(&"accent=iris;".repeat(500)), None, "far too long to be a theme");
        // what Copy theme writes comes back whole
        let look = Look::from_kv("accent=violet;ticks=round;bars=gradient");
        assert_eq!(parse_line(&line(&look, 1)), Some((look, Some(1))));
    }

    #[test]
    fn a_dev_override_goes_over_the_stored_look() {
        let stored = Look::from_kv("surfaces=black;bars=thin");
        let over = overlaid(&stored, "surfaces=slate;accent=sunset;junk=1");
        assert_eq!((over.surfaces, over.accent, over.bars), (tokens::Surfaces::Slate, tokens::Accent::Sunset, Bars::Thin));
    }

    #[test]
    fn the_sample_loads_for_every_pick() {
        // every token the sample writes is in the table: none is left unfilled
        for look in [Look::default(), Look::from_kv("bars=thin;ticks=round;smalltext=grey12"), Look::from_kv("bars=gradient;corners=square;surfaces=slate"),
            Look::from_kv("risks=safe;tabs=pills;controls=soft;selection=both;finish=flat;chips=rect;strength=stronger"),
            Look::from_kv("controls=stock;selection=bar;chips=soft;backdrop=mica"),
        ] {
            for mode in [1, 2] {
                let x = sample(&look, mode);
                assert!(!x.contains('$'), "a token is left in the sample: {x}");
            }
        }
    }

    /// XAML refuses an element that sets a property twice, and the whole sample went blank when
    /// the gradient bar had a `Background` attribute and a `Border.Background` element both. A tag
    /// followed by its own property element must not carry that attribute, and a gradient stop's
    /// colour is a literal colour.
    #[test]
    fn the_gradient_bar_in_the_sample_sets_its_background_once() {
        for bars in ["gradient", "solid", "thin"] {
            for mode in [1, 2] {
                let x = sample(&Look::from_kv(&format!("bars={bars}")), mode);
                for (at, _) in x.match_indices("<Border.Background>") {
                    let tag = &x[x[..at].rfind('<').unwrap()..at];
                    assert!(!tag.contains(" Background="), "{bars}: {tag}");
                }
                for (at, _) in x.match_indices("<GradientStop Color=\"") {
                    let c = &x[at + 21..];
                    let c = &c[..c.find('"').unwrap()];
                    assert!(c.starts_with('#') && c[1..].chars().all(|h| h.is_ascii_hexdigit()), "{bars}: stop colour {c}");
                }
                assert_eq!(x.contains("<LinearGradientBrush"), bars == "gradient", "{bars}");
            }
        }
    }

    /// `preset` is built from the options' names (`theme_options::preset_over`); it gives what the
    /// values written out as a `Look` gave before they moved there.
    #[test]
    fn presets_from_names_equal_the_looks_written_out() {
        fn written_out(i: usize) -> Option<(Look, Option<usize>)> {
            use tokens::{Accent, Backdrop, Chips, Controls, Corners, Finish, Motion, Press, Selection, Strength, Surfaces};
            // Midnight and Paper keep the corners, small text and chips they had before the default
            // look moved (4 / 8, lead words, pills), so they stay the presets they were.
            let was = |look: Look| Look { corners: Corners::Four8, small_text: SmallText::LeadWords, chips: Chips::Pills, ..look };
            Some(match i {
                0 => (Look::default(), Some(0)),
                // Windows: Mica, rectangles, WinUI's own fields, flat, a fade, the fill and the bar
                1 => (
                    Look {
                        surfaces: Surfaces::Graphite,
                        motion: Motion::None,
                        small_text: SmallText::Plain,
                        backdrop: Backdrop::Mica,
                        chips: Chips::Rect,
                        controls: Controls::Stock,
                        selection: Selection::Both,
                        press: Press::Fade,
                        finish: Finish::Flat,
                        corners: Corners::Four8,
                        ..Look::default()
                    },
                    None,
                ),
                // Midnight: a black page and a bolder iris
                // (the black page and the iris were never the default, so they and Soft depth are set here)
                2 => (was(Look { surfaces: Surfaces::Black, accent: Accent::Iris, strength: Strength::Stronger, finish: Finish::Soft, ..Look::default() }), Some(2)),
                // Paper: flat and still
                3 => (was(Look { surfaces: Surfaces::Graphite, motion: Motion::None, finish: Finish::Flat, press: Press::Faint, ..Look::default() }), Some(1)),
                _ => return None,
            })
        }
        for i in 0..PRESETS.len() {
            assert_eq!(preset(i), written_out(i), "preset {i}");
        }
    }

    /// The new front end's shared picks (`sprawl_shell::theme_options::Picks`) write and read the
    /// line this front end's Copy theme writes, option for option, so a theme pastes either way;
    /// and its presets are this front end's.
    #[test]
    fn the_shared_theme_line_is_the_one_copy_theme_writes() {
        use sprawl_shell::theme_options as shared;
        for kv in ["", "accent=violet;ticks=round;bars=gradient", "accent=#12ab9f;surfaces=slate;risks=safe", "press=pressin;text=125;density=roomy;backdrop=acrylic"] {
            let look = Look::from_kv(kv);
            for mode in 0..3 {
                let text = line(&look, mode);
                let (picks, got) = shared::parse_line(&text).expect("a line this front end wrote");
                assert_eq!((picks.to_kv(), got), (look.to_kv(), Some(mode)), "{text}");
                assert_eq!(shared::line(&picks, mode), text, "the same line back");
                assert_eq!(parse_line(&text).map(|(l, m)| (l.to_kv(), m)), Some((look.to_kv(), Some(mode))));
            }
        }
        for i in 0..CUSTOM {
            let (picks, mode) = shared::preset(i).unwrap();
            let (look, was) = preset(i).unwrap();
            assert_eq!((picks.to_kv(), mode), (look.to_kv(), was), "preset {i}");
        }
        // what is not a theme is not one for either
        for text in ["hello world", "accent=nothing;mode=never", "accent=custom"] {
            assert_eq!((shared::parse_line(text), parse_line(text)), (None, None), "{text}");
        }
    }

    /// The new Settings page reads a kept look as this front end does: each option's choice
    /// (a custom accent's `#rrggbb` too, and words that name nothing) and the preset they make.
    #[test]
    fn the_new_page_reads_a_kept_look_as_this_front_end_does() {
        use sprawl_shell::theme_options::{index_of, preset_of};
        let kept: [&[(&str, &str)]; 6] = [
            &[],
            &[("accent", "#12ab9f")],
            &[("accent", "#12AB9F"), ("surfaces", "slate")],
            &[("accent", "custom"), ("corners", "wobbly")],
            &[("accent", "#12ab9"), ("accent", "iris")],
            &[("accent", "iris"), ("surfaces", "black"), ("strength", "stronger"), ("finish", "soft"), ("corners", "four8"), ("smalltext", "leadwords"), ("chips", "pills")],
        ];
        for pairs in kept {
            let mut s = Settings::default();
            for (k, v) in pairs {
                s.set(&format!("look.{k}"), v);
            }
            let look = read(&s);
            let pick = |k: &str| opt(k).map_or(0, |o| index_of(o, s.get(&format!("look.{k}"))));
            for o in OPTS.iter().filter(|o| o.key != "mode") {
                assert_eq!(pick(o.key), index(&look, 0, o.key), "{} in {pairs:?}", o.key);
            }
            for mode in 0..3 {
                assert_eq!(preset_of(pick, mode), which(&look, mode), "{pairs:?} in mode {mode}");
            }
        }
    }

    /// The new Settings page takes a missing `look.<option>` to be the option's first choice
    /// (`theme_options::index_of`): that is Sprawl's own look.
    #[test]
    fn the_defaults_the_new_page_knows_are_sprawls_own() {
        for o in OPTS.iter().filter(|o| o.key != "mode") {
            assert_eq!(name_of(&Look::default(), o.key).as_deref(), sprawl_shell::theme_options::default_name(o.key), "{}", o.key);
            assert!(o.choices.iter().any(|c| Some(c.0) == sprawl_shell::theme_options::default_name(o.key)), "{}", o.key);
        }
    }
}
