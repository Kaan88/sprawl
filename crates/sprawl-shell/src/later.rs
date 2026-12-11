//! The one wording for what 1.0.16 had and 2.0 has not brought back yet. Every place that says
//! it (the Settings alert rows, the MCP copy buttons, the `--mcp` reply) uses these, so the
//! version and the phrasing change in one place.

/// The 2.0 wording itself (the only place the release is written for 2.0).
#[macro_export]
macro_rules! soon_text {
    () => {
        "Comes before 2.0 ships."
    };
}

/// "<what> <verb> in Sprawl 2.1." (the only place the version is written)
macro_rules! returns_in {
    ($what:literal, $verb:literal) => {
        concat!($what, " ", $verb, " in Sprawl 2.1.")
    };
}

/// Under every alert row in Settings: the drive and folder-growth alerts, and what they read.
pub const ALERTS: &str = returns_in!("Alerts", "return");

/// Everywhere the AI shows: its provider, Ask the AI, Find more with AI, the request log, what
/// it said about folders, and the rules it proposes.
pub const AI: &str = returns_in!("AI", "returns");

/// The community cleaners: fetching them, and how often.
pub const COMMUNITY: &str = returns_in!("Community downloads", "return");

/// The greyed Overwrite row of a Search result's menu (its Delete and Delete Permanently work on
/// the results of the scan on screen).
pub const SEARCH_ROWS: &str = returns_in!("Overwrite", "returns");

/// A Delete of Search's results from other drives or saved scans: refused, nothing deleted.
pub const OTHER_PLACE_DELETE: &str = concat!(returns_in!("Deleting results from other drives or saved scans", "returns"), " Nothing was deleted.");

/// The Theme options whose look is not drawn yet, and what the page says of the rest.
pub const THEME: &str = returns_in!("This theme option", "returns");
pub const THEME_REST: &str = returns_in!("The other theme options", "return");

/// Choosing the program that uninstalls an application (its Browse button in Settings).
pub const UNINSTALLER: &str = "Returns in Sprawl 2.1.";

/// The administrator permissions whose features return in 2.1 (handing an application to the
/// uninstaller, Claude Code and Codex, MCP tools reading the disk), under their switches.
pub const PERMISSIONS: &str = "Returns in Sprawl 2.1.";

/// The one wording for what is not wired yet and belongs to 2.0 (the keep list's Add and Remove,
/// registry Put back, administrator and Explorer, updates, and the rest of what
/// Settings cannot act on yet). Short, so it fits under a label beside a text box.
pub const SOON: &str = soon_text!();

/// "<what> Comes before 2.0 ships.", for a note that says what is missing.
#[macro_export]
macro_rules! soon {
    ($what:literal) => {
        concat!($what, " ", $crate::soon_text!())
    };
}

/// On the MCP copy buttons, and the error `--mcp` answers every request with.
pub const MCP: &str = returns_in!("MCP", "returns");

/// The Settings alert rows' short note: the choice is kept, nothing acts on it in 2.0.
pub const ALERTS_KEPT: &str = "Alerts return in Sprawl 2.1. Your choice is kept.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_notes_name_the_same_release_in_the_same_words() {
        assert_eq!(ALERTS, "Alerts return in Sprawl 2.1.");
        assert_eq!(MCP, "MCP returns in Sprawl 2.1.");
        assert_eq!(AI, "AI returns in Sprawl 2.1.");
        assert_eq!(COMMUNITY, "Community downloads return in Sprawl 2.1.");
        assert!(ALERTS_KEPT.starts_with(ALERTS));
        assert_eq!(SEARCH_ROWS, "Overwrite returns in Sprawl 2.1.");
        assert_eq!(OTHER_PLACE_DELETE, "Deleting results from other drives or saved scans returns in Sprawl 2.1. Nothing was deleted.");
        assert_eq!(THEME, "This theme option returns in Sprawl 2.1.");
        assert_eq!(UNINSTALLER, "Returns in Sprawl 2.1.");
        assert_eq!(SOON, "Comes before 2.0 ships.");
        assert_eq!(crate::soon!("Growth"), "Growth Comes before 2.0 ships.");
        assert_eq!(THEME_REST, "The other theme options return in Sprawl 2.1.");
    }
}
