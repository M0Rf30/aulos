//! The phone layout of the now-playing view.

use super::*;

// -- the phone layout ----------------------------------------------------------------------------

pub(super) const PHONE_HEADER_H: f32 = 56.0;
/// The docked "Up next" strip at the bottom edge.
pub(super) const PEEK_H: f32 = 88.0;
pub(super) const PHONE_PAD: f32 = 24.0;
/// Finger-sized hit area of the buttons.
pub(super) const HIT: f32 = 48.0;

/// The top bar of the phone layout: collapse, "Playing from <album>", and the track's menu.
pub(super) fn phone_header(
    app: &AulosApp,
    track: Option<&Track>,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let collapse = IconButton::new("expanded-collapse", Icon::CaretDown, hex(SUB), white(0.12))
        .size(HIT, 26.0)
        .tip(aulos_core::fl!("expanded-collapse-tip"))
        .on_click(cx.listener(|app, _, _, cx| app.set_expanded(false, cx)));
    let mut root = div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(dp(PHONE_HEADER_H))
        .child(
            div()
                .absolute()
                .top(dp((PHONE_HEADER_H - HIT) / 2.0))
                .left(dp(8.0))
                .child(collapse),
        );
    let Some(track) = track else {
        return root.into_any_element();
    };
    let heading = if track.album.is_empty() {
        aulos_core::fl!("expanded-heading-now-playing")
    } else {
        aulos_core::fl!("expanded-heading-album")
    };
    let reduce = app.session.config.config.reduce_motion;
    let mut center = div()
        .absolute()
        .top(dp(8.0))
        .left(dp(8.0 + HIT + 4.0))
        .right(dp(8.0 + HIT + 4.0))
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .h(dp(14.0))
                .max_w_full()
                .truncate()
                .text_size(dp(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hex(CAPTION))
                .child(heading.to_uppercase()),
        );
    if !track.album.is_empty() {
        let album = album_link(app, track, cx);
        center = center.child(
            div().mt(dp(4.0)).w_full().flex().justify_center().child(
                div().max_w_full().child(
                    Marquee::of(("expanded-album", 0usize), vec![album])
                        .size(14.0, 20.0)
                        .weight(FontWeight::SEMIBOLD)
                        .color(gpui::rgb(0xffffff))
                        .bg(rgba(6, 18, 24, 0.7))
                        .reduce_motion(reduce)
                        .centered(),
                ),
            ),
        );
    }
    let menu_track = track.clone();
    // Between 640 and 760 dp menus are popups, not bottom sheets: they need their button.
    let more_probe = AnchorProbe::new();
    let probe = more_probe.clone();
    let more = IconButton::new("expanded-more", Icon::DotsThree, hex(SUB), white(0.12))
        .size(HIT, 26.0)
        .tip(aulos_core::fl!("expanded-more"))
        .on_click(cx.listener(move |app, _, window, cx| {
            let mut menu =
                menus::track_menu(app, &menu_track, Some(app.session.stop_after_armed()));
            if crate::viz::supported() {
                menu = menu.separator().action(
                    Icon::Waveform,
                    aulos_core::fl!("viz-toggle"),
                    |app, _, cx| {
                        app.set_expanded(false, cx);
                        app.set_visualizer(true, cx);
                    },
                );
            }
            app.open_menu(menu, MenuAnchor::Below(probe.bounds()), window, cx);
        }));
    root = root.child(center).child(
        div()
            .absolute()
            .top(dp((PHONE_HEADER_H - HIT) / 2.0))
            .right(dp(8.0))
            .child(more_probe.element())
            .child(more),
    );
    root.into_any_element()
}

