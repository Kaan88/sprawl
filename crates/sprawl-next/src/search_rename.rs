//! F2 in Search: review a single row and rename its live entry in the same folder.

use std::{collections::HashSet, fs::File, io, ops::Range, path::{Path, PathBuf}, sync::Arc, time::SystemTime};

use sprawl_advisor::safety::{self, Never};
use sprawl_core::{compact::CompactIndex, local, ScanMethod, MULTIPLE, ROOT};
use sprawl_shell::{drives, manual_delete, search_places};

use crate::{page, row_action::RowPath, rowmenu::SearchRows, Next};

const CHANGED: &str = "The results changed while the question was open, so nothing was renamed.";
const GONE: &str = "It isn't there any more. Scan again to refresh the results.";
const REPLACED: &str = "It was replaced while the question was open. Scan again first.";
const NOT_RECORDED: &str = "The scan didn't record which item this is. Scan its folder before renaming it.";
const REPLACED_SINCE_SCAN: &str = "This item changed since it was scanned. Scan its folder again before renaming it.";
const KIND_CHANGED: &str = "It changed since it was found (a file became a folder or the other way round). Scan again first.";
const FOLDER_CHANGED: &str = "The folder changed since its drive was read, so what it holds isn't known. Refresh the drive's results (or scan the folder) and try again.";
const BUSY: &str = "Renaming waits until scanning, Check again and other file operations finish.";
const SAVED: &str = "This result comes from a saved scan, which shows how a place was and not what is there now. Rename it from Explorer, or scan the folder first.";

/// Names Windows keeps for devices, with or without an extension.
const DEVICES: [&str; 30] = [
    "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "COM\u{b9}", "COM\u{b2}", "COM\u{b3}", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6",
    "LPT7", "LPT8", "LPT9", "LPT\u{b9}", "LPT\u{b2}", "LPT\u{b3}",
];

/// Why `name` can't be a file or folder name on Windows.
fn invalid_name(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("Type a name.".into());
    }
    // Windows counts UTF-16 units
    if name.encode_utf16().count() > 255 {
        return Some("A name can have at most 255 characters.".into());
    }
    if let Some(c) = name.chars().find(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (*c as u32) < 32) {
        let shown = if (c as u32) < 32 { "a control character".to_string() } else { format!("\u{201c}{c}\u{201d}") };
        return Some(format!("A name can't contain {shown}. None of < > : \" / \\ | ? * is allowed."));
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Some("A name can't end with a dot or a space (Windows would drop it).".into());
    }
    let stem = name.split('.').next().unwrap_or("").trim_end();
    if DEVICES.iter().any(|d| d.eq_ignore_ascii_case(stem)) {
        return Some(format!("\u{201c}{stem}\u{201d} is a name Windows keeps for a device."));
    }
    None
}

/// The extension of file name `name`: what follows its last dot, if both parts are not empty
/// and it looks like an extension (letters and digits, at most 10; "Report v1.2 final" has none).
fn extension(name: &str) -> Option<&str> {
    name.rsplit_once('.')
        .filter(|(a, b)| !a.is_empty() && !b.is_empty() && b.chars().count() <= 10 && b.chars().all(char::is_alphanumeric))
        .map(|(_, e)| e)
}

/// What `typed` makes of the name `old`: a file keeps its extension unless what was typed has a
/// dot of its own.
fn new_name(old: &str, is_dir: bool, typed: &str) -> Result<String, String> {
    // untouched (or typed the same) is no change, even when trimming would make one
    if typed == old {
        return Err("That is already its name.".into());
    }
    let typed = typed.trim();
    if typed.is_empty() {
        return Err("Type a name.".into());
    }
    let name = match extension(old) {
        Some(ext) if !is_dir && !typed.contains('.') => format!("{typed}.{ext}"),
        _ => typed.to_string(),
    };
    if let Some(why) = invalid_name(&name) {
        return Err(why);
    }
    if name == old {
        return Err("That is already its name.".into());
    }
    Ok(name)
}

type Identity = (u64, u128);

fn identity(file: &File) -> io::Result<Identity> {
    let (volume, id) = local::full_identity(file)?;
    if volume == 0 { return Err(io::Error::other("No volume identity")); }
    if id == 0 { return Err(io::Error::other("No file identity")); }
    Ok((volume, id))
}

#[derive(Debug, PartialEq)]
enum Bad {
    Name { why: String, initial: String },
    Stop(String),
}

struct Source<'a> {
    path: &'a Path,
    is_dir: bool,
    // Only other-place folders have the extra check against their index's read time.
    folder_read: Option<SystemTime>,
}

impl Source<'_> {
    fn parent(&self) -> Result<local::Directory, String> {
        let dir = self.path.parent().ok_or("It has no folder to be renamed in.")?;
        local::directory(dir).map_err(|e| format!("Sprawl couldn't hold its folder safely ({e}), so nothing was renamed."))
    }

    fn name(&self) -> Result<&str, String> {
        self.path.file_name().and_then(|name| name.to_str()).ok_or_else(|| "Sprawl couldn't read its name safely.".into())
    }

    fn check(&self, file: &File) -> Result<Identity, String> {
        let metadata = file.metadata().map_err(windows_said)?;
        if metadata.is_dir() != self.is_dir && !metadata.file_type().is_symlink() {
            return Err(KIND_CHANGED.into());
        }
        if self.folder_read.is_some_and(|read_at| metadata.modified().map_or(true, |modified| modified > read_at)) {
            return Err(FOLDER_CHANGED.into());
        }
        identity(file).map_err(|e| format!("Sprawl couldn't verify which item this is ({e}), so nothing was renamed."))
    }

    fn open(&self, parent: &local::Directory, access: u32, share: u32) -> Result<File, String> {
        parent.open_rename_source(self.name()?, access, share).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound { GONE.into() } else { windows_said(e) }
        })
    }

    fn observe(&self) -> Result<Identity, String> {
        let parent = self.parent()?;
        let file = self.open(&parent, 0, local::SHARE_READ | local::SHARE_WRITE | local::SHARE_DELETE)?;
        self.check(&file)
    }

    fn rename(&self, expected: Identity, name: &str, before_move: impl FnOnce(&Path, &File) -> Result<Option<local::RenameFolders>, String>) -> Result<local::Directory, Bad> {
        let parent = self.parent().map_err(Bad::Stop)?;
        let access = local::DELETE | if self.is_dir { local::READ_DATA } else { 0 };
        let file = self.open(&parent, access, local::SHARE_READ | local::SHARE_WRITE).map_err(Bad::Stop)?;
        let to = self.path.with_file_name(name);
        if self.check(&file).map_err(Bad::Stop)? != expected {
            return Err(Bad::Stop(REPLACED.into()));
        }
        let taken = || Bad::Name { why: format!("“{name}” is already in that folder. Choose another name."), initial: name.into() };
        let occupied = !same_spelling(self.name().map_err(Bad::Stop)?, name) && to.symlink_metadata().is_ok();
        let reviewed = before_move(&to, &file).map_err(Bad::Stop)?;
        if occupied {
            return Err(taken());
        }
        if reviewed.as_ref().is_some_and(|folders| !folders.unchanged()) {
            return Err(Bad::Stop("The folder's contents changed during the rename check. Nothing was renamed.".into()));
        }
        // Windows may refuse a directory rename with handles open below it.
        drop(reviewed);
        // Even a collision after the check cannot replace the destination. The source
        // and destination folder are the handles already checked, even for a case change.
        parent.rename_in(&file, name, false).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists { taken() } else { Bad::Stop(windows_said(e)) }
        })?;
        Ok(parent)
    }
}

fn windows_said(e: io::Error) -> String {
    format!("Windows said: {e}")
}

fn same_spelling(old: &str, name: &str) -> bool {
    old.to_lowercase() == name.to_lowercase()
}

fn kept_refusal(path: &Path, kept: &[PathBuf]) -> Option<String> {
    let path = search_places::norm(path);
    kept.iter().find(|kept| {
        let kept = search_places::norm(kept);
        !kept.is_empty() && search_places::within(&kept, &path)
    }).map(|kept| format!("A rename would leave the Keep naming a path that is gone. {}.", sprawl_advisor::memory::keep_reason(kept)))
}

fn path_refusal(path: &Path, kept: &[PathBuf]) -> Option<String> {
    if local::lexical(path).is_err() {
        return Some(format!("{}\n\nisn't on a local drive. Sprawl shows network folders read only and renames only on local drives. Rename it in Explorer.", path.display()));
    }
    manual_delete::path_refusal(path).or_else(|| kept_refusal(path, kept))
}

fn protected_child(path: &str, rule: &str) -> String {
    format!("This folder holds\n{path}\n\nwhich is protected ({rule}), so it can't be renamed.")
}

