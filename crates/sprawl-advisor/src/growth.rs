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

/// What went since the baseline, for telling a move from growth. Every node under a gone
/// folder is a candidate, outermost first: a gone folder is matched whole when it can be, and
/// otherwise its subfolders and files are (a folder taken out of a pack that was then deleted,
/// files moved out of a folder that was then deleted). A node is taken at most once, and never
/// together with a folder above or below it, so nothing is offered twice (a moved folder and a
/// copy of it: the copy stays growth).
struct MovePool<'a> {
    cur: &'a Tree,
    old: &'a Tree,
    /// Each node of `cur`'s old counterpart.
    of: &'a [Option<usize>],
    /// Gone folders, outermost first: (old node, name in lower case).
    dirs: Vec<(usize, String)>,
    /// Gone files (the files of gone folders included), by (name in lower case, size).
    files: HashMap<(String, u64), Vec<usize>>,
    /// Amounts of folders' own files that went, when a scan names no files: a found folder's
    /// shrink (no node), or a gone folder's `<files>` total (its node).
    shrank: Vec<(Option<usize>, u64)>,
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
        let mut p = MovePool {
            cur,
            old,
            of,
            dirs: Vec::new(),
            files: HashMap::new(),
            shrank: Vec::new(),
            taken: Default::default(),
            under: Default::default(),
            tops: gone.iter().copied().collect(),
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
                        p.dirs.push((g, n.name.to_lowercase()));
                    }
                    next.extend_from_slice(&n.children);
                } else if n.name == FILES_HERE {
                    if light && n.size > 0 {
                        p.shrank.push((Some(g), n.size));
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
                        p.shrank.push((None, then - now));
                    }
                }
            }
        }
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

    /// The gone folder that new folder `k` is, moved or renamed: about its size, with the same
    /// subfolders and (when both scans name files) the same files; the outermost that fits.
    /// `same_name`: only one of its name.
    fn take_dir(&mut self, k: usize, same_name: bool) -> Option<u64> {
        let (cur, old) = (self.cur, self.old);
        let name = cur.nodes[k].name.to_lowercase();
        let subs = sub_names(cur, k);
        let files = (!self.light).then(|| file_names(cur, k));
        let g = self.dirs.iter().find(|(g, gname)| {
            (!same_name || *gname == name)
                && self.free(*g)
                && about(cur.nodes[k].size, old.nodes[*g].size)
                && sub_names(old, *g) == subs
                && files.as_ref().is_none_or(|f| *f == file_names(old, *g))
        })?.0;
        self.take(g);
        Some(old.nodes[g].size.min(cur.nodes[k].size))
    }

    /// A gone file of this name and size, not taken (nor a folder above it).
    fn take_file(&mut self, name: &str, size: u64) -> bool {
        let Some(list) = self.files.get(&(name.to_lowercase(), size)) else { return false };
        let Some(g) = list.iter().copied().find(|&g| self.free(g)) else { return false };
        self.take(g);
        true
    }

    /// An amount of own files that went, about `grew`.
    fn take_shrink(&mut self, grew: u64) -> Option<u64> {
        let at = self.shrank.iter().position(|&(g, s)| about(s, grew) && g.is_none_or(|g| self.free(g)))?;
        let (g, s) = self.shrank.swap_remove(at);
        if let Some(g) = g {
            self.take(g);
        }
        Some(s.min(grew))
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
                // a new folder's own files in a light tree: a gone folder's own files of about
                // the same total
                if !same_name && self.of[k].is_none() && node.parent.is_some_and(|p| self.of[p].is_none()) {
                    moved += self.take_shrink(node.size).unwrap_or(0);
                }
                continue;
            }
            match self.of[k] {
                None if node.is_dir => match self.take_dir(k, same_name) {
                    Some(b) => moved += b,
                    None => stack.extend_from_slice(&node.children),
                },
                None if !same_name => {
                    if self.take_file(&node.name, node.size) {
                        moved += node.size;
                    }
                }
                None => {}
                Some(o) if node.is_dir => {
                    // a light scan names no files: a folder's own files that grew by about
                    // what went from another folder's own files were moved, not made
                    if self.light && !same_name {
                        let grew = own_files(cur, k).saturating_sub(own_files(self.old, o));
                        if grew > 0 {
                            moved += self.take_shrink(grew).unwrap_or(0);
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
