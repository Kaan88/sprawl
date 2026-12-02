//! A compact copy of a scan for history and diffs.
//!
//! Layout: `DTSN`, a little-endian u32 version, then one zstd frame holding:
//!
//! * a header: node count, root path, scan method, scan time, unreadable count;
//! * the name table: every distinct name once, in first-seen order;
//! * columns, each one value per node, as LEB128 varints:
//!   name index, parent distance (`i - parent`; children always come after their parent),
//!   flags (`attributes << 1 | is_dir`), and for files (and empty folders) size,
//!   `allocated - size` (zig-zag) and the modification time in seconds since 1601 as a
//!   zig-zag delta from the previous node's.
//!
//! Folder totals aren't stored: [`read`] adds them up again. Times keep one-second precision.
//! Columns compress much better than rows because neighbouring values look alike.
//!
//! Version 2 adds a kind byte after the version, and for a delta the file name of the
//! snapshot it continues. A delta's frame holds the new tree's header and then one op per
//! node: the same node as in the base (copied), one of its fields changed, a new node, or a
//! run of nodes the base had and the new tree doesn't. Both sides are put in one canonical
//! order first ([`canonical`]: depth first, every folder's children by name), so a tree
//! rebuilt from a keyframe and its deltas is node for node the tree a whole snapshot gives.
//! Version 1 files are whole snapshots and still load; they serve as keyframes.
//!
//! [`encode`] writes only what [`decode`] takes back, so a saved scan always loads again: names
//! go through `csv::plausible_name` (a History tree must be projectable onto a live one) and
//! the sizes of a whole tree add up to at most [`MAX_SIZE`], which is what the reader's own
//! arithmetic allows.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sprawl_core::{Node, ScanMethod, Tree, ROOT};

const MAGIC: &[u8; 4] = b"DTSN";
/// Current format. Version 1 files (whole snapshots written before deltas) still load.
const VERSION: u32 = 2;
/// The version of a whole snapshot written before deltas: no kind byte, no base name.
const VERSION_WHOLE: u32 = 1;
/// The kinds a version 2 file can be.
const WHOLE: u8 = 0;
const DELTA: u8 = 1;
/// The longest base file name a delta names.
const MAX_BASE: usize = 256;
/// How deep [`encode_delta`] will follow a tree: deeper falls back to a keyframe.
const MAX_DEPTH: u32 = 512;
pub const MAX_FILE: u64 = 512 << 20;
const MAX_BODY: usize = 512 << 20;
const MAX_HEAP: usize = 1024 << 20;
/// The largest total a snapshot can hold. [`decode`] works in `i64` for the allocated-size
/// delta and refuses a tree that adds up past this, so [`encode`] clamps to it rather than
/// write a file that never loads (review P3-7).
pub const MAX_SIZE: u64 = i64::MAX as u64;
/// Seconds from 1601-01-01 to 1970-01-01.
const EPOCH_1601: i64 = 11_644_473_600;

pub struct Meta {
    pub root_path: PathBuf,
    pub method: ScanMethod,
    /// When the scan finished.
    pub taken: SystemTime,
    pub nodes: usize,
}

fn put(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn zig(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

fn unzig(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}

fn secs(t: Option<SystemTime>) -> i64 {
    match t {
        None => 0,
        Some(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64 + EPOCH_1601,
            Err(e) => (EPOCH_1601 - e.duration().as_secs() as i64).max(1),
        },
    }
}

fn from_secs(s: i64) -> Option<SystemTime> {
    if s <= 0 {
        return None;
    }
    let u = s - EPOCH_1601;
    if u >= 0 {
        UNIX_EPOCH.checked_add(Duration::from_secs(u as u64))
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs((-u) as u64))
    }
}

fn method_code(m: ScanMethod) -> u8 {
    match m {
        ScanMethod::Mft => 1,
        ScanMethod::Csv => 2,
        ScanMethod::Walk => 0,
    }
}

/// Does this node carry its own size (files, and folders with nothing below them)?
fn leaf(n: &Node) -> bool {
    !n.is_dir || n.children.is_empty()
}

/// Nodes whose name isn't one path component and so isn't held to the name rule: the root
/// (a whole path), the drives under a `Multiple` tree, and the pseudo-file [`folders_only`]
/// adds (no Windows name can look like it).
fn exempt_name(root_path: &std::path::Path, i: usize, n: &Node) -> bool {
    i == 0
        || n.name == FILES_HERE
        || (root_path == std::path::Path::new(sprawl_core::MULTIPLE) && n.parent == Some(0) && std::path::Path::new(&n.name).is_absolute())
}

/// Longest name [`decode`] takes for one path component. A Windows name is at most 255 UTF-16
/// units; a path out of a CSV import is only as sane as the file it came from.
const MAX_NAME: usize = 1024;

/// A name [`decode`] will take back. A scan can hold names Windows itself won't resolve - a
/// trailing dot or space, a wildcard, a control character, something far too long - and a
/// snapshot holding one would never load, so each refused character is written as `_`, the
/// rest is cut to [`MAX_NAME`] and trailing dots and spaces are dropped. Two such names in one
/// folder can come out alike; only History's own display shows it, and neither name could be
/// projected onto a live tree anyway (review P3-7).
fn storable_name(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| if (c as u32) < 0x20 || matches!(c, '\\' | '/' | ':' | '*' | '?' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    if s.len() > MAX_NAME {
        let mut cut = MAX_NAME;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
    }
    if s.is_empty() {
        s.push('_');
    }
    debug_assert!(sprawl_core::csv::plausible_name(&s) && s.len() <= MAX_NAME);
    s
}

/// The uncompressed body (exposed for measuring).
pub fn encode(tree: &Tree, taken: SystemTime) -> Vec<u8> {
    let mut out = Vec::with_capacity(tree.nodes.len() * 12);
    put(&mut out, tree.nodes.len() as u64);
    let root = tree.root_path.to_string_lossy();
    put(&mut out, root.len() as u64);
    out.extend_from_slice(root.as_bytes());
    out.push(method_code(tree.method));
    put(&mut out, secs(Some(taken)) as u64);
    put(&mut out, tree.errors);

    // the few names the reader's rule refuses, written in a form it takes
    let fixed: HashMap<usize, String> = tree
        .nodes
        .iter()
        .enumerate()
        .filter(|&(i, n)| !exempt_name(&tree.root_path, i, n) && (n.name.len() > MAX_NAME || !sprawl_core::csv::plausible_name(&n.name)))
        .map(|(i, n)| (i, storable_name(&n.name)))
        .collect();
    let mut index: HashMap<&str, u64> = HashMap::new();
    let mut names: Vec<&str> = Vec::new();
    let ids: Vec<u64> = tree
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let name = fixed.get(&i).map_or(n.name.as_str(), String::as_str);
            *index.entry(name).or_insert_with(|| {
                names.push(name);
                names.len() as u64 - 1
            })
        })
        .collect();
    put(&mut out, names.len() as u64);
    for s in &names {
        put(&mut out, s.len() as u64);
        out.extend_from_slice(s.as_bytes());
    }
    for &id in &ids {
        put(&mut out, id);
    }
    for (i, n) in tree.nodes.iter().enumerate() {
        put(&mut out, n.parent.map_or(0, |p| (i - p) as u64));
    }
    for n in &tree.nodes {
        put(&mut out, (u64::from(n.attributes) << 1) | u64::from(n.is_dir));
    }
    // Sizes are clamped so the whole tree adds up to at most MAX_SIZE: a single absurd size
    // from a damaged scan must not save a snapshot the reader then refuses (review P3-7).
    let mut left = MAX_SIZE;
    for n in tree.nodes.iter().filter(|n| leaf(n)) {
        let size = n.size.min(left);
        left -= size;
        put(&mut out, size);
    }
    let (mut left, mut left_alloc) = (MAX_SIZE, MAX_SIZE);
    for n in tree.nodes.iter().filter(|n| leaf(n)) {
        let size = n.size.min(left);
        left -= size;
        let allocated = n.allocated.min(left_alloc);
        left_alloc -= allocated;
        put(&mut out, zig(allocated as i64 - size as i64));
    }
    let mut prev = 0i64;
    for n in &tree.nodes {
        let s = secs(n.modified);
        put(&mut out, zig(s - prev));
        prev = s;
    }
    out
}

