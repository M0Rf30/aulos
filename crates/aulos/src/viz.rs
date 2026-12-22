//! The lactea visualizer: engine, presets, audio feed and settings, on top of a [`Backend`] that
//! gets the picture into the window.
//!
//! gpui-ce's renderer and lactea are on the same wgpu (the root manifest patches `gpui_ce_wgpu`
//! to wgpu 31), so where gpui renders with wgpu (Linux, FreeBSD, macOS, the browser) `surface` hands
//! lactea gpui's own device and draws straight into a texture gpui composites: no copy, no second
//! device.
//!
//! Everywhere else (Windows, whose gpui renders with Direct3D 11, and Android, whose window does
//! not expose its device) `readback` runs lactea on a device of its own and hands each finished
//! frame to gpui as an image. `AULOS_VIZ_READBACK=1` forces it on the platforms that can share
//! gpui's device, and it is also the fallback there when gpui's backend is one lactea cannot use.
//! The browser has no fallback: without WebGPU (gpui falls back to WebGL2) the visualizer reports
//! that no GPU is usable.
//!
//! The engine setup, preset rotation and PCM feed follow the egui app's `viz.rs`, but the
//! renderer runs on the UI thread, once per gpui frame.

#[cfg(not(target_arch = "wasm32"))]
mod readback;
#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos",
    target_arch = "wasm32"
))]
mod surface;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use web_time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aulos_core::player::pcm::PcmBuffer;
use aulos_core::visualizer::PCM_FEED_SAMPLES;
use aulos_core::visualizer::playlist::PresetPlaylist;
use aulos_core::visualizer::presets::PresetEntry;
use aulos_core::visualizer::source::{self, Textures};
use gpui::{AnyElement, RenderImage, Window};

/// The browser's renderer cannot run the visualizer (WebGL2 fallback); see [`probe`].
#[cfg(target_arch = "wasm32")]
static UNSUPPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the visualizer can run here, and so is offered.
pub fn supported() -> bool {
    #[cfg(target_arch = "wasm32")]
    return !UNSUPPORTED.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(target_arch = "wasm32"))]
    true
}

/// Finds out what `window` renders with. Only the browser has no fallback renderer.
#[cfg(target_arch = "wasm32")]
pub fn probe(window: &Window) {
    UNSUPPORTED.store(
        surface::unusable(window),
        std::sync::atomic::Ordering::Relaxed,
    );
}

const SAMPLE_RATE: u32 = 44_100;
const FPS: u32 = 60;
const PRESET_SECONDS: f64 = 30.0;
const SOFT_CUT_SECONDS: f64 = 3.0;
const MAX_SWITCH_ATTEMPTS: usize = 5;
const MIN_SIZE: [u32; 2] = [320, 180];
/// A new window size must hold this long before the render target follows it.
/// How long to wait before trying again after the visualizer failed to start.
const OPEN_RETRY: Duration = Duration::from_secs(1);
const RESIZE_SETTLE: Duration = Duration::from_millis(300);
/// No fresh audio for this long means silence: zeros let the analyser decay to idle.
const PCM_STALE_TIMEOUT: Duration = Duration::from_millis(100);
const SILENCE_SAMPLES: usize = (SAMPLE_RATE as usize / 60) * 2;
/// Set to anything but `0` to render on lactea's own device and read frames back, also where
/// gpui's device could be shared.
#[cfg(not(target_arch = "wasm32"))]
const READBACK_ENV: &str = "AULOS_VIZ_READBACK";

/// What the visualizer remembers between openings (kept in the config).
#[derive(Clone)]
pub struct Settings {
    pub locked: bool,
    /// Beat sensitivity `0.0..=2.0`: the gain applied to the audio the analyser hears.
    pub sensitivity: f32,
    /// The preset on screen when the visualizer was last closed.
    pub preset: Option<PathBuf>,
}

impl Settings {
    pub fn from_config(config: &aulos_core::config::Config) -> Self {
        Self {
            locked: config.visualizer_locked,
            sensitivity: config.visualizer_sensitivity,
            preset: config.visualizer_preset.clone(),
        }
    }
}

