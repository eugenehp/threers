//! Alembic (`.abc`) — baked geometry caches, as VFX pipelines write them.
//!
//! The natural neighbour to the USD work: same audience, same kind of file, and
//! the same sampling model — an Alembic property holds a *sequence* of samples
//! against a time sampling, which is USD's `timeSamples` by another name.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use threers::loaders::alembic::{Archive, Shape};
//! let bytes = std::fs::read("cache.abc")?;
//! let archive = Archive::open(&bytes)?;
//! // Everything in it half a second in, each with where it is in the world.
//! for node in archive.nodes(0.5) {
//!     if let Shape::Mesh(mesh) = &node.shape {
//!         let _geometry = mesh.surface();
//!         let _placed = node.world;
//!     }
//! }
//! # Ok(()) }
//! ```
//!
//! # How a file is laid out
//!
//! [`ogawa`] is the container: groups of 64-bit references, and data blocks.
//! Everything above it is convention about which child means what:
//!
//! | group | children |
//! |---|---|
//! | archive root | version, file version, the top object, metadata, time samplings, indexed metadata |
//! | object | its properties group, then child objects, then a data block naming them |
//! | property | its samples or sub-properties, then a data block describing them |
//!
//! Two details are easy to miss and wreck everything after them: an object
//! header block ends with **32 bytes of hashes** that are not part of the
//! headers, and every sample begins with a **16-byte key** that is not
//! part of the data.
//!
//! A property keeps only the samples that differ from the one before, with
//! the first and last index that changed in its header, so a sample index is
//! not a child index: see `stored_index`.
//!
//! # What is read
//!
//! The object hierarchy; `Xform` transforms, whatever operations they are
//! made of; `PolyMesh` and `SubD` meshes with their UVs, normals and
//! velocities; `Curves`; and `Points` — each at any time, by the time
//! sampling of each property ([`Archive::nodes`]). Cameras, lights, face
//! sets, NURBS patches and arbitrary geometry parameters are named in the
//! property tree and not turned into anything. The HDF5 backing, which
//! predates Ogawa, is a different container and is not read at all.
//!
//! # What is written
//!
//! [`ArchiveWriter`] writes the same things: a hierarchy of transforms, and
//! under them meshes, curves and points, a sample a frame. Blender reads
//! back what it writes (`tests/alembic.rs`), and this reader reads what
//! Blender writes.
//!
//! Alembic is Y-up and winds faces clockwise seen from outside; threers is
//! Y-up and winds them the other way, so [`PolyMesh::geometry`] turns each
//! face round.

pub mod ogawa;
mod write;

pub use write::{ArchiveWriter, OutObject, OutShape};

use crate::math::Matrix4;
use ogawa::{Child, Ogawa};

#[derive(Debug, PartialEq)]
pub enum AlembicError {
    /// Not an Ogawa-backed Alembic file. The older HDF5 backing is a different
    /// container entirely and is not read here.
    NotAlembic,
    /// The writer did not finish: the completion byte is clear, so the offsets
    /// in the file cannot be trusted.
    Incomplete,
    Truncated,
    Corrupt,
}

impl std::fmt::Display for AlembicError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AlembicError::NotAlembic => write!(f, "not an Ogawa Alembic file"),
            AlembicError::Incomplete => write!(f, "Alembic file was not finished being written"),
            AlembicError::Truncated => write!(f, "truncated Alembic file"),
            AlembicError::Corrupt => write!(f, "corrupt Alembic file"),
        }
    }
}

impl std::error::Error for AlembicError {}

/// What kind of thing a property holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PropertyKind {
    Compound,
    Scalar,
    Array,
}

/// The numeric type of a property's values, in Alembic's numbering.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pod {
    Bool,
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    U64,
    I64,
    F16,
    F32,
    F64,
    String,
    WString,
}

impl Pod {
    fn from_code(code: u8) -> Option<Pod> {
        Some(match code {
            0 => Pod::Bool,
            1 => Pod::U8,
            2 => Pod::I8,
            3 => Pod::U16,
            4 => Pod::I16,
            5 => Pod::U32,
            6 => Pod::I32,
            7 => Pod::U64,
            8 => Pod::I64,
            9 => Pod::F16,
            10 => Pod::F32,
            11 => Pod::F64,
            12 => Pod::String,
            13 => Pod::WString,
            _ => return None,
        })
    }

    pub(crate) fn code(self) -> u32 {
        match self {
            Pod::Bool => 0,
            Pod::U8 => 1,
            Pod::I8 => 2,
            Pod::U16 => 3,
            Pod::I16 => 4,
            Pod::U32 => 5,
            Pod::I32 => 6,
            Pod::U64 => 7,
            Pod::I64 => 8,
            Pod::F16 => 9,
            Pod::F32 => 10,
            Pod::F64 => 11,
            Pod::String => 12,
            Pod::WString => 13,
        }
    }

    pub fn width(self) -> usize {
        match self {
            Pod::Bool | Pod::U8 | Pod::I8 => 1,
            Pod::U16 | Pod::I16 | Pod::F16 => 2,
            Pod::U32 | Pod::I32 | Pod::F32 => 4,
            Pod::U64 | Pod::I64 | Pod::F64 => 8,
            Pod::String | Pod::WString => 0,
        }
    }

    /// One number of this type from the start of `b`, as a double; `None`
    /// for text or too few bytes.
    fn number(self, b: &[u8]) -> Option<f64> {
        let b = b.get(..self.width())?;
        Some(match self {
            Pod::Bool | Pod::U8 => b[0] as f64,
            Pod::I8 => b[0] as i8 as f64,
            Pod::U16 => u16::from_le_bytes(b.try_into().ok()?) as f64,
            Pod::I16 => i16::from_le_bytes(b.try_into().ok()?) as f64,
            Pod::F16 => {
                crate::math::float::f16_to_f32(u16::from_le_bytes(b.try_into().ok()?)) as f64
            }
            Pod::U32 => u32::from_le_bytes(b.try_into().ok()?) as f64,
            Pod::I32 => i32::from_le_bytes(b.try_into().ok()?) as f64,
            Pod::F32 => f32::from_le_bytes(b.try_into().ok()?) as f64,
            Pod::U64 => u64::from_le_bytes(b.try_into().ok()?) as f64,
            Pod::I64 => i64::from_le_bytes(b.try_into().ok()?) as f64,
            Pod::F64 => f64::from_le_bytes(b.try_into().ok()?),
            Pod::String | Pod::WString => return None,
        })
    }
}

/// When a property's samples are: sample `i` is at `times[i % n]` plus
/// `i / n` cycles, `n` being how many times a cycle has.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeSampling {
    /// Seconds a cycle. One time a cycle is a steady rate — a frame each
    /// `time_per_cycle`; [`TimeSampling::ACYCLIC`] means `times` lists
    /// every sample.
    pub time_per_cycle: f64,
    pub times: Vec<f64>,
}

impl TimeSampling {
    /// The `time_per_cycle` of a sampling that never repeats.
    pub const ACYCLIC: f64 = f64::MAX / 32.0;

    /// A sample a frame at `frames_per_second`, the first at `start`.
    pub fn uniform(frames_per_second: f64, start: f64) -> Self {
        Self {
            time_per_cycle: 1.0 / frames_per_second,
            times: vec![start],
        }
    }

