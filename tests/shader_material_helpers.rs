//! What a custom shader gets beyond its own source: the `threers_*` helpers in
//! the preamble, a fullscreen background stage, and named uniforms.
//!
//! Each is checked against something worked out apart from the renderer: the
//! camera's rays from its field of view and basis, a blackbody's colour from
//! Planck's law over the CIE observer, uniform values read back off the
//! screen.

use threers::{
    BasicMaterial, BoxGeometry, Color, HeadlessRenderer, Material, Mesh, Object3D,
    OrthographicCamera, PerspectiveCamera, Scene, ShaderMaterial, UniformKind, UniformLayout,
    Vector3,
};

const W: u32 = 64;
const H: u32 = 32;

fn renderer() -> Option<HeadlessRenderer> {
    let r = HeadlessRenderer::builder()
        .size(W, H)
        .color_format(threers::wgpu::TextureFormat::Rgba8Unorm)
        .build();
    match r {
        Ok(mut r) => {
            r.set_msaa(1);
            Some(r)
        }
        Err(_) => {
            eprintln!("skipping: no GPU adapter");
            None
        }
    }
}

fn background_scene(fragment: &str) -> Scene {
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0x000000);
    scene.add_mesh(
        ShaderMaterial::fullscreen_geometry(),
        Material::Shader(ShaderMaterial::background(fragment)),
    );
    scene
}

fn px(rgba: &[u8], x: u32, y: u32) -> [f32; 3] {
    let i = ((y * W + x) * 4) as usize;
    [
        rgba[i] as f32 / 255.0,
        rgba[i + 1] as f32 / 255.0,
        rgba[i + 2] as f32 / 255.0,
    ]
}

const RAY_FRAGMENT: &str = "@fragment\n\
    fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
    return vec4<f32>(threers_view_ray(in.world_pos) * 0.5 + 0.5, 1.0);\n\
    }\n";

#[test]
fn every_helper_compiles_on_both_layouts() {
    if !ShaderMaterial::VALIDATION_AVAILABLE {
        eprintln!("skipping: no WGSL compiler in this build (precompiled-shaders)");
        return;
    }
    let m = ShaderMaterial::background(
        "@fragment\n\
         fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
         let d = threers_view_ray(in.world_pos);\n\
         let n = threers_fbm3(d * 4.0, 5) + threers_noise3(d) + threers_hash13(d);\n\
         let c = threers_blackbody(3000.0 + 4000.0 * n) * threers_hash33(d);\n\
         return vec4<f32>(c, 1.0);\n\
         }\n",
    );
    assert!(m.validate(true).is_ok(), "{:?}", m.validate(true));
    assert!(m.validate(false).is_ok(), "{:?}", m.validate(false));
}

/// A shader that already defines a function called `hash` or `noise` keeps
/// compiling: every helper is `threers_`-prefixed.
#[test]
fn helpers_leave_a_shaders_own_names_alone() {
    if !ShaderMaterial::VALIDATION_AVAILABLE {
        return;
    }
    let m = ShaderMaterial::new(
        "fn hash(p: vec3<f32>) -> f32 { return fract(sin(dot(p, vec3<f32>(1.0, 57.0, 113.0))) * 43758.5); }\n\
         fn noise(p: vec3<f32>) -> f32 { return hash(floor(p)); }\n\
         fn fbm(p: vec3<f32>) -> f32 { return noise(p); }\n\
         fn blackbody(t: f32) -> vec3<f32> { return vec3<f32>(t); }\n\
         @fragment\n\
         fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
         return vec4<f32>(blackbody(fbm(in.world_pos)), 1.0);\n\
         }\n",
    );
    assert!(m.validate(true).is_ok(), "{:?}", m.validate(true));
}

/// The camera's ray through each pixel, from its field of view, aspect and
/// look-at basis alone.
fn expected_ray(pos: Vector3, target: Vector3, fov_deg: f32, x: u32, y: u32) -> Vector3 {
    let forward = (target - pos).normalize();
    let right = forward.cross(Vector3::new(0.0, 1.0, 0.0)).normalize();
    let up = right.cross(forward);
    let half = (fov_deg.to_radians() * 0.5).tan();
    let aspect = W as f32 / H as f32;
    let ndc_x = (x as f32 + 0.5) / W as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / H as f32 * 2.0;
    (forward + right * (ndc_x * half * aspect) + up * (ndc_y * half)).normalize()
}

