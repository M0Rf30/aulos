// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Batch edits: one operation run over a list of files' tags.
//!
//! Each [`BatchOp`] takes the tags of every listed file (in the order given,
//! which matters for numbering) and returns the tags after the operation.
//! Nothing is written: the editor diffs the result against the current tags
//! to show a preview, and applies it as one undoable edit.

use super::edit;
use regex::{NoExpand, Regex, RegexBuilder};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tagcore::Metadata;
use tagcore::keys;

/// A file's tags, with the path (its folder drives numbering).
#[derive(Debug, Clone, Copy)]
pub struct BatchInput<'a> {
    pub path: &'a Path,
    pub tags: &'a Metadata,
}

/// The fields an operation works on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// One field, by tag name.
    Field(String),
    /// Every text field: all but identifiers (`musicbrainz_*`, `acoustid_*`),
    /// ReplayGain and the numeric and date fields.
    AllText,
}

/// How letters are re-cased.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseMode {
    /// `The Title Of A Song`, small words kept lower-case.
    Title,
    /// `The title of a song`.
    Sentence,
    Upper,
    Lower,
}

/// What happens when the destination field already has a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyMode {
    /// The destination is replaced.
    Overwrite,
    /// The destination is only filled when empty.
    OnlyIfEmpty,
    /// The source is added after the destination's value.
    Append,
    /// The source is added before the destination's value.
    Prepend,
}

/// When track numbering starts over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restart {
    /// One run through all the files.
    Never,
    /// At every folder.
    PerFolder,
    /// At every disc number (as the files have it after disc numbering).
    PerDisc,
}

/// How disc numbers are given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscNumbering {
    /// Leave `discnumber` as it is.
    Keep,
    /// One disc per folder, in the order the folders first appear.
    PerFolder { start: u32 },
}

/// Settings of [`BatchOp::Number`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NumberOptions {
    pub start: u32,
    pub restart: Restart,
    /// Write `totaltracks` (how many files each run holds).
    pub set_total_tracks: bool,
    pub discs: DiscNumbering,
    /// Write `totaldiscs` (only with disc numbering).
    pub set_total_discs: bool,
}

impl Default for NumberOptions {
    fn default() -> Self {
        Self {
            start: 1,
            restart: Restart::Never,
            set_total_tracks: false,
            discs: DiscNumbering::Keep,
            set_total_discs: false,
        }
    }
}

/// One batch operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchOp {
    /// Replace `find` with `with` inside values. With `regex`, `find` is a
    /// regular expression and `with` may use `$1`-style groups.
    Replace {
        target: Target,
        find: String,
        with: String,
        regex: bool,
        ignore_case: bool,
    },
    /// Re-case letters.
    Case { target: Target, mode: CaseMode },
    /// Trim values and collapse runs of whitespace into one space, keeping
    /// line breaks.
    CleanSpaces { target: Target },
    /// Put text before and/or after every non-empty value.
    Affix {
        target: Target,
        prefix: String,
        suffix: String,
    },
    /// Copy one field into another (and clear the source with `clear_source`,
    /// which makes it a move).
    Copy {
        from: String,
        to: String,
        mode: CopyMode,
        /// Between the two texts of a single-valued field when appending or
        /// prepending.
        separator: String,
        clear_source: bool,
    },
    /// Number tracks (and optionally discs) in the order the files are given.
    Number(NumberOptions),
    /// Split every value of a field at `separator` into several values.
    Split { target: Target, separator: String },
    /// Join the values of a field into one, with `separator`.
    Join { target: Target, separator: String },
}

/// Why an operation can't run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchError {
    /// Nothing to search for (or split at).
    EmptyFind,
    /// The regular expression doesn't compile.
    BadRegex(String),
    /// No field is named.
    NoField,
}

