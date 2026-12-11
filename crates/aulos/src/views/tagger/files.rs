//! The files panel: filter strip, album clusters with their files, footer.

use aulos_core::tagger::state::library_album_key;
use aulos_core::tagger::{
    FileId, FileStatus, LookupState, TagFile, TaggerMessage, TaggerState, keys, labels,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, div, list,
};

use super::ui::{TagInput, link, mono_text};
use super::{Item, act, files_text, send};
use crate::app::AulosApp;
use crate::overlay::{Menu, MenuItem};
use crate::theme::{dp, font_mono, radius};
use crate::widgets::{
    ContextMenuExt, EmptyState, Icon, IconButton, Pill, PillKind, cover, icon, skeleton, tip,
};

const HEAD_H: f32 = 36.0;
const FILE_H: f32 = 26.0;
const LIST_PAD: f32 = 6.0;
const FILTER_H: f32 = 45.0;
const FOOTER_H: f32 = 30.0;

fn file_matches(file: &TagFile, needle: &str) -> bool {
    file.file_name().to_lowercase().contains(needle)
        || file
            .edited
            .get(keys::TITLE)
            .is_some_and(|t| t.to_lowercase().contains(needle))
}

/// Rebuilds the flattened rows (cluster headers and the files they show) for the list.
pub(super) fn sync_rows(app: &mut AulosApp, cx: &Context<AulosApp>) {
    let needle = match &app.views.tagger.filter {
        Some(field) => field.text(cx).trim().to_lowercase(),
        None => String::new(),
    };
    let st = &app.session.tagger;
    let mut items = Vec::new();
    for (ci, cluster) in st.clusters().iter().enumerate() {
        let start = items.len();
        items.push(Item::Head(ci));
        for id in &cluster.files {
            if needle.is_empty() || st.file(*id).is_some_and(|f| file_matches(f, &needle)) {
                items.push(Item::File(*id));
            }
        }
        if items.len() == start + 1 {
            items.pop();
        }
    }
    let release_applied = st.lookup().is_some_and(LookupState::applied);
    let unmatched = match st.lookup().and_then(|l| l.plan.as_ref()) {
        Some(plan) if release_applied => plan.unmatched().into_iter().collect(),
        _ => Default::default(),
    };
    let state = &mut app.views.tagger;
    state.unmatched = unmatched;
    if state.items != items {
        state.list.reset(items.len());
        state.items = items;
    }
}

/// Selects every file from `from` to `to` in display order.
pub(super) fn select_range(app: &mut AulosApp, from: FileId, to: FileId) {
    let order: Vec<FileId> = app
        .views
        .tagger
        .items
        .iter()
        .filter_map(|item| match item {
            Item::File(id) => Some(*id),
            Item::Head(_) => None,
        })
        .collect();
    let (Some(a), Some(b)) = (
        order.iter().position(|id| *id == from),
        order.iter().position(|id| *id == to),
    ) else {
        app.session.tagger.select_only(to);
        return;
    };
    let (lo, hi) = (a.min(b), a.max(b));
    app.session.tagger.select_only(order[lo]);
    for id in &order[lo + 1..=hi] {
        app.session.tagger.toggle(*id);
    }
}

pub(super) fn panel(
    app: &mut AulosApp,
    busy: bool,
    unsaved: usize,
    width: f32,
    cx: &mut Context<AulosApp>,
) -> Div {
    let pal = app.pal;
    let mut column = div()
        .flex()
        .flex_col()
        .flex_none()
        .w(dp(width))
        .h_full()
        .rounded(dp(radius::LG))
        .bg(pal.surface_1)
        .border_1()
        .border_color(pal.stroke)
        .overflow_hidden()
        .child(filter_strip(app, busy, cx));
    let empty = app.session.tagger.is_empty();
    if empty {
        return column.child(empty_body(app, cx));
    }
    sync_rows(app, cx);
    let body = if app.views.tagger.items.is_empty() {
        div()
            .flex_1()
            .p(dp(14.0))
            .text_size(dp(12.0))
            .text_color(pal.text_3)
            .child(aulos_core::fl!("tagger-ui-no-filter-match"))
            .into_any_element()
    } else {
        let state = app.views.tagger.list.clone();
        div()
            .flex_1()
            .min_h_0()
            .child(
                list(
                    state,
                    cx.processor(|app, ix, _window, cx| item(app, ix, cx)),
                )
                .size_full(),
            )
            .into_any_element()
    };
    column = column.child(body);
    column.child(footer(app, unsaved, cx))
}

