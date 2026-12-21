//! Virtual shadow maps: which pages of a directional light's shadow a view
//! needs, where each lives in the pool, and which have to be drawn again.
//!
//! No GPU types here; `renderer/vsm.rs` draws what this asks for, and the
//! shader's half is `vsm_shadow` in `shader.rs`.
//!
//! A light's shadow is a *clipmap*: levels of the same number of texels, each
//! covering twice the width of the one before. A point is looked up in the
//! level whose texels are about the size of the pixel it lands in, so the
//! shadow is as sharp as the picture at any distance. Drawn whole, that would
//! be gigabytes of depth; but a view touches only a few hundred [pages](PAGE_TEXELS)
//! of it, and only those with a caster over them hold anything.
//!
//! A page's place is fixed in the world, not in the view: page `(x, y)` of a
//! level is the same square of the light's plane wherever the camera is. That
//! is what makes a page worth keeping. A moving camera finds most of its
//! pages already drawn, and a moving caster spoils only the pages it was over
//! and the ones it is over now. Nothing tracks either: a page remembers a sum
//! of the hashes of the casters over it, and is drawn again when that differs.
//!
//! Which pages a view needs is worked out from the camera rather than read
//! back from its depth buffer: the slice of the frustum that looks in a level,
//! cut to the boxes round what receives a shadow, projected along the light.
//! It is an upper bound (it counts what a wall hides) but it is never late,
//! so there is no frame with a page missing.

use crate::math::{Matrix4, Sphere, Vector3};
use std::collections::HashMap;

/// A page's side in the pool, texels, its border included.
pub(crate) const PAGE_TEXELS: u32 = 128;
/// A page's side without its border: one texel each side, so a bilinear
/// comparison at a page's edge reads its neighbour's texels from its own slot.
pub(crate) const PAGE_INNER: u32 = PAGE_TEXELS - 2;
/// Pages across a level.
pub(crate) const GRID: usize = 32;
const CELLS: usize = GRID * GRID;
/// The most levels a light has.
pub(crate) const MAX_LEVELS: usize = 12;
/// The most lights with virtual shadows in one frame; any more keep their
/// ordinary ones.
pub(crate) const MAX_LIGHTS: usize = 4;

/// A light's part of the table, in cells of four words: its matrix (4), three
/// cells of settings, a cell a level, then a word a page.
const HEAD_CELLS: usize = 7;
const LEVEL_CELL: usize = HEAD_CELLS;
const PAGE_CELL: usize = LEVEL_CELL + MAX_LEVELS;
/// Cells a light takes in the table (the shader's `VSM_LIGHT_CELLS`).
pub(crate) const LIGHT_CELLS: usize = PAGE_CELL + MAX_LEVELS * CELLS / 4;
/// The table's size in the light buffer.
pub(crate) const TABLE_BYTES: u64 = (MAX_LIGHTS * LIGHT_CELLS * 16) as u64;

/// A page's word: not in the pool (look in a coarser level), no caster over it
/// (lit, with nothing to look up), or its slot plus two.
const MISSING: u32 = 0;
const EMPTY: u32 = 1;
const FIRST_SLOT: u32 = 2;

/// What the last render's virtual shadow maps did
/// ([`Renderer::virtual_shadow_stats`](crate::Renderer::virtual_shadow_stats)).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VirtualShadowStats {
    /// Directional lights shadowed this way.
    pub lights: u32,
    /// Pages the view needed that had a caster over them.
    pub needed: u32,
    /// Of those, how many were drawn this render. The rest were still good.
    pub drawn: u32,
    /// Pages the pool holds.
    pub capacity: u32,
    /// How many levels coarser than asked the shadows were drawn, for the
    /// pages to fit the pool. A larger `map_size` brings it back to 0.
    pub coarsened: u32,
    /// Needed pages the pool had no room for even so: lit.
    pub missing: u32,
}

/// The camera the pages are for.
pub(crate) struct View {
    pub view: Matrix4,
    pub projection: Matrix4,
    pub near: f32,
    pub far: f32,
    /// The picture's height in pixels.
    pub height: f32,
}

/// One light to shadow.
#[derive(Clone, Copy)]
pub(crate) struct Light {
    pub dir: Vector3,
    pub settings: crate::lights::VirtualShadow,
    /// How far from a point its filter reads: texels, and world units.
    pub margin_texels: f32,
    pub margin_world: f32,
    /// How far toward the light a caster can stand.
    pub camera_far: f32,
    /// `[depth bias (world), normal bias, filter radius (texels), light angle]`,
    /// handed to the shader.
    pub params: [f32; 4],
}

/// Something that casts, or one instance of it.
pub(crate) struct CasterBounds {
    /// Which draw; a page lists these.
    pub draw: u32,
    /// `None` for one whose extent is not known, which is over every page.
    pub bounds: Option<Sphere>,
    /// Everything its depth depends on, or `None` when that cannot be told:
    /// its pages are drawn every time.
    pub hash: Option<u64>,
}

/// The corners of a box round something shadows fall on, any way up: corner
/// `i` at the far end of axis `b` where bit `b` of `i` is set.
pub(crate) type Receiver = [Vector3; 8];

/// Which pages already in the pool are drawn again.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Refresh {
    /// None: `shadow_map.auto_update` is off. A page the pool does not
    /// hold is still drawn, or there would be nothing to look up.
    Never,
    /// Those whose casters are not what they were.
    Changed,
    /// All the view needs.
    All,
}

/// A page to draw.
pub(crate) struct PageDraw {
    pub slot: u32,
    /// World to clip, the page's border included.
    pub vp: [f32; 16],
    /// The draws over it.
    pub casters: Vec<u32>,
}