/// The keys [`Target::AllText`] covers in `tags`.
fn text_keys(tags: &Metadata) -> Vec<String> {
    tags.visible_keys()
        .filter(|k| {
            !(k.starts_with("musicbrainz_")
                || k.starts_with("acoustid")
                || k.starts_with("replaygain_")
                || k.starts_with("r128_")
                || matches!(
                    *k,
                    keys::TRACKNUMBER
                        | keys::TOTALTRACKS
                        | keys::DISCNUMBER
                        | keys::TOTALDISCS
                        | keys::DATE
                        | "originaldate"
                        | "originalyear"
                ))
        })
        .map(str::to_owned)
        .collect()
}

impl Target {
    fn keys(&self, tags: &Metadata) -> Vec<String> {
        match self {
            Self::Field(key) => vec![key.clone()],
            Self::AllText => text_keys(tags),
        }
    }

    fn check(&self) -> Result<(), BatchError> {
        match self {
            Self::Field(key) if key.trim().is_empty() => Err(BatchError::NoField),
            _ => Ok(()),
        }
    }
}

/// Rewrites every value of the target fields with `f`; `None` keeps it.
fn map_values(tags: &mut Metadata, target: &Target, mut f: impl FnMut(&str) -> Option<String>) {
    for key in target.keys(tags) {
        let before = tags.get_all(&key);
        if before.is_empty() {
            continue;
        }
        let after: Vec<String> = before
            .iter()
            .map(|v| f(v).unwrap_or_else(|| v.clone()))
            .collect();
        if after != before {
            tags.set_all(&key, after);
        }
    }
}

