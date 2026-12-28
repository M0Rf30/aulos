// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Undo and redo of the edits made in the tag editor.
//!
//! Every edit that changes the tags being built (`TagFile::edited`) is
//! recorded as one [`UndoEntry`]: for each file it touched, the tags before and
//! after. Undoing puts the "before" tags back, redoing the "after" ones. The
//! stack never looks at what is on disk, so undo keeps working across a save:
//! it just makes the file differ from disk again.
//!
//! Typing into a field is recorded as one entry per field, not per keystroke:
//! consecutive edits that carry the same *merge key* on the same files fold
//! into the entry on top of the stack until [`UndoStack::seal`] closes it
//! (the field lost focus, another edit happened, …).

use super::file::FileId;
use std::collections::HashSet;
use tagcore::Metadata;

/// The most edits kept for undo.
pub const LIMIT: usize = 200;

/// What one file's tags were before and after an edit.
#[derive(Debug, Clone)]
pub struct FileChange {
    pub file: FileId,
    pub before: Metadata,
    pub after: Metadata,
}

/// One undoable edit: the files it changed.
#[derive(Debug, Clone)]
pub struct UndoEntry {
    pub changes: Vec<FileChange>,
    /// Edits with the same key (a field name) fold into this entry while it
    /// is open.
    merge: Option<String>,
    open: bool,
}

/// The undo and redo history of the editor.
#[derive(Debug, Default)]
pub struct UndoStack {
    undo: Vec<UndoEntry>,
    redo: Vec<UndoEntry>,
}

impl UndoStack {
    /// Records an edit. With a `merge` key, an edit of the same files under
    /// the same key folds into the previous entry while that is still open;
    /// its `changes` list every file typed into, so they may include files
    /// this edit left as they were. An edit that changes nothing is not
    /// recorded; recording clears the redo history.
    pub fn push(&mut self, changes: Vec<FileChange>, merge: Option<&str>) {
        if let Some(key) = merge
            && let Some(top) = self.undo.last_mut()
            && top.open
            && top.merge.as_deref() == Some(key)
            && same_files(&top.changes, &changes)
        {
            for (old, new) in top.changes.iter_mut().zip(changes) {
                old.after = new.after;
            }
            // Typing a value and deleting it again leaves nothing to undo.
            if top.changes.iter().all(|c| c.before == c.after) {
                self.undo.pop();
            }
            return;
        }
        if changes.iter().all(|c| c.before == c.after) {
            return;
        }
        self.redo.clear();
        if let Some(top) = self.undo.last_mut() {
            top.open = false;
        }
        self.undo.push(UndoEntry {
            changes,
            merge: merge.map(str::to_owned),
            open: merge.is_some(),
        });
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
    }

    /// Closes the entry on top: the next edit starts a new one.
    pub fn seal(&mut self) {
        if let Some(top) = self.undo.last_mut() {
            top.open = false;
        }
    }

    /// Whether the entry on top is still collecting a typing session.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.undo.last().is_some_and(|e| e.open)
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Takes the newest edit off the history; the caller puts its `before`
    /// tags back. The edit moves to the redo history.
    pub fn undo(&mut self) -> Option<UndoEntry> {
        let mut entry = self.undo.pop()?;
        entry.open = false;
        self.redo.push(entry.clone());
        Some(entry)
    }

    /// Takes the newest undone edit back; the caller puts its `after` tags
    /// on again. The edit moves to the undo history.
    pub fn redo(&mut self) -> Option<UndoEntry> {
        let entry = self.redo.pop()?;
        self.undo.push(entry.clone());
        Some(entry)
    }

    /// Forgets what the history did to `files` (they were removed from the
    /// editor); entries that only touched those files go.
    pub fn forget(&mut self, files: &HashSet<FileId>) {
        for stack in [&mut self.undo, &mut self.redo] {
            for entry in stack.iter_mut() {
                entry.changes.retain(|c| !files.contains(&c.file));
            }
            stack.retain(|entry| entry.changes.iter().any(|c| c.before != c.after));
        }
    }

