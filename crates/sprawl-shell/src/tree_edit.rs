//! A scan brought up to date after a clean-up: each cleaned path read again goes into the tree
//! in place of what the tree had (or is taken out when it is gone), and every parent's totals
//! follow. Copied from the WinUI front end's `commands.rs` (`detach`, `replace_branch` and the
//! whole-tree part of `apply_rescans`), adapted for the port's scan representation.

use std::{collections::{BTreeMap, HashMap, HashSet}, path::{Path, PathBuf}};

use sprawl_core::{Tree, ROOT};

/// Compare reachable rows and their volume evidence before replacing a branch. The scanners
/// may enumerate the same children in different orders. A branch root keeps its existing name.
pub fn branch_matches(tree: &Tree, node: usize, path: &Path, sub: &Tree) -> bool {
    if !matching_volumes(tree, path, sub) {
        return false;
    }

    let mut pending = vec![(node, ROOT)];
    while let Some((a, b)) = pending.pop() {
        let (a, b) = (&tree.nodes[a], &sub.nodes[b]);
        if (a.is_dir, a.size, a.allocated, a.files, a.folders, a.modified, a.attributes, a.id, a.children.len())
            != (b.is_dir, b.size, b.allocated, b.files, b.folders, b.modified, b.attributes, b.id, b.children.len()) {
            return false;
        }
        let names_match = |a: usize, b: usize| tree.nodes[a].name == sub.nodes[b].name;
        if a.children.iter().copied().zip(b.children.iter().copied()).all(|(a, b)| names_match(a, b)) {
            pending.extend(a.children.iter().copied().zip(b.children.iter().copied()));
        } else {
            let (mut left, mut right) = (a.children.clone(), b.children.clone());
            left.sort_unstable_by(|&a, &b| tree.nodes[a].name.cmp(&tree.nodes[b].name));
            right.sort_unstable_by(|&a, &b| sub.nodes[a].name.cmp(&sub.nodes[b].name));
            for (a, b) in left.into_iter().zip(right) {
                if !names_match(a, b) {
                    return false;
                }
                pending.push((a, b));
            }
        }
    }
    true
}

fn matching_volumes(tree: &Tree, path: &Path, sub: &Tree) -> bool {
    let parts = |path: &Path| path.components().map(|p| p.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
    let normalized = |tree: &Tree| -> BTreeMap<_, _> {
        tree.volumes.iter().map(|(path, serial)| (parts(path), *serial)).collect()
    };
    let root = parts(path);
    let old = normalized(tree);
    let new = normalized(sub);
    let volume = |roots: &BTreeMap<Vec<String>, u64>, at: &[String]| {
        (0..=at.len()).rev().find_map(|len| roots.get(&at[..len]).copied())
            .filter(|&serial| serial != sprawl_core::UNKNOWN_VOLUME)
    };
    let descendants = old.keys().chain(new.keys()).filter(|parts| parts.starts_with(&root));
    std::iter::once(&root).chain(descendants).all(|at| volume(&old, at) == volume(&new, at))
}

/// Resolve a run of missing-path observations against the same tree. Build each visited
/// sibling index once. The caller can require the exact on-screen spelling.
pub fn gone_nodes<'a>(t: &Tree, paths: impl IntoIterator<Item = &'a Path>, exact: bool) -> (Vec<usize>, bool) {
    let mut parents = HashMap::new();
    let mut nodes = Vec::new();
    let mut uncertain = false;
    let lookup: fn(&Tree, &Path) -> Option<usize> = if exact { sprawl_advisor::history::find_path } else { sprawl_advisor::find_path };
    for path in paths {
        let indexed = path.parent().zip(path.file_name().and_then(|name| name.to_str())).and_then(|(parent, name)| {
            let siblings = parents.entry(parent).or_insert_with(|| lookup(t, parent).map(|n| {
                let mut by_name = HashMap::with_capacity(t.nodes[n].children.len());
                let mut spellings = HashSet::new();
                for &child in &t.nodes[n].children {
                    let name = &t.nodes[child].name;
                    if exact {
                        spellings.insert(name.to_lowercase());
                    }
                    by_name.entry(if exact { name.clone() } else { name.to_lowercase() }).or_insert(child);
                }
                (by_name, spellings)
            }));
            siblings.as_ref().map(|(names, spellings)| {
                if exact {
                    let node = names.get(name).copied();
                    uncertain |= node.is_none() && spellings.contains(&name.to_lowercase());
                    node
                } else {
                    names.get(&name.to_lowercase()).copied()
                }
            })
        });
        let node = indexed.unwrap_or_else(|| lookup(t, path).or_else(|| sprawl_advisor::find_path(t, path)));
        match node {
            Some(n) if n != ROOT && (!exact || t.path_of(n) == path) => nodes.push(n),
            Some(_) => uncertain = true,
            None => {}
        }
    }
    (nodes, uncertain)
}

