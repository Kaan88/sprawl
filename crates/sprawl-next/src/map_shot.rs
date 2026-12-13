//! A picture's run of the map (`--screenshot ... --scan <folder> --tab 0` with `--map`,
//! `--paint`, `--hover`, `--history`, `--map-menu`, `--scanning`): the map is set up as the
//! flags ask, its motion played out over three seconds of frames as 1.0.16's screenshot run
//! waits (`state.rs`, `shot_tick`), and its 3D frame drawn by the same renderer and read back,
//! so the picture holds what the composition layer shows in the window.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sprawl_core::{Progress, Tree};
use sprawl_map::scene::Mode;
use sprawl_map::views::{ALL, PAINTS};

use crate::header::Job;
use crate::map::{BarItem, MapHover};
use crate::page::{Page, View};

/// What a picture asks of the map.
#[derive(Default, Clone)]
pub struct MapShot {
    /// The view: Treemap, City, Galaxy, or one of the 17 others by its name ("Rings").
    pub view: Option<String>,
    /// The colour switch: Types, Risk, Owner, Growth.
    pub paint: Option<String>,
    /// The pointer resting on the map at this place, fractions of its width and height.
    pub hover: Option<(f32, f32)>,
    /// The History panel open at this position of its slider.
    pub history: Option<usize>,
    /// The bar's menu open: "more" or "paint".
    pub menu: Option<String>,
    /// The picture taken while a scan of the folder reads (the scan panel, the live map).
    pub scanning: bool,
}

impl MapShot {
    pub fn wanted(&self) -> bool {
        self.view.is_some() || self.paint.is_some() || self.hover.is_some() || self.history.is_some() || self.menu.is_some() || self.scanning
    }
}

/// Sets the map up as `s` asks over the page's scan (`folder` is read again for `--scanning`)
/// and plays its motion out; the caller draws the page afterwards.
pub fn prepare(page: &mut Page, s: &MapShot, view: &View, scale: f32, folder: Option<&std::path::Path>) -> Result<(), String> {
    if let Some(v) = &s.view {
        let m = &mut page.map;
        match v.to_ascii_lowercase().as_str() {
            "treemap" | "map" => m.set_mode(Mode::Map),
            "city" => m.set_mode(Mode::City),
            "galaxy" => m.set_mode(Mode::Galaxy),
            name => {
                let k = ALL.iter().find(|a| a.2.eq_ignore_ascii_case(name) || a.2.replace(' ', "").eq_ignore_ascii_case(name)).map(|a| a.0).ok_or_else(|| format!("no map view {v}"))?;
                m.set_view(Some(k));
            }
        }
    }
    if let Some(p) = &s.paint {
        let p = PAINTS.iter().find(|x| x.2.eq_ignore_ascii_case(p)).map(|x| x.0).ok_or_else(|| format!("no colour {p}"))?;
        page.map.set_paint(p);
    }
    // a scan reading: the job the header and the map follow, its worker started
    let mut reading = None;
    if s.scanning {
        let folder = folder.ok_or("--scanning needs --scan")?.to_path_buf();
        let progress = Progress::new();
        let p2 = progress.clone();
        let f2 = folder.clone();
        reading = Some(std::thread::spawn(move || sprawl_core::scan_auto(&f2, &p2)));
        let drive = crate::map::scan_drive(&folder);
        page.map.scan_started(drive.as_deref().map(Path::new), None, sprawl_shell::drives::disk_space);
        page.header.job = Some(Job { subject: folder, progress, started: Instant::now() });
    }
    let slot = page.map_slot(view).ok_or("the tab shows no map (--tab 0 or 1, with --scan)")?;
    let tree: Option<Arc<Tree>> = page.shown_tree().cloned();
    // the prepared scan (the colours) is waited for, as a picture has no window to wake
    if let Some(t) = &tree {
        let deadline = Instant::now() + Duration::from_secs(60);
        while page.map.scan.is_none() {
            page.map.sync(Some(t), page.header.job.as_ref(), None, None);
            if Instant::now() > deadline {
                return Err("the scan's colours were not ready in a minute".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    if let Some(pos) = s.history {
        let off = page.settings.bool("snapshots") != Some(true);
        if let Some(said) = page.map.hist_toggle(off) {
            return Err(said);
        }
        if page.map.hist.is_none() {
            return Err("--history needs snapshots for this scan in --history-root".into());
        }
        page.map.hist_seek(pos);
    }
    // the Advisor's report for this tree (a picture asked for with --advised): the Risk and
    // Owner colours, and a search's lens, else the Risk colour's
    page.map.set_advice(page.slots.get_mut(crate::page::ADVISOR_TAB).and_then(|s| s.body()).and_then(|b| b.map_advice()));
    page.map.scene.lens = page.search_map_lens().or_else(|| page.map.paint_lens()).map(|lens| (lens, true));
    // three seconds of frames at 60 a second, the pointer put down a third of the way in
    let steps = 180;
    for i in 0..steps {
        // nothing is selected in a picture; a reading scan is taken over only after it
        page.map.sync(tree.as_ref(), page.header.job.as_ref(), None, None);
        page.map.hud_step(page.header.job.as_ref(), 1.0 / 60.0, 1.0, Some(0.5));
        if let Some(said) = page.map.hist_tick() {
            return Err(said);
        }
        if let (Some((fx, fy)), true) = (s.hover, i >= steps / 3) {
            let (x, y) = (slot.w * fx, slot.h * fy);
            page.map.hover = Some(MapHover::Map);
            // a few moves to the place, as a pointer comes to rest
            page.map.hover_at(x - 2.0, y - 1.0, false, false);
            page.map.hover_at(x, y, false, false);
        }
        page.map.update_by(slot.w, slot.h, 1.0 / 60.0);
        // The screenshot advances its own layout before sending synthetic hover coordinates.
        page.map.presented = Some(slot);
        std::thread::sleep(Duration::from_millis(16));
    }
    if page.map.waiting() {
        return Err("the map has no scan to show".into());
    }
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut bmp = mdshared_text::Bitmap::new(1, 1);
    let painter = mdshared_ui::gfx::Painter::new(&mut bmp, &mut gfx, scale);
    let px = crate::map_host::device_size(&painter, slot);
    if !page.map.draw_frame(slot, px, scale, true, true) || page.map.picture.is_none() {
        return Err(page.map.gpu_error.clone().unwrap_or_else(|| "the map's frame could not be drawn".into()));
    }
    if let Some(menu) = &s.menu {
        let item = match menu.as_str() {
            "more" => BarItem::More,
            "paint" | "colour" => BarItem::Paint,
            other => return Err(format!("no map menu {other}")),
        };
        page.map.open_menu_for_picture(item, crate::page::menu_look());
    }
    // a scan that was reading for the picture is let go of afterwards
    if let Some(r) = reading {
        let _ = r.join();
    }
    Ok(())
}
