//! A product shot that uses the look-dev techniques together, rendered in
//! the raster renderer and the path tracer from one scene:
//!
//! - **a cookie** (`SpotLight::map`): the key light throws palm-frond shadow
//!   across the set;
//! - **a layered material** (`materials::bake_layers`): the can's label —
//!   paint band, stripe and dots — masked over brushed aluminium;
//! - **displacement finer than the mesh** (`geometries::bake_displacement`): a
//!   brass medallion embossed from a height map on a two-triangle plane;
//! - **scattering** (`geometries::scatter_instanced_mesh`): moss over a rock;
//! - **subsurface scattering** (`PhysicalMaterial::with_subsurface`): a plum,
//!   whose flesh the light gets into;
//! - **instanced emitters**: a row of LED bars, one geometry, a tint a copy;
//! - **haze** (`Scene::medium`) the key light scatters in, so the gobo throws
//!   shafts through the air (`HAZE=0` turns it off);
//! - **light-path AOVs, light groups and ID mattes**, written as one
//!   multi-layer EXR for a compositor.
//!
//! ```text
//! cargo run --release --example lookdev_showcase --features raytrace,parallel
//! SPP=64 cargo run --release --example lookdev_showcase --features raytrace,parallel   # quick
//! GPU=1 cargo run --release --example lookdev_showcase --features raytrace             # compute shader
//! ```
//!
//! Writes, into `out/`: `lookdev_showcase_raster.png`, `lookdev_showcase.png`
//! (path traced, denoised), `lookdev_showcase_passes.png` (the light groups,
//! denoised, and the mattes) and `lookdev_showcase.exr` (beauty, the seven light-path
//! passes, `LG_gobo` / `LG_softbox` / `LG_leds`, and `Matte_can` /
//! `Matte_plum` / `Matte_rock`).

use std::sync::Arc;
use threers::geometries::{
    bake_displacement, scatter_instanced_mesh, ConeGeometry, ScatterOptions, SphereGeometry,
    TessellateOptions,
};
use threers::lights::{Light, SpotLight};
use threers::materials::{bake_layers, MaskChannel, MaterialLayer};
use threers::math::{Matrix4, Quaternion};
use threers::raytrace::{
    BackgroundMode, LightAov, Medium, RaytraceRenderer, RaytraceScene, RaytraceSettings,
};
use threers::textures::{Texture, TextureFormat};
use threers::{
    encode_png, AmbientLight, BasicMaterial, BoxGeometry, BufferGeometry, CircleGeometry, Color,
    CylinderGeometry, InstancedMesh, Material, Mesh, Object3D, PerspectiveCamera, PhysicalMaterial,
    PlaneGeometry, Scene, StandardMaterial, Vector3,
};

const W: u32 = 640;
const H: u32 = 400;

/// A grey texture drawn by `f(u, v)` (v = 1 at the top), `size` square.
fn texture(size: u32, srgb: bool, f: impl Fn(f32, f32) -> f32) -> Arc<Texture> {
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (u, v) = (
                (x as f32 + 0.5) / size as f32,
                1.0 - (y as f32 + 0.5) / size as f32,
            );
            let a = (f(u, v).clamp(0.0, 1.0) * 255.0) as u8;
            data.extend([a, a, a, 255]);
        }
    }
    let format = if srgb {
        TextureFormat::Rgba8UnormSrgb
    } else {
        TextureFormat::Rgba8Unorm
    };
    Arc::new(Texture::new(size, size, format, data))
}