/// Detach the topmost branches and visit each affected sibling list once. WinUI also keeps
/// allocation totals in a parallel array, updated by the same pass when supplied.
pub fn detach_many(t: &mut Tree, nodes: Vec<usize>, mut alloc: Option<&mut [u64]>) {
    if nodes.is_empty() {
        return;
    }
    let selected: HashSet<_> = nodes.into_iter().filter(|&n| n != ROOT).collect();
    let top: HashSet<_> = selected.iter().copied().filter(|&n| {
        !std::iter::successors(t.nodes[n].parent, |&p| t.nodes[p].parent).any(|p| selected.contains(&p))
    }).collect();
    let parents: HashSet<_> = top.iter().filter_map(|&n| t.nodes[n].parent).collect();
    for p in parents {
        t.nodes[p].children.retain(|c| !top.contains(c));
    }
    let mut stack = Vec::with_capacity(top.len());
    for n in top {
        let node = &t.nodes[n];
        let (size, files, folders) = (node.size, node.files, node.folders.saturating_add(u64::from(node.is_dir)));
        let own_alloc = alloc.as_ref().map_or(node.allocated, |a| a[n]);
        let mut parent = node.parent;
        while let Some(i) = parent {
            let node = &mut t.nodes[i];
            node.size = node.size.saturating_sub(size);
            node.files = node.files.saturating_sub(files);
            node.folders = node.folders.saturating_sub(folders);
            node.allocated = node.allocated.saturating_sub(own_alloc);
            if let Some(a) = alloc.as_deref_mut() {
                a[i] = a[i].saturating_sub(own_alloc);
            }
            parent = node.parent;
        }
        stack.push(n);
    }
    while let Some(i) = stack.pop() {
        let node = &mut t.nodes[i];
        stack.append(&mut node.children);
        node.is_dir = true;
        node.size = 0;
        node.allocated = 0;
        if let Some(a) = alloc.as_deref_mut() {
            a[i] = 0;
        }
    }
}

pub fn detach(t: &mut Tree, n: usize) {
    detach_many(t, vec![n], None);
}

/// Put `sub` (a fresh scan of node `n`'s path) in place of what the tree had below `n`: the old
/// branch is taken out, the new one added at the end, and the totals of every parent follow.
pub fn replace_branch(t: &mut Tree, n: usize, sub: &Tree) {
    detach_many(t, t.nodes[n].children.clone(), None);
    let new = &sub.nodes[ROOT];
    // what is left on n now (its own size, for a file) against what the scan found
    let d_size = new.size as i128 - t.nodes[n].size as i128;
    let d_alloc = new.allocated as i128 - t.nodes[n].allocated as i128;
    let d_files = new.files as i128 - t.nodes[n].files as i128;
    let d_folders = new.folders as i128 - t.nodes[n].folders as i128;
    let d_own_folder = i128::from(new.is_dir) - i128::from(t.nodes[n].is_dir);
    let add = |v: u64, d: i128| (v as i128 + d).max(0) as u64;
    let mut p = Some(n);
    while let Some(i) = p {
        let node = &mut t.nodes[i];
        node.size = add(node.size, d_size);
        node.allocated = add(node.allocated, d_alloc);
        node.files = add(node.files, d_files);
        node.folders = add(node.folders, d_folders + if i == n { 0 } else { d_own_folder });
        p = node.parent;
    }
    t.nodes[n].is_dir = new.is_dir;
    t.nodes[n].modified = new.modified;
    t.nodes[n].attributes = new.attributes;
    // and which file or folder it now is: a folder deleted and made again has a new id, and
    // the stale one would refuse every clean-up here until the next whole scan (Fable core
    // P3-8)
    t.nodes[n].id = new.id;
    // the scan's nodes after its root, renumbered to follow the tree's own
    let base = t.nodes.len();
    let map = |i: usize| if i == ROOT { n } else { base + i - 1 };
    for node in &sub.nodes[1..] {
        let mut k = node.clone();
        k.parent = k.parent.map(map);
        k.children = k.children.iter().map(|&c| map(c)).collect();
        t.nodes.push(k);
    }
    t.nodes[n].children = new.children.iter().map(|&c| map(c)).collect();
    // the fresh ids are on the volume the rescan found, not the one the old scan was on
    let at = t.path_of(n);
    t.replace_volumes(&at, &sub.volumes);
}

