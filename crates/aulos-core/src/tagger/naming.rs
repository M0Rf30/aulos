// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! File names and tags, both ways.
//!
//! * **Tags → file name** ([`RenamePlan`], [`execute`]): a Picard naming script
//!   (`tagcore::naming`) turns each file's tags into a new path; the plan lists
//!   what would move where and which moves collide, and [`execute`] performs
//!   them without ever overwriting a file, taking sidecar files (`.lrc`,
//!   `.cue`, cover art) along when asked.
//! * **File name → tags** ([`FilenamePattern`]): a pattern such as
//!   `%tracknumber% - %title%` is matched against the end of a file's path
//!   (`%artist%/%album%/%tracknumber% - %title%` also reads the folders) and
//!   yields the fields it found.

use super::edit;
use super::file::FileId;
use crate::fl;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use tagcore::Metadata;
pub use tagcore::naming::{NamingError, Script};

/// The script a fresh rename form starts with.
pub const DEFAULT_RENAME_SCRIPT: &str = "$num(%tracknumber%,2) - %title%";

/// Ready-made scripts offered next to the script box.
pub const RENAME_PRESETS: &[&str] = &[
    "$num(%tracknumber%,2) - %title%",
    "%artist% - %title%",
    "$if($gt(%totaldiscs%,1),%discnumber%-)$num(%tracknumber%,2) %artist% - %title%",
    "$if2(%albumartist%,%artist%)/%album%/$if($gt(%totaldiscs%,1),%discnumber%-)$num(%tracknumber%,2) %title%",
    "$if2(%albumartist%,%artist%)/$if(%date%,$left(%date%,4) - )%album%/$if($gt(%totaldiscs%,1),%discnumber%-)$num(%tracknumber%,2) - %title%",
];

/// What a file is renamed from.
#[derive(Debug, Clone, Copy)]
pub struct RenameInput<'a> {
    pub file: FileId,
    pub path: &'a Path,
    /// The tags the name is built from (the edited ones).
    pub tags: &'a Metadata,
}

/// Why a rename can't happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    /// Another file of the plan gets the same name.
    Duplicate,
    /// A file that is not part of the plan is already there.
    Exists,
}

/// What a rename does to one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameState {
    /// The name does not change.
    Unchanged,
    Ready,
    Conflict(Conflict),
}

/// One file's new path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameEntry {
    pub file: FileId,
    pub from: PathBuf,
    pub to: PathBuf,
    pub state: RenameState,
}

/// What renaming a set of files from their tags would do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenamePlan {
    pub entries: Vec<RenameEntry>,
}

/// The name a path is compared by: lower case, and rebuilt from its components so
/// that `/m/a.flac` and `/m\a.flac` (a joined path on Windows) are the same name.
fn key_of(path: &Path) -> String {
    path.components()
        .collect::<PathBuf>()
        .to_string_lossy()
        .to_lowercase()
}

impl RenamePlan {
    /// Renders `script` for every input and checks the result. With `base`,
    /// the script's paths are relative to that folder (files may move
    /// between folders); without, to each file's own folder.
    ///
    /// `exists` tells whether a path is taken on disk. Two names that differ
    /// only in letter case count as the same name (case-insensitive file
    /// systems), so a case-only change of a file's own name is a rename, not
    /// a collision.
    pub fn build(
        script: &Script,
        base: Option<&Path>,
        inputs: &[RenameInput<'_>],
        exists: &mut dyn FnMut(&Path) -> bool,
    ) -> Self {
        let mut entries: Vec<RenameEntry> = inputs
            .iter()
            .map(|input| {
                let extension = input.path.extension().and_then(|e| e.to_str());
                let relative = script.render_file(input.tags, extension);
                let folder = base
                    .map(Path::to_path_buf)
                    .or_else(|| input.path.parent().map(Path::to_path_buf))
                    .unwrap_or_default();
                let mut to = folder.join(relative);
                if let Some(ext) = input.path.extension() {
                    let mut name = to.file_name().map(|n| n.to_os_string()).unwrap_or_default();
                    name.push(".");
                    name.push(ext);
                    to.set_file_name(name);
                }
                let state = if to == input.path {
                    RenameState::Unchanged
                } else {
                    RenameState::Ready
                };
                RenameEntry {
                    file: input.file,
                    from: input.path.to_path_buf(),
                    to,
                    state,
                }
            })
            .collect();

        // Names taken by more than one file of the plan.
        let mut by_target: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, entry) in entries.iter().enumerate() {
            by_target.entry(key_of(&entry.to)).or_default().push(i);
        }
        for indexes in by_target.values().filter(|v| v.len() > 1) {
            for &i in indexes {
                if entries[i].state == RenameState::Ready {
                    entries[i].state = RenameState::Conflict(Conflict::Duplicate);
                }
            }
        }

        // Names taken on disk by something that stays where it is. A file
        // of the plan that moves away frees its name for the others.
        let leaving: HashSet<String> = entries
            .iter()
            .filter(|e| e.state != RenameState::Unchanged)
            .map(|e| key_of(&e.from))
            .collect();
        for entry in entries.iter_mut().filter(|e| e.state == RenameState::Ready) {
            let own = key_of(&entry.from) == key_of(&entry.to);
            if !own && !leaving.contains(&key_of(&entry.to)) && exists(&entry.to) {
                entry.state = RenameState::Conflict(Conflict::Exists);
            }
        }
        Self { entries }
    }

