//! Settings > Cleaning, "Registry backups", for both front ends: each backup's line, Put back's
//! refusals, its question, and what it says after, as 1.0.16's `wizard.rs` has them
//! (`registryBackups`, `PfB_regBack`, `registry_put_back_refusal`, `registry_put_back`), and the
//! browser backup folder its "Open browser backup folder" opens.
//!
//! The restore itself is [`sprawl_advisor::regclean::restore`] (passed in as a [`Restore`], so
//! that a test writes no registry): the backup by its file name in Sprawl's own backup folder,
//! bound to the part and to the record the question counted.

use std::path::{Path, PathBuf};

use sprawl_advisor::regclean::{self, BackupInfo, BackupRecord, Restored};

/// Put back's restore: a backup, the part it must name and the record the user was shown.
pub type Restore = fn(&Path, Option<&str>, &BackupRecord) -> Result<Restored, String>;

/// The question's title and its action's word (its other answer is No).
pub const QUESTION_TITLE: &str = "Put registry values back?";
pub const PUT_BACK: &str = "Put back";
/// The list with nothing in it.
pub const NONE_YET: &str = "No backups yet. They are made when you clean a registry list in Cleaners.";
/// The row pressed is not in the list the page was drawn from.
pub const GONE: &str = "That backup is no longer there.";
/// The backup folder couldn't be found at the answer.
pub const NO_DATA_FOLDER: &str = "Sprawl's data folder couldn't be found, so nothing was put back.";
/// Put back in a run that writes nothing (1.0.16's screenshot mode; the port's pictures and
/// timed runs), in 1.0.16's words.
pub const WRITES_NOTHING: &str = "Screenshot mode cannot change or open profile data.";
/// The browser backup folder's button, and what it says when there is no such folder.
pub const OPEN_BROWSER_BACKUPS: &str = "Open browser backup folder";
pub const NO_FOLDER_YET: &str = "That folder does not exist yet.";

/// How many changed lists the port's Settings names in what a Put back says (the rest are
/// counted), so that all of it fits the bar's three lines. 1.0.16 names every one.
pub const LISTS_NAMED: usize = 3;

/// What else is running when Put back is pressed, or answered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Busy {
    /// A clean-up.
    pub cleanup: bool,
    /// Another file operation (an uncompress, a delete).
    pub file_op: bool,
    /// A scan.
    pub scan: bool,
    /// An update being applied.
    pub update: bool,
}

/// Why a registry backup can't be put back now, if it can't: a clean-up, another file
/// operation, a scan or an update is running (1.0.16's `registry_put_back_refusal`).
pub fn refusal(b: Busy) -> Option<&'static str> {
    if b.cleanup {
        Some("A clean-up is running. Put back can wait until it ends.")
    } else if b.file_op {
        Some("Another file operation is running. Put back can wait until it ends.")
    } else if b.scan {
        Some("A scan is running. Put back can wait until it ends.")
    } else if b.update {
        Some("An update is being applied. Put back can wait until it ends.")
    } else {
        None
    }
}

/// What the list says under a backup's title: when it was written (from its file name's own
/// stamp) and its values ([`regclean::backup_label`]). None for a stamp too far out, which the
/// list leaves out (never made to panic).
pub fn line(b: &BackupInfo) -> Option<String> {
    let when = std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(b.when)).map(sprawl_core::local_time)?;
    Some(format!("{when} \u{b7} {}", regclean::backup_label(b)))
}

/// A Put back offered by its question: the backup by its file name (the file Sprawl itself
/// listed), its part and title, the record the question counted, and the question.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub name: String,
    pub part: String,
    pub title: String,
    pub record: BackupRecord,
    pub question: String,
}