/// What the user asked of the visualizer; applied at the next frame.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Command {
    Next,
    ToggleLock,
    /// Puts this preset on screen (a hard cut).
    Load(PathBuf),
}

/// `size` limited to `budget` pixels, snapped to multiples of 16.
fn fit([w, h]: [u32; 2], budget: u64) -> [u32; 2] {
    let (mut w, mut h) = (w.max(MIN_SIZE[0]), h.max(MIN_SIZE[1]));
    let pixels = u64::from(w) * u64::from(h);
    if pixels > budget {
        let k = (budget as f64 / pixels as f64).sqrt();
        w = (f64::from(w) * k) as u32;
        h = (f64::from(h) * k) as u32;
    }
    [
        (w / 16 * 16).max(MIN_SIZE[0]),
        (h / 16 * 16).max(MIN_SIZE[1]),
    ]
}

/// Whether a backend's GPU objects still belong to the window's.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(any(target_os = "windows", target_os = "android"), allow(dead_code))] // read-back only
enum Health {
    Fine,
    /// Another device took over: rebuild right away.
    Replaced,
    /// The device is gone: wait until gpui has a new one.
    Lost,
}

/// How lactea's frames reach the window. The engine is the caller's: a backend draws into it and
/// shows the result.
trait Backend {
    /// Render target size in pixels.
    fn size(&self) -> [u32; 2];

    /// The most pixels this backend renders: bigger windows are drawn smaller and scaled up.
    fn budget(&self) -> u64;

    fn health(&self, _window: &Window) -> Health {
        Health::Fine
    }

    /// Moves the engine and the target to `size`.
    fn resize(
        &mut self,
        window: &mut Window,
        engine: &mut lactea::Engine,
        size: [u32; 2],
    ) -> Result<(), String>;

    /// Draws one frame of `engine` into the target.
    fn render(
        &mut self,
        window: &mut Window,
        engine: &mut lactea::Engine,
        clock: lactea::FrameClock,
    );

    /// The element showing the target; `None` while there is no picture yet.
    ///
    /// `size_full` is required: the element otherwise lays out at zero size.
    fn surface(&self) -> Option<AnyElement>;

    /// Gives up the images gpui still caches for this backend, to be dropped at a frame.
    fn release(self: Box<Self>) -> Vec<Arc<RenderImage>> {
        Vec::new()
    }
}

/// A backend with the engine drawing on its device.
struct Opened {
    engine: lactea::Engine,
    control: lactea::PresetControl,
    backend: Box<dyn Backend>,
    /// What lactea runs on, for the log.
    what: String,
}

/// An engine of `size` on `device`, drawing into `output_format` targets, and the control that
/// rotates its presets.
fn engine_for(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: [u32; 2],
    seed: u64,
    settings: &Settings,
    output_format: wgpu::TextureFormat,
) -> Result<(lactea::Engine, lactea::PresetControl), String> {
    let mut engine = lactea::Engine::new(
        device,
        queue,
        lactea::EngineConfig {
            width: size[0],
            height: size[1],
            seed,
            output_format,
            sample_rate: SAMPLE_RATE,
            fps: FPS,
            preset_duration: PRESET_SECONDS,
            // `.milk2` double presets need MilkDrop 3 compatibility; chosen per preset.
            auto_compat: true,
            ..Default::default()
        },
    )
    .map_err(|e| format!("lactea engine: {e}"))?;
    engine.set_texture_provider(Box::new(CoreTextures(Textures::find())));
    let mut control = lactea::PresetControl::new(seed);
    control.set_preset_duration(PRESET_SECONDS);
    control.set_soft_cut_duration(SOFT_CUT_SECONDS);
    control.set_preset_locked(settings.locked);
    control.set_beat_sensitivity(settings.sensitivity);
    Ok((engine, control))
}

/// Starts the error text when no GPU device could be opened at all.
const NO_GPU: &str = "no GPU: ";

