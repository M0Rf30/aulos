//! The wide layout's left and right columns, and the lyrics.

use super::*;

pub(super) fn left_column(
    app: &mut AulosApp,
    window: &mut Window,
    track: &Track,
    col_w: f32,
    col_h: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let accent = app.accent;
    let w = col_w.min(380.0).max(col_w.min(280.0));
    let reserved = 102.0;
    let two_rows =
        text_width(window, &track.title, 26.0, FontWeight::SEMIBOLD, false) > w - reserved;
    let extra = if two_rows { 30.0 } else { 0.0 };
    let cover_size = w.min(col_h - INFO_H - 22.0 - extra).max(64.0);
    let total = cover_size + 22.0 + INFO_H + extra;
    let top = ((col_h - total) / 2.0).max(0.0);

    let art = cover_view(app, window, track, cover_size, cx);

    // Title block.
    let fav = app
        .session
        .library
        .favorite_state(Some(track), &track.key())
        .unwrap_or(track.is_favorite);
    let current = track.rating.unwrap_or(0);
    let more_probe = AnchorProbe::new();
    let more = {
        let probe = more_probe.clone();
        let track = track.clone();
        div().relative().flex_none().child(probe.element()).child(
            IconButton::new("expanded-more", Icon::DotsThree, hex(SUB), white(0.12))
                .size(30.0, 22.0)
                .tip(aulos_core::fl!("expanded-more"))
                .on_click(cx.listener(move |app, _, window, cx| {
                    let menu = menus::track_menu(app, &track, Some(app.session.stop_after_armed()));
                    app.open_menu(menu, MenuAnchor::Below(probe.bounds()), window, cx);
                })),
        )
    };
    let rate_track = track.clone();
    let stars = RatingStars::new("expanded-rating", current, cx)
        .size(30.0)
        .colors(gpui::rgb(0xffffff), hex(SUB), gpui::rgb(0xffffff))
        .backdrop(rgba(6, 14, 18, 0.9))
        .on_rate({
            let this = cx.entity();
            move |stars, _, cx| {
                let track = rate_track.clone();
                this.update(cx, |app, cx| app.rate(&track, stars, cx));
            }
        });
    let heart_track = track.clone();
    let heart = IconButton::new(
        "expanded-heart",
        Icon::Heart,
        if fav { accent.fill } else { hex(SUB) },
        white(0.12),
    )
    .size(30.0, 22.0)
    .tip(if fav {
        aulos_core::fl!("favorite-remove")
    } else {
        aulos_core::fl!("favorite-add")
    })
    .when(fav, IconButton::filled)
    .on_click(cx.listener(move |app, _, _, cx| app.toggle_favorite(&heart_track, cx)));

    let mut chips = div()
        .absolute()
        .top(dp(67.0 + extra))
        .left_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(6.0));
    if let Some(quality) = Quality::of(track) {
        chips = chips.child(quality_badge(quality, pal));
    }
    let fmt = track.format_chip();
    if !fmt.is_empty() {
        chips = chips.child(tag_badge(fmt, hex(SOFT), white(0.09), white(0.0)));
    }
    if let Some(gain) = track.rg_track_gain.or(track.rg_album_gain) {
        chips = chips.child(tag_badge(
            aulos_core::fl!(
                "expanded-replaygain-chip",
                gain = format!("{gain:+.1}").replace('-', "\u{2212}")
            ),
            hex(SOFT),
            white(0.09),
            white(0.0),
        ));
    }

    let seek = app.views.expanded.seek.clone();
    let prog = seek.as_ref().map(|s| progress(app, cx, s));
    let (elapsed, remaining) = prog.map(|p| (p.elapsed, p.remaining)).unwrap_or_default();
    let reduce = app.session.config.config.reduce_motion;
    let sub = subtitle(app, track, cx);
    let style = TransportStyle {
        side: 40.0,
        side_icon: 20.0,
        skip: 44.0,
        skip_icon: 26.0,
        disc: 64.0,
        disc_icon: 28.0,
        gap: None,
        halo: true,
    };
    let transport = transport_row(app, "expanded-transport", &style, cx);

    let info = div()
        .relative()
        .flex_none()
        .w(dp(w))
        .h(dp(INFO_H + extra))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(dp(w - reserved))
                .line_height(dp(30.0))
                .text_size(dp(26.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui::rgb(0xffffff))
                .line_clamp(2)
                .child(track.title.clone()),
        )
        .child(
            div()
                .absolute()
                .top(dp(33.0 + extra))
                .left_0()
                .w(dp(w - reserved))
                .child(
                    Marquee::of(("expanded-sub", 0usize), sub)
                        .size(14.0, 20.0)
                        .color(hex(SUB))
                        .bg(rgba(6, 14, 18, 0.9))
                        .reduce_motion(reduce),
                ),
        )
        .child(
            div()
                .absolute()
                .top(dp(43.0 + extra - 15.0))
                .right_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(4.0))
                .child(stars)
                .child(more)
                .child(heart),
        )
        .child(chips)
        .child(
            div()
                .absolute()
                .top(dp(93.0 + extra))
                .left_0()
                .w_full()
                .h(dp(18.0))
                .flex()
                .items_center()
                .children(seek),
        )
        .child(
            div()
                .absolute()
                .top(dp(111.0 + extra))
                .left_0()
                .w_full()
                .h(dp(14.0))
                .flex()
                .flex_row()
                .justify_between()
                .font_family(font_mono())
                .text_size(dp(11.5))
                .text_color(hex(SUB))
                .child(elapsed)
                .child(remaining),
        )
        .child(
            div()
                .absolute()
                .top(dp(139.0 + extra))
                .left_0()
                .w_full()
                .child(transport),
        );

    div()
        .relative()
        .flex_none()
        .mt(dp(-8.0))
        .w(dp(col_w))
        .h(dp(col_h))
        .child(
            div()
                .absolute()
                .top(dp(top))
                .left(dp((col_w - w) / 2.0))
                .w(dp(w))
                .flex()
                .flex_col()
                .child(art)
                .child(div().h(dp(22.0)))
                .child(info),
        )
        .into_any_element()
}

