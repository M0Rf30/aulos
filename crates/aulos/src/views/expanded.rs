//! The full-window now-playing view (port of `crates/aulos/src/views/expanded.rs`): the blurred
//! cover as backdrop, the big cover with title, chips, seek and transport on the left, lyrics
//! or the queue on the right. It slides up over the window; `chrome::render` decides when.

use std::sync::Arc;
use web_time::{Duration, Instant};

use aulos_core::config::RepeatMode;
use aulos_core::format::{format_duration, format_duration_coarse};
use aulos_core::library::{Lyrics, Track};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext as _, BoxShadow, ColorExt, Context, Entity, FontWeight,
    InteractiveElement, IntoElement, ListAlignment, ListState, ObjectFit, ParentElement,
    RenderImage, Rgba, ScrollHandle, StatefulInteractiveElement, Styled, StyledImage as _,
    Subscription, Window, div, img, linear_color_stop, linear_gradient, list, point, px,
};

use super::chrome::{Tween, window_height};
use super::menus;
use crate::app::AulosApp;
use crate::overlay::{MenuAnchor, Sheet};
use crate::theme::{FONT_MONO, Quality, dp, motion};
use crate::widgets::{
    AnchorProbe, Icon, IconButton, Marquee, Pill, PillKind, RatingStars, Slider, SliderEvent,
    cover, quality_badge, tag_badge, text_width,
};

const HEADER_H: f32 = 64.0;
const INFO_H: f32 = 203.0;
const VOLUME_W: f32 = 96.0;

/// Colours of the egui view.
const SUB: u32 = 0xC9D2D6;
const CAPTION: u32 = 0xB9C4C8;
const SOFT: u32 = 0xD5DCDF;

pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> Rgba {
    Rgba::new(
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        a,
    )
}

fn hex(c: u32) -> Rgba {
    gpui::rgb(c)
}

fn white(alpha: f32) -> Rgba {
    gpui::rgb(0xffffff).opacity(alpha)
}

/// UI-only state of the expanded view.
pub struct State {
    pub open: bool,
    /// The right column shows lyrics (else the queue).
    pub show_lyrics: bool,
    slide: Tween,
    /// The track whose lyrics were looked up.
    lyrics_for: Option<(i64, String)>,
    lyric_cur: Option<usize>,
    online_asked: bool,
    /// The art that was replaced and is fading out, with when the fade began.
    prev_backdrop: Option<Arc<RenderImage>>,
    prev_cover: Option<Arc<RenderImage>>,
    fade_start: Option<Instant>,
    lyrics_scroll: ScrollHandle,
    scroll_target: Option<f32>,
    up_list: ListState,
    up_sig: (usize, usize),
    seek: Option<Entity<Slider>>,
    volume: Option<Entity<Slider>>,
    mini_seek: Option<Entity<Slider>>,
    colors: Option<Rgba>,
    volume_open: bool,
    _subs: Vec<Subscription>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: false,
            show_lyrics: true,
            slide: Tween::new(0.0, true),
            lyrics_for: None,
            lyric_cur: None,
            online_asked: false,
            prev_backdrop: None,
            prev_cover: None,
            fade_start: None,
            lyrics_scroll: ScrollHandle::new(),
            scroll_target: None,
            up_list: ListState::new(0, ListAlignment::Top, px(400.0)),
            up_sig: (0, 0),
            seek: None,
            volume: None,
            mini_seek: None,
            colors: None,
            volume_open: false,
            _subs: Vec::new(),
        }
    }
}

impl State {
    /// How far the view has slid up: `0.0` hidden, `1.0` covering the window.
    pub fn slide(&self) -> f32 {
        self.slide.value()
    }

    pub fn sliding(&self) -> bool {
        self.slide.active()
    }

    /// Keeps the art that was just replaced for the crossfade; frees the images it outlives.
    pub fn keep_old_art(
        &mut self,
        backdrop: Option<Arc<RenderImage>>,
        cover: Option<Arc<RenderImage>>,
        reduce_motion: bool,
        window: &mut Window,
    ) {
        for old in [self.prev_backdrop.take(), self.prev_cover.take()]
            .into_iter()
            .flatten()
        {
            window.drop_image(old).ok();
        }
        if reduce_motion || (backdrop.is_none() && cover.is_none()) {
            for old in [backdrop, cover].into_iter().flatten() {
                window.drop_image(old).ok();
            }
            self.fade_start = None;
        } else {
            self.prev_backdrop = backdrop;
            self.prev_cover = cover;
            self.fade_start = Some(Instant::now());
        }
    }

