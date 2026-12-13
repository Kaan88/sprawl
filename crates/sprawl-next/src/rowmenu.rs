//! The row menu: what a right-click (or the Menu key, or Shift+F10) on a row offers, with the
//! WinUI front end's rows, order, words and icons (`ui.rs` RowMenu, docs/port/inventory-commands.md
//! section 2.1). One menu for every surface: the Search page's results now, Tree View's and File
//! View's rows when they are pointed at it ([`Surface`]), and the map's tiles later.
//!
//! The icons are Windows' own (Segoe Fluent Icons), drawn over the menu's icon column by
//! [`RowMenu::draw`], since the toolkit's menu draws only its own glyphs; without the icon font
//! the toolkit's nearest glyphs stand in. The two rows that cannot be undone keep their icon in
//! the error ink, as in the mockup.
//!
//! What a row does is the application's (`main.rs`): this module builds the menu, says what it
//! acts on, and draws it. "Windows menu..." is Explorer's own menu through
//! `sprawl_shell::shellmenu`. Delete and Overwrite go through the window's confirmation flow.

use std::sync::Arc;

use crate::row_action::RowPath;
use sprawl_core::Tree;

use mdshared_ui::gfx::{Painter, Rect, Rgb};
use mdshared_ui::glyph;
use mdshared_ui::menu::{self, Item, Menu};
use mdshared_ui::theme::Palette;

/// What a chosen row asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowCmd {
    /// Open: a file with its program, a folder in Explorer (in Search every picked result, up
    /// to ten).
    Open,
    /// Show in Explorer.
    Explore,
    /// Scan This Folder (Search only): the row's folder scanned.
    ScanHere,
    /// Command Prompt Here.
    CommandPrompt,
    /// Copy Path.
    CopyPath,
    /// Windows menu...: Explorer's own menu for the one row.
    Windows,
    /// Expand All (Tree View): the row and everything under it opened.
    ExpandAll,
    /// Copy Name and Size: the rows on screen of the table, with their sizes, on the clipboard.
    CopyInfo,
    /// Show in the Tree: reveal the current scan's row.
    InTree,
    /// Show on Treemap: the map's root becomes the row's folder.
    MapHere,
    /// Delete (to Recycle Bin), and Delete Permanently (`true`): the manual Delete of what the
    /// menu was opened on (deleting.rs).
    Delete(bool),
    /// Overwrite and delete the menu's rows of the current scan, after its own warning.
    Overwrite,
}

/// Which list the menu was opened on: the rows it has differ, as in the WinUI front end.
/// (Tree and Files are the views' when they are pointed at the window's slots.)
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Surface {
    Tree,
    Files,
    Search,
    Other,
}

impl Surface {
    pub(crate) fn can_overwrite(self) -> bool {
        matches!(self, Self::Tree | Self::Files)
    }
}

/// What the menu acts on.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub surface: Surface,
    /// The rows' full paths, in the order on screen: the row pressed, or every picked row when
    /// the row pressed is one of them. Empty on Search, whose results are [`search`](Self::search)'s
    /// rows, resolved once a command and its limit are known.
    pub paths: Vec<RowPath>,
    /// How many rows are picked, which the Windows menu is refused for when it is more than
    /// one: the results' rows on Search (two rows of one file are two), the top-most picked rows
    /// from a view (whose `paths` is the primary row alone).
    pub picked: usize,
    /// The rows are of the scan on screen (a Search result may come from a saved scan or
    /// another drive, which the tree and the map do not hold).
    pub on_scan: bool,
    /// On Search: the results the menu was opened on and the answer they are of.
    pub search: Option<SearchRows>,
    pub tile: Option<MapTile>,
}

/// A map hit belongs to one scan, even when another tree has a node at the same index.
#[derive(Clone, Debug)]
pub struct MapTile {
    pub tree: Arc<Tree>,
    pub node: usize,
}

impl PartialEq for MapTile {
    fn eq(&self, other: &Self) -> bool {
        self.node == other.node && Arc::ptr_eq(&self.tree, &other.tree)
    }
}

impl MapTile {
    pub fn still_shown(&self, tree: Option<&Arc<Tree>>) -> bool {
        tree.is_some_and(|shown| Arc::ptr_eq(shown, &self.tree))
    }
}

impl Target {
    pub fn is_other_place(&self) -> bool {
        self.search.as_ref().is_some_and(|rows| !rows.primary_on_scan)
    }

    pub fn search_footer(&self) -> Option<String> {
        use sprawl_shell::search_logic::{OTHER_TREEMAP_NOTE, OTHER_TREE_NOTE, OVERWRITE_ONLY};
        if self.is_other_place() {
            Some(format!("{OTHER_TREE_NOTE} {OTHER_TREEMAP_NOTE}"))
        } else {
            (self.surface == Surface::Search).then(|| OVERWRITE_ONLY.into())
        }
    }
}

/// Search results a menu was opened on: (place, item) rows of the answer numbered `gen`, searched
/// in the places numbered `place_gen`. A command runs on them only while that answer is the one on
/// screen and still to be acted on.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchRows {
    pub rows: Vec<(u32, u32)>,
    pub primary: Option<(u32, u32)>,
    pub primary_on_scan: bool,
    pub gen: u64,
    pub place_gen: u64,
    pub scan_id: u64,
}

