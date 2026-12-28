//! The files panel: filter strip, the sortable table of files (clustered by album until a
//! column sorts it), footer.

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
use crate::theme::{Palette, dp, font_mono, radius};
use crate::widgets::{
    ContextMenuExt, ControlExt as _, EmptyState, Icon, IconButton, Pill, PillKind, cover, gesture,
    icon, skeleton, tip,
};

const HEAD_H: f32 = 36.0;
const FILE_H: f32 = 26.0;
const LIST_PAD: f32 = 6.0;
const FILTER_H: f32 = 45.0;
const FOOTER_H: f32 = 30.0;

fn file_matches(file: &TagFile, needle: &str) -> bool {
    let has = |text: &str| text.to_lowercase().contains(needle);
    has(&file.file_name())
        || [keys::TITLE, keys::ARTIST, keys::ALBUM]
            .iter()
            .any(|key| file.edited.get(key).is_some_and(has))
}

/// A column of the files table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Col {
    File,
    Title,
    Artist,
    Album,
    Track,
    Status,
}

impl Col {
    fn label(self) -> String {
        match self {
            Self::File => aulos_core::fl!("tagger-col-file"),
            Self::Title => aulos_core::fl!("tagger-col-title"),
            Self::Artist => aulos_core::fl!("tagger-col-artist"),
            Self::Album => aulos_core::fl!("tagger-col-album"),
            Self::Track => aulos_core::fl!("tagger-col-track"),
            Self::Status => aulos_core::fl!("tagger-col-status"),
        }
    }
}

/// What the rows of the list were last built for.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct RowsKey {
    revision: u64,
    needle: String,
    sort: Option<(Col, bool)>,
}

const TRACK_W: f32 = 34.0;
const STATUS_W: f32 = 70.0;
const COL_GAP: f32 = 8.0;
const HEADER_H: f32 = 24.0;
/// Room left of the first column for the cluster checkboxes' indent.
const LEAD_CLUSTERED: f32 = 28.0;
const LEAD_SORTED: f32 = 8.0;

/// Without Shift or Ctrl (phones, touch screens) each file row has a checkbox to pick several.
fn pickable(app: &AulosApp) -> bool {
    app.compact() || gesture::touch_ui()
}

/// The room left of a file row's first column.
fn row_lead(app: &AulosApp) -> f32 {
    if app.views.tagger.sort.is_none() || pickable(app) {
        LEAD_CLUSTERED
    } else {
        LEAD_SORTED
    }
}

/// The box of a selection checkbox: ticked, partly ticked or empty.
fn check_box(pal: &Palette, all: bool, some: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(dp(14.0))
        .rounded(dp(radius::XS))
        .when(all || some, |d| {
            d.bg(pal.text).child(icon(
                if all { Icon::Check } else { Icon::Minus },
                10.0,
                false,
                pal.bg,
            ))
        })
        .when(!(all || some), |d| d.border_1().border_color(pal.text_4))
}

/// The columns a panel `width` dp wide shows, with their widths.
fn layout(width: f32, lead: f32) -> Vec<(Col, f32)> {
    let cols: &[Col] = if width < 340.0 {
        &[Col::Title, Col::Track, Col::Status]
    } else if width < 460.0 {
        &[Col::Title, Col::Artist, Col::Track, Col::Status]
    } else if width < 580.0 {
        &[Col::File, Col::Title, Col::Artist, Col::Track, Col::Status]
    } else {
        &[
            Col::File,
            Col::Title,
            Col::Artist,
            Col::Album,
            Col::Track,
            Col::Status,
        ]
    };
    let fixed = |c: Col| match c {
        Col::Track => TRACK_W,
        Col::Status => STATUS_W,
        _ => 0.0,
    };
    let weight = |c: Col| match c {
        Col::File | Col::Album | Col::Artist => 1.0,
        Col::Title => 1.3,
        _ => 0.0,
    };
    let fixed_total: f32 = cols.iter().map(|c| fixed(*c)).sum();
    let weights: f32 = cols.iter().map(|c| weight(*c)).sum();
    let inner = width - 2.0 - 2.0 * LIST_PAD - lead - 10.0 - COL_GAP * (cols.len() as f32 - 1.0);
    let flexible = (inner - fixed_total).max(40.0 * weights);
    cols.iter()
        .map(|c| {
            let w = if weight(*c) > 0.0 {
                flexible * weight(*c) / weights
            } else {
                fixed(*c)
            };
            (*c, w)
        })
        .collect()
}