pub(crate) struct Plan {
    /// The lights' tables, [`LIGHT_CELLS`] cells each, as the shader reads them.
    pub table: Vec<u32>,
    pub pages: Vec<PageDraw>,
    pub stats: VirtualShadowStats,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PageKey {
    /// The light's frame: direction, depth range and texel size.
    light: u64,
    level: u8,
    x: i32,
    y: i32,
}

#[derive(Clone, Copy, Default)]
struct Slot {
    key: Option<PageKey>,
    content: u64,
    used: u64,
}

/// The pool's slots and what is in them.
#[derive(Default)]
pub(crate) struct PageCache {
    slots: Vec<Slot>,
    at: HashMap<PageKey, u32>,
    clock: u64,
}

/// What is over one page.
#[derive(Clone, Copy, Default)]
struct Cell {
    content: u64,
    casters: u32,
    unknown: bool,
}

/// A light's plane: right, up, and back toward the light.
struct Frame {
    axes: [[f64; 3]; 3],
    /// The point of the plane the shader's coordinates count from, near the
    /// camera so they stay small.
    anchor: [f64; 2],
    /// Depth 0 (nearest the light) and the range's length.
    top: f64,
    range: f64,
    extent0: f64,
    key: u64,
}

/// One level's window of pages for this view.
struct Level {
    origin: [i32; 2],
    /// The slice of the view that looks here: its corners, numbered as a
    /// [`Receiver`]'s, and the view depths it lies between.
    slice: [[f64; 3]; 8],
    depths: [f64; 2],
    needed: Vec<bool>,
    cells: Vec<Cell>,
}

fn mix(h: u64, x: u64) -> u64 {
    (h.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn wide(v: Vector3) -> [f64; 3] {
    [v.x as f64, v.y as f64, v.z as f64]
}

impl Frame {
    fn new(light: &Light, eye: Vector3) -> Self {
        let dir = light.dir.normalize();
        // The same frame `cascade_frusta` takes.
        let up = if dir.y.abs() > 0.99 {
            Vector3::new(1.0, 0.0, 0.0)
        } else {
            Vector3::UP
        };
        let e = Matrix4::look_at(Vector3::ZERO, dir, up).elements;
        let axes = [0, 1, 2].map(|r| [e[r] as f64, e[4 + r] as f64, e[8 + r] as f64]);
        let extent0 = light.settings.first_extent.max(1e-3) as f64;
        let widest = extent0 * (1u64 << (levels(light) - 1)) as f64;
        // The depth range moves with the camera, but in steps: every page's
        // depths are measured from it, so moving it spoils them all.
        let step = widest * 0.5;
        let eye = wide(eye);
        let middle = (dot(axes[2], eye) / step).round() * step;
        let half = widest * 1.25 + light.camera_far.max(0.0) as f64;
        let mut key = 0xcbf2_9ce4_8422_2325;
        for v in axes.iter().flatten().chain(&[middle, half, extent0]) {
            key = mix(key, v.to_bits());
        }
        Self {
            axes,
            anchor: [0, 1].map(|i| (dot(axes[i], eye) / extent0).round() * extent0),
            top: middle + half,
            range: 2.0 * half,
            extent0,
            key,
        }
    }

    fn page(&self, level: usize) -> f64 {
        self.extent0 * (1u64 << level) as f64 / GRID as f64
    }

    fn texel(&self, level: usize) -> f64 {
        self.page(level) / PAGE_INNER as f64
    }

    fn plane(&self, p: Vector3) -> [f64; 2] {
        self.along(wide(p))
    }

    /// Projected along the light.
    fn along(&self, p: [f64; 3]) -> [f64; 2] {
        [dot(self.axes[0], p), dot(self.axes[1], p)]
    }

    /// World to: the plane, counted from the anchor; depth, 0 to 1.
    fn matrix(&self) -> [f32; 16] {
        let [x, y, z] = self.axes;
        let d = -1.0 / self.range;
        let mut m = [0.0; 16];
        for c in 0..3 {
            m[4 * c] = x[c] as f32;
            m[4 * c + 1] = y[c] as f32;
            m[4 * c + 2] = (z[c] * d) as f32;
        }
        m[12] = -self.anchor[0] as f32;
        m[13] = -self.anchor[1] as f32;
        m[14] = (self.top / self.range) as f32;
        m[15] = 1.0;
        m
    }

    /// World to the clip space of page `(x, y)` and its border.
    fn page_matrix(&self, level: usize, x: i32, y: i32) -> [f32; 16] {
        let mut m = self.matrix();
        let page = self.page(level);
        let s = 2.0 / (self.texel(level) * PAGE_TEXELS as f64);
        for c in 0..3 {
            m[4 * c] = (self.axes[0][c] * s) as f32;
            m[4 * c + 1] = (self.axes[1][c] * s) as f32;
        }
        m[12] = (-(x as f64 + 0.5) * page * s) as f32;
        m[13] = (-(y as f64 + 0.5) * page * s) as f32;
        m
    }
}

fn levels(light: &Light) -> usize {
    (light.settings.levels as usize).clamp(1, MAX_LEVELS)
}

/// A pixel's size in the world at view depth `d`, as `[a, b]`: `a * d + b`.
fn pixel_size(view: &View) -> [f64; 2] {
    let e = &view.projection.elements;
    let at_one = 2.0 / (e[5].abs().max(1e-9) as f64 * view.height.max(1.0) as f64);
    if e[11].abs() > 0.5 {
        [at_one, 0.0]
    } else {
        [0.0, at_one]
    }
}

/// The convex hull of a few points, counter-clockwise.
fn hull(mut p: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let turns_left = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) > 0.0
    };
    let half = |points: &mut dyn Iterator<Item = [f64; 2]>| {
        let mut h: Vec<[f64; 2]> = Vec::new();
        for c in points {
            while h.len() >= 2 && !turns_left(h[h.len() - 2], h[h.len() - 1], c) {
                h.pop();
            }
            h.push(c);
        }
        h.pop();
        h
    };
    let mut lower = half(&mut p.iter().copied());
    lower.extend(half(&mut p.iter().rev().copied()));
    lower
}

/// Whether a convex polygon and a rectangle meet. May say yes to a near miss.
fn meets(hull: &[[f64; 2]], min: [f64; 2], max: [f64; 2]) -> bool {
    (0..hull.len()).all(|i| {
        let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
        // Outward, for a counter-clockwise polygon; the rectangle's corner
        // furthest inward is outside this edge only if all of it is.
        let n = [b[1] - a[1], a[0] - b[0]];
        let corner = [0, 1].map(|k| if n[k] > 0.0 { min[k] } else { max[k] });
        n[0] * (corner[0] - a[0]) + n[1] * (corner[1] - a[1]) <= 0.0
    })
}

fn bounds(points: &[[f64; 2]]) -> ([f64; 2], [f64; 2]) {
    points.iter().fold(
        ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]),
        |(lo, hi), p| {
            (
                [lo[0].min(p[0]), lo[1].min(p[1])],
                [hi[0].max(p[0]), hi[1].max(p[1])],
            )
        },
    )
}

