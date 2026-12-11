//! The one wording for what 1.0.16 had and 2.0 has not brought back yet. Every place that says
//! it (the Settings alert rows, the MCP copy buttons, the `--mcp` reply) uses these, so the
//! version and the phrasing change in one place.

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

/// Settings > Scanning's Add folder (the system's folder dialog): the program folders already
/// listed are kept, and each can be removed.
pub const PROGRAM_FOLDERS: &str = returns_in!("Adding program folders", "returns");

/// Settings > Search's column switches. The results table's own column menu shows and hides
/// them in 2.0 (a right-click on its titles).
pub const SEARCH_COLUMNS: &str = concat!("Right-click a column title instead. ", returns_in!("This switch", "returns"));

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
        assert_eq!(PROGRAM_FOLDERS, "Adding program folders returns in Sprawl 2.1.");
        assert_eq!(SEARCH_COLUMNS, "Right-click a column title instead. This switch returns in Sprawl 2.1.");
        assert_eq!(THEME_REST, "The other theme options return in Sprawl 2.1.");
    }
}
