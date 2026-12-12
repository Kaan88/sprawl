//! Date-aware search of the open scan and wording for Search results.

use std::sync::atomic::{AtomicBool, Ordering};

use sprawl_core::query::ReadDates;
use sprawl_core::search::{search, Index, Query};
use sprawl_core::Tree;

use crate::format::thousands;
use crate::search_places::{capped_note, Places};

/// The `dc:` and `da:` words of the query: what they ask, what the last search's reads left out,
/// and why they can't be used.
#[derive(Default, Clone)]
pub struct Reads {
    /// The query without those words: what is searched.
    pub plain: String,
    pub dates: sprawl_core::query::ReadDates,
    /// A value not understood, no other word to narrow the search with, no scan, or a CSV view.
    pub error: Option<String>,
    /// The last search's reads: matches the reading limit stopped and matches with no time to
    /// read, for the one-line count, and the same said whole for the no-match panel.
    pub unread: usize,
    pub unknown: usize,
    /// Matches read only in part (a folder inside was skipped or couldn't be read): never
    /// decided either way, so never dropped without a word.
    pub partial: usize,
    /// More matches than one answer reads: none of them was checked, and this is how many.
    pub too_many: usize,
    /// Matches whose times were read and gave a yes or a no: what separates "none of them is in
    /// the range" from "nothing could be checked" (times-20).
    pub decided: usize,
    pub notes: Vec<String>,
}

/// The count line while a `dc:`/`da:` search reads the matches' times.
pub const READING_NOTE: &str = "Reading when the matches were created / last opened...";
/// What the list says while a `dc:`/`da:` search waits for a Delete or another file operation.
pub const DATED_WAIT_NOTE: &str = "dc: and da: wait until the Delete or other file operation has finished (they hold each match's folder open while reading).";

/// What one search's `dc:`/`da:` reads said, for the frame that collects them.
#[derive(Default, Clone)]
pub struct Said {
    pub notes: Vec<String>,
    pub unread: usize,
    pub unknown: usize,
    pub partial: usize,
    /// Matches too many to read: nothing was checked, and this is how many there were.
    pub too_many: usize,
    /// Matches read and decided, yes or no.
    pub decided: usize,
}

/// The most matches a `dc:`/`da:` search reads times for: past it, the words are not checked and
/// the status line says so instead of showing a wrong list (one answer's reading budget, as the
/// AI's own `da:` search has).
const READ_MOST: usize = sprawl_advisor::used::ANSWER_BUDGET;

/// What the times read for the matches left: the matches inside the ranges, and what wasn't read.
enum ReadOutcome {
    Kept { kept: Vec<usize>, notes: Vec<String>, unread: usize, partial: usize, unknown: usize, decided: usize },
    /// Too many matches to read without narrowing: how many there were.
    TooMany(usize),
}

/// The matches of the scan whose creation (and last-opened) time is inside the ranges. Runs on
/// the search's own thread: each path is one reading (a folder's last-opened time is its files'),
/// nothing that wasn't read can be taken for a "no", and a newer search stops it (`None`) so a
/// stale query never keeps reading the disk.
#[cfg(test)]
fn read_filter(tree: &sprawl_core::Tree, hits: Vec<usize>, dates: &sprawl_core::query::ReadDates, cancel: &AtomicBool) -> Option<ReadOutcome> {
    read_filter_with(tree, hits, dates, cancel, None)
}

/// The last-access queries used by date search.
pub trait AccessTimes {
    fn kept(&self) -> bool;
    fn reads_drive(&mut self, path: &std::path::Path) -> bool;
    fn of(&mut self, path: &std::path::Path) -> sprawl_advisor::used::LastOpened;
    fn notes(&self, unknown: usize) -> Vec<String>;
}

impl AccessTimes for sprawl_advisor::used::Accessed {
    fn kept(&self) -> bool { self.kept() }
    fn reads_drive(&mut self, path: &std::path::Path) -> bool { self.reads_drive(path) }
    fn of(&mut self, path: &std::path::Path) -> sprawl_advisor::used::LastOpened { self.of(path) }
    fn notes(&self, unknown: usize) -> Vec<String> {
        sprawl_advisor::used::notes(0, unknown, "match", "matches", self)
    }
}

