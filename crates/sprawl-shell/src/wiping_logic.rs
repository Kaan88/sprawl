//! Overwrite and delete (F9), and wiping a drive's free space: what the questions say, what is
//! refused, and what a wipe's result means, shared by the front ends.
//!
//! The engine for a file or a folder is `sprawl_advisor::overwrite`; free space is Windows' own
//! `cipher /w:`, run through the clean-up's tool runner. Nothing here ever claims the data is
//! unrecoverable: the words say "overwritten once" and "harder to recover".

use std::path::{Path, PathBuf};

use sprawl_advisor::overwrite;
use sprawl_core::Tree;

/// The short line both questions always carry: what Sprawl can't see.
pub const OLDER_COPIES: &str = "System Restore, shadow copies and the Recycle Bin may hold older copies of files.";

/// What a whole drive means for an overwrite: refused, with the reason. The delete's own checks
/// come before this one.
pub fn whole_drive_refusal(path: &Path) -> Option<String> {
    if path.parent().is_none() {
        return Some("That is a whole drive. Pick a file or folder on it instead.".into());
    }
    None
}

/// What "Overwrite and delete?" says about `picked` (node and path) of the scan `t`: what they
/// are, what Sprawl will do, and what it cannot promise. `total`: what the scan says they hold
/// together. `size`: a size in the user's units.
pub fn overwrite_question(t: &Tree, picked: &[(usize, PathBuf)], total: u64, size: &dyn Fn(u64) -> String) -> String {
    let mut body = String::new();
    if picked.len() == 1 {
        let (n, path) = &picked[0];
        let node = &t.nodes[*n];
        let what = if node.is_dir {
            format!("{} in {}, {}", crate::format::plural(node.files, "file"), crate::format::plural(node.folders, "folder"), size(node.size))
        } else {
            size(node.size)
        };
        body.push_str(&format!("{}\n\n{what}\n\n", path.display()));
    } else {
        for (_, path) in picked.iter().take(12) {
            body.push_str(&format!("{}\n", path.display()));
        }
        if picked.len() > 12 {
            body.push_str(&format!("...and {} more\n", picked.len() - 12));
        }
        body.push_str(&format!("\n{}, {}\n\n", crate::format::plural(picked.len() as u64, "item"), size(total)));
    }
    body.push_str("Sprawl will:\n");
    body.push_str("- overwrite every file once with random data, from its start to the end of the space it takes on disk (a sparse file only where its data is);\n");
    body.push_str("- overwrite its named streams the same way, flush it, set its length to 0, give it a random name in the same folder, and delete it;\n");
    body.push_str("- empty the folders and remove them.\n\n");
    body.push_str("Nothing goes to the Recycle Bin. Files are left alone when they are in use, changed since the scan, kept or protected, links or junctions, cloud or offline, or have another name (a hard link) elsewhere: overwriting one of those names would empty the other too.\n\n");
    body.push_str("What this cannot promise:\n");
    let mut lines: Vec<String> = Vec::new();
    for (n, path) in picked {
        for line in overwrite_limits(Some(t), *n, path) {
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
    }
    for line in lines {
        body.push_str(&format!("- {line}\n"));
    }
    body.push_str(&format!("- {OLDER_COPIES}\n\n"));
    body.push_str("Overwriting once makes the data harder to recover; it does not make it unrecoverable.");
    body
}

/// The limits that apply to this very item, each detected: whether the volume is solid-state
/// or copy-on-write, whether the files are marked compressed, sparse, encrypted or WOF, and
/// whether they are in a cloud-synced folder. The shadow-copy line is added by the question.
/// `tree`: the scan `n` is a node of.
pub fn overwrite_limits(tree: Option<&Tree>, n: usize, path: &Path) -> Vec<String> {
    overwrite_limits_with(tree, n, path, |root| (overwrite::solid_state(root), overwrite::filesystem(root)))
}

fn overwrite_limits_with(tree: Option<&Tree>, n: usize, path: &Path, media: impl FnOnce(&Path) -> (Option<bool>, Option<String>)) -> Vec<String> {
    let mut limits = Vec::new();
    let root = overwrite::drive_root(path);
    let facts = root.as_deref().map(media);
    match facts.as_ref().map(|(solid_state, _)| *solid_state) {
        Some(Some(true)) => limits.push("This drive is solid-state: it moves writes around, so the old data may stay in cells the overwrite never reaches. The drive maker's secure erase, or keeping the drive encrypted with BitLocker, is the stronger answer.".to_string()),
        Some(None) => limits.push("Sprawl couldn't tell whether this drive is solid-state. If it is, it moves writes around, so the old data may stay in cells the overwrite never reaches: the drive maker's secure erase, or BitLocker, is the stronger answer.".to_string()),
        _ => {}
    }
    if facts.and_then(|(_, fs)| fs).is_some_and(|fs| fs.eq_ignore_ascii_case("ReFS")) {
        limits.push("This volume is ReFS, which copies data when it changes: the overwrite may land in new places, leaving the old data.".to_string());
    }
    let Some(t) = tree else { return limits };
    let (mut compressed, mut sparse, mut encrypted, mut wof, mut cloud) = (false, false, false, false, false);
    let mut stack = vec![n];
    while let Some(k) = stack.pop() {
        let node = &t.nodes[k];
        compressed |= node.attributes & 0x800 != 0;
        sparse |= node.attributes & 0x200 != 0;
        encrypted |= node.attributes & 0x4000 != 0;
        wof |= node.attributes & sprawl_core::attr::WOF != 0;
        cloud |= node.attributes & overwrite::NOT_LOCAL != 0;
        stack.extend(node.children.iter().copied());
        // all of them found: no need to look through the rest of a big folder
        if compressed && sparse && encrypted && wof && cloud {
            break;
        }
    }
    let mut marks = Vec::new();
    if compressed {
        marks.push("NTFS-compressed");
    }
    if sparse {
        marks.push("sparse");
    }
    if encrypted {
        marks.push("encrypted (EFS)");
    }
    if !marks.is_empty() {
        limits.push(format!(
            "Some of these files are {}: the overwrite may land in new places, leaving the old data.",
            marks.join(", ")
        ));
    }
    if wof {
        limits.push("Some of these files are Windows-compressed (WOF): they are written out in full while they are overwritten, and the compressed bytes already on the disk may not be overwritten, so the old data may stay there.".to_string());
    }
    if compressed || wof {
        limits.push("Overwriting a compressed file writes it out in full, so it takes its whole length on the disk until it is deleted; Sprawl leaves one alone when the drive hasn't room for the extra room it needs.".to_string());
    }
    if cloud || in_cloud_folder(path) {
        limits.push("Files in a OneDrive or other cloud-synced folder: older versions may stay online.".to_string());
    }
    limits.push("The old names can remain in the file system's own records (the change journal) even after the rename.".to_string());
    limits
}

/// What "Wipe free space on `letter`?" says (`letter`: "E:"): what cipher will do to the volume
/// the review is for, how long it takes, and what it cannot promise.
pub fn wipe_question(letter: &str, review: &overwrite::WipeReview, plan: &overwrite::WipePlan) -> String {
    let mut body = String::new();
    body.push_str(&format!("Windows' cipher will overwrite the free space on {letter}: zeros, then ones, then random data. Every file on the drive stays as it is; only space nothing is using is written over.\n\n"));
    body.push_str(&format!("This approval is for volume {}, not for whatever may later use {letter}. ", review.volume_path().display()));
    body.push_str(if review.uses_system_drive() {
        "This is the volume running Windows. Sprawl rechecks its identity before starting cipher.\n\n"
    } else {
        "Sprawl uses a private mount on a different fixed volume. If it can't verify the mount, nothing is wiped.\n\n"
    });
    body.push_str("It can take hours, and the drive fills up while it runs: other programs may have less room until it finishes. If you stop it, or Sprawl is closed part way, cipher's temporary files stay and keep the drive nearly full until you delete their folder.\n\n");
    body.push_str("What this cannot promise:\n");
    for line in wipe_limits(review.volume_path()) {
        body.push_str(&format!("- {line}\n"));
    }
    body.push_str(&format!("- If cipher leaves its folder behind ({letter}\\EFSTMPWP; by its volume name, {}), Sprawl won't delete it. Once cipher has stopped, check the folder in File Explorer and only delete it if it contains cipher's temporary data.\n", plan.scratch.display()));
    body.push_str(&format!("- {OLDER_COPIES}\n\n"));
    body.push_str("Wiping the free space makes deleted data harder to recover; it does not make it unrecoverable.");
    body
}

/// The limits a free-space wipe can't promise, each detected: solid-state (or a drive Windows
/// can't tell about), a copy-on-write volume. The shadow-copy line is added by the question.
pub fn wipe_limits(root: &Path) -> Vec<String> {
    wipe_media_limits(overwrite::solid_state(root), overwrite::filesystem(root).as_deref())
}

fn wipe_media_limits(solid_state: Option<bool>, filesystem: Option<&str>) -> Vec<String> {
    let mut limits = Vec::new();
    match solid_state {
        Some(true) => limits.push("This drive is solid-state: it moves writes around, so deleted files' data may stay in cells the free-space wipe never reaches. The drive maker's secure erase, or keeping the drive encrypted with BitLocker, is the stronger answer.".to_string()),
        None => limits.push("Sprawl couldn't tell whether this drive is solid-state. If it is, it moves writes around, so deleted files' data may stay in cells the free-space wipe never reaches: the drive maker's secure erase, or BitLocker, is the stronger answer.".to_string()),
        Some(false) => {}
    }
    if filesystem.is_some_and(|fs| fs.eq_ignore_ascii_case("ReFS")) {
        limits.push("This volume is ReFS, which copies data when it changes: writing over the free space may land in new places, leaving the old data.".to_string());
    }
    limits
}

/// What a start's look at the fixed drives found, for the first frame that asks.
static WIPE_LEFT: std::sync::Mutex<Option<Vec<PathBuf>>> = std::sync::Mutex::new(None);

/// The disk files a shrink in an earlier Sprawl never finished with, still held at this start.
static SHRINK_LEFT: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Both startup checks, ready to be handed to the window together.
pub struct WipeLeftovers {
    pub scratch: Vec<WipeScratch>,
    pub shrink: Vec<PathBuf>,
    pub shrink_record: Option<sprawl_advisor::remedies::ShrinkRecovery>,
    pub mounts: Vec<String>,
}

pub struct WipeScratch {
    pub path: PathBuf,
    pub identity: Option<(u64, u128)>,
}

impl WipeScratch {
    fn token(&self) -> Option<String> {
        let (volume, file) = self.identity?;
        Some(format!("{volume:016x}:{file:032x}"))
    }
}

/// Inspect the scratch entry itself through a handle, without following a reparse point.
/// An entry Windows cannot identify is still reported and cannot be marked as already seen.
pub fn wipe_scratch(roots: &[PathBuf]) -> Vec<WipeScratch> {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES};
    let mut options = OpenOptions::new();
    options.access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_NO_RECALL.0 | FILE_FLAG_OPEN_REPARSE_POINT.0);
    overwrite::leftover_scratch(roots).into_iter().map(|path| {
        let identity = options.open(&path).ok().and_then(|file| sprawl_core::local::full_identity(&file).ok());
        WipeScratch { path, identity }
    }).collect()
}

