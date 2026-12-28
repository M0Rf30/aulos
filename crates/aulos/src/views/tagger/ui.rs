//! Small building blocks of the tagger page: tool buttons, banners, cards, the field-style
//! text input and dropdown.

use std::rc::Rc;
use std::time::Duration;

use aulos_core::tagger::labels::Tone;
use gpui::ColorExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, ClickEvent, Context, Div, ElementId, Entity,
    FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, RenderOnce, Role,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, ease_in_out, relative,
};
use gpui_ce_elements::editable_text::{actions::Enter, text_input};

use crate::app::AulosApp;
use crate::overlay::{Menu, MenuAnchor, MenuItem};
use crate::theme::{Palette, ThemeExt, dp, font, font_mono, radius};
use crate::widgets::{
    AnchorProbe, ControlExt as _, Icon, InputCancel, InputField, icon, progress_bar, tip,
};

/// Gap between the columns and cards of the page.
pub const GAP: f32 = 10.0;

pub type Handler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type Submit = Rc<dyn Fn(&mut Window, &mut App)>;

pub type Pick = Rc<dyn Fn(&mut AulosApp, usize, &mut Window, &mut Context<AulosApp>)>;

pub fn tone_color(pal: &Palette, tone: Tone) -> gpui::Rgba {
    match tone {
        Tone::Neutral => pal.text_2,
        Tone::Accent => pal.text_1,
        Tone::Success => pal.ok,
        Tone::Warning => pal.warn,
        Tone::Danger => pal.danger,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Tool,
    Primary,
    Ghost,
}

/// A 30 dp high rectangular tool button (icon + label).
#[allow(clippy::too_many_arguments)]
pub fn tool_button(
    id: &'static str,
    label: impl Into<SharedString>,
    glyph: Icon,
    look: Look,
    enabled: bool,
    tooltip: Option<String>,
    pal: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (fill, ink, pad) = match look {
        Look::Tool => (pal.surface_hi, pal.text, 12.0),
        Look::Primary => (pal.text, pal.bg, 14.0),
        Look::Ghost => (gpui::rgba(0), pal.text_15, 12.0),
    };
    let hover = if look == Look::Primary {
        pal.bg.opacity(0.12)
    } else {
        pal.hover
    };
    let label: SharedString = label.into();
    let base = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(dp(6.0))
        .h(dp(30.0))
        .px(dp(pad))
        .rounded(dp(radius::MD))
        .bg(fill)
        .text_color(ink)
        .font_family(font())
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(dp(13.0))
        .whitespace_nowrap()
        .child(icon(glyph, 14.0, false, ink))
        .child(label.clone())
        .when_some(tooltip, |d, text| d.tooltip(tip(text)));
    if !enabled {
        return base.opacity(0.4);
    }
    base.control(pal, Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .hover_style(move |s| s.bg(hover))
        .on_click(on_click)
}

/// A 30 dp square tool button holding only an icon.
pub fn tool_icon(
    id: &'static str,
    glyph: Icon,
    tooltip: String,
    enabled: bool,
    pal: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hover = pal.hover;
    let base = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(dp(30.0))
        .rounded(dp(radius::MD))
        .bg(pal.surface_hi)
        .child(icon(glyph, 15.0, false, pal.text))
        .tooltip(tip(tooltip.clone()));
    if !enabled {
        return base.opacity(0.4);
    }
    base.control(pal, Role::Button)
        .aria_label(tooltip)
        .cursor_pointer()
        .hover_style(move |s| s.bg(hover))
        .on_click(on_click)
}

/// A small text link.
pub fn link(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    enabled: bool,
    pal: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (text_color, hover) = (if enabled { pal.text_2 } else { pal.text_4 }, pal.text);
    let text: SharedString = text.into();
    let base = div()
        .id(id)
        .flex_none()
        .px(dp(4.0))
        .text_size(dp(11.5))
        .text_color(text_color)
        .whitespace_nowrap()
        .child(text.clone());
    if !enabled {
        return base;
    }
    base.control(pal, Role::Button)
        .aria_label(text)
        .cursor_pointer()
        .hover_style(move |s| s.text_color(hover))
        .on_click(on_click)
}

pub fn hint(text: impl Into<SharedString>, pal: &Palette) -> Div {
    div()
        .w_full()
        .text_size(dp(11.5))
        .text_color(pal.text_3)
        .child(text.into())
}

pub fn tone_hint(text: impl Into<SharedString>, tone: Tone, pal: &Palette) -> Div {
    div()
        .w_full()
        .text_size(dp(11.5))
        .text_color(tone_color(pal, tone))
        .child(text.into())
}

/// A pulsing spinner glyph.
pub fn spinner(id: impl Into<ElementId>, size: f32, color: gpui::Rgba) -> AnyElement {
    let glyph = icon(Icon::CircleNotch, size, false, color);
    if crate::theme::motion_reduced() {
        return glyph.opacity(0.7).into_any_element();
    }
    glyph
        .with_animation(
            id,
            Animation::new(Duration::from_millis(1100))
                .repeat()
                .with_easing(ease_in_out),
            |el, t| el.opacity(0.35 + 0.65 * (1.0 - (2.0 * t - 1.0).abs())),
        )
        .into_any_element()
}

/// A spinner followed by `text`.
pub fn busy_line(id: &'static str, text: impl Into<SharedString>, pal: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(dp(8.0))
        .text_size(dp(12.0))
        .text_color(pal.text_2)
        .child(spinner(id, 15.0, pal.text_2))
        .child(div().flex_1().min_w_0().child(text.into()))
}

/// An indeterminate rail: a segment sliding across.
pub fn busy_rail(id: &'static str, height: f32, fill: gpui::Rgba, track: gpui::Rgba) -> AnyElement {
    let segment = div()
        .absolute()
        .top_0()
        .h_full()
        .w(relative(0.3))
        .rounded(dp(height / 2.0))
        .bg(fill);
    // Reduced motion: the segment rests in the middle instead of sliding.
    let segment = if crate::theme::motion_reduced() {
        segment.left(relative(0.35)).into_any_element()
    } else {
        segment
            .with_animation(
                id,
                Animation::new(Duration::from_millis(1100)).repeat(),
                |el, t| el.left(relative(-0.3 + 1.3 * t)),
            )
            .into_any_element()
    };
    div()
        .relative()
        .w_full()
        .h(dp(height))
        .rounded(dp(height / 2.0))
        .bg(track)
        .overflow_hidden()
        .child(segment)
        .into_any_element()
}

/// What a banner shows under its text.
pub enum Bar {
    None,
    Fraction(f32),
    Busy,
}

/// A tinted notice bar with underlined action links.
pub fn banner(
    id: &'static str,
    tone: gpui::Rgba,
    glyph: Icon,
    text: String,
    bar: Bar,
    actions: Vec<(String, Handler)>,
    pal: &Palette,
) -> Div {
    let mut row = div()
        .flex()
        .items_center()
        .gap(dp(10.0))
        .child(icon(glyph, 15.0, false, tone))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(dp(12.5))
                .text_color(pal.text)
                .child(text),
        );
    for (i, (label, handler)) in actions.into_iter().enumerate() {
        row = row.child(
            div()
                .id((id, i))
                .control(pal, Role::Button)
                .aria_label(label.clone())
                .flex_none()
                .text_size(dp(12.5))
                .text_color(pal.text_15)
                .underline()
                .cursor_pointer()
                .hover_style({
                    let hover = pal.text;
                    move |s| s.text_color(hover)
                })
                .on_click(move |ev, window, cx| handler(ev, window, cx))
                .child(label),
        );
    }
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(dp(6.0))
        .px(dp(12.0))
        .py(dp(8.0))
        .rounded(dp(radius::MD))
        .bg(tone.opacity(0.08))
        .border_1()
        .border_color(tone.opacity(0.28))
        .child(row)
        .when(!matches!(bar, Bar::None), |d| {
            d.child(match bar {
                Bar::Fraction(frac) => {
                    progress_bar(frac, 4.0, pal.reed, pal.track).into_any_element()
                }
                _ => busy_rail(id, 4.0, pal.reed, pal.track),
            })
        })
}

/// A `surface_1` card with a 1 dp border and 10 dp padding.
pub fn card(pal: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w_full()
        .gap(dp(8.0))
        .p(dp(10.0))
        .rounded(dp(radius::LG))
        .bg(pal.surface_1)
        .border_1()
        .border_color(pal.stroke)
}

/// A small upper-case section label.
pub fn caps(text: impl Into<String>, pal: &Palette) -> Div {
    div()
        .truncate()
        .text_size(dp(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.text_3)
        .child(text.into().to_uppercase())
}

pub fn mono_text(text: impl Into<SharedString>, size: f32, color: gpui::Rgba) -> Div {
    div()
        .font_family(font_mono())
        .text_size(dp(size))
        .text_color(color)
        .child(text.into())
}

/// The first line of `text`, with `…` when more follow.
pub fn first_line(text: &str) -> String {
    match text.split_once('\n') {
        Some((first, _)) => format!("{first}…"),
        None => text.to_owned(),
    }
}

/// The field-style single-line input: 28 dp, `bg` fill, border that warns when `changed`.
#[derive(IntoElement)]
pub struct TagInput {
    id: SharedString,
    field: InputField,
    placeholder: SharedString,
    changed: bool,
    leading: Option<Icon>,
    right_pad: f32,
    on_submit: Option<Submit>,
    on_cancel: Option<Submit>,
}

impl TagInput {
    pub fn new(id: impl Into<SharedString>, field: &InputField) -> Self {
        Self {
            id: id.into(),
            field: field.clone(),
            placeholder: SharedString::default(),
            changed: false,
            leading: None,
            right_pad: 0.0,
            on_submit: None,
            on_cancel: None,
        }
    }

    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    pub fn changed(mut self, changed: bool) -> Self {
        self.changed = changed;
        self
    }

    pub fn leading(mut self, glyph: Icon) -> Self {
        self.leading = Some(glyph);
        self
    }

    /// Space kept free on the right (for icons drawn over the input).
    pub fn right_pad(mut self, pad: f32) -> Self {
        self.right_pad = pad;
        self
    }

    pub fn on_submit(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_submit = Some(Rc::new(handler));
        self
    }

    /// What Escape does; without one it just leaves the field.
    pub fn on_cancel(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for TagInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (pal, accent) = (cx.pal(), cx.accent());
        let focused = self.field.is_focused(window, cx);
        let state = self.field.state();
        let id = ElementId::from(self.id);
        let field = self.field.clone();
        let on_submit = self.on_submit;
        let on_cancel = self.on_cancel;
        let input = text_input(id.clone())
            .state(state.downgrade())
            .placeholder(self.placeholder)
            .placeholder_color(gpui::rgb_to_hsla(pal.text_3))
            .caret_color(gpui::rgb_to_hsla(pal.text))
            .selection_color(gpui::rgb_to_hsla(accent.fill.opacity(0.35)))
            .caret_blink_interval_500ms()
            .flex_1()
            .min_w_0()
            .min_h_auto()
            .max_h_auto()
            .whitespace_nowrap()
            .overflow_x_scroll();
        let border = if focused {
            pal.text
        } else if self.changed {
            pal.warn.opacity(0.45)
        } else {
            pal.stroke
        };
        div()
            .id((id, "box"))
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(6.0))
            .w_full()
            .h(dp(28.0))
            .pl(dp(8.0))
            .pr(dp(8.0 + self.right_pad))
            .rounded(dp(radius::SM))
            .bg(pal.bg)
            .border_1()
            .border_color(border)
            .font_family(font())
            .text_size(dp(12.5))
            .text_color(pal.text)
            .cursor_text()
            .on_action(move |_: &InputCancel, window, cx| match &on_cancel {
                Some(handler) => handler(window, cx),
                None => window.blur(cx),
            })
            .on_action(move |_: &Enter, window, cx| {
                if let Some(handler) = &on_submit {
                    handler(window, cx);
                }
            })
            .on_click(move |_, window, cx| field.focus(window, cx))
            .children(
                self.leading
                    .map(|glyph| icon(glyph, 13.0, false, pal.text_3)),
            )
            .child(input)
    }
}

/// A field-style dropdown: shows the current option and opens a menu below itself.
#[derive(IntoElement)]
pub struct FieldDropdown {
    id: ElementId,
    value: SharedString,
    placeholder: bool,
    enabled: bool,
    height: f32,
    menu_width: f32,
    selected: Option<usize>,
    options: Rc<dyn Fn() -> Vec<String>>,
    app: Entity<AulosApp>,
    on_pick: Pick,
}

impl FieldDropdown {
    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<SharedString>,
        selected: Option<usize>,
        options: impl Fn() -> Vec<String> + 'static,
        app: Entity<AulosApp>,
        on_pick: impl Fn(&mut AulosApp, usize, &mut Window, &mut Context<AulosApp>) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            placeholder: false,
            enabled: true,
            height: 28.0,
            menu_width: 220.0,
            selected,
            options: Rc::new(options),
            app,
            on_pick: Rc::new(on_pick),
        }
    }

    pub fn placeholder(mut self, placeholder: bool) -> Self {
        self.placeholder = placeholder;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn menu_width(mut self, width: f32) -> Self {
        self.menu_width = width;
        self
    }
}

