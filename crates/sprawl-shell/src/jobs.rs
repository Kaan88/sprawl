//! What is running now, for the activity pill beside the tabs (both front ends): the jobs listed
//! from the state each frame, the pill's one line, and the rule that a job shorter than 0.4 s
//! is never listed (a quick sort or filter would only flicker). Nothing here starts or stops a
//! job: the front end reads its own state into a [`Running`] and shows what comes back.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// What is running now, read from the state each frame.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Running {
    /// A scan, and what it scans.
    pub scan: Option<String>,
    /// The filter box's filter being made.
    pub filtering: bool,
    /// Search's matches being sorted on a worker.
    pub sorting: bool,
    /// Search indexing the scan on screen.
    pub names: bool,
    /// Drives or saved scans Search is reading.
    pub drives: Vec<String>,
    /// The Cleaners tab reading the cleaners' folders.
    pub cleaners_read: bool,
    /// Community cleaners being fetched.
    pub fetch: bool,
    /// The Cleaners preview counting what a clean-up would remove.
    pub preview: bool,
    /// The Advisor's check of the scan.
    pub check: bool,
    /// The AI looking at the scan.
    pub ai: bool,
    /// The duplicate search.
    pub dupes: bool,
    /// A clean-up, and the tab it was started from (its command).
    pub cleanup: Option<&'static str>,
}

/// One running job: what it is called (steady text: no counts), and the tab that owns it.
#[derive(Clone, PartialEq, Debug)]
pub struct Job {
    pub key: &'static str,
    pub what: String,
    /// The command that opens the owning tab.
    pub tab: &'static str,
}

/// The jobs to list, the one the user waits on most first: a clean-up, a scan, then the rest.
pub fn jobs(r: &Running) -> Vec<Job> {
    let mut v = Vec::new();
    let mut add = |key: &'static str, what: String, tab: &'static str| v.push(Job { key, what, tab });
    if let Some(tab) = r.cleanup {
        add("cleanup", "Cleaning up".into(), tab);
    }
    if let Some(s) = &r.scan {
        add("scan", format!("Scanning {s}"), "TabTree");
    }
    if r.filtering {
        add("filter", "Filtering".into(), "TabTree");
    }
    if r.check {
        add("check", "Advisor: checking the scan".into(), "TabAdvisor");
    }
    if r.ai {
        add("ai", "Advisor: the AI is looking".into(), "TabAdvisor");
    }
    if r.dupes {
        add("dupes", "Advisor: finding duplicates".into(), "TabAdvisor");
    }
    if r.cleaners_read {
        add("clread", "Cleaners: reading their folders".into(), "TabCleaners");
    }
    if r.preview {
        add("preview", "Cleaners: counting the preview".into(), "TabCleaners");
    }
    if r.fetch {
        add("fetch", "Cleaners: fetching community cleaners".into(), "TabCleaners");
    }
    if r.names {
        add("names", "Search: indexing this scan".into(), "TabSearch");
    }
    if !r.drives.is_empty() {
        add("drives", format!("Search: reading {}", r.drives.join(", ")), "TabSearch");
    }
    if r.sorting {
        add("sort", "Search: sorting".into(), "TabSearch");
    }
    v
}

/// The pill's one line: the first job, and how many more.
pub fn summary(jobs: &[Job]) -> (String, String) {
    match jobs {
        [] => (String::new(), String::new()),
        [one] => (one.what.clone(), String::new()),
        [first, rest @ ..] => (first.what.clone(), format!("+{}", rest.len())),
    }
}

/// Jobs shorter than this are not listed: a quick sort or filter would only flicker.
pub const SHOW_AFTER_MS: u128 = 400;

/// Which jobs the pill lists: a job is listed once it has run [`SHOW_AFTER_MS`] (a clean-up at
/// once), and the list stays as it is until the jobs change.
#[derive(Default)]
pub struct Tracker {
    since: HashMap<&'static str, Instant>,
    listed: Vec<Job>,
}

impl Tracker {
    /// The jobs running at `now`. True when the list the pill shows changed.
    pub fn poll(&mut self, all: Vec<Job>, now: Instant) -> bool {
        self.since.retain(|k, _| all.iter().any(|j| j.key == *k));
        for j in &all {
            self.since.entry(j.key).or_insert(now);
        }
        let listed: Vec<Job> = all.into_iter().filter(|j| j.key == "cleanup" || now.saturating_duration_since(self.since[j.key]).as_millis() >= SHOW_AFTER_MS).collect();
        if listed == self.listed {
            return false;
        }
        self.listed = listed;
        true
    }