/// New paths, identities still acknowledged, and identities to persist after the user reads
/// the notice. A legacy path-only acknowledgement cannot identify a current scratch entry.
pub fn scratch_news(found: &[WipeScratch], told: &str) -> (Vec<PathBuf>, String, String) {
    let mut news = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut present = std::collections::BTreeSet::new();
    for item in found {
        let token = item.token();
        let known = token.as_ref().is_some_and(|id| told.split('|').any(|previous| previous == id));
        if !known { news.push(item.path.clone()); }
        if let Some(token) = token {
            if known { seen.insert(token.clone()); }
            present.insert(token);
        }
    }
    let join = |ids: std::collections::BTreeSet<String>| ids.into_iter().collect::<Vec<_>>().join("|");
    (news, join(seen), join(present))
}

/// Inspect fixed-drive scratch names and the earlier shrink record. Cipher's scratch is
/// reported for manual inspection because its name alone does not establish ownership.
pub fn inspect_wipe_leftovers(fixed_drives: impl FnOnce() -> Vec<PathBuf>) -> WipeLeftovers {
    let scratch = wipe_scratch(&fixed_drives());
    let shrink_record = sprawl_advisor::remedies::review_shrink_recovery();
    let shrink = shrink_record.as_ref().map_or_else(Vec::new, |review| review.disks.clone());
    WipeLeftovers { scratch, shrink, shrink_record, mounts: Vec::new() }
}