    fn acyclic(&self) -> bool {
        self.time_per_cycle >= Self::ACYCLIC
    }

    /// When sample `index` is, in seconds.
    pub fn time(&self, index: usize) -> f64 {
        let n = self.times.len();
        if n == 0 {
            return 0.0;
        }
        if self.acyclic() {
            return self.times[index.min(n - 1)];
        }
        self.times[index % n] + (index / n) as f64 * self.time_per_cycle
    }

    /// The last of `count` samples at or before `time`; the first, before
    /// them all.
    pub fn index_at(&self, time: f64, count: usize) -> usize {
        if count < 2 {
            return 0;
        }
        // Times rise with the index, so halve the range.
        let eps = 1e-9 * (1.0 + time.abs());
        let (mut lo, mut hi) = (0usize, count - 1);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if self.time(mid) <= time + eps {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        lo
    }
}

/// One property, as its header describes it.
#[derive(Debug, Clone)]
pub struct PropertyHeader {
    pub name: String,
    pub kind: PropertyKind,
    pub pod: Option<Pod>,
    /// How many numbers make one value — 3 for a point, 1 for an index.
    pub extent: u8,
    /// How many samples the property has.
    pub sample_count: u32,
    /// The first sample that differs from sample zero, and the last that
    /// differs from the one before it: only sample zero and those between
    /// are stored.
    pub first_changed: u32,
    pub last_changed: u32,
    /// Which of the archive's [`TimeSampling`]s its samples follow.
    pub time_sampling: u32,
    /// `key=value;key=value`, as Alembic keeps what a property means.
    pub metadata: String,
}

/// What an object is, by the schema its metadata names.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Schema {
    Xform,
    PolyMesh,
    SubD,
    Curves,
    Points,
    Camera,
    Other,
}

/// An object in the hierarchy.
#[derive(Debug, Clone)]
pub struct Object {
    pub name: String,
    pub full_name: String,
    /// `key=value;key=value`: the schema, above all.
    pub metadata: String,
    pub children: Vec<Object>,
    pub properties: Vec<PropertyHeader>,
    /// Where the object's property group is, for reading samples later.
    property_group: Option<usize>,
}

/// The value of `key` in a `key=value;key=value` string.
pub fn metadata_value<'m>(metadata: &'m str, key: &str) -> Option<&'m str> {
    metadata
        .split(';')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v)
}

impl Object {
    pub fn schema(&self) -> Schema {
        match metadata_value(&self.metadata, "schema") {
            Some("AbcGeom_Xform_v3") => Schema::Xform,
            Some("AbcGeom_PolyMesh_v1") => Schema::PolyMesh,
            Some("AbcGeom_SubD_v1") => Schema::SubD,
            Some("AbcGeom_Curve_v2") => Schema::Curves,
            Some("AbcGeom_Points_v1") => Schema::Points,
            Some("AbcGeom_Camera_v1") => Schema::Camera,
            _ => Schema::Other,
        }
    }

    /// The object at `path` under this one: `/Cube/Ball/Sphere`.
    pub fn find(&self, path: &str) -> Option<&Object> {
        let mut at = self;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            at = at.children.iter().find(|c| c.name == part)?;
        }
        Some(at)
    }
}

/// A polygon mesh sample, which is what a baked cache holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PolyMesh {
    pub name: String,
    /// `P` — three floats a point.
    pub points: Vec<f32>,
    /// `.faceCounts` — how many corners each face has.
    pub face_counts: Vec<i32>,
    /// `.faceIndices` — the corners, face after face, clockwise seen from
    /// outside.
    pub face_indices: Vec<i32>,
    /// `uv` — two floats a face corner, in the order of `face_indices`;
    /// empty without any.
    pub uvs: Vec<f32>,
    /// `N` — three floats a face corner; empty without any.
    pub normals: Vec<f32>,
    /// `.velocities` — three floats a point, in units a second; empty
    /// without any.
    pub velocities: Vec<f32>,
    /// Whether it is a subdivision surface's cage (`SubD`) rather than the
    /// surface itself.
    pub subdivision: bool,
}

impl PolyMesh {
    /// The faces as fanned triangles of corner numbers (places in
    /// `face_indices`), turned counter-clockwise, and how many triangles
    /// each face became.
    fn fans(&self) -> (Vec<usize>, Vec<u32>) {
        let mut corners = Vec::new();
        let mut polygons = Vec::new();
        let mut at = 0usize;
        let points = self.points.len() / 3;
        for &count in &self.face_counts {
            let count = count.max(0) as usize;
            if at + count > self.face_indices.len() {
                break;
            }
            // A face with a corner at no point (a damaged file) is left out.
            let whole = self.face_indices[at..at + count]
                .iter()
                .all(|&i| i >= 0 && (i as usize) < points);
            if count >= 3 && whole {
                polygons.push(count as u32 - 2);
                // The face's corners the other way round, from the same
                // first.
                let corner = |i: usize| at + (count - i) % count;
                for i in 1..count - 1 {
                    corners.extend([corner(0), corner(i), corner(i + 1)]);
                }
            }
            at += count;
        }
        (corners, polygons)
    }

    /// The mesh as a triangulated `BufferGeometry` of its points alone, one
    /// vertex a point, with normals worked out from the faces.
    ///
    /// Alembic keeps polygons, so faces are fanned from their first corner —
    /// the same choice the FBX loader makes — and which triangles were one
    /// face is kept in [`polygons`](crate::core::BufferGeometry::polygons).
    /// Alembic winds faces clockwise, so each is turned round.
    pub fn geometry(&self) -> crate::core::BufferGeometry {
        use crate::core::{BufferAttribute, BufferGeometry};
        let (corners, polygons) = self.fans();
        let indices: Vec<u32> = corners
            .iter()
            .map(|&c| self.face_indices[c].max(0) as u32)
            .collect();
        let mut geometry = BufferGeometry::new();
        geometry.set_attribute("position", BufferAttribute::new(self.points.clone(), 3));
        if !indices.is_empty() {
            geometry.set_index(indices);
            geometry.set_polygons(polygons);
        }
        crate::compute_vertex_normals(&mut geometry);
        geometry
    }

