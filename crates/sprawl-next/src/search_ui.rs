//! The Search page's controls round the box and the table, as plain state: the filter chips and
//! the menus of their options, the saved and recent searches, the places "Search in" lists, the
//! suggestions under the box, and the help list that is also the empty state. No window and no
//! drawing here (`page.rs` draws, `main.rs` takes the events); the words a control writes into
//! the box are Sprawl's own ([`sprawl_shell::search_query`]), and the box always holds the real
//! query: a chip is lit from the words in it and never from a state of its own.
//!
//! Deliberately not here: Overwrite and Rename of results, the Delete of results from other
//! drives or saved scans (later steps of the port), and the other drives' reads ("Search in"
//! lists the places that are read). The Delete of the scan's results is `deleting.rs`'s.

use mdshared_ui::gfx::Rect;
use mdshared_ui::menu::{Item, Menu};
use sprawl_shell::search_query::{self as sq, Chip, History, Pick, Suggestions, CHIPS};
use sprawl_shell::search_reads::Reads;

use crate::find::Place;

/// What a row of the saved and recent searches' menu does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Saved {
    /// Put this search in the box.
    Use(String),
    Pin(String),
    Unpin(String),
    Clear,
    /// The value selected by clicking the history tick as shown when the menu opened.
    Keep(bool),
}

/// Read the stored preference beside a disk history.
fn keeps_history_at(path: &std::path::Path) -> Result<bool, String> {
    let stored = sprawl_shell::settings::Settings::load_from(&path.with_file_name("settings.ini"));
    if let Some(why) = stored.unreadable() {
        return Err(format!("Couldn't check whether to keep recent searches: {why}"));
    }
    Ok(sprawl_shell::search_logic::search_keeps_history(&stored))
}

/// Finish an opt-out if the stored preference still calls for it. None means history is on.
pub fn clear_history_if_off(path: &std::path::Path) -> Result<Option<History>, String> {
    sq::history_change_if_at(path, || keeps_history_at(path).map(|keep| !keep), |h| {
        let had_recents = !h.recent.is_empty();
        h.recent.clear();
        Ok(had_recents)
    })
}

/// Where the saved and recent searches are written: their file in a window that keeps them, a
/// memory log (each state written) in a run that writes nothing.
pub enum HistoryStore {
    Disk(std::path::PathBuf),
    Memory(Vec<History>),
}

impl HistoryStore {
    pub fn disk_path(&self) -> Option<&std::path::Path> {
        match self {
            Self::Disk(path) => Some(path),
            Self::Memory(_) => None,
        }
    }

    pub fn keeps_history(&self, fallback: &sprawl_shell::settings::Settings) -> bool {
        self.disk_path().and_then(|path| keeps_history_at(path).ok())
            .unwrap_or_else(|| sprawl_shell::search_logic::search_keeps_history(fallback))
    }

    /// Decide whether to record the query while holding the history lock.
    pub fn note(&mut self, cache: &History, settings: &sprawl_shell::settings::Settings, q: &str) -> Result<History, String> {
        if let Some(path) = self.disk_path() {
            return sq::history_change_at(path, |h| Ok(keeps_history_at(path)? && h.note(q)));
        }
        let mut h = cache.clone();
        if let Self::Memory(log) = self {
            if sprawl_shell::search_logic::search_keeps_history(settings) && h.note(q) {
                log.push(h.clone());
            }
        }
        Ok(h)
    }

    /// The history as it is kept now in its file; None in memory, where the window's copy is it.
    pub fn load(&self) -> Option<History> {
        match self {
            HistoryStore::Disk(path) => Some(sq::history_load_at(path)),
            // the window's copy is the memory's history
            HistoryStore::Memory(_) => None,
        }
    }

