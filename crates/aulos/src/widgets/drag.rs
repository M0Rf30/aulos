//! Drag and drop of list rows (queue and playlist reordering).
//!
//! A row is made draggable with [`draggable`]; the list's rows are drop targets through
//! `on_drop::<RowDrag>`. [`DragPreview`] is the floating label under the pointer.
//!
//! gpui's `on_drag` follows the mouse, so on touch a row is reordered through its grip instead:
//! [`TouchReorder`] tracks which row the finger is over and where the drop lands.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, context::AppContextEntity as _, Bounds, Context, DragMoveEvent, ElementId,
    InteractiveElement, IntoElement, ListState, ParentElement, Pixels, Render, SharedString,
    StatefulInteractiveElement, Styled, TouchPhase, Window, canvas, div, px,
};

use super::gesture;
use crate::theme::{Accent, ThemeExt, dp, font, radius};

/// How close to the list's top or bottom edge (dp) a dragged finger starts scrolling it.
const EDGE: f32 = 56.0;
/// The scroll step (dp per frame) with the finger at the very edge.
const EDGE_STEP: f32 = 14.0;

/// Edge zone (dp) and scroll step (dp per move event) of a mouse drag near a list's edge.
const DRAG_EDGE: f32 = 36.0;
const DRAG_STEP: f32 = 12.0;

/// What travels while a row is dragged: where it came from and what to show.
#[derive(Clone, Debug)]
pub struct RowDrag {
    /// Which list the row belongs to (so a queue row dropped on a playlist is not a reorder).
    pub list: &'static str,
    pub from: usize,
    pub label: SharedString,
}

/// What travels while library rows are dragged out of a list: the rows themselves, for the
/// queue (to append them) and a playlist (to add them).
#[derive(Clone)]
pub struct TrackDrag {
    pub tracks: std::sync::Arc<Vec<std::sync::Arc<aulos_core::library::Track>>>,
    pub label: SharedString,
}

/// Makes `row` start a [`TrackDrag`] when dragged.
pub fn drag_tracks<E>(row: E, drag: TrackDrag) -> AnyElement
where
    E: StatefulInteractiveElement + IntoElement + 'static,
{
    row.on_drag(drag, |drag, _offset, _window, cx: &mut App| {
        let label = drag.label.clone();
        cx.new(|_| DragPreview { label })
    })
    .into_any_element()
}

/// The floating chip that follows the pointer during a [`RowDrag`].
pub struct DragPreview {
    label: SharedString,
}

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = cx.pal();
        div()
            .px(dp(10.0))
            .py(dp(6.0))
            .rounded(dp(radius::MD))
            .bg(pal.surface_3)
            .border_1()
            .border_color(pal.stroke_strong)
            .text_color(pal.text)
            .font_family(font())
            .text_size(dp(13.0))
            .child(self.label.clone())
    }
}

/// Makes `row` start a [`RowDrag`] when dragged.
pub fn draggable<E>(row: E, drag: RowDrag) -> AnyElement
where
    E: StatefulInteractiveElement + IntoElement + 'static,
{
    row.on_drag(drag, |drag, _offset, _window, cx: &mut App| {
        let label = drag.label.clone();
        cx.new(|_| DragPreview { label })
    })
    .into_any_element()
}

/// The insertion slot (for [`drop_target`]) of a row dragged from `from` and let go over
/// the row `over`: after it when moving down, before it when moving up.
pub fn drop_slot(from: usize, over: usize) -> usize {
    if from < over { over + 1 } else { over }
}

/// The index a dragged row ends up at when it is dropped into insert `slot` (the gap before row
/// `slot`; `n` is the gap after the last row), or `None` when the drop leaves it where it was.
/// Removing the row first shifts every later slot down by one.
pub fn drop_target(from: usize, slot: usize) -> Option<usize> {
    let to = if slot > from { slot - 1 } else { slot };
    (to != from).then_some(to)
}

/// Whether a row dragged from `from` and let go on row `over` lands below it (moving down) rather
/// than above it: the side of `over` that gets the drop line.
pub fn lands_below(from: usize, over: usize) -> bool {
    from < over
}