/// The same tree with one fixed order: depth first, every folder's children by name (file
/// before folder when the two names are equal). Keyframes are written in it and a rebuilt
/// delta comes out in it, so the same scan is the same tree whichever way it was stored, and
/// two snapshots of one root line up node by node for the diff.
///
/// Nodes that can't be reached from the root (which a scan never makes) leave the tree as it
/// is: better a larger keyframe than a tree missing nodes.
pub fn canonical(t: &Tree) -> Tree {
    if t.nodes.is_empty() { return t.clone(); }
    let mut nodes: Vec<Node> = Vec::with_capacity(t.nodes.len());
    let mut map = vec![usize::MAX; t.nodes.len()];
    let mut stack: Vec<(usize, Option<usize>)> = vec![(ROOT, None)];
    while let Some((old, parent)) = stack.pop() {
        if old >= t.nodes.len() || map[old] != usize::MAX { continue; }
        let new = nodes.len();
        map[old] = new;
        let mut node = t.nodes[old].clone();
        node.parent = parent;
        node.children.clear();
        nodes.push(node);
        if let Some(p) = parent { nodes[p].children.push(new); }
        let mut kids = t.nodes[old].children.clone();
        kids.sort_by(|&a, &b| t.nodes[a].name.cmp(&t.nodes[b].name).then(t.nodes[a].is_dir.cmp(&t.nodes[b].is_dir)));
        for k in kids.into_iter().rev() {
            if k < t.nodes.len() && map[k] == usize::MAX { stack.push((k, Some(new))); }
        }
    }
    if nodes.len() != t.nodes.len() { return t.clone(); }
    Tree { volumes: t.volumes.clone(), root_path: t.root_path.clone(), nodes, errors: t.errors, method: t.method }
}

/// A whole snapshot's body in [`canonical`] order: what History writes for a keyframe, so a
/// delta chain rebuilt from it matches a whole snapshot of the same scan node for node.
pub fn encode_ordered(tree: &Tree, taken: SystemTime) -> Vec<u8> {
    encode(&canonical(tree), taken)
}

fn write_head(w: &mut impl Write, kind: u8) -> io::Result<()> {
    w.write_all(MAGIC)?;
    w.write_all(&VERSION.to_le_bytes())?;
    w.write_all(&[kind])
}

fn compress(body: &[u8], level: i32, w: &mut impl Write) -> io::Result<()> {
    let mut z = zstd::stream::Encoder::new(w, level)?;
    z.multithread(std::thread::available_parallelism().map_or(1, |n| n.get() as u32))?;
    z.write_all(body)?;
    z.finish()?;
    Ok(())
}

/// Write a snapshot. `level` is the zstd level (3 is fast, 19 is small).
pub fn write(tree: &Tree, taken: SystemTime, level: i32, w: &mut impl Write) -> io::Result<()> {
    write_body(&encode(tree, taken), level, w)
}

/// Compress and write a body made by [`encode`] (so encoding can happen on one thread and the
/// slower compression on another).
pub fn write_body(body: &[u8], level: i32, w: &mut impl Write) -> io::Result<()> {
    if body.len() > MAX_BODY { return Err(io::Error::new(io::ErrorKind::InvalidData, "snapshot exceeds the supported body size")); }
    write_head(w, WHOLE)?;
    compress(body, level, w)
}

/// Compress and write a delta made by [`encode_delta`], naming the file it continues.
pub fn write_delta_body(body: &[u8], base: &str, level: i32, w: &mut impl Write) -> io::Result<()> {
    if body.len() > MAX_BODY { return Err(io::Error::new(io::ErrorKind::InvalidData, "snapshot exceeds the supported body size")); }
    if base.is_empty() || base.len() > MAX_BASE || !base.is_ascii() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a snapshot file name"));
    }
    write_head(w, DELTA)?;
    w.write_all(&(base.len() as u16).to_le_bytes())?;
    w.write_all(base.as_bytes())?;
    compress(body, level, w)
}

