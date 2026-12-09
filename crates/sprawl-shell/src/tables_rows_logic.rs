//! Row geometry, keyboard navigation and display text for the tables.

use std::collections::HashSet;
use std::path::Path;
use sprawl_core::Tree;

const OVERSCAN: usize = 40;

pub const PAGE_ROWS: usize = 20;

/// The tallest the scrolled rows of a table are made. Past about two million pixels XAML stops
/// clipping them to the view, and the last rows paint over what is below the table (a search
/// of 100,000 results was 2.5 million).
pub const MAX_BODY: f64 = 1_000_000.0;

/// Where the rows of a table of `count` rows sit, scrolled to `off` in a view `vh` high. Up to
/// [`MAX_BODY`] the scrolled content is the rows, one under the other. Past it the content is
/// [`MAX_BODY`] high, its scroll range maps onto the rows evenly, and the rows near the view are
/// drawn a row apart around it. Every position on the content is in content coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Rows {
    pub count: usize,
    pub off: f64,
    pub vh: f64,
    pub row_height: fn() -> f64,
}

impl Rows {
    pub fn scaled(&self) -> bool {
        self.count as f64 * (self.row_height)() > MAX_BODY
    }

    /// The height of the scrolled content.
    pub fn body(&self) -> f64 {
        (self.count as f64 * (self.row_height)()).clamp(1.0, MAX_BODY)
    }

    /// Rows per pixel of scrolling.
    fn ratio(&self) -> f64 {
        if self.scaled() {
            (self.count as f64 - self.vh / (self.row_height)()) / (MAX_BODY - self.vh).max(1.0)
        } else {
            1.0 / (self.row_height)()
        }
    }

    /// The row at the top of the view (with the part of it above).
    pub fn top(&self) -> f64 {
        self.off * self.ratio()
    }

    /// Where row `k` is drawn.
    pub fn y_of(&self, k: usize) -> f64 {
        self.off + (k as f64 - self.top()) * (self.row_height)()
    }

    /// The row drawn at `y`.
    pub fn at(&self, y: f64) -> usize {
        (self.top() + (y - self.off) / (self.row_height)()).floor().max(0.0) as usize
    }

    /// The scroll that shows row `k` with the least movement; None when it is in view.
    pub fn off_to_show(&self, k: usize) -> Option<f64> {
        let rows_in_view = self.vh / (self.row_height)();
        let top = self.top();
        let want = if (k as f64) < top {
            k as f64
        } else if (k + 1) as f64 > top + rows_in_view {
            (k + 1) as f64 - rows_in_view
        } else {
            return None;
        };
        Some((want / self.ratio()).clamp(0.0, (self.body() - self.vh).max(0.0)))
    }

    /// The scroll that puts row `k` near the top, `above` rows down from it.
    pub fn off_near(&self, k: usize, above: f64) -> f64 {
        ((k as f64 - above).max(0.0) / self.ratio()).clamp(0.0, (self.body() - self.vh).max(0.0))
    }

    pub fn visible_span(&self) -> (usize, usize) {
        let first = (self.top().floor().max(0.0) as usize).min(self.count);
        let last = ((self.top() + self.vh / (self.row_height)()).ceil().max(0.0) as usize).min(self.count);
        (first, last)
    }

    pub fn overscan(&self, first: usize, last: usize) -> (usize, usize) {
        let a = first.saturating_sub(OVERSCAN).min(self.count);
        let b = (last + OVERSCAN).min(self.count);
        (a, b)
    }
}

pub fn viewport_height(vh: f64) -> f64 {
    if vh > 0.0 { vh } else { 900.0 }
}

pub fn compact_tree(width: f64) -> bool {
    width > 0.0 && width < 900.0
}

pub const FOLDER_CHARS_TOLERANCE: usize = 3;

pub fn toggle(tree: Option<&Tree>, expanded: &mut HashSet<usize>, n: usize) {
    let is_dir = tree.is_some_and(|t| t.nodes[n].is_dir);
    if is_dir && !expanded.remove(&n) {
        expanded.insert(n);
    }
}

pub fn next_extension(selected: Option<&str>, ext: &str) -> Option<String> {
    if selected == Some(ext) { None } else { Some(ext.to_owned()) }
}

pub enum ExtKey {
    Clear,
    Select(usize),
    Ignore,
}

