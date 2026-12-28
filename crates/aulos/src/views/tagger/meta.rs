//! The metadata card: the selection's title bar, the Field / On disk / New table and the
//! add-field form.

use aulos_core::tagger::keys::{self, KNOWN_KEYS};
use aulos_core::tagger::{FieldRow, FieldValue, TaggerMessage, edit::join_values, labels};
use gpui::ColorExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, Window, div, uniform_list,
};

use super::keys as page_keys;
use super::ui::{FieldDropdown, GAP, TagInput, caps, first_line, hint};
use super::{act, input, send};
use crate::app::AulosApp;
use crate::theme::{dp, radius};
use crate::widgets::{ControlExt as _, EmptyState, Icon, IconButton, Pill, PillKind, icon, tip};

const FIELD_ROW_H: f32 = 34.0;
const TOP_BAR_H: f32 = 38.0;
const CAPTIONS_H: f32 = 28.0;
const ADD_ROW_H: f32 = 32.0;
const NAME_W: f32 = 120.0;
const ACTIONS_W: f32 = 44.0;

/// Widths of the Field / On disk / New columns of a card `card_w` dp wide.
fn columns(card_w: f32) -> (f32, f32) {
    let rest = (card_w - 2.0 - 24.0 - NAME_W - 2.0 * GAP).max(60.0);
    (rest / 2.2, rest * 1.2 / 2.2)
}

/// The meta card. `pinned`: it fills its parent's height, with the rows scrolling between the
/// pinned captions and the add-field footer; otherwise it grows with its rows.
pub(super) fn card(
    app: &mut AulosApp,
    window: &mut Window,
    selection_editable: bool,
    selected_dirty: bool,
    pinned: bool,
    card_w: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let st = &app.session.tagger;
    let selected = st.selected_count();
    let mut column = div()
        .flex()
        .flex_col()
        .flex_none()
        .w(dp(card_w))
        .rounded(dp(radius::LG))
        .bg(pal.surface_1)
        .border_1()
        .border_color(pal.stroke)
        .overflow_hidden()
        .when(pinned, |d| d.h_full())
        .child(top_bar(app, selection_editable, selected_dirty));
    if selected == 0 {
        let (title, body) = if st.is_empty() {
            (
                aulos_core::fl!("tagger-ui-meta-nothing-title"),
                aulos_core::fl!("tagger-ui-meta-nothing-hint"),
            )
        } else {
            (
                aulos_core::fl!("tagger-metadata-empty-title"),
                aulos_core::fl!("tagger-metadata-empty-hint"),
            )
        };
        return column
            .child(
                div()
                    .py(dp(20.0))
                    .flex()
                    .justify_center()
                    .child(EmptyState::new(Icon::PencilSimple, title, body)),
            )
            .into_any_element();
    }

    let (disk_w, new_w) = columns(card_w);
    column = column.child(captions(app, disk_w, new_w));
    if !selection_editable {
        column = column.child(
            div()
                .flex_none()
                .h(dp(26.0))
                .px(dp(12.0))
                .flex()
                .items_center()
                .text_size(dp(11.5))
                .text_color(pal.warn)
                .child(aulos_core::fl!("tagger-metadata-readonly")),
        );
    }
    let count = app.session.tagger.rows().len();
    if pinned {
        let scroll = app.views.tagger.rows_scroll.clone();
        column = column.child(
            uniform_list(
                "tagger-rows",
                count,
                cx.processor(move |app, range: std::ops::Range<usize>, window, cx| {
                    range
                        .map(|ix| field_row(app, window, ix, selection_editable, disk_w, new_w, cx))
                        .collect()
                }),
            )
            .track_scroll(&scroll)
            .flex_1()
            .min_h_0(),
        );
    } else {
        let mut rows = div().flex().flex_col().py(dp(4.0));
        for ix in 0..count {
            rows = rows.child(field_row(
                app,
                window,
                ix,
                selection_editable,
                disk_w,
                new_w,
                cx,
            ));
        }
        column = column.child(rows);
    }
    column
        .child(add_footer(app, window, selection_editable, cx))
        .into_any_element()
}