    /// The renames that can be carried out.
    pub fn ready(&self) -> impl Iterator<Item = &RenameEntry> {
        self.entries
            .iter()
            .filter(|e| e.state == RenameState::Ready)
    }

    /// `(ready, unchanged, conflicts)`.
    #[must_use]
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut counts = (0, 0, 0);
        for entry in &self.entries {
            match entry.state {
                RenameState::Ready => counts.0 += 1,
                RenameState::Unchanged => counts.1 += 1,
                RenameState::Conflict(_) => counts.2 += 1,
            }
        }
        counts
    }
}

// --- Doing the renames -------------------------------------------------------

/// File extensions that belong to an audio file of the same name and move
/// with it.
pub const SIDECAR_EXTENSIONS: &[&str] = &["lrc", "srt", "cue", "txt", "nfo", "log"];

/// Folder-level cover art that follows the music into its new folder.
pub const ART_STEMS: &[&str] = &["cover", "folder", "front", "back", "albumart", "album"];
const ART_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];

/// What [`execute`] also does besides renaming the audio files.
#[derive(Debug, Clone, Default)]
pub struct RenameOptions {
    /// Take files with the same name and a sidecar extension
    /// ([`SIDECAR_EXTENSIONS`], and cover images named like the track) along.
    pub companions: bool,
    /// Take the folder's cover art ([`ART_STEMS`]) to the new folder: moved
    /// when no audio file stays behind, else copied.
    pub cover_art: bool,
    /// Remove the folders a move left empty, up to (not including) `root`.
    pub remove_empty_folders: bool,
    /// Where removing empty folders stops; without it, only the emptied
    /// folder itself is removed.
    pub root: Option<PathBuf>,
}

/// A file to move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub file: FileId,
    pub from: PathBuf,
    pub to: PathBuf,
}

/// How one move went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveOutcome {
    pub file: FileId,
    pub from: PathBuf,
    pub to: PathBuf,
    pub result: Result<(), String>,
    /// Sidecar files and cover art that went (or were copied) along.
    pub extras: usize,
}

/// Moves one file, copying across file systems. Never replaces `to`.
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    // A case-only rename has stepped aside first, so a name that exists is
    // always another file, also one that differs only in case.
    if to.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already exists", to.display()),
        ));
    }
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => copy_over(from, to),
        Err(e) => Err(e),
    }
}

/// A move to another file system: all or nothing, keeping the modification
/// time (the editor tells by it whether a file changed since it was read).
fn copy_over(from: &Path, to: &Path) -> io::Result<()> {
    let modified = std::fs::metadata(from).and_then(|m| m.modified());
    std::fs::copy(from, to)
        .and_then(|_| std::fs::remove_file(from))
        .inspect_err(|_| {
            // Half a copy, or a second one next to the source.
            let _ = std::fs::remove_file(to);
        })?;
    if let Ok(modified) = modified {
        let _ = std::fs::File::options()
            .write(true)
            .open(to)
            .and_then(|file| file.set_modified(modified));
    }
    Ok(())
}

fn temp_name(path: &Path, n: usize) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.aulos-rename-{n}"))
}

/// The files of `dir`, by lower-case name.
fn listing(dir: &Path) -> HashMap<String, PathBuf> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path()))
                .collect()
        })
        .unwrap_or_default()
}