/// Reattach a path explicitly observed after an earlier patch removed it. The caller supplies
/// its exact live parent so a miss under a differently cased path cannot add a spurious node.
pub fn insert_branch(t: &mut Tree, parent: usize, name: &str, sub: &Tree) {
    let node = t.nodes.len();
    t.nodes.push(sprawl_core::Node { name: name.into(), parent: Some(parent), ..Default::default() });
    t.nodes[parent].children.push(node);
    replace_branch(t, node, sub);
}

/// After a clean-up: each path as it is now (a fresh scan of it, or None when it is gone) goes
/// into the whole scan `t` (never a filtered view of it: that is made again from this). True
/// when anything changed.
pub fn apply_rescans(t: &mut Tree, now: &[(PathBuf, Option<Tree>)]) -> bool {
    let mut changed = false;
    for batch in now.chunk_by(|(_, a), (_, b)| a.is_none() == b.is_none()) {
        if batch[0].1.is_none() {
            let (gone, _) = gone_nodes(t, batch.iter().map(|(path, _)| path.as_path()), false);
            changed |= !gone.is_empty();
            detach_many(t, gone, None);
        } else {
            for (path, sub) in batch {
                if let (Some(k), Some(sub)) = (sprawl_advisor::find_path(t, path), sub) {
                    replace_branch(t, k, sub);
                    changed = true;
                }
            }
        }
    }
    changed
}

