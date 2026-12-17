//! A kagome basket — the triaxial bamboo weave.
//!
//! Three families of flat strips run at 60° to one another. Offset so no three
//! cross at one point, they leave the kagome pattern: hexagonal holes ringed by
//! triangles. The weave rule is cyclic — family 0 passes over 1, 1 over 2 and
//! 2 over 0 — and since the crossings along any strip alternate between the
//! two other families, every strip goes over, under, over, under.
//!
//! The weave is laid out flat, then wrapped: once around the flared wall, with
//! the strip spacing chosen so the diagonal families close on themselves, and
//! once as the disc of the base. Two rims cover the cut ends.

use std::f32::consts::{PI, TAU};

use super::TorusGeometry;
use crate::core::{BufferAttribute, BufferGeometry};
use crate::math::Vector3;

/// A kagome basket: a flared wall and a disc base of three strip families,
/// with a rim at the top and one where the wall meets the base.
///
/// Lengths are in whatever unit `radius` is; the base sits on `y = 0`.
///
/// ```
/// use threers::KagomeBasket;
/// let basket = KagomeBasket::default();
/// // The horizontal rounds, and the two diagonal families.
/// let parts: Vec<_> = (0..3).map(|k| basket.strips(k)).collect();
/// let rims = [basket.rim(true), basket.rim(false)];
/// assert!(parts.iter().all(|g| g.index.as_ref().is_some_and(|i| !i.is_empty())));
/// # let _ = rims;
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KagomeBasket {
    /// Radius of the base, and of the wall where it leaves the base.
    pub radius: f32,
    /// Height of the wall.
    pub height: f32,
    /// How far the wall flares out by the top, as a fraction of the radius.
    pub flare: f32,
    /// Diagonal strips around the wall in each family (at least 3).
    pub around: usize,
    /// Strip width, as a fraction of the line spacing.
    pub width: f32,
    /// Strip thickness, as a fraction of the line spacing.
    pub thickness: f32,
    /// Distance between samples along a strip.
    pub step: f32,
}

impl Default for KagomeBasket {
    fn default() -> Self {
        Self {
            radius: 10.0,
            height: 13.0,
            flare: 0.22,
            around: 12,
            width: 0.44,
            thickness: 0.035,
            step: 0.12,
        }
    }
}

impl KagomeBasket {
    /// Distance between neighbouring lines of one family. The diagonal
    /// families advance `spacing / cos 30°` around the wall per line, so
    /// `around` of them close up exactly at this spacing.
    pub fn spacing(&self) -> f32 {
        TAU * self.radius * 3f32.sqrt() / (2.0 * self.around.max(3) as f32)
    }

    /// Radius of the wall at height `y`.
    pub fn wall_radius(&self, y: f32) -> f32 {
        let u = (y / self.height).clamp(0.0, 1.0);
        self.radius * (1.0 + self.flare * u * u)
    }

    /// Every strip of family `family` (0 the horizontal rounds, 1 and 2 the
    /// diagonals), in the wall and in the base, as one geometry.
    pub fn strips(&self, family: usize) -> BufferGeometry {
        let k = family % 3;
        let weave = Weave::new(self.spacing());
        let spacing = weave.spacing;
        let mut strips = Strips::new(self, &weave);

        // The wall: x runs around the circumference, y up, the weave's height
        // outwards.
        let wall = |p: [f32; 2], h: f32| {
            let angle = p[0] / self.radius;
            let r = self.wall_radius(p[1]) + h;
            Vector3::new(r * angle.cos(), p[1], -r * angle.sin())
        };
        for (j, range) in self.wall_lines(&weave, k) {
            strips.add(k, j, range, &wall);
        }

        // The base: the same weave flat, cut to a disc, resting on y = 0.
        let lift = (0.5 + 0.75) * self.thickness * spacing;
        let base = |p: [f32; 2], h: f32| Vector3::new(p[0], lift + h, p[1]);
        let inside = self.radius - 0.02 * self.radius;
        let span = (inside / spacing).ceil() as i32 + 1;
        for j in -span..=span {
            let (c, _) = weave.line(k, j);
            let r = (c[0] * c[0] + c[1] * c[1]).sqrt();
            if r > inside - 0.5 * self.width * spacing {
                continue;
            }
            let half = (inside * inside - r * r).sqrt();
            strips.add(k, j, (-half, half), &base);
        }
        strips.geometry()
    }

