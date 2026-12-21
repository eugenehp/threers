//! Training sequences for a learned temporal anti-aliaser.
//!
//! ```sh
//! cargo run --release --example aa_dataset                       # out/aa_dataset/{train,val,test}.bin
//! SEQS=4 FRAMES=16 SIZE=128 cargo run --release --example aa_dataset
//! ASSETS=/path/to/models cargo run --release --example aa_dataset
//! ```
//!
//! Each sequence is a camera moving through one scene, `FRAMES` frames long:
//! orbiting, creeping a fraction of a pixel a frame, or still. In `SLIDE` of
//! them (default 0.35) an object — a box, a sphere or a pole a pixel or two
//! wide — also slides across in front at 0.2–3 pixels a frame, uncovering
//! what is behind it. `MOTION=orbit` keeps to orbits alone.
//! Every frame stores what a temporal anti-aliaser sees at run time — one
//! jittered sample a pixel, its depth, and the screen motion since the last
//! frame — next to what it should produce: the same view at 4× supersampling,
//! 4× MSAA and 16 jittered samples. The motion is the renderer's own
//! reprojection (`Renderer::reprojection`) applied to its depth, with a
//! sliding object's pixels (found by drawing it alone) moved back by its
//! translation — the motion the renderer's velocity prepass gives the shader.
//! It refuses to run unless both check out: the jitter's direction against
//! depth, and warping along the motion rebuilding a moving camera's frame and
//! a sliding sphere.
//!
//! # Splits
//!
//! By where the content comes from, not at random: a network scored on scenes
//! drawn by the same generator it trained on measures nothing (the denoiser
//! was 0.5% from OIDN on its own procedural scenes and 11% on CAD parts).
//!
//! | split | content |
//! |---|---|
//! | `train` | procedural scenes, and the glTF models under `loaders.gl` |
//! | `val` | the glTF models under `luma.gl` (pick checkpoints here) |
//! | `valg` | scenes built like the gallery's from their own seeds (choose checkpoints on what looks like what is reported) |
//! | `test` | the STL parts under `OCCT` (report here, select nothing here) |
//!
//! `ASSETS` is the directory holding those checkouts (default `/Users/Shared`);
//! a missing one just leaves its split smaller.
//!
//! # Format
//!
//! ```text
//! magic   "RLXAA001"  8 bytes
//! size    u32         frame side in pixels
//! frames  u32         frames a sequence
//! count   u32         sequences
//! planes  u32         planes a frame (11)
//! data    f32 x count x frames x planes x size x size, little-endian, planar
//! ```
//!
//! | planes | |
//! |---|---|
//! | 0-2 | the jittered frame, as displayed (sRGB-encoded, 0-1) |
//! | 3 | distance from the camera over the distance to the scene's centre |
//! | 4-5 | motion: where this pixel's surface was last frame, minus where it is now, in pixels (zero on a sequence's first frame) |
//! | 6-7 | this frame's jitter in pixels, every pixel the same |
//! | 8-10 | the reference frame, as displayed |
//!
//! Motion is from un-jittered position to un-jittered position, so the
//! jitter is in planes 6-7 alone.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use threers::helpers::quad_view::scene_bounds;
use threers::loaders::{gltf_add_to_scene, GltfLoader, GltfOptions, StlLoader};
use threers::prelude::*;

const PLANES: u32 = 11;

fn env_or(name: &str, default: u32) -> u32 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// xorshift, so a run is reproducible.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next()
    }
}

fn halton(mut i: u32, base: u32) -> f32 {
    let (mut f, mut r) = (1.0f32, 0.0f32);
    while i > 0 {
        f /= base as f32;
        r += f * (i % base) as f32;
        i /= base;
    }
    r
}

// ---- content ----

#[derive(Clone)]
enum Source {
    Procedural(u32),
    /// Built like the gallery's scenes — a tilted box, a fan of sub-pixel
    /// wires, a fine floor — from its own seed: scenes to choose checkpoints
    /// on that look like what is reported, without being it.
    GalleryLike(u32),
    Gltf(PathBuf),
    Stl(PathBuf),
}

fn find(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() {
            if name != "node_modules" && !name.starts_with('.') {
                find(&p, ext, out);
            }
        } else if p
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| x.eq_ignore_ascii_case(ext))
        {
            out.push(p);
        }
    }
}

fn checker(t: u32, cell: u32) -> Arc<Texture> {
    let data: Vec<u8> = (0..t * t)
        .flat_map(|i| {
            let v = if ((i % t) / cell + (i / t) / cell).is_multiple_of(2) {
                230
            } else {
                25
            };
            [v, v, v, 255]
        })
        .collect();
    let mut tex = Texture::new(t, t, TextureFormat::Rgba8UnormSrgb, data);
    tex.mag_filter = TextureFilter::Nearest;
    Arc::new(tex)
}