    /// The mesh with its UVs and normals, which belong to face corners: a
    /// point is one vertex where its corners agree and several where they
    /// do not (a UV seam, a hard edge). Without normals in the file they
    /// are worked out from the faces; without UVs or normals this is
    /// [`PolyMesh::geometry`].
    pub fn surface(&self) -> crate::core::BufferGeometry {
        use crate::core::{BufferAttribute, BufferGeometry};
        let corner_count = self.face_indices.len();
        let uvs = (self.uvs.len() == corner_count * 2).then_some(&self.uvs);
        let normals = (self.normals.len() == corner_count * 3).then_some(&self.normals);
        if uvs.is_none() && normals.is_none() {
            return self.geometry();
        }
        let (corners, polygons) = self.fans();
        let mut seen: std::collections::HashMap<(i32, [u32; 5]), u32> = Default::default();
        let (mut position, mut uv, mut normal) = (Vec::new(), Vec::new(), Vec::new());
        let mut indices = Vec::with_capacity(corners.len());
        for &c in &corners {
            let point = self.face_indices[c];
            let p = point.max(0) as usize * 3;
            let mut key = [0u32; 5];
            if let Some(u) = uvs {
                key[0] = u[c * 2].to_bits();
                key[1] = u[c * 2 + 1].to_bits();
            }
            if let Some(n) = normals {
                for k in 0..3 {
                    key[2 + k] = n[c * 3 + k].to_bits();
                }
            }
            let next = (position.len() / 3) as u32;
            let index = *seen.entry((point, key)).or_insert_with(|| {
                position.extend((0..3).map(|k| self.points.get(p + k).copied().unwrap_or(0.0)));
                if let Some(u) = uvs {
                    uv.extend_from_slice(&u[c * 2..c * 2 + 2]);
                }
                if let Some(n) = normals {
                    normal.extend_from_slice(&n[c * 3..c * 3 + 3]);
                }
                next
            });
            indices.push(index);
        }
        let mut geometry = BufferGeometry::new();
        geometry.set_attribute("position", BufferAttribute::new(position, 3));
        if uvs.is_some() {
            geometry.set_attribute("uv", BufferAttribute::new(uv, 2));
        }
        if !indices.is_empty() {
            geometry.set_index(indices);
            geometry.set_polygons(polygons);
        }
        if normals.is_some() {
            geometry.set_attribute("normal", BufferAttribute::new(normal, 3));
        } else {
            crate::compute_vertex_normals(&mut geometry);
        }
        geometry
    }
}

/// How a curve runs between its points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum CurveType {
    Cubic,
    #[default]
    Linear,
    /// Each curve of its own order: see [`Curves::orders`].
    VariableOrder,
}

/// The basis of a cubic curve.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum CurveBasis {
    #[default]
    None,
    Bezier,
    BSpline,
    CatmullRom,
    Hermite,
    Power,
}

/// A set of curves: hair, a path, a wire.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Curves {
    pub name: String,
    /// `P` — three floats a point, curve after curve.
    pub points: Vec<f32>,
    /// `nVertices` — how many points each curve has.
    pub counts: Vec<i32>,
    pub kind: CurveType,
    /// Whether each curve closes on itself.
    pub periodic: bool,
    pub basis: CurveBasis,
    /// `width` — one a point; empty without any.
    pub widths: Vec<f32>,
    /// `.orders` — each curve's order, where they are given.
    pub orders: Vec<u8>,
    /// `.knots` — the curves' knots, one curve's after another's.
    pub knots: Vec<f32>,
    /// `.velocities` — three floats a point; empty without any.
    pub velocities: Vec<f32>,
}

impl Curves {
    /// The curves as straight lines through their points — a segment
    /// between each two, and one back to the first where they close: what a
    /// [`LineSegments`](crate::core::LineSegments) draws. For a cubic this
    /// is the control polygon, not the curve.
    pub fn line_segments(&self) -> crate::core::BufferGeometry {
        use crate::core::{BufferAttribute, BufferGeometry};
        let mut position = Vec::new();
        let mut at = 0usize;
        let point = |i: usize| self.points.get(i * 3..i * 3 + 3);
        for &count in &self.counts {
            let count = count.max(0) as usize;
            let segments = if self.periodic && count > 2 {
                count
            } else {
                count.saturating_sub(1)
            };
            for i in 0..segments {
                if let (Some(a), Some(b)) = (point(at + i), point(at + (i + 1) % count)) {
                    position.extend_from_slice(a);
                    position.extend_from_slice(b);
                }
            }
            at += count;
        }
        let mut geometry = BufferGeometry::new();
        geometry.set_attribute("position", BufferAttribute::new(position, 3));
        geometry
    }
}

/// A cloud of points: particles.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Points {
    pub name: String,
    /// `P` — three floats a point.
    pub points: Vec<f32>,
    /// `.pointIds` — what tells a particle from the others from one sample
    /// to the next, as they are born and die.
    pub ids: Vec<u64>,
    /// `.velocities` — three floats a point; empty without any.
    pub velocities: Vec<f32>,
    /// `.widths` — one a point; empty without any.
    pub widths: Vec<f32>,
}

impl Points {
    /// The points as a geometry, for a [`Points`](crate::core::Points)
    /// object to draw.
    pub fn geometry(&self) -> crate::core::BufferGeometry {
        use crate::core::{BufferAttribute, BufferGeometry};
        let mut geometry = BufferGeometry::new();
        geometry.set_attribute("position", BufferAttribute::new(self.points.clone(), 3));
        geometry
    }
}

/// One of the operations an `Xform` is made of. A point goes through the
/// last first: operations `[translate, rotate, scale]` scale it, turn it,
/// then move it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum XformOp {
    Scale([f64; 3]),
    Translate([f64; 3]),
    /// About an axis, in degrees.
    Rotate {
        axis: [f64; 3],
        degrees: f64,
    },
    RotateX(f64),
    RotateY(f64),
    RotateZ(f64),
    /// Column-major, as [`Matrix4::elements`].
    Matrix([f64; 16]),
}

impl XformOp {
    /// The operation's code in a file, and how many numbers it takes.
    pub(crate) fn code(&self) -> (u8, usize) {
        match self {
            XformOp::Scale(_) => (0, 3),
            XformOp::Translate(_) => (1, 3),
            XformOp::Rotate { .. } => (2, 4),
            XformOp::Matrix(_) => (3, 16),
            XformOp::RotateX(_) => (4, 1),
            XformOp::RotateY(_) => (5, 1),
            XformOp::RotateZ(_) => (6, 1),
        }
    }

    pub(crate) fn values(&self) -> Vec<f64> {
        match *self {
            XformOp::Scale(v) | XformOp::Translate(v) => v.to_vec(),
            XformOp::Rotate { axis, degrees } => vec![axis[0], axis[1], axis[2], degrees],
            XformOp::RotateX(d) | XformOp::RotateY(d) | XformOp::RotateZ(d) => vec![d],
            XformOp::Matrix(m) => m.to_vec(),
        }
    }

    fn from_values(kind: u8, v: &[f64]) -> Option<XformOp> {
        Some(match kind {
            0 => XformOp::Scale([*v.first()?, *v.get(1)?, *v.get(2)?]),
            1 => XformOp::Translate([*v.first()?, *v.get(1)?, *v.get(2)?]),
            2 => XformOp::Rotate {
                axis: [*v.first()?, *v.get(1)?, *v.get(2)?],
                degrees: *v.get(3)?,
            },
            3 => XformOp::Matrix(v.get(..16)?.try_into().ok()?),
            4 => XformOp::RotateX(*v.first()?),
            5 => XformOp::RotateY(*v.first()?),
            6 => XformOp::RotateZ(*v.first()?),
            _ => return None,
        })
    }