pub fn ext_key(key: i32, k: Option<usize>, last: usize) -> ExtKey {
    let target = match (key, k) {
        (27, _) => return ExtKey::Clear,
        (38, Some(k)) => k.saturating_sub(1),
        (40, Some(k)) => (k + 1).min(last),
        (33, Some(k)) => k.saturating_sub(PAGE_ROWS),
        (34, Some(k)) => (k + PAGE_ROWS).min(last),
        (38 | 40 | 33 | 34, None) | (36, _) => 0,
        (35, _) => last,
        _ => return ExtKey::Ignore,
    };
    ExtKey::Select(target)
}

pub fn root_label(l: String) -> String {
    let p = Path::new(&l);
    match (p.file_name(), p.parent()) {
        (Some(base), Some(parent)) if !parent.as_os_str().is_empty() => format!("{}   ·   {}", base.to_string_lossy(), parent.display()),
        _ => l,
    }
}

pub fn extension_label(ext: &str) -> String {
    if ext == "(none)" { String::new() } else { format!(".{}", ext) }
}

pub fn typed_prefix(key: i32) -> String {
    thread_local! {
        static TYPED: std::cell::RefCell<(String, Option<std::time::Instant>)> = const { std::cell::RefCell::new((String::new(), None)) };
    }
    TYPED.with(|b| {
        let mut b = b.borrow_mut();
        if b.1.is_none_or(|at| at.elapsed().as_millis() > 1000) {
            b.0.clear();
        }
        b.0.push((key as u8 as char).to_ascii_lowercase());
        b.1 = Some(std::time::Instant::now());
        b.0.clone()
    })
}

pub fn type_find(k: usize, n: usize, typed: &str, row_name: impl Fn(usize) -> String) -> Option<usize> {
    // one letter moves on to the next match; more letters refine from here
    let start = if typed.chars().count() == 1 { k + 1 } else { k };
    (0..n).map(|i| (start + i) % n.max(1)).find(|&i| row_name(i).starts_with(typed))
}

/// Tree View: whether Left or Right keeps the picks. Only when the keyboard stays on its row and
/// nothing folds away: Right on a closed folder (it opens in place) or on a file (nothing
/// happens), Left on a closed top row. Right into an open folder moves the keyboard to a row not
/// picked, Left folds rows (perhaps picked ones) out of sight or moves to the folder above: the
/// picks go, as on every other move.
pub fn tree_arrow_keeps_picks(key: i32, is_dir: bool, open: bool, has_parent: bool) -> bool {
    match key {
        39 => !(is_dir && open),
        37 => !open && !has_parent,
        _ => false,
    }
}

/// Type-to-find from row `from` to row `to`: the picks stay only when the keyboard stays on its
/// row (more letters refining the same name); any other jump is a plain move and drops them.
pub fn type_find_keeps_picks(from: usize, to: usize) -> bool {
    from == to
}

/// The keyboard's row after a Ctrl+click on `n`: `n` when it was just picked, else (it was taken
/// out) a row still picked, or none when nothing is left.
pub fn ctrl_click_selected(marked: &std::collections::BTreeSet<usize>, left_out: bool, n: usize) -> Option<usize> {
    if left_out { marked.iter().next_back().copied() } else { Some(n) }
}

/// Whether the row menu's Windows item may open: one result picked (it acts on one), no clean-up
/// running, and the administrator evidence allowed when Sprawl is elevated.
pub fn shell_allowed(picked: usize, cleanup: bool, admin_ok: bool) -> bool {
    picked <= 1 && !cleanup && admin_ok
}

pub fn search_rows_note(found: usize, items: u64, more: u64) -> String {
    format!("{} found  |  {} items searched", crate::format::thousands(found as u64), crate::format::thousands(items + more))
}

pub fn scan_rows_note(items: u64, total: String) -> String {
    format!("{} items  |  {}", crate::format::thousands(items), total)
}

pub fn picks_note(count: usize, total: String) -> String {
    format!("{} picked   -   {}   (Delete takes them all; Esc drops the picks)", count, total)
}