struct Cursor<'a> {
    b: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn bad() -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, "snapshot is damaged")
    }

    fn get(&mut self) -> io::Result<u64> {
        let mut v = 0u64;
        let mut shift = 0;
        loop {
            let b = *self.b.get(self.at).ok_or_else(Self::bad)?;
            self.at += 1;
            if shift > 63 || shift == 63 && b & 0xfe != 0 {
                return Err(Self::bad());
            }
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
            shift += 7;
        }
    }

    fn bytes(&mut self, n: usize) -> io::Result<&[u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.b.len()).ok_or_else(Self::bad)?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }

    fn string(&mut self) -> io::Result<String> {
        let n = self.get()? as usize;
        if n > 128 << 10 { return Err(Self::bad()); }
        String::from_utf8(self.bytes(n)?.to_vec()).map_err(|_| Self::bad())
    }
}

/// A snapshot file opened only as far as its header.
pub struct Opened {
    /// A delta (its tree is its base plus changes) rather than a whole tree.
    pub delta: bool,
    /// The file a delta continues, from inside the delta itself.
    pub base: Option<String>,
    /// The decompressed frame.
    pub body: Vec<u8>,
}

/// Read just the header: the magic, the version, and for a delta the file it continues. Cheap
/// enough for listing (no frame is decompressed).
pub fn read_header(r: &mut impl Read) -> io::Result<(bool, Option<String>)> {
    let mut head = [0u8; 8];
    r.read_exact(&mut head)?;
    if &head[..4] != MAGIC {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not a Sprawl snapshot"));
    }
    let version = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    match version {
        VERSION_WHOLE => Ok((false, None)),
        VERSION => {
            let mut kind = [0u8; 1];
            r.read_exact(&mut kind)?;
            match kind[0] {
                WHOLE => Ok((false, None)),
                DELTA => {
                    let mut len = [0u8; 2];
                    r.read_exact(&mut len)?;
                    let n = usize::from(u16::from_le_bytes(len));
                    if n == 0 || n > MAX_BASE { return Err(Cursor::bad()); }
                    let mut name = vec![0u8; n];
                    r.read_exact(&mut name)?;
                    Ok((true, Some(String::from_utf8(name).map_err(|_| Cursor::bad())?)))
                }
                _ => Err(Cursor::bad()),
            }
        }
        // not damage: a later Sprawl wrote it (History never deletes a file on this account)
        v => Err(io::Error::new(io::ErrorKind::Unsupported, format!("snapshot version {v} isn't supported"))),
    }
}

/// Open a snapshot of either kind, keeping the frame for [`decode`] or [`decode_delta`].
pub fn open(r: &mut impl Read) -> io::Result<Opened> {
    let (delta, base) = read_header(r)?;
    if delta != base.is_some() { return Err(Cursor::bad()); }
    let body = read_body(r, MAX_BODY)?;
    Ok(Opened { delta, base, body })
}

fn read_body(r: &mut impl Read, body_limit: usize) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    let mut decoder = zstd::stream::Decoder::new(r.take(MAX_FILE + 1))?;
    decoder.window_log_max(27)?;
    decoder.take(body_limit as u64 + 1).read_to_end(&mut body)?;
    if body.len() > body_limit { return Err(Cursor::bad()); }
    Ok(body)
}

/// Read a whole snapshot back into a tree (with folder totals) and its metadata. A delta needs
/// [`decode_delta`] and its base.
pub fn read(r: &mut impl Read) -> io::Result<(Tree, Meta)> {
    read_limited(r, MAX_BODY)
}

fn read_limited(r: &mut impl Read, body_limit: usize) -> io::Result<(Tree, Meta)> {
    let (delta, _) = read_header(r)?;
    if delta { return Err(io::Error::new(io::ErrorKind::InvalidData, "a delta needs the snapshot it continues")); }
    let body = read_body(r, body_limit)?;
    decode(&body)
}