    /// The operation as a column-major matrix.
    pub fn matrix(&self) -> [f64; 16] {
        let mut m = IDENTITY;
        let turn = |axis: [f64; 3], degrees: f64| {
            let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
            if len == 0.0 {
                return IDENTITY;
            }
            let [x, y, z] = axis.map(|c| c / len);
            let (s, c) = degrees.to_radians().sin_cos();
            let t = 1.0 - c;
            [
                t * x * x + c,
                t * x * y + s * z,
                t * x * z - s * y,
                0.0,
                t * x * y - s * z,
                t * y * y + c,
                t * y * z + s * x,
                0.0,
                t * x * z + s * y,
                t * y * z - s * x,
                t * z * z + c,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
            ]
        };
        match *self {
            XformOp::Scale(s) => {
                m[0] = s[0];
                m[5] = s[1];
                m[10] = s[2];
            }
            XformOp::Translate(t) => {
                m[12] = t[0];
                m[13] = t[1];
                m[14] = t[2];
            }
            XformOp::Rotate { axis, degrees } => m = turn(axis, degrees),
            XformOp::RotateX(d) => m = turn([1.0, 0.0, 0.0], d),
            XformOp::RotateY(d) => m = turn([0.0, 1.0, 0.0], d),
            XformOp::RotateZ(d) => m = turn([0.0, 0.0, 1.0], d),
            XformOp::Matrix(v) => m = v,
        }
        m
    }
}

impl From<Matrix4> for XformOp {
    fn from(m: Matrix4) -> Self {
        XformOp::Matrix(m.elements.map(f64::from))
    }
}

const IDENTITY: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// `a · b`, column-major.
fn multiply(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut out = [0.0; 16];
    for col in 0..4 {
        for row in 0..4 {
            out[col * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum();
        }
    }
    out
}

/// The matrix of a list of operations: the first outermost.
pub fn ops_matrix(ops: &[XformOp]) -> Matrix4 {
    let m = ops
        .iter()
        .fold(IDENTITY, |m, op| multiply(&m, &op.matrix()));
    let mut out = Matrix4::identity();
    out.elements = m.map(|v| v as f32);
    out
}

/// An `Xform` at one time.
#[derive(Debug, Clone, PartialEq)]
pub struct Xform {
    /// The operations as the file has them.
    pub ops: Vec<XformOp>,
    /// What they come to.
    pub matrix: Matrix4,
    /// Whether its parent's transform applies above it; not, and `matrix`
    /// is where it is in the world.
    pub inherits: bool,
}

/// What a [`Node`] holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Mesh(PolyMesh),
    Curves(Curves),
    Points(Points),
}

/// Something in an archive at one time, with where it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// The object's path: `/Cube/Ball/Sphere`.
    pub path: String,
    /// Object space to world space: every `Xform` above it.
    pub world: Matrix4,
    pub shape: Shape,
}

/// An opened archive.
pub struct Archive<'a> {
    file: Ogawa<'a>,
    pub root: Object,
    /// The archive-level metadata string, which carries the frame rate and the
    /// writing application.
    pub metadata: String,
    /// When samples are; a property says which of these it follows. The
    /// first is the one that holds still.
    pub time_samplings: Vec<TimeSampling>,
    /// The table of metadata strings headers point into.
    indexed: Vec<String>,
}

/// Read an integer of 1, 2 or 4 bytes, as the header's size hint says.
///
/// Alembic packs these to the smallest width a file needs, and the width is
/// declared once per property rather than per field — so a reader that assumes
/// four bytes walks off into the name.
fn hinted(buf: &[u8], hint: u32, at: &mut usize) -> Option<u32> {
    let value = match hint {
        0 => *buf.get(*at)? as u32,
        1 => u16::from_le_bytes(buf.get(*at..*at + 2)?.try_into().ok()?) as u32,
        2 => u32::from_le_bytes(buf.get(*at..*at + 4)?.try_into().ok()?),
        _ => return None,
    };
    *at += match hint {
        0 => 1,
        1 => 2,
        _ => 4,
    };
    Some(value)
}

/// Parse a property-header block.
///
/// The leading 32-bit word is a bitfield: property kind in bits 0-1, a size hint
/// in 2-3, the POD type in 4-7, flags in 8-11, the extent in 12-19 and a
/// metadata index in 20-27.
fn property_headers(buf: &[u8], indexed: &[String]) -> Vec<PropertyHeader> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 4 <= buf.len() {
        let info = u32::from_le_bytes(buf[at..at + 4].try_into().unwrap());
        at += 4;
        let kind = match info & 3 {
            0 => PropertyKind::Compound,
            1 => PropertyKind::Scalar,
            _ => PropertyKind::Array,
        };
        let hint = (info & 0x0c) >> 2;
        let mut pod = None;
        let mut extent = 0u8;
        let mut sample_count = 0u32;
        let (mut first_changed, mut last_changed, mut time_sampling) = (0u32, 0u32, 0u32);
        if kind != PropertyKind::Compound {
            pod = Pod::from_code(((info & 0xf0) >> 4) as u8);
            extent = ((info & 0xff000) >> 12) as u8;
            let Some(next) = hinted(buf, hint, &mut at) else {
                break;
            };
            sample_count = next;
            // The first/last changed indices are present only when the flag
            // is; without it every sample differs from the one before, or
            // (another flag) none does.
            if info & 0x200 != 0 {
                let (Some(first), Some(last)) =
                    (hinted(buf, hint, &mut at), hinted(buf, hint, &mut at))
                else {
                    break;
                };
                (first_changed, last_changed) = (first, last);
            } else if info & 0x800 == 0 {
                (first_changed, last_changed) = (1, sample_count.saturating_sub(1));
            }
            if info & 0x100 != 0 {
                let Some(index) = hinted(buf, hint, &mut at) else {
                    break;
                };
                time_sampling = index;
            }
        }
        let Some(name_size) = hinted(buf, hint, &mut at) else {
            break;
        };
        let Some(name) = buf.get(at..at + name_size as usize) else {
            break;
        };
        at += name_size as usize;
        // A metadata index of 0xff means the string follows inline; any
        // other is a place in the archive's table of them.
        let index = ((info & 0xff00000) >> 20) as usize;
        let metadata = if index == 0xff {
            let Some(size) = hinted(buf, hint, &mut at) else {
                break;
            };
            let Some(text) = buf.get(at..at + size as usize) else {
                break;
            };
            at += size as usize;
            String::from_utf8_lossy(text).into_owned()
        } else {
            indexed.get(index).cloned().unwrap_or_default()
        };
        out.push(PropertyHeader {
            name: String::from_utf8_lossy(name).into_owned(),
            kind,
            pod,
            extent,
            sample_count,
            first_changed,
            last_changed,
            time_sampling,
            metadata,
        });
    }
    out
}

/// Parse an object-header block: each child's name and metadata.
///
/// The block ends with 32 bytes of hashes, which are not headers — reading them
/// as one yields a name of several gigabytes.
fn object_headers(buf: &[u8], indexed: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(buf) = buf.len().checked_sub(32).and_then(|n| buf.get(..n)) else {
        return out;
    };
    let mut at = 0usize;
    while at + 4 <= buf.len() {
        let size = u32::from_le_bytes(buf[at..at + 4].try_into().unwrap()) as usize;
        at += 4;
        if size == 0 || at + size + 1 > buf.len() {
            break;
        }
        let name = String::from_utf8_lossy(&buf[at..at + size]).into_owned();
        at += size;
        let metadata_index = buf[at] as usize;
        at += 1;
        let metadata = if metadata_index == 0xff {
            let Some(bytes) = buf.get(at..at + 4) else {
                break;
            };
            let size = u32::from_le_bytes(bytes.try_into().unwrap()) as usize;
            at += 4;
            let Some(text) = buf.get(at..at.saturating_add(size)) else {
                break;
            };
            at += size;
            String::from_utf8_lossy(text).into_owned()
        } else {
            indexed.get(metadata_index).cloned().unwrap_or_default()
        };
        out.push((name, metadata));
    }
    out
}