/// The window of pages each level holds, and which of them the view looks in.
/// `bias` is added to the level a pixel's size asks for.
fn footprints(frame: &Frame, light: &Light, view: &View, bias: f64) -> Vec<Level> {
    let n = levels(light);
    let inv_proj = view.projection.invert();
    let inv_view = view.view.invert();
    // Two points on the ray through each corner of the picture, in view space.
    let rays = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
        .map(|(x, y)| [0.25, 0.75].map(|z| wide(Vector3::new(x, y, z).apply_matrix4(&inv_proj))));
    let slice = |near: f64, far: f64| -> [[f64; 3]; 8] {
        [0, 1, 2, 3, 4, 5, 6, 7].map(|i| {
            let [a, b] = rays[i / 2];
            let d = if i % 2 == 0 { near } else { far };
            let dz = b[2] - a[2];
            let t = if dz.abs() < 1e-12 {
                0.0
            } else {
                (-d - a[2]) / dz
            };
            let p = [0, 1, 2].map(|i| (a[i] + (b[i] - a[i]) * t) as f32);
            wide(Vector3::new(p[0], p[1], p[2]).apply_matrix4(&inv_view))
        })
    };
    let project = |s: &[[f64; 3]; 8]| hull(s.iter().map(|&p| frame.along(p)).collect());
    let (near, far) = (view.near.max(0.0) as f64, view.far as f64);
    let [a, b] = pixel_size(view);
    let mut levels = Vec::with_capacity(n);
    // The depth the next level starts at: where the last one ended, or where
    // it began if its window could not hold all it was asked for.
    let mut from = near;
    for k in 0..n {
        let last = k + 1 == n;
        // Where a pixel's size asks for the next level, a little past it so
        // rounding on the GPU cannot fall between the two.
        let ends = frame.texel(0) * (k as f64 + 1.0 - bias).exp2();
        let to = if last {
            far
        } else if a > 0.0 {
            (ends / a).min(far)
        } else if b < ends {
            far
        } else {
            near
        };
        let mut level = Level {
            origin: [0; 2],
            slice: [[0.0; 3]; 8],
            depths: [0.0; 2],
            needed: vec![false; CELLS],
            cells: vec![Cell::default(); CELLS],
        };
        let page = frame.page(k);
        let margin = light.margin_texels as f64 * frame.texel(k) + light.margin_world as f64;
        let window = page * (GRID as f64 - 1.0) - 2.0 * margin;
        let fits = |h: &[[f64; 2]]| {
            let (lo, hi) = bounds(h);
            hi[0] - lo[0] <= window && hi[1] - lo[1] <= window
        };
        let looks = to > from || (a == 0.0 && b < ends && from < far);
        let mut to = to.max(from) * 1.001;
        level.slice = slice(from * 0.999, to);
        let mut footprint = project(&level.slice);
        if last {
            // Past the last level's reach nothing is shadowed: what is
            // nearest keeps its shadows, not the middle of a view to the
            // horizon.
            while !fits(&footprint) && to > from * 1.01 + 1e-6 {
                to = from + (to - from) * 0.8;
                level.slice = slice(from * 0.999, to);
                footprint = project(&level.slice);
            }
        }
        level.depths = [from * 0.999, to];
        let (lo, hi) = bounds(&footprint);
        level.origin = [0, 1].map(|i| {
            let middle = (lo[i] + hi[i]) * 0.5 / page;
            (middle.round() - GRID as f64 * 0.5) as i32
        });
        if looks {
            for (c, needed) in level.needed.iter_mut().enumerate() {
                let at = [c % GRID, c / GRID];
                let min = [0, 1].map(|i| (level.origin[i] + at[i] as i32) as f64 * page - margin);
                let max = min.map(|v| v + page + 2.0 * margin);
                let boxes = (0..2).all(|i| min[i] <= hi[i] && max[i] >= lo[i]);
                *needed = boxes && meets(&footprint, min, max);
            }
            if fits(&footprint) {
                from = to / 1.001;
            }
        }
        levels.push(level);
    }
    levels
}

/// The faces of a box or a slice of the view, by corner.
const FACES: [[usize; 4]; 6] = [
    [0, 2, 6, 4],
    [1, 3, 7, 5],
    [0, 1, 5, 4],
    [2, 3, 7, 6],
    [0, 1, 3, 2],
    [4, 5, 7, 6],
];

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The planes of a solid's faces, `[normal, a point]`, facing out.
fn planes(solid: &[[f64; 3]; 8]) -> impl Iterator<Item = [[f64; 3]; 2]> + '_ {
    let centre = [0, 1, 2].map(|i| solid.iter().map(|p| p[i]).sum::<f64>() / 8.0);
    FACES.iter().filter_map(move |f| {
        let at = solid[f[0]];
        // The diagonals, which only a face with no area has parallel.
        let (a, b) = (sub(solid[f[2]], at), sub(solid[f[3]], solid[f[1]]));
        let n = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let len = dot(n, n).sqrt();
        (len > 1e-12).then(|| {
            let out = if dot(n, sub(centre, at)) > 0.0 {
                -1.0
            } else {
                1.0
            };
            [n.map(|v| v / len * out), at]
        })
    })
}

/// Points whose hull is what two convex solids share: every face of each, cut
/// to the other.
fn shared(a: &[[f64; 3]; 8], b: &[[f64; 3]; 8]) -> Vec<[f64; 3]> {
    let mut out = Vec::new();
    for (a, b) in [(a, b), (b, a)] {
        let cuts: Vec<_> = planes(b).collect();
        for f in FACES {
            let mut face: Vec<[f64; 3]> = f.iter().map(|&i| a[i]).collect();
            for [n, at] in &cuts {
                // A hair of slack, so a face lying in the other's is kept.
                let outside = |p: [f64; 3]| {
                    dot(*n, sub(p, *at)) - 1e-6 * (1.0 + p.iter().fold(0.0, |m, v| v.abs().max(m)))
                };
                let mut kept = Vec::with_capacity(face.len() + 1);
                for i in 0..face.len() {
                    let (p, q) = (face[i], face[(i + 1) % face.len()]);
                    let (dp, dq) = (outside(p), outside(q));
                    if dp <= 0.0 {
                        kept.push(p);
                    }
                    if (dp <= 0.0) != (dq <= 0.0) {
                        let t = dp / (dp - dq);
                        kept.push([0, 1, 2].map(|k| p[k] + (q[k] - p[k]) * t));
                    }
                }
                face = kept;
            }
            out.extend(face);
        }
    }
    out
}

