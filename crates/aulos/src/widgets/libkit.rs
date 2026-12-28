//! Pieces the library pages (home, albums, artists, songs, genres, folders) share: the title
//! row, the scan banner, hover buttons on cards, the brand mark, the hero gradient and the
//! wired-up track rows.

use std::rc::Rc;
use std::sync::Arc;

use aulos_core::library::Track;
use aulos_core::library::quality::AudioQuality;
use gpui::ColorExt as _;
use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, PathBuilder, Pixels, Point, Rgba, Role, Stateful,
    StatefulInteractiveElement, Styled, Window, canvas, div, linear_color_stop, linear_gradient,
    point, px,
};

use super::a11y::ControlExt;
use super::drag::{TrackDrag, drag_tracks};
use super::icon::{Icon, icon};
use super::track_row::{Columns, Phone, TrackRow};
use super::{Pill, PillKind, gesture};
use crate::app::AulosApp;
use crate::overlay::{Menu, MenuAnchor};
use crate::route::Route;
use crate::theme::{FiguresExt, Palette, Quality, ThemeExt, dp, font_mono, radius};
use crate::views::menus;
use crate::views::selection::{Click, Mode, activation};

/// The tier badge of an album (`None` when unknown).
pub fn quality_of(quality: AudioQuality) -> Option<Quality> {
    match quality {
        AudioQuality::Unknown => None,
        AudioQuality::Lossy => Some(Quality::Lossy),
        AudioQuality::CdLossless => Some(Quality::Cd),
        AudioQuality::HiRes => Some(Quality::HiRes),
        AudioQuality::Dsd => Some(Quality::Dsd),
    }
}

/// The page title (26 dp semibold) with a 13 dp count next to it, baseline aligned. On the
/// phone layout the toolbar carries the title (the Library chip names the page), so only the
/// count is left, in tabular figures.
pub fn title_count(
    title: impl Into<String>,
    count: Option<String>,
    pal: Palette,
    compact: bool,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_baseline()
        .gap(dp(10.0))
        .children((!compact).then(|| {
            div()
                .text_size(dp(26.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(title.into())
        }))
        .children(count.map(|count| {
            div()
                .figures(compact)
                .text_size(dp(13.0))
                .text_color(pal.text_3)
                .child(count)
        }))
}

/// A section heading of a detail page (17 dp semibold).
pub fn section_title(text: impl Into<String>, pal: Palette) -> Div {
    div()
        .text_size(dp(17.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.text)
        .child(text.into())
}

/// A vertical gradient from `top` to `bottom` filling `height` dp at the top of its (relative)
/// parent; draw the content after it.
pub fn hero_gradient(top: Rgba, bottom: Rgba, height: f32) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(dp(height))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(top, 0.0),
            linear_color_stop(bottom, 1.0),
        ))
}

/// A diagonal two-colour fill.
pub fn diagonal(from: Rgba, to: Rgba) -> gpui::Background {
    linear_gradient(
        135.0,
        linear_color_stop(from, 0.0),
        linear_color_stop(to, 1.0),
    )
}

/// The round play button that appears on a hovered card (`group` is the card's group name).
pub fn play_disc(
    id: impl Into<ElementId>,
    group: &'static str,
    size: f32,
    always: bool,
    pal: Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    let mut disc = div()
        .id(id)
        .control(&pal, Role::Button)
        .aria_label(aulos_core::fl!("play"))
        .absolute()
        .flex()
        .items_center()
        .justify_center()
        .size(dp(size))
        .rounded(dp(size / 2.0))
        .bg(pal.text.opacity(0.94))
        .cursor_pointer()
        .hover_style(move |s| s.bg(pal.text))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(on_click)
        .child(icon(Icon::Play, size * 0.42, true, pal.bg));
    // Hover is not a thing on a touch screen: the button is always there.
    if !(always || gesture::touch_ui()) {
        // Hidden until hovered, so keyboard focus skips it (the card itself is focusable).
        disc = disc
            .tab_stop(false)
            .invisible()
            .group_hover_style(group, |s| s.visible());
    }
    disc
}

