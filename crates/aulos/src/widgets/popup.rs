//! Popup menus: drawing the open [`Menu`](crate::overlay::Menu), opening one from a
//! right click ([`ContextMenuExt`]) or from a trigger's bounds ([`AnchorProbe`]).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, Bounds, Context, Edges, Entity, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Pixels, Point, Role, ScrollHandle,
    StatefulInteractiveElement, Styled, Window, anchored, canvas, deferred, div, point, px,
    relative,
};

use super::gesture;
use super::icon::{Icon, icon};
use super::sheet::{BottomSheet, SheetHeight};
use crate::app::AulosApp;
use crate::overlay::{Menu, MenuAnchor, MenuEntry, MenuItem, Trailing};
use crate::theme::{Palette, ThemeExt, dp, font, radius};

const ROW_H: f32 = 30.0;
const SEPARATOR_H: f32 = 9.0;
const HEADING_H: f32 = 24.0;
const PAD: f32 = 4.0;
const SUB_WIDTH: f32 = 200.0;
/// Widest panel; longer entries are cut.
const MAX_PANEL_W: f32 = 340.0;
const SUB_GAP: f32 = 6.0;
/// Tallest a submenu, or a menu without one, grows before it scrolls.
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

/// `element.on_context_menu(app, |app, cx| menu)`: a right click opens the menu at the pointer;
/// on touch a long press does, at the press point (the element is tinted while the finger is
/// down, and the press is claimed so it neither taps nor scrolls).
pub trait ContextMenuExt: InteractiveElement + ParentElement + Sized {
    fn on_context_menu(
        self,
        app: Entity<AulosApp>,
        build: impl Fn(&mut AulosApp, &mut Context<AulosApp>) -> Menu + 'static,
    ) -> Self {
        self.on_context_menu_rounded(app, radius::MD, build)
    }

    /// [`on_context_menu`](Self::on_context_menu) for an element whose corners are rounded by
    /// `radius` dp (the long-press tint follows them).
    fn on_context_menu_rounded(
        self,
        app: Entity<AulosApp>,
        radius: f32,
        build: impl Fn(&mut AulosApp, &mut Context<AulosApp>) -> Menu + 'static,
    ) -> Self {
        let build = Rc::new(build);
        let open = {
            let (app, build) = (app, build);
            move |position: Point<Pixels>, window: &mut Window, cx: &mut gpui::App| {
                app.update(cx, |app, cx| {
                    let menu = build(app, cx);
                    app.open_menu(menu, MenuAnchor::At(position), window, cx);
                });
            }
        };
        let open = Rc::new(open);
        let long_open = open.clone();
        self.on_mouse_down(MouseButton::Right, move |event, window, cx| {
            open(event.position, window, cx);
            cx.stop_propagation();
        })
        .child(gesture::long_press_zone(
            "context-menu-press",
            radius,
            move |position, window, cx| long_open(position, window, cx),
        ))
    }
}

impl<E: InteractiveElement + ParentElement + Sized> ContextMenuExt for E {}

/// A number that tells the rows of a menu apart by their path (row, then submenu row). Each step
/// takes 32 bits, so unlike a base-64 fold two paths never meet, however long the menu.
fn path_id(path: &[usize]) -> u64 {
    path.iter()
        .fold(0u64, |id, &ix| (id << 32) | (ix as u64 + 1))
}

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
    if app.compact() {
        return render_sheet(app, window, cx);
    }
    let open = app.overlays.menu.as_ref()?;
    let pal = cx.pal();
    // gpui keeps the panel inside the window, not inside the system bars: leave their insets
    // (a notch, the status bar) and 8 dp clear on every side.
    let insets = window.insets().effective();
    let margin = Edges {
        top: insets.top.max(px(0.0)) + px(8.0),
        right: insets.right.max(px(0.0)) + px(8.0),
        bottom: insets.bottom.max(px(0.0)) + px(8.0),
        left: insets.left.max(px(0.0)) + px(8.0),
    };
    let position: Point<Pixels> = match open.anchor {
        MenuAnchor::At(p) => p,
        MenuAnchor::Below(b) => point(b.left(), b.bottom() + dp(4.0).to_pixels(window.rem_size())),
    };
    let rem = window.rem_size();
    let width = panel_width(&open.menu.entries, open.menu.width);
    let sub_width = open
        .menu
        .entries
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item(item) => item.submenu_entries(),
            _ => None,
        })
        .map(|entries| panel_width(entries, SUB_WIDTH))
        .fold(SUB_WIDTH, f32::max);
    let submenu = Submenu {
        flip: position.x + (dp(width + sub_width + SUB_GAP)).to_pixels(rem)
            > window.viewport_size().width,
        margin,
        scroll: open.sub_scroll.clone(),
    };
    let panel = panel(
        &open.menu.entries,
        width,
        &[],
        Cursors {
            row: open.cursor,
            sub: open.sub,
            sub_row: open.sub_cursor,
        },
        Some(&open.scroll),
        &submenu,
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
                        .snap_to_window_with_margin(margin)
                        .child(div().font_family(font()).text_color(pal.text).child(panel)),
                ),
        )
        .priority(10)
        .into_any_element(),
    )
}

