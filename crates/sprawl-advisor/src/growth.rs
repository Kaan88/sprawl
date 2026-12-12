//! Time: how fast the scanned folder or drive grows, when the drive would be full at that rate,
//! and what grew since about a week ago, explained (which app, which file types, how many files
//! changed). Built from the snapshots History saves after every scan.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, SystemTime};

use sprawl_core::{format_size, Tree, ROOT};

use crate::facts::{month_year, Facts};
use crate::history::{self, Entry};
use crate::snapshot::FILES_HERE;

const DAY: f64 = 86_400.0;

#[derive(Clone, Debug)]
pub struct Grower {
    pub node: usize,
    /// Bytes more than at `Growth::since`, less what moved in from elsewhere in the scan.
    pub delta: i64,
    /// Bytes that are new in it but moved or were renamed from elsewhere in the scan.
    pub moved: u64,
    /// Why, one point per line.
    pub why: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Growth {
    /// (when, size of the scanned folder), oldest first, ending with now.
    pub points: Vec<(SystemTime, u64)>,
    /// Bytes a day, from a straight line through the points of the last 60 days.
    pub per_day: Option<f64>,
    /// At that rate, when the drive's free space runs out (only when it grows).
    pub full_in_days: Option<f64>,
    /// The snapshot "what grew" compares with.
    pub since: Option<SystemTime>,
    /// Total change since then: the scanned folder's size now less its real size then.
    pub change: i64,
    /// Of the size then, how much was in things not here now (removed, moved out or renamed).
    pub gone: u64,
    pub grew: Vec<Grower>,
}

impl Growth {
    /// A few sentences for the model's report.
    pub fn text(&self, tree: &Tree) -> String {
        let mut s = String::new();
        if let Some(r) = self.per_day {
            s.push_str(&format!("\n## Growth\nThe scanned folder changes by about {} a day", signed(r as i64)));
            if let Some(d) = self.full_in_days {
                s.push_str(&format!("; at that rate the drive is full in about {d:.0} days"));
            }
            s.push_str(".\n");
        }
        if let Some(t) = self.since {
            s.push_str(&format!("Since {} it changed by {}", month_year(t), signed(self.change)));
            if self.gone > 0 {
                s.push_str(&format!(" ({} of what it held then is no longer there)", format_size(self.gone)));
            }
            s.push_str(". What grew most:\n");
            for g in &self.grew {
                s.push_str(&format!("- {} {} ({})\n", tree.path_of(g.node).display(), signed(g.delta), g.why.join("; ")));
            }
        }
        s
    }
}

/// The rule id of a growth finding.
pub const ID: &str = "growth.folder";

/// A folder that grew at least this much since the baseline is a finding of its own.
pub const FINDING_MIN: i64 = 1 << 30;

/// Folders that grew by [`FINDING_MIN`] or more since the snapshot `g` compares with, as
/// information: by how much, from what to what, and why. From the user's own history, which
/// says more than any usual size. `now` dates the baseline in days.
pub fn findings(g: &Growth, tree: &Tree, now: SystemTime) -> Vec<crate::finding::Finding> {
    findings_over(g, tree, now, FINDING_MIN)
}

fn findings_over(g: &Growth, tree: &Tree, now: SystemTime, min: i64) -> Vec<crate::finding::Finding> {
    let Some(since) = g.since else { return Vec::new() };
    let days = now.duration_since(since).map(|d| d.as_secs() / 86_400).unwrap_or(0).max(1);
    g.grew
        .iter()
        .filter(|w| w.delta >= min && w.node < tree.nodes.len())
        .map(|w| {
            let node = &tree.nodes[w.node];
            let was = (node.size as i64 - w.delta - w.moved as i64).max(0) as u64;
            let mut evidence = vec![format!(
                "Grew by {} in the last {days} days: {} then, {} now (from the scans History kept)",
                format_size(w.delta as u64),
                format_size(was),
                format_size(node.size)
            )];
            evidence.extend(w.why.iter().map(|s| {
                let mut c = s.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
            }));
            evidence.push("Information only: the Growth section shows the rate and what else grew".into());
            crate::finding::Finding {
                path: tree.path_of(w.node),
                owner: None,
                bytes: node.size,
                risk: crate::finding::Risk::Amber,
                remedy: crate::finding::Remedy::Info,
                command: None,
                title: format!("{} grew by {} in {days} days", node.name, format_size(w.delta as u64)),
                evidence,
                confidence: 0.8,
                source: crate::finding::Source::Rule(ID.into()),
                allow_protected: false,
                trusted: true,
                builtin: true,
                on_path: true,
                action: None,
                admin: false,
                carved: Vec::new(),
                gain: None,
                forced_from: None,
            }
        })
        .collect()
}

pub fn signed(v: i64) -> String {
    if v < 0 {
        format!("-{}", format_size(v.unsigned_abs()))
    } else {
        format!("+{}", format_size(v as u64))
    }
}

/// Least squares slope of (seconds, bytes), in bytes a day.
fn slope(points: &[(f64, f64)]) -> Option<f64> {
    if points.len() < 2 {
        return None;
    }
    let n = points.len() as f64;
    let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
    let my = points.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let sxy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    // the points must span a day at least, or the rate means nothing
    (sxx > 0.0 && points.last()?.0 - points.first()?.0 >= DAY).then(|| sxy / sxx * DAY)
}

/// Snapshots to read: the newest, and the ones nearest 1, 3, 7, 14, 30 and 60 days ago.
fn sample(entries: &[Entry], now: SystemTime) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for days in [0u64, 1, 3, 7, 14, 30, 60] {
        let want = now.checked_sub(Duration::from_secs(days * 86_400)).unwrap_or(now);
        let near = entries.iter().min_by_key(|e| if e.taken > want { e.taken.duration_since(want) } else { want.duration_since(e.taken) }.unwrap_or_default());
        if let Some(e) = near {
            if !out.iter().any(|o| o.taken == e.taken) {
                out.push(e.clone());
            }
        }
    }
    out.sort_by_key(|e| e.taken);
    out
}

/// Growth of `cur` from the snapshots in `base` (History's folder). `free` is the drive's free
/// space, for "full in". `now` is the captured scan time, never the question's wall-clock
/// time. `None` when there is no earlier snapshot of this folder.
pub fn growth(cur: &Tree, base: &Path, facts: &Facts, free: Option<u64>, scan_time: SystemTime) -> Option<Growth> {
    let now = scan_time;
    let root = cur.path_of(ROOT);
    // older than this scan: History may already hold this one
    let entries: Vec<Entry> = history::earlier(base, &root, now);
    if entries.is_empty() {
        return None;
    }
    let mut g = Growth::default();
    let mut baseline: Option<(Entry, Tree)> = None;
    let week = now.checked_sub(Duration::from_secs(7 * 86_400)).unwrap_or(now);
    let chosen = sample(&entries, now);
    // the baseline: the snapshot nearest a week ago that is at least a day old
    let base_entry = entries
        .iter()
        .filter(|e| now.duration_since(e.taken).is_ok_and(|d| d.as_secs() >= 86_400))
        .min_by_key(|e| if e.taken > week { e.taken.duration_since(week) } else { week.duration_since(e.taken) }.unwrap_or_default())
        .cloned();
    for e in &chosen {
        let Ok(old) = history::load(e) else { continue };
        let Some(n) = history::find_path(&old, &root) else { continue };
        g.points.push((e.taken, old.nodes[n].size));
        if base_entry.as_ref().is_some_and(|b| b.taken == e.taken) {
            baseline = Some((e.clone(), old));
        }
    }
    if baseline.is_none() {
        if let Some(b) = base_entry {
            if let Ok(old) = history::load(&b) {
                baseline = Some((b, old));
            }
        }
    }
    g.points.push((now, cur.nodes[ROOT].size));
    g.points.sort_by_key(|p| p.0);
    let first = g.points.first()?.0;
    let recent: Vec<(f64, f64)> = g
        .points
        .iter()
        .filter(|p| now.duration_since(p.0).is_ok_and(|d| d.as_secs() <= 60 * 86_400))
        .map(|p| (p.0.duration_since(first).unwrap_or_default().as_secs_f64(), p.1 as f64))
        .collect();
    g.per_day = slope(&recent);
    if let (Some(r), Some(f)) = (g.per_day, free) {
        if r > 1.0 {
            g.full_in_days = Some(f as f64 / r);
        }
    }
    if let Some((e, old)) = baseline {
        let then = history::then(cur, &old);
        g.since = Some(e.taken);
        g.change = cur.nodes[ROOT].size as i64 - then.total() as i64;
        g.gone = then.gone();
        g.grew = growers(cur, &old, e.taken, facts);
    }
    Some(g)
}

