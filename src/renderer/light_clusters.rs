//! Point and spot lights in a grid of the view, so a fragment evaluates the
//! ones that can reach it and not every light in the scene.
//!
//! The frame uniform holds eight lights of each kind, a fixed block because
//! WebGL2 has nothing else. Where a device has a storage buffer to spare, the
//! point and spot lights go into one instead, with a grid over the camera's
//! view: `grid[0] × grid[1]` tiles of the picture, each cut into `grid[2]`
//! slices of depth. A cell of that grid (a froxel) lists the lights whose
//! range touches it, and the shader finds a world position's cell with one
//! matrix and reads the list.
//!
//! Leaving a light off a list is exact, not an approximation. three.js's
//! distance window (`punctual_attenuation` in the shader) is zero from
//! `distance` on, and a spot's cone is zero outside its angle, so a light
//! contributes nothing to a point it is not listed for. A light with
//! `distance == 0` has no window and reaches everywhere: it is listed for
//! no cell and evaluated for every fragment, as all lights were.
//!
//! This half is arithmetic only — no GPU types — so it can be checked
//! against brute force: every test here asks, for sample points, whether each
//! light that analytically reaches the point is in the list the shader's own
//! lookup (`cluster_of`, in `f32` as the shader computes it) arrives at.
//!
//! # What is uploaded
//!
//! One buffer of `u32` words ([`LightClusterBuilder::words`]): a header of
//! [`HEADER_WORDS`] words, then cells of four words each, laid out as
//! `[point records][spot records][cluster table][index list]`.
//!
//! - A point record is 3 cells, a spot record 5: the bits of the frame
//!   uniform's `PointLight` and `SpotLight`, shadow record and cookie layer
//!   included. Lights that reach everywhere come first in each kind.
//! - A cluster cell is `[first index, point count, spot count, 0]`: where its
//!   list starts in the index list, and how many local lights of each kind it
//!   holds, points before spots.
//! - An index is a record number within its kind, four to a cell.
//!
//! # What the lookup is exact for
//!
//! Every world position in front of the camera's eye plane (clip `w > 0`),
//! inside the frustum or not: the outermost tiles and slices are unbounded,
//! as the shader's clamp makes them. Positions behind the eye plane of a
//! perspective camera are not covered, which is why the grid is rebuilt for
//! each camera that draws.
//!
//! The lookup is relative to the camera (`origin` in the header), so its
//! rounding does not grow with the camera's distance from the world origin.

use std::fmt;

/// When point and spot lights go through the grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LightClustering {
    /// Never: the first eight lights of each kind, from the frame uniform.
    Off,
    /// When a frame has more than eight point lights or more than eight spot
    /// lights. A frame with fewer reads the frame uniform, so it sums the
    /// same lights in the same order as it always did.
    #[default]
    Auto,
    /// Always, where the device can.
    On,
}

/// How many lights a frame takes and how the grid is cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LightClusterConfig {
    pub mode: LightClustering,
    /// Point lights a frame carries, in traversal order; the rest are left
    /// out and counted in [`LightStats::left_out`]. 8 to 16,384.
    pub max_point_lights: u32,
    /// The same for spot lights.
    pub max_spot_lights: u32,
    /// Lights of each kind with no `distance` a frame carries. Such a light
    /// cannot be culled: every fragment evaluates it, and the participating
    /// medium evaluates it at each of its steps. Eight, the cost a frame had
    /// before the grid, unless raised. 8 to 16,384.
    pub max_unbounded_lights: u32,
    /// Tiles across, tiles up, slices of depth. Each 1 to 64, their product
    /// at most 65,536.
    pub grid: [u32; 3],
    /// Entries in the index list: the sum over cells of the lights each
    /// lists. When a frame needs more, the lights listed for the most cells
    /// are evaluated everywhere instead ([`LightStats::promoted_point`]) —
    /// slower, never wrong.
    pub max_cluster_entries: u32,
}

impl Default for LightClusterConfig {
    /// 256 lights of each kind in a 16 × 9 × 24 grid with 65,536 entries:
    /// a buffer of about 350 kB.
    fn default() -> Self {
        Self {
            mode: LightClustering::Auto,
            max_point_lights: 256,
            max_spot_lights: 256,
            max_unbounded_lights: 8,
            grid: [16, 9, 24],
            max_cluster_entries: 65_536,
        }
    }
}

/// The fewest lights of a kind a limit may be set to: what the frame uniform
/// holds, so the lights a frame had before the grid are always in it.
pub const MIN_LIGHTS: u32 = 8;
/// The most lights of a kind a limit may be set to.
pub const MAX_LIGHTS: u32 = 16_384;
/// The most cells along one axis of the grid.
pub const MAX_GRID_AXIS: u32 = 64;
/// The most cells in the grid.
pub const MAX_GRID_CELLS: u32 = 65_536;
/// The most entries the index list may be sized for.
pub const MAX_ENTRIES: u32 = 1 << 24;

impl LightClusterConfig {
    /// Whether every field is inside its range.
    pub fn validate(&self) -> Result<(), LightClusterError> {
        for asked in [
            self.max_point_lights,
            self.max_spot_lights,
            self.max_unbounded_lights,
        ] {
            if !(MIN_LIGHTS..=MAX_LIGHTS).contains(&asked) {
                return Err(LightClusterError::LimitOutOfRange {
                    asked,
                    min: MIN_LIGHTS,
                    max: MAX_LIGHTS,
                });
            }
        }
        let g = self.grid;
        let cells = g.iter().map(|&n| n as u64).product::<u64>();
        if g.iter().any(|&n| !(1..=MAX_GRID_AXIS).contains(&n)) || cells > MAX_GRID_CELLS as u64 {
            return Err(LightClusterError::GridOutOfRange { grid: g });
        }
        if self.max_cluster_entries > MAX_ENTRIES {
            return Err(LightClusterError::LimitOutOfRange {
                asked: self.max_cluster_entries,
                min: 0,
                max: MAX_ENTRIES,
            });
        }
        Ok(())
    }

    /// Bytes of the buffer that holds a full frame under this configuration:
    /// the header, every record, the cluster table, and the index list in
    /// whole cells (four indices each, so a budget that is not a multiple of
    /// four still ends on a cell).
    pub fn buffer_bytes(&self) -> u64 {
        let cells = POINT_CELLS as u64 * self.max_point_lights as u64
            + SPOT_CELLS as u64 * self.max_spot_lights as u64
            + self.grid.iter().map(|&n| n as u64).product::<u64>()
            + (self.max_cluster_entries as u64).div_ceil(4);
        HEADER_WORDS as u64 * 4 + 16 * cells.max(1)
    }
}

/// Why a light-cluster setting was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightClusterError {
    /// The device has no storage buffer to spare for the light list (WebGL2,
    /// or fewer than four storage buffers a shader stage), or this is a
    /// browser build, where the clustered shader is not enabled yet.
    Unsupported,
    /// A limit outside the range it may take.
    LimitOutOfRange { asked: u32, min: u32, max: u32 },
    /// A grid with an axis outside 1..=64 or more than 65,536 cells.
    GridOutOfRange { grid: [u32; 3] },
    /// The buffer these settings need is larger than the device binds.
    TooLarge { bytes: u64, limit: u64 },
}

impl fmt::Display for LightClusterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Unsupported => write!(f, "this device cannot cluster lights: it has no storage buffer to spare for the light list"),
            Self::LimitOutOfRange { asked, min, max } => write!(f, "a limit of {asked} is outside {min}..={max}"),
            Self::GridOutOfRange { grid: [x, y, z] } => write!(
                f,
                "a {x} x {y} x {z} grid is outside 1..={MAX_GRID_AXIS} an axis and {MAX_GRID_CELLS} cells in all"
            ),
            Self::TooLarge { bytes, limit } => {
                write!(f, "the light buffer would be {bytes} bytes and the device binds at most {limit}")
            }
        }
    }
}

impl std::error::Error for LightClusterError {}

/// What the last frame did with its point and spot lights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LightStats {
    /// Point lights drawn.
    pub point: u32,
    /// Spot lights drawn.
    pub spot: u32,
    /// Visible point and spot lights not drawn: past `max_point_lights`,
    /// `max_spot_lights` or `max_unbounded_lights` — or past eight where the
    /// grid is off or unavailable.
    pub left_out: u32,
    /// Whether the frame's shading read the grid (as opposed to the frame
    /// uniform's eight of each kind).
    pub clustered: bool,
    /// Point lights every fragment evaluates: those with no `distance`, and
    /// the promoted ones.
    pub everywhere_point: u32,
    /// The same for spot lights.
    pub everywhere_spot: u32,
    /// Point lights with a range that are evaluated everywhere all the same,
    /// because listing them would have overrun `max_cluster_entries`. Raise
    /// that to get them culled again.
    pub promoted_point: u32,
    /// The same for spot lights.
    pub promoted_spot: u32,
    /// Entries in the index list this frame.
    pub cluster_entries: u32,
    /// The most point and spot lights any one cell evaluates, those that
    /// reach everywhere included.
    pub longest_list: u32,
    /// Lights that ask to cast a shadow and were given no shadow record:
    /// there are sixteen, and the lights a frame had before the grid (the
    /// first eight of each kind) take theirs first.
    pub unshadowed: u32,
    /// Spot lights whose `map` was not used: only the first eight spot
    /// lights may carry a cookie, as each is a layer of a texture array.
    pub cookies_dropped: u32,
}