/// The sidecar files of the audio file `from` (same name, other extension).
fn companions_of(from: &Path, files: &HashMap<String, PathBuf>) -> Vec<(PathBuf, String)> {
    let Some(stem) = from.file_stem().map(|s| s.to_string_lossy().to_lowercase()) else {
        return Vec::new();
    };
    SIDECAR_EXTENSIONS
        .iter()
        .chain(ART_EXTENSIONS)
        .filter_map(|ext| {
            files
                .get(&format!("{stem}.{ext}"))
                .map(|path| (path.clone(), (*ext).to_owned()))
        })
        .collect()
}

/// Why `file` cannot be renamed here, when it cannot: a platform that lets
/// the app rewrite it only through a copy (Android's scoped storage) has
/// nothing to rename, and renaming the copy would cut it from the original.
fn not_renamable(file: &Path) -> Option<String> {
    match crate::edit_staging::plan(file) {
        crate::edit_staging::EditPlan::InPlace => None,
        crate::edit_staging::EditPlan::Staged { .. } => Some(fl!("tagger-rename-copy-only")),
        crate::edit_staging::EditPlan::Unavailable(reason) => Some(reason),
    }
}

/// Carries out `moves` and returns how each went, in the same order. Files
/// that take another's name in the same batch wait until it is free, and swaps go
/// through a temporary name, so nothing is ever overwritten; a move whose
/// target exists fails instead of replacing it. Folders are created as
/// needed.
#[must_use]
pub fn execute(moves: &[Move], options: &RenameOptions) -> Vec<MoveOutcome> {
    let (order, aside) = move_order(
        moves
            .iter()
            .map(|m| (m.from.as_path(), m.to.as_path()))
            .collect::<Vec<_>>()
            .as_slice(),
    );
    let mut current: Vec<PathBuf> = moves.iter().map(|m| m.from.clone()).collect();
    let mut results: Vec<Result<(), String>> = moves
        .iter()
        .map(|m| not_renamable(&m.from).map_or(Ok(()), Err))
        .collect();
    for i in aside {
        if results[i].is_ok() {
            let temp = temp_name(&moves[i].from, i);
            match move_file(&moves[i].from, &temp) {
                Ok(()) => current[i] = temp,
                Err(e) => results[i] = Err(e.to_string()),
            }
        }
    }
    for i in order {
        if results[i].is_err() {
            continue;
        }
        let m = &moves[i];
        let placed =
            m.to.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| move_file(&current[i], &m.to));
        results[i] = placed.map_err(|e| {
            // Put a file that stepped aside back, unless its name is taken by
            // now; then say where it is.
            if current[i] != m.from
                && (m.from.exists() || std::fs::rename(&current[i], &m.from).is_err())
            {
                return format!("{e} ({})", current[i].display());
            }
            e.to_string()
        });
    }
    let mut outcomes: Vec<MoveOutcome> = moves
        .iter()
        .zip(results)
        .map(|(m, result)| MoveOutcome {
            file: m.file,
            from: m.from.clone(),
            to: m.to.clone(),
            result,
            extras: 0,
        })
        .collect();
    if options.companions {
        move_companions(&mut outcomes);
    }

    // Folder-level follow-ups.
    let mut folders: Vec<(PathBuf, PathBuf)> = Vec::new();
    for o in outcomes.iter().filter(|o| o.result.is_ok()) {
        if let (Some(from), Some(to)) = (o.from.parent(), o.to.parent())
            && from != to
            && !folders.iter().any(|(f, t)| f == from && t == to)
        {
            folders.push((from.to_path_buf(), to.to_path_buf()));
        }
    }
    if options.cover_art {
        for (n, (from, to)) in folders.iter().enumerate() {
            // A folder split over several others: each gets the art.
            let shared = folders[n + 1..].iter().any(|(f, _)| f == from);
            let extras = move_cover_art(from, to, shared);
            if extras > 0
                && let Some(o) = outcomes
                    .iter_mut()
                    .find(|o| o.result.is_ok() && o.from.parent() == Some(from))
            {
                o.extras += extras;
            }
        }
    }
    if options.remove_empty_folders {
        for (from, _) in &folders {
            remove_empty_up(from, options.root.as_deref());
        }
    }
    outcomes
}

