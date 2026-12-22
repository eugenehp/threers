//! Renderers on one device share their built-in shader modules (#13).
//!
//! Creating a module from WGSL has the backend parse and validate it, about
//! 15 ms for the main shader on an Apple GPU, and every renderer used to make
//! its own: a new canvas, a bloom's glow and mask renderers, a warm-up
//! renderer each paid it in their first frame. Now the first renderer's
//! modules serve the rest, a device of another `Arc` keeps its own, and
//! `Renderer::prepare_shader_modules` makes the main shader's ahead — the
//! very modules a renderer then uses, not copies beside them.
//!
//! Skipped without a GPU adapter.

use std::sync::Arc;

use threers::renderer::{Renderer, RendererOptions};

const W: u32 = 32;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

struct Gpu {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
}

fn gpu() -> Option<Gpu> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::default(),
        compatible_surface: None,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .ok()?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("shared shader modules test device"),
        required_features: wgpu::Features::empty(),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some(Gpu {
        device: Arc::new(device),
        queue: Arc::new(queue),
    })
}

/// Lazy: the modules are made at construction either way, and the pipelines
/// (most of an eager renderer's minute on CI's software Vulkan) are not needed.
fn renderer(gpu: &Gpu) -> Renderer {
    Renderer::new_lazy(gpu.device.clone(), gpu.queue.clone(), FORMAT, W, W)
}

#[test]
fn renderers_on_a_device_parse_each_built_in_module_once() {
    let (Some(plain), Some(prepared_gpu)) = (gpu(), gpu()) else {
        eprintln!("skipping: no GPU adapter");
        return;
    };

    // A device with no preparation: what one renderer's store holds.
    let first = renderer(&plain);
    let own = first.shared_shader_module_count();
    assert!(own > 1, "the renderer made {own} built-in modules");
    let second = renderer(&plain);
    assert_eq!(
        second.shared_shader_module_count(),
        own,
        "a second renderer parsed modules the first had made"
    );

    // Prepared ahead: the main shader and its discard-free twin. A renderer
    // then finds both and adds only its other built-ins, so its store ends
    // as large as the plain device's: a main shader or twin built from other
    // source than the prepared one would add a module beside it.
    let prepared =
        Renderer::prepare_shader_modules(&prepared_gpu.device, &RendererOptions::default());
    assert_eq!(prepared.module_count(), 2);
    let third = renderer(&prepared_gpu);
    assert_eq!(
        third.shared_shader_module_count(),
        own,
        "the renderer did not use the prepared modules"
    );
    assert_eq!(prepared.module_count(), own);

    drop((first, second, third));
}