/// Leave needed only the pages some receiver in the view is looked up in.
fn cut_to(frame: &Frame, light: &Light, view: &View, levels: &mut [Level], on: &[Receiver]) {
    /// Pages under a small receiver are all taken; a floor's are worth
    /// cutting to the view first.
    const FEW: usize = 16;
    let v = view.view.elements.map(|e| e as f64);
    let mut seen = vec![[false; CELLS]; levels.len()];
    for corners in on {
        let corners = corners.map(wide);
        let depth = |p: [f64; 3]| -(v[2] * p[0] + v[6] * p[1] + v[10] * p[2] + v[14]);
        let (near, far) = corners
            .iter()
            .map(|&p| depth(p))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(n, f), d| {
                (n.min(d), f.max(d))
            });
        let flat = corners.map(|p| frame.along(p));
        for (k, level) in levels.iter().enumerate() {
            if near > level.depths[1] || far < level.depths[0] {
                continue;
            }
            let page = frame.page(k);
            let margin = light.margin_texels as f64 * frame.texel(k) + light.margin_world as f64;
            let cells = |points: &[[f64; 2]]| {
                let (lo, hi) = bounds(points);
                [0, 1].map(|i| {
                    let from = ((lo[i] - margin) / page).floor() - level.origin[i] as f64;
                    let to = ((hi[i] + margin) / page).floor() - level.origin[i] as f64;
                    // Empty where it is off the window.
                    (from.max(0.0) as usize)..((to + 1.0).clamp(0.0, GRID as f64) as usize)
                })
            };
            let mut within = None;
            let mut range = cells(&flat);
            if range[0].len() * range[1].len() > FEW {
                let both = shared(&level.slice, &corners);
                if both.is_empty() {
                    continue;
                }
                let both = hull(both.into_iter().map(|p| frame.along(p)).collect());
                range = cells(&both);
                within = Some(both);
            }
            let [xs, ys] = range;
            for y in ys {
                for x in xs.clone() {
                    seen[k][y * GRID + x] |= within.as_ref().is_none_or(|h| {
                        let min = [x, y].map(|v| v as f64);
                        let min = [0, 1].map(|i| (level.origin[i] as f64 + min[i]) * page - margin);
                        meets(h, min, min.map(|v| v + page + 2.0 * margin))
                    });
                }
            }
        }
    }
    for (level, seen) in levels.iter_mut().zip(&seen) {
        for (needed, seen) in level.needed.iter_mut().zip(seen) {
            *needed &= seen;
        }
    }
}

/// The cells of `level`'s window a caster is over, inclusive.
fn over(frame: &Frame, k: usize, level: &Level, c: &CasterBounds) -> Option<[[usize; 2]; 2]> {
    let Some(s) = &c.bounds else {
        return Some([[0, GRID - 1]; 2]);
    };
    let at = frame.plane(s.center);
    let page = frame.page(k);
    // The border's texel, and one for rounding.
    let r = s.radius as f64 * 1.0001 + 2.0 * frame.texel(k);
    let mut out = [[0; 2]; 2];
    for i in 0..2 {
        let lo = ((at[i] - r) / page).floor() - level.origin[i] as f64;
        let hi = ((at[i] + r) / page).floor() - level.origin[i] as f64;
        // Written so that a bound that is not a number covers the window.
        if hi < 0.0 || lo >= GRID as f64 {
            return None;
        }
        out[i] = [
            lo.max(0.0) as usize,
            if hi.is_finite() {
                hi.min(GRID as f64 - 1.0) as usize
            } else {
                GRID - 1
            },
        ];
    }
    Some(out)
}

fn bin(frame: &Frame, levels: &mut [Level], casters: &[CasterBounds]) {
    for (k, level) in levels.iter_mut().enumerate() {
        for c in casters {
            let Some([xs, ys]) = over(frame, k, level, c) else {
                continue;
            };
            // Added, so that the order the scene is walked in does not matter.
            let add = c.hash.map(|h| mix(h, 0x9e37_79b9_7f4a_7c15));
            for y in ys[0]..=ys[1] {
                for x in xs[0]..=xs[1] {
                    let cell = &mut level.cells[y * GRID + x];
                    cell.casters += 1;
                    match add {
                        Some(h) => cell.content = cell.content.wrapping_add(h),
                        None => cell.unknown = true,
                    }
                }
            }
        }
    }
}

impl PageCache {
    /// Forget every page, and hold `slots` from here on.
    pub(crate) fn reset(&mut self, slots: u32) {
        self.at.clear();
        self.slots.clear();
        self.slots.resize(slots as usize, Slot::default());
    }

    pub(crate) fn capacity(&self) -> u32 {
        self.slots.len() as u32
    }

