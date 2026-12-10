//! Gives a fixture folder three earlier scans in History, for the History panel's pictures:
//!
//! ```text
//! cargo run -p sprawl-map --example seed_history -- <folder> <snapshots folder>
//! ```
//!
//! The folder is scanned once and three older states of it are made in memory (some top-level
//! folders smaller or bigger then, so the map has growth to colour), saved as History saves a
//! scan, taken 30, 14 and 3 days ago. The snapshots folder is the one History reads
//! (`<LOCALAPPDATA>\Sprawl\snapshots`); it must be inside a `target` folder, so a mistake never
//! writes into the user's own History. Nothing in the scanned folder is touched.

use std::time::{Duration, SystemTime};

use sprawl_core::{Tree, ROOT};

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(folder), Some(snaps)) = (args.next(), args.next()) else {
        eprintln!("usage: seed_history <folder> <snapshots folder>");
        std::process::exit(2);
    };
    let snaps = std::path::PathBuf::from(snaps);
    if !snaps.components().any(|c| c.as_os_str().eq_ignore_ascii_case("target")) {
        eprintln!("the snapshots folder must be inside a target folder: {}", snaps.display());
        std::process::exit(2);
    }
    let tree = sprawl_core::scan(std::path::Path::new(&folder), |_| {}).unwrap_or_else(|e| {
        eprintln!("{folder}: {e}");
        std::process::exit(1);
    });
    let now = SystemTime::now();
    // (days ago, how each top-level folder was then, by name: a factor of its files' sizes now)
    let states: [(u64, &[(&str, f64)]); 3] = [
        (30, &[("Videos", 0.35), ("Downloads", 1.6), ("node_modules", 0.4), ("Photos", 0.7), ("Games", 1.0)]),
        (14, &[("Videos", 0.6), ("Downloads", 1.3), ("node_modules", 0.7), ("Photos", 0.85), ("Games", 0.8)]),
        (3, &[("Videos", 0.9), ("Downloads", 1.1), ("node_modules", 0.95), ("Photos", 1.0), ("Games", 0.9)]),
    ];
    for (days, factors) in states {
        let old = then(&tree, factors);
        let taken = now - Duration::from_secs(days * 86_400);
        match sprawl_advisor::history::prepare(&old, taken, true).save(&snaps, 1 << 30) {
            Ok(_) => println!("saved the scan of {days} days ago"),
            Err(e) => {
                eprintln!("saving: {e}");
                std::process::exit(1);
            }
        }
    }
}

/// `tree` as it was when each named top-level folder's files were `factor` of their size now.
fn then(tree: &Tree, factors: &[(&str, f64)]) -> Tree {
    let mut t = tree.clone();
    for &c in &tree.nodes[ROOT].children {
        let Some(&(_, k)) = factors.iter().find(|(n, _)| *n == tree.nodes[c].name) else { continue };
        let mut stack = vec![c];
        while let Some(n) = stack.pop() {
            if t.nodes[n].is_dir {
                stack.extend(t.nodes[n].children.clone());
            } else {
                t.nodes[n].size = (t.nodes[n].size as f64 * k) as u64;
                t.nodes[n].allocated = (t.nodes[n].allocated as f64 * k) as u64;
            }
        }
    }
    // folders: the totals below them again, deepest first
    let mut order = Vec::with_capacity(t.nodes.len());
    let mut stack = vec![ROOT];
    while let Some(n) = stack.pop() {
        order.push(n);
        stack.extend(t.nodes[n].children.iter().copied());
    }
    for &n in order.iter().rev() {
        if t.nodes[n].is_dir {
            let (size, alloc) = t.nodes[n].children.iter().fold((0u64, 0u64), |(s, a), &k| (s + t.nodes[k].size, a + t.nodes[k].allocated));
            t.nodes[n].size = size;
            t.nodes[n].allocated = alloc;
        }
    }
    t
}
