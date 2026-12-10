//! What the treemap, the city and the galaxy are laid out from: the live picture of a scan
//! ([`LiveMap`]), the facts of each tile ([`relayout`]), the folder names over them
//! ([`labels`]) and the glossy floor ([`floor`]). Moved from the WinUI front end's
//! `treemap.rs`, where they were methods of its window state.

use std::collections::HashMap;

use sprawl_core::{Node, Tree, ROOT};

use crate::galaxy::Galaxy;
use crate::gpu::{Instance, Label};
use crate::paint;
use crate::scene::{ext_key, Info, Mode, Scene, FREE};

/// While a scan runs the map shows the root's top-level entries growing as they are found.
#[derive(Default)]
pub struct LiveMap {
    pub tree: Tree,
    pub index: HashMap<String, usize>,
}

impl LiveMap {
    pub fn new() -> Self {
        let root = Node { is_dir: true, ..Default::default() };
        LiveMap { tree: Tree { volumes: Vec::new(), nodes: vec![root], ..Default::default() }, index: HashMap::new() }
    }

    /// Update sizes of the top-level entries found so far.
    pub fn update(&mut self, top: &[(String, u64)]) {
        for (name, size) in top {
            let i = match self.index.get(name) {
                Some(&i) => i,
                None => {
                    let i = self.tree.nodes.len();
                    self.tree.nodes.push(Node { name: name.clone(), files: 1, parent: Some(ROOT), ..Default::default() });
                    self.tree.nodes[ROOT].children.push(i);
                    self.index.insert(name.clone(), i);
                    i
                }
            };
            self.tree.nodes[i].size = *size;
        }
        let nodes = &self.tree.nodes;
        let mut kids = nodes[ROOT].children.clone();
        kids.sort_by(|a, b| nodes[*b].size.cmp(&nodes[*a].size));
        self.tree.nodes[ROOT].children = kids;
    }
}

/// The colour of the `i`th biggest file type, as the GPU takes it.
pub fn palette_colour(i: usize) -> [f32; 3] {
    let (r, g, b) = paint::colour(i);
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
}

/// What the scene and the galaxy are laid out from.
pub struct Input<'a> {
    /// The galaxy is on (over a finished scan).
    pub galaxy: bool,
    /// The scan on screen, and the live picture while a scan runs (which then wins).
    pub tree: Option<&'a Tree>,
    pub live: Option<&'a LiveMap>,
    /// The map's root.
    pub root: usize,
    /// Allocated sizes, and whether the map shows them (Options > Map > Allocated Size).
    pub alloc: &'a [u64],
    pub by_alloc: bool,
    /// Each of the biggest types' place among the colours.
    pub colours: &'a HashMap<String, usize>,
    /// The free space tile's bytes, when it is shown (Free Space on, the root a drive's).
    pub free: Option<u64>,
    /// The History panel: sizes as they were then, and the snapshot before, to colour by
    /// what changed.
    pub hist_display: Option<&'a [u64]>,
    pub hist_base: Option<&'a [u64]>,
}

