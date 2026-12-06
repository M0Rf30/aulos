//! Clickable controls: an icon button and a labelled button.

use gpui::{
    App, ClickEvent, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, Rgba, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use super::icon::{Icon, icon};
use crate::theme::{FONT, radius};

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A square button with one glyph. `disc` makes it a filled circle (the play button).
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: Icon,
    size: f32,
    glyph: f32,
    color: Rgba,
    fill: Option<Rgba>,
    hover: Rgba,
    filled: bool,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, icon: Icon, color: Rgba, hover: Rgba) -> Self {
        Self {
            id: id.into(),
            icon,
            size: 32.0,
            glyph: 18.0,
            color,
            fill: None,
            hover,
            filled: false,
            disabled: false,
            on_click: None,
        }
    }

    /// Button side and glyph size, in px.
    pub fn size(mut self, size: f32, glyph: f32) -> Self {
        self.size = size;
        self.glyph = glyph;
        self
    }

    /// A circle of `fill` behind the glyph.
    pub fn disc(mut self, fill: Rgba) -> Self {
        self.fill = Some(fill);
        self
    }

    /// The solid glyph set.
    pub fn filled(mut self) -> Self {
        self.filled = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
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

impl RenderOnce for IconButton {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let hover = self.hover;
        let base = div()
            .id(self.id)
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .size(px(self.size))
            .rounded(px(if self.fill.is_some() {
                self.size / 2.0
            } else {
                radius::SM
            }))
            .child(icon(self.icon, self.glyph, self.filled, self.color));
        let base = match self.fill {
            Some(fill) => base.bg(fill),
            None => base,
        };
        if self.disabled {
            return base.opacity(0.4).into_any_element();
        }
        let base = base.cursor_pointer().hover(move |s| {
            if self.fill.is_some() {
                s.opacity(0.88)
            } else {
                s.bg(hover)
            }
        });
        match self.on_click {
            Some(handler) => base.on_click(handler).into_any_element(),
            None => base.into_any_element(),
        }
    }
}

/// A pill-shaped button with a label, in the colours `fill` and `ink` (the accent for the
/// main action of a page).
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    fill: Rgba,
    ink: Rgba,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        fill: Rgba,
        ink: Rgba,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            fill,
            ink,
            on_click: None,
        }
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let base = div()
            .id(self.id)
            .flex()
            .items_center()
            .justify_center()
            .h(px(34.0))
            .px(px(16.0))
            .rounded(px(17.0))
            .bg(self.fill)
            .text_color(self.ink)
            .font_family(FONT)
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(13.5))
            .cursor_pointer()
            .hover(|s| s.opacity(0.88))
            .child(self.label);
        match self.on_click {
            Some(handler) => base.on_click(handler),
            None => base,
        }
    }
}
