//! A small software rasteriser that draws occluders into a [`DepthBuffer`].
//!
//! It follows the rules a GPU follows, so that what it draws is what the GPU
//! would have drawn at the same resolution:
//!
//! * A triangle is clipped to the view volume in clip space — against the
//!   near plane, so nothing divides by a `w` at or behind the eye, and
//!   against the four sides, so no coordinate is larger than the screen.
//!   It is not clipped against the far plane: depth past 1 simply never
//!   beats the cleared buffer.
//! * Its corners are snapped to 1/256 of a pixel and from there on coverage
//!   is decided in integers. A pixel is covered when its centre is inside
//!   the triangle; a centre exactly on an edge belongs to the triangle only
//!   if that edge is a top or a left one. Two triangles that share an edge
//!   therefore share no pixel and leave none out between them, whatever
//!   order they come in.
//! * Depth is linear across the screen (as `z/w` is under any projective
//!   matrix), and the nearer depth wins.
//!
//! Both windings are drawn: an occluder hides things from either side.

use crate::depth::{DepthBuffer, RasterError};
use threers_math::{Box3, Matrix4, Vector3};

/// Sub-pixel positions per pixel, and the offset of a pixel's centre.
const SUB: i64 = 256;
const HALF: i64 = SUB / 2;

/// A corner on the screen: `x` and `y` in 1/256 pixels from the top left,
/// `z` the depth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScreenVertex {
    pub x: i64,
    pub y: i64,
    pub z: f64,
}

type Clip = [f64; 4];

/// The six half-spaces a triangle is clipped to; inside is where the value
/// is not negative. The first keeps `w` positive so the divide is safe even
/// under a matrix whose near plane is not where `w` changes sign.
const PLANES: [fn(&Clip) -> f64; 6] = [
    |v| v[3] - 1e-9,
    |v| v[2],
    |v| v[3] - v[0],
    |v| v[3] + v[0],
    |v| v[3] - v[1],
    |v| v[3] + v[1],
];

/// The most corners a triangle can have after six cuts.
const MAX_POLY: usize = 9;

fn to_clip(m: &Matrix4, p: Vector3) -> Clip {
    let e = &m.elements;
    let (x, y, z) = (p.x as f64, p.y as f64, p.z as f64);
    let row =
        |k: usize| e[k] as f64 * x + e[k + 4] as f64 * y + e[k + 8] as f64 * z + e[k + 12] as f64;
    [row(0), row(1), row(2), row(3)]
}

/// Where the edge from `inside` to `outside` meets a plane, given their
/// values on it. Always worked from the inside end, so that two triangles
/// sharing the edge arrive at the same point bit for bit, whichever way
/// round each of them walks it.
fn cut(inside: &Clip, d_in: f64, outside: &Clip, d_out: f64) -> Clip {
    let t = d_in / (d_in - d_out);
    std::array::from_fn(|k| inside[k] + (outside[k] - inside[k]) * t)
}

/// Clips a clip-space triangle (Sutherland–Hodgman) and hands the pieces
/// to `emit` as screen triangles for a `width` by `height` target.
pub(crate) fn clip_to_screen(
    triangle: [Clip; 3],
    width: u32,
    height: u32,
    mut emit: impl FnMut([ScreenVertex; 3]),
) {
    if triangle.iter().flatten().any(|v| !v.is_finite()) {
        return;
    }
    let mut poly = [[0.0; 4]; MAX_POLY];
    let mut n = 3;
    poly[..3].copy_from_slice(&triangle);
    for plane in PLANES {
        let mut next = [[0.0; 4]; MAX_POLY];
        let mut m = 0;
        for i in 0..n {
            let (a, b) = (&poly[i], &poly[(i + 1) % n]);
            let (da, db) = (plane(a), plane(b));
            if da >= 0.0 {
                next[m] = *a;
                m += 1;
                if db < 0.0 {
                    next[m] = cut(a, da, b, db);
                    m += 1;
                }
            } else if db >= 0.0 {
                next[m] = cut(b, db, a, da);
                m += 1;
            }
        }
        if m < 3 {
            return;
        }
        poly = next;
        n = m;
    }

    let (w, h) = (width as f64, height as f64);
    let snap = |v: &Clip| {
        let inv = 1.0 / v[3];
        let x = (v[0] * inv * 0.5 + 0.5) * w;
        let y = (0.5 - v[1] * inv * 0.5) * h;
        // The clip leaves x and y on the screen up to rounding; the clamp
        // takes the rounding off.
        ScreenVertex {
            x: ((x * SUB as f64).round() as i64).clamp(0, width as i64 * SUB),
            y: ((y * SUB as f64).round() as i64).clamp(0, height as i64 * SUB),
            z: (v[2] * inv).max(0.0),
        }
    };
    let first = snap(&poly[0]);
    let mut previous = snap(&poly[1]);
    for v in &poly[2..n] {
        let current = snap(v);
        emit([first, previous, current]);
        previous = current;
    }
}

