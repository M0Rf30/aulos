//! The subscriptions list.

use super::*;

// -- subscriptions ----------------------------------------------------------------------------

pub(super) fn subscriptions(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    let count = app.session.podcasts.podcasts.len();
    if count == 0 {
        if recent(app.views.podcasts.entered) {
            return skeleton_rows(app, 5, 56.0, SHOW_ROW, cx);
        }
        return EmptyState::new(
            Icon::MicrophoneStage,
            aulos_core::fl!("podcasts-none-title"),
            aulos_core::fl!("podcasts-none-body"),
        )
        .action(
            Pill::new(
                "pod-open-discover",
                aulos_core::fl!("podcasts-open-discover"),
                PillKind::Primary,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.views.podcasts.tab = TAB_DISCOVER;
                cx.notify();
            })),
        )
        .action(
            Pill::new(
                "pod-empty-add",
                aulos_core::fl!("podcast-add-by-url"),
                PillKind::Secondary,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.views.podcasts.add_open = true;
                cx.notify();
            })),
        )
        .into_any_element();
    }
    uniform_list(
        "pod-shows",
        count,
        cx.processor(move |app, range: Range<usize>, _window, cx| {
            range
                .filter_map(|i| show_row(app, i, pad, cx))
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.views.podcasts.shows_scroll)
    .size_full()
    .into_any_element()
}

pub(super) fn meta_line(show: &Podcast) -> String {
    let mut meta = show.author.clone();
    if let Some(cadence) = show.cadence {
        if !meta.is_empty() {
            meta.push_str(" \u{b7} ");
        }
        meta.push_str(&cadence_label(cadence));
    }
    meta
}

pub(super) fn show_row(
    app: &AulosApp,
    i: usize,
    pad: f32,
    cx: &mut Context<AulosApp>,
) -> Option<AnyElement> {
    let pal = app.pal;
    let pod = &app.session.podcasts;
    let show = pod.podcasts.get(i)?;
    let id = show.id;
    let mut meta = meta_line(show);
    if show.unplayed_count > 0 {
        if !meta.is_empty() {
            meta.push_str(" \u{b7} ");
        }
        meta.push_str(&aulos_core::fl!(
            "podcast-unplayed-badge",
            count = show.unplayed_count
        ));
    }
    let art = cover(
        app.covers.icon(&show.image_url),
        56.0,
        10.0,
        &show.title,
        pal,
    );
    let trailing = if pod.refreshing.contains(&id) {
        icon(Icon::CircleNotch, 16.0, false, pal.text_3)
    } else {
        icon(Icon::CaretRight, 15.0, false, pal.text_4)
    };
    let row = div()
        .id(("pod-show", i))
        .control(&pal, Role::Button)
        .aria_label(show.title.clone())
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(14.0))
        .px(dp(8.0))
        .rounded(dp(10.0))
        .cursor_pointer()
        .hover_style(move |s| s.bg(pal.hover))
        .child(art)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(dp(4.0))
                .child(
                    ellipsis(show.title.clone(), 14.0, pal.text).font_weight(FontWeight::SEMIBOLD),
                )
                .child(ellipsis(meta, 12.5, pal.text_2)),
        )
        .child(
            div()
                .flex_none()
                .w(dp(32.0))
                .flex()
                .justify_center()
                .child(trailing),
        )
        .on_click(cx.listener(move |app, ev: &ClickEvent, _, cx| {
            if !ev.is_right_click() {
                select(app, id, cx);
            }
        }))
        .on_context_menu(cx.entity(), move |_app, _cx| {
            Menu::new()
                .action(
                    Icon::FolderOpen,
                    aulos_core::fl!("podcasts-menu-open"),
                    move |app, _, cx| select(app, id, cx),
                )
                .action(
                    Icon::ArrowClockwise,
                    aulos_core::fl!("podcast-refresh"),
                    move |app, _, cx| {
                        let effect = app.session.podcasts.refresh(id);
                        app.run(effect, cx);
                    },
                )
                .action(
                    Icon::Trash,
                    aulos_core::fl!("podcasts-menu-unsubscribe"),
                    move |app, _, cx| {
                        select(app, id, cx);
                        app.views.podcasts.pending_unsub = Some(id);
                        cx.notify();
                    },
                )
        });
    Some(
        div()
            .w_full()
            .h(dp(SHOW_ROW))
            .flex_none()
            .px(dp(pad))
            .py(dp(2.0))
            .child(row)
            .into_any_element(),
    )
}
