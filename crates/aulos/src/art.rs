//! Cover-derived art and the look of the window: the large cover and blurred backdrop of the
//! current track, the accent colour that eases towards the cover's hue, the theme mode, the
//! interface zoom and the language.

use std::sync::Arc;
use web_time::{Duration, Instant};

use aulos_core::config::{Config, ThemeMode};
use aulos_core::library::{CoverArt, palette};
use gpui::{App, Context, RenderImage, Window, WindowAppearance, px};

use crate::app::{AppEvent, AulosApp, Incoming};
use crate::system_look::SystemLook;
use crate::theme::{Accent, Palette, REM, Theme, motion, size};
use crate::widgets::{bgra_image, to_bgra};

/// The interface zoom steps (Ctrl+= / Ctrl+-).
pub const UI_SCALE_STEPS: [f32; 8] = [0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

/// The narrowest layout the system font scale may squeeze the window into, in dp.
const FONT_MIN_WIDTH: f32 = 260.0;

/// The expanded cover is drawn up to this many dp wide.
const EXPANDED_COVER_DP: f32 = 480.0;

pub fn is_dark(mode: ThemeMode, window: &Window) -> bool {
    match mode {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    }
}

/// Decoded BGRA pixels `(width, height, pixels)` as a gpui image.
fn to_image(pixels: Option<(u32, u32, Vec<u8>)>) -> Option<Arc<RenderImage>> {
    let (w, h, bgra) = pixels?;
    bgra_image(w, h, bgra)
}

/// The RGBA pixels of a decode as BGRA, so the UI thread only wraps them.
fn swizzled(pixels: Option<(u32, u32, Vec<u8>)>) -> Option<(u32, u32, Vec<u8>)> {
    pixels.map(|(w, h, rgba)| (w, h, to_bgra(rgba)))
}

impl AulosApp {
    // -- theme and accent ----------------------------------------------------------------

    /// Publishes `pal`/`accent` to the theme global and to the entities that hold colours.
    pub fn publish_theme(&mut self, cx: &mut Context<Self>) {
        crate::globals::set_global(
            cx,
            Theme {
                pal: self.pal,
                accent: self.accent,
            },
        );
        let (fill, track) = (self.accent.fill, self.pal.track);
        for slider in [&self.seek, &self.volume] {
            slider.update(cx, |s, cx| s.set_colors(fill, track, cx));
        }
        cx.notify();
    }

    /// The system switched between light and dark (also reported once after start-up), or the
    /// theme mode changed.
    pub fn sync_theme(&mut self, window: &Window, cx: &mut Context<Self>) {
        let dark = is_dark(self.session.config.config.theme_mode, window);
        let pal = self.base_palette(dark, cx);
        let accent = self.accent_target(&pal, cx);
        if pal == self.pal && accent == self.accent_to {
            return;
        }
        self.pal = pal;
        self.visualizer.update(cx, |v, _| v.set_palette(pal));
        self.accent_to = accent;
        self.accent = self.accent_to;
        self.accent_from = self.accent_to;
        self.publish_theme(cx);
    }

    /// The desktop's look, when "Follow system colours" is on.
    fn followed_look<'a>(&self, cx: &'a App) -> Option<&'a SystemLook> {
        self.session
            .config
            .config
            .follow_system_colors
            .then(|| crate::globals::global::<SystemLook>(cx))
    }

    /// The neutrals for `dark`: Aulos' own, or the desktop's when followed.
    fn base_palette(&self, dark: bool, cx: &App) -> Palette {
        match self.followed_look(cx) {
            Some(look) => Palette::from_system(look, dark),
            None => Palette::new(dark),
        }
    }

    /// The accent to show on `pal`: the desktop's when followed (and it has one), else the
    /// playing cover's when "tint with cover" is on, else the palette's own.
    fn accent_target(&self, pal: &Palette, cx: &App) -> Accent {
        self.followed_look(cx)
            .and_then(|look| Accent::from_system(look, pal))
            .unwrap_or_else(|| Accent::from_cover(self.tint(), pal))
    }

    /// The desktop published a new look (palette, accent, text scale or fonts).
    #[cfg(target_os = "linux")]
    pub(crate) fn apply_system_look(
        &mut self,
        look: SystemLook,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if *crate::globals::global::<SystemLook>(cx) == look {
            return;
        }
        crate::system_look::install(look, cx);
        self.sync_theme(window, cx);
        // Fonts and the text scale apply to what is already laid out.
        cx.refresh_windows();
        cx.notify();
    }

    /// Chooses and saves whether the desktop's colours replace Aulos' own.
    pub fn set_follow_system_colors(&mut self, on: bool, window: &Window, cx: &mut Context<Self>) {
        if self.session.config.config.follow_system_colors == on {
            return;
        }
        self.session.config.config.follow_system_colors = on;
        self.session.config.save();
        self.sync_theme(window, cx);
        self.ease_accent(cx);
    }

    /// Chooses and saves the theme; applies it at once.
    pub fn set_theme_mode(&mut self, mode: ThemeMode, window: &Window, cx: &mut Context<Self>) {
        if self.session.config.config.theme_mode == mode {
            return;
        }
        self.session.config.config.theme_mode = mode;
        self.session.config.save();
        self.sync_theme(window, cx);
    }

    /// The cover colour to tint the UI with: the track's, when "tint with cover" is on.
    fn tint(&self) -> Option<[f32; 3]> {
        self.session
            .config
            .config
            .tint_ui_with_cover
            .then_some(self.cover_tint)
            .flatten()
    }

    /// Starts easing the accent towards the one of `color` (`None`: the default).
    fn retarget_accent(&mut self, color: Option<[f32; 3]>, cx: &mut Context<Self>) {
        self.cover_tint = color;
        self.ease_accent(cx);
    }

    /// Eases the accent to the one of the remembered cover colour, or to the default when
    /// "tint with cover" is off. Jumps with reduced motion.
    fn ease_accent(&mut self, cx: &mut Context<Self>) {
        let target = self.accent_target(&self.pal, cx);
        if target == self.accent_to {
            return;
        }
        self.accent_from = self.accent;
        self.accent_to = target;
        self.accent_start = Instant::now();
        if self.session.config.config.reduce_motion {
            self.accent = target;
            self.publish_theme(cx);
            return;
        }
        if self.accent_task.is_none() {
            self.accent_task = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                    let done = this
                        .update(cx, |app, cx| {
                            let done = app.step_accent(cx);
                            if done {
                                app.accent_task = None;
                            }
                            done
                        })
                        .unwrap_or(true);
                    if done {
                        break;
                    }
                }
            }));
        }
    }

    /// One tick of the accent animation; whether it reached its target.
    fn step_accent(&mut self, cx: &mut Context<Self>) -> bool {
        if self.accent == self.accent_to {
            return true;
        }
        let k = (self.accent_start.elapsed().as_secs_f32() / motion::ACCENT).clamp(0.0, 1.0);
        let eased = k * k * (3.0 - 2.0 * k);
        self.accent = self.accent_from.lerp(self.accent_to, eased);
        if k >= 1.0 {
            self.accent = self.accent_to;
        }
        self.publish_theme(cx);
        k >= 1.0
    }

    /// Re-derives the accent after the "tint with cover" setting changed.
    pub fn set_tint_ui_with_cover(&mut self, on: bool, cx: &mut Context<Self>) {
        self.session.config.config.tint_ui_with_cover = on;
        self.session.config.save();
        self.ease_accent(cx);
    }

    // -- zoom ------------------------------------------------------------------------------

    /// Sets, applies and saves the interface zoom (snapped to the supported range).
    pub fn set_ui_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        let scale = Config::clamp_ui_scale(scale);
        if (self.session.config.config.ui_scale - scale).abs() < f32::EPSILON {
            return;
        }
        self.session.config.config.ui_scale = scale;
        self.session.config.save();
        cx.notify();
    }

    /// Moves the interface zoom one step along [`UI_SCALE_STEPS`] (`0` resets).
    pub fn step_ui_scale(&mut self, direction: i8, cx: &mut Context<Self>) {
        let current = self.session.config.config.ui_scale;
        let next = match direction {
            0 => 1.0,
            d if d > 0 => UI_SCALE_STEPS
                .iter()
                .copied()
                .find(|s| *s > current + 0.001)
                .unwrap_or(current),
            _ => UI_SCALE_STEPS
                .iter()
                .rev()
                .copied()
                .find(|s| *s < current - 0.001)
                .unwrap_or(current),
        };
        self.set_ui_scale(next, cx);
    }

    /// Applies the zoom to the window (rem size) and derives the layout width in dp. Runs at the
    /// start of every render. The zoom never makes the window narrower than `MIN_WIDTH` dp.
    pub fn sync_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let px_width = f32::from(window.viewport_size().width);
        let mut zoom = self.session.config.config.ui_scale;
        if px_width > 0.0 {
            zoom = zoom.min(px_width / size::MIN_WIDTH);
        }
        // The system font size scales the whole layout the same way (text, icons and targets
        // grow together), up to 2x and while the layout stays at least FONT_MIN_WIDTH dp wide.
        let text_scale = crate::globals::global::<SystemLook>(cx).text_scale;
        let mut font = (self.system_font_scale() * text_scale).clamp(0.85, 2.0);
        if px_width > 0.0 {
            font = font.min((px_width / (zoom * FONT_MIN_WIDTH)).max(1.0));
        }
        zoom *= font;
        let rem = REM * zoom;
        if (f32::from(window.rem_size()) - rem).abs() > 1e-3 {
            window.set_rem_size(px(rem));
        }
        self.width = if px_width > 0.0 {
            px_width / zoom
        } else {
            1180.0
        };
        self.class = crate::theme::WidthClass::of(self.width);
        // The expanded cover is decoded for the current density: redo it when it moves.
        let scale = window.scale_factor() * zoom;
        if (scale - self.art_scale).abs() > 0.01 {
            self.art_scale = scale;
            self.invalidate_art();
        }
        self.update_art(cx);
    }

    /// Android's `Configuration.fontScale`, re-read at most once a second (JNI); 1.0 elsewhere.
    fn system_font_scale(&mut self) -> f32 {
        #[cfg(target_os = "android")]
        {
            let stale = self
                .font_scale
                .1
                .is_none_or(|at| at.elapsed() > Duration::from_secs(1));
            if stale {
                self.font_scale = (crate::android::font_scale(), Some(Instant::now()));
            }
        }
        self.font_scale.0
    }

    // -- language --------------------------------------------------------------------------

    /// Sets and saves the interface language (`""` follows the system) and switches the loaded
    /// translations at once.
    pub fn set_language(&mut self, language: &str, cx: &mut Context<Self>) {
        if self.session.config.config.language == language {
            return;
        }
        self.session.config.config.language = language.to_owned();
        self.session.config.save();
        aulos_core::i18n::init_for(language);
        cx.notify();
    }

    // -- cover-derived art -----------------------------------------------------------------

    /// Forgets the art of the current track, finished or in flight, and makes the next
    /// [`Self::update_art`] decode it again (the cover or the density it was decoded for changed).
    pub(crate) fn invalidate_art(&mut self) {
        self.art_done = None;
        self.art_pending = None;
        self.art_gen += 1;
        self.art_dirty = true;
    }

    /// Drops the backdrop and large cover, queueing them for the window to free. They are
    /// decoded again when their track comes back.
    fn release_art(&mut self) {
        self.art_done = None;
        self.art_stale.extend(self.backdrop.take());
        self.art_stale.extend(self.cover_large.take());
    }

    /// Re-derives the cover key of the current track and starts decoding its large art when it
    /// changed. Cheap when nothing is dirty.
    pub fn update_art(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.art_dirty) {
            return;
        }
        let Some(track) = self.session.playback.current_track.as_ref() else {
            self.now_key = None;
            self.retarget_accent(None, cx);
            self.release_art();
            return;
        };
        let key = track.cover_key();
        if self.now_key.as_deref() != Some(&key) {
            self.now_key = Some(key.clone());
        }
        if self.art_done.as_deref() == Some(&key) || self.art_pending.as_deref() == Some(&key) {
            return;
        }
        let Some(bytes) = self.session.cover_bytes.get(&key) else {
            // Not cached: load the bytes if they can be; the arrival of `CoverBytes` marks art
            // dirty again. A known-absent cover is not final: a rescan or a new cover can
            // supply it later.
            if self.session.cover_bytes.should_load(&key)
                && let Some((provider, hint)) = self.session.cover_target(track)
            {
                let effect = self.session.load_cover_bytes(key.clone(), provider, hint);
                effect.spawn(&self.spawner, self.sink());
            }
            self.retarget_accent(None, cx);
            self.release_art();
            return;
        };
        self.art_pending = Some(key.clone());
        let generation = self.art_gen;
        let tx = self.tx.clone();
        let large_dim = ((EXPANDED_COVER_DP * self.art_scale).ceil() as u32)
            .max(CoverArt::EXPANDED_COVER_MAX_DIM);
        self.spawner.spawn_blocking(move || {
            // A panicking decode still reports (empty), or `art_pending` would never clear.
            let (backdrop, accent, large) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    (
                        swizzled(CoverArt::blurred_backdrop(&bytes)),
                        palette::extract(&bytes),
                        swizzled(CoverArt::decode_thumbnail(&bytes, large_dim)),
                    )
                }))
                .unwrap_or((None, None, None));
            let _ = tx.unbounded_send(Incoming::App(AppEvent::Art {
                key,
                generation,
                backdrop,
                accent,
                large,
            }));
        });
    }

    /// Swaps in decoded art, freeing the images it replaces from the window's atlas.
    pub fn apply_art(&mut self, event: AppEvent, window: &mut Window, cx: &mut Context<Self>) {
        let AppEvent::Art {
            key,
            generation,
            backdrop,
            accent,
            large,
        } = event
        else {
            return;
        };
        if generation != self.art_gen {
            // Decoded for a cover or density that no longer applies; the newer decode (started
            // by `invalidate_art`'s dirty pass) replaces it.
            return;
        }
        if self.art_pending.as_deref() == Some(&key) {
            self.art_pending = None;
        }
        if self.now_key.as_deref() != Some(&key) {
            // The track moved on; the next dirty pass handles the new one.
            self.art_dirty = true;
            cx.notify();
            return;
        }
        // The expanded view crossfades from the art it replaces and frees it afterwards.
        let reduce = self.session.config.config.reduce_motion;
        self.views.expanded.keep_old_art(
            self.backdrop.take(),
            self.cover_large.take(),
            reduce,
            window,
        );
        self.backdrop = to_image(backdrop);
        self.cover_large = to_image(large);
        self.retarget_accent(accent.map(|a| a.color), cx);
        self.art_done = Some(key);
        cx.notify();
    }
}
