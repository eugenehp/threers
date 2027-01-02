//! Camera solving: where the camera was in each frame of a shot, from
//! features followed through it.
//!
//! Give [`solve_camera`] the [`Track`]s of a shot — each a feature's place
//! in the picture, frame by frame, from [`Tracker`](super::Tracker) or
//! marked by hand — and it gives the camera's place and turn in
//! every frame it could work out, where each feature is in space, and the
//! lens if it was not told. Things put at those places in a scene and drawn
//! through that camera then sit in the footage.
//!
//! How it goes: two frames far enough apart are found and the camera's move
//! between them worked out from the features both see; those features are
//! placed in space; then frame by frame the camera is placed by the
//! features already known, new features are placed as more frames see them,
//! and all of it is adjusted together until every feature falls where it
//! was seen.
//!
//! The camera has square pixels and the lens's middle at the picture's. Its
//! distortion — straight lines bowing out or in towards the edges — is
//! none unless given, or found with the rest
//! ([`SolveOptions::distortion`]). The scene must not move, and the camera must, sideways: a camera that only
//! turns shows no depth, and features all on one flat wall in the two first
//! frames cannot start it. The scale of the result is not known from
//! pictures: the two frames it starts from are one unit apart, and
//! [`Solve::rescale`] sets it by anything you have measured.

use super::pose::CameraPose;
use super::tracking::{SolvedCameraClip, SolvedCameraKey};
use threers::cameras::PerspectiveCamera;
use threers::math::Vector3;

type V3 = [f64; 3];
type M3 = [[f64; 3]; 3];

/// One feature followed through a shot.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Track {
    /// The frames it was seen in and where: pixels from the picture's top
    /// left, x to the right and y down. A frame once.
    pub marks: Vec<(u32, [f64; 2])>,
}

/// How a shot is solved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolveOptions {
    /// The picture's size in pixels.
    pub width: u32,
    pub height: u32,
    /// The lens: how far the picture is from the eye, in pixels (its width
    /// in pixels times the focal length over the sensor's width). `None`
    /// finds it, which needs more of a move to go by.
    pub focal: Option<f64>,
    /// How far, in pixels, a feature may fall from where it was seen and
    /// still be believed. Default 2.
    pub outlier: f64,
    /// The two frames to start from, if you know a good pair: far apart,
    /// with many features in both.
    pub keyframes: Option<(u32, u32)>,
    /// Most rounds of adjusting everything together.
    pub rounds: usize,
    /// For the random tries: the same seed solves the same way.
    pub seed: u64,
    /// How the lens stretches the picture from its middle outwards: what a
    /// pinhole would draw at a distance `r` from the middle — `r` in halves
    /// of the picture's diagonal, so 1 at its corners — the lens draws at
    /// `r (1 + k₁ r² + k₂ r⁴)`. Below zero is a barrel, above a pincushion.
    /// The default is none, `Some([0, 0])`; `None` finds both numbers,
    /// which takes a shot whose features reach the picture's edges.
    pub distortion: Option<[f64; 2]>,
}

impl SolveOptions {
    pub fn new(width: u32, height: u32) -> SolveOptions {
        SolveOptions {
            width,
            height,
            focal: None,
            outlier: 2.0,
            keyframes: None,
            rounds: 40,
            seed: 1,
            distortion: Some([0.0; 2]),
        }
    }

    /// A lens whose distortion is known: see
    /// [`distortion`](Self::distortion).
    pub fn distortion(mut self, k1: f64, k2: f64) -> SolveOptions {
        self.distortion = Some([k1, k2]);
        self
    }

    /// A lens whose distortion is to be found.
    pub fn find_distortion(mut self) -> SolveOptions {
        self.distortion = None;
        self
    }

    pub fn focal(mut self, pixels: f64) -> SolveOptions {
        self.focal = Some(pixels);
        self
    }
}

/// Why a shot could not be solved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolveError(pub String);

impl std::fmt::Display for SolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "camera solve: {}", self.0)
    }
}
impl std::error::Error for SolveError {}

/// The camera in one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolvedFrame {
    pub frame: u32,
    pub position: V3,
    /// The camera's own axes in the world, as a scene's camera has them:
    /// its right, its up, and the way it looks from — back.
    pub right: V3,
    pub up: V3,
    pub back: V3,
}

impl SolvedFrame {
    /// A point of the world in this frame's picture, in pixels, as a
    /// pinhole draws it ([`Solve::project`] is as the lens does); nothing
    /// for one behind the camera.
    pub fn project(&self, point: V3, focal: f64, width: u32, height: u32) -> Option<[f64; 2]> {
        let d = sub(point, self.position);
        let depth = -dot(d, self.back);
        (depth > 1e-9).then(|| {
            [
                f64::from(width) * 0.5 + focal * dot(d, self.right) / depth,
                f64::from(height) * 0.5 - focal * dot(d, self.up) / depth,
            ]
        })
    }
}

/// A solved shot.
#[derive(Debug, Clone, PartialEq)]
pub struct Solve {
    pub width: u32,
    pub height: u32,
    /// The lens, in pixels: given or found.
    pub focal: f64,
    /// The lens's distortion, given or found: see
    /// [`SolveOptions::distortion`].
    pub distortion: [f64; 2],
    /// The frames that were solved, in order. One with too few features
    /// that are known is left out.
    pub frames: Vec<SolvedFrame>,
    /// Where each track's feature is, by the track's number; nothing for
    /// one that was not believed or not seen from far enough apart.
    pub points: Vec<Option<V3>>,
    /// How far features fall from where they were seen, in pixels: the root
    /// of the mean square over the marks that were believed.
    pub error: f64,
}

impl Solve {
    /// The angle the picture takes up from top to bottom, in degrees: a
    /// [`PerspectiveCamera`]'s `fov`.
    pub fn fov(&self) -> f32 {
        (2.0 * (f64::from(self.height) * 0.5 / self.focal).atan()).to_degrees() as f32
    }

    fn lens(&self) -> Lens {
        Lens {
            focal: self.focal,
            k: self.distortion,
            radius: 0.5 * f64::from(self.width).hypot(f64::from(self.height)),
        }
    }

    /// Where a point of the world is in a solved frame's picture, in
    /// pixels, as the lens drew it; nothing for one behind the camera.
    pub fn project(&self, at: usize, point: V3) -> Option<[f64; 2]> {
        let (w, h) = (f64::from(self.width), f64::from(self.height));
        let ideal = self.frames[at].project(point, self.focal, self.width, self.height)?;
        let drawn = self
            .lens()
            .distort([ideal[0] - 0.5 * w, ideal[1] - 0.5 * h]);
        Some([drawn[0] + 0.5 * w, drawn[1] + 0.5 * h])
    }

