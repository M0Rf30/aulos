//! The Match tab: reviews the MusicBrainz release applied to the selected files. It lists the
//! release's changes field by field (each can be kept as the files have it) and how the files
//! line up with the release's tracks (each can be matched to another track).
//!
//! The release is applied to the editor's edits as soon as it is chosen, so the edits are the
//! preview: nothing is written until Save, and undo takes the release back.

use std::rc::Rc;

use aulos_core::tagger::edit::join_values;
use aulos_core::tagger::labels::Tone;
use aulos_core::tagger::{FieldValue, MatchField, Remote, TaggerMessage, labels};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, div,
};

use super::ui::{FieldDropdown, GAP, caps, first_line, hint, link, mono_text, tone_hint};
use super::{act, send};
use crate::app::AulosApp;
use crate::theme::{dp, radius};
use crate::widgets::{ControlExt as _, Pill, PillKind, Toggle, tip};

const ROW_H: f32 = 30.0;
const USE_W: f32 = 52.0;
const SCORE_W: f32 = 44.0;

fn shown(value: &FieldValue) -> String {
    match value {
        FieldValue::Empty => "—".to_owned(),
        FieldValue::Same(values) => first_line(&join_values(values)),
        FieldValue::Mixed => aulos_core::fl!("tagger-different-values"),
    }
}

/// The fields of the release, from the cache for the editor's current revision.
fn fields(app: &mut AulosApp) -> Vec<MatchField> {
    let revision = app.session.tagger.revision();
    if let Some((cached, fields)) = &app.views.tagger.matching
        && *cached == revision
    {
        return fields.clone();
    }
    let fields = app.session.tagger.release_diff().unwrap_or_default();
    app.views.tagger.matching = Some((revision, fields.clone()));
    fields
}

fn section(title: String, app: &AulosApp) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(GAP))
        .child(caps(title, &app.pal))
}

/// The "Other versions" block: the other releases of the chosen release's group, listed on
/// request; picking one switches the lookup to it. `None` when the release has no group.
fn versions(app: &AulosApp, applied: bool, cx: &mut Context<AulosApp>) -> Option<Div> {
    let pal = app.pal;
    let lookup = app.session.tagger.lookup()?;
    lookup.release_group_id()?;
    let mut body = div().flex().flex_col();
    let mut load = None;
    match &lookup.versions {
        Remote::Idle => {
            load = Some(act(cx, TaggerMessage::LoadVersions));
        }
        Remote::Loading => {
            body = body.child(hint(aulos_core::fl!("tagger-match-versions-loading"), &pal));
        }
        Remote::Failed(error) => {
            body = body.child(tone_hint(
                aulos_core::fl!("tagger-match-versions-failed", error = error.clone()),
                Tone::Danger,
                &pal,
            ));
            load = Some(act(cx, TaggerMessage::LoadVersions));
        }
        Remote::Ready(versions) if versions.is_empty() => {
            body = body.child(hint(aulos_core::fl!("tagger-match-versions-none"), &pal));
        }
        Remote::Ready(versions) => {
            for (ix, version) in versions.iter().enumerate() {
                let current = lookup.chosen.as_deref() == Some(version.id.as_str());
                let id = version.id.clone();
                let tooltip = version.extra.clone();
                let row = div()
                    .id(("tagger-match-version", ix))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(dp(GAP))
                    .h(dp(ROW_H))
                    .px(dp(4.0))
                    .rounded(dp(radius::SM))
                    .text_size(dp(12.5))
                    .text_color(if current { pal.text } else { pal.text_2 })
                    .when(!tooltip.is_empty(), |d| d.tooltip(tip(tooltip.clone())))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(version.name.clone()),
                    )
                    .when(current, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(dp(11.0))
                                .text_color(pal.text_3)
                                .child(aulos_core::fl!("tagger-match-versions-current")),
                        )
                    })
                    .when(!current && applied, |d| {
                        d.control(&pal, Role::Button)
                            .aria_label(version.name.clone())
                            .cursor_pointer()
                            .hover_style(move |s| s.bg(pal.hover))
                            .on_click(act(cx, TaggerMessage::ChooseRelease(id)))
                    });
                body = body.child(row);
            }
        }
    }
    Some(
        div()
            .flex()
            .flex_col()
            .gap(dp(4.0))
            .child(
                section(aulos_core::fl!("tagger-match-versions"), app)
                    .child(div().flex_1())
                    .when_some(load, |d, handler| {
                        d.child(link(
                            "tagger-match-versions-load",
                            aulos_core::fl!("tagger-match-versions-load"),
                            true,
                            &pal,
                            handler,
                        ))
                    }),
            )
            .child(body),
    )
}