    /// The jobs the pill lists.
    pub fn listed(&self) -> &[Job] {
        &self.listed
    }

    /// The pill is drawn again from nothing (the page was made again).
    pub fn forget(&mut self) {
        self.listed.clear();
    }

    /// When the list will next grow without the jobs changing: the soonest a job running now
    /// becomes old enough to list. None when every running job is listed already.
    pub fn next_due(&self) -> Option<Instant> {
        self.since.iter().filter(|(k, _)| !self.listed.iter().any(|j| j.key == **k)).map(|(_, at)| *at + Duration::from_millis(SHOW_AFTER_MS as u64)).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navigation::tab_name;

    #[test]
    fn the_indicator_lists_what_runs_with_its_tab() {
        assert!(jobs(&Running::default()).is_empty());
        let r = Running {
            drives: vec!["D:".into(), "E:".into()],
            cleaners_read: true,
            check: true,
            cleanup: Some("TabCleaners"),
            ..Default::default()
        };
        let j = jobs(&r);
        let tabs: Vec<&str> = j.iter().map(|j| j.tab).collect();
        assert_eq!(tabs, ["TabCleaners", "TabAdvisor", "TabCleaners", "TabSearch"]);
        assert_eq!(j[0].key, "cleanup");
        assert_eq!(j[3].what, "Search: reading D:, E:");
        // the pill: the first and how many more
        assert_eq!(summary(&j), ("Cleaning up".to_string(), "+3".to_string()));
        assert_eq!(summary(&j[..1]).1, "");
        // a scan belongs to the Tree View, a filter too, a sort to Search
        let r = Running { scan: Some("Games".into()), filtering: true, sorting: true, ..Default::default() };
        let tabs: Vec<&str> = jobs(&r).iter().map(|j| j.tab).collect();
        assert_eq!(tabs, ["TabTree", "TabTree", "TabSearch"]);
        // every owner is a tab with a name, and no line carries a count (the pill keeps still)
        let every = Running {
            scan: Some("x".into()),
            filtering: true,
            sorting: true,
            names: true,
            drives: vec!["data".into()],
            cleaners_read: true,
            fetch: true,
            preview: true,
            check: true,
            ai: true,
            dupes: true,
            cleanup: Some("TabAdvisor"),
        };
        assert_eq!(jobs(&every).len(), 12);
        assert!(jobs(&every).iter().all(|j| !tab_name(j.tab).is_empty() && !j.what.chars().any(|c| c.is_ascii_digit())));
    }

    #[test]
    fn a_job_is_listed_after_four_tenths_of_a_second_and_a_clean_up_at_once() {
        let t0 = Instant::now();
        let mut t = Tracker::default();
        let sort = Running { sorting: true, ..Default::default() };
        assert!(!t.poll(jobs(&sort), t0), "a sort that has just begun is not listed");
        assert!(t.listed().is_empty());
        assert_eq!(t.next_due(), Some(t0 + Duration::from_millis(400)));
        assert!(!t.poll(jobs(&sort), t0 + Duration::from_millis(399)));
        assert!(t.poll(jobs(&sort), t0 + Duration::from_millis(400)), "listed from 400 ms");
        assert_eq!(t.listed().len(), 1);
        assert_eq!(t.next_due(), None);
        // the same jobs again: nothing changed, so the pill is not drawn again
        assert!(!t.poll(jobs(&sort), t0 + Duration::from_secs(5)));
        // it ends: the pill goes
        assert!(t.poll(Vec::new(), t0 + Duration::from_secs(6)));
        assert!(t.listed().is_empty());
        // a quick one that ended before 400 ms never shows, and its clock starts again
        assert!(!t.poll(jobs(&sort), t0 + Duration::from_secs(7)));
        assert!(!t.poll(Vec::new(), t0 + Duration::from_millis(7200)));
        assert!(!t.poll(jobs(&sort), t0 + Duration::from_millis(7300)));
        assert!(!t.poll(jobs(&sort), t0 + Duration::from_millis(7600)), "the clock began at 7300");
        // a clean-up is listed at once
        let clean = Running { cleanup: Some("TabAdvisor"), ..Default::default() };
        assert!(t.poll(jobs(&clean), t0 + Duration::from_secs(8)));
        assert_eq!(t.listed()[0].key, "cleanup");
        t.forget();
        assert!(t.listed().is_empty());
    }
}
