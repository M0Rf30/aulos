//! The discover tab.

use super::*;

// -- discover ---------------------------------------------------------------------------------

pub(super) fn discover(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    let this = cx.entity();
    let search = div().px(dp(pad)).child(
        div().w_full().max_w(dp(420.0)).child(
            TextField::new(&fields(app).search)
                .placeholder(aulos_core::fl!("podcasts-search-hint"))
                .leading(Icon::MagnifyingGlass)
                .on_submit(move |_, cx| {
                    this.update(cx, submit_search);
                }),
        ),
    );

    let pod = &app.session.podcasts;
    let results: AnyElement = if pod.search_loading {
        skeleton_rows(app, 6, 48.0, RESULT_ROW, cx)
    } else if let Some(err) = &pod.search_error {
        EmptyState::new(
            Icon::WarningCircle,
            aulos_core::fl!("podcasts-search-failed"),
            err.clone(),
        )
        .error()
        .action(
            Pill::new(
                "pod-search-retry",
                aulos_core::fl!("podcast-retry"),
                PillKind::Primary,
            )
            .on_click(cx.listener(|app, _, _, cx| submit_search(app, cx))),
        )
        .into_any_element()
    } else if pod.search_results.is_empty() {
        if app.views.podcasts.searched {
            EmptyState::new(
                Icon::MagnifyingGlass,
                aulos_core::fl!("podcast-no-results"),
                aulos_core::fl!("podcasts-no-shows-body"),
            )
            .into_any_element()
        } else {
            EmptyState::new(
                Icon::MicrophoneStage,
                aulos_core::fl!("podcasts-discover-title"),
                aulos_core::fl!("podcasts-discover-body"),
            )
            .into_any_element()
        }
    } else {
        let count = pod.search_results.len();
        uniform_list(
            "pod-results",
            count,
            cx.processor(move |app, range: Range<usize>, _window, cx| {
                range
                    .filter_map(|i| result_row(app, i, pad, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&app.views.podcasts.results_scroll)
        .size_full()
        .into_any_element()
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(search)
        .child(div().flex_1().min_h_0().mt(dp(14.0)).child(results))
        .into_any_element()
}

pub(super) fn result_row(
    app: &AulosApp,
    i: usize,
    pad: f32,
    cx: &mut Context<AulosApp>,
) -> Option<AnyElement> {
    let pal = app.pal;
    let pod = &app.session.podcasts;
    let r = pod.search_results.get(i)?;
    let subscribed = pod.podcasts.iter().any(|s| s.feed_url == r.feed_url);
    let art = cover(app.covers.icon(&r.image), 48.0, 8.0, &r.title, pal);
    let button = if subscribed {
        Pill::new(
            ("pod-result-sub", i),
            aulos_core::fl!("podcast-subscribed-badge"),
            PillKind::Secondary,
        )
        .icon(Icon::Check)
        .height(30.0)
    } else {
        let url = r.feed_url.clone();
        Pill::new(
            ("pod-result-sub", i),
            aulos_core::fl!("subscribe"),
            PillKind::Primary,
        )
        .icon(Icon::Plus)
        .height(30.0)
        .on_click(cx.listener(move |app, _, _, cx| subscribe(app, url.clone(), cx)))
    };
    let row = div()
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(14.0))
        .px(dp(8.0))
        .rounded(dp(10.0))
        .hover_style(move |s| s.bg(pal.hover))
        .child(art)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(dp(3.0))
                .child(ellipsis(r.title.clone(), 13.5, pal.text).font_weight(FontWeight::SEMIBOLD))
                .child(ellipsis(r.author.clone(), 12.0, pal.text_2)),
        )
        .child(button);
    Some(
        div()
            .w_full()
            .h(dp(RESULT_ROW))
            .flex_none()
            .px(dp(pad))
            .py(dp(2.0))
            .child(row)
            .into_any_element(),
    )
}
