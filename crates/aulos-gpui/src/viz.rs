//! The lactea visualizer on gpui's own GPU device.
//!
//! gpui-ce renders with wgpu 29, lactea with wgpu 31. They meet at raw Vulkan handles: gpui-ce's
//! device (`WgpuContextHandle`) gives its `VkInstance`/`VkDevice`/queue, `lactea_host::vulkan`
//! wraps them as a wgpu 31 device, and every frame lactea renders straight into the `VkImage` of
//! a gpui `WgpuRenderTarget`, which the window composites. No copy, no second device.
//!
//! The engine setup, preset rotation and PCM feed follow the egui app's `viz.rs`, but the
//! renderer runs on the UI thread, once per gpui frame, because the device belongs to gpui.

use std::ffi::{CStr, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ash::vk::Handle;
use aulos_core::player::pcm::PcmBuffer;
use aulos_core::visualizer::PCM_FEED_SAMPLES;
use aulos_core::visualizer::playlist::PresetPlaylist;
use aulos_core::visualizer::presets::PresetEntry;
use aulos_core::visualizer::source::{self, Textures};
use gpui::{AnyElement, DevicePixels, IntoElement, Styled, Window, size};
use gpui_ce_wgpu::wgpu as gwgpu;
use gpui_ce_wgpu::{WgpuContextHandle, WgpuRenderTarget};

/// gpui's target and lactea's output: the same texel layout on both sides.
const GPUI_FORMAT: gwgpu::TextureFormat = gwgpu::TextureFormat::Rgba8Unorm;
const LACTEA_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const SAMPLE_RATE: u32 = 44_100;
const FPS: u32 = 60;
const PRESET_SECONDS: f64 = 30.0;
const SOFT_CUT_SECONDS: f64 = 3.0;
const MAX_SWITCH_ATTEMPTS: usize = 5;
const MIN_SIZE: [u32; 2] = [320, 180];
const MAX_PIXELS: u64 = 1920 * 1080;
/// A new window size must hold this long before the render target follows it.
const RESIZE_SETTLE: Duration = Duration::from_millis(300);
/// No fresh audio for this long means silence: zeros let the analyser decay to idle.
const PCM_STALE_TIMEOUT: Duration = Duration::from_millis(100);
const SILENCE_SAMPLES: usize = (SAMPLE_RATE as usize / 60) * 2;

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
    Previous,
    ToggleLock,
    /// Puts this preset on screen (a hard cut).
    Load(PathBuf),
}

/// `size` limited to the render budget, snapped to multiples of 16.
fn fit([w, h]: [u32; 2]) -> [u32; 2] {
    let (mut w, mut h) = (w.max(MIN_SIZE[0]), h.max(MIN_SIZE[1]));
    let pixels = u64::from(w) * u64::from(h);
    if pixels > MAX_PIXELS {
        let k = (MAX_PIXELS as f64 / pixels as f64).sqrt();
        w = (f64::from(w) * k) as u32;
        h = (f64::from(h) * k) as u32;
    }
    [
        (w / 16 * 16).max(MIN_SIZE[0]),
        (h / 16 * 16).max(MIN_SIZE[1]),
    ]
}

/// lactea on gpui's `VkDevice`, with the render target it draws into.
struct Gpu {
    context: WgpuContextHandle,
    device: wgpu::Device,
    queue: wgpu::Queue,
    engine: lactea::Engine,
    control: lactea::PresetControl,
    target: WgpuRenderTarget,
    size: [u32; 2],
}

