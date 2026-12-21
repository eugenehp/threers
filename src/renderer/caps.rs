//! What the device can actually do, for the passes that need more than WebGL2.
//!
//! WebGL2 has no compute stage and no storage buffers. wgpu does not refuse such
//! a device — it reports the shortfall by *zeroing* the corresponding limits, so
//! a pass that assumes compute is available gets a pipeline that was never
//! created and a frame that silently misses a step. On a canvas that looks like
//! a black or unchanged image at a full frame rate, which is far harder to place
//! than an error would be.
//!
//! So the passes that need compute ask here first and return `None` when the
//! answer is no, which their callers already handle as "this effect is
//! unavailable" rather than as a failure.
//!
//! The thresholds are read off `wgpu::Limits::downlevel_webgl2_defaults()`
//! rather than written down, and the tests compare against that same constant —
//! so if wgpu's idea of WebGL2 changes, the tests say so instead of the browser.

/// Whether shaders on a device with these limits can run compute passes.
pub fn limits_support_compute(limits: &wgpu::Limits) -> bool {
    limits.max_compute_workgroup_size_x > 0
        && limits.max_compute_workgroup_size_y > 0
        && limits.max_compute_invocations_per_workgroup > 0
        && limits.max_compute_workgroups_per_dimension > 0
}

/// Whether shaders on a device with these limits can bind storage buffers.
///
/// A [`ShaderMaterial`] may bind up to three of its own, and the clustered
/// light list is one more ([`limits_support_clustered_lights`]).
///
/// [`ShaderMaterial`]: crate::materials::ShaderMaterial
pub fn limits_support_storage_buffers(limits: &wgpu::Limits) -> bool {
    limits.max_storage_buffers_per_shader_stage > 0
}

/// Storage buffers a fragment stage binds when a [`ShaderMaterial`] draws
/// with the clustered light list in the frame group: the material's three
/// and the list. wgpu counts a stage's storage buffers over the whole
/// pipeline layout, used by the shader or not, so the frame group may only
/// carry the list where there is room for all four — and four is exactly
/// what `Limits::downlevel_defaults`, the limits native devices are opened
/// with, allows. The list is therefore one buffer, bound to the fragment
/// stage alone.
///
/// [`ShaderMaterial`]: crate::materials::ShaderMaterial
pub const CLUSTERED_LAYOUT_STORAGE_BUFFERS: u32 = 4;

/// Whether a device with these limits has room for the clustered light list
/// (`renderer::light_clusters`): [`CLUSTERED_LAYOUT_STORAGE_BUFFERS`] storage
/// buffers a stage, and a megabyte of one bound — the default list is about
/// 350 kB.
pub fn limits_support_clustered_lights(limits: &wgpu::Limits) -> bool {
    limits.max_storage_buffers_per_shader_stage >= CLUSTERED_LAYOUT_STORAGE_BUFFERS
        && limits.max_storage_buffer_binding_size >= 1 << 20
}

/// Whether a texture may declare alternative view formats.
///
/// wgpu reports this as `DownlevelFlags::VIEW_FORMATS`, an adapter property, so
/// the same inference applies — WebGL2 is the only backend here without a
/// compute stage. Render targets
/// normally declare both the sRGB and the linear spelling of their format so a
/// later pass can choose how the bytes are interpreted on read; where that is
/// unavailable the texture has to be created without them, and such a
/// reinterpreting view simply cannot be made.
pub fn supports_view_formats(device: &wgpu::Device) -> bool {
    supports_compute(device)
}

/// Whether each colour attachment may carry its own blend state.
///
/// wgpu reports this as `DownlevelFlags::INDEPENDENT_BLEND`, which is an
/// *adapter* property and so not reachable from a device, so it is inferred from
/// the absence of a compute stage: WebGL2 is the only backend this crate targets
/// without one. WebGL2 blends every attachment
/// alike, which the order-independent transparency pass cannot work with: it
/// accumulates weighted colour and coverage into two attachments that need
/// different blend equations.
pub fn supports_independent_blend(device: &wgpu::Device) -> bool {
    supports_compute(device)
}

/// Whether a shader can read a multisampled texture.
///
/// WebGL2 is OpenGL ES 3.0, which has no `sampler2DMS`; every other backend
/// this crate targets has one. Inferred, as
/// [`supports_independent_blend`] is, from the absence of compute there. The
/// screen-space refraction pass needs it to multisample: the glass marches a
/// single-sampled depth, resolved from the multisampled one.
pub fn supports_multisampled_textures(device: &wgpu::Device) -> bool {
    supports_compute(device)
}

/// Whether this device can copy a depth texture to another. WebGL2 cannot:
/// wgpu's GL backend copies through `glCopyTexSubImage2D`, which takes colour
/// attachments only, and every frame fails with "Depth stencil texture in
/// color attachment". Like the others here, read off the limits — WebGL2 is
/// the device without compute.
pub fn supports_depth_copies(device: &wgpu::Device) -> bool {
    supports_compute(device)
}