    /// Choose this view's pages, give each a slot, and say which to draw.
    /// `receivers` are what the shadows fall on, or `None` for anywhere at all
    /// in the view, as in fog.
    pub(crate) fn plan(
        &mut self,
        lights: &[Light],
        view: &View,
        casters: &[CasterBounds],
        receivers: Option<&[Receiver]>,
        refresh: Refresh,
        slots_per_row: u32,
    ) -> Plan {
        self.clock += 1;
        let lights = &lights[..lights.len().min(MAX_LIGHTS)];
        let eye = view.view.invert().elements;
        let eye = Vector3::new(eye[12], eye[13], eye[14]);
        let frames: Vec<Frame> = lights.iter().map(|l| Frame::new(l, eye)).collect();
        // Coarser until the pages fit, for every light alike: a view short of
        // pages is a softer picture rather than one with holes in it.
        let mut coarsened = 0;
        let mut all: Vec<Vec<Level>>;
        let mut needed;
        loop {
            all = lights
                .iter()
                .zip(&frames)
                .map(|(l, f)| {
                    let mut levels = footprints(f, l, view, level_bias(l, coarsened));
                    if let Some(on) = receivers {
                        cut_to(f, l, view, &mut levels, on);
                    }
                    bin(f, &mut levels, casters);
                    levels
                })
                .collect();
            needed = all
                .iter()
                .flatten()
                .map(|l| {
                    l.needed
                        .iter()
                        .zip(&l.cells)
                        .filter(|(n, c)| **n && c.casters > 0)
                        .count()
                })
                .sum::<usize>();
            if needed <= self.slots.len() || coarsened as usize + 1 >= MAX_LEVELS {
                break;
            }
            coarsened += 1;
        }
        let mut stats = VirtualShadowStats {
            lights: lights.len() as u32,
            needed: needed as u32,
            capacity: self.capacity(),
            coarsened,
            ..Default::default()
        };

        // Pages the pool holds first, so none of them is given away to one it
        // does not.
        let mut draw: Vec<(usize, usize, usize, u32)> = Vec::new();
        let mut absent: Vec<(f64, usize, usize, usize)> = Vec::new();
        for (li, (frame, levels)) in frames.iter().zip(&all).enumerate() {
            for (k, level) in levels.iter().enumerate() {
                for c in (0..CELLS).filter(|&c| level.needed[c] && level.cells[c].casters > 0) {
                    let key = page_key(frame, k, level, c);
                    let cell = &level.cells[c];
                    let Some(&s) = self.at.get(&key) else {
                        let at = [key.x, key.y].map(|v| (v as f64 + 0.5) * frame.page(k));
                        let e = frame.plane(eye);
                        absent.push(((at[0] - e[0]).hypot(at[1] - e[1]), li, k, c));
                        continue;
                    };
                    let slot = &mut self.slots[s as usize];
                    let stale = match refresh {
                        Refresh::Never => false,
                        Refresh::Changed => cell.unknown || slot.content != cell.content,
                        Refresh::All => true,
                    };
                    // Two lights that share a page draw it once.
                    let first = slot.used != self.clock;
                    slot.used = self.clock;
                    if stale && first {
                        slot.content = cell.content;
                        draw.push((li, k, c, s));
                    }
                }
            }
        }
        // The nearest first, should there be too few slots; into the slots
        // longest unused.
        absent.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut free: Vec<u32> = if absent.is_empty() {
            Vec::new()
        } else {
            (0..self.slots.len() as u32)
                .filter(|&s| self.slots[s as usize].used != self.clock)
                .collect()
        };
        free.sort_by_key(|&s| std::cmp::Reverse(self.slots[s as usize].used));
        for (_, li, k, c) in absent {
            let level = &all[li][k];
            let key = page_key(&frames[li], k, level, c);
            if self.at.contains_key(&key) {
                continue;
            }
            let Some(s) = free.pop() else {
                stats.missing += 1;
                continue;
            };
            let slot = &mut self.slots[s as usize];
            if let Some(old) = slot.key.take() {
                self.at.remove(&old);
            }
            *slot = Slot {
                key: Some(key),
                content: level.cells[c].content,
                used: self.clock,
            };
            self.at.insert(key, s);
            draw.push((li, k, c, s));
        }
        stats.drawn = draw.len() as u32;

        let mut table = Vec::with_capacity(lights.len() * LIGHT_CELLS * 4);
        for ((light, frame), levels) in lights.iter().zip(&frames).zip(&all) {
            let start = table.len();
            table.extend(frame.matrix().map(f32::to_bits));
            let [a, b] = pixel_size(view);
            // level = floor(log2(pixel) + this)
            let to_level = level_bias(light, coarsened) - frame.texel(0).log2();
            let [bias, normal_bias, radius, angle] = light.params;
            for v in [
                [a as f32, b as f32, to_level as f32, levels.len() as f32],
                [
                    frame.range as f32,
                    slots_per_row as f32,
                    1.0 / (slots_per_row.max(1) * PAGE_TEXELS) as f32,
                    0.0,
                ],
                [bias / frame.range as f32, normal_bias, radius, angle],
            ] {
                table.extend(v.map(f32::to_bits));
            }
            for (k, level) in levels.iter().enumerate() {
                let page = frame.page(k);
                let from = [0, 1].map(|i| level.origin[i] as f64 * page - frame.anchor[i]);
                table.extend(
                    [from[0], from[1], 1.0 / page, frame.texel(k)].map(|v| (v as f32).to_bits()),
                );
            }
            table.resize(start + PAGE_CELL * 4, 0);
            for (k, level) in levels.iter().enumerate() {
                table.extend(level.cells.iter().enumerate().map(|(c, cell)| {
                    if cell.casters == 0 {
                        return EMPTY;
                    }
                    // A page the pool holds is looked up whether or not the
                    // view was thought to need it.
                    match self.at.get(&page_key(frame, k, level, c)) {
                        Some(&s)
                            if self.slots[s as usize].used == self.clock
                                || (!cell.unknown
                                    && self.slots[s as usize].content == cell.content) =>
                        {
                            FIRST_SLOT + s
                        }
                        _ => MISSING,
                    }
                }));
            }
            table.resize(start + LIGHT_CELLS * 4, 0);
        }

        // What is over each page to draw.
        let mut pages: Vec<PageDraw> = draw
            .iter()
            .map(|&(li, k, c, slot)| {
                let key = page_key(&frames[li], k, &all[li][k], c);
                PageDraw {
                    slot,
                    vp: frames[li].page_matrix(k, key.x, key.y),
                    casters: Vec::new(),
                }
            })
            .collect();
        let mut by_level: HashMap<(usize, usize), Vec<u32>> = HashMap::new();
        for (i, &(li, k, c, _)) in draw.iter().enumerate() {
            by_level
                .entry((li, k))
                .or_insert_with(|| vec![u32::MAX; CELLS])[c] = i as u32;
        }
        for ((li, k), which) in by_level {
            for caster in casters {
                let Some([xs, ys]) = over(&frames[li], k, &all[li][k], caster) else {
                    continue;
                };
                for c in (ys[0]..=ys[1]).flat_map(|y| (xs[0]..=xs[1]).map(move |x| y * GRID + x)) {
                    if let Some(page) = pages.get_mut(which[c] as usize) {
                        // A draw's instances come together.
                        if page.casters.last() != Some(&caster.draw) {
                            page.casters.push(caster.draw);
                        }
                    }
                }
            }
        }
        Plan {
            table,
            pages,
            stats,
        }
    }
}

/// What is added to log2 of a pixel over a texel: a half rounds to the
/// nearest level.
fn level_bias(light: &Light, coarsened: u32) -> f64 {
    0.5 + light.settings.resolution_bias as f64 + coarsened as f64
}

