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
    AnyElement, App, BoxShadow, ColorExt, Context, Entity, FontWeight, InteractiveElement,
    IntoElement, ListAlignment, ListState, ObjectFit, ParentElement, RenderImage, Rgba,
    ScrollHandle, StatefulInteractiveElement, Styled, StyledImage as _, Subscription, Task, Window,
    context::AppContextEntity as _, div, img, linear_color_stop, linear_gradient, list, point, px,
};

use super::chrome::{Tween, window_height};
use super::menus;
use super::now_bar::page_link;
use crate::app::AulosApp;
use crate::overlay::{Menu, MenuAnchor, MenuItem, Sheet};
use crate::theme::{Quality, dp, font_mono, motion};
use crate::widgets::gesture::{self, Axis, PanPhase, PanUpdate, Swipe};
use crate::widgets::{
    AnchorProbe, ControlExt as _, Icon, IconButton, Marquee, Part, Pill, PillKind, RatingStars,
    Slider, SliderEvent, cover, dotted, quality_badge, tag_badge, text_width,
};

mod columns;
mod header;
mod phone;

use columns::*;
use header::*;
use phone::*;

const HEADER_H: f32 = 64.0;
const INFO_H: f32 = 203.0;
const VOLUME_W: f32 = 96.0;

/// Colours of the text over the backdrop.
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
    /// Phone layout: the lyrics replace the cover.
    lyrics_open: bool,
    slide: Tween,
    /// How far (dp) the cover is dragged sideways by a skip swipe.
    cover_x: Tween,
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
    colors: Option<Rgba>,
    volume_open: bool,
    /// A click on the cover waiting to see whether it is the first of a double click.
    cover_click: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: false,
            show_lyrics: true,
            lyrics_open: false,
            slide: Tween::new(0.0, true),
            cover_x: Tween::new(0.0, true),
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
            colors: None,
            volume_open: false,
            cover_click: None,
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
        self.slide.active() || self.cover_x.active()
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

    /// Back inside the view: closes the volume control or the phone's lyrics first. Returns
    /// whether there was one.
    pub fn dismiss_expanded_layer(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let phone = phone_layout(self.width, window_height(window));
        let state = &mut self.views.expanded;
        if state.volume_open {
            state.volume_open = false;
        } else if phone && state.lyrics_open {
            state.lyrics_open = false;
        } else {
            return false;
        }
        cx.notify();
        true
    }

    /// A touch pull on the view: the sheet follows the finger down; past
    /// [`gesture::DISMISS_DIST`] (or on a downward flick) letting go closes it, else it springs
    /// back. `height` is the view's height in dp.
    pub fn pull_expanded(&mut self, update: &PanUpdate, height: f32, cx: &mut Context<Self>) {
        let settle = self.settle_secs();
        let state = &mut self.views.expanded;
        match update.phase {
            PanPhase::Started | PanPhase::Moved => {
                let pull = update.total.y.clamp(0.0, height);
                state.slide.set(1.0 - pull / height.max(1.0), 0.0);
            }
            PanPhase::Ended(release) => {
                let dismiss = gesture::should_dismiss(
                    release.total.y,
                    release.velocity.y,
                    gesture::DISMISS_DIST,
                );
                log::debug!(
                    target: "aulos::touch",
                    "expanded pull released at {:.0}dp, {:.0}dp/s: {}",
                    release.total.y,
                    release.velocity.y,
                    if dismiss { "dismiss" } else { "spring back" }
                );
                if dismiss {
                    self.set_expanded(false, cx);
                    return;
                }
                state.slide.set(1.0, settle);
            }
            PanPhase::Cancelled => state.slide.set(1.0, settle),
        }
        cx.notify();
    }

    /// A touch swipe on the cover: it follows the finger; a swipe left skips to the next track,
    /// right to the previous one, and the cover settles back either way. `reach` is how far (dp)
    /// it may be drawn from the middle.
    pub fn swipe_cover(&mut self, update: &PanUpdate, reach: f32, cx: &mut Context<Self>) {
        let settle = self.settle_secs();
        let state = &mut self.views.expanded;
        match update.phase {
            PanPhase::Started | PanPhase::Moved => {
                state
                    .cover_x
                    .set(gesture::cover_follow(update.total.x, reach), 0.0);
            }
            PanPhase::Ended(release) => {
                state.cover_x.set(0.0, settle);
                let swipe = release.swipe();
                log::debug!(target: "aulos::touch", "expanded cover released: {swipe:?}");
                match swipe {
                    Some(Swipe::Left) => self.next_track(cx),
                    Some(Swipe::Right) => self.previous_track(cx),
                    _ => {}
                }
            }
            PanPhase::Cancelled => state.cover_x.set(0.0, settle),
        }
        cx.notify();
    }

    /// How long a gesture takes to settle (nothing under reduced motion).
    pub(super) fn settle_secs(&self) -> f32 {
        if self.session.config.config.reduce_motion {
            0.0
        } else {
            gesture::SETTLE_SECS
        }
    }
}