/// The folders that grew most, each the one that holds the growth (not a parent that only
/// passes it on): at least 256 MB, at most 8. The growth is followed down by what is still
/// here (a folder that lost a big subfolder can still hold one that grew), but each folder's
/// number is its real change: its size then is its own in the old snapshot, what it held that
/// is gone now included, and 0 when it wasn't there.
///
/// What moved in from elsewhere in the scan isn't growth. The rules, as one set:
///
/// 1. **Pairs.** A node of the tree now and a node of the old snapshot are the same thing when
///    their paths are, names compared without case ([`history::pairs`]). Everything else now is
///    *new*; everything else then is *gone*, a gone folder standing for all it held (its *top*).
/// 2. **The unit of a move** is the first new folder on the way down from the root: a folder
///    with no old counterpart whose parent has one. It is matched before anything in it, and
///    the walk for growers never names something inside a matched folder.
/// 3. **A folder move**: a new folder is a gone one when their sizes are within 0.5%
///    ([`about`]), their subfolders have the same names, and so do their files when both scans
///    name files. The gone folder is a top (under any name: a rename or a move of the whole),
///    or, for a unit only, a folder of the same name inside a top (a folder taken out of a pack
///    that was then deleted). A folder inside an unmatched new folder matches tops only.
///    Under another name, a folder with no subfolders whose files have no names (a scan holds
///    folders only) has nothing but its size to go by, so it matches only a top gone from the
///    same parent: a rename in place. Folders of the same name are matched first, the biggest
///    first.
/// 4. **A file move** (both scans name files): a new file is a gone file of the same name and
///    exact size.
/// 5. **A move of loose files, by amount** (a scan holds folders only, so files have no
///    names): only for a folder about to be reported, only for its own files, and once: what
///    its own files grew by is within 0.5% of what went from the own files of one folder
///    still here, or of one gone top, outside it. The scanned root's own files are never such
///    a source: that is where pagefile.sys, hiberfil.sys and swapfile.sys change size by
///    themselves.
/// 6. **Each source once.** A gone node is taken at most once and never with a folder above or
///    below it; an amount that went is taken once. What a match takes off is never more than
///    the source held.
/// 7. **A folder's number** is its size now, less its real size then, less what moved into it
///    from outside it. A move inside a folder (a subfolder renamed) changes nothing of the
///    folder's number: its size then already held the source.
/// 8. **A unit that also changed** (a library renamed or moved, and a game installed or
///    patched in it): a unit of 16 MB or more that is no gone folder whole (rule 3) is still
///    the gone folder it most plainly is: a gone top that shares its name or the name of a
///    subfolder, or a folder of its own name inside a gone top. The two must be within twice
///    each other's size and hold more than half of the bigger one's bytes *as they were*
///    ([`MovePool::same`]), met by going down both by name:
///    - where both scans name files: files of the same name and exact size;
///    - where a scan holds folders only, names are the evidence: a folder's own files count
///      (the smaller of the two totals) when the totals are within a quarter of each other,
///      or within 3% when the unit has another name than the gone folder. The names of the
///      folders in the two must mostly be the same, and a unit under another name must also
///      have two subfolders side by side that the gone one has too (a lone chain of folders
///      such as `Content\Paks` is what any two games share).
///
///    Such a unit is that folder, renamed or moved: the two are paired as in rule 1, what is
///    in them is paired by name, and every rule here then holds inside it, so only what
///    changed in it has a number. For every folder above its new place that didn't hold its
///    old place, the old folder's size counts as moved in (rule 7). A unit under half as it
///    was is new, whole.
///
/// So what is called moved never exceeds what left somewhere else, and a folder's number can
/// fall short of its real growth only by a same-size coincidence: a folder of the same name
/// or the same subfolders (rule 3), a folder renamed in place (rule 3, folders-only scans),
/// once for a reported folder the same amount of loose files (rule 5), within 0.5%, went from
/// elsewhere meanwhile; or a new folder is more than half the same, place by place, as one
/// that went (rule 8), and then only what differs is its growth. Anything else new is growth,
/// whatever was deleted meanwhile, and a folder left with less than the floor once its moves
/// are off isn't listed (nor alerted).
fn growers(cur: &Tree, old: &Tree, since: SystemTime, facts: &Facts) -> Vec<Grower> {
    // rule 8 first, to a fixed point: a renamed folder can hold another (a few rounds at most)
    let mut same: Vec<(usize, usize)> = Vec::new();
    let mut rounds = 0;
    let (mut pool, mut moved, mut within) = loop {
        let mut pool = MovePool::new(cur, old, history::pairs_with(cur, old, &same));
        let (moved, within) = pool.match_dirs();
        rounds += 1;
        let more = if rounds <= ADOPT_ROUNDS { pool.adopt() } else { Vec::new() };
        if more.is_empty() {
            break (pool, moved, within);
        }
        same.extend(more);
    };
    pool.match_files(&mut moved, &mut within);
    let then = history::then_with(cur, old, &same);
    // rule 8: a folder that is here under another path came into every folder above it that
    // didn't hold it (the walk's `here` already leaves it out: it has its old size)
    let mut brought = vec![0u64; cur.nodes.len()];
    for &(to, from) in &same {
        pool.note_brought(to, from, &mut brought);
    }
    // what moved in from outside the folder; what the walk follows leaves every move out
    let outside = |n: usize| moved[n] - within[n] + brought[n];
    let delta = |n: usize| cur.nodes[n].size as i64 - then.old(n).unwrap_or(0) as i64 - outside(n) as i64;
    let here = |n: usize| cur.nodes[n].size as i64 - then.laid[n] as i64 - moved[n] as i64;
    let min = 256i64 << 20;
    let mut out = Vec::new();
    let mut stack = vec![ROOT];
    while let Some(n) = stack.pop() {
        if !cur.nodes[n].is_dir {
            continue;
        }
        let d = here(n);
        // a child that holds most of it explains it better; a folder that moved here whole
        // (rule 2) is one thing, with nothing in it to name
        let big: Vec<usize> = if pool.matched[n] { Vec::new() } else { cur.nodes[n].children.iter().copied().filter(|&c| cur.nodes[c].is_dir && here(c) >= min).collect() };
        // a folder whose net change is under the floor (it lost about as much as one of its
        // folders gained: a pagefile shrank, a zip was deleted) still holds growth to name
        if d < min {
            stack.extend(big);
            continue;
        }
        let main = big.iter().copied().find(|&c| here(c) * 10 >= d * 7);
        match main {
            Some(_) => stack.extend(big),
            None if n != ROOT && delta(n) >= min => out.push(n),
            None => stack.extend(big),
        }
    }
    // the biggest first take an amount that went (rule 5)
    out.sort_by_key(|&n| std::cmp::Reverse(delta(n)));
    let mut grew: Vec<Grower> = out
        .into_iter()
        .filter_map(|n| {
            let by_amount = pool.own_files_moved(n);
            let (grown, moved) = (delta(n) - by_amount as i64, outside(n) + by_amount);
            (grown >= min).then(|| {
                let mut why = explain(cur, n, since, facts);
                if moved > 0 {
                    why.push(format!("{} of what is new in it was moved or renamed from elsewhere in the scan", format_size(moved)));
                }
                Grower { node: n, delta: grown, moved, why }
            })
        })
        .collect();
    grew.sort_by_key(|g| std::cmp::Reverse(g.delta));
    grew.truncate(8);
    grew
}

/// Rule 8 is tried for units from this size, and for this many rounds (each pairs the trees
/// again; a round is needed per renamed folder inside a renamed folder).
const ADOPT_MIN: u64 = 16 << 20;
const ADOPT_ROUNDS: usize = 4;
/// Of the gone tops that share a name with a unit, this many of the nearest in size on each
/// side are held against it.
const ADOPT_NEAR: usize = 8;

/// Sizes that differ by at most this part (1/200) are the same thing moved, give or take an
/// edit: a folder renamed with a file in it changed is still the folder, moved.
fn about(a: u64, b: u64) -> bool {
    a.abs_diff(b) <= a.max(b) / 200
}

/// Gone folders of one key, sorted by size, each offered until it is found taken: `next[i]` is
/// the first place from `i` on that is still offered (or leads to it), so a run of taken
/// folders is stepped over once and not again by every later asker. 60,000 folders of one size
/// replaced in place were 23 s of looking past the taken ones.
struct Bucket {
    items: Vec<(u64, usize)>,
    next: Vec<usize>,
}

impl Bucket {
    fn new(mut items: Vec<(u64, usize)>) -> Self {
        items.sort_unstable();
        Bucket { next: (0..=items.len()).collect(), items }
    }

    /// The first place from `i` on that is still offered (`items.len()`: none).
    fn live(&mut self, i: usize) -> usize {
        let mut root = i;
        while self.next[root] != root {
            root = self.next[root];
        }
        let mut at = i;
        while self.next[at] != root {
            at = std::mem::replace(&mut self.next[at], root);
        }
        root
    }

    fn drop_at(&mut self, i: usize) {
        self.next[i] = i + 1;
    }
}

/// A gone folder, as the pool offers it.
struct GoneDir {
    node: usize,
    size: u64,
    subs: Vec<String>,
    /// Its own files' names (None when a scan names no files).
    files: Option<Vec<String>>,
}

/// What rule 3 compares besides the size, as one number: the subfolders' names and, where
/// named, the files'. Folders are kept by it, so a bucket holds only folders that can match.
fn shape(subs: &[String], files: &Option<Vec<String>>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    subs.hash(&mut h);
    files.hash(&mut h);
    h.finish()
}

/// What went since the baseline, and what of the tree now it turned out to be: the rules are
/// on [`growers`]. The gone folders are indexed once, by what a new folder asks for (its name,
/// its shape, its place), each bucket sorted by size, so a new folder finds its candidates
/// without looking at every gone one.
struct MovePool<'a> {
    cur: &'a Tree,
    old: &'a Tree,
    /// Each node of `cur`'s old counterpart.
    of: Vec<Option<usize>>,
    dirs: Vec<GoneDir>,
    buckets: Vec<Bucket>,
    /// Gone folders by (name in lower case, shape): all of them, and the tops only.
    by_name: HashMap<(String, u64), usize>,
    top_by_name: HashMap<(String, u64), usize>,
    /// Gone tops by shape, and by (the folder they were in, shape).
    top_by_shape: HashMap<u64, usize>,
    top_by_place: HashMap<(usize, u64), usize>,
    /// Gone tops by name, and by each subfolder's name, sorted by size (rule 8).
    alike: HashMap<String, Vec<(u64, usize)>>,
    /// Gone files (the files of gone folders included), by (name in lower case, size). Empty
    /// when a scan names no files.
    files: HashMap<(String, u64), Vec<usize>>,
    /// Amounts that went from a folder's own files, sorted, when a scan names no files: the
    /// amount and whose it was (a gone top of `old`, or a folder of `cur`), and whether each
    /// is used.
    went: Vec<(u64, Went)>,
    went_used: Vec<bool>,
    /// The old nodes taken, and the old nodes with something taken under them.
    taken: std::collections::HashSet<usize>,
    under: std::collections::HashSet<usize>,
    /// The gone nodes (outermost) the candidates hang from.
    tops: std::collections::HashSet<usize>,
    /// One of the two scans holds folders only.
    light: bool,
    /// The new folders of `cur` that are a gone folder, and everything inside them.
    matched: Vec<bool>,
    inside: Vec<bool>,
    /// The new folders, a folder before what is in it, each with whether it is a unit; and
    /// the new files ([`MovePool::match_dirs`] lists them).
    new_dirs: Vec<(usize, bool)>,
    new_files: Vec<usize>,
}

/// Whose own files an amount went from.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Went {
    /// A gone top, a node of the old snapshot.
    Gone(usize),
    /// A folder still here, a node of the tree now.
    Here(usize),
}

/// The total of a folder's own files (a light snapshot's `<files>` total, or its files).
fn own_files(t: &Tree, n: usize) -> u64 {
    t.nodes[n].children.iter().filter(|&&k| !t.nodes[k].is_dir).map(|&k| t.nodes[k].size).sum()
}

/// The names of a folder's subfolders, in lower case, sorted.
fn sub_names(t: &Tree, n: usize) -> Vec<String> {
    let mut v: Vec<String> = t.nodes[n].children.iter().filter(|&&k| t.nodes[k].is_dir).map(|&k| t.nodes[k].name.to_lowercase()).collect();
    v.sort();
    v
}

/// The names of the folders under `n`, in lower case, nearest first, 4,096 folders at most.
fn names_under(t: &Tree, n: usize) -> std::collections::HashSet<String> {
    let mut names = std::collections::HashSet::new();
    let mut level = vec![n];
    let mut seen = 0;
    while !level.is_empty() && seen < 4096 {
        let mut next = Vec::new();
        for d in level {
            for &c in t.nodes[d].children.iter().filter(|&&c| t.nodes[c].is_dir) {
                seen += 1;
                names.insert(t.nodes[c].name.to_lowercase());
                next.push(c);
            }
        }
        level = next;
    }
    names
}

/// The names of a folder's own files, in lower case, sorted (none in a light snapshot).
fn file_names(t: &Tree, n: usize) -> Vec<String> {
    let mut v: Vec<String> = t.nodes[n].children.iter().filter(|&&k| !t.nodes[k].is_dir && t.nodes[k].name != FILES_HERE).map(|&k| t.nodes[k].name.to_lowercase()).collect();
    v.sort();
    v
}

