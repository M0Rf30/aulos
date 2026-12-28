//! Views: the window chrome plus one module per page / sheet / overlay.
//!
//! # The page convention
//!
//! Every page module (`home`, `albums`, `artists`, `songs`, `genres`, `folders`, `playlists`,
//! `podcasts`, `radio`, `tagger`, `converter`, `settings`) exposes the same four items:
//!
//! ```ignore
//! /// UI-only state (scroll offsets, the open dialog, a selected row). Never session data.
//! /// It is a field of [`State`] and reachable as `app.views.<page>`.
//! #[derive(Default)]
//! pub struct State { .. }
//!
//! /// The route was entered (not called again while the page stays open): start the loading
//! /// the page needs, reset its state.
//! pub fn enter(app: &mut AulosApp, cx: &mut Context<AulosApp>);
//!
//! /// Draws the page into the area under the toolbar. Runs on every frame of the window.
//! pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement;
//!
//! /// Up / Down / Enter, when no text field has focus (see [`PageKey`]).
//! pub fn on_key(app: &mut AulosApp, key: PageKey, cx: &mut Context<AulosApp>);
//! ```
//!
//! Sheets (`queue`, `properties`) have a `render` that draws the sheet body including
//! `chrome::sheet_header`. Overlays (`overlays`, `menus`, `toasts`) are the shared layers. A page
//! that serves several routes (`albums` also draws `Route::Album(key)`) reads `app.route`.
//!
//! The dispatch lives here: [`enter`], [`render_page`] and [`on_key`]. Nothing outside the page's
//! own module should need to change when a page is added.

pub mod albums;
pub mod artists;
pub mod chrome;
pub mod converter;
pub mod expanded;
pub mod folders;
pub mod genres;
pub mod home;
pub mod library;
pub mod menus;
pub mod mini;
pub mod now_bar;
pub mod overlays;
pub mod playlists;
pub mod podcasts;
pub mod properties;
pub mod queue;
pub mod radio;
pub mod search;
pub mod selection;
pub mod settings;
pub mod sidebar;
pub mod songs;
pub mod source_dialogs;
pub mod sources;
pub mod tabbar;
pub mod tagger;
pub mod toasts;
pub mod toolbar;
pub mod visualizer;
pub mod zoom;

use gpui::{AnyElement, Context, IntoElement, Window};

use crate::app::AulosApp;
use crate::overlay::Sheet;
use crate::route::Route;
use crate::theme::size;

/// A key a page may handle (arrows and Enter), delivered while no text field has focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageKey {
    Up,
    Down,
    Confirm,
}

/// UI-only state of every view.
#[derive(Default)]
pub struct State {
    pub home: home::State,
    pub library: library::State,
    pub search: search::State,
    pub albums: albums::State,
    pub artists: artists::State,
    pub songs: songs::State,
    /// The rows picked in the current library list (cleared when the page changes).
    pub selection: selection::Selection,
    pub genres: genres::State,
    pub folders: folders::State,
    pub playlists: playlists::State,
    pub podcasts: podcasts::State,
    pub radio: radio::State,
    pub tagger: tagger::State,
    pub converter: converter::State,
    pub settings: settings::State,
    pub queue: queue::State,
    pub expanded: expanded::State,
    pub mini: mini::State,
    pub chrome: chrome::State,
    pub sidebar: sidebar::State,
    pub overlays: overlays::State,
    pub menus: menus::State,
}

/// Where a desktop side sheet (queue, properties) sits: `(width, top, bottom)` in dp from the
/// window's edges. It floats at the right edge between the toolbar and the now bar (the
/// properties sheet leaves a small gap under the toolbar). Compact widths use a modal bottom
/// sheet instead (`widgets::sheet`).
pub fn sheet_extent(app: &AulosApp, sheet: Sheet) -> (f32, f32, f32) {
    let gap = match sheet {
        Sheet::Queue => 0.0,
        Sheet::Properties => 8.0,
    };
    (
        if app.narrow() { 340.0 } else { 360.0 },
        size::TOOLBAR + gap,
        size::NOW_BAR + 8.0,
    )
}

/// Starts whatever loading the page of `route` needs.
pub fn enter(app: &mut AulosApp, route: &Route, cx: &mut Context<AulosApp>) {
    app.views.selection.clear();
    match route {
        Route::Home => home::enter(app, cx),
        Route::Albums | Route::Album(_) => albums::enter(app, cx),
        Route::Artists | Route::Artist(_) => artists::enter(app, cx),
        Route::Songs => songs::enter(app, cx),
        Route::Genres | Route::Genre(_) => genres::enter(app, cx),
        Route::Folders => folders::enter(app, cx),
        Route::Playlists => playlists::enter(app, cx),
        Route::Podcasts => podcasts::enter(app, cx),
        Route::Radio => radio::enter(app, cx),
        Route::Search => search::enter(app, cx),
        Route::Tagger => tagger::enter(app, cx),
        Route::Converter => converter::enter(app, cx),
        Route::Settings => settings::enter(app, cx),
    }
}