fn filter_strip(app: &mut AulosApp, busy: bool, cx: &mut Context<AulosApp>) -> Div {
    let pal = app.pal;
    let st = &app.session.tagger;
    let (can_remove, can_clear) = (!busy && st.selected_count() > 0, !busy && !st.is_empty());
    let input = app
        .views
        .tagger
        .filter
        .clone()
        .map(|field| {
            div().flex_1().min_w_0().child(
                TagInput::new("tagger-filter", &field)
                    .placeholder(aulos_core::fl!("tagger-ui-filter-placeholder"))
                    .leading(Icon::FunnelSimple),
            )
        })
        .unwrap_or_else(div);
    div()
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .h(dp(FILTER_H))
        .px(dp(8.0))
        .gap(dp(4.0))
        .border_b_1()
        .border_color(pal.stroke)
        .child(input)
        .child(
            IconButton::ghost("tagger-remove", Icon::TrashSimple, cx)
                .size(24.0, 14.0)
                .tip(aulos_core::fl!("tagger-ui-remove-selected-tooltip"))
                .disabled(!can_remove)
                .on_click(act(cx, TaggerMessage::RemoveSelected)),
        )
        .child(
            IconButton::ghost("tagger-clear", Icon::Broom, cx)
                .size(24.0, 14.0)
                .tip(aulos_core::fl!("tagger-ui-clear-all-tooltip"))
                .disabled(!can_clear)
                .on_click(act(cx, TaggerMessage::ClearAll)),
        )
}

fn empty_body(app: &AulosApp, cx: &mut Context<AulosApp>) -> Div {
    let pal = app.pal;
    let st = &app.session.tagger;
    if st.loading() > 0 {
        let mut column = div()
            .flex()
            .flex_col()
            .flex_1()
            .px(dp(LIST_PAD))
            .pt(dp(10.0))
            .gap(dp(5.0))
            .child(
                div()
                    .px(dp(8.0))
                    .pb(dp(8.0))
                    .text_size(dp(11.5))
                    .text_color(pal.text_2)
                    .child(aulos_core::fl!("tagger-loading", count = st.loading())),
            );
        for i in 0..9usize {
            let inset = if i % 4 == 0 { 2.0 } else { 22.0 };
            column = column.child(div().pl(dp(inset)).child(skeleton(
                ("tagger-skel", i),
                None,
                FILE_H - 6.0,
                cx,
            )));
        }
        return column;
    }
    div().flex_1().flex().items_center().justify_center().child(
        EmptyState::new(
            Icon::MusicNotes,
            aulos_core::fl!("tagger-empty-title"),
            aulos_core::fl!("tagger-empty-hint"),
        )
        .action(
            Pill::new(
                "tagger-empty-files",
                aulos_core::fl!("tagger-ui-add-files-button"),
                PillKind::Primary,
            )
            .icon(Icon::FilePlus)
            .height(30.0)
            .on_click(act(cx, TaggerMessage::AddFiles)),
        )
        .action(
            Pill::new(
                "tagger-empty-folder",
                aulos_core::fl!("tagger-ui-add-folder-button"),
                PillKind::Secondary,
            )
            .icon(Icon::FolderPlus)
            .height(30.0)
            .on_click(act(cx, TaggerMessage::AddFolder)),
        ),
    )
}

fn item(app: &mut AulosApp, ix: usize, cx: &mut Context<AulosApp>) -> AnyElement {
    match app.views.tagger.items.get(ix).copied() {
        Some(Item::Head(ci)) => head(app, ci, ix, cx),
        Some(Item::File(id)) => file_row(app, id, cx),
        None => div().into_any_element(),
    }
}

