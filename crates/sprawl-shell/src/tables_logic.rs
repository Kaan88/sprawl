//! Column data, ordering and prepared table data.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc};

use sprawl_core::{Tree, ROOT};

use crate::format::file_type;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Name,
    Size,
    Alloc,
    Items,
    Files,
    Modified,
    Folder,
    Type,
    None,
}

#[derive(Clone)]
pub struct Col {
    pub title: &'static str,
    /// Pixels, or a negative number for a share (`-2.0` is `2*`).
    pub width: f64,
    pub right: bool,
    key: Key,
}

const fn col(title: &'static str, width: f64, right: bool, key: Key) -> Col {
    Col { title, width, right, key }
}

pub const TREE: &[Col] = &[
    col("Folder", -1.0, false, Key::Name),
    col("% of Parent", 118.0, true, Key::Size),
    col("Size", 92.0, true, Key::Size),
    col("Allocated", 92.0, true, Key::Alloc),
    col("Items", 84.0, true, Key::Items),
    col("Files", 84.0, true, Key::Files),
    col("Owner", 150.0, false, Key::None),
];
pub const TREE_NARROW: &[Col] = &[
    col("Folder", -1.0, false, Key::Name),
    col("% of Parent", 100.0, true, Key::Size),
    col("Size", 92.0, true, Key::Size),
    col("Allocated", 92.0, true, Key::Alloc),
    col("Items", 0.0, true, Key::Items),
    col("Files", 0.0, true, Key::Files),
    col("Owner", 0.0, false, Key::None),
];
// The name tells two rows apart and gets 3 parts of the room; the folder is context, and is
// shortened in the middle with its whole path in a tooltip (proposal 2)
pub const FILES: &[Col] = &[
    col("File Name", -3.0, false, Key::Name),
    col("Size", 92.0, true, Key::Size),
    col("Allocated", 92.0, true, Key::Alloc),
    col("Modified", 130.0, true, Key::Modified),
    col("Folder", -2.0, false, Key::Folder),
];
/// The Search tab: files and folders together.
pub const FILES_LIKE: &[Col] = &[
    col("Name", -3.0, false, Key::Name),
    col("Size", 92.0, true, Key::Size),
    col("Allocated", 92.0, true, Key::Alloc),
    col("Modified", 130.0, true, Key::Modified),
    col("Folder", -2.0, false, Key::Folder),
];
/// `base` with the columns whose bit is set in `hidden` (bit i: column i) at width 0: nothing is
/// drawn there and the others take the room. The first column is never hidden.
pub fn shown_cols(base: &[Col], hidden: u8) -> Vec<Col> {
    base.iter().enumerate().map(|(i, c)| if i > 0 && hidden & (1 << i) != 0 { Col { width: 0.0, ..c.clone() } } else { c.clone() }).collect()
}

/// The Folder column's width in characters for a table `width` wide: what the fixed columns
/// leave, its share of it, at about 6.5 pixels a character of 12 px text (0: not measured).
pub fn folder_chars(width: f64) -> usize {
    folder_chars_in(width, FILES)
}

/// [`folder_chars`] for the columns `cols` (Search can hide some: what they leave goes to the
/// others).
pub fn folder_chars_in(width: f64, cols: &[Col]) -> usize {
    if width <= 0.0 {
        return 0;
    }
    let fixed: f64 = cols.iter().map(|c| c.width).filter(|w| *w > 0.0).sum::<f64>() + 40.0;
    let stars: f64 = cols.iter().map(|c| -c.width).filter(|w| *w > 0.0).sum();
    let folder = cols.iter().find(|c| c.key == Key::Folder).map_or(0.0, |c| -c.width).max(0.0);
    (((width - fixed).max(0.0) * folder / stars.max(1.0)) / 6.5).max(16.0) as usize
}