pub fn decode(body: &[u8]) -> io::Result<(Tree, Meta)> {
    if body.len() > MAX_BODY { return Err(Cursor::bad()); }
    let mut c = Cursor { b: body, at: 0 };
    let count = c.get()? as usize;
    // every node takes at least five bytes in the columns
    let per_node = std::mem::size_of::<Node>() + 3 * std::mem::size_of::<usize>();
    if count == 0 || count > body.len() / 4 || count > MAX_HEAP / per_node {
        return Err(Cursor::bad());
    }
    let root_path = PathBuf::from(c.string()?);
    let method = match c.bytes(1)?[0] {
        1 => ScanMethod::Mft,
        2 => ScanMethod::Csv,
        0 => ScanMethod::Walk,
        _ => return Err(Cursor::bad()),
    };
    let taken = from_secs(i64::try_from(c.get()?).map_err(|_| Cursor::bad())?).ok_or_else(Cursor::bad)?;
    let errors = c.get()?;
    let n_names = c.get()? as usize;
    if n_names == 0 || n_names > count {
        return Err(Cursor::bad());
    }
    let mut budget = MAX_HEAP - count * per_node;
    budget = budget.checked_sub(n_names.checked_mul(std::mem::size_of::<String>()).ok_or_else(Cursor::bad)?).ok_or_else(Cursor::bad)?;
    let mut names = Vec::new();
    names.try_reserve_exact(n_names).map_err(|_| Cursor::bad())?;
    for _ in 0..n_names {
        let name = c.string()?;
        budget = budget.checked_sub(name.len()).ok_or_else(Cursor::bad)?;
        names.push(name);
    }
    // Validate all IDs and the full name-cloning cost before allocating a node column.
    // Repeating one long table entry must not grow the heap up to the limit before refusal.
    let ids_at = c.at;
    for i in 0..count {
        let id = c.get()? as usize;
        let name = names.get(id).ok_or_else(Cursor::bad)?;
        if i != 0 && root_path != std::path::Path::new(sprawl_core::MULTIPLE) && name.len() > MAX_NAME { return Err(Cursor::bad()); }
        budget = budget.checked_sub(name.len()).ok_or_else(Cursor::bad)?;
    }
    c.at = ids_at;
    let mut nodes: Vec<Node> = Vec::new();
    nodes.try_reserve_exact(count).map_err(|_| Cursor::bad())?;
    for _ in 0..count {
        let id = c.get()? as usize;
        let name = &names[id];
        nodes.push(Node { name: name.clone(), ..Default::default() });
    }
    for i in 0..count {
        let d = c.get()? as usize;
        if i == 0 {
            if d != 0 { return Err(Cursor::bad()); }
            continue;
        }
        if d == 0 || d > i {
            return Err(Cursor::bad());
        }
        nodes[i].parent = Some(i - d);
        nodes[i - d].children.push(i);
    }
    for n in nodes.iter_mut() {
        let f = c.get()?;
        if f >> 1 > u32::MAX as u64 { return Err(Cursor::bad()); }
        n.is_dir = f & 1 == 1;
        n.attributes = (f >> 1) as u32;
        n.files = u64::from(!n.is_dir);
    }
    for (i, node) in nodes.iter().enumerate() {
        if !node.is_dir && !node.children.is_empty() { return Err(Cursor::bad()); }
        // the same name rule the CSV reader applies, so a History tree can always be projected
        // onto a live one (review P3-7)
        if !exempt_name(&root_path, i, node) && !sprawl_core::csv::plausible_name(&node.name) { return Err(Cursor::bad()); }
    }
    let leaves: Vec<usize> = (0..count).filter(|&i| leaf(&nodes[i])).collect();
    for &i in &leaves {
        nodes[i].size = c.get()?;
        if nodes[i].size > i64::MAX as u64 { return Err(Cursor::bad()); }
    }
    for &i in &leaves {
        nodes[i].allocated = (nodes[i].size as i64).checked_add(unzig(c.get()?)).filter(|&a| a >= 0).ok_or_else(Cursor::bad)? as u64;
    }
    let mut prev = 0i64;
    for n in nodes.iter_mut() {
        prev = prev.checked_add(unzig(c.get()?)).ok_or_else(Cursor::bad)?;
        n.modified = from_secs(prev);
    }
    if c.at != body.len() { return Err(Cursor::bad()); }
    let mut tree = Tree { volumes: Vec::new(), root_path: root_path.clone(), nodes, errors, method };
    tree.compute_totals();
    if tree.nodes[0].size > i64::MAX as u64 || tree.nodes[0].allocated > i64::MAX as u64 { return Err(Cursor::bad()); }
    Ok((tree, Meta { root_path, method, taken, nodes: count }))
}

/// Name of the pseudo-file that stands for a folder's own files in a [`folders_only`] tree.
pub const FILES_HERE: &str = "<files>";

// ---------------------------------------------------------------- deltas

/// One op per node of the new tree, plus skips for the nodes the base had and the new tree
/// doesn't: same node, changed fields, new node, skip a run of base nodes.
const OP_SAME: u8 = 0;
const OP_CHANGED: u8 = 1;
const OP_ADD: u8 = 2;
const OP_SKIP: u8 = 3;

fn subtree_sizes(t: &Tree) -> Vec<usize> {
    let mut s = vec![1usize; t.nodes.len()];
    for i in (0..t.nodes.len()).rev() {
        for &c in &t.nodes[i].children {
            if c < s.len() { s[i] += s[c]; }
        }
    }
    s
}

/// Children in [`canonical`] order.
fn kids(t: &Tree, i: usize) -> Vec<usize> {
    let mut k = t.nodes[i].children.clone();
    k.sort_by(|&a, &b| t.nodes[a].name.cmp(&t.nodes[b].name).then(t.nodes[a].is_dir.cmp(&t.nodes[b].is_dir)));
    k
}

struct Diff<'a> {
    old: &'a Tree,
    new: &'a Tree,
    sub: Vec<usize>,
    out: Vec<u8>,
}

impl Diff<'_> {
    fn same_or_changed(&mut self, o: usize, n: usize) -> Option<()> {
        let a = &self.old.nodes[o];
        let b = &self.new.nodes[n];
        let leaf = leaf(b);
        let same = a.is_dir == b.is_dir
            && a.name == b.name
            && a.attributes == b.attributes
            && secs(a.modified) == secs(b.modified)
            && (!leaf || (a.size == b.size && a.allocated == b.allocated));
        if same {
            self.out.push(OP_SAME);
            return Some(());
        }
        self.out.push(OP_CHANGED);
        self.out.push(u8::from(leaf));
        put(&mut self.out, u64::from(b.attributes));
        if leaf {
            // against the base node's, which is what a changed file mostly keeps
            put(&mut self.out, zig(b.size.min(MAX_SIZE) as i64 - a.size.min(MAX_SIZE) as i64));
            put(&mut self.out, zig(b.allocated.min(MAX_SIZE) as i64 - a.allocated.min(MAX_SIZE) as i64));
        }
        put(&mut self.out, zig(secs(b.modified) - secs(a.modified)));
        Some(())
    }

    fn skip(&mut self, a: usize) {
        self.out.push(OP_SKIP);
        put(&mut self.out, self.sub.get(a).copied().unwrap_or(1).max(1) as u64);
    }

    fn dir(&mut self, o: usize, n: usize, depth: u32) -> Option<()> {
        if depth > MAX_DEPTH { return None; }
        let ok = kids(self.old, o);
        let nk = kids(self.new, n);
        let (mut i, mut j) = (0, 0);
        while i < ok.len() || j < nk.len() {
            match (ok.get(i), nk.get(j)) {
                (Some(&a), Some(&b)) => match (&self.old.nodes[a].name, self.old.nodes[a].is_dir).cmp(&(&self.new.nodes[b].name, self.new.nodes[b].is_dir)) {
                    std::cmp::Ordering::Equal => {
                        self.same_or_changed(a, b)?;
                        if self.new.nodes[b].is_dir { self.dir(a, b, depth + 1)?; }
                        i += 1;
                        j += 1;
                    }
                    std::cmp::Ordering::Less => { self.skip(a); i += 1; }
                    std::cmp::Ordering::Greater => { self.add(b, depth + 1)?; j += 1; }
                },
                (Some(&a), None) => { self.skip(a); i += 1; }
                (None, Some(&b)) => { self.add(b, depth + 1)?; j += 1; }
                (None, None) => break,
            }
        }
        Some(())
    }

    fn add(&mut self, b: usize, depth: u32) -> Option<()> {
        if depth > MAX_DEPTH { return None; }
        let node = &self.new.nodes[b];
        let parent = node.parent?;
        if parent >= b { return None; }
        self.out.push(OP_ADD);
        let name = if exempt_name(&self.new.root_path, b, node) { node.name.clone() } else { storable_name(&node.name) };
        put(&mut self.out, name.len() as u64);
        self.out.extend_from_slice(name.as_bytes());
        put(&mut self.out, (u64::from(node.attributes) << 1) | u64::from(node.is_dir));
        put(&mut self.out, (b - parent) as u64);
        let leaf = leaf(node);
        self.out.push(u8::from(leaf));
        if leaf {
            let size = node.size.min(MAX_SIZE);
            put(&mut self.out, size);
            put(&mut self.out, zig(node.allocated.min(MAX_SIZE) as i64 - size as i64));
        }
        put(&mut self.out, zig(secs(node.modified)));
        if node.is_dir {
            for &c in &kids(self.new, b) { self.add(c, depth + 1)?; }
        }
        Some(())
    }
}