fn assert_rays(rgba: &[u8], expect: impl Fn(u32, u32) -> Vector3) {
    let mut worst = 0.0f32;
    for y in (0..H).step_by(3) {
        for x in (0..W).step_by(3) {
            let got = px(rgba, x, y);
            let e = expect(x, y);
            for (g, e) in got.iter().zip([e.x, e.y, e.z]) {
                worst = worst.max((g - (e * 0.5 + 0.5)).abs());
            }
        }
    }
    assert!(worst < 3.0 / 255.0, "worst channel error {worst}");
}

#[test]
fn a_background_sees_the_cameras_ray_through_every_pixel() {
    let Some(mut r) = renderer() else { return };
    let mut scene = background_scene(RAY_FRAGMENT);
    let pos = Vector3::new(1.0, 2.0, 3.0);
    let mut cam = PerspectiveCamera::new(60.0, W as f32 / H as f32, 0.1, 1000.0);
    cam.position = pos;
    cam.look_at(Vector3::ZERO);
    scene.update_world();
    let rgba = r.render_to_rgba(&mut scene, &cam);
    assert_rays(&rgba, |x, y| expected_ray(pos, Vector3::ZERO, 60.0, x, y));

    // With reversed depth the far plane is at 0, and the background still draws.
    r.renderer().set_reversed_z(true);
    let rgba = r.render_to_rgba(&mut scene, &cam);
    assert_rays(&rgba, |x, y| expected_ray(pos, Vector3::ZERO, 60.0, x, y));
}

#[test]
fn under_an_orthographic_camera_every_ray_is_the_forward_axis() {
    let Some(mut r) = renderer() else { return };
    let mut scene = background_scene(RAY_FRAGMENT);
    let mut cam = OrthographicCamera::new(-4.0, 4.0, 2.0, -2.0, 0.1, 100.0);
    cam.position = Vector3::new(-3.0, 1.0, 2.0);
    cam.look_at(Vector3::ZERO);
    scene.update_world();
    let rgba = r.render_to_rgba(&mut scene, &cam);
    let forward = (Vector3::ZERO - Vector3::new(-3.0, 1.0, 2.0)).normalize();
    assert_rays(&rgba, |_, _| forward);
}

/// The background is behind everything: a near box and one four hundred units
/// out (most of the way to the far plane) both cover it, whichever is added
/// first.
#[test]
fn every_opaque_object_stands_in_front_of_the_background() {
    let Some(mut r) = renderer() else { return };
    let red = || Material::Basic(BasicMaterial::new(Color::new(1.0, 0.0, 0.0)));
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0x000000);
    let mut near = Object3D::mesh(Mesh::new(BoxGeometry::new(1.0, 1.0, 1.0), red()));
    near.position = Vector3::new(-1.5, 0.0, 0.0);
    scene.add(near);
    scene.add_mesh(
        ShaderMaterial::fullscreen_geometry(),
        Material::Shader(ShaderMaterial::background(
            "@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> { return vec4<f32>(0.0, 0.0, 1.0, 1.0); }\n",
        )),
    );
    let mut far = Object3D::mesh(Mesh::new(BoxGeometry::new(150.0, 150.0, 1.0), red()));
    far.position = Vector3::new(150.0, 0.0, -400.0);
    scene.add(far);

    let mut cam = PerspectiveCamera::new(60.0, W as f32 / H as f32, 0.1, 1000.0);
    cam.position = Vector3::new(0.0, 0.0, 5.0);
    cam.look_at(Vector3::new(0.0, 0.0, 0.0));
    scene.update_world();
    let rgba = r.render_to_rgba(&mut scene, &cam);
    let near_px = px(&rgba, 22, H / 2);
    // The far box spans x 75..225 at 405 units, where the half-width in view
    // is 467: pixels 37 to 47.
    let far_px = px(&rgba, 42, H / 2);
    let sky_px = px(&rgba, 32, 2);
    assert!(
        near_px[0] > 0.9 && near_px[2] < 0.1,
        "near box: {near_px:?}"
    );
    assert!(far_px[0] > 0.9 && far_px[2] < 0.1, "far box: {far_px:?}");
    assert!(sky_px[2] > 0.9 && sky_px[0] < 0.1, "background: {sky_px:?}");
}