/// Lays the scene (or the galaxy) out again from `i`.
pub fn relayout(scene: &mut Scene, galaxy: &mut Galaxy, i: Input) {
    let (hist_display, hist_base) = (i.hist_display, i.hist_base);
    if i.galaxy {
        let t = i.tree.unwrap();
        let alloc = i.alloc;
        let by_alloc = i.by_alloc && alloc.len() == t.nodes.len();
        scene.clear();
        let hd = hist_display;
        galaxy.relayout(t, i.root, &|n| hd.map_or(if by_alloc { alloc[n] } else { t.nodes[n].size }, |d| d[n]), &|k| palette_colour(k));
        return;
    }
    galaxy.clear();
    if let Some(live) = i.live {
        let lt = &live.tree;
        scene.relayout(lt, ROOT, &|n| lt.nodes[n].size, &|n| Info { colour: palette_colour(n.saturating_sub(1)), height: 4.0, ..Default::default() }, None);
    } else if let Some(t) = i.tree {
        let alloc = i.alloc;
        let by_alloc = i.by_alloc && alloc.len() == t.nodes.len();
        let colours = i.colours;
        let free = i.free;
        let city = scene.mode == Mode::City;
        // City heights: item counts on a log scale, the busiest building about a seventh of the
        // city's width, so the skyline reads as streets and blocks instead of a wall of towers.
        let hmax = (scene.w * scene.h).sqrt() * 0.18;
        let span = (t.nodes[i.root].items().max(1) as f32 * 0.25).max(10.0).log10();
        let now = std::time::SystemTime::now();
        let hd = hist_display;
        let hb = hist_base;
        let size_now = |n: usize| hd.map_or(t.nodes[n].size, |d| d[n]);
        let free = if hd.is_some() { None } else { free };
        scene.relayout(t, i.root, &|n| if n == FREE { 0 } else { hd.map_or(if by_alloc { alloc[n] } else { t.nodes[n].size }, |d| d[n]) }, &|n| {
            if n == FREE {
                return Info { colour: [0.20, 0.23, 0.29], ext_key: u32::MAX, height: 1.0, ..Default::default() };
            }
            if city {
                let node = &t.nodes[n];
                let items = if node.is_dir { node.items() } else { 1 };
                let height = 3.0 + hmax * ((1.0 + items as f32).log10() / span).min(1.0).powf(1.3);
                let age = node.modified.and_then(|m| now.duration_since(m).ok()).map(|d| d.as_secs_f32() / 86_400.0).unwrap_or(365.0);
                let accent = if age < 14.0 {
                    [0.30, 0.82, 1.0]
                } else if age < 60.0 {
                    [0.55, 0.5, 1.0]
                } else if age < 180.0 {
                    [0.95, 0.45, 0.8]
                } else if age < 400.0 {
                    [1.0, 0.65, 0.3]
                } else {
                    [0.55, 0.6, 0.75]
                };
                let seed = ((n as u32).wrapping_mul(2_654_435_761) >> 8) as f32 / 16_777_216.0;
                return Info {
                    colour: [accent[0] * 0.17 + 0.035, accent[1] * 0.17 + 0.04, accent[2] * 0.17 + 0.055],
                    ext_key: u32::MAX - 1,
                    height,
                    extra: [seed, 0.82 - 0.62 * (age / 500.0).min(1.0), (age / 420.0).min(1.0), if age < 60.0 { 1.0 } else { 0.35 }],
                };
            }
            if let Some(b) = hb {
                return Info { colour: sprawl_shell::history_logic::change_colour(b[n], size_now(n)), ext_key: ext_key(&t.nodes[n].extension()), ..Default::default() };
            }
            let ext = t.nodes[n].extension();
            let colour = colours
                .get(&ext)
                .map(|&i| palette_colour(i))
                .unwrap_or([paint::GREY.0 as f32 / 255.0, paint::GREY.1 as f32 / 255.0, paint::GREY.2 as f32 / 255.0]);
            Info { colour, ext_key: ext_key(&ext), ..Default::default() }
        }, free);
    } else {
        scene.clear();
    }
}

/// The folder and file names over the treemap, the city or the galaxy (the views make their
/// own): `text` names a node. While a scan runs the live picture's tiles have no names.
pub fn labels(scene: &Scene, galaxy: &Galaxy, galaxy_on: bool, tree: Option<&Tree>, live: Option<&LiveMap>, text: &dyn Fn(usize) -> String) -> Vec<Label> {
    if let Some(live) = live {
        if scene.mode != Mode::Map {
            return Vec::new();
        }
        return scene.labels(&live.tree, &|_| String::new()).into_iter().filter(|l| !l.text.is_empty()).collect();
    }
    let Some(t) = tree else { return Vec::new() };
    let ls = if galaxy_on {
        galaxy.labels(t, text)
    } else if scene.mode == Mode::City {
        scene.city_labels(t, text)
    } else {
        return scene.labels(t, text);
    };
    // keep the first of any labels that would overlap
    let mut kept: Vec<Label> = Vec::new();
    for l in ls {
        if !kept.iter().any(|k| l.x < k.x + k.max_w && k.x < l.x + l.max_w && (l.y - k.y).abs() < 16.0) {
            kept.push(l);
        }
    }
    kept
}

/// The glossy floor slab under the tilted treemap or the city, drawn between the reflection
/// and the tiles (`w` by `h` DIPs).
pub fn floor(mode: Mode, w: f32, h: f32) -> Instance {
    let rect = if mode == Mode::Map {
        [-w * 0.6, -h * 0.3, w * 2.2, h * 1.9]
    } else {
        let l = w.max(h) * 1.2;
        [w / 2.0 - l, h / 2.0 - l, l * 2.0, l * 2.0]
    };
    Instance {
        rect,
        parent: if mode == Mode::Map { [w / 2.0, h / 2.0, 0.0, 0.0] } else { [w / 2.0, h / 2.0, 0.0, 0.0] },
        color: [0.0, 0.0, 0.0, 2.0],
        fx: [0.0; 4],
    }
}

/// The light every view is drawn with.
pub const LIGHT: [f32; 3] = [-0.45, 0.55, 0.75];

/// Seconds since the program first drew the map (the city's window flicker).
pub fn frame_time() -> f32 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f32()
}