fn top_bar(app: &AulosApp, selection_editable: bool, selected_dirty: bool) -> Div {
    let pal = app.pal;
    let st = &app.session.tagger;
    let selected = st.selected_count();
    let title = match selected {
        0 => aulos_core::fl!("tagger-ui-no-files-selected"),
        1 => st
            .selected_files()
            .first()
            .map_or_else(String::new, |f| f.file_name()),
        n => aulos_core::fl!("tagger-metadata-selection", count = n),
    };
    let album = st
        .rows()
        .iter()
        .find(|r| r.key == keys::ALBUM)
        .map(|r| r.new.display())
        .unwrap_or_default();
    let ink = if selected == 0 { pal.text_3 } else { pal.text };
    div()
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .gap(dp(10.0))
        .h(dp(TOP_BAR_H))
        .px(dp(12.0))
        .border_b_1()
        .border_color(pal.stroke)
        .child(
            div()
                .flex_none()
                .max_w(dp(360.0))
                .truncate()
                .text_size(dp(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink)
                .child(title),
        )
        .when(selected > 0 && !album.is_empty(), |d| {
            d.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(dp(13.0))
                    .text_color(pal.text_3)
                    .child(album),
            )
        })
        .child(div().flex_1())
        .when(selected > 0 && !selection_editable, |d| {
            d.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(dp(6.0))
                    .text_size(dp(12.0))
                    .text_color(pal.text_3)
                    .child(icon(Icon::LockSimple, 12.0, false, pal.text_3))
                    .child(aulos_core::fl!("tagger-ui-readonly-label")),
            )
        })
        .when(selected_dirty, |d| {
            d.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(dp(6.0))
                    .text_size(dp(12.0))
                    .text_color(pal.text_2)
                    .child(div().size(dp(6.0)).rounded_full().bg(pal.warn))
                    .child(aulos_core::fl!("tagger-ui-edited")),
            )
        })
}

fn captions(app: &AulosApp, disk_w: f32, new_w: f32) -> Div {
    let pal = app.pal;
    div()
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .gap(dp(GAP))
        .h(dp(CAPTIONS_H))
        .px(dp(12.0))
        .border_b_1()
        .border_color(pal.stroke.opacity(0.6))
        .child(
            caps(aulos_core::fl!("tagger-ui-col-field"), &pal)
                .w(dp(NAME_W))
                .flex_none(),
        )
        .child(
            caps(aulos_core::fl!("tagger-ui-col-disk"), &pal)
                .w(dp(disk_w))
                .flex_none(),
        )
        .child(
            caps(aulos_core::fl!("tagger-ui-col-new"), &pal)
                .w(dp(new_w))
                .flex_none(),
        )
}

fn field_row(
    app: &mut AulosApp,
    window: &mut Window,
    ix: usize,
    editable: bool,
    disk_w: f32,
    new_w: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let Some(row) = app.session.tagger.rows().get(ix).cloned() else {
        return div().into_any_element();
    };
    let name = labels::field_label(&row.key);
    let disk: Option<(SharedString, bool)> = match &row.original {
        FieldValue::Empty => None,
        FieldValue::Same(values) => Some((first_line(&join_values(values)).into(), false)),
        FieldValue::Mixed => Some((aulos_core::fl!("tagger-different-values").into(), true)),
    };
    let group: SharedString = format!("tagrow-{}", row.key).into();
    let new_cell = new_cell(app, window, &row, editable, new_w, cx);
    div()
        .group(group.clone())
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .gap(dp(GAP))
        .h(dp(FIELD_ROW_H))
        .px(dp(12.0))
        .child(
            div()
                .id(SharedString::from(format!("tag-name-{}", row.key)))
                .w(dp(NAME_W))
                .flex_none()
                .flex()
                .items_center()
                .gap(dp(6.0))
                .tooltip(tip(row.key.clone()))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(dp(13.0))
                        .text_color(pal.text_2)
                        .child(name),
                )
                .when(row.changed, |d| {
                    d.child(div().flex_none().size(dp(6.0)).rounded_full().bg(pal.warn))
                }),
        )
        .child(
            div()
                .w(dp(disk_w))
                .flex_none()
                .truncate()
                .whitespace_nowrap()
                .text_size(dp(12.5))
                .when_some(disk, |d, (text, mixed)| {
                    d.text_color(if mixed { pal.text_3 } else { pal.text_15 })
                        .when(mixed, |d| d.italic())
                        .child(text)
                }),
        )
        .child(new_cell)
        .into_any_element()
}