    /// `change` made to the history as it is kept now (the file read again under its lock, so
    /// what another window wrote meanwhile stays; in memory, `cache`) and kept: the history as
    /// kept after, or why it could not be.
    pub fn update(&mut self, cache: &History, change: impl FnOnce(&mut History)) -> Result<History, String> {
        match self {
            HistoryStore::Disk(path) => sq::history_update_at(path, change),
            HistoryStore::Memory(log) => {
                let mut h = cache.clone();
                change(&mut h);
                log.push(h.clone());
                Ok(h)
            }
        }
    }
}

/// The box's words read once per text ([`Page::parsed`](crate::page::Page::parsed)): what they
/// were read from (the box's text, the words searched and what cannot be used), the query, the
/// tip or what is wrong under the box, and the chips each word lights.
pub struct Parsed {
    pub text: String,
    pub plain: String,
    pub error: Option<String>,
    pub query: sprawl_core::query::Query,
    pub hint: (String, bool),
    pub lit: [Option<String>; 6],
}

/// What a row of an open menu of the page does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pop {
    /// Option `.1` of chip `.0`.
    Chip(usize, usize),
    Saved(Saved),
    Drive(String, bool),
    /// A row that only informs.
    Nothing,
}

/// Which button the open menu hangs from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Chip(usize),
    Saved,
    Scope,
}

/// What the greyed rows of a result's menu are waiting for.
pub const NOT_HERE_ROWS: &str = "Not available here: Overwrite and delete comes in a later step of the port.";
/// A Delete of Search's results from other drives or saved scans (1.0.16's `search_delete.rs`):
/// its own route, with its own checks, comes in a later step of the port; nothing is deleted.
pub const NOT_HERE_OTHER_DELETE: &str = "Not available here: deleting results from other drives or saved scans comes in a later step of the port. Nothing was deleted.";