/// Filter matches with the selected last-access reader.
fn read_filter_with(
    tree: &sprawl_core::Tree,
    hits: Vec<usize>,
    dates: &sprawl_core::query::ReadDates,
    cancel: &AtomicBool,
    opened: Option<&mut dyn AccessTimes>,
) -> Option<ReadOutcome> {
    use sprawl_advisor::used::InRange;
    let mut system;
    let mut opened = if dates.accessed.is_none() {
        None
    } else if let Some(reader) = opened {
        Some(reader)
    } else {
        system = sprawl_advisor::used::Accessed::new();
        Some(&mut system as &mut dyn AccessTimes)
    };
    // a PC that keeps no last-access times can't answer `da:` however far the search is narrowed,
    // so that is said before "too many to read" (times-18); nothing is read for such a search
    let no_access = opened.as_ref().is_some_and(|a| !a.kept());
    // a scan of a drive whose times are never read (a share, a removable disk, not NTFS for
    // `da:`) says that for each match, not "too many to read": narrowing could never help
    let first = hits.first().map(|&n| tree.path_of(n));
    let never_read = hits.len() > READ_MOST
        && first.as_ref().is_some_and(|p| {
            opened.as_mut().is_some_and(|a| !a.reads_drive(p)) || (dates.created.is_some() && !sprawl_advisor::born::Created::new().reads_drive(p))
        });
    if hits.len() > READ_MOST && !no_access && !never_read {
        return Some(ReadOutcome::TooMany(hits.len()));
    }
    let mut born = dates.created.filter(|_| !no_access).map(|_| sprawl_advisor::born::Created::new());
    let (mut unread_c, mut unknown_c, mut unread_a, mut partial_a, mut unknown_a) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut kept = Vec::with_capacity(hits.len());
    let total = hits.len();
    for n in hits {
        // a newer search started: this one's answer would be thrown away, so stop reading
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let path = tree.path_of(n);
        let mut ok = true;
        if let (Some(r), Some(b)) = (dates.created, born.as_mut()) {
            match b.of(&path) {
                sprawl_advisor::born::Born::At(t) => {
                    let s = sprawl_core::query::unix_secs(t);
                    ok = r.0 <= s && s < r.1;
                }
                sprawl_advisor::born::Born::Unread => {
                    unread_c += 1;
                    ok = false;
                }
                sprawl_advisor::born::Born::Unknown => {
                    unknown_c += 1;
                    ok = false;
                }
            }
        }
        if ok {
            if let (Some(r), Some(a)) = (dates.accessed, opened.as_mut()) {
                // every state has its own count: a limit or a partly read folder is never
                // dropped as if it had been decided (times-12)
                match sprawl_advisor::used::in_range(a.of(&path), r.0, r.1) {
                    InRange::Yes => {}
                    InRange::No => ok = false,
                    InRange::Unread => {
                        unread_a += 1;
                        ok = false;
                    }
                    InRange::Partial => {
                        partial_a += 1;
                        ok = false;
                    }
                    InRange::Unknown => {
                        unknown_a += 1;
                        ok = false;
                    }
                }
            }
        }
        if ok {
            kept.push(n);
        }
    }
    let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut notes = Vec::new();
    if unread_c > 0 {
        notes.push(format!(
            "{} not checked for its created time: the reading limit ran out (a smaller folder or a narrower search gives more).",
            count(unread_c, "match", "matches")
        ));
    }
    if let Some(b) = born.as_ref() {
        notes.extend(b.notes("match", "matches"));
    }
    if unread_a > 0 {
        notes.push(format!(
            "{} not checked for when it was last opened: the reading limit ran out (a smaller folder or a narrower search gives more).",
            count(unread_a, "match", "matches")
        ));
    }
    if let Some(note) = sprawl_advisor::used::partial_note(partial_a, "match", "matches") {
        notes.push(note);
    }
    if unknown_a > 0 {
        notes.extend(opened.as_ref().expect("one was made").notes(unknown_a));
    }
    let missed = unread_c + unread_a + partial_a + unknown_c + unknown_a;
    Some(ReadOutcome::Kept { kept, notes, unread: unread_c + unread_a, partial: partial_a, unknown: unknown_c + unknown_a, decided: total.saturating_sub(missed) })
}

/// Whether other drives and saved scans are searched for a query: `dc:` and `da:` read each
/// match's own time, which only the scan on screen can do (one path at a time), so a query with
/// either searches nothing else. Their rows would otherwise be listed without the dates, mixed
/// into the scan's filtered list and ready to be picked and deleted.
pub fn places_searched(dates: &sprawl_core::query::ReadDates) -> bool {
    dates.is_empty()
}