/// `floor(a / b)` for a positive `b`.
fn div_floor(a: i64, b: i64) -> i64 {
    a.div_euclid(b)
}

/// `ceil(a / b)` for a positive `b`.
fn div_ceil(a: i64, b: i64) -> i64 {
    -(-a).div_euclid(b)
}

/// Draws one screen triangle, row by row. For each row the three edges each
/// give a bound on the covered pixels, found by exact integer division, so
/// no pixel outside the triangle is ever visited.
pub(crate) fn fill(target: &mut DepthBuffer, mut t: [ScreenVertex; 3]) {
    let cross = |a: ScreenVertex, b: ScreenVertex, c: ScreenVertex| {
        (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
    };
    let mut area = cross(t[0], t[1], t[2]);
    if area == 0 {
        return;
    }
    if area < 0 {
        t.swap(1, 2);
        area = -area;
    }
    // With the area positive, the edge function of each edge a -> b,
    //   E(p) = (b.x - a.x)(p.y - a.y) - (b.y - a.y)(p.x - a.x),
    // is positive on the inside. Its gradient (-(b.y - a.y), b.x - a.x)
    // points inward, so with y running down the screen an edge is a left
    // edge when b.y < a.y and a top edge when it is level and b.x > a.x.
    // Those own the points with E = 0; on the others E must be at least 1.
    let edges = [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])].map(|(a, b)| {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let owns_edge = dy < 0 || (dy == 0 && dx > 0);
        (a, dx, dy, if owns_edge { 0 } else { 1 })
    });

    // Depth is a plane over the screen: z0 plus a slope in x and one in y.
    let (z0, z1, z2) = (t[0].z, t[1].z, t[2].z);
    let slope_x =
        ((z1 - z0) * (t[2].y - t[0].y) as f64 - (z2 - z0) * (t[1].y - t[0].y) as f64) / area as f64;
    let slope_y =
        ((z2 - z0) * (t[1].x - t[0].x) as f64 - (z1 - z0) * (t[2].x - t[0].x) as f64) / area as f64;
    let (z_low, z_high) = (z0.min(z1).min(z2), z0.max(z1).max(z2));

    let min_of = |f: fn(&ScreenVertex) -> i64| t.iter().map(f).min().unwrap_or(0);
    let max_of = |f: fn(&ScreenVertex) -> i64| t.iter().map(f).max().unwrap_or(0);
    // Pixel j's centre is at j * 256 + 128; these are the pixels whose
    // centres lie within the triangle's bounding box.
    let first_row = div_ceil(min_of(|v| v.y) - HALF, SUB).max(0);
    let last_row = div_floor(max_of(|v| v.y) - HALF, SUB).min(target.height as i64 - 1);
    let first_col = div_ceil(min_of(|v| v.x) - HALF, SUB).max(0);
    let last_col = div_floor(max_of(|v| v.x) - HALF, SUB).min(target.width as i64 - 1);

    for row in first_row..=last_row {
        let py = row * SUB + HALF;
        let (mut from, mut to) = (first_col, last_col);
        for (a, dx, dy, least) in edges {
            // At pixel i of this row E = c - k * i, and it must reach least.
            let c = dx * (py - a.y) - dy * (HALF - a.x) - least;
            let k = dy * SUB;
            if k > 0 {
                to = to.min(div_floor(c, k));
            } else if k < 0 {
                from = from.max(div_ceil(-c, -k));
            } else if c < 0 {
                to = from - 1;
            }
        }
        if from > to {
            continue;
        }
        let line = row as usize * target.width as usize;
        let z_row = z0 + (py - t[0].y) as f64 * slope_y;
        for col in from..=to {
            let px = col * SUB + HALF;
            // The clamp keeps rounding in the slopes from pushing a depth
            // past the triangle's own corners.
            let z = (z_row + (px - t[0].x) as f64 * slope_x).clamp(z_low, z_high) as f32;
            let texel = &mut target.depth[line + col as usize];
            if z < *texel {
                *texel = z;
            }
        }
    }
}