impl RenderOnce for FieldDropdown {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = cx.pal();
        let probe = AnchorProbe::new();
        let probe_click = probe.clone();
        let (app, options, on_pick, selected, width) = (
            self.app,
            self.options,
            self.on_pick,
            self.selected,
            self.menu_width,
        );
        let ink = if self.placeholder {
            pal.text_3
        } else {
            pal.text
        };
        let base = div()
            .id(self.id)
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(6.0))
            .w_full()
            .h(dp(self.height))
            .pl(dp(8.0))
            .pr(dp(6.0))
            .rounded(dp(radius::SM))
            .bg(pal.bg)
            .border_1()
            .border_color(pal.input_bd)
            .font_family(font())
            .text_size(dp(12.5))
            .text_color(ink)
            .child(probe.element())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .whitespace_nowrap()
                    .child(self.value.clone()),
            )
            .child(icon(Icon::CaretDown, 10.0, false, pal.text_3));
        if !self.enabled {
            return base.opacity(0.4).into_any_element();
        }
        base.control(&pal, Role::ComboBox)
            .aria_label(self.value)
            .cursor_pointer()
            .hover_style(move |s| s.border_color(pal.stroke_strong))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                let bounds = probe_click.bounds();
                let (options, on_pick) = (options.clone(), on_pick.clone());
                app.update(cx, |app, cx| {
                    let mut menu = Menu::new().width(width);
                    for (i, label) in options().into_iter().enumerate() {
                        let on_pick = on_pick.clone();
                        menu = menu.item(
                            MenuItem::new(None, label)
                                .checked(selected == Some(i))
                                .on_select(move |app, window, cx| on_pick(app, i, window, cx)),
                        );
                    }
                    app.open_menu(menu, MenuAnchor::Below(bounds), window, cx);
                });
            })
            .into_any_element()
    }
}
