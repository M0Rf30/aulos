//! A show's page: hero and episodes.

use super::*;

// -- show detail ------------------------------------------------------------------------------

pub(super) fn show_detail(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let Some(show) = selected_show(&app.session.podcasts) else {
        return div().into_any_element();
    };
    let show_id = show.id;
    {
        let st = &mut app.views.podcasts;
        if st.desc.0 != show_id || st.desc.1 != show.description {
            let plain = plain_text(&show.description);
            st.desc = (show_id, show.description.clone(), plain);
        }
    }
    refresh_cache(app, cx);

    let pal = app.pal;
    let pad = app.page_pad();
    let compact = app.compact();
    let st = &app.views.podcasts;
    let pod = &app.session.podcasts;

    let labels = [
        aulos_core::fl!("podcast-filter-all"),
        aulos_core::fl!("podcasts-filter-unplayed-count", count = st.cache_unplayed),
        aulos_core::fl!(
            "podcasts-filter-downloaded-count",
            count = st.cache_downloaded
        ),
    ];
    let chips = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(dp(6.0))
        .children(labels.into_iter().enumerate().map(|(i, label)| {
            Chip::new(("pod-filter", i), label, st.filter == i).on_click(cx.listener(
                move |app, _, _, cx| {
                    app.views.podcasts.filter = i;
                    cx.notify();
                },
            ))
        }));
    let filter_field = div()
        .flex_none()
        .w(if compact {
            gpui::Length::from(gpui::relative(1.0))
        } else {
            gpui::Length::from(dp(220.0))
        })
        .child(
            TextField::new(&fields(app).episodes)
                .placeholder(aulos_core::fl!("podcasts-filter-episodes")),
        );
    let mut filter_row = div()
        .flex()
        .gap(dp(6.0))
        .px(dp(pad))
        .mt(dp(18.0))
        .child(chips);
    filter_row = if compact {
        filter_row.flex_col()
    } else {
        filter_row.flex_row().items_center().child(div().flex_1())
    }
    .child(filter_field);

    let episodes: AnyElement = if pod.episodes.is_empty() {
        if recent(st.selected_at) || pod.refreshing.contains(&show_id) {
            skeleton_rows(app, 5, 36.0, EP_ROW, cx)
        } else {
            EmptyState::new(
                Icon::MicrophoneStage,
                aulos_core::fl!("podcasts-no-episodes-title"),
                aulos_core::fl!("podcasts-no-episodes-body"),
            )
            .action(
                Pill::new(
                    "pod-no-episodes-refresh",
                    aulos_core::fl!("podcast-refresh"),
                    PillKind::Primary,
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    let effect = app.session.podcasts.refresh(show_id);
                    app.run(effect, cx);
                })),
            )
            .into_any_element()
        }
    } else if st.cache_idx.is_empty() {
        div()
            .pt(dp(24.0))
            .flex()
            .justify_center()
            .text_size(dp(13.5))
            .text_color(pal.text_2)
            .child(aulos_core::fl!("podcasts-no-episodes-match"))
            .into_any_element()
    } else {
        let idx = Rc::clone(&st.cache_idx);
        let wide = app.width - sidebar::width(app) - 2.0 * pad > 560.0;
        uniform_list(
            "pod-episodes",
            idx.len(),
            cx.processor(move |app, range: Range<usize>, _window, cx| {
                let now = now_secs();
                range
                    .filter_map(|n| episode_row(app, *idx.get(n)?, n, pad, wide, now, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&st.episodes_scroll)
        .size_full()
        .into_any_element()
    };

    div()
        .size_full()
        .flex()
        .flex_col()
        .child(hero(app, cx))
        .child(filter_row)
        .child(div().flex_1().min_h_0().mt(dp(10.0)).child(episodes))
        .into_any_element()
}

/// Rebuilds the filtered episode list when the episodes or filters changed.
pub(super) fn refresh_cache(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let text = fields(app).episodes.text(cx);
    let pod = &app.session.podcasts;
    let st = &mut app.views.podcasts;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    pod.selected.hash(&mut h);
    st.filter.hash(&mut h);
    text.hash(&mut h);
    pod.episodes_generation.hash(&mut h);
    let key = h.finish();
    if key == st.cache_key {
        return;
    }
    st.cache_key = key;
    let filter = match st.filter {
        1 => EpisodeFilter::Unplayed,
        2 => EpisodeFilter::Downloaded,
        _ => EpisodeFilter::All,
    };
    st.cache_idx = Rc::new(
        pod.episodes
            .iter()
            .enumerate()
            .filter(|(_, e)| e.matches(filter, &text))
            .map(|(i, _)| i)
            .collect(),
    );
    st.cache_unplayed = pod.episodes.iter().filter(|e| !e.played).count();
    st.cache_downloaded = pod
        .episodes
        .iter()
        .filter(|e| !e.downloaded_path.is_empty())
        .count();
}

pub(super) fn hero(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let pad = app.page_pad();
    let st = &app.views.podcasts;
    let pod = &app.session.podcasts;
    let Some(show) = selected_show(pod) else {
        return div().into_any_element();
    };
    let id = show.id;
    let art = cover(
        app.covers.icon(&show.image_url),
        132.0,
        10.0,
        &show.title,
        pal,
    );

    let mut meta = meta_line(show);
    if !meta.is_empty() {
        meta.push_str(" \u{b7} ");
    }
    meta.push_str(&aulos_core::fl!(
        "podcast-episode-count",
        count = pod.episodes.len()
    ));
    if pod.refreshing.contains(&id) {
        meta.push_str(" \u{b7} ");
        meta.push_str(&aulos_core::fl!("podcast-refreshing"));
    }

    let mut actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .mt(dp(2.0));
    if let Some((ep, resume)) = primary_episode(&pod.episodes) {
        let label = if resume {
            aulos_core::fl!("podcasts-continue")
        } else {
            aulos_core::fl!("podcasts-latest")
        };
        let ep_id = ep.id;
        actions = actions.child(
            Pill::new("pod-primary", label, PillKind::Primary)
                .icon(Icon::Play)
                .height(30.0)
                .on_click(cx.listener(move |app, _, _, cx| play_episode(app, ep_id, cx))),
        );
    }
    if st.pending_unsub == Some(id) {
        actions = actions
            .child(
                div()
                    .id("pod-unsub-tip")
                    .tooltip(crate::widgets::tip(aulos_core::fl!(
                        "podcasts-unsubscribe-hover"
                    )))
                    .child(
                        Pill::new(
                            "pod-unsubscribe",
                            aulos_core::fl!("podcast-unsubscribe"),
                            PillKind::Danger,
                        )
                        .icon(Icon::Trash)
                        .height(30.0)
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let st = &mut app.views.podcasts;
                            st.pending_unsub = None;
                            // Land on the list, not on another show, after unsubscribing.
                            st.browsing_list = true;
                            if let Some(effect) = app.session.podcasts.unsubscribe(id) {
                                app.run(effect, cx);
                            }
                            cx.notify();
                        })),
                    ),
            )
            .child(
                Pill::new(
                    "pod-unsub-cancel",
                    aulos_core::fl!("podcast-cancel"),
                    PillKind::Ghost,
                )
                .height(30.0)
                .on_click(cx.listener(|app, _, _, cx| {
                    app.views.podcasts.pending_unsub = None;
                    cx.notify();
                })),
            );
    } else {
        actions = actions.child(
            Pill::new(
                "pod-subscribed",
                aulos_core::fl!("podcast-subscribed-badge"),
                PillKind::Secondary,
            )
            .icon(Icon::Check)
            .height(30.0)
            .on_click(cx.listener(move |app, _, _, cx| {
                app.views.podcasts.pending_unsub = Some(id);
                cx.notify();
            })),
        );
    }
    actions = actions.child(
        IconButton::ghost("pod-refresh-this", Icon::ArrowClockwise, cx)
            .size(30.0, 16.0)
            .tip(aulos_core::fl!("podcasts-refresh-this-feed"))
            .on_click(cx.listener(move |app, _, _, cx| {
                let effect = app.session.podcasts.refresh(id);
                app.run(effect, cx);
            })),
    );

    let mut info = div()
        .flex_1()
        .min_w_0()
        .max_w(dp(620.0))
        .flex()
        .flex_col()
        .gap(dp(6.0))
        .child(caps_label(
            aulos_core::fl!("podcasts-show-caps"),
            pal.text_3,
        ))
        .child(
            div()
                .text_size(dp(24.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(show.title.clone()),
        )
        .child(div().text_size(dp(13.0)).text_color(pal.text_2).child(meta));
    if !st.desc.2.is_empty() {
        let mut description = div()
            .id("pod-description")
            .control(&pal, Role::Button)
            .aria_label(st.desc.2.clone())
            .aria_expanded(st.desc_open)
            .text_size(dp(13.0))
            .line_height(dp(19.0))
            .text_color(pal.text_15)
            .cursor_pointer()
            .child(st.desc.2.clone())
            .on_click(cx.listener(|app, _, _, cx| {
                let st = &mut app.views.podcasts;
                st.desc_open = !st.desc_open;
                cx.notify();
            }));
        if !st.desc_open {
            description = description.line_clamp(3);
        }
        info = info.child(description);
    }
    info = info.child(actions);

    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(dp(22.0))
        .px(dp(pad))
        .child(art)
        .child(info)
        .into_any_element()
}

pub(super) fn episode_row(
    app: &AulosApp,
    i: usize,
    n: usize,
    pad: f32,
    wide: bool,
    now: i64,
    cx: &mut Context<AulosApp>,
) -> Option<AnyElement> {
    let (pal, accent) = (app.pal, app.accent);
    let pod = &app.session.podcasts;
    let e: &Episode = pod.episodes.get(i)?;
    let id = e.id;
    let is_podcast = app
        .session
        .playback
        .current_track
        .as_ref()
        .is_some_and(|c| &*c.provider_id == "podcast");
    let current = pod
        .current_episode_id
        .filter(|cur| is_podcast && *cur == id)
        .map(|_| app.session.playback.is_playing());
    let download = pod.downloading.get(&id);
    let downloading = download.is_some();
    let downloaded = !e.downloaded_path.is_empty();
    let started = !e.played && e.position_ms > 0;
    let fresh = !e.played && e.position_ms == 0 && e.pub_date > 0 && now - e.pub_date < 14 * 86_400;

    // The play disc.
    let play_btn = match current {
        Some(is_playing) => IconButton::new(
            ("pod-ep-play", n),
            if is_playing { Icon::Pause } else { Icon::Play },
            accent.on_fill,
            pal.hover,
        )
        .disc(accent.fill)
        .filled(),
        None if e.played => IconButton::new(
            ("pod-ep-play", n),
            Icon::ArrowCounterClockwise,
            pal.text_3,
            pal.hover,
        )
        .round(),
        None => IconButton::new(("pod-ep-play", n), Icon::Play, pal.text, pal.hover)
            .disc(pal.surface_3)
            .filled(),
    }
    .size(36.0, 14.0)
    .tip(if current.is_some() {
        aulos_core::fl!("podcasts-play-pause")
    } else {
        aulos_core::fl!("play")
    })
    .on_click(cx.listener(move |app, _, _, cx| play_episode(app, id, cx)));

    // The title line.
    let title_color = if current.is_some() {
        accent.text
    } else if e.played {
        pal.text_2
    } else {
        pal.text
    };
    let mut title = div().flex().flex_row().items_center().gap(dp(8.0));
    if fresh {
        title = title.child(tag_badge(
            aulos_core::fl!("podcasts-new-badge"),
            accent.on_fill,
            pal.reed,
            gpui::rgba(0),
        ));
    }
    title =
        title.child(ellipsis(e.title.clone(), 13.0, title_color).font_weight(FontWeight::SEMIBOLD));
    let mut meta = e.formatted_pub_date();
    if e.duration_secs > 0 {
        if !meta.is_empty() {
            meta.push_str(" \u{b7} ");
        }
        meta.push_str(&fmt_dur(e.duration_secs));
    }
    let state_label = || {
        if let Some(dl) = download {
            let text = match dl.fraction() {
                _ if dl.is_cancelling() => aulos_core::fl!("podcasts-ep-cancelling"),
                Some(f) => aulos_core::fl!(
                    "podcasts-ep-downloading-pct",
                    pct = ((f * 100.0).floor() as u32)
                ),
                None => aulos_core::fl!("podcasts-ep-downloading"),
            };
            (text, pal.reed)
        } else if e.played {
            (aulos_core::fl!("podcasts-ep-played"), pal.text_3)
        } else if started {
            let left = (e.duration_secs - e.position_ms / 1000).max(0);
            (
                if e.duration_secs > 0 {
                    aulos_core::fl!("podcast-time-left", time = fmt_dur(left))
                } else {
                    aulos_core::fl!("podcasts-ep-in-progress")
                },
                accent.text,
            )
        } else if e.duration_secs > 0 {
            (
                aulos_core::fl!("podcasts-ep-unplayed-dur", time = fmt_dur(e.duration_secs)),
                pal.text_2,
            )
        } else {
            (aulos_core::fl!("podcasts-ep-unplayed"), pal.text_2)
        }
    };
    // Without room for the status column, a download or a half-heard episode says so here.
    if !wide && (downloading || started) {
        if !meta.is_empty() {
            meta.push_str(" \u{b7} ");
        }
        meta.push_str(&state_label().0);
    }
    let text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(dp(3.0))
        .child(title)
        .child(ellipsis(meta, 12.0, pal.text_2));

    // The status column with its progress rail.
    let status = wide.then(|| {
        let (label, color) = state_label();
        let mut col = div()
            .flex_none()
            .w(dp(160.0))
            .flex()
            .flex_col()
            .gap(dp(6.0))
            .child(
                div()
                    .truncate()
                    .font_family(font_mono())
                    .text_size(dp(11.5))
                    .text_color(color)
                    .child(label),
            );
        if downloading || started || e.played {
            let (frac, fill) = if let Some(dl) = download {
                (dl.fraction().unwrap_or(0.0), pal.reed)
            } else if e.played {
                (e.progress_fraction(), pal.text_5)
            } else {
                (e.progress_fraction(), accent.fill)
            };
            col = col.child(progress_bar(frac, 3.0, fill, pal.track));
        } else {
            col = col.child(div().h(dp(3.0)));
        }
        col
    });

    // The download column.
    let (dl_icon, dl_color, dl_filled, dl_tip) = if downloading {
        (
            Icon::XCircle,
            pal.reed,
            false,
            aulos_core::fl!("podcasts-cancel-download"),
        )
    } else if downloaded {
        (
            Icon::CheckCircle,
            pal.text_2,
            true,
            aulos_core::fl!("podcasts-downloaded-remove"),
        )
    } else {
        (
            Icon::DownloadSimple,
            pal.text_3,
            false,
            aulos_core::fl!("podcasts-download-offline"),
        )
    };
    let dl_btn = IconButton::new(("pod-ep-dl", n), dl_icon, dl_color, pal.text.opacity(0.06))
        .size(36.0, 17.0)
        .round()
        .tip(dl_tip)
        .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
            if downloading {
                app.session.podcasts.cancel_download(id);
                cx.notify();
            } else if downloaded {
                // Looks like a badge: ask before deleting the file.
                let menu = Menu::new().action(
                    Icon::Trash,
                    aulos_core::fl!("podcasts-remove-download"),
                    move |app, _, cx| delete_download(app, id, cx),
                );
                app.open_menu(menu, MenuAnchor::At(event.position()), window, cx);
            } else {
                start_download(app, id, cx);
            }
        }));
    let dl_btn = if dl_filled { dl_btn.filled() } else { dl_btn };

    let played = e.played;
    let row = div()
        .id(("pod-ep", n))
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(14.0))
        .px(dp(8.0))
        .rounded(dp(8.0))
        .cursor_pointer()
        .hover_style(move |s| s.bg(pal.hover))
        .child(play_btn)
        .child(text)
        .children(status)
        .child(dl_btn)
        .on_click(cx.listener(move |app, ev: &ClickEvent, _, cx| {
            if !ev.is_right_click() {
                play_episode(app, id, cx);
            }
        }))
        .on_context_menu(cx.entity(), move |_app, _cx| {
            let mut menu = Menu::new()
                .action(
                    Icon::Play,
                    if current.is_some() {
                        aulos_core::fl!("podcasts-play-pause")
                    } else {
                        aulos_core::fl!("play")
                    },
                    move |app, _, cx| play_episode(app, id, cx),
                )
                .action(
                    if played {
                        Icon::ArrowCounterClockwise
                    } else {
                        Icon::Check
                    },
                    if played {
                        aulos_core::fl!("podcasts-mark-unplayed")
                    } else {
                        aulos_core::fl!("podcasts-mark-played")
                    },
                    move |app, _, cx| {
                        let effect = app.session.podcasts.toggle_played(id);
                        app.run(effect, cx);
                    },
                );
            menu = if downloading {
                menu.action(
                    Icon::XCircle,
                    aulos_core::fl!("podcasts-cancel-download"),
                    move |app, _, cx| {
                        app.session.podcasts.cancel_download(id);
                        cx.notify();
                    },
                )
            } else if downloaded {
                menu.action(
                    Icon::Trash,
                    aulos_core::fl!("podcasts-remove-download"),
                    move |app, _, cx| delete_download(app, id, cx),
                )
            } else {
                menu.action(
                    Icon::DownloadSimple,
                    aulos_core::fl!("podcasts-download"),
                    move |app, _, cx| start_download(app, id, cx),
                )
            };
            menu
        });

    Some(
        div()
            .w_full()
            .h(dp(EP_ROW))
            .flex_none()
            .px(dp(pad))
            .border_t_1()
            .border_color(pal.stroke.opacity(0.6))
            .py(dp(1.0))
            .child(row)
            .into_any_element(),
    )
}
