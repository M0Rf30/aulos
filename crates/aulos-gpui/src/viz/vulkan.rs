//! lactea on gpui's `VkDevice` (Linux, FreeBSD): `lactea_host::vulkan` wraps gpui-ce's
//! `VkInstance`/`VkDevice`/queue as a wgpu 31 device, and every frame lactea renders straight into
//! the `VkImage` of the shared target.

use std::ffi::{CStr, c_void};

use ash::vk::Handle;
use gpui::{AnyElement, Window};
use gpui_ce_wgpu::WgpuContextHandle;
use gpui_ce_wgpu::wgpu as gwgpu;

use super::shared::{BUDGET, LACTEA_FORMAT, Shared};
use super::{Backend, Health, Opened, Settings, engine_for, fit};

struct Vulkan {
    shared: Shared,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// Wraps gpui-ce's Vulkan device for lactea. `Ok(None)`: the device is lost.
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
    let size = fit(window_size, BUDGET);
    // SAFETY: the handles come from gpui's live device, which outlives `Vulkan` (it is dropped
    // whenever the context changes or is lost, see `Backend::health`).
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
    let (engine, control) = engine_for(&device, &queue, size, seed, settings, LACTEA_FORMAT)?;
    Ok(Some(Opened {
        engine,
        control,
        what: format!("gpui's Vulkan device ({})", context.adapter_info().name),
        backend: Box::new(Vulkan {
            shared: Shared::new(context, size),
            device,
            queue,
        }),
    }))
}

impl Backend for Vulkan {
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
        // SAFETY: the target is a Vulkan texture of gpui's device, which lactea's device wraps.
        let image = unsafe {
            self.shared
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
        engine.render(&mut enc, &view, clock);
        self.queue.submit(Some(enc.finish()));
        Ok(())
    }

    fn surface(&self) -> Option<AnyElement> {
        Some(self.shared.surface())
    }
}
