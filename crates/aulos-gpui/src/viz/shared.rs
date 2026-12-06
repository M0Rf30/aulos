//! The render target of the backends that run lactea on gpui's own device: a texture of gpui's
//! wgpu 29 device that lactea (wgpu 31) draws into through native handles and gpui composites.

use std::sync::Arc;

use gpui::{AnyElement, DevicePixels, IntoElement, Styled, Window, size};
use gpui_ce_wgpu::wgpu as gwgpu;
use gpui_ce_wgpu::{WgpuContextHandle, WgpuRenderTarget};

use super::Health;

/// gpui's target and lactea's output: the same texel layout on both sides.
pub(super) const GPUI_FORMAT: gwgpu::TextureFormat = gwgpu::TextureFormat::Rgba8Unorm;
pub(super) const LACTEA_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Pixels the shared target may hold: the GPU does the scaling, so this is generous.
pub(super) const BUDGET: u64 = 1920 * 1080;

/// gpui's device with the target lactea draws into.
pub(super) struct Shared {
    pub(super) context: WgpuContextHandle,
    target: WgpuRenderTarget,
    size: [u32; 2],
}

impl Shared {
    pub(super) fn new(context: WgpuContextHandle, size: [u32; 2]) -> Self {
        let target = WgpuRenderTarget::with_format(&context, device_pixels(size), GPUI_FORMAT);
        Self {
            context,
            target,
            size,
        }
    }

    pub(super) fn size(&self) -> [u32; 2] {
        self.size
    }

    /// A fresh target of `size`.
    pub(super) fn resize(&mut self, size: [u32; 2]) {
        self.target =
            WgpuRenderTarget::with_format(&self.context, device_pixels(size), GPUI_FORMAT);
        self.size = size;
    }

    pub(super) fn texture(&self) -> Arc<gwgpu::Texture> {
        self.target.texture()
    }

    /// The element compositing the target. `size_full` is required: the surface otherwise lays
    /// out at zero size.
    pub(super) fn surface(&self) -> AnyElement {
        self.target.surface().size_full().into_any_element()
    }

    /// Whether `window` still renders with the device the target was made on.
    pub(super) fn health(&self, window: &Window) -> Health {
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

    /// Runs an empty pass over the target on gpui's side. gpui's wgpu tracks the target's state
    /// itself (initialisation, and on Vulkan the image layout): after the pass the target is in
    /// the state a render pass leaves it in (the one lactea leaves it in as well), so gpui's own
    /// transition to a sampled state afterwards starts from the right one.
    pub(super) fn prime(&self) {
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
    }
}

fn device_pixels([w, h]: [u32; 2]) -> gpui::Size<DevicePixels> {
    size(DevicePixels(w as i32), DevicePixels(h as i32))
}