/// Opens the best backend for `window`: gpui's own device where it can be shared, else lactea's
/// own with read-back. `Ok(None)`: gpui's device is lost, try again later.
#[cfg(not(target_arch = "wasm32"))]
fn open(
    window: &Window,
    window_size: [u32; 2],
    seed: u64,
    settings: &Settings,
) -> Result<Option<Opened>, String> {
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "macos"))]
    if !std::env::var(READBACK_ENV).is_ok_and(|v| !v.is_empty() && v != "0") {
        match surface::open(window, window_size, seed, settings) {
            Ok(opened) => return Ok(opened),
            Err(e) => log::warn!("lactea cannot use gpui's device ({e}); reading frames back"),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "macos")))]
    let _ = (window, READBACK_ENV);
    readback::open(window_size, seed, settings).map(Some)
}

/// The browser: gpui's device, which must be WebGPU.
#[cfg(target_arch = "wasm32")]
fn open(
    window: &Window,
    window_size: [u32; 2],
    seed: u64,
    settings: &Settings,
) -> Result<Option<Opened>, String> {
    surface::open(window, window_size, seed, settings)
}

/// lactea's engine and preset rotation, with the backend it draws through.
struct Gpu {
    engine: lactea::Engine,
    control: lactea::PresetControl,
    backend: Box<dyn Backend>,
}

/// The visualizer: engine, presets and audio feed.
pub struct Viz {
    gpu: Option<Gpu>,
    error: Option<String>,
    /// When a failed open may be tried again.
    retry_at: Option<Instant>,
    settings: Settings,
    entries: Arc<Vec<PresetEntry>>,
    playlist: PresetPlaylist,
    seed: u64,
    /// The preset on screen.
    current: Option<PathBuf>,
    commands: Vec<Command>,
    /// Read position in the session's PCM tap.
    cursor: u64,
    last_pcm: Instant,
    started: Instant,
    frame: u32,
    /// The window size in device pixels, and since when it has been that.
    wanted: ([u32; 2], Instant),
    /// Images of a torn-down backend that gpui still caches; dropped at the next frame.
    stale: Vec<Arc<RenderImage>>,
}