/// Where the cursors are: the highlighted row of the panel being drawn, the row whose submenu
/// is open, and the highlighted row of that submenu.
#[derive(Clone, Copy)]
struct Cursors {
    row: Option<usize>,
    sub: Option<usize>,
    sub_row: Option<usize>,
}

/// How a submenu is put beside its row: on which side, how far from the window's edges, and
/// the scroll position of a long one.
struct Submenu {
    flip: bool,
    margin: Edges<Pixels>,
    scroll: ScrollHandle,
}

/// The width in dp a panel needs for its longest entry (estimated from its text), at least
/// `min` and at most [`MAX_PANEL_W`].
fn panel_width(entries: &[MenuEntry], min: f32) -> f32 {
    let text = |s: &str, narrow: f32, wide: f32| -> f32 {
        s.chars()
            .map(|c| if c >= '\u{1100}' { wide } else { narrow })
            .sum()
    };
    entries
        .iter()
        .map(|entry| match entry {
            MenuEntry::Item(item) => {
                let trailing = match &item.trailing {
                    Trailing::None => 0.0,
                    Trailing::Key(hint) => text(hint, 6.5, 12.0) + 10.0,
                    Trailing::Check => 24.0,
                };
                let caret = if item.has_submenu() { 22.0 } else { 0.0 };
                text(&item.label, 7.2, 14.0) + 56.0 + trailing + caret
            }
            MenuEntry::Heading(heading) => text(heading, 8.0, 12.0) + 30.0,
            MenuEntry::Separator => 0.0,
        })
        .fold(min, f32::max)
        .min(MAX_PANEL_W.max(min))
}