/// The order in which to make `moves` (from, to), so that a name is free by
/// the time another file takes it, and the files that have to step aside
/// first: one of every circle, and those that only change the case.
fn move_order(moves: &[(&Path, &Path)]) -> (Vec<usize>, Vec<usize>) {
    let holders: HashMap<String, usize> = moves
        .iter()
        .enumerate()
        .map(|(i, (from, _))| (key_of(from), i))
        .collect();
    let mut order = Vec::with_capacity(moves.len());
    let mut aside = Vec::new();
    let mut visited = vec![false; moves.len()];
    for start in 0..moves.len() {
        let mut chain = Vec::new();
        let mut next = Some(start);
        while let Some(i) = next {
            if visited[i] {
                if chain.contains(&i) {
                    aside.push(i);
                }
                break;
            }
            visited[i] = true;
            chain.push(i);
            next = holders.get(&key_of(moves[i].1)).copied();
        }
        order.extend(chain.into_iter().rev());
    }
    (order, aside)
}

/// Takes the sidecar files of every renamed track along, in the same order
/// as the audio: in a renumbering or a swap, the name one needs is
/// still held by another's. A sidecar whose target stays taken is left alone.
fn move_companions(outcomes: &mut [MoveOutcome]) {
    let mut listings: HashMap<PathBuf, HashMap<String, PathBuf>> = HashMap::new();
    let mut sources: HashSet<PathBuf> = HashSet::new();
    let mut targets: HashSet<String> = HashSet::new();
    // (outcome, source, target)
    let mut moves: Vec<(usize, PathBuf, PathBuf)> = Vec::new();
    for (i, o) in outcomes.iter().enumerate() {
        let (Ok(()), Some(dir)) = (&o.result, o.from.parent()) else {
            continue;
        };
        let files = listings
            .entry(dir.to_path_buf())
            .or_insert_with(|| listing(dir));
        for (source, ext) in companions_of(&o.from, files) {
            let target = o.to.with_extension(&ext);
            if source != target && !sources.contains(&source) && targets.insert(key_of(&target)) {
                sources.insert(source.clone());
                moves.push((i, source, target));
            }
        }
    }

    // Drop the moves onto a name nobody is leaving, and then those that
    // were waiting on them.
    loop {
        let leaving: HashSet<String> = moves.iter().map(|(_, from, _)| key_of(from)).collect();
        let before = moves.len();
        moves.retain(|(_, _, to)| !to.exists() || leaving.contains(&key_of(to)));
        if moves.len() == before {
            break;
        }
    }

    let paths: Vec<(&Path, &Path)> = moves
        .iter()
        .map(|(_, from, to)| (from.as_path(), to.as_path()))
        .collect();
    let (order, aside) = move_order(&paths);
    let mut current: Vec<PathBuf> = moves.iter().map(|(_, from, _)| from.clone()).collect();
    for n in aside {
        let temp = temp_name(&moves[n].1, n);
        if move_file(&moves[n].1, &temp).is_ok() {
            current[n] = temp;
        }
    }
    for n in order {
        let (i, from, to) = &moves[n];
        if !to.exists() && move_file(&current[n], to).is_ok() {
            outcomes[*i].extras += 1;
        } else if current[n] != *from && !from.exists() {
            let _ = std::fs::rename(&current[n], from);
        }
    }
}

/// Moves (no audio left behind) or copies (audio left, or `shared` with
/// another destination) the folder art of `from` to `to`; returns how many
/// files it handled.
fn move_cover_art(from: &Path, to: &Path, shared: bool) -> usize {
    let files = listing(from);
    let target_files = listing(to);
    let keep = shared || files.values().any(|p| super::jobs::is_audio_path(p));
    let mut handled = 0;
    for stem in ART_STEMS {
        for ext in ART_EXTENSIONS {
            let name = format!("{stem}.{ext}");
            let (Some(source), None) = (files.get(&name), target_files.get(&name)) else {
                continue;
            };
            let target = to.join(source.file_name().unwrap_or_default());
            let done = if keep {
                std::fs::copy(source, &target).is_ok()
            } else {
                move_file(source, &target).is_ok()
            };
            handled += usize::from(done);
        }
    }
    handled
}

/// Removes `dir` when it is empty, then its parents likewise, stopping at
/// `root` (never removed). Without a `root` only `dir` is considered.
fn remove_empty_up(dir: &Path, root: Option<&Path>) {
    let mut dir = dir.to_path_buf();
    loop {
        if root.is_some_and(|r| dir == r) || std::fs::remove_dir(&dir).is_err() {
            return;
        }
        let Some(root) = root else { return };
        match dir.parent() {
            Some(parent) if parent.starts_with(root) => dir = parent.to_path_buf(),
            _ => return,
        }
    }
}

// --- File name -> tags --------------------------------------------------------

