//! The Search box's surroundings in the window: the hint line under it (what the box could not
//! understand), the "?" help and the empty state, built from [`crate::search_query`]. Every
//! control here writes into the box or reads from it; the box always holds the real query.

use sprawl_core::query::Query;

use crate::bindings::Microsoft::UI::Xaml::Controls::Primitives::{ButtonBase, FlyoutBase};
use crate::bindings::Microsoft::UI::Xaml::Controls::{Border, TextBox};
use crate::menu::{Item, Row};
use crate::bindings::Microsoft::UI::Xaml::{FocusState, FrameworkElement, UIElement, Visibility};
use crate::search_query as sq;
use crate::state::{find, keep, load, text, with, State, View};
use crate::ui;

/// The hint line when nothing is wrong.
const TIP: &str = "Enter goes to the results: Enter there opens, Ctrl+Enter shows it in the tree, Esc comes back here.   ? lists everything the box understands.";

/// The Filter chip's words, from the Filter box (`typed`): what it holds is applied, or is a
/// moment from being applied; a cleared box means the filtered view is about to go.
fn filter_chip(typed: &str) -> Option<String> {
    let f = typed.trim();
    (!f.is_empty()).then(|| format!("Filter: {f}   \u{2715}"))
}

#[test]
fn the_filter_chip_follows_the_filter_box() {
    assert_eq!(filter_chip("*.log").as_deref(), Some("Filter: *.log   \u{2715}"));
    assert_eq!(filter_chip(""), None, "cleared: the view is about to go");
    assert_eq!(filter_chip("  "), None);
}