/// Words in the buffer's header.
pub const HEADER_WORDS: usize = 36;
/// Bytes the shader's `LightClusters` struct needs bound: the header and one
/// cell of its runtime array.
pub const MIN_BINDING_BYTES: u64 = HEADER_WORDS as u64 * 4 + 16;
/// The header's fields, as word offsets. `LightClusters` in the shader
/// declares the same fields in the same order (a test compares them).
pub const W_MATRIX: usize = 0;
pub const W_ORIGIN: usize = 16;
pub const W_GRID: usize = 20;
pub const W_ZPARAMS: usize = 24;
pub const W_COUNTS: usize = 28;
pub const W_OFFSETS: usize = 32;
/// Cells in a point record (`PointLight`: position, colour, parameters).
pub const POINT_CELLS: u32 = 3;
/// Cells in a spot record (`SpotLight`: position, direction, colour,
/// parameters, cookie projection).
pub const SPOT_CELLS: u32 = 5;

/// How far a light's range is grown before it is binned: one part in ten
/// thousand. The shader's distance is an `f32`, and a point it puts just
/// inside the range must be inside the range binned.
const RANGE_PAD: f64 = 1e-4;
/// How far a spot's half angle is grown, in radians. The shader compares
/// cosines in `f32`: at a narrow cone a rounding of one unit in the last
/// place of the cosine is 3.5e-4 radians, so this covers every angle.
const ANGLE_PAD: f64 = 1e-3;
/// How far a tile boundary is moved, in normalised device coordinates,
/// before a light is tested against it. The shader's own coordinate is good
/// to about a millionth inside the frustum.
const NDC_PAD: f64 = 1e-4;
/// How far a slice boundary is moved, in slices, before any allowance for
/// the size of the numbers involved ([`slice_pad`]).
const SLICE_PAD: f64 = 1e-3;

/// The frame a grid is built for.
#[derive(Clone, Copy, Debug)]
pub struct ClusterFrame<'a> {
    /// World to view, column-major, as uploaded.
    pub view: &'a [f32; 16],
    /// View to clip, column-major: the projection before any sub-pixel
    /// jitter and before reversed depth, so the grid does not move with
    /// either.
    pub projection: &'a [f32; 16],
    /// The camera's near and far planes, as view depths.
    pub near: f32,
    pub far: f32,
    pub grid: [u32; 3],
    pub max_entries: u32,
    /// Point lights: position, colour, `[distance, decay, _, _]`.
    pub points: &'a [[f32; 12]],
    /// Spot lights: position, direction, colour, `[distance, decay, cos
    /// outer, cos inner]`, cookie projection.
    pub spots: &'a [[f32; 20]],
}

/// What a build put where.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClusterStats {
    /// Lights evaluated for every fragment, `[point, spot]`.
    pub everywhere: [u32; 2],
    /// Of those, lights with a range moved there for the entry budget.
    pub promoted: [u32; 2],
    pub entries: u32,
    /// The most lights one cell evaluates, `everywhere` included.
    pub longest_list: u32,
    /// The grid uploaded: the one asked for, or `[1, 1, 1]` when no light
    /// has a range.
    pub grid: [u32; 3],
}

/// A light with a range, in view space.
#[derive(Clone, Copy, Debug)]
struct Local {
    /// 0 point, 1 spot.
    kind: u8,
    /// Its index among the frame's lights of its kind.
    input: u32,
    /// A sphere around everything it lights.
    s: [f64; 3],
    rs: f64,
    /// A spot's cone: apex, unit axis, the padded half angle's cosine and
    /// sine, and the padded range. `cone` is false for a point light and for
    /// a spot too wide to be worth testing.
    cone: bool,
    apex: [f64; 3],
    axis: [f64; 3],
    cos_th: f64,
    sin_th: f64,
    reach: f64,
    /// Moved to the lights evaluated everywhere, for the entry budget.
    promoted: bool,
}

/// A plane `n · p + o`, `n` of unit length.
#[derive(Clone, Copy, Debug)]
struct Plane {
    n: [f64; 3],
    o: f64,
}

impl Plane {
    fn dist(&self, p: [f64; 3]) -> f64 {
        dot(self.n, p) + self.o
    }
}

/// An interior froxel: the box around it, and that box's bounding sphere.
#[derive(Clone, Copy, Debug)]
struct Froxel {
    min: [f64; 3],
    max: [f64; 3],
    centre: [f64; 3],
    radius: f64,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Row `r` of a column-major 4 × 4.
fn row(m: &[f64; 16], r: usize) -> [f64; 4] {
    [m[r], m[4 + r], m[8 + r], m[12 + r]]
}

/// An affine column-major matrix applied to a point.
fn transform_point(m: &[f64; 16], p: [f64; 3]) -> [f64; 3] {
    [
        m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
        m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
        m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
    ]
}

fn transform_dir(m: &[f64; 16], d: [f64; 3]) -> [f64; 3] {
    [
        m[0] * d[0] + m[4] * d[1] + m[8] * d[2],
        m[1] * d[0] + m[5] * d[1] + m[9] * d[2],
        m[2] * d[0] + m[6] * d[1] + m[10] * d[2],
    ]
}

/// Whether `v` is a rotation and a translation, to one part in 10⁵: the only
/// kind of view matrix under which a light's range is still a sphere of the
/// same radius in view space.
fn is_rigid(v: &[f64; 16]) -> bool {
    let c = [[v[0], v[1], v[2]], [v[4], v[5], v[6]], [v[8], v[9], v[10]]];
    for a in 0..3 {
        for b in 0..3 {
            let want = if a == b { 1.0 } else { 0.0 };
            if !((dot(c[a], c[b]) - want).abs() <= 1e-5) {
                return false;
            }
        }
    }
    v[3].abs() <= 1e-6 && v[7].abs() <= 1e-6 && v[11].abs() <= 1e-6 && (v[15] - 1.0).abs() <= 1e-6
}

/// The allowance, in slices, for the shader computing a slice in `f32`: a
/// thousandth, plus two millionths of the size of the numbers it subtracts.
/// `depth · scale + bias` loses about one part in 10⁷ of `|bias|` when the
/// two nearly cancel, which they do when the lights sit in a thin band of
/// depth far from the camera.
fn slice_pad(bias: f64, slices: u32) -> f64 {
    SLICE_PAD + 2e-6 * (bias.abs() + slices as f64)
}

/// Builds a frame's light records and grid, and keeps its working memory, so
/// a steady frame allocates nothing.
#[derive(Clone, Debug, Default)]
pub struct LightClusterBuilder {
    words: Vec<u32>,
    /// The header as the shader reads it, for [`cluster_of`](Self::cluster_of).
    matrix: [f32; 16],
    origin: [f32; 3],
    grid: [u32; 4],
    zparams: [f32; 4],
    /// Record `k` of each kind is the frame's light `order[k]`.
    point_order: Vec<u32>,
    spot_order: Vec<u32>,
    /// The record each of the frame's lights became.
    point_record: Vec<u32>,
    spot_record: Vec<u32>,
    locals: Vec<Local>,
    /// Per local light, where its accepted cells start in `ids` and how many.
    spans: Vec<(u32, u32)>,
    ids: Vec<u32>,
    /// Per cell: local point lights, local spot lights.
    counts: Vec<[u32; 2]>,
    cursor: Vec<[u32; 2]>,
    planes_x: Vec<[Plane; 2]>,
    planes_y: Vec<[Plane; 2]>,
    froxels: Vec<Froxel>,
    by_entries: Vec<u32>,
}

impl LightClusterBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// The header of a buffer that sends the shader to the frame uniform's
    /// light arrays: all zero, `grid.w` included. A new buffer reads the same.
    pub fn uniform_header() -> [u32; HEADER_WORDS] {
        [0; HEADER_WORDS]
    }

    /// The buffer for the last [`build`](Self::build): the header and the
    /// cells in use.
    pub fn words(&self) -> &[u32] {
        &self.words
    }

    /// Which of the frame's point lights each point record is.
    pub fn point_order(&self) -> &[u32] {
        &self.point_order
    }

    /// Which of the frame's spot lights each spot record is.
    pub fn spot_order(&self) -> &[u32] {
        &self.spot_order
    }

