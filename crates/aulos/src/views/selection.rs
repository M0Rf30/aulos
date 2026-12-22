//! The row selection of the library lists (songs, folders, playlists, album, artist and genre
//! detail): which rows are picked, what a click on a row does, and the keyboard cursor.
//!
//! A click selects (`Ctrl`/`Cmd` toggles, `Shift` extends from the anchor to the clicked row), a
//! double click plays, and on a touch screen a tap plays unless a selection is being built. The
//! rules are pure so they are tested without a window: see [`activation`] and [`Selection`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use aulos_core::library::Track;
use gpui::Modifiers;

/// What the modifier keys of a click ask the selection to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Select this row alone.
    Replace,
    /// Add the row to the selection, or take it out.
    Toggle,
    /// Select everything from the anchor to the row.
    Range,
}

impl Mode {
    pub fn of(modifiers: &Modifiers) -> Self {
        if modifiers.shift {
            Self::Range
        } else if modifiers.secondary() {
            Self::Toggle
        } else {
            Self::Replace
        }
    }
}

/// What a click on a row amounts to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// Change the selection.
    Select(Mode),
    /// Select the row and play it.
    Play,
}

/// Decides a click: `clicks` is the click count, `touch` whether the UI is driven by touch and
/// `selecting` whether rows are already selected.
pub fn activation(mode: Mode, touch: bool, clicks: usize, selecting: bool) -> Click {
    if touch {
        // A finger has no modifier keys: a tap plays, except while a selection is being built,
        // where it picks and drops rows.
        return if selecting {
            Click::Select(Mode::Toggle)
        } else {
            Click::Play
        };
    }
    match mode {
        Mode::Replace if clicks >= 2 => Click::Play,
        mode => Click::Select(mode),
    }
}

/// What a selection holds: anything with a stable key.
pub trait Item {
    fn key(&self) -> String;
}

impl Item for Track {
    fn key(&self) -> String {
        Track::key(self)
    }
}

/// The picked rows and the keyboard cursor, for one list at a time (it is cleared whenever the
/// page changes). Rows are remembered by key, so a re-sort keeps them picked.
pub struct Selection<T: Item = Track> {
    /// key → (row index when picked, item)
    picked: HashMap<String, (usize, Arc<T>)>,
    /// Where a `Shift` range starts.
    anchor: Option<usize>,
    /// The row the arrow keys move from, and its key (the index may go stale on a re-sort).
    cursor: Option<(usize, String)>,
    /// The picked items in list order, built on first use after a change.
    ordered: RefCell<Option<Arc<Vec<Arc<T>>>>>,
}

impl<T: Item> Default for Selection<T> {
    fn default() -> Self {
        Self {
            picked: HashMap::new(),
            anchor: None,
            cursor: None,
            ordered: RefCell::new(None),
        }
    }
}

impl<T: Item> Selection<T> {
    pub fn len(&self) -> usize {
        self.picked.len()
    }

    pub fn is_empty(&self) -> bool {
        self.picked.is_empty()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.picked.contains_key(key)
    }

    pub fn clear(&mut self) {
        if self.picked.is_empty() && self.cursor.is_none() {
            return;
        }
        self.picked.clear();
        self.anchor = None;
        self.cursor = None;
        self.changed();
    }

    /// The cursor's index and key.
    pub fn cursor(&self) -> Option<(usize, &str)> {
        self.cursor.as_ref().map(|(i, k)| (*i, k.as_str()))
    }

    /// The index of the cursor row in `items`: where it was left, or where its key went.
    pub fn cursor_in<I>(&self, items: &[I], has_key: impl Fn(&I, &str) -> bool) -> Option<usize> {
        let (at, key) = self.cursor()?;
        match items.get(at) {
            Some(item) if has_key(item, key) => Some(at),
            _ => items.iter().position(|item| has_key(item, key)),
        }
    }

    /// The picked items in list order, shared until the selection changes.
    pub fn items(&self) -> Arc<Vec<Arc<T>>> {
        self.ordered
            .borrow_mut()
            .get_or_insert_with(|| {
                let mut rows: Vec<&(usize, Arc<T>)> = self.picked.values().collect();
                rows.sort_by_key(|(at, _)| *at);
                Arc::new(rows.into_iter().map(|(_, item)| item.clone()).collect())
            })
            .clone()
    }

    /// A click on row `index` showing `item`; `at` gives the item of any row of the list (for a
    /// range).
    pub fn click(
        &mut self,
        mode: Mode,
        index: usize,
        item: Arc<T>,
        at: impl Fn(usize) -> Option<Arc<T>>,
    ) {
        let key = item.key();
        match mode {
            Mode::Replace => {
                self.picked.clear();
                self.picked.insert(key.clone(), (index, item));
                self.anchor = Some(index);
            }
            Mode::Toggle => {
                if self.picked.remove(&key).is_none() {
                    self.picked.insert(key.clone(), (index, item));
                }
                self.anchor = Some(index);
            }
            Mode::Range => {
                let from = self.anchor.unwrap_or(index);
                let (lo, hi) = (from.min(index), from.max(index));
                self.picked.clear();
                for i in lo..=hi {
                    if let Some(item) = at(i) {
                        self.picked.insert(item.key(), (i, item));
                    }
                }
                self.anchor.get_or_insert(index);
            }
        }
        self.cursor = Some((index, key));
        self.changed();
    }