    /// Where a pinhole would have drawn what the lens drew at `pixel`: for
    /// taking the distortion out of footage, or of marks in it.
    pub fn undistort(&self, pixel: [f64; 2]) -> [f64; 2] {
        let (w, h) = (f64::from(self.width), f64::from(self.height));
        let ideal = self
            .lens()
            .undistort([pixel[0] - 0.5 * w, pixel[1] - 0.5 * h]);
        [ideal[0] + 0.5 * w, ideal[1] + 0.5 * h]
    }

    /// Where the lens draws what a pinhole draws at `pixel`: for putting
    /// the distortion into what was rendered, so that it sits in footage
    /// as it was shot.
    pub fn distort(&self, pixel: [f64; 2]) -> [f64; 2] {
        let (w, h) = (f64::from(self.width), f64::from(self.height));
        let drawn = self
            .lens()
            .distort([pixel[0] - 0.5 * w, pixel[1] - 0.5 * h]);
        [drawn[0] + 0.5 * w, drawn[1] + 0.5 * h]
    }

    /// The camera of a solved frame, by its place in [`frames`](Self::frames):
    /// a pinhole, as a renderer's camera is. Where the lens distorts, what
    /// it renders is [`distort`](Self::distort)ed to lie over the footage,
    /// or the footage [`undistort`](Self::undistort)ed to lie under it.
    pub fn camera(&self, at: usize) -> PerspectiveCamera {
        let f = &self.frames[at];
        let v = |p: V3| Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32);
        let aspect = self.width as f32 / self.height as f32;
        let mut camera = PerspectiveCamera::new(self.fov(), aspect, 0.01, 10_000.0);
        camera.position = v(f.position);
        camera.target = v(sub(f.position, f.back));
        camera.up = v(f.up);
        camera
    }

    /// The solved cameras as a clip, at so many frames a second.
    pub fn clip(&self, fps: f32) -> SolvedCameraClip {
        let keys = (0..self.frames.len()).map(|i| SolvedCameraKey {
            time: self.frames[i].frame as f32 / fps,
            pose: CameraPose::from_camera(&self.camera(i)),
        });
        SolvedCameraClip::new(keys.collect())
    }

    /// Makes everything so many times larger about the world's middle:
    /// to set the scale by something measured, give what it should be over
    /// what it is here.
    pub fn rescale(&mut self, by: f64) {
        for f in &mut self.frames {
            f.position = scale(f.position, by);
        }
        for p in self.points.iter_mut().flatten() {
            *p = scale(*p, by);
        }
    }

    /// Moves and turns everything so that `origin` is the world's middle
    /// and `up` its up: a point on the floor, and the floor's way up, as
    /// three features on it give.
    pub fn orient(&mut self, origin: V3, up: V3) {
        let y = unit(up);
        // The turn that takes `up` onto +y by the shortest way.
        let axis = cross(y, [0.0, 1.0, 0.0]);
        let (s, c) = (norm(axis), y[1]);
        let turn = if s < 1e-12 {
            if c > 0.0 {
                identity()
            } else {
                [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]]
            }
        } else {
            rodrigues(scale(axis, s.atan2(c) / s))
        };
        let place = |p: V3| mul_v(&turn, sub(p, origin));
        for f in &mut self.frames {
            f.position = place(f.position);
            f.right = mul_v(&turn, f.right);
            f.up = mul_v(&turn, f.up);
            f.back = mul_v(&turn, f.back);
        }
        for p in self.points.iter_mut().flatten() {
            *p = place(*p);
        }
    }
}

// --- small linear algebra ---------------------------------------------------

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: V3) -> V3 {
    scale(a, 1.0 / norm(a).max(1e-300))
}
fn identity() -> M3 {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
}
fn mul_v(m: &M3, v: V3) -> V3 {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}
fn transpose(m: &M3) -> M3 {
    let mut t = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            t[c][r] = m[r][c];
        }
    }
    t
}
fn mul(a: &M3, b: &M3) -> M3 {
    let bt = transpose(b);
    let mut m = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            m[r][c] = dot(a[r], bt[c]);
        }
    }
    m
}
fn columns(a: V3, b: V3, c: V3) -> M3 {
    transpose(&[a, b, c])
}

/// The turn about an axis by its length, in radians.
fn rodrigues(w: V3) -> M3 {
    let angle = norm(w);
    if angle < 1e-12 {
        return [[1.0, -w[2], w[1]], [w[2], 1.0, -w[0]], [-w[1], w[0], 1.0]];
    }
    let k = scale(w, 1.0 / angle);
    let (s, c) = angle.sin_cos();
    let mut m = [[0.0; 3]; 3];
    for r in 0..3 {
        for col in 0..3 {
            let skew = match (r, col) {
                (0, 1) => -k[2],
                (0, 2) => k[1],
                (1, 0) => k[2],
                (1, 2) => -k[0],
                (2, 0) => -k[1],
                (2, 1) => k[0],
                _ => 0.0,
            };
            let same = if r == col { 1.0 } else { 0.0 };
            m[r][col] = c * same + s * skew + (1.0 - c) * k[r] * k[col];
        }
    }
    m
}

fn inverse(m: &M3) -> Option<M3> {
    let c0 = cross(m[1], m[2]);
    let c1 = cross(m[2], m[0]);
    let c2 = cross(m[0], m[1]);
    let det = dot(m[0], c0);
    if det.abs() < 1e-300 || !det.is_finite() {
        return None;
    }
    Some(transpose(&[
        scale(c0, 1.0 / det),
        scale(c1, 1.0 / det),
        scale(c2, 1.0 / det),
    ]))
}