/// Wyman, Sloan and Shirley's multi-lobe fit to the CIE 1931 2° observer
/// (JCGT 2013), a different route from the Planckian-locus fit the shader
/// uses.
fn cie_xyz(lambda_nm: f64) -> [f64; 3] {
    let g = |x: f64, mu: f64, s1: f64, s2: f64| {
        let s = if x < mu { s1 } else { s2 };
        (-0.5 * ((x - mu) / s).powi(2)).exp()
    };
    let l = lambda_nm;
    [
        1.056 * g(l, 599.8, 37.9, 31.0) + 0.362 * g(l, 442.0, 16.0, 26.7)
            - 0.065 * g(l, 501.1, 20.4, 26.2),
        0.821 * g(l, 568.8, 46.9, 40.5) + 0.286 * g(l, 530.9, 16.3, 31.1),
        1.217 * g(l, 437.0, 11.8, 36.0) + 0.681 * g(l, 459.0, 26.0, 13.8),
    ]
}

/// A blackbody's colour by integrating Planck's law against the observer,
/// in linear sRGB with its brightest channel at 1.
fn planck_rgb(kelvin: f64) -> [f64; 3] {
    let (h, c, k) = (6.626_070_15e-34, 2.997_924_58e8, 1.380_649e-23);
    let mut xyz = [0.0; 3];
    for nm in (360..=830).step_by(1) {
        let l = nm as f64 * 1e-9;
        let b = 2.0 * h * c * c / l.powi(5) / ((h * c / (l * k * kelvin)).exp() - 1.0);
        let cmf = cie_xyz(nm as f64);
        for i in 0..3 {
            xyz[i] += b * cmf[i];
        }
    }
    let [x, y, z] = xyz;
    let rgb = [
        (3.2404542 * x - 1.5371385 * y - 0.4985314 * z).max(0.0),
        (-0.9692660 * x + 1.8760108 * y + 0.0415560 * z).max(0.0),
        (0.0556434 * x - 0.2040259 * y + 1.0572252 * z).max(0.0),
    ];
    let m = rgb[0].max(rgb[1]).max(rgb[2]);
    rgb.map(|v| v / m)
}

#[test]
fn blackbody_matches_plancks_law_over_the_cie_observer() {
    let Some(mut r) = renderer() else { return };
    // Temperature across the screen, 1700 K at the left edge to 24000 K at
    // the right; the raw colour out, no tone mapping or encoding.
    let mut scene = background_scene(
        "@fragment\n\
         fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
         return vec4<f32>(threers_blackbody(mix(1700.0, 24000.0, in.uv.x)), 1.0);\n\
         }\n",
    );
    let cam = PerspectiveCamera::new(60.0, W as f32 / H as f32, 0.1, 100.0);
    scene.update_world();
    let rgba = r.render_to_rgba(&mut scene, &cam);
    let mut worst = (0.0f64, 0.0f64);
    for x in 0..W {
        let t = 1700.0 + (24000.0 - 1700.0) * (x as f64 + 0.5) / W as f64;
        let want = planck_rgb(t);
        let got = px(&rgba, x, H / 2);
        for i in 0..3 {
            let e = (got[i] as f64 - want[i]).abs();
            if e > worst.0 {
                worst = (e, t);
            }
        }
    }
    assert!(
        worst.0 < 0.04,
        "worst channel error {:.3} at {:.0} K",
        worst.0,
        worst.1
    );
}