    /// The arrow keys moved the cursor to row `index`: the selection becomes that row.
    pub fn move_to(&mut self, index: usize, item: Arc<T>) {
        self.click(Mode::Replace, index, item, |_| None);
    }

    /// Picks `len` rows (`Ctrl+A`).
    pub fn select_all(&mut self, len: usize, at: impl Fn(usize) -> Option<Arc<T>>) {
        self.picked.clear();
        for i in 0..len {
            if let Some(item) = at(i) {
                self.picked.insert(item.key(), (i, item));
            }
        }
        self.anchor = Some(0);
        self.changed();
    }

    fn changed(&mut self) {
        *self.ordered.get_mut() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct N(usize);

    impl Item for N {
        fn key(&self) -> String {
            self.0.to_string()
        }
    }

    fn row(i: usize) -> Option<Arc<N>> {
        Some(Arc::new(N(i)))
    }

    fn keys(sel: &Selection<N>) -> Vec<usize> {
        sel.items().iter().map(|n| n.0).collect()
    }

    #[test]
    fn a_plain_click_selects_one_row() {
        let mut sel = Selection::default();
        sel.click(Mode::Replace, 3, row(3).unwrap(), row);
        sel.click(Mode::Replace, 5, row(5).unwrap(), row);
        assert_eq!(keys(&sel), [5]);
        assert!(sel.contains("5") && !sel.contains("3"));
    }

    #[test]
    fn ctrl_click_adds_and_removes() {
        let mut sel = Selection::default();
        sel.click(Mode::Replace, 1, row(1).unwrap(), row);
        sel.click(Mode::Toggle, 4, row(4).unwrap(), row);
        sel.click(Mode::Toggle, 2, row(2).unwrap(), row);
        assert_eq!(keys(&sel), [1, 2, 4]);
        sel.click(Mode::Toggle, 4, row(4).unwrap(), row);
        assert_eq!(keys(&sel), [1, 2]);
    }

    #[test]
    fn shift_click_spans_from_the_anchor_either_way() {
        let mut sel = Selection::default();
        sel.click(Mode::Replace, 4, row(4).unwrap(), row);
        sel.click(Mode::Range, 7, row(7).unwrap(), row);
        assert_eq!(keys(&sel), [4, 5, 6, 7]);
        // The anchor stays: a second shift-click re-spans from row 4.
        sel.click(Mode::Range, 2, row(2).unwrap(), row);
        assert_eq!(keys(&sel), [2, 3, 4]);
    }

    #[test]
    fn shift_click_without_an_anchor_selects_the_row() {
        let mut sel = Selection::default();
        sel.click(Mode::Range, 6, row(6).unwrap(), row);
        assert_eq!(keys(&sel), [6]);
    }

    #[test]
    fn the_selection_comes_out_in_list_order() {
        let mut sel = Selection::default();
        sel.click(Mode::Replace, 9, row(9).unwrap(), row);
        sel.click(Mode::Toggle, 1, row(1).unwrap(), row);
        sel.click(Mode::Toggle, 5, row(5).unwrap(), row);
        assert_eq!(keys(&sel), [1, 5, 9]);
    }

    #[test]
    fn the_cursor_follows_the_key_through_a_reorder() {
        let mut sel = Selection::default();
        sel.move_to(2, row(2).unwrap());
        let items = [N(7), N(8), N(2), N(9)];
        // Row 2 is now at index 2 by luck; after a re-sort it moves.
        assert_eq!(sel.cursor_in(&items, |n, k| n.key() == k), Some(2));
        let items = [N(2), N(7), N(8), N(9)];
        assert_eq!(sel.cursor_in(&items, |n, k| n.key() == k), Some(0));
        let gone = [N(7), N(8)];
        assert_eq!(sel.cursor_in(&gone, |n, k| n.key() == k), None);
    }

    #[test]
    fn select_all_picks_every_row_and_clear_empties() {
        let mut sel = Selection::default();
        sel.select_all(4, row);
        assert_eq!(keys(&sel), [0, 1, 2, 3]);
        sel.clear();
        assert!(sel.is_empty());
        assert!(sel.items().is_empty());
    }

    #[test]
    fn a_double_click_plays_and_a_modified_click_never_does() {
        let plain = Mode::Replace;
        assert_eq!(activation(plain, false, 1, false), Click::Select(plain));
        assert_eq!(activation(plain, false, 2, true), Click::Play);
        assert_eq!(
            activation(Mode::Toggle, false, 2, true),
            Click::Select(Mode::Toggle)
        );
        assert_eq!(
            activation(Mode::Range, false, 1, true),
            Click::Select(Mode::Range)
        );
    }

    #[test]
    fn a_tap_plays_unless_a_selection_is_being_built() {
        assert_eq!(activation(Mode::Replace, true, 1, false), Click::Play);
        assert_eq!(
            activation(Mode::Replace, true, 1, true),
            Click::Select(Mode::Toggle)
        );
    }
}
