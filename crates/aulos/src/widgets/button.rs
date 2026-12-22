//! Clickable controls: icon buttons, pills (primary / accent / secondary / outline / ghost /
//! danger / active), filter chips and the page "back" row.
//!
//! Handlers have gpui's `Fn(&ClickEvent, &mut Window, &mut App)` shape, which is what
//! `cx.listener(|app, _, window, cx| ...)` produces inside a page's `render`.

use gpui::ColorExt as _;
use gpui::{
    App, ClickEvent, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, RenderOnce, Rgba, Role, SharedString, StatefulInteractiveElement, Styled,
    Toggled, Window, div,
};

use super::a11y::ControlExt as _;

use super::icon::{Icon, icon};
use super::tooltip::tip;
use crate::theme::{ThemeExt, dp, font, radius};

pub type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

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
    dot: Option<Rgba>,
    round: bool,
    toggled: Option<bool>,
    tip: Option<SharedString>,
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
            dot: None,
            round: false,
            toggled: None,
            tip: None,
            on_click: None,
        }
    }

    /// The toolbar/list default: `text_2` glyph, `hover` tint, 30 dp with a 17 dp glyph.
    pub fn ghost(id: impl Into<ElementId>, icon: Icon, cx: &App) -> Self {
        let pal = cx.pal();
        Self::new(id, icon, pal.text_2, pal.hover).size(30.0, 17.0)
    }

    /// Like [`ghost`](Self::ghost), accent-tinted while `active`.
    pub fn toggle(id: impl Into<ElementId>, icon: Icon, active: bool, cx: &App) -> Self {
        let button = Self::ghost(id, icon, cx);
        if active {
            button.color(cx.accent().text).filled()
        } else {
            button
        }
    }

    /// Button side and glyph size, in dp.
    pub fn size(mut self, size: f32, glyph: f32) -> Self {
        self.size = size;
        self.glyph = glyph;
        self
    }

    pub fn color(mut self, color: Rgba) -> Self {
        self.color = color;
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

    /// A round hover tint (instead of rounded-square).
    pub fn round(mut self) -> Self {
        self.round = true;
        self
    }

    /// A small status dot at the top right (provider status, unread).
    pub fn dot(mut self, color: Rgba) -> Self {
        self.dot = Some(color);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// An on/off button: screen readers hear its state.
    pub fn toggled(mut self, on: bool) -> Self {
        self.toggled = Some(on);
        self
    }

    pub fn tip(mut self, text: impl Into<SharedString>) -> Self {
        self.tip = Some(text.into());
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
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hover = self.hover;
        let pal = cx.pal();
        let name = self.tip.clone();
        let base = div()
            .id(self.id)
            .role(Role::Button)
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .size(dp(self.size))
            .rounded(dp(if self.fill.is_some() || self.round {
                self.size / 2.0
            } else {
                radius::SM
            }))
            .child(icon(self.icon, self.glyph, self.filled, self.color))
            .children(self.dot.map(|color| {
                div()
                    .absolute()
                    .top(dp(self.size * 0.18))
                    .right(dp(self.size * 0.18))
                    .size(dp(7.0))
                    .rounded(dp(3.5))
                    .bg(color)
            }));
        let base = match self.fill {
            Some(fill) => base.bg(fill),
            None => base,
        };
        let base = match self.tip {
            Some(text) => base.tooltip(tip(text)),
            None => base,
        };
        let base = match name {
            Some(name) => base.aria_label(name),
            None => base,
        };
        let base = match self.toggled {
            Some(true) => base.aria_toggled(Toggled::True),
            Some(false) => base.aria_toggled(Toggled::False),
            None => base,
        };
        if self.disabled {
            return base.aria_disabled(true).opacity(0.4).into_any_element();
        }
        let base = base
            .control(&pal, Role::Button)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .hover_style(move |s| {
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PillKind {
    /// Inverse (text-coloured) fill.
    Primary,
    /// Cover accent fill.
    Accent,
    /// `surface_hi` fill.
    Secondary,
    /// Bordered, transparent.
    Outline,
    /// Text only, tinted on hover.
    Ghost,
    /// Red text on tint.
    Danger,
    /// Pressed toggle: strong-stroke fill with a hairline.
    Active,
}

/// A fully rounded themed button of `height` dp (default 34) with an optional leading glyph.
#[derive(IntoElement)]
pub struct Pill {
    id: ElementId,
    label: SharedString,
    icon: Option<Icon>,
    kind: PillKind,
    height: f32,
    min_width: f32,
    enabled: bool,
    tip: Option<SharedString>,
    on_click: Option<ClickHandler>,
}

impl Pill {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: PillKind) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            kind,
            height: 34.0,
            min_width: 0.0,
            enabled: true,
            tip: None,
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// A hover tooltip.
    pub fn tip(mut self, text: impl Into<SharedString>) -> Self {
        self.tip = Some(text.into());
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

impl RenderOnce for Pill {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, accent) = (cx.pal(), cx.accent());
        let (bg, hover_bg, fg, border) = match self.kind {
            PillKind::Primary => (p.text, p.text_1, p.bg, None),
            PillKind::Accent => (accent.fill, accent.fill.opacity(0.92), accent.on_fill, None),
            PillKind::Secondary => (p.surface_hi, p.stroke_strong, p.text, None),
            PillKind::Outline => (
                gpui::rgba(0x00000000),
                p.hover,
                p.text_1,
                Some(p.stroke_strong),
            ),
            PillKind::Ghost => (gpui::rgba(0x00000000), p.text.opacity(0.07), p.text_1, None),
            PillKind::Danger => (
                p.danger.opacity(0.12),
                p.danger.opacity(0.2),
                p.danger,
                None,
            ),
            PillKind::Active => (p.stroke_strong, p.stroke_strong, p.text, Some(p.text_5)),
        };
        let (bg, fg) = if self.enabled {
            (bg, fg)
        } else {
            (p.surface_hi.opacity(0.5), p.text_5)
        };
        let pad = (self.height * 0.5).clamp(10.0, 18.0);
        let name = self.label.clone();
        let base = div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(name)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(dp(6.0))
            .h(dp(self.height))
            .min_w(dp(self.min_width))
            .px(dp(pad))
            .rounded(dp(self.height / 2.0))
            .bg(bg)
            .text_color(fg)
            .font_family(font())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(dp(13.0))
            .whitespace_nowrap()
            .children(self.icon.map(|i| icon(i, 16.0, false, fg)))
            .child(self.label);
        let base = match border {
            Some(color) => base.border_1().border_color(color),
            None => base,
        };
        let base = match self.tip {
            Some(text) => base.tooltip(tip(text)),
            None => base,
        };
        if !self.enabled {
            return base.aria_disabled(true).into_any_element();
        }
        let base = base
            .control(&p, Role::Button)
            .cursor_pointer()
            .hover_style(move |s| s.bg(hover_bg));
        match self.on_click {
            Some(handler) => base.on_click(handler).into_any_element(),
            None => base.into_any_element(),
        }
    }
}

/// A filter chip: 28 dp, rounded, bordered; filled when `selected`. `trailing` is an optional
/// glyph (a dropdown caret).
#[derive(IntoElement)]
pub struct Chip {
    id: ElementId,
    label: SharedString,
    selected: bool,
    trailing: Option<Icon>,
    on_click: Option<ClickHandler>,
}

impl Chip {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected,
            trailing: None,
            on_click: None,
        }
    }

    pub fn trailing(mut self, icon: Icon) -> Self {
        self.trailing = Some(icon);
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

impl RenderOnce for Chip {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.pal();
        let (bg, fg, bd) = if self.selected {
            (p.text, p.bg, p.text)
        } else {
            (gpui::rgba(0x00000000), p.text_1, p.stroke)
        };
        let selected = self.selected;
        let name = self.label.clone();
        let toggled = if selected {
            Toggled::True
        } else {
            Toggled::False
        };
        let touch = cfg!(target_os = "android") || super::gesture::touch_ui();
        let visual = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(dp(4.0))
            .h(dp(if touch { 36.0 } else { 28.0 }))
            .px(dp(if touch { 16.0 } else { 12.0 }))
            .rounded(dp(if touch { 18.0 } else { 14.0 }))
            .bg(bg)
            .border_1()
            .border_color(bd)
            .text_color(fg)
            .font_family(font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(dp(if touch { 14.0 } else { 13.0 }))
            .whitespace_nowrap()
            .child(self.label)
            .children(self.trailing.map(|i| icon(i, 12.0, false, fg)));
        if touch {
            // The chip is 36 dp tall; the 48 dp row around it is what takes the finger.
            let base = div()
                .id(self.id)
                .control(&p, Role::Button)
                .aria_label(name)
                .aria_toggled(toggled)
                .flex()
                .flex_none()
                .items_center()
                .h(dp(crate::theme::size::TOUCH))
                .cursor_pointer()
                .child(visual);
            return match self.on_click {
                Some(handler) => base.on_click(handler).into_any_element(),
                None => base.into_any_element(),
            };
        }
        let base = visual
            .id(self.id)
            .control(&p, Role::Button)
            .aria_label(name)
            .aria_toggled(toggled)
            .cursor_pointer()
            .hover_style(move |s| {
                if selected {
                    s
                } else {
                    s.bg(p.hover)
                        .border_color(p.stroke_strong)
                        .text_color(p.text)
                }
            });
        match self.on_click {
            Some(handler) => base.on_click(handler).into_any_element(),
            None => base.into_any_element(),
        }
    }
}

/// The "back to the list" row of a detail page: caret + label.
#[derive(IntoElement)]
pub struct BackRow {
    id: ElementId,
    label: SharedString,
    on_click: Option<ClickHandler>,
}

impl BackRow {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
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

impl RenderOnce for BackRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.pal();
        let base = div()
            .id(self.id)
            .control(&p, Role::Button)
            .aria_label(self.label.clone())
            .flex()
            .items_center()
            .gap(dp(8.0))
            .h(dp(44.0))
            .px(dp(12.0))
            .rounded(dp(8.0))
            .text_color(p.text)
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(dp(16.0))
            .cursor_pointer()
            .hover_style(move |s| s.bg(p.text.opacity(0.05)))
            .child(icon(Icon::CaretLeft, 18.0, false, p.text))
            .child(self.label);
        match self.on_click {
            Some(handler) => base.on_click(handler),
            None => base,
        }
    }
}
