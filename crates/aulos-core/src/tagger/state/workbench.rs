// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The editor's tools over the loaded files: undo and redo, batch edits,
//! tags from file names, renaming files from tags, and reviewing what an
//! applied MusicBrainz release changed.
//!
//! These are `impl TaggerState` blocks that live next to the state's own
//! transitions: they edit `TagFile::edited` the same way (so everything shows
//! up in the field table and the save flow without more plumbing) and record
//! each edit for undo.

use super::{FileStatus, TaggerState};
use crate::tagger::batch::{BatchError, BatchInput, BatchOp};
use crate::tagger::edit::FieldValue;
use crate::tagger::file::{FileId, TagFile};
use crate::tagger::naming::{FilenamePattern, Move, MoveOutcome, RenameInput, RenamePlan};
use crate::tagger::release;
use crate::tagger::undo::{FileChange, UndoEntry};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tagcore::Metadata;
use tagcore::keys::KNOWN_KEYS;
use tagcore::naming::Script;

/// One field of one file a tool would change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldChange {
    pub key: String,
    pub before: String,
    pub after: String,
}

/// What a tool would do to one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditPreview {
    pub file: FileId,
    /// Whether the tool applies to the file at all (a file name that doesn't
    /// fit a pattern doesn't).
    pub matched: bool,
    pub changes: Vec<FieldChange>,
}

/// A field an applied release changed, over the files it matched.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchField {
    pub key: String,
    /// How many files the release changes it on.
    pub files: usize,
    /// The value before the release was applied.
    pub before: FieldValue,
    /// The value the release gives.
    pub after: FieldValue,
    /// The user keeps their own value.
    pub keep: bool,
}

/// Renames to run on a worker thread.
#[derive(Debug, Clone)]
pub struct RenameJob {
    pub moves: Vec<Move>,
}

/// How a rename went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenameSummary {
    pub moved: usize,
    pub failed: usize,
    /// Sidecar files and cover art moved along.
    pub extras: usize,
    pub first_error: Option<String>,
    /// `(old, new)` paths of the files that moved, for the library.
    pub relocated: Vec<(PathBuf, PathBuf)>,
}

fn preview_of(file: FileId, before: &Metadata, after: &Metadata, matched: bool) -> EditPreview {
    EditPreview {
        file,
        matched,
        changes: release::diff_keys(before, after)
            .into_iter()
            .map(|key| FieldChange {
                before: before.display(&key),
                after: after.display(&key),
                key,
            })
            .collect(),
    }
}

/// Orders keys like the field table: well-known ones first.
fn key_rank(key: &str) -> (usize, String) {
    (
        KNOWN_KEYS
            .iter()
            .position(|known| *known == key)
            .unwrap_or(usize::MAX),
        key.to_owned(),
    )
}

/// What a set of per-file values amounts to as one cell.
fn field_value(values: &[Vec<String>]) -> FieldValue {
    match values.split_first() {
        None => FieldValue::Empty,
        Some((first, rest)) if rest.iter().all(|v| v == first) => {
            if first.is_empty() {
                FieldValue::Empty
            } else {
                FieldValue::Same(first.clone())
            }
        }
        Some(_) => FieldValue::Mixed,
    }
}

