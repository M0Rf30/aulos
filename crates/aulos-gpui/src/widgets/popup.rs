//! Popup menus: drawing the open [`Menu`](crate::overlay::Menu), opening one from a
//! right click ([`ContextMenuExt`]) or from a trigger's bounds ([`AnchorProbe`]).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Point, StatefulInteractiveElement, Styled, Window, anchored, canvas,
    deferred, div, point, px, relative,
};

use super::icon::{Icon, icon};
use crate::app::AulosApp;
use crate::overlay::{Menu, MenuAnchor, MenuEntry, MenuItem, Trailing};
use crate::theme::{FONT, ThemeExt, dp, radius};

const ROW_H: f32 = 30.0;
const SEPARATOR_H: f32 = 9.0;
const HEADING_H: f32 = 24.0;
const PAD: f32 = 4.0;
const SUB_WIDTH: f32 = 200.0;
const SUB_GAP: f32 = 6.0;
/// Tallest a submenu-free menu grows before it scrolls.
const MAX_PANEL_H: f32 = 340.0;

/// Measures where an element ended up: draw [`AnchorProbe::element`] as a child of the trigger
/// (it is invisible and zero-size), and read [`AnchorProbe::bounds`] in the click handler to
/// open a menu `Below` it.
#[derive(Clone, Default)]
pub struct AnchorProbe(Rc<Cell<Bounds<Pixels>>>);

impl AnchorProbe {
    pub fn new() -> Self {
        Self::default()
    }

    /// An absolutely positioned probe that fills its (relatively positioned) parent.
    pub fn element(&self) -> AnyElement {
        let cell = self.0.clone();
        canvas(move |bounds, _, _| cell.set(bounds), |_, _, _, _| {})
            .absolute()
            .size_full()
            .into_any_element()
    }

    pub fn bounds(&self) -> Bounds<Pixels> {
        self.0.get()
    }
}

/// `element.on_context_menu(app, |app, cx| menu)`: a right click opens the menu at the pointer.
pub trait ContextMenuExt: InteractiveElement + Sized {
    fn on_context_menu(
        self,
        app: Entity<AulosApp>,
        build: impl Fn(&mut AulosApp, &mut Context<AulosApp>) -> Menu + 'static,
    ) -> Self {
        self.on_mouse_down(MouseButton::Right, move |event, window, cx| {
            let position = event.position;
            app.update(cx, |app, cx| {
                let menu = build(app, cx);
                app.open_menu(menu, MenuAnchor::At(position), window, cx);
            });
            cx.stop_propagation();
        })
    }
}

impl<E: InteractiveElement + Sized> ContextMenuExt for E {}

fn entry_height(entry: &MenuEntry) -> f32 {
    match entry {
        MenuEntry::Item(_) => ROW_H,
        MenuEntry::Separator => SEPARATOR_H,
        MenuEntry::Heading(_) => HEADING_H,
    }
}

/// The open menu as an element for the root's overlay layer, or `None`.
pub fn render(
    app: &mut AulosApp,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) -> Option<AnyElement> {
    let open = app.overlays.menu.as_ref()?;
    let pal = cx.pal();
    let position: Point<Pixels> = match open.anchor {
        MenuAnchor::At(p) => p,
        MenuAnchor::Below(b) => point(b.left(), b.bottom() + dp(4.0).to_pixels(window.rem_size())),
    };
    let rem = window.rem_size();
    let flip_sub = position.x + (dp(open.menu.width + SUB_WIDTH + SUB_GAP)).to_pixels(rem)
        > window.viewport_size().width;
    let panel = panel(
        &open.menu.entries,
        open.menu.width,
        &[],
        open.sub,
        flip_sub,
        cx,
    );
    Some(
        deferred(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| app.close_menu(cx)),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|app, _, _, cx| app.close_menu(cx)),
                )
                .child(
                    anchored()
                        .position(position)
                        .snap_to_window_with_margin(px(8.0))
                        .child(
                            div()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .font_family(FONT)
                                .text_color(pal.text)
                                .child(panel),
                        ),
                ),
        )
        .priority(10)
        .into_any_element(),
    )
}

