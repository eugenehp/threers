//! `ShaderMaterial` compute passes: run before the draw each frame, with the
//! camera, the object and the material's storage, read-write; what they
//! write is what the draw reads.

use threers::materials::{ComputePass, ShaderCompute};
use threers::prelude::*;

const N: u32 = 32;

/// A compute pass writes a colour into storage slot 0, from the camera's
/// position and the object's translation; the plane's fragment draws it.
#[test]
fn a_compute_pass_writes_what_the_draw_reads() {
    let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    if !threers::renderer::caps::supports_storage_buffers(hr.device()) {
        eprintln!("skipping: no storage buffers");
        return;
    }
    let mut m = ShaderMaterial::new(
        "@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n    \
         return vec4<f32>(s0(0u), s0(1u), s0(2u), 1.0);\n}\n",
    );
    m.storage0 = vec![0.0; 4];
    m.data = vec![[0.25, 0.0, 0.0, 0.0]];
    m.tone_mapped = false;
    m.compute = Some(std::sync::Arc::new(ShaderCompute {
        source: "@group(1) @binding(2) var<storage, read_write> c_s0: array<f32>;\n\
                 @compute @workgroup_size(1)\nfn paint() {\n    \
                 c_s0[0] = u_data.data[0].x;\n    \
                 c_s0[1] = frame.camera_position.x / 10.0;\n    \
                 c_s0[2] = mesh.model[3].x / 4.0;\n}\n"
            .into(),
        passes: vec![ComputePass {
            entry: "paint".into(),
            workgroups: [1, 1, 1],
        }],
        ..Default::default()
    }));
    let mut plane = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(40.0, 40.0),
        Material::Shader(m),
    ));
    plane.position = Vector3::new(2.0, 0.0, 0.0);
    let mut scene = Scene::new();
    scene.add(plane);
    let mut cam = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
    cam.position = Vector3::new(5.0, 0.0, 5.0);
    cam.look_at(Vector3::new(5.0, 0.0, 0.0));
    let img = hr.render_to_rgba(&mut scene, &cam);
    let p = &img[((N / 2 * N + N / 2) * 4) as usize..][..4];
    // 0.25, 0.5, 0.5, sRGB-encoded for the 8-bit target.
    let enc = |v: f32| {
        (255.0
            * if v <= 0.0031308 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            })
        .round() as i32
    };
    for (ch, want) in [(0, enc(0.25)), (1, enc(0.5)), (2, enc(0.5))] {
        assert!(
            (p[ch] as i32 - want).abs() <= 2,
            "channel {ch}: {p:?}, expected {want}"
        );
    }
}

/// `on_change` passes run again only when what they read changes: a second
/// still frame leaves storage as the first left it, a moved camera or a new
/// uniform runs them again.
#[test]
fn on_change_passes_run_only_when_their_inputs_change() {
    let Ok(mut hr) = HeadlessRenderer::builder().size(N, N).build() else {
        return;
    };
    if !threers::renderer::caps::supports_storage_buffers(hr.device()) {
        return;
    }
    // Each run adds 0.25 to red: how many times it ran, as a colour.
    let mut m = ShaderMaterial::new(
        "@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n    \
         return vec4<f32>(s0(0u), 0.0, 0.0, 1.0);\n}\n",
    );
    m.storage0 = vec![0.0; 4];
    m.tone_mapped = false;
    m.compute = Some(std::sync::Arc::new(ShaderCompute {
        source: "@group(1) @binding(2) var<storage, read_write> c_s0: array<f32>;\n\
                 @compute @workgroup_size(1)\nfn count() {\n    c_s0[0] = c_s0[0] + 0.25;\n}\n"
            .into(),
        passes: vec![ComputePass {
            entry: "count".into(),
            workgroups: [1, 1, 1],
        }],
        on_change: true,
    }));
    let material = m.clone();
    let mut scene = Scene::new();
    scene.add(Object3D::mesh(Mesh::new(
        PlaneGeometry::new(40.0, 40.0),
        Material::Shader(m),
    )));
    let mut cam = PerspectiveCamera::new(50.0, 1.0, 0.1, 100.0);
    cam.position = Vector3::new(0.0, 0.0, 5.0);
    let red = |hr: &mut HeadlessRenderer, scene: &mut Scene, cam: &PerspectiveCamera| {
        hr.render_to_rgba(scene, cam)[((N / 2 * N + N / 2) * 4) as usize]
    };
    let once = red(&mut hr, &mut scene, &cam);
    assert_eq!(red(&mut hr, &mut scene, &cam), once, "still: not run again");
    cam.position = Vector3::new(0.1, 0.0, 5.0);
    let moved = red(&mut hr, &mut scene, &cam);
    assert!(moved > once, "moved: run again ({once} → {moved})");
    material.set_uniform(3, [1.0, 0.0, 0.0, 0.0]);
    let edited = red(&mut hr, &mut scene, &cam);
    assert!(
        edited > moved,
        "a new uniform: run again ({moved} → {edited})"
    );
    assert_eq!(red(&mut hr, &mut scene, &cam), edited);
}