/// The archive's time samplings: for each, the most samples anything has on
/// it, the seconds a cycle, and a cycle's times.
fn time_samplings(buf: &[u8]) -> Vec<TimeSampling> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(head) = buf.get(at..at + 16) {
        let time_per_cycle = f64::from_le_bytes(head[4..12].try_into().unwrap());
        let count = u32::from_le_bytes(head[12..16].try_into().unwrap()) as usize;
        at += 16;
        let Some(raw) = count.checked_mul(8).and_then(|n| buf.get(at..at + n)) else {
            break;
        };
        at += count * 8;
        out.push(TimeSampling {
            time_per_cycle,
            times: raw
                .as_chunks::<8>()
                .0
                .iter()
                .map(|c| f64::from_le_bytes(*c))
                .collect(),
        });
    }
    out
}

/// The archive's table of metadata strings, each behind its length in a
/// byte. Place 0 is the empty string and is not stored.
fn indexed_metadata(buf: &[u8]) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut at = 0usize;
    while let Some(&size) = buf.get(at) {
        let Some(text) = buf.get(at + 1..at + 1 + size as usize) else {
            break;
        };
        out.push(String::from_utf8_lossy(text).into_owned());
        at += 1 + size as usize;
    }
    out
}

/// A property and where its samples or sub-properties are.
#[derive(Debug, Clone)]
struct Prop {
    header: PropertyHeader,
    child: Child,
}

/// Which stored sample holds sample `index`: zero until the first change,
/// then one each to the last change, which holds from there on. A last
/// change of zero is no change at all.
fn stored_index(h: &PropertyHeader, index: u32) -> usize {
    if index < h.first_changed || h.last_changed == 0 {
        0
    } else if index >= h.last_changed {
        (h.last_changed + 1).saturating_sub(h.first_changed) as usize
    } else {
        (index - h.first_changed + 1) as usize
    }
}

/// A geometry parameter's values spread to one a face corner or one a
/// point, by what its scope says they belong to.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Scope {
    Constant,
    /// One a face, or a curve.
    Uniform,
    /// One a point.
    Vertex,
    /// One a face corner.
    FaceVarying,
}

struct Param {
    values: Vec<f32>,
    extent: usize,
    scope: Scope,
}

