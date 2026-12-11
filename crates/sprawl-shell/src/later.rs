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

/// Delete from a Search result, and the Delete and Overwrite rows of its menu.
pub const SEARCH_DELETE: &str = returns_in!("Delete from Search results", "returns");
pub const SEARCH_ROWS: &str = returns_in!("Delete and Overwrite on Search results", "return");

/// The Theme options whose look is not drawn yet.
pub const THEME: &str = returns_in!("This theme option", "returns");

/// Choosing the program that uninstalls an application (its Browse button in Settings).
pub const UNINSTALLER: &str = returns_in!("Choosing an uninstaller", "returns");

/// What a control says that is not wired yet and belongs to 2.0: the one wording for them all
/// (the keep list's Add and Remove, registry Put back, administrator and Explorer, updates,
/// manual Delete, and the rest of what Settings cannot act on yet).
pub const SOON: &str = "Not available yet: it comes before 2.0 ships.";

/// The same two notes for a row with little room under its label (a text box beside it).
pub const SOON_SHORT: &str = "Comes before 2.0 ships.";
pub const UNINSTALLER_SHORT: &str = "Returns in Sprawl 2.1.";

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
        assert_eq!(SEARCH_DELETE, "Delete from Search results returns in Sprawl 2.1.");
        assert_eq!(SEARCH_ROWS, "Delete and Overwrite on Search results return in Sprawl 2.1.");
        assert_eq!(THEME, "This theme option returns in Sprawl 2.1.");
        assert_eq!(UNINSTALLER, "Choosing an uninstaller returns in Sprawl 2.1.");
        assert_eq!(SOON_SHORT, "Comes before 2.0 ships.");
        assert_eq!(UNINSTALLER_SHORT, "Returns in Sprawl 2.1.");
    }
}