/// Fronds fanning up from below the frame: each a bent spine with leaflets
/// off both sides, black where they block the light, soft at the edges.
fn palm_cookie() -> Arc<Texture> {
    // Segments (spine and leaflets) as capsules: ((x0, y0), (x1, y1), radius).
    let mut strokes = Vec::new();
    for (angle, length) in [
        (-1.1f32, 0.9f32),
        (-0.5, 1.0),
        (0.1, 1.05),
        (0.7, 0.95),
        (1.2, 0.8),
    ] {
        let point = |t: f32| {
            let bend = angle + t * t * 0.5 * angle.signum();
            (
                0.5 + 0.5 * t * length * bend.sin(),
                0.5 * t * length * bend.cos(),
                bend,
            )
        };
        for i in 0..40 {
            let (t0, t1) = (i as f32 / 40.0, (i + 1) as f32 / 40.0);
            let (x0, y0, bend) = point(t0);
            let (x1, y1, _) = point(t1);
            strokes.push(((x0, y0), (x1, y1), 0.006));
            if i % 2 == 0 && i > 4 {
                let leaf = 0.15 * (1.0 - t0).powf(0.6);
                for side in [-1.0f32, 1.0] {
                    let a = bend + side * 1.05;
                    strokes.push(((x0, y0), (x0 + leaf * a.sin(), y0 + leaf * a.cos()), 0.008));
                }
            }
        }
    }
    texture(256, true, |u, v| {
        let mut shade = 1.0f32;
        for &((x0, y0), (x1, y1), r) in &strokes {
            let (dx, dy) = (x1 - x0, y1 - y0);
            let t = (((u - x0) * dx + (v - y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            let d = ((u - x0 - t * dx).powi(2) + (v - y0 - t * dy).powi(2)).sqrt();
            shade = shade.min(((d - r) / 0.006).clamp(0.0, 1.0));
        }
        shade
    })
}

/// The can: brushed aluminium, a deep teal band, a coral stripe and a ring
/// of white dots, each a mask over the one below. The label is on the side
/// alone: the lids are their own meshes, plain metal, since a closed
/// cylinder's caps share the side's UV square and would carry the label.
fn can(scene: &mut Scene) {
    let mut m = StandardMaterial::new(Color::from_hex(0xd4d6da))
        .with_metalness(1.0)
        .with_roughness(0.3);
    let soft = |d: f32| (d * 300.0).clamp(0.0, 1.0);
    bake_layers(
        &mut m,
        &[
            MaterialLayer::new(
                texture(512, false, |_, v| soft(v - 0.16) * soft(0.84 - v)),
                MaskChannel::Red,
            )
            .with_color(Color::from_hex(0x0f4c5c))
            .with_roughness(0.5)
            .with_metalness(0.2),
            MaterialLayer::new(
                texture(512, false, |u, v| {
                    soft(0.04 - (v - 0.32 - 0.05 * (u * std::f32::consts::TAU * 3.0).sin()).abs())
                }),
                MaskChannel::Red,
            )
            .with_color(Color::from_hex(0xff7b54))
            .with_roughness(0.45),
            MaterialLayer::new(
                texture(512, false, |u, v| {
                    let (cu, cv) = (((u * 18.0).fract() - 0.5) / 3.3, v - 0.62);
                    soft(0.035 - (cu * cu + cv * cv).sqrt())
                }),
                MaskChannel::Red,
            )
            .with_color(Color::from_hex(0xf4f1ea))
            .with_roughness(0.25),
        ],
        None,
    );
    let mut o = Object3D::mesh(Mesh::new(
        CylinderGeometry::new(0.45, 0.45, 1.4, 96, 1, true, 0.0, std::f32::consts::TAU),
        m.into(),
    ));
    o.position = Vector3::new(0.1, 0.7, 0.0);
    o.rotate_y(-0.6);
    o.name = "can".into();
    o.cast_shadow = true;
    let id = scene.add(o);
    // The lids, under the can so its matte covers them.
    for (y, turn) in [(0.7f32, -1.0f32), (-0.7, 1.0)] {
        let mut lid = Object3D::mesh(Mesh::new(
            CircleGeometry::new(0.45, 96, 0.0, std::f32::consts::TAU),
            StandardMaterial::new(Color::from_hex(0xc9ccd1))
                .with_metalness(1.0)
                .with_roughness(0.22)
                .into(),
        ));
        lid.rotate_x(turn * std::f32::consts::FRAC_PI_2);
        lid.position = Vector3::new(0.0, y, 0.0);
        lid.cast_shadow = true;
        let lid = scene.arena.insert(lid);
        scene.arena.add_child(id, lid);
    }
}

/// The medallion: a rim, two rings and a star, raised from a flat plate by
/// tessellating it until the height map's detail is in the mesh.
fn medallion() -> Object3D {
    let height = texture(512, false, |u, v| {
        let (x, y) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
        let r = (x * x + y * y).sqrt();
        let band = |r0: f32, w: f32| (1.0 - (r - r0).abs() / w).clamp(0.0, 1.0);
        let star_r = 0.2 + 0.25 * (0.5 + 0.5 * (y.atan2(x) * 5.0).cos()).powi(3);
        (band(0.86, 0.07)
            + 0.6 * (band(0.7, 0.02) + band(0.62, 0.02))
            + 0.8 * ((star_r - r) / 0.02).clamp(0.0, 1.0))
        .min(1.0)
    });
    let mut m = StandardMaterial::new(Color::from_hex(0xc8a050))
        .with_metalness(1.0)
        .with_roughness(0.35);
    m.displacement_map = Some(height);
    m.displacement_scale = 0.035;
    let mut mesh = Mesh::new(PlaneGeometry::new(0.8, 0.8), m.into());
    bake_displacement(
        &mut mesh,
        &TessellateOptions {
            max_edge: 0.012,
            tolerance: 0.001,
            scale: 0.035,
            ..Default::default()
        },
    );
    let mut o = Object3D::mesh(mesh);
    o.rotate_x(-std::f32::consts::FRAC_PI_2);
    o.rotate_z(0.4);
    o.position = Vector3::new(1.25, 0.005, 0.85);
    o.cast_shadow = true;
    o
}

/// A lumpy rock, and the moss scattered over its upper side.
fn rock(scene: &mut Scene) {
    let mut g = SphereGeometry::new(0.7, 64, 32);
    if let Some(p) = g.attributes.get_mut("position") {
        for v in p.array.chunks_mut(3) {
            let (x, y, z) = (v[0], v[1], v[2]);
            let bump = 1.0
                + 0.13 * (x * 4.0 + z * 1.5).sin() * (y * 3.5).cos()
                + 0.05 * (x * 11.0 - y * 7.0 + z * 9.0).sin();
            v[0] = x * bump * 1.3;
            v[1] = y * bump * 0.75 + 0.35;
            v[2] = z * bump;
        }
    }
    g.attributes.remove("normal");
    threers::utils::compute_vertex_normals(&mut g);
    let place = Matrix4::compose(
        Vector3::new(-1.55, 0.0, -0.55),
        Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 0.5),
        Vector3::new(1.0, 1.0, 1.0),
    );
    let moss = scatter_instanced_mesh(
        &g,
        place,
        ConeGeometry::new(0.03, 0.1, 6, 1, false, 0.0, std::f32::consts::TAU),
        StandardMaterial::new(Color::from_hex(0x5a7a26))
            .with_roughness(0.95)
            .with_metalness(0.0)
            .into(),
        &ScatterOptions {
            count: 1800,
            seed: 7,
            max_slope: 55f32.to_radians(),
            min_spacing: 0.022,
            scale: (0.6, 1.4),
            tilt: 0.3,
            ..Default::default()
        },
    );
    let mut o = Object3D::mesh(Mesh::new(
        g,
        StandardMaterial::new(Color::from_hex(0x6f6a62))
            .with_roughness(0.9)
            .with_metalness(0.0)
            .into(),
    ));
    let (p, q, s) = place.decompose();
    (o.position, o.quaternion, o.scale) = (p, q, s);
    o.name = "rock".into();
    o.cast_shadow = true;
    let id = scene.add(o);
    // Under the rock, so its matte covers the moss as well.
    let mut moss = Object3D::instanced_mesh(moss);
    // The moss was placed in the world; under the rock, undo its placement.
    let inv = place.invert();
    let (p, q, s) = inv.decompose();
    (moss.position, moss.quaternion, moss.scale) = (p, q, s);
    moss.cast_shadow = true;
    let mid = scene.arena.insert(moss);
    scene.arena.add_child(id, mid);
}

/// A plum: dark skin over flesh that light goes into, red deepest.
fn plum() -> Object3D {
    let mut o = Object3D::mesh(Mesh::new(
        SphereGeometry::new(0.32, 64, 32),
        Material::Physical(
            PhysicalMaterial::new(Color::from_hex(0x8a1f3c))
                .with_roughness(0.4)
                .with_metalness(0.0)
                .with_subsurface(1.0, Vector3::new(0.3, 0.05, 0.08)),
        ),
    ));
    o.position = Vector3::new(1.2, 0.3, -0.35);
    o.scale = Vector3::new(1.0, 0.92, 1.0);
    o.name = "plum".into();
    o.cast_shadow = true;
    o
}

fn scene() -> Scene {
    let mut s = Scene::new();
    s.background = Color::from_hex(0x101216);
    s.add_light(AmbientLight::new(Color::from_hex(0x8090a8), 0.08));
    // A little haze over the set, so the gobo's fronds show as shafts in
    // the air as well as shadows on the floor (`HAZE=0` for clear air).
    if std::env::var("HAZE").map_or(true, |v| v != "0") {
        s.medium = Some(Medium {
            // Thin, and scattering mostly forward as real haze does: a veil,
            // brightest toward the light, not a fog that flattens the set.
            density: 0.03,
            albedo: Vector3::new(0.85, 0.85, 0.85),
            anisotropy: 0.65,
            bounds: Some((Vector3::new(-6.0, 0.0, -2.5), Vector3::new(6.0, 5.0, 5.0))),
        });
    }

    // The key: a warm spot from the upper left through palm fronds.
    let mut key = SpotLight::new(Color::from_hex(0xffe7c4), 220.0);
    key.angle = 0.55;
    key.penumbra = 0.3;
    key.cast_shadow = true;
    key.map = Some(palm_cookie());
    let at = Vector3::new(-3.0, 4.5, 3.0);
    key.direction = (Vector3::new(0.0, 0.3, 0.0) - at).normalize();
    let mut key = Object3D::light(Light::Spot(key));
    key.position = at;
    key.name = "gobo".into();
    s.add(key);

    // A cool softbox up and to the right: an unlit panel, which the path
    // tracer lights with and the metals reflect.
    let mut softbox = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(3.0, 1.6),
        Material::Basic(BasicMaterial::new(Color::from_hex(0x9fb6d8))),
    ));
    softbox.position = Vector3::new(3.0, 3.0, 1.0);
    softbox.look_at(Vector3::new(0.0, 0.5, 0.0));
    softbox.name = "softbox".into();
    s.add(softbox);

    // LED bars along the back: one bar, instanced, a tint a copy.
    let n = 9;
    let mut leds = InstancedMesh::new(
        BoxGeometry::new(0.5, 0.04, 0.04),
        Material::Basic(BasicMaterial::new(Color::new(3.0, 3.0, 3.0))),
        n,
    );
    for k in 0..n {
        let x = k as f32 * 0.62 - 2.5;
        leds.set_matrix_at(k, Matrix4::translation(Vector3::new(x, 0.03, -1.2)));
    }
    leds.colors = (0..n)
        .map(|k| {
            let t = k as f32 / (n - 1) as f32;
            Color::new(1.0, 0.35 + 0.3 * t, 0.6 - 0.4 * t)
        })
        .collect();
    let mut leds = Object3D::instanced_mesh(leds);
    leds.name = "leds".into();
    s.add(leds);

    can(&mut s);
    s.add(medallion());
    s.add(plum());
    rock(&mut s);

    // A sweep: floor curving up into a back wall.
    let mut sweep = BufferGeometry::new();
    {
        let (cols, rows) = (2, 60);
        let mut pos = Vec::new();
        let mut index = Vec::new();
        for j in 0..=rows {
            let t = j as f32 / rows as f32;
            // Along the floor from z 4 to -1.5 (the first third), up a
            // quarter circle (the second), then a wall to y 6, filling the
            // frame behind.
            let (y, z) = if t < 1.0 / 3.0 {
                (0.0, 4.0 - t * 3.0 * 5.5)
            } else if t < 2.0 / 3.0 {
                let a = (t * 3.0 - 1.0) * std::f32::consts::FRAC_PI_2;
                (1.5 - 1.5 * a.cos(), -1.5 - 1.5 * a.sin())
            } else {
                (1.5 + (t * 3.0 - 2.0) * 4.5, -3.0)
            };
            for i in 0..=cols {
                pos.extend([i as f32 / cols as f32 * 14.0 - 7.0, y, z]);
            }
        }
        for j in 0..rows {
            for i in 0..cols {
                let a = (j * (cols + 1) + i) as u32;
                let b = a + cols as u32 + 1;
                // Counter-clockwise from above: the floor faces up.
                index.extend([a, a + 1, b, a + 1, b + 1, b]);
            }
        }
        sweep.set_attribute("position", threers::core::BufferAttribute::new(pos, 3));
        sweep.set_index(index);
        threers::utils::compute_vertex_normals(&mut sweep);
    }
    let mut sweep = Object3D::mesh(Mesh::new(
        sweep,
        StandardMaterial::new(Color::from_hex(0x8c877e))
            .with_roughness(0.8)
            .with_metalness(0.0)
            .into(),
    ));
    sweep.receive_shadow = true;
    s.add(sweep);
    s
}