fn new_cell(
    app: &mut AulosApp,
    window: &mut Window,
    row: &FieldRow,
    editable: bool,
    new_w: f32,
    cx: &mut Context<AulosApp>,
) -> Div {
    let pal = app.pal;
    let cell = div().relative().w(dp(new_w)).flex_none().h(dp(28.0));
    if row.multiline {
        return cell.child(
            div()
                .id(SharedString::from(format!("tag-multi-{}", row.key)))
                .size_full()
                .flex()
                .items_center()
                .px(dp(8.0))
                .rounded(dp(radius::SM))
                .bg(pal.bg)
                .border_1()
                .border_color(pal.stroke)
                .text_size(dp(12.5))
                .text_color(pal.text_2)
                .truncate()
                .tooltip(tip(aulos_core::fl!("tagger-multiline-tooltip")))
                .child(first_line(&row.new.display())),
        );
    }
    let want = app.session.tagger.input_text(row);
    let id = format!("f:{}", row.key);
    let field = input(app, window, &id, want, cx);
    // Tab, Enter or an arrow key asked for this row's field.
    if app.views.tagger.pending_focus.as_deref() == Some(id.as_str()) {
        app.views.tagger.pending_focus = None;
        field.focus(window, cx);
    }
    let entity = cx.entity();
    let on_submit = {
        let entity = entity.clone();
        move |window: &mut Window, cx: &mut gpui::App| {
            entity.update(cx, |app, cx| page_keys::submit_row(app, window, cx));
        }
    };
    let on_cancel = move |window: &mut Window, cx: &mut gpui::App| {
        entity.update(cx, |app, cx| page_keys::cancel_row(app, window, cx));
    };
    let placeholder = if row.new.is_mixed() {
        aulos_core::fl!("tagger-different-values")
    } else {
        String::new()
    };
    let key = row.key.clone();
    let mut cell = cell.child(
        TagInput::new(id, &field)
            .placeholder(placeholder)
            .changed(row.changed)
            .right_pad(if editable { ACTIONS_W } else { 0.0 })
            .on_submit(on_submit)
            .on_cancel(on_cancel),
    );
    if editable {
        let group: SharedString = format!("tagrow-{}", row.key).into();
        let revert_key = key.clone();
        // The delete button shows on hover, which a touch screen does not have.
        let always_shown = app.compact() || crate::widgets::gesture::touch_ui();
        cell = cell.child(
            div()
                .absolute()
                .top(dp(4.0))
                .right(dp(4.0))
                .flex()
                .gap(dp(2.0))
                .when(row.changed, |d| {
                    d.child(
                        IconButton::ghost(
                            SharedString::from(format!("tag-revert-{key}")),
                            Icon::ArrowCounterClockwise,
                            cx,
                        )
                        .size(20.0, 14.0)
                        .tip(aulos_core::fl!("tagger-revert-field"))
                        .on_click(act(cx, TaggerMessage::RevertField(revert_key))),
                    )
                })
                .child(
                    div()
                        .when(!always_shown, |d| {
                            d.opacity(0.0).group_hover_style(group, |s| s.opacity(1.0))
                        })
                        .child(
                            IconButton::ghost(
                                SharedString::from(format!("tag-delete-{key}")),
                                Icon::Trash,
                                cx,
                            )
                            .size(20.0, 14.0)
                            .tip(aulos_core::fl!("tagger-delete-field"))
                            .on_click(act(cx, TaggerMessage::DeleteField(key.clone()))),
                        ),
                ),
        );
    }
    cell
}

