//! Boolean and one-of controls: [`Toggle`] (switch), [`Checkbox`], [`Radio`].

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, RenderOnce, Role,
    SharedString, StatefulInteractiveElement, Styled, Toggled, Window, div,
};

use super::a11y::ControlExt as _;

use crate::theme::{ThemeExt, dp};

type OnChange = Box<dyn Fn(bool, &mut Window, &mut App) + 'static>;

/// An on/off switch (34 x 20 dp). `on_change` gets the new value.
#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    on: bool,
    label: Option<SharedString>,
    on_change: Option<OnChange>,
}

impl Toggle {
    pub fn new(id: impl Into<ElementId>, on: bool) -> Self {
        Self {
            id: id.into(),
            on,
            label: None,
            on_change: None,
        }
    }

    /// What the switch is for ("Shuffle"), for screen readers.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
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
        let touch = cfg!(target_os = "android") || super::gesture::touch_ui();
        let track = div()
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
        // On touch the 34 x 20 switch sits in a 48 dp square that takes the tap.
        let el = if touch {
            div()
                .id(self.id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(dp(48.0))
                .h(dp(48.0))
                .child(track)
        } else {
            track.id(self.id)
        };
        let el = el.control(&p, Role::Switch).aria_toggled(if on {
            Toggled::True
        } else {
            Toggled::False
        });
        let el = match self.label {
            Some(label) => el.aria_label(label),
            None => el,
        };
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