/// At start, off the window's thread: is cipher's `EFSTMPWP` at the top of a fixed drive? A
/// wipe whose Sprawl was closed, ended or crashed leaves it there with the drive's free space
/// in it, and nothing said so (the wipe's marker goes when its process does). Only the folder's
/// name is asked for, on drives Windows calls fixed (`fixed_drives`, asked on that thread).
pub fn look_for_wipe_leftovers(fixed_drives: impl FnOnce() -> Vec<PathBuf> + Send + 'static) {
    std::thread::spawn(|| {
        let scratch = overwrite::leftover_scratch(&fixed_drives());
        let shrink = sprawl_advisor::remedies::shrink_left_attached();
        if let Ok(mut slot) = SHRINK_LEFT.lock() {
            *slot = shrink;
        }
        if let Ok(mut slot) = WIPE_LEFT.lock() {
            *slot = Some(scratch);
        }
    });
}

/// What the start's look found, handed over once: None until the look is in, and from then on.
pub fn take_wipe_leftovers() -> Option<Vec<PathBuf>> {
    WIPE_LEFT.lock().ok().and_then(|mut slot| slot.take())
}

/// The disk files a shrink never finished with, handed over once.
pub fn take_shrink_leftovers() -> Vec<PathBuf> {
    SHRINK_LEFT.lock().map(|mut slot| std::mem::take(&mut *slot)).unwrap_or_default()
}

