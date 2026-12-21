//! Static validation of the main shader as it is compiled where the
//! clustered light list is bound: the same checks `shader_validation.rs` makes
//! of the frame-uniform text, on the other text spliced in at the same marker.
//!
//! A device compiles one or the other, never both, so a renderer test on one
//! machine exercises one of them. These need no GPU.

use threers::renderer::shader as s;
use wgpu::naga;

fn validate(name: &str, source: &str) -> (naga::Module, naga::valid::ModuleInfo) {
    let module = match naga::front::wgsl::parse_str(source) {
        Ok(m) => m,
        Err(e) => panic!("{name}: WGSL parse failed:\n{}", e.emit_to_string(source)),
    };
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .unwrap_or_else(|e| panic!("{name}: WGSL validation failed:\n{e:?}"));
    (module, info)
}

/// The group and binding of every storage buffer `source` declares.
fn storage_buffers(module: &naga::Module) -> Vec<(u32, u32)> {
    module
        .global_variables
        .iter()
        .filter(|(_, v)| matches!(v.space, naga::AddressSpace::Storage { .. }))
        .filter_map(|(_, v)| v.binding.as_ref().map(|b| (b.group, b.binding)))
        .collect()
}

#[test]
fn the_clustered_shaders_are_valid() {
    for (name, source) in [
        (
            "clustered_shader_source",
            s::clustered_shader_source().to_string(),
        ),
        (
            "clustered_glass_cookie_shader_source",
            s::clustered_glass_cookie_shader_source().to_string(),
        ),
    ] {
        assert!(!source.contains("@@"), "{name}: a splice marker is left");
        let (module, _) = validate(name, &source);
        // One storage buffer, read-only, at the frame group's sixth binding:
        // a second would not fit beside a ShaderMaterial's three in the four
        // a downlevel device allows a stage.
        assert_eq!(storage_buffers(&module), [(0, 5)], "{name}");
        let (_, list) = module
            .global_variables
            .iter()
            .find(|(_, v)| matches!(v.space, naga::AddressSpace::Storage { .. }))
            .expect("the light list");
        assert_eq!(
            list.space,
            naga::AddressSpace::Storage {
                access: naga::StorageAccess::LOAD
            },
            "{name}: the list is read-only"
        );
    }
}

/// The text every other device compiles declares no storage buffer at all,
/// in any of its forms: WebGL2 has none to bind.
#[test]
fn the_frame_uniform_shaders_declare_no_storage_buffer() {
    for (name, source) in [
        (
            "legacy_shader_source",
            s::legacy_shader_source().to_string(),
        ),
        (
            "glass_cookie_shader_source",
            s::glass_cookie_shader_source().to_string(),
        ),
    ] {
        let (module, _) = validate(name, &source);
        assert!(
            storage_buffers(&module).is_empty(),
            "{name}: {:?}",
            storage_buffers(&module)
        );
    }
}

/// Every material variant with the clustered light list: each map role
/// alone, all together, none, and with an environment.
#[test]
fn clustered_material_map_variants_are_valid() {
    use threers::renderer::material_maps::{prelude, MapRole, MapVariant};
    let mut variants = vec![MapVariant::default()];
    let mut all = MapVariant::default();
    for role in MapRole::ALL {
        variants.push(MapVariant::default().with(role));
        all = all.with(role);
    }
    variants.push(all);
    variants.push(MapVariant::default().with_env());
    variants.push(all.with_env());
    for v in variants {
        let source = s::clustered_shader_source_with_maps(&prelude(v));
        let (module, _) = validate(&format!("clustered {v:?}"), &source);
        assert_eq!(storage_buffers(&module), [(0, 5)], "{v:?}");
    }
}

/// The clustered text is the frame-uniform text with one passage exchanged:
/// outside the functions that read the storage buffer (the light list, and the
/// virtual shadow maps' page table at the end of it) the two are the same
/// shader, so a fix to one lighting loop cannot miss the other.
#[test]
fn the_two_texts_differ_only_in_the_light_list() {
    let (legacy, clustered) = (s::legacy_shader_source(), s::clustered_shader_source());
    let common_prefix = legacy
        .bytes()
        .zip(clustered.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let common_suffix = legacy
        .bytes()
        .rev()
        .zip(clustered.bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (a, b) = (
        &legacy[common_prefix..legacy.len() - common_suffix],
        &clustered[common_prefix..clustered.len() - common_suffix],
    );
    for name in [
        "cl_lights_at",
        "cl_point",
        "cl_spot",
        "vsm_has",
        "vsm_shadow",
    ] {
        assert!(
            a.contains(name) && b.contains(name),
            "{name} is in the exchanged passage of both"
        );
    }
    // The passage is what reads that buffer and nothing else: no entry point,
    // and none of the lighting.
    for text in [a, b] {
        assert!(!text.contains("@fragment") && !text.contains("@vertex"));
        assert!(
            text.len() < 8192,
            "the exchanged passage is {} bytes",
            text.len()
        );
    }
    assert!(!a.contains("var<storage") && b.contains("var<storage"));
}
