//! Navigation: the route, back/forward history, the search query, the full-window visualizer.

use std::sync::Arc;

use gpui::{Context, Window};

use crate::app::AulosApp;
use crate::overlay::Sheet;
use crate::route::Route;
use crate::views;

impl AulosApp {
    /// Goes to `route`, pushing it on the history (a repeat of the current page is ignored).
    pub fn navigate(&mut self, route: Route, cx: &mut Context<Self>) {
        if self.history.push(route.clone()) {
            self.enter(route, cx);
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.history.can_go_back()
    }

    pub fn can_go_forward(&self) -> bool {
        self.history.can_go_forward()
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(route) = self.history.back().cloned() {
            self.enter(route, cx);
        }
    }

    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(route) = self.history.forward().cloned() {
            self.enter(route, cx);
        }
    }

    /// Makes `route` current: remembers it for the next launch and lets its page prepare.
    pub(crate) fn enter(&mut self, route: Route, cx: &mut Context<Self>) {
        self.close_menu(cx);
        if self.visualizer_open {
            self.set_visualizer(false, cx);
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
    /// has no results of its own.
    pub(crate) fn search_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.search.text(cx);
        if query == self.session.library.search_query() {
            return;
        }
        let effect = self.session.set_search_query(query.clone());
        self.run(effect, cx);
        if !query.trim().is_empty() && matches!(self.route, Route::Home | Route::Folders) {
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
        self.search.focus(window, cx);
    }

    // -- visualizer ----------------------------------------------------------------------

    /// Opens or closes the full-window visualizer. Opening starts the capture the renderer
    /// reads; closing stops it and keeps the user's preset choices.
    pub fn set_visualizer(&mut self, open: bool, cx: &mut Context<Self>) {
        if open == self.visualizer_open || (open && !crate::viz::SUPPORTED) {
            return;
        }
        self.visualizer_open = open;
        if open {
            self.close_menu(cx);
            let pcm = Arc::clone(&self.session.playback.pcm_buffer);
            self.session.set_visualizer_capture(true);
            self.visualizer.update(cx, |v, _| v.open(pcm));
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

    /// The sheet that is open on this layout, if any.
    pub fn open_sheet_kind(&self) -> Option<Sheet> {
        self.sheet
    }
}
