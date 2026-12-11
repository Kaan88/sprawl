//! Startup and scan completion choices shared by both front ends.

/// The tabs Sprawl can open on, in the order of `prefs::OPEN_ON` after "the tab used last".
pub const START_TABS: [&str; 5] = ["TabTree", "TabFiles", "TabAdvisor", "TabCleaners", "TabSearch"];

/// The "Open Sprawl on" setting as an index into `prefs::OPEN_ON` (0: the tab used last).
pub fn start_choice(v: Option<f64>) -> usize {
    v.filter(|v| v.is_finite() && *v >= 0.0).map_or(0, |v| (v as usize).min(START_TABS.len()))
}

/// The tab to open at start. A folder given on the command line or by Explorer is scanned and
/// shown in Tree View; the restart as administrator from the Advisor goes back to the Advisor;
/// otherwise the setting, where 0 is the tab used last (Tree View when none is known).
pub fn start_tab(choice: usize, last: Option<&str>, folder: bool, advisor_restart: bool) -> &'static str {
    if advisor_restart {
        return "TabAdvisor";
    }
    if folder {
        return "TabTree";
    }
    match choice {
        1..=5 => START_TABS[choice - 1],
        _ => last.and_then(|l| START_TABS.iter().find(|t| **t == l).copied()).unwrap_or("TabTree"),
    }
}

/// The visible name of an eligible startup tab.
pub fn tab_name(tab: &str) -> &'static str {
    START_TABS.iter().position(|id| *id == tab).map_or("", |i| crate::prefs::OPEN_ON[i + 1])
}

/// Whether a completed scan should open Advisor. Diagnostic runs keep their requested view.
pub fn open_advisor_after_scan(choice: Option<f64>, cancelled: bool, diagnostic: bool) -> bool {
    choice == Some(1.0) && !cancelled && !diagnostic
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_tab() {
        // the setting
        assert_eq!(start_tab(1, Some("TabSearch"), false, false), "TabTree");
        assert_eq!(start_tab(2, None, false, false), "TabFiles");
        assert_eq!(start_tab(3, None, false, false), "TabAdvisor");
        assert_eq!(start_tab(4, None, false, false), "TabCleaners");
        assert_eq!(start_tab(5, None, false, false), "TabSearch");
        // the tab used last, the default; Tree View when none (or an odd one) is known
        assert_eq!(start_tab(0, Some("TabCleaners"), false, false), "TabCleaners");
        assert_eq!(start_tab(0, None, false, false), "TabTree");
        assert_eq!(start_tab(0, Some("TabAbout"), false, false), "TabTree");
        // a folder from Explorer or the command line: scanned, in Tree View, whatever the setting
        for c in 0..=5 {
            assert_eq!(start_tab(c, Some("TabSearch"), true, false), "TabTree");
            // the restart as administrator from the Advisor goes back to the Advisor
            assert_eq!(start_tab(c, Some("TabSearch"), true, true), "TabAdvisor");
        }
        // the setting as stored
        assert_eq!(start_choice(None), 0);
        assert_eq!(start_choice(Some(4.0)), 4);
        assert_eq!(start_choice(Some(99.0)), 5);
        assert_eq!(start_choice(Some(-1.0)), 0);
        assert_eq!(start_choice(Some(f64::NAN)), 0);
        // one start tab for each choice after the first
        assert_eq!(START_TABS.len() + 1, crate::prefs::OPEN_ON.len());
        for (i, t) in START_TABS.iter().enumerate() {
            assert_eq!(tab_name(t), crate::prefs::OPEN_ON[i + 1]);
        }
    }
}