/// Whether this device can run compute passes.
pub fn supports_compute(device: &wgpu::Device) -> bool {
    limits_support_compute(&device.limits())
}

/// Whether this device can bind storage buffers in a shader.
pub fn supports_storage_buffers(device: &wgpu::Device) -> bool {
    limits_support_storage_buffers(&device.limits())
}

/// Whether the renderer clusters point and spot lights on this device:
/// [`limits_support_clustered_lights`], and not a browser build.
///
/// Not in a browser yet, whatever its limits. The clustered shader's light
/// loops are bounded per fragment, and a browser's WGSL compiler enforces a
/// rule naga does not (no implicit derivative in non-uniform control flow).
/// The loops hold none, but that has only been read, not compiled by a
/// browser — and a module a browser rejects fails asynchronously, as a black
/// canvas for every scene rather than an error. Until the clustered sources
/// have been through one, a browser keeps the frame uniform's eight lights.
pub fn supports_clustered_lights(device: &wgpu::Device) -> bool {
    !cfg!(target_arch = "wasm32") && limits_support_clustered_lights(&device.limits())
}

/// Sampled textures the custom (`ShaderMaterial`) pipeline layout binds, the
/// two volume slots included: frame (1) + the mesh/user group with the volumes
/// (9) + the shared custom tex group (2) + the environment (2).
///
/// It is the same fourteen on every backend. WebGPU, Metal and Vulkan count
/// sampled textures per shader stage, where the full environment's shadow maps
/// and area-light table do not push a `ShaderMaterial` — which does its own
/// lighting and samples none of them — over the floor of sixteen. wgpu's GL
/// backend instead gives every texture entry in the whole pipeline layout a
/// unit of its own, and WebGL2 has sixteen; there the custom pipeline takes a
/// trimmed environment (the IBL cube and its 2D fallback, nothing else) so the
/// count comes to this same fourteen rather than the eighteen the full group
/// plus volumes would — and going over panics inside wgpu-hal rather than
/// failing validation. See the custom env layout in `renderer`.
/// A shader there that does read shadows or area lights takes the full
/// environment without the volumes instead, which comes to exactly sixteen.
pub const CUSTOM_LAYOUT_TEXTURES: u32 = 14;