/// Makes `row` (row `index` of the reorderable list `list`) draggable and a drop target, and
/// marks the drop: the lifted row dims and a line in the accent colour shows on the side of the
/// row it would land on, for a mouse drag ([`RowDrag`]) and for a touch reorder (`reorder`).
/// `on_move(from, to)` is called with the indices of the move once a row is dropped (a drop that
/// would not move it is not reported).
pub fn reorderable<E>(
    row: E,
    list: &'static str,
    index: usize,
    label: SharedString,
    reorder: &TouchReorder,
    accent: Accent,
    on_move: impl Fn(usize, usize, &mut App) + 'static,
) -> AnyElement
where
    E: StatefulInteractiveElement + InteractiveElement + Styled + IntoElement + 'static,
{
    let lifted = reorder.from() == Some(index);
    let touch_over = reorder.over().filter(|over| *over == index && !lifted);
    let touch_from = reorder.from();
    let fill = accent.fill;
    let row = if lifted { row.opacity(0.45) } else { row };
    let row = match (touch_over, touch_from) {
        (Some(_), Some(from)) => {
            let row = row.border_color(fill);
            if lands_below(from, index) {
                row.border_b_2()
            } else {
                row.border_t_2()
            }
        }
        _ => row,
    };
    let row = row
        .on_drag_over::<RowDrag>(move |style, drag, _, _| {
            if drag.list != list || drag.from == index {
                return style;
            }
            let style = style.border_color(fill);
            if lands_below(drag.from, index) {
                style.border_b_2()
            } else {
                style.border_t_2()
            }
        })
        .on_drop::<RowDrag>(move |drag, _, cx| {
            if drag.list != list {
                return;
            }
            if let Some(to) = drop_target(drag.from, drop_slot(drag.from, index)) {
                on_move(drag.from, to, cx);
            }
        });
    draggable(
        row,
        RowDrag {
            list,
            from: index,
            label,
        },
    )
}

/// Scrolls `list` while a row of `drag_list` is dragged near its top or bottom edge: set on the
/// list's container.
pub fn auto_scroll<T, E>(
    container: E,
    drag_list: &'static str,
    list: ListState,
    cx: &mut Context<T>,
) -> E
where
    T: 'static,
    E: InteractiveElement,
{
    container.on_drag_move::<RowDrag>(cx.listener(
        move |_: &mut T, event: &DragMoveEvent<RowDrag>, window, cx| {
            if event.drag(cx).list != drag_list {
                return;
            }
            let edge = dp(DRAG_EDGE).to_pixels(window.rem_size());
            let step = dp(DRAG_STEP).to_pixels(window.rem_size());
            let y = event.event.position.y;
            if y < event.bounds.top() + edge {
                list.scroll_by(-step);
            } else if y > event.bounds.bottom() - edge {
                list.scroll_by(step);
            }
            cx.notify();
        },
    ))
}

#[derive(Default)]
struct Reorder {
    /// The visible rows' bounds this frame (window coordinates).
    rows: Vec<(usize, Bounds<Pixels>)>,
    viewport: Bounds<Pixels>,
    from: Option<usize>,
    over: Option<usize>,
    pointer_y: Pixels,
}

/// Touch reordering of a list: rows record where they are ([`row_probe`](Self::row_probe)), a
/// grip ([`handle`](Self::handle)) claims the finger and follows it, and the page reads
/// [`from`](Self::from) / [`over`](Self::over) to style the rows. Cheap to clone.
#[derive(Clone, Default)]
pub struct TouchReorder(Rc<RefCell<Reorder>>);

impl TouchReorder {
    /// Forget last frame's rows; call where the list is built, before its rows are.
    pub fn begin_frame(&self) {
        self.0.borrow_mut().rows.clear();
    }