fn sentence_case(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut chars = lower.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

fn recase(text: &str, mode: CaseMode) -> String {
    match mode {
        // Picard's titlecase keeps the rest of each word as typed; lowercase first so
        // "SONG" becomes "Song".
        CaseMode::Title => tagcore::py::titlecase(&text.to_lowercase()),
        CaseMode::Sentence => sentence_case(text),
        CaseMode::Upper => text.to_uppercase(),
        CaseMode::Lower => text.to_lowercase(),
    }
}

fn combine(first: &str, second: &str, separator: &str) -> String {
    format!("{first}{separator}{second}")
}

fn copy_field(
    tags: &mut Metadata,
    from: &str,
    to: &str,
    mode: CopyMode,
    separator: &str,
    clear_source: bool,
) {
    let source: Vec<String> = tags.get_all(from).to_vec();
    if source.is_empty() || from.eq_ignore_ascii_case(to) {
        return;
    }
    let destination: Vec<String> = tags.get_all(to).to_vec();
    let result: Option<Vec<String>> = match mode {
        CopyMode::Overwrite => Some(source.clone()),
        CopyMode::OnlyIfEmpty => destination.is_empty().then(|| source.clone()),
        CopyMode::Append | CopyMode::Prepend if destination.is_empty() => Some(source.clone()),
        CopyMode::Append | CopyMode::Prepend if edit::is_multi_valued(to) => {
            let (head, tail) = if mode == CopyMode::Append {
                (&destination, &source)
            } else {
                (&source, &destination)
            };
            let mut merged = head.clone();
            for value in tail {
                if !merged.contains(value) {
                    merged.push(value.clone());
                }
            }
            Some(merged)
        }
        CopyMode::Append | CopyMode::Prepend => {
            let source_text = source.join(edit::SEPARATOR);
            let destination_text = destination.join(edit::SEPARATOR);
            Some(vec![if mode == CopyMode::Append {
                combine(&destination_text, &source_text, separator)
            } else {
                combine(&source_text, &destination_text, separator)
            }])
        }
    };
    // Nothing copied, nothing cleared: a move never just drops the source.
    if let Some(values) = result {
        tags.set_all(to, values);
        if clear_source {
            tags.remove(from);
        }
    }
}

fn parent_of(path: &Path) -> PathBuf {
    path.parent().map(Path::to_path_buf).unwrap_or_default()
}

fn number(inputs: &[BatchInput<'_>], options: &NumberOptions) -> Vec<Metadata> {
    let mut out: Vec<Metadata> = inputs.iter().map(|i| i.tags.clone()).collect();

    // Discs: one per folder, in order of first appearance.
    if let DiscNumbering::PerFolder { start } = options.discs {
        let mut folders: Vec<PathBuf> = Vec::new();
        for input in inputs {
            let folder = parent_of(input.path);
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        for (tags, input) in out.iter_mut().zip(inputs) {
            let folder = parent_of(input.path);
            let index = folders.iter().position(|f| *f == folder).unwrap_or(0);
            tags.set(keys::DISCNUMBER, (start + index as u32).to_string());
            if options.set_total_discs {
                tags.set(keys::TOTALDISCS, folders.len().to_string());
            }
        }
    }

    // Tracks: runs of files counted from `start`.
    let mut run_of: Vec<String> = Vec::with_capacity(inputs.len());
    for (tags, input) in out.iter().zip(inputs) {
        run_of.push(match options.restart {
            Restart::Never => String::new(),
            Restart::PerFolder => parent_of(input.path).to_string_lossy().into_owned(),
            Restart::PerDisc => tags.get(keys::DISCNUMBER).unwrap_or_default().to_owned(),
        });
    }
    let mut sizes: HashMap<&str, usize> = HashMap::new();
    for run in &run_of {
        *sizes.entry(run).or_default() += 1;
    }
    let mut next: HashMap<&str, u32> = HashMap::new();
    for (tags, run) in out.iter_mut().zip(&run_of) {
        let counter = next.entry(run).or_insert(options.start);
        tags.set(keys::TRACKNUMBER, counter.to_string());
        *counter += 1;
        if options.set_total_tracks {
            tags.set(keys::TOTALTRACKS, sizes[run.as_str()].to_string());
        }
    }
    out
}

fn matcher(find: &str, regex: bool, ignore_case: bool) -> Result<Regex, BatchError> {
    if find.is_empty() {
        return Err(BatchError::EmptyFind);
    }
    let source = if regex {
        find.to_owned()
    } else {
        regex::escape(find)
    };
    RegexBuilder::new(&source)
        .case_insensitive(ignore_case)
        .build()
        .map_err(|e| BatchError::BadRegex(e.to_string()))
}

impl BatchOp {
    /// Runs the operation: the tags of every input after it, in input order.
    pub fn run(&self, inputs: &[BatchInput<'_>]) -> Result<Vec<Metadata>, BatchError> {
        let each = |f: &mut dyn FnMut(&mut Metadata)| -> Vec<Metadata> {
            inputs
                .iter()
                .map(|input| {
                    let mut tags = input.tags.clone();
                    f(&mut tags);
                    tags
                })
                .collect()
        };
        Ok(match self {
            Self::Replace {
                target,
                find,
                with,
                regex,
                ignore_case,
            } => {
                target.check()?;
                let re = matcher(find, *regex, *ignore_case)?;
                each(&mut |tags| {
                    map_values(tags, target, |v| {
                        let replaced = if *regex {
                            re.replace_all(v, with.as_str())
                        } else {
                            re.replace_all(v, NoExpand(with.as_str()))
                        };
                        // Values without a match stay untouched.
                        match replaced {
                            Cow::Borrowed(_) => None,
                            Cow::Owned(replaced) => Some(replaced.trim().to_owned()),
                        }
                    });
                })
            }
            Self::Case { target, mode } => {
                target.check()?;
                each(&mut |tags| map_values(tags, target, |v| Some(recase(v, *mode))))
            }
            Self::CleanSpaces { target } => {
                target.check()?;
                each(&mut |tags| {
                    map_values(tags, target, |v| {
                        // Line by line: lyrics and comments keep their lines.
                        let lines: Vec<String> = v
                            .lines()
                            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
                            .collect();
                        Some(lines.join("\n").trim().to_owned())
                    });
                })
            }
            Self::Affix {
                target,
                prefix,
                suffix,
            } => {
                target.check()?;
                each(&mut |tags| {
                    map_values(tags, target, |v| {
                        (!v.is_empty()).then(|| format!("{prefix}{v}{suffix}"))
                    });
                })
            }
            Self::Copy {
                from,
                to,
                mode,
                separator,
                clear_source,
            } => {
                if from.trim().is_empty() || to.trim().is_empty() {
                    return Err(BatchError::NoField);
                }
                each(&mut |tags| copy_field(tags, from, to, *mode, separator, *clear_source))
            }
            Self::Number(options) => number(inputs, options),
            Self::Split { target, separator } => {
                target.check()?;
                if separator.is_empty() {
                    return Err(BatchError::EmptyFind);
                }
                each(&mut |tags| {
                    for key in target.keys(tags) {
                        let split: Vec<String> = tags
                            .get_all(&key)
                            .iter()
                            .flat_map(|v| v.split(separator.as_str()))
                            .map(|v| v.trim().to_owned())
                            .filter(|v| !v.is_empty())
                            .collect();
                        if !split.is_empty() && split != tags.get_all(&key) {
                            tags.set_all(&key, split);
                        }
                    }
                })
            }
            Self::Join { target, separator } => {
                target.check()?;
                each(&mut |tags| {
                    for key in target.keys(tags) {
                        let values = tags.get_all(&key);
                        if values.len() > 1 {
                            let joined = values.join(separator);
                            tags.set(&key, joined);
                        }
                    }
                })
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(pairs: &[(&str, &str)]) -> Metadata {
        let mut m = Metadata::new();
        for (k, v) in pairs {
            m.set(k, *v);
        }
        m
    }

    fn run(op: &BatchOp, files: &[(&str, Metadata)]) -> Result<Vec<Metadata>, BatchError> {
        let inputs: Vec<BatchInput<'_>> = files
            .iter()
            .map(|(p, t)| BatchInput {
                path: Path::new(p),
                tags: t,
            })
            .collect();
        op.run(&inputs)
    }

    fn one(op: &BatchOp, t: Metadata) -> Metadata {
        run(op, &[("/m/a.flac", t)]).unwrap().remove(0)
    }

    fn replace(find: &str, with: &str, regex: bool, ignore_case: bool) -> BatchOp {
        BatchOp::Replace {
            target: Target::Field("title".into()),
            find: find.into(),
            with: with.into(),
            regex,
            ignore_case,
        }
    }

    #[test]
    fn plain_replace_is_literal_and_may_ignore_case() {
        let out = one(
            &replace("(live)", "$1", false, true),
            tags(&[("title", "Song (LIVE) (live)")]),
        );
        assert_eq!(out.get("title"), Some("Song $1 $1"));
    }

    #[test]
    fn regex_replace_expands_groups() {
        let out = one(
            &replace(r"^(\d+)\.\s*(.*)$", "$2 [$1]", true, false),
            tags(&[("title", "07. Hello")]),
        );
        assert_eq!(out.get("title"), Some("Hello [07]"));
    }

    #[test]
    fn replace_can_empty_a_field_and_reports_bad_input() {
        let out = one(
            &replace("Song", "", false, false),
            tags(&[("title", "Song")]),
        );
        assert_eq!(out.get("title"), None);
        assert_eq!(
            run(&replace("", "x", false, false), &[]).unwrap_err(),
            BatchError::EmptyFind
        );
        assert!(matches!(
            run(&replace("(", "x", true, false), &[]).unwrap_err(),
            BatchError::BadRegex(_)
        ));
    }

    #[test]
    fn all_text_leaves_ids_and_numbers_alone() {
        let op = BatchOp::Replace {
            target: Target::AllText,
            find: "1".into(),
            with: "X".into(),
            regex: false,
            ignore_case: false,
        };
        let out = one(
            &op,
            tags(&[
                ("title", "Track 1"),
                ("album", "Vol 1"),
                ("tracknumber", "1"),
                ("date", "2001"),
                ("musicbrainz_trackid", "1-2-3"),
            ]),
        );
        assert_eq!(out.get("title"), Some("Track X"));
        assert_eq!(out.get("album"), Some("Vol X"));
        assert_eq!(out.get("tracknumber"), Some("1"));
        assert_eq!(out.get("date"), Some("2001"));
        assert_eq!(out.get("musicbrainz_trackid"), Some("1-2-3"));
    }

    #[test]
    fn case_conversion() {
        let case = |mode| BatchOp::Case {
            target: Target::Field("title".into()),
            mode,
        };
        let t = tags(&[("title", "the SONG of tHE sea")]);
        assert_eq!(
            one(&case(CaseMode::Upper), t.clone()).get("title"),
            Some("THE SONG OF THE SEA")
        );
        assert_eq!(
            one(&case(CaseMode::Lower), t.clone()).get("title"),
            Some("the song of the sea")
        );
        assert_eq!(
            one(&case(CaseMode::Sentence), t.clone()).get("title"),
            Some("The song of the sea")
        );
        let title = one(&case(CaseMode::Title), t);
        assert_eq!(title.get("title"), Some("The Song Of The Sea"));
    }

    #[test]
    fn clean_spaces_trims_and_collapses() {
        let out = one(
            &BatchOp::CleanSpaces {
                target: Target::AllText,
            },
            tags(&[("title", "  a   b \t c "), ("artist", "x")]),
        );
        assert_eq!(out.get("title"), Some("a b c"));
        assert_eq!(out.get("artist"), Some("x"));
        let out = one(
            &BatchOp::CleanSpaces {
                target: Target::AllText,
            },
            tags(&[("lyrics", "one  line \r\n\r\n two\n")]),
        );
        assert_eq!(out.get("lyrics"), Some("one line\n\ntwo"));
    }

    #[test]
    fn affix_skips_empty_fields() {
        let op = BatchOp::Affix {
            target: Target::Field("title".into()),
            prefix: "(".into(),
            suffix: ")".into(),
        };
        let out = run(&op, &[("/a", tags(&[("title", "x")])), ("/b", tags(&[]))]).unwrap();
        assert_eq!(out[0].get("title"), Some("(x)"));
        assert_eq!(out[1].get("title"), None);
    }

    fn copy(mode: CopyMode, clear_source: bool) -> BatchOp {
        BatchOp::Copy {
            from: "artist".into(),
            to: "albumartist".into(),
            mode,
            separator: " & ".into(),
            clear_source,
        }
    }

    #[test]
    fn copy_modes() {
        let t = tags(&[("artist", "A"), ("albumartist", "B")]);
        assert_eq!(
            one(&copy(CopyMode::Overwrite, false), t.clone()).get("albumartist"),
            Some("A")
        );
        assert_eq!(
            one(&copy(CopyMode::OnlyIfEmpty, false), t.clone()).get("albumartist"),
            Some("B")
        );
        assert_eq!(
            one(&copy(CopyMode::Append, false), t.clone()).get("albumartist"),
            Some("B & A")
        );
        assert_eq!(
            one(&copy(CopyMode::Prepend, false), t.clone()).get("albumartist"),
            Some("A & B")
        );
        // A move that may not write its destination keeps the source.
        let kept = one(&copy(CopyMode::OnlyIfEmpty, true), t.clone());
        assert_eq!(kept.get("artist"), Some("A"));
        let moved = one(&copy(CopyMode::Overwrite, true), t);
        assert_eq!(moved.get("artist"), None);
        assert_eq!(moved.get("albumartist"), Some("A"));
        // An empty source changes nothing.
        let kept = one(
            &copy(CopyMode::Overwrite, true),
            tags(&[("albumartist", "B")]),
        );
        assert_eq!(kept.get("albumartist"), Some("B"));
    }

    #[test]
    fn appending_to_a_multi_valued_field_adds_values_once() {
        let op = BatchOp::Copy {
            from: "style".into(),
            to: "genre".into(),
            mode: CopyMode::Append,
            separator: " ".into(),
            clear_source: false,
        };
        let mut t = tags(&[("style", "Rock")]);
        t.set_all("genre", ["Pop".to_owned(), "Rock".to_owned()]);
        let out = one(&op, t);
        assert_eq!(out.get_all("genre"), ["Pop", "Rock"]);
        let out = one(&op, {
            let mut t = tags(&[("style", "Jazz")]);
            t.set("genre", "Pop");
            t
        });
        assert_eq!(out.get_all("genre"), ["Pop", "Jazz"]);
    }

    fn numbering(options: NumberOptions, paths: &[&str]) -> Vec<(String, String, String)> {
        let files: Vec<(&str, Metadata)> = paths
            .iter()
            .map(|p| (*p, tags(&[("title", "t")])))
            .collect();
        run(&BatchOp::Number(options), &files)
            .unwrap()
            .iter()
            .map(|m| {
                (
                    m.get("discnumber").unwrap_or("-").to_owned(),
                    m.get("tracknumber").unwrap_or("-").to_owned(),
                    m.get("totaltracks").unwrap_or("-").to_owned(),
                )
            })
            .collect()
    }

    fn row(d: &str, t: &str, total: &str) -> (String, String, String) {
        (d.into(), t.into(), total.into())
    }

    #[test]
    fn numbering_runs_through_the_files_in_order() {
        let out = numbering(
            NumberOptions {
                start: 5,
                set_total_tracks: true,
                ..NumberOptions::default()
            },
            &["/a/1", "/a/2", "/b/3"],
        );
        assert_eq!(
            out,
            [row("-", "5", "3"), row("-", "6", "3"), row("-", "7", "3")]
        );
    }

    #[test]
    fn numbering_can_restart_per_folder_and_number_discs_by_folder() {
        let out = numbering(
            NumberOptions {
                restart: Restart::PerFolder,
                set_total_tracks: true,
                discs: DiscNumbering::PerFolder { start: 1 },
                set_total_discs: true,
                ..NumberOptions::default()
            },
            &["/cd1/a", "/cd1/b", "/cd2/a"],
        );
        assert_eq!(
            out,
            [row("1", "1", "2"), row("1", "2", "2"), row("2", "1", "1")]
        );
        let discs = run(
            &BatchOp::Number(NumberOptions {
                discs: DiscNumbering::PerFolder { start: 1 },
                set_total_discs: true,
                ..NumberOptions::default()
            }),
            &[("/x/a", tags(&[])), ("/y/a", tags(&[]))],
        )
        .unwrap();
        assert_eq!(discs[1].get("totaldiscs"), Some("2"));
    }

    #[test]
    fn numbering_can_restart_at_each_disc_number() {
        let files = [
            ("/a", tags(&[("discnumber", "1")])),
            ("/b", tags(&[("discnumber", "2")])),
            ("/c", tags(&[("discnumber", "1")])),
        ];
        let out = run(
            &BatchOp::Number(NumberOptions {
                restart: Restart::PerDisc,
                ..NumberOptions::default()
            }),
            &files,
        )
        .unwrap();
        let numbers: Vec<_> = out.iter().map(|m| m.get("tracknumber").unwrap()).collect();
        assert_eq!(numbers, ["1", "1", "2"]);
    }

    #[test]
    fn split_and_join_values() {
        let split = BatchOp::Split {
            target: Target::Field("genre".into()),
            separator: "/".into(),
        };
        let out = one(&split, tags(&[("genre", "Rock / Pop/Jazz")]));
        assert_eq!(out.get_all("genre"), ["Rock", "Pop", "Jazz"]);
        let join = BatchOp::Join {
            target: Target::Field("genre".into()),
            separator: ", ".into(),
        };
        let out = one(&join, out);
        assert_eq!(out.get_all("genre"), ["Rock, Pop, Jazz"]);
    }

    #[test]
    fn a_missing_field_name_is_an_error() {
        let op = BatchOp::Case {
            target: Target::Field(" ".into()),
            mode: CaseMode::Lower,
        };
        assert_eq!(run(&op, &[]).unwrap_err(), BatchError::NoField);
    }
}
