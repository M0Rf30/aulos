//! The tool tabs of the centre column: renaming files from their tags, tags from file names,
//! and batch edits. Each shows its settings, a live preview of what it would do to the
//! selected files (computed by `aulos_core::tagger` from the edited tags, cached until the
//! settings or the files change) and an apply button.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use aulos_core::tagger::batch::{
    BatchError, BatchOp, CaseMode, CopyMode, DiscNumbering, NumberOptions, Restart, Target,
};
use aulos_core::tagger::keys::KNOWN_KEYS;
use aulos_core::tagger::labels::{self, Tone};
use aulos_core::tagger::naming::{
    Conflict, DEFAULT_RENAME_SCRIPT, FilenamePattern, PatternError, RENAME_PRESETS, RenameOptions,
    RenameState, Script,
};
use aulos_core::tagger::{EditPreview, FileId, TaggerMessage};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Window, div, uniform_list,
};

use super::ui::{FieldDropdown, GAP, TagInput, caps, hint, link, tone_color};
use super::{Center, act, files, input};
use crate::app::AulosApp;
use crate::theme::{dp, radius};
use crate::widgets::{Pill, PillKind, Seg, Segmented, Toggle, tip};

const PREVIEW_ROW_H: f32 = 26.0;
const PREVIEW_MIN_H: f32 = 140.0;
const PREVIEW_STACKED_H: f32 = 260.0;
const CONTROL_W: f32 = 210.0;

/// Presets of the file-name pattern box.
const FILENAME_PRESETS: &[&str] = &[
    "%tracknumber% - %title%",
    "%artist% - %title%",
    "%artist% - %album% - %tracknumber% - %title%",
    "%artist%/%album%/%tracknumber% - %title%",
];

// ---------------------------------------------------------------- state

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BatchKind {
    Replace,
    Case,
    Clean,
    Affix,
    Number,
    Copy,
    SplitJoin,
}

const BATCH_KINDS: [BatchKind; 7] = [
    BatchKind::Replace,
    BatchKind::Case,
    BatchKind::Clean,
    BatchKind::Affix,
    BatchKind::Number,
    BatchKind::Copy,
    BatchKind::SplitJoin,
];

impl BatchKind {
    fn label(self) -> String {
        match self {
            Self::Replace => aulos_core::fl!("tagger-batch-replace"),
            Self::Case => aulos_core::fl!("tagger-batch-case"),
            Self::Clean => aulos_core::fl!("tagger-batch-clean"),
            Self::Affix => aulos_core::fl!("tagger-batch-affix"),
            Self::Number => aulos_core::fl!("tagger-batch-number"),
            Self::Copy => aulos_core::fl!("tagger-batch-copy"),
            Self::SplitJoin => aulos_core::fl!("tagger-batch-splitjoin"),
        }
    }
}

const CASES: [CaseMode; 4] = [
    CaseMode::Title,
    CaseMode::Sentence,
    CaseMode::Upper,
    CaseMode::Lower,
];
const COPY_MODES: [CopyMode; 4] = [
    CopyMode::Overwrite,
    CopyMode::OnlyIfEmpty,
    CopyMode::Append,
    CopyMode::Prepend,
];
const RESTARTS: [Restart; 3] = [Restart::Never, Restart::PerFolder, Restart::PerDisc];

