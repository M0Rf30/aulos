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
    AnyElement, App, AppContext as _, Bounds, Context, ElementId, IntoElement, ParentElement,
    Pixels, Render, SharedString, StatefulInteractiveElement, Styled, TouchPhase, Window, canvas,
    div, px,
};

use super::gesture;
use crate::theme::{ThemeExt, dp, font, radius};

/// How close to the list's top or bottom edge (dp) a dragged finger starts scrolling it.
const EDGE: f32 = 56.0;
/// The scroll step (dp per frame) with the finger at the very edge.
const EDGE_STEP: f32 = 14.0;

/// What travels while a row is dragged: where it came from and what to show.
#[derive(Clone, Debug)]
pub struct RowDrag {
    /// Which list the row belongs to (so a queue row dropped on a playlist is not a reorder).
    pub list: &'static str,
    pub from: usize,
    pub label: SharedString,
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

/// The insertion slot (for `views::drop_target`) of a row dragged from `from` and let go over
/// the row `over`: after it when moving down, before it when moving up.
pub fn drop_slot(from: usize, over: usize) -> usize {
    if from < over { over + 1 } else { over }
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
    use super::drop_slot;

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
