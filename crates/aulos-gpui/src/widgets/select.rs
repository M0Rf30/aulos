//! Choosing among options: [`Segmented`] (a short row of labels or icons), [`Tabs`] (an
//! underlined row) and [`Dropdown`] (a chip that opens a menu below it).

use gpui::ColorExt as _;
use std::rc::Rc;

use gpui::{
    App, Context, ElementId, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div,
};

use super::icon::{Icon, icon};
use super::popup::AnchorProbe;
use crate::app::AulosApp;
use crate::overlay::{Menu, MenuAnchor, MenuItem};
use crate::theme::{FONT, ThemeExt, dp};

type OnIndex = Box<dyn Fn(usize, &mut Window, &mut App) + 'static>;

/// One cell of a [`Segmented`].
pub enum Seg {
    Label(SharedString),
    Icon(Icon),
}

impl From<&str> for Seg {
    fn from(text: &str) -> Self {
        Self::Label(text.to_owned().into())
    }
}

impl From<String> for Seg {
    fn from(text: String) -> Self {
        Self::Label(text.into())
    }
}

impl From<Icon> for Seg {
    fn from(glyph: Icon) -> Self {
        Self::Icon(glyph)
    }
}

/// A segmented control: a bordered track with one raised cell. `on_change` gets the index
/// of a newly picked cell.
#[derive(IntoElement)]
pub struct Segmented {
    id: ElementId,
    items: Vec<Seg>,
    selected: usize,
    height: f32,
    on_change: Option<OnIndex>,
}

impl Segmented {
    pub fn new(
        id: impl Into<ElementId>,
        items: impl IntoIterator<Item = Seg>,
        selected: usize,
    ) -> Self {
        Self {
            id: id.into(),
            items: items.into_iter().collect(),
            selected,
            height: 28.0,
            on_change: None,
        }
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn on_change(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.pal();
        let handler = Rc::new(self.on_change);
        let mut track = div()
            .flex()
            .flex_row()
            .flex_none()
            .p(dp(2.0))
            .rounded(dp(8.0))
            .bg(p.surface_2)
            .border_1()
            .border_color(p.stroke)
            .font_family(FONT)
            .font_weight(FontWeight::MEDIUM)
            .text_size(dp(12.5));
        for (i, item) in self.items.into_iter().enumerate() {
            let selected = i == self.selected;
            let handler = handler.clone();
            let fg = if selected { p.text } else { p.text_2 };
            let cell = div()
                .id((self.id.clone(), i.to_string()))
                .flex()
                .items_center()
                .justify_center()
                .h(dp(self.height))
                .min_w(dp(self.height))
                .px(dp(match item {
                    Seg::Label(_) => 12.0,
                    Seg::Icon(_) => 0.0,
                }))
                .rounded(dp(6.0))
                .text_color(fg)
                .cursor_pointer()
                .child(match item {
                    Seg::Label(text) => div().child(text).into_any_element(),
                    Seg::Icon(glyph) => icon(glyph, 15.0, false, fg).into_any_element(),
                });
            let cell = if selected {
                cell.bg(p.seg_sel)
            } else {
                cell.hover(move |s| s.bg(p.text.opacity(0.05)))
            };
            track = track.child(cell.on_click(move |_, window, cx| {
                if !selected && let Some(h) = handler.as_ref() {
                    h(i, window, cx);
                }
            }));
        }
        track
    }
}

/// An underlined tab row (settings sections, tagger tabs).
#[derive(IntoElement)]
pub struct Tabs {
    id: ElementId,
    labels: Vec<SharedString>,
    selected: usize,
    on_change: Option<OnIndex>,
}

impl Tabs {
    pub fn new(
        id: impl Into<ElementId>,
        labels: impl IntoIterator<Item = impl Into<SharedString>>,
        selected: usize,
    ) -> Self {
        Self {
            id: id.into(),
            labels: labels.into_iter().map(Into::into).collect(),
            selected,
            on_change: None,
        }
    }