/// A symmetric matrix's own values and directions, the least value first
/// (Jacobi's turns). `a` is `n × n` by rows.
fn eigen(n: usize, a: &[f64]) -> (Vec<f64>, Vec<Vec<f64>>) {
    let mut a = a.to_vec();
    let mut v = vec![0.0; n * n];
    for i in 0..n {
        v[i * n + i] = 1.0;
    }
    for _ in 0..64 {
        let off: f64 = (0..n)
            .flat_map(|i| (0..i).map(move |j| (i, j)))
            .map(|(i, j)| a[i * n + j] * a[i * n + j])
            .sum();
        let all: f64 = (0..n).map(|i| a[i * n + i] * a[i * n + i]).sum();
        if off <= 1e-26 * all.max(1e-300) {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                let apq = a[p * n + q];
                if apq.abs() < 1e-300 {
                    continue;
                }
                let theta = (a[q * n + q] - a[p * n + p]) / (2.0 * apq);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let t = if theta == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..n {
                    let (akp, akq) = (a[k * n + p], a[k * n + q]);
                    a[k * n + p] = c * akp - s * akq;
                    a[k * n + q] = s * akp + c * akq;
                }
                for k in 0..n {
                    let (apk, aqk) = (a[p * n + k], a[q * n + k]);
                    a[p * n + k] = c * apk - s * aqk;
                    a[q * n + k] = s * apk + c * aqk;
                }
                for k in 0..n {
                    let (vkp, vkq) = (v[k * n + p], v[k * n + q]);
                    v[k * n + p] = c * vkp - s * vkq;
                    v[k * n + q] = s * vkp + c * vkq;
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&i, &j| a[i * n + i].total_cmp(&a[j * n + j]));
    let values = order.iter().map(|&i| a[i * n + i]).collect();
    let vectors = order
        .iter()
        .map(|&i| (0..n).map(|k| v[k * n + i]).collect())
        .collect();
    (values, vectors)
}

/// Solves a symmetric system that should be positive (Cholesky), in place.
/// Says whether it was.
fn solve_positive(n: usize, a: &mut [f64], b: &mut [f64]) -> bool {
    for j in 0..n {
        let mut d = a[j * n + j];
        for k in 0..j {
            d -= a[j * n + k] * a[j * n + k];
        }
        if d.partial_cmp(&1e-300) != Some(std::cmp::Ordering::Greater) {
            return false;
        }
        let d = d.sqrt();
        a[j * n + j] = d;
        for i in j + 1..n {
            let mut s = a[i * n + j];
            for k in 0..j {
                s -= a[i * n + k] * a[j * n + k];
            }
            a[i * n + j] = s / d;
        }
    }
    for i in 0..n {
        let mut s = b[i];
        for k in 0..i {
            s -= a[i * n + k] * b[k];
        }
        b[i] = s / a[i * n + i];
    }
    for i in (0..n).rev() {
        let mut s = b[i];
        for k in i + 1..n {
            s -= a[k * n + i] * b[k];
        }
        b[i] = s / a[i * n + i];
    }
    b.iter().all(|v| v.is_finite())
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n.max(1)
    }
}

// --- two views ----------------------------------------------------------------

/// The matrix that ties a feature's ray in one view to its ray in another,
/// from eight or more pairs of rays (`x`, `y` with depth 1).
fn essential(pairs: &[([f64; 2], [f64; 2])]) -> Option<M3> {
    let mut ata = [0.0; 81];
    for (a, b) in pairs {
        let row = [
            b[0] * a[0],
            b[0] * a[1],
            b[0],
            b[1] * a[0],
            b[1] * a[1],
            b[1],
            a[0],
            a[1],
            1.0,
        ];
        for i in 0..9 {
            for j in 0..9 {
                ata[i * 9 + j] += row[i] * row[j];
            }
        }
    }
    let (_, vectors) = eigen(9, &ata);
    let e = &vectors[0];
    let e = [[e[0], e[1], e[2]], [e[3], e[4], e[5]], [e[6], e[7], e[8]]];
    // The nearest matrix that a real move could give: two equal stretches
    // and none in the third.
    let (u, _, v) = svd(&e)?;
    let d = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]];
    Some(mul(&mul(&u, &d), &transpose(&v)))
}

/// A 3 × 3 matrix as a turn, three stretches (most first) and a turn, both
/// turns proper.
fn svd(m: &M3) -> Option<(M3, V3, M3)> {
    let mtm = mul(&transpose(m), m);
    let flat: Vec<f64> = mtm.iter().flatten().copied().collect();
    let (values, vectors) = eigen(3, &flat);
    let col = |i: usize| [vectors[i][0], vectors[i][1], vectors[i][2]];
    let (v1, v2) = (col(2), col(1));
    let v3 = cross(v1, v2);
    let s = [
        values[2].max(0.0).sqrt(),
        values[1].max(0.0).sqrt(),
        values[0].max(0.0).sqrt(),
    ];
    if s[1] < 1e-12 * s[0].max(1e-300) {
        return None;
    }
    let u1 = unit(mul_v(m, v1));
    let u2 = mul_v(m, v2);
    let u2 = unit(sub(u2, scale(u1, dot(u1, u2))));
    let u3 = cross(u1, u2);
    Some((columns(u1, u2, u3), s, columns(v1, v2, v3)))
}

/// How far a pair of rays is from fitting, squared (Sampson's).
fn misfit(e: &M3, a: [f64; 2], b: [f64; 2]) -> f64 {
    let (a, b) = ([a[0], a[1], 1.0], [b[0], b[1], 1.0]);
    let ea = mul_v(e, a);
    let etb = mul_v(&transpose(e), b);
    let r = dot(b, ea);
    r * r / (ea[0] * ea[0] + ea[1] * ea[1] + etb[0] * etb[0] + etb[1] * etb[1]).max(1e-300)
}

/// A camera: a point of the world is at `r · p + t` before it, x to the
/// right, y down and z ahead.
#[derive(Clone, Copy)]
struct Cam {
    r: M3,
    t: V3,
}

impl Cam {
    fn centre(&self) -> V3 {
        scale(mul_v(&transpose(&self.r), self.t), -1.0)
    }

    fn see(&self, p: V3) -> V3 {
        add(mul_v(&self.r, p), self.t)
    }
}

/// The point nearest to the rays on which some cameras saw a feature, and
/// the widest angle between two of those rays.
fn triangulate(views: &[(Cam, [f64; 2])]) -> Option<(V3, f64)> {
    let mut m = [[0.0; 3]; 3];
    let mut b = [0.0; 3];
    let mut rays = Vec::with_capacity(views.len());
    for (cam, x) in views {
        let d = unit(mul_v(&transpose(&cam.r), [x[0], x[1], 1.0]));
        let c = cam.centre();
        // What is across the ray counts.
        for r in 0..3 {
            for col in 0..3 {
                let p = if r == col { 1.0 } else { 0.0 } - d[r] * d[col];
                m[r][col] += p;
                b[r] += p * c[col];
            }
        }
        rays.push(d);
    }
    let p = mul_v(&inverse(&m)?, b);
    let mut widest = 0.0f64;
    for i in 0..rays.len() {
        for j in 0..i {
            widest = widest.max(norm(cross(rays[i], rays[j])).atan2(dot(rays[i], rays[j])));
        }
    }
    views
        .iter()
        .all(|(cam, _)| cam.see(p)[2] > 1e-9)
        .then_some((p, widest))
}