#[derive(Clone, Debug, PartialEq)]
pub(super) struct RenameForm {
    /// The folder the script's paths are relative to; `None`: each file's own folder.
    folder: Option<PathBuf>,
    companions: bool,
    cover_art: bool,
    prune: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct FilenameForm {
    underscores: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct BatchForm {
    kind: BatchKind,
    /// 0: every text field; n: `KNOWN_KEYS[n - 1]`.
    target: usize,
    regex: bool,
    ignore_case: bool,
    case: usize,
    from: usize,
    to: usize,
    copy_mode: usize,
    clear_source: bool,
    split: bool,
    restart: usize,
    total_tracks: bool,
    disc_per_folder: bool,
    total_discs: bool,
}

/// One line of a preview list.
struct PreviewRow {
    name: String,
    detail: String,
    tone: Tone,
}

/// What the current settings would do, ready to draw.
struct Computed {
    key: String,
    rows: Vec<PreviewRow>,
    summary: String,
    tone: Tone,
    /// Files the apply button would change.
    count: usize,
    apply: Option<TaggerMessage>,
}

/// View state of the tool tabs: the settings and the cached preview.
pub struct Tools {
    texts: HashMap<String, String>,
    rename: RenameForm,
    filename: FilenameForm,
    batch: BatchForm,
    cache: Option<Computed>,
}

impl Default for Tools {
    fn default() -> Self {
        let texts = [
            ("t:script", DEFAULT_RENAME_SCRIPT),
            ("t:pattern", FILENAME_PRESETS[0]),
            ("t:start", "1"),
            ("t:sep", "; "),
            ("t:csep", "; "),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        Self {
            texts,
            rename: RenameForm {
                folder: None,
                companions: true,
                cover_art: false,
                prune: false,
            },
            filename: FilenameForm { underscores: true },
            batch: BatchForm {
                kind: BatchKind::Replace,
                target: 0,
                regex: false,
                ignore_case: false,
                case: 0,
                from: 0,
                to: 1,
                copy_mode: 0,
                clear_source: false,
                split: true,
                restart: 0,
                total_tracks: false,
                disc_per_folder: false,
                total_discs: false,
            },
            cache: None,
        }
    }
}

impl Tools {
    pub(super) fn text(&self, id: &str) -> &str {
        self.texts.get(id).map_or("", String::as_str)
    }

    pub(super) fn set_text(&mut self, id: &str, text: &str) {
        self.texts.insert(id.to_owned(), text.to_owned());
    }
}

// ---------------------------------------------------------------- messages for errors

pub(super) fn batch_error_text(error: &BatchError) -> String {
    match error {
        BatchError::EmptyFind => aulos_core::fl!("tagger-batch-error-find"),
        BatchError::BadRegex(error) => {
            aulos_core::fl!("tagger-batch-error-regex", error = error.as_str())
        }
        BatchError::NoField => aulos_core::fl!("tagger-batch-error-field"),
    }
}

fn pattern_error_text(error: &PatternError) -> String {
    match error {
        PatternError::Empty => aulos_core::fl!("tagger-filename-error-empty"),
        PatternError::NoFields => aulos_core::fl!("tagger-filename-error-nofields"),
        PatternError::BadVariable(name) => {
            aulos_core::fl!("tagger-filename-error-variable", name = name.as_str())
        }
        PatternError::AdjacentFields(first, second) => aulos_core::fl!(
            "tagger-filename-error-adjacent",
            first = first.as_str(),
            second = second.as_str()
        ),
    }
}

// ---------------------------------------------------------------- previews

/// The selected files in the order the list shows them (numbering and renaming follow it).
fn ordered_selection(app: &AulosApp) -> Vec<FileId> {
    let st = &app.session.tagger;
    app.views
        .tagger
        .order
        .iter()
        .copied()
        .filter(|id| st.is_selected(*id))
        .collect()
}

fn file_name(app: &AulosApp, id: FileId) -> String {
    app.session
        .tagger
        .file(id)
        .map(|f| f.file_name())
        .unwrap_or_default()
}

fn describe(preview: &EditPreview) -> String {
    let show = |text: &str| {
        if text.is_empty() {
            "—".to_owned()
        } else {
            super::ui::first_line(text)
        }
    };
    preview
        .changes
        .iter()
        .map(|c| {
            format!(
                "{}: {} → {}",
                labels::field_label(&c.key),
                show(&c.before),
                show(&c.after)
            )
        })
        .collect::<Vec<_>>()
        .join("   ·   ")
}

fn plain(summary: String, tone: Tone, key: String) -> Computed {
    Computed {
        key,
        rows: Vec::new(),
        summary,
        tone,
        count: 0,
        apply: None,
    }
}

fn target_of(index: usize) -> Option<Target> {
    match index {
        0 => Some(Target::AllText),
        n => KNOWN_KEYS
            .get(n - 1)
            .map(|k| Target::Field((*k).to_owned())),
    }
}

impl BatchForm {
    fn op(&self, tools: &Tools) -> Option<BatchOp> {
        let target = || target_of(self.target).unwrap_or(Target::AllText);
        let field = |ix: usize| KNOWN_KEYS.get(ix).map(|k| (*k).to_owned());
        Some(match self.kind {
            BatchKind::Replace => BatchOp::Replace {
                target: target(),
                find: tools.text("t:find").to_owned(),
                with: tools.text("t:with").to_owned(),
                regex: self.regex,
                ignore_case: self.ignore_case,
            },
            BatchKind::Case => BatchOp::Case {
                target: target(),
                mode: CASES[self.case.min(CASES.len() - 1)],
            },
            BatchKind::Clean => BatchOp::CleanSpaces { target: target() },
            BatchKind::Affix => BatchOp::Affix {
                target: target(),
                prefix: tools.text("t:prefix").to_owned(),
                suffix: tools.text("t:suffix").to_owned(),
            },
            BatchKind::Number => BatchOp::Number(NumberOptions {
                start: tools.text("t:start").trim().parse().unwrap_or(1),
                restart: RESTARTS[self.restart.min(RESTARTS.len() - 1)],
                set_total_tracks: self.total_tracks,
                discs: if self.disc_per_folder {
                    DiscNumbering::PerFolder { start: 1 }
                } else {
                    DiscNumbering::Keep
                },
                set_total_discs: self.disc_per_folder && self.total_discs,
            }),
            BatchKind::Copy => BatchOp::Copy {
                from: field(self.from)?,
                to: field(self.to)?,
                mode: COPY_MODES[self.copy_mode.min(COPY_MODES.len() - 1)],
                separator: tools.text("t:csep").to_owned(),
                clear_source: self.clear_source,
            },
            BatchKind::SplitJoin if self.split => BatchOp::Split {
                target: target(),
                separator: tools.text("t:sep").to_owned(),
            },
            BatchKind::SplitJoin => BatchOp::Join {
                target: target(),
                separator: tools.text("t:sep").to_owned(),
            },
        })
    }
}

fn compute_batch(app: &AulosApp, ids: &[FileId], key: String) -> Computed {
    let tools = &app.views.tagger.tools;
    let Some(op) = tools.batch.op(tools) else {
        return plain(
            aulos_core::fl!("tagger-batch-error-field"),
            Tone::Danger,
            key,
        );
    };
    match app.session.tagger.batch_preview(&op, ids) {
        Err(error) => plain(batch_error_text(&error), Tone::Danger, key),
        Ok(previews) => {
            let count = previews.len();
            let rows = previews
                .iter()
                .map(|p| PreviewRow {
                    name: file_name(app, p.file),
                    detail: describe(p),
                    tone: Tone::Neutral,
                })
                .collect();
            let (summary, tone) = if count == 0 {
                (aulos_core::fl!("tagger-tool-nochange"), Tone::Neutral)
            } else {
                (
                    aulos_core::fl!("tagger-batch-summary", changed = count, total = ids.len()),
                    Tone::Accent,
                )
            };
            Computed {
                key,
                rows,
                summary,
                tone,
                count,
                apply: (count > 0).then(|| TaggerMessage::ApplyBatch {
                    op,
                    ids: ids.to_vec(),
                }),
            }
        }
    }
}

fn compute_filename(app: &AulosApp, ids: &[FileId], key: String) -> Computed {
    let tools = &app.views.tagger.tools;
    let pattern = match FilenamePattern::parse(tools.text("t:pattern")) {
        Ok(pattern) => pattern,
        Err(error) => return plain(pattern_error_text(&error), Tone::Danger, key),
    };
    let underscores = tools.filename.underscores;
    let previews = app
        .session
        .tagger
        .filename_preview(&pattern, underscores, ids);
    let matched = previews.iter().filter(|p| p.matched).count();
    let count = previews.iter().filter(|p| !p.changes.is_empty()).count();
    let rows = previews
        .iter()
        .map(|p| PreviewRow {
            name: file_name(app, p.file),
            detail: if p.matched {
                describe(p)
            } else {
                aulos_core::fl!("tagger-filename-nomatch")
            },
            tone: if p.matched {
                Tone::Neutral
            } else {
                Tone::Warning
            },
        })
        .collect();
    Computed {
        key,
        rows,
        summary: aulos_core::fl!(
            "tagger-filename-summary",
            matched = matched,
            total = previews.len()
        ),
        tone: if matched == 0 {
            Tone::Warning
        } else {
            Tone::Accent
        },
        count,
        apply: (count > 0).then(|| TaggerMessage::ApplyFilename {
            pattern,
            underscores,
            ids: ids.to_vec(),
        }),
    }
}

fn rename_options(form: &RenameForm) -> RenameOptions {
    RenameOptions {
        companions: form.companions,
        cover_art: form.cover_art,
        remove_empty_folders: form.prune,
        root: form.folder.clone(),
    }
}

fn compute_rename(app: &AulosApp, ids: &[FileId], key: String) -> Computed {
    let tools = &app.views.tagger.tools;
    let script = match Script::parse(tools.text("t:script")) {
        Ok(script) => script,
        Err(error) => {
            return plain(
                aulos_core::fl!(
                    "tagger-rename-error",
                    position = error.position,
                    message = error.message.as_str()
                ),
                Tone::Danger,
                key,
            );
        }
    };
    let form = &tools.rename;
    let plan = app
        .session
        .tagger
        .rename_plan(&script, form.folder.as_deref(), ids);
    let (ready, unchanged, conflicts) = plan.counts();
    let rows = plan
        .entries
        .iter()
        .map(|e| {
            let same_folder = e.to.parent() == e.from.parent();
            let shown = if same_folder {
                e.to.file_name().map(|n| n.to_string_lossy().into_owned())
            } else {
                form.folder
                    .as_deref()
                    .and_then(|base| e.to.strip_prefix(base).ok())
                    .map(|p| p.display().to_string())
            }
            .unwrap_or_else(|| e.to.display().to_string());
            let (detail, tone) = match e.state {
                RenameState::Unchanged => (String::new(), Tone::Neutral),
                RenameState::Ready => (shown, Tone::Neutral),
                RenameState::Conflict(Conflict::Duplicate) => (
                    format!(
                        "{shown}   ·   {}",
                        aulos_core::fl!("tagger-rename-conflict-duplicate")
                    ),
                    Tone::Danger,
                ),
                RenameState::Conflict(Conflict::Exists) => (
                    format!(
                        "{shown}   ·   {}",
                        aulos_core::fl!("tagger-rename-conflict-exists")
                    ),
                    Tone::Danger,
                ),
            };
            PreviewRow {
                name: file_name(app, e.file),
                detail,
                tone,
            }
        })
        .collect();
    Computed {
        key,
        rows,
        summary: aulos_core::fl!(
            "tagger-rename-summary",
            ready = ready,
            unchanged = unchanged,
            conflicts = conflicts
        ),
        tone: if conflicts > 0 {
            Tone::Warning
        } else {
            Tone::Accent
        },
        count: ready,
        apply: (ready > 0).then(|| TaggerMessage::RenameFiles {
            script,
            base: form.folder.clone(),
            options: rename_options(form),
            ids: ids.to_vec(),
        }),
    }
}

/// Brings the cached preview of `tab` up to date with the settings and the files.
fn refresh(app: &mut AulosApp, tab: Center) {
    let ids = ordered_selection(app);
    let tools = &app.views.tagger.tools;
    let settings = match tab {
        Center::Rename => format!("{:?}|{}", tools.rename, tools.text("t:script")),
        Center::Filename => format!("{:?}|{}", tools.filename, tools.text("t:pattern")),
        _ => {
            let texts = [
                "t:find", "t:with", "t:prefix", "t:suffix", "t:start", "t:sep", "t:csep",
            ]
            .map(|id| tools.text(id));
            format!("{:?}|{texts:?}", tools.batch)
        }
    };
    // The files' order is part of the key: numbering and renaming follow the table's sort,
    // which the editor's revision does not see.
    let mut order = DefaultHasher::new();
    ids.hash(&mut order);
    let key = format!(
        "{tab:?}|{}|{}|{settings}",
        app.session.tagger.revision(),
        order.finish()
    );
    if tools.cache.as_ref().is_some_and(|c| c.key == key) {
        return;
    }
    let computed = if ids.is_empty() {
        plain(aulos_core::fl!("tagger-tools-select"), Tone::Neutral, key)
    } else {
        match tab {
            Center::Rename => compute_rename(app, &ids, key),
            Center::Filename => compute_filename(app, &ids, key),
            _ => compute_batch(app, &ids, key),
        }
    };
    app.views.tagger.tools.cache = Some(computed);
}

/// A button's click handler, boxed so a disabled button can have a no-op one.
type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

// ---------------------------------------------------------------- tab bar

/// The tabs of the centre column; "Match" exists while a release is applied.
pub(super) fn tab_bar(app: &AulosApp, with_match: bool, cx: &mut Context<AulosApp>) -> AnyElement {
    let mut tabs = vec![
        (Center::Fields, aulos_core::fl!("tagger-tab-fields")),
        (Center::Rename, aulos_core::fl!("tagger-tab-rename")),
        (Center::Filename, aulos_core::fl!("tagger-tab-filename")),
        (Center::Batch, aulos_core::fl!("tagger-tab-batch")),
    ];
    if with_match {
        tabs.push((Center::Match, aulos_core::fl!("tagger-tab-match")));
    }
    let selected = tabs
        .iter()
        .position(|(c, _)| *c == app.views.tagger.center)
        .unwrap_or(0);
    let order: Vec<Center> = tabs.iter().map(|(c, _)| *c).collect();
    let entity = cx.entity();
    Segmented::new(
        "tagger-center-tabs",
        tabs.into_iter().map(|(_, label)| Seg::from(label)),
        selected,
    )
    .height(30.0)
    .on_change(move |ix, _, cx| {
        entity.update(cx, |app, cx| {
            if let Some(tab) = order.get(ix) {
                app.views.tagger.center = *tab;
            }
            cx.notify();
        });
    })
    .into_any_element()
}

// ---------------------------------------------------------------- form widgets

/// A label over a control.
fn field(label: String, control: impl IntoElement, app: &AulosApp) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(dp(4.0))
        .w(dp(CONTROL_W))
        .max_w_full()
        .child(caps(label, &app.pal))
        .child(control)
}

fn text_field(
    app: &mut AulosApp,
    window: &mut Window,
    id: &'static str,
    placeholder: String,
    cx: &mut Context<AulosApp>,
) -> TagInput {
    let want = app.views.tagger.tools.text(id).to_owned();
    let field = input(app, window, id, want, cx);
    TagInput::new(id, &field).placeholder(placeholder)
}

fn dropdown(
    cx: &Context<AulosApp>,
    id: impl Into<ElementId>,
    options: Vec<String>,
    selected: usize,
    pick: impl Fn(&mut Tools, usize) + 'static,
) -> FieldDropdown {
    // Out of range: nothing chosen (the preset boxes), shown as a placeholder.
    let chosen = (selected < options.len()).then_some(selected);
    let value = chosen
        .and_then(|ix| options.get(ix).cloned())
        .unwrap_or_else(|| aulos_core::fl!("tagger-rename-preset"));
    FieldDropdown::new(
        id,
        value,
        chosen,
        move || options.clone(),
        cx.entity(),
        move |app, ix, _, cx| {
            pick(&mut app.views.tagger.tools, ix);
            cx.notify();
        },
    )
    .placeholder(chosen.is_none())
    .menu_width(280.0)
}

fn check(
    cx: &Context<AulosApp>,
    id: &'static str,
    label: String,
    on: bool,
    app: &AulosApp,
    set: impl Fn(&mut Tools, bool) + 'static,
) -> Div {
    let entity = cx.entity();
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .child(Toggle::new(id, on).on_change(move |value, _, cx| {
            entity.update(cx, |app, cx| {
                set(&mut app.views.tagger.tools, value);
                cx.notify();
            });
        }))
        .child(
            div()
                .min_w_0()
                .text_size(dp(12.5))
                .text_color(app.pal.text_2)
                .child(label),
        )
}

/// "Every text field" followed by the known fields.
fn target_options() -> Vec<String> {
    std::iter::once(aulos_core::fl!("tagger-batch-all-text"))
        .chain(KNOWN_KEYS.iter().map(|k| labels::field_label(k)))
        .collect()
}

fn known_options() -> Vec<String> {
    KNOWN_KEYS.iter().map(|k| labels::field_label(k)).collect()
}

fn wrap_row() -> Div {
    div().flex().flex_row().flex_wrap().items_end().gap(dp(GAP))
}

// ---------------------------------------------------------------- forms

fn rename_form(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> Div {
    let pal = app.pal;
    let form = app.views.tagger.tools.rename.clone();
    let presets: Vec<String> = RENAME_PRESETS.iter().map(|p| (*p).to_owned()).collect();
    let script = text_field(app, window, "t:script", String::new(), cx);
    let preset = dropdown(cx, "t-rename-preset", presets, usize::MAX, |tools, ix| {
        if let Some(preset) = RENAME_PRESETS.get(ix) {
            tools.set_text("t:script", preset);
        }
    });

    let entity = cx.entity();
    let where_ = Segmented::new(
        "t-rename-where",
        [
            Seg::from(aulos_core::fl!("tagger-rename-here")),
            Seg::from(aulos_core::fl!("tagger-rename-into")),
        ],
        usize::from(form.folder.is_some()),
    )
    .height(28.0)
    .on_change(move |ix, _, cx| {
        entity.update(cx, |app, cx| {
            if ix == 0 {
                app.views.tagger.tools.rename.folder = None;
            } else if app.views.tagger.tools.rename.folder.is_none() {
                pick_destination(app, cx);
            }
            cx.notify();
        });
    });
    let folder_line = form.folder.as_ref().map(|dir| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(8.0))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(dp(12.0))
                    .text_color(pal.text_2)
                    .child(dir.display().to_string()),
            )
            .child(link(
                "t-rename-change",
                aulos_core::fl!("tagger-rename-pick-folder"),
                true,
                &pal,
                cx.listener(|app, _, _, cx| pick_destination(app, cx)),
            ))
    });
    div()
        .flex()
        .flex_col()
        .gap(dp(10.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_end()
                .gap(dp(GAP))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(dp(4.0))
                        .child(caps(aulos_core::fl!("tagger-rename-script"), &pal))
                        .child(script),
                )
                .child(div().w(dp(150.0)).flex_none().child(preset)),
        )
        .child(hint(aulos_core::fl!("tagger-rename-help"), &pal))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(dp(4.0))
                .child(caps(aulos_core::fl!("tagger-rename-where"), &pal))
                .child(div().max_w(dp(420.0)).child(where_))
                .children(folder_line),
        )
        .child(check(
            cx,
            "t-rename-companions",
            aulos_core::fl!("tagger-rename-companions"),
            form.companions,
            app,
            |t, v| t.rename.companions = v,
        ))
        .child(check(
            cx,
            "t-rename-art",
            aulos_core::fl!("tagger-rename-art"),
            form.cover_art,
            app,
            |t, v| t.rename.cover_art = v,
        ))
        .child(check(
            cx,
            "t-rename-prune",
            aulos_core::fl!("tagger-rename-prune"),
            form.prune,
            app,
            |t, v| t.rename.prune = v,
        ))
}