    fn fade(&self, secs: f32) -> f32 {
        match self.fade_start {
            Some(start) => (start.elapsed().as_secs_f32() / secs).clamp(0.0, 1.0),
            None => 1.0,
        }
    }

    /// Frees the old art once its fade is over.
    pub fn retire_art(&mut self, window: &mut Window) {
        if self.fade_start.is_some() && self.fade(motion::CROSSFADE_SLOW) >= 1.0 {
            for old in [self.prev_backdrop.take(), self.prev_cover.take()]
                .into_iter()
                .flatten()
            {
                window.drop_image(old).ok();
            }
            self.fade_start = None;
        }
    }
}

impl AulosApp {
    /// Opens or closes the expanded now-playing view.
    pub fn set_expanded(&mut self, on: bool, cx: &mut Context<Self>) {
        let secs = if self.session.config.config.reduce_motion {
            0.0
        } else {
            0.28
        };
        let state = &mut self.views.expanded;
        state.open = on;
        state.volume_open = false;
        state.slide.set(if on { 1.0 } else { 0.0 }, secs);
        cx.notify();
    }
}

// -- shared with the mini player ---------------------------------------------------------------

/// Paints the blurred cover (cover-cropped) over a dark base, then a vertical veil from `top`
/// to `bottom`.
pub(super) fn backdrop(app: &AulosApp, top: Rgba, bottom: Rgba, window: &mut Window) -> AnyElement {
    let state = &app.views.expanded;
    let mut root = div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .overflow_hidden()
        .bg(hex(0x061218));
    match &app.backdrop {
        Some(current) => {
            let t = state.fade(motion::CROSSFADE_SLOW);
            if t < 1.0 {
                window.request_animation_frame();
            }
            if let (Some(prev), true) = (&state.prev_backdrop, t < 1.0) {
                root = root.child(fill_image(prev.clone(), 1.0));
            }
            root = root.child(fill_image(current.clone(), t));
        }
        None => {
            root = root.child(
                div()
                    .absolute()
                    .size_full()
                    .bg(app.accent.fill.opacity(0.22)),
            )
        }
    }
    root.child(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(linear_gradient(
                180.0,
                linear_color_stop(gpui::rgb_to_hsla(top), 0.0),
                linear_color_stop(gpui::rgb_to_hsla(bottom), 1.0),
            )),
    )
    .into_any_element()
}

fn fill_image(image: Arc<RenderImage>, opacity: f32) -> gpui::Div {
    div().absolute().top_0().left_0().size_full().child(
        img(image)
            .size_full()
            .object_fit(ObjectFit::Cover)
            .opacity(opacity),
    )
}

/// Which parts of a transport row to draw and how big.
pub(super) struct TransportStyle {
    pub side: f32,
    pub side_icon: f32,
    pub skip: f32,
    pub skip_icon: f32,
    pub disc: f32,
    pub disc_icon: f32,
    /// Fixed gap between buttons; `None` spreads them over the row.
    pub gap: Option<f32>,
    pub halo: bool,
}