/// The move between two views from the rays of the features both see: the
/// second camera against the first, which features fit, and how many of
/// those lie well apart in depth.
fn two_views(
    pairs: &[([f64; 2], [f64; 2])],
    limit: f64,
    tries: usize,
    random: &mut Random,
) -> Option<(Cam, Vec<bool>, usize)> {
    if pairs.len() < 8 {
        return None;
    }
    let mut best: Option<(M3, usize)> = None;
    let mut pick = [([0.0; 2], [0.0; 2]); 8];
    for _ in 0..tries {
        for p in &mut pick {
            *p = pairs[random.below(pairs.len())];
        }
        let Some(e) = essential(&pick) else { continue };
        let fit = pairs
            .iter()
            .filter(|p| misfit(&e, p.0, p.1) < limit)
            .count();
        if best.as_ref().is_none_or(|b| fit > b.1) {
            best = Some((e, fit));
        }
    }
    let (e, _) = best?;
    // Again from all that fit.
    let good: Vec<_> = pairs
        .iter()
        .filter(|p| misfit(&e, p.0, p.1) < limit)
        .copied()
        .collect();
    let e = if good.len() >= 8 {
        essential(&good).unwrap_or(e)
    } else {
        e
    };
    let fits: Vec<bool> = pairs.iter().map(|p| misfit(&e, p.0, p.1) < limit).collect();
    let (u, _, v) = svd(&e)?;
    let w = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let turns = [
        mul(&mul(&u, &w), &transpose(&v)),
        mul(&mul(&u, &transpose(&w)), &transpose(&v)),
    ];
    let along = [u[0][2], u[1][2], u[2][2]];
    let first = Cam {
        r: identity(),
        t: [0.0; 3],
    };
    // Of the four moves that fit, the one with the features before both.
    let mut found: Option<(Cam, usize)> = None;
    for r in turns {
        for t in [along, scale(along, -1.0)] {
            let second = Cam { r, t };
            let deep = pairs
                .iter()
                .zip(&fits)
                .filter(|(_, fit)| **fit)
                .filter_map(|(p, _)| triangulate(&[(first, p.0), (second, p.1)]))
                .filter(|(_, angle)| *angle > 2.0f64.to_radians())
                .count();
            if found.as_ref().is_none_or(|f| deep > f.1) {
                found = Some((second, deep));
            }
        }
    }
    let (second, deep) = found?;
    Some((second, fits, deep))
}

// --- the whole shot -------------------------------------------------------------

/// The lens: how what is before the camera falls in the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lens {
    focal: f64,
    /// How the picture is stretched from its middle outwards: see
    /// [`SolveOptions::distortion`].
    k: [f64; 2],
    /// Half the picture's diagonal, in pixels.
    radius: f64,
}

impl Lens {
    /// How many times further from the middle a place is drawn than a
    /// pinhole would draw it, by its distance squared over the radius's.
    fn stretch(&self, rr: f64) -> f64 {
        1.0 + rr * (self.k[0] + rr * self.k[1])
    }

    /// Where the lens draws what a pinhole would draw at `u`, from the
    /// middle in pixels.
    fn distort(&self, u: [f64; 2]) -> [f64; 2] {
        let rr = (u[0] * u[0] + u[1] * u[1]) / (self.radius * self.radius);
        let s = self.stretch(rr);
        [u[0] * s, u[1] * s]
    }

    /// The other way: where a pinhole would draw what the lens drew at `d`.
    fn undistort(&self, d: [f64; 2]) -> [f64; 2] {
        let far = d[0].hypot(d[1]);
        if self.k == [0.0; 2] || far < 1e-12 {
            return d;
        }
        // Newton's steps on how far out it is.
        let mut r = far;
        for _ in 0..30 {
            let rr = r * r / (self.radius * self.radius);
            let slope = self.stretch(rr) + 2.0 * rr * (self.k[0] + 2.0 * self.k[1] * rr);
            if slope.abs() < 1e-9 {
                break;
            }
            let step = (r * self.stretch(rr) - far) / slope;
            r -= step;
            if step.abs() < 1e-13 * (1.0 + r.abs()) {
                break;
            }
        }
        [d[0] * r / far, d[1] * r / far]
    }

    /// The way from the eye to what was seen at a mark: x and y at depth 1.
    fn ray(&self, at: [f64; 2]) -> [f64; 2] {
        let u = self.undistort(at);
        [u[0] / self.focal, u[1] / self.focal]
    }

    /// Where a point before the camera is drawn, from the middle in pixels.
    fn image(&self, x: V3) -> [f64; 2] {
        self.distort([self.focal * x[0] / x[2], self.focal * x[1] / x[2]])
    }

    /// How that place changes with the point, and with the lens: its focal
    /// length and its two numbers of distortion.
    fn rows(&self, x: V3) -> ([[f64; 3]; 2], [[f64; 3]; 2]) {
        let (f, z) = (self.focal, x[2]);
        let n = [x[0] / z, x[1] / z];
        let u = [f * n[0], f * n[1]];
        let r2 = self.radius * self.radius;
        let rr = (u[0] * u[0] + u[1] * u[1]) / r2;
        let s = self.stretch(rr);
        let ds = 2.0 * (self.k[0] + 2.0 * self.k[1] * rr) / r2;
        // The drawn place by the pinhole's.
        let j = [
            [s + ds * u[0] * u[0], ds * u[0] * u[1]],
            [ds * u[0] * u[1], s + ds * u[1] * u[1]],
        ];
        let by_x = [[f / z, 0.0, -u[0] / z], [0.0, f / z, -u[1] / z]];
        let mut by_point = [[0.0; 3]; 2];
        let mut by_lens = [[0.0; 3]; 2];
        for k in 0..2 {
            for c in 0..3 {
                by_point[k][c] = j[k][0] * by_x[0][c] + j[k][1] * by_x[1][c];
            }
            by_lens[k] = [j[k][0] * n[0] + j[k][1] * n[1], u[k] * rr, u[k] * rr * rr];
        }
        (by_point, by_lens)
    }
}