#[test]
fn noise_stays_in_range_and_varies() {
    let Some(mut r) = renderer() else { return };
    let mut scene = background_scene(
        "@fragment\n\
         fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
         let p = vec3<f32>(in.uv * 9.0, 0.37);\n\
         return vec4<f32>(threers_noise3(p), threers_fbm3(p, 6), threers_hash13(floor(p * 3.0)), 1.0);\n\
         }\n",
    );
    let cam = PerspectiveCamera::new(60.0, W as f32 / H as f32, 0.1, 100.0);
    scene.update_world();
    let rgba = r.render_to_rgba(&mut scene, &cam);
    for c in 0..3 {
        let vals: Vec<f32> = (0..H)
            .flat_map(|y| (0..W).map(move |x| (x, y)))
            .map(|(x, y)| px(&rgba, x, y)[c])
            .collect();
        let (lo, hi) = vals
            .iter()
            .fold((1.0f32, 0.0f32), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        // 8-bit storage clamps, so "in range" shows as not pinned to the ends
        // across the whole image, and "varies" as a real spread.
        assert!(hi - lo > 0.3, "channel {c} barely varies: {lo}..{hi}");
        let pinned = vals.iter().filter(|v| **v <= 0.0 || **v >= 1.0).count();
        assert!(
            pinned * 50 < vals.len(),
            "channel {c}: {pinned} pixels at the clamp"
        );
    }
}

/// Named uniforms reach the screen as named: a `vec3`, a `vec2` that has to
/// wait for an even float, a scalar in a `vec3`'s spare float, and a `mat3`
/// with padded columns, each read back through the generated `uniforms()`.
#[test]
fn named_uniforms_read_back_as_written() {
    let Some(mut r) = renderer() else { return };
    let layout = UniformLayout::new([
        ("tint", UniformKind::Vec3),
        ("gain", UniformKind::Float),
        ("offset", UniformKind::Vec2),
        ("swizzle", UniformKind::Mat3),
    ])
    .unwrap();
    let material = ShaderMaterial::background(
        "@fragment\n\
         fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
         let u = uniforms();\n\
         if (in.uv.x < 0.5) { return vec4<f32>(u.tint * u.gain, 1.0); }\n\
         return vec4<f32>(u.swizzle * vec3<f32>(u.offset, 0.5), 1.0);\n\
         }\n",
    )
    .with_uniforms(layout);
    if ShaderMaterial::VALIDATION_AVAILABLE {
        assert!(
            material.validate(true).is_ok(),
            "{:?}",
            material.validate(true)
        );
    }
    assert!(material.set_named_uniform("tint", &[0.4, 0.8, 1.0]));
    assert!(material.set_named_uniform("gain", &[0.5]));
    assert!(material.set_named_uniform("offset", &[0.25, 0.75]));
    // Columns (0,0,1), (1,0,0), (0,1,0): out = (offset.y, 0.5, offset.x).
    assert!(material.set_named_uniform("swizzle", &[0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]));
    assert!(!material.set_named_uniform("missing", &[1.0]));

    let mut scene = Scene::new();
    scene.add_mesh(
        ShaderMaterial::fullscreen_geometry(),
        Material::Shader(material),
    );
    let cam = PerspectiveCamera::new(60.0, W as f32 / H as f32, 0.1, 100.0);
    scene.update_world();
    let rgba = r.render_to_rgba(&mut scene, &cam);
    let near = |got: [f32; 3], want: [f32; 3]| {
        got.iter()
            .zip(want)
            .all(|(g, w)| (g - w).abs() < 2.0 / 255.0)
    };
    let left = px(&rgba, 8, H / 2);
    let right = px(&rgba, W - 8, H / 2);
    assert!(near(left, [0.2, 0.4, 0.5]), "tint * gain: {left:?}");
    assert!(
        near(right, [0.75, 0.5, 0.25]),
        "swizzle * offset: {right:?}"
    );
}

const VOLUME_PAST_THE_EDGE: &str = "@fragment\n\
    fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
    let v = textureSampleLevel(u_vol0, u_vol_samp, vec3<f32>(1.375, 0.5, 0.5), 0.0).r;\n\
    return vec4<f32>(v, 0.0, 0.0, 1.0);\n\
    }\n";