/// The open row menu and what it acts on.
pub struct RowMenu {
    pub menu: Menu<RowCmd>,
    pub target: Target,
    /// Each row's command, whether it is offered, its icon (Windows' icon font's code point)
    /// and whether that is drawn in the error ink.
    icons: Vec<(RowCmd, bool, char, bool)>,
    /// Windows' icon font is drawn over the icon column.
    icon_face: bool,
}

/// One row of the menu: its command, words, icon (the font's and the toolkit's stand-in),
/// shortcut text, whether it is offered, whether its icon is red, whether a line comes before.
struct Row {
    cmd: RowCmd,
    text: &'static str,
    code: char,
    stock: &'static str,
    hint: &'static str,
    enabled: bool,
    red: bool,
    sep: bool,
}

fn row(cmd: RowCmd, text: &'static str, code: char, stock: &'static str, enabled: bool) -> Row {
    Row { cmd, text, code, stock, hint: "", enabled, red: false, sep: false }
}

/// The rows for `target`, in the WinUI front end's order. `windows_allowed`: Sprawl is not
/// elevated, or the user allowed the Windows menu as administrator (Settings > Scanning).
fn rows(target: &Target, windows_allowed: bool) -> Vec<Row> {
    let search = target.surface == Surface::Search;
    let primary_on_scan = target.search.as_ref().map_or(target.on_scan, |s| s.primary_on_scan);
    let mut out = vec![row(RowCmd::Open, "Open", '\u{E8E5}', glyph::OPEN, true)];
    if search {
        out.push(row(RowCmd::InTree, "Show in the Tree (Ctrl+Enter)", '\u{E8A9}', glyph::OUTLINE, primary_on_scan));
    }
    out.push(row(RowCmd::Explore, "Show in Explorer", '\u{EC50}', glyph::FOLDER_OPEN, true));
    if search {
        out.push(row(RowCmd::ScanHere, "Scan This Folder", '\u{E721}', glyph::SEARCH, true));
    }
    out.push(row(RowCmd::CommandPrompt, "Command Prompt Here", '\u{E756}', glyph::KEYBOARD, true));
    out.push(row(RowCmd::CopyPath, "Copy Path", '\u{E8C8}', glyph::COPY, true));
    out.push(Row { sep: true, ..row(RowCmd::MapHere, "Show on Treemap", '\u{E80A}', glyph::TREEMAP, !search || primary_on_scan) });
    // folds the tree: only Tree View has folds (a list of files, or of results, has none)
    out.push(row(RowCmd::ExpandAll, "Expand All", '\u{E8A9}', glyph::OUTLINE, matches!(target.surface, Surface::Tree | Surface::Other)));
    // copies the rows on screen of Tree View or File View; Search's results are not those
    out.push(row(RowCmd::CopyInfo, "Copy Name and Size", '\u{E16F}', glyph::COPY, !search));
    // Search's own review can refuse mixed picks or an unverifiable source.
    let on_scan = target.on_scan && !target.is_other_place();
    let deletes = on_scan || (search && target.search.as_ref().is_some_and(|s| !s.rows.is_empty()));
    out.push(Row { sep: true, hint: "Delete", ..row(RowCmd::Delete(false), "Delete (to Recycle Bin)", '\u{E74D}', glyph::DELETE, deletes) });
    out.push(Row { hint: "Shift+Delete", red: true, ..row(RowCmd::Delete(true), "Delete Permanently", '\u{E74D}', glyph::DELETE, deletes) });
    out.push(Row { red: true, ..row(RowCmd::Overwrite, "Overwrite and delete...", '\u{E74D}', glyph::SHIELD, on_scan && target.surface.can_overwrite()) });
    // Explorer's own menu: one row at a time, and as administrator only when allowed
    let any = !target.paths.is_empty() || target.search.as_ref().is_some_and(|s| !s.rows.is_empty());
    let windows = windows_allowed && sprawl_shell::shellmenu::unavailable(target.picked).is_none() && any;
    out.push(Row { sep: true, ..row(RowCmd::Windows, "Windows menu...", '\u{E7C4}', glyph::MORE, windows) });
    out
}

impl RowMenu {
    /// The menu for `target`, hanging from `(x, y)`.
    pub fn new(target: Target, x: f32, y: f32, look: menu::Look, icon_face: bool, windows_allowed: bool) -> RowMenu {
        let rows = rows(&target, windows_allowed);
        let icons = rows.iter().map(|r| (r.cmd, r.enabled, r.code, r.red)).collect();
        let items = rows
            .into_iter()
            .map(|r| {
                let mut item = Item::new(r.cmd, r.text).hint(r.hint).enabled(r.enabled);
                // with the icon font the column is kept by an unticked mark, and the icons are
                // drawn over it; without it the toolkit's glyph is the row's icon
                item = if icon_face { item.checked(false) } else { item.icon(r.stock) };
                if r.sep {
                    item = item.sep();
                }
                item
            })
            .collect();
        RowMenu { menu: Menu::new(items, x, y, false).with_look(look).min_width(262.0), target, icons, icon_face }
    }

