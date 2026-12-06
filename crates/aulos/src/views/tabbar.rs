//! The compact layout's bottom tab bar (port of `crates/aulos/src/views/tabbar.rs`): four
//! destinations and a "More" menu that holds every other page.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div,
};

use crate::app::AulosApp;
use crate::overlay::{Menu, MenuAnchor};
use crate::route::{LIBRARY, LISTEN, Route};
use crate::theme::{dp, size};
use crate::widgets::{AnchorProbe, Icon, icon};

/// The pinned tabs: Home, Albums, Artists, Songs.
const PINNED: usize = 4;

/// Pages behind "More", in order.
fn more_routes(converter: bool) -> Vec<Route> {
    let mut routes: Vec<Route> = LIBRARY[PINNED..].to_vec();
    routes.extend(LISTEN.iter().cloned());
    routes.push(Route::Tagger);
    if converter {
        routes.push(Route::Converter);
    }
    routes.push(Route::Settings);
    routes
}

pub fn render(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let accent = app.accent;
    let current = app.route.root();
    let cell = |selected: bool| {
        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(dp(2.0))
            .cursor_pointer()
            .text_color(if selected { accent.text } else { pal.text_3 })
    };
    let mut bar = div()
        .flex()
        .flex_row()
        .flex_none()
        .w_full()
        .h(dp(size::TAB_BAR))
        .bg(pal.bg_bar)
        .border_t_1()
        .border_color(pal.stroke);
    for (i, route) in LIBRARY[..PINNED].iter().enumerate() {
        let selected = current == *route;
        let color = if selected { accent.text } else { pal.text_3 };
        let target = route.clone();
        bar = bar.child(
            cell(selected)
                .id(("tab", i))
                .on_click(cx.listener(move |app, _, _, cx| app.navigate(target.clone(), cx)))
                .child(icon(route.icon(), 22.0, selected, color))
                .child(
                    div()
                        .text_size(dp(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .child(route.label()),
                ),
        );
    }

    let converter = app.session.config.config.experimental_converter;
    let in_more = !LIBRARY[..PINNED].contains(&current);
    let color = if in_more { accent.text } else { pal.text_3 };
    let probe = AnchorProbe::new();
    let more = {
        let probe = probe.clone();
        cell(in_more)
            .id("tab-more")
            .relative()
            .child(probe.element())
            .on_click(cx.listener(move |app, _, window, cx| {
                let mut menu = Menu::new().width(220.0);
                let current = app.route.root();
                for route in more_routes(converter) {
                    let selected = current == route;
                    let target = route.clone();
                    menu = menu.item(
                        crate::overlay::MenuItem::new(Some(route.icon()), route.label())
                            .checked(selected)
                            .on_select(move |app, _, cx| app.navigate(target, cx)),
                    );
                }
                app.open_menu(menu, MenuAnchor::Below(probe.bounds()), window, cx);
            }))
            .child(icon(Icon::List, 22.0, false, color))
            .child(
                div()
                    .text_size(dp(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .child(aulos_core::fl!("tabbar-more")),
            )
    };
    bar.child(more).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_holds_every_page_the_tabs_do_not() {
        let routes = more_routes(false);
        assert_eq!(routes.first(), Some(&Route::Genres));
        assert_eq!(routes.last(), Some(&Route::Settings));
        assert!(!routes.contains(&Route::Converter));
        assert!(more_routes(true).contains(&Route::Converter));
        for pinned in &LIBRARY[..PINNED] {
            assert!(!routes.contains(pinned));
        }
    }
}