/// The changes from `base` to `tree`, both of the same root, for a file written with
/// [`write_delta_body`]. `None` when they can't be lined up (another root, a tree too deep or
/// too big): the caller writes a whole snapshot then.
pub fn encode_delta(base: &Tree, tree: &Tree, taken: SystemTime) -> Option<Vec<u8>> {
    if base.root_path != tree.root_path || base.nodes.is_empty() || tree.nodes.is_empty() { return None; }
    let per_node = std::mem::size_of::<Node>() + 3 * std::mem::size_of::<usize>();
    if tree.nodes.len() > MAX_HEAP / per_node { return None; }
    let old = canonical(base);
    let new = canonical(tree);
    if old.nodes.len() != base.nodes.len() || new.nodes.len() != tree.nodes.len() { return None; }
    let mut out = Vec::with_capacity(new.nodes.len() / 8 + 64);
    put(&mut out, new.nodes.len() as u64);
    let root = new.root_path.to_string_lossy();
    put(&mut out, root.len() as u64);
    out.extend_from_slice(root.as_bytes());
    out.push(method_code(new.method));
    put(&mut out, secs(Some(taken)) as u64);
    put(&mut out, new.errors);
    put(&mut out, old.nodes.len() as u64);
    let mut d = Diff { old: &old, new: &new, sub: subtree_sizes(&old), out };
    d.same_or_changed(0, 0)?;
    if d.new.nodes[0].is_dir { d.dir(0, 0, 1)?; }
    if d.out.len() > MAX_BODY { return None; }
    Some(d.out)
}

/// Rebuild the tree a delta describes, on top of the tree of its base.
pub fn decode_delta(base: &Tree, body: &[u8]) -> io::Result<(Tree, Meta)> {
    if body.len() > MAX_BODY { return Err(Cursor::bad()); }
    let old = canonical(base);
    let mut c = Cursor { b: body, at: 0 };
    let count = c.get()? as usize;
    let per_node = std::mem::size_of::<Node>() + 3 * std::mem::size_of::<usize>();
    // every node takes at least its op byte
    if count == 0 || count > body.len() || count > MAX_HEAP / per_node { return Err(Cursor::bad()); }
    let root_path = PathBuf::from(c.string()?);
    if root_path != old.root_path { return Err(Cursor::bad()); }
    let method = match c.bytes(1)?[0] {
        1 => ScanMethod::Mft,
        2 => ScanMethod::Csv,
        0 => ScanMethod::Walk,
        _ => return Err(Cursor::bad()),
    };
    let taken = from_secs(i64::try_from(c.get()?).map_err(|_| Cursor::bad())?).ok_or_else(Cursor::bad)?;
    let errors = c.get()?;
    let old_count = c.get()? as usize;
    if old_count == 0 || old_count != old.nodes.len() { return Err(Cursor::bad()); }
    let mut nodes: Vec<Node> = Vec::new();
    nodes.try_reserve_exact(count).map_err(|_| Cursor::bad())?;
    let mut map = vec![usize::MAX; old_count];
    let mut oi = 0usize;
    while nodes.len() < count {
        let op = u8::try_from(c.get()?).map_err(|_| Cursor::bad())?;
        let i = nodes.len();
        let node = match op {
            OP_SAME | OP_CHANGED => {
                if oi >= old_count { return Err(Cursor::bad()); }
                let src = &old.nodes[oi];
                let parent = match src.parent {
                    Some(p) => match map.get(p) {
                        Some(&at) if at != usize::MAX => Some(at),
                        _ => return Err(Cursor::bad()),
                    },
                    None => None,
                };
                let mut node = Node {
                    name: src.name.clone(),
                    is_dir: src.is_dir,
                    size: src.size,
                    allocated: src.allocated,
                    files: src.files,
                    folders: src.folders,
                    modified: src.modified,
                    attributes: src.attributes,
                    parent,
                    children: Vec::new(),
                    id: 0,
                };
                if op == OP_CHANGED {
                    let sized = c.get()? != 0;
                    node.attributes = u32::try_from(c.get()?).map_err(|_| Cursor::bad())?;
                    if sized {
                        let d = unzig(c.get()?);
                        node.size = (src.size.min(MAX_SIZE) as i64).checked_add(d).filter(|&s| s >= 0).map(|s| s as u64).filter(|&s| s <= MAX_SIZE).ok_or_else(Cursor::bad)?;
                        let d = unzig(c.get()?);
                        node.allocated = (src.allocated.min(MAX_SIZE) as i64).checked_add(d).filter(|&a| a >= 0).ok_or_else(Cursor::bad)? as u64;
                    } else {
                        node.size = 0;
                        node.allocated = 0;
                    }
                    node.modified = from_secs(secs(src.modified).checked_add(unzig(c.get()?)).ok_or_else(Cursor::bad)?);
                }
                map[oi] = i;
                oi += 1;
                node
            }
            OP_ADD => {
                let name = c.string()?;
                let flags = c.get()?;
                if flags >> 1 > u32::MAX as u64 { return Err(Cursor::bad()); }
                let is_dir = flags & 1 == 1;
                let d = c.get()? as usize;
                if d == 0 || d > i { return Err(Cursor::bad()); }
                let mut node = Node { name, is_dir, attributes: (flags >> 1) as u32, parent: Some(i - d), files: u64::from(!is_dir), ..Default::default() };
                if !exempt_name(&root_path, i, &node) && (node.name.len() > MAX_NAME || !sprawl_core::csv::plausible_name(&node.name)) { return Err(Cursor::bad()); }
                let sized = c.get()? != 0;
                if sized {
                    node.size = c.get()?;
                    if node.size > MAX_SIZE { return Err(Cursor::bad()); }
                    node.allocated = (node.size as i64).checked_add(unzig(c.get()?)).filter(|&a| a >= 0).ok_or_else(Cursor::bad)? as u64;
                }
                node.modified = from_secs(unzig(c.get()?));
                node
            }
            OP_SKIP => {
                let n = c.get()? as usize;
                oi = oi.checked_add(n).filter(|&x| x <= old_count).ok_or_else(Cursor::bad)?;
                continue;
            }
            _ => return Err(Cursor::bad()),
        };
        if let Some(p) = node.parent { nodes[p].children.push(i); }
        nodes.push(node);
    }
    // removals after the last kept node are trailing skips: consume them, nothing else
    while c.at < body.len() {
        let op = u8::try_from(c.get()?).map_err(|_| Cursor::bad())?;
        if op != OP_SKIP { return Err(Cursor::bad()); }
        let n = c.get()? as usize;
        oi = oi.checked_add(n).filter(|&x| x <= old_count).ok_or_else(Cursor::bad)?;
    }
    if c.at != body.len() { return Err(Cursor::bad()); }
    let mut tree = Tree { volumes: Vec::new(), root_path: root_path.clone(), nodes, errors, method };
    tree.compute_totals();
    if tree.nodes[0].size > i64::MAX as u64 || tree.nodes[0].allocated > i64::MAX as u64 { return Err(Cursor::bad()); }
    Ok((tree, Meta { root_path, method, taken, nodes: count }))
}