/// The controls' state.
#[derive(Default)]
pub struct SearchUi {
    pub strip_buttons: Vec<(Rect, String)>,
    /// The open menu (a chip's options, the saved and recent searches, or "Search in") and the
    /// button it hangs from.
    pub menu: Option<(Anchor, Menu<Pop>)>,
    /// Saved and recent searches, read when first needed.
    pub history: Option<History>,
    /// The box's `dc:` and `da:` words and why the query cannot be used, for the box as it is.
    pub reads: Reads,
    /// The help list shown over the results ("?").
    pub help: bool,
    /// The suggestions under the box while a keyword is typed, and the highlighted one.
    pub suggest: Option<Suggestions>,
    pub highlight: Option<usize>,
    /// Where the chips were drawn last, in order of [`CHIPS`].
    pub chips: Vec<Rect>,
    /// The box's words read, made once per text, and how many times they were made.
    pub parsed: std::cell::RefCell<Option<std::rc::Rc<Parsed>>>,
    pub fills: std::cell::Cell<u64>,
    /// Where the Filter chip was drawn last, while the filter box holds a pattern.
    pub filter_chip: Option<Rect>,
    /// How far the help list is scrolled, and how many lines it had when drawn last.
    pub help_scroll: f32,
    pub help_rows: usize,
    /// Where the help list's examples were drawn last, and the word each puts in the box.
    pub examples: Vec<(Rect, &'static str)>,
    /// Where the suggestions were drawn last.
    pub suggest_rows: Vec<Rect>,
}

impl SearchUi {
    /// The menu closed; whether one was open.
    pub fn close_menu(&mut self) -> bool {
        self.menu.take().is_some()
    }

    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// The chip whose menu is open.
    pub fn open_chip(&self) -> Option<usize> {
        match self.menu {
            Some((Anchor::Chip(k), _)) => Some(k),
            _ => None,
        }
    }
}

/// The menu of chip `k`'s options, hanging under `at` (the chip's rectangle).
pub fn chip_menu(k: usize, today: &str, at: Rect, look: mdshared_ui::menu::Look) -> Option<Menu<Pop>> {
    let chip = *CHIPS.get(k)?;
    let items: Vec<Item<Pop>> = chip.options(today).into_iter().enumerate().map(|(i, (label, _))| Item::new(Pop::Chip(k, i), label)).collect();
    Some(Menu::new(items, at.x, at.bottom() + 2.0, false).with_look(look))
}

/// What option `i` of chip `k` writes into `text`: the new text and the caret's byte offset, or
/// `None` for an option that asks for a folder first ([`Pick::Folder`]) or that is not there.
pub fn apply_pick(text: &str, k: usize, i: usize, today: &str) -> Option<(String, usize)> {
    let chip = *CHIPS.get(k)?;
    let (_, pick) = chip.options(today).into_iter().nth(i)?;
    match pick {
        Pick::Term(term) => Some(sq::put(text, chip, &term)),
        Pick::Prompt(kw) => Some(sq::put(text, chip, kw)),
        Pick::Modifier(m) => Some(sq::add_modifier(text, m)),
        Pick::Folder => None,
    }
}

/// What a folder picked for "Inside a folder..." writes into `text`.
pub fn apply_folder(text: &str, dir: &str) -> (String, usize) {
    sq::put(text, Chip::Where, &sq::folder_term(dir))
}

/// Whether option `i` of chip `k` asks for a folder.
pub fn asks_folder(k: usize, i: usize, today: &str) -> bool {
    CHIPS.get(k).and_then(|c| c.options(today).into_iter().nth(i)).is_some_and(|(_, p)| p == Pick::Folder)
}

/// Takes the chip's words out of `text`.
pub fn take_off(text: &str, k: usize) -> Option<(String, usize)> {
    let chip = *CHIPS.get(k)?;
    let t = sq::remove(text, chip);
    let at = t.len();
    Some((t, at))
}

/// The saved and recent searches' menu, as the WinUI front end builds it: the pinned ones, the
/// recent ones, then Pin or Unpin this search, Clear recent searches, and the history's switch.
pub fn saved_menu(h: &History, query: &str, keep_on: bool, at: Rect, look: mdshared_ui::menu::Look) -> Menu<Pop> {
    let (h, q, pinned, _) = sprawl_shell::search_logic::saved_searches(h, query, keep_on);
    let mut items: Vec<Item<Pop>> = Vec::new();
    for p in &h.pinned {
        items.push(Item::new(Pop::Saved(Saved::Use(p.clone())), p.clone()));
    }
    for (i, r) in h.recent.iter().enumerate() {
        // a rule between the pinned searches and the recent ones
        let item = Item::new(Pop::Saved(Saved::Use(r.clone())), r.clone());
        items.push(if i == 0 && !h.pinned.is_empty() { item.sep() } else { item });
    }
    if h.pinned.is_empty() && h.recent.is_empty() {
        let none = if keep_on { "No saved or recent searches yet" } else { "No saved searches" };
        items.push(Item::new(Pop::Nothing, none).enabled(false));
    }
    if pinned {
        items.push(Item::new(Pop::Saved(Saved::Unpin(q.clone())), "Unpin this search").sep());
    } else {
        items.push(Item::new(Pop::Saved(Saved::Pin(q.clone())), "Pin this search").enabled(!q.is_empty()).sep());
    }
    items.push(Item::new(Pop::Saved(Saved::Clear), "Clear recent searches").enabled(!h.recent.is_empty()));
    items.push(Item::new(Pop::Saved(Saved::Keep(!keep_on)), "Keep a history of searches").checked(keep_on));
    Menu::new(items, at.right(), at.bottom() + 2.0, true).with_look(look)
}

/// The "Search in" button's words: what is searched.
pub fn scope_label(places: &[std::sync::Arc<Place>], reading: usize) -> String {
    let base = match places {
        [] if reading == 0 => return "nothing yet".into(),
        [] => return "reading...".into(),
        [one] if one.scan => "this scan".to_string(),
        [one] => one.root.display().to_string(),
        many => format!("{} places", many.len()),
    };
    if reading == 0 {
        base
    } else {
        format!("{base}, {reading} reading")
    }
}

/// The scope menu lists the fixed drives that can be added and the places already searched.
pub fn scope_menu(places: &[std::sync::Arc<Place>], more: &sprawl_shell::search_places::Places, offer: &[String], at: Rect, look: mdshared_ui::menu::Look) -> Menu<Pop> {
    let mut items = Vec::new();
    if places.iter().any(|p| p.scan) {
        items.push(Item::new(Pop::Nothing, "This scan: always searched").enabled(false));
    }
    for (i, d) in offer.iter().enumerate() {
        let included = more.drives_on().contains(d);
        let item = Item::new(Pop::Drive(d.clone(), !included), format!("Also drive {}", d.trim_end_matches('\\')))
            .checked(included);
        items.push(if i == 0 && !items.is_empty() { item.sep() } else { item });
    }
    if offer.is_empty() {
        items.push(Item::new(Pop::Nothing, "No other fixed drive to add").enabled(false));
    }
    for p in places.iter().filter(|p| !p.scan && (p.saved.is_some() || p.slot.is_none())) {
        let root = p.root.display();
        let label = match p.saved {
            Some(t) => format!("{root} (saved {})", sprawl_shell::format::fmt_time(t)),
            None => root.to_string(),
        };
        items.push(Item::new(Pop::Nothing, label).enabled(false));
    }
    Menu::new(items, at.right(), at.bottom() + 2.0, true).with_look(look)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: &str = "2026-12-10";

    #[test]
    fn a_chips_option_writes_its_word_into_the_box_and_taking_the_chip_off_removes_it() {
        // Size is chip 2: its option 4 is "over 1 GB"
        let (t, at) = apply_pick("report", 2, 4, TODAY).unwrap();
        assert_eq!((t.as_str(), at), ("report size:>1gb", 16));
        assert_eq!(sq::lit(&t)[2].as_deref(), Some("over 1 GB"));
        // another option of the same chip replaces its word
        let (t2, _) = apply_pick(&t, 2, 3, TODAY).unwrap();
        assert_eq!(t2, "report size:100mb..1gb");
        let (off, _) = take_off(&t2, 2).unwrap();
        assert_eq!(off.trim(), "report");
        assert!(sq::lit(&off)[2].is_none());
    }

    #[test]
    fn the_folder_option_waits_for_a_folder_and_a_prompt_leaves_the_caret_after_its_keyword() {
        assert!(asks_folder(4, 0, TODAY) && apply_pick("a", 4, 0, TODAY).is_none());
        let (t, _) = apply_folder("a", r"C:\Data");
        assert_eq!(t, "a path:\"C:\\Data\\\"");
        let (t, at) = apply_pick("a", 1, 7, TODAY).unwrap();
        assert!(t.ends_with("ext:") && at == t.len(), "{t:?} {at}");
        assert!(apply_pick("a", 9, 0, TODAY).is_none() && take_off("a", 9).is_none());
    }

    #[test]
    fn every_chip_has_a_menu_and_the_saved_menu_follows_the_history() {
        let look = mdshared_ui::menu::Look::ROUNDED;
        for k in 0..CHIPS.len() {
            assert!(chip_menu(k, TODAY, Rect::new(10.0, 10.0, 60.0, 28.0), look).is_some());
        }
        assert!(chip_menu(6, TODAY, Rect::default(), look).is_none());
        let mut h = History::default();
        h.note("report 2024");
        h.pin("*.iso");
        let at = Rect::new(100.0, 10.0, 30.0, 30.0);
        let m = saved_menu(&h, "report 2024", true, at, look);
        // pinned, recent, then pin, clear and the history's switch
        fn labels(m: &Menu<Pop>) -> Vec<&str> {
            m.items.iter().map(|i| i.label.as_str()).collect()
        }
        assert_eq!(labels(&m), ["*.iso", "report 2024", "Pin this search", "Clear recent searches", "Keep a history of searches"]);
        let empty = saved_menu(&History::default(), "", true, at, look);
        assert_eq!(labels(&empty)[0], "No saved or recent searches yet");
    }
}
