//! lactea on gpui's `MTLDevice` (macOS, gpui's wgpu renderer): `lactea_host::metal` wraps the
//! device and command queue of gpui-ce's wgpu 29 device as a wgpu 31 device, and every frame
//! lactea renders straight into the `MTLTexture` of the shared target. lactea commits to gpui's
//! own queue, so gpui's later pass sampling the target sees the finished frame.

use std::ffi::c_void;

use gpui::{AnyElement, Window};
use gpui_ce_wgpu::WgpuContextHandle;
use gpui_ce_wgpu::wgpu as gwgpu;

use super::shared::{BUDGET, LACTEA_FORMAT, Shared};
use super::{Backend, Health, Opened, Settings, engine_for, fit};

struct Metal {
    shared: Shared,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// Wraps gpui-ce's Metal device for lactea. `Ok(None)`: the device is lost.
pub(super) fn open(
    window: &Window,
    window_size: [u32; 2],
    seed: u64,
    settings: &Settings,
) -> Result<Option<Opened>, String> {
    // Without the wgpu renderer (`gpui_platform/macos-wgpu`) windows carry no wgpu context.
    let context =
        WgpuContextHandle::from_window(window).ok_or("this window has no wgpu context")?;
    if context.device_lost() {
        return Ok(None);
    }
    let size = fit(window_size, BUDGET);
    // SAFETY: the objects belong to gpui's live device; lactea retains what it keeps, and the
    // device is dropped whenever gpui's changes or is lost (see `Backend::health`).
    let (device, queue) = unsafe {
        let hal_device = context
            .device()
            .as_hal::<gwgpu::hal::api::Metal>()
            .ok_or("gpui-ce is not rendering with Metal")?;
        let hal_queue = context
            .queue()
            .as_hal::<gwgpu::hal::api::Metal>()
            .ok_or("gpui-ce is not rendering with Metal")?;
        let host = lactea_host::metal::MetalHost {
            device: &**hal_device.raw_device() as *const _ as *mut c_void,
            command_queue: hal_queue.as_raw() as *const _ as *mut c_void,
        };
        lactea_host::metal::open_device(&host)?
    };
    let (engine, control) = engine_for(&device, &queue, size, seed, settings, LACTEA_FORMAT)?;
    Ok(Some(Opened {
        engine,
        control,
        what: format!("gpui's Metal device ({})", context.adapter_info().name),
        backend: Box::new(Metal {
            shared: Shared::new(context, size),
            device,
            queue,
        }),
    }))
}

impl Backend for Metal {
    fn size(&self) -> [u32; 2] {
        self.shared.size()
    }

    fn budget(&self) -> u64 {
        BUDGET
    }

    fn health(&self, window: &Window) -> Health {
        self.shared.health(window)
    }

    fn resize(
        &mut self,
        _window: &mut Window,
        engine: &mut lactea::Engine,
        size: [u32; 2],
    ) -> Result<(), String> {
        engine.resize(size[0], size[1]).map_err(|e| e.to_string())?;
        self.shared.resize(size);
        Ok(())
    }

    fn render(
        &mut self,
        _window: &mut Window,
        engine: &mut lactea::Engine,
        clock: lactea::FrameClock,
    ) -> Result<(), String> {
        let [w, h] = self.shared.size();
        self.shared.prime();
        let texture = self.shared.texture();
        // SAFETY: the target is a Metal texture of gpui's device, which lactea's device wraps;
        // `wrap_texture` retains it.
        let wrapped = unsafe {
            let hal = texture
                .as_hal::<gwgpu::hal::api::Metal>()
                .ok_or("the target is not a Metal texture")?;
            lactea_host::metal::wrap_texture(
                &self.device,
                hal.raw_handle() as *const _ as *mut c_void,
                w,
                h,
                LACTEA_FORMAT,
            )
        }?;
        let view = wrapped.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        engine.render(&mut enc, &view, clock);
        self.queue.submit(Some(enc.finish()));
        Ok(())
    }

    fn surface(&self) -> Option<AnyElement> {
        Some(self.shared.surface())
    }
}