    /// Draws the menu inside `w` by `h`, the icons on it, over everything else. `danger` is the
    /// error ink of the palette in use.
    pub fn draw(&mut self, p: &mut Painter, pal: &Palette, w: f32, h: f32, high_contrast: bool, danger: Rgb) {
        let id = mdshared_ui::anim::Id::new("Result context menu");
        crate::theme_style::menu_with(p, pal, &mut self.menu, Rect::new(0.0, 0.0, w, h), id, |p, menu| {
            if !self.icon_face { return; }
            let lit = menu.chosen();
            let clip = p.clip(menu.rect());
            for (i, &(cmd, enabled, code, red)) in self.icons.iter().enumerate() {
                let r = menu.row_rect(i);
                let ink = if high_contrast && enabled && lit == Some(cmd) {
                    pal.on_accent
                } else if !enabled {
                    pal.faint
                } else if red {
                    danger
                } else {
                    pal.muted
                };
                p.system_icon(code, 14.0, Rect::new(r.x + menu::ONE_LEAD / 2.0 - 8.0, r.y, 16.0, r.h), ink);
            }
            p.restore(clip);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(surface: Surface, n: usize) -> Target {
        Target { surface, paths: (0..n).map(|i| RowPath::new(format!(r"X:\f{i}").into(), None)).collect(), picked: n, on_scan: false, search: None, tile: None }
    }

    fn texts(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|r| r.text).collect()
    }

    #[test]
    fn the_rows_are_the_winui_front_ends_and_search_has_its_two_more() {
        let tree = rows(&target(Surface::Tree, 1), true);
        assert_eq!(
            texts(&tree),
            ["Open", "Show in Explorer", "Command Prompt Here", "Copy Path", "Show on Treemap", "Expand All", "Copy Name and Size", "Delete (to Recycle Bin)", "Delete Permanently", "Overwrite and delete...", "Windows menu..."]
        );
        let search = rows(&target(Surface::Search, 1), true);
        assert_eq!(texts(&search)[..5], ["Open", "Show in the Tree (Ctrl+Enter)", "Show in Explorer", "Scan This Folder", "Command Prompt Here"]);
        assert_eq!(search.iter().filter(|r| r.sep).count(), 3, "three lines, as in the WinUI front end");
        assert_eq!(search.iter().filter(|r| r.red).map(|r| r.text).collect::<Vec<_>>(), ["Delete Permanently", "Overwrite and delete..."]);
    }

    #[test]
    fn search_offers_delete_for_other_places_and_the_windows_menu_takes_one_row() {
        for surface in [Surface::Tree, Surface::Files, Surface::Search, Surface::Other] {
            for on_scan in [false, true] {
                let all = rows(&Target { on_scan, ..target(surface, 1) }, true);
                for r in &all {
                    if r.text.contains("Overwrite") {
                        assert_eq!(r.cmd, RowCmd::Overwrite);
                        assert_eq!(r.enabled, on_scan && matches!(surface, Surface::Tree | Surface::Files));
                    } else if r.text.contains("elete") {
                        assert!(matches!(r.cmd, RowCmd::Delete(p) if p == r.text.contains("Permanently")), "{}", r.text);
                        assert_eq!(r.enabled, on_scan, "{}: only rows of the scan on screen", r.text);
                    }
                }
            }
            let other = Target { on_scan: false, search: Some(SearchRows { rows: vec![(1, 1)], primary: Some((1, 1)), primary_on_scan: false, gen: 0, place_gen: 0, scan_id: 0 }), ..target(surface, 1) };
            assert!(rows(&other, true).iter().filter(|r| matches!(r.cmd, RowCmd::Delete(_))).all(|r| r.enabled == (surface == Surface::Search)));
            assert!(!rows(&other, true).iter().find(|r| r.cmd == RowCmd::Overwrite).unwrap().enabled);
            let windows = |n: usize, allowed: bool| rows(&target(surface, n), allowed).last().map(|r| r.enabled).unwrap();
            assert!(windows(1, true));
            assert!(!windows(2, true), "one row at a time");
            assert!(!windows(1, false), "not as administrator unless allowed");
            assert!(!windows(0, true));
        }
    }

    #[test]
    fn a_chosen_row_gives_its_command_and_a_greyed_one_gives_none() {
        let mut m = RowMenu::new(target(Surface::Search, 1), 10.0, 10.0, crate::page::menu_look(), true, true);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(800, 700);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.0);
        m.draw(&mut p, &mdshared_ui::theme::DARK, 800.0, 700.0, false, mdshared_ui::infobar::DARK_ERROR_INK);
        m.menu.step(true);
        assert_eq!(m.menu.chosen(), Some(RowCmd::Open));
        m.menu.step(true);
        assert_eq!(m.menu.chosen(), Some(RowCmd::Explore), "Show in the Tree is greyed and passed over");
        assert!(m.menu.rect().w >= 262.0, "as wide as the mockup's");
    }
}