/// Up / Down / Enter for the page of the current route.
pub fn on_key(app: &mut AulosApp, key: PageKey, cx: &mut Context<AulosApp>) {
    match app.route.clone() {
        Route::Home => home::on_key(app, key, cx),
        Route::Albums | Route::Album(_) => albums::on_key(app, key, cx),
        Route::Artists | Route::Artist(_) => artists::on_key(app, key, cx),
        Route::Songs => songs::on_key(app, key, cx),
        Route::Genres | Route::Genre(_) => genres::on_key(app, key, cx),
        Route::Folders => folders::on_key(app, key, cx),
        Route::Playlists => playlists::on_key(app, key, cx),
        Route::Podcasts => podcasts::on_key(app, key, cx),
        Route::Radio => radio::on_key(app, key, cx),
        Route::Search => {}
        Route::Tagger => tagger::on_key(app, key, cx),
        Route::Converter => converter::on_key(app, key, cx),
        Route::Settings => settings::on_key(app, key, cx),
    }
}

/// Whether the page shows a level of its own that Back leaves before the history does.
pub fn can_step_back(app: &AulosApp) -> bool {
    match app.route {
        Route::Home => app.session.home.decade.is_some(),
        Route::Folders => folders::can_step_back(app),
        Route::Playlists => playlists::can_step_back(app),
        _ => false,
    }
}

/// Leaves that level; false when there is none.
pub fn step_back(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> bool {
    let stepped = match app.route {
        Route::Home => app.session.home.decade.take().is_some(),
        Route::Folders => folders::step_back(app),
        Route::Playlists => playlists::step_back(app),
        _ => false,
    };
    if stepped {
        cx.notify();
    }
    stepped
}

/// Ctrl+A: picks every row of the library list on screen (songs, folders, playlists, album and
/// genre detail).
pub fn select_all(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let tracks: Vec<std::sync::Arc<aulos_core::library::Track>> = match &app.route {
        Route::Songs => app.session.library.visible_tracks().to_vec(),
        Route::Album(key) => app
            .session
            .library
            .albums
            .iter()
            .find(|a| &a.cover_key == key)
            .map(|a| a.tracks.clone())
            .unwrap_or_default(),
        Route::Genre(_) => genres::picked_rows(app),
        Route::Folders => folders::shown_rows(app),
        Route::Playlists => playlists::shown_rows(app),
        _ => return,
    };
    app.views
        .selection
        .select_all(tracks.len(), |i| tracks.get(i).cloned());
    cx.notify();
}

/// A library page of an unreachable source has nothing to show: the source's card replaces it.
/// Playlists keep their own list when they have one.
fn source_card(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> Option<AnyElement> {
    let playlists = &app.session.playlists;
    let library_page = match app.route {
        Route::Albums
        | Route::Album(_)
        | Route::Artists
        | Route::Artist(_)
        | Route::Songs
        | Route::Genres
        | Route::Genre(_)
        | Route::Folders => true,
        Route::Playlists => playlists.playlists.is_empty() && playlists.smart_playlists.is_empty(),
        _ => false,
    };
    let source = library_page
        .then(|| sources::offline_source(&app.session))
        .flatten()?;
    Some(sources::unavailable_card(app, &source, cx).into_any_element())
}

/// Draws the page of the current route.
pub fn render_page(
    app: &mut AulosApp,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    if let Some(card) = source_card(app, cx) {
        return card;
    }
    match app.route.clone() {
        Route::Home => home::render(app, window, cx),
        Route::Albums | Route::Album(_) => albums::render(app, window, cx),
        Route::Artists | Route::Artist(_) => artists::render(app, window, cx),
        Route::Songs => songs::render(app, window, cx),
        Route::Genres | Route::Genre(_) => genres::render(app, window, cx),
        Route::Folders => folders::render(app, window, cx),
        Route::Playlists => playlists::render(app, window, cx),
        Route::Podcasts => podcasts::render(app, window, cx),
        Route::Radio => radio::render(app, window, cx),
        Route::Search => search::render(app, window, cx),
        Route::Tagger => tagger::render(app, window, cx),
        Route::Converter => converter::render(app, window, cx),
        Route::Settings => settings::render(app, window, cx),
    }
}