/// A compact index is preordered, but at depth 255 its parent links tell where
/// a branch ends.
fn subtree(ix: &CompactIndex, id: u32) -> Range<u32> {
    let depth = ix.depth(id);
    let mut end = id + 1;
    while end < ix.len() as u32 {
        if depth < 255 {
            if ix.depth(end) <= depth {
                break;
            }
        } else {
            let mut ancestor = end;
            while ancestor > id {
                let Some(parent) = ix.parent(ancestor) else { break };
                ancestor = parent;
            }
            if ancestor != id {
                break;
            }
        }
        end += 1;
    }
    id..end
}

/// Use the original spelling in overlapping indexes, including on a case-sensitive
/// drive. The selected index itself has an even better key: its item ordinal.
fn exact_item(ix: &CompactIndex, path: &Path) -> Option<u32> {
    if ix.is_empty() { return None; }
    let mut item = 0;
    for part in path.strip_prefix(ix.root_path()).ok()?.iter() {
        let end = subtree(ix, item).end;
        let mut next = item + 1;
        while next < end && part != ix.name(next).as_str() {
            next = subtree(ix, next).end;
        }
        if next == end { return None; }
        item = next;
    }
    Some(item)
}

fn rename_in_tree(tree: &mut sprawl_core::Tree, node: usize, old: &Path, to: &Path, name: &str, names: Option<&HashSet<String>>) {
    let parent = tree.nodes[node].parent.expect("a rename has a parent");
    // Compare names as listed by the filesystem. If it still lists a differently
    // cased sibling, it is a distinct entry and stays in the tree.
    let stale: Vec<_> = tree.nodes[parent].children.iter().copied().filter(|&sibling| {
        let sibling_name = &tree.nodes[sibling].name;
        sibling != node && (sibling_name == name || names.is_some_and(|names| !names.contains(sibling_name)))
    }).collect();
    for &sibling in &stale {
        let path = tree.path_of(sibling);
        tree.volumes.retain(|(root, _)| !root.starts_with(&path));
    }
    sprawl_shell::tree_edit::detach_many(tree, stale, None);
    let moved: Vec<_> = tree.volumes.iter().filter_map(|(path, volume)| {
        let tail = path.strip_prefix(old).ok()?;
        let path = if tail.as_os_str().is_empty() { to.to_path_buf() } else { to.join(tail) };
        Some((path, *volume))
    }).collect();
    tree.volumes.retain(|(path, _)| !path.starts_with(old) && !path.starts_with(to));
    tree.volumes.extend(moved);
    tree.nodes[node].name = name.into();
}

fn more_folder_refusal(ix: &CompactIndex, id: u32, never: &Never) -> Option<String> {
    let matcher = never.tail_matcher();
    for item in subtree(ix, id) {
        if matcher.maybe(&ix.name(item)) {
            let mut names = Vec::new();
            safety::push_names_above(&mut names, Some(item), |i| ix.name(i), |i| ix.parent(i), |i| ix.path_of(i));
            if let Some(rule) = matcher.hit(&names) {
                return Some(protected_child(&ix.path_of(item).display().to_string(), rule));
            }
        }
    }
    None
}

struct Target {
    selection: SearchRows,
    row: RowPath,
    is_dir: bool,
    identity: Identity,
    index: Arc<CompactIndex>,
    item: u32,
    refresh_drive: bool,
}

struct Review {
    scan_node: Option<usize>,
    folder_read: Option<SystemTime>,
    identity: Identity,
}

fn review_folder(file: &File, old: &Path, to: &Path) -> Result<Option<local::RenameFolders>, String> {
    use std::os::windows::fs::MetadataExt;
    let unavailable = |e| format!("Sprawl couldn't check what the folder holds ({e}), so nothing was renamed.");
    let metadata = file.metadata().map_err(unavailable)?;
    if !metadata.is_dir() || metadata.file_attributes() & sprawl_core::attr::REPARSE_POINT != 0 {
        return Ok(None);
    }
    let never = Never::default_list();
    let tails = never.tail_matcher();
    let mut refusal = None;
    let reviewed = local::review_rename_folder(file, |relative| {
        let name = relative.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        if relative.parent().is_some_and(|p| p.as_os_str().is_empty()) || tails.maybe(name) {
            for path in [old.join(relative), to.join(relative)] {
                if let Some(rule) = never.path_hit(&path) {
                    refusal = Some(protected_child(&path.display().to_string(), rule));
                    return false;
                }
            }
        }
        true
    }).map_err(unavailable)?;
    if let Some(why) = refusal { return Err(why); }
    Ok(reviewed)
}

impl Next {
    fn rename_keeps(&mut self) -> Result<Vec<PathBuf>, String> {
        let mut kept = self.page.slots.get_mut(page::CLEANERS_TAB).and_then(|s| s.body()).and_then(|b| b.kept_paths()).unwrap_or_default();
        sprawl_advisor::memory::refresh_keeps(&mut kept).map_err(|e| format!("Nothing was renamed: {e}."))?;
        Ok(kept)
    }