/// The "…" circle at the top right of a hovered card; a click opens the menu `build` makes at
/// the pointer.
pub fn more_trigger(
    id: impl Into<ElementId>,
    group: &'static str,
    size: f32,
    cx: &mut Context<AulosApp>,
    build: impl Fn(&mut AulosApp) -> Menu + 'static,
) -> Stateful<Div> {
    let pal = cx.pal();
    let more = div()
        .id(id)
        .control(&pal, Role::Button)
        .aria_label(aulos_core::fl!("track-more"))
        .absolute()
        .top(dp(8.0))
        .right(dp(8.0))
        .flex();
    let dots = icon(Icon::DotsThree, size * 0.75, false, gpui::rgb(0xFFFFFF));
    // Without hover (a touch screen) the circle is always shown, in the top right corner of a
    // finger-sized hit area.
    let more = if gesture::touch_ui() {
        more.items_start()
            .justify_end()
            .size(dp(crate::theme::size::TOUCH.max(size)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(dp(size))
                    .rounded(dp(size / 2.0))
                    .bg(gpui::rgba(0x0F0E0D99))
                    .child(dots),
            )
    } else {
        more.items_center()
            .justify_center()
            .size(dp(size))
            .rounded(dp(size / 2.0))
            .bg(gpui::rgba(0x0F0E0D99))
            .tab_stop(false)
            .invisible()
            .group_hover_style(group, |s| s.visible())
            .hover_style(|s| s.bg(gpui::rgba(0x0F0E0DCC)))
            .child(dots)
    };
    more.cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
            let menu = build(app);
            app.open_menu(menu, MenuAnchor::At(event.position()), window, cx);
        }))
}

/// The scrim a hovered cover gets: transparent at the top, 45 % black at the bottom.
pub fn cover_scrim(group: &'static str, radius: f32) -> Div {
    div()
        .absolute()
        .size_full()
        .rounded(dp(radius))
        .invisible()
        .group_hover_style(group, |s| s.visible())
        .bg(linear_gradient(
            180.0,
            linear_color_stop(gpui::rgba(0x00000000), 0.45),
            linear_color_stop(gpui::rgba(0x00000073), 1.0),
        ))
}