    /// Bin `frame`'s lights. Never fails: a light or a camera the grid cannot
    /// place (a position that is not finite, a view matrix with a scale in
    /// it) is evaluated everywhere, which is always right.
    pub fn build(&mut self, frame: &ClusterFrame<'_>) -> ClusterStats {
        let v = frame.view.map(f64::from);
        let p = frame.projection.map(f64::from);
        let asked = [
            frame.grid[0].clamp(1, MAX_GRID_AXIS),
            frame.grid[1].clamp(1, MAX_GRID_AXIS),
            frame.grid[2].clamp(1, MAX_GRID_AXIS),
        ];
        let camera_ok = is_rigid(&v) && p.iter().all(|e| e.is_finite());

        // Each light: a sphere around what it lights, in view space, or
        // "everywhere".
        self.locals.clear();
        if camera_ok {
            for (i, l) in frame.points.iter().enumerate() {
                let distance = l[8] as f64;
                let centre = transform_point(&v, [l[0] as f64, l[1] as f64, l[2] as f64]);
                if !(distance > 0.0 && distance.is_finite() && centre.iter().all(|c| c.is_finite()))
                {
                    continue;
                }
                self.locals.push(Local {
                    kind: 0,
                    input: i as u32,
                    s: centre,
                    rs: distance * (1.0 + RANGE_PAD),
                    cone: false,
                    apex: centre,
                    axis: [0.0; 3],
                    cos_th: 0.0,
                    sin_th: 1.0,
                    reach: distance,
                    promoted: false,
                });
            }
            for (i, l) in frame.spots.iter().enumerate() {
                let distance = l[12] as f64;
                let apex = transform_point(&v, [l[0] as f64, l[1] as f64, l[2] as f64]);
                let axis = transform_dir(&v, [l[4] as f64, l[5] as f64, l[6] as f64]);
                let len = dot(axis, axis).sqrt();
                let cos_outer = l[14] as f64;
                if !(distance > 0.0
                    && distance.is_finite()
                    && apex.iter().all(|c| c.is_finite())
                    && len.is_finite()
                    && len > 1e-12
                    && cos_outer.is_finite())
                {
                    continue;
                }
                let axis = [axis[0] / len, axis[1] / len, axis[2] / len];
                let reach = distance * (1.0 + RANGE_PAD);
                let angle = cos_outer.clamp(-1.0, 1.0).acos();
                let mut local = Local {
                    kind: 1,
                    input: i as u32,
                    s: apex,
                    rs: reach,
                    cone: false,
                    apex,
                    axis,
                    cos_th: 0.0,
                    sin_th: 1.0,
                    reach,
                    promoted: false,
                };
                // Narrower than a hemisphere: a sphere around the lit sector
                // (the part of the range ball inside the cone), and the cone
                // itself for the froxel test. Up to 45° the smallest such
                // sphere passes through the apex and the rim; past that it is
                // centred on the rim's plane.
                if angle < std::f64::consts::FRAC_PI_2 - ANGLE_PAD {
                    let th = angle + ANGLE_PAD;
                    let (sin_th, cos_th) = th.sin_cos();
                    let (along, radius) = if th <= std::f64::consts::FRAC_PI_4 {
                        (reach / (2.0 * cos_th), reach / (2.0 * cos_th))
                    } else {
                        (reach * cos_th, reach * sin_th)
                    };
                    local.s = [
                        apex[0] + axis[0] * along,
                        apex[1] + axis[1] * along,
                        apex[2] + axis[2] * along,
                    ];
                    local.rs = radius;
                    local.cone = true;
                    local.cos_th = cos_th;
                    local.sin_th = sin_th;
                }
                self.locals.push(local);
            }
        }

        let grid = if self.locals.is_empty() {
            [1, 1, 1]
        } else {
            asked
        };
        let [nx, ny, nz] = grid.map(|n| n as usize);
        let cells = nx * ny * nz;

        // The slices of depth, fitted to the lights: from the nearest point
        // any ranged light reaches to the farthest, inside the camera's own
        // near and far. Even in the logarithm of depth for a perspective
        // camera, where a froxel then stays as deep as it is wide; even in
        // depth for an orthographic one, whose depth may be negative.
        let (near, far) = (frame.near as f64, frame.far as f64);
        let mut zn = f64::INFINITY;
        let mut zf = f64::NEG_INFINITY;
        for l in &self.locals {
            let dc = -l.s[2];
            zn = zn.min(dc - l.rs);
            zf = zf.max(dc + l.rs);
        }
        if near.is_finite() {
            zn = zn.max(near);
        }
        if far.is_finite() {
            zf = zf.min(far);
        }
        if !zn.is_finite() {
            zn = 0.0;
        }
        let log = p[11].abs() > 0.5 && zn > 0.0;
        if log {
            if !(zf > zn * (1.0 + 1e-3) + 1e-6) {
                zf = zn * (1.0 + 1e-3) + 1e-3;
            }
        } else {
            let min_span = (1e-3 * zn.abs()).max(1e-3);
            if !(zf > zn + min_span) {
                zf = zn + min_span;
            }
        }
        let f = |d: f64| if log { d.log2() } else { d };
        let scale = nz as f64 / (f(zf) - f(zn));
        // As the shader holds them, so the boundaries binned against are the
        // boundaries it quantises to.
        let zs = (scale as f32) as f64;
        let zb = ((-f(zn) * scale) as f32) as f64;
        let kpad = slice_pad(zb, nz as u32);
        let unslice = |k: f64| {
            if log {
                ((k - zb) / zs).exp2()
            } else {
                (k - zb) / zs
            }
        };

        // The matrix the shader looks a position up with: the projection's
        // x, y and w rows, and view depth in place of clip z. Relative to a
        // point at the eye, so the subtraction that would lose the low bits
        // of a far-away position is of two nearby numbers instead.
        let eye = {
            let t = [v[12], v[13], v[14]];
            let e = [
                -(v[0] * t[0] + v[1] * t[1] + v[2] * t[2]),
                -(v[4] * t[0] + v[5] * t[1] + v[6] * t[2]),
                -(v[8] * t[0] + v[9] * t[1] + v[10] * t[2]),
            ];
            if camera_ok && e.iter().all(|c| c.is_finite() && c.abs() < 1e30) {
                e.map(|c| c as f32)
            } else {
                [0.0; 3]
            }
        };
        let (px, py, pw) = (row(&p, 0), row(&p, 1), row(&p, 3));
        let mut m = [0.0f32; 16];
        if camera_ok {
            let o = eye.map(f64::from);
            let vr: [[f64; 4]; 4] = [row(&v, 0), row(&v, 1), row(&v, 2), row(&v, 3)];
            for (r, pr) in [px, py, [0.0, 0.0, -1.0, 0.0], pw].into_iter().enumerate() {
                // Row r of (rows of P, with view depth third) · V.
                let a: [f64; 4] = std::array::from_fn(|c| (0..4).map(|k| pr[k] * vr[k][c]).sum());
                for c in 0..3 {
                    m[c * 4 + r] = a[c] as f32;
                }
                m[12 + r] = (a[0] * o[0] + a[1] * o[1] + a[2] * o[2] + a[3]) as f32;
            }
        }
        self.matrix = m;
        self.origin = eye;
        self.grid = [grid[0], grid[1], grid[2], 1];
        self.zparams = [zs as f32, zb as f32, if log { 0.0 } else { 1.0 }, 0.0];

        // Tile boundaries as planes in view space. Clip x over clip w is the
        // boundary value `c` where `(Px - c·Pw) · p = 0`, and above it on
        // that plane's positive side wherever w is positive. Each boundary
        // twice: moved out by the pad for the test from either side.
        let boundary_plane = |r: [f64; 4], c: f64, degenerate: f64| -> Plane {
            let n = [r[0] - c * pw[0], r[1] - c * pw[1], r[2] - c * pw[2]];
            let len = dot(n, n).sqrt();
            if !(len > 1e-300) || !len.is_finite() {
                // No plane: a distance that never excludes a tile.
                return Plane {
                    n: [0.0; 3],
                    o: degenerate,
                };
            }
            Plane {
                n: [n[0] / len, n[1] / len, n[2] / len],
                o: (r[3] - c * pw[3]) / len,
            }
        };
        self.planes_x.clear();
        self.planes_y.clear();
        if !self.locals.is_empty() {
            for i in 0..=nx {
                let c = -1.0 + 2.0 * i as f64 / nx as f64;
                self.planes_x.push([
                    boundary_plane(px, c + NDC_PAD, f64::NEG_INFINITY),
                    boundary_plane(px, c - NDC_PAD, f64::INFINITY),
                ]);
            }
            for j in 0..=ny {
                let c = -1.0 + 2.0 * j as f64 / ny as f64;
                self.planes_y.push([
                    boundary_plane(py, c + NDC_PAD, f64::NEG_INFINITY),
                    boundary_plane(py, c - NDC_PAD, f64::INFINITY),
                ]);
            }
        }

        // Interior froxels (no index on the grid's shell) are bounded, so a
        // light's sphere can be tested against each one's box. The box is
        // around the froxel as the pads grow it: its eight corners are where
        // two padded tile planes meet a padded slice plane.
        self.froxels.clear();
        let mut refine = !self.locals.is_empty() && nx >= 3 && ny >= 3 && nz >= 3;
        if refine {
            'boxes: for k in 1..nz - 1 {
                let depths = [unslice(k as f64 - kpad), unslice(k as f64 + 1.0 + kpad)];
                for j in 1..ny - 1 {
                    let ys = [
                        -1.0 + 2.0 * j as f64 / ny as f64 - NDC_PAD,
                        -1.0 + 2.0 * (j + 1) as f64 / ny as f64 + NDC_PAD,
                    ];
                    for i in 1..nx - 1 {
                        let xs = [
                            -1.0 + 2.0 * i as f64 / nx as f64 - NDC_PAD,
                            -1.0 + 2.0 * (i + 1) as f64 / nx as f64 + NDC_PAD,
                        ];
                        let mut min = [f64::INFINITY; 3];
                        let mut max = [f64::NEG_INFINITY; 3];
                        for corner in 0..8 {
                            let (bx, by, d) =
                                (xs[corner & 1], ys[(corner >> 1) & 1], depths[corner >> 2]);
                            let z = -d;
                            // Two planes and z = -d: a 2 × 2 system in x, y.
                            let (a11, a12) = (px[0] - bx * pw[0], px[1] - bx * pw[1]);
                            let (a21, a22) = (py[0] - by * pw[0], py[1] - by * pw[1]);
                            let b1 = -((px[2] - bx * pw[2]) * z + (px[3] - bx * pw[3]));
                            let b2 = -((py[2] - by * pw[2]) * z + (py[3] - by * pw[3]));
                            let det = a11 * a22 - a12 * a21;
                            let size = (a11.abs() + a12.abs()) * (a21.abs() + a22.abs());
                            if !(det.abs() > 1e-9 * size) {
                                refine = false;
                                break 'boxes;
                            }
                            let c = [(b1 * a22 - a12 * b2) / det, (a11 * b2 - b1 * a21) / det, z];
                            let w = pw[0] * c[0] + pw[1] * c[1] + pw[2] * c[2] + pw[3];
                            if !(w > 0.0) || !c.iter().all(|e| e.is_finite()) {
                                refine = false;
                                break 'boxes;
                            }
                            for a in 0..3 {
                                min[a] = min[a].min(c[a]);
                                max[a] = max[a].max(c[a]);
                            }
                        }
                        // A millionth of its size more, for this arithmetic.
                        let mut half = 0.0;
                        let mut centre = [0.0; 3];
                        for a in 0..3 {
                            let grow = 1e-6 * (max[a] - min[a]);
                            min[a] -= grow;
                            max[a] += grow;
                            centre[a] = 0.5 * (min[a] + max[a]);
                            half += (0.5 * (max[a] - min[a])).powi(2);
                        }
                        self.froxels.push(Froxel {
                            min,
                            max,
                            centre,
                            radius: half.sqrt(),
                        });
                    }
                }
            }
        }

