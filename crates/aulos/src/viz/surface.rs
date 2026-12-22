//! lactea on gpui's own wgpu device (Linux, FreeBSD, macOS, the browser).
//!
//! gpui-ce's renderer and lactea are on the same wgpu, so lactea gets gpui's `Device` and `Queue`
//! and every frame is rendered straight into a texture gpui composites: no raw native handles, no
//! second device, no copy.

use gpui::{AnyElement, DevicePixels, IntoElement, Styled, Window, size};
use gpui_ce_wgpu::{WgpuBackend, WgpuContextHandle, WgpuRenderTarget};

use super::{Backend, Health, NO_GPU, Opened, Settings, engine_for, fit};

/// The texel layout of the target and of lactea's output.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Pixels the target may hold: the GPU does the scaling, so this is generous.
const BUDGET: u64 = 1920 * 1080;

/// gpui's device with the target lactea draws into.
struct Surface {
    context: WgpuContextHandle,
    target: WgpuRenderTarget,
    size: [u32; 2],
}

fn device_pixels([w, h]: [u32; 2]) -> gpui::Size<DevicePixels> {
    size(DevicePixels(w as i32), DevicePixels(h as i32))
}

/// Whether lactea can run on `backend`: the ones its shaders were validated on.
fn usable(backend: WgpuBackend) -> bool {
    matches!(
        backend,
        WgpuBackend::BrowserWebGpu
            | WgpuBackend::Native(
                wgpu::Backend::Vulkan | wgpu::Backend::Metal | wgpu::Backend::Dx12
            )
    )
}

/// Opens lactea on `window`'s device. `Ok(None)`: the device is lost, try again later.
/// Whether `window` renders with a backend lactea cannot use.
#[cfg(target_arch = "wasm32")]
pub(super) fn unusable(window: &Window) -> bool {
    WgpuContextHandle::from_window(window).is_some_and(|context| !usable(context.backend()))
}

pub(super) fn open(
    window: &Window,
    window_size: [u32; 2],
    seed: u64,
    settings: &Settings,
) -> Result<Option<Opened>, String> {
    let context =
        WgpuContextHandle::from_window(window).ok_or("this window has no wgpu context")?;
    if context.device_lost() {
        return Ok(None);
    }
    let backend = context.backend();
    if !usable(backend) {
        return Err(format!(
            "{NO_GPU}gpui renders with {backend:?}, which lactea cannot use"
        ));
    }
    let size = fit(window_size, BUDGET);
    let (engine, control) = engine_for(
        context.device(),
        context.queue(),
        size,
        seed,
        settings,
        FORMAT,
    )?;
    Ok(Some(Opened {
        engine,
        control,
        what: format!(
            "gpui's device ({}, {backend:?})",
            context.adapter_info().name
        ),
        backend: Box::new(Surface {
            target: WgpuRenderTarget::with_format(&context, device_pixels(size), FORMAT),
            context,
            size,
        }),
    }))
}

impl Backend for Surface {
    fn size(&self) -> [u32; 2] {
        self.size
    }

    fn budget(&self) -> u64 {
        BUDGET
    }

    /// Whether `window` still renders with the device the target was made on.
    fn health(&self, window: &Window) -> Health {
        let Some(context) = WgpuContextHandle::from_window(window) else {
            return Health::Replaced;
        };
        if context.device_lost() {
            Health::Lost
        } else if context.is_same_device(&self.context) {
            Health::Fine
        } else {
            Health::Replaced
        }
    }

    fn resize(
        &mut self,
        _window: &mut Window,
        engine: &mut lactea::Engine,
        size: [u32; 2],
    ) -> Result<(), String> {
        engine.resize(size[0], size[1]).map_err(|e| e.to_string())?;
        self.target = WgpuRenderTarget::with_format(&self.context, device_pixels(size), FORMAT);
        self.size = size;
        Ok(())
    }

    fn render(
        &mut self,
        _window: &mut Window,
        engine: &mut lactea::Engine,
        clock: lactea::FrameClock,
    ) {
        let mut enc = self
            .context
            .device()
            .create_command_encoder(&Default::default());
        engine.render(&mut enc, self.target.view(), clock);
        self.context.queue().submit(Some(enc.finish()));
    }

    /// `size_full` is required: the surface otherwise lays out at zero size.
    fn surface(&self) -> Option<AnyElement> {
        Some(self.target.surface().size_full().into_any_element())
    }
}