/// The reads for `query`: the query without a `dc:`/`da:` word, the times to read, and why they
/// can't be used here (a value not understood, nothing to narrow them with, no scan, a CSV view).
/// What the last search said about the same words is carried over, so a redraw of the box (Ctrl+F,
/// the tab button, a theme change) can't wipe a reading limit or an unchecked match into "no match".
pub fn reads_for(query: &str, now: std::time::SystemTime, tree: Option<&sprawl_core::Tree>, old: &Reads) -> Reads {
    let (plain, r) = sprawl_core::query::split_read_dates(query, now);
    let mut reads = Reads { plain, ..Default::default() };
    match r {
        Err(e) => reads.error = Some(e),
        Ok(d) if !d.is_empty() => {
            if reads.plain.trim().is_empty() {
                reads.error = Some(
                    "dc: and da: read each match's own time, so give them another word to narrow the search first (a name, ext:, size: or a folder)."
                        .to_string(),
                );
            } else {
                reads.dates = d;
            }
        }
        Ok(_) => {}
    }
    if !reads.dates.is_empty() {
        // the times are read only from the scan on screen, and never from a CSV view
        match tree {
            None => reads.error = Some("dc: and da: read each match's own time, which needs a scan: scan a folder or a drive first.".to_string()),
            Some(t) if t.method == sprawl_core::ScanMethod::Csv => {
                reads.error =
                    Some("dc: and da: read each match's own time, which this view doesn't have: it came from a CSV file, not the disk.".to_string())
            }
            Some(_) => {}
        }
    }
    if reads.plain == old.plain && reads.dates == old.dates && reads.error == old.error {
        reads.notes = old.notes.clone();
        reads.unread = old.unread;
        reads.unknown = old.unknown;
        reads.partial = old.partial;
        reads.too_many = old.too_many;
        reads.decided = old.decided;
    }
    reads
}

/// The first line of the no-match panel: what a `dc:`/`da:` search read is said first, because
/// "Nothing matches" would pass matches that were never checked off as a no.
fn none_headline(q: &str, place: &str, reads: &Reads) -> String {
    let missed = reads.unread + reads.unknown + reads.partial + reads.too_many;
    if reads.notes.is_empty() && missed == 0 {
        format!("Nothing matches \u{201c}{q}\u{201d} in {place}.")
    } else if reads.decided > 0 {
        // some were read and are out of the range: only the rest couldn't be checked (times-20)
        format!(
            "None of the {} read for \u{201c}{q}\u{201d} in {place} is in the range; {missed} couldn't be checked.",
            thousands(reads.decided as u64)
        )
    } else {
        format!("Nothing could be checked for \u{201c}{q}\u{201d} in {place}.")
    }
}

/// What the count line adds about a `dc:`/`da:` search's reads: nothing when all were read.
fn count_suffix(reads: &Reads) -> String {
    let mut s = String::new();
    if reads.too_many > 0 {
        s += &format!("; {} not checked (too many to read: narrow the search)", thousands(reads.too_many as u64));
    } else if reads.unread > 0 {
        s += &format!("; {} not read (reading limit)", thousands(reads.unread as u64));
    }
    if reads.partial > 0 {
        s += &format!("; {} not fully read", thousands(reads.partial as u64));
    }
    if reads.unknown > 0 {
        s += &format!("; {} with no time to read", thousands(reads.unknown as u64));
    }
    s
}

/// Whether a search is reading `dc:`/`da:` times now: the reader holds each match's folder open
/// without delete sharing meanwhile, so a Delete or Overwrite would skip what it holds, and a
/// rename could fail (Fable final-3).
pub fn reading_times(running: bool, dates: &sprawl_core::query::ReadDates) -> bool {
    running && !dates.is_empty()
}

/// Whether a search with these `dc:`/`da:` words may start reading now, a Delete, Overwrite,
/// uncompress, wipe or clean-up running (`file_op`) or not: the read would hold the folders that
/// operation is removing, so it waits, and is run again once the operation ends (Fable r2-1).
pub fn dated_may_read(dates: &sprawl_core::query::ReadDates, file_op: bool) -> bool {
    dates.is_empty() || !file_op
}

/// A search needs at least one word and a query whose words are understood.
pub fn can_search(q: &Query, reads: &Reads) -> bool {
    !q.is_empty() && q.errors().is_empty() && reads.error.is_none()
}