fn page_key(frame: &Frame, k: usize, level: &Level, c: usize) -> PageKey {
    PageKey {
        light: frame.key,
        level: k as u8,
        x: level.origin[0] + (c % GRID) as i32,
        y: level.origin[1] + (c / GRID) as i32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::{Camera, PerspectiveCamera};
    use crate::lights::VirtualShadow;

    const ROW: u32 = 32;

    fn light() -> Light {
        Light {
            dir: Vector3::new(-0.4, -1.0, -0.3),
            settings: VirtualShadow::default(),
            margin_texels: 2.5,
            margin_world: 0.0,
            camera_far: 100.0,
            params: [0.0; 4],
        }
    }

    fn view(eye: Vector3, at: Vector3) -> View {
        let mut c = PerspectiveCamera::new(50.0, 1.5, 0.1, 500.0);
        c.position = eye;
        c.look_at(at);
        View {
            view: c.view_matrix(),
            projection: c.projection_matrix(),
            near: 0.1,
            far: 500.0,
            height: 720.0,
        }
    }

    fn ball(draw: u32, x: f32, z: f32, r: f32) -> CasterBounds {
        CasterBounds {
            draw,
            bounds: Some(Sphere {
                center: Vector3::new(x, 0.0, z),
                radius: r,
            }),
            hash: Some(1000 + draw as u64 + ((x * 64.0) as i64 as u64).wrapping_mul(7919)),
        }
    }

    /// Something over everything, as a ground plane is.
    fn ground() -> CasterBounds {
        CasterBounds {
            draw: 99,
            bounds: None,
            hash: Some(5),
        }
    }

    fn cache() -> PageCache {
        let mut c = PageCache::default();
        c.reset(ROW * ROW);
        c
    }

    fn f(table: &[u32], cell: usize) -> [f32; 4] {
        [0, 1, 2, 3].map(|i| f32::from_bits(table[4 * cell + i]))
    }

    fn apply(m: &[f32], p: Vector3) -> [f32; 3] {
        [0, 1, 2].map(|r| m[r] * p.x + m[4 + r] * p.y + m[8 + r] * p.z + m[12 + r])
    }

    enum Found {
        Missing,
        Empty,
        /// The slot and the texel in it, the level, the depth.
        Page(u32, [f32; 2], usize, f32),
    }

    /// The shader's lookup, over the words the shader reads.
    fn look_up(table: &[u32], view: &View, p: Vector3) -> Found {
        let m: Vec<f32> = table[..16].iter().map(|&w| f32::from_bits(w)).collect();
        let at = apply(&m, p);
        let [a, b, to_level, levels] = f(table, 4);
        let v = p.apply_matrix4(&view.view);
        let start = ((a * -v.z + b).log2() + to_level)
            .floor()
            .clamp(0.0, levels - 1.0);
        for k in start as usize..levels as usize {
            let l = f(table, LEVEL_CELL + k);
            let q = [(at[0] - l[0]) * l[2], (at[1] - l[1]) * l[2]];
            if q.iter().any(|&v| !(0.0..GRID as f32).contains(&v)) {
                continue;
            }
            let c = q[1] as usize * GRID + q[0] as usize;
            match table[4 * PAGE_CELL + k * CELLS + c] {
                MISSING => continue,
                EMPTY => return Found::Empty,
                s => {
                    let inner = PAGE_INNER as f32;
                    let t = [
                        1.0 + q[0].fract() * inner,
                        1.0 + (1.0 - q[1].fract()) * inner,
                    ];
                    return Found::Page(s - FIRST_SLOT, t, k, at[2]);
                }
            }
        }
        Found::Missing
    }

    /// Points all through the view.
    fn seen(view: &View) -> Vec<Vector3> {
        let inv = view.projection.multiply(&view.view).invert();
        let mut out = Vec::new();
        for i in 0..4000u32 {
            let r = |k: u32| {
                (i.wrapping_mul(2_654_435_761 ^ (k * 97)) >> 8) as f32 / (1u32 << 24) as f32
            };
            let p = Vector3::new(r(1) * 2.0 - 1.0, r(2) * 2.0 - 1.0, 0.5).apply_matrix4(&inv);
            let e = view.view.invert().elements;
            let eye = Vector3::new(e[12], e[13], e[14]);
            out.push(eye + (p - eye).normalize() * (0.2 * 2000f32.powf(r(3))));
        }
        out
    }

    #[test]
    fn every_point_in_view_finds_the_page_that_draws_it() {
        for (eye, at) in [
            (Vector3::new(0.0, 2.0, 8.0), Vector3::ZERO),
            (
                Vector3::new(300.0, 30.0, -70.0),
                Vector3::new(310.0, 0.0, -100.0),
            ),
            // Along the light, and straight up at it.
            (Vector3::new(0.0, 20.0, 0.0), Vector3::new(-8.0, 0.0, -6.0)),
            (Vector3::new(0.0, 0.0, 0.0), Vector3::new(8.0, 20.0, 6.0)),
        ] {
            let view = view(eye, at);
            let mut cache = cache();
            let plan = cache.plan(&[light()], &view, &[ground()], None, Refresh::Changed, ROW);
            assert_eq!(plan.table.len(), LIGHT_CELLS * 4);
            assert_eq!(plan.stats.missing, 0, "{:?}", plan.stats);
            let drawn: HashMap<u32, &PageDraw> = plan.pages.iter().map(|p| (p.slot, p)).collect();
            let mut found = 0;
            for p in seen(&view) {
                let far = (p - eye).length();
                let Found::Page(slot, texel, level, depth) = look_up(&plan.table, &view, p) else {
                    // Only past the last level's reach.
                    assert!(far > 300.0, "{p:?}, {far} away, is in no page");
                    continue;
                };
                found += 1;
                // The page's own matrix puts the point at the same texel and depth.
                let c = apply(&drawn[&slot].vp, p);
                let half = PAGE_TEXELS as f32 * 0.5;
                let want = [half + c[0] * half, half - c[1] * half];
                // A thousandth of a texel, and what single floats lose far out.
                let slack =
                    0.05 + 40.0 * 1.2e-7 * (eye.length() + far) / (0.00198 * (1 << level) as f32);
                for i in 0..2 {
                    assert!(
                        (texel[i] - want[i]).abs() < slack,
                        "{texel:?} {want:?} level {level}"
                    );
                }
                assert!((c[2] - depth).abs() < 1e-6 && (0.0..1.0).contains(&depth));
            }
            assert!(found > 3000, "{found}");
        }
    }

    #[test]
    fn a_level_is_as_fine_as_the_picture() {
        let view = view(Vector3::new(0.0, 2.0, 8.0), Vector3::ZERO);
        // A pool with room for every level as fine as it asks to be.
        let mut cache = PageCache::default();
        cache.reset(64 * 64);
        let plan = cache.plan(&[light()], &view, &[ground()], None, Refresh::Changed, 64);
        assert_eq!(plan.stats.coarsened, 0);
        let [a, _] = pixel_size(&view);
        for p in seen(&view) {
            let depth = -p.apply_matrix4(&view.view).z as f64;
            let Found::Page(_, _, level, _) = look_up(&plan.table, &view, p) else {
                continue;
            };
            let texel = 8.0 / (GRID as f64 * PAGE_INNER as f64) * (1 << level) as f64;
            let ratio = texel / (depth * a);
            // Within a factor of root two, except nearer than the first level
            // or where the window ran out and the next level took over.
            assert!(
                ratio < 1.42 * 2.0 || level == 0,
                "{ratio} at {depth}, level {level}"
            );
            assert!(
                ratio > 0.70 || level == 7,
                "{ratio} at {depth}, level {level}"
            );
        }
    }

    #[test]
    fn a_still_view_draws_nothing_and_a_moving_one_little() {
        let mut cache = cache();
        let casters = [ground()];
        let run = |cache: &mut PageCache, x: f32| {
            let v = view(Vector3::new(x, 2.0, 8.0), Vector3::new(x, 0.0, 0.0));
            cache
                .plan(&[light()], &v, &casters, None, Refresh::Changed, ROW)
                .stats
        };
        let first = run(&mut cache, 0.0);
        assert_eq!(first.drawn, first.needed);
        assert!(first.needed > 50, "{first:?}");
        assert_eq!(run(&mut cache, 0.0).drawn, 0);
        let step = run(&mut cache, 0.1);
        assert!(step.drawn * 5 < step.needed, "{step:?}");
        // And back: they are still there.
        assert_eq!(run(&mut cache, 0.0).drawn, 0);
    }

    #[test]
    fn a_moved_caster_spoils_the_pages_it_was_over_and_is_over() {
        let mut cache = cache();
        let v = view(Vector3::new(0.0, 6.0, 8.0), Vector3::ZERO);
        let run = |cache: &mut PageCache, x: f32| {
            let casters = [ground(), ball(1, x, 0.0, 0.2), ball(2, 2.0, 1.0, 0.2)];
            cache.plan(&[light()], &v, &casters, None, Refresh::Changed, ROW)
        };
        let first = run(&mut cache, 0.0);
        let moved = run(&mut cache, 0.5);
        assert!(moved.stats.drawn > 0 && moved.stats.drawn * 4 < first.stats.needed);
        // Exactly the pages over either place, by each page's own matrix.
        let drawn: std::collections::HashSet<u32> = moved.pages.iter().map(|p| p.slot).collect();
        for p in &first.pages {
            let reach = |x: f32| {
                let c = apply(&p.vp, Vector3::new(x, 0.0, 0.0));
                let scale = (p.vp[0].powi(2) + p.vp[4].powi(2) + p.vp[8].powi(2)).sqrt();
                // World units outside the page, and its texels'.
                (
                    (c[0].abs().max(c[1].abs()) - 1.0) / scale,
                    2.0 / 128.0 / scale,
                )
            };
            let (near, texel) = (reach(0.0).0.min(reach(0.5).0), reach(0.0).1);
            if near < 0.2 {
                assert!(drawn.contains(&p.slot), "a page under the ball was kept");
            }
            if near > 0.2 + 4.0 * texel {
                assert!(
                    !drawn.contains(&p.slot),
                    "a page {near} from the ball was drawn"
                );
            }
        }
        for p in &moved.pages {
            assert!(p.casters.contains(&99));
            // The other ball only where its page is.
            let c = apply(&p.vp, Vector3::new(2.0, 0.0, 1.0));
            let scale = (p.vp[0].powi(2) + p.vp[4].powi(2) + p.vp[8].powi(2)).sqrt();
            let out = (c[0].abs().max(c[1].abs()) - 1.0) / scale;
            if out > 0.2 + 8.0 / 128.0 / scale {
                assert!(!p.casters.contains(&2), "{out}");
            } else if out < 0.1 {
                assert!(p.casters.contains(&2), "{out}");
            }
        }
    }

    #[test]
    fn a_page_with_nothing_over_it_takes_no_slot() {
        let v = view(Vector3::new(0.0, 6.0, 8.0), Vector3::ZERO);
        let plan = cache().plan(
            &[light()],
            &v,
            &[ball(1, 0.0, 0.0, 0.5)],
            None,
            Refresh::Changed,
            ROW,
        );
        let all = cache().plan(&[light()], &v, &[ground()], None, Refresh::Changed, ROW);
        assert!(plan.stats.needed > 0 && plan.stats.needed * 4 < all.stats.needed);
        assert!(matches!(
            look_up(&plan.table, &v, Vector3::new(3.0, 0.0, 0.0)),
            Found::Empty
        ));
        assert!(matches!(
            look_up(&plan.table, &v, Vector3::ZERO),
            Found::Page(..)
        ));
    }

    #[test]
    fn a_small_pool_is_coarser_and_has_no_holes() {
        let mut cache = PageCache::default();
        cache.reset(900);
        let v = view(Vector3::new(0.0, 2.0, 8.0), Vector3::ZERO);
        let lights = [
            light(),
            Light {
                dir: Vector3::new(0.5, -1.0, 0.1),
                ..light()
            },
        ];
        let plan = cache.plan(&lights, &v, &[ground()], None, Refresh::Changed, 30);
        assert!(
            plan.stats.coarsened > 0 && plan.stats.missing == 0,
            "{:?}",
            plan.stats
        );
        assert!(plan.stats.needed <= 900);
        for p in seen(&v).into_iter().filter(|p| p.length() < 100.0) {
            for t in plan.table.chunks(LIGHT_CELLS * 4) {
                assert!(matches!(look_up(t, &v, p), Found::Page(..)), "{p:?}");
            }
        }
    }

    #[test]
    fn refresh_says_what_is_drawn_again() {
        let mut cache = cache();
        let v = view(Vector3::new(0.0, 6.0, 8.0), Vector3::ZERO);
        let run = |cache: &mut PageCache, x: f32, r: Refresh| {
            cache
                .plan(&[light()], &v, &[ball(1, x, 0.0, 0.5)], None, r, ROW)
                .stats
        };
        run(&mut cache, 0.0, Refresh::Changed);
        assert_eq!(run(&mut cache, 0.01, Refresh::Never).drawn, 0);
        let all = run(&mut cache, 0.01, Refresh::All);
        assert_eq!(all.drawn, all.needed);
        // A caster whose content cannot be told is drawn every time.
        let odd = [CasterBounds {
            hash: None,
            ..ball(1, 0.01, 0.0, 0.5)
        }];
        for _ in 0..2 {
            let s = cache
                .plan(&[light()], &v, &odd, None, Refresh::Changed, ROW)
                .stats;
            assert_eq!(s.drawn, s.needed);
        }
    }

    /// A page lists every caster whose sphere reaches into it.
    #[test]
    fn a_page_lists_what_reaches_into_it() {
        let v = view(Vector3::new(0.0, 6.0, 8.0), Vector3::ZERO);
        let mut casters = vec![ground()];
        for i in 0..40u32 {
            let r = 0.02 * 1.12f32.powi(i as i32);
            casters.push(ball(
                i,
                (i * 7 % 13) as f32 - 6.0,
                (i * 5 % 11) as f32 - 5.0,
                r,
            ));
        }
        let plan = cache().plan(&[light()], &v, &casters, None, Refresh::Changed, ROW);
        let mut reached = 0;
        for p in &plan.pages {
            let scale = (p.vp[0].powi(2) + p.vp[4].powi(2) + p.vp[8].powi(2)).sqrt();
            for c in &casters[1..] {
                let s = c.bounds.unwrap();
                let at = apply(&p.vp, s.center);
                let out = [0, 1].map(|i| (at[i].abs() - 1.0).max(0.0) / scale);
                if out[0].hypot(out[1]) < s.radius {
                    reached += 1;
                    assert!(p.casters.contains(&c.draw), "draw {}", c.draw);
                }
            }
        }
        assert!(reached > 200, "{reached}");
    }

    /// Walking there and back through a pool that cannot hold both ends, a
    /// lookup never lands in a slot that has been given to another page.
    #[test]
    fn a_slot_given_away_is_not_looked_up() {
        let mut cache = PageCache::default();
        cache.reset(30 * 30);
        let mut held: HashMap<u32, [f32; 16]> = HashMap::new();
        let mut redrawn = 0;
        for x in [0.0, 60.0, 120.0, 180.0, 120.0, 60.0, 0.0f32] {
            let eye = Vector3::new(x, 4.0, 8.0);
            let v = view(eye, Vector3::new(x, 0.0, 0.0));
            let plan = cache.plan(&[light()], &v, &[ground()], None, Refresh::Changed, 30);
            held.extend(plan.pages.iter().map(|p| (p.slot, p.vp)));
            redrawn += plan.stats.drawn;
            for p in seen(&v) {
                let Found::Page(slot, texel, _, _) = look_up(&plan.table, &v, p) else {
                    continue;
                };
                let c = apply(&held[&slot], p);
                let want = [64.0 + c[0] * 64.0, 64.0 - c[1] * 64.0];
                for i in 0..2 {
                    assert!(
                        (texel[i] - want[i]).abs() < 1.0,
                        "{texel:?} {want:?} at {x}"
                    );
                }
            }
        }
        assert!(redrawn > 900, "nothing was given away: {redrawn}");
    }

    fn slab(min: Vector3, max: Vector3) -> Receiver {
        [0, 1, 2, 3, 4, 5, 6, 7].map(|i| {
            let pick = |b: usize, lo: f32, hi: f32| if i >> b & 1 == 1 { hi } else { lo };
            Vector3::new(
                pick(0, min.x, max.x),
                pick(1, min.y, max.y),
                pick(2, min.z, max.z),
            )
        })
    }

    /// Told where the ground is and a tower on it, the pages are those under
    /// what is seen of them: every point there has one as fine as before, and
    /// little over half are needed.
    #[test]
    fn pages_are_only_where_shadows_fall() {
        for eye in [Vector3::new(0.0, 2.0, 8.0), Vector3::new(3.0, 40.0, 30.0)] {
            let v = view(eye, Vector3::ZERO);
            let on = [
                slab(
                    Vector3::new(-1000.0, -0.01, -1000.0),
                    Vector3::new(1000.0, 0.0, 1000.0),
                ),
                slab(Vector3::new(-0.5, 0.0, -0.5), Vector3::new(0.5, 6.0, 0.5)),
            ];
            let mut big = PageCache::default();
            big.reset(64 * 64);
            let all = big.plan(&[light()], &v, &[ground()], None, Refresh::Changed, 64);
            let mut cache = cache();
            let cut = cache.plan(
                &[light()],
                &v,
                &[ground()],
                Some(&on),
                Refresh::Changed,
                ROW,
            );
            assert!(
                cut.stats.needed * 5 < all.stats.needed * 3,
                "{:?} {:?}",
                cut.stats,
                all.stats
            );
            assert_eq!((cut.stats.coarsened, cut.stats.missing), (0, 0));
            let mut checked = 0;
            for p in seen(&v) {
                // Down the ray to the ground, and across to the tower.
                let d = (p - eye).normalize();
                let ground = eye + d * (-eye.y / d.y);
                if d.y < -0.01 && (ground - eye).length() < 200.0 {
                    let level = |t: &[u32]| match look_up(t, &v, ground) {
                        Found::Page(_, _, k, _) => k,
                        _ => panic!("{ground:?} is in no page"),
                    };
                    assert_eq!(level(&cut.table), level(&all.table), "{ground:?}");
                    checked += 1;
                }
                let on_tower = Vector3::new(p.x.clamp(-0.5, 0.5), p.y.clamp(0.0, 6.0), 0.5);
                let c = on_tower.apply_matrix4(&v.projection.multiply(&v.view));
                if c.x.abs() < 1.0 && c.y.abs() < 1.0 {
                    assert!(matches!(look_up(&cut.table, &v, on_tower), Found::Page(..)));
                }
            }
            assert!(checked > 500, "{checked}");
        }
    }

    /// An orthographic camera has one pixel size, so one level.
    #[test]
    fn an_orthographic_view_looks_in_one_level() {
        let mut c = crate::cameras::OrthographicCamera::new(-5.0, 5.0, 5.0, -5.0, 0.1, 100.0);
        c.position = Vector3::new(0.0, 20.0, 20.0);
        c.look_at(Vector3::ZERO);
        let v = View {
            view: c.view_matrix(),
            projection: c.projection_matrix(),
            near: 0.1,
            far: 100.0,
            height: 720.0,
        };
        let plan = cache().plan(&[light()], &v, &[ground()], None, Refresh::Changed, ROW);
        assert_eq!(plan.stats.missing, 0);
        for x in [-4.5, 0.0, 4.5] {
            for z in [-4.0, 0.0, 4.0] {
                let p = Vector3::new(x, 0.0, z);
                assert!(
                    matches!(look_up(&plan.table, &v, p), Found::Page(..)),
                    "{p:?}"
                );
            }
        }
    }
}