/// A mark: a track seen in a frame, from the picture's middle in pixels.
#[derive(Clone, Copy)]
struct Mark {
    track: usize,
    frame: usize,
    at: [f64; 2],
    /// Not believed any more.
    out: bool,
}

struct Shot {
    marks: Vec<Mark>,
    /// The marks of each frame and of each track.
    of_frame: Vec<Vec<usize>>,
    of_track: Vec<Vec<usize>>,
    cams: Vec<Option<Cam>>,
    points: Vec<Option<V3>>,
    lens: Lens,
}

/// How far a point falls from a mark, in pixels, if it is before the camera.
fn miss(cam: &Cam, p: V3, at: [f64; 2], lens: &Lens) -> Option<[f64; 2]> {
    let c = cam.see(p);
    (c[2] > 1e-9).then(|| {
        let d = lens.image(c);
        [d[0] - at[0], d[1] - at[1]]
    })
}

/// How a mark's place in the picture changes with its camera: a small turn
/// about each axis, then a small move along each. `x` is the point before
/// the camera and `by_point` how the place changes with it.
fn camera_rows(x: V3, by_point: &[[f64; 3]; 2]) -> [[f64; 6]; 2] {
    let mut rows = [[0.0; 6]; 2];
    for k in 0..2 {
        // A turn w moves the point by w × x.
        let a = by_point[k];
        rows[k][..3].copy_from_slice(&cross(x, a));
        rows[k][3..].copy_from_slice(&a);
    }
    rows
}

/// How it changes with the point's place in the world.
fn point_rows(by_point: &[[f64; 3]; 2], r: &M3) -> [[f64; 3]; 2] {
    let rt = transpose(r);
    [mul_v(&rt, by_point[0]), mul_v(&rt, by_point[1])]
}

/// A camera's six numbers and the lens's three.
const SIDE: usize = 9;

impl Shot {
    /// Places a frame's camera by the features it sees that are known,
    /// starting from a camera near it.
    fn place(&mut self, frame: usize, from: Cam, limit: f64) -> bool {
        let seen: Vec<(V3, [f64; 2])> = self.of_frame[frame]
            .iter()
            .map(|&m| &self.marks[m])
            .filter(|m| !m.out)
            .filter_map(|m| self.points[m.track].map(|p| (p, m.at)))
            .collect();
        if seen.len() < 6 {
            return false;
        }
        let lens = self.lens;
        let cost = |cam: &Cam| -> f64 {
            seen.iter()
                .map(|(p, at)| match miss(cam, *p, *at, &lens) {
                    Some(r) => huber(r[0].hypot(r[1]), limit),
                    None => huber(100.0 * limit, limit),
                })
                .sum()
        };
        let mut cam = from;
        let mut now = cost(&cam);
        let mut damp = 1e-3;
        for _ in 0..40 {
            if now <= 1e-12 * seen.len() as f64 {
                break;
            }
            let mut h = [0.0; 36];
            let mut g = [0.0; 6];
            for (p, at) in &seen {
                let c = cam.see(*p);
                if c[2] <= 1e-9 {
                    continue;
                }
                let d = lens.image(c);
                let r = [d[0] - at[0], d[1] - at[1]];
                let w = weight(r[0].hypot(r[1]), limit);
                let rows = camera_rows(c, &lens.rows(c).0);
                for (row, r) in rows.iter().zip(r) {
                    for i in 0..6 {
                        g[i] += w * row[i] * r;
                        for j in 0..6 {
                            h[i * 6 + j] += w * row[i] * row[j];
                        }
                    }
                }
            }
            let mut moved = false;
            for _ in 0..8 {
                let mut a = h;
                for i in 0..6 {
                    a[i * 6 + i] *= 1.0 + damp;
                    a[i * 6 + i] += 1e-12;
                }
                let mut step = g.map(|v| -v);
                if solve_positive(6, &mut a, &mut step) {
                    let turn = rodrigues([step[0], step[1], step[2]]);
                    let next = Cam {
                        r: mul(&turn, &cam.r),
                        t: add(mul_v(&turn, cam.t), [step[3], step[4], step[5]]),
                    };
                    let then = cost(&next);
                    if then < now {
                        let small = now - then < 1e-10 * now.max(1e-300);
                        cam = next;
                        now = then;
                        damp = (damp / 3.0).max(1e-9);
                        moved = !small;
                        break;
                    }
                }
                damp *= 4.0;
            }
            if !moved {
                break;
            }
        }
        let fit = seen
            .iter()
            .filter(|(p, at)| {
                miss(&cam, *p, *at, &lens).is_some_and(|r| r[0].hypot(r[1]) < 3.0 * limit)
            })
            .count();
        if fit < 6 || fit * 2 < seen.len() {
            return false;
        }
        self.cams[frame] = Some(cam);
        true
    }

    /// Places every feature that two or more placed cameras see from far
    /// enough apart and that is not placed yet.
    fn place_points(&mut self, limit: f64) {
        for track in 0..self.points.len() {
            if self.points[track].is_some() {
                continue;
            }
            let seen: Vec<(Cam, [f64; 2])> = self.of_track[track]
                .iter()
                .map(|&m| &self.marks[m])
                .filter(|m| !m.out)
                .filter_map(|m| self.cams[m.frame].map(|c| (c, m.at)))
                .collect();
            if seen.len() < 2 {
                continue;
            }
            let views: Vec<(Cam, [f64; 2])> = seen
                .iter()
                .map(|(c, at)| (*c, self.lens.ray(*at)))
                .collect();
            let Some((p, angle)) = triangulate(&views) else {
                continue;
            };
            let fits = seen.iter().all(|(cam, at)| {
                miss(cam, p, *at, &self.lens).is_some_and(|r| r[0].hypot(r[1]) < 2.0 * limit)
            });
            if fits && angle > 1.5f64.to_radians() {
                self.points[track] = Some(p);
            }
        }
    }