/// Put back pressed on row `i` of `list`, the list the page was drawn from (never a fresh
/// listing), with `busy` what [`refusal`] says now: the question to ask, or what to say instead
/// (the backup is gone, something else runs, its record never completed).
pub fn offer(list: Option<&[BackupInfo]>, i: usize, busy: Option<&str>) -> Result<Offer, String> {
    let Some(bk) = list.and_then(|l| l.get(i)) else { return Err(GONE.into()) };
    if let Some(why) = busy {
        return Err(why.into());
    }
    // the question counts what its clean-up removed (an older Sprawl's backup is named a full
    // snapshot); one whose record never completed isn't offered
    let question = regclean::put_back_question(bk)?;
    let name = bk.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Offer { name, part: bk.part.clone(), title: bk.title.clone(), record: bk.record.clone(), question })
}

/// What a Put back answered did: what to say, and whether it reached the restore (the list and
/// the registry counts are then read again, as 1.0.16 does whatever it wrote).
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub said: String,
    pub restored: Option<Restored>,
}

/// The question answered Put back: refused when `busy` (something started while it was open)
/// or with no backup folder (`dir`); otherwise the backup named by the offer, in `dir`, through
/// `restore`, bound to the offer's part and to the record its question counted (a record that
/// grew since writes nothing). What it says names at most `lists` changed lists
/// ([`Restored::words_naming`]; `usize::MAX`, every one, is 1.0.16's).
pub fn put_back(dir: Option<&Path>, offer: &Offer, busy: Option<&str>, restore: Restore, lists: usize) -> Answer {
    if let Some(why) = busy {
        return Answer { said: why.into(), restored: None };
    }
    let Some(dir) = dir else { return Answer { said: NO_DATA_FOLDER.into(), restored: None } };
    match restore_named(dir, &offer.name, &offer.part, &offer.record, restore) {
        Ok(r) => Answer { said: r.words_naming(&offer.title, lists), restored: Some(r) },
        Err(e) => Answer { said: format!("The backup couldn't be put back: {e}"), restored: None },
    }
}

/// The backup named `name` in `dir`, put back through `restore`: bound to the part and to the
/// record (`shown`) its question counted.
pub fn restore_named(dir: &Path, name: &str, part: &str, shown: &BackupRecord, restore: Restore) -> Result<Restored, String> {
    restore(&dir.join(name), Some(part), shown)
}

