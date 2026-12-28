//! Navigation: the route, back/forward history, the search query, the full-window visualizer.

use std::sync::Arc;

use aulos_core::library::Track;
use gpui::{Context, Window};

use crate::app::AulosApp;
use crate::route::{Route, Tab};
use crate::views;

impl AulosApp {
    /// Goes to `route`, pushing it on the history. A repeat of the current page only uncovers it.
    pub fn navigate(&mut self, route: Route, cx: &mut Context<Self>) {
        // On phones the queue and the properties cover the page.
        if self.compact() {
            self.close_sheet(cx);
        }
        if self.history.push(route.clone()) {
            self.enter(route, cx);
        } else {
            self.reveal_page(cx);
        }
    }

    /// The page of the artist of `track`; `None` when the library has no such artist (radio,
    /// podcasts, a file played from outside it).
    pub fn artist_route(&self, track: &Track) -> Option<Route> {
        let library = &self.session.library;
        let find = |name: &str| {
            (!name.trim().is_empty())
                .then(|| library.find_artist(name))
                .flatten()
        };
        let index = find(&track.artist).or_else(|| find(track.grouping_artist()))?;
        Some(Route::Artist(library.artists[index].name.clone()))
    }

    /// The page of the album of `track`; `None` when it is not in the library.
    pub fn album_route(&self, track: &Track) -> Option<Route> {
        if track.album.trim().is_empty() {
            return None;
        }
        let library = &self.session.library;
        let index = library.find_album(track.grouping_artist(), &track.album)?;
        Some(Route::Album(library.albums[index].cover_key.clone()))
    }

    /// A click on the artist of `track` in a list. Rows do not look the artist up on every
    /// frame, so one that has no page says so here.
    pub fn open_artist_of(&mut self, track: &Track, cx: &mut Context<Self>) {
        match self.artist_route(track) {
            Some(route) => self.navigate(route, cx),
            None => self.toast_error(
                aulos_core::fl!("menus-no-tracks-for", name = track.artist.as_str()),
                cx,
            ),
        }
    }

    /// A click on the album of `track` in a list.
    pub fn open_album_of(&mut self, track: &Track, cx: &mut Context<Self>) {
        match self.album_route(track) {
            Some(route) => self.navigate(route, cx),
            None => self.toast_error(
                aulos_core::fl!("menus-album-not-in-library", album = track.album.as_str()),
                cx,
            ),
        }
    }