/// The two skewed bars of the brand mark in a 60 x 56 dp box.
pub fn brand_mark(pal: Palette) -> AnyElement {
    let (reed, hi) = (pal.reed, pal.stroke_strong);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let skew = -14.0_f32.to_radians().tan();
            let scale = f32::from(window.rem_size()) / crate::theme::REM;
            let (cx, cy) = (
                f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.0,
                f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.0,
            );
            for (w, h, color, dx) in [(10.0_f32, 52.0_f32, reed, -8.5_f32), (10.0, 38.0, hi, 8.5)] {
                let bottom = 26.0;
                let corners = [
                    (-w / 2.0, bottom - h),
                    (w / 2.0, bottom - h),
                    (w / 2.0, bottom),
                    (-w / 2.0, bottom),
                ];
                let mut path = PathBuilder::fill();
                for (i, (x, y)) in corners.into_iter().enumerate() {
                    let at = point(px(cx + (dx + x + skew * y) * scale), px(cy + y * scale));
                    if i == 0 {
                        path.move_to(at);
                    } else {
                        path.line_to(at);
                    }
                }
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .w(dp(60.0))
    .h(dp(56.0))
    .flex_none()
    .into_any_element()
}

/// The slim "library is being scanned" strip: folder, progress bar and `done / total`.
pub fn scanning_banner(app: &AulosApp, idle_text: &str) -> AnyElement {
    use aulos_core::format::format_thousands;
    use gpui::{Animation, AnimationExt, ease_in_out, relative};
    let pal = app.pal;
    let progress = app.session.library.scan_progress.snapshot();
    let fraction = progress.fraction();
    let label = if progress.root.is_empty() {
        div().child(idle_text.to_owned())
    } else {
        let title = aulos_core::fl!("scan-progress-title", root = progress.root.as_str());
        let (before, after) = title
            .split_once(progress.root.as_str())
            .unwrap_or((title.as_str(), ""));
        div()
            .flex()
            .items_baseline()
            .child(before.to_owned())
            .child(
                div()
                    .font_family(font_mono())
                    .text_size(dp(12.0))
                    .child(progress.root.clone()),
            )
            .child(after.to_owned())
    };
    let track = div()
        .relative()
        .flex_1()
        .min_w(dp(24.0))
        .h(dp(4.0))
        .rounded(dp(2.0))
        .bg(pal.track)
        .overflow_hidden();
    let bar = match fraction {
        Some(f) => track
            .child(
                div()
                    .h_full()
                    .w(relative(f.clamp(0.0, 1.0)))
                    .rounded(dp(2.0))
                    .bg(pal.reed),
            )
            .into_any_element(),
        None => {
            let sweep = div()
                .absolute()
                .top_0()
                .h_full()
                .w(relative(0.25))
                .rounded(dp(2.0))
                .bg(pal.reed);
            // With motion reduced the block rests in the middle instead of sweeping.
            if app.session.config.config.reduce_motion {
                track.child(sweep.left(relative(0.375))).into_any_element()
            } else {
                track
                    .child(
                        sweep.with_animation(
                            "scan-sweep",
                            Animation::new(std::time::Duration::from_millis(1250))
                                .repeat()
                                .with_easing(ease_in_out),
                            |el, t| el.left(relative(-0.25 + 1.25 * t)),
                        ),
                    )
                    .into_any_element()
            }
        }
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .gap(dp(12.0))
        .h(dp(40.0))
        .w_full()
        .px(dp(12.0))
        .rounded(dp(radius::MD))
        .bg(pal.surface_1)
        .border_1()
        .border_color(pal.stroke)
        .text_size(dp(13.0))
        .text_color(pal.text_1)
        .child(icon(Icon::ArrowClockwise, 15.0, false, pal.reed))
        .child(label)
        .child(bar)
        .children(fraction.map(|_| {
            div()
                .font_family(font_mono())
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .child(format!(
                    "{} / {}",
                    format_thousands(progress.done as u64),
                    format_thousands(progress.total as u64)
                ))
        }))
        .into_any_element()
}

/// The phone layout's 48 dp "⋮" of a list row: opens `menu` (a bottom sheet on phones).
pub fn phone_more(
    id: impl Into<ElementId>,
    pal: Palette,
    cx: &mut Context<AulosApp>,
    menu: impl Fn(&mut AulosApp) -> Menu + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(dp(crate::theme::size::TOUCH))
        .rounded(dp(crate::theme::size::TOUCH / 2.0))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
            let menu = menu(app);
            app.open_menu(menu, MenuAnchor::At(event.position()), window, cx);
        }))
        .child(icon(Icon::DotsThreeVertical, 22.0, false, pal.text_2))
}

/// The key of the playing track, for `Track::has_key` comparisons.
pub fn current_key(app: &AulosApp) -> Option<Arc<str>> {
    app.now_keys().map(|k| k.0)
}

/// Gives `row` the handlers of a library row: the heart, the stars, the "…" and the right-click
/// menu act on `track`, and `on_click` decides what a click on the row and its play button does.
fn wire(
    row: TrackRow,
    cx: &mut Context<AulosApp>,
    track: &Arc<Track>,
    drag: TrackDrag,
    select: Option<usize>,
    on_click: RowClick,
) -> TrackRow {
    let this = cx.entity();
    let favorite = {
        let (track, this) = (track.clone(), this.clone());
        move |_: &ClickEvent, _: &mut Window, cx: &mut gpui::App| {
            this.update(cx, |app, cx| app.toggle_favorite(&track, cx));
        }
    };
    let rate = {
        let (track, this) = (track.clone(), this.clone());
        move |stars: u8, _: &mut Window, cx: &mut gpui::App| {
            this.update(cx, |app, cx| app.rate(&track, stars, cx));
        }
    };
    let more = {
        let (track, this) = (track.clone(), this.clone());
        move |event: &ClickEvent, window: &mut Window, cx: &mut gpui::App| {
            let at = event.position();
            this.update(cx, |app, cx| {
                let menu = menus::row_menu(app, &track, select);
                app.open_menu(menu, MenuAnchor::At(at), window, cx);
            });
        }
    };
    let context = {
        let (track, this) = (track.clone(), this);
        move |at: Point<Pixels>, window: &mut Window, cx: &mut gpui::App| {
            this.update(cx, |app, cx| {
                let menu = menus::row_menu(app, &track, select);
                app.open_menu(menu, MenuAnchor::At(at), window, cx);
            });
            cx.stop_propagation();
        }
    };
    let RowClick { click, play } = on_click;
    let row = match play {
        // Touch never shows the glyph: a tap on the number is a tap on the row.
        Some(play) if !gesture::touch_ui() => {
            row.on_play(cx.listener(move |app, event: &ClickEvent, _, cx| {
                // The second click of a double click must not start the track again.
                if event.click_count() <= 1 {
                    play(app, cx);
                }
            }))
        }
        _ => row,
    };
    row.on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
        click(app, event, window, cx);
    }))
    .on_favorite(favorite)
    .on_rate(rate)
    .on_more(more)
    .on_context_menu(context)
    .decorate(move |row| drag_tracks(row, drag))
}

