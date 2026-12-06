//! Prototype: the lactea visualizer in a gpui-ce window, on gpui's own GPU device.
//!
//! gpui-ce renders with wgpu 29, lactea with wgpu 31. They meet at raw Vulkan handles: gpui-ce's
//! device (`WgpuContextHandle`) gives its `VkInstance`/`VkDevice`/queue, `lactea_host::vulkan`
//! wraps them as a wgpu 31 device, and every frame lactea renders straight into the `VkImage` of a
//! gpui `WgpuRenderTarget`, which the window composites. No copy, no second device.
//!
//! Audio is synthetic (a kick and a chord) and the bundled aulos presets rotate every 20 s: this
//! only exercises the GPU path.

use std::ffi::{CStr, c_void};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ash::vk::Handle;
use gpui::{
    App, AppContext, Bounds, Context, DevicePixels, IntoElement, ParentElement, Render, Styled,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, rgb, size,
};
use gpui_ce_wgpu::wgpu as gwgpu;
use gpui_ce_wgpu::{WgpuContextHandle, WgpuRenderTarget};
use gpui_platform::application;

/// gpui's target and lactea's output: the same texel layout on both sides.
const GPUI_FORMAT: gwgpu::TextureFormat = gwgpu::TextureFormat::Rgba8Unorm;
const LACTEA_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const SAMPLE_RATE: u32 = 44_100;
const FPS: u32 = 60;
const PRESET_SECONDS: u64 = 20;

/// lactea on gpui's `VkDevice`.
struct Lactea {
    device: wgpu::Device,
    queue: wgpu::Queue,
    engine: lactea::Engine,
}

