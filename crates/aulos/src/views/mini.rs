//! The mini player (port of `crates/aulos/src/views/mini.rs`): the window shrinks to a small
//! card with the cover, title, seek bar and transport over the blurred backdrop. Drag it by any
//! empty spot. `AulosApp::set_mini` switches it on and off; `chrome::render` draws it instead of
//! the window layout while it is on.
//!
//! "Keep on top" goes through `crate::topmost` (gpui has no setter); the pin is hidden where the
//! platform has no such request (Wayland).

use std::time::Duration;

use gpui::{
    AnyElement, ColorExt, Context, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Size, Styled, Window, WindowDecorations, div, size,
};

use super::expanded::{TransportStyle, backdrop, new_seek, progress, rgba, transport_row};
use crate::app::AulosApp;
use crate::theme::{Quality, dp, font_mono, radius};
use crate::widgets::{Icon, IconButton, Marquee, Slider, cover, quality_badge, tag_badge};

/// The mini window's size in dp.
const WIDTH: f32 = 360.0;
const HEIGHT: f32 = 176.0;

const SUB: u32 = 0xC9D2D6;

/// UI-only state of the mini player.
#[derive(Default)]
pub struct State {
    pub on: bool,
    /// Always on top.
    pinned: bool,
    /// The window size to go back to.
    saved: Option<Size<Pixels>>,
    seek: Option<gpui::Entity<Slider>>,
    _sub: Option<gpui::Subscription>,
}

impl AulosApp {
    /// Whether this platform has a mini player: a small, fixed-size desktop window, so the
    /// browser (one canvas filling the page) does without.
    pub const fn mini_supported() -> bool {
        cfg!(not(target_arch = "wasm32"))
    }

    /// Switches the mini player on or off.
    pub fn set_mini(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.views.mini.on == on || (on && !Self::mini_supported()) {
            return;
        }
        // A full-screen window ignores the resize, and its size is not the one to go back to:
        // leave full screen first.
        if on && window.is_fullscreen() {
            window.toggle_fullscreen();
            return;
        }
        let rem = window.rem_size();
        if on {
            self.views.mini.saved = Some(window.bounds().size);
            self.views.mini.on = true;
            self.set_visualizer(false, cx);
            self.close_sheet(cx);
            self.close_menu(cx);
            window.request_decorations(WindowDecorations::Client);
            window.resize(size(dp(WIDTH).to_pixels(rem), dp(HEIGHT).to_pixels(rem)));
        } else {
            self.views.mini.on = false;
            if std::mem::take(&mut self.views.mini.pinned) {
                crate::topmost::set(window, false);
            }
            window.request_decorations(WindowDecorations::Server);
            if let Some(saved) = self.views.mini.saved.take() {
                window.resize(saved);
            }
        }
        cx.notify();
    }
}

pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let sub = gpui::rgb(SUB);
    if app.views.mini.seek.is_none() {
        let (slider, subscription) = new_seek("mini-seek", 4.0, app, cx);
        app.views.mini.seek = Some(slider);
        app.views.mini._sub = Some(subscription);
    }
    let seek = app.views.mini.seek.clone().expect("created above");
    let fill = app.accent.fill;
    let (duration, live) = app
        .session
        .playback
        .current_track
        .as_ref()
        .map_or((Duration::ZERO, false), |t| {
            (t.duration, t.is_live_stream())
        });
    let fraction = if duration.is_zero() {
        0.0
    } else {
        (app.shown_position().as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
    };
    seek.update(cx, |s, cx| {
        s.set_colors(fill, gpui::rgb(0xffffff).opacity(0.16), cx);
        s.set_value(fraction, cx);
        s.set_enabled(!duration.is_zero() && !live, cx);
    });
    let prog = progress(app, cx, &seek);

    let back = backdrop(app, rgba(8, 16, 20, 0.74), rgba(8, 16, 20, 0.74), window);
    let track = app.session.playback.current_track.clone();
    let reduce = app.session.config.config.reduce_motion;

    let (art, info) = match &track {
        Some(track) => {
            let key = track.cover_key();
            let image = app.covers.thumb(&key, &app.session.library.covers, cx);
            let mut badges = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(6.0))
                .h(dp(16.0));
            if let Some(quality) = Quality::of(track) {
                badges = badges.child(quality_badge(quality, pal));
            }
            if let Some(depth) = track.depth_rate_label() {
                badges = badges.child(tag_badge(
                    depth,
                    sub,
                    gpui::rgb(0xffffff).opacity(0.09),
                    gpui::rgb(0xffffff).opacity(0.0),
                ));
            }
            (
                cover(image, 72.0, radius::LG, &key, pal),
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(dp(2.0))
                    .child(
                        Marquee::new(("mini-title", 0usize), track.title.clone())
                            .size(15.0, 20.0)
                            .weight(FontWeight::SEMIBOLD)
                            .color(gpui::rgb(0xffffff))
                            .bg(rgba(8, 16, 20, 0.8))
                            .reduce_motion(reduce),
                    )
                    .child(
                        div()
                            .truncate()
                            .h(dp(18.0))
                            .text_size(dp(13.0))
                            .text_color(sub)
                            .child(track.artist.clone()),
                    )
                    .child(badges),
            )
        }
        None => (
            cover(None::<gpui::ImageSource>, 72.0, radius::LG, "", pal),
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(sub)
                .child(aulos_core::fl!("mini-nothing-playing")),
        ),
    };

    let expand = IconButton::new(
        "mini-expand",
        Icon::ArrowsOutSimple,
        sub,
        gpui::rgb(0xffffff).opacity(0.12),
    )
    .size(28.0, 16.0)
    .tip(aulos_core::fl!("mini-expand"))
    .on_click(cx.listener(|app, _, window, cx| app.set_mini(false, window, cx)));

    let mut buttons = div().self_start().flex().flex_col().gap(dp(2.0));
    if crate::topmost::supported(window) {
        let pinned = app.views.mini.pinned;
        let mut pin = IconButton::new(
            "mini-pin",
            Icon::PushPin,
            if pinned { app.accent.fill } else { sub },
            gpui::rgb(0xffffff).opacity(0.12),
        )
        .size(28.0, 16.0)
        .tip(if pinned {
            aulos_core::fl!("mini-unpin")
        } else {
            aulos_core::fl!("mini-keep-on-top")
        })
        .on_click(cx.listener(|app, _, window, cx| {
            let pinned = !app.views.mini.pinned;
            app.views.mini.pinned = pinned;
            crate::topmost::set(window, pinned);
            cx.notify();
        }));
        if pinned {
            pin = pin.filled();
        }
        buttons = buttons.child(pin);
    }
    let top = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(12.0))
        .child(art)
        .child(info)
        .child(buttons.child(expand));

    let mono = |text: String, right: bool| {
        let d = div()
            .w(dp(40.0))
            .flex_none()
            .font_family(font_mono())
            .text_size(dp(11.0))
            .text_color(sub)
            .child(text);
        if right { d.text_right() } else { d }
    };
    let seek_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .h(dp(16.0))
        .child(mono(prog.elapsed, false))
        .child(
            div()
                .flex_1()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(seek),
        )
        .child(mono(prog.remaining, true));

    let style = TransportStyle {
        side: 32.0,
        side_icon: 18.0,
        skip: 36.0,
        skip_icon: 22.0,
        disc: 44.0,
        disc_icon: 22.0,
        gap: Some(14.0),
        halo: false,
    };
    let transport = transport_row(app, "mini-transport", &style, cx);

    div()
        .id("mini")
        .relative()
        .size_full()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
        .child(back)
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .p(dp(14.0))
                .flex()
                .flex_col()
                .justify_between()
                .child(top)
                .child(seek_row)
                .child(transport),
        )
        .into_any_element()
}