/// What the second line of a [`cover_track_row`] says.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Subtitle {
    Artist,
    Album,
}

/// Makes the artist and album names of `row` open their pages. Not on touch layouts, where a
/// tap anywhere on a row plays it; the row's menu has both there.
fn with_links(
    row: TrackRow,
    app: &AulosApp,
    cx: &mut Context<AulosApp>,
    track: &Arc<Track>,
    subtitle: Subtitle,
) -> TrackRow {
    if !inner_links(app) {
        return row;
    }
    let artist = || {
        let track = track.clone();
        cx.listener(move |app, _: &ClickEvent, _, cx| app.open_artist_of(&track, cx))
    };
    let album = || {
        let track = track.clone();
        cx.listener(move |app, _: &ClickEvent, _, cx| app.open_album_of(&track, cx))
    };
    let row = row.on_artist(artist()).on_album(album());
    match subtitle {
        Subtitle::Artist => row.on_subtitle(artist()),
        Subtitle::Album => row.on_subtitle(album()),
    }
}

/// Whether names inside a clickable row or card are links of their own: they need a pointer.
pub fn inner_links(app: &AulosApp) -> bool {
    !app.compact() && !gesture::touch_ui()
}

/// The artist line of an album card or row: `artist`, a link to its page when the layout has
/// room for one (see [`inner_links`]), then `suffix`.
pub fn artist_line(
    app: &AulosApp,
    cx: &mut Context<AulosApp>,
    artist: &str,
    suffix: String,
) -> Div {
    let line = div().flex().flex_row().min_w_0();
    let line = if inner_links(app) && !artist.trim().is_empty() {
        let route = Route::Artist(artist.to_owned());
        line.child(
            div()
                .id("card-artist")
                .link(artist.to_owned(), app.pal.text)
                // Tab stops at the card; its menu has the artist too.
                .tab_stop(false)
                .min_w_0()
                .truncate()
                .child(artist.to_owned())
                .on_click(cx.listener(move |app, _, _, cx| {
                    cx.stop_propagation();
                    app.navigate(route.clone(), cx);
                })),
        )
    } else {
        line.child(div().min_w_0().truncate().child(artist.to_owned()))
    };
    line.children((!suffix.is_empty()).then(|| div().flex_none().whitespace_nowrap().child(suffix)))
}

/// Whether `track` is one of the picked rows (no allocation while nothing is picked).
pub fn picked(app: &AulosApp, track: &Track) -> bool {
    let selection = &app.views.selection;
    !selection.is_empty() && selection.contains(&track.key())
}

/// What dragging the row of `track` carries: the whole selection when the row is part of one,
/// else the row alone.
fn drag_of(app: &AulosApp, track: &Arc<Track>) -> TrackDrag {
    let selection = &app.views.selection;
    if selection.len() > 1 && selection.contains(&track.key()) {
        TrackDrag {
            tracks: selection.items(),
            label: aulos_core::fl!(
                "selection-count",
                count = i64::try_from(selection.len()).unwrap_or(0)
            )
            .into(),
        }
    } else {
        TrackDrag {
            tracks: Arc::new(vec![track.clone()]),
            label: track.title.clone().into(),
        }
    }
}

/// How a page hands rows to the selection: the track shown at list index `i`.
pub type TrackAt = Rc<dyn Fn(&AulosApp, usize) -> Option<Arc<Track>>>;

type ClickRow = Box<dyn Fn(&mut AulosApp, &ClickEvent, &mut Window, &mut Context<AulosApp>)>;
type PlayRow = Rc<dyn Fn(&mut AulosApp, &mut Context<AulosApp>)>;