    /// The lines of family `k` on the wall, each with the stretch of it to
    /// sweep, in unrolled coordinates (x around the circumference, y up).
    fn wall_lines(&self, weave: &Weave, k: usize) -> Vec<(i32, (f32, f32))> {
        let spacing = weave.spacing;
        let height = self.height.max(spacing);
        let circumference = TAU * self.radius;
        // Ends stop this far from the top and the bottom, under the rims.
        // A diagonal's square-cut end reaches a quarter of its width further
        // up the wall (its normal is 30° off horizontal), so wide strips stop
        // shorter.
        let rim = 0.035 * self.radius;
        let tuck = rim.max(0.25 * self.width.clamp(0.02, 0.95) * spacing);
        let mut lines = Vec::new();
        if k == 0 {
            let rounds = (height / spacing).ceil() as i32;
            for j in -1..=rounds {
                let y = j as f32 * spacing + weave.families[0].offset;
                if y < 1.7 * rim || y > height - 1.7 * rim {
                    continue;
                }
                // Family 0 runs along -x; walk it once around.
                let (c, t) = weave.line(0, j);
                let s0 = -c[0] / t[0];
                lines.push((j, (s0 - circumference, s0)));
            }
        } else {
            let n = weave.families[k].normal;
            // One line per place it crosses the bottom edge; the rest are the
            // same lines come round again.
            let per = spacing / n[0].abs();
            let reach = (circumference / spacing).ceil() as i32 + 2;
            for j in -reach..=reach {
                let (c, t) = weave.line(k, j);
                let along = |y: f32| (y - c[1]) / t[1];
                let x = c[0] + along(0.0) * t[0];
                if !(-0.5 * per..circumference - 0.5 * per).contains(&x) {
                    continue;
                }
                let (a, b) = (along(tuck), along(height - tuck));
                lines.push((j, (a.min(b), a.max(b))));
            }
        }
        lines
    }

    /// The rim cane at the top of the wall (`top`), or where the wall meets
    /// the base, lying in place.
    pub fn rim(&self, top: bool) -> BufferGeometry {
        let (y, radius, tube) = if top {
            (
                self.height,
                self.wall_radius(self.height),
                0.042 * self.radius,
            )
        } else {
            (0.035 * self.radius, self.radius, 0.038 * self.radius)
        };
        let mut g = TorusGeometry::new(radius, tube, 12, 160, TAU);
        // The torus lies in the xy plane: turn it -90° about x to lie flat,
        // (x, y, z) -> (x, z, -y), then lift it.
        for (name, shift) in [("position", y), ("normal", 0.0)] {
            if let Some(attr) = g.attributes.get_mut(name) {
                for v in attr.array.chunks_exact_mut(3) {
                    let (vy, vz) = (v[1], v[2]);
                    v[1] = vz + shift;
                    v[2] = -vy;
                }
            }
        }
        g
    }
}

/// One family of parallel strips: the unit normal of its lines and their offset.
#[derive(Clone, Copy)]
struct Family {
    normal: [f32; 2],
    offset: f32,
}

/// The weave in the plane. Lines of family `k` are `p · n_k = j d + o_k`.
struct Weave {
    spacing: f32,
    families: [Family; 3],
}

impl Weave {
    fn new(spacing: f32) -> Self {
        // Normals 120° apart sum to zero, so `Σ p · n_k = 0` everywhere, and
        // three lines meet at a point only if their offsets sum to a multiple
        // of the spacing. Summing to half of it leaves the hexagons open.
        let family = |deg: f32, offset: f32| {
            let a = deg.to_radians();
            Family {
                normal: [a.cos(), a.sin()],
                offset: offset * spacing,
            }
        };
        Self {
            spacing,
            families: [family(90.0, 0.25), family(210.0, 0.25), family(330.0, 0.0)],
        }
    }

    /// A point on line `j` of family `k`, and the line's direction.
    fn line(&self, k: usize, j: i32) -> ([f32; 2], [f32; 2]) {
        let f = self.families[k];
        let r = j as f32 * self.spacing + f.offset;
        (
            [f.normal[0] * r, f.normal[1] * r],
            [-f.normal[1], f.normal[0]],
        )
    }

    /// Where along line `j` of family `k` it crosses line `i` of family `m`.
    fn crossing(&self, k: usize, j: i32, m: usize, i: i32) -> f32 {
        let (c, t) = self.line(k, j);
        let f = self.families[m];
        (i as f32 * self.spacing + f.offset - dot(c, f.normal)) / dot(t, f.normal)
    }

    /// Height of line `j` of family `k` above the weave's mid-plane at `s`,
    /// over the next family and under the one before it.
    fn height_fn(&self, k: usize, j: i32, amplitude: f32) -> impl Fn(f32) -> f32 {
        // Crossings along a kagome line are evenly spaced, one edge apart,
        // and alternate between the two other families.
        let edge = self.spacing / 3f32.sqrt();
        let over = self.crossing(k, j, (k + 1) % 3, 0);
        debug_assert!({
            let under = self.crossing(k, j, (k + 2) % 3, 0);
            let edges = (under - over) / edge;
            (edges.round() as i32) % 2 != 0 && (edges - edges.round()).abs() < 1e-3
        });
        move |s| amplitude * (PI * (s - over) / edge).cos()
    }
}

fn dot(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

/// Triangles for a set of strips, built up one strip at a time.
struct Strips<'a> {
    weave: &'a Weave,
    half_width: f32,
    half_thickness: f32,
    amplitude: f32,
    step: f32,
    position: Vec<f32>,
    normal: Vec<f32>,
    index: Vec<u32>,
}