/// A fine texture as real assets have them: a checker or noise, mipmapped
/// and filtered — or, a third of the time, the unmipmapped checker, the
/// worst case.
fn fine_texture(rng: &mut Rng) -> Arc<Texture> {
    let kind = rng.next();
    let cell = 1 + (rng.next() * 4.0) as u32;
    if kind < 0.33 {
        return checker(256, cell);
    }
    let t = 256u32;
    let mut noise = Rng(rng.0 ^ 0x5bd1_e995);
    let data: Vec<u8> = (0..t * t)
        .flat_map(|i| {
            let v = if kind < 0.66 {
                if ((i % t) / cell + (i / t) / cell).is_multiple_of(2) {
                    230
                } else {
                    25
                }
            } else {
                (25.0 + noise.next() * 205.0) as u8
            };
            [v, v, v, 255]
        })
        .collect();
    let mut tex = Texture::new(t, t, TextureFormat::Rgba8UnormSrgb, data);
    tex.mag_filter = TextureFilter::Linear;
    tex.min_filter = TextureFilter::Linear;
    tex.mipmap_filter = Some(TextureFilter::Linear);
    Arc::new(tex)
}

/// Thin geometry, hard edges and fine texture, mixed by `seed`.
fn procedural(seed: u32, s: &mut Scene) {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed as u64 * 0x2545_f491));
    let mut floor_m = BasicMaterial::new(Color::WHITE);
    floor_m.map = Some(fine_texture(&mut rng));
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(8.0, 8.0),
        Material::Basic(floor_m),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.position.y = -0.6;
    s.add(floor);
    for _ in 0..(3 + (rng.next() * 6.0) as usize) {
        let mut m = PhysicalMaterial::new(Color::new(rng.next(), rng.next(), rng.next()));
        m.roughness = rng.range(0.1, 0.9);
        m.metalness = if rng.next() < 0.3 { 1.0 } else { 0.0 };
        let geom = if rng.next() < 0.5 {
            Mesh::new(
                BoxGeometry::new(
                    rng.range(0.1, 0.8),
                    rng.range(0.1, 0.8),
                    rng.range(0.1, 0.8),
                ),
                m.into(),
            )
        } else {
            Mesh::new(SphereGeometry::new(rng.range(0.1, 0.5), 32, 16), m.into())
        };
        let mut o = Object3D::mesh(geom);
        o.position = Vector3::new(
            rng.range(-1.5, 1.5),
            rng.range(-0.4, 0.6),
            rng.range(-1.5, 1.5),
        );
        o.rotate_y(rng.range(0.0, 3.0));
        o.rotate_z(rng.range(-0.5, 0.5));
        o.cast_shadow = true;
        s.add(o);
    }
    let wires = (rng.next() * 30.0) as usize;
    for i in 0..wires {
        let w = rng.range(0.003, 0.02);
        let mut o = Object3D::mesh(Mesh::new(
            BoxGeometry::new(w, rng.range(0.5, 2.5), w),
            Material::Basic(BasicMaterial::new(Color::new(rng.next(), rng.next(), 1.0))),
        ));
        o.position = Vector3::new(rng.range(-1.5, 1.5), 0.3, rng.range(-1.5, 1.5));
        o.rotate_z(i as f32 * 0.4 + rng.range(-0.3, 0.3));
        s.add(o);
    }
}

fn gallery_like(seed: u32, s: &mut Scene) {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d ^ (seed as u64 * 0x9e37_79b9));
    let mut floor_m = BasicMaterial::new(Color::new(
        rng.range(0.6, 1.0),
        rng.range(0.6, 1.0),
        rng.range(0.6, 1.0),
    ));
    floor_m.map = Some(fine_texture(&mut rng));
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(12.0, 12.0),
        Material::Basic(floor_m),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.position = Vector3::new(0.0, -0.8, -3.0);
    s.add(floor);
    let mut cube = Object3D::mesh(Mesh::new(
        BoxGeometry::new(
            rng.range(0.5, 1.1),
            rng.range(0.5, 1.1),
            rng.range(0.5, 1.1),
        ),
        Material::Basic(BasicMaterial::new(Color::new(
            rng.next(),
            rng.next(),
            rng.next(),
        ))),
    ));
    cube.position = Vector3::new(
        rng.range(-1.4, -0.4),
        rng.range(-0.3, 0.4),
        rng.range(-0.5, 0.5),
    );
    cube.rotate_z(rng.range(-0.6, 0.6));
    cube.rotate_y(rng.range(0.0, 1.5));
    s.add(cube);
    let n = 8 + (rng.next() * 20.0) as usize;
    let (cx, cy) = (rng.range(0.4, 1.4), rng.range(-0.2, 0.5));
    let colour = Color::new(rng.next(), rng.next(), rng.range(0.5, 1.0));
    for i in 0..n {
        let w = rng.range(0.003, 0.012);
        let mut wire = Object3D::mesh(Mesh::new(
            BoxGeometry::new(w, rng.range(1.0, 2.0), w),
            Material::Basic(BasicMaterial::new(colour)),
        ));
        wire.position = Vector3::new(cx, cy, rng.range(-0.3, 0.3));
        wire.rotate_z(i as f32 * std::f32::consts::PI / n as f32);
        s.add(wire);
    }
}