/// Search the scan, then check any date words against the matches on disk.
pub fn search_scan(tree: &Tree, index: &Index, q: &Query, dates: ReadDates, cancel: &AtomicBool) -> (Option<Vec<usize>>, Said) {
    match search(tree, index, q, cancel) {
        Some(hits) => read_dates(tree, hits, dates, cancel),
        None => (None, Said::default()),
    }
}

/// The matches `hits` (nodes of `tree`, the scan on screen) whose created and last-opened times
/// are inside the `dc:`/`da:` ranges of `dates`, and what the reads said: all of them, read
/// nothing, with no such word. `None` when `cancel` was set on the way (a newer search began).
pub fn read_dates(tree: &Tree, hits: Vec<usize>, dates: ReadDates, cancel: &AtomicBool) -> (Option<Vec<usize>>, Said) {
    read_dates_using(tree, hits, dates, cancel, None)
}

/// Read dates with an explicit last-access source when supplied.
pub fn read_dates_using(tree: &Tree, hits: Vec<usize>, dates: ReadDates, cancel: &AtomicBool, opened: Option<&mut dyn AccessTimes>) -> (Option<Vec<usize>>, Said) {
    let mut r = Some(hits);
    let mut said = Said::default();
    // `dc:`/`da:`: the times are read for the matches the other words left, here and
    // never on the window's thread; a newer search stops it and nothing is shown
    if !dates.is_empty() {
        r = match r {
            Some(hits) => match read_filter_with(tree, hits, &dates, cancel, opened) {
                Some(ReadOutcome::Kept { kept, notes, unread, partial, unknown, decided }) => {
                    said = Said { notes, unread, partial, unknown, too_many: 0, decided };
                    Some(kept)
                }
                Some(ReadOutcome::TooMany(n)) => {
                    said = Said {
                        notes: vec![format!(
                            "dc: and da: weren't checked: {} matches would each have their own time read; add a word that narrows the search (a name, ext:, size: or a folder).",
                            thousands(n as u64)
                        )],
                        unread: n,
                        unknown: 0,
                        partial: 0,
                        too_many: n,
                        decided: 0,
                    };
                    Some(Vec::new())
                }
                None => None,
            },
            None => None,
        };
    }
    (r, said)
}

/// The settled search's empty-results panel, including ways to widen the search.
pub fn none_message(q: &str, has_scan: bool, drives: &[String], reads: &Reads, filter: Option<&str>) -> String {
    none_message_with(q, has_scan, drives, reads, filter, true)
}

/// [`none_message`] for a front end that can (`add_drives`) or cannot yet add a drive with
/// Search in: one that cannot does not offer it as a way to widen the search.
pub fn none_message_with(q: &str, has_scan: bool, drives: &[String], reads: &Reads, filter: Option<&str>, add_drives: bool) -> String {
    // `dc:`/`da:` search only the scan on screen: naming other drives as searched would
    // say the dates had been checked there too
    let place = match (has_scan, drives.is_empty() || !places_searched(&reads.dates)) {
        (true, true) => "this scan".to_string(),
        (true, false) => format!("this scan and {}", drives.join(", ")),
        _ => drives.join(", "),
    };
    let mut ways = vec!["check the words", "take a filter off (a lit button under the box, or its words in the box)"];
    if add_drives && drives.is_empty() && places_searched(&reads.dates) {
        ways.push("add a drive with Search in");
    }
    let mut s = none_headline(q, &place, reads);
    s += &format!("\nTo widen it: {}.", ways.join("; "));
    // what a `dc:`/`da:` search couldn't read is said here too: never as a plain "no"
    if !places_searched(&reads.dates) {
        s += "\ndc: and da: read each match's own time, so only the scan on screen is searched: other drives and saved scans are left out.";
    }
    if !reads.notes.is_empty() {
        s += &format!("\n{}", reads.notes.join("\n"));
    }
    if let Some(filter) = filter {
        s += &format!("\nThe scan is filtered by \u{201c}{}\u{201d}: only what matches it is searched. The Filter chip under the box takes it off, to search everything.", filter);
    }
    s
}

