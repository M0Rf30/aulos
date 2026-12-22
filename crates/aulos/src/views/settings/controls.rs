//! The settings page's building blocks: rows (title and description left, control right), the
//! controls they hold, cards and small text styles.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Context, Div, ElementId, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div,
};

use crate::app::AulosApp;
use crate::overlay::{Menu, MenuAnchor, MenuItem};
use crate::theme::{Accent, Palette, dp, font, font_mono};
use crate::widgets::{AnchorProbe, AxisSlider, ControlExt, Icon, Seg, Segmented, Toggle, icon};

/// What the sections need to draw: the palette, the layout class and the app to act on.
#[derive(Clone)]
pub struct Env {
    pub pal: Palette,
    pub accent: Accent,
    pub compact: bool,
    /// The width of the settings column in dp (an estimate from the window width).
    pub width: f32,
    pub app: Entity<AulosApp>,
    pub f: super::Fields,
}

impl Env {
    pub fn new(app: &AulosApp, f: super::Fields, cx: &mut Context<AulosApp>) -> Self {
        use crate::theme::size;
        let pad = app.page_pad();
        let sidebar = if app.compact() {
            0.0
        } else if app.narrow() || app.sidebar_collapsed {
            size::RAIL
        } else {
            size::SIDEBAR
        };
        let page = app.width - sidebar;
        let width = if app.compact() {
            page - 2.0 * pad
        } else {
            (page - 2.0 * pad - super::nav_width(app) - super::COLUMN_GAP).min(super::CONTENT_MAX_W)
        };
        Self {
            pal: app.pal,
            accent: app.accent,
            compact: app.compact(),
            width: width.max(200.0),
            app: cx.entity(),
            f,
        }
    }

    /// A callback for a gpui control that runs `f` on the app.
    pub fn act<T: 'static>(
        &self,
        f: impl Fn(&mut AulosApp, T, &mut Window, &mut Context<AulosApp>) + 'static,
    ) -> impl Fn(T, &mut Window, &mut App) + 'static {
        let app = self.app.clone();
        move |value, window, cx| app.update(cx, |app, cx| f(app, value, window, cx))
    }
}