impl<'a> Strips<'a> {
    fn new(basket: &KagomeBasket, weave: &'a Weave) -> Self {
        let d = weave.spacing;
        let thickness = basket.thickness.max(1e-4);
        Self {
            weave,
            half_width: 0.5 * basket.width.clamp(0.02, 0.95) * d,
            half_thickness: 0.5 * thickness * d,
            // Enough for strips crossing at ±amplitude to clear each other.
            amplitude: 0.75 * thickness * d,
            step: basket.step.max(1e-3 * d),
            position: Vec::new(),
            normal: Vec::new(),
            index: Vec::new(),
        }
    }

    /// Sweep a rectangular strip along line `j` of family `k` for `s` in
    /// `range`, lifted by the weave, through `map(point, height) -> 3D`.
    fn add(
        &mut self,
        k: usize,
        j: i32,
        range: (f32, f32),
        map: &impl Fn([f32; 2], f32) -> Vector3,
    ) {
        let (c, t) = self.weave.line(k, j);
        let n = self.weave.families[k].normal;
        let height = self.weave.height_fn(k, j, self.amplitude);
        let (hw, ht) = (self.half_width, self.half_thickness);
        // The cross-section, walked around once: across the width, then up.
        let corners = [(-hw, -ht), (hw, -ht), (hw, ht), (-hw, ht)];
        let at = |s: f32, across: f32, up: f32| {
            let p = [
                c[0] + s * t[0] + across * n[0],
                c[1] + s * t[1] + across * n[1],
            ];
            map(p, height(s) + up)
        };
        let samples = (((range.1 - range.0) / self.step).ceil() as usize).max(1);
        let h = 0.01 * self.step;
        for face in 0..4 {
            let (a, b) = (corners[face], corners[(face + 1) % 4]);
            let first = (self.position.len() / 3) as u32;
            let mut facing = 0.0;
            for i in 0..=samples {
                let s = range.0 + (range.1 - range.0) * i as f32 / samples as f32;
                let centre = at(s, 0.0, 0.0);
                let tangent = at(s + h, 0.0, 0.0) - at(s - h, 0.0, 0.0);
                let (pa, pb) = (at(s, a.0, a.1), at(s, b.0, b.1));
                let mut normal = (pb - pa).cross(tangent).normalize();
                if normal.dot((pa + pb) * 0.5 - centre) < 0.0 {
                    normal = -normal;
                }
                if i == 0 {
                    // Which way round the quads go to face out along `normal`.
                    facing = (pb - pa).cross(tangent).dot(normal);
                }
                for p in [pa, pb] {
                    self.position.extend([p.x, p.y, p.z]);
                    self.normal.extend([normal.x, normal.y, normal.z]);
                }
            }
            for i in 0..samples as u32 {
                let (a0, b0) = (first + 2 * i, first + 2 * i + 1);
                let (a1, b1) = (a0 + 2, b0 + 2);
                // (b - a) × tangent faces out: a0, b0, a1 is counter-clockwise
                // seen from outside exactly when it agrees with the normal.
                if facing > 0.0 {
                    self.index.extend([a0, b0, a1, b0, b1, a1]);
                } else {
                    self.index.extend([a0, a1, b0, b0, a1, b1]);
                }
            }
        }
    }

    fn geometry(self) -> BufferGeometry {
        let mut g = BufferGeometry::new();
        g.set_attribute("position", BufferAttribute::new(self.position, 3));
        g.set_attribute("normal", BufferAttribute::new(self.normal, 3));
        g.set_index(self.index);
        g
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every triangle faces out along its own vertices' normals, so culling
    /// keeps the outside of every strip.
    #[test]
    fn triangles_face_their_normals() {
        let basket = KagomeBasket::default();
        for k in 0..3 {
            let g = basket.strips(k);
            let p = &g.get_attribute("position").unwrap().array;
            let n = &g.get_attribute("normal").unwrap().array;
            let v = |i: u32| {
                let i = i as usize * 3;
                Vector3::new(p[i], p[i + 1], p[i + 2])
            };
            let index = g.index.as_ref().unwrap();
            assert!(!index.is_empty());
            for tri in index.chunks_exact(3) {
                let face = (v(tri[1]) - v(tri[0])).cross(v(tri[2]) - v(tri[0]));
                let i = tri[0] as usize * 3;
                let normal = Vector3::new(n[i], n[i + 1], n[i + 2]);
                assert!(face.dot(normal) >= 0.0, "family {k}: inward triangle");
            }
        }
    }

    /// The diagonals close around the wall: exactly `around` lines of each
    /// diagonal family, whatever the count.
    #[test]
    fn diagonals_close_around_the_wall() {
        for around in [3, 7, 12, 20] {
            let basket = KagomeBasket {
                around,
                ..KagomeBasket::default()
            };
            let weave = Weave::new(basket.spacing());
            for k in 1..3 {
                assert_eq!(basket.wall_lines(&weave, k).len(), around, "family {k}");
            }
        }
    }
}