/// The folder the browser clean-ups copy a database to before they edit it
/// ([`sprawl_advisor::privacy::backup_root`]), when it is there; else what to say.
pub fn browser_backup_folder() -> Result<PathBuf, &'static str> {
    sprawl_advisor::privacy::backup_root().filter(|p| p.is_dir()).ok_or(NO_FOLDER_YET)
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        static SEEN: std::cell::RefCell<Vec<(PathBuf, Option<String>, BackupRecord)>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn seeing(path: &Path, part: Option<&str>, shown: &BackupRecord) -> Result<Restored, String> {
        SEEN.with(|s| s.borrow_mut().push((path.to_path_buf(), part.map(str::to_string), shown.clone())));
        Ok(Restored { written: 2, ..Restored::default() })
    }

    fn refusing(_: &Path, _: Option<&str>, _: &BackupRecord) -> Result<Restored, String> {
        Err("the key changed".into())
    }

    fn seen() -> Vec<(PathBuf, Option<String>, BackupRecord)> {
        SEEN.with(|s| std::mem::take(&mut *s.borrow_mut()))
    }

    fn backup(name: &str, record: BackupRecord) -> BackupInfo {
        BackupInfo { path: Path::new(r"C:\Fixture\registry-backups").join(name), part: "registry.explorer/typedpaths".into(), title: "Typed paths in the address bar".into(), when: 1_764_633_600, values: 3, record }
    }

    /// Round 5 #1 (1.0.16): Settings' Put back passes the record its question counted, with the
    /// file and the part, so a record that grew since writes nothing.
    #[test]
    fn settings_put_back_passes_the_record_its_question_counted() {
        let dir = Path::new(r"C:\Fixture\registry-backups");
        let shown = BackupRecord::Removed(vec![0, 2]);
        restore_named(dir, "b.json", "registry.explorer/runmru", &shown, seeing).unwrap();
        assert_eq!(seen(), vec![(dir.join("b.json"), Some("registry.explorer/runmru".to_string()), shown)]);
    }

    #[test]
    fn each_thing_running_refuses_in_1_0_16_order() {
        assert_eq!(refusal(Busy::default()), None);
        let all = Busy { cleanup: true, file_op: true, scan: true, update: true };
        assert_eq!(refusal(all), Some("A clean-up is running. Put back can wait until it ends."));
        assert_eq!(refusal(Busy { cleanup: false, ..all }), Some("Another file operation is running. Put back can wait until it ends."));
        assert_eq!(refusal(Busy { scan: true, ..Busy::default() }), Some("A scan is running. Put back can wait until it ends."));
        assert_eq!(refusal(Busy { update: true, ..Busy::default() }), Some("An update is being applied. Put back can wait until it ends."));
    }

    /// The press: the row of the list the page was drawn from, refused while something runs, and
    /// never offered for a record that never completed; the question counts what went.
    #[test]
    fn a_press_asks_the_question_or_says_why_not() {
        let list = vec![backup("sprawl-reg-1764633600-ab.json", BackupRecord::Removed(vec![0, 2])), backup("sprawl-reg-1764633601-cd.json", BackupRecord::Pending)];
        assert_eq!(offer(None, 0, None), Err(GONE.into()));
        assert_eq!(offer(Some(&list), 2, None), Err(GONE.into()));
        let busy = refusal(Busy { scan: true, ..Busy::default() });
        assert_eq!(offer(Some(&list), 0, busy), Err(busy.unwrap().into()));
        assert_eq!(offer(Some(&list), 1, None), Err(regclean::PENDING_WORDS.into()));
        let o = offer(Some(&list), 0, None).unwrap();
        assert_eq!(o.name, "sprawl-reg-1764633600-ab.json", "the file's name, never its whole path");
        assert_eq!((o.part.as_str(), o.record.clone()), ("registry.explorer/typedpaths", BackupRecord::Removed(vec![0, 2])));
        assert_eq!(o.question, "Write back the 2 values the clean-up removed from Typed paths in the address bar? Values written since stay.");
    }

    /// The answer: refused when something started meanwhile or there is no backup folder (no
    /// restore is called); else the restore of that file in the folder, bound to the offer.
    #[test]
    fn the_answer_puts_back_only_the_backup_asked_about() {
        let list = vec![backup("sprawl-reg-1764633600-ab.json", BackupRecord::Removed(vec![1]))];
        let o = offer(Some(&list), 0, None).unwrap();
        let dir = Path::new(r"C:\Fixture\Local\Sprawl\registry-backups");
        let busy = refusal(Busy { cleanup: true, ..Busy::default() });
        assert_eq!(put_back(Some(dir), &o, busy, seeing, usize::MAX), Answer { said: busy.unwrap().into(), restored: None });
        assert_eq!(put_back(None, &o, None, seeing, usize::MAX), Answer { said: NO_DATA_FOLDER.into(), restored: None });
        assert!(seen().is_empty(), "nothing was restored");
        let a = put_back(Some(dir), &o, None, seeing, usize::MAX);
        assert_eq!(a.said, "Put back 2 values in Typed paths in the address bar. Values written since stay.");
        assert_eq!(a.restored.map(|r| r.written), Some(2));
        assert_eq!(seen(), vec![(dir.join("sprawl-reg-1764633600-ab.json"), Some("registry.explorer/typedpaths".into()), BackupRecord::Removed(vec![1]))]);
        let a = put_back(Some(dir), &o, None, refusing, usize::MAX);
        assert_eq!(a, Answer { said: "The backup couldn't be put back: the key changed".into(), restored: None });
    }

    #[test]
    fn a_line_says_when_and_how_many_and_a_stamp_too_far_out_is_left_out() {
        let b = backup("sprawl-reg-1764633600-ab.json", BackupRecord::Removed(vec![0, 2]));
        let l = line(&b).unwrap();
        assert!(l.ends_with(" \u{b7} 2 values") && l.contains("2025"), "{l}");
        assert_eq!(line(&BackupInfo { when: u64::MAX, ..b }), None);
    }
}
