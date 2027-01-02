//! Curves traced as curves: strands of hair, wires and lines as round
//! tubes that a ray meets exactly, and not as flat ribbons or as a mesh of
//! many triangles.
//!
//! A ribbon has no thickness seen edge on, and shades flat across; a tube
//! of triangles costs a dozen triangles a segment and still shows its
//! sides close up. Here each segment of a curve is a round cone: what a
//! ball sweeps as it goes from one point to the next, its radius changing
//! evenly on the way. Two balls and the cone between them, met by a ray in
//! closed form; segments that share a point share its ball, so a curve has
//! no gaps at its bends.

use super::bvh::{RtBvh, RtHit};
use super::scene::TriShading;
use crate::core::BufferGeometry;
use crate::math::{Matrix4, Vector2, Vector3};

/// One segment of a curve, in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RtCurveSegment {
    pub a: Vector3,
    pub b: Vector3,
    /// The radius at `a` and at `b`.
    pub radii: [f32; 2],
    /// Where its material, colour and tags are kept, among the scene's
    /// triangles.
    pub proxy: u32,
}

/// [`RtHit::instance`](super::RtHit::instance) of a hit on a curve. Its
/// `u` is then how far along the segment's axis the point is, from `a`, in
/// the world's units, and `v` the angle about the axis as a share of a
/// turn.
pub const CURVE_HIT: u32 = u32::MAX - 1;

/// A segment as an axis: its start, its direction, its length, and two
/// directions across it.
struct Axis {
    a: [f64; 3],
    way: [f64; 3],
    len: f64,
    /// The sine of the cone's half angle: how much the radius falls for
    /// each unit along.
    k: f64,
    ra: f64,
    rb: f64,
    e1: [f64; 3],
    e2: [f64; 3],
}