/// One panel of rows; `path` is the row path of its parent (empty for the main panel), `sub`
/// the row whose submenu is open.
fn panel(
    entries: &[MenuEntry],
    width: f32,
    path: &[usize],
    sub: Option<usize>,
    flip: bool,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = cx.pal();
    let mut column = div()
        .relative()
        .flex()
        .flex_col()
        .w(dp(width))
        .p(dp(PAD))
        .rounded(dp(10.0))
        .bg(pal.surface_3)
        .border_1()
        .border_color(pal.stroke_strong)
        .shadow_lg();
    let mut top = PAD;
    for (ix, entry) in entries.iter().enumerate() {
        let height = entry_height(entry);
        match entry {
            MenuEntry::Item(item) => {
                let mut row_path = path.to_vec();
                row_path.push(ix);
                column = column.child(row(item, &row_path, cx));
                if let (Some(entries), true) =
                    (item.submenu_entries(), sub == Some(ix) && path.is_empty())
                {
                    let child = panel(entries, SUB_WIDTH, &row_path, None, flip, cx);
                    let mut holder = div().absolute().top(dp(top - PAD - 1.0));
                    holder = if flip {
                        holder.right(relative(1.0)).mr(dp(SUB_GAP))
                    } else {
                        holder.left(relative(1.0)).ml(dp(SUB_GAP))
                    };
                    column = column.child(holder.child(child));
                }
            }
            MenuEntry::Separator => {
                column = column.child(div().h(dp(1.0)).my(dp(4.0)).bg(pal.line()));
            }
            MenuEntry::Heading(text) => {
                column = column.child(
                    div()
                        .h(dp(HEADING_H))
                        .px(dp(10.0))
                        .flex()
                        .items_center()
                        .text_size(dp(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_3)
                        .child(text.to_uppercase()),
                );
            }
        }
        top += height;
    }
    // A long plain list (languages, presets, genres) scrolls instead of running off the window.
    let plain = entries
        .iter()
        .all(|e| !matches!(e, MenuEntry::Item(i) if i.has_submenu()));
    if path.is_empty() && plain && top > MAX_PANEL_H {
        return column
            .id("menu-scroll")
            .max_h(dp(MAX_PANEL_H))
            .overflow_y_scroll()
            .into_any_element();
    }
    column.into_any_element()
}

fn row(item: &MenuItem, path: &[usize], cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = cx.pal();
    let ix = path[path.len() - 1];
    let top_level = path.len() == 1;
    let has_sub = item.has_submenu();
    let color = if item.danger { pal.danger } else { pal.text };
    let path_owned = path.to_vec();
    let mut el = div()
        .id(("menu-row", path.iter().fold(0usize, |a, p| a * 64 + p + 1)))
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(10.0))
        .h(dp(ROW_H))
        .px(dp(10.0))
        .rounded(dp(radius::SM))
        .text_size(dp(13.0))
        .text_color(color)
        .child(
            div()
                .w(dp(16.0))
                .flex()
                .items_center()
                .justify_center()
                .children(item.icon.map(|i| {
                    icon(
                        i,
                        15.0,
                        false,
                        if item.danger { pal.danger } else { pal.text_2 },
                    )
                })),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(item.label.clone()),
        );
    el = match &item.trailing {
        Trailing::None => el,
        Trailing::Key(hint) => el.child(
            div()
                .text_size(dp(11.0))
                .text_color(pal.text_3)
                .child(hint.clone()),
        ),
        Trailing::Check => el.child(icon(Icon::Check, 14.0, false, pal.text)),
    };
    if has_sub {
        el = el.child(icon(Icon::CaretRight, 12.0, false, pal.text_3));
    }
    if !item.enabled {
        return el.opacity(0.45).into_any_element();
    }
    el = el.cursor_pointer().hover(move |s| s.bg(pal.hover));
    if top_level {
        // Hovering a row opens its submenu (or closes the one showing).
        el = el.on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
            if !*hovered {
                return;
            }
            if let Some(open) = app.overlays.menu.as_mut() {
                let sub = has_sub.then_some(ix);
                if open.sub != sub {
                    open.sub = sub;
                    cx.notify();
                }
            }
        }));
    }
    if !has_sub {
        el = el.on_click(cx.listener(move |app, _, window, cx| {
            app.pick_menu_item(&path_owned, window, cx);
        }));
    }
    el.into_any_element()
}