/// A sortable value of a file for a column.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum SortKey {
    Rank(u8),
    Number(u32, u32),
    Text(String),
}

fn leading_number(text: &str) -> Option<u32> {
    let digits: String = text
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

fn sort_key(file: &TagFile, col: Col) -> SortKey {
    let text = |key: &str| SortKey::Text(file.edited.get(key).unwrap_or_default().to_lowercase());
    match col {
        Col::File => SortKey::Text(file.file_name().to_lowercase()),
        Col::Title => text(keys::TITLE),
        Col::Artist => text(keys::ARTIST),
        Col::Album => text(keys::ALBUM),
        Col::Track => SortKey::Number(
            file.edited
                .get(keys::DISCNUMBER)
                .and_then(leading_number)
                .unwrap_or(0),
            file.edited
                .get(keys::TRACKNUMBER)
                .and_then(leading_number)
                .unwrap_or(u32::MAX),
        ),
        Col::Status => SortKey::Rank(match file.status {
            FileStatus::Error(_) => 0,
            FileStatus::Modified => 1,
            FileStatus::Saving => 2,
            FileStatus::Saved => 3,
            FileStatus::Unchanged => 4,
        }),
    }
}

/// Sorts `ids` by `col` (stable, so equal values keep the order they came in).
fn sorted(st: &TaggerState, ids: Vec<FileId>, col: Col, ascending: bool) -> Vec<FileId> {
    let mut keyed: Vec<(SortKey, FileId)> = ids
        .into_iter()
        .filter_map(|id| Some((sort_key(st.file(id)?, col), id)))
        .collect();
    keyed.sort_by(|a, b| {
        if ascending {
            a.0.cmp(&b.0)
        } else {
            b.0.cmp(&a.0)
        }
    });
    keyed.into_iter().map(|(_, id)| id).collect()
}

/// Cycles the sort of `col`: ascending, descending, then the clusters again.
fn toggle_sort(app: &mut AulosApp, col: Col) {
    let state = &mut app.views.tagger;
    state.sort = match state.sort {
        Some((c, true)) if c == col => Some((col, false)),
        Some((c, false)) if c == col => None,
        _ => Some((col, true)),
    };
}

/// Rebuilds the flattened rows (cluster headers and the files they show) for the list, and
/// the full visual order the tools number and rename by.
pub(super) fn sync_rows(app: &mut AulosApp, cx: &Context<AulosApp>) {
    let needle = match &app.views.tagger.filter {
        Some(field) => field.text(cx).trim().to_lowercase(),
        None => String::new(),
    };
    let st = &app.session.tagger;
    let release_applied = st.lookup().is_some_and(LookupState::applied);
    let unmatched = match st.lookup().and_then(|l| l.plan.as_ref()) {
        Some(plan) if release_applied => plan.unmatched().into_iter().collect(),
        _ => Default::default(),
    };
    let key = RowsKey {
        revision: st.revision(),
        needle,
        sort: app.views.tagger.sort,
    };
    if app.views.tagger.rows_key.as_ref() == Some(&key) {
        app.views.tagger.unmatched = unmatched;
        return;
    }
    let visible = |id: &FileId| {
        key.needle.is_empty() || st.file(*id).is_some_and(|f| file_matches(f, &key.needle))
    };
    let mut items = Vec::new();
    let order = match key.sort {
        None => {
            for (ci, cluster) in st.clusters().iter().enumerate() {
                let start = items.len();
                items.push(Item::Head(ci));
                items.extend(
                    cluster
                        .files
                        .iter()
                        .filter(|id| visible(id))
                        .map(|id| Item::File(*id)),
                );
                if items.len() == start + 1 {
                    items.pop();
                }
            }
            st.display_order().to_vec()
        }
        Some((col, ascending)) => {
            let order = sorted(st, st.display_order().to_vec(), col, ascending);
            items.extend(
                order
                    .iter()
                    .filter(|id| visible(id))
                    .map(|id| Item::File(*id)),
            );
            order
        }
    };
    let state = &mut app.views.tagger;
    state.unmatched = unmatched;
    state.order = order;
    // An edit that moves or adds rows rebuilds the list; only a new filter or sort starts it
    // from the top again.
    let same_view = state
        .rows_key
        .as_ref()
        .is_some_and(|old| old.needle == key.needle && old.sort == key.sort);
    state.rows_key = Some(key);
    if state.items != items {
        let top = state.list.logical_scroll_top();
        state.list.reset(items.len());
        if same_view {
            state.list.scroll_to(top);
        }
        state.items = items;
    }
}

/// The files the list shows, top to bottom.
fn visible_files(app: &AulosApp) -> Vec<FileId> {
    app.views
        .tagger
        .items
        .iter()
        .filter_map(|item| match item {
            Item::File(id) => Some(*id),
            Item::Head(_) => None,
        })
        .collect()
}

/// Selects every file from `from` to `to` as the list shows them; `extend` keeps what was
/// selected.
pub(super) fn select_range(app: &mut AulosApp, from: FileId, to: FileId, extend: bool) {
    let order = visible_files(app);
    let (Some(a), Some(b)) = (
        order.iter().position(|id| *id == from),
        order.iter().position(|id| *id == to),
    ) else {
        app.session.tagger.select_only(to);
        return;
    };
    let range = &order[a.min(b)..=a.max(b)];
    app.session.tagger.select_many(range, extend);
}

/// Up / Down: moves the selection one file (it collapses to that file).
pub(super) fn step_selection(app: &mut AulosApp, delta: isize) {
    let order = visible_files(app);
    if order.is_empty() {
        return;
    }
    let st = &app.session.tagger;
    let current = app
        .views
        .tagger
        .anchor
        .filter(|id| st.is_selected(*id))
        .or_else(|| order.iter().copied().find(|id| st.is_selected(*id)));
    let target = match current.and_then(|id| order.iter().position(|o| *o == id)) {
        Some(ix) => (ix as isize + delta).clamp(0, order.len() as isize - 1) as usize,
        None if delta < 0 => order.len() - 1,
        None => 0,
    };
    let id = order[target];
    app.session.tagger.select_only(id);
    app.views.tagger.anchor = Some(id);
    if let Some(ix) = app
        .views
        .tagger
        .items
        .iter()
        .position(|item| *item == Item::File(id))
    {
        app.views.tagger.list.scroll_to_reveal_item(ix);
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
    let lead = row_lead(app);
    app.views.tagger.cols = layout(width, lead);
    column = column.child(table_header(app, lead, cx));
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

/// The clickable column captions; the sorted column shows its direction.
fn table_header(app: &AulosApp, lead: f32, cx: &mut Context<AulosApp>) -> Div {
    let pal = app.pal;
    let sort = app.views.tagger.sort;
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .h(dp(HEADER_H))
        .px(dp(LIST_PAD))
        .pl(dp(LIST_PAD + lead))
        .pr(dp(LIST_PAD + 10.0))
        .gap(dp(COL_GAP))
        .border_b_1()
        .border_color(pal.stroke);
    for (ix, (col, w)) in app.views.tagger.cols.iter().copied().enumerate() {
        let active = sort.filter(|(c, _)| *c == col);
        let right = matches!(col, Col::Track);
        row = row.child(
            div()
                .id(("tagger-col", ix))
                .control(&pal, gpui::Role::Button)
                .aria_label(col.label())
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(3.0))
                .flex_none()
                .w(dp(w))
                .h_full()
                .cursor_pointer()
                .when(right, |d| d.justify_end())
                .hover_style(move |s| s.text_color(pal.text))
                .on_click(cx.listener(move |app, _, _, cx| {
                    toggle_sort(app, col);
                    cx.notify();
                }))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(dp(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if active.is_some() {
                            pal.text
                        } else {
                            pal.text_3
                        })
                        .child(col.label()),
                )
                .when_some(active, |d, (_, ascending)| {
                    d.child(icon(
                        if ascending {
                            Icon::CaretUp
                        } else {
                            Icon::CaretDown
                        },
                        9.0,
                        false,
                        pal.text,
                    ))
                }),
        );
    }
    row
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

    let checkbox = check_box(&pal, selected, some_selected)
        .id(("tagger-cluster-check", ix))
        .cursor_pointer()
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
    let cols = app.views.tagger.cols.clone();
    let shows_file = cols.iter().any(|(c, _)| *c == Col::File);
    let text_of = |key: &str| file.edited.get(key).unwrap_or_default().to_owned();
    let editable = file.is_editable();
    let tooltip = tooltip_text(file, unmatched);
    let ink = if selected { pal.text } else { pal.text_2 };
    let lead = row_lead(app);
    let pick = pickable(app).then(|| {
        div()
            .id(("tagger-file-check", id as usize))
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(dp(lead))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(move |app, _, window, cx| {
                cx.stop_propagation();
                send(app, TaggerMessage::ToggleFile(id), cx);
                app.views.tagger.anchor = Some(id);
                super::focus_page(app, window, cx);
            }))
            .child(check_box(&pal, selected, false))
    });
    let mut row = div()
        .id(("tagger-file", id as usize))
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(COL_GAP))
        .h(dp(FILE_H))
        .pl(dp(lead))
        .pr(dp(6.0))
        .rounded(dp(5.0))
        .cursor_pointer()
        .when(selected, |d| d.bg(pal.row_sel))
        .when(!selected, |d| d.hover_style(move |s| s.bg(pal.hover)))
        .on_click(cx.listener(move |app, ev: &ClickEvent, window, cx| {
            let m = ev.modifiers();
            let anchor = app.views.tagger.anchor;
            let toggle = m.control || m.platform;
            if let (true, Some(from)) = (m.shift, anchor) {
                select_range(app, from, id, toggle);
                cx.notify();
            } else if toggle {
                send(app, TaggerMessage::ToggleFile(id), cx);
                app.views.tagger.anchor = Some(id);
            } else {
                send(app, TaggerMessage::SelectFile(id), cx);
                app.views.tagger.anchor = Some(id);
            }
            super::focus_page(app, window, cx);
        }))
        .tooltip(tip(tooltip))
        .children(pick);
    for (col, w) in cols {
        let cell = || {
            div()
                .flex_none()
                .w(dp(w))
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
        };
        let text_cell = |text: String, color| {
            cell().child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(dp(12.5))
                    .text_color(color)
                    .child(text),
            )
        };
        row = row.child(match col {
            Col::File => text_cell(file.file_name(), pal.text_3),
            Col::Title => {
                let title = text_of(keys::TITLE);
                if title.trim().is_empty() && !shows_file {
                    text_cell(file.file_name(), ink)
                } else {
                    text_cell(title, ink)
                }
            }
            Col::Artist => text_cell(text_of(keys::ARTIST), pal.text_2),
            Col::Album => text_cell(text_of(keys::ALBUM), pal.text_2),
            Col::Track => cell()
                .justify_end()
                .child(mono_text(number.clone(), 10.5, pal.text_3)),
            Col::Status => cell()
                .justify_end()
                .gap(dp(6.0))
                .when(!editable, |d| {
                    d.child(icon(Icon::LockSimple, 11.0, false, pal.text_3))
                })
                .when_some(score.clone(), |d, (text, color)| {
                    d.child(
                        div()
                            .flex_none()
                            .font_family(font_mono())
                            .text_size(dp(10.5))
                            .text_color(color)
                            .child(text),
                    )
                })
                .when_some(dot, |d, color| {
                    d.child(div().flex_none().size(dp(6.0)).rounded_full().bg(color))
                }),
        });
    }
    div()
        .px(dp(LIST_PAD))
        .pb(dp(1.0))
        .child(row)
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
