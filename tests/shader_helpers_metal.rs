//! The `threers_*` helpers and the fullscreen background on the native Metal
//! backend draw what they draw on wgpu. Metal has a preamble of its own and
//! translates a shader's WGSL itself, so the helpers a shader calls have to be
//! carried over with it.

#![cfg(metal_backend)]

use threers::RenderBackend;
use threers::{
    Color, HeadlessRenderer, Material, PerspectiveCamera, Scene, ShaderMaterial, Vector3,
};

const SIZE: u32 = 32;

fn render(metal: bool, fragment: &str) -> Vec<u8> {
    let mut hr = HeadlessRenderer::builder()
        .backend(if metal {
            RenderBackend::Metal
        } else {
            RenderBackend::Wgpu
        })
        .size(SIZE, SIZE)
        .color_format(wgpu::TextureFormat::Rgba8Unorm)
        .build()
        .expect("headless renderer");
    hr.set_msaa(1);
    assert_eq!(hr.is_native_metal(), metal);
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0x000000);
    scene.add_mesh(
        ShaderMaterial::fullscreen_geometry(),
        Material::Shader(ShaderMaterial::background(fragment)),
    );
    let mut cam = PerspectiveCamera::new(60.0, 1.0, 0.1, 100.0);
    cam.position = Vector3::new(1.0, 2.0, 3.0);
    cam.look_at(Vector3::ZERO);
    scene.update_world();
    hr.render_to_rgba(&mut scene, &cam)
}

#[test]
fn helpers_and_background_on_metal_draw_what_they_draw_on_wgpu() {
    if threers::metal::MetalDevice::new().is_err() {
        eprintln!("skipping: no Metal device");
        return;
    }
    let fragment = "@fragment\n\
        fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
        let d = threers_view_ray(in.world_pos);\n\
        if (in.uv.y < 0.5) { return vec4<f32>(d * 0.5 + 0.5, 1.0); }\n\
        let n = threers_fbm3(d * 3.0, 4);\n\
        return vec4<f32>(threers_blackbody(2000.0 + 8000.0 * in.uv.x) * n, 1.0);\n\
        }\n";
    let wgpu = render(false, fragment);
    let metal = render(true, fragment);
    let worst = wgpu
        .iter()
        .zip(&metal)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(worst <= 3, "Metal differs from wgpu by up to {worst}/255");
    assert!(
        metal.chunks(4).any(|p| p[0] > 0 || p[1] > 0),
        "Metal drew nothing"
    );
}

/// A repeating volume sampler on Metal (its third axis set too) reads what
/// wgpu's does: four texels sampled at u = 1.375 give texel 1 repeating and
/// the last texel clamped.
#[test]
fn a_repeating_volume_wraps_on_metal_as_on_wgpu() {
    use std::sync::Arc;
    use threers::volume::{Data3DTexture, VolumeFormat};
    if threers::metal::MetalDevice::new().is_err() {
        eprintln!("skipping: no Metal device");
        return;
    }
    let fragment = "@fragment\n\
        fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
        let v = textureSampleLevel(u_vol0, u_vol_samp, vec3<f32>(0.5, 0.5, 1.375), 0.0).r;\n\
        return vec4<f32>(v, 0.0, 0.0, 1.0);\n\
        }\n";
    for (repeat, want) in [(true, 85u8), (false, 255u8)] {
        let mut hr = HeadlessRenderer::builder()
            .backend(RenderBackend::Metal)
            .size(SIZE, SIZE)
            .color_format(wgpu::TextureFormat::Rgba8Unorm)
            .build()
            .expect("headless renderer");
        hr.set_msaa(1);
        let mut m = ShaderMaterial::background(fragment);
        m.volume_repeat = repeat;
        // Along depth, the axis only a 3D sampler's R address mode governs.
        m.volume_maps = vec![Arc::new(Data3DTexture::new(
            1,
            1,
            4,
            VolumeFormat::R8Unorm,
            vec![0, 85, 170, 255],
        ))];
        let mut scene = Scene::new();
        scene.add_mesh(ShaderMaterial::fullscreen_geometry(), Material::Shader(m));
        let cam = PerspectiveCamera::new(60.0, 1.0, 0.1, 100.0);
        scene.update_world();
        let rgba = hr.render_to_rgba(&mut scene, &cam);
        let got = rgba[((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize];
        assert!(
            got.abs_diff(want) <= 2,
            "repeat {repeat}: {got}, want {want}"
        );
    }
}