/// The phone's now-playing page: cover (or lyrics), title, seek, transport and a row of secondary
/// actions in the lower half, and the "Up next" strip docked at the bottom edge.
pub(super) fn phone_view(
    app: &mut AulosApp,
    window: &mut Window,
    root: gpui::Stateful<gpui::Div>,
    track: &Track,
    width: f32,
    height: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let accent = app.accent;
    let body_w = width - 2.0 * PHONE_PAD;
    let fav = app
        .session
        .library
        .favorite_state(Some(track), &track.key())
        .unwrap_or(track.is_favorite);
    let reduce = app.session.config.config.reduce_motion;
    let lyrics_open = app.views.expanded.lyrics_open;

    // Title (one or two lines), artist line and the heart.
    let text_w = body_w - HIT - 4.0;
    let two_rows = text_width(window, &track.title, 24.0, FontWeight::SEMIBOLD, false) > text_w;
    let title_h = if two_rows { 58.0 } else { 30.0 };
    let info_h = title_h + 26.0;
    let sub = subtitle(app, track, cx);
    let heart_track = track.clone();
    let heart = IconButton::new(
        "expanded-heart",
        Icon::Heart,
        if fav { accent.fill } else { hex(SUB) },
        white(0.12),
    )
    .size(HIT, 26.0)
    .tip(if fav {
        aulos_core::fl!("favorite-remove")
    } else {
        aulos_core::fl!("favorite-add")
    })
    .when(fav, IconButton::filled)
    .on_click(cx.listener(move |app, _, _, cx| app.toggle_favorite(&heart_track, cx)));
    let info = div()
        .flex_none()
        .flex()
        .flex_row()
        .items_start()
        .w_full()
        .h(dp(info_h))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(dp(title_h))
                        .line_height(dp(29.0))
                        .text_size(dp(24.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::rgb(0xffffff))
                        .line_clamp(2)
                        .child(track.title.clone()),
                )
                .child(
                    div().mt(dp(2.0)).child(
                        Marquee::of(("expanded-sub", 0usize), sub)
                            .size(15.0, 22.0)
                            .color(hex(SUB))
                            .bg(rgba(6, 14, 18, 0.9))
                            .reduce_motion(reduce),
                    ),
                ),
        )
        .child(
            div()
                .flex_none()
                .mt(dp(if two_rows { 4.0 } else { 0.0 }))
                .child(heart),
        );

    // Seek bar and times.
    let seek = app.views.expanded.seek.clone();
    let prog = seek.as_ref().map(|s| progress(app, cx, s));
    let (elapsed, remaining) = prog.map(|p| (p.elapsed, p.remaining)).unwrap_or_default();
    let seek_block = div()
        .flex_none()
        .flex()
        .flex_col()
        .w_full()
        .child(div().h(dp(28.0)).flex().items_center().children(seek))
        .child(
            div()
                .h(dp(16.0))
                .flex()
                .flex_row()
                .justify_between()
                .font_family(font_mono())
                .text_size(dp(12.0))
                .text_color(hex(SUB))
                .child(elapsed)
                .child(remaining),
        );

    let style = TransportStyle {
        side: HIT,
        side_icon: 22.0,
        skip: 56.0,
        skip_icon: 28.0,
        disc: 72.0,
        disc_icon: 32.0,
        gap: None,
        halo: false,
    };
    let transport = transport_row(app, "expanded-transport", &style, cx);
    let secondary = secondary_row(app, track, cx);

    // What is left of the page is the cover's.
    const SECONDARY_H: f32 = HIT;
    let fixed = info_h + 12.0 + 44.0 + 8.0 + 72.0 + 8.0 + SECONDARY_H + 16.0;
    let slot_h = (height - PHONE_HEADER_H - PEEK_H - fixed).max(96.0);
    let cover_size = body_w.min(slot_h - 8.0).max(96.0);
    let slot = div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w_full()
        .h(dp(slot_h));
    let slot = if lyrics_open {
        // The lyrics scroll on their own: they keep the touch from the page's pull.
        slot.child(
            div()
                .id("expanded-lyrics-slot")
                .size_full()
                .occlude()
                .rounded(dp(12.0))
                .bg(gpui::black().opacity(0.22))
                .child(lyrics_view(app, window, track, cx)),
        )
    } else {
        slot.child(cover_view(app, window, track, cover_size, cx))
    };

    let body = div()
        .absolute()
        .top(dp(PHONE_HEADER_H))
        .left(dp(PHONE_PAD))
        .w(dp(body_w))
        .bottom(dp(PEEK_H))
        .flex()
        .flex_col()
        .child(slot)
        .child(div().h(dp(12.0)).flex_none())
        .child(info)
        .child(seek_block)
        .child(div().h(dp(8.0)).flex_none())
        .child(transport)
        .child(div().h(dp(8.0)).flex_none())
        .child(secondary);
    root.child(body)
        .child(up_next_peek(app, cx))
        .into_any_element()
}

