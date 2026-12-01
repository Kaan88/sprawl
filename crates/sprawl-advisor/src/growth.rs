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
        let pairs = history::pairs(cur, &old);
        g.grew = growers(cur, &then, &old, &pairs, e.taken, facts);
    }
    Some(g)
}

/// The folders that grew most, each the one that holds the growth (not a parent that only
/// passes it on): at least 256 MB, at most 8. The growth is followed down by what is still
/// here (a folder that lost a big subfolder can still hold one that grew), but each folder's
/// number is its real change: its size then is its own in the old snapshot, what it held that
/// is gone now included, and 0 when it wasn't there.
///
/// What moved in from elsewhere in the scan isn't growth: bytes under a folder that are new
/// there and match, by name and size, something gone from elsewhere since the baseline (`gone`,
/// [`history::gone_items`]) are taken off its number. A folder moved or renamed, loose files
/// moved, several folders moved into one: none of them grew anything, and a folder left with
/// less than the floor once they are off isn't listed (nor alerted). A new folder whose bytes
/// match nothing gone is growth, whatever else was deleted meanwhile.
fn growers(cur: &Tree, then: &history::Then, old: &Tree, pairs: &(Vec<Option<usize>>, Vec<usize>), since: SystemTime, facts: &Facts) -> Vec<Grower> {
    let delta = |n: usize| cur.nodes[n].size as i64 - then.old(n).unwrap_or(0) as i64;
    let here = |n: usize| cur.nodes[n].size as i64 - then.laid[n] as i64;
    let min = 256i64 << 20;
    let mut out = Vec::new();
    let mut stack = vec![ROOT];
    while let Some(n) = stack.pop() {
        if !cur.nodes[n].is_dir {
            continue;
        }
        let d = here(n);
        // a child that holds most of it explains it better
        let big: Vec<usize> = cur.nodes[n].children.iter().copied().filter(|&c| cur.nodes[c].is_dir && here(c) >= min).collect();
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
    // the biggest first take what matches from the pool of what went; a folder of the same
    // name is matched before any other, in every grower, so a moved folder isn't taken by a
    // copy made of it elsewhere
    out.sort_by_key(|&n| std::cmp::Reverse(delta(n)));
    let mut pool = MovePool::new(cur, old, pairs);
    let mut moved: Vec<u64> = out.iter().map(|&n| pool.moved_in(n, true)).collect();
    for (k, &n) in out.iter().enumerate() {
        moved[k] += pool.moved_in(n, false);
    }
    let mut grew: Vec<Grower> = out
        .into_iter()
        .zip(moved)
        .filter_map(|(n, moved)| {
            let grown = delta(n) - moved as i64;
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

/// Sizes that differ by at most this part (1/200) are the same thing moved, give or take an
/// edit: a folder renamed with a file in it changed is still the folder, moved.
fn about(a: u64, b: u64) -> bool {
    a.abs_diff(b) <= a.max(b) / 200
}

/// The entries of a size-sorted bucket whose size is about `size` (see [`about`]).
fn window(bucket: &[(u64, usize)], size: u64) -> impl Iterator<Item = usize> + '_ {
    let lo = size.saturating_sub(size / 199 + 1);
    let hi = size.saturating_add(size / 199 + 1);
    let from = bucket.partition_point(|&(s, _)| s < lo);
    bucket[from..].iter().take_while(move |&&(s, _)| s <= hi).filter(move |&&(s, _)| about(s, size)).map(|&(_, e)| e)
}

/// A gone folder, as the pool offers it.
struct GoneDir {
    node: usize,
    size: u64,
    subs: Vec<String>,
    /// Its own files' names (None when a scan names no files).
    files: Option<Vec<String>>,
}

/// A gone or shrunk amount of a folder's own files, for scans that name no files.
struct Shrink {
    amount: u64,
    /// The gone `<files>` node (None: a folder still here whose own files shrank).
    node: Option<usize>,
    /// Its folder's name in lower case, and whether that folder is a gone top.
    owner: String,
    top: bool,
    used: bool,
}

/// What went since the baseline, for telling a move from growth.
///
/// - A new folder matches a gone one of about its size (1/200) with the same subfolders, and
///   the same files when both scans name them. Under any name only a gone folder's top (the
///   outermost gone node: a rename or a move of the whole); below the top only one of the same
///   name (a folder taken out of a pack that was then deleted).
/// - New files match gone files of the same name and size.
/// - When a scan holds folders only, a folder's own files that grew match an amount that went
///   from a folder's own files: a folder still here that shrank, a gone top's own files, or a
///   gone folder of the same name as the new folder.
///
/// A node is taken at most once, and never together with a folder above or below it, so
/// nothing is offered twice (a moved folder and a copy of it: the copy stays growth). The
/// folders are indexed once, by name and by subfolders, each bucket sorted by size.
struct MovePool<'a> {
    cur: &'a Tree,
    old: &'a Tree,
    /// Each node of `cur`'s old counterpart.
    of: &'a [Option<usize>],
    dirs: Vec<GoneDir>,
    /// Gone folders by name in lower case, and gone tops by their subfolders: (size, entry).
    by_name: HashMap<String, Vec<(u64, usize)>>,
    by_subs: HashMap<Vec<String>, Vec<(u64, usize)>>,
    /// Gone files (the files of gone folders included), by (name in lower case, size).
    files: HashMap<(String, u64), Vec<usize>>,
    /// Sorted by amount.
    shrank: Vec<Shrink>,
    /// The old nodes taken, and the old nodes with something taken under them.
    taken: std::collections::HashSet<usize>,
    under: std::collections::HashSet<usize>,
    /// The gone nodes (outermost) the candidates hang from.
    tops: std::collections::HashSet<usize>,
    /// One of the two scans holds folders only.
    light: bool,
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

/// The names of a folder's own files, in lower case, sorted (none in a light snapshot).
fn file_names(t: &Tree, n: usize) -> Vec<String> {
    let mut v: Vec<String> = t.nodes[n].children.iter().filter(|&&k| !t.nodes[k].is_dir && t.nodes[k].name != FILES_HERE).map(|&k| t.nodes[k].name.to_lowercase()).collect();
    v.sort();
    v
}

impl<'a> MovePool<'a> {
    fn new(cur: &'a Tree, old: &'a Tree, (of, gone): &'a (Vec<Option<usize>>, Vec<usize>)) -> Self {
        let light = history::folders_only(cur) || history::folders_only(old);
        let tops: std::collections::HashSet<usize> = gone.iter().copied().collect();
        let mut p = MovePool {
            cur,
            old,
            of,
            dirs: Vec::new(),
            by_name: HashMap::new(),
            by_subs: HashMap::new(),
            files: HashMap::new(),
            shrank: Vec::new(),
            taken: Default::default(),
            under: Default::default(),
            tops,
            light,
        };
        // breadth first, so a folder comes before what is in it
        let mut level: Vec<usize> = gone.clone();
        while !level.is_empty() {
            let mut next = Vec::new();
            for g in level {
                let n = &old.nodes[g];
                if n.is_dir {
                    if n.size > 0 {
                        let e = p.dirs.len();
                        let subs = sub_names(old, g);
                        let name = n.name.to_lowercase();
                        if p.tops.contains(&g) {
                            p.by_subs.entry(subs.clone()).or_default().push((n.size, e));
                        }
                        p.by_name.entry(name).or_default().push((n.size, e));
                        p.dirs.push(GoneDir { node: g, size: n.size, subs, files: (!light).then(|| file_names(old, g)) });
                    }
                    next.extend_from_slice(&n.children);
                } else if n.name == FILES_HERE {
                    if light && n.size > 0 {
                        let owner = n.parent.unwrap_or(g);
                        p.shrank.push(Shrink { amount: n.size, node: Some(g), owner: old.nodes[owner].name.to_lowercase(), top: p.tops.contains(&owner), used: false });
                    }
                } else if n.size > 0 {
                    p.files.entry((n.name.to_lowercase(), n.size)).or_default().push(g);
                }
            }
            level = next;
        }
        if light {
            for (c, o) in of.iter().enumerate().filter_map(|(c, o)| o.map(|o| (c, o))) {
                if cur.nodes[c].is_dir {
                    let (then, now) = (own_files(old, o), own_files(cur, c));
                    if then > now {
                        p.shrank.push(Shrink { amount: then - now, node: None, owner: String::new(), top: false, used: false });
                    }
                }
            }
        }
        for bucket in p.by_name.values_mut().chain(p.by_subs.values_mut()) {
            bucket.sort_unstable();
        }
        p.shrank.sort_by_key(|s| s.amount);
        p
    }

    /// Whether old node `g` may still be taken: neither it, a folder above it (up to its gone
    /// top), nor anything under it is.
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

    /// The gone folder that new folder `k` is, moved or renamed (see [`MovePool`]). `same_name`:
    /// the first pass, folders of the same name only.
    fn take_dir(&mut self, k: usize, same_name: bool) -> Option<u64> {
        let cur = self.cur;
        let size = cur.nodes[k].size;
        let subs = sub_names(cur, k);
        let files = (!self.light).then(|| file_names(cur, k));
        let fits = |d: &GoneDir| d.subs == subs && match (&d.files, &files) { (Some(a), Some(b)) => a == b, _ => true };
        // below a gone top, a folder of the same name only when the new one sits where a folder
        // already was: moved as a unit into a place that existed (a new game's Content\Paks is
        // not a deleted game's, though both hold pakchunk0-WindowsNoEditor.pak)
        let placed = cur.nodes[k].parent.is_some_and(|p| self.of[p].is_some());
        let named = self.by_name.get(&cur.nodes[k].name.to_lowercase());
        let mut hit = named.and_then(|b| {
            window(b, size).find(|&e| (placed || self.tops.contains(&self.dirs[e].node)) && fits(&self.dirs[e]) && self.free(self.dirs[e].node))
        });
        if hit.is_none() && !same_name {
            // under another name: a gone top only
            hit = self.by_subs.get(&subs).and_then(|b| window(b, size).find(|&e| fits(&self.dirs[e]) && self.free(self.dirs[e].node)));
        }
        let d = &self.dirs[hit?];
        let (g, got) = (d.node, d.size.min(size));
        self.take(g);
        Some(got)
    }

    /// A gone file of this name and size, not taken (nor a folder above it).
    fn take_file(&mut self, name: &str, size: u64) -> bool {
        let Some(list) = self.files.get(&(name.to_lowercase(), size)) else { return false };
        let Some(g) = list.iter().copied().find(|&g| self.free(g)) else { return false };
        self.take(g);
        true
    }

    /// An amount that went from a folder's own files, about `grew`, that a folder's own files
    /// may have come from: `new_name` is the name of a new folder (None: a folder still here).
    fn take_shrink(&mut self, grew: u64, new_name: Option<&str>) -> Option<u64> {
        let lo = grew.saturating_sub(grew / 199 + 1);
        let from = self.shrank.partition_point(|s| s.amount < lo);
        let at = (from..self.shrank.len()).take_while(|&i| self.shrank[i].amount <= grew.saturating_add(grew / 199 + 1)).find(|&i| {
            let s = &self.shrank[i];
            !s.used
                && about(s.amount, grew)
                && match s.node {
                    None => true,
                    Some(g) => (s.top || new_name.is_some_and(|n| n.to_lowercase() == s.owner)) && self.free(g),
                }
        })?;
        self.shrank[at].used = true;
        if let Some(g) = self.shrank[at].node {
            self.take(g);
        }
        Some(self.shrank[at].amount.min(grew))
    }

    /// The bytes under grower `n` that came from elsewhere in the scan. `same_name`: the first
    /// pass, folders of the same name only.
    fn moved_in(&mut self, n: usize, same_name: bool) -> u64 {
        let cur = self.cur;
        let mut moved = 0u64;
        let mut stack = vec![n];
        while let Some(k) = stack.pop() {
            let node = &cur.nodes[k];
            if !node.is_dir && node.name == FILES_HERE {
                continue;
            }
            match self.of[k] {
                None if node.is_dir => match self.take_dir(k, same_name) {
                    Some(b) => moved += b,
                    None => {
                        // a new folder's own files, where a scan names no files: from a
                        // folder's own files that went (review: Downloads into a new
                        // Videos\Show, with a folders-only baseline and a full scan now)
                        if self.light && !same_name {
                            let own = own_files(cur, k);
                            if own > 0 {
                                // a deleted folder's own files of the same name only into a
                                // place that existed, as for a folder (see take_dir)
                                let placed = node.parent.is_some_and(|p| self.of[p].is_some());
                                moved += self.take_shrink(own, placed.then_some(node.name.as_str())).unwrap_or(0);
                            }
                        }
                        stack.extend(node.children.iter().copied().filter(|&c| !(self.light && !cur.nodes[c].is_dir)));
                    }
                },
                None if !same_name => {
                    if self.take_file(&node.name, node.size) {
                        moved += node.size;
                    }
                }
                None => {}
                Some(o) if node.is_dir => {
                    // a light scan names no files: a folder's own files that grew by about
                    // what went from a folder's own files were moved, not made
                    if self.light && !same_name {
                        let grew = own_files(cur, k).saturating_sub(own_files(self.old, o));
                        if grew > 0 {
                            moved += self.take_shrink(grew, None).unwrap_or(0);
                        }
                    }
                    stack.extend_from_slice(&node.children);
                }
                Some(_) => {}
            }
        }
        moved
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
        let dir = std::env::temp_dir().join(format!("sprawl-growth-{}", std::process::id()));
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
        let dir = std::env::temp_dir().join(format!("sprawl-growth-gone-{}", std::process::id()));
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
        let dir = std::env::temp_dir().join(format!("sprawl-growth-moved-{}", std::process::id()));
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
    fn grown_after(tag: &str, setup: &dyn Fn(&Path), change: &dyn Fn(&Path)) -> (Growth, Tree, std::path::PathBuf) {
        grown_with(tag, true, false, setup, change)
    }

    /// [`grown_after`] with the baseline saved whole or folders-only (`base_full`), and the
    /// tree now either the scan itself or, as the growth alert takes it, the folders-only
    /// snapshot the daily light scan saves, read back from History (`cur_light`).
    fn grown_with(tag: &str, base_full: bool, cur_light: bool, setup: &dyn Fn(&Path), change: &dyn Fn(&Path)) -> (Growth, Tree, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("sprawl-growth-{tag}-{}", std::process::id()));
        let (snaps, data) = (dir.join("snaps"), dir.join("data"));
        let _ = std::fs::remove_dir_all(&dir);
        setup(&data);
        let old = sprawl_core::scan(&data, |_| {}).unwrap();
        history::prepare(&old, SystemTime::now() - Duration::from_secs(8 * 86_400), base_full).save(&snaps, 1 << 30).unwrap();
        change(&data);
        let scanned = sprawl_core::scan(&data, |_| {}).unwrap();
        if !cur_light {
            return (growth(&scanned, &snaps, &Facts::from_apps(Vec::new()), Some(10 << 30), SystemTime::now()).unwrap(), scanned, dir);
        }
        history::prepare(&scanned, SystemTime::now(), false).save(&snaps, 1 << 30).unwrap();
        let e = history::list(&snaps).into_iter().max_by_key(|e| e.taken).unwrap();
        let cur = history::load(&e).unwrap();
        assert!(history::folders_only(&cur));
        (growth(&cur, &snaps, &Facts::from_apps(Vec::new()), None, e.taken).unwrap(), cur, dir)
    }

    fn names(g: &Growth, cur: &Tree) -> Vec<(String, i64)> {
        g.grew.iter().map(|w| (cur.nodes[w.node].name.clone(), w.delta >> 20)).collect()
    }

    /// Review round 2: D:\Games renamed Games2 against a folders-only baseline (the usual
    /// week-old one) is a rename, not "Games2 +700".
    #[test]
    fn a_rename_against_a_folders_only_baseline_is_not_growth() {
        for cur_light in [false, true] {
            let (g, cur, dir) = grown_with(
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
        let (g, cur, dir) = grown_with(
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
            let (g, cur, dir) = grown_with(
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
        let (g, cur, dir) = grown_with(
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
        let dir = std::env::temp_dir().join(format!("sprawl-growth-mem-{tag}-{}", std::process::id()));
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
        let (g, cur, dir) = grown_with(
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
    }

    /// The modes a move is checked in: (baseline whole, tree now folders-only).
    const MODES: [(bool, bool); 3] = [(true, false), (false, false), (false, true)];

    /// Review round 3 "extract-from-pack": Games\Pack\Game1 moved to Games\Game1, then Pack
    /// (with Game2) deleted. The gone Pack doesn't match whole; its Game1 does. Not "Game1
    /// grew 600", in whole and folders-only scans.
    #[test]
    fn a_folder_taken_out_of_a_deleted_pack_is_not_growth() {
        for (base_full, cur_light) in MODES {
            let (g, cur, dir) = grown_with(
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
            let (g, cur, dir) = grown_with(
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
        let (g, cur, dir) = grown_after(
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
            let (g, cur, dir) = grown_with(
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
        let (g, cur, dir) = grown_after(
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
        let (g, cur, dir) = grown_after(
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
        let (g, cur, dir) = grown_after(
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
        let (g, cur, dir) = grown_after(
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