/// The scene for `source`, lit; `None` when the file will not load.
fn scene_for(source: &Source, rng: &mut Rng) -> Option<Scene> {
    let mut s = Scene::new();
    let g = rng.range(0.0, 0.25);
    s.background = if rng.next() < 0.3 {
        Color::new(0.8, 0.82, 0.85)
    } else {
        Color::new(g, g, g * 1.2)
    };
    s.add_light(AmbientLight::new(Color::WHITE, rng.range(0.3, 0.8)));
    let mut sun = DirectionalLight::new(Color::WHITE, rng.range(1.5, 3.0));
    sun.direction = Vector3::new(rng.range(-1.0, 1.0), -1.0, rng.range(-1.0, 1.0)).normalize();
    sun.cast_shadow = true;
    s.add_light(sun);
    match source {
        Source::Procedural(seed) => procedural(*seed, &mut s),
        Source::GalleryLike(seed) => gallery_like(*seed, &mut s),
        Source::Gltf(p) => {
            let bytes = std::fs::read(p).ok()?;
            let options = GltfOptions {
                max_texture_size: Some(1024),
                ..Default::default()
            };
            let loaded = GltfLoader::parse_glb_with_options(&bytes, options).ok()?;
            gltf_add_to_scene(&mut s, loaded);
        }
        Source::Stl(p) => {
            let geom = StlLoader::parse(&std::fs::read(p).ok()?);
            let mut m = PhysicalMaterial::new(Color::new(
                rng.range(0.5, 0.9),
                rng.range(0.5, 0.9),
                rng.range(0.5, 0.9),
            ));
            m.metalness = rng.range(0.0, 1.0);
            m.roughness = rng.range(0.2, 0.7);
            let mut o = Object3D::mesh(Mesh::new(geom, m.into()));
            o.cast_shadow = true;
            s.add(o);
        }
    }
    let b = scene_bounds(&mut s)?;
    (b.max.x > b.min.x).then_some(s)
}

// ---- reading the renderer ----

/// The depth buffer of the frame just drawn, `[0, 1]` as the standard
/// (not reversed) projection writes it. A headless frame draws into its
/// target's depth, not the renderer's own (`render_to` swaps them).
fn read_depth(hr: &mut HeadlessRenderer, w: u32, h: u32) -> Vec<f32> {
    let reversed = hr.renderer().reversed_z();
    let (device, queue) = (hr.device().clone(), hr.queue().clone());
    let row = (w * 4).div_ceil(256) * 256;
    let buf = device.create_buffer(&threers::wgpu::BufferDescriptor {
        label: Some("aa_dataset depth"),
        size: (row * h) as u64,
        usage: threers::wgpu::BufferUsages::COPY_DST | threers::wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        threers::wgpu::TexelCopyTextureInfo {
            texture: &hr.target().depth_texture,
            mip_level: 0,
            origin: threers::wgpu::Origin3d::ZERO,
            aspect: threers::wgpu::TextureAspect::DepthOnly,
        },
        threers::wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: threers::wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        threers::wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);
    buf.slice(..)
        .map_async(threers::wgpu::MapMode::Read, |_| {});
    device
        .poll(threers::wgpu::PollType::wait_indefinitely())
        .expect("depth readback");
    let bytes = buf.slice(..).get_mapped_range().expect("mapped").to_vec();
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let i = (y * row + x * 4) as usize;
            let d = f32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
            out.push(if reversed { 1.0 - d } else { d });
        }
    }
    out
}

fn mul(m: &[f32; 16], v: [f32; 4]) -> [f32; 4] {
    let mut r = [0.0; 4];
    for (row, r) in r.iter_mut().enumerate() {
        *r = (0..4).map(|c| m[c * 4 + row] * v[c]).sum();
    }
    r
}

/// Screen motion and distance a pixel, from the depth of the frame just drawn
/// with jitter `(ox, oy)` pixels. The jitter moves the image by `(-ox, +oy)`
/// pixels (`jitter_projection`), so pixel centre `c` sees the surface whose
/// un-jittered position is `c + (ox, -oy)`; `check_jitter_convention` holds
/// the renderer to that. `moved`: the pixels of an object that moved since
/// last frame, and by how much.
#[allow(clippy::too_many_arguments)]
fn motion(
    depth: &[f32],
    (w, h): (u32, u32),
    (ox, oy): (f32, f32),
    inv_vp: &[f32; 16],
    prev_vp: &[f32; 16],
    eye: Vector3,
    scale: f32,
    moved: Option<(&[bool], Vector3)>,
) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let n = (w * h) as usize;
    let (mut mx, mut my, mut dist) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let (px, py) = (x as f32 + 0.5 + ox, y as f32 + 0.5 - oy);
            let ndc = [px / w as f32 * 2.0 - 1.0, 1.0 - py / h as f32 * 2.0];
            let world = mul(inv_vp, [ndc[0], ndc[1], depth[i], 1.0]);
            let p = [
                world[0] / world[3],
                world[1] / world[3],
                world[2] / world[3],
            ];
            // A pixel on an object that moved by `delta` since last frame
            // was at `p - delta` then.
            let was = match moved {
                Some((mask, delta)) if mask[i] => [p[0] - delta.x, p[1] - delta.y, p[2] - delta.z],
                _ => p,
            };
            let prev = mul(prev_vp, [was[0], was[1], was[2], 1.0]);
            if prev[3].abs() > 1e-6 {
                let (qx, qy) = (
                    (prev[0] / prev[3] + 1.0) * 0.5 * w as f32,
                    (1.0 - prev[1] / prev[3]) * 0.5 * h as f32,
                );
                mx[i] = qx - px;
                my[i] = qy - py;
            }
            let d = Vector3::new(p[0], p[1], p[2]) - eye;
            dist[i] = (d.length() / scale).min(16.0);
        }
    }
    (mx, my, dist)
}