// -- right column --------------------------------------------------------------------------------

pub(super) fn right_column(
    app: &mut AulosApp,
    window: &mut Window,
    track: &Track,
    col_w: f32,
    col_h: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let labels = [
        aulos_core::fl!("lyrics"),
        aulos_core::fl!("expanded-up-next"),
    ];
    let show_lyrics = app.views.expanded.show_lyrics;
    let mut tabs = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(4.0))
        .p(dp(3.0))
        .h(dp(36.0))
        .rounded(dp(8.0))
        .bg(gpui::black().opacity(0.28));
    let mut tab_w = 6.0 + 4.0;
    for (i, label) in labels.into_iter().enumerate() {
        let selected = show_lyrics == (i == 0);
        let w = text_width(window, &label, 13.0, FontWeight::SEMIBOLD, false) + 28.0;
        tab_w += w;
        tabs = tabs.child(
            div()
                .id(("expanded-tab", i))
                .control(&app.pal, gpui::Role::Tab)
                .aria_label(label.clone())
                .aria_selected(selected)
                .flex()
                .items_center()
                .justify_center()
                .w(dp(w))
                .h(dp(30.0))
                .rounded(dp(6.0))
                .cursor_pointer()
                .text_size(dp(13.0))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if selected {
                    gpui::rgb(0xffffff)
                } else {
                    hex(SUB)
                })
                .when(selected, |d| d.bg(white(0.14)))
                .when(!selected, |d| d.hover_style(|s| s.bg(white(0.06))))
                .child(label)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.views.expanded.show_lyrics = i == 0;
                    cx.notify();
                })),
        );
    }
    let tabs = div().w(dp(tab_w)).flex_none().child(tabs);

    // The queue snapshot for the "up next" card and tab.
    let (upcoming, index, upcoming_total) = match app.session.playback.player.as_ref() {
        Some(p) => {
            let queue = p.queue();
            let index = p.queue_index();
            let rest = queue.get(index + 1..).unwrap_or(&[]);
            (
                rest.iter().take(3).cloned().collect::<Vec<_>>(),
                index,
                (
                    rest.len(),
                    rest.iter().map(|t| t.duration).sum::<Duration>(),
                ),
            )
        }
        None => (Vec::new(), 0, (0, Duration::ZERO)),
    };
    let count = upcoming_total.0;
    let shown = if show_lyrics { upcoming.len() } else { 0 };
    let card_h = if shown > 0 {
        12.0 + 20.0 + shown as f32 * 42.0 + 12.0
    } else {
        0.0
    };

    let content = if show_lyrics {
        lyrics_view(app, window, track, cx)
    } else if count == 0 {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(dp(15.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hex(SUB))
            .child(aulos_core::fl!("expanded-nothing-queued"))
            .into_any_element()
    } else {
        let state = &mut app.views.expanded;
        let sig = (count, index);
        if state.up_sig != sig || state.up_list.item_count() != count {
            state.up_sig = sig;
            state.up_list.splice(0..state.up_list.item_count(), count);
        }
        list(
            state.up_list.clone(),
            cx.processor(move |app, ix: usize, _window, cx| {
                let abs = index + 1 + ix;
                let track = app
                    .session
                    .playback
                    .player
                    .as_ref()
                    .and_then(|p| p.queue().get(abs).cloned());
                match track {
                    Some(track) => queue_row(app, &track, abs, 44.0, cx),
                    None => div().into_any_element(),
                }
            }),
        )
        .size_full()
        .into_any_element()
    };

    let mut root = div()
        .relative()
        .flex_none()
        .w(dp(col_w))
        .h(dp(col_h))
        .child(tabs)
        .child(
            div()
                .absolute()
                .top(dp(36.0 + 16.0))
                .left_0()
                .right_0()
                .bottom(dp(if shown > 0 { card_h + 16.0 } else { 0.0 }))
                .overflow_hidden()
                .child(content),
        );
    if shown > 0 {
        let mut card = div()
            .absolute()
            .bottom_0()
            .left_0()
            .w_full()
            .h(dp(card_h))
            .rounded(dp(12.0))
            .bg(gpui::black().opacity(0.30))
            .child(
                div()
                    .absolute()
                    .top(dp(12.0))
                    .left(dp(16.0))
                    .right(dp(16.0))
                    .h(dp(14.0))
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .text_color(hex(CAPTION))
                    .child(
                        div()
                            .text_size(dp(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(aulos_core::fl!("expanded-up-next").to_uppercase()),
                    )
                    .child(div().text_size(dp(12.0)).child(aulos_core::fl!(
                        "expanded-more-queued",
                        count = count,
                        duration = format_duration_coarse(upcoming_total.1.as_secs())
                    ))),
            );
        for (i, next) in upcoming.iter().enumerate() {
            card = card.child(
                div()
                    .absolute()
                    .top(dp(32.0 + i as f32 * 42.0))
                    .left(dp(12.0))
                    .right(dp(12.0))
                    .child(queue_row(app, next, index + 1 + i, 42.0, cx)),
            );
        }
        root = root.child(card);
    }
    root.into_any_element()
}

/// One queue row: cover, title / artist, duration. Click jumps to it.
pub(super) fn queue_row(
    app: &mut AulosApp,
    track: &Track,
    abs: usize,
    height: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let key = track.cover_key();
    let image = app.covers.thumb(&key, &app.session.library.covers, cx);
    div()
        .id(("expanded-queue-row", abs))
        .control(&pal, gpui::Role::Button)
        .aria_label(format!("{}, {}", track.title, track.artist))
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(10.0))
        .w_full()
        .h(dp(height))
        .px(dp(4.0))
        .rounded(dp(6.0))
        .cursor_pointer()
        .hover_style(|s| s.bg(white(0.06)))
        .on_click(cx.listener(move |app, _, _, cx| {
            let update = app.session.queue_jump(abs);
            app.run(update, cx);
        }))
        .child(cover(image, 32.0, 4.0, &key, pal))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .h(dp(18.0))
                        .text_size(dp(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::rgb(0xffffff))
                        .child(track.title.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .h(dp(16.0))
                        .text_size(dp(12.0))
                        .text_color(hex(CAPTION))
                        .child(track.artist.clone()),
                ),
        )
        .child(
            div()
                .flex_none()
                .font_family(font_mono())
                .text_size(dp(11.5))
                .text_color(hex(CAPTION))
                .child(track.duration_string()),
        )
        .into_any_element()
}

/// The fade of a line at vertical position `t` (0 top .. 1 bottom) of the pane: the design's
/// 0 → 14% … 78% → 100% mask.
pub(super) fn edge_fade(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.14 {
        t / 0.14
    } else if t > 0.78 {
        (1.0 - t) / 0.22
    } else {
        1.0
    }
}

pub(super) fn lyrics_view(
    app: &mut AulosApp,
    window: &mut Window,
    track: &Track,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    // Lent to the view and handed back, rather than cloned for every frame.
    let lyrics = app.session.playback.lyrics.take();
    let view = lyrics_body(app, window, track, &lyrics, cx);
    app.session.playback.lyrics = lyrics;
    view
}

pub(super) fn lyrics_body(
    app: &mut AulosApp,
    window: &mut Window,
    track: &Track,
    lyrics: &Option<Lyrics>,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pos_ms = app.shown_position().as_millis() as u64;
    let duration_ms = track.duration.as_millis() as u64;
    let loading = app.session.playback.lyrics_loading;
    let searched = app.views.expanded.online_asked;
    let searchable = !track.is_live_stream();
    let handle = app.views.expanded.lyrics_scroll.clone();
    let area = handle.bounds();
    let fade_of = |i: usize| -> f32 {
        match handle.bounds_for_item(i) {
            Some(b) if area.size.height > px(1.0) => {
                let t = f32::from(b.center().y - area.top()) / f32::from(area.size.height);
                edge_fade(t)
            }
            _ => 1.0,
        }
    };
    let scroller = |handle: &ScrollHandle| {
        div()
            .id("expanded-lyrics")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(handle)
            .flex()
            .flex_col()
            .py(dp(20.0))
    };

    match lyrics {
        None => {
            let (title, hint) = if loading {
                (aulos_core::fl!("expanded-lyrics-searching"), String::new())
            } else if searched {
                (
                    aulos_core::fl!("expanded-lyrics-not-found"),
                    aulos_core::fl!("expanded-lyrics-not-found-hint"),
                )
            } else {
                (
                    aulos_core::fl!("expanded-lyrics-none"),
                    aulos_core::fl!("expanded-lyrics-none-hint"),
                )
            };
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(dp(2.0))
                .child(
                    div()
                        .text_size(dp(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex(SUB))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(dp(13.0))
                        .text_color(hex(CAPTION))
                        .child(hint),
                )
                .when(!loading && !searched && searchable, |d| {
                    d.child(
                        div().mt(dp(18.0)).child(
                            Pill::new(
                                "expanded-search-online",
                                aulos_core::fl!("expanded-search-online"),
                                PillKind::Secondary,
                            )
                            .icon(Icon::MagnifyingGlass)
                            .height(32.0)
                            .min_width(132.0)
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.views.expanded.online_asked = true;
                                let effect = app.session.playback.fetch_lyrics_online();
                                app.run(effect, cx);
                            })),
                        ),
                    )
                })
                .into_any_element()
        }
        Some(Lyrics::Synced(lines)) => {
            let cur = lines
                .partition_point(|l| l.timestamp_ms <= pos_ms)
                .checked_sub(1);
            let state = &mut app.views.expanded;
            // Centre the current line when it changes, easing towards it.
            if cur != state.lyric_cur {
                match (cur, area.size.height > px(1.0)) {
                    (Some(i), true) => {
                        if let Some(b) = handle.bounds_for_item(i) {
                            let delta = f32::from(b.center().y - area.center().y);
                            let max = f32::from(handle.max_offset().y);
                            let target = (f32::from(handle.offset().y) - delta).clamp(-max, 0.0);
                            state.scroll_target = Some(target);
                            state.lyric_cur = cur;
                        } else {
                            window.request_animation_frame();
                        }
                    }
                    (None, _) => state.lyric_cur = None,
                    _ => window.request_animation_frame(),
                }
            }
            if let Some(target) = state.scroll_target {
                let now = f32::from(handle.offset().y);
                let reduce = app.session.config.config.reduce_motion;
                let next = if reduce || (target - now).abs() < 0.5 {
                    state.scroll_target = None;
                    target
                } else {
                    window.request_animation_frame();
                    now + (target - now) * 0.25
                };
                handle.set_offset(point(handle.offset().x, px(next)));
            }
            let mut view = scroller(&handle).gap(dp(14.0));
            for (i, line) in lines.iter().enumerate() {
                let is_cur = Some(i) == cur;
                let (size, color) = if is_cur {
                    (26.0, gpui::rgb(0xffffff))
                } else {
                    (22.0, white(0.45))
                };
                let text = if line.text.is_empty() {
                    "\u{266A}".to_owned()
                } else {
                    line.text.clone()
                };
                let ts = line.timestamp_ms;
                let mut row = div()
                    .id(("lyric", i))
                    .flex()
                    .flex_col()
                    .gap(dp(4.0))
                    .px(dp(4.0))
                    .cursor_pointer()
                    .opacity(fade_of(i))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if duration_ms > 0 {
                            let update = app
                                .session
                                .seek_fraction((ts as f32 / duration_ms as f32).clamp(0.0, 1.0));
                            app.run(update, cx);
                        }
                    }))
                    .child(
                        div()
                            .text_size(dp(size))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color)
                            .child(text),
                    );
                for tr in &line.translations {
                    row = row.child(
                        div()
                            .text_size(dp(size * 0.75))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color.opacity(0.8))
                            .child(tr.clone()),
                    );
                }
                view = view.child(row);
            }
            view.into_any_element()
        }
        Some(Lyrics::Unsynced(text)) => {
            let mut view = scroller(&handle).gap(dp(6.0));
            for (i, line) in text.lines().enumerate() {
                if line.trim().is_empty() {
                    view = view.child(div().h(dp(12.0)));
                } else {
                    view = view.child(
                        div()
                            .px(dp(4.0))
                            .opacity(fade_of(i))
                            .text_size(dp(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hex(SOFT))
                            .child(line.to_owned()),
                    );
                }
            }
            view.into_any_element()
        }
    }
}