/// Volume, lyrics, rating and queue: one 48 dp row. While the volume is open the row is the
/// volume control instead.
pub(super) fn secondary_row(
    app: &AulosApp,
    track: &Track,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let accent = app.accent;
    let volume = app.current_volume();
    let muted = volume <= 0.001;
    let speaker = if muted {
        Icon::SpeakerX
    } else if volume < 0.4 {
        Icon::SpeakerLow
    } else {
        Icon::SpeakerHigh
    };
    let speaker_color = if muted { app.pal.danger } else { hex(SUB) };
    let volume_open = app.views.expanded.volume_open;
    let button = |id: &'static str, glyph: Icon, color: Rgba| {
        IconButton::new(id, glyph, color, white(0.12))
            .size(HIT, 26.0)
            .filled()
    };
    let row = div()
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .h(dp(HIT));
    if volume_open {
        return row
            .gap(dp(8.0))
            .child(
                button("expanded-mute", speaker, speaker_color)
                    .tip(if muted {
                        aulos_core::fl!("expanded-unmute")
                    } else {
                        aulos_core::fl!("expanded-mute")
                    })
                    .on_click(cx.listener(|app, _, _, cx| app.toggle_mute(cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .children(app.views.expanded.volume.clone()),
            )
            .child(
                button("expanded-volume-close", Icon::Check, hex(SUB))
                    .tip(aulos_core::fl!("tagger-lookup-close"))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.views.expanded.volume_open = false;
                        cx.notify();
                    })),
            )
            .into_any_element();
    }
    let lyrics_open = app.views.expanded.lyrics_open;
    let rating = track.rating.unwrap_or(0);
    let rate_track = track.clone();
    let rate_probe = AnchorProbe::new();
    let probe = rate_probe.clone();
    row.justify_between()
        .child(
            button("expanded-volume-open", speaker, speaker_color)
                .tip(aulos_core::fl!("volume"))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.views.expanded.volume_open = true;
                    cx.notify();
                })),
        )
        .child(
            button(
                "expanded-lyrics",
                Icon::MicrophoneStage,
                if lyrics_open { accent.fill } else { hex(SUB) },
            )
            .tip(aulos_core::fl!("lyrics"))
            .when(lyrics_open, IconButton::filled)
            .on_click(cx.listener(|app, _, _, cx| {
                let state = &mut app.views.expanded;
                state.lyrics_open = !state.lyrics_open;
                cx.notify();
            })),
        )
        .child(
            div()
                .relative()
                .flex_none()
                .child(rate_probe.element())
                .child(
                    button(
                        "expanded-rate",
                        Icon::Star,
                        if rating > 0 { accent.fill } else { hex(SUB) },
                    )
                    .tip(aulos_core::fl!("rate-track"))
                    .when(rating > 0, IconButton::filled)
                    .on_click(cx.listener(move |app, _, window, cx| {
                        let mut menu = Menu::new();
                        menu.entries
                            .push(crate::overlay::MenuEntry::Heading(aulos_core::fl!(
                                "rate-track"
                            )));
                        for stars in (0..=5u8).rev() {
                            let label = format!(
                                "{}{}",
                                "\u{2605}".repeat(usize::from(stars)),
                                "\u{2606}".repeat(usize::from(5 - stars))
                            );
                            let track = rate_track.clone();
                            menu = menu.item(
                                MenuItem::new(None, label)
                                    .checked(stars == rating)
                                    .on_select(move |app, _, cx| app.rate(&track, stars, cx)),
                            );
                        }
                        app.open_menu(menu, MenuAnchor::Below(probe.bounds()), window, cx);
                    })),
                ),
        )
        .child(
            button("expanded-queue", Icon::Queue, hex(SUB))
                .tip(aulos_core::fl!("nowbar-queue"))
                .on_click(cx.listener(|app, _, _, cx| app.toggle_sheet(Sheet::Queue, cx))),
        )
        .into_any_element()
}

/// The docked "Up next" strip: the next title and the queue position; a tap or a pull upwards
/// opens the queue sheet.
pub(super) fn up_next_peek(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let (next, position, total) = match app.session.playback.player.as_ref() {
        Some(p) => {
            let queue = p.queue();
            let index = p.queue_index();
            (queue.get(index + 1).cloned(), index + 1, queue.len())
        }
        None => (None, 0, 0),
    };
    let this = cx.entity();
    let swipe = gesture::pan_zone(
        "peek-swipe",
        Some(Axis::Vertical),
        |total| total.y < 0.0,
        move |update, _, cx| {
            if let PanPhase::Ended(release) = update.phase
                && (release.swipe() == Some(Swipe::Up) || release.total.y <= -48.0)
            {
                log::debug!(target: "aulos::touch", "up-next peek pulled open");
                this.update(cx, |app, cx| app.open_sheet(Sheet::Queue, cx));
            }
        },
    );
    div()
        .id("expanded-peek")
        .absolute()
        .bottom_0()
        .left_0()
        .w_full()
        .h(dp(PEEK_H))
        .rounded_tl(dp(16.0))
        .rounded_tr(dp(16.0))
        .bg(gpui::black().opacity(0.34))
        .on_click(cx.listener(|app, _, _, cx| app.open_sheet(Sheet::Queue, cx)))
        .child(
            div()
                .absolute()
                .top(dp(8.0))
                .left_0()
                .w_full()
                .flex()
                .justify_center()
                .child(div().w(dp(36.0)).h(dp(4.0)).rounded(dp(2.0)).bg(white(0.4))),
        )
        .child(
            div()
                .absolute()
                .top(dp(22.0))
                .left(dp(PHONE_PAD))
                .right(dp(PHONE_PAD))
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .h(dp(14.0))
                                .text_size(dp(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hex(CAPTION))
                                .child(aulos_core::fl!("expanded-up-next").to_uppercase()),
                        )
                        .child(
                            div()
                                .mt(dp(2.0))
                                .h(dp(22.0))
                                .truncate()
                                .text_size(dp(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::rgb(0xffffff))
                                .child(match &next {
                                    Some(t) => t.title.clone(),
                                    None => aulos_core::fl!("expanded-nothing-queued"),
                                }),
                        )
                        .child(
                            div()
                                .h(dp(16.0))
                                .truncate()
                                .text_size(dp(12.0))
                                .text_color(hex(CAPTION))
                                .children(next.as_ref().map(|t| t.artist.clone())),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .font_family(font_mono())
                        .text_size(dp(12.0))
                        .text_color(hex(CAPTION))
                        .child(format!("{position}/{total}")),
                ),
        )
        .child(swipe)
        .into_any_element()
}