/// Node `n` is still in the tree (not inside a branch taken out).
pub fn alive(t: &Tree, mut n: usize) -> bool {
    while let Some(p) = t.nodes.get(n).and_then(|x| x.parent) {
        if !t.nodes[p].children.contains(&n) {
            return false;
        }
        n = p;
    }
    n == ROOT
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprawl_core::Node;

    #[test]
    fn a_gone_batch_removes_each_branch_once_and_keeps_case_siblings() {
        let mut t = tree();
        t.nodes[3].name = "A.bin".into();
        let lower = t.path_of(2);
        let upper = t.path_of(3);
        let keep = t.path_of(4);
        let folder = t.path_of(1);
        let root = t.path_of(ROOT);
        let (gone, uncertain) = gone_nodes(&t, [upper.as_path(), upper.as_path(), root.as_path()], true);
        assert!(uncertain, "a root observation requires a fresh scan");
        let mut alloc: Vec<_> = t.nodes.iter().map(|n| n.allocated).collect();
        detach_many(&mut t, gone, Some(&mut alloc));
        assert!(sprawl_advisor::history::find_path(&t, &upper).is_none());
        assert!(sprawl_advisor::history::find_path(&t, &lower).is_some());
        assert_eq!(t.nodes[0].size, 150);
        assert_eq!(alloc[0], 150);
        assert!(apply_rescans(&mut t, &[(lower, None), (folder, None)]));
        assert_eq!(t.nodes[0].size, 50);
        assert!(sprawl_advisor::find_path(&t, &keep).is_some());
    }

    #[test]
    fn rereview_equivalence_detects_a_nested_volume_override_with_forward_slashes() {
        let mut whole = tree();
        let mut reread = whole.clone();
        let root = whole.path_of(ROOT);
        whole.volumes = vec![(root.clone(), 1), (PathBuf::from("C:/Fixture/cache"), 2)];
        reread.volumes = vec![(root.clone(), 1)];
        assert!(!branch_matches(&whole, ROOT, &root, &reread));
        reread.volumes.push((root.join("cache"), 2));
        assert!(branch_matches(&whole, ROOT, &root, &reread));
    }

    #[test]
    fn review57_replacing_a_file_with_a_folder_and_back_counts_the_folder_only_in_ancestors() {
        let mut t = tree();
        let mut sub = Tree { nodes: vec![node("a.bin", None, 0, true, vec![])], ..Tree::default() };
        replace_branch(&mut t, 2, &sub);
        assert_eq!((t.nodes[0].folders, t.nodes[1].folders, t.nodes[2].folders), (2, 1, 0));
        sub.nodes[0] = node("a.bin", None, 7, false, vec![]);
        replace_branch(&mut t, 2, &sub);
        assert_eq!((t.nodes[0].folders, t.nodes[1].folders, t.nodes[2].folders), (1, 0, 0));
    }

    fn node(name: &str, parent: Option<usize>, size: u64, is_dir: bool, children: Vec<usize>) -> Node {
        Node { name: name.into(), parent, size, allocated: size, is_dir, files: u64::from(!is_dir), children, ..Node::default() }
    }

    /// C:\Fixture with a folder `cache` (two files) and a file `keep.txt`.
    fn tree() -> Tree {
        let mut t = Tree { root_path: PathBuf::from(r"C:\Fixture"), ..Tree::default() };
        t.nodes = vec![
            node(r"C:\Fixture", None, 350, true, vec![1, 4]),
            node("cache", Some(0), 300, true, vec![2, 3]),
            node("a.bin", Some(1), 100, false, vec![]),
            node("b.bin", Some(1), 200, false, vec![]),
            node("keep.txt", Some(0), 50, false, vec![]),
        ];
        t.nodes[0].files = 3;
        t.nodes[0].folders = 1;
        t.nodes[1].files = 2;
        t
    }

    #[test]
    fn a_path_that_is_gone_comes_off_every_parent() {
        let mut t = tree();
        assert!(apply_rescans(&mut t, &[(PathBuf::from(r"C:\Fixture\cache"), None)]));
        assert_eq!(t.nodes[0].size, 50);
        assert_eq!(t.nodes[0].files, 1);
        assert_eq!(t.nodes[0].folders, 0);
        assert!(!alive(&t, 1) && !alive(&t, 2) && alive(&t, 4));
    }

    #[test]
    fn a_path_read_again_replaces_its_branch() {
        let mut t = tree();
        let mut sub = Tree { root_path: PathBuf::from(r"C:\Fixture\cache"), ..Tree::default() };
        sub.nodes = vec![node(r"C:\Fixture\cache", None, 200, true, vec![1]), node("b.bin", Some(0), 200, false, vec![])];
        sub.nodes[0].files = 1;
        assert!(apply_rescans(&mut t, &[(PathBuf::from(r"C:\Fixture\cache"), Some(sub))]));
        assert_eq!(t.nodes[0].size, 250, "the root lost what went");
        assert_eq!(t.nodes[1].size, 200);
        assert_eq!(t.nodes[0].files, 2);
        let kids: Vec<&str> = t.nodes[1].children.iter().map(|&c| t.nodes[c].name.as_str()).collect();
        assert_eq!(kids, ["b.bin"]);
    }

    #[test]
    fn a_path_not_in_the_tree_and_the_root_gone_change_nothing() {
        let mut t = tree();
        assert!(!apply_rescans(&mut t, &[(PathBuf::from(r"C:\Elsewhere"), None)]));
        assert!(!apply_rescans(&mut t, &[(PathBuf::from(r"C:\Fixture"), None)]));
        assert_eq!(t.nodes[0].size, 350);
    }
}