/// A plane tilted across the screen has depth affine in screen position, so
/// a jittered frame's depth is the un-jittered frame's shifted by the
/// jitter. Fits that shift and fails loudly if it is not `(ox, -oy)`: the
/// motion planes are only right if this holds. Also proves the depth buffer
/// is stored after a plain render.
fn check_jitter_convention(hr: &mut HeadlessRenderer, n: u32) {
    let mut s = Scene::new();
    let mut plane = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(20.0, 20.0),
        Material::Basic(BasicMaterial::new(Color::WHITE)),
    ));
    plane.rotate_y(0.9);
    plane.rotate_x(-0.7);
    s.add(plane);
    let mut c = PerspectiveCamera::new(40.0, 1.0, 0.5, 30.0);
    c.position = Vector3::new(0.0, 0.0, 6.0);
    c.look_at(Vector3::ZERO);
    let depth_at = |hr: &mut HeadlessRenderer, s: &mut Scene, j: Option<(f32, f32)>| {
        hr.renderer().set_jitter_override(j);
        hr.render(s, &c);
        // Reading the colour submits the frame; the depth copy goes after it.
        let _ = hr.read_rgba();
        read_depth(hr, n, n)
    };
    let d0 = depth_at(hr, &mut s, Some((0.0, 0.0)));
    // One axis at a time: a plane's depth gradient is the same everywhere,
    // so a diagonal shift could not be told apart from another one.
    let (ox, oy) = (0.37, -0.29);
    let dx = depth_at(hr, &mut s, Some((ox, 0.0)));
    let dy = depth_at(hr, &mut s, Some((0.0, oy)));
    hr.renderer().set_jitter_override(None);
    let (mut fx, mut fy, mut cnt) = (0.0f64, 0.0f64, 0);
    let (mut gxx, mut gyy) = (0.0f64, 0.0f64);
    for y in 2..n - 2 {
        for x in 2..n - 2 {
            let i = (y * n + x) as usize;
            let gx = (d0[i + 1] - d0[i - 1]) as f64 / 2.0;
            let gy = (d0[i + n as usize] - d0[i - n as usize]) as f64 / 2.0;
            if d0[i] < 0.9999 && d0[i + 1] < 0.9999 && d0[i - 1] < 0.9999 {
                fx += (dx[i] - d0[i]) as f64 * gx;
                fy += (dy[i] - d0[i]) as f64 * gy;
                gxx += gx * gx;
                gyy += gy * gy;
                cnt += 1;
            }
        }
    }
    let spread = d0
        .iter()
        .fold((1.0f32, 0.0f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    assert!(
        cnt > 100 && spread.1 - spread.0 > 1e-3,
        "the depth buffer holds the plane ({spread:?}, {cnt} pixels)"
    );
    // The fitted shift along each axis, in pixels: +ox along x, -oy along y.
    let (sx, sy) = (fx / gxx, fy / gyy);
    eprintln!(
        "jitter ({ox}, {oy}) shifted depth by ({sx:.3}, {sy:.3}) px; expected ({ox}, {})",
        -oy
    );
    assert!(
        (sx - ox as f64).abs() < 0.05 && (sy + oy as f64).abs() < 0.05,
        "jitter moves the image the way `motion` assumes"
    );
}

/// A sliding object: a box, a sphere, or a thin pole of 0.5–2 pixels, sized
/// to the scene. `px` is a pixel's size where it will be.
fn slider(rng: &mut Rng, px: f32, radius: f32) -> Object3D {
    let mut m = PhysicalMaterial::new(Color::new(rng.next(), rng.next(), rng.next()));
    m.roughness = rng.range(0.2, 0.9);
    let kind = rng.next();
    let mesh = if kind < 0.35 {
        let r = radius * rng.range(0.08, 0.3);
        Mesh::new(BoxGeometry::new(r, r * rng.range(0.5, 2.0), r), m.into())
    } else if kind < 0.6 {
        Mesh::new(
            SphereGeometry::new(radius * rng.range(0.05, 0.2), 32, 16),
            m.into(),
        )
    } else {
        let w = px * rng.range(0.5, 2.0);
        Mesh::new(
            BoxGeometry::new(w, radius * rng.range(0.6, 1.5), w),
            Material::Basic(BasicMaterial::new(Color::new(rng.next(), rng.next(), 1.0))),
        )
    };
    let mut o = Object3D::mesh(mesh);
    o.rotate_z(rng.range(-0.8, 0.8));
    o.rotate_y(rng.range(0.0, 3.0));
    o.cast_shadow = true;
    o
}

/// Which pixels of the frame whose depth is `depth` show the object `solo`
/// holds alone: where it, drawn alone with the same camera and jitter, is
/// in front and at the same depth.
fn object_mask(
    hr: &mut HeadlessRenderer,
    solo: &mut Scene,
    cam: &PerspectiveCamera,
    j: (f32, f32),
    depth: &[f32],
    n: u32,
) -> Vec<bool> {
    hr.renderer().set_jitter_override(Some(j));
    hr.render(solo, cam);
    let alone = read_depth(hr, n, n);
    alone
        .iter()
        .zip(depth)
        .map(|(a, d)| *a < 1.0 && (a - d).abs() <= 1e-6 * a.max(1e-3))
        .collect()
}

/// An object's motion: a sphere slid sideways in front of a still camera
/// must warp back into place along the motion with the object's
/// translation, and not without it.
fn check_object_motion(n: u32) {
    let build = || {
        let mut s = Scene::new();
        s.background = Color::new(0.2, 0.3, 0.5);
        s.add_light(AmbientLight::new(Color::WHITE, 0.4));
        let mut sun = DirectionalLight::new(Color::WHITE, 2.0);
        sun.direction = Vector3::new(-0.5, -1.0, -0.3).normalize();
        s.add_light(sun);
        let id = s.add(Object3D::mesh(Mesh::new(
            SphereGeometry::new(0.9, 64, 32),
            PhysicalMaterial::new(Color::new(0.9, 0.3, 0.2)).into(),
        )));
        (s, id)
    };
    let (mut s, id) = build();
    let (mut solo, solo_id) = build();
    let mut wall = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(30.0, 30.0),
        PhysicalMaterial::new(Color::new(0.6, 0.5, 0.4)).into(),
    ));
    wall.position.z = -3.0;
    s.add(wall);
    let mut hr = HeadlessRenderer::builder()
        .size(n, n)
        .build()
        .expect("a GPU adapter");
    let mut solo_hr = HeadlessRenderer::builder().size(n, n).build().unwrap();
    hr.renderer().set_jitter_override(Some((0.0, 0.0)));
    let mut cam = PerspectiveCamera::new(45.0, 1.0, 0.1, 100.0);
    cam.position = Vector3::new(0.0, 0.0, 6.0);
    cam.look_at(Vector3::ZERO);
    let delta = Vector3::new(0.12, 0.03, 0.0);
    let mut frames = Vec::new();
    for t in 0..2 {
        let at = Vector3::new(-0.3, 0.0, 0.0) + delta * t as f32;
        s.arena.get_mut(id).unwrap().position = at;
        solo.arena.get_mut(solo_id).unwrap().position = at;
        hr.render(&mut s, &cam);
        let px = split_rgb(&hr.read_rgba());
        let depth = read_depth(&mut hr, n, n);
        let (inv_vp, prev_vp) = hr.renderer().reprojection();
        let mask = object_mask(&mut solo_hr, &mut solo, &cam, (0.0, 0.0), &depth, n);
        let (mx, my, _) = motion(
            &depth,
            (n, n),
            (0.0, 0.0),
            &inv_vp,
            &prev_vp,
            cam.position,
            1.0,
            Some((&mask, delta)),
        );
        frames.push((px, mx, my, mask));
    }
    let (prev, (cur, mx, my, mask)) = (&frames[0].0, &frames[1]);
    // Nearest-pixel warp error over the object's pixels, the motion scaled
    // by `k`.
    let error = |k: f32| {
        let (mut e, mut cnt) = (0.0f64, 0usize);
        for i in (0..(n * n) as usize).filter(|i| mask[*i]) {
            let (x, y) = (
                (i as u32 % n) as f32 + mx[i] * k,
                (i as u32 / n) as f32 + my[i] * k,
            );
            let (x, y) = (
                x.round().clamp(0.0, n as f32 - 1.0) as u32,
                y.round().clamp(0.0, n as f32 - 1.0) as u32,
            );
            for c in 0..3 {
                e += (prev[c][(y * n + x) as usize] - cur[c][i]).abs() as f64;
            }
            cnt += 3;
        }
        e / cnt.max(1) as f64
    };
    let object = mask.iter().filter(|m| **m).count();
    let mean = mx
        .iter()
        .zip(my)
        .zip(mask)
        .filter(|(_, m)| **m)
        .map(|((a, b), _)| a.hypot(*b) as f64)
        .sum::<f64>()
        / object.max(1) as f64;
    let (still, warped) = (error(0.0), error(1.0));
    eprintln!("object motion check: {object} object pixels moving {mean:.2} px; off by {still:.4} unwarped, {warped:.4} warped");
    assert!(object > 100 && mean > 1.0, "the object is seen and moves");
    assert!(
        warped < still * 0.5,
        "warping along the object's motion rebuilds it"
    );
}