    fn rename_fresh(&self, selection: &SearchRows) -> Result<(), String> {
        if let Some(why) = self.page.search_mutation_refusal(selection) {
            let answer_changed = !self.page.live()
                || (selection.gen, selection.place_gen, selection.scan_id) != (self.page.hits.gen, self.page.place_gen, self.page.scan_id);
            return Err(if answer_changed { CHANGED } else { why }.into());
        }
        if self.page.target_row_count() != 1 || self.page.target_rows() != selection.rows {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn rename_review(&mut self, selection: &SearchRows, row: &RowPath, is_dir: bool) -> Result<Review, String> {
        let reads = self.page.slots.iter_mut().any(|s| s.body().is_some_and(|b| b.reads_folders()));
        if !self.saves || crate::clean_flow::process_sealed() || self.page.header.job.is_some()
            || self.file_op_refusal(BUSY).is_some() || reads || self.updater.applying
            || self.page.deleting.card()
            || self.page.date_reading || self.file_operation_running() || self.page.rereads.busy()
        {
            return Err(BUSY.into());
        }
        self.rename_fresh(selection)?;
        let kept = self.rename_keeps()?;
        let path = row.named_path();
        let result = *selection.rows.first().ok_or(manual_delete::pick_words(false).1)?;
        let (place, id) = self.page.hits.item(result).ok_or(CHANGED)?;
        if place.ix.path_of(id) != path || place.ix.is_dir(id) != is_dir {
            return Err(CHANGED.into());
        }
        if place.saved.is_some() {
            return Err(SAVED.into());
        }
        let scan_node = if place.scan { Some(self.page.search_node(result).ok_or(CHANGED)?) } else { None };
        let mut folder_read = None;
        if let Some(node) = scan_node {
            let shown = self.page.shown_tree().ok_or(CHANGED)?;
            if shown.method == ScanMethod::Csv {
                return Err("This view was loaded from a CSV file, so it may not match the disk. Scan the folder to rename from it.".into());
            }
            if node == ROOT || (shown.nodes[ROOT].name == MULTIPLE && shown.nodes[node].parent == Some(ROOT)) {
                return Err("That is one of the scanned folders itself.".into());
            }
        } else if search_places::overlaps_roots(&search_places::norm(path), &search_places::current_roots(self.page.tree.as_deref())) {
            return Err("It is, or holds, the scan on screen, which a rename here would put out of step with the disk. Rename it in Explorer, or scan its folder on its own first.".into());
        }
        if let Some(why) = path_refusal(path, &kept) {
            return Err(why);
        }
        row.verify(drives::scan_stamp)?;
        if let Some(node) = scan_node {
            let shown = self.page.shown_tree().ok_or(CHANGED)?;
            let whole = self.page.tree.as_ref().ok_or(CHANGED)?;
            let inside = if !Arc::ptr_eq(shown, whole) && is_dir {
                sprawl_advisor::find_path(whole, path).ok_or("A filter is on and this folder isn't in the whole scan, so what it holds isn't known. Clear the filter first.")?
            } else {
                node
            };
            // Under a filter, the shown node ID only identifies the same node in the
            // whole scan when it has been resolved there by path.
            let tree = if is_dir { whole } else { shown };
            if let Some((at, rule)) = Never::default_list().hit_inside(tree, inside) {
                return Err(protected_child(&at, rule));
            }
            // Stage only a node that the whole scan can identify by its exact spelling.
            let node = sprawl_advisor::find_path(whole, path).filter(|&n| whole.path_of(n) == path).ok_or(CHANGED)?;
            let file_id = whole.nodes[node].id;
            let volume = whole.volume_of(path).filter(|_| file_id != 0).ok_or(NOT_RECORDED)?;
            return Ok(Review { scan_node: Some(node), folder_read, identity: (volume, file_id.into()) });
        }
        if is_dir {
            folder_read = Some(place.read_at.ok_or(FOLDER_CHANGED)?);
            if path.symlink_metadata().and_then(|m| m.modified()).map_or(true, |modified| modified > folder_read.unwrap()) {
                return Err(FOLDER_CHANGED.into());
            }
            if let Some(why) = more_folder_refusal(&place.ix, id, &Never::default_list()) {
                return Err(why);
            }
        }
        let (volume, file_id) = place.ix.recorded_identity(id).ok_or(NOT_RECORDED)?;
        let identity = (volume, file_id.into());
        Ok(Review { scan_node, folder_read, identity })
    }

    pub(super) fn rename_command(&mut self) {
        if !self.page.on_search() {
            return;
        }
        match self.page.target_row_count() {
            0 => return self.refuse("Pick the result to rename first."),
            1 => {}
            _ => return self.refuse("F2 renames one result at a time. Pick just one."),
        }
        self.let_go_presses();
        self.page.last_press = None;
        match self.begin_rename() {
            Ok(dialog) => self.page.rename = Some(dialog),
            Err(why) => self.page.deleting.notice("Not renamed", &why),
        }
        self.page.touch();
    }

    fn begin_rename(&mut self) -> Result<Dialog, String> {
        let selection = self.page.search_selection(self.page.target_rows());
        let result = *selection.rows.first().ok_or(manual_delete::pick_words(false).1)?;
        let row = self.search_row_path(result).ok_or(CHANGED)?;
        let (place, id) = self.page.hits.item(result).ok_or(CHANGED)?;
        let is_dir = place.ix.is_dir(id);
        let index = place.ix.clone();
        let refresh_drive = place.slot.is_some();
        let review = self.rename_review(&selection, &row, is_dir)?;
        let source = Source { path: row.named_path(), is_dir, folder_read: review.folder_read };
        if source.observe()? != review.identity {
            return Err(REPLACED_SINCE_SCAN.into());
        }
        let initial = source.name()?.to_owned();
        Ok(Dialog::new(Target { selection, row, is_dir, identity: review.identity, index, item: id, refresh_drive }, &initial))
    }

    fn rename_confirm(&mut self, mut dialog: Dialog, reread: impl FnOnce(&mut Self, u64, Vec<RowPath>, &[PathBuf], bool)) {
        let target = &dialog.target;
        let path = target.row.named_path();
        match self.rename_checked(target, dialog.typed()) {
            Ok((name, review, parent)) => self.rename_refresh(target, &name, review, &parent, reread),
            Err(Bad::Name { why, initial }) => {
                dialog.edit(&initial, why);
                self.page.rename = Some(dialog);
            }
            Err(Bad::Stop(why)) => self.page.deleting.notice("Not renamed", &format!("{why}\n\n{}", path.display())),
        }
        self.page.touch();
    }

    fn rename_checked(&mut self, target: &Target, typed: &str) -> Result<(String, Review, local::Directory), Bad> {
        let path = target.row.named_path();
        let review = self.rename_review(&target.selection, &target.row, target.is_dir).map_err(Bad::Stop)?;
        let source = Source { path, is_dir: target.is_dir, folder_read: review.folder_read };
        if review.identity != target.identity || source.observe().map_err(Bad::Stop)? != target.identity {
            return Err(Bad::Stop(REPLACED.into()));
        }
        let name = new_name(source.name().map_err(Bad::Stop)?, target.is_dir, typed)
            .map_err(|why| Bad::Name { why, initial: typed.into() })?;
        let parent = source.rename(target.identity, &name, |to, file| {
            let kept = self.rename_keeps()?;
            if let Some(why) = path_refusal(path, &kept).or_else(|| path_refusal(to, &kept)) {
                return Err(why);
            }
            let reviewed = if target.is_dir { review_folder(file, path, to)? } else { None };
            target.row.verify(drives::scan_stamp)?;
            self.rename_fresh(&target.selection)?;
            Ok(reviewed)
        })?;
        Ok((name, review, parent))
    }

    fn rename_refresh(&mut self, target: &Target, name: &str, review: Review, parent: &local::Directory, reread: impl FnOnce(&mut Self, u64, Vec<RowPath>, &[PathBuf], bool)) {
        let old = target.row.named_path();
        let to = old.with_file_name(name);
        let old_name = old.file_name().expect("renamed a named item").to_string_lossy();
        let case_only = same_spelling(&old_name, name);
        let omit = !case_only || old.symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
        if omit {
            self.omit_renamed_results(target);
        }
        let scan = target.selection.scan_id;
        let areas = [old.to_path_buf(), to.clone()];
        if let Some(node) = review.scan_node {
            let mut tree = self.page.tree.take().expect("reviewed scan");
            let root = tree.component_roots().into_iter().find(|root| old.starts_with(root)).expect("reviewed scan root");
            // Scans use a lossy display name for invalid UTF-16. Match that
            // representation here so those siblings aren't mistaken for absent entries.
            let names = std::fs::read_dir(&parent.path).and_then(|entries| {
                entries.map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
                    .collect::<io::Result<Vec<_>>>()
            }).ok().filter(|names| names.iter().filter(|entry| entry.as_str() == name).count() == 1)
                .map(|names| names.into_iter().collect());
            let again = if names.is_some() { sprawl_shell::shellmenu::rescan_target(&to, &root) } else { parent.path.clone() };
            rename_in_tree(Arc::make_mut(&mut tree), node, old, &to, name, names.as_ref());
            // Publish through the same path as a reread, including a rebuild of any filter.
            self.publish_rescanned_tree(Arc::unwrap_or_clone(tree));
            reread(self, scan, vec![target.row.at(&again)], &areas, false);
            self.say_rename_reread(format!("Renamed {old_name} to {name}. Reading its folder again…"));
        } else {
            reread(self, scan, Vec::new(), &areas, false);
            if omit {
                self.other_search_places_changed();
            }
            let line = if !target.refresh_drive {
                "Scan its folder to see the new name in Search."
            } else if !omit {
                "The list may still show the old spelling until the drive is read again (Refresh under the results)."
            } else {
                "It shows under its new name once the drive is read again (Refresh under the results)."
            };
            self.page.said = Some(format!("Renamed {old_name} to {name}. {line}"));
        }
    }

    fn omit_renamed_results(&mut self, target: &Target) {
        let range = |ix: &Arc<CompactIndex>| {
            let id = if Arc::ptr_eq(ix, &target.index) { target.item } else { exact_item(ix, target.row.named_path())? };
            Some(subtree(ix, id))
        };
        let affected: Vec<_> = self.page.more.slots().iter().enumerate().filter_map(|(slot, p)| {
            let place = p.as_ref().filter(|place| place.as_of.is_none())?;
            Some((slot, range(&place.ix)?))
        }).collect();
        for (slot, range) in affected {
            let _ = self.page.more.record_gone(slot, range);
        }
        for place in &mut self.page.places {
            if !place.scan && place.slot.is_none() && place.saved.is_none() {
                if let Some(range) = range(&place.ix) {
                    Arc::make_mut(place).gone.push(range);
                }
            }
        }
    }
}

use mdshared_ui::{
    controls::field::{self, FramedField},
    gfx::{rgb, Face, Painter, Rect, Wrap},
    host::{Button, Cx, Event},
    keys::KeyName,
    press::Armed,
    textfield::{EditKey, FieldInput, FieldOutcome},
    theme::Palette,
};

use crate::Msg;
use crate::theme_style::button;

pub(super) const FIELD_TIMER: &str = "search-rename-field";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    Name,
    Rename,
    Cancel,
}

impl Control {
    fn next(self, backwards: bool) -> Self {
        match (self, backwards) {
            (Self::Name, false) | (Self::Cancel, true) => Self::Rename,
            (Self::Rename, false) | (Self::Name, true) => Self::Cancel,
            _ => Self::Name,
        }
    }
}

pub(crate) struct Dialog {
    target: Target,
    field: FramedField,
    input: FieldInput,
    focus: Control,
    armed: Armed<Control>,
    hover: Option<Control>,
    note: String,
    initial: String,
    displayed_initial: String,
    edited: bool,
    path_area: Rect,
    path_scroll: crate::help::Scroll,
    path_bar: mdshared_ui::scroll::BarPointer,
    entry: Rect,
    rename: Rect,
    cancel: Rect,
}

impl Dialog {
    fn new(target: Target, name: &str) -> Self {
        let mut dialog = Self {
            target,
            field: FramedField::new().with_undo(),
            input: FieldInput::new().menu_look(page::menu_look()).timer_name(FIELD_TIMER),
            focus: Control::Name,
            armed: Armed::new(),
            hover: None,
            note: String::new(),
            initial: String::new(),
            displayed_initial: String::new(),
            edited: false,
            path_area: Rect::default(),
            path_scroll: crate::help::Scroll::default(),
            path_bar: mdshared_ui::scroll::BarPointer::default(),
            entry: Rect::default(),
            rename: Rect::default(),
            cancel: Rect::default(),
        };
        dialog.field.set_escape_clears(false);
        dialog.edit(name, String::new());
        dialog
    }