    /// Phone tab bar: opens a destination (Library opens the chip used last).
    pub fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        let route = match tab {
            Tab::Home => Route::Home,
            Tab::Library => self.views.library.chip(self),
            Tab::Search => Route::Search,
            Tab::Playlists => Route::Playlists,
        };
        if self.route.tab() == Some(tab) && !self.route.is_detail() {
            return;
        }
        self.navigate(route, cx);
    }

    /// Library hub: switches the chip without adding a history step.
    pub fn select_library_chip(&mut self, route: Route, cx: &mut Context<Self>) {
        if self.route == route {
            return;
        }
        self.history.replace(route.clone());
        self.enter(route, cx);
    }

    pub fn can_go_back(&self) -> bool {
        if self.settings_section_open() || self.podcast_detail_open() || views::can_step_back(self)
        {
            return true;
        }
        self.history.can_go_back()
    }

    pub fn can_go_forward(&self) -> bool {
        self.history.can_go_forward()
    }

    /// A phone's open settings section: back returns to the section list first.
    fn settings_section_open(&self) -> bool {
        self.compact() && self.route == Route::Settings && self.views.settings.open
    }

    /// A phone's open podcast show: back returns to the list of shows first.
    fn podcast_detail_open(&self) -> bool {
        self.compact() && self.route == Route::Podcasts && views::podcasts::detail_open(self)
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        // What covers the page goes first (the mouse's back button, Alt+Left).
        if self.views.expanded.open || self.visualizer_open {
            self.reveal_page(cx);
            return;
        }
        if self.podcast_detail_open() {
            views::podcasts::close_detail(self, cx);
            return;
        }
        if self.settings_section_open() {
            self.views.settings.open = false;
            cx.notify();
            return;
        }
        if views::step_back(self, cx) {
            return;
        }
        if let Some(route) = self.history.back().cloned() {
            self.enter(route, cx);
        }
    }

    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        self.reveal_page(cx);
        if let Some(route) = self.history.forward().cloned() {
            self.enter(route, cx);
        }
    }

    /// Closes what covers the page: the visualizer and the expanded view.
    pub(crate) fn reveal_page(&mut self, cx: &mut Context<Self>) {
        self.set_visualizer(false, cx);
        if self.views.expanded.open {
            self.set_expanded(false, cx);
        }
    }

    /// Makes `route` current: remembers it for the next launch and lets its page prepare.
    pub(crate) fn enter(&mut self, route: Route, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.reveal_page(cx);
        if route.tab() == Some(Tab::Library) && !route.is_detail() {
            self.views.library.last = Some(route.clone());
        }
        self.route = route.clone();
        let key = route.key();
        if self.session.config.config.last_view != key {
            self.session.config.config.last_view = key.to_owned();
            self.session.config.save();
        }
        views::enter(self, &route, cx);
        cx.notify();
    }

    // -- search --------------------------------------------------------------------------

    /// The search box changed: filters the library, and shows Songs when typing on a page that
    /// does not filter itself.
    pub(crate) fn search_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.search.text(cx);
        if query == self.session.library.search_query() {
            return;
        }
        let effect = self.session.set_search_query(query.clone());
        self.run(effect, cx);
        if !query.trim().is_empty()
            && !self.compact()
            && !matches!(
                self.route,
                Route::Albums
                    | Route::Artists
                    | Route::Genres
                    | Route::Songs
                    | Route::Playlists
                    | Route::Search
            )
        {
            self.navigate(Route::Songs, cx);
        }
    }

    /// Empties the search box and the library query behind it.
    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.clear(cx);
        self.session.clear_search();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Focuses the search box (`/`, Ctrl+F).
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_page(cx);
        // Phones only have the field on the Search page.
        if self.compact() {
            self.close_sheet(cx);
            self.navigate(Route::Search, cx);
        }
        self.search.focus(window, cx);
    }

    // -- visualizer ----------------------------------------------------------------------

    /// Opens or closes the full-window visualizer. Opening starts the capture the renderer
    /// reads; closing stops it and keeps the user's preset choices.
    pub fn set_visualizer(&mut self, open: bool, cx: &mut Context<Self>) {
        if open == self.visualizer_open || (open && !crate::viz::supported()) {
            return;
        }
        self.visualizer_open = open;
        if open {
            self.close_menu(cx);
            let pcm = Arc::clone(&self.session.playback.pcm_buffer);
            self.session.set_visualizer_capture(true);
            self.visualizer.update(cx, |v, _| v.open(pcm));
            // Nothing to show: fetch the default pack (a no-op when the user has presets of
            // their own or packs installed).
            #[cfg(not(target_arch = "wasm32"))]
            if self.visualizer.read(cx).preset_count() == 0 {
                crate::packs::ensure_defaults(self, cx);
            }
        } else {
            self.session.set_visualizer_capture(false);
            let settings = self.visualizer.update(cx, |v, _| v.close());
            self.session.set_visualizer_prefs(
                settings.locked,
                settings.sensitivity,
                settings.preset.as_deref(),
            );
        }
        cx.notify();
    }

    // -- layout --------------------------------------------------------------------------

    /// Horizontal page padding of the current layout (32 dp wide, 24 narrow, 16 on phones).
    pub fn page_pad(&self) -> f32 {
        use crate::theme::{WidthClass, sp};
        match self.class {
            WidthClass::Compact => sp::S7,
            WidthClass::Medium => sp::S9,
            WidthClass::Expanded => sp::S10,
        }
    }

    /// The window is narrower than the desktop layout (rail, trimmed panes).
    pub fn narrow(&self) -> bool {
        self.class != crate::theme::WidthClass::Expanded
    }

    pub fn compact(&self) -> bool {
        self.class.is_compact()
    }

    /// Toggles the sidebar between full and rail.
    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        cx.notify();
    }
}