/// What is said about virtual disks a shrink may have left attached.
pub fn shrink_left_words(disks: &[PathBuf]) -> String {
    let names = disks.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", ");
    format!("Sprawl was closed or ended while it was shrinking {names}, and that file is still in use: Windows may still have it attached. WSL or Docker may not start until it is detached. Open Disk Management, find this disk, and choose Action > Detach VHD; or restart Windows.")
}

/// Of the folders found, the ones not said before; and what to remember as said: exactly
/// those found now, so a folder that went and came back (another wipe) is said again.
pub fn leftover_news(found: &[PathBuf], told: &str) -> (Vec<PathBuf>, String) {
    let was: Vec<&str> = told.split('|').filter(|s| !s.is_empty()).collect();
    let news = found.iter().filter(|p| !was.iter().any(|t| t.eq_ignore_ascii_case(&p.display().to_string()))).cloned().collect();
    (news, found.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("|"))
}

/// After "Stop and close": whether the wipe's result has to be read before Sprawl closes.
/// Cipher's folder still on the drive (it holds the free space cipher had filled), an end
/// Windows hasn't confirmed, or a note such as a mount that is still attached.
pub fn says_before_closing(w: &sprawl_advisor::overwrite::Wiped) -> bool {
    w.scratch_left.is_some() || w.outcome.tool_unconfirmed || !w.outcome.notes.is_empty()
}