pub const EXTS: &[Col] = &[
    col("", 22.0, false, Key::None),
    col("Extension", 78.0, false, Key::Name),
    col("File Type", -1.0, false, Key::Type),
    col("Percent", 96.0, true, Key::Size),
    col("Size", 80.0, true, Key::Size),
    col("Allocated", 80.0, true, Key::Alloc),
    col("Files", 70.0, true, Key::Files),
];
/// The File Types pane when it is too narrow for every column (proposal 1: at 1280 wide it is
/// about 408 inside and the fixed columns alone need 426, which cut Files off mid-number):
/// Allocated, which repeats Size in most rows, goes first.
const EXTS_NARROW: &[Col] = &[
    col("", 22.0, false, Key::None),
    col("Extension", 78.0, false, Key::Name),
    col("File Type", -1.0, false, Key::Type),
    col("Percent", 96.0, true, Key::Size),
    col("Size", 80.0, true, Key::Size),
    col("Allocated", 0.0, true, Key::Alloc),
    col("Files", 70.0, true, Key::Files),
];
/// Narrower still: File Type goes too and Extension takes the room.
const EXTS_TINY: &[Col] = &[
    col("", 22.0, false, Key::None),
    col("Extension", -1.0, false, Key::Name),
    col("File Type", 0.0, false, Key::Type),
    col("Percent", 96.0, true, Key::Size),
    col("Size", 80.0, true, Key::Size),
    col("Allocated", 0.0, true, Key::Alloc),
    col("Files", 70.0, true, Key::Files),
];

/// Which File Types columns a pane `width` wide shows: 0 all (also before it is measured),
/// 1 without Allocated, 2 without File Type too.
pub fn ext_mode_for(width: f64) -> u8 {
    if width <= 0.0 || width >= 520.0 {
        0
    } else if width >= 440.0 {
        1
    } else {
        2
    }
}

/// The File Types sort in mode `mode`: as it is, or by Size, biggest first, when its column is
/// left out.
pub fn ext_sort_for(mode: u8, sort: (usize, bool)) -> (usize, bool) {
    let cols = ext_cols_of(mode);
    if cols.get(sort.0).is_some_and(|c| c.width != 0.0) { sort } else { (4, true) }
}

/// The File Types columns of a mode of [`ext_mode_for`].
pub fn ext_cols_of(mode: u8) -> &'static [Col] {
    match mode {
        0 => EXTS,
        1 => EXTS_NARROW,
        _ => EXTS_TINY,
    }
}

pub const DEFAULT_SORTS: Sorts = Sorts { tree: (2, true), files: (1, true), exts: (4, true) };

#[derive(Clone, Copy, PartialEq)]
pub enum Which {
    Main,
    Exts,
}

impl Col {
    pub fn key(&self) -> Key {
        self.key
    }
}

/// Sort `v` (node indices) by `key`, the way the tables do. By folder, `ranks` (from
/// `folder_ranks`, or empty) saves building paths: without it each row's folder path is built
/// once, not once per comparison.
pub fn sort_nodes(t: &Tree, alloc: &[u64], key: Key, desc: bool, v: &mut [usize], ranks: &[u32]) {
    let dir = |o: Ordering| if desc { o.reverse() } else { o };
    if key == Key::Folder {
        let name = |a: usize, b: usize| cmp_names(&t.nodes[a].name, &t.nodes[b].name);
        if ranks.len() == t.nodes.len() {
            let rank = |n: usize| t.nodes[n].parent.map_or(0, |p| ranks[p] as u64 + 1);
            v.sort_by(|&a, &b| dir(rank(a).cmp(&rank(b)).then_with(|| name(a, b))));
        } else {
            let mut keyed: Vec<(Vec<u8>, usize)> = v.iter().map(|&n| (folder_key(t, n), n)).collect();
            keyed.sort_by(|(ka, a), (kb, b)| dir(ka.cmp(kb).then_with(|| name(*a, *b))));
            for (slot, (_, n)) in v.iter_mut().zip(keyed) {
                *slot = n;
            }
        }
        return;
    }
    if key == Key::Name {
        // folders before files, whichever way round; the names run A-Z or Z-A inside each
        v.sort_by(|&a, &b| {
            let (x, y) = (&t.nodes[a], &t.nodes[b]);
            y.is_dir.cmp(&x.is_dir).then_with(|| dir(cmp_names(&x.name, &y.name)))
        });
        return;
    }
    v.sort_by(|&a, &b| dir(cmp_nodes(t, alloc, key, a, b)));
}

