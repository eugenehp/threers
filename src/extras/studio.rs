//! A product photographer's studio, as scene objects: a seamless sweep to
//! stand the product on, softboxes and strip lights, the standard rigs that
//! place them, and the black flags and white cards that shape what they do.
//!
//! The lights are [`RectAreaLight`](crate::lights::RectAreaLight)s, aimed with
//! [`Object3D::look_at`](crate::Object3D::look_at), so the raster renderers draw the studio too; the
//! path tracer adds what a studio is for — the softboxes seen in chrome and
//! glass, flags that cut a reflection without showing in the frame, a sweep
//! that is a shadow catcher. Each object is named (`"key"`, `"fill"`,
//! `"rim"`, …), so [`RaytraceSettings::light_groups`](crate::raytrace::RaytraceSettings)
//! can rebalance the rig after the render.
//!
//! ```no_run
//! use threers::extras::studio::{self, Cyclorama, Rig};
//! # use threers::prelude::*;
//! let mut scene = Scene::new();
//! scene.add(studio::cyclorama(Cyclorama::default(), Color::new(0.75, 0.75, 0.78)));
//! for light in Rig::three_point(Vector3::new(0.0, 0.15, 0.0), 1.2, 0.8).lights() {
//!     scene.add(light);
//! }
//! ```

use std::f32::consts::{FRAC_PI_2, PI};

use crate::cameras::{Camera, PerspectiveCamera};
use crate::core::{
    BufferAttribute, BufferGeometry, Mesh, Object3D, ObjectId, PathTraceOptions, Raycaster,
};
use crate::lights::RectAreaLight;
use crate::materials::{Material, StandardMaterial};
use crate::math::{Color, Vector2, Vector3};
use crate::scene::Scene;
use crate::textures::procedural::{softbox_gradient, SoftboxFalloff};

/// The shape of a cyclorama: a floor that curves up into a back wall with no
/// edge between them, so the backdrop has no horizon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cyclorama {
    /// Across, along x.
    pub width: f32,
    /// Front to back of the floor, along z, the curve included. The front
    /// edge is at `+depth / 2`, the wall at `−depth / 2`.
    pub depth: f32,
    /// The wall's height, the curve included.
    pub height: f32,
    /// The radius of the cove between floor and wall.
    pub radius: f32,
    /// Segments round the cove.
    pub segments: usize,
}

impl Default for Cyclorama {
    /// A tabletop sweep, in metres: 4 wide, 3 deep, 2.5 high, a 1 m cove.
    fn default() -> Self {
        Self {
            width: 4.0,
            depth: 3.0,
            height: 2.5,
            radius: 1.0,
            segments: 24,
        }
    }
}

/// The sweep's surface, facing in: up on the floor, forward (+z) on the wall,
/// with the floor at y = 0. UV u runs across, v from the front edge up to the
/// top of the wall by distance, so a texture on it does not stretch round the
/// cove.
pub fn cyclorama_geometry(c: Cyclorama) -> BufferGeometry {
    let radius = c.radius.clamp(1e-4, c.height.min(c.depth).max(1e-4));
    let back = -c.depth * 0.5;
    // The profile, in (z, y), with its inward normal.
    let mut profile: Vec<((f32, f32), (f32, f32))> = vec![((c.depth * 0.5, 0.0), (0.0, 1.0))];
    let segments = c.segments.max(2);
    for i in 0..=segments {
        let t = i as f32 / segments as f32 * FRAC_PI_2;
        let (s, k) = t.sin_cos();
        profile.push(((back + radius - radius * s, radius - radius * k), (s, k)));
    }
    if c.height > radius {
        profile.push(((back, c.height), (1.0, 0.0)));
    }
    let mut along = vec![0.0f32; profile.len()];
    for i in 1..profile.len() {
        let (a, b) = (profile[i - 1].0, profile[i].0);
        along[i] = along[i - 1] + ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    }
    let total = along.last().copied().unwrap_or(1.0).max(1e-6);
    let (mut pos, mut nor, mut uv) = (Vec::new(), Vec::new(), Vec::new());
    for (k, ((z, y), (nz, ny))) in profile.iter().enumerate() {
        for side in [-0.5f32, 0.5] {
            pos.extend_from_slice(&[side * c.width, *y, *z]);
            nor.extend_from_slice(&[0.0, *ny, *nz]);
            uv.extend_from_slice(&[side + 0.5, along[k] / total]);
        }
    }
    let mut index = Vec::new();
    for i in 0..profile.len() as u32 - 1 {
        let (l0, r0, l1, r1) = (2 * i, 2 * i + 1, 2 * i + 2, 2 * i + 3);
        index.extend_from_slice(&[l0, r0, r1, l0, r1, l1]);
    }
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(pos, 3));
    g.set_attribute("normal", BufferAttribute::new(nor, 3));
    g.set_attribute("uv", BufferAttribute::new(uv, 2));
    g.set_index(index);
    g
}

/// A cyclorama of matte `color`, named `"cyclorama"`. Keep the colour off
/// pure white — 0.8 at most — or it reads as a lamp rather than paper.
pub fn cyclorama(c: Cyclorama, color: Color) -> Object3D {
    let m = StandardMaterial::new(color).with_roughness(0.9);
    let mut o = Object3D::mesh(Mesh::new(cyclorama_geometry(c), Material::Standard(m)));
    o.name = "cyclorama".into();
    o
}