impl Gpu {
    /// Wraps gpui-ce's Vulkan device for lactea.
    fn open(
        context: &WgpuContextHandle,
        size: [u32; 2],
        seed: u64,
        settings: &Settings,
    ) -> Result<Self, String> {
        // SAFETY: the handles come from gpui's live device, which outlives `Gpu` (it is dropped
        // whenever the context changes or is lost).
        let (device, queue) = unsafe {
            let hal = context
                .device()
                .as_hal::<gwgpu::hal::api::Vulkan>()
                .ok_or("gpui-ce is not rendering with Vulkan")?;
            let instance = hal.shared_instance();
            let instance_extensions: Vec<&CStr> = instance.extensions().to_vec();
            let device_extensions: Vec<&CStr> = hal.enabled_device_extensions().to_vec();
            let host = lactea_host::vulkan::VulkanHost {
                get_instance_proc_addr: instance.entry().static_fn().get_instance_proc_addr
                    as *const c_void,
                instance: instance.raw_instance().handle().as_raw() as usize as *mut c_void,
                physical_device: hal.raw_physical_device().as_raw() as usize as *mut c_void,
                device: hal.raw_device().handle().as_raw() as usize as *mut c_void,
                queue_family_index: hal.queue_family_index(),
                queue_index: hal.queue_index(),
                api_version: instance.instance_api_version(),
                instance_extensions: &instance_extensions,
                device_extensions: &device_extensions,
            };
            lactea_host::vulkan::open_device(&host)?
        };
        let mut engine = lactea::Engine::new(
            &device,
            &queue,
            lactea::EngineConfig {
                width: size[0],
                height: size[1],
                seed,
                output_format: LACTEA_FORMAT,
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
        Ok(Self {
            context: context.clone(),
            device,
            queue,
            engine,
            control,
            target: WgpuRenderTarget::with_format(context, device_pixels(size), GPUI_FORMAT),
            size,
        })
    }

    /// Moves to `size`: a new render target and engine size.
    fn resize(&mut self, size: [u32; 2]) -> Result<(), String> {
        self.engine
            .resize(size[0], size[1])
            .map_err(|e| e.to_string())?;
        self.target =
            WgpuRenderTarget::with_format(&self.context, device_pixels(size), GPUI_FORMAT);
        self.size = size;
        Ok(())
    }

    /// Draws one frame into gpui's target.
    fn render(&mut self, clock: lactea::FrameClock) -> Result<(), String> {
        let [w, h] = self.size;
        // gpui's wgpu tracks the target's layout itself: an empty pass on its side moves the image
        // to COLOR_ATTACHMENT_OPTIMAL, the layout lactea leaves it in, so gpui's own transition
        // to a sampled layout afterwards starts from the right one.
        let mut enc = self
            .context
            .device()
            .create_command_encoder(&Default::default());
        drop(enc.begin_render_pass(&gwgpu::RenderPassDescriptor {
            color_attachments: &[Some(gwgpu::RenderPassColorAttachment {
                view: self.target.view(),
                resolve_target: None,
                depth_slice: None,
                ops: gwgpu::Operations {
                    load: gwgpu::LoadOp::Load,
                    store: gwgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        self.context.queue().submit([enc.finish()]);

        // SAFETY: the target is a Vulkan texture of gpui's device, which lactea's device wraps.
        let image = unsafe {
            self.target
                .texture()
                .as_hal::<gwgpu::hal::api::Vulkan>()
                .ok_or("the target is not a Vulkan texture")?
                .raw_handle()
                .as_raw()
        };
        let wrapped =
            unsafe { lactea_host::vulkan::wrap_image(&self.device, image, w, h, LACTEA_FORMAT) }?;
        let view = wrapped.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.engine.render(&mut enc, &view, clock);
        self.queue.submit(Some(enc.finish()));
        Ok(())
    }
}

fn device_pixels([w, h]: [u32; 2]) -> gpui::Size<DevicePixels> {
    size(DevicePixels(w as i32), DevicePixels(h as i32))
}

/// The visualizer: engine, presets and audio feed.
pub struct Viz {
    gpu: Option<Gpu>,
    error: Option<String>,
    settings: Settings,
    entries: Arc<Vec<PresetEntry>>,
    playlist: PresetPlaylist,
    seed: u64,
    /// The preset on screen, and those before it (for "previous").
    current: Option<PathBuf>,
    history: Vec<PathBuf>,
    commands: Vec<Command>,
    /// Read position in the session's PCM tap.
    cursor: u64,
    last_pcm: Instant,
    scaled: Vec<f32>,
    started: Instant,
    frame: u32,
    wanted: ([u32; 2], Instant),
}

impl Viz {
    pub fn new(settings: Settings) -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x9E37_79B9_7F4A_7C15, |d| d.as_nanos() as u64);
        let entries = Arc::new(source::find_presets());
        Self {
            gpu: None,
            error: None,
            playlist: PresetPlaylist::new(paths(&entries), seed),
            entries,
            seed,
            settings,
            current: None,
            history: Vec::new(),
            commands: Vec::new(),
            cursor: 0,
            last_pcm: Instant::now(),
            scaled: Vec::new(),
            started: Instant::now(),
            frame: 0,
            wanted: (MIN_SIZE, Instant::now()),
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

    /// Display name of the preset on screen: `category / name`.
    pub fn preset_name(&self) -> Option<String> {
        let path = self.current.as_ref()?;
        let entry = self.entries.iter().find(|e| &e.path == path);
        Some(match entry {
            Some(e) if !e.category.is_empty() => format!("{} / {}", e.category, e.name),
            Some(e) => e.name.clone(),
            None => path.file_stem()?.to_string_lossy().into_owned(),
        })
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The element showing the render target, once the GPU side exists.
    ///
    /// `size_full` is required: the surface otherwise lays out at zero size.
    pub fn surface(&self) -> Option<AnyElement> {
        self.gpu
            .as_ref()
            .map(|g| g.target.surface().size_full().into_any_element())
    }

    /// Tears the GPU side down (the view left the screen); the next frame builds it again.
    pub fn suspend(&mut self) {
        self.gpu = None;
        self.current = None;
    }

    /// Draws the next frame of the visualizer into its render target. Call once per gpui
    /// frame, from `render`, while the view is on screen.
    pub fn frame(&mut self, window: &Window, pcm: &Mutex<PcmBuffer>) {
        let Some(context) = WgpuContextHandle::from_window(window) else {
            self.error = Some("this window has no wgpu context".into());
            return self.suspend();
        };
        if context.device_lost()
            || self
                .gpu
                .as_ref()
                .is_some_and(|g| !context.is_same_device(&g.context))
        {
            self.suspend();
            if context.device_lost() {
                return;
            }
        }

        let scale = window.scale_factor();
        let viewport = window.viewport_size();
        let want = fit([
            (f32::from(viewport.width) * scale).round() as u32,
            (f32::from(viewport.height) * scale).round() as u32,
        ]);
        if want != self.wanted.0 {
            self.wanted = (want, Instant::now());
        }

        if self.gpu.is_none() {
            match Gpu::open(&context, want, self.seed, &self.settings) {
                Ok(gpu) => {
                    log::info!("lactea on gpui's device: {}", context.adapter_info().name);
                    self.gpu = Some(gpu);
                    self.error = None;
                    self.frame = 0;
                    self.started = Instant::now();
                    let remembered = self.settings.preset.clone();
                    self.start_preset(remembered.as_deref());
                }
                Err(e) => {
                    if self.error.as_deref() != Some(&e) {
                        log::error!("lactea: {e}");
                    }
                    self.error = Some(e);
                    return;
                }
            }
        }
        if let Some(gpu) = self.gpu.as_mut()
            && gpu.size != want
            && self.wanted.1.elapsed() >= RESIZE_SETTLE
            && let Err(e) = gpu.resize(want)
        {
            log::warn!("lactea: resize to {want:?} failed: {e}");
            self.wanted.1 = Instant::now();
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
        if let Err(e) = gpu.render(clock) {
            self.error = Some(e);
            return;
        }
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
        let samples = if !fresh.is_empty() {
            self.last_pcm = Instant::now();
            fresh
        } else if self.last_pcm.elapsed() >= PCM_STALE_TIMEOUT {
            vec![0.0; SILENCE_SAMPLES]
        } else {
            return Vec::new();
        };
        let gain = self.settings.sensitivity.clamp(0.0, 2.0);
        if (gain - 1.0).abs() > f32::EPSILON {
            self.scaled.clear();
            self.scaled.extend(samples.iter().map(|s| s * gain));
            return std::mem::take(&mut self.scaled);
        }
        samples
    }

    fn apply(&mut self, command: Command) {
        match command {
            Command::Next => self.advance(true),
            Command::Previous => {
                // The top of the history is the preset on screen.
                if self.history.len() > 1 {
                    self.history.pop();
                    if let Some(path) = self.history.last().cloned() {
                        self.try_load(&path, true, false);
                    }
                }
            }
            Command::Load(path) => {
                self.try_load(&path, false, true);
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
        if remembered.is_some_and(|p| self.try_load(p, false, true)) {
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
            if self.try_load(&path, smooth, true) {
                return;
            }
        }
    }

    fn try_load(&mut self, path: &Path, smooth: bool, remember: bool) -> bool {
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
        if remember {
            self.history.push(path.to_path_buf());
            if self.history.len() > 64 {
                self.history.remove(0);
            }
        }
        true
    }
}

/// The paths of `entries`, in order: the rotation's items.
fn paths(entries: &[PresetEntry]) -> Vec<PathBuf> {
    entries.iter().map(|e| e.path.clone()).collect()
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
        assert_eq!(fit([10, 10]), [320, 180]);
        assert_eq!(fit([1000, 500]), [992, 496]);
        let [w, h] = fit([3840, 2160]);
        assert!(u64::from(w) * u64::from(h) <= MAX_PIXELS);
        assert_eq!([w % 16, h % 16], [0, 0]);
    }
}