/// The folder a row is in, as the Folder column compares it: its path, lowercased.
pub fn folder_key(t: &Tree, n: usize) -> Vec<u8> {
    let mut k = Vec::new();
    if let Some(p) = t.nodes[n].parent {
        sprawl_core::search::lower_bytes(&t.path_of(p).to_string_lossy(), &mut k);
    }
    k
}

/// Compare two nodes that may come from different trees (Search mixes the scan with other
/// drives). A tree without allocated sizes (`&[]`) uses the size. Kept as the tests' measure
/// of the folder sort.
#[cfg(test)]
pub fn cmp_two(ta: &Tree, aa: &[u64], a: usize, tb: &Tree, ab: &[u64], b: usize, key: Key) -> Ordering {
    let (x, y) = (&ta.nodes[a], &tb.nodes[b]);
    let o = match key {
        Key::Name => cmp_names(&x.name, &y.name),
        Key::Size => x.size.cmp(&y.size),
        Key::Alloc => aa.get(a).copied().unwrap_or(x.size).cmp(&ab.get(b).copied().unwrap_or(y.size)),
        Key::Items => x.items().cmp(&y.items()),
        Key::Files => x.files.cmp(&y.files),
        Key::Modified => x.modified.cmp(&y.modified),
        Key::Folder => match (x.parent, y.parent) {
            (Some(p), Some(q)) => cmp_names(&ta.path_of(p).to_string_lossy(), &tb.path_of(q).to_string_lossy()),
            _ => Ordering::Equal,
        },
        Key::Type => cmp_names(&file_type(&x.extension()), &file_type(&y.extension())),
        Key::None => Ordering::Equal,
    };
    o.then_with(|| cmp_names(&x.name, &y.name))
}

/// The column under `x` in a header `width` wide.
pub fn col_at(cols: &[Col], width: f64, x: f64) -> Option<usize> {
    let fixed: f64 = cols.iter().filter(|c| c.width > 0.0).map(|c| c.width).sum();
    let stars: f64 = cols.iter().filter(|c| c.width < 0.0).map(|c| -c.width).sum();
    let per_star = ((width - fixed) / stars.max(1.0)).max(0.0);
    let mut left = 0.0;
    for (i, c) in cols.iter().enumerate() {
        left += if c.width > 0.0 { c.width } else { -c.width * per_star };
        if x < left {
            return Some(i);
        }
    }
    None
}

/// Case-insensitive comparison without allocating: the order of the names lowercased (as
/// Search's index of other drives keeps them), so the scan's rows and other drives' rows sort
/// alike and merge at one seam. ASCII names take the quick path.
pub fn cmp_names(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        return a.bytes().map(|c| c.to_ascii_lowercase()).cmp(b.bytes().map(|c| c.to_ascii_lowercase()));
    }
    a.chars().flat_map(char::to_lowercase).cmp(b.chars().flat_map(char::to_lowercase))
}

fn cmp_nodes(t: &Tree, alloc: &[u64], key: Key, a: usize, b: usize) -> Ordering {
    let (x, y) = (&t.nodes[a], &t.nodes[b]);
    let o = match key {
        Key::Size => x.size.cmp(&y.size),
        Key::Alloc => alloc.get(a).cmp(&alloc.get(b)),
        Key::Items => x.items().cmp(&y.items()),
        Key::Files => x.files.cmp(&y.files),
        Key::Modified => x.modified.cmp(&y.modified),
        Key::Folder => match (x.parent, y.parent) {
            (Some(p), Some(q)) if p != q => cmp_names(&t.path_of(p).to_string_lossy(), &t.path_of(q).to_string_lossy()),
            _ => Ordering::Equal,
        },
        Key::Type => cmp_names(&file_type(&x.extension()), &file_type(&y.extension())),
        Key::Name | Key::None => Ordering::Equal,
    };
    o.then_with(|| cmp_names(&x.name, &y.name))
}

/// The middle of column `k` at this width.
pub fn main_col_middle(cols: &[Col], k: usize, width: f64) -> f64 {
    let fixed: f64 = cols.iter().filter(|c| c.width > 0.0).map(|c| c.width).sum();
    let stars: f64 = cols.iter().filter(|c| c.width < 0.0).map(|c| -c.width).sum();
    let per_star = ((width - fixed) / stars.max(1.0)).max(0.0);
    let w = |c: &Col| if c.width > 0.0 { c.width } else { -c.width * per_star };
    cols.iter().take(k).map(w).sum::<f64>() + cols.get(k).map_or(0.0, |c| w(c) / 2.0)
}

