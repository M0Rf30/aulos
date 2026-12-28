//! The home page: a time-of-day greeting over shelves of albums and artists built from the play
//! history (`session.home`), the decade tiles and the decade grid.
//!
//! Cards carry only `(artist, name)`; the library is searched for the album when its context
//! menu is opened, never per frame.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use aulos_core::library::album_sort::AlbumSort;
use aulos_core::library::history::{AlbumRef, DecadeCount, HomeData, ResumePoint};
use aulos_core::library::home::artist_tracks;
use aulos_core::library::home_state::{Greeting, decade_label};
use aulos_core::library::{CoverArt, Track};
use aulos_core::session::SourceInfo;
use chrono::{Datelike, Timelike};
use gpui::ColorExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    UniformListScrollHandle, Window, div, point, px, relative, uniform_list,
};

use super::now_bar::page_link;
use super::{PageKey, menus, sources};
use crate::app::AulosApp;
use crate::overlay::Menu;
use crate::route::Route;
use crate::theme::{FiguresExt, dp, radius};
use crate::widgets::{
    ContextMenuExt, ControlExt, EmptyState, Icon, IconButton, Pill, PillKind, artist_line, avatar,
    brand_mark, cover, cover_scrim, diagonal, more_trigger, play_disc, seed_colors, skeleton, tip,
};

const CARD: f32 = 148.0;
const CARD_GAP: f32 = 20.0;
/// 8 dp gap plus the two text rows under a cover.
const CARD_TEXT: f32 = 44.0;
const SECTION_GAP: f32 = 28.0;

/// UI-only state of the page.
#[derive(Default)]
pub struct State {
    /// Horizontal scroll of every shelf, by shelf id.
    shelves: HashMap<String, ScrollHandle>,
    /// Artists whose photo was already asked for this visit.
    asked: HashSet<String>,
    scroll: ScrollHandle,
    decade_scroll: UniformListScrollHandle,
}

/// The route was entered: start whatever loading the page needs.
pub fn enter(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    app.views.home.asked.clear();
    let effect = app.session.enter_home();
    app.run(effect, cx);
}

/// Up / Down / Enter while no text field has focus: the page has no selectable rows.
pub fn on_key(_app: &mut AulosApp, _key: PageKey, _cx: &mut Context<AulosApp>) {}

fn eid(prefix: &str, a: usize, b: usize) -> ElementId {
    ElementId::NamedInteger(format!("{prefix}-{a}").into(), b as u64)
}

fn content_width(app: &AulosApp) -> f32 {
    (app.width - super::sidebar::width(app) - 2.0 * app.page_pad()).max(CARD)
}

pub fn render(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    if app.session.home.decade.is_some() {
        return decade_page(app, cx);
    }
    let library_albums = app.session.library.albums.len();
    let nothing = library_albums == 0
        && app
            .session
            .home
            .data
            .as_ref()
            .is_none_or(|d| d.total_albums == 0);
    if nothing {
        let unavailable = app
            .session
            .active_source()
            .filter(|s| s.kind != aulos_core::provider::ProviderType::Local);
        return match unavailable {
            Some(source) => sources::unavailable_card(app, &source, cx),
            None => welcome(app, cx),
        };
    }
    // The shelves borrow the data while cards need the app: lend it out for the frame.
    let data = app.session.home.data.take();
    let mut asks = Vec::new();
    let page = home_page(app, cx, data.as_ref(), library_albums, &mut asks);
    app.session.home.data = data;
    for (name, library) in asks {
        let effect = if library {
            app.session.fetch_artist_info_for(&name)
        } else {
            app.session.fetch_suggested_artist_photo(&name)
        };
        app.run(effect, cx);
    }
    page
}

/// Turns shuffle on and starts `tracks` at a random position.
pub fn play_shuffled(
    app: &mut AulosApp,
    tracks: Vec<impl Into<Arc<Track>>>,
    cx: &mut Context<AulosApp>,
) {
    if tracks.is_empty() {
        return;
    }
    if !app.session.config.config.shuffle {
        app.toggle_shuffle(cx);
    }
    let start = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() as usize)
        % tracks.len();
    let update = app.session.play_tracks(tracks, start);
    app.run(update, cx);
}

fn page_scroll(app: &AulosApp, body: impl IntoElement) -> AnyElement {
    div()
        .id("home-page")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&app.views.home.scroll)
        .child(
            div()
                .flex()
                .flex_col()
                .px(dp(app.page_pad()))
                .pt(dp(6.0))
                .pb(dp(32.0))
                .child(body),
        )
        .into_any_element()
}

