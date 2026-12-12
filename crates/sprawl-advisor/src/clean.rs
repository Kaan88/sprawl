//! Clean-up done by Sprawl itself, in place of the PowerShell functions in [`RM_FN`]
//! (which stay for "Save as script"). Same guarantees as those:
//! - a junction or symbolic link is removed itself, never followed (also one made after the scan,
//!   or one swapped in for a folder while it is being cleaned: see [`run`]); one that is cloud
//!   or offline stays;
//! - what is cloud or offline stays, deleted for good or sent to the Recycle Bin, file, folder
//!   or link, and such a folder is never listed (listing it can download it). Sprawl knows it
//!   by any of the offline, recall-on-open and recall-on-data-access attributes (0x1000,
//!   0x40000, 0x400000), and takes every folder with a reparse point that isn't a link as one
//!   too, bits or none (a cloud folder's tag can come without them). Deleting one could delete
//!   it in the cloud and on every device it syncs to, for next to no space here. A file with
//!   a reparse point that isn't a link and none of those bits (a cloud file wholly on this PC,
//!   a compressed one) is not told from a local file: deleted for good it goes as one, and the
//!   Recycle Bin leaves it. All of this is read with cloud placeholders shown as they are on
//!   the thread doing the clean-up or its Preview, whatever Windows would show the program by
//!   default ([`win::expose_placeholders`]); where Windows won't show them, nothing is touched;
//! - a name ending in a dot or space is skipped (Windows would act on its namesake);
//! - read-only files go too; a folder's read-only bit is cleared only once it is empty;
//! - `clear` and `match` do nothing when their folder is no longer a plain folder;
//! - an error on one item is noted and the rest carry on;
//! - anything on the never-list by the end of its path (a disk image, a vault, a mail profile)
//!   stays, also when it appeared after the scan;
//! - anything created or changed after the scan stays ([`Spare::since`]), and so does anything
//!   the user chose to keep ([`Spare::keep`]), at any depth; both are counted. An item the scan
//!   can't tell for sure (no id) stays in a folder that holds anything else the run could
//!   remove or refuse ([`crowd`]), and, as one of a plan's items, beside another of them
//!   ([`plan_crowded`]).
//!
//! What may go, in one rule: only what the user reviewed and the scan saw unchanged. Every
//! item that goes was reviewed, and this run's own rules judge it unchanged since the scan.
//! Those rules don't hang on the order the run meets things in: the run's own deletes move
//! folder times, so what could go first in a folder is counted before anything there is
//! touched. Preview, given the same plan, counts exactly what the run frees. A change to this
//! code may add reasons to keep, never a reason to delete. What a run spared before only
//! because its own earlier delete happened to move a time is not a rule, and isn't kept as one.
//!
//! What that costs where scans have no exact ids (FAT, exFAT and ReFS): nothing there can be
//! told for sure, so an item goes only when nothing else in its folder could go or be refused,
//! and a plan's item only when no other item of the plan is beside it. Much less is cleaned on
//! such drives than on NTFS.
//!
//! External clean-ups require a built-in rule and a reviewed, checked scope.

use std::io::Seek;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use crate::rules::RM_FN;
use crate::Finding;

pub use crate::finding::Action;

#[path = "external_tool.rs"]
mod external_tool;
pub use external_tool::{review_external, run_reviewed_external, ReviewedExternal};
pub(crate) use external_tool::windows_directory;
#[path = "tool_job.rs"]
mod tool_job;
pub(crate) use tool_job::Pins as ToolPins;

pub const RECYCLE_BIN_RULE: &str = "win.recycle-bin";

/// A finding's action, and whether it needs administrator rights. The action is the one the
/// code that wrote the finding gave it ([`Finding::set_action`]); command text is never read
/// back. A tool command runs only when it comes from the built-in pack.
pub fn action(f: &Finding) -> Option<(Action, bool)> {
    if matches!(&f.source, crate::finding::Source::Rule(id) if id == RECYCLE_BIN_RULE) { return None; }
    let a = f.action.clone()?;
    if matches!(a, Action::Tool { .. }) && !(f.trusted && f.builtin && matches!(f.source, crate::finding::Source::Rule(_))) {
        return None;
    }
    // a privacy part's set: only as the privacy module made it, for its own part
    if let Action::Set { part, .. } = &a {
        let own = matches!(&f.source, crate::finding::Source::Rule(id) if id == part);
        if !(own && f.trusted && f.builtin && f.command.is_none() && crate::privacy::is_privacy_id(part)) {
            return None;
        }
    }
    // a registry part: only as regclean made it, for one of its fixed parts
    if let Action::Reg { part } = &a {
        let own = matches!(&f.source, crate::finding::Source::Rule(id) if id == part);
        if !(own && f.trusted && f.builtin && f.command.is_none() && crate::regclean::is_id(part)) {
            return None;
        }
    }
    // a privacy part that edits a database: the same, and only that part's own
    if let Action::Edit { part, .. } = &a {
        let own = matches!(&f.source, crate::finding::Source::Rule(id) if id == part);
        if !(own && f.trusted && f.builtin && f.command.is_none() && crate::privacy::is_privacy_id(part)) {
            return None;
        }
    }
    if let Action::Match { pattern } = &a {
        if pattern.is_empty() || pattern.contains(['\\', '/']) {
            return None;
        }
    }
    // F4: only as the duplicate search made it, its path the first copy
    if let Action::Link { keep, copies } = &a {
        let own = matches!(&f.source, crate::finding::Source::Rule(id) if id == "remedy.duplicates");
        if !(own && f.trusted && f.builtin && f.command.is_none() && !f.admin && copies.first().is_some_and(|c| same_path(c, &f.path)) && !copies.iter().any(|c| same_path(c, keep))) {
            return None;
        }
    }
    Some((a, f.admin))
}

/// The PowerShell text of an action on `path`, for "Save as script" (the functions in
/// [`RM_FN`] do what [`run`] does).
pub fn script(path: &Path, action: &Action, admin: bool) -> String {
    let q = crate::rules::ps_quote(&path.display().to_string());
    let s = match action {
        Action::Remove => format!("{RM_FN}; sprawl-rm (Get-Item -LiteralPath {q} -Force)"),
        Action::Clear { days } => format!("{RM_FN}; sprawl-clear {q} {days}"),
        Action::Match { pattern } => format!("{RM_FN}; sprawl-match {q} {}", crate::rules::ps_quote(pattern)),
        Action::Tool { command } => command.clone(),
        // never run from a script: the browser must be closed, checked by Sprawl
        Action::Set { .. } => "# Not in a script: privacy parts are cleaned only inside Sprawl, with the browser closed.".to_string(),
        // never run from a script: the values are backed up first, and put back by Sprawl
        Action::Reg { .. } => "# Not in a script: registry parts are cleaned only inside Sprawl, with a backup written first.".to_string(),
        // never run from a script: the database is copied and checked first, inside Sprawl
        Action::Edit { .. } => "# Not in a script: a browser database is edited only inside Sprawl, after a checked copy and with the browser closed.".to_string(),
        // never run from a script: each copy is compared again just before
        Action::Link { .. } => "# Not in a script: copies are linked only inside Sprawl, after comparing them again.".to_string(),
    };
    if admin && !crate::export::needs_admin(&s) {
        format!("{s}   # as administrator")
    } else {
        s
    }
}

/// The action a command Sprawl wrote stands for, read back: only for the test that the typed
/// action and the script text agree.
#[cfg(test)]
pub(crate) fn parse_command(f: &Finding) -> Option<(Action, bool)> {
    let cmd = f.command.as_deref()?;
    let admin = crate::export::needs_admin(cmd);
    let body = cmd.trim_end().strip_suffix("# as administrator").unwrap_or(cmd).trim_end();
    let Some(tail) = body.strip_prefix(RM_FN) else {
        return Some((Action::Tool { command: cmd.to_string() }, admin));
    };
    let tail = tail.strip_prefix("; ")?;
    let (act, path) = if let Some(r) = tail.strip_prefix("sprawl-rm (Get-Item -LiteralPath ") {
        let (p, rest) = quoted(r)?;
        (rest == " -Force)").then_some((Action::Remove, p))?
    } else if let Some(r) = tail.strip_prefix("sprawl-clear ") {
        let (p, rest) = quoted(r)?;
        let days = rest.strip_prefix(' ')?.parse::<u32>().ok()?;
        (Action::Clear { days }, p)
    } else if let Some(r) = tail.strip_prefix("sprawl-match ") {
        let (p, rest) = quoted(r)?;
        let (pattern, rest) = quoted(rest.strip_prefix(' ')?)?;
        if !rest.is_empty() || pattern.is_empty() {
            return None;
        }
        (Action::Match { pattern }, p)
    } else {
        return None;
    };
    (path.to_lowercase() == f.path.to_string_lossy().to_lowercase()).then_some((act, admin))
}

/// A PowerShell single-quoted string at the start of `s` (quotes doubled inside, typographic
/// ones too, as [`crate::rules::ps_quote`] writes them), and what follows it.
fn quoted(s: &str) -> Option<(String, &str)> {
    let q = |c: char| matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}');
    let mut it = s.char_indices();
    let (_, first) = it.next()?;
    if !q(first) {
        return None;
    }
    let mut out = String::new();
    while let Some((i, c)) = it.next() {
        if q(c) {
            match it.clone().next() {
                Some((_, d)) if q(d) => {
                    it.next();
                    out.push(c);
                }
                _ => return Some((out, &s[i + c.len_utf8()..])),
            }
        } else {
            out.push(c);
        }
    }
    None
}

/// How an item went.
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    /// Bytes of the files removed.
    pub freed: u64,
    pub files: u64,
    /// Rows taken out of a database edited in place (a privacy part's `Edit`): not space, and
    /// never added to `freed`. None when nothing was edited; Some(0) when the edit ran and found
    /// nothing left to take out.
    pub edited: Option<u64>,
    /// The folder holding the copy of that database from before the edit, when rows went.
    pub edit_backup: Option<PathBuf>,
    /// What couldn't go, and why (the first few).
    pub problems: Vec<String>,
    /// Problems past the ones kept.
    pub more_problems: u64,
    /// Things worth saying that are not failures (an old copy of a database that couldn't be
    /// removed, say): the item itself still went.
    pub notes: Vec<String>,
    /// A tool's last lines of output.
    pub output: Vec<String>,
    pub stopped: bool,
    /// A tool ran past its limit: not a stop by the user, and not its own ending.
    pub timed_out: bool,
    /// Windows has not confirmed the job emptied; its pins belong to the cleanup owner.
    pub tool_unconfirmed: bool,
    /// The runner interrupted a started tool (Stop, timeout or a host error).
    pub tool_interrupted: bool,
    /// Last reported shrink phase; an in-flight dismount is not safe to retry by path.
    #[doc(hidden)]
    pub shrink_attachment: Option<ShrinkAttachment>,
    /// Items left because they were created or changed after the scan, and items that arrived
    /// in a folder after it was listed (the folder stays holding them).
    pub kept_new: u64,
    /// Clear: items left because they were newer than the age limit. Each of the folder's own
    /// items that its first pick by age ([`age`]) leaves counts once, whatever is in it; below
    /// them, each item that, checked again as it was met, was new by the limit
    /// ([`new_by_cut`]): made after it, or, but for a folder, written or changed after it. What
    /// the first pick leaves because it couldn't be read, or for an odd name, is a problem.
    pub kept_recent: u64,
    /// Items new or changed since the scan that went anyway ([`Spare::take_new`]); a new
    /// folder counts once, with all inside it.
    pub took_new: u64,
    /// The first ten of them.
    pub took_paths: Vec<PathBuf>,
    /// Of them, those the question didn't list ([`Spare::asked`]): how many, the first ten.
    pub unasked: u64,
    pub unasked_paths: Vec<PathBuf>,
    /// Some went that can't be told apart from what the question listed (it had too many).
    pub untracked: bool,
    /// Items left because the user chose to keep them.
    pub kept_chosen: u64,
    /// The first Keep (or scan exclusion supplied as a Keep) that spared an item.
    pub first_kept_path: Option<PathBuf>,
    /// Items left because they are on the never-list (a mail store, a disk image).
    pub kept_protected: u64,
    /// Bytes sent to the Recycle Bin (freed only when the bin is emptied), and their files.
    pub recycled: u64,
    pub recycled_files: u64,
    /// Names changed by a checked manual Delete, including empty folders and zero-byte files.
    pub removed: Vec<PathBuf>,
    /// A tool finished without a problem, but what it saved couldn't be measured (its folder
    /// couldn't be read completely before or after): nothing is credited, and it isn't a failure.
    pub saving_unknown: bool,
    /// A compress: what it did, file by file (what it saved is `before - after`, measured on
    /// the files themselves).
    pub compress: Option<sprawl_core::wof::Done>,
    /// A registry part's values removed, with the backup they can be put back from.
    pub registry: Option<crate::regclean::Done>,
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShrinkAttachment { Attached, Dismounting, Detached }

/// What a clean-up leaves alone besides the never-list. External clean-ups can't spare
/// individual files, so their entire scope must be clear of kept and skipped paths.
#[derive(Clone, Default)]
pub struct Spare {
    /// When the scan began: anything created or changed after it stays.
    pub since: Option<SystemTime>,
    /// Folders and files the user chose to keep: they, and everything inside them, stay.
    pub keep: Vec<PathBuf>,
    /// What the scan saw at a path (see [`seen_in`]): which file was there. An item at a path
    /// that isn't the one the scan saw there (another file or folder put in its place, or an
    /// old one moved in, which keeps its old times) is left as new. A folder whose own times
    /// changed after the scan is gone through, item by item, only when the scan knew it there
    /// by its id; otherwise it is held whole until it is scanned again. None: nothing is known.
    pub seen: Option<Seen>,
    /// A Delete the user picked by hand from the scan and confirmed past a warning: the items
    /// the warning named (see [`warned_set`]). Such an item, or anything inside one,
    /// that is on the never-list only by its name ([`crate::safety::found_by_name`]: a vault, a
    /// disk image, a test browser profile's files) and isn't in AppData goes too. None for
    /// everything else (clean-ups, the Advisor, Overwrite, Search's other drives), which leaves
    /// them alone; so is anything the warning didn't name (it appeared after the scan).
    pub warned: Option<std::sync::Arc<Vec<PathBuf>>>,
    /// A Delete the user picked by hand from the scan and confirmed after being told what is
    /// new or changed since the scan (see [`surprises`]): such items inside the picked item go
    /// too, as does anything that appears there before the worker reaches it; they are counted
    /// in [`Outcome::took_new`]. A name-protected item that is new and is inside a warned item
    /// without being named itself still stays. The picked item itself goes when only its times
    /// changed; when it isn't the item the scan saw, [`Spare::take_root_replaced`] decides.
    /// False for everything else, which leaves new items alone.
    pub take_new: bool,
    /// The picked item isn't the one the scan saw there (another id or volume, or nothing was
    /// there; see [`Spare::replaced`]) and the question said so: it goes all the same, as long
    /// as it is still the item the check found there (this id and volume). None: such an item
    /// is left alone with a note.
    pub take_root_replaced: Option<(u64, Option<u64>)>,
    /// With [`Spare::take_new`]: what the question listed. A new item it didn't list goes too,
    /// and is counted apart ([`Outcome::unasked`]). None: the check found too many to remember,
    /// so what went can't be told apart ([`Outcome::untracked`]).
    pub asked: Option<std::sync::Arc<Asked>>,
    /// The items of the plan this run is one of, by path: every item a clean-up was handed or
    /// had ticked, this one too. An item the scan can't tell for sure stays when another of
    /// them is in the same folder ([`plan_crowded`]), whatever order they run in. None: the
    /// item is judged alone.
    pub plan_roots: Option<std::sync::Arc<Vec<PathBuf>>>,
}

/// What a hand-picked Delete's question listed: the new items the check counted (by exact
/// path, ASCII letters folded as NTFS does for them), and items whose insides go unlisted (the
/// Keep-list items it showed).
#[derive(Debug, Default)]
pub struct Asked {
    paths: std::collections::HashSet<String>,
    within: Vec<PathBuf>,
}

impl Asked {
    pub fn new(paths: impl IntoIterator<Item = PathBuf>, within: Vec<PathBuf>) -> Self {
        Asked { paths: paths.into_iter().map(|p| ascii_key(&p)).collect(), within }
    }

    /// The question listed `p` (or a folder it is in that goes unlisted inside).
    pub fn has(&self, p: &Path) -> bool {
        self.paths.contains(&ascii_key(p)) || self.within.iter().any(|w| within_ascii(p, w))
    }
}

/// `p` as a key that matches what NTFS would take for the same name: ASCII letters folded only.
pub fn ascii_key(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase()
}

/// A picked item that isn't the one the scan saw: where, and which item the check found there.
#[derive(Clone, Debug, PartialEq)]
pub struct Replaced {
    pub path: PathBuf,
    pub id: u64,
    pub volume: Option<u64>,
}

/// What a hand-picked Delete would otherwise leave alone, found before its question. Every
/// item is counted; up to `shown` paths of each kind are kept for the question.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Surprises {
    /// Items new or changed since the scan (a new folder counts once, with all inside it).
    pub new: Vec<PathBuf>,
    pub new_count: u64,
    /// Items on the Keep list.
    pub kept: Vec<PathBuf>,
    pub kept_count: u64,
    /// The entries of the check's Keep list that cover, or lie inside, one of those kept items
    /// (ASCII letters folded, as NTFS does), up to [`KEEPS_SHOWN`]: the question lists every one,
    /// and a yes waives these and no others. One past them, or added to the list after the
    /// check, keeps, even where it covers an item the question listed.
    pub keeps: Vec<PathBuf>,
    /// How many more such entries there are than `keeps` holds: they keep, and the question
    /// says so.
    pub keeps_more: u64,
    /// Those `keeps_more` entries, by path: a yes doesn't go past them, and the Delete keeps
    /// what they cover even if another window takes one off the Keep list before its worker
    /// starts (the app adds them to what the Delete keeps).
    pub keeps_unshown: Vec<PathBuf>,
    /// Every kept item's path (not only those shown): what the worker no longer keeps.
    pub kept_all: Vec<PathBuf>,
    /// Picked items that are not the items the scan saw at their paths.
    pub replaced: Vec<Replaced>,
    /// Items protected by their name (a vault, saved passwords, a disk image) that are new or
    /// changed since the scan, in what the Delete's warning covers.
    pub named: Vec<PathBuf>,
    pub named_count: u64,
    /// Those of `named` (the ones the question names) the warning didn't name themselves (made
    /// since, inside a warned folder): added to the warned set on yes, so they go; the rest of
    /// `named_count`, and any such item appearing later, stay.
    pub warn_more: Vec<PathBuf>,
    /// The rest of `named_count`, by exact path: changed name-protected items the question
    /// doesn't name. It says they stay, and the app keeps them whatever any other grant (the
    /// warning made at the scan, an earlier question) says.
    pub named_more: Vec<PathBuf>,
    /// Every new and named item counted, to tell later which ones the question had. None past
    /// [`ALL_NEW_CAP`] of them.
    pub all_new: Option<Vec<PathBuf>>,
    /// Items the check couldn't open, and folders it couldn't list whole: what it didn't see.
    /// The Delete leaves them, and everything in them, as they are (see the app's Take).
    pub unseen: Vec<PathBuf>,
    /// Set by the app on a re-check, never by [`surprises`]: what an earlier question said it
    /// couldn't read and would leave, which this check could read. The question built from it
    /// says they go now; only a yes to that question takes them. Only paths this check itself
    /// opened or listed ([`Surprises::readable`]), and no more than the question names one by
    /// one ([`RELEASES_SHOWN`]).
    pub readable_now: Vec<PathBuf>,
    /// Set by the app with `readable_now`: how many more of them could be read now but aren't
    /// named, so stay as they are (the question says so).
    pub readable_more: u64,
    /// Of the paths the check was asked to watch ([`surprises_watching`]), those it opened (a
    /// file, or a folder it doesn't go into) or listed whole (a folder): what it saw for itself.
    pub readable: Vec<PathBuf>,
}

/// See [`Surprises::all_new`].
pub const ALL_NEW_CAP: usize = 10_000;

/// See [`Surprises::keeps`].
pub const KEEPS_SHOWN: usize = 20;

/// See [`Surprises::readable_now`].
pub const RELEASES_SHOWN: usize = 20;

/// Walk `paths` as a Delete with `spare` would, and say what it would leave alone as new since
/// the scan, kept or not the item scanned (a new folder counts as one item; Keeps and
/// name-protected items inside it are still looked for). What stays whatever the answer
/// (protected places and names not warned about, odd names, links, unreadable items) is not
/// counted. An item it couldn't open, or a folder it couldn't list whole, is in
/// [`Surprises::unseen`]: the Delete then leaves it as it is.
///
/// Err, with why, when it couldn't look: Windows wouldn't show cloud placeholders as they are
/// on this thread, so nothing was read; it was stopped; or it couldn't see more than
/// [`ALL_NEW_CAP`] items. Nothing it says is known then, and the Delete must not go ahead: a
/// yes takes new items it wasn't told about ([`Spare::asked`]).
pub fn surprises(paths: &[PathBuf], spare: &Spare, shown: usize, stop: &AtomicBool) -> Result<Surprises, String> {
    surprises_watching(paths, spare, shown, stop, &[])
}

/// [`surprises`], noting which of `watch` (what an earlier question couldn't read) it opened or
/// listed itself ([`Surprises::readable`]). One it never reached (inside a kept folder, or one
/// it couldn't read) isn't noted. A path is noted only as the very one watched, matched
/// exactly: noting it releases it, so another spelling (`a` for a watched `A`, another item in
/// a case-sensitive folder) isn't it.
pub fn surprises_watching(paths: &[PathBuf], spare: &Spare, shown: usize, stop: &AtomicBool, watch: &[PathBuf]) -> Result<Surprises, String> {
    let watch: std::collections::HashSet<&Path> = watch.iter().map(PathBuf::as_path).collect();
    let watched = |p: &Path| !watch.is_empty() && watch.contains(p);
    let mut s = Surprises { all_new: Some(Vec::new()), ..Default::default() };
    // cloud placeholders seen as they are, as the Delete will see them ([`run_ctx`])
    let _shown = win::expose_placeholders()?;
    let mut stack: Vec<(PathBuf, bool, bool)> = paths.iter().rev().map(|p| (p.clone(), false, true)).collect();
    while let Some((p, in_new, root)) = stack.pop() {
        if stop.load(Ordering::Relaxed) {
            return Err("the check was stopped".into());
        }
        if odd_name(&p) || spare.protects(&p) {
            continue;
        }
        if spare.kept_path(&p).is_some() {
            s.kept_count += 1;
            if s.kept.len() < shown { s.kept.push(p.clone()); }
            s.kept_all.push(p.clone());
            continue;
        }
        // what it can't see, the Delete leaves
        let unseen = |s: &mut Surprises, p: &Path| -> Result<(), String> {
            s.unseen.push(p.to_path_buf());
            match s.unseen.len() > ALL_NEW_CAP {
                true => Err(format!("more than {ALL_NEW_CAP} items in there couldn't be read")),
                false => Ok(()),
            }
        };
        let Ok((_h, info)) = win::open_attrs(&p) else {
            unseen(&mut s, &p)?;
            continue;
        };
        let mut now_new = in_new;
        let note = |s: &mut Surprises, p: &Path| match &mut s.all_new {
            Some(all) if all.len() < ALL_NEW_CAP => all.push(p.to_path_buf()),
            all => *all = None,
        };
        if root && spare.replaced(&p, &info) {
            s.replaced.push(Replaced { path: p.clone(), id: info.id, volume: info.volume });
            now_new = true;
        } else if never().path_hit(&p).is_some() {
            // not protected, so a name the warning covers: listed when new or changed
            if in_new || spare.is_new(&p, &info) {
                s.named_count += 1;
                // a yes takes only what the question names: past those, it stays protected
                if s.named.len() < shown {
                    s.named.push(p.clone());
                    if !spare.warned_exactly(&p) { s.warn_more.push(p.clone()); }
                } else {
                    s.named_more.push(p.clone());
                }
                note(&mut s, &p);
                now_new = true;
            }
        } else if !in_new && spare.is_new(&p, &info) {
            s.new_count += 1;
            if s.new.len() < shown { s.new.push(p.clone()); }
            note(&mut s, &p);
            now_new = true;
        }
        if info.attrs & DIRECTORY != 0 && info.attrs & (REPARSE | crate::dupes::NOT_LOCAL) == 0 {
            match list_for_check(&p) {
                Ok((kids, 0)) => {
                    if watched(&p) { s.readable.push(p.clone()); }
                    stack.extend(kids.into_iter().rev().map(|k| (k, now_new, false)))
                }
                // some names unknown: the folder is left whole
                _ => unseen(&mut s, &p)?,
            }
        } else if watched(&p) {
            s.readable.push(p.clone());
        }
    }
    let mut entries: Vec<PathBuf> = spare.keep.iter().filter(|k| s.kept_all.iter().any(|p| within_ascii(p, k) || within_ascii(k, p))).cloned().collect();
    // past the ones the question lists, each is carried by path: what it covers stays
    s.keeps_unshown = entries.split_off(KEEPS_SHOWN.min(entries.len()));
    s.keeps_more = s.keeps_unshown.len() as u64;
    s.keeps = entries;
    Ok(s)
}

/// [`list`], for [`surprises`] (a test can make it fail there: [`CHECK_CANT_LIST`]).
fn list_for_check(p: &Path) -> std::io::Result<(Vec<PathBuf>, usize)> {
    #[cfg(test)]
    if CHECK_CANT_LIST.with(|c| c.borrow().iter().any(|x| x == p)) {
        return Err(std::io::Error::other("a test's refusal"));
    }
    list(p)
}

/// What a Delete of several items learns as it goes, kept from one item to the next.
///
/// - Files it took one name of (a hard link): that stamps the file's change time, which is no
///   change since the scan for its other names (cargo's `debug\app.exe` is `deps\app-hash.exe`).
///   Only full ids (NTFS) are kept and matched.
/// - Folders it changed itself. Deleting in a folder moves the folder's times, and an item the
///   scan has no id for counts as new in a folder that changed since the scan
///   ([`Spare::is_new`]). So each folder's state is noted when first met (changed since the
///   scan or not), and its time read back after each of the run's own changes in it: it counts
///   as changed only if it had changed before the run, or if its time moved since the run's own
///   last change. Its time is also read just before each of the run's own changes: moved since
///   the last look, something else changed it, and from then on it counts as changed for good.
///   What still goes unseen is a change by something else within the same clock tick as the
///   run's own (the times have 100 ns steps on NTFS but move with the system clock's tick,
///   about 16 ms; FAT keeps them to 2 seconds). Only a hand-picked Delete, which takes new
///   items anyway, looks at folders so ([`RunCtx::hand_picked`]); every other run reads the
///   folder's time as it is, as before, and holds an item it can't tell for sure wherever
///   anything else in its folder could go before it ([`crowd`]).
#[derive(Default, Debug)]
pub struct RunCtx {
    unlinked: std::collections::HashSet<(u64, u64)>,
    stamps: std::collections::HashMap<PathBuf, (bool, Option<i64>)>,
    /// The run's own changes to folders don't count as changes since the scan.
    mask: bool,
}

impl RunCtx {
    /// For a Delete picked by hand: the run's own changes to a folder are told apart.
    pub fn hand_picked() -> Self {
        RunCtx { mask: true, ..Default::default() }
    }

    /// The run is about to change something in folder `p`, whose time is `now`: if it moved
    /// since the run last looked, something else changed it.
    fn before_ours(&mut self, p: &Path, now: Option<i64>, since: Option<i64>) {
        let (Some(now), Some(since)) = (now, since) else { return };
        if let Some(e) = self.stamps.get_mut(&lower(p)) {
            if match e.1 { Some(ours) => now != ours, None => now > since } {
                e.0 = true;
            }
        }
    }

    fn took_a_name(&mut self, info: &win::Info) {
        if info.attrs & DIRECTORY == 0 && info.links > 1 && info.id_exact {
            if let Some(v) = info.volume { self.unlinked.insert((v, info.id)); }
        }
    }

    fn had_a_name_taken(&self, info: &win::Info) -> bool {
        info.attrs & DIRECTORY == 0 && info.id_exact && info.volume.is_some_and(|v| self.unlinked.contains(&(v, info.id)))
    }

    /// Folder `p`, its time `now`, met (only the first meeting counts).
    fn met(&mut self, p: &Path, now: i64, since: i64) {
        self.stamps.entry(lower(p)).or_insert((now > since, None));
    }

    /// The run changed something in folder `p`, whose time is now `now`.
    fn changed_by_us(&mut self, p: &Path, now: Option<i64>) {
        if let (Some(e), Some(now)) = (self.stamps.get_mut(&lower(p)), now) {
            e.1 = Some(now);
        }
    }

    /// Folder `p`, whose time is `now`, changed since the scan by anything but this run.
    fn changed(&self, p: &Path, now: i64, since: i64) -> bool {
        if !self.mask {
            return now > since;
        }
        match self.stamps.get(&lower(p)) {
            Some(&(before, Some(ours))) => before || now != ours,
            Some(&(before, None)) => before || now > since,
            None => now > since,
        }
    }
}

/// `p` is `w` or inside it, ignoring case (as [`Spare::keep`] is matched).
pub fn path_within(p: &Path, w: &Path) -> bool {
    lower(p).starts_with(lower(w))
}

/// What the scan saw at a path: which file was there (its id on the volume, see
/// [`sprawl_core::Node::id`]), nothing (the scan listed that folder with ids and nothing had
/// that name), or not known (the scan didn't cover it, or had no ids there).
///
/// An item is known with the volume its scan root was on when it was scanned (when it could be
/// read then), so a match is the same file id on the same volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SeenAt {
    Item(u64, Option<u64>),
    Nothing,
    Unknown,
}

/// See [`Spare::seen`].
pub type Seen = std::sync::Arc<dyn Fn(&Path) -> SeenAt + Send + Sync>;

/// [`Spare::seen`] from the tree the clean-up was reviewed on, each name matched in its own
/// case. The entries of the last folders looked in are kept by name (a clean-up goes folder by
/// folder).
pub fn seen_in(tree: std::sync::Arc<sprawl_core::Tree>) -> Seen {
    type Folder = (PathBuf, Option<std::collections::HashMap<String, u64>>);
    let recent: std::sync::Mutex<std::collections::VecDeque<Folder>> = std::sync::Mutex::new(std::collections::VecDeque::new());
    std::sync::Arc::new(move |p: &Path| {
        // the volume p's scan root was on when it was scanned (read then, root by root)
        let volume = tree.volume_of(p);
        let node = |n: usize| match tree.nodes[n].id { 0 => SeenAt::Unknown, id => SeenAt::Item(id, volume) };
        let (Some(parent), Some(name)) = (p.parent(), p.file_name().and_then(|n| n.to_str())) else {
            return crate::history::find_path(&tree, p).map_or(SeenAt::Unknown, node);
        };
        let mut recent = recent.lock().unwrap_or_else(|e| e.into_inner());
        let at = match recent.iter().position(|(f, _)| f == parent) {
            Some(i) => i,
            None => {
                // a folder the scan listed with ids: its entries by name (0: not known)
                let kids = crate::history::find_path(&tree, parent).filter(|&n| tree.nodes[n].is_dir && tree.nodes[n].id != 0)
                    .map(|n| tree.nodes[n].children.iter().map(|&c| (tree.nodes[c].name.clone(), tree.nodes[c].id)).collect());
                if recent.len() >= 16 { recent.pop_back(); }
                recent.push_front((parent.to_path_buf(), kids));
                0
            }
        };
        match &recent[at].1 {
            Some(kids) => match kids.get(name) {
                Some(0) => SeenAt::Unknown,
                Some(&id) => SeenAt::Item(id, volume),
                None => SeenAt::Nothing,
            },
            // the parent isn't a folder the scan listed with ids: the path itself, a scan root
            None => crate::history::find_path(&tree, p).map_or(SeenAt::Unknown, node),
        }
    })
}

impl std::fmt::Debug for Spare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spare").field("since", &self.since).field("keep", &self.keep).field("seen", &self.seen.is_some()).field("warned", &self.warned).field("take_new", &self.take_new).field("take_root_replaced", &self.take_root_replaced).field("asked", &self.asked.is_some()).field("plan_roots", &self.plan_roots).finish()
    }
}

impl Spare {
    /// `p` is on the never-list by the end of its path and must stay (see [`Spare::warned`]).
    fn protects(&self, p: &Path) -> bool {
        never().path_hit(p).is_some_and(|e| !(crate::safety::found_by_name(e) && self.was_warned(p) && !never().in_app_data(&p.to_string_lossy())))
    }

    /// A selected item (a run's root) is protected by its name: as [`Spare::protects`] judges
    /// what is inside, and also by any never-list entry found by name that it falls under,
    /// folder rules (`?:\**\Thunderbird\Profiles\**`) included, as the Delete's question
    /// judges it. The walk starts below such a folder, so it never meets the folder itself.
    /// Only the warning's own exceptions go.
    pub(crate) fn root_protected(&self, p: &Path) -> bool {
        if self.protects(p) {
            return true;
        }
        let s = p.to_string_lossy();
        never().all_hits(&s).into_iter().any(crate::safety::found_by_name) && !(self.was_warned(p) && !never().in_app_data(&s))
    }

    /// `p`, or a folder above it, is one of the items the Delete's warning named, matched name
    /// by name exactly as named: a grant, so another spelling (`a\vault.kdbx` for a named `A`)
    /// isn't covered. A folder named covers what is inside it, in its own spelling.
    pub fn was_warned(&self, p: &Path) -> bool {
        self.warned.as_ref().is_some_and(|w| w.iter().any(|w| p.starts_with(w)))
    }

    /// `p` itself is one of the items the Delete's warning named, exactly as it named it: a
    /// grant, so another spelling (`a.kdbx` for a named `A.kdbx`) isn't it.
    pub fn warned_exactly(&self, p: &Path) -> bool {
        self.warned.as_ref().is_some_and(|w| w.iter().any(|w| w.as_path() == p))
    }

    /// `p` is protected by its name and goes only because a folder above it was warned about:
    /// when it is new or changed since the scan it stays (the warning never showed it).
    fn named_inside_only(&self, p: &Path) -> bool {
        never().path_hit(p).is_some() && !self.protects(p) && !self.warned_exactly(p)
    }

    /// The item at `p` is not the one the scan saw there: another id, the same id on another
    /// volume, or nothing was there. Times don't count here. False when nothing is known.
    pub(crate) fn replaced(&self, p: &Path, info: &win::Info) -> bool {
        if self.since.is_none() {
            return false;
        }
        match self.seen.as_ref().map_or(SeenAt::Unknown, |s| s(p)) {
            SeenAt::Item(id, _) if id != info.id => true,
            SeenAt::Item(_, Some(v)) => info.volume.is_some_and(|now| now != v),
            SeenAt::Nothing => true,
            _ => false,
        }
    }

    /// `p` is one of the kept paths, or inside one.
    pub fn keeps(&self, p: &Path) -> bool {
        self.kept_path(p).is_some()
    }

    /// The saved path that protects `p`.
    pub fn kept_path(&self, p: &Path) -> Option<&Path> {
        let p = lower(p);
        self.keep.iter().find(|k| p.starts_with(lower(k))).map(PathBuf::as_path)
    }

    /// The item at `p` was created or changed after the scan (by its open handle's times), or
    /// isn't the one the scan saw there (by its id).
    pub(crate) fn is_new(&self, p: &Path, info: &win::Info) -> bool {
        self.is_new_in(p, info, None)
    }

    /// [`Spare::is_new`], with whether `p`'s folder changed since the scan given (see
    /// [`RunCtx`]); None: its times are read now.
    pub(crate) fn is_new_in(&self, p: &Path, info: &win::Info, folder_changed: Option<&dyn Fn() -> bool>) -> bool {
        let Some(since) = self.since else { return false };
        let ft = filetime(since);
        if info.created > ft {
            return true;
        }
        let seen = self.seen.as_ref().map_or(SeenAt::Unknown, |s| s(p));
        match seen {
            // another item put at this path, or one moved in from elsewhere with its old times
            SeenAt::Item(id, _) if id != info.id => return true,
            // the same id, but on another volume than the scan saw (a drive letter given to
            // another disk since): not the same item, whatever its times
            SeenAt::Item(_, Some(v)) if info.volume.is_some_and(|now| now != v) => return true,
            SeenAt::Nothing => return true,
            _ => {}
        }
        // the very item the scan saw: the same id, which is its full id (ReFS doesn't keep the
        // short one unique), on the same volume (Astra 1.0.2 round 4, S1 #3)
        let known = matches!(seen, SeenAt::Item(_, Some(v)) if info.id_exact && info.volume == Some(v));
        if info.newest > ft {
            // A folder's own write and change times move whenever something inside it does.
            // When the scan knew this very folder here, what is inside is looked at one by one,
            // each by this same test. Otherwise a changed folder may be another one put in its
            // place, with old files inside that keep their old times: it is held whole until
            // it is scanned again. A file changed since the scan stays.
            let plain_dir = info.attrs & DIRECTORY != 0 && info.attrs & REPARSE == 0;
            return !plain_dir || !known;
        }
        // An item not known for sure in a folder that changed since the scan may have been put
        // there since with its old times (a folder gone through one by one because the scan
        // knew it): it stays, with all inside it.
        !known && self.seen.is_some() && match folder_changed {
            Some(changed) => changed(),
            None => self.folder_changed_now(p),
        }
    }

    /// The folder `p` is in changed since the scan, by its times now (or it can't be read, or
    /// there is none). False without a scan time.
    fn folder_changed_now(&self, p: &Path) -> bool {
        let Some(since) = self.since else { return false };
        p.parent().is_none_or(|d| win::open_attrs(d).map_or(true, |(_, i)| i.newest > filetime(since)))
    }

    /// Another item of the plan this run is one of is in the same folder as `p`
    /// ([`Spare::plan_roots`], [`plan_crowded`]).
    pub(crate) fn plan_crowded(&self, p: &Path) -> bool {
        self.plan_roots.as_ref().is_some_and(|roots| plan_crowded(roots, p))
    }

    /// [`Spare::is_new`] for one of a privacy part's files, `own` being all of them (a set and
    /// its side files, or a database and its side files): one the scan can't tell for sure
    /// stays when another item of the plan, not one of `own`, is in its folder, as an item a
    /// clean-up walks does ([`plan_crowded`]). Deleting or editing a part's files moves its
    /// folder's times, so without this, of two parts in one profile, whichever ran first went.
    pub(crate) fn is_new_part(&self, p: &Path, info: &win::Info, own: &[PathBuf]) -> bool {
        let crowded = || {
            self.plan_roots.as_ref().is_some_and(|roots| {
                let others: Vec<PathBuf> = roots.iter().filter(|r| !own.iter().any(|o| same_path(o, r))).cloned().collect();
                plan_crowded(&others, p)
            })
        };
        self.is_new_in(p, info, Some(&|| crowded() || self.folder_changed_now(p)))
    }
}

/// Another of a plan's items `roots` is in the folder `p` is in (names compared ignoring case,
/// `p` itself not counted).
///
/// The rule it serves, in every run but a hand-picked Delete: an item the scan can't tell for
/// sure (no id, or not one it can match) stays, as new, when this holds. Each item of a plan
/// runs on its own, and an item with no id in a folder changed since the scan stays
/// ([`Spare::is_new_in`]); so before, of two such items side by side, the one that ran first
/// went and its delete moved the folder's time, which held the other. Decided from the plan
/// before anything runs, the answer is the same in every order, and Preview, given the same
/// plan, counts what the run frees. It is [`crowd`] for the plan's own items.
pub fn plan_crowded(roots: &[PathBuf], p: &Path) -> bool {
    let me = lower(p);
    let Some(folder) = me.parent() else { return false };
    roots.iter().any(|r| {
        let r = lower(r);
        r != me && r.parent() == Some(folder)
    })
}

/// The plan's items `roots` that bear on what a clean-up of `p` takes ([`plan_crowded`] for
/// `p` and for everything inside it): those in the folder `p` is in, and those inside `p`;
/// lower-case, sorted, `p` itself not counted. A count of `p` made in one plan holds in
/// another with the same.
pub fn plan_context(roots: &[PathBuf], p: &Path) -> Vec<PathBuf> {
    let me = lower(p);
    let folder = me.parent();
    let mut out: Vec<PathBuf> = roots.iter().map(|r| lower(r)).filter(|r| *r != me && (r.parent() == folder || r.starts_with(&me))).collect();
    out.sort();
    out.dedup();
    out
}

/// [`Spare::warned`] from the paths a Delete's warning named.
pub fn warned_set(paths: impl IntoIterator<Item = PathBuf>) -> std::sync::Arc<Vec<PathBuf>> {
    std::sync::Arc::new(paths.into_iter().collect())
}

/// `p` is `w` or inside it, name by name, ignoring case in ASCII letters only (as NTFS would
/// for them): no other letters are folded, so a look-alike name never matches.
pub fn within_ascii(p: &Path, w: &Path) -> bool {
    let mut pc = p.components();
    w.components().all(|c| pc.next().is_some_and(|d| d.as_os_str().to_string_lossy().eq_ignore_ascii_case(&c.as_os_str().to_string_lossy())))
}

fn lower(p: &Path) -> PathBuf {
    PathBuf::from(p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase())
}

/// A time as Windows stores it in a file (100 ns steps since 1601).
fn filetime(t: SystemTime) -> i64 {
    const UNIX_AT: i64 = 116_444_736_000_000_000;
    match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => UNIX_AT + (d.as_nanos() / 100) as i64,
        Err(e) => UNIX_AT - (e.duration().as_nanos() / 100) as i64,
    }
}

impl Outcome {
    fn took(&mut self, p: &Path, spare: &Spare) {
        self.took_new += 1;
        if self.took_paths.len() < 10 { self.took_paths.push(p.to_path_buf()); }
        match &spare.asked {
            Some(a) if a.has(p) => {}
            Some(_) => {
                self.unasked += 1;
                if self.unasked_paths.len() < 10 { self.unasked_paths.push(p.to_path_buf()); }
            }
            None => self.untracked = true,
        }
    }

    /// Add what `other` took (see [`Outcome::took`]).
    fn took_with(&mut self, other: Outcome) {
        self.took_new += other.took_new;
        self.unasked += other.unasked;
        self.untracked |= other.untracked;
        for p in other.took_paths { if self.took_paths.len() < 10 { self.took_paths.push(p); } }
        for p in other.unasked_paths { if self.unasked_paths.len() < 10 { self.unasked_paths.push(p); } }
    }

    fn kept(&mut self, keep: &Path) {
        self.kept_chosen += 1;
        self.first_kept_path.get_or_insert_with(|| keep.to_path_buf());
    }

    pub(crate) fn problem(&mut self, p: &Path, why: impl std::fmt::Display) {
        if self.problems.len() < 8 {
            self.problems.push(format!("{}: {why}", p.display()));
        } else {
            self.more_problems += 1;
        }
    }
}
const REPARSE: u32 = 0x400;
const DIRECTORY: u32 = 0x10;
/// Junctions and symbolic links (and other "points elsewhere" tags) have this bit in their tag.
const NAME_SURROGATE: u32 = 0x2000_0000;

/// Run `action` on `path`, leaving what `spare` names. `progress` gets the bytes freed so far.
///
/// Everything is done through handles: each item is opened without following a link, checked
/// and deleted through that handle, and each folder stays open (and so can't be renamed or
/// swapped for a link) while what is in it goes. The root's real path is checked once open.
pub fn run(path: &Path, action: &Action, spare: &Spare, stop: &AtomicBool, progress: &mut dyn FnMut(u64)) -> Outcome {
    run_with(path, action, spare, None, stop, progress)
}

/// [`run`], sending what would be deleted to the Recycle Bin when `bin` is given (the user's own
/// files). The same items are left as for a delete: new since the scan, kept, never-list names,
/// odd names, a path that leads elsewhere. A link can't go to the bin and stays where it is (a
/// delete removes it as a link). A folder goes to the
/// bin whole only when nothing inside it must stay; otherwise what can go goes, one by one. What
/// can't go to the bin (none for this volume, too big for it) stays as it is, with the reason:
/// it is never deleted instead. `progress` gets the bytes freed and sent to the bin so far.
pub fn run_with(path: &Path, action: &Action, spare: &Spare, bin: Option<&mut Result<crate::recycle::Bin, String>>, stop: &AtomicBool, progress: &mut dyn FnMut(u64)) -> Outcome {
    // not hand-picked: folders' times are read as they are
    run_ctx(path, action, spare, bin, stop, &mut RunCtx::default(), progress)
}

/// What the review that confirmed a run showed of one privacy part, carried with the part's
/// work item to the worker (the port's clean-up flow binds it; 1.0.16's front end runs
/// unbound). The worker compares it with what it finds when it opens the part, and holds the
/// whole part on any difference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    /// The part wasn't in the review that confirmed the run: held.
    Missing,
    /// A browser set: exactly these files, its side files (`-journal`, `-wal`, `-shm`) included.
    Files(Vec<PathBuf>),
    /// A database edit: at most this many rows.
    Rows(u64),
    /// A registry part: the fingerprint of its values ([`crate::regclean::fingerprint`]).
    Values(u64),
    /// A virtual disk and its ancestor chain, checked again with pins for the job.
    Shrink(crate::remedies::ReviewedShrink),
}

/// [`run_with`] for a privacy part bound to what its review showed (`shown`, see [`Shown`]);
/// None runs as [`run_with`] does.
pub fn run_shown(path: &Path, action: &Action, spare: &Spare, bin: Option<&mut Result<crate::recycle::Bin, String>>, stop: &AtomicBool, shown: Option<&Shown>, progress: &mut dyn FnMut(u64)) -> Outcome {
    run_bound(path, action, spare, bin, stop, &mut RunCtx::default(), shown, None, progress)
}

/// [`run_with`] as one of several items of the same Delete, which share `ctx`.
pub fn run_ctx(path: &Path, action: &Action, spare: &Spare, bin: Option<&mut Result<crate::recycle::Bin, String>>, stop: &AtomicBool, ctx: &mut RunCtx, progress: &mut dyn FnMut(u64)) -> Outcome {
    run_bound(path, action, spare, bin, stop, ctx, None, None, progress)
}

/// A checked Delete can revalidate its selection at the root and its protections at each change.
#[derive(Clone, Copy)]
pub enum DeleteStep { Root, Change }

pub type OpenedCheck<'a> = dyn FnMut(&Path, &std::fs::File, DeleteStep) -> Option<String> + 'a;

#[allow(clippy::too_many_arguments)]
pub fn remove_ctx_checked(path: &Path, spare: &Spare, bin: Option<&mut Result<crate::recycle::Bin, String>>, stop: &AtomicBool, ctx: &mut RunCtx, check: &mut OpenedCheck<'_>, progress: &mut dyn FnMut(u64)) -> Outcome {
    run_bound(path, &Action::Remove, spare, bin, stop, ctx, None, Some(check), progress)
}

/// Why a part bound to its review is held before it is opened: bound to nothing, or to what
/// another kind of part shows.
fn shown_refusal(action: &Action, shown: Option<&Shown>) -> Option<&'static str> {
    match (action, shown) {
        (_, None) => None,
        (_, Some(Shown::Missing)) => Some("left alone: it wasn't in the review that confirmed this clean-up. Review it again"),
        (Action::Set { .. }, Some(Shown::Files(_))) | (Action::Edit { .. }, Some(Shown::Rows(_))) | (Action::Reg { .. }, Some(Shown::Values(_))) => None,
        (_, Some(Shown::Shrink(_))) if crate::remedies::is_shrink(action) => None,
        _ => Some("left alone: what the review showed of it isn't what it is. Review it again"),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_bound(path: &Path, action: &Action, spare: &Spare, bin: Option<&mut Result<crate::recycle::Bin, String>>, stop: &AtomicBool, ctx: &mut RunCtx, shown: Option<&Shown>, check: Option<&mut OpenedCheck<'_>>, progress: &mut dyn FnMut(u64)) -> Outcome {
    let mut o = Outcome::default();
    if let Some(why) = shown_refusal(action, shown) {
        o.problem(path, why);
        return o;
    }
    // A registry part: no file is touched. The fixed keys are read again now, every value is
    // backed up, and only then are the values removed; the backup's reason comes back as a
    // problem, with nothing removed when it couldn't be written. Bound to its review, only while
    // its values are the ones the review showed.
    if let Action::Reg { part } = action {
        if !crate::regclean::is_id(part) {
            o.problem(path, "left alone: not a registry part Sprawl knows");
            return o;
        }
        let (reg, problems) = match shown {
            Some(Shown::Values(fp)) => crate::regclean::remove_reviewed(part, *fp),
            _ => crate::regclean::remove(part),
        };
        for p in problems {
            o.problem(path, p);
        }
        o.registry = reg;
        if stop.load(Ordering::Relaxed) {
            o.stopped = true;
        }
        return o;
    }
    // Network shares and mapped network drives are scanned read only: no action of any kind
    // (a tool command, a privacy set, hard links, a delete) runs on one, whatever offered it.
    // A tool also names its targets inside the command (compact on a folder, a disk image to
    // shrink): every path written there must be local too, not just the finding's own path.
    let named: Vec<PathBuf> = match action {
        Action::Tool { command } => quoted_paths(command),
        _ => Vec::new(),
    };
    let targets: Vec<&Path> = match action {
        Action::Set { files, .. } => std::iter::once(path).chain(files.iter().map(PathBuf::as_path)).collect(),
        Action::Edit { file, .. } => vec![path, file.as_path()],
        Action::Link { keep, copies } => std::iter::once(path).chain(std::iter::once(keep.as_path())).chain(copies.iter().map(PathBuf::as_path)).collect(),
        _ => std::iter::once(path).chain(named.iter().map(PathBuf::as_path)).collect(),
    };
    if let Some(e) = targets.iter().find_map(|t| sprawl_core::local::lexical(t).err()) {
        o.problem(path, format!("left alone: {e}"));
        return o;
    }
    // what is read from here on sees a cloud placeholder as it is (a reparse point, cloud or
    // offline), however Windows would show it to this program by default; the thread's own
    // mode is put back when the run ends. If it can't be, nothing is touched. A tool's command
    // runs in its own process and reads nothing here.
    let _shown = match action {
        Action::Tool { .. } => None,
        _ => match win::expose_placeholders() {
            Ok(shown) => Some(shown),
            Err(why) => {
                o.problem(path, format!("left alone: {why}"));
                return o;
            }
        },
    };
    match action {
        // Sprawl's own compression: each file checked now and compressed through its held
        // folder; `progress` gets the bytes gone through, not freed
        Action::Tool { .. } if crate::remedies::is_compress(action) => o.problem(path, "left alone: compression needs a reviewed directory"),
        // A package manager clears wherever it is set up to keep its cache, which need not be
        // the folder that was reviewed. So it is told that folder (a flag, or the variable it
        // reads before its settings files), asked with the very same binding where it would
        // clear, and run only when its whole answer is that folder, held meanwhile.
        Action::Tool { command } if crate::remedies::is_shrink(action) => {
            let Some(Shown::Shrink(reviewed)) = shown else {
                o.problem(path, "left alone: the virtual disk needs to be reviewed before shrinking");
                return o;
            };
            // The attachment signal only authorizes recovery for the very path in this command.
            if [false, true].into_iter().any(|docker| crate::remedies::shrink_command(path, docker) == *command) {
                #[cfg(not(test))]
                run_recorded_shrink(path, &mut o, || crate::remedies::prepare_shrink(path), |out, pins| {
                    let pinned = match reviewed.pin(path) {
                        Ok(pinned) => pinned,
                        Err(why) => {
                            out.problem(path, why);
                            return ToolRun::NotStarted;
                        }
                    };
                    let pins = pins.also(pinned);
                    let run = tool_with_limit(command, stop, out, &[], pins.clone(), Duration::from_secs(3600));
                    recover_shrink(path, out, |recovery| {
                        tool_with(&crate::remedies::detach_command(path), &AtomicBool::new(false), recovery, &[], pins);
                    });
                    run
                });
                #[cfg(test)]
                match reviewed.pin(path) {
                    Ok(_) => o.problem(path, "a shrink in tests needs a fixture record and tool"),
                    Err(why) => o.problem(path, why),
                }
            } else {
                o.problem(path, "left alone: the shrink command doesn't match this virtual disk");
            }
        }
        Action::Tool { .. } => o.problem(path, "left alone: an external cleanup needs its built-in rule and a reviewed scope"),
        Action::Set { part, files } => match (crate::privacy::part(part), crate::privacy::Places::current()) {
            (Some(p), Some(places)) if same_path(path, files.first().map_or(Path::new(""), |f| f.as_path())) => {
                let now = crate::procs::running();
                let reviewed = match shown {
                    Some(Shown::Files(f)) => Some(f.as_slice()),
                    _ => None,
                };
                set(p, files, reviewed, spare, stop, &places, now.as_ref(), &crate::inuse::in_use, &mut o, progress)
            }
            (Some(_), None) => o.problem(path, "left alone: this account's AppData folders couldn't be worked out"),
            _ => o.problem(path, "left alone: not a privacy part Sprawl knows"),
        },
        // a privacy part that edits one database: its own checks, copy and transaction
        Action::Edit { part, file, rows } => match (crate::privacy::part(part), crate::privacy::Places::current()) {
            (Some(p), Some(places)) if same_path(path, file) && p.edit.is_some() => {
                let now = crate::procs::running();
                // both ceilings hold: the rows the action carries (what the confirmation showed,
                // capped by it) and, bound to its review, what that review showed: the fewer wins
                let ceiling = match shown {
                    Some(Shown::Rows(n)) => (*rows).min(*n),
                    _ => *rows,
                };
                crate::privacy::edit::run(p, file, ceiling, spare, stop, &places, now.as_ref(), &crate::inuse::in_use,
                    crate::exclusions::for_overwrite, &mut o, progress)
            }
            (Some(_), None) => o.problem(path, "left alone: this account's AppData folders couldn't be worked out"),
            _ => o.problem(path, "left alone: not a privacy part Sprawl knows"),
        },
        Action::Link { keep, copies } => {
            if copies.first().is_some_and(|c| same_path(c, path)) {
                link(keep, copies, spare, stop, &mut o, progress)
            } else {
                o.problem(path, "left alone: not the copies Sprawl found")
            }
        }
        _ => tree(path, action, spare, bin, stop, ctx, check, &mut o, progress),
    }
    if stop.load(Ordering::Relaxed) {
        o.stopped = true;
    }
    o
}

/// Whether the record of a disk being shrunk can go. A detach Windows confirmed (the shrink's
/// own, or the recovery's after a Stop) always lets it go. Without an attachment signal, only
/// a refusal before launch can clear the fresh entry. The script may fail before sending a
/// signal, even after an attachment.
fn shrink_record_done(o: &Outcome, recorded_before: bool, run: &ToolRun) -> bool {
    match o.shrink_attachment {
        Some(ShrinkAttachment::Detached) => true,
        None => !recorded_before && matches!(run, ToolRun::NotStarted),
        Some(_) => false,
    }
}

fn run_recorded_shrink(path: &Path, out: &mut Outcome,
    prepare: impl FnOnce() -> std::io::Result<crate::remedies::ShrinkRun>,
    run: impl FnOnce(&mut Outcome, ToolPins) -> ToolRun,
) {
    use std::sync::Arc;
    let record = match prepare() {
        Ok(record) => Arc::new(record),
        Err(error) => {
            out.problem(path, format!("shrink did not start because Sprawl couldn't save its recovery record ({error})"));
            return;
        }
    };
    let run = run(out, ToolPins::hold(record.clone()));
    if shrink_record_done(out, record.recorded_before, &run) {
        if let Err(error) = Arc::into_inner(record).map_or(Ok(()), crate::remedies::ShrinkRun::retire) {
            out.notes.push(format!("Sprawl couldn't clear its shrink recovery record ({error})."));
        }
    }
}

fn recover_shrink(path: &Path, shrink: &mut Outcome, detach: impl FnOnce(&mut Outcome)) {
    use ShrinkAttachment::*;
    if shrink.shrink_attachment == Some(Detached)
        || !(shrink.shrink_attachment.is_some() || shrink.timed_out || shrink.tool_interrupted) { return; }
    let mut recovery = Outcome::default();
    if shrink.shrink_attachment == Some(Attached) && !shrink.tool_unconfirmed {
        detach(&mut recovery);
        shrink.tool_unconfirmed |= recovery.tool_unconfirmed;
        if recovery.problems.is_empty() && recovery.more_problems == 0 && !recovery.stopped && !recovery.timed_out && !recovery.tool_unconfirmed {
            shrink.shrink_attachment = Some(Detached);
            return;
        }
        if let Some(why) = recovery.problems.first() { shrink.problem(path, format!("detach recovery didn't finish: {why}")); }
    }
    let when = if shrink.tool_unconfirmed { " Once Windows has stopped the tool," } else { "" };
    shrink.problem(path, format!("Sprawl couldn't confirm that the disk is detached.{when} Check this exact disk in Disk Management before starting WSL or Docker. If it is still attached and not in use, detach it (Action > Detach VHD), or restart Windows"));
}

pub fn run_reviewed_compression(path: &Path, receipt: &crate::remedies::ReviewedCompression, spare: &Spare, stop: &AtomicBool, progress: &mut dyn FnMut(u64), batch: &mut crate::remedies::CompressionBatch) -> Outcome {
    let mut o = Outcome::default();
    match crate::remedies::compress_scope(receipt, spare, stop, progress, batch) {
        Ok(d) => {
            o.stopped = d.stopped;
            o.files = d.compressed as u64;
            if d.failed > 0 {
                o.problem(path, format!("{} file(s) couldn't be compressed ({})", d.failed, d.first_error.as_deref().unwrap_or("no reason given")));
            }
            o.compress = Some(d);
        }
        Err(e) => o.problem(path, format!("left alone: {e}")),
    }
    o
}

/// A program's own clean-up, not either of the in-place remedies.
pub fn is_external_cleanup(action: &Action) -> bool {
    matches!(action, Action::Tool { .. }) && !crate::remedies::in_place(action)
}

/// A snapshot of the two user protections. Add what was already kept at review/start:
/// another window can add protection but can't make this run forget protections it saw.
pub struct ToolProtection {
    kept: Vec<PathBuf>,
    skipped: Vec<PathBuf>,
}

impl ToolProtection {
    pub fn load(kept: &[PathBuf]) -> Result<Self, String> {
        crate::require_write().map_err(|e| e.to_string())?;
        let mut kept = kept.to_vec();
        crate::memory::refresh_keeps(&mut kept)?;
        let skipped = crate::exclusions::for_external_cleanup()
            .map_err(|e| format!("Folders to skip couldn't be read ({e})"))?;
        Ok(Self { kept, skipped })
    }

    fn check(&self, root: &Path) -> Result<(), String> {
        let scope = tool_path(root);
        if let Some(kept) = self.kept.iter().find(|p| {
            let p = tool_path(p);
            if !p.is_absolute() || p.components().any(|part| part == std::path::Component::ParentDir) { return true; }
            // Hold the containing scope at the first ambiguous spelling rather than ignoring
            // the Keep (e.g. an 8.3 alias, a stream name, or a trailing dot/space).
            let mut prefix = PathBuf::new();
            for part in p.components() {
                if let std::path::Component::Normal(s) = part {
                    let s = s.to_string_lossy();
                    // only a name of the 8.3 form can be an alias: `~archive` is an ordinary name
                    if crate::memory::short_alias_like(&s) || s.contains(':') || s.ends_with(['.', ' ']) { break; }
                }
                prefix.push(part.as_os_str());
            }
            crate::finding::within(&scope, &prefix) || crate::finding::within(&prefix, &scope)
        }) {
            // a clean-up that works on a whole drive (Disk Clean-up for Windows.old) is held
            // back by a Keep anywhere on it: say so, the Keep alone doesn't explain it
            let whole = if scope.parent().is_none() { format!(" This clean-up works on the whole drive {}, so anything kept on it holds it back.", scope.display()) } else { String::new() };
            return Err(format!("the clean-up could reach a kept path. {}{whole}", crate::memory::keep_reason(kept)));
        }
        if crate::exclusions::intersects(&scope, &self.skipped) {
            return Err("the clean-up could reach a folder in Settings > Scanning > Folders to skip".into());
        }
        Ok(())
    }

    fn check_cache(&self, root: &Path) -> Result<(), String> {
        self.check(root)?;
        let (held, _) = hold_place(root).map_err(|e| format!("Sprawl couldn't verify the clean-up folder ({e})"))?;
        self.check(&held.path)
    }
}

fn tool_path(path: &Path) -> PathBuf {
    let s = path.to_string_lossy().replace('/', "\\");
    // Normalize verbatim local paths without stripping the drive root's separator.
    PathBuf::from(s.strip_prefix(r"\\?\").filter(|p| p.as_bytes().get(1..3) == Some(b":\\")).unwrap_or(&s))
}

fn run_package(
    path: &Path, binding: PackageTool, stop: &AtomicBool, out: &mut Outcome,
    mut policy: impl FnMut() -> Result<ToolProtection, String>,
    mut invoke: impl FnMut(&str, &AtomicBool, &mut Outcome, &[(&str, &std::ffi::OsStr)], ToolPins) -> Option<String>,
) -> Result<(), String> {
    if stop.load(Ordering::Relaxed) { return Ok(()); }
    // Before even asking the tool: npm writes its logs as it starts, including in the probe.
    let before = std::sync::Arc::new(hold_before(path, &binding, &policy()?)?);
    let root = &before[0].0.path;
    let vars = binding.env(root);
    let env: Vec<_> = vars.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
    let mut asked = Outcome::default();
    let pins = ToolPins::hold(before.clone());
    let answer = invoke(binding.probe, stop, &mut asked, &env, pins.clone());
    out.tool_unconfirmed |= asked.tool_unconfirmed;
    out.timed_out |= asked.timed_out;
    out.stopped |= asked.stopped || stop.load(Ordering::Relaxed);
    if let Some(why) = asked.problems.first() { return Err(format!("Sprawl couldn't check where the program keeps its cache ({why})")); }
    if out.stopped { return Ok(()); }
    let answer = answer.ok_or("Sprawl couldn't read the program's full answer about where it keeps its cache")?;
    let held = scope_matches(root, &binding, &answer.lines().map(str::to_string).collect::<Vec<_>>())?;
    // Read both protections again at the launch boundary; a probe can take a while.
    let current = policy()?;
    current.check(path)?;
    for (dir, _) in before.iter().chain(&held) { current.check(&dir.path)?; }
    if !stop.load(Ordering::Relaxed) { invoke(binding.run, stop, out, &env, pins.also(held)); }
    Ok(())
}

/// A package manager's clean-up command, with how to ask it where its cache is. Both commands
/// are bound to the reviewed folder: by a flag naming `$env:SPRAWL_TOOL_DIR` (set to it), or
/// by the variable in `var`, which the tool reads before its settings files.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PackageTool {
    /// The command that prints where the cache is.
    probe: &'static str,
    /// The command that clears it (NuGet: only the package folder, never `all`).
    run: &'static str,
    /// How the probe's answer reads and how it must relate to the reviewed folder.
    answer: Answer,
    /// The variable that sets the tool's cache, when it has no flag for it.
    var: Option<&'static str>,
    /// Settings both commands run with besides (Go: its saved settings and flags off).
    fixed: &'static [(&'static str, &'static str)],
    /// A folder in the reviewed one the tool writes to on every start (npm's `_logs`): made
    /// as a plain folder when it isn't there, and held with it through both commands.
    writes: Option<&'static str>,
}

impl PackageTool {
    /// The environment both commands run with: the reviewed folder, by name.
    fn env(&self, reviewed: &Path) -> Vec<(&'static str, PathBuf)> {
        let mut env = vec![("SPRAWL_TOOL_DIR", reviewed.to_path_buf())];
        if let Some(var) = self.var { env.push((var, reviewed.to_path_buf())); }
        env.extend(self.fixed.iter().map(|&(k, v)| (k, PathBuf::from(v))));
        env
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Answer {
    /// One line, the reviewed folder itself.
    Same,
    /// One line `label: path`, the reviewed folder itself.
    Labelled(&'static str),
}

/// The package-manager commands of the built-in rules, bound to the reviewed folder; Err for
/// one that can't be (it is held). Other commands are not package caches.
fn package_tool(command: &str) -> Option<Result<PackageTool, &'static str>> {
    let t = |probe, run, answer, var, fixed| Some(Ok(PackageTool { probe, run, answer, var, fixed, writes: None }));
    match command.trim() {
        // npm also rotates its logs wherever `logs-dir` says, on every start: they go in the
        // reviewed folder (where npm keeps them by default), for both commands
        "npm cache clean --force" => Some(Ok(PackageTool {
            probe: r#"npm config get cache --cache "$env:SPRAWL_TOOL_DIR" --logs-dir "$env:SPRAWL_TOOL_DIR\_logs""#,
            run: r#"npm cache clean --force --cache "$env:SPRAWL_TOOL_DIR" --logs-dir "$env:SPRAWL_TOOL_DIR\_logs""#,
            answer: Answer::Same, var: None, fixed: &[], writes: Some("_logs"),
        })),
        "pip cache purge" => t(r#"pip cache dir --cache-dir "$env:SPRAWL_TOOL_DIR""#, r#"pip cache purge --cache-dir "$env:SPRAWL_TOOL_DIR""#, Answer::Same, None, &[]),
        // `all` also clears the HTTP cache, temp and plugin caches, wherever they are set up
        "dotnet nuget locals all --clear" | "dotnet nuget locals global-packages --clear" =>
            t("dotnet nuget locals global-packages --list", "dotnet nuget locals global-packages --clear", Answer::Labelled("global-packages:"), Some("NUGET_PACKAGES"), &[]),
        // pnpm's prune also removes metadata and old `dlx` folders in its separate cache folder,
        // which `--store-dir` doesn't move: it can't be limited to the store reviewed
        "pnpm store prune" => Some(Err("pnpm's clean-up also removes things outside the store reviewed (in its cache folder). Run pnpm store prune yourself.")),
        // Yarn 1 says where its versioned cache is, but clears the folder above it, and makes
        // folders while it is asked: what it clears isn't what it names
        "yarn cache clean" => Some(Err("Yarn's clean-up clears more than the cache folder it names. Run yarn cache clean yourself.")),
        // GOFLAGS (from the environment, or saved in Go's settings file) can add other things to
        // clean: both commands run with Go's saved settings off (GOENV=off) and no flags, and no
        // other Go version fetched (GOTOOLCHAIN=local)
        "go clean -cache" => t("go env GOCACHE", "go clean -cache", Answer::Same, Some("GOCACHE"), &[("GOENV", "off"), ("GOFLAGS", ""), ("GOTOOLCHAIN", "local")]),
        // conda adds CONDA_PKGS_DIRS to the package folders its settings name, and clears them
        // all: it can't be limited to the folder reviewed
        "conda clean --all -y" => Some(Err("conda's clean-up can't be limited to the folder reviewed (it clears every package folder its settings name). Run conda clean yourself.")),
        _ => None,
    }
}

/// The reviewed cache folder (or the tool's own folder inside it), held while the tool runs:
/// every folder on the way, and the place itself without delete sharing, so neither can be
/// renamed or swapped for a link meanwhile.
type Held = (sprawl_core::local::Directory, std::fs::File);

fn hold_place(place: &Path) -> std::io::Result<Held> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let chain = sprawl_core::local::directory(place)?;
    // FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES; share read and write, not delete; the
    // folder itself, never a link's target
    let file = std::fs::OpenOptions::new().access_mode(0x1 | 0x80).share_mode(1 | 2)
        .custom_flags(0x0200_0000 | 0x0020_0000).open(&chain.path)?;
    let m = file.metadata()?;
    if !m.is_dir() || m.file_attributes() & REPARSE != 0 { return Err(std::io::Error::other("not a plain folder")); }
    if !same_path(&sprawl_core::local::final_path(&file)?, &chain.path) { return Err(std::io::Error::other("resolved elsewhere")); }
    Ok((chain, file))
}

/// The reviewed folder, and the folder in it the tool writes to while it is asked (made when
/// it isn't there: a plain folder Sprawl made can't lead elsewhere), each held as itself.
fn hold_before(path: &Path, tool: &PackageTool, policy: &ToolProtection) -> Result<Vec<Held>, String> {
    policy.check(path)?;
    let mut held = vec![hold_place(path).map_err(|e| format!("the folder reviewed couldn't be held ({e})"))?];
    policy.check(&held[0].0.path)?;
    if let Some(name) = tool.writes {
        let inner = held[0].0.path.join(name);
        match std::fs::create_dir(&inner) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{} couldn't be made ({e})", inner.display())),
        }
        held.push(hold_place(&inner).map_err(|e| format!("{} is not a plain folder in it ({e})", inner.display()))?);
    }
    Ok(held)
}

/// Whether the place the tool says it would clear (its whole answer) is the reviewed folder
/// `path`, local, and not a link. Return that place held (see [`hold_place`]);
/// the caller checks the current Keep and skip policy on the held path.
fn scope_matches(path: &Path, tool: &PackageTool, output: &[String]) -> Result<Vec<Held>, String> {
    let lines: Vec<&str> = output.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    let unknown = || "where it keeps its cache couldn't be told from its answer".to_string();
    let places: Vec<PathBuf> = match tool.answer {
        Answer::Same => match lines.as_slice() {
            [one] => vec![PathBuf::from(one.trim_matches('"'))],
            _ => return Err(unknown()),
        },
        Answer::Labelled(label) => match lines.as_slice() {
            [one] => vec![PathBuf::from(one.strip_prefix(label).ok_or_else(unknown)?.trim())],
            _ => return Err(unknown()),
        },
    };
    let reviewed = lower(path);
    let mut held = Vec::new();
    for place in &places {
        if !place.is_absolute() { return Err(unknown()); }
        if let Err(e) = sprawl_core::local::lexical(place) { return Err(format!("its cache is at {} ({e})", place.display())); }
        let here = lower(place);
        if here != reviewed { return Err(format!("it keeps its cache at {}, not in the folder reviewed", place.display())); }
        // the place itself: every folder down to it opened as itself (no link, no share), held
        match hold_place(place) {
            Ok(h) => held.push(h),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("its cache at {} couldn't be checked ({e})", place.display())),
        }
    }
    if held.is_empty() { Err("its cache folder isn't there any more".into()) } else { Ok(held) }
}

/// The paths written in a tool command as PowerShell single-quoted strings (`''` is a quote),
/// a trailing `\*` taken off: anything spelled like a drive path (`X:\`) or a network or
/// device path (`\\`). Other quoted text (a message) is not a path.
fn quoted_paths(command: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\'' { continue; }
        let mut s = String::new();
        loop {
            match chars.next() {
                Some('\'') if chars.peek() == Some(&'\'') => { chars.next(); s.push('\''); }
                Some('\'') | None => break,
                Some(c) => s.push(c),
            }
        }
        let b = s.as_bytes();
        let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
        if drive || s.starts_with(r"\\") || s.starts_with("//") {
            out.push(PathBuf::from(s.strip_suffix(r"\*").unwrap_or(&s)));
        }
    }
    out
}

/// [`would_free_to`] for a delete for good.
pub fn would_free(path: &Path, action: &Action, spare: &Spare) -> Option<u64> {
    would_free_to(path, action, spare, false)
}

/// What [`run`] would free on `path` now, by the same tests and without deleting anything: the
/// files a pattern names, or the children a keep-days clear would take, counted as the run
/// counts them where they go (`to_bin`: the Recycle Bin; see [`Preview::bytes`]). Links are not
/// followed; never-list names, kept paths and anything new since the scan count nothing. For
/// Remove and a plain Clear the scan's size is the answer (None).
pub fn would_free_to(path: &Path, action: &Action, spare: &Spare, to_bin: bool) -> Option<u64> {
    match action {
        Action::Clear { days } if *days > 0 => {}
        Action::Match { .. } => {}
        _ => return None,
    }
    preview_to(path, action, spare, 0, to_bin).map(|p| p.bytes)
}

/// What a clean-up of `path` would remove now, by the run's own tests, without removing
/// anything: the bytes, the files, and the `keep` biggest of them. None for a tool's command
/// (the tool decides) or when `path` can't be read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    /// What the run would credit, as its [`Outcome`] does: deleted for good, the bytes freed
    /// ([`Outcome::freed`]: a link frees nothing, nor a file with a name left elsewhere); to the
    /// Recycle Bin, the bytes sent there ([`Outcome::recycled`]).
    pub bytes: u64,
    /// The files that would go: deleted for good, a file link among them ([`Outcome::files`]);
    /// to the Recycle Bin, where a link stays, [`Outcome::recycled_files`].
    pub files: u64,
    /// Their lengths, every name counted: more than `bytes` where a file keeps its data under
    /// another name, or a privacy part's database is edited and not removed (`bytes` 0).
    pub logical: u64,
    /// (file, its length), the biggest first.
    pub biggest: Vec<(PathBuf, u64)>,
    /// Rows a privacy part would take out of its database now (0 for every other action).
    pub rows: u64,
    /// Why nothing would go, when it can be said plainly (a privacy edit held because the
    /// browser left a log beside its database, [`crate::privacy::edit::UNCLEAN`]); None
    /// otherwise.
    pub held: Option<String>,
    /// A privacy edit's side files beside its database now, with their lengths (empty ones, and
    /// Firefox's index): named with it, since they are copied with it and SQLite may remove
    /// them ([`crate::privacy::edit::side_files`]). Empty for every other action.
    pub sides: Vec<(PathBuf, u64)>,
}

/// [`preview_to`] for a delete for good.
pub fn preview(path: &Path, action: &Action, spare: &Spare, keep: usize) -> Option<Preview> {
    preview_to(path, action, spare, keep, false)
}

/// [`Preview`] of `action` on `path`, sent to the Recycle Bin when `to_bin`, else deleted for
/// good. Each file is counted by the walker's own accounting ([`file_goes`]), and a file with
/// several names is credited, as the walker credits it, once its last name here goes (the
/// walker reads the count of names again as it opens each).
pub fn preview_to(path: &Path, action: &Action, spare: &Spare, keep: usize, to_bin: bool) -> Option<Preview> {
    preview_until(path, action, spare, keep, to_bin, &|| false)
}

/// [`preview_to`], given up (None: nothing counted) once `stop` says so: it is asked before
/// each folder is listed, so a count no one waits for any more ends between folders.
pub fn preview_until(path: &Path, action: &Action, spare: &Spare, keep: usize, to_bin: bool, stop: &dyn Fn() -> bool) -> Option<Preview> {
    if matches!(action, Action::Tool { .. } | Action::Link { .. } | Action::Reg { .. }) {
        return None;
    }
    // placeholders seen as they are, as the run sees them; where the run would leave
    // everything, nothing is counted
    let Ok(_shown) = win::expose_placeholders() else { return Some(Preview::default()) };
    // a privacy part's set: every file listed (there are a few), whatever `keep` says
    if let Action::Set { part, files } = action {
        let (Some(p), Some(places)) = (crate::privacy::part(part), crate::privacy::Places::current()) else { return Some(Preview::default()) };
        if !same_path(path, files.first().map_or(Path::new(""), |f| f.as_path())) {
            return Some(Preview::default());
        }
        return Some(set_preview(p, files, spare, &places));
    }
    // a privacy part that edits one database: the file, and the rows it would take out now
    if let Action::Edit { part, file, rows } = action {
        let (Some(p), Some(places)) = (crate::privacy::part(part), crate::privacy::Places::current()) else { return Some(Preview::default()) };
        if !same_path(path, file) {
            return Some(Preview::default());
        }
        return Some(edit_preview(p, file, *rows, spare, &places));
    }
    let cut = match action {
        Action::Clear { days } if *days > 0 => Some(SystemTime::now().checked_sub(Duration::from_secs(*days as u64 * 86_400)).unwrap_or(SystemTime::UNIX_EPOCH)),
        Action::Tool { .. } | Action::Link { .. } | Action::Reg { .. } => return None,
        _ => None,
    };
    let pattern = match action {
        Action::Match { pattern } => Some(pattern.as_str()),
        _ => None,
    };
    // what is new is decided by the run's own test (its times, its id, the folder it is in,
    // the plan's other items beside it: [`plan_crowded`]), each item read through a handle
    // that only reads its attributes (Astra 1.0.2 round 4)
    let new = |k: &Path, i: &win::Info| spare.is_new_in(k, i, Some(&|| spare.plan_crowded(k) || spare.folder_changed_now(k)));
    // ...and, for Clear, what is newer than the age limit by the run's own check, as it meets
    // each item ([`new_by_cut`]; no name was taken yet, so a fresh context)
    let (cut_ft, ctx) = (cut.map(filetime), RunCtx::default());
    let mut out = Preview::default();
    // the biggest so far, smallest on top
    let mut heap: std::collections::BinaryHeap<std::cmp::Reverse<(u64, PathBuf)>> = std::collections::BinaryHeap::new();
    // a file with several names, deleted for good: how many of them were met so far
    let mut names_met: std::collections::HashMap<(u64, u64), u32> = std::collections::HashMap::new();
    let mut take = |k: PathBuf, m: &win::Info, out: &mut Preview| {
        // what stays by its kind where it goes (a link, to the bin) isn't counted
        let Ok(mut bytes) = file_goes(m, to_bin) else { return };
        let link = m.attrs & REPARSE != 0 && m.tag & NAME_SURROGATE != 0;
        if !to_bin && !link && m.links > 1 && m.id_exact {
            if let Some(v) = m.volume {
                let met = names_met.entry((v, m.id)).or_insert(0);
                *met += 1;
                // its last name: the walker opens it with one name left, and frees its data
                if *met == m.links {
                    bytes = m.size;
                }
            }
        }
        out.bytes += bytes;
        out.logical += m.size;
        out.files += 1;
        if keep > 0 {
            heap.push(std::cmp::Reverse((m.size, k)));
            if heap.len() > keep {
                heap.pop();
            }
        }
    };
    // the path as the run spells it; a spelling the run refuses counts nothing
    let Ok(lexical) = sprawl_core::local::lexical(path) else { return Some(out) };
    let path = lexical.as_path();
    // what the run refuses before it opens the item counts nothing, checked first as the run
    // checks it ([`tree`]): a whole drive, a folder above that is a link, a reparse point,
    // cloud or offline, or leads elsewhere, an odd name, a kept path. Only then is the item
    // opened: one that can't be is unknown. The folders above stay held, as the run holds
    // them, until Preview is done: none can be renamed or swapped meanwhile.
    let Some(parent) = path.parent() else { return Some(out) };
    let Ok(_parent) = sprawl_core::local::directory(parent) else { return Some(out) };
    if odd_name(path) || spare.keeps(path) {
        return Some(out);
    }
    #[cfg(test)]
    BEFORE_OPEN.with(|h| if let Some(f) = h.borrow_mut().as_mut() { f(path) });
    let (h, top) = win::open_attrs(path).ok()?;
    // ...and once it is open, a path that no longer leads where it says
    let refused = !win::final_path(&h).is_some_and(|real| same_path(&real, path));
    drop(h);
    if refused || never().path_hit(path).is_some() || new(path, &top) {
        return Some(out);
    }
    let plain_dir = |i: &win::Info| i.attrs & DIRECTORY != 0 && i.attrs & REPARSE == 0;
    if !plain_dir(&top) {
        // a file or a link: only Remove takes it (a folder link counts nothing, and any other
        // folder with a reparse point, which the run leaves, nothing either)
        if matches!(action, Action::Remove) && top.attrs & DIRECTORY == 0 {
            take(path.to_path_buf(), &top, &mut out);
        }
        drop(take);
        out.biggest = heap.into_sorted_vec().into_iter().map(|std::cmp::Reverse((b, p))| (p, b)).collect();
        return Some(out);
    }
    // a cloud or offline folder is left, unlisted, as the run leaves it
    if top.attrs & crate::dupes::NOT_LOCAL != 0 {
        return Some(out);
    }
    // each item with its folder's crowd, as the run counts it ([`crowd`]): the root's leaves
    // out what Clear's first pick finds recent
    if stop() {
        return None;
    }
    let kids = list(path).ok()?.0;
    let mut root_crowd = crowd(&kids, spare, pattern);
    let kids: Vec<PathBuf> = match cut {
        Some(cut) => kids
            .into_iter()
            .filter(|k| match age(k, cut) {
                Age::Old => true,
                Age::Recent => {
                    root_crowd -= usize::from(in_crowd(k, spare, pattern));
                    false
                }
                _ => false,
            })
            .collect(),
        None => kids,
    };
    let mut stack: Vec<(PathBuf, usize)> = kids.into_iter().map(|k| (k, root_crowd)).collect();
    while let Some((k, crowd_here)) = stack.pop() {
        let name = k.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if odd_name(&k) || never().path_hit(&k).is_some() || spare.keeps(&k) {
            continue;
        }
        let Ok((_, m)) = win::open_attrs(&k) else { continue };
        // new by the run's own test, its folder's crowd counted as the run counts it
        let crowded = !ctx.mask && crowd_here > usize::from(in_crowd(&k, spare, pattern));
        if spare.is_new_in(&k, &m, Some(&|| crowded || spare.folder_changed_now(&k))) || cut_ft.is_some_and(|cut| new_by_cut(&m, cut, &ctx)) {
            continue;
        }
        if plain_dir(&m) {
            if m.attrs & crate::dupes::NOT_LOCAL == 0 {
                if stop() {
                    return None;
                }
                let l = list(&k).map(|l| l.0).unwrap_or_default();
                let n = crowd(&l, spare, pattern);
                stack.extend(l.into_iter().map(|c| (c, n)));
            }
        // a folder with a reparse point counts nothing: the run removes a link as itself, frees
        // nothing by it, and leaves every other one, and a link that is cloud or offline
        } else if m.attrs & DIRECTORY == 0 && pattern.is_none_or(|p| like(&name, p)) {
            take(k, &m, &mut out);
        }
    }
    drop(take);
    out.biggest = heap.into_sorted_vec().into_iter().map(|std::cmp::Reverse((b, p))| (p, b)).collect();
    Some(out)
}

/// A privacy part's files on disk now: those listed (each must be one of the part's own files,
/// in one profile, the part's first file among them, none twice) and every side file of theirs
/// (`-journal`, `-wal`, `-shm`) there is now, whether or not the scan saw it.
pub(crate) fn set_members(part: &crate::privacy::PrivacyPart, files: &[PathBuf], places: &crate::privacy::Places) -> Result<Vec<PathBuf>, String> {
    set_members_with_exclusions(part, files, places, &crate::exclusions::configured())
}

fn set_members_with_exclusions(part: &crate::privacy::PrivacyPart, files: &[PathBuf], places: &crate::privacy::Places, excluded: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    if files.is_empty() {
        return Err("no files named".into());
    }
    let mut profile: Option<PathBuf> = None;
    let mut main = false;
    let mut out: Vec<PathBuf> = Vec::new();
    for f in files {
        let m = crate::privacy::member(part, f, places).ok_or_else(|| format!("{} is not one of this part's files", f.display()))?;
        if m.side.is_some() {
            return Err(format!("{}: a side file goes with its database, not on its own", f.display()));
        }
        match &profile {
            Some(p) if !same_path(p, &m.profile) => return Err("the files are in different profiles".into()),
            _ => profile = Some(m.profile.clone()),
        }
        main |= m.file == 0;
        if out.iter().any(|o| same_path(o, f)) {
            return Err(format!("{} is named twice", f.display()));
        }
        out.push(f.clone());
    }
    if !main {
        return Err(format!("{} isn't among the files", part.files[0]));
    }
    for f in files {
        for sfx in crate::privacy::SIDE_FILES {
            let side = PathBuf::from(format!("{}{sfx}", f.display()));
            match std::fs::symlink_metadata(&side) {
                Ok(_) => out.push(side),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                // can't tell whether it is there: the set can't be known to be complete
                Err(e) => return Err(format!("{}: {e}", side.display())),
            }
        }
    }
    if let Some(p) = out.iter().find(|p| crate::exclusions::intersects(p, excluded)) {
        return Err(format!("{} is excluded in Settings > Scanning; nothing in this privacy set can be removed", p.display()));
    }
    Ok(out)
}

/// Why a set's files now (`members`) are not the ones `then` names (`shown`: its review, or
/// the set as first read), or None when they are exactly those, in any order.
fn members_differ(members: &[PathBuf], shown: &[PathBuf], then: &str) -> Option<String> {
    if let Some(extra) = members.iter().find(|m| !shown.iter().any(|s| same_path(m, s))) {
        return Some(format!("{} is there now and wasn't in {then}", extra.display()));
    }
    if let Some(gone) = shown.iter().find(|s| !members.iter().any(|m| same_path(m, s))) {
        return Some(format!("{} was in {then} and isn't there now", gone.display()));
    }
    None
}

/// A file the part declares (any of [`crate::privacy::PrivacyPart::files`], Chrome's optional
/// `Shortcuts`, `Visited Links` and `Top Sites` included, or a side file of one) that is in
/// the set's profile now and isn't among `members`: the set the scan or the review read is not
/// the whole set any more, and it is held. `members` never grows by it: what goes stays what
/// was read. Err when Windows can't say whether one is there.
fn unlisted_member(part: &crate::privacy::PrivacyPart, members: &[PathBuf], places: &crate::privacy::Places) -> Result<Option<PathBuf>, String> {
    let Some(first) = members.first() else { return Ok(None) };
    let Some(m) = crate::privacy::member(part, first, places) else { return Err(format!("{} is not one of this part's files", first.display())) };
    let there = |p: &Path| match std::fs::symlink_metadata(p) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        // can't tell whether it is there: the set can't be known to be complete
        Err(e) => Err(format!("{}: {e}", p.display())),
    };
    // every declared file and every side file of each, looked for on its own: an orphan
    // `Shortcuts-wal` with no `Shortcuts` beside it holds the set too
    for rel in part.files {
        let file = m.profile.join(rel);
        let mut each = vec![file.clone()];
        each.extend(crate::privacy::SIDE_FILES.iter().map(|sfx| PathBuf::from(format!("{}{sfx}", file.display()))));
        for p in each {
            if !members.iter().any(|x| same_path(x, &p)) && there(&p)? {
                return Ok(Some(p));
            }
        }
    }
    Ok(None)
}

/// What [`set`] would delete now, by its tests other than "is the browser open" and "can each
/// file be opened alone": all the files of the set, or nothing.
pub(crate) fn set_preview(part: &crate::privacy::PrivacyPart, files: &[PathBuf], spare: &Spare, places: &crate::privacy::Places) -> Preview {
    use std::os::windows::fs::MetadataExt;
    let Ok(members) = set_members(part, files, places) else { return Preview::default() };
    // a declared file there now that the set doesn't name: held, so not offered
    if !matches!(unlisted_member(part, &members, places), Ok(None)) {
        return Preview::default();
    }
    let since = spare.since.map(filetime);
    let mut all = Vec::new();
    for m in &members {
        let Ok(md) = std::fs::symlink_metadata(m) else { return Preview::default() };
        let new = since.is_some_and(|s| md.creation_time() as i64 > s || md.last_write_time() as i64 > s);
        if md.is_dir() || attrs(&md) & (REPARSE | crate::dupes::NOT_LOCAL) != 0 || spare.keeps(m) || new || has_link_above(m, places) {
            return Preview::default();
        }
        // and new by the run's own test: its id, its folder, the plan's other items beside it
        if win::open_attrs(m).map_or(true, |(_, i)| spare.is_new_part(m, &i, &members)) {
            return Preview::default();
        }
        all.push((m.clone(), md.len()));
    }
    all.sort_by(|a, b| b.1.cmp(&a.1));
    let bytes = all.iter().map(|x| x.1).sum();
    Preview { bytes, files: all.len() as u64, logical: bytes, biggest: all, rows: 0, held: None, sides: Vec::new() }
}

/// What an edit of `part`'s one database would take out now, by the run's own tests other than
/// "is the browser open" and the programs using the files: the database, and how many rows
/// (never bytes: a privacy part isn't counted as space). The rows are `ceiling`, the most the
/// review showed and the edit takes out ([`crate::finding::Action::Edit`]'s `rows`), when there
/// is something to take out now and no more than that; none otherwise.
pub(crate) fn edit_preview(part: &crate::privacy::PrivacyPart, file: &Path, ceiling: u64, spare: &Spare, places: &crate::privacy::Places) -> Preview {
    use std::os::windows::fs::MetadataExt;
    let Some(kind) = part.edit else { return Preview::default() };
    let Some(m) = crate::privacy::member(part, file, places) else { return Preview::default() };
    if m.side.is_some() || m.file != 0 {
        return Preview::default();
    }
    let Ok(md) = std::fs::symlink_metadata(file) else { return Preview::default() };
    let since = spare.since.map(filetime);
    let new = since.is_some_and(|s| md.creation_time() as i64 > s || md.last_write_time() as i64 > s);
    if md.is_dir() || attrs(&md) & (REPARSE | crate::dupes::NOT_LOCAL) != 0 || spare.keeps(file) || new || has_link_above(file, places) {
        return Preview::default();
    }
    // a kept side-file name, there or not, holds the edit
    if crate::privacy::edit::kept_side(file, spare).is_some() {
        return Preview::default();
    }
    // and by the edit's own checks ([`hold_plain`]: a second name, where it leads, new), its
    // side files with it: one the edit would refuse shows no rows
    let own = edit_files(file);
    let refused = |f: &Path| sprawl_core::local::lexical(f).is_err() || win::open_attrs(f).map_or(true, |(h, i)| plain_refusal(f, &h, &i, spare, &own).is_err());
    if own.iter().any(|f| refused(f)) {
        return Preview::default();
    }
    // a log the browser left holds rows no count can see: held, with why, and no figure (the
    // scan's isn't carried over)
    if crate::privacy::edit::unclean(file) {
        return Preview { held: Some(crate::privacy::edit::UNCLEAN.to_string()), ..Preview::default() };
    }
    // the rows shown are the ceiling the edit enforces (the review's, `ceiling`); more there now
    // than that, and the edit would roll back: none would go
    let now = crate::privacy::edit_rows(kind, file).unwrap_or(0);
    if now == 0 || now > ceiling {
        return Preview::default();
    }
    Preview { bytes: 0, files: 1, logical: md.len(), biggest: vec![(file.to_path_buf(), md.len())], rows: ceiling, held: None, sides: crate::privacy::edit::side_files(file) }
}

/// An edited database and the side files it has now: what an edit holds ([`hold_plain`]).
fn edit_files(db: &Path) -> Vec<PathBuf> {
    let sides = crate::privacy::SIDE_FILES.iter().map(|sfx| {
        let mut s = db.as_os_str().to_os_string();
        s.push(sfx);
        PathBuf::from(s)
    });
    std::iter::once(db.to_path_buf()).chain(sides.filter(|s| std::fs::symlink_metadata(s).is_ok())).collect()
}

/// A folder between this account's AppData and `p` is a junction or link (or `p` isn't below
/// AppData at all).
pub(crate) fn has_link_above(p: &Path, places: &crate::privacy::Places) -> bool {
    let roots = [lower(&places.local), lower(&places.roaming)];
    let mut cur = p.parent();
    while let Some(d) = cur {
        if roots.iter().any(|r| *r == lower(d)) {
            return false;
        }
        match std::fs::symlink_metadata(d) {
            Ok(m) if attrs(&m) & REPARSE == 0 => {}
            _ => return true,
        }
        cur = d.parent();
    }
    true
}

/// A database file held open for an edit: read through its handle, one name only, not changed
/// since the scan, and no one able to rename, replace or remove it while it is held. Dropped,
/// it is let go.
pub(crate) struct HeldFile {
    handle: win::Handle,
    size: u64,
}

impl HeldFile {
    /// The opened file as something to read from; it is not this reader's to close.
    fn reader(&self) -> std::mem::ManuallyDrop<std::fs::File> {
        std::mem::ManuallyDrop::new(win::as_file(&self.handle))
    }

    /// Copy the file through its handle into `out` (from its start).
    pub(crate) fn copy_to(&self, out: &mut std::fs::File) -> std::io::Result<u64> {
        let mut r = self.reader();
        std::io::copy(&mut *r, out)
    }

    /// Whether `other` holds exactly the same bytes as the held file, compared in blocks after
    /// both are rewound: the copy is checked before anything is edited.
    pub(crate) fn equals(&self, other: &mut std::fs::File) -> std::io::Result<bool> {
        if other.metadata()?.len() != self.size {
            return Ok(false);
        }
        let r = self.reader();
        let mut src: &std::fs::File = &r;
        src.seek(std::io::SeekFrom::Start(0))?;
        other.seek(std::io::SeekFrom::Start(0))?;
        let mut a = [0u8; 1 << 16];
        let mut b = [0u8; 1 << 16];
        loop {
            let na = fill(&mut src, &mut a)?;
            let nb = fill(other, &mut b)?;
            if na != nb || a[..na] != b[..nb] {
                return Ok(false);
            }
            if na == 0 {
                return Ok(true);
            }
        }
    }
}

/// Read into `buf` until it is full or the file ends; the count (0 at the end).
fn fill<R: std::io::Read + ?Sized>(r: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// The plain local file at `p`, opened as itself and held: a link, a cloud file, a file with
/// another name (a hard link) or one changed since the scan is refused, and while it is held
/// nobody can rename, replace or remove it (nor a folder above it). Used before a database is
/// copied and edited, and for its side files while they are copied.
///
/// `own`: the edit's files, the database and its side files ([`Spare::is_new_part`]).
pub(crate) fn hold_plain(p: &Path, spare: &Spare, own: &[PathBuf]) -> Result<HeldFile, String> {
    if let Err(e) = sprawl_core::local::lexical(p) {
        return Err(format!("{e}"));
    }
    let (handle, info) = win::open_held(p).map_err(|e| format!("couldn't be opened as itself ({e})"))?;
    plain_refusal(p, &handle, &info, spare, own)?;
    Ok(HeldFile { handle, size: info.size })
}

/// Why the file at `p`, opened as `handle` with `info`, isn't one an edit takes
/// ([`hold_plain`]): on the Keep list, not a plain local file, a second name, not where its
/// path says, or changed since the scan. The edit and its preview go by the same checks, for
/// the database and each of its side files alike.
fn plain_refusal(p: &Path, handle: &win::Handle, info: &win::Info, spare: &Spare, own: &[PathBuf]) -> Result<(), String> {
    if let Some(keep) = spare.kept_path(p) {
        return Err(crate::memory::keep_reason(keep));
    }
    if info.attrs & (DIRECTORY | REPARSE) != 0 || info.attrs & crate::dupes::NOT_LOCAL != 0 {
        return Err("not a plain local file".into());
    }
    if info.links != 1 {
        return Err("it has another name (a hard link), so Sprawl leaves it alone".into());
    }
    match win::final_path(handle) {
        Some(real) if same_path(&real, p) => {}
        _ => return Err("it doesn't lead where its path says".into()),
    }
    if spare.is_new_part(p, info, own) {
        return Err("it changed since the scan; scan again".into());
    }
    Ok(())
}

/// Delete a privacy part's set: every file listed and their side files, all or none.
///
/// In order, and the whole set left as it is at the first "no":
/// 1. the files are the part's own, in one profile of this account ([`set_members`]), each
///    listed one still there, none kept by the user, no link in the folders above them;
/// 2. the browser is not running (`now`, its process names; no answer counts as running);
/// 3. no program has any of the files open (`in_use`, the Restart Manager; no answer counts as
///    in use);
/// 4. every file opens alone (no sharing: fails if anything else has it open, and nothing else
///    can open it while Sprawl holds it), is a plain file, is where its path says (no folder
///    above it swapped for a link) and didn't change since the scan;
/// 5. every file is marked to be deleted when its handle closes; if one can't be, the marks
///    already made are taken back;
/// 6. the handles close, and the files go.
///
/// Steps 2 and 3 are the "just before" check; the app makes the same check when the review opens.
///
/// `reviewed`: the files the review that confirmed the run showed (its side files included),
/// when it is bound to one: a set whose files now are not exactly those (a journal or log
/// written since, one gone) is held whole, before anything else is looked at.
#[allow(clippy::too_many_arguments)]
pub(crate) fn set(
    part: &crate::privacy::PrivacyPart,
    files: &[PathBuf],
    reviewed: Option<&[PathBuf]>,
    spare: &Spare,
    stop: &AtomicBool,
    places: &crate::privacy::Places,
    now: Option<&std::collections::HashSet<String>>,
    in_use: &dyn Fn(&[PathBuf]) -> Option<Vec<String>>,
    o: &mut Outcome,
    progress: &mut dyn FnMut(u64),
) {
    let browser = part.browser();
    let at = files.first().cloned().unwrap_or_default();
    let whole = "nothing in this set was deleted";
    let members = match set_members(part, files, places) {
        Ok(m) => m,
        Err(e) => return o.problem(&at, format!("{e}; {whole}")),
    };
    if let Some(shown) = reviewed {
        if let Some(why) = members_differ(&members, shown, "the review") {
            return o.problem(&at, format!("{why}; {whole}. Review it again"));
        }
    }
    // every file the part declares for this profile, listed again: one there now that the set
    // doesn't name (a `Shortcuts` made since the scan) holds it
    match unlisted_member(part, &members, places) {
        Ok(None) => {}
        Ok(Some(p)) => return o.problem(&p, format!("is there now and isn't among this set's files; {whole}. Scan again")),
        Err(e) => return o.problem(&at, format!("{e}; {whole}")),
    }
    if let Some(gone) = files.iter().find(|f| std::fs::symlink_metadata(f).is_err()) {
        return o.problem(gone, format!("no longer there, so the set changed since the scan; {whole}"));
    }
    if let Some((m, keep)) = members.iter().find_map(|m| spare.kept_path(m).map(|k| (m, k))) {
        o.kept_chosen += 1;
        return o.problem(m, format!("{}. {whole}", crate::memory::keep_reason(keep)));
    }
    if let Some(m) = members.iter().find(|m| has_link_above(m, places)) {
        return o.problem(m, format!("a folder above it is a junction or link; {whole}"));
    }
    let exes: Vec<String> = browser.running.iter().map(|r| r.to_string()).collect();
    match crate::procs::any_running(&exes, now) {
        Some(false) => {}
        Some(true) => return o.problem(&at, format!("{} is open; {whole}", browser.short)),
        None => return o.problem(&at, format!("Windows couldn't say whether {} is open; {whole}", browser.short)),
    }
    match in_use(&members) {
        Some(names) if names.is_empty() => {}
        Some(names) => return o.problem(&at, format!("in use by {}; {whole}", names.join(", "))),
        None => return o.problem(&at, format!("Windows couldn't say which programs use these files; {whole}")),
    }
    if stop.load(Ordering::Relaxed) {
        o.stopped = true;
        return;
    }
    let mut open: Vec<(PathBuf, win::Handle, win::Info)> = Vec::new();
    for m in &members {
        // every member, side files included, on a local drive (a mapped share is read only)
        if let Err(e) = sprawl_core::local::lexical(m) {
            return o.problem(m, format!("{e}; {whole}"));
        }
        let (h, info) = match win::open_alone(m) {
            Ok(x) => x,
            Err(e) => return o.problem(m, format!("couldn't be opened alone ({e}): in use or locked; {whole}")),
        };
        if info.attrs & (DIRECTORY | REPARSE) != 0 {
            return o.problem(m, format!("not a plain file; {whole}"));
        }
        // online-only, or offline: deleting it deletes it in the cloud too (as [`hold_plain`])
        if info.attrs & crate::dupes::NOT_LOCAL != 0 {
            return o.problem(m, format!("a cloud or offline file; {whole}"));
        }
        match win::final_path(&h) {
            Some(real) if same_path(&real, m) => {}
            _ => return o.problem(m, format!("doesn't lead where its path says; {whole}")),
        }
        if spare.is_new_part(m, &info, &members) {
            o.kept_new += 1;
            return o.problem(m, format!("changed since the scan; scan again; {whole}"));
        }
        open.push((m.clone(), h, info));
    }
    // every member held now: the set read again before anything is marked, so a side file
    // written meanwhile (a journal during the usage check) holds the whole set
    match set_members(part, files, places) {
        Ok(now) => {
            if let Some(why) = members_differ(&now, &members, "the set when it was read") {
                return o.problem(&at, format!("{why}: written while the set was being checked; {whole}"));
            }
        }
        Err(e) => return o.problem(&at, format!("{e}; {whole}")),
    }
    // and every file the part declares for this profile, listed again while all are held: one
    // made meanwhile (Chrome's `Shortcuts` during the usage check) holds the whole set
    match unlisted_member(part, &members, places) {
        Ok(None) => {}
        Ok(Some(p)) => return o.problem(&p, format!("is there now and wasn't in the set when it was read: written while the set was being checked; {whole}")),
        Err(e) => return o.problem(&at, format!("{e}; {whole}")),
    }
    // Side files first, databases last (`open` has the databases first): should a mark ever fail
    // to be taken back, or the run stop between two closes, a database left without its journal
    // is opened fresh by the browser, while a journal or log left beside a new database could
    // be replayed into it.
    open.reverse();
    let mut marked = 0;
    for (m, h, _) in &open {
        if let Err(e) = win::mark_delete(h, true) {
            for (p, h2, _) in &open[..marked] {
                if let Err(e2) = win::mark_delete(h2, false) {
                    o.problem(p, format!("its delete mark couldn't be taken back ({e2})"));
                }
            }
            return o.problem(m, format!("couldn't be marked for deleting ({e}); {whole}"));
        }
        marked += 1;
    }
    let sizes: Vec<(PathBuf, u64, u32)> = open.iter().map(|(p, _, i)| (p.clone(), i.size, i.links)).collect();
    // the handles close, side files first: the files go
    for x in open {
        drop(x);
    }
    for (p, size, links) in sizes {
        match std::fs::symlink_metadata(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                o.files += 1;
                if links <= 1 {
                    o.freed += size;
                }
            }
            _ => o.problem(&p, "still there after its handle closed"),
        }
    }
    progress(o.freed);
}

/// One open folder and what is left to do in it.
struct Frame {
    h: win::Handle,
    path: PathBuf,
    kids: std::vec::IntoIter<PathBuf>,
    /// Delete the folder once it is empty (not the root of Clear and Match, nor any folder of Match).
    remove: bool,
    /// The folder is, or is inside, one taken as new (or not the one scanned): what is in it
    /// isn't counted again.
    in_new: bool,
    /// For a folder to delete whose listing was read whole: the names it gave, each with the
    /// id of the item the walk opened there ([`arrived`]).
    listed: Option<Listed>,
    /// How many of its entries are in its crowd ([`crowd`]).
    crowd: usize,
}

impl Frame {
    /// The walk took `k`, one of this folder's items: it isn't among what the walk left.
    fn took(&mut self, k: &Path) {
        if let Some(Some(o)) = self.listed.as_mut().and_then(|l| l.get_mut(&name_key(k))) {
            o.left = false;
        }
    }
}

/// A folder's listing: its names, lowercased, each with the item opened there (None until it
/// is, or when it never was).
type Listed = std::collections::HashMap<String, Option<Opened>>;

/// The item the walk opened at one of a listed folder's names.
#[derive(Clone, Copy, Debug)]
struct Opened {
    id: u64,
    /// `id` is the item's whole file id (not half of a 128-bit one).
    exact: bool,
    /// The walk left it (it is counted where it was left), rather than took it.
    left: bool,
}

impl Opened {
    fn of(info: &win::Info) -> Opened {
        Opened { id: info.id, exact: info.id_exact, left: true }
    }
}

/// The listing `kids` of a folder to delete (`remove`) when it was read whole (`whole`).
fn listed(kids: &[PathBuf], remove: bool, whole: bool) -> Option<Listed> {
    (remove && whole).then(|| kids.iter().map(|k| (name_key(k), None)).collect())
}

fn name_key(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// How many items are in folder `p` now that its listing (`listed`) didn't hold: made, moved
/// in, or put at the name of an item the walk took (another id), after the folder was listed.
/// The walk never met them, so nothing else counted them; they are why the folder couldn't be
/// deleted (145). What the listing held and the walk left is counted where it was left, at its
/// name or, renamed, at another (its whole file id is one the walk left); an item at a name the
/// walk opened that can't be opened now (a file still being deleted) isn't counted. A listing
/// that can't be read again, or only in part, is said (what wasn't read isn't counted). Stop
/// ends it: nothing more is opened. 0 without a listing.
fn arrived(p: &Path, listed: Option<&Listed>, stop: &AtomicBool, o: &mut Outcome) -> u64 {
    let Some(listed) = listed else { return 0 };
    if stop.load(Ordering::Relaxed) {
        return 0;
    }
    let now = match list(p) {
        Ok((now, 0)) => now,
        Ok((now, n)) => {
            o.problem(p, unreadable(n));
            now
        }
        Err(e) => {
            o.problem(p, format!("not empty, and what is in it now couldn't be read to count it ({e}); left as it is"));
            return 0;
        }
    };
    let left: std::collections::HashSet<u64> = listed.values().flatten().filter(|s| s.left && s.exact).map(|s| s.id).collect();
    // the item at `k` now: its id, and whether it is one the walk left
    let now_at = |k: &PathBuf| win::open_attrs(k).ok().map(|(_, i)| (i.id, i.id_exact && left.contains(&i.id)));
    let mut n = 0;
    for k in &now {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let new = match listed.get(&name_key(k)) {
            None => now_at(k).is_none_or(|(_, was_left)| !was_left),
            Some(Some(s)) => now_at(k).is_some_and(|(id, was_left)| id != s.id && !was_left),
            Some(None) => false,
        };
        n += u64::from(new);
    }
    n
}

#[allow(clippy::too_many_arguments)]
fn tree(path: &Path, action: &Action, spare: &Spare, mut bin: Option<&mut Result<crate::recycle::Bin, String>>, stop: &AtomicBool, ctx: &mut RunCtx, mut check: Option<&mut OpenedCheck<'_>>, o: &mut Outcome, progress: &mut dyn FnMut(u64)) {
    if stop.load(Ordering::Relaxed) {
        o.stopped = true;
        return;
    }
    let path_buf = match sprawl_core::local::lexical(path) { Ok(p) => p, Err(e) => return o.problem(path, e) };
    let path = path_buf.as_path();
    let Some(parent) = path.parent() else { return o.problem(path, "a whole drive cannot be cleaned"); };
    let _parent = match sprawl_core::local::directory(parent) { Ok(p) => p, Err(e) => return o.problem(path, e) };
    if odd_name(path) {
        return o.problem(path, "skipped, its name ends in a dot or space");
    }
    if let Some(keep) = spare.kept_path(path) {
        o.kept(keep);
        return;
    }
    // protected by its name, as the Delete's question judges it (folder `\**` rules included):
    // only the warning's own exceptions go, on either route (to the bin or for good)
    if spare.root_protected(path) {
        o.kept_protected += 1;
        return;
    }
    let ft = spare.since.map(filetime);
    // the folder it is in, met before anything here changes it (see RunCtx)
    let parent_now = || win::open_attrs(parent).ok().map(|(_, i)| i.newest);
    if let (Some(ft), Some(now)) = (ft, parent_now()) {
        ctx.met(parent, now, ft);
    }
    let (h, mut info) = match win::open(path) {
        Ok(x) => x,
        Err(e) => return o.problem(path, e),
    };
    let checked = check.is_some();
    if let Some(check) = check.as_deref_mut() {
        if let Some(why) = win::check_opened(&h, |file| check(path, file, DeleteStep::Root)) {
            return o.problem(path, format!("not deleted, {why}"));
        }
        if stop.load(Ordering::Relaxed) {
            o.stopped = true;
            return;
        }
        // The review may have waited for the window. Read again for the engine's time checks.
        info = match win::info(&h) {
            Ok(info) => info,
            Err(e) => return o.problem(path, e),
        };
    }
    let (mut root_new, mut root_took) = (false, false);
    if spare.replaced(path, &info) {
        if !spare.take_root_replaced.is_some_and(|(id, volume)| id == info.id && volume == info.volume) {
            // as anything new, for a Delete that leaves what is new; one told only about
            // what is inside says why
            if !spare.take_new {
                o.kept_new += 1;
                return;
            }
            return o.problem(path,"left alone: it is not the item that was scanned (another one is at this path now); scan again");
        }
        root_new = true;
    } else if fresh(spare, path, &info, ctx, &|| {
        // its folder changed, or, the scan unable to tell it for sure, another item of the same
        // plan is beside it and may go first ([`plan_crowded`]); a hand-picked Delete tells its
        // own changes apart
        (!ctx.mask && spare.plan_crowded(path)) || ft.is_some_and(|ft| ctx.changed(parent, parent_now().unwrap_or(i64::MAX), ft))
    }) {
        if !spare.take_new {
            o.kept_new += 1;
            return;
        }
        // counted as taken once it, or something in it, is gone
        root_took = true;
        root_new = true;
    }
    // the path must still lead where it did: no folder above it swapped for a link
    match win::final_path(&h) {
        Some(real) if same_path(&real, path) => {}
        Some(real) => return o.problem(path, format!("now leads to {} instead; left alone", real.display())),
        None => return o.problem(path, "its real location couldn't be checked; left alone"),
    }
    let plain_dir = info.attrs & DIRECTORY != 0 && info.attrs & REPARSE == 0;
    let cut = match action {
        Action::Clear { days } if *days > 0 => Some(SystemTime::now().checked_sub(Duration::from_secs(*days as u64 * 86_400)).unwrap_or(SystemTime::UNIX_EPOCH)),
        _ => None,
    };
    let pattern = match action {
        Action::Match { pattern } => Some(pattern.as_str()),
        _ => None,
    };
    if !plain_dir {
        if matches!(action, Action::Remove) {
            match (file_goes(&info, bin.is_some()), bin.as_deref_mut()) {
                // a link can't go to the bin, and is never deleted instead; what is cloud or
                // offline, and a folder with a reparse point that isn't a link, stay either way
                (Err(why), _) => o.problem(path, why),
                // a file to the bin
                (Ok(_), Some(b)) => {
                    ctx.before_ours(parent, parent_now(), ft);
                    let mut before_move = || {
                        if let Some(check) = check.as_deref_mut() {
                            if let Some(why) = win::check_opened(&h, |file| check(path, file, DeleteStep::Change)) {
                                return Err(why);
                            }
                            let current = win::info(&h).map_err(|err| err.to_string())?;
                            if stop.load(Ordering::Relaxed) || current.newest != info.newest || current.size != info.size {
                                return Err("the item changed or the Delete was stopped".into());
                            }
                        }
                        Ok(())
                    };
                    if let Err(why) = recycle_checked(path, &h, info.size, 1, b, o, progress, &mut before_move) {
                        o.problem(path, why);
                    } else {
                        if checked { o.removed.push(path.to_path_buf()); }
                        if root_took { o.took(path, spare); }
                        ctx.took_a_name(&info);
                        ctx.changed_by_us(parent, parent_now());
                    }
                }
                (Ok(_), None) => {
                    ctx.before_ours(parent, parent_now(), ft);
                    if !allow_change(&mut check, path, &h, o) { return; }
                    if checked && !win::info(&h).is_ok_and(|now| now.newest == info.newest && now.size == info.size) {
                        return o.problem(path, "the item changed while Sprawl checked it");
                    }
                    if delete_one(path, &h, &info, o, progress) {
                        if checked { o.removed.push(path.to_path_buf()); }
                        if root_took { o.took(path, spare); }
                        // a delete is done when its handle closes: only then is the folder's time new
                        drop(h);
                        ctx.took_a_name(&info);
                        ctx.changed_by_us(parent, parent_now());
                    }
                }
            }
        } else {
            o.problem(path, "not a plain folder any more");
        }
        return;
    }
    // a cloud or offline folder is not listed: listing it can download it
    if info.attrs & crate::dupes::NOT_LOCAL != 0 {
        return o.problem(path, "left alone: a cloud or offline folder");
    }
    if checked && bin.is_some() {
        // Windows cannot make enumerating a directory and renaming it to the bin atomic.
        // Falling back to files on a refused folder could remove more than the old operation.
        return o.problem(path, "Sprawl can't safely move this folder to the Recycle Bin from a search result. Scan the folder first");
    }
    // to the bin: the whole folder when nothing in it must stay. One move, one record that
    // Explorer can put back; 1.0 recycled every file alone, flushing a record for each and
    // leaving the emptied folders behind.
    if let (Some(b), Action::Remove) = (bin.as_deref_mut(), action) {
        if let Some(w) = whole(path, spare, stop, ctx, root_new, None) {
            if stop.load(Ordering::Relaxed) {
                o.stopped = true;
                return;
            }
            ctx.before_ours(parent, parent_now(), ft);
            match recycle_one(path, &h, w.bytes, w.files, b, o, progress) {
                Ok(()) => {
                    if root_took { o.took(path, spare); }
                    w.count(o);
                    ctx.changed_by_us(parent, parent_now());
                    return;
                }
                Err(Moved::Held(why)) => return o.problem(path, why),
                // it couldn't be moved as one (a file in it is open): one by one below
                Err(Moved::Failed(_)) => {}
            }
        }
    }
    let (kids, root_whole) = match list(path) {
        Ok((k, 0)) => (k, true),
        Ok((k, n)) => {
            o.problem(path, unreadable(n));
            (k, false)
        }
        Err(e) => return o.problem(path, e),
    };
    // the root's crowd: its entries but those Clear's first pick finds recent (neither this run
    // nor an earlier one ever touches those)
    let mut root_crowd = crowd(&kids, spare, pattern);
    // Clear leaves what is new; that is decided for the root's own children only, each one
    // left counted once, by why it stays
    let kids: Vec<PathBuf> = match cut {
        Some(cut) => kids
            .into_iter()
            .filter(|k| match age(k, cut) {
                Age::Old => true,
                Age::Recent => {
                    o.kept_recent += 1;
                    root_crowd -= usize::from(in_crowd(k, spare, pattern));
                    false
                }
                Age::Odd(p) if p == *k => {
                    o.problem(k, "skipped, its name ends in a dot or space");
                    false
                }
                Age::Odd(p) => {
                    o.problem(k, format!("left as it is: {} in it has a name ending in a dot or space", p.display()));
                    false
                }
                Age::Unread(p, why) if p == *k => {
                    o.problem(k, format!("left as it is: its age couldn't be read ({why})"));
                    false
                }
                Age::Unread(p, why) => {
                    o.problem(k, format!("left as it is: {} in it couldn't be read to tell its age ({why})", p.display()));
                    false
                }
                Age::Cloud(p) if p == *k => {
                    o.problem(k, "left alone: a cloud or offline folder");
                    false
                }
                Age::Cloud(p) => {
                    o.problem(k, format!("left as it is: it holds a cloud or offline folder ({}), so its age can't be told", p.display()));
                    false
                }
                Age::Special(p) if p == *k => {
                    o.problem(k, SPECIAL_FOLDER);
                    false
                }
                Age::Special(p) => {
                    o.problem(k, format!("left as it is: it holds a special folder that isn't a link ({}), so its age can't be told", p.display()));
                    false
                }
            })
            .collect(),
        None => kids,
    };
    #[cfg(test)]
    if let Some(f) = AFTER_CUT.with(|h| h.borrow_mut().take()) {
        f();
    }
    // ...and that was decided before what is in them is deleted: each item is checked again
    // below, from its own handle, as it is met
    let cut_ft = cut.map(filetime);
    if let Some(ft) = ft {
        ctx.met(path, info.newest, ft);
    }
    // what goes to the bin goes as files and whole folders: a folder left holding something
    // that must stay is never removed
    let recycling = bin.is_some();
    let now_of = |h: &win::Handle| win::info(h).ok().map(|i| i.newest);
    let remove = matches!(action, Action::Remove) && !recycling;
    let listed_root = listed(&kids, remove, root_whole);
    let mut stack = vec![Frame { h, path: path.to_path_buf(), kids: kids.into_iter(), remove, in_new: root_new, listed: listed_root, crowd: root_crowd }];
    // the folder taken as new whose count waits for something in it, or itself, to go (its
    // place on the stack, its path)
    let mut owed: Option<(usize, PathBuf)> = root_took.then(|| (0, path.to_path_buf()));
    while let Some(top) = stack.last_mut() {
        if stop.load(Ordering::Relaxed) {
            o.stopped = true;
            return;
        }
        let Some(k) = top.kids.next() else {
            let f = stack.pop().unwrap();
            // a folder taken as new that is left now: counted only if it, or something in it, went
            let owed_here = owed.take_if(|(at, _)| *at == stack.len());
            if f.remove {
                if !allow_change(&mut check, &f.path, &f.h, o) { continue; }
                match stack.last() {
                    Some(t) => ctx.before_ours(&t.path, now_of(&t.h), ft),
                    None => ctx.before_ours(parent, parent_now(), ft),
                }
                let gone = win::delete(&f.h);
                // not empty: what the walk left in it is noted already; what arrived after it
                // was listed is counted now, read while the folder is still held
                if matches!(&gone, Err(e) if e.raw_os_error() == Some(145)) {
                    let n = arrived(&f.path, f.listed.as_ref(), stop, o);
                    o.kept_new += n;
                }
                let (fpath, _) = (f.path, drop(f.h));
                if gone.is_ok() {
                    if checked { o.removed.push(fpath.clone()); }
                    if let Some((_, p)) = owed_here {
                        o.took(&p, spare);
                    }
                    settle(&mut owed, o, spare);
                }
                match gone {
                    Ok(()) => match stack.last_mut() {
                        Some(t) => {
                            t.took(&fpath);
                            ctx.changed_by_us(&t.path, now_of(&t.h))
                        }
                        None => ctx.changed_by_us(parent, parent_now()),
                    },
                    Err(e) if e.raw_os_error() == Some(145) => {}
                    Err(e) => o.problem(&fpath, e),
                }
            }
            continue;
        };
        if odd_name(&k) {
            o.problem(&k, "skipped, its name ends in a dot or space");
            continue;
        }
        let name = k.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if spare.protects(&k) {
            o.kept_protected += 1;
            continue;
        }
        if let Some(keep) = spare.kept_path(&k) {
            o.kept(keep);
            continue;
        }
        let (h, mut info) = match win::open(&k) {
            Ok(x) => x,
            Err(e) => {
                o.problem(&k, e);
                continue;
            }
        };
        if checked {
            if !allow_change(&mut check, &k, &h, o) { continue; }
            info = match win::info(&h) {
                Ok(info) => info,
                Err(e) => {
                    o.problem(&k, e);
                    continue;
                }
            };
        }
        if let Some(slot) = top.listed.as_mut().and_then(|l| l.get_mut(&name_key(&k))) {
            *slot = Some(Opened::of(&info));
        }
        // Clear: new by the cut since that was decided, it stays ([`new_by_cut`])
        if cut_ft.is_some_and(|cut| new_by_cut(&info, cut, ctx)) {
            o.kept_recent += 1;
            continue;
        }
        // an item the scan can't tell for sure, in a folder whose crowd holds anything else,
        // stays ([`crowd`]): only a hand-picked Delete tells its own changes apart
        let crowded = !ctx.mask && top.crowd > usize::from(in_crowd(&k, spare, pattern));
        let changed = fresh(spare, &k, &info, ctx, &|| crowded || ft.is_some_and(|ft| ctx.changed(&top.path, now_of(&top.h).unwrap_or(i64::MAX), ft)));
        // protected by its name, new, and never shown by the warning: stays
        if (changed || top.in_new) && spare.named_inside_only(&k) {
            o.kept_protected += 1;
            continue;
        }
        // taken as new: counted once it, or something in it, is gone
        let took_here = changed && !top.in_new;
        if took_here && !spare.take_new {
            // Match only removes the files it names: what it wouldn't touch isn't counted
            if pattern.is_none_or(|p| info.attrs & DIRECTORY == 0 && like(&name, p)) {
                o.kept_new += 1;
            }
            continue;
        }
        let in_new = top.in_new || changed;
        if info.attrs & DIRECTORY != 0 && info.attrs & REPARSE == 0 {
            if info.attrs & crate::dupes::NOT_LOCAL != 0 {
                o.problem(&k, "left alone: a cloud or offline folder");
                continue;
            }
            if pattern.is_none() {
                if let Some(b) = bin.as_deref_mut() {
                    if let Some(w) = whole(&k, spare, stop, ctx, in_new, cut_ft) {
                        if stop.load(Ordering::Relaxed) {
                            o.stopped = true;
                            return;
                        }
                        ctx.before_ours(&top.path, now_of(&top.h), ft);
                        match recycle_one(&k, &h, w.bytes, w.files, b, o, progress) {
                            Ok(()) => {
                                settle(&mut owed, o, spare);
                                if took_here { o.took(&k, spare); }
                                w.count(o);
                                ctx.changed_by_us(&top.path, now_of(&top.h));
                                continue;
                            }
                            Err(Moved::Held(why)) => {
                                o.problem(&k, why);
                                continue;
                            }
                            Err(Moved::Failed(_)) => {}
                        }
                    }
                }
            }
            match list(&k) {
                Ok((kids, unread)) => {
                    if unread > 0 {
                        o.problem(&k, unreadable(unread));
                    }
                    if let Some(ft) = ft {
                        ctx.met(&k, info.newest, ft);
                    }
                    let remove = pattern.is_none() && !recycling;
                    let listed = listed(&kids, remove, unread == 0);
                    let crowd = crowd(&kids, spare, pattern);
                    #[cfg(test)]
                    AFTER_LIST.with(|h| if let Some(f) = h.borrow_mut().as_mut() { f(&k) });
                    if took_here {
                        owed = Some((stack.len(), k.clone()));
                    }
                    stack.push(Frame { h, path: k, kids: kids.into_iter(), remove, in_new, listed, crowd })
                }
                Err(e) => o.problem(&k, e),
            }
        } else if info.attrs & REPARSE != 0 && info.attrs & DIRECTORY != 0 {
            // a junction or folder link: Match leaves it; a delete removes the link itself, and
            // with the Recycle Bin it stays (a link can't go to the bin). A link that is cloud or
            // offline, and any folder with a reparse point that isn't a link, stay either way:
            // deleting one for good could take what it holds away with it ([`file_goes`])
            if pattern.is_none() {
                let offline_link = info.tag & NAME_SURROGATE != 0 && info.attrs & crate::dupes::NOT_LOCAL != 0;
                if recycling && !offline_link {
                    o.problem(&k, if recycling_refused(&info) { "left alone: a non-link reparse folder cannot be recycled safely" } else { LINK_LEFT });
                // (to the bin, only an offline link gets here, and file_goes leaves it)
                } else if let Err(why) = file_goes(&info, recycling) {
                    o.problem(&k, why);
                } else if {
                    ctx.before_ours(&top.path, now_of(&top.h), ft);
                    delete_one(&k, &h, &info, o, progress)
                } {
                    settle(&mut owed, o, spare);
                    if took_here { o.took(&k, spare); }
                    drop(h);
                    top.took(&k);
                    ctx.changed_by_us(&top.path, now_of(&top.h));
                }
            }
        } else if pattern.is_none_or(|p| like(&name, p)) {
            ctx.before_ours(&top.path, now_of(&top.h), ft);
            // what stays by its kind, and what goes is counted, as Preview counts it
            let gone = match (file_goes(&info, recycling), bin.as_deref_mut()) {
                (Err(why), _) => {
                    o.problem(&k, why);
                    false
                }
                (Ok(_), Some(b)) => match recycle_one(&k, &h, info.size, 1, b, o, progress) {
                    Ok(()) => true,
                    Err(why) => {
                        o.problem(&k, why);
                        false
                    }
                },
                (Ok(_), None) => delete_one(&k, &h, &info, o, progress),
            };
            if gone {
                if checked { o.removed.push(k.clone()); }
                settle(&mut owed, o, spare);
                if took_here { o.took(&k, spare); }
                drop(h);
                top.took(&k);
                ctx.took_a_name(&info);
                ctx.changed_by_us(&top.path, now_of(&top.h));
            }
        }
    }
}

fn allow_change(check: &mut Option<&mut OpenedCheck<'_>>, path: &Path, handle: &win::Handle, out: &mut Outcome) -> bool {
    if let Some(why) = check.as_deref_mut().and_then(|check| win::check_opened(handle, |file| check(path, file, DeleteStep::Change))) {
        out.problem(path, format!("not deleted, {why}"));
        return false;
    }
    true
}

/// Something went inside the folder taken as new that `owed` holds: it is counted as taken now.
fn settle(owed: &mut Option<(usize, PathBuf)>, o: &mut Outcome, spare: &Spare) {
    if let Some((_, p)) = owed.take() {
        o.took(&p, spare);
    }
}

/// Entry `e` of a folder's listing is in the folder's crowd: anything this run, or an earlier
/// version of it, could remove or refuse there. That is every entry but one the user keeps
/// and, for Match, one whose name the pattern doesn't take (Match removes only files it names,
/// and never a folder).
fn in_crowd(e: &Path, spare: &Spare, pattern: Option<&str>) -> bool {
    !spare.keeps(e) && pattern.is_none_or(|p| e.file_name().is_some_and(|n| like(&n.to_string_lossy(), p)))
}

/// How many entries of a folder's listing `kids` are in its crowd ([`in_crowd`]).
///
/// The rule it serves, in every run but a hand-picked Delete (which tells its own changes to a
/// folder apart, [`RunCtx`]): an item the scan can't tell for sure (no id, or not one it can
/// match) stays, as new, when its folder's crowd holds anything but the item itself. The run's
/// own delete, or a move to the bin, in that folder moves the folder's time, and an item with
/// no id in a folder changed since the scan stays ([`Spare::is_new_in`]): so before, whether
/// such an item went hung on what the walk had met first in its folder, and Preview, which
/// deletes nothing, counted it either way. With the crowd known before anything in the folder
/// is touched, the answer is the same in every walk order and Preview counts what the run
/// frees. The items of a plan side by side are held the same way ([`plan_crowded`]).
fn crowd(kids: &[PathBuf], spare: &Spare, pattern: Option<&str>) -> usize {
    kids.iter().filter(|k| in_crowd(k, spare, pattern)).count()
}

/// The item at `p` is new or changed since the scan ([`Spare::is_new_in`], `folder_changed`
/// saying whether its folder changed by anything but this run). A file this run already took
/// another name of counts as new only by its creation and write times: taking that name moved
/// its change time, nothing else did.
fn fresh(spare: &Spare, p: &Path, info: &win::Info, ctx: &RunCtx, folder_changed: &dyn Fn() -> bool) -> bool {
    if !spare.is_new_in(p, info, Some(folder_changed)) {
        return false;
    }
    if ctx.had_a_name_taken(info) {
        let written = win::Info { newest: info.written, attrs: info.attrs, tag: info.tag, size: info.size, links: info.links, created: info.created, written: info.written, id: info.id, volume: info.volume, id_exact: info.id_exact };
        return spare.is_new_in(p, &written, Some(folder_changed));
    }
    true
}

/// Clear: the item opened as `info` is new by `cut` (a FILETIME), checked again from its own
/// handle as the walker (or [`whole`]) meets it, after Clear's first pick by age ([`age`])
/// was made. It was made after the cut; or, but for a plain folder, written or changed after
/// it (a file moved in from elsewhere on the volume keeps its old birth and write times; only
/// its change time is new), the change time not counted for a file this run already took
/// another name of (as in [`fresh`]). A plain folder's write and change times move with what
/// is added in it, so only its birth counts: what is in it is checked one by one, and a folder
/// left holding any of it isn't deleted (145).
///
/// Accepted limits: a folder moved in with old dates is still walked, and what in it is old by
/// every time goes (its contents' change times don't move with it; nothing cheap tells it from
/// a folder that was always there). A write between reading the times and the delete is not
/// seen. A folder sent to the bin whole goes as one rename: something made in it after
/// [`whole`] looked goes with it. And the first pick keeps a child that is new anywhere inside
/// whole, while the walker keeps only the items that became new after it.
fn new_by_cut(info: &win::Info, cut: i64, ctx: &RunCtx) -> bool {
    let folder = info.attrs & DIRECTORY != 0 && info.attrs & REPARSE == 0;
    info.created > cut || !folder && (info.written > cut || info.newest > cut && !ctx.had_a_name_taken(info))
}

/// What [`whole`] found in a folder that can go as one.
#[derive(Debug, Default)]
struct Whole {
    bytes: u64,
    files: u64,
    /// Items in it new since the scan that go with it ([`Spare::take_new`]), as
    /// [`Outcome::took`] counts them.
    took: Outcome,
}

impl Whole {
    fn count(self, o: &mut Outcome) {
        o.took_with(self.took);
    }
}

/// Everything in folder `p` would go by a Remove: nothing in it is new since the scan (by the
/// same handle times as one item at a time, change time included) unless the Delete takes what
/// is new ([`Spare::take_new`]; then it is counted, once for a new folder with all inside it),
/// nothing kept, on the never-list or oddly named, no link, junction, cloud or offline item
/// (those go one item at a time, or stay), and all of it can be read. `p` itself must be a
/// plain local folder; whether it is new is the caller's (`in_new`: it is, or is inside one
/// that is). For Clear, `cut` (a FILETIME): nothing in it was made after it, nor, but for a
/// plain folder, written after it (what is new stays in place). None as soon as Stop is
/// pressed. Moving the folder is a rename: links inside are moved as links, never followed,
/// and the bin can undo it.
fn whole(p: &Path, spare: &Spare, stop: &AtomicBool, ctx: &RunCtx, in_new: bool, cut: Option<i64>) -> Option<Whole> {
    let plain = |info: &win::Info| info.attrs & (REPARSE | crate::dupes::NOT_LOCAL) == 0;
    let own = win::open_attrs(p).ok()?.1;
    if !plain(&own) || own.attrs & DIRECTORY == 0 {
        return None;
    }
    let mut w = Whole::default();
    let readable = |p: &Path| list(p).ok().filter(|l| l.1 == 0).map(|l| l.0);
    // each entry with whether it is inside what is new, and its folder's crowd ([`crowd`])
    let entries = |l: Vec<PathBuf>, new: bool| {
        let n = crowd(&l, spare, None);
        l.into_iter().map(move |k| (k, new, n))
    };
    let mut stack: Vec<(PathBuf, bool, usize)> = entries(readable(p)?, in_new).collect();
    while let Some((k, inside_new, crowd_here)) = stack.pop() {
        if stop.load(Ordering::Relaxed) || odd_name(&k) || spare.protects(&k) || spare.keeps(&k) {
            return None;
        }
        let (_h, info) = win::open_attrs(&k).ok()?;
        if !plain(&info) {
            return None;
        }
        // Clear: something in it is new by the cut, so it goes one item at a time (and stays)
        if cut.is_some_and(|cut| new_by_cut(&info, cut, ctx)) {
            return None;
        }
        // nothing in `p` was changed by this run yet: its folders' own times say it, and an item
        // the scan can't tell for sure stays in a crowded folder, as one by one
        let crowded = !ctx.mask && crowd_here > usize::from(in_crowd(&k, spare, None));
        let changed = fresh(spare, &k, &info, ctx, &|| crowded || k.parent().is_none_or(|d| win::open_attrs(d).map_or(true, |(_, i)| spare.since.is_none_or(|s| i.newest > filetime(s)))));
        if (changed || inside_new) && spare.named_inside_only(&k) {
            return None;
        }
        if changed && !inside_new {
            if !spare.take_new {
                return None;
            }
            w.took.took(&k, spare);
        }
        if info.attrs & DIRECTORY != 0 {
            let now_new = inside_new || changed;
            stack.extend(entries(readable(&k)?, now_new));
        } else {
            w.bytes += info.size;
            w.files += 1;
        }
    }
    Some(w)
}

/// Why a link stays when its folder goes to the Recycle Bin: the bin can't take a link, and
/// removing it for good would break the review's promise that everything can be put back.
const LINK_LEFT: &str = "left in place: a link can't go to the Recycle Bin (what it points to is untouched)";

fn recycling_refused(info: &win::Info) -> bool {
    info.attrs & crate::dupes::NOT_LOCAL != 0 || info.attrs & REPARSE != 0 && info.tag & NAME_SURROGATE == 0
}

/// Why a link that is cloud or offline stays, wherever it would go.
const OFFLINE_LINK: &str = "left alone: an offline link";

/// Why a folder with a reparse point that isn't a link, and has no cloud or offline bit,
/// stays when deleting for good.
const SPECIAL_FOLDER: &str = "left alone: a special folder that isn't a link (a cloud folder can be one)";

/// The walker's accounting for an item that isn't a plain folder (a file, a link, a folder
/// with a reparse point) once it is to go, shared with [`preview_to`]: why it stays where it
/// would go (`to_bin`), or the bytes its going is credited with. A link that is cloud or
/// offline stays either way. To the Recycle Bin, a link stays (the bin can't take one), and so
/// do a cloud file and a non-link reparse item; anything else goes with its length
/// ([`Outcome::recycled`]). For good, a cloud or offline item stays, and so does every folder
/// with a reparse point that isn't a link (a cloud folder's tag can come without any cloud or
/// offline bit): deleting one deletes it in the cloud and on every device it syncs to, for
/// next to no space here. Anything else goes: a link (removed as itself) frees nothing, nor
/// does a file with another name left (`links`, as read when it was opened), which keeps its
/// data.
fn file_goes(info: &win::Info, to_bin: bool) -> Result<u64, &'static str> {
    let link = info.attrs & REPARSE != 0 && info.tag & NAME_SURROGATE != 0;
    let not_local = info.attrs & crate::dupes::NOT_LOCAL != 0;
    if link && not_local {
        return Err(OFFLINE_LINK);
    }
    if to_bin {
        if recycling_refused(info) {
            return Err(if info.attrs & DIRECTORY != 0 { "left alone: a cloud or non-link reparse folder cannot be recycled safely" } else { "left alone: a cloud or non-link reparse file cannot be recycled safely" });
        }
        if info.attrs & REPARSE != 0 {
            return Err(LINK_LEFT);
        }
        return Ok(info.size);
    }
    let folder = info.attrs & DIRECTORY != 0;
    if not_local {
        return Err(if folder { "left alone: a cloud or offline folder" } else { "left alone: a cloud or offline file" });
    }
    if folder && info.attrs & REPARSE != 0 && !link {
        return Err(SPECIAL_FOLDER);
    }
    Ok(if link || info.links > 1 { 0 } else { info.size })
}

/// Delete one opened item (a file, a link, an empty folder) through its handle. True when it
/// went.
fn delete_one(p: &Path, h: &win::Handle, info: &win::Info, o: &mut Outcome, progress: &mut dyn FnMut(u64)) -> bool {
    match win::delete(h) {
        Ok(()) => {
            if info.attrs & DIRECTORY == 0 {
                o.files += 1;
                // a link frees nothing; a file with other names keeps its data
                if let Ok(freed) = file_goes(info, false) {
                    o.freed += freed;
                    progress(o.freed);
                }
            }
            true
        }
        // not empty: a folder with a reparse point that isn't a link (those stay before they
        // get here, [`file_goes`]; a link is never one), said should one get here all the same
        Err(e) if e.raw_os_error() == Some(145) => {
            o.problem(p, "left as it is: a special folder (not a link) that isn't empty");
            false
        }
        Err(e) => {
            o.problem(p, e);
            false
        }
    }
}

/// Why an item didn't go to the bin.
enum Moved {
    /// It can't (no bin, too big): it stays, with this reason.
    Held(String),
    /// Moving it failed (a file in it is open): a folder can still go one item at a time.
    Failed(String),
}

impl std::fmt::Display for Moved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Moved::Held(s) | Moved::Failed(s) => f.write_str(s),
        }
    }
}

/// Move one opened item (a file, or a folder with everything in it) into `bin`, with the bin's
/// record beside it so Explorer can put it back.
fn recycle_one(p: &Path, h: &win::Handle, bytes: u64, files: u64, bin: &mut Result<crate::recycle::Bin, String>, o: &mut Outcome, progress: &mut dyn FnMut(u64)) -> Result<(), Moved> {
    recycle_checked(p, h, bytes, files, bin, o, progress, &mut || Ok(()))
}

#[allow(clippy::too_many_arguments)]
fn recycle_checked(p: &Path, h: &win::Handle, bytes: u64, files: u64, bin: &mut Result<crate::recycle::Bin, String>, o: &mut Outcome, progress: &mut dyn FnMut(u64), before_move: &mut dyn FnMut() -> Result<(), String>) -> Result<(), Moved> {
    let b = match bin {
        Ok(b) => b,
        Err(why) => return Err(Moved::Held(format!("not sent to the Recycle Bin, {why}; left as it is"))),
    };
    if bytes > b.room {
        return Err(Moved::Held(format!("too big for the Recycle Bin on {} ({} MB is all it can still take); left as it is", b.drive, b.room >> 20)));
    }
    static SEED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = filetime(SystemTime::now());
    for _ in 0..8 {
        let seed = (now as u64).wrapping_add(SEED.fetch_add(0x1_0001, Ordering::Relaxed)).wrapping_add(std::process::id() as u64);
        let (r, i) = crate::recycle::names(p, seed);
        let (to, rec) = (b.path().join(&r), b.path().join(&i));
        // the record first (a record without its item is ignored by Explorer; an item without
        // its record would be hidden in the bin)
        use std::os::windows::fs::OpenOptionsExt;
        let mut record_file = match std::fs::OpenOptions::new().write(true).access_mode(0x4000_0000 | 0x0001_0000).share_mode(0).create_new(true).open(&rec) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Moved::Held(format!("not sent to the Recycle Bin, its record couldn't be written ({e}); left as it is"))),
        };
        use std::io::Write;
        if let Err(e) = record_file.write_all(&crate::recycle::record(p, bytes, now)).and_then(|_| record_file.sync_all()) {
            let _ = win::delete_file(&record_file);
            return Err(Moved::Held(format!("not sent to the Recycle Bin, its record couldn't be saved ({e}); left as it is")));
        }
        if let Err(why) = before_move() {
            let _ = win::delete_file(&record_file);
            return Err(Moved::Held(why));
        }
        return match win::rename(h, &to) {
            Ok(()) => {
                b.room = b.room.saturating_sub(bytes);
                o.recycled += bytes;
                o.recycled_files += files;
                progress(o.freed + o.recycled);
                Ok(())
            }
            Err(e) => {
                let _ = win::delete_file(&record_file);
                Err(Moved::Failed(format!("couldn't be sent to the Recycle Bin ({e}); left as it is")))
            }
        };
    }
    Err(Moved::Held("not sent to the Recycle Bin, no free name in it; left as it is".into()))
}

/// The entries of folder `p`, and how many of them couldn't be read.
fn list(p: &Path) -> std::io::Result<(Vec<PathBuf>, usize)> {
    #[cfg(test)]
    win::note_mode();
    let (mut got, mut unread) = (Vec::new(), 0);
    for e in std::fs::read_dir(p)? {
        match e {
            Ok(e) => got.push(e.path()),
            Err(_) => unread += 1,
        }
    }
    #[cfg(test)]
    {
        unread += UNREAD_IN.with(|h| h.borrow_mut().as_mut().map_or(0, |f| f(p)));
    }
    Ok((got, unread))
}

/// Said on a folder some of whose entries couldn't be read: they, and the folder, stay.
fn unreadable(n: usize) -> String {
    format!("{n} item{} in it couldn't be read; left as {}", if n == 1 { "" } else { "s" }, if n == 1 { "it is" } else { "they are" })
}

/// How many copies are between their backup name and their new link right now. The window is
/// microseconds per copy, but Sprawl ending inside it would leave the file under
/// `name.sprawl-original` alone, with nothing to put it back (Fable P3-5).
static PUBLISHING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Set once a close is waiting: from then on no further copy may enter that window. Without it
/// `wait_for_publish` is only a poll, and a copy could enter between its last look and the exit.
static CLOSING: AtomicBool = AtomicBool::new(false);

struct Publishing;

impl Publishing {
    /// None when a close is already waiting; the copy is then left exactly as it is. The count
    /// is raised before the flag is read, and the flag is set before the count is read, so one
    /// of the two always sees the other (sequential consistency on both).
    fn begin() -> Option<Publishing> {
        PUBLISHING.fetch_add(1, Ordering::SeqCst);
        #[cfg(test)]
        PUBLISHING_HERE.with(|n| n.set(n.get() + 1));
        let held = Publishing;
        (!CLOSING.load(Ordering::SeqCst)).then_some(held)
    }
}

impl Drop for Publishing {
    fn drop(&mut self) {
        PUBLISHING.fetch_sub(1, Ordering::SeqCst);
        #[cfg(test)]
        PUBLISHING_HERE.with(|n| n.set(n.get() - 1));
    }
}

/// A test's hook, given a folder's path.
#[cfg(test)]
type FolderHook = Box<dyn FnMut(&Path)>;

#[cfg(test)]
thread_local! {
    /// Run by [`tree`] on this thread with each folder below the root just after it is listed:
    /// a test changes the folder there, as another program could.
    static AFTER_LIST: std::cell::RefCell<Option<FolderHook>> = const { std::cell::RefCell::new(None) };
    /// Run by [`preview_to`] on this thread with the item just before it opens it, the folders
    /// above already checked: a test changes them there, as another program could.
    static BEFORE_OPEN: std::cell::RefCell<Option<FolderHook>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// Run by [`list`] on this thread with each folder it lists: how many of its entries to
    /// add as unread, for a listing that fails part-way (Windows gives no way to make one).
    static UNREAD_IN: std::cell::RefCell<Option<UnreadHook>> = const { std::cell::RefCell::new(None) };
    /// Folders [`surprises`] can't list on this thread (the walk still can).
    static CHECK_CANT_LIST: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A test's hook, given a folder's path: how many unread entries to add to its listing.
#[cfg(test)]
type UnreadHook = Box<dyn FnMut(&Path) -> usize>;

#[cfg(test)]
thread_local! {
    /// Run once by [`tree`] on this thread just after Clear's cut picked the root's children:
    /// a test changes the folder there, as another program could.
    static AFTER_CUT: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// This thread's share of [`PUBLISHING`]: tests run in parallel, and other tests' links
    /// move the process-wide count.
    static PUBLISHING_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Wait, at most `limit`, while any copy is between its two names, and stop any further copy
/// from starting one. This guards the close path only ("Close anyway" and Exit): a kill, a power
/// cut or any `process::exit` elsewhere runs no code here, and what those leave behind is what
/// the duplicate search reports as an interrupted link.
pub fn wait_for_publish(limit: std::time::Duration) {
    CLOSING.store(true, Ordering::SeqCst);
    let until = std::time::Instant::now() + limit;
    while PUBLISHING.load(Ordering::SeqCst) > 0 && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// F4: each copy replaced by a hard link to `keep`. Each must be a plain local file (not a link,
/// not a never-list name, not one the user keeps, not created or changed since the scan, not
/// read-only), the same size and volume as `keep` and not already one file with it. Both are
/// then pinned against writes and renames and compared through their handles. The checked copy
/// is renamed by handle to a no-replace backup, a link is created only at its vacant old name,
/// then that same original handle is deleted. A failed publish restores by no-replace rename,
/// or preserves the backup if another file occupies the old name. Nothing is overwritten.
/// A copy that has another name (a hard link) is left alone: it would free nothing, and its
/// other name would be left read-only.
fn link(keep: &Path, copies: &[PathBuf], spare: &Spare, stop: &AtomicBool, o: &mut Outcome, progress: &mut dyn FnMut(u64)) {
    link_with(keep, copies, spare, stop, o, progress, &mut |_| {}, &mut |_| {});
}

/// `before_publish` runs with the copy's vacant name, `after_last_check` with the original's
/// backup name just before it goes (tests put their races there).
#[allow(clippy::too_many_arguments)]
fn link_with(keep: &Path, copies: &[PathBuf], spare: &Spare, stop: &AtomicBool, o: &mut Outcome, progress: &mut dyn FnMut(u64), before_publish: &mut dyn FnMut(&Path), after_last_check: &mut dyn FnMut(&Path)) {
    use std::os::windows::fs::OpenOptionsExt;
    let pin_parent = |p: &Path| sprawl_core::local::directory(p.parent().ok_or_else(|| std::io::Error::other("no parent"))?);
    let _kp = match pin_parent(keep) { Ok(p) => p, Err(e) => return o.problem(keep, format!("left alone: {e}")) };
    let mut kf = match sprawl_core::local::file(keep, u64::MAX) { Ok(f) => f, Err(e) => return o.problem(keep, e) };
    let ki = match win::file_info(&kf.file) { Ok(i) => i, Err(e) => return o.problem(keep, e) };
    if odd_name(keep) || never().path_hit(keep).is_some() || spare.is_new(keep, &ki) {
        o.kept_new += 1;
        return o.problem(keep, "left alone: protected or changed since the scan");
    }
    for c in copies {
        if stop.load(Ordering::Relaxed) { o.stopped = true; return; }
        if let Some(keep) = spare.kept_path(c) { o.kept(keep); continue; }
        if odd_name(c) || never().path_hit(c).is_some() { o.problem(c, "left alone: protected or ambiguous name"); continue; }
        let _cp = match pin_parent(c) { Ok(p) => p, Err(e) => { o.problem(c, e); continue; } };
        // DELETE access is ours, but no other handle may write, rename or unlink this file.
        // FILE_WRITE_ATTRIBUTES too: the original is made read-only before its last checks
        let mut cf = match std::fs::OpenOptions::new().access_mode(0x8000_0000 | 0x0001_0000 | 0x0100).share_mode(1)
            .custom_flags(0x0020_0000 | 0x0010_0000).open(c) {
            Ok(f) => f, Err(e) => { o.problem(c, format!("left alone: in use or unavailable ({e})")); continue; }
        };
        let ci = match win::file_info(&cf) { Ok(i) => i, Err(e) => { o.problem(c, e); continue; } };
        if ci.attrs & (DIRECTORY | REPARSE | crate::dupes::NOT_LOCAL | 1) != 0
            || !sprawl_core::local::final_path(&cf).is_ok_and(|p| same_path(&p, c)) {
            o.problem(c, "left alone: not the expected plain local writable file"); continue;
        }
        if spare.is_new(c, &ci) { o.kept_new += 1; continue; }
        if ci.size != ki.size { o.problem(c, "left alone: no longer the same size"); continue; }
        match (crate::dupes::file_id(&kf.file), crate::dupes::file_id(&cf)) {
            (Some(a), Some(b)) if a == b => continue,
            (Some(a), Some(b)) if a.0 == b.0 => {},
            _ => { o.problem(c, "left alone: file identity or volume could not be verified"); continue; }
        }
        // A copy with another name (a hard link, maybe outside the folder) frees nothing, and
        // making the original read-only below would leave that other name read-only.
        if ci.links != 1 { o.problem(c, "left alone: it has another name (a hard link) elsewhere, so linking it would free nothing"); continue; }
        // One file under two names has one set of marks and one security descriptor, so the
        // copy would silently take the kept file's owner, permissions and its hidden, system,
        // compressed or encrypted marks. A copy in a shared folder could become unreadable to
        // the other accounts, or the other way round. Different, and it is left alone. (P3-7)
        const SHARED_MARKS: u32 = 0x1 | 0x2 | 0x4 | 0x200 | 0x800 | 0x2000 | 0x4000;
        if (ci.attrs ^ ki.attrs) & SHARED_MARKS != 0 {
            o.problem(c, "left alone: it is marked differently from the kept copy (read-only, hidden, system, sparse, compressed, encrypted or left out of the index), and one file can only have one set of marks"); continue;
        }
        match (win::security(&kf.file), win::security(&cf)) {
            (Ok(a), Ok(b)) if a == b => {},
            (Ok(_), Ok(_)) => { o.problem(c, "left alone: its owner or permissions differ from the kept copy's, and one file can only have one set of them"); continue; }
            (Err(e), _) | (_, Err(e)) => { o.problem(c, format!("left alone: its owner and permissions couldn't be read ({e})")); continue; }
        }
        match crate::dupes::same_open(&mut kf.file, &mut cf, stop) {
            Some(true) => {},
            Some(false) => { o.problem(c, "left alone: no longer the same bytes"); continue; }
            None => { o.problem(c, "left alone: comparison stopped or failed"); continue; }
        }
        // The copy's name will open the kept file: data in an extra stream (an application's
        // metadata, a download mark) would be lost with the copy's last name, and its bytes can
        // change after any comparison. So neither file may have one at all; a list that can't
        // be read holds the copy too.
        match (win::named_streams(&kf.file), win::named_streams(&cf)) {
            (Ok(a), Ok(b)) if a.is_empty() && b.is_empty() => {},
            (Ok(_), Ok(_)) => { o.problem(c, "left alone: it or the kept copy has data in an extra stream (a download mark, for one), which a link could lose"); continue; }
            (Err(e), _) | (_, Err(e)) => { o.problem(c, format!("left alone: its extra streams couldn't be checked ({e})")); continue; }
        }
        let Some(name) = c.file_name() else { continue };
        let backup = c.with_file_name(format!("{}{}", name.to_string_lossy(), crate::dupes::BACKUP_SUFFIX));
        // Rename the checked handle, never a pathname replacement. Every subsequent operation
        // also refuses an occupied name. Failure leaves the original recoverable, never removes
        // a third party's file, and never unlinks a temporary name by pathname.
        // Between the rename and the link the copy's own name does not exist. Sprawl ending in
        // that instant would leave the file under the backup name alone, so a close waits for
        // it (`wait_for_publish`, Fable P3-5).
        let Some(publishing) = Publishing::begin() else { o.problem(c, "left alone: Sprawl is closing"); continue };
        if let Err(e) = win::rename_file(&cf, &backup) { o.problem(c, format!("left alone: couldn't preserve the original ({e})")); continue; }
        before_publish(c);
        if let Err(e) = std::fs::hard_link(keep, c) {
            let restored = win::rename_file(&cf, c).is_ok();
            o.problem(c, if restored { format!("not linked; original restored ({e})") }
                else { format!("not linked ({e}); original preserved at {} because its old name is occupied", backup.display()) });
            continue;
        }
        drop(publishing);
        // Sharing is kept per stream, so the handle above doesn't stop another program adding a
        // stream to the original. So the original is first made read-only: from then on Windows
        // refuses to create a stream on it. Its stream list is read after that, so a stream
        // added before is seen and keeps the original, and none can be added after. Only then is
        // it marked for deletion when this handle closes. Sprawl ending at any moment so leaves
        // either a checked original that may go, or the original kept at the backup name
        // (read-only), never an unchecked one going (Astra 1.0.2 round 4, S4 #5).
        // Accepted risk (the user's decision, 2026-11-19, on Astra's 1.0.3 review): sharing
        // doesn't cover attribute-only access, so another program could clear read-only and add
        // a stream between the check below and the mark; the check after the mark sees it,
        // unless Sprawl is ended in that same instant, when the original goes with that stream.
        let restore = |cf: &std::fs::File| win::set_attributes(cf, ci.attrs);
        if let Err(e) = win::set_attributes(&cf, ci.attrs | 1) {
            o.problem(c, format!("linked, but original copy remains at {} ({e}); no space credited", backup.display())); continue;
        }
        if !win::named_streams(&cf).is_ok_and(|s| s.is_empty()) {
            let _ = restore(&cf);
            o.problem(c, format!("linked, but the original gained an extra stream (or its streams couldn't be read again), so it is kept at {}; no space credited", backup.display())); continue;
        }
        if let Err(e) = win::delete_on_close_readonly(&cf, true) {
            let _ = restore(&cf);
            o.problem(c, format!("linked, but original copy remains at {} ({e}); no space credited", backup.display())); continue;
        }
        // read once more after the mark (from it on, nothing can open the original at all)
        if !win::named_streams(&cf).is_ok_and(|s| s.is_empty()) {
            let why = match win::delete_on_close_readonly(&cf, false) {
                Ok(()) => {
                    let _ = restore(&cf);
                    format!("so it is kept at {}", backup.display())
                }
                // not seen in practice: said as it is
                Err(e) => format!("and its removal couldn't be called off ({e}), so it may be gone with that stream"),
            };
            o.problem(c, format!("linked, but the original gained an extra stream (or its streams couldn't be read again), {why}; no space credited")); continue;
        }
        after_last_check(&backup);
        drop(cf);
        o.freed += ci.size;
        o.files += 1;
        progress(o.freed);
    }
}
fn never() -> &'static crate::safety::Never {
    static N: std::sync::OnceLock<crate::safety::Never> = std::sync::OnceLock::new();
    N.get_or_init(crate::safety::Never::default_list)
}

/// `real` (from the handle, `\\?\C:\...` or `\\?\UNC\...`) is `want`.
pub(crate) fn same_path(real: &Path, want: &Path) -> bool {
    let norm = |s: String| -> String {
        let s = s.replace('/', "\\");
        let s = if let Some(r) = s.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{r}")
        } else if let Some(r) = s.strip_prefix(r"\\?\") {
            r.to_string()
        } else {
            s
        };
        s.trim_end_matches('\\').to_lowercase()
    };
    norm(real.to_string_lossy().into_owned()) == norm(want.to_string_lossy().into_owned())
}

/// What Clear's first pick by age found for one of its folder's own items.
#[derive(Debug, PartialEq)]
enum Age {
    /// Old by its times, itself and everything below it: it can go.
    Old,
    /// Created or changed after the cut, itself or something below it: it stays.
    Recent,
    /// It stays, as it can't be told old: this item (itself or below it) has a name Windows
    /// would mistake...
    Odd(PathBuf),
    /// ...or couldn't be read, and why...
    Unread(PathBuf, String),
    /// ...or is a cloud or offline folder, which isn't listed (listing it can download it)...
    Cloud(PathBuf),
    /// ...or is a folder with a reparse point that isn't a link, which isn't listed either (a
    /// cloud folder's tag can come without any cloud or offline bit).
    Special(PathBuf),
}

/// Created or changed after `cut`: itself, or anything below it (links not followed). A folder
/// that can't be read, or only in part, a cloud or offline folder (not listed: listing it can
/// download it), a folder with a reparse point that isn't a link (not listed: it may be a cloud
/// folder), or a name Windows would mistake, can't be told old (so it stays, and so does all of
/// the item it is in). The first of these met decides.
fn age(p: &Path, cut: SystemTime) -> Age {
    let mut stack = vec![p.to_path_buf()];
    while let Some(p) = stack.pop() {
        if odd_name(&p) {
            return Age::Odd(p);
        }
        let m = match std::fs::symlink_metadata(&p) {
            Ok(m) => m,
            Err(e) => return Age::Unread(p, e.to_string()),
        };
        if m.modified().is_ok_and(|t| t > cut) || m.created().is_ok_and(|t| t > cut) {
            return Age::Recent;
        }
        if m.is_dir() && attrs(&m) & crate::dupes::NOT_LOCAL != 0 {
            return Age::Cloud(p);
        }
        // std's is_dir leaves out a link (a reparse point with the name-surrogate bit)
        if m.is_dir() && attrs(&m) & REPARSE != 0 {
            return Age::Special(p);
        }
        if m.is_dir() {
            match list(&p) {
                Ok((kids, 0)) => stack.extend(kids),
                Ok((_, n)) => return Age::Unread(p, format!("{n} of its entries couldn't be read")),
                Err(e) => return Age::Unread(p, e.to_string()),
            }
        }
    }
    Age::Old
}

fn attrs(m: &std::fs::Metadata) -> u32 {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes()
}

fn odd_name(p: &Path) -> bool {
    p.file_name().map(|n| n.to_string_lossy()).is_some_and(|n| n.ends_with('.') || n.ends_with(' '))
}

/// PowerShell's `-like`: `*`, `?` and `[...]`, ignoring case. Each (name, pattern) position is
/// worked out once, so a pattern with many `*` against a long name can't take exponential time.
pub fn like(name: &str, pattern: &str) -> bool {
    fn go(n: &[char], p: &[char], i: usize, j: usize, memo: &mut [Option<bool>]) -> bool {
        let at = i * (p.len() + 1) + j;
        if let Some(r) = memo[at] {
            return r;
        }
        let r = match p.get(j) {
            None => i == n.len(),
            Some('*') => (i..=n.len()).any(|k| go(n, p, k, j + 1, memo)),
            Some('?') => i < n.len() && go(n, p, i + 1, j + 1, memo),
            Some('[') => match p[j..].iter().position(|&c| c == ']').map(|e| j + e) {
                None => n.get(i) == Some(&'[') && go(n, p, i + 1, j + 1, memo),
                Some(end) => match n.get(i) {
                    None => false,
                    Some(&c) => {
                        let set = &p[j + 1..end];
                        let mut hit = false;
                        let mut k = 0;
                        while k < set.len() {
                            if k + 2 < set.len() && set[k + 1] == '-' {
                                hit |= set[k] <= c && c <= set[k + 2];
                                k += 3;
                            } else {
                                hit |= set[k] == c;
                                k += 1;
                            }
                        }
                        hit && go(n, p, i + 1, end + 1, memo)
                    }
                },
            },
            Some(&c) => n.get(i) == Some(&c) && go(n, p, i + 1, j + 1, memo),
        };
        memo[at] = Some(r);
        r
    }
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let mut memo = vec![None; (n.len() + 1) * (p.len() + 1)];
    go(&n, &p, 0, 0, &mut memo)
}

/// The Windows calls the clean-up is made of.
pub(crate) mod win {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    type H = *mut c_void;

    #[repr(C)]
    #[derive(Default)]
    struct ByHandle {
        attrs: u32,
        created: [u32; 2],
        accessed: [u32; 2],
        written: [u32; 2],
        serial: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }

    #[repr(C)]
    struct Basic {
        created: i64,
        accessed: i64,
        written: i64,
        changed: i64,
        attrs: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(name: *const u16, access: u32, share: u32, sa: *mut c_void, disposition: u32, flags: u32, template: H) -> H;
        #[link_name = "CloseHandle"]
        fn close_handle(h: isize) -> i32;
        fn GetFileInformationByHandle(h: H, info: *mut ByHandle) -> i32;
        fn GetFileInformationByHandleEx(h: H, class: i32, buf: *mut c_void, size: u32) -> i32;
        fn SetFileInformationByHandle(h: H, class: i32, buf: *const c_void, size: u32) -> i32;
        fn GetFinalPathNameByHandleW(h: H, buf: *mut u16, len: u32, flags: u32) -> u32;
        fn GetVolumeInformationByHandleW(h: H, label: *mut u16, label_len: u32, serial: *mut u32, max_len: *mut u32, flags: *mut u32, fs: *mut u16, fs_len: u32) -> i32;
        fn SetFilePointerEx(h: H, distance: i64, new: *mut i64, method: u32) -> i32;
        fn WriteFile(h: H, buf: *const c_void, len: u32, written: *mut u32, overlapped: *mut c_void) -> i32;
        fn FlushFileBuffers(h: isize) -> i32;
        fn SetEndOfFile(h: H) -> i32;
        fn ReOpenFile(h: H, access: u32, share: u32, flags: u32) -> H;
        fn DeviceIoControl(h: H, code: u32, inbuf: *const c_void, inlen: u32, outbuf: *mut c_void, outlen: u32, returned: *mut u32, overlapped: *mut c_void) -> i32;
        pub(super) fn GetSystemDirectoryW(buf: *mut u16, size: u32) -> u32;
        fn LocalFree(p: *mut c_void) -> *mut c_void;
        fn GetModuleHandleW(name: *const u16) -> H;
        fn GetProcAddress(module: H, name: *const u8) -> *mut c_void;
    }

    /// PHCM_EXPOSE_PLACEHOLDERS: a cloud placeholder shows its reparse point, its sparse bit and
    /// its offline bit, in listings and in what a handle reads.
    const EXPOSE_PLACEHOLDERS: i8 = 2;

    /// ntdll's `RtlSetThreadPlaceholderCompatibilityMode` and `RtlQueryThreadPlaceholderCompatibilityMode`
    /// (Windows 10 1709 and later), found at run time: a Windows without them has no cloud
    /// files filter, and so nothing to disguise.
    fn placeholder_calls() -> Option<PlaceholderCalls> {
        static CALLS: std::sync::OnceLock<Option<PlaceholderCalls>> = std::sync::OnceLock::new();
        *CALLS.get_or_init(find_placeholder_calls)
    }

    type PlaceholderCalls = (unsafe extern "system" fn(i8) -> i8, Option<unsafe extern "system" fn() -> i8>);

    fn find_placeholder_calls() -> Option<PlaceholderCalls> {
        let ntdll: Vec<u16> = "ntdll.dll".encode_utf16().chain(Some(0)).collect();
        // SAFETY: ntdll is loaded in every process and never unloaded; the names are
        // NUL-terminated, and each address found is the documented function of that name.
        unsafe {
            let m = GetModuleHandleW(ntdll.as_ptr());
            if m.is_null() {
                return None;
            }
            let set = GetProcAddress(m, c"RtlSetThreadPlaceholderCompatibilityMode".as_ptr().cast());
            if set.is_null() {
                return None;
            }
            let query = GetProcAddress(m, c"RtlQueryThreadPlaceholderCompatibilityMode".as_ptr().cast());
            Some((
                std::mem::transmute::<*mut c_void, unsafe extern "system" fn(i8) -> i8>(set),
                (!query.is_null()).then(|| std::mem::transmute::<*mut c_void, unsafe extern "system" fn() -> i8>(query)),
            ))
        }
    }

    /// This thread's placeholder mode now (PHCM_*), None where Windows has no such call.
    #[cfg(test)]
    pub(crate) fn placeholder_mode() -> Option<i8> {
        placeholder_calls().and_then(|(_, q)| q).map(|q| unsafe { q() })
    }

    /// Tests: this thread's placeholder mode set to `mode`; the mode it had.
    #[cfg(test)]
    pub(crate) fn set_placeholder_mode(mode: i8) -> Option<i8> {
        placeholder_calls().map(|(s, _)| unsafe { s(mode) })
    }

    /// Cloud placeholders shown as they are on this thread while this is held: the mode the
    /// thread had is put back when it is dropped.
    #[must_use = "placeholders are shown only while this is held"]
    pub(crate) struct Exposed(Option<i8>);

    impl Drop for Exposed {
        fn drop(&mut self) {
            if let (Some(before), Some((set, _))) = (self.0, placeholder_calls()) {
                // SAFETY: the documented call, on this thread's own mode
                unsafe { set(before) };
            }
        }
    }

    /// Show cloud placeholders as they are on this thread, whatever mode Windows gave the process
    /// or the thread: by default, Windows may disguise them for some programs, so that a
    /// synced file or folder shows no reparse point, sparse bit or offline bit and looks plain.
    /// Err when Windows has the call but refuses it, or the thread's mode is not then "shown":
    /// the clean-up then can't tell a cloud item from a local one, and leaves everything.
    pub(crate) fn expose_placeholders() -> Result<Exposed, String> {
        let refused = |why: String| format!("Windows wouldn't show cloud files as they are on this thread ({why})");
        #[cfg(test)]
        if EXPOSE_FAILS.with(|f| f.get()) {
            return Err(refused("a test's refusal".into()));
        }
        let Some((set, query)) = placeholder_calls() else { return Ok(Exposed(None)) };
        // SAFETY: the documented call, on this thread's own mode
        let before = unsafe { set(EXPOSE_PLACEHOLDERS) };
        if before < 0 {
            return Err(refused(format!("error {before}")));
        }
        let shown = Exposed(Some(before));
        // SAFETY: the documented call, reading this thread's own mode
        match query.map(|q| unsafe { q() }) {
            Some(EXPOSE_PLACEHOLDERS) | None => Ok(shown),
            Some(now) => Err(refused(format!("its mode is {now}"))),
        }
    }

    #[cfg(test)]
    thread_local! {
        /// A test makes [`expose_placeholders`] fail on this thread.
        pub(crate) static EXPOSE_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// When Some, the thread's placeholder mode each time an item is read on this thread
        /// ([`info`], [`super::list`]).
        pub(crate) static MODES_SEEN: std::cell::RefCell<Option<Vec<Option<i8>>>> = const { std::cell::RefCell::new(None) };
    }

    /// Tests: note the thread's placeholder mode as an item is read ([`MODES_SEEN`]).
    #[cfg(test)]
    pub(crate) fn note_mode() {
        MODES_SEEN.with(|m| {
            if let Some(v) = m.borrow_mut().as_mut() {
                v.push(placeholder_mode());
            }
        });
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn GetSecurityInfo(h: H, kind: i32, what: u32, owner: *mut *mut c_void, group: *mut *mut c_void, dacl: *mut *mut c_void, sacl: *mut *mut c_void, descriptor: *mut *mut c_void) -> u32;
        fn ConvertSecurityDescriptorToStringSecurityDescriptorW(sd: *mut c_void, revision: u32, what: u32, out: *mut *mut u16, len: *mut u32) -> i32;
    }

    pub(crate) struct Handle(H);

    pub(super) fn check_opened<T>(handle: &Handle, check: impl FnOnce(&std::fs::File) -> T) -> T {
        use std::os::windows::io::FromRawHandle;
        // The ManuallyDrop view only borrows the handle for this call. Handle still closes it.
        let file = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(handle.0.cast()) });
        check(&file)
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { close_handle(self.0 as isize) };
        }
    }

    // only ever used by the thread that opened it
    unsafe impl Send for Handle {}

    pub(crate) struct Info {
        pub attrs: u32,
        pub tag: u32,
        pub size: u64,
        pub links: u32,
        /// When it was made, as a FILETIME.
        pub created: i64,
        /// The latest of its write and change times (a rename or move counts), as a FILETIME.
        pub newest: i64,
        /// Its last-write time alone (clearing a read-only mark moves the change time, not this).
        pub written: i64,
        /// Which file it is on its volume (`nFileIndexHigh:Low`).
        pub id: u64,
        /// The volume's serial (FILE_ID_INFO), when Windows gives it.
        pub volume: Option<u64>,
        /// `id` is the file's whole 128-bit id (NTFS), not a short form of it (ReFS).
        pub id_exact: bool,
    }

    /// A path for the wide calls; a long one gets the `\\?\` form (std does the same in its own).
    fn wide(p: &Path) -> Vec<u16> {
        let s = p.as_os_str().to_string_lossy();
        let long = if s.len() < 240 || s.starts_with(r"\\?\") {
            None
        } else if let Some(r) = s.strip_prefix(r"\\") {
            Some(format!(r"\\?\UNC\{r}"))
        } else if s.as_bytes().get(1) == Some(&b':') {
            Some(format!(r"\\?\{s}"))
        } else {
            None
        };
        match long {
            Some(l) => std::ffi::OsStr::new(&l).encode_wide().chain(Some(0)).collect(),
            None => p.as_os_str().encode_wide().chain(Some(0)).collect(),
        }
    }

    /// The item itself (a link is not followed), open for deleting. Others may keep reading and
    /// writing it, but nobody can rename or delete it (or a folder above it) while it is open.
    pub(crate) fn open(p: &Path) -> std::io::Result<(Handle, Info)> {
        open_with(p, 0x1 | 0x2)
    }

    /// The item itself, for its attributes and times only: shared with everyone, links not
    /// followed, cloud files not downloaded.
    pub(crate) fn open_attrs(p: &Path) -> std::io::Result<(Handle, Info)> {
        const READ_ATTRIBUTES: u32 = 0x80;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const OPEN_EXISTING: u32 = 3;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const OPEN_NO_RECALL: u32 = 0x0010_0000;
        let w = wide(p);
        let h = unsafe { CreateFileW(w.as_ptr(), READ_ATTRIBUTES | SYNCHRONIZE, 0x1 | 0x2 | 0x4, std::ptr::null_mut(), OPEN_EXISTING, BACKUP_SEMANTICS | OPEN_REPARSE_POINT | OPEN_NO_RECALL, std::ptr::null_mut()) };
        if h as isize == -1 {
            return Err(std::io::Error::last_os_error());
        }
        let h = Handle(h);
        let info = info(&h)?;
        Ok((h, info))
    }

    /// The item itself, open for deleting, shared with nobody: fails when any program has it
    /// open, and no program can open it while this handle is held.
    pub(super) fn open_alone(p: &Path) -> std::io::Result<(Handle, Info)> {
        open_with(p, 0)
    }

    /// The item itself (a link is not followed), opened for deleting it and for reading and
    /// writing its attributes: no program may rename or delete it while this is held (readers
    /// and writers still may). Every check a delete makes is made through this one handle,
    /// before anything about the file is changed; writing its data then reuses it
    /// ([`reopen_write`]).
    pub(crate) fn open_checked(p: &Path) -> std::io::Result<(Handle, Info)> {
        const DELETE: u32 = 0x0001_0000;
        const READ_DATA: u32 = 0x1;
        const READ_ATTRIBUTES: u32 = 0x80;
        const WRITE_ATTRIBUTES: u32 = 0x100;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const OPEN_EXISTING: u32 = 3;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let w = wide(p);
        let h = unsafe {
            CreateFileW(
                w.as_ptr(),
                DELETE | READ_DATA | READ_ATTRIBUTES | WRITE_ATTRIBUTES | SYNCHRONIZE,
                0x1 | 0x2,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                BACKUP_SEMANTICS | OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if h as isize == -1 {
            return Err(std::io::Error::last_os_error());
        }
        let h = Handle(h);
        let info = info(&h)?;
        Ok((h, info))
    }

    /// The same item, opened again for reading and writing its data (the checked handle's file
    /// object, so the file can't be a different one). Its share mode is the narrowest the checked
    /// handle's own access allows (read and delete): another program holding the file open for
    /// writing makes this fail with a sharing violation, so such a file is left alone. The
    /// checked handle stays open throughout, and it is what keeps the name from being renamed or
    /// deleted. Taken after every check has passed.
    pub(crate) fn reopen_write(h: &Handle) -> std::io::Result<Handle> {
        const READ_DATA: u32 = 0x1;
        const WRITE_DATA: u32 = 0x2;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        let n = unsafe { ReOpenFile(h.0, READ_DATA | WRITE_DATA | SYNCHRONIZE, 0x1 | 0x4, 0) };
        if n as isize == -1 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(Handle(n))
        }
    }

    /// The item at `p` (or `p` made to name one of its streams), opened for its data only:
    /// links not followed, no new writer or deleter let in. Its share mode has to allow the
    /// checked handle's delete access, which is what keeps the name in place while a stream is
    /// written.
    pub(crate) fn open_data(p: &Path) -> std::io::Result<(Handle, Info)> {
        const READ_DATA: u32 = 0x1;
        const WRITE_DATA: u32 = 0x2;
        const READ_ATTRIBUTES: u32 = 0x80;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const OPEN_EXISTING: u32 = 3;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let w = wide(p);
        let h = unsafe {
            CreateFileW(w.as_ptr(), READ_DATA | WRITE_DATA | READ_ATTRIBUTES | SYNCHRONIZE, 0x1 | 0x4, std::ptr::null_mut(), OPEN_EXISTING, BACKUP_SEMANTICS | OPEN_REPARSE_POINT, std::ptr::null_mut())
        };
        if h as isize == -1 {
            return Err(std::io::Error::last_os_error());
        }
        let h = Handle(h);
        let info = info(&h)?;
        Ok((h, info))
    }

    /// Only a volume that advertises no streams can treat unsupported queries as empty.
    pub(crate) fn no_named_streams(code: Option<i32>, volume_has_streams: Option<bool>) -> bool {
        match code {
            Some(38) => true,
            Some(1) | Some(50) | Some(87) => volume_has_streams == Some(false),
            _ => false,
        }
    }

    /// Whether the volume holding the open file supports named streams (FILE_NAMED_STREAMS in
    /// its flags); None when that can't be read. A handle names the volume the file is actually
    /// on, which a drive letter in the path does not (a mount point can lead elsewhere).
    fn volume_has_streams(h: &Handle) -> Option<bool> {
        const FILE_NAMED_STREAMS: u32 = 0x0004_0000;
        let mut flags = 0u32;
        // SAFETY: only `flags` is written; the other buffers are null and of length 0.
        let ok = unsafe { GetVolumeInformationByHandleW(h.0, std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), &mut flags, std::ptr::null_mut(), 0) };
        (ok != 0).then_some(flags & FILE_NAMED_STREAMS != 0)
    }

    /// Data streams on the object named by the held handle. A truncated inventory, an invalid
    /// name or an unrecognized filesystem response cannot authorize removing the object.
    pub(crate) fn data_stream_names(h: &Handle) -> std::io::Result<Vec<String>> {
        let has_streams = volume_has_streams(h);
        if has_streams == Some(false) {
            return Ok(Vec::new());
        }
        let mut data = vec![0u64; 512];
        loop {
            if unsafe { GetFileInformationByHandleEx(h.0, 7, data.as_mut_ptr().cast(), std::mem::size_of_val(data.as_slice()) as u32) } != 0 {
                break;
            }
            let err = std::io::Error::last_os_error();
            if no_named_streams(err.raw_os_error(), has_streams) {
                return Ok(Vec::new());
            }
            match err.raw_os_error() {
                Some(122 | 234) if data.len() < 8192 => data.resize(data.len() * 2, 0),
                _ => return Err(err),
            }
        }
        let bytes = std::mem::size_of_val(data.as_slice());
        let mut offset = 0;
        let mut names = Vec::new();
        loop {
            // FILE_STREAM_INFO has a 24-byte header followed by the UTF-16 stream name.
            let invalid = || std::io::Error::other("Windows returned an incomplete stream inventory");
            if offset + 24 > bytes {
                return Err(invalid());
            }
            let header = data[offset / 8];
            let next = header as u32 as usize;
            let length = (header >> 32) as usize;
            if length == 0 || !length.is_multiple_of(2) || length > bytes - offset - 24 {
                return Err(invalid());
            }
            // SAFETY: offset is aligned, the header is 24 bytes, and length is bounded and even.
            let name = unsafe { std::slice::from_raw_parts(data.as_ptr().add(offset / 8 + 3).cast::<u16>(), length / 2) };
            let name = String::from_utf16(name).map_err(|_| invalid())?;
            if name != "::$DATA" {
                if !name.starts_with(':') || !name.ends_with(":$DATA") || name.contains('\0') {
                    return Err(invalid());
                }
                names.push(name);
            }
            if next == 0 {
                return Ok(names);
            }
            if !next.is_multiple_of(8) || next < 24 + length || next > bytes - offset {
                return Err(invalid());
            }
            offset += next;
        }
    }

    /// Tests: whether the volume holding the open item can hold junctions and links
    /// (FILE_SUPPORTS_REPARSE_POINTS); None when that can't be read.
    #[cfg(test)]
    pub(crate) fn volume_has_reparse_points(h: &Handle) -> Option<bool> {
        const FILE_SUPPORTS_REPARSE_POINTS: u32 = 0x0000_0080;
        let mut flags = 0u32;
        // SAFETY: only `flags` is written; the other buffers are null and of length 0.
        let ok = unsafe { GetVolumeInformationByHandleW(h.0, std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), &mut flags, std::ptr::null_mut(), 0) };
        (ok != 0).then_some(flags & FILE_SUPPORTS_REPARSE_POINTS != 0)
    }

    /// The space the open file takes on the disk, in bytes (its allocated length; a sparse or
    /// compressed file's is less than its size). Its size when Windows can't tell.
    pub(crate) fn allocation(h: &Handle, size: u64) -> u64 {
        standard(h).map(|(alloc, _)| if alloc > 0 { alloc.max(size) } else { size }).unwrap_or(size)
    }

    /// The open file's allocation and its end, in bytes.
    pub(crate) fn standard(h: &Handle) -> std::io::Result<(u64, u64)> {
        // FILE_STANDARD_INFO: AllocationSize i64, EndOfFile i64, NumberOfLinks u32, two u8
        let mut b = [0u64; 3];
        // SAFETY: 24 bytes, class 1 (FileStandardInfo).
        if unsafe { GetFileInformationByHandleEx(h.0, 1, b.as_mut_ptr().cast(), 24) } != 0 {
            Ok((b[0], b[1]))
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// The open file's last-write time (a FILETIME). A change time moves when a read-only mark is
    /// cleared; this doesn't, so it says whether the file itself was written.
    pub(crate) fn written_time(h: &Handle) -> std::io::Result<i64> {
        let mut basic = Basic { created: 0, accessed: 0, written: 0, changed: 0, attrs: 0 };
        // SAFETY: one FILE_BASIC_INFO, class 0.
        if unsafe { GetFileInformationByHandleEx(h.0, 0, (&mut basic as *mut Basic).cast(), std::mem::size_of::<Basic>() as u32) } != 0 {
            Ok(basic.written)
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Whether the open file's data is kept behind an external backing provider: a Windows
    /// (WOF) compressed or sparse file. An ordinary open does not show its reparse point, so
    /// this call is how it is told apart from a plain file.
    pub(crate) fn wof_backed(h: &Handle) -> bool {
        // CTL_CODE(FILE_DEVICE_FILE_SYSTEM, 196, METHOD_BUFFERED, FILE_ANY_ACCESS)
        const FSCTL_GET_EXTERNAL_BACKING: u32 = 0x0009_0310;
        let mut out = [0u8; 64];
        let mut got = 0u32;
        // SAFETY: no input; a fixed output buffer, whose size is given.
        (unsafe { DeviceIoControl(h.0, FSCTL_GET_EXTERNAL_BACKING, std::ptr::null(), 0, out.as_mut_ptr().cast(), out.len() as u32, &mut got, std::ptr::null_mut()) }) != 0
    }

    /// The parts of the open file's data that are on the disk, as (offset, length) within its
    /// first `size` bytes: a sparse file's holes are left out. For a file with no holes this is
    /// the whole range.
    pub(crate) fn allocated_ranges(h: &Handle, size: u64) -> std::io::Result<Vec<(u64, u64)>> {
        const FSCTL_QUERY_ALLOCATED_RANGES: u32 = 0x0009_40CF;
        /// ERROR_HANDLE_EOF (no allocated range left), ERROR_MORE_DATA (buffer full).
        const NO_MORE: i32 = 38;
        const MORE: i32 = 234;
        let mut out = Vec::new();
        let mut start = 0u64;
        while start < size {
            // FILE_ALLOCATED_RANGE_BUFFER { FileOffset, Length }, and room for 4096 answers
            let input = [start as i64, (size - start) as i64];
            let mut buf = vec![0i64; 2 * 4096];
            let mut got = 0u32;
            // SAFETY: the input is one FILE_ALLOCATED_RANGE_BUFFER; `got` and `buf` are written.
            let ok = unsafe {
                DeviceIoControl(h.0, FSCTL_QUERY_ALLOCATED_RANGES, input.as_ptr().cast(), 16, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut got, std::ptr::null_mut())
            };
            let n = got as usize / 16;
            for i in 0..n {
                let (off, len) = (buf[i * 2], buf[i * 2 + 1]);
                if off >= 0 && len > 0 {
                    out.push((off as u64, len as u64));
                }
            }
            if ok != 0 {
                break;
            }
            match std::io::Error::last_os_error().raw_os_error() {
                Some(NO_MORE) => break,
                // the buffer filled: carry on after the last range it gave
                Some(MORE) => {
                    let Some(&(off, len)) = out.last() else { break };
                    start = off + len;
                }
                _ => return Err(std::io::Error::last_os_error()),
            }
        }
        Ok(out)
    }

    /// Clear the open item's read-only mark so its data can be written (the handle has
    /// FILE_WRITE_ATTRIBUTES). Its other marks and all four times stay.
    pub(crate) fn clear_readonly(h: &Handle, attrs: u32) -> std::io::Result<()> {
        set_attrs(h, attrs & !0x1)
    }

    /// Put the open item's read-only mark back, as it was before a failed attempt.
    pub(crate) fn set_readonly(h: &Handle, attrs: u32) -> std::io::Result<()> {
        set_attrs(h, attrs | 0x1)
    }

    fn set_attrs(h: &Handle, a: u32) -> std::io::Result<()> {
        let mut info = [0u64; 5];
        info[4] = if a == 0 { 0x80 } else { a as u64 };
        // SAFETY: 40 bytes, class 0 (FileBasicInfo); the four times stay as they are.
        if unsafe { SetFileInformationByHandle(h.0, 0, info.as_ptr().cast(), 40) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Make the open file sparse (its holes take no space on the disk), for a test that writes
    /// one small range far into it.
    #[cfg(test)]
    pub(crate) fn set_sparse(h: &Handle) -> std::io::Result<()> {
        const FSCTL_SET_SPARSE: u32 = 0x0009_00C4;
        let mut got = 0u32;
        // SAFETY: no input; only `got` is written.
        if unsafe { DeviceIoControl(h.0, FSCTL_SET_SPARSE, std::ptr::null(), 0, std::ptr::null_mut(), 0, &mut got, std::ptr::null_mut()) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Put the open file's write position at its start.
    pub(crate) fn seek_start(h: &Handle) -> std::io::Result<()> {
        if unsafe { SetFilePointerEx(h.0, 0, std::ptr::null_mut(), 0) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Put the open file's write position at `at` bytes from its start.
    pub(crate) fn seek(h: &Handle, at: u64) -> std::io::Result<()> {
        let Ok(at) = i64::try_from(at) else { return Err(std::io::Error::other("a position this far into a file can't be set")) };
        if unsafe { SetFilePointerEx(h.0, at, std::ptr::null_mut(), 0) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// The file held open for writing, shared for reading and deleting (but not writing), as a
    /// program that is writing it would hold it: the test that a file in use (and read-only) is
    /// left untouched, with its mark put back.
    #[cfg(test)]
    pub(crate) fn hold_for_writing(p: &Path) -> std::io::Result<Handle> {
        const WRITE_DATA: u32 = 0x2;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const OPEN_EXISTING: u32 = 3;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let w = wide(p);
        let h = unsafe { CreateFileW(w.as_ptr(), WRITE_DATA | SYNCHRONIZE, 0x1 | 0x4, std::ptr::null_mut(), OPEN_EXISTING, BACKUP_SEMANTICS, std::ptr::null_mut()) };
        if h as isize == -1 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(Handle(h))
        }
    }

    /// Write all of `data` at the open file's position. A write Windows says it took only part
    /// of is carried on from where it stopped, so a short write is never reported as an old
    /// system error; only a write that takes nothing is an error.
    pub(crate) fn write(h: &Handle, data: &[u8]) -> std::io::Result<()> {
        let mut left = data;
        while !left.is_empty() {
            let mut done = 0u32;
            // SAFETY: `left` is `len` bytes; the count written goes only to `done`.
            if unsafe { WriteFile(h.0, left.as_ptr().cast(), left.len() as u32, &mut done, std::ptr::null_mut()) } == 0 {
                return Err(std::io::Error::last_os_error());
            }
            if done == 0 {
                return Err(std::io::Error::from(std::io::ErrorKind::WriteZero));
            }
            left = &left[done as usize..];
        }
        Ok(())
    }

    /// Make what was written reach the disk (not only Windows' cache).
    pub(crate) fn flush(h: &Handle) -> std::io::Result<()> {
        if unsafe { FlushFileBuffers(h.0 as isize) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Set the open file's length, at its current write position (`len` bytes from the start).
    pub(crate) fn set_end(h: &Handle, len: u64) -> std::io::Result<()> {
        let Ok(len) = i64::try_from(len) else { return Err(std::io::Error::other("a file this long can't be shortened")) };
        if unsafe { SetFilePointerEx(h.0, len, std::ptr::null_mut(), 0) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        if unsafe { SetEndOfFile(h.0) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// The file itself for an edit: its data and attributes, not shared for deleting, so nobody
    /// can rename, replace or remove it (nor a folder above it) while Sprawl holds it. Others
    /// may still read and write it, as SQLite does while the file is edited. Links are not
    /// followed and cloud files are not downloaded.
    pub(super) fn open_held(p: &Path) -> std::io::Result<(Handle, Info)> {
        const FILE_READ_DATA: u32 = 0x1;
        const READ_ATTRIBUTES: u32 = 0x80;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const OPEN_EXISTING: u32 = 3;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const OPEN_NO_RECALL: u32 = 0x0010_0000;
        let w = wide(p);
        let h = unsafe { CreateFileW(w.as_ptr(), FILE_READ_DATA | READ_ATTRIBUTES | SYNCHRONIZE, 0x1 | 0x2, std::ptr::null_mut(), OPEN_EXISTING, BACKUP_SEMANTICS | OPEN_REPARSE_POINT | OPEN_NO_RECALL, std::ptr::null_mut()) };
        if h as isize == -1 {
            return Err(std::io::Error::last_os_error());
        }
        let h = Handle(h);
        let info = info(&h)?;
        Ok((h, info))
    }

    /// The opened file as a `std::fs::File`, which must never be dropped while the handle lives
    /// (the caller keeps it in a `ManuallyDrop`): closing it is the handle's to do.
    pub(super) fn as_file(h: &Handle) -> std::fs::File {
        use std::os::windows::io::FromRawHandle;
        // SAFETY: the handle is owned by `h` and outlives the File; the caller never drops it.
        unsafe { std::fs::File::from_raw_handle(h.0) }
    }

    fn open_with(p: &Path, share: u32) -> std::io::Result<(Handle, Info)> {
        const DELETE: u32 = 0x0001_0000;
        const READ_ATTRIBUTES: u32 = 0x80;
        const WRITE_ATTRIBUTES: u32 = 0x100;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const OPEN_EXISTING: u32 = 3;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let w = wide(p);
        let h = unsafe { CreateFileW(w.as_ptr(), DELETE | READ_ATTRIBUTES | WRITE_ATTRIBUTES | SYNCHRONIZE, share, std::ptr::null_mut(), OPEN_EXISTING, BACKUP_SEMANTICS | OPEN_REPARSE_POINT, std::ptr::null_mut()) };
        if h as isize == -1 {
            return Err(std::io::Error::last_os_error());
        }
        let h = Handle(h);
        let info = info(&h)?;
        Ok((h, info))
    }

    pub(crate) fn info(h: &Handle) -> std::io::Result<Info> {
        #[cfg(test)]
        note_mode();
        let mut b = ByHandle::default();
        if unsafe { GetFileInformationByHandle(h.0, &mut b) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut tag = [0u32; 2];
        if b.attrs & super::REPARSE != 0 && unsafe { GetFileInformationByHandleEx(h.0, 9, tag.as_mut_ptr().cast(), 8) } == 0 {
            // Unknown is not evidence of a name-surrogate link: recycling must refuse it.
            tag[1] = 0;
        }
        let ft = |t: [u32; 2]| ((t[1] as u64) << 32 | t[0] as u64) as i64;
        let (mut created, mut newest) = (ft(b.created), ft(b.written));
        let mut written = ft(b.written);
        let mut basic = Basic { created: 0, accessed: 0, written: 0, changed: 0, attrs: 0 };
        if unsafe { GetFileInformationByHandleEx(h.0, 0, (&mut basic as *mut Basic).cast(), std::mem::size_of::<Basic>() as u32) } != 0 {
            created = created.max(basic.created);
            written = written.max(basic.written);
            newest = newest.max(basic.written).max(basic.changed);
        }
        let id = (b.index_high as u64) << 32 | b.index_low as u64;
        // FILE_ID_INFO: the volume's serial, then the 128-bit id, its low half first
        let mut full = [0u64; 3];
        let (volume, id_exact) = if unsafe { GetFileInformationByHandleEx(h.0, 18, full.as_mut_ptr().cast(), 24) } != 0 {
            (Some(full[0]), full[1] == id && full[2] == 0)
        } else {
            (None, false)
        };
        Ok(Info { attrs: b.attrs, tag: tag[1], size: (b.size_high as u64) << 32 | b.size_low as u64, links: b.links, created, newest, written, id, volume, id_exact })
    }

    // Borrow the File's handle only for the synchronous call; ownership remains with File.
    fn borrowed(file: &std::fs::File) -> std::mem::ManuallyDrop<Handle> {
        use std::os::windows::io::AsRawHandle;
        std::mem::ManuallyDrop::new(Handle(file.as_raw_handle().cast()))
    }

    pub(super) fn file_info(file: &std::fs::File) -> std::io::Result<Info> { info(&borrowed(file)) }
    pub(super) fn rename_file(file: &std::fs::File, to: &Path) -> std::io::Result<()> { rename(&borrowed(file), to) }
    pub(super) fn delete_file(file: &std::fs::File) -> std::io::Result<()> { delete(&borrowed(file)) }

    /// Mark the open file to be deleted when its last handle closes (`yes`), or call that off.
    /// Not the POSIX kind: the name stays until then, and the mark can be undone. A read-only
    /// file too (FileDispositionInfoEx, ignoring the read-only attribute).
    pub(super) fn delete_on_close_readonly(file: &std::fs::File, yes: bool) -> std::io::Result<()> {
        const DELETE: u32 = 0x1;
        const IGNORE_READONLY_ATTRIBUTE: u32 = 0x10;
        let flags: u32 = if yes { DELETE | IGNORE_READONLY_ATTRIBUTE } else { 0 };
        // SAFETY: FILE_DISPOSITION_INFO_EX is one u32; class 21 is FileDispositionInfoEx.
        if unsafe { SetFileInformationByHandle(borrowed(file).0, 21, (&flags as *const u32).cast(), 4) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Who owns the open file and who may do what with it, as one SDDL text (owner, group and
    /// the DACL). A hard link shares all of it between the two names, so a copy and the file
    /// it would link to must read the same here (Fable P3-7).
    pub(super) fn security(file: &std::fs::File) -> std::io::Result<String> {
        const SE_FILE_OBJECT: i32 = 1;
        const OWNER_GROUP_DACL: u32 = 0x1 | 0x2 | 0x4;
        const SDDL_REVISION_1: u32 = 1;
        let mut descriptor: *mut c_void = std::ptr::null_mut();
        // SAFETY: the handle is borrowed for the call; only `descriptor` is written, and it
        // owns the other four pointers, so freeing it frees them all.
        let e = unsafe {
            GetSecurityInfo(
                borrowed(file).0,
                SE_FILE_OBJECT,
                OWNER_GROUP_DACL,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut descriptor,
            )
        };
        if e != 0 {
            return Err(std::io::Error::from_raw_os_error(e as i32));
        }
        if descriptor.is_null() {
            return Err(std::io::Error::other("Windows returned no security descriptor"));
        }
        let mut text: *mut u16 = std::ptr::null_mut();
        let mut len = 0u32;
        // SAFETY: `descriptor` is a self-relative security descriptor from the call above.
        let ok = unsafe { ConvertSecurityDescriptorToStringSecurityDescriptorW(descriptor, SDDL_REVISION_1, OWNER_GROUP_DACL, &mut text, &mut len) } != 0;
        let out = if ok && !text.is_null() {
            // SAFETY: `len` is the size of the buffer in UTF-16 units, the NUL included, so the
            // text itself is one shorter.
            let n = (len as usize).saturating_sub(1);
            Ok(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, n) }))
        } else {
            Err(std::io::Error::last_os_error())
        };
        // SAFETY: both come from Windows and are freed once.
        unsafe {
            if !text.is_null() {
                LocalFree(text.cast());
            }
            LocalFree(descriptor);
        }
        out
    }

    /// Set the open file's attributes (FILE_BASIC_INFO with its times left as they are); the
    /// handle needs FILE_WRITE_ATTRIBUTES.
    pub(super) fn set_attributes(file: &std::fs::File, attrs: u32) -> std::io::Result<()> {
        // four times (0: unchanged), the attributes, padding
        let mut info = [0u64; 5];
        info[4] = if attrs == 0 { 0x80 } else { attrs as u64 };
        // SAFETY: 40 bytes, class 0 (FileBasicInfo).
        if unsafe { SetFileInformationByHandle(borrowed(file).0, 0, info.as_ptr().cast(), 40) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// The open file's named data streams (`:name:$DATA`) and their sizes, through its handle;
    /// the unnamed main stream is left out.
    pub(super) fn named_streams(file: &std::fs::File) -> std::io::Result<Vec<(String, u64)>> {
        const FILE_STREAM_INFO: i32 = 7;
        const MORE_DATA: i32 = 234;
        let h = borrowed(file);
        let mut buf = vec![0u64; 512];
        loop {
            if unsafe { GetFileInformationByHandleEx(h.0, FILE_STREAM_INFO, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32) } != 0 { break; }
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() != Some(MORE_DATA) || buf.len() >= 1 << 17 { return Err(e); }
            buf.resize(buf.len() * 4, 0);
        }
        // FILE_STREAM_INFO: NextEntryOffset u32, StreamNameLength u32 (bytes), StreamSize i64,
        // StreamAllocationSize i64, StreamName [u16]
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, buf.len() * 8) };
        let (mut at, mut out) = (0usize, Vec::new());
        loop {
            let field = |o: usize, n: usize| bytes.get(at + o..at + o + n).ok_or_else(|| std::io::Error::other("malformed stream list"));
            let next = u32::from_le_bytes(field(0, 4)?.try_into().unwrap()) as usize;
            let len = u32::from_le_bytes(field(4, 4)?.try_into().unwrap()) as usize;
            let size = i64::from_le_bytes(field(8, 8)?.try_into().unwrap());
            let name: Vec<u16> = field(24, len)?.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
            let name = String::from_utf16(&name).map_err(|_| std::io::Error::other("a stream name isn't valid text"))?;
            if name != "::$DATA" {
                out.push((name, u64::try_from(size).map_err(|_| std::io::Error::other("malformed stream size"))?));
            }
            if next == 0 { break; }
            at += next;
        }
        Ok(out)
    }

    /// Tests: all four times of the item at `p` (a file, a folder or a link itself) set to `t`, a
    /// FILETIME; the change time too, which std can't set.
    #[cfg(test)]
    pub(crate) fn set_times(p: &Path, t: i64) -> std::io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_WRITE_ATTRIBUTES; FILE_FLAG_BACKUP_SEMANTICS (a folder opens too),
        // FILE_FLAG_OPEN_REPARSE_POINT (a link itself)
        let f = std::fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000 | 0x0020_0000).open(p)?;
        let basic = Basic { created: t, accessed: t, written: t, changed: t, attrs: 0 };
        if unsafe { SetFileInformationByHandle(borrowed(&f).0, 0, (&basic as *const Basic).cast(), std::mem::size_of::<Basic>() as u32) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Tests: a reparse point that isn't a link (no name-surrogate bit) on the folder at `p`,
    /// which may hold items (the directory bit, as a cloud folder's tag has). No filter owns the
    /// tag; it is taken off again when the [`TestReparse`] returned is dropped.
    #[cfg(test)]
    pub(crate) fn set_test_reparse(p: &Path) -> std::io::Result<TestReparse> {
        test_reparse(p, 0x0009_00A4, 4)?;
        Ok(TestReparse(p.to_path_buf()))
    }

    /// Tests: the tag [`set_test_reparse`] put on a folder, taken off when this is dropped, also
    /// when the test panics first, so the fixture folder is left easy to delete.
    #[cfg(test)]
    #[must_use = "the tag comes off as soon as this is dropped"]
    pub(crate) struct TestReparse(PathBuf);

    #[cfg(test)]
    impl Drop for TestReparse {
        fn drop(&mut self) {
            // the folder may be gone (a run deleted it): nothing left to take the tag off; any
            // other failure leaves a fixture folder with a tag no filter owns, so it is said
            if let Err(e) = test_reparse(&self.0, 0x0009_00AC, 0) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("the test reparse tag on {} couldn't be taken off: {e}", self.0.display());
                }
            }
        }
    }

    /// FSCTL_SET_REPARSE_POINT or FSCTL_DELETE_REPARSE_POINT with a REPARSE_GUID_DATA_BUFFER:
    /// a third party's tag, a fixed GUID, `data` bytes of data.
    #[cfg(test)]
    fn test_reparse(p: &Path, code: u32, data: u16) -> std::io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        const TAG: u32 = 0x1000_1234;
        // GENERIC_WRITE; FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT
        let f = std::fs::OpenOptions::new().access_mode(0x4000_0000).custom_flags(0x0200_0000 | 0x0020_0000).open(p)?;
        let mut b = [0u8; 28];
        b[..4].copy_from_slice(&TAG.to_le_bytes());
        b[4..6].copy_from_slice(&data.to_le_bytes());
        b[8..24].copy_from_slice(&[0x5a; 16]);
        let len = 24 + u32::from(data);
        let mut got = 0u32;
        // SAFETY: `b` holds `len` bytes; nothing is written back.
        if unsafe { DeviceIoControl(borrowed(&f).0, code, b.as_ptr().cast(), len, std::ptr::null_mut(), 0, &mut got, std::ptr::null_mut()) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Delete exactly the opened item (an empty folder, a file, a link), read-only or not.
    pub(crate) fn delete(h: &Handle) -> std::io::Result<()> {
        let first = match mark_posix_delete(h) {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        // 87 (an older Windows, or a volume without it): clear read-only, then delete on close
        if first.raw_os_error() != Some(87) && first.raw_os_error() != Some(1) {
            return Err(first);
        }
        let mut b = ByHandle::default();
        if unsafe { GetFileInformationByHandle(h.0, &mut b) } != 0 && b.attrs & 0x1 != 0 {
            let a = b.attrs & !0x1;
            let basic = Basic { created: 0, accessed: 0, written: 0, changed: 0, attrs: if a == 0 { 0x80 } else { a } };
            unsafe { SetFileInformationByHandle(h.0, 0, (&basic as *const Basic).cast(), std::mem::size_of::<Basic>() as u32) };
        }
        let yes: u8 = 1;
        if unsafe { SetFileInformationByHandle(h.0, 4, (&yes as *const u8).cast(), 1) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Mark for POSIX unlink. The caller must keep writer-excluding handles until this
    /// delete handle has closed and the name is out of the namespace.
    pub(crate) fn mark_posix_delete(h: &Handle) -> std::io::Result<()> {
        // FileDispositionInfoEx, DELETE | POSIX_SEMANTICS | IGNORE_READONLY_ATTRIBUTE.
        let flags: u32 = 0x1 | 0x2 | 0x10;
        if unsafe { SetFileInformationByHandle(h.0, 21, (&flags as *const u32).cast(), 4) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Move the opened item to `to` (same volume), never over something already there.
    pub(crate) fn rename(h: &Handle, to: &Path) -> std::io::Result<()> {
        // FILE_RENAME_INFO: flags (4), padding, root handle (pointer), name length (4), name
        let name: Vec<u16> = std::ffi::OsStr::new(&format!(r"\??\{}", to.display())).encode_wide().collect();
        let head = 8 + std::mem::size_of::<usize>() + 4;
        let size = head + name.len() * 2 + 2;
        let mut buf = vec![0u64; size.div_ceil(8)];
        let bytes: &mut [u8] = unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast(), buf.len() * 8) };
        // ReplaceIfExists stays 0, RootDirectory null
        bytes[8 + std::mem::size_of::<usize>()..head].copy_from_slice(&((name.len() * 2) as u32).to_le_bytes());
        for (k, c) in name.iter().enumerate() {
            bytes[head + 2 * k..head + 2 * k + 2].copy_from_slice(&c.to_le_bytes());
        }
        if unsafe { SetFileInformationByHandle(h.0, 3, buf.as_ptr().cast(), size as u32) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Mark the opened item to be deleted when its handle closes (`on`), or take the mark back.
    /// Not POSIX semantics: the name stays until the handle closes, so the mark can be undone.
    pub(crate) fn mark_delete(h: &Handle, on: bool) -> std::io::Result<()> {
        // FILE_DISPOSITION_INFO_EX: DELETE and IGNORE_READONLY, or DO_NOT_DELETE (0)
        let flags: u32 = if on { 0x1 | 0x10 } else { 0 };
        if unsafe { SetFileInformationByHandle(h.0, 21, (&flags as *const u32).cast(), 4) } != 0 {
            return Ok(());
        }
        let first = std::io::Error::last_os_error();
        if first.raw_os_error() != Some(87) && first.raw_os_error() != Some(1) {
            return Err(first);
        }
        // an older Windows: FILE_DISPOSITION_INFO (a read-only file can't be marked this way)
        let yes: u8 = on.into();
        if unsafe { SetFileInformationByHandle(h.0, 4, (&yes as *const u8).cast(), 1) } != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Where the opened item really is.
    pub(crate) fn final_path(h: &Handle) -> Option<PathBuf> {
        let mut buf = vec![0u16; 1024];
        loop {
            let n = unsafe { GetFinalPathNameByHandleW(h.0, buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
            if n == 0 {
                return None;
            }
            if n < buf.len() {
                return Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
            }
            buf.resize(n + 1, 0);
        }
    }

}

pub(crate) fn system_dir() -> Option<PathBuf> {
    let mut buf = [0u16; 520];
    let n = unsafe { win::GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (n > 0 && n < buf.len()).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

/// Inbox programs directly in the system directory. Other tool installations require the
/// existing explicit administrator lockout override; broad folder ancestry isn't trust.
fn system_roots() -> Vec<PathBuf> {
    system_dir().into_iter().collect()
}

fn system_command(command: &str, sys: &Path) -> String {
    if let Some(rest) = command.strip_prefix("Start-Process cleanmgr ") {
        return format!("Start-Process {} {rest}", crate::rules::ps_quote(&sys.join("cleanmgr.exe").display().to_string()));
    }
    for (prefix, file) in [("DISM ", "Dism.exe"), ("compact.exe ", "compact.exe"), ("wsl.exe ", "wsl.exe")] {
        if let Some(rest) = command.strip_prefix(prefix) {
            return format!("& {} {rest}", crate::rules::ps_quote(&sys.join(file).display().to_string()));
        }
    }
    command.to_string()
}

/// Where PATH (with PATHEXT) finds `name`, as PowerShell would for a program.
fn on_path(name: &str) -> Option<PathBuf> {
    let exts: Vec<String> = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into()).split(';').filter(|e| !e.is_empty()).map(str::to_string).collect();
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if Path::new(name).extension().is_some() && dir.join(name).is_file() {
            return Some(dir.join(name));
        }
        for e in &exts {
            let p = dir.join(format!("{name}{e}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Whether a built-in tool command may run while Sprawl is elevated: every program it starts
/// must resolve to a folder only administrators can write to (a user-writable `npm.cmd` would
/// run as administrator). PowerShell's own commands (`Verb-Noun`) are fine; their modules are
/// limited to the system's folders when the command runs.
pub(crate) fn elevated_tool_ok(command: &str, resolve: &dyn Fn(&str) -> Option<PathBuf>, roots: &[PathBuf]) -> Result<(), String> {
    let program_ok = |p: &str| -> Result<(), String> {
        let Some(found) = resolve(p) else { return Err(format!("not run as administrator: {p} wasn't found")); };
        if !found.is_absolute() || found.components().any(|c| matches!(c, std::path::Component::ParentDir))
            || !found.parent().is_some_and(|parent| roots.iter().any(|r| same_path(parent, r))) {
            return Err(format!("not run as administrator: {p} is {}, outside the verified system program directory (your account can change other tool folders). Run from normal Sprawl.", found.display()));
        }
        Ok(())
    };
    if command.starts_with(crate::remedies::DETACH) {
        let line = command.lines().find_map(|l| l.strip_prefix("$p = ")).ok_or("not run as administrator: unverified multi-step command")?;
        let (path, _) = quoted(line).ok_or("not run as administrator: malformed disk path")?;
        if crate::remedies::detach_command(Path::new(&path)) != command {
            return Err("not run as administrator: detach command differs from the generated form".into());
        }
        let sys = system_dir().ok_or("Windows' system directory is unknown")?;
        return program_ok(&sys.join("diskpart.exe").display().to_string());
    }
    if command.starts_with(crate::remedies::SHRINK) {
        let line = command.lines().find_map(|l| l.strip_prefix("$p = ")).ok_or("not run as administrator: unverified multi-step command")?;
        let (path, rest) = quoted(line).ok_or("not run as administrator: malformed shrink path")?;
        if !rest.trim().is_empty() || ![false, true].into_iter().any(|docker| crate::remedies::shrink_command(Path::new(&path), docker) == command) {
            return Err("not run as administrator: shrink command differs from the generated form".into());
        }
        let sys = system_dir().ok_or("Windows' system directory is unknown")?;
        for name in ["wsl.exe", "diskpart.exe"] { program_ok(&sys.join(name).display().to_string())?; }
        return Ok(());
    }
    let lines: Vec<_> = command.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    if lines.len() != 1 { return Err("not run as administrator: empty or unverified multi-step command".into()); }
    let line = lines[0];
    // Only one simple invocation. Quoted path punctuation is data; unquoted control syntax
    // must not hide a later program from the elevated gate.
    let mut chars = line.char_indices().peekable();
    let mut quote = None;
    let mut end = line.len();
    while let Some((i, c)) = chars.next() {
        match quote {
            Some(q) if c == q => {
                if chars.peek().is_some_and(|(_, next)| *next == q) { chars.next(); }
                else { quote = None; }
            },
            Some('"') if c == '$' && chars.peek().is_some_and(|(_, next)| *next == '(') => return Err("not run as administrator: nested command expression".into()),
            Some('"') if c == '`' => { chars.next(); },
            Some(_) => {},
            None if c == '#' => { end = i; break; },
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c == '&' && i == 0 => {},
            None if matches!(c, ';' | '|' | '&' | '{' | '}' | '(' | ')' | '`') => return Err("not run as administrator: unverified compound command".into()),
            _ => {},
        }
    }
    if quote.is_some() { return Err("not run as administrator: unterminated quoted argument".into()); }
    let body = line[..end].trim();
    let (first, rest) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
    if first == "&" || first.eq_ignore_ascii_case("Start-Process") {
        let rest = rest.trim_start();
        let program = if let Some((p, _)) = quoted(rest) { p }
            else if let Some(rest) = rest.strip_prefix('"') {
                let p = rest.split_once('"').map(|(p, _)| p).ok_or("not run as administrator: malformed program")?;
                if p.contains(['$', '`']) { return Err("not run as administrator: computed program".into()); }
                p.to_string()
            } else { rest.split_whitespace().next().ok_or("not run as administrator: no program named")?.to_string() };
        return program_ok(&program);
    }
    if ["Delete-DeliveryOptimizationCache", "Write-Output", "Write-Host", "exit", "throw"].iter().any(|c| first.eq_ignore_ascii_case(c)) { return Ok(()); }
    program_ok(first)
}
/// Why a built-in tool command won't run from this Sprawl: it is elevated and the command starts
/// a program from a folder the user can change (see [`elevated_tool_ok`]). None when it runs.
pub fn elevated_refusal(command: &str) -> Option<String> {
    match checked_tool_elevation(sprawl_core::elevation()) {
        Ok(elevated) => refusal_unless_allowed(elevated_risk_at(command, elevated), crate::ELEVATED_USER_TOOLS.load(Ordering::Relaxed)),
        Err(error) => Some(error),
    }
}

fn checked_tool_elevation(status: std::io::Result<bool>) -> Result<bool, String> {
    status.map_err(|_| "Windows could not establish this process's elevation; no owner command will run.".into())
}

/// Why `command` would not be run as administrator (see [`elevated_tool_ok`]): None when Sprawl
/// isn't elevated or the command's programs are in system folders.
pub fn elevated_risk(command: &str) -> Option<String> {
    match checked_tool_elevation(sprawl_core::elevation()) {
        Ok(elevated) => elevated_risk_at(command, elevated),
        Err(error) => Some(error),
    }
}

fn elevated_risk_at(command: &str, elevated: bool) -> Option<String> {
    if !elevated {
        return None;
    }
    let Some(sys) = system_dir() else { return Some("Windows' system folder could not be established, so this elevated command cannot be checked.".into()); };
    let command = system_command(command, &sys);
    elevated_tool_ok(&command, &|name| {
        if Path::new(name).is_absolute() { return Some(PathBuf::from(name)); }
        let sys = system_dir()?;
        for candidate in [sys.join(name), sys.join(format!("{name}.exe"))] {
            if candidate.is_file() { return Some(candidate); }
        }
        on_path(name)
    }, &system_roots()).err()
}

/// The risk stops the command unless the user allowed it (Settings > Scanning, yes this session).
fn refusal_unless_allowed(risk: Option<String>, allowed: bool) -> Option<String> {
    risk.filter(|_| !allowed).map(|r| format!("{r} You can allow it in Settings > Scanning."))
}

/// PowerShell's -EncodedCommand form: base64 of the UTF-16 text.
fn encoded(s: &str) -> String {
    const B: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let mut out = String::with_capacity(bytes.len() / 3 * 4 + 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            out.push(if i <= c.len() { B[(n >> shift & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// A built-in tool command, by Windows PowerShell without a window, from System32 (so no tool
/// reads settings from the folder Sprawl started in); its last lines of output are kept. The
/// tool and anything it starts run in a job, so Stop (or closing Sprawl) ends all of them.
#[cfg(test)]
fn tool(command: &str, stop: &AtomicBool, o: &mut Outcome) {
    tool_with(command, stop, o, &[], ToolPins::default());
}

/// Uncompress only these exact targets, already pinned by the in-place remedy.
/// It cannot use the generic external cleanup branch or pass an arbitrary command.
pub(crate) fn uncompress_batch(pinned: Vec<sprawl_core::local::Directory>, directories: bool) -> Outcome {
    let mut out = Outcome::default();
    let Some(first) = pinned.first() else { return out; };
    if let Err(e) = crate::require_write() {
        out.problem(&first.path, e);
        return out;
    }
    let args = pinned.iter().map(|p| crate::rules::ps_quote(&p.path.display().to_string())).collect::<Vec<_>>().join(" ");
    let command = format!("compact.exe /u /a /i /q {}{args}", if directories { "" } else { "/exe " });
    tool_with(&command, &AtomicBool::new(false), &mut out, &[], ToolPins::hold(pinned));
    out
}

/// The most output a tool's answer is read whole up to.
const TOOL_OUTPUT: usize = 1 << 20;

enum ToolRun {
    NotStarted,
    Started(Option<String>),
}

impl ToolRun {
    fn output(self) -> Option<String> {
        match self {
            Self::NotStarted => None,
            Self::Started(output) => output,
        }
    }
}

/// [`tool`], with `env` set for it. Its whole output (each line as the tool wrote it, never
/// wrapped) when that was read completely and is at most [`TOOL_OUTPUT`]; None when it was
/// longer, a read failed, or the run was stopped.
fn tool_with(command: &str, stop: &AtomicBool, o: &mut Outcome, env: &[(&str, &std::ffi::OsStr)], pins: ToolPins) -> Option<String> {
    tool_with_limit(command, stop, o, env, pins, Duration::from_secs(3600)).output()
}

/// The time a tool command may take before it is ended: an hour, as DISM can run long. The
/// free-space wipe has its own, longer one ([`run_tool`]).
fn tool_with_limit(command: &str, stop: &AtomicBool, o: &mut Outcome, env: &[(&str, &std::ffi::OsStr)], pins: ToolPins, limit: Duration) -> ToolRun {
    let Some(sys) = system_dir() else { o.problem(Path::new(command), "Windows' System32 folder wasn't found"); return ToolRun::NotStarted };
    let command = system_command(command, &sys);
    let command = command.as_str();
    let elevated = match checked_tool_elevation(sprawl_core::elevation()) {
        Ok(elevated) => elevated,
        Err(error) => { o.problem(Path::new(command), error); return ToolRun::NotStarted }
    };
    if let Some(why) = refusal_unless_allowed(elevated_risk_at(command, elevated), crate::ELEVATED_USER_TOOLS.load(Ordering::Relaxed)) {
        o.problem(Path::new(command), why);
        return ToolRun::NotStarted;
    }
    run_powershell(command, &sys, elevated, stop, o, env, pins, limit)
}

/// The only cipher launch: native (no shell). The direct system route verifies its binding
/// here, at dispatch, rather than relying on the review-time check.
pub(crate) fn run_wipe_cipher(args: impl FnOnce() -> std::io::Result<String>, stop: &AtomicBool, pins: ToolPins, share: &[&std::fs::File]) -> Outcome {
    let mut o = Outcome::default();
    let path = Path::new("cipher");
    if stop.load(Ordering::Relaxed) { o.stopped = true; return o; }
    if !matches!(sprawl_core::elevation(), Ok(true)) {
        o.problem(path, "not started: an administrator Sprawl is required");
        return o;
    }
    let Some(sys) = system_dir() else { o.problem(path, "not started: Windows' System32 wasn't found"); return o };
    let start = tool_job::environment(false, &[("PATH", sys.as_os_str())]).and_then(|env| {
        let args = args()?;
        tool_job::Running::start_native(&sys.join("cipher.exe"), &args, &sys, &env, pins, share)
    });
    match start {
        Ok(child) => { wait_output(child, "cipher", Duration::from_secs(7 * 86_400), stop, &mut o, None); }
        Err(e) => o.problem(path, format!("not started in a stoppable job: {e}")),
    }
    o
}

/// The run itself, once [`tool_with`] has let `command` through: see there.
fn run_powershell(command: &str, sys: &Path, elevated: bool, stop: &AtomicBool, o: &mut Outcome, env: &[(&str, &std::ffi::OsStr)], pins: ToolPins, limit: Duration) -> ToolRun {
    use std::ffi::OsStr;
    if stop.load(Ordering::Relaxed) { o.stopped = true; return ToolRun::NotStarted; }
    let ps = sys.join(r"WindowsPowerShell\v1.0\powershell.exe");
    // the command on lines of its own (a trailing comment can't swallow the rest), its exit code
    // kept, and the output in UTF-8
    // A program's text on stderr is not a failure; any other error (not found, a cmdlet's) is.
    let shrink = command.starts_with(crate::remedies::SHRINK).then(ShrinkSignals::default);
    // Only the generated script can write the reserved records directly. Never interpret
    // output from WSL, diskpart or a cmdlet as an attachment record.
    let line = if shrink.is_some() { r#""$l".Replace([string][char]30, '')"# } else { r#""$l""# };
    let script = format!(
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8\n$Error.Clear()\n$o = & {{\n{command}\n}} 2>&1; $c = $LASTEXITCODE\nforeach ($l in @($o)) {{ [Console]::Out.WriteLine({line}) }}\n\
         $bad = @($Error | Where-Object {{ \"$($_.FullyQualifiedErrorId)\" -notlike 'NativeCommandError*' }})\n\
         if ($c) {{ exit $c }} elseif ($bad.Count) {{ exit 1 }}"
    );
    let args = format!("-NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {}", encoded(&script));
    let mut env = env.to_vec();
    let modules = sys.join(r"WindowsPowerShell\v1.0\Modules");
    if elevated {
        // no PowerShell module from the user's own folders loads into an elevated run
        env.push(("PSModulePath", modules.as_os_str()));
        if !crate::ELEVATED_USER_TOOLS.load(Ordering::Relaxed) {
            env.extend([("PATH", sys.as_os_str()), ("PATHEXT", OsStr::new(".EXE;.COM"))]);
        }
    }
    // GIT_COMMON_DIR, GIT_OBJECT_DIRECTORY, injected configs, and other inherited
    // Git overrides can redirect maintenance outside the reviewed repository.
    let child = match tool_job::environment(command.starts_with("git "), &env)
        .and_then(|env| tool_job::Running::start(&ps, &args, sys, &env, pins)) {
        Ok(c) => c,
        Err(e) => { o.problem(Path::new(command), format!("not started in a stoppable job: {e}")); return ToolRun::NotStarted }
    };
    ToolRun::Started(wait_output(child, command, limit, stop, o, shrink))
}

fn wait_output(child: tool_job::Running, command: &str, limit: Duration, stop: &AtomicBool, o: &mut Outcome, mut shrink: Option<ShrinkSignals>) -> Option<String> {
    let mut keep = Vec::new();
    let mut cut = false;
    let end = child.wait(limit, || stop.load(Ordering::Relaxed), |chunk| {
        if let Some(signals) = &mut shrink { signals.read(chunk); }
        keep.extend_from_slice(chunk);
        if keep.len() > TOOL_OUTPUT {
            cut = true;
            if keep.len() > 2 * TOOL_OUTPUT { keep.drain(..keep.len() - TOOL_OUTPUT); }
        }
    });
    if let Some(signals) = shrink {
        o.shrink_attachment = signals.attached;
        if o.shrink_attachment == Some(ShrinkAttachment::Attached)
            && (end.truncated || end.problems.iter().any(|p| p.starts_with("couldn't read tool output"))) {
            // The dismount-start record might have been in the output we couldn't read.
            o.shrink_attachment = Some(ShrinkAttachment::Dismounting);
        }
    }
    finish_tool(command, o, limit, end, keep, cut)
}

/// Observe complete control lines before the normal output limit can drop them. The script
/// writes them directly to the pipe instead of waiting for PowerShell's buffered answer.
#[derive(Default)]
struct ShrinkSignals {
    line: Vec<u8>,
    overlong: bool,
    attached: Option<ShrinkAttachment>,
}

impl ShrinkSignals {
    fn read(&mut self, bytes: &[u8]) {
        use crate::remedies::{SHRINK_ATTACHED, SHRINK_DISMOUNTING, SHRINK_DETACHED};
        use ShrinkAttachment::*;
        for segment in bytes.split_inclusive(|b| *b == b'\n') {
            let complete = segment.ends_with(b"\n");
            let part = if complete { &segment[..segment.len() - 1] } else { segment };
            self.overlong |= self.line.len() + part.len() > 32;
            if !self.overlong { self.line.extend_from_slice(part); }
            if complete {
                if !self.overlong {
                    let line = self.line.strip_suffix(b"\r").unwrap_or(&self.line);
                    if let Some(signal) = line.strip_prefix(b"\x1e") {
                        self.attached = match self.attached {
                            None if signal == SHRINK_ATTACHED.as_bytes() => Some(Attached),
                            Some(Attached) if signal == SHRINK_DISMOUNTING.as_bytes() => Some(Dismounting),
                            Some(Dismounting) if signal == SHRINK_DETACHED.as_bytes() => Some(Detached),
                            other => other,
                        };
                    }
                }
                self.line.clear();
                self.overlong = false;
            }
        }
    }
}

/// The limit a tool had, in words: days from two days, hours from an hour, else whole minutes
/// or seconds, with "1 hour" and not "1 hours".
fn limit_words(secs: u64) -> String {
    let (n, unit) = if secs >= 48 * 3600 {
        (secs / 86_400, "day")
    } else if secs >= 3600 {
        (secs / 3600, "hour")
    } else if secs >= 60 && secs % 60 == 0 {
        (secs / 60, "minute")
    } else {
        (secs.max(1), "second")
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

fn finish_tool(command: &str, o: &mut Outcome, limit: Duration, end: tool_job::End, keep: Vec<u8>, cut: bool) -> Option<String> {
    use tool_job::Status;
    let path = Path::new(command);
    o.stopped |= matches!(end.status, Status::Stopped);
    o.timed_out |= matches!(end.status, Status::TimedOut);
    o.tool_unconfirmed |= end.unconfirmed;
    o.tool_interrupted |= end.interrupted;
    let failed = !end.problems.is_empty();
    for problem in end.problems { o.problem(path, problem); }
    let text = String::from_utf8_lossy(&keep).into_owned();
    let lines: Vec<String> = text.lines().map(str::trim_end)
        .filter(|l| !l.is_empty() && !(command.starts_with(crate::remedies::SHRINK) && l.starts_with('\x1e')))
        .map(|l| crate::llm::clip(l.to_string(), 200)).collect();
    o.output = lines[lines.len().saturating_sub(12)..].to_vec();
    if o.timed_out {
        let allowed = limit_words(limit.as_secs());
        let ended = if end.unconfirmed { "" } else { " and was ended" };
        o.problem(path, format!("ran past the {allowed} Sprawl allows{ended}"));
    }
    if let Status::Exited(c) = end.status {
        if c != 0 { o.problem(Path::new(command.split_whitespace().next().unwrap_or(command)), format!("ended with code {c}")); }
    }
    (!cut && !end.truncated && !failed && !end.unconfirmed && matches!(end.status, Status::Exited(0))).then_some(text)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn an_unconfirmed_timeout_records_the_limit_without_a_stale_end_status() {
        let mut out = Outcome::default();
        let end = tool_job::End {
            status: tool_job::Status::TimedOut, unconfirmed: true, interrupted: true, problems: Vec::new(), truncated: false,
        };
        finish_tool("cipher", &mut out, Duration::from_secs(7 * 86_400), end, Vec::new(), false);
        assert!(out.timed_out && out.tool_unconfirmed);
        assert_eq!(out.problems, ["cipher: ran past the 7 days Sprawl allows"]);
    }

    #[test]
    fn shrink_tool_requires_a_durable_unlocked_recovery_record() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-shrink-durable").unwrap();
        let record = dir.path().join("shrink-attached.txt");
        let disk = dir.path().join("fixture.vhdx");
        std::fs::write(&record, disk.to_str().unwrap()).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&record).unwrap();
        let mut refused = Outcome::default();
        run_recorded_shrink(&disk, &mut refused, || crate::remedies::prepare_shrink_at(&record, &disk),
            |_, _| panic!("a failed record must prevent launch"));
        assert!(refused.problems[0].contains("couldn't save its recovery record"));
        drop(held);
        std::fs::remove_file(&record).unwrap();
        let mut held_by_job = None;
        let mut pending = Outcome::default();
        let prepare = || crate::remedies::prepare_shrink_at(&record, &disk);
        run_recorded_shrink(&disk, &mut pending, prepare, |o, pins| {
            assert!(record.is_file(), "the tool must see a newly published record");
            assert!(std::fs::File::open(&record).is_err(), "the record must stay held during launch");
            held_by_job = Some(pins);
            o.shrink_attachment = Some(ShrinkAttachment::Detached);
            ToolRun::Started(None)
        });
        assert!(pending.problems.is_empty());
        assert!(prepare().is_err(), "another run must wait for the job to release its pin");
        drop(held_by_job);
        assert_eq!(std::fs::read_to_string(&record).unwrap(), disk.to_str().unwrap());

        let mut finished = Outcome::default();
        run_recorded_shrink(&disk, &mut finished, prepare, |o, _| {
            o.shrink_attachment = Some(ShrinkAttachment::Detached);
            ToolRun::Started(None)
        });
        assert!(finished.problems.is_empty() && !record.exists());
    }

    #[test]
    fn a_started_shrink_with_no_attachment_signal_preserves_its_fresh_record() {
        let dir = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-shrink-silent-exit").unwrap();
        let record = dir.path().join("shrink-attached.txt");
        let disk = dir.path().join("fixture.vhdx");
        let prepare = || crate::remedies::prepare_shrink_at(&record, &disk);
        let mut out = Outcome::default();
        run_recorded_shrink(&disk, &mut out, prepare, |out, _| {
            finish_tool("fixture shrink", out, Duration::from_secs(1), tool_job::End {
                status: tool_job::Status::Exited(1), problems: Vec::new(), unconfirmed: false, truncated: false, interrupted: false,
            }, Vec::new(), false);
            ToolRun::Started(None)
        });
        assert!(out.shrink_attachment.is_none() && !out.problems.is_empty());
        assert_eq!(std::fs::read_to_string(&record).unwrap(), disk.to_str().unwrap());
        std::fs::remove_file(&record).unwrap();

        let mut refused = Outcome::default();
        run_recorded_shrink(&disk, &mut refused, prepare, |out, pins| {
            run_powershell("fixture", dir.path(), false, &AtomicBool::new(true), out, &[], pins, Duration::from_secs(1))
        });
        assert!(refused.stopped && !record.exists());
    }

    #[test]
    fn a_tools_limit_is_said_as_it_was_with_singular_and_plural() {
        for (secs, words) in [(1, "1 second"), (30, "30 seconds"), (60, "1 minute"), (300, "5 minutes"), (90, "90 seconds"), (3599, "3599 seconds"),
            (3600, "1 hour"), (7200, "2 hours"), (5400, "1 hour"), (47 * 3600, "47 hours"), (48 * 3600, "2 days"), (72 * 3600, "3 days")] {
            assert_eq!(limit_words(secs), words, "{secs}");
        }
    }

    use crate::rules::ps_quote;
    use crate::{Remedy, Risk, Source};

    /// A part bound to "missing" (the review that confirmed the run didn't hold it), or to what
    /// another kind of part shows, is held before anything of it is opened; unbound, a run is
    /// 1.0.16's. (The path is nowhere: a run that got past the hold would only find it gone.)
    #[test]
    fn a_part_bound_to_nothing_its_review_showed_is_held_first() {
        let nowhere = std::env::temp_dir().join(format!("sprawl-shown-{}", crate::store::nonce())).join("gone");
        let run = |action: &Action, shown: Option<&Shown>| run_shown(&nowhere, action, &Spare::default(), None, &AtomicBool::new(false), shown, &mut |_| {});
        let o = run(&Action::Remove, Some(&Shown::Missing));
        assert!(o.problems.len() == 1 && o.problems[0].contains("it wasn't in the review that confirmed this clean-up"), "{:?}", o.problems);
        let o = run(&Action::Remove, Some(&Shown::Rows(3)));
        assert!(o.problems[0].contains("what the review showed of it isn't what it is"), "{:?}", o.problems);
        for (action, shown) in [(Action::Set { part: "privacy.chrome/cookies".into(), files: vec![] }, Shown::Rows(1)), (Action::Edit { part: "privacy.firefox/history".into(), file: nowhere.clone(), rows: 1 }, Shown::Files(vec![])), (Action::Reg { part: "registry.explorer/runmru".into() }, Shown::Rows(1))] {
            assert_eq!(shown_refusal(&action, Some(&shown)), Some("left alone: what the review showed of it isn't what it is. Review it again"), "{action:?}");
        }
        assert_eq!(shown_refusal(&Action::Set { part: String::new(), files: vec![] }, Some(&Shown::Files(vec![]))), None);
        assert_eq!(shown_refusal(&Action::Edit { part: String::new(), file: nowhere.clone(), rows: 0 }, Some(&Shown::Rows(0))), None);
        assert_eq!(shown_refusal(&Action::Reg { part: String::new() }, Some(&Shown::Values(0))), None);
        // unbound: as before, it goes on to the item (here: gone)
        let o = run(&Action::Remove, None);
        assert!(o.problems.iter().all(|p| !p.contains("review")), "{:?}", o.problems);
    }

    #[test]
    fn recycle_never_falls_back_to_deleting_wof_cloud_or_unknown_reparse_files() {
        let mut info = win::Info { attrs: REPARSE, tag: 0x8000_0017, size: 99, links: 1, created: 0, newest: 0, written: 0, id: 0, volume: None, id_exact: false };
        assert!(recycling_refused(&info), "WOF is ordinary data, not a disposable link");
        info.tag = 0;
        assert!(recycling_refused(&info), "an unknown tag must stay");
        info.tag = 0xA000_000C;
        assert!(!recycling_refused(&info), "a known symlink is removed only as the link itself");
        info.attrs |= 0x0040_0000;
        assert!(recycling_refused(&info), "a cloud object must stay");
        info.attrs = sprawl_core::attr::COMPRESSED;
        assert!(!recycling_refused(&info), "plain NTFS compression can be moved to the bin");
    }

    #[test]
    fn a_close_can_tell_that_a_copy_is_between_its_two_names() {
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-link-publish").unwrap();
        let root = owned.path().to_path_buf();
        let keep = root.join("keep.bin");
        let copy = root.join("copy.bin");
        std::fs::write(&keep, b"same bytes").unwrap();
        std::fs::write(&copy, b"same bytes").unwrap();
        let inside = std::sync::atomic::AtomicUsize::new(0);
        let mut o = Outcome::default();
        link_with(&keep, &[copy.clone()], &Spare::default(), &AtomicBool::new(false), &mut o, &mut |_| {},
            &mut |_| {
                assert!(PUBLISHING.load(Ordering::SeqCst) >= 1, "the process-wide guard is up too");
                inside.store(PUBLISHING_HERE.with(|n| n.get()), Ordering::SeqCst);
            }, &mut |_| {});
        assert_eq!(o.files, 1, "{:?}", o.problems);
        assert!(inside.load(Ordering::SeqCst) >= 1, "the guard must be up while the copy has no name of its own");
        assert_eq!(PUBLISHING_HERE.with(|n| n.get()), 0, "and down once the link is published");
        // a marked difference keeps a copy, and never reaches the window at all
        let other = root.join("hidden.bin");
        std::fs::write(&other, b"same bytes").unwrap();
        let f = std::fs::OpenOptions::new().write(true).open(&other).unwrap();
        win::set_attributes(&f, 0x2).unwrap();
        drop(f);
        let mut o = Outcome::default();
        let mut reached = false;
        link_with(&keep, &[other.clone()], &Spare::default(), &AtomicBool::new(false), &mut o, &mut |_| {},
            &mut |_| reached = true, &mut |_| {});
        assert!(!reached, "a hidden copy must be refused before the rename");
        assert_eq!(o.files, 0, "{:?}", o.problems);
        assert!(o.problems.iter().any(|p| p.contains("marked differently")), "{:?}", o.problems);
        drop(owned);
    }

    #[test]
    fn a_copy_with_an_extra_stream_of_its_own_is_not_linked() {
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-link-streams").unwrap();
        let root = owned.path().to_path_buf();
        std::fs::create_dir_all(&root).unwrap();
        let keep = root.join("keep.bin");
        let copy = root.join("copy.bin");
        std::fs::write(&keep, b"same bytes").unwrap();
        std::fs::write(&copy, b"same bytes").unwrap();
        // the copy alone carries data in a named stream (Astra 1.0.2 S4 #5)
        std::fs::write(format!("{}:notes", copy.display()), b"only here").unwrap();
        let mut o = Outcome::default();
        link(&keep, &[copy.clone()], &Spare::default(), &AtomicBool::new(false), &mut o, &mut |_| {});
        assert_eq!(o.files, 0, "{:?}", o.problems);
        assert!(o.problems.iter().any(|p| p.contains("extra stream")), "{:?}", o.problems);
        assert_eq!(std::fs::read(format!("{}:notes", copy.display())).unwrap(), b"only here");
        // the kept copy alone has one: the copy's name would gain it, and it is held too
        std::fs::write(&copy, b"same bytes").unwrap();
        std::fs::write(format!("{}:notes", keep.display()), b"kept only").unwrap();
        let mut o = Outcome::default();
        link(&keep, &[copy.clone()], &Spare::default(), &AtomicBool::new(false), &mut o, &mut |_| {});
        assert_eq!(o.files, 0, "{:?}", o.problems);
        // the very same stream on both is held too: its bytes could change after any comparison
        // (Astra 1.0.2 re-review S4 #5)
        std::fs::write(format!("{}:notes", copy.display()), b"kept only").unwrap();
        let mut o = Outcome::default();
        link(&keep, &[copy.clone()], &Spare::default(), &AtomicBool::new(false), &mut o, &mut |_| {});
        assert_eq!(o.files, 0, "{:?}", o.problems);
        let file = std::fs::File::open(&keep).unwrap();
        assert_eq!(win::named_streams(&file).unwrap(), vec![(":notes:$DATA".to_string(), 9)]);
        drop(file);
        // a stream added to the original between the link and its removal: the original stays
        std::fs::remove_file(&keep).unwrap();
        std::fs::write(&keep, b"same bytes").unwrap();
        std::fs::remove_file(&copy).unwrap();
        std::fs::write(&copy, b"same bytes").unwrap();
        let mut o = Outcome::default();
        link_with(&keep, &[copy.clone()], &Spare::default(), &AtomicBool::new(false), &mut o, &mut |_| {},
            &mut |c| std::fs::write(format!("{}.sprawl-original:late", c.display()), b"late").unwrap(), &mut |_| {});
        assert_eq!((o.files, o.freed), (0, 0), "{:?}", o.problems);
        assert_eq!(std::fs::read(format!("{}.sprawl-original:late", copy.display())).unwrap(), b"late");
        let backup = root.join("copy.bin.sprawl-original");
        assert!(backup.exists(), "the mark was called off: the original stays");
        std::fs::remove_file(&backup).unwrap();
        // after the last list, until the original's handle closes, no stream can be added to it
        // (round 3: the list and the removal were separate steps)
        std::fs::remove_file(&copy).unwrap();
        std::fs::write(&copy, b"same bytes").unwrap();
        let mut o = Outcome::default();
        let mut tried = Vec::new();
        link_with(&keep, &[copy.clone()], &Spare::default(), &AtomicBool::new(false), &mut o, &mut |_| {}, &mut |_| {}, &mut |b| {
            for (how, r) in [("new", std::fs::OpenOptions::new().write(true).create_new(true).open(format!("{}:later", b.display()))),
                ("any", std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(format!("{}:later", b.display()))),
                ("main", std::fs::OpenOptions::new().read(true).open(b))] {
                tried.push((how, r.is_ok()));
            }
        });
        assert_eq!(tried, [("new", false), ("any", false), ("main", false)], "the original can't be opened, nor a stream added");
        assert_eq!(o.files, 1, "{:?}", o.problems);
        assert!(!backup.exists());
        drop(owned);
    }

    /// S4 #5 (Astra 1.0.2 round 4): once the original is read-only no stream can be added to
    /// it, so its last check stays true until the mark; a handle closed before the mark (Sprawl
    /// ending there) leaves it whole, and the mark removes it although it is read-only.
    #[test]
    fn a_read_only_original_takes_no_new_stream_and_survives_an_early_end() {
        use std::os::windows::fs::OpenOptionsExt;
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-link-ro").unwrap();
        let f = owned.path().join("original.bin");
        std::fs::write(&f, b"data").unwrap();
        let open = || std::fs::OpenOptions::new().access_mode(0x8000_0000 | 0x0001_0000 | 0x0100).share_mode(1).open(&f).unwrap();
        let h = open();
        win::set_attributes(&h, 0x20 | 1).unwrap();
        assert!(std::fs::OpenOptions::new().write(true).create_new(true).open(format!("{}:late", f.display())).is_err(), "a stream can't be added");
        // Sprawl ends before the mark: the original is there, read-only, with its data
        drop(h);
        assert_eq!(std::fs::read(&f).unwrap(), b"data");
        assert!(std::fs::metadata(&f).unwrap().permissions().readonly());
        // the mark, read-only notwithstanding, and called off again
        let h = open();
        win::delete_on_close_readonly(&h, true).unwrap();
        win::delete_on_close_readonly(&h, false).unwrap();
        drop(h);
        assert!(f.exists(), "called off");
        let h = open();
        win::delete_on_close_readonly(&h, true).unwrap();
        drop(h);
        assert!(!f.exists(), "removed on close");
        drop(owned);
    }

    #[test]
    fn linking_preserves_a_concurrent_replacement_and_external_alias() {
        let (root, _cleanup) = crate::fixtures::dir("sprawl-link-race");
        let keep = root.join("keep.bin");
        let copy = root.join("copy.bin");
        let alias = root.join("external.bin");
        std::fs::write(&keep, b"same bytes").unwrap();
        std::fs::write(&copy, b"same bytes").unwrap();
        let mut outcome = Outcome::default();
        link_with(&keep, &[copy.clone()], &Spare::default(), &AtomicBool::new(false), &mut outcome, &mut |_| {},
            &mut |vacant| std::fs::write(vacant, b"new unrelated data").unwrap(), &mut |_| {});
        assert_eq!(std::fs::read(&copy).unwrap(), b"new unrelated data");
        let backup = root.join("copy.bin.sprawl-original");
        assert_eq!(std::fs::read(&backup).unwrap(), b"same bytes");
        assert_eq!(outcome.freed, 0);
        assert!(outcome.problems.iter().any(|p| p.contains("original preserved")));
        // A pre-existing backup is never removed or overwritten either.
        let mut outcome = Outcome::default();
        std::fs::write(&copy, b"same bytes").unwrap();
        link(&keep, &[copy.clone()], &Spare::default(), &AtomicBool::new(false), &mut outcome, &mut |_| {});
        assert_eq!(outcome.files, 0);
        assert_eq!(std::fs::read(&backup).unwrap(), b"same bytes");
        std::fs::remove_file(&backup).unwrap();
        std::fs::hard_link(&copy, &alias).unwrap();
        let mut outcome = Outcome::default();
        link(&keep, &[copy.clone()], &Spare::default(), &AtomicBool::new(false), &mut outcome, &mut |_| {});
        assert_eq!((outcome.files, outcome.freed), (0, 0), "a copy with another name is left alone: {:?}", outcome.problems);
        assert!(outcome.problems.iter().any(|p| p.contains("another name")), "{:?}", outcome.problems);
        assert_eq!(std::fs::read(&alias).unwrap(), b"same bytes");
        assert_eq!(std::fs::read(&copy).unwrap(), b"same bytes");
        assert!(!backup.exists());
        // the other name, outside the reviewed folder, stays writable
        assert!(!std::fs::metadata(&alias).unwrap().permissions().readonly());
        std::fs::write(&alias, b"still writable").unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn excluded_live_privacy_journal_holds_the_whole_set() {
        let mut base = std::env::temp_dir().join(format!("sprawl-set-excluded-{}", std::process::id()));
        let _cleanup_base = crate::fixtures::Cleanup::isolate(&mut base);
        let places = crate::privacy::Places { local: base.join("Local"), roaming: base.join("Roaming") };
        let profile = places.local.join(r"Google\Chrome\User Data\Default\Network");
        std::fs::create_dir_all(&profile).unwrap();
        let db = profile.join("Cookies");
        let journal = profile.join("Cookies-journal");
        std::fs::write(&db, b"database").unwrap();
        std::fs::write(&journal, b"journal").unwrap();
        let part = crate::privacy::part("privacy.chrome/cookies").unwrap();
        assert_eq!(set_members_with_exclusions(part, &[db.clone()], &places, &[]).unwrap().len(), 2);
        assert!(set_members_with_exclusions(part, &[db.clone()], &places, &[journal.clone()]).unwrap_err().contains("excluded"));
        assert!(db.exists() && journal.exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    fn f(path: &str, cmd: String) -> Finding {
        Finding {
            path: path.into(),
            owner: None,
            bytes: 0,
            risk: Risk::Green,
            remedy: Remedy::Delete,
            command: Some(cmd),
            title: "t".into(),
            evidence: vec![],
            confidence: 1.0,
            source: Source::Rule("r".into()),
            allow_protected: false,
            trusted: false,
            builtin: false,
            on_path: true,
            action: None,
            admin: false,
            carved: Vec::new(),
            gain: None,
            forced_from: None,
        }
    }

    #[test]
    fn typed_actions_and_script_agree() {
        let p = r"C:\Users\sam\it's ‘odd’";
        for (a, admin) in [
            (Action::Remove, false),
            (Action::Clear { days: 7 }, true),
            (Action::Clear { days: 0 }, false),
            (Action::Match { pattern: "*.d'mp".into() }, true),
        ] {
            let mut x = f(p, String::new());
            x.set_action(a.clone(), admin);
            assert_eq!(action(&x), Some((a.clone(), admin)));
            assert_eq!(parse_command(&x), Some((a, admin)), "{:?}", x.command);
        }
        // command text alone does nothing: the action is typed
        let q = ps_quote(p);
        assert_eq!(action(&f(p, format!("{RM_FN}; sprawl-clear {q} 0"))), None);
        // a tool command only from the built-in pack
        let mut t = f(p, String::new());
        t.set_action(Action::Tool { command: "npm cache clean --force".into() }, false);
        assert_eq!(action(&t), None);
        t.trusted = true;
        t.builtin = true;
        assert_eq!(action(&t), Some((Action::Tool { command: "npm cache clean --force".into() }, false)));
        // a pattern can't reach into other folders
        let mut m = f(p, String::new());
        m.set_action(Action::Match { pattern: r"..\*".into() }, false);
        assert_eq!(action(&m), None);
    }

    /// What a privacy set stands on: a file opens alone only when nobody else has it open, and a
    /// delete mark can be taken back until the handle closes.
    #[test]
    fn a_delete_mark_can_be_taken_back() {
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-mark").unwrap();
        let base = sprawl_core::canonical_root(owned.path());
        let (a, b) = (base.join("a.db"), base.join("b.db"));
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        // marked, then taken back: it stays
        let (h, _) = win::open_alone(&a).unwrap();
        win::mark_delete(&h, true).unwrap();
        win::mark_delete(&h, false).unwrap();
        drop(h);
        assert!(a.exists());
        // read-only files too
        let mut perm = std::fs::metadata(&b).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&b, perm).unwrap();
        let (h, _) = win::open_alone(&b).unwrap();
        // held alone: nobody else can open it meanwhile
        assert!(std::fs::File::open(&b).is_err());
        win::mark_delete(&h, true).unwrap();
        assert!(b.exists(), "nothing goes before the handle closes");
        drop(h);
        assert!(!b.exists());
        // anyone else holding it: it doesn't open alone
        let other = std::fs::File::open(&a).unwrap();
        assert!(win::open_alone(&a).is_err());
        drop(other);
        assert!(win::open_alone(&a).is_ok());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn like_patterns() {
        assert!(like("crash.DMP", "*.dmp"));
        assert!(!like("crash.dmpx", "*.dmp"));
        assert!(like("a1.log", "a?.log"));
        assert!(like("b.log", "[a-c].log"));
        assert!(!like("d.log", "[a-c].log"));
        assert!(like("[x", "[x"), "a [ without its ] is itself");
        assert!(like("abc", "*") && like("", "*") && !like("", "?"));
        // many stars against a long name that doesn't match: quick, not exponential
        let t = std::time::Instant::now();
        assert!(!like(&"a".repeat(200), "*a*a*a*a*a*a*a*a*b"));
        assert!(t.elapsed() < std::time::Duration::from_secs(1), "{:?}", t.elapsed());
    }

    #[test]
    fn removes_without_following_links() {
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-clean").unwrap();
        let base = sprawl_core::canonical_root(owned.path());
        let target = base.join("keep");
        let cache = base.join("cache");
        std::fs::create_dir_all(target.join("inner")).unwrap();
        std::fs::write(target.join("inner").join("precious.txt"), b"keep me").unwrap();
        std::fs::create_dir_all(cache.join("sub")).unwrap();
        std::fs::write(cache.join("a.bin"), vec![0u8; 1000]).unwrap();
        std::fs::write(cache.join("sub").join("b.dmp"), vec![0u8; 500]).unwrap();
        std::fs::write(cache.join("sub").join("c.txt"), vec![0u8; 200]).unwrap();
        let ro = cache.join("ro.bin");
        std::fs::write(&ro, vec![0u8; 300]).unwrap();
        let mut perm = std::fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&ro, perm).unwrap();
        // a junction inside the cache, pointing at what must stay
        let link = cache.join("link");
        let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&target).output().is_ok_and(|o| o.status.success());
        let stop = AtomicBool::new(false);

        let m = run(&cache, &Action::Match { pattern: "*.dmp".into() }, &Spare::default(), &stop, &mut |_| {});
        assert_eq!((m.freed, m.files), (500, 1));
        assert!(cache.join("sub").join("c.txt").exists());

        let c = run(&cache, &Action::Clear { days: 7 }, &Spare::default(), &stop, &mut |_| {});
        assert_eq!(c.freed, 0, "everything is new: nothing goes");

        let c = run(&cache, &Action::Clear { days: 0 }, &Spare::default(), &stop, &mut |_| {});
        assert_eq!(c.freed, 1000 + 200 + 300, "{:?}", c.problems);
        let left: Vec<_> = std::fs::read_dir(&cache).unwrap().flatten().map(|e| e.file_name()).collect();
        assert!(cache.exists() && left.is_empty(), "emptied, kept: {left:?} {:?}", c.problems);
        assert!(target.join("inner").join("precious.txt").exists(), "the junction's target stays");
        if ok {
            assert!(!link.exists(), "the junction itself went");
        }

        // a cache that became a link is not cleared through it
        let _ = std::fs::remove_dir(&cache);
        if std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&cache).arg(&target).output().is_ok_and(|o| o.status.success()) {
            let c = run(&cache, &Action::Clear { days: 0 }, &Spare::default(), &stop, &mut |_| {});
            assert_eq!(c.freed, 0);
            assert!(target.join("inner").join("precious.txt").exists());
            let r = run(&cache, &Action::Remove, &Spare::default(), &stop, &mut |_| {});
            assert!(r.problems.is_empty(), "{:?}", r.problems);
            assert!(!cache.exists() && target.join("inner").join("precious.txt").exists(), "removing a link leaves its target");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_path_that_leads_elsewhere_is_left_alone() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-swap");
        let target = base.join("target");
        std::fs::create_dir_all(target.join("cache")).unwrap();
        std::fs::write(target.join("cache").join("victim.txt"), b"keep me").unwrap();
        // "parent" is a junction to "target": parent\cache is really target\cache
        let parent = base.join("parent");
        if std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&parent).arg(&target).output().is_ok_and(|o| o.status.success()) {
            let o = run(&parent.join("cache"), &Action::Clear { days: 0 }, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
            assert_eq!(o.freed, 0, "{:?}", o.problems);
            assert!(target.join("cache").join("victim.txt").exists());
            assert!(o.problems.iter().any(|p| p.contains("leads to") || p.contains("ancestor is a junction")), "{:?}", o.problems);
        }
        // a folder being cleaned can't be renamed (and swapped for a link) while it is open
        let cache = base.join("cache2");
        std::fs::create_dir_all(&cache).unwrap();
        let (h, _) = win::open(&cache).unwrap();
        assert!(std::fs::rename(&cache, base.join("moved")).is_err());
        drop(h);
        // a vault that appeared after the scan stays
        std::fs::write(cache.join("passwords.kdbx"), b"x").unwrap();
        std::fs::write(cache.join("junk.tmp"), b"x").unwrap();
        let o = run(&cache, &Action::Clear { days: 0 }, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
        assert!(cache.join("passwords.kdbx").exists() && !cache.join("junk.tmp").exists(), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// What a scan of `base` taken now would have seen, for [`Spare::seen`].
    fn seen_now(base: &Path) -> Option<Seen> {
        Some(seen_in(std::sync::Arc::new(sprawl_core::walk::inventory(base, &sprawl_core::Progress::new()).unwrap())))
    }

    #[test]
    fn only_the_items_the_scan_saw_are_gone_through() {
        // Astra 1.0.2 S1 #3 (round 3): what is at a path must be the item the scan saw there, by
        // its id; name, kind and length are not enough
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-moved-dir").unwrap();
        let base = owned.path().to_path_buf();
        let cache = base.join("cache");
        let stop = AtomicBool::new(false);
        let fill = |at: &Path, byte: u8| {
            std::fs::create_dir_all(at.join("was_here")).unwrap();
            std::fs::write(at.join("old.bin"), vec![byte; 30]).unwrap();
            std::fs::write(at.join("was_here").join("old2.bin"), vec![byte; 20]).unwrap();
        };
        let scanned = || {
            std::thread::sleep(Duration::from_millis(50));
            let scan = SystemTime::now();
            let seen = seen_now(&base);
            std::thread::sleep(Duration::from_millis(50));
            Spare { since: Some(scan), keep: Vec::new(), seen, warned: None, take_new: false, take_root_replaced: None, asked: None, plan_roots: None }
        };
        // 1. a whole old folder moved into the cache keeps its old times, as do the files in
        // it: it stays, and what the scan saw in the cache goes
        fill(&cache, 0);
        std::fs::create_dir_all(base.join("mine").join("deep")).unwrap();
        std::fs::write(base.join("mine").join("deep").join("thesis.doc"), vec![0u8; 9]).unwrap();
        let spare = scanned();
        std::fs::rename(base.join("mine"), cache.join("mine")).unwrap();
        let o = run(&cache, &Action::Clear { days: 0 }, &spare, &stop, &mut |_| {});
        assert!(cache.join("mine").join("deep").join("thesis.doc").exists(), "took a moved-in file: {:?}", o.problems);
        assert!(!cache.join("old.bin").exists() && !cache.join("was_here").exists(), "{:?}", o.problems);
        assert_eq!((o.freed, o.kept_new), (50, 1), "{:?}", o.problems);
        std::fs::remove_dir_all(cache.join("mine")).unwrap();
        // 2. an old look-alike put in place of the reviewed folder: the same names and lengths,
        // other bytes. Not the folder the scan saw: held whole
        fill(&cache, 0);
        fill(&base.join("elsewhere"), 7);
        let spare = scanned();
        std::fs::rename(&cache, base.join("cache.was")).unwrap();
        std::fs::rename(base.join("elsewhere"), &cache).unwrap();
        let o = run(&cache, &Action::Clear { days: 0 }, &spare, &stop, &mut |_| {});
        assert!(cache.join("old.bin").exists() && cache.join("was_here").join("old2.bin").exists(), "{:?}", o.problems);
        assert_eq!(o.freed, 0);
        // 3. only a folder inside it replaced so: the cache is the one scanned, so its own file
        // goes; the look-alike folder isn't the one the scan saw there, and stays with its file
        std::fs::remove_dir_all(&cache).unwrap();
        std::fs::rename(base.join("cache.was"), &cache).unwrap();
        fill(&base.join("elsewhere"), 7);
        let spare = scanned();
        std::fs::rename(cache.join("was_here"), base.join("was_here.was")).unwrap();
        std::fs::rename(base.join("elsewhere").join("was_here"), cache.join("was_here")).unwrap();
        let o = run(&cache, &Action::Clear { days: 0 }, &spare, &stop, &mut |_| {});
        assert!(!cache.join("old.bin").exists() && std::fs::read(cache.join("was_here").join("old2.bin")).unwrap() == vec![7u8; 20], "{:?}", o.problems);
        assert_eq!((o.freed, o.kept_new), (30, 1));
        // 4. a file the scan saw, still there with its id, goes; one made since stays
        std::fs::remove_dir_all(&cache).unwrap();
        fill(&cache, 0);
        let spare = scanned();
        std::fs::write(cache.join("fresh.bin"), b"new").unwrap();
        let o = run(&cache, &Action::Clear { days: 0 }, &spare, &stop, &mut |_| {});
        assert!(!cache.join("old.bin").exists() && cache.join("fresh.bin").exists(), "{:?}", o.problems);
        // 5. without knowing what the scan saw, a changed folder is never gone through
        fill(&cache, 0);
        let blind = Spare { seen: None, ..scanned() };
        std::fs::write(cache.join("fresh2.bin"), b"new").unwrap();
        let o = run(&cache, &Action::Remove, &blind, &stop, &mut |_| {});
        assert!(cache.join("old.bin").exists() && o.freed == 0, "{:?}", o.problems);
        drop(owned);
    }

    #[test]
    fn what_is_new_since_the_scan_stays() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-new");
        let cache = base.join("cache");
        std::fs::create_dir_all(cache.join("old_dir")).unwrap();
        std::fs::write(cache.join("old.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(cache.join("old_dir").join("old2.bin"), vec![0u8; 50]).unwrap();
        std::fs::write(cache.join("old.dmp"), vec![0u8; 10]).unwrap();
        // the scan begins here; NTFS times have 100 ns steps, so wait past the same tick
        std::thread::sleep(Duration::from_millis(50));
        let scan = SystemTime::now();
        let seen = seen_now(&base);
        std::thread::sleep(Duration::from_millis(50));
        std::fs::write(cache.join("new.bin"), vec![0u8; 7]).unwrap();
        std::fs::write(cache.join("old_dir").join("new2.bin"), vec![0u8; 7]).unwrap();
        std::fs::create_dir_all(cache.join("new_dir")).unwrap();
        std::fs::write(cache.join("new_dir").join("x.bin"), vec![0u8; 7]).unwrap();
        std::fs::write(cache.join("new.dmp"), vec![0u8; 7]).unwrap();
        let spare = Spare { since: Some(scan), keep: vec![], seen: seen.clone(), warned: None, take_new: false, take_root_replaced: None, asked: None, plan_roots: None };
        let stop = AtomicBool::new(false);

        // Match counts only the new files it would have removed
        let m = run(&cache, &Action::Match { pattern: "*.dmp".into() }, &spare, &stop, &mut |_| {});
        assert_eq!((m.freed, m.kept_new), (10, 1), "{:?}", m.problems);
        assert!(cache.join("new.dmp").exists());

        let o = run(&cache, &Action::Clear { days: 0 }, &spare, &stop, &mut |_| {});
        assert_eq!(o.freed, 150, "{:?}", o.problems);
        // new.bin, new.dmp, new_dir (whole), old_dir\new2.bin
        assert_eq!(o.kept_new, 4);
        assert!(cache.join("new.bin").exists() && cache.join("new_dir").join("x.bin").exists() && cache.join("old_dir").join("new2.bin").exists());
        assert!(!cache.join("old.bin").exists() && !cache.join("old_dir").join("old2.bin").exists());

        // a whole folder made after the scan is left as it is
        let r = run(&cache.join("new_dir"), &Action::Remove, &spare, &stop, &mut |_| {});
        assert_eq!((r.freed, r.kept_new), (0, 1));
        assert!(cache.join("new_dir").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn what_the_user_keeps_stays_at_any_depth() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-keep");
        let temp = base.join("Temp");
        std::fs::create_dir_all(temp.join("MyTool").join("deep")).unwrap();
        std::fs::create_dir_all(temp.join("junk")).unwrap();
        std::fs::write(temp.join("MyTool").join("deep").join("state.db"), vec![0u8; 40]).unwrap();
        std::fs::write(temp.join("junk").join("a.tmp"), vec![0u8; 30]).unwrap();
        std::fs::write(temp.join("b.tmp"), vec![0u8; 20]).unwrap();
        std::fs::write(temp.join("mine.txt"), vec![0u8; 5]).unwrap();
        // kept in another case and with a trailing slash: the same folder
        let spare = Spare { since: None, keep: vec![PathBuf::from(temp.join("mytool").to_string_lossy().to_uppercase() + "\\"), temp.join("mine.txt")], ..Default::default() };
        assert!(spare.keeps(&temp.join("MyTool").join("deep").join("state.db")));
        assert!(!spare.keeps(&temp.join("MyToolbox")), "a name that only starts the same is not inside");
        let o = run(&temp, &Action::Clear { days: 0 }, &spare, &AtomicBool::new(false), &mut |_| {});
        assert_eq!((o.freed, o.kept_chosen), (50, 2), "{:?}", o.problems);
        assert!(temp.join("MyTool").join("deep").join("state.db").exists() && temp.join("mine.txt").exists());
        assert!(!temp.join("junk").exists() && !temp.join("b.tmp").exists());
        // Remove on a folder that holds a kept one: the rest goes, the kept one and its parents stay
        let o = run(&base, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(o.problems.is_empty(), "{:?}", o.problems);
        assert!(temp.join("MyTool").join("deep").join("state.db").exists());
        // and a target that is itself kept is not touched
        let o = run(&temp.join("MyTool"), &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert_eq!((o.freed, o.kept_chosen), (0, 1));
        assert_eq!(o.first_kept_path.as_ref(), spare.keep.first(), "report the matching Keep, not just the target");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A tool command from the user's folders, as administrator: held back unless allowed.
    #[test]
    fn a_risky_tool_runs_only_when_allowed() {
        assert!(checked_tool_elevation(Err(std::io::Error::other("token unavailable"))).is_err(), "unknown status is rejected before the override is considered");
        assert_eq!(checked_tool_elevation(Ok(false)).unwrap(), false);
        assert_eq!(checked_tool_elevation(Ok(true)).unwrap(), true);
        let risk = Some(r"not run as administrator: npm is C:\Users\sam\npm.cmd".to_string());
        assert!(refusal_unless_allowed(risk.clone(), false).is_some_and(|w| w.contains("Settings > Scanning")));
        assert_eq!(refusal_unless_allowed(risk, true), None);
        assert_eq!(refusal_unless_allowed(None, false), None);
        assert!(!crate::ELEVATED_USER_TOOLS.load(std::sync::atomic::Ordering::Relaxed), "off until the app says so");
    }

    #[test]
    fn elevated_tools_come_from_system_folders_only() {
        let roots = vec![PathBuf::from(r"C:\Windows\System32")];
        let resolve = |n: &str| -> Option<PathBuf> {
            match n.to_lowercase().as_str() {
                "dism" => Some(r"C:\Windows\System32\Dism.exe".into()),
                "cleanmgr" => Some(r"C:\Windows\System32\cleanmgr.exe".into()),
                "npm" => Some(r"C:\Users\sam\AppData\Roaming\npm\npm.cmd".into()),
                "dotnet" => Some(r"C:\Program Files\dotnet\dotnet.exe".into()),
                _ => None,
            }
        };
        assert!(elevated_tool_ok("DISM /Online /Cleanup-Image /StartComponentCleanup   # as administrator", &resolve, &roots).is_ok());
        assert!(elevated_tool_ok("dotnet nuget locals all --clear", &resolve, &roots).is_err());
        assert!(elevated_tool_ok("Clear-RecycleBin -Force", &resolve, &roots).is_err());
        assert!(elevated_tool_ok("exit 3", &resolve, &roots).is_ok(), "a PowerShell word, not a program");
        assert!(elevated_tool_ok("npm-run cache", &resolve, &roots).is_err(), "a hyphen alone doesn't make a cmdlet");
        assert!(elevated_tool_ok("Start-Process cleanmgr -ArgumentList \"/d $env:SystemDrive\" -Verb RunAs", &resolve, &roots).is_ok());
        assert!(elevated_tool_ok("Start-Process cleanmgr -ArgumentList \"/d $env:SystemDrive\" -Verb RunAs -Wait   # tick 'Previous Windows installation(s)'", &resolve, &roots).is_ok());
        let e = elevated_tool_ok("npm cache clean --force", &resolve, &roots).unwrap_err();
        assert!(e.contains("your account can change"), "{e}");
        assert!(elevated_tool_ok("pip cache purge", &resolve, &roots).is_err(), "not found: not run");
        for command in ["# comment only", "# leading comment\nif ($true) { npm cache clean }", "Clear-RecycleBin; npm cache clean", "if ($true) { npm cache clean }", "Clear-RecycleBin | npm", "Write-Output \"$(npm cache clean)\""] {
            assert!(elevated_tool_ok(command, &resolve, &roots).is_err(), "{command}");
        }
        let nested = |_: &str| Some(PathBuf::from(r"C:\Windows\System32\writable\evil.exe"));
        assert!(elevated_tool_ok("evil.exe", &nested, &roots).is_err(), "only direct protected system programs");
        // a lookalike folder name is not Program Files
        let near = |_: &str| Some(PathBuf::from(r"C:\Program Files Evil\x.exe"));
        assert!(elevated_tool_ok("x", &near, &roots).is_err());
    }

    #[test]
    fn what_would_go_is_counted_by_the_run_s_own_tests() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-would");
        let logs = base.join("logs");
        std::fs::create_dir_all(logs.join("sub")).unwrap();
        std::fs::write(logs.join("a.log"), vec![0u8; 100]).unwrap();
        std::fs::write(logs.join("sub").join("b.log"), vec![0u8; 20]).unwrap();
        std::fs::write(logs.join("c.txt"), vec![0u8; 5]).unwrap();
        // modified 40 days ago, but created just now: "new" to keep-days, as to the run
        let old = std::fs::File::options().write(true).open(logs.join("a.log")).unwrap();
        old.set_modified(SystemTime::now() - Duration::from_secs(40 * 86_400)).unwrap();
        drop(old);
        let none = Spare::default();
        let m = Action::Match { pattern: "*.log".into() };
        assert_eq!(would_free(&logs, &m, &none), Some(120));
        let keep7 = Action::Clear { days: 7 };
        assert_eq!(would_free(&logs, &keep7, &none), Some(0), "the old-logs case: nothing would go");
        assert_eq!(run(&logs, &keep7, &none, &AtomicBool::new(false), &mut |_| {}).freed, 0, "and nothing does");
        assert_eq!(would_free(&logs, &Action::Remove, &none), None);
        // what the user keeps is not counted
        let kept = Spare { since: None, keep: vec![logs.join("sub")], ..Default::default() };
        assert_eq!(would_free(&logs, &m, &kept), Some(100));
        let freed = run(&logs, &m, &kept, &AtomicBool::new(false), &mut |_| {}).freed;
        assert_eq!(freed, 100, "the count and the run agree");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Made, written, accessed and changed `days` ago (a file or a folder).
    fn aged(p: &Path, days: u64) {
        win::set_times(p, filetime(SystemTime::now() - Duration::from_secs(days * 86_400))).unwrap();
    }

    /// `cache\top.bin` (5 bytes), `cache\old\a.bin`, `b.bin` (100, 20), `cache\old\deep\c.bin`
    /// (3), and `outside.bin` (9) beside `cache`, all 40 days old by every time; once the run has
    /// picked by the cut, `cache\old\late.bin` (7) and the empty folder `cache\old\later` are
    /// made, as another program could.
    fn clear_race(name: &str, action: &Action) -> (PathBuf, Outcome, crate::fixtures::Cleanup) {
        clear_race_with(name, action, false)
    }

    /// [`clear_race`], with the fixture's own Recycle Bin (`base\bin`) when `with_bin`.
    fn clear_race_with(name: &str, action: &Action, with_bin: bool) -> (PathBuf, Outcome, crate::fixtures::Cleanup) {
        race(name, action, with_bin, made_late)
    }

    /// `cache\old\late.bin` (7 bytes) and the empty folder `cache\old\later`, made now.
    fn made_late(base: &Path) {
        let old = base.join("cache").join("old");
        std::fs::write(old.join("late.bin"), vec![0u8; 7]).unwrap();
        std::fs::create_dir(old.join("later")).unwrap();
    }

    /// [`clear_race_with`]'s folders, with `late` (given the fixture's folder) run once the run
    /// has picked by the cut.
    fn race(name: &str, action: &Action, with_bin: bool, late: impl FnOnce(&Path) + 'static) -> (PathBuf, Outcome, crate::fixtures::Cleanup) {
        let (base, cleanup) = race_fixture(name);
        let cache = base.join("cache");
        let at = base.clone();
        AFTER_CUT.with(|h| *h.borrow_mut() = Some(Box::new(move || late(&at))));
        let mut bin = with_bin.then(|| test_bin(&base, 1 << 30));
        let o = run_with(&cache, action, &Spare::default(), bin.as_mut(), &AtomicBool::new(false), &mut |_| {});
        assert!(AFTER_CUT.with(|h| h.borrow().is_none()), "the run reached the point after the cut");
        (base, o, cleanup)
    }

    /// [`race`]'s folders, all 40 days old by every time, and nothing run.
    fn race_fixture(name: &str) -> (PathBuf, crate::fixtures::Cleanup) {
        let (base, cleanup) = crate::fixtures::dir(name);
        let cache = base.join("cache");
        let old = cache.join("old");
        let deep = old.join("deep");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(cache.join("top.bin"), vec![0u8; 5]).unwrap();
        std::fs::write(old.join("a.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(old.join("b.bin"), vec![0u8; 20]).unwrap();
        std::fs::write(deep.join("c.bin"), vec![0u8; 3]).unwrap();
        std::fs::write(base.join("outside.bin"), vec![0u8; 9]).unwrap();
        for p in [cache.join("top.bin"), old.join("a.bin"), old.join("b.bin"), deep.join("c.bin"), deep.clone(), old.clone(), base.join("outside.bin")] {
            aged(&p, 40);
        }
        (base, cleanup)
    }

    /// One byte added to the end of `p`.
    fn appended(p: &Path) {
        use std::io::Write;
        std::fs::OpenOptions::new().append(true).open(p).unwrap().write_all(&[1]).unwrap();
    }

    #[test]
    fn clear_leaves_an_old_file_written_after_the_cut() {
        let (base, o, _cleanup) = race("sprawl-clear-append", &Action::Clear { days: 7 }, false, |base| appended(&base.join(r"cache\old\a.bin")));
        let old = base.join("cache").join("old");
        assert_eq!(std::fs::metadata(old.join("a.bin")).map(|m| m.len()).ok(), Some(101), "written after the cut, it stays: {:?}", o.problems);
        assert!(!old.join("b.bin").exists() && !old.join("deep").exists(), "what is old beside it goes");
        assert_eq!((o.freed, o.files, o.kept_recent, o.kept_new), (28, 3, 1, 0), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn clear_to_the_bin_doesnt_move_whole_a_folder_holding_an_old_file_written_after_the_cut() {
        let (base, o, _cleanup) = race("sprawl-clear-bin-append", &Action::Clear { days: 7 }, true, |base| appended(&base.join(r"cache\old\a.bin")));
        let old = base.join("cache").join("old");
        assert_eq!(std::fs::metadata(old.join("a.bin")).map(|m| m.len()).ok(), Some(101), "it stays in place: {:?}", o.problems);
        let binned: Vec<String> = in_bin(&base).iter().map(|(p, _, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert!(!binned.iter().any(|n| n == "old"), "its folder isn't moved whole: {binned:?}");
        assert_eq!((o.recycled, o.recycled_files, o.kept_recent, o.kept_new), (28, 3, 1, 0), "{binned:?} {:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn clear_leaves_a_file_made_two_levels_down_after_the_cut() {
        let (base, o, _cleanup) = race("sprawl-clear-deep", &Action::Clear { days: 7 }, false, |base| std::fs::write(base.join(r"cache\old\deep\new.bin"), b"new").unwrap());
        let deep = base.join("cache").join("old").join("deep");
        assert!(deep.join("new.bin").exists(), "it stays: {:?}", o.problems);
        assert!(!deep.join("c.bin").exists() && !deep.parent().unwrap().join("a.bin").exists(), "the old files around it go");
        assert_eq!((o.freed, o.files, o.kept_recent, o.kept_new), (128, 4, 1, 0), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn clear_leaves_a_junction_made_after_the_cut() {
        let made = std::rc::Rc::new(std::cell::RefCell::new(None));
        let m = made.clone();
        let (base, o, _cleanup) = race("sprawl-clear-junction", &Action::Clear { days: 7 }, false, move |base| {
            std::fs::create_dir_all(base.join("target")).unwrap();
            std::fs::write(base.join("target").join("precious.txt"), b"keep").unwrap();
            *m.borrow_mut() = Some(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(base.join(r"cache\old\j")).arg(base.join("target")).output());
        });
        let made = made.borrow_mut().take().expect("the hook ran");
        match made {
            Ok(out) if out.status.success() => {
                assert!(std::fs::symlink_metadata(base.join(r"cache\old\j")).is_ok_and(|m| std::os::windows::fs::MetadataExt::file_attributes(&m) & REPARSE != 0), "the junction stays: {:?}", o.problems);
                assert!(base.join("target").join("precious.txt").exists());
                assert_eq!((o.freed, o.files, o.kept_recent, o.kept_new), (128, 4, 1, 0), "{:?}", o.problems);
            }
            other => {
                // only a volume that can't hold one excuses it; anything else is a failure
                let (h, _) = win::open_attrs(&base).unwrap();
                if win::volume_has_reparse_points(&h) == Some(false) {
                    eprintln!("NOT TESTED: the volume holding {} can't hold a junction", base.display());
                } else {
                    panic!("mklink /J failed on a volume that can hold junctions: {other:?}");
                }
            }
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn clear_leaves_an_old_file_moved_in_after_the_cut() {
        let (base, o, _cleanup) = race("sprawl-clear-moved", &Action::Clear { days: 7 }, false, |base| std::fs::rename(base.join("outside.bin"), base.join(r"cache\old\moved.bin")).unwrap());
        let old = base.join("cache").join("old");
        assert!(old.join("moved.bin").exists(), "moved in after the cut, with its old dates, it stays: {:?}", o.problems);
        assert_eq!((o.freed, o.files, o.kept_recent, o.kept_new), (128, 4, 1, 0), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn clear_to_the_bin_doesnt_move_whole_a_folder_holding_what_is_new() {
        let (base, o, _cleanup) = clear_race_with("sprawl-clear-bin-late", &Action::Clear { days: 7 }, true);
        let cache = base.join("cache");
        let old = cache.join("old");
        assert!(old.join("late.bin").exists() && old.join("later").is_dir(), "what is new stays in place: {:?}", o.problems);
        let binned: Vec<String> = in_bin(&base).iter().map(|(p, _, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert!(!binned.iter().any(|n| n == "old"), "the folder isn't moved whole: {binned:?}");
        assert!(!old.join("a.bin").exists() && !old.join("b.bin").exists() && !cache.join("top.bin").exists(), "the old files go to the bin one by one: {binned:?}");
        assert_eq!((o.recycled, o.recycled_files, o.kept_recent, o.kept_new), (128, 4, 2, 0), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn clear_leaves_what_is_made_in_an_old_folder_after_the_cut() {
        let (base, o, _cleanup) = clear_race("sprawl-clear-late", &Action::Clear { days: 7 });
        let old = base.join("cache").join("old");
        assert!(old.join("late.bin").exists(), "a file made after the cut stays: {:?}", o.problems);
        assert!(old.join("later").is_dir(), "so does a folder made after it");
        assert_eq!((o.kept_recent, o.kept_new), (2, 0), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn clear_keeps_the_folder_holding_it_and_takes_the_old_files_beside_it() {
        let (base, o, _cleanup) = clear_race("sprawl-clear-beside", &Action::Clear { days: 7 });
        let cache = base.join("cache");
        let old = cache.join("old");
        assert!(old.is_dir(), "the folder holding what stays stays: {:?}", o.problems);
        assert!(!old.join("a.bin").exists() && !old.join("b.bin").exists() && !cache.join("top.bin").exists(), "the old files go");
        assert_eq!((o.freed, o.files), (128, 4), "{:?}", o.problems);
        assert!(o.problems.is_empty(), "a folder left holding something is not a problem: {:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn remove_still_takes_what_is_made_after_the_point_of_clear_s_cut() {
        let (base, o, _cleanup) = clear_race("sprawl-remove-late", &Action::Remove);
        assert!(!base.join("cache").exists(), "Remove takes it all: {:?}", o.problems);
        assert_eq!((o.freed, o.files, o.kept_recent, o.kept_new), (135, 5, 0, 0), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// PR 23 review: the exported `sprawl-clear` carries its cut into the delete, which reads
    /// each item again as it meets it (the text Sprawl writes); Remove's and Match's deletes
    /// get no cut.
    #[test]
    fn exported_clear_carries_its_cut_into_the_delete() {
        let s = script(Path::new(r"C:\cache"), &Action::Clear { days: 7 }, false);
        assert!(s.ends_with("; sprawl-clear 'C:\\cache' 7"), "{s}");
        let clear = &RM_FN[RM_FN.find("function sprawl-clear(").unwrap()..];
        let clear = &clear[..clear.find("function sprawl-match(").unwrap()];
        assert!(clear.contains("$cut = [DateTime]::UtcNow.AddDays(-$days)") && clear.contains("ForEach-Object { sprawl-rm $_ $cut }"), "{clear}");
        let rm = &RM_FN[..RM_FN.find("function sprawl-new(").unwrap()];
        assert!(rm.starts_with("function sprawl-rm($i, $cut) {"), "{rm}");
        assert!(rm.contains("if ($cut) { $i.Refresh(); if ($i.CreationTimeUtc -gt $cut -or ((($i.Attributes -band 1024) -or -not $i.PSIsContainer) -and $i.LastWriteTimeUtc -gt $cut)) { return } }"), "{rm}");
        assert!(rm.contains("ForEach-Object { sprawl-rm $_ $cut }") && rm.contains("if ($cut -and $left) { return }"), "the cut goes down, and a folder left holding something stays: {rm}");
        assert!(RM_FN.contains("sprawl-new($i, $cut) { if ($i.LastWriteTimeUtc -gt $cut -or $i.CreationTimeUtc -gt $cut)"), "the first pick in UTC, as the cut");
        assert!(script(Path::new(r"C:\x"), &Action::Remove, false).ends_with("; sprawl-rm (Get-Item -LiteralPath 'C:\\x' -Force)"));
        assert!(RM_FN.contains("elseif ($_.Name -like $like) { sprawl-rm $_ } "), "Match: no cut");
    }

    /// The same, run in Windows PowerShell 5.1: given the cut, the delete leaves what became new
    /// in an old folder (a file made, an old file written) and the folder holding them, and
    /// takes the old files beside them and a folder of old files below; without it, all goes.
    #[cfg(windows)]
    #[test]
    fn exported_delete_with_the_cut_leaves_what_became_new() {
        // a name outside ANSI: the script must be read as the UTF-8 Sprawl writes
        let (base, _cleanup) = race_fixture("sprawl-ps-clear-cut-\u{fc}\u{11f}");
        let old = base.join("cache").join("old");
        made_late(&base);
        appended(&old.join("a.bin"));
        let ps = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let n = std::cell::Cell::new(0);
        let run = |tail: String| {
            // as "Save as script" writes it: UTF-8 with a byte order mark, CRLF
            n.set(n.get() + 1);
            let file = base.join(format!("t{}.ps1", n.get()));
            crate::export::write_script(&file, &format!("{RM_FN}; {tail}")).unwrap();
            let out = std::process::Command::new(&ps).args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(&file).output().unwrap();
            String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr)
        };
        let q = crate::rules::ps_quote(&old.display().to_string());
        let said = run(format!("sprawl-rm (Get-Item -LiteralPath {q} -Force) ([DateTime]::UtcNow.AddDays(-7))"));
        assert!(said.trim().is_empty(), "no error: {said}");
        assert_eq!(std::fs::metadata(old.join("a.bin")).map(|m| m.len()).ok(), Some(101), "written after the cut, it stays: {said}");
        assert!(old.join("late.bin").exists() && old.join("later").is_dir(), "made after the cut, they stay");
        assert!(!old.join("b.bin").exists() && !old.join("deep").exists(), "the old file beside them and the old folder below go");
        let said = run(format!("sprawl-rm (Get-Item -LiteralPath {q} -Force)"));
        assert!(!old.exists(), "without the cut all goes: {said}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// PR 23 review: [`whole`] given the cut refuses a folder in which something became new by
    /// it (a file made, an old file written), and only the cut does: asked directly, so a
    /// failed move to the bin can't hide a missing check.
    #[test]
    fn whole_with_the_cut_refuses_a_folder_holding_what_became_new() {
        let cut = filetime(SystemTime::now() - Duration::from_secs(7 * 86_400));
        let stop = AtomicBool::new(false);
        for (name, append) in [("sprawl-whole-late", false), ("sprawl-whole-append", true)] {
            let (base, _cleanup) = race_fixture(name);
            let old = base.join("cache").join("old");
            let whole_by = |cut| whole(&old, &Spare::default(), &stop, &RunCtx::default(), false, cut).map(|w| (w.bytes, w.files));
            assert_eq!(whole_by(Some(cut)), Some((123, 3)), "{name}: old by every time, it can go whole");
            if append { appended(&old.join("a.bin")) } else { made_late(&base) }
            assert_eq!(whole_by(Some(cut)), None, "{name}: something in it is new by the cut");
            assert!(whole_by(None).is_some(), "{name}: only the cut refuses it");
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    /// PR 23 review: the write-time arm of [`new_by_cut`] on its own. For a file this run took
    /// another name of, the change time doesn't count (taking the name moved it) and the write
    /// time still does; a plain folder counts its birth only, a junction its write time too.
    #[test]
    fn new_by_cut_counts_the_write_time_of_a_file_whose_other_name_was_taken() {
        let cut = 1_000;
        let info = |created, written, newest, attrs| win::Info { attrs, tag: 0, size: 1, links: 2, created, newest, written, id: 7, volume: Some(9), id_exact: true };
        let mut tracked = RunCtx::default();
        tracked.took_a_name(&info(500, 500, 500, 0));
        assert!(tracked.had_a_name_taken(&info(500, 500, 500, 0)));
        let fresh = RunCtx::default();
        // old by birth and write, changed after the cut
        assert!(!new_by_cut(&info(500, 500, 2_000, 0), cut, &tracked), "its own name taken: the change doesn't count");
        assert!(new_by_cut(&info(500, 500, 2_000, 0), cut, &fresh), "otherwise it does (moved in)");
        // written after the cut
        assert!(new_by_cut(&info(500, 2_000, 2_000, 0), cut, &tracked), "the write time counts, tracked or not");
        assert!(new_by_cut(&info(500, 2_000, 2_000, 0), cut, &fresh));
        // made after the cut
        assert!(new_by_cut(&info(2_000, 500, 500, 0), cut, &tracked));
        // a plain folder: birth only; a junction (a folder and a reparse point): write too
        assert!(!new_by_cut(&info(500, 2_000, 2_000, DIRECTORY), cut, &fresh));
        assert!(new_by_cut(&info(2_000, 500, 500, DIRECTORY), cut, &fresh));
        assert!(new_by_cut(&info(500, 2_000, 2_000, DIRECTORY | REPARSE), cut, &fresh));
        assert!(!new_by_cut(&info(500, 500, 500, 0), cut, &fresh), "old by every time");
    }

    /// PR 23 review: a file moved in before the scan keeps its old birth and write times; only
    /// its change time is within the age limit. Preview leaves it as Clear does, and they agree
    /// on the files and bytes.
    #[test]
    fn preview_and_clear_agree_on_a_file_moved_in_before_the_scan() {
        let (base, _cleanup) = race_fixture("sprawl-clear-preview-moved");
        let cache = base.join("cache");
        let old = cache.join("old");
        std::fs::rename(base.join("outside.bin"), old.join("moved.bin")).unwrap();
        // the folder it went into is old again: the first pick by age walks into it
        aged(&old, 40);
        std::thread::sleep(Duration::from_millis(50));
        let spare = Spare { since: Some(SystemTime::now()), ..Default::default() };
        let action = Action::Clear { days: 7 };
        let p = preview(&cache, &action, &spare, 0).unwrap();
        let o = run_with(&cache, &action, &spare, None, &AtomicBool::new(false), &mut |_| {});
        assert!(old.join("moved.bin").exists(), "Clear leaves it: {:?}", o.problems);
        assert_eq!((p.bytes, p.files), (o.freed, o.files), "Preview and Clear agree: {:?}", o.problems);
        assert_eq!((p.bytes, p.files, o.kept_recent), (128, 4, 1), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// PR 23 review: Preview counts what permanent Clear and Clear to the bin credit. In the
    /// cache: a file with a second name outside it (`a.bin`), a file with both its names inside
    /// (`b.bin`, `deep\b2.bin`), and a symbolic link to a file outside (`top-link`), all old.
    #[test]
    fn preview_and_clear_agree_on_links_and_files_with_other_names() {
        for to_bin in [false, true] {
            let (base, _cleanup) = race_fixture(if to_bin { "sprawl-preview-links-bin" } else { "sprawl-preview-links" });
            let cache = base.join("cache");
            let old = cache.join("old");
            std::fs::hard_link(old.join("a.bin"), base.join("elsewhere.bin")).unwrap();
            std::fs::hard_link(old.join("b.bin"), old.join("deep").join("b2.bin")).unwrap();
            let link = match std::os::windows::fs::symlink_file(base.join("outside.bin"), cache.join("top-link")) {
                Ok(()) => true,
                // only a missing right excuses it (not elevated, no Developer Mode)
                Err(e) if e.raw_os_error() == Some(1314) => {
                    eprintln!("NOT TESTED: a file symbolic link can't be made here without the right to ({e})");
                    false
                }
                Err(e) => panic!("the symbolic link couldn't be made: {e}"),
            };
            // a new name moves the file's change time and its folder's write time: old again
            for p in [old.join("a.bin"), old.join("b.bin"), old.join("deep"), old.clone()] {
                aged(&p, 40);
            }
            if link {
                aged(&cache.join("top-link"), 40);
            }
            let action = Action::Clear { days: 7 };
            let p = preview_to(&cache, &action, &Spare::default(), 0, to_bin).unwrap();
            assert_eq!(would_free_to(&cache, &action, &Spare::default(), to_bin), Some(p.bytes), "the Advisor's count is Preview's");
            let mut bin = to_bin.then(|| test_bin(&base, 1 << 30));
            let o = run_with(&cache, &action, &Spare::default(), bin.as_mut(), &AtomicBool::new(false), &mut |_| {});
            assert!(base.join("elsewhere.bin").exists() && base.join("outside.bin").exists(), "what is outside stays");
            if to_bin {
                assert_eq!((p.bytes, p.files), (o.recycled, o.recycled_files), "to the bin, Preview and Clear agree: {:?}", o.problems);
                // what goes to the bin goes whole, every name; a link stays
                assert_eq!((p.bytes, p.files, p.logical), (148, 5, 148), "{:?}", o.problems);
                assert_eq!(o.problems.len(), usize::from(link), "the link is left: {:?}", o.problems);
            } else {
                assert_eq!((p.bytes, p.files), (o.freed, o.files), "for good, Preview and Clear agree: {:?}", o.problems);
                // a.bin keeps its data outside; b.bin's goes with its last name; the link frees nothing
                assert_eq!((p.bytes, p.files, p.logical), (28, 5 + u64::from(link), 148), "{:?}", o.problems);
                assert!(o.problems.is_empty(), "{:?}", o.problems);
                assert!(!cache.join("top-link").exists() || !link, "the link itself goes");
            }
            // the bin holds its folder open
            drop(bin);
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    /// PR 23 review: what Clear's first pick by age leaves among the folder's own items is
    /// counted once each, by why: newer than the age limit (a new file; an old folder holding
    /// one), or a problem for what can't be told old (a folder that can't be read, an odd name).
    #[test]
    fn clear_counts_what_its_first_pick_leaves_by_why() {
        let (base, _cleanup) = race_fixture("sprawl-clear-first-pick");
        let cache = base.join("cache");
        std::fs::write(cache.join("fresh.bin"), b"new").unwrap();
        std::fs::create_dir(cache.join("young")).unwrap();
        std::fs::write(cache.join("young").join("x.bin"), b"new").unwrap();
        std::fs::write(cache.join("young").join("y.bin"), b"new").unwrap();
        aged(&cache.join("young"), 40);
        let locked = cache.join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::write(locked.join("z.bin"), b"old").unwrap();
        aged(&locked.join("z.bin"), 40);
        aged(&locked, 40);
        let deny = std::process::Command::new("icacls").arg(&locked).args(["/deny", "*S-1-1-0:(RD)"]).output().unwrap();
        assert!(deny.status.success(), "{deny:?}");
        let c = cache.display().to_string();
        let odd = PathBuf::from(if c.starts_with(r"\\?\") { c } else { format!(r"\\?\{c}") }).join("odd.");
        std::fs::write(&odd, b"old").unwrap();
        aged(&odd, 40);
        let o = run_with(&cache, &Action::Clear { days: 7 }, &Spare::default(), None, &AtomicBool::new(false), &mut |_| {});
        let _ = std::process::Command::new("icacls").arg(&locked).arg("/reset").output();
        assert!(cache.join("fresh.bin").exists() && cache.join("young").join("x.bin").exists() && locked.join("z.bin").exists() && std::fs::symlink_metadata(&odd).is_ok(), "all of them stay: {:?}", o.problems);
        assert_eq!((o.freed, o.files), (128, 4), "the old ones go: {:?}", o.problems);
        assert_eq!((o.kept_recent, o.kept_new), (2, 0), "a new file and an old folder holding new ones, once each: {:?}", o.problems);
        assert_eq!(o.problems.len(), 2, "{:?}", o.problems);
        assert!(o.problems.iter().any(|p| p.contains("locked") && p.contains("its age couldn't be read")), "{:?}", o.problems);
        assert!(o.problems.iter().any(|p| p.contains("odd.") && p.contains("dot or space")), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// PR 23 review: an item that arrives in a folder after the walk listed it keeps the folder
    /// (145) and is counted, once, as new; what the walk left there itself (an old file written
    /// after the cut) is counted where it was left, and not again.
    #[test]
    fn clear_counts_what_arrives_in_a_folder_after_it_was_listed() {
        let (base, _cleanup) = race_fixture("sprawl-clear-arrived");
        let old = base.join("cache").join("old");
        let at = old.clone();
        AFTER_LIST.with(|h| {
            *h.borrow_mut() = Some(Box::new(move |p: &Path| {
                if p == at {
                    std::fs::write(at.join("arrived.bin"), b"late").unwrap();
                }
            }))
        });
        let a = old.join("a.bin");
        AFTER_CUT.with(|h| *h.borrow_mut() = Some(Box::new(move || appended(&a))));
        let o = run_with(&base.join("cache"), &Action::Clear { days: 7 }, &Spare::default(), None, &AtomicBool::new(false), &mut |_| {});
        AFTER_LIST.with(|h| *h.borrow_mut() = None);
        assert!(old.join("arrived.bin").exists() && old.join("a.bin").exists(), "{:?}", o.problems);
        assert!(!old.join("b.bin").exists() && !old.join("deep").exists(), "the old ones beside them go");
        assert_eq!((o.kept_recent, o.kept_new), (1, 1), "{:?}", o.problems);
        assert!(o.problems.is_empty(), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The same for Remove's own folder: what arrives after it was listed stays and is counted.
    #[test]
    fn remove_counts_what_arrives_in_its_folder_after_it_was_listed() {
        let (base, o, _cleanup) = race("sprawl-remove-arrived", &Action::Remove, false, |base| std::fs::write(base.join(r"cache\arrived.bin"), b"late").unwrap());
        let cache = base.join("cache");
        assert!(cache.join("arrived.bin").exists(), "{:?}", o.problems);
        assert!(!cache.join("old").exists() && !cache.join("top.bin").exists(), "the rest goes");
        assert_eq!((o.freed, o.files, o.kept_new), (128, 4, 1), "{:?}", o.problems);
        assert!(o.problems.is_empty(), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// PR 23 round 4: one of Clear's own folders whose listing fails part-way (through the test
    /// seam: Windows gives no way to make one) can't be told old by its first pick: it stays
    /// whole, said as a problem and not as kept by age, and Preview leaves it too.
    #[test]
    fn clear_keeps_a_folder_its_first_pick_could_read_only_in_part() {
        let (base, _cleanup) = race_fixture("sprawl-clear-age-part");
        let cache = base.join("cache");
        let old = cache.join("old");
        let at = old.clone();
        UNREAD_IN.with(|h| *h.borrow_mut() = Some(Box::new(move |p: &Path| usize::from(p == at))));
        let action = Action::Clear { days: 7 };
        let p = preview(&cache, &action, &Spare::default(), 0).unwrap();
        let o = run_with(&cache, &action, &Spare::default(), None, &AtomicBool::new(false), &mut |_| {});
        UNREAD_IN.with(|h| *h.borrow_mut() = None);
        assert!(old.join("a.bin").exists() && old.join("b.bin").exists() && old.join("deep").join("c.bin").exists(), "it stays whole: {:?}", o.problems);
        assert_eq!((o.freed, o.files, o.kept_recent, o.kept_new), (5, 1, 0, 0), "{:?}", o.problems);
        assert_eq!((p.bytes, p.files), (o.freed, o.files), "Preview agrees");
        assert_eq!(o.problems.len(), 1, "{:?}", o.problems);
        assert!(o.problems[0].contains("old") && o.problems[0].contains("its age couldn't be read (1 of its entries couldn't be read)"), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// PR 23 round 4: Clear's first pick never lists a cloud or offline folder (listing it can
    /// download it), so it can't tell the age of the item it is in: that root child stays whole,
    /// old neighbours included, said as a problem and not as kept by age; one that is itself a
    /// root child stays with its reason. Preview agrees. All of it is old by every time.
    #[test]
    fn clear_keeps_whole_what_holds_a_cloud_folder_it_doesnt_list() {
        use std::os::windows::fs::OpenOptionsExt;
        let (base, _cleanup) = race_fixture("sprawl-clear-age-cloud");
        let cache = base.join("cache");
        let old = cache.join("old");
        let (inner, top) = (old.join("cloud"), cache.join("cloud2"));
        for c in [&inner, &top] {
            std::fs::create_dir(c).unwrap();
            std::fs::write(c.join("in.bin"), b"old").unwrap();
            aged(&c.join("in.bin"), 40);
            // FILE_WRITE_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS; a folder, offline
            let f = std::fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(c).unwrap();
            win::set_attributes(&f, DIRECTORY | 0x1000).unwrap();
            drop(f);
            assert_ne!(win::open_attrs(c).unwrap().1.attrs & crate::dupes::NOT_LOCAL, 0, "the folder is marked offline");
            aged(c, 40);
        }
        aged(&old, 40);
        // every folder listed, by Preview and the run
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<PathBuf>::new()));
        let log = seen.clone();
        UNREAD_IN.with(|h| *h.borrow_mut() = Some(Box::new(move |p: &Path| { log.borrow_mut().push(p.to_path_buf()); 0 })));
        let action = Action::Clear { days: 7 };
        let p = preview(&cache, &action, &Spare::default(), 0).unwrap();
        let o = run_with(&cache, &action, &Spare::default(), None, &AtomicBool::new(false), &mut |_| {});
        UNREAD_IN.with(|h| *h.borrow_mut() = None);
        assert!(!seen.borrow().iter().any(|p| p.ends_with("cloud") || p.ends_with("cloud2")), "a cloud folder is never listed: {:?}", seen.borrow());
        assert!(seen.borrow().iter().any(|p| p.ends_with("old")), "the folder holding it is: {:?}", seen.borrow());
        assert!(inner.join("in.bin").exists() && top.join("in.bin").exists(), "{:?}", o.problems);
        assert!(old.join("a.bin").exists() && old.join("b.bin").exists() && old.join("deep").join("c.bin").exists(), "what is old beside it stays: {:?}", o.problems);
        assert_eq!((o.freed, o.files, o.kept_recent, o.kept_new), (5, 1, 0, 0), "only top.bin goes: {:?}", o.problems);
        assert_eq!((p.bytes, p.files), (o.freed, o.files), "Preview agrees");
        assert_eq!(o.problems.len(), 2, "{:?}", o.problems);
        assert!(o.problems.iter().any(|p| p.contains(r"cache\old:") && p.contains("it holds a cloud or offline folder") && p.contains("so its age can't be told")), "{:?}", o.problems);
        assert!(o.problems.iter().any(|p| p.contains("cloud2:") && p.contains("left alone: a cloud or offline folder")), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// PR 27: Clear's first pick doesn't list a folder with a reparse point that isn't a link
    /// (a cloud folder's tag can come without any cloud or offline bit), so, as with a cloud
    /// folder, it can't tell the age of the item it is in: that root child stays whole, old
    /// neighbours included, said as a problem; one that is itself a root child stays with its
    /// reason. A link is not such a folder: the root child holding one is still cleared, the
    /// link removed as itself. Preview agrees. All of it is old by every time.
    #[test]
    fn clear_keeps_whole_what_holds_a_special_folder_it_doesnt_list() {
        let (base, _cleanup) = race_fixture("sprawl-clear-age-special");
        let cache = base.join("cache");
        let old = cache.join("old");
        let (inner, top) = (old.join("special"), cache.join("special2"));
        let mut tags = Vec::new();
        for c in [&inner, &top] {
            std::fs::create_dir(c).unwrap();
            std::fs::write(c.join("in.bin"), b"old").unwrap();
            aged(&c.join("in.bin"), 40);
            tags.push(win::set_test_reparse(c).unwrap());
            let info = win::open_attrs(c).unwrap().1;
            assert!(info.attrs & REPARSE != 0 && info.tag & NAME_SURROGATE == 0 && info.attrs & crate::dupes::NOT_LOCAL == 0, "{:#x} {:#x}", info.attrs, info.tag);
            aged(c, 40);
        }
        aged(&old, 40);
        // a root child holding an old file and a junction
        let (linked, target) = (cache.join("linked"), base.join("target"));
        std::fs::create_dir(&linked).unwrap();
        std::fs::create_dir(&target).unwrap();
        std::fs::write(linked.join("l.bin"), vec![0u8; 4]).unwrap();
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(linked.join("j")).arg(&target).output();
        assert!(made.as_ref().is_ok_and(|o| o.status.success()), "this test needs mklink /J to work: {made:?}");
        for p in [linked.join("l.bin"), linked.join("j"), linked.clone()] {
            aged(&p, 40);
        }
        let action = Action::Clear { days: 7 };
        let p = preview(&cache, &action, &Spare::default(), 0).unwrap();
        let o = run_with(&cache, &action, &Spare::default(), None, &AtomicBool::new(false), &mut |_| {});
        assert!(inner.join("in.bin").exists() && top.join("in.bin").exists(), "{:?}", o.problems);
        assert!(old.join("a.bin").exists() && old.join("b.bin").exists() && old.join("deep").join("c.bin").exists(), "what is old beside it stays: {:?}", o.problems);
        assert!(!linked.exists() && target.exists(), "the folder holding a link is cleared: {:?}", o.problems);
        assert_eq!((o.freed, o.files, o.kept_recent, o.kept_new), (9, 2, 0, 0), "only top.bin and l.bin go: {:?}", o.problems);
        assert_eq!((p.bytes, p.files), (o.freed, o.files), "Preview agrees");
        assert_eq!(o.problems.len(), 2, "{:?}", o.problems);
        assert!(o.problems.contains(&format!("{}: left as it is: it holds a special folder that isn't a link ({}), so its age can't be told", old.display(), inner.display())), "{:?}", o.problems);
        assert!(o.problems.contains(&format!("{}: {SPECIAL_FOLDER}", top.display())), "{:?}", o.problems);
        drop(tags);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Fable and Astra on PR 27: an item picked by itself beneath a folder the run won't go
    /// through (one marked offline, a junction) is refused by the run's check of the folders
    /// above it, and Preview, which counted it, now counts nothing for it too; beneath plain
    /// folders both count it. Remove of a file, and Clear of a folder.
    #[test]
    fn preview_of_an_item_below_a_guarded_folder_counts_what_the_run_frees() {
        use std::os::windows::fs::OpenOptionsExt;
        let (base, _cleanup) = crate::fixtures::dir("sprawl-preview-guarded");
        let (offline, target, plain) = (base.join("offline"), base.join("target"), base.join("plain"));
        for d in [&offline, &target, &plain] {
            std::fs::create_dir_all(d.join("sub")).unwrap();
            std::fs::write(d.join("f.bin"), vec![0u8; 13]).unwrap();
            std::fs::write(d.join("sub").join("s.bin"), vec![0u8; 7]).unwrap();
        }
        // FILE_WRITE_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS; a folder, offline
        let f = std::fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(&offline).unwrap();
        win::set_attributes(&f, DIRECTORY | 0x1000).unwrap();
        drop(f);
        assert_ne!(win::open_attrs(&offline).unwrap().1.attrs & crate::dupes::NOT_LOCAL, 0, "the folder is marked offline");
        let link = base.join("link");
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&target).output();
        assert!(made.as_ref().is_ok_and(|o| o.status.success()), "this test needs mklink /J to work: {made:?}");
        for (above, guarded) in [(&offline, true), (&link, true), (&plain, false)] {
            for (item, action, size) in [(above.join("f.bin"), Action::Remove, 13), (above.join("sub"), Action::Clear { days: 0 }, 7)] {
                let p = preview(&item, &action, &Spare::default(), 0).unwrap();
                let o = run(&item, &action, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
                assert_eq!((p.bytes, p.files), (o.freed, o.files), "{}: Preview counts what the run frees: {:?}", item.display(), o.problems);
                if guarded {
                    assert_eq!((o.freed, o.files), (0, 0), "{}: {:?}", item.display(), o.problems);
                    assert!(o.problems.len() == 1 && o.problems[0].contains("junction or reparse point"), "{}: {:?}", item.display(), o.problems);
                } else {
                    assert_eq!((o.freed, o.files), (size, 1), "{}: {:?}", item.display(), o.problems);
                }
            }
        }
        assert!(offline.join("f.bin").exists() && target.join("f.bin").exists() && target.join("sub").join("s.bin").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// PR 23 round 4: the recount of a folder left not empty (145) opens nothing once Stop is
    /// pressed.
    #[test]
    fn arrived_reads_nothing_once_stop_is_pressed() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-arrived-stop");
        std::fs::write(base.join("a.bin"), b"a").unwrap();
        let was = listed(&[base.join("a.bin")], true, true);
        std::fs::write(base.join("late.bin"), b"late").unwrap();
        let mut o = Outcome::default();
        assert_eq!(arrived(&base, was.as_ref(), &AtomicBool::new(false), &mut o), 1, "what arrived is counted");
        assert_eq!(arrived(&base, was.as_ref(), &AtomicBool::new(true), &mut o), 0, "Stop pressed: nothing is read");
        assert!(o.problems.is_empty(), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// PR 23 round 4: a file the walk left (written after the cut), renamed in its folder before
    /// the folder is deleted, keeps it (145) and is counted once, where it was left: neither at a
    /// name the listing didn't hold, nor at the name of a file the walk took.
    #[test]
    fn clear_counts_a_kept_file_renamed_in_its_folder_once() {
        for to in ["renamed.bin", "b.bin"] {
            let (base, _cleanup) = race_fixture(&format!("sprawl-clear-kept-renamed-{}", &to[..1]));
            let old = base.join("cache").join("old");
            let (deep, from, onto) = (old.join("deep"), old.join("a.bin"), old.join(to));
            AFTER_LIST.with(|h| {
                *h.borrow_mut() = Some(Box::new(move |p: &Path| {
                    // the walk met a.bin (left it) and b.bin (took it) before it lists deep
                    if p == deep {
                        assert!(from.exists() && !old.join("b.bin").exists(), "the walk is past a.bin and b.bin");
                        std::fs::rename(&from, &onto).unwrap();
                    }
                }))
            });
            let a = base.join(r"cache\old\a.bin");
            AFTER_CUT.with(|h| *h.borrow_mut() = Some(Box::new(move || appended(&a))));
            let o = run_with(&base.join("cache"), &Action::Clear { days: 7 }, &Spare::default(), None, &AtomicBool::new(false), &mut |_| {});
            AFTER_LIST.with(|h| *h.borrow_mut() = None);
            let old = base.join("cache").join("old");
            assert_eq!(std::fs::metadata(old.join(to)).map(|m| m.len()).ok(), Some(101), "{to}: it stays: {:?}", o.problems);
            assert_eq!((o.freed, o.files, o.kept_recent, o.kept_new), (28, 3, 1, 0), "{to}: once, as kept by age: {:?}", o.problems);
            assert!(o.problems.is_empty(), "{to}: {:?}", o.problems);
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    /// PR 23 round 4: what the walk took isn't among what it left: another name of a file it
    /// took (`b.bin`, with a name outside the cache), moved into the folder after the walk took
    /// that one, arrived, and is counted.
    #[test]
    fn clear_counts_another_name_of_a_file_it_took_that_arrives() {
        let (base, _cleanup) = race_fixture("sprawl-clear-took-name-arrives");
        let old = base.join("cache").join("old");
        let elsewhere = base.join("elsewhere.bin");
        std::fs::hard_link(old.join("b.bin"), &elsewhere).unwrap();
        // a new name moves the file's change time and its folder's write time: old again
        aged(&old.join("b.bin"), 40);
        aged(&old, 40);
        let (deep, onto) = (old.join("deep"), old.join("moved.bin"));
        AFTER_LIST.with(|h| {
            *h.borrow_mut() = Some(Box::new(move |p: &Path| {
                if p == deep {
                    assert!(!p.parent().unwrap().join("b.bin").exists(), "the walk took b.bin");
                    std::fs::rename(&elsewhere, &onto).unwrap();
                }
            }))
        });
        let o = run_with(&base.join("cache"), &Action::Clear { days: 7 }, &Spare::default(), None, &AtomicBool::new(false), &mut |_| {});
        AFTER_LIST.with(|h| *h.borrow_mut() = None);
        assert!(old.join("moved.bin").exists() && !old.join("a.bin").exists(), "{:?}", o.problems);
        // b.bin's data stayed with its other name: it freed nothing
        assert_eq!((o.freed, o.files, o.kept_recent, o.kept_new), (108, 4, 0, 1), "{:?}", o.problems);
        assert!(o.problems.is_empty(), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// PR 23 round 4: a folder left not empty (145) by what arrived after it was listed, which
    /// then can't be listed again to count that, says so.
    #[test]
    fn clear_says_when_a_folder_it_left_cant_be_listed_again() {
        let (base, _cleanup) = race_fixture("sprawl-clear-arrived-unlisted");
        let old = base.join("cache").join("old");
        let at = old.clone();
        AFTER_LIST.with(|h| {
            *h.borrow_mut() = Some(Box::new(move |p: &Path| {
                if p == at {
                    std::fs::write(at.join("arrived.bin"), b"late").unwrap();
                    let deny = std::process::Command::new("icacls").arg(&at).args(["/deny", "*S-1-1-0:(RD)"]).output().unwrap();
                    assert!(deny.status.success(), "{deny:?}");
                }
            }))
        });
        let o = run_with(&base.join("cache"), &Action::Clear { days: 7 }, &Spare::default(), None, &AtomicBool::new(false), &mut |_| {});
        AFTER_LIST.with(|h| *h.borrow_mut() = None);
        let _ = std::process::Command::new("icacls").arg(&old).arg("/reset").output();
        assert!(old.join("arrived.bin").exists() && !old.join("a.bin").exists(), "{:?}", o.problems);
        assert_eq!((o.freed, o.files, o.kept_new), (128, 4, 0), "{:?}", o.problems);
        assert_eq!(o.problems.len(), 1, "{:?}", o.problems);
        assert!(o.problems[0].contains("old") && o.problems[0].contains("couldn't be read to count it"), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// PR 23 round 4: the same when it can be listed again only in part (through the test seam):
    /// that is said, and what was read is counted.
    #[test]
    fn clear_says_when_a_folder_it_left_is_listed_again_only_in_part() {
        let (base, _cleanup) = race_fixture("sprawl-clear-arrived-part");
        let old = base.join("cache").join("old");
        let at = old.clone();
        AFTER_LIST.with(|h| {
            *h.borrow_mut() = Some(Box::new(move |p: &Path| {
                if p == at {
                    std::fs::write(at.join("arrived.bin"), b"late").unwrap();
                    // from now on: the next listing of it is the recount's
                    let again = at.clone();
                    UNREAD_IN.with(|h| *h.borrow_mut() = Some(Box::new(move |p: &Path| usize::from(p == again))));
                }
            }))
        });
        let o = run_with(&base.join("cache"), &Action::Clear { days: 7 }, &Spare::default(), None, &AtomicBool::new(false), &mut |_| {});
        AFTER_LIST.with(|h| *h.borrow_mut() = None);
        UNREAD_IN.with(|h| *h.borrow_mut() = None);
        assert!(old.join("arrived.bin").exists() && !old.join("a.bin").exists(), "{:?}", o.problems);
        assert_eq!((o.freed, o.files, o.kept_new), (128, 4, 1), "{:?}", o.problems);
        assert_eq!(o.problems.len(), 1, "{:?}", o.problems);
        assert!(o.problems[0].contains("old") && o.problems[0].contains("1 item in it couldn't be read"), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// PR 23 round 4 deleted a folder with a reparse point that isn't a link as one item (145
    /// when it wasn't empty). Fable and Astra on PR 27: a cloud folder's tag can come without any
    /// cloud or offline bit, so every such folder now stays when deleting for good, as it does
    /// with the Recycle Bin, empty or not, never walked: met in the folder cleaned (Remove, Clear
    /// of everything), deeper in it, or as the item itself; said as left alone. Preview agrees:
    /// it counts nothing for one, and the run frees nothing by it.
    #[test]
    fn deleting_for_good_leaves_a_special_folder_that_isnt_a_link() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-remove-special");
        let special = |p: &Path, full: bool| {
            std::fs::create_dir_all(p).unwrap();
            if full {
                std::fs::write(p.join("inside.bin"), b"inside").unwrap();
            }
            let tag = win::set_test_reparse(p).unwrap();
            let info = win::open_attrs(p).unwrap().1;
            assert!(
                info.attrs & (DIRECTORY | REPARSE) == DIRECTORY | REPARSE && info.tag & NAME_SURROGATE == 0 && info.attrs & crate::dupes::NOT_LOCAL == 0,
                "a special folder, not a link, with no cloud or offline bit: {:#x} {:#x}",
                info.attrs,
                info.tag
            );
            tag
        };
        let mut tags = Vec::new();
        for (name, action) in [("remove", Action::Remove), ("clear", Action::Clear { days: 0 })] {
            let cache = base.join(name);
            let (empty, full, deep) = (cache.join("empty"), cache.join("full"), cache.join("sub").join("special"));
            tags.push(special(&empty, false));
            tags.push(special(&full, true));
            tags.push(special(&deep, false));
            std::fs::write(cache.join("x.bin"), vec![0u8; 11]).unwrap();
            let p = preview(&cache, &action, &Spare::default(), 0).unwrap();
            let o = run(&cache, &action, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
            assert!(empty.exists() && full.join("inside.bin").exists() && deep.exists(), "{name}: the special folders stay: {:?}", o.problems);
            assert!(!cache.join("x.bin").exists(), "{name}: {:?}", o.problems);
            assert_eq!((o.freed, o.files, o.kept_new, o.recycled), (11, 1, 0, 0), "{name}: {:?}", o.problems);
            assert_eq!((p.bytes, p.files), (o.freed, o.files), "{name}: Preview agrees");
            assert_eq!(o.problems.len(), 3, "{name}: {:?}", o.problems);
            for c in [&empty, &full, &deep] {
                assert!(o.problems.contains(&format!("{}: {SPECIAL_FOLDER}", c.display())), "{name}: {:?}", o.problems);
            }
        }
        // the special folder itself, deleted for good, empty or not
        for top in [base.join("remove").join("empty"), base.join("remove").join("full")] {
            let p = preview(&top, &Action::Remove, &Spare::default(), 0).unwrap();
            let o = run(&top, &Action::Remove, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
            assert!(top.exists(), "{:?}", o.problems);
            assert_eq!((o.freed, o.files, p.bytes, p.files), (0, 0, 0, 0), "{:?}", o.problems);
            assert_eq!(o.problems, vec![format!("{}: {SPECIAL_FOLDER}", top.display())]);
        }
        drop(tags);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Fable and Astra on PR 27: a folder link that is cloud or offline stays when deleting for
    /// good, said as a link, met in the folder cleaned (Remove, Clear of everything) or as the
    /// item itself; what it points to is untouched. A link that isn't is still removed as
    /// itself. Preview counts nothing for either.
    #[test]
    fn deleting_for_good_leaves_an_offline_link() {
        use std::os::windows::fs::OpenOptionsExt;
        let (base, _cleanup) = crate::fixtures::dir("sprawl-remove-offline-link");
        let target = base.join("target");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("precious.txt"), b"keep me").unwrap();
        let junction = |p: &Path| {
            let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(p).arg(&target).output();
            assert!(made.as_ref().is_ok_and(|o| o.status.success()), "this test needs mklink /J to work: {made:?}");
        };
        let offline_junction = |p: &Path| {
            junction(p);
            // FILE_WRITE_ATTRIBUTES; FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT
            let f = std::fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000 | 0x0020_0000).open(p).unwrap();
            win::set_attributes(&f, DIRECTORY | 0x1000).unwrap();
            drop(f);
            let info = win::open_attrs(p).unwrap().1;
            assert!(
                info.attrs & (DIRECTORY | REPARSE) == DIRECTORY | REPARSE && info.tag & NAME_SURROGATE != 0 && info.attrs & crate::dupes::NOT_LOCAL != 0,
                "a folder link marked offline: {:#x} {:#x}",
                info.attrs,
                info.tag
            );
        };
        for (name, action) in [("remove", Action::Remove), ("clear", Action::Clear { days: 0 })] {
            let cache = base.join(name);
            std::fs::create_dir_all(cache.join("sub")).unwrap();
            let (top, deep, plain) = (cache.join("offline"), cache.join("sub").join("offline"), cache.join("plain"));
            offline_junction(&top);
            offline_junction(&deep);
            junction(&plain);
            std::fs::write(cache.join("x.bin"), vec![0u8; 11]).unwrap();
            let p = preview(&cache, &action, &Spare::default(), 0).unwrap();
            let o = run(&cache, &action, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
            assert!(top.exists() && deep.exists(), "{name}: the offline links stay: {:?}", o.problems);
            assert!(std::fs::symlink_metadata(&plain).is_err(), "{name}: a link that isn't offline goes as itself: {:?}", o.problems);
            assert!(target.join("precious.txt").exists(), "{name}: what they point to is untouched");
            assert!(!cache.join("x.bin").exists(), "{name}: {:?}", o.problems);
            assert_eq!((o.freed, o.files, o.kept_new, o.recycled), (11, 1, 0, 0), "{name}: {:?}", o.problems);
            assert_eq!((p.bytes, p.files), (o.freed, o.files), "{name}: Preview agrees");
            assert_eq!(o.problems.len(), 2, "{name}: {:?}", o.problems);
            for c in [&top, &deep] {
                assert!(o.problems.contains(&format!("{}: left alone: an offline link", c.display())), "{name}: {:?}", o.problems);
            }
        }
        // the offline link itself, deleted for good
        let top = base.join("remove").join("offline");
        let p = preview(&top, &Action::Remove, &Spare::default(), 0).unwrap();
        let o = run(&top, &Action::Remove, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
        assert!(top.exists() && target.join("precious.txt").exists(), "{:?}", o.problems);
        assert_eq!((o.freed, o.files, p.bytes, p.files), (0, 0, 0, 0), "{:?}", o.problems);
        assert_eq!(o.problems, vec![format!("{}: left alone: an offline link", top.display())]);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Fable on PR 23: the test tag comes off when its guard is dropped, also when the test
    /// panics while it is on, so the fixture folder isn't left with a tag no filter owns. The tag
    /// is put on and seen on before the test that panics, so a failure to set it up can't pass.
    #[test]
    fn a_test_reparse_tag_comes_off_when_the_test_panics() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-reparse-guard");
        let special = base.join("special");
        std::fs::create_dir(&special).unwrap();
        let tag = win::set_test_reparse(&special).unwrap();
        assert_ne!(win::open_attrs(&special).unwrap().1.attrs & REPARSE, 0, "the tag is on");
        let r = std::panic::catch_unwind(move || {
            let _tag = tag;
            panic!("a test failing while the tag is on");
        });
        assert!(r.is_err(), "the test inside panicked");
        assert_eq!(win::open_attrs(&special).unwrap().1.attrs & REPARSE, 0, "the tag came off");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Fable on PR 23: a folder that is both a reparse point and cloud or offline stays when
    /// deleting for good (as it does with the Recycle Bin), met in the folder cleaned (Remove,
    /// and Clear of everything), deeper in it, or as the item itself; said as left alone. Each
    /// is empty: what goes as one item is what would have gone. Preview agrees: it counts
    /// nothing for one, and the run frees nothing by it.
    #[test]
    fn deleting_for_good_leaves_a_cloud_folder_that_is_a_reparse_point() {
        use std::os::windows::fs::OpenOptionsExt;
        let (base, _cleanup) = crate::fixtures::dir("sprawl-remove-cloud-reparse");
        // an empty folder with a tag that isn't a link, and marked offline
        let cloud = |p: &Path| {
            std::fs::create_dir_all(p).unwrap();
            let tag = win::set_test_reparse(p).unwrap();
            // FILE_WRITE_ATTRIBUTES; FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT
            let f = std::fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000 | 0x0020_0000).open(p).unwrap();
            win::set_attributes(&f, DIRECTORY | 0x1000).unwrap();
            drop(f);
            let info = win::open_attrs(p).unwrap().1;
            assert!(
                info.attrs & (DIRECTORY | REPARSE) == DIRECTORY | REPARSE && info.tag & NAME_SURROGATE == 0 && info.attrs & crate::dupes::NOT_LOCAL != 0,
                "a cloud folder with a reparse point: {:#x} {:#x}",
                info.attrs,
                info.tag
            );
            tag
        };
        let mut tags = Vec::new();
        for (name, action) in [("remove", Action::Remove), ("clear", Action::Clear { days: 0 })] {
            let cache = base.join(name);
            let (top, deep) = (cache.join("cloud"), cache.join("sub").join("cloud"));
            tags.push(cloud(&top));
            tags.push(cloud(&deep));
            std::fs::write(cache.join("x.bin"), vec![0u8; 11]).unwrap();
            let p = preview(&cache, &action, &Spare::default(), 0).unwrap();
            let o = run(&cache, &action, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
            assert!(top.exists() && deep.exists(), "{name}: the cloud folders stay: {:?}", o.problems);
            assert!(!cache.join("x.bin").exists(), "{name}: {:?}", o.problems);
            assert_eq!((o.freed, o.files, o.kept_new, o.recycled), (11, 1, 0, 0), "{name}: {:?}", o.problems);
            assert_eq!((p.bytes, p.files), (o.freed, o.files), "{name}: Preview agrees");
            assert_eq!(o.problems.len(), 2, "{name}: {:?}", o.problems);
            for c in [&top, &deep] {
                assert!(o.problems.iter().any(|p| p.starts_with(&format!("{}:", c.display())) && p.ends_with("left alone: a cloud or offline folder")), "{name}: {:?}", o.problems);
            }
        }
        // the cloud folder itself, deleted for good
        let top = base.join("remove").join("cloud");
        let p = preview(&top, &Action::Remove, &Spare::default(), 0).unwrap();
        let o = run(&top, &Action::Remove, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
        assert!(top.exists(), "{:?}", o.problems);
        assert_eq!((o.freed, o.files, p.bytes, p.files), (0, 0, 0, 0), "{:?}", o.problems);
        assert_eq!(o.problems, vec![format!("{}: left alone: a cloud or offline folder", top.display())]);
        drop(tags);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Fable and Astra on PR 27: a cloud or offline file (here marked offline, as a placeholder
    /// is) stays when deleting for good, as it does with the Recycle Bin: deleting an online-only
    /// file deletes it in the cloud and on every device it syncs to, for next to no space here.
    /// Met in the folder cleaned (Remove, Clear of everything, Match), or as the item itself.
    /// Preview agrees: it counts nothing for one, and the run frees nothing by it.
    #[test]
    fn deleting_for_good_leaves_a_cloud_or_offline_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let (base, _cleanup) = crate::fixtures::dir("sprawl-remove-cloud-file");
        let placeholder = |p: &Path| {
            std::fs::write(p, vec![0u8; 13]).unwrap();
            // FILE_WRITE_ATTRIBUTES; FILE_FLAG_OPEN_REPARSE_POINT; FILE_ATTRIBUTE_OFFLINE
            let f = std::fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0020_0000).open(p).unwrap();
            win::set_attributes(&f, 0x1000).unwrap();
            drop(f);
            let info = win::open_attrs(p).unwrap().1;
            assert!(info.attrs & DIRECTORY == 0 && info.attrs & crate::dupes::NOT_LOCAL != 0, "a file marked offline: {:#x}", info.attrs);
        };
        let actions = [("remove", Action::Remove), ("clear", Action::Clear { days: 0 }), ("match", Action::Match { pattern: "*.bin".into() })];
        for (name, action) in actions {
            let cache = base.join(name);
            std::fs::create_dir_all(cache.join("sub")).unwrap();
            let (top, deep) = (cache.join("ph.bin"), cache.join("sub").join("ph.bin"));
            placeholder(&top);
            placeholder(&deep);
            std::fs::write(cache.join("x.bin"), vec![0u8; 11]).unwrap();
            let p = preview(&cache, &action, &Spare::default(), 0).unwrap();
            let o = run(&cache, &action, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
            assert!(top.exists() && deep.exists(), "{name}: the offline files stay: {:?}", o.problems);
            assert!(!cache.join("x.bin").exists(), "{name}: {:?}", o.problems);
            assert_eq!((o.freed, o.files, o.kept_new, o.recycled), (11, 1, 0, 0), "{name}: {:?}", o.problems);
            assert_eq!((p.bytes, p.logical, p.files), (o.freed, 11, o.files), "{name}: Preview agrees");
            assert_eq!(o.problems.len(), 2, "{name}: {:?}", o.problems);
            for c in [&top, &deep] {
                assert!(o.problems.contains(&format!("{}: left alone: a cloud or offline file", c.display())), "{name}: {:?}", o.problems);
            }
        }
        // the offline file itself, deleted for good
        let top = base.join("remove").join("ph.bin");
        let p = preview(&top, &Action::Remove, &Spare::default(), 0).unwrap();
        let o = run(&top, &Action::Remove, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
        assert!(top.exists(), "{:?}", o.problems);
        assert_eq!((o.freed, o.files, p.bytes, p.logical, p.files), (0, 0, 0, 0, 0), "{:?}", o.problems);
        assert_eq!(o.problems, vec![format!("{}: left alone: a cloud or offline file", top.display())]);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn deep_folders_dont_overflow() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-deep");
        let mut p = base.clone();
        for _ in 0..1200 {
            p.push("d");
        }
        // std makes the long paths work
        if std::fs::create_dir_all(&p).is_ok() {
            std::fs::write(p.join("f.bin"), b"abc").unwrap();
            let o = run(&base, &Action::Remove, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
            assert_eq!(o.freed, 3, "{:?}", o.problems);
            assert!(!base.exists());
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A leftover test browser profile in a build folder (not in AppData: under the repository's
    /// own target folder): what is on the never-list only by its name (cookies, a disk image)
    /// stays unless the Spare names it as warned about (a Delete picked by hand), both one by one
    /// and as one move to the bin. What the warning didn't name stays.
    #[test]
    fn named_items_go_only_when_warned() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        let base = repo.join("target").join(format!("sprawl-named-ok-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let prof = base.join("target").join("work-mux").join("resume-mse-chrome");
        if never().in_app_data(&prof.to_string_lossy()) {
            eprintln!("skipped: the checkout is inside AppData, and this test needs a folder outside it");
            return;
        }
        let make = || {
            std::fs::create_dir_all(prof.join("Default").join("Network")).unwrap();
            std::fs::write(prof.join("Default").join("Login Data"), vec![0u8; 10]).unwrap();
            std::fs::write(prof.join("Default").join("Network").join("Cookies"), vec![0u8; 20]).unwrap();
            std::fs::write(prof.join("disk.vhdx"), vec![0u8; 30]).unwrap();
            std::fs::write(prof.join("a.txt"), vec![0u8; 40]).unwrap();
        };
        make();
        // as every clean-up, the Advisor, Overwrite and Search's other drives: the named items stay
        let o = run(&prof, &Action::Remove, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
        assert_eq!(o.kept_protected, 3, "{:?}", o.problems);
        assert!(prof.join("Default").join("Network").join("Cookies").exists() && prof.join("disk.vhdx").exists());
        assert!(prof.join("Default").join("Login Data").exists(), "a profile's Login Data, by its folder's name");
        assert!(!prof.join("a.txt").exists());
        // warned about another spelling of one (round 12 #3: a grant matches exactly): all stay
        make();
        let other_case = Spare { warned: Some(warned_set([prof.join("DISK.vhdx")])), ..Default::default() };
        let o = run(&prof, &Action::Remove, &other_case, &AtomicBool::new(false), &mut |_| {});
        assert_eq!(o.kept_protected, 3, "{:?}", o.problems);
        assert!(prof.join("disk.vhdx").exists(), "a warning for DISK.vhdx doesn't grant disk.vhdx");
        // warned about one of them, as named: the others stay
        let only_disk = Spare { warned: Some(warned_set([prof.join("disk.vhdx")])), ..Default::default() };
        let o = run(&prof, &Action::Remove, &only_disk, &AtomicBool::new(false), &mut |_| {});
        assert_eq!(o.kept_protected, 2, "{:?}", o.problems);
        assert!(!prof.join("disk.vhdx").exists() && prof.join("Default").join("Network").join("Cookies").exists());
        // a look-alike name (a Kelvin sign for the K) is not the warned item
        assert!(within_ascii(Path::new(r"C:\X\K.VHDX"), Path::new(r"c:\x\k.vhdx")));
        assert!(!within_ascii(Path::new(r"c:\x\k.vhdx"), Path::new("c:\\x\\\u{212A}.vhdx")));
        assert!(within_ascii(Path::new(r"c:\x\a\b"), Path::new(r"C:\X\A")) && !within_ascii(Path::new(r"c:\x\ab"), Path::new(r"c:\x\a")));
        // warned about the whole folder: all of it goes
        make();
        let warned = Spare { warned: Some(warned_set([prof.clone()])), ..Default::default() };
        let o = run(&prof, &Action::Remove, &warned, &AtomicBool::new(false), &mut |_| {});
        assert_eq!(o.kept_protected, 0, "{:?}", o.problems);
        assert!(!prof.exists(), "{:?}", o.problems);
        // and to the Recycle Bin as one move: `whole` doesn't hold it back
        make();
        assert!(whole(&prof, &Spare::default(), &AtomicBool::new(false), &RunCtx::default(), false, None).is_none());
        assert_eq!(whole(&prof, &warned, &AtomicBool::new(false), &RunCtx::default(), false, None).map(|w| (w.bytes, w.files)), Some((100, 4)));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// In AppData (here the real temp folder, which is in it) an app may be using what is
    /// protected by name: kept even when the warned set names it.
    #[test]
    fn named_items_in_app_data_stay_even_when_warned() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-named-appdata");
        if !never().in_app_data(&base.to_string_lossy()) {
            eprintln!("skipped: %TEMP% is not inside AppData here, and this test needs a folder in it");
            return;
        }
        std::fs::create_dir_all(base.join("Default").join("Network")).unwrap();
        std::fs::write(base.join("Default").join("Network").join("Cookies"), b"x").unwrap();
        std::fs::write(base.join("a.txt"), b"x").unwrap();
        let warned = Spare { warned: Some(warned_set([base.clone()])), ..Default::default() };
        assert!(whole(&base, &warned, &AtomicBool::new(false), &RunCtx::default(), false, None).is_none());
        let o = run(&base, &Action::Remove, &warned, &AtomicBool::new(false), &mut |_| {});
        assert_eq!(o.kept_protected, 1, "{:?}", o.problems);
        assert!(base.join("Default").join("Network").join("Cookies").exists() && !base.join("a.txt").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The report's case: a temp folder with a mail store and a link inside. The finding is
    /// kept, the mail store carved out of it; the run leaves it and removes the link as a link.
    #[test]
    fn what_is_protected_inside_is_carved_out_and_left() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-carve");
        let (temp, outside) = (base.join("Temp"), base.join("outside"));
        std::fs::create_dir_all(temp.join("old")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(temp.join("a.tmp"), vec![0u8; 1000]).unwrap();
        std::fs::write(temp.join("old").join("mail.pst"), vec![0u8; 3_000_000]).unwrap(); // past the size tolerance
        std::fs::write(temp.join("old").join("b.tmp"), vec![0u8; 200]).unwrap();
        std::fs::write(outside.join("precious.txt"), b"keep me").unwrap();
        let linked = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(temp.join("link")).arg(&outside).output().is_ok_and(|o| o.status.success());
        let tree = sprawl_core::scan(&base, |_| {}).unwrap();
        let n = crate::find_path(&tree, &temp).unwrap();
        let mut fd = f(&temp.display().to_string(), String::new());
        fd.bytes = tree.nodes[n].size;
        fd.trusted = true;
        fd.builtin = true;
        fd.set_action(Action::Clear { days: 0 }, false);
        let never = crate::safety::Never::default_list();
        let ok = crate::safety::check(&fd, &tree, &never).expect("kept, with the mail store carved out");
        assert_eq!(ok.carved.len(), 1);
        assert_eq!(ok.bytes, 1200, "the mail store isn't counted");
        assert!(ok.evidence.iter().any(|e| e.contains("mail.pst")));
        if linked {
            assert!(ok.evidence.iter().any(|e| e.contains("removed as links")), "{:?}", ok.evidence);
        }
        // checked again just before the run (as the app does): still kept, nothing repeated
        let again = crate::safety::check(&ok, &tree, &never).expect("a carved finding passes again");
        assert_eq!(
            (again.bytes, again.carved.len(), again.evidence.len()),
            (ok.bytes, 1, ok.evidence.len()),
            "{:?} beside {:?}",
            ok.evidence,
            again.evidence
        );
        // what the review would count, and what the run frees, agree
        assert_eq!(would_free(&temp, &Action::Match { pattern: "*".into() }, &Spare::default()), Some(1200));
        let o = run(&temp, &Action::Clear { days: 0 }, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
        assert_eq!(o.freed, 1200, "{:?}", o.problems);
        assert_eq!(o.kept_protected, 1);
        assert!(o.problems.is_empty(), "a carved item is not a problem: {:?}", o.problems);
        assert!(temp.join("old").join("mail.pst").exists(), "the mail store stays");
        assert!(!temp.join("a.tmp").exists() && !temp.join("old").join("b.tmp").exists());
        assert!(outside.join("precious.txt").exists(), "the link's target stays");
        if linked {
            assert!(std::fs::symlink_metadata(temp.join("link")).is_err(), "the link itself went");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Preview counts what the run would take, by the run's tests, and deletes nothing.
    #[test]
    fn preview_lists_what_would_go_and_removes_nothing() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-preview");
        std::fs::create_dir_all(base.join("sub")).unwrap();
        let old = |p: &std::path::Path, n: usize| {
            std::fs::write(p, vec![0u8; n]).unwrap();
            let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(10 * 86_400)).unwrap();
        };
        old(&base.join("a.log"), 300);
        old(&base.join("b.txt"), 100);
        old(&base.join("sub").join("c.log"), 200);
        old(&base.join("mail.pst"), 5000);
        let none = Spare::default();
        let all = preview(&base, &Action::Remove, &none, 2).unwrap();
        assert_eq!((all.bytes, all.files), (600, 3), "the .pst is protected");
        let names: Vec<(String, u64)> = all.biggest.iter().map(|(p, b)| (p.file_name().unwrap().to_string_lossy().into_owned(), *b)).collect();
        assert_eq!(names, [("a.log".to_string(), 300), ("c.log".to_string(), 200)]);
        let m = Action::Match { pattern: "*.log".into() };
        let logs = preview(&base, &m, &none, 10).unwrap();
        assert_eq!((logs.bytes, logs.files), (500, 2));
        assert_eq!(would_free(&base, &m, &none), Some(logs.bytes), "the same count as the measure");
        assert_eq!(preview(&base, &Action::Clear { days: 0 }, &none, 0).unwrap().bytes, 600);
        // made or changed after the scan began: stays
        let scan = std::sync::Arc::new(sprawl_core::walk::inventory(&base, &sprawl_core::Progress::new()).unwrap());
        let spare = Spare { since: Some(SystemTime::now()), keep: Vec::new(), seen: Some(seen_in(scan)), warned: None, take_new: false, take_root_replaced: None, asked: None, plan_roots: None };
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(base.join("new.log"), vec![0u8; 50]).unwrap();
        assert_eq!(preview(&base, &m, &spare, 0).unwrap().bytes, 500, "the new log stays");
        // with no scan to know the changed folder by, it is held whole, as the run holds it
        let blind = Spare { seen: None, ..spare.clone() };
        assert_eq!(preview(&base, &m, &blind, 0).unwrap().bytes, 0, "the run's own rule");
        // round 4, S1 #3: in a folder known by its id that changed since, an entry the scan
        // has no id for (ReFS, a listing without ids) stays, in the preview and in the run
        let known = spare.seen.clone().unwrap();
        let no_id: Seen = std::sync::Arc::new(move |p: &Path| if p.ends_with("a.log") { SeenAt::Unknown } else { known(p) });
        let partly = Spare { seen: Some(no_id), ..spare.clone() };
        assert_eq!(preview(&base, &m, &partly, 0).unwrap().bytes, 200, "a.log stays; sub's c.log (its folder unchanged) goes");
        let mut o = Outcome::default();
        tree(&base, &m, &partly, None, &AtomicBool::new(false), &mut RunCtx::default(), None, &mut o, &mut |_| {});
        assert!(base.join("a.log").exists() && !base.join("sub").join("c.log").exists(), "{:?}", o.problems);
        assert_eq!(o.freed, 200);
        old(&base.join("sub").join("c.log"), 200);
        std::fs::remove_file(base.join("new.log")).unwrap();
        // kept by the user
        let kept = Spare { since: None, keep: vec![base.join("sub")], ..Default::default() };
        assert_eq!(preview(&base, &Action::Remove, &kept, 0).unwrap().bytes, 400);
        // a tool decides itself; a single file only goes with Remove
        assert!(preview(&base, &Action::Tool { command: "x".into() }, &none, 0).is_none());
        assert_eq!(preview(&base.join("a.log"), &Action::Remove, &none, 1).unwrap().files, 1);
        assert_eq!(preview(&base.join("a.log"), &Action::Clear { days: 0 }, &none, 1).unwrap().files, 0);
        // nothing was removed
        assert!(base.join("a.log").exists() && base.join("sub").join("c.log").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// S1 #3 (Astra 1.0.3 review): the volume an item was scanned on is read at scan time, root
    /// by root, and kept with the tree; an item on another volume now is held whatever its times.
    #[test]
    fn each_scan_root_keeps_the_volume_it_was_scanned_on() {
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-volumes").unwrap();
        let base = owned.path().to_path_buf();
        for r in ["one", "two"] {
            std::fs::create_dir_all(base.join(r).join("sub")).unwrap();
            std::fs::write(base.join(r).join("sub").join("a.log"), vec![0u8; 100]).unwrap();
        }
        let roots = [base.join("one"), base.join("two")];
        let scan = sprawl_core::scan_many_inventory(&roots, &sprawl_core::Progress::new()).unwrap();
        assert_eq!(scan.root_path, Path::new(sprawl_core::MULTIPLE));
        let now = sprawl_core::volume_serial(&base).expect("NTFS gives the serial");
        assert_eq!(scan.volumes.len(), 2, "{:?}", scan.volumes);
        assert_eq!(scan.volume_of(&base.join("two").join("sub").join("a.log")), Some(now));
        // a multi-root scan knows its items by the volume each root was on
        let seen = seen_in(std::sync::Arc::new(scan.clone()));
        assert!(matches!(seen(&base.join("two").join("sub").join("a.log")), SeenAt::Item(_, Some(v)) if v == now));
        let m = Action::Match { pattern: "*.log".into() };
        let since = Some(SystemTime::now());
        std::thread::sleep(Duration::from_millis(20));
        let spare = Spare { since, keep: Vec::new(), seen: Some(seen), warned: None, take_new: false, take_root_replaced: None, asked: None, plan_roots: None };
        assert_eq!(preview(&base.join("two"), &m, &spare, 0).unwrap().bytes, 100, "the same volume: it goes");
        // the scan was of another volume (a drive letter given to another disk since): held,
        // though nothing changed since
        let mut other = scan;
        for v in &mut other.volumes { v.1 ^= 1; }
        let spare = Spare { since, keep: Vec::new(), seen: Some(seen_in(std::sync::Arc::new(other))), warned: None, take_new: false, take_root_replaced: None, asked: None, plan_roots: None };
        assert_eq!(preview(&base.join("two"), &m, &spare, 0).unwrap().bytes, 0, "another volume: held");
        drop(owned);
    }

    #[test]
    fn a_mail_profile_inside_is_found_and_left() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-tbird");
        let prof = base.join("old").join("Thunderbird").join("Profiles").join("x.default");
        std::fs::create_dir_all(&prof).unwrap();
        std::fs::write(prof.join("Inbox"), b"mail").unwrap();
        std::fs::write(base.join("old").join("junk.tmp"), b"junk").unwrap();
        let tree = sprawl_core::scan(&base, |_| {}).unwrap();
        let never = crate::safety::Never::default_list();
        let hits = never.hits_inside(&tree, sprawl_core::ROOT);
        assert_eq!(hits.len(), 1, "the Profiles folder, not what is inside it");
        assert!(tree.path_of(hits[0].0).ends_with(r"Thunderbird\Profiles"));
        let o = run(&base, &Action::Clear { days: 0 }, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
        assert!(prof.join("Inbox").exists(), "the mail stays");
        assert!(!base.join("old").join("junk.tmp").exists());
        assert_eq!(o.kept_protected, 1);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A bin of the fixture's own (on the same volume), never the user's Recycle Bin.
    fn test_bin(base: &Path, room: u64) -> Result<crate::recycle::Bin, String> {
        let dir = base.join("bin");
        std::fs::create_dir_all(&dir).unwrap();
        crate::recycle::Bin::new(dir, "C:".into(), room)
    }

    /// What is in the test bin: the `$R` items, by their record's original path.
    fn in_bin(base: &Path) -> Vec<(PathBuf, u64, PathBuf)> {
        let dir = base.join("bin");
        let mut out = Vec::new();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if let Some(rest) = n.strip_prefix("$I") {
                let r = std::fs::read(e.path()).unwrap();
                let len = u32::from_le_bytes(r[24..28].try_into().unwrap()) as usize;
                let w: Vec<u16> = r[28..28 + 2 * (len - 1)].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                let item = dir.join(format!("$R{rest}"));
                assert!(item.exists(), "a record without its item: {n}");
                out.push((PathBuf::from(String::from_utf16_lossy(&w)), u64::from_le_bytes(r[8..16].try_into().unwrap()), item));
            }
        }
        out.sort();
        out
    }

    #[test]
    fn a_whole_folder_move_spares_what_the_item_check_spares_and_obeys_stop() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-bin-moved");
        let cache = base.join("Cache");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("old.bin"), vec![0u8; 40]).unwrap();
        std::fs::write(base.join("mine.doc"), vec![0u8; 9]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let scan = SystemTime::now();
        let seen = seen_now(&base);
        std::thread::sleep(Duration::from_millis(50));
        // an existing file moved in after the scan keeps its birth and write times; only its
        // change time is new (Astra's case)
        std::fs::rename(base.join("mine.doc"), cache.join("mine.doc")).unwrap();
        let spare = Spare { since: Some(scan), keep: Vec::new(), seen: seen.clone(), warned: None, take_new: false, take_root_replaced: None, asked: None, plan_roots: None };
        let stop = AtomicBool::new(false);
        let mut bin = test_bin(&base, 1 << 30);
        let o = run_with(&cache, &Action::Remove, &spare, Some(&mut bin), &stop, &mut |_| {});
        assert!(o.problems.is_empty(), "{:?}", o.problems);
        assert!(cache.join("mine.doc").exists(), "the moved-in file stays");
        // the folder is the one the scan saw (by its id), so it is gone through item by item:
        // the file the scan saw there goes, the one it didn't stays (round 3, S1 #3)
        assert!(!cache.join("old.bin").exists());
        assert_eq!((o.recycled, o.kept_new), (40, 1));
        drop(bin);
        let _ = std::fs::remove_dir_all(base.join("bin"));

        // Stop already pressed: nothing moves, and the outcome says stopped
        let other = base.join("Other");
        std::fs::create_dir_all(other.join("sub")).unwrap();
        std::fs::write(other.join("sub").join("x.bin"), vec![0u8; 10]).unwrap();
        let stopped = AtomicBool::new(true);
        let mut bin = test_bin(&base, 1 << 30);
        let o = run_with(&other, &Action::Remove, &Spare::default(), Some(&mut bin), &stopped, &mut |_| {});
        assert!(o.stopped);
        assert_eq!((o.recycled, o.recycled_files), (0, 0));
        assert!(other.join("sub").join("x.bin").exists());
        assert!(in_bin(&base).is_empty());
        drop(bin);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_package_tool_runs_only_on_the_reviewed_cache() {
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-tool-scope").unwrap();
        let base = owned.path().to_path_buf();
        let cache = base.join("packages");
        std::fs::create_dir_all(cache.join("v10")).unwrap();
        std::fs::create_dir_all(base.join("other")).unwrap();
        let out = |lines: &[String]| lines.to_vec();
        let s = |p: &Path| p.display().to_string();
        // NuGet: never `all`; only the package folder, and only when it is the one reviewed
        let nuget = package_tool("dotnet nuget locals all --clear").unwrap().unwrap();
        assert_eq!(nuget.run, "dotnet nuget locals global-packages --clear");
        assert_eq!(package_tool("dotnet nuget locals global-packages --clear"), Some(Ok(nuget)));
        // bound to the reviewed folder by the variable NuGet reads first (re-review S1 #4)
        assert!(nuget.env(&cache).contains(&("NUGET_PACKAGES", cache.clone())));
        assert!(scope_matches(&cache, &nuget, &out(&[format!("global-packages: {}\\", s(&cache))])).is_ok());
        assert!(scope_matches(&cache, &nuget, &out(&[format!("global-packages: {}", s(&base.join("other")))])).is_err());
        assert!(scope_matches(&cache, &nuget, &out(&[r"global-packages: \\server\share\packages".into()])).is_err());
        assert!(scope_matches(&cache, &nuget, &out(&["something else".into()])).is_err());
        assert!(scope_matches(&cache, &nuget, &[]).is_err());
        // one-line answers: the folder itself
        let npm = package_tool("npm cache clean --force").unwrap().unwrap();
        // the probe and the run name the same folder, by flag, and keep npm's logs in it
        // (round 3: npm rotates logs wherever logs-dir says, on every start)
        for c in [npm.probe, npm.run] {
            assert!(c.contains(r#"--cache "$env:SPRAWL_TOOL_DIR""#) && c.ends_with(r#"--logs-dir "$env:SPRAWL_TOOL_DIR\_logs""#), "{c}");
        }
        assert!(npm.env(&cache).contains(&("SPRAWL_TOOL_DIR", cache.clone())));
        assert!(scope_matches(&cache, &npm, &out(&[s(&cache)])).is_ok());
        assert!(scope_matches(&cache, &npm, &out(&[s(&cache.join("v10"))])).is_err());
        assert!(scope_matches(&cache, &npm, &out(&[s(&cache), s(&cache)])).is_err(), "two answers are no answer");
        assert!(scope_matches(&cache, &npm, &out(&["relative\\store".into()])).is_err());
        // conda, pnpm and Yarn clear more than the one folder they can be told: held (round 3)
        for held in ["conda clean --all -y", "pnpm store prune", "yarn cache clean"] {
            assert!(matches!(package_tool(held), Some(Err(_))), "{held}");
        }
        // Go: its saved settings and ambient flags off for both commands, no toolchain switch
        let go = package_tool("go clean -cache").unwrap().unwrap();
        let env = go.env(&cache);
        for want in [("GOCACHE", cache.clone()), ("GOENV", "off".into()), ("GOFLAGS", "".into()), ("GOTOOLCHAIN", "local".into())] {
            assert!(env.contains(&want), "{want:?}");
        }
        // the place is held while the tool runs: it can't be renamed (or swapped for a link)
        let held = scope_matches(&cache, &npm, &out(&[s(&cache)])).unwrap();
        assert!(std::fs::rename(&cache, base.join("moved")).is_err());
        drop(held);
        std::fs::rename(&cache, base.join("moved")).unwrap();
        std::fs::rename(base.join("moved"), &cache).unwrap();
        // round 4, S1 #4: npm writes its logs while it is asked: the cache and a plain `_logs`
        // in it (made when missing) are held from before the question
        assert!(npm.writes == Some("_logs"));
        let policy = ToolProtection { kept: vec![], skipped: vec![] };
        let before = hold_before(&cache, &npm, &policy).unwrap();
        assert!(cache.join("_logs").is_dir(), "made");
        assert!(std::fs::rename(cache.join("_logs"), cache.join("_old")).is_err(), "held");
        assert!(std::fs::rename(&cache, base.join("moved")).is_err(), "held");
        drop(before);
        std::fs::remove_dir(cache.join("_logs")).unwrap();
        std::fs::create_dir_all(base.join("elsewhere")).unwrap();
        if std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(cache.join("_logs")).arg(base.join("elsewhere")).output().is_ok_and(|o| o.status.success()) {
            assert!(hold_before(&cache, &npm, &policy).is_err(), "a `_logs` that is a link is refused");
            std::fs::remove_dir(cache.join("_logs")).unwrap();
        }
        // a folder skipped in Settings, or not there at all
        assert!(scope_matches(&base.join("gone"), &npm, &out(&[s(&base.join("gone"))])).is_err());
        assert_eq!(package_tool("Clear-RecycleBin -Force"), None, "not a package cache");
        // the answer is read whole, every line as written (not the last 12 lines, clipped to
        // 200 characters), and an answer past the limit is no answer
        let stop = AtomicBool::new(false);
        let mut o = Outcome::default();
        let long = "x".repeat(300);
        let sys = system_dir().unwrap();
        let text = run_powershell(&format!("1..40 | ForEach-Object {{ Write-Output ('{long}' + $_) }}"), &sys, false, &stop, &mut o, &[], ToolPins::default(), Duration::from_secs(20)).output().expect("read whole");
        assert_eq!(text.lines().count(), 40, "{:?}", o.problems);
        assert!(text.lines().all(|l| l.len() > 300));
        let mut o = Outcome::default();
        assert!(run_powershell("1..3000 | ForEach-Object { Write-Output ('y' * 400) }", &sys, false, &stop, &mut o, &[], ToolPins::default(), Duration::from_secs(30)).output().is_none(), "1.2 MB is cut");
        assert!(o.problems.is_empty() && !o.timed_out && !o.output.is_empty(), "truncation drains the job without marking an I/O failure: {o:?}");
        // the binding reaches the tool
        let mut o = Outcome::default();
        let dir = std::ffi::OsString::from(r"C:\Reviewed\cache");
        let text = run_powershell(r#"Write-Output "$env:SPRAWL_TOOL_DIR""#, &sys, false, &stop, &mut o, &[("SPRAWL_TOOL_DIR", dir.as_os_str())], ToolPins::default(), Duration::from_secs(20)).output().unwrap();
        assert_eq!(text.trim(), r"C:\Reviewed\cache");
        drop(owned);
    }

    #[test]
    fn package_cleanup_uses_the_bound_root_and_refuses_keep_and_skip() {
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-external-policy").unwrap();
        let root = owned.path().join("cache");
        std::fs::create_dir(&root).unwrap();
        let npm = package_tool("npm cache clean --force").unwrap().unwrap();
        let stop = AtomicBool::new(false);
        let run = |kept: Vec<PathBuf>, skipped: Vec<PathBuf>| {
            let policy = ToolProtection { kept, skipped };
            let review = policy.check_cache(&root);
            let mut calls = Vec::new();
            let result = run_package(&root, npm, &stop, &mut Outcome::default(),
                || Ok(ToolProtection { kept: policy.kept.clone(), skipped: policy.skipped.clone() }),
                |script, _, _, env, _| {
                    calls.push(script.to_string());
                    let bound = env.iter().find(|(name, _)| *name == "SPRAWL_TOOL_DIR").unwrap().1;
                    assert!(same_path(Path::new(bound), &root));
                    Some(Path::new(bound).display().to_string())
                });
            assert_eq!(result.is_ok(), review.is_ok());
            (result, calls)
        };
        let keep = root.join("mine");
        let (result, calls) = run(vec![keep.clone()], vec![]);
        let why = result.unwrap_err();
        assert!(why.contains(&*keep.to_string_lossy()) && why.contains(crate::memory::KEEP_LIST_SETTINGS), "{why}");
        assert!(calls.is_empty() && !root.join("_logs").exists(), "the probe also writes logs");
        let (result, calls) = run(vec![], vec![root.join("private")]);
        assert!(result.unwrap_err().contains("Folders to skip"));
        assert!(calls.is_empty() && !root.join("_logs").exists());
        let (result, calls) = run(vec![owned.path().join("cache-other").join("mine")], vec![]);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(calls, [npm.probe, npm.run]);
        // A Keep on a different letter is compared by spelling, not opened or pinned.
        let unrelated = if root.to_string_lossy().starts_with(['Z', 'z']) { r"Y:\Unavailable\keep" } else { r"Z:\Unavailable\keep" };
        let (result, calls) = run(vec![unrelated.into()], vec![]);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(calls, [npm.probe, npm.run]);
    }

    #[test]
    fn external_cleanup_never_runs_after_a_bad_probe_or_new_protection() {
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-external-recheck").unwrap();
        let root = owned.path().join("cache");
        std::fs::create_dir(&root).unwrap();
        for (answer, updated) in [(Some(root.join("other")), false), (None, false), (Some(root.clone()), true)] {
            let mut reads = 0;
            let mut calls = Vec::new();
            let result = run_package(&root, package_tool("pip cache purge").unwrap().unwrap(), &AtomicBool::new(false), &mut Outcome::default(),
                || {
                    reads += 1;
                    let skipped = if updated && reads > 1 { vec![root.join("keep-now")] } else { vec![] };
                    Ok(ToolProtection { kept: vec![], skipped })
                },
                |script, _, _, _, _| { calls.push(script.to_string()); answer.as_ref().map(|p| p.display().to_string()) });
            assert!(result.is_err(), "bad scope/protection update must stop the cleanup");
            assert_eq!(calls, [package_tool("pip cache purge").unwrap().unwrap().probe]);
            assert_eq!(reads, if updated { 2 } else { 1 });
        }
    }

    #[test]
    fn shrink_timeout_runs_detach_only_after_the_job_is_confirmed_empty() {
        let path = Path::new("in-memory-vhd-fixture.vhdx");
        let mut signals = ShrinkSignals::default();
        for chunk in b"\x1eSPRAWL_SHRINK_ATTACHED\r\n".chunks(3) { signals.read(chunk); }
        // Attach evidence must survive output truncation.
        signals.read(&vec![b'a'; TOOL_OUTPUT + 1]);
        let mut shrink = Outcome { timed_out: true, shrink_attachment: signals.attached, ..Default::default() };
        let mut calls = 0;
        recover_shrink(path, &mut shrink, |_| calls += 1);
        assert_eq!(calls, 1);
        assert!(shrink.timed_out);
        shrink.shrink_attachment = Some(ShrinkAttachment::Attached);
        shrink.tool_unconfirmed = true;
        recover_shrink(path, &mut shrink, |_| panic!("detaching while diskpart might still be running"));
        assert!(shrink.problems.iter().any(|p| p.contains("Once Windows has stopped the tool")));
        let mut before_launch = Outcome { stopped: true, ..Default::default() };
        recover_shrink(path, &mut before_launch, |_| panic!("nothing was started"));
    }

    #[test]
    fn shrink_timeout_during_wsl_shutdown_requires_manual_recovery_without_detach() {
        let path = Path::new("in-memory-vhd-fixture.vhdx");
        let mut signals = ShrinkSignals::default();
        signals.read(b"wsl still running\r\nSPRAWL_SHRINK_ATTACHED\r\n\x1eSPRAWL_SHRINK_ATTACHED");
        assert_eq!(signals.attached, None, "ordinary or incomplete output proves nothing");
        let mut shrink = Outcome { timed_out: true, tool_interrupted: true, shrink_attachment: signals.attached, ..Default::default() };
        recover_shrink(path, &mut shrink, |_| panic!("this invocation never confirmed attach"));
        assert!(shrink.problems.iter().any(|p| p.contains("Check this exact disk in Disk Management")
            && p.contains("If it is still attached and not in use")));
    }

    #[test]
    fn shrink_interruption_after_a_confirmed_detach_does_not_detach_twice() {
        let path = Path::new("in-memory-vhd-fixture.vhdx");
        let mut signals = ShrinkSignals::default();
        signals.read(b"\x1eSPRAWL_SHRINK_ATTACHED\r\n\x1eSPRAWL_SHRINK_DISMOUNTING\r\n\x1eSPRAWL_SHRINK_DETACHED\r\n");
        let mut shrink = Outcome { stopped: true, tool_interrupted: true, shrink_attachment: signals.attached, ..Default::default() };
        assert_eq!(shrink.shrink_attachment, Some(ShrinkAttachment::Detached));
        recover_shrink(path, &mut shrink, |_| panic!("the disk was already detached"));
        assert!(shrink.problems.is_empty());
    }

    #[test]
    fn shrink_interrupted_during_dismount_gives_manual_steps_without_a_second_detach() {
        let mut signals = ShrinkSignals::default();
        signals.read(b"\x1eSPRAWL_SHRINK_ATTACHED\r\n\x1eSPRAWL_SHRINK_DISMOUNTING\r\n\x1eSPRAWL_SHRINK_DETACH");
        assert_eq!(signals.attached, Some(ShrinkAttachment::Dismounting));
        let mut shrink = Outcome { stopped: true, tool_interrupted: true, shrink_attachment: signals.attached, ..Default::default() };
        recover_shrink(Path::new("in-memory-vhd-fixture.vhdx"), &mut shrink, |_| panic!("dismount may already have completed"));
        assert!(shrink.problems.iter().any(|p| p.contains("Check this exact disk in Disk Management")));
    }

    #[test]
    fn shrink_absence_probe_does_not_poison_the_real_powershell_wrapper() {
        // A colon can't occur in the base name of a Windows executable.
        let probe = crate::remedies::absence_probe("'Sprawl:NoSuchProcess'");
        let script = format!("{}if ({probe}) {{ throw 'fixture process unexpectedly exists' }}\n'fixture succeeded'", crate::remedies::SHRINK);
        let mut o = Outcome::default();
        let out = run_powershell(&script, &system_dir().unwrap(), false, &AtomicBool::new(false), &mut o,
            &[], ToolPins::default(), Duration::from_secs(30));
        assert_eq!(out.output().as_deref().map(str::trim), Some("fixture succeeded"), "{:?}", o.problems);
        assert!(o.problems.is_empty());
    }

    #[test]
    fn native_tool_stderr_reaches_the_result_even_with_no_stdout() {
        let tmp = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-stderr").unwrap();
        let child = tool_job::Running::start_native(&system_dir().unwrap().join("cmd.exe"),
            r#"/d /c "(echo only-on-stderr) 1>&2 & exit /b 17""#, tmp.path(),
            &tool_job::environment(false, &[]).unwrap(), ToolPins::default(), &[]).unwrap();
        let mut o = Outcome::default();
        let output = wait_output(child, "native fixture", Duration::from_secs(20), &AtomicBool::new(false), &mut o, None);
        assert!(output.is_none());
        assert_eq!(o.output, ["only-on-stderr"]);
        assert!(o.problems.iter().any(|p| p.contains("ended with code 17")), "{:?}", o.problems);
    }

    #[test]
    fn a_tool_that_ran_past_its_limit_is_told_the_real_limit() {
        for (limit, said) in [(30, "30 seconds"), (3600, "1 hour"), (7200, "2 hours")] {
            let mut o = Outcome::default();
            let end = tool_job::End { status: tool_job::Status::TimedOut, problems: vec![], truncated: false, unconfirmed: false, interrupted: false };
            finish_tool("fixture", &mut o, Duration::from_secs(limit), end, Vec::new(), false);
            assert!(o.problems.iter().any(|p| p.contains(&format!("ran past the {said} Sprawl allows and was ended"))), "{limit}: {:?}", o.problems);
        }
    }

    #[test]
    fn tool_io_failure_is_reported_to_cleanup_not_returned_as_an_answer() {
        let mut o = Outcome::default();
        let end = tool_job::End { status: tool_job::Status::Failed, problems: vec!["couldn't read tool output: os error 6".into()],
            truncated: false, unconfirmed: false, interrupted: true };
        assert!(finish_tool("fixture", &mut o, Duration::from_secs(1), end, b"partial output".to_vec(), false).is_none());
        assert!(o.tool_interrupted && !o.timed_out);
        assert!(o.problems.iter().any(|p| p.contains("os error 6")));
        assert_eq!(o.output, ["partial output"]);
        let mut timeout = Outcome::default();
        let end = tool_job::End { status: tool_job::Status::TimedOut, problems: vec!["couldn't terminate the tool job: os error 5".into()],
            truncated: false, unconfirmed: true, interrupted: true };
        assert!(finish_tool("fixture", &mut timeout, Duration::from_secs(3600), end, Vec::new(), false).is_none());
        assert!(timeout.timed_out && timeout.tool_unconfirmed);
        assert!(timeout.problems.iter().any(|p| p.contains("os error 5")));
        assert!(timeout.problems.iter().all(|p| !p.contains("was ended")));
    }

    #[test]
    fn external_scope_comparison_covers_ancestors_case_and_verbatim_paths() {
        let root = Path::new(r"C:\Cache\Tool");
        for kept in [r"C:\CACHE", r"\\?\c:\cache\tool\file", r"c:/Cache/Tool/", r"C:\CACHE\TOOL~1\file", r"C:\Cache\Tool.\file"] {
            let policy = ToolProtection { kept: vec![kept.into()], skipped: vec![] };
            assert!(policy.check(root).is_err(), "{kept}");
        }
        // a name that only has a `~` is an ordinary name: a Keep beside the scope does not hold it back
        let beside = ToolProtection { kept: vec![r"C:\Cache\~archive\file".into()], skipped: vec![] };
        assert!(beside.check(root).is_ok());
        let whole = ToolProtection { kept: vec![r"C:\Cache\file".into()], skipped: vec![] };
        assert!(whole.check(Path::new(r"C:\")).unwrap_err().contains("whole drive"));
        let policy = ToolProtection { kept: vec![], skipped: vec![r"C:\Cache".into()] };
        assert!(policy.check(root).is_err());
        for command in [
            format!("{}xpress8k 'C:\\Cache\\*'", crate::remedies::COMPRESS),
            format!("{}# fixture", crate::remedies::SHRINK),
        ] {
            assert!(!is_external_cleanup(&Action::Tool { command }), "in-place remedies use their existing branches");
        }
    }

    #[test]
    fn a_tool_command_naming_a_share_is_refused() {
        assert_eq!(quoted_paths(r"compact /c /s /a /i /exe:xpress8k 'C:\Games\It''s\*'"), vec![PathBuf::from(r"C:\Games\It's")]);
        assert_eq!(quoted_paths("throw 'Docker Desktop is running: quit it first'"), Vec::<PathBuf>::new());
        let stop = AtomicBool::new(false);
        let local = std::env::temp_dir();
        let cmd = format!("compact /c /s /a /i /exe:xpress8k {}", crate::rules::ps_quote(r"\\server\share\Games\*"));
        let o = run(&local, &Action::Tool { command: cmd }, &Spare::default(), &stop, &mut |_| {});
        assert!(o.problems.iter().any(|p| p.contains("left alone")), "{:?}", o.problems);
    }

    #[test]
    fn nothing_runs_on_a_network_path() {
        let stop = AtomicBool::new(false);
        let share = Path::new(r"\\server\share\Games\Big");
        for action in [Action::Tool { command: "compact /c /s /a /i /exe:xpress16k 'x'".into() }, Action::Remove, Action::Clear { days: 0 }] {
            let o = run(share, &action, &Spare::default(), &stop, &mut |_| {});
            assert!(o.problems.iter().any(|p| p.contains("left alone")), "{:?}", o.problems);
            assert_eq!((o.freed, o.files), (0, 0));
        }
        let local = std::env::temp_dir().join("sprawl-link-keep.bin");
        let o = run(&local, &Action::Link { keep: local.clone(), copies: vec![local.clone(), share.join("copy.bin")] }, &Spare::default(), &stop, &mut |_| {});
        assert!(o.problems.iter().any(|p| p.contains("left alone")), "{:?}", o.problems);
    }

    #[test]
    fn own_files_go_to_the_bin_whole_or_one_by_one() {
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-bin").unwrap();
        let base = sprawl_core::canonical_root(owned.path());
        let proj = base.join("Old project");
        std::fs::create_dir_all(proj.join("src")).unwrap();
        std::fs::write(proj.join("src").join("main.rs"), vec![1u8; 300]).unwrap();
        std::fs::write(proj.join("notes.txt"), vec![1u8; 200]).unwrap();
        std::fs::set_permissions(proj.join("notes.txt"), {
            let mut p = std::fs::metadata(proj.join("notes.txt")).unwrap().permissions();
            p.set_readonly(true);
            p
        })
        .unwrap();
        let stop = AtomicBool::new(false);

        // a folder with nothing in it to spare goes whole, with one record Explorer reads
        let mut bin = test_bin(&base, 1 << 30);
        let o = run_with(&proj, &Action::Remove, &Spare::default(), Some(&mut bin), &stop, &mut |_| {});
        assert!(o.problems.is_empty(), "{:?}", o.problems);
        assert_eq!((o.freed, o.recycled, o.recycled_files), (0, 500, 2), "nothing is freed until the bin is emptied");
        assert!(!proj.exists());
        let got = in_bin(&base);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].0.clone(), got[0].1), (proj.clone(), 500));
        assert!(got[0].2.join("src").join("main.rs").exists() && got[0].2.join("notes.txt").exists(), "all of it, read-only files too");
        assert_eq!(bin.as_ref().unwrap().room, (1 << 30) - 500);
        drop(bin);
        let _ = std::fs::remove_dir_all(base.join("bin"));

        // something to spare inside: the rest goes one by one, what must stay stays where it is
        let mine = base.join("Mine");
        std::fs::create_dir_all(mine.join("keep")).unwrap();
        std::fs::create_dir_all(mine.join("old")).unwrap();
        std::fs::write(mine.join("keep").join("k.txt"), vec![0u8; 10]).unwrap();
        std::fs::write(mine.join("old").join("o.txt"), vec![0u8; 20]).unwrap();
        std::fs::write(mine.join("vault.kdbx"), vec![0u8; 30]).unwrap();
        std::fs::write(mine.join("a.bin"), vec![0u8; 40]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let scan = SystemTime::now();
        let seen = seen_now(&base);
        std::thread::sleep(Duration::from_millis(50));
        std::fs::write(mine.join("old").join("new.txt"), vec![0u8; 5]).unwrap();
        let spare = Spare { since: Some(scan), keep: vec![mine.join("keep")], seen: seen.clone(), warned: None, take_new: false, take_root_replaced: None, asked: None, plan_roots: None };
        let mut bin = test_bin(&base, 1 << 30);
        let o = run_with(&mine, &Action::Remove, &spare, Some(&mut bin), &stop, &mut |_| {});
        assert!(o.problems.is_empty(), "{:?}", o.problems);
        assert_eq!((o.recycled, o.freed), (60, 0), "a.bin and old\\o.txt");
        assert_eq!((o.kept_chosen, o.kept_protected, o.kept_new), (1, 1, 1));
        assert!(mine.join("keep").join("k.txt").exists() && mine.join("vault.kdbx").exists() && mine.join("old").join("new.txt").exists());
        assert!(!mine.join("a.bin").exists() && !mine.join("old").join("o.txt").exists());
        let got: Vec<PathBuf> = in_bin(&base).into_iter().map(|g| g.0).collect();
        assert_eq!(got, vec![mine.join("a.bin"), mine.join("old").join("o.txt")]);
        drop(bin);
        let _ = std::fs::remove_dir_all(base.join("bin"));

        // too big for the bin, or no bin: held back with the reason, never deleted instead
        let big = base.join("Big");
        std::fs::create_dir_all(&big).unwrap();
        std::fs::write(big.join("x.iso2"), vec![0u8; 1000]).unwrap();
        let mut bin = test_bin(&base, 999);
        let o = run_with(&big, &Action::Remove, &Spare::default(), Some(&mut bin), &stop, &mut |_| {});
        assert_eq!((o.freed, o.recycled), (0, 0));
        assert!(o.problems.iter().any(|p| p.contains("too big for the Recycle Bin")), "{:?}", o.problems);
        assert!(big.join("x.iso2").exists());
        drop(bin);
        let mut none: Result<crate::recycle::Bin, String> = Err("a network folder has no Recycle Bin".into());
        let o = run_with(&big.join("x.iso2"), &Action::Remove, &Spare::default(), Some(&mut none), &stop, &mut |_| {});
        assert_eq!((o.freed, o.recycled), (0, 0));
        assert!(o.problems.iter().any(|p| p.contains("not sent to the Recycle Bin")), "{:?}", o.problems);
        assert!(big.join("x.iso2").exists());

        // with the bin, a link inside stays where it is (Astra 1.0.2 S4 #1): nothing is deleted
        // for good under "To the Recycle Bin", and what it points to is untouched
        let outside = base.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("precious.txt"), b"keep").unwrap();
        let withlink = base.join("WithLink");
        std::fs::create_dir_all(&withlink).unwrap();
        std::fs::write(withlink.join("f.txt"), vec![0u8; 7]).unwrap();
        if std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(withlink.join("link")).arg(&outside).output().is_ok_and(|o| o.status.success()) {
            let mut bin = test_bin(&base, 1 << 30);
            let o = run_with(&withlink, &Action::Remove, &Spare::default(), Some(&mut bin), &stop, &mut |_| {});
            assert!(o.problems.iter().all(|p| p.contains("a link can't go to the Recycle Bin")) && o.problems.len() == 1, "{:?}", o.problems);
            assert_eq!(o.recycled, 7, "the link counts nothing");
            assert!(outside.join("precious.txt").exists());
            // the folder went one item at a time: the link left as it is, never into the bin
            assert!(std::fs::symlink_metadata(withlink.join("link")).is_ok(), "the link stays");
            let got: Vec<PathBuf> = in_bin(&base).into_iter().map(|g| g.0).collect();
            assert_eq!(got, vec![withlink.join("f.txt")], "only the file is in the bin");
            drop(bin);
            let _ = std::fs::remove_dir_all(base.join("bin"));
        }

        // a pattern sends only the files it names
        let cache = base.join("Downloads");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("a.msi"), vec![0u8; 11]).unwrap();
        std::fs::write(cache.join("b.txt"), vec![0u8; 12]).unwrap();
        let mut bin = test_bin(&base, 1 << 30);
        let o = run_with(&cache, &Action::Match { pattern: "*.msi".into() }, &Spare::default(), Some(&mut bin), &stop, &mut |_| {});
        assert_eq!((o.recycled, o.freed), (11, 0), "{:?}", o.problems);
        assert!(!cache.join("a.msi").exists() && cache.join("b.txt").exists());
        drop(bin);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_unreadable_entry_is_said_on_its_folder() {
        // read_dir can't be made to fail on one entry in a test; the count and the words can
        let mut dir = std::env::temp_dir().join(format!("sprawl-list-{}", std::process::id()));
        let _cleanup_dir = crate::fixtures::Cleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a"), b"x").unwrap();
        assert_eq!(list(&dir).unwrap(), (vec![dir.join("a")], 0));
        assert_eq!(unreadable(1), "1 item in it couldn't be read; left as it is");
        assert_eq!(unreadable(3), "3 items in it couldn't be read; left as they are");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_ends_what_a_tool_started() {
        // Stop is pressed once the tool is seen running (it writes a marker first), not after a
        // fixed time: a slow start on a busy machine can't make this pass or fail by chance.
        // Elevated, the compound command below is refused by design (elevated_tool_ok).
        if !matches!(sprawl_core::elevation(), Ok(false)) { return eprintln!("elevated: the unelevated tool run is not tested here"); }
        let mut marker = std::env::temp_dir().join(format!("sprawl-stop-{}", std::process::id()));
        let _cleanup_marker = crate::fixtures::Cleanup::isolate(&mut marker);
        let _ = std::fs::remove_file(&marker);
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let (s, m) = (stop.clone(), marker.clone());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
        let at = seen.clone();
        std::thread::spawn(move || {
            let begin = std::time::Instant::now();
            while !m.exists() && begin.elapsed() < Duration::from_secs(120) {
                std::thread::sleep(Duration::from_millis(50));
            }
            *at.lock().unwrap() = Some(std::time::Instant::now());
            s.store(true, Ordering::Relaxed);
        });
        let mut o = Outcome::default();
        // ping is a program of its own, below PowerShell; it runs for about 100 s if not stopped
        tool(&format!("New-Item -ItemType File -Path {} | Out-Null; ping -n 100 127.0.0.1", ps_quote(&marker.display().to_string())), &stop, &mut o);
        let ended = std::time::Instant::now();
        let _ = std::fs::remove_file(&marker);
        assert!(o.stopped, "not stopped: {:?} {:?}", o.problems, o.output);
        let pressed = seen.lock().unwrap().expect("the tool started");
        assert!(ended.duration_since(pressed) < Duration::from_secs(10), "took {:?} after Stop", ended.duration_since(pressed));
    }

    #[test]
    fn a_tool_runs_hidden_with_output() {
        // Elevated, several of these commands are refused by design (elevated_tool_ok).
        if !matches!(sprawl_core::elevation(), Ok(false)) { return eprintln!("elevated: the unelevated tool run is not tested here"); }
        let mut o = Outcome::default();
        tool("Write-Output 'hello from a tool'; (Get-Location).Path", &AtomicBool::new(false), &mut o);
        assert!(o.output.iter().any(|l| l == "hello from a tool"), "{:?}", o.output);
        assert!(o.output.iter().any(|l| l.to_lowercase().ends_with(r"\system32")), "{:?}", o.output);
        let mut bad = Outcome::default();
        tool("exit 3", &AtomicBool::new(false), &mut bad);
        assert!(bad.problems.iter().any(|p| p.contains("code 3")), "{:?}", bad.problems);
        // a failing program's code is kept (Out-String used to hide it), and a trailing comment
        // doesn't swallow the rest
        let mut failed = Outcome::default();
        tool("cmd /c exit 5   # a comment", &AtomicBool::new(false), &mut failed);
        assert!(failed.problems.iter().any(|p| p.contains("code 5")), "{:?}", failed.problems);
        let mut missing = Outcome::default();
        tool("no-such-tool-sprawl --clean", &AtomicBool::new(false), &mut missing);
        assert!(!missing.problems.is_empty(), "a tool that isn't there is not a success");
        // non-ASCII output survives
        let mut text = Outcome::default();
        tool("Write-Output 'çğış ok'", &AtomicBool::new(false), &mut text);
        assert!(text.output.iter().any(|l| l == "çğış ok"), "{:?}", text.output);
    }

    /// A dormant Rust build folder, scanned and left untouched, deletes completely with nothing
    /// counted as new: cargo hard-links its outputs (debug\app.exe is deps\app-hash.exe), and
    /// removing one name stamps the file's change time, which must not make the other name
    /// look changed since the scan.
    fn cargo_like(tag: &str) -> PathBuf {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        let base = repo.join("target").join(format!("sprawl-cargo-{tag}-{}", std::process::id())).join("target");
        assert!(!never().in_app_data(&base.to_string_lossy()), "these tests need the repository outside AppData (its rules differ there): {}", base.display());
        let _ = std::fs::remove_dir_all(base.parent().unwrap());
        let debug = base.join("debug");
        for d in ["deps", r"build\app-1\out", r"incremental\app-2\s-1", r".fingerprint\app-3"] {
            std::fs::create_dir_all(debug.join(d)).unwrap();
        }
        std::fs::write(base.join("CACHEDIR.TAG"), b"tag").unwrap();
        std::fs::write(base.join(".rustc_info.json"), b"{}").unwrap();
        for i in 0..20 {
            std::fs::write(debug.join(r"incremental\app-2\s-1").join(format!("{i}.o")), vec![1u8; 100]).unwrap();
            std::fs::write(debug.join("deps").join(format!("libdep{i}.rlib")), vec![2u8; 100]).unwrap();
        }
        for (dep, up) in [("app-hash.exe", "app.exe"), ("app-hash.pdb", "app.pdb"), ("libapp-hash.rlib", "libapp.rlib"), ("app-hash.d", "app.d")] {
            std::fs::write(debug.join("deps").join(dep), vec![3u8; 100]).unwrap();
            std::fs::hard_link(debug.join("deps").join(dep), debug.join(up)).unwrap_or_else(|e| panic!("this test needs hard links on the repository's drive (NTFS): {e}"));
        }
        base
    }

    fn scanned_now(base: &Path) -> Spare {
        let scan = std::sync::Arc::new(sprawl_core::walk::inventory(base, &sprawl_core::Progress::new()).unwrap());
        std::thread::sleep(Duration::from_millis(50));
        let since = SystemTime::now();
        std::thread::sleep(Duration::from_millis(50));
        Spare { since: Some(since), keep: Vec::new(), seen: Some(seen_in(scan)), warned: None, take_new: false, take_root_replaced: None, asked: None, plan_roots: None }
    }

    #[test]
    fn a_dormant_build_folder_deletes_with_nothing_new() {
        for bin in [false, true] {
            let base = cargo_like(if bin { "dormant-bin" } else { "dormant" });
            let spare = scanned_now(&base);
            let s = surprises(&[base.clone()], &spare, 5, &AtomicBool::new(false)).unwrap();
            assert_eq!((s.new_count, s.kept_count), (0, 0), "{s:?}");
            if bin {
                // the Recycle Bin path: only a check of what stays, nothing is sent to the bin
                assert_eq!(whole(&base, &spare, &AtomicBool::new(false), &RunCtx::default(), false, None).map(|w| w.took.took_new), Some(0), "nothing in it must stay");
            } else {
                let o = run(&base, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
                assert_eq!((o.kept_new, o.kept_chosen, o.kept_protected), (0, 0, 0), "{:?}", o.problems);
                assert!(o.problems.is_empty(), "{:?}", o.problems);
                assert!(!base.exists(), "all of it went");
            }
            let _ = std::fs::remove_dir_all(base.parent().unwrap());
        }
    }

    /// Files that appear in a scanned folder after the scan: found before the question, then
    /// deleted by a hand-picked Delete that takes them (and counted), kept by any other.
    #[test]
    fn new_items_go_only_when_the_delete_takes_them() {
        for take in [false, true] {
            let base = cargo_like(if take { "new-take" } else { "new-strict" });
            let mut spare = scanned_now(&base);
            for i in 0..7 {
                std::fs::write(base.join("debug").join("deps").join(format!("fresh{i}.rlib")), b"new").unwrap();
            }
            std::fs::write(base.join("debug").join("fresh.exe"), b"new").unwrap();
            let s = surprises(&[base.clone()], &spare, 5, &AtomicBool::new(false)).unwrap();
            assert_eq!(s.new_count, 8, "{s:?}");
            assert_eq!(s.new.len(), 5, "up to five listed");
            spare.take_new = take;
            let o = run(&base, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
            if take {
                assert_eq!((o.kept_new, o.took_new), (0, 8), "{:?}", o.problems);
                assert!(!base.exists(), "all of it went");
            } else {
                assert_eq!((o.kept_new, o.took_new), (8, 0));
                assert!(base.join("debug").join("fresh.exe").exists());
            }
            let _ = std::fs::remove_dir_all(base.parent().unwrap());
        }
    }

    /// Keep-list items are found and listed with their Keep entry; protected names stay even
    /// when the Delete takes what is new.
    #[test]
    fn kept_items_are_listed_and_protected_ones_still_stay() {
        let base = cargo_like("kept");
        let keep = base.join("debug").join("build");
        let mut spare = scanned_now(&base);
        // an entry inside the kept item and one elsewhere: only those bearing on what the
        // question lists are the entries a yes waives (Astra on PR 27, round 8 #1)
        let inside = keep.join("app-1");
        let elsewhere = base.join("elsewhere");
        spare.keep = vec![keep.clone(), inside.clone(), elsewhere];
        let s = surprises(std::slice::from_ref(&base), &spare, 5, &AtomicBool::new(false)).unwrap();
        assert_eq!(s.keeps, [keep.clone(), inside]);
        spare.keep = vec![keep.clone()];
        let s = surprises(&[base.clone()], &spare, 5, &AtomicBool::new(false)).unwrap();
        assert_eq!((s.kept_count, s.kept.clone(), s.keeps.clone()), (1, vec![keep.clone()], vec![keep.clone()]));
        // a mail store appears after the scan: still on the never-list, taken or not
        std::fs::write(base.join("debug").join("mail.pst"), b"mail").unwrap();
        spare.take_new = true;
        let o = run(&base, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert_eq!((o.kept_chosen, o.kept_protected), (1, 1));
        assert!(keep.exists() && base.join("debug").join("mail.pst").exists());
        // without the Keep (the user went past it), the kept folder goes too
        spare.keep.clear();
        let o = run(&base, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert_eq!((o.kept_chosen, o.kept_protected), (0, 1));
        assert!(!keep.exists() && base.join("debug").join("mail.pst").exists());
        let _ = std::fs::remove_dir_all(base.parent().unwrap());
    }

    /// Astra on PR 27, round 9 #2: what an earlier question couldn't read counts as readable
    /// only when this check opened or listed it itself. Kept above (another window's Keep on
    /// `P`), the walk never reaches `P\private`: it isn't noted.
    #[test]
    fn only_what_the_check_opened_is_readable() {
        let base = repo_dir("readable");
        let p = base.join("P");
        let private = p.join("private");
        std::fs::create_dir_all(&private).unwrap();
        std::fs::write(private.join("a.txt"), b"a").unwrap();
        let file = base.join("loose.txt");
        std::fs::write(&file, b"f").unwrap();
        let stop = AtomicBool::new(false);
        let watch = [private.clone(), file.clone(), base.join("gone")];
        let s = surprises_watching(std::slice::from_ref(&base), &Spare::default(), 5, &stop, &watch).unwrap();
        let mut seen = s.readable.clone();
        seen.sort();
        let mut want = vec![private.clone(), file.clone()];
        want.sort();
        assert_eq!(seen, want, "listed, and opened; a path not there isn't");
        let kept = Spare { keep: vec![p.clone()], ..Default::default() };
        let s = surprises_watching(std::slice::from_ref(&base), &kept, 5, &stop, &watch).unwrap();
        assert_eq!(s.readable, [file], "inside a kept folder: never reached, not readable");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Fable and Astra on PR 27, round 10 (round 11 #2): the re-check's name warning grants
    /// only what it names. Six vaults changed under a warned Thunderbird profile, five named:
    /// those go, the sixth stays. And a named `A.kdbx` doesn't grant `a.kdbx`.
    #[test]
    fn the_name_warning_grants_only_what_it_names() {
        let base = repo_dir("named-grant");
        let tb = base.join("Thunderbird").join("Profiles");
        std::fs::create_dir_all(&tb).unwrap();
        std::fs::write(tb.join("prefs.js"), b"p").unwrap();
        let mut spare = scanned_now(&base);
        let vaults: Vec<PathBuf> = (0..6).map(|i| tb.join(format!("v{i}.kdbx"))).collect();
        for v in &vaults {
            std::fs::write(v, b"v").unwrap();
        }
        spare.warned = Some(warned_set([tb.clone()]));
        let s = surprises(std::slice::from_ref(&tb), &spare, 5, &AtomicBool::new(false)).unwrap();
        assert_eq!((s.named_count, s.named.len()), (6, 5), "{s:?}");
        assert_eq!(s.warn_more, s.named, "only the ones named are granted");
        // the Delete, as the yes gives it: the warning and the named ones
        spare.warned = Some(warned_set(std::iter::once(tb.clone()).chain(s.warn_more.iter().cloned())));
        spare.take_new = true;
        let o = run(&tb, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        let left: Vec<&PathBuf> = vaults.iter().filter(|v| v.exists()).collect();
        assert_eq!(left.len(), 1, "{:?}", o.problems);
        assert!(!s.named.contains(left[0]), "the one not named stays");
        // `A.kdbx` named, `a.kdbx` there: not the item named, so it stays
        let lower = tb.join("a.kdbx");
        std::fs::write(&lower, b"v").unwrap();
        spare.warned = Some(warned_set([tb.clone(), tb.join("A.kdbx")]));
        run(&tb, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(lower.exists(), "another spelling isn't granted");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 12 #3: name grants match exactly. An unchanged `a.kdbx` beside a
    /// granted `A.kdbx` stays; a grant for the folder `A` covers `A\vault.kdbx`, not
    /// `a\vault.kdbx`.
    #[test]
    fn name_grants_match_exactly() {
        let base = repo_dir("grant-exact");
        std::fs::write(base.join("a.kdbx"), b"v").unwrap();
        let spare = Spare { warned: Some(warned_set([base.join("A.kdbx")])), ..Default::default() };
        let o = run(&base, &Action::Clear { days: 0 }, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(base.join("a.kdbx").exists(), "{:?}", o.problems);
        let folder = Spare { warned: Some(warned_set([base.join("A")])), ..Default::default() };
        assert!(folder.was_warned(&base.join("A").join("vault.kdbx")));
        assert!(!folder.was_warned(&base.join("a").join("vault.kdbx")));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 12 #2: a live "N more stay" beats every earlier grant. Six vaults
    /// all granted by the warning made at the scan, all six changed before the live check,
    /// five named: the sixth is recorded by path, and kept so it beats the scan's grant, on
    /// both routes.
    #[test]
    fn the_live_overflow_beats_the_scans_grant() {
        for to_bin in [false, true] {
            let base = repo_dir(if to_bin { "overflow-bin" } else { "overflow" });
            let dir = base.join("vaults");
            std::fs::create_dir_all(&dir).unwrap();
            let vaults: Vec<PathBuf> = (0..6).map(|i| dir.join(format!("v{i}.kdbx"))).collect();
            for v in &vaults {
                std::fs::write(v, b"v").unwrap();
            }
            let mut spare = scanned_now(&base);
            spare.warned = Some(warned_set(vaults.iter().cloned()));
            for v in &vaults {
                std::fs::write(v, b"changed").unwrap();
            }
            let s = surprises(std::slice::from_ref(&dir), &spare, 5, &AtomicBool::new(false)).unwrap();
            assert_eq!((s.named_count, s.named.len(), s.named_more.len()), (6, 5, 1), "{s:?}");
            assert!(s.warn_more.is_empty(), "all granted at the scan already");
            // the Delete, as the app gives it: the scan's grants, and the overflow kept
            spare.take_new = true;
            spare.keep = s.named_more.clone();
            let mut bin = test_bin(&base, u64::MAX);
            run_ctx(&dir, &Action::Remove, &spare, to_bin.then_some(&mut bin), &AtomicBool::new(false), &mut RunCtx::hand_picked(), &mut |_| {});
            let left: Vec<&PathBuf> = vaults.iter().filter(|v| v.exists()).collect();
            assert_eq!(left, [&s.named_more[0]], "to the bin: {to_bin}: only the one the question said stays");
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    /// Astra on PR 27, round 12 #1: a selected item's protection is the question's, folder
    /// rules included. 25 files picked inside `Portable\Thunderbird\Profiles\work` (under the
    /// `?:\**\Thunderbird\Profiles\**` rule, which the tail check doesn't see), the warning
    /// naming 20: those go, the other five stay, to the bin and for good alike.
    #[test]
    fn a_selected_root_under_a_protected_folder_is_judged_as_the_question_judges_it() {
        for to_bin in [false, true] {
            let base = repo_dir(if to_bin { "root-folder-rule-bin" } else { "root-folder-rule" });
            let work = base.join("Portable").join("Thunderbird").join("Profiles").join("work");
            std::fs::create_dir_all(&work).unwrap();
            let files: Vec<PathBuf> = (0..25).map(|i| work.join(format!("note{i:02}.txt"))).collect();
            for f in &files {
                std::fs::write(f, b"x").unwrap();
            }
            assert!(never().path_hit(&files[0]).is_none(), "the tail check alone doesn't see it");
            let spare = Spare { warned: Some(warned_set(files[..20].iter().cloned())), ..Default::default() };
            let mut bin = test_bin(&base, u64::MAX);
            for f in &files {
                run_ctx(f, &Action::Remove, &spare, to_bin.then_some(&mut bin), &AtomicBool::new(false), &mut RunCtx::hand_picked(), &mut |_| {});
            }
            assert!(files[..20].iter().all(|f| !f.exists()), "to the bin: {to_bin}: the named ones go");
            assert!(files[20..].iter().all(|f| f.exists()), "to the bin: {to_bin}: the five not named stay");
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    /// Astra on PR 27, round 11 #1: a selected item's own name is protected as anything inside
    /// it would be. 25 picked disk images, the warning naming 20: those go, the other five
    /// stay, to the bin and for good alike.
    #[test]
    fn a_selected_items_own_name_is_protected() {
        for to_bin in [false, true] {
            let base = repo_dir(if to_bin { "own-name-bin" } else { "own-name" });
            let disks: Vec<PathBuf> = (0..25).map(|i| base.join(format!("disk{i:02}.vhdx"))).collect();
            for d in &disks {
                std::fs::write(d, b"x").unwrap();
            }
            let spare = Spare { warned: Some(warned_set(disks[..20].iter().cloned())), ..Default::default() };
            let mut bin = test_bin(&base, u64::MAX);
            let mut protected = 0;
            for d in &disks {
                let o = run_ctx(d, &Action::Remove, &spare, to_bin.then_some(&mut bin), &AtomicBool::new(false), &mut RunCtx::hand_picked(), &mut |_| {});
                protected += o.kept_protected;
            }
            assert!(disks[..20].iter().all(|d| !d.exists()), "to the bin: {to_bin}: the named ones go");
            assert!(disks[20..].iter().all(|d| d.exists()), "to the bin: {to_bin}: the five not named stay");
            assert_eq!(protected, 5, "to the bin: {to_bin}");
            if to_bin {
                assert_eq!(in_bin(&base).len(), 20);
            }
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    /// Astra on PR 27, round 10 #6: a watched path is noted as read only as the very path
    /// watched. Watching `A` while the folder holds `a`: the check opened `a`, not `A`.
    #[test]
    fn a_watched_path_is_matched_exactly() {
        let base = repo_dir("watch-exact");
        let lower = base.join("a");
        std::fs::write(&lower, b"a").unwrap();
        let stop = AtomicBool::new(false);
        let s = surprises_watching(std::slice::from_ref(&base), &Spare::default(), 5, &stop, &[base.join("A")]).unwrap();
        assert!(s.readable.is_empty(), "another spelling isn't the path watched: {:?}", s.readable);
        let s = surprises_watching(std::slice::from_ref(&base), &Spare::default(), 5, &stop, std::slice::from_ref(&lower)).unwrap();
        assert_eq!(s.readable, [lower], "the very path is");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra and Fable on PR 27, round 9 (round 10 #4): Keep entries past the ones the question
    /// lists are carried by path, not only counted, so the Delete can keep what they cover.
    #[test]
    fn keep_entries_past_those_shown_are_carried() {
        let base = repo_dir("keeps-unshown");
        let kept: Vec<PathBuf> = (0..KEEPS_SHOWN + 5).map(|i| base.join(format!("k{i:02}"))).collect();
        for k in &kept {
            std::fs::create_dir_all(k).unwrap();
            std::fs::write(k.join("a.txt"), b"a").unwrap();
        }
        let spare = Spare { keep: kept.clone(), ..Default::default() };
        let s = surprises(std::slice::from_ref(&base), &spare, 5, &AtomicBool::new(false)).unwrap();
        assert_eq!((s.kept_count, s.keeps.as_slice(), s.keeps_more), (kept.len() as u64, &kept[..KEEPS_SHOWN], 5));
        assert_eq!(s.keeps_unshown, kept[KEEPS_SHOWN..], "every entry past those shown, by path");
        let _ = std::fs::remove_dir_all(&base);
    }

    fn repo_dir(tag: &str) -> PathBuf {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
        let base = repo.join("target").join(format!("sprawl-{tag}-{}", std::process::id()));
        assert!(!never().in_app_data(&base.to_string_lossy()), "these tests need the repository outside AppData (its rules differ there): {}", base.display());
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    /// The picked folder itself isn't the one scanned (another, older folder moved to its
    /// path; or the same id on another volume): listed apart, and it goes only when the
    /// question said so, never as a mere "new" item.
    #[test]
    fn a_picked_item_that_is_not_the_scanned_one_goes_only_when_told() {
        let base = repo_dir("replaced");
        let (x, y) = (base.join("x"), base.join("y"));
        std::fs::create_dir_all(&x).unwrap();
        std::fs::create_dir_all(&y).unwrap();
        std::fs::write(x.join("a.txt"), b"a").unwrap();
        std::fs::write(y.join("b.txt"), b"b").unwrap();
        let mut spare = scanned_now(&base);
        std::fs::rename(&x, base.join("x.old")).unwrap();
        std::fs::rename(&y, &x).unwrap();
        spare.take_new = true;
        let s = surprises(std::slice::from_ref(&x), &spare, 5, &AtomicBool::new(false)).unwrap();
        let found = s.replaced.first().cloned().expect("the moved-in folder is found as not the scanned one");
        assert_eq!((found.path.clone(), s.new_count), (x.clone(), 0), "{s:?}");
        let o = run(&x, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(x.join("b.txt").exists() && o.problems.iter().any(|p| p.contains("not the item that was scanned")), "{:?}", o.problems);
        let strict = Spare { take_new: false, ..spare.clone() };
        assert_eq!(run(&x, &Action::Remove, &strict, &AtomicBool::new(false), &mut |_| {}).kept_new, 1);
        // told about another item than the one there now: stays
        let other_item = Spare { take_root_replaced: Some((found.id ^ 1, found.volume)), ..spare.clone() };
        run(&x, &Action::Remove, &other_item, &AtomicBool::new(false), &mut |_| {});
        assert!(x.join("b.txt").exists());
        let told = Spare { take_root_replaced: Some((found.id, found.volume)), ..spare.clone() };
        let o = run(&x, &Action::Remove, &told, &AtomicBool::new(false), &mut |_| {});
        assert!(!x.exists(), "{:?}", o.problems);
        assert_eq!(o.took_new, 0, "what is inside isn't counted as new again");
        // the same id on another volume
        let z = base.join("z");
        std::fs::create_dir_all(&z).unwrap();
        let (_h, zi) = win::open_attrs(&z).unwrap();
        let (id, vol) = (zi.id, zi.volume.unwrap());
        let seen: Seen = std::sync::Arc::new(move |_p: &Path| SeenAt::Item(id, Some(vol ^ 1)));
        let other = Spare { since: Some(SystemTime::now()), seen: Some(seen), take_new: true, ..Default::default() };
        assert!(other.replaced(&z, &zi));
        assert_eq!(surprises(std::slice::from_ref(&z), &other, 5, &AtomicBool::new(false)).unwrap().replaced, vec![Replaced { path: z.clone(), id, volume: zi.volume }]);
        run(&z, &Action::Remove, &other, &AtomicBool::new(false), &mut |_| {});
        assert!(z.exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A junction made after the scan, under a Delete that takes what is new: the link goes as
    /// a link, what it points to stays.
    #[test]
    fn a_new_junction_goes_as_a_link_only() {
        let base = cargo_like("junction");
        let mut spare = scanned_now(&base);
        spare.take_new = true;
        let outside = base.parent().unwrap().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep.txt"), b"keep").unwrap();
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(base.join("debug").join("link")).arg(&outside).output();
        assert!(made.as_ref().is_ok_and(|o| o.status.success()), "this test needs mklink /J to work: {made:?}");
        let o = run(&base, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(!base.exists(), "{:?}", o.problems);
        assert!(outside.join("keep.txt").exists(), "the link's target stays");
        assert_eq!(o.took_new, 1);
        let _ = std::fs::remove_dir_all(base.parent().unwrap());
    }

    /// Protected names under a Delete that takes what is new: in AppData they stay even in a
    /// warned folder; elsewhere a new one inside a warned folder stays unless the check listed
    /// it (then it is warned about by name, and goes).
    #[test]
    fn new_protected_names_stay_unless_listed() {
        let (temp, _cleanup) = crate::fixtures::dir("sprawl-newnamed");
        assert!(never().in_app_data(&temp.to_string_lossy()), "this test needs %TEMP% inside AppData: {}", temp.display());
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(&temp).unwrap();
        std::fs::write(temp.join("a.txt"), b"a").unwrap();
        let mut spare = scanned_now(&temp);
        spare.take_new = true;
        spare.warned = Some(warned_set([temp.clone()]));
        std::fs::create_dir_all(temp.join("Default").join("Network")).unwrap();
        std::fs::write(temp.join("Default").join("Network").join("Cookies"), b"x").unwrap();
        let s = surprises(std::slice::from_ref(&temp), &spare, 5, &AtomicBool::new(false)).unwrap();
        assert_eq!(s.named_count, 0, "{s:?}");
        let o = run(&temp, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(temp.join("Default").join("Network").join("Cookies").exists() && !temp.join("a.txt").exists(), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&temp);

        let base = cargo_like("newnamed");
        let mut spare = scanned_now(&base);
        spare.take_new = true;
        spare.warned = Some(warned_set([base.clone()]));
        let disk = base.join("debug").join("new.vhdx");
        std::fs::write(&disk, b"disk").unwrap();
        let s = surprises(std::slice::from_ref(&base), &spare, 5, &AtomicBool::new(false)).unwrap();
        assert_eq!((s.named_count, s.warn_more.clone(), s.new_count), (1, vec![disk.clone()], 0), "{s:?}");
        let o = run(&base, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert_eq!(o.kept_protected, 1, "{:?}", o.problems);
        assert!(disk.exists());
        spare.warned = Some(warned_set([base.clone(), disk.clone()]));
        let o = run(&base, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(!base.exists(), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(base.parent().unwrap());
    }

    /// A second name of a file really written to after the scan stays as new.
    #[test]
    fn a_hard_link_rewritten_after_the_scan_stays() {
        let base = cargo_like("rewritten");
        let spare = scanned_now(&base);
        use std::io::Write;
        std::fs::OpenOptions::new().append(true).open(base.join("debug").join("app.exe")).unwrap().write_all(b"more").unwrap();
        let o = run(&base, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(o.kept_new >= 1 && base.join("debug").join("app.exe").exists(), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(base.parent().unwrap());
    }

    /// To the (fixture's own) Recycle Bin one by one, as when a file in the folder is open:
    /// the second names of hard links still go, nothing counted as new.
    #[test]
    fn hard_links_go_to_the_bin_one_by_one_with_nothing_new() {
        use std::os::windows::fs::OpenOptionsExt;
        let base = cargo_like("binlinks");
        let spare = scanned_now(&base);
        let held = base.join("debug").join("deps").join("libdep0.rlib");
        let hold = std::fs::OpenOptions::new().read(true).share_mode(1).open(&held).unwrap();
        let mut bin = test_bin(base.parent().unwrap(), 1 << 40);
        let o = run_with(&base, &Action::Remove, &spare, Some(&mut bin), &AtomicBool::new(false), &mut |_| {});
        assert_eq!(o.kept_new, 0, "{:?}", o.problems);
        assert!(!base.join("debug").join("app.exe").exists() && !base.join("debug").join("deps").join("app-hash.exe").exists(), "{:?}", o.problems);
        assert!(held.exists());
        drop(hold);
        drop(bin);
        let _ = std::fs::remove_dir_all(base.parent().unwrap());
    }

    /// A scan without ids: the run's own deletes change the folders it works in, which must
    /// not make what is left in them, or a sibling picked with them, look new.
    #[test]
    fn without_ids_the_run_own_changes_are_not_new() {
        let base = repo_dir("noid");
        for (d, n) in [("a", 5), ("a\\sub", 3), ("b", 3)] {
            std::fs::create_dir_all(base.join(d)).unwrap();
            for i in 0..n {
                std::fs::write(base.join(d).join(format!("{i}.txt")), b"x").unwrap();
            }
        }
        std::thread::sleep(Duration::from_millis(50));
        let since = SystemTime::now();
        std::thread::sleep(Duration::from_millis(50));
        let seen: Seen = std::sync::Arc::new(|_p: &Path| SeenAt::Unknown);
        let spare = Spare { since: Some(since), seen: Some(seen), ..Default::default() };
        let mut ctx = RunCtx::hand_picked();
        for d in ["a", "b"] {
            let o = run_ctx(&base.join(d), &Action::Remove, &spare, None, &AtomicBool::new(false), &mut ctx, &mut |_| {});
            assert_eq!(o.kept_new, 0, "{d}: {:?}", o.problems);
            assert!(!base.join(d).exists(), "{d}");
        }
        // a folder changed by something else since the scan still holds what it can't know
        std::fs::create_dir_all(base.join("c")).unwrap();
        std::fs::write(base.join("c").join("x.txt"), b"x").unwrap();
        let o = run(&base.join("c"), &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(o.kept_new > 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The run's own changes to a folder are told apart only for a hand-picked Delete, and a
    /// change by something else between them counts for good.
    #[test]
    fn a_folder_changed_by_something_else_stays_changed() {
        let f = Path::new(r"C:\x\f");
        let plain = RunCtx::default();
        assert!(plain.changed(f, 20, 10) && !plain.changed(f, 5, 10), "as before: the time against the scan");
        let mut ctx = RunCtx::hand_picked();
        ctx.met(f, 5, 10);
        ctx.before_ours(f, Some(5), Some(10));
        ctx.changed_by_us(f, Some(20));
        assert!(!ctx.changed(f, 20, 10), "only the run's own change");
        ctx.before_ours(f, Some(20), Some(10));
        ctx.changed_by_us(f, Some(30));
        assert!(!ctx.changed(f, 30, 10));
        // something else moved it before the run's next change
        ctx.before_ours(f, Some(31), Some(10));
        ctx.changed_by_us(f, Some(40));
        assert!(ctx.changed(f, 40, 10), "changed for good");
        // a folder that had changed before the run was met so
        let g = Path::new(r"C:\x\g");
        ctx.met(g, 15, 10);
        assert!(ctx.changed(g, 15, 10));
    }

    /// What the question listed is told apart from what appeared after it, by exact path with
    /// ASCII letters folded, and inside a listed Keep item nothing is told.
    #[test]
    fn what_appears_after_the_question_is_counted_apart() {
        let base = cargo_like("unasked");
        let mut spare = scanned_now(&base);
        std::fs::write(base.join("debug").join("before.exe"), b"new").unwrap();
        let s = surprises(std::slice::from_ref(&base), &spare, 5, &AtomicBool::new(false)).unwrap();
        assert_eq!(s.new_count, 1);
        let listed: Vec<PathBuf> = s.all_new.clone().unwrap().into_iter().map(|p| PathBuf::from(p.to_string_lossy().to_uppercase())).collect();
        spare.take_new = true;
        spare.asked = Some(std::sync::Arc::new(Asked::new(listed, vec![base.join("debug").join("build")])));
        std::fs::write(base.join("debug").join("after.exe"), b"new").unwrap();
        std::fs::write(base.join("debug").join("build").join("inside.txt"), b"new").unwrap();
        let o = run(&base, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(!base.exists(), "{:?}", o.problems);
        assert_eq!((o.took_new, o.unasked, o.unasked_paths.clone(), o.untracked), (3, 1, vec![base.join("debug").join("after.exe")], false));
        let _ = std::fs::remove_dir_all(base.parent().unwrap());
    }

    /// The record of a disk being shrunk goes when Windows confirmed a detach (also after a
    /// Stop whose recovery detached it); a run that never attached clears only its own record.
    #[test]
    fn the_shrink_record_goes_only_when_the_disk_is_known_detached() {
        let o = |a: Option<ShrinkAttachment>| Outcome { shrink_attachment: a, ..Default::default() };
        let launched = ToolRun::Started(None);
        assert!(shrink_record_done(&o(Some(ShrinkAttachment::Detached)), false, &launched));
        assert!(shrink_record_done(&Outcome { tool_interrupted: true, stopped: true, ..o(Some(ShrinkAttachment::Detached)) }, true, &launched));
        assert!(!shrink_record_done(&o(Some(ShrinkAttachment::Attached)), false, &launched));
        assert!(shrink_record_done(&o(None), false, &ToolRun::NotStarted));
        assert!(!shrink_record_done(&o(None), true, &ToolRun::NotStarted), "an earlier run's record is not this run's to clear");
        assert!(!shrink_record_done(&o(None), false, &launched));
    }

    /// Tests: the file or folder at `p` marked offline, as a cloud placeholder is.
    pub(crate) fn mark_offline(p: &Path) {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = p.is_dir();
        // FILE_WRITE_ATTRIBUTES; FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT
        let f = std::fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000 | 0x0020_0000).open(p).unwrap();
        win::set_attributes(&f, if folder { DIRECTORY | 0x1000 } else { 0x1000 }).unwrap();
        drop(f);
        assert_ne!(win::open_attrs(p).unwrap().1.attrs & crate::dupes::NOT_LOCAL, 0, "marked offline: {}", p.display());
    }

    /// Astra on PR 27, round 3 #1: the clean-up and Preview see cloud placeholders as they are
    /// (their reparse point, their cloud and offline bits), whatever mode Windows gave the
    /// program or the thread: the thread's mode is "shown" before the first item is read, and
    /// the mode it had is put back after. If Windows won't show them, nothing is read, nothing
    /// goes and Preview counts nothing.
    #[test]
    fn the_clean_up_sees_cloud_placeholders_as_they_are() {
        // a Windows without the call (before 10 1709) has no cloud files filter
        let Some(before) = win::placeholder_mode() else { return };
        let (base, _cleanup) = crate::fixtures::dir("sprawl-placeholders");
        let fill = |d: &Path| {
            std::fs::create_dir_all(d.join("sub")).unwrap();
            std::fs::write(d.join("sub").join("a.bin"), vec![0u8; 7]).unwrap();
        };
        let (shown, refused) = (base.join("shown"), base.join("refused"));
        fill(&shown);
        fill(&refused);
        // this thread as Windows may set a program by default: placeholders disguised
        assert!(win::set_placeholder_mode(1).is_some_and(|m| m >= 0));
        assert_eq!(win::placeholder_mode(), Some(1));
        win::MODES_SEEN.with(|m| *m.borrow_mut() = Some(Vec::new()));
        let p = preview(&shown, &Action::Remove, &Spare::default(), 0).unwrap();
        let w = would_free(&shown, &Action::Clear { days: 1 }, &Spare::default());
        let o = run(&shown, &Action::Remove, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
        let seen = win::MODES_SEEN.with(|m| m.borrow_mut().take()).unwrap();
        assert!(!shown.exists(), "{:?}", o.problems);
        assert_eq!((p.bytes, p.files, w), (o.freed, o.files, Some(0)), "{:?}", o.problems);
        assert!(seen.len() >= 6 && seen.iter().all(|m| *m == Some(2)), "every item read with placeholders shown: {seen:?}");
        assert_eq!(win::placeholder_mode(), Some(1), "the thread's own mode is put back");
        // Windows won't show them: nothing is read, nothing goes, nothing is counted
        win::EXPOSE_FAILS.with(|f| f.set(true));
        win::MODES_SEEN.with(|m| *m.borrow_mut() = Some(Vec::new()));
        let p = preview(&refused, &Action::Remove, &Spare::default(), 0);
        let w = would_free(&refused, &Action::Match { pattern: "*.bin".into() }, &Spare::default());
        let o = run(&refused, &Action::Remove, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
        win::EXPOSE_FAILS.with(|f| f.set(false));
        let seen = win::MODES_SEEN.with(|m| m.borrow_mut().take()).unwrap();
        assert!(refused.join("sub").join("a.bin").exists());
        assert_eq!((p, w, o.freed, o.files), (Some(Preview::default()), Some(0), 0, 0));
        assert_eq!(o.problems, vec![format!("{}: left alone: Windows wouldn't show cloud files as they are on this thread (a test's refusal)", refused.display())]);
        assert!(seen.is_empty(), "nothing was read: {seen:?}");
        assert_eq!(win::placeholder_mode(), Some(1));
        win::set_placeholder_mode(before);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 3 #2 and round 4 #5: an item the scan can't tell for sure stays
    /// when anything else in its folder could go or be refused, in a run other than a
    /// hand-picked Delete. Three old files, each with its own role: one offline (known by its
    /// id, it stays, refused), one the scan has no id for (it stays, as new), and one known by
    /// its id (it goes). Each role is given to each name in turn, so the walk meets them in all
    /// six orders, deleting for good and sending to the Recycle Bin (where the folder can't go
    /// whole). In every order only the known file goes (at `39ecebf` the unidentified one went
    /// too when the walk met it first), and Preview counts what the run frees. Alone in its
    /// folder, or beside only what Clear finds recent, such an item still goes, and Preview
    /// counts it.
    #[test]
    fn an_unidentified_item_stays_in_a_crowded_folder_in_every_order() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-crowd");
        let roles = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
        let actions = [("remove", Action::Remove), ("clear", Action::Clear { days: 0 }), ("match", Action::Match { pattern: "*.bin".into() }), ("bin", Action::Remove)];
        let names = ["a.bin", "b.bin", "c.bin"];
        let old = filetime(SystemTime::now() - Duration::from_secs(10 * 86_400));
        let (mut cases, mut ids) = (Vec::new(), std::collections::HashMap::new());
        for (name, _) in &actions {
            for (i, order) in roles.iter().enumerate() {
                // its own parent, which nothing changes after the scan time
                let case = base.join(format!("{name}-{i}")).join("case");
                std::fs::create_dir_all(&case).unwrap();
                for (n, f) in names.iter().enumerate() {
                    std::fs::write(case.join(f), vec![0u8; 3 + 2 * n]).unwrap();
                    // role 0: the offline file; role 2: a plain one. The scan knows both by
                    // their ids, and has none for role 1
                    if order[n] == 0 {
                        mark_offline(&case.join(f));
                    }
                    if order[n] != 1 {
                        let info = win::open_attrs(&case.join(f)).unwrap().1;
                        assert!(info.id_exact && info.volume.is_some());
                        ids.insert(lower(&case.join(f)), SeenAt::Item(info.id, info.volume));
                    }
                }
                cases.push(case);
            }
        }
        // alone in its folder; beside a recent file only, for Clear by age
        let alone = base.join("alone").join("case");
        std::fs::create_dir_all(&alone).unwrap();
        std::fs::write(alone.join("u.bin"), vec![0u8; 9]).unwrap();
        let aged = base.join("aged").join("case");
        std::fs::create_dir_all(&aged).unwrap();
        std::fs::write(aged.join("old.bin"), vec![0u8; 13]).unwrap();
        win::set_times(&aged.join("old.bin"), old).unwrap();
        std::fs::write(aged.join("recent.bin"), vec![0u8; 17]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let since = SystemTime::now();
        std::thread::sleep(Duration::from_millis(50));
        // a scan with no id for the others (as on FAT or ReFS, where it has none at all)
        let seen: Seen = std::sync::Arc::new(move |p: &Path| ids.get(&lower(p)).copied().unwrap_or(SeenAt::Unknown));
        let spare = Spare { since: Some(since), seen: Some(seen), ..Default::default() };
        let mut bin = test_bin(&base, 1 << 30);
        let mut cases = cases.into_iter();
        for (name, action) in &actions {
            let to_bin = *name == "bin";
            for order in roles {
                let case = cases.next().unwrap();
                let p = preview_to(&case, action, &spare, 0, to_bin).unwrap();
                let o = run_with(&case, action, &spare, to_bin.then_some(&mut bin), &AtomicBool::new(false), &mut |_| {});
                let left: Vec<bool> = names.iter().map(|f| case.join(f).exists()).collect();
                assert_eq!(left, order.map(|r| r != 2), "{name} {order:?}: only the known plain file goes: {:?}", o.problems);
                // the known plain file's size: 3, 5 or 7 bytes by its name
                let size = 3 + 2 * order.iter().position(|&r| r == 2).unwrap() as u64;
                let (gone, files) = if to_bin { (o.recycled, o.recycled_files) } else { (o.freed, o.files) };
                assert_eq!((gone, files, o.kept_new), (size, 1, 1), "{name} {order:?}: {:?}", o.problems);
                assert_eq!((p.bytes, p.files), (gone, files), "{name} {order:?}: Preview agrees");
                assert_eq!(o.problems.len(), 1, "{name} {order:?}: only the offline file is said: {:?}", o.problems);
            }
        }
        drop(bin);
        let p = preview(&alone, &Action::Remove, &spare, 0).unwrap();
        let o = run(&alone, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(!alone.exists(), "{:?}", o.problems);
        assert_eq!((o.freed, o.files, o.kept_new, p.bytes, p.files), (9, 1, 0, 9, 1), "{:?}", o.problems);
        let clear = Action::Clear { days: 1 };
        let p = preview(&aged, &clear, &spare, 0).unwrap();
        let o = run(&aged, &clear, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(!aged.join("old.bin").exists() && aged.join("recent.bin").exists(), "{:?}", o.problems);
        assert_eq!((o.freed, o.files, o.kept_new, o.kept_recent, p.bytes, p.files), (13, 1, 0, 1, 13, 1), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 3 #3: an item new since the scan, in a Delete that takes what is
    /// new, is counted as taken only once it, or something in it, is gone: a new cloud or
    /// offline file or folder that stays, and a new folder from which nothing went, are not.
    #[test]
    fn a_new_item_is_counted_as_taken_only_once_it_is_gone() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-took-gone");
        std::fs::write(base.join("old.txt"), b"x").unwrap();
        let mut spare = scanned_now(&base);
        spare.take_new = true;
        std::fs::write(base.join("new.bin"), vec![0u8; 5]).unwrap();
        std::fs::write(base.join("off.bin"), vec![0u8; 7]).unwrap();
        mark_offline(&base.join("off.bin"));
        std::fs::create_dir(base.join("cloud")).unwrap();
        mark_offline(&base.join("cloud"));
        std::fs::create_dir(base.join("held")).unwrap();
        std::fs::write(base.join("held").join("off.bin"), vec![0u8; 11]).unwrap();
        mark_offline(&base.join("held").join("off.bin"));
        std::fs::create_dir(base.join("went")).unwrap();
        std::fs::write(base.join("went").join("x.bin"), vec![0u8; 13]).unwrap();
        let o = run(&base, &Action::Clear { days: 0 }, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(!base.join("new.bin").exists() && !base.join("went").exists() && !base.join("old.txt").exists(), "{:?}", o.problems);
        assert!(base.join("off.bin").exists() && base.join("cloud").exists() && base.join("held").join("off.bin").exists(), "{:?}", o.problems);
        let mut took = o.took_paths.clone();
        took.sort();
        assert_eq!((o.took_new, took), (2, vec![base.join("new.bin"), base.join("went")]), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 3 #4: Preview checks the folders above the item before it opens
    /// the item, as the run does: an item that can't be opened below a folder the run refuses
    /// (here, one marked offline) counts nothing, rather than being unknown.
    #[test]
    fn preview_checks_the_folders_above_before_the_item() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-preview-parent");
        let cloud = base.join("cloud");
        std::fs::create_dir(&cloud).unwrap();
        mark_offline(&cloud);
        let gone = cloud.join("gone.bin");
        assert!(win::open_attrs(&gone).is_err());
        for action in [Action::Remove, Action::Clear { days: 1 }, Action::Match { pattern: "*.bin".into() }] {
            assert_eq!(preview(&gone, &action, &Spare::default(), 0), Some(Preview::default()), "{action:?}");
        }
        let o = run(&gone, &Action::Remove, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
        assert_eq!((o.freed, o.files, o.problems.len()), (0, 0, 1), "the run refuses it: {:?}", o.problems);
        // a plain folder above: an item that can't be opened is still unknown
        assert_eq!(preview(&base.join("gone.bin"), &Action::Remove, &Spare::default(), 0), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 3 #5: a privacy part's set holds whole when one of its files is
    /// cloud or offline (deleting it deletes it in the cloud too), as an edit's held file does,
    /// and Preview counts nothing for it.
    #[test]
    fn a_privacy_set_with_a_cloud_or_offline_file_holds_whole() {
        let (base, places, _cleanup) = crate::privacy::tests::fixture("offline-set");
        let prof = places.local.join(r"Google\Chrome\User Data\Default");
        let cookies = vec![prof.join(r"Network\Cookies")];
        mark_offline(&prof.join(r"Network\Cookies-journal"));
        let part = crate::privacy::part("privacy.chrome/cookies").unwrap();
        assert_eq!(set_preview(part, &cookies, &Spare::default(), &places).files, 0, "Preview counts nothing");
        let mut o = Outcome::default();
        let now: std::collections::HashSet<String> = ["explorer.exe".to_string()].into();
        set(part, &cookies, None, &Spare::default(), &AtomicBool::new(false), &places, Some(&now), &|_| Some(Vec::new()), &mut o, &mut |_| {});
        assert!(prof.join(r"Network\Cookies").exists() && prof.join(r"Network\Cookies-journal").exists());
        assert_eq!((o.files, o.freed), (0, 0), "{:?}", o.problems);
        assert_eq!(o.problems, vec![format!("{}: a cloud or offline file; nothing in this set was deleted", prof.join(r"Network\Cookies-journal").display())]);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 3 #6: with the Recycle Bin, a folder with a reparse point that
    /// isn't a link, as the item itself, is said to be a folder, and a file marked offline a file.
    #[test]
    fn to_the_bin_a_special_folder_itself_is_called_a_folder() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-bin-special-word");
        let special = base.join("special");
        std::fs::create_dir(&special).unwrap();
        let tag = win::set_test_reparse(&special).unwrap();
        let off = base.join("off.bin");
        std::fs::write(&off, vec![0u8; 3]).unwrap();
        mark_offline(&off);
        let mut bin = test_bin(&base, 1 << 30);
        for (p, word) in [(&special, "folder"), (&off, "file")] {
            let o = run_with(p, &Action::Remove, &Spare::default(), Some(&mut bin), &AtomicBool::new(false), &mut |_| {});
            assert!(p.exists(), "{:?}", o.problems);
            assert_eq!(o.problems, vec![format!("{}: left alone: a cloud or non-link reparse {word} cannot be recycled safely", p.display())]);
        }
        drop(tag);
        drop(bin);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 4 #1: two items of one plan side by side, A and B, which the scan
    /// has no id for (as on FAT). Each runs on its own, and before, whichever ran first went,
    /// moving the folder's time, which held the other. Judged in the plan, both stay in either
    /// order, and Preview, given the same plan, counts nothing for either. Alone in the plan (the
    /// plan's other item in another folder), such an item goes, and Preview counts it.
    #[test]
    fn items_of_one_plan_side_by_side_stay_in_either_order() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-plan-crowd");
        let make = |case: &str| {
            let dir = base.join(case).join("folder");
            std::fs::create_dir_all(dir.join("a")).unwrap();
            std::fs::write(dir.join("a").join("x.bin"), vec![0u8; 5]).unwrap();
            std::fs::write(dir.join("b.bin"), vec![0u8; 7]).unwrap();
            (dir.join("a"), dir.join("b.bin"))
        };
        let (ab, ba, before, alone) = (make("a-then-b"), make("b-then-a"), make("before"), make("alone"));
        let elsewhere = base.join("elsewhere").join("c");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let since = SystemTime::now();
        std::thread::sleep(Duration::from_millis(50));
        let seen: Seen = std::sync::Arc::new(|_: &Path| SeenAt::Unknown);
        let alone_spare = Spare { since: Some(since), seen: Some(seen), ..Default::default() };
        let in_plan = |(a, b): &(PathBuf, PathBuf)| Spare { plan_roots: Some(std::sync::Arc::new(vec![a.clone(), b.clone()])), ..alone_spare.clone() };
        // as each item ran alone before: the first to run goes, and holds the other
        let spare = alone_spare.clone();
        let first = run(&before.0, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        let second = run(&before.1, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert_eq!((before.0.exists(), first.freed, before.1.exists(), second.kept_new), (false, 5, true, 1), "the order decided it");
        for (case, reversed) in [(&ab, false), (&ba, true)] {
            let spare = in_plan(case);
            let order = if reversed { [&case.1, &case.0] } else { [&case.0, &case.1] };
            for p in order {
                assert_eq!(preview(p, &Action::Remove, &spare, 0).map(|p| (p.bytes, p.files)), Some((0, 0)), "{}", p.display());
            }
            for p in order {
                let o = run(p, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
                assert!(p.exists(), "{}: {:?}", p.display(), o.problems);
                assert_eq!((o.freed, o.files, o.kept_new), (0, 0, 1), "{}: {:?}", p.display(), o.problems);
            }
        }
        // the plan's other item in another folder: alone here, it goes
        let spare = Spare { plan_roots: Some(std::sync::Arc::new(vec![alone.0.clone(), elsewhere.clone()])), ..alone_spare.clone() };
        let p = preview(&alone.0, &Action::Remove, &spare, 0).unwrap();
        let o = run(&alone.0, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(!alone.0.exists(), "{:?}", o.problems);
        assert_eq!((o.freed, o.files, p.bytes, p.files), (5, 1, 5, 1), "{:?}", o.problems);
        // a hand-picked Delete tells its own changes apart: the plan doesn't hold it
        let mut ctx = RunCtx::hand_picked();
        let spare = in_plan(&ab);
        let o = run_ctx(&ab.0, &Action::Remove, &spare, None, &AtomicBool::new(false), &mut ctx, &mut |_| {});
        assert!(!ab.0.exists(), "{:?}", o.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 4 #5: to the Recycle Bin, a folder goes whole only when nothing in
    /// it must stay, and an item the scan can't tell for sure must stay in a crowded folder, as
    /// one by one. An all-local folder with a known file and an unidentified one: the folder
    /// isn't moved whole, the known file goes to the bin, the other stays, and Preview to the
    /// bin agrees.
    #[test]
    fn to_the_bin_a_crowded_unidentified_item_keeps_its_folder_from_going_whole() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-crowd-whole");
        let case = base.join("parent").join("case");
        std::fs::create_dir_all(&case).unwrap();
        std::fs::write(case.join("known.bin"), vec![0u8; 5]).unwrap();
        std::fs::write(case.join("unknown.bin"), vec![0u8; 7]).unwrap();
        let info = win::open_attrs(&case.join("known.bin")).unwrap().1;
        let known = (lower(&case.join("known.bin")), SeenAt::Item(info.id, info.volume));
        std::thread::sleep(Duration::from_millis(50));
        let since = SystemTime::now();
        std::thread::sleep(Duration::from_millis(50));
        let seen: Seen = std::sync::Arc::new(move |p: &Path| if lower(p) == known.0 { known.1 } else { SeenAt::Unknown });
        let spare = Spare { since: Some(since), seen: Some(seen), ..Default::default() };
        let p = preview_to(&case, &Action::Remove, &spare, 0, true).unwrap();
        let mut bin = test_bin(&base, 1 << 30);
        let o = run_with(&case, &Action::Remove, &spare, Some(&mut bin), &AtomicBool::new(false), &mut |_| {});
        assert!(case.join("unknown.bin").exists() && !case.join("known.bin").exists(), "{:?}", o.problems);
        assert_eq!((o.recycled, o.recycled_files, o.kept_new), (5, 1, 1), "{:?}", o.problems);
        assert_eq!((p.bytes, p.files), (5, 1), "Preview agrees");
        drop(bin);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 4 #3: the check before a hand-picked Delete reads with cloud
    /// placeholders shown as they are, as the Delete does, and puts the thread's own mode back
    /// after; where Windows won't show them, it reads nothing.
    #[test]
    fn the_delete_check_sees_cloud_placeholders_as_they_are() {
        let Some(before) = win::placeholder_mode() else { return };
        let (base, _cleanup) = crate::fixtures::dir("sprawl-surprises-placeholders");
        std::fs::create_dir_all(base.join("item").join("sub")).unwrap();
        std::fs::write(base.join("item").join("sub").join("a.bin"), vec![0u8; 3]).unwrap();
        let paths = [base.join("item")];
        assert!(win::set_placeholder_mode(1).is_some_and(|m| m >= 0));
        win::MODES_SEEN.with(|m| *m.borrow_mut() = Some(Vec::new()));
        let s = surprises(&paths, &Spare::default(), 5, &AtomicBool::new(false)).unwrap();
        let seen = win::MODES_SEEN.with(|m| m.borrow_mut().take()).unwrap();
        assert_eq!(s.new_count, 0);
        assert!(seen.len() >= 4 && seen.iter().all(|m| *m == Some(2)), "every item read with placeholders shown: {seen:?}");
        assert_eq!(win::placeholder_mode(), Some(1), "the thread's own mode is put back");
        win::EXPOSE_FAILS.with(|f| f.set(true));
        win::MODES_SEEN.with(|m| *m.borrow_mut() = Some(Vec::new()));
        let s = surprises(&paths, &Spare::default(), 5, &AtomicBool::new(false));
        win::EXPOSE_FAILS.with(|f| f.set(false));
        let seen = win::MODES_SEEN.with(|m| m.borrow_mut().take()).unwrap();
        assert!(seen.is_empty(), "nothing was read: {seen:?}");
        assert!(s.is_err(), "a refusal, not an empty finding: {s:?}");
        win::set_placeholder_mode(before);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 6 #1: what the check before a hand-picked Delete couldn't see (a
    /// folder it couldn't list, here one the run can) is told, and the Delete leaves it and
    /// everything in it: a new file in there the question couldn't list stays. A stopped check
    /// says it didn't look.
    #[test]
    fn what_the_delete_check_could_not_see_stays() {
        let base = cargo_like("unseen-check");
        let mut spare = scanned_now(&base);
        let hidden = base.join("debug").join("deps");
        std::fs::write(hidden.join("new.rlib"), b"new").unwrap();
        CHECK_CANT_LIST.with(|c| c.borrow_mut().push(hidden.clone()));
        let found = surprises(std::slice::from_ref(&base), &spare, 5, &AtomicBool::new(false));
        CHECK_CANT_LIST.with(|c| c.borrow_mut().clear());
        let found = found.unwrap();
        assert_eq!(found.new_count, 0, "it didn't see the new file");
        // as a yes builds the Delete (the app's take_of and keeps_after)
        spare.take_new = true;
        spare.asked = found.all_new.clone().map(|a| std::sync::Arc::new(Asked::new(a, found.kept_all.clone())));
        spare.keep.extend(found.unseen.iter().cloned());
        let o = run(&base, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        assert!(hidden.join("new.rlib").exists(), "the new file the question couldn't list stays: {:?}", o.problems);
        assert!(!base.join("debug").join("incremental").exists(), "the rest went: {:?}", o.problems);
        assert_eq!(found.unseen, [hidden]);
        assert!(surprises(std::slice::from_ref(&base), &scanned_now(&base), 5, &AtomicBool::new(true)).is_err(), "a stopped check didn't look");
        // an item it can't open is unseen too
        let gone = base.join("not-there");
        assert_eq!(surprises(std::slice::from_ref(&gone), &scanned_now(&base), 5, &AtomicBool::new(false)).unwrap().unseen, [gone]);
        let _ = std::fs::remove_dir_all(base.parent().unwrap());
    }

    /// Astra on PR 27, round 5 #1: a check before a hand-picked Delete that Windows wouldn't
    /// let look says so, and the Delete doesn't go ahead, even where the Delete's own thread
    /// could look: a yes takes new items the question didn't list, and this question listed
    /// nothing. The app goes ahead only on what a check found (`delete_check_poll`), as here.
    #[test]
    fn a_refused_delete_check_stops_the_delete() {
        let base = cargo_like("refused-check");
        let mut spare = scanned_now(&base);
        std::fs::write(base.join("debug").join("new.exe"), b"new").unwrap();
        win::EXPOSE_FAILS.with(|f| f.set(true));
        let found = surprises(std::slice::from_ref(&base), &spare, 5, &AtomicBool::new(false));
        win::EXPOSE_FAILS.with(|f| f.set(false));
        if let Ok(found) = &found {
            spare.take_new = true;
            spare.asked = found.all_new.clone().map(|a| std::sync::Arc::new(Asked::new(a, found.kept_all.clone())));
            let _ = run(&base, &Action::Remove, &spare, &AtomicBool::new(false), &mut |_| {});
        }
        assert!(base.join("debug").join("new.exe").exists(), "the new file the question didn't list stays");
        assert!(found.is_err(), "the check says it couldn't look");
        let _ = std::fs::remove_dir_all(base.parent().unwrap());
    }

    /// Astra on PR 27, round 4 #6: Preview holds the folders above the item while it opens it,
    /// as the run holds them: the folder it is in can't be renamed and swapped for another with
    /// a different item at the same name in between.
    #[test]
    fn preview_holds_the_folders_above_while_it_opens_the_item() {
        let (base, _cleanup) = crate::fixtures::dir("sprawl-preview-pin");
        let held = base.join("held");
        std::fs::create_dir(&held).unwrap();
        std::fs::write(held.join("item.bin"), vec![0u8; 5]).unwrap();
        let swapped: std::rc::Rc<std::cell::RefCell<Option<std::io::Result<()>>>> = Default::default();
        let (h, moved, got) = (held.clone(), base.join("moved"), swapped.clone());
        BEFORE_OPEN.with(|b| {
            *b.borrow_mut() = Some(Box::new(move |_: &Path| {
                let r = std::fs::rename(&h, &moved);
                if r.is_ok() {
                    std::fs::create_dir(&h).unwrap();
                    std::fs::write(h.join("item.bin"), vec![0u8; 50]).unwrap();
                }
                *got.borrow_mut() = Some(r);
            }))
        });
        let p = preview(&held.join("item.bin"), &Action::Remove, &Spare::default(), 0);
        BEFORE_OPEN.with(|b| *b.borrow_mut() = None);
        let r = swapped.borrow_mut().take().expect("the hook ran");
        assert!(r.is_err(), "the folder above was renamed while Preview held it");
        assert_eq!(p.map(|p| (p.bytes, p.files)), Some((5, 1)), "the item checked is the one counted");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Astra on PR 27, round 4 #8: a thread whose placeholder mode is 0 (the application's
    /// default) gets 0 back after the clean-up and Preview, as one in mode 1 gets 1.
    #[test]
    fn the_clean_up_puts_back_a_thread_mode_of_0() {
        let Some(before) = win::placeholder_mode() else { return };
        let (base, _cleanup) = crate::fixtures::dir("sprawl-placeholders-0");
        std::fs::create_dir_all(base.join("item").join("sub")).unwrap();
        std::fs::write(base.join("item").join("sub").join("a.bin"), vec![0u8; 7]).unwrap();
        assert!(win::set_placeholder_mode(0).is_some_and(|m| m >= 0));
        assert_eq!(win::placeholder_mode(), Some(0));
        win::MODES_SEEN.with(|m| *m.borrow_mut() = Some(Vec::new()));
        let p = preview(&base.join("item"), &Action::Remove, &Spare::default(), 0).unwrap();
        assert_eq!(win::placeholder_mode(), Some(0), "Preview puts 0 back");
        let o = run(&base.join("item"), &Action::Remove, &Spare::default(), &AtomicBool::new(false), &mut |_| {});
        assert_eq!(win::placeholder_mode(), Some(0), "the run puts 0 back");
        let _ = surprises(std::slice::from_ref(&base), &Spare::default(), 5, &AtomicBool::new(false)).unwrap();
        assert_eq!(win::placeholder_mode(), Some(0), "the Delete's check puts 0 back");
        let seen = win::MODES_SEEN.with(|m| m.borrow_mut().take()).unwrap();
        assert!(!base.join("item").exists(), "{:?}", o.problems);
        assert_eq!((p.bytes, p.files), (o.freed, o.files));
        assert!(!seen.is_empty() && seen.iter().all(|m| *m == Some(2)), "{seen:?}");
        win::set_placeholder_mode(before);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// PR 36 round 3: a count no one waits for any more ends between folders: [`preview_until`]
    /// asks before each folder it lists, and once told to stop counts nothing.
    #[test]
    fn a_preview_told_to_stop_ends_between_folders() {
        // by its long path (a runner's TEMP can be a short 8.3 form, which the walk refuses)
        let (base, _cleanup) = crate::fixtures::dir("sprawl-preview-stop");
        for d in ["a", "b", "c", "a\\x", "b\\y"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
            std::fs::write(base.join(d).join("f.bin"), b"12345").unwrap();
        }
        let whole = preview_to(&base, &Action::Remove, &Spare::default(), 0, false).unwrap();
        assert_eq!(whole.files, 5);
        let asked = std::cell::Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() > 2
        };
        assert!(preview_until(&base, &Action::Remove, &Spare::default(), 0, false, &stop).is_none(), "told to stop: nothing counted");
        assert_eq!(asked.get(), 3, "asked once per folder, and no folder listed after the answer");
        let _ = std::fs::remove_dir_all(&base);
    }

}
