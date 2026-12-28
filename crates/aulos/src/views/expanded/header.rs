//! The header bar and the cover view.

use super::super::zoom::zoomable;
use super::*;

pub(super) fn header_button(id: &'static str, glyph: Icon, color: Rgba) -> IconButton {
    IconButton::new(id, glyph, color, white(0.12))
        .size(32.0, 20.0)
        .filled()
}

pub(super) fn header(
    app: &mut AulosApp,
    track: Option<&Track>,
    width: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let narrow = width < 760.0;
    let with_volume = width >= 640.0;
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
    let volume_slider = app.views.expanded.volume.clone();
    let volume_open = app.views.expanded.volume_open;

    let collapse = IconButton::new("expanded-collapse", Icon::CaretDown, hex(SUB), white(0.12))
        .size(32.0, 20.0)
        .disc(white(0.08))
        .tip(aulos_core::fl!("expanded-collapse-tip"))
        .on_click(cx.listener(|app, _, _, cx| app.set_expanded(false, cx)));

    let mut right = div()
        .absolute()
        .top(dp(12.0))
        .right(dp(20.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0));
    // The popover closes on a press outside it, which must not include the button that
    // toggles it: its click would open it again.
    let speaker_probe = AnchorProbe::new();
    if with_volume {
        right = right
            .child(
                header_button("expanded-mute", speaker, speaker_color)
                    .size(30.0, 18.0)
                    .tip(if muted {
                        aulos_core::fl!("expanded-unmute")
                    } else {
                        aulos_core::fl!("expanded-mute")
                    })
                    .on_click(cx.listener(|app, _, _, cx| app.toggle_mute(cx))),
            )
            .child(div().w(dp(VOLUME_W)).children(volume_slider.clone()));
    } else {
        let button = header_button("expanded-volume-open", speaker, speaker_color)
            .tip(aulos_core::fl!("volume"))
            .on_click(cx.listener(|app, _, _, cx| {
                let state = &mut app.views.expanded;
                state.volume_open = !state.volume_open;
                cx.notify();
            }));
        right = right.child(
            div()
                .relative()
                .flex_none()
                .child(speaker_probe.element())
                .child(button),
        );
    }
    if narrow {
        right = right.child(
            header_button("expanded-queue", Icon::Queue, hex(SUB))
                .tip(aulos_core::fl!("nowbar-queue"))
                .on_click(cx.listener(|app, _, _, cx| app.toggle_sheet(Sheet::Queue, cx))),
        );
    }
    if crate::viz::supported() {
        right = right.child(
            header_button("expanded-viz", Icon::Waveform, hex(SUB))
                .tip(aulos_core::fl!("viz-toggle"))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.set_expanded(false, cx);
                    app.set_visualizer(true, cx);
                })),
        );
    }
    if AulosApp::mini_supported() {
        right = right.child(
            header_button("expanded-mini", Icon::PictureInPicture, hex(SUB))
                .tip(aulos_core::fl!("mini-player"))
                .on_click(cx.listener(|app, _, window, cx| app.set_mini(true, window, cx))),
        );
    }

    let buttons = usize::from(crate::viz::supported())
        + usize::from(AulosApp::mini_supported())
        + usize::from(narrow);
    let side = 20.0
        + buttons as f32 * 40.0
        + if with_volume {
            8.0 + VOLUME_W + 30.0
        } else {
            40.0
        }
        + 12.0;
    let heading = if track.is_some_and(|t| !t.album.is_empty()) {
        aulos_core::fl!("expanded-heading-album").to_uppercase()
    } else {
        aulos_core::fl!("expanded-heading-now-playing").to_uppercase()
    };
    let mut center = div()
        .absolute()
        .top(dp(11.0))
        .left(dp(side))
        .right(dp(side))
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
                .child(heading),
        );
    if let Some(track) = track.filter(|t| !t.album.is_empty()) {
        let reduce = app.session.config.config.reduce_motion;
        let album = album_link(app, track, cx);
        center = center.child(
            div().mt(dp(4.0)).w_full().flex().justify_center().child(
                div().max_w_full().child(
                    Marquee::of(("expanded-album", 0usize), vec![album])
                        .size(13.0, 18.0)
                        .weight(FontWeight::SEMIBOLD)
                        .color(gpui::rgb(0xffffff))
                        .bg(rgba(6, 18, 24, 0.7))
                        .reduce_motion(reduce)
                        .centered(),
                ),
            ),
        );
    }

    let mut root = div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(dp(HEADER_H))
        .child(center)
        .child(
            div()
                .absolute()
                .top(dp(12.0))
                .left(dp(20.0))
                .child(collapse),
        )
        .child(right);
    if !with_volume && volume_open {
        let this = cx.entity();
        root = root.child(
            div()
                .id("expanded-volume-popover")
                .absolute()
                .top(dp(48.0))
                .right(dp(20.0))
                .w(dp(176.0))
                .h(dp(40.0))
                .px(dp(12.0))
                .rounded(dp(10.0))
                .bg(rgba(6, 14, 18, 0.96))
                .border_1()
                .border_color(white(0.12))
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(8.0))
                .occlude()
                .on_mouse_down_out(move |event, _, cx| {
                    if speaker_probe.bounds().contains(&event.position) {
                        return;
                    }
                    this.update(cx, |app, cx| {
                        app.views.expanded.volume_open = false;
                        cx.notify();
                    });
                })
                .child(
                    header_button("expanded-mute-popover", speaker, speaker_color)
                        .size(26.0, 18.0)
                        .tip(if muted {
                            aulos_core::fl!("expanded-unmute")
                        } else {
                            aulos_core::fl!("expanded-mute")
                        })
                        .on_click(cx.listener(|app, _, _, cx| app.toggle_mute(cx))),
                )
                .child(div().flex_1().children(volume_slider)),
        );
    }
    root.into_any_element()
}