fn pick_destination(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    app.pick_folder(
        aulos_core::fl!("tagger-rename-pick-folder"),
        cx,
        |app, dir, cx| {
            app.views.tagger.tools.rename.folder = Some(dir);
            cx.notify();
        },
    );
}

fn filename_form(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> Div {
    let pal = app.pal;
    let underscores = app.views.tagger.tools.filename.underscores;
    let pattern = text_field(app, window, "t:pattern", String::new(), cx);
    let presets: Vec<String> = FILENAME_PRESETS.iter().map(|p| (*p).to_owned()).collect();
    let preset = dropdown(cx, "t-filename-preset", presets, usize::MAX, |tools, ix| {
        if let Some(preset) = FILENAME_PRESETS.get(ix) {
            tools.set_text("t:pattern", preset);
        }
    });
    div()
        .flex()
        .flex_col()
        .gap(dp(10.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_end()
                .gap(dp(GAP))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(dp(4.0))
                        .child(caps(aulos_core::fl!("tagger-filename-pattern"), &pal))
                        .child(pattern),
                )
                .child(div().w(dp(150.0)).flex_none().child(preset)),
        )
        .child(hint(aulos_core::fl!("tagger-filename-help"), &pal))
        .child(check(
            cx,
            "t-filename-underscores",
            aulos_core::fl!("tagger-filename-underscores"),
            underscores,
            app,
            |t, v| t.filename.underscores = v,
        ))
}

fn batch_form(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> Div {
    let form = app.views.tagger.tools.batch.clone();
    let kinds: Vec<String> = BATCH_KINDS.iter().map(|k| k.label()).collect();
    let kind_ix = BATCH_KINDS
        .iter()
        .position(|k| *k == form.kind)
        .unwrap_or(0);
    let kind = dropdown(cx, "t-batch-kind", kinds, kind_ix, |t, ix| {
        t.batch.kind = BATCH_KINDS[ix.min(BATCH_KINDS.len() - 1)];
    });
    let target = |cx: &Context<AulosApp>| {
        dropdown(
            cx,
            "t-batch-target",
            target_options(),
            form.target,
            |t, ix| {
                t.batch.target = ix;
            },
        )
    };

    let mut row = wrap_row().child(field(aulos_core::fl!("tagger-batch-kind"), kind, app));
    let mut extra = div().flex().flex_col().gap(dp(10.0));
    match form.kind {
        BatchKind::Replace => {
            let find = text_field(app, window, "t:find", String::new(), cx);
            let with = text_field(app, window, "t:with", String::new(), cx);
            row = row
                .child(field(
                    aulos_core::fl!("tagger-batch-field"),
                    target(cx),
                    app,
                ))
                .child(field(aulos_core::fl!("tagger-batch-find"), find, app))
                .child(field(aulos_core::fl!("tagger-batch-with"), with, app));
            extra = extra
                .child(check(
                    cx,
                    "t-batch-regex",
                    aulos_core::fl!("tagger-batch-regex"),
                    form.regex,
                    app,
                    |t, v| t.batch.regex = v,
                ))
                .child(check(
                    cx,
                    "t-batch-ignore-case",
                    aulos_core::fl!("tagger-batch-ignore-case"),
                    form.ignore_case,
                    app,
                    |t, v| t.batch.ignore_case = v,
                ));
        }
        BatchKind::Case => {
            let cases = [
                aulos_core::fl!("tagger-case-title"),
                aulos_core::fl!("tagger-case-sentence"),
                aulos_core::fl!("tagger-case-upper"),
                aulos_core::fl!("tagger-case-lower"),
            ]
            .to_vec();
            let case = dropdown(cx, "t-batch-case", cases, form.case, |t, ix| {
                t.batch.case = ix;
            });
            row = row
                .child(field(
                    aulos_core::fl!("tagger-batch-field"),
                    target(cx),
                    app,
                ))
                .child(field(aulos_core::fl!("tagger-batch-case"), case, app));
        }
        BatchKind::Clean => {
            row = row.child(field(
                aulos_core::fl!("tagger-batch-field"),
                target(cx),
                app,
            ));
        }
        BatchKind::Affix => {
            let prefix = text_field(app, window, "t:prefix", String::new(), cx);
            let suffix = text_field(app, window, "t:suffix", String::new(), cx);
            row = row
                .child(field(
                    aulos_core::fl!("tagger-batch-field"),
                    target(cx),
                    app,
                ))
                .child(field(aulos_core::fl!("tagger-batch-prefix"), prefix, app))
                .child(field(aulos_core::fl!("tagger-batch-suffix"), suffix, app));
        }
        BatchKind::Number => {
            let start = text_field(app, window, "t:start", String::new(), cx);
            let restarts = [
                aulos_core::fl!("tagger-batch-restart-never"),
                aulos_core::fl!("tagger-batch-restart-folder"),
                aulos_core::fl!("tagger-batch-restart-disc"),
            ]
            .to_vec();
            let restart = dropdown(cx, "t-batch-restart", restarts, form.restart, |t, ix| {
                t.batch.restart = ix;
            });
            let discs = [
                aulos_core::fl!("tagger-batch-discs-keep"),
                aulos_core::fl!("tagger-batch-discs-folder"),
            ]
            .to_vec();
            let disc = dropdown(
                cx,
                "t-batch-discs",
                discs,
                usize::from(form.disc_per_folder),
                |t, ix| t.batch.disc_per_folder = ix == 1,
            );
            row = row
                .child(field(aulos_core::fl!("tagger-batch-start"), start, app))
                .child(field(aulos_core::fl!("tagger-batch-restart"), restart, app))
                .child(field(aulos_core::fl!("tagger-batch-discs"), disc, app));
            extra = extra
                .child(check(
                    cx,
                    "t-batch-total-tracks",
                    aulos_core::fl!("tagger-batch-total-tracks"),
                    form.total_tracks,
                    app,
                    |t, v| t.batch.total_tracks = v,
                ))
                .when(form.disc_per_folder, |d| {
                    d.child(check(
                        cx,
                        "t-batch-total-discs",
                        aulos_core::fl!("tagger-batch-total-discs"),
                        form.total_discs,
                        app,
                        |t, v| t.batch.total_discs = v,
                    ))
                })
                .child(hint(aulos_core::fl!("tagger-batch-order-hint"), &app.pal));
        }
        BatchKind::Copy => {
            let from = dropdown(cx, "t-batch-from", known_options(), form.from, |t, ix| {
                t.batch.from = ix;
            });
            let to = dropdown(cx, "t-batch-to", known_options(), form.to, |t, ix| {
                t.batch.to = ix;
            });
            let modes = [
                aulos_core::fl!("tagger-copy-overwrite"),
                aulos_core::fl!("tagger-copy-empty"),
                aulos_core::fl!("tagger-copy-append"),
                aulos_core::fl!("tagger-copy-prepend"),
            ]
            .to_vec();
            let mode = dropdown(cx, "t-batch-mode", modes, form.copy_mode, |t, ix| {
                t.batch.copy_mode = ix;
            });
            row = row
                .child(field(aulos_core::fl!("tagger-batch-from"), from, app))
                .child(field(aulos_core::fl!("tagger-batch-to"), to, app))
                .child(field(aulos_core::fl!("tagger-batch-copy-mode"), mode, app));
            if matches!(
                COPY_MODES[form.copy_mode.min(COPY_MODES.len() - 1)],
                CopyMode::Append | CopyMode::Prepend
            ) {
                let separator = text_field(app, window, "t:csep", String::new(), cx);
                row = row.child(field(
                    aulos_core::fl!("tagger-batch-separator"),
                    separator,
                    app,
                ));
            }
            extra = extra.child(check(
                cx,
                "t-batch-clear",
                aulos_core::fl!("tagger-batch-clear-source"),
                form.clear_source,
                app,
                |t, v| t.batch.clear_source = v,
            ));
        }
        BatchKind::SplitJoin => {
            let how = dropdown(
                cx,
                "t-batch-how",
                [
                    aulos_core::fl!("tagger-batch-split"),
                    aulos_core::fl!("tagger-batch-join"),
                ]
                .to_vec(),
                usize::from(!form.split),
                |t, ix| t.batch.split = ix == 0,
            );
            let separator = text_field(app, window, "t:sep", String::new(), cx);
            row = row
                .child(field(
                    aulos_core::fl!("tagger-batch-field"),
                    target(cx),
                    app,
                ))
                .child(field(aulos_core::fl!("tagger-batch-splitjoin"), how, app))
                .child(field(
                    aulos_core::fl!("tagger-batch-separator"),
                    separator,
                    app,
                ));
        }
    }
    div()
        .flex()
        .flex_col()
        .gap(dp(10.0))
        .child(row)
        .child(extra)
}

// ---------------------------------------------------------------- panel

/// The tool tab `tab`: its settings, the preview of the selection and the apply button.
/// `pinned`: the panel fills its parent's height and the preview takes what is left.
pub(super) fn panel(
    app: &mut AulosApp,
    window: &mut Window,
    tab: Center,
    pinned: bool,
    width: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    files::sync_rows(app, cx);
    refresh(app, tab);
    let pal = app.pal;
    let form = match tab {
        Center::Rename => rename_form(app, window, cx),
        Center::Filename => filename_form(app, window, cx),
        _ => batch_form(app, window, cx),
    };
    let Some(computed) = app.views.tagger.tools.cache.as_ref() else {
        return div().into_any_element();
    };
    let (summary, tone, count, apply) = (
        computed.summary.clone(),
        computed.tone,
        computed.count,
        computed.apply.clone(),
    );
    let rows = computed.rows.len();
    let apply_label = match tab {
        Center::Rename => aulos_core::fl!("tagger-rename-apply", count = count),
        Center::Filename => aulos_core::fl!("tagger-filename-apply", count = count),
        _ => aulos_core::fl!("tagger-batch-apply", count = count),
    };
    let on_click: ClickHandler = match &apply {
        Some(msg) => Box::new(act(cx, msg.clone())),
        None => Box::new(|_, _, _| {}),
    };
    let apply_button = Pill::new("tagger-tool-apply", apply_label, PillKind::Primary)
        .height(30.0)
        .enabled(apply.is_some() && !app.session.tagger.is_busy())
        .on_click(on_click);
    let name_w = (width * 0.34).clamp(120.0, 300.0);
    let list = uniform_list(
        "tagger-preview",
        rows,
        cx.processor(move |app, range: std::ops::Range<usize>, _, _| {
            range
                .filter_map(|ix| preview_row(app, ix, name_w))
                .collect()
        }),
    );
    let list = if pinned {
        list.flex_1().min_h(dp(PREVIEW_MIN_H))
    } else {
        list.h(dp(PREVIEW_STACKED_H))
    };
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(dp(width))
        .when(pinned, |d| d.h_full())
        .rounded(dp(radius::LG))
        .bg(pal.surface_1)
        .border_1()
        .border_color(pal.stroke)
        .overflow_hidden()
        .child(
            div()
                .id("tagger-tool-form")
                .flex_none()
                .max_h(dp(if pinned { 340.0 } else { 2000.0 }))
                .overflow_y_scroll()
                .p(dp(12.0))
                .child(form),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_none()
                .gap(dp(GAP))
                .px(dp(12.0))
                .py(dp(8.0))
                .border_t_1()
                .border_b_1()
                .border_color(pal.stroke)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(dp(12.0))
                        .text_color(tone_color(&pal, tone))
                        .child(summary),
                )
                .child(apply_button),
        )
        .child(list)
        .into_any_element()
}

fn preview_row(app: &AulosApp, ix: usize, name_w: f32) -> Option<AnyElement> {
    let pal = app.pal;
    let cache = app.views.tagger.tools.cache.as_ref()?;
    let row = cache.rows.get(ix)?;
    Some(
        div()
            .id(("tagger-preview-row", ix))
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(GAP))
            .h(dp(PREVIEW_ROW_H))
            .px(dp(12.0))
            .tooltip(tip(format!("{}\n{}", row.name, row.detail)))
            .child(
                div()
                    .w(dp(name_w))
                    .flex_none()
                    .truncate()
                    .text_size(dp(12.5))
                    .text_color(pal.text_2)
                    .child(row.name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(dp(12.5))
                    .text_color(match row.tone {
                        Tone::Neutral => pal.text,
                        tone => tone_color(&pal, tone),
                    })
                    .child(row.detail.clone()),
            )
            .into_any_element(),
    )
}