/// The new sort after a column is chosen.
pub fn next_sort(c: usize, key: Key, s: (usize, bool)) -> (usize, bool) {
    let numeric = !matches!(key, Key::Name | Key::Folder | Key::Type);
    if s.0 == c { (c, !s.1) } else { (c, numeric) }
}

/// Cached child order for the open folders in Tree View.
pub type KidOrder = (Option<(usize, u64, (usize, bool), u64)>, HashMap<usize, Vec<usize>>);

pub fn visible_rows(t: &Arc<Tree>, alloc: &[u64], expanded: &HashSet<usize>, key: (usize, u64, (usize, bool), u64), cache: &mut KidOrder) -> Vec<(usize, usize)> {
    let sort = key.2;
    if cache.0 != Some(key) {
        *cache = (Some(key), HashMap::new());
    }
    let mut out = Vec::new();
    let mut stack = vec![(ROOT, 0usize)];
    while let Some((n, d)) = stack.pop() {
        out.push((n, d));
        if expanded.contains(&n) {
            let kids = cache.1.entry(n).or_insert_with(|| {
                let mut kids = t.nodes[n].children.clone();
                kids.sort_by(child_order(t, alloc, sort));
                kids
            });
            for &c in kids.iter().rev() {
                stack.push((c, d + 1));
            }
        }
    }
    out
}

pub type RanksJob = Option<(u64, mpsc::Receiver<Ranks>)>;

/// Make the name and folder places for the tree on screen on a worker, unless the ones
/// held fit it already (a filter cleared: the full tree's are kept with it).
pub fn ranks_start(tree: &Option<Arc<Tree>>, ranks: &Ranks, tree_set: u64, ranks_job: &mut RanksJob) {
    *ranks_job = None;
    let Some(t) = tree.clone() else { return };
    if ranks.fits(&t) {
        return;
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(Ranks::of(&t));
    });
    *ranks_job = Some((tree_set, rx));
}

/// Each frame: places made on the worker are kept if they are for the tree still shown.
/// With `wait`, a File View click waits for them (no longer than making them here).
pub fn ranks_poll(tree: &Option<Arc<Tree>>, ranks: &mut Arc<Ranks>, tree_set: u64, ranks_job: &mut RanksJob, wait: bool) {
    let Some((set, rx)) = ranks_job.as_ref() else { return };
    let got = if wait { rx.recv().ok() } else {
        match rx.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => None,
        }
    };
    let same = *set == tree_set;
    *ranks_job = None;
    if let (Some(r), true, Some(t)) = (got, same, tree.as_ref()) {
        if r.fits(t) {
            *ranks = Arc::new(r);
        }
    }
}

/// The tables' sort columns, as a worker preparing a tree needs them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sorts {
    pub tree: (usize, bool),
    pub files: (usize, bool),
    pub exts: (usize, bool),
}

/// Everything the window shows for a tree that takes long to work out on a big scan: the
/// children in order, the allocated sizes, every file biggest first and the file-type table.
/// Made on a worker (a scan's own thread, or the filter's), so the window doesn't stop for
/// seconds when a scan ends.
pub struct Prepared<E = ExtRow> {
    pub tree: std::sync::Arc<Tree>,
    pub alloc: Vec<u64>,
    pub ranks: std::sync::Arc<Ranks>,
    pub files: Vec<usize>,
    pub exts: Vec<E>,
    /// Each extension's colour, by size (before the table's own sort).
    pub colours: std::collections::HashMap<String, usize>,
    pub sorts: Sorts,
}

pub fn prepare(mut tree: Tree, sorts: Sorts, colour_count: usize) -> Prepared {
    let alloc: Vec<u64> = tree.nodes.iter().map(|n| n.allocated).collect();
    sort_children(&mut tree, &alloc, sorts.tree);
    prepare_shared(std::sync::Arc::new(tree), alloc, sorts, colour_count)
}