pub fn selection_note(path: &Path, size: String) -> String {
    format!("{}   -   {}", path.display(), size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn row_height() -> f64 {
        24.0
    }

    /// picks-20 (1): type-to-find jumping to another row drops the picks, as a plain arrow does.
    #[test]
    fn type_to_find_on_another_row_drops_the_picks() {
        assert!(!type_find_keeps_picks(2, 7), "a jump to another row is a plain move");
        assert!(type_find_keeps_picks(3, 3), "more letters on the same row keep them");
    }

    /// Left and Right keep the picks only where the keyboard stays on its row and nothing folds.
    #[test]
    fn tree_left_and_right_drop_the_picks_when_the_keyboard_moves_or_rows_fold() {
        // (key, is_dir, open, has_parent)
        assert!(tree_arrow_keeps_picks(39, true, false, true), "Right opens a closed folder in place");
        assert!(tree_arrow_keeps_picks(39, false, false, true), "Right on a file does nothing");
        assert!(!tree_arrow_keeps_picks(39, true, true, true), "Right into an open folder moves to its first child");
        assert!(!tree_arrow_keeps_picks(37, true, true, true), "Left folds an open folder, picks in it out of sight");
        assert!(!tree_arrow_keeps_picks(37, false, false, true), "Left moves to the folder above");
        assert!(tree_arrow_keeps_picks(37, true, false, false), "Left on a closed top row does nothing");
        assert!(!tree_arrow_keeps_picks(40, false, false, true));
    }

    #[test]
    fn the_windows_menu_needs_one_result_no_clean_up_and_the_administrator_switch() {
        assert!(shell_allowed(1, false, true), "one row, nothing running, the switch allows it");
        assert!(!shell_allowed(2, false, true), "it acts on one result only");
        assert!(!shell_allowed(1, true, true), "a clean-up is running");
        assert!(!shell_allowed(1, false, false), "elevated without Settings > Scanning allowing it");
    }

    #[test]
    fn ctrl_click_out_of_the_picks_moves_the_keyboard_to_a_pick() {
        // A, B picked, C just picked then clicked again: C is out, the keyboard is on a pick,
        // so the Menu key and Del act on the same rows
        assert_eq!(ctrl_click_selected(&BTreeSet::from([1, 2]), true, 3), Some(2));
        assert_eq!(ctrl_click_selected(&BTreeSet::new(), true, 3), None, "the last pick went");
        assert_eq!(ctrl_click_selected(&BTreeSet::from([1, 3]), false, 3), Some(3));
    }

    #[test]
    fn a_long_list_maps_its_scroll_onto_the_rows() {
        // short: the content is the rows
        let g = Rows { count: 1000, off: 240.0, vh: 300.0, row_height };
        assert!(!g.scaled());
        assert_eq!(g.body(), 24_000.0);
        assert_eq!(g.top(), 10.0);
        assert_eq!(g.y_of(12), 288.0);
        assert_eq!(g.at(289.0), 12);
        assert_eq!(g.off_to_show(3), Some(72.0));
        assert_eq!(g.off_to_show(11), None);
        assert_eq!(g.off_to_show(30), Some(30.0 * 24.0 + 24.0 - 300.0));
        // long: the content stays short enough for XAML to clip, and every row is reachable
        let n = 500_000;
        let top = Rows { count: n, off: 0.0, vh: 300.0, row_height };
        assert!(top.scaled() && top.body() <= MAX_BODY);
        assert_eq!(top.at(5.0), 0);
        let end = Rows { count: n, off: top.body() - 300.0, vh: 300.0, row_height };
        let last_seen = end.at(end.off + 299.0);
        assert_eq!(last_seen, n - 1, "the last row is at the bottom of the full scroll");
        // rows stay a row apart on screen, and a tap finds the row drawn there
        let mid = Rows { count: n, off: 400_000.0, vh: 300.0, row_height };
        let k = mid.at(mid.off + 100.0);
        assert!((mid.y_of(k + 1) - mid.y_of(k) - row_height()).abs() < 1e-6);
        assert_eq!(mid.at(mid.y_of(k) + 1.0), k);
        // scrolling to a row puts it in view
        let to = mid.off_to_show(123_456).unwrap();
        let there = Rows { off: to, ..mid };
        let y = there.y_of(123_456);
        assert!(y >= there.off - 1e-6 && y + row_height() <= there.off + there.vh + 1e-6, "{y} in {}..{}", there.off, there.off + there.vh);
    }

}