/// A softbox: a `width × height` panel whose light falls from its centre to
/// about a third at its rim, as through diffusion fabric. `radiance` is its
/// centre's.
pub fn softbox(width: f32, height: f32, radiance: f32) -> RectAreaLight {
    RectAreaLight::new(Color::WHITE, radiance, width, height)
        .with_map(softbox_gradient(128, SoftboxFalloff::default()))
}

/// A strip light: long and narrow, `length` along its local y, falling off
/// along its length from full at one end to a fifth at the other — the
/// graded highlight down a bottle.
pub fn strip_light(length: f32, width: f32, radiance: f32) -> RectAreaLight {
    RectAreaLight::new(Color::WHITE, radiance, width, length).with_map(softbox_gradient(
        128,
        SoftboxFalloff::Linear {
            start: 1.0,
            end: 0.2,
        },
    ))
}

/// `light` at `position`, facing `target`, named `name`.
pub fn place(light: RectAreaLight, name: &str, position: Vector3, target: Vector3) -> Object3D {
    let mut o = Object3D::light(light);
    o.name = name.into();
    o.position = position;
    o.look_at(target);
    o
}

/// A black flag: a matte black card that cuts light and reflections. Hidden
/// from the camera, so it can stand in the frame's edge; it still shadows
/// and shows in reflections, which is what it is for — a dark line down a
/// bottle's side to define its edge.
pub fn flag(width: f32, height: f32) -> Object3D {
    card("flag", width, height, Color::new(0.01, 0.01, 0.01))
}

/// A white bounce card: fills the shadow side with light reflected off it.
/// Hidden from the camera.
pub fn bounce_card(width: f32, height: f32) -> Object3D {
    card("bounce", width, height, Color::new(0.8, 0.8, 0.8))
}

fn card(name: &str, width: f32, height: f32, color: Color) -> Object3D {
    let m = StandardMaterial::new(color).with_roughness(1.0);
    let mut o = Object3D::mesh(Mesh::new(
        crate::geometries::PlaneGeometry::new(width, height),
        Material::Standard(m),
    ));
    o.name = name.into();
    o.path_trace = Some(Box::new(PathTraceOptions::hidden_from_camera()));
    o
}

/// The ColorChecker Classic's 24 patches, as X-Rite publishes them in sRGB
/// (8-bit, D65), row by row from dark skin to black.
pub const COLOR_CHECKER_SRGB: [[u8; 3]; 24] = [
    [115, 82, 68],
    [194, 150, 130],
    [98, 122, 157],
    [87, 108, 67],
    [133, 128, 177],
    [103, 189, 170],
    [214, 126, 44],
    [80, 91, 166],
    [193, 90, 99],
    [94, 60, 108],
    [157, 188, 64],
    [224, 163, 46],
    [56, 61, 150],
    [70, 148, 73],
    [175, 54, 60],
    [231, 199, 31],
    [187, 86, 149],
    [8, 133, 161],
    [243, 243, 242],
    [200, 200, 200],
    [160, 160, 160],
    [122, 122, 121],
    [85, 85, 85],
    [52, 52, 52],
];

