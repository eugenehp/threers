//! Ground truth for the occlusion tests, worked in double precision and by
//! a different route from the crate's: instead of projecting a volume to
//! the screen, a ray is sent back out through every pixel and intersected
//! with the volume in world space.
#![allow(dead_code)]

use threers_cull::DepthBuffer;
use threers_math::{Box3, Matrix4, Rng, Sphere, Vector3};

pub type M64 = [f64; 16];

pub fn m64(m: &Matrix4) -> M64 {
    m.elements.map(|v| v as f64)
}

/// A column-major matrix times a column vector.
pub fn apply(m: &M64, v: [f64; 4]) -> [f64; 4] {
    std::array::from_fn(|r| m[r] * v[0] + m[r + 4] * v[1] + m[r + 8] * v[2] + m[r + 12] * v[3])
}

/// Gauss–Jordan with partial pivoting.
pub fn invert(m: &M64) -> M64 {
    // Rows of [m | identity].
    let mut a = [[0.0f64; 8]; 4];
    for r in 0..4 {
        for c in 0..4 {
            a[r][c] = m[c * 4 + r];
        }
        a[r][4 + r] = 1.0;
    }
    for col in 0..4 {
        let pivot = (col..4)
            .max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))
            .unwrap();
        a.swap(col, pivot);
        let p = a[col][col];
        assert!(p != 0.0, "singular matrix in a test");
        for v in a[col].iter_mut() {
            *v /= p;
        }
        for r in 0..4 {
            if r != col {
                let f = a[r][col];
                let pivot_row = a[col];
                for (v, pv) in a[r].iter_mut().zip(pivot_row) {
                    *v -= f * pv;
                }
            }
        }
    }
    let mut out = [0.0; 16];
    for r in 0..4 {
        for c in 0..4 {
            out[c * 4 + r] = a[r][4 + c];
        }
    }
    out
}

/// World space to normalised device coordinates.
pub fn to_ndc(m: &M64, p: [f64; 3]) -> [f64; 3] {
    let c = apply(m, [p[0], p[1], p[2], 1.0]);
    [c[0] / c[3], c[1] / c[3], c[2] / c[3]]
}

#[derive(Debug, Clone, Copy)]
pub enum Volume {
    Box(Box3),
    Sphere(Sphere),
}

/// The part of the segment `o + t d`, t in 0..1, that is inside the volume.
fn inside(volume: &Volume, o: [f64; 3], d: [f64; 3]) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    match volume {
        Volume::Box(b) => {
            let lo = [b.min.x as f64, b.min.y as f64, b.min.z as f64];
            let hi = [b.max.x as f64, b.max.y as f64, b.max.z as f64];
            for k in 0..3 {
                if d[k] == 0.0 {
                    if o[k] < lo[k] || o[k] > hi[k] {
                        return None;
                    }
                    continue;
                }
                let (a, b) = ((lo[k] - o[k]) / d[k], (hi[k] - o[k]) / d[k]);
                t0 = t0.max(a.min(b));
                t1 = t1.min(a.max(b));
            }
        }
        Volume::Sphere(s) => {
            let c = [s.center.x as f64, s.center.y as f64, s.center.z as f64];
            let r = s.radius as f64;
            let oc = [o[0] - c[0], o[1] - c[1], o[2] - c[2]];
            let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
            let (qa, qb, qc) = (dot(d, d), dot(oc, d), dot(oc, oc) - r * r);
            let disc = qb * qb - qa * qc;
            if disc < 0.0 {
                return None;
            }
            let root = disc.sqrt();
            t0 = t0.max((-qb - root) / qa);
            t1 = t1.min((-qb + root) / qa);
        }
    }
    (t0 <= t1).then_some((t0, t1))
}

/// Whether the volume has a visible pixel: a pixel whose centre's ray meets
/// the volume, within the view's depth range, no farther than the depth
/// buffer holds there. The volume is taken as solid, since the mesh it
/// stands for may be anywhere inside it.
pub fn truly_visible(depth: &DepthBuffer, view_proj: &Matrix4, volume: &Volume) -> bool {
    let m = m64(view_proj);
    let inverse = invert(&m);
    let (w, h) = (depth.width(), depth.height());
    for y in 0..h {
        for x in 0..w {
            let nx = (x as f64 + 0.5) / w as f64 * 2.0 - 1.0;
            let ny = 1.0 - (y as f64 + 0.5) / h as f64 * 2.0;
            let unproject = |z: f64| {
                let p = apply(&inverse, [nx, ny, z, 1.0]);
                [p[0] / p[3], p[1] / p[3], p[2] / p[3]]
            };
            // From the pixel's point on the near plane to its point on the
            // far plane.
            let (near, far) = (unproject(0.0), unproject(1.0));
            let d = [far[0] - near[0], far[1] - near[1], far[2] - near[2]];
            let Some((t0, _)) = inside(volume, near, d) else {
                continue;
            };
            let entry = [
                near[0] + d[0] * t0,
                near[1] + d[1] * t0,
                near[2] + d[2] * t0,
            ];
            let z = if t0 == 0.0 { 0.0 } else { to_ndc(&m, entry)[2] };
            if z <= depth.get(x, y).unwrap() as f64 {
                return true;
            }
        }
    }
    false
}

/// A camera somewhere in a region of about `reach` units, looking somewhere
/// else in it: (view, projection times view). One in five is orthographic.
pub fn random_camera(rng: &mut Rng, reach: f32, aspect: f32) -> (Matrix4, Matrix4) {
    let point = |rng: &mut Rng| {
        Vector3::new(
            rng.range(-reach, reach),
            rng.range(-reach, reach),
            rng.range(-reach, reach),
        )
    };
    let eye = point(rng);
    let mut target = point(rng);
    if target.distance_to(eye) < 0.1 * reach {
        target = eye + Vector3::new(0.0, 0.0, -reach);
    }
    let view = Matrix4::look_at(eye, target, Vector3::UP);
    let projection = if rng.chance(0.2) {
        let half = rng.range(0.2, 1.0) * reach;
        Matrix4::orthographic(-half * aspect, half * aspect, half, -half, 0.1, 4.0 * reach)
    } else {
        Matrix4::perspective(
            rng.range(0.4, 1.8),
            aspect,
            rng.range(0.05, 1.0),
            4.0 * reach,
        )
    };
    (view, projection.multiply(&view))
}

pub fn random_box(rng: &mut Rng, reach: f32, largest: f32) -> Box3 {
    let centre = Vector3::new(
        rng.range(-reach, reach),
        rng.range(-reach, reach),
        rng.range(-reach, reach),
    );
    let size = Vector3::new(
        rng.range(0.0, largest),
        rng.range(0.0, largest),
        rng.range(0.0, largest),
    );
    Box3::from_center_and_size(centre, size)
}
