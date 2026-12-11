//! The scan coverage card in WinUI.

use sprawl_core::ScanMethod;
pub(crate) use sprawl_shell::coverage::{network_roots, Coverage};
use sprawl_shell::coverage::{rows, Seen};
use crate::state::State;
use crate::ui::esc;

impl State {
    /// The Details link: what this scan covered, in a card.
    pub(crate) fn coverage_details(&mut self) {
        let (Some(t), Some(c)) = (self.tree.clone(), self.coverage.as_ref()) else { return };
        let network = c.network;
        // kinds only: no drive is asked for its name or anything else (a network one may hang)
        let drives = crate::win32::fixed_drives();
        let csv = t.method == ScanMethod::Csv;
        let seen = Seen {
            method: t.method,
            errors: t.errors,
            when: crate::format::fmt_time(if csv { self.scan_began } else { self.scan_taken }),
            secs: self.scan_secs,
            network,
            drives: &drives,
            filter: &self.filter,
        };
        let body: String = rows(c, &seen)
            .into_iter()
            .map(|(label, text)| {
                format!(
                    r##"<Grid ColumnSpacing="14" Margin="0,0,0,8"><Grid.ColumnDefinitions><ColumnDefinition Width="92"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions><TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$text3}}"/><TextBlock Grid.Column="1" Text="{}" FontSize="{{$fs13}}" Foreground="{{$text1}}" TextWrapping="Wrap" IsTextSelectionEnabled="True"/></Grid>"##,
                    esc(label),
                    // line by line: esc turns a line break into a replacement character
                    text.split('\n').map(esc).collect::<Vec<_>>().join("&#10;")
                )
            })
            .collect();
        self.tell_rich("What this scan covers", format!(r##"<StackPanel MaxWidth="620">{body}</StackPanel>"##));
    }
}