    fn edit(&mut self, name: &str, note: String) {
        self.note = note;
        self.focus = Control::Name;
        self.edited = false;
        self.initial = name.into();
        let field = self.field.field_mut();
        field.set_text(name);
        self.displayed_initial = field.text().into();
        field.select_all();
        if let Some(ext) = extension(&self.displayed_initial).filter(|_| !self.target.is_dir) {
            let stem = self.displayed_initial.len() - ext.len() - 1;
            while field.caret().0 > stem {
                field.key(EditKey::Left, false, true);
            }
        }
    }

    fn typed(&self) -> &str {
        if !self.edited && self.field.text() == self.displayed_initial { &self.initial } else { self.field.text() }
    }

    pub(super) fn release_presses(&mut self) {
        self.armed.cancel();
        self.field.cancel_press();
        self.input.cancel();
        self.path_bar.cancel();
        self.hover = None;
    }

    pub(super) fn ime_rect(&self) -> Option<Rect> {
        self.name_focused().then(|| self.field.text_rect(self.entry))
    }

    fn name_focused(&self) -> bool {
        self.focus == Control::Name && !self.input.menu_open()
    }

    pub(super) fn blink_caret(&mut self, anim: &mut mdshared_ui::anim::Animator, blink: Option<std::time::Duration>, active: bool) -> bool {
        let focused = active && self.name_focused();
        self.field.field_mut().blink_caret(anim, FIELD_TIMER, blink, focused)
    }

    pub(super) fn timer(&mut self, cx: &mut Cx<'_, Msg>) {
        self.field.on_timer(cx, &mut self.input, self.entry, FIELD_TIMER);
    }

    pub(super) fn paint(&mut self, p: &mut Painter, window: Rect, pal: &Palette, hc: bool, view: &page::View) {
        let width = 560.0_f32.min(window.w - 48.0).max(1.0);
        let inner = (width - 44.0).max(1.0);
        let path = self.target.row.named_path().display().to_string();
        let note_h = if self.note.is_empty() { 0.0 } else {
            p.paragraph_height_wrapped(Face::Ui, 13.0, inner, &self.note, Wrap::Anywhere) + 10.0
        };
        let fixed = 18.0 + 24.0 + 14.0 + 20.0 + note_h + 10.0 + field::HEIGHT + 14.0 + button::HEIGHT + 18.0;
        let path_width = (inner - 16.0).max(1.0);
        let path_height = p.paragraph_height_wrapped(Face::Ui, 13.0, path_width, &path, Wrap::Anywhere);
        let path_h = path_height.min((window.h - fixed - 48.0).max(18.0));
        self.path_scroll.layout(path_height, path_h);
        let height = fixed + path_h;
        let card = Rect::new(window.cx() - width / 2.0, window.cy() - height / 2.0, width, height);
        crate::theme_style::input_layer(window);
        p.fill_a_over_chrome(window, if pal.dark { rgb(0x000000) } else { rgb(0x18263C) }, 0.48);
        p.shadow(card, 10.0, pal.dark);
        p.frame(card, 10.0, pal.popup, if hc { pal.line } else { pal.accent });
        let x = card.x + 22.0;
        let mut y = card.y + 18.0;
        p.paragraph_wrapped(Face::Semibold, 17.0, x, y, inner, "Rename", pal.text, Wrap::Words);
        y += 38.0;
        if !self.note.is_empty() {
            p.paragraph_wrapped(Face::Ui, 13.0, x, y, inner, &self.note, pal.danger, Wrap::Anywhere);
            y += note_h;
        }
        p.paragraph_wrapped(Face::Ui, 13.0, x, y, inner, "New name for", pal.text, Wrap::Words);
        y += 20.0;
        self.path_area = Rect::new(x, y, inner, path_h);
        let clip = p.clip(self.path_area);
        p.paragraph_wrapped(Face::Ui, 13.0, x, y - self.path_scroll.top(), path_width, &path, pal.text, Wrap::Anywhere);
        p.restore(clip);
        if let Some((track, thumb)) = self.path_thumb() {
            mdshared_ui::scroll::draw_scrollbar(p, pal, track, thumb, self.path_bar.active().0);
        }
        self.entry = Rect::new(x, self.path_area.bottom() + 10.0, inner, field::HEIGHT);
        let focused = view.active && self.name_focused();
        field::draw(p, pal, self.entry, &mut self.field, field::Look {
            focused,
            high_contrast: hc, ..field::Look::default()
        }, view.caret_on);
        let y = self.entry.bottom() + 14.0;
        self.cancel = Rect::new(card.right() - 102.0, y, 80.0, button::HEIGHT);
        self.rename = Rect::new(self.cancel.x - 96.0, y, 88.0, button::HEIGHT);
        for (control, rect, label, kind) in [
            (Control::Rename, self.rename, "Rename", button::Kind::Primary),
            (Control::Cancel, self.cancel, "Cancel", button::Kind::Secondary),
        ] {
            button::draw_named(p, pal, rect, label, kind, button::Look {
                hovered: self.hover == Some(control),
                pressed: self.hover == Some(control) && self.armed.is(&control),
                focused: view.active && self.focus == control,
                high_contrast: hc, ..button::Look::default()
            }, mdshared_ui::anim::Id::new(("Rename dialog button", control as u8)));
        }
        crate::theme_style::field_menus(p, pal, &mut self.input, window, mdshared_ui::anim::Id::new("Rename edit menu"));
    }

    fn path_thumb(&self) -> Option<(Rect, Rect)> {
        mdshared_ui::scroll::scrollbar(self.path_area, self.path_scroll.height(), self.path_scroll.visible(), self.path_scroll.top())
    }

    fn scroll_path(&mut self, event: &Event, pointer: (f32, f32), now: std::time::Instant) -> bool {
        let Some(thumb) = self.path_thumb() else { return false; };
        let mut view = mdshared_ui::viewport::Viewport::new(
            (0.0, self.path_scroll.height().into()), (0.0, self.path_scroll.visible().into()));
        view.offset.1 = self.path_scroll.top().into();
        let out = crate::listing::bar_pointer_event(&mut self.path_bar, &mut view, (Some(thumb), None), event, now);
        if out.taken() {
            self.path_scroll.set_top(view.offset.1 as f32);
            return true;
        }
        matches!(event, Event::Wheel { .. }) && self.path_area.contains(pointer.0, pointer.1)
            && self.path_scroll.event(event)
    }

    fn button_at(&self, x: f32, y: f32) -> Option<Control> {
        [(Control::Rename, self.rename), (Control::Cancel, self.cancel)].into_iter()
            .find_map(|(button, rect)| rect.contains(x, y).then_some(button))
    }

    fn controls(&mut self, event: &Event) -> Option<Control> {
        match event {
            Event::PointerMove { x, y } => self.hover = self.button_at(*x, *y),
            Event::PointerLeave => self.hover = None,
            Event::Press { x, y, button: Button::Left, clicks } => {
                self.armed.cancel();
                if let Some(button) = self.button_at(*x, *y).filter(|_| *clicks == 1).and_then(|button| self.answer(button)) {
                    self.focus = button;
                    self.armed.press(button);
                }
            }
            Event::Release { x, y, button: Button::Left } => {
                let button = self.armed.release(self.button_at(*x, *y).as_ref());
                return button.and_then(|button| self.answer(button));
            }
            Event::Key(k) if !k.repeat => match k.name {
                Some(KeyName::Tab) => self.focus = self.focus.next(k.mods.shift),
                Some(KeyName::Left | KeyName::Right | KeyName::Up | KeyName::Down) if self.focus != Control::Name => {
                    self.focus = if self.focus == Control::Rename { Control::Cancel } else { Control::Rename };
                }
                Some(KeyName::Enter) => {
                    return self.answer(if self.focus == Control::Cancel { Control::Cancel } else { Control::Rename });
                }
                Some(KeyName::Space) if self.focus != Control::Name => return self.answer(self.focus),
                Some(KeyName::Escape) => return Some(Control::Cancel),
                _ => {}
            },
            _ => {}
        }
        None
    }