impl Lactea {
    /// Wrap gpui-ce's Vulkan device for lactea.
    fn open(context: &WgpuContextHandle, width: u32, height: u32) -> Result<Self, String> {
        // SAFETY: the handles come from gpui's live device, which outlives `Lactea` (it is dropped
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
        let engine = lactea::Engine::new(
            &device,
            &queue,
            lactea::EngineConfig {
                width,
                height,
                output_format: LACTEA_FORMAT,
                sample_rate: SAMPLE_RATE,
                fps: FPS,
                ..Default::default()
            },
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            device,
            queue,
            engine,
        })
    }

    /// Render one frame into gpui's target.
    fn render(
        &mut self,
        context: &WgpuContextHandle,
        target: &WgpuRenderTarget,
        clock: lactea::FrameClock,
    ) -> Result<(), String> {
        let (w, h) = (target.size().width.0 as u32, target.size().height.0 as u32);
        // gpui's wgpu tracks the target's layout itself: an empty pass on its side moves the image
        // to COLOR_ATTACHMENT_OPTIMAL, the layout lactea leaves it in, so gpui's own transition to
        // a sampled layout afterwards starts from the right one.
        let mut enc = context.device().create_command_encoder(&Default::default());
        drop(enc.begin_render_pass(&gwgpu::RenderPassDescriptor {
            color_attachments: &[Some(gwgpu::RenderPassColorAttachment {
                view: target.view(),
                resolve_target: None,
                depth_slice: None,
                ops: gwgpu::Operations {
                    load: gwgpu::LoadOp::Load,
                    store: gwgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        context.queue().submit([enc.finish()]);

        let texture = target.texture();
        // SAFETY: the target is a Vulkan texture of gpui's device, which lactea's device wraps.
        let image = unsafe {
            texture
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

/// A beat and a chord, so presets have something to react to.
struct Synth {
    t: u64,
}

impl Synth {
    fn next_frame(&mut self, out: &mut Vec<f32>) {
        out.clear();
        for _ in 0..SAMPLE_RATE / FPS {
            let s = self.t as f32 / SAMPLE_RATE as f32;
            let beat = s.fract() * 2.0 % 1.0;
            let kick = (-beat * 18.0).exp() * (std::f32::consts::TAU * 55.0 * s).sin();
            let chord: f32 = [220.0, 277.18, 329.63]
                .iter()
                .map(|f| (std::f32::consts::TAU * f * s).sin())
                .sum();
            let v = 0.6 * kick + 0.08 * chord;
            out.extend([v, v]);
            self.t += 1;
        }
    }
}

struct Visualizer {
    context: Option<WgpuContextHandle>,
    target: Option<WgpuRenderTarget>,
    lactea: Option<Lactea>,
    error: Option<String>,
    presets: Vec<PathBuf>,
    next_preset: usize,
    switched_at: Instant,
    started: Instant,
    frame: u32,
    synth: Synth,
    pcm: Vec<f32>,
}

impl Visualizer {
    fn new() -> Self {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../aulos-core/assets/presets");
        let mut presets: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map(|d| {
                d.filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().is_some_and(|e| e == "milk" || e == "milk2"))
                    .collect()
            })
            .unwrap_or_default();
        presets.sort();
        Self {
            context: None,
            target: None,
            lactea: None,
            error: None,
            presets,
            next_preset: 0,
            switched_at: Instant::now(),
            started: Instant::now(),
            frame: 0,
            synth: Synth { t: 0 },
            pcm: Vec::new(),
        }
    }

    fn reset_gpu(&mut self) {
        self.lactea = None;
        self.target = None;
        self.context = None;
    }

    fn load_next_preset(&mut self, soft: bool) {
        let Some(lactea) = self.lactea.as_mut() else {
            return;
        };
        for _ in 0..self.presets.len() {
            let path = &self.presets[self.next_preset % self.presets.len()];
            self.next_preset += 1;
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            let transition = if soft {
                lactea::Transition::Soft { seconds: 3.0 }
            } else {
                lactea::Transition::Cut
            };
            match lactea.engine.load_preset(&bytes, &name, transition) {
                Ok(_) => {
                    log::info!("preset: {name}");
                    break;
                }
                Err(e) => log::warn!("{name}: {e}"),
            }
        }
        self.switched_at = Instant::now();
    }

    fn render_gpu(&mut self, window: &Window) {
        let Some(context) = WgpuContextHandle::from_window(window) else {
            self.error = Some("this window has no wgpu context".into());
            return self.reset_gpu();
        };
        if context.device_lost()
            || self
                .context
                .as_ref()
                .is_some_and(|previous| !context.is_same_device(previous))
        {
            self.reset_gpu();
            if context.device_lost() {
                return;
            }
        }
        self.context = Some(context.clone());

        let scale = window.scale_factor();
        let viewport = window.viewport_size();
        let want = size(
            DevicePixels(((f32::from(viewport.width) * scale).round() as i32).max(16)),
            DevicePixels(((f32::from(viewport.height) * scale).round() as i32).max(16)),
        );
        let (w, h) = (want.width.0 as u32, want.height.0 as u32);
        if self.target.as_ref().is_none_or(|t| t.size() != want) {
            self.target = Some(WgpuRenderTarget::with_format(&context, want, GPUI_FORMAT));
            if let Some(lactea) = self.lactea.as_mut()
                && let Err(e) = lactea.engine.resize(w, h)
            {
                self.error = Some(e.to_string());
                return;
            }
        }
        if self.lactea.is_none() {
            match Lactea::open(&context, w, h) {
                Ok(lactea) => {
                    log::info!("lactea on gpui's device: {}", context.adapter_info().name);
                    self.lactea = Some(lactea);
                    self.error = None;
                    self.load_next_preset(false);
                }
                Err(e) => {
                    self.error = Some(e);
                    return;
                }
            }
        }
        if self.switched_at.elapsed() >= Duration::from_secs(PRESET_SECONDS) {
            self.load_next_preset(true);
        }

        self.synth.next_frame(&mut self.pcm);
        let (Some(lactea), Some(target)) = (self.lactea.as_mut(), self.target.as_ref()) else {
            return;
        };
        lactea.engine.push_pcm_f32(&self.pcm, 2);
        let clock = lactea::FrameClock {
            time: self.started.elapsed().as_secs_f64(),
            frame: self.frame,
        };
        self.frame = self.frame.wrapping_add(1);
        if let Err(e) = lactea.render(&context, target, clock) {
            self.error = Some(e);
        }
    }
}

impl Render for Visualizer {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        window.request_animation_frame();
        let had_error = self.error.is_some();
        self.render_gpu(window);
        if !had_error && let Some(e) = &self.error {
            log::error!("{e}");
        }
        if self.frame % 600 == 1 {
            log::info!("frame {}", self.frame);
        }
        let root = div()
            .size_full()
            .bg(rgb(0x000000))
            .text_color(rgb(0xffffff));
        match (&self.error, &self.target) {
            (Some(e), _) => root.p_4().child(format!("lactea: {e}")),
            (None, Some(target)) => root.child(target.surface().size_full()),
            (None, None) => root,
        }
    }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    application().run(|cx: &mut App| {
        cx.open_window(
            WindowOptions::new()
                .titlebar(Some(TitlebarOptions {
                    title: Some("aulos: lactea on gpui-ce".into()),
                    ..Default::default()
                }))
                .window_bounds(Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(960.0), px(540.0)),
                    cx,
                )))),
            |_, cx| cx.new(|_| Visualizer::new()),
        )
        .expect("open window");
        cx.activate(true);
    });
}