/// What clicks on a track row do.
pub struct RowClick {
    /// Every click on the row itself.
    click: ClickRow,
    /// A click on the play button that shows under the pointer; `None` leaves it to `click`.
    play: Option<PlayRow>,
}

impl RowClick {
    /// `click` gets every click, wherever on the row.
    pub fn new(
        click: impl Fn(&mut AulosApp, &ClickEvent, &mut Window, &mut Context<AulosApp>) + 'static,
    ) -> Self {
        Self {
            click: Box::new(click),
            play: None,
        }
    }
}

/// The clicks of a library row at list index `index` (see [`activation`]): it selects
/// (`Ctrl` toggles, `Shift` spans), and a double click, a tap on a touch screen, or a click on
/// the row's play button runs `play`.
pub fn row_click(
    index: usize,
    track: Arc<Track>,
    at: TrackAt,
    play: impl Fn(&mut AulosApp, &mut Context<AulosApp>) + 'static,
) -> RowClick {
    let play: PlayRow = Rc::new(play);
    let on_button = play.clone();
    let clicks = RowClick::new(move |app, event, _, cx| {
        let selecting = !app.views.selection.is_empty();
        let click = activation(
            Mode::of(&event.modifiers()),
            gesture::touch_ui(),
            event.click_count(),
            selecting,
        );
        // A tap that plays must not pick the row, or the next tap would add to a selection.
        if click == Click::Play && gesture::touch_ui() {
            app.views.selection.clear();
        } else {
            let mode = match click {
                Click::Select(mode) => mode,
                Click::Play => Mode::Replace,
            };
            let mut selection = std::mem::take(&mut app.views.selection);
            selection.click(mode, index, track.clone(), |i| at(app, i));
            app.views.selection = selection;
        }
        match click {
            Click::Select(_) => cx.notify(),
            Click::Play => play(app, cx),
        }
    });
    RowClick {
        play: Some(on_button),
        ..clicks
    }
}