/// "12 files (3.1 GB), 4 folders": the scan's matches and the other drives' together, and
/// what a `dc:`/`da:` search couldn't read.
pub fn search_count(query: &str, reads: &Reads, scan: Option<(&Tree, &[usize])>, places: &Places, (others, total): (&[(usize, usize)], usize), filtered: bool, size: impl Fn(u64) -> String) -> String {
    if query.trim().is_empty() {
        return String::new();
    }
    if !Query::parse(&reads.plain).errors().is_empty() {
        return "Nothing searched: a word can't be understood (see below the box)".to_string();
    }
    if reads.error.is_some() {
        return "Nothing searched (see below the box)".to_string();
    }
    let (mut files, mut folders, mut bytes) = (0u64, 0u64, 0u64);
    let mut add = |node: &sprawl_core::Node| {
        if node.is_dir {
            folders += 1;
        } else {
            files += 1;
            bytes += node.size;
        }
    };
    if let Some((t, results)) = scan {
        for &n in results {
            add(&t.nodes[n]);
        }
    }
    for &(k, n) in others {
        if let Some((ix, i)) = places.item(k, n) {
            if ix.is_dir(i) {
                folders += 1;
            } else {
                files += 1;
                bytes += ix.size(i);
            }
        }
    }
    let found = Found { files, folders, bytes, others: (others.len(), total), includes_startup: false, reading: places.is_reading(), has_places: places.has_places(), filtered };
    count_words(reads, &found, size)
}

/// What a search found, counted by the front end that ran it, for [`count_words`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The matches listed: files, folders and the files' bytes.
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    /// Of other drives' and saved scans' matches: how many are listed, and how many there are.
    pub others: (usize, usize),
    /// A folder supplied at startup is also part of the capped places.
    pub includes_startup: bool,
    /// A drive or a saved scan is being read.
    pub reading: bool,
    /// There are other drives or saved scans to search.
    pub has_places: bool,
    /// The scan on screen is the filter's view of it.
    pub filtered: bool,
}

/// The count line's words for `found`, a search that ran: "12 files (3.1 GB), 4 folders", the
/// cap, the filter, and what a `dc:`/`da:` search couldn't read (see [`search_count`], which
/// counts 1.0.x's own rows first).
pub fn count_words(reads: &Reads, found: &Found, size: impl Fn(u64) -> String) -> String {
    let (files, folders, bytes) = (found.files, found.folders, found.bytes);
    let mut s = match (files, folders) {
        // other drives aren't searched when `dc:`/`da:` is in the query, so reading them is
        // not "nothing yet"
        (0, 0) if found.reading && places_searched(&reads.dates) => "Nothing yet; still reading drives".to_string(),
        (0, 0) => "Nothing found".to_string(),
        (f, 0) => format!("{} file{}, {}", thousands(f), if f == 1 { "" } else { "s" }, size(bytes)),
        (0, d) => format!("{} folder{}", thousands(d), if d == 1 { "" } else { "s" }),
        (f, d) => format!("{} file{} ({}), {} folder{}", thousands(f), if f == 1 { "" } else { "s" }, size(bytes), thousands(d), if d == 1 { "" } else { "s" }),
    };
    let (shown, total) = found.others;
    s += &if found.includes_startup {
        crate::search_places::capped_note_in(shown, total, "in the other places")
    } else {
        capped_note(shown, total)
    };
    if found.filtered {
        s += "; the scan's part is the filtered view";
    }
    // what a `dc:`/`da:` search read or couldn't, short for this one line (the whole wording
    // is in the no-match panel), and never passed off as a plain "no match"
    s += &count_suffix(reads);
    if !places_searched(&reads.dates) && found.has_places {
        s += "; dc: and da: search only this scan";
    }
    s
}

#[cfg(test)]
mod places_tests {
    use super::places_searched;
    use sprawl_core::query::ReadDates;

    /// `dc:` or `da:` in the query: no other drive or saved scan is searched, so its rows can't
    /// be listed without the dates. Neither word: they are, as before.
    #[test]
    fn a_date_word_keeps_the_search_to_the_scan() {
        assert!(places_searched(&ReadDates::default()));
        assert!(!places_searched(&ReadDates { created: Some((-1, i64::MAX)), accessed: None }));
        assert!(!places_searched(&ReadDates { created: None, accessed: Some((-1, i64::MAX)) }));
        assert!(!places_searched(&ReadDates { created: Some((-1, 0)), accessed: Some((0, 1)) }));
    }
}