pub(super) fn panel(
    app: &mut AulosApp,
    pinned: bool,
    width: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let applied = app.session.tagger.lookup().is_some_and(|l| l.applied());
    let diff = fields(app);

    // --- the fields the release changes
    let mut changes = div().flex().flex_col();
    if !applied {
        changes = changes
            .child(hint(aulos_core::fl!("tagger-match-undone"), &pal))
            .child(
                div().pt(dp(6.0)).child(
                    Pill::new(
                        "tagger-match-reapply",
                        aulos_core::fl!("tagger-match-reapply"),
                        PillKind::Primary,
                    )
                    .height(30.0)
                    .on_click(act(cx, TaggerMessage::ReapplyRelease)),
                ),
            );
    } else if diff.is_empty() {
        changes = changes.child(hint(aulos_core::fl!("tagger-match-nochange"), &pal));
    } else {
        let value_w = ((width - 24.0 - 120.0 - USE_W - 3.0 * GAP) / 2.0).max(80.0);
        changes = changes.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(GAP))
                .h(dp(24.0))
                .child(
                    caps(aulos_core::fl!("tagger-match-col-field"), &pal)
                        .w(dp(120.0))
                        .flex_none(),
                )
                .child(
                    caps(aulos_core::fl!("tagger-match-col-now"), &pal)
                        .w(dp(value_w))
                        .flex_none(),
                )
                .child(
                    caps(aulos_core::fl!("tagger-match-col-release"), &pal)
                        .w(dp(value_w))
                        .flex_none(),
                ),
        );
        let entity = cx.entity();
        for (ix, field) in diff.iter().enumerate() {
            let key = field.key.clone();
            let entity = entity.clone();
            let toggle_key = key.clone();
            let muted = if field.keep { pal.text_3 } else { pal.text };
            changes = changes.child(
                div()
                    .id(("tagger-match-field", ix))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(dp(GAP))
                    .h(dp(ROW_H))
                    .tooltip(tip(format!(
                        "{}  ({})",
                        labels::field_label(&key),
                        field.files
                    )))
                    .child(
                        div()
                            .w(dp(120.0))
                            .flex_none()
                            .truncate()
                            .text_size(dp(12.5))
                            .text_color(pal.text_2)
                            .child(labels::field_label(&key)),
                    )
                    .child(
                        div()
                            .w(dp(value_w))
                            .flex_none()
                            .truncate()
                            .text_size(dp(12.5))
                            .text_color(if field.keep { pal.text } else { pal.text_3 })
                            .child(shown(&field.before)),
                    )
                    .child(
                        div()
                            .w(dp(value_w))
                            .flex_none()
                            .truncate()
                            .text_size(dp(12.5))
                            .when(field.keep, |d| d.line_through())
                            .text_color(muted)
                            .child(shown(&field.after)),
                    )
                    .child(
                        Toggle::new(("tagger-match-use", ix), !field.keep)
                            .label(labels::field_label(&key))
                            .on_change(move |_, _, cx| {
                                let key = toggle_key.clone();
                                entity.update(cx, |app, cx| {
                                    send(app, TaggerMessage::ToggleKeep(key), cx);
                                });
                            }),
                    ),
            );
        }
    }

    // --- how the files line up with the tracks
    let plan = app
        .session
        .tagger
        .lookup()
        .and_then(|l| l.plan.as_ref())
        .cloned();
    let mut files = div().flex().flex_col();
    if let Some(plan) = plan {
        let options: Rc<Vec<String>> = Rc::new(
            std::iter::once(aulos_core::fl!("tagger-match-no-track"))
                .chain(
                    plan.release
                        .tracks
                        .iter()
                        .map(|t| labels::release_track_label(&t.metadata)),
                )
                .collect(),
        );
        let entity = cx.entity();
        let name_w = (width * 0.32).clamp(120.0, 280.0);
        for (ix, entry) in plan.entries.iter().enumerate() {
            let file = entry.file;
            let name = app
                .session
                .tagger
                .file(file)
                .map(|f| f.file_name())
                .unwrap_or_default();
            let selected = entry.assignment.as_ref().map_or(0, |a| a.track + 1);
            let value = options.get(selected).cloned().unwrap_or_default();
            let opts = Rc::clone(&options);
            let dropdown = FieldDropdown::new(
                ("tagger-match-track", ix),
                value,
                Some(selected),
                move || (*opts).clone(),
                entity.clone(),
                move |app, pick, _, cx| {
                    let track = pick.checked_sub(1);
                    send(app, TaggerMessage::AssignTrack { file, track }, cx);
                },
            )
            .height(26.0)
            .menu_width(340.0);
            let score = entry
                .assignment
                .as_ref()
                .map(|a| format!("{}%", labels::percent(a.score)))
                .unwrap_or_default();
            files = files.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(dp(GAP))
                    .h(dp(ROW_H))
                    .child(
                        div()
                            .w(dp(name_w))
                            .flex_none()
                            .truncate()
                            .text_size(dp(12.5))
                            .text_color(pal.text_2)
                            .child(name),
                    )
                    .child(div().flex_1().min_w_0().child(dropdown))
                    .child(
                        div()
                            .w(dp(SCORE_W))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .child(mono_text(score, 10.5, pal.text_3)),
                    ),
            );
        }
    }

    let versions = versions(app, applied, cx);
    let keep_all = diff.iter().any(|f| !f.keep);
    let body = div()
        .id("tagger-match-body")
        .when(pinned, |d| d.flex_1().min_h_0().overflow_y_scroll())
        .flex()
        .flex_col()
        .gap(dp(12.0))
        .p(dp(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(dp(4.0))
                .child(
                    section(aulos_core::fl!("tagger-match-fields"), app)
                        .child(div().flex_1())
                        .when(applied && !diff.is_empty(), |d| {
                            d.child(link(
                                "tagger-match-keep-all",
                                aulos_core::fl!("tagger-match-keep-all"),
                                keep_all,
                                &pal,
                                act(cx, TaggerMessage::KeepAll(true)),
                            ))
                            .child(link(
                                "tagger-match-take-all",
                                aulos_core::fl!("tagger-match-take-all"),
                                diff.iter().any(|f| f.keep),
                                &pal,
                                act(cx, TaggerMessage::KeepAll(false)),
                            ))
                        }),
                )
                .child(changes),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(dp(4.0))
                .child(section(aulos_core::fl!("tagger-match-files"), app))
                .child(files),
        )
        .children(versions);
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
        .child(body)
        .into_any_element()
}
