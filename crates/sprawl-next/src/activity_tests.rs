//! The window's side of the activity pill and Live Change Pulses: what runs is read from the
//! window's state, the pill and its list are where the pointer finds them and only ever switch
//! tabs, and the folder watcher follows the scan on screen, reads only and pulses the map for
//! changes made by others. Everything runs in process: no window, a temporary folder to watch.

use super::*;
use crate::listing::Scan;

const W: f32 = 1360.0;
const H: f32 = 860.0;
const VIEW: View = View { w: W, h: H, active: true, maximized: false, caret_on: false, bar_active: false };

fn next() -> Next {
    Next::new(Page::new(true, false, &Settings::default(), false), None, Vec::new(), true, None, Marks::default())
}

fn job(subject: &str) -> Job {
    Job { subject: PathBuf::from(subject), progress: Progress::new(), started: Instant::now() }
}

fn press(x: f32, y: f32) -> Event {
    Event::Press { x, y, button: Button::Left, clicks: 1 }
}

fn release(x: f32, y: f32) -> Event {
    Event::Release { x, y, button: Button::Left }
}

fn key(name: KeyName) -> Event {
    Event::Key(mdshared_ui::host::KeyPress { name: Some(name), mods: Mods::default(), text: None, repeat: false })
}

/// The page drawn once at 1x, so the pill and the open list know their places.
fn draw(n: &mut Next) {
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut bmp = mdshared_text::Bitmap::new(W as u32, H as u32);
    let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
    n.page.paint(&mut p, &VIEW, None);
    n.page.paint_over(&mut p, &VIEW, None);
}