/// [`prepare`] for a tree somebody else holds too (the window's, which Search and the export
/// read): its children are left in the order they have, since the views order the children of a
/// folder themselves (`cmp_children`) when it opens, and the tree is not copied.
pub fn prepare_arc(tree: std::sync::Arc<Tree>, sorts: Sorts, colour_count: usize) -> Prepared {
    let alloc: Vec<u64> = tree.nodes.iter().map(|n| n.allocated).collect();
    prepare_shared(tree, alloc, sorts, colour_count)
}

fn prepare_shared(tree: std::sync::Arc<Tree>, alloc: Vec<u64>, sorts: Sorts, colour_count: usize) -> Prepared {
    // the name and folder places are made after the tree is on screen (State::ranks_start):
    // here they would hold a finished scan back by seconds
    let ranks = std::sync::Arc::new(Ranks::default());
    let mut files = sprawl_core::largest_files(&tree, usize::MAX);
    sort_file_list(&tree, &alloc, &ranks, sorts.files, &mut files);
    let mut exts = ext_rows(&tree, &alloc);
    let colours = exts.iter().take(colour_count).enumerate().map(|(i, e)| (e.ext.clone(), i)).collect();
    sort_ext_rows(&mut exts, sorts.exts);
    Prepared { tree, alloc, ranks, files, exts, colours, sorts }
}

/// What the window worked out for the full tree while a filter shows part of it: kept, so
/// clearing the filter shows the full tree again at once, without a copy or a worker.
pub struct Parts<E = ExtRow> {
    pub alloc: Vec<u64>,
    pub ranks: std::sync::Arc<Ranks>,
    pub files: Vec<usize>,
    pub exts: Vec<E>,
    pub colours: std::collections::HashMap<String, usize>,
    pub sorts: Sorts,
}

impl<E: From<ExtRow> + AsExtRow> Parts<E> {
    /// The full tree changed (a clean-up's rescans, `alloc` already follows): the rest is
    /// worked out again, as the window does for the tree on screen.
    pub fn redo(&mut self, t: &mut Tree) {
        sort_children(t, &self.alloc, self.sorts.tree);
        // places that no longer fit (the rescan added nodes) sort the slow way here, and are
        // made again when this tree is shown
        self.files = sprawl_core::largest_files(t, usize::MAX);
        sort_file_list(t, &self.alloc, &self.ranks, self.sorts.files, &mut self.files);
        self.exts = ext_rows(t, &self.alloc).into_iter().map(E::from).collect();
        sort_ext_rows(&mut self.exts, self.sorts.exts);
    }
}

/// What the filter box asks for, given what is on screen.
#[derive(Debug, PartialEq, Eq)]
pub enum FilterStep {
    /// It is shown already, or being made.
    Nothing,
    /// Show the full tree again.
    Unfilter,
    /// Make this filtered view.
    Filter,
}

/// `shown`: the pattern of the filtered view on screen (None: the full tree); `busy`: the one
/// being made; `again`: the full tree changed, so a filtered view is made again even if it is
/// the same pattern.
pub fn filter_step(wanted: &str, shown: Option<&str>, busy: Option<&str>, again: bool) -> FilterStep {
    if wanted.is_empty() {
        return if shown.is_some() { FilterStep::Unfilter } else { FilterStep::Nothing };
    }
    if !again && (busy == Some(wanted) || (busy.is_none() && shown == Some(wanted))) {
        return FilterStep::Nothing;
    }
    FilterStep::Filter
}

/// The column Options > Sort by means with `title`: the shown one of that title. Name is the
/// first column whatever it is called (Folder, File Name or Name), and only Name is: "Folder"
/// is the column that says where a file is, which Tree View doesn't have, though its name
/// column is titled so.
pub fn sort_col_for(cols: &[Col], title: &str) -> Option<usize> {
    if title == "Name" {
        return Some(0);
    }
    cols.iter().enumerate().skip(1).find(|(_, c)| c.title == title && c.width != 0.0 && c.key != Key::None).map(|(i, _)| i)
}


/// A row of the File Types table.
#[derive(Clone)]
pub struct ExtRow<S = String> {
    pub ext: S,
    pub size: u64,
    pub alloc: u64,
    pub files: u64,
    pub percent: f64,
}

/// Borrow the file-type cells from a front end that stores its own row type.
pub trait AsExtRow {
    fn as_ext_row(&self) -> ExtRow<&str>;
}