    /// Adjusts every placed camera but `held`, every placed feature and
    /// what is `free` of the lens — its focal length and its two numbers of
    /// distortion — so that features fall where they were seen. Gives the
    /// root mean square of what is left, in pixels.
    fn adjust(&mut self, held: usize, free: [bool; 3], limit: f64, rounds: usize) -> f64 {
        let frames = self.cams.len();
        let mut slot = vec![usize::MAX; frames];
        let mut n = 0;
        for f in 0..frames {
            if self.cams[f].is_some() && f != held {
                slot[f] = n;
                n += 6;
            }
        }
        // Where each of the lens's numbers is among the unknowns.
        let mut lens_at = [usize::MAX; 3];
        for g in 0..3 {
            if free[g] {
                lens_at[g] = n;
                n += 1;
            }
        }
        if n == 0 {
            return self.error(limit);
        }
        // An unknown of a mark's nine, among all: none if it is not free.
        let index = |at: usize, i: usize| {
            if i >= 6 {
                lens_at[i - 6]
            } else if at == usize::MAX {
                usize::MAX
            } else {
                at + i
            }
        };
        let mut damp = 1e-3;
        let mut now = self.cost(limit);
        // Under a millionth of a pixel a mark there is nothing left to gain.
        let done = 1e-12 * self.marks.len() as f64;
        for _ in 0..rounds {
            if now <= done {
                break;
            }
            // The cameras' and lens's part, with the features' folded in.
            let mut s = vec![0.0; n * n];
            let mut rhs = vec![0.0; n];
            // For each feature: its own part turned over, its pull, and
            // how it ties to the rest.
            type Ties = Vec<(usize, [[f64; 3]; SIDE])>;
            let mut kept: Vec<(usize, M3, V3, Ties)> = Vec::new();
            for track in 0..self.points.len() {
                let Some(p) = self.points[track] else {
                    continue;
                };
                let mut c = [[0.0; 3]; 3];
                let mut gp = [0.0; 3];
                let mut ties: Vec<(usize, [[f64; 3]; SIDE])> = Vec::new();
                for &m in &self.of_track[track] {
                    let mark = self.marks[m];
                    let Some(cam) = self.cams[mark.frame].filter(|_| !mark.out) else {
                        continue;
                    };
                    let x = cam.see(p);
                    if x[2] <= 1e-9 {
                        continue;
                    }
                    let d = self.lens.image(x);
                    let r = [d[0] - mark.at[0], d[1] - mark.at[1]];
                    let w = weight(r[0].hypot(r[1]), limit);
                    let (by_point, by_lens) = self.lens.rows(x);
                    let cam_rows = camera_rows(x, &by_point);
                    let point_rows = point_rows(&by_point, &cam.r);
                    let at = slot[mark.frame];
                    let mut side = [[0.0; SIDE]; 2];
                    for k in 0..2 {
                        side[k][..6].copy_from_slice(&cam_rows[k]);
                        side[k][6..].copy_from_slice(&by_lens[k]);
                    }
                    let mut tie = [[0.0; 3]; SIDE];
                    for k in 0..2 {
                        for i in 0..SIDE {
                            let a = index(at, i);
                            if a == usize::MAX {
                                continue;
                            }
                            rhs[a] -= w * side[k][i] * r[k];
                            for j in 0..SIDE {
                                let b = index(at, j);
                                if b != usize::MAX {
                                    s[a * n + b] += w * side[k][i] * side[k][j];
                                }
                            }
                            for j in 0..3 {
                                tie[i][j] += w * side[k][i] * point_rows[k][j];
                            }
                        }
                        for i in 0..3 {
                            gp[i] += w * point_rows[k][i] * r[k];
                            for j in 0..3 {
                                c[i][j] += w * point_rows[k][i] * point_rows[k][j];
                            }
                        }
                    }
                    ties.push((at, tie));
                }
                if ties.len() < 2 {
                    continue;
                }
                for (i, row) in c.iter_mut().enumerate() {
                    row[i] = row[i] * (1.0 + damp) + 1e-12;
                }
                let Some(ci) = inverse(&c) else { continue };
                kept.push((track, ci, gp, ties));
            }
            for i in 0..n {
                s[i * n + i] = s[i * n + i] * (1.0 + damp) + 1e-12;
            }
            for (_, ci, gp, ties) in &kept {
                for (at_a, tie_a) in ties {
                    // tie · c⁻¹, a row for each of its nine.
                    let mut half = [[0.0; 3]; SIDE];
                    for i in 0..SIDE {
                        for j in 0..3 {
                            half[i][j] = (0..3).map(|k| tie_a[i][k] * ci[k][j]).sum();
                        }
                    }
                    for (i, half) in half.iter().enumerate() {
                        let a = index(*at_a, i);
                        if a == usize::MAX {
                            continue;
                        }
                        rhs[a] += dot(*half, *gp);
                        for (at_b, tie_b) in ties {
                            for (j, tie) in tie_b.iter().enumerate() {
                                let b = index(*at_b, j);
                                if b != usize::MAX {
                                    s[a * n + b] -= dot(*half, *tie);
                                }
                            }
                        }
                    }
                }
            }
            let mut step = rhs.clone();
            let mut tried = s.clone();
            if !solve_positive(n, &mut tried, &mut step) {
                damp *= 10.0;
                if damp > 1e12 {
                    break;
                }
                continue;
            }
            let before = (self.cams.clone(), self.points.clone(), self.lens);
            for f in 0..frames {
                let at = slot[f];
                if at == usize::MAX {
                    continue;
                }
                let cam = self.cams[f].as_mut().expect("has a slot");
                let turn = rodrigues([step[at], step[at + 1], step[at + 2]]);
                cam.r = mul(&turn, &cam.r);
                cam.t = add(
                    mul_v(&turn, cam.t),
                    [step[at + 3], step[at + 4], step[at + 5]],
                );
            }
            for (track, ci, gp, ties) in &kept {
                // −c⁻¹ (pull + tiesᵀ · step).
                let mut pull = *gp;
                for (at, tie) in ties {
                    for (i, tie) in tie.iter().enumerate() {
                        let a = index(*at, i);
                        if a != usize::MAX {
                            pull = add(pull, scale(*tie, step[a]));
                        }
                    }
                }
                let p = self.points[*track].as_mut().expect("kept");
                *p = sub(*p, mul_v(ci, pull));
            }
            if free[0] {
                self.lens.focal = (self.lens.focal + step[lens_at[0]]).max(1e-3);
            }
            for g in 1..3 {
                if free[g] {
                    self.lens.k[g - 1] += step[lens_at[g]];
                }
            }
            let then = self.cost(limit);
            if then < now {
                let small = now - then < 1e-9 * now.max(1e-300);
                now = then;
                damp = (damp / 3.0).max(1e-10);
                if small {
                    break;
                }
            } else {
                (self.cams, self.points, self.lens) = before;
                damp *= 4.0;
                if damp > 1e12 {
                    break;
                }
            }
        }
        self.error(limit)
    }