fn head(app: &mut AulosApp, ci: usize, ix: usize, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let st = &app.session.tagger;
    let Some(cluster) = st.clusters().get(ci) else {
        return div().into_any_element();
    };
    let key = cluster.key.clone();
    let unclustered = key.is_unclustered();
    let selected = st.cluster_selected(cluster);
    let some_selected = cluster.files.iter().any(|id| st.is_selected(*id));
    let first = cluster.files.first().and_then(|id| st.file(*id));
    let album_key = first.map(|f| library_album_key(&f.original));
    let seed = if unclustered {
        "unclustered".to_owned()
    } else {
        format!("{}-{}", cluster.artist, cluster.album)
    };
    let title = if unclustered {
        aulos_core::fl!("tagger-unclustered")
    } else if cluster.album.is_empty() {
        aulos_core::fl!("tagger-ui-unknown-album")
    } else {
        cluster.album.clone()
    };
    let artist = if unclustered {
        String::new()
    } else if cluster.various {
        aulos_core::fl!("tagger-various-artists")
    } else if cluster.artist.is_empty() {
        aulos_core::fl!("tagger-unknown-artist")
    } else {
        cluster.artist.clone()
    };
    let meta = labels::dotted([artist, files_text(cluster.files.len())]);
    let thumb = album_key.and_then(|k| app.covers.thumb(&k, &app.session.library.covers, cx));

    let checkbox = div()
        .id(("tagger-cluster-check", ix))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(dp(14.0))
        .rounded(dp(radius::XS))
        .cursor_pointer()
        .when(selected || some_selected, |d| {
            d.bg(pal.text).child(icon(
                if selected { Icon::Check } else { Icon::Minus },
                10.0,
                false,
                pal.bg,
            ))
        })
        .when(!(selected || some_selected), |d| {
            d.border_1().border_color(pal.text_4)
        })
        .on_click({
            let key = key.clone();
            cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                send(app, TaggerMessage::ToggleCluster(key.clone()), cx);
            })
        });

    let menu_key = key.clone();
    let entity = cx.entity();
    let select_key = key.clone();
    div()
        .px(dp(LIST_PAD))
        .pt(dp(if ix == 0 { LIST_PAD } else { 0.0 }))
        .child(
            div()
                .id(("tagger-cluster", ix))
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(8.0))
                .h(dp(HEAD_H))
                .pl(dp(6.0))
                .pr(dp(4.0))
                .rounded(dp(5.0))
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| {
                    send(app, TaggerMessage::SelectCluster(select_key.clone()), cx);
                }))
                .on_context_menu(entity, move |app, _cx| {
                    cluster_menu(app, menu_key.clone(), unclustered)
                })
                .child(checkbox)
                .child(cover(thumb, 24.0, radius::XS, &seed, pal))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .h(dp(15.0))
                                .text_size(dp(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text)
                                .child(title),
                        )
                        .child(
                            div()
                                .truncate()
                                .h(dp(14.0))
                                .text_size(dp(11.0))
                                .text_color(pal.text_3)
                                .child(meta),
                        ),
                ),
        )
        .into_any_element()
}

fn cluster_menu(app: &AulosApp, key: aulos_core::tagger::ClusterKey, unclustered: bool) -> Menu {
    let st = &app.session.tagger;
    let busy = st.is_busy();
    let key_set = app.session.config.config.acoustid_key().is_some();
    let editable = st
        .clusters()
        .iter()
        .find(|c| c.key == key)
        .is_some_and(|c| {
            c.files
                .iter()
                .filter_map(|id| st.file(*id))
                .any(TagFile::is_editable)
        });
    let item = |label: String, enabled: bool, msg: TaggerMessage| {
        MenuItem::new(None, label)
            .enabled(enabled)
            .on_select(move |app, _, cx| send(app, msg, cx))
    };
    let mut menu = Menu::new().width(240.0).item(item(
        aulos_core::fl!("tagger-cluster-select"),
        true,
        TaggerMessage::SelectCluster(key.clone()),
    ));
    menu = menu.item(item(
        aulos_core::fl!("tagger-cluster-lookup"),
        !busy && editable,
        TaggerMessage::LookupCluster(key.clone()),
    ));
    menu = menu.item(item(
        aulos_core::fl!("tagger-cluster-scan"),
        !busy && editable && key_set,
        TaggerMessage::ScanCluster(key.clone()),
    ));
    if !unclustered {
        menu = menu.item(item(
            aulos_core::fl!("tagger-cluster-add-release"),
            !busy,
            TaggerMessage::AddAsRelease(Some(key)),
        ));
    }
    menu
}