/// The volume sampler repeats when asked to (`volume_repeat`), as a tiling
/// noise volume needs, and clamps otherwise. Four texels, 0, 85, 170, 255,
/// read at u = 1.375: texel 1 again when repeating, the last texel when
/// clamped.
#[test]
fn a_repeating_volume_wraps_and_a_clamped_one_does_not() {
    use std::sync::Arc;
    use threers::volume::{Data3DTexture, VolumeFormat};
    let Some(mut r) = renderer() else { return };
    for (repeat, want) in [(true, 85u8), (false, 255u8)] {
        let mut m = ShaderMaterial::background(VOLUME_PAST_THE_EDGE);
        m.volume_repeat = repeat;
        m.volume_maps = vec![Arc::new(Data3DTexture::new(
            4,
            1,
            1,
            VolumeFormat::R8Unorm,
            vec![0, 85, 170, 255],
        ))];
        let mut scene = Scene::new();
        scene.add_mesh(ShaderMaterial::fullscreen_geometry(), Material::Shader(m));
        let cam = PerspectiveCamera::new(60.0, W as f32 / H as f32, 0.1, 100.0);
        scene.update_world();
        let rgba = r.render_to_rgba(&mut scene, &cam);
        let got = rgba[((H / 2 * W + W / 2) * 4) as usize];
        assert!(
            got.abs_diff(want) <= 2,
            "repeat {repeat}: {got}, want {want}"
        );
    }
}

/// A browser compiler reports lines of the assembled module; `source_line`
/// turns them back into the caller's: each stage's own numbering, and the
/// generated uniforms and the preamble apart from both.
#[test]
fn module_lines_map_back_to_the_callers_source() {
    let fragment = "@fragment\n\
        fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
        let marker_frag = uniforms().tint;\n\
        return vec4<f32>(marker_frag, 1.0);\n\
        }\n";
    let vertex = "@vertex\n\
        fn vs_custom(in: VsIn, @builtin(vertex_index) vi: u32) -> VsOut {\n\
        let marker_vert = 1u;\n\
        return threers_fullscreen_vertex(vi);\n\
        }\n";
    let layout = UniformLayout::new([("tint", UniformKind::Vec3)]).unwrap();
    let m = ShaderMaterial::new(fragment)
        .with_vertex(vertex)
        .with_uniforms(layout);
    let module = m.module_source(true);
    let line_of = |needle: &str| {
        module[..module.rfind(needle).unwrap()]
            .matches('\n')
            .count()
            + 1
    };
    assert_eq!(
        m.source_line(true, line_of("marker_frag = ")),
        "fragment line 3"
    );
    assert_eq!(m.source_line(true, line_of("marker_vert")), "vertex line 3");
    assert_eq!(
        m.source_line(true, line_of("fn uniforms()")),
        "generated uniforms line 6"
    );
    assert_eq!(m.source_line(true, 1), "preamble line 1");
}

/// A module carries the helpers its shader calls and what they call, and no
/// others: every helper in every module made each one slower to compile.
#[test]
fn a_module_carries_only_the_helpers_its_shader_calls() {
    let none = ShaderMaterial::new(
        "@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> { return vec4<f32>(1.0); }\n",
    );
    let plain = none.module_source(true);
    for helper in [
        "fn threers_hash13",
        "fn threers_hash33",
        "fn threers_noise3",
        "fn threers_fbm3",
        "fn threers_blackbody",
        "fn threers_view_ray",
        "fn threers_fullscreen_vertex",
    ] {
        assert!(
            !plain.contains(helper),
            "a shader that calls no helper gets none: {helper}"
        );
    }
    let fbm = ShaderMaterial::new(
        "@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
         return vec4<f32>(threers_fbm3(in.world_pos, 4));\n}\n",
    );
    let module = fbm.module_source(true);
    for wanted in ["fn threers_fbm3", "fn threers_noise3", "fn threers_hash13"] {
        assert!(module.contains(wanted), "{wanted} should be there");
    }
    for unwanted in [
        "fn threers_blackbody",
        "fn threers_hash33",
        "fn threers_fullscreen_vertex",
    ] {
        assert!(!module.contains(unwanted), "{unwanted} should not be");
    }
    if ShaderMaterial::VALIDATION_AVAILABLE {
        assert!(fbm.validate(true).is_ok(), "{:?}", fbm.validate(true));
        assert!(fbm.validate(false).is_ok(), "{:?}", fbm.validate(false));
    }
    // The background stage's helper comes with the stage.
    let bg = ShaderMaterial::background(
        "@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> { return vec4<f32>(1.0); }\n",
    );
    let module = bg.module_source(true);
    assert!(module.contains("fn threers_fullscreen_vertex"));
    assert!(
        module.contains("fn threers_view_ray"),
        "which the stage calls"
    );
}