/// Warping the previous frame along the motion must rebuild the current
/// one. Smooth shading and large shapes, so that bilinear resampling is not
/// itself the error, and no jitter, so only the motion moves anything.
fn check_motion_vectors(n: u32) {
    let mut s = Scene::new();
    s.background = Color::new(0.2, 0.3, 0.5);
    s.add_light(AmbientLight::new(Color::WHITE, 0.4));
    let mut sun = DirectionalLight::new(Color::WHITE, 2.0);
    sun.direction = Vector3::new(-0.5, -1.0, -0.3).normalize();
    s.add_light(sun);
    let mut floor = Object3D::mesh(Mesh::new(
        PlaneGeometry::new(30.0, 30.0),
        PhysicalMaterial::new(Color::new(0.6, 0.5, 0.4)).into(),
    ));
    floor.rotate_x(-std::f32::consts::FRAC_PI_2);
    floor.position.y = -1.0;
    s.add(floor);
    for (k, x) in [-1.6f32, 0.0, 1.6].into_iter().enumerate() {
        let c = [
            Color::new(0.9, 0.3, 0.2),
            Color::new(0.2, 0.8, 0.3),
            Color::new(0.3, 0.4, 0.9),
        ][k];
        let mut o = Object3D::mesh(Mesh::new(
            SphereGeometry::new(0.7, 64, 32),
            PhysicalMaterial::new(c).into(),
        ));
        o.position = Vector3::new(x, -0.3, x * 0.4);
        s.add(o);
    }
    let mut hr = HeadlessRenderer::builder()
        .size(n, n)
        .build()
        .expect("a GPU adapter");
    hr.renderer().set_jitter_override(Some((0.0, 0.0)));
    let cam = |t: f32| {
        let mut c = PerspectiveCamera::new(45.0, 1.0, 0.1, 100.0);
        c.position = Vector3::new(t * 0.4, 1.0 + t * 0.1, 6.0 - t * 0.3);
        c.look_at(Vector3::new(t * 0.2, -0.3, 0.0));
        c
    };
    let frame = |hr: &mut HeadlessRenderer, s: &mut Scene, t: f32| {
        let c = cam(t);
        hr.render(s, &c);
        let px = split_rgb(&hr.read_rgba());
        let depth = read_depth(hr, n, n);
        let (inv_vp, prev_vp) = hr.renderer().reprojection();
        let (mx, my, _) = motion(
            &depth,
            (n, n),
            (0.0, 0.0),
            &inv_vp,
            &prev_vp,
            c.position,
            1.0,
            None,
        );
        (px, mx, my)
    };
    let (prev, _, _) = frame(&mut hr, &mut s, 0.0);
    let (cur, mx, my) = frame(&mut hr, &mut s, 1.0);
    check_object_motion(n);
    let sample = |img: &[f32], x: f32, y: f32| {
        let (x, y) = (
            x.clamp(0.0, n as f32 - 1.001),
            y.clamp(0.0, n as f32 - 1.001),
        );
        let (x0, y0) = (x as u32, y as u32);
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let at = |x: u32, y: u32| img[(y * n + x) as usize];
        at(x0, y0) * (1.0 - fx) * (1.0 - fy)
            + at(x0 + 1, y0) * fx * (1.0 - fy)
            + at(x0, y0 + 1) * (1.0 - fx) * fy
            + at(x0 + 1, y0 + 1) * fx * fy
    };
    // Error of the previous frame warped by the motion scaled by `k` and
    // shifted by `(dx, dy)` pixels.
    let warp_error = |k: f32, dx: f32, dy: f32| {
        let (mut e, mut cnt) = (0.0f64, 0usize);
        for y in 4..n - 4 {
            for x in 4..n - 4 {
                let i = (y * n + x) as usize;
                let (wx, wy) = (x as f32 + mx[i] * k + dx, y as f32 + my[i] * k + dy);
                if wx < 1.0 || wy < 1.0 || wx > (n - 2) as f32 || wy > (n - 2) as f32 {
                    continue;
                }
                for c in 0..3 {
                    e += (sample(&prev[c], wx, wy) - cur[c][i]).abs() as f64;
                }
                cnt += 3;
            }
        }
        e / cnt.max(1) as f64
    };
    let moved = mx
        .iter()
        .zip(&my)
        .map(|(a, b)| a.hypot(*b) as f64)
        .sum::<f64>()
        / (n * n) as f64;
    let (still, warped) = (warp_error(0.0, 0.0, 0.0), warp_error(1.0, 0.0, 0.0));
    eprintln!("motion check: {moved:.2} px mean motion; previous frame off by {still:.4} unwarped, {warped:.4} warped");
    assert!(moved > 2.0, "the camera moved");
    assert!(
        warped < still * 0.5,
        "warping along the motion rebuilds most of the frame"
    );
    // What warping leaves is shading and aliased edges, not the motion: any
    // change to the motion makes it worse.
    for (k, dx, dy) in [
        (0.9, 0.0, 0.0),
        (1.1, 0.0, 0.0),
        (1.0, 0.25, 0.0),
        (1.0, -0.25, 0.0),
        (1.0, 0.0, 0.25),
        (1.0, 0.0, -0.25),
    ] {
        let e = warp_error(k, dx, dy);
        assert!(e > warped, "motion ×{k} shifted ({dx}, {dy}) warps better ({e:.5}) than the motion itself ({warped:.5})");
    }
}

