//! Covers: the image cache and the square/round cover element.
//!
//! [`CoverCache`] owns every picture the views draw: album thumbnails (encoded bytes the core
//! keeps, decoded off the UI thread into gpui images and bounded by an LRU), artist photos and online icons
//! (decoded RGBA). Pages never touch it directly: `AulosApp::cover_image(key, cx)`,
//! `artist_photo(name)` and `online_icon(url)` return what [`cover`] takes.

use gpui::ColorExt as _;
use gpui::context::AppContextTask as _;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use aulos_core::library::covers::CoverStore;
use gpui::{
    Context, Div, FontWeight, ImageSource, ObjectFit, ParentElement, RenderImage, Styled,
    StyledImage, div, img, linear_color_stop, linear_gradient,
};

use super::icon::{Icon, icon};
use crate::app::AulosApp;
use crate::theme::{Palette, dp, oklch};

/// Thumbnails kept as gpui images at once; the least recently drawn go first.
const MAX_THUMBS: usize = 640;

/// Tilted genre-card covers kept at once (each is about 100 KB of pixels).
const MAX_TILTED: usize = 192;

/// How far the genre-card covers lean.
pub const TILT_DEGREES: f32 = 14.0;

/// Side (px) of the square a cover is cropped and scaled to before it is rotated.
const TILT_SOURCE_PX: u32 = 128;

#[derive(Default)]
pub struct CoverCache {
    thumbs: HashMap<String, (Arc<RenderImage>, u64)>,
    /// Thumbnails being decoded, and those that failed to decode (not retried).
    decoding: HashSet<String>,
    undecodable: HashSet<String>,
    tick: u64,
    photos: HashMap<String, Arc<RenderImage>>,
    icons: HashMap<String, Arc<RenderImage>>,
    tilted: HashMap<String, (Arc<RenderImage>, u64)>,
    tilting: HashSet<String>,
    /// Images no longer cached (evicted tilted covers, replaced photos and icons); the window
    /// frees them from its atlas.
    stale: Vec<Arc<RenderImage>>,
}

impl CoverCache {
    /// The thumbnail of album `key`. A miss starts decoding the core's encoded thumbnail on a
    /// background thread and answers `None` (the placeholder shows) until it is ready.
    ///
    /// The cache decodes the pixels itself rather than handing gpui encoded bytes: gpui keeps
    /// what it decodes in an asset cache that cannot be reached, so its textures could never be
    /// freed from the window's atlas. These are: evicted images go through [`Self::take_stale`].
    pub fn thumb(
        &mut self,
        key: &str,
        store: &CoverStore,
        cx: &mut Context<AulosApp>,
    ) -> Option<Arc<RenderImage>> {
        self.tick += 1;
        if let Some((image, used)) = self.thumbs.get_mut(key) {
            *used = self.tick;
            return Some(Arc::clone(image));
        }
        if self.decoding.contains(key) || self.undecodable.contains(key) {
            return None;
        }
        let encoded = store.get(key)?.encoded.clone();
        self.decoding.insert(key.to_owned());
        let key = key.to_owned();
        cx.spawn(async move |this, cx| {
            let image = cx
                .background_spawn(async move { decode_thumb(&encoded) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.covers.finish_thumb(key, image);
                cx.notify();
            });
        })
        .detach();
        None
    }

    /// Stores the result of a decode started by [`Self::thumb`] (`None` when it failed).
    fn finish_thumb(&mut self, key: String, image: Option<Arc<RenderImage>>) {
        // The cover changed meanwhile: `remove_thumb` forgot the mark, drop the stale result.
        if !self.decoding.remove(&key) {
            return;
        }
        let Some(image) = image else {
            self.undecodable.insert(key);
            return;
        };
        if self.thumbs.len() >= MAX_THUMBS {
            self.evict();
        }
        self.thumbs.insert(key, (image, self.tick));
    }

    /// Drops the older half of the thumbnails (their textures are freed through `stale`).
    fn evict(&mut self) {
        let mut ticks: Vec<u64> = self.thumbs.values().map(|(_, t)| *t).collect();
        ticks.sort_unstable();
        let cutoff = ticks[ticks.len() / 2];
        let stale = &mut self.stale;
        self.thumbs.retain(|_, (image, used)| {
            let keep = *used > cutoff;
            if !keep {
                stale.push(Arc::clone(image));
            }
            keep
        });
    }