    fn each_miss(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        self.marks.iter().enumerate().filter_map(|(i, m)| {
            let cam = self.cams[m.frame].filter(|_| !m.out)?;
            let p = self.points[m.track]?;
            let far = match miss(&cam, p, m.at, &self.lens) {
                Some(r) => r[0].hypot(r[1]),
                None => f64::MAX,
            };
            Some((i, far))
        })
    }

    fn cost(&self, limit: f64) -> f64 {
        self.each_miss()
            .map(|(_, far)| huber(far.min(1e6), limit))
            .sum()
    }

    /// The root mean square of the misses that are believed.
    fn error(&self, limit: f64) -> f64 {
        let near: Vec<f64> = self
            .each_miss()
            .map(|m| m.1)
            .filter(|far| *far < 3.0 * limit)
            .collect();
        (near.iter().map(|f| f * f).sum::<f64>() / near.len().max(1) as f64).sqrt()
    }

    /// Stops believing the marks that fall far from their features, and
    /// the features left with fewer than two.
    fn reject(&mut self, limit: f64) {
        let far: Vec<usize> = self
            .each_miss()
            .filter(|m| m.1 > 3.0 * limit)
            .map(|m| m.0)
            .collect();
        for m in far {
            self.marks[m].out = true;
        }
        for track in 0..self.points.len() {
            let left = self.of_track[track]
                .iter()
                .filter(|&&m| !self.marks[m].out && self.cams[self.marks[m].frame].is_some())
                .count();
            if left < 2 {
                self.points[track] = None;
            }
        }
    }
}

/// Huber's loss: a square near, a line far.
fn huber(far: f64, limit: f64) -> f64 {
    if far <= limit {
        0.5 * far * far
    } else {
        limit * (far - 0.5 * limit)
    }
}

fn weight(far: f64, limit: f64) -> f64 {
    if far <= limit {
        1.0
    } else {
        limit / far
    }
}

/// Solves a shot from its tracks: see the [module](self).
///
/// # Errors
/// If there are too few tracks, no two frames to start from — too few
/// features in common, or no sideways move between any — or the solve
/// falls apart.
pub fn solve_camera(tracks: &[Track], options: &SolveOptions) -> Result<Solve, SolveError> {
    let focals: Vec<f64> = match options.focal {
        Some(f) if f > 0.0 => vec![f],
        Some(_) => return Err(SolveError("the focal length must be above zero".into())),
        // Wide to long; each is tried and adjusted, and the best kept.
        None => [0.6, 1.0, 1.6, 2.6]
            .iter()
            .map(|k| k * f64::from(options.width.max(options.height)))
            .collect(),
    };
    let radius = 0.5 * f64::from(options.width).hypot(f64::from(options.height));
    let limit = options.outlier.max(1e-3);
    let focal_free = options.focal.is_none();
    // The best of a solve for each focal length to start from.
    let best_of = |k: [f64; 2], free: [bool; 3], limit: f64| {
        let mut best: Option<Solve> = None;
        let mut why = SolveError("there is nothing to solve".into());
        for &focal in &focals {
            match solve_with(tracks, options, Lens { focal, k, radius }, free, limit) {
                Ok(solve) => {
                    // More of the shot first, then the closer fit.
                    let better = best.as_ref().is_none_or(|b| {
                        let (new, old) = (solve.frames.len(), b.frames.len());
                        new * 9 > old * 10 || (new * 10 >= old * 9 && solve.error < b.error)
                    });
                    if better {
                        best = Some(solve);
                    }
                }
                Err(e) => why = e,
            }
        }
        best.ok_or(why)
    };
    if let Some(k) = options.distortion {
        return best_of(k, [focal_free, false, false], limit);
    }
    // The distortion is not known. Until it is, marks are far from where a
    // pinhole would have them, more the further out: a first solve believes
    // marks that far off and finds the distortion, and a second, knowing
    // it, is as strict as was asked.
    let rough = best_of([0.0; 2], [focal_free, true, true], limit.max(0.02 * radius))?;
    let lens = Lens {
        focal: rough.focal,
        k: rough.distortion,
        radius,
    };
    solve_with(tracks, options, lens, [focal_free, true, true], limit).or(Ok(rough))
}