/// Why a file name pattern can't be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternError {
    /// The pattern is empty.
    Empty,
    /// It names no field.
    NoFields,
    /// A `%` is not closed, or the name between two `%` is not a field name.
    BadVariable(String),
    /// Two fields touch with nothing between them to tell where one ends.
    AdjacentFields(String, String),
}

/// One part of a path component of a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Field(String),
    Ignore,
}

/// A pattern such as `%tracknumber% - %title%` for reading tags off a file
/// name. A `/` splits it into folder levels read from the end of the path:
/// `%artist%/%album%/%tracknumber% - %title%` takes the artist from the
/// grandparent folder, the album from the parent folder and the rest from
/// the file name (without its extension).
#[derive(Debug, Clone)]
pub struct FilenamePattern {
    levels: Vec<Level>,
}

#[derive(Debug, Clone)]
struct Level {
    regex: Regex,
    /// The field of each capture group, in order.
    fields: Vec<String>,
}

/// The shorthand names accepted next to real tag names.
fn alias(name: &str) -> &str {
    match name {
        "track" | "tracknr" | "tracknum" => "tracknumber",
        "disc" | "discnr" | "discnum" => "discnumber",
        "year" => "date",
        "tracktotal" => "totaltracks",
        "disctotal" => "totaldiscs",
        other => other,
    }
}

/// Fields that hold a number: matched as digits, so `01 Title` and
/// `1-02 Title` split where a person would.
fn is_numeric_field(key: &str) -> bool {
    matches!(
        key,
        "tracknumber" | "discnumber" | "totaltracks" | "totaldiscs"
    )
}

fn parse_level(text: &str) -> Result<Vec<Part>, PatternError> {
    let mut parts = Vec::new();
    let mut literal = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            literal.push(c);
            continue;
        }
        let mut name = String::new();
        let mut closed = false;
        for c in chars.by_ref() {
            if c == '%' {
                closed = true;
                break;
            }
            name.push(c);
        }
        if !closed {
            return Err(PatternError::BadVariable(name));
        }
        if name.is_empty() {
            // `%%` is a literal percent sign.
            literal.push('%');
            continue;
        }
        if !literal.is_empty() {
            parts.push(Part::Text(std::mem::take(&mut literal)));
        }
        let lower = name.trim().to_ascii_lowercase();
        if lower == "ignore" || lower == "_" {
            parts.push(Part::Ignore);
            continue;
        }
        let key = edit::normalize_key(alias(&lower))
            .filter(|k| !k.starts_with('~'))
            .ok_or_else(|| PatternError::BadVariable(name.clone()))?;
        parts.push(Part::Field(key));
    }
    if !literal.is_empty() {
        parts.push(Part::Text(literal));
    }
    Ok(parts)
}

impl FilenamePattern {
    /// Parses `text`.
    pub fn parse(text: &str) -> Result<Self, PatternError> {
        if text.trim().is_empty() {
            return Err(PatternError::Empty);
        }
        let mut levels = Vec::new();
        let mut any_field = false;
        for level in text.split('/') {
            let parts = parse_level(level)?;
            let mut source = String::from("^");
            let mut fields = Vec::new();
            let mut previous: Option<&Part> = None;
            for part in &parts {
                match (previous, part) {
                    (Some(Part::Field(a)), Part::Field(b)) if !is_numeric_field(a) => {
                        return Err(PatternError::AdjacentFields(a.clone(), b.clone()));
                    }
                    (Some(Part::Field(a)), Part::Ignore) | (Some(Part::Ignore), Part::Field(a))
                        if !is_numeric_field(a) =>
                    {
                        return Err(PatternError::AdjacentFields(a.clone(), "ignore".into()));
                    }
                    _ => {}
                }
                match part {
                    Part::Text(t) => source.push_str(&regex::escape(t)),
                    Part::Field(key) => {
                        any_field = true;
                        source.push_str(if is_numeric_field(key) {
                            r"(\d+)"
                        } else {
                            "(.+?)"
                        });
                        fields.push(key.clone());
                    }
                    Part::Ignore => source.push_str(".+?"),
                }
                previous = Some(part);
            }
            source.push('$');
            let regex =
                Regex::new(&source).map_err(|e| PatternError::BadVariable(e.to_string()))?;
            levels.push(Level { regex, fields });
        }
        if !any_field {
            return Err(PatternError::NoFields);
        }
        Ok(Self { levels })
    }