    /// The cover of album `key` rotated by [`TILT_DEGREES`], if already made.
    pub fn tilted(&mut self, key: &str) -> Option<Arc<RenderImage>> {
        self.tick += 1;
        let (image, used) = self.tilted.get_mut(key)?;
        *used = self.tick;
        Some(Arc::clone(image))
    }

    /// The encoded thumbnail of `key` when its tilted version should be made now (it is neither
    /// cached nor already being made).
    pub fn begin_tilt(
        &mut self,
        key: &str,
        store: &CoverStore,
    ) -> Option<impl std::ops::Deref<Target = [u8]> + Send + 'static> {
        if self.tilted.contains_key(key) || self.tilting.contains(key) {
            return None;
        }
        let encoded = store.get(key)?.encoded.clone();
        self.tilting.insert(key.to_owned());
        Some(encoded)
    }

    /// Stores the result of a [`Self::begin_tilt`] (`None` when it failed).
    pub fn finish_tilt(&mut self, key: String, image: Option<Arc<RenderImage>>) {
        // A cover changed meanwhile: `remove_thumb` forgot the pending mark, drop the result.
        if !self.tilting.remove(&key) {
            return;
        }
        let Some(image) = image else { return };
        if self.tilted.len() >= MAX_TILTED {
            let mut ticks: Vec<u64> = self.tilted.values().map(|(_, t)| *t).collect();
            ticks.sort_unstable();
            let cutoff = ticks[ticks.len() / 2];
            let stale = &mut self.stale;
            self.tilted.retain(|_, (image, used)| {
                let keep = *used > cutoff;
                if !keep {
                    stale.push(Arc::clone(image));
                }
                keep
            });
        }
        self.tilted.insert(key, (image, self.tick));
    }

    /// Images to free from the window's atlas with `Window::drop_image`.
    pub fn take_stale(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.stale)
    }

    fn forget_tilted(&mut self, key: &str) {
        self.tilting.remove(key);
        if let Some((image, _)) = self.tilted.remove(key) {
            self.stale.push(image);
        }
    }

    pub fn remove_thumb(&mut self, key: &str) {
        self.forget_tilted(key);
        self.decoding.remove(key);
        self.undecodable.remove(key);
        if let Some((image, _)) = self.thumbs.remove(key) {
            self.stale.push(image);
        }
    }

    pub fn clear_thumbs(&mut self) {
        self.tilting.clear();
        self.decoding.clear();
        self.undecodable.clear();
        self.stale
            .extend(self.tilted.drain().map(|(_, (image, _))| image));
        self.stale
            .extend(self.thumbs.drain().map(|(_, (image, _))| image));
    }

    pub fn photo(&self, name: &str) -> Option<Arc<RenderImage>> {
        self.photos.get(name).cloned()
    }

    pub fn icon(&self, url: &str) -> Option<Arc<RenderImage>> {
        self.icons.get(url).cloned()
    }

    /// Stores a decoded artist photo; the one it replaces is queued for [`Self::take_stale`].
    pub fn add_photo(&mut self, name: String, image: Arc<RenderImage>) {
        self.stale.extend(self.photos.insert(name, image));
    }

    /// Stores a decoded online-source icon; the one it replaces is queued for
    /// [`Self::take_stale`].
    pub fn add_icon(&mut self, url: String, image: Arc<RenderImage>) {
        self.stale.extend(self.icons.insert(url, image));
    }

    pub fn clear_photos(&mut self) {
        self.stale
            .extend(self.photos.drain().map(|(_, image)| image));
    }
}

/// A core thumbnail (JPEG or PNG) as a gpui image; runs on a background thread.
fn decode_thumb(encoded: &[u8]) -> Option<Arc<RenderImage>> {
    let rgba = image::load_from_memory(encoded).ok()?.into_rgba8();
    let (width, height) = rgba.dimensions();
    bgra_image(width, height, to_bgra(rgba.into_raw()))
}

/// Side (px) of the square image [`tilt`] returns, and its size relative to the cover's own.
pub fn tilt_box_scale() -> f32 {
    let r = TILT_DEGREES.to_radians();
    r.cos() + r.sin()
}

