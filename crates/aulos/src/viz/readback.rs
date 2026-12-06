//! lactea on a device of its own, with every finished frame read back to the CPU and shown as a
//! gpui image. It needs nothing from the windowing backend, so it is the fallback everywhere
//! gpui's device cannot be shared: Windows (Direct3D 11), and Android.
//!
//! `lactea_host::FrameReader` copies the target into a ring of staging buffers and maps them
//! without waiting; each gpui frame takes the newest finished frame, if any, as a new
//! [`RenderImage`] and drops the one it replaces from gpui's atlas. At most one frame is in
//! flight on the GPU: while the last one has not completed, no new one is rendered.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{AnyElement, IntoElement, ObjectFit, RenderImage, Styled, StyledImage, Window, img};
use image::{Frame, RgbaImage};
use lactea_host::FrameReader;

use super::{Backend, Opened, Settings, engine_for, fit};

/// gpui's image pixels are BGRA, so lactea renders them that way and nothing is swizzled.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
/// Every frame crosses the PCIe bus, the CPU and gpui's atlas upload: keep it small and let the
/// compositor scale it up.
const BUDGET: u64 = 1280 * 720;
/// Staging buffers: one being written, the rest waiting to be mapped or read.
const STAGING: usize = 3;

struct Readback {
    device: wgpu::Device,
    queue: wgpu::Queue,
    target: wgpu::Texture,
    view: wgpu::TextureView,
    reader: FrameReader,
    size: [u32; 2],
    /// Submitted frames the GPU has not finished.
    in_flight: Arc<AtomicUsize>,
    /// A frame-sized buffer for the next read, kept while nothing new arrived.
    spare: Option<Vec<u8>>,
    /// The frame on screen; gpui caches it in its atlas until it is dropped there.
    image: Option<Arc<RenderImage>>,
}

/// Opens lactea's own device, and the engine on it.
pub(super) fn open(
    window_size: [u32; 2],
    seed: u64,
    settings: &Settings,
) -> Result<Opened, String> {
    let size = fit(window_size, BUDGET);
    let gpu = lactea_host::gpu::init_gpu().map_err(|e| format!("{}{e}", super::NO_GPU))?;
    // The default handler panics; a failed frame is only a lost frame.
    gpu.device
        .on_uncaptured_error(Arc::new(|e| log::error!("lactea (wgpu): {e}")));
    let (engine, control) = engine_for(&gpu.device, &gpu.queue, size, seed, settings, FORMAT)?;
    let (target, view) = target(&gpu.device, size);
    let reader = FrameReader::new(&gpu.device, size[0], size[1], STAGING);
    Ok(Opened {
        engine,
        control,
        what: format!("its own device ({}), reading frames back", gpu.adapter_name),
        backend: Box::new(Readback {
            device: gpu.device,
            queue: gpu.queue,
            target,
            view,
            reader,
            size,
            in_flight: Arc::default(),
            spare: None,
            image: None,
        }),
    })
}

/// The texture the engine renders into, readable by the copy to the staging buffers.
fn target(device: &wgpu::Device, [width, height]: [u32; 2]) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("lactea read-back target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    (texture, view)
}

impl Readback {
    /// Takes the newest finished frame, if there is one, as the image on screen.
    fn collect(&mut self, window: &mut Window) {
        let [w, h] = self.size;
        let mut pixels = self
            .spare
            .take()
            .unwrap_or_else(|| vec![0; self.reader.frame_len()]);
        match self.reader.read_latest(&self.device, &mut pixels) {
            Ok(true) => {
                let Some(buffer) = RgbaImage::from_raw(w, h, pixels) else {
                    return;
                };
                let image = Arc::new(RenderImage::new(vec![Frame::new(buffer)]));
                if let Some(old) = self.image.replace(image) {
                    window.drop_image(old).ok();
                }
            }
            Ok(false) => self.spare = Some(pixels),
            Err(e) => {
                log::warn!("lactea: {e}");
                self.spare = Some(pixels);
            }
        }
    }
}

impl Backend for Readback {
    fn size(&self) -> [u32; 2] {
        self.size
    }

    fn budget(&self) -> u64 {
        BUDGET
    }

    fn resize(
        &mut self,
        _window: &mut Window,
        engine: &mut lactea::Engine,
        size: [u32; 2],
    ) -> Result<(), String> {
        engine.resize(size[0], size[1]).map_err(|e| e.to_string())?;
        (self.target, self.view) = target(&self.device, size);
        self.reader = FrameReader::new(&self.device, size[0], size[1], STAGING);
        self.spare = None;
        self.size = size;
        Ok(())
    }

    fn render(
        &mut self,
        window: &mut Window,
        engine: &mut lactea::Engine,
        clock: lactea::FrameClock,
    ) -> Result<(), String> {
        // Reading polls the device, which also completes the finished frames' callbacks.
        self.collect(window);
        if self.in_flight.load(Ordering::Acquire) > 0 {
            return Ok(());
        }
        let mut enc = self.device.create_command_encoder(&Default::default());
        engine.render(&mut enc, &self.view, clock);
        let copied = self.reader.copy(&mut enc, &self.target);
        self.queue.submit(Some(enc.finish()));
        if copied {
            self.reader.submitted();
        }
        self.in_flight.fetch_add(1, Ordering::AcqRel);
        let in_flight = Arc::clone(&self.in_flight);
        self.queue.on_submitted_work_done(move || {
            in_flight.fetch_sub(1, Ordering::AcqRel);
        });
        Ok(())
    }

    fn surface(&self) -> Option<AnyElement> {
        let image = self.image.clone()?;
        Some(
            img(image)
                .object_fit(ObjectFit::Contain)
                .size_full()
                .into_any_element(),
        )
    }

    fn release(self: Box<Self>) -> Vec<Arc<RenderImage>> {
        self.image.into_iter().collect()
    }
}