/// The look-dev references a studio puts in frame to check its light and
/// materials: an 18 % grey ball (what the light does), a chrome ball (where
/// it comes from) and a ColorChecker (whether the colour is right), `size`
/// across each, in a row from `at` along +x. Named `"grey_ball"`,
/// `"chrome_ball"` and `"color_checker"`; render a frame with them, then
/// hide them.
pub fn reference_set(at: Vector3, size: f32) -> Vec<Object3D> {
    let r = size * 0.5;
    let ball = |name: &str, m: StandardMaterial, x: f32| {
        let mut o = Object3D::mesh(Mesh::new(
            crate::geometries::SphereGeometry::new(r, 64, 32),
            Material::Standard(m),
        ));
        o.name = name.into();
        o.position = at + Vector3::new(x, r, 0.0);
        o
    };
    let grey = ball(
        "grey_ball",
        StandardMaterial::new(Color::new(0.18, 0.18, 0.18)).with_roughness(1.0),
        0.0,
    );
    let chrome = ball(
        "chrome_ball",
        StandardMaterial::new(Color::new(0.95, 0.95, 0.95))
            .with_metalness(1.0)
            .with_roughness(0.02),
        size * 1.3,
    );
    // The chart: 6 × 4 patches with black gaps, standing on its edge.
    let (cols, rows, cell) = (6usize, 4usize, 64usize);
    let (tw, th) = (cols * cell, rows * cell);
    let mut data = vec![0u8; tw * th * 4];
    for y in 0..th {
        for x in 0..tw {
            let (cx, cy) = (x % cell, y % cell);
            let gap = cx < 6 || cy < 6 || cx >= cell - 6 || cy >= cell - 6;
            // Row 0 of the image is the chart's bottom (v = 0): patches go
            // from the top row down, as printed.
            let patch = (rows - 1 - y / cell) * cols + x / cell;
            let c = if gap {
                [20, 20, 20]
            } else {
                COLOR_CHECKER_SRGB[patch]
            };
            data[(y * tw + x) * 4..][..4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    let mut tex = crate::textures::Texture::new(
        tw as u32,
        th as u32,
        crate::textures::TextureFormat::Rgba8UnormSrgb,
        data,
    );
    tex.flip_y = false;
    let chart_w = size * 1.5;
    let m = StandardMaterial::new(Color::WHITE)
        .with_roughness(0.9)
        .with_map(std::sync::Arc::new(tex));
    let mut chart = Object3D::mesh(Mesh::new(
        crate::geometries::PlaneGeometry::new(chart_w, chart_w * 4.0 / 6.0),
        Material::Standard(m),
    ));
    chart.name = "color_checker".into();
    chart.position = at + Vector3::new(size * 1.3 * 2.0 + chart_w * 0.5, chart_w * 2.0 / 6.0, 0.0);
    vec![grey, chrome, chart]
}

/// Dust in the air, for a beam of light to catch: `count` motes, tiny
/// pale spheres scattered through the box `min`–`max`, radii in `radius`
/// (world units), seeded. One instanced mesh; lit only where a light
/// reaches them, so a hard spot or a gobo through them makes the beam
/// visible. Pair with a thin [`Scene::medium`](crate::Scene) for the haze
/// between them.
pub fn dust_motes(
    min: Vector3,
    max: Vector3,
    count: usize,
    radius: (f32, f32),
    seed: u64,
) -> Object3D {
    let geometry = crate::geometries::SphereGeometry::new(1.0, 8, 6);
    let m = StandardMaterial::new(Color::new(0.85, 0.82, 0.78)).with_roughness(1.0);
    let mut mesh = crate::core::InstancedMesh::from_arc(
        std::sync::Arc::new(geometry),
        std::sync::Arc::new(Material::Standard(m)),
        count,
    );
    let mut state = seed ^ 0x2545_f491_4f6c_dd1d;
    let mut next = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    };
    for i in 0..count {
        let p = Vector3::new(
            min.x + (max.x - min.x) * next(),
            min.y + (max.y - min.y) * next(),
            min.z + (max.z - min.z) * next(),
        );
        // Mostly the smallest: a mote's size falls off steeply.
        let r = radius.0 + (radius.1 - radius.0) * next().powi(3);
        mesh.set_matrix_at(
            i,
            crate::math::Matrix4::translation(p)
                .multiply(&crate::math::Matrix4::scale(Vector3::new(r, r, r))),
        );
    }
    let mut o = Object3D::instanced_mesh(mesh);
    o.name = "dust".into();
    o
}

/// CIE L*a*b* (D65) of an 8-bit sRGB colour.
pub fn lab_from_srgb8(c: [u8; 3]) -> [f32; 3] {
    let lin = c.map(|v| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    let x = 0.412_456_4 * lin[0] + 0.357_576_1 * lin[1] + 0.180_437_5 * lin[2];
    let y = 0.212_672_9 * lin[0] + 0.715_152_2 * lin[1] + 0.072_175 * lin[2];
    let z = 0.019_333_9 * lin[0] + 0.119_192 * lin[1] + 0.950_304_1 * lin[2];
    let f = |t: f32| {
        if t > 216.0 / 24389.0 {
            t.cbrt()
        } else {
            (24389.0 / 27.0 * t + 16.0) / 116.0
        }
    };
    let (fx, fy, fz) = (f(x / 0.950_47), f(y), f(z / 1.088_83));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// CIEDE2000 colour difference between two L*a*b* colours: about 1 is the
/// smallest difference most people see side by side; brand guides usually
/// allow 2–3.
pub fn delta_e_2000(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (l1, a1, b1) = (a[0] as f64, a[1] as f64, a[2] as f64);
    let (l2, a2, b2) = (b[0] as f64, b[1] as f64, b[2] as f64);
    let c1 = (a1 * a1 + b1 * b1).sqrt();
    let c2 = (a2 * a2 + b2 * b2).sqrt();
    let cm = (c1 + c2) / 2.0;
    let g = 0.5 * (1.0 - (cm.powi(7) / (cm.powi(7) + 25f64.powi(7))).sqrt());
    let (a1p, a2p) = ((1.0 + g) * a1, (1.0 + g) * a2);
    let (c1p, c2p) = ((a1p * a1p + b1 * b1).sqrt(), (a2p * a2p + b2 * b2).sqrt());
    let hue = |b: f64, a: f64| {
        if b == 0.0 && a == 0.0 {
            0.0
        } else {
            b.atan2(a).to_degrees().rem_euclid(360.0)
        }
    };
    let (h1p, h2p) = (hue(b1, a1p), hue(b2, a2p));
    let dl = l2 - l1;
    let dc = c2p - c1p;
    let dh = if c1p * c2p == 0.0 {
        0.0
    } else if (h2p - h1p).abs() <= 180.0 {
        h2p - h1p
    } else if h2p - h1p > 180.0 {
        h2p - h1p - 360.0
    } else {
        h2p - h1p + 360.0
    };
    let dhh = 2.0 * (c1p * c2p).sqrt() * (dh.to_radians() / 2.0).sin();
    let lm = (l1 + l2) / 2.0;
    let cmp = (c1p + c2p) / 2.0;
    let hm = if c1p * c2p == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() <= 180.0 {
        (h1p + h2p) / 2.0
    } else if h1p + h2p < 360.0 {
        (h1p + h2p + 360.0) / 2.0
    } else {
        (h1p + h2p - 360.0) / 2.0
    };
    let t = 1.0 - 0.17 * (hm - 30.0).to_radians().cos()
        + 0.24 * (2.0 * hm).to_radians().cos()
        + 0.32 * (3.0 * hm + 6.0).to_radians().cos()
        - 0.20 * (4.0 * hm - 63.0).to_radians().cos();
    let dtheta = 30.0 * (-((hm - 275.0) / 25.0).powi(2)).exp();
    let rc = 2.0 * (cmp.powi(7) / (cmp.powi(7) + 25f64.powi(7))).sqrt();
    let sl = 1.0 + 0.015 * (lm - 50.0).powi(2) / (20.0 + (lm - 50.0).powi(2)).sqrt();
    let sc = 1.0 + 0.045 * cmp;
    let sh = 1.0 + 0.015 * cmp * t;
    let rt = -(2.0 * dtheta).to_radians().sin() * rc;
    ((dl / sl).powi(2) + (dc / sc).powi(2) + (dhh / sh).powi(2) + rt * (dc / sc) * (dhh / sh))
        .sqrt() as f32
}

/// How far each rendered ColorChecker patch is from X-Rite's value, ΔE₀₀:
/// `patches` the 24 colours as rendered (sRGB bytes, read from the frame at
/// each patch's centre), in [`COLOR_CHECKER_SRGB`]'s order. The mean, and
/// each patch's.
pub fn checker_delta_e(patches: &[[u8; 3]; 24]) -> (f32, [f32; 24]) {
    let mut each = [0.0f32; 24];
    for (k, d) in each.iter_mut().enumerate() {
        *d = delta_e_2000(
            lab_from_srgb8(COLOR_CHECKER_SRGB[k]),
            lab_from_srgb8(patches[k]),
        );
    }
    (each.iter().sum::<f32>() / 24.0, each)
}

/// A set of lights placed round a subject.
#[derive(Debug, Clone)]
pub struct Rig {
    pub lights: Vec<Object3D>,
}

impl Rig {
    /// The lights, to add to a scene.
    pub fn lights(self) -> Vec<Object3D> {
        self.lights
    }

    /// Key, fill and rim, at `distance` from `subject`, each panel's
    /// radiance chosen so that a white matte surface facing the key reads
    /// `key` (about 0.8 is a good exposure): a large softbox 45° to the
    /// left and 35° up; a fill opposite at a quarter of that; a rim behind
    /// and above, brighter, to separate the subject from the backdrop. Named
    /// `"key"`, `"fill"` and `"rim"`.
    pub fn three_point(subject: Vector3, distance: f32, key: f32) -> Self {
        let at = |azimuth: f32, elevation: f32, d: f32| {
            let (sa, ca) = azimuth.to_radians().sin_cos();
            let (se, ce) = elevation.to_radians().sin_cos();
            subject + Vector3::new(sa * ce, se, ca * ce) * d
        };
        let key_size = distance * 0.7;
        let fill_size = distance * 0.9;
        let rim_size = distance * 0.4;
        Self {
            lights: vec![
                place(
                    softbox(
                        key_size,
                        key_size,
                        panel_radiance(key, key_size, key_size, distance),
                    ),
                    "key",
                    at(-45.0, 35.0, distance),
                    subject,
                ),
                place(
                    softbox(
                        fill_size,
                        fill_size,
                        panel_radiance(key * 0.25, fill_size, fill_size, distance),
                    ),
                    "fill",
                    at(50.0, 15.0, distance),
                    subject,
                ),
                place(
                    strip_light(
                        rim_size * 2.0,
                        rim_size * 0.5,
                        panel_radiance(key * 1.5, rim_size * 0.5, rim_size * 2.0, distance),
                    ),
                    "rim",
                    at(160.0, 40.0, distance),
                    subject,
                ),
            ],
        }
    }

    /// The bottle and glass rig: two tall strip lights either side and a
    /// little behind, whose reflections run down the subject's edges, and a
    /// softbox above. `height` is the subject's height (the strips are twice
    /// it); `key` as for [`Self::three_point`]. Named `"strip_left"`,
    /// `"strip_right"` and `"top"`.
    pub fn bottle(subject: Vector3, distance: f32, height: f32, key: f32) -> Self {
        let length = height * 2.0;
        let width = height * 0.35;
        let centre = subject + Vector3::new(0.0, height * 0.5, 0.0);
        let side = |angle: f32| {
            let (s, c) = angle.to_radians().sin_cos();
            centre + Vector3::new(s, 0.0, c) * distance
        };
        let strip_radiance = panel_radiance(key, width, length, distance);
        let top_size = distance * 0.8;
        Self {
            lights: vec![
                place(
                    strip_light(length, width, strip_radiance),
                    "strip_left",
                    side(-110.0),
                    centre,
                ),
                place(
                    strip_light(length, width, strip_radiance),
                    "strip_right",
                    side(110.0),
                    centre,
                ),
                place(
                    softbox(
                        top_size,
                        top_size,
                        panel_radiance(key * 0.5, top_size, top_size, distance),
                    ),
                    "top",
                    subject + Vector3::new(0.0, height + distance, 0.0),
                    centre,
                ),
            ],
        }
    }
}

impl Rig {
    /// Beauty and cosmetics — the clamshell: a large softbox above and in
    /// front, angled down, and a white fill below it angled up, so the light
    /// wraps the product without a hard shadow; two thin strips behind for
    /// the edges. Named `"clam_top"`, `"clam_bottom"`, `"edge_left"`,
    /// `"edge_right"`.
    pub fn cosmetics(subject: Vector3, distance: f32, height: f32, key: f32) -> Self {
        let centre = subject + Vector3::new(0.0, height * 0.5, 0.0);
        let top = distance * 0.9;
        let strip = (height * 1.6, height * 0.2);
        let edge =
            |x: f32| centre + Vector3::new(x * distance * 0.8, height * 0.1, -distance * 0.7);
        Self {
            lights: vec![
                place(
                    softbox(
                        top,
                        top * 0.7,
                        panel_radiance(key, top, top * 0.7, distance),
                    ),
                    "clam_top",
                    centre + Vector3::new(0.0, distance * 0.6, distance * 0.8),
                    centre,
                ),
                place(
                    softbox(
                        top,
                        top * 0.4,
                        panel_radiance(key * 0.4, top, top * 0.4, distance),
                    ),
                    "clam_bottom",
                    centre + Vector3::new(0.0, -distance * 0.35, distance * 0.9),
                    centre,
                ),
                place(
                    strip_light(
                        strip.0,
                        strip.1,
                        panel_radiance(key * 1.2, strip.1, strip.0, distance),
                    ),
                    "edge_left",
                    edge(-1.0),
                    centre,
                ),
                place(
                    strip_light(
                        strip.0,
                        strip.1,
                        panel_radiance(key * 1.2, strip.1, strip.0, distance),
                    ),
                    "edge_right",
                    edge(1.0),
                    centre,
                ),
            ],
        }
    }

    /// Electronics — dark and graphic: one very large softbox overhead for
    /// a long, even reflection across glass and glossy panels, and two
    /// narrow strips grazing the sides from behind, which draw a thin bright
    /// line along each chamfer. Named `"overhead"`, `"graze_left"`,
    /// `"graze_right"`.
    pub fn electronics(subject: Vector3, distance: f32, key: f32) -> Self {
        let big = distance * 1.6;
        let length = distance * 1.2;
        let width = distance * 0.06;
        let graze = |x: f32| subject + Vector3::new(x * distance, distance * 0.15, -distance * 0.5);
        Self {
            lights: vec![
                place(
                    softbox(big, big, panel_radiance(key, big, big, distance)),
                    "overhead",
                    subject + Vector3::new(0.0, distance, distance * 0.2),
                    subject,
                ),
                place(
                    strip_light(
                        length,
                        width,
                        panel_radiance(key * 2.0, width, length, distance),
                    ),
                    "graze_left",
                    graze(-1.0),
                    subject,
                ),
                place(
                    strip_light(
                        length,
                        width,
                        panel_radiance(key * 2.0, width, length, distance),
                    ),
                    "graze_right",
                    graze(1.0),
                    subject,
                ),
            ],
        }
    }

    /// Jewellery — sparkle needs many small sources: `count` small discs
    /// in a ring above the piece, each a separate glint in every facet, over
    /// one large soft panel for the metal's body. Use it with dispersion on
    /// the stones. Named `"dome"` and `"spark_0"`…
    pub fn jewellery(subject: Vector3, distance: f32, count: usize, key: f32) -> Self {
        let big = distance * 1.2;
        let mut lights = vec![place(
            softbox(big, big, panel_radiance(key * 0.6, big, big, distance)),
            "dome",
            subject + Vector3::new(0.0, distance, 0.0),
            subject,
        )];
        let small = distance * 0.05;
        for k in 0..count {
            let a = k as f32 / count.max(1) as f32 * 2.0 * PI;
            let elevation = if k % 2 == 0 { 0.55f32 } else { 0.9 };
            let (se, ce) = elevation.sin_cos();
            let p = subject + Vector3::new(a.sin() * ce, se, a.cos() * ce) * distance;
            let disc = RectAreaLight::ellipse(
                Color::WHITE,
                panel_radiance(key * 0.5, small, small, distance),
                small,
                small,
            );
            lights.push(place(disc, &format!("spark_{k}"), p, subject));
        }
        Self { lights }
    }
}

/// The radiance a `w × h` panel at `distance` needs for a white matte
/// surface facing it to read `exitant`: the panel subtends about `w·h / d²`,
/// so it delivers that times its radiance in irradiance, of which a white
/// Lambertian sends back 1/π. Close panels are larger than this assumes and
/// come out a little dim; it is a starting exposure, not a light meter.
pub fn panel_radiance(exitant: f32, w: f32, h: f32, distance: f32) -> f32 {
    let solid_angle = (w * h / (distance * distance)).min(2.0 * PI);
    exitant * PI / solid_angle.max(1e-6)
}

/// Where a light goes to put a highlight on a spot of the product
/// ([`place_highlight`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Highlight {
    /// The spot on the surface.
    pub point: Vector3,
    /// The surface's normal there, towards the camera's side.
    pub normal: Vector3,
    /// Where the light stands.
    pub position: Vector3,
    /// What it faces: the spot.
    pub target: Vector3,
}

/// HDR Light Studio's way of lighting: say where the highlight should be,
/// and the light goes where it has to. `ndc` is the spot in the camera's
/// view (−1..1 across and up, as the camera's own coordinates); the light is
/// put `distance` from the surface along the mirror direction of the view
/// there — so its reflection, in anything glossy, lands on that spot. `None`
/// when nothing is under it.
pub fn place_highlight(
    scene: &mut Scene,
    camera: &dyn Camera,
    ndc: Vector2,
    distance: f32,
) -> Option<Highlight> {
    scene.update_world();
    let mut ray = Raycaster::new(
        Vector3::ZERO,
        Vector3::new(0.0, 0.0, -1.0),
        0.0,
        f32::INFINITY,
    );
    ray.set_from_camera(ndc, camera);
    let hit = ray
        .intersect_object(&scene.arena, scene.root, true)
        .into_iter()
        .find(|h| h.face.is_some())?;
    let world = scene.arena.get(hit.object)?.matrix_world;
    let local = hit.normal.unwrap_or(hit.face?.normal);
    // Normals go by the inverse transpose.
    let inv = world.invert().elements;
    let mut n = Vector3::new(
        inv[0] * local.x + inv[1] * local.y + inv[2] * local.z,
        inv[4] * local.x + inv[5] * local.y + inv[6] * local.z,
        inv[8] * local.x + inv[9] * local.y + inv[10] * local.z,
    )
    .normalize();
    let to_eye = (camera.position() - hit.point).normalize();
    if n.dot(to_eye) < 0.0 {
        n = -n;
    }
    let mirror = n * (2.0 * n.dot(to_eye)) - to_eye;
    Some(Highlight {
        point: hit.point,
        normal: n,
        position: hit.point + mirror * distance,
        target: hit.point,
    })
}

/// [`place_highlight`], and move light object `light` there, facing the
/// spot. False when nothing is under `ndc`.
pub fn aim_highlight(
    scene: &mut Scene,
    light: ObjectId,
    camera: &dyn Camera,
    ndc: Vector2,
    distance: f32,
) -> bool {
    let Some(h) = place_highlight(scene, camera, ndc, distance) else {
        return false;
    };
    let Some(o) = scene.arena.get_mut(light) else {
        return false;
    };
    o.position = h.position;
    o.look_at(h.target);
    true
}

/// The deliverable shapes a product shot is cut to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AspectRatio {
    /// 1:1, the marketplace tile.
    Square,
    /// 4:5, the portrait feed post.
    Portrait,
    /// 16:9, the banner and the video.
    Landscape,
    /// 9:16, the story.
    Story,
}

impl AspectRatio {
    pub const ALL: [AspectRatio; 4] = [
        AspectRatio::Square,
        AspectRatio::Portrait,
        AspectRatio::Landscape,
        AspectRatio::Story,
    ];

    /// Width over height.
    pub fn value(self) -> f32 {
        match self {
            AspectRatio::Square => 1.0,
            AspectRatio::Portrait => 0.8,
            AspectRatio::Landscape => 16.0 / 9.0,
            AspectRatio::Story => 9.0 / 16.0,
        }
    }

    /// A frame of this shape with `long` pixels on its longer side.
    pub fn size(self, long: u32) -> (u32, u32) {
        let a = self.value();
        if a >= 1.0 {
            (long, ((long as f32 / a).round() as u32).max(1))
        } else {
            (((long as f32 * a).round() as u32).max(1), long)
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            AspectRatio::Square => "1x1",
            AspectRatio::Portrait => "4x5",
            AspectRatio::Landscape => "16x9",
            AspectRatio::Story => "9x16",
        }
    }
}

/// `camera` re-framed for `aspect` without losing any of what it showed:
/// a narrower frame widens the vertical field so the width it saw still
/// fits, a wider one keeps the height. Framed for one shape, the product
/// stays whole in every other.
pub fn frame_for_aspect(camera: &PerspectiveCamera, aspect: f32) -> PerspectiveCamera {
    let mut c = camera.clone();
    if aspect < camera.aspect {
        let half = (camera.fov * 0.5).tan() * camera.aspect / aspect;
        c.fov = 2.0 * half.atan();
    }
    c.aspect = aspect;
    c
}

/// A turntable: `frames` cameras orbiting `centre` about the vertical,
/// starting from `camera`'s place and keeping its height, distance, lens and
/// where it aims relative to the centre — the 360° spin of a product page.
pub fn turntable(
    camera: &PerspectiveCamera,
    centre: Vector3,
    frames: usize,
) -> Vec<PerspectiveCamera> {
    let frames = frames.max(1);
    (0..frames)
        .map(|k| {
            let a = k as f32 / frames as f32 * 2.0 * PI;
            let (s, c) = a.sin_cos();
            let turn = |v: Vector3| {
                let d = v - centre;
                centre + Vector3::new(d.x * c + d.z * s, d.y, -d.x * s + d.z * c)
            };
            let mut cam = camera.clone();
            cam.position = turn(camera.position);
            cam.target = turn(camera.target);
            cam
        })
        .collect()
}

/// Give every object named `name` (a mesh) `material` — the usual way a
/// colourway variant changes a product.
pub fn replace_material(scene: &mut Scene, name: &str, material: Material) -> usize {
    let material = std::sync::Arc::new(material);
    let mut ids: Vec<ObjectId> = Vec::new();
    scene.arena.traverse(scene.root, &mut |id, o| {
        if o.name == name {
            ids.push(id);
        }
    });
    let mut n = 0;
    for id in ids {
        if let Some(o) = scene.arena.get_mut(id)
            && let crate::core::ObjectKind::Mesh(m) = &mut o.kind
        {
            m.material = material.clone();
            m.materials.clear();
            n += 1;
        }
    }
    n
}

/// A variant of the product: a name, and what it changes in the scene.
pub struct Variant<'a> {
    pub name: String,
    pub apply: Box<dyn Fn(&mut Scene) + 'a>,
}

/// One framing to deliver: a name, a camera and a size.
#[derive(Debug, Clone)]
pub struct Shot {
    pub name: String,
    pub camera: PerspectiveCamera,
    pub width: u32,
    pub height: u32,
}

impl Shot {
    /// `camera` cut to every [`AspectRatio`], `long` pixels on the longer
    /// side, named by `name` and the ratio.
    pub fn every_aspect(name: &str, camera: &PerspectiveCamera, long: u32) -> Vec<Shot> {
        AspectRatio::ALL
            .iter()
            .map(|&a| {
                let (width, height) = a.size(long);
                Shot {
                    name: format!("{name}_{}", a.name()),
                    camera: frame_for_aspect(camera, width as f32 / height as f32),
                    width,
                    height,
                }
            })
            .collect()
    }
}

/// Every variant through every shot: each variant applied to a fresh scene
/// from `build`, each shot path traced with `settings`, the frame handed to
/// `deliver` with the variant's and the shot's names. The framing is the
/// shots' alone, so every colourway lines up with every other.
#[cfg(feature = "raytrace")]
pub fn render_batch(
    build: impl Fn() -> Scene,
    variants: &[Variant],
    shots: &[Shot],
    settings: &crate::raytrace::RaytraceSettings,
    mut deliver: impl FnMut(&str, &Shot, &[u8]),
) {
    let mut renderer = crate::raytrace::RaytraceRenderer::new(1, 1);
    renderer.set_settings(settings.clone());
    for v in variants {
        let mut scene = build();
        (v.apply)(&mut scene);
        for shot in shots {
            renderer.set_size(shot.width, shot.height);
            let rgba = renderer.render_to_rgba(&mut scene, &shot.camera);
            deliver(&v.name, shot, &rgba);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cyclorama_faces_in_and_has_no_edge() {
        let c = Cyclorama::default();
        let g = cyclorama_geometry(c);
        let pos = &g.get_attribute("position").unwrap().array;
        let idx = g.index.as_ref().unwrap();
        let p = |i: u32| {
            Vector3::new(
                pos[i as usize * 3],
                pos[i as usize * 3 + 1],
                pos[i as usize * 3 + 2],
            )
        };
        // Every triangle's winding faces the inside of the sweep: up, or
        // towards the front, never away.
        for t in idx.chunks(3) {
            let n = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            assert!(n.y > -1e-6 && n.z > -1e-6 && n.length() > 0.0, "{n:?}");
        }
        // Floor at y = 0 from the front edge, wall up to the height at the back.
        let ys: Vec<f32> = pos.chunks(3).map(|v| v[1]).collect();
        let zs: Vec<f32> = pos.chunks(3).map(|v| v[2]).collect();
        assert!((ys.iter().cloned().fold(f32::MIN, f32::max) - c.height).abs() < 1e-5);
        assert!((zs.iter().cloned().fold(f32::MIN, f32::max) - c.depth / 2.0).abs() < 1e-5);
        assert!((zs.iter().cloned().fold(f32::MAX, f32::min) + c.depth / 2.0).abs() < 1e-5);
        // The cove is smooth: neighbouring normals turn by one segment's angle.
        let nor = &g.get_attribute("normal").unwrap().array;
        for k in 0..(nor.len() / 6 - 1) {
            let a = Vector3::new(nor[k * 6], nor[k * 6 + 1], nor[k * 6 + 2]);
            let b = Vector3::new(nor[k * 6 + 6], nor[k * 6 + 7], nor[k * 6 + 8]);
            assert!(
                a.dot(b) > (FRAC_PI_2 / c.segments as f32 * 1.01).cos(),
                "{a:?} → {b:?}"
            );
        }
    }

    #[test]
    fn the_three_point_rig_aims_every_light_at_the_subject() {
        let subject = Vector3::new(0.0, 0.2, 0.0);
        let rig = Rig::three_point(subject, 1.5, 0.8);
        let names: Vec<&str> = rig.lights.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["key", "fill", "rim"]);
        for mut o in rig.lights {
            o.update_matrix();
            // A light emits along its local −Z.
            let e = &o.matrix.elements;
            let forward = Vector3::new(-e[8], -e[9], -e[10]).normalize();
            let to = (subject - o.position).normalize();
            assert!(
                forward.dot(to) > 0.999,
                "{} points {forward:?}, subject is {to:?}",
                o.name
            );
        }
    }

    #[test]
    fn a_placed_highlight_reflects_into_the_camera() {
        let mut scene = Scene::new();
        let ball = Object3D::mesh(Mesh::new(
            crate::geometries::SphereGeometry::new(1.0, 64, 32),
            Material::Standard(StandardMaterial::new(Color::WHITE)),
        ));
        scene.add(ball);
        let mut cam = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
        cam.position = Vector3::new(0.0, 0.0, 5.0);
        cam.look_at(Vector3::ZERO);
        let h =
            place_highlight(&mut scene, &cam, Vector2::new(0.15, 0.2), 2.0).expect("on the ball");
        // The light, the spot and the camera obey the law of reflection.
        let to_light = (h.position - h.point).normalize();
        let to_eye = (cam.position - h.point).normalize();
        assert!((to_light.dot(h.normal) - to_eye.dot(h.normal)).abs() < 1e-4);
        assert!(
            to_light.cross(to_eye).dot(h.normal).abs() < 1e-4,
            "out of the plane of incidence"
        );
        assert!(((h.position - h.point).length() - 2.0).abs() < 1e-4);
        // Up and right in the frame: up and right on the ball.
        assert!(h.point.x > 0.0 && h.point.y > 0.0 && (h.point.length() - 1.0).abs() < 0.01);
    }

    #[test]
    fn reframing_keeps_what_the_camera_saw() {
        let mut cam = PerspectiveCamera::new(30.0, 0.8, 0.1, 100.0);
        cam.position = Vector3::new(0.0, 0.0, 5.0);
        let tall = frame_for_aspect(&cam, 9.0 / 16.0);
        // The width seen is kept: tan(v/2)·aspect is the half width.
        let half_w = |c: &PerspectiveCamera| (c.fov * 0.5).tan() * c.aspect;
        assert!((half_w(&tall) - half_w(&cam)).abs() < 1e-5);
        let wide = frame_for_aspect(&cam, 16.0 / 9.0);
        assert_eq!(wide.fov, cam.fov);
        assert_eq!(AspectRatio::Story.size(1920), (1080, 1920));
        assert_eq!(AspectRatio::Portrait.size(1350), (1080, 1350));
    }

    #[test]
    fn a_turntable_orbits_at_the_same_distance_and_height() {
        let mut cam = PerspectiveCamera::new(30.0, 1.0, 0.1, 100.0);
        cam.position = Vector3::new(1.0, 0.5, 3.0);
        cam.look_at(Vector3::new(0.0, 0.2, 0.0));
        let frames = turntable(&cam, Vector3::ZERO, 8);
        assert_eq!(frames.len(), 8);
        for f in &frames {
            assert!((f.position.y - 0.5).abs() < 1e-6);
            assert!((f.position.length() - cam.position.length()).abs() < 1e-5);
            assert!((f.target - Vector3::new(0.0, 0.2, 0.0)).length() < 1e-5);
        }
        // Half way round: opposite the start.
        assert!((frames[4].position - Vector3::new(-1.0, 0.5, -3.0)).length() < 1e-4);
    }

    #[test]
    fn the_reference_set_stands_on_the_floor_in_a_row() {
        let set = reference_set(Vector3::ZERO, 0.1);
        let names: Vec<&str> = set.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["grey_ball", "chrome_ball", "color_checker"]);
        assert!((set[0].position.y - 0.05).abs() < 1e-6);
        assert!(set[0].position.x < set[1].position.x && set[1].position.x < set[2].position.x);
        // The patches read in order: the first is dark skin, the last black.
        assert_eq!(COLOR_CHECKER_SRGB[0], [115, 82, 68]);
        assert_eq!(COLOR_CHECKER_SRGB[23], [52, 52, 52]);
    }

    #[test]
    fn every_category_rig_faces_its_subject() {
        let subject = Vector3::new(0.1, 0.0, -0.2);
        for rig in [
            Rig::cosmetics(subject, 0.8, 0.15, 0.8),
            Rig::electronics(subject, 0.8, 0.8),
            Rig::jewellery(subject, 0.5, 12, 0.8),
        ] {
            assert!(rig.lights.len() >= 3);
            for mut o in rig.lights {
                o.update_matrix();
                let e = &o.matrix.elements;
                let forward = Vector3::new(-e[8], -e[9], -e[10]).normalize();
                // Each looks at the subject or at a point just above it.
                let to = (subject - o.position).normalize();
                assert!(forward.dot(to) > 0.95, "{} points away", o.name);
            }
        }
    }

    #[test]
    fn ciede2000_matches_sharma_s_test_data() {
        // Sharma, Wu and Dalal (2005), pairs 1, 7, 17 and 34 of their table.
        let cases = [
            ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
            ([50.0, 0.0, 0.0], [50.0, -1.0, 2.0], 2.3669),
            ([50.0, 2.5, 0.0], [73.0, 25.0, -18.0], 27.1492),
            (
                [22.7233, 20.0904, -46.694],
                [23.0331, 14.973, -42.5619],
                2.0373,
            ),
        ];
        for (a, b, want) in cases {
            let got = delta_e_2000(a, b);
            assert!(
                (got - want).abs() < 1e-3,
                "{a:?} {b:?}: {got} against {want}"
            );
        }
        assert_eq!(checker_delta_e(&COLOR_CHECKER_SRGB).0, 0.0);
        assert!((lab_from_srgb8([255, 255, 255])[0] - 100.0).abs() < 0.01);
    }

    #[test]
    fn panel_radiance_scales_with_distance_squared() {
        let near = panel_radiance(0.8, 1.0, 1.0, 1.0);
        let far = panel_radiance(0.8, 1.0, 1.0, 2.0);
        assert!((far / near - 4.0).abs() < 1e-4);
    }
}