/// The invisible zone that pulls the view down by a touch drag; it covers its parent.
fn pull_zone(key: &'static str, height: f32, cx: &mut Context<AulosApp>) -> AnyElement {
    let this = cx.entity();
    gesture::pan_zone(
        key,
        Some(Axis::Vertical),
        |total| total.y > 0.0,
        move |update, _, cx| {
            this.update(cx, |app, cx| app.pull_expanded(update, height, cx));
        },
    )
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
            if on { accent.text_on_dark() } else { hex(SUB) },
            hover,
        )
        .size(style.side, style.side_icon)
        .filled()
        .toggled(on)
        .when(on, |b| b.dot(accent.text_on_dark()))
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
            .tip(match repeat {
                RepeatMode::None => aulos_core::fl!("repeat"),
                RepeatMode::All => aulos_core::fl!("nowbar-repeat-all"),
                RepeatMode::One => aulos_core::fl!("nowbar-repeat-one"),
            })
            .on_click(cx.listener(|app, _, _, cx| app.cycle_repeat(cx))),
        )
}

/// The elapsed / remaining labels and the seek fraction of the current track.
pub(super) struct Progress {
    pub elapsed: String,
    pub remaining: String,
}

pub(super) fn progress(app: &AulosApp, cx: &App, seek: &Entity<Slider>) -> Progress {
    let track = app.session.playback.current_track.as_ref();
    let live = track.is_some_and(Track::is_live_stream);
    let duration = track.map_or(Duration::ZERO, |t| t.duration);
    let position = app.shown_position();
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
    Progress { elapsed, remaining }
}

/// Creates a seek slider wired to the session, as the now bar's.
pub(super) fn new_seek(
    id: &'static str,
    rail: f32,
    app: &AulosApp,
    cx: &mut Context<AulosApp>,
) -> (Entity<Slider>, Subscription) {
    let fill = app.accent.fill;
    let slider = cx.new(|_| {
        Slider::new(id, rail, fill, white(0.16))
            .label(aulos_core::fl!("seek"))
            .step(0.02)
    });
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
        let volume = cx.new(|_| {
            Slider::new("expanded-volume", 4.0, gpui::rgb(0xffffff), white(0.16))
                .label(aulos_core::fl!("volume"))
        });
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
    let position = app.shown_position();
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

/// The track's `artist · album · year` line: the names open their pages.
fn subtitle(app: &AulosApp, track: &Track, cx: &mut Context<AulosApp>) -> Vec<Part> {
    let mut parts = Vec::with_capacity(3);
    if !track.artist.is_empty() {
        let route = app.artist_route(track);
        parts.push(page_link(track.artist.clone(), route, cx));
    }
    if !track.album.is_empty() {
        parts.push(album_link(app, track, cx));
    }
    if track.year > 0 {
        parts.push(Part::text(track.year.to_string()));
    }
    dotted(parts)
}

/// The track's album, a link when it has a page.
fn album_link(app: &AulosApp, track: &Track, cx: &mut Context<AulosApp>) -> Part {
    page_link(track.album.clone(), app.album_route(track), cx)
}

// -- the view ------------------------------------------------------------------------------------

/// Whether the view takes the phone layout: narrow, unless there is room for two columns but not
/// for the tall phone stack (a phone held sideways).
pub(super) fn phone_layout(width: f32, height: f32) -> bool {
    width < 760.0 && (width < 640.0 || height >= 540.0)
}

/// How far above the bottom edge toasts sit over the phone layout: clear of the "Up next" strip
/// and the row of buttons over it.
pub(super) const TOAST_CLEARANCE: f32 = PEEK_H + 16.0 + HIT + 8.0;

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
    // Touch: pull down to close. The phone layout's whole view is the handle (its lyrics keep
    // the touch for themselves); wider layouts keep the lyrics and the queue (which scroll
    // vertically) out of it and use the header and the left column.
    let phone = phone_layout(width, height);
    if phone {
        root = root
            .child(pull_zone("pull", height, cx))
            .child(phone_header(app, track.as_ref(), cx));
    } else {
        root = root.child(header(app, track.as_ref(), width, cx));
        root = root.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .h(dp(HEADER_H))
                .child(pull_zone("pull-header", height, cx)),
        );
    }
    if app.views.expanded.sliding() {
        window.request_animation_frame();
    }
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
    let wants_lyrics = if phone {
        state.lyrics_open
    } else {
        state.show_lyrics
    };
    if wants_lyrics && !known {
        state.lyrics_for = Some((track.id, track.source_uri.clone()));
        state.lyric_cur = None;
        state.online_asked = false;
        state.scroll_target = None;
        // The new track's lyrics start at the top, not where the old ones were left.
        state.lyrics_scroll.set_offset(point(px(0.0), px(0.0)));
        if app.session.playback.lyrics.is_none() {
            let effect = app.session.load_lyrics();
            app.run(effect, cx);
        }
    }

    if phone {
        return phone_view(app, window, root, &track, width, height, cx);
    }
    let pad = 56.0;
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
    let col_w = (body_w - 48.0) / 2.0;
    body = body
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(dp(col_w))
                .h_full()
                .child(pull_zone("pull-left", height, cx)),
        )
        .child(left_column(app, window, &track, col_w, body_h + 24.0, cx))
        .child(right_column(app, window, &track, col_w, body_h, cx));
    root.child(body).into_any_element()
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
