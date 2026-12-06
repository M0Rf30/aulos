//! A square cover: the image, or a placeholder note while there is none.

use std::sync::Arc;

use gpui::{Div, Image, ObjectFit, ParentElement, Rgba, Styled, StyledImage, div, img, px};

use super::icon::{Icon, icon};

/// A `size` px square with rounded corners. `image` is decoded by gpui in the background and
/// cached; until it is ready (or when there is none) the placeholder shows.
pub fn cover(image: Option<Arc<Image>>, size: f32, radius: f32, bg: Rgba, ink: Rgba) -> Div {
    let base = div()
        .relative()
        .flex_none()
        .size(px(size))
        .rounded(px(radius))
        .overflow_hidden()
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .child(icon(Icon::MusicNote, size * 0.38, true, ink));
    match image {
        Some(image) => base.child(
            img(image)
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .object_fit(ObjectFit::Cover),
        ),
        None => base,
    }
}