/// A window with a scan reading, a filter being made and a read of drive E:, each listed.
fn busy() -> (Next, Instant) {
    let mut n = next();
    n.page.header.job = Some(job(r"D:\Games"));
    n.page.filtering = Some("*.mp4".into());
    n.page.reading.push(r"E:\".into());
    let t0 = Instant::now();
    assert!(!n.activity_poll(t0), "none is old enough to be listed");
    assert!(n.activity_poll(t0 + Duration::from_millis(400)));
    (n, t0 + Duration::from_millis(400))
}

#[test]
fn what_runs_is_read_from_the_windows_state() {
    let mut n = next();
    assert_eq!(n.running(), sprawl_shell::jobs::Running::default());
    n.page.header.job = Some(job(r"D:\Games"));
    n.page.filtering = Some("*.mp4".into());
    n.scan_pending = true;
    n.page.reading.push(r"E:\".into());
    let r = n.running();
    assert_eq!(r.scan.as_deref(), Some("Games"));
    assert!(r.filtering && r.names);
    assert_eq!(r.drives, [r"E:\"]);
    // a drive has no file name: its root is what the pill says
    n.page.header.job = Some(job(r"D:\"));
    assert_eq!(n.running().scan.as_deref(), Some(r"D:\"));
    // a sort of the results is the search that was asked for with it, until it answers
    n.sort_gen = Some(n.gen);
    assert!(!n.running().sorting, "no search runs");
    n.page.searching = true;
    assert!(n.running().sorting);
    n.sort_gen = Some(n.gen + 1);
    assert!(!n.running().sorting, "a search asked for since is not the sort");
    n.sort_gen = None;
    assert!(!n.running().sorting, "a search typed is no sort");
}

#[test]
fn the_tabs_say_what_they_run() {
    struct Runs;
    impl tabs::Body for Runs {
        fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
        fn jobs(&self, r: &mut sprawl_shell::jobs::Running) {
            r.check = true;
            r.cleanup = Some("TabCleaners");
        }
    }
    let mut n = next();
    n.page.slots[page::ADVISOR_TAB] = tabs::Slot::built(Runs);
    let r = n.running();
    assert!(r.check);
    assert_eq!(r.cleanup, Some("TabCleaners"));
    let t0 = Instant::now();
    assert!(n.activity_poll(t0), "a clean-up is listed at once");
    assert_eq!(n.page.activity.listed()[0].key, "cleanup");
}

#[test]
fn the_pill_shows_after_four_tenths_of_a_second_beside_the_tabs_and_the_filter_box() {
    let mut n = next();
    n.page.header.job = Some(job(r"D:\Games"));
    let t0 = Instant::now();
    n.activity_poll(t0);
    draw(&mut n);
    assert_eq!(n.page.activity.pill.w, 0.0, "a job that has just begun is not shown");
    n.activity_poll(t0 + Duration::from_millis(400));
    draw(&mut n);
    let pill = n.page.activity.pill;
    let l = n.page.lay(W, H);
    assert!(pill.w > 0.0 && pill.right() < l.filter.x && pill.cy() == l.filter.cy(), "{pill:?}");
    let tabs_right = n.page.tab_rects.iter().map(|r| r.right()).fold(0.0, f32::max);
    assert!(pill.x > tabs_right, "{pill:?} over the tabs ending at {tabs_right}");
    assert_eq!(n.target(W, H, pill.cx(), pill.cy()), Some(Hover::Activity));
    // the job ends: the pill goes, and nothing is a target there
    n.page.header.job = None;
    n.activity_poll(t0 + Duration::from_secs(1));
    draw(&mut n);
    assert_eq!(n.page.activity.pill.w, 0.0);
    assert_ne!(n.target(W, H, pill.cx(), pill.cy()), Some(Hover::Activity));
}

#[test]
fn a_pill_only_frame_repairs_an_open_flyout_after_jobs_finish() {
    let (mut n, now) = busy();
    n.page.focus = Focus::Rows;
    draw(&mut n);
    n.fire_pill();
    draw(&mut n);
    assert!(n.page.activity.bounds().is_some());
    let pill = n.page.activity.pill;
    let list = n.page.activity.list_damage().unwrap();
    let l = n.page.lay(W, H);
    assert_eq!(n.poll_activity_damage(now, &l, true).next(), None);

    n.page.filtering = None;
    assert_eq!(n.poll_activity_damage(now, &l, true).collect::<Vec<_>>(), [pill, list]);
    assert!(n.page.activity.open, "other jobs are still listed");
    draw(&mut n);
    let shorter_list = n.page.activity.list_damage().unwrap();
    assert!(shorter_list.h < list.h);

    n.page.header.job = None;
    n.page.reading.clear();
    assert_eq!(n.poll_activity_damage(now, &l, true).collect::<Vec<_>>(), [pill, shorter_list]);
    assert!(!n.page.activity.open);
    assert_eq!(n.page.activity.bounds(), None);
    assert_eq!(n.poll_activity_damage(now, &l, true).next(), None);
}

#[test]
fn closing_activity_repaints_the_focused_field_with_a_steady_caret() {
    for (tab, focus, active) in [
        (page::TREE_TAB, Focus::Filter, true),
        (page::SEARCH_TAB, Focus::Field, true),
        (page::TREE_TAB, Focus::Filter, false),
    ] {
        let (mut n, now) = busy();
        n.page.tab = tab;
        n.page.focus = focus;
        n.blink = Some(Duration::from_millis(500));
        let mut anim = mdshared_ui::anim::Animator::new();
        anim.set_policy(mdshared_ui::anim::Policy::Never);
        draw(&mut n);
        n.fire_pill();
        draw(&mut n);
        assert!(!n.frame_caret(&mut anim, active).1, "the flyout hides the caret");

        let l = n.page.lay(W, H);
        let pill = n.page.activity.pill;
        let list = n.page.activity.list_damage().unwrap();
        let field = if focus == Focus::Filter { l.filter } else { l.field };
        n.page.header.job = None;
        n.page.filtering = None;
        n.page.reading.clear();
        let damage: Vec<_> = n.poll_activity_damage(now, &l, active).collect();
        let expected: Vec<_> = [pill, list].into_iter().chain(active.then_some(field)).collect();
        assert_eq!(damage, expected);
        assert_eq!(n.frame_caret(&mut anim, active).1, active);
    }
}

#[test]
fn closing_activity_repaints_an_uncovered_body_field_and_setup_offer() {
    struct Typing(Rect);
    impl tabs::Body for Typing {
        fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
        fn typing(&self) -> Option<Rect> { Some(self.0) }
    }

    let (mut n, now) = busy();
    n.page.tab = page::CLEANERS_TAB;
    n.page.focus = Focus::Rows;
    let l = n.page.lay(W, H);
    let field = Rect::new(l.pane.x + 20.0, l.pane.y + 30.0, 120.0, 30.0);
    n.page.slots[n.page.tab] = tabs::Slot::built(Typing(field));
    let offer = setup::Offer::default();
    let offer_damage = offer.paint_bounds(W, H);
    n.setup_offer = Some(offer);
    draw(&mut n);
    n.fire_pill();
    draw(&mut n);
    let pill = n.page.activity.pill;
    let list = n.page.activity.list_damage().unwrap();
    n.page.header.job = None;
    n.page.filtering = None;
    n.page.reading.clear();
    assert_eq!(n.poll_activity_damage(now, &l, true).collect::<Vec<_>>(), [pill, list, field, offer_damage]);
}

#[test]
fn pill_damage_covers_its_first_and_last_pixels_at_fractional_dpi() {
    let mut n = next();
    // A filter leaves the underlying layout the same as it comes and goes.
    n.page.filtering = Some("*.mp4".into());
    let t0 = Instant::now();
    let l = n.page.lay(W, H);
    let scale = 1.5;
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut bmp = mdshared_text::Bitmap::new((W * scale) as u32, (H * scale) as u32);
    let mut p = Painter::new(&mut bmp, &mut gfx, scale);
    n.page.paint(&mut p, &VIEW, None);
    let hidden = bmp.pixels.clone();

    assert_eq!(n.poll_activity_damage(t0, &l, true).next(), None);
    let now = t0 + Duration::from_millis(400);
    let damage = n.poll_activity_damage(now, &l, true).collect::<Vec<_>>();
    assert_eq!(damage.len(), 1);
    let pill = damage[0];
    assert_eq!(Some(pill), n.page.activity_pill_rect(&l));
    let mut p = Painter::new(&mut bmp, &mut gfx, scale);
    p.clip(pill);
    n.page.paint(&mut p, &VIEW, None);
    assert_ne!(bmp.pixels, hidden);

    n.page.filtering = None;
    assert_eq!(n.poll_activity_damage(now, &l, true).collect::<Vec<_>>(), [pill]);
    let mut p = Painter::new(&mut bmp, &mut gfx, scale);
    p.clip(pill);
    n.page.paint(&mut p, &VIEW, None);
    assert!(bmp.pixels == hidden, "repainting the old pill rectangle erased all its pixels");
}

#[test]
fn pill_shrinking_damages_the_old_rectangle_as_well() {
    let (mut n, now) = busy();
    draw(&mut n);
    let old = n.page.activity.pill;
    let l = n.page.lay(W, H);
    n.page.tab_rects.push(Rect::new(old.x, l.tabs.y, 90.0, l.tabs.h));
    let smaller = n.page.activity_pill_rect(&l).unwrap();
    assert!(smaller.w < old.w);
    n.page.filtering = None;
    assert_eq!(n.poll_activity_damage(now, &l, true).collect::<Vec<_>>(), [old, smaller]);
}

#[test]
fn caption_hover_damages_buttons_on_enter_switch_and_leave() {
    for w in [920.0, W, 1920.0] {
        let min = Some(Hover::Caption(WinButton::Min));
        let max = Some(Hover::Caption(WinButton::Max));
        let close = Some(Hover::Caption(WinButton::Close));
        for (before, after) in [(None, min), (min, max), (max, close), (close, None)] {
            let expected = [before, after].map(|hover| match hover {
                Some(Hover::Caption(button)) => Some(caption(w, button)),
                _ => None,
            });
            assert_eq!(caption_hover_damage(w, [before, after]), Some(expected));
        }
        assert_eq!(caption_hover_damage(w, [Some(Hover::Scan), max]), None);
    }
}

#[test]
fn caption_hover_clears_on_deactivation_and_when_the_pointer_leaves() {
    let mut n = next();
    for button in [WinButton::Close, WinButton::Min, WinButton::Max] {
        let caption_hover = Some(Hover::Caption(button));
        for event in [
            Event::Focus(false),
            Event::PointerLeave,
            Event::PointerMove { x: W - 5.0, y: chrome::TITLE_H + 1.0 },
            Event::PointerMove { x: W + 1.0, y: 10.0 },
        ] {
            n.page.hover = caption_hover;
            let before = n.clear_caption_hover(&event, W);
            assert_eq!(before, caption_hover);
            assert_eq!(n.page.hover, None);
            assert_eq!(caption_hover_damage(W, [before, n.page.hover]), Some([Some(caption(W, button)), None]));
        }
        n.page.hover = caption_hover;
        assert_eq!(n.clear_caption_hover(&Event::Focus(true), W), None);
        assert_eq!(n.page.hover, caption_hover);
    }
}

#[test]
fn the_list_opens_on_the_pill_and_a_row_opens_its_tab_and_nothing_else() {
    let (mut n, _) = busy();
    draw(&mut n);
    let pill = n.page.activity.pill;
    // the pill's own press and release, found by where the pointer is, open the list
    let (px, py) = (pill.cx(), pill.cy());
    let t = n.target(W, H, px, py);
    assert_eq!(t, Some(Hover::Activity));
    n.page.armed.press(t.unwrap());
    let fired = n.page.armed.release(n.target(W, H, px, py).as_ref());
    assert_eq!(fired, Some(Hover::Activity));
    n.fire_pill();
    assert!(n.page.activity.open);
    draw(&mut n);
    let listed: Vec<(&str, &str)> = n.page.activity.listed().iter().map(|j| (j.what.as_str(), j.tab)).collect();
    assert_eq!(listed, [("Scanning Games", "TabTree"), ("Filtering", "TabTree"), (r"Search: reading E:\", "TabSearch")]);
    // each row is where the pointer finds it, under the pill
    let card = n.page.activity.bounds().expect("the card is placed");
    assert!(card.y >= pill.bottom() && card.right() <= W && card.x >= 0.0, "{card:?} under {pill:?}");
    let row = |n: &Next, i: usize| (0..H as i32).step_by(2).find_map(|y| (0..W as i32).step_by(8).find_map(|x| (n.target(W, H, x as f32, y as f32) == Some(Hover::ActivityRow(i))).then_some((x as f32, y as f32)))).expect("row");
    let (x2, y2) = row(&n, 2);
    // a press on the card's blank air does nothing and keeps the list; away from it, closes it
    assert_eq!(n.activity_input(W, H, &press(card.x + 2.0, card.y + 2.0)), ActivityOut::Used);
    assert!(n.page.activity.open);
    // the last row opens Search: press and release on it
    assert_eq!(n.activity_input(W, H, &press(x2, y2)), ActivityOut::Used);
    assert_eq!(n.page.armed.held(), Some(&Hover::ActivityRow(2)));
    let scanning = n.page.header.job.is_some();
    assert_eq!(n.activity_input(W, H, &release(x2, y2)), ActivityOut::Go(page::SEARCH_TAB));
    assert!(!n.page.activity.open, "the list closes with the choice");
    // choosing only names a tab: the scan, its filter and the read run on as before
    assert!(scanning && n.page.header.job.is_some() && n.page.filtering.is_some() && n.page.reading == [r"E:\"]);
}

#[test]
fn a_press_away_from_the_list_or_escape_closes_it_and_a_press_that_slid_off_a_row_does_nothing() {
    let (mut n, _) = busy();
    draw(&mut n);
    n.page.activity.toggle();
    draw(&mut n);
    let card = n.page.activity.bounds().unwrap();
    // away from the card: closed, and the press goes no further (window_event forgets the click)
    assert_eq!(n.activity_input(W, H, &press(card.x - 50.0, card.bottom() + 50.0)), ActivityOut::Swallowed);
    assert!(!n.page.activity.open);
    // on a tab or a button too: it only dismisses, and nothing under it is armed
    for target in [Hover::Tab(page::ADVISOR_TAB), Hover::Scan] {
        n.page.activity.toggle();
        draw(&mut n);
        let (x, y) = (0..H as i32).step_by(2).find_map(|y| (0..W as i32).step_by(4).find_map(|x| (n.target(W, H, x as f32, y as f32) == Some(target) && !n.page.activity.card_holds(x as f32, y as f32)).then_some((x as f32, y as f32)))).expect("a place");
        assert_eq!(n.activity_input(W, H, &press(x, y)), ActivityOut::Swallowed, "{target:?}");
        assert!(!n.page.activity.open && n.page.armed.held().is_none(), "{target:?} did not act");
    }
    // Escape
    n.page.activity.toggle();
    draw(&mut n);
    assert_eq!(n.activity_input(W, H, &key(KeyName::Escape)), ActivityOut::Used);
    assert!(!n.page.activity.open);
    // a press on a row, released away from it: nothing opens
    n.page.activity.toggle();
    draw(&mut n);
    let inner = n.page.activity.bounds().unwrap();
    let (x, y) = (inner.cx(), inner.y + 16.0 + 20.0 + 15.0);
    assert_eq!(n.target(W, H, x, y), Some(Hover::ActivityRow(0)));
    assert_eq!(n.activity_input(W, H, &press(x, y)), ActivityOut::Used);
    assert_eq!(n.activity_input(W, H, &release(x, inner.bottom() + 40.0)), ActivityOut::Used);
    assert!(n.page.activity.open, "the list stays");
    // the keyboard: Down, Enter opens the first row's tab
    assert_eq!(n.activity_input(W, H, &key(KeyName::Down)), ActivityOut::Used);
    assert_eq!(n.activity_input(W, H, &key(KeyName::Enter)), ActivityOut::Go(page::TREE_TAB));
    // closed, the list takes nothing
    assert_eq!(n.activity_input(W, H, &key(KeyName::Down)), ActivityOut::Unused);
}

// ---- Live Change Pulses ---------------------------------------------------------------------

/// A folder of its own in the temp folder with a subfolder, scanned, with a window showing it.
fn watched(tag: &str) -> (sprawl_core::local::OwnedDir, Next, std::path::PathBuf) {
    // the long form: a runner's temp folder may be written with 8.3 short names, which the scan's
    // paths are not
    let cleanup = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-pulses").unwrap();
    let base = PathBuf::from(sprawl_shell::watch::long_form(&cleanup.path().display().to_string()));
    let dir = base.join(format!("sprawl-pulses-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub").join("old.bin"), b"old").unwrap();
    let tree = Arc::new(sprawl_core::scan(&dir, |_| {}).unwrap());
    let mut n = next();
    n.page.tab = page::FILES_TAB;
    n.page.tree = Some(tree.clone());
    n.page.scan_id = 1;
    n.page.tree_changed();
    n.page.map.scene.animate = false;
    n.page.map.scan = Some(Arc::new(Scan::from_arc(tree, (1, true))));
    let slot = n.page.map_slot(&VIEW).unwrap();
    for _ in 0..10 {
        n.page.map.update_by(slot.w, slot.h, 0.05);
    }
    (cleanup, n, dir)
}

/// Takes the watcher's changes until `until` is true or five seconds have gone.
fn take_until(n: &mut Next, until: impl Fn(&Next) -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !until(n) && Instant::now() < end {
        n.drain_changes(Instant::now());
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Writes `bytes` to `file`, as another program would, and takes the watcher's changes until
/// one is counted, writing it again (the same name and bytes) each half second it isn't, for at
/// most ten seconds. The watcher hears only what changes once its thread is listening, and no
/// fixed wait after it starts covers a loaded machine (a CI runner running the whole suite at
/// once): a write made before then is never reported.
fn write_until_counted(n: &mut Next, file: &Path, bytes: &[u8]) {
    let end = Instant::now() + Duration::from_secs(10);
    while n.changes == 0 && Instant::now() < end {
        std::fs::write(file, bytes).unwrap();
        let again = Instant::now() + Duration::from_millis(500);
        while n.changes == 0 && Instant::now() < again {
            n.drain_changes(Instant::now());
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
fn the_watcher_follows_the_scan_on_screen_and_the_switch() {
    let (_cleanup, mut n, dir) = watched("follows");
    assert!(n.watching.is_none());
    n.watch_sync();
    let (root, id, _) = n.watching.as_ref().expect("a scan of a folder is watched");
    assert_eq!((root.as_path(), *id), (dir.as_path(), 1));
    // the same scan: the same watcher (nothing restarts, the count stays)
    n.changes = 7;
    n.watch_sync();
    assert_eq!(n.changes, 7);
    // a new scan of it: a watcher of its own, the count from nothing
    n.page.scan_id = 2;
    n.watch_sync();
    assert_eq!((n.watching.as_ref().map(|w| w.1), n.changes), (Some(2), 0));
    // a scan reading: none (the map shows its live picture)
    n.page.header.job = Some(job(&dir.display().to_string()));
    n.watch_sync();
    assert!(n.watching.is_none());
    n.page.header.job = None;
    n.watch_sync();
    assert!(n.watching.is_some());
    // Options > Map > Live Change Pulses off: it ends
    n.page.settings.remember("oPulses", "0");
    n.watch_sync();
    assert!(n.watching.is_none());
    n.page.settings.remember("oPulses", "1");
    n.watch_sync();
    assert!(n.watching.is_some());
    // a CSV names paths of another machine: never watched
    let mut csv = (*n.page.tree.clone().unwrap()).clone();
    csv.method = sprawl_core::ScanMethod::Csv;
    n.page.tree = Some(Arc::new(csv));
    n.watch_sync();
    assert!(n.watching.is_none());
    // and no scan: none
    n.page.tree = None;
    n.watch_sync();
    assert!(n.watching.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_change_made_by_another_program_pulses_the_map_and_is_counted_in_the_footer() {
    let (_cleanup, mut n, dir) = watched("pulses");
    n.watch_sync();
    assert_eq!(n.page.map.scene.pulsing(), 0);
    write_until_counted(&mut n, &dir.join("sub").join("new.bin"), b"hello");
    assert!(n.changes >= 1, "a change was seen");
    assert!(n.page.map.scene.pulsing() > 0, "a tile pulses");
    assert_eq!(n.page.said.as_deref(), Some(sprawl_shell::watch::changes_line(n.changes).as_str()));
    // the watcher wrote nothing: the folder holds what the test put there
    let mut names: Vec<String> = std::fs::read_dir(dir.join("sub")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["new.bin", "old.bin"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_sprawls_own_clean_up_deletes_is_not_a_change_from_outside() {
    struct Cleaning(Vec<String>);
    impl tabs::Body for Cleaning {
        fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
        fn take_own_deletes(&mut self) -> Vec<(Vec<String>, Instant)> {
            vec![(std::mem::take(&mut self.0), Instant::now())]
        }
    }
    let (_cleanup, mut n, dir) = watched("own");
    let own = dir.join("sub").join("old.bin");
    n.page.slots[page::ADVISOR_TAB] = tabs::Slot::built(Cleaning(vec![own.display().to_string().to_lowercase()]));
    n.watch_sync();
    std::thread::sleep(Duration::from_millis(150));
    std::fs::remove_file(&own).unwrap();
    // let the watcher's batch land, then take it: the delete is the clean-up's
    std::thread::sleep(Duration::from_millis(300));
    n.drain_changes(Instant::now());
    assert_eq!((n.changes, n.page.map.scene.pulsing()), (0, 0), "Sprawl's own delete does not pulse the map");
    // a change of someone else's, a moment later, does
    std::fs::write(dir.join("sub").join("other.bin"), b"x").unwrap();
    take_until(&mut n, |n| n.changes > 0);
    assert!(n.changes >= 1 && n.page.map.scene.pulsing() > 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nothing_pulses_over_a_scans_live_picture_and_a_flood_is_cut() {
    let (_cleanup, mut n, dir) = watched("flood");
    n.watch_sync();
    std::thread::sleep(Duration::from_millis(150));
    n.page.map.live = Some(sprawl_map::tiles::LiveMap::default());
    std::fs::write(dir.join("sub").join("a.bin"), b"x").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    n.drain_changes(Instant::now());
    assert_eq!((n.changes, n.page.map.scene.pulsing()), (0, 0));
    n.page.map.live = None;
    // a thousand different files at once: counted at most 401 at a taking, the rest next time
    for i in 0..1000 {
        std::fs::write(dir.join(format!("f{i}.bin")), b"x").unwrap();
    }
    std::thread::sleep(Duration::from_millis(500));
    n.drain_changes(Instant::now());
    assert!(n.changes >= 1 && n.changes <= 401, "{}", n.changes);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_window_wakes_once_for_a_batch_and_the_watch_ends_with_the_scan() {
    let (_cleanup, mut n, dir) = watched("wake");
    let (tx, rx) = std::sync::mpsc::channel();
    n.post = Some(Poster::Test(tx));
    n.watch_sync();
    std::thread::sleep(Duration::from_millis(150));
    for i in 0..50 {
        std::fs::write(dir.join(format!("w{i}.bin")), b"x").unwrap();
    }
    assert!(matches!(rx.recv_timeout(Duration::from_secs(5)), Ok(Msg::Changed)));
    std::thread::sleep(Duration::from_millis(300));
    assert!(rx.try_recv().is_err(), "one message until the changes are taken");
    n.changes_asked.store(false, Ordering::SeqCst);
    n.page.tree = None;
    n.watch_sync();
    assert!(n.watching.is_none(), "the watch ends with the scan, and its folder is let go");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_pill_in_a_narrow_window_gives_way_and_none_is_drawn_where_it_cannot_fit() {
    let mut n = next();
    n.page.header.job = Some(job(r"D:\Games"));
    let t0 = Instant::now();
    n.activity_poll(t0);
    n.activity_poll(t0 + Duration::from_millis(400));
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    for w in [900.0, 1000.0, 1360.0] {
        let mut bmp = mdshared_text::Bitmap::new(w as u32, 700);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        let view = View { w, h: 700.0, ..VIEW };
        n.page.paint(&mut p, &view, None);
        let l = n.page.lay(w, 700.0);
        let pill = n.page.activity.pill;
        let tabs_right = n.page.tab_rects.iter().map(|r| r.right()).fold(0.0, f32::max);
        assert!(pill.w == 0.0 || (pill.x > tabs_right && pill.right() < l.filter.x), "{w}: {pill:?} against tabs to {tabs_right} and the box at {}", l.filter.x);
    }
}

#[test]
fn a_backlog_is_taken_again_until_it_is_empty_without_another_change() {
    let (_cleanup, mut n, dir) = watched("backlog");
    n.watch_sync();
    std::thread::sleep(Duration::from_millis(150));
    for i in 0..1200 {
        std::fs::write(dir.join(format!("b{i}.bin")), b"x").unwrap();
    }
    std::thread::sleep(Duration::from_millis(1500));
    // no more changes come: the takings go on while `drain_changes` says more waits
    let mut takings = 0;
    while n.drain_changes(Instant::now()) {
        takings += 1;
        assert!(takings < 20, "the backlog must empty");
    }
    // a taking that says "more" hit the 401-path cap, so more than that many paths were kept
    assert!(takings >= 1, "more than one taking was needed for 1200 files");
    assert!(n.watching.as_ref().unwrap().2.rx.try_recv().is_err(), "the queue is empty");
    assert!(!n.drain_changes(Instant::now()), "and then nothing waits");
    let now = Instant::now();
    assert_eq!(changes_rearm(true, now), Some(now + CHANGES_EVERY));
    assert_eq!(changes_rearm(false, now), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_watcher_that_cannot_start_is_not_tried_again_for_the_same_scan() {
    let (_cleanup, mut n, dir) = watched("failed");
    // the folder is gone: the scan on screen has nothing to watch
    std::fs::remove_dir_all(&dir).unwrap();
    n.watch_sync();
    assert!(n.watching.is_none());
    assert_eq!(n.watch_failed, Some((dir.clone(), 1)));
    // it comes back, but the same scan is not tried again at every paint
    std::fs::create_dir_all(&dir).unwrap();
    n.watch_sync();
    assert!(n.watching.is_none(), "not retried for the same folder and scan");
    // another scan of it is
    n.page.scan_id = 2;
    n.watch_sync();
    assert!(n.watching.is_some() && n.watch_failed.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_combined_scan_has_no_folder_to_watch() {
    let (_cleanup, mut n, dir) = watched("multiple");
    let mut multi = (*n.page.tree.clone().unwrap()).clone();
    multi.root_path = PathBuf::from(sprawl_core::MULTIPLE);
    n.page.tree = Some(Arc::new(multi));
    n.watch_sync();
    assert!(n.watching.is_none() && n.watch_failed.is_none(), "not even tried");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_the_tabs_hand_over_about_own_deletes_is_let_go_when_nothing_is_watched() {
    struct Cleaning(std::rc::Rc<std::cell::Cell<usize>>);
    impl tabs::Body for Cleaning {
        fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
        fn take_own_deletes(&mut self) -> Vec<(Vec<String>, Instant)> {
            self.0.set(self.0.get() + 1);
            vec![(vec![r"D:\x".into()], Instant::now())]
        }
    }
    let (_cleanup, mut n, dir) = watched("ownoff");
    let taken = std::rc::Rc::new(std::cell::Cell::new(0));
    n.page.slots[page::ADVISOR_TAB] = tabs::Slot::built(Cleaning(taken.clone()));
    n.page.settings.remember("oPulses", "0");
    n.own_deletes.add([r"D:\old"], Instant::now());
    n.watch_sync();
    assert!(n.watching.is_none());
    assert!(taken.get() >= 1, "taken from the tab even though nothing is watched");
    assert!(n.own_deletes.is_empty(), "and not kept");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_overflow_while_own_deletes_are_pending_is_not_counted() {
    let (_cleanup, mut n, dir) = watched("overflow");
    n.watch_sync();
    // own deletes pending (a clean-up of many files): what overflowed the queue could be them
    n.own_deletes.add([dir.join("sub").display().to_string()], Instant::now());
    n.watching.as_ref().unwrap().2.add_dropped(5000);
    n.drain_changes(Instant::now());
    assert_eq!(n.changes, 0, "an overflow of unknown paths is let go while Sprawl is deleting");
    // a clean-up still running, with its list empty, is the same
    n.own_deletes = Default::default();
    n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(Running);
    n.watching.as_ref().unwrap().2.add_dropped(5000);
    n.drain_changes(Instant::now());
    assert_eq!(n.changes, 0);
    n.page.slots[page::CLEANERS_TAB] = tabs::Slot::built(Idle);
    // nothing of Sprawl's own: the overflow is changes from outside, counted
    n.watching.as_ref().unwrap().2.add_dropped(5000);
    n.drain_changes(Instant::now());
    assert_eq!(n.changes, 5000);
    let _ = std::fs::remove_dir_all(&dir);
}

struct Running;
impl tabs::Body for Running {
    fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
    fn jobs(&self, r: &mut sprawl_shell::jobs::Running) {
        r.cleanup = Some("TabCleaners");
    }
}
struct Idle;
impl tabs::Body for Idle {
    fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
}

#[test]
fn an_own_delete_in_short_form_is_still_not_a_change_from_outside() {
    struct Cleaning(Vec<String>);
    impl tabs::Body for Cleaning {
        fn paint(&mut self, _: &mut Painter, _: Rect, _: &Frame) {}
        fn take_own_deletes(&mut self) -> Vec<(Vec<String>, Instant)> {
            vec![(std::mem::take(&mut self.0), Instant::now())]
        }
    }
    let (_cleanup, mut n, dir) = watched("ownshort");
    let Some(short) = sprawl_shell::watch::short_form(&dir.display().to_string()) else {
        eprintln!("SKIPPED: this volume has no 8.3 names (the fake-expander test in sprawl-shell covers the matching)");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    };
    // the scan's root is the long form; the clean-up names its file by the short one
    n.page.slots[page::ADVISOR_TAB] = tabs::Slot::built(Cleaning(vec![format!(r"{short}\sub\old.bin")]));
    n.watch_sync();
    std::thread::sleep(Duration::from_millis(150));
    std::fs::remove_file(dir.join("sub").join("old.bin")).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    n.drain_changes(Instant::now());
    assert_eq!((n.changes, n.page.map.scene.pulsing()), (0, 0), "an own delete named by its short form does not pulse");
    let _ = std::fs::remove_dir_all(&dir);
}
