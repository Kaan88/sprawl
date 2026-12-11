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
        assert!(ALERTS_KEPT.starts_with(ALERTS));
    }
}