impl<'a> MovePool<'a> {
    fn new(cur: &'a Tree, old: &'a Tree, (of, gone): (Vec<Option<usize>>, Vec<usize>)) -> Self {
        let light = history::folders_only(cur) || history::folders_only(old);
        let tops: std::collections::HashSet<usize> = gone.iter().copied().collect();
        let mut p = MovePool {
            cur,
            old,
            of,
            dirs: Vec::new(),
            buckets: Vec::new(),
            by_name: HashMap::new(),
            top_by_name: HashMap::new(),
            top_by_shape: HashMap::new(),
            top_by_place: HashMap::new(),
            alike: HashMap::new(),
            files: HashMap::new(),
            went: Vec::new(),
            went_used: Vec::new(),
            taken: Default::default(),
            under: Default::default(),
            tops,
            light,
            matched: vec![false; cur.nodes.len()],
            inside: vec![false; cur.nodes.len()],
            new_dirs: Vec::new(),
            new_files: Vec::new(),
        };
        let mut by_name: HashMap<(String, u64), Vec<(u64, usize)>> = HashMap::new();
        let mut top_by_name: HashMap<(String, u64), Vec<(u64, usize)>> = HashMap::new();
        let mut top_by_shape: HashMap<u64, Vec<(u64, usize)>> = HashMap::new();
        let mut top_by_place: HashMap<(usize, u64), Vec<(u64, usize)>> = HashMap::new();
        // breadth first, so a folder comes before what is in it
        let mut level: Vec<usize> = gone;
        while !level.is_empty() {
            let mut next = Vec::new();
            for g in level {
                let n = &old.nodes[g];
                if n.is_dir {
                    if n.size > 0 {
                        let e = p.dirs.len();
                        let subs = sub_names(old, g);
                        let files = (!light).then(|| file_names(old, g));
                        let shape = shape(&subs, &files);
                        let name = n.name.to_lowercase();
                        // rule 8: every gone folder by its name, a top by its subfolders' too
                        p.alike.entry(name.clone()).or_default().push((n.size, e));
                        if p.tops.contains(&g) {
                            top_by_name.entry((name.clone(), shape)).or_default().push((n.size, e));
                            top_by_shape.entry(shape).or_default().push((n.size, e));
                            if let Some(parent) = n.parent {
                                top_by_place.entry((parent, shape)).or_default().push((n.size, e));
                            }
                            for sub in subs.iter().filter(|s| **s != name) {
                                p.alike.entry(sub.clone()).or_default().push((n.size, e));
                            }
                            // rule 5: a gone top's own files
                            let own = own_files(old, g);
                            if light && own > 0 {
                                p.went.push((own, Went::Gone(g)));
                            }
                        }
                        by_name.entry((name, shape)).or_default().push((n.size, e));
                        p.dirs.push(GoneDir { node: g, size: n.size, subs, files });
                    }
                    next.extend_from_slice(&n.children);
                } else if !light && n.size > 0 && n.name != FILES_HERE {
                    p.files.entry((n.name.to_lowercase(), n.size)).or_default().push(g);
                }
            }
            level = next;
        }
        if light {
            // rule 5: what went from the own files of a folder still here, the root's left out
            for (c, o) in p.of.iter().enumerate().skip(ROOT + 1).filter_map(|(c, o)| o.map(|o| (c, o))) {
                if cur.nodes[c].is_dir {
                    let (then, now) = (own_files(old, o), own_files(cur, c));
                    if then > now {
                        p.went.push((then - now, Went::Here(c)));
                    }
                }
            }
        }
        let mut keep = |items: Vec<(u64, usize)>| {
            p.buckets.push(Bucket::new(items));
            p.buckets.len() - 1
        };
        let by_name: HashMap<_, _> = by_name.into_iter().map(|(k, v)| (k, keep(v))).collect();
        let top_by_name: HashMap<_, _> = top_by_name.into_iter().map(|(k, v)| (k, keep(v))).collect();
        let top_by_shape: HashMap<_, _> = top_by_shape.into_iter().map(|(k, v)| (k, keep(v))).collect();
        let top_by_place: HashMap<_, _> = top_by_place.into_iter().map(|(k, v)| (k, keep(v))).collect();
        (p.by_name, p.top_by_name, p.top_by_shape, p.top_by_place) = (by_name, top_by_name, top_by_shape, top_by_place);
        for list in p.alike.values_mut() {
            list.sort_unstable();
        }
        p.went.sort_unstable();
        p.went_used = vec![false; p.went.len()];
        p
    }

    /// Whether old node `g` may still be taken: neither it, a folder above it (up to its gone
    /// top), nor anything under it is. Once false, false for good.
    fn free(&self, g: usize) -> bool {
        if self.taken.contains(&g) || self.under.contains(&g) {
            return false;
        }
        let mut k = g;
        while !self.tops.contains(&k) {
            let Some(up) = self.old.nodes[k].parent else { break };
            if self.taken.contains(&up) {
                return false;
            }
            k = up;
        }
        true
    }

    fn take(&mut self, g: usize) {
        self.taken.insert(g);
        let mut k = g;
        while !self.tops.contains(&k) {
            let Some(up) = self.old.nodes[k].parent else { break };
            self.under.insert(up);
            k = up;
        }
    }

    /// Rules 2 and 3, over the whole tree: the bytes moved in at or under each node of `cur`
    /// as whole folders, and how much of that came from inside the node itself (rule 7). Both
    /// are per node only until [`MovePool::match_files`] has added the files and summed them
    /// up the tree.
    fn match_dirs(&mut self) -> (Vec<u64>, Vec<u64>) {
        let cur = self.cur;
        let mut moved = vec![0u64; cur.nodes.len()];
        let mut within = vec![0u64; cur.nodes.len()];
        // the new folders, a folder before what is in it, each with whether it is a unit;
        // and the new files
        let mut dirs: Vec<(usize, bool)> = Vec::new();
        let mut files: Vec<usize> = Vec::new();
        let mut stack = vec![ROOT];
        while let Some(k) = stack.pop() {
            for &c in &cur.nodes[k].children {
                let node = &cur.nodes[c];
                if node.is_dir {
                    if self.of[c].is_none() && node.size > 0 {
                        dirs.push((c, self.of[k].is_some()));
                    }
                    stack.push(c);
                } else if self.of[c].is_none() && !self.light && node.size > 0 && node.name != FILES_HERE {
                    files.push(c);
                }
            }
        }
        // the biggest first (a folder still before what is in it: the sort is stable)
        dirs.sort_by_key(|&(k, _)| std::cmp::Reverse(cur.nodes[k].size));
        // new folders with a match under them: not one thing moved any more
        let mut holds = vec![false; cur.nodes.len()];
        for same_name in [true, false] {
            for &(k, unit) in &dirs {
                if self.matched[k] || self.inside[k] || holds[k] {
                    continue;
                }
                let Some((from, bytes)) = self.take_dir(k, unit, same_name) else { continue };
                moved[k] = bytes;
                self.note_within(k, from, bytes, &mut within);
                self.matched[k] = true;
                let mut below: Vec<usize> = cur.nodes[k].children.clone();
                while let Some(b) = below.pop() {
                    self.inside[b] = true;
                    below.extend_from_slice(&cur.nodes[b].children);
                }
                let mut up = cur.nodes[k].parent;
                while let Some(u) = up.filter(|&u| self.of[u].is_none()) {
                    holds[u] = true;
                    up = cur.nodes[u].parent;
                }
            }
        }
        self.new_dirs = dirs;
        self.new_files = files;
        (moved, within)
    }

    /// Rule 4, and then each folder's sum: what moved in under it (children come after
    /// parents).
    fn match_files(&mut self, moved: &mut [u64], within: &mut [u64]) {
        let cur = self.cur;
        for f in std::mem::take(&mut self.new_files) {
            if self.inside[f] {
                continue;
            }
            if let Some(from) = self.take_file(&cur.nodes[f].name, cur.nodes[f].size) {
                moved[f] = cur.nodes[f].size;
                self.note_within(f, from, moved[f], within);
            }
        }
        for i in (1..cur.nodes.len()).rev() {
            if let Some(p) = cur.nodes[i].parent {
                moved[p] += moved[i];
            }
        }
    }

    /// Rule 8, after [`MovePool::match_dirs`]: the units that are no gone folder whole but are
    /// plainly one that also changed, each with the gone top it is.
    fn adopt(&mut self) -> Vec<(usize, usize)> {
        let cur = self.cur;
        let mut out = Vec::new();
        for i in 0..self.new_dirs.len() {
            let (k, unit) = self.new_dirs[i];
            let size = cur.nodes[k].size;
            if !unit || self.matched[k] || size < ADOPT_MIN {
                continue;
            }
            // the gone tops of its name, or with a subfolder of the name of one of its own:
            // the nearest in size, within twice
            let mut names = vec![cur.nodes[k].name.to_lowercase()];
            let mut subs: Vec<usize> = cur.nodes[k].children.iter().copied().filter(|&c| cur.nodes[c].is_dir).collect();
            subs.sort_by_key(|&c| std::cmp::Reverse(cur.nodes[c].size));
            names.extend(subs.iter().take(ADOPT_NEAR).map(|&c| cur.nodes[c].name.to_lowercase()));
            let mut near: Vec<usize> = Vec::new();
            for name in &names {
                let Some(list) = self.alike.get(name) else { continue };
                let at = list.partition_point(|&(s, _)| s < size);
                let from = at.saturating_sub(ADOPT_NEAR);
                let to = (at + ADOPT_NEAR).min(list.len());
                near.extend(list[from..to].iter().filter(|&&(s, _)| s <= size.saturating_mul(2) && size <= s.saturating_mul(2)).map(|&(_, e)| e));
            }
            near.sort_unstable();
            near.dedup();
            let mut best: Option<(u64, usize)> = None;
            for e in near {
                let g = self.dirs[e].node;
                // inside a gone top, only a folder of the unit's own name
                if !self.free(g) || !(self.tops.contains(&g) || self.old.nodes[g].name.to_lowercase() == names[0]) {
                    continue;
                }
                let same = self.same(k, g);
                // more than half of the bigger of the two
                if same > size.max(self.dirs[e].size) / 2 && best.is_none_or(|(b, _)| same > b) {
                    best = Some((same, g));
                }
            }
            if let Some((_, g)) = best {
                self.take(g);
                out.push((k, g));
            }
        }
        out
    }

    /// Rule 8: the bytes of new folder `k` and gone folder `g` that are as they were, in the
    /// same place. Going down both by name, each pair of folders counts its own files: those
    /// of the same name and exact size; or, where a scan names no files, the smaller of the two
    /// totals when they are close (a quarter; 3% when `k` has another name than `g`), given
    /// that the folder names in the two mostly agree and, under another name, that two
    /// subfolders side by side agree somewhere. A subfolder with no namesake counts whole when
    /// one of exactly its size has none either (renamed where it is). 0 when the names don't
    /// bear it out.
    fn same(&self, k: usize, g: usize) -> u64 {
        let (cur, old) = (self.cur, self.old);
        let named = cur.nodes[k].name.to_lowercase() == old.nodes[g].name.to_lowercase();
        if self.light {
            let (now, then) = (names_under(cur, k), names_under(old, g));
            let most = now.len().max(then.len());
            if most == 0 && !named || now.intersection(&then).count() * 2 <= most && most > 0 {
                return 0;
            }
        }
        let close = |x: u64, y: u64| x.min(y) > 0 && x.abs_diff(y) <= x.max(y) / if named { 4 } else { 33 };
        let mut side_by_side = false;
        let mut total = 0u64;
        let mut stack = vec![(k, g)];
        while let Some((k, g)) = stack.pop() {
            let then: HashMap<String, usize> = old.nodes[g].children.iter().filter(|&&o| old.nodes[o].is_dir).map(|&o| (old.nodes[o].name.to_lowercase(), o)).collect();
            let now: Vec<(String, usize)> = cur.nodes[k].children.iter().filter(|&&c| cur.nodes[c].is_dir).map(|&c| (cur.nodes[c].name.to_lowercase(), c)).collect();
            side_by_side |= now.iter().filter(|(n, _)| then.contains_key(n)).count() >= 2;
            if self.light {
                let (x, y) = (own_files(cur, k), own_files(old, g));
                if close(x, y) {
                    total += x.min(y);
                }
            } else {
                let was: HashMap<String, u64> = old.nodes[g].children.iter().filter(|&&o| !old.nodes[o].is_dir).map(|&o| (old.nodes[o].name.to_lowercase(), old.nodes[o].size)).collect();
                total += cur.nodes[k].children.iter().filter(|&&c| !cur.nodes[c].is_dir).filter(|&&c| was.get(&cur.nodes[c].name.to_lowercase()) == Some(&cur.nodes[c].size)).map(|&c| cur.nodes[c].size).sum::<u64>();
            }
            // a subfolder renamed where it is: one of exactly the size of one that has no
            // namesake now
            let names_now: std::collections::HashSet<&str> = now.iter().map(|(n, _)| n.as_str()).collect();
            let mut left: HashMap<u64, usize> = HashMap::new();
            for (_, &o) in then.iter().filter(|(n, _)| !names_now.contains(n.as_str())) {
                *left.entry(old.nodes[o].size).or_default() += 1;
            }
            for (n, c) in &now {
                match then.get(n) {
                    Some(&o) => stack.push((*c, o)),
                    None => {
                        let size = cur.nodes[*c].size;
                        if let Some(spare) = left.get_mut(&size).filter(|spare| **spare > 0 && size > 0) {
                            *spare -= 1;
                            total += size;
                        }
                    }
                }
            }
        }
        if self.light && !named && !side_by_side {
            return 0;
        }
        total
    }