fn camera() -> PerspectiveCamera {
    let mut c = PerspectiveCamera::new(32.0, W as f32 / H as f32, 0.1, 100.0);
    c.position = Vector3::new(0.6, 2.1, 6.4);
    c.look_at(Vector3::new(0.0, 0.45, 0.0));
    c
}

/// Linear RGB to display bytes: Reinhard, then sRGB.
fn display(hdr: &[f32]) -> Vec<u8> {
    let enc = |c: f32| {
        let c = (c / (1.0 + c)).clamp(0.0, 1.0);
        let s = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round() as u8
    };
    hdr.chunks(4)
        .flat_map(|p| [enc(p[0]), enc(p[1]), enc(p[2]), 255])
        .collect()
}

fn main() {
    std::fs::create_dir_all("out").unwrap();
    let cam = camera();

    match threers::HeadlessRenderer::builder().size(W, H).build() {
        Ok(mut hr) => {
            let px = hr.render_to_rgba(&mut scene(), &cam);
            std::fs::write("out/lookdev_showcase_raster.png", encode_png(W, H, &px)).unwrap();
            println!("wrote out/lookdev_showcase_raster.png");
        }
        Err(e) => println!("no raster renderer here ({e:?}); path tracing only"),
    }

    let settings = RaytraceSettings {
        samples_per_pixel: std::env::var("SPP")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(256),
        max_bounces: 8,
        background: BackgroundMode::Color,
        light_aovs: true,
        light_groups: vec!["gobo".into(), "softbox".into(), "leds".into()],
        mattes: vec!["can".into(), "plum".into(), "rock".into()],
        denoise: true,
        // The spot's light reaches the shadowed floor by way of the brushed
        // can and plaque — caustics, which a path from the floor finds once in
        // thousands, and the denoiser then keeps as white specks. Clamping
        // what an indirect sample may carry (V-Ray's max ray intensity,
        // Arnold's indirect clamp) removes them for a little lost bounce light.
        clamp_indirect: std::env::var("CLAMP")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1.0),
        ..Default::default()
    };
    let built = RaytraceScene::build(&mut scene(), &settings);
    println!(
        "traced scene: {} triangles stored, {} instances ({} geometries), {} light-sampling entries",
        built.tris.len(),
        built.instances.len(),
        built.blases.len(),
        built.emissive.len(),
    );

    let mut r = if std::env::var("GPU").is_ok() {
        let backend = threers::raytrace::gpu::GpuBackend::headless().expect("a GPU adapter");
        RaytraceRenderer::with_backend(W, H, Box::new(backend))
    } else {
        RaytraceRenderer::new(W, H)
    };
    r.set_settings(settings);
    let t = std::time::Instant::now();
    r.render(&mut scene(), &cam).expect("render");
    println!(
        "path traced in {:.1} s on the {} backend",
        t.elapsed().as_secs_f32(),
        r.backend_name()
    );

    let beauty = r.resolve_hdr_denoised(true);
    std::fs::write(
        "out/lookdev_showcase.png",
        encode_png(W, H, &display(&beauty)),
    )
    .unwrap();

    // The passes add up to the frame: the compositor's first check.
    let passes: Vec<(LightAov, Vec<f32>)> = r
        .resolve_light_aovs_denoised(true)
        .expect("light_aovs is on");
    let mut worst = 0.0f32;
    for i in 0..beauty.len() {
        if i % 4 != 3 {
            let sum: f32 = passes.iter().map(|(_, h)| h[i]).sum();
            worst = worst.max((sum - beauty[i]).abs() / beauty[i].abs().max(1.0));
        }
    }
    println!("light-path passes sum to the frame within {worst:.1e}");

    // The light groups side by side, then the mattes as red, green, blue.
    let groups = r
        .resolve_light_groups_denoised(true)
        .expect("light groups are set");
    let mattes: Vec<Vec<f32>> = (0..3).map(|k| r.resolve_matte(k).unwrap()).collect();
    let matte_px: Vec<u8> = (0..(W * H) as usize)
        .flat_map(|i| {
            [0, 1, 2]
                .map(|k| (mattes[k][i].clamp(0.0, 1.0) * 255.0) as u8)
                .into_iter()
                .chain([255])
        })
        .collect();
    let tiles = [
        display(&groups[0]),
        display(&groups[1]),
        display(&groups[2]),
        matte_px,
    ];
    let (sw, sh) = (W * 2, H * 2);
    let mut sheet = vec![0u8; (sw * sh * 4) as usize];
    for (t, px) in tiles.iter().enumerate() {
        let (ox, oy) = ((t as u32 % 2) * W, (t as u32 / 2) * H);
        for y in 0..H {
            let src = (y * W * 4) as usize;
            let dst = (((oy + y) * sw + ox) * 4) as usize;
            sheet[dst..dst + (W * 4) as usize].copy_from_slice(&px[src..src + (W * 4) as usize]);
        }
    }
    std::fs::write(
        "out/lookdev_showcase_passes.png",
        encode_png(sw, sh, &sheet),
    )
    .unwrap();
    std::fs::write("out/lookdev_showcase.exr", r.encode_exr().unwrap()).unwrap();
    println!("wrote out/lookdev_showcase.png, out/lookdev_showcase_passes.png and out/lookdev_showcase.exr");
}