/// Whether a `ShaderMaterial`'s two volume slots (two 3D textures and a
/// sampler) fit beside everything else it binds. They are not storage buffers
/// — WebGL2 has 3D textures — so the test is the custom layout's texture
/// budget, which the renderer keeps to [`CUSTOM_LAYOUT_TEXTURES`] on every
/// backend, not whether storage buffers exist.
pub fn supports_shader_material_volumes(device: &wgpu::Device) -> bool {
    device.limits().max_sampled_textures_per_shader_stage >= CUSTOM_LAYOUT_TEXTURES
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every inference here matches what the adapter actually reports.
    ///
    /// Three of these functions answer from the absence of a compute stage
    /// because the property they describe is an *adapter* downlevel flag and so
    /// not reachable from a `Device`. The reasoning is that WebGL2 is the only
    /// backend this crate targets that lacks compute, and also the only one that
    /// lacks the rest — sound over that set rather than in general.
    ///
    /// This holds the reasoning to the authority on whatever device the suite
    /// runs on: the adapter's own `DownlevelCapabilities`. If a backend ever
    /// arrives that has compute but not independent blend, or view formats but
    /// not compute, this fails here rather than somewhere in a frame.
    #[test]
    fn the_inferences_match_the_adapter() {
        let mut d = wgpu::InstanceDescriptor::new_without_display_handle();
        d.backends = wgpu::Backends::PRIMARY;
        let instance = wgpu::Instance::new(d);
        let Ok(adapter) =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                compatible_surface: None,
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            }))
        else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let flags = adapter.get_downlevel_capabilities().flags;
        let Ok((device, _queue)) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("caps test device"),
                required_features: wgpu::Features::empty(),
                required_limits: adapter.limits(),
                ..Default::default()
            }))
        else {
            eprintln!("skipping: no device");
            return;
        };

        for (name, inferred, reported) in [
            (
                "compute",
                supports_compute(&device),
                flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS),
            ),
            (
                "independent blend",
                supports_independent_blend(&device),
                flags.contains(wgpu::DownlevelFlags::INDEPENDENT_BLEND),
            ),
            (
                "view formats",
                supports_view_formats(&device),
                flags.contains(wgpu::DownlevelFlags::VIEW_FORMATS),
            ),
        ] {
            assert_eq!(
                inferred,
                reported,
                "{name}: inferred {inferred} from the limits, but the adapter \
                 reports {reported} — the inference in this module no longer \
                 holds on this backend ({:?})",
                adapter.get_info().backend
            );
        }
    }

    /// A WebGL2 device reports no compute and no storage buffers.
    ///
    /// This is the case the guards exist for, and it is checked against wgpu's
    /// own `downlevel_webgl2_defaults` rather than against numbers copied out of
    /// it — the point is to track what wgpu considers WebGL2, not to restate it.
    #[test]
    fn webgl2_limits_offer_neither_compute_nor_storage() {
        let webgl2 = wgpu::Limits::downlevel_webgl2_defaults();
        assert!(
            !limits_support_compute(&webgl2),
            "WebGL2 has no compute stage, but the limits say it does"
        );
        assert!(
            !limits_support_storage_buffers(&webgl2),
            "WebGL2 has no storage buffers, but the limits say it does"
        );
    }

    /// A full WebGPU device offers both.
    ///
    /// Without this the guards could be satisfied by a function that always says
    /// no, which would turn bloom and ambient occlusion off everywhere.
    #[test]
    fn webgpu_defaults_offer_both() {
        let full = wgpu::Limits::default();
        assert!(limits_support_compute(&full));
        assert!(limits_support_storage_buffers(&full));
    }

    /// Neither shader module declares a storage buffer.
    ///
    /// This is the invariant that lets the GL backend compile these modules at
    /// all, and it is stronger than "nothing skinned is drawn": a single
    /// `var<storage>` declaration stops the whole module compiling on a GLSL
    /// backend whether or not any entry point reads it, and whether or not the
    /// layout offers it. Skinning and the light arrays were both moved to
    /// fixed-size uniform blocks for exactly this reason, and a future
    /// convenience that quietly reintroduces one would take WebGL2 out without
    /// touching anything named after it.
    ///
    /// `ShaderMaterial`'s three storage bindings are deliberately not here —
    /// they are appended to a *copy* of the source by
    /// `custom_shader_module_source`, and only where the device has them.
    #[test]
    fn the_shader_modules_declare_no_storage_buffers() {
        for (name, source) in [
            (
                "SHADER_SOURCE",
                crate::renderer::shader::legacy_shader_source(),
            ),
            ("POSTFX_SHADER", crate::renderer::shader::postfx_shader()),
        ] {
            assert!(
                !source.contains("var<storage"),
                "{name} declares a storage buffer, which a GLSL backend cannot \
                 compile — see the note on this test"
            );
        }
    }

    /// The clustered light list needs what WebGL2 lacks and the native floor
    /// has exactly: four storage buffers a stage. A limit of three — a
    /// `ShaderMaterial`'s own — is not enough, and saying yes there would
    /// make every custom pipeline layout fail at creation.
    #[test]
    fn clustered_lights_need_the_fourth_storage_buffer() {
        assert!(!limits_support_clustered_lights(
            &wgpu::Limits::downlevel_webgl2_defaults()
        ));
        assert!(limits_support_clustered_lights(
            &wgpu::Limits::downlevel_defaults()
        ));
        assert!(limits_support_clustered_lights(&wgpu::Limits::default()));
        let mut three = wgpu::Limits::downlevel_defaults();
        three.max_storage_buffers_per_shader_stage = CLUSTERED_LAYOUT_STORAGE_BUFFERS - 1;
        assert!(!limits_support_clustered_lights(&three));
        let mut small = wgpu::Limits::default();
        small.max_storage_buffer_binding_size = (1 << 20) - 1;
        assert!(!limits_support_clustered_lights(&small));
        // The default configuration fits the size asked for.
        assert!(
            crate::renderer::light_clusters::LightClusterConfig::default().buffer_bytes()
                <= 1 << 20
        );
    }

    /// The module custom shaders and WebGL2 compile declares no storage
    /// buffer; the clustered one declares exactly one, the light list, and
    /// is otherwise the same text.
    #[test]
    fn only_the_clustered_module_declares_the_light_list() {
        use crate::renderer::shader;
        let (plain, clustered) = (
            shader::legacy_shader_source(),
            shader::clustered_shader_source(),
        );
        assert_eq!(plain.matches("var<storage").count(), 0);
        assert_eq!(clustered.matches("var<storage").count(), 1);
        assert!(clustered.contains("@group(0) @binding(5) var<storage, read> light_clusters"));
        assert!(!plain.contains("light_clusters"));
        for source in [plain, clustered] {
            assert_eq!(source.matches("fn cl_lights_at(").count(), 1);
            assert!(!source.contains("@@"), "a splice marker was left in");
        }
    }

    /// The non-WebGL downlevel floor still has compute.
    ///
    /// `downlevel_defaults` is the portability floor the headless renderer asks
    /// for on native, and it is *not* the WebGL2 one. Conflating the two would
    /// disable compute on every native downlevel device for no reason.
    #[test]
    fn the_native_downlevel_floor_keeps_compute() {
        let downlevel = wgpu::Limits::downlevel_defaults();
        assert!(
            limits_support_compute(&downlevel),
            "downlevel_defaults is a native floor and does have compute"
        );
        assert!(limits_support_storage_buffers(&downlevel));
    }
}