// ---- writing ----

struct Writer {
    file: std::io::BufWriter<std::fs::File>,
    count: u32,
    path: PathBuf,
}

impl Writer {
    fn create(path: PathBuf, size: u32, frames: u32) -> Self {
        use std::io::Write;
        let mut file =
            std::io::BufWriter::new(std::fs::File::create(&path).expect("create the split file"));
        file.write_all(b"RLXAA001").unwrap();
        for v in [size, frames, 0, PLANES] {
            file.write_all(&v.to_le_bytes()).unwrap();
        }
        Writer {
            file,
            count: 0,
            path,
        }
    }
    fn plane(&mut self, v: &[f32]) {
        use std::io::Write;
        for x in v {
            self.file.write_all(&x.to_le_bytes()).unwrap();
        }
    }
    fn finish(mut self) -> (PathBuf, u32) {
        use std::io::{Seek, SeekFrom, Write};
        self.file.flush().unwrap();
        let mut f = self.file.into_inner().unwrap();
        f.seek(SeekFrom::Start(16)).unwrap();
        f.write_all(&self.count.to_le_bytes()).unwrap();
        (self.path, self.count)
    }
}

fn split_rgb(px: &[u8]) -> [Vec<f32>; 3] {
    let mut c = [Vec::new(), Vec::new(), Vec::new()];
    for p in px.as_chunks::<4>().0 {
        for k in 0..3 {
            c[k].push(p[k] as f32 / 255.0);
        }
    }
    c
}