fn add_footer(
    app: &mut AulosApp,
    window: &mut Window,
    editable: bool,
    cx: &mut Context<AulosApp>,
) -> Div {
    let pal = app.pal;
    let open = app.views.tagger.add_open;
    let toggle = div()
        .id("tag-add-toggle")
        .control(&pal, Role::Button)
        .aria_label(aulos_core::fl!("tagger-ui-add-field-toggle"))
        .aria_expanded(open)
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .h(dp(ADD_ROW_H - 2.0))
        .mx(dp(6.0))
        .px(dp(6.0))
        .rounded(dp(radius::SM))
        .text_size(dp(12.5))
        .text_color(pal.text_2)
        .cursor_pointer()
        .hover_style(move |s| s.bg(pal.hover))
        .on_click(cx.listener(move |app, _, _, cx| {
            app.views.tagger.add_open = !app.views.tagger.add_open;
            cx.notify();
        }))
        .child(icon(
            if open { Icon::Minus } else { Icon::Plus },
            13.0,
            false,
            pal.text_2,
        ))
        .child(aulos_core::fl!("tagger-ui-add-field-toggle"));
    let mut footer = div().flex().flex_col().flex_none().child(toggle);
    if !open {
        return footer;
    }
    let st = &app.session.tagger;
    let draft = st.add_field();
    let known = draft.known;
    let known_value = known.and_then(|i| KNOWN_KEYS.get(i)).map_or_else(
        || aulos_core::fl!("tagger-add-field-known"),
        |k| labels::field_label(k),
    );
    let error = st.add_field_error().map(labels::add_field_error_text);
    let (custom_want, value_want) = (draft.custom.clone(), draft.value.clone());
    let custom = input(app, window, "add-custom", custom_want, cx);
    let value = input(app, window, "add-value", value_want, cx);
    let entity = cx.entity();
    let submit = {
        let entity = entity.clone();
        move |_: &mut Window, cx: &mut gpui::App| {
            entity.update(cx, |app, cx| send(app, TaggerMessage::AddFieldCommit, cx));
        }
    };
    let mut known_dd = FieldDropdown::new(
        "tag-add-known",
        known_value,
        known,
        || KNOWN_KEYS.iter().map(|k| labels::field_label(k)).collect(),
        entity,
        |app, i, _, cx| send(app, TaggerMessage::AddFieldKnown(i), cx),
    )
    .placeholder(known.is_none())
    .enabled(editable);
    known_dd = known_dd.menu_width(220.0);
    let mut custom_input = TagInput::new("add-custom", &custom)
        .placeholder(aulos_core::fl!("tagger-add-field-custom"));
    let mut value_input =
        TagInput::new("add-value", &value).placeholder(aulos_core::fl!("tagger-add-field-value"));
    custom_input = custom_input.on_submit(submit.clone());
    value_input = value_input.on_submit(submit);
    footer = footer.child(
        div()
            .flex()
            .flex_col()
            .gap(dp(6.0))
            .px(dp(12.0))
            .pt(dp(4.0))
            .pb(dp(8.0))
            .child(
                div()
                    .flex()
                    .gap(dp(6.0))
                    .child(div().w(dp(190.0)).flex_none().child(known_dd))
                    .child(div().flex_1().min_w_0().child(custom_input)),
            )
            .child(
                div()
                    .flex()
                    .gap(dp(6.0))
                    .child(div().flex_1().min_w_0().child(value_input))
                    .child(
                        Pill::new(
                            "tag-add-commit",
                            aulos_core::fl!("tagger-add-field"),
                            PillKind::Secondary,
                        )
                        .height(28.0)
                        .min_width(64.0)
                        .enabled(editable)
                        .on_click(act(cx, TaggerMessage::AddFieldCommit)),
                    ),
            )
            .when_some(error, |d, text| {
                d.child(super::ui::tone_hint(
                    text,
                    aulos_core::tagger::labels::Tone::Danger,
                    &pal,
                ))
            })
            .child(hint(aulos_core::fl!("tagger-multi-hint"), &pal)),
    );
    footer
}