impl TaggerState {
    /// Changes whenever the files' tags, the selection or the clusters
    /// change; views derive previews from the state and cache them by this.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    // --- Undo and redo ------------------------------------------------------

    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.undo.can_undo()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.undo.can_redo()
    }

    /// Ends the current typing session: the next edit of the same field is a
    /// new undo step (the field lost focus).
    pub fn seal_edit(&mut self) {
        self.undo.seal();
    }

    /// Whether the newest undo step is a typing session still being made.
    #[must_use]
    pub fn is_typing(&self) -> bool {
        self.undo.is_open()
    }

    /// Takes back the newest edit. `false` when there is nothing to undo
    /// (or the files it touched are gone or being saved).
    pub fn undo(&mut self) -> bool {
        // Files being written can't take their tags back, and the history
        // entry would be used up all the same.
        if self.save.is_some() {
            return false;
        }
        while let Some(entry) = self.undo.undo() {
            if self.apply_history(entry, true) {
                return true;
            }
        }
        false
    }

    /// Does the newest undone edit again.
    pub fn redo(&mut self) -> bool {
        if self.save.is_some() {
            return false;
        }
        while let Some(entry) = self.undo.redo() {
            if self.apply_history(entry, false) {
                return true;
            }
        }
        false
    }

    /// Esc in a field being typed into: takes back that typing session.
    pub fn cancel_typing(&mut self) -> bool {
        self.undo.is_open() && self.undo()
    }

    fn apply_history(&mut self, entry: UndoEntry, back: bool) -> bool {
        let mut applied: Vec<FileId> = Vec::new();
        for change in entry.changes {
            let tags = if back { change.before } else { change.after };
            if let Some(file) = self.files.iter_mut().find(|f| f.id == change.file) {
                file.edited = tags;
                file.refresh_status();
                applied.push(file.id);
            }
        }
        if applied.is_empty() {
            return false;
        }
        self.edit_buffer = None;
        if self
            .lookup
            .as_ref()
            .is_some_and(|l| applied.iter().any(|id| l.targets.contains(id)))
        {
            self.lookup_reverted();
        }
        self.refresh_rows();
        self.refresh_pictures();
        true
    }

    /// The edited tags of the files `which` accepts, to compare with later.
    pub(super) fn edited_snapshot(
        &self,
        which: impl Fn(&TagFile) -> bool,
    ) -> Vec<(FileId, Metadata)> {
        self.files
            .iter()
            .filter(|f| which(f))
            .map(|f| (f.id, f.edited.clone()))
            .collect()
    }

    /// Records the difference between `before` and the files' tags now as one
    /// undo step.
    pub(super) fn record_since(&mut self, before: Vec<(FileId, Metadata)>) {
        let changes: Vec<FileChange> = before
            .into_iter()
            .filter_map(|(id, before)| {
                let after = &self.files.iter().find(|f| f.id == id)?.edited;
                (*after != before).then(|| FileChange {
                    file: id,
                    before,
                    after: after.clone(),
                })
            })
            .collect();
        self.undo.push(changes, None);
    }

    // --- Selection helpers ------------------------------------------------------

    /// The selected files' ids.
    #[must_use]
    pub fn selection_ids(&self) -> Vec<FileId> {
        self.selection.iter().copied().collect()
    }

    // --- Applying a prepared edit -------------------------------------------------

    /// The files of `ids`, in that order, that can be edited.
    fn editable<'a>(&'a self, ids: &[FileId]) -> Vec<&'a TagFile> {
        let by_id: HashMap<FileId, &TagFile> = self.files.iter().map(|f| (f.id, f)).collect();
        ids.iter()
            .filter_map(|id| by_id.get(id).copied())
            .filter(|f| f.is_editable() && f.status != FileStatus::Saving)
            .collect()
    }

    /// Sets the edited tags of the given files as one undo step; returns how
    /// many files changed.
    fn apply_edits(&mut self, edits: Vec<(FileId, Metadata)>) -> usize {
        let mut changes = Vec::new();
        for (id, tags) in edits {
            let Some(file) = self.files.iter_mut().find(|f| f.id == id) else {
                continue;
            };
            if file.edited == tags || file.status == FileStatus::Saving {
                continue;
            }
            let before = std::mem::replace(&mut file.edited, tags);
            file.refresh_status();
            changes.push(FileChange {
                file: id,
                before,
                after: file.edited.clone(),
            });
        }
        let count = changes.len();
        self.undo.push(changes, None);
        if count > 0 {
            self.edit_buffer = None;
            self.refresh_rows();
            self.refresh_pictures();
        }
        count
    }

    // --- Batch edits --------------------------------------------------------------

    fn batch_edits(
        &self,
        op: &BatchOp,
        ids: &[FileId],
    ) -> Result<Vec<(FileId, Metadata)>, BatchError> {
        let files = self.editable(ids);
        let inputs: Vec<BatchInput<'_>> = files
            .iter()
            .map(|f| BatchInput {
                path: &f.path,
                tags: &f.edited,
            })
            .collect();
        let out = op.run(&inputs)?;
        Ok(files.iter().map(|f| f.id).zip(out).collect())
    }

    /// What `op` would change on `ids` (in that order; numbering follows it).
    /// Only files it changes are listed.
    pub fn batch_preview(
        &self,
        op: &BatchOp,
        ids: &[FileId],
    ) -> Result<Vec<EditPreview>, BatchError> {
        let edits = self.batch_edits(op, ids)?;
        Ok(edits
            .iter()
            .filter_map(|(id, after)| {
                let before = &self.file(*id)?.edited;
                let preview = preview_of(*id, before, after, true);
                (!preview.changes.is_empty() || before.images != after.images).then_some(preview)
            })
            .collect())
    }

    /// Runs `op` over `ids` as one undo step; returns how many files changed.
    pub fn apply_batch(&mut self, op: &BatchOp, ids: &[FileId]) -> Result<usize, BatchError> {
        let edits = self.batch_edits(op, ids)?;
        Ok(self.apply_edits(edits))
    }

    // --- Tags from file names -------------------------------------------------------

    fn filename_edits(
        &self,
        pattern: &FilenamePattern,
        underscores: bool,
        ids: &[FileId],
    ) -> Vec<(FileId, Option<Metadata>)> {
        self.editable(ids)
            .into_iter()
            .map(|f| (f.id, pattern.apply(&f.path, &f.edited, underscores)))
            .collect()
    }

    /// What reading `ids`' file names with `pattern` would change; files
    /// whose name doesn't fit are listed as not matched.
    #[must_use]
    pub fn filename_preview(
        &self,
        pattern: &FilenamePattern,
        underscores: bool,
        ids: &[FileId],
    ) -> Vec<EditPreview> {
        self.filename_edits(pattern, underscores, ids)
            .into_iter()
            .filter_map(|(id, after)| {
                let before = &self.file(id)?.edited;
                Some(match after {
                    Some(after) => preview_of(id, before, &after, true),
                    None => EditPreview {
                        file: id,
                        matched: false,
                        changes: Vec::new(),
                    },
                })
            })
            .collect()
    }

    /// Reads the file names of `ids` into their tags as one undo step;
    /// returns how many files changed.
    pub fn apply_filename(
        &mut self,
        pattern: &FilenamePattern,
        underscores: bool,
        ids: &[FileId],
    ) -> usize {
        let edits = self
            .filename_edits(pattern, underscores, ids)
            .into_iter()
            .filter_map(|(id, tags)| Some((id, tags?)))
            .collect();
        self.apply_edits(edits)
    }

    // --- Renaming files --------------------------------------------------------------

    /// Where `ids` would go if named by `script` (from their edited tags),
    /// relative to `base` or each file's own folder.
    #[must_use]
    pub fn rename_plan(&self, script: &Script, base: Option<&Path>, ids: &[FileId]) -> RenamePlan {
        let files = self.editable(ids);
        let inputs: Vec<RenameInput<'_>> = files
            .iter()
            .map(|f| RenameInput {
                file: f.id,
                path: &f.path,
                tags: &f.edited,
            })
            .collect();
        let mut listings: HashMap<PathBuf, HashSet<String>> = HashMap::new();
        RenamePlan::build(script, base, &inputs, &mut |path| {
            let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
                return false;
            };
            listings
                .entry(dir.to_path_buf())
                .or_insert_with(|| {
                    std::fs::read_dir(dir)
                        .map(|entries| {
                            entries
                                .filter_map(Result::ok)
                                .map(|e| e.file_name().to_string_lossy().to_lowercase())
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .contains(&name.to_string_lossy().to_lowercase())
        })
    }

    /// Whether files are being renamed (saving and further renames wait).
    #[must_use]
    pub fn is_renaming(&self) -> bool {
        self.renaming
    }

    /// Takes the ready renames of `plan` to run. `None` when something else
    /// is writing or there is nothing to rename.
    pub fn begin_rename(&mut self, plan: &RenamePlan) -> Option<RenameJob> {
        if self.is_busy() {
            return None;
        }
        let moves: Vec<Move> = plan
            .ready()
            .filter(|e| {
                self.file(e.file)
                    .is_some_and(|f| f.path == e.from && f.status != FileStatus::Saving)
            })
            .map(|e| Move {
                file: e.file,
                from: e.from.clone(),
                to: e.to.clone(),
            })
            .collect();
        if moves.is_empty() {
            return None;
        }
        self.renaming = true;
        Some(RenameJob { moves })
    }

    /// Records how the renames went: the files that moved have their new
    /// paths.
    pub fn finish_rename(&mut self, outcomes: &[MoveOutcome]) -> RenameSummary {
        self.renaming = false;
        let mut summary = RenameSummary::default();
        for outcome in outcomes {
            match &outcome.result {
                Ok(()) => {
                    if let Some(file) = self.files.iter_mut().find(|f| f.id == outcome.file) {
                        file.path.clone_from(&outcome.to);
                    }
                    summary.moved += 1;
                    summary.extras += outcome.extras;
                    summary
                        .relocated
                        .push((outcome.from.clone(), outcome.to.clone()));
                }
                Err(error) => {
                    summary.failed += 1;
                    summary.first_error.get_or_insert_with(|| {
                        let name = outcome
                            .from
                            .file_name()
                            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                        format!("{name}: {error}")
                    });
                }
            }
        }
        self.reindex();
        self.refresh_all();
        summary
    }

    // --- Reviewing an applied release --------------------------------------------------

    /// The fields the applied release changes, for review. `None` while no
    /// release is applied.
    #[must_use]
    pub fn release_diff(&self) -> Option<Vec<MatchField>> {
        let lookup = self.lookup.as_ref().filter(|l| l.applied())?;
        let plan = lookup.plan.as_ref()?;
        // Per field (in display order): the (before, after) values of each file.
        type Pairs = Vec<(Vec<String>, Vec<String>)>;
        let mut per_key: BTreeMap<(usize, String), Pairs> = BTreeMap::new();
        for entry in &plan.entries {
            let (Some(assignment), Some(base)) =
                (&entry.assignment, lookup.baseline.get(&entry.file))
            else {
                continue;
            };
            let acoustid = self.file(entry.file).and_then(|f| f.acoustid.as_ref());
            let full = release::tags_for(
                base,
                &plan.release,
                assignment,
                acoustid,
                &self.settings.preserved_tags,
            );
            for key in release::diff_keys(base, &full) {
                per_key
                    .entry(key_rank(&key))
                    .or_default()
                    .push((base.get_all(&key).to_vec(), full.get_all(&key).to_vec()));
            }
        }
        Some(
            per_key
                .into_iter()
                .map(|((_, key), pairs)| {
                    let before: Vec<Vec<String>> = pairs.iter().map(|p| p.0.clone()).collect();
                    let after: Vec<Vec<String>> = pairs.iter().map(|p| p.1.clone()).collect();
                    MatchField {
                        files: pairs.len(),
                        before: field_value(&before),
                        after: field_value(&after),
                        keep: lookup.keep.contains(&key),
                        key,
                    }
                })
                .collect(),
        )
    }

    /// Keeps the files' own values of `key` instead of the release's, or
    /// takes the release's again.
    pub fn toggle_keep(&mut self, key: &str) {
        let Some(lookup) = self.lookup.as_mut().filter(|l| l.applied()) else {
            return;
        };
        if !lookup.keep.remove(key) {
            lookup.keep.insert(key.to_owned());
        }
        self.apply_plan();
    }

    /// Keeps (or takes) every changed field at once.
    pub fn set_keep_all(&mut self, keep: bool) {
        let keys: Vec<String> = self
            .release_diff()
            .map(|fields| fields.into_iter().map(|f| f.key).collect())
            .unwrap_or_default();
        let Some(lookup) = self.lookup.as_mut().filter(|l| l.applied()) else {
            return;
        };
        lookup.keep = if keep {
            keys.into_iter().collect()
        } else {
            Default::default()
        };
        self.apply_plan();
    }

    /// Matches `file` to release track `track` instead (`None`: to no track).
    /// A file that already had that track gets this file's old one.
    pub fn reassign_track(&mut self, file: FileId, track: Option<usize>) {
        let Some(lookup) = self.lookup.as_mut() else {
            return;
        };
        let Some(plan) = lookup.plan.as_mut() else {
            return;
        };
        let release = Arc::clone(&plan.release);
        let Some(index) = plan.entries.iter().position(|e| e.file == file) else {
            return;
        };
        let old = plan.entries[index].assignment.clone();
        if let Some(track) = track
            && let Some(other) = plan
                .entries
                .iter_mut()
                .find(|e| e.file != file && e.assignment.as_ref().is_some_and(|a| a.track == track))
        {
            other.assignment = old.and_then(|a| release::assignment_for(&release, a.track, 1.0));
        }
        plan.entries[index].assignment =
            track.and_then(|t| release::assignment_for(&release, t, 1.0));
        self.apply_plan();
    }

    /// Applies the chosen release again after undo took its edits back.
    pub fn reapply_release(&mut self) {
        if self
            .lookup
            .as_ref()
            .is_some_and(|l| l.plan.is_some() && !l.applied())
        {
            self.apply_plan();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{LoadedFile, TaggerState};
    use super::*;
    use crate::tagger::batch::{CaseMode, Target};
    use tagcore::file::Container;

    fn state(files: &[(&str, &[(&str, &str)])]) -> TaggerState {
        let mut state = TaggerState::new();
        let paths: Vec<PathBuf> = files.iter().map(|(p, _)| PathBuf::from(p)).collect();
        let request = state.begin_load(paths, true, None).unwrap();
        state.finish_load(
            request.generation,
            files
                .iter()
                .map(|(path, tags)| {
                    let mut set = Metadata::new();
                    for (k, v) in *tags {
                        set.add(k, *v);
                    }
                    LoadedFile {
                        path: PathBuf::from(path),
                        read: Ok((Container::Flac, set)),
                        duration_secs: Some(1.0),
                        stamp: None,
                        write_block: None,
                    }
                })
                .collect(),
        );
        state
    }

    fn ids(state: &TaggerState) -> Vec<FileId> {
        state.files().iter().map(|f| f.id).collect()
    }

    fn title(state: &TaggerState, index: usize) -> Option<String> {
        state.files()[index].edited.get("title").map(str::to_owned)
    }

    #[test]
    fn typing_through_one_files_value_is_still_one_undo_step() {
        let mut state = state(&[
            ("/m/a.flac", &[("title", "A")]),
            ("/m/b.flac", &[("title", "B")]),
        ]);
        state.select_all();
        for text in ["A", "Ab"] {
            state.set_field_text("title", text.into());
        }
        assert!(state.cancel_typing());
        assert_eq!(title(&state, 0).as_deref(), Some("A"));
        assert_eq!(title(&state, 1).as_deref(), Some("B"));
    }

    #[test]
    fn retyping_one_of_several_values_keeps_them_apart() {
        let mut state = state(&[("/m/a.flac", &[("artist", "A"), ("artist", "B")])]);
        state.select_all();
        for text in ["A; ", "A; C"] {
            state.set_field_text("artist", text.into());
        }
        assert_eq!(state.files()[0].edited.get_all("artist"), ["A", "C"]);
    }

    #[test]
    fn undo_and_redo_restore_the_tags_and_the_status() {
        let mut state = state(&[("/m/a.flac", &[("title", "A")])]);
        state.set_field_text("title", "B".into());
        assert_eq!(title(&state, 0).as_deref(), Some("B"));
        assert!(state.can_undo());
        assert!(state.undo());
        assert_eq!(title(&state, 0).as_deref(), Some("A"));
        assert_eq!(state.unsaved_count(), 0);
        assert!(state.redo());
        assert_eq!(title(&state, 0).as_deref(), Some("B"));
        assert_eq!(state.unsaved_count(), 1);
        assert!(!state.redo());
    }

    #[test]
    fn typing_is_one_undo_step_until_the_field_is_left() {
        let mut state = state(&[("/m/a.flac", &[("title", "A")])]);
        for text in ["B", "Bi", "Big"] {
            state.set_field_text("title", text.into());
        }
        state.seal_edit();
        state.set_field_text("title", "Bigger".into());
        assert!(state.undo());
        assert_eq!(title(&state, 0).as_deref(), Some("Big"));
        assert!(state.undo());
        assert_eq!(title(&state, 0).as_deref(), Some("A"));
        assert!(!state.undo());
    }

    #[test]
    fn escape_takes_back_the_typing_session_only() {
        let mut state = state(&[("/m/a.flac", &[("title", "A")])]);
        state.set_field_text("title", "B".into());
        state.seal_edit();
        state.set_field_text("album", "X".into());
        state.set_field_text("album", "XY".into());
        assert!(state.cancel_typing());
        assert_eq!(state.files()[0].edited.get("album"), None);
        assert_eq!(title(&state, 0).as_deref(), Some("B"));
        assert!(!state.cancel_typing());
    }

    #[test]
    fn undo_covers_every_selected_file_at_once() {
        let mut state = state(&[
            ("/m/a.flac", &[("title", "A")]),
            ("/m/b.flac", &[("title", "B")]),
        ]);
        state.select_all();
        state.set_field_text("title", "Same".into());
        assert!(state.undo());
        assert_eq!(title(&state, 0).as_deref(), Some("A"));
        assert_eq!(title(&state, 1).as_deref(), Some("B"));
    }

    #[test]
    fn batch_preview_and_apply_agree_and_undo_as_one_step() {
        let mut state = state(&[
            ("/m/a.flac", &[("title", "hello world")]),
            ("/m/b.flac", &[("title", "Already Fine")]),
        ]);
        let op = BatchOp::Case {
            target: Target::Field("title".into()),
            mode: CaseMode::Upper,
        };
        let all = ids(&state);
        let preview = state.batch_preview(&op, &all).unwrap();
        assert_eq!(preview.len(), 2);
        assert_eq!(preview[0].changes[0].after, "HELLO WORLD");
        assert_eq!(state.apply_batch(&op, &all), Ok(2));
        assert_eq!(title(&state, 1).as_deref(), Some("ALREADY FINE"));
        assert_eq!(
            state.apply_batch(&op, &all),
            Ok(0),
            "nothing left to change"
        );
        assert!(state.undo());
        assert_eq!(title(&state, 0).as_deref(), Some("hello world"));
        assert_eq!(title(&state, 1).as_deref(), Some("Already Fine"));
    }

    #[test]
    fn numbering_follows_the_order_given() {
        let mut state = state(&[
            ("/m/a.flac", &[("title", "A")]),
            ("/m/b.flac", &[("title", "B")]),
        ]);
        let mut order = ids(&state);
        order.reverse();
        let op = BatchOp::Number(crate::tagger::batch::NumberOptions::default());
        state.apply_batch(&op, &order).unwrap();
        assert_eq!(state.files()[1].edited.get("tracknumber"), Some("1"));
        assert_eq!(state.files()[0].edited.get("tracknumber"), Some("2"));
    }

    #[test]
    fn tags_from_file_names_skip_names_that_do_not_fit() {
        let mut state = state(&[
            ("/m/01 - First.flac", &[]),
            ("/m/Odd name.flac", &[("title", "Keep")]),
        ]);
        let pattern = FilenamePattern::parse("%tracknumber% - %title%").unwrap();
        let all = ids(&state);
        let preview = state.filename_preview(&pattern, false, &all);
        assert!(preview[0].matched && !preview[1].matched);
        assert_eq!(state.apply_filename(&pattern, false, &all), 1);
        assert_eq!(title(&state, 0).as_deref(), Some("First"));
        assert_eq!(title(&state, 1).as_deref(), Some("Keep"));
        assert!(state.undo());
        assert_eq!(title(&state, 0), None);
    }

    #[test]
    fn renaming_updates_paths_only_for_files_that_moved() {
        let mut state = state(&[
            ("/m/a.flac", &[("title", "One")]),
            ("/m/b.flac", &[("title", "Two")]),
        ]);
        let script = Script::parse("%title%").unwrap();
        let all = ids(&state);
        let plan = state.rename_plan(&script, None, &all);
        assert_eq!(plan.counts().0, 2);
        let job = state.begin_rename(&plan).unwrap();
        assert!(state.is_renaming() && state.is_busy());
        assert!(
            state.begin_save().is_empty(),
            "saving waits for the renames"
        );
        let outcomes: Vec<MoveOutcome> = job
            .moves
            .iter()
            .enumerate()
            .map(|(i, m)| MoveOutcome {
                file: m.file,
                from: m.from.clone(),
                to: m.to.clone(),
                result: if i == 0 { Ok(()) } else { Err("denied".into()) },
                extras: 0,
            })
            .collect();
        let summary = state.finish_rename(&outcomes);
        assert_eq!((summary.moved, summary.failed), (1, 1));
        assert!(summary.first_error.unwrap().contains("denied"));
        assert_eq!(state.files()[0].path, Path::new("/m/One.flac"));
        assert_eq!(state.files()[1].path, Path::new("/m/b.flac"));
        assert!(state.file_at(Path::new("/m/One.flac")).is_some());
        assert!(state.file_at(Path::new("/m/a.flac")).is_none());
        assert!(!state.is_renaming());
    }
}
