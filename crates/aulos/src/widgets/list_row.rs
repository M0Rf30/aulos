//! A row of a list: hover and selection backgrounds, click handling.

use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, Rgba, Stateful, StatefulInteractiveElement, Styled, Window, div,
};

use crate::theme::dp;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A full-width row with children laid out horizontally.
#[derive(IntoElement)]
pub struct ListRow {
    base: Stateful<Div>,
    selected: Option<Rgba>,
    hover: Rgba,
    on_click: Option<ClickHandler>,
}

impl ListRow {
    pub fn new(id: impl Into<ElementId>, height: f32, hover: Rgba) -> Self {
        Self {
            base: div()
                .id(id)
                .flex()
                .flex_row()
                .items_center()
                .w_full()
                .h(dp(height))
                .flex_none()
                .rounded(dp(6.0))
                .px(dp(12.0))
                .gap(dp(12.0)),
            selected: None,
            hover,
            on_click: None,
        }
    }

    /// Paints the row with `bg` as the selected one.
    pub fn selected(mut self, bg: Option<Rgba>) -> Self {
        self.selected = bg;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl ParentElement for ListRow {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl RenderOnce for ListRow {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let hover = self.hover;
        let base = match self.selected {
            Some(bg) => self.base.bg(bg),
            None => self.base.hover(move |s| s.bg(hover)),
        }
        .cursor_pointer();
        match self.on_click {
            Some(handler) => base.on_click(handler),
            None => base,
        }
    }
}