fn solve_with(
    tracks: &[Track],
    options: &SolveOptions,
    lens: Lens,
    free: [bool; 3],
    limit: f64,
) -> Result<Solve, SolveError> {
    let (cx, cy) = (
        f64::from(options.width) * 0.5,
        f64::from(options.height) * 0.5,
    );
    let mut numbers: Vec<u32> = tracks
        .iter()
        .flat_map(|t| t.marks.iter().map(|m| m.0))
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    if numbers.len() < 2 || tracks.len() < 8 {
        return Err(SolveError(
            "a solve needs eight tracks over two frames or more".into(),
        ));
    }
    let frame_of = |n: u32| numbers.binary_search(&n).expect("collected above");
    let mut shot = Shot {
        marks: Vec::new(),
        of_frame: vec![Vec::new(); numbers.len()],
        of_track: vec![Vec::new(); tracks.len()],
        cams: vec![None; numbers.len()],
        points: vec![None; tracks.len()],
        lens,
    };
    for (t, track) in tracks.iter().enumerate() {
        for (n, at) in &track.marks {
            let frame = frame_of(*n);
            if !at[0].is_finite() || !at[1].is_finite() {
                continue;
            }
            if shot.of_track[t]
                .iter()
                .any(|&m| shot.marks[m].frame == frame)
            {
                continue;
            }
            shot.of_frame[frame].push(shot.marks.len());
            shot.of_track[t].push(shot.marks.len());
            shot.marks.push(Mark {
                track: t,
                frame,
                at: [at[0] - cx, at[1] - cy],
                out: false,
            });
        }
    }
    let mut random = Random(options.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    // The rays of the features two frames both see, with their tracks.
    let common = |shot: &Shot, a: usize, b: usize| {
        let mut in_a = vec![None; tracks.len()];
        for &m in &shot.of_frame[a] {
            in_a[shot.marks[m].track] = Some(shot.marks[m].at);
        }
        let mut pairs = Vec::new();
        let mut which = Vec::new();
        for &m in &shot.of_frame[b] {
            let mark = shot.marks[m];
            if let Some(at) = in_a[mark.track] {
                pairs.push((lens.ray(at), lens.ray(mark.at)));
                which.push(mark.track);
            }
        }
        (pairs, which)
    };
    let fit = (limit / lens.focal) * (limit / lens.focal);
    // The two frames to start from: those whose features lie best apart.
    let candidates: Vec<(usize, usize)> = match options.keyframes {
        Some((a, b)) => {
            let find = |n: u32| {
                numbers
                    .binary_search(&n)
                    .map_err(|_| SolveError(format!("no track has a mark in frame {n}")))
            };
            vec![(find(a)?, find(b)?)]
        }
        None => {
            let count = numbers.len().min(10);
            let picks: Vec<usize> = (0..count)
                .map(|i| i * (numbers.len() - 1) / (count - 1).max(1))
                .collect();
            // The likeliest first: many features in common that have moved
            // far. Working a pair out is the cost, so a few are, and the
            // rest only if none of those will do.
            let mut all = Vec::new();
            for (i, &a) in picks.iter().enumerate() {
                for &b in &picks[i + 1..] {
                    let (pairs, _) = common(&shot, a, b);
                    if pairs.len() < 8 {
                        continue;
                    }
                    let mut moved: Vec<f64> = pairs
                        .iter()
                        .map(|(p, q)| (p[0] - q[0]).hypot(p[1] - q[1]))
                        .collect();
                    moved.sort_by(f64::total_cmp);
                    let score = pairs.len().min(100) as f64 * moved[moved.len() / 2].min(0.3);
                    all.push((score, a, b));
                }
            }
            all.sort_by(|x, y| y.0.total_cmp(&x.0));
            all.into_iter().map(|c| (c.1, c.2)).collect()
        }
    };
    let mut start: Option<(usize, usize, usize)> = None;
    for (tried, (a, b)) in candidates.into_iter().enumerate() {
        if tried >= 4 && start.is_some() {
            break;
        }
        let (pairs, _) = common(&shot, a, b);
        if pairs.len() < 8 {
            continue;
        }
        let Some((_, _, deep)) = two_views(&pairs, fit, 60, &mut random) else {
            continue;
        };
        if deep >= 8 && start.is_none_or(|s| deep > s.2) {
            start = Some((a, b, deep));
        }
    }
    let Some((a, b, _)) = start else {
        return Err(SolveError(
            "no two frames share eight features seen from far enough apart".into(),
        ));
    };
    let (pairs, which) = common(&shot, a, b);
    let Some((second, fits, _)) = two_views(&pairs, fit, 400, &mut random) else {
        return Err(SolveError(
            "the two first frames do not fit together".into(),
        ));
    };
    let first = Cam {
        r: identity(),
        t: [0.0; 3],
    };
    shot.cams[a] = Some(first);
    shot.cams[b] = Some(second);
    for ((pair, track), fit) in pairs.iter().zip(&which).zip(&fits) {
        if !fit {
            continue;
        }
        if let Some((p, angle)) = triangulate(&[(first, pair.0), (second, pair.1)])
            && angle > 1.0f64.to_radians()
        {
            shot.points[*track] = Some(p);
        }
    }
    let held = [false; 3];
    shot.adjust(a, held, limit, options.rounds.min(15));
    shot.reject(limit);
    // The other frames, each next to one that is placed, the one that sees
    // most of what is known first.
    let mut since = 0;
    let mut placed = 2;
    // The distortion shows once there are cameras enough to tell it from
    // where they are; the focal length is left for the end.
    let early = |placed: usize| [false, free[1] && placed >= 6, free[2] && placed >= 6];
    // How often a frame could not be placed: it is tried again, after
    // others, when more is known, and left out the third time.
    let mut failed = vec![0usize; numbers.len()];
    loop {
        let mut next: Option<(usize, usize, usize)> = None;
        for f in (0..numbers.len()).filter(|&f| shot.cams[f].is_none() && failed[f] < 3) {
            let near = (0..numbers.len())
                .filter(|&g| shot.cams[g].is_some())
                .min_by_key(|&g| g.abs_diff(f));
            let known = shot.of_frame[f]
                .iter()
                .filter(|&&m| !shot.marks[m].out && shot.points[shot.marks[m].track].is_some())
                .count();
            let Some(near) = near else { continue };
            // Near a placed frame first: its camera is where this one starts.
            let rank = known.min(40) * 1000 / (1 + near.abs_diff(f)) / (1 + 100 * failed[f]);
            if known >= 6 && next.is_none_or(|n| rank > n.2) {
                next = Some((f, near, rank));
            }
        }
        let Some((f, near, _)) = next else { break };
        let from = shot.cams[near].expect("placed");
        if !shot.place(f, from, limit) {
            failed[f] += 1;
            if failed[f] == 3 {
                let marks = shot.of_frame[f].clone();
                for m in marks {
                    shot.marks[m].out = true;
                }
            } else {
                shot.adjust(a, early(placed), limit, 6);
                shot.reject(limit);
                shot.place_points(limit);
            }
            continue;
        }
        placed += 1;
        shot.place_points(limit);
        since += 1;
        if since >= 8 {
            since = 0;
            shot.adjust(a, early(placed), limit, 6);
            shot.reject(limit);
            shot.place_points(limit);
        }
    }
    shot.adjust(a, free, limit, options.rounds);
    shot.reject(limit);
    shot.place_points(limit);
    let error = shot.adjust(a, free, limit, options.rounds);
    if !error.is_finite() {
        return Err(SolveError("the solve fell apart".into()));
    }
    // The two first frames one unit apart.
    let apart = norm(sub(
        shot.cams[b].expect("placed").centre(),
        shot.cams[a].expect("placed").centre(),
    ));
    let unit_length = if apart > 1e-12 { 1.0 / apart } else { 1.0 };
    let frames = (0..numbers.len())
        .filter_map(|f| {
            let cam = shot.cams[f]?;
            // The camera's rows are its right, its down and its ahead.
            Some(SolvedFrame {
                frame: numbers[f],
                position: scale(cam.centre(), unit_length),
                right: cam.r[0],
                up: scale(cam.r[1], -1.0),
                back: scale(cam.r[2], -1.0),
            })
        })
        .collect();
    Ok(Solve {
        width: options.width,
        height: options.height,
        focal: shot.lens.focal,
        distortion: shot.lens.k,
        frames,
        points: shot
            .points
            .iter()
            .map(|p| p.map(|p| scale(p, unit_length)))
            .collect(),
        error,
    })
}

#[cfg(test)]
mod tests;