    pub fn on_change(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Tabs {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.pal();
        let a = cx.accent();
        let handler = Rc::new(self.on_change);
        let mut row = div()
            .flex()
            .flex_row()
            .gap(dp(20.0))
            .border_b_1()
            .border_color(p.line())
            .font_family(FONT)
            .text_size(dp(13.5))
            .font_weight(FontWeight::MEDIUM);
        for (i, label) in self.labels.into_iter().enumerate() {
            let selected = i == self.selected;
            let handler = handler.clone();
            row = row.child(
                div()
                    .id((self.id.clone(), i.to_string()))
                    .h(dp(36.0))
                    .flex()
                    .items_center()
                    .border_b_2()
                    .border_color(if selected {
                        a.fill
                    } else {
                        gpui::rgba(0x00000000)
                    })
                    .text_color(if selected { p.text } else { p.text_2 })
                    .cursor_pointer()
                    .hover(move |s| s.text_color(p.text))
                    .child(label)
                    .on_click(move |_, window, cx| {
                        if let Some(h) = handler.as_ref() {
                            h(i, window, cx);
                        }
                    }),
            );
        }
        row
    }
}

/// What a dropdown does when option `index` is picked.
pub type OnPick = Rc<dyn Fn(&mut AulosApp, usize, &mut Window, &mut Context<AulosApp>)>;

/// A chip showing the current option that opens a menu of `options` below it.
#[derive(IntoElement)]
pub struct Dropdown {
    id: ElementId,
    options: Vec<SharedString>,
    selected: usize,
    prefix: Option<SharedString>,
    app: Entity<AulosApp>,
    on_pick: OnPick,
}

impl Dropdown {
    pub fn new(
        id: impl Into<ElementId>,
        options: impl IntoIterator<Item = impl Into<SharedString>>,
        selected: usize,
        app: Entity<AulosApp>,
        on_pick: impl Fn(&mut AulosApp, usize, &mut Window, &mut Context<AulosApp>) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            options: options.into_iter().map(Into::into).collect(),
            selected,
            prefix: None,
            app,
            on_pick: Rc::new(on_pick),
        }
    }

    /// A dim label before the current option (`Sort:`).
    pub fn prefix(mut self, prefix: impl Into<SharedString>) -> Self {
        self.prefix = Some(prefix.into());
        self
    }
}

impl RenderOnce for Dropdown {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.pal();
        let probe = AnchorProbe::new();
        let current = self.options.get(self.selected).cloned().unwrap_or_default();
        let (app, options, selected, on_pick) =
            (self.app, self.options, self.selected, self.on_pick);
        let probe_for_click = probe.clone();
        div()
            .id(self.id)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(dp(6.0))
            .h(dp(28.0))
            .px(dp(12.0))
            .rounded(dp(14.0))
            .border_1()
            .border_color(p.stroke)
            .font_family(FONT)
            .font_weight(FontWeight::MEDIUM)
            .text_size(dp(13.0))
            .text_color(p.text_1)
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |s| {
                s.bg(p.hover)
                    .border_color(p.stroke_strong)
                    .text_color(p.text)
            })
            .child(probe.element())
            .children(self.prefix.map(|t| div().text_color(p.text_3).child(t)))
            .child(current)
            .child(icon(Icon::CaretDown, 12.0, false, p.text_2))
            .on_click(move |_, window, cx| {
                let bounds = probe_for_click.bounds();
                let options = options.clone();
                let on_pick = on_pick.clone();
                app.update(cx, |app, cx| {
                    let mut menu = Menu::new().width(200.0);
                    for (i, option) in options.iter().enumerate() {
                        let on_pick = on_pick.clone();
                        menu = menu.item(
                            MenuItem::new(None, option.to_string())
                                .checked(i == selected)
                                .on_select(move |app, window, cx| on_pick(app, i, window, cx)),
                        );
                    }
                    app.open_menu(menu, MenuAnchor::Below(bounds), window, cx);
                });
            })
    }
}