/// A smaller tree for long-range history: every folder, plus one pseudo-file per folder (named
/// [`FILES_HERE`]) holding the total of the files directly inside it. Folder totals still add
/// up exactly; only individual files are gone.
pub fn folders_only(t: &Tree) -> Tree {
    if t.nodes.first().is_some_and(|root| !root.is_dir) { return t.clone(); }
    let mut map = vec![usize::MAX; t.nodes.len()];
    let mut nodes: Vec<Node> = Vec::new();
    for (i, n) in t.nodes.iter().enumerate() {
        if !n.is_dir {
            continue;
        }
        let parent = n.parent.map(|p| map[p]);
        map[i] = nodes.len();
        nodes.push(Node {
            name: n.name.clone(),
            is_dir: true,
            attributes: n.attributes,
            modified: n.modified,
            parent,
            ..Default::default()
        });
        if let Some(p) = parent {
            let me = nodes.len() - 1;
            nodes[p].children.push(me);
        }
        let (mut size, mut alloc, mut files, mut newest) = (0u64, 0u64, 0u64, None::<SystemTime>);
        for &c in &n.children {
            let f = &t.nodes[c];
            if !f.is_dir {
                size += f.size;
                alloc += f.allocated;
                files += 1;
                newest = newest.max(f.modified);
            }
        }
        if files > 0 {
            let me = nodes.len() - 1;
            nodes.push(Node { name: FILES_HERE.into(), size, allocated: alloc, files, modified: newest, parent: Some(me), ..Default::default() });
            let pf = nodes.len() - 1;
            nodes[me].children.push(pf);
        }
    }
    let mut out = Tree { volumes: t.volumes.clone(), root_path: t.root_path.clone(), nodes, errors: t.errors, method: t.method };
    out.compute_totals();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Tree {
        let t0 = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let mut nodes = vec![
            Node { name: r"C:\data".into(), is_dir: true, ..Default::default() },
            Node { name: "a".into(), is_dir: true, parent: Some(0), ..Default::default() },
            Node { name: "x.bin".into(), size: 5000, allocated: 8192, files: 1, parent: Some(1), modified: Some(t0), attributes: sprawl_core::attr::WOF_UNCHECKED, ..Default::default() },
            Node { name: "x.bin".into(), size: 10, allocated: 0, files: 1, parent: Some(0), modified: Some(t0 - Duration::from_secs(90)), attributes: 0x2, ..Default::default() },
            Node { name: "empty".into(), is_dir: true, parent: Some(0), ..Default::default() },
            Node { name: "old".into(), size: 1, allocated: 4096, files: 1, parent: Some(1), modified: None, ..Default::default() },
        ];
        nodes[0].children = vec![1, 3, 4];
        nodes[1].children = vec![2, 5];
        let mut t = Tree { volumes: Vec::new(), root_path: r"C:\data".into(), nodes, errors: 3, method: ScanMethod::Walk };
        t.compute_totals();
        t
    }

    #[test]
    fn round_trip() {
        let t = sample();
        let mut buf = Vec::new();
        let taken = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
        write(&t, taken, 3, &mut buf).unwrap();
        let (back, meta) = read(&mut buf.as_slice()).unwrap();
        assert_eq!(meta.nodes, t.nodes.len());
        assert_eq!(meta.taken, taken);
        assert_eq!(back.errors, 3);
        assert_eq!(back.nodes[0].size, t.nodes[0].size);
        assert_eq!(back.nodes[0].allocated, t.nodes[0].allocated);
        assert_eq!(back.nodes[0].files, 3);
        assert_eq!(back.nodes[0].folders, 2);
        for i in 0..t.nodes.len() {
            assert_eq!(back.path_of(i), t.path_of(i));
            assert_eq!(back.nodes[i].size, t.nodes[i].size, "{i}");
            assert_eq!(back.nodes[i].allocated, t.nodes[i].allocated, "{i}");
            assert_eq!(back.nodes[i].modified, t.nodes[i].modified, "{i}");
            assert_eq!(back.nodes[i].attributes, t.nodes[i].attributes);
            assert_eq!(back.nodes[i].is_dir, t.nodes[i].is_dir);
        }
    }

    #[test]
    fn damaged_input_is_an_error_not_a_panic() {
        let t = sample();
        let body = encode(&t, UNIX_EPOCH);
        for cut in 0..body.len() {
            assert!(decode(&body[..cut]).is_err());
        }
        let mut bad = body.clone();
        bad[0] = 0xff; // absurd node count
        assert!(decode(&bad).is_err());
        let mut extra = body.clone();
        extra.push(0);
        assert!(decode(&extra).is_err(), "columns must consume the body exactly");
        let mut overflow = vec![0x80; 9];
        overflow.push(2);
        assert!(Cursor { b: &overflow, at: 0 }.get().is_err(), "a varint cannot overflow 64 bits");
    }

    #[test]
    fn amplification_and_arithmetic_are_rejected_before_node_allocation() {
        let mut body = Vec::new();
        put(&mut body, 10_000);
        put(&mut body, 8);
        body.extend_from_slice(b"Multiple");
        body.push(0);
        put(&mut body, EPOCH_1601 as u64);
        put(&mut body, 0);
        put(&mut body, 1);
        let long = format!("C:\\{}", "a".repeat((128 << 10) - 3));
        put(&mut body, long.len() as u64);
        body.extend_from_slice(long.as_bytes());
        body.extend(std::iter::repeat_n(0, 10_000));
        assert!(decode(&body).is_err(), "a small name table cannot demand over a GiB of repeated name clones");

        let mut body = Vec::new();
        put(&mut body, 1);
        put(&mut body, 4);
        body.extend_from_slice(b"C:\\x");
        body.push(0);
        for v in [EPOCH_1601 as u64, 0, 1, 1] { put(&mut body, v); }
        body.push(b'x');
        for v in [0, 0, 0, i64::MAX as u64, zig(1), 0] { put(&mut body, v); }
        assert!(decode(&body).is_err(), "allocated-size arithmetic cannot overflow");
    }

    #[test]
    fn names_and_sizes_a_reader_refuses_are_never_written() {
        // review P3-7: whatever a scan holds, the snapshot loads again
        let mut t = sample();
        t.nodes[2].name = "we*ird\u{1}. ".into(); // leaf, 5000 bytes
        t.nodes[3].name = "..".into(); // leaf, 10 bytes
        t.nodes[4].name = "trailing ".into(); // empty folder, a leaf too
        t.nodes[1].name = "l".repeat(MAX_NAME * 2); // longer than the reader takes
        t.nodes[5].size = u64::MAX;
        t.nodes[5].allocated = u64::MAX;
        let (back, _) = decode(&encode(&t, UNIX_EPOCH)).unwrap();
        assert_eq!(back.nodes[2].name, "we_ird_");
        assert_eq!(back.nodes[3].name, "_");
        assert_eq!(back.nodes[4].name, "trailing");
        assert_eq!(back.nodes[1].name, "l".repeat(MAX_NAME));
        for (i, n) in back.nodes.iter().enumerate() {
            assert!(exempt_name(&back.root_path, i, n) || sprawl_core::csv::plausible_name(&n.name), "{}", n.name);
        }
        // the absurd size is clamped so the tree as a whole still fits what decode allows
        assert_eq!(back.nodes[5].size, MAX_SIZE - 5010);
        assert_eq!(back.nodes[5].allocated, MAX_SIZE - 8192);
        assert_eq!((back.nodes[0].size, back.nodes[0].allocated), (MAX_SIZE, MAX_SIZE));
    }

    #[test]
    fn a_name_the_rule_refuses_is_not_read_back() {
        // the same tree with one name put back by hand: the reader says no
        let t = sample();
        let body = encode(&t, UNIX_EPOCH);
        for bad in ["x.bin.", "x bin ", "x*bin", "x\u{1}bin", "..", ""] {
            let mut doctored = Vec::new();
            let good = b"\x05x.bin";
            let at = body.windows(good.len()).position(|w| w == good).expect("the name table holds x.bin");
            doctored.extend_from_slice(&body[..at]);
            put(&mut doctored, bad.len() as u64);
            doctored.extend_from_slice(bad.as_bytes());
            doctored.extend_from_slice(&body[at + good.len()..]);
            assert!(decode(&doctored).is_err(), "{bad:?} must not load");
        }
    }

    #[test]
    fn a_folders_only_tree_still_round_trips() {
        // `<files>` is no path component, so the name rule must let it through
        let fo = folders_only(&sample());
        assert!(fo.nodes.iter().any(|n| n.name == FILES_HERE));
        let mut bytes = Vec::new();
        write(&fo, UNIX_EPOCH, 3, &mut bytes).unwrap();
        let (back, _) = read(&mut bytes.as_slice()).unwrap();
        assert_eq!(back.nodes.len(), fo.nodes.len());
        assert_eq!(back.nodes[0].size, fo.nodes[0].size);
    }

    #[test]
    fn compressed_body_cannot_expand_past_its_budget() {
        let mut bytes = Vec::new();
        write_body(&vec![0; 8192], 3, &mut bytes).unwrap();
        assert!(bytes.len() < 1024);
        assert!(read_limited(&mut bytes.as_slice(), 1024).is_err());
    }

    /// A tree of `root` with one folder per entry, each holding its (name, size) files.
    fn build(root: &str, folders: &[(&str, &[(&str, u64)])]) -> Tree {
        let mut nodes = vec![Node { name: root.into(), is_dir: true, ..Default::default() }];
        for (folder, files) in folders {
            let d = nodes.len();
            nodes.push(Node { name: (*folder).into(), is_dir: true, parent: Some(0), ..Default::default() });
            nodes[0].children.push(d);
            for (name, size) in *files {
                let f = nodes.len();
                nodes.push(Node { name: (*name).into(), size: *size, allocated: size.div_ceil(4096) * 4096, files: 1, parent: Some(d), modified: Some(UNIX_EPOCH + Duration::from_secs(1_700_000_000 + *size)), ..Default::default() });
                nodes[d].children.push(f);
            }
        }
        let mut t = Tree { volumes: Vec::new(), root_path: root.into(), nodes, errors: 0, method: ScanMethod::Walk };
        t.compute_totals();
        t
    }

    fn assert_same(a: &Tree, b: &Tree) {
        assert_eq!(a.root_path, b.root_path);
        assert_eq!(a.nodes.len(), b.nodes.len());
        for i in 0..a.nodes.len() {
            let at = a.path_of(i);
            assert_eq!(at, b.path_of(i), "node {i}");
            assert_eq!(a.nodes[i].is_dir, b.nodes[i].is_dir, "{}", at.display());
            assert_eq!(a.nodes[i].size, b.nodes[i].size, "{}", at.display());
            assert_eq!(a.nodes[i].allocated, b.nodes[i].allocated, "{}", at.display());
            assert_eq!(a.nodes[i].files, b.nodes[i].files, "{}", at.display());
            assert_eq!(a.nodes[i].folders, b.nodes[i].folders, "{}", at.display());
            assert_eq!(a.nodes[i].modified, b.nodes[i].modified, "{}", at.display());
            assert_eq!(a.nodes[i].attributes, b.nodes[i].attributes, "{}", at.display());
            assert_eq!(a.nodes[i].children, b.nodes[i].children, "{}", at.display());
        }
    }

    #[test]
    fn a_delta_rebuilds_exactly_what_a_whole_snapshot_would() {
        let root = r"C:\data";
        let t0 = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let mut rebuilt = decode(&encode_ordered(&build(root, &[("a", &[("x", 1), ("y", 2)]), ("b", &[("z", 3)])]), t0)).unwrap().0;
        for i in 0..12u64 {
            // every round changes a size; some add, remove or rename a folder or a file
            let next = match i % 4 {
                0 => build(root, &[("a", &[("x", 1 + i), ("y", 2)]), ("b", &[("z", 3)]), (format!("new{i}").as_str(), &[("f", 40)])]),
                1 => build(root, &[("a", &[("x", 1 + i)]), ("b", &[("z", 3)])]),
                2 => build(root, &[("a", &[("renamed{i}", 1 + i), ("y", 2)]), ("b", &[("z", 3)])]),
                _ => build(root, &[("a", &[("x", 1 + i), ("y", 2)]), ("b", &[("z", 3), ("w", 7)])]),
            };
            let at = t0 + Duration::from_secs(60 * (i + 1));
            let delta = encode_delta(&rebuilt, &next, at).expect("a delta");
            let (got, meta) = decode_delta(&rebuilt, &delta).unwrap();
            assert_eq!(meta.taken, at);
            assert_eq!(meta.nodes, next.nodes.len());
            let (whole, _) = decode(&encode_ordered(&next, at)).unwrap();
            assert_same(&got, &whole);
            rebuilt = got;
        }
    }

    #[test]
    fn a_delta_of_an_unchanged_tree_is_one_op_per_node_and_typos_fail() {
        let t = build(r"C:\data", &[("a", &[("x", 1), ("y", 2)])]);
        let body = encode_delta(&t, &t, UNIX_EPOCH).unwrap();
        // a few same-only op bytes after the header
        assert!(body.len() < encode(&t, UNIX_EPOCH).len());
        let mut cut = body.clone();
        cut.push(0);
        assert!(decode_delta(&t, &cut).is_err(), "the body must end exactly");
        assert!(decode_delta(&t, &body[..body.len() - 1]).is_err());
        assert!(encode_delta(&t, &build(r"C:\other", &[]), UNIX_EPOCH).is_none(), "another root is never a delta");
    }

    #[test]
    fn version_one_files_still_load_as_whole_snapshots() {
        let t = sample();
        let taken = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
        let body = encode(&t, taken);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&VERSION_WHOLE.to_le_bytes());
        {
            let mut z = zstd::stream::Encoder::new(&mut bytes, 3).unwrap();
            z.write_all(&body).unwrap();
            z.finish().unwrap();
        }
        let (back, meta) = read(&mut bytes.as_slice()).unwrap();
        assert_eq!(meta.taken, taken);
        assert_eq!(back.nodes.len(), t.nodes.len());
        assert_eq!(back.nodes[0].size, t.nodes[0].size);
        let mut opened = open(&mut bytes.as_slice()).unwrap();
        assert!(!opened.delta && opened.base.is_none());
        assert_eq!(decode(&std::mem::take(&mut opened.body)).unwrap().0.nodes.len(), t.nodes.len());
    }

    #[test]
    fn a_delta_file_names_its_base_and_never_reads_as_a_whole_one() {
        let t = build(r"C:\data", &[("a", &[("x", 1)])]);
        let body = encode_delta(&t, &t, UNIX_EPOCH).unwrap();
        let mut bytes = Vec::new();
        write_delta_body(&body, "1700000000.ab-c.df.dtsn", 3, &mut bytes).unwrap();
        assert!(read(&mut bytes.as_slice()).is_err(), "a delta is not readable on its own");
        let opened = open(&mut bytes.as_slice()).unwrap();
        assert!(opened.delta);
        assert_eq!(opened.base.as_deref(), Some("1700000000.ab-c.df.dtsn"));
        assert!(write_delta_body(&body, "", 3, &mut Vec::new()).is_err());
        assert!(write_delta_body(&body, "x\u{e9}.df.dtsn", 3, &mut Vec::new()).is_err(), "file names are ASCII");
    }
}