/// The bar over a list while rows are picked: how many, and what to do with them. `Play` and
/// `Add to queue` act on the picked tracks, "…" opens their menu (playlists, tags, convert).
/// The caller insets it like the list it sits over.
pub fn selection_bar(app: &AulosApp, cx: &mut Context<AulosApp>) -> Option<AnyElement> {
    let selection = &app.views.selection;
    // On touch a selection only exists once asked for, so one row already gets the bar.
    let fewest = if gesture::touch_ui() { 1 } else { 2 };
    if selection.len() < fewest {
        return None;
    }
    let pal = app.pal;
    let count = selection.len();
    let compact = app.compact();
    let height = if compact { 40.0 } else { 30.0 };
    let play = Pill::new("selection-play", aulos_core::fl!("play"), PillKind::Primary)
        .icon(Icon::Play)
        .height(height)
        .on_click(cx.listener(|app, _, _, cx| {
            let tracks = owned(&app.views.selection.items());
            let update = app.session.play_tracks(tracks, 0);
            app.run(update, cx);
        }));
    let queue = Pill::new(
        "selection-queue",
        aulos_core::fl!("queue-add"),
        PillKind::Secondary,
    )
    .icon(Icon::ListPlus)
    .height(height)
    .on_click(cx.listener(|app, _, _, cx| {
        let tracks = owned(&app.views.selection.items());
        let update = app
            .session
            .queue_tracks(tracks, aulos_core::session::QueuePlacement::End);
        app.run(update, cx);
    }));
    let more = Pill::new(
        "selection-more",
        aulos_core::fl!("track-more"),
        PillKind::Secondary,
    )
    .icon(Icon::DotsThree)
    .height(height)
    .on_click(cx.listener(|app, event: &ClickEvent, window, cx| {
        let menu = menus::tracks_menu(app, app.views.selection.items());
        app.open_menu(menu, MenuAnchor::At(event.position()), window, cx);
    }));
    let clear = Pill::new(
        "selection-clear",
        aulos_core::fl!("selection-clear"),
        PillKind::Secondary,
    )
    .icon(Icon::X)
    .height(height)
    .on_click(cx.listener(|app, _, _, cx| {
        app.views.selection.clear();
        cx.notify();
    }));
    Some(
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .flex_wrap()
            .gap(dp(8.0))
            .mb(dp(8.0))
            .px(dp(12.0))
            .py(dp(6.0))
            .rounded(dp(radius::MD))
            .bg(pal.surface_2)
            .border_1()
            .border_color(pal.stroke)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(dp(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .child(aulos_core::fl!(
                        "selection-count",
                        count = i64::try_from(count).unwrap_or(0)
                    )),
            )
            .child(play)
            .child(queue)
            .child(more)
            .child(clear)
            .into_any_element(),
    )
}

/// Owned copies of the picked tracks, for the session calls that take `Vec<Track>`.
fn owned(tracks: &[Arc<Track>]) -> Vec<Track> {
    tracks.iter().map(|t| Track::clone(t)).collect()
}

/// A track row wired to the session (see [`wire`]): the table row on desktop layouts, the
/// two-line row on phones. `on_click` decides what a click on the row does (usually select +
/// play). `select` is the row's list index on pages with a selection: it adds "Select" to the
/// menu on touch screens.
#[allow(clippy::too_many_arguments)]
pub fn track_row(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    id: impl Into<ElementId>,
    track: &Arc<Track>,
    number: String,
    cols: Columns,
    height: f32,
    current: bool,
    selected: bool,
    select: Option<usize>,
    on_click: RowClick,
) -> TrackRow {
    let phone = app.compact().then(|| {
        let pal = app.pal;
        match cols.phone {
            Phone::Cover => {
                let key = track.cover_key();
                let image = app.covers.thumb(&key, &app.session.library.covers, cx);
                let thumb = super::cover::cover(
                    image,
                    super::track_row::PHONE_THUMB,
                    radius::XS,
                    &key,
                    pal,
                );
                (Some(thumb.into_any_element()), by_and_from(track))
            }
            Phone::Numbered => (None, track.artist.clone()),
        }
    });
    let row = TrackRow::new(id, track, number, cols, app.pal, app.accent);
    let row = match phone {
        Some((thumb, subtitle)) => row.phone(thumb, subtitle),
        None => row,
    };
    let row = with_links(row, app, cx, track, Subtitle::Artist);
    let drag = drag_of(app, track);
    wire(
        row.height(height).current(current).selected(selected),
        cx,
        track,
        drag,
        select,
        on_click,
    )
}

/// "Artist · Album", or whichever of the two the track has.
fn by_and_from(track: &Track) -> String {
    match (track.artist.is_empty(), track.album.is_empty()) {
        (false, false) => format!("{} \u{00B7} {}", track.artist, track.album),
        (true, _) => track.album.clone(),
        (_, true) => track.artist.clone(),
    }
}

/// A 44 dp row with the cover (genre and artist detail, see [`TrackRow::media`]): number, cover,
/// title and the artist or album (`subtitle`), then what `cols` asks for (album, stars, quality), "…" and duration.
#[allow(clippy::too_many_arguments)]
pub fn cover_track_row(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    id: impl Into<ElementId>,
    track: &Arc<Track>,
    number: String,
    subtitle: Subtitle,
    cols: Columns,
    current: bool,
    selected: bool,
    select: Option<usize>,
    on_click: RowClick,
) -> TrackRow {
    let key = track.cover_key();
    let image = app.covers.thumb(&key, &app.session.library.covers, cx);
    let thumb = super::cover::cover(image, 36.0, radius::XS, &key, app.pal);
    let text = match subtitle {
        Subtitle::Artist => track.artist.clone(),
        Subtitle::Album => track.album.clone(),
    };
    let row = TrackRow::new(id, track, number, cols, app.pal, app.accent)
        .media(thumb.into_any_element(), text)
        .current(current)
        .selected(selected);
    let row = with_links(row, app, cx, track, subtitle);
    let drag = drag_of(app, track);
    wire(row, cx, track, drag, select, on_click)
}

/// A round artist picture: the photo when one is loaded, else the initial over its gradient.
pub fn avatar(app: &AulosApp, name: &str, size: f32) -> Div {
    use gpui::{ObjectFit, StyledImage as _, img};
    match app.covers.photo(name) {
        Some(photo) => div()
            .relative()
            .flex_none()
            .size(dp(size))
            .rounded(dp(size / 2.0))
            .overflow_hidden()
            .child(
                img(photo)
                    .size_full()
                    .rounded(dp(size / 2.0))
                    .object_fit(ObjectFit::Cover),
            ),
        None => super::cover::avatar_tile(name, size, app.pal),
    }
}