fn home_page(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    data: Option<&HomeData>,
    library_albums: usize,
    asks: &mut Vec<(String, bool)>,
) -> AnyElement {
    let mut page = div().flex().flex_col().gap(dp(SECTION_GAP));
    let resume = data.and_then(|d| d.resume.as_ref());
    page = page.child(greeting(app, library_albums, resume, cx));
    let Some(data) = data else {
        return page_scroll(app, page.child(loading_shelves(app, cx)));
    };
    if data.history_available && data.total_plays == 0 {
        page = page.child(no_history(app, cx));
    }
    if !data.recently_played.is_empty() {
        let cards = album_cards(app, cx, "recent", &data.recently_played);
        page = page.child(shelf(
            app,
            cx,
            Head::new("recent", aulos_core::fl!("queue-history-label")).see_all(SeeAll::Albums),
            cards,
        ));
    }
    if !data.favourites.is_empty() || !data.decades.is_empty() {
        page = page.child(favourites_and_decades(app, cx, data));
    }
    if !data.most_played_month.is_empty() {
        let cards = album_cards(app, cx, "most", &data.most_played_month);
        page = page.child(shelf(
            app,
            cx,
            Head::new("most", aulos_core::fl!("home-most-played-month")).see_all(SeeAll::Albums),
            cards,
        ));
    }
    if !data.top_artists_month.is_empty() {
        let mut cards = Vec::new();
        for (i, a) in data.top_artists_month.iter().enumerate() {
            let sub = aulos_core::fl!("home-plays", count = i64::from(a.plays));
            cards.push(artist_card(
                app,
                cx,
                eid("top-artist", 0, i),
                &a.name,
                &sub,
                None,
                asks,
            ));
        }
        page = page.child(shelf(
            app,
            cx,
            Head::new("top-artists", aulos_core::fl!("home-top-artists-month"))
                .see_all(SeeAll::Artists),
            cards,
        ));
    }
    if !data.recently_added.is_empty() {
        let cards = album_cards(app, cx, "added", &data.recently_added);
        page = page.child(shelf(
            app,
            cx,
            Head::new("added", aulos_core::fl!("home-recently-added"))
                .see_all(SeeAll::RecentlyAdded),
            cards,
        ));
    }
    if !data.rediscover.is_empty() {
        let cards = album_cards(app, cx, "rediscover", &data.rediscover);
        page = page.child(shelf(
            app,
            cx,
            Head::new("rediscover", aulos_core::fl!("home-rediscover"))
                .hint(aulos_core::fl!("home-rediscover-hint"))
                .see_all(SeeAll::Albums),
            cards,
        ));
    }
    if !data.random.is_empty() {
        let cards = album_cards(app, cx, "random", &data.random);
        page = page.child(shelf(
            app,
            cx,
            Head::new("random", aulos_core::fl!("home-random-picks"))
                .see_all(SeeAll::Albums)
                .reroll(),
            cards,
        ));
    }
    // Suggestions come after the library's own shelves (#81).
    // Lent to the loop (the cards only need the app for covers) and handed back.
    let similar = std::mem::take(&mut app.session.home.similar);
    for (s_i, s) in similar.iter().enumerate() {
        if s.is_empty() {
            continue;
        }
        let in_library = aulos_core::fl!("home-in-library");
        let not_in_library = aulos_core::fl!("home-not-in-library");
        let mut cards = Vec::new();
        for (i, name) in s.in_library.iter().enumerate() {
            cards.push(artist_card(
                app,
                cx,
                eid("similar", s_i, i),
                name,
                &in_library,
                None,
                asks,
            ));
        }
        for (i, d) in s.discover.iter().enumerate() {
            cards.push(artist_card(
                app,
                cx,
                eid("discover", s_i, i),
                &d.name,
                &not_in_library,
                Some((d.url.clone(), d.site)),
                asks,
            ));
        }
        page = page.child(shelf(
            app,
            cx,
            Head::new(
                format!("similar-{}", s.seed),
                aulos_core::fl!("home-because-you-listened", artist = s.seed.as_str()),
            )
            .hint(aulos_core::fl!("home-similar-hint"))
            .see_all(SeeAll::Artists),
            cards,
        ));
    }
    app.session.home.similar = similar;
    page_scroll(app, page)
}