/// Centre-crops the encoded cover to a square, scales it to `TILT_SOURCE_PX`, and rotates it
/// clockwise by [`TILT_DEGREES`] into a transparent square just large enough to hold it. The
/// result is bilinearly resampled, so the rotated edges are antialiased.
pub fn tilt(encoded: &[u8]) -> Option<Arc<RenderImage>> {
    let src = image::load_from_memory(encoded).ok()?.into_rgb8();
    let side = src.width().min(src.height());
    let (x, y) = ((src.width() - side) / 2, (src.height() - side) / 2);
    let square = image::imageops::crop_imm(&src, x, y, side, side).to_image();
    let s = TILT_SOURCE_PX;
    let square = image::imageops::resize(&square, s, s, image::imageops::FilterType::Triangle);

    let (sin, cos) = TILT_DEGREES.to_radians().sin_cos();
    let out = (s as f32 * tilt_box_scale()).ceil() as u32;
    let (half_out, half_src) = (out as f32 / 2.0, s as f32 / 2.0);
    let texel = |x: i32, y: i32| -> [f32; 3] {
        let px = square.get_pixel(x as u32, y as u32).0;
        [px[0] as f32, px[1] as f32, px[2] as f32]
    };
    let mut rgba = vec![0u8; (out * out * 4) as usize];
    for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let dx = (i as u32 % out) as f32 + 0.5 - half_out;
        let dy = (i as u32 / out) as f32 + 0.5 - half_out;
        // Inverse rotation back into the square, in texel-centre coordinates.
        let sx = dx * cos + dy * sin + half_src - 0.5;
        let sy = -dx * sin + dy * cos + half_src - 0.5;
        let (x0, y0) = (sx.floor(), sy.floor());
        let (fx, fy) = (sx - x0, sy - y0);
        let (mut acc, mut cover) = ([0.0f32; 3], 0.0f32);
        for (ox, oy, w) in [
            (0, 0, (1.0 - fx) * (1.0 - fy)),
            (1, 0, fx * (1.0 - fy)),
            (0, 1, (1.0 - fx) * fy),
            (1, 1, fx * fy),
        ] {
            let (tx, ty) = (x0 as i32 + ox, y0 as i32 + oy);
            if (0..s as i32).contains(&tx) && (0..s as i32).contains(&ty) {
                let c = texel(tx, ty);
                for k in 0..3 {
                    acc[k] += c[k] * w;
                }
                cover += w;
            }
        }
        if cover > 0.0 {
            for k in 0..3 {
                px[k] = (acc[k] / cover).round() as u8;
            }
            px[3] = (cover * 255.0).round() as u8;
        }
    }
    render_image(out, out, rgba)
}

/// Straight RGBA pixels as a gpui `RenderImage` (which wants BGRA).
pub fn render_image(width: u32, height: u32, rgba: Vec<u8>) -> Option<Arc<RenderImage>> {
    bgra_image(width, height, to_bgra(rgba))
}

/// Swaps the red and blue channels of straight RGBA pixels, giving the BGRA order gpui wants.
/// Per-pixel work: run it where the pixels are decoded, off the UI thread, and hand the result
/// to [`bgra_image`].
pub fn to_bgra(mut rgba: Vec<u8>) -> Vec<u8> {
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    rgba
}

/// Pixels already in BGRA order as a gpui `RenderImage`; no per-pixel work.
pub fn bgra_image(width: u32, height: u32, bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    let buffer = image::ImageBuffer::from_raw(width, height, bgra)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilted_cover_has_transparent_corners_and_an_opaque_centre() {
        let src = image::RgbImage::from_pixel(40, 30, image::Rgb([200, 40, 40]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(src)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let out = tilt(&png).unwrap();
        let frame = out.as_bytes(0).unwrap();
        let n = out.size(0).width.0 as usize;
        let px = |x: usize, y: usize| &frame[(y * n + x) * 4..][..4];
        assert_eq!(px(0, 0)[3], 0);
        assert_eq!(px(n - 1, n - 1)[3], 0);
        let c = px(n / 2, n / 2);
        assert_eq!(c[3], 255);
        assert_eq!((c[0], c[2]), (40, 200)); // BGRA
    }
}