    /// Draw as a child of the (relatively positioned) list container: its bounds are what the
    /// edge auto-scroll measures against.
    pub fn viewport_probe(&self) -> AnyElement {
        let state = self.0.clone();
        canvas(
            move |bounds, _, _| state.borrow_mut().viewport = bounds,
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    /// Draw as a child of the (relatively positioned) row `index`.
    pub fn row_probe(&self, index: usize) -> AnyElement {
        let state = self.0.clone();
        canvas(
            move |bounds, _, _| state.borrow_mut().rows.push((index, bounds)),
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    /// The row being dragged.
    pub fn from(&self) -> Option<usize> {
        self.0.borrow().from
    }

    /// The row the finger is over (a drop lands next to it), other than the dragged one.
    pub fn over(&self) -> Option<usize> {
        let state = self.0.borrow();
        state.over.filter(|over| Some(*over) != state.from)
    }

    /// The grip of row `index`: an absolute child that claims a touch starting on it. Letting go
    /// calls `on_drop(from, slot)`, `slot` being the insertion point of [`drop_slot`].
    pub fn handle(
        &self,
        key: impl Into<ElementId>,
        index: usize,
        on_drop: impl Fn(usize, usize, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let state = self.0.clone();
        gesture::touch_drag_zone(key, move |update, window, cx| {
            match update.phase {
                TouchPhase::Started => {
                    let mut st = state.borrow_mut();
                    st.from = Some(index);
                    st.over = Some(index);
                    st.pointer_y = update.position.y;
                    log::debug!(target: "aulos::touch", "reorder: lifted row {index}");
                }
                TouchPhase::Moved => {
                    let mut st = state.borrow_mut();
                    st.pointer_y = update.position.y;
                    st.over = gesture::nearest_row(&st.rows, update.position.y).or(st.over);
                }
                TouchPhase::Ended | TouchPhase::Cancelled => {
                    let (from, over) = {
                        let mut st = state.borrow_mut();
                        let done = (st.from.take(), st.over.take());
                        st.pointer_y = px(0.0);
                        done
                    };
                    if let (TouchPhase::Ended, Some(from), Some(over)) = (update.phase, from, over)
                    {
                        let slot = drop_slot(from, over);
                        log::debug!(target: "aulos::touch", "reorder: row {from} dropped over {over}");
                        on_drop(from, slot, window, cx);
                    }
                }
            }
            window.refresh();
        })
    }

    /// Scrolls the list while the finger is near its top or bottom edge, `scroll` taking the
    /// distance (negative is up). Call from the page render; it asks for the next frame itself.
    pub fn tick(&self, window: &mut Window, scroll: impl FnOnce(Pixels)) {
        let st = self.0.borrow();
        if st.from.is_none() || st.viewport.size.height <= px(0.0) {
            return;
        }
        let rem = window.rem_size();
        let edge = dp(EDGE).to_pixels(rem);
        let step = dp(EDGE_STEP).to_pixels(rem);
        let (top, bottom) = (st.viewport.top(), st.viewport.bottom());
        let y = st.pointer_y;
        let distance = if y < top + edge {
            -step * ((top + edge - y) / edge).clamp(0.0, 1.0)
        } else if y > bottom - edge {
            step * ((y - (bottom - edge)) / edge).clamp(0.0, 1.0)
        } else {
            return;
        };
        drop(st);
        scroll(distance);
        window.request_animation_frame();
    }
}

#[cfg(test)]
mod tests {
    use super::{drop_slot, drop_target, lands_below};

    /// Applies the move the way `Vec`-backed lists (queue, playlists) do.
    fn dropped(rows: &[char], from: usize, over: usize) -> Vec<char> {
        let mut v = rows.to_vec();
        if let Some(to) = drop_target(from, drop_slot(from, over)) {
            let row = v.remove(from);
            v.insert(to, row);
        }
        v
    }

    #[test]
    fn dropping_on_a_row_lands_on_the_side_the_line_shows() {
        let rows = ['a', 'b', 'c', 'd'];
        // Down: after the row, and the line is below it.
        assert_eq!(dropped(&rows, 0, 2), ['b', 'c', 'a', 'd']);
        assert!(lands_below(0, 2));
        // Up: before the row, and the line is above it.
        assert_eq!(dropped(&rows, 3, 1), ['a', 'd', 'b', 'c']);
        assert!(!lands_below(3, 1));
        // The last row can be dropped past the end.
        assert_eq!(dropped(&rows, 0, 3), ['b', 'c', 'd', 'a']);
    }

    #[test]
    fn dropping_beside_itself_is_not_a_move() {
        assert_eq!(drop_target(2, 2), None);
        assert_eq!(drop_target(2, 3), None);
        assert_eq!(drop_target(0, 0), None);
        let rows = ['a', 'b', 'c'];
        assert_eq!(dropped(&rows, 1, 1), rows);
        // The next row's neighbour slot is the same place.
        assert_eq!(dropped(&rows, 1, 2).first(), Some(&'a'));
    }

    #[test]
    fn dropping_into_a_slot_lands_the_row_there() {
        let rows = ['a', 'b', 'c', 'd'];
        let at = |from, slot| {
            let mut v = rows.to_vec();
            if let Some(to) = drop_target(from, slot) {
                let row = v.remove(from);
                v.insert(to, row);
            }
            v
        };
        assert_eq!(at(0, 3), ['b', 'c', 'a', 'd']);
        assert_eq!(at(0, 4), ['b', 'c', 'd', 'a']);
        assert_eq!(at(3, 0), ['d', 'a', 'b', 'c']);
        assert_eq!(at(2, 1), ['a', 'c', 'b', 'd']);
    }

    #[test]
    fn dropping_down_lands_after_the_row() {
        assert_eq!(drop_slot(1, 4), 5);
    }

    #[test]
    fn dropping_up_lands_before_the_row() {
        assert_eq!(drop_slot(4, 1), 1);
    }

    #[test]
    fn dropping_on_itself_is_the_row_s_own_slot() {
        assert_eq!(drop_slot(3, 3), 3);
    }
}