    fn answer(&self, button: Control) -> Option<Control> {
        (button != Control::Rename || self.field.field().preedit().is_none()).then_some(button)
    }
}

impl Next {
    pub(super) fn rename_event(&mut self, cx: &mut Cx<'_, Msg>, event: &Event) -> bool {
        let Some(dialog) = &mut self.page.rename else { return false };
        match event {
            Event::CloseRequested => {
                self.page.rename = None;
                self.close_window(cx);
                return true;
            }
            Event::Theme { .. } | Event::Contrast(_) | Event::Resize { .. } | Event::Wake(_) => return false,
            _ => {}
        }
        let out = dialog.field.on_event(cx, &mut dialog.input, dialog.entry, dialog.focus == Control::Name, event);
        if out == FieldOutcome::Focus {
            dialog.focus = Control::Name;
        }
        if out == FieldOutcome::Edited {
            dialog.edited = true;
        }
        if out == FieldOutcome::Unused && !dialog.scroll_path(event, self.pointer, cx.now()) {
            match dialog.controls(event) {
                Some(Control::Rename) => {
                    let dialog = self.page.rename.take().unwrap();
                    self.rename_confirm(dialog, |n, scan, targets, areas, uncertain| {
                        n.reread_after_rename(cx, scan, targets, areas, uncertain);
                    });
                }
                Some(Control::Cancel) => self.page.rename = None,
                _ => {}
            }
        }
        self.page.touch();
        cx.request_redraw_all();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{deleting::Modal, find::{self, Place}, tests::{answer, dispatching}, KeyAct, Msg, Poster, SearchJob};
    use mdshared_ui::keys::Mods;
    use std::{fs, sync::mpsc, time::{Duration, Instant}};

    fn temp() -> local::OwnedDir {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        fs::create_dir_all(&parent).unwrap();
        local::OwnedDir::create_in(&sprawl_core::canonical_root(&parent), "sprawl-search-rename").unwrap()
    }

    fn in_search(mut place: Place, tree: Option<Arc<sprawl_core::Tree>>, query: &str) -> (Next, mpsc::Receiver<SearchJob>) {
        let (mut next, jobs) = dispatching();
        next.saves = true;
        place.volume = drives::scan_stamp(&place.root);
        assert!(place.volume.as_ref().is_some_and(drives::VolumeStamp::confirmed));
        next.page.scan_volumes.single = tree.as_ref().and(place.volume.clone());
        next.page.tree = tree;
        next.page.places.push(Arc::new(place));
        next.page.tab = page::SEARCH_TAB;
        next.set_launch_query(Some(query));
        next.search();
        assert!(answer(&mut next, &jobs));
        next.page.cursor = Some(0);
        next.page.focus = page::Focus::Rows;
        (next, jobs)
    }

    fn scan_at(dir: &Path) -> Arc<sprawl_core::Tree> {
        Arc::new(sprawl_core::walk::inventory(dir, &sprawl_core::Progress::new()).unwrap())
    }

    fn start(next: &mut Next) {
        let lay = next.page.lay(1100.0, 750.0);
        assert_eq!(next.search_key(KeyName::F(2), Mods::default(), false, &lay), KeyAct::Rename);
        next.rename_command();
    }

    fn notice(next: &Next, expected: &str) {
        match next.page.deleting.modals.front() {
            Some(Modal::Notice { title, text, .. }) => {
                assert_eq!(title, "Not renamed");
                assert!(text.contains(expected), "{text:?} did not contain {expected:?}");
            }
            _ => panic!("expected refusal containing {expected}"),
        }
    }

    fn confirm(next: &mut Next, typed: &str, reread: impl FnOnce(&mut Next, u64, Vec<RowPath>, &[PathBuf], bool)) {
        let Some(mut dialog) = next.page.rename.take() else {
            if let Some(Modal::Notice { text, .. }) = next.page.deleting.modals.front() {
                panic!("rename was refused: {text}");
            }
            panic!("rename did not open");
        };
        dialog.field.field_mut().set_text(typed);
        next.rename_confirm(dialog, reread);
    }

    fn no_reread(_: &mut Next, _: u64, _: Vec<RowPath>, _: &[PathBuf], _: bool) {
        panic!("a refusal must not schedule a reread");
    }

    #[test]
    fn rename_confirmation_paints_instantly() {
        let dir = temp();
        fs::write(dir.path().join("report.txt"), "report").unwrap();
        let (mut next, _) = in_search(find::scan(dir.path(), &[]).unwrap(), None, "ext:txt");
        start(&mut next);
        let mut dialog = next.page.rename.take().expect("Rename dialog");
        crate::theme_style::tests::assert_instant_card("search-rename-first", (900, 560), |p, window| {
            let view = page::View { w: window.w, h: window.h, active: true, maximized: false, caret_on: false, bar_active: false };
            dialog.paint(p, window, &next.page.pal, false, &view);
            assert!(dialog.rename.w > 0.0 && window.contains(dialog.rename.cx(), dialog.rename.cy()));
            (dialog.entry, dialog.rename, dialog.cancel)
        });
    }

    #[test]
    fn extension_trimming_and_windows_names_match_the_dialog() {
        for (old, dir, typed, name) in [
            ("report.TXT", false, "  final  ", "final.TXT"),
            ("archive.tar.gz", false, "backup", "backup.gz"),
            ("report.txt", false, "final.md", "final.md"),
            (".gitignore", false, "ignore", "ignore"),
            ("Report v1.2 final", false, "notes", "notes"),
            ("name.verylongextension", false, "other", "other"),
            ("v1.2", true, "v2", "v2"),
            (" notes.txt", false, "notes", "notes.txt"),
        ] {
            assert_eq!(new_name(old, dir, typed), Ok(name.into()));
        }
        for bad in ["", "   ", ".", "..", "a/b", "a\\b", "a:b", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b", "name.", "CON", "con.txt", "Nul", "LPT3.log", "CONIN$", "COM¹", "LPT³.txt", "a\u{1}b"] {
            assert!(new_name("old.txt", false, bad).is_err(), "{bad:?}");
        }
        assert!(invalid_name("trailing ").is_some());
        assert!(invalid_name(&"😀".repeat(128)).is_some());
        assert!(invalid_name(&"😀".repeat(127)).is_none());
        assert!(invalid_name(&"x".repeat(255)).is_none());
        assert!(invalid_name(&"x".repeat(256)).is_some());
        assert_eq!(new_name("a.txt", false, "a"), Err("That is already its name.".into()));
        assert_eq!(new_name(" notes.txt", false, " notes.txt"), Err("That is already its name.".into()));
        assert_eq!(new_name("a.txt", false, "A.TXT"), Ok("A.TXT".into()));
    }

    #[test]
    fn f2_acts_on_one_row_and_selects_the_stem() {
        let dir = temp();
        for name in ["résumé.txt", "report.txt"] {
            fs::write(dir.path().join(name), name).unwrap();
        }
        let (mut next, _) = in_search(find::scan(dir.path(), &[]).unwrap(), None, "ext:txt");
        let lay = next.page.lay(1100.0, 750.0);
        assert_eq!(next.search_key(KeyName::F(2), Mods::default(), true, &lay), KeyAct::Done);
        assert_eq!(next.search_key(KeyName::F(2), Mods { shift: true, ..Mods::default() }, false, &lay), KeyAct::Unused);
        next.page.focus = page::Focus::Field;
        assert_eq!(next.search_key(KeyName::F(2), Mods::default(), false, &lay), KeyAct::Unused);
        next.page.focus = page::Focus::Rows;
        next.page.cursor = None;
        start(&mut next);
        assert_eq!(next.page.said.as_deref(), Some("Pick the result to rename first."));
        next.page.toggle_all();
        start(&mut next);
        assert!(next.page.said.as_ref().unwrap().contains("one result at a time"));
        next.page.clear_picks();
        next.page.cursor = next.page.hits.rows.iter().position(|&row| next.page.paths_of(&[row], 1)[0].ends_with("résumé.txt"));
        next.page.armed.press(page::Hover::Row(0));
        next.page.last_press = Some((next.page.hits.rows[0], next.page.hits.gen));
        next.header_down = true;
        start(&mut next);
        assert!(!next.header_down && !next.page.armed.is_armed() && next.page.last_press.is_none());
        let mut dialog = next.page.rename.take().expect("Rename dialog");
        assert_eq!(dialog.field.text(), "résumé.txt");
        assert_eq!(dialog.field.field().selected_text(), "résumé");
        assert!(matches!(dialog.controls(&Event::Key(mdshared_ui::host::KeyPress {
            name: Some(KeyName::Escape), mods: Mods::default(), text: None, repeat: false
        })), Some(Control::Cancel)));
        assert!(dir.path().join("résumé.txt").exists());
    }

    #[test]
    fn rename_retries_validation_and_collision_then_updates_the_scan_and_search() {
        let dir = temp();
        let old = dir.path().join("old.txt");
        let new = dir.path().join("New.txt");
        let stale = dir.path().join("new.txt");
        let taken = dir.path().join("taken.txt");
        fs::write(&old, b"old").unwrap();
        fs::write(&taken, b"taken").unwrap();
        fs::write(&stale, b"stale sibling").unwrap();
        let tree = scan_at(dir.path());
        fs::remove_file(&stale).unwrap();
        let (mut next, jobs) = in_search(find::of_scan(tree.clone()), Some(tree), "ext:txt");
        next.page.cursor = next.page.hits.rows.iter().position(|&row| next.page.paths_of(&[row], 1) == [old.clone()]);
        let (post, messages) = mpsc::channel();
        next.post = Some(Poster::Test(post));
        start(&mut next);
        confirm(&mut next, "CON", no_reread);
        assert!(next.page.rename.as_ref().unwrap().note.contains("device"));
        confirm(&mut next, "TAKEN", no_reread);
        assert!(next.page.rename.as_ref().unwrap().note.contains("already in that folder"));
        assert_eq!(next.page.rename.as_ref().unwrap().field.text(), "TAKEN.txt");
        assert_eq!(fs::read(&old).unwrap(), b"old");
        assert_eq!(fs::read(&taken).unwrap(), b"taken");
        confirm(&mut next, "New", |next, scan, targets, areas, uncertain| {
            assert_eq!(scan, next.page.scan_id);
            assert_eq!(targets[0].named_path(), new);
            assert_eq!(areas, [old.clone(), new.clone()]);
            assert!(!uncertain);
            next.record_completed_rename(Instant::now(), scan, targets, areas, uncertain);
        });
        assert!(!old.exists());
        assert_eq!(fs::read(&new).unwrap(), b"old");
        assert!(!next.page.actionable());
        assert!(next.page.rereads.busy());
        assert!(next.page.said.as_ref().unwrap().starts_with("Renamed old.txt to New.txt"));
        let Msg::ScanPlace(seq, place) = messages.recv_timeout(Duration::from_secs(10)).unwrap() else { panic!("expected Search index") };
        next.take_scan_place(false, seq, place);
        assert!(answer(&mut next, &jobs));
        assert_eq!(next.page.hits.rows.len(), 2, "the differently cased stale destination sibling was removed");
        assert_eq!(next.page.paths_of(&next.page.hits.rows, 2), [taken, new]);
    }

    #[test]
    fn live_other_drive_folder_and_descendants_leave_results_until_a_fresh_read() {
        let dir = temp();
        let old = dir.path().join("old-folder");
        let new = dir.path().join("new-folder");
        let child = Path::new("nested").join("old-child.txt");
        fs::create_dir_all(old.join("nested")).unwrap();
        fs::write(old.join(&child), b"child").unwrap();
        fs::write(dir.path().join("old-unrelated.txt"), b"stay").unwrap();
        let scanned = find::scan(dir.path(), &[]).unwrap();
        let late_startup = scanned.clone();
        let mut place = scanned.clone();
        place.slot = Some(0);
        let stamp = drives::scan_stamp(dir.path()).unwrap();
        let drive = stamp.root.clone();
        let source = sprawl_shell::search_places::Place {
            volume: Some(stamp.clone()), ix: scanned.ix, as_of: None,
            read_at: scanned.read_at.unwrap(), errors: 0,
            drive: drives::drive_root(dir.path()),
        };
        let (mut next, jobs) = in_search(place, None, "old");
        next.page.rereads.startup_reads_started();
        next.page.more.initialize_scope(|| (std::collections::BTreeSet::from([drive.clone()]), Default::default()));
        next.page.header.drives = vec![drives::Drive { root: drive.clone(), label: "Fixture".into(), kind: 3 }];
        next.local_inventory.insert(drive.clone(), stamp.identity.clone());
        next.drive_fixtures.insert(drive.clone(), dir.path().into());
        let (late, pending) = mpsc::channel();
        next.page.more.queue_read_for_test(drive.clone(), Some(drive.clone()), None, pending);
        next.page.more.push_place_for_test(Arc::new(source));
        next.page.cursor = next.page.hits.rows.iter().position(|&row| next.page.paths_of(&[row], 1) == [old.clone()]);
        start(&mut next);
        confirm(&mut next, "new-folder", |next, scan, targets, areas, uncertain| {
            assert!(targets.is_empty());
            assert_eq!(areas, [old.clone(), new.clone()]);
            assert!(!uncertain);
            next.record_completed_rename(Instant::now(), scan, targets, areas, uncertain);
        });
        assert!(!next.page.more.is_reading());
        assert!(late.send(Err("obsolete pre-rename read".into())).is_err());
        assert!(!old.exists());
        assert_eq!(fs::read(new.join(&child)).unwrap(), b"child");
        let view = page::View { w: 1360.0, h: 860.0, active: true, maximized: false, caret_on: false, bar_active: false };
        assert!(next.dispatch_search_message(&view, Msg::Place("late startup".into(), Ok(late_startup)), |_| {}).is_none());
        assert!(next.page.places.iter().all(|place| place.slot.is_some()), "the older startup read cannot reintroduce the old path");
        assert!(next.dispatch_search_message(&view, Msg::StartupPlacesFinished, |_| {}).is_none());
        assert!(answer(&mut next, &jobs));
        assert_eq!(next.page.paths_of(&next.page.hits.rows, 10), [dir.path().join("old-unrelated.txt")]);
        let selection = next.page.search_selection(next.page.hits.rows.clone());
        assert!(next.page.search_mutation_refusal(&selection).unwrap().contains("Refresh"));
        assert!(next.page.said.as_ref().unwrap().contains("Refresh under the results"));
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bitmap = mdshared_text::Bitmap::new(view.w as u32, view.h as u32);
        next.page.paint(&mut Painter::new(&mut bitmap, &mut gfx, 1.0), &view, None);
        let refresh = next.page.ui.strip_buttons.iter().position(|(_, root)| *root == drive).expect("painted Refresh");
        let lay = next.page.lay(view.w, view.h);
        next.fire_search(Instant::now(), page::Hover::StripButton(refresh), &lay);
        assert!(next.page.more.is_reading(), "Refresh starts a fresh drive read immediately");
        let deadline = Instant::now() + Duration::from_secs(10);
        while next.page.more.is_reading() {
            assert!(Instant::now() < deadline, "drive read timed out");
            next.poll_search_reads();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(answer(&mut next, &jobs));
        assert!(next.page.paths_of(&next.page.hits.rows, 10).contains(&new.join(&child)));
        assert!(!next.page.paths_of(&next.page.hits.rows, 10).contains(&old));
        assert_eq!(next.page.search_mutation_refusal(&next.page.search_selection(next.page.hits.rows.clone())), None);
    }

    #[test]
    fn on_scan_roots_csv_saved_scans_and_overlapping_other_places_refuse() {
        let dir = temp();
        let old = dir.path().join("old.txt");
        fs::write(&old, b"old").unwrap();
        let mut tree = (*scan_at(dir.path())).clone();
        tree.method = ScanMethod::Csv;
        let tree = Arc::new(tree);
        let (mut next, _) = in_search(find::of_scan(tree.clone()), Some(tree.clone()), "old");
        start(&mut next);
        notice(&next, "loaded from a CSV file");
        assert!(old.exists());

        let mut place = find::scan(dir.path(), &[]).unwrap();
        place.saved = Some(SystemTime::now());
        let (mut next, _) = in_search(place, None, "old");
        start(&mut next);
        notice(&next, "comes from a saved scan");
        assert!(old.exists());

        let (mut next, _) = in_search(find::scan(dir.path(), &[]).unwrap(), Some(tree), "old");
        start(&mut next);
        notice(&next, "holds, the scan on screen");
        assert!(old.exists());

        let child = dir.path().join("root-folder");
        fs::create_dir(&child).unwrap();
        let sibling = dir.path().join("sibling");
        fs::create_dir(&sibling).unwrap();
        let combined = Arc::new(sprawl_core::scan_many(&[child, sibling], &sprawl_core::Progress::new()).unwrap());
        let (mut next, _) = in_search(find::of_scan(combined.clone()), Some(combined), "root-folder");
        start(&mut next);
        notice(&next, "scanned folders itself");
    }

    #[test]
    fn confirmation_refuses_a_new_selection_answer_places_or_scan_generation() {
        let dir = temp();
        let old = dir.path().join("old.txt");
        fs::write(&old, b"old").unwrap();
        fs::write(dir.path().join("another.txt"), b"another").unwrap();
        for change in [0, 1, 2, 3] {
            let (mut next, _) = in_search(find::scan(dir.path(), &[]).unwrap(), None, "ext:txt");
            start(&mut next);
            match change {
                0 => next.page.cursor = Some(1),
                1 => next.page.hits.gen += 1,
                2 => next.page.place_gen += 1,
                _ => next.page.scan_id += 1,
            }
            confirm(&mut next, "new", no_reread);
            notice(&next, CHANGED);
            assert!(old.exists());
            assert!(!dir.path().join("new.txt").exists());
        }
    }

    #[test]
    fn live_replacement_missing_and_changed_kind_are_rejected() {
        let dir = temp();
        let old = dir.path().join("old.txt");
        let parked = dir.path().join("parked");
        for (create, why) in [(0, GONE), (1, KIND_CHANGED), (2, REPLACED)] {
            fs::write(&old, b"old").unwrap();
            let (mut next, _) = in_search(find::scan(dir.path(), &[]).unwrap(), None, "old");
            start(&mut next);
            fs::rename(&old, &parked).unwrap();
            if create == 1 {
                fs::create_dir(&old).unwrap();
            } else if create == 2 {
                fs::write(&old, b"different identity").unwrap();
            }
            confirm(&mut next, "new", no_reread);
            notice(&next, why);
            assert!(!dir.path().join("new.txt").exists());
            if create == 1 {
                fs::remove_dir(&old).unwrap();
            } else if create == 2 {
                assert_eq!(fs::read(&old).unwrap(), b"different identity");
                fs::remove_file(&old).unwrap();
            }
            fs::remove_file(&parked).unwrap();
        }
    }

    #[test]
    fn recheck_and_no_replace_are_enforced_at_the_move() {
        let dir = temp();
        let old = dir.path().join("old.txt");
        fs::write(&old, b"old").unwrap();
        let source = Source { path: &old, is_dir: false, folder_read: None };
        let id = source.observe().unwrap();
        let wrong = (id.0, id.1 ^ 1);
        assert_eq!(source.rename(wrong, "new.txt", |_, _| panic!("a different source must not reach the move")).unwrap_err(), Bad::Stop(REPLACED.into()));
        let wrong_high_half = (id.0, id.1 ^ (1 << 64));
        assert_eq!(source.rename(wrong_high_half, "new.txt", |_, _| panic!("a matching low half must not reach the move")).unwrap_err(), Bad::Stop(REPLACED.into()));
        assert_eq!(source.rename(id, "new.txt", |_, _| Err(CHANGED.into())).unwrap_err(), Bad::Stop(CHANGED.into()));
        let raced = source.rename(id, "new.txt", |to, _| {
            fs::write(to, b"competing file").unwrap();
            Ok(None)
        });
        assert!(matches!(raced, Err(Bad::Name { .. })), "{raced:?}");
        assert_eq!(fs::read(dir.path().join("new.txt")).unwrap(), b"competing file");
        fs::remove_file(dir.path().join("new.txt")).unwrap();
        assert_eq!(fs::read(&old).unwrap(), b"old");
        let case = dir.path().join("Old.TXT");
        source.rename(id, "Old.TXT", |_, _| Ok(None)).unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().next().unwrap().unwrap().file_name(), "Old.TXT");
        assert_eq!(fs::read(case).unwrap(), b"old");
    }

    #[test]
    fn changed_other_drive_folders_and_protected_descendants_are_refused() {
        let dir = temp();
        let folder = dir.path().join("my-folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("disk.vhdx"), b"protected").unwrap();
        fs::write(folder.join("visible.txt"), b"visible").unwrap();
        let place = find::scan(dir.path(), &[]).unwrap();
        let (mut next, _) = in_search(place.clone(), None, "my-folder");
        start(&mut next);
        notice(&next, "disk.vhdx");

        let changed = Place { read_at: Some(SystemTime::UNIX_EPOCH), ..place };
        let (mut next, _) = in_search(changed, None, "my-folder");
        start(&mut next);
        notice(&next, FOLDER_CHANGED);
        assert!(folder.exists());

        let tree = scan_at(dir.path());
        let filtered = Arc::new(sprawl_core::filter_tree(&tree, "*.txt"));
        let (mut next, _) = in_search(find::of_scan(filtered.clone()), Some(tree), "my-folder");
        next.page.filtered = Some(("filter".into(), filtered));
        start(&mut next);
        notice(&next, "disk.vhdx");
    }

    #[test]
    fn protected_destination_and_keep_paths_are_refused() {
        let held = PathBuf::from(r"D:\Projects\build");
        let keeps = std::slice::from_ref(&held);
        assert!(kept_refusal(Path::new(r"d:\projects"), keeps).is_some());
        assert!(kept_refusal(&held, keeps).is_some());
        assert!(kept_refusal(Path::new(r"D:\Projects\build2"), keeps).is_none());
        assert!(kept_refusal(&held.join("my.txt"), keeps).is_none());
        assert!(path_refusal(Path::new(r"\\nas\share\file.txt"), &[]).unwrap().contains("local drive"));

        let dir = temp();
        let old = dir.path().join("old.txt");
        fs::write(&old, b"old").unwrap();
        let (mut next, _) = in_search(find::scan(dir.path(), &[]).unwrap(), None, "old");
        start(&mut next);
        confirm(&mut next, "disk.vhdx", no_reread);
        notice(&next, "protected");
        assert!(old.exists());
        assert!(!dir.path().join("disk.vhdx").exists());
    }

    #[test]
    fn a_long_path_stays_relative_to_its_held_parent() {
        let dir = temp();
        let mut folder = dir.path().to_path_buf();
        for i in 0..7 {
            folder.push(format!("{i}{}", "d".repeat(49)));
        }
        fs::create_dir_all(&folder).unwrap();
        let old = folder.join("old.txt");
        fs::write(&old, b"long path").unwrap();
        let source = Source { path: &old, is_dir: false, folder_read: None };
        source.rename(source.observe().unwrap(), "new.txt", |_, _| Ok(None)).unwrap();
        assert!(!old.exists());
        assert_eq!(fs::read(folder.join("new.txt")).unwrap(), b"long path");
    }

    #[test]
    fn f2_refuses_disk_replacement_before_it_opens_for_either_origin() {
        for on_scan in [true, false] {
            let dir = temp();
            let old = dir.path().join("old.txt");
            fs::write(&old, b"scanned").unwrap();
            let tree = scan_at(dir.path());
            let place = if on_scan { find::of_scan(tree.clone()) } else { find::scan(dir.path(), &[]).unwrap() };
            let (mut next, _) = in_search(place, on_scan.then_some(tree), "old");
            fs::rename(&old, dir.path().join("parked")).unwrap();
            fs::write(&old, b"replacement").unwrap();
            start(&mut next);
            notice(&next, REPLACED_SINCE_SCAN);
            assert!(next.page.rename.is_none());
            assert_eq!(fs::read(&old).unwrap(), b"replacement");
        }
    }

    #[test]
    fn a_branch_with_a_wrong_or_unknown_volume_and_unrecorded_items_refuse_at_f2() {
        let dir = temp();
        let old = dir.path().join("old.txt");
        fs::write(&old, b"scanned").unwrap();
        let tree = scan_at(dir.path());
        let node = sprawl_advisor::find_path(&tree, &old).unwrap();
        let volume = tree.volume_of(&old).unwrap();
        for (branch_volume, file_id, refusal) in [
            (volume ^ 1, tree.nodes[node].id, REPLACED_SINCE_SCAN),
            (0, tree.nodes[node].id, NOT_RECORDED),
            (volume, 0, NOT_RECORDED),
        ] {
            let mut patched = (*tree).clone();
            patched.volumes.push((old.clone(), branch_volume));
            patched.nodes[node].id = file_id;
            let patched = Arc::new(patched);
            let (mut next, _) = in_search(find::of_scan(patched.clone()), Some(patched), "old");
            start(&mut next);
            notice(&next, refusal);
        }
        let mut place = find::scan(dir.path(), &[]).unwrap();
        place.ix = Arc::new(CompactIndex::build(&tree));
        let (mut next, _) = in_search(place, None, "old");
        start(&mut next);
        notice(&next, NOT_RECORDED);
        assert_eq!(fs::read(&old).unwrap(), b"scanned");
    }

    #[test]
    fn a_protected_child_added_after_f2_or_created_by_the_new_prefix_blocks_the_move() {
        for new_protection in [false, true] {
            let dir = temp();
            let old = dir.path().join("old-folder");
            let child = old.join(if new_protection { "Profiles" } else { "nested" });
            fs::create_dir_all(&child).unwrap();
            let tree = scan_at(dir.path());
            let (mut next, _) = in_search(find::of_scan(tree.clone()), Some(tree), "old-folder");
            start(&mut next);
            let (name, reason) = if new_protection {
                ("Thunderbird", "Profiles")
            } else {
                fs::write(child.join("disk.vhdx"), b"new protected file").unwrap();
                ("new-folder", "disk.vhdx")
            };
            confirm(&mut next, name, no_reread);
            notice(&next, reason);
            assert!(child.exists());
            assert!(!dir.path().join(name).exists());
        }
    }

    #[test]
    fn a_rename_invalidates_displayed_hits_while_the_filter_rebuilds() {
        let dir = temp();
        fs::write(dir.path().join("old.txt"), b"old").unwrap();
        let tree = scan_at(dir.path());
        let filtered = Arc::new(sprawl_core::filter_tree(&tree, "*.txt"));
        let (mut next, _) = in_search(find::of_scan(filtered.clone()), Some(tree), "ext:txt");
        next.page.filter.field_mut().set_text("*.txt");
        next.page.filtered = Some(("*.txt".into(), filtered));
        let old = next.page.search_selection(next.page.target_rows());
        start(&mut next);
        confirm(&mut next, "new", |_, _, _, _, _| {});
        assert_eq!(next.page.filtering.as_deref(), Some("*.txt"));
        assert!(!next.page.live());
        assert!(next.page.search_mutation_refusal(&old).is_some());
        assert!(next.page.target_rows().is_empty());
        assert!(dir.path().join("new.txt").exists());
    }

    #[test]
    fn the_ordinal_and_exact_spelling_omit_only_the_renamed_case_variant() {
        let dir = temp();
        let mut tree = crate::listing::tests::tree_of(&[("A.txt", 0, 1, false), ("a.txt", 0, 2, false), ("deleted.txt", 0, 3, false)]);
        tree.root_path = dir.path().into();
        let first = Arc::new(CompactIndex::build(&tree));
        let second = Arc::new(CompactIndex::build(&tree));
        assert_eq!(first.name(1), "A.txt");
        assert_eq!(first.name(2), "a.txt");
        let mut place = find::scan(dir.path(), &[]).unwrap();
        place.ix = first.clone();
        let (mut next, jobs) = in_search(place, None, "ext:txt");
        let other = Place { ix: second, ..(*next.page.places[0]).clone() };
        next.page.places.push(Arc::new(other));
        let target = Target {
            selection: next.page.search_selection(Vec::new()), row: RowPath::new(dir.path().join("a.txt"), None),
            is_dir: false, identity: (0, 0), index: first, item: 2, refresh_drive: false,
        };
        next.omit_renamed_results(&target);
        for place in &next.page.places {
            assert_eq!(place.gone.len(), 1);
            assert_eq!(place.gone[0], 2..3);
        }
        let gone = find::gone_ranges(&next.page.places, &[dir.path().join("deleted.txt")]);
        next.forget_gone_search_results(&gone);
        assert!(answer(&mut next, &jobs));
        assert_eq!(next.page.paths_of(&next.page.hits.rows, 10), [dir.path().join("A.txt")]);
        assert_eq!(next.page.hits.rows.len(), 1, "both mutation results are omitted");
    }

    #[test]
    fn pressing_enter_on_an_untouched_sanitized_name_cannot_rename_it() {
        for name in ["old\u{2028}x.txt", "old\u{7f}x.txt"] {
            let dir = temp();
            let old = dir.path().join(name);
            fs::write(&old, b"old").unwrap();
            let (mut next, _) = in_search(find::scan(dir.path(), &[]).unwrap(), None, "ext:txt");
            start(&mut next);
            let dialog = next.page.rename.take().expect("rename opens");
            assert_ne!(dialog.field.text(), name, "this character is sanitized in the field");
            assert_eq!(dialog.typed(), name);
            next.rename_confirm(dialog, no_reread);
            assert_eq!(next.page.rename.as_ref().unwrap().note, "That is already its name.");
            assert!(old.exists());
        }
    }

    fn key(name: KeyName) -> Event {
        Event::Key(mdshared_ui::host::KeyPress { name: Some(name), mods: Mods::default(), text: None, repeat: false })
    }

    #[test]
    fn focus_navigation_keeps_the_legacy_arrow_and_enter_behaviour() {
        let dir = temp();
        fs::write(dir.path().join("old.txt"), b"old").unwrap();
        let (mut next, _) = in_search(find::scan(dir.path(), &[]).unwrap(), None, "old");
        start(&mut next);
        let dialog = next.page.rename.as_mut().unwrap();
        assert!(dialog.controls(&key(KeyName::Right)).is_none());
        assert!(dialog.focus == Control::Name);
        dialog.controls(&key(KeyName::Tab));
        assert!(dialog.focus == Control::Rename);
        dialog.controls(&key(KeyName::Right));
        assert!(dialog.controls(&key(KeyName::Enter)) == Some(Control::Cancel));
        dialog.controls(&key(KeyName::Up));
        assert!(dialog.controls(&key(KeyName::Enter)) == Some(Control::Rename));
    }

    #[test]
    fn the_modal_field_owns_the_caret_and_composition_blocks_all_rename_inputs() {
        let dir = temp();
        fs::write(dir.path().join("old.txt"), b"old").unwrap();
        let (mut next, _) = in_search(find::scan(dir.path(), &[]).unwrap(), None, "old");
        start(&mut next);
        let mut anim = mdshared_ui::anim::Animator::new();
        next.page.rename.as_mut().unwrap().field.field_mut().key(EditKey::Right, false, false);
        assert!(next.frame_caret(&mut anim, true).1, "the main frame blinks the modal field's caret");
        assert!(!next.frame_caret(&mut anim, false).1);
        let dialog = next.page.rename.as_mut().unwrap();
        dialog.field.field_mut().set_preedit(mdshared_ui::textfield::Preedit::new("かな".into(), None));
        assert!(dialog.controls(&key(KeyName::Enter)).is_none());
        dialog.controls(&key(KeyName::Tab));
        assert!(dialog.controls(&key(KeyName::Space)).is_none());
        dialog.rename = Rect::new(10.0, 10.0, 80.0, 30.0);
        let down = Event::Press { x: 15.0, y: 15.0, button: Button::Left, clicks: 1 };
        let up = Event::Release { x: 15.0, y: 15.0, button: Button::Left };
        assert!(dialog.controls(&down).is_none());
        assert!(dialog.controls(&up).is_none());
        dialog.field.field_mut().set_preedit(None);
        assert!(dialog.controls(&key(KeyName::Space)) == Some(Control::Rename));
    }

    #[test]
    fn a_startup_folder_prompts_for_a_scan_and_the_path_can_scroll() {
        let dir = temp();
        fs::write(dir.path().join("old.txt"), b"old").unwrap();
        let (mut next, _) = in_search(find::scan(dir.path(), &[]).unwrap(), None, "old");
        start(&mut next);
        confirm(&mut next, "new", |_, _, _, _, _| {});
        assert!(next.page.said.as_ref().unwrap().contains("Scan its folder"));
        assert!(!next.page.said.as_ref().unwrap().contains("Refresh"));

        let tree = scan_at(dir.path());
        let (mut next, _) = in_search(find::of_scan(tree.clone()), Some(tree), "new");
        start(&mut next);
        let dialog = next.page.rename.as_mut().unwrap();
        let path = dir.path().join("long-folder\\".repeat(160)).join("leaf.txt");
        dialog.target.row = RowPath::new(path, None);
        let view = page::View { w: 460.0, h: 310.0, active: true, maximized: false, caret_on: true, bar_active: false };
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bitmap = mdshared_text::Bitmap::new(view.w as u32, view.h as u32);
        let mut painter = Painter::new(&mut bitmap, &mut gfx, 1.0);
        dialog.paint(&mut painter, Rect::new(0.0, 0.0, view.w, view.h), &mdshared_ui::theme::DARK, false, &view);
        assert!(dialog.path_thumb().is_some());
        let wheel = Event::Wheel { dx: 0.0, dy: -100.0, precise: false };
        assert!(dialog.scroll_path(&wheel, (dialog.path_area.cx(), dialog.path_area.cy()), Instant::now()));
        assert!(dialog.path_scroll.top() > 0.0);
    }

    #[test]
    fn inventory_points_to_the_release_shortcut_dialog_and_current_refresh() {
        let docs = include_str!("../../../docs/plans/port-parity-inventory.md");
        let row = docs.lines().find(|line| line.contains("**F2 rename in Search**")).unwrap();
        for reference in ["crates/sprawl/src/tables.rs", "table_key", "crates/sprawl/src/ask.rs", "dialog_key", "Next::reread_after_rename"] {
            assert!(row.contains(reference), "{reference}");
        }
        assert!(!row.contains("tables.rs:1252"));
    }
}
