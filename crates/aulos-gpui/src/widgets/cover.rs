//! Covers: the image cache and the square/round cover element.
//!
//! [`CoverCache`] owns every picture the views draw: album thumbnails (encoded bytes the core
//! keeps, wrapped as gpui `Image`s and bounded by an LRU), artist photos and online icons
//! (decoded RGBA). Pages never touch it directly: `AulosApp::cover_image(key, cx)`,
//! `artist_photo(name)` and `online_icon(url)` return what [`cover`] takes.

use gpui::ColorExt as _;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use aulos_core::library::covers::{CoverStore, CoverThumb};
use gpui::{
    App, Div, FontWeight, Image, ImageFormat, ImageSource, ObjectFit, ParentElement, RenderImage,
    Styled, StyledImage, div, img, linear_color_stop, linear_gradient,
};

use super::icon::{Icon, icon};
use crate::theme::{Palette, dp, oklch};

/// Thumbnails kept as gpui images at once; the least recently drawn go first.
const MAX_THUMBS: usize = 640;

#[derive(Default)]
pub struct CoverCache {
    thumbs: HashMap<String, (Arc<Image>, u64)>,
    tick: u64,
    photos: HashMap<String, Arc<RenderImage>>,
    icons: HashMap<String, Arc<RenderImage>>,
}

impl CoverCache {
    /// The thumbnail of album `key`, made from the core's `store` on first use.
    pub fn thumb(&mut self, key: &str, store: &CoverStore, cx: &mut App) -> Option<Arc<Image>> {
        self.tick += 1;
        if let Some((image, used)) = self.thumbs.get_mut(key) {
            *used = self.tick;
            return Some(Arc::clone(image));
        }
        let image = image_of(store.get(key)?);
        if self.thumbs.len() >= MAX_THUMBS {
            self.evict(cx);
        }
        self.thumbs
            .insert(key.to_owned(), (Arc::clone(&image), self.tick));
        Some(image)
    }

    /// Drops the older half of the thumbnails (and their decoded textures).
    fn evict(&mut self, cx: &mut App) {
        let mut ticks: Vec<u64> = self.thumbs.values().map(|(_, t)| *t).collect();
        ticks.sort_unstable();
        let cutoff = ticks[ticks.len() / 2];
        self.thumbs.retain(|_, (image, used)| {
            let keep = *used > cutoff;
            if !keep {
                Arc::clone(image).remove_asset(cx);
            }
            keep
        });
    }

    pub fn remove_thumb(&mut self, key: &str, cx: &mut App) {
        if let Some((image, _)) = self.thumbs.remove(key) {
            image.remove_asset(cx);
        }
    }

    pub fn clear_thumbs(&mut self, cx: &mut App) {
        for (_, (image, _)) in self.thumbs.drain() {
            image.remove_asset(cx);
        }
    }

    pub fn photo(&self, name: &str) -> Option<Arc<RenderImage>> {
        self.photos.get(name).cloned()
    }

    pub fn icon(&self, url: &str) -> Option<Arc<RenderImage>> {
        self.icons.get(url).cloned()
    }

    /// Stores a decoded artist photo; the one it replaces is freed from the window's atlas.
    pub fn add_photo(&mut self, name: String, image: Arc<RenderImage>) -> Option<Arc<RenderImage>> {
        self.photos.insert(name, image)
    }

    pub fn add_icon(&mut self, url: String, image: Arc<RenderImage>) -> Option<Arc<RenderImage>> {
        self.icons.insert(url, image)
    }

    pub fn clear_photos(&mut self) -> Vec<Arc<RenderImage>> {
        self.photos.drain().map(|(_, image)| image).collect()
    }
}

fn image_of(thumb: &CoverThumb) -> Arc<Image> {
    let format = if thumb.encoded.starts_with(&[0xFF, 0xD8]) {
        ImageFormat::Jpeg
    } else {
        ImageFormat::Png
    };
    Arc::new(Image::from_bytes(format, thumb.encoded.to_vec()))
}

/// Straight RGBA pixels as a gpui `RenderImage` (which wants BGRA).
pub fn render_image(width: u32, height: u32, mut rgba: Vec<u8>) -> Option<Arc<RenderImage>> {
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let buffer = image::ImageBuffer::from_raw(width, height, rgba)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

/// Two gradient stops derived from `seed`: a cool-to-warm pair in the design's oklch ranges.
pub fn seed_colors(seed: &str) -> (gpui::Rgba, gpui::Rgba) {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    seed.hash(&mut h);
    let v = h.finish();
    let hue = (v % 360) as f32;
    let drift = 30.0 + ((v >> 16) % 50) as f32;
    (oklch(0.58, 0.09, hue), oklch(0.36, 0.07, hue + drift))
}

/// The placeholder fill for `seed`: a diagonal gradient.
pub fn placeholder(seed: &str) -> gpui::Background {
    let (a, b) = seed_colors(seed);
    linear_gradient(
        135.0,
        linear_color_stop(gpui::rgb_to_hsla(a), 0.0),
        linear_color_stop(gpui::rgb_to_hsla(b), 1.0),
    )
}

/// A `size` dp square with `radius` dp corners. `image` is decoded by gpui in the background
/// and cached; until it is ready (or when there is none) the gradient placeholder of `seed`
/// shows, with a note. Pass `radius = size / 2` for a circle.
pub fn cover<S: Into<ImageSource>>(
    image: Option<S>,
    size: f32,
    radius: f32,
    seed: &str,
    pal: Palette,
) -> Div {
    let base = div()
        .relative()
        .flex_none()
        .size(dp(size))
        .rounded(dp(radius))
        .overflow_hidden()
        .bg(placeholder(seed))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(
            Icon::MusicNote,
            size * 0.38,
            true,
            pal.text.opacity(0.35),
        ));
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

/// A round tile with the initial of `name` over its gradient (an artist without a photo).
pub fn avatar_tile(name: &str, size: f32, pal: Palette) -> Div {
    let initial: String = name
        .trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(dp(size))
        .rounded(dp(size / 2.0))
        .bg(placeholder(name))
        .text_color(pal.text.opacity(0.85))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(dp(size * 0.4))
        .child(initial)
}