fn sequence(w: &mut Writer, source: &Source, rng: &mut Rng, size: u32, frames: u32) -> bool {
    let Some(mut scene) = scene_for(source, rng) else {
        return false;
    };
    let b = scene_bounds(&mut scene).expect("bounds");
    let centre = (b.min + b.max) * 0.5;
    let radius = ((b.max - b.min).length() * 0.5).max(1e-3);
    let mut raw = HeadlessRenderer::builder()
        .size(size, size)
        .build()
        .expect("a GPU adapter");
    let mut reference = HeadlessRenderer::builder()
        .size(size, size)
        .antialias(Antialias::Custom {
            supersample: 4,
            msaa: 4,
            samples: 16,
        })
        .build()
        .unwrap();
    reference.set_accumulation_replay(true);

    // A camera on an orbit, still a fifth of the time, at up to ~2° a frame,
    // closing in or backing off a little, sometimes looking at a detail.
    let fov = rng.range(30.0, 60.0);
    let dist = radius * rng.range(1.4, 3.0) / (fov.to_radians() * 0.5).tan().max(0.2) * 0.6;
    let (a0, el) = (rng.range(0.0, std::f32::consts::TAU), rng.range(-0.1, 0.8));
    // `MOTION=orbit` keeps the first dataset's motion: orbits only. The
    // default mixes in what a flicker test does — a camera creeping a
    // fraction of a pixel a frame — and a still one.
    let mode = if std::env::var("MOTION").is_ok_and(|m| m == "orbit") {
        0.0
    } else {
        rng.next()
    };
    let (speed, dolly) = if mode < 0.4 {
        (
            if rng.next() < 0.2 {
                0.0
            } else {
                rng.range(-0.035, 0.035)
            },
            if rng.next() < 0.5 {
                0.0
            } else {
                rng.range(-0.01, 0.01)
            },
        )
    } else {
        (0.0, 0.0)
    };
    // A creep: a sideways step of 0.1–0.6 pixel a frame at the aim; none for
    // a still camera (the last fifth).
    let pixel = 2.0 * dist * (fov.to_radians() * 0.5).tan() / size as f32;
    let creep = if (0.4..0.8).contains(&mode) {
        rng.range(0.1, 0.6) * pixel * if rng.next() < 0.5 { -1.0 } else { 1.0 }
    } else {
        0.0
    };
    let aim = centre
        + Vector3::new(
            rng.range(-0.3, 0.3),
            rng.range(-0.3, 0.3),
            rng.range(-0.3, 0.3),
        ) * radius;
    let jitter_base = (rng.next() * 64.0) as u32;
    // An object sliding across in front of the scene, in `SLIDE` of the
    // sequences (0.35; none with `MOTION=orbit`): what a camera-only dataset
    // never shows, a surface moving against its background and uncovering it.
    let slide_share = std::env::var("SLIDE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.35f32);
    let mut slide = None;
    if std::env::var("MOTION").map_or(true, |m| m != "orbit") && rng.next() < slide_share {
        let eye0 = aim + Vector3::new(a0.sin() * el.cos(), el.sin(), a0.cos() * el.cos()) * dist;
        let forward = (aim - eye0).normalize();
        let right = forward.cross(Vector3::UP).normalize();
        let up = right.cross(forward);
        let depth = dist * rng.range(0.35, 0.8);
        let px = 2.0 * depth * (fov.to_radians() * 0.5).tan() / size as f32;
        // 0.2–3 pixels a frame, mostly sideways.
        let speed = rng.range(0.2, 3.0) * px;
        let angle = rng.range(-0.5, 0.5)
            + if rng.next() < 0.5 {
                0.0
            } else {
                std::f32::consts::PI
            };
        let vel = (right * angle.cos() + up * angle.sin()) * speed;
        let start = eye0 + forward * depth - vel * (frames as f32 * 0.5)
            + up * (rng.range(-0.25, 0.25) * px * size as f32);
        let seed = rng.0;
        let mut solo = Scene::new();
        let id = scene.add(slider(&mut Rng(seed), px, radius));
        let solo_id = solo.add(slider(&mut Rng(seed), px, radius));
        let solo_hr = HeadlessRenderer::builder()
            .size(size, size)
            .build()
            .unwrap();
        slide = Some((id, solo_id, solo, solo_hr, start, vel));
    }
    for t in 0..frames {
        let a = a0 + speed * t as f32;
        let d = dist * (1.0 + dolly * t as f32);
        let mut cam = PerspectiveCamera::new(fov, 1.0, radius * 0.01, radius * 50.0);
        let side = Vector3::new(a.cos(), 0.0, -a.sin()) * (creep * t as f32);
        cam.position =
            aim + side + Vector3::new(a.sin() * el.cos(), el.sin(), a.cos() * el.cos()) * d;
        cam.look_at(aim + side);
        let j = (
            halton(jitter_base + t + 1, 2) - 0.5,
            halton(jitter_base + t + 1, 3) - 0.5,
        );
        if let Some((id, solo_id, solo, _, start, vel)) = &mut slide {
            let at = *start + *vel * t as f32;
            scene.arena.get_mut(*id).unwrap().position = at;
            solo.arena.get_mut(*solo_id).unwrap().position = at;
        }
        raw.renderer().set_jitter_override(Some(j));
        raw.render(&mut scene, &cam);
        let color = raw.read_rgba();
        let depth = read_depth(&mut raw, size, size);
        let (inv_vp, prev_vp) = raw.renderer().reprojection();
        let mask = slide.as_mut().map(|(_, _, solo, solo_hr, _, vel)| {
            (object_mask(solo_hr, solo, &cam, j, &depth, size), *vel)
        });
        let moved = mask.as_ref().map(|(m, v)| (m.as_slice(), *v));
        let (mut mx, mut my, dist_plane) = motion(
            &depth,
            (size, size),
            j,
            &inv_vp,
            &prev_vp,
            cam.position,
            d,
            moved,
        );
        if t == 0 {
            mx.iter_mut().chain(my.iter_mut()).for_each(|v| *v = 0.0);
        }
        let truth = reference.render_antialiased(&mut scene, &cam);
        let n = (size * size) as usize;
        for p in split_rgb(&color) {
            w.plane(&p);
        }
        w.plane(&dist_plane);
        w.plane(&mx);
        w.plane(&my);
        w.plane(&vec![j.0; n]);
        w.plane(&vec![j.1; n]);
        for p in split_rgb(&truth) {
            w.plane(&p);
        }
    }
    w.count += 1;
    true
}

fn main() {
    let size = env_or("SIZE", 128);
    let frames = env_or("FRAMES", 16);
    let seqs = env_or("SEQS", 2);
    let procedural_count = env_or("PROCEDURAL", 24);
    let assets = PathBuf::from(std::env::var("ASSETS").unwrap_or_else(|_| "/Users/Shared".into()));
    let out = PathBuf::from(std::env::var("OUT").unwrap_or_else(|_| "out/aa_dataset".into()));
    std::fs::create_dir_all(&out).expect("output directory");

    let Ok(mut probe) = HeadlessRenderer::builder().size(64, 64).build() else {
        eprintln!("no GPU adapter; nothing to render");
        return;
    };
    check_jitter_convention(&mut probe, 64);
    check_motion_vectors(128);
    eprintln!("jitter and depth conventions hold");

    let glb = |dir: &str| {
        let mut v = Vec::new();
        find(&assets.join(dir), "glb", &mut v);
        v.sort();
        v.into_iter().map(Source::Gltf).collect::<Vec<_>>()
    };
    let mut stl = Vec::new();
    find(&assets.join("OCCT"), "stl", &mut stl);
    stl.sort();
    let mut train: Vec<Source> = (0..procedural_count).map(Source::Procedural).collect();
    train.extend(glb("loaders.gl"));
    let gallery_like = env_or("GALLERY_LIKE", 24);
    let all = [
        ("train", train),
        ("val", glb("luma.gl")),
        (
            "valg",
            (1000..1000 + gallery_like)
                .map(Source::GalleryLike)
                .collect(),
        ),
        ("test", stl.into_iter().map(Source::Stl).collect()),
    ];
    // `SPLITS=train,valg` writes only those.
    let wanted = std::env::var("SPLITS").ok();
    let splits: Vec<(&str, Vec<Source>)> = all
        .into_iter()
        .filter(|(n, _)| {
            wanted
                .as_ref()
                .is_none_or(|w| w.split(',').any(|x| x == *n))
        })
        .collect();

    let mut rng = Rng(0x1234_5678_9abc_def1);
    for (name, sources) in splits {
        let mut w = Writer::create(out.join(format!("{name}.bin")), size, frames);
        let (mut skipped, t) = (0, std::time::Instant::now());
        for source in &sources {
            for _ in 0..seqs {
                if !sequence(&mut w, source, &mut rng, size, frames) {
                    skipped += 1;
                    break;
                }
            }
        }
        let (path, count) = w.finish();
        eprintln!(
            "{name}: {count} sequences from {} sources ({skipped} would not load) in {:.0} s -> {}",
            sources.len(),
            t.elapsed().as_secs_f64(),
            path.display()
        );
    }
}