/// A section's heading: the title with a dim note after it.
pub fn heading(env: &Env, title: impl Into<String>, note: impl Into<String>) -> Div {
    let note = note.into();
    let mut line = div()
        .flex()
        .flex_row()
        .items_baseline()
        .gap(dp(12.0))
        .pb(dp(6.0))
        .child(
            div()
                .flex_none()
                .text_size(dp(17.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(env.pal.text)
                .child(title.into()),
        );
    if !note.is_empty() {
        line = line.child(
            div()
                .min_w_0()
                .truncate()
                .text_size(dp(12.5))
                .text_color(env.pal.text_3)
                .child(note),
        );
    }
    line
}

/// The width a row's text keeps before a wide control moves under it, in dp.
const TEXT_MIN_W: f32 = 260.0;

/// A setting row: title and wrapped description left, `control` right, a hairline under it.
/// `reserve` is the width the control may take; a wide control (over 100 dp) drops under the
/// text on a phone, and elsewhere when it would leave the text less than [`TEXT_MIN_W`].
pub fn row(
    env: &Env,
    title: impl Into<String>,
    desc: impl Into<String>,
    net: bool,
    reserve: f32,
    control: impl IntoElement,
) -> Div {
    let pal = env.pal;
    let (title, desc) = (title.into(), desc.into());
    let stacked = env.compact && reserve > 100.0;
    let pad = if desc.is_empty() { 10.0 } else { 11.0 };
    let mut head = div().flex().flex_row().items_center().gap(dp(8.0)).child(
        div()
            .min_w_0()
            .text_size(dp(if env.compact { 15.0 } else { 13.0 }))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(pal.text)
            .child(title),
    );
    if net {
        head = head.child(
            div()
                .flex_none()
                .px(dp(4.0))
                .h(dp(15.0))
                .flex()
                .items_center()
                .rounded(dp(3.0))
                .border_1()
                .border_color(pal.stroke_strong)
                .font_family(font_mono())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(dp(9.5))
                .text_color(pal.text_2)
                .child(aulos_core::fl!("settings-badge-network")),
        );
    }
    let mut text = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(dp(2.0))
        .child(head);
    if !desc.is_empty() {
        text = text.child(
            div()
                .text_size(dp(if env.compact { 13.0 } else { 12.0 }))
                .text_color(pal.text_2)
                .child(desc),
        );
    }
    let control = div()
        .flex()
        .flex_row()
        .flex_none()
        .max_w_full()
        .items_center()
        .gap(dp(10.0))
        .child(control);
    let base = div()
        .w_full()
        .flex()
        .py(dp(pad))
        .border_b_1()
        .border_color(pal.line);
    if stacked {
        base.flex_col()
            .items_start()
            .gap(dp(8.0))
            .child(text)
            .child(control.w_full())
    } else {
        let text = if reserve > 100.0 {
            text.flex_basis(dp(TEXT_MIN_W))
        } else {
            text
        };
        base.flex_row()
            .when(reserve > 100.0, |d| d.flex_wrap())
            .items_center()
            .gap_x(dp(16.0))
            .gap_y(dp(8.0))
            .min_h(dp(if env.compact { 56.0 } else { 30.0 + pad * 2.0 }))
            .child(text)
            .child(control)
    }
}

pub fn toggle_row(
    env: &Env,
    id: impl Into<ElementId>,
    title: impl Into<String>,
    desc: impl Into<String>,
    net: bool,
    value: bool,
    on_change: impl Fn(&mut AulosApp, bool, &mut Window, &mut Context<AulosApp>) + 'static,
) -> Div {
    let title = title.into();
    let toggle = Toggle::new(id, value)
        .label(title.clone())
        .on_change(env.act(on_change));
    row(env, title, desc, net, 34.0, toggle)
}

pub fn seg_row(
    env: &Env,
    id: impl Into<ElementId>,
    title: impl Into<String>,
    desc: impl Into<String>,
    labels: Vec<String>,
    selected: usize,
    on_change: impl Fn(&mut AulosApp, usize, &mut Window, &mut Context<AulosApp>) + 'static,
) -> Div {
    let reserve = labels
        .iter()
        .map(|l| l.chars().count() as f32 * 7.5 + 24.0)
        .sum::<f32>()
        + 8.0;
    row(
        env,
        title,
        desc,
        false,
        reserve,
        segmented(env, id, labels, selected, on_change),
    )
}

/// A segmented control of text cells that acts on the app.
pub fn segmented(
    env: &Env,
    id: impl Into<ElementId>,
    labels: Vec<String>,
    selected: usize,
    on_change: impl Fn(&mut AulosApp, usize, &mut Window, &mut Context<AulosApp>) + 'static,
) -> Segmented {
    Segmented::new(id, labels.into_iter().map(Seg::from), selected)
        .height(26.0)
        .on_change(env.act(on_change))
}

pub fn slider_row(
    env: &Env,
    title: impl Into<String>,
    desc: impl Into<String>,
    slider: &Entity<AxisSlider>,
    label: String,
) -> Div {
    let pal = env.pal;
    let value = div()
        .flex_none()
        .min_w(dp(44.0))
        .flex()
        .justify_end()
        .font_family(font_mono())
        .text_size(dp(12.0))
        .text_color(pal.text)
        .child(label);
    let control = if env.compact {
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(dp(10.0))
            .child(div().flex_1().child(slider.clone()))
            .child(value)
    } else {
        div()
            .flex()
            .items_center()
            .gap(dp(10.0))
            .child(value)
            .child(div().w(dp(164.0)).child(slider.clone()))
    };
    row(env, title, desc, false, 230.0, control)
}

pub fn select_row(
    env: &Env,
    id: impl Into<ElementId>,
    title: impl Into<String>,
    desc: impl Into<String>,
    current: String,
    options: Vec<String>,
    on_pick: impl Fn(&mut AulosApp, usize, &mut Window, &mut Context<AulosApp>) + 'static,
) -> Div {
    row(
        env,
        title,
        desc,
        false,
        190.0,
        SelectBox::new(id, current, options, env.app.clone(), on_pick),
    )
}

/// A dropdown box: the current value with a caret, opening a menu of the options.
/// Called with the index of the picked option.
type PickHandler = Rc<dyn Fn(&mut AulosApp, usize, &mut Window, &mut Context<AulosApp>)>;

#[derive(IntoElement)]
pub struct SelectBox {
    id: ElementId,
    current: SharedString,
    options: Vec<String>,
    app: Entity<AulosApp>,
    on_pick: PickHandler,
}

impl SelectBox {
    pub fn new(
        id: impl Into<ElementId>,
        current: impl Into<SharedString>,
        options: Vec<String>,
        app: Entity<AulosApp>,
        on_pick: impl Fn(&mut AulosApp, usize, &mut Window, &mut Context<AulosApp>) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            current: current.into(),
            options,
            app,
            on_pick: Rc::new(on_pick),
        }
    }
}

impl RenderOnce for SelectBox {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        use crate::theme::ThemeExt;
        let p = cx.pal();
        let probe = AnchorProbe::new();
        let probe_for_click = probe.clone();
        let (app, options, on_pick) = (self.app, self.options, self.on_pick);
        let current = self.current.to_string();
        let shown = self.current;
        div()
            .id(self.id)
            .control(&p, gpui::Role::Button)
            .aria_label(current.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(dp(8.0))
            .min_w(dp(140.0))
            .h(dp(30.0))
            .pl(dp(10.0))
            .pr(dp(10.0))
            .rounded(dp(6.0))
            .bg(p.bg)
            .border_1()
            .border_color(p.input_bd)
            .font_family(font())
            .text_size(dp(13.0))
            .text_color(p.text)
            .whitespace_nowrap()
            .cursor_pointer()
            .hover_style(move |s| s.border_color(p.stroke_strong))
            .child(probe.element())
            .child(div().flex_1().child(shown))
            .child(icon(Icon::CaretDown, 11.0, false, p.text_3))
            .on_click(move |_, window, cx| {
                let bounds = probe_for_click.bounds();
                let (options, on_pick, current) =
                    (options.clone(), on_pick.clone(), current.clone());
                app.update(cx, |app, cx| {
                    let mut menu = Menu::new().width(220.0);
                    for (i, option) in options.iter().enumerate() {
                        let on_pick = on_pick.clone();
                        menu = menu.item(
                            MenuItem::new(None, option.clone())
                                .checked(*option == current)
                                .on_select(move |app, window, cx| on_pick(app, i, window, cx)),
                        );
                    }
                    app.open_menu(menu, MenuAnchor::Below(bounds), window, cx);
                });
            })
    }
}

/// A caption over a control (a form field).
pub fn field(env: &Env, label: impl Into<String>, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(dp(5.0))
        .child(
            div()
                .text_size(dp(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(env.pal.text_2)
                .child(label.into()),
        )
        .child(control)
}

/// A bordered surface for a group of controls.
pub fn card(env: &Env) -> Div {
    div()
        .flex()
        .flex_col()
        .p(dp(14.0))
        .rounded(dp(10.0))
        .bg(env.pal.surface_1)
        .border_1()
        .border_color(env.pal.stroke)
}

/// A paragraph of dim helper text.
pub fn note(env: &Env, text: impl Into<String>) -> Div {
    div()
        .text_size(dp(12.0))
        .text_color(env.pal.text_3)
        .child(text.into())
}

/// A section: the heading and then the rows.
pub fn section(heading: Div) -> Div {
    div().w_full().flex().flex_col().child(heading)
}