/// The twelve triangles of a box, as corner numbers: bit 0 of a number
/// picks max over min in x, bit 1 in y, bit 2 in z.
pub(crate) const BOX_TRIANGLES: [[usize; 3]; 12] = [
    [0, 2, 6],
    [0, 6, 4],
    [1, 5, 7],
    [1, 7, 3],
    [0, 4, 5],
    [0, 5, 1],
    [2, 3, 7],
    [2, 7, 6],
    [0, 1, 3],
    [0, 3, 2],
    [4, 6, 7],
    [4, 7, 5],
];

/// The corners of a box in the order [`BOX_TRIANGLES`] numbers them.
pub(crate) fn box_corners(b: &Box3) -> [Vector3; 8] {
    std::array::from_fn(|i| {
        Vector3::new(
            if i & 1 != 0 { b.max.x } else { b.min.x },
            if i & 2 != 0 { b.max.y } else { b.min.y },
            if i & 4 != 0 { b.max.z } else { b.min.z },
        )
    })
}

impl DepthBuffer {
    /// Draws one triangle. `to_clip` takes the corners to clip space: the
    /// camera's projection times its view matrix for corners in world space,
    /// times the model matrix as well for corners in a mesh's own space.
    ///
    /// A corner that is not finite, or that the matrix takes somewhere not
    /// finite, drops the triangle: an occluder that is not drawn can only
    /// make the culling more cautious.
    pub fn rasterize_triangle(
        &mut self,
        to_clip_space: &Matrix4,
        a: Vector3,
        b: Vector3,
        c: Vector3,
    ) {
        let triangle = [a, b, c].map(|p| to_clip(to_clip_space, p));
        let (width, height) = (self.width, self.height);
        clip_to_screen(triangle, width, height, |t| fill(self, t));
    }

    /// Draws an indexed triangle list. Nothing is drawn unless every index
    /// is in range.
    pub fn rasterize_triangles(
        &mut self,
        to_clip_space: &Matrix4,
        positions: &[Vector3],
        indices: &[u32],
    ) -> Result<(), RasterError> {
        if !indices.len().is_multiple_of(3) {
            return Err(RasterError::IndexCount { len: indices.len() });
        }
        if let Some(&index) = indices.iter().find(|&&i| i as usize >= positions.len()) {
            return Err(RasterError::IndexOutOfRange {
                index,
                positions: positions.len(),
            });
        }
        // Each position goes through the matrix once, however many
        // triangles share it.
        let clip: Vec<Clip> = positions
            .iter()
            .map(|p| to_clip(to_clip_space, *p))
            .collect();
        let (width, height) = (self.width, self.height);
        for t in indices.as_chunks::<3>().0 {
            let triangle = [
                clip[t[0] as usize],
                clip[t[1] as usize],
                clip[t[2] as usize],
            ];
            clip_to_screen(triangle, width, height, |t| fill(self, t));
        }
        Ok(())
    }

    /// Draws a box as an occluder: its twelve triangles. With the model
    /// matrix folded into `to_clip_space` the box may be oriented any way.
    /// An empty box draws nothing.
    pub fn rasterize_box(&mut self, to_clip_space: &Matrix4, bounds: &Box3) {
        if bounds.is_empty() {
            return;
        }
        let clip = box_corners(bounds).map(|p| to_clip(to_clip_space, p));
        let (width, height) = (self.width, self.height);
        for [a, b, c] in BOX_TRIANGLES {
            clip_to_screen([clip[a], clip[b], clip[c]], width, height, |t| {
                fill(self, t)
            });
        }
    }
}

#[cfg(test)]
mod tests;
