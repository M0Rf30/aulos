//! The phone layout's Library hub: one destination whose chip row (Albums, Artists, Songs,
//! Genres, Folders) switches between the library pages, remembering the last one.

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div,
};

use crate::app::AulosApp;
use crate::route::{LIBRARY_HUB, Route, Tab};
use crate::theme::dp;
use crate::widgets::Chip;

/// UI-only state of the hub.
#[derive(Default)]
pub struct State {
    /// The chip shown last (a list route, never a detail page).
    pub last: Option<Route>,
    scroll: gpui::ScrollHandle,
    /// The chip the row was last scrolled to.
    scrolled_to: Option<Route>,
}

impl State {
    /// The page the Library tab opens: the chip used last, else the one saved as the last
    /// view, else Albums.
    pub fn chip(&self, app: &AulosApp) -> Route {
        self.last
            .clone()
            .or_else(|| {
                Route::from_key(&app.session.config.config.last_view)
                    .filter(|r| r.tab() == Some(Tab::Library))
            })
            .unwrap_or(Route::Albums)
    }
}

/// Whether the hub's chip row (and the Library title) belongs on the current page.
pub fn shows_chips(app: &AulosApp) -> bool {
    app.compact() && app.route.tab() == Some(Tab::Library) && !app.route.is_detail()
}

/// The scrolling chip row under the toolbar.
pub fn chips(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    // A chip picked from elsewhere (the tab bar, a deep link) scrolls into view.
    if app.views.library.scrolled_to.as_ref() != Some(&app.route) {
        app.views.library.scrolled_to = Some(app.route.clone());
        if let Some(at) = LIBRARY_HUB.iter().position(|r| *r == app.route) {
            app.views.library.scroll.scroll_to_item(at);
        }
    }
    let mut row = div()
        .id("library-chips")
        .track_scroll(&app.views.library.scroll)
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(8.0))
        .w_full()
        .overflow_x_scroll()
        .px(dp(app.page_pad()));
    for (i, route) in LIBRARY_HUB.iter().enumerate() {
        let selected = app.route == *route;
        let target = route.clone();
        row = row.child(
            Chip::new(("library-chip", i), route.label(), selected).on_click(cx.listener(
                move |app, _, _, cx| {
                    app.select_library_chip(target.clone(), cx);
                },
            )),
        );
    }
    row.into_any_element()
}