impl AsExtRow for ExtRow {
    fn as_ext_row(&self) -> ExtRow<&str> {
        ExtRow { ext: &self.ext, size: self.size, alloc: self.alloc, files: self.files, percent: self.percent }
    }
}

/// The file-type table, biggest first.
pub fn ext_rows(t: &Tree, alloc: &[u64]) -> Vec<ExtRow> {
    let mut alloc_by: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    for (i, n) in t.nodes.iter().enumerate() {
        if !n.is_dir {
            *alloc_by.entry(n.extension()).or_default() += alloc.get(i).copied().unwrap_or(0);
        }
    }
    sprawl_core::extension_stats(t)
        .into_iter()
        .map(|s| ExtRow { alloc: alloc_by.get(&s.extension).copied().unwrap_or(0), ext: s.extension, size: s.size, files: s.files, percent: s.percent })
        .collect()
}

pub fn sort_children(t: &mut Tree, alloc: &[u64], sort: (usize, bool)) {
    for i in 0..t.nodes.len() {
        if t.nodes[i].children.len() < 2 {
            continue;
        }
        let mut kids = std::mem::take(&mut t.nodes[i].children);
        kids.sort_by(child_order(t, alloc, sort));
        t.nodes[i].children = kids;
    }
}

/// How Tree View orders two children of one folder for the column `c` of [`TREE`] (reversed
/// with `desc`): the order a header click puts them in, which [`child_order`] sorts with. The
/// port's tree view sorts the children it hands its outline with this, for the same rows as
/// the WinUI front end's.
pub fn cmp_children(t: &Tree, alloc: &[u64], (c, desc): (usize, bool), a: usize, b: usize) -> Ordering {
    let key = TREE[c].key;
    let o = if key == Key::Name { cmp_names(&t.nodes[a].name, &t.nodes[b].name) } else { cmp_nodes(t, alloc, key, a, b) };
    if desc { o.reverse() } else { o }
}

/// How Tree View orders a folder's children for the column `c` (reversed with `desc`).
fn child_order<'a>(t: &'a Tree, alloc: &'a [u64], sort: (usize, bool)) -> impl Fn(&usize, &usize) -> Ordering + 'a {
    move |&a, &b| cmp_children(t, alloc, sort, a, b)
}

/// Every node's place in name order and every folder's place in path order, both as the
/// tables compare them (`cmp_names`, the folder's full path lowercased). Worked out once per
/// tree, on the worker that prepares it, so a File View header click sorts numbers: a few
/// hundred ms for millions of files, where comparing names and building paths took seconds
/// (and a minute and a half by folder on a full C: drive).
#[derive(Default)]
pub struct Ranks {
    names: Vec<u32>,
    folders: Vec<u32>,
}

impl Ranks {
    pub fn of(t: &Tree) -> Ranks {
        // the two are independent: the folders' on a second thread
        std::thread::scope(|s| {
            let folders = s.spawn(|| sprawl_core::search::folder_ranks(t));
            let names = Self::names(t);
            Ranks { names, folders: folders.join().unwrap_or_default() }
        })
    }

    fn names(t: &Tree) -> Vec<u32> {
        let mut idx: Vec<u32> = (0..t.nodes.len() as u32).collect();
        idx.sort_unstable_by(|&a, &b| cmp_names(&t.nodes[a as usize].name, &t.nodes[b as usize].name));
        let mut names = vec![0u32; t.nodes.len()];
        // names that compare equal (differ only in case) share a place
        let mut place = 0u32;
        for (i, &n) in idx.iter().enumerate() {
            if i > 0 && cmp_names(&t.nodes[idx[i - 1] as usize].name, &t.nodes[n as usize].name) != Ordering::Equal {
                place = i as u32;
            }
            names[n as usize] = place;
        }
        names
    }

    /// Made for this tree (a rescan that added nodes leaves them short: they are made again).
    pub fn fits(&self, t: &Tree) -> bool {
        self.names.len() == t.nodes.len() && self.folders.len() == t.nodes.len()
    }
}