fn d3(v: Vector3) -> [f64; 3] {
    [v.x as f64, v.y as f64, v.z as f64]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mad(a: [f64; 3], b: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}
fn v3(a: [f64; 3]) -> Vector3 {
    Vector3::new(a[0] as f32, a[1] as f32, a[2] as f32)
}

impl RtCurveSegment {
    fn axis(&self) -> Axis {
        let (a, b) = (d3(self.a), d3(self.b));
        let (mut ra, mut rb) = (self.radii[0].max(0.0) as f64, self.radii[1].max(0.0) as f64);
        let ba = sub(b, a);
        let mut len = dot(ba, ba).sqrt();
        let mut a = a;
        // One ball within the other: the larger is all there is.
        if !(len > (ra - rb).abs()) || !len.is_finite() {
            if rb > ra {
                a = b;
            }
            (ra, rb, len) = (ra.max(rb), ra.max(rb), 0.0);
        }
        let way = if len > 0.0 {
            [ba[0] / len, ba[1] / len, ba[2] / len]
        } else {
            [0.0, 1.0, 0.0]
        };
        // Two directions across (Duff et al. 2017).
        let sign = if way[2] >= 0.0 { 1.0 } else { -1.0 };
        let p = -1.0 / (sign + way[2]);
        let q = way[0] * way[1] * p;
        Axis {
            a,
            way,
            len,
            k: if len > 0.0 { (ra - rb) / len } else { 0.0 },
            ra,
            rb,
            e1: [1.0 + sign * way[0] * way[0] * p, sign * q, -sign * way[0]],
            e2: [q, sign + way[1] * way[1] * p, -way[1]],
        }
    }

    /// The box the segment is in.
    pub fn bounds(&self) -> (Vector3, Vector3) {
        let r = [self.radii[0].max(0.0), self.radii[1].max(0.0)];
        let (a, b) = (self.a, self.b);
        (
            Vector3::new(
                (a.x - r[0]).min(b.x - r[1]),
                (a.y - r[0]).min(b.y - r[1]),
                (a.z - r[0]).min(b.z - r[1]),
            ),
            Vector3::new(
                (a.x + r[0]).max(b.x + r[1]),
                (a.y + r[0]).max(b.y + r[1]),
                (a.z + r[0]).max(b.z + r[1]),
            ),
        )
    }

    /// The point of the surface at `u` along the axis and `v` of a turn
    /// about it, and the way the surface faces there.
    pub fn surface(&self, u: f32, v: f32) -> (Vector3, Vector3) {
        let x = self.axis();
        let (sin, cos) = (v as f64 * std::f64::consts::TAU).sin_cos();
        let out = mad(mad([0.0; 3], x.e1, cos), x.e2, sin);
        let slope = (1.0 - x.k * x.k).max(0.0).sqrt();
        // Where along the axis each ball gives way to the cone.
        let (from, to) = (x.ra * x.k, x.len + x.rb * x.k);
        let h = (u as f64).clamp(-x.ra, x.len + x.rb);
        let (p, n) = if h <= from {
            let rho = (x.ra * x.ra - h * h).max(0.0).sqrt();
            let n = mad(mad([0.0; 3], x.way, h), out, rho);
            (mad(x.a, n, 1.0), n)
        } else if h >= to {
            let along = h - x.len;
            let rho = (x.rb * x.rb - along * along).max(0.0).sqrt();
            let n = mad(mad([0.0; 3], x.way, along), out, rho);
            (mad(mad(x.a, x.way, x.len), n, 1.0), n)
        } else {
            let t = if to > from {
                (h - from) / (to - from)
            } else {
                0.0
            };
            let rho = slope * (x.ra + (x.rb - x.ra) * t);
            (
                mad(mad(x.a, x.way, h), out, rho),
                mad(mad([0.0; 3], x.way, x.k), out, slope),
            )
        };
        let l = dot(n, n).sqrt();
        let n = if l > 0.0 {
            [n[0] / l, n[1] / l, n[2] / l]
        } else {
            out
        };
        (v3(p), v3(n))
    }

    /// Where a ray meets the segment within `[t_min, t_max)`, nearest
    /// first: `t`, and the `u` and `v` of the point. A ray that starts
    /// inside meets the far side.
    pub fn intersect(
        &self,
        origin: Vector3,
        dir: Vector3,
        t_min: f32,
        t_max: f32,
    ) -> Option<(f32, f32, f32)> {
        let x = self.axis();
        let rd = d3(dir);
        let speed = dot(rd, rd).sqrt();
        // A direction of no length goes nowhere, and a segment of no
        // thickness is not there.
        if !(speed > 0.0 && speed.is_finite()) || !(x.ra.max(x.rb) > 0.0) {
            return None;
        }
        let rd = [rd[0] / speed, rd[1] / speed, rd[2] / speed];
        // From the point of the ray nearest the segment's middle, so that
        // a hair's width is not lost in the distance to the camera.
        let mid = mad(x.a, x.way, x.len / 2.0);
        let shift = dot(sub(mid, d3(origin)), rd);
        let ro = mad(d3(origin), rd, shift);
        let (lo, hi) = (t_min as f64 * speed - shift, t_max as f64 * speed - shift);

        let oa = sub(ro, x.a);
        let ob = mad(oa, x.way, -x.len);
        let (m1, m2, m3, m5) = (dot(x.way, oa), dot(x.way, rd), dot(rd, oa), dot(oa, oa));
        let (m6, m7) = (dot(ob, rd), dot(ob, ob));
        let mut best: Option<f64> = None;
        let mut take = |t: f64| {
            if t >= lo && t < hi && best.is_none_or(|b| t < b) {
                best = Some(t);
            }
        };
        // How far along the axis a point of the ray is, past where the
        // first ball gives way to the cone; the cone ends at `span`.
        let along = |t: f64| m1 + t * m2 - x.ra * x.k;
        let span = x.len * (1.0 - x.k * x.k);
        if x.len > 0.0 {
            // The cone: points whose distance from the axis is the radius
            // there.
            let c = 1.0 - x.k * x.k;
            let k2 = c - m2 * m2;
            let k1 = c * m3 - m1 * m2 + m2 * x.k * x.ra;
            let k0 = c * m5 - m1 * m1 + 2.0 * m1 * x.k * x.ra - x.ra * x.ra;
            let mut body = |t: f64| {
                let y = along(t);
                if y > 0.0 && y < span {
                    take(t);
                }
            };
            if k2.abs() > 1e-14 {
                let h = k1 * k1 - k0 * k2;
                if h >= 0.0 {
                    let root = h.sqrt();
                    body((-k1 - root) / k2);
                    body((-k1 + root) / k2);
                }
            } else if k1.abs() > 1e-300 {
                body(-k0 / (2.0 * k1));
            }
        }
        // The balls, where the cone does not cover them.
        let h1 = m3 * m3 - m5 + x.ra * x.ra;
        if h1 >= 0.0 {
            for t in [-m3 - h1.sqrt(), -m3 + h1.sqrt()] {
                if along(t) <= 0.0 || x.len <= 0.0 {
                    take(t);
                }
            }
        }
        let h2 = m6 * m6 - m7 + x.rb * x.rb;
        if h2 >= 0.0 && x.len > 0.0 {
            for t in [-m6 - h2.sqrt(), -m6 + h2.sqrt()] {
                if along(t) >= span {
                    take(t);
                }
            }
        }
        let t = best?;
        let p = sub(mad(ro, rd, t), x.a);
        let u = dot(p, x.way);
        let v = dot(p, x.e2).atan2(dot(p, x.e1)) / std::f64::consts::TAU;
        Some((
            ((t + shift) / speed) as f32,
            u as f32,
            v.rem_euclid(1.0) as f32,
        ))
    }
}

/// The curves of a scene, and a tree over them.
#[derive(Debug, Clone, Default)]
pub struct RtCurves {
    pub segments: Vec<RtCurveSegment>,
    tree: RtBvh,
}

/// Line segments as curve segments, in the world: the pairs of a
/// `LineSegments` geometry, by its index if it has one. Each is `width`
/// across, or twice what the geometry's `radius` attribute (a number a
/// vertex, in the geometry's own units) says at each end. For each segment
/// a place is made among the scene's triangles (`tris`, `shading`) to keep
/// its material and its ends' colours: a triangle of no area, that no ray
/// meets. Returns how many segments were added.
pub(super) fn append_line_segments(
    geometry: &BufferGeometry,
    world: &Matrix4,
    width: f32,
    material: u32,
    tris: &mut Vec<[Vector3; 3]>,
    shading: &mut Vec<TriShading>,
    segments: &mut Vec<RtCurveSegment>,
) -> usize {
    let Some(pos) = geometry
        .get_attribute("position")
        .filter(|a| a.item_size >= 3)
    else {
        return 0;
    };
    let count = pos.count();
    let color = geometry
        .get_attribute("color")
        .filter(|a| a.item_size >= 3 && a.count() >= count);
    let radius = geometry
        .get_attribute("radius")
        .filter(|a| a.item_size == 1 && a.count() >= count);
    // How much the world matrix scales lengths, taken over its three axes.
    let e = &world.elements;
    let stretch = [0, 4, 8]
        .map(|c| Vector3::new(e[c], e[c + 1], e[c + 2]).length())
        .iter()
        .sum::<f32>()
        / 3.0;
    let place = |i: usize| {
        let b = i * pos.item_size;
        Vector3::new(pos.array[b], pos.array[b + 1], pos.array[b + 2]).apply_matrix4(world)
    };
    let tint = |i: usize| match color {
        Some(c) => {
            let b = i * c.item_size;
            Vector3::new(c.array[b], c.array[b + 1], c.array[b + 2])
        }
        None => Vector3::ONE,
    };
    let thick = |i: usize| match radius {
        Some(r) => r.array[i] * stretch,
        None => width.max(1e-4) * 0.5,
    };
    let pairs: Vec<(usize, usize)> = match geometry.index.as_ref() {
        Some(idx) => (idx.as_chunks::<2>().0.iter())
            .map(|c| (c[0] as usize, c[1] as usize))
            .filter(|(a, b)| *a < count && *b < count)
            .collect(),
        None => (0..count / 2).map(|i| (2 * i, 2 * i + 1)).collect(),
    };
    let before = segments.len();
    for (i, j) in pairs {
        let (a, b) = (place(i), place(j));
        let radii = [thick(i), thick(j)];
        let real =
            (a - b).length_sq().is_finite() && radii.iter().all(|r| r.is_finite() && *r >= 0.0);
        if !real || radii[0].max(radii[1]) <= 0.0 {
            continue;
        }
        segments.push(RtCurveSegment {
            a,
            b,
            radii,
            proxy: tris.len() as u32,
        });
        tris.push([a, b, b]);
        let along = (b - a).normalize();
        shading.push(TriShading {
            normals: [along; 3],
            uvs: [Vector2::new(0.0, 0.0); 3],
            colors: [tint(i), tint(j), tint(j)],
            material,
        });
    }
    segments.len() - before
}

impl RtCurves {
    /// The hit record of a curve: what [`RtHit`] is for one.
    pub(super) fn hit(&self, found: (u32, f32, f32, f32)) -> RtHit {
        let (segment, t, u, v) = found;
        RtHit {
            t,
            triangle: self.segments[segment as usize].proxy,
            u,
            v,
            instance: CURVE_HIT,
        }
    }

    /// The segment a hit is on, by the place it keeps among the triangles.
    /// Segments are in the order of their places, so it is found by halving.
    pub fn segment_of(&self, hit: &RtHit) -> Option<&RtCurveSegment> {
        let at = self.segments.partition_point(|s| s.proxy < hit.triangle);
        self.segments.get(at).filter(|s| s.proxy == hit.triangle)
    }

    /// For a hit on a curve: the point, the way the surface faces there,
    /// and how far along its segment the point is, 0 at one end and 1 at
    /// the other.
    pub fn at(&self, hit: &RtHit) -> Option<(Vector3, Vector3, f32)> {
        let s = self.segment_of(hit)?;
        let (p, n) = s.surface(hit.u, hit.v);
        let len = (s.b - s.a).length();
        let along = if len > 0.0 {
            (hit.u / len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Some((p, n, along))
    }

    pub fn new(segments: Vec<RtCurveSegment>) -> RtCurves {
        // The tree is over boxes: each as the three points it is built on.
        let boxes: Vec<[Vector3; 3]> = (segments.iter())
            .map(|s| {
                let (lo, hi) = s.bounds();
                [lo, hi, (lo + hi) * 0.5]
            })
            .collect();
        RtCurves {
            tree: RtBvh::build(&boxes),
            segments,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    pub fn bounds(&self) -> (Vector3, Vector3) {
        self.tree.bounds()
    }

    /// The nearest segment a ray meets in `[t_min, t_max)`: which, `t`,
    /// and the `u` and `v` of the point ([`RtCurveSegment::surface`]).
    pub fn intersect(
        &self,
        origin: Vector3,
        dir: Vector3,
        t_min: f32,
        t_max: f32,
    ) -> Option<(u32, f32, f32, f32)> {
        let mut best = None;
        let mut far = t_max;
        self.tree.visit(origin, dir, t_min, &mut far, |i, far| {
            if let Some((t, u, v)) = self.segments[i as usize].intersect(origin, dir, t_min, *far) {
                *far = t;
                best = Some((i, t, u, v));
            }
            false
        });
        best
    }

    /// Whether a ray meets a segment for which `blocks` (given its proxy)
    /// says so.
    pub fn occluded_where(
        &self,
        origin: Vector3,
        dir: Vector3,
        t_min: f32,
        t_max: f32,
        blocks: impl Fn(u32) -> bool,
    ) -> bool {
        let mut hit = false;
        let mut far = t_max;
        self.tree.visit(origin, dir, t_min, &mut far, |i, _| {
            let s = &self.segments[i as usize];
            hit = blocks(s.proxy) && s.intersect(origin, dir, t_min, t_max).is_some();
            hit
        });
        hit
    }

    /// Every segment a ray meets in `[t_min, t_max)`, each once, where the
    /// ray goes in: `(segment, t, u, v)`, in no order.
    pub fn intersect_all(
        &self,
        origin: Vector3,
        dir: Vector3,
        t_min: f32,
        t_max: f32,
        out: &mut Vec<(u32, f32, f32, f32)>,
    ) {
        let mut far = t_max;
        self.tree.visit(origin, dir, t_min, &mut far, |i, _| {
            if let Some((t, u, v)) = self.segments[i as usize].intersect(origin, dir, t_min, t_max)
            {
                out.push((i, t, u, v));
            }
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far a point is from a segment's surface, outside positive: the
    /// least over balls along the axis, which is what a round cone is.
    fn distance(s: &RtCurveSegment, p: Vector3) -> f64 {
        let (a, b, p) = (d3(s.a), d3(s.b), d3(p));
        let (ra, rb) = (s.radii[0] as f64, s.radii[1] as f64);
        let mut best = f64::INFINITY;
        for i in 0..=4000 {
            let t = i as f64 / 4000.0;
            let c = mad(a, sub(b, a), t);
            let off = sub(p, c);
            best = best.min(dot(off, off).sqrt() - (ra + (rb - ra) * t));
        }
        best
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }
        fn vec(&mut self, scale: f32) -> Vector3 {
            Vector3::new(self.next() - 0.5, self.next() - 0.5, self.next() - 0.5) * (2.0 * scale)
        }
    }

    fn shapes() -> Vec<RtCurveSegment> {
        let seg = |a: [f32; 3], b: [f32; 3], ra: f32, rb: f32| RtCurveSegment {
            a: Vector3::new(a[0], a[1], a[2]),
            b: Vector3::new(b[0], b[1], b[2]),
            radii: [ra, rb],
            proxy: 0,
        };
        vec![
            seg([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 0.3, 0.3), // a capsule
            seg([0.0, 0.0, 0.0], [0.2, 1.0, -0.4], 0.4, 0.1), // tapering
            seg([0.3, -0.2, 0.1], [-0.5, 0.1, 0.6], 0.05, 0.3), // widening
            seg([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 0.2, 0.0), // to a point
            seg([0.0, 0.0, 0.0], [0.1, 0.0, 0.0], 0.5, 0.45), // short and fat
            seg([0.0, 0.0, 0.0], [0.1, 0.0, 0.0], 0.5, 0.1), // one ball in the other
            seg([0.2, 0.2, 0.2], [0.2, 0.2, 0.2], 0.3, 0.3), // a ball
            seg([0.0, 0.0, 0.0], [0.0, -1.0, 0.0], 0.1, 0.1), // down the y axis
        ]
    }

    /// Against the shape itself, measured by brute force: every hit is on
    /// the surface, nothing of the shape lies before it on the ray, and a
    /// ray that misses passes clear.
    #[test]
    fn a_ray_meets_a_round_cone_where_its_surface_is() {
        let mut rng = Rng(0x9e3779b97f4a7c15);
        for (n, s) in shapes().iter().enumerate() {
            let (mut hits, mut misses) = (0, 0);
            for _ in 0..400 {
                let origin = rng.vec(2.0);
                let aim = rng.vec(0.7);
                let dir = (aim - origin).normalize() * (0.5 + rng.next() * 3.0);
                let far = distance(s, origin);
                match s.intersect(origin, dir, 0.0, f32::INFINITY) {
                    Some((t, u, v)) => {
                        hits += 1;
                        let p = origin + dir * t;
                        assert!(distance(s, p).abs() < 2e-4, "{n}: {}", distance(s, p));
                        // The point, and the way it faces, from u and v alone.
                        let (q, normal) = s.surface(u, v);
                        assert!((q - p).length() < 1e-4, "{n}: {q:?} {p:?}");
                        let out = distance(s, p + normal * 1e-2) - distance(s, p);
                        assert!((out - 1e-2).abs() < 2e-4, "{n}: {out}");
                        // Going in if it started outside, and out if inside.
                        assert_eq!(dir.dot(normal) < 0.0, far > 0.0, "{n}");
                        // Nothing of it nearer.
                        for k in 1..40 {
                            let before = origin + dir * (t * k as f32 / 40.0);
                            let d = distance(s, before);
                            assert!(if far > 0.0 { d > -2e-4 } else { d < 2e-4 }, "{n}: {d}");
                        }
                    }
                    None => {
                        misses += 1;
                        assert!(far > 0.0, "{n}");
                        for k in 0..200 {
                            let along = origin + dir.normalize() * (k as f32 * 0.03);
                            assert!(distance(s, along) > -2e-4, "{n}");
                        }
                    }
                }
            }
            assert!(hits > 20 && misses > 20, "{n}: {hits} {misses}");
        }
    }

    #[test]
    fn limits_are_kept_and_odd_rays_miss() {
        let s = shapes()[0];
        let (o, d) = (Vector3::new(0.5, 2.0, 0.0), Vector3::new(0.0, -1.0, 0.0));
        let (t, u, _) = s.intersect(o, d, 0.0, f32::INFINITY).unwrap();
        assert!((t - 1.7).abs() < 1e-6 && (u - 0.5).abs() < 1e-6);
        // Before its start, the far side; past its end, nothing.
        assert!((s.intersect(o, d, 1.8, f32::INFINITY).unwrap().0 - 2.3).abs() < 1e-6);
        assert!(s.intersect(o, d, 0.0, 1.69).is_none());
        assert!(s.intersect(o, d, 2.31, f32::INFINITY).is_none());
        // A direction of any length: t is in its units.
        assert!((s.intersect(o, d * 4.0, 0.0, f32::INFINITY).unwrap().0 - 0.425).abs() < 1e-6);
        assert!(s.intersect(o, Vector3::ZERO, 0.0, f32::INFINITY).is_none());
        assert!(s
            .intersect(o, Vector3::new(f32::NAN, 0.0, 0.0), 0.0, f32::INFINITY)
            .is_none());
        let none = RtCurveSegment {
            radii: [0.0, 0.0],
            ..s
        };
        assert!(none.intersect(o, d, 0.0, f32::INFINITY).is_none());
        let odd = RtCurveSegment {
            radii: [f32::NAN, -1.0],
            ..s
        };
        assert!(odd.intersect(o, d, 0.0, f32::INFINITY).is_none());
    }

    /// A hair a tenth of a millimetre thick, a kilometre from where the
    /// ray starts, is met at its width and not lost in the distance.
    #[test]
    fn a_hair_far_away_is_met_at_its_width() {
        let s = RtCurveSegment {
            a: Vector3::new(-0.01, 0.0, 0.0),
            b: Vector3::new(0.01, 0.0, 0.0),
            radii: [1e-4, 1e-4],
            proxy: 0,
        };
        let from = Vector3::new(0.0, 0.0, 1000.0);
        let mut across = Vec::new();
        for k in -40..=40 {
            let y = k as f32 * 5e-6;
            let dir = Vector3::new(0.0, y, -1000.0);
            if let Some((t, _, _)) = s.intersect(from, dir, 0.0, f32::INFINITY) {
                let p = from + dir * t;
                // At the hair, as nearly as a float a kilometre long says.
                assert!(p.z.abs() < 3e-4, "{y}: {}", p.z);
                across.push(y);
            }
        }
        // 1e-4 either side: forty of the eighty-one, and no holes among them.
        assert!((39..=41).contains(&across.len()), "{}", across.len());
        assert!(across.windows(2).all(|w| (w[1] - w[0] - 5e-6).abs() < 1e-7));
    }

    /// Many segments through the tree give what trying each gives.
    #[test]
    fn the_tree_finds_what_trying_every_segment_finds() {
        let mut rng = Rng(0x1234567887654321);
        let mut segments = Vec::new();
        // Strands: chains whose segments share their points and radii.
        for strand in 0..60 {
            let mut at = rng.vec(1.0);
            let mut r = 0.02 + rng.next() * 0.03;
            for _ in 0..8 {
                let (next, thinner) = (at + rng.vec(0.15), r * 0.85);
                segments.push(RtCurveSegment {
                    a: at,
                    b: next,
                    radii: [r, thinner],
                    proxy: strand,
                });
                (at, r) = (next, thinner);
            }
        }
        let curves = RtCurves::new(segments.clone());
        let (lo, hi) = curves.bounds();
        assert!(lo.x < -0.9 && hi.x > 0.9);
        let mut met = 0;
        for _ in 0..2000 {
            let origin = rng.vec(3.0);
            let dir = (rng.vec(1.0) - origin).normalize();
            let brute = (segments.iter().enumerate())
                .filter_map(|(i, s)| {
                    s.intersect(origin, dir, 1e-4, 50.0)
                        .map(|h| (i as u32, h.0))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let found = curves.intersect(origin, dir, 1e-4, 50.0);
            assert_eq!(found.map(|f| f.1), brute.map(|b| b.1));
            let blocks = |proxy: u32| proxy % 2 == 0;
            let any = segments
                .iter()
                .any(|s| blocks(s.proxy) && s.intersect(origin, dir, 1e-4, 50.0).is_some());
            assert_eq!(curves.occluded_where(origin, dir, 1e-4, 50.0, blocks), any);
            let mut all = Vec::new();
            curves.intersect_all(origin, dir, 1e-4, 50.0, &mut all);
            let count = segments
                .iter()
                .filter(|s| s.intersect(origin, dir, 1e-4, 50.0).is_some())
                .count();
            assert_eq!(all.len(), count);
            met += found.is_some() as usize;
        }
        assert!(met > 300, "{met}");
        let empty = RtCurves::default();
        assert!(
            empty.is_empty()
                && empty
                    .intersect(Vector3::ZERO, Vector3::new(1.0, 0.0, 0.0), 0.0, 9.0)
                    .is_none()
        );
    }

    use crate::cameras::PerspectiveCamera;
    use crate::core::{BufferAttribute, LineSegments, Mesh, Object3D};
    use crate::geometries::CylinderGeometry;
    use crate::lights::{AmbientLight, DirectionalLight};
    use crate::materials::{LineBasicMaterial, Material, StandardMaterial};
    use crate::math::Color;
    use crate::raytrace::{
        CpuBackend, Film, RaytraceBackend, RaytraceScene, RaytraceSettings, RtCamera,
    };
    use crate::scene::Scene;

    /// One line along x, `radius` thick, with a colour at each end.
    fn line(radius: Option<[f32; 2]>, material: Material) -> Object3D {
        let mut g = BufferGeometry::new();
        g.set_attribute(
            "position",
            BufferAttribute::new(vec![-1.0, 0.0, 0.0, 1.0, 0.0, 0.0], 3),
        );
        g.set_attribute(
            "color",
            BufferAttribute::new(vec![1.0, 0.0, 0.0, 0.0, 0.0, 1.0], 3),
        );
        if let Some(r) = radius {
            g.set_attribute("radius", BufferAttribute::new(r.to_vec(), 1));
        }
        Object3D::line_segments(LineSegments::new(g, material))
    }

    fn wire(width: f32) -> Material {
        let mut m = LineBasicMaterial::new(Color::WHITE);
        m.line_width = width;
        Material::Line(m)
    }

    fn curved() -> RaytraceSettings {
        RaytraceSettings {
            curves: true,
            denoise: false,
            ..RaytraceSettings::default()
        }
    }

    /// From every side a line is as thick as its width, which two crossed
    /// ribbons are not; and the scene knows where it is.
    #[test]
    fn a_line_in_a_scene_is_round_from_every_side() {
        let mut scene = Scene::new();
        scene.add(line(None, wire(0.2)));
        let rt = RaytraceScene::build(&mut scene, &curved());
        assert_eq!((rt.curves.segments.len(), rt.flat_count), (1, 0));
        assert_eq!(
            (rt.tris.len(), rt.shading.len(), rt.tri_tags.len()),
            (1, 1, 1)
        );
        let (lo, hi) = rt.bounds();
        assert!((lo - Vector3::new(-1.1, -0.1, -0.1)).length() < 1e-5 && (hi.x - 1.1).abs() < 1e-5);
        let flat = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        // Two crossed ribbons of two triangles each.
        assert!(flat.curves.is_empty() && flat.flat_count == 4);
        let mut thin = 0;
        for k in 0..48 {
            let turn = k as f32 / 48.0 * std::f32::consts::TAU;
            let from = Vector3::new(0.3, 3.0 * turn.cos(), 3.0 * turn.sin());
            let dir = (Vector3::new(0.3, 0.0, 0.0) - from).normalize();
            let hit = rt.intersect(from, dir, 1e-4, f32::INFINITY).unwrap();
            assert_eq!(hit.instance, CURVE_HIT);
            assert!((hit.t - 2.9).abs() < 1e-5, "{}", hit.t);
            assert!(rt.occluded(from, dir, 1e-4, 10.0) && !rt.occluded(from, dir, 1e-4, 2.89));
            let mut all = Vec::new();
            rt.intersect_all(from, dir, 1e-4, 10.0, &mut all);
            assert_eq!(all.len(), 1);
            // Beside the middle by 0.09: still on the tube, and off at 0.11.
            let side = Vector3::new(0.0, -turn.sin(), turn.cos());
            assert!(rt.intersect(from + side * 0.09, dir, 1e-4, 10.0).is_some());
            assert!(rt.intersect(from + side * 0.11, dir, 1e-4, 10.0).is_none());
            // In a beam, as alone.
            let beamed = rt.intersect_rays(&[(from, dir), (from + side * 0.11, dir)], 1e-4, 10.0);
            assert_eq!((beamed[0], beamed[1]), (Some(hit), None));
            // The ribbons are thinner seen from between them.
            thin += flat
                .intersect(from + side * 0.09, dir, 1e-4, 10.0)
                .is_none() as usize;
        }
        assert!(thin > 8, "{thin}");
    }

    fn render(scene: &mut Scene, settings: &RaytraceSettings, size: usize) -> Vec<f32> {
        let rt = RaytraceScene::build(scene, settings);
        let mut camera = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
        camera.position = Vector3::new(0.0, 0.0, 4.0);
        camera.target = Vector3::ZERO;
        let cam = RtCamera::new(&camera, settings);
        let mut film = Film::new(size as u32, size as u32);
        let mut backend = CpuBackend::new();
        backend
            .render(
                &rt,
                &cam,
                settings,
                &mut film,
                0,
                settings.samples_per_pixel,
            )
            .unwrap();
        film.resolve_hdr()
    }

    /// An unlit line shows its ends' colours, running from one to the
    /// other, over as many rows as it is thick.
    #[test]
    fn a_traced_line_has_its_width_and_its_colours() {
        let mut scene = Scene::new();
        scene.background = Color::BLACK;
        scene.add(line(Some([0.25, 0.25]), wire(0.01)));
        let settings = RaytraceSettings {
            samples_per_pixel: 16,
            ..curved()
        };
        let (size, hdr) = (64, render(&mut scene, &settings, 64));
        let at = |x: usize, y: usize| [hdr[(y * size + x) * 4], hdr[(y * size + x) * 4 + 2]];
        // Red at the left, blue at the right, half of each in the middle.
        let (left, mid, right) = (at(20, 32), at(32, 32), at(44, 32));
        assert!(left[0] > 0.7 && left[1] < 0.3, "{left:?}");
        assert!(right[1] > 0.7 && right[0] < 0.3, "{right:?}");
        assert!(
            (mid[0] - 0.5).abs() < 0.06 && (mid[1] - 0.5).abs() < 0.06,
            "{mid:?}"
        );
        // 0.5 across at a distance of 4 under a 40 degree lens: 0.5 / 2.912
        // of 64 rows, eleven, whatever the line's own width says.
        let rows = (0..size)
            .filter(|&y| at(32, y)[0] + at(32, y)[1] > 0.5)
            .count();
        assert!((10..=12).contains(&rows), "{rows}");
    }

    /// A lit tube of curves is the picture a cylinder of many sides is.
    #[test]
    fn a_lit_curve_shades_as_the_cylinder_it_is() {
        let grey = || {
            let mut m = StandardMaterial::new(Color::new(0.7, 0.7, 0.7));
            (m.roughness, m.metalness) = (0.8, 0.0);
            Material::Standard(m)
        };
        let lit = |scene: &mut Scene| {
            scene.background = Color::BLACK;
            let mut sun = DirectionalLight::new(Color::WHITE, 3.0);
            sun.direction = Vector3::new(-2.0, -3.0, -4.0).normalize();
            scene.add_light(sun);
            scene.add_light(AmbientLight::new(Color::WHITE, 0.2));
        };
        let settings = RaytraceSettings {
            samples_per_pixel: 64,
            max_bounces: 2,
            ..curved()
        };
        let mut curves = Scene::new();
        lit(&mut curves);
        let mut tube = line(Some([0.4, 0.4]), grey());
        if let crate::core::ObjectKind::LineSegments(ls) = &mut tube.kind {
            let mut g = (*ls.geometry).clone();
            g.attributes.remove("color");
            ls.geometry = std::sync::Arc::new(g);
        }
        curves.add(tube);
        let mut meshes = Scene::new();
        lit(&mut meshes);
        let mut cylinder = Object3D::mesh(Mesh::new(
            CylinderGeometry::new(0.4, 0.4, 2.0, 96, 1, true, 0.0, std::f32::consts::TAU),
            grey(),
        ));
        cylinder.quaternion = crate::math::Quaternion::from_axis_angle(
            Vector3::new(0.0, 0.0, 1.0),
            std::f32::consts::FRAC_PI_2,
        );
        meshes.add(cylinder);
        let (a, b) = (
            render(&mut curves, &settings, 48),
            render(&mut meshes, &settings, 48),
        );
        // Over the tube's length, away from its round ends, which the open
        // cylinder does not have.
        let (mut sum, mut off, mut lit_pixels) = (0.0, 0.0, 0);
        for y in 0..48 {
            for x in 14..34 {
                let i = (y * 48 + x) * 4;
                sum += b[i];
                off += (a[i] - b[i]).abs();
                lit_pixels += (b[i] > 0.05) as usize;
            }
        }
        assert!(lit_pixels > 150, "{lit_pixels}");
        assert!(off / sum < 0.04, "{} of {}", off, sum);
    }
}