/// One panel of rows; `path` is the row path of its parent (empty for the main panel).
fn panel(
    entries: &[MenuEntry],
    width: f32,
    path: &[usize],
    cursors: Cursors,
    scroll: Option<&ScrollHandle>,
    submenu: &Submenu,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = cx.pal();
    let sub = cursors.sub;
    let mut column = div()
        .id(("menu-panel", path_id(path)))
        .role(Role::Menu)
        .relative()
        .flex()
        .flex_col()
        .w(dp(width))
        .p(dp(PAD))
        .rounded(dp(10.0))
        .bg(pal.surface_3)
        .border_1()
        .border_color(pal.stroke_strong)
        .shadow_lg()
        .flex_none()
        // A press on a panel is not one outside the menu. Each panel says so itself: a submenu
        // lies outside the bounds of the panel it hangs from.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
    let mut top = PAD;
    for (ix, entry) in entries.iter().enumerate() {
        let height = entry_height(entry);
        match entry {
            MenuEntry::Item(item) => {
                let mut row_path = path.to_vec();
                row_path.push(ix);
                column = column.child(row(item, &row_path, cursors.row == Some(ix), cx));
                if let (Some(entries), true) =
                    (item.submenu_entries(), sub == Some(ix) && path.is_empty())
                {
                    let inner = Cursors {
                        row: cursors.sub_row,
                        sub: None,
                        sub_row: None,
                    };
                    let width = panel_width(entries, SUB_WIDTH);
                    let child = panel(
                        entries,
                        width,
                        &row_path,
                        inner,
                        Some(&submenu.scroll),
                        submenu,
                        cx,
                    );
                    let mut holder = div().absolute().top(dp(top - PAD - 1.0));
                    // Near the bottom of the window the submenu moves up to stay inside.
                    let mut fit = anchored().snap_to_window_with_margin(submenu.margin);
                    if submenu.flip {
                        holder = holder.right(relative(1.0)).mr(dp(SUB_GAP));
                        fit = fit.anchor(Anchor::TopRight);
                    } else {
                        holder = holder.left(relative(1.0)).ml(dp(SUB_GAP));
                    }
                    column = column.child(holder.child(fit.child(child)));
                }
            }
            MenuEntry::Separator => {
                column = column.child(div().h(dp(1.0)).my(dp(4.0)).bg(pal.line));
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
    if plain && top > MAX_PANEL_H {
        let column = column.max_h(dp(MAX_PANEL_H)).overflow_y_scroll();
        return match scroll {
            Some(handle) => column.track_scroll(handle),
            None => column,
        }
        .into_any_element();
    }
    column.into_any_element()
}

fn row(
    item: &MenuItem,
    path: &[usize],
    highlighted: bool,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = cx.pal();
    let ix = path[path.len() - 1];
    let top_level = path.len() == 1;
    let has_sub = item.has_submenu();
    let color = if item.danger { pal.danger } else { pal.text };
    let path_owned = path.to_vec();
    let mut el = div()
        .id(("menu-row", path_id(path)))
        .role(Role::MenuItem)
        .aria_label(item.label.clone())
        .aria_disabled(!item.enabled)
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
    el = el.cursor_pointer().hover_style(move |s| s.bg(pal.hover));
    if highlighted {
        el = el.bg(pal.hover);
    }
    // The pointer takes the keyboard cursor along; hovering a top-level row also opens its
    // submenu (or closes the one showing).
    el = el.on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
        if !*hovered {
            return;
        }
        if let Some(open) = app.overlays.menu.as_mut() {
            if top_level {
                let sub = has_sub.then_some(ix);
                if open.sub != sub || open.cursor != Some(ix) || open.sub_cursor.is_some() {
                    open.sub = sub;
                    open.cursor = Some(ix);
                    open.sub_cursor = None;
                    cx.notify();
                }
            } else if open.sub_cursor != Some(ix) {
                open.sub_cursor = Some(ix);
                cx.notify();
            }
        }
    }));
    if !has_sub {
        el = el.on_click(cx.listener(move |app, _, window, cx| {
            app.pick_menu_item(&path_owned, window, cx);
        }));
    }
    el.into_any_element()
}

// -- the bottom-sheet form (compact widths) -----------------------------------------------------

/// Height of a sheet row: a comfortable touch target.
const SHEET_ROW_H: f32 = 56.0;
/// The tallest a menu sheet grows, as a share of the window.
const SHEET_MAX_SHARE: f32 = 0.7;