impl<'a> Archive<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, AlembicError> {
        let file = Ogawa::open(bytes)?;
        let children = file.group(file.root)?;
        // The archive root: version, file version, the top object, metadata,
        // time samplings, indexed metadata.
        let metadata = file
            .child_data(&children, 3)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        let time_samplings = file
            .child_data(&children, 4)
            .map(time_samplings)
            .unwrap_or_default();
        let indexed = file
            .child_data(&children, 5)
            .map(indexed_metadata)
            .unwrap_or_else(|| vec![String::new()]);
        let top = match children.get(2) {
            Some(Child::Group(at)) => *at,
            _ => return Err(AlembicError::Corrupt),
        };
        let root = read_object(&file, &indexed, top, "", "", "", 0)?;
        Ok(Archive {
            file,
            root,
            metadata,
            time_samplings,
            indexed,
        })
    }

    /// Frames a second, as the writing application said: the archive's
    /// `FramesPerTimeUnit`.
    pub fn frames_per_second(&self) -> Option<f64> {
        metadata_value(&self.metadata, "FramesPerTimeUnit")?
            .parse()
            .ok()
    }

    /// The first and last time anything in the archive has a sample at,
    /// in seconds; `None` where nothing moves.
    pub fn time_range(&self) -> Option<(f64, f64)> {
        fn walk(a: &Archive<'_>, group: usize, depth: usize, range: &mut Option<(f64, f64)>) {
            if depth > MAX_DEPTH {
                return;
            }
            for p in a.props(group) {
                match (p.header.kind, p.child) {
                    (PropertyKind::Compound, Child::Group(g)) => walk(a, g, depth + 1, range),
                    (PropertyKind::Compound, _) => {}
                    // What never changes has no times worth the name.
                    _ if p.header.sample_count > 1 && p.header.last_changed > 0 => {
                        let Some(ts) = a.time_samplings.get(p.header.time_sampling as usize) else {
                            continue;
                        };
                        let (lo, hi) = (ts.time(0), ts.time(p.header.sample_count as usize - 1));
                        *range = Some(match *range {
                            Some((a, b)) => (a.min(lo), b.max(hi)),
                            None => (lo, hi),
                        });
                    }
                    _ => {}
                }
            }
        }
        fn objects(a: &Archive<'_>, o: &Object, range: &mut Option<(f64, f64)>) {
            if let Some(g) = o.property_group {
                walk(a, g, 0, range);
            }
            o.children.iter().for_each(|c| objects(a, c, range));
        }
        let mut range = None;
        objects(self, &self.root, &mut range);
        range
    }

    /// The headers of the properties of one of an object's compounds:
    /// `.geom`, `.xform`, or deeper, as `.geom/uv`. Empty for a path that
    /// is not a compound.
    pub fn property_headers(&self, object: &Object, path: &str) -> Vec<PropertyHeader> {
        let mut group = object.property_group;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            group = group.and_then(|g| self.compound(g, part));
        }
        group
            .map(|g| self.props(g).into_iter().map(|p| p.header).collect())
            .unwrap_or_default()
    }

    /// Every `PolyMesh` in the archive, at sample zero.
    pub fn poly_meshes(&self) -> Vec<PolyMesh> {
        fn collect(a: &Archive<'_>, o: &Object, out: &mut Vec<PolyMesh>) {
            if o.schema() == Schema::PolyMesh
                && let Some(mesh) = a.poly_mesh(o, f64::NEG_INFINITY)
            {
                out.push(mesh);
            }
            o.children.iter().for_each(|c| collect(a, c, out));
        }
        let mut out = Vec::new();
        collect(self, &self.root, &mut out);
        out
    }

    /// Every mesh, set of curves and cloud of points at `time` (seconds),
    /// each with where the transforms above it put it.
    pub fn nodes(&self, time: f64) -> Vec<Node> {
        fn walk(a: &Archive<'_>, o: &Object, time: f64, above: Matrix4, out: &mut Vec<Node>) {
            let mut world = above;
            let shape = match o.schema() {
                Schema::Xform => {
                    if let Some(x) = a.xform(o, time) {
                        world = if x.inherits {
                            above.multiply(&x.matrix)
                        } else {
                            x.matrix
                        };
                    }
                    None
                }
                Schema::PolyMesh | Schema::SubD => a.poly_mesh(o, time).map(Shape::Mesh),
                Schema::Curves => a.curves(o, time).map(Shape::Curves),
                Schema::Points => a.points(o, time).map(Shape::Points),
                Schema::Camera | Schema::Other => None,
            };
            if let Some(shape) = shape {
                out.push(Node {
                    path: o.full_name.clone(),
                    world,
                    shape,
                });
            }
            for c in &o.children {
                walk(a, c, time, world, out);
            }
        }
        let mut out = Vec::new();
        walk(self, &self.root, time, Matrix4::identity(), &mut out);
        out
    }

    /// The properties of a compound, each with its child of the group.
    fn props(&self, group: usize) -> Vec<Prop> {
        let Ok(children) = self.file.group(group) else {
            return Vec::new();
        };
        let headers = children
            .last()
            .and_then(|c| match c {
                Child::Data(at) => self.file.data_at(*at).ok(),
                _ => None,
            })
            .map(|b| property_headers(b, &self.indexed))
            .unwrap_or_default();
        headers
            .into_iter()
            .zip(children)
            .map(|(header, child)| Prop { header, child })
            .collect()
    }

    fn prop(&self, group: usize, name: &str) -> Option<Prop> {
        self.props(group)
            .into_iter()
            .find(|p| p.header.name == name)
    }

    /// The group of a compound property of `group`.
    fn compound(&self, group: usize, name: &str) -> Option<usize> {
        match self.prop(group, name)? {
            Prop {
                header,
                child: Child::Group(g),
            } if header.kind == PropertyKind::Compound => Some(g),
            _ => None,
        }
    }

    /// Which of a property's samples is the one at `time`.
    fn index_at(&self, h: &PropertyHeader, time: f64) -> u32 {
        self.time_samplings
            .get(h.time_sampling as usize)
            .map_or(0, |ts| ts.index_at(time, h.sample_count as usize) as u32)
    }

    /// The bytes of a property's sample at `time`, its 16-byte key skipped:
    /// a scalar's one value, or all of an array's.
    fn sample(&self, p: &Prop, time: f64) -> Option<&'a [u8]> {
        let Child::Group(group) = p.child else {
            return None;
        };
        if p.header.sample_count == 0 {
            return None;
        }
        let stored = stored_index(&p.header, self.index_at(&p.header, time));
        let children = self.file.group(group).ok()?;
        // An array keeps its dimensions after each sample's data.
        let at = match p.header.kind {
            PropertyKind::Array => stored.checked_mul(2)?,
            _ => stored,
        };
        match children.get(at)? {
            // Every sample begins with a key identifying its contents, which
            // is not part of the data. Reading it as values shifts
            // everything by four floats and yields a mesh that is almost
            // right.
            Child::Data(data) => Some(self.file.data_at(*data).ok()?.get(16..).unwrap_or(&[])),
            Child::Empty => Some(&[]),
            Child::Group(_) => None,
        }
    }

    /// A property's sample as numbers, whatever type they are stored as.
    fn numbers(&self, p: &Prop, time: f64) -> Option<Vec<f64>> {
        let pod = p.header.pod?;
        let width = pod.width();
        if width == 0 {
            return None;
        }
        let bytes = self.sample(p, time)?;
        Some(
            bytes
                .chunks_exact(width)
                .filter_map(|c| pod.number(c))
                .collect(),
        )
    }

    fn floats(&self, group: usize, name: &str, time: f64) -> Vec<f32> {
        let Some(p) = self.prop(group, name) else {
            return Vec::new();
        };
        // The common case without the detour through doubles.
        if p.header.pod == Some(Pod::F32) {
            return self.sample(&p, time).map(floats).unwrap_or_default();
        }
        self.numbers(&p, time)
            .map(|v| v.into_iter().map(|x| x as f32).collect())
            .unwrap_or_default()
    }

    fn ints(&self, group: usize, name: &str, time: f64) -> Vec<i32> {
        self.prop(group, name)
            .and_then(|p| self.numbers(&p, time))
            .map(|v| v.into_iter().map(|x| x as i32).collect())
            .unwrap_or_default()
    }

    /// A geometry parameter: an array of values, or a compound of values
    /// and indices into them.
    fn param(&self, group: usize, name: &str, time: f64) -> Option<Param> {
        let p = self.prop(group, name)?;
        let scope = match metadata_value(&p.header.metadata, "geoScope") {
            Some("con") => Scope::Constant,
            Some("uni") => Scope::Uniform,
            Some("fvr") => Scope::FaceVarying,
            _ => Scope::Vertex,
        };
        let floats = |p: &Prop| -> Option<Vec<f32>> {
            Some(
                self.numbers(p, time)?
                    .into_iter()
                    .map(|x| x as f32)
                    .collect(),
            )
        };
        if p.header.kind != PropertyKind::Compound {
            let extent = (p.header.extent as usize).max(1);
            return Some(Param {
                values: floats(&p)?,
                extent,
                scope,
            });
        }
        let Child::Group(g) = p.child else {
            return None;
        };
        let vals = self.prop(g, ".vals")?;
        let extent = (vals.header.extent as usize).max(1);
        let pool = floats(&vals)?;
        let indices = self
            .prop(g, ".indices")
            .and_then(|i| self.numbers(&i, time))?;
        let mut values = Vec::with_capacity(indices.len() * extent);
        for i in indices {
            let at = i as usize * extent;
            match pool.get(at..at + extent) {
                Some(v) => values.extend_from_slice(v),
                None => values.extend(std::iter::repeat_n(0.0, extent)),
            }
        }
        Some(Param {
            values,
            extent,
            scope,
        })
    }

    /// A parameter as one value a face corner, `corners` being each
    /// corner's point and `faces` how many corners each face has. Empty
    /// where it does not fit.
    fn per_corner(
        &self,
        param: Option<Param>,
        extent: usize,
        corners: &[i32],
        faces: &[i32],
    ) -> Vec<f32> {
        let Some(p) = param.filter(|p| p.extent == extent) else {
            return Vec::new();
        };
        let value = |i: usize| p.values.get(i * extent..(i + 1) * extent);
        let mut out = Vec::with_capacity(corners.len() * extent);
        match p.scope {
            Scope::FaceVarying if p.values.len() == corners.len() * extent => return p.values,
            Scope::FaceVarying => return Vec::new(),
            Scope::Vertex => {
                for &c in corners {
                    match value(c.max(0) as usize) {
                        Some(v) => out.extend_from_slice(v),
                        None => return Vec::new(),
                    }
                }
            }
            Scope::Uniform => {
                for (f, &count) in faces.iter().enumerate() {
                    let Some(v) = value(f) else {
                        return Vec::new();
                    };
                    for _ in 0..count.max(0) {
                        out.extend_from_slice(v);
                    }
                }
            }
            Scope::Constant => {
                let Some(v) = value(0) else {
                    return Vec::new();
                };
                for _ in corners {
                    out.extend_from_slice(v);
                }
            }
        }
        out
    }

    /// A parameter of one float as one a point: `counts` is how many points
    /// each curve has, for a value a curve.
    fn per_point(&self, param: Option<Param>, points: usize, counts: &[i32]) -> Vec<f32> {
        let Some(p) = param.filter(|p| p.extent == 1) else {
            return Vec::new();
        };
        match p.scope {
            Scope::Constant => match p.values.first() {
                Some(&v) => vec![v; points],
                None => Vec::new(),
            },
            Scope::Uniform if p.values.len() == counts.len() => counts
                .iter()
                .zip(&p.values)
                .flat_map(|(&n, &v)| std::iter::repeat_n(v, n.max(0) as usize))
                .collect(),
            _ if p.values.len() == points => p.values,
            _ => Vec::new(),
        }
    }

    /// An `Xform` object's transform at `time`. `None` for an object that
    /// is not one.
    pub fn xform(&self, object: &Object, time: f64) -> Option<Xform> {
        let group = self.compound(object.property_group?, ".xform")?;
        let inherits = self
            .prop(group, ".inherits")
            .and_then(|p| self.sample(&p, time))
            .is_none_or(|b| b.first() != Some(&0));
        let mut ops = Vec::new();
        // Each operation is a byte: its kind above, a hint below.
        let kinds = self
            .prop(group, ".ops")
            .and_then(|p| self.sample(&p, f64::NEG_INFINITY))
            .unwrap_or(&[]);
        let values = self
            .prop(group, ".vals")
            .and_then(|p| self.numbers(&p, time))
            .unwrap_or_default();
        let mut at = 0usize;
        for &code in kinds {
            let kind = code >> 4;
            let Some(op) = values.get(at..).and_then(|v| XformOp::from_values(kind, v)) else {
                break;
            };
            at += op.code().1;
            ops.push(op);
        }
        Some(Xform {
            matrix: ops_matrix(&ops),
            ops,
            inherits,
        })
    }

    /// A `PolyMesh` or `SubD` object's mesh at `time`. `None` for an object
    /// that is neither, or has no points.
    pub fn poly_mesh(&self, object: &Object, time: f64) -> Option<PolyMesh> {
        // A mesh keeps its geometry in a compound called `.geom`.
        let geom = self.compound(object.property_group?, ".geom")?;
        let points = self.floats(geom, "P", time);
        let face_counts = self.ints(geom, ".faceCounts", time);
        let face_indices = self.ints(geom, ".faceIndices", time);
        if points.is_empty() || face_counts.is_empty() {
            return None;
        }
        let uvs = self.per_corner(self.param(geom, "uv", time), 2, &face_indices, &face_counts);
        let normals = self.per_corner(self.param(geom, "N", time), 3, &face_indices, &face_counts);
        let velocities = self.floats(geom, ".velocities", time);
        Some(PolyMesh {
            name: object.name.clone(),
            velocities: if velocities.len() == points.len() {
                velocities
            } else {
                Vec::new()
            },
            points,
            face_counts,
            face_indices,
            uvs,
            normals,
            subdivision: object.schema() == Schema::SubD,
        })
    }

    /// A `Curves` object's curves at `time`.
    pub fn curves(&self, object: &Object, time: f64) -> Option<Curves> {
        if object.schema() != Schema::Curves {
            return None;
        }
        let geom = self.compound(object.property_group?, ".geom")?;
        let points = self.floats(geom, "P", time);
        let counts = self.ints(geom, "nVertices", time);
        if points.is_empty() {
            return None;
        }
        // Four bytes: the type, whether it wraps, and the basis twice.
        let shape = self
            .prop(geom, "curveBasisAndType")
            .and_then(|p| self.sample(&p, time))
            .unwrap_or(&[]);
        let kind = match shape.first() {
            Some(0) => CurveType::Cubic,
            Some(2) => CurveType::VariableOrder,
            _ => CurveType::Linear,
        };
        let basis = match shape.get(2) {
            Some(1) => CurveBasis::Bezier,
            Some(2) => CurveBasis::BSpline,
            Some(3) => CurveBasis::CatmullRom,
            Some(4) => CurveBasis::Hermite,
            Some(5) => CurveBasis::Power,
            _ => CurveBasis::None,
        };
        let widths = self.per_point(self.param(geom, "width", time), points.len() / 3, &counts);
        let velocities = self.floats(geom, ".velocities", time);
        Some(Curves {
            name: object.name.clone(),
            widths,
            velocities: if velocities.len() == points.len() {
                velocities
            } else {
                Vec::new()
            },
            points,
            counts,
            kind,
            periodic: shape.get(1) == Some(&1),
            basis,
            orders: self
                .ints(geom, ".orders", time)
                .into_iter()
                .map(|o| o as u8)
                .collect(),
            knots: self.floats(geom, ".knots", time),
        })
    }

    /// A `Points` object's points at `time`.
    pub fn points(&self, object: &Object, time: f64) -> Option<Points> {
        if object.schema() != Schema::Points {
            return None;
        }
        let geom = self.compound(object.property_group?, ".geom")?;
        let points = self.floats(geom, "P", time);
        let ids = self
            .prop(geom, ".pointIds")
            .and_then(|p| self.numbers(&p, time))
            .map(|v| v.into_iter().map(|x| x as u64).collect())
            .unwrap_or_default();
        let widths = self.per_point(self.param(geom, ".widths", time), points.len() / 3, &[]);
        let velocities = self.floats(geom, ".velocities", time);
        Some(Points {
            name: object.name.clone(),
            velocities: if velocities.len() == points.len() {
                velocities
            } else {
                Vec::new()
            },
            points,
            ids,
            widths,
        })
    }
}