impl Viz {
    pub fn new(settings: Settings) -> Self {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0x9E37_79B9_7F4A_7C15, |d| d.as_nanos() as u64);
        let entries = Arc::new(source::find_presets());
        Self {
            gpu: None,
            error: None,
            retry_at: None,
            playlist: PresetPlaylist::new(paths(&entries), seed),
            entries,
            seed,
            settings,
            current: None,
            commands: Vec::new(),
            cursor: 0,
            last_pcm: Instant::now(),
            started: Instant::now(),
            frame: 0,
            wanted: (MIN_SIZE, Instant::now()),
            stale: Vec::new(),
        }
    }

    pub fn command(&mut self, command: Command) {
        self.commands.push(command);
    }

    pub fn locked(&self) -> bool {
        self.settings.locked
    }

    /// Sets the beat sensitivity (clamped to `0.0..=2.0`); heard from the next frame.
    pub fn set_sensitivity(&mut self, sensitivity: f32) {
        self.settings.sensitivity = sensitivity.clamp(0.0, 2.0);
    }

    /// Takes a new [`scan`] (a pack was installed or removed): the list and the rotation are
    /// rebuilt; the preset on screen stays. When none was (the idle preset was standing in for an
    /// empty list), the rotation starts right away.
    pub fn rescan(&mut self, (entries, textures): Scan) {
        self.entries = Arc::new(entries);
        self.playlist = PresetPlaylist::new(paths(&self.entries), self.seed);
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };
        gpu.engine
            .set_texture_provider(Box::new(CoreTextures(textures)));
        if self.current.is_none() {
            self.advance(false);
        }
    }

    /// Every preset found, in browser order.
    pub fn entries(&self) -> &Arc<Vec<PresetEntry>> {
        &self.entries
    }

    /// The preset on screen.
    pub fn current(&self) -> Option<&Path> {
        self.current.as_deref()
    }

    /// The settings to remember (`preset` is what is on screen now).
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn preset_count(&self) -> usize {
        self.entries.len()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether starting failed because no GPU could be opened.
    pub fn no_gpu(&self) -> bool {
        self.error().is_some_and(|e| e.starts_with(NO_GPU))
    }

    /// The element showing the picture, once there is one.
    pub fn surface(&self) -> Option<AnyElement> {
        self.gpu.as_ref()?.backend.surface()
    }

    /// Frames released by [`Self::suspend`], for the caller to drop from the window's atlas
    /// while the view is closed (and [`Self::frame`] does not run).
    pub fn take_stale(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.stale)
    }

    /// Tears the GPU side down (the view left the screen); the next frame builds it again.
    pub fn suspend(&mut self) {
        if let Some(gpu) = self.gpu.take() {
            self.stale.extend(gpu.backend.release());
        }
        self.current = None;
    }

    /// Draws the next frame of the visualizer. Call once per gpui frame, from `render`, while
    /// the view is on screen.
    pub fn frame(&mut self, window: &mut Window, pcm: &Mutex<PcmBuffer>) {
        if let Some(gpu) = &self.gpu {
            match gpu.backend.health(window) {
                Health::Fine => {}
                Health::Replaced => self.suspend(),
                Health::Lost => return self.suspend(),
            }
        }
        for image in self.stale.drain(..) {
            window.drop_image(image).ok();
        }

        let scale = window.scale_factor();
        let viewport = window.viewport_size();
        let window_size = [
            (f32::from(viewport.width) * scale).round() as u32,
            (f32::from(viewport.height) * scale).round() as u32,
        ];
        if window_size != self.wanted.0 {
            self.wanted = (window_size, Instant::now());
        }

        if self.gpu.is_none() && self.retry_at.is_none_or(|at| Instant::now() >= at) {
            match open(window, window_size, self.seed, &self.settings) {
                Ok(Some(opened)) => {
                    log::info!("lactea on {}", opened.what);
                    self.gpu = Some(Gpu {
                        engine: opened.engine,
                        control: opened.control,
                        backend: opened.backend,
                    });
                    self.error = None;
                    self.retry_at = None;
                    self.frame = 0;
                    self.started = Instant::now();
                    let remembered = self.settings.preset.clone();
                    self.start_preset(remembered.as_deref());
                }
                Ok(None) => return,
                Err(e) => {
                    if self.error.as_deref() != Some(&e) {
                        log::error!("lactea: {e}");
                    }
                    self.error = Some(e);
                    // Opening builds the engine and compiles shaders: not every frame.
                    self.retry_at = Some(Instant::now() + OPEN_RETRY);
                    return;
                }
            }
        }
        if self.gpu.is_none() {
            return;
        }
        if let Some(gpu) = self.gpu.as_mut() {
            let want = fit(self.wanted.0, gpu.backend.budget());
            if gpu.backend.size() != want
                && self.wanted.1.elapsed() >= RESIZE_SETTLE
                && let Err(e) = gpu.backend.resize(window, &mut gpu.engine, want)
            {
                log::warn!("lactea: resize to {want:?} failed: {e}");
                self.wanted.1 = Instant::now();
            }
        }

        for command in std::mem::take(&mut self.commands) {
            self.apply(command);
        }

        let samples = self.audio(pcm);
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };
        if !samples.is_empty() {
            gpu.engine.push_pcm_f32(&samples, 2);
        }
        let time = self.started.elapsed().as_secs_f64();
        let clock = lactea::FrameClock {
            time,
            frame: self.frame,
        };
        self.frame = self.frame.wrapping_add(1);
        gpu.backend.render(window, &mut gpu.engine, clock);
        let vol = gpu.engine.audio_frame().vol;
        if let Some(request) = gpu.control.update(time, vol) {
            self.advance(!request.hard_cut);
        }
    }

    /// The audio that arrived since the last frame, scaled by the sensitivity; silence once
    /// nothing was heard for a while.
    fn audio(&mut self, pcm: &Mutex<PcmBuffer>) -> Vec<f32> {
        let fresh = pcm
            .lock()
            .ok()
            .map(|buf| buf.read_since(&mut self.cursor, PCM_FEED_SAMPLES))
            .unwrap_or_default();
        let mut samples = if !fresh.is_empty() {
            self.last_pcm = Instant::now();
            fresh
        } else if self.last_pcm.elapsed() >= PCM_STALE_TIMEOUT {
            vec![0.0; SILENCE_SAMPLES]
        } else {
            return Vec::new();
        };
        let gain = self.settings.sensitivity.clamp(0.0, 2.0);
        if (gain - 1.0).abs() > f32::EPSILON {
            for s in &mut samples {
                *s *= gain;
            }
        }
        samples
    }

    fn apply(&mut self, command: Command) {
        match command {
            Command::Next => self.advance(true),
            Command::Load(path) => {
                self.try_load(&path, false);
            }
            Command::ToggleLock => {
                self.settings.locked = !self.settings.locked;
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.control.set_preset_locked(self.settings.locked);
                }
            }
        }
    }

    /// Puts the first preset on screen: the remembered one if it still loads, else the next of
    /// the rotation, else lactea's idle preset.
    fn start_preset(&mut self, remembered: Option<&Path>) {
        if remembered.is_some_and(|p| self.try_load(p, false)) {
            return;
        }
        self.advance(false);
        if self.current.is_none()
            && let Some(gpu) = self.gpu.as_mut()
            && let Err(e) = gpu.engine.load_idle_preset()
        {
            log::warn!("lactea: idle preset failed: {e}");
        }
    }

    /// Loads the next preset of the rotation.
    fn advance(&mut self, smooth: bool) {
        for _ in 0..MAX_SWITCH_ATTEMPTS {
            let Some(path) = self.playlist.next_preset().map(Path::to_path_buf) else {
                return;
            };
            if self.try_load(&path, smooth) {
                return;
            }
        }
    }

    fn try_load(&mut self, path: &Path, smooth: bool) -> bool {
        let Some(gpu) = self.gpu.as_mut() else {
            return false;
        };
        let bytes = match source::read_preset(path) {
            Ok(b) => b,
            Err(e) => {
                log::warn!("lactea: cannot read {}: {e}", path.display());
                return false;
            }
        };
        // The full file name: lactea dispatches on the extension.
        let name = path
            .file_name()
            .map_or_else(|| "preset".into(), |s| s.to_string_lossy().into_owned());
        let soft = smooth && self.current.is_some();
        let transition = if soft {
            lactea::Transition::Soft {
                seconds: SOFT_CUT_SECONDS,
            }
        } else {
            lactea::Transition::Cut
        };
        if let Err(e) = gpu.engine.load_preset(&bytes, &name, transition) {
            log::warn!("lactea: cannot load {}: {e}", path.display());
            return false;
        }
        let now = gpu.engine.last_frame_time();
        if soft {
            gpu.control.start_smoothing(now);
        } else {
            gpu.control.start_preset(now);
        }
        self.current = Some(path.to_path_buf());
        self.settings.preset = self.current.clone();
        true
    }
}