        // Pass 1: each light's cells, and how many lights each cell has.
        self.spans.clear();
        self.ids.clear();
        self.counts.clear();
        self.counts.resize(cells, [0, 0]);
        for li in 0..self.locals.len() {
            let l = self.locals[li];
            let start = self.ids.len() as u32;
            'light: {
                let dc = -l.s[2];
                let (lo, hi) = (dc - l.rs, dc + l.rs);
                // A perspective camera sees nothing at or behind its eye
                // plane, and the lookup is not defined there.
                if log && !(hi > 0.0) {
                    break 'light;
                }
                let slice = |d: f64, pad: f64| -> usize {
                    let k = if log && !(d > 0.0) {
                        f64::NEG_INFINITY
                    } else {
                        f(d) * zs + zb + pad
                    };
                    // `as` saturates, and takes NaN to 0.
                    (k.floor().max(0.0) as usize).min(nz - 1)
                };
                let (k0, k1) = (slice(lo, -kpad), slice(hi, kpad));
                // Tile t is wholly to the light's left when the light is on
                // the far side of t's right boundary, and to its right when
                // on the near side of t's left one. The outermost tiles have
                // no outer boundary: they run on for ever.
                let range = |planes: &[[Plane; 2]], n: usize| -> (usize, usize) {
                    let mut first = n - 1;
                    for t in 0..n - 1 {
                        if !(planes[t + 1][0].dist(l.s) >= l.rs) {
                            first = t;
                            break;
                        }
                    }
                    let mut last = 0;
                    for t in (1..n).rev() {
                        if !(-planes[t][1].dist(l.s) >= l.rs) {
                            last = t;
                            break;
                        }
                    }
                    (first, last)
                };
                let (i0, i1) = range(&self.planes_x, nx);
                let (j0, j1) = range(&self.planes_y, ny);
                if i0 > i1 || j0 > j1 || k0 > k1 {
                    break 'light;
                }
                for k in k0..=k1 {
                    for j in j0..=j1 {
                        for i in i0..=i1 {
                            let interior =
                                i > 0 && i < nx - 1 && j > 0 && j < ny - 1 && k > 0 && k < nz - 1;
                            if refine && interior {
                                let b = &self.froxels
                                    [((k - 1) * (ny - 2) + (j - 1)) * (nx - 2) + (i - 1)];
                                // The light's sphere against the box.
                                let mut d2 = 0.0;
                                for a in 0..3 {
                                    let e = (b.min[a] - l.s[a]).max(l.s[a] - b.max[a]).max(0.0);
                                    d2 += e * e;
                                }
                                if d2 > l.rs * l.rs {
                                    continue;
                                }
                                // A spot's cone against the box's sphere. The
                                // cone is convex (at most a half space), so a
                                // sphere beyond the plane that touches it
                                // along its nearest edge is outside it.
                                if l.cone {
                                    // The sphere above is around the lit
                                    // sector and bulges past the range at
                                    // its sides, so the range ball as well.
                                    let mut d2 = 0.0;
                                    for a in 0..3 {
                                        let e = (b.min[a] - l.apex[a])
                                            .max(l.apex[a] - b.max[a])
                                            .max(0.0);
                                        d2 += e * e;
                                    }
                                    if d2 > l.reach * l.reach {
                                        continue;
                                    }
                                    let to = [
                                        b.centre[0] - l.apex[0],
                                        b.centre[1] - l.apex[1],
                                        b.centre[2] - l.apex[2],
                                    ];
                                    let along = dot(to, l.axis);
                                    let across = (dot(to, to) - along * along).max(0.0).sqrt();
                                    if l.cos_th * across - l.sin_th * along > b.radius
                                        || along > b.radius + l.reach
                                        || along < -b.radius
                                    {
                                        continue;
                                    }
                                }
                            }
                            let id = i + nx * (j + ny * k);
                            self.ids.push(id as u32);
                            self.counts[id][l.kind as usize] += 1;
                        }
                    }
                }
            }
            self.spans.push((start, self.ids.len() as u32 - start));
        }

        // The entry budget: while the lists overrun it, the light listed for
        // the most cells is evaluated everywhere instead. That costs no
        // entries and changes no pixel — outside its range the shader gets
        // zero from it, as it does for any light.
        let budget = frame.max_entries as usize;
        let mut entries = self.ids.len();
        let mut promoted = [0u32; 2];
        if entries > budget {
            self.by_entries.clear();
            self.by_entries.extend(0..self.locals.len() as u32);
            let spans = &self.spans;
            self.by_entries.sort_by(|&a, &b| {
                spans[b as usize]
                    .1
                    .cmp(&spans[a as usize].1)
                    .then(a.cmp(&b))
            });
            for &li in &self.by_entries {
                if entries <= budget {
                    break;
                }
                let li = li as usize;
                let (start, len) = self.spans[li];
                let kind = self.locals[li].kind as usize;
                for &id in &self.ids[start as usize..(start + len) as usize] {
                    self.counts[id as usize][kind] -= 1;
                }
                entries -= len as usize;
                self.locals[li].promoted = true;
                promoted[kind] += 1;
            }
        }

        // Records: the lights that reach everywhere first, then the local
        // ones, each in the frame's order.
        let (np, ns) = (frame.points.len(), frame.spots.len());
        self.point_record.clear();
        self.point_record.resize(np, u32::MAX);
        self.spot_record.clear();
        self.spot_record.resize(ns, u32::MAX);
        // `0` marks a listed light until its record number is known.
        for l in self.locals.iter().filter(|l| !l.promoted) {
            match l.kind {
                0 => self.point_record[l.input as usize] = 0,
                _ => self.spot_record[l.input as usize] = 0,
            }
        }
        let number = |record: &mut [u32], order: &mut Vec<u32>| -> u32 {
            order.clear();
            for (i, r) in record.iter_mut().enumerate() {
                if *r == u32::MAX {
                    *r = order.len() as u32;
                    order.push(i as u32);
                }
            }
            let everywhere = order.len() as u32;
            for (i, r) in record.iter_mut().enumerate() {
                if order[..everywhere as usize]
                    .binary_search(&(i as u32))
                    .is_err()
                {
                    *r = order.len() as u32;
                    order.push(i as u32);
                }
            }
            everywhere
        };
        let everywhere = [
            number(&mut self.point_record, &mut self.point_order),
            number(&mut self.spot_record, &mut self.spot_order),
        ];

        // The buffer.
        let off_points = 0u32;
        let off_spots = off_points + POINT_CELLS * np as u32;
        let off_table = off_spots + SPOT_CELLS * ns as u32;
        let off_index = off_table + cells as u32;
        let total_cells = off_index as usize + entries.div_ceil(4);
        self.words.clear();
        self.words.resize(HEADER_WORDS + 4 * total_cells.max(1), 0);
        let w = &mut self.words;
        for (k, e) in self.matrix.iter().enumerate() {
            w[W_MATRIX + k] = e.to_bits();
        }
        for k in 0..3 {
            w[W_ORIGIN + k] = self.origin[k].to_bits();
        }
        w[W_GRID..W_GRID + 4].copy_from_slice(&self.grid);
        for k in 0..4 {
            w[W_ZPARAMS + k] = self.zparams[k].to_bits();
        }
        w[W_COUNTS..W_COUNTS + 4].copy_from_slice(&[
            everywhere[0],
            everywhere[1],
            np as u32,
            ns as u32,
        ]);
        w[W_OFFSETS..W_OFFSETS + 4].copy_from_slice(&[off_points, off_spots, off_table, off_index]);
        let cell = |c: u32| HEADER_WORDS + 4 * c as usize;
        for (k, &i) in self.point_order.iter().enumerate() {
            let at = cell(off_points + POINT_CELLS * k as u32);
            for (dst, src) in w[at..at + 12].iter_mut().zip(&frame.points[i as usize]) {
                *dst = src.to_bits();
            }
        }
        for (k, &i) in self.spot_order.iter().enumerate() {
            let at = cell(off_spots + SPOT_CELLS * k as u32);
            for (dst, src) in w[at..at + 20].iter_mut().zip(&frame.spots[i as usize]) {
                *dst = src.to_bits();
            }
        }
        // Pass 2: a running sum gives each cell's start, and the lights are
        // written in record order — points, then spots — so every list is
        // ascending and the same from frame to frame.
        let mut first = 0u32;
        let mut longest = 0u32;
        self.cursor.clear();
        self.cursor.resize(cells, [0, 0]);
        for id in 0..cells {
            let [cp, cs] = self.counts[id];
            let at = cell(off_table + id as u32);
            w[at..at + 4].copy_from_slice(&[first, cp, cs, 0]);
            self.cursor[id] = [first, first + cp];
            first += cp + cs;
            longest = longest.max(cp + cs);
        }
        let index_at = cell(off_index);
        for (li, l) in self.locals.iter().enumerate() {
            if l.promoted {
                continue;
            }
            let (start, len) = self.spans[li];
            let kind = l.kind as usize;
            let record = match l.kind {
                0 => self.point_record[l.input as usize],
                _ => self.spot_record[l.input as usize],
            };
            for &id in &self.ids[start as usize..(start + len) as usize] {
                let slot = &mut self.cursor[id as usize][kind];
                w[index_at + *slot as usize] = record;
                *slot += 1;
            }
        }

        ClusterStats {
            everywhere,
            promoted,
            entries: entries as u32,
            longest_list: everywhere[0] + everywhere[1] + longest,
            grid,
        }
    }

    /// The cell the shader's `cl_lights_at` reads for `world`: the same
    /// operations on the same `f32` values.
    pub fn cluster_of(&self, world: [f32; 3]) -> usize {
        let (m, g) = (&self.matrix, self.grid);
        let d = [
            world[0] - self.origin[0],
            world[1] - self.origin[1],
            world[2] - self.origin[2],
        ];
        let c: [f32; 4] =
            std::array::from_fn(|r| m[r] * d[0] + m[4 + r] * d[1] + m[8 + r] * d[2] + m[12 + r]);
        let depth = if self.zparams[2] > 0.5 {
            c[2]
        } else {
            c[2].max(1e-30).log2()
        };
        let t = [
            (c[0] / c[3] * 0.5 + 0.5) * g[0] as f32,
            (c[1] / c[3] * 0.5 + 0.5) * g[1] as f32,
            depth * self.zparams[0] + self.zparams[1],
        ];
        // `as` saturates and takes NaN to 0, as the shader's clamp does.
        let cell: [u32; 3] =
            std::array::from_fn(|a| (t[a].floor().max(0.0) as u32).min(g[a].max(1) - 1));
        (cell[0] + g[0] * (cell[1] + g[1] * cell[2])) as usize
    }

    /// The frame's lights the shader evaluates at `world`, as indices into
    /// [`ClusterFrame::points`] and [`ClusterFrame::spots`]: read back out
    /// of [`words`](Self::words) the way `cl_point` and `cl_spot` read it.
    pub fn lights_at(&self, world: [f32; 3]) -> (Vec<u32>, Vec<u32>) {
        let w = &self.words;
        if w.len() < HEADER_WORDS + 4 {
            return (Vec::new(), Vec::new());
        }
        let cell = |c: u32| HEADER_WORDS + 4 * c as usize;
        let (counts, offsets) = (&w[W_COUNTS..W_COUNTS + 4], &w[W_OFFSETS..W_OFFSETS + 4]);
        let rec = cell(offsets[2] + self.cluster_of(world) as u32);
        let (first, local_points, local_spots) = (w[rec], w[rec + 1], w[rec + 2]);
        let index = |i: u32| w[cell(offsets[3]) + i as usize];
        let points = (0..counts[0] + local_points)
            .map(|i| {
                if i < counts[0] {
                    i
                } else {
                    index(first + i - counts[0])
                }
            })
            .map(|k| self.point_order[k as usize])
            .collect();
        let spots = (0..counts[1] + local_spots)
            .map(|i| {
                if i < counts[1] {
                    i
                } else {
                    index(first + local_points + i - counts[1])
                }
            })
            .map(|k| self.spot_order[k as usize])
            .collect();
        (points, spots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// xorshift64*: the tests' own numbers, the same on every run.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
        }

        fn range(&mut self, a: f64, b: f64) -> f64 {
            a + (b - a) * self.next()
        }

        fn unit(&mut self) -> [f64; 3] {
            loop {
                let v = [
                    self.range(-1.0, 1.0),
                    self.range(-1.0, 1.0),
                    self.range(-1.0, 1.0),
                ];
                let l = dot(v, v).sqrt();
                if l > 0.1 && l <= 1.0 {
                    return [v[0] / l, v[1] / l, v[2] / l];
                }
            }
        }
    }

    fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    fn add(a: [f64; 3], b: [f64; 3], s: f64) -> [f64; 3] {
        [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
    }

    fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    fn unit(a: [f64; 3]) -> [f64; 3] {
        let l = dot(a, a).sqrt();
        [a[0] / l, a[1] / l, a[2] / l]
    }

    /// three.js's camera: looking down its own -z, x to the right.
    fn look_at(eye: [f64; 3], target: [f64; 3], up: [f64; 3]) -> [f32; 16] {
        let z = unit(sub(eye, target));
        let x = unit(cross(up, z));
        let y = cross(z, x);
        [
            x[0],
            y[0],
            z[0],
            0.0,
            x[1],
            y[1],
            z[1],
            0.0,
            x[2],
            y[2],
            z[2],
            0.0,
            -dot(x, eye),
            -dot(y, eye),
            -dot(z, eye),
            1.0,
        ]
        .map(|e| e as f32)
    }

    /// three.js `Matrix4.makePerspective`, for a window on the near plane.
    fn frustum(l: f64, r: f64, b: f64, t: f64, n: f64, f: f64) -> [f32; 16] {
        let mut m = [0.0; 16];
        m[0] = 2.0 * n / (r - l);
        m[5] = 2.0 * n / (t - b);
        m[8] = (r + l) / (r - l);
        m[9] = (t + b) / (t - b);
        m[10] = -(f + n) / (f - n);
        m[11] = -1.0;
        m[14] = -2.0 * f * n / (f - n);
        m.map(|e| e as f32)
    }

    fn perspective(fov_y_degrees: f64, aspect: f64, n: f64, f: f64) -> [f32; 16] {
        let t = n * (fov_y_degrees.to_radians() * 0.5).tan();
        frustum(-t * aspect, t * aspect, -t, t, n, f)
    }

    /// three.js `Matrix4.makeOrthographic`.
    fn orthographic(l: f64, r: f64, b: f64, t: f64, n: f64, f: f64) -> [f32; 16] {
        let mut m = [0.0; 16];
        m[0] = 2.0 / (r - l);
        m[5] = 2.0 / (t - b);
        m[10] = -2.0 / (f - n);
        m[12] = -(r + l) / (r - l);
        m[13] = -(t + b) / (t - b);
        m[14] = -(f + n) / (f - n);
        m[15] = 1.0;
        m.map(|e| e as f32)
    }

    #[derive(Clone)]
    struct Camera {
        view: [f32; 16],
        projection: [f32; 16],
        near: f32,
        far: f32,
    }

    /// A perspective camera, one whose window is off its axis, and an
    /// orthographic one looking down with its near plane behind it — each
    /// moved by `offset` from the world origin.
    fn cameras(offset: [f64; 3]) -> Vec<Camera> {
        let at = |p: [f64; 3]| add(p, offset, 1.0);
        vec![
            Camera {
                view: look_at(at([0.0, 3.0, 14.0]), at([0.0, 1.0, 0.0]), [0.0, 1.0, 0.0]),
                projection: perspective(60.0, 16.0 / 9.0, 0.1, 200.0),
                near: 0.1,
                far: 200.0,
            },
            Camera {
                view: look_at(at([9.0, 4.0, -12.0]), at([0.0, 2.0, 0.0]), [0.0, 1.0, 0.0]),
                projection: frustum(-0.02, 0.12, -0.05, 0.03, 0.1, 300.0),
                near: 0.1,
                far: 300.0,
            },
            Camera {
                view: look_at(at([0.0, 10.0, 0.0]), at([0.0, 0.0, 0.0]), [0.0, 0.0, -1.0]),
                projection: orthographic(-20.0, 20.0, -12.0, 12.0, -30.0, 60.0),
                near: -30.0,
                far: 60.0,
            },
        ]
    }

    fn point(pos: [f64; 3], distance: f64) -> [f32; 12] {
        [
            pos[0], pos[1], pos[2], 0.0, 1.0, 1.0, 1.0, 0.0, distance, 2.0, 0.0, 0.0,
        ]
        .map(|e| e as f32)
    }

    fn spot(pos: [f64; 3], dir: [f64; 3], distance: f64, angle: f64) -> [f32; 20] {
        [
            pos[0],
            pos[1],
            pos[2],
            0.0,
            dir[0],
            dir[1],
            dir[2],
            0.0,
            1.0,
            1.0,
            1.0,
            0.0,
            distance,
            2.0,
            angle.cos(),
            (angle * 0.8).cos(),
            0.0,
            0.0,
            0.0,
            0.0,
        ]
        .map(|e| e as f32)
    }

    struct Lights {
        points: Vec<[f32; 12]>,
        spots: Vec<[f32; 20]>,
    }

    /// 24 point lights and 16 spots in a 30 × 10 × 30 box about `offset`:
    /// ranges from half a unit to fifteen, cones from 6° to a hemisphere, and
    /// a few of each with no range at all.
    fn lights(rng: &mut Rng, offset: [f64; 3]) -> Lights {
        let place = |rng: &mut Rng| {
            add(
                [
                    rng.range(-15.0, 15.0),
                    rng.range(-2.0, 8.0),
                    rng.range(-15.0, 15.0),
                ],
                offset,
                1.0,
            )
        };
        let points = (0..24)
            .map(|i| {
                let distance = if i % 11 == 5 {
                    0.0
                } else {
                    rng.range(0.5, 8.0)
                };
                point(place(rng), distance)
            })
            .collect();
        let spots = (0..16)
            .map(|i| {
                let distance = if i % 7 == 3 {
                    0.0
                } else {
                    rng.range(2.0, 15.0)
                };
                let angle = match i % 8 {
                    6 => std::f64::consts::FRAC_PI_2,
                    7 => 0.1,
                    _ => rng.range(0.1, 1.5),
                };
                spot(place(rng), rng.unit(), distance, angle)
            })
            .collect();
        Lights { points, spots }
    }

    fn f3(p: [f32; 3]) -> [f64; 3] {
        p.map(f64::from)
    }

    /// Whether point light `l` lights `p` at all: inside its range, or it
    /// has none. In `f64`, from the values the shader is given.
    fn point_reaches(l: &[f32; 12], p: [f32; 3]) -> bool {
        let to = sub(f3([l[0], l[1], l[2]]), f3(p));
        l[8] <= 0.0 || dot(to, to).sqrt() < l[8] as f64
    }

    /// The same for a spot light: inside its range and inside its cone.
    fn spot_reaches(l: &[f32; 20], p: [f32; 3]) -> bool {
        let to = sub(f3(p), f3([l[0], l[1], l[2]]));
        let d = dot(to, to).sqrt();
        if d == 0.0 || !(l[12] <= 0.0 || d < l[12] as f64) {
            return false;
        }
        dot(to, unit(f3([l[4], l[5], l[6]]))) / d > l[14] as f64
    }

    /// Clip w of `p`: positive in front of a perspective camera's eye plane.
    fn clip_w(c: &Camera, p: [f32; 3]) -> f64 {
        let v = transform_point(&c.view.map(f64::from), f3(p));
        let w = row(&c.projection.map(f64::from), 3);
        w[0] * v[0] + w[1] * v[1] + w[2] * v[2] + w[3]
    }

    /// Points to ask about: scattered through the box the lights are in, just
    /// inside each point light's range, and just inside each spot's cone and
    /// range — where a list that was cut too tight would lose a light.
    fn samples(rng: &mut Rng, l: &Lights, offset: [f64; 3], scattered: usize) -> Vec<[f32; 3]> {
        let mut out: Vec<[f64; 3]> = Vec::new();
        for _ in 0..scattered {
            out.push(add(
                [
                    rng.range(-22.0, 22.0),
                    rng.range(-8.0, 14.0),
                    rng.range(-22.0, 22.0),
                ],
                offset,
                1.0,
            ));
        }
        for p in &l.points {
            let c = f3([p[0], p[1], p[2]]);
            for _ in 0..6 {
                out.push(add(c, rng.unit(), 0.9999 * p[8] as f64));
            }
        }
        for s in &l.spots {
            let apex = f3([s[0], s[1], s[2]]);
            let axis = unit(f3([s[4], s[5], s[6]]));
            let range = if s[12] > 0.0 { s[12] as f64 } else { 12.0 };
            let angle = (s[14] as f64).acos() * 0.9995;
            let side = unit(cross(
                axis,
                if axis[1].abs() < 0.9 {
                    [0.0, 1.0, 0.0]
                } else {
                    [1.0, 0.0, 0.0]
                },
            ));
            let other = cross(axis, side);
            out.push(add(apex, axis, 0.9995 * range));
            for _ in 0..6 {
                let turn = rng.range(0.0, std::f64::consts::TAU);
                let along = rng.range(0.05, 0.9995) * range;
                let rim = add([0.0; 3], side, turn.cos());
                let rim = add(rim, other, turn.sin());
                let dir = add(add([0.0; 3], axis, angle.cos()), rim, angle.sin());
                out.push(add(apex, dir, along));
            }
        }
        out.into_iter().map(|p| p.map(|e| e as f32)).collect()
    }

    /// Every light that reaches a sample in front of the eye plane is in the
    /// list the lookup gives for it. Returns the pairs checked and the mean
    /// length of the lists read.
    fn assert_no_light_is_missing(
        b: &LightClusterBuilder,
        c: &Camera,
        l: &Lights,
        points: &[[f32; 3]],
        what: &str,
    ) -> (usize, f64) {
        let (mut pairs, mut listed, mut asked) = (0usize, 0usize, 0usize);
        for &p in points {
            if !(clip_w(c, p) > 0.0) {
                continue;
            }
            let (lp, ls) = b.lights_at(p);
            listed += lp.len() + ls.len();
            asked += 1;
            for (i, light) in l.points.iter().enumerate() {
                if point_reaches(light, p) {
                    pairs += 1;
                    assert!(
                        lp.contains(&(i as u32)),
                        "{what}: point light {i} reaches {p:?} and is not in its cell's list"
                    );
                }
            }
            for (i, light) in l.spots.iter().enumerate() {
                if spot_reaches(light, p) {
                    pairs += 1;
                    assert!(
                        ls.contains(&(i as u32)),
                        "{what}: spot light {i} reaches {p:?} and is not in its cell's list"
                    );
                }
            }
        }
        (pairs, listed as f64 / asked.max(1) as f64)
    }

    fn frame<'a>(
        c: &'a Camera,
        l: &'a Lights,
        grid: [u32; 3],
        max_entries: u32,
    ) -> ClusterFrame<'a> {
        ClusterFrame {
            view: &c.view,
            projection: &c.projection,
            near: c.near,
            far: c.far,
            grid,
            max_entries,
            points: &l.points,
            spots: &l.spots,
        }
    }

    /// The correctness of the whole scheme, by brute force: three cameras,
    /// five grids, the camera at the world origin and ten thousand to a
    /// million units from it.
    #[test]
    fn every_light_that_reaches_a_point_is_in_its_cluster() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let mut b = LightClusterBuilder::new();
        let (mut pairs, mut shorter) = (0usize, 0usize);
        for scale in [0.0, 1e4, 1e5, 1e6] {
            let offset = [scale, 0.5 * scale, -0.25 * scale];
            for (ci, c) in cameras(offset).iter().enumerate() {
                for grid in [[16, 9, 24], [4, 4, 4], [1, 1, 1], [32, 18, 32], [2, 1, 3]] {
                    let l = lights(&mut rng, offset);
                    let points = samples(&mut rng, &l, offset, 500);
                    let stats = b.build(&frame(c, &l, grid, 1 << 20));
                    assert_eq!(stats.promoted, [0, 0]);
                    let what = format!("camera {ci}, grid {grid:?}, offset {scale}");
                    let (n, mean) = assert_no_light_is_missing(&b, c, &l, &points, &what);
                    pairs += n;
                    // A grid worth the name leaves most lights off most lists.
                    if grid == [16, 9, 24] || grid == [32, 18, 32] {
                        assert!(
                            mean < 0.6 * 40.0,
                            "{what}: lists average {mean} of 40 lights"
                        );
                        shorter += 1;
                    }
                }
            }
        }
        assert!(
            pairs > 100_000,
            "only {pairs} (light, point) pairs were checked"
        );
        assert_eq!(shorter, 24);
    }

    /// Gauss-Jordan, for the tightness test's own unprojection.
    fn invert(m: &[f64; 16]) -> [f64; 16] {
        // Row-major working copy beside an identity.
        let mut a = [[0.0f64; 8]; 4];
        for r in 0..4 {
            for c in 0..4 {
                a[r][c] = m[c * 4 + r];
            }
            a[r][4 + r] = 1.0;
        }
        for c in 0..4 {
            let pivot = (c..4)
                .max_by(|&x, &y| a[x][c].abs().total_cmp(&a[y][c].abs()))
                .unwrap();
            a.swap(c, pivot);
            let d = a[c][c];
            for k in 0..8 {
                a[c][k] /= d;
            }
            for r in 0..4 {
                if r != c {
                    let f = a[r][c];
                    for k in 0..8 {
                        a[r][k] -= f * a[c][k];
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

    /// The view-space box around froxel `(i, j, k)`, worked out another way
    /// than the builder's: each corner is where the ray unprojected through
    /// the inverse projection at the tile's corner meets the slice's depth.
    fn froxel_box(
        b: &LightClusterBuilder,
        c: &Camera,
        grid: [u32; 3],
        cell: [u32; 3],
    ) -> ([f64; 3], [f64; 3]) {
        let inv = invert(&c.projection.map(f64::from));
        let unproject = |x: f64, y: f64, z: f64| -> [f64; 3] {
            let h: [f64; 4] =
                std::array::from_fn(|r| inv[r] * x + inv[4 + r] * y + inv[8 + r] * z + inv[12 + r]);
            [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
        };
        let (zs, zb, linear) = (b.zparams[0] as f64, b.zparams[1] as f64, b.zparams[2] > 0.5);
        let depth = |k: f64| {
            if linear {
                (k - zb) / zs
            } else {
                ((k - zb) / zs).exp2()
            }
        };
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for corner in 0..8u32 {
            let x = -1.0 + 2.0 * (cell[0] + (corner & 1)) as f64 / grid[0] as f64;
            let y = -1.0 + 2.0 * (cell[1] + ((corner >> 1) & 1)) as f64 / grid[1] as f64;
            let d = depth((cell[2] + (corner >> 2)) as f64);
            let (q0, q1) = (unproject(x, y, 0.1), unproject(x, y, 0.9));
            let t = (-d - q0[2]) / (q1[2] - q0[2]);
            let p = add(q0, sub(q1, q0), t);
            for a in 0..3 {
                min[a] = min[a].min(p[a]);
                max[a] = max[a].max(p[a]);
            }
        }
        (min, max)
    }

    fn sphere_touches_box(
        s: [f64; 3],
        r: f64,
        (min, max): ([f64; 3], [f64; 3]),
        grow: f64,
    ) -> bool {
        let mut d2 = 0.0;
        for a in 0..3 {
            let g = grow * (max[a] - min[a]);
            let e = (min[a] - g - s[a]).max(s[a] - max[a] - g).max(0.0);
            d2 += e * e;
        }
        d2 <= r * r
    }

    /// The lists of cell `id`, as indices into the frame's lights.
    fn lists(b: &LightClusterBuilder, id: usize) -> (Vec<u32>, Vec<u32>) {
        let w = b.words();
        let cell = |c: u32| HEADER_WORDS + 4 * c as usize;
        let rec = cell(w[W_OFFSETS + 2] + id as u32);
        let at = cell(w[W_OFFSETS + 3]);
        let points = (0..w[rec + 1])
            .map(|n| b.point_order()[w[at + (w[rec] + n) as usize] as usize])
            .collect();
        let spots = (0..w[rec + 2])
            .map(|n| b.spot_order()[w[at + (w[rec] + w[rec + 1] + n) as usize] as usize])
            .collect();
        (points, spots)
    }

    /// The other direction: an interior cell lists no light whose range
    /// misses the cell's box grown by a twentieth, so the lists are not merely
    /// complete, they are short. (A range can touch the box and miss the
    /// froxel inside it, so the converse is the test above, point by point.)
    #[test]
    fn interior_lists_hold_only_lights_whose_sphere_touches_the_froxel_box() {
        let mut rng = Rng(42);
        let mut b = LightClusterBuilder::new();
        let grid = [16u32, 9, 24];
        for (ci, c) in cameras([0.0; 3]).iter().enumerate() {
            let mut l = lights(&mut rng, [0.0; 3]);
            l.points.retain(|p| p[8] > 0.0);
            l.spots.retain(|s| s[12] > 0.0);
            b.build(&frame(c, &l, grid, 1 << 20));
            let view = c.view.map(f64::from);
            let (mut listed, mut all) = (0usize, 0usize);
            for k in 1..grid[2] - 1 {
                for j in 1..grid[1] - 1 {
                    for i in 1..grid[0] - 1 {
                        let id = (i + grid[0] * (j + grid[1] * k)) as usize;
                        let bx = froxel_box(&b, c, grid, [i, j, k]);
                        let (lp, ls) = lists(&b, id);
                        for (n, p) in l.points.iter().enumerate() {
                            let s = transform_point(&view, f3([p[0], p[1], p[2]]));
                            let r = p[8] as f64;
                            all += 1;
                            if lp.contains(&(n as u32)) {
                                listed += 1;
                                assert!(
                                    sphere_touches_box(s, r * 1.001, bx, 0.05),
                                    "camera {ci}: point light {n} is listed for cell {i},{j},{k}, which its range misses"
                                );
                            }
                        }
                        for &n in &ls {
                            let p = &l.spots[n as usize];
                            let s = transform_point(&view, f3([p[0], p[1], p[2]]));
                            assert!(
                                sphere_touches_box(s, p[12] as f64 * 1.001, bx, 0.05),
                                "camera {ci}: spot light {n} is listed for cell {i},{j},{k}, which its range misses"
                            );
                        }
                    }
                }
            }
            assert!(
                listed > 50,
                "camera {ci}: only {listed} lights listed for an interior cell"
            );
            assert!(
                listed * 5 < all,
                "camera {ci}: {listed} of {all} (light, cell) pairs listed"
            );
        }
    }

    /// A narrow spot is listed for far fewer cells than the ball of its
    /// range would be: the cone test does its work.
    #[test]
    fn a_narrow_cone_is_listed_for_fewer_cells_than_its_range_ball() {
        let c = &cameras([0.0; 3])[0];
        let mut b = LightClusterBuilder::new();
        let entries = |b: &mut LightClusterBuilder, angle: f64| {
            let l = Lights {
                points: Vec::new(),
                spots: vec![spot([0.0, 6.0, 0.0], [0.3, -1.0, 0.1], 9.0, angle)],
            };
            b.build(&frame(c, &l, [16, 9, 24], 1 << 20)).entries
        };
        let narrow = entries(&mut b, 0.15);
        let wide = entries(&mut b, std::f64::consts::FRAC_PI_2);
        assert!(
            narrow > 0 && narrow * 3 < wide,
            "a 0.15 rad cone in {narrow} cells, its hemisphere in {wide}"
        );
    }

    /// The buffer is self-consistent: sections where the header says, lists
    /// inside the index section and end to end, indices ascending and of
    /// local lights only, records the frame's own bits.
    #[test]
    fn lists_are_ascending_and_inside_the_buffer() {
        let mut rng = Rng(7);
        let mut b = LightClusterBuilder::new();
        for (c, grid) in cameras([0.0; 3])
            .iter()
            .zip([[16u32, 9, 24], [5, 3, 7], [2, 1, 3]])
        {
            let l = lights(&mut rng, [0.0; 3]);
            let stats = b.build(&frame(c, &l, grid, 1 << 20));
            let w = b.words();
            let cells = grid.iter().product::<u32>();
            let (np, ns) = (l.points.len() as u32, l.spots.len() as u32);
            assert_eq!(&w[W_GRID..W_GRID + 4], &[grid[0], grid[1], grid[2], 1]);
            assert_eq!(
                &w[W_COUNTS..W_COUNTS + 4],
                &[stats.everywhere[0], stats.everywhere[1], np, ns]
            );
            assert_eq!(
                &w[W_OFFSETS..W_OFFSETS + 4],
                &[0, 3 * np, 3 * np + 5 * ns, 3 * np + 5 * ns + cells]
            );
            let index_cells = stats.entries.div_ceil(4);
            assert_eq!(
                w.len(),
                HEADER_WORDS + 4 * (3 * np + 5 * ns + cells + index_cells) as usize
            );
            assert_eq!(w.len() % 4, 0, "the buffer ends on a whole cell");

            let cell = |c: u32| HEADER_WORDS + 4 * c as usize;
            let index = &w[cell(w[W_OFFSETS + 3])..];
            let mut next = 0;
            let mut longest = 0;
            for id in 0..cells {
                let rec = &w[cell(w[W_OFFSETS + 2] + id)..][..4];
                assert_eq!(rec[0], next, "cell {id} starts where the one before ended");
                assert_eq!(rec[3], 0);
                next += rec[1] + rec[2];
                longest = longest.max(rec[1] + rec[2]);
                let points = &index[rec[0] as usize..(rec[0] + rec[1]) as usize];
                let spots = &index[(rec[0] + rec[1]) as usize..(rec[0] + rec[1] + rec[2]) as usize];
                for (list, everywhere, total) in [
                    (points, stats.everywhere[0], np),
                    (spots, stats.everywhere[1], ns),
                ] {
                    assert!(
                        list.windows(2).all(|p| p[0] < p[1]),
                        "cell {id}: {list:?} is not ascending"
                    );
                    assert!(
                        list.iter().all(|&k| k >= everywhere && k < total),
                        "cell {id}: {list:?}"
                    );
                }
            }
            assert_eq!(
                next, stats.entries,
                "the lists' lengths add up to the entries"
            );
            assert_eq!(
                stats.longest_list,
                stats.everywhere[0] + stats.everywhere[1] + longest
            );

            // Records: a permutation, lights with no range first, each part
            // in the frame's order, each record the light's own bits.
            let order = b.point_order();
            let (head, tail) = order.split_at(stats.everywhere[0] as usize);
            assert!(head.windows(2).all(|p| p[0] < p[1]) && tail.windows(2).all(|p| p[0] < p[1]));
            assert!(head.iter().all(|&i| l.points[i as usize][8] <= 0.0));
            assert!(tail.iter().all(|&i| l.points[i as usize][8] > 0.0));
            let mut seen: Vec<u32> = order.to_vec();
            seen.sort_unstable();
            assert_eq!(seen, (0..np).collect::<Vec<_>>());
            for (k, &i) in order.iter().enumerate() {
                let at = cell(w[W_OFFSETS] + 3 * k as u32);
                assert_eq!(&w[at..at + 12], &l.points[i as usize].map(f32::to_bits));
            }
            for (k, &i) in b.spot_order().iter().enumerate() {
                let at = cell(w[W_OFFSETS + 1] + 5 * k as u32);
                assert_eq!(&w[at..at + 20], &l.spots[i as usize].map(f32::to_bits));
            }
        }
    }

    #[test]
    fn a_light_without_a_range_is_in_no_list_and_counted_once() {
        let c = &cameras([0.0; 3])[0];
        let l = Lights {
            points: vec![
                point([1.0, 1.0, 1.0], 3.0),
                point([0.0, 2.0, 0.0], 0.0),
                point([-4.0, 1.0, 2.0], 2.0),
            ],
            spots: vec![spot([0.0, 5.0, 0.0], [0.0, -1.0, 0.0], 0.0, 0.5)],
        };
        let mut b = LightClusterBuilder::new();
        let stats = b.build(&frame(c, &l, [8, 8, 8], 1 << 20));
        assert_eq!(stats.everywhere, [1, 1]);
        assert_eq!(
            b.point_order()[0],
            1,
            "the light with no range is the first record"
        );
        for id in 0..512 {
            let (lp, ls) = lists(&b, id);
            assert!(
                !lp.contains(&1) && ls.is_empty(),
                "cell {id} lists a light that has no range"
            );
        }
        // Far from the other two, and wherever it is asked: once.
        for p in [
            [0.0, 0.0, 0.0],
            [50.0, -3.0, -80.0],
            [1.0, 1.0, 1.5],
            [-300.0, 40.0, -900.0],
        ] {
            let (lp, ls) = b.lights_at(p);
            assert_eq!(
                lp.iter().filter(|&&i| i == 1).count(),
                1,
                "at {p:?}: {lp:?}"
            );
            assert_eq!(ls, [0]);
        }
    }

    /// A budget the lists do not fit: the lights listed for the most cells
    /// are evaluated everywhere instead, and the brute-force check holds as
    /// it did. Down to a budget of nothing, and at one that is not a multiple
    /// of four.
    #[test]
    fn over_budget_lights_are_promoted_not_lost() {
        let mut rng = Rng(99);
        let mut b = LightClusterBuilder::new();
        for (ci, c) in cameras([0.0; 3]).iter().enumerate() {
            let l = lights(&mut rng, [0.0; 3]);
            let points = samples(&mut rng, &l, [0.0; 3], 300);
            let free = b.build(&frame(c, &l, [16, 9, 24], 1 << 20));
            let mut last = free.entries;
            for budget in [free.entries / 2, 61, 0] {
                let stats = b.build(&frame(c, &l, [16, 9, 24], budget));
                assert!(
                    stats.entries <= budget,
                    "{} entries in a budget of {budget}",
                    stats.entries
                );
                assert!(stats.entries <= last);
                last = stats.entries;
                let promoted = stats.promoted[0] + stats.promoted[1];
                assert!(
                    promoted > 0,
                    "camera {ci}: nothing promoted at a budget of {budget}"
                );
                assert_eq!(
                    stats.everywhere[0] + stats.everywhere[1],
                    free.everywhere[0] + free.everywhere[1] + promoted
                );
                assert_eq!(b.words().len() % 4, 0);
                assert_no_light_is_missing(
                    &b,
                    c,
                    &l,
                    &points,
                    &format!("camera {ci}, budget {budget}"),
                );
            }
            assert_eq!(last, 0);
        }
    }

    /// Why a grid is rebuilt for every camera that draws: it says nothing
    /// true about points behind the eye plane of the camera it was built
    /// for. A light behind camera A is in none of A's lists, so a camera
    /// looking the other way through A's grid would not see it.
    #[test]
    fn a_grid_does_not_serve_points_behind_its_camera() {
        let ahead = Camera {
            view: look_at([0.0; 3], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
            projection: perspective(60.0, 1.5, 0.1, 100.0),
            near: 0.1,
            far: 100.0,
        };
        let back = Camera {
            view: look_at([0.0; 3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            ..ahead.clone()
        };
        let l = Lights {
            points: vec![point([0.0, 0.0, 10.0], 3.0), point([0.0, 0.0, -10.0], 3.0)],
            spots: Vec::new(),
        };
        let lit = [0.5f32, 0.2, 10.5];
        assert!(
            point_reaches(&l.points[0], lit)
                && clip_w(&ahead, lit) < 0.0
                && clip_w(&back, lit) > 0.0
        );
        let mut b = LightClusterBuilder::new();
        b.build(&frame(&ahead, &l, [8, 8, 8], 1 << 20));
        assert!(
            !b.lights_at(lit).0.contains(&0),
            "camera A's grid lists a light behind A"
        );
        b.build(&frame(&back, &l, [8, 8, 8], 1 << 20));
        assert!(
            b.lights_at(lit).0.contains(&0),
            "camera B's own grid has it"
        );
    }

    /// Slices that would have no depth: an orthographic camera whose near
    /// plane is 100 units behind it, with every light ending just short of
    /// that plane, or exactly on it, or all at one depth. The slices keep a
    /// positive, finite scale and nothing is lost.
    #[test]
    fn lights_at_or_behind_a_negative_near_plane_keep_finite_slices() {
        let c = Camera {
            view: look_at([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
            projection: orthographic(-10.0, 10.0, -10.0, 10.0, -100.0, 100.0),
            near: -100.0,
            far: 100.0,
        };
        // View depth d is world z = -d here.
        for (name, far_edge) in [
            ("ending behind the near plane", -100.00005),
            ("ending on it", -100.0),
            ("well behind it", -140.0),
        ] {
            let mut rng = Rng(5);
            let l = Lights {
                points: (0..12)
                    .map(|_| {
                        let r = rng.range(0.5, 4.0);
                        point(
                            [rng.range(-8.0, 8.0), rng.range(-8.0, 8.0), -(far_edge - r)],
                            r,
                        )
                    })
                    .collect(),
                spots: Vec::new(),
            };
            let mut b = LightClusterBuilder::new();
            b.build(&frame(&c, &l, [8, 8, 8], 1 << 20));
            assert!(
                b.zparams[0].is_finite() && b.zparams[0] > 0.0 && b.zparams[1].is_finite(),
                "{name}: {:?}",
                b.zparams
            );
            let points = samples(&mut rng, &l, [0.0, 0.0, 100.0], 200);
            let (pairs, _) = assert_no_light_is_missing(&b, &c, &l, &points, name);
            assert!(pairs > 20, "{name}: {pairs} pairs");
        }
    }

    /// Whatever a scene hands over — positions and ranges that are not
    /// numbers, a camera matrix of them, a grid of nothing — a build returns,
    /// and the lights it can place are still where the check wants them.
    #[test]
    fn data_that_is_not_finite_does_not_panic() {
        let mut rng = Rng(3);
        let c = &cameras([0.0; 3])[0];
        let mut l = lights(&mut rng, [0.0; 3]);
        let bad = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            -f32::MAX,
            0.0,
        ];
        let (np, ns) = (l.points.len(), l.spots.len());
        for (n, &v) in bad.iter().enumerate() {
            for field in [0, 8] {
                let mut p = l.points[n];
                p[field] = v;
                l.points.push(p);
            }
            for field in [1, 4, 5, 12, 14] {
                let mut s = l.spots[n];
                s[field] = v;
                l.spots.push(s);
            }
        }
        let mut zero_axis = l.spots[0];
        zero_axis[4..7].copy_from_slice(&[0.0; 3]);
        l.spots.push(zero_axis);
        let mut b = LightClusterBuilder::new();
        let stats = b.build(&frame(c, &l, [16, 9, 24], 1 << 20));
        assert_eq!(b.point_order().len(), l.points.len());
        assert!(stats.everywhere[0] as usize <= l.points.len());
        // The lights that were sound are found as before.
        let sound = Lights {
            points: l.points[..np].to_vec(),
            spots: l.spots[..ns].to_vec(),
        };
        let points = samples(&mut rng, &sound, [0.0; 3], 300);
        let (pairs, _) =
            assert_no_light_is_missing(&b, c, &sound, &points, "among lights that are not finite");
        assert!(pairs > 500);

        for grid in [[0, 0, 0], [1000, 1000, 1000], [64, 64, 64]] {
            b.build(&frame(c, &l, grid, 0));
        }
        for v in bad {
            let mut odd = c.clone();
            odd.view[13] = v;
            odd.projection[0] = v;
            odd.near = v;
            odd.far = v;
            b.build(&frame(&odd, &l, [16, 9, 24], 100));
            let _ = b.lights_at([v, 1.0, 2.0]);
        }
        // A view matrix with a scale in it: a range is no longer a sphere of
        // its radius in view space, so every light is evaluated everywhere.
        let mut scaled = c.clone();
        for e in scaled.view.iter_mut().take(12) {
            *e *= 2.0;
        }
        let stats = b.build(&frame(&scaled, &sound, [16, 9, 24], 1 << 20));
        assert_eq!(stats.everywhere, [np as u32, ns as u32]);
        assert_eq!(stats.grid, [1, 1, 1]);
    }

    #[test]
    fn the_limits_are_checked_and_the_buffer_sized_in_whole_cells() {
        let d = LightClusterConfig::default();
        assert_eq!(d.validate(), Ok(()));
        // 144 + 16 · (256·3 + 256·5 + 16·9·24 + 65,536 / 4)
        assert_eq!(d.buffer_bytes(), 144 + 16 * (768 + 1280 + 3456 + 16_384));
        // 61 indices are 16 cells, not 15 and a part.
        let odd = LightClusterConfig {
            max_cluster_entries: 61,
            ..d
        };
        assert_eq!(odd.buffer_bytes(), 144 + 16 * (768 + 1280 + 3456 + 16));
        assert_eq!(MIN_BINDING_BYTES, 160);

        for (c, want) in [
            (
                LightClusterConfig {
                    max_point_lights: 7,
                    ..d
                },
                LightClusterError::LimitOutOfRange {
                    asked: 7,
                    min: 8,
                    max: 16_384,
                },
            ),
            (
                LightClusterConfig {
                    max_spot_lights: 16_385,
                    ..d
                },
                LightClusterError::LimitOutOfRange {
                    asked: 16_385,
                    min: 8,
                    max: 16_384,
                },
            ),
            (
                LightClusterConfig {
                    max_unbounded_lights: 0,
                    ..d
                },
                LightClusterError::LimitOutOfRange {
                    asked: 0,
                    min: 8,
                    max: 16_384,
                },
            ),
            (
                LightClusterConfig {
                    grid: [0, 9, 24],
                    ..d
                },
                LightClusterError::GridOutOfRange { grid: [0, 9, 24] },
            ),
            (
                LightClusterConfig {
                    grid: [65, 1, 1],
                    ..d
                },
                LightClusterError::GridOutOfRange { grid: [65, 1, 1] },
            ),
            (
                LightClusterConfig {
                    grid: [64, 64, 17],
                    ..d
                },
                LightClusterError::GridOutOfRange { grid: [64, 64, 17] },
            ),
        ] {
            assert_eq!(c.validate(), Err(want));
            assert!(!want.to_string().is_empty());
        }
        assert_eq!(
            LightClusterConfig {
                grid: [64, 64, 16],
                ..d
            }
            .validate(),
            Ok(())
        );
    }
}