#[cfg(test)]
mod reads_tests {
    use super::{count_suffix, none_headline, read_filter, read_filter_with, reads_for, ReadOutcome, Reads};
    use std::sync::atomic::AtomicBool;
    use std::time::SystemTime;

    fn csv_tree() -> sprawl_core::Tree {
        sprawl_core::Tree {
            volumes: Vec::new(),
            root_path: std::path::PathBuf::from(r"C:\"),
            nodes: vec![sprawl_core::Node { name: r"C:\".into(), is_dir: true, ..Default::default() }],
            errors: 0,
            method: sprawl_core::ScanMethod::Csv,
        }
    }

    /// What a reading limit left out survives a redraw of the same words, and goes when the words
    /// change (times-3).
    #[test]
    fn a_redraw_does_not_wipe_what_the_last_search_said() {
        let now = SystemTime::now();
        let tree = csv_tree();
        let mut with_scan = tree.clone();
        with_scan.method = sprawl_core::ScanMethod::Walk;
        let mut old = reads_for("*.mkv da:<2024", now, Some(&with_scan), &Reads::default());
        assert!(old.error.is_none(), "{:?}", old.error);
        assert!(old.dates.accessed.is_some());
        old.notes = vec!["300 matches not checked for when it was last opened: the reading limit ran out".into()];
        old.unread = 300;
        old.unknown = 2;
        old.partial = 5;
        let again = reads_for("*.mkv da:<2024", now, Some(&with_scan), &old);
        assert_eq!(again.notes, old.notes, "a redraw keeps the notes");
        assert_eq!((again.unread, again.unknown, again.partial), (300, 2, 5));
        // another word: the old search's counts are about other matches
        let changed = reads_for("*.mkv da:<2024 holiday", now, Some(&with_scan), &old);
        assert!(changed.notes.is_empty() && changed.unread == 0 && changed.unknown == 0 && changed.partial == 0);
    }

    /// `dc:`/`da:` with no scan says so in the reads themselves, so the hint under the box and
    /// the count line see it and a redraw keeps it (times-6), and a CSV view says where it came
    /// from and reads nothing (times-9).
    #[test]
    fn a_view_that_has_no_times_says_so_before_anything_is_read() {
        let now = SystemTime::now();
        let none = reads_for("*.mkv da:<2024", now, None, &Reads::default());
        assert!(none.error.as_deref().unwrap().contains("needs a scan"), "{:?}", none.error);
        assert!(none.dates.accessed.is_some(), "the words are understood; the view is what refuses");
        let redraw = reads_for("*.mkv da:<2024", now, None, &none);
        assert!(redraw.error.is_some(), "a redraw keeps the error");
        let csv = reads_for("*.mkv dc:2024", now, Some(&csv_tree()), &Reads::default());
        assert!(csv.error.as_deref().unwrap().contains("CSV"), "{:?}", csv.error);
        // an ordinary scan, and no date word, have no error
        let mut walk = csv_tree();
        walk.method = sprawl_core::ScanMethod::Walk;
        assert!(reads_for("*.mkv dc:2024", now, Some(&walk), &Reads::default()).error.is_none());
        assert!(reads_for("*.mkv", now, None, &Reads::default()).error.is_none());
    }

    /// A panel with nothing in it says "couldn't be checked" when matches were never read, and
    /// "Nothing matches" only when they really were all checked (times-5).
    #[test]
    fn a_no_match_panel_never_passes_off_an_unchecked_match() {
        assert_eq!(none_headline("q", "this scan", &Reads::default()), "Nothing matches \u{201c}q\u{201d} in this scan.");
        let noted = Reads { notes: vec!["dc: and da: weren't checked: 52,000 matches".into()], too_many: 52_000, unread: 52_000, ..Default::default() };
        assert_eq!(none_headline("q", "this scan", &noted), "Nothing could be checked for \u{201c}q\u{201d} in this scan.");
        let partly = Reads { notes: vec!["1 match not fully read".into()], ..Default::default() };
        assert!(none_headline("q", "this scan", &partly).starts_with("Nothing could be checked"));
    }

    /// A search the user has moved on from stops reading the disk (times-4).
    #[test]
    fn a_newer_search_stops_an_older_ones_reading() {
        let mut dir = std::env::temp_dir().join(format!("sprawl-read-cancel-{}", std::process::id()));
        let _cleanup_dir = crate::TestCleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        std::fs::write(dir.join("sub").join("b.txt"), b"x").unwrap();
        let tree = sprawl_core::scan(&dir, |_| {}).unwrap();
        let hits: Vec<usize> = tree.nodes.iter().enumerate().filter(|&(i, n)| i != sprawl_core::ROOT && !n.is_dir).map(|(i, _)| i).collect();
        assert_eq!(hits.len(), 2);
        let dates = sprawl_core::query::ReadDates { created: Some((0, i64::MAX)), accessed: None };
        assert!(read_filter(&tree, hits.clone(), &dates, &AtomicBool::new(true)).is_none(), "a cancelled search reads nothing and says nothing");
        assert!(read_filter(&tree, hits, &dates, &AtomicBool::new(false)).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A search too big to read says how many matches weren't checked, never "not read (reading
    /// limit)" and never a plain "Nothing found" (times-5).
    #[test]
    fn a_search_too_big_to_read_says_how_many() {
        let too_many = Reads { too_many: 52_000, unread: 52_000, ..Default::default() };
        let line = count_suffix(&too_many);
        assert!(line.contains("52,000 not checked (too many to read: narrow the search)"), "{line}");
        assert!(!line.contains("reading limit"), "{line}");
        assert!(count_suffix(&Reads { unread: 3, ..Default::default() }).contains("3 not read (reading limit)"));
        assert!(count_suffix(&Reads { unknown: 2, ..Default::default() }).contains("2 with no time to read"));
        assert!(count_suffix(&Reads::default()).is_empty());
    }

    /// A folder the reading limit stopped is not dropped from the list without a word, and is
    /// the reading limit, not a partial read; a partly read match has its own count in the line
    /// (times-12).
    #[test]
    fn a_match_read_only_in_part_is_counted_and_said() {
        use sprawl_advisor::used::{Accessed, ANSWER_BUDGET, PER_PATH};
        let mut dir = std::env::temp_dir().join(format!("sprawl-read-part-{}", std::process::id()));
        let _cleanup_dir = crate::TestCleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        let big = dir.join("big");
        std::fs::create_dir_all(&big).unwrap();
        // one more than the most entries read for one path
        for i in 0..=PER_PATH {
            std::fs::write(big.join(format!("f{i}.txt")), b"x").unwrap();
        }
        std::fs::write(dir.join("small.txt"), b"x").unwrap();
        let tree = sprawl_core::scan(&dir, |_| {}).unwrap();
        let node = |name: &str| tree.nodes.iter().position(|n| n.name == name).unwrap_or_else(|| panic!("{name} in the scan"));
        let hits = vec![node("big"), node("small.txt")];
        let dates = sprawl_core::query::ReadDates { created: None, accessed: Some((0, i64::MAX)) };
        let outcome = read_filter_with(&tree, hits, &dates, &AtomicBool::new(false), Some(&mut Accessed::with_budget(ANSWER_BUDGET)));
        let Some(ReadOutcome::Kept { kept, unread, partial, .. }) = outcome else { panic!("an answer") };
        assert_eq!(kept, vec![node("small.txt")], "the small match is still listed");
        assert_eq!((unread, partial), (1, 0), "the folder the limit stopped is the reading limit, not a partial read");
        let line = count_suffix(&Reads { unread, partial, ..Default::default() });
        assert!(line.contains("1 not read (reading limit)"), "{line}");
        // a part skipped or unreadable has its own count, and the panel never calls it a no
        let line = count_suffix(&Reads { partial: 20, ..Default::default() });
        assert!(line.contains("; 20 not fully read"), "{line}");
        assert!(!line.contains("reading limit"), "{line}");
        assert!(none_headline("q", "this scan", &Reads { partial: 2, ..Default::default() }).starts_with("Nothing could be checked"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Matches read and out of the range are said as such; only the unread are "not checked"
    /// (times-20).
    #[test]
    fn a_range_with_no_match_says_how_many_were_read() {
        let mut dir = std::env::temp_dir().join(format!("sprawl-read-decided-{}", std::process::id()));
        let _cleanup_dir = crate::TestCleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["a.txt", "b.txt", "gone.txt"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let tree = sprawl_core::scan(&dir, |_| {}).unwrap();
        let hits: Vec<usize> = tree.nodes.iter().enumerate().filter(|&(i, n)| i != sprawl_core::ROOT && !n.is_dir).map(|(i, _)| i).collect();
        std::fs::remove_file(dir.join("gone.txt")).unwrap();
        let dates = sprawl_core::query::ReadDates { created: Some((0, 86_400)), accessed: None };
        let Some(ReadOutcome::Kept { kept, notes, unknown, decided, .. }) = read_filter(&tree, hits, &dates, &AtomicBool::new(false)) else { panic!("an answer") };
        assert!(kept.is_empty());
        assert_eq!((unknown, decided), (1, 2));
        let reads = Reads { notes, unknown, decided, ..Default::default() };
        let line = none_headline("q", "this scan", &reads);
        assert!(line.starts_with("None of the 2 read for") && line.contains("1 couldn't be checked"), "{line}");
        // nothing decided stays "could be checked"
        let unread = Reads { unread: 3, notes: vec!["3 not read".into()], ..Default::default() };
        assert!(none_headline("q", "this scan", &unread).starts_with("Nothing could be checked"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A drive whose times are never read says so for each match, not "too many to read"
    /// (times-18).
    #[test]
    fn a_drive_that_is_never_read_is_said_before_too_many() {
        use sprawl_advisor::used::Accessed;
        let nodes = vec![sprawl_core::Node { name: "x".into(), ..Default::default() }];
        let tree = sprawl_core::Tree { volumes: Vec::new(), root_path: format!("{b}{b}server{b}share", b = char::from(92)).into(), nodes, errors: 0, method: Default::default() };
        for dates in [
            sprawl_core::query::ReadDates { created: None, accessed: Some((0, i64::MAX)) },
            sprawl_core::query::ReadDates { created: Some((0, i64::MAX)), accessed: None },
        ] {
            let hits = vec![0usize; super::READ_MOST + 1];
            match read_filter_with(&tree, hits, &dates, &AtomicBool::new(false), Some(&mut Accessed::with_budget(10))) {
                Some(ReadOutcome::Kept { unknown, .. }) => assert_eq!(unknown, super::READ_MOST + 1),
                _ => panic!("the drive's reason, not too many"),
            }
        }
    }

    /// A PC that keeps no last-access times says so before "too many to read": narrowing the
    /// search could never help (times-18).
    #[test]
    fn no_access_times_is_said_before_too_many() {
        use sprawl_advisor::used::Accessed;
        let mut a = Accessed::with_budget(10);
        a.set_kept_for_test(false);
        let dates = sprawl_core::query::ReadDates { created: None, accessed: Some((0, i64::MAX)) };
        let nodes = vec![sprawl_core::Node { name: "x".into(), ..Default::default() }];
        let tree = sprawl_core::Tree { volumes: Vec::new(), root_path: "C:\\".into(), nodes, errors: 0, method: Default::default() };
        let hits = vec![0usize; super::READ_MOST + 1];
        match read_filter_with(&tree, hits, &dates, &AtomicBool::new(false), Some(&mut a)) {
            Some(ReadOutcome::Kept { notes, unknown, .. }) => {
                assert_eq!(unknown, super::READ_MOST + 1);
                assert!(notes.iter().any(|n| n.contains("last-access updates turned off")), "{notes:?}");
            }
            _ => panic!("the machine's reason, not too many"),
        }
    }
}

#[cfg(test)]
mod date_gate_tests {
    /// final-3: only a running search with a `dc:`/`da:` word holds folders open.
    #[test]
    fn only_a_running_date_search_holds_deletes_back() {
        let none = sprawl_core::query::ReadDates::default();
        assert!(!super::reading_times(true, &none));
        let (_, r) = sprawl_core::query::split_read_dates("*.tmp da:<2024", std::time::SystemTime::now());
        let dates = r.expect("da: understood");
        assert!(!dates.is_empty());
        assert!(super::reading_times(true, &dates));
        assert!(!super::reading_times(false, &dates), "a finished read holds nothing");
    }

    /// r2-1: a dc:/da: read waits while a Delete or other file operation runs; other searches don't.
    #[test]
    fn a_date_search_waits_for_a_running_delete() {
        let none = sprawl_core::query::ReadDates::default();
        assert!(super::dated_may_read(&none, true), "a search without dc:/da: holds nothing open");
        assert!(super::dated_may_read(&none, false));
        let (_, r) = sprawl_core::query::split_read_dates("folder: da:<2023", std::time::SystemTime::now());
        let dates = r.expect("da: understood");
        assert!(!super::dated_may_read(&dates, true), "it would hold the folders being deleted");
        assert!(super::dated_may_read(&dates, false));
    }
}