    /// Rule 8 with rule 7: `to` is old folder `from`, here under another path. In every folder
    /// above `to` that didn't hold `from` then, all of `from` came in from outside. From the
    /// first folder up that did hold it, it didn't (and what is above that one is that
    /// folder's own affair, if it moved too).
    fn note_brought(&self, to: usize, from: usize, brought: &mut [u64]) {
        let mut held: Vec<usize> = Vec::new();
        let mut up = self.old.nodes[from].parent;
        while let Some(u) = up {
            held.push(u);
            up = self.old.nodes[u].parent;
        }
        let mut up = self.cur.nodes[to].parent;
        while let Some(u) = up {
            if self.of[u].is_some_and(|o| held.contains(&o)) {
                break;
            }
            brought[u] += self.old.nodes[from].size;
            up = self.cur.nodes[u].parent;
        }
    }

    /// Rule 7: `bytes` moved from old node `from` to `to`: in every folder of `cur` that held
    /// the source then and holds `to` now, the move is inside it.
    fn note_within(&self, to: usize, from: usize, bytes: u64, within: &mut [u64]) {
        let mut held: Vec<usize> = Vec::new();
        let mut up = self.old.nodes[from].parent;
        while let Some(u) = up {
            held.push(u);
            up = self.old.nodes[u].parent;
        }
        // from the first folder up that held the source, the move is inside: also in the
        // folders above one that is itself here under another path (rule 8 counts that one)
        let mut inside = false;
        let mut up = self.cur.nodes[to].parent;
        while let Some(u) = up {
            inside |= self.of[u].is_some_and(|o| held.contains(&o));
            if inside {
                within[u] += bytes;
            }
            up = self.cur.nodes[u].parent;
        }
    }

    /// The first folder of bucket `b` of about `size` that is free and `fits`. A folder found
    /// taken is dropped from the bucket on the way (it stays taken), so it is passed once.
    fn pick(&mut self, b: usize, size: u64, fits: &dyn Fn(&GoneDir) -> bool) -> Option<usize> {
        let lo = size.saturating_sub(size / 199 + 1);
        let hi = size.saturating_add(size / 199 + 1);
        let start = self.buckets[b].items.partition_point(|&(s, _)| s < lo);
        let mut i = self.buckets[b].live(start);
        while i < self.buckets[b].items.len() {
            let (s, e) = self.buckets[b].items[i];
            if s > hi {
                break;
            }
            if !self.free(self.dirs[e].node) {
                self.buckets[b].drop_at(i);
            } else if about(s, size) && fits(&self.dirs[e]) {
                return Some(e);
            }
            i = self.buckets[b].live(i + 1);
        }
        None
    }

    /// Rule 3: the gone folder that new folder `k` is, moved or renamed, and the bytes of it.
    /// `unit`: `k` is the first new folder on its path. `same_name`: the first pass, folders
    /// of the same name only.
    fn take_dir(&mut self, k: usize, unit: bool, same_name: bool) -> Option<(usize, u64)> {
        let cur = self.cur;
        let size = cur.nodes[k].size;
        let subs = sub_names(cur, k);
        let files = (!self.light).then(|| file_names(cur, k));
        let shape = shape(&subs, &files);
        let fits = |d: &GoneDir| d.subs == subs && d.files == files;
        // inside a gone top, a folder of the same name only for a unit: moved as one thing into
        // a place that existed (a new game's Content\Paks is not a deleted game's, though both
        // hold pakchunk0-WindowsNoEditor.pak)
        let key = (cur.nodes[k].name.to_lowercase(), shape);
        let named = if unit { self.by_name.get(&key) } else { self.top_by_name.get(&key) }.copied();
        let mut hit = named.and_then(|b| self.pick(b, size, &fits));
        if hit.is_none() && !same_name {
            // under another name: a gone top only; and with nothing but the size to go by
            // (no subfolders, no file names), only one gone from the same parent
            let telling = files.is_some() || !subs.is_empty();
            let anywhere = if telling {
                self.top_by_shape.get(&shape).copied()
            } else {
                cur.nodes[k].parent.and_then(|p| self.of[p]).and_then(|was_in| self.top_by_place.get(&(was_in, shape)).copied())
            };
            hit = anywhere.and_then(|b| self.pick(b, size, &fits));
        }
        let d = &self.dirs[hit?];
        let (g, got) = (d.node, d.size.min(size));
        self.take(g);
        Some((g, got))
    }

    /// Rule 4: a gone file of this name and size, not taken (nor a folder above it).
    fn take_file(&mut self, name: &str, size: u64) -> Option<usize> {
        let g = self.files.get(&(name.to_lowercase(), size))?.iter().copied().find(|&g| self.free(g))?;
        self.take(g);
        Some(g)
    }

    /// Whether old node `g` is under the old counterpart of `n`.
    fn was_under(&self, g: usize, n: usize) -> bool {
        let Some(o) = self.of[n] else { return false };
        let mut up = self.old.nodes[g].parent;
        while let Some(u) = up {
            if u == o {
                return true;
            }
            up = self.old.nodes[u].parent;
        }
        false
    }

    /// Whether node `c` of the tree now is `n` or under it.
    fn is_under(&self, c: usize, n: usize) -> bool {
        let mut at = Some(c);
        while let Some(u) = at {
            if u == n {
                return true;
            }
            at = self.cur.nodes[u].parent;
        }
        false
    }

    /// Rule 5: of what the own files of `n`, a folder about to be reported, grew by, the bytes
    /// that are an amount gone from one other folder's own files. Asked once for a folder.
    fn own_files_moved(&mut self, n: usize) -> u64 {
        if !self.light || n == ROOT || self.matched[n] || self.inside[n] {
            return 0;
        }
        let now = own_files(self.cur, n);
        let grew = match self.of[n] {
            Some(o) => now.saturating_sub(own_files(self.old, o)),
            None => now,
        };
        if grew == 0 {
            return 0;
        }
        let lo = grew.saturating_sub(grew / 199 + 1);
        let hi = grew.saturating_add(grew / 199 + 1);
        let from = self.went.partition_point(|w| w.0 < lo);
        let hit = (from..self.went.len()).take_while(|&i| self.went[i].0 <= hi).find(|&i| {
            !self.went_used[i]
                && about(self.went[i].0, grew)
                && match self.went[i].1 {
                    // a gone top taken whole took its own files with it; and from outside `n`
                    Went::Gone(g) => !self.taken.contains(&g) && !self.was_under(g, n),
                    Went::Here(c) => !self.is_under(c, n),
                }
        });
        let Some(i) = hit else { return 0 };
        self.went_used[i] = true;
        self.went[i].0.min(grew)
    }
}