/// The open menu as a bottom sheet: grab handle, 56 dp rows and no key hints, over a scrim. A
/// row with a submenu replaces the list by the submenu (with a way back) instead of flying out
/// sideways.
fn render_sheet(
    app: &mut AulosApp,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) -> Option<AnyElement> {
    let open = app.overlays.menu.as_ref()?;
    let pal = cx.pal();
    let (entries, path, parent): (&[MenuEntry], Vec<usize>, Option<&MenuItem>) =
        match open.sub.and_then(|ix| match open.menu.entries.get(ix) {
            Some(MenuEntry::Item(item)) => item.submenu_entries().map(|e| (ix, e, item)),
            _ => None,
        }) {
            Some((ix, entries, item)) => (entries, vec![ix], Some(item)),
            None => (&open.menu.entries, Vec::new(), None),
        };
    let mut body = div()
        .flex()
        .flex_col()
        .w_full()
        .pb(dp(8.0))
        .font_family(font())
        .text_color(pal.text);
    if let Some(item) = parent {
        body = body.child(back_row(&item.label, &pal, cx));
    }
    for (ix, entry) in entries.iter().enumerate() {
        body = match entry {
            MenuEntry::Item(item) => {
                let mut row_path = path.clone();
                row_path.push(ix);
                let highlighted = if parent.is_none() {
                    open.cursor == Some(ix)
                } else {
                    open.sub_cursor == Some(ix)
                };
                body.child(sheet_row(
                    item,
                    ix,
                    &row_path,
                    parent.is_none(),
                    highlighted,
                    &pal,
                    cx,
                ))
            }
            MenuEntry::Separator => {
                body.child(div().h(dp(1.0)).my(dp(4.0)).mx(dp(16.0)).bg(pal.line))
            }
            MenuEntry::Heading(text) => body.child(
                div()
                    .h(dp(40.0))
                    .px(dp(20.0))
                    .flex()
                    .items_end()
                    .pb(dp(6.0))
                    .text_size(dp(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_3)
                    .child(text.to_uppercase()),
            ),
        };
    }
    let rem = f32::from(window.rem_size());
    let window_h = f32::from(window.viewport_size().height) / rem * 16.0;
    let inset_bottom = f32::from(window.insets().effective().bottom.max(px(0.0))) / rem * 16.0;
    let this = cx.entity();
    let sheet = BottomSheet {
        id: "menu-sheet",
        serial: open.serial,
        height: SheetHeight::Fit(window_h * SHEET_MAX_SHARE),
        inset_bottom,
        reduce_motion: app.session.config.config.reduce_motion,
        body: body.into_any_element(),
    }
    .render(&pal, window, cx, move |_, cx| {
        this.update(cx, |app, cx| app.close_menu(cx));
    });
    Some(deferred(sheet).priority(10).into_any_element())
}

fn back_row(label: &str, pal: &Palette, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = *pal;
    div()
        .id("menu-sheet-back")
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(16.0))
        .h(dp(SHEET_ROW_H))
        .px(dp(20.0))
        .text_size(dp(16.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.text)
        .active_style(move |s| s.bg(pal.hover))
        .child(icon(Icon::CaretLeft, 20.0, false, pal.text_2))
        .child(div().flex_1().min_w_0().truncate().child(label.to_owned()))
        .on_click(cx.listener(|app, _, _, cx| {
            if let Some(open) = app.overlays.menu.as_mut() {
                open.sub = None;
                open.sub_cursor = None;
                cx.notify();
            }
        }))
        .into_any_element()
}

fn sheet_row(
    item: &MenuItem,
    ix: usize,
    path: &[usize],
    top_level: bool,
    highlighted: bool,
    pal: &Palette,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = *pal;
    let color = if item.danger { pal.danger } else { pal.text };
    let path_owned = path.to_vec();
    let has_sub = item.has_submenu();
    let mut el = div()
        .id(("menu-sheet-row", path_id(path)))
        .role(Role::MenuItem)
        .aria_label(item.label.clone())
        .aria_disabled(!item.enabled)
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(16.0))
        .h(dp(SHEET_ROW_H))
        .px(dp(20.0))
        .text_size(dp(16.0))
        .text_color(color)
        .child(
            div()
                .w(dp(24.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .children(item.icon.map(|i| {
                    icon(
                        i,
                        22.0,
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
    if matches!(item.trailing, Trailing::Check) {
        el = el.child(icon(Icon::Check, 20.0, false, pal.text));
    }
    if has_sub {
        el = el.child(icon(Icon::CaretRight, 18.0, false, pal.text_3));
    }
    if !item.enabled {
        return el.opacity(0.45).into_any_element();
    }
    el = el.active_style(move |s| s.bg(pal.hover));
    if highlighted {
        el = el.bg(pal.hover);
    }
    if has_sub && top_level {
        el.on_click(cx.listener(move |app, _, _, cx| {
            if let Some(open) = app.overlays.menu.as_mut() {
                open.cursor = Some(ix);
                open.sub = Some(ix);
                cx.notify();
            }
        }))
        .into_any_element()
    } else {
        el.on_click(cx.listener(move |app, _, window, cx| {
            app.pick_menu_item(&path_owned, window, cx);
        }))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::path_id;

    #[test]
    fn row_ids_are_unique_across_rows_and_submenus() {
        // The old base-64 fold made row 64 of a menu the same as row 0 of the submenu of row 0.
        let mut seen = HashSet::new();
        for row in 0..200 {
            assert!(seen.insert(path_id(&[row])), "row {row}");
            for sub in 0..200 {
                assert!(seen.insert(path_id(&[row, sub])), "row {row} sub {sub}");
            }
        }
    }
}