/// The paths of `entries`, in order: the rotation's items.
fn paths(entries: &[PresetEntry]) -> Vec<PathBuf> {
    entries.iter().map(|e| e.path.clone()).collect()
}

/// The presets and textures on disk (held in memory in the browser), found off the UI thread for
/// [`Viz::rescan`].
pub type Scan = (Vec<PresetEntry>, Textures);

/// Walks the preset and texture folders; blocking, so run it on a worker (the browser has no
/// folders to walk: there it is instant).
pub fn scan() -> Scan {
    (source::find_presets(), Textures::find())
}

/// The textures of [`source`] as lactea's [`lactea::TextureProvider`].
struct CoreTextures(Textures);

impl lactea::TextureProvider for CoreTextures {
    fn load(&mut self, name: &str) -> Option<lactea::Image> {
        let image = self.0.load(name)?;
        Some(lactea::Image {
            width: image.width,
            height: image.height,
            rgba8: image.rgba8,
        })
    }

    fn random_pool(&self) -> Vec<String> {
        self.0.names()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_snaps_and_bounds_the_render_size() {
        const BUDGET: u64 = 1920 * 1080;
        assert_eq!(fit([10, 10], BUDGET), [320, 180]);
        assert_eq!(fit([1000, 500], BUDGET), [992, 496]);
        let [w, h] = fit([3840, 2160], BUDGET);
        assert!(u64::from(w) * u64::from(h) <= BUDGET);
        assert_eq!([w % 16, h % 16], [0, 0]);
        let [w, h] = fit([1920, 1080], 1280 * 720);
        assert!(u64::from(w) * u64::from(h) <= 1280 * 720);
    }
}