/// Shuffle, previous, play, next, repeat.
pub(super) fn transport_row(
    app: &AulosApp,
    scope: &'static str,
    style: &TransportStyle,
    cx: &mut Context<AulosApp>,
) -> gpui::Div {
    let accent = app.accent;
    let config = &app.session.config.config;
    let (shuffle, repeat) = (config.shuffle, config.repeat_mode);
    let playing = app.session.playback.is_playing();
    let has_track = app.session.playback.current_track.is_some();
    let hover = white(0.08);
    let side = |n: usize, icon: Icon, on: bool| {
        IconButton::new(
            (scope, n),
            icon,
            if on { accent.text } else { hex(SUB) },
            hover,
        )
        .size(style.side, style.side_icon)
        .filled()
    };
    let skip = |n: usize, icon: Icon| {
        IconButton::new((scope, n), icon, gpui::rgb(0xffffff), hover)
            .size(style.skip, style.skip_icon)
            .filled()
    };
    let disc = IconButton::new(
        (scope, 2usize),
        if playing { Icon::Pause } else { Icon::Play },
        accent.on_fill,
        hover,
    )
    .size(style.disc, style.disc_icon)
    .filled()
    .disc(accent.fill)
    .disabled(!has_track)
    .on_click(cx.listener(|app, _, _, cx| app.toggle_play(cx)));
    let disc_cell = div()
        .relative()
        .flex_none()
        .size(dp(style.disc))
        .when(style.halo, |d| {
            d.child(
                div()
                    .absolute()
                    .top(dp(-5.0))
                    .left(dp(-5.0))
                    .size(dp(style.disc + 10.0))
                    .rounded(dp(style.disc))
                    .bg(accent.fill.opacity(0.16)),
            )
        })
        .child(disc);
    div()
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .when_some(style.gap, |d, gap| d.justify_center().gap(dp(gap)))
        .when(style.gap.is_none(), |d| d.justify_between())
        .child(
            side(0, Icon::Shuffle, shuffle)
                .tip(aulos_core::fl!("shuffle"))
                .on_click(cx.listener(|app, _, _, cx| app.toggle_shuffle(cx))),
        )
        .child(
            skip(1, Icon::SkipBack)
                .tip(aulos_core::fl!("previous"))
                .on_click(cx.listener(|app, _, _, cx| app.previous_track(cx))),
        )
        .child(disc_cell)
        .child(
            skip(3, Icon::SkipForward)
                .tip(aulos_core::fl!("next"))
                .on_click(cx.listener(|app, _, _, cx| app.next_track(cx))),
        )
        .child(
            side(
                4,
                if repeat == RepeatMode::One {
                    Icon::RepeatOnce
                } else {
                    Icon::Repeat
                },
                repeat != RepeatMode::None,
            )
            .tip(aulos_core::fl!("repeat"))
            .on_click(cx.listener(|app, _, _, cx| app.cycle_repeat(cx))),
        )
}

/// The elapsed / remaining labels and the seek fraction of the current track.
pub(super) struct Progress {
    pub frac: f32,
    pub elapsed: String,
    pub remaining: String,
    pub enabled: bool,
}