/// The help list as XAML: each example a button named `{prefix}{line}_{example}`.
fn help_xaml(prefix: &str, intro: (&str, &str)) -> String {
    let mut x = format!(r##"<StackPanel {} Spacing="6">"##, ui::NS);
    if !intro.1.is_empty() {
        x += &ui::note_with(r#"Margin="0,0,0,4""#, intro.0, intro.1);
    }
    for (i, (examples, what)) in sq::help().iter().enumerate() {
        x += r##"<Grid ColumnSpacing="12"><Grid.ColumnDefinitions><ColumnDefinition Width="230"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions><StackPanel Orientation="Horizontal" Spacing="4">"##;
        for (j, e) in examples.iter().enumerate() {
            x += &format!(
                r##"<Button x:Name="{prefix}{i}_{j}" Padding="6,1" FontSize="{{$fs12}}" FontFamily="Consolas" Background="{{$hover}}" BorderThickness="0" ToolTipService.ToolTip="Put it in the search box"><TextBlock Text="{}"/></Button>"##,
                ui::esc(e)
            );
        }
        x += &format!(
            r##"</StackPanel><TextBlock Grid.Column="1" Text="{}" FontSize="{{$fs12}}" Foreground="{{$text3}}" TextWrapping="Wrap" VerticalAlignment="Center"/></Grid>"##,
            ui::esc(what)
        );
    }
    x + "</StackPanel>"
}

impl State {
    /// The parts of the Search bar made at run time, once: the help, the empty state.
    pub(crate) fn search_ui_build(&mut self) {
        if self.search.ui_built {
            return;
        }
        self.search.ui_built = true;
        let help = sq::help();
        for (host, prefix, intro) in [
            ("SearchHelpHost", "SxHelp", ("", "")),
            ("SearchEmptyHost", "SxEmpty", ("Type a name", "to find it in this scan (and on the drives chosen in Search in). The filters under the box write their words into it. Or start from an example:")),
        ] {
            let Ok(h) = find::<Border>(&self.root, host) else { continue };
            let Ok(content) = load::<UIElement>(&help_xaml(prefix, intro)) else { continue };
            let _ = h.SetChild(&content);
            let Ok(fe) = content.cast::<FrameworkElement>() else { continue };
            for (i, (examples, _)) in help.iter().enumerate() {
                for (j, e) in examples.iter().enumerate() {
                    let e: &'static str = e;
                    if let Ok(b) = find::<ButtonBase>(&fe, &format!("{prefix}{i}_{j}")) {
                        if let Ok(t) = b.Click(move |_, _| {
                            with(|s| s.search_example(e));
                        }) {
                            keep(t);
                        }
                    }
                }
            }
        }
        self.search_chips_build();
        self.search_box_state();
    }

    /// The filter chips under the box: a button that shows the chip (and takes its words out
    /// of the box when lit) and a menu of options that write words into the box.
    fn search_chips_build(&mut self) {
        let Ok(host) = find::<Border>(&self.root, "SearchChips") else { return };
        let today = sq::today();
        let mut x = format!(r##"<StackPanel {} Orientation="Horizontal" Spacing="6">"##, ui::NS);
        for (k, chip) in sq::CHIPS.iter().enumerate() {
            // its options: a menu drawn and run as every menu (menu.rs)
            let rows: Vec<Row> = chip.options(&today).iter().enumerate().map(|(i, (label, _))| Row::Item(Item::new(&format!("Ck{k}_{i}"), &ui::esc(label)))).collect();
            let items = crate::menu::xaml(&format!("ChipFly{k}"), &format!("Chip{k}"), "Bottom", &rows);
            x += &format!(
                // one control per chip: the words and its arrow in one button, so the two can't differ in size
                r##"<Button x:Name="Chip{k}" {off} ToolTipService.ToolTip="Pick a filter: its words go into the search box. Lit: click to take them out again."><FlyoutBase.AttachedFlyout>{items}</FlyoutBase.AttachedFlyout><StackPanel Orientation="Horizontal" Spacing="6"><TextBlock x:Name="ChipText{k}" Text="{t}" MaxWidth="280" TextTrimming="CharacterEllipsis" VerticalAlignment="Center"/><FontIcon x:Name="ChipArrow{k}" Glyph="&#xE70D;" FontSize="{{$fs9}}" VerticalAlignment="Center" Margin="0,1,0,0"/></StackPanel></Button>"##,
                t = ui::esc(chip.title()),
                off = crate::look::pick(crate::look::Pick::Chip, false),
            );
        }
        // the scan's Filter box, which narrows what Search looks in: shown lit while a filter is
        // on, and a click takes it off (the box itself is hidden on this tab; Astra R08)
        x += &format!(
            r##"<Button x:Name="ChipFilter" {on} Visibility="Collapsed" ToolTipService.ToolTip="The Filter box narrows the scan Search looks in. Click to take the filter off."><TextBlock x:Name="ChipFilterText" MaxWidth="280" TextTrimming="CharacterEllipsis" VerticalAlignment="Center"/></Button>"##,
            on = crate::look::pick(crate::look::Pick::Chip, true),
        );
        x += "</StackPanel>";
        let Ok(content) = load::<UIElement>(&x) else { return };
        let _ = host.SetChild(&content);
        let Ok(fe) = content.cast::<FrameworkElement>() else { return };
        for (k, chip) in sq::CHIPS.iter().enumerate() {
            if let Err(e) = crate::menu::bind(&fe, &format!("ChipFly{k}"), crate::menu::How::Button) {
                eprintln!("chip {k}: {e:?}");
            }
            for (name, open) in [(format!("Chip{k}"), false), (format!("ChipMenu{k}"), true)] {
                if let Ok(b) = find::<ButtonBase>(&fe, &name) {
                    if let Ok(t) = b.Click(move |_, _| {
                        with(|s| s.search_chip_click(k, open));
                    }) {
                        keep(t);
                    }
                }
            }
            for i in 0..chip.options(&today).len() {
                if let Ok(m) = find::<ButtonBase>(&fe, &format!("Ck{k}_{i}")) {
                    if let Ok(t) = m.Click(move |_, _| {
                        with(|s| s.search_chip_pick(k, i));
                    }) {
                        keep(t);
                    }
                }
            }
        }
        if let Ok(b) = find::<ButtonBase>(&fe, "ChipFilter") {
            if let Ok(t) = b.Click(|_, _| {
                with(|s| s.set_filter(""));
            }) {
                keep(t);
            }
        }
        self.search.chips = Some(fe);
        self.search_filter_chip();
    }

    /// The Filter chip: the pattern in the Filter box (applied or being applied), or hidden.
    pub(crate) fn search_filter_chip(&self) {
        let Some(fe) = &self.search.chips else { return };
        let on = filter_chip(&self.filter_text);
        if let Some(label) = &on {
            text(fe, "ChipFilterText", label);
        }
        if let Ok(e) = find::<UIElement>(fe, "ChipFilter") {
            let _ = e.SetVisibility(if on.is_some() { Visibility::Visible } else { Visibility::Collapsed });
        }
    }

    /// A chip was clicked: lit, its words come out of the box; otherwise (or on its arrow) its
    /// options show.
    pub(crate) fn search_chip_click(&mut self, k: usize, open: bool) {
        let Some(&chip) = sq::CHIPS.get(k) else { return };
        let lit = sq::lit(&self.search.query)[k].is_some();
        if lit && !open {
            let t = sq::remove(&self.search.query, chip);
            let at = t.len();
            self.search_set_box(&t, at);
            return;
        }
        let Some(fe) = self.search.chips.clone() else { return };
        if let (Ok(m), Ok(b)) = (find::<FlyoutBase>(&fe, &format!("ChipFly{k}")), find::<FrameworkElement>(&fe, &format!("Chip{k}"))) {
            let _ = m.ShowAt(&b);
        }
    }

    /// Option `i` of chip `k`: its word goes into the box (replacing the chip's word).
    pub(crate) fn search_chip_pick(&mut self, k: usize, i: usize) {
        let Some(&chip) = sq::CHIPS.get(k) else { return };
        let Some((_, pick)) = chip.options(&sq::today()).into_iter().nth(i) else { return };
        let q = self.search.query.clone();
        let (t, at) = match pick {
            sq::Pick::Term(term) => sq::put(&q, chip, &term),
            sq::Pick::Prompt(kw) => sq::put(&q, chip, kw),
            sq::Pick::Modifier(m) => sq::add_modifier(&q, m),
            sq::Pick::Folder => {
                let Some(dir) = crate::dialogs::pick_folders(self.hwnd, false).pop() else { return };
                sq::put(&q, chip, &sq::folder_term(&dir.display().to_string()))
            }
        };
        self.search_set_box(&t, at);
    }

    /// The chips lit from the words in the box.
    fn search_chips_state(&self) {
        let Some(fe) = &self.search.chips else { return };
        let lit = sq::lit(&self.search.query);
        for (k, chip) in sq::CHIPS.iter().enumerate() {
            let label = match &lit[k] {
                Some(v) => format!("{}: {v}   \u{2715}", chip.title()),
                None => chip.title().to_string(),
            };
            text(fe, &format!("ChipText{k}"), &label);
            // lit, the chip ends in its cross; the arrow is for a chip that opens its options
            if let Ok(a) = find::<UIElement>(fe, &format!("ChipArrow{k}")) {
                let _ = a.SetVisibility(if lit[k].is_some() { Visibility::Collapsed } else { Visibility::Visible });
            }
            for name in [format!("Chip{k}"), format!("ChipMenu{k}")] {
                crate::look::paint(fe, &name, crate::look::Pick::Chip, lit[k].is_some());
            }
        }
        self.search_filter_chip();
    }

    /// An example from the help: added to what is typed.
    fn search_example(&mut self, e: &str) {
        if let Ok(f) = find::<FlyoutBase>(&self.root, "SearchHelpFly") {
            let _ = f.Hide();
        }
        let (t, at) = sq::append(&self.search.query, e);
        self.search_set_box(&t, at);
    }

    /// Put `t` in the box with the caret at byte `at`, and search for it.
    pub(crate) fn search_set_box(&mut self, t: &str, at: usize) {
        if let Ok(b) = find::<TextBox>(&self.root, "SearchBox") {
            let _ = b.SetText(&t.into());
            let _ = b.cast::<UIElement>().and_then(|u| u.Focus(FocusState::Programmatic));
            let _ = b.Select(sq::utf16_at(t, at) as i32, 0);
        }
        // the box's own TextChanged may come later (or while the state is busy): not waited for
        self.search_typed_at(t.to_string(), at);
    }

    /// The box changed (its TextChanged), the caret at `caret16` (UTF-16 units).
    pub(crate) fn search_typed(&mut self, t: String, caret16: usize) {
        let at = sq::byte_at(&t, caret16);
        self.search_typed_at(t, at);
    }

    fn search_typed_at(&mut self, t: String, at: usize) {
        self.search_changed(t);
        let exts: Vec<String> = self.exts.iter().take(60).map(|e| e.ext.clone()).collect();
        let s = sq::suggest(&self.search.query, at, &exts);
        if s != self.search.suggest {
            self.search.suggest = s;
            self.search.highlight = None;
            self.search_suggest_render();
        }
    }

    /// The suggestion list under the box (hidden when there is none).
    fn search_suggest_render(&mut self) {
        let Ok(host) = find::<Border>(&self.root, "SearchSuggest") else { return };
        let shown = self.view == View::Search && self.search.suggest.is_some();
        let _ = host.cast::<UIElement>().and_then(|u| u.SetVisibility(if shown { Visibility::Visible } else { Visibility::Collapsed }));
        let Some(s) = self.search.suggest.clone().filter(|_| shown) else { return };
        let mut x = format!(r##"<StackPanel {} Spacing="1">"##, ui::NS);
        for (i, (label, _)) in s.items.iter().enumerate() {
            let bg = if self.search.highlight == Some(i) { crate::tokens::refer("selected") } else { "Transparent".to_string() };
            x += &format!(
                r##"<Button x:Name="SxSug{i}" HorizontalAlignment="Stretch" HorizontalContentAlignment="Left" Padding="8,3" FontSize="{{$fs12}}" BorderThickness="0" Background="{bg}" IsTabStop="False"><TextBlock Text="{}" FontFamily="Consolas"/></Button>"##,
                ui::esc(label)
            );
        }
        x += r##"<TextBlock Text="Up and Down pick, Enter or Tab takes it, Esc closes" FontSize="{$fs11}" Foreground="{$faint}" Margin="8,2,8,2"/></StackPanel>"##;
        let Ok(content) = load::<UIElement>(&x) else { return };
        let _ = host.SetChild(&content);
        let Ok(fe) = content.cast::<FrameworkElement>() else { return };
        for i in 0..s.items.len() {
            if let Ok(b) = find::<ButtonBase>(&fe, &format!("SxSug{i}")) {
                if let Ok(t) = b.Click(move |_, _| {
                    with(|st| st.search_suggest_take(i));
                }) {
                    keep(t);
                }
            }
        }
    }

    fn search_suggest_close(&mut self) {
        if self.search.suggest.is_some() {
            self.search.suggest = None;
            self.search.highlight = None;
            self.search_suggest_render();
        }
    }

    fn search_suggest_take(&mut self, i: usize) {
        let Some(s) = self.search.suggest.take() else { return };
        self.search.highlight = None;
        self.search_suggest_render();
        if let Some((t, at)) = sq::take(&self.search.query, &s, i) {
            self.search_set_box(&t, at);
        }
    }

    /// A key in the search box, before the box sees it. True when it was used here: the
    /// suggestions never take a key from plain typing.
    pub(crate) fn search_box_key(&mut self, key: i32) -> bool {
        let open = self.search.suggest.as_ref().map_or(0, |s| s.items.len());
        match sq::box_key(key, open, self.search.highlight) {
            sq::BoxKey::Highlight(h) => {
                self.search.highlight = h;
                self.search_suggest_render();
                true
            }
            sq::BoxKey::Take(i) => {
                self.search_suggest_take(i);
                true
            }
            sq::BoxKey::Close => {
                self.search_suggest_close();
                true
            }
            sq::BoxKey::Results => {
                self.search_suggest_close();
                self.search_note();
                self.search_box_down();
                true
            }
            sq::BoxKey::Pass => false,
        }
    }

    /// The hint line and the empty state, for what is typed now.
    pub(crate) fn search_box_state(&mut self) {
        self.search_reads();
        self.search_hint_state();
        self.search_chips_state();
        let empty = self.view == View::Search && self.search.query.trim().is_empty();
        if let Ok(e) = find::<UIElement>(&self.root, "SearchEmpty") {
            let _ = e.SetVisibility(if empty { Visibility::Visible } else { Visibility::Collapsed });
        }
        self.search_saved_state();
    }

    /// The hint line under the box: the tip, or what can't be understood. Its own function,
    /// because a scan that finishes under the Search tab changes the answer without a keystroke
    /// (times-14).
    pub(crate) fn search_hint_state(&mut self) {
        let q = Query::parse(&self.search.reads.plain);
        let mut errors: Vec<String> = q.errors().to_vec();
        if let Some(e) = &self.search.reads.error {
            errors.push(e.clone());
        }
        // dupe: is a name match, and Delete sits beside the list it makes (Astra R07)
        let names_only = Query::words(&self.search.reads.plain).iter().any(|w| w.key == sprawl_core::query::WordKey::Dupe && !w.not);
        let hint = if errors.is_empty() && names_only {
            "Same name: the names match (any case); contents are not compared, so these may not be copies.".to_string()
        } else if errors.is_empty() {
            TIP.to_string()
        } else {
            let n = errors.len();
            format!("{} {}: {}", if n == 1 { "This word" } else { "These words" }, "can't be understood, so nothing is searched", errors.join("   ·   "))
        };
        text(&self.root, "SearchHint", &hint);
        if let Ok(t) = find::<crate::bindings::Microsoft::UI::Xaml::Controls::TextBlock>(&self.root, "SearchHint") {
            let colour = if errors.is_empty() { crate::tokens::refer("text3") } else { crate::tokens::refer("warn") };
            if let Ok(b) = load::<crate::bindings::Microsoft::UI::Xaml::Media::Brush>(&format!(r##"<SolidColorBrush {} Color="{colour}"/>"##, ui::NS)) {
                let _ = t.SetForeground(&b);
            }
        }
    }

    /// Keep a history of searches (on unless switched off).
    fn search_keeps_history(&self) -> bool {
        self.settings.bool("searchHistory") != Some(false)
    }

    pub(crate) fn search_history_changed(&mut self) {
        if !self.search_keeps_history() {
            self.clear_recent_searches();
        } else {
            self.search_saved_state();
        }
    }

    pub(crate) fn clear_recent_searches(&mut self) {
        if crate::settings::read_only() { return; }
        let h = self.search.history.get_or_insert_with(sq::history_load);
        h.recent.clear();
        sq::history_save(h);
        self.search_saved_state();
    }

    /// A search was used (Enter to the results, a result opened or shown in the tree): it
    /// goes first among the recent ones, unless the history is off.
    pub(crate) fn search_note(&mut self) {
        if !self.search_keeps_history() || !Query::parse(&self.search.reads.plain).errors().is_empty() || self.search.reads.error.is_some() {
            return;
        }
        let h = self.search.history.get_or_insert_with(sq::history_load);
        if h.note(&self.search.query) {
            sq::history_save(h);
            self.search_saved_state();
        }
    }

    /// The saved and recent searches button at the right of the box: its menu is made again
    /// only when what it lists changes.
    fn search_saved_state(&mut self) {
        if !self.search.ui_built {
            return;
        }
        let Ok(host) = find::<Border>(&self.root, "SearchSaved") else { return };
        let keep_on = self.search_keeps_history();
        let mut h = self.search.history.get_or_insert_with(sq::history_load).clone();
        if !keep_on { h.recent.clear(); }
        let q = self.search.query.trim().to_string();
        let pinned = h.is_pinned(&q);
        let shape = format!("{}|{}|{}|{keep_on}", h.to_text(), q.is_empty(), pinned);
        if shape == self.search.saved_shape {
            return;
        }
        self.search.saved_shape = shape;
        // (label, what it does)
        let mut items: Vec<(String, SavedAct)> = Vec::new();
        // its menu: drawn and run as every menu (menu.rs)
        let mut rows: Vec<Row> = Vec::new();
        let mut item = |rows: &mut Vec<Row>, label: String, act: SavedAct, icon: &str, enabled: bool| {
            let i = items.len();
            rows.push(Row::Item(Item::new(&format!("SxSv{i}"), &ui::esc(&label)).icon(icon).off(!enabled)));
            items.push((label, act));
        };
        for p in &h.pinned {
            item(&mut rows, p.clone(), SavedAct::Use(p.clone()), "&#xE718;", true);
        }
        if !h.pinned.is_empty() && !h.recent.is_empty() {
            rows.push(Row::Sep);
        }
        for r in &h.recent {
            item(&mut rows, r.clone(), SavedAct::Use(r.clone()), "&#xE81C;", true);
        }
        if h.pinned.is_empty() && h.recent.is_empty() {
            let none = if keep_on { "No saved or recent searches yet" } else { "No saved searches" };
            item(&mut rows, none.into(), SavedAct::Nothing, "", false);
        }
        rows.push(Row::Sep);
        if pinned {
            item(&mut rows, "Unpin this search".into(), SavedAct::Unpin(q.clone()), "&#xE77A;", true);
        } else {
            item(&mut rows, "Pin this search".into(), SavedAct::Pin(q.clone()), "&#xE718;", !q.is_empty());
        }
        item(&mut rows, "Clear recent searches".into(), SavedAct::Clear, "&#xE74D;", !h.recent.is_empty());
        let i = items.len();
        rows.push(Row::Toggle { name: format!("SxSv{i}"), text: "Keep a history of searches".into(), checked: keep_on, key: String::new(), mods: String::new(), tip: String::new() });
        items.push((String::new(), SavedAct::Keep));
        let x = format!(
            r##"<Button {} x:Name="SxSaved" Height="32" Padding="10,3" ToolTipService.ToolTip="Saved and recent searches"><FontIcon Glyph="&#xE81C;" FontSize="{{$fs14}}"/><Button.Flyout>{}</Button.Flyout></Button>"##,
            ui::NS,
            crate::menu::xaml("SxSavedFly", "SxSaved", "BottomEdgeAlignedRight", &rows)
        );
        let Ok(content) = load::<UIElement>(&x) else { return };
        let _ = host.SetChild(&content);
        let Ok(fe) = content.cast::<FrameworkElement>() else { return };
        if let Err(e) = crate::menu::bind(&fe, "SxSavedFly", crate::menu::How::Button) {
            eprintln!("saved searches: {e:?}");
        }
        for (i, (_, act)) in items.into_iter().enumerate() {
            // the history's check, however it is flipped (a click, Enter, Space, a screen
            // reader's Toggle), sets keeping to match it: once, and not when it is so already
            if matches!(act, SavedAct::Keep) {
                let _ = crate::menu::on_mark(&fe, &format!("SxSv{i}"), |on| {
                    with(|s| {
                        if s.search_keeps_history() != on {
                            s.search_saved_pick(SavedAct::Keep);
                        }
                    });
                });
                continue;
            }
            if let Ok(m) = find::<ButtonBase>(&fe, &format!("SxSv{i}")) {
                if let Ok(t) = m.Click(move |_, _| {
                    let act = act.clone();
                    with(|s| s.search_saved_pick(act));
                }) {
                    keep(t);
                }
            }
        }
    }

    /// Open the saved searches menu (a dev step for screenshots).
    pub(crate) fn search_saved_open(&mut self) {
        eprintln!("saved searches: {:?}", self.search.history);
        let Ok(host) = find::<Border>(&self.root, "SearchSaved") else { return };
        let Some(fe) = host.Child().ok().and_then(|c| c.cast::<FrameworkElement>().ok()) else { return };
        if let (Ok(m), Ok(b)) = (find::<FlyoutBase>(&fe, "SxSavedFly"), find::<FrameworkElement>(&fe, "SxSaved")) {
            let _ = m.ShowAt(&b);
        }
    }

    fn search_saved_pick(&mut self, act: SavedAct) {
        if matches!(act, SavedAct::Clear) {
            return self.clear_recent_searches();
        }
        if matches!(act, SavedAct::Keep) {
            let mut staged = self.settings.clone();
            staged.set_bool("searchHistory", !self.search_keeps_history());
            return match staged.save() {
                Ok(()) => { self.settings = staged; self.search_history_changed(); }
                Err(e) => text(&self.root, "SearchInfo", &format!("Couldn't save search history preference: {e}")),
            };
        }
        let h = self.search.history.get_or_insert_with(sq::history_load);
        match act {
            SavedAct::Use(q) => {
                let at = q.len();
                self.search_set_box(&q, at);
                return;
            }
            SavedAct::Pin(q) => h.pin(&q),
            SavedAct::Unpin(q) => h.unpin(&q),
            SavedAct::Clear | SavedAct::Keep => return,
            SavedAct::Nothing => return,
        }
        if let Some(h) = &self.search.history {
            sq::history_save(h);
        }
        self.search_saved_state();
    }
}

/// What an item of the saved searches menu does.
#[derive(Clone)]
enum SavedAct {
    Use(String),
    Pin(String),
    Unpin(String),
    Clear,
    Keep,
    Nothing,
}

use windows_core::Interface;