fn greeting(
    app: &AulosApp,
    library_albums: usize,
    resume: Option<&ResumePoint>,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let text = Greeting::for_hour(chrono::Local::now().hour())
        .text_for(&app.session.config.config.user_name);
    let regular = |s: String| div().flex_none().text_color(pal.text_2).child(s);
    let strong = |s: String| {
        div()
            .flex_none()
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.text)
            .child(s)
    };
    let sub = div()
        .flex()
        .flex_row()
        .min_w_0()
        .overflow_hidden()
        .text_size(dp(14.0));
    let sub = match &app.session.playback.current_track {
        Some(track) if !track.is_live_stream() => {
            let title = page_link(track.title.clone(), app.album_route(track), cx);
            let artist = (!track.artist.is_empty())
                .then(|| page_link(track.artist.clone(), app.artist_route(track), cx));
            sub.child(
                div()
                    .flex_none()
                    .mr(dp(5.0))
                    .child(regular(aulos_core::fl!("queue-now-playing-label"))),
            )
            .child(
                title
                    .element("home-now-title", pal.text)
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text),
            )
            .children(artist.is_some().then(|| regular(" · ".to_owned())))
            .children(artist.map(|artist| {
                artist
                    .element("home-now-artist", pal.text)
                    .flex_none()
                    .text_color(pal.text_2)
            }))
        }
        _ => match resume {
            Some(resume) => {
                let label = resume.label();
                // The album is emphasised in the sentence.
                let (before, album, after) = match label.find(&resume.album) {
                    Some(at) => (
                        label[..at].to_owned(),
                        label[at..at + resume.album.len()].to_owned(),
                        label[at + resume.album.len()..].to_owned(),
                    ),
                    None => (label.clone(), String::new(), String::new()),
                };
                sub.child(regular(before))
                    .child(strong(album))
                    .child(regular(after))
            }
            None => sub.child(regular(aulos_core::fl!(
                "home-subtitle",
                count = i64::try_from(library_albums).unwrap_or(i64::MAX)
            ))),
        },
    };
    let badge = app
        .session
        .active_source()
        .filter(|_| app.session.providers.provider_list.len() > 1)
        .map(|source: SourceInfo| div().mt(dp(6.0)).child(sources::badge(&source, &pal)));
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(dp(30.0))
                .line_height(dp(38.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(text),
        )
        .child(div().mt(dp(4.0)).child(sub))
        .children(badge)
        .into_any_element()
}

