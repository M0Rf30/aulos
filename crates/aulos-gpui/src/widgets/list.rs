//! Scroll lists. gpui's `uniform_list` virtualises equal-height rows; these helpers fix the
//! boilerplate (id, scroll handle, full-size flex child).

use std::ops::Range;

use gpui::{AnyElement, App, IntoElement, Styled, UniformListScrollHandle, Window, uniform_list};

/// A virtualised list of `count` rows of equal height. `render_rows` builds the rows of the
/// visible `range`; it runs on every frame, so keep it cheap and clone only what the rows
/// need.
pub fn uniform_rows<R: IntoElement>(
    id: &'static str,
    count: usize,
    scroll: &UniformListScrollHandle,
    render_rows: impl 'static + Fn(Range<usize>, &mut Window, &mut App) -> Vec<R>,
) -> AnyElement {
    uniform_list(id, count, render_rows)
        .track_scroll(scroll)
        .size_full()
        .into_any_element()
}