/// The card after a wipe: its title says what really happened, and the body is what cipher said.
pub fn wipe_words(w: &sprawl_advisor::overwrite::Wiped) -> (&'static str, String) {
    wipe_result_words(w, false)
}

pub fn wipe_words_after_cleanup(w: &sprawl_advisor::overwrite::Wiped) -> (&'static str, String) {
    wipe_result_words(w, true)
}

fn wipe_result_words(w: &sprawl_advisor::overwrite::Wiped, confirmed: bool) -> (&'static str, String) {
    let o = &w.outcome;
    let mut title = "Free space wiped";
    let mut words = if o.tool_unconfirmed && confirmed {
        title = "Free space wipe ended after a delay";
        let end = if o.timed_out { "The wipe ran out of time. " } else { "" };
        format!("{end}Windows has confirmed that cipher stopped. Check the drive for any temporary files listed below. The free space may be partly overwritten.")
    } else if o.tool_unconfirmed {
        title = "Free space wipe: end not confirmed";
        if o.stopped {
            "Stop was requested, but Windows hasn't confirmed that cipher ended. It may still be running."
        } else if o.timed_out {
            "The wipe ran out of time, but Windows hasn't confirmed that cipher ended. It may still be running."
        } else {
            "Windows hasn't confirmed that cipher ended. It may still be running."
        }.to_string() + " If this isn't the drive Windows runs from, the volume may stay attached in Sprawl's private folder until cipher has ended; Sprawl detaches it at its next start as administrator."
    } else if w.left_before_start {
        title = "Free space wipe not started";
        "Windows' cipher was not started. Nothing was overwritten.".to_string()
    } else if o.stopped {
        title = "Free space wiping stopped";
        "Windows' cipher was stopped before it finished. The rest of the free space was not overwritten.".to_string()
    } else if o.timed_out {
        title = "Free space wipe ran out of time";
        "Windows' cipher was still running after the week Sprawl allows and was ended. The rest of the free space was not overwritten.".to_string()
    } else if w.ok {
        "Windows' cipher wrote over the drive's free space three times: zeros, then ones, then random data. Deleted data is harder to recover now; it is not unrecoverable.".to_string()
    } else {
        title = "Free space wipe didn't finish";
        "Windows' cipher stopped with a problem. Its answer is below. Every file the drive holds is as it was; the free space may be partly overwritten.".to_string()
    };
    if !o.notes.is_empty() {
        words.push_str("\n\n");
        words.push_str(&o.notes.join("\n"));
    }
    if !o.problems.is_empty() {
        words.push_str("\n\n");
        words.push_str(&o.problems.join("\n"));
    }
    if !o.output.is_empty() {
        words.push_str("\n\ncipher said:\n");
        words.push_str(&o.output.join("\n"));
    }
    (title, words)
}