    /// Drops the history (the editor was cleared).
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// Entries available to undo.
    #[must_use]
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }
}

fn same_files(a: &[FileChange], b: &[FileChange]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.file == y.file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(title: &str) -> Metadata {
        let mut m = Metadata::new();
        m.set("title", title);
        m
    }

    fn change(file: FileId, before: &str, after: &str) -> FileChange {
        FileChange {
            file,
            before: tags(before),
            after: tags(after),
        }
    }

    #[test]
    fn undo_and_redo_walk_the_history() {
        let mut stack = UndoStack::default();
        stack.push(vec![change(1, "a", "b")], None);
        stack.push(vec![change(1, "b", "c")], None);
        let undone = stack.undo().unwrap();
        assert_eq!(undone.changes[0].before.get("title"), Some("b"));
        assert!(stack.can_redo());
        let redone = stack.redo().unwrap();
        assert_eq!(redone.changes[0].after.get("title"), Some("c"));
        assert_eq!(stack.undo_len(), 2);
    }

    #[test]
    fn a_new_edit_clears_the_redo_history() {
        let mut stack = UndoStack::default();
        stack.push(vec![change(1, "a", "b")], None);
        stack.undo().unwrap();
        stack.push(vec![change(1, "a", "x")], None);
        assert!(!stack.can_redo());
    }

    #[test]
    fn typing_folds_into_one_entry_until_sealed() {
        let mut stack = UndoStack::default();
        stack.push(vec![change(1, "a", "b")], Some("title"));
        stack.push(vec![change(1, "b", "bc")], Some("title"));
        stack.push(vec![change(1, "bc", "bcd")], Some("title"));
        assert_eq!(stack.undo_len(), 1);
        stack.seal();
        stack.push(vec![change(1, "bcd", "x")], Some("title"));
        assert_eq!(stack.undo_len(), 2);
        let last = stack.undo().unwrap();
        assert_eq!(last.changes[0].before.get("title"), Some("bcd"));
        let first = stack.undo().unwrap();
        assert_eq!(first.changes[0].before.get("title"), Some("a"));
        assert_eq!(first.changes[0].after.get("title"), Some("bcd"));
    }

    #[test]
    fn typing_that_ends_where_it_started_leaves_no_entry() {
        let mut stack = UndoStack::default();
        stack.push(vec![change(1, "a", "ab")], Some("title"));
        stack.push(vec![change(1, "ab", "a")], Some("title"));
        assert!(!stack.can_undo());
    }

    #[test]
    fn different_keys_or_files_do_not_fold() {
        let mut stack = UndoStack::default();
        stack.push(vec![change(1, "a", "b")], Some("title"));
        stack.push(vec![change(1, "b", "c")], Some("album"));
        stack.push(vec![change(2, "b", "c")], Some("album"));
        assert_eq!(stack.undo_len(), 3);
    }

    #[test]
    fn removing_files_takes_their_changes_out_of_the_history() {
        let mut stack = UndoStack::default();
        stack.push(vec![change(1, "a", "b"), change(2, "a", "b")], None);
        stack.push(vec![change(1, "b", "c")], None);
        stack.undo().unwrap();
        stack.forget(&HashSet::from([1]));
        assert_eq!(stack.undo_len(), 1);
        assert!(!stack.can_redo());
        let rest = stack.undo().unwrap();
        assert_eq!(rest.changes.len(), 1);
        assert_eq!(rest.changes[0].file, 2);
    }

    #[test]
    fn history_is_bounded() {
        let mut stack = UndoStack::default();
        for i in 0..LIMIT + 20 {
            stack.push(vec![change(1, &i.to_string(), "z")], None);
        }
        assert_eq!(stack.undo_len(), LIMIT);
    }
}
