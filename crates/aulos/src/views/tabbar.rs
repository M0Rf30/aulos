//! The compact layout's bottom tab bar: four destinations (Home, Library, Search, Playlists).
//! Every other page lives in the toolbar's overflow menu.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, div,
};

use crate::app::AulosApp;
use crate::route::Tab;
use crate::theme::{dp, size};
use crate::widgets::{ControlExt as _, Icon, icon};

/// The bar's destinations, in order.
const TABS: [Tab; 4] = [Tab::Home, Tab::Library, Tab::Search, Tab::Playlists];

fn label(tab: Tab) -> String {
    match tab {
        Tab::Home => aulos_core::fl!("sidebar-home"),
        Tab::Library => aulos_core::fl!("sidebar-library"),
        Tab::Search => aulos_core::fl!("search"),
        Tab::Playlists => aulos_core::fl!("sidebar-playlists"),
    }
}

fn glyph(tab: Tab) -> Icon {
    match tab {
        Tab::Home => Icon::House,
        Tab::Library => Icon::VinylRecord,
        Tab::Search => Icon::MagnifyingGlass,
        Tab::Playlists => Icon::Playlist,
    }
}

pub fn render(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let accent = app.accent;
    let current = app.route.tab();
    let mut bar = div()
        .flex()
        .flex_row()
        .flex_none()
        .w_full()
        .h(dp(size::TAB_BAR))
        .bg(pal.bg_bar)
        .border_t_1()
        .border_color(pal.stroke);
    for (i, tab) in TABS.into_iter().enumerate() {
        let selected = current == Some(tab);
        let color = if selected { accent.text } else { pal.text_2 };
        // The 56 x 32 pill behind the glyph marks the destination.
        let pill = div()
            .flex()
            .items_center()
            .justify_center()
            .w(dp(56.0))
            .h(dp(32.0))
            .rounded(dp(16.0))
            .when_selected(selected, accent.row_tint)
            .child(icon(glyph(tab), 24.0, selected, color));
        bar = bar.child(
            div()
                .id(("tab", i))
                .control(&pal, Role::Tab)
                .aria_label(label(tab))
                .aria_selected(selected)
                .flex_1()
                .h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(dp(4.0))
                .cursor_pointer()
                .text_color(color)
                .on_click(cx.listener(move |app, _, _, cx| app.show_tab(tab, cx)))
                .child(pill)
                .child(
                    div()
                        .text_size(dp(12.0))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .child(label(tab)),
                ),
        );
    }
    bar.into_any_element()
}

/// `div().when_selected(on, color)`: a background only while selected.
trait WhenSelected: Styled + Sized {
    fn when_selected(self, selected: bool, color: gpui::Rgba) -> Self {
        if selected { self.bg(color) } else { self }
    }
}

impl<T: Styled + Sized> WhenSelected for T {}