/// How deep an object tree this will follow. Real caches nest a handful; a
/// cycle in the offsets would otherwise recurse until the stack ran out.
const MAX_DEPTH: usize = 32;

fn read_object(
    file: &Ogawa<'_>,
    indexed: &[String],
    at: usize,
    name: &str,
    metadata: &str,
    parent: &str,
    depth: usize,
) -> Result<Object, AlembicError> {
    if depth > MAX_DEPTH {
        return Err(AlembicError::Corrupt);
    }
    let children = file.group(at)?;
    let full_name = if name.is_empty() {
        String::new()
    } else {
        format!("{parent}/{name}")
    };

    // The last child names this object's children; the first is its properties.
    let names = children
        .last()
        .and_then(|c| match c {
            Child::Data(at) => file.data_at(*at).ok(),
            _ => None,
        })
        .map(|b| object_headers(b, indexed))
        .unwrap_or_default();

    let property_group = match children.first() {
        Some(Child::Group(at)) => Some(*at),
        _ => None,
    };
    let properties = property_group
        .and_then(|at| {
            let children = file.group(at).ok()?;
            match children.last()? {
                Child::Data(at) => Some(property_headers(file.data_at(*at).ok()?, indexed)),
                _ => None,
            }
        })
        .unwrap_or_default();

    // Children sit between the properties group and the header block.
    let mut kids = Vec::new();
    for (i, child) in children.iter().enumerate().skip(1) {
        if i + 1 >= children.len() {
            break;
        }
        if let Child::Group(child_at) = child {
            let (child_name, child_meta) = names.get(i - 1).cloned().unwrap_or_default();
            if let Ok(object) = read_object(
                file,
                indexed,
                *child_at,
                &child_name,
                &child_meta,
                &full_name,
                depth + 1,
            ) {
                kids.push(object);
            }
        }
    }
    Ok(Object {
        name: name.to_string(),
        full_name,
        metadata: metadata.to_string(),
        children: kids,
        properties,
        property_group,
    })
}

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCENE: &[u8] = include_bytes!("testdata/scene.abc");

    /// The container opens and the archive metadata reads.
    #[test]
    fn an_archive_opens() {
        let archive = Archive::open(SCENE).expect("opens");
        assert!(
            archive.metadata.contains("FramesPerTimeUnit"),
            "{}",
            archive.metadata
        );
        assert!(
            archive.metadata.contains("Alembic 1.8"),
            "written by Alembic"
        );
    }

    /// The object hierarchy is the one the file holds.
    ///
    /// Blender nests each mesh inside an `Xform` of the same name, and parents
    /// the second object under the first — so the tree is
    /// `Cube(Xform) → {Cube(PolyMesh), Ball(Xform) → Sphere(PolyMesh)}`.
    #[test]
    fn the_object_hierarchy_reads() {
        let archive = Archive::open(SCENE).expect("opens");
        let top = &archive.root.children;
        assert_eq!(top.len(), 1, "one root object");
        assert_eq!(top[0].name, "Cube");
        let names: Vec<&str> = top[0].children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Cube", "Ball"], "the mesh and the child xform");
        assert_eq!(top[0].children[1].children[0].name, "Sphere");
        assert_eq!(
            top[0].children[1].children[0].full_name, "/Cube/Ball/Sphere",
            "full names are built from the walk"
        );
    }

    /// Property headers decode: kinds, POD types and extents.
    ///
    /// The header is a packed bitfield with a size hint that decides how wide
    /// the following integers are, so a wrong hint reads the name as a number
    /// and everything after it is lost. `.childBnds` being six doubles — a
    /// bounding box — is that having worked.
    #[test]
    fn property_headers_decode() {
        let archive = Archive::open(SCENE).expect("opens");
        let bounds = &archive.root.properties[0];
        assert_eq!(bounds.name, ".childBnds");
        assert_eq!(bounds.kind, PropertyKind::Scalar);
        assert_eq!(bounds.pod, Some(Pod::F64));
        assert_eq!(bounds.extent, 6, "a bounding box is two corners");

        let xform = &archive.root.children[0];
        let names: Vec<&str> = xform.properties.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, [".xform", "visible"]);
        assert_eq!(xform.properties[0].kind, PropertyKind::Compound);
        assert_eq!(xform.properties[1].pod, Some(Pod::I8));
    }

    /// The geometry is the mesh the file holds, to the vertex.
    ///
    /// These counts are not "plausible" — they are forced. A cube has 8 points
    /// and 6 quads. An 8-segment, 6-ring UV sphere has 8×5+2 = 42 points, 8×6 =
    /// 48 faces, and 32 quads plus 16 pole triangles = 176 corners. A stride
    /// slip or a missed sample key gives none of those numbers.
    #[test]
    fn poly_mesh_geometry_reads() {
        let archive = Archive::open(SCENE).expect("opens");
        let meshes = archive.poly_meshes();
        assert_eq!(meshes.len(), 2, "a cube and a sphere");

        let cube = meshes.iter().find(|m| m.name == "Cube").expect("the cube");
        assert_eq!(cube.points.len() / 3, 8);
        assert_eq!(cube.face_counts, vec![4; 6], "six quads");
        assert_eq!(cube.face_indices.len(), 24);
        // Every corner of a 2-unit cube is at ±1.
        for v in &cube.points {
            assert!((v.abs() - 1.0).abs() < 1e-5, "{v} is not a cube corner");
        }

        let sphere = meshes
            .iter()
            .find(|m| m.name == "Sphere")
            .expect("the sphere");
        assert_eq!(sphere.points.len() / 3, 42);
        assert_eq!(sphere.face_counts.len(), 48);
        assert_eq!(sphere.face_indices.len(), 176);
        assert_eq!(
            sphere.face_counts.iter().filter(|c| **c == 3).count(),
            16,
            "two pole rings of triangles"
        );
        // And it is a unit sphere, which a mis-strided read would not be.
        for p in sphere.points.as_chunks::<3>().0 {
            let r = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            assert!((r - 1.0).abs() < 1e-4, "{p:?} is at radius {r}");
        }
    }

    /// Fanned into triangles, the faces are still faces: a cube's wireframe is
    /// its 12 edges, and the sphere's is the 42 + 48 − 2 = 88 Euler says a
    /// closed mesh of 42 points and 48 faces has.
    #[test]
    fn faces_survive_triangulation() {
        let archive = Archive::open(SCENE).expect("opens");
        let meshes = archive.poly_meshes();
        let cube = meshes.iter().find(|m| m.name == "Cube").unwrap().geometry();
        assert_eq!(cube.triangle_count(), 12);
        assert_eq!(cube.polygon_counts(), Some(&[2u32; 6][..]));
        assert_eq!(cube.polygon_edges().len(), 12);

        let mesh = meshes.iter().find(|m| m.name == "Sphere").unwrap();
        let sphere = mesh.geometry();
        assert_eq!(sphere.polygon_ranges().count(), 48);
        assert_eq!(sphere.polygon_edges().len(), 88);
        // Every face comes back with its corners, going round the other way.
        let mut at = 0usize;
        for (range, &count) in sphere.polygon_ranges().zip(&mesh.face_counts) {
            // Turned round: Alembic winds clockwise.
            let face = &mesh.face_indices[at..at + count as usize];
            let corners: Vec<u32> = (0..face.len())
                .map(|i| face[(face.len() - i) % face.len()] as u32)
                .collect();
            assert_eq!(sphere.polygon_loop(range), Some(corners));
            at += count as usize;
        }
    }

    /// The face indices address real points, and the counts account for them
    /// all.
    #[test]
    fn the_topology_is_consistent() {
        let archive = Archive::open(SCENE).expect("opens");
        for mesh in archive.poly_meshes() {
            let points = mesh.points.len() / 3;
            assert_eq!(
                mesh.face_counts.iter().sum::<i32>() as usize,
                mesh.face_indices.len(),
                "{}: counts and indices disagree",
                mesh.name
            );
            for &i in &mesh.face_indices {
                assert!(
                    i >= 0 && (i as usize) < points,
                    "{}: index {i} past {points} points",
                    mesh.name
                );
            }
        }
    }

    /// An unfinished file is refused rather than read from untrustworthy
    /// offsets.
    ///
    /// Ogawa clears a byte in the header until the writer completes, which is
    /// how a cache still being written announces itself — and reading its
    /// offsets anyway is how a loader hangs on a file that is merely early.
    #[test]
    fn an_unfinished_file_is_refused() {
        let mut bytes = SCENE.to_vec();
        bytes[5] = 0x00;
        assert!(matches!(
            Archive::open(&bytes),
            Err(AlembicError::Incomplete)
        ));
    }

    /// Something else entirely is refused, and truncation never panics.
    #[test]
    fn a_non_alembic_file_is_refused_and_truncation_is_safe() {
        assert!(matches!(
            Archive::open(b"not alembic at all"),
            Err(AlembicError::NotAlembic)
        ));
        for cut in (0..SCENE.len()).step_by(37) {
            let _ = Archive::open(&SCENE[..cut]).map(|a| a.poly_meshes());
        }
    }

    /// Bytes flipped anywhere do not panic either.
    #[test]
    fn corruption_does_not_panic() {
        let mut bytes = SCENE.to_vec();
        for step in 0..150 {
            let at = (step * 61 + 17) % bytes.len();
            let was = bytes[at];
            bytes[at] = was.wrapping_add(0x7f);
            let _ = Archive::open(&bytes).map(|a| a.poly_meshes());
            bytes[at] = was;
        }
    }
}