    /// The fields the pattern sets, in order of appearance, without repeats.
    #[must_use]
    pub fn fields(&self) -> Vec<&str> {
        let mut seen = Vec::new();
        for field in self.levels.iter().flat_map(|l| &l.fields) {
            if !seen.contains(&field.as_str()) {
                seen.push(field.as_str());
            }
        }
        seen
    }

    /// The fields read off `path`, or `None` when its name (and folders)
    /// don't fit the pattern. Values are trimmed; empty ones are left out.
    /// With `underscores_to_spaces`, `_` in a value becomes a space.
    #[must_use]
    pub fn read(&self, path: &Path, underscores_to_spaces: bool) -> Option<Vec<(String, String)>> {
        let mut names: Vec<String> = Vec::new();
        names.push(path.file_stem()?.to_string_lossy().into_owned());
        let mut dir = path.parent();
        while names.len() < self.levels.len() {
            let current = dir?;
            names.push(current.file_name()?.to_string_lossy().into_owned());
            dir = current.parent();
        }
        let mut found: Vec<(String, String)> = Vec::new();
        for (level, name) in self.levels.iter().zip(names.iter().rev()) {
            let caps = level.regex.captures(name)?;
            for (field, cap) in level.fields.iter().zip(caps.iter().skip(1)) {
                let mut value = cap?.as_str().trim().to_owned();
                if underscores_to_spaces {
                    value = value.replace('_', " ").trim().to_owned();
                }
                if value.is_empty() {
                    continue;
                }
                found.retain(|(k, _)| k != field);
                found.push((field.clone(), value));
            }
        }
        Some(found)
    }