/// `path` is in a folder Windows (or OneDrive) keeps in step with the cloud.
pub fn in_cloud_folder(path: &Path) -> bool {
    let low = path.to_string_lossy().to_lowercase();
    ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().any(|v| {
        std::env::var_os(v).is_some_and(|dir| {
            let dir = dir.to_string_lossy().to_lowercase();
            !dir.is_empty() && low.starts_with(dir.trim_end_matches('\\'))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprawl_advisor::{clean::Outcome, overwrite::Wiped};

    #[test]
    fn overwrite_media_and_attributes_are_warnings() {
        use sprawl_core::{attr, Node, ROOT};
        let tree = Tree {
            root_path: r"X:\folder".into(),
            nodes: vec![
                Node { is_dir: true, children: vec![1], ..Node::default() },
                Node { name: "report.bin".into(), parent: Some(ROOT), attributes: attr::COMPRESSED | 0x200 | attr::ENCRYPTED | attr::WOF | attr::OFFLINE, ..Node::default() },
            ],
            ..Tree::default()
        };
        let limits = overwrite_limits_with(Some(&tree), ROOT, &tree.root_path, |root| {
            assert_eq!(root, Path::new(r"X:\"));
            (Some(true), Some("ReFS".into()))
        }).join("\n");
        for warning in ["solid-state", "ReFS", "NTFS-compressed, sparse, encrypted (EFS)", "Windows-compressed (WOF)", "hasn't room", "cloud-synced", "change journal"] {
            assert!(limits.contains(warning), "missing {warning} in {limits}");
        }
        let unknown = overwrite_limits_with(None, ROOT, &tree.root_path, |_| (None, Some("NTFS".into())));
        assert_eq!(unknown.len(), 1);
        assert!(unknown[0].contains("couldn't tell"));
        assert!(overwrite_limits_with(None, ROOT, &tree.root_path, |_| (Some(false), Some("NTFS".into()))).is_empty());
        assert!(whole_drive_refusal(Path::new(r"X:\")).is_some());
    }

    #[test]
    fn a_confirmed_delayed_timeout_reports_both_the_timeout_and_the_end() {
        let wipe = Wiped { outcome: Outcome { timed_out: true, tool_unconfirmed: true, ..Default::default() },
            ok: false, left_before_start: false, scratch_left: None };
        let (_, body) = wipe_words_after_cleanup(&wipe);
        assert!(body.contains("ran out of time") && body.contains("Windows has confirmed that cipher stopped"));
        assert!(!body.contains("may still be running"));
    }

    #[test]
    fn a_scratch_acknowledgement_requires_both_volume_and_entry_identity() {
        let scratch = |identity| WipeScratch { path: PathBuf::from(r"E:\EFSTMPWP"), identity };
        let (_, _, told) = scratch_news(&[scratch(Some((1, 1)))], "");
        assert!(scratch_news(&[scratch(Some((1, 1)))], &told).0.is_empty());
        for identity in [Some((2, 1)), Some((1, 2)), None] {
            assert_eq!(scratch_news(&[scratch(identity)], &told).0, [PathBuf::from(r"E:\EFSTMPWP")]);
        }
        assert_eq!(scratch_news(&[scratch(Some((1, 1)))], r"E:\EFSTMPWP").0.len(), 1);
    }

    #[test]
    fn free_space_wipe_warns_about_ssd_unknown_media_and_refs() {
        assert!(wipe_media_limits(Some(false), Some("NTFS")).is_empty());
        let ssd = wipe_media_limits(Some(true), Some("refs"));
        assert_eq!(ssd.len(), 2);
        assert!(ssd[0].contains("This drive is solid-state") && ssd[1].contains("ReFS"));
        let unknown = wipe_media_limits(None, None);
        assert_eq!(unknown.len(), 1);
        assert!(unknown[0].contains("couldn't tell whether this drive is solid-state"));
    }

    #[test]
    fn unconfirmed_cipher_end_takes_precedence_over_stop_and_timeout() {
        for stopped in [true, false] {
            let mut w = Wiped {
                outcome: Outcome { stopped, timed_out: !stopped, tool_unconfirmed: true, ..Default::default() },
                ok: false,
                left_before_start: false,
                scratch_left: None,
            };
            let (title, body) = wipe_words(&w);
            assert_eq!(title, "Free space wipe: end not confirmed");
            assert!(body.contains(if stopped { "Stop was requested" } else { "ran out of time" }));
            assert!(body.contains("may still be running") && !body.contains("was stopped") && !body.contains("was ended"));
            w.outcome.tool_unconfirmed = false;
            let (_, body) = wipe_words(&w);
            assert!(body.contains(if stopped { "was stopped" } else { "was ended" }));
        }
    }

    #[test]
    fn scratch_refusal_card_says_cipher_never_started_and_shows_manual_steps() {
        let w = Wiped {
            outcome: Outcome { problems: vec![r"Leave E:\EFSTMPWP alone unless you recognise cipher's temporary files.".into()], ..Default::default() },
            ok: false,
            left_before_start: true,
            scratch_left: None,
        };
        let (title, body) = wipe_words(&w);
        assert_eq!(title, "Free space wipe not started");
        assert!(body.contains("Nothing was overwritten") && body.contains(r"E:\EFSTMPWP"));
    }

    /// Review P2-2: "Stop and close" used to close with the result unread, and a stopped wipe
    /// leaves cipher's folder holding the drive's free space. The result is said first.
    #[test]
    fn stop_and_close_says_what_a_stopped_wipe_left() {
        let scratch = PathBuf::from(r"E:\EFSTMPWP");
        let left = Wiped {
            outcome: Outcome { stopped: true, notes: vec![format!("Cipher's temporary files are still on the drive, in {}. the drive can be almost full until that folder is deleted.", scratch.display())], ..Default::default() },
            ok: false,
            left_before_start: false,
            scratch_left: Some(scratch),
        };
        assert!(says_before_closing(&left));
        let (title, body) = wipe_words(&left);
        assert_eq!(title, "Free space wiping stopped");
        assert!(body.contains(r"E:\EFSTMPWP") && body.contains("almost full"), "{body}");
        assert!(!body.contains("stays written; the rest"), "no line that reads as if the drive were as before: {body}");
        // nothing left behind, or cipher never started: closing at once is right
        let clean = Wiped { outcome: Outcome { stopped: true, ..Default::default() }, ok: false, left_before_start: false, scratch_left: None };
        assert!(!says_before_closing(&clean));
        let never = Wiped { outcome: Outcome { problems: vec!["Stop was requested before cipher started.".into()], ..Default::default() }, ok: false, left_before_start: true, scratch_left: None };
        assert!(!says_before_closing(&never));
        let unconfirmed = Wiped { outcome: Outcome { stopped: true, tool_unconfirmed: true, ..Default::default() }, ok: false, left_before_start: false, scratch_left: None };
        assert!(says_before_closing(&unconfirmed));
    }

    /// Review P2-2: after a crash or a kill nothing was said at the next start. Each folder
    /// found is said once, and again only if it went and came back.
    #[test]
    fn a_leftover_wipe_folder_is_said_once_at_the_next_start() {
        let mut dir = std::env::temp_dir().join(format!("sprawl-wipe-left-{}", std::process::id()));
        let _cleanup_dir = crate::TestCleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        let (e, f) = (dir.join("E"), dir.join("F"));
        std::fs::create_dir_all(e.join("EFSTMPWP")).unwrap();
        std::fs::create_dir_all(&f).unwrap();
        let found = overwrite::leftover_scratch(&[e.clone(), f.clone()]);
        assert_eq!(found, [e.join("EFSTMPWP")]);
        let (news, told) = leftover_news(&found, "");
        assert_eq!(news, found);
        assert!(overwrite::leftover_scratch_words(&news).contains("almost full"));
        // the next start: still there, already said
        let (news, told2) = leftover_news(&found, &told.to_uppercase());
        assert!(news.is_empty() && told2 == told);
        // deleted, then left again by another wipe: said again
        let (news, told3) = leftover_news(&[], &told);
        assert!(news.is_empty() && told3.is_empty());
        assert_eq!(leftover_news(&found, &told3).0, found);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn occupied_scratch_is_a_preflight_refusal_even_without_another_wipe() {
        let mut plan = overwrite::WipePlan {
            marker: PathBuf::from("fixture marker"), scratch: PathBuf::from(r"E:\EFSTMPWP"),
            scratch_present: true, marker_refusal: None,
        };
        let refusal = plan.refusal().unwrap();
        assert!(refusal.contains(r"E:\EFSTMPWP") && refusal.contains("won't start a wipe"));
        plan.scratch_present = false;
        assert!(plan.refusal().is_none());
    }
}