pub(super) fn progress(app: &AulosApp, cx: &App, seek: &Entity<Slider>) -> Progress {
    let track = app.session.playback.current_track.as_ref();
    let live = track.is_some_and(Track::is_live_stream);
    let duration = track.map_or(Duration::ZERO, |t| t.duration);
    let position = app.session.playback.position;
    let slider = seek.read(cx);
    let frac = if slider.dragging() {
        slider.value()
    } else if duration.is_zero() {
        0.0
    } else {
        (position.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
    };
    let shown = Duration::from_secs_f32(frac * duration.as_secs_f32());
    let elapsed = if live {
        aulos_core::fl!("now-playing-live")
    } else {
        format_duration(shown.as_secs())
    };
    let remaining = if live || duration < Duration::from_secs(1) {
        String::new()
    } else {
        format!(
            "\u{2212}{}",
            format_duration(duration.saturating_sub(shown).as_secs())
        )
    };
    Progress {
        frac,
        elapsed,
        remaining,
        enabled: !duration.is_zero() && !live,
    }
}

/// Creates a seek slider wired to the session, as the now bar's.
pub(super) fn new_seek(
    id: &'static str,
    rail: f32,
    app: &AulosApp,
    cx: &mut Context<AulosApp>,
) -> (Entity<Slider>, Subscription) {
    let fill = app.accent.fill;
    let slider = cx.new(|_| Slider::new(id, rail, fill, white(0.16)));
    let sub = cx.subscribe(&slider, |app, _, event: &SliderEvent, cx| match *event {
        SliderEvent::Change(_) => app.session.set_seeking(true),
        SliderEvent::Commit(fraction) => {
            app.session.set_seeking(false);
            let update = app.session.seek_fraction(fraction);
            app.run(update, cx);
        }
    });
    (slider, sub)
}

/// Creates the sliders on first use and keeps their colours and values current.
fn sync_sliders(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    if app.views.expanded.seek.is_none() {
        let (seek, s1) = new_seek("expanded-seek", 6.0, app, cx);
        let fill = app.accent.fill;
        let volume =
            cx.new(|_| Slider::new("expanded-volume", 4.0, gpui::rgb(0xffffff), white(0.16)));
        let s2 = cx.subscribe(&volume, |app, _, event: &SliderEvent, cx| match *event {
            SliderEvent::Change(volume) => {
                let update = app.session.set_volume(volume);
                app.run(update, cx);
            }
            SliderEvent::Commit(_) => app.session.commit_volume(),
        });
        let state = &mut app.views.expanded;
        state.seek = Some(seek);
        state.volume = Some(volume);
        state._subs.extend([s1, s2]);
        state.colors = Some(fill);
    }
    let fill = app.accent.fill;
    let volume = app.current_volume();
    let state = &mut app.views.expanded;
    let (Some(seek), Some(vol)) = (state.seek.clone(), state.volume.clone()) else {
        return;
    };
    if state.colors != Some(fill) {
        state.colors = Some(fill);
        seek.update(cx, |s, cx| s.set_colors(fill, white(0.16), cx));
    }
    let (duration, live) = app
        .session
        .playback
        .current_track
        .as_ref()
        .map_or((Duration::ZERO, false), |t| {
            (t.duration, t.is_live_stream())
        });
    let position = app.session.playback.position;
    let fraction = if duration.is_zero() {
        0.0
    } else {
        (position.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
    };
    seek.update(cx, |s, cx| {
        s.set_value(fraction, cx);
        s.set_enabled(!duration.is_zero() && !live, cx);
    });
    vol.update(cx, |s, cx| s.set_value(volume, cx));
}

/// The track's `artist · album · year` line.
fn subtitle(track: &Track) -> String {
    let year = (track.year > 0).then(|| track.year.to_string());
    [
        Some(track.artist.as_str()),
        Some(track.album.as_str()),
        year.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" \u{00B7} ")
}

// -- the view ------------------------------------------------------------------------------------

/// The whole view, `window_h` dp tall.
pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    sync_sliders(app, cx);
    let track = app.session.playback.current_track.clone();
    let width = app.width;
    let height = window_height(window);
    let back = backdrop(app, rgba(6, 18, 24, 0.6), rgba(6, 14, 18, 0.88), window);
    let mut root = div()
        .id("expanded")
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(dp(height))
        .occlude()
        .overflow_hidden()
        .child(back);
    root = root.child(header(app, track.as_ref(), width, cx));
    let Some(track) = track else {
        return root
            .child(
                div()
                    .absolute()
                    .top(dp(HEADER_H))
                    .bottom_0()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(dp(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hex(SUB))
                    .child(aulos_core::fl!("expanded-nothing-playing")),
            )
            .into_any_element();
    };

    // Lyrics are looked up once per track, when the tab is showing.
    let state = &mut app.views.expanded;
    let known = state
        .lyrics_for
        .as_ref()
        .is_some_and(|(id, src)| *id == track.id && *src == track.source_uri);
    if state.show_lyrics && !known {
        state.lyrics_for = Some((track.id, track.source_uri.clone()));
        state.lyric_cur = None;
        state.online_asked = false;
        state.scroll_target = None;
        if app.session.playback.lyrics.is_none() {
            app.session.playback.load_embedded_lyrics();
        }
    }

    let pad = if width < 760.0 { 24.0 } else { 56.0 };
    let body_w = width - 2.0 * pad;
    let body_h = (height - HEADER_H - 32.0).max(0.0);
    let mut body = div()
        .absolute()
        .top(dp(HEADER_H))
        .left(dp(pad))
        .w(dp(body_w))
        .h(dp(body_h))
        .flex()
        .flex_row()
        .gap(dp(48.0));
    if width < 760.0 {
        body = body.child(left_column(app, window, &track, body_w, body_h + 24.0, cx));
    } else {
        let col_w = (body_w - 48.0) / 2.0;
        body = body
            .child(left_column(app, window, &track, col_w, body_h + 24.0, cx))
            .child(right_column(app, window, &track, col_w, body_h, cx));
    }
    root.child(body).into_any_element()
}

fn header_button(id: &'static str, glyph: Icon, color: Rgba) -> IconButton {
    IconButton::new(id, glyph, color, white(0.12))
        .size(32.0, 20.0)
        .filled()
}

fn header(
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
        right = right.child(
            header_button("expanded-volume-open", speaker, speaker_color)
                .tip(aulos_core::fl!("volume"))
                .on_click(cx.listener(|app, _, _, cx| {
                    let state = &mut app.views.expanded;
                    state.volume_open = !state.volume_open;
                    cx.notify();
                })),
        );
    }
    if narrow {
        right = right.child(
            header_button("expanded-queue", Icon::Queue, hex(SUB))
                .tip(aulos_core::fl!("nowbar-queue"))
                .on_click(cx.listener(|app, _, _, cx| app.toggle_sheet(Sheet::Queue, cx))),
        );
    }
    if crate::viz::SUPPORTED {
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

    let buttons = usize::from(crate::viz::SUPPORTED)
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
        center = center.child(
            div().mt(dp(4.0)).w_full().flex().justify_center().child(
                div().max_w_full().child(
                    Marquee::new(("expanded-album", 0usize), track.album.clone())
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
                .on_mouse_down_out(move |_, _, cx| {
                    this.update(cx, |app, cx| {
                        app.views.expanded.volume_open = false;
                        cx.notify();
                    });
                })
                .child(
                    header_button("expanded-mute-popover", speaker, speaker_color)
                        .size(26.0, 18.0)
                        .on_click(cx.listener(|app, _, _, cx| app.toggle_mute(cx))),
                )
                .child(div().flex_1().children(volume_slider)),
        );
    }
    root.into_any_element()
}

fn left_column(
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

    // Cover, crossfading from the previous one.
    let key = track.cover_key();
    let large = app.cover_large.clone();
    let thumb = app.covers.thumb(&key, &app.session.library.covers, cx);
    let image = match (large, thumb) {
        (Some(large), _) => Some(gpui::ImageSource::from(large)),
        (None, Some(thumb)) => Some(gpui::ImageSource::from(thumb)),
        (None, None) => None,
    };
    let t = app.views.expanded.fade(motion::CROSSFADE);
    if t < 1.0 {
        window.request_animation_frame();
    }
    let mut art = cover(image, cover_size, 10.0, &key, pal);
    if let (Some(prev), true) = (app.views.expanded.prev_cover.clone(), t < 1.0) {
        art = art.child(fill_image(prev, 1.0 - t));
    }
    let art = div()
        .id("expanded-cover")
        .flex_none()
        .rounded(dp(10.0))
        .shadow(vec![BoxShadow {
            color: gpui::hsla(0.0, 0.0, 0.0, 0.55).into(),
            offset: point(px(0.0), px(30.0)),
            blur_radius: px(60.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .on_click(cx.listener(|app, event: &gpui::ClickEvent, _, cx| {
            if event.click_count() == 2
                && let Some(track) = app.session.playback.current_track.clone()
            {
                app.toggle_favorite(&track, cx);
            }
        }))
        .child(art);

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
                    let menu = menus::track_menu(
                        app,
                        &track,
                        Some(aulos_core::player::party::stop_after_flag()),
                    );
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
    let sub = subtitle(track);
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
                    Marquee::new(("expanded-sub", 0usize), sub)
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
                .font_family(FONT_MONO)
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

fn right_column(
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
                .when(!selected, |d| d.hover(|s| s.bg(white(0.06))))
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
fn queue_row(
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
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(10.0))
        .w_full()
        .h(dp(height))
        .px(dp(4.0))
        .rounded(dp(6.0))
        .cursor_pointer()
        .hover(|s| s.bg(white(0.06)))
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
                .font_family(FONT_MONO)
                .text_size(dp(11.5))
                .text_color(hex(CAPTION))
                .child(track.duration_string()),
        )
        .into_any_element()
}

/// The fade of a line at vertical position `t` (0 top .. 1 bottom) of the pane: the design's
/// 0 → 14% … 78% → 100% mask.
fn edge_fade(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.14 {
        t / 0.14
    } else if t > 0.78 {
        (1.0 - t) / 0.22
    } else {
        1.0
    }
}

fn lyrics_view(
    app: &mut AulosApp,
    window: &mut Window,
    track: &Track,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pos_ms = app.session.playback.position.as_millis() as u64;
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
    let lyrics = app.session.playback.lyrics.clone();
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

#[cfg(test)]
mod tests {
    use super::edge_fade;

    #[test]
    fn lyric_edges_fade_out_towards_the_pane_edges() {
        assert_eq!(edge_fade(0.0), 0.0);
        assert!((edge_fade(0.07) - 0.5).abs() < 1e-6);
        assert_eq!(edge_fade(0.5), 1.0);
        assert_eq!(edge_fade(1.0), 0.0);
        assert!(edge_fade(0.89) > 0.0 && edge_fade(0.89) < 1.0);
    }
}