    /// `tags` with the fields read off `path` set; `None` when the name
    /// doesn't fit the pattern.
    #[must_use]
    pub fn apply(
        &self,
        path: &Path,
        tags: &Metadata,
        underscores_to_spaces: bool,
    ) -> Option<Metadata> {
        let found = self.read(path, underscores_to_spaces)?;
        let mut out = tags.clone();
        for (key, value) in found {
            edit::apply_text(&mut out, &key, &value, false);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A scratch folder removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "aulos-naming-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self, rel: &str) -> PathBuf {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, rel).unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tags(title: &str, number: &str) -> Metadata {
        let mut m = Metadata::new();
        m.set("title", title);
        m.set("tracknumber", number);
        m.set("artist", "Band");
        m.set("album", "Album");
        m
    }

    fn plan(
        script: &str,
        base: Option<&Path>,
        files: &[(FileId, &str, Metadata)],
        taken: &[&str],
    ) -> RenamePlan {
        let script = Script::parse(script).unwrap();
        let inputs: Vec<RenameInput<'_>> = files
            .iter()
            .map(|(file, path, tags)| RenameInput {
                file: *file,
                path: Path::new(path),
                tags,
            })
            .collect();
        RenamePlan::build(&script, base, &inputs, &mut |p| {
            taken.iter().any(|t| Path::new(t) == p)
        })
    }

    #[test]
    fn names_come_from_the_tags_and_keep_the_extension() {
        let p = plan(
            "$num(%tracknumber%,2) - %title%",
            None,
            &[(1, "/m/a/old.flac", tags("Song. Part 2", "3"))],
            &[],
        );
        assert_eq!(p.entries[0].to, Path::new("/m/a/03 - Song. Part 2.flac"));
        assert_eq!(p.entries[0].state, RenameState::Ready);
    }

    #[test]
    fn a_base_folder_makes_paths_relative_to_it() {
        let p = plan(
            "%artist%/%album%/%title%",
            Some(Path::new("/lib")),
            &[(1, "/inbox/x.mp3", tags("T", "1"))],
            &[],
        );
        assert_eq!(p.entries[0].to, Path::new("/lib/Band/Album/T.mp3"));
    }

    #[test]
    fn unchanged_names_are_not_renames() {
        let p = plan(
            "%title%",
            None,
            &[(1, "/m/T.flac", tags("T", "1"))],
            &["/m/T.flac"],
        );
        assert_eq!(p.entries[0].state, RenameState::Unchanged);
        assert_eq!(p.counts(), (0, 1, 0));
    }

    #[test]
    fn two_files_with_one_name_collide_even_in_another_case() {
        let p = plan(
            "%title%",
            None,
            &[
                (1, "/m/a.flac", tags("Same", "1")),
                (2, "/m/b.flac", tags("SAME", "2")),
                (3, "/m/c.flac", tags("Other", "3")),
            ],
            &[],
        );
        assert_eq!(
            p.entries[0].state,
            RenameState::Conflict(Conflict::Duplicate)
        );
        assert_eq!(
            p.entries[1].state,
            RenameState::Conflict(Conflict::Duplicate)
        );
        assert_eq!(p.entries[2].state, RenameState::Ready);
    }

    #[test]
    fn an_existing_outsider_blocks_but_a_leaving_file_does_not() {
        let blocked = plan(
            "%title%",
            None,
            &[(1, "/m/a.flac", tags("Taken", "1"))],
            &["/m/Taken.flac"],
        );
        assert_eq!(
            blocked.entries[0].state,
            RenameState::Conflict(Conflict::Exists)
        );
        // b.flac takes a.flac's name while a.flac becomes c.flac.
        let shift = plan(
            "%title%",
            None,
            &[
                (1, "/m/a.flac", tags("c", "1")),
                (2, "/m/b.flac", tags("a", "2")),
            ],
            &["/m/a.flac", "/m/b.flac"],
        );
        assert_eq!(shift.counts(), (2, 0, 0));
    }

    #[test]
    fn a_case_only_change_is_a_rename() {
        let p = plan(
            "%title%",
            None,
            &[(1, "/m/song.flac", tags("Song", "1"))],
            &["/m/song.flac"],
        );
        assert_eq!(p.entries[0].state, RenameState::Ready);
    }

    #[test]
    fn execute_swaps_names_without_overwriting() {
        let dir = Scratch::new();
        let a = dir.file("a.flac");
        let b = dir.file("b.flac");
        let outcomes = execute(
            &[
                Move {
                    file: 1,
                    from: a.clone(),
                    to: b.clone(),
                },
                Move {
                    file: 2,
                    from: b.clone(),
                    to: a.clone(),
                },
            ],
            &RenameOptions::default(),
        );
        assert!(outcomes.iter().all(|o| o.result.is_ok()), "{outcomes:?}");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "b.flac");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "a.flac");
    }

    #[test]
    fn companion_files_follow_a_renumbering_and_a_swap() {
        let options = RenameOptions {
            companions: true,
            ..RenameOptions::default()
        };
        let run = |names: &[(&str, &str)]| {
            let dir = Scratch::new();
            let moves: Vec<Move> = names
                .iter()
                .map(|(from, to)| {
                    dir.file(&format!("{from}.lrc"));
                    Move {
                        file: 1,
                        from: dir.file(&format!("{from}.flac")),
                        to: dir.0.join(format!("{to}.flac")),
                    }
                })
                .collect();
            let outcomes = execute(&moves, &options);
            assert!(outcomes.iter().all(|o| o.result.is_ok()), "{outcomes:?}");
            for (from, to) in names {
                assert_eq!(
                    std::fs::read_to_string(dir.0.join(format!("{to}.lrc"))).unwrap(),
                    format!("{from}.lrc")
                );
            }
        };
        run(&[("01", "02"), ("02", "03")]);
        run(&[("a", "b"), ("b", "a")]);
    }

    #[test]
    fn execute_refuses_to_replace_a_file_and_leaves_the_source() {
        let dir = Scratch::new();
        let a = dir.file("a.flac");
        let b = dir.file("b.flac");
        let outcomes = execute(
            &[Move {
                file: 1,
                from: a.clone(),
                to: b.clone(),
            }],
            &RenameOptions::default(),
        );
        assert!(outcomes[0].result.is_err());
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a.flac");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "b.flac");
    }

    #[test]
    fn execute_moves_sidecars_and_art_and_prunes_folders() {
        let dir = Scratch::new();
        let song = dir.file("inbox/x/song.flac");
        dir.file("inbox/x/song.lrc");
        dir.file("inbox/x/cover.jpg");
        dir.file("inbox/x/notes.pdf");
        let target = dir.0.join("lib/Band/Album/01 Song.flac");
        let outcomes = execute(
            &[Move {
                file: 1,
                from: song,
                to: target.clone(),
            }],
            &RenameOptions {
                companions: true,
                cover_art: true,
                remove_empty_folders: true,
                root: Some(dir.0.clone()),
            },
        );
        assert!(outcomes[0].result.is_ok(), "{outcomes:?}");
        assert_eq!(outcomes[0].extras, 2);
        assert!(target.exists());
        assert!(dir.0.join("lib/Band/Album/01 Song.lrc").exists());
        assert!(dir.0.join("lib/Band/Album/cover.jpg").exists());
        // The folder still holds notes.pdf, so it stays.
        assert!(dir.0.join("inbox/x/notes.pdf").exists());
        assert!(!dir.0.join("inbox/x/cover.jpg").exists());
    }

    #[test]
    fn emptied_folders_are_removed_up_to_the_root() {
        let dir = Scratch::new();
        let song = dir.file("inbox/x/song.flac");
        let outcomes = execute(
            &[Move {
                file: 1,
                from: song,
                to: dir.0.join("lib/song.flac"),
            }],
            &RenameOptions {
                remove_empty_folders: true,
                root: Some(dir.0.clone()),
                ..RenameOptions::default()
            },
        );
        assert!(outcomes[0].result.is_ok());
        assert!(!dir.0.join("inbox").exists());
        assert!(dir.0.exists());
    }

    #[test]
    fn art_is_copied_when_audio_stays_behind() {
        let dir = Scratch::new();
        let moved = dir.file("a/one.flac");
        dir.file("a/two.flac");
        dir.file("a/folder.png");
        let outcomes = execute(
            &[Move {
                file: 1,
                from: moved,
                to: dir.0.join("b/one.flac"),
            }],
            &RenameOptions {
                cover_art: true,
                ..RenameOptions::default()
            },
        );
        assert!(outcomes[0].result.is_ok());
        assert!(dir.0.join("a/folder.png").exists());
        assert!(dir.0.join("b/folder.png").exists());
    }

    fn read(pattern: &str, path: &str) -> Option<Vec<(String, String)>> {
        FilenamePattern::parse(pattern)
            .unwrap()
            .read(Path::new(path), false)
    }

    fn pairs(items: &[(&str, &str)]) -> Option<Vec<(String, String)>> {
        Some(
            items
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        )
    }

    #[test]
    fn a_pattern_reads_the_file_name() {
        assert_eq!(
            read("%tracknumber% - %title%", "/m/01 - Hello - World.flac"),
            pairs(&[("tracknumber", "01"), ("title", "Hello - World")])
        );
        assert_eq!(read("%tracknumber% - %title%", "/m/Hello.flac"), None);
    }

    #[test]
    fn a_pattern_can_read_folders_too() {
        assert_eq!(
            read(
                "%artist%/%album%/%track%-%title%",
                "/m/The Band/Great Album/7-Song.mp3"
            ),
            pairs(&[
                ("artist", "The Band"),
                ("album", "Great Album"),
                ("tracknumber", "7"),
                ("title", "Song")
            ])
        );
        assert_eq!(read("%artist%/%title%", "song.flac"), None);
    }

    #[test]
    fn numeric_fields_may_touch_the_next_field() {
        assert_eq!(
            read("%discnumber%%tracknumber% %title%", "/m/101 Intro.flac").map(|v| v.len()),
            Some(3)
        );
        assert_eq!(
            FilenamePattern::parse("%artist%%title%").unwrap_err(),
            PatternError::AdjacentFields("artist".into(), "title".into())
        );
    }

    #[test]
    fn bad_patterns_are_reported() {
        assert_eq!(
            FilenamePattern::parse("  ").unwrap_err(),
            PatternError::Empty
        );
        assert_eq!(
            FilenamePattern::parse("just text").unwrap_err(),
            PatternError::NoFields
        );
        assert!(matches!(
            FilenamePattern::parse("%title").unwrap_err(),
            PatternError::BadVariable(_)
        ));
        assert!(matches!(
            FilenamePattern::parse("%bad name%").unwrap_err(),
            PatternError::BadVariable(_)
        ));
    }

    #[test]
    fn ignore_skips_text_and_underscores_can_become_spaces() {
        let pattern = FilenamePattern::parse("%ignore% - %title%").unwrap();
        assert_eq!(
            pattern.read(Path::new("/m/x - Some_Title.flac"), true),
            pairs(&[("title", "Some Title")])
        );
        assert_eq!(pattern.fields(), vec!["title"]);
    }

    #[test]
    fn apply_sets_only_the_fields_found() {
        let pattern = FilenamePattern::parse("%artist% - %title%").unwrap();
        let mut before = Metadata::new();
        before.set("album", "Kept");
        before.set("title", "Old");
        let after = pattern
            .apply(Path::new("/m/Band - New.flac"), &before, false)
            .unwrap();
        assert_eq!(after.get("title"), Some("New"));
        assert_eq!(after.get("artist"), Some("Band"));
        assert_eq!(after.get("album"), Some("Kept"));
    }
}
