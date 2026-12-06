//! Boolean and one-of controls: [`Toggle`] (switch), [`Checkbox`], [`Radio`].

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, RenderOnce,
    StatefulInteractiveElement, Styled, Window, div,
};

use super::icon::{Icon, icon};
use crate::theme::{ThemeExt, dp};

type OnChange = Box<dyn Fn(bool, &mut Window, &mut App) + 'static>;

/// An on/off switch (34 x 20 dp). `on_change` gets the new value.
#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    on: bool,
    enabled: bool,
    on_change: Option<OnChange>,
}

impl Toggle {
    pub fn new(id: impl Into<ElementId>, on: bool) -> Self {
        Self {
            id: id.into(),
            on,
            enabled: true,
            on_change: None,
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn on_change(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Toggle {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, a) = (cx.pal(), cx.accent());
        let on = self.on;
        let el = div()
            .id(self.id)
            .relative()
            .flex_none()
            .w(dp(34.0))
            .h(dp(20.0))
            .rounded(dp(10.0))
            .bg(if on { a.fill } else { p.stroke_strong })
            .child(
                div()
                    .absolute()
                    .top(dp(3.0))
                    .left(dp(if on { 17.0 } else { 3.0 }))
                    .size(dp(14.0))
                    .rounded(dp(7.0))
                    .bg(if on { a.on_fill } else { p.text_1 }),
            );
        if !self.enabled {
            return el.opacity(0.4).into_any_element();
        }
        let el = el
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        match self.on_change {
            Some(handler) => el
                .on_click(move |_, window, cx| handler(!on, window, cx))
                .into_any_element(),
            None => el.into_any_element(),
        }
    }
}

/// A square check box (18 dp).
#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    checked: bool,
    on_change: Option<OnChange>,
}

impl Checkbox {
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            on_change: None,
        }
    }

    pub fn on_change(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Checkbox {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, a) = (cx.pal(), cx.accent());
        let checked = self.checked;
        let el = div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(dp(18.0))
            .rounded(dp(5.0))
            .border_1()
            .border_color(if checked { a.fill } else { p.input_bd })
            .bg(if checked {
                a.fill
            } else {
                gpui::rgba(0x00000000)
            })
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(checked.then(|| icon(Icon::Check, 12.0, false, a.on_fill)));
        match self.on_change {
            Some(handler) => el.on_click(move |_, window, cx| handler(!checked, window, cx)),
            None => el,
        }
    }
}

/// A round radio button (18 dp); `on_select` fires when an unselected one is clicked.
#[derive(IntoElement)]
pub struct Radio {
    id: ElementId,
    selected: bool,
    on_select: Option<OnSelect>,
}

type OnSelect = Box<dyn Fn(&mut Window, &mut App) + 'static>;

impl Radio {
    pub fn new(id: impl Into<ElementId>, selected: bool) -> Self {
        Self {
            id: id.into(),
            selected,
            on_select: None,
        }
    }

    pub fn on_select(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Radio {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, a) = (cx.pal(), cx.accent());
        let selected = self.selected;
        let el = div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(dp(18.0))
            .rounded(dp(9.0))
            .border_1()
            .border_color(if selected { a.fill } else { p.input_bd })
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(selected.then(|| div().size(dp(8.0)).rounded(dp(4.0)).bg(a.fill)));
        match self.on_select {
            Some(handler) if !selected => el.on_click(move |_, window, cx| handler(window, cx)),
            _ => el,
        }
    }
}