/// Sort `files` by `key(n)`, then name, then node number, from a key made once per row.
fn sort_keyed<K: Ord + Copy>(files: &mut [usize], desc: bool, names: &[u32], key: impl Fn(usize) -> K) {
    let mut v: Vec<(K, u32, u32)> = files.iter().map(|&n| (key(n), names[n], n as u32)).collect();
    if desc {
        v.sort_unstable_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)).then(a.2.cmp(&b.2)));
    } else {
        v.sort_unstable();
    }
    for (slot, (_, _, n)) in files.iter_mut().zip(v) {
        *slot = n as usize;
    }
}

/// Turn `files`, sorted by `sort_keyed` on one key, into its sort the other way round: reversed,
/// then each run that sorts equal (same key and name place) turned back, since both ways break
/// those ties by node index, lowest first. The same order sorting would give, in linear time.
fn reverse_keyed<K: Eq>(files: &mut [usize], names: &[u32], key: impl Fn(usize) -> K) {
    files.reverse();
    let mut i = 0;
    while i < files.len() {
        let (k, name) = (key(files[i]), names[files[i]]);
        let mut j = i + 1;
        while j < files.len() && names[files[j]] == name && key(files[j]) == k {
            j += 1;
        }
        files[i..j].reverse();
        i = j;
    }
}

/// File View's list, sorted on column `c` one way, turned to the other way without sorting it
/// again ([`reverse_keyed`]). False when that can't be done exactly (no name places for this
/// tree, or a column sorted by comparing): then it is sorted as usual.
pub fn reverse_file_list(t: &Tree, alloc: &[u64], ranks: &Ranks, c: usize, files: &mut [usize]) -> bool {
    if !ranks.fits(t) {
        return false;
    }
    let names = &ranks.names;
    match FILES[c].key {
        Key::Name => reverse_keyed(files, names, |_| ()),
        Key::Size => reverse_keyed(files, names, |n| t.nodes[n].size),
        Key::Alloc => reverse_keyed(files, names, |n| alloc.get(n).copied()),
        Key::Modified => reverse_keyed(files, names, |n| t.nodes[n].modified),
        Key::Folder => reverse_keyed(files, names, |n| t.nodes[n].parent.map_or(0, |p| u64::from(ranks.folders[p]) + 1)),
        _ => return false,
    }
    true
}

/// File View's sort. With `ranks` made for `t` every column sorts numbers; without (they
/// don't fit) it compares as before, which is right but slow on millions of files.
pub fn sort_file_list(t: &Tree, alloc: &[u64], ranks: &Ranks, (c, desc): (usize, bool), files: &mut [usize]) {
    let key = FILES[c].key;
    if ranks.fits(t) {
        let names = &ranks.names;
        match key {
            Key::Name => return sort_keyed(files, desc, names, |_| ()),
            Key::Size => return sort_keyed(files, desc, names, |n| t.nodes[n].size),
            Key::Alloc => return sort_keyed(files, desc, names, |n| alloc.get(n).copied()),
            Key::Modified => return sort_keyed(files, desc, names, |n| t.nodes[n].modified),
            // a file's folder by its place; in the same folder, by name (as comparing paths did)
            Key::Folder => return sort_keyed(files, desc, names, |n| t.nodes[n].parent.map_or(0, |p| u64::from(ranks.folders[p]) + 1)),
            _ => {}
        }
    }
    files.sort_by(|&a, &b| {
        let o = if key == Key::Name { cmp_names(&t.nodes[a].name, &t.nodes[b].name) } else { cmp_nodes(t, alloc, key, a, b) };
        if desc { o.reverse() } else { o }
    });
}

pub fn sort_ext_rows(exts: &mut [impl AsExtRow], (c, desc): (usize, bool)) {
    let key = EXTS[c].key;
    exts.sort_by(|a, b| {
        let (a, b) = (a.as_ext_row(), b.as_ext_row());
        let o = match key {
            Key::Size => a.size.cmp(&b.size),
            Key::Alloc => a.alloc.cmp(&b.alloc),
            Key::Files => a.files.cmp(&b.files),
            Key::Type => cmp_names(&file_type(a.ext), &file_type(b.ext)),
            _ => Ordering::Equal,
        }
        .then_with(|| cmp_names(a.ext, b.ext));
        if desc { o.reverse() } else { o }
    });
}

#[cfg(test)]
#[path = "tables_logic_tests.rs"]
mod tests;