/// What changed inside `n`: its app, how many files are new or changed, and their main types.
fn explain(cur: &Tree, n: usize, since: SystemTime, facts: &Facts) -> Vec<String> {
    let mut why = Vec::new();
    if let Some(app) = facts.owner_of(&cur.path_of(n)) {
        why.push(format!("belongs to {}", app.name));
    }
    let mut count = 0u64;
    let mut by_type: HashMap<String, u64> = HashMap::new();
    let mut stack = vec![n];
    while let Some(k) = stack.pop() {
        let node = &cur.nodes[k];
        if node.is_dir {
            if k == n || !node.is_reparse_point() {
                stack.extend_from_slice(&node.children);
            }
        } else if node.modified.is_some_and(|m| m > since) {
            count += 1;
            *by_type.entry(node.extension()).or_default() += node.size;
        }
    }
    if count > 0 {
        let mut types: Vec<(String, u64)> = by_type.into_iter().collect();
        types.sort_by_key(|t| std::cmp::Reverse(t.1));
        let top: Vec<String> = types.iter().take(3).map(|(e, b)| format!("{} {}", if e.is_empty() { "no-extension".into() } else { format!(".{e}") }, format_size(*b))).collect();
        why.push(format!("{count} files new or changed since {}, mostly {}", month_year(since), top.join(", ")));
    }
    why
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_needs_a_day() {
        assert_eq!(slope(&[(0.0, 100.0)]), None);
        assert_eq!(slope(&[(0.0, 100.0), (3600.0, 200.0)]), None, "an hour isn't a rate");
        let r = slope(&[(0.0, 0.0), (DAY, 1000.0), (2.0 * DAY, 2000.0)]).unwrap();
        assert!((r - 1000.0).abs() < 1e-6);
        assert_eq!(signed(-(1 << 30)), "-1.0 GB");
    }

    #[test]
    fn grows_against_an_old_snapshot() {
        let mut dir = std::env::temp_dir().join(format!("sprawl-growth-{}", std::process::id()));
        let _cleanup_dir = crate::fixtures::Cleanup::isolate(&mut dir);
        let snaps = dir.join("snaps");
        let data = dir.join("data");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(data.join("steady")).unwrap();
        std::fs::create_dir_all(data.join("logs").join("app")).unwrap();
        std::fs::write(data.join("steady").join("a.bin"), vec![0u8; 1000]).unwrap();
        let old = sprawl_core::scan(&data, |_| {}).unwrap();
        let week_ago = SystemTime::now() - Duration::from_secs(8 * 86_400);
        history::prepare(&old, week_ago, true).save(&snaps, 1 << 30).unwrap();
        // the logs grow by 300 MB (sparse, so nothing is really written)
        let f = std::fs::File::create(data.join("logs").join("app").join("big.log")).unwrap();
        f.set_len(300 << 20).unwrap();
        drop(f);
        let cur = sprawl_core::scan(&data, |_| {}).unwrap();
        let g = growth(&cur, &snaps, &Facts::from_apps(Vec::new()), Some(10 << 30), SystemTime::now()).unwrap();
        assert!(g.change >= 300 << 20);
        assert_eq!(g.grew.len(), 1);
        assert_eq!(cur.nodes[g.grew[0].node].name, "app", "the folder that holds the growth, not its parent");
        assert!(g.grew[0].why.iter().any(|w| w.contains(".log")), "{:?}", g.grew[0].why);
        assert!(g.per_day.unwrap() > 0.0 && g.full_in_days.is_some());
        assert!(g.text(&cur).contains("What grew most"));
        // as a finding: information, from the history, with the why
        assert!(findings(&g, &cur, SystemTime::now()).is_empty(), "300 MB is under the 1 GB floor");
        let f = findings_over(&g, &cur, SystemTime::now(), 256 << 20);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].group(), crate::finding::Group::Know);
        assert!(f[0].title.starts_with("app grew by 300.0 MB in 8 days"), "{}", f[0].title);
        assert!(f[0].evidence[0].contains("then") && f[0].evidence.iter().any(|e| e.contains(".log")), "{:?}", f[0].evidence);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sparse file of `len` bytes (nothing is really written).
    fn sparse(path: &Path, len: u64) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(path).unwrap().set_len(len).unwrap();
    }

    /// The scan of `data` as History saved it 8 days ago, in `snaps`.
    fn baseline(data: &Path, snaps: &Path) {
        let old = sprawl_core::scan(data, |_| {}).unwrap();
        history::prepare(&old, SystemTime::now() - Duration::from_secs(8 * 86_400), true).save(snaps, 1 << 30).unwrap();
    }

    /// Astra R02: a removed sibling is part of the change. The old total is the snapshot's own,
    /// not the sum of what is still here, so 600 MB gone and 300 MB grown is -300 MB, not +300.
    #[test]
    fn a_removed_sibling_counts_in_the_change() {
        let mut dir = std::env::temp_dir().join(format!("sprawl-growth-gone-{}", std::process::id()));
        let _cleanup_dir = crate::fixtures::Cleanup::isolate(&mut dir);
        let (snaps, data) = (dir.join("snaps"), dir.join("data"));
        let _ = std::fs::remove_dir_all(&dir);
        sparse(&data.join("old").join("huge.bin"), 600 << 20);
        sparse(&data.join("work").join("logs").join("a.log"), 1000);
        sparse(&data.join("work").join("cache").join("c.bin"), 400 << 20);
        baseline(&data, &snaps);
        // `old` goes, `work\cache` goes, `work\logs` grows by 300 MB
        std::fs::remove_dir_all(data.join("old")).unwrap();
        std::fs::remove_dir_all(data.join("work").join("cache")).unwrap();
        sparse(&data.join("work").join("logs").join("big.log"), 300 << 20);
        let cur = sprawl_core::scan(&data, |_| {}).unwrap();
        let g = growth(&cur, &snaps, &Facts::from_apps(Vec::new()), Some(10 << 30), SystemTime::now()).unwrap();
        assert_eq!(g.change, (300i64 << 20) - (1000 << 20), "the real change");
        assert_eq!(g.gone, 1000 << 20, "what was in the removed folders");
        assert!(g.text(&cur).contains("no longer there"), "{}", g.text(&cur));
        // `work` shrank overall (its cache went), but the folder inside it that grew is named,
        // with its own real change
        assert_eq!(g.grew.len(), 1, "{:?}", g.grew);
        assert_eq!(cur.nodes[g.grew[0].node].name, "logs");
        assert_eq!(g.grew[0].delta, 300 << 20);
        // the History map still lays out only what is here
        let old = history::load(&history::earlier(&snaps, &cur.path_of(ROOT), SystemTime::now())[0]).unwrap();
        let then = history::then(&cur, &old);
        assert_eq!(then.laid[ROOT], 1000);
        assert_eq!(then.total(), (1000 << 20) + 1000);
        let work = cur.nodes[ROOT].children.iter().copied().find(|&c| cur.nodes[c].name == "work").unwrap();
        assert_eq!(then.old(work), Some((400 << 20) + 1000), "work's own old size, its cache included");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Fable: a folder moved inside the scanned root didn't grow. With the root's real total
    /// unchanged, the moved folder (new where it is now) is not a grower, so no alert names it.
    #[test]
    fn a_moved_folder_is_not_growth() {
        let mut dir = std::env::temp_dir().join(format!("sprawl-growth-moved-{}", std::process::id()));
        let _cleanup_dir = crate::fixtures::Cleanup::isolate(&mut dir);
        let (snaps, data) = (dir.join("snaps"), dir.join("data"));
        let _ = std::fs::remove_dir_all(&dir);
        sparse(&data.join("a").join("stuff").join("x.bin"), 600 << 20);
        sparse(&data.join("b").join("keep.txt"), 10);
        baseline(&data, &snaps);
        std::fs::rename(data.join("a").join("stuff"), data.join("b").join("moved")).unwrap();
        let cur = sprawl_core::scan(&data, |_| {}).unwrap();
        let g = growth(&cur, &snaps, &Facts::from_apps(Vec::new()), Some(10 << 30), SystemTime::now()).unwrap();
        assert_eq!(g.change, 0);
        assert_eq!(g.gone, 600 << 20, "the folder isn't where it was");
        assert!(g.grew.iter().all(|w| cur.nodes[w.node].name != "moved"), "{:?}", g.grew);
        assert!(findings_over(&g, &cur, SystemTime::now(), 256 << 20).iter().all(|f| !f.title.starts_with("moved")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The growth of `data` after `change`, from a baseline taken before it.
    fn grown_after(tag: &str, setup: &dyn Fn(&Path), change: &dyn Fn(&Path)) -> (Growth, Tree, std::path::PathBuf, crate::fixtures::Cleanup) {
        grown_with(tag, true, false, setup, change)
    }

    /// [`grown_after`] with the baseline saved whole or folders-only (`base_full`), and the
    /// tree now either the scan itself or, as the growth alert takes it, the folders-only
    /// snapshot the daily light scan saves, read back from History (`cur_light`).
    fn grown_with(tag: &str, base_full: bool, cur_light: bool, setup: &dyn Fn(&Path), change: &dyn Fn(&Path)) -> (Growth, Tree, std::path::PathBuf, crate::fixtures::Cleanup) {
        let mut dir = std::env::temp_dir().join(format!("sprawl-growth-{tag}-{}", std::process::id()));
        let cleanup = crate::fixtures::Cleanup::isolate(&mut dir);
        let (snaps, data) = (dir.join("snaps"), dir.join("data"));
        let _ = std::fs::remove_dir_all(&dir);
        setup(&data);
        let old = sprawl_core::scan(&data, |_| {}).unwrap();
        history::prepare(&old, SystemTime::now() - Duration::from_secs(8 * 86_400), base_full).save(&snaps, 1 << 30).unwrap();
        change(&data);
        let scanned = sprawl_core::scan(&data, |_| {}).unwrap();
        if !cur_light {
            return (growth(&scanned, &snaps, &Facts::from_apps(Vec::new()), Some(10 << 30), SystemTime::now()).unwrap(), scanned, dir, cleanup);
        }
        history::prepare(&scanned, SystemTime::now(), false).save(&snaps, 1 << 30).unwrap();
        let e = history::list(&snaps).into_iter().max_by_key(|e| e.taken).unwrap();
        let cur = history::load(&e).unwrap();
        assert!(history::folders_only(&cur));
        (growth(&cur, &snaps, &Facts::from_apps(Vec::new()), None, e.taken).unwrap(), cur, dir, cleanup)
    }

    fn names(g: &Growth, cur: &Tree) -> Vec<(String, i64)> {
        g.grew.iter().map(|w| (cur.nodes[w.node].name.clone(), w.delta >> 20)).collect()
    }

    /// Review round 2: D:\Games renamed Games2 against a folders-only baseline (the usual
    /// week-old one) is a rename, not "Games2 +700".
    #[test]
    fn a_rename_against_a_folders_only_baseline_is_not_growth() {
        for cur_light in [false, true] {
            let (g, cur, dir, _cleanup) = grown_with(
                &format!("light-rename-{cur_light}"),
                false,
                cur_light,
                &|d| {
                    sparse(&d.join("Games").join("g1.pak"), 400 << 20);
                    sparse(&d.join("Games").join("g2.pak"), 300 << 20);
                    sparse(&d.join("other").join("o.txt"), 10);
                },
                &|d| std::fs::rename(d.join("Games"), d.join("Games2")).unwrap(),
            );
            assert!(g.grew.is_empty(), "cur light {cur_light}: {:?}", names(&g, &cur));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Review round 2: renamed with a 1 MB edit is +1 MB, under the floor; not "+701".
    #[test]
    fn a_rename_with_an_edit_is_only_the_edit() {
        let (g, cur, dir, _cleanup) = grown_with(
            "light-rename-edit",
            false,
            false,
            &|d| sparse(&d.join("Games").join("g.pak"), 700 << 20),
            &|d| {
                std::fs::rename(d.join("Games"), d.join("Games2")).unwrap();
                sparse(&d.join("Games2").join("g.pak"), (700 << 20) + (1 << 20));
            },
        );
        assert!(g.grew.is_empty(), "{:?}", names(&g, &cur));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review round 2: loose files moved into `b`, against a folders-only baseline and with a
    /// folders-only tree now (the alert's daily light scan), are not "b +600".
    #[test]
    fn loose_files_moved_in_with_folders_only_scans_are_not_growth() {
        for (base_full, cur_light) in [(false, false), (false, true), (true, true)] {
            let (g, cur, dir, _cleanup) = grown_with(
                &format!("light-loose-{base_full}-{cur_light}"),
                base_full,
                cur_light,
                &|d| {
                    for i in 0..3 {
                        sparse(&d.join("a").join(format!("f{i}.bin")), 200 << 20);
                    }
                    sparse(&d.join("b").join("keep.txt"), 10);
                },
                &|d| {
                    for i in 0..3 {
                        std::fs::rename(d.join("a").join(format!("f{i}.bin")), d.join("b").join(format!("f{i}.bin"))).unwrap();
                    }
                },
            );
            assert!(g.grew.is_empty(), "base full {base_full}, cur light {cur_light}: {:?}", names(&g, &cur));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// With folders-only scans a new folder that matches nothing gone is still growth (the
    /// matching doesn't fall back to "the whole didn't grow").
    #[test]
    fn new_growth_shows_with_folders_only_scans() {
        let (g, cur, dir, _cleanup) = grown_with(
            "light-delete-new",
            false,
            true,
            &|d| {
                sparse(&d.join("temp").join("t.tmp"), 1000 << 20);
                sparse(&d.join("games").join("old").join("o.pak"), 10);
            },
            &|d| {
                std::fs::remove_dir_all(d.join("temp")).unwrap();
                sparse(&d.join("games").join("new game").join("g.pak"), 600 << 20);
            },
        );
        assert_eq!(names(&g, &cur), [("new game".to_string(), 600)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A tree held in memory: `files` are paths under the root ("a\b\f.bin") and their sizes.
    fn mem_tree(root: &Path, files: &[(String, u64)]) -> Tree {
        let mut nodes = vec![sprawl_core::Node { name: root.display().to_string(), is_dir: true, ..Default::default() }];
        let mut dirs: HashMap<String, usize> = HashMap::new();
        for (path, size) in files {
            let parts: Vec<&str> = path.split('\\').collect();
            let mut at = 0usize;
            let mut key = String::new();
            for part in &parts[..parts.len() - 1] {
                key.push('\\');
                key.push_str(part);
                at = *dirs.entry(key.clone()).or_insert_with(|| {
                    let d = nodes.len();
                    nodes.push(sprawl_core::Node { name: (*part).into(), is_dir: true, parent: Some(at), ..Default::default() });
                    nodes[at].children.push(d);
                    d
                });
            }
            let f = nodes.len();
            nodes.push(sprawl_core::Node { name: parts[parts.len() - 1].into(), size: *size, allocated: *size, files: 1, parent: Some(at), ..Default::default() });
            nodes[at].children.push(f);
        }
        let mut t = Tree { volumes: Vec::new(), root_path: root.to_path_buf(), nodes, errors: 0, method: sprawl_core::ScanMethod::Walk };
        t.compute_totals();
        t
    }

    /// `old` saved to History 8 days ago (whole or folders-only), and the growth of `cur` from
    /// it: as the scan (`cur_light` false) or saved folders-only and read back, as the growth
    /// alert reads the daily light scan. The time growth() took is returned too.
    fn grown_mem(tag: &str, old: &[(String, u64)], cur: &[(String, u64)], base_full: bool, cur_light: bool) -> (Growth, Tree, std::time::Duration) {
        let mut dir = std::env::temp_dir().join(format!("sprawl-growth-mem-{tag}-{}", std::process::id()));
        let _cleanup = crate::fixtures::Cleanup::isolate(&mut dir);
        let _ = std::fs::remove_dir_all(&dir);
        let (snaps, root) = (dir.join("snaps"), dir.join("root"));
        std::fs::create_dir_all(&root).unwrap();
        let old = mem_tree(&root, old);
        history::prepare(&old, SystemTime::now() - Duration::from_secs(8 * 86_400), base_full).save(&snaps, u64::MAX).unwrap();
        let mut cur = mem_tree(&root, cur);
        let mut when = SystemTime::now();
        if cur_light {
            history::prepare(&cur, when, false).save(&snaps, u64::MAX).unwrap();
            let e = history::list(&snaps).into_iter().max_by_key(|e| e.taken).unwrap();
            cur = history::load(&e).unwrap();
            when = e.taken;
        }
        let t0 = std::time::Instant::now();
        let g = growth(&cur, &snaps, &Facts::from_apps(Vec::new()), None, when).unwrap();
        let took = t0.elapsed();
        let _ = std::fs::remove_dir_all(&dir);
        (g, cur, took)
    }

    const MB: u64 = 1 << 20;

    /// Review round 4: a deleted game with many folders and a different new game, folders-only
    /// baseline. Some of the new game's folders are the sizes of the old one's, under other
    /// names: none is a move, and the new game is reported whole.
    #[test]
    fn a_different_new_game_is_growth_beside_a_deleted_one() {
        let leaves = |game: &str, prefix: &str| -> Vec<(String, u64)> { (0..300).map(|i| (format!("{game}\\{prefix}{i}\\d.pak"), (1 + i % 5) * MB)).collect() };
        let mut old = leaves("GameB", "b");
        old.push(("other\\o.txt".into(), 10));
        let mut cur = leaves("GameC", "c");
        cur.push(("other\\o.txt".into(), 10));
        let total: u64 = cur.iter().map(|f| f.1).sum::<u64>() - 10;
        for cur_light in [false, true] {
            let (g, cur_t, _) = grown_mem(&format!("other-game-{cur_light}"), &old, &cur, false, cur_light);
            assert_eq!(names(&g, &cur_t), [("GameC".to_string(), (total / MB) as i64)], "cur light {cur_light}");
            assert_eq!(g.grew[0].moved, 0);
        }
    }

    /// Review round 4 "game-update-in-place-plus-del": GameA's data grew 3 GB in place while
    /// GameB (3 GB in its data folder) was deleted, folders-only baseline. The update is growth.
    #[test]
    fn an_update_in_place_is_growth_beside_a_deleted_game() {
        let old = vec![("GameA\\data\\a.pak".to_string(), 1024 * MB), ("GameB\\data\\b.pak".to_string(), 3072 * MB), ("GameB\\bin\\b.exe".to_string(), MB)];
        let cur = vec![("GameA\\data\\a.pak".to_string(), 1024 * MB), ("GameA\\data\\a2.pak".to_string(), 3072 * MB)];
        for cur_light in [false, true] {
            let (g, cur_t, _) = grown_mem(&format!("update-{cur_light}"), &old, &cur, false, cur_light);
            assert_eq!(names(&g, &cur_t), [("data".to_string(), 3072)], "cur light {cur_light}");
        }
    }

    /// Review round 4 "other-game-same-size-bin": GameA's bin grew by exactly the size of the
    /// deleted GameB's bin, folders-only baseline: still growth (a gone folder's own files go
    /// only to a new folder of its name, or from a gone top's own files).
    #[test]
    fn a_bin_the_size_of_a_deleted_one_is_growth() {
        let old = vec![("GameA\\bin\\a.exe".to_string(), 10 * MB), ("GameB\\bin\\b.dll".to_string(), 700 * MB), ("GameB\\data\\b.pak".to_string(), 900 * MB)];
        let cur = vec![("GameA\\bin\\a.exe".to_string(), 10 * MB), ("GameA\\bin\\a2.dll".to_string(), 700 * MB)];
        let (g, cur_t, _) = grown_mem("same-bin", &old, &cur, false, false);
        assert_eq!(names(&g, &cur_t), [("bin".to_string(), 700)]);
    }

    /// Review round 5: a new GameC whose bin is about the size of the deleted GameB's bin,
    /// folders-only baseline: GameC\bin is inside a new folder, not moved into a place that
    /// existed, so GameC is growth whole.
    #[test]
    fn a_new_games_bin_like_a_deleted_ones_is_growth() {
        let old = vec![("GameB\\bin\\b.dll".to_string(), 700 * MB), ("GameB\\data\\b.pak".to_string(), 900 * MB), ("other\\o.txt".to_string(), 10)];
        let cur = vec![("GameC\\bin\\c.dll".to_string(), 701 * MB), ("other\\o.txt".to_string(), 10)];
        for cur_light in [false, true] {
            let (g, cur_t, _) = grown_mem(&format!("new-bin-{cur_light}"), &old, &cur, false, cur_light);
            assert_eq!(g.grew.len(), 1, "cur light {cur_light}: {:?}", names(&g, &cur_t));
            assert!(cur_t.path_of(g.grew[0].node).starts_with(cur_t.path_of(sprawl_core::ROOT).join("GameC")));
            assert_eq!((g.grew[0].delta >> 20, g.grew[0].moved), (701, 0), "cur light {cur_light}");
        }
    }

    /// Review round 5 "ue-paks-coincide": Unreal games share Content\Paks\pakchunk0-
    /// WindowsNoEditor.pak. A new GameC's, within 0.5% of a deleted GameB's, with a whole
    /// baseline, is not GameB's moved: GameC is reported whole.
    #[test]
    fn unreal_paks_of_two_games_are_not_one_moved() {
        let pak = "Content\\Paks\\pakchunk0-WindowsNoEditor.pak";
        let old = vec![(format!("GameB\\{pak}"), 5000 * MB), ("GameB\\Binaries\\b.exe".to_string(), 50 * MB), ("other\\o.txt".to_string(), 10)];
        let cur = vec![(format!("GameC\\{pak}"), 5010 * MB), ("other\\o.txt".to_string(), 10)];
        let (g, cur_t, _) = grown_mem("ue-paks", &old, &cur, true, false);
        assert_eq!(g.grew.len(), 1, "{:?}", names(&g, &cur_t));
        assert!(cur_t.path_of(g.grew[0].node).starts_with(cur_t.path_of(sprawl_core::ROOT).join("GameC")));
        assert_eq!((g.grew[0].delta >> 20, g.grew[0].moved), (5010, 0), "all of it growth");
    }

    /// Review round 4: files moved from Downloads into a new Videos\Show, with a folders-only
    /// baseline and a whole scan now (the Growth card's usual mode): a move, not "Show +600".
    #[test]
    fn files_moved_into_a_new_folder_with_a_folders_only_baseline() {
        let (g, cur, dir, _cleanup) = grown_with(
            "into-new",
            false,
            false,
            &|d| {
                for i in 0..3 {
                    sparse(&d.join("Downloads").join(format!("ep{i}.mkv")), 200 << 20);
                }
                sparse(&d.join("Downloads").join("keep.txt"), 10);
            },
            &|d| {
                for i in 0..3 {
                    sparse(&d.join("Videos").join("Show").join("x"), 0);
                    std::fs::rename(d.join("Downloads").join(format!("ep{i}.mkv")), d.join("Videos").join("Show").join(format!("ep{i}.mkv"))).unwrap();
                }
            },
        );
        assert_eq!(g.change, 0);
        assert!(g.grew.is_empty(), "{:?}", names(&g, &cur));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review round 4: matching is indexed, not every gone folder for every new one. 20,000
    /// folders renamed, 20,000 deleted and 20,000 new, whole and folders-only.
    #[test]
    fn matching_many_folders_is_quick() {
        let game = |name: &str, prefix: &str, salt: u64| -> Vec<(String, u64)> { (0..20_000u64).map(|i| (format!("{name}\\{prefix}{i}\\f.bin"), MB + (i * 7919 + salt) % (64 * MB))).collect() };
        let mut old = game("GameA", "a", 0);
        old.extend(game("GameB", "b", 13));
        let mut cur = game("GameA2", "a", 0);
        cur.extend(game("GameC", "c", 29));
        let limit = if cfg!(debug_assertions) { std::time::Duration::from_secs(20) } else { std::time::Duration::from_secs(5) };
        for base_full in [true, false] {
            let (g, cur_t, took) = grown_mem(&format!("many-{base_full}"), &old, &cur, base_full, false);
            eprintln!("growth() with 20,000 + 20,000 folders, base whole {base_full}: {took:?}");
            assert!(took < limit, "{took:?}");
            let grew = names(&g, &cur_t);
            assert_eq!(grew.len(), 1, "{grew:?}");
            assert_eq!(grew[0].0, "GameC", "the rename isn't growth; the new game is");
        }
        // review round 8: 60,000 folders of one size replaced in place. Every one is about the
        // size of every other, so each new folder used to look past all the gone ones already
        // taken (23 s in a release build)
        let same_size = |prefix: &str| -> Vec<(String, u64)> { (0..60_000u64).map(|i| (format!("Store\\{prefix}{i}\\f.bin"), MB)).collect() };
        for base_full in [true, false] {
            let (g, cur_t, took) = grown_mem(&format!("same-size-{base_full}"), &same_size("a"), &same_size("b"), base_full, false);
            eprintln!("growth() with 60,000 folders of one size replaced, base whole {base_full}: {took:?}");
            assert!(took < limit, "{took:?}");
            assert!(g.grew.is_empty(), "{:?}", names(&g, &cur_t));
        }
    }

    /// Every pair of snapshot kinds: (baseline whole, tree now folders-only).
    const ALL: [(bool, bool); 4] = [(true, false), (false, false), (false, true), (true, true)];

    fn list(v: &[(&str, u64)]) -> Vec<(String, u64)> {
        v.iter().map(|(a, b)| (a.to_string(), *b)).collect()
    }

    /// A Steam library of three games under `top`, about 100 GB, with two bystanders.
    fn library(top: &str) -> Vec<(String, u64)> {
        let mut v = Vec::new();
        for (game, chunks) in [("GameA", 40u64), ("GameB", 35), ("GameC", 25)] {
            for k in 0..chunks {
                v.push((format!("{top}\\steamapps\\common\\{game}\\data\\chunk{k}.pak"), 1000 * MB + k));
            }
            v.push((format!("{top}\\steamapps\\common\\{game}\\{game}.exe"), 50 * MB));
        }
        v.push((format!("{top}\\steamapps\\libraryfolders.vdf"), 1000));
        v.extend(list(&[("Docs\\d.txt", 10), ("Stuff\\s.txt", 10)]));
        v
    }

    /// Review round 7, P2-1: a library that one subfolder dominates (SteamLibrary\steamapps\
    /// common), renamed, moved into another folder or renamed in case only, is not growth in
    /// any pair of snapshot kinds. Before, the walk went down to `common` before any matching
    /// and reported it with the whole 100 GB.
    #[test]
    fn a_renamed_or_moved_library_is_not_growth() {
        for (tag, now) in [("rename", "SteamLib2"), ("move", "Stuff\\SteamLibrary"), ("case", "steamlibrary")] {
            for (base_full, cur_light) in ALL {
                let (g, cur, _) = grown_mem(&format!("lib-{tag}-{base_full}-{cur_light}"), &library("SteamLibrary"), &library(now), base_full, cur_light);
                assert!(g.grew.is_empty(), "{tag}, base full {base_full}, cur light {cur_light}: {:?}", names(&g, &cur));
                assert_eq!(g.change, 0, "{tag}");
            }
        }
    }

    /// A renamed library that also grew by 300 MB is the library, +300 MB: the folder that
    /// moved is one thing, and nothing inside it is named with its whole size.
    #[test]
    fn a_renamed_library_that_grew_is_named_itself() {
        let mut now = library("SteamLib2");
        now.push(("SteamLib2\\steamapps\\common\\GameA\\data\\patch.pak".into(), 300 * MB));
        for (base_full, cur_light) in [(false, false), (false, true), (true, true)] {
            let (g, cur, _) = grown_mem(&format!("lib-grew-{base_full}-{cur_light}"), &library("SteamLibrary"), &now, base_full, cur_light);
            assert_eq!(names(&g, &cur), [("SteamLib2".to_string(), 300)], "base full {base_full}, cur light {cur_light}");
            assert!(g.grew[0].moved > 100_000 * MB);
        }
    }

    /// Review round 8, R2-1: a library renamed or moved that also changed by more than 0.5%
    /// (a game installed, a game patched) is still that library: only what changed in it is
    /// named, in every pair of snapshot kinds. Before, with a folders-only scan, `common` was
    /// reported with the whole 100 GB.
    #[test]
    fn a_renamed_library_that_changed_names_only_the_change() {
        let old = library("SteamLibrary");
        let installed = |top: &str| {
            let mut v = library(top);
            v.push((format!("{top}\\steamapps\\common\\GameD\\d.pak"), 2000 * MB));
            v
        };
        let patched = |top: &str| {
            let mut v = library(top);
            let chunk = v.iter_mut().find(|f| f.0.ends_with("GameA\\data\\chunk0.pak")).unwrap();
            chunk.1 += 1500 * MB;
            v
        };
        for (tag, now, grew) in [
            ("install", installed("SteamLib2"), ("GameD", 2000)),
            ("patch", patched("SteamLib2"), ("data", 1500)),
            ("move-patch", patched("Stuff\\SteamLibrary"), ("data", 1500)),
        ] {
            for (base_full, cur_light) in ALL {
                let (g, cur, _) = grown_mem(&format!("lib-{tag}-{base_full}-{cur_light}"), &old, &now, base_full, cur_light);
                assert_eq!(names(&g, &cur), [(grew.0.to_string(), grew.1)], "{tag}, base full {base_full}, cur light {cur_light}");
                assert_eq!(g.grew[0].moved, 0, "{tag}: nothing moved into it, the library is where it was");
                assert_eq!(g.change >> 20, grew.1);
            }
        }
    }

    /// The guard on rule 8: a new library is the deleted one only when more than half of it is
    /// the same, place by place and byte for byte. Another library in the same layout (other
    /// games; or the same games in other sizes) is new, whole.
    #[test]
    fn a_different_library_is_not_the_deleted_one() {
        let old = library("SteamLibrary");
        let mut other: Vec<(String, u64)> = list(&[("Docs\\d.txt", 10), ("Stuff\\s.txt", 10)]);
        for (game, chunks) in [("GameX", 30u64), ("GameY", 55)] {
            other.extend((0..chunks).map(|k| (format!("NewLib\\steamapps\\common\\{game}\\data\\part{k}.bin"), 1000 * MB + k)));
        }
        // the same games, every data file 3% bigger: nothing in it is byte for byte the old one
        let resized: Vec<(String, u64)> = library("NewLib").into_iter().map(|(p, s)| if p.ends_with(".pak") { (p, s + s / 20) } else { (p, s) }).collect();
        for (tag, now) in [("other", other), ("resized", resized)] {
            let total = now.iter().filter(|f| f.0.starts_with("NewLib")).map(|f| f.1).sum::<u64>() >> 20;
            for (base_full, cur_light) in ALL {
                let (g, cur, _) = grown_mem(&format!("lib-{tag}-{base_full}-{cur_light}"), &old, &now, base_full, cur_light);
                let grew: i64 = g.grew.iter().map(|w| w.delta >> 20).sum();
                assert!(grew + 200 >= total as i64, "{tag}, base full {base_full}, cur light {cur_light}: all of it is growth, {:?} of {total}", names(&g, &cur));
                assert!(g.grew.iter().all(|w| w.moved <= 200 * MB && cur.path_of(w.node).starts_with(cur.path_of(ROOT).join("NewLib"))), "{:?}", names(&g, &cur));
            }
        }
    }

    /// Review round 9, R3-1: a library moved into a folder and patched, while that folder
    /// grows elsewhere too, so that no one subfolder holds most of the growth. The folder is
    /// named with its real growth; the library that came into it is not growth. Before, it
    /// read "Stuff +102,150 MB" in every pair of snapshot kinds.
    #[test]
    fn a_changed_library_moved_into_a_folder_is_not_that_folders_growth() {
        let mut old = library("SteamLibrary");
        old.push(("Stuff\\Other\\o.bin".into(), 100 * MB));
        let mut now = library("Stuff\\SteamLibrary");
        now.iter_mut().find(|f| f.0.ends_with("GameA\\data\\chunk0.pak")).unwrap().1 += 1000 * MB;
        now.extend(list(&[("Stuff\\Other\\o.bin", 100 * MB), ("Stuff\\Other\\new.bin", 1000 * MB)]));
        for (base_full, cur_light) in ALL {
            let (g, cur, _) = grown_mem(&format!("lib-into-{base_full}-{cur_light}"), &old, &now, base_full, cur_light);
            assert_eq!(names(&g, &cur), [("Stuff".to_string(), 2000)], "base full {base_full}, cur light {cur_light}");
            assert_eq!(g.grew[0].moved >> 20, 100_150, "the library, as it was, came in from outside");
        }
    }

    /// Review round 9, R3-2: with folders-only scans a patch in a game's big folder changes
    /// that folder's total, and that used to take the whole game out of what counts as
    /// unchanged. A library moved with two of its three games patched (three quarters of its
    /// bytes) is still that library; a game reinstalled in another folder 3 GB bigger is still
    /// that game. In every pair of snapshot kinds.
    #[test]
    fn a_moved_library_with_most_games_patched_names_only_the_patches() {
        let mut now = library("Stuff\\SteamLibrary");
        for f in now.iter_mut().filter(|f| f.0.ends_with("GameA\\data\\chunk0.pak") || f.0.ends_with("GameB\\data\\chunk0.pak")) {
            f.1 += 600 * MB;
        }
        let was: Vec<(String, u64)> = (0..30).map(|k| (format!("Games\\GameB\\data\\pak{k}.pak"), 1000 * MB + k)).chain([("Games2\\keep.txt".to_string(), 10)]).collect();
        let again: Vec<(String, u64)> = (0..33).map(|k| (format!("Games2\\GameB\\data\\pak{k}.pak"), 1000 * MB + k)).chain([("Games2\\keep.txt".to_string(), 10)]).collect();
        for (base_full, cur_light) in ALL {
            let (g, cur, _) = grown_mem(&format!("lib-two-{base_full}-{cur_light}"), &library("SteamLibrary"), &now, base_full, cur_light);
            assert_eq!(names(&g, &cur), [("common".to_string(), 1200)], "base full {base_full}, cur light {cur_light}");
            let (g, cur, _) = grown_mem(&format!("reinstall-{base_full}-{cur_light}"), &was, &again, base_full, cur_light);
            assert_eq!(names(&g, &cur), [("data".to_string(), 3000)], "reinstalled, base full {base_full}, cur light {cur_light}");
        }
    }

    /// The guards on rule 8 where a scan names no files. Another game with the same engine
    /// and the same folder names (`Engine\Binaries`, `Content\Paks`) is new, whole: its big
    /// folder is not within 3% of the deleted game's. So is one that shares only a chain of
    /// folders with a deleted game, however close in size. In every pair of snapshot kinds.
    #[test]
    fn another_game_with_the_same_folders_is_not_the_deleted_one() {
        let engine = |game: &str| -> Vec<(String, u64)> { (0..20).map(|k| (format!("Games\\{game}\\Engine\\Binaries\\e{k}.dll"), 100 * MB + k)).collect() };
        let mut old = engine("GameB");
        old.extend((0..30).map(|k| (format!("Games\\GameB\\Content\\Paks\\pak{k}.pak"), 1000 * MB + k)));
        old.push(("Games\\keep.txt".into(), 10));
        let mut now = engine("GameC");
        now.extend((0..28).map(|k| (format!("Games\\GameC\\Content\\Paks\\pak{k}.pak"), 1010 * MB + 3 * k)));
        now.push(("Games\\keep.txt".into(), 10));
        let chain_old = list(&[("GameB\\Content\\Paks\\b.pak", 5000 * MB), ("GameB\\Binaries\\b.exe", 50 * MB), ("other\\o.txt", 10)]);
        let chain_now = list(&[("GameC\\Content\\Paks\\c.pak", 5010 * MB), ("other\\o.txt", 10)]);
        for (base_full, cur_light) in ALL {
            let (g, cur, _) = grown_mem(&format!("same-engine-{base_full}-{cur_light}"), &old, &now, base_full, cur_light);
            // the engine's files, byte for byte the deleted game's, may count as moved; the
            // 28 GB of content is growth
            assert!(names(&g, &cur).iter().map(|w| w.1).sum::<i64>() >= 28_280, "base full {base_full}, cur light {cur_light}: {:?}", names(&g, &cur));
            assert!(g.grew.iter().all(|w| cur.path_of(w.node).starts_with(cur.path_of(ROOT).join("Games").join("GameC"))), "{:?}", names(&g, &cur));
            let (g, cur, _) = grown_mem(&format!("chain-{base_full}-{cur_light}"), &chain_old, &chain_now, base_full, cur_light);
            assert_eq!(names(&g, &cur).iter().map(|w| w.1).sum::<i64>(), 5010, "a chain, base full {base_full}, cur light {cur_light}: {:?}", names(&g, &cur));
        }
    }

    /// Rule 8 holds inside what it paired: a game renamed inside the renamed library is not
    /// growth either, and the patch in another game is all that is named.
    #[test]
    fn a_rename_inside_a_renamed_library_that_changed() {
        let mut now: Vec<(String, u64)> = library("SteamLib2").into_iter().map(|(p, s)| (p.replace("\\GameC\\", "\\GameC Remastered\\"), s)).collect();
        now.push(("SteamLib2\\steamapps\\common\\GameA\\data\\patch.pak".into(), 1500 * MB));
        for (base_full, cur_light) in ALL {
            let (g, cur, _) = grown_mem(&format!("lib-inner-{base_full}-{cur_light}"), &library("SteamLibrary"), &now, base_full, cur_light);
            assert_eq!(names(&g, &cur), [("data".to_string(), 1500)], "base full {base_full}, cur light {cur_light}");
        }
    }

    /// Review round 7, P2-2: a whole baseline against a folders-only tree (the alert's daily
    /// light scan after one scan in the app). 20 GB of loose files added to a folder that one
    /// subfolder dominates is named, as in the other three pairs; and with nothing changed,
    /// nothing is gone. Before, every folder's old size read as 0 here.
    #[test]
    fn growth_of_loose_files_shows_in_every_pair_of_snapshot_kinds() {
        let old = list(&[("Downloads\\Old\\big.bin", 100_000 * MB), ("Downloads\\a.iso", 1000 * MB), ("Docs\\d.txt", 10)]);
        let mut now = old.clone();
        now.push(("Downloads\\new.iso".into(), 20_000 * MB));
        for (base_full, cur_light) in ALL {
            let (g, cur, _) = grown_mem(&format!("loose-dom-{base_full}-{cur_light}"), &old, &now, base_full, cur_light);
            assert_eq!(names(&g, &cur), [("Downloads".to_string(), 20_000)], "base full {base_full}, cur light {cur_light}");
            assert_eq!((g.change >> 20, g.gone), (20_000, 0));
            let (g, cur, _) = grown_mem(&format!("same-{base_full}-{cur_light}"), &old, &old, base_full, cur_light);
            assert!(g.grew.is_empty(), "{:?}", names(&g, &cur));
            assert_eq!((g.change, g.gone), (0, 0), "nothing changed, base full {base_full}, cur light {cur_light}");
        }
    }

    /// Review round 7, P2-3: pagefile.sys 2 GB smaller and a new 2050 MB disk in VMs. The
    /// scanned root's own files are never where a folder's files "came from", so VMs is named
    /// in every pair of snapshot kinds.
    #[test]
    fn a_smaller_pagefile_does_not_hide_growth() {
        let old = list(&[("pagefile.sys", 8192 * MB), ("VMs\\disk.vhdx", 10_000 * MB), ("Docs\\d.txt", 10)]);
        let now = list(&[("pagefile.sys", 6144 * MB), ("VMs\\disk.vhdx", 10_000 * MB), ("VMs\\disk2.vhdx", 2050 * MB), ("Docs\\d.txt", 10)]);
        for (base_full, cur_light) in ALL {
            let (g, cur, _) = grown_mem(&format!("pagefile-vm-{base_full}-{cur_light}"), &old, &now, base_full, cur_light);
            assert_eq!(names(&g, &cur), [("VMs".to_string(), 2050)], "base full {base_full}, cur light {cur_light}");
            assert_eq!(g.grew[0].moved, 0);
        }
    }

    /// Review round 7, P2-3: after a big clean-up (2,000 folders shrank by assorted amounts)
    /// an app that grew over 300 subfolders, or a new folder of 300, is named with all of it.
    /// Before, each subfolder's files found a shrink of about their amount somewhere and the
    /// whole growth was called moved. Now only the reported folder's own files can be matched
    /// by amount, once.
    #[test]
    fn many_unrelated_shrinks_do_not_hide_growth() {
        let mut r = 0x9E37_79B9_7F4A_7C15u64;
        let mut amount = move || {
            let mut next = || {
                r ^= r << 13;
                r ^= r >> 7;
                r ^= r << 17;
                r
            };
            let b = 1u64 << (20 + next() % 10);
            b + next() % b
        };
        let (mut old, mut now) = (Vec::new(), Vec::new());
        for k in 0..2000 {
            old.push((format!("Win\\c{k}\\f.bin"), amount() + 5 * MB));
            now.push((format!("Win\\c{k}\\f.bin"), 5 * MB));
        }
        let (mut old_new, mut now_new) = (old.clone(), now.clone());
        let mut grew = 0;
        for k in 0..300 {
            let a = amount();
            grew += a;
            old.push((format!("App\\d{k}\\keep.bin"), MB));
            now.push((format!("App\\d{k}\\keep.bin"), MB));
            now.push((format!("App\\d{k}\\new.bin"), a));
            now_new.push((format!("App\\New\\d{k}\\new.bin"), a));
        }
        old_new.push(("App\\keep.txt".into(), 10));
        now_new.push(("App\\keep.txt".into(), 10));
        for (base_full, cur_light) in ALL {
            let (g, cur, _) = grown_mem(&format!("dense-{base_full}-{cur_light}"), &old, &now, base_full, cur_light);
            assert_eq!(names(&g, &cur), [("App".to_string(), (grew >> 20) as i64)], "base full {base_full}, cur light {cur_light}");
            let (g, cur, _) = grown_mem(&format!("dense-new-{base_full}-{cur_light}"), &old_new, &now_new, base_full, cur_light);
            assert_eq!(names(&g, &cur), [("New".to_string(), (grew >> 20) as i64)], "new, base full {base_full}, cur light {cur_light}");
        }
    }

    /// The netting that is left, by design (review round 7, P3-4): with a folders-only scan a
    /// new folder with no subfolders within 0.5% of a deleted one counts as that folder
    /// renamed, so only the difference is growth. With both scans whole the file names differ
    /// and the new game is growth.
    #[test]
    fn a_same_size_swap_nets_to_the_difference() {
        let old = list(&[("Games\\A\\a.pak", 50_000 * MB), ("Games\\GameB\\b.pak", 50_000 * MB), ("Docs\\d.txt", 10)]);
        let now = list(&[("Games\\A\\a.pak", 50_000 * MB), ("Games\\GameC\\c.pak", 50_100 * MB), ("Docs\\d.txt", 10)]);
        for (base_full, cur_light) in ALL {
            let (g, cur, _) = grown_mem(&format!("swap-{base_full}-{cur_light}"), &old, &now, base_full, cur_light);
            assert_eq!(g.change >> 20, 100);
            if base_full && !cur_light {
                assert_eq!(names(&g, &cur), [("GameC".to_string(), 50_100)]);
            } else {
                assert!(g.grew.is_empty(), "the 100 MB left is under the floor: {:?}", names(&g, &cur));
            }
        }
    }

    /// A move inside a folder takes nothing off the folder's number: Games\\A renamed A2 (3 GB)
    /// while ten small folders (2 GB together) are new in Games is "Games +2 GB". Before, the
    /// rename's 3 GB came off Games's real change of 2 GB and nothing was reported.
    #[test]
    fn a_rename_inside_a_folder_does_not_hide_its_growth() {
        let old = list(&[("Games\\A\\a.pak", 3000 * MB), ("Games\\keep.txt", 10), ("Docs\\d.txt", 10)]);
        let mut now = list(&[("Games\\A2\\a.pak", 3000 * MB), ("Games\\keep.txt", 10), ("Docs\\d.txt", 10)]);
        now.extend((0..10).map(|i| (format!("Games\\n{i}\\f{i}.bin"), 200 * MB)));
        for (base_full, cur_light) in ALL {
            let (g, cur, _) = grown_mem(&format!("inner-rename-{base_full}-{cur_light}"), &old, &now, base_full, cur_light);
            assert_eq!(names(&g, &cur), [("Games".to_string(), 2000)], "base full {base_full}, cur light {cur_light}");
            assert_eq!(g.grew[0].moved, 0, "nothing came from outside Games");
        }
    }

    /// 2,000 folders deleted in one place and 300 new ones in another, none with subfolders:
    /// with folders-only scans only their sizes could tell, and a size alone says "renamed"
    /// only in the same parent. All of the new folders is growth.
    #[test]
    fn many_deleted_folders_do_not_hide_new_ones_elsewhere() {
        let mut r = 0x1234_5678_9ABC_DEF1u64;
        let mut amount = move || {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            MB + r % (1024 * MB)
        };
        let mut old = list(&[("Win\\keep.txt", 10), ("App\\keep.txt", 10)]);
        let mut now = old.clone();
        old.extend((0..2000).map(|k| (format!("Win\\c{k}\\f.bin"), amount())));
        let mut grew = 0;
        for k in 0..300 {
            let a = amount();
            grew += a;
            now.push((format!("App\\d{k}\\new.bin"), a));
        }
        for (base_full, cur_light) in ALL {
            let (g, cur, _) = grown_mem(&format!("dense-gone-{base_full}-{cur_light}"), &old, &now, base_full, cur_light);
            assert_eq!(names(&g, &cur), [("App".to_string(), (grew >> 20) as i64)], "base full {base_full}, cur light {cur_light}");
            assert_eq!(g.grew[0].moved, 0);
        }
    }

    /// The modes a move is checked in: all of them.
    const MODES: [(bool, bool); 4] = ALL;

    /// Review round 3 "extract-from-pack": Games\Pack\Game1 moved to Games\Game1, then Pack
    /// (with Game2) deleted. The gone Pack doesn't match whole; its Game1 does. Not "Game1
    /// grew 600", in whole and folders-only scans.
    #[test]
    fn a_folder_taken_out_of_a_deleted_pack_is_not_growth() {
        for (base_full, cur_light) in MODES {
            let (g, cur, dir, _cleanup) = grown_with(
                &format!("pack-{base_full}-{cur_light}"),
                base_full,
                cur_light,
                &|d| {
                    sparse(&d.join("Games").join("Pack").join("Game1").join("g1.pak"), 600 << 20);
                    sparse(&d.join("Games").join("Pack").join("Game2").join("g2.pak"), 600 << 20);
                    sparse(&d.join("Games").join("other.txt"), 10);
                },
                &|d| {
                    std::fs::rename(d.join("Games").join("Pack").join("Game1"), d.join("Games").join("Game1")).unwrap();
                    std::fs::remove_dir_all(d.join("Games").join("Pack")).unwrap();
                },
            );
            assert_eq!(g.change >> 20, -600);
            assert!(g.grew.is_empty(), "base full {base_full}, cur light {cur_light}: {:?}", names(&g, &cur));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Review round 3 "loose-move-del-src": a's files moved into b, then the empty a deleted.
    #[test]
    fn loose_files_moved_out_of_a_deleted_folder_are_not_growth() {
        for (base_full, cur_light) in MODES {
            let (g, cur, dir, _cleanup) = grown_with(
                &format!("loose-del-{base_full}-{cur_light}"),
                base_full,
                cur_light,
                &|d| {
                    for i in 0..3 {
                        sparse(&d.join("a").join(format!("f{i}.bin")), 200 << 20);
                    }
                    sparse(&d.join("b").join("keep.txt"), 10);
                },
                &|d| {
                    for i in 0..3 {
                        std::fs::rename(d.join("a").join(format!("f{i}.bin")), d.join("b").join(format!("f{i}.bin"))).unwrap();
                    }
                    std::fs::remove_dir(d.join("a")).unwrap();
                },
            );
            assert_eq!(g.change, 0);
            assert!(g.grew.is_empty(), "base full {base_full}, cur light {cur_light}: {:?}", names(&g, &cur));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Review round 3: pagefile.sys 1 GB smaller and a new 600 MB game: the root's net change
    /// is under the floor, but the game is growth.
    #[test]
    fn growth_shows_under_a_root_that_shrank() {
        let (g, cur, dir, _cleanup) = grown_after(
            "pagefile",
            &|d| {
                sparse(&d.join("pagefile.sys"), 1000 << 20);
                sparse(&d.join("games").join("old").join("o.pak"), 10);
            },
            &|d| {
                sparse(&d.join("pagefile.sys"), 0);
                sparse(&d.join("games").join("new game").join("g.pak"), 600 << 20);
            },
        );
        assert_eq!(names(&g, &cur), [("new game".to_string(), 600)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review round 3: a 1 GB zip deleted from Downloads and a new game, against a folders-only
    /// baseline: the game is growth; and a few small changes beside it raise nothing.
    #[test]
    fn growth_shows_beside_a_deleted_download() {
        for cur_light in [false, true] {
            let (g, cur, dir, _cleanup) = grown_with(
                &format!("zip-{cur_light}"),
                false,
                cur_light,
                &|d| {
                    sparse(&d.join("Downloads").join("big.zip"), 1000 << 20);
                    sparse(&d.join("Downloads").join("note.txt"), 10);
                    sparse(&d.join("docs").join("a.doc"), 50 << 20);
                },
                &|d| {
                    std::fs::remove_file(d.join("Downloads").join("big.zip")).unwrap();
                    sparse(&d.join("Games").join("new game").join("g.pak"), 600 << 20);
                    sparse(&d.join("docs").join("b.doc"), 100 << 20);
                },
            );
            assert_eq!(names(&g, &cur), [("new game".to_string(), 600)], "cur light {cur_light}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Review round 2: a folder moved, and a copy of it made elsewhere: the move isn't growth,
    /// the copy is (a gone folder is offered once, not again as its files).
    #[test]
    fn a_moved_folder_and_its_copy() {
        let (g, cur, dir, _cleanup) = grown_after(
            "move-and-copy",
            &|d| {
                for i in 0..3 {
                    sparse(&d.join("Photos").join(format!("p{i}.jpg")), 200 << 20);
                }
                sparse(&d.join("Archive").join("a.txt"), 10);
                sparse(&d.join("Backup").join("b.txt"), 10);
            },
            &|d| {
                std::fs::rename(d.join("Photos"), d.join("Archive").join("Photos")).unwrap();
                for i in 0..3 {
                    sparse(&d.join("Backup").join("Photos copy").join(format!("p{i}.jpg")), 200 << 20);
                }
            },
        );
        assert_eq!(g.change >> 20, 600);
        assert_eq!(names(&g, &cur), [("Photos copy".to_string(), 600)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review: a 1 GB temp folder cleaned while a new 600 MB game folder appeared is real
    /// growth of the game, though the whole shrank.
    #[test]
    fn new_growth_shows_while_something_else_was_deleted() {
        let (g, cur, dir, _cleanup) = grown_after(
            "delete-new",
            &|d| {
                sparse(&d.join("temp").join("t.tmp"), 1000 << 20);
                sparse(&d.join("games").join("old").join("o.pak"), 10);
            },
            &|d| {
                std::fs::remove_dir_all(d.join("temp")).unwrap();
                sparse(&d.join("games").join("new game").join("g.pak"), 600 << 20);
            },
        );
        assert!(g.change < 0);
        let names: Vec<&str> = g.grew.iter().map(|w| cur.nodes[w.node].name.as_str()).collect();
        assert_eq!(names, ["new game"], "{:?}", g.grew);
        assert_eq!((g.grew[0].delta, g.grew[0].moved), (600 << 20, 0));
        assert_eq!(findings_over(&g, &cur, SystemTime::now(), 256 << 20).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review probe "loose-move": loose files moved into an existing folder didn't grow it.
    #[test]
    fn loose_files_moved_in_are_not_growth() {
        let (g, cur, dir, _cleanup) = grown_after(
            "loose-move",
            &|d| {
                for i in 0..3 {
                    sparse(&d.join("a").join(format!("f{i}.bin")), 200 << 20);
                }
                sparse(&d.join("b").join("keep.txt"), 10);
            },
            &|d| {
                for i in 0..3 {
                    std::fs::rename(d.join("a").join(format!("f{i}.bin")), d.join("b").join(format!("f{i}.bin"))).unwrap();
                }
            },
        );
        assert_eq!(g.change, 0);
        assert!(g.grew.is_empty(), "{:?}", g.grew.iter().map(|w| (&cur.nodes[w.node].name, w.delta)).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review probe "two-moved-in": two folders moved into an existing one didn't grow it.
    #[test]
    fn two_folders_moved_in_are_not_growth() {
        let (g, cur, dir, _cleanup) = grown_after(
            "two-moved",
            &|d| {
                sparse(&d.join("a").join("x").join("x.bin"), 300 << 20);
                sparse(&d.join("a").join("y").join("y.bin"), 300 << 20);
                sparse(&d.join("b").join("keep.txt"), 10);
            },
            &|d| {
                std::fs::rename(d.join("a").join("x"), d.join("b").join("x")).unwrap();
                std::fs::rename(d.join("a").join("y"), d.join("b").join("y")).unwrap();
            },
        );
        assert_eq!(g.change, 0);
        assert!(g.grew.is_empty(), "{:?}", g.grew.iter().map(|w| (&cur.nodes[w.node].name, w.delta)).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