/// The empty library: the welcome block (no shelves can exist yet).
fn welcome(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let body = if app.session.library.scanning {
        aulos_core::fl!("home-empty-scanning-body")
    } else {
        aulos_core::fl!("home-empty-body")
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(dp(8.0))
        .child(brand_mark(pal))
        .child(
            div()
                .mt(dp(6.0))
                .text_size(dp(22.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(aulos_core::fl!("home-welcome-title")),
        )
        .child(
            div()
                .max_w(dp(420.0))
                .text_center()
                .text_size(dp(14.0))
                .text_color(pal.text_2)
                .child(body),
        )
        .child(
            div()
                .mt(dp(8.0))
                .flex()
                .flex_row()
                .gap(dp(8.0))
                .child(
                    Pill::new(
                        "home-settings",
                        aulos_core::fl!("home-open-settings"),
                        PillKind::Accent,
                    )
                    .icon(Icon::GearSix)
                    .height(34.0)
                    .on_click(cx.listener(|app, _, _, cx| app.navigate(Route::Settings, cx))),
                )
                .child(
                    Pill::new(
                        "home-radio",
                        aulos_core::fl!("home-browse-radio"),
                        PillKind::Secondary,
                    )
                    .icon(Icon::Radio)
                    .height(34.0)
                    .on_click(cx.listener(|app, _, _, cx| app.navigate(Route::Radio, cx))),
                ),
        )
        .into_any_element()
}

/// History empty but music present: the centred "this page fills up" block.
fn no_history(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let stacked = app.compact();
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(dp(8.0))
        .py(dp(24.0))
        .child(brand_mark(pal))
        .child(
            div()
                .mt(dp(6.0))
                .text_size(dp(22.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(aulos_core::fl!("home-welcome-title")),
        )
        .child(
            div()
                .max_w(dp(420.0))
                .text_center()
                .text_size(dp(14.0))
                .text_color(pal.text_2)
                .child(aulos_core::fl!("home-no-history-hint")),
        )
        .child(
            div()
                .mt(dp(8.0))
                .flex()
                .when_stacked(stacked)
                .items_center()
                .gap(dp(8.0))
                .child(
                    Pill::new(
                        "home-shuffle-all",
                        aulos_core::fl!("home-shuffle-everything"),
                        PillKind::Accent,
                    )
                    .icon(Icon::Shuffle)
                    .height(34.0)
                    .on_click(cx.listener(|app, _, _, cx| {
                        let tracks = app.session.library.tracks.clone();
                        play_shuffled(app, tracks, cx);
                    })),
                )
                .child(
                    Pill::new(
                        "home-browse-albums",
                        aulos_core::fl!("home-browse-albums"),
                        PillKind::Secondary,
                    )
                    .height(34.0)
                    .on_click(cx.listener(|app, _, _, cx| app.navigate(Route::Albums, cx))),
                ),
        )
        .into_any_element()
}

trait Stack {
    fn when_stacked(self, stacked: bool) -> Self;
}

impl Stack for gpui::Div {
    fn when_stacked(self, stacked: bool) -> Self {
        if stacked {
            self.flex_col()
        } else {
            self.flex_row()
        }
    }
}

/// Pulsing placeholder shelves while the history is loading.
fn loading_shelves(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let n = (((content_width(app) + CARD_GAP) / (CARD + CARD_GAP)).floor() as usize).max(1);
    div()
        .flex()
        .flex_col()
        .gap(dp(SECTION_GAP))
        .children((0..2).map(|s| {
            div()
                .flex()
                .flex_col()
                .gap(dp(12.0))
                .child(div().w(dp(160.0)).child(skeleton(
                    eid("home-sk-head", s, 0),
                    None,
                    20.0,
                    cx,
                )))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(dp(CARD_GAP))
                        .children((0..n).map(|i| {
                            div()
                                .w(dp(CARD))
                                .flex_none()
                                .flex()
                                .flex_col()
                                .gap(dp(8.0))
                                .child(skeleton(eid("home-sk-cover", s, i), None, CARD, cx))
                                .child(div().w(relative(0.8)).child(skeleton(
                                    eid("home-sk-t", s, i),
                                    None,
                                    14.0,
                                    cx,
                                )))
                                .child(div().w(relative(0.55)).child(skeleton(
                                    eid("home-sk-s", s, i),
                                    None,
                                    12.0,
                                    cx,
                                )))
                        })),
                )
        }))
        .into_any_element()
}

// -- shelves --------------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum SeeAll {
    None,
    /// The Albums page.
    Albums,
    /// The Albums page ordered by date added.
    RecentlyAdded,
    Artists,
}

struct Head {
    id: String,
    title: String,
    hint: Option<String>,
    see_all: SeeAll,
    /// The "shuffle picks" icon button.
    reroll: bool,
}

impl Head {
    fn new(id: impl Into<String>, title: String) -> Self {
        Self {
            id: id.into(),
            title,
            hint: None,
            see_all: SeeAll::None,
            reroll: false,
        }
    }
    fn hint(mut self, hint: String) -> Self {
        self.hint = Some(hint);
        self
    }
    fn see_all(mut self, see_all: SeeAll) -> Self {
        self.see_all = see_all;
        self
    }
    fn reroll(mut self) -> Self {
        self.reroll = true;
        self
    }
}

/// A text link ("See all", "Play all").
fn link(
    app: &AulosApp,
    id: impl Into<ElementId>,
    text: String,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let pal = app.pal;
    div()
        .id(id)
        .control(&pal, gpui::Role::Link)
        .aria_label(text.clone())
        .flex_none()
        .cursor_pointer()
        .text_size(dp(13.0))
        .text_color(pal.text_2)
        .hover_style(move |s| s.text_color(pal.text))
        .on_click(on_click)
        .child(text)
}

/// A titled, horizontally scrolling row of cards.
fn shelf(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    head: Head,
    cards: Vec<AnyElement>,
) -> AnyElement {
    let pal = app.pal;
    let handle = app
        .views
        .home
        .shelves
        .entry(head.id.clone())
        .or_default()
        .clone();
    let scroll = |dir: f32, handle: ScrollHandle| {
        move |_: &ClickEvent, _: &mut Window, cx: &mut gpui::App| {
            let offset = handle.offset();
            let view = f32::from(handle.bounds().size.width);
            let max = f32::from(handle.max_offset().x).abs();
            let x = (f32::from(offset.x) - dir * view * 0.8).clamp(-max, 0.0);
            handle.set_offset(point(px(x), offset.y));
            cx.refresh_windows();
        }
    };
    let mut header = div().flex().flex_row().items_center().gap(dp(4.0)).child(
        div()
            .truncate()
            .text_size(dp(17.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(pal.text)
            .child(head.title.clone()),
    );
    if let Some(hint) = head.hint.clone() {
        header = header.child(
            div()
                .truncate()
                .ml(dp(4.0))
                .text_size(dp(12.5))
                .text_color(pal.text_3)
                .child(hint),
        );
    }
    header = header.child(div().flex_1());
    let see_all = match head.see_all {
        SeeAll::None => None,
        kind => Some(link(
            app,
            eid("see-all", 0, 0),
            aulos_core::fl!("home-see-all"),
            cx.listener(move |app, _, _, cx| match kind {
                SeeAll::Artists => app.navigate(Route::Artists, cx),
                SeeAll::Albums | SeeAll::RecentlyAdded => {
                    if matches!(kind, SeeAll::RecentlyAdded) {
                        app.session.set_albums_sort(AlbumSort::RecentlyAdded);
                    }
                    app.navigate(Route::Albums, cx);
                }
                SeeAll::None => {}
            }),
        )),
    };
    if head.reroll {
        header = header.child(
            IconButton::new("home-reroll", Icon::Shuffle, pal.text_2, pal.hover)
                .size(26.0, 15.0)
                .tip(aulos_core::fl!("home-shuffle-picks"))
                .on_click(cx.listener(|app, _, _, cx| {
                    let effect = app.session.reroll_random_picks();
                    app.run(effect, cx);
                })),
        );
    }
    header = header
        .children(see_all.map(|l| div().mx(dp(4.0)).child(l)))
        // Touch scrolls the shelf by dragging it; the arrows are for a pointer.
        .children((!app.compact()).then(|| {
            div()
                .flex()
                .flex_row()
                .child(
                    IconButton::new("home-left", Icon::CaretLeft, pal.text_2, pal.hover)
                        .size(26.0, 14.0)
                        .tip(aulos_core::fl!("previous"))
                        .on_click(scroll(-1.0, handle.clone())),
                )
                .child(
                    IconButton::new("home-right", Icon::CaretRight, pal.text_2, pal.hover)
                        .size(26.0, 14.0)
                        .tip(aulos_core::fl!("next"))
                        .on_click(scroll(1.0, handle.clone())),
                )
        }));
    let id: SharedString = format!("shelf-{}", head.id).into();
    // Every shelf has the same "See all" and arrow ids: scope them to the shelf.
    let scope: SharedString = format!("shelf-box-{}", head.id).into();
    let wheel_scrolls = app.session.config.config.wheel_scrolls_home_rows;
    div()
        .id(scope)
        .flex()
        .flex_col()
        .gap(dp(8.0))
        .child(header)
        .child(
            div()
                .id(id)
                .flex()
                .flex_row()
                .gap(dp(CARD_GAP))
                .overflow_x_scroll()
                // gpui turns the vertical wheel into sideways scrolling on a row that only
                // scrolls sideways; restricted to its axis, the wheel scrolls the page instead.
                .when(!wheel_scrolls, |row| row.restrict_scroll_to_axis())
                .track_scroll(&handle)
                .children(cards),
        )
        .into_any_element()
}

fn album_cards(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    shelf: &str,
    albums: &[AlbumRef],
) -> Vec<AnyElement> {
    let n = shelf.len();
    albums
        .iter()
        .enumerate()
        .map(|(i, a)| album_card(app, cx, eid(&format!("album-{shelf}"), n, i), a, CARD))
        .collect()
}

/// The menu of library album `(artist, name)`; empty when it is not in the library.
fn album_menu_of(app: &AulosApp, artist: &str, name: &str) -> Menu {
    match app.session.library.find_album_exact(artist, name) {
        Some(idx) => menus::album_menu(app, &app.session.library.albums[idx]),
        None => Menu::default(),
    }
}

/// A shelf album card: cover, play disc, "…" menu, title and artist.
fn album_card(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    id: ElementId,
    a: &AlbumRef,
    width: f32,
) -> AnyElement {
    let pal = app.pal;
    let key = CoverArt::album_key(&a.artist, &a.name);
    let image = app.covers.thumb(&key, &app.session.library.covers, cx);
    let (artist, name) = (a.artist.clone(), a.name.clone());
    let play_key = key.clone();
    let open_key = key.clone();
    let art = cover(image, width, radius::MD, &key, pal)
        .child(cover_scrim("card", radius::MD))
        .child(
            play_disc(
                "play",
                "card",
                40.0,
                app.compact(),
                pal,
                cx.listener(move |app, _: &ClickEvent, _, cx| app.play_album(&play_key, 0, cx)),
            )
            .right(dp(10.0))
            .bottom(dp(10.0)),
        )
        .child({
            let (artist, name) = (artist.clone(), name.clone());
            more_trigger("more", "card", 22.0, cx, move |app| {
                album_menu_of(app, &artist, &name)
            })
        });
    let title = if a.name.trim().is_empty() {
        div()
            .text_color(pal.text_2)
            .child(aulos_core::fl!("unknown-album"))
    } else {
        div().text_color(pal.text).child(a.name.clone())
    };
    let (m_artist, m_name) = (artist.clone(), name.clone());
    div()
        .id(id)
        .control(&pal, gpui::Role::Link)
        .aria_label(format!("{}, {}", super::albums::album_title(&name), artist))
        .group("card")
        .flex()
        .flex_col()
        .flex_none()
        .w(dp(width))
        .cursor_pointer()
        .on_context_menu(cx.entity(), move |app, _| {
            album_menu_of(app, &m_artist, &m_name)
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            app.navigate(Route::Album(open_key.clone()), cx);
        }))
        .child(art)
        .child(
            title
                .mt(dp(8.0))
                .h(dp(18.0))
                .truncate()
                .text_size(dp(13.5))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            artist_line(app, cx, &artist, String::new())
                .h(dp(16.0))
                .text_size(dp(12.5))
                .text_color(pal.text_2),
        )
        .into_any_element()
}

/// A round artist card. `discover` is a suggestion outside the library: it opens a web page
/// (`url`, site label) instead of the artist page and has no play or menu controls.
fn artist_card(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    id: ElementId,
    name: &str,
    sub: &str,
    discover: Option<(String, &'static str)>,
    asks: &mut Vec<(String, bool)>,
) -> AnyElement {
    let pal = app.pal;
    let library = discover.is_none();
    if app.covers.photo(name).is_none() && app.views.home.asked.insert(name.to_owned()) {
        asks.push((name.to_owned(), library));
    }
    let mut art = div()
        .relative()
        .flex_none()
        .size(dp(CARD))
        .child(avatar(app, name, CARD));
    if library {
        let play_name = name.to_owned();
        let more_name = name.to_owned();
        art = art
            .child(cover_scrim("card", CARD / 2.0))
            .child(
                play_disc(
                    "play",
                    "card",
                    40.0,
                    app.compact(),
                    pal,
                    cx.listener(move |app, _: &ClickEvent, _, cx| {
                        let tracks = artist_tracks(&app.session.library.albums, &play_name);
                        if !tracks.is_empty() {
                            let update = app.session.play_tracks(tracks, 0);
                            app.run(update, cx);
                        }
                    }),
                )
                .right(dp(6.0))
                .bottom(dp(6.0)),
            )
            .child(
                more_trigger("more", "card", 18.0, cx, move |app| {
                    menus::artist_menu(app, &more_name)
                })
                .top(dp(14.0))
                .right(dp(14.0)),
            );
    }
    let text = div()
        .flex()
        .flex_col()
        .child(
            div()
                .mt(dp(8.0))
                .h(dp(18.0))
                .truncate()
                .text_size(dp(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(name.to_owned()),
        )
        .child(
            div()
                .h(dp(16.0))
                .truncate()
                .text_size(dp(12.5))
                .text_color(pal.text_2)
                .child(sub.to_owned()),
        );
    let card = div()
        .id(id)
        .control(&pal, gpui::Role::Link)
        .aria_label(name.to_owned())
        .group("card")
        .flex()
        .flex_col()
        .flex_none()
        .w(dp(CARD))
        .cursor_pointer()
        .child(art)
        .child(text);
    match discover {
        None => {
            let open = name.to_owned();
            let menu = name.to_owned();
            card.on_context_menu(cx.entity(), move |app, _| menus::artist_menu(app, &menu))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.navigate(Route::Artist(open.clone()), cx);
                }))
                .into_any_element()
        }
        Some((url, site)) => card
            .tooltip(tip(aulos_core::fl!(
                "home-open-on-site",
                name = name,
                site = site
            )))
            .on_click(cx.listener(move |app, _, _, cx| {
                if !url_has_scheme(&url, "https") {
                    app.toast_error(aulos_core::fl!("home-link-not-https"), cx);
                } else if let Err(error) = aulos_core::desktop::browser::open_in_browser(&url) {
                    app.toast_error(error, cx);
                }
            }))
            .into_any_element(),
    }
}

/// Whether `url` starts with `scheme://`, whatever the case of the scheme.
pub(super) fn url_has_scheme(url: &str, scheme: &str) -> bool {
    url.split_once("://")
        .is_some_and(|(head, _)| head.eq_ignore_ascii_case(scheme))
}

// -- favourites and decades -----------------------------------------------------------------

/// Favourites of the month and the decade tiles: side by side when there is room (each at least
/// 300 dp wide), stacked otherwise.
fn favourites_and_decades(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    data: &HomeData,
) -> AnyElement {
    const COLUMN_GAP: f32 = 32.0;
    let favourites = !data.favourites.is_empty();
    let decades = !data.decades.is_empty();
    let width = content_width(app);
    if favourites && decades && width >= 2.0 * 300.0 + COLUMN_GAP {
        let col = (width - COLUMN_GAP) / 2.0;
        return div()
            .flex()
            .flex_row()
            .gap(dp(COLUMN_GAP))
            .child(
                div()
                    .w(dp(col))
                    .flex_none()
                    .child(favourites_list(app, cx, data, col)),
            )
            .child(
                div()
                    .w(dp(col))
                    .flex_none()
                    .child(decade_tiles(app, cx, &data.decades, col)),
            )
            .into_any_element();
    }
    let mut column = div().flex().flex_col().gap(dp(SECTION_GAP));
    if favourites {
        column = column.child(favourites_list(app, cx, data, width));
    }
    if decades {
        column = column.child(decade_tiles(app, cx, &data.decades, width));
    }
    column.into_any_element()
}

fn month_name(month: u32) -> String {
    match month {
        1 => aulos_core::fl!("home-month-1"),
        2 => aulos_core::fl!("home-month-2"),
        3 => aulos_core::fl!("home-month-3"),
        4 => aulos_core::fl!("home-month-4"),
        5 => aulos_core::fl!("home-month-5"),
        6 => aulos_core::fl!("home-month-6"),
        7 => aulos_core::fl!("home-month-7"),
        8 => aulos_core::fl!("home-month-8"),
        9 => aulos_core::fl!("home-month-9"),
        10 => aulos_core::fl!("home-month-10"),
        11 => aulos_core::fl!("home-month-11"),
        _ => aulos_core::fl!("home-month-12"),
    }
}

/// "Favourites of October · 12 songs · Play all" over a grid of 48 dp rows (36 dp cover, title,
/// artist), as many 200 dp+ columns as fit.
fn favourites_list(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    data: &HomeData,
    width: f32,
) -> AnyElement {
    const ROW_H: f32 = 48.0;
    const COL_GAP: f32 = 16.0;
    let pal = app.pal;
    let title = if data.favourites_this_month {
        aulos_core::fl!(
            "home-favourites-of-month",
            month = month_name(chrono::Local::now().month())
        )
    } else {
        aulos_core::fl!("home-favourites")
    };
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .child(
            div()
                .text_size(dp(17.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(title),
        )
        .child(
            div()
                .text_size(dp(13.0))
                .text_color(pal.text_3)
                .child(aulos_core::fl!(
                    "home-song-count",
                    count = i64::from(data.favourites_total)
                )),
        )
        .child(div().flex_1())
        .child(link(
            app,
            "fav-play-all",
            aulos_core::fl!("play-all"),
            cx.listener(|app, _, _, cx| play_favourites(app, 0, cx)),
        ));
    let cols = (((width + COL_GAP) / (200.0 + COL_GAP)).floor() as usize).max(1);
    let col_w = (width - COL_GAP * (cols as f32 - 1.0)) / cols as f32;
    let mut grid = div().flex().flex_row().flex_wrap().gap_x(dp(COL_GAP));
    for (i, track) in data.favourites.iter().enumerate() {
        let key = track.cover_key();
        let image = app.covers.thumb(&key, &app.session.library.covers, cx);
        let menu_track = std::sync::Arc::new(track.clone());
        grid = grid.child(
            div()
                .id(eid("favourite", 0, i))
                .control(&pal, gpui::Role::Button)
                .aria_label(track.title.clone())
                .flex()
                .flex_row()
                .items_center()
                .flex_none()
                .w(dp(col_w))
                .h(dp(ROW_H))
                .px(dp(6.0))
                .gap(dp(10.0))
                .rounded(dp(radius::SM))
                .cursor_pointer()
                .hover_style(move |s| s.bg(pal.text.opacity(0.06)))
                .on_context_menu(cx.entity(), move |app, _| {
                    menus::track_menu(app, &menu_track, None)
                })
                .on_click(cx.listener(move |app, _, _, cx| play_favourites(app, i, cx)))
                .child(cover(image, 36.0, radius::XS, &key, pal))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .h(dp(17.0))
                                .truncate()
                                .text_size(dp(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text)
                                .child(track.title.clone()),
                        )
                        .child(
                            div()
                                .h(dp(15.0))
                                .truncate()
                                .text_size(dp(12.0))
                                .text_color(pal.text_2)
                                .child(track.artist.clone()),
                        ),
                ),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(dp(8.0))
        .child(header)
        .child(grid)
        .into_any_element()
}

fn play_favourites(app: &mut AulosApp, start: usize, cx: &mut Context<AulosApp>) {
    let tracks = app
        .session
        .home
        .data
        .as_ref()
        .map(|d| d.favourites.clone())
        .unwrap_or_default();
    if start < tracks.len() {
        let update = app.session.play_tracks(tracks, start);
        app.run(update, cx);
    }
}

/// The "Decades" heading over a three-column grid of 64 dp tiles.
fn decade_tiles(
    app: &AulosApp,
    cx: &mut Context<AulosApp>,
    decades: &[DecadeCount],
    width: f32,
) -> AnyElement {
    let tile_w = ((width - 16.0) / 3.0).floor();
    let pal = app.pal;
    let white = gpui::rgb(0xFFFFFF);
    let mut grid = div().flex().flex_col().gap(dp(8.0));
    for (r, row) in decades.chunks(3).enumerate() {
        let mut line = div().flex().flex_row().gap(dp(8.0));
        for (c, d) in row.iter().enumerate() {
            let label = decade_label(d.decade);
            let (from, to) = seed_colors(&label);
            let decade = d.decade;
            line = line.child(
                div()
                    .id(eid("decade", r, c))
                    .control(&pal, gpui::Role::Button)
                    .aria_label(label.clone())
                    .relative()
                    .flex_none()
                    .w(dp(tile_w))
                    .h(dp(64.0))
                    .rounded(dp(radius::MD))
                    .overflow_hidden()
                    .cursor_pointer()
                    .bg(diagonal(from, to))
                    .hover_style(|s| s.opacity(0.92))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let effect = app.session.open_decade(decade);
                        app.run(effect, cx);
                    }))
                    .child(
                        div()
                            .absolute()
                            .left(dp(12.0))
                            .bottom(dp(9.0))
                            .right(dp(12.0))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .h(dp(19.0))
                                    .truncate()
                                    .text_size(dp(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(white)
                                    .child(label),
                            )
                            .child(
                                div()
                                    .h(dp(15.0))
                                    .truncate()
                                    .text_size(dp(11.5))
                                    .text_color(white.opacity(0.88))
                                    .child(aulos_core::fl!(
                                        "home-decade-albums",
                                        count = i64::from(d.albums)
                                    )),
                            ),
                    ),
            );
        }
        grid = grid.child(line);
    }
    div()
        .flex()
        .flex_col()
        .gap(dp(10.0))
        .child(
            div()
                .text_size(dp(17.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(aulos_core::fl!("home-decades")),
        )
        .child(grid)
        .into_any_element()
}

/// The album grid of the open decade, with Back and Shuffle play.
fn decade_page(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let pad = app.page_pad();
    let Some(view) = &app.session.home.decade else {
        return div().into_any_element();
    };
    let decade = view.decade;
    let loaded = view.albums.as_ref().map(Vec::len);
    let enabled = loaded.is_some_and(|n| n > 0);
    let mut title = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(10.0))
        .child(
            IconButton::new("decade-back", Icon::ArrowLeft, pal.text, pal.hover)
                .size(30.0, 16.0)
                .tip(aulos_core::fl!("home-back"))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.session.home.decade = None;
                    cx.notify();
                })),
        )
        .child(
            div()
                .text_size(dp(26.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(aulos_core::fl!("home-decade-title", decade = decade)),
        );
    if let Some(n) = loaded {
        title = title.child(
            div()
                .figures(app.compact())
                .text_size(dp(13.0))
                .text_color(pal.text_3)
                .child(n.to_string()),
        );
    }
    let head = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .flex_none()
        .px(dp(pad))
        .pt(dp(4.0))
        .pb(dp(12.0))
        .child(title)
        .child(
            Pill::new(
                "decade-shuffle",
                aulos_core::fl!("home-decade-play"),
                PillKind::Accent,
            )
            .icon(Icon::Shuffle)
            .height(32.0)
            .enabled(enabled)
            .on_click(cx.listener(|app, _, _, cx| {
                let tracks = app.session.decade_tracks();
                play_shuffled(app, tracks, cx);
            })),
        );
    let width = content_width(app);
    let body: AnyElement = match loaded {
        None => {
            let cols = (((width + CARD_GAP) / (CARD + CARD_GAP)).floor() as usize).max(1);
            div()
                .flex()
                .flex_row()
                .gap(dp(CARD_GAP))
                .px(dp(pad))
                .children((0..cols).map(|i| {
                    div().w(dp(CARD)).flex_none().child(skeleton(
                        eid("decade-sk", 0, i),
                        None,
                        CARD,
                        cx,
                    ))
                }))
                .into_any_element()
        }
        Some(0) => EmptyState::new(
            Icon::VinylRecord,
            aulos_core::fl!("home-decade-empty-title"),
            aulos_core::fl!("home-decade-empty-hint"),
        )
        .into_any_element(),
        Some(count) => {
            let cols = (((width + CARD_GAP) / (CARD + CARD_GAP)).floor() as usize).max(1);
            let cw = ((width - CARD_GAP * (cols as f32 - 1.0)) / cols as f32)
                .floor()
                .max(80.0);
            let row_h = cw + CARD_TEXT + 24.0;
            uniform_list(
                "decade-grid",
                count.div_ceil(cols),
                cx.processor(move |app, range: Range<usize>, _window, cx| {
                    range
                        .map(|r| {
                            let albums: Vec<AlbumRef> = app
                                .session
                                .home
                                .decade
                                .as_ref()
                                .and_then(|v| v.albums.as_ref())
                                .map(|a| a.iter().skip(r * cols).take(cols).cloned().collect())
                                .unwrap_or_default();
                            let mut line = div()
                                .flex()
                                .flex_row()
                                .flex_none()
                                .gap(dp(CARD_GAP))
                                .h(dp(row_h));
                            for (i, a) in albums.iter().enumerate() {
                                line = line.child(album_card(
                                    app,
                                    cx,
                                    eid("decade-album", r, i),
                                    a,
                                    cw,
                                ));
                            }
                            line
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&app.views.home.decade_scroll)
            .size_full()
            .px(dp(pad))
            .into_any_element()
        }
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(head)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}