fn file_row(app: &mut AulosApp, id: FileId, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let accent = app.accent;
    let st = &app.session.tagger;
    let Some(file) = st.file(id) else {
        return div().into_any_element();
    };
    let selected = st.is_selected(id);
    let unmatched = app.views.tagger.unmatched.contains(&id);
    let dot = match &file.status {
        FileStatus::Unchanged => None,
        FileStatus::Modified => Some(pal.warn),
        FileStatus::Saving => Some(accent.fill),
        FileStatus::Saved => Some(pal.ok),
        FileStatus::Error(_) => Some(pal.danger),
    };
    let score = match (&file.assignment, unmatched) {
        (Some(a), _) => Some((format!("{}%", labels::percent(a.score)), pal.text_3)),
        (None, true) => Some((aulos_core::fl!("tagger-ui-no-match"), pal.warn)),
        (None, false) => None,
    };
    let number = labels::track_label(&file.edited);
    let title = file
        .edited
        .get(keys::TITLE)
        .filter(|t| !t.trim().is_empty())
        .map_or_else(|| file.file_name(), str::to_owned);
    let editable = file.is_editable();
    let tooltip = tooltip_text(file, unmatched);
    let ink = if selected { pal.text } else { pal.text_2 };
    div()
        .px(dp(LIST_PAD))
        .pb(dp(1.0))
        .child(
            div()
                .id(("tagger-file", id as usize))
                .flex()
                .flex_row()
                .items_center()
                .h(dp(FILE_H))
                .pl(dp(28.0))
                .pr(dp(6.0))
                .rounded(dp(5.0))
                .cursor_pointer()
                .when(selected, |d| d.bg(pal.row_sel))
                .when(!selected, |d| d.hover(move |s| s.bg(pal.hover)))
                .on_click(cx.listener(move |app, ev: &ClickEvent, _, cx| {
                    let m = ev.modifiers();
                    let anchor = app.views.tagger.anchor;
                    if m.control || m.platform {
                        send(app, TaggerMessage::ToggleFile(id), cx);
                        app.views.tagger.anchor = Some(id);
                    } else if let (true, Some(from)) = (m.shift, anchor) {
                        select_range(app, from, id);
                        cx.notify();
                    } else {
                        send(app, TaggerMessage::SelectFile(id), cx);
                        app.views.tagger.anchor = Some(id);
                    }
                }))
                .tooltip(tip(tooltip))
                .child(
                    div()
                        .w(dp(20.0))
                        .flex_none()
                        .flex()
                        .justify_end()
                        .child(mono_text(number, 10.5, pal.text_3)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ml(dp(6.0))
                        .truncate()
                        .text_size(dp(12.5))
                        .text_color(ink)
                        .child(title),
                )
                .when(!editable, |d| {
                    d.child(div().flex_none().ml(dp(8.0)).child(icon(
                        Icon::LockSimple,
                        11.0,
                        false,
                        pal.text_3,
                    )))
                })
                .when_some(score, |d, (text, color)| {
                    d.child(
                        div()
                            .flex_none()
                            .ml(dp(8.0))
                            .font_family(font_mono())
                            .text_size(dp(10.5))
                            .text_color(color)
                            .child(text),
                    )
                })
                .when_some(dot, |d, color| {
                    d.child(
                        div()
                            .flex_none()
                            .ml(dp(8.0))
                            .size(dp(6.0))
                            .rounded_full()
                            .bg(color),
                    )
                }),
        )
        .into_any_element()
}

fn tooltip_text(file: &TagFile, unmatched: bool) -> SharedString {
    let mut lines = vec![file.file_name()];
    match &file.status {
        FileStatus::Unchanged => {}
        FileStatus::Modified => lines.push(aulos_core::fl!("tagger-status-modified")),
        FileStatus::Saving => lines.push(aulos_core::fl!("tagger-status-saving")),
        FileStatus::Saved => lines.push(aulos_core::fl!("tagger-status-saved")),
        FileStatus::Error(error) => lines.push(aulos_core::fl!(
            "tagger-status-error",
            error = error.to_string()
        )),
    }
    if let Some(a) = &file.assignment {
        lines.push(aulos_core::fl!(
            "tagger-assignment",
            number = a.number.to_string(),
            title = a.title.as_str(),
            score = labels::percent(a.score)
        ));
    } else if unmatched {
        lines.push(aulos_core::fl!("tagger-unmatched"));
    }
    if let Some(reason) = file.read_only_reason() {
        lines.push(aulos_core::fl!(
            "tagger-ui-read-only-reason",
            reason = reason.to_string()
        ));
    }
    lines.join("\n").into()
}

fn footer(app: &AulosApp, unsaved: usize, cx: &mut Context<AulosApp>) -> Div {
    let pal = app.pal;
    let st: &TaggerState = &app.session.tagger;
    let total = st.files().len();
    let selected = st.selected_count();
    let mut parts = vec![
        files_text(total),
        aulos_core::fl!("tagger-selected-count", count = selected),
    ];
    if st.loading() > 0 {
        parts.push(aulos_core::fl!("tagger-loading", count = st.loading()));
    }
    let summary = labels::dotted(parts);
    let (label, msg) = if selected < total {
        (
            aulos_core::fl!("tagger-select-all"),
            TaggerMessage::SelectAll,
        )
    } else {
        (
            aulos_core::fl!("tagger-clear"),
            TaggerMessage::ClearSelection,
        )
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .h(dp(FOOTER_H))
        .pl(dp(10.0))
        .pr(dp(4.0))
        .border_t_1()
        .border_color(pal.stroke)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(11.0))
                .text_color(pal.text_3)
                .child(summary),
        )
        .child(link("tagger-select-all", label, true, &pal, act(cx, msg)))
        .child(link(
            "tagger-revert-all",
            aulos_core::fl!("tagger-revert-all"),
            unsaved > 0 && !st.is_saving(),
            &pal,
            act(cx, TaggerMessage::RevertAll),
        ))
}