/// How long a click on the cover waits for the second one of a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(300);

/// The big cover: crossfading from the previous one and following a sideways swipe (a skip). A
/// click enlarges it, a double click favourites the track.
pub(super) fn cover_view(
    app: &mut AulosApp,
    window: &mut Window,
    track: &Track,
    cover_size: f32,
    cx: &mut Context<AulosApp>,
) -> gpui::Stateful<gpui::Div> {
    let pal = app.pal;
    // Cover, crossfading from the previous one.
    let key = track.cover_key();
    let large = app.cover_large.clone();
    let thumb = app.covers.thumb(&key, &app.session.library.covers, cx);
    let image = match (large, thumb) {
        (Some(large), _) => Some(gpui::ImageSource::from(large)),
        (None, Some(thumb)) => Some(gpui::ImageSource::from(thumb)),
        (None, None) => None,
    };
    let has_image = image.is_some();
    let t = app.views.expanded.fade(motion::CROSSFADE);
    if t < 1.0 {
        window.request_animation_frame();
    }
    let mut art = cover(image, cover_size, 10.0, &key, pal);
    if let (Some(prev), true) = (app.views.expanded.prev_cover.clone(), t < 1.0) {
        art = art.child(fill_image(prev, 1.0 - t));
    }
    let cover_x = app.views.expanded.cover_x.value();
    let swipe = {
        let this = cx.entity();
        let reach = cover_size * 0.5;
        gesture::pan_zone(
            "cover-swipe",
            Some(Axis::Horizontal),
            |_| true,
            move |update, _, cx| {
                this.update(cx, |app, cx| app.swipe_cover(update, reach, cx));
            },
        )
    };
    div()
        .id("expanded-cover")
        .relative()
        .left(dp(cover_x))
        .flex_none()
        .rounded(dp(10.0))
        .shadow(vec![if app.compact() {
            // A big blurred shadow is a heavy fill on a phone GPU; a tight one reads the same.
            BoxShadow {
                color: gpui::hsla(0.0, 0.0, 0.0, 0.35).into(),
                offset: point(px(0.0), px(8.0)),
                blur_radius: px(16.0),
                spread_radius: px(0.0),
                inset: false,
            }
        } else {
            BoxShadow {
                color: gpui::hsla(0.0, 0.0, 0.0, 0.55).into(),
                offset: point(px(0.0), px(30.0)),
                blur_radius: px(60.0),
                spread_radius: px(0.0),
                inset: false,
            }
        }])
        .when(has_image, |d| zoomable(d, &pal))
        .on_click(
            cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                app.views.expanded.cover_click = None;
                if event.click_count() == 2 {
                    if let Some(track) = app.session.playback.current_track.clone() {
                        app.toggle_favorite(&track, cx);
                    }
                } else if has_image && event.click_count() == 1 {
                    let task = cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(DOUBLE_CLICK).await;
                        this.update_in(cx, zoom_current).ok();
                    });
                    app.views.expanded.cover_click = Some(task);
                }
            }),
        )
        .child(art)
        .child(swipe)
}

/// Enlarges the cover of the playing track.
fn zoom_current(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) {
    if !app.views.expanded.open {
        return;
    }
    if let Some(track) = app.session.playback.current_track.clone() {
        app.zoom_cover(&track.cover_key(), &track, track.album.clone(), window, cx);
    }
}
